use crate::config::AppConfig;
use crate::profiles::ProfileId;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessPriority {
    High,
    Normal,
    BelowNormal,
}

#[derive(Debug, Clone, Default)]
pub struct FanStatus {
    pub supported: bool,
    pub is_auto: bool,
    pub speed_pct: Option<f32>,
}

pub trait SystemBackend {
    fn os_label(&self) -> &'static str;
    fn apply_profile(&mut self, profile: ProfileId, cfg: &AppConfig) -> Vec<String>;
    fn set_process_priority(&self, pid: u32, priority: ProcessPriority) -> Result<String, String>;
    fn kill_process(&self, pid: u32) -> Result<String, String>;
    fn set_fan_manual(&self, pct: u8) -> Result<String, String>;
    fn set_fan_auto(&self) -> Result<String, String>;
    fn read_fan_status(&self) -> FanStatus;
    fn read_power_mode(&self) -> String;
    fn cleanup_on_exit(&mut self);
}

pub fn create_backend() -> Box<dyn SystemBackend> {
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxBackend::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsBackend::new())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        compile_error!("RawMode supports Linux and Windows.");
    }
}
