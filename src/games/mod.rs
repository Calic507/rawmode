use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub mod cs2;
pub mod dota2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FindingSeverity {
    Ok,
    Info,
    Warn,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameAuditFinding {
    pub severity: FindingSeverity,
    pub title: String,
    pub detail: String,
    pub action_hint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct AutoexecDiff {
    pub game_name: String,
    pub target_path: PathBuf,
    pub proposed_content: String,
    pub lines: Vec<DiffLine>,
    pub game_is_running: bool,
}

#[derive(Debug, Clone, Default)]
pub struct SteamLibrary {
    pub path: PathBuf,
    pub app_ids: Vec<u32>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct SteamDiscovery {
    pub steam_root: Option<PathBuf>,
    pub libraries: Vec<SteamLibrary>,
    pub dota2_dir: Option<PathBuf>,
    pub cs2_dir: Option<PathBuf>,
    pub dota2_video_txt: Option<PathBuf>,
    pub cs2_video_txt: Option<PathBuf>,
    pub dota2_vulkan_ready: bool,
    pub refresh_rate_hz: u32,
}

#[derive(Debug, Clone, Default)]
pub struct GameAuditReport {
    pub dota2_findings: Vec<GameAuditFinding>,
    pub cs2_findings: Vec<GameAuditFinding>,
    pub dota2_autoexec_present: bool,
    pub cs2_autoexec_present: bool,
}

impl SteamDiscovery {
    pub fn discover() -> Self {
        let steam_root = find_steam_root();
        let mut disc = Self {
            steam_root: steam_root.clone(),
            refresh_rate_hz: get_primary_refresh_rate_hz(),
            ..Default::default()
        };

        let Some(root) = steam_root else {
            return disc;
        };

        let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(raw) = fs::read_to_string(&vdf_path) {
            disc.libraries = parse_library_folders_vdf(&raw);
        }
        if disc.libraries.is_empty() {
            disc.libraries.push(SteamLibrary {
                path: root.clone(),
                app_ids: Vec::new(),
            });
        }

        // Locate Dota 2 (570) and CS2 (730)
        for lib in &disc.libraries {
            if disc.dota2_dir.is_none() {
                let candidate = lib.path.join("steamapps").join("common").join("dota 2 beta");
                if candidate.exists() {
                    disc.dota2_dir = Some(candidate);
                }
            }
            if disc.cs2_dir.is_none() {
                let candidate = lib
                    .path
                    .join("steamapps")
                    .join("common")
                    .join("Counter-Strike Global Offensive");
                if candidate.exists() {
                    disc.cs2_dir = Some(candidate);
                }
            }
        }

        // Find userdata video.txt / cs2_video.txt
        let userdata = root.join("userdata");
        if let Ok(entries) = fs::read_dir(&userdata) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                if disc.dota2_video_txt.is_none() {
                    let vt = p.join("570").join("local").join("cfg").join("video.txt");
                    if vt.exists() {
                        disc.dota2_video_txt = Some(vt);
                    }
                }
                if disc.cs2_video_txt.is_none() {
                    let cvt = p.join("730").join("local").join("cfg").join("cs2_video.txt");
                    if cvt.exists() {
                        disc.cs2_video_txt = Some(cvt);
                    }
                }
            }
        }

        // Check Dota 2 Vulkan readiness
        if let Some(ref dota_dir) = disc.dota2_dir {
            let dll = dota_dir
                .join("game")
                .join("bin")
                .join("win64")
                .join("rendersystemvulkan.dll");
            let shader_cache = root
                .join("steamapps")
                .join("shadercache")
                .join("570")
                .join("fozpipelinesv6");
            disc.dota2_vulkan_ready = dll.exists() && shader_cache.exists();
            if !disc.dota2_vulkan_ready && cfg!(target_os = "linux") {
                disc.dota2_vulkan_ready = true;
            }
        }

        disc
    }

    pub fn dota2_exe(&self) -> Option<PathBuf> {
        let dir = self.dota2_dir.as_ref()?;
        let p = dir.join("game").join("bin").join("win64").join("dota2.exe");
        if p.exists() { Some(p) } else { None }
    }

    pub fn cs2_exe(&self) -> Option<PathBuf> {
        let dir = self.cs2_dir.as_ref()?;
        let p = dir.join("game").join("bin").join("win64").join("cs2.exe");
        if p.exists() { Some(p) } else { None }
    }

    pub fn dota2_autoexec_path(&self) -> Option<PathBuf> {
        Some(
            self.dota2_dir
                .as_ref()?
                .join("game")
                .join("dota")
                .join("cfg")
                .join("autoexec.cfg"),
        )
    }

    pub fn cs2_autoexec_path(&self) -> Option<PathBuf> {
        Some(
            self.cs2_dir
                .as_ref()?
                .join("game")
                .join("csgo")
                .join("cfg")
                .join("autoexec.cfg"),
        )
    }

    pub fn recommended_fps_cap(&self) -> u32 {
        self.refresh_rate_hz.saturating_sub(4).max(60)
    }
}

pub fn find_steam_root() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey(r"Software\Valve\Steam") {
            if let Ok(path_str) = key.get_value::<String, _>("SteamPath") {
                let normalized = path_str.replace('/', "\\");
                let p = PathBuf::from(normalized);
                if p.exists() {
                    return Some(p);
                }
            }
        }
        for candidate in [r"C:\Program Files (x86)\Steam", r"C:\Steam", r"D:\Steam"] {
            let p = PathBuf::from(candidate);
            if p.exists() {
                return Some(p);
            }
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        let home = dirs::home_dir()?;
        for rel in [".local/share/Steam", ".steam/steam"] {
            let p = home.join(rel);
            if p.exists() {
                return Some(p);
            }
        }
        None
    }
}

