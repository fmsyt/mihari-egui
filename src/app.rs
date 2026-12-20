use std::{
    collections::{HashSet, VecDeque},
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    config::{Config, Storage},
    resource::{
        measure_cpu_state, measure_memory_state, measure_swap_state, CPUState, MemoryState,
        SwapState,
    },
};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use palette::{Clamp, FromColor, Oklch, Srgb};
use sysinfo::{MemoryRefreshKind, RefreshKind};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuItem},
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

const HISTORY_LENGTH: usize = 60;
const DISK_BASE_SCALE_MBPS: f32 = 100.0;

const DISK_READ_COLOR: Color32 = Color32::from_rgb(75, 175, 255);
const DISK_WRITE_COLOR: Color32 = Color32::from_rgb(255, 145, 75);

struct Sample {
    cpu: Vec<CPUState>,
    memory: MemoryState,
    swap: SwapState,
    disks: Vec<DiskSample>,
}

struct DiskSample {
    id: String,
    name: String,
    read_mbps: f32,
    write_mbps: f32,
}

struct History {
    lines: Vec<VecDeque<f32>>,
}

impl History {
    fn new(line_count: usize) -> Self {
        Self {
            lines: (0..line_count)
                .map(|_| VecDeque::from(vec![0.0; HISTORY_LENGTH]))
                .collect(),
        }
    }

    fn push(&mut self, values: impl IntoIterator<Item = f32>) {
        for (index, value) in values.into_iter().enumerate() {
            if self.lines.len() <= index {
                self.lines.push(VecDeque::from(vec![0.0; HISTORY_LENGTH]));
            }
            self.lines[index].pop_front();
            self.lines[index].push_back(value.max(0.0));
        }
    }

    fn maximum(&self) -> f32 {
        self.lines
            .iter()
            .flat_map(|line| line.iter().copied())
            .fold(0.0, f32::max)
    }
}

struct DiskHistory {
    id: String,
    name: String,
    history: History,
}

impl DiskHistory {
    fn new(sample: &DiskSample) -> Self {
        let mut history = History::new(2);
        history.push([sample.read_mbps, sample.write_mbps]);
        Self {
            id: sample.id.clone(),
            name: sample.name.clone(),
            history,
        }
    }

    fn update(&mut self, sample: &DiskSample) {
        self.name.clone_from(&sample.name);
        self.history.push([sample.read_mbps, sample.write_mbps]);
    }
}

pub struct MihariApp {
    config: Config,
    config_path: PathBuf,
    rx: Receiver<Sample>,
    running: Arc<AtomicBool>,
    cpu: History,
    memory: History,
    swap: History,
    disks: Vec<DiskHistory>,
    current: Option<Sample>,
    _tray_icon: Option<TrayIcon>,
    quitting: bool,
    initial_window_level_applied: bool,
    settings_open: bool,
}

impl MihariApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: Config, config_path: PathBuf) -> Self {
        #[cfg(target_os = "linux")]
        if let Err(error) = set_x11_skip_taskbar(cc) {
            eprintln!("Failed to set X11 skip-taskbar hint: {error}");
        }

        install_japanese_font(&cc.egui_ctx);
        apply_theme(&cc.egui_ctx, config.window.theme.as_deref());

