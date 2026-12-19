//! Import Postman v2.1 collections and environments.
//!
//! Folders become folders, requests become request files. Postman scripts are
//! JavaScript, so they are kept on disk (not run) for porting to Rhai.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::model::*;
use crate::workspace::{slug, write_yaml};

#[derive(Debug, Default)]
pub struct ImportReport {
    pub requests: usize,
    pub folders: usize,
    pub scripts_to_port: usize,
}

/// Write a Postman collection into `project_root` (OpenCollection layout).
pub fn import_collection(json: &str, project_root: &Path) -> Result<ImportReport> {
    let root: Value = serde_json::from_str(json).context("not valid JSON")?;
    let schema = root.pointer("/info/schema").and_then(Value::as_str).unwrap_or("");
    if !schema.contains("v2.") {
        bail!("only Postman collection v2.0/v2.1 files are supported");
    }

    let name = str_at(&root, "/info/name").unwrap_or("Imported");
    let requests_dir = project_root.join("requests");
    let mut report = ImportReport::default();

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
        let env = EnvironmentFile { name: "Postman".into(), variables: vars.iter().filter_map(var_from).collect(), ..Default::default() };
        write_yaml(&project_root.join("environments").join("postman.yml"), &env)?;
    }

    if let Some(items) = root.get("item").and_then(Value::as_array) {
        import_items(items, &requests_dir, &mut report)?;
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
    let url = match request.get("url") {
        Some(Value::String(s)) => s.clone(),
        Some(obj) => str_at(obj, "/raw").unwrap_or_default().to_string(),
        None => String::new(),
    };
    let headers = request.get("header").and_then(Value::as_array).map(|list| list.iter().filter_map(kv_from).collect()).unwrap_or_default();

    HttpSpec {
        method: str_at(request, "/method").unwrap_or("GET").to_uppercase(),
        url,
        headers,
        body: request.get("body").and_then(body_from),
        auth: Some(request.get("auth").and_then(auth_from).unwrap_or_else(|| AuthSpec::Mode("inherit".into()))),
        ..Default::default()
    }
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
}
