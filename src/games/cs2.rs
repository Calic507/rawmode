use std::fs;

use crate::cleaner::DriveInfo;
use crate::games::{
    build_line_diff, drive_prefix, parse_vdf_kv, AutoexecDiff, FindingSeverity, GameAuditFinding,
    SteamDiscovery,
};

pub fn generate_autoexec(fps_max: u32) -> String {
    format!(
        r#"// RawMode v2.0 — CS2 Low-Latency CPU-Aware Autoexec
// If CPU pins at 100% while GPU < 60%, capping slightly below refresh
// keeps CPU at 80-90% and cuts input-lag spikes.
fps_max {fps_max}
fps_max_ui 60
engine_low_latency_sleep_after_client_tick true
rate 786432
r_show_build_info 0
"#
    )
}

pub fn recommended_launch_options() -> &'static str {
    "-high -novid +exec autoexec.cfg"
}

pub fn preview_diff(disc: &SteamDiscovery, fps_max_override: u32, running: bool) -> Result<AutoexecDiff, String> {
    let target = disc
        .cs2_autoexec_path()
        .ok_or_else(|| "CS2 installation not found in Steam libraries.".to_string())?;
    let fps_cap = if fps_max_override == 0 {
        disc.recommended_fps_cap()
    } else {
        fps_max_override
    };
    let existing = fs::read_to_string(&target).unwrap_or_default();
    let proposed = generate_autoexec(fps_cap);
    Ok(build_line_diff("CS2", target, &existing, &proposed, running))
}

pub fn audit_cs2(disc: &SteamDiscovery, drives: &[DriveInfo]) -> Vec<GameAuditFinding> {
    let mut findings = Vec::new();

    let Some(ref cs2_dir) = disc.cs2_dir else {
        findings.push(GameAuditFinding {
            severity: FindingSeverity::Info,
            title: "CS2 not detected".into(),
            detail: "Install Counter-Strike 2 via Steam to enable autoexec generation and video auditing.".into(),
            action_hint: None,
        });
        return findings;
    };

    if let Some(drv) = drive_prefix(cs2_dir) {
        if let Some(cur) = drives.iter().find(|d| d.letter.eq_ignore_ascii_case(&drv)) {
            findings.push(GameAuditFinding {
                severity: if cur.bus_type.eq_ignore_ascii_case("NVMe") {
                    FindingSeverity::Ok
                } else {
                    FindingSeverity::Info
                },
                title: format!("Installed on {} ({})", cur.bus_type, cur.letter),
                detail: format!("{:.1} GB free space available.", cur.free_gb),
                action_hint: None,
            });
        }
    }

    if let Some(ref cvt) = disc.cs2_video_txt {
        if let Ok(raw) = fs::read_to_string(cvt) {
            let kv = parse_vdf_kv(&raw);
            if let Some(vsync) = kv.get("setting.mat_vsync") {
                if vsync == "1" {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: "VSync is ON in cs2_video.txt".into(),
                        detail: "Disable VSync in CS2 for lowest mouse-to-photon latency.".into(),
                        action_hint: None,
                    });
                }
            }
            if let Some(fsr) = kv.get("setting.videocfg_fsr_detail") {
                if fsr != "0" {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: "FSR is enabled in CS2".into(),
                        detail: "FSR reduces clarity for distant targets and adds post-process cost.".into(),
                        action_hint: Some("Set FidelityFX Super Resolution to Disabled (Highest Quality).".into()),
                    });
                }
            }
            if let Some(dyn_sh) = kv.get("setting.videocfg_dynamic_shadows") {
                if dyn_sh == "0" {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Info,
                        title: "Dynamic Shadows = Sun Only".into(),
                        detail: "RX 6600 has spare GPU headroom: setting Dynamic Shadows to All gives competitive enemy shadow visibility.".into(),
                        action_hint: Some("Change Dynamic Shadows to 'All' in CS2 Video settings.".into()),
                    });
                }
            }
            if let Some(msaa) = kv.get("setting.msaa_samples") {
                if msaa == "8" {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Info,
                        title: "MSAA is set to 8×".into(),
                        detail: "4× MSAA gives nearly identical edge clarity at much higher GPU headroom.".into(),
                        action_hint: Some("Consider 4× MSAA for steadier 1% lows.".into()),
                    });
                }
            }
            if let Some(low_lat) = kv.get("setting.r_low_latency") {
                if low_lat == "0" {
                    findings.push(GameAuditFinding {
                        severity: FindingSeverity::Warn,
                        title: "Low Latency is disabled".into(),
                        detail: "Enable low-latency mode to shorten render queue latency.".into(),
                        action_hint: None,
                    });
                }
            }
        }
    }

    findings
}
