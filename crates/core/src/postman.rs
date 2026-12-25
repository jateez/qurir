//! Postman v2.1 collections and environments, both ways.
//!
//! Import: folders become folders, requests become request files. Postman
//! scripts are JavaScript, so they are kept on disk (not run) for porting to
//! Rhai. Export: the reverse, with base URLs and folder prefixes written into
//! each URL (Postman has neither), JavaScript scripts kept, Rhai ones left out.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};

use crate::model::*;
use crate::workspace::{slug, write_yaml, Workspace};

#[derive(Debug, Default)]
pub struct ImportReport {
    pub requests: usize,
    pub folders: usize,
    pub scripts_to_port: usize,
}

/// Write a Postman collection into `project_root` (OpenCollection layout).
///
/// If `project_root` already has requests, the new collection is imported into
/// its own top-level subfolder (`requests/<collection-slug>/`) with a
/// `folder.yml` for collection auth/scripts so existing collections and
/// `opencollection.yml` are never overwritten.
pub fn import_collection(json: &str, project_root: &Path) -> Result<ImportReport> {
    let root: Value = serde_json::from_str(json).context("not valid JSON")?;
    let schema = root.pointer("/info/schema").and_then(Value::as_str).unwrap_or("");
    if !schema.contains("v2.") {
        bail!("only Postman collection v2.0/v2.1 files are supported");
    }

    let name = str_at(&root, "/info/name").unwrap_or("Imported");
    let requests_dir = project_root.join("requests");
    let mut report = ImportReport::default();

    let existing = Workspace::load(project_root).is_ok_and(|ws| !ws.requests.is_empty());
    let target_dir = if existing {
        let mut base = slug(name);
        if base.is_empty() {
            base = "imported".into();
        }
        let mut folder_slug = base.clone();
        let mut n = 2;
        while requests_dir.join(&folder_slug).exists() {
            folder_slug = format!("{base}-{n}");
            n += 1;
        }
        let dir = requests_dir.join(&folder_slug);
        let folder = ItemFile {
            info: Info { name: name.into(), kind: "folder".into(), ..Default::default() },
            request: Some(Defaults { auth: root.get("auth").and_then(auth_from), ..Default::default() }),
            runtime: scripts_from(&root, &mut report),
            ..Default::default()
        };
        write_yaml(&dir.join("folder.yml"), &folder)?;
        report.folders += 1;

        if let Some(vars) = root.get("variable").and_then(Value::as_array) {
            let variables: Vec<EnvVar> = vars.iter().filter_map(var_from).collect();
            if !variables.is_empty() {
                let env = EnvironmentFile { name: format!("{name} (Postman)"), variables, ..Default::default() };
                write_yaml(&project_root.join("environments").join(format!("{folder_slug}-postman.yml")), &env)?;
            }
        }
        dir
    } else {
        let collection = CollectionFile {
            opencollection: Some("1.0.0".into()),
            info: Info { name: name.into(), ..Default::default() },
            request: Some(Defaults { auth: root.get("auth").and_then(auth_from), ..Default::default() }),
            runtime: scripts_from(&root, &mut report),
            ..Default::default()
        };
        write_yaml(&project_root.join("opencollection.yml"), &collection)?;

        // Collection variables become a "Postman" environment.
        if let Some(vars) = root.get("variable").and_then(Value::as_array) {
            let env =
                EnvironmentFile { name: "Postman".into(), variables: vars.iter().filter_map(var_from).collect(), ..Default::default() };
            write_yaml(&project_root.join("environments").join("postman.yml"), &env)?;
        }
        requests_dir
    };

    if let Some(items) = root.get("item").and_then(Value::as_array) {
        import_items(items, &target_dir, &mut report)?;
    }
    Ok(report)
}

