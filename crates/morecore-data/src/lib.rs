//! Protocol and game data generated at build time from `data/` (see `build.rs`, `tools/datagen`).
//!
//! Canonical content is 1.21.11: block state, item, entity type and biome ids are 1.21.11 ids.
//! [`remap`] converts canonical ids into ids of older protocol versions.

pub mod block;
pub mod registry;
pub mod remap;

pub use block::{BlockState, light_faces_occlude};

/// A block property definition (values in vanilla order).
#[derive(Debug)]
pub struct Prop {
    pub name: &'static str,
    pub values: &'static [&'static str],
}

/// Static information about a canonical block.
#[derive(Debug)]
pub struct BlockInfo {
    pub name: &'static str,
    pub first_state: u16,
    pub default_state: u16,
    /// Indices into [`PROPS`], sorted by property name.
    pub props: &'static [u16],
    pub hardness: f32,
    pub resistance: f32,
    pub emit_light: u8,
    pub filter_light: u8,
    flags: u8,
}

impl BlockInfo {
    pub fn diggable(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn transparent(&self) -> bool {
        self.flags & 2 != 0
    }

    /// Whether the block has a collision box (approximation: non-empty bounding box).
    pub fn has_collision(&self) -> bool {
        self.flags & 4 != 0
    }

    pub fn state_count(&self) -> u16 {
        self.props().map(|p| p.values.len() as u16).product()
    }

    pub fn props(&self) -> impl ExactSizeIterator<Item = &'static Prop> + DoubleEndedIterator {
        self.props.iter().map(|&i| &PROPS[i as usize])
    }
}

/// Static information about a canonical item.
#[derive(Debug)]
pub struct ItemInfo {
    pub name: &'static str,
    pub max_stack: u8,
}

/// Static information about a canonical entity type.
#[derive(Debug)]
pub struct EntityTypeInfo {
    pub name: &'static str,
    pub width: f32,
    pub height: f32,
    pub category: &'static str,
}

/// One entry of a registry synchronized in the configuration phase.
#[derive(Debug)]
pub struct RegistryEntry {
    pub key: &'static str,
    nbt_start: usize,
    nbt_end: usize,
}

impl RegistryEntry {
    /// The entry's NBT as a compound body (entries followed by an end tag, no type/name header).
    pub fn nbt_payload(&self) -> &'static [u8] {
        &REGISTRY_NBT[self.nbt_start..self.nbt_end]
    }
}

/// A numbered (builtin) registry: name and `(entry, network id)` pairs sorted by entry name.
pub type NumberedRegistry = (&'static str, &'static [(&'static str, i32)]);

/// A registry synchronized in the configuration phase (1.20.2+), entries in network id order.
#[derive(Debug)]
pub struct SyncedRegistry {
    pub id: &'static str,
    pub entries: &'static [RegistryEntry],
}

include!(concat!(env!("OUT_DIR"), "/generated.rs"));

/// 1.16.5 Join Game dimension codec (compound body).
pub fn legacy_dimension_codec() -> &'static [u8] {
    &REGISTRY_NBT[LEGACY_CODEC.0..LEGACY_CODEC.1]
}

/// 1.16.5 dimension type element (compound body) for a dimension type name such as
/// `minecraft:overworld`.
pub fn legacy_dimension_type(name: &str) -> Option<&'static [u8]> {
    LEGACY_DIMENSION_TYPES
        .iter()
        .find(|(n, ..)| *n == name)
        .map(|&(_, s, e)| &REGISTRY_NBT[s..e])
}

/// Canonical id of the air item: a stack of it is an empty slot.
pub const AIR_ITEM: u16 = 0;

/// Canonical item id by name (`stone` or `minecraft:stone`).
pub fn item_by_name(name: &str) -> Option<u16> {
    use std::collections::HashMap;
    use std::sync::LazyLock;
    static INDEX: LazyLock<HashMap<&'static str, u16>> = LazyLock::new(|| {
        ITEMS
            .iter()
            .enumerate()
            .map(|(i, it)| (it.name, i as u16))
            .collect()
    });
    INDEX
        .get(name.strip_prefix("minecraft:").unwrap_or(name))
        .copied()
}

/// Canonical entity type id by name.
pub fn entity_type_by_name(name: &str) -> Option<u16> {
    ENTITY_TYPES
        .iter()
        .position(|e| e.name == name.strip_prefix("minecraft:").unwrap_or(name))
        .map(|i| i as u16)
}

