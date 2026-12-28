use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, Visuals};
use std::sync::Arc;

use crate::profiles::ProfileId;

// Obsidian Precision Hardware Deck palette
pub const BG_CANVAS: Color32 = Color32::from_rgb(10, 13, 18);     // #0A0D12
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(14, 18, 25);    // #0E1219
pub const BG_CARD: Color32 = Color32::from_rgb(18, 23, 34);       // #121722
pub const BG_ELEVATED: Color32 = Color32::from_rgb(24, 32, 48);   // #182030
pub const BORDER_HAIRLINE: Color32 = Color32::from_rgb(30, 39, 56); // #1E2738

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);   // #F1F5F9
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184); // #94A3B8
pub const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);     // #64748B

pub const ACCENT_CRIMSON: Color32 = Color32::from_rgb(244, 63, 94);   // #F43F5E
#[allow(dead_code)]
pub const ACCENT_DEV: Color32 = Color32::from_rgb(20, 184, 166);      // #14B8A6
#[allow(dead_code)]
pub const ACCENT_QUIET: Color32 = Color32::from_rgb(56, 189, 248);    // #38BDF8

pub const STATUS_OK: Color32 = Color32::from_rgb(16, 185, 129);   // #10B981
pub const STATUS_WARN: Color32 = Color32::from_rgb(245, 158, 11); // #F59E0B
pub const STATUS_ERR: Color32 = Color32::from_rgb(239, 68, 68);   // #EF4444
pub const STATUS_INFO: Color32 = Color32::from_rgb(56, 189, 248); // #38BDF8

pub const CARD_RADIUS: u8 = 10;

pub fn profile_accent(id: &ProfileId) -> Color32 {
    let (r, g, b) = id.accent_rgb();
    Color32::from_rgb(r, g, b)
}

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "Inter-Regular".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/Inter-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "Inter-Medium".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/Inter-Medium.ttf"
        ))),
    );
    fonts.font_data.insert(
        "Inter-SemiBold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/Inter-SemiBold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "Inter-Bold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/Inter-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "JetBrainsMono-Regular".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/JetBrainsMono-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "JetBrainsMono-Medium".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../assets/fonts/JetBrainsMono-Medium.ttf"
        ))),
    );

    // Put Inter at front of Proportional, preserving default fonts as Unicode fallback
    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "Inter-Regular".into());
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "JetBrainsMono-Regular".into());
    }

    fonts.families.insert(
        FontFamily::Name("Inter-Medium".into()),
        vec!["Inter-Medium".into(), "Inter-Regular".into()],
    );
    fonts.families.insert(
        FontFamily::Name("Inter-SemiBold".into()),
        vec!["Inter-SemiBold".into(), "Inter-Regular".into()],
    );
    fonts.families.insert(
        FontFamily::Name("Inter-Bold".into()),
        vec!["Inter-Bold".into(), "Inter-Regular".into()],
    );
    fonts.families.insert(
        FontFamily::Name("Mono-Medium".into()),
        vec!["JetBrainsMono-Medium".into(), "JetBrainsMono-Regular".into()],
    );

    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0_f32, 8.0_f32);
    style.spacing.button_padding = egui::vec2(10.0_f32, 6.0_f32);
    style.spacing.window_margin = egui::Margin::same(12);
    style.spacing.slider_width = 180.0_f32;

    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_CARD;
    visuals.extreme_bg_color = BG_CANVAS;
    visuals.faint_bg_color = BG_SIDEBAR;
    visuals.selection.bg_fill = ACCENT_CRIMSON.linear_multiply(0.32_f32);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_CRIMSON);

    visuals.widgets.noninteractive.bg_fill = BG_CARD;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_HAIRLINE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_HAIRLINE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(33, 44, 66);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(33, 44, 66);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(71, 85, 105));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);

    visuals.widgets.active.bg_fill = ACCENT_CRIMSON;
    visuals.widgets.active.weak_bg_fill = ACCENT_CRIMSON;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_CRIMSON);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    style.visuals = visuals;
    ctx.set_style(style);
}

/// Procedural crisp 32x32 RGBA RawMode icon (rounded obsidian tile with crimson power bolt).
pub fn generate_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let dx = (x as f32 - 15.5_f32).abs();
            let dy = (y as f32 - 15.5_f32).abs();
            let corner = (dx - 10.0_f32).max(0.0_f32).hypot((dy - 10.0_f32).max(0.0_f32));
            if corner > 5.5_f32 {
                continue;
            }
            // Background obsidian tile
            let mut r = 14u8;
            let mut g = 18u8;
            let mut b = 25u8;

            // Subtle crimson border ring
            if corner > 4.2_f32 || dx > 14.2_f32 || dy > 14.2_f32 {
                r = 244;
                g = 63;
                b = 94;
            }

            // Crisp lightning/raw bolt silhouette in center
            let xf = x as f32;
            let yf = y as f32;
            let in_top_tri = yf >= 6.0_f32 && yf <= 17.5_f32 && xf >= 18.0_f32 - (yf - 6.0_f32) * 0.72_f32 && xf <= 19.5_f32 - (yf - 6.0_f32) * 0.25_f32;
            let in_bot_tri = yf >= 14.5_f32 && yf <= 26.0_f32 && xf >= 12.5_f32 + (yf - 14.5_f32) * 0.18_f32 && xf <= 22.0_f32 - (yf - 14.5_f32) * 0.72_f32;
            if in_top_tri || in_bot_tri {
                r = 244;
                g = 63;
                b = 94;
            }

            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    (rgba, size, size)
}
