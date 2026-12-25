//! An environment as text you can edit, one variable per line:
//!
//! ```text
//! baseUrl = https://api.dev
//! secret token = ••••••      kept in Windows Credential Manager
//! # debug = true             turned off
//! // a note                  ignored
//! ```
//!
//! Secret values are never shown: the mask stands for "unchanged".

use std::collections::HashSet;

use anyhow::{bail, Result};
use qurir_core::model::{EnvVar, EnvironmentFile};

/// Stands for a secret's stored value.
pub const MASK: &str = "••••••";

#[cfg(windows)]
const HEADER: &str = "\
// One variable per line:  name = value
// \"secret name = value\" keeps the value in Windows Credential Manager.
// \"# name = value\" turns a variable off. Lines starting with // are notes.
";

#[cfg(not(windows))]
const HEADER: &str = "\
// One variable per line:  name = value
// \"secret name = value\" keeps the value in the OS credential store.
// \"# name = value\" turns a variable off. Lines starting with // are notes.
";

pub fn to_text(file: &EnvironmentFile) -> String {
    let mut text = String::from(HEADER);
    for var in &file.variables {
        if var.disabled {
            text.push_str("# ");
        }
        if var.is_secret() {
            let stored = var.in_keychain() || var.value.as_deref().is_some_and(|v| !v.is_empty());
            text.push_str(&format!("secret {} = {}\n", var.name, if stored { MASK } else { "" }));
        } else {
            text.push_str(&format!("{} = {}\n", var.name, var.value.as_deref().unwrap_or("")));
        }
    }
    text
}

/// What to do with a secret when saving.
#[derive(Debug, PartialEq, Eq)]
pub enum SecretChange {
    Set(String, String),
    Delete(String),
}

#[derive(Debug)]
pub struct Parsed {
    pub variables: Vec<EnvVar>,
    pub secrets: Vec<SecretChange>,
}

/// Read the text back. `old` supplies secrets left as the mask.
pub fn parse(text: &str, old: &EnvironmentFile) -> Result<Parsed> {
    let mut variables = Vec::new();
    let mut secrets = Vec::new();
    let mut seen = HashSet::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let (disabled, line) = match line.strip_prefix('#') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, line),
        };
        let (secret, line) = match line.strip_prefix("secret ") {
            Some(rest) => (true, rest.trim_start()),
            None => (false, line),
        };
        let Some((name, value)) = line.split_once('=') else {
            bail!("line {}: expected  name = value", n + 1);
        };
        let (name, value) = (name.trim(), value.trim());
        if name.is_empty() || name.contains(char::is_whitespace) || name.contains(['{', '}']) {
            bail!("line {}: \"{name}\" isn't a usable variable name", n + 1);
        }
        if !seen.insert(name.to_string()) {
            bail!("line {}: {name} is listed twice", n + 1);
        }
        let previous = old.variables.iter().find(|v| v.name == name);
        let var = if !secret {
            if previous.is_some_and(EnvVar::in_keychain) {
                secrets.push(SecretChange::Delete(name.into()));
            }
            EnvVar { name: name.into(), value: Some(value.into()), store: None, secret: false, disabled }
        } else if value == MASK {
            match previous.filter(|v| v.is_secret()) {
                Some(prev) => EnvVar { disabled, ..prev.clone() },
                None => bail!("line {}: type a value for {name}", n + 1),
            }
        } else {
            secrets.push(if value.is_empty() { SecretChange::Delete(name.into()) } else { SecretChange::Set(name.into(), value.into()) });
            EnvVar { name: name.into(), value: None, store: Some("keychain".into()), secret: false, disabled }
        };
        variables.push(var);
    }
    // Secrets whose lines were removed leave the credential store too.
    for prev in old.variables.iter().filter(|v| v.in_keychain() && !seen.contains(&v.name)) {
        secrets.push(SecretChange::Delete(prev.name.clone()));
    }
    Ok(Parsed { variables, secrets })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(name: &str, value: Option<&str>, keychain: bool) -> EnvVar {
        EnvVar {
            name: name.into(),
            value: value.map(Into::into),
            store: keychain.then(|| "keychain".into()),
            secret: false,
            disabled: false,
        }
    }

    fn env(vars: Vec<EnvVar>) -> EnvironmentFile {
        EnvironmentFile { name: "dev".into(), variables: vars, ..Default::default() }
    }

    #[test]
    fn round_trips_and_never_shows_secrets() {
        let old = env(vec![
            var("baseUrl", Some("https://api.dev"), false),
            var("token", None, true),
            EnvVar { disabled: true, ..var("debug", Some("true"), false) },
        ]);
        let text = to_text(&old);
        assert!(text.contains("baseUrl = https://api.dev\n"));
        assert!(text.contains(&format!("secret token = {MASK}\n")));
        assert!(text.contains("# debug = true\n"));

        let parsed = parse(&text, &old).unwrap();
        assert_eq!(parsed.variables, old.variables, "unchanged text, unchanged environment");
        assert!(parsed.secrets.is_empty(), "the mask keeps the stored secret");
    }

    #[test]
    fn edits_secrets_and_catches_mistakes() {
        let old = env(vec![var("token", None, true), var("key", None, true)]);
        let parsed = parse("secret token = abc\napiKey = 1\nsecret pass = hunter2\n", &old).unwrap();
        assert_eq!(
            parsed.secrets,
            vec![
                SecretChange::Set("token".into(), "abc".into()),
                SecretChange::Set("pass".into(), "hunter2".into()),
                SecretChange::Delete("key".into()),
            ]
        );
        assert!(parsed.variables.iter().all(|v| v.name == "apiKey" || v.value.is_none()), "secret values stay out of the file");

        assert!(parse("no equals sign", &old).is_err());
        assert!(parse("a = 1\na = 2", &old).is_err());
        assert!(parse("two words = 1", &old).is_err());
        assert!(parse(&format!("secret fresh = {MASK}"), &old).is_err(), "a new secret needs a value");
    }
}
