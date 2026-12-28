use crossbeam_channel::Sender;
use eframe::egui::{self, vec2, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::config::AppConfig;
use crate::monitor::BottleneckState;
use crate::profiles::ProfileId;
use crate::ui::theme::{
    profile_accent, ACCENT_CRIMSON, BG_CANVAS, BG_ELEVATED, BORDER_HAIRLINE, STATUS_ERR,
    STATUS_INFO, STATUS_OK, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{card_frame, draw_sparkline, pill_badge, section_title, status_dot, toggle_switch};
use crate::worker::{SharedWorkerState, WorkerCmd};

pub fn draw_dashboard(
    ui: &mut egui::Ui,
    cfg: &mut AppConfig,
    selected_hero_mode: &mut ProfileId,
    shared: &SharedWorkerState,
    cmd_tx: &Sender<WorkerCmd>,
) {
    // 1. Crash Watchdog Recovery Banner (when tripped)
    if shared.crash_watchdog.tripped {
        egui::Frame::new()
            .fill(STATUS_ERR.linear_multiply(0.14_f32))
            .stroke(Stroke::new(1.2_f32, STATUS_ERR))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    pill_badge(ui, "WATCHDOG RECOVERY", STATUS_ERR);
                    ui.label(
                        RichText::new(
                            shared
                                .crash_watchdog
                                .detail
                                .as_deref()
                                .unwrap_or("Recent crash detected — GPU auto-apply paused at Stock."),
                        )
                        .size(11.5_f32)
                        .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Dismiss").clicked() {
                            let _ = cmd_tx.try_send(WorkerCmd::DismissCrashWatchdog);
                        }
                        if shared.gpu_supported
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Apply Safer Profile (+20 mV)")
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(STATUS_WARN),
                                )
                                .clicked()
                        {
                            let _ = cmd_tx.try_send(WorkerCmd::ApplySaferGpuProfile);
                        }
                    });
                });
            });
        ui.add_space(12.0_f32);
    }

    // 2. Top Hero Mode Switcher
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("ONE-CLICK HARDWARE MODE")
                        .size(10.0_f32)
                        .strong()
                        .color(TEXT_MUTED),
                );
                ui.label(
                    RichText::new(selected_hero_mode.tagline())
                        .size(12.0_f32)
                        .color(TEXT_SECONDARY),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if toggle_switch(ui, &mut cfg.auto_detect_games).changed() {
                    let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
                }
                ui.label(
                    RichText::new("Auto-Game Switch")
                        .size(11.5_f32)
                        .color(TEXT_SECONDARY),
                );
            });
        });

        ui.add_space(10.0_f32);
        let hero_modes = [
            ProfileId::QuietChill,
            ProfileId::DevWork,
            ProfileId::Dota2,
            ProfileId::Cs2,
            ProfileId::AaaMax,
        ];

        ui.horizontal_wrapped(|ui| {
            for mode in &hero_modes {
                let is_sel = selected_hero_mode == mode;
                let is_act = &cfg.active_profile == mode;
                let accent = profile_accent(mode);
                let fill = if is_sel {
                    accent.linear_multiply(0.22_f32)
                } else {
                    BG_ELEVATED
                };
                let stroke = if is_sel {
                    Stroke::new(1.5_f32, accent)
                } else {
                    Stroke::new(1.0_f32, BORDER_HAIRLINE)
                };
                let label = if is_act {
                    format!("● {}", mode.short_name())
                } else {
                    mode.short_name()
                };
                let btn = egui::Button::new(
                    RichText::new(label)
                        .size(12.5_f32)
                        .strong()
                        .color(if is_sel { TEXT_PRIMARY } else { TEXT_SECONDARY }),
                )
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius::same(8))
                .min_size(vec2(108.0_f32, 34.0_f32));
                if ui.add(btn).clicked() {
                    *selected_hero_mode = mode.clone();
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let accent = profile_accent(selected_hero_mode);
                let btn_txt = if &cfg.active_profile == selected_hero_mode {
                    "Re-Apply Mode"
                } else {
                    "Activate Mode"
                };
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(btn_txt)
                                .size(13.0_f32)
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(accent)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(vec2(138.0_f32, 34.0_f32)),
                    )
                    .clicked()
                {
                    let _ = cmd_tx.try_send(WorkerCmd::ActivateProfile {
                        profile: selected_hero_mode.clone(),
                        launch_game: false,
                    });
                }
            });
        });
    });

    ui.add_space(12.0_f32);

    // 3. 4 Live Hardware Telemetry Cards (2x2 clean grid)
    let tel = &shared.telemetry;
    ui.columns(2, |cols| {
        // Card 1: CPU Effective Boost
        card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "CPU Effective Boost");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let temp_txt = tel
                        .cpu_temp_c
                        .map(|t| format!("{t:.0}°C"))
                        .unwrap_or_else(|| "PDH".into());
                    pill_badge(ui, &temp_txt, STATUS_INFO);
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:.0}%", tel.cpu_pct))
                        .monospace()
                        .size(22.0_f32)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!(
                        "{:.2} GHz eff · {:.2} GHz base",
                        tel.cpu_effective_mhz as f32 / 1000.0_f32,
                        tel.cpu_base_mhz as f32 / 1000.0_f32
                    ))
                    .monospace()
                    .size(11.0_f32)
                    .color(TEXT_SECONDARY),
                );
            });
            ui.add_space(6.0_f32);
            draw_sparkline(ui, &tel.cpu_history, ACCENT_CRIMSON, 62.0_f32);
        });

        // Card 2: GPU ADLX Live Metrics
        card_frame().show(&mut cols[1], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, if tel.gpu.available { "GPU (AMD ADLX)" } else { "GPU Telemetry" });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tel.gpu.available {
                        let tc = if tel.gpu.edge_temp_c >= 82.0_f32 {
                            STATUS_ERR
                        } else if tel.gpu.edge_temp_c >= 70.0_f32 {
                            STATUS_WARN
                        } else {
                            STATUS_OK
                        };
                        pill_badge(
                            ui,
                            &format!("{:.0}°C / Hot {:.0}°C", tel.gpu.edge_temp_c, tel.gpu.hotspot_temp_c),
                            tc,
                        );
                    } else {
                        pill_badge(ui, "UNAVAILABLE", TEXT_MUTED);
                    }
                });
            });
            if tel.gpu.available {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{:.0}%", tel.gpu.usage_pct))
                            .monospace()
                            .size(22.0_f32)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} MHz · VRAM {} MHz · {:.0}W · {} RPM",
                            tel.gpu.core_mhz, tel.gpu.vram_mhz, tel.gpu.power_w, tel.gpu.fan_rpm
                        ))
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_SECONDARY),
                    );
                });
            } else {
                ui.label(
                    RichText::new(&shared.gpu_status_msg)
                        .size(11.0_f32)
                        .color(TEXT_MUTED),
                );
            }
            ui.add_space(6.0_f32);
            draw_sparkline(ui, &tel.gpu_history, Color32::from_rgb(139, 92, 246), 62.0_f32);
        });
    });

    ui.add_space(12.0_f32);

    ui.columns(2, |cols| {
        // Card 3: RAM & Memory Compression
        let ram_pct = (tel.mem_used_gb / tel.mem_total_gb.max(0.1_f32)) * 100.0_f32;
        card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "RAM & Compression");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let comp_col = if tel.mem_compression_mb >= 1200.0_f32 {
                        STATUS_WARN
                    } else {
                        STATUS_OK
                    };
                    pill_badge(
                        ui,
                        &format!("Comp {:.0} MB", tel.mem_compression_mb),
                        comp_col,
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{ram_pct:.0}%"))
                        .monospace()
                        .size(22.0_f32)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!(
                        "{:.1} / {:.1} GB · Free {:.1} GB",
                        tel.mem_used_gb, tel.mem_total_gb, tel.mem_free_gb
                    ))
                    .monospace()
                    .size(11.0_f32)
                    .color(TEXT_SECONDARY),
                );
            });
            ui.add_space(6.0_f32);
            draw_sparkline(ui, &tel.ram_history, Color32::from_rgb(20, 184, 166), 62.0_f32);
        });

        // Card 4: Live Bottleneck Pill & Active Power Plan
        card_frame().show(&mut cols[1], |ui| {
            let bn_col = match tel.bottleneck {
                BottleneckState::Idle => STATUS_INFO,
                BottleneckState::Balanced => STATUS_OK,
                BottleneckState::CpuBound { .. } => STATUS_WARN,
                BottleneckState::GpuBound { .. } => Color32::from_rgb(139, 92, 246),
                BottleneckState::RamPressure { .. } => STATUS_ERR,
            };
            ui.horizontal(|ui| {
                section_title(ui, "Live Bottleneck Analyzer");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_badge(ui, tel.bottleneck.label(), bn_col);
                });
            });
            ui.add_space(6.0_f32);
            ui.label(
                RichText::new(tel.bottleneck.description())
                    .size(12.0_f32)
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(10.0_f32);
            egui::Frame::new()
                .fill(BG_CANVAS)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Power Plan").size(10.5_f32).color(TEXT_MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(&shared.power_mode)
                                    .size(11.0_f32)
                                    .strong()
                                    .color(STATUS_OK),
                            );
                        });
                    });
                    if !tel.detected_games.is_empty() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Running Game").size(10.5_f32).color(TEXT_MUTED));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(
                                    RichText::new(&tel.detected_games[0].name)
                                        .size(11.0_f32)
                                        .strong()
                                        .color(ACCENT_CRIMSON),
                                );
                            });
                        });
                    }
                    if shared.stopped_apps_count > 0 {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{} background app(s) paused", shared.stopped_apps_count))
                                    .size(10.5_f32)
                                    .color(STATUS_WARN),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Restore").clicked() {
                                    let _ = cmd_tx.try_send(WorkerCmd::RestoreStoppedApps);
                                }
                            });
                        });
                    }
                });
        });
    });

    ui.add_space(12.0_f32);

    // 4. 1-Click Peak Performance Scorecard
    card_frame().show(ui, |ui| {
        let cpu = &shared.cpu_tweaks;
        let win = &shared.windows_tweaks;
        let gpu_tuned_ok = !shared.gpu_supported || !shared.gpu_current.is_factory;
        let is_high_plan = {
            let p = shared.power_mode.to_lowercase();
            p.contains("ryzen") && p.contains("high")
                || p.contains("ultimate")
                || p.contains("high performance")
                || p == "performance"
        };

        let mut checks: Vec<(&str, bool, String, Option<WorkerCmd>)> = vec![
            (
                "High-Performance Power Plan",
                is_high_plan,
                shared.power_mode.clone(),
                Some(WorkerCmd::ActivateProfile {
                    profile: ProfileId::RawGaming,
                    launch_game: false,
                }),
            ),
        ];

        if shared.capabilities.supports_windows_tweaks {
            checks.push((
                "CPU Core Parking Disabled",
                cpu.core_parking_disabled,
                if cpu.core_parking_disabled { "100% unparked".into() } else { "Cores may park".into() },
                Some(WorkerCmd::SetCpuTweak { tweak: "core_parking".into(), enable: true }),
            ));
            checks.push((
                "Aggressive Precision Boost",
                cpu.aggressive_boost,
                if cpu.aggressive_boost { "Mode 2 (Aggressive)".into() } else { "Not aggressive".into() },
                Some(WorkerCmd::SetCpuTweak { tweak: "aggressive_boost".into(), enable: true }),
            ));
            checks.push((
                "Xbox GameDVR Background Capture",
                win.gamedvr_off,
                if win.gamedvr_off { "OFF".into() } else { "ON (adds stutter)".into() },
                Some(WorkerCmd::SetWindowsUserTweak { tweak: "gamedvr_off".into(), enable: true }),
            ));
            checks.push((
                "Windows Game Mode",
                win.game_mode_on,
                if win.game_mode_on { "ON".into() } else { "OFF".into() },
                Some(WorkerCmd::SetWindowsUserTweak { tweak: "game_mode_on".into(), enable: true }),
            ));
        }

        if shared.gpu_supported {
            checks.push((
                "GPU OC/UV Tuning",
                gpu_tuned_ok,
                format!("{} mV · {:+}% Pwr", shared.gpu_current.voltage_mv, shared.gpu_current.power_limit_pct),
                Some(WorkerCmd::ApplyGpuPresetByName("Peak Daily OC/UV".into())),
            ));
        }

        if shared.steam.dota2_dir.is_some() {
            checks.push((
                "Dota 2 autoexec.cfg",
                shared.game_audits.dota2_autoexec_present,
                if shared.game_audits.dota2_autoexec_present { "Present".into() } else { "Missing".into() },
                Some(WorkerCmd::PreviewDota2Autoexec { fps_max: cfg.dota2_fps_max }),
            ));
        }
        if shared.steam.cs2_dir.is_some() {
            checks.push((
                "CS2 autoexec.cfg",
                shared.game_audits.cs2_autoexec_present,
                if shared.game_audits.cs2_autoexec_present { "Present".into() } else { "Missing".into() },
                Some(WorkerCmd::PreviewCs2Autoexec { fps_max: cfg.cs2_fps_max }),
            ));
        }

        let optimal_count = checks.iter().filter(|c| c.1).count();
        let total_count = checks.len();

        ui.horizontal(|ui| {
            section_title(ui, "Peak Performance Scorecard");
            pill_badge(
                ui,
                &format!("{optimal_count} / {total_count} OPTIMAL"),
                if optimal_count == total_count { STATUS_OK } else { STATUS_WARN },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if shared.capabilities.supports_windows_tweaks && optimal_count < total_count {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Fix All Instant").size(11.5_f32).strong().color(Color32::WHITE),
                            )
                            .fill(STATUS_OK),
                        )
                        .clicked()
                    {
                        let _ = cmd_tx.try_send(WorkerCmd::ApplyAllCpuTweaks);
                        let _ = cmd_tx.try_send(WorkerCmd::SetWindowsUserTweak {
                            tweak: "gamedvr_off".into(),
                            enable: true,
                        });
                        let _ = cmd_tx.try_send(WorkerCmd::SetWindowsUserTweak {
                            tweak: "game_mode_on".into(),
                            enable: true,
                        });
                    }
                }
            });
        });

        ui.add_space(6.0_f32);
        egui::Grid::new("scorecard_grid")
            .num_columns(4)
            .spacing([14.0_f32, 8.0_f32])
            .min_col_width(40.0_f32)
            .show(ui, |ui| {
                for (name, ok, state_txt, fix_cmd) in checks {
                    status_dot(ui, ok);
                    ui.label(RichText::new(name).size(12.0_f32).color(TEXT_PRIMARY));
                    ui.label(
                        RichText::new(state_txt)
                            .monospace()
                            .size(11.0_f32)
                            .color(if ok { STATUS_OK } else { STATUS_WARN }),
                    );
                    if !ok {
                        if let Some(cmd) = fix_cmd {
                            if ui.small_button("Fix").clicked() {
                                let _ = cmd_tx.try_send(cmd);
                            }
                        } else {
                            ui.label("");
                        }
                    } else {
                        ui.label(RichText::new("✓").color(STATUS_OK));
                    }
                    ui.end_row();
                }
            });
    });

    // Optional Linux NBFC Fan Bar
    if shared.fan_status.supported {
        ui.add_space(12.0_f32);
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "Fan Control (NBFC)");
                let label = if shared.fan_status.is_auto {
                    format!("Auto ({:.0}%)", shared.fan_status.speed_pct.unwrap_or(0.0_f32))
                } else {
                    format!("Manual ({:.0}%)", shared.fan_status.speed_pct.unwrap_or(cfg.linux_fan_speed_gaming as f32))
                };
                pill_badge(ui, &label, STATUS_INFO);
                ui.add(egui::Slider::new(&mut cfg.linux_fan_speed_gaming, 50..=100).suffix("%"));
                if ui.button("Apply").clicked() {
                    let _ = cmd_tx.try_send(WorkerCmd::SetLinuxFanManual(cfg.linux_fan_speed_gaming));
                }
                if ui.button("Auto").clicked() {
                    let _ = cmd_tx.try_send(WorkerCmd::SetLinuxFanAuto);
                }
            });
        });
    }
}
