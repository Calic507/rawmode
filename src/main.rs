#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cleaner;
mod config;
mod games;
mod gpu;
mod monitor;
mod platform;
mod profiles;
mod snapshots;
mod ui;
mod worker;

use eframe::egui;

#[cfg(target_os = "windows")]
fn attach_parent_console_if_needed() {
    use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn handle_cli_args(args: &[String]) -> Option<bool> {
    let mut i = 1usize;
    let mut apply_gpu = false;
    let mut minimized = false;

    while i < args.len() {
        match args[i].as_str() {
            "--elevated-apply" => {
                #[cfg(target_os = "windows")]
                {
                    attach_parent_console_if_needed();
                    if let Some(path) = args.get(i + 1) {
                        match platform::windows::apply_admin_manifest_elevated(
                            std::path::Path::new(path),
                        ) {
                            Ok(m) => {
                                println!("OK: {m}");
                                return Some(true);
                            }
                            Err(e) => {
                                eprintln!("ERROR: {e}");
                                return Some(false);
                            }
                        }
                    }
                    eprintln!("Missing manifest path for --elevated-apply");
                    return Some(false);
                }
                #[cfg(not(target_os = "windows"))]
                {
                    return Some(false);
                }
            }
            "--adlx-status" => {
                #[cfg(target_os = "windows")]
                attach_parent_console_if_needed();
                let gpu = gpu::create_gpu_backend();
                if !gpu.is_supported() {
                    println!("ADLX unsupported: {}", gpu.status_message());
                    return Some(false);
                }
                let info = gpu.static_info();
                let ranges = gpu.read_ranges();
                let factory = gpu.read_factory_defaults();
                let cur = gpu.read_current().unwrap_or_default();
                let tel = gpu.read_telemetry();
                println!("=== RawMode v2.0 ADLX Status ===");
                println!("GPU: {} ({} MB {}, BIOS {})", info.name, info.vram_mb, info.vram_type, info.bios_version);
                println!("FactoryDefaults: Core={}-{} MHz, Volt={} mV, VRAM={} MHz, Power={}%",
                    factory.core_min_mhz, factory.core_max_mhz, factory.voltage_mv,
                    factory.vram_max_mhz, factory.power_limit_pct
                );
                println!("Ranges: CoreMin={}..{}, CoreMax={}..{}, Volt={}..{} mV, VRAM={}..{} MHz (step {}), Power={}..{}%, FastTiming={}, ZeroRPM={}",
                    ranges.core_min_mhz.min, ranges.core_min_mhz.max,
                    ranges.core_max_mhz.min, ranges.core_max_mhz.max,
                    ranges.voltage_mv.min, ranges.voltage_mv.max,
                    ranges.vram_max_mhz.min, ranges.vram_max_mhz.max, ranges.vram_max_mhz.step,
                    ranges.power_limit_pct.min, ranges.power_limit_pct.max,
                    ranges.supports_fast_timing, ranges.supports_zero_rpm
                );
                println!("Current: Factory={}, Core={}-{} MHz, Volt={} mV, VRAM={} MHz ({}), Power={}%, ZeroRPM={}",
                    cur.is_factory, cur.core_min_mhz, cur.core_max_mhz, cur.voltage_mv,
                    cur.vram_max_mhz, cur.mem_timing.label(), cur.power_limit_pct, cur.zero_rpm
                );
                println!("FanCurve: {:?}", cur.fan_points.iter().map(|p| format!("{}%@{}C", p.speed_pct, p.temp_c)).collect::<Vec<_>>());
                println!("Telemetry: Avail={}, Usage={:.1}%, Core={} MHz, VRAM={} MHz, Edge={:.1}C, Hotspot={:.1}C, Power={:.1}W, Fan={} RPM, Volt={} mV, VRAMUsed={} MB",
                    tel.available, tel.usage_pct, tel.core_mhz, tel.vram_mhz,
                    tel.edge_temp_c, tel.hotspot_temp_c, tel.power_w, tel.fan_rpm, tel.voltage_mv, tel.vram_used_mb
                );
                return Some(true);
            }
            "--adlx-apply" => {
                #[cfg(target_os = "windows")]
                attach_parent_console_if_needed();
                let Some(preset_name) = args.get(i + 1) else {
                    eprintln!("Missing preset name for --adlx-apply");
                    return Some(false);
                };
                let mut gpu = gpu::create_gpu_backend();
                if !gpu.is_supported() {
                    eprintln!("ADLX unsupported: {}", gpu.status_message());
                    return Some(false);
                }
                let ranges = gpu.read_ranges();
                let factory = gpu.read_factory_defaults();
                let presets = gpu::builtin_gpu_presets(&factory, &ranges);
                let Some(target) = presets.iter().find(|p| p.name.eq_ignore_ascii_case(preset_name)) else {
                    eprintln!("Preset '{preset_name}' not found.");
                    return Some(false);
                };
                match gpu.apply_tuning(&target.values) {
                    Ok(rb) => {
                        println!("ADLX_OK: Applied '{}' -> Core={}-{} MHz, Volt={} mV, VRAM={} MHz ({}), Power={}%, ZeroRPM={}",
                            target.name, rb.core_min_mhz, rb.core_max_mhz, rb.voltage_mv,
                            rb.vram_max_mhz, rb.mem_timing.label(), rb.power_limit_pct, rb.zero_rpm);
                        return Some(true);
                    }
                    Err(e) => {
                        eprintln!("ADLX_ERROR: {e}");
                        return Some(false);
                    }
                }
            }
            "--adlx-reset" => {
                #[cfg(target_os = "windows")]
                attach_parent_console_if_needed();
                let mut gpu = gpu::create_gpu_backend();
                if !gpu.is_supported() {
                    eprintln!("ADLX unsupported: {}", gpu.status_message());
                    return Some(false);
                }
                match gpu.reset_to_factory() {
                    Ok(rb) => {
                        println!("ADLX_OK: Reset to Factory (is_factory={}, Core={}-{} MHz, Volt={} mV)",
                            rb.is_factory, rb.core_min_mhz, rb.core_max_mhz, rb.voltage_mv);
                        return Some(true);
                    }
                    Err(e) => {
                        eprintln!("ADLX_ERROR: {e}");
                        return Some(false);
                    }
                }
            }
            "--adlx-set" => {
                #[cfg(target_os = "windows")]
                attach_parent_console_if_needed();
                if args.len() < i + 7 {
                    eprintln!("Usage: --adlx-set <min> <max> <volt> <vram> <fast_0_1> <pwr>");
                    return Some(false);
                }
                let mut gpu = gpu::create_gpu_backend();
                if !gpu.is_supported() {
                    eprintln!("ADLX unsupported: {}", gpu.status_message());
                    return Some(false);
                }
                let mut vals = gpu.read_current().unwrap_or_default();
                vals.core_min_mhz = args[i + 1].parse().unwrap_or(vals.core_min_mhz);
                vals.core_max_mhz = args[i + 2].parse().unwrap_or(vals.core_max_mhz);
                vals.voltage_mv = args[i + 3].parse().unwrap_or(vals.voltage_mv);
                vals.vram_max_mhz = args[i + 4].parse().unwrap_or(vals.vram_max_mhz);
                vals.mem_timing = if args[i + 5] == "1" {
                    gpu::MemoryTiming::FastTiming
                } else {
                    gpu::MemoryTiming::Default
                };
                vals.power_limit_pct = args[i + 6].parse().unwrap_or(vals.power_limit_pct);
                match gpu.apply_tuning(&vals) {
                    Ok(rb) => {
                        println!("ADLX_OK: Core={}-{} MHz, Volt={} mV, VRAM={} MHz ({}), Power={}%",
                            rb.core_min_mhz, rb.core_max_mhz, rb.voltage_mv,
                            rb.vram_max_mhz, rb.mem_timing.label(), rb.power_limit_pct);
                        return Some(true);
                    }
                    Err(e) => {
                        eprintln!("ADLX_ERROR: {e}");
                        return Some(false);
                    }
                }
            }
            "--apply-gpu" => {
                apply_gpu = true;
            }
            "--minimized" => {
                minimized = true;
            }
            _ => {}
        }
        i += 1;
    }

    if apply_gpu {
        let mut cfg = config::AppConfig::load();
        let backend = platform::create_backend();
        let events = backend.query_crash_events();
        let report = platform::evaluate_crash_watchdog(&events, cfg.last_gpu_apply_utc);
        if report.tripped {
            cfg.crash_watchdog_tripped = true;
            cfg.crash_watchdog_detail = report.detail;
            let _ = cfg.save();
            // Do NOT apply unstable OC — proceed to GUI if --minimized, else exit cleanly
        } else {
            let mut gpu = gpu::create_gpu_backend();
            if gpu.is_supported() {
                let factory = gpu.read_factory_defaults();
                let ranges = gpu.read_ranges();
                let mut presets = gpu::builtin_gpu_presets(&factory, &ranges);
                presets.extend(cfg.custom_gpu_presets.clone());
                if let Some(target) = presets.iter().find(|p| p.name.eq_ignore_ascii_case(&cfg.boot_gpu_preset)) {
                    if gpu.apply_tuning(&target.values).is_ok() {
                        cfg.last_gpu_apply_utc = Some(chrono::Utc::now());
                        let _ = cfg.save();
                    }
                }
            }
        }
        if !minimized {
            return Some(true);
        }
    }

    None
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(ok) = handle_cli_args(&args) {
        std::process::exit(if ok { 0 } else { 1 });
    }

    let cfg = config::AppConfig::load();
    let start_minimized = args.iter().any(|a| a == "--minimized") || cfg.start_minimized;

    let (rgba, w, h) = ui::theme::generate_app_icon_rgba();
    let icon = egui::IconData {
        rgba,
        width: w,
        height: h,
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RawMode v2.0 — Precision Hardware Deck")
            .with_inner_size([1180.0_f32, 760.0_f32])
            .with_min_inner_size([920.0_f32, 600.0_f32])
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "RawMode",
        options,
        Box::new(move |cc| Ok(Box::new(ui::RawModeApp::new(cc, start_minimized)))),
    )
}
