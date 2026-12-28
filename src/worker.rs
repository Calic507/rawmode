use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use chrono::Utc;
use crossbeam_channel::{Receiver, Sender};
use eframe::egui;

use crate::cleaner::{
    clean_selected, default_clean_categories, scan_caches, scan_top_space_hogs, CleanCategory,
    DriveInfo, SpaceHog,
};
use crate::config::AppConfig;
use crate::games::{
    cs2, dota2, is_process_running, write_autoexec_with_backup, AutoexecDiff, GameAuditReport,
    SteamDiscovery,
};
use crate::gpu::{
    builtin_gpu_presets, create_gpu_backend, GpuStaticInfo, GpuTunerBackend, GpuTuningPreset,
    GpuTuningRanges, GpuTuningValues,
};
use crate::monitor::{SystemMonitor, TelemetrySnapshot};
use crate::platform::{
    create_backend, evaluate_crash_watchdog, is_protected_process, AdminTweakManifest,
    BiosHardwareInfo, CpuTweaksState, CrashWatchdogReport, FanStatus, PlatformCapabilities,
    ProcessPriority, StartupEntry, SystemBackend, WindowsTweaksState,
};
use crate::profiles::{CustomGameProfile, ProfileId};
use crate::snapshots::{SnapshotCategory, SnapshotEntry, SnapshotPayload, SnapshotStore};

#[derive(Debug, Clone)]
pub enum WorkerCmd {
    SetUiVisible(bool),
    ActivateProfile { profile: ProfileId, launch_game: bool },
    SaveConfig(AppConfig),
    ForceRefreshAll,

    // GPU
    ApplyGpuTuning { values: GpuTuningValues, preset_label: String },
    ApplyGpuPresetByName(String),
    ResetGpuFactory,
    ApplySaferGpuProfile,
    DismissCrashWatchdog,

    // Games
    PreviewDota2Autoexec { fps_max: u32 },
    PreviewCs2Autoexec { fps_max: u32 },
    ConfirmAutoexecWrite { game_name: String, target_path: PathBuf, content: String },
    AddCustomGame(CustomGameProfile),
    RemoveCustomGame(String),

    // CPU & Windows
    SetPowerScheme(String),
    SetCpuTweak { tweak: String, enable: bool },
    ApplyAllCpuTweaks,
    SetWindowsUserTweak { tweak: String, enable: bool },
    ApplyAdminTweaks(AdminTweakManifest),
    ToggleStartupEntry { name: String, enable: bool, command: Option<String> },
    SetRunOnStartup(bool),
    SetBootAutoApply { enable: bool, preset_name: String },

    // Linux fan
    SetLinuxFanManual(u8),
    SetLinuxFanAuto,

    // Processes & Storage
    SetGroupPriority { pids: Vec<u32>, name: String, priority: ProcessPriority },
    StopGroupProcesses { pids: Vec<u32>, name: String, exe_path: Option<PathBuf> },
    RestoreStoppedApps,
    ScanCaches,
    CleanCaches(Vec<String>),
    ScanSpaceHogs,

    // Snapshots
    RestoreSnapshot(String),
    RestoreAllSnapshots,

