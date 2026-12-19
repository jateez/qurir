//! Syntax colouring for JSON and HTML/XML, one line at a time.
//!
//! Line-by-line keeps it cheap: the UI only highlights visible lines, so a
//! 10 MB response costs the same to scroll as a small one.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Key,
    String,
    Number,
    /// `true`, `false`, `null`.
    Literal,
    Punctuation,
    Tag,
    Attribute,
    Comment,
    /// `{{name}}`
    Variable,
}

/// `(start_byte, end_byte, token)` covering the whole line.
pub type Spans = Vec<(usize, usize, Token)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Json,
    Markup,
    Plain,
}

/// Carried from one line to the next (only needed for multi-line comments).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineState {
    in_comment: bool,
}

pub fn highlight_line(line: &str, language: Language, state: &mut LineState) -> Spans {
    let spans = match language {
        Language::Json => json_line(line),
        Language::Markup => markup_line(line, state),
        Language::Plain => vec![(0, line.len(), Token::Plain)],
    };
    with_variables(line, spans)
}

/// Highlight every line of `text` (for small texts and tests).
pub fn highlight(text: &str, language: Language) -> Vec<Spans> {
    let mut state = LineState::default();
    text.split('\n').map(|line| highlight_line(line, language, &mut state)).collect()
}

fn json_line(line: &str) -> Spans {
    let bytes = line.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        let token = match bytes[i] {
            b'"' => {
                i = string_end(bytes, i);
                // A string followed by `:` is a key.
                let rest = line[i..].trim_start();
                if rest.starts_with(':') {
                    Token::Key
                } else {
                    Token::String
                }
            }
            b'-' | b'0'..=b'9' => {
                i += 1;
                while i < bytes.len() && matches!(bytes[i], b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-') {
                    i += 1;
                }
                Token::Number
            }
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                i += 1;
                Token::Punctuation
            }
            b if b.is_ascii_alphabetic() => {
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                match &line[start..i] {
                    "true" | "false" | "null" => Token::Literal,
                    _ => Token::Plain,
                }
            }
            _ => {
                i += 1;
                while i < bytes.len()
                    && !matches!(bytes[i], b'"' | b'{' | b'}' | b'[' | b']' | b':' | b',' | b'-' | b'0'..=b'9')
                    && !bytes[i].is_ascii_alphabetic()
                {
                    i += 1;
                }
                Token::Plain
            }
        };
        push(&mut spans, start, i, token);
    }
    spans
}

/// Index just past the closing quote (or end of line).
fn string_end(bytes: &[u8], open: usize) -> usize {
    let mut i = open + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn markup_line(line: &str, state: &mut LineState) -> Spans {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < line.len() {
        if state.in_comment {
            let end = line[i..].find("-->").map(|e| i + e + 3).unwrap_or(line.len());
            state.in_comment = !line[i..end].ends_with("-->");
            push(&mut spans, i, end, Token::Comment);
            i = end;
            continue;
        }
        let rest = &line[i..];
        if rest.starts_with("<!--") {
            state.in_comment = true;
            continue;
        }
        if rest.starts_with('<') {
            i = markup_tag(line, i, &mut spans);
            continue;
        }
        let end = rest.find('<').map(|e| i + e).unwrap_or(line.len());
        push(&mut spans, i, end, Token::Plain);
        i = end;
    }
    spans
}

/// Colour one `<tag attr="value">`; returns the index after it.
fn markup_tag(line: &str, start: usize, spans: &mut Spans) -> usize {
    let bytes = line.as_bytes();
    let mut i = start + 1;
    if i < bytes.len() && matches!(bytes[i], b'/' | b'!' | b'?') {
        i += 1;
    }
    push(spans, start, i, Token::Punctuation);
    let name_start = i;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'>' | b'/') {
        i += 1;
    }
    push(spans, name_start, i, Token::Tag);

    while i < bytes.len() {
        match bytes[i] {
            b'>' => {
                push(spans, i, i + 1, Token::Punctuation);
                return i + 1;
            }
            b'/' | b'=' | b'?' => {
                push(spans, i, i + 1, Token::Punctuation);
                i += 1;
            }
            b'"' | b'\'' => {
                let quote = bytes[i];
                let end = line[i + 1..].find(quote as char).map(|e| i + 1 + e + 1).unwrap_or(line.len());
                push(spans, i, end, Token::String);
                i = end;
            }
            b if b.is_ascii_whitespace() => {
                let s = i;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                push(spans, s, i, Token::Plain);
            }
            _ => {
                let s = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/') {
                    i += 1;
                }
                push(spans, s, i, Token::Attribute);
            }
        }
    }
    i
}

