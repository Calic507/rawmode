use crossbeam_channel::Sender;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::config::AppConfig;
use crate::ui::theme::{
    ACCENT_CRIMSON, BG_CANVAS, BORDER_HAIRLINE, STATUS_ERR, STATUS_INFO, STATUS_OK, STATUS_WARN,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{card_frame, pill_badge, section_title, toggle_switch};
use crate::worker::{SharedWorkerState, WorkerCmd};

pub fn draw_safety(
    ui: &mut egui::Ui,
    cfg: &mut AppConfig,
    shared: &SharedWorkerState,
    cmd_tx: &Sender<WorkerCmd>,
) {
    // 1. App Settings (Tray, Boot Auto-Apply, Watchdog)
    card_frame().show(ui, |ui| {
        section_title(ui, "App & Boot Safety Settings");
        ui.add_space(8.0_f32);

        let mut cfg_changed = false;
        if shared.capabilities.supports_windows_tweaks {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Run RawMode automatically on Windows startup").strong().size(12.0_f32));
                    ui.label(
                        RichText::new("Starts silently in the System Tray and applies your default mode (AAA Max).")
                            .size(10.5_f32)
                            .color(TEXT_MUTED),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut run_startup = cfg.run_on_windows_startup;
                    if toggle_switch(ui, &mut run_startup).changed() {
                        let _ = cmd_tx.try_send(WorkerCmd::SetRunOnStartup(run_startup));
                    }
                });
            });
            ui.add_space(4.0_f32);
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Auto-apply active mode on app launch (AAA Max default)").size(12.0_f32));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cfg_changed |= toggle_switch(ui, &mut cfg.auto_apply_mode_on_startup).changed();
            });
        });
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Minimize to System Tray on close").size(12.0_f32));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cfg_changed |= toggle_switch(ui, &mut cfg.minimize_to_tray).changed();
            });
        });
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Start minimized in Tray").size(12.0_f32));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cfg_changed |= toggle_switch(ui, &mut cfg.start_minimized).changed();
            });
        });
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Auto-game exit debounce (seconds)").size(12.0_f32));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                cfg_changed |= ui
                    .add(egui::Slider::new(&mut cfg.auto_switch_debounce_secs, 2..=20).suffix(" s"))
                    .changed();
            });
        });

        if shared.capabilities.supports_windows_tweaks && shared.gpu_supported {
            ui.add_space(8.0_f32);
            ui.separator();
            ui.add_space(6.0_f32);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Auto-apply selected GPU profile at Windows logon")
                            .strong()
                            .size(12.0_f32),
                    );
                    ui.label(
                        RichText::new("Runs non-elevated 15s after logon. Guarded by Kernel-Power 41 / Display 4101 crash watchdog.")
                            .size(10.5_f32)
                            .color(TEXT_MUTED),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let mut boot = cfg.auto_apply_gpu_on_boot;
                    if toggle_switch(ui, &mut boot).changed() {
                        let _ = cmd_tx.try_send(WorkerCmd::SetBootAutoApply {
                            enable: boot,
                            preset_name: cfg.boot_gpu_preset.clone(),
                        });
                    }
                    egui::ComboBox::from_id_salt("boot_gpu_preset_cb")
                        .selected_text(&cfg.boot_gpu_preset)
                        .show_ui(ui, |ui| {
                            for p in &shared.gpu_presets {
                                if ui.selectable_value(&mut cfg.boot_gpu_preset, p.name.clone(), &p.name).changed() {
                                    cfg_changed = true;
                                }
                            }
                        });
                });
            });
        }

        if cfg_changed {
            let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
        }
    });

    ui.add_space(12.0_f32);

    // 2. Crash Watchdog & Event Log Viewer
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, "Crash Watchdog & Event Log");
            if shared.crash_watchdog.tripped {
                pill_badge(ui, "TRIPPED — AUTO-APPLY BLOCKED", STATUS_ERR);
            } else {
                pill_badge(ui, "CLEAN", STATUS_OK);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let last_apply = cfg
                    .last_gpu_apply_utc
                    .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
                    .unwrap_or_else(|| "Never".into());
                ui.label(
                    RichText::new(format!("Last GPU Apply: {last_apply}"))
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_MUTED),
                );
            });
        });
        ui.add_space(6.0_f32);
        if shared.crash_watchdog.events.is_empty() {
            ui.label(
                RichText::new("No Kernel-Power 41 or Display 4101 TDR events found in recent System log.")
                    .size(11.5_f32)
                    .color(TEXT_SECONDARY),
            );
        } else {
            for ev in shared.crash_watchdog.events.iter().take(6) {
                ui.horizontal(|ui| {
                    pill_badge(ui, &format!("ID {}", ev.event_id), STATUS_WARN);
                    ui.label(
                        RichText::new(ev.timestamp_utc.format("%Y-%m-%d %H:%M UTC").to_string())
                            .monospace()
                            .size(10.5_f32)
                            .color(TEXT_MUTED),
                    );
                    ui.label(RichText::new(&ev.summary).size(11.0_f32).color(TEXT_PRIMARY));
                });
            }
        }
    });

    ui.add_space(12.0_f32);

    // 3. Snapshot Timeline & 1-Click Undo
    card_frame().show(ui, |ui| {
        let unreverted = shared.snapshots.iter().filter(|s| !s.reverted).count();
        ui.horizontal(|ui| {
            section_title(ui, "Snapshot Timeline & Rollback");
            pill_badge(
                ui,
                &format!("{unreverted} ACTIVE · {} TOTAL", shared.snapshots.len()),
                if unreverted > 0 { STATUS_INFO } else { TEXT_MUTED },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if unreverted > 0
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Restore All to Pre-RawMode").strong().color(Color32::WHITE),
                            )
                            .fill(ACCENT_CRIMSON),
                        )
                        .clicked()
                {
                    let _ = cmd_tx.try_send(WorkerCmd::RestoreAllSnapshots);
                }
            });
        });
        ui.add_space(8.0_f32);

        if shared.snapshots.is_empty() {
            ui.label(
                RichText::new("No changes recorded yet. Every registry, power plan, game cfg, startup, and GPU tuning write automatically saves a rollback snapshot here.")
                    .size(11.5_f32)
                    .color(TEXT_MUTED),
            );
        } else {
            egui::ScrollArea::vertical().id_salt("snap_timeline_scroll").max_height(240.0_f32).show(ui, |ui| {
                for snap in &shared.snapshots {
                    egui::Frame::new()
                        .fill(BG_CANVAS)
                        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                pill_badge(
                                    ui,
                                    snap.category.label(),
                                    if snap.reverted { TEXT_MUTED } else { STATUS_INFO },
                                );
                                ui.label(
                                    RichText::new(&snap.title)
                                        .strong()
                                        .size(11.5_f32)
                                        .color(if snap.reverted { TEXT_MUTED } else { TEXT_PRIMARY }),
                                );
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if snap.reverted {
                                        pill_badge(ui, "UNDONE", TEXT_MUTED);
                                    } else if ui.small_button("Undo").clicked() {
                                        let _ = cmd_tx.try_send(WorkerCmd::RestoreSnapshot(snap.id.clone()));
                                    }
                                    ui.label(
                                        RichText::new(snap.timestamp_utc.format("%m-%d %H:%M").to_string())
                                            .monospace()
                                            .size(10.0_f32)
                                            .color(TEXT_MUTED),
                                    );
                                });
                            });
                            ui.label(
                                RichText::new(format!("{}  →  {}", snap.before_summary, snap.after_summary))
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(TEXT_SECONDARY),
                            );
                        });
                    ui.add_space(4.0_f32);
                }
            });
        }
    });

    ui.add_space(12.0_f32);

    // 4. Activity Log
    card_frame().show(ui, |ui| {
        section_title(ui, "Worker Action Log");
        ui.add_space(4.0_f32);
        egui::ScrollArea::vertical().id_salt("worker_log_scroll").max_height(130.0_f32).show(ui, |ui| {
            for line in &shared.logs {
                ui.label(RichText::new(line).monospace().size(10.5_f32).color(TEXT_MUTED));
            }
        });
    });
}
