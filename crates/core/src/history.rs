//! Send history in SQLite (`<project>/.apiclient/history.db`).
//!
//! Bounded on purpose: at most [`MAX_ROWS`] entries and [`MAX_BODY`] bytes of
//! response body each. The UI reads it a page at a time.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};

use crate::http::Response;
use crate::request::{PreparedBody, PreparedRequest};

pub const MAX_ROWS: i64 = 2000;
pub const MAX_BODY: usize = 1024 * 1024;

/// Headers whose values are never written to disk.
const SENSITIVE_HEADERS: [&str; 5] = ["authorization", "cookie", "set-cookie", "x-api-key", "proxy-authorization"];

pub struct History {
    db: Connection,
}

#[derive(Debug, Clone)]
pub struct HistorySummary {
    pub id: i64,
    pub at: i64,
    pub request_id: String,
    pub method: String,
    pub url: String,
    pub status: Option<u16>,
    pub elapsed_ms: i64,
}

#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub summary: HistorySummary,
    pub request_headers: Vec<(String, String)>,
    pub request_body: String,
    pub response_headers: Vec<(String, String)>,
    pub response_body: String,
}

impl History {
    /// Local-disk database path for a workspace (under `base_dir`), keyed by a
    /// hash of the workspace root. Keeps SQLite WAL off network/WSL 9P shares
    /// and out of git-tracked workspace folders.
    pub fn path_for_workspace(base_dir: &Path, workspace_root: &Path) -> PathBuf {
        let digest = Sha256::digest(workspace_root.to_string_lossy().as_bytes());
        base_dir.join(format!("{}.db", hex::encode(&digest[..16])))
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS history (
                 id INTEGER PRIMARY KEY,
                 at INTEGER NOT NULL,
                 request_id TEXT NOT NULL,
                 method TEXT NOT NULL,
                 url TEXT NOT NULL,
                 status INTEGER,
                 elapsed_ms INTEGER NOT NULL,
                 request_headers TEXT NOT NULL,
                 request_body TEXT NOT NULL,
                 response_headers TEXT NOT NULL,
                 response_body TEXT NOT NULL
             );",
        )?;
        Ok(Self { db })
    }

    pub fn in_memory() -> Result<Self> {
        Self::open(Path::new(":memory:"))
    }

    pub fn record(&self, request_id: &str, req: &PreparedRequest, res: &Response, secrets: &[String]) -> Result<i64> {
        let mask = |s: &str| crate::env::mask(s, secrets);
        let request_body = match &req.body {
            PreparedBody::Text(t) => mask(truncate(t)),
            PreparedBody::None => String::new(),
            other => format!("{other:?}"),
        };
        let response_body = match res.bytes() {
            Some(bytes) => mask(truncate(&String::from_utf8_lossy(bytes))),
            None => format!("[{} bytes, not stored]", res.size()),
        };
        self.db.execute(
            "INSERT INTO history (at, request_id, method, url, status, elapsed_ms,
                 request_headers, request_body, response_headers, response_body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                now_secs(),
                request_id,
                req.method,
                mask(&req.url),
                res.status,
                res.elapsed.as_millis() as i64,
                headers_json(&req.headers, secrets),
                request_body,
                headers_json(&res.headers, secrets),
                response_body,
            ],
        )?;
        let id = self.db.last_insert_rowid();
        self.db.execute("DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY id DESC LIMIT ?1)", params![MAX_ROWS])?;
        Ok(id)
    }

    /// Newest first.
    pub fn page(&self, offset: i64, limit: i64) -> Result<Vec<HistorySummary>> {
        let mut stmt = self.db.prepare(
            "SELECT id, at, request_id, method, url, status, elapsed_ms
             FROM history ORDER BY id DESC LIMIT ?1 OFFSET ?2",
        )?;
        let rows = stmt.query_map(params![limit, offset], summary_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get(&self, id: i64) -> Result<Option<HistoryEntry>> {
        let mut stmt = self.db.prepare(
            "SELECT id, at, request_id, method, url, status, elapsed_ms,
                    request_headers, request_body, response_headers, response_body
             FROM history WHERE id = ?1",
        )?;
        let mut rows = stmt.query(params![id])?;
        let Some(row) = rows.next()? else { return Ok(None) };
        Ok(Some(HistoryEntry {
            summary: summary_from_row(row)?,
            request_headers: parse_headers(&row.get::<_, String>(7)?),
            request_body: row.get(8)?,
            response_headers: parse_headers(&row.get::<_, String>(9)?),
            response_body: row.get(10)?,
        }))
    }

    pub fn clear(&self) -> Result<()> {
        self.db.execute("DELETE FROM history", [])?;
        Ok(())
    }
}

fn summary_from_row(row: &rusqlite::Row) -> rusqlite::Result<HistorySummary> {
    Ok(HistorySummary {
        id: row.get(0)?,
        at: row.get(1)?,
        request_id: row.get(2)?,
        method: row.get(3)?,
        url: row.get(4)?,
        status: row.get(5)?,
        elapsed_ms: row.get(6)?,
    })
}

fn headers_json(headers: &[(String, String)], secrets: &[String]) -> String {
    let masked: Vec<(String, String)> = headers
        .iter()
        .map(|(k, v)| {
            let value = if SENSITIVE_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
                "••••••".to_string()
            } else {
                crate::env::mask(v, secrets)
            };
            (k.clone(), value)
        })
        .collect();
    serde_json::to_string(&masked).unwrap_or_default()
}

fn parse_headers(json: &str) -> Vec<(String, String)> {
    serde_json::from_str(json).unwrap_or_default()
}

fn truncate(text: &str) -> &str {
    if text.len() <= MAX_BODY {
        return text;
    }
    let mut end = MAX_BODY;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::ResponseBody;

    #[test]
    fn records_masks_and_pages() {
        let history = History::in_memory().unwrap();
        let req = PreparedRequest {
            method: "POST".into(),
            url: "https://api/x".into(),
            headers: vec![("Authorization".into(), "Bearer secret-token".into()), ("X-User".into(), "secret-token".into())],
            body: PreparedBody::Text("{}".into()),
        };
        let res = Response {
            status: 200,
            reason: "OK".into(),
            headers: vec![],
            body: ResponseBody::Memory(b"ok".to_vec()),
            elapsed: Default::default(),
            waiting: Default::default(),
            final_url: String::new(),
        };
        let id = history.record("auth/login", &req, &res, &["secret-token".into()]).unwrap();
        let entry = history.get(id).unwrap().unwrap();
        assert!(entry.request_headers.iter().all(|(_, v)| !v.contains("secret-token")));
        assert_eq!(history.page(0, 10).unwrap().len(), 1);
    }
}
