use std::collections::VecDeque;
use sysinfo::{Components, ProcessesToUpdate, System};

const HISTORY_LEN: usize = 60;

#[derive(Debug, Clone)]
pub struct ProcEntry {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_mb: f32,
}

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub cpu_pct: f32,
    pub cpu_mhz: u64,
    pub cpu_temp_c: Option<f32>,
    pub mem_used_gb: f32,
    pub mem_total_gb: f32,
    pub swap_used_gb: f32,
    pub swap_total_gb: f32,
    pub top_procs: Vec<ProcEntry>,
    pub detected_games: Vec<ProcEntry>,
    pub detected_bloat: Vec<ProcEntry>,
}

pub struct SystemMonitor {
    sys: System,
    components: Components,
    pub cpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub snapshot: TelemetrySnapshot,
}

impl SystemMonitor {
    pub fn new() -> Self {
        let mut sys = System::new_all();
        sys.refresh_all();
        let components = Components::new_with_refreshed_list();
        let mut cpu_history = VecDeque::with_capacity(HISTORY_LEN);
        let mut ram_history = VecDeque::with_capacity(HISTORY_LEN);
        for _ in 0..HISTORY_LEN {
            cpu_history.push_back(0.0);
            ram_history.push_back(0.0);
        }
        let snapshot = TelemetrySnapshot {
            cpu_pct: 0.0,
            cpu_mhz: 0,
            cpu_temp_c: None,
            mem_used_gb: 0.0,
            mem_total_gb: 1.0,
            swap_used_gb: 0.0,
            swap_total_gb: 0.0,
            top_procs: Vec::new(),
            detected_games: Vec::new(),
            detected_bloat: Vec::new(),
        };
        let mut mon = Self {
            sys,
            components,
            cpu_history,
            ram_history,
            snapshot,
        };
        mon.refresh(&[], &[]);
        mon
    }

    pub fn refresh(&mut self, game_watchlist: &[String], bloat_watchlist: &[String]) {
        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        self.sys.refresh_processes(ProcessesToUpdate::All, true);
        self.components.refresh(true);

        let cpu_pct = self.sys.global_cpu_usage();
        let cpus = self.sys.cpus();
        let cpu_mhz = if cpus.is_empty() {
            0
        } else {
            cpus.iter().map(|c| c.frequency()).sum::<u64>() / (cpus.len() as u64)
        };

        let cpu_temp_c = self.read_cpu_temp();

        let bytes_to_gb = 1024.0 * 1024.0 * 1024.0;
        let mem_used_gb = self.sys.used_memory() as f32 / bytes_to_gb;
        let mem_total_gb = (self.sys.total_memory() as f32 / bytes_to_gb).max(0.1);
        let swap_used_gb = self.sys.used_swap() as f32 / bytes_to_gb;
        let swap_total_gb = self.sys.total_swap() as f32 / bytes_to_gb;

        let ram_pct = (mem_used_gb / mem_total_gb) * 100.0;
        if self.cpu_history.len() >= HISTORY_LEN {
            self.cpu_history.pop_front();
        }
        self.cpu_history.push_back(cpu_pct.clamp(0.0, 100.0));

        if self.ram_history.len() >= HISTORY_LEN {
            self.ram_history.pop_front();
        }
        self.ram_history.push_back(ram_pct.clamp(0.0, 100.0));

        let game_needles: Vec<String> = game_watchlist
            .iter()
            .map(|s| s.trim().to_lowercase().trim_end_matches(".exe").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let bloat_needles: Vec<String> = bloat_watchlist
            .iter()
            .map(|s| s.trim().to_lowercase().trim_end_matches(".exe").to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let self_pid = std::process::id();
        let mut all_procs = Vec::new();
        let mut detected_games = Vec::new();
        let mut detected_bloat = Vec::new();

        for (pid, proc_) in self.sys.processes() {
            let pid_u32 = pid.as_u32();
            if pid_u32 == self_pid {
                continue;
            }
            let name = proc_.name().to_string_lossy().to_string();
            let norm = name.to_lowercase();
            let norm_no_exe = norm.trim_end_matches(".exe");
            let entry = ProcEntry {
                pid: pid_u32,
                name,
                cpu_pct: proc_.cpu_usage(),
                mem_mb: proc_.memory() as f32 / (1024.0 * 1024.0),
            };

            if game_needles.iter().any(|g| norm_no_exe == g || norm_no_exe.contains(g)) {
                detected_games.push(entry.clone());
            } else if bloat_needles.iter().any(|b| norm_no_exe == b || norm_no_exe.contains(b)) {
                detected_bloat.push(entry.clone());
            }

            if entry.mem_mb > 30.0 || entry.cpu_pct > 1.0 {
                all_procs.push(entry);
            }
        }

        all_procs.sort_by(|a, b| {
            b.mem_mb
                .partial_cmp(&a.mem_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        all_procs.truncate(14);

        self.snapshot = TelemetrySnapshot {
            cpu_pct,
            cpu_mhz,
            cpu_temp_c,
            mem_used_gb,
            mem_total_gb,
            swap_used_gb,
            swap_total_gb,
            top_procs: all_procs,
            detected_games,
            detected_bloat,
        };
    }

    fn read_cpu_temp(&self) -> Option<f32> {
        // Prefer coretemp Package id 0 / Tctl / CPU sensor
        let mut fallback: Option<f32> = None;
        for comp in self.components.iter() {
            let Some(temp) = comp.temperature() else {
                continue;
            };
            if temp <= 0.0 || temp > 125.0 {
                continue;
            }
            let lbl = comp.label().to_lowercase();
            if lbl.contains("package") || lbl.contains("tctl") || lbl.contains("tdie") {
                return Some(temp);
            }
            if lbl.contains("core") || lbl.contains("cpu") {
                fallback = Some(fallback.map_or(temp, |prev| prev.max(temp)));
            }
        }
        fallback
    }
}
