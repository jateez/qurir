//! On-disk model: OpenCollection YAML as written by Vector / Bruno.
//!
//! Every struct keeps unknown keys in `extra` so a load/save round trip never
//! drops data written by another client.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

pub type Extra = BTreeMap<String, Value>;

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyValue {
    pub name: String,
    #[serde(default)]
    pub value: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

impl KeyValue {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into(), disabled: false }
    }
}

/// `auth:` is either a bare mode (`inherit`, `none`) or a typed mapping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AuthSpec {
    Mode(String),
    Config(AuthConfig),
}

impl AuthSpec {
    pub fn is_inherit(&self) -> bool {
        matches!(self, AuthSpec::Mode(m) if m == "inherit") || matches!(self, AuthSpec::Config(AuthConfig::Inherit))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum AuthConfig {
    None,
    Inherit,
    Bearer {
        #[serde(default)]
        token: String,
    },
    Basic {
        #[serde(default)]
        username: String,
        #[serde(default)]
        password: String,
    },
    #[serde(rename = "apikey")]
    ApiKey {
        #[serde(default)]
        key: String,
        #[serde(default)]
        value: String,
        /// `header` (default) or `query`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placement: Option<String>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FormField {
    pub name: String,
    #[serde(default)]
    pub value: String,
    /// `text` (default) or `file`; for files `value` is a path.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

impl FormField {
    pub fn is_file(&self) -> bool {
        self.kind.as_deref() == Some("file")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BodyData {
    Text(String),
    Fields(Vec<FormField>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Body {
    /// json | text | xml | html | form-urlencoded | multipart-form | file | none
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<BodyData>,
}

impl Body {
    pub fn text(&self) -> &str {
        match &self.data {
            Some(BodyData::Text(t)) => t,
            _ => "",
        }
    }
    pub fn fields(&self) -> &[FormField] {
        match &self.data {
            Some(BodyData::Fields(f)) => f,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HttpSpec {
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthSpec>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn default_method() -> String {
    "GET".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Script {
    /// `before-request` or `after-response`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub code: String,
    /// `rhai` runs here. Missing means JavaScript (Vector/Bruno), which is
    /// kept on disk but not executed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

impl Script {
    pub fn is_rhai(&self) -> bool {
        self.lang.as_deref() == Some("rhai")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Runtime {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<Script>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Defaults inherited by everything below a collection or folder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Defaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Info {
    #[serde(default)]
    pub name: String,
    /// `http` or `folder`.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<f64>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A saved request and the response it got, kept for reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<HttpSpec>,
    pub response: SampleResponse,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleResponse {
    pub status: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<KeyValue>,
    #[serde(default)]
    pub body: String,
}

/// A request file or a `folder.yml`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemFile {
    #[serde(default)]
    pub info: Info,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpSpec>,
    /// Folder-level defaults (only in `folder.yml`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Defaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    #[serde(default, alias = "examples", skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<Sample>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl ItemFile {
    pub fn scripts(&self) -> &[Script] {
        self.runtime.as_ref().map(|r| r.scripts.as_slice()).unwrap_or(&[])
    }
}

/// `opencollection.yml`
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CollectionFile {
    #[serde(default)]
    pub opencollection: Option<Value>,
    #[serde(default)]
    pub info: Info,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Defaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `vector.yml` and `folders/<path>.yml`: URL prefix for a level.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PrefixFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<Value>,
    #[serde(rename = "baseUrl", default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvVar {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// `keychain` stores the value in the OS credential store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub secret: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

impl EnvVar {
    pub fn in_keychain(&self) -> bool {
        self.store.as_deref() == Some("keychain")
    }
    pub fn is_secret(&self) -> bool {
        self.secret || self.in_keychain()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EnvironmentFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<Value>,
    pub name: String,
    /// A name from [`ENV_COLORS`], to tell environments apart at a glance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default)]
    pub variables: Vec<EnvVar>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// The colours an environment can have. Names, not values: each theme
/// draws them in its own red, green...
pub const ENV_COLORS: &[&str] = &["red", "orange", "yellow", "green", "blue", "purple"];

/// One step of a chain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChainStep {
    /// Request id, e.g. `auth/login`.
    pub request: String,
    /// `variable: path` to capture from the response, where path is
    /// `body.a.b[0]`, `header.Name`, `cookie.name` or `status`.
    /// Saved as `extract` so Vector can still read the file.
    #[serde(rename = "extract", alias = "capture", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub capture: BTreeMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A chain: saved requests run in order, each able to use values captured
/// from the ones before it. Stored in `chains/` (or Vector's `flows/`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChainFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vector: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    pub name: String,
    #[serde(rename = "stopOnFailure", default = "yes")]
    pub stop_on_failure: bool,
    #[serde(default)]
    pub steps: Vec<ChainStep>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn yes() -> bool {
    true
}
