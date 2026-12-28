use serde::{Deserialize, Serialize};

#[cfg(target_os = "windows")]
pub mod adlx_windows;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntRange {
    pub min: i32,
    pub max: i32,
    pub step: i32,
}

impl Default for IntRange {
    fn default() -> Self {
        Self {
            min: 0,
            max: 100,
            step: 1,
        }
    }
}

impl IntRange {
    pub fn clamp_snap(&self, val: i32) -> i32 {
        let clamped = val.clamp(self.min, self.max);
        let step = self.step.max(1);
        if step <= 1 {
            return clamped;
        }
        let offset = clamped - self.min;
        let snapped = ((offset as f64 / step as f64).round() as i32) * step + self.min;
        snapped.clamp(self.min, self.max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FanPoint {
    pub temp_c: i32,
    pub speed_pct: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryTiming {
    Default,
    FastTiming,
}

impl MemoryTiming {
    pub fn to_adlx_i32(self) -> i32 {
        match self {
            MemoryTiming::Default => 0,
            MemoryTiming::FastTiming => 1,
        }
    }

    pub fn from_adlx_i32(v: i32) -> Self {
        if v == 1 {
            MemoryTiming::FastTiming
        } else {
            MemoryTiming::Default
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MemoryTiming::Default => "Default",
            MemoryTiming::FastTiming => "Fast Timing",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuStaticInfo {
    pub vendor: String,
    pub name: String,
    pub vram_mb: u32,
    pub vram_type: String,
    pub bios_version: String,
    pub device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GpuTelemetry {
    pub available: bool,
    pub usage_pct: f32,
    pub core_mhz: i32,
    pub vram_mhz: i32,
    pub edge_temp_c: f32,
    pub hotspot_temp_c: f32,
    pub power_w: f32,
    pub fan_rpm: i32,
    pub fan_pct_est: Option<i32>,
    pub vram_used_mb: i32,
    pub voltage_mv: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuTuningRanges {
    pub core_min_mhz: IntRange,
    pub core_max_mhz: IntRange,
    pub voltage_mv: IntRange,
    pub vram_max_mhz: IntRange,
    pub power_limit_pct: IntRange,
    pub fan_speed_pct: IntRange,
    pub fan_temp_c: IntRange,
    pub supports_fast_timing: bool,
    pub supports_zero_rpm: bool,
}

impl Default for GpuTuningRanges {
    fn default() -> Self {
        Self {
            core_min_mhz: IntRange {
                min: 500,
                max: 2900,
                step: 1,
            },
            core_max_mhz: IntRange {
                min: 500,
                max: 2900,
                step: 1,
            },
            voltage_mv: IntRange {
                min: 700,
                max: 1150,
                step: 1,
            },
            vram_max_mhz: IntRange {
                min: 1750,
                max: 1900,
                step: 2,
            },
            power_limit_pct: IntRange {
                min: -6,
                max: 20,
                step: 1,
            },
            fan_speed_pct: IntRange {
                min: 20,
                max: 100,
                step: 1,
            },
            fan_temp_c: IntRange {
                min: 25,
                max: 100,
                step: 1,
            },
            supports_fast_timing: false,
            supports_zero_rpm: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuTuningValues {
    pub core_min_mhz: i32,
    pub core_max_mhz: i32,
    pub voltage_mv: i32,
    pub vram_max_mhz: i32,
    pub mem_timing: MemoryTiming,
    pub power_limit_pct: i32,
    pub zero_rpm: bool,
    pub fan_points: [FanPoint; 5],
    pub is_factory: bool,
}

impl Default for GpuTuningValues {
    fn default() -> Self {
        Self {
            core_min_mhz: 500,
            core_max_mhz: 2604,
            voltage_mv: 1150,
            vram_max_mhz: 1750,
            mem_timing: MemoryTiming::Default,
            power_limit_pct: 0,
            zero_rpm: true,
            fan_points: [
                FanPoint { temp_c: 35, speed_pct: 35 },
                FanPoint { temp_c: 52, speed_pct: 50 },
                FanPoint { temp_c: 65, speed_pct: 65 },
                FanPoint { temp_c: 75, speed_pct: 82 },
                FanPoint { temp_c: 83, speed_pct: 100 },
            ],
            is_factory: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuTuningPreset {
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub values: GpuTuningValues,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FanCurvePreset {
    pub name: String,
    pub zero_rpm: bool,
    pub points: [FanPoint; 5],
}

pub fn enforce_monotonic_fan_curve(
    points: &mut [FanPoint; 5],
    speed_range: &IntRange,
    temp_range: &IntRange,
) {
    let min_t = temp_range.min;
    let max_t = temp_range.max;
    let min_s = speed_range.min;
    let max_s = speed_range.max;

    for i in 0..5 {
        let mut t = points[i].temp_c.clamp(min_t, max_t);
        let mut s = points[i].speed_pct.clamp(min_s, max_s);
        if i > 0 {
            if t < points[i - 1].temp_c + 1 {
                t = (points[i - 1].temp_c + 1).min(max_t);
            }
            if s < points[i - 1].speed_pct {
                s = points[i - 1].speed_pct;
            }
        }
        points[i].temp_c = t;
        points[i].speed_pct = speed_range.clamp_snap(s);
    }
    // Pull back temperatures if they hit max_t from the left
    for i in (0..4).rev() {
        if points[i].temp_c >= points[i + 1].temp_c {
            points[i].temp_c = (points[i + 1].temp_c - 1).max(min_t);
        }
        if points[i].speed_pct > points[i + 1].speed_pct {
            points[i].speed_pct = points[i + 1].speed_pct;
        }
    }
}

pub fn builtin_fan_curve_presets(ranges: &GpuTuningRanges) -> Vec<FanCurvePreset> {
    // Calibrated for AMD RDNA2 Hotspot (Junction) temp (~15C above Edge temp)
    let mut balanced = [
        FanPoint { temp_c: 50, speed_pct: 33 },
        FanPoint { temp_c: 65, speed_pct: 42 },
        FanPoint { temp_c: 75, speed_pct: 54 },
        FanPoint { temp_c: 83, speed_pct: 68 },
        FanPoint { temp_c: 92, speed_pct: 85 },
    ];
    enforce_monotonic_fan_curve(&mut balanced, &ranges.fan_speed_pct, &ranges.fan_temp_c);

    let mut perf = [
        FanPoint { temp_c: 45, speed_pct: 35 },
        FanPoint { temp_c: 60, speed_pct: 46 },
        FanPoint { temp_c: 72, speed_pct: 58 },
        FanPoint { temp_c: 82, speed_pct: 74 },
        FanPoint { temp_c: 92, speed_pct: 95 },
    ];
    enforce_monotonic_fan_curve(&mut perf, &ranges.fan_speed_pct, &ranges.fan_temp_c);

    let mut quiet = [
        FanPoint { temp_c: 45, speed_pct: 33 },
        FanPoint { temp_c: 60, speed_pct: 38 },
        FanPoint { temp_c: 70, speed_pct: 48 },
        FanPoint { temp_c: 78, speed_pct: 62 },
        FanPoint { temp_c: 88, speed_pct: 80 },
    ];
    enforce_monotonic_fan_curve(&mut quiet, &ranges.fan_speed_pct, &ranges.fan_temp_c);

    let mut anti_rattle = [
        FanPoint { temp_c: 55, speed_pct: 45 },
        FanPoint { temp_c: 65, speed_pct: 48 },
        FanPoint { temp_c: 74, speed_pct: 55 },
        FanPoint { temp_c: 82, speed_pct: 68 },
        FanPoint { temp_c: 90, speed_pct: 82 },
    ];
    enforce_monotonic_fan_curve(&mut anti_rattle, &ranges.fan_speed_pct, &ranges.fan_temp_c);

    vec![
        FanCurvePreset {
            name: "Balanced Cooling".into(),
            zero_rpm: true,
            points: balanced,
        },
        FanCurvePreset {
            name: "Performance (Triple-Fan)".into(),
            zero_rpm: false,
            points: perf,
        },
        FanCurvePreset {
            name: "Quiet Winter".into(),
            zero_rpm: true,
            points: quiet,
        },
        FanCurvePreset {
            name: "Anti-Rattle (Sleeve-Bearing Safe)".into(),
            zero_rpm: true,
            points: anti_rattle,
        },
    ]
}

pub fn builtin_gpu_presets(
    stock: &GpuTuningValues,
    ranges: &GpuTuningRanges,
) -> Vec<GpuTuningPreset> {
    let fan_presets = builtin_fan_curve_presets(ranges);
    let balanced_fan = fan_presets[0].clone();
    let perf_fan = fan_presets[1].clone();
    let quiet_fan = fan_presets[2].clone();

    let stock_min = stock.core_min_mhz;
    let stock_max = stock.core_max_mhz;
    let stock_volt = stock.voltage_mv;
    let vram_max = ranges.vram_max_mhz.max;

    // Keep stock min-clock (e.g. 700 MHz) so RDNA2 never clock-stretches under 100% GPU/AAA/FurMark load!
    let peak = GpuTuningValues {
        core_min_mhz: stock_min,
        core_max_mhz: ranges.core_max_mhz.clamp_snap(stock_max + 56),
        voltage_mv: ranges.voltage_mv.clamp_snap(stock_volt - 65),
        vram_max_mhz: ranges.vram_max_mhz.clamp_snap(vram_max - 12),
        mem_timing: if ranges.supports_fast_timing {
            MemoryTiming::FastTiming
        } else {
            MemoryTiming::Default
        },
        power_limit_pct: ranges.power_limit_pct.max,
        zero_rpm: balanced_fan.zero_rpm,
        fan_points: balanced_fan.points,
        is_factory: false,
    };

    // High min-clock specifically for light CPU-bound esports (Dota 2 / CS2) where GPU load < 60%
    let mut esports = GpuTuningValues {
        core_min_mhz: ranges.core_min_mhz.clamp_snap(stock_max - 154),
        core_max_mhz: ranges.core_max_mhz.clamp_snap(stock_max + 56),
        voltage_mv: ranges.voltage_mv.clamp_snap(stock_volt - 65),
        vram_max_mhz: ranges.vram_max_mhz.clamp_snap(vram_max - 12),
        mem_timing: if ranges.supports_fast_timing {
            MemoryTiming::FastTiming
        } else {
            MemoryTiming::Default
        },
        power_limit_pct: ranges.power_limit_pct.max,
        zero_rpm: balanced_fan.zero_rpm,
        fan_points: balanced_fan.points,
        is_factory: false,
    };
    if esports.core_min_mhz > esports.core_max_mhz {
        esports.core_min_mhz = (esports.core_max_mhz - 100).max(ranges.core_min_mhz.min);
    }

    let agg = GpuTuningValues {
        core_min_mhz: stock_min,
        core_max_mhz: ranges.core_max_mhz.clamp_snap(stock_max + 116),
        voltage_mv: ranges.voltage_mv.clamp_snap(stock_volt - 85),
        vram_max_mhz: ranges.vram_max_mhz.clamp_snap(vram_max),
        mem_timing: if ranges.supports_fast_timing {
            MemoryTiming::FastTiming
        } else {
            MemoryTiming::Default
        },
        power_limit_pct: ranges.power_limit_pct.max,
        zero_rpm: perf_fan.zero_rpm,
        fan_points: perf_fan.points,
        is_factory: false,
    };

    let quiet_uv = GpuTuningValues {
        core_min_mhz: stock_min,
        core_max_mhz: stock_max,
        voltage_mv: ranges.voltage_mv.clamp_snap(stock_volt - 50),
        vram_max_mhz: stock.vram_max_mhz,
        mem_timing: MemoryTiming::Default,
        power_limit_pct: ranges.power_limit_pct.clamp_snap(0),
        zero_rpm: quiet_fan.zero_rpm,
        fan_points: quiet_fan.points,
        is_factory: false,
    };

    vec![
        GpuTuningPreset {
            name: "Stock / Factory Default".into(),
            description: "Resets clocks, voltage, power limit, VRAM & fan curve to factory defaults.".into(),
            builtin: true,
            values: GpuTuningValues {
                is_factory: true,
                ..stock.clone()
            },
        },
        GpuTuningPreset {
            name: "Quiet Undervolt".into(),
            description: "Stock clocks with -50 mV undervolt and quiet Zero-RPM winter fan curve.".into(),
            builtin: true,
            values: quiet_uv,
        },
        GpuTuningPreset {
            name: "Peak Daily OC/UV".into(),
            description: "Best AAA & daily FPS: +20% power limit, -65 mV UV, Fast Timing VRAM, zero clock-stretching, quiet balanced fan curve.".into(),
            builtin: true,
            values: peak,
        },
        GpuTuningPreset {
            name: "Esports High Min-Clock".into(),
            description: "Pins high min-clock for light CPU-bound games (Dota 2 / CS2) to stop 700 MHz downclock stutters. Use Peak Daily OC/UV for AAA/FurMark.".into(),
            builtin: true,
            values: esports,
        },
        GpuTuningPreset {
            name: "Aggressive Max".into(),
            description: "Silicon-dependent push: higher max clock, -85 mV UV, max VRAM. Test stability in games.".into(),
            builtin: true,
            values: agg,
        },
    ]
}

pub trait GpuTunerBackend: Send {
    fn is_supported(&self) -> bool;
    fn status_message(&self) -> &str;
    fn static_info(&self) -> &GpuStaticInfo;
    fn read_ranges(&self) -> GpuTuningRanges;
    fn read_factory_defaults(&self) -> GpuTuningValues;
    fn read_current(&self) -> Result<GpuTuningValues, String>;
    fn read_telemetry(&self) -> GpuTelemetry;
    fn apply_tuning(&mut self, values: &GpuTuningValues) -> Result<GpuTuningValues, String>;
    fn reset_to_factory(&mut self) -> Result<GpuTuningValues, String>;
}

pub struct NullGpuBackend {
    info: GpuStaticInfo,
    message: String,
}

impl NullGpuBackend {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            info: GpuStaticInfo::default(),
            message: message.into(),
        }
    }
}

impl GpuTunerBackend for NullGpuBackend {
    fn is_supported(&self) -> bool {
        false
    }

    fn status_message(&self) -> &str {
        &self.message
    }

    fn static_info(&self) -> &GpuStaticInfo {
        &self.info
    }

    fn read_ranges(&self) -> GpuTuningRanges {
        GpuTuningRanges::default()
    }

    fn read_factory_defaults(&self) -> GpuTuningValues {
        GpuTuningValues::default()
    }

    fn read_current(&self) -> Result<GpuTuningValues, String> {
        Err(self.message.clone())
    }

    fn read_telemetry(&self) -> GpuTelemetry {
        GpuTelemetry::default()
    }

    fn apply_tuning(&mut self, _values: &GpuTuningValues) -> Result<GpuTuningValues, String> {
        Err(self.message.clone())
    }

    fn reset_to_factory(&mut self) -> Result<GpuTuningValues, String> {
        Err(self.message.clone())
    }
}

pub fn create_gpu_backend() -> Box<dyn GpuTunerBackend> {
    #[cfg(target_os = "windows")]
    {
        match adlx_windows::AdlxBackend::try_init() {
            Ok(b) => Box::new(b),
            Err(reason) => Box::new(NullGpuBackend::new(reason)),
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        Box::new(NullGpuBackend::new(
            "AMD ADLX GPU Tuning is Windows-only (amdadlx64.dll).",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_snap_respects_range_and_step() {
        let r = IntRange {
            min: 1750,
            max: 1900,
            step: 2,
        };
        assert_eq!(r.clamp_snap(1700), 1750);
        assert_eq!(r.clamp_snap(1950), 1900);
        assert_eq!(r.clamp_snap(1889), 1890);
        assert_eq!(r.clamp_snap(1888), 1888);
    }

    #[test]
    fn monotonic_fan_curve_fixes_inversions() {
        let sr = IntRange { min: 25, max: 100, step: 1 };
        let tr = IntRange { min: 30, max: 95, step: 1 };
        let mut pts = [
            FanPoint { temp_c: 50, speed_pct: 60 },
            FanPoint { temp_c: 45, speed_pct: 40 },
            FanPoint { temp_c: 70, speed_pct: 50 },
            FanPoint { temp_c: 68, speed_pct: 90 },
            FanPoint { temp_c: 85, speed_pct: 80 },
        ];
        enforce_monotonic_fan_curve(&mut pts, &sr, &tr);
        for i in 1..5 {
            assert!(pts[i].temp_c > pts[i - 1].temp_c, "temp must increase");
            assert!(pts[i].speed_pct >= pts[i - 1].speed_pct, "speed must be non-decreasing");
        }
    }

    #[test]
    fn rx6600_presets_adapt_properly() {
        let stock = GpuTuningValues {
            core_min_mhz: 500,
            core_max_mhz: 2604,
            voltage_mv: 1150,
            vram_max_mhz: 1750,
            mem_timing: MemoryTiming::Default,
            power_limit_pct: 0,
            zero_rpm: true,
            fan_points: [
                FanPoint { temp_c: 40, speed_pct: 33 },
                FanPoint { temp_c: 55, speed_pct: 45 },
                FanPoint { temp_c: 65, speed_pct: 60 },
                FanPoint { temp_c: 75, speed_pct: 75 },
                FanPoint { temp_c: 85, speed_pct: 95 },
            ],
            is_factory: true,
        };
        let ranges = GpuTuningRanges {
            core_min_mhz: IntRange { min: 500, max: 2900, step: 1 },
            core_max_mhz: IntRange { min: 500, max: 2900, step: 1 },
            voltage_mv: IntRange { min: 700, max: 1150, step: 1 },
            vram_max_mhz: IntRange { min: 1750, max: 1900, step: 2 },
            power_limit_pct: IntRange { min: -6, max: 20, step: 1 },
            fan_speed_pct: IntRange { min: 25, max: 100, step: 1 },
            fan_temp_c: IntRange { min: 25, max: 100, step: 1 },
            supports_fast_timing: true,
            supports_zero_rpm: true,
        };
        let presets = builtin_gpu_presets(&stock, &ranges);
        let peak = presets.iter().find(|p| p.name == "Peak Daily OC/UV").unwrap();
        assert_eq!(peak.values.power_limit_pct, 20);
        assert_eq!(peak.values.core_min_mhz, 500);
        assert_eq!(peak.values.core_max_mhz, 2660);
        assert_eq!(peak.values.voltage_mv, 1085);
        assert_eq!(peak.values.vram_max_mhz, 1888);
        assert_eq!(peak.values.mem_timing, MemoryTiming::FastTiming);

        let esports = presets.iter().find(|p| p.name == "Esports High Min-Clock").unwrap();
        assert_eq!(esports.values.core_min_mhz, 2450);

        // Ensure presets anchored to factory stock never stack on repeated calls
        let presets_again = builtin_gpu_presets(&stock, &ranges);
        let peak_again = presets_again.iter().find(|p| p.name == "Peak Daily OC/UV").unwrap();
        assert_eq!(peak.values, peak_again.values);
    }
}
