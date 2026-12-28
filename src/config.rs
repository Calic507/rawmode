use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::gpu::{FanCurvePreset, GpuTuningPreset};
use crate::profiles::{CustomGameProfile, ProfileId};

pub const CONFIG_SCHEMA_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub schema_version: u32,
    pub active_profile: ProfileId,
    pub auto_detect_games: bool,
    pub auto_switch_debounce_secs: u64,
    pub game_watchlist: Vec<String>,
    pub gaming_pause_apps: Vec<String>,
    pub gaming_stop_apps: Vec<String>,
    pub custom_games: Vec<CustomGameProfile>,

    // Dota 2 options
    pub dota2_fps_max: u32,
    pub dota2_use_vulkan: bool,
    pub dota2_launch_on_activate: bool,
    pub dota2_gpu_preset: String,

    // CS2 options
    pub cs2_fps_max: u32,
    pub cs2_launch_on_activate: bool,
    pub cs2_gpu_preset: String,

    // AAA options
    pub aaa_gpu_preset: String,

    // Custom GPU & Fan presets
    pub custom_gpu_presets: Vec<GpuTuningPreset>,
    pub custom_fan_curves: Vec<FanCurvePreset>,

    // Platform options
    pub pause_docker_in_gaming: bool,
    pub linux_fan_speed_gaming: u8,
    pub linux_disable_animations_in_gaming: bool,
    pub windows_timer_1ms: bool,
    pub relaunch_stopped_apps_on_exit: bool,

    // Tray & startup
    pub minimize_to_tray: bool,
    pub start_minimized: bool,
    pub run_on_windows_startup: bool,
    pub auto_apply_mode_on_startup: bool,

    // Crash-safe GPU boot auto-apply
    pub auto_apply_gpu_on_boot: bool,
    pub boot_gpu_preset: String,
    pub last_gpu_apply_utc: Option<DateTime<Utc>>,
    pub crash_watchdog_tripped: bool,
    pub crash_watchdog_detail: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            active_profile: ProfileId::AaaMax,
            auto_detect_games: false,
            auto_switch_debounce_secs: 5,
            game_watchlist: vec![
                "dota2".into(),
                "cs2".into(),
                "valorant-win64-shipping".into(),
                "cyberpunk2077".into(),
                "gta5".into(),
                "eldenring".into(),
                "r5apex".into(),
                "fortniteclient-win64-shipping".into(),
                "rocketleague".into(),
                "minecraft".into(),
                "javaw".into(),
            ],
            gaming_pause_apps: vec![
                "onedrive".into(),
                "searchindexer".into(),
                "zapzap".into(),
                "streamlit".into(),
            ],
            gaming_stop_apps: vec![
                "wallpaper64".into(),
                "wallpaper32".into(),
                "spotify".into(),
                "googledrivefs".into(),
                "onedrive".into(),
                "amdrsserv".into(),
                "amdnoisesuppression".into(),
                "msedgewebview2".into(),
            ],
            custom_games: Vec::new(),

            dota2_fps_max: 0, // 0 = auto (refresh_rate - 4)
            dota2_use_vulkan: true,
            dota2_launch_on_activate: false,
            dota2_gpu_preset: "Peak Daily OC/UV".into(),

            cs2_fps_max: 0, // 0 = auto (refresh_rate - 4)
            cs2_launch_on_activate: false,
            cs2_gpu_preset: "Peak Daily OC/UV".into(),

            aaa_gpu_preset: "Peak Daily OC/UV".into(),

            custom_gpu_presets: Vec::new(),
            custom_fan_curves: Vec::new(),

            pause_docker_in_gaming: false,
            linux_fan_speed_gaming: 100,
            linux_disable_animations_in_gaming: true,
            windows_timer_1ms: true,
            relaunch_stopped_apps_on_exit: true,

            minimize_to_tray: true,
            start_minimized: false,
            run_on_windows_startup: true,
            auto_apply_mode_on_startup: true,

            auto_apply_gpu_on_boot: false,
            boot_gpu_preset: "Peak Daily OC/UV".into(),
            last_gpu_apply_utc: None,
            crash_watchdog_tripped: false,
            crash_watchdog_detail: None,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("rawmode").join("config.toml")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut parsed) = toml::from_str::<Self>(&raw) {
                parsed.schema_version = CONFIG_SCHEMA_VERSION;
                return parsed;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating config dir: {e}"))?;
        }
        let content = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing config: {e}"))?;
        fs::write(&path, content).map_err(|e| format!("Failed writing config: {e}"))
    }
}
