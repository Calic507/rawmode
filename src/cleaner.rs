use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DriveInfo {
    pub letter: String,
    pub label: String,
    pub bus_type: String,
    pub total_gb: f32,
    pub free_gb: f32,
    pub used_pct: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanCategory {
    pub id: String,
    pub name: String,
    pub description: String,
    pub opt_in: bool,
    pub selected: bool,
    pub paths: Vec<PathBuf>,
    pub is_recycle_bin: bool,
    pub reclaimable_bytes: u64,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanResult {
    pub freed_bytes: u64,
    pub deleted_files: usize,
    pub skipped_locked: usize,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpaceHog {
    pub path: PathBuf,
    pub label: String,
    pub size_bytes: u64,
}

pub fn default_clean_categories() -> Vec<CleanCategory> {
    let mut cats = Vec::new();

    #[cfg(target_os = "windows")]
    {
        let local = dirs::data_local_dir().unwrap_or_default();
        let roaming = dirs::config_dir().unwrap_or_default();
        let temp = std::env::temp_dir();

        // 1. Temp & Crash Dumps
        let mut temp_paths = vec![
            temp,
            local.join("Temp").join("WinGet"),
            PathBuf::from(r"C:\Windows\Temp"),
            local.join("CrashDumps"),
        ];
        temp_paths.dedup();
        cats.push(CleanCategory {
            id: "temp".into(),
            name: "Windows & User Temp".into(),
            description: "%TEMP%, WinGet temp, Windows\\Temp, and CrashDumps.".into(),
            opt_in: false,
            selected: true,
            paths: temp_paths,
            is_recycle_bin: false,
            reclaimable_bytes: 0,
            file_count: 0,
        });

        // 2. Dev caches
        let home = dirs::home_dir().unwrap_or_default();
        let dev_paths = vec![
            local.join("npm-cache"),
            roaming.join("npm-cache"),
            local.join("pip").join("cache"),
            local.join("uv").join("cache"),
            local.join("pnpm"),
            local.join("Yarn").join("Cache"),
            home.join(".cargo").join("registry").join("cache"),
            local.join("NuGet").join("v3-cache"),
        ];
        cats.push(CleanCategory {
            id: "dev".into(),
            name: "Dev Tool Caches".into(),
            description: "npm, pip, uv, pnpm, yarn, cargo registry cache, and NuGet.".into(),
            opt_in: false,
            selected: true,
            paths: dev_paths,
            is_recycle_bin: false,
            reclaimable_bytes: 0,
            file_count: 0,
        });

        // 3. Opt-in App Caches (preserves logins)
        let mut app_paths = vec![
            local.join("Spotify").join("Data"),
            local.join("Google").join("Chrome").join("User Data").join("Default").join("Cache"),
            local.join("Google").join("Chrome").join("User Data").join("Default").join("Code Cache"),
            local.join("BraveSoftware").join("Brave-Browser").join("User Data").join("Default").join("Cache"),
            local.join("BraveSoftware").join("Brave-Browser").join("User Data").join("Default").join("Code Cache"),
            local.join("Microsoft").join("Edge").join("User Data").join("Default").join("Cache"),
            local.join("Microsoft").join("Edge").join("User Data").join("Default").join("Code Cache"),
            roaming.join("discord").join("Cache"),
            roaming.join("discord").join("Code Cache"),
        ];
        // Discover Microsoft Store Spotify cache folder dynamically
        let pkgs = local.join("Packages");
        if let Ok(entries) = fs::read_dir(&pkgs) {
            for e in entries.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("SpotifyAB.SpotifyMusic") {
                    app_paths.push(e.path().join("LocalCache").join("Spotify").join("Data"));
                }
            }
        }
        cats.push(CleanCategory {
            id: "apps".into(),
            name: "App & Browser Caches (Logins Kept)".into(),
            description: "Spotify Data cache, Chrome/Brave/Edge Cache & Code Cache, Discord Cache.".into(),
            opt_in: true,
            selected: false,
            paths: app_paths,
            is_recycle_bin: false,
            reclaimable_bytes: 0,
            file_count: 0,
        });

        // 4. Recycle Bin
        cats.push(CleanCategory {
            id: "recycle".into(),
            name: "Recycle Bin".into(),
            description: "Permanently empties the Windows Recycle Bin on all drives.".into(),
            opt_in: true,
            selected: false,
            paths: Vec::new(),
            is_recycle_bin: true,
            reclaimable_bytes: 0,
            file_count: 0,
        });
    }

    #[cfg(not(target_os = "windows"))]
    {
        let cache = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("/tmp"));
        cats.push(CleanCategory {
            id: "cache".into(),
            name: "User App Cache".into(),
            description: "~/.cache thumbnails, pip/npm/cargo caches.".into(),
            opt_in: true,
            selected: false,
            paths: vec![cache],
            is_recycle_bin: false,
            reclaimable_bytes: 0,
            file_count: 0,
        });
    }

    cats
}

pub fn scan_caches(categories: &mut [CleanCategory]) {
    for cat in categories.iter_mut() {
        cat.reclaimable_bytes = 0;
        cat.file_count = 0;
        if cat.is_recycle_bin {
            #[cfg(target_os = "windows")]
            {
                let (bytes, count) = query_recycle_bin_size();
                cat.reclaimable_bytes = bytes;
                cat.file_count = count;
            }
            continue;
        }
        let mut total = 0u64;
        let mut files = 0usize;
        for p in &cat.paths {
            if !p.exists() {
                continue;
            }
            for entry in WalkDir::new(p).follow_links(false).into_iter().flatten() {
                if entry.file_type().is_file() {
                    if let Ok(meta) = entry.metadata() {
                        total = total.saturating_add(meta.len());
                        files += 1;
                    }
                }
            }
        }
        cat.reclaimable_bytes = total;
        cat.file_count = files;
    }
}

pub fn clean_selected(categories: &mut [CleanCategory], selected_ids: &[String]) -> CleanResult {
    let mut freed = 0u64;
    let mut deleted = 0usize;
    let mut skipped = 0usize;

    for cat in categories.iter_mut() {
        if !selected_ids.contains(&cat.id) {
            continue;
        }
        if cat.is_recycle_bin {
            #[cfg(target_os = "windows")]
            {
                if empty_recycle_bin() {
                    freed = freed.saturating_add(cat.reclaimable_bytes);
                    deleted += cat.file_count;
                    cat.reclaimable_bytes = 0;
                    cat.file_count = 0;
                }
            }
            continue;
        }

        for root in &cat.paths {
            if !root.exists() {
                continue;
            }
            // Walk depth-first deleting files first
            for entry in WalkDir::new(root)
                .follow_links(false)
                .contents_first(true)
                .into_iter()
                .flatten()
            {
                if entry.path() == root.as_path() {
                    continue;
                }
                if entry.file_type().is_file() {
                    let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    match fs::remove_file(entry.path()) {
                        Ok(_) => {
                            freed = freed.saturating_add(len);
                            deleted += 1;
                        }
                        Err(_) => {
                            skipped += 1;
                        }
                    }
                } else if entry.file_type().is_dir() {
                    let _ = fs::remove_dir(entry.path());
                }
            }
        }
    }

    // Re-scan remaining sizes
    scan_caches(categories);

    let mb = freed as f64 / (1024.0 * 1024.0);
    let summary = if mb >= 1024.0 {
        format!(
            "Cleaned {:.2} GB ({deleted} files, {skipped} locked/skipped)",
            mb / 1024.0
        )
    } else {
        format!("Cleaned {:.1} MB ({deleted} files, {skipped} locked/skipped)", mb)
    };

    CleanResult {
        freed_bytes: freed,
        deleted_files: deleted,
        skipped_locked: skipped,
        summary,
    }
}

pub fn scan_top_space_hogs(min_mb: u64) -> Vec<SpaceHog> {
    let min_bytes = min_mb * 1024 * 1024;
    let mut roots = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        roots.push(("AppData\\Local", local));
    }
    if let Some(roaming) = dirs::config_dir() {
        roots.push(("AppData\\Roaming", roaming));
    }
    if let Some(dl) = dirs::download_dir() {
        roots.push(("Downloads", dl));
    }

    let mut hogs = Vec::new();
    for (prefix, root) in roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let size = dir_size_capped(&p, 60_000);
            if size >= min_bytes {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                hogs.push(SpaceHog {
                    path: p,
                    label: format!("{prefix}\\{name}"),
                    size_bytes: size,
                });
            }
        }
    }
    hogs.sort_by(|a, b| b.size_bytes.cmp(&a.size_bytes));
    hogs.truncate(20);
    hogs
}

fn dir_size_capped(path: &Path, max_entries: usize) -> u64 {
    let mut total = 0u64;
    for (i, entry) in WalkDir::new(path).follow_links(false).into_iter().flatten().enumerate() {
        if i >= max_entries {
            break;
        }
        if entry.file_type().is_file() {
            if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        }
    }
    total
}

#[cfg(target_os = "windows")]
fn query_recycle_bin_size() -> (u64, usize) {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};
    unsafe {
        let mut info: SHQUERYRBINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
        if SHQueryRecycleBinW(std::ptr::null(), &mut info) == 0 {
            return (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as usize);
        }
    }
    (0, 0)
}

#[cfg(target_os = "windows")]
fn empty_recycle_bin() -> bool {
    use windows_sys::Win32::UI::Shell::{
        SHEmptyRecycleBinW, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    };
    unsafe {
        SHEmptyRecycleBinW(
            std::ptr::null_mut(),
            std::ptr::null(),
            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
        ) == 0
    }
}

pub fn open_folder_in_explorer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer.exe")
            .arg(path)
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}
