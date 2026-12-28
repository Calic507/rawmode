use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use chrono::{DateTime, Utc};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, SetPriorityClass, TerminateProcess,
    BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
    PROCESS_SET_INFORMATION, PROCESS_TERMINATE,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::RegKey;

use crate::cleaner::DriveInfo;
use crate::config::AppConfig;
use crate::platform::{
    AdminTweakManifest, BiosHardwareInfo, CpuTweaksState, CrashEvent, FanStatus,
    HardwareAdvisory, PlatformCapabilities, PowerSchemeInfo, ProcessPriority, StartupEntry,
    SystemBackend, WindowsTweaksState,
};
use crate::profiles::ProfileId;
use crate::snapshots::{RegHive, RegVal, SnapshotPayload};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// Built-in Windows Power Plan GUIDs
const GUID_ULTIMATE_PERF: &str = "e9a42b02-d5df-448d-aa00-03f14749eb61";
const GUID_HIGH_PERF: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const GUID_BALANCED: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const GUID_POWER_SAVER: &str = "a1841308-3541-4fab-bc81-f71556f20b4a";

// Power Subgroup & Setting GUIDs
const SUB_PROCESSOR: &str = "54533251-82be-4824-96c1-47b60b740d00";
const SUB_PCIEXPRESS: &str = "501a4d13-42af-4429-9fd1-a8218c268e20";
const SUB_USB: &str = "2a737441-1930-4402-8d77-b2bebba308a3";

const GUID_CPMINCORES: &str = "0cc5b647-c1df-4637-891a-dec35c318583";
const GUID_CPMAXCORES: &str = "ea062031-0e34-4ff1-9b6d-eb1059334028";
const GUID_PERFBOOSTMODE: &str = "be337238-0d82-4146-a960-4f3749d470c7";
const GUID_PROCFREQMAX: &str = "75b0ae3f-bce0-45a7-8c89-c9611c25e100";
const GUID_PERFCHECK: &str = "4d2b0152-7d5c-498b-88e2-34345392a2c5";
const GUID_PERFINCTHRESHOLD: &str = "06cadf0e-64ed-448a-8927-ce7bf90eb35d";
const GUID_PERFINCTIME: &str = "984cf492-38b8-4669-8e51-5333f9045a8b";
const GUID_PERFDECTHRESHOLD: &str = "12a0ab44-fe28-4fa9-b3bd-4b64f44960a6";
const GUID_PERFDECTIME: &str = "d8edeb9b-95cf-4f95-a73c-b061973693c8";
const GUID_PCIE_ASPM: &str = "ee12f906-d277-404b-b6da-e5fa1a576df5";
const GUID_USB_SUSPEND: &str = "48e6b7a6-50f5-4782-a5d4-53bb8f07e226";

pub struct WindowsBackend {
    timer_1ms_active: bool,
    paused_containers: Vec<String>,
    is_admin: bool,
}

impl WindowsBackend {
    pub fn new() -> Self {
        Self {
            timer_1ms_active: false,
            paused_containers: Vec::new(),
            is_admin: is_process_elevated(),
        }
    }

