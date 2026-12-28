use crossbeam_channel::Sender;
use eframe::egui::{self, vec2, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::config::AppConfig;
use crate::games::{cs2, dota2, FindingSeverity, GameAuditFinding};
use crate::profiles::{CustomGameProfile, ProfileId};
use crate::ui::theme::{
    profile_accent, BG_CANVAS, BORDER_HAIRLINE, STATUS_INFO, STATUS_OK, STATUS_WARN, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{card_frame, pill_badge, section_title};
use crate::worker::{SharedWorkerState, WorkerCmd};

pub struct CustomGameDraft {
    pub name: String,
    pub exe_name: String,
    pub gpu_preset: String,
}

impl Default for CustomGameDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            exe_name: String::new(),
            gpu_preset: "Peak Daily OC/UV".into(),
        }
    }
}

pub fn draw_games(
    ui: &mut egui::Ui,
    cfg: &mut AppConfig,
    shared: &SharedWorkerState,
    custom_draft: &mut CustomGameDraft,
    cmd_tx: &Sender<WorkerCmd>,
) {
    let rec_fps = shared.steam.recommended_fps_cap();
    let hz = shared.steam.refresh_rate_hz;
    let preset_names: Vec<String> = shared.gpu_presets.iter().map(|p| p.name.clone()).collect();

    // 1. Dota 2 Card
    card_frame().show(ui, |ui| {
        let accent = profile_accent(&ProfileId::Dota2);
        ui.horizontal(|ui| {
            section_title(ui, "Dota 2 — Competitive Stutter-Free Mode");
            if shared.steam.dota2_dir.is_some() {
                pill_badge(ui, "DETECTED", STATUS_OK);
            } else {
                pill_badge(ui, "NOT FOUND", TEXT_MUTED);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Activate Dota 2").strong().color(Color32::WHITE))
                            .fill(accent)
                            .min_size(vec2(126.0_f32, 28.0_f32)),
                    )
                    .clicked()
                {
                    let _ = cmd_tx.try_send(WorkerCmd::ActivateProfile {
                        profile: ProfileId::Dota2,
                        launch_game: cfg.dota2_launch_on_activate,
                    });
                }
            });
        });
        ui.add_space(6.0_f32);

        let mut cfg_changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("FPS Cap (Monitor: {hz} Hz, rec {rec_fps}):")).size(11.5_f32).color(TEXT_SECONDARY));
            let mut fps_val = if cfg.dota2_fps_max == 0 { rec_fps } else { cfg.dota2_fps_max };
            if ui.add(egui::Slider::new(&mut fps_val, 60..=400).suffix(" fps")).changed() {
                cfg.dota2_fps_max = fps_val;
                cfg_changed = true;
            }
            cfg_changed |= ui.checkbox(&mut cfg.dota2_use_vulkan, "Vulkan").changed();
            cfg_changed |= ui.checkbox(&mut cfg.dota2_launch_on_activate, "Auto-Launch").changed();
        });

        ui.horizontal(|ui| {
            ui.label(RichText::new("Linked GPU Preset:").size(11.5_f32).color(TEXT_SECONDARY));
            egui::ComboBox::from_id_salt("dota2_gpu_preset")
                .selected_text(&cfg.dota2_gpu_preset)
                .show_ui(ui, |ui| {
                    for pn in &preset_names {
                        if ui.selectable_value(&mut cfg.dota2_gpu_preset, pn.clone(), pn).changed() {
                            cfg_changed = true;
                        }
                    }
                });
            if ui.button("Preview & Apply autoexec.cfg").clicked() {
                let _ = cmd_tx.try_send(WorkerCmd::PreviewDota2Autoexec { fps_max: cfg.dota2_fps_max });
            }
        });

        if cfg_changed {
            let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
        }

        // Launch Options Copy Bar
        let launch_opts = dota2::recommended_launch_options(cfg.dota2_use_vulkan);
        draw_launch_options_bar(ui, "Steam Launch Options (Dota 2):", launch_opts);

        // Audit findings
        if !shared.game_audits.dota2_findings.is_empty() {
            ui.add_space(6.0_f32);
            for f in &shared.game_audits.dota2_findings {
                draw_finding_row(ui, f);
            }
        }
    });

    ui.add_space(12.0_f32);

    // 2. CS2 Card
    card_frame().show(ui, |ui| {
        let accent = profile_accent(&ProfileId::Cs2);
        ui.horizontal(|ui| {
            section_title(ui, "Counter-Strike 2 (CS2) — Low-Latency Mode");
            if shared.steam.cs2_dir.is_some() {
                pill_badge(ui, "DETECTED", STATUS_OK);
            } else {
                pill_badge(ui, "NOT FOUND", TEXT_MUTED);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Activate CS2").strong().color(Color32::WHITE))
                            .fill(accent)
                            .min_size(vec2(126.0_f32, 28.0_f32)),
                    )
                    .clicked()
                {
                    let _ = cmd_tx.try_send(WorkerCmd::ActivateProfile {
                        profile: ProfileId::Cs2,
                        launch_game: cfg.cs2_launch_on_activate,
                    });
                }
            });
        });
        ui.add_space(6.0_f32);

        let mut cfg_changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("FPS Cap:").size(11.5_f32).color(TEXT_SECONDARY));
            for (lbl, val) in [("160", 160u32), ("180", 180), ("196", 196), ("Uncapped", 0)] {
                let selected = (val == 0 && cfg.cs2_fps_max == 0) || cfg.cs2_fps_max == val;
                if ui.selectable_label(selected, lbl).clicked() {
                    cfg.cs2_fps_max = val;
                    cfg_changed = true;
                }
            }
            cfg_changed |= ui.checkbox(&mut cfg.cs2_launch_on_activate, "Auto-Launch").changed();
        });
        ui.label(
            RichText::new("Tip: If CPU pins at 100% while GPU < 60%, capping FPS slightly below refresh keeps CPU at 80–90% and cuts input-lag spikes.")
                .size(10.5_f32)
                .color(TEXT_MUTED),
        );

        ui.horizontal(|ui| {
            ui.label(RichText::new("Linked GPU Preset:").size(11.5_f32).color(TEXT_SECONDARY));
            egui::ComboBox::from_id_salt("cs2_gpu_preset")
                .selected_text(&cfg.cs2_gpu_preset)
                .show_ui(ui, |ui| {
                    for pn in &preset_names {
                        if ui.selectable_value(&mut cfg.cs2_gpu_preset, pn.clone(), pn).changed() {
                            cfg_changed = true;
                        }
                    }
                });
            if ui.button("Preview & Apply autoexec.cfg").clicked() {
                let _ = cmd_tx.try_send(WorkerCmd::PreviewCs2Autoexec { fps_max: cfg.cs2_fps_max });
            }
        });

        if cfg_changed {
            let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
        }

        // Live CPU Bottleneck Advisor
        if shared.telemetry.cpu_pct >= 92.0_f32
            && shared.telemetry.gpu.available
            && shared.telemetry.gpu.usage_pct <= 65.0_f32
        {
            ui.add_space(6.0_f32);
            egui::Frame::new()
                .fill(STATUS_INFO.linear_multiply(0.12_f32))
                .stroke(Stroke::new(1.0_f32, STATUS_INFO))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Live CPU Bottleneck Detected — Free GPU-Only Upgrades Available: 4× MSAA, Anisotropic 8×/16×, Medium/High Textures, Dynamic Shadows = All.")
                            .size(11.0_f32)
                            .color(TEXT_PRIMARY),
                    );
                });
        }

        draw_launch_options_bar(ui, "Steam Launch Options (CS2 — DX11 recommended on Windows):", cs2::recommended_launch_options());

        if !shared.game_audits.cs2_findings.is_empty() {
            ui.add_space(6.0_f32);
            for f in &shared.game_audits.cs2_findings {
                draw_finding_row(ui, f);
            }
        }
    });

    ui.add_space(12.0_f32);

    // 3. AAA Max & Custom Games
    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            let accent = profile_accent(&ProfileId::AaaMax);
            ui.horizontal(|ui| {
                section_title(ui, "AAA / GPU-Max Mode");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("Activate").color(Color32::WHITE)).fill(accent))
                        .clicked()
                    {
                        let _ = cmd_tx.try_send(WorkerCmd::ActivateProfile {
                            profile: ProfileId::AaaMax,
                            launch_game: false,
                        });
                    }
                });
            });
            ui.label(
                RichText::new("Applies full GPU OC/UV + Performance fan curve + Game Mode + background cleanup without modifying game config files.")
                    .size(11.0_f32)
                    .color(TEXT_SECONDARY),
            );
            ui.add_space(6.0_f32);
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.label(RichText::new("GPU Preset:").size(11.5_f32).color(TEXT_MUTED));
                egui::ComboBox::from_id_salt("aaa_gpu_preset")
                    .selected_text(&cfg.aaa_gpu_preset)
                    .show_ui(ui, |ui| {
                        for pn in &preset_names {
                            if ui.selectable_value(&mut cfg.aaa_gpu_preset, pn.clone(), pn).changed() {
                                changed = true;
                            }
                        }
                    });
            });
            if changed {
                let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
            }
        });

        card_frame().show(&mut cols[1], |ui| {
            section_title(ui, "+ Add Custom Game Profile");
            ui.add_space(4.0_f32);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name:").size(11.0_f32).color(TEXT_MUTED));
                ui.add(egui::TextEdit::singleline(&mut custom_draft.name).hint_text("e.g. Valorant").desired_width(140.0_f32));
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Exe:   ").size(11.0_f32).color(TEXT_MUTED));
                ui.add(egui::TextEdit::singleline(&mut custom_draft.exe_name).hint_text("e.g. valorant.exe").desired_width(140.0_f32));
                if ui.button("Add").clicked() && !custom_draft.name.trim().is_empty() && !custom_draft.exe_name.trim().is_empty() {
                    let cg = CustomGameProfile {
                        id: format!("cg-{}", chrono::Utc::now().timestamp_millis()),
                        name: custom_draft.name.trim().to_string(),
                        exe_name: custom_draft.exe_name.trim().to_string(),
                        steam_app_id: None,
                        gpu_preset: custom_draft.gpu_preset.clone(),
                        high_priority: true,
                        disable_auto_hdr: true,
                        stop_apps: cfg.gaming_stop_apps.clone(),
                    };
                    let _ = cmd_tx.try_send(WorkerCmd::AddCustomGame(cg));
                    custom_draft.name.clear();
                    custom_draft.exe_name.clear();
                }
            });

            if !cfg.custom_games.is_empty() {
                ui.add_space(6.0_f32);
                let mut remove_id = None;
                for cg in &cfg.custom_games {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&cg.name).strong().size(11.5_f32));
                        ui.label(RichText::new(&cg.exe_name).monospace().size(10.5_f32).color(TEXT_MUTED));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✕").clicked() {
                                remove_id = Some(cg.id.clone());
                            }
                            if ui.small_button("Play").clicked() {
                                let _ = cmd_tx.try_send(WorkerCmd::ActivateProfile {
                                    profile: ProfileId::Custom(cg.name.clone()),
                                    launch_game: false,
                                });
                            }
                        });
                    });
                }
                if let Some(id) = remove_id {
                    let _ = cmd_tx.try_send(WorkerCmd::RemoveCustomGame(id));
                }
            }
        });
    });

    ui.add_space(12.0_f32);

    // 4. Per-Game Background Stop List Summary
    card_frame().show(ui, |ui| {
        section_title(ui, "Background Apps Stopped in Competitive Modes");
        ui.label(
            RichText::new("Automatically closed when activating Dota 2 / CS2 / AAA Max (and relaunched on Dev / Work when enabled).")
                .size(11.0_f32)
                .color(TEXT_MUTED),
        );
        ui.add_space(6.0_f32);
        let mut changed = false;
        let known = [
            ("wallpaper64", "Wallpaper Engine (64)"),
            ("wallpaper32", "Wallpaper Engine (32)"),
            ("spotify", "Spotify"),
            ("googledrivefs", "Google Drive"),
            ("onedrive", "OneDrive"),
            ("amdrsserv", "AMD Overlay (AMDRSServ)"),
            ("amdnoisesuppression", "AMD Noise Suppression"),
            ("msedgewebview2", "Edge WebView2"),
            ("discord", "Discord"),
        ];
        ui.horizontal_wrapped(|ui| {
            for (key, label) in known {
                let mut present = cfg.gaming_stop_apps.iter().any(|s| s.eq_ignore_ascii_case(key));
                if ui.checkbox(&mut present, label).changed() {
                    if present {
                        cfg.gaming_stop_apps.push(key.into());
                    } else {
                        cfg.gaming_stop_apps.retain(|s| !s.eq_ignore_ascii_case(key));
                    }
                    changed = true;
                }
            }
        });
        changed |= ui
            .checkbox(
                &mut cfg.relaunch_stopped_apps_on_exit,
                "Relaunch stopped desktop apps when returning to Dev / Work",
            )
            .changed();
        if changed {
            let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
        }
    });
}

