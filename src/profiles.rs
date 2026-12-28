use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileId {
    RawGaming,
    DevWork,
    QuietChill,
}

#[derive(Debug, Clone)]
pub struct ProfileSpec {
    pub id: ProfileId,
    pub name: &'static str,
    pub tagline: &'static str,
    pub bullets: &'static [&'static str],
}

pub const PROFILES: &[ProfileSpec] = &[
    ProfileSpec {
        id: ProfileId::RawGaming,
        name: "RAW GAMING",
        tagline: "Maximum clocks, priority boost, zero distractions",
        bullets: &[
            "Power plan -> Ultimate Performance / Performance",
            "Boosts detected games to HIGH CPU priority",
            "Lowers/pauses configured background bloat",
            "Linux: Fan -> max % & 0ms animations | Win: 1ms timer",
        ],
    },
    ProfileSpec {
        id: ProfileId::DevWork,
        name: "DEV / WORK",
        tagline: "Fast multitasking for coding, browsers & Docker",
        bullets: &[
            "Power plan -> Balanced / Performance",
            "Resumes paused background services & Docker",
            "Restores normal process priorities & timer",
            "Linux: Balanced thermal curve",
        ],
    },
    ProfileSpec {
        id: ProfileId::QuietChill,
        name: "QUIET / CHILL",
        tagline: "Cool, silent, long battery for media & studying",
        bullets: &[
            "Power plan -> Power Saver",
            "Linux: Fan -> Auto thermal curve",
            "Restores normal process priorities & timer",
            "Minimizes heat and fan noise",
        ],
    },
];

impl ProfileId {
    pub fn display_name(self) -> &'static str {
        match self {
            ProfileId::RawGaming => "RAW GAMING",
            ProfileId::DevWork => "DEV / WORK",
            ProfileId::QuietChill => "QUIET / CHILL",
        }
    }
}
