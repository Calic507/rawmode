use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProfileId {
    Dota2,
    Cs2,
    AaaMax,
    RawGaming,
    DevWork,
    QuietChill,
    Custom(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomGameProfile {
    pub id: String,
    pub name: String,
    pub exe_name: String,
    #[serde(default)]
    pub steam_app_id: Option<u32>,
    #[serde(default = "default_custom_gpu_preset")]
    pub gpu_preset: String,
    #[serde(default = "default_true")]
    pub high_priority: bool,
    #[serde(default = "default_true")]
    pub disable_auto_hdr: bool,
    #[serde(default)]
    pub stop_apps: Vec<String>,
}

fn default_custom_gpu_preset() -> String {
    "Peak Daily OC/UV".to_string()
}

fn default_true() -> bool {
    true
}

impl Default for ProfileId {
    fn default() -> Self {
        Self::DevWork
    }
}

impl ProfileId {
    pub fn display_name(&self) -> String {
        match self {
            ProfileId::Dota2 => "Dota 2 Competitive".into(),
            ProfileId::Cs2 => "CS2 Low-Latency".into(),
            ProfileId::AaaMax => "AAA / GPU-Max".into(),
            ProfileId::RawGaming => "Raw Gaming".into(),
            ProfileId::DevWork => "Dev / Work".into(),
            ProfileId::QuietChill => "Quiet / Chill".into(),
            ProfileId::Custom(name) => name.clone(),
        }
    }

    pub fn short_name(&self) -> String {
        match self {
            ProfileId::Dota2 => "Dota 2".into(),
            ProfileId::Cs2 => "CS2".into(),
            ProfileId::AaaMax => "AAA Max".into(),
            ProfileId::RawGaming => "Raw Gaming".into(),
            ProfileId::DevWork => "Dev / Work".into(),
            ProfileId::QuietChill => "Quiet".into(),
            ProfileId::Custom(name) => name.clone(),
        }
    }

    pub fn tagline(&self) -> &'static str {
        match self {
            ProfileId::Dota2 => "Stutter-free Source 2, Vulkan, high GPU min-clock",
            ProfileId::Cs2 => "Low-latency DX11, CPU-aware FPS cap, 1ms timer",
            ProfileId::AaaMax => "Full GPU OC/UV, performance fan curve, clean background",
            ProfileId::RawGaming => "Max clocks, high game priority, background throttled",
            ProfileId::DevWork => "Balanced multitasking, Docker & desktop apps resumed",
            ProfileId::QuietChill => "Power saver, Zero-RPM silent curve, cool & quiet",
            ProfileId::Custom(_) => "Custom per-game profile & hardware tuning",
        }
    }

    pub fn is_gaming(&self) -> bool {
        matches!(
            self,
            ProfileId::Dota2
                | ProfileId::Cs2
                | ProfileId::AaaMax
                | ProfileId::RawGaming
                | ProfileId::Custom(_)
        )
    }

    pub fn accent_rgb(&self) -> (u8, u8, u8) {
        match self {
            ProfileId::Dota2 => (239, 68, 68),      // #EF4444
            ProfileId::Cs2 => (245, 158, 11),       // #F59E0B
            ProfileId::AaaMax => (139, 92, 246),    // #8B5CF6
            ProfileId::RawGaming => (244, 63, 94),  // #F43F5E
            ProfileId::DevWork => (20, 184, 166),   // #14B8A6
            ProfileId::QuietChill => (56, 189, 248),// #38BDF8
            ProfileId::Custom(_) => (244, 63, 94),  // #F43F5E
        }
    }
}
