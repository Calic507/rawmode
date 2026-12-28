use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::cleaner::DriveInfo;
use crate::config::AppConfig;
use crate::profiles::ProfileId;
use crate::snapshots::SnapshotPayload;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
pub mod windows;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessPriority {
    High,
    Normal,
    BelowNormal,
}

#[derive(Debug, Clone, Default)]
pub struct FanStatus {
    pub supported: bool,
    pub is_auto: bool,
    pub speed_pct: Option<f32>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct PlatformCapabilities {
    pub supports_adlx: bool,
    pub supports_windows_tweaks: bool,
    pub supports_nbfc_fan: bool,
    pub supports_gnome_animations: bool,
    pub is_admin: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PowerSchemeInfo {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CpuTweaksState {
    pub active_scheme_guid: String,
    pub active_scheme_name: String,
    pub available_schemes: Vec<PowerSchemeInfo>,
    pub core_parking_disabled: bool,
    pub aggressive_boost: bool,
    pub fast_cppc2: bool,
    pub pcie_aspm_off: bool,
    pub usb_suspend_off: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WindowsTweaksState {
    pub gamedvr_off: bool,
    pub game_mode_on: bool,
    pub mpo_disabled: bool,
    pub win32_priority_sep: u32,
    pub power_throttling_off: bool,
    pub hibernation_enabled: bool,
    pub hiberfil_gb: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartupEntry {
    pub name: String,
    pub command: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareAdvisory {
    pub severity: String, // "info" | "warn" | "ok"
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BiosHardwareInfo {
    pub motherboard: String,
    pub bios_version: String,
    pub cpu_name: String,
    pub cores: u32,
    pub threads: u32,
    pub ram_speed_mhz: Option<u32>,
    pub ram_voltage_mv: Option<u32>,
    pub ram_total_gb: f32,
    pub has_large_bar: Option<bool>,
    pub advisories: Vec<HardwareAdvisory>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrashEvent {
    pub provider: String,
    pub event_id: u32,
    pub timestamp_utc: DateTime<Utc>,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CrashWatchdogReport {
    pub tripped: bool,
    pub detail: Option<String>,
    pub events: Vec<CrashEvent>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AdminTweakManifest {
    pub disable_mpo: Option<bool>,
    pub priority_separation: Option<u32>,
    pub disable_power_throttling: Option<bool>,
    pub disable_hibernation: Option<bool>,
}

pub const PROTECTED_PROCESSES: &[&str] = &[
    "csrss",
    "dwm",
    "explorer",
    "lsass",
    "msmpeng",
    "services",
    "smss",
    "wininit",
    "winlogon",
    "system",
    "registry",
    "memory compression",
    "svchost",
    "ntoskrnl",
    "rawmode",
    "sihost",
    "fontdrvhost",
    "audiodg",
    "spoolsv",
];

pub fn is_protected_process(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    let base = lower.trim_end_matches(".exe");
    PROTECTED_PROCESSES.iter().any(|p| *p == base)
}

pub fn evaluate_crash_watchdog(
    events: &[CrashEvent],
    last_apply_utc: Option<DateTime<Utc>>,
) -> CrashWatchdogReport {
    let mut tripped = false;
    let mut detail = None;
    if let Some(applied_at) = last_apply_utc {
        for ev in events {
            if ev.timestamp_utc > applied_at {
                tripped = true;
                detail = Some(format!(
                    "{} Event {} detected at {} after last GPU apply ({}). Auto-apply paused at Stock for safety.",
                    ev.provider,
                    ev.event_id,
                    ev.timestamp_utc.format("%Y-%m-%d %H:%M UTC"),
                    applied_at.format("%Y-%m-%d %H:%M UTC")
                ));
                break;
            }
        }
    }
    CrashWatchdogReport {
        tripped,
        detail,
        events: events.to_vec(),
    }
}

pub trait SystemBackend: Send {
    fn os_label(&self) -> &'static str;
    fn capabilities(&self) -> PlatformCapabilities;
    fn apply_profile(&mut self, profile: &ProfileId, cfg: &AppConfig) -> Vec<String>;
    fn set_process_priority(&self, pid: u32, priority: ProcessPriority) -> Result<String, String>;
    fn kill_process(&self, pid: u32) -> Result<String, String>;
    fn relaunch_exe(&self, path: &PathBuf) -> Result<String, String>;
    fn set_fan_manual(&self, pct: u8) -> Result<String, String>;
    fn set_fan_auto(&self) -> Result<String, String>;
    fn read_fan_status(&self) -> FanStatus;
    fn read_power_mode(&self) -> String;
    fn read_cpu_tweaks(&self) -> CpuTweaksState;
    fn set_power_scheme(&self, guid: &str) -> Result<String, String>;
    fn set_cpu_tweak(&self, tweak: &str, enable: bool) -> Result<String, String>;
    fn apply_all_cpu_tweaks(&self) -> Vec<String>;
    fn read_windows_tweaks(&self) -> WindowsTweaksState;
    fn set_windows_user_tweak(&self, tweak: &str, enable: bool) -> Result<(String, Option<SnapshotPayload>), String>;
    fn set_game_gpu_preference(&self, exe_path: &str) -> Result<Option<SnapshotPayload>, String>;
    fn launch_elevated_admin_tweaks(&self, manifest: &AdminTweakManifest) -> Result<String, String>;
    fn read_startup_entries(&self, disabled_backup: &[(String, String)]) -> Vec<StartupEntry>;
    fn toggle_startup_entry(&self, name: &str, enable: bool, command: Option<&str>) -> Result<Option<SnapshotPayload>, String>;
    fn query_crash_events(&self) -> Vec<CrashEvent>;
    fn query_bios_and_drives(&self) -> (BiosHardwareInfo, Vec<DriveInfo>);
    fn register_boot_task(&self, enable: bool) -> Result<String, String>;
    fn set_run_on_startup(&self, enable: bool) -> Result<String, String>;
    fn is_run_on_startup_enabled(&self) -> bool;
    fn restore_snapshot_payload(&self, payload: &SnapshotPayload, title: &str) -> Result<String, String>;
    fn cleanup_on_exit(&mut self);
}

pub fn create_backend() -> Box<dyn SystemBackend> {
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxBackend::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsBackend::new())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        compile_error!("RawMode supports Linux and Windows.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn watchdog_trips_only_for_crash_after_last_gpu_apply() {
        let now = Utc::now();
        let older_crash = CrashEvent {
            provider: "Microsoft-Windows-Kernel-Power".into(),
            event_id: 41,
            timestamp_utc: now - Duration::minutes(30),
            summary: "Old unexpected shutdown".into(),
        };
        let apply_time = now - Duration::minutes(10);

        let ok_report = evaluate_crash_watchdog(&[older_crash.clone()], Some(apply_time));
        assert!(!ok_report.tripped);

        let newer_crash = CrashEvent {
            provider: "Microsoft-Windows-Kernel-Power".into(),
            event_id: 41,
            timestamp_utc: now - Duration::minutes(2),
            summary: "Recent unexpected shutdown".into(),
        };
        let tripped_report =
            evaluate_crash_watchdog(&[newer_crash, older_crash], Some(apply_time));
        assert!(tripped_report.tripped);
        assert!(tripped_report.detail.unwrap().contains("Event 41"));
    }

    #[test]
    fn protected_process_blocklist_works() {
        assert!(is_protected_process("csrss.exe"));
        assert!(is_protected_process("DWM.EXE"));
        assert!(is_protected_process("explorer.exe"));
        assert!(is_protected_process("rawmode.exe"));
        assert!(!is_protected_process("spotify.exe"));
        assert!(!is_protected_process("wallpaper64.exe"));
    }
}
