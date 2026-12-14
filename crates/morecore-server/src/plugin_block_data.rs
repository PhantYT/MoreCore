//! Offline conversion boundary for future BlockData bridge calls.
//! It owns no world, registers no Java classes, and performs no block edits.
use std::collections::BTreeSet;

use morecore_data::BlockState;

const MAX_BYTES: usize = 512;
const MAX_PROPERTIES: usize = 32;

fn word(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// Reads explicitly namespaced vanilla BlockData, with canonical defaults for
/// omitted properties. Unknown blocks/states, malformed and repeated fields
/// are rejected rather than being mapped to air or silently overwritten.
pub fn decode(input: &str) -> Option<BlockState> {
    if input.len() > MAX_BYTES {
        return None;
    }
    let input = input.strip_prefix("minecraft:")?;
    let (name, properties) = match input.split_once('[') {
        Some((name, values)) => (name, Some(values.strip_suffix(']')?)),
        None => (input, None),
    };
    if !word(name) {
        return None;
    }
    let mut state = BlockState::default_of(name)?;
    if let Some(properties) = properties {
        let mut seen = BTreeSet::new();
        for field in properties.split(',') {
            let (key, value) = field.split_once('=')?;
            if !word(key) || !word(value) || seen.len() >= MAX_PROPERTIES || !seen.insert(key) {
                return None;
            }
            state = state.with(key, value)?;
        }
    }
    Some(state)
}

/// Rejects invalid registry IDs before rendering.
pub fn encode(state: BlockState) -> Option<String> {
    state.is_valid().then(|| state.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_block_data_round_trips_java_defaults_and_native_properties() {
        let data = include_str!("../../../tools/plugin-preflight/block-data-java-1.21.11.txt");
        assert_eq!(data.lines().count(), 6);
        for row in data.lines() {
            let (input, java) = row.split_once(' ').unwrap();
            let state = decode(input).unwrap();
            assert_eq!(Some(state), decode(java));
            assert_eq!(encode(state).as_deref(), Some(java));
        }
    }

    #[test]
    fn bridge_block_data_rejects_bad_names_duplicates_and_invalid_state_ids() {
        for input in [
            "stone",
            "other:stone",
            "minecraft:stone[]",
            "minecraft:stone[other=true]",
            "minecraft:ladder[facing=east,facing=west]",
            "minecraft:ladder[facing=east,]",
            "minecraft:ladder[facing=down]",
            "minecraft:ladder[facing= east]",
            "minecraft:water[level=99]",
            "minecraft:stone{Custom:1}",
        ] {
            assert_eq!(decode(input), None, "{input}");
        }
        assert_eq!(decode(&"x".repeat(MAX_BYTES + 1)), None);
        assert_eq!(encode(BlockState(u16::MAX)), None);
    }
}
