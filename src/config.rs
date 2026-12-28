use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::profiles::ProfileId;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_profile: ProfileId,
    pub auto_detect_games: bool,
    pub game_watchlist: Vec<String>,
    pub gaming_pause_apps: Vec<String>,
    pub pause_docker_in_gaming: bool,
    pub linux_fan_speed_gaming: u8,
    pub linux_disable_animations_in_gaming: bool,
    pub windows_timer_1ms: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_profile: ProfileId::DevWork,
            auto_detect_games: true,
            game_watchlist: vec![
                "cs2".into(),
                "valorant-win64-shipping".into(),
                "cyberpunk2077".into(),
                "gta5".into(),
                "eldenring".into(),
                "r5apex".into(),
                "fortniteclient-win64-shipping".into(),
                "rocketleague".into(),
                "dota2".into(),
                "minecraft".into(),
                "javaw".into(),
            ],
            gaming_pause_apps: vec![
                "onedrive".into(),
                "wallpaper64".into(),
                "wallpaper32".into(),
                "searchindexer".into(),
                "zapzap".into(),
                "streamlit".into(),
            ],
            pause_docker_in_gaming: false,
            linux_fan_speed_gaming: 100,
            linux_disable_animations_in_gaming: true,
            windows_timer_1ms: true,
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
            if let Ok(parsed) = toml::from_str::<Self>(&raw) {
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
            fs::create_dir_all(parent).map_err(|e| format!("Failed creating config dir: {e}"))?;
        }
        let content = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing config: {e}"))?;
        fs::write(&path, content).map_err(|e| format!("Failed writing config: {e}"))
    }
}
