use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const PIPE_NAME: &str = r"\\.\pipe\aeris-fan";
pub const SERVICE_NAME: &str = "aeris-fan";

pub fn data_dir() -> PathBuf {
    let base = std::env::var("PROGRAMDATA").unwrap_or_else(|_| r"C:\ProgramData".to_string());
    PathBuf::from(base).join("aeris-fan")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn state_path() -> PathBuf {
    data_dir().join("state.json")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FanMode {
    Auto,
    Max,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PowerSource {
    Ac,
    Battery,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub temp_c: u8,
    pub speed_pct: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanCurve {
    pub points: Vec<CurvePoint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub mode: FanMode,
    /// When true and mode == Custom, both fans follow max(cpu_temp, gpu_temp) on cpu_curve.
    #[serde(default)]
    pub linked: bool,
    /// Fixed manual speeds (if set, overrides curves when mode == Custom).
    #[serde(default)]
    pub manual_cpu_pct: Option<u8>,
    #[serde(default)]
    pub manual_gpu_pct: Option<u8>,
    #[serde(default)]
    pub cpu_curve: Option<FanCurve>,
    #[serde(default)]
    pub gpu_curve: Option<FanCurve>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameDetectionConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_watch_dirs")]
    pub watch_dirs: Vec<String>,
    #[serde(default)]
    pub allowlist: Vec<String>,
    #[serde(default = "default_blocklist")]
    pub blocklist: Vec<String>,
    #[serde(default = "default_game_profile")]
    pub default_profile: String,
    /// Map of lowercase exe name (e.g. "huntgame.exe") -> profile name.
    #[serde(default)]
    pub overrides: BTreeMap<String, String>,
    #[serde(default = "default_cooldown_secs")]
    pub cooldown_secs: u32,
    #[serde(default)]
    pub dgpu_fallback_enabled: bool,
    #[serde(default = "default_dgpu_temp")]
    pub dgpu_fallback_temp_c: u8,
    #[serde(default = "default_dgpu_sustain")]
    pub dgpu_fallback_sustain_secs: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

impl Default for ThemeMode {
    fn default() -> Self {
        Self::System
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackdropMode {
    Live,
    Wallpaper,
    Solid,
}

impl Default for BackdropMode {
    fn default() -> Self {
        Self::Live
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiConfig {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default = "default_font")]
    pub font: String,
    #[serde(default = "default_true")]
    pub animations: bool,
    #[serde(default = "default_true")]
    pub glass: bool,
    #[serde(default)]
    pub backdrop: Option<BackdropMode>,
    #[serde(default = "default_scale_pct")]
    pub scale_pct: u16,
    /// Empty string = Auto (follow wallpaper); otherwise "#RRGGBB".
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub window_x: Option<i32>,
    #[serde(default)]
    pub window_y: Option<i32>,
    #[serde(default)]
    pub window_w: Option<u32>,
    #[serde(default)]
    pub window_h: Option<u32>,
}

fn default_font() -> String {
    "Inter".into()
}

fn default_scale_pct() -> u16 {
    100
}

impl UiConfig {
    pub fn effective_backdrop(&self) -> BackdropMode {
        self.backdrop.unwrap_or(if self.glass {
            BackdropMode::Live
        } else {
            BackdropMode::Solid
        })
    }

    pub fn effective_scale_factor(&self) -> f32 {
        (self.scale_pct.clamp(100, 140) as f32) / 100.0
    }
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            font: default_font(),
            animations: true,
            glass: true,
            backdrop: Some(BackdropMode::Live),
            scale_pct: 100,
            accent: String::new(),
            window_x: None,
            window_y: None,
            window_w: None,
            window_h: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_ac_profile")]
    pub ac_profile: String,
    #[serde(default = "default_battery_profile")]
    pub battery_profile: String,
    #[serde(default = "default_true")]
    pub auto_clear_manual_on_game_exit: bool,
    #[serde(default = "default_hysteresis")]
    pub hysteresis_c: u8,
    #[serde(default = "default_ramp_step")]
    pub max_ramp_step_pct: u8,
    #[serde(default = "default_poll_ms")]
    pub poll_interval_ms: u64,
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub game_detection: GameDetectionConfig,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
}

fn default_true() -> bool { true }
fn default_ac_profile() -> String { "auto".into() }
fn default_battery_profile() -> String { "quiet".into() }
fn default_game_profile() -> String { "gaming".into() }
fn default_cooldown_secs() -> u32 { 45 }
fn default_dgpu_temp() -> u8 { 62 }
fn default_dgpu_sustain() -> u32 { 15 }
fn default_hysteresis() -> u8 { 2 }
fn default_ramp_step() -> u8 { 6 }
fn default_poll_ms() -> u64 { 1000 }
fn default_watch_dirs() -> Vec<String> {
    vec![
        r"C:\Program Files (x86)\Steam\steamapps\common".into(),
        r"C:\Games".into(),
    ]
}
fn default_blocklist() -> Vec<String> {
    vec![
        "steam.exe".into(),
        "steamwebhelper.exe".into(),
        "gameoverlayui.exe".into(),
        "crashhandler.exe".into(),
        "crashhandler64.exe".into(),
        "unitycrashhandler64.exe".into(),
        "easyanticheat_eos.exe".into(),
    ]
}

impl Default for GameDetectionConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            watch_dirs: default_watch_dirs(),
            allowlist: vec!["javaw.exe".into()],
            blocklist: default_blocklist(),
            default_profile: default_game_profile(),
            overrides: BTreeMap::new(),
            cooldown_secs: default_cooldown_secs(),
            dgpu_fallback_enabled: false,
            dgpu_fallback_temp_c: default_dgpu_temp(),
            dgpu_fallback_sustain_secs: default_dgpu_sustain(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensorSnapshot {
    pub cpu_temp_c: u16,
    pub gpu_temp_c: u16,
    pub sys_temp_c: u16,
    pub cpu_rpm: u16,
    pub gpu_rpm: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceState {
    pub active_profile: String,
    pub mode: FanMode,
    pub target_cpu_pct: u8,
    pub target_gpu_pct: u8,
    pub sensors: SensorSnapshot,
    pub power_source: PowerSource,
    pub active_game: Option<String>,
    pub cooldown_remaining_secs: u32,
    pub manual_override: bool,
    pub test_preview_remaining_secs: u32,
    pub auto_clear_manual_on_game_exit: bool,
    pub updated_epoch_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetState,
    GetConfig,
    SetProfile {
        name: String,
        #[serde(default)]
        manual: bool,
    },
    SetManualSpeed {
        cpu_pct: u8,
        gpu_pct: u8,
    },
    ClearManualOverride,
    TestCurve {
        cpu_curve: FanCurve,
        gpu_curve: FanCurve,
        linked: bool,
        duration_secs: u32,
    },
    StopTestCurve,
    SaveConfig {
        config: Config,
    },
    SetAutoClearManual {
        enabled: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<ServiceState>,
        #[serde(skip_serializing_if = "Option::is_none")]
        config: Option<Config>,
    },
    Error {
        message: String,
    },
}

/// Vendor-agnostic fan backend trait (designed for reuse in fursonek/smooth).
pub trait FanBackend: Send {
    fn name(&self) -> &'static str;
    fn read_sensors(&mut self) -> Result<SensorSnapshot, String>;
    fn set_mode(&mut self, mode: FanMode) -> Result<(), String>;
    fn set_fan_speeds(&mut self, cpu_pct: u8, gpu_pct: u8) -> Result<(), String>;
    fn restore_failsafe(&mut self) -> Result<(), String> {
        self.set_mode(FanMode::Auto)
    }
}
