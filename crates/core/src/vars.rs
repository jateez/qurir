//! `{{name}}` substitution, plus dynamic values like `{{$uuid}}`.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use rand::Rng;
use regex::{Captures, Regex};

pub type Vars = HashMap<String, String>;

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*([$A-Za-z0-9_.\-]+)\s*\}\}").expect("valid regex"));

/// Variables can refer to other variables; stop after this many passes so a
/// cycle like `a = {{b}}`, `b = {{a}}` cannot loop forever.
const MAX_PASSES: usize = 5;

/// Replace every known `{{name}}`. Unknown names are left as they are, so a
/// missing variable is visible in the request instead of silently empty.
pub fn interpolate(input: &str, vars: &Vars) -> String {
    let mut text = input.to_string();
    for _ in 0..MAX_PASSES {
        if !text.contains("{{") {
            break;
        }
        let next = PLACEHOLDER
            .replace_all(&text, |caps: &Captures| {
                let name = &caps[1];
                match lookup(name, vars) {
                    Some(value) => value,
                    None => caps[0].to_string(),
                }
            })
            .into_owned();
        if next == text {
            break;
        }
        text = next;
    }
    text
}

/// Names used in `input` that have no value.
pub fn missing(input: &str, vars: &Vars) -> Vec<String> {
    PLACEHOLDER.captures_iter(input).map(|c| c[1].to_string()).filter(|name| lookup(name, vars).is_none()).collect()
}

fn lookup(name: &str, vars: &Vars) -> Option<String> {
    match name.strip_prefix('$') {
        Some(dynamic) => dynamic_value(dynamic),
        None => vars.get(name).cloned(),
    }
}

fn dynamic_value(name: &str) -> Option<String> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let value = match name {
        "uuid" | "guid" => uuid::Uuid::new_v4().to_string(),
        "uuidv7" => uuid::Uuid::now_v7().to_string(),
        "uuidCompact" => uuid::Uuid::now_v7().simple().to_string(),
        "timestamp" => now.as_secs().to_string(),
        "timestampMs" => now.as_millis().to_string(),
        "randomInt" => rand::rng().random_range(0..1000).to_string(),
        _ => return None,
    };
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> Vars {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn replaces_known_and_keeps_unknown() {
        let v = vars(&[("host", "example.com")]);
        assert_eq!(interpolate("https://{{host}}/{{ path }}", &v), "https://example.com/{{ path }}");
        assert_eq!(missing("{{host}} {{path}}", &v), vec!["path"]);
    }

    #[test]
    fn nested_values_resolve() {
        let v = vars(&[("baseUrl", "https://{{host}}"), ("host", "api.dev")]);
        assert_eq!(interpolate("{{baseUrl}}/x", &v), "https://api.dev/x");
    }

    #[test]
    fn cycles_terminate() {
        let v = vars(&[("a", "{{b}}"), ("b", "{{a}}")]);
        let out = interpolate("{{a}}", &v);
        assert!(out == "{{a}}" || out == "{{b}}");
    }

    #[test]
    fn dynamic_values() {
        let out = interpolate("{{$uuid}}", &Vars::new());
        assert_eq!(out.len(), 36);
        assert!(interpolate("{{$timestampMs}}", &Vars::new()).parse::<u128>().is_ok());
    }
}
