//! A request as plain text you edit with vim motions, and back.
//!
//! - URL line: `POST {{baseUrl}}/auth/login`
//! - Headers: one `Name: value` per line
//! - Params: one `name=value` per line
//! - Form bodies: one `name=value` (or `name=@path` for a file) per line
//!
//! A line starting with `#` is kept but switched off.
//!
//! The body's type (`json`, `form-urlencoded`, `multipart-form`, ...) decides
//! whether the body text is sent as is or read as form fields.

use qurir_core::model::{AuthConfig, AuthSpec, Body, BodyData, FormField, HttpSpec, KeyValue};

pub const METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// Auth types: the stored name and what the Auth tab's dropdown says.
pub const AUTH_TYPES: &[(&str, &str)] =
    &[("inherit", "Inherit from folder"), ("none", "No auth"), ("bearer", "Bearer token"), ("basic", "Basic auth"), ("apikey", "API key")];

/// The rows an auth type's table has, in order.
pub fn auth_fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "bearer" => &["token"],
        "basic" => &["username", "password"],
        "apikey" => &["key", "value", "add to"],
        _ => &[],
    }
}

pub fn is_method(word: &str) -> bool {
    METHODS.contains(&word.to_ascii_uppercase().as_str())
}

/// The four texts the request editors show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RequestText {
    pub url: String,
    pub headers: String,
    pub params: String,
    pub body: String,
    /// The body type; `None` means guess from the text.
    pub body_kind: Option<String>,
    /// One of [`AUTH_TYPES`]; empty means `inherit`.
    pub auth_kind: String,
    /// The auth's fields, one `name: value` per line.
    pub auth: String,
}

impl RequestText {
    pub fn from_spec(http: &HttpSpec) -> Self {
        let body = match &http.body {
            Some(Body { data: Some(BodyData::Fields(fields)), .. }) => fields_text(fields),
            Some(body) => body.text().to_string(),
            None => String::new(),
        };
        Self {
            url: format!("{} {}", http.method, http.url),
            headers: pairs_text(&http.headers, ": "),
            params: pairs_text(&http.params, "="),
            body,
            body_kind: http.body.as_ref().map(|b| b.kind.clone()),
            auth_kind: auth_kind(http.auth.as_ref()).to_string(),
            auth: auth_text(http.auth.as_ref()),
        }
    }

    /// Write the edited text back into `http`, keeping everything the
    /// editors don't show (auth, body type, unknown keys).
    pub fn apply_to(&self, http: &mut HttpSpec) {
        let (method, url) = parse_url_line(&self.url);
        http.method = method;
        http.url = url;
        http.headers = parse_pairs(&self.headers, ':');
        http.params = parse_pairs(&self.params, '=');
        http.body = body_from_text(self.body_kind.as_deref(), http.body.take(), &self.body);
        http.auth = auth_from_text(&self.auth_kind, &self.auth, http.auth.take());
    }
}

fn auth_kind(auth: Option<&AuthSpec>) -> &'static str {
    match auth {
        None => "inherit",
        Some(AuthSpec::Mode(m)) if m == "none" => "none",
        Some(AuthSpec::Mode(_)) => "inherit",
        Some(AuthSpec::Config(c)) => match c {
            AuthConfig::None => "none",
            AuthConfig::Inherit => "inherit",
            AuthConfig::Bearer { .. } => "bearer",
            AuthConfig::Basic { .. } => "basic",
            AuthConfig::ApiKey { .. } => "apikey",
        },
    }
}

fn auth_text(auth: Option<&AuthSpec>) -> String {
    let rows: Vec<(&str, &str)> = match auth {
        Some(AuthSpec::Config(AuthConfig::Bearer { token })) => vec![("token", token)],
        Some(AuthSpec::Config(AuthConfig::Basic { username, password })) => vec![("username", username), ("password", password)],
        Some(AuthSpec::Config(AuthConfig::ApiKey { key, value, placement })) => {
            vec![("key", key), ("value", value), ("add to", placement.as_deref().unwrap_or("header"))]
        }
        _ => Vec::new(),
    };
    rows.iter().map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join("\n")
}