fn draw_launch_options_bar(ui: &mut egui::Ui, label: &str, opts: &str) {
    ui.add_space(6.0_f32);
    egui::Frame::new()
        .fill(BG_CANVAS)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(10.5_f32).color(TEXT_MUTED));
                ui.label(RichText::new(opts).monospace().size(11.0_f32).color(STATUS_INFO));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(opts.to_string());
                    }
                });
            });
        });
}

fn draw_finding_row(ui: &mut egui::Ui, f: &GameAuditFinding) {
    let col = match f.severity {
        FindingSeverity::Ok => STATUS_OK,
        FindingSeverity::Info => STATUS_INFO,
        FindingSeverity::Warn => STATUS_WARN,
    };
    let tag = match f.severity {
        FindingSeverity::Ok => "OK",
        FindingSeverity::Info => "INFO",
        FindingSeverity::Warn => "WARN",
    };
    ui.horizontal_wrapped(|ui| {
        pill_badge(ui, tag, col);
        ui.label(RichText::new(&f.title).size(11.5_f32).strong().color(TEXT_PRIMARY));
        ui.label(RichText::new(format!("— {}", f.detail)).size(11.0_f32).color(TEXT_SECONDARY));
    });
    if let Some(ref hint) = f.action_hint {
        ui.label(
            RichText::new(format!("    ↳ {hint}"))
                .size(10.5_f32)
                .color(TEXT_MUTED),
        );
    }
}
