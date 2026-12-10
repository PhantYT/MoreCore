//! Server operators: `ops.json` in the vanilla format.

use std::path::{Path, PathBuf};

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

pub struct Ops {
    path: PathBuf,
    entries: Vec<OpEntry>,
    /// Level given by `/op` (`op-permission-level`).
    pub default_level: u8,
}

impl Ops {
    /// Loads `ops.json`; a missing file means no operators, a broken one is reported and ignored.
    pub fn load(dir: &Path, default_level: u8) -> Self {
        let path = dir.join("ops.json");
        let entries = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                tracing::warn!("ignoring {}: {e}", path.display());
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self {
            path,
            entries,
            default_level: default_level.clamp(1, 4),
        }
    }

    pub fn ids(&self) -> impl Iterator<Item = u128> + '_ {
        self.entries
            .iter()
            .filter(|e| e.level > 0)
            .filter_map(|e| parse_uuid(&e.uuid))
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn level(&self, uuid: u128) -> u8 {
        self.entries
            .iter()
            .find(|e| parse_uuid(&e.uuid) == Some(uuid))
            .map_or(0, |e| e.level.min(4))
    }

    pub fn set(&mut self, uuid: u128, name: &str, level: Option<u8>) {
        self.entries.retain(|e| parse_uuid(&e.uuid) != Some(uuid));
        if let Some(level) = level {
            self.entries.push(OpEntry {
                uuid: uuid_string(uuid),
                name: name.to_owned(),
                level,
                bypasses_player_limit: false,
            });
        }
        self.save();
    }

    /// Writes the file on a background thread (no disk I/O on the tick thread).
    fn save(&self) {
        let path = self.path.clone();
        let Ok(text) = serde_json::to_string_pretty(&self.entries) else {
            return;
        };
        std::thread::spawn(move || {
            if let Err(e) = std::fs::write(&path, text) {
                tracing::warn!("cannot write {}: {e}", path.display());
            }
        });
    }
}
