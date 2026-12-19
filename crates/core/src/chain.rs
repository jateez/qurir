//! Chains: saved requests run in order, each able to use values captured
//! from the responses before it.
//!
//! ```yaml
//! name: Login
//! stopOnFailure: true
//! steps:
//!   - request: auth/login
//!     extract: {token: body.data.token, username: body.data.username}
//!   - request: user/me
//! ```
//! (`extract` is the on-disk key Vector uses; `capture` is accepted too.)

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::http::Response;
use crate::model::ChainFile;
use crate::runner::{execute, Sender};
use crate::vars::Vars;
use crate::workspace::Workspace;

#[derive(Debug, Clone)]
pub struct StepResult {
    pub request_id: String,
    pub status: Option<u16>,
    pub elapsed: Duration,
    /// Values this step captured, as `(variable, value)`.
    pub captured: Vec<(String, String)>,
    pub error: Option<String>,
}

impl StepResult {
    pub fn ok(&self) -> bool {
        self.error.is_none() && self.status.is_some_and(|s| s < 400)
    }
}

/// Run a chain. `on_step` is called after each step (for live progress), and
/// setting `cancel` stops before the next step.
pub fn run(
    workspace: &Workspace,
    chain: &ChainFile,
    vars: &mut Vars,
    sender: Sender,
    cancel: &AtomicBool,
    mut on_step: impl FnMut(&StepResult),
) -> Vec<StepResult> {
    let mut results = Vec::new();

    for step in &chain.steps {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut result =
            StepResult { request_id: step.request.clone(), status: None, elapsed: Duration::ZERO, captured: Vec::new(), error: None };

        match workspace.request(&step.request) {
            None => result.error = Some(format!("no request named {}", step.request)),
            Some(entry) => match execute(workspace, &entry.id, &entry.http(), vars, sender) {
                Err(e) => result.error = Some(format!("{e:#}")),
                Ok(exec) => {
                    result.status = Some(exec.response.status);
                    result.elapsed = exec.response.elapsed;
                    for (name, path) in &step.capture {
                        match capture(path, &exec.response) {
                            Some(value) => {
                                vars.insert(name.clone(), value.clone());
                                result.captured.push((name.clone(), value));
                            }
                            None => result.error = Some(format!("couldn't capture {name}: nothing at `{path}`")),
                        }
                    }
                }
            },
        }

        on_step(&result);
        let failed = !result.ok();
        results.push(result);
        if failed && chain.stop_on_failure {
            break;
        }
    }
    results
}

/// Read a value from a response.
///
/// - `status`
/// - `header.<Name>`
/// - `cookie.<name>` (from `Set-Cookie`)
/// - `body.<a>.<b>[0]` (JSON path); `body` alone is the whole body
pub fn capture(path: &str, res: &Response) -> Option<String> {
    let path = path.trim();
    if path == "status" {
        return Some(res.status.to_string());
    }
    if let Some(name) = path.strip_prefix("header.") {
        return res.header(name).map(str::to_string);
    }
    if let Some(name) = path.strip_prefix("cookie.") {
        return res
            .headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("set-cookie"))
            .filter_map(|(_, v)| v.split(';').next()?.split_once('='))
            .find(|(k, _)| k.trim() == name)
            .map(|(_, v)| v.trim().to_string());
    }
    if path == "body" {
        return Some(res.text());
    }
    let json_path = path.strip_prefix("body.")?;
    let json: serde_json::Value = serde_json::from_str(&res.text()).ok()?;
    json_lookup(&json, json_path).map(|v| match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}

/// Walk `a.b[0].c` into a JSON value.
pub fn json_lookup<'a>(mut value: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    for segment in path.split('.') {
        let (key, indexes) = match segment.find('[') {
            Some(i) => (&segment[..i], &segment[i..]),
            None => (segment, ""),
        };
        if !key.is_empty() {
            value = value.get(key)?;
        }
        for index in indexes.split('[').filter(|s| !s.is_empty()) {
            let n: usize = index.trim_end_matches(']').parse().ok()?;
            value = value.get(n)?;
        }
    }
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::ResponseBody;

    fn response(body: &str, headers: Vec<(&str, &str)>) -> Response {
        Response {
            status: 200,
            reason: "OK".into(),
            headers: headers.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
            body: ResponseBody::Memory(body.as_bytes().to_vec()),
            elapsed: Duration::ZERO,
            waiting: Duration::ZERO,
            final_url: String::new(),
        }
    }

    #[test]
    fn captures_body_header_cookie_status() {
        let res = response(
            r#"{"data":{"token":"t1","list":[{"id":7}]}}"#,
            vec![("X-Trace", "abc"), ("Set-Cookie", "session=s9; Path=/; HttpOnly")],
        );
        assert_eq!(capture("body.data.token", &res).as_deref(), Some("t1"));
        assert_eq!(capture("body.data.list[0].id", &res).as_deref(), Some("7"));
        assert_eq!(capture("header.x-trace", &res).as_deref(), Some("abc"));
        assert_eq!(capture("cookie.session", &res).as_deref(), Some("s9"));
        assert_eq!(capture("status", &res).as_deref(), Some("200"));
        assert_eq!(capture("body.missing", &res), None);
    }

    #[test]
    fn reads_vector_extract_and_capture_keys() {
        let vector: crate::model::ChainStep = serde_yaml_ng::from_str("request: a\nextract: {t: body.x}").unwrap();
        let ours: crate::model::ChainStep = serde_yaml_ng::from_str("request: a\ncapture: {t: body.x}").unwrap();
        assert_eq!(vector.capture, ours.capture);
    }
}
