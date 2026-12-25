//! The settings screen: only the options worth changing often. Everything
//! else lives in `settings.toml` (`:settings file`).
//!
//! j/k (or arrows) move, h/l (or Enter/Space) change, Esc closes; rows are
//! clickable too. Text values like the
//! font open the command line pre-filled, so typing works like everywhere else.

use crate::settings::{CurlShell, Settings, ThemeMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Appearance,
    DarkTheme,
    LightTheme,
    Font,
    FontSize,
    Vim,
    RelativeNumbers,
    Wrap,
    HighlightYank,
    CursorBlink,
    AutoComplete,
    Timeout,
    FollowRedirects,
    InvalidCerts,
    RememberCookies,
    CurlShell,
    WslDistro,
    WslHome,
}

pub const ROWS: &[Row] = &[
    Row::Appearance,
    Row::DarkTheme,
    Row::LightTheme,
    Row::Font,
    Row::FontSize,
    Row::Vim,
    Row::RelativeNumbers,
    Row::Wrap,
    Row::HighlightYank,
    Row::CursorBlink,
    Row::AutoComplete,
    Row::Timeout,
    Row::FollowRedirects,
    Row::InvalidCerts,
    Row::RememberCookies,
    Row::CurlShell,
    Row::WslDistro,
    Row::WslHome,
];

/// The rows to show. With a fixed light or dark look there's one theme
/// row; only "follow Windows" needs a theme for each.
pub fn rows(s: &Settings) -> Vec<Row> {
    ROWS.iter()
        .copied()
        .filter(|row| !matches!((row, s.theme_mode), (Row::LightTheme, ThemeMode::Dark) | (Row::DarkTheme, ThemeMode::Light)))
        .collect()
}

/// What changing a row asks the app to do besides editing the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Follow {
    /// Settings changed; save and re-apply them.
    Apply,
    /// Open the theme picker, listing only dark (`true`) or light themes.
    PickTheme { dark: bool },
    /// Open the command line with this text typed.
    Prompt(String),
}

