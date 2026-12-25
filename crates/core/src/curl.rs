//! Convert requests to and from curl commands.

use anyhow::{bail, Context, Result};

use crate::model::{Body, BodyData, FormField, HttpSpec, KeyValue, SampleResponse};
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
    // Chrome's "Copy as cURL (cmd)" escapes with ^ (`^"url^"`, `\^"` in a
    // body): undone, it's ordinary double-quoted shell words.
    let joined = if joined.contains("^\"") { unescape_cmd(&joined) } else { joined };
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
        for field in parse_form(&data.join("&")) {
            spec.params.push(KeyValue::new(field.name, field.value));
        }
        data.clear();
    }
    extract_url_query(&mut spec);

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

/// cmd.exe's escape: `^x` is `x`.
fn unescape_cmd(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '^' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out
}

/// A pasted curl command, and the response that came with it, if the paste
/// had one (output of `curl -i`, `curl -v`, or a body printed after it).
#[derive(Debug, Clone, PartialEq)]
pub struct Pasted {
    pub request: HttpSpec,
    pub response: Option<SampleResponse>,
}

/// Does this text start with a curl command?
pub fn is_curl(text: &str) -> bool {
    let t = text.trim_start();
    ["curl ", "curl.exe ", "curl\t", "curl.exe\t"].iter().any(|p| t.starts_with(p))
}

/// Parse a paste: a curl command, then optionally what it printed.
pub fn from_paste(text: &str) -> Result<Pasted> {
    let text = text.trim_start();
    let end = command_end(text);
    let request = from_curl(&text[..end])?;
    Ok(Pasted { request, response: parse_response(&text[end..]) })
}

/// Where the command stops: the first line break outside quotes that isn't
/// a line continuation (`\`, `` ` `` or `^` before it).
fn command_end(text: &str) -> usize {
    let (mut single, mut double, mut escaped) = (false, false, false);
    let mut prev = '\0';
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && !single {
            escaped = true;
        } else if c == '\'' && !double {
            single = !single;
        } else if c == '"' && !single {
            double = !double;
        } else if c == '\n' && !single && !double {
            let continued = matches!(prev, '`' | '^') || (prev == '\r' && matches!(text[..i - 1].chars().last(), Some('`' | '^')));
            if !continued {
                return i;
            }
        }
        if c != '\r' {
            prev = c;
        }
    }
    text.len()
}

/// `HTTP/1.1 200 OK`, headers, a blank line, the body. `curl -v` prefixes
/// response lines with `< ` and its own chatter with `* ` / `> `. Text with
/// no status line is a body on its own (status 0: not known).
fn parse_response(text: &str) -> Option<SampleResponse> {
    let text = text.trim_start_matches(['\r', '\n']);
    if text.trim().is_empty() {
        return None;
    }
    if text.lines().any(|l| l.starts_with("< HTTP/")) {
        // `curl -v`: `< ` lines are the response head; the body is the
        // unprefixed lines after it. `*`, `>` and `{ [` lines are curl's own.
        let mut head: Vec<&str> = Vec::new();
        let mut body: Vec<&str> = Vec::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("< ").or(if line == "<" { Some("") } else { None }) {
                // A redirect or `100 Continue` starts over.
                if rest.starts_with("HTTP/") {
                    head.clear();
                    body.clear();
                }
                if !rest.is_empty() {
                    head.push(rest);
                }
            } else if !head.is_empty() && !line.starts_with(['*', '>']) && !line.starts_with("{ [") && !line.starts_with("} [") {
                body.push(line);
            }
        }
        return head_and_body(&head, body.join("\n").trim_end().to_string());
    }
    if !text.starts_with("HTTP/") {
        return Some(SampleResponse { status: 0, headers: Vec::new(), body: text.trim_end().to_string() });
    }
    // `curl -i`: a redirect or `100 Continue` block comes first; use the last.
    let normalized = text.replace("\r\n", "\n");
    let mut rest = normalized.as_str();
    loop {
        let (head, body) = rest.split_once("\n\n").unwrap_or((rest, ""));
        if body.starts_with("HTTP/") {
            rest = body;
            continue;
        }
        let head: Vec<&str> = head.lines().collect();
        return head_and_body(&head, body.trim_end().to_string());
    }
}

