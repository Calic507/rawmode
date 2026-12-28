use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};

use crate::config::AppConfig;
use crate::monitor::SystemMonitor;
use crate::platform::{FanStatus, ProcessPriority, SystemBackend};
use crate::profiles::{ProfileId, PROFILES};

const BG_DARK: Color32 = Color32::from_rgb(11, 15, 23);
const CARD_BG: Color32 = Color32::from_rgb(18, 24, 36);
const CARD_HOVER: Color32 = Color32::from_rgb(24, 33, 49);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(35, 48, 68);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 242, 248);
const TEXT_MUTED: Color32 = Color32::from_rgb(140, 156, 178);

const ACCENT_GAMING: Color32 = Color32::from_rgb(249, 115, 22); // Electric orange
const ACCENT_DEV: Color32 = Color32::from_rgb(45, 212, 191);    // Teal
const ACCENT_QUIET: Color32 = Color32::from_rgb(56, 189, 248);  // Sky blue
const ACCENT_DANGER: Color32 = Color32::from_rgb(239, 68, 68);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Dashboard,
    Rules,
    Processes,
}

pub struct RawModeApp {
    config: AppConfig,
    backend: Box<dyn SystemBackend>,
    monitor: SystemMonitor,
    tab: ActiveTab,
    last_refresh: Instant,
    power_mode_str: String,
    fan_status: FanStatus,
    fan_slider_pct: u8,
    logs: VecDeque<String>,
    new_game_input: String,
    new_bloat_input: String,
    boosted_game_pids: HashSet<u32>,
    throttled_bloat_pids: HashSet<u32>,
    pre_game_profile: Option<ProfileId>,
    auto_switched_for_game: bool,
}

impl RawModeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, backend: Box<dyn SystemBackend>) -> Self {
        apply_custom_theme(&cc.egui_ctx);

        let config = AppConfig::load();
        let fan_status = backend.read_fan_status();
        let power_mode_str = backend.read_power_mode();
        let fan_slider_pct = fan_status
            .speed_pct
            .map(|v| (v.round() as u8).clamp(50, 100))
            .unwrap_or(config.linux_fan_speed_gaming);

        let mut monitor = SystemMonitor::new();
        monitor.refresh(&config.game_watchlist, &config.gaming_pause_apps);

        let mut logs = VecDeque::with_capacity(40);
        logs.push_front(format!(
            "Ready on {} · Active profile: {}",
            backend.os_label(),
            config.active_profile.display_name()
        ));

