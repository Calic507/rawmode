use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Margin, Mesh, Rect, RichText, Sense,
    Shape, Stroke, StrokeKind, Vec2,
};

use crate::games::{AutoexecDiff, DiffKind};
use crate::gpu::{enforce_monotonic_fan_curve, FanPoint, IntRange};
use crate::ui::theme::{
    ACCENT_CRIMSON, BG_CANVAS, BG_CARD, BG_ELEVATED, BORDER_HAIRLINE, CARD_RADIUS, STATUS_ERR,
    STATUS_INFO, STATUS_OK, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::worker::{ToastKind, WorkerCmd};

#[derive(Debug, Clone)]
pub struct ToastItem {
    pub kind: ToastKind,
    pub message: String,
    pub undo_snapshot_id: Option<String>,
    pub created_at: Instant,
}

impl ToastItem {
    pub fn is_expired(&self) -> bool {
        self.created_at.elapsed() > Duration::from_millis(4000)
    }
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(14))
}

pub fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(13.5_f32)
            .strong()
            .color(TEXT_PRIMARY),
    );
}

pub fn pill_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(color.linear_multiply(0.16_f32))
        .stroke(Stroke::new(1.0_f32, color.linear_multiply(0.55_f32)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(10.5_f32).strong().color(color));
        });
}

pub fn status_dot(ui: &mut egui::Ui, ok: bool) {
    let col = if ok { STATUS_OK } else { STATUS_WARN };
    let (rect, _) = ui.allocate_exact_size(vec2(10.0_f32, 10.0_f32), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0_f32, col);
}

pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = vec2(38.0_f32, 20.0_f32);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
    let bg = lerp_color(Color32::from_rgb(39, 49, 68), STATUS_OK, how_on);
    let painter = ui.painter();
    let radius = rect.height() * 0.5_f32;
    painter.rect_filled(rect, CornerRadius::same(radius as u8), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(radius as u8),
        Stroke::new(1.0_f32, if *on { STATUS_OK } else { BORDER_HAIRLINE }),
        StrokeKind::Inside,
    );
    let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
    let center = pos2(circle_x, rect.center().y);
    painter.circle_filled(center, radius - 3.0_f32, Color32::WHITE);
    response
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let r = egui::lerp(a.r() as f32..=b.r() as f32, t) as u8;
    let g = egui::lerp(a.g() as f32..=b.g() as f32, t) as u8;
    let bl = egui::lerp(a.b() as f32..=b.b() as f32, t) as u8;
    Color32::from_rgb(r, g, bl)
}

pub fn draw_sparkline(ui: &mut egui::Ui, values: &VecDeque<f32>, color: Color32, height: f32) {
    let desired = Vec2::new(ui.available_width(), height);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::same(6), BG_CANVAS);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, BORDER_HAIRLINE),
        StrokeKind::Inside,
    );

    // Subtle 25 / 50 / 75% grid lines
    for frac in [0.25_f32, 0.50_f32, 0.75_f32] {
        let y = rect.bottom() - frac * rect.height();
        painter.line_segment(
            [pos2(rect.left() + 1.0_f32, y), pos2(rect.right() - 1.0_f32, y)],
            Stroke::new(0.7_f32, Color32::from_rgb(24, 32, 48)),
        );
    }

    if values.len() < 2 {
        return;
    }

    let n = (values.len() - 1) as f32;
    let mut pts = Vec::with_capacity(values.len());
    for (i, &v) in values.iter().enumerate() {
        let x = rect.left() + (i as f32 / n) * rect.width();
        let norm = (v / 100.0_f32).clamp(0.0_f32, 1.0_f32);
        let y = rect.bottom() - norm * (rect.height() - 6.0_f32) - 2.0_f32;
        pts.push(pos2(x, y));
    }

    // Gradient area fill under curve
    let top_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 68);
    let bot_col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 0);
    let mut mesh = Mesh::default();
    for (i, p) in pts.iter().enumerate() {
        let base_idx = (i * 2) as u32;
        mesh.colored_vertex(*p, top_col);
        mesh.colored_vertex(pos2(p.x, rect.bottom() - 1.0_f32), bot_col);
        if i > 0 {
            let p0 = base_idx - 2;
            let p1 = base_idx - 1;
            let c0 = base_idx;
            let c1 = base_idx + 1;
            mesh.add_triangle(p0, p1, c0);
            mesh.add_triangle(p1, c1, c0);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(pts.clone(), Stroke::new(1.8_f32, color)));

    if let Some(last) = pts.last() {
        painter.circle_filled(*last, 2.8_f32, color);
    }
}

