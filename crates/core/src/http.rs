//! Sending requests. Blocking by design: the UI runs sends on a background
//! thread, which keeps this module free of async runtimes.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use reqwest::blocking::{multipart, Client};
use reqwest::cookie::Jar;
use reqwest::Method;
use tempfile::TempPath;

use crate::request::{PartValue, PreparedBody, PreparedRequest};

/// Bodies above this size go to a file instead of staying in memory.
pub const MEMORY_BODY_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct HttpSettings {
    pub timeout: Duration,
    pub follow_redirects: bool,
    /// Accept self-signed and otherwise invalid certificates (dev servers).
    pub insecure: bool,
}

impl Default for HttpSettings {
    fn default() -> Self {
        Self { timeout: Duration::from_secs(30), follow_redirects: true, insecure: false }
    }
}

/// One client per environment, so each keeps its own cookie session.
pub struct HttpClient {
    client: Client,
    cookies: Arc<Jar>,
}

#[derive(Debug, Clone)]
pub enum ResponseBody {
    Memory(Vec<u8>),
    /// Too large for memory; the full body is in a temp file that is deleted
    /// when the last clone of this response is dropped.
    File {
        path: Arc<TempPath>,
        size: u64,
    },
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: ResponseBody,
    pub elapsed: Duration,
    pub final_url: String,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn content_type(&self) -> &str {
        self.header("content-type").unwrap_or("")
    }

    pub fn size(&self) -> u64 {
        match &self.body {
            ResponseBody::Memory(bytes) => bytes.len() as u64,
            ResponseBody::File { size, .. } => *size,
        }
    }

    /// Body bytes if they are in memory.
    pub fn bytes(&self) -> Option<&[u8]> {
        match &self.body {
            ResponseBody::Memory(bytes) => Some(bytes),
            ResponseBody::File { .. } => None,
        }
    }

    /// Body as text (lossy UTF-8). Empty when the body is on disk.
    pub fn text(&self) -> String {
        self.bytes().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
    }

    pub fn is_success(&self) -> bool {
        (200..400).contains(&self.status)
    }

    /// Copy the body to `dest` (for "save response as").
    pub fn save_to(&self, dest: &Path) -> Result<()> {
        match &self.body {
            ResponseBody::Memory(bytes) => std::fs::write(dest, bytes)?,
            ResponseBody::File { path, .. } => {
                std::fs::copy(path.as_ref() as &Path, dest)?;
            }
        }
        Ok(())
    }
}

impl HttpClient {
    pub fn new(settings: &HttpSettings) -> Result<Self> {
        let cookies = Arc::new(Jar::default());
        let redirect = if settings.follow_redirects { reqwest::redirect::Policy::limited(10) } else { reqwest::redirect::Policy::none() };
        let client = Client::builder()
            .cookie_provider(Arc::clone(&cookies))
            .timeout(settings.timeout)
            .redirect(redirect)
            .danger_accept_invalid_certs(settings.insecure)
            .build()
            .context("building the HTTP client")?;
        Ok(Self { client, cookies })
    }

    /// Cookie header the jar would send to `url`, if any.
    pub fn cookies_for(&self, url: &str) -> Option<String> {
        use reqwest::cookie::CookieStore;
        let url = url.parse().ok()?;
        let value = self.cookies.cookies(&url)?;
        value.to_str().ok().map(str::to_string)
    }

    /// Send a request. Large bodies are written under `spill_dir`.
    pub fn send(&self, req: &PreparedRequest, spill_dir: &Path) -> Result<Response> {
        let method = Method::from_bytes(req.method.as_bytes()).context("invalid HTTP method")?;
        let mut builder = self.client.request(method, &req.url);

        let multipart = matches!(req.body, PreparedBody::Multipart(_));
        for (name, value) in &req.headers {
            // reqwest sets the multipart Content-Type with its boundary.
            if multipart && name.eq_ignore_ascii_case("content-type") {
                continue;
            }
            builder = builder.header(name, value);
        }

        builder = match &req.body {
            PreparedBody::None => builder,
            PreparedBody::Text(text) => builder.body(text.clone()),
            PreparedBody::Form(fields) => builder.form(fields),
            PreparedBody::File(path) => {
                let file = File::open(path).with_context(|| format!("opening {path}"))?;
                builder.body(file)
            }
            PreparedBody::Multipart(parts) => {
                let mut form = multipart::Form::new();
                for part in parts {
                    form = match &part.value {
                        PartValue::Text(v) => form.text(part.name.clone(), v.clone()),
                        PartValue::File(path) => form.file(part.name.clone(), path).with_context(|| format!("opening {path}"))?,
                    };
                }
                builder.multipart(form)
            }
        };

        let started = Instant::now();
        let mut response = builder.send().with_context(|| format!("{} {}", req.method, req.url))?;

        let status = response.status();
        let headers = response.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let final_url = response.url().to_string();
        let body = read_body(&mut response, spill_dir)?;

        Ok(Response {
            status: status.as_u16(),
            reason: status.canonical_reason().unwrap_or("").to_string(),
            headers,
            body,
            elapsed: started.elapsed(),
            final_url,
        })
    }
}

