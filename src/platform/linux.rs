use std::path::PathBuf;
use std::process::Command;

use crate::cleaner::DriveInfo;
use crate::config::AppConfig;
use crate::platform::{
    AdminTweakManifest, BiosHardwareInfo, CpuTweaksState, CrashEvent, FanStatus,
    PlatformCapabilities, ProcessPriority, StartupEntry, SystemBackend, WindowsTweaksState,
};
use crate::profiles::ProfileId;
use crate::snapshots::SnapshotPayload;

pub struct LinuxBackend {
    paused_containers: Vec<String>,
}

impl LinuxBackend {
    pub fn new() -> Self {
        Self {
            paused_containers: Vec::new(),
        }
    }

    fn run_cmd(program: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(program)
            .args(args)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let msg = if err.is_empty() {
                format!("exit {}", out.status)
            } else {
                err
            };
            Err(format!("{program} failed: {msg}"))
        }
    }

    fn set_power_profile(mode: &str) -> Result<String, String> {
        Self::run_cmd("powerprofilesctl", &["set", mode])?;
        Ok(format!("Power profile -> {mode}"))
    }

    fn set_gnome_animations(enabled: bool) -> Result<String, String> {
        let val = if enabled { "true" } else { "false" };
        Self::run_cmd(
            "gsettings",
            &["set", "org.gnome.desktop.interface", "enable-animations", val],
        )?;
        Ok(format!(
            "GNOME animations -> {}",
            if enabled { "on" } else { "off (0ms)" }
        ))
    }

    fn pause_docker_containers(&mut self) -> Result<String, String> {
        let ids_raw = Self::run_cmd("docker", &["ps", "-q"])?;
        let ids: Vec<String> = ids_raw
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        if ids.is_empty() {
            return Ok("Docker: no running containers to pause".into());
        }
        let mut paused = Vec::new();
        for id in &ids {
            if Self::run_cmd("docker", &["pause", id]).is_ok() {
                paused.push(id.clone());
            }
        }
        let count = paused.len();
        self.paused_containers.extend(paused);
        Ok(format!("Docker: paused {count} container(s)"))
    }

    fn unpause_docker_containers(&mut self) -> Option<String> {
        if self.paused_containers.is_empty() {
            return None;
        }
        let mut resumed = 0usize;
        for id in self.paused_containers.drain(..) {
            if Self::run_cmd("docker", &["unpause", &id]).is_ok() {
                resumed += 1;
            }
        }
        Some(format!("Docker: resumed {resumed} paused container(s)"))
    }
}

