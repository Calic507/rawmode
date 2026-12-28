use std::os::windows::process::CommandExt;
use std::process::Command;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::Threading::{
    OpenProcess, SetPriorityClass, TerminateProcess, BELOW_NORMAL_PRIORITY_CLASS,
    HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
};

use crate::config::AppConfig;
use crate::platform::{FanStatus, ProcessPriority, SystemBackend};
use crate::profiles::ProfileId;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Built-in Windows Power Plan GUIDs
const GUID_ULTIMATE_PERF: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
const GUID_HIGH_PERF: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const GUID_BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const GUID_POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";

pub struct WindowsBackend {
    timer_1ms_active: bool,
    paused_containers: Vec<String>,
}

impl WindowsBackend {
    pub fn new() -> Self {
        Self {
            timer_1ms_active: false,
            paused_containers: Vec::new(),
        }
    }

    fn run_hidden(program: &str, args: &[&str]) -> Result<String, String> {
        let out = Command::new(program)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("{program}: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            Err(format!(
                "{program} failed: {}",
                if err.is_empty() {
                    format!("exit {}", out.status)
                } else {
                    err
                }
            ))
        }
    }

    fn enable_high_res_timer(&mut self) -> String {
        if !self.timer_1ms_active {
            unsafe {
                timeBeginPeriod(1);
            }
            self.timer_1ms_active = true;
            "Windows timer resolution -> 1ms (low input lag)".into()
        } else {
            "Windows timer resolution -> already 1ms".into()
        }
    }

    fn disable_high_res_timer(&mut self) -> Option<String> {
        if self.timer_1ms_active {
            unsafe {
                timeEndPeriod(1);
            }
            self.timer_1ms_active = false;
            Some("Windows timer resolution -> restored to default".into())
        } else {
            None
        }
    }

    fn activate_ultimate_or_high_perf() -> Result<String, String> {
        if Self::run_hidden("powercfg", &["/setactive", GUID_ULTIMATE_PERF]).is_ok() {
            return Ok("Power Plan -> Ultimate Performance".into());
        }
        // Try duplicating the hidden Ultimate Performance template first
        if let Ok(out) = Self::run_hidden("powercfg", &["-duplicatescheme", GUID_ULTIMATE_PERF]) {
            if let Some(new_guid) = out.split_whitespace().find(|w| w.len() == 36 && w.contains('-')) {
                if Self::run_hidden("powercfg", &["/setactive", new_guid]).is_ok() {
                    return Ok("Power Plan -> Ultimate Performance (unlocked)".into());
                }
            }
        }
        Self::run_hidden("powercfg", &["/setactive", GUID_HIGH_PERF])?;
        Ok("Power Plan -> High Performance".into())
    }

    fn pause_docker_containers(&mut self) -> Result<String, String> {
        let ids_raw = Self::run_hidden("docker", &["ps", "-q"])?;
        let ids: Vec<String> = ids_raw
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        if ids.is_empty() {
            return Ok("Docker: no running containers".into());
        }
        let mut paused = Vec::new();
        for id in &ids {
            if Self::run_hidden("docker", &["pause", id]).is_ok() {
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
            if Self::run_hidden("docker", &["unpause", &id]).is_ok() {
                resumed += 1;
            }
        }
        Some(format!("Docker: resumed {resumed} paused container(s)"))
    }
}

impl SystemBackend for WindowsBackend {
    fn os_label(&self) -> &'static str {
        "Windows (Native Win32)"
    }

    fn apply_profile(&mut self, profile: ProfileId, cfg: &AppConfig) -> Vec<String> {
        let mut logs = Vec::new();
        match profile {
            ProfileId::RawGaming => {
                match Self::activate_ultimate_or_high_perf() {
                    Ok(m) | Err(m) => logs.push(m),
                }
                if cfg.windows_timer_1ms {
                    logs.push(self.enable_high_res_timer());
                }
                if cfg.pause_docker_in_gaming {
                    match self.pause_docker_containers() {
                        Ok(m) | Err(m) => logs.push(m),
                    }
                }
            }
            ProfileId::DevWork => {
                match Self::run_hidden("powercfg", &["/setactive", GUID_BALANCED]) {
                    Ok(_) => logs.push("Power Plan -> Balanced".into()),
                    Err(e) => logs.push(e),
                }
                if let Some(m) = self.disable_high_res_timer() {
                    logs.push(m);
                }
                if let Some(m) = self.unpause_docker_containers() {
                    logs.push(m);
                }
            }
            ProfileId::QuietChill => {
                match Self::run_hidden("powercfg", &["/setactive", GUID_POWER_SAVER]) {
                    Ok(_) => logs.push("Power Plan -> Power Saver".into()),
                    Err(e) => logs.push(e),
                }
                if let Some(m) = self.disable_high_res_timer() {
                    logs.push(m);
                }
                if let Some(m) = self.unpause_docker_containers() {
                    logs.push(m);
                }
            }
        }
        logs
    }

    fn set_process_priority(&self, pid: u32, priority: ProcessPriority) -> Result<String, String> {
        let class = match priority {
            ProcessPriority::High => HIGH_PRIORITY_CLASS,
            ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
            ProcessPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        };
        unsafe {
            let handle = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
            if handle.is_null() {
                return Err(format!("PID {pid}: access denied (try Run as Administrator)"));
            }
            let ok = SetPriorityClass(handle, class);
            CloseHandle(handle);
            if ok != 0 {
                Ok(format!("PID {pid} Win32 priority -> {priority:?}"))
            } else {
                Err(format!("PID {pid}: SetPriorityClass failed"))
            }
        }
    }

    fn kill_process(&self, pid: u32) -> Result<String, String> {
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if handle.is_null() {
                return Err(format!("PID {pid}: access denied"));
            }
            let ok = TerminateProcess(handle, 1);
            CloseHandle(handle);
            if ok != 0 {
                Ok(format!("Terminated PID {pid}"))
            } else {
                Err(format!("PID {pid}: TerminateProcess failed"))
            }
        }
    }

    fn set_fan_manual(&self, _pct: u8) -> Result<String, String> {
        Err("Direct EC fan control is Linux-only (use BIOS/FanControl on Windows)".into())
    }

    fn set_fan_auto(&self) -> Result<String, String> {
        Err("Direct EC fan control is Linux-only".into())
    }

    fn read_fan_status(&self) -> FanStatus {
        FanStatus::default()
    }

    fn read_power_mode(&self) -> String {
        let Ok(out) = Self::run_hidden("powercfg", &["/getactivescheme"]) else {
            return "Unknown".into();
        };
        if let (Some(start), Some(end)) = (out.find('('), out.rfind(')')) {
            if end > start {
                return out[start + 1..end].to_string();
            }
        }
        "Active".into()
    }

    fn cleanup_on_exit(&mut self) {
        let _ = self.disable_high_res_timer();
        let _ = self.unpause_docker_containers();
    }
}