pub fn draw_fan_curve_canvas(
    ui: &mut egui::Ui,
    points: &mut [FanPoint; 5],
    speed_range: &IntRange,
    temp_range: &IntRange,
    live_temp_c: Option<f32>,
    live_fan_pct: Option<i32>,
    accent: Color32,
) -> bool {
    let mut changed = false;
    let height = 210.0_f32;
    let desired = vec2(ui.available_width().max(260.0_f32), height);
    let (full_rect, resp) = ui.allocate_exact_size(desired, Sense::click_and_drag());
    let painter = ui.painter_at(full_rect);

    painter.rect_filled(full_rect, CornerRadius::same(8), BG_CANVAS);
    painter.rect_stroke(
        full_rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, BORDER_HAIRLINE),
        StrokeKind::Inside,
    );

    let pad_l = 38.0_f32;
    let pad_r = 16.0_f32;
    let pad_t = 16.0_f32;
    let pad_b = 26.0_f32;
    let plot = Rect::from_min_max(
        pos2(full_rect.left() + pad_l, full_rect.top() + pad_t),
        pos2(full_rect.right() - pad_r, full_rect.bottom() - pad_b),
    );

    let t_min = temp_range.min.max(20) as f32;
    let t_max = temp_range.max.min(105).max(95) as f32;
    let s_min = 0.0_f32;
    let s_max = 100.0_f32;

    let to_screen = |temp: f32, spd: f32| -> egui::Pos2 {
        let tx = ((temp - t_min) / (t_max - t_min)).clamp(0.0_f32, 1.0_f32);
        let sy = ((spd - s_min) / (s_max - s_min)).clamp(0.0_f32, 1.0_f32);
        pos2(plot.left() + tx * plot.width(), plot.bottom() - sy * plot.height())
    };
    let from_screen = |p: egui::Pos2| -> (i32, i32) {
        let tx = ((p.x - plot.left()) / plot.width()).clamp(0.0_f32, 1.0_f32);
        let sy = ((plot.bottom() - p.y) / plot.height()).clamp(0.0_f32, 1.0_f32);
        let temp = (t_min + tx * (t_max - t_min)).round() as i32;
        let spd = (s_min + sy * (s_max - s_min)).round() as i32;
        (temp, spd)
    };

    // Gridlines & axis labels
    let font = FontId::monospace(10.0_f32);
    for spd in [0, 25, 50, 75, 100] {
        let y = to_screen(t_min, spd as f32).y;
        painter.line_segment(
            [pos2(plot.left(), y), pos2(plot.right(), y)],
            Stroke::new(0.8_f32, Color32::from_rgb(24, 32, 48)),
        );
        painter.text(
            pos2(full_rect.left() + 32.0_f32, y),
            Align2::RIGHT_CENTER,
            format!("{spd}%"),
            font.clone(),
            TEXT_MUTED,
        );
    }
    for temp in [30, 45, 60, 75, 90, 100] {
        if (temp as f32) < t_min || (temp as f32) > t_max {
            continue;
        }
        let x = to_screen(temp as f32, 0.0_f32).x;
        painter.line_segment(
            [pos2(x, plot.top()), pos2(x, plot.bottom())],
            Stroke::new(0.8_f32, Color32::from_rgb(24, 32, 48)),
        );
        painter.text(
            pos2(x, full_rect.bottom() - 10.0_f32),
            Align2::CENTER_CENTER,
            format!("{temp}°C"),
            font.clone(),
            TEXT_MUTED,
        );
    }

    // Determine dragged handle using egui temp memory
    let drag_id = resp.id.with("fan_drag_idx");
    let mut active_idx: Option<usize> = ui.ctx().memory(|m| m.data.get_temp(drag_id));

    let screen_pts: Vec<egui::Pos2> = points
        .iter()
        .map(|p| to_screen(p.temp_c as f32, p.speed_pct as f32))
        .collect();

    if resp.drag_started() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let nearest = screen_pts
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.distance(pos).total_cmp(&b.1.distance(pos)));
            if let Some((i, sp)) = nearest {
                if sp.distance(pos) < 26.0_f32 {
                    active_idx = Some(i);
                    ui.ctx().memory_mut(|m| m.data.insert_temp(drag_id, i));
                }
            }
        }
    }

    if resp.dragged() {
        if let (Some(i), Some(pos)) = (active_idx, resp.interact_pointer_pos()) {
            let (t, s) = from_screen(pos);
            points[i].temp_c = t.clamp(temp_range.min, temp_range.max);
            points[i].speed_pct = speed_range.clamp_snap(s);
            enforce_monotonic_fan_curve(points, speed_range, temp_range);
            changed = true;
        }
    }

    if resp.drag_stopped() {
        active_idx = None;
        ui.ctx().memory_mut(|m| m.data.remove::<usize>(drag_id));
    }

    // Draw curve (extended horizontally to plot edges)
    let mut poly = Vec::with_capacity(7);
    poly.push(pos2(plot.left(), screen_pts[0].y));
    poly.extend_from_slice(&screen_pts);
    poly.push(pos2(plot.right(), screen_pts[4].y));

    let top_fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 58);
    let bot_fill = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 0);
    let mut mesh = Mesh::default();
    for (i, p) in poly.iter().enumerate() {
        let b = (i * 2) as u32;
        mesh.colored_vertex(*p, top_fill);
        mesh.colored_vertex(pos2(p.x, plot.bottom()), bot_fill);
        if i > 0 {
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    painter.add(Shape::mesh(mesh));
    painter.add(Shape::line(poly, Stroke::new(2.2_f32, accent)));

    // Draw 5 draggable handles
    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    for (i, p) in points.iter().enumerate() {
        let sp = to_screen(p.temp_c as f32, p.speed_pct as f32);
        let hovered = pointer_pos.map(|hp| hp.distance(sp) < 14.0_f32).unwrap_or(false)
            || active_idx == Some(i);
        let rad = if hovered { 8.0_f32 } else { 6.0_f32 };
        painter.circle_filled(sp, rad + 2.0_f32, BG_CANVAS);
        painter.circle_filled(sp, rad, if hovered { Color32::WHITE } else { accent });
        painter.circle_stroke(sp, rad, Stroke::new(1.5_f32, accent));

        if hovered {
            painter.text(
                pos2(sp.x, (sp.y - 16.0_f32).max(plot.top() + 8.0_f32)),
                Align2::CENTER_CENTER,
                format!("{}% @ {}°C", p.speed_pct, p.temp_c),
                FontId::monospace(10.5_f32),
                TEXT_PRIMARY,
            );
        }
    }

    // Live pulsing GPU temp/fan dot
    if let (Some(lt), Some(lf)) = (live_temp_c, live_fan_pct) {
        if lt > 5.0_f32 {
            let lpos = to_screen(lt, lf as f32);
            let t = ui.input(|i| i.time) as f32;
            let pulse = (t * 3.0_f32).sin() * 0.5_f32 + 0.5_f32;
            painter.circle_filled(
                lpos,
                6.0_f32 + pulse * 5.0_f32,
                STATUS_INFO.linear_multiply(0.28_f32),
            );
            painter.circle_filled(lpos, 4.5_f32, STATUS_INFO);
        }
    }

    changed
}

pub fn draw_diff_modal(
    ctx: &egui::Context,
    diff_opt: &mut Option<AutoexecDiff>,
    cmd_tx: &Sender<WorkerCmd>,
) {
    let Some(diff) = diff_opt.clone() else {
        return;
    };
    let mut close = false;
    let mut confirm = false;

    egui::Window::new(format!("{} autoexec.cfg — Diff Preview", diff.game_name))
        .collapsible(false)
        .resizable(true)
        .default_width(680.0_f32)
        .anchor(Align2::CENTER_CENTER, vec2(0.0_f32, 0.0_f32))
        .frame(
            egui::Frame::new()
                .fill(BG_CARD)
                .stroke(Stroke::new(1.5_f32, BORDER_HAIRLINE))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(16)),
        )
        .show(ctx, |ui| {
            ui.label(
                RichText::new(format!("Target: {}", diff.target_path.display()))
                    .monospace()
                    .size(11.0_f32)
                    .color(TEXT_SECONDARY),
            );
            if diff.game_is_running {
                ui.add_space(4.0_f32);
                pill_badge(
                    ui,
                    "Game is currently running — restart game after saving for full effect",
                    STATUS_WARN,
                );
            }
            ui.add_space(8.0_f32);

            egui::Frame::new()
                .fill(BG_CANVAS)
                .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(340.0_f32)
                        .show(ui, |ui| {
                            for line in &diff.lines {
                                let col = match line.kind {
                                    DiffKind::Added => STATUS_OK,
                                    DiffKind::Removed => STATUS_ERR,
                                    DiffKind::Context => TEXT_MUTED,
                                };
                                ui.label(
                                    RichText::new(&line.text)
                                        .monospace()
                                        .size(11.0_f32)
                                        .color(col),
                                );
                            }
                        });
                });

            ui.add_space(10.0_f32);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Existing file is automatically backed up to .bak & Snapshots.")
                        .size(11.0_f32)
                        .color(TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Save autoexec.cfg").strong().color(Color32::WHITE))
                                .fill(STATUS_OK)
                                .min_size(vec2(138.0_f32, 30.0_f32)),
                        )
                        .clicked()
                    {
                        confirm = true;
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        });

    if confirm {
        let _ = cmd_tx.try_send(WorkerCmd::ConfirmAutoexecWrite {
            game_name: diff.game_name,
            target_path: diff.target_path,
            content: diff.proposed_content,
        });
    }
    if close {
        *diff_opt = None;
    }
}