fn import_items(items: &[Value], dir: &Path, report: &mut ImportReport) -> Result<()> {
    let mut used = std::collections::HashSet::new();
    for (index, item) in items.iter().enumerate() {
        let name = item.get("name").and_then(Value::as_str).unwrap_or("untitled");
        let file_slug = unique(slug(name), &mut used);

        if let Some(children) = item.get("item").and_then(Value::as_array) {
            let folder_dir = dir.join(&file_slug);
            let folder = ItemFile {
                info: Info { name: name.into(), kind: "folder".into(), seq: Some(index as f64 + 1.0), ..Default::default() },
                request: Some(Defaults { auth: item.get("auth").and_then(auth_from), ..Default::default() }),
                runtime: scripts_from(item, report),
                ..Default::default()
            };
            write_yaml(&folder_dir.join("folder.yml"), &folder)?;
            report.folders += 1;
            import_items(children, &folder_dir, report)?;
        } else if let Some(request) = item.get("request") {
            let file = ItemFile {
                info: Info { name: name.into(), kind: "http".into(), seq: Some(index as f64 + 1.0), ..Default::default() },
                http: Some(http_from(request)),
                runtime: scripts_from(item, report),
                samples: item
                    .get("response")
                    .and_then(Value::as_array)
                    .map(|list| list.iter().filter_map(sample_from).collect())
                    .unwrap_or_default(),
                ..Default::default()
            };
            write_yaml(&dir.join(format!("{file_slug}.yml")), &file)?;
            report.requests += 1;
        }
    }
    Ok(())
}

fn http_from(request: &Value) -> HttpSpec {
    // A request can be a bare URL string.
    if let Some(url) = request.as_str() {
        return HttpSpec { method: "GET".into(), url: url.into(), ..Default::default() };
    }
    let (url, params) = match request.get("url") {
        Some(Value::String(s)) => (s.clone(), Vec::new()),
        Some(obj) => {
            let raw = str_at(obj, "/raw").unwrap_or_default();
            let params: Vec<KeyValue> =
                obj.get("query").and_then(Value::as_array).map(|list| list.iter().filter_map(kv_from).collect()).unwrap_or_default();
            let clean_url = if !params.is_empty() { strip_query(raw) } else { raw.to_string() };
            (clean_url, params)
        }
        None => (String::new(), Vec::new()),
    };
    let headers = request.get("header").and_then(Value::as_array).map(|list| list.iter().filter_map(kv_from).collect()).unwrap_or_default();

    HttpSpec {
        method: str_at(request, "/method").unwrap_or("GET").to_uppercase(),
        url,
        params,
        headers,
        body: request.get("body").and_then(body_from),
        auth: Some(request.get("auth").and_then(auth_from).unwrap_or_else(|| AuthSpec::Mode("inherit".into()))),
        ..Default::default()
    }
}

/// Remove the `?query` portion of a URL (keeping any `#fragment`), used when
/// query parameters are stored structurally in `HttpSpec::params`.
fn strip_query(raw: &str) -> String {
    match raw.find('?') {
        Some(q) => match raw[q..].find('#') {
            Some(hash) => format!("{}{}", &raw[..q], &raw[q + hash..]),
            None => raw[..q].to_string(),
        },
        None => raw.to_string(),
    }
}

/// A saved Postman example response.
fn sample_from(v: &Value) -> Option<Sample> {
    Some(Sample {
        name: str_at(v, "/name").unwrap_or("Example").into(),
        request: None,
        response: SampleResponse {
            status: v.get("code").and_then(Value::as_u64).and_then(|c| u16::try_from(c).ok()).unwrap_or(0),
            headers: v.get("header").and_then(Value::as_array).map(|l| l.iter().filter_map(kv_from).collect()).unwrap_or_default(),
            body: str_at(v, "/body").unwrap_or("").into(),
        },
    })
}