/// Overlay `{{name}}` as variables on top of the language spans.
fn with_variables(line: &str, spans: Spans) -> Spans {
    if !line.contains("{{") {
        return spans;
    }
    let mut vars = Vec::new();
    let mut from = 0;
    while let Some(open) = line[from..].find("{{").map(|o| from + o) {
        let Some(close) = line[open..].find("}}").map(|c| open + c + 2) else { break };
        vars.push((open, close));
        from = close;
    }
    let mut out = Vec::new();
    for (start, end, token) in spans {
        let mut s = start;
        for &(vs, ve) in vars.iter().filter(|(vs, ve)| *ve > start && *vs < end) {
            push(&mut out, s, vs.max(s), token);
            push(&mut out, vs.max(s), ve.min(end), Token::Variable);
            s = ve.min(end);
        }
        push(&mut out, s, end, token);
    }
    out
}

/// Add a span, merging with the previous one when the token matches.
fn push(spans: &mut Spans, start: usize, end: usize, token: Token) {
    if start >= end {
        return;
    }
    if let Some(last) = spans.last_mut() {
        if last.2 == token && last.1 == start {
            last.1 = end;
            return;
        }
    }
    spans.push((start, end, token));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(line: &str, language: Language) -> Vec<(&str, Token)> {
        let mut state = LineState::default();
        highlight_line(line, language, &mut state)
            .into_iter()
            .map(|(s, e, t)| (&line[s..e], t))
            .filter(|(text, _)| !text.trim().is_empty())
            .collect()
    }

    #[test]
    fn json_tokens() {
        let got = tokens(r#"  "token": "abc", "n": -1.5, "ok": true"#, Language::Json);
        assert_eq!(
            got,
            vec![
                ("\"token\"", Token::Key),
                (":", Token::Punctuation),
                ("\"abc\"", Token::String),
                (",", Token::Punctuation),
                ("\"n\"", Token::Key),
                (":", Token::Punctuation),
                ("-1.5", Token::Number),
                (",", Token::Punctuation),
                ("\"ok\"", Token::Key),
                (":", Token::Punctuation),
                ("true", Token::Literal),
            ]
        );
    }

    #[test]
    fn markup_tokens_and_comments() {
        let got = tokens(r#"<a href="/x">go</a>"#, Language::Markup);
        assert!(got.contains(&("a", Token::Tag)));
        assert!(got.contains(&("href", Token::Attribute)));
        assert!(got.contains(&("\"/x\"", Token::String)));
        assert!(got.contains(&("go", Token::Plain)));

        let lines = highlight("<!-- one\ntwo -->\n<p>", Language::Markup);
        assert_eq!(lines[1][0].2, Token::Comment);
        assert_eq!(lines[2][1].2, Token::Tag);
    }

    #[test]
    fn variables_inside_strings() {
        let got = tokens(r#""url": "{{baseUrl}}/x""#, Language::Json);
        assert!(got.contains(&("{{baseUrl}}", Token::Variable)));
        assert!(got.contains(&("/x\"", Token::String)));
    }

    #[test]
    fn spans_cover_the_whole_line() {
        let line = r#"{"a": [1, {"b": null}], "c": "{{x}}"}"#;
        let spans = highlight_line(line, Language::Json, &mut LineState::default());
        let mut pos = 0;
        for (s, e, _) in spans {
            assert_eq!(s, pos);
            pos = e;
        }
        assert_eq!(pos, line.len());
    }
}
