//! The app's icons: [Lucide](https://lucide.dev) (ISC; see
//! `assets/icons/LICENSE`), built into the binary, so nothing is read from
//! disk. GPUI paints an SVG as a mask in the element's text colour, so one
//! drawing works in every theme.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{prelude::*, px, rgb, svg, AssetSource, SharedString, Svg};

/// Declares the icons: variant, Lucide name.
macro_rules! icons {
    ($($variant:ident => $file:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon { $($variant,)* }

        impl Icon {
            const ALL: &[Icon] = &[$(Icon::$variant,)*];

            /// The Lucide file name.
            fn name(self) -> &'static str {
                match self { $(Icon::$variant => $file,)* }
            }

            /// The SVG, built into the binary.
            fn bytes(self) -> &'static [u8] {
                match self { $(Icon::$variant => include_bytes!(concat!("../assets/icons/", $file, ".svg")),)* }
            }
        }
    };
}

icons! {
    ArrowDown => "arrow-down",
    ArrowUp => "arrow-up",
    Bookmark => "bookmark",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    CircleDashed => "circle-dashed",
    Clipboard => "clipboard-paste",
    Command => "command",
    Cookie => "cookie",
    Copy => "copy",
    Download => "download",
    Eye => "eye",
    Export => "upload",
    FilePlus => "file-plus",
    FileText => "file-text",
    Folder => "folder",
    FolderOpen => "folder-open",
    Grip => "grip-vertical",
    Import => "import",
    Keyboard => "keyboard",
    Layers => "layers",
    Monitor => "monitor",
    Moon => "moon",
    Palette => "palette",
    PanelLeft => "panel-left",
    Pencil => "pencil",
    Plus => "plus",
    Replace => "replace",
    ReplaceAll => "replace-all",
    Save => "save",
    Scissors => "scissors",
    Search => "search",
    SelectAll => "square-dashed",
    Send => "send",
    Settings => "settings-2",
    Sun => "sun",
    Table => "table-2",
    Terminal => "terminal",
    Variable => "variable",
    Trash => "trash-2",
    Wrap => "wrap-text",
    X => "x",
}

impl Icon {
    pub fn path(self) -> SharedString {
        format!("icons/{}.svg", self.name()).into()
    }

    /// The icon at `size` pixels, in `color`.
    pub fn draw(self, size: f32, color: u32) -> Svg {
        svg().path(self.path()).size(px(size)).flex_none().text_color(rgb(color))
    }
}

/// Serves `icons/<name>.svg` to GPUI.
pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let name = path.strip_prefix("icons/").and_then(|p| p.strip_suffix(".svg"));
        Ok(name.and_then(|name| Icon::ALL.iter().find(|i| i.name() == name)).map(|i| Cow::Borrowed(i.bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).filter(|p| p.starts_with(path)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_served_and_is_svg() {
        for icon in Icon::ALL {
            let bytes = Icons.load(&icon.path()).unwrap().expect("served");
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(text.contains("<svg") && text.trim_end().ends_with("</svg>"), "{icon:?}");
            assert!(text.contains("viewBox=\"0 0 24 24\""), "{icon:?}");
        }
        assert!(Icons.load("icons/nope.svg").unwrap().is_none());
        assert!(Icons.load("../secrets.svg").unwrap().is_none());
    }
}
