//! Convert requests to and from curl commands.

use anyhow::{bail, Context, Result};

use crate::model::{Body, BodyData, FormField, HttpSpec, KeyValue};
use crate::request::{PartValue, PreparedBody, PreparedRequest};

/// Which shell the command is quoted for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// bash/zsh: single quotes.
    Posix,
    /// PowerShell: single quotes, `'` doubled; calls `curl.exe`.
    PowerShell,
}

pub fn to_curl(req: &PreparedRequest, shell: Shell) -> String {
    let q = |s: &str| quote(s, shell);
    let program = match shell {
        Shell::Posix => "curl",
        Shell::PowerShell => "curl.exe",
    };
    let newline = match shell {
        Shell::Posix => " \\\n  ",
        Shell::PowerShell => " `\n  ",
    };

    let mut parts = vec![program.to_string()];
    if req.method != "GET" {
        parts.push(format!("-X {}", req.method));
    }
    parts.push(q(&req.url));

    let multipart = matches!(req.body, PreparedBody::Multipart(_));
    for (name, value) in &req.headers {
        // curl writes its own multipart Content-Type with the boundary.
        if multipart && name.eq_ignore_ascii_case("content-type") {
            continue;
        }
        parts.push(format!("-H {}", q(&format!("{name}: {value}"))));
    }

    match &req.body {
        PreparedBody::None => {}
        PreparedBody::Text(text) => parts.push(format!("--data-raw {}", q(text))),
        PreparedBody::File(path) => parts.push(format!("--data-binary {}", q(&format!("@{path}")))),
        PreparedBody::Form(fields) => {
            for (k, v) in fields {
                parts.push(format!("--data-urlencode {}", q(&format!("{k}={v}"))));
            }
        }
        PreparedBody::Multipart(fields) => {
            for part in fields {
                let value = match &part.value {
                    PartValue::Text(v) => format!("{}={}", part.name, v),
                    PartValue::File(path) => format!("{}=@{}", part.name, path),
                };
                parts.push(format!("-F {}", q(&value)));
            }
        }
    }
    parts.join(newline)
}

fn quote(s: &str, shell: Shell) -> String {
    match shell {
        Shell::Posix => format!("'{}'", s.replace('\'', r"'\''")),
        Shell::PowerShell => format!("'{}'", s.replace('\'', "''")),
    }
}