pub fn draw_toast_stack(
    ctx: &egui::Context,
    toasts: &mut Vec<ToastItem>,
    cmd_tx: &Sender<WorkerCmd>,
) {
    toasts.retain(|t| !t.is_expired());
    if toasts.is_empty() {
        return;
    }

    let mut undo_to_send: Option<String> = None;
    let mut dismiss_idx: Option<usize> = None;

    egui::Area::new(egui::Id::new("rawmode_toast_stack"))
        .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0_f32, -16.0_f32))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.vertical(|ui| {
                for (i, t) in toasts.iter().enumerate() {
                    let accent = match t.kind {
                        ToastKind::Success => STATUS_OK,
                        ToastKind::Info => STATUS_INFO,
                        ToastKind::Warn => STATUS_WARN,
                        ToastKind::Error => STATUS_ERR,
                    };
                    egui::Frame::new()
                        .fill(BG_ELEVATED)
                        .stroke(Stroke::new(1.0_f32, accent.linear_multiply(0.7_f32)))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_max_width(360.0_f32);
                            ui.horizontal(|ui| {
                                status_dot(ui, matches!(t.kind, ToastKind::Success | ToastKind::Info));
                                ui.label(RichText::new(&t.message).size(11.5_f32).color(TEXT_PRIMARY));
                                if let Some(ref snap_id) = t.undo_snapshot_id {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Undo").size(10.5_f32).strong().color(ACCENT_CRIMSON),
                                            )
                                            .fill(Color32::TRANSPARENT),
                                        )
                                        .clicked()
                                    {
                                        undo_to_send = Some(snap_id.clone());
                                        dismiss_idx = Some(i);
                                    }
                                }
                            });
                        });
                    ui.add_space(6.0_f32);
                }
            });
        });

    if let Some(i) = dismiss_idx {
        toasts.remove(i);
    }
    if let Some(id) = undo_to_send {
        let _ = cmd_tx.try_send(WorkerCmd::RestoreSnapshot(id));
    }
}