impl Row {
    pub fn section(self) -> Option<&'static str> {
        match self {
            Row::Appearance => Some("Look"),
            Row::Vim => Some("Editing"),
            Row::Timeout => Some("Requests"),
            Row::WslDistro => Some("WSL"),
            _ => None,
        }
    }

    pub fn label(self, s: &Settings) -> &'static str {
        let follow = s.theme_mode == ThemeMode::System;
        match self {
            Row::Appearance => "Appearance",
            Row::DarkTheme if follow => "Theme when Windows is dark",
            Row::LightTheme if follow => "Theme when Windows is light",
            Row::DarkTheme | Row::LightTheme => "Theme",
            Row::Font => "Font",
            Row::FontSize => "Font size",
            Row::Vim => "Vim keys",
            Row::RelativeNumbers => "Relative line numbers",
            Row::Wrap => "Wrap long lines",
            Row::HighlightYank => "Flash yanked text",
            Row::CursorBlink => "Blink cursor",
            Row::AutoComplete => "Suggest while typing",
            Row::Timeout => "Timeout",
            Row::FollowRedirects => "Follow redirects",
            Row::InvalidCerts => "Accept invalid certificates",
            Row::RememberCookies => "Keep cookies after closing",
            Row::CurlShell => "Copy as curl shell",
            Row::WslDistro => "Distro",
            Row::WslHome => "Linux home",
        }
    }

    pub fn value(self, s: &Settings) -> String {
        let on = |b: bool| if b { "on" } else { "off" }.to_string();
        match self {
            Row::Appearance => match s.theme_mode {
                ThemeMode::System => "follow Windows".into(),
                ThemeMode::Light => "light".into(),
                ThemeMode::Dark => "dark".into(),
            },
            Row::DarkTheme => s.dark_theme.clone(),
            Row::LightTheme => s.light_theme.clone(),
            Row::Font => s.editor_font.clone(),
            Row::FontSize => format!("{}", s.editor_font_size),
            Row::Vim => on(s.vim),
            Row::RelativeNumbers => on(s.relative_line_numbers),
            Row::Wrap => on(s.wrap),
            Row::HighlightYank => on(s.highlight_yank),
            Row::CursorBlink => on(s.cursor_blink),
            Row::AutoComplete => on(s.auto_complete),
            Row::Timeout => format!("{} s", s.request_timeout_secs),
            Row::FollowRedirects => on(s.follow_redirects),
            Row::InvalidCerts => {
                if s.allow_invalid_certs {
                    "on (dev only)".into()
                } else {
                    "off".into()
                }
            }
            Row::RememberCookies => {
                if s.remember_cookies {
                    "on (encrypted)".into()
                } else {
                    "off".into()
                }
            }
            Row::CurlShell => match s.curl_shell {
                CurlShell::Posix => "bash / WSL (POSIX)".into(),
                CurlShell::PowerShell => "PowerShell".into(),
                CurlShell::Auto => "follow OS".into(),
            },
            Row::WslDistro => s.wsl_distro.clone(),
            Row::WslHome => s.wsl_home.clone().unwrap_or_else(|| "(auto)".into()),
        }
    }

    /// A value that deserves a warning colour.
    pub fn is_risky(self, s: &Settings) -> bool {
        self == Row::InvalidCerts && s.allow_invalid_certs
    }

    /// Change the row: `forward` is l/Enter/Space, otherwise h.
    pub fn change(self, s: &mut Settings, forward: bool) -> Follow {
        let step = |v: f32, by: f32, lo: f32, hi: f32| (v + if forward { by } else { -by }).clamp(lo, hi);
        match self {
            Row::Appearance => {
                let modes = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];
                let i = modes.iter().position(|m| *m == s.theme_mode).unwrap_or(0);
                s.theme_mode = modes[if forward { (i + 1) % 3 } else { (i + 2) % 3 }];
            }
            Row::DarkTheme => return Follow::PickTheme { dark: true },
            Row::LightTheme => return Follow::PickTheme { dark: false },
            Row::Font => return Follow::Prompt(format!("font {}", s.editor_font)),
            Row::WslDistro => return Follow::Prompt(format!("wsl distro {}", s.wsl_distro)),
            Row::WslHome => return Follow::Prompt(format!("wsl home {}", s.wsl_home.as_deref().unwrap_or("/home/"))),
            Row::FontSize => {
                s.editor_font_size = step(s.editor_font_size, 1., 8., 40.);
                s.ui_font_size = (s.editor_font_size - 1.).max(8.);
            }
            Row::Vim => s.vim = !s.vim,
            Row::RelativeNumbers => s.relative_line_numbers = !s.relative_line_numbers,
            Row::Wrap => s.wrap = !s.wrap,
            Row::HighlightYank => s.highlight_yank = !s.highlight_yank,
            Row::CursorBlink => s.cursor_blink = !s.cursor_blink,
            Row::AutoComplete => s.auto_complete = !s.auto_complete,
            Row::Timeout => s.request_timeout_secs = step(s.request_timeout_secs as f32, 5., 5., 600.) as u64,
            Row::FollowRedirects => s.follow_redirects = !s.follow_redirects,
            Row::InvalidCerts => s.allow_invalid_certs = !s.allow_invalid_certs,
            Row::RememberCookies => s.remember_cookies = !s.remember_cookies,
            Row::CurlShell => {
                let shells = [CurlShell::Posix, CurlShell::PowerShell, CurlShell::Auto];
                let i = shells.iter().position(|m| *m == s.curl_shell).unwrap_or(0);
                s.curl_shell = shells[if forward { (i + 1) % 3 } else { (i + 2) % 3 }];
            }
        }
        Follow::Apply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_cycles_and_steps() {
        let mut s = Settings::default();
        assert_eq!(Row::Appearance.change(&mut s, true), Follow::Apply);
        assert_eq!(s.theme_mode, ThemeMode::Light);
        Row::Appearance.change(&mut s, false);
        Row::Appearance.change(&mut s, false);
        assert_eq!(s.theme_mode, ThemeMode::Dark);

        Row::FontSize.change(&mut s, true);
        assert_eq!(s.editor_font_size, 16.);
        assert_eq!(s.ui_font_size, 15.);

        s.request_timeout_secs = 5;
        Row::Timeout.change(&mut s, false);
        assert_eq!(s.request_timeout_secs, 5, "never below 5 s");

        assert!(!Row::InvalidCerts.is_risky(&s));
        Row::InvalidCerts.change(&mut s, true);
        assert!(Row::InvalidCerts.is_risky(&s));
    }

    #[test]
    fn text_rows_prompt() {
        let mut s = Settings::default();
        assert_eq!(Row::Font.change(&mut s, true), Follow::Prompt("font Lilex Nerd Font Mono".into()));
        assert_eq!(Row::DarkTheme.change(&mut s, true), Follow::PickTheme { dark: true });
        assert_eq!(Row::LightTheme.change(&mut s, true), Follow::PickTheme { dark: false });
    }

    #[test]
    fn one_theme_row_unless_following_windows() {
        let mut s = Settings { theme_mode: ThemeMode::Dark, ..Settings::default() };
        let themes = |s: &Settings| rows(s).into_iter().filter(|r| matches!(r, Row::DarkTheme | Row::LightTheme)).collect::<Vec<_>>();
        assert_eq!(themes(&s), [Row::DarkTheme]);
        assert_eq!(Row::DarkTheme.label(&s), "Theme");
        s.theme_mode = ThemeMode::Light;
        assert_eq!(themes(&s), [Row::LightTheme]);
        s.theme_mode = ThemeMode::System;
        assert_eq!(themes(&s), [Row::DarkTheme, Row::LightTheme]);
        assert_eq!(Row::LightTheme.label(&s), "Theme when Windows is light");
    }
}