/// Parse a curl command (as copied from browser dev tools) into a request.
pub fn from_curl(command: &str) -> Result<HttpSpec> {
    // Join line continuations from bash (`\`), PowerShell (`` ` ``) and cmd (`^`).
    let joined = command
        .replace("\\\r\n", " ")
        .replace("\\\n", " ")
        .replace("`\r\n", " ")
        .replace("`\n", " ")
        .replace("^\r\n", " ")
        .replace("^\n", " ");
    let args = shell_words::split(&joined).context("could not split the curl command")?;

    let mut iter = args.into_iter();
    match iter.next().as_deref() {
        Some("curl" | "curl.exe") => {}
        _ => bail!("not a curl command"),
    }

    let mut spec = HttpSpec::default();
    let mut method: Option<String> = None;
    let mut data: Vec<String> = Vec::new();
    let mut form: Vec<FormField> = Vec::new();
    let mut as_query = false;

    while let Some(arg) = iter.next() {
        let mut value = || iter.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "-X" | "--request" => method = Some(value()?.to_uppercase()),
            "-H" | "--header" => {
                let header = value()?;
                if let Some((name, val)) = header.split_once(':') {
                    spec.headers.push(KeyValue::new(name.trim(), val.trim()));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" | "--data-urlencode" => data.push(value()?),
            "-F" | "--form" => {
                let field = value()?;
                let (name, val) = field.split_once('=').unwrap_or((&field, ""));
                let (kind, val) = match val.strip_prefix('@') {
                    Some(path) => (Some("file".to_string()), path.to_string()),
                    None => (None, val.to_string()),
                };
                form.push(FormField { name: name.into(), value: val, kind, disabled: false });
            }
            "-u" | "--user" => {
                let user = value()?;
                let (u, p) = user.split_once(':').unwrap_or((&user, ""));
                spec.auth =
                    Some(crate::model::AuthSpec::Config(crate::model::AuthConfig::Basic { username: u.into(), password: p.into() }));
            }
            "-b" | "--cookie" => spec.headers.push(KeyValue::new("Cookie", value()?)),
            "-A" | "--user-agent" => spec.headers.push(KeyValue::new("User-Agent", value()?)),
            "-e" | "--referer" => spec.headers.push(KeyValue::new("Referer", value()?)),
            "--url" => spec.url = value()?,
            "-G" | "--get" => as_query = true,
            // Options with a value that do not change the request.
            "-o" | "--output" | "-m" | "--max-time" | "--connect-timeout" | "-x" | "--proxy" => {
                value()?;
            }
            other if other.starts_with('-') => {} // flags like --compressed, -k, -L, -s
            other => spec.url = other.to_string(),
        }
    }

    if as_query && !data.is_empty() {
        let sep = if spec.url.contains('?') { '&' } else { '?' };
        spec.url = format!("{}{sep}{}", spec.url, data.join("&"));
        data.clear();
    }

    let content_type =
        spec.headers.iter().find(|h| h.name.eq_ignore_ascii_case("content-type")).map(|h| h.value.to_ascii_lowercase()).unwrap_or_default();

    if !form.is_empty() {
        spec.headers.retain(|h| !h.name.eq_ignore_ascii_case("content-type"));
        spec.body = Some(Body { kind: "multipart-form".into(), data: Some(BodyData::Fields(form)) });
    } else if !data.is_empty() {
        let text = data.join("&");
        let kind = if content_type.contains("json") || looks_like_json(&text) {
            "json"
        } else if content_type.contains("xml") {
            "xml"
        } else if content_type.contains("x-www-form-urlencoded") || content_type.is_empty() {
            "form-urlencoded"
        } else {
            "text"
        };
        spec.body = Some(if kind == "form-urlencoded" {
            Body { kind: kind.into(), data: Some(BodyData::Fields(parse_form(&text))) }
        } else {
            Body { kind: kind.into(), data: Some(BodyData::Text(text)) }
        });
    }

    let has_body = spec.body.is_some();
    spec.method = method.unwrap_or_else(|| if has_body { "POST".into() } else { "GET".into() });
    if spec.url.is_empty() {
        bail!("the curl command has no URL");
    }
    Ok(spec)
}

fn looks_like_json(text: &str) -> bool {
    let t = text.trim_start();
    (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<serde_json::Value>(text).is_ok()
}

fn parse_form(text: &str) -> Vec<FormField> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let decode = |s: &str| urlencoding::decode(s).map(|c| c.into_owned()).unwrap_or_else(|_| s.to_string());
            FormField { name: decode(k), value: decode(v), kind: None, disabled: false }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_a_json_post() {
        let cmd = r#"curl 'https://api.dev/auth/login' \
  -H 'Content-Type: application/json' \
  -H 'X-Client: demo' \
  --data-raw '{"username":"it'\''s"}' --compressed"#;
        let spec = from_curl(cmd).unwrap();
        assert_eq!(spec.method, "POST");
        assert_eq!(spec.url, "https://api.dev/auth/login");
        assert_eq!(spec.body.as_ref().unwrap().kind, "json");
        assert_eq!(spec.body.as_ref().unwrap().text(), r#"{"username":"it's"}"#);

        let req = PreparedRequest {
            method: spec.method.clone(),
            url: spec.url.clone(),
            headers: spec.headers.iter().map(|h| (h.name.clone(), h.value.clone())).collect(),
            body: PreparedBody::Text(spec.body.unwrap().text().to_string()),
        };
        let out = to_curl(&req, Shell::Posix);
        assert_eq!(from_curl(&out).unwrap().url, "https://api.dev/auth/login");
        assert!(out.contains(r#"'{"username":"it'\''s"}'"#));
    }

    #[test]
    fn multipart_and_get_defaults() {
        let spec = from_curl("curl https://x/upload -F file=@/tmp/a.pdf -F note=hi").unwrap();
        assert_eq!(spec.method, "POST");
        let fields = spec.body.unwrap();
        assert!(fields.fields()[0].is_file());
        assert_eq!(from_curl("curl https://x").unwrap().method, "GET");
    }
}