fn head_and_body(head: &[&str], body: String) -> Option<SampleResponse> {
    let status = head.first()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers =
        head[1..].iter().filter_map(|l| l.split_once(':')).map(|(name, value)| KeyValue::new(name.trim(), value.trim())).collect();
    Some(SampleResponse { status, headers, body })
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

/// Move `?a=1&b=2` from `spec.url` into `spec.params` so the Params tab shows
/// them cleanly.
fn extract_url_query(spec: &mut HttpSpec) {
    let Some(q) = spec.url.find('?') else { return };
    let (base, rest) = spec.url.split_at(q);
    let (query, frag) = match rest[1..].find('#') {
        Some(h) => (&rest[1..1 + h], &rest[1 + h..]),
        None => (&rest[1..], ""),
    };
    if query.is_empty() {
        return;
    }
    let mut parsed = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let decode = |s: &str| urlencoding::decode(s).map(|c| c.into_owned()).unwrap_or_else(|_| s.to_string());
        parsed.push(KeyValue::new(decode(k), decode(v)));
    }
    if !parsed.is_empty() {
        parsed.extend(std::mem::take(&mut spec.params));
        spec.params = parsed;
        spec.url = format!("{base}{frag}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_chrome_copy_as_curl_for_cmd() {
        let cmd = "curl ^\"https://api.example.com/v1/items?a=1^&b=2^\" ^\r\n  -H ^\"accept: application/json^\" ^\r\n  --data-raw ^\"^{^\\^\"name^\\^\":^\\^\"x y^\\^\"^}^\"";
        let spec = from_curl(cmd).unwrap();
        assert_eq!(spec.url, "https://api.example.com/v1/items");
        assert_eq!(spec.params, vec![KeyValue::new("a", "1"), KeyValue::new("b", "2")]);
        assert_eq!(spec.method, "POST");
        assert_eq!(spec.headers[0].value, "application/json");
        assert_eq!(spec.body.unwrap().data, Some(BodyData::Text(r#"{"name":"x y"}"#.into())));
    }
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
    fn pastes_with_and_without_a_response() {
        let plain = from_paste("curl https://api.dev/users \\\n  -H 'Accept: application/json'\n").unwrap();
        assert_eq!(plain.request.url, "https://api.dev/users");
        assert_eq!(plain.response, None);

        let with_i = "curl -i https://api.dev/users\r\nHTTP/1.1 100 Continue\r\n\r\nHTTP/2 201 Created\r\ncontent-type: application/json\r\n\r\n{\"id\": 7}\r\n";
        let pasted = from_paste(with_i).unwrap();
        let response = pasted.response.unwrap();
        assert_eq!(response.status, 201);
        assert_eq!(response.headers[0], KeyValue::new("content-type", "application/json"));
        assert_eq!(response.body, "{\"id\": 7}");

        let verbose = "curl -v https://api.dev/x\n*   Trying 127.0.0.1:443...\n> GET /x HTTP/1.1\n> Host: api.dev\n>\n< HTTP/1.1 404 Not Found\n< content-length: 9\n<\nnot found\n* Connection #0 left intact\n";
        let response = from_paste(verbose).unwrap().response.unwrap();
        assert_eq!((response.status, response.body.as_str()), (404, "not found"));
        assert_eq!(response.headers.len(), 1);

        // A body printed after the command, no status line.
        let body_only = from_paste("curl https://api.dev/x\n{\"ok\":true}").unwrap().response.unwrap();
        assert_eq!((body_only.status, body_only.body.as_str()), (0, "{\"ok\":true}"));

        // A quoted body may span lines: that's still the command.
        let multi = from_paste("curl https://api.dev/x --data-raw '{\n  \"a\": 1\n}'").unwrap();
        assert_eq!(multi.request.body.unwrap().text(), "{\n  \"a\": 1\n}");
        assert!(multi.response.is_none());
        assert!(is_curl("  curl.exe https://x") && !is_curl("curly"));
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
