//! Pretty-printing response bodies for display.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    Json,
    Html,
    Xml,
    Text,
    Binary,
}

/// Decide how to show a body from its content type, falling back to sniffing.
pub fn detect(content_type: &str, bytes: &[u8]) -> BodyKind {
    let ct = content_type.to_ascii_lowercase();
    if ct.contains("json") {
        return BodyKind::Json;
    }
    if ct.contains("html") {
        return BodyKind::Html;
    }
    if ct.contains("xml") {
        return BodyKind::Xml;
    }
    if ct.starts_with("image/") || ct.contains("pdf") || ct.contains("octet-stream") || ct.contains("zip") {
        return BodyKind::Binary;
    }
    let Ok(text) = std::str::from_utf8(bytes) else { return BodyKind::Binary };
    let start = text.trim_start();
    if (start.starts_with('{') || start.starts_with('[')) && serde_json::from_str::<serde_json::Value>(text).is_ok() {
        BodyKind::Json
    } else if start.to_ascii_lowercase().starts_with("<!doctype html") || start.starts_with("<html") {
        BodyKind::Html
    } else if start.starts_with("<?xml") {
        BodyKind::Xml
    } else {
        BodyKind::Text
    }
}

/// Pretty text for display; falls back to the input when it cannot be parsed.
pub fn pretty(kind: BodyKind, text: &str) -> String {
    match kind {
        BodyKind::Json => pretty_json(text).unwrap_or_else(|| text.to_string()),
        BodyKind::Html | BodyKind::Xml => pretty_markup(text, kind == BodyKind::Html),
        BodyKind::Text | BodyKind::Binary => text.to_string(),
    }
}

pub fn pretty_json(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

/// HTML elements that never have a closing tag.
const VOID_TAGS: [&str; 14] =
    ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Elements whose content is kept as-is.
const RAW_TAGS: [&str; 4] = ["script", "style", "pre", "textarea"];

/// A small indenter: one tag or text run per line, two spaces per level.
/// It does not validate; malformed markup still prints readably.
pub fn pretty_markup(text: &str, html: bool) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    let mut depth: usize = 0;
    let mut rest = text;

    while !rest.is_empty() {
        let Some(lt) = rest.find('<') else {
            push_line(&mut out, depth, rest.trim());
            break;
        };
        push_line(&mut out, depth, rest[..lt].trim());
        rest = &rest[lt..];

        let end = tag_end(rest);
        let tag = &rest[..end];
        rest = &rest[end..];

        let name = tag_name(tag);
        let closing = tag.starts_with("</");
        let self_closing =
            tag.ends_with("/>") || tag.starts_with("<!") || tag.starts_with("<?") || (html && VOID_TAGS.contains(&name.as_str()));

        if closing {
            depth = depth.saturating_sub(1);
            push_line(&mut out, depth, tag);
            continue;
        }
        push_line(&mut out, depth, tag);
        if self_closing {
            continue;
        }

        if html && RAW_TAGS.contains(&name.as_str()) {
            let close = format!("</{name}");
            let raw_end = rest.to_ascii_lowercase().find(&close).unwrap_or(rest.len());
            for line in rest[..raw_end].lines().filter(|l| !l.trim().is_empty()) {
                push_line(&mut out, depth + 1, line.trim_end());
            }
            rest = &rest[raw_end..];
            continue;
        }
        depth += 1;
    }
    out.trim_end().to_string()
}

fn tag_end(s: &str) -> usize {
    if s.starts_with("<!--") {
        return s.find("-->").map(|i| i + 3).unwrap_or(s.len());
    }
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '>') => return i + 1,
            _ => {}
        }
    }
    s.len()
}

fn tag_name(tag: &str) -> String {
    tag.trim_start_matches('<')
        .trim_start_matches('/')
        .split(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn push_line(out: &mut String, depth: usize, line: &str) {
    if line.is_empty() {
        return;
    }
    for _ in 0..depth {
        out.push_str("  ");
    }
    out.push_str(line);
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keeps_key_order() {
        let out = pretty_json(r#"{"z":1,"a":{"b":[1,2]}}"#).unwrap();
        assert!(out.find("\"z\"").unwrap() < out.find("\"a\"").unwrap());
        assert!(out.contains("\n  \"a\""));
    }

    #[test]
    fn html_indents_and_handles_void_tags() {
        let out = pretty_markup("<html><body><p>Hi<br>there</p><img src='a>b'></body></html>", true);
        let expected = "<html>\n  <body>\n    <p>\n      Hi\n      <br>\n      there\n    </p>\n    <img src='a>b'>\n  </body>\n</html>";
        assert_eq!(out, expected);
    }

    #[test]
    fn detects_by_sniffing() {
        assert_eq!(detect("", br#"{"a":1}"#), BodyKind::Json);
        assert_eq!(detect("text/plain", b"<!DOCTYPE html><html>"), BodyKind::Html);
        assert_eq!(detect("application/pdf", b"%PDF"), BodyKind::Binary);
    }
}