impl SystemBackend for LinuxBackend {
    fn os_label(&self) -> &'static str {
        "Linux (Native)"
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            supports_adlx: false,
            supports_windows_tweaks: false,
            supports_nbfc_fan: self.read_fan_status().supported,
            supports_gnome_animations: true,
            is_admin: false,
        }
    }

    fn apply_profile(&mut self, profile: &ProfileId, cfg: &AppConfig) -> Vec<String> {
        let mut logs = Vec::new();

        if profile.is_gaming() {
            match Self::set_power_profile("performance") {
                Ok(m) | Err(m) => logs.push(m),
            }
            match self.set_fan_manual(cfg.linux_fan_speed_gaming) {
                Ok(m) | Err(m) => logs.push(m),
            }
            if cfg.linux_disable_animations_in_gaming {
                if let Ok(m) = Self::set_gnome_animations(false) {
                    logs.push(m);
                }
            }
            if cfg.pause_docker_in_gaming {
                match self.pause_docker_containers() {
                    Ok(m) | Err(m) => logs.push(m),
                }
            }
        } else {
            let mode = match profile {
                ProfileId::DevWork => "balanced",
                ProfileId::QuietChill => "power-saver",
                _ => "balanced",
            };
            match Self::set_power_profile(mode) {
                Ok(m) | Err(m) => logs.push(m),
            }
            if let Some(m) = self.unpause_docker_containers() {
                logs.push(m);
            }
            match self.set_fan_auto() {
                Ok(m) | Err(m) => logs.push(m),
            }
        }

        logs
    }

    fn set_process_priority(&self, pid: u32, priority: ProcessPriority) -> Result<String, String> {
        let pid_s = pid.to_string();
        let (nice_val, io_class) = match priority {
            ProcessPriority::High => ("-5", "1"),
            ProcessPriority::Normal => ("0", "2"),
            ProcessPriority::BelowNormal => ("10", "3"),
        };

        let renice_res = Self::run_cmd("renice", &["-n", nice_val, "-p", &pid_s]);
        let _ = Self::run_cmd("ionice", &["-c", io_class, "-p", &pid_s]);

        match renice_res {
            Ok(_) => Ok(format!("PID {pid} priority -> {priority:?} (nice {nice_val})")),
            Err(_) if priority == ProcessPriority::High => {
                let _ = Self::run_cmd("ionice", &["-c", "2", "-n", "0", "-p", &pid_s]);
                Ok(format!(
                    "PID {pid} IO priority -> highest (run with sudo/CAP_SYS_NICE for negative CPU nice)"
                ))
            }
            Err(e) => Err(e),
        }
    }

    fn kill_process(&self, pid: u32) -> Result<String, String> {
        Self::run_cmd("kill", &["-TERM", &pid.to_string()])?;
        Ok(format!("Sent SIGTERM to PID {pid}"))
    }

    fn relaunch_exe(&self, path: &PathBuf) -> Result<String, String> {
        Command::new(path)
            .spawn()
            .map_err(|e| format!("Failed launching {}: {e}", path.display()))?;
        Ok(format!("Relaunched {}", path.display()))
    }

    fn set_fan_manual(&self, pct: u8) -> Result<String, String> {
        let clamped = pct.clamp(50, 100);
        Self::run_cmd("nbfc", &["set", "-s", &clamped.to_string()])?;
        Ok(format!("Fan speed -> {clamped}% (manual via nbfc)"))
    }

    fn set_fan_auto(&self) -> Result<String, String> {
        Self::run_cmd("nbfc", &["set", "-a"])?;
        Ok("Fan speed -> Auto thermal curve (nbfc)".into())
    }

    fn read_fan_status(&self) -> FanStatus {
        let Ok(out) = Self::run_cmd("nbfc", &["status", "-a"]) else {
            return FanStatus::default();
        };
        let mut status = FanStatus {
            supported: true,
            is_auto: false,
            speed_pct: None,
        };
        for line in out.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("Auto Control Enabled") {
                if let Some(val) = rest.split(':').nth(1) {
                    status.is_auto = val.trim().eq_ignore_ascii_case("true");
                }
            } else if let Some(rest) = trimmed.strip_prefix("Current Fan Speed") {
                if let Some(val) = rest.split(':').nth(1) {
                    status.speed_pct = val.trim().parse::<f32>().ok();
                }
            }
        }
        status
    }

    fn read_power_mode(&self) -> String {
        Self::run_cmd("powerprofilesctl", &["get"]).unwrap_or_else(|_| "unknown".into())
    }

    fn read_cpu_tweaks(&self) -> CpuTweaksState {
        CpuTweaksState {
            active_scheme_name: self.read_power_mode(),
            ..Default::default()
        }
    }

    fn set_power_scheme(&self, guid: &str) -> Result<String, String> {
        Self::set_power_profile(guid)
    }

    fn set_cpu_tweak(&self, _tweak: &str, _enable: bool) -> Result<String, String> {
        Err("Hidden Windows scheduler GUID tweaks are Windows-only.".into())
    }

    fn apply_all_cpu_tweaks(&self) -> Vec<String> {
        vec!["Hidden Windows scheduler GUID tweaks are Windows-only.".into()]
    }

    fn read_windows_tweaks(&self) -> WindowsTweaksState {
        WindowsTweaksState::default()
    }

    fn set_windows_user_tweak(
        &self,
        _tweak: &str,
        _enable: bool,
    ) -> Result<(String, Option<SnapshotPayload>), String> {
        Err("Windows gaming registry tweaks are Windows-only.".into())
    }

    fn set_game_gpu_preference(&self, _exe_path: &str) -> Result<Option<SnapshotPayload>, String> {
        Ok(None)
    }

    fn launch_elevated_admin_tweaks(&self, _manifest: &AdminTweakManifest) -> Result<String, String> {
        Err("Windows admin tweaks are Windows-only.".into())
    }

    fn read_startup_entries(&self, _disabled_backup: &[(String, String)]) -> Vec<StartupEntry> {
        Vec::new()
    }

    fn toggle_startup_entry(
        &self,
        _name: &str,
        _enable: bool,
        _command: Option<&str>,
    ) -> Result<Option<SnapshotPayload>, String> {
        Err("Windows Startup Manager is Windows-only.".into())
    }

    fn query_crash_events(&self) -> Vec<CrashEvent> {
        Vec::new()
    }

    fn query_bios_and_drives(&self) -> (BiosHardwareInfo, Vec<DriveInfo>) {
        (BiosHardwareInfo::default(), Vec::new())
    }

    fn register_boot_task(&self, _enable: bool) -> Result<String, String> {
        Err("Windows Task Scheduler boot auto-apply is Windows-only.".into())
    }

    fn set_run_on_startup(&self, _enable: bool) -> Result<String, String> {
        Err("Windows Registry startup is Windows-only (use ~/.config/autostart on Linux).".into())
    }

    fn is_run_on_startup_enabled(&self) -> bool {
        false
    }

    fn restore_snapshot_payload(&self, _payload: &SnapshotPayload, title: &str) -> Result<String, String> {
        Err(format!("Snapshot restore for '{title}' is Windows-only."))
    }

    fn cleanup_on_exit(&mut self) {
        let _ = self.unpause_docker_containers();
    }
}