fn body_from(body: &Value) -> Option<Body> {
    let mode = body.get("mode")?.as_str()?;
    let fields = |key: &str| -> Vec<FormField> {
        body.get(key)
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|f| FormField {
                        name: str_at(f, "/key").unwrap_or("").into(),
                        value: str_at(f, "/value").or_else(|| str_at(f, "/src")).unwrap_or("").into(),
                        kind: (str_at(f, "/type") == Some("file")).then(|| "file".to_string()),
                        disabled: f.get("disabled").and_then(Value::as_bool).unwrap_or(false),
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let body = match mode {
        "raw" => {
            let language = str_at(body, "/options/raw/language").unwrap_or("text");
            let kind = match language {
                "json" | "xml" | "html" => language,
                _ => "text",
            };
            Body { kind: kind.into(), data: Some(BodyData::Text(str_at(body, "/raw").unwrap_or("").into())) }
        }
        "urlencoded" => Body { kind: "form-urlencoded".into(), data: Some(BodyData::Fields(fields("urlencoded"))) },
        "formdata" => Body { kind: "multipart-form".into(), data: Some(BodyData::Fields(fields("formdata"))) },
        "file" => Body { kind: "file".into(), data: Some(BodyData::Text(str_at(body, "/file/src").unwrap_or("").into())) },
        _ => return None,
    };
    Some(body)
}

fn auth_from(auth: &Value) -> Option<AuthSpec> {
    // Postman stores auth params as [{key, value}] under the type's name.
    let kind = auth.get("type")?.as_str()?;
    let param = |name: &str| -> String {
        auth.get(kind)
            .and_then(Value::as_array)
            .and_then(|list| list.iter().find(|p| str_at(p, "/key") == Some(name)))
            .and_then(|p| p.get("value"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let config = match kind {
        "noauth" => AuthConfig::None,
        "bearer" => AuthConfig::Bearer { token: param("token") },
        "basic" => AuthConfig::Basic { username: param("username"), password: param("password") },
        "apikey" => AuthConfig::ApiKey {
            key: param("key"),
            value: param("value"),
            placement: (param("in") == "query").then(|| "query".to_string()),
        },
        _ => return None,
    };
    Some(AuthSpec::Config(config))
}

fn scripts_from(item: &Value, report: &mut ImportReport) -> Option<Runtime> {
    let events = item.get("event")?.as_array()?;
    let mut scripts = Vec::new();
    for event in events {
        let kind = match str_at(event, "/listen") {
            Some("prerequest") => crate::script::BEFORE,
            Some("test") => crate::script::AFTER,
            _ => continue,
        };
        let code = match event.pointer("/script/exec") {
            Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
            Some(Value::String(s)) => s.clone(),
            _ => continue,
        };
        if code.trim().is_empty() {
            continue;
        }
        report.scripts_to_port += 1;
        scripts.push(Script { kind: kind.into(), code, lang: None });
    }
    (!scripts.is_empty()).then(|| Runtime { scripts, ..Default::default() })
}

/// Import a Postman environment export as an environment file.
pub fn import_environment(json: &str, project_root: &Path) -> Result<String> {
    let root: Value = serde_json::from_str(json).context("not valid JSON")?;
    let name = str_at(&root, "/name").unwrap_or("Imported").to_string();
    let variables = root.get("values").and_then(Value::as_array).map(|v| v.iter().filter_map(var_from).collect()).unwrap_or_default();
    let env = EnvironmentFile { name: name.clone(), variables, ..Default::default() };
    write_yaml(&project_root.join("environments").join(format!("{}.yml", slug(&name))), &env)?;
    Ok(name)
}

fn var_from(v: &Value) -> Option<EnvVar> {
    let name = str_at(v, "/key")?.to_string();
    let secret = str_at(v, "/type") == Some("secret");
    Some(EnvVar {
        name,
        // Secret values are not written to YAML; set them in the app (keychain).
        value: if secret { None } else { v.get("value").map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())) },
        store: secret.then(|| "keychain".to_string()),
        secret: false,
        disabled: v.get("enabled").and_then(Value::as_bool).map(|e| !e).unwrap_or(false),
    })
}

fn kv_from(v: &Value) -> Option<KeyValue> {
    Some(KeyValue {
        name: str_at(v, "/key")?.into(),
        value: str_at(v, "/value").unwrap_or("").into(),
        disabled: v.get("disabled").and_then(Value::as_bool).unwrap_or(false),
    })
}

fn str_at<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer)?.as_str()
}

fn unique(base: String, used: &mut std::collections::HashSet<String>) -> String {
    let base = if base.is_empty() { "item".to_string() } else { base };
    let mut name = base.clone();
    let mut n = 2;
    while !used.insert(name.clone()) {
        name = format!("{base}-{n}");
        n += 1;
    }
    name
}

// ---------------------------------------------------------------- export

const SCHEMA: &str = "https://schema.getpostman.com/json/collection/v2.1.0/collection.json";

#[derive(Debug, Default)]
pub struct ExportReport {
    pub files: Vec<PathBuf>,
    pub requests: usize,
    /// Rhai scripts have no Postman equivalent and are left out.
    pub rhai_scripts_skipped: usize,
}

/// Write the workspace as `<name>.postman_collection.json`, and each
/// environment as `<env>.postman_environment.json`, into `dir`. Secret
/// values are never written; Postman gets the names, marked secret.
pub fn export_workspace(workspace: &Workspace, dir: &Path) -> Result<ExportReport> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let mut report = ExportReport::default();
    let collection = export_collection(workspace, &mut report);
    let name = slug(&workspace.name());
    let name = if name.is_empty() { "workspace".to_string() } else { name };
    let path = dir.join(format!("{name}.postman_collection.json"));
    std::fs::write(&path, serde_json::to_string_pretty(&collection)?)?;
    report.files.push(path);
    for env in &workspace.environments {
        let path = dir.join(format!("{}.postman_environment.json", slug(&env.file.name)));
        std::fs::write(&path, serde_json::to_string_pretty(&export_environment(&env.file))?)?;
        report.files.push(path);
    }
    Ok(report)
}