/// The auth for a type and its fields. Unchanged auth is kept exactly as
/// stored (`auth: inherit` stays a bare word, a missing one stays missing).
fn auth_from_text(kind: &str, text: &str, old: Option<AuthSpec>) -> Option<AuthSpec> {
    let kind = if kind.is_empty() { "inherit" } else { kind };
    if auth_kind(old.as_ref()) == kind && auth_text(old.as_ref()) == text {
        return old;
    }
    let fields = parse_pairs(text, ':');
    let get = |name: &str| fields.iter().find(|kv| kv.name.eq_ignore_ascii_case(name) && !kv.disabled).map(|kv| kv.value.clone());
    let field = |name: &str| get(name).unwrap_or_default();
    let config = match kind {
        "none" => AuthConfig::None,
        "bearer" => AuthConfig::Bearer { token: field("token") },
        "basic" => AuthConfig::Basic { username: field("username"), password: field("password") },
        "apikey" => AuthConfig::ApiKey {
            key: field("key"),
            value: field("value"),
            placement: get("add to").filter(|p| p.eq_ignore_ascii_case("query")).map(|_| "query".to_string()),
        },
        _ => return None,
    };
    Some(AuthSpec::Config(config))
}

/// A blank form for an auth type, keeping values the old one shares
/// (switching Bearer → API key keeps nothing; Basic → Basic keeps all).
pub fn auth_template(kind: &str, old_text: &str) -> String {
    let old = parse_pairs(old_text, ':');
    auth_fields(kind)
        .iter()
        .map(|name| {
            let value = old.iter().find(|kv| kv.name == *name).map(|kv| kv.value.as_str()).unwrap_or(match *name {
                "add to" => "header",
                _ => "",
            });
            format!("{name}: {value}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `POST https://x` → `("POST", "https://x")`; no method means GET.
pub fn parse_url_line(line: &str) -> (String, String) {
    let line = line.trim();
    match line.split_once(char::is_whitespace) {
        Some((first, rest)) if METHODS.contains(&first.to_ascii_uppercase().as_str()) => {
            (first.to_ascii_uppercase(), rest.trim().to_string())
        }
        _ if METHODS.contains(&line.to_ascii_uppercase().as_str()) => (line.to_ascii_uppercase(), String::new()),
        _ => ("GET".into(), line.to_string()),
    }
}

fn pairs_text(pairs: &[KeyValue], separator: &str) -> String {
    pairs
        .iter()
        .map(|kv| format!("{}{}{}{}", if kv.disabled { "# " } else { "" }, kv.name, separator, kv.value))
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_pairs(text: &str, separator: char) -> Vec<KeyValue> {
    text.lines()
        .filter_map(|line| {
            let (disabled, line) = match line.trim().strip_prefix('#') {
                Some(rest) => (true, rest.trim()),
                None => (false, line.trim()),
            };
            if line.is_empty() {
                return None;
            }
            let (name, value) = line.split_once(separator).unwrap_or((line, ""));
            Some(KeyValue { name: name.trim().to_string(), value: value.trim().to_string(), disabled })
        })
        .collect()
}

fn fields_text(fields: &[FormField]) -> String {
    fields
        .iter()
        .map(|f| {
            let off = if f.disabled { "# " } else { "" };
            let at = if f.is_file() { "@" } else { "" };
            format!("{off}{}={at}{}", f.name, f.value)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Body types whose text is `name=value` fields.
pub fn is_form(kind: &str) -> bool {
    matches!(kind, "form-urlencoded" | "multipart-form")
}

fn body_from_text(kind: Option<&str>, old: Option<Body>, text: &str) -> Option<Body> {
    let kind = kind.map(str::to_string).or_else(|| old.as_ref().map(|b| b.kind.clone()));
    if let Some(kind) = kind.clone().filter(|k| is_form(k)) {
        let fields = parse_pairs(text, '=')
            .into_iter()
            .map(|kv| match kv.value.strip_prefix('@') {
                Some(path) => FormField { name: kv.name, value: path.to_string(), kind: Some("file".into()), disabled: kv.disabled },
                None => FormField { name: kv.name, value: kv.value, kind: None, disabled: kv.disabled },
            })
            .collect();
        return Some(Body { kind, data: Some(BodyData::Fields(fields)) });
    }
    if text.trim().is_empty() {
        return old.filter(|b| b.kind == "file");
    }
    let kind = match kind {
        Some(k) if k != "none" => k,
        _ => guess_kind(text).into(),
    };
    Some(Body { kind, data: Some(BodyData::Text(text.to_string())) })
}

fn guess_kind(text: &str) -> &'static str {
    match text.trim_start().chars().next() {
        Some('{' | '[') => "json",
        Some('<') => "xml",
        _ => "text",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_line() {
        assert_eq!(parse_url_line("post {{baseUrl}}/login"), ("POST".into(), "{{baseUrl}}/login".into()));
        assert_eq!(parse_url_line("https://x.dev"), ("GET".into(), "https://x.dev".into()));
        assert_eq!(parse_url_line("DELETE"), ("DELETE".into(), String::new()));
    }

    #[test]
    fn round_trip_keeps_disabled_lines_and_body_type() {
        let mut http = HttpSpec {
            method: "POST".into(),
            url: "/login".into(),
            headers: vec![KeyValue::new("X-Client", "demo"), KeyValue { name: "X-Debug".into(), value: "1".into(), disabled: true }],
            params: vec![KeyValue::new("page", "1")],
            body: Some(Body { kind: "json".into(), data: Some(BodyData::Text("{\"a\":1}".into())) }),
            ..Default::default()
        };
        let text = RequestText::from_spec(&http);
        assert_eq!(text.url, "POST /login");
        assert_eq!(text.headers, "X-Client: demo\n# X-Debug: 1");
        assert_eq!(text.params, "page=1");

        let before = http.clone();
        text.apply_to(&mut http);
        assert_eq!(http, before);
    }

    #[test]
    fn form_bodies_and_files() {
        let mut http =
            HttpSpec { body: Some(Body { kind: "multipart-form".into(), data: Some(BodyData::Fields(vec![])) }), ..Default::default() };
        let text = RequestText { url: "POST /upload".into(), body: "name=card\nfile=@C:\\scan.pdf".into(), ..Default::default() };
        text.apply_to(&mut http);
        let fields = http.body.as_ref().unwrap().fields();
        assert_eq!(fields[1].value, "C:\\scan.pdf");
        assert!(fields[1].is_file());
        assert_eq!(RequestText::from_spec(&http).body, "name=card\nfile=@C:\\scan.pdf");
    }

    #[test]
    fn the_chosen_type_decides_the_body() {
        let mut http = HttpSpec { body: Some(Body { kind: "json".into(), data: Some(BodyData::Text("{}".into())) }), ..Default::default() };
        let text = RequestText {
            body: "user=me\nscan=@/home/me/id-card.pdf".into(),
            body_kind: Some("multipart-form".into()),
            ..Default::default()
        };
        text.apply_to(&mut http);
        let body = http.body.as_ref().unwrap();
        assert_eq!(body.kind, "multipart-form");
        assert_eq!(body.fields().len(), 2);
        assert_eq!(RequestText::from_spec(&http).body_kind.as_deref(), Some("multipart-form"));

        // And back to text: the same lines are sent as is.
        RequestText { body: "a=1".into(), body_kind: Some("text".into()), ..Default::default() }.apply_to(&mut http);
        assert_eq!(http.body.unwrap().text(), "a=1");
    }

    #[test]
    fn auth_round_trips_and_edits() {
        // Missing auth stays missing; a bare `inherit` stays a bare word.
        for auth in [None, Some(AuthSpec::Mode("inherit".into()))] {
            let mut http = HttpSpec { auth: auth.clone(), ..Default::default() };
            let text = RequestText::from_spec(&http);
            assert_eq!(text.auth_kind, "inherit");
            text.apply_to(&mut http);
            assert_eq!(http.auth, auth);
        }

        let mut http = HttpSpec::default();
        let mut text = RequestText::from_spec(&http);
        text.auth_kind = "bearer".into();
        text.auth = auth_template("bearer", "");
        assert_eq!(text.auth, "token: ");
        text.auth = "token: {{token}}".into();
        text.apply_to(&mut http);
        assert_eq!(http.auth, Some(AuthSpec::Config(AuthConfig::Bearer { token: "{{token}}".into() })));
        assert_eq!(RequestText::from_spec(&http).auth, "token: {{token}}");

        let mut text = RequestText::from_spec(&http);
        text.auth_kind = "apikey".into();
        text.auth = "key: X-Api-Key\nvalue: {{key}}\nadd to: query".into();
        text.apply_to(&mut http);
        assert_eq!(
            http.auth,
            Some(AuthSpec::Config(AuthConfig::ApiKey {
                key: "X-Api-Key".into(),
                value: "{{key}}".into(),
                placement: Some("query".into())
            }))
        );
        assert_eq!(auth_template("apikey", ""), "key: \nvalue: \nadd to: header");
        assert_eq!(auth_template("basic", "username: me\npassword: pw"), "username: me\npassword: pw");
    }

    #[test]
    fn new_bodies_guess_their_type() {
        let mut http = HttpSpec::default();
        RequestText { url: "POST /x".into(), body: "{\"a\":1}".into(), ..Default::default() }.apply_to(&mut http);
        assert_eq!(http.body.unwrap().kind, "json");
    }
}
