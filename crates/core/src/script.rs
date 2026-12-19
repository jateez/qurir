//! Rhai scripts that run before a request and after its response.
//!
//! Inside a script:
//! ```rhai
//! // before-request
//! let sig = hmac_sha256(vars.secret, req.body + timestamp_ms());
//! req.set_header("X-Hmac", sig);
//!
//! // after-response
//! let body = res.json();
//! vars.token = body.data.token;
//! ```
//! `vars` is a map of the current variables; changes are kept.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use rhai::{Dynamic, Engine, Map, Scope};
use sha2::{Digest, Sha256, Sha512};

use crate::http::Response;
use crate::model::Script;
use crate::request::PreparedRequest;
use crate::vars::Vars;

pub const BEFORE: &str = "before-request";
pub const AFTER: &str = "after-response";

/// What running scripts produced: `print` output and notes.
#[derive(Debug, Default, Clone)]
pub struct ScriptOutput {
    pub logs: Vec<String>,
}

#[derive(Debug, Clone)]
struct ScriptRequest(PreparedRequest);

#[derive(Debug, Clone)]
struct ScriptResponse {
    status: i64,
    body: String,
    headers: Vec<(String, String)>,
}

/// Run every `before-request` script in order; they may change `req` and `vars`.
pub fn run_before(scripts: &[Script], req: &mut PreparedRequest, vars: &mut Vars) -> Result<ScriptOutput> {
    let mut output = ScriptOutput::default();
    for script in scripts.iter().filter(|s| s.kind == BEFORE) {
        if !script.is_rhai() {
            output.logs.push("skipped a JavaScript before-request script (only Rhai runs here)".into());
            continue;
        }
        let mut scope = Scope::new();
        scope.push("req", ScriptRequest(req.clone()));
        scope.push("vars", vars_to_map(vars));
        output.logs.extend(eval(&script.code, &mut scope)?);

        if let Some(updated) = scope.get_value::<ScriptRequest>("req") {
            *req = updated.0;
        }
        read_back_vars(&scope, vars);
    }
    Ok(output)
}

/// Run every `after-response` script in order; they may change `vars`.
pub fn run_after(scripts: &[Script], req: &PreparedRequest, res: &Response, vars: &mut Vars) -> Result<ScriptOutput> {
    let mut output = ScriptOutput::default();
    let script_res = ScriptResponse { status: res.status as i64, body: res.text(), headers: res.headers.clone() };
    for script in scripts.iter().filter(|s| s.kind == AFTER) {
        if !script.is_rhai() {
            output.logs.push("skipped a JavaScript after-response script (only Rhai runs here)".into());
            continue;
        }
        let mut scope = Scope::new();
        scope.push("req", ScriptRequest(req.clone()));
        scope.push("res", script_res.clone());
        scope.push("vars", vars_to_map(vars));
        output.logs.extend(eval(&script.code, &mut scope)?);
        read_back_vars(&scope, vars);
    }
    Ok(output)
}

fn eval(code: &str, scope: &mut Scope) -> Result<Vec<String>> {
    // The log buffer is shared with the print callback only for the life of
    // this engine, so no reference outlives this call.
    let logs = Rc::new(RefCell::new(Vec::new()));
    let mut engine = new_engine();
    let sink = Rc::clone(&logs);
    engine.on_print(move |text| sink.borrow_mut().push(text.to_string()));
    let sink = Rc::clone(&logs);
    engine.on_debug(move |text, _, _| sink.borrow_mut().push(text.to_string()));

    engine.run_with_scope(scope, code).map_err(|e| anyhow!("script error: {e}"))?;
    drop(engine);
    Ok(Rc::try_unwrap(logs).map(RefCell::into_inner).unwrap_or_default())
}

fn new_engine() -> Engine {
    let mut engine = Engine::new();

    // Limits keep a bad script from hanging the app or eating memory.
    engine.set_max_operations(5_000_000);
    engine.set_max_call_levels(64);
    engine.set_max_expr_depths(64, 64);
    engine.set_max_string_size(8 * 1024 * 1024);
    engine.set_max_array_size(100_000);
    engine.set_max_map_size(100_000);

    engine
        .register_type_with_name::<ScriptRequest>("Request")
        .register_get_set(
            "method",
            |r: &mut ScriptRequest| r.0.method.clone(),
            |r: &mut ScriptRequest, v: String| r.0.method = v.to_uppercase(),
        )
        .register_get_set("url", |r: &mut ScriptRequest| r.0.url.clone(), |r: &mut ScriptRequest, v: String| r.0.url = v)
        .register_get_set(
            "body",
            |r: &mut ScriptRequest| r.0.body_text().to_string(),
            |r: &mut ScriptRequest, v: String| r.0.body = crate::request::PreparedBody::Text(v),
        )
        .register_fn("header", |r: &mut ScriptRequest, name: &str| r.0.header(name).unwrap_or("").to_string())
        .register_fn("set_header", |r: &mut ScriptRequest, name: &str, value: &str| r.0.set_header(name, value))
        .register_fn("remove_header", |r: &mut ScriptRequest, name: &str| r.0.remove_header(name))
        .register_fn("json", |r: &mut ScriptRequest| json_parse(r.0.body_text()));

    engine
        .register_type_with_name::<ScriptResponse>("Response")
        .register_get("status", |r: &mut ScriptResponse| r.status)
        .register_get("body", |r: &mut ScriptResponse| r.body.clone())
        .register_fn("header", |r: &mut ScriptResponse, name: &str| {
            r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.clone()).unwrap_or_default()
        })
        .register_fn("json", |r: &mut ScriptResponse| json_parse(&r.body));

    register_helpers(&mut engine);
    engine
}