pub fn export_collection(workspace: &Workspace, report: &mut ExportReport) -> Value {
    // Requests are sorted folder first, so each folder's items are grouped.
    let mut root = Folder::default();
    for entry in &workspace.requests {
        let mut folder = &mut root;
        let mut path = String::new();
        for part in entry.folder().split('/').filter(|p| !p.is_empty()) {
            path = if path.is_empty() { part.to_string() } else { format!("{path}/{part}") };
            folder = folder.children.entry(part.to_string()).or_insert_with(|| Folder { id: path.clone(), ..Default::default() });
        }
        folder.items.push(export_request(workspace, entry, report));
        report.requests += 1;
    }

    let mut out = Map::new();
    out.insert("info".into(), json!({ "name": workspace.name(), "schema": SCHEMA }));
    out.insert("item".into(), Value::Array(root.into_items(workspace, report)));
    let defaults = workspace.collection.request.as_ref();
    if let Some(auth) = defaults.and_then(|d| d.auth.as_ref()).and_then(auth_to) {
        out.insert("auth".into(), auth);
    }
    if let Some(events) = events_to(workspace.collection.runtime.as_ref().map(|r| r.scripts.as_slice()).unwrap_or(&[]), report) {
        out.insert("event".into(), events);
    }
    Value::Object(out)
}

#[derive(Default)]
struct Folder {
    id: String,
    children: BTreeMap<String, Folder>,
    items: Vec<Value>,
}

impl Folder {
    fn into_items(self, workspace: &Workspace, report: &mut ExportReport) -> Vec<Value> {
        let mut items = Vec::new();
        for (part, child) in self.children {
            let file = workspace.folders.get(&child.id);
            let name = file.map(|f| f.info.name.clone()).filter(|n| !n.is_empty()).unwrap_or(part);
            let mut folder = Map::new();
            folder.insert("name".into(), Value::String(name));
            if let Some(auth) = file.and_then(|f| f.request.as_ref()).and_then(|d| d.auth.as_ref()).and_then(auth_to) {
                folder.insert("auth".into(), auth);
            }
            if let Some(events) = file.and_then(|f| events_to(f.scripts(), report)) {
                folder.insert("event".into(), events);
            }
            folder.insert("item".into(), Value::Array(child.into_items(workspace, report)));
            items.push(Value::Object(folder));
        }
        items.extend(self.items);
        items
    }
}

