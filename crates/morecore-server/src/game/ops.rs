//! Server operators: `ops.json` in the vanilla format.

use std::path::Path;

use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::profile::{parse_uuid, uuid_string};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpEntry {
    uuid: String,
    name: String,
    level: u8,
    #[serde(default)]
    bypasses_player_limit: bool,
}

#[derive(Clone, Copy)]
struct OpAccess {
    level: u8,
    bypasses_player_limit: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Ops {
    entries: Vec<OpEntry>,
    access: FxHashMap<u128, OpAccess>,
}

impl Ops {
    /// Loads `ops.json`; a missing file means no operators, a broken one is reported and ignored.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("ops.json");
        let entries: Vec<OpEntry> = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("ignoring {}: {e}", path.display());
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        let mut access = FxHashMap::default();
        for entry in &entries {
            if let Some(uuid) = parse_uuid(&entry.uuid) {
                access.entry(uuid).or_insert(OpAccess {
                    level: entry.level.min(4),
                    bypasses_player_limit: entry.bypasses_player_limit,
                });
            }
        }
        Self { entries, access }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn level(&self, uuid: u128) -> u8 {
        self.access.get(&uuid).map_or(0, |entry| entry.level)
    }

    fn bypasses_player_limit(&self, uuid: u128) -> bool {
        self.access
            .get(&uuid)
            .is_some_and(|entry| entry.bypasses_player_limit)
    }

    pub fn player_limit_reached(&self, uuid: u128, online: usize, limit: u32) -> bool {
        limit > 0 && online >= limit as usize && !self.bypasses_player_limit(uuid)
    }

    pub fn set(&mut self, uuid: u128, name: &str, level: Option<u8>) {
        // A level edit should not reset independent metadata loaded from ops.json.
        // Match the same first row as the operator-level index if duplicates exist.
        let bypasses_player_limit = self.bypasses_player_limit(uuid);
        self.entries.retain(|e| parse_uuid(&e.uuid) != Some(uuid));
        if let Some(level) = level {
            self.access.insert(
                uuid,
                OpAccess {
                    level: level.min(4),
                    bypasses_player_limit,
                },
            );
            self.entries.push(OpEntry {
                uuid: uuid_string(uuid),
                name: name.to_owned(),
                level,
                bypasses_player_limit,
            });
        } else {
            self.access.remove(&uuid);
        }
    }

    /// Encodes the vanilla row format on the access writer thread.
    pub fn encode(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec_pretty(&self.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operator_level_edits_preserve_existing_slot_metadata() {
        let dir = std::env::temp_dir().join(format!("morecore-op-slot-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("ops.json");
        let uuid = uuid_string(17);
        std::fs::write(
            &file,
            format!(
                r#"[{{"uuid":"{uuid}","name":"Existing","level":4,"bypassesPlayerLimit":true}},{{"uuid":"{uuid}","name":"Duplicate","level":1,"bypassesPlayerLimit":false}}]"#
            ),
        )
        .unwrap();
        let mut ops = Ops::load(&dir);
        assert_eq!(ops.level(17), 4);
        assert!(!ops.player_limit_reached(17, 7, 7));
        assert!(ops.player_limit_reached(18, 7, 7));
        assert!(!ops.player_limit_reached(18, 6, 7));
        assert!(!ops.player_limit_reached(18, 100, 0));
        ops.set(17, "Renamed", Some(2));
        assert!(!ops.player_limit_reached(17, 7, 7));
        let changed: Vec<OpEntry> = serde_json::from_slice(&ops.encode().unwrap()).unwrap();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].name, "Renamed");
        assert_eq!(changed[0].level, 2);
        assert!(changed[0].bypasses_player_limit);
        ops.set(17, "Renamed", None);
        assert!(ops.player_limit_reached(17, 7, 7));
        ops.set(17, "Renamed", Some(3));
        assert!(ops.player_limit_reached(17, 7, 7));
        let restored: Vec<OpEntry> = serde_json::from_slice(&ops.encode().unwrap()).unwrap();
        assert_eq!(restored.len(), 1);
        assert!(!restored[0].bypasses_player_limit);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
