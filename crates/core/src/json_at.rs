//! The JSON value under the cursor, with its path, for "Set as variable".
//!
//! Walks the text once without building a tree, so a large response costs
//! one pass and no copies. Nesting deeper than [`MAX_DEPTH`] stops the walk
//! (no stack overflow from hostile input).

/// The value found and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    /// A capture path: `body.data.items[0].id`.
    pub path: String,
    /// Strings unquoted; objects, arrays, numbers as written.
    pub value: String,
    /// The last key on the path (`id`), a good variable name.
    pub key: Option<String>,
}

const MAX_DEPTH: usize = 256;

/// The innermost value at char `offset` of `text`. On a key, the key's
/// value. `None` when the text isn't JSON or the offset is outside it.
pub fn value_at(text: &str, offset: usize) -> Option<Picked> {
    let target = text.char_indices().nth(offset).map_or(text.len(), |(byte, _)| byte);
    let mut walk = Walk { s: text.as_bytes(), i: 0, target, best: None };
    walk.skip_ws();
    walk.value(&mut Vec::new(), 0)?;
    let (start, end, path) = walk.best?;
    let raw = &text[start..end];
    let value = match serde_json::from_str::<serde_json::Value>(raw).ok()? {
        serde_json::Value::String(s) => s,
        _ => raw.to_string(),
    };
    let key = path.iter().rev().find_map(|seg| match seg {
        Segment::Key(k) => Some(k.clone()),
        Segment::Index(_) => None,
    });
    Some(Picked { path: path_text(&path), value, key })
}

#[derive(Debug, Clone)]
enum Segment {
    Key(String),
    Index(usize),
}

fn path_text(path: &[Segment]) -> String {
    let mut out = String::from("body");
    for seg in path {
        match seg {
            Segment::Key(k) => {
                out.push('.');
                out.push_str(k);
            }
            Segment::Index(n) => out.push_str(&format!("[{n}]")),
        }
    }
    out
}

struct Walk<'a> {
    s: &'a [u8],
    i: usize,
    target: usize,
    /// The smallest value seen so far that holds the target.
    best: Option<(usize, usize, Vec<Segment>)>,
}

impl Walk<'_> {
    fn skip_ws(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn eat(&mut self, b: u8) -> Option<()> {
        self.skip_ws();
        (self.s.get(self.i) == Some(&b)).then(|| self.i += 1)
    }

    fn consider(&mut self, start: usize, end: usize, path: &[Segment]) {
        let holds = start <= self.target && self.target < end;
        let smaller = self.best.as_ref().is_none_or(|(s, e, _)| end - start <= e - s);
        if holds && smaller {
            self.best = Some((start, end, path.to_vec()));
        }
    }

    /// One value at `self.i`; returns `None` on bad JSON.
    fn value(&mut self, path: &mut Vec<Segment>, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        self.skip_ws();
        let start = self.i;
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                if self.eat(b'}').is_none() {
                    loop {
                        self.skip_ws();
                        let key_start = self.i;
                        let key = self.string()?;
                        let key_end = self.i;
                        self.eat(b':')?;
                        self.skip_ws();
                        let value_start = self.i;
                        path.push(Segment::Key(key));
                        self.value(path, depth + 1)?;
                        // On the key itself: its value.
                        if key_start <= self.target && self.target < key_end {
                            self.best = Some((value_start, self.i, path.clone()));
                        }
                        path.pop();
                        if self.eat(b',').is_none() {
                            self.eat(b'}')?;
                            break;
                        }
                    }
                }
            }
            b'[' => {
                self.i += 1;
                if self.eat(b']').is_none() {
                    let mut n = 0;
                    loop {
                        path.push(Segment::Index(n));
                        self.value(path, depth + 1)?;
                        path.pop();
                        n += 1;
                        if self.eat(b',').is_none() {
                            self.eat(b']')?;
                            break;
                        }
                    }
                }
            }
            b'"' => {
                self.string()?;
            }
            _ => {
                // Number or literal: up to the next delimiter.
                while self.s.get(self.i).is_some_and(|b| !b.is_ascii_whitespace() && !b",]}".contains(b)) {
                    self.i += 1;
                }
                if self.i == start {
                    return None;
                }
            }
        }
        self.consider(start, self.i, path);
        Some(())
    }

    /// A string at `self.i`, returned unescaped (keys) — the raw slice is
    /// decoded by serde so escapes are handled exactly.
    fn string(&mut self) -> Option<String> {
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        let start = self.i;
        self.i += 1;
        loop {
            match *self.s.get(self.i)? {
                b'\\' => self.i += 2,
                b'"' => {
                    self.i += 1;
                    break;
                }
                _ => self.i += 1,
            }
        }
        let raw = std::str::from_utf8(self.s.get(start..self.i)?).ok()?;
        serde_json::from_str(raw).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str =
        "{\n  \"data\": {\n    \"token\": \"abc.def\",\n    \"items\": [ { \"id\": 7 }, { \"id\": 8 } ]\n  },\n  \"ok\": true\n}";

    fn at(needle: &str) -> Option<Picked> {
        let byte = BODY.find(needle).unwrap();
        value_at(BODY, BODY[..byte].chars().count())
    }

    #[test]
    fn values_keys_and_paths() {
        let token = at("abc.def").unwrap();
        assert_eq!((token.path.as_str(), token.value.as_str(), token.key.as_deref()), ("body.data.token", "abc.def", Some("token")));

        let on_key = at("\"token\"").unwrap();
        assert_eq!(on_key.value, "abc.def", "on a key: its value");

        let id = at("8 }").unwrap();
        assert_eq!((id.path.as_str(), id.value.as_str(), id.key.as_deref()), ("body.data.items[1].id", "8", Some("id")));

        let ok = at("true").unwrap();
        assert_eq!(ok.value, "true");

        let whole = at("\"items\"").unwrap();
        assert!(whole.value.starts_with('[') && whole.path == "body.data.items");
    }

    #[test]
    fn not_json_or_too_deep() {
        assert_eq!(value_at("hello", 1), None);
        let deep = format!("{}1{}", "[".repeat(10_000), "]".repeat(10_000));
        assert_eq!(value_at(&deep, 10_000), None, "deep nesting stops, without overflowing the stack");
        assert_eq!(value_at("{\"a\": 1}", 99), None, "past the end");
    }

    #[test]
    fn found_paths_capture_the_same_value() {
        let json: serde_json::Value = serde_json::from_str(BODY).unwrap();
        let id = at("8 }").unwrap();
        let found = crate::chain::json_lookup(&json, id.path.strip_prefix("body.").unwrap()).unwrap();
        assert_eq!(found.to_string(), id.value);
    }
}