/// Canonical biome id by name.
pub fn biome_by_name(name: &str) -> Option<u16> {
    BIOMES
        .iter()
        .position(|b| *b == name.strip_prefix("minecraft:").unwrap_or(name))
        .map(|i| i as u16)
}

/// Canonical block ids in the block tag `tag` (`replaceable` or `minecraft:replaceable`).
pub fn block_tag(tag: &str) -> Option<&'static [u16]> {
    let tag = tag.strip_prefix("minecraft:").unwrap_or(tag);
    BLOCK_TAGS
        .binary_search_by(|(name, _)| (*name).cmp(tag))
        .ok()
        .map(|i| BLOCK_TAGS[i].1)
}

/// Whether the canonical block `block` is in the block tag `tag`.
pub fn block_has_tag(block: u16, tag: &str) -> bool {
    block_tag(tag).is_some_and(|ids| ids.binary_search(&block).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_types::ProtocolVersion;
    use packets::*;

    #[test]
    fn block_tags() {
        let air = block::block_by_name("air").unwrap();
        let water = block::block_by_name("water").unwrap();
        let stone = block::block_by_name("stone").unwrap();
        assert!(block_has_tag(air, "replaceable"));
        assert!(block_has_tag(water, "minecraft:replaceable"));
        assert!(!block_has_tag(stone, "replaceable"));
        assert!(block_has_tag(stone, "mineable/pickaxe"));
        assert!(!block_has_tag(stone, "no_such_tag"));
        assert!(BLOCK_TAGS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn air_item() {
        assert_eq!(item_by_name("air"), Some(AIR_ITEM));
        for v in ProtocolVersion::ALL {
            // Air is id 0 in every version, so empty stacks remap to empty stacks.
            assert_eq!(remap::item(v, AIR_ITEM), 0);
            assert_eq!(remap::item_from(v, 0), Some(AIR_ITEM));
        }
    }

    #[test]
    fn packet_ids_match_known_values() {
        use ProtocolVersion::*;
        // Handshake / status are stable.
        assert_eq!(HandshakeC2S::SetProtocol.id(V1_16_5), Some(0));
        assert_eq!(StatusS2C::ServerInfo.id(V1_21_11), Some(0));
        // Join game ("login" in play state).
        assert_eq!(PlayS2C::Login.id(V1_16_5), Some(0x24));
        assert_eq!(PlayS2C::Login.id(V1_21_4), Some(0x2C));
        // Configuration state does not exist in 1.16.5.
        assert_eq!(ConfigurationS2C::RegistryData.id(V1_16_5), None);
        assert_eq!(ConfigurationS2C::RegistryData.id(V1_21_4), Some(0x07));
        assert_eq!(PlayC2S::from_id(V1_16_5, 0x10), Some(PlayC2S::KeepAlive));
        for v in ProtocolVersion::ALL {
            assert_eq!(
                PlayS2C::from_id(v, PlayS2C::KeepAlive.id(v).unwrap()),
                Some(PlayS2C::KeepAlive)
            );
        }
    }

    #[test]
    fn block_tables_are_consistent() {
        assert_eq!(BLOCKS[0].name, "air");
        let total: usize = BLOCKS.iter().map(|b| b.state_count() as usize).sum();
        assert_eq!(total, STATE_COUNT);
        assert_eq!(VERSION_STATE_COUNT, [17112, 27866, 29671]);
        for v in ProtocolVersion::ALL {
            let max = VERSION_STATE_COUNT[v.index()] as u16;
            for s in 0..STATE_COUNT as u16 {
                assert!(remap::block_state(v, s) < max);
            }
        }
    }

    #[test]
    fn registries_and_tags_present() {
        assert!(SYNCED_REGISTRIES[0].is_empty());
        for v in [ProtocolVersion::V1_21_4, ProtocolVersion::V1_21_11] {
            let regs = SYNCED_REGISTRIES[v.index()];
            assert!(regs.iter().any(|r| r.id == "minecraft:dimension_type"));
            for r in regs {
                for e in r.entries {
                    assert_eq!(e.nbt_payload().last(), Some(&0), "{} {}", r.id, e.key);
                }
            }
        }
        assert!(legacy_dimension_type("minecraft:overworld").is_some());
        assert!(legacy_dimension_codec().len() > 1000);
        assert!(TAGS_PACKET_BODY.iter().all(|b| b.len() > 100));
        assert_eq!(BIOMES.len(), 65);
    }
}
