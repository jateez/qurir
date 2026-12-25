//! Qurir: a local, offline API client.
//!
//! `qurir [workspace-folder]` opens a workspace (Windows or WSL path);
//! without one it reopens the last workspace where you left off.

// No console window behind the app in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod cmdline;
mod env_text;
mod form;
mod icons;
mod keys;
mod logging;
mod pane;
mod paths;
mod picker;
mod session;
mod settings;
mod settings_view;
mod theme;

use gpui::{point, prelude::*, px, size, App, Bounds, Pixels, Size, TitlebarOptions, WindowBounds, WindowOptions};

use crate::paths::PathStyle;
use crate::session::Session;
use crate::settings::Settings;

/// Fit a windowed client area comfortably inside the primary display's usable work area,
/// leaving room for the Windows titlebar/frame (which GPUI expands outward from client bounds)
/// and taskbar on any screen size or DPI scaling.
fn fitted_window_bounds(preferred_w: f32, preferred_h: f32, min_w: f32, min_h: f32, cx: &App) -> (Bounds<Pixels>, Size<Pixels>) {
    let Some(display) = cx.primary_display() else {
        let w = preferred_w.max(min_w);
        let h = preferred_h.max(min_h);
        return (Bounds::centered(None, size(px(w), px(h)), cx), size(px(min_w), px(min_h)));
    };
    let visible = display.visible_bounds();
    let vw = f32::from(visible.size.width);
    let vh = f32::from(visible.size.height);
    let max_w = (vw - 48.).min(vw * 0.90).max(360.);
    let max_h = (vh - 96.).min(vh * 0.86).max(280.);
    let eff_min_w = min_w.min(max_w);
    let eff_min_h = min_h.min(max_h);
    let w = preferred_w.clamp(eff_min_w, max_w);
    let h = preferred_h.clamp(eff_min_h, max_h);
    let x = f32::from(visible.origin.x) + ((vw - w) * 0.5).max(16.);
    let y = f32::from(visible.origin.y) + ((vh - h) * 0.5).max(40.);
    (Bounds::new(point(px(x), px(y)), size(px(w), px(h))), size(px(eff_min_w), px(eff_min_h)))
}

fn main() {
    logging::init();
    let (settings, problem) = Settings::load();
    if let Some(problem) = &problem {
        log::warn!("settings: {problem}");
    }
    let session = Session::load();
    let style = PathStyle::native(&settings.wsl_distro, settings.wsl_home.as_deref());
    let open = std::env::args().nth(1).map(|arg| paths::resolve(&arg, &style));

    gpui_platform::application().with_assets(icons::Icons).run(move |cx: &mut App| {
        let (width, height) = session.size().unwrap_or((1160., 720.));
        let (bounds, min_size) = fitted_window_bounds(width, height, 640., 420., cx);
        let window_bounds = if session.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) };
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            window_min_size: Some(min_size),
            titlebar: Some(TitlebarOptions { title: Some("Qurir".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| app::Qurir::new(open, settings, problem, session, window, cx));
            window.activate_window();
            view
        })
        .detach_and_log_err(cx);
        // Closing the window ends the app rather than leaving it running unseen.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
