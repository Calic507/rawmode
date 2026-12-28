use eframe::egui::{self, vec2, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::profiles::ProfileId;
use crate::ui::theme::{
    profile_accent, BG_CARD, BG_ELEVATED, BG_SIDEBAR, BORDER_HAIRLINE, STATUS_ERR, STATUS_OK,
    STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::ui::widgets::pill_badge;
use crate::worker::SharedWorkerState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Dashboard,
    Games,
    Gpu,
    CpuWindows,
    StorageRam,
    Safety,
}

impl NavTab {
    pub const ALL: &'static [(NavTab, &'static str, &'static str)] = &[
        (NavTab::Dashboard, "Dashboard", "1"),
        (NavTab::Games, "Game Profiles", "2"),
        (NavTab::Gpu, "GPU Tuning", "3"),
        (NavTab::CpuWindows, "CPU & Windows", "4"),
        (NavTab::StorageRam, "Storage & RAM", "5"),
        (NavTab::Safety, "Safety & History", "6"),
    ];
}

pub fn draw_sidebar(
    ctx: &egui::Context,
    active_tab: &mut NavTab,
    active_profile: &ProfileId,
    auto_detect: bool,
    shared: &SharedWorkerState,
) {
    let accent = profile_accent(active_profile);

    egui::SidePanel::left("rawmode_sidebar")
        .resizable(false)
        .exact_width(204.0_f32)
        .frame(
            egui::Frame::new()
                .fill(BG_SIDEBAR)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                .inner_margin(Margin::symmetric(12, 14)),
        )
        .show(ctx, |ui| {
            // Brand Header
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("RAWMODE")
                        .size(18.0_f32)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                pill_badge(ui, "v2.0", accent);
            });
            ui.add_space(4.0_f32);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(active_profile.short_name())
                        .size(11.0_f32)
                        .strong()
                        .color(accent),
                );
                ui.label(
                    RichText::new(if shared.capabilities.is_admin {
                        "· Admin"
                    } else {
                        "· User"
                    })
                    .size(10.5_f32)
                    .color(TEXT_MUTED),
                );
            });

            ui.add_space(16.0_f32);

            // Navigation Rail
            let warn_safety = shared.crash_watchdog.tripped;
            for &(tab, label, key_hint) in NavTab::ALL {
                let selected = *active_tab == tab;
                let fill = if selected {
                    BG_ELEVATED
                } else {
                    Color32::TRANSPARENT
                };
                let stroke = if selected {
                    Stroke::new(1.0_f32, accent.linear_multiply(0.7_f32))
                } else {
                    Stroke::NONE
                };

                let resp = egui::Frame::new()
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            // Active indicator bar
                            if selected {
                                let (bar, _) = ui.allocate_exact_size(
                                    vec2(3.0_f32, 16.0_f32),
                                    egui::Sense::hover(),
                                );
                                ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
                            }
                            ui.label(
                                RichText::new(label)
                                    .size(12.5_f32)
                                    .strong()
                                    .color(if selected { TEXT_PRIMARY } else { TEXT_SECONDARY }),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if tab == NavTab::Safety && warn_safety {
                                        pill_badge(ui, "!", STATUS_ERR);
                                    } else {
                                        ui.label(
                                            RichText::new(format!("^{key_hint}"))
                                                .monospace()
                                                .size(9.5_f32)
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                },
                            );
                        });
                    })
                    .response;

                if ui.interact(resp.rect, resp.id.with("nav_click"), egui::Sense::click()).clicked()
                {
                    *active_tab = tab;
                }
                ui.add_space(2.0_f32);
            }

            // Bottom Hardware Status Pill
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                egui::Frame::new()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let tel = &shared.telemetry;
                        let ghz = tel.cpu_effective_mhz as f32 / 1000.0_f32;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("CPU").size(10.0_f32).color(TEXT_MUTED));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!("{ghz:.2} GHz · {:.0}%", tel.cpu_pct))
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(TEXT_PRIMARY),
                                    );
                                },
                            );
                        });
                        if tel.gpu.available {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("GPU").size(10.0_f32).color(TEXT_MUTED));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let tc = if tel.gpu.edge_temp_c >= 82.0_f32 {
                                            STATUS_ERR
                                        } else if tel.gpu.edge_temp_c >= 70.0_f32 {
                                            STATUS_WARN
                                        } else {
                                            STATUS_OK
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "{:.0}°C · {:.0}W",
                                                tel.gpu.edge_temp_c, tel.gpu.power_w
                                            ))
                                            .monospace()
                                            .size(10.5_f32)
                                            .color(tc),
                                        );
                                    },
                                );
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("RAM").size(10.0_f32).color(TEXT_MUTED));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{:.1}/{:.0} GB",
                                            tel.mem_used_gb, tel.mem_total_gb
                                        ))
                                        .monospace()
                                        .size(10.5_f32)
                                        .color(TEXT_PRIMARY),
                                    );
                                },
                            );
                        });
                        ui.add_space(2.0_f32);
                        ui.horizontal(|ui| {
                            let col = if auto_detect { STATUS_OK } else { TEXT_MUTED };
                            ui.label(
                                RichText::new(if auto_detect {
                                    "● Auto-Game ON"
                                } else {
                                    "○ Auto-Game OFF"
                                })
                                .size(10.0_f32)
                                .color(col),
                            );
                        });
                    });
            });
        });
}
