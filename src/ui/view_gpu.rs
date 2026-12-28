use crossbeam_channel::Sender;
use eframe::egui::{self, vec2, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::config::AppConfig;
use crate::gpu::{
    builtin_fan_curve_presets, GpuTuningPreset, GpuTuningValues, MemoryTiming,
};
use crate::ui::theme::{
    ACCENT_CRIMSON, BG_CANVAS, BG_CARD, BG_ELEVATED, BORDER_HAIRLINE, STATUS_INFO, STATUS_OK,
    STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::{
    card_frame, draw_fan_curve_canvas, pill_badge, section_title, toggle_switch,
};
use crate::worker::{SharedWorkerState, WorkerCmd};

pub struct GpuDraftState {
    pub values: GpuTuningValues,
    pub dirty: bool,
    pub selected_preset_label: String,
    pub new_preset_name: String,
    pub initialized: bool,
}

impl Default for GpuDraftState {
    fn default() -> Self {
        Self {
            values: GpuTuningValues::default(),
            dirty: false,
            selected_preset_label: "Custom".into(),
            new_preset_name: String::new(),
            initialized: false,
        }
    }
}

pub fn draw_gpu(
    ui: &mut egui::Ui,
    cfg: &mut AppConfig,
    shared: &SharedWorkerState,
    draft: &mut GpuDraftState,
    cmd_tx: &Sender<WorkerCmd>,
) {
    if !shared.gpu_supported {
        card_frame().show(ui, |ui| {
            section_title(ui, "AMD ADLX GPU Tuning Studio");
            ui.add_space(6.0_f32);
            pill_badge(ui, "UNAVAILABLE ON THIS HARDWARE / OS", STATUS_WARN);
            ui.add_space(8.0_f32);
            ui.label(
                RichText::new(&shared.gpu_status_msg)
                    .size(12.0_f32)
                    .color(TEXT_SECONDARY),
            );
            ui.label(
                RichText::new("On Windows with an AMD Radeon GPU and Adrenalin drivers, RawMode communicates directly with System32\\amdadlx64.dll for zero-bloat OC/UV and fan curves.")
                    .size(11.0_f32)
                    .color(TEXT_MUTED),
            );
        });
        return;
    }

    if !draft.initialized {
        draft.values = shared.gpu_current.clone();
        draft.dirty = false;
        draft.initialized = true;
    }

    let ranges = &shared.gpu_ranges;
    let tel = &shared.telemetry.gpu;

    // 1. Header Strip with GPU Identity & Live Telemetry
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    section_title(ui, &shared.gpu_info.name);
                    pill_badge(
                        ui,
                        &format!("{} MB {}", shared.gpu_info.vram_mb, shared.gpu_info.vram_type),
                        STATUS_INFO,
                    );
                    if shared.gpu_current.is_factory {
                        pill_badge(ui, "FACTORY STOCK", TEXT_MUTED);
                    } else {
                        pill_badge(ui, "TUNED", STATUS_OK);
                    }
                });
                ui.label(
                    RichText::new(format!("BIOS {} · Device ID {}", shared.gpu_info.bios_version, shared.gpu_info.device_id))
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_MUTED),
                );
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tel.available {
                    ui.label(
                        RichText::new(format!(
                            "Core {} MHz · VRAM {} MHz · {} mV · {:.0}°C / Hot {:.0}°C · {:.0}W · {} RPM",
                            tel.core_mhz,
                            tel.vram_mhz,
                            tel.voltage_mv,
                            tel.edge_temp_c,
                            tel.hotspot_temp_c,
                            tel.power_w,
                            tel.fan_rpm
                        ))
                        .monospace()
                        .size(11.0_f32)
                        .color(TEXT_PRIMARY),
                    );
                }
            });
        });
    });

    ui.add_space(12.0_f32);

    // 2. Preset Pill Selector
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            section_title(ui, "Smart Presets");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Save Current").clicked() && !draft.new_preset_name.trim().is_empty() {
                    let p = GpuTuningPreset {
                        name: draft.new_preset_name.trim().to_string(),
                        description: "User-saved custom GPU tuning preset.".into(),
                        builtin: false,
                        values: draft.values.clone(),
                    };
                    cfg.custom_gpu_presets.push(p);
                    draft.new_preset_name.clear();
                    let _ = cmd_tx.try_send(WorkerCmd::SaveConfig(cfg.clone()));
                    let _ = cmd_tx.try_send(WorkerCmd::ForceRefreshAll);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut draft.new_preset_name)
                        .hint_text("Preset name...")
                        .desired_width(130.0_f32),
                );
            });
        });
        ui.add_space(6.0_f32);
        ui.horizontal_wrapped(|ui| {
            for p in &shared.gpu_presets {
                let selected = draft.selected_preset_label == p.name;
                let btn = egui::Button::new(
                    RichText::new(&p.name)
                        .size(11.5_f32)
                        .strong()
                        .color(if selected { Color32::WHITE } else { TEXT_SECONDARY }),
                )
                .fill(if selected { ACCENT_CRIMSON.linear_multiply(0.32_f32) } else { BG_ELEVATED })
                .stroke(Stroke::new(
                    1.0_f32,
                    if selected { ACCENT_CRIMSON } else { BORDER_HAIRLINE },
                ))
                .corner_radius(CornerRadius::same(7));
                if ui.add(btn).on_hover_text(&p.description).clicked() {
                    draft.values = p.values.clone();
                    draft.selected_preset_label = p.name.clone();
                    draft.dirty = true;
                }
            }
        });
    });

    ui.add_space(12.0_f32);

    // 3. Clocks, Voltage, VRAM & Power Sliders
    ui.columns(2, |cols| {
        card_frame().show(&mut cols[0], |ui| {
            section_title(ui, "Core Clocks & Voltage");
            ui.add_space(8.0_f32);

            let mut changed = false;
            changed |= slider_row(
                ui,
                "Min Frequency",
                &mut draft.values.core_min_mhz,
                ranges.core_min_mhz.min..=ranges.core_min_mhz.max,
                "MHz",
            );
            changed |= slider_row(
                ui,
                "Max Frequency",
                &mut draft.values.core_max_mhz,
                ranges.core_max_mhz.min..=ranges.core_max_mhz.max,
                "MHz",
            );
            if draft.values.core_min_mhz > draft.values.core_max_mhz {
                draft.values.core_min_mhz = draft.values.core_max_mhz;
            }
            changed |= slider_row(
                ui,
                "Core Voltage",
                &mut draft.values.voltage_mv,
                ranges.voltage_mv.min..=ranges.voltage_mv.max,
                "mV",
            );
            ui.label(
                RichText::new("Tip: High Min Frequency (e.g. 2450 MHz) eliminates 700 MHz downclock stutters in Dota 2 / CS2.")
                    .size(10.5_f32)
                    .color(TEXT_MUTED),
            );
            if changed {
                draft.dirty = true;
                draft.selected_preset_label = "Custom".into();
            }
        });

        card_frame().show(&mut cols[1], |ui| {
            section_title(ui, "Power Limit & VRAM");
            ui.add_space(8.0_f32);

            let mut changed = false;
            changed |= slider_row(
                ui,
                "Power Limit",
                &mut draft.values.power_limit_pct,
                ranges.power_limit_pct.min..=ranges.power_limit_pct.max,
                "%",
            );
            changed |= slider_row(
                ui,
                "Max VRAM Freq",
                &mut draft.values.vram_max_mhz,
                ranges.vram_max_mhz.min..=ranges.vram_max_mhz.max,
                "MHz",
            );
            if ranges.supports_fast_timing {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Memory Timing").size(12.0_f32).color(TEXT_SECONDARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let is_fast = draft.values.mem_timing == MemoryTiming::FastTiming;
                        if ui.selectable_label(is_fast, "Fast Timing").clicked() {
                            draft.values.mem_timing = MemoryTiming::FastTiming;
                            changed = true;
                        }
                        if ui.selectable_label(!is_fast, "Default").clicked() {
                            draft.values.mem_timing = MemoryTiming::Default;
                            changed = true;
                        }
                    });
                });
            }
            if ranges.supports_zero_rpm {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Zero RPM (Idle Fan Stop)").size(12.0_f32).color(TEXT_SECONDARY));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if toggle_switch(ui, &mut draft.values.zero_rpm).changed() {
                            changed = true;
                        }
                    });
                });
            }
            if changed {
                draft.dirty = true;
                draft.selected_preset_label = "Custom".into();
            }
        });
    });

    ui.add_space(12.0_f32);

    // 4. Interactive 5-Point Fan Curve Studio
    card_frame().show(ui, |ui| {
        let fan_presets = builtin_fan_curve_presets(ranges);
        ui.horizontal_wrapped(|ui| {
            section_title(ui, "5-Point Fan Curve Studio");
            ui.add_space(8.0_f32);
            for fp in &fan_presets {
                if ui.small_button(&fp.name).clicked() {
                    draft.values.zero_rpm = fp.zero_rpm;
                    draft.values.fan_points = fp.points;
                    draft.dirty = true;
                }
            }
        });
        ui.add_space(6.0_f32);

        let live_t = if tel.available { Some(tel.edge_temp_c) } else { None };
        let live_f = if tel.available { tel.fan_pct_est } else { None };
        if draw_fan_curve_canvas(
            ui,
            &mut draft.values.fan_points,
            &ranges.fan_speed_pct,
            &ranges.fan_temp_c,
            live_t,
            live_f,
            ACCENT_CRIMSON,
        ) {
            draft.dirty = true;
        }
        ui.add_space(4.0_f32);
        ui.horizontal(|ui| {
            for (i, pt) in draft.values.fan_points.iter().enumerate() {
                ui.label(
                    RichText::new(format!("P{}: {}%@{}°C", i + 1, pt.speed_pct, pt.temp_c))
                        .monospace()
                        .size(10.5_f32)
                        .color(TEXT_MUTED),
                );
            }
        });
    });

    ui.add_space(12.0_f32);

    // 5. Sticky Apply / Discard / Reset Footer Bar
    let footer_stroke = if draft.dirty {
        Stroke::new(1.5_f32, ACCENT_CRIMSON)
    } else {
        Stroke::new(1.0_f32, BORDER_HAIRLINE)
    };
    egui::Frame::new()
        .fill(if draft.dirty { BG_ELEVATED } else { BG_CARD })
        .stroke(footer_stroke)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if draft.dirty {
                    pill_badge(ui, "UNSAVED CHANGES", ACCENT_CRIMSON);
                } else {
                    pill_badge(ui, "SYNCED WITH GPU", STATUS_OK);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Apply to GPU").strong().color(Color32::WHITE),
                            )
                            .fill(if draft.dirty { ACCENT_CRIMSON } else { Color32::from_rgb(51, 65, 85) })
                            .min_size(vec2(128.0_f32, 32.0_f32)),
                        )
                        .clicked()
                    {
                        let _ = cmd_tx.try_send(WorkerCmd::ApplyGpuTuning {
                            values: draft.values.clone(),
                            preset_label: draft.selected_preset_label.clone(),
                        });
                        draft.dirty = false;
                    }
                    if draft.dirty && ui.button("Discard").clicked() {
                        draft.values = shared.gpu_current.clone();
                        draft.dirty = false;
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Reset to Factory").color(TEXT_SECONDARY))
                                .fill(BG_CANVAS),
                        )
                        .clicked()
                    {
                        let _ = cmd_tx.try_send(WorkerCmd::ResetGpuFactory);
                        draft.selected_preset_label = "Stock / Factory Default".into();
                        draft.dirty = false;
                    }
                });
            });
        });
}

fn slider_row(
    ui: &mut egui::Ui,
    label: &str,
    val: &mut i32,
    range: std::ops::RangeInclusive<i32>,
    unit: &str,
) -> bool {
    let mut changed = false;
    let rmin = *range.start();
    let rmax = *range.end();
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.set_min_width(110.0_f32);
            ui.label(RichText::new(label).size(12.0_f32).color(TEXT_PRIMARY));
            ui.label(
                RichText::new(format!("{rmin}..{rmax} {unit}"))
                    .monospace()
                    .size(9.5_f32)
                    .color(TEXT_MUTED),
            );
        });
        changed |= ui.add(egui::Slider::new(val, range).show_value(false)).changed();
        changed |= ui
            .add(egui::DragValue::new(val).speed(1.0_f32).range(rmin..=rmax).suffix(format!(" {unit}")))
            .changed();
    });
    changed
}