pub fn parse_vdf_kv(content: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in content.lines() {
        let mut quoted = Vec::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                let mut val = String::new();
                while let Some(nc) = chars.next() {
                    if nc == '\\' {
                        if let Some(esc) = chars.next() {
                            val.push(esc);
                        }
                    } else if nc == '"' {
                        break;
                    } else {
                        val.push(nc);
                    }
                }
                quoted.push(val);
            }
        }
        if quoted.len() == 2 {
            map.insert(quoted[0].to_lowercase(), quoted[1].clone());
        }
    }
    map
}

pub fn parse_library_folders_vdf(content: &str) -> Vec<SteamLibrary> {
    let mut libs = Vec::new();
    let mut current: Option<SteamLibrary> = None;
    let mut in_apps = false;
    let mut brace_depth = 0i32;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "{" {
            brace_depth += 1;
            continue;
        }
        if trimmed == "}" {
            if in_apps && brace_depth == 3 {
                in_apps = false;
            } else if brace_depth == 2 {
                if let Some(lib) = current.take() {
                    if !lib.path.as_os_str().is_empty() {
                        libs.push(lib);
                    }
                }
            }
            brace_depth = (brace_depth - 1).max(0);
            continue;
        }

        let mut quoted = Vec::new();
        let mut chars = trimmed.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                let mut val = String::new();
                while let Some(nc) = chars.next() {
                    if nc == '\\' {
                        if let Some(esc) = chars.next() {
                            val.push(esc);
                        }
                    } else if nc == '"' {
                        break;
                    } else {
                        val.push(nc);
                    }
                }
                quoted.push(val);
            }
        }

        if brace_depth == 1 && quoted.len() == 1 && quoted[0].parse::<u32>().is_ok() {
            current = Some(SteamLibrary::default());
        } else if brace_depth == 2 && quoted.len() == 1 && quoted[0].eq_ignore_ascii_case("apps") {
            in_apps = true;
        } else if brace_depth == 2 && quoted.len() == 2 && quoted[0].eq_ignore_ascii_case("path") {
            if let Some(ref mut lib) = current {
                lib.path = PathBuf::from(&quoted[1]);
            }
        } else if in_apps && brace_depth == 3 && quoted.len() == 2 {
            if let Ok(app_id) = quoted[0].parse::<u32>() {
                if let Some(ref mut lib) = current {
                    lib.app_ids.push(app_id);
                }
            }
        }
    }

    libs
}

