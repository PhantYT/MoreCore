//! Canonical (1.21.11) ids → ids of each supported protocol version.

use morecore_types::ProtocolVersion;

use crate::{BIOME_REMAP, ENTITY_REMAP, ITEM_REMAP, ITEM_UNMAP, STATE_REMAP};

/// Block state id for `version`.
#[inline]
pub fn block_state(version: ProtocolVersion, canonical: u16) -> u16 {
    let table = STATE_REMAP[version.index()];
    if table.is_empty() {
        canonical
    } else {
        table[canonical as usize]
    }
}

/// The remap table for block states, or `None` when ids are identical (canonical version).
#[inline]
pub fn block_state_table(version: ProtocolVersion) -> Option<&'static [u16]> {
    let table = STATE_REMAP[version.index()];
    (!table.is_empty()).then_some(table)
}

/// Item id for `version`.
#[inline]
pub fn item(version: ProtocolVersion, canonical: u16) -> u16 {
    let table = ITEM_REMAP[version.index()];
    if table.is_empty() {
        canonical
    } else {
        table[canonical as usize]
    }
}

/// Canonical item id for an item id received from a client of `version`.
#[inline]
pub fn item_from(version: ProtocolVersion, id: i32) -> Option<u16> {
    let table = ITEM_UNMAP[version.index()];
    let id = u16::try_from(id).ok()?;
    if table.is_empty() {
        ((id as usize) < crate::ITEMS.len()).then_some(id)
    } else {
        table.get(id as usize).copied()
    }
}

/// Entity type id for `version`, or `None` if the type cannot be shown to that version.
#[inline]
pub fn entity_type(version: ProtocolVersion, canonical: u16) -> Option<u16> {
    let table = ENTITY_REMAP[version.index()];
    if table.is_empty() {
        return Some(canonical);
    }
    let v = table[canonical as usize];
    (v >= 0).then_some(v as u16)
}

/// Network biome id for `version`.
#[inline]
pub fn biome(version: ProtocolVersion, canonical: u16) -> u16 {
    let table = BIOME_REMAP[version.index()];
    if table.is_empty() {
        canonical
    } else {
        table[canonical as usize]
    }
}

/// Whether `version` shows the canonical item as a different item (display name should say what it is).
#[inline]
pub fn item_substituted(version: ProtocolVersion, canonical: u16) -> bool {
    let table = crate::ITEM_SUBSTITUTED[version.index()];
    !table.is_empty() && table[canonical as usize]
}

/// Whether `version` shows the canonical entity type as another type (metadata must be reduced to the
/// fields common to all entities/living entities).
#[inline]
pub fn entity_substituted(version: ProtocolVersion, canonical: u16) -> bool {
    let table = crate::ENTITY_SUBSTITUTED[version.index()];
    !table.is_empty() && table[canonical as usize]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlockState, ITEMS, item_by_name};
    use ProtocolVersion::*;

    fn state(s: &str) -> u16 {
        BlockState::parse(s).unwrap().0
    }

    #[test]
    fn known_block_ids() {
        // Stone and air ids are 1 and 0 in all versions.
        for v in ProtocolVersion::ALL {
            assert_eq!(block_state(v, state("stone")), 1);
            assert_eq!(block_state(v, state("air")), 0);
        }
        // 1.16.5 ids (data/1.16.5/blocks.json): grass_block[snowy=false] = 9, grass = 1342,
        // oak_stairs default = 1965.
        assert_eq!(block_state(V1_16_5, state("grass_block")), 9);
        assert_eq!(block_state(V1_16_5, state("short_grass")), 1342);
        assert_eq!(block_state(V1_16_5, state("oak_stairs")), 1965);
        // Properties survive: different canonical states of one block stay different.
        let a = block_state(V1_16_5, state("oak_stairs[facing=east,half=top]"));
        let b = block_state(V1_16_5, state("oak_stairs[facing=west,half=top]"));
        assert_ne!(a, b);
        // A block with identical properties in 1.21.4 and 1.21.11 keeps its state offsets.
        let s = state("redstone_wire[power=7,east=up]");
        let first = BlockState(s).block().first_state;
        assert_eq!(block_state(V1_21_4, s) - block_state(V1_21_4, first), s - first);
    }

    #[test]
    fn items_never_become_air() {
        for v in [V1_16_5, V1_21_4] {
            for id in 1..ITEMS.len() as u16 {
                assert_ne!(item(v, id), 0, "{} in {}", ITEMS[id as usize].name, v.name());
            }
        }
        let stone = item_by_name("stone").unwrap();
        assert_eq!(item_from(V1_16_5, item(V1_16_5, stone) as i32), Some(stone));
        assert!(!item_substituted(V1_16_5, stone));
        let short_grass = item_by_name("short_grass").unwrap();
        assert!(
            !item_substituted(V1_16_5, short_grass),
            "rename, not substitution"
        );
        assert_eq!(
            item_from(V1_16_5, item(V1_16_5, short_grass) as i32),
            Some(short_grass)
        );
        assert!(item_substituted(V1_16_5, item_by_name("copper_ingot").unwrap()));
        assert_eq!(item_from(V1_16_5, -1), None);
        assert_eq!(item_from(V1_16_5, 100_000), None);
    }

    #[test]
    fn entities() {
        let player = crate::entity_type_by_name("player").unwrap();
        for v in ProtocolVersion::ALL {
            assert!(entity_type(v, player).is_some());
            assert!(!entity_substituted(v, player));
        }
        let goat = crate::entity_type_by_name("goat").unwrap();
        assert!(entity_substituted(V1_16_5, goat));
        assert!(!entity_substituted(V1_21_4, goat));
        let marker = crate::entity_type_by_name("marker").unwrap();
        assert_eq!(entity_type(V1_16_5, marker), None);
    }
}