fn register_helpers(engine: &mut Engine) {
    use base64::engine::general_purpose::STANDARD as B64;
    engine
        .register_fn("uuid", || uuid::Uuid::new_v4().to_string())
        .register_fn("uuid_v7", || uuid::Uuid::now_v7().to_string())
        .register_fn("timestamp", || now().as_secs() as i64)
        .register_fn("timestamp_ms", || now().as_millis() as i64)
        .register_fn("base64_encode", |s: &str| B64.encode(s))
        .register_fn("base64_decode", |s: &str| B64.decode(s).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default())
        .register_fn("url_encode", |s: &str| urlencoding::encode(s).into_owned())
        .register_fn("sha256", |s: &str| hex::encode(Sha256::digest(s.as_bytes())))
        .register_fn("sha512", |s: &str| hex::encode(Sha512::digest(s.as_bytes())))
        .register_fn("md5", |s: &str| hex::encode(md5::Md5::digest(s.as_bytes())))
        .register_fn("hmac_sha256", |key: &str, msg: &str| hmac_hex::<Hmac<Sha256>>(key, msg))
        .register_fn("hmac_sha512", |key: &str, msg: &str| hmac_hex::<Hmac<Sha512>>(key, msg))
        .register_fn("json_parse", |s: &str| json_parse(s))
        .register_fn("json_stringify", |v: Dynamic| json_stringify(&v));
}

fn now() -> std::time::Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

fn hmac_hex<M: Mac + hmac::digest::KeyInit>(key: &str, msg: &str) -> String {
    let mut mac = <M as hmac::digest::KeyInit>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key length");
    mac.update(msg.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// JSON text to a Rhai value; `()` when the text is not JSON.
fn json_parse(text: &str) -> Dynamic {
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| rhai::serde::to_dynamic(v).ok()).unwrap_or(Dynamic::UNIT)
}

fn json_stringify(value: &Dynamic) -> String {
    rhai::serde::from_dynamic::<serde_json::Value>(value).map(|v| v.to_string()).unwrap_or_default()
}

fn vars_to_map(vars: &Vars) -> Map {
    vars.iter().map(|(k, v)| (k.as_str().into(), Dynamic::from(v.clone()))).collect()
}

/// Copy `vars` from the scope back. Non-string values are stored as text;
/// keys set to `()` are removed.
fn read_back_vars(scope: &Scope, vars: &mut Vars) {
    let Some(map) = scope.get_value::<Map>("vars") else { return };
    vars.clear();
    for (key, value) in map {
        if value.is_unit() {
            continue;
        }
        let text = match value.clone().into_immutable_string() {
            Ok(s) => s.to_string(),
            Err(_) => value.to_string(),
        };
        vars.insert(key.to_string(), text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::ResponseBody;
    use crate::request::PreparedBody;

    fn rhai(kind: &str, code: &str) -> Script {
        Script { kind: kind.into(), code: code.into(), lang: Some("rhai".into()) }
    }

    fn request() -> PreparedRequest {
        PreparedRequest {
            method: "POST".into(),
            url: "https://api/x".into(),
            headers: vec![],
            body: PreparedBody::Text(r#"{"a":1}"#.into()),
        }
    }

    #[test]
    fn before_script_sets_header_and_vars() {
        let mut req = request();
        let mut vars = Vars::from([("secret".to_string(), "k".to_string())]);
        let script = rhai(
            BEFORE,
            r#"
            req.set_header("X-Sig", hmac_sha256(vars.secret, req.body));
            vars.seen = "yes";
            print("signed");
        "#,
        );
        let out = run_before(&[script], &mut req, &mut vars).unwrap();
        assert_eq!(req.header("x-sig").unwrap().len(), 64);
        assert_eq!(vars["seen"], "yes");
        assert_eq!(out.logs, vec!["signed"]);
    }

    #[test]
    fn after_script_extracts_from_json() {
        let req = request();
        let res = Response {
            status: 200,
            reason: "OK".into(),
            headers: vec![],
            body: ResponseBody::Memory(br#"{"data":{"token":"abc","n":3}}"#.to_vec()),
            elapsed: Default::default(),
            waiting: Default::default(),
            final_url: String::new(),
        };
        let mut vars = Vars::new();
        let script = rhai(AFTER, "let d = res.json().data; vars.token = d.token; vars.n = d.n;");
        run_after(&[script], &req, &res, &mut vars).unwrap();
        assert_eq!(vars["token"], "abc");
        assert_eq!(vars["n"], "3");
    }

    #[test]
    fn javascript_is_skipped_and_runaway_scripts_stop() {
        let mut req = request();
        let mut vars = Vars::new();
        let js = Script { kind: BEFORE.into(), code: "req.setHeader('a','b')".into(), lang: None };
        let out = run_before(&[js], &mut req, &mut vars).unwrap();
        assert!(out.logs[0].contains("JavaScript"));

        let forever = rhai(BEFORE, "loop { }");
        assert!(run_before(&[forever], &mut req, &mut vars).is_err());
    }
}
