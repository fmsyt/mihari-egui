#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod resource;

use config::{Config, Storage};

fn main() -> eframe::Result<()> {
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

    let mut native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    #[cfg(target_os = "linux")]
    if std::env::var("WINIT_UNIX_BACKEND").as_deref() != Ok("wayland") {
        use winit::platform::x11::EventLoopBuilderExtX11;
        native_options.event_loop_builder = Some(Box::new(|builder| {
            builder.with_x11();
        }));
    }

    eframe::run_native(
        "mihari",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::MihariApp::new(cc, config, config_path)))),
    )
}
