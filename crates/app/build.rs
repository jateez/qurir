//! Puts the app icon into qurir.exe on Windows. GPUI uses icon resource 1
//! for the window, and Explorer and the taskbar show it too.

fn main() {
    println!("cargo:rerun-if-changed=assets/brand/qurir.ico");
    #[cfg(windows)]
    windows_icon();
}

#[cfg(windows)]
fn windows_icon() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
    let out = std::env::var("OUT_DIR").expect("set by cargo");
    // rc.exe wants forward slashes (or doubled backslashes) in the path.
    let ico = format!("{manifest}/assets/brand/qurir.ico").replace('\\', "/");
    let rc = std::path::Path::new(&out).join("qurir.rc");
    std::fs::write(&rc, format!("1 ICON \"{ico}\"\n")).expect("write qurir.rc");
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional().expect("embed the app icon");
}