fn export_request(workspace: &Workspace, entry: &crate::workspace::RequestEntry, report: &mut ExportReport) -> Value {
    let http = entry.http();
    // Headers the request inherits from its folders and the collection
    // (Postman has no folder headers), then its own switched-off ones.
    let resolved = workspace.resolve(&entry.id, &http);
    let mut headers: Vec<Value> = resolved.headers.iter().map(kv_to).collect();
    headers.extend(http.headers.iter().filter(|h| h.disabled).map(kv_to));

    let mut request = Map::new();
    request.insert("method".into(), Value::String(http.method.to_uppercase()));
    request.insert("header".into(), Value::Array(headers));
    request.insert("url".into(), url_to(&workspace.full_url(&entry.id, &http.url), &http.params));
    if let Some(body) = http.body.as_ref().and_then(body_to) {
        request.insert("body".into(), body);
    }
    if let Some(auth) = http.auth.as_ref().and_then(auth_to) {
        request.insert("auth".into(), auth);
    }

    let mut item = Map::new();
    item.insert("name".into(), Value::String(entry.name().to_string()));
    item.insert("request".into(), Value::Object(request.clone()));
    if let Some(events) = events_to(entry.file.scripts(), report) {
        item.insert("event".into(), events);
    }
    let responses: Vec<Value> = entry
        .file
        .samples
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "originalRequest": Value::Object(request.clone()),
                "code": s.response.status,
                "header": s.response.headers.iter().map(kv_to).collect::<Vec<_>>(),
                "body": s.response.body,
            })
        })
        .collect();
    if !responses.is_empty() {
        item.insert("response".into(), Value::Array(responses));
    }
    Value::Object(item)
}

fn kv_to(kv: &KeyValue) -> Value {
    let mut v = json!({ "key": kv.name, "value": kv.value });
    if kv.disabled {
        v["disabled"] = Value::Bool(true);
    }
    v
}

/// The query goes in `raw` (switched-on params) and in `query` (all of them).
fn url_to(url: &str, params: &[KeyValue]) -> Value {
    let on: Vec<String> = params.iter().filter(|p| !p.disabled).map(|p| format!("{}={}", p.name, p.value)).collect();
    let raw = if on.is_empty() { url.to_string() } else { format!("{url}{}{}", if url.contains('?') { '&' } else { '?' }, on.join("&")) };
    if params.is_empty() {
        json!({ "raw": raw })
    } else {
        json!({ "raw": raw, "query": params.iter().map(kv_to).collect::<Vec<_>>() })
    }
}

fn body_to(body: &Body) -> Option<Value> {
    let fields = |file_aware: bool| -> Vec<Value> {
        body.fields()
            .iter()
            .map(|f| {
                let mut v = if file_aware && f.kind.as_deref() == Some("file") {
                    json!({ "key": f.name, "type": "file", "src": f.value })
                } else if file_aware {
                    json!({ "key": f.name, "value": f.value, "type": "text" })
                } else {
                    json!({ "key": f.name, "value": f.value })
                };
                if f.disabled {
                    v["disabled"] = Value::Bool(true);
                }
                v
            })
            .collect()
    };
    Some(match body.kind.as_str() {
        "form-urlencoded" => json!({ "mode": "urlencoded", "urlencoded": fields(false) }),
        "multipart-form" => json!({ "mode": "formdata", "formdata": fields(true) }),
        "file" => json!({ "mode": "file", "file": { "src": body.text() } }),
        "none" => return None,
        kind => {
            let language = if matches!(kind, "json" | "xml" | "html") { kind } else { "text" };
            json!({ "mode": "raw", "raw": body.text(), "options": { "raw": { "language": language } } })
        }
    })
}

fn auth_to(auth: &AuthSpec) -> Option<Value> {
    let config = match auth {
        AuthSpec::Config(config) => config,
        AuthSpec::Mode(mode) if mode == "none" => &AuthConfig::None,
        AuthSpec::Mode(_) => return None,
    };
    let params =
        |pairs: &[(&str, &str)]| -> Vec<Value> { pairs.iter().map(|(k, v)| json!({ "key": k, "value": v, "type": "string" })).collect() };
    Some(match config {
        AuthConfig::Inherit => return None,
        AuthConfig::None => json!({ "type": "noauth" }),
        AuthConfig::Bearer { token } => json!({ "type": "bearer", "bearer": params(&[("token", token)]) }),
        AuthConfig::Basic { username, password } => {
            json!({ "type": "basic", "basic": params(&[("username", username), ("password", password)]) })
        }
        AuthConfig::ApiKey { key, value, placement } => {
            let place = placement.as_deref().unwrap_or("header");
            json!({ "type": "apikey", "apikey": params(&[("key", key), ("value", value), ("in", place)]) })
        }
        #[allow(unreachable_patterns)]
        _ => return None,
    })
}

