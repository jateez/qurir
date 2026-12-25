//! User settings in `<config>/qurir/settings.toml` (on Windows,
//! `%APPDATA%\qurir\settings.toml`). Missing fields fall back to defaults,
//! so an old or hand-edited file never stops the app from starting.

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::theme::{DEFAULT_DARK, DEFAULT_LIGHT};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    /// Follow Windows light/dark.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CurlShell {
    /// POSIX bash/zsh single-quoted curl (works directly in WSL/Linux/macOS terminals).
    #[default]
    Posix,
    /// PowerShell `curl.exe` with backtick line continuations.
    PowerShell,
    /// PowerShell on Windows, POSIX elsewhere.
    Auto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme_mode: ThemeMode,
    /// Used in dark mode.
    pub dark_theme: String,
    /// Used in light mode.
    pub light_theme: String,

    /// Your terminal font; Zed's default (.ZedMono) is Lilex too.
    pub ui_font: String,
    pub ui_font_size: f32,
    pub editor_font: String,
    pub editor_font_size: f32,

    /// Vim keys in the editors. Off: a normal editor (type straight away,
    /// Ctrl-C/V, Shift+arrows). New installs start with it off; a settings
    /// file from before this option keeps vim on.
    #[serde(default = "vim_for_older_files")]
    pub vim: bool,
    pub relative_line_numbers: bool,
    /// Wrap long lines in the body and response instead of scrolling sideways.
    pub wrap: bool,
    /// Flash the yanked text, like `vim.hl.on_yank()`.
    pub highlight_yank: bool,
    pub yank_highlight_ms: u64,
    /// Blink the cursor (500 ms, paused while typing), like Zed.
    pub cursor_blink: bool,
    /// Show completions while typing (blink.cmp style). Ctrl-n/Ctrl-p always work.
    pub auto_complete: bool,
    /// Headers, params and form fields as key/value tables; off shows them
    /// as plain text ("bulk edit").
    pub kv_table: bool,

    pub request_timeout_secs: u64,
    pub follow_redirects: bool,
    /// Accept invalid TLS certificates (dev servers only).
    pub allow_invalid_certs: bool,
    /// Keep each environment's cookies (your logins) after Qurir closes,
    /// encrypted, with the key in the Windows credential store.
    pub remember_cookies: bool,
    /// Shell quoting used by "Copy as curl".
    pub curl_shell: CurlShell,

    /// WSL distribution that `/home/...` paths point into on Windows.
    pub wsl_distro: String,
    /// Your Linux home (e.g. `/home/me`), so `wsl:~/x` works.
    pub wsl_home: Option<String>,

    /// Most recently opened first.
    pub recent_workspaces: Vec<PathBuf>,
    /// Workspaces whose scripts may run (`:trust`). Scripts can rewrite
    /// requests, so a workspace from someone else runs none until trusted.
    pub trusted_workspaces: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme_mode: ThemeMode::System,
            dark_theme: DEFAULT_DARK.into(),
            light_theme: DEFAULT_LIGHT.into(),
            ui_font: "Inter".into(),
            ui_font_size: 14.0,
            editor_font: "Lilex Nerd Font Mono".into(),
            editor_font_size: 15.0,
            vim: false,
            relative_line_numbers: true,
            wrap: false,
            highlight_yank: true,
            yank_highlight_ms: 150,
            cursor_blink: true,
            auto_complete: true,
            kv_table: true,
            request_timeout_secs: 30,
            follow_redirects: true,
            allow_invalid_certs: false,
            remember_cookies: true,
            curl_shell: CurlShell::Posix,
            wsl_distro: "Ubuntu".into(),
            wsl_home: None,
            recent_workspaces: Vec::new(),
            trusted_workspaces: Vec::new(),
        }
    }
}

fn vim_for_older_files() -> bool {
    true
}

/// Monospace fonts tried in order when the chosen editor font is not installed.
pub const FALLBACK_FONTS: &[&str] = &["Lilex Nerd Font Mono", "Lilex", "Cascadia Mono", "Consolas"];

/// Clean sans-serif fonts tried in order for UI chrome when the chosen UI font is not installed.
pub const UI_FALLBACK_FONTS: &[&str] = &["Inter", "Geist", "Segoe UI", "SF Pro Text", "Ubuntu", "Noto Sans", "DejaVu Sans"];

impl Settings {
    pub fn dir() -> Option<PathBuf> {
        // Tests never read or write the real settings.
        if cfg!(test) {
            return Some(std::env::temp_dir().join(format!("qurir-test-settings-{}", std::process::id())));
        }
        dirs::config_dir().map(|d| d.join("qurir"))
    }

    fn path() -> Option<PathBuf> {
        Self::dir().map(|d| d.join("settings.toml"))
    }

    pub fn themes_dir() -> Option<PathBuf> {
        Self::dir().map(|d| d.join("themes"))
    }

    /// Load, or defaults when there is no file or it cannot be read.
    pub fn load() -> (Settings, Option<String>) {
        let Some(path) = Self::path() else { return (Settings::default(), None) };
        let Ok(text) = std::fs::read_to_string(&path) else { return (Settings::default(), None) };
        match toml::from_str(&text) {
            Ok(settings) => (settings, None),
            Err(e) => (Settings::default(), Some(format!("{}: {e}", path.display()))),
        }
    }

    pub fn save(&self) -> Result<()> {
        let Some(path) = Self::path() else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn remember_workspace(&mut self, path: PathBuf) {
        self.recent_workspaces.retain(|p| p != &path);
        self.recent_workspaces.insert(0, path);
        self.recent_workspaces.truncate(10);
    }

    pub fn is_trusted(&self, root: &std::path::Path) -> bool {
        self.trusted_workspaces.iter().any(|p| p == root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_keep_defaults() {
        let s: Settings = toml::from_str("theme_mode = \"dark\"\ndark_theme = \"Tokyo Night\"").unwrap();
        assert_eq!(s.theme_mode, ThemeMode::Dark);
        assert_eq!(s.dark_theme, "Tokyo Night");
        assert_eq!(s.editor_font_size, 15.0);
    }

    #[test]
    fn vim_is_off_for_new_installs_and_on_for_older_files() {
        assert!(!Settings::default().vim);
        let older: Settings = toml::from_str("theme_mode = \"dark\"").unwrap();
        assert!(older.vim, "a file written before the option keeps vim");
        let chosen: Settings = toml::from_str("vim = false").unwrap();
        assert!(!chosen.vim);
    }

    #[test]
    fn round_trip() {
        let s = Settings::default();
        let back: Settings = toml::from_str(&toml::to_string_pretty(&s).unwrap()).unwrap();
        assert_eq!(s, back);
    }
}
