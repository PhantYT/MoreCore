//! Numbered registries (sound events, particles, effects, data components, metadata serializers…).

use morecore_types::ProtocolVersion;

use crate::NUMBERED_REGISTRIES;

/// Network id of `name` in `registry` (e.g. `("entity_data_serializer", "byte")`) for `version`.
pub fn id(version: ProtocolVersion, registry: &str, name: &str) -> Option<i32> {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let regs = NUMBERED_REGISTRIES[version.index()];
    let (_, entries) = regs.iter().find(|(r, _)| *r == registry)?;
    entries
        .binary_search_by(|(n, _)| n.cmp(&name))
        .ok()
        .map(|i| entries[i].1)
}

/// Name for a network id (slow path; for diagnostics and decoding rare packets).
pub fn name(version: ProtocolVersion, registry: &str, id: i32) -> Option<&'static str> {
    let regs = NUMBERED_REGISTRIES[version.index()];
    let (_, entries) = regs.iter().find(|(r, _)| *r == registry)?;
    entries.iter().find(|(_, i)| *i == id).map(|(n, _)| *n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        use ProtocolVersion::*;
        assert_eq!(id(V1_21_11, "entity_type", "player").map(|_| ()), Some(()));
        assert_eq!(id(V1_21_11, "fluid", "water"), Some(2));
        assert_eq!(id(V1_16_5, "mob_effect", "speed"), Some(1));
        assert_eq!(id(V1_21_4, "mob_effect", "speed"), Some(0));
        assert!(id(V1_21_4, "entity_data_serializer", "byte").is_some());
        assert_eq!(name(V1_21_11, "fluid", 4), Some("lava"));
    }
}