        let (tx, rx) = mpsc::sync_channel(1);
        let running = Arc::new(AtomicBool::new(true));
        let worker_running = running.clone();
        let interval = config.monitor.update_interval.max(100);
        let tray_icon = match create_tray_icon() {
            Ok(icon) => Some(icon),
            Err(error) => {
                eprintln!("Failed to create tray icon: {error}");
                None
            }
        };
        let cpu_count = thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1);

        thread::spawn(move || {
            let mut disks = sysinfo::Disks::new_with_refreshed_list();
            let mut previous_disk_ids: HashSet<String> = disks.iter().map(disk_identity).collect();
            let mut last_disk_refresh = Instant::now();

            while worker_running.load(Ordering::Relaxed) {
                let cpu = match measure_cpu_state(interval) {
                    Ok(value) => value,
                    Err(error) => {
                        eprintln!("Failed to measure CPU: {error}");
                        thread::sleep(Duration::from_millis(interval));
                        continue;
                    }
                };
                let mut system = sysinfo::System::new_with_specifics(
                    RefreshKind::nothing().with_memory(MemoryRefreshKind::everything()),
                );
                system.refresh_memory();
                disks.refresh(true);
                let now = Instant::now();
                let elapsed = now
                    .duration_since(last_disk_refresh)
                    .as_secs_f64()
                    .max(0.001);
                last_disk_refresh = now;
                let current_disk_ids: HashSet<String> = disks.iter().map(disk_identity).collect();
                let mut sampled_disk_ids = HashSet::new();
                let disk_samples = disks
                    .iter()
                    .filter_map(|disk| {
                        let id = disk_identity(disk);
                        if !sampled_disk_ids.insert(id.clone()) {
                            return None;
                        }
                        let name = id.clone();
                        let usage = disk.usage();
                        let (read_mbps, write_mbps) = if previous_disk_ids.contains(&id) {
                            (
                                usage.read_bytes as f64 / elapsed / 1_000_000.0,
                                usage.written_bytes as f64 / elapsed / 1_000_000.0,
                            )
                        } else {
                            (0.0, 0.0)
                        };

                        Some(DiskSample {
                            id,
                            name,
                            read_mbps: read_mbps as f32,
                            write_mbps: write_mbps as f32,
                        })
                    })
                    .collect();
                previous_disk_ids = current_disk_ids;
                let sample = Sample {
                    cpu,
                    memory: measure_memory_state(&system),
                    swap: measure_swap_state(&system),
                    disks: disk_samples,
                };
                if tx.send(sample).is_err() {
                    break;
                }
            }
        });

        Self {
            config,
            config_path,
            rx,
            running,
            cpu: History::new(cpu_count),
            memory: History::new(1),
            swap: History::new(1),
            disks: Vec::new(),
            current: None,
            _tray_icon: tray_icon,
            quitting: false,
            initial_window_level_applied: false,
            settings_open: false,
        }
    }

    fn handle_tray_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show_main_window(ctx);
            }
        }

        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.as_ref() {
                "show" => show_main_window(ctx),
                "quit" => {
                    self.quitting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                _ => {}
            }
        }
    }

    fn receive_samples(&mut self) {
        while let Ok(sample) = self.rx.try_recv() {
            self.cpu
                .push(sample.cpu.iter().map(|cpu| (1.0 - cpu.idle) * 100.0));
            self.memory
                .push([percentage(sample.memory.used, sample.memory.total)]);
            self.swap
                .push([percentage(sample.swap.used, sample.swap.total)]);
            self.disks
                .retain(|history| sample.disks.iter().any(|disk| disk.id == history.id));
            for disk in &sample.disks {
                if let Some(history) = self.disks.iter_mut().find(|history| history.id == disk.id) {
                    history.update(disk);
                } else {
                    self.disks.push(DiskHistory::new(disk));
                }
            }
            self.current = Some(sample);
        }
    }

    fn save_config(&self) {
        if let Err(error) = self.config.save(self.config_path.clone()) {
            eprintln!("Failed to save config: {error}");
        }
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.menu_button("テーマ", |ui| {
            for (label, value) in [
                ("システム", None),
                ("ライト", Some("light")),
                ("ダーク", Some("dark")),
            ] {
                if ui
                    .selectable_label(self.config.window.theme.as_deref() == value, label)
                    .clicked()
                {
                    self.config.window.theme = value.map(str::to_owned);
                    apply_theme(ctx, value);
                    self.save_config();
                    ui.close_menu();
                }
            }
        });

        if ui
            .checkbox(&mut self.config.window.always_on_top, "常に手前に表示")
            .changed()
        {
            let level = if self.config.window.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
            self.save_config();
        }

        if ui
            .checkbox(&mut self.config.window.decoration, "ウィンドウ枠")
            .changed()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(
                self.config.window.decoration,
            ));
            self.save_config();
        }

        ui.separator();

        if ui.button("設定...").clicked() {
            self.settings_open = true;
            ui.close_menu();
        }

        ui.separator();

        if ui.button("終了").clicked() {
            self.quitting = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn show_settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }

        let viewport_id = egui::ViewportId::from_hash_of("mihari-settings");
        let viewport = egui::ViewportBuilder::default()
            .with_title("mihari 設定")
            .with_inner_size([280.0, 180.0])
            .with_min_inner_size([240.0, 150.0]);

        let mut config_changed = false;
        ctx.show_viewport_immediate(viewport_id, viewport, |ctx, _class| {
            if ctx.input(|input| input.viewport().close_requested()) {
                self.settings_open = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }

            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("表示する項目");
                ui.separator();
                config_changed |= ui
                    .checkbox(&mut self.config.monitor.resource.cpu.show, "CPU")
                    .changed();
                config_changed |= ui
                    .checkbox(
                        &mut self.config.monitor.resource.memory.show,
                        "メモリ（RAM）",
                    )
                    .changed();
                config_changed |= ui
                    .checkbox(&mut self.config.monitor.resource.swap.show, "Swap")
                    .changed();
                config_changed |= ui
                    .checkbox(&mut self.config.monitor.resource.disk.show, "ディスク I/O")
                    .changed();
            });
        });

        if config_changed {
            self.save_config();
            ctx.request_repaint();
        }
    }
}

