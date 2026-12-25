//! Themes. Each one is a small palette taken from the theme's official
//! colours; every UI role is derived from the palette the same way, so all
//! themes look consistent. User themes are TOML files with the same fields
//! in `<config>/qurir/themes/`.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    Light,
    Dark,
}

/// Colours as `0xRRGGBB`.
#[derive(Debug, Clone, Deserialize)]
pub struct Palette {
    pub name: String,
    pub appearance: Appearance,
    /// Editor and main background.
    #[serde(deserialize_with = "hex")]
    pub bg: u32,
    /// Side panels and status bar, a step away from `bg`.
    #[serde(deserialize_with = "hex")]
    pub panel: u32,
    /// Raised things: popups, hovered rows, the active tab.
    #[serde(deserialize_with = "hex")]
    pub surface: u32,
    /// Selection and borders.
    #[serde(deserialize_with = "hex")]
    pub selection: u32,
    #[serde(deserialize_with = "hex")]
    pub fg: u32,
    /// Comments, hints, punctuation.
    #[serde(deserialize_with = "hex")]
    pub muted: u32,
    #[serde(deserialize_with = "hex")]
    pub red: u32,
    #[serde(deserialize_with = "hex")]
    pub orange: u32,
    #[serde(deserialize_with = "hex")]
    pub yellow: u32,
    #[serde(deserialize_with = "hex")]
    pub green: u32,
    #[serde(deserialize_with = "hex")]
    pub cyan: u32,
    #[serde(deserialize_with = "hex")]
    pub blue: u32,
    #[serde(deserialize_with = "hex")]
    pub purple: u32,
    /// The theme's signature colour (cursor, focus ring, active item).
    #[serde(deserialize_with = "hex")]
    pub accent: u32,
}

fn hex<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let s = String::deserialize(d)?;
    u32::from_str_radix(s.trim_start_matches('#'), 16).map_err(serde::de::Error::custom)
}

