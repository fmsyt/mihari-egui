#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod resource;

use config::{Config, Storage};

fn main() -> eframe::Result<()> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WINIT_UNIX_BACKEND").is_none() {
        // KDE Wayland ではネイティブのウィンドウドラッグ開始が不安定なため、
        // デフォルトでは XWayland を使用する。明示指定があればそれを優先する。
        std::env::set_var("WINIT_UNIX_BACKEND", "x11");
    }

    let config_path = Config::path();
    let config = Config::load(config_path.clone());
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title("mihari")
        .with_inner_size([244.0, 224.0])
        .with_min_inner_size([200.0, 128.0])
        .with_transparent(true)
        .with_taskbar(false)
        .with_decorations(config.window.decoration)
        .with_window_level(if config.window.always_on_top {
            eframe::egui::WindowLevel::AlwaysOnTop
        } else {
            eframe::egui::WindowLevel::Normal
        });

    eframe::run_native(
        "mihari",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(app::MihariApp::new(cc, config, config_path)))),
    )
}