    pub fn run_hidden(program: &str, args: &[&str]) -> Result<String, String> {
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
            "Windows timer resolution -> 1ms".into()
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
            Some("Windows timer resolution -> default".into())
        } else {
            None
        }
    }

    fn list_power_schemes() -> Vec<PowerSchemeInfo> {
        let Ok(out) = Self::run_hidden("powercfg", &["/list"]) else {
            return Vec::new();
        };
        let mut list = Vec::new();
        for line in out.lines() {
            let trimmed = line.trim();
            if !trimmed.contains("Power Scheme GUID:") {
                continue;
            }
            let active = trimmed.ends_with('*');
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 4 {
                continue;
            }
            let guid = parts[3].to_string();
            let name = if let (Some(s), Some(e)) = (trimmed.find('('), trimmed.rfind(')')) {
                if e > s {
                    trimmed[s + 1..e].to_string()
                } else {
                    guid.clone()
                }
            } else {
                guid.clone()
            };
            list.push(PowerSchemeInfo { guid, name, active });
        }
        list
    }

    /// Prefer existing AMD Ryzen High Performance -> Ultimate Performance -> High Performance.
    /// Never duplicates Ultimate Performance repeatedly.
    fn activate_best_gaming_scheme() -> Result<String, String> {
        let schemes = Self::list_power_schemes();

        // 1. Prefer existing AMD Ryzen High Performance
        if let Some(ryzen) = schemes
            .iter()
            .find(|s| s.name.to_lowercase().contains("ryzen") && s.name.to_lowercase().contains("high"))
        {
            if ryzen.active {
                return Ok(format!("Power Plan -> {} (already active)", ryzen.name));
            }
            Self::run_hidden("powercfg", &["/setactive", &ryzen.guid])?;
            return Ok(format!("Power Plan -> {}", ryzen.name));
        }

        // 2. Existing Ultimate Performance
        if let Some(ult) = schemes
            .iter()
            .find(|s| s.name.to_lowercase().contains("ultimate"))
        {
            if ult.active {
                return Ok(format!("Power Plan -> {} (already active)", ult.name));
            }
            Self::run_hidden("powercfg", &["/setactive", &ult.guid])?;
            return Ok(format!("Power Plan -> {}", ult.name));
        }

        // 3. Existing High Performance
        if let Some(hp) = schemes.iter().find(|s| s.guid.eq_ignore_ascii_case(GUID_HIGH_PERF)) {
            if hp.active {
                return Ok(format!("Power Plan -> {} (already active)", hp.name));
            }
            Self::run_hidden("powercfg", &["/setactive", &hp.guid])?;
            return Ok(format!("Power Plan -> {}", hp.name));
        }

        // 4. Only duplicate Ultimate Performance if none of the above exist
        if let Ok(out) = Self::run_hidden("powercfg", &["-duplicatescheme", GUID_ULTIMATE_PERF]) {
            if let Some(new_guid) = out.split_whitespace().find(|w| w.len() == 36 && w.contains('-')) {
                if Self::run_hidden("powercfg", &["/setactive", new_guid]).is_ok() {
                    return Ok("Power Plan -> Ultimate Performance (created)".into());
                }
            }
        }
        Self::run_hidden("powercfg", &["/setactive", GUID_HIGH_PERF])?;
        Ok("Power Plan -> High Performance".into())
    }

    fn query_ac_setting(subgroup: &str, setting: &str) -> Option<u32> {
        let out = Self::run_hidden("powercfg", &["/qh", "SCHEME_CURRENT", subgroup, setting]).ok()?;
        for line in out.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("Current AC Power Setting Index:") {
                let hex = trimmed.split(':').nth(1)?.trim();
                let clean = hex.strip_prefix("0x").or_else(|| hex.strip_prefix("0X")).unwrap_or(hex);
                return u32::from_str_radix(clean, 16).ok();
            }
        }
        None
    }

    fn set_ac_setting(subgroup: &str, setting: &str, value: u32) -> Result<(), String> {
        let val_s = value.to_string();
        Self::run_hidden(
            "powercfg",
            &["/setacvalueindex", "SCHEME_CURRENT", subgroup, setting, &val_s],
        )?;
        Ok(())
    }

    fn commit_active_scheme() {
        let _ = Self::run_hidden("powercfg", &["/setactive", "SCHEME_CURRENT"]);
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

    fn read_hkcu_dword(subkey: &str, name: &str) -> Option<u32> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        hkcu.open_subkey_with_flags(subkey, KEY_READ)
            .ok()?
            .get_value::<u32, _>(name)
            .ok()
    }

    fn read_hklm_dword(subkey: &str, name: &str) -> Option<u32> {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        hklm.open_subkey_with_flags(subkey, KEY_READ)
            .ok()?
            .get_value::<u32, _>(name)
            .ok()
    }

    fn write_hkcu_dword(subkey: &str, name: &str, val: u32) -> Result<Option<RegVal>, String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey(subkey)
            .map_err(|e| format!("HKCU\\{subkey}: {e}"))?;
        let prev = key.get_value::<u32, _>(name).ok().map(RegVal::Dword);
        key.set_value(name, &val)
            .map_err(|e| format!("Set {name}: {e}"))?;
        Ok(prev)
    }

    fn write_reg_value(hive: RegHive, subkey: &str, name: &str, val: &Option<RegVal>) -> Result<(), String> {
        let root = match hive {
            RegHive::Hkcu => RegKey::predef(HKEY_CURRENT_USER),
            RegHive::Hklm => RegKey::predef(HKEY_LOCAL_MACHINE),
        };
        let (key, _) = root
            .create_subkey_with_flags(subkey, KEY_WRITE)
            .map_err(|e| format!("{subkey}: {e}"))?;
        match val {
            Some(RegVal::Dword(d)) => key
                .set_value(name, d)
                .map_err(|e| format!("Restore {name}: {e}")),
            Some(RegVal::String(s)) => key
                .set_value(name, s)
                .map_err(|e| format!("Restore {name}: {e}")),
            None => {
                let _ = key.delete_value(name);
                Ok(())
            }
        }
    }
}