fn blend(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| -> u32 {
        let ca = ((a >> shift) & 0xff) as f32;
        let cb = ((b >> shift) & 0xff) as f32;
        (ca + (cb - ca) * t).round().clamp(0., 255.) as u32
    };
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

fn relative_luminance(rgb: u32) -> f32 {
    let lin = |c: u32| {
        let s = c as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin((rgb >> 16) & 0xff) + 0.7152 * lin((rgb >> 8) & 0xff) + 0.0722 * lin(rgb & 0xff)
}

fn contrast_ratio(a: u32, b: u32) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Nudges `color` toward `toward` (and then `extreme` if needed) so it meets `min_ratio` against every background.
fn ensure_contrast(color: u32, bgs: &[u32], toward: u32, extreme: u32, min_ratio: f32) -> u32 {
    let ok = |c: u32| bgs.iter().all(|&bg| contrast_ratio(c, bg) >= min_ratio);
    if ok(color) {
        return color;
    }
    let target = if ok(toward) { toward } else { extreme };
    let (mut lo, mut hi) = (0.0_f32, 1.0_f32);
    for _ in 0..12 {
        let mid = (lo + hi) * 0.5;
        if ok(blend(color, target, mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend(color, target, hi)
}

/// What the UI paints with. Derived from a [`Palette`].
#[derive(Debug, Clone)]
#[allow(dead_code)] // name and appearance are for user themes and future UI
pub struct Theme {
    pub name: String,
    pub appearance: Appearance,
    pub bg: u32,
    pub panel: u32,
    pub surface: u32,
    pub border: u32,
    /// Crisper border for interactive controls, inputs, and floating panels.
    pub strong_border: u32,
    /// Calm semantic focus/highlight colour (Vercel blue in monochrome Geist themes).
    pub focus_ring: u32,
    pub selection: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub cursor: u32,
    /// Flash after a yank.
    pub yank: u32,
    pub search_match: u32,
    pub error: u32,
    pub warning: u32,
    pub success: u32,
    pub syntax: Syntax,
}

#[derive(Debug, Clone)]
pub struct Syntax {
    pub key: u32,
    pub string: u32,
    pub number: u32,
    pub literal: u32,
    pub punctuation: u32,
    pub tag: u32,
    pub attribute: u32,
    pub comment: u32,
    pub variable: u32,
}

impl Theme {
    pub fn from_palette(p: &Palette) -> Self {
        let (mix, strong_mix) = match p.appearance {
            Appearance::Dark => (0.22, 0.42),
            Appearance::Light => (0.24, 0.46),
        };
        let surfaces = [p.bg, p.panel, p.surface];
        let extreme = match p.appearance {
            Appearance::Dark => 0xfafafa,
            Appearance::Light => 0x0a0a0a,
        };
        // Guarantee readable primary/secondary text and crisp focus highlights across all 22+ themes
        // (Geist Dark/Light already exceed WCAG AA, so their exact colours stay untouched).
        let fg = ensure_contrast(p.fg, &surfaces, p.fg, extreme, 4.8);
        let muted = ensure_contrast(p.muted, &surfaces, fg, extreme, 4.3);
        let raw_focus = if p.accent == p.fg { p.blue } else { p.accent };
        let focus_ring = ensure_contrast(raw_focus, &[p.bg, p.surface], fg, extreme, 3.5);
        Self {
            name: p.name.clone(),
            appearance: p.appearance,
            bg: p.bg,
            panel: p.panel,
            surface: p.surface,
            border: blend(p.bg, muted, mix),
            strong_border: blend(p.bg, muted, strong_mix),
            focus_ring,
            selection: p.selection,
            fg,
            muted,
            accent: p.accent,
            cursor: p.accent,
            yank: p.yellow,
            search_match: p.orange,
            error: p.red,
            warning: p.yellow,
            success: p.green,
            syntax: Syntax {
                key: p.blue,
                string: p.green,
                number: p.orange,
                literal: p.purple,
                punctuation: p.muted,
                tag: p.red,
                attribute: p.yellow,
                comment: p.muted,
                variable: p.cyan,
            },
        }
    }

    /// Subtle dimmed scrim behind centered modal dialogs.
    pub fn scrim(&self) -> gpui::Rgba {
        match self.appearance {
            Appearance::Dark => gpui::rgba(0x0000_0066),
            Appearance::Light => gpui::rgba(0x0000_0038),
        }
    }

    /// Soft diffused elevation shadow for centered modals and command palettes.
    pub fn elevated_shadow(&self) -> Vec<gpui::BoxShadow> {
        let (a1, a2) = match self.appearance {
            Appearance::Dark => (0x0000_0078, 0x0000_0048),
            Appearance::Light => (0x0000_0024, 0x0000_0012),
        };
        vec![
            gpui::BoxShadow {
                color: gpui::Hsla::from(gpui::rgba(a1)),
                offset: gpui::point(gpui::px(0.), gpui::px(10.)),
                blur_radius: gpui::px(28.),
                spread_radius: gpui::px(0.),
                inset: false,
            },
            gpui::BoxShadow {
                color: gpui::Hsla::from(gpui::rgba(a2)),
                offset: gpui::point(gpui::px(0.), gpui::px(2.)),
                blur_radius: gpui::px(8.),
                spread_radius: gpui::px(0.),
                inset: false,
            },
        ]
    }

    /// Crisp soft shadow for dropdown menus, tooltips, find bars, and popovers.
    pub fn popover_shadow(&self) -> Vec<gpui::BoxShadow> {
        let alpha = match self.appearance {
            Appearance::Dark => 0x0000_0066,
            Appearance::Light => 0x0000_001E,
        };
        vec![gpui::BoxShadow {
            color: gpui::Hsla::from(gpui::rgba(alpha)),
            offset: gpui::point(gpui::px(0.), gpui::px(4.)),
            blur_radius: gpui::px(14.),
            spread_radius: gpui::px(0.),
            inset: false,
        }]
    }

    pub fn method_color(&self, method: &str) -> u32 {
        match method {
            "GET" => self.success,
            "POST" => self.warning,
            "PUT" => self.syntax.key,
            "PATCH" => self.syntax.literal,
            "DELETE" => self.error,
            _ => self.syntax.variable,
        }
    }

    /// An environment's colour (see `ENV_COLORS`) in this theme.
    pub fn env_color(&self, name: &str) -> Option<u32> {
        Some(match name {
            "red" => self.error,
            "orange" => self.search_match,
            "yellow" => self.warning,
            "green" => self.success,
            "blue" => self.syntax.key,
            "purple" => self.syntax.literal,
            _ => return None,
        })
    }

    pub fn status_color(&self, status: u16) -> u32 {
        match status {
            200..=299 => self.success,
            300..=399 => self.syntax.variable,
            400..=499 => self.warning,
            _ => self.error,
        }
    }
}

#[allow(clippy::too_many_arguments)]
const fn palette(
    name: &'static str,
    appearance: Appearance,
    [bg, panel, surface, selection]: [u32; 4],
    [fg, muted]: [u32; 2],
    [red, orange, yellow, green, cyan, blue, purple]: [u32; 7],
    accent: u32,
) -> BuiltIn {
    BuiltIn { name, appearance, colors: [bg, panel, surface, selection, fg, muted, red, orange, yellow, green, cyan, blue, purple, accent] }
}

/// A palette that lives in the binary.
pub struct BuiltIn {
    pub name: &'static str,
    pub appearance: Appearance,
    colors: [u32; 14],
}

impl BuiltIn {
    pub fn palette(&self) -> Palette {
        let c = self.colors;
        Palette {
            name: self.name.to_string(),
            appearance: self.appearance,
            bg: c[0],
            panel: c[1],
            surface: c[2],
            selection: c[3],
            fg: c[4],
            muted: c[5],
            red: c[6],
            orange: c[7],
            yellow: c[8],
            green: c[9],
            cyan: c[10],
            blue: c[11],
            purple: c[12],
            accent: c[13],
        }
    }
}

use Appearance::{Dark, Light};

#[rustfmt::skip]
pub const BUILT_IN: &[BuiltIn] = &[
    //       name                     look   bg        panel     surface   selection   fg        muted       red       orange    yellow    green     cyan      blue      purple      accent
    palette("Geist Dark",            Dark,  [0x0a0a0a, 0x111111, 0x18181b, 0x27272a], [0xfafafa, 0x8e8e98], [0xff5555, 0xf97316, 0xf5a623, 0x22c55e, 0x38bdf8, 0x3291ff, 0xc084fc], 0xfafafa),
    palette("Geist Light",           Light, [0xffffff, 0xfafafa, 0xf4f4f5, 0xe4e4e7], [0x0a0a0a, 0x52525b], [0xdc2626, 0xea580c, 0xb45309, 0x059669, 0x0891b2, 0x0070f3, 0x7c3aed], 0x0a0a0a),
    palette("Gruvbox Dark",          Dark,  [0x282828, 0x1d2021, 0x3c3836, 0x504945], [0xebdbb2, 0x928374], [0xfb4934, 0xfe8019, 0xfabd2f, 0xb8bb26, 0x8ec07c, 0x83a598, 0xd3869b], 0xfabd2f),
    palette("Gruvbox Light",         Light, [0xfbf1c7, 0xf2e5bc, 0xebdbb2, 0xd5c4a1], [0x3c3836, 0x928374], [0x9d0006, 0xaf3a03, 0xb57614, 0x79740e, 0x427b58, 0x076678, 0x8f3f71], 0xaf3a03),
    palette("Gruvbox Material Dark", Dark,  [0x282828, 0x1d2021, 0x32302f, 0x45403d], [0xd4be98, 0x928374], [0xea6962, 0xe78a4e, 0xd8a657, 0xa9b665, 0x89b482, 0x7daea3, 0xd3869b], 0xa9b665),
    palette("Gruvbox Material Light",Light, [0xfbf1c7, 0xf2e5bc, 0xf4e8be, 0xe0cfa9], [0x654735, 0xa89984], [0xc14a4a, 0xc35e0a, 0xb47109, 0x6c782e, 0x4c7a5d, 0x45707a, 0x945e80], 0x6c782e),
    palette("Everforest Dark",       Dark,  [0x2d353b, 0x232a2e, 0x343f44, 0x475258], [0xd3c6aa, 0x859289], [0xe67e80, 0xe69875, 0xdbbc7f, 0xa7c080, 0x83c092, 0x7fbbb3, 0xd699b6], 0xa7c080),
    palette("Everforest Light",      Light, [0xfdf6e3, 0xefebd4, 0xf4f0d9, 0xe6e2cc], [0x5c6a72, 0x939f91], [0xf85552, 0xf57d26, 0xdfa000, 0x8da101, 0x35a77c, 0x3a94c5, 0xdf69ba], 0x8da101),
    palette("Tokyo Night",           Dark,  [0x1a1b26, 0x16161e, 0x292e42, 0x33467c], [0xc0caf5, 0x565f89], [0xf7768e, 0xff9e64, 0xe0af68, 0x9ece6a, 0x7dcfff, 0x7aa2f7, 0xbb9af7], 0x7aa2f7),
    palette("Tokyo Night Day",       Light, [0xe1e2e7, 0xd0d5e3, 0xc4c8da, 0xb7c1e3], [0x3760bf, 0x848cb5], [0xf52a65, 0xb15c00, 0x8c6c3e, 0x587539, 0x007197, 0x2e7de9, 0x9854f1], 0x2e7de9),
    palette("Monokai",               Dark,  [0x272822, 0x1e1f1c, 0x3e3d32, 0x49483e], [0xf8f8f2, 0x75715e], [0xf92672, 0xfd971f, 0xe6db74, 0xa6e22e, 0x66d9ef, 0x66d9ef, 0xae81ff], 0xa6e22e),
    palette("Catppuccin Mocha",      Dark,  [0x1e1e2e, 0x181825, 0x313244, 0x45475a], [0xcdd6f4, 0x6c7086], [0xf38ba8, 0xfab387, 0xf9e2af, 0xa6e3a1, 0x94e2d5, 0x89b4fa, 0xcba6f7], 0xcba6f7),
    palette("Catppuccin Latte",      Light, [0xeff1f5, 0xe6e9ef, 0xccd0da, 0xbcc0cc], [0x4c4f69, 0x9ca0b0], [0xd20f39, 0xfe640b, 0xdf8e1d, 0x40a02b, 0x179299, 0x1e66f5, 0x8839ef], 0x8839ef),
    palette("Kanagawa Wave",         Dark,  [0x1f1f28, 0x16161d, 0x2a2a37, 0x2d4f67], [0xdcd7ba, 0x727169], [0xe46876, 0xffa066, 0xe6c384, 0x98bb6c, 0x7aa89f, 0x7e9cd8, 0x957fb8], 0x7e9cd8),
    palette("Kanagawa Lotus",        Light, [0xf2ecbc, 0xe5ddb0, 0xe7dba0, 0xc9cbd1], [0x545464, 0x8a8980], [0xc84053, 0xcc6d00, 0x77713f, 0x6f894e, 0x597b75, 0x4d699b, 0x624c83], 0x4d699b),
    palette("Rosé Pine",             Dark,  [0x191724, 0x1f1d2e, 0x26233a, 0x403d52], [0xe0def4, 0x6e6a86], [0xeb6f92, 0xebbcba, 0xf6c177, 0x31748f, 0x9ccfd8, 0x9ccfd8, 0xc4a7e7], 0xebbcba),
    palette("Rosé Pine Dawn",        Light, [0xfaf4ed, 0xfffaf3, 0xf2e9e1, 0xdfdad9], [0x575279, 0x9893a5], [0xb4637a, 0xd7827e, 0xea9d34, 0x286983, 0x56949f, 0x56949f, 0x907aa9], 0xd7827e),
    palette("Nord",                  Dark,  [0x2e3440, 0x272c36, 0x3b4252, 0x434c5e], [0xd8dee9, 0x616e88], [0xbf616a, 0xd08770, 0xebcb8b, 0xa3be8c, 0x88c0d0, 0x81a1c1, 0xb48ead], 0x88c0d0),
    palette("One Dark",              Dark,  [0x282c34, 0x21252b, 0x2c313a, 0x3e4451], [0xabb2bf, 0x5c6370], [0xe06c75, 0xd19a66, 0xe5c07b, 0x98c379, 0x56b6c2, 0x61afef, 0xc678dd], 0x61afef),
    palette("One Light",             Light, [0xfafafa, 0xf0f0f0, 0xe5e5e6, 0xd4d4d6], [0x383a42, 0xa0a1a7], [0xe45649, 0x986801, 0xc18401, 0x50a14f, 0x0184bc, 0x4078f2, 0xa626a4], 0x4078f2),
    palette("Solarized Dark",        Dark,  [0x002b36, 0x00212b, 0x073642, 0x0f4a58], [0x93a1a1, 0x586e75], [0xdc322f, 0xcb4b16, 0xb58900, 0x859900, 0x2aa198, 0x268bd2, 0x6c71c4], 0x268bd2),
    palette("Solarized Light",       Light, [0xfdf6e3, 0xeee8d5, 0xeee8d5, 0xdcd6c3], [0x586e75, 0x93a1a1], [0xdc322f, 0xcb4b16, 0xb58900, 0x859900, 0x2aa198, 0x268bd2, 0x6c71c4], 0x268bd2),
];

/// Defaults use Vercel-clean Geist Dark / Geist Light; Gruvbox and other classic palettes remain built in.
pub const DEFAULT_DARK: &str = "Geist Dark";
pub const DEFAULT_LIGHT: &str = "Geist Light";

/// All themes: built-in, then valid user TOML files from `dir`.
/// Broken user files are skipped with a message instead of failing startup.
pub fn all_palettes(user_dir: Option<&std::path::Path>) -> (Vec<Palette>, Vec<String>) {
    let mut palettes: Vec<Palette> = BUILT_IN.iter().map(BuiltIn::palette).collect();
    let mut problems = Vec::new();
    let Some(dir) = user_dir else { return (palettes, problems) };
    let Ok(entries) = std::fs::read_dir(dir) else { return (palettes, problems) };
    for path in entries.filter_map(|e| e.ok()).map(|e| e.path()) {
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| toml::from_str::<Palette>(&text).map_err(|e| e.to_string()));
        match parsed {
            Ok(p) => {
                palettes.retain(|existing| existing.name != p.name);
                palettes.push(p);
            }
            Err(e) => problems.push(format!("{}: {e}", path.display())),
        }
    }
    (palettes, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_exist_and_names_are_unique() {
        let (all, _) = all_palettes(None);
        assert!(all.iter().any(|p| p.name == DEFAULT_DARK && p.appearance == Dark));
        assert!(all.iter().any(|p| p.name == DEFAULT_LIGHT && p.appearance == Light));
        let mut names: Vec<_> = all.iter().map(|p| p.name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all.len());
        for p in &all {
            let t = Theme::from_palette(p);
            assert_ne!(t.border, t.selection, "{} border should be distinct from selection", p.name);
            assert!(contrast_ratio(t.fg, t.bg) >= 4.5, "{} fg/bg contrast too low", p.name);
            assert!(contrast_ratio(t.fg, t.surface) >= 4.5, "{} fg/surface contrast too low", p.name);
            assert!(contrast_ratio(t.muted, t.bg) >= 4.2, "{} muted/bg contrast too low", p.name);
            assert!(contrast_ratio(t.muted, t.surface) >= 4.2, "{} muted/surface contrast too low", p.name);
            assert!(contrast_ratio(t.focus_ring, t.bg) >= 3.4, "{} focus_ring/bg contrast too low", p.name);
        }
    }

    #[test]
    fn user_theme_toml_parses() {
        let text = r##"
            name = "Mine"
            appearance = "dark"
            bg = "#101010"
            panel = "#0a0a0a"
            surface = "#202020"
            selection = "#303030"
            fg = "#eeeeee"
            muted = "#777777"
            red = "#ff0000"
            orange = "#ff8800"
            yellow = "#ffff00"
            green = "#00ff00"
            cyan = "#00ffff"
            blue = "#0000ff"
            purple = "#ff00ff"
            accent = "#00ff00"
        "##;
        let p: Palette = toml::from_str(text).unwrap();
        assert_eq!(Theme::from_palette(&p).bg, 0x101010);
    }
}