        Self {
            config,
            backend,
            monitor,
            tab: ActiveTab::Dashboard,
            last_refresh: Instant::now(),
            power_mode_str,
            fan_status,
            fan_slider_pct,
            logs,
            new_game_input: String::new(),
            new_bloat_input: String::new(),
            boosted_game_pids: HashSet::new(),
            throttled_bloat_pids: HashSet::new(),
            pre_game_profile: None,
            auto_switched_for_game: false,
        }
    }

    fn push_log(&mut self, msg: impl Into<String>) {
        if self.logs.len() >= 40 {
            self.logs.pop_back();
        }
        self.logs.push_front(msg.into());
    }

    fn profile_accent(id: ProfileId) -> Color32 {
        match id {
            ProfileId::RawGaming => ACCENT_GAMING,
            ProfileId::DevWork => ACCENT_DEV,
            ProfileId::QuietChill => ACCENT_QUIET,
        }
    }

    fn switch_profile(&mut self, target: ProfileId, reason: Option<&str>) {
        self.config.active_profile = target;
        let _ = self.config.save();

        if let Some(r) = reason {
            self.push_log(format!("{} -> {}", r, target.display_name()));
        } else {
            self.push_log(format!("Switching profile -> {}", target.display_name()));
        }

        let results = self.backend.apply_profile(target, &self.config);
        for line in results {
            self.push_log(line);
        }

        // Apply priority rules immediately based on active profile
        if target == ProfileId::RawGaming {
            self.apply_gaming_process_rules();
        } else {
            self.restore_process_priorities();
        }

        self.power_mode_str = self.backend.read_power_mode();
        self.fan_status = self.backend.read_fan_status();
        if let Some(sp) = self.fan_status.speed_pct {
            self.fan_slider_pct = (sp.round() as u8).clamp(50, 100);
        }
    }

    fn apply_gaming_process_rules(&mut self) {
        let games = self.monitor.snapshot.detected_games.clone();
        for g in games {
            if self.boosted_game_pids.insert(g.pid) {
                match self.backend.set_process_priority(g.pid, ProcessPriority::High) {
                    Ok(m) => self.push_log(format!("Boosted game {} ({m})", g.name)),
                    Err(e) => self.push_log(format!("Game boost note ({}): {e}", g.name)),
                }
            }
        }
        let bloat = self.monitor.snapshot.detected_bloat.clone();
        for b in bloat {
            if self.throttled_bloat_pids.insert(b.pid) {
                if let Ok(m) = self
                    .backend
                    .set_process_priority(b.pid, ProcessPriority::BelowNormal)
                {
                    self.push_log(format!("Throttled bloat {} ({m})", b.name));
                }
            }
        }
    }

    fn restore_process_priorities(&mut self) {
        let pids: Vec<u32> = self.throttled_bloat_pids.drain().collect();
        for pid in pids {
            let _ = self.backend.set_process_priority(pid, ProcessPriority::Normal);
        }
        let gpids: Vec<u32> = self.boosted_game_pids.drain().collect();
        for pid in gpids {
            let _ = self.backend.set_process_priority(pid, ProcessPriority::Normal);
        }
    }

    fn tick_monitor(&mut self) {
        self.monitor
            .refresh(&self.config.game_watchlist, &self.config.gaming_pause_apps);
        self.power_mode_str = self.backend.read_power_mode();
        self.fan_status = self.backend.read_fan_status();

        // Auto-game detection state machine
        if self.config.auto_detect_games {
            let game_running = !self.monitor.snapshot.detected_games.is_empty();
            if game_running {
                if self.config.active_profile != ProfileId::RawGaming {
                    self.pre_game_profile = Some(self.config.active_profile);
                    self.auto_switched_for_game = true;
                    let gname = self.monitor.snapshot.detected_games[0].name.clone();
                    self.switch_profile(
                        ProfileId::RawGaming,
                        Some(&format!("Auto-detected game '{gname}'")),
                    );
                } else {
                    self.apply_gaming_process_rules();
                }
            } else if self.auto_switched_for_game {
                self.auto_switched_for_game = false;
                let prev = self.pre_game_profile.take().unwrap_or(ProfileId::DevWork);
                self.switch_profile(prev, Some("Game exited -> restoring profile"));
            }
        }
    }

    fn draw_header(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let accent = Self::profile_accent(self.config.active_profile);
                    ui.label(
                        RichText::new("RAWMODE")
                            .size(19.0)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    badge(ui, self.config.active_profile.display_name(), accent);
                    badge(ui, self.backend.os_label(), Color32::from_rgb(71, 85, 105));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let changed = ui
                            .checkbox(&mut self.config.auto_detect_games, "Auto-Game Mode")
                            .changed();
                        if changed {
                            let _ = self.config.save();
                            self.push_log(format!(
                                "Auto-Game Detection -> {}",
                                if self.config.auto_detect_games {
                                    "ON"
                                } else {
                                    "OFF"
                                }
                            ));
                        }

                        ui.add_space(10.0);
                        let temp_txt = match self.monitor.snapshot.cpu_temp_c {
                            Some(t) => format!("{:.0}°C", t),
                            None => "--°C".into(),
                        };
                        let temp_col = match self.monitor.snapshot.cpu_temp_c {
                            Some(t) if t >= 85.0 => ACCENT_DANGER,
                            Some(t) if t >= 72.0 => ACCENT_GAMING,
                            _ => ACCENT_DEV,
                        };
                        badge(
                            ui,
                            &format!(
                                "{:.2} GHz · {}",
                                self.monitor.snapshot.cpu_mhz as f32 / 1000.0,
                                temp_txt
                            ),
                            temp_col,
                        );
                    });
                });
            });
    }

    fn draw_tabs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let tabs = [
                (ActiveTab::Dashboard, "Dashboard"),
                (ActiveTab::Rules, "Games & Bloat Rules"),
                (ActiveTab::Processes, "Live Process Killer"),
            ];
            for (t, label) in tabs {
                let selected = self.tab == t;
                let fill = if selected {
                    Self::profile_accent(self.config.active_profile)
                } else {
                    CARD_BG
                };
                let text_col = if selected { BG_DARK } else { TEXT_PRIMARY };
                let btn = egui::Button::new(RichText::new(label).strong().color(text_col))
                    .fill(fill)
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(125.0, 30.0));
                if ui.add(btn).clicked() {
                    self.tab = t;
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("Power: {}", self.power_mode_str))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });
        });
    }

    fn draw_dashboard(&mut self, ui: &mut egui::Ui) {
        // 1. Profile Cards Row
        let mut clicked_profile: Option<ProfileId> = None;
        ui.columns(3, |cols| {
            for (i, spec) in PROFILES.iter().enumerate() {
                let is_active = self.config.active_profile == spec.id;
                let accent = Self::profile_accent(spec.id);
                let border_col = if is_active { accent } else { BORDER_SUBTLE };
                let border_w = if is_active { 2.0 } else { 1.0 };

                egui::Frame::new()
                    .fill(if is_active { CARD_HOVER } else { CARD_BG })
                    .stroke(Stroke::new(border_w, border_col))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(14))
                    .show(&mut cols[i], |ui| {
                        ui.set_min_height(170.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(spec.name)
                                    .size(15.0)
                                    .strong()
                                    .color(if is_active { accent } else { TEXT_PRIMARY }),
                            );
                            if is_active {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        badge(ui, "ACTIVE", accent);
                                    },
                                );
                            }
                        });
                        ui.add_space(4.0);
                        ui.label(RichText::new(spec.tagline).size(11.5).color(TEXT_MUTED));
                        ui.add_space(8.0);
                        for b in spec.bullets {
                            ui.label(
                                RichText::new(format!("• {b}"))
                                    .size(11.0)
                                    .color(TEXT_PRIMARY),
                            );
                        }
                        ui.add_space(10.0);
                        let btn_text = if is_active {
                            "Re-Apply Profile"
                        } else {
                            "Activate Profile"
                        };
                        let btn = egui::Button::new(
                            RichText::new(btn_text)
                                .strong()
                                .color(if is_active { BG_DARK } else { TEXT_PRIMARY }),
                        )
                        .fill(if is_active { accent } else { Color32::from_rgb(30, 41, 59) })
                        .corner_radius(CornerRadius::same(7))
                        .min_size(Vec2::new(ui.available_width(), 30.0));
                        if ui.add(btn).clicked() {
                            clicked_profile = Some(spec.id);
                        }
                    });
            }
        });

        if let Some(p) = clicked_profile {
            self.auto_switched_for_game = false;
            self.switch_profile(p, None);
        }

        ui.add_space(10.0);

        // 2. Live Telemetry Sparklines
        let snap = self.monitor.snapshot.clone();
        ui.columns(2, |cols| {
            draw_sparkline_card(
                &mut cols[0],
                "CPU Utilization",
                &format!("{:.1}%  ·  {:.2} GHz", snap.cpu_pct, snap.cpu_mhz as f32 / 1000.0),
                &self.monitor.cpu_history,
                ACCENT_GAMING,
            );
            let ram_pct = (snap.mem_used_gb / snap.mem_total_gb) * 100.0;
            draw_sparkline_card(
                &mut cols[1],
                "Memory & ZRAM",
                &format!(
                    "{:.1} / {:.1} GB ({:.0}%)  ·  Swap {:.1}/{:.1} GB",
                    snap.mem_used_gb, snap.mem_total_gb, ram_pct, snap.swap_used_gb, snap.swap_total_gb
                ),
                &self.monitor.ram_history,
                ACCENT_DEV,
            );
        });

        ui.add_space(10.0);

        // 3. Fan Control Bar (when supported, e.g., Linux NBFC) + Detected Games Bar
        if self.fan_status.supported {
            egui::Frame::new()
                .fill(CARD_BG)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Fan Control (NBFC)").strong().color(TEXT_PRIMARY));
                        ui.add_space(8.0);
                        let status_label = if self.fan_status.is_auto {
                            format!(
                                "Auto ({:.0}%)",
                                self.fan_status.speed_pct.unwrap_or(0.0)
                            )
                        } else {
                            format!(
                                "Manual ({:.0}%)",
                                self.fan_status.speed_pct.unwrap_or(self.fan_slider_pct as f32)
                            )
                        };
                        badge(ui, &status_label, ACCENT_QUIET);

                        ui.add_space(10.0);
                        let resp = ui.add(
                            egui::Slider::new(&mut self.fan_slider_pct, 50..=100)
                                .suffix("%")
                                .text(""),
                        );
                        if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                            match self.backend.set_fan_manual(self.fan_slider_pct) {
                                Ok(m) | Err(m) => self.push_log(m),
                            }
                            self.fan_status = self.backend.read_fan_status();
                        }

                        if ui.button("Max 100%").clicked() {
                            self.fan_slider_pct = 100;
                            match self.backend.set_fan_manual(100) {
                                Ok(m) | Err(m) => self.push_log(m),
                            }
                            self.fan_status = self.backend.read_fan_status();
                        }
                        if ui.button("Auto").clicked() {
                            match self.backend.set_fan_auto() {
                                Ok(m) | Err(m) => self.push_log(m),
                            }
                            self.fan_status = self.backend.read_fan_status();
                        }
                    });
                });
            ui.add_space(10.0);
        }

        // 4. Activity Log
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Action Log").strong().color(TEXT_PRIMARY));
                    if !self.monitor.snapshot.detected_games.is_empty() {
                        let names: Vec<String> = self
                            .monitor
                            .snapshot
                            .detected_games
                            .iter()
                            .map(|g| g.name.clone())
                            .collect();
                        badge(ui, &format!("Game active: {}", names.join(", ")), ACCENT_GAMING);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            self.logs.clear();
                        }
                    });
                });
                ui.add_space(4.0);
                egui::ScrollArea::vertical().max_height(110.0).show(ui, |ui| {
                    for line in &self.logs {
                        ui.label(RichText::new(line).size(11.5).monospace().color(TEXT_MUTED));
                    }
                });
            });
    }

    fn draw_rules(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.label(RichText::new("Profile Options").strong().size(14.0));
                ui.add_space(6.0);
                let mut changed = false;
                changed |= ui
                    .checkbox(
                        &mut self.config.pause_docker_in_gaming,
                        "Pause running Docker containers in Raw Gaming (auto-resumed in Dev/Quiet)",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.config.windows_timer_1ms,
                        "Windows: Enable 1ms high-precision timer resolution in Raw Gaming",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self.config.linux_disable_animations_in_gaming,
                        "Linux (GNOME): Disable animations (0ms) in Raw Gaming",
                    )
                    .changed();
                ui.horizontal(|ui| {
                    ui.label("Linux Raw Gaming fan speed:");
                    changed |= ui
                        .add(egui::Slider::new(&mut self.config.linux_fan_speed_gaming, 50..=100).suffix("%"))
                        .changed();
                });
                if changed {
                    let _ = self.config.save();
                }
            });

        ui.add_space(10.0);

        ui.columns(2, |cols| {
            // Game Watchlist
            egui::Frame::new()
                .fill(CARD_BG)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(&mut cols[0], |ui| {
                    ui.label(
                        RichText::new("Game Watchlist (Auto-Switch & Boost)")
                            .strong()
                            .color(ACCENT_GAMING),
                    );
                    ui.label(
                        RichText::new("Process names without .exe (case-insensitive)")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.new_game_input);
                        if ui.button("Add").clicked() {
                            let val = self.new_game_input.trim().to_lowercase();
                            if !val.is_empty() && !self.config.game_watchlist.contains(&val) {
                                self.config.game_watchlist.push(val);
                                let _ = self.config.save();
                                self.new_game_input.clear();
                            }
                        }
                    });
                    ui.add_space(6.0);
                    let mut remove_idx = None;
                    egui::ScrollArea::vertical().id_salt("games_scroll").max_height(260.0).show(ui, |ui| {
                        for (i, g) in self.config.game_watchlist.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(g).monospace());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(i);
                                    }
                                });
                            });
                        }
                    });
                    if let Some(i) = remove_idx {
                        self.config.game_watchlist.remove(i);
                        let _ = self.config.save();
                    }
                });

            // Background Bloat List
            egui::Frame::new()
                .fill(CARD_BG)
                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(12))
                .show(&mut cols[1], |ui| {
                    ui.label(
                        RichText::new("Background Bloat (Throttled in Gaming)")
                            .strong()
                            .color(ACCENT_DEV),
                    );
                    ui.label(
                        RichText::new("Lowered to BelowNormal priority while gaming")
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.text_edit_singleline(&mut self.new_bloat_input);
                        if ui.button("Add").clicked() {
                            let val = self.new_bloat_input.trim().to_lowercase();
                            if !val.is_empty() && !self.config.gaming_pause_apps.contains(&val) {
                                self.config.gaming_pause_apps.push(val);
                                let _ = self.config.save();
                                self.new_bloat_input.clear();
                            }
                        }
                    });
                    ui.add_space(6.0);
                    let mut remove_idx = None;
                    egui::ScrollArea::vertical().id_salt("bloat_scroll").max_height(260.0).show(ui, |ui| {
                        for (i, b) in self.config.gaming_pause_apps.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(b).monospace());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.small_button("✕").clicked() {
                                        remove_idx = Some(i);
                                    }
                                });
                            });
                        }
                    });
                    if let Some(i) = remove_idx {
                        self.config.gaming_pause_apps.remove(i);
                        let _ = self.config.save();
                    }
                });
        });
    }

    fn draw_processes(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(CARD_BG)
            .stroke(Stroke::new(1.0, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::same(14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Top RAM & CPU Consumers")
                            .strong()
                            .size(14.0),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Refresh Now").clicked() {
                            self.tick_monitor();
                        }
                    });
                });
                ui.add_space(8.0);

                let procs = self.monitor.snapshot.top_procs.clone();
                let mut action: Option<(u32, String, &'static str)> = None;

                egui::ScrollArea::vertical().show(ui, |ui| {
                    egui::Grid::new("proc_grid")
                        .num_columns(5)
                        .striped(true)
                        .spacing([14.0, 6.0])
                        .show(ui, |ui| {
                            ui.label(RichText::new("PID").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Process").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("RAM").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("CPU").strong().color(TEXT_MUTED));
                            ui.label(RichText::new("Actions").strong().color(TEXT_MUTED));
                            ui.end_row();

                            for p in &procs {
                                ui.label(RichText::new(p.pid.to_string()).monospace().color(TEXT_MUTED));
                                ui.label(RichText::new(&p.name).strong().color(TEXT_PRIMARY));
                                ui.label(
                                    RichText::new(format!("{:.0} MB", p.mem_mb))
                                        .monospace()
                                        .color(if p.mem_mb > 700.0 {
                                            ACCENT_GAMING
                                        } else {
                                            TEXT_PRIMARY
                                        }),
                                );
                                ui.label(
                                    RichText::new(format!("{:.1}%", p.cpu_pct))
                                        .monospace()
                                        .color(TEXT_PRIMARY),
                                );
                                ui.horizontal(|ui| {
                                    if ui.small_button("Boost").clicked() {
                                        action = Some((p.pid, p.name.clone(), "boost"));
                                    }
                                    if ui.small_button("Throttle").clicked() {
                                        action = Some((p.pid, p.name.clone(), "throttle"));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Kill").color(Color32::WHITE).size(11.0),
                                            )
                                            .fill(ACCENT_DANGER),
                                        )
                                        .clicked()
                                    {
                                        action = Some((p.pid, p.name.clone(), "kill"));
                                    }
                                });
                                ui.end_row();
                            }
                        });
                });

                if let Some((pid, name, kind)) = action {
                    let res = match kind {
                        "boost" => self.backend.set_process_priority(pid, ProcessPriority::High),
                        "throttle" => self
                            .backend
                            .set_process_priority(pid, ProcessPriority::BelowNormal),
                        "kill" => self.backend.kill_process(pid),
                        _ => Ok(String::new()),
                    };
                    match res {
                        Ok(m) => self.push_log(format!("{name}: {m}")),
                        Err(e) => self.push_log(format!("{name}: {e}")),
                    }
                    self.tick_monitor();
                }
            });
    }
}

