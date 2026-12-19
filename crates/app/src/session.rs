//! Where you left off: window size, the open request, environment, pane and
//! tabs. Kept in `session.toml` beside `settings.toml`, so hand-edited
//! settings are never rewritten just because you switched requests.
//!
//! Saved when the window closes or on `:q`; read at startup. A missing or
//! broken file just means a fresh start.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::settings::Settings;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Session {
    /// The workspace the rest belongs to; ignored for any other.
    pub workspace: Option<PathBuf>,
    pub request: Option<String>,
    /// Open tabs, left to right (saved requests only).
    pub tabs: Vec<String>,
    pub environment: Option<String>,
    /// `sidebar`, `url`, `request` or `response`.
    pub pane: String,
    /// `body`, `headers` or `params`.
    pub request_tab: String,
    /// `body` or `headers`.
    pub response_tab: String,
    pub sidebar_open: Option<bool>,
    /// Pane sizes, as dragged (0 when never changed).
    pub sidebar_width: f32,
    pub request_share: f32,
    /// Window size in logical pixels (0 when unknown).
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

/// Smallest size restored, so a bad file can't open an unusable window.
const MIN_SIZE: (f32, f32) = (640., 400.);

impl Session {
    fn path() -> Option<PathBuf> {
        Settings::dir().map(|d| d.join("session.toml"))
    }

    pub fn load() -> Session {
        let text = Self::path().and_then(|p| std::fs::read_to_string(p).ok());
        text.and_then(|t| toml::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else { return };
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| toml::to_string_pretty(self).map_err(std::io::Error::other))
            .and_then(|text| std::fs::write(&path, text));
        if let Err(e) = result {
            log::warn!("can't save the session: {e}");
        }
    }

    /// The window size to open with, if one was saved and is usable.
    pub fn size(&self) -> Option<(f32, f32)> {
        (self.width.is_finite() && self.height.is_finite() && self.width >= MIN_SIZE.0 && self.height >= MIN_SIZE.1)
            .then_some((self.width.min(10_000.), self.height.min(10_000.)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_silly_sizes() {
        let session =
            Session { request: Some("auth/login".into()), pane: "response".into(), width: 1400., height: 900., ..Default::default() };
        let back: Session = toml::from_str(&toml::to_string_pretty(&session).unwrap()).unwrap();
        assert_eq!(back, session);
        assert_eq!(back.size(), Some((1400., 900.)));
        assert_eq!(Session { width: 10., height: 10., ..Default::default() }.size(), None);
        assert_eq!(Session { width: f32::NAN, height: 900., ..Default::default() }.size(), None);
        let partial: Session = toml::from_str("request = \"x\"").unwrap();
        assert_eq!(partial.request.as_deref(), Some("x"), "missing fields default");
    }
}
