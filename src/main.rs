#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod monitor;
mod platform;
mod profiles;
mod ui;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let backend = platform::create_backend();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RawMode — Gaming & Raw-Power Profile Manager")
            .with_inner_size([940.0, 650.0])
            .with_min_inner_size([780.0, 540.0]),
        ..Default::default()
    };

    eframe::run_native(
        "RawMode",
        options,
        Box::new(move |cc| Ok(Box::new(ui::RawModeApp::new(cc, backend)))),
    )
}