impl eframe::App for RawModeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.last_refresh.elapsed() >= Duration::from_millis(1500) {
            self.last_refresh = Instant::now();
            self.tick_monitor();
        }
        ctx.request_repaint_after(Duration::from_millis(1500));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG_DARK).inner_margin(Margin::same(14)))
            .show(ctx, |ui| {
                self.draw_header(ui);
                ui.add_space(10.0);
                self.draw_tabs(ui);
                ui.add_space(10.0);

                match self.tab {
                    ActiveTab::Dashboard => self.draw_dashboard(ui),
                    ActiveTab::Rules => self.draw_rules(ui),
                    ActiveTab::Processes => self.draw_processes(ui),
                }
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.restore_process_priorities();
        self.backend.cleanup_on_exit();
    }
}

fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.linear_multiply(0.18))
        .stroke(Stroke::new(1.0, color.linear_multiply(0.65)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.0).strong().color(color));
        });
}

fn draw_sparkline_card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    values: &VecDeque<f32>,
    color: Color32,
) {
    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).strong().color(TEXT_PRIMARY));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(subtitle).size(11.5).monospace().color(color));
                });
            });
            ui.add_space(6.0);

            let desired = Vec2::new(ui.available_width(), 64.0);
            let (rect, _) = ui.allocate_exact_size(desired, egui::Sense::hover());
            let painter = ui.painter_at(rect);

            painter.rect_filled(rect, CornerRadius::same(6), BG_DARK);
            painter.rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0, BORDER_SUBTLE),
                egui::StrokeKind::Inside,
            );

            // Horizontal 50% grid line
            let mid_y = rect.center().y;
            painter.line_segment(
                [egui::pos2(rect.left(), mid_y), egui::pos2(rect.right(), mid_y)],
                Stroke::new(0.7, Color32::from_rgb(30, 41, 59)),
            );

            if values.len() >= 2 {
                let n = (values.len() - 1) as f32;
                let mut pts = Vec::with_capacity(values.len());
                for (idx, &v) in values.iter().enumerate() {
                    let x = rect.left() + (idx as f32 / n) * rect.width();
                    let norm = (v / 100.0).clamp(0.0, 1.0);
                    let y = rect.bottom() - 4.0 - norm * (rect.height() - 8.0);
                    pts.push(egui::pos2(x, y));
                }
                painter.add(egui::Shape::line(pts, Stroke::new(2.0, color)));
            }
        });
}

fn apply_custom_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_DARK;
    visuals.panel_fill = BG_DARK;
    visuals.extreme_bg_color = BG_DARK;
    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(28, 38, 56);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 52, 76);
    visuals.widgets.active.bg_fill = ACCENT_DEV;
    visuals.selection.bg_fill = ACCENT_DEV.linear_multiply(0.35);
    ctx.set_visuals(visuals);
}
