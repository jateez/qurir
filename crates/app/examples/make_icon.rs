//! Renders `assets/brand/qurir.svg` into the Windows icon and PNGs.
//!
//! cargo run -p qurir --example make_icon
//!
//! Run it after changing the SVG; the outputs are committed, so a normal
//! build doesn't need this.

use std::path::Path;

use anyhow::{Context, Result};
use resvg::{tiny_skia, usvg};

/// The sizes Windows asks for (taskbar, title bar, Explorer, Alt-Tab).
const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

fn main() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand");
    let svg = std::fs::read(dir.join("qurir.svg")).context("read qurir.svg")?;
    let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())?;

    let pngs: Vec<(u32, Vec<u8>)> = ICO_SIZES.iter().map(|&s| render(&tree, s).map(|png| (s, png))).collect::<Result<_>>()?;
    std::fs::write(dir.join("qurir.ico"), ico(&pngs)?)?;
    std::fs::write(dir.join("qurir-256.png"), render(&tree, 256)?)?;
    std::fs::write(dir.join("qurir-1024.png"), render(&tree, 1024)?)?;
    Ok(())
}

fn render(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).context("pixmap")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    Ok(pixmap.encode_png()?)
}

/// An .ico holding PNG images (Windows Vista and later read these).
fn ico(images: &[(u32, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&u16::try_from(images.len())?.to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (size, png) in images {
        let side = if *size >= 256 { 0 } else { u8::try_from(*size)? }; // 0 means 256
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&u32::try_from(png.len())?.to_le_bytes());
        out.extend_from_slice(&u32::try_from(offset)?.to_le_bytes());
        offset += png.len();
    }
    for (_, png) in images {
        out.extend_from_slice(png);
    }
    Ok(out)
}