    // Shutdown
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum ToastKind {
    Info,
    Success,
    Warn,
    Error,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    Toast {
        kind: ToastKind,
        message: String,
        undo_snapshot_id: Option<String>,
    },
    ShowAutoexecDiff(AutoexecDiff),
    GpuCurrentSynced(GpuTuningValues),
    ConfigSynced(AppConfig),
    ShowWindow,
    BusyFlag {
        task: String,
        busy: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct SharedWorkerState {
    pub os_label: String,
    pub capabilities: PlatformCapabilities,
    pub telemetry: TelemetrySnapshot,
    pub power_mode: String,
    pub fan_status: FanStatus,

    // GPU
    pub gpu_supported: bool,
    pub gpu_status_msg: String,
    pub gpu_info: GpuStaticInfo,
    pub gpu_ranges: GpuTuningRanges,
    pub gpu_current: GpuTuningValues,
    pub gpu_presets: Vec<GpuTuningPreset>,

    // Games
    pub steam: SteamDiscovery,
    pub game_audits: GameAuditReport,

    // CPU & Windows
    pub cpu_tweaks: CpuTweaksState,
    pub windows_tweaks: WindowsTweaksState,
    pub startup_entries: Vec<StartupEntry>,
    pub bios_info: BiosHardwareInfo,
    pub crash_watchdog: CrashWatchdogReport,

    // Storage & Cleaner
    pub drives: Vec<DriveInfo>,
    pub clean_categories: Vec<CleanCategory>,
    pub space_hogs: Vec<SpaceHog>,
    pub stopped_apps_count: usize,
    pub scanning_caches: bool,
    pub scanning_hogs: bool,

    // Snapshots & Logs
    pub snapshots: Vec<SnapshotEntry>,
    pub logs: VecDeque<String>,
}

pub struct WorkerHandle {
    pub shared: Arc<RwLock<SharedWorkerState>>,
    pub cmd_tx: Sender<WorkerCmd>,
    pub evt_rx: Receiver<WorkerEvent>,
}

pub fn spawn_worker(
    initial_cfg: AppConfig,
    egui_ctx: egui::Context,
    start_hidden: bool,
) -> WorkerHandle {
    let (cmd_tx, cmd_rx) = crossbeam_channel::bounded::<WorkerCmd>(64);
    let (evt_tx, evt_rx) = crossbeam_channel::bounded::<WorkerEvent>(128);

    let shared = Arc::new(RwLock::new(SharedWorkerState {
        clean_categories: default_clean_categories(),
        ..Default::default()
    }));
    let shared_clone = Arc::clone(&shared);

    let _ = std::thread::Builder::new()
        .name("rawmode-worker".into())
        .spawn(move || {
            run_worker(initial_cfg, egui_ctx, start_hidden, shared_clone, cmd_rx, evt_tx);
        });

    WorkerHandle {
        shared,
        cmd_tx,
        evt_rx,
    }
}

struct WorkerCtx {
    cfg: AppConfig,
    egui_ctx: egui::Context,
    shared: Arc<RwLock<SharedWorkerState>>,
    evt_tx: Sender<WorkerEvent>,
    monitor: SystemMonitor,
    backend: Box<dyn SystemBackend>,
    gpu: Box<dyn GpuTunerBackend>,
    snapshots: SnapshotStore,
    steam: SteamDiscovery,
    drives: Vec<DriveInfo>,
    clean_categories: Vec<CleanCategory>,
    stopped_apps: Vec<(String, PathBuf)>,
    boosted_pids: HashSet<u32>,
    throttled_pids: HashSet<u32>,
    pre_game_profile: Option<ProfileId>,
    auto_switched: bool,
    game_absent_since: Option<Instant>,
    ui_visible: bool,
}

impl WorkerCtx {
    fn log(&self, msg: impl Into<String>) {
        let s = msg.into();
        let line = format!("[{}] {s}", Utc::now().format("%H:%M:%S"));
        if let Ok(mut st) = self.shared.write() {
            st.logs.push_front(line);
            if st.logs.len() > 100 {
                st.logs.pop_back();
            }
        }
    }

    fn toast(&self, kind: ToastKind, msg: impl Into<String>, undo_id: Option<String>) {
        let s = msg.into();
        self.log(&s);
        let _ = self.evt_tx.try_send(WorkerEvent::Toast {
            kind,
            message: s,
            undo_snapshot_id: undo_id,
        });
        self.egui_ctx.request_repaint();
    }

    fn sync_snapshots(&self) {
        if let Ok(mut st) = self.shared.write() {
            st.snapshots = self.snapshots.entries().to_vec();
        }
    }

    fn sync_gpu_state(&self, current: GpuTuningValues) {
        let ranges = self.gpu.read_ranges();
        let factory = self.gpu.read_factory_defaults();
        let mut presets = builtin_gpu_presets(&factory, &ranges);
        presets.extend(self.cfg.custom_gpu_presets.clone());
        if let Ok(mut st) = self.shared.write() {
            st.gpu_supported = self.gpu.is_supported();
            st.gpu_status_msg = self.gpu.status_message().to_string();
            st.gpu_info = self.gpu.static_info().clone();
            st.gpu_ranges = ranges;
            st.gpu_current = current.clone();
            st.gpu_presets = presets;
        }
        let _ = self.evt_tx.try_send(WorkerEvent::GpuCurrentSynced(current));
    }

    fn refresh_audits(&self) {
        let dota_findings = dota2::audit_dota2(&self.steam, &self.drives);
        let cs2_findings = cs2::audit_cs2(&self.steam, &self.drives);
        let dota_ae = self
            .steam
            .dota2_autoexec_path()
            .map(|p| p.exists())
            .unwrap_or(false);
        let cs2_ae = self
            .steam
            .cs2_autoexec_path()
            .map(|p| p.exists())
            .unwrap_or(false);
        if let Ok(mut st) = self.shared.write() {
            st.steam = self.steam.clone();
            st.game_audits = GameAuditReport {
                dota2_findings: dota_findings,
                cs2_findings,
                dota2_autoexec_present: dota_ae,
                cs2_autoexec_present: cs2_ae,
            };
        }
    }

    fn disabled_startup_backup(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for e in self.snapshots.entries() {
            if e.reverted {
                continue;
            }
            if let SnapshotPayload::StartupRunEntry {
                name,
                previous_command: Some(cmd),
            } = &e.payload
            {
                if !out.iter().any(|(n, _): &(String, String)| n.eq_ignore_ascii_case(name)) {
                    out.push((name.clone(), cmd.clone()));
                }
            }
        }
        out
    }

    fn refresh_system_states(&self) {
        let cpu_tweaks = self.backend.read_cpu_tweaks();
        let win_tweaks = self.backend.read_windows_tweaks();
        let startup = self.backend.read_startup_entries(&self.disabled_startup_backup());
        let events = self.backend.query_crash_events();
        let mut watchdog = evaluate_crash_watchdog(&events, self.cfg.last_gpu_apply_utc);
        if self.cfg.crash_watchdog_tripped {
            watchdog.tripped = true;
            if watchdog.detail.is_none() {
                watchdog.detail = self.cfg.crash_watchdog_detail.clone();
            }
        }
        if let Ok(mut st) = self.shared.write() {
            st.power_mode = cpu_tweaks.active_scheme_name.clone();
            st.cpu_tweaks = cpu_tweaks;
            st.windows_tweaks = win_tweaks;
            st.startup_entries = startup;
            st.crash_watchdog = watchdog;
            st.stopped_apps_count = self.stopped_apps.len();
        }
    }

    fn tick_telemetry(&mut self) {
        let gpu_tel = self.gpu.read_telemetry();
        self.monitor.refresh(
            &self.cfg.game_watchlist,
            &self.cfg.gaming_pause_apps,
            &self.cfg.gaming_stop_apps,
            gpu_tel,
        );
        let fan_status = self.backend.read_fan_status();
        let power_mode = self.backend.read_power_mode();

        if let Ok(mut st) = self.shared.write() {
            st.telemetry = self.monitor.snapshot.clone();
            st.fan_status = fan_status;
            st.power_mode = power_mode;
            st.stopped_apps_count = self.stopped_apps.len();
        }

        self.check_auto_game_switch();

        if self.ui_visible {
            self.egui_ctx.request_repaint();
        }
    }

    fn check_auto_game_switch(&mut self) {
        if !self.cfg.auto_detect_games {
            return;
        }
        let games = self.monitor.snapshot.detected_games.clone();
        if let Some(game) = games.first() {
            self.game_absent_since = None;
            let norm = game.name.to_lowercase();
            let target = if norm.contains("dota2") {
                ProfileId::Dota2
            } else if norm.contains("cs2") {
                ProfileId::Cs2
            } else if let Some(cg) = self.cfg.custom_games.iter().find(|c| {
                let exe = c.exe_name.to_lowercase();
                norm.contains(exe.trim_end_matches(".exe"))
            }) {
                ProfileId::Custom(cg.name.clone())
            } else {
                ProfileId::RawGaming
            };

            if !self.cfg.active_profile.is_gaming() {
                self.pre_game_profile = Some(self.cfg.active_profile.clone());
                self.auto_switched = true;
                self.log(format!("Auto-detected '{}' -> activating {}", game.name, target.display_name()));
                self.activate_profile(target, false);
            } else {
                self.boost_running_games();
            }
        } else if self.auto_switched {
            let debounce = Duration::from_secs(self.cfg.auto_switch_debounce_secs.max(2));
            match self.game_absent_since {
                None => {
                    self.game_absent_since = Some(Instant::now());
                }
                Some(since) if since.elapsed() >= debounce => {
                    self.auto_switched = false;
                    self.game_absent_since = None;
                    let prev = self.pre_game_profile.take().unwrap_or(ProfileId::DevWork);
                    self.log(format!("Game exited -> restoring {}", prev.display_name()));
                    self.activate_profile(prev, false);
                }
                _ => {}
            }
        }
    }

    fn boost_running_games(&mut self) {
        for g in self.monitor.snapshot.detected_games.clone() {
            if self.boosted_pids.insert(g.pid) {
                if let Ok(m) = self.backend.set_process_priority(g.pid, ProcessPriority::High) {
                    self.log(format!("Boosted {} ({m})", g.name));
                }
            }
        }
    }

    fn restore_priorities(&mut self) {
        for pid in self.boosted_pids.drain() {
            let _ = self.backend.set_process_priority(pid, ProcessPriority::Normal);
        }
        for pid in self.throttled_pids.drain() {
            let _ = self.backend.set_process_priority(pid, ProcessPriority::Normal);
        }
    }

    fn apply_gpu_preset_by_name(&mut self, name: &str) {
        if !self.gpu.is_supported() {
            return;
        }
        if name.to_lowercase().contains("stock") || name.to_lowercase().contains("factory") {
            let _ = self.reset_gpu_factory_internal();
            return;
        }
        let presets = if let Ok(st) = self.shared.read() {
            st.gpu_presets.clone()
        } else {
            Vec::new()
        };
        if let Some(p) = presets.iter().find(|p| p.name.eq_ignore_ascii_case(name)) {
            let vals = p.values.clone();
            let _ = self.apply_gpu_values_internal(&vals, &p.name);
        } else {
            self.toast(
                ToastKind::Warn,
                format!("GPU preset '{name}' not found"),
                None,
            );
        }
    }

    fn apply_gpu_values_internal(&mut self, vals: &GpuTuningValues, label: &str) -> Result<(), String> {
        let prev = self.gpu.read_current().ok();
        if let Some(ref cur) = prev {
            if cur.core_min_mhz == vals.core_min_mhz
                && cur.core_max_mhz == vals.core_max_mhz
                && cur.voltage_mv == vals.voltage_mv
                && cur.vram_max_mhz == vals.vram_max_mhz
                && cur.mem_timing == vals.mem_timing
                && cur.power_limit_pct == vals.power_limit_pct
                && cur.zero_rpm == vals.zero_rpm
                && cur.fan_points == vals.fan_points
            {
                self.toast(
                    ToastKind::Info,
                    format!("GPU already tuned to '{label}' ({}-{} MHz, {} mV)", cur.core_min_mhz, cur.core_max_mhz, cur.voltage_mv),
                    None,
                );
                return Ok(());
            }
        }
        match self.gpu.apply_tuning(vals) {
            Ok(readback) => {
                self.cfg.last_gpu_apply_utc = Some(Utc::now());
                let _ = self.cfg.save();
                let snap_id = prev.map(|p| {
                    self.snapshots.record(
                        SnapshotCategory::GpuTuning,
                        format!("GPU Tuning: {label}"),
                        format!("{}-{} MHz, {} mV, {}%", p.core_min_mhz, p.core_max_mhz, p.voltage_mv, p.power_limit_pct),
                        format!("{}-{} MHz, {} mV, {}%", readback.core_min_mhz, readback.core_max_mhz, readback.voltage_mv, readback.power_limit_pct),
                        SnapshotPayload::GpuTuningState { previous: p },
                    )
                });
                self.sync_snapshots();
                self.sync_gpu_state(readback);
                self.toast(ToastKind::Success, format!("GPU preset '{label}' applied (ADLX_OK)"), snap_id);
                Ok(())
            }
            Err(e) => {
                self.toast(ToastKind::Error, format!("GPU apply failed: {e}"), None);
                Err(e)
            }
        }
    }

    fn reset_gpu_factory_internal(&mut self) -> Result<(), String> {
        let prev = self.gpu.read_current().ok();
        match self.gpu.reset_to_factory() {
            Ok(readback) => {
                let snap_id = prev.map(|p| {
                    self.snapshots.record(
                        SnapshotCategory::GpuTuning,
                        "GPU Reset to Factory",
                        format!("{}-{} MHz, {} mV", p.core_min_mhz, p.core_max_mhz, p.voltage_mv),
                        "Factory Default",
                        SnapshotPayload::GpuTuningState { previous: p },
                    )
                });
                self.sync_snapshots();
                self.sync_gpu_state(readback);
                self.toast(ToastKind::Info, "GPU reset to Factory Default (ADLX_OK)", snap_id);
                Ok(())
            }
            Err(e) => {
                self.toast(ToastKind::Error, format!("GPU reset failed: {e}"), None);
                Err(e)
            }
        }
    }

    fn activate_profile(&mut self, profile: ProfileId, launch_game: bool) {
        let prev_power = self.backend.read_cpu_tweaks();
        self.cfg.active_profile = profile.clone();
        let _ = self.cfg.save();
        let _ = self.evt_tx.try_send(WorkerEvent::ConfigSynced(self.cfg.clone()));

        let logs = self.backend.apply_profile(&profile, &self.cfg);
        for l in logs {
            self.log(l);
        }

        let after_power = self.backend.read_cpu_tweaks();
        if prev_power.active_scheme_guid != after_power.active_scheme_guid && !prev_power.active_scheme_guid.is_empty() {
            self.snapshots.record(
                SnapshotCategory::PowerPlan,
                format!("Mode -> {}", profile.short_name()),
                prev_power.active_scheme_name,
                after_power.active_scheme_name,
                SnapshotPayload::PowerScheme {
                    previous_guid: prev_power.active_scheme_guid,
                    previous_name: "".into(),
                },
            );
            self.sync_snapshots();
        }

        match &profile {
            ProfileId::Dota2 => {
                if let Some(exe) = self.steam.dota2_exe() {
                    let _ = self.backend.set_game_gpu_preference(&exe.to_string_lossy());
                }
                self.apply_gpu_preset_by_name(&self.cfg.dota2_gpu_preset.clone());
                self.stop_configured_apps(&self.cfg.gaming_stop_apps.clone());
                self.boost_running_games();
                if launch_game || self.cfg.dota2_launch_on_activate {
                    open_steam_url("steam://rungameid/570");
                }
            }
            ProfileId::Cs2 => {
                if let Some(exe) = self.steam.cs2_exe() {
                    let _ = self.backend.set_game_gpu_preference(&exe.to_string_lossy());
                }
                self.apply_gpu_preset_by_name(&self.cfg.cs2_gpu_preset.clone());
                self.stop_configured_apps(&self.cfg.gaming_stop_apps.clone());
                self.boost_running_games();
                if launch_game || self.cfg.cs2_launch_on_activate {
                    open_steam_url("steam://rungameid/730");
                }
            }
            ProfileId::AaaMax => {
                self.apply_gpu_preset_by_name(&self.cfg.aaa_gpu_preset.clone());
                self.stop_configured_apps(&self.cfg.gaming_stop_apps.clone());
                self.boost_running_games();
            }
            ProfileId::RawGaming => {
                self.boost_running_games();
                for b in self.monitor.snapshot.detected_bloat.clone() {
                    if self.throttled_pids.insert(b.pid) {
                        let _ = self
                            .backend
                            .set_process_priority(b.pid, ProcessPriority::BelowNormal);
                    }
                }
            }
            ProfileId::Custom(cname) => {
                if let Some(cg) = self.cfg.custom_games.iter().find(|c| c.name == *cname).cloned() {
                    self.apply_gpu_preset_by_name(&cg.gpu_preset);
                    if !cg.stop_apps.is_empty() {
                        self.stop_configured_apps(&cg.stop_apps);
                    }
                    if cg.high_priority {
                        self.boost_running_games();
                    }
                }
            }
            ProfileId::DevWork => {
                self.restore_priorities();
                if self.cfg.relaunch_stopped_apps_on_exit && !self.stopped_apps.is_empty() {
                    self.restore_stopped_apps();
                }
            }
            ProfileId::QuietChill => {
                self.restore_priorities();
                if self.gpu.is_supported() {
                    self.apply_gpu_preset_by_name("Quiet Undervolt");
                }
            }
        }

        self.refresh_system_states();
        self.toast(
            ToastKind::Success,
            format!("Activated {}", profile.display_name()),
            None,
        );
    }

    fn stop_configured_apps(&mut self, names: &[String]) {
        let needles: Vec<String> = names
            .iter()
            .map(|s| s.trim().to_lowercase().trim_end_matches(".exe").to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let groups = self.monitor.snapshot.grouped_procs.clone();
        let mut stopped_count = 0usize;
        for g in groups {
            if g.is_protected || g.is_game {
                continue;
            }
            if needles.iter().any(|n| g.key == *n || g.key.contains(n)) {
                for pid in &g.pids {
                    if self.backend.kill_process(*pid).is_ok() {
                        stopped_count += 1;
                    }
                }
                if let Some(ref exe) = g.exe_path {
                    if !self.stopped_apps.iter().any(|(_, p)| p == exe) {
                        self.stopped_apps.push((g.display_name.clone(), exe.clone()));
                    }
                }
            }
        }
        if stopped_count > 0 {
            self.log(format!("Stopped {stopped_count} background process(es)"));
        }
    }

    fn restore_stopped_apps(&mut self) {
        let items: Vec<(String, PathBuf)> = self.stopped_apps.drain(..).collect();
        let mut relaunched = 0usize;
        for (_name, path) in items {
            if self.backend.relaunch_exe(&path).is_ok() {
                relaunched += 1;
            }
        }
        if relaunched > 0 {
            self.toast(
                ToastKind::Info,
                format!("Relaunched {relaunched} stopped app(s)"),
                None,
            );
        }
    }

    fn handle_cmd(&mut self, cmd: WorkerCmd) -> bool {
        match cmd {
            WorkerCmd::Shutdown => {
                self.restore_priorities();
                self.backend.cleanup_on_exit();
                return true;
            }
            WorkerCmd::SetUiVisible(vis) => {
                self.ui_visible = vis;
                if vis {
                    self.tick_telemetry();
                }
            }
            WorkerCmd::ActivateProfile { profile, launch_game } => {
                self.auto_switched = false;
                self.activate_profile(profile, launch_game);
            }
            WorkerCmd::SaveConfig(new_cfg) => {
                self.cfg = new_cfg;
                let _ = self.cfg.save();
            }
            WorkerCmd::ForceRefreshAll => {
                self.steam = SteamDiscovery::discover();
                let (bios, drives) = self.backend.query_bios_and_drives();
                self.drives = drives.clone();
                if let Ok(mut st) = self.shared.write() {
                    st.bios_info = bios;
                    st.drives = drives;
                }
                self.refresh_audits();
                self.refresh_system_states();
                if let Ok(cur) = self.gpu.read_current() {
                    self.sync_gpu_state(cur);
                }
                self.tick_telemetry();
            }
            WorkerCmd::ApplyGpuTuning { values, preset_label } => {
                let _ = self.apply_gpu_values_internal(&values, &preset_label);
            }
            WorkerCmd::ApplyGpuPresetByName(name) => {
                self.apply_gpu_preset_by_name(&name);
            }
            WorkerCmd::ResetGpuFactory => {
                let _ = self.reset_gpu_factory_internal();
            }
            WorkerCmd::ApplySaferGpuProfile => {
                if let Ok(mut cur) = self.gpu.read_current() {
                    let ranges = self.gpu.read_ranges();
                    cur.voltage_mv = ranges.voltage_mv.clamp_snap(cur.voltage_mv + 20);
                    if self.apply_gpu_values_internal(&cur, "Safer (+20 mV)").is_ok() {
                        self.cfg.crash_watchdog_tripped = false;
                        self.cfg.crash_watchdog_detail = None;
                        let _ = self.cfg.save();
                        self.refresh_system_states();
                    }
                }
            }
            WorkerCmd::DismissCrashWatchdog => {
                self.cfg.crash_watchdog_tripped = false;
                self.cfg.crash_watchdog_detail = None;
                self.cfg.last_gpu_apply_utc = None;
                let _ = self.cfg.save();
                self.refresh_system_states();
            }
            WorkerCmd::PreviewDota2Autoexec { fps_max } => {
                let running = is_process_running("dota2");
                match dota2::preview_diff(&self.steam, fps_max, running) {
                    Ok(diff) => {
                        let _ = self.evt_tx.try_send(WorkerEvent::ShowAutoexecDiff(diff));
                        self.egui_ctx.request_repaint();
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::PreviewCs2Autoexec { fps_max } => {
                let running = is_process_running("cs2");
                match cs2::preview_diff(&self.steam, fps_max, running) {
                    Ok(diff) => {
                        let _ = self.evt_tx.try_send(WorkerEvent::ShowAutoexecDiff(diff));
                        self.egui_ctx.request_repaint();
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::ConfirmAutoexecWrite {
                game_name,
                target_path,
                content,
            } => match write_autoexec_with_backup(&target_path, &content) {
                Ok((existed, bak)) => {
                    let snap_id = self.snapshots.record(
                        SnapshotCategory::GameConfig,
                        format!("{game_name} autoexec.cfg"),
                        if existed { "Previous autoexec.cfg" } else { "Did not exist" },
                        "Optimized RawMode v2.0 config",
                        SnapshotPayload::FileBackup {
                            target_path: target_path.to_string_lossy().to_string(),
                            backup_path: bak.map(|p| p.to_string_lossy().to_string()),
                            existed_before: existed,
                        },
                    );
                    self.sync_snapshots();
                    self.refresh_audits();
                    self.toast(
                        ToastKind::Success,
                        format!("Saved {game_name} autoexec.cfg (.bak created)"),
                        Some(snap_id),
                    );
                }
                Err(e) => self.toast(ToastKind::Error, e, None),
            },
            WorkerCmd::AddCustomGame(cg) => {
                let exe_norm = cg.exe_name.trim().to_lowercase().trim_end_matches(".exe").to_string();
                if !self.cfg.game_watchlist.contains(&exe_norm) {
                    self.cfg.game_watchlist.push(exe_norm);
                }
                self.cfg.custom_games.push(cg.clone());
                let _ = self.cfg.save();
                let _ = self.evt_tx.try_send(WorkerEvent::ConfigSynced(self.cfg.clone()));
                self.toast(ToastKind::Success, format!("Added custom game '{}'", cg.name), None);
            }
            WorkerCmd::RemoveCustomGame(id) => {
                self.cfg.custom_games.retain(|c| c.id != id);
                let _ = self.cfg.save();
                let _ = self.evt_tx.try_send(WorkerEvent::ConfigSynced(self.cfg.clone()));
                self.toast(ToastKind::Info, "Removed custom game profile", None);
            }
            WorkerCmd::SetPowerScheme(guid) => {
                let prev = self.backend.read_cpu_tweaks();
                match self.backend.set_power_scheme(&guid) {
                    Ok(m) => {
                        let snap_id = self.snapshots.record(
                            SnapshotCategory::PowerPlan,
                            "Power Plan Changed",
                            prev.active_scheme_name,
                            m.clone(),
                            SnapshotPayload::PowerScheme {
                                previous_guid: prev.active_scheme_guid,
                                previous_name: "".into(),
                            },
                        );
                        self.sync_snapshots();
                        self.refresh_system_states();
                        self.toast(ToastKind::Success, m, Some(snap_id));
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::SetCpuTweak { tweak, enable } => {
                match self.backend.set_cpu_tweak(&tweak, enable) {
                    Ok(m) => {
                        self.refresh_system_states();
                        self.toast(ToastKind::Success, m, None);
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::ApplyAllCpuTweaks => {
                let logs = self.backend.apply_all_cpu_tweaks();
                for l in logs {
                    self.log(l);
                }
                self.refresh_system_states();
                self.toast(
                    ToastKind::Success,
                    "Applied all competitive CPU scheduler tweaks",
                    None,
                );
            }
            WorkerCmd::SetWindowsUserTweak { tweak, enable } => {
                match self.backend.set_windows_user_tweak(&tweak, enable) {
                    Ok((msg, payload)) => {
                        let snap_id = payload.map(|p| {
                            self.snapshots.record(
                                SnapshotCategory::Registry,
                                msg.clone(),
                                if enable { "Default" } else { "Optimized" },
                                if enable { "Optimized" } else { "Default" },
                                p,
                            )
                        });
                        self.sync_snapshots();
                        self.refresh_system_states();
                        self.toast(ToastKind::Success, msg, snap_id);
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::ApplyAdminTweaks(manifest) => {
                match self.backend.launch_elevated_admin_tweaks(&manifest) {
                    Ok(m) => {
                        self.refresh_system_states();
                        self.toast(ToastKind::Success, m, None);
                    }
                    Err(e) => self.toast(ToastKind::Warn, e, None),
                }
            }
            WorkerCmd::ToggleStartupEntry { name, enable, command } => {
                match self
                    .backend
                    .toggle_startup_entry(&name, enable, command.as_deref())
                {
                    Ok(payload) => {
                        let snap_id = payload.map(|p| {
                            self.snapshots.record(
                                SnapshotCategory::StartupEntry,
                                format!("Startup: {name}"),
                                if enable { "Disabled" } else { "Enabled" },
                                if enable { "Enabled" } else { "Disabled" },
                                p,
                            )
                        });
                        self.sync_snapshots();
                        self.refresh_system_states();
                        self.toast(
                            ToastKind::Success,
                            format!(
                                "Startup '{name}' -> {}",
                                if enable { "ENABLED" } else { "DISABLED" }
                            ),
                            snap_id,
                        );
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::SetRunOnStartup(enable) => match self.backend.set_run_on_startup(enable) {
                Ok(m) => {
                    self.cfg.run_on_windows_startup = enable;
                    let _ = self.cfg.save();
                    let _ = self.evt_tx.try_send(WorkerEvent::ConfigSynced(self.cfg.clone()));
                    self.refresh_system_states();
                    self.toast(ToastKind::Success, m, None);
                }
                Err(e) => self.toast(ToastKind::Error, e, None),
            },
            WorkerCmd::SetBootAutoApply { enable, preset_name } => {
                match self.backend.register_boot_task(enable) {
                    Ok(m) => {
                        self.cfg.auto_apply_gpu_on_boot = enable;
                        self.cfg.boot_gpu_preset = preset_name;
                        let _ = self.cfg.save();
                        let _ = self.evt_tx.try_send(WorkerEvent::ConfigSynced(self.cfg.clone()));
                        self.toast(ToastKind::Success, m, None);
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::SetLinuxFanManual(pct) => {
                match self.backend.set_fan_manual(pct) {
                    Ok(m) => self.toast(ToastKind::Success, m, None),
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::SetLinuxFanAuto => match self.backend.set_fan_auto() {
                Ok(m) => self.toast(ToastKind::Info, m, None),
                Err(e) => self.toast(ToastKind::Error, e, None),
            },
            WorkerCmd::SetGroupPriority { pids, name, priority } => {
                let mut ok = 0usize;
                for pid in pids {
                    if self.backend.set_process_priority(pid, priority).is_ok() {
                        ok += 1;
                    }
                }
                self.toast(
                    if ok > 0 { ToastKind::Success } else { ToastKind::Warn },
                    format!("{name}: set {ok} process(es) -> {priority:?}"),
                    None,
                );
            }
            WorkerCmd::StopGroupProcesses { pids, name, exe_path } => {
                if is_protected_process(&name) {
                    self.toast(
                        ToastKind::Error,
                        format!("Blocked: '{name}' is a protected Windows system process."),
                        None,
                    );
                } else {
                    let mut ok = 0usize;
                    for pid in pids {
                        if self.backend.kill_process(pid).is_ok() {
                            ok += 1;
                        }
                    }
                    if ok > 0 {
                        if let Some(exe) = exe_path {
                            if !self.stopped_apps.iter().any(|(_, p)| p == &exe) {
                                self.stopped_apps.push((name.clone(), exe));
                            }
                        }
                    }
                    self.tick_telemetry();
                    self.toast(
                        if ok > 0 { ToastKind::Success } else { ToastKind::Warn },
                        format!("Stopped {ok} '{name}' process(es)"),
                        None,
                    );
                }
            }
            WorkerCmd::RestoreStoppedApps => {
                self.restore_stopped_apps();
                self.tick_telemetry();
            }
            WorkerCmd::ScanCaches => {
                if let Ok(mut st) = self.shared.write() {
                    st.scanning_caches = true;
                }
                self.egui_ctx.request_repaint();
                scan_caches(&mut self.clean_categories);
                if let Ok(mut st) = self.shared.write() {
                    st.clean_categories = self.clean_categories.clone();
                    st.scanning_caches = false;
                }
                self.toast(ToastKind::Info, "Cache scan complete", None);
            }
            WorkerCmd::CleanCaches(ids) => {
                if let Ok(mut st) = self.shared.write() {
                    st.scanning_caches = true;
                }
                self.egui_ctx.request_repaint();
                let res = clean_selected(&mut self.clean_categories, &ids);
                if let Ok(mut st) = self.shared.write() {
                    st.clean_categories = self.clean_categories.clone();
                    st.scanning_caches = false;
                }
                self.toast(ToastKind::Success, res.summary, None);
            }
            WorkerCmd::ScanSpaceHogs => {
                if let Ok(mut st) = self.shared.write() {
                    st.scanning_hogs = true;
                }
                self.egui_ctx.request_repaint();
                let hogs = scan_top_space_hogs(500);
                let count = hogs.len();
                if let Ok(mut st) = self.shared.write() {
                    st.space_hogs = hogs;
                    st.scanning_hogs = false;
                }
                self.toast(ToastKind::Info, format!("Found {count} folder(s) >= 500 MB"), None);
            }
            WorkerCmd::RestoreSnapshot(id) => {
                match self
                    .snapshots
                    .restore_snapshot(&id, self.gpu.as_mut(), self.backend.as_mut())
                {
                    Ok(m) => {
                        self.sync_snapshots();
                        self.refresh_system_states();
                        self.refresh_audits();
                        if let Ok(cur) = self.gpu.read_current() {
                            self.sync_gpu_state(cur);
                        }
                        self.toast(ToastKind::Success, format!("Undone: {m}"), None);
                    }
                    Err(e) => self.toast(ToastKind::Error, e, None),
                }
            }
            WorkerCmd::RestoreAllSnapshots => {
                let results = self
                    .snapshots
                    .restore_all_unreverted(self.gpu.as_mut(), self.backend.as_mut());
                let ok_count = results.iter().filter(|r| r.is_ok()).count();
                self.sync_snapshots();
                self.refresh_system_states();
                self.refresh_audits();
                if let Ok(cur) = self.gpu.read_current() {
                    self.sync_gpu_state(cur);
                }
                self.toast(
                    ToastKind::Success,
                    format!("Restored {ok_count}/{} snapshot(s) to pre-RawMode state", results.len()),
                    None,
                );
            }
        }
        false
    }
}

fn run_worker(
    cfg: AppConfig,
    egui_ctx: egui::Context,
    start_hidden: bool,
    shared: Arc<RwLock<SharedWorkerState>>,
    cmd_rx: Receiver<WorkerCmd>,
    evt_tx: Sender<WorkerEvent>,
) {
    let backend = create_backend();
    let gpu = create_gpu_backend();
    let snapshots = SnapshotStore::load();
    let monitor = SystemMonitor::new();
    let clean_categories = default_clean_categories();

    let mut ctx = WorkerCtx {
        cfg,
        egui_ctx,
        shared,
        evt_tx,
        monitor,
        backend,
        gpu,
        snapshots,
        steam: SteamDiscovery::default(),
        drives: Vec::new(),
        clean_categories,
        stopped_apps: Vec::new(),
        boosted_pids: HashSet::new(),
        throttled_pids: HashSet::new(),
        pre_game_profile: None,
        auto_switched: false,
        game_absent_since: None,
        ui_visible: !start_hidden,
    };

    // Fast initial metadata push
    if let Ok(mut st) = ctx.shared.write() {
        st.os_label = ctx.backend.os_label().to_string();
        st.capabilities = ctx.backend.capabilities();
        st.snapshots = ctx.snapshots.entries().to_vec();
    }
    if let Ok(cur) = ctx.gpu.read_current() {
        ctx.sync_gpu_state(cur);
    } else if let Ok(mut st) = ctx.shared.write() {
        st.gpu_supported = ctx.gpu.is_supported();
        st.gpu_status_msg = ctx.gpu.status_message().to_string();
    }
    ctx.log(format!("RawMode v2.0 ready on {}", ctx.backend.os_label()));

    // First fast telemetry sample
    if ctx.ui_visible {
        ctx.tick_telemetry();
    }

    // Async discovery (Steam, BIOS/Drives, Audits, Tweaks, Watchdog)
    ctx.steam = SteamDiscovery::discover();
    let (bios, drives) = ctx.backend.query_bios_and_drives();
    ctx.drives = drives.clone();
    if let Ok(mut st) = ctx.shared.write() {
        st.bios_info = bios;
        st.drives = drives;
    }
    ctx.refresh_audits();
    ctx.refresh_system_states();

    // Sync Windows startup registry entry if enabled in config
    if ctx.cfg.run_on_windows_startup && !ctx.backend.is_run_on_startup_enabled() {
        let _ = ctx.backend.set_run_on_startup(true);
    }

    // Auto-apply default/active mode (AAA Max by default) on startup unless Crash Watchdog tripped
    if ctx.cfg.auto_apply_mode_on_startup {
        let tripped = ctx
            .shared
            .read()
            .map(|st| st.crash_watchdog.tripped)
            .unwrap_or(false);
        if !tripped {
            let mode = ctx.cfg.active_profile.clone();
            let logs = ctx.backend.apply_profile(&mode, &ctx.cfg);
            for l in logs {
                ctx.log(l);
            }
            match &mode {
                ProfileId::AaaMax => {
                    let p = ctx.cfg.aaa_gpu_preset.clone();
                    ctx.apply_gpu_preset_by_name(&p);
                }
                ProfileId::Dota2 => {
                    let p = ctx.cfg.dota2_gpu_preset.clone();
                    ctx.apply_gpu_preset_by_name(&p);
                }
                ProfileId::Cs2 => {
                    let p = ctx.cfg.cs2_gpu_preset.clone();
                    ctx.apply_gpu_preset_by_name(&p);
                }
                ProfileId::QuietChill => {
                    if ctx.gpu.is_supported() {
                        ctx.apply_gpu_preset_by_name("Quiet Undervolt");
                    }
                }
                _ => {}
            }
            ctx.refresh_system_states();
            ctx.log(format!("Startup auto-applied {}", mode.display_name()));
        } else {
            ctx.log("Startup auto-apply skipped: Crash Watchdog is tripped.");
        }
    }

    ctx.egui_ctx.request_repaint();

    // Main loop — 0.0% CPU when hidden and auto-game disabled!
    loop {
        if !ctx.ui_visible && !ctx.cfg.auto_detect_games {
            // Park indefinitely until UI wakes or command arrives
            match cmd_rx.recv() {
                Ok(cmd) => {
                    if ctx.handle_cmd(cmd) {
                        break;
                    }
                }
                Err(_) => break,
            }
            continue;
        }

        let wait = if ctx.ui_visible {
            Duration::from_millis(1000)
        } else {
            Duration::from_millis(3000)
        };

        match cmd_rx.recv_timeout(wait) {
            Ok(cmd) => {
                if ctx.handle_cmd(cmd) {
                    break;
                }
                // Drain any queued commands right away
                while let Ok(more) = cmd_rx.try_recv() {
                    if ctx.handle_cmd(more) {
                        return;
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if ctx.ui_visible {
                    ctx.tick_telemetry();
                } else if ctx.cfg.auto_detect_games {
                    let games = ctx.monitor.quick_scan_games(&ctx.cfg.game_watchlist);
                    ctx.monitor.snapshot.detected_games = games;
                    ctx.check_auto_game_switch();
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn open_steam_url(url: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}
