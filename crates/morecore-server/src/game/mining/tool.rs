//! Base timings for ordinary pickaxes on the five plain stone-family blocks.
//!
//! The caller must independently verify a stationary, dry, grounded player without modifiers and
//! that the item has ordinary trusted components (including no enchantments). This module never
//! enables tool mining or takes care of durability, drops, or effects.

use morecore_data::{BlockState, ITEMS, block_has_tag};
use morecore_protocol::packets::play::ItemStack;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PickaxeTier {
    Wood,
    Stone,
    Iron,
    Gold,
    Diamond,
    Netherite,
}

impl PickaxeTier {
    fn from_stack(tool: ItemStack) -> Option<Self> {
        if tool.count != 1 {
            return None;
        }
        let item = ITEMS.get(usize::from(tool.item))?;
        match item.name {
            "wooden_pickaxe" => Some(Self::Wood),
            "stone_pickaxe" => Some(Self::Stone),
            "iron_pickaxe" => Some(Self::Iron),
            "golden_pickaxe" => Some(Self::Gold),
            "diamond_pickaxe" => Some(Self::Diamond),
            "netherite_pickaxe" => Some(Self::Netherite),
            _ => None,
        }
    }

    /// Effective speed from the Java 1.21.11 generated item report (`minecraft:tool`).
    /// Gold is fastest, but does not harvest higher-tier blocks; no ores are admitted below.
    const fn speed(self) -> u8 {
        match self {
            Self::Wood => 2,
            Self::Stone => 4,
            Self::Iron => 6,
            Self::Gold => 12,
            Self::Diamond => 8,
            Self::Netherite => 9,
        }
    }
}

/// Check the canonical item ID and singleton count, not the item's component authenticity.
pub fn is_supported_pickaxe(tool: ItemStack) -> bool {
    PickaxeTier::from_stack(tool).is_some()
}

/// This slice covers only ordinary rocks that even the lowest pickaxe tier can harvest.
pub fn is_supported_pickaxe_target(state: BlockState) -> bool {
    state.is_valid()
        && state.block().diggable()
        && matches!(
            state.block().name,
            "stone" | "cobblestone" | "granite" | "diorite" | "andesite"
        )
        && block_has_tag(state.block_id(), "mineable/pickaxe")
}

/// Nominal whole-tick break budget: correct-tool damage per tick is speed/(30 × hardness).
/// The wrong-tool divisor from empty-hand mining is intentionally not used here. Return
/// `None` if either canonical input is outside this explicitly supported subset.
pub fn pickaxe_break_ticks(state: BlockState, tool: ItemStack) -> Option<u64> {
    let tier = PickaxeTier::from_stack(tool)?;
    if !is_supported_pickaxe_target(state) {
        return None;
    }
    let ticks = (30.0 * f64::from(state.block().hardness) / f64::from(tier.speed())).ceil();
    (1.0..=600.0).contains(&ticks).then_some(ticks as u64)
}

#[cfg(test)]
mod tests {
    use morecore_data::item_by_name;

    use super::*;

    fn item(name: &str) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), 1)
    }

    fn rock(name: &str) -> BlockState {
        BlockState::default_of(name).unwrap()
    }

    #[test]
    fn exact_base_tick_budgets_for_all_six_tool_tiers() {
        for (name, plain, cobble) in [
            ("wooden_pickaxe", 23, 30),
            ("stone_pickaxe", 12, 15),
            ("iron_pickaxe", 8, 10),
            ("golden_pickaxe", 4, 5),
            ("diamond_pickaxe", 6, 8),
            ("netherite_pickaxe", 5, 7),
        ] {
            let tool = item(name);
            assert!(is_supported_pickaxe(tool), "{name}");
            for ordinary in ["stone", "granite", "diorite", "andesite"] {
                assert_eq!(
                    pickaxe_break_ticks(rock(ordinary), tool),
                    Some(plain),
                    "{name}, {ordinary}"
                );
            }
            assert_eq!(
                pickaxe_break_ticks(rock("cobblestone"), tool),
                Some(cobble),
                "{name}"
            );
        }
    }

    #[test]
    fn rejects_other_item_types_and_bad_ids_or_counts() {
        let target = rock("stone");
        let pickaxe = item("stone_pickaxe");
        for bad in [
            item("diamond_axe"),
            item("wooden_shovel"),
            item("gold_ingot"),
            ItemStack::new(u16::MAX, 1),
            ItemStack::new(pickaxe.item, 0),
            ItemStack::new(pickaxe.item, -1),
            ItemStack::new(pickaxe.item, 2),
        ] {
            assert!(!is_supported_pickaxe(bad));
            assert_eq!(pickaxe_break_ticks(target, bad), None);
        }
    }

    #[test]
    fn effective_pickaxe_tag_does_not_add_unimplemented_blocks() {
        let diamond = item("diamond_pickaxe");
        for bad in [
            rock("diamond_ore"),
            rock("polished_granite"),
            rock("obsidian"),
            rock("cobbled_deepslate"),
            rock("bedrock"),
            rock("air"),
            BlockState(u16::MAX),
        ] {
            assert!(!is_supported_pickaxe_target(bad));
            assert_eq!(pickaxe_break_ticks(bad, diamond), None);
        }
        assert_eq!(pickaxe_break_ticks(rock("stone"), diamond), Some(6));
    }
}
