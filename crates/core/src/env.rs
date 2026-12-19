//! Environments and secrets.
//!
//! Variables with `store: keychain` keep their value in the OS credential
//! store (Windows Credential Manager, Linux keyutils), never in the YAML.

use anyhow::Result;

use crate::model::EnvironmentFile;
use crate::vars::Vars;

/// Access to the OS credential store for one project.
#[derive(Debug, Clone)]
pub struct Secrets {
    service: String,
}

impl Secrets {
    pub fn new(project_name: &str) -> Self {
        Self { service: format!("qurir:{project_name}") }
    }

    fn entry(&self, env: &str, var: &str) -> Result<keyring::Entry> {
        Ok(keyring::Entry::new(&self.service, &format!("{env}/{var}"))?)
    }

    pub fn get(&self, env: &str, var: &str) -> Option<String> {
        self.entry(env, var).ok()?.get_password().ok()
    }

    pub fn set(&self, env: &str, var: &str, value: &str) -> Result<()> {
        self.entry(env, var)?.set_password(value)?;
        Ok(())
    }

    pub fn delete(&self, env: &str, var: &str) -> Result<()> {
        match self.entry(env, var)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// All values for an environment: YAML values, then keychain values.
/// `None` gives an empty set (no environment selected).
pub fn load_vars(env: Option<&EnvironmentFile>, secrets: &Secrets) -> Vars {
    let mut vars = Vars::new();
    let Some(env) = env else { return vars };
    for var in env.variables.iter().filter(|v| !v.disabled) {
        let value = if var.in_keychain() { secrets.get(&env.name, &var.name) } else { var.value.clone() };
        if let Some(value) = value {
            vars.insert(var.name.clone(), value);
        }
    }
    vars
}

/// Write back variables that changed (from scripts or flow extracts).
/// Keychain variables go to the keychain; others into the YAML file, which
/// the caller saves. Returns true when the YAML changed.
pub fn store_vars(env: &mut EnvironmentFile, vars: &Vars, secrets: &Secrets) -> Result<bool> {
    let mut yaml_changed = false;
    for (name, value) in vars {
        match env.variables.iter_mut().find(|v| &v.name == name) {
            Some(var) if var.in_keychain() => {
                if secrets.get(&env.name, name).as_deref() != Some(value) {
                    secrets.set(&env.name, name, value)?;
                }
            }
            Some(var) if var.value.as_deref() != Some(value) => {
                var.value = Some(value.clone());
                yaml_changed = true;
            }
            Some(_) => {}
            // New variables from scripts stay in memory for the session only.
            None => {}
        }
    }
    Ok(yaml_changed)
}

/// Values that must never be shown or logged in clear: keychain/secret vars.
pub fn secret_values(env: Option<&EnvironmentFile>, vars: &Vars) -> Vec<String> {
    let Some(env) = env else { return Vec::new() };
    env.variables.iter().filter(|v| v.is_secret()).filter_map(|v| vars.get(&v.name)).filter(|v| v.len() >= 4).cloned().collect()
}

/// Replace secret values in `text` with a mask.
pub fn mask(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_string();
    for secret in secrets {
        out = out.replace(secret.as_str(), "••••••");
    }
    out
}