pub fn is_process_elevated() -> bool {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

/// Executed inside the elevated `--elevated-apply <manifest.json>` child process.
pub fn apply_admin_manifest_elevated(manifest_path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(manifest_path)
        .map_err(|e| format!("Failed reading manifest: {e}"))?;
    let manifest: AdminTweakManifest =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid manifest JSON: {e}"))?;

    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut applied = Vec::new();

    if let Some(disable_mpo) = manifest.disable_mpo {
        let (k, _) = hklm
            .create_subkey(r"SOFTWARE\Microsoft\Windows\Dwm")
            .map_err(|e| format!("DWM reg: {e}"))?;
        if disable_mpo {
            k.set_value("OverlayTestMode", &5u32)
                .map_err(|e| format!("OverlayTestMode: {e}"))?;
            applied.push("MPO disabled");
        } else {
            let _ = k.delete_value("OverlayTestMode");
            applied.push("MPO restored");
        }
    }

    if let Some(prio) = manifest.priority_separation {
        let (k, _) = hklm
            .create_subkey(r"SYSTEM\CurrentControlSet\Control\PriorityControl")
            .map_err(|e| format!("PriorityControl reg: {e}"))?;
        k.set_value("Win32PrioritySeparation", &prio)
            .map_err(|e| format!("Win32PrioritySeparation: {e}"))?;
        applied.push("Win32PrioritySeparation updated");
    }

    if let Some(disable_pt) = manifest.disable_power_throttling {
        let (k, _) = hklm
            .create_subkey(r"SYSTEM\CurrentControlSet\Control\Power\PowerThrottling")
            .map_err(|e| format!("PowerThrottling reg: {e}"))?;
        k.set_value("PowerThrottlingOff", &(if disable_pt { 1u32 } else { 0u32 }))
            .map_err(|e| format!("PowerThrottlingOff: {e}"))?;
        applied.push(if disable_pt {
            "Power Throttling disabled"
        } else {
            "Power Throttling enabled"
        });
    }

    if let Some(disable_hib) = manifest.disable_hibernation {
        let arg = if disable_hib { "off" } else { "on" };
        let _ = WindowsBackend::run_hidden("powercfg", &["/h", arg]);
        applied.push(if disable_hib {
            "Hibernation disabled"
        } else {
            "Hibernation enabled"
        });
    }

    let status_file = manifest_path.with_extension("result.txt");
    let msg = if applied.is_empty() {
        "No admin tweaks selected".to_string()
    } else {
        applied.join(", ")
    };
    let _ = fs::write(&status_file, &msg);
    Ok(msg)
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn parse_wevtutil_events(xml: &str) -> Vec<CrashEvent> {
    let mut events = Vec::new();
    for block in xml.split("<Event ").skip(1) {
        let provider = extract_attr(block, "Provider Name='")
            .or_else(|| extract_attr(block, "Provider Name=\""))
            .unwrap_or_else(|| "System".into());

        let event_id = extract_tag(block, "<EventID>", "</EventID>")
            .or_else(|| {
                // Handle <EventID Qualifiers='...'>41</EventID>
                let start = block.find("<EventID")?;
                let gt = block[start..].find('>')? + start + 1;
                let end = block[gt..].find("</EventID>")? + gt;
                Some(block[gt..end].trim().to_string())
            })
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);

        let time_str = extract_attr(block, "SystemTime='")
            .or_else(|| extract_attr(block, "SystemTime=\""));

        if let Some(ts) = time_str.and_then(|s| DateTime::parse_from_rfc3339(&s).ok()) {
            let summary = match event_id {
                41 => "Unexpected shutdown / power loss (Kernel-Power 41)".into(),
                4101 => "GPU display driver stopped responding and recovered (TDR 4101)".into(),
                _ => format!("System event {event_id}"),
            };
            events.push(CrashEvent {
                provider,
                event_id,
                timestamp_utc: ts.with_timezone(&Utc),
                summary,
            });
        }
    }
    events
}

fn extract_attr(text: &str, marker: &str) -> Option<String> {
    let start = text.find(marker)? + marker.len();
    let quote = marker.chars().last()?;
    let end = text[start..].find(quote)? + start;
    Some(text[start..end].to_string())
}

fn extract_tag(text: &str, open: &str, close: &str) -> Option<String> {
    let start = text.find(open)? + open.len();
    let end = text[start..].find(close)? + start;
    Some(text[start..end].trim().to_string())
}

impl SystemBackend for WindowsBackend {
    fn os_label(&self) -> &'static str {
        "Windows 11 (Native Win32)"
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities {
            supports_adlx: Path::new(r"C:\Windows\System32\amdadlx64.dll").exists(),
            supports_windows_tweaks: true,
            supports_nbfc_fan: false,
            supports_gnome_animations: false,
            is_admin: self.is_admin,
        }
    }

    fn apply_profile(&mut self, profile: &ProfileId, cfg: &AppConfig) -> Vec<String> {
        let mut logs = Vec::new();
        if profile.is_gaming() {
            match Self::activate_best_gaming_scheme() {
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
        } else {
            match profile {
                ProfileId::DevWork => {
                    let schemes = Self::list_power_schemes();
                    let target = schemes
                        .iter()
                        .find(|s| s.name.to_lowercase().contains("ryzen") && s.name.to_lowercase().contains("balanced"))
                        .map(|s| (s.guid.as_str(), s.name.as_str()))
                        .unwrap_or((GUID_BALANCED, "Balanced"));
                    match Self::run_hidden("powercfg", &["/setactive", target.0]) {
                        Ok(_) => logs.push(format!("Power Plan -> {}", target.1)),
                        Err(e) => logs.push(e),
                    }
                }
                ProfileId::QuietChill => {
                    match Self::run_hidden("powercfg", &["/setactive", GUID_POWER_SAVER]) {
                        Ok(_) => logs.push("Power Plan -> Power Saver".into()),
                        Err(e) => logs.push(e),
                    }
                }
                _ => {}
            }
            if let Some(m) = self.disable_high_res_timer() {
                logs.push(m);
            }
            if let Some(m) = self.unpause_docker_containers() {
                logs.push(m);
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
                return Err(format!("PID {pid}: access denied (run as Admin for elevated processes)"));
            }
            let ok = SetPriorityClass(handle, class);
            CloseHandle(handle);
            if ok != 0 {
                Ok(format!("PID {pid} -> {priority:?}"))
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

    fn relaunch_exe(&self, path: &PathBuf) -> Result<String, String> {
        if !path.exists() {
            return Err(format!("Executable missing: {}", path.display()));
        }
        Command::new(path)
            .spawn()
            .map_err(|e| format!("Failed launching {}: {e}", path.display()))?;
        Ok(format!(
            "Relaunched {}",
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        ))
    }

    fn set_fan_manual(&self, _pct: u8) -> Result<String, String> {
        Err("Use GPU Tuning (ADLX) for AMD GPU fan curves on Windows.".into())
    }

    fn set_fan_auto(&self) -> Result<String, String> {
        Err("Use GPU Tuning (ADLX) -> Factory Auto on Windows.".into())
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

    fn read_cpu_tweaks(&self) -> CpuTweaksState {
        let schemes = Self::list_power_schemes();
        let active = schemes.iter().find(|s| s.active);

        let cpmin = Self::query_ac_setting(SUB_PROCESSOR, GUID_CPMINCORES).unwrap_or(0);
        let boost = Self::query_ac_setting(SUB_PROCESSOR, GUID_PERFBOOSTMODE).unwrap_or(1);
        let perfcheck = Self::query_ac_setting(SUB_PROCESSOR, GUID_PERFCHECK).unwrap_or(30);
        let inc_thr = Self::query_ac_setting(SUB_PROCESSOR, GUID_PERFINCTHRESHOLD).unwrap_or(30);
        let aspm = Self::query_ac_setting(SUB_PCIEXPRESS, GUID_PCIE_ASPM).unwrap_or(1);
        let usb = Self::query_ac_setting(SUB_USB, GUID_USB_SUSPEND).unwrap_or(1);

        CpuTweaksState {
            active_scheme_guid: active.map(|s| s.guid.clone()).unwrap_or_default(),
            active_scheme_name: active.map(|s| s.name.clone()).unwrap_or_else(|| "Unknown".into()),
            available_schemes: schemes,
            core_parking_disabled: cpmin >= 100,
            aggressive_boost: boost == 2,
            fast_cppc2: perfcheck <= 15 && inc_thr <= 10,
            pcie_aspm_off: aspm == 0,
            usb_suspend_off: usb == 0,
        }
    }

    fn set_power_scheme(&self, guid: &str) -> Result<String, String> {
        Self::run_hidden("powercfg", &["/setactive", guid])?;
        Ok(format!("Active power plan -> {}", self.read_power_mode()))
    }

    fn set_cpu_tweak(&self, tweak: &str, enable: bool) -> Result<String, String> {
        let msg = match tweak {
            "core_parking" => {
                let v = if enable { 100 } else { 5 };
                Self::set_ac_setting(SUB_PROCESSOR, GUID_CPMINCORES, v)?;
                let _ = Self::set_ac_setting(SUB_PROCESSOR, GUID_CPMAXCORES, 100);
                format!("Core Parking -> {}", if enable { "DISABLED (100%)" } else { "Default" })
            }
            "aggressive_boost" => {
                let v = if enable { 2 } else { 1 };
                Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFBOOSTMODE, v)?;
                let _ = Self::set_ac_setting(SUB_PROCESSOR, GUID_PROCFREQMAX, 0);
                format!("Precision Boost -> {}", if enable { "Aggressive (2)" } else { "Enabled (1)" })
            }
            "fast_cppc2" => {
                if enable {
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFCHECK, 15)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFINCTHRESHOLD, 10)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFINCTIME, 1)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFDECTHRESHOLD, 5)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFDECTIME, 5)?;
                } else {
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFCHECK, 30)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFINCTHRESHOLD, 30)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFINCTIME, 1)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFDECTHRESHOLD, 10)?;
                    Self::set_ac_setting(SUB_PROCESSOR, GUID_PERFDECTIME, 2)?;
                }
                format!("CPPC2 Response -> {}", if enable { "Fast (15ms)" } else { "Default" })
            }
            "pcie_aspm" => {
                Self::set_ac_setting(SUB_PCIEXPRESS, GUID_PCIE_ASPM, if enable { 0 } else { 1 })?;
                format!("PCIe ASPM -> {}", if enable { "OFF" } else { "Moderate" })
            }
            "usb_suspend" => {
                Self::set_ac_setting(SUB_USB, GUID_USB_SUSPEND, if enable { 0 } else { 1 })?;
                format!("USB Selective Suspend -> {}", if enable { "DISABLED" } else { "Enabled" })
            }
            _ => return Err(format!("Unknown CPU tweak: {tweak}")),
        };
        Self::commit_active_scheme();
        Ok(msg)
    }

    fn apply_all_cpu_tweaks(&self) -> Vec<String> {
        let mut logs = Vec::new();
        for key in ["core_parking", "aggressive_boost", "fast_cppc2", "pcie_aspm", "usb_suspend"] {
            match self.set_cpu_tweak(key, true) {
                Ok(m) | Err(m) => logs.push(m),
            }
        }
        logs
    }

    fn read_windows_tweaks(&self) -> WindowsTweaksState {
        let gamedvr_en = Self::read_hkcu_dword(r"System\GameConfigStore", "GameDVR_Enabled").unwrap_or(1);
        let app_cap = Self::read_hkcu_dword(r"SOFTWARE\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled").unwrap_or(1);
        let game_mode = Self::read_hkcu_dword(r"SOFTWARE\Microsoft\GameBar", "AutoGameModeEnabled").unwrap_or(1);
        let mpo = Self::read_hklm_dword(r"SOFTWARE\Microsoft\Windows\Dwm", "OverlayTestMode").unwrap_or(0);
        let prio = Self::read_hklm_dword(r"SYSTEM\CurrentControlSet\Control\PriorityControl", "Win32PrioritySeparation").unwrap_or(0x02);
        let pth = Self::read_hklm_dword(r"SYSTEM\CurrentControlSet\Control\Power\PowerThrottling", "PowerThrottlingOff").unwrap_or(0);

        let hib_path = Path::new(r"C:\hiberfil.sys");
        let (hib_on, hib_gb) = match fs::metadata(hib_path) {
            Ok(m) => (true, m.len() as f32 / (1024.0 * 1024.0 * 1024.0)),
            Err(_) => (false, 0.0),
        };

        WindowsTweaksState {
            gamedvr_off: gamedvr_en == 0 && app_cap == 0,
            game_mode_on: game_mode == 1,
            mpo_disabled: mpo == 5,
            win32_priority_sep: prio,
            power_throttling_off: pth == 1,
            hibernation_enabled: hib_on,
            hiberfil_gb: hib_gb,
        }
    }

    fn set_windows_user_tweak(
        &self,
        tweak: &str,
        enable: bool,
    ) -> Result<(String, Option<SnapshotPayload>), String> {
        match tweak {
            "gamedvr_off" => {
                let dvr_val = if enable { 0u32 } else { 1u32 };
                let prev = Self::write_hkcu_dword(r"System\GameConfigStore", "GameDVR_Enabled", dvr_val)?;
                let _ = Self::write_hkcu_dword(
                    r"System\GameConfigStore",
                    "GameDVR_FSEBehaviorMode",
                    if enable { 2 } else { 0 },
                );
                let _ = Self::write_hkcu_dword(
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\GameDVR",
                    "AppCaptureEnabled",
                    dvr_val,
                );
                let _ = Self::write_hkcu_dword(
                    r"SOFTWARE\Microsoft\GameBar",
                    "ShowStartupPanel",
                    if enable { 0 } else { 1 },
                );
                let _ = Self::write_hkcu_dword(
                    r"SOFTWARE\Microsoft\GameBar",
                    "UseNexusForGameBarEnabled",
                    if enable { 0 } else { 1 },
                );
                Ok((
                    format!("Xbox GameDVR -> {}", if enable { "OFF" } else { "ON" }),
                    Some(SnapshotPayload::RegistryValue {
                        hive: RegHive::Hkcu,
                        subkey: r"System\GameConfigStore".into(),
                        name: "GameDVR_Enabled".into(),
                        previous: prev,
                    }),
                ))
            }
            "game_mode_on" => {
                let val = if enable { 1u32 } else { 0u32 };
                let prev = Self::write_hkcu_dword(r"SOFTWARE\Microsoft\GameBar", "AutoGameModeEnabled", val)?;
                let _ = Self::write_hkcu_dword(r"SOFTWARE\Microsoft\GameBar", "AllowAutoGameMode", val);
                Ok((
                    format!("Windows Game Mode -> {}", if enable { "ON" } else { "OFF" }),
                    Some(SnapshotPayload::RegistryValue {
                        hive: RegHive::Hkcu,
                        subkey: r"SOFTWARE\Microsoft\GameBar".into(),
                        name: "AutoGameModeEnabled".into(),
                        previous: prev,
                    }),
                ))
            }
            _ => Err(format!("Unknown user tweak: {tweak}")),
        }
    }

    fn set_game_gpu_preference(&self, exe_path: &str) -> Result<Option<SnapshotPayload>, String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let subkey = r"Software\Microsoft\DirectX\UserGpuPreferences";
        let (key, _) = hkcu
            .create_subkey(subkey)
            .map_err(|e| format!("UserGpuPreferences: {e}"))?;
        let prev = key.get_value::<String, _>(exe_path).ok().map(RegVal::String);
        let val = "GpuPreference=2;AutoHDREnable=0;";
        key.set_value(exe_path, &val)
            .map_err(|e| format!("Set UserGpuPreferences: {e}"))?;
        Ok(Some(SnapshotPayload::RegistryValue {
            hive: RegHive::Hkcu,
            subkey: subkey.into(),
            name: exe_path.to_string(),
            previous: prev,
        }))
    }

    fn launch_elevated_admin_tweaks(&self, manifest: &AdminTweakManifest) -> Result<String, String> {
        let manifest_path = std::env::temp_dir().join("rawmode_admin_manifest.json");
        let json = serde_json::to_string_pretty(manifest)
            .map_err(|e| format!("Serialize manifest: {e}"))?;
        fs::write(&manifest_path, json).map_err(|e| format!("Write manifest: {e}"))?;

        if self.is_admin {
            return apply_admin_manifest_elevated(&manifest_path);
        }

        let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
        let verb = wide_z("runas");
        let file = wide_z(&exe.to_string_lossy());
        let params = wide_z(&format!("--elevated-apply \"{}\"", manifest_path.to_string_lossy()));

        unsafe {
            let res = ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                params.as_ptr(),
                std::ptr::null(),
                SW_HIDE,
            ) as isize;
            if res <= 32 {
                return Err("UAC prompt was cancelled or failed to launch.".into());
            }
        }
        // Poll briefly for elevated helper result
        let result_path = manifest_path.with_extension("result.txt");
        let _ = fs::remove_file(&result_path);
        for _ in 0..40 {
            if let Ok(msg) = fs::read_to_string(&result_path) {
                let _ = fs::remove_file(&result_path);
                return Ok(format!("Admin tweaks applied: {msg}"));
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }
        Ok("UAC helper launched — refresh status after approval.".into())
    }

    fn read_startup_entries(&self, disabled_backup: &[(String, String)]) -> Vec<StartupEntry> {
        let mut entries = Vec::new();
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run",
            KEY_READ,
        ) {
            for item in key.enum_values().flatten() {
                let name = item.0;
                if let Ok(cmd) = key.get_value::<String, _>(&name) {
                    entries.push(StartupEntry {
                        name,
                        command: cmd,
                        enabled: true,
                    });
                }
            }
        }
        for (name, cmd) in disabled_backup {
            if !entries.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
                entries.push(StartupEntry {
                    name: name.clone(),
                    command: cmd.clone(),
                    enabled: false,
                });
            }
        }
        entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        entries
    }

    fn toggle_startup_entry(
        &self,
        name: &str,
        enable: bool,
        command: Option<&str>,
    ) -> Result<Option<SnapshotPayload>, String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let subkey = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run";
        let (key, _) = hkcu
            .create_subkey(subkey)
            .map_err(|e| format!("Run key: {e}"))?;
        if enable {
            let cmd = command.ok_or_else(|| format!("No saved command to restore '{name}'"))?;
            key.set_value(name, &cmd)
                .map_err(|e| format!("Restore startup '{name}': {e}"))?;
            Ok(Some(SnapshotPayload::StartupRunEntry {
                name: name.to_string(),
                previous_command: None,
            }))
        } else {
            let prev = key.get_value::<String, _>(name).ok();
            key.delete_value(name)
                .map_err(|e| format!("Disable startup '{name}': {e}"))?;
            Ok(Some(SnapshotPayload::StartupRunEntry {
                name: name.to_string(),
                previous_command: prev,
            }))
        }
    }

    fn query_crash_events(&self) -> Vec<CrashEvent> {
        let query = "*[System[(Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or ((Provider[@Name='Display'] or Provider[@Name='amdwddmg']) and EventID=4101)]]";
        let Ok(xml) = Self::run_hidden(
            "wevtutil",
            &["qe", "System", &format!("/q:{query}"), "/c:10", "/rd:true", "/f:xml"],
        ) else {
            return Vec::new();
        };
        parse_wevtutil_events(&xml)
    }

    fn query_bios_and_drives(&self) -> (BiosHardwareInfo, Vec<DriveInfo>) {
        // Single fast hidden PowerShell/CIM probe run ONCE asynchronously on worker startup.
        let ps = r#"
$ErrorActionPreference='SilentlyContinue'
$cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
$bb = Get-CimInstance Win32_BaseBoard | Select-Object -First 1
$bios = Get-CimInstance Win32_BIOS | Select-Object -First 1
$ram = @(Get-CimInstance Win32_PhysicalMemory)
$ramSpeed = ($ram | Measure-Object -Property Speed -Minimum).Minimum
$ramVolt = ($ram | Measure-Object -Property ConfiguredVoltage -Minimum).Minimum
$ramBytes = ($ram | Measure-Object -Property Capacity -Sum).Sum
$gpuMem = @(Get-CimInstance Win32_DeviceMemoryAddress)
$disks = @(Get-Disk | ForEach-Object {
    $d = $_
    $pd = Get-PhysicalDisk | Where-Object { $_.DeviceId -eq "$($d.Number)" } | Select-Object -First 1
    $parts = Get-Partition -DiskNumber $d.Number | Where-Object { $_.DriveLetter }
    foreach ($p in $parts) {
        $vol = Get-Volume -DriveLetter $p.DriveLetter
        [PSCustomObject]@{
            letter = "$($p.DriveLetter):"
            label = "$($vol.FileSystemLabel)"
            bus = if ($pd) { "$($pd.BusType)" } else { "$($d.BusType)" }
            total = [double]$vol.Size
            free = [double]$vol.SizeRemaining
        }
    }
})
$out = [PSCustomObject]@{
    cpuName = "$($cpu.Name)".Trim()
    cores = [int]$cpu.NumberOfCores
    threads = [int]$cpu.NumberOfLogicalProcessors
    mobo = "$($bb.Manufacturer) $($bb.Product)".Trim()
    bios = "$($bios.SMBIOSBIOSVersion)".Trim()
    ramSpeed = if ($ramSpeed) { [int]$ramSpeed } else { $null }
    ramVolt = if ($ramVolt) { [int]$ramVolt } else { $null }
    ramGb = if ($ramBytes) { [math]::Round($ramBytes / 1GB, 1) } else { 0.0 }
    drives = $disks
}
$out | ConvertTo-Json -Depth 4 -Compress
"#;
        let mut info = BiosHardwareInfo::default();
        let mut drives = Vec::new();

        if let Ok(json_str) = Self::run_hidden("powershell", &["-NoProfile", "-Command", ps]) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&json_str) {
                info.cpu_name = v["cpuName"].as_str().unwrap_or_default().to_string();
                info.cores = v["cores"].as_u64().unwrap_or(0) as u32;
                info.threads = v["threads"].as_u64().unwrap_or(0) as u32;
                info.motherboard = v["mobo"].as_str().unwrap_or_default().to_string();
                info.bios_version = v["bios"].as_str().unwrap_or_default().to_string();
                info.ram_speed_mhz = v["ramSpeed"].as_u64().map(|n| n as u32);
                info.ram_voltage_mv = v["ramVolt"].as_u64().map(|n| n as u32);
                info.ram_total_gb = v["ramGb"].as_f64().unwrap_or(0.0) as f32;

                if let Some(arr) = v["drives"].as_array() {
                    for d in arr {
                        let total = d["total"].as_f64().unwrap_or(0.0) as f32 / 1_073_741_824.0;
                        let free = d["free"].as_f64().unwrap_or(0.0) as f32 / 1_073_741_824.0;
                        if total <= 0.1 {
                            continue;
                        }
                        drives.push(DriveInfo {
                            letter: d["letter"].as_str().unwrap_or("").to_string(),
                            label: d["label"].as_str().unwrap_or("").to_string(),
                            bus_type: d["bus"].as_str().unwrap_or("SSD").to_string(),
                            total_gb: total,
                            free_gb: free,
                            used_pct: ((total - free) / total * 100.0).clamp(0.0, 100.0),
                        });
                    }
                } else if let Some(d) = v["drives"].as_object() {
                    let total = d.get("total").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32 / 1_073_741_824.0;
                    let free = d.get("free").and_then(|x| x.as_f64()).unwrap_or(0.0) as f32 / 1_073_741_824.0;
                    if total > 0.1 {
                        drives.push(DriveInfo {
                            letter: d.get("letter").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                            label: d.get("label").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                            bus_type: d.get("bus").and_then(|x| x.as_str()).unwrap_or("SSD").to_string(),
                            total_gb: total,
                            free_gb: free,
                            used_pct: ((total - free) / total * 100.0).clamp(0.0, 100.0),
                        });
                    }
                }
            }
        }

        // Build honest hardware advisories
        if info.cores > 0 && info.cores == info.threads {
            info.advisories.push(HardwareAdvisory {
                severity: "info".into(),
                title: format!("{}-Core / {}-Thread CPU (No SMT)", info.cores, info.threads),
                detail: "Single-thread-per-core CPUs saturate easily under background apps (Spotify/Wallpaper Engine/WebView2). Use RawMode's Background Guard while gaming.".into(),
            });
        }
        if let (Some(spd), Some(volt)) = (info.ram_speed_mhz, info.ram_voltage_mv) {
            if spd <= 2666 && volt <= 1220 {
                info.advisories.push(HardwareAdvisory {
                    severity: "warn".into(),
                    title: format!("RAM running at JEDEC {spd} MHz @ {:.2} V", volt as f32 / 1000.0),
                    detail: "If your RAM kit is rated for 3000/3200 MHz, enabling D.O.C.P./XMP in BIOS boosts Ryzen 1% lows significantly.".into(),
                });
            }
        }
        let mobo_upper = info.motherboard.to_uppercase();
        if mobo_upper.contains("A520") || mobo_upper.contains("A320") {
            info.advisories.push(HardwareAdvisory {
                severity: "info".into(),
                title: "A520/A320 Chipset (CPU OC Locked)".into(),
                detail: "Hardware-locked motherboard chipset — RawMode does NOT offer fake CPU overclocking sliders. Focus on Precision Boost, RAM speed, and GPU OC/UV.".into(),
            });
        }
        info.advisories.push(HardwareAdvisory {
            severity: "info".into(),
            title: "Smart Access Memory / Re-Size BAR".into(),
            detail: "Check BIOS -> Advanced -> PCI Subsystem Settings -> Above 4G Decoding & Re-Size BAR = Enabled for free RX 6600 FPS gains in DX12/Vulkan games.".into(),
        });

        drives.sort_by(|a, b| a.letter.cmp(&b.letter));
        (info, drives)
    }

    fn register_boot_task(&self, enable: bool) -> Result<String, String> {
        let task_name = "RawModeGpuAutoApply";
        if enable {
            let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
            let tr = format!("\"{}\" --apply-gpu --minimized", exe.to_string_lossy());
            Self::run_hidden(
                "schtasks",
                &[
                    "/Create",
                    "/TN",
                    task_name,
                    "/TR",
                    &tr,
                    "/SC",
                    "ONLOGON",
                    "/DELAY",
                    "0000:15",
                    "/F",
                ],
            )?;
            Ok("Registered Windows logon task 'RawModeGpuAutoApply' (15s delay).".into())
        } else {
            let _ = Self::run_hidden("schtasks", &["/Delete", "/TN", task_name, "/F"]);
            Ok("Removed Windows logon task 'RawModeGpuAutoApply'.".into())
        }
    }

    fn set_run_on_startup(&self, enable: bool) -> Result<String, String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run")
            .map_err(|e| format!("Run key: {e}"))?;
        if enable {
            let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
            let cmd = format!("\"{}\" --minimized", exe.to_string_lossy());
            key.set_value("RawMode", &cmd)
                .map_err(|e| format!("Set startup RawMode: {e}"))?;
            Ok("Enabled RawMode on Windows startup (starts minimized in Tray).".into())
        } else {
            let _ = key.delete_value("RawMode");
            Ok("Disabled RawMode on Windows startup.".into())
        }
    }

    fn is_run_on_startup_enabled(&self) -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        hkcu.open_subkey_with_flags(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run", KEY_READ)
            .ok()
            .and_then(|k| k.get_value::<String, _>("RawMode").ok())
            .is_some()
    }

    fn restore_snapshot_payload(&self, payload: &SnapshotPayload, title: &str) -> Result<String, String> {
        match payload {
            SnapshotPayload::RegistryValue {
                hive,
                subkey,
                name,
                previous,
            } => {
                Self::write_reg_value(*hive, subkey, name, previous)?;
                Ok(format!("Restored registry value {name}"))
            }
            SnapshotPayload::PowerScheme { previous_guid, previous_name } => {
                Self::run_hidden("powercfg", &["/setactive", previous_guid])?;
                Ok(format!("Restored power plan -> {previous_name}"))
            }
            SnapshotPayload::PowerSubgroupSetting {
                scheme_guid,
                subgroup_guid,
                setting_guid,
                previous_ac,
            } => {
                let v = previous_ac.to_string();
                Self::run_hidden(
                    "powercfg",
                    &["/setacvalueindex", scheme_guid, subgroup_guid, setting_guid, &v],
                )?;
                Self::commit_active_scheme();
                Ok(format!("Restored power setting ({title})"))
            }
            SnapshotPayload::StartupRunEntry {
                name,
                previous_command,
            } => {
                let hkcu = RegKey::predef(HKEY_CURRENT_USER);
                let (key, _) = hkcu
                    .create_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run")
                    .map_err(|e| format!("Run key: {e}"))?;
                match previous_command {
                    Some(cmd) => {
                        key.set_value(name, cmd)
                            .map_err(|e| format!("Restore startup '{name}': {e}"))?;
                        Ok(format!("Restored startup entry '{name}'"))
                    }
                    None => {
                        let _ = key.delete_value(name);
                        Ok(format!("Removed startup entry '{name}'"))
                    }
                }
            }
            SnapshotPayload::HibernationState { was_enabled } => {
                let m = AdminTweakManifest {
                    disable_hibernation: Some(!*was_enabled),
                    ..Default::default()
                };
                self.launch_elevated_admin_tweaks(&m)
            }
            _ => Err(format!("Unsupported snapshot restore payload for '{title}'")),
        }
    }

    fn cleanup_on_exit(&mut self) {
        let _ = self.disable_high_res_timer();
        let _ = self.unpause_docker_containers();
    }
}
