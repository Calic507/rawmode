use std::collections::HashSet;

use crossbeam_channel::Sender;
use eframe::egui::{self, vec2, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::cleaner::open_folder_in_explorer;
use crate::platform::ProcessPriority;
use crate::ui::theme::{
    ACCENT_CRIMSON, BG_CANVAS, BORDER_HAIRLINE, STATUS_ERR, STATUS_INFO, STATUS_OK, STATUS_WARN,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{card_frame, pill_badge, section_title};
use crate::worker::{SharedWorkerState, WorkerCmd};

pub struct StorageDraft {
    pub selected_cat_ids: HashSet<String>,
    pub initialized: bool,
}

impl Default for StorageDraft {
    fn default() -> Self {
        Self {
            selected_cat_ids: HashSet::new(),
            initialized: false,
        }
    }
}

pub fn draw_storage_ram(
    ui: &mut egui::Ui,
    shared: &SharedWorkerState,
    draft: &mut StorageDraft,
    cmd_tx: &Sender<WorkerCmd>,
) {
    if !draft.initialized && !shared.clean_categories.is_empty() {
        for c in &shared.clean_categories {
            if c.selected {
                draft.selected_cat_ids.insert(c.id.clone());
            }
        }
        draft.initialized = true;
    }

    // 1. Drive Cards
    if !shared.drives.is_empty() {
        card_frame().show(ui, |ui| {
            section_title(ui, "Storage Drives");
            ui.add_space(6.0_f32);
            ui.horizontal_wrapped(|ui| {
                for d in &shared.drives {
                    egui::Frame::new()
                        .fill(BG_CANVAS)
                        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_min_width(195.0_f32);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&d.letter).strong().size(13.0_f32));
                                let bus_col = if d.bus_type.eq_ignore_ascii_case("NVMe") {
                                    STATUS_OK
                                } else {
                                    STATUS_WARN
                                };
                                pill_badge(ui, &d.bus_type.to_uppercase(), bus_col);
                            });
                            let bar_col = if d.free_gb < 18.0_f32 {
                                STATUS_ERR
                            } else if d.free_gb < 35.0_f32 {
                                STATUS_WARN
                            } else {
                                STATUS_INFO
                            };
                            ui.add(
                                egui::ProgressBar::new(d.used_pct / 100.0_f32)
                                    .fill(bar_col)
                                    .desired_height(8.0_f32),
                            );
                            ui.label(
                                RichText::new(format!("{:.1} GB free / {:.0} GB", d.free_gb, d.total_gb))
                                    .monospace()
                                    .size(10.5_f32)
                                    .color(TEXT_SECONDARY),
                            );
                        });
                }
            });
        });
        ui.add_space(12.0_f32);
    }

    // 2. RAM & Memory Compression Bar + Grouped Process Guard
    let tel = &shared.telemetry;
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, "RAM & Grouped Process Guard");
            let ram_pct = (tel.mem_used_gb / tel.mem_total_gb.max(0.1_f32)) * 100.0_f32;
            pill_badge(
                ui,
                &format!(
                    "{:.1}/{:.1} GB ({ram_pct:.0}%) · Comp {:.0} MB",
                    tel.mem_used_gb, tel.mem_total_gb, tel.mem_compression_mb
                ),
                if ram_pct >= 85.0_f32 { STATUS_WARN } else { STATUS_INFO },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if shared.stopped_apps_count > 0
                    && ui
                        .button(format!("Restore Stopped Apps ({})", shared.stopped_apps_count))
                        .clicked()
                {
                    let _ = cmd_tx.try_send(WorkerCmd::RestoreStoppedApps);
                }
            });
        });
        ui.add_space(6.0_f32);
        ui.add(
            egui::ProgressBar::new((tel.mem_used_gb / tel.mem_total_gb.max(0.1_f32)).clamp(0.0_f32, 1.0_f32))
                .fill(if tel.mem_compression_mb >= 1200.0_f32 { STATUS_WARN } else { Color32::from_rgb(20, 184, 166) })
                .desired_height(8.0_f32),
        );
        ui.add_space(8.0_f32);

        egui::ScrollArea::vertical().id_salt("proc_guard_scroll").max_height(240.0_f32).show(ui, |ui| {
            egui::Grid::new("grouped_proc_grid")
                .num_columns(5)
                .striped(true)
                .spacing([14.0_f32, 6.0_f32])
                .show(ui, |ui| {
                    ui.label(RichText::new("Application").strong().size(11.0_f32).color(TEXT_MUTED));
                    ui.label(RichText::new("Procs").strong().size(11.0_f32).color(TEXT_MUTED));
                    ui.label(RichText::new("RAM").strong().size(11.0_f32).color(TEXT_MUTED));
                    ui.label(RichText::new("CPU").strong().size(11.0_f32).color(TEXT_MUTED));
                    ui.label(RichText::new("Actions").strong().size(11.0_f32).color(TEXT_MUTED));
                    ui.end_row();

                    for g in &tel.grouped_procs {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&g.display_name)
                                    .strong()
                                    .size(11.5_f32)
                                    .color(if g.is_game { ACCENT_CRIMSON } else { TEXT_PRIMARY }),
                            );
                            if g.is_game {
                                pill_badge(ui, "GAME", ACCENT_CRIMSON);
                            } else if g.is_bloat {
                                pill_badge(ui, "BG", STATUS_WARN);
                            } else if g.is_protected {
                                pill_badge(ui, "OS", TEXT_MUTED);
                            }
                        });
                        ui.label(RichText::new(format!("{} proc", g.count)).monospace().size(11.0_f32).color(TEXT_MUTED));
                        ui.label(
                            RichText::new(format!("{:.0} MB", g.total_mem_mb))
                                .monospace()
                                .size(11.0_f32)
                                .color(if g.total_mem_mb > 600.0_f32 { STATUS_WARN } else { TEXT_PRIMARY }),
                        );
                        ui.label(RichText::new(format!("{:.1}%", g.total_cpu_pct)).monospace().size(11.0_f32).color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            if !g.is_protected {
                                if ui.small_button("Boost").clicked() {
                                    let _ = cmd_tx.try_send(WorkerCmd::SetGroupPriority {
                                        pids: g.pids.clone(),
                                        name: g.display_name.clone(),
                                        priority: ProcessPriority::High,
                                    });
                                }
                                if ui.small_button("Throttle").clicked() {
                                    let _ = cmd_tx.try_send(WorkerCmd::SetGroupPriority {
                                        pids: g.pids.clone(),
                                        name: g.display_name.clone(),
                                        priority: ProcessPriority::BelowNormal,
                                    });
                                }
                                if ui
                                    .add(
                                        egui::Button::new(RichText::new("Stop").size(10.5_f32).color(Color32::WHITE))
                                            .fill(STATUS_ERR),
                                    )
                                    .clicked()
                                {
                                    let _ = cmd_tx.try_send(WorkerCmd::StopGroupProcesses {
                                        pids: g.pids.clone(),
                                        name: g.display_name.clone(),
                                        exe_path: g.exe_path.clone(),
                                    });
                                }
                            } else {
                                ui.label(RichText::new("Protected").size(10.5_f32).color(TEXT_MUTED));
                            }
                        });
                        ui.end_row();
                    }
                });
        });
    });

    ui.add_space(12.0_f32);

    // 3. Safe Storage & Cache Reclaimer
    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "Safe Cache Reclaimer");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !shared.scanning_caches,
                            egui::Button::new(if shared.scanning_caches { "Scanning..." } else { "Scan Caches" }),
                        )
                        .clicked()
                    {
                        let _ = cmd_tx.try_send(WorkerCmd::ScanCaches);
                    }
                });
            });
            ui.add_space(6.0_f32);

            let mut total_selected = 0u64;
            for cat in &shared.clean_categories {
                let mut checked = draft.selected_cat_ids.contains(&cat.id);
                let size_mb = cat.reclaimable_bytes as f64 / (1024.0 * 1024.0);
                let size_str = if size_mb >= 1024.0 {
                    format!("{:.2} GB", size_mb / 1024.0)
                } else {
                    format!("{:.1} MB", size_mb)
                };
                if checked {
                    total_selected = total_selected.saturating_add(cat.reclaimable_bytes);
                }

                ui.horizontal(|ui| {
                    if ui.checkbox(&mut checked, "").changed() {
                        if checked {
                            draft.selected_cat_ids.insert(cat.id.clone());
                        } else {
                            draft.selected_cat_ids.remove(&cat.id);
                        }
                    }
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&cat.name).strong().size(11.5_f32));
                            if cat.opt_in {
                                pill_badge(ui, "OPT-IN", STATUS_WARN);
                            }
                        });
                        ui.label(RichText::new(&cat.description).size(10.0_f32).color(TEXT_MUTED));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(size_str).monospace().size(11.0_f32).color(STATUS_INFO));
                    });
                });
                ui.add_space(4.0_f32);
            }

            ui.add_space(8.0_f32);
            let sel_mb = total_selected as f64 / (1024.0 * 1024.0);
            let btn_lbl = if sel_mb >= 1024.0 {
                format!("Clean Selected ({:.2} GB)", sel_mb / 1024.0)
            } else {
                format!("Clean Selected ({:.1} MB)", sel_mb)
            };
            if ui
                .add_enabled(
                    !shared.scanning_caches && !draft.selected_cat_ids.is_empty(),
                    egui::Button::new(RichText::new(btn_lbl).strong().color(Color32::WHITE))
                        .fill(STATUS_OK)
                        .min_size(vec2(170.0_f32, 30.0_f32)),
                )
                .clicked()
            {
                let ids: Vec<String> = draft.selected_cat_ids.iter().cloned().collect();
                let _ = cmd_tx.try_send(WorkerCmd::CleanCaches(ids));
            }
        });

        card_frame().show(&mut cols[1], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "Top Space Hogs (≥ 500 MB)");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            !shared.scanning_hogs,
                            egui::Button::new(if shared.scanning_hogs { "Scanning..." } else { "Scan Folders" }),
                        )
                        .clicked()
                    {
                        let _ = cmd_tx.try_send(WorkerCmd::ScanSpaceHogs);
                    }
                });
            });
            ui.add_space(6.0_f32);
            if shared.space_hogs.is_empty() {
                ui.label(
                    RichText::new("Click 'Scan Folders' to list large folders in AppData & Downloads (read-only).")
                        .size(11.0_f32)
                        .color(TEXT_MUTED),
                );
            } else {
                egui::ScrollArea::vertical().id_salt("space_hogs_scroll").max_height(210.0_f32).show(ui, |ui| {
                    for hog in &shared.space_hogs {
                        let gb = hog.size_bytes as f64 / 1_073_741_824.0;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{gb:.2} GB")).monospace().size(11.0_f32).color(STATUS_WARN));
                            ui.label(RichText::new(&hog.label).size(11.0_f32).color(TEXT_PRIMARY));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Open Folder").clicked() {
                                    open_folder_in_explorer(&hog.path);
                                }
                            });
                        });
                        ui.add_space(2.0_f32);
                    }
                });
            }
        });
    });
}