/// Read up to [`MEMORY_BODY_LIMIT`] into memory; past that, stream the rest
/// to a file so memory use stays bounded.
fn read_body(reader: &mut impl Read, spill_dir: &Path) -> Result<ResponseBody> {
    let mut buf = Vec::new();
    let limit = MEMORY_BODY_LIMIT as u64 + 1;
    reader.take(limit).read_to_end(&mut buf)?;
    if buf.len() <= MEMORY_BODY_LIMIT {
        return Ok(ResponseBody::Memory(buf));
    }

    std::fs::create_dir_all(spill_dir)?;
    let mut file = tempfile::Builder::new().prefix("response-").suffix(".bin").tempfile_in(spill_dir)?;
    file.write_all(&buf)?;
    let size = buf.len() as u64 + io::copy(reader, &mut file)?;
    drop(buf);
    Ok(ResponseBody::File { path: Arc::new(file.into_temp_path()), size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn small_bodies_stay_in_memory() {
        let dir = tempfile::tempdir().unwrap();
        let body = read_body(&mut &b"hello"[..], dir.path()).unwrap();
        assert!(matches!(body, ResponseBody::Memory(b) if b == b"hello"));
    }

    #[test]
    fn large_bodies_spill_to_disk() {
        let dir = tempfile::tempdir().unwrap();
        let data = vec![b'x'; MEMORY_BODY_LIMIT + 10];
        let body = read_body(&mut &data[..], dir.path()).unwrap();
        match body {
            ResponseBody::File { path, size } => {
                let on_disk: PathBuf = path.to_path_buf();
                assert_eq!(size, data.len() as u64);
                assert_eq!(std::fs::metadata(&on_disk).unwrap().len(), data.len() as u64);
                drop(path);
                assert!(!on_disk.exists(), "temp file must be removed with the response");
            }
            ResponseBody::Memory(_) => panic!("expected a file"),
        }
    }

    /// Real sends to a server on 127.0.0.1: cookies, every body kind, and a
    /// spilled response. Also what the sanitizer run uses to cover the HTTP
    /// stack (reqwest, native-tls, the connection pool).
    #[test]
    fn sends_over_a_real_socket() {
        use crate::request::Part;
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        const REQUESTS: usize = 40;
        let server = std::thread::spawn(move || {
            let mut cookies_seen = 0;
            for stream in listener.incoming().take(REQUESTS + 1) {
                let stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                        break;
                    }
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                    if lower.starts_with("cookie: sid=1") {
                        cookies_seen += 1;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let payload = if first.contains("/big") { vec![b'x'; MEMORY_BODY_LIMIT + 1] } else { body };
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nSet-Cookie: sid=1; Path=/\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                )
                .unwrap();
                stream.write_all(&payload).unwrap();
            }
            cookies_seen
        });

        let dir = tempfile::tempdir().unwrap();
        let upload = dir.path().join("upload.txt");
        std::fs::write(&upload, "file contents").unwrap();
        let upload = upload.to_string_lossy().into_owned();
        let client = HttpClient::new(&HttpSettings::default()).unwrap();
        let request = |body: PreparedBody| PreparedRequest {
            method: "POST".into(),
            url: format!("{base}/echo"),
            headers: vec![("X-Test".into(), "1".into())],
            body,
        };
        let bodies = [
            PreparedBody::None,
            PreparedBody::Text("hello".into()),
            PreparedBody::Form(vec![("a".into(), "1".into())]),
            PreparedBody::File(upload.clone()),
            PreparedBody::Multipart(vec![
                Part { name: "note".into(), value: PartValue::Text("hi".into()) },
                Part { name: "doc".into(), value: PartValue::File(upload.clone()) },
            ]),
        ];
        for i in 0..REQUESTS {
            let res = client.send(&request(bodies[i % bodies.len()].clone()), dir.path()).unwrap();
            assert_eq!(res.status, 200);
            if i % bodies.len() == 1 {
                assert_eq!(res.text(), "hello");
            }
        }
        let big = PreparedRequest { method: "GET".into(), url: format!("{base}/big"), headers: vec![], body: PreparedBody::None };
        let res = client.send(&big, dir.path()).unwrap();
        assert!(matches!(res.body, ResponseBody::File { .. }));
        drop(res);
        drop(client);

        assert_eq!(server.join().unwrap(), REQUESTS, "the cookie session carried over");
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("upload.txt")], "no spilled bodies left");
    }
}