impl eframe::App for MihariApp {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        let color = if self.config.window.decoration {
            if visuals.dark_mode {
                Color32::BLACK
            } else {
                Color32::WHITE
            }
        } else {
            Color32::TRANSPARENT
        };
        color.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.initial_window_level_applied {
            let level = if self.config.window.always_on_top {
                egui::WindowLevel::AlwaysOnTop
            } else {
                egui::WindowLevel::Normal
            };
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
            self.initial_window_level_applied = true;
        }

        self.receive_samples();
        self.handle_tray_events(ctx);
        ctx.request_repaint_after(Duration::from_millis(100));

        if ctx.input(|input| input.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let resize_direction = if self.config.window.decoration {
                    None
                } else {
                    ctx.pointer_hover_pos()
                        .and_then(|pointer| resize_direction(ui.max_rect(), pointer, 6.0))
                };
                if let Some(direction) = resize_direction {
                    ctx.set_cursor_icon(resize_cursor(direction));
                }

                #[cfg(target_os = "windows")]
                let response = ui.interact(
                    ui.max_rect(),
                    ui.id().with("window-drag"),
                    Sense::click_and_drag(),
                );
                #[cfg(not(target_os = "windows"))]
                let response =
                    ui.interact(ui.max_rect(), ui.id().with("window-drag"), Sense::click());

                let primary_pressed =
                    ctx.input(|input| input.pointer.button_pressed(egui::PointerButton::Primary));
                if primary_pressed {
                    if let Some(direction) = resize_direction {
                        ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(direction));
                    }
                }

                #[cfg(target_os = "windows")]
                let should_start_drag = resize_direction.is_none()
                    && response.drag_started_by(egui::PointerButton::Primary);
                #[cfg(not(target_os = "windows"))]
                let should_start_drag = resize_direction.is_none()
                    && primary_pressed
                    && ctx.rect_contains_pointer(ui.layer_id(), ui.max_rect());

