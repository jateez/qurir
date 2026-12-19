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

use gpui::{prelude::*, px, size, App, Bounds, TitlebarOptions, WindowBounds, WindowOptions};

use crate::paths::PathStyle;
use crate::session::Session;
use crate::settings::Settings;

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
        let (width, height) = session.size().unwrap_or((1280., 800.));
        let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
        let window_bounds = if session.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) };
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            titlebar: Some(TitlebarOptions { title: Some("Qurir".into()), ..Default::default() }),
            ..Default::default()
        };
        cx.open_window(options, move |window, cx| cx.new(|cx| app::Qurir::new(open, settings, problem, session, window, cx)))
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
