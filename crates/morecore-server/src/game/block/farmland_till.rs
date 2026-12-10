//! One ordinary hoe-tilling operation; the caller checks the held item, game
//! mode, permissions, loaded observations and whether the edit can commit.

use morecore_data::{BlockState, ITEMS};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::Direction;

/// The clicked face may be up or horizontal, but not down. The block above
/// must be observed air, not simply replaceable. Coarse dirt has an extra
/// ordinary-dirt step; rooted dirt and its item drop are outside this subset.
pub(in crate::game) fn till(
    state: BlockState,
    above: Option<BlockState>,
    face: Direction,
) -> Option<BlockState> {
    if face == Direction::Down || !state.is_valid() || !above.is_some_and(|s| s.is_valid() && s.is_air()) {
        return None;
    }
    match state.block().name {
        "dirt" | "grass_block" | "dirt_path" => BlockState::default_of("farmland")?.with("moisture", "0"),
        "coarse_dirt" => BlockState::default_of("dirt"),
        _ => None,
    }
}

/// The baseline component value for a canonical singleton hoe. This is only
/// a structural check; external item data cannot prove that a tool is plain.
/// Limits were verified against Java 1.21.11's generated item report.
pub(in crate::game) fn hoe_max_damage(stack: ItemStack) -> Option<u16> {
    if stack.count != 1 {
        return None;
    }
    Some(match ITEMS.get(usize::from(stack.item))?.name {
        "wooden_hoe" => 59,
        "stone_hoe" => 131,
        "copper_hoe" => 190,
        "iron_hoe" => 250,
        "golden_hoe" => 32,
        "diamond_hoe" => 1561,
        "netherite_hoe" => 2031,
        _ => return None,
    })
}

/// Plan exactly one wear after accepted tilling. Outer None means rejected;
/// Some(None) breaks the hoe, and Some(Some(tool)) retains its new wear.
/// Only the inventory owner can attest server-trusted ordinary provenance
/// and exact selected-slot identity. Never derive this flag from a packet.
pub(in crate::game) fn wear_hoe(stack: ItemStack, server_trusted: bool) -> Option<Option<ItemStack>> {
    if !server_trusted {
        return None;
    }
    let limit = hoe_max_damage(stack)?;
    if stack.damage >= limit {
        return None;
    }
    let damage = stack.damage + 1;
    Some((damage < limit).then(|| stack.with_damage(damage)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn supported_substrates_are_dry_and_coarse_dirt_needs_two_uses() {
        for face in [Up, North, South, East, West] {
            for ordinary in ["dirt", "grass_block", "dirt_path"] {
                assert_eq!(
                    till(block(ordinary), Some(BlockState::AIR), face),
                    Some(block("farmland[moisture=0]"))
                );
            }
            let dirt = till(block("coarse_dirt"), Some(BlockState::AIR), face);
            assert_eq!(dirt, Some(block("dirt")));
            assert_eq!(
                till(dirt.unwrap(), Some(BlockState::AIR), face),
                Some(block("farmland[moisture=0]"))
            );
        }
    }

    #[test]
    fn requires_known_air_and_rejects_bottom_face_and_unsupported_types() {
        let ordinary = block("dirt");
        assert_eq!(till(ordinary, Some(BlockState::AIR), Down), None);
        for above in [
            None,
            Some(BlockState(u16::MAX)),
            Some(block("stone")),
            Some(block("short_grass")),
            Some(block("water")),
        ] {
            assert_eq!(till(ordinary, above, Up), None);
            assert_eq!(till(block("coarse_dirt"), above, East), None);
        }
        for state in [
            block("rooted_dirt"),
            block("warped_nylium"),
            block("podzol"),
            block("mud"),
            block("farmland[moisture=7]"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(till(state, Some(BlockState::AIR), Up), None);
        }
    }

    #[test]
    fn ordinary_hoe_tiers_including_copper_wear_once_and_break_exactly_at_limit() {
        for (name, limit) in [
            ("wooden_hoe", 59),
            ("stone_hoe", 131),
            ("copper_hoe", 190),
            ("iron_hoe", 250),
            ("golden_hoe", 32),
            ("diamond_hoe", 1561),
            ("netherite_hoe", 2031),
        ] {
            let item = morecore_data::item_by_name(name).unwrap();
            let tool = ItemStack::new(item, 1);
            assert_eq!(hoe_max_damage(tool), Some(limit));
            assert_eq!(wear_hoe(tool, true), Some(Some(tool.with_damage(1))));
            assert_eq!(
                wear_hoe(tool.with_damage(limit - 2), true),
                Some(Some(tool.with_damage(limit - 1)))
            );
            assert_eq!(wear_hoe(tool.with_damage(limit - 1), true), Some(None));
            assert_eq!(wear_hoe(tool.with_damage(limit), true), None);
            assert_eq!(wear_hoe(tool.with_damage(u16::MAX), true), None);
            assert_eq!(wear_hoe(tool, false), None);
        }
    }

    #[test]
    fn wear_refuses_unknown_wrong_item_and_wrong_counts() {
        let hoe = morecore_data::item_by_name("wooden_hoe").unwrap();
        let other = morecore_data::item_by_name("wooden_pickaxe").unwrap();
        for bad in [
            ItemStack::new(u16::MAX, 1),
            ItemStack::new(other, 1),
            ItemStack::new(hoe, 0),
            ItemStack::new(hoe, -1),
            ItemStack::new(hoe, 2),
        ] {
            assert_eq!(hoe_max_damage(bad), None);
            assert_eq!(wear_hoe(bad, true), None);
            assert_eq!(wear_hoe(bad, false), None);
        }
    }
}