                if should_start_drag {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                response.context_menu(|ui| self.context_menu(ui, ctx));

                let disk_rows = if self.config.monitor.resource.disk.show {
                    self.disks.len()
                } else {
                    0
                };
                let rows = usize::from(self.config.monitor.resource.cpu.show)
                    + usize::from(self.config.monitor.resource.memory.show)
                    + usize::from(self.config.monitor.resource.swap.show)
                    + disk_rows;
                if rows == 0 {
                    return;
                }
                let gap = 4.0;
                let height = ((ui.available_height() - gap * rows.saturating_sub(1) as f32)
                    / rows as f32)
                    .max(1.0);

                if self.config.monitor.resource.cpu.show {
                    let value = self.current.as_ref().and_then(|s| {
                        (!s.cpu.is_empty()).then(|| {
                            s.cpu.iter().map(|v| (1.0 - v.idle) * 100.0).sum::<f32>()
                                / s.cpu.len() as f32
                        })
                    });

                    let tooltip = self.current.as_ref().and_then(|s| cpu_tooltip(&s.cpu));
                    monitor_row(
                        ui,
                        self.config
                            .monitor
                            .resource
                            .cpu
                            .label
                            .as_deref()
                            .unwrap_or("CPU"),
                        value,
                        tooltip,
                        &self.cpu,
                        height,
                    );
                }
                if self.config.monitor.resource.memory.show {
                    let value = self
                        .current
                        .as_ref()
                        .map(|s| percentage(s.memory.used, s.memory.total));

                    let tooltip = self
                        .current
                        .as_ref()
                        .map(|s| bytes_tooltip(s.memory.used, s.memory.total));

                    if self.config.monitor.resource.cpu.show {
                        ui.add_space(gap);
                    }
                    monitor_row(
                        ui,
                        self.config
                            .monitor
                            .resource
                            .memory
                            .label
                            .as_deref()
                            .unwrap_or("Mem"),
                        value,
                        tooltip,
                        &self.memory,
                        height,
                    );
                }
                if self.config.monitor.resource.swap.show {
                    let value = self
                        .current
                        .as_ref()
                        .map(|s| percentage(s.swap.used, s.swap.total));

                    let tooltip = self
                        .current
                        .as_ref()
                        .map(|s| bytes_tooltip(s.swap.used, s.swap.total));

                    if self.config.monitor.resource.cpu.show
                        || self.config.monitor.resource.memory.show
                    {
                        ui.add_space(gap);
                    }
                    monitor_row(
                        ui,
                        self.config
                            .monitor
                            .resource
                            .swap
                            .label
                            .as_deref()
                            .unwrap_or("Swap"),
                        value,
                        tooltip,
                        &self.swap,
                        height,
                    );
                }
                if self.config.monitor.resource.disk.show {
                    for (index, disk) in self.disks.iter().enumerate() {
                        if self.config.monitor.resource.cpu.show
                            || self.config.monitor.resource.memory.show
                            || self.config.monitor.resource.swap.show
                            || index > 0
                        {
                            ui.add_space(gap);
                        }

                        let current = self.current.as_ref().and_then(|sample| {
                            sample.disks.iter().find(|sample| sample.id == disk.id)
                        });
                        let max_mbps = disk.history.maximum().max(DISK_BASE_SCALE_MBPS);
                        monitor_disk_row(ui, &disk.name, current, &disk.history, height, max_mbps);
                    }
                }
            });

        self.show_settings_window(ctx);
    }
}

impl Drop for MihariApp {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

fn create_tray_icon() -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let image = image::load_from_memory(include_bytes!("../icons/icon.png"))?.into_rgba8();
    let (width, height) = (image.width(), image.height());
    let icon = tray_icon::Icon::from_rgba(image.into_raw(), width, height)?;

    let menu = Menu::new();
    let show = MenuItem::with_id("show", "表示", true, None);
    let quit = MenuItem::with_id("quit", "終了", true, None);
    menu.append_items(&[&show, &quit])?;

    Ok(TrayIconBuilder::new()
        .with_tooltip("mihari")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?)
}

fn show_main_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

