//! A request ready to send: variables filled in, auth turned into headers or
//! query params, query params folded into the URL.

use base64::Engine as _;

use crate::model::{AuthConfig, Body, BodyData};
use crate::vars::{interpolate, Vars};
use crate::workspace::ResolvedSpec;

#[derive(Debug, Clone, PartialEq)]
pub struct PreparedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: PreparedBody,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreparedBody {
    None,
    Text(String),
    Form(Vec<(String, String)>),
    Multipart(Vec<Part>),
    /// Send the contents of this file as the body.
    File(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub value: PartValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PartValue {
    Text(String),
    File(String),
}

impl PreparedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// Set a header, replacing any existing one with the same name.
    pub fn set_header(&mut self, name: &str, value: &str) {
        self.remove_header(name);
        self.headers.push((name.to_string(), value.to_string()));
    }

    pub fn remove_header(&mut self, name: &str) {
        self.headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
    }

    /// The body as text, for scripts and signing. Empty for non-text bodies.
    pub fn body_text(&self) -> &str {
        match &self.body {
            PreparedBody::Text(text) => text,
            _ => "",
        }
    }
}

pub fn prepare(spec: &ResolvedSpec, vars: &Vars) -> PreparedRequest {
    let fill = |s: &str| interpolate(s, vars);

    let mut url = fill(&spec.url);
    let mut query: Vec<(String, String)> = spec.params.iter().map(|p| (fill(&p.name), fill(&p.value))).collect();

    let mut headers: Vec<(String, String)> = spec.headers.iter().map(|h| (fill(&h.name), fill(&h.value))).collect();

    match &spec.auth {
        AuthConfig::None | AuthConfig::Inherit => {}
        AuthConfig::Bearer { token } => {
            headers.push(("Authorization".into(), format!("Bearer {}", fill(token))));
        }
        AuthConfig::Basic { username, password } => {
            let raw = format!("{}:{}", fill(username), fill(password));
            let encoded = base64::engine::general_purpose::STANDARD.encode(raw);
            headers.push(("Authorization".into(), format!("Basic {encoded}")));
        }
        AuthConfig::ApiKey { key, value, placement } => {
            let pair = (fill(key), fill(value));
            if placement.as_deref() == Some("query") {
                query.push(pair);
            } else {
                headers.push(pair);
            }
        }
    }

    if !query.is_empty() {
        url = append_query(&url, &query);
    }

    let body = prepare_body(spec.body.as_ref(), vars);
    let has_content_type = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
    if !has_content_type {
        if let Some(content_type) = default_content_type(spec.body.as_ref()) {
            headers.push(("Content-Type".into(), content_type.into()));
        }
    }

    PreparedRequest { method: spec.method.clone(), url, headers, body }
}

fn prepare_body(body: Option<&Body>, vars: &Vars) -> PreparedBody {
    let Some(body) = body else { return PreparedBody::None };
    let fill = |s: &str| interpolate(s, vars);

    match (body.kind.as_str(), &body.data) {
        ("none", _) | (_, None) => PreparedBody::None,
        ("form-urlencoded", Some(BodyData::Fields(fields))) => {
            PreparedBody::Form(fields.iter().filter(|f| !f.disabled).map(|f| (fill(&f.name), fill(&f.value))).collect())
        }
        ("multipart-form", Some(BodyData::Fields(fields))) => PreparedBody::Multipart(
            fields
                .iter()
                .filter(|f| !f.disabled)
                .map(|f| Part {
                    name: fill(&f.name),
                    value: if f.is_file() { PartValue::File(fill(&f.value)) } else { PartValue::Text(fill(&f.value)) },
                })
                .collect(),
        ),
        ("file", Some(BodyData::Text(path))) => PreparedBody::File(fill(path)),
        (_, Some(BodyData::Text(text))) => PreparedBody::Text(fill(text)),
        (_, Some(BodyData::Fields(_))) => PreparedBody::None,
    }
}

/// Multipart and form content types are set by the HTTP client, which also
/// adds the multipart boundary.
fn default_content_type(body: Option<&Body>) -> Option<&'static str> {
    match body?.kind.as_str() {
        "json" => Some("application/json"),
        "xml" => Some("application/xml"),
        "html" => Some("text/html"),
        "text" => Some("text/plain"),
        _ => None,
    }
}

fn append_query(url: &str, query: &[(String, String)]) -> String {
    let encoded: Vec<String> = query.iter().map(|(k, v)| format!("{}={}", urlencoding::encode(k), urlencoding::encode(v))).collect();
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{}", encoded.join("&"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::KeyValue;

    fn spec() -> ResolvedSpec {
        ResolvedSpec {
            method: "POST".into(),
            url: "{{baseUrl}}/auth/login".into(),
            params: vec![KeyValue::new("q", "a b")],
            headers: vec![KeyValue::new("X-Client", "demo")],
            body: Some(Body { kind: "json".into(), data: Some(BodyData::Text(r#"{"u":"{{user}}"}"#.into())) }),
            auth: AuthConfig::Bearer { token: "{{token}}".into() },
            scripts: vec![],
        }
    }

    #[test]
    fn fills_vars_auth_query_and_content_type() {
        let vars: Vars = [("baseUrl", "https://api"), ("user", "001"), ("token", "t0k")]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let req = prepare(&spec(), &vars);
        assert_eq!(req.url, "https://api/auth/login?q=a%20b");
        assert_eq!(req.header("authorization"), Some("Bearer t0k"));
        assert_eq!(req.header("content-type"), Some("application/json"));
        assert_eq!(req.body_text(), r#"{"u":"001"}"#);
    }
}
