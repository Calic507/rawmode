use std::fs;

use crate::cleaner::DriveInfo;
use crate::games::{
    build_line_diff, drive_prefix, parse_vdf_kv, AutoexecDiff, FindingSeverity, GameAuditFinding,
    SteamDiscovery,
};

pub fn generate_autoexec(fps_max: u32) -> String {
    format!(
        r#"// RawMode v2.0 — Dota 2 Competitive Stutter-Free Autoexec
fps_max {fps_max}
fps_max_ui 60
engine_no_focus_sleep 0

// Strip CPU-heavy Source 2 draw calls (big 1% low boost on 6c/6t Ryzen)
dota_portrait_animate 0
dota_cheap_water 1
dota_ambient_creatures 0
dota_ambient_cloth 0
r_deferred_height_fog 0
r_deferred_simple_light 0
r_deferred_additive_pass 0
r_deferred_specular 0
r_deferred_specular_bloom 0
r_ssao 0
r_dota_allow_wind_on_trees 0
r_dota_allow_parallax_mapping 0
r_dota_normal_maps 0
r_dota_bloom_compute_shader 0
r_depth_of_field 0
r_grass_quality 0
r_dashboard_render_quality 0

// Sharp native 100% scale (no wasted FSR pass)
mat_viewportscale 1.0
r_dota_fsr_upsample 0

// Asset preload & max Source 2 network rate
dota_map_preload 1
rate 786432
cl_updaterate 30
cl_interp_ratio 1
cl_smooth 0
"#
    )
}

pub fn recommended_launch_options(use_vulkan: bool) -> &'static str {
    if use_vulkan {
        "-vulkan -high -novid -map dota +exec autoexec.cfg"
    } else {
        "-dx11 -high -novid -map dota +exec autoexec.cfg"
    }
}

pub fn preview_diff(disc: &SteamDiscovery, fps_max_override: u32, running: bool) -> Result<AutoexecDiff, String> {
    let target = disc
        .dota2_autoexec_path()
        .ok_or_else(|| "Dota 2 installation not found in Steam libraries.".to_string())?;
    let fps_cap = if fps_max_override == 0 {
        disc.recommended_fps_cap()
    } else {
        fps_max_override
    };
    let existing = fs::read_to_string(&target).unwrap_or_default();
    let proposed = generate_autoexec(fps_cap);
    Ok(build_line_diff("Dota 2", target, &existing, &proposed, running))
}