fn resize_direction(rect: Rect, pointer: Pos2, margin: f32) -> Option<egui::ResizeDirection> {
    if !rect.contains(pointer) {
        return None;
    }

    let left = pointer.x - rect.left() <= margin;
    let right = rect.right() - pointer.x <= margin;
    let top = pointer.y - rect.top() <= margin;
    let bottom = rect.bottom() - pointer.y <= margin;

    match (left, right, top, bottom) {
        (true, _, true, _) => Some(egui::ResizeDirection::NorthWest),
        (_, true, true, _) => Some(egui::ResizeDirection::NorthEast),
        (true, _, _, true) => Some(egui::ResizeDirection::SouthWest),
        (_, true, _, true) => Some(egui::ResizeDirection::SouthEast),
        (true, _, _, _) => Some(egui::ResizeDirection::West),
        (_, true, _, _) => Some(egui::ResizeDirection::East),
        (_, _, true, _) => Some(egui::ResizeDirection::North),
        (_, _, _, true) => Some(egui::ResizeDirection::South),
        _ => None,
    }
}

fn resize_cursor(direction: egui::ResizeDirection) -> egui::CursorIcon {
    match direction {
        egui::ResizeDirection::North | egui::ResizeDirection::South => {
            egui::CursorIcon::ResizeVertical
        }
        egui::ResizeDirection::East | egui::ResizeDirection::West => {
            egui::CursorIcon::ResizeHorizontal
        }
        egui::ResizeDirection::NorthEast | egui::ResizeDirection::SouthWest => {
            egui::CursorIcon::ResizeNeSw
        }
        egui::ResizeDirection::NorthWest | egui::ResizeDirection::SouthEast => {
            egui::CursorIcon::ResizeNwSe
        }
    }
}

#[cfg(target_os = "linux")]
fn set_x11_skip_taskbar(
    context: &eframe::CreationContext<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
        wrapper::ConnectionExt as _,
    };

    let window = match context.window_handle()?.as_raw() {
        RawWindowHandle::Xlib(handle) => handle.window as u32,
        RawWindowHandle::Xcb(handle) => handle.window.get(),
        _ => return Ok(()),
    };

    let (connection, _) = x11rb::connect(None)?;
    let state = connection
        .intern_atom(false, b"_NET_WM_STATE")?
        .reply()?
        .atom;
    let skip_taskbar = connection
        .intern_atom(false, b"_NET_WM_STATE_SKIP_TASKBAR")?
        .reply()?
        .atom;

    connection.change_property32(
        PropMode::APPEND,
        window,
        state,
        AtomEnum::ATOM,
        &[skip_taskbar],
    )?;
    connection.flush()?;
    Ok(())
}

fn monitor_row(
    ui: &mut egui::Ui,
    label: &str,
    value: Option<f32>,
    tooltip: Option<String>,
    history: &History,
    height: f32,
) {
    let row = ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            panel(ui, Vec2::new(48.0, height), |ui| {
                ui.small(label);
            });
            ui.add_space(4.0);
            panel(ui, Vec2::new(48.0, height), |ui| {
                ui.small(value.map(|v| format!("{v:.0}%")).unwrap_or_default());
            });
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
            draw_chart(ui, rect, history);
        },
    );
    if let Some(text) = tooltip {
        if let Some(pointer) = ui.ctx().pointer_hover_pos() {
            if row.response.rect.contains(pointer) {
                egui::Area::new(ui.id().with(("monitor-tooltip", label)))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pointer + Vec2::new(12.0, 12.0))
                    .interactable(false)
                    .constrain(true)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label(text);
                        });
                    });
            }
        }
    }
}