pub fn build_line_diff(
    game_name: &str,
    target_path: PathBuf,
    existing: &str,
    proposed: &str,
    game_is_running: bool,
) -> AutoexecDiff {
    let old_lines: Vec<&str> = existing.lines().collect();
    let new_lines: Vec<&str> = proposed.lines().collect();
    let mut lines = Vec::new();

    for ol in &old_lines {
        if !new_lines.contains(ol) {
            lines.push(DiffLine {
                kind: DiffKind::Removed,
                text: format!("- {ol}"),
            });
        }
    }
    for nl in &new_lines {
        if old_lines.contains(nl) {
            lines.push(DiffLine {
                kind: DiffKind::Context,
                text: format!("  {nl}"),
            });
        } else {
            lines.push(DiffLine {
                kind: DiffKind::Added,
                text: format!("+ {nl}"),
            });
        }
    }

    AutoexecDiff {
        game_name: game_name.to_string(),
        target_path,
        proposed_content: proposed.to_string(),
        lines,
        game_is_running,
    }
}

pub fn write_autoexec_with_backup(
    target_path: &Path,
    content: &str,
) -> Result<(bool, Option<PathBuf>), String> {
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating cfg directory {}: {e}", parent.display()))?;
    }
    let existed = target_path.exists();
    let backup_path = if existed {
        let bak = target_path.with_extension("cfg.bak");
        fs::copy(target_path, &bak)
            .map_err(|e| format!("Failed creating backup {}: {e}", bak.display()))?;
        Some(bak)
    } else {
        None
    };

    fs::write(target_path, content)
        .map_err(|e| format!("Failed writing {}: {e}", target_path.display()))?;
    Ok((existed, backup_path))
}

pub fn is_process_running(name: &str) -> bool {
    let needle = name.trim().to_lowercase();
    let needle = needle.trim_end_matches(".exe");
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes().values().any(|p| {
        let pn = p.name().to_string_lossy().to_lowercase();
        pn.trim_end_matches(".exe") == needle
    })
}

pub fn get_primary_refresh_rate_hz() -> u32 {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Graphics::Gdi::{
            EnumDisplaySettingsW, DEVMODEW, ENUM_CURRENT_SETTINGS,
        };
        unsafe {
            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut dm) != 0
                && dm.dmDisplayFrequency >= 30
                && dm.dmDisplayFrequency <= 1000
            {
                return dm.dmDisplayFrequency;
            }
        }
        60
    }
    #[cfg(not(target_os = "windows"))]
    {
        60
    }
}

pub fn drive_prefix(path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_steam_libraryfolders_vdf() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"        "C:\\Program Files (x86)\\Steam"
        "apps"
        {
            "730"        "71821851173"
        }
    }
    "1"
    {
        "path"        "D:\\SteamLibrary"
        "apps"
        {
            "570"        "83052552229"
        }
    }
}
"#;
        let libs = parse_library_folders_vdf(vdf);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0].path, PathBuf::from(r"C:\Program Files (x86)\Steam"));
        assert_eq!(libs[0].app_ids, vec![730]);
        assert_eq!(libs[1].path, PathBuf::from(r"D:\SteamLibrary"));
        assert_eq!(libs[1].app_ids, vec![570]);
    }

    #[test]
    fn parses_video_txt_kv() {
        let vt = r#"
"video.cfg"
{
    "setting.mat_vsync"    "0"
    "setting.dota_portrait_animate"    "false"
}
"#;
        let kv = parse_vdf_kv(vt);
        assert_eq!(kv.get("setting.mat_vsync").map(String::as_str), Some("0"));
        assert_eq!(
            kv.get("setting.dota_portrait_animate").map(String::as_str),
            Some("false")
        );
    }
}