pub fn audit_dota2(disc: &SteamDiscovery, drives: &[DriveInfo]) -> Vec<GameAuditFinding> {
    let mut findings = Vec::new();

    let Some(ref dota_dir) = disc.dota2_dir else {
        findings.push(GameAuditFinding {
            severity: FindingSeverity::Info,
            title: "Dota 2 not detected".into(),
            detail: "Install Dota 2 via Steam to enable autoexec generation and video.txt auditing.".into(),
            action_hint: None,
        });
        return findings;
    };

    // Vulkan shader cache check
    if disc.dota2_vulkan_ready {
        findings.push(GameAuditFinding {
            severity: FindingSeverity::Ok,
            title: "Vulkan renderer & shader cache ready".into(),
            detail: "rendersystemvulkan.dll and fozpipelinesv6 pipeline cache were found.".into(),
            action_hint: None,
        });
    } else {
        findings.push(GameAuditFinding {
            severity: FindingSeverity::Warn,
            title: "Vulkan shader cache missing".into(),
            detail: "Vulkan DLL or shadercache\\570\\fozpipelinesv6 not detected — first launch may compile shaders.".into(),
            action_hint: Some("Switch launch option to DX11 if stutters occur on Vulkan.".into()),
        });
    }

    // Drive placement check (SATA SSD low space vs NVMe available)
    if let Some(dota_drive) = drive_prefix(dota_dir) {
        if let Some(cur) = drives.iter().find(|d| d.letter.eq_ignore_ascii_case(&dota_drive)) {
            let better_nvme = drives
                .iter()
                .find(|d| d.bus_type.eq_ignore_ascii_case("NVMe") && d.free_gb > cur.free_gb + 20.0);
            if cur.bus_type.eq_ignore_ascii_case("SATA") {
                if let Some(nvme) = better_nvme {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: format!("Dota 2 is on SATA SSD ({})", cur.letter),
                        detail: format!(
                            "Dota 2 sits on {} ({:.1} GB free) while NVMe {} has {:.1} GB free.",
                            cur.letter, cur.free_gb, nvme.letter, nvme.free_gb
                        ),
                        action_hint: Some(format!(
                            "Move Dota 2 to {} via Steam -> Properties -> Installed Files for faster asset streaming.",
                            nvme.letter
                        )),
                    });
                } else {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Info,
                        title: format!("Installed on SATA SSD ({})", cur.letter),
                        detail: format!("{:.1} GB free on {}.", cur.free_gb, cur.letter),
                        action_hint: None,
                    });
                }
            } else {
                findings.push(GameAuditFinding {
                    severity: FindingSeverity::Ok,
                    title: format!("Installed on {} ({})", cur.bus_type, cur.letter),
                    detail: format!("{:.1} GB free space available.", cur.free_gb),
                    action_hint: None,
                });
            }
        }
    }

    // video.txt audit
    if let Some(ref vt) = disc.dota2_video_txt {
        if let Ok(raw) = fs::read_to_string(vt) {
            let kv = parse_vdf_kv(&raw);
            if let Some(vsync) = kv.get("setting.mat_vsync") {
                if vsync == "1" || vsync.eq_ignore_ascii_case("true") {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: "VSync is ON in video.txt".into(),
                        detail: "VSync adds input latency and frame pacing spikes.".into(),
                        action_hint: Some("Disable VSync inside Dota 2 Video settings.".into()),
                    });
                }
            }
            if let Some(portrait) = kv.get("setting.dota_portrait_animate") {
                if portrait == "1" || portrait.eq_ignore_ascii_case("true") {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: "Animate Portrait is ON".into(),
                        detail: "Animated hero portraits cost extra Source 2 draw calls every frame.".into(),
                        action_hint: Some("Applying autoexec.cfg disables this automatically.".into()),
                    });
                }
            }
            if let Some(fsr) = kv.get("setting.r_dota_fsr_upsample") {
                if fsr == "1" || fsr.eq_ignore_ascii_case("true") {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: "FSR upscaling is active".into(),
                        detail: "On RX 6600 at 1080p, native 100% scale looks sharper without FSR overhead.".into(),
                        action_hint: Some("Turn FSR OFF in Video settings and apply autoexec.cfg.".into()),
                    });
                }
            }
            if let Some(ssao) = kv.get("setting.r_ssao") {
                if ssao == "1" || ssao.eq_ignore_ascii_case("true") {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Info,
                        title: "SSAO is enabled".into(),
                        detail: "Disabling SSAO boosts 1% lows in teamfights.".into(),
                        action_hint: Some("Apply autoexec.cfg to turn off SSAO.".into()),
                    });
                }
            }
            if let Some(scale) = kv.get("setting.mat_viewportscale") {
                if let Ok(v) = scale.parse::<f32>() {
                    if v < 0.999 {
                        findings.push(GameAuditFinding {
                            severity: FindingSeverity::Warn,
                            title: format!("Render scale is {:.2}%", v * 100.0),
                            detail: "Sub-100% viewport scale activates an extra upscaling pass.".into(),
                            action_hint: Some("Set Game Screen Render Quality to 100%.".into()),
                        });
                    }
                }
            }
        }
    } else {
        findings.push(GameAuditFinding {
            severity: FindingSeverity::Info,
            title: "video.txt not found".into(),
            detail: "Launch Dota 2 once to generate userdata video.txt.".into(),
            action_hint: None,
        });
    }

    findings
}