fn monitor_disk_row(
    ui: &mut egui::Ui,
    label: &str,
    current: Option<&DiskSample>,
    history: &History,
    height: f32,
    max_mbps: f32,
) {
    let read_mbps = current.map_or(0.0, |disk| disk.read_mbps);
    let write_mbps = current.map_or(0.0, |disk| disk.write_mbps);
    let tooltip = current.map(|disk| {
        format!(
            "{}\n読み込み: {:.2} MB/s\n書き込み: {:.2} MB/s\nプロット上限: {:.0} MB/s",
            disk.name, disk.read_mbps, disk.write_mbps, max_mbps
        )
    });
    let row = ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), height),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            panel(ui, Vec2::new(88.0, height), |ui| {
                if height >= 36.0 {
                    ui.add(egui::Label::new(egui::RichText::new(label).small()).truncate());
                }
            });
            ui.add_space(4.0);
            panel(ui, Vec2::new(48.0, height), |ui| {
                if height >= 36.0 {
                    ui.label(
                        egui::RichText::new(format!("R {read_mbps:.1}"))
                            .small()
                            .color(DISK_READ_COLOR),
                    );
                    ui.label(
                        egui::RichText::new(format!("W {write_mbps:.1}"))
                            .small()
                            .color(DISK_WRITE_COLOR),
                    );
                    if height >= 54.0 {
                        ui.small("MB/s");
                    }
                } else {
                    ui.small(format!("{read_mbps:.1}/{write_mbps:.1}"));
                }
            });
            ui.add_space(4.0);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
            draw_disk_chart(ui, rect, history, max_mbps);
        },
    );
    if let Some(text) = tooltip {
        if let Some(pointer) = ui.ctx().pointer_hover_pos() {
            if row.response.rect.contains(pointer) {
                egui::Area::new(ui.id().with(("disk-tooltip", label)))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pointer + Vec2::new(12.0, 12.0))
                    .interactable(false)
                    .constrain(true)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::popup(ui.style()).show(ui, |ui| {
                            ui.label(text);
                        });
                    });
            }
        }
    }
}

fn panel(ui: &mut egui::Ui, size: Vec2, add: impl FnOnce(&mut egui::Ui)) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);
    let margin = (size.x.min(size.y) * 0.12).min(8.0);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink(margin))
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
        add,
    );
    response
}

fn draw_chart(ui: &egui::Ui, rect: Rect, history: &History) {
    draw_chart_scaled(ui, rect, history, 100.0, color_for);
}

fn draw_disk_chart(ui: &egui::Ui, rect: Rect, history: &History, max_mbps: f32) {
    draw_chart_scaled(ui, rect, history, max_mbps, |index, _| {
        if index == 0 {
            DISK_READ_COLOR
        } else {
            DISK_WRITE_COLOR
        }
    });
}

fn draw_chart_scaled(
    ui: &egui::Ui,
    rect: Rect,
    history: &History,
    max_value: f32,
    line_color: impl Fn(usize, usize) -> Color32,
) {
    ui.painter().rect_filled(rect, 0.0, ui.visuals().panel_fill);
    let padding = (rect.width().min(rect.height()) * 0.25).min(4.0);
    let rect = rect.shrink(padding);
    let grid = ui
        .visuals()
        .widgets
        .noninteractive
        .bg_stroke
        .color
        .gamma_multiply(0.55);
    for i in 1..4 {
        let x = egui::lerp(rect.x_range(), i as f32 / 4.0);
        let y = egui::lerp(rect.y_range(), i as f32 / 4.0);
        ui.painter().line_segment(
            [Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())],
            Stroke::new(1.0_f32, grid),
        );
        ui.painter().line_segment(
            [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
            Stroke::new(1.0_f32, grid),
        );
    }
    for (index, values) in history.lines.iter().enumerate() {
        if values.len() < 2 {
            continue;
        }
        let color = line_color(index, history.lines.len());
        let points: Vec<Pos2> = values
            .iter()
            .enumerate()
            .map(|(i, value)| {
                Pos2::new(
                    egui::lerp(rect.x_range(), i as f32 / (values.len() - 1) as f32),
                    egui::lerp(rect.y_range(), 1.0 - value / max_value),
                )
            })
            .collect();
        let mut area = egui::Mesh::default();
        let fill = color.gamma_multiply(0.18);
        for point in &points {
            area.colored_vertex(*point, fill);
            area.colored_vertex(Pos2::new(point.x, rect.bottom()), fill);
        }
        for i in 0..points.len() - 1 {
            let top_left = (i * 2) as u32;
            let bottom_left = top_left + 1;
            let top_right = top_left + 2;
            let bottom_right = top_left + 3;
            area.add_triangle(top_left, bottom_left, top_right);
            area.add_triangle(top_right, bottom_left, bottom_right);
        }
        ui.painter().add(egui::Shape::mesh(area));
        ui.painter()
            .add(egui::Shape::line(points, Stroke::new(1.3_f32, color)));
    }
}

