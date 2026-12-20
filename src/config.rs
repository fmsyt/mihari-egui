use std::{env, fs, io, path::PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub window: WindowConfig,
    pub monitor: MonitorConfig,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowConfig {
    pub always_on_top: bool,
    pub decoration: bool,
    pub theme: Option<String>,
    /// Linux のウィンドウバックエンド。Windows / macOS では無視される。
    pub backend: Backend,
}

/// Linux で使う表示サーババックエンド。`config.json` では "auto" / "x11" / "wayland"。
#[derive(Debug, Serialize, Deserialize, Clone, Copy, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    /// 既定。X11 を選ぶ（Wayland セッションでは XWayland 経由）。
    /// `WINIT_UNIX_BACKEND=wayland` が設定されているときだけ Wayland ネイティブになる。
    #[default]
    Auto,
    /// X11 固定。Wayland セッションでも XWayland 経由になり、タスクバー非表示のヒントが効く。
    X11,
    /// Wayland ネイティブ。ドラッグ・リサイズは通るが、タスクバー非表示のヒントは効かない。
    Wayland,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct MonitorConfig {
    /// Update interval in milliseconds
    pub update_interval: u64,
    pub resource: MonitorResourceConfig,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct MonitorResourceConfig {
    pub cpu: CpuConfig,
    pub memory: MemoryConfig,
    pub swap: SwapConfig,
    pub disk: DiskConfig,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct CpuConfig {
    pub show: bool,
    pub label: Option<String>,
    pub show_aggregated: bool,
    pub exclude_idle: bool,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct MemoryConfig {
    pub show: bool,
    pub label: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct SwapConfig {
    pub show: bool,
    pub label: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub struct DiskConfig {
    pub show: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            window: WindowConfig::default(),
            monitor: MonitorConfig::default(),
        }
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            always_on_top: true,
            decoration: false,
            theme: None,
            backend: Backend::default(),
        }
    }
}

impl Default for MonitorConfig {
    fn default() -> Self {
        Self {
            update_interval: 1000,
            resource: MonitorResourceConfig::default(),
        }
    }
}

impl Default for MonitorResourceConfig {
    fn default() -> Self {
        Self {
            cpu: CpuConfig::default(),
            memory: MemoryConfig::default(),
            swap: SwapConfig::default(),
            disk: DiskConfig::default(),
        }
    }
}

impl Default for CpuConfig {
    fn default() -> Self {
        Self {
            show: true,
            show_aggregated: false,
            label: Some("CPU".to_string()),
            exclude_idle: false,
        }
    }
}

impl Default for MemoryConfig {
    fn default() -> Self {
        Self {
            show: true,
            label: Some("Mem".to_string()),
        }
    }
}

impl Default for SwapConfig {
    fn default() -> Self {
        Self {
            show: true,
            label: Some("Swap".to_string()),
        }
    }
}

impl Default for DiskConfig {
    fn default() -> Self {
        Self { show: true }
    }
}

pub trait Storage<T> {
    fn load(path: PathBuf) -> T;
    fn save(&self, path: PathBuf) -> io::Result<()>;
}

impl Storage<Config> for Config {
    fn load(path: PathBuf) -> Config {
        let try_load = fs::read_to_string(path);
        if let Err(_) = try_load {
            return Config::default();
        }

        let config_text = try_load.unwrap();
        let try_json: Result<Self, serde_json::Error> = serde_json::from_str(&config_text);

        if let Err(_) = try_json {
            eprintln!("Failed to parse config.json: {:#?}", try_json);
            return Config::default();
        }

        try_json.unwrap()
    }

    fn save(&self, path: PathBuf) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        fs::write(path, json)
    }
}

impl Config {
    pub fn path() -> PathBuf {
        #[cfg(target_os = "windows")]
        let base = env::var_os("APPDATA").map(PathBuf::from);
        #[cfg(target_os = "macos")]
        let base =
            env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"));
        #[cfg(all(unix, not(target_os = "macos")))]
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));

        // Tauri 版が BaseDirectory::Config/config.json を使っていたため、
        // 移行後も同じファイルを読み書きして既存設定を引き継ぐ。
        base.unwrap_or_else(|| PathBuf::from("."))
            .join("config.json")
    }
}
