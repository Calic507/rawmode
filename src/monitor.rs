use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use sysinfo::{Components, ProcessesToUpdate, System};

use crate::gpu::GpuTelemetry;
use crate::platform::is_protected_process;

pub const HISTORY_LEN: usize = 60;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ProcEntry {
    pub pid: u32,
    pub name: String,
    pub cpu_pct: f32,
    pub mem_mb: f32,
    pub exe_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct GroupedProcess {
    pub key: String,
    pub display_name: String,
    pub pids: Vec<u32>,
    pub count: usize,
    pub total_cpu_pct: f32,
    pub total_mem_mb: f32,
    pub exe_path: Option<PathBuf>,
    pub is_protected: bool,
    pub is_bloat: bool,
    pub is_game: bool,
}

#[derive(Debug, Clone)]
pub enum BottleneckState {
    Idle,
    Balanced,
    CpuBound { cpu_pct: f32, gpu_pct: f32 },
    GpuBound { cpu_pct: f32, gpu_pct: f32 },
    RamPressure { ram_pct: f32, comp_mb: f32 },
}

impl BottleneckState {
    pub fn label(&self) -> &'static str {
        match self {
            BottleneckState::Idle => "IDLE",
            BottleneckState::Balanced => "BALANCED",
            BottleneckState::CpuBound { .. } => "CPU-BOUND",
            BottleneckState::GpuBound { .. } => "GPU-BOUND",
            BottleneckState::RamPressure { .. } => "RAM PRESSURE",
        }
    }

    pub fn description(&self) -> String {
        match self {
            BottleneckState::Idle => "System lightly loaded — plenty of headroom".into(),
            BottleneckState::Balanced => "CPU & GPU working smoothly in balance".into(),
            BottleneckState::CpuBound { cpu_pct, gpu_pct } => format!(
                "CPU at {cpu_pct:.0}% while GPU at {gpu_pct:.0}% — trim background apps to free CPU headroom"
            ),
            BottleneckState::GpuBound { cpu_pct, gpu_pct } => format!(
                "GPU at {gpu_pct:.0}% (CPU {cpu_pct:.0}%) — optimal for max visual fidelity"
            ),
            BottleneckState::RamPressure { ram_pct, comp_mb } => format!(
                "RAM at {ram_pct:.0}% ({comp_mb:.0} MB compressed) — close heavy browser tabs"
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub cpu_pct: f32,
    pub cpu_base_mhz: u64,
    pub cpu_effective_mhz: u64,
    pub cpu_temp_c: Option<f32>,
    pub gpu: GpuTelemetry,
    pub mem_used_gb: f32,
    pub mem_free_gb: f32,
    pub mem_total_gb: f32,
    pub mem_compression_mb: f32,
    pub swap_used_gb: f32,
    pub swap_total_gb: f32,
    pub bottleneck: BottleneckState,
    pub cpu_history: VecDeque<f32>,
    pub gpu_history: VecDeque<f32>,
    pub ram_history: VecDeque<f32>,
    pub top_procs: Vec<ProcEntry>,
    pub grouped_procs: Vec<GroupedProcess>,
    pub detected_games: Vec<ProcEntry>,
    pub detected_bloat: Vec<ProcEntry>,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        let mut cpu_history = VecDeque::with_capacity(HISTORY_LEN);
        let mut gpu_history = VecDeque::with_capacity(HISTORY_LEN);
        let mut ram_history = VecDeque::with_capacity(HISTORY_LEN);
        for _ in 0..HISTORY_LEN {
            cpu_history.push_back(0.0);
            gpu_history.push_back(0.0);
            ram_history.push_back(0.0);
        }
        Self {
            cpu_pct: 0.0,
            cpu_base_mhz: 0,
            cpu_effective_mhz: 0,
            cpu_temp_c: None,
            gpu: GpuTelemetry::default(),
            mem_used_gb: 0.0,
            mem_free_gb: 0.0,
            mem_total_gb: 1.0,
            mem_compression_mb: 0.0,
            swap_used_gb: 0.0,
            swap_total_gb: 0.0,
            bottleneck: BottleneckState::Idle,
            cpu_history,
            gpu_history,
            ram_history,
            top_procs: Vec::new(),
            grouped_procs: Vec::new(),
            detected_games: Vec::new(),
            detected_bloat: Vec::new(),
        }
    }
}

#[cfg(target_os = "windows")]
struct WinPdh {
    query: isize,
    cpu_perf_counter: isize,
    mem_comp_counter: isize,
    primed: bool,
}

#[cfg(target_os = "windows")]
impl WinPdh {
    fn new() -> Option<Self> {
        use windows_sys::Win32::System::Performance::{
            PdhAddEnglishCounterW, PdhCollectQueryData, PdhOpenQueryW,
        };
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        unsafe {
            let mut query: isize = 0;
            if PdhOpenQueryW(std::ptr::null(), 0, &mut query) != 0 || query == 0 {
                return None;
            }
            let mut cpu_counter: isize = 0;
            let cpu_path = wide(r"\Processor Information(_Total)\% Processor Performance");
            let _ = PdhAddEnglishCounterW(query, cpu_path.as_ptr(), 0, &mut cpu_counter);

            let mut mem_counter: isize = 0;
            let mem_path = wide(r"\Process(Memory Compression)\Working Set - Private");
            let _ = PdhAddEnglishCounterW(query, mem_path.as_ptr(), 0, &mut mem_counter);

            let _ = PdhCollectQueryData(query);
            Some(Self {
                query,
                cpu_perf_counter: cpu_counter,
                mem_comp_counter: mem_counter,
                primed: true,
            })
        }
    }

    /// Returns (cpu_perf_pct_multiplier, memory_compression_mb).
    fn sample(&mut self) -> (Option<f64>, f32) {
        use windows_sys::Win32::System::Performance::{
            PdhCollectQueryData, PdhGetFormattedCounterValue, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
        };
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return (None, 0.0);
            }
            if !self.primed {
                self.primed = true;
                return (None, 0.0);
            }

            let mut cpu_perf = None;
            if self.cpu_perf_counter != 0 {
                let mut val: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
                if PdhGetFormattedCounterValue(
                    self.cpu_perf_counter,
                    PDH_FMT_DOUBLE,
                    std::ptr::null_mut(),
                    &mut val,
                ) == 0
                {
                    let pct = val.Anonymous.doubleValue;
                    if pct > 10.0 && pct < 300.0 {
                        cpu_perf = Some(pct);
                    }
                }
            }

            let mut comp_mb = 0.0f32;
            if self.mem_comp_counter != 0 {
                let mut val: PDH_FMT_COUNTERVALUE = std::mem::zeroed();
                if PdhGetFormattedCounterValue(
                    self.mem_comp_counter,
                    PDH_FMT_DOUBLE,
                    std::ptr::null_mut(),
                    &mut val,
                ) == 0
                {
                    let bytes = val.Anonymous.doubleValue;
                    if bytes >= 0.0 {
                        comp_mb = (bytes / (1024.0 * 1024.0)) as f32;
                    }
                }
            }

            (cpu_perf, comp_mb)
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for WinPdh {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Performance::PdhCloseQuery;
        unsafe {
            if self.query != 0 {
                PdhCloseQuery(self.query);
            }
        }
    }
}

pub struct SystemMonitor {
    sys: System,
    components: Components,
    #[cfg(target_os = "windows")]
    pdh: Option<WinPdh>,
    pub snapshot: TelemetrySnapshot,
}

impl SystemMonitor {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_all();
        sys.refresh_memory();
        let components = Components::new_with_refreshed_list();
        Self {
            sys,
            components,
            #[cfg(target_os = "windows")]
            pdh: WinPdh::new(),
            snapshot: TelemetrySnapshot::default(),
        }
    }

    /// Lightweight process-only check for idle tray auto-game detection.
    pub fn quick_scan_games(&mut self, game_watchlist: &[String]) -> Vec<ProcEntry> {
        self.sys.refresh_processes(ProcessesToUpdate::All, true);
        let needles: Vec<String> = game_watchlist
            .iter()
            .map(|s| s.trim().to_lowercase().trim_end_matches(".exe").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let self_pid = std::process::id();
        let mut games = Vec::new();
        for (pid, p) in self.sys.processes() {
            let pid_u32 = pid.as_u32();
            if pid_u32 == self_pid {
                continue;
            }
            let name = p.name().to_string_lossy().to_string();
            let norm = name.to_lowercase();
            let base = norm.trim_end_matches(".exe");
            if needles.iter().any(|g| base == g || base.contains(g)) {
                games.push(ProcEntry {
                    pid: pid_u32,
                    name,
                    cpu_pct: 0.0,
                    mem_mb: 0.0,
                    exe_path: p.exe().map(PathBuf::from),
                });
            }
        }
        games
    }

    pub fn refresh(
        &mut self,
        game_watchlist: &[String],
        bloat_watchlist: &[String],
        stop_list: &[String],
        gpu_telemetry: GpuTelemetry,
    ) {
        self.sys.refresh_cpu_all();
        self.sys.refresh_memory();
        self.sys.refresh_processes(ProcessesToUpdate::All, true);
        self.components.refresh(true);

        let cpu_pct = self.sys.global_cpu_usage();
        let cpus = self.sys.cpus();
        let cpu_base_mhz = if cpus.is_empty() {
            0
        } else {
            cpus.iter().map(|c| c.frequency()).sum::<u64>() / (cpus.len() as u64)
        };

        #[cfg(target_os = "windows")]
        let (cpu_effective_mhz, mem_compression_mb) = {
            if let Some(ref mut pdh) = self.pdh {
                let (perf_pct, comp) = pdh.sample();
                let eff = match perf_pct {
                    Some(pct) if cpu_base_mhz > 0 => {
                        ((cpu_base_mhz as f64) * (pct / 100.0)).round() as u64
                    }
                    _ => cpu_base_mhz,
                };
                (eff, comp)
            } else {
                (cpu_base_mhz, 0.0)
            }
        };

        #[cfg(not(target_os = "windows"))]
        let (cpu_effective_mhz, mem_compression_mb) = (cpu_base_mhz, 0.0f32);

        let cpu_temp_c = self.read_cpu_temp();

        let bytes_to_gb = 1024.0 * 1024.0 * 1024.0;
        let mem_used_gb = self.sys.used_memory() as f32 / bytes_to_gb;
        let mem_total_gb = (self.sys.total_memory() as f32 / bytes_to_gb).max(0.1);
        let mem_free_gb = (mem_total_gb - mem_used_gb).max(0.0);
        let swap_used_gb = self.sys.used_swap() as f32 / bytes_to_gb;
        let swap_total_gb = self.sys.total_swap() as f32 / bytes_to_gb;
        let ram_pct = (mem_used_gb / mem_total_gb) * 100.0;

        // Roll histories
        push_history(&mut self.snapshot.cpu_history, cpu_pct.clamp(0.0, 100.0));
        push_history(
            &mut self.snapshot.gpu_history,
            if gpu_telemetry.available {
                gpu_telemetry.usage_pct.clamp(0.0, 100.0)
            } else {
                0.0
            },
        );
        push_history(&mut self.snapshot.ram_history, ram_pct.clamp(0.0, 100.0));

        // Process classification & grouping
        let game_needles = normalize_list(game_watchlist);
        let bloat_needles = normalize_list(bloat_watchlist);
        let stop_needles = normalize_list(stop_list);

        let self_pid = std::process::id();
        let mut all_procs = Vec::new();
        let mut detected_games = Vec::new();
        let mut detected_bloat = Vec::new();
        let mut groups: HashMap<String, GroupedProcess> = HashMap::new();

        for (pid, proc_) in self.sys.processes() {
            let pid_u32 = pid.as_u32();
            if pid_u32 == self_pid {
                continue;
            }
            let name = proc_.name().to_string_lossy().to_string();
            let norm = name.to_lowercase();
            let base = norm.trim_end_matches(".exe").to_string();
            let mem_mb = proc_.memory() as f32 / (1024.0 * 1024.0);
            let cpu = proc_.cpu_usage();
            let exe_path = proc_.exe().map(PathBuf::from);

            let is_game = game_needles.iter().any(|g| base == *g || base.contains(g));
            let is_bloat = !is_game
                && (bloat_needles.iter().any(|b| base == *b || base.contains(b))
                    || stop_needles.iter().any(|b| base == *b || base.contains(b)));

            let entry = ProcEntry {
                pid: pid_u32,
                name: name.clone(),
                cpu_pct: cpu,
                mem_mb,
                exe_path: exe_path.clone(),
            };

            if is_game {
                detected_games.push(entry.clone());
            } else if is_bloat {
                detected_bloat.push(entry.clone());
            }

            if mem_mb > 30.0 || cpu > 1.0 {
                all_procs.push(entry);
            }

            let g = groups.entry(base.clone()).or_insert_with(|| GroupedProcess {
                key: base.clone(),
                display_name: name.trim_end_matches(".exe").to_string(),
                pids: Vec::new(),
                count: 0,
                total_cpu_pct: 0.0,
                total_mem_mb: 0.0,
                exe_path,
                is_protected: is_protected_process(&name),
                is_bloat,
                is_game,
            });
            g.pids.push(pid_u32);
            g.count += 1;
            g.total_cpu_pct += cpu;
            g.total_mem_mb += mem_mb;
            if g.exe_path.is_none() {
                g.exe_path = proc_.exe().map(PathBuf::from);
            }
        }

        all_procs.sort_by(|a, b| {
            b.mem_mb
                .partial_cmp(&a.mem_mb)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        all_procs.truncate(20);

        let mut grouped_procs: Vec<GroupedProcess> = groups
            .into_values()
            .filter(|g| g.total_mem_mb >= 25.0 || g.total_cpu_pct >= 0.8 || g.is_bloat || g.is_game)
            .collect();
        grouped_procs.sort_by(|a, b| {
            b.is_game
                .cmp(&a.is_game)
                .then_with(|| b.is_bloat.cmp(&a.is_bloat))
                .then_with(|| {
                    b.total_mem_mb
                        .partial_cmp(&a.total_mem_mb)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        grouped_procs.truncate(35);

        // Bottleneck classification
        let gpu_pct = if gpu_telemetry.available {
            gpu_telemetry.usage_pct
        } else {
            0.0
        };
        let bottleneck = if ram_pct >= 88.0 || mem_compression_mb >= 1200.0 {
            BottleneckState::RamPressure {
                ram_pct,
                comp_mb: mem_compression_mb,
            }
        } else if cpu_pct >= 85.0 && gpu_telemetry.available && gpu_pct <= 65.0 {
            BottleneckState::CpuBound { cpu_pct, gpu_pct }
        } else if gpu_telemetry.available && gpu_pct >= 88.0 && cpu_pct <= 75.0 {
            BottleneckState::GpuBound { cpu_pct, gpu_pct }
        } else if cpu_pct < 20.0 && gpu_pct < 20.0 {
            BottleneckState::Idle
        } else {
            BottleneckState::Balanced
        };

        self.snapshot.cpu_pct = cpu_pct;
        self.snapshot.cpu_base_mhz = cpu_base_mhz;
        self.snapshot.cpu_effective_mhz = cpu_effective_mhz;
        self.snapshot.cpu_temp_c = cpu_temp_c;
        self.snapshot.gpu = gpu_telemetry;
        self.snapshot.mem_used_gb = mem_used_gb;
        self.snapshot.mem_free_gb = mem_free_gb;
        self.snapshot.mem_total_gb = mem_total_gb;
        self.snapshot.mem_compression_mb = mem_compression_mb;
        self.snapshot.swap_used_gb = swap_used_gb;
        self.snapshot.swap_total_gb = swap_total_gb;
        self.snapshot.bottleneck = bottleneck;
        self.snapshot.top_procs = all_procs;
        self.snapshot.grouped_procs = grouped_procs;
        self.snapshot.detected_games = detected_games;
        self.snapshot.detected_bloat = detected_bloat;
    }

    fn read_cpu_temp(&self) -> Option<f32> {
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

fn push_history(q: &mut VecDeque<f32>, val: f32) {
    if q.len() >= HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(val);
}

fn normalize_list(list: &[String]) -> Vec<String> {
    list.iter()
        .map(|s| s.trim().to_lowercase().trim_end_matches(".exe").to_string())
        .filter(|s| !s.is_empty())
        .collect()
}