/// JavaScript scripts as Postman events. Rhai can't run in Postman.
fn events_to(scripts: &[Script], report: &mut ExportReport) -> Option<Value> {
    let mut events = Vec::new();
    for script in scripts {
        if script.is_rhai() {
            report.rhai_scripts_skipped += 1;
            continue;
        }
        let listen = if script.kind == crate::script::AFTER { "test" } else { "prerequest" };
        let exec: Vec<&str> = script.code.lines().collect();
        events.push(json!({ "listen": listen, "script": { "type": "text/javascript", "exec": exec } }));
    }
    (!events.is_empty()).then_some(Value::Array(events))
}

pub fn export_environment(env: &EnvironmentFile) -> Value {
    let values: Vec<Value> = env
        .variables
        .iter()
        .map(|v| {
            let secret = v.is_secret();
            json!({
                "key": v.name,
                // Secrets stay in the credential store.
                "value": if secret { String::new() } else { v.value.clone().unwrap_or_default() },
                "type": if secret { "secret" } else { "default" },
                "enabled": !v.disabled,
            })
        })
        .collect();
    json!({ "name": env.name, "values": values, "_postman_variable_scope": "environment" })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;

    #[test]
    fn imports_folders_requests_auth_and_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let json = r#"{
          "info": {"name": "Demo", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
          "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{token}}"}]},
          "variable": [{"key": "baseUrl", "value": "https://api"}],
          "item": [{
            "name": "Auth",
            "item": [{
              "name": "Login",
              "event": [{"listen": "test", "script": {"exec": ["pm.environment.set('t', 1)"]}}],
              "request": {
                "method": "POST",
                "header": [{"key": "X-Client", "value": "demo"}],
                "url": {"raw": "{{baseUrl}}/auth/login"},
                "body": {"mode": "raw", "raw": "{\"u\":1}", "options": {"raw": {"language": "json"}}}
              }
            }]
          }]
        }"#;
        let report = import_collection(json, dir.path()).unwrap();
        assert_eq!((report.requests, report.folders, report.scripts_to_port), (1, 1, 1));

        let workspace = Workspace::load(dir.path()).unwrap();
        let login = workspace.request("auth/login").unwrap();
        let resolved = workspace.resolve(&login.id, &login.http());
        assert_eq!(resolved.url, "{{baseUrl}}/auth/login");
        assert_eq!(resolved.auth, AuthConfig::Bearer { token: "{{token}}".into() });
        assert_eq!(resolved.body.unwrap().kind, "json");
    }

    #[test]
    fn exports_what_postman_imports_back() {
        let source = tempfile::tempdir().unwrap();
        let root = source.path();
        Workspace::create(root, "Shop API").unwrap();
        std::fs::write(root.join("vector.yml"), "baseUrl: \"{{baseUrl}}\"\n").unwrap();
        std::fs::create_dir_all(root.join("requests/orders")).unwrap();
        std::fs::write(
            root.join("requests/orders/create.yml"),
            "info: {name: Create order, type: http}\nhttp:\n  method: POST\n  url: /orders\n  params: [{name: dry, value: '1'}]\n  headers: [{name: X-Client, value: demo}, {name: X-Debug, value: '1', disabled: true}]\n  body: {type: json, data: '{\"qty\": 2}'}\n  auth: {type: bearer, token: '{{token}}'}\nsamples:\n  - name: Created\n    response: {status: 201, body: '{\"id\": 7}'}\nruntime:\n  scripts:\n    - {type: after-response, code: 'vars.id = res.json().id;', lang: rhai}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("requests/orders/upload.yml"),
            "info: {name: Upload, type: http}\nhttp:\n  method: POST\n  url: /orders/scan\n  body:\n    type: multipart-form\n    data: [{name: note, value: hi}, {name: scan, value: /tmp/a.pdf, type: file}]\n",
        )
        .unwrap();
        std::fs::write(
            root.join("environments/dev.yml"),
            "name: dev\nvariables:\n  - {name: baseUrl, value: 'https://dev.api'}\n  - {name: token, store: keychain}\n",
        )
        .unwrap();
        let workspace = Workspace::load(root).unwrap();

        let out = tempfile::tempdir().unwrap();
        let report = export_workspace(&workspace, out.path()).unwrap();
        assert_eq!((report.requests, report.rhai_scripts_skipped, report.files.len()), (2, 1, 2));

        let collection = std::fs::read_to_string(&report.files[0]).unwrap();
        let json: Value = serde_json::from_str(&collection).unwrap();
        let create = &json["item"][0]["item"][0];
        assert_eq!(json["item"][0]["name"], "orders");
        assert_eq!(create["request"]["url"]["raw"], "{{baseUrl}}/orders?dry=1", "base URL and params in the URL");
        assert_eq!(create["response"][0]["code"], 201);
        assert!(create.get("event").is_none(), "Rhai scripts don't go to Postman");
        let env: Value = serde_json::from_str(&std::fs::read_to_string(&report.files[1]).unwrap()).unwrap();
        assert_eq!(env["values"][1]["type"], "secret");
        assert_eq!(env["values"][1]["value"], "", "secret values are never written");

        // Import it back: the same requests.
        let back = tempfile::tempdir().unwrap();
        let imported = import_collection(&collection, back.path()).unwrap();
        assert_eq!(imported.requests, 2);
        let again = Workspace::load(back.path()).unwrap();
        let create = again.request("orders/create-order").unwrap().http();
        assert_eq!(create.method, "POST");
        assert_eq!(create.url, "{{baseUrl}}/orders");
        assert_eq!(create.params, vec![KeyValue::new("dry", "1")]);
        assert_eq!(create.headers[0], KeyValue::new("X-Client", "demo"));
        assert!(create.headers[1].disabled);
        assert_eq!(create.body.unwrap().text(), "{\"qty\": 2}");
        assert_eq!(create.auth, Some(AuthSpec::Config(AuthConfig::Bearer { token: "{{token}}".into() })));
        assert_eq!(again.request("orders/create-order").unwrap().file.samples[0].response.status, 201, "examples come back as samples");
        let upload = again.request("orders/upload").unwrap().http();
        assert!(upload.body.unwrap().fields()[1].is_file());
    }

    #[test]
    fn importing_second_collection_creates_subfolder_without_clobbering() {
        let dir = tempfile::tempdir().unwrap();
        let first = r#"{
          "info": {"name": "Orders API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
          "item": [{"name": "List", "request": {"method": "GET", "url": {"raw": "{{baseUrl}}/orders?page=1", "query": [{"key": "page", "value": "1"}, {"key": "debug", "value": "1", "disabled": true}]}}}]
        }"#;
        let second = r#"{
          "info": {"name": "Billing API", "schema": "https://schema.getpostman.com/json/collection/v2.1.0/collection.json"},
          "auth": {"type": "bearer", "bearer": [{"key": "token", "value": "{{billingToken}}"}]},
          "item": [{"name": "Invoices", "request": {"method": "GET", "url": {"raw": "{{baseUrl}}/invoices"}}}]
        }"#;
        import_collection(first, dir.path()).unwrap();
        import_collection(second, dir.path()).unwrap();

        let ws = Workspace::load(dir.path()).unwrap();
        assert_eq!(ws.name(), "Orders API", "first collection metadata stays intact");
        let list = ws.request("list").unwrap().http();
        assert_eq!(list.url, "{{baseUrl}}/orders");
        assert_eq!(list.params.len(), 2);
        assert!(list.params[1].disabled, "disabled query params preserved");

        let inv = ws.request("billing-api/invoices").unwrap();
        let resolved = ws.resolve(&inv.id, &inv.http());
        assert_eq!(resolved.auth, AuthConfig::Bearer { token: "{{billingToken}}".into() });
    }
}