fn color_for(index: usize, total: usize) -> Color32 {
    let hue = index as f32 / total.max(1) as f32 * 360.0;
    let rgb = Srgb::from_color(Oklch::new(0.72, 0.16, hue)).clamp();

    Color32::from_rgb(
        (rgb.red * 255.0).round() as u8,
        (rgb.green * 255.0).round() as u8,
        (rgb.blue * 255.0).round() as u8,
    )
}

fn disk_identity(disk: &sysinfo::Disk) -> String {
    let name = disk.name().to_string_lossy();
    if name.is_empty() {
        disk.mount_point().to_string_lossy().into_owned()
    } else {
        name.into_owned()
    }
}

fn percentage(used: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        used as f32 / total as f32 * 100.0
    }
}
fn cpu_tooltip(values: &[CPUState]) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    let n = values.len() as f32;
    let sum = values.iter().fold(CPUState::default(), |mut s, v| {
        s.system += v.system;
        s.user += v.user;
        s.nice += v.nice;
        s.idle += v.idle;
        s.interrupt += v.interrupt;
        s
    });
    Some(format!(
        "System: {:.2}%\nUser: {:.2}%\nNice: {:.2}%\nIdle: {:.2}%\nInterrupt: {:.2}%",
        sum.system * 100.0 / n,
        sum.user * 100.0 / n,
        sum.nice * 100.0 / n,
        sum.idle * 100.0 / n,
        sum.interrupt * 100.0 / n
    ))
}
fn bytes_tooltip(used: u64, total: u64) -> String {
    format!(
        "Total: {}\nUsed: {}",
        format_bytes(total),
        format_bytes(used)
    )
}
fn format_bytes(value: u64) -> String {
    const U: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut n = value as f64;
    let mut i = 0;
    while n >= 1024.0 && i < U.len() - 1 {
        n /= 1024.0;
        i += 1;
    }
    format!("{n:.1} {}", U[i])
}
fn apply_theme(ctx: &egui::Context, theme: Option<&str>) {
    match theme {
        Some("light") => ctx.set_visuals(egui::Visuals::light()),
        Some("dark") => ctx.set_visuals(egui::Visuals::dark()),
        _ => ctx.set_visuals(if ctx.system_theme() == Some(egui::Theme::Light) {
            egui::Visuals::light()
        } else {
            egui::Visuals::dark()
        }),
    }
}

fn install_japanese_font(ctx: &egui::Context) {
    #[cfg(target_os = "windows")]
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
    ];
    #[cfg(target_os = "macos")]
    const CANDIDATES: &[&str] = &[
        "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
        "/System/Library/Fonts/ヒラギノ丸ゴ ProN W4.ttc",
    ];
    #[cfg(all(unix, not(target_os = "macos")))]
    const CANDIDATES: &[&str] = &[
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
        "/usr/share/fonts/opentype/ipafont-gothic/ipag.ttf",
    ];

    let Some((path, bytes)) = CANDIDATES
        .iter()
        .find_map(|path| fs::read(path).ok().map(|bytes| (*path, bytes)))
    else {
        eprintln!("Japanese font not found; Japanese text may not render correctly");
        return;
    };

    let mut fonts = egui::FontDefinitions::default();
    let name = "system-japanese".to_owned();
    fonts
        .font_data
        .insert(name.clone(), egui::FontData::from_owned(bytes).into());
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().push(name.clone());
    }
    ctx.set_fonts(fonts);
    eprintln!("Loaded Japanese font: {path}");
}
