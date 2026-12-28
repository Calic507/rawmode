use crossbeam_channel::Sender;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::platform::AdminTweakManifest;
use crate::ui::theme::{
    BG_CANVAS, BORDER_HAIRLINE, STATUS_INFO, STATUS_OK, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY,
};
use crate::ui::widgets::{card_frame, pill_badge, section_title, status_dot, toggle_switch};
use crate::worker::{SharedWorkerState, WorkerCmd};

pub struct AdminDraft {
    pub disable_mpo: bool,
    pub competitive_quantum: bool,
    pub disable_power_throttling: bool,
    pub disable_hibernation: bool,
    pub initialized: bool,
}

impl Default for AdminDraft {
    fn default() -> Self {
        Self {
            disable_mpo: true,
            competitive_quantum: true,
            disable_power_throttling: true,
            disable_hibernation: false,
            initialized: false,
        }
    }
}

pub fn draw_cpu_windows(
    ui: &mut egui::Ui,
    shared: &SharedWorkerState,
    admin_draft: &mut AdminDraft,
    cmd_tx: &Sender<WorkerCmd>,
) {
    if !shared.capabilities.supports_windows_tweaks {
        card_frame().show(ui, |ui| {
            section_title(ui, "CPU & OS Scheduler Tuning");
            ui.add_space(6.0_f32);
            ui.label(
                RichText::new(format!("Running on {}. Hidden Windows registry & powercfg GUID tweaks are Windows-only.", shared.os_label))
                    .size(12.0_f32)
                    .color(TEXT_SECONDARY),
            );
        });
        return;
    }

    let cpu = &shared.cpu_tweaks;
    let win = &shared.windows_tweaks;

    if !admin_draft.initialized && !shared.cpu_tweaks.active_scheme_name.is_empty() {
        admin_draft.disable_mpo = win.mpo_disabled;
        admin_draft.competitive_quantum = win.win32_priority_sep == 0x26;
        admin_draft.disable_power_throttling = win.power_throttling_off;
        admin_draft.disable_hibernation = !win.hibernation_enabled;
        admin_draft.initialized = true;
    }

    // 1. CPU Boost & Scheduler
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, "CPU Boost & Power Plan Scheduler");
            pill_badge(ui, "INSTANT · ZERO UAC", STATUS_OK);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Apply All Competitive CPU Tweaks").strong().color(Color32::WHITE))
                            .fill(STATUS_OK),
                    )
                    .clicked()
                {
                    let _ = cmd_tx.try_send(WorkerCmd::ApplyAllCpuTweaks);
                }
            });
        });
        ui.add_space(8.0_f32);

        // Power Scheme Selector
        ui.horizontal(|ui| {
            ui.label(RichText::new("Active Power Plan:").size(12.0_f32).color(TEXT_SECONDARY));
            let mut selected_guid = cpu.active_scheme_guid.clone();
            egui::ComboBox::from_id_salt("cpu_power_plan_cb")
                .selected_text(&cpu.active_scheme_name)
                .width(280.0_f32)
                .show_ui(ui, |ui| {
                    for s in &cpu.available_schemes {
                        if ui.selectable_value(&mut selected_guid, s.guid.clone(), &s.name).changed() {
                            let _ = cmd_tx.try_send(WorkerCmd::SetPowerScheme(s.guid.clone()));
                        }
                    }
                });
        });
        ui.add_space(8.0_f32);

        let toggles = [
            ("core_parking", "Disable Core Parking", "Keeps 100% of cores unparked for instant frame spikes.", cpu.core_parking_disabled),
            ("aggressive_boost", "Aggressive Precision Boost", "Sets PERFBOOSTMODE = 2 (Aggressive) with uncapped frequency.", cpu.aggressive_boost),
            ("fast_cppc2", "Fast CPPC2 Response", "15ms check interval & 10% ramp threshold for snappy Ryzen boost.", cpu.fast_cppc2),
            ("pcie_aspm", "PCIe ASPM Off", "Prevents PCIe link power-saving latency on GPU/NVMe.", cpu.pcie_aspm_off),
            ("usb_suspend", "USB Selective Suspend Off", "Stops USB polling/mouse micro-stutters.", cpu.usb_suspend_off),
        ];

        for (key, title, desc, cur) in toggles {
            let mut val = cur;
            ui.horizontal(|ui| {
                status_dot(ui, cur);
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(12.0_f32).strong().color(TEXT_PRIMARY));
                    ui.label(RichText::new(desc).size(10.5_f32).color(TEXT_MUTED));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut val).changed() {
                        let _ = cmd_tx.try_send(WorkerCmd::SetCpuTweak {
                            tweak: key.into(),
                            enable: val,
                        });
                    }
                });
            });
            ui.add_space(4.0_f32);
        }
    });

    ui.add_space(12.0_f32);

    // 2. Windows Gaming Tweaks (Instant vs Batched Admin)
    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "Windows Gaming (User-Scope)");
                pill_badge(ui, "INSTANT", STATUS_OK);
            });
            ui.add_space(8.0_f32);

            let mut dvr = win.gamedvr_off;
            ui.horizontal(|ui| {
                status_dot(ui, dvr);
                ui.label(RichText::new("Xbox GameDVR & Capture OFF").size(12.0_f32));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut dvr).changed() {
                        let _ = cmd_tx.try_send(WorkerCmd::SetWindowsUserTweak {
                            tweak: "gamedvr_off".into(),
                            enable: dvr,
                        });
                    }
                });
            });
            ui.add_space(6.0_f32);

            let mut gm = win.game_mode_on;
            ui.horizontal(|ui| {
                status_dot(ui, gm);
                ui.label(RichText::new("Windows Game Mode ON").size(12.0_f32));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if toggle_switch(ui, &mut gm).changed() {
                        let _ = cmd_tx.try_send(WorkerCmd::SetWindowsUserTweak {
                            tweak: "game_mode_on".into(),
                            enable: gm,
                        });
                    }
                });
            });
        });

        card_frame().show(&mut cols[1], |ui| {
            ui.horizontal(|ui| {
                section_title(ui, "System Tweaks (Batched UAC)");
                pill_badge(ui, "ADMIN · 1 PROMPT", STATUS_WARN);
            });
            ui.add_space(8.0_f32);

            ui.checkbox(
                &mut admin_draft.disable_mpo,
                format!("Disable Win11 MPO (current: {})", if win.mpo_disabled { "OFF" } else { "ON" }),
            );
            ui.checkbox(
                &mut admin_draft.competitive_quantum,
                format!("Competitive Quantum 0x26 (current: 0x{:02X})", win.win32_priority_sep),
            );
            ui.checkbox(
                &mut admin_draft.disable_power_throttling,
                format!("Disable Power Throttling (current: {})", if win.power_throttling_off { "OFF" } else { "ON" }),
            );
            let hib_note = if win.hibernation_enabled {
                format!("ON · {:.1} GB hiberfil.sys", win.hiberfil_gb)
            } else {
                "OFF".into()
            };
            ui.checkbox(&mut admin_draft.disable_hibernation, format!("Disable Hibernation ({hib_note})"));

            ui.add_space(8.0_f32);
            ui.horizontal(|ui| {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Apply Selected (1 UAC)").strong().color(Color32::WHITE))
                            .fill(STATUS_WARN),
                    )
                    .clicked()
                {
                    let m = AdminTweakManifest {
                        disable_mpo: Some(admin_draft.disable_mpo),
                        priority_separation: Some(if admin_draft.competitive_quantum { 0x26 } else { 0x02 }),
                        disable_power_throttling: Some(admin_draft.disable_power_throttling),
                        disable_hibernation: Some(admin_draft.disable_hibernation),
                    };
                    let _ = cmd_tx.try_send(WorkerCmd::ApplyAdminTweaks(m));
                }
                if ui.button("Revert Admin Defaults").clicked() {
                    let m = AdminTweakManifest {
                        disable_mpo: Some(false),
                        priority_separation: Some(0x02),
                        disable_power_throttling: Some(false),
                        disable_hibernation: Some(false),
                    };
                    let _ = cmd_tx.try_send(WorkerCmd::ApplyAdminTweaks(m));
                }
            });
        });
    });

    ui.add_space(12.0_f32);

    // 3. Reversible Startup Manager
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, "Startup App Manager (HKCU\\...\\Run)");
            pill_badge(ui, "REVERSIBLE", STATUS_INFO);
        });
        ui.add_space(6.0_f32);
        if shared.startup_entries.is_empty() {
            ui.label(RichText::new("No user startup entries found.").size(11.5_f32).color(TEXT_MUTED));
        } else {
            egui::ScrollArea::vertical().max_height(180.0_f32).show(ui, |ui| {
                for entry in &shared.startup_entries {
                    let mut en = entry.enabled;
                    ui.horizontal(|ui| {
                        status_dot(ui, en);
                        ui.label(RichText::new(&entry.name).strong().size(12.0_f32).color(TEXT_PRIMARY));
                        ui.label(
                            RichText::new(truncate_str(&entry.command, 62))
                                .monospace()
                                .size(10.0_f32)
                                .color(TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if toggle_switch(ui, &mut en).changed() {
                                let _ = cmd_tx.try_send(WorkerCmd::ToggleStartupEntry {
                                    name: entry.name.clone(),
                                    enable: en,
                                    command: Some(entry.command.clone()),
                                });
                            }
                        });
                    });
                    ui.add_space(3.0_f32);
                }
            });
        }
    });

    ui.add_space(12.0_f32);

    // 4. Read-Only Hardware & BIOS Advisor
    card_frame().show(ui, |ui| {
        let bios = &shared.bios_info;
        section_title(ui, "Hardware & BIOS Advisor (Read-Only)");
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            pill_badge(ui, &format!("Mobo: {}", if bios.motherboard.is_empty() { "Detecting..." } else { &bios.motherboard }), STATUS_INFO);
            if !bios.bios_version.is_empty() {
                pill_badge(ui, &format!("BIOS {}", bios.bios_version), TEXT_MUTED);
            }
            if bios.cores > 0 {
                pill_badge(ui, &format!("{}C / {}T", bios.cores, bios.threads), TEXT_MUTED);
            }
            if let Some(spd) = bios.ram_speed_mhz {
                pill_badge(
                    ui,
                    &format!("RAM {} MHz ({:.1} GB)", spd, bios.ram_total_gb),
                    if spd <= 2666 { STATUS_WARN } else { STATUS_OK },
                );
            }
        });
        ui.add_space(8.0_f32);
        for adv in &bios.advisories {
            let col = if adv.severity == "warn" { STATUS_WARN } else { STATUS_INFO };
            egui::Frame::new()
                .fill(BG_CANVAS)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        pill_badge(ui, if adv.severity == "warn" { "BIOS TIP" } else { "INFO" }, col);
                        ui.label(RichText::new(&adv.title).strong().size(11.5_f32).color(TEXT_PRIMARY));
                    });
                    ui.label(RichText::new(&adv.detail).size(11.0_f32).color(TEXT_SECONDARY));
                });
            ui.add_space(4.0_f32);
        }
    });
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max).collect();
        out.push('…');
        out
    }
}
