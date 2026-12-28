use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::gpu::{GpuTunerBackend, GpuTuningValues};
use crate::platform::SystemBackend;

static SNAP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapshotCategory {
    Registry,
    PowerPlan,
    StartupEntry,
    GameConfig,
    GpuTuning,
    AdminTweak,
}

impl SnapshotCategory {
    pub fn label(self) -> &'static str {
        match self {
            SnapshotCategory::Registry => "REGISTRY",
            SnapshotCategory::PowerPlan => "POWER",
            SnapshotCategory::StartupEntry => "STARTUP",
            SnapshotCategory::GameConfig => "GAME CFG",
            SnapshotCategory::GpuTuning => "GPU",
            SnapshotCategory::AdminTweak => "ADMIN",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegHive {
    Hkcu,
    Hklm,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegVal {
    Dword(u32),
    String(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SnapshotPayload {
    RegistryValue {
        hive: RegHive,
        subkey: String,
        name: String,
        previous: Option<RegVal>,
    },
    PowerScheme {
        previous_guid: String,
        previous_name: String,
    },
    PowerSubgroupSetting {
        scheme_guid: String,
        subgroup_guid: String,
        setting_guid: String,
        previous_ac: u32,
    },
    StartupRunEntry {
        name: String,
        previous_command: Option<String>,
    },
    FileBackup {
        target_path: String,
        backup_path: Option<String>,
        existed_before: bool,
    },
    GpuTuningState {
        previous: GpuTuningValues,
    },
    HibernationState {
        was_enabled: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotEntry {
    pub id: String,
    pub timestamp_utc: DateTime<Utc>,
    pub category: SnapshotCategory,
    pub title: String,
    pub before_summary: String,
    pub after_summary: String,
    pub reverted: bool,
    pub payload: SnapshotPayload,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SnapshotStore {
    entries: Vec<SnapshotEntry>,
}

impl SnapshotStore {
    pub fn store_path() -> PathBuf {
        let base = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
        base.join("rawmode").join("snapshots.json")
    }

    pub fn load() -> Self {
        Self::load_from(&Self::store_path())
    }

    pub fn load_from(path: &PathBuf) -> Self {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(store) = serde_json::from_str::<Self>(&raw) {
                return store;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::store_path())
    }

    pub fn save_to(&self, path: &PathBuf) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed creating snapshot dir: {e}"))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Failed serializing snapshots: {e}"))?;
        fs::write(path, json).map_err(|e| format!("Failed writing snapshots: {e}"))
    }

    pub fn new_id() -> String {
        let now = Utc::now().timestamp_millis();
        let seq = SNAP_SEQ.fetch_add(1, Ordering::Relaxed);
        format!("snap-{now}-{seq}")
    }

    pub fn record(
        &mut self,
        category: SnapshotCategory,
        title: impl Into<String>,
        before_summary: impl Into<String>,
        after_summary: impl Into<String>,
        payload: SnapshotPayload,
    ) -> String {
        let id = Self::new_id();
        self.entries.insert(
            0,
            SnapshotEntry {
                id: id.clone(),
                timestamp_utc: Utc::now(),
                category,
                title: title.into(),
                before_summary: before_summary.into(),
                after_summary: after_summary.into(),
                reverted: false,
                payload,
            },
        );
        // Cap snapshot history at 200 entries to stay ultra-light
        if self.entries.len() > 200 {
            self.entries.truncate(200);
        }
        let _ = self.save();
        id
    }

    pub fn entries(&self) -> &[SnapshotEntry] {
        &self.entries
    }

    pub fn find(&self, id: &str) -> Option<&SnapshotEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    pub fn mark_reverted(&mut self, id: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
            e.reverted = true;
            let _ = self.save();
        }
    }

    pub fn restore_snapshot(
        &mut self,
        id: &str,
        gpu_backend: &mut dyn GpuTunerBackend,
        platform_backend: &mut dyn SystemBackend,
    ) -> Result<String, String> {
        let entry = self
            .find(id)
            .cloned()
            .ok_or_else(|| format!("Snapshot '{id}' not found"))?;
        if entry.reverted {
            return Ok(format!("'{}' is already reverted", entry.title));
        }

        let msg = apply_restore_payload(&entry.payload, &entry.title, gpu_backend, platform_backend)?;
        self.mark_reverted(id);
        Ok(msg)
    }

    pub fn restore_all_unreverted(
        &mut self,
        gpu_backend: &mut dyn GpuTunerBackend,
        platform_backend: &mut dyn SystemBackend,
    ) -> Vec<Result<String, String>> {
        let ids: Vec<String> = self
            .entries
            .iter()
            .filter(|e| !e.reverted)
            .map(|e| e.id.clone())
            .collect();
        let mut results = Vec::new();
        // Entries are newest-first, so iterating in order unwinds cleanly in LIFO order
        for id in ids {
            results.push(self.restore_snapshot(&id, gpu_backend, platform_backend));
        }
        results
    }
}

pub fn apply_restore_payload(
    payload: &SnapshotPayload,
    title: &str,
    gpu_backend: &mut dyn GpuTunerBackend,
    platform_backend: &mut dyn SystemBackend,
) -> Result<String, String> {
    match payload {
        SnapshotPayload::FileBackup {
            target_path,
            backup_path,
            existed_before,
        } => {
            if *existed_before {
                let bak = backup_path
                    .as_ref()
                    .ok_or_else(|| "Missing backup path for file restore".to_string())?;
                fs::copy(bak, target_path)
                    .map_err(|e| format!("Failed restoring {target_path} from {bak}: {e}"))?;
                Ok(format!("Restored file {target_path}"))
            } else {
                let p = PathBuf::from(target_path);
                if p.exists() {
                    fs::remove_file(&p)
                        .map_err(|e| format!("Failed removing {target_path}: {e}"))?;
                }
                Ok(format!("Removed newly created {target_path}"))
            }
        }
        SnapshotPayload::GpuTuningState { previous } => {
            if previous.is_factory {
                gpu_backend.reset_to_factory()?;
                Ok("Restored GPU tuning to Factory Default".into())
            } else {
                gpu_backend.apply_tuning(previous)?;
                Ok(format!(
                    "Restored GPU tuning ({}-{} MHz, {} mV)",
                    previous.core_min_mhz, previous.core_max_mhz, previous.voltage_mv
                ))
            }
        }
        other => platform_backend.restore_snapshot_payload(other, title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::NullGpuBackend;
    use crate::platform::create_backend;

    #[test]
    fn snapshot_roundtrip_and_file_restore() {
        let dir = std::env::temp_dir().join(format!("rawmode_snap_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let store_path = dir.join("snapshots.json");
        let target = dir.join("autoexec.cfg");
        let backup = dir.join("autoexec.cfg.bak");
        fs::write(&target, "fps_max 196\n").unwrap();
        fs::write(&backup, "fps_max 120\n").unwrap();

        let mut store = SnapshotStore::default();
        let id = store.record(
            SnapshotCategory::GameConfig,
            "Dota 2 autoexec.cfg",
            "fps_max 120",
            "fps_max 196",
            SnapshotPayload::FileBackup {
                target_path: target.to_string_lossy().to_string(),
                backup_path: Some(backup.to_string_lossy().to_string()),
                existed_before: true,
            },
        );
        store.save_to(&store_path).unwrap();

        let mut loaded = SnapshotStore::load_from(&store_path);
        assert_eq!(loaded.entries().len(), 1);
        assert!(!loaded.entries()[0].reverted);

        let mut null_gpu = NullGpuBackend::new("test");
        let mut backend = create_backend();
        loaded
            .restore_snapshot(&id, &mut null_gpu, backend.as_mut())
            .unwrap();

        assert_eq!(fs::read_to_string(&target).unwrap(), "fps_max 120\n");
        assert!(loaded.find(&id).unwrap().reverted);

        let _ = fs::remove_dir_all(&dir);
    }
}
