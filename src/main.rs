#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod resource;

use config::{Config, Storage};

fn main() -> eframe::Result<()> {
    let config_path = Config::path();
    let config = Config::load(config_path.clone());
    let mut viewport = eframe::egui::ViewportBuilder::default()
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

    #[cfg(target_os = "linux")]
    {
        // egui/winit の taskbar=false は Windows 専用なので、X11では
        // タスクバーに載らない小さな常駐ツール向けの Utility を指定する。
        // （Wayland ネイティブではこのヒントは無視される）
        viewport = viewport.with_window_type(eframe::egui::X11WindowType::Utility);
    }

    let mut native_options = eframe::NativeOptions {
        viewport,
        // X11で高速リサイズした際、vsync待ちでGLサーフェスの更新が遅れて
        // 新しく広がった領域が黒く残るのを防ぐ。
        vsync: false,
        ..Default::default()
    };

    #[cfg(target_os = "linux")]
    {
        // バックエンドは config.window.backend で選ぶ。既定（Auto）は X11 で、
        // Wayland セッションでは XWayland 経由になる。タスクバー非表示のヒントは
        // X11 専用なので、Wayland ネイティブは明示指定（または WINIT_UNIX_BACKEND）時のみ。
        use config::Backend;

        let backend = match config.window.backend {
            Backend::Auto => match std::env::var("WINIT_UNIX_BACKEND").as_deref() {
                Ok("wayland") => Backend::Wayland,
                _ => Backend::X11,
            },
            explicit => explicit,
        };

        match backend {
            Backend::Wayland => {
                use winit::platform::wayland::EventLoopBuilderExtWayland;
                native_options.event_loop_builder = Some(Box::new(|builder| {
                    builder.with_wayland();
                }));
            }
            Backend::Auto | Backend::X11 => {
                use winit::platform::x11::EventLoopBuilderExtX11;
                native_options.event_loop_builder = Some(Box::new(|builder| {
                    builder.with_x11();
                }));
            }
        }
    }

    eframe::run_native(
        "mihari",
        native_options,
        Box::new(move |cc| Ok(Box::new(app::MihariApp::new(cc, config, config_path)))),
    )
}
