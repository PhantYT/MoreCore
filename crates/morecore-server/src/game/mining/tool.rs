//! Base timings for ordinary pickaxes on a bounded set of plain stone-family blocks.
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
    Copper,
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
            "copper_pickaxe" => Some(Self::Copper),
            "iron_pickaxe" => Some(Self::Iron),
            "golden_pickaxe" => Some(Self::Gold),
            "diamond_pickaxe" => Some(Self::Diamond),
            "netherite_pickaxe" => Some(Self::Netherite),
            _ => None,
        }
    }

    /// Default minecraft:max_damage, checked in the official Java 1.21.11 generated item report.
    const fn max_damage(self) -> u16 {
        match self {
            Self::Wood => 59,
            Self::Stone => 131,
            Self::Copper => 190,
            Self::Iron => 250,
            Self::Gold => 32,
            Self::Diamond => 1561,
            Self::Netherite => 2031,
        }
    }

    /// Effective speed from the Java 1.21.11 generated item report (`minecraft:tool`).
    /// Gold is fastest, but does not harvest higher-tier blocks.
    const fn speed(self) -> u8 {
        match self {
            Self::Wood => 2,
            Self::Stone => 4,
            Self::Copper => 5,
            Self::Iron => 6,
            Self::Gold => 12,
            Self::Diamond => 8,
            Self::Netherite => 9,
        }
    }
}

/// Default durability for a canonical singleton pickaxe, irrespective of its current wear.
pub fn pickaxe_max_damage(tool: ItemStack) -> Option<u16> {
    Some(PickaxeTier::from_stack(tool)?.max_damage())
}

/// Check the canonical ID, singleton count and wear, not the item's component authenticity.
pub fn is_supported_pickaxe(tool: ItemStack) -> bool {
    pickaxe_max_damage(tool).is_some_and(|max| tool.damage < max)
}

/// The vanilla block tag consists of plain terracotta plus sixteen dyed
/// variants. Glazed terracotta is outside this deterministic drop contract.
pub(super) fn terracotta_target(state: BlockState) -> bool {
    state.is_valid() && block_has_tag(state.block_id(), "terracotta")
}

/// Only explicitly supported full-block targets with deterministic drops.
pub fn is_supported_pickaxe_target(state: BlockState) -> bool {
    state.is_valid()
        && state.block().diggable()
        && (terracotta_target(state)
            || matches!(
                state.block().name,
                "stone"
                    | "cobblestone"
                    | "coal_ore"
                    | "diamond_ore"
                    | "iron_ore"
                    | "deepslate_iron_ore"
                    | "copper_ore"
                    | "deepslate_copper_ore"
                    | "emerald_ore"
                    | "redstone_ore"
                    | "lapis_ore"
                    | "nether_quartz_ore"
                    | "quartz_block"
                    | "quartz_bricks"
                    | "quartz_pillar"
                    | "chiseled_quartz_block"
                    | "smooth_quartz"
                    | "nether_gold_ore"
                    | "smooth_stone"
                    | "granite"
                    | "diorite"
                    | "andesite"
                    | "stone_bricks"
                    | "polished_andesite"
                    | "polished_granite"
                    | "polished_diorite"
                    | "cracked_stone_bricks"
                    | "mossy_stone_bricks"
                    | "chiseled_stone_bricks"
                    | "basalt"
                    | "polished_basalt"
                    | "blackstone"
                    | "polished_blackstone"
                    | "polished_blackstone_bricks"
                    | "cracked_polished_blackstone_bricks"
                    | "chiseled_polished_blackstone"
                    | "nether_bricks"
                    | "red_nether_bricks"
                    | "prismarine"
                    | "prismarine_bricks"
                    | "dark_prismarine"
                    | "chiseled_nether_bricks"
                    | "cracked_nether_bricks"
                    | "end_stone"
                    | "end_stone_bricks"
                    | "deepslate"
                    | "cobbled_deepslate"
                    | "polished_deepslate"
                    | "deepslate_bricks"
                    | "deepslate_tiles"
                    | "obsidian"
                    | "crying_obsidian"
                    | "ancient_debris"
                    | "iron_block"
                    | "lapis_block"
                    | "gold_block"
                    | "diamond_block"
                    | "emerald_block"
                    | "redstone_block"
                    | "netherite_block"
            ))
        && block_has_tag(state.block_id(), "mineable/pickaxe")
}

/// The experimental path does not mutate terrain for a wrong tool. Both timing and
/// loot consult this same policy; a faster gold pickaxe never harvests these blocks.
pub(super) fn can_harvest(state: BlockState, tool: ItemStack) -> bool {
    if !is_supported_pickaxe(tool) || !is_supported_pickaxe_target(state) {
        return false;
    }
    let id = state.block_id();
    let tier = PickaxeTier::from_stack(tool);
    // Canonical 1.21.11 harvest tags, shared by these storage blocks on all three
    // supported protocol versions. Check highest first so overlapping tags are
    // still restrictive. Gold has wood's harvest level despite its speed.
    if block_has_tag(id, "needs_diamond_tool") {
        matches!(tier, Some(PickaxeTier::Diamond | PickaxeTier::Netherite))
    } else if block_has_tag(id, "needs_iron_tool") {
        matches!(
            tier,
            Some(PickaxeTier::Iron | PickaxeTier::Diamond | PickaxeTier::Netherite)
        )
    } else if block_has_tag(id, "needs_stone_tool") {
        !matches!(tier, Some(PickaxeTier::Wood | PickaxeTier::Gold))
    } else {
        true
    }
}

/// Nominal whole-tick break budget: correct-tool damage per tick is speed/(30 × hardness).
/// The wrong-tool divisor from empty-hand mining is intentionally not used here. Return
/// `None` if either canonical input is outside this explicitly supported subset.
pub fn pickaxe_break_ticks(state: BlockState, tool: ItemStack) -> Option<u64> {
    if !can_harvest(state, tool) {
        return None;
    }
    let tier = PickaxeTier::from_stack(tool)?;
    // These four full blocks have nominal hardness 0.8: using their f32
    // approximation as f64 would round correct divisors (e.g. 24/2) up a tick.
    if matches!(
        state.block().name,
        "quartz_block" | "quartz_bricks" | "quartz_pillar" | "chiseled_quartz_block"
    ) {
        return Some(24u64.div_ceil(u64::from(tier.speed())));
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
    fn polished_blackstone_full_blocks_have_exact_mining_budgets() {
        for (name, wood, stone, gold) in [
            ("polished_blackstone", 30, 15, 5),
            ("polished_blackstone_bricks", 23, 12, 4),
            ("cracked_polished_blackstone_bricks", 23, 12, 4),
            ("chiseled_polished_blackstone", 23, 12, 4),
        ] {
            let block = rock(name);
            assert_eq!(pickaxe_break_ticks(block, item("wooden_pickaxe")), Some(wood));
            assert_eq!(pickaxe_break_ticks(block, item("stone_pickaxe")), Some(stone));
            assert_eq!(pickaxe_break_ticks(block, item("golden_pickaxe")), Some(gold));
        }
        for name in [
            "gilded_blackstone",
            "polished_blackstone_slab",
            "polished_blackstone_brick_wall",
        ] {
            assert_eq!(pickaxe_break_ticks(rock(name), item("golden_pickaxe")), None);
        }
    }

    #[test]
    fn exact_prismarine_family_budgets_and_nonfamily_refusals() {
        for name in ["prismarine", "prismarine_bricks", "dark_prismarine"] {
            let block = rock(name);
            assert_eq!(pickaxe_break_ticks(block, item("wooden_pickaxe")), Some(23));
            assert_eq!(pickaxe_break_ticks(block, item("stone_pickaxe")), Some(12));
            assert_eq!(pickaxe_break_ticks(block, item("golden_pickaxe")), Some(4));
        }
        for name in ["sea_lantern", "prismarine_slab", "prismarine_wall"] {
            assert_eq!(pickaxe_break_ticks(rock(name), item("golden_pickaxe")), None);
        }
    }

    #[test]
    fn terracotta_accepts_any_trusted_tier_but_not_lookalike_glazed_or_clay() {
        for block in [
            "terracotta",
            "red_terracotta",
            "light_blue_terracotta",
            "black_terracotta",
        ] {
            assert_eq!(pickaxe_break_ticks(rock(block), item("wooden_pickaxe")), Some(19));
            assert_eq!(pickaxe_break_ticks(rock(block), item("golden_pickaxe")), Some(4));
        }
        for block in ["red_glazed_terracotta", "clay", "red_concrete"] {
            assert!(!terracotta_target(rock(block)), "{block}");
            assert_eq!(pickaxe_break_ticks(rock(block), item("golden_pickaxe")), None);
        }
    }

    #[test]
    fn exact_base_tick_budgets_for_all_supported_tool_tiers() {
        for (name, plain, cobble) in [
            ("wooden_pickaxe", 23, 30),
            ("stone_pickaxe", 12, 15),
            ("copper_pickaxe", 9, 12),
            ("iron_pickaxe", 8, 10),
            ("golden_pickaxe", 4, 5),
            ("diamond_pickaxe", 6, 8),
            ("netherite_pickaxe", 5, 7),
        ] {
            let tool = item(name);
            assert!(is_supported_pickaxe(tool), "{name}");
            for ordinary in [
                "stone",
                "granite",
                "diorite",
                "andesite",
                "stone_bricks",
                "polished_andesite",
                "polished_granite",
                "polished_diorite",
                "cracked_stone_bricks",
                "mossy_stone_bricks",
                "chiseled_stone_bricks",
                "blackstone",
            ] {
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
            assert_eq!(
                pickaxe_break_ticks(rock("smooth_stone"), tool),
                Some(cobble),
                "{name}: smooth stone and cobble both have hardness 2"
            );
        }
    }

    #[test]
    fn basalt_uses_its_own_hardness_for_ordinary_pickaxes() {
        for (name, ticks) in [
            ("wooden_pickaxe", 19),
            ("stone_pickaxe", 10),
            ("copper_pickaxe", 8),
            ("iron_pickaxe", 7),
            ("golden_pickaxe", 4),
            ("diamond_pickaxe", 5),
            ("netherite_pickaxe", 5),
        ] {
            for target in ["basalt", "polished_basalt"] {
                assert_eq!(
                    pickaxe_break_ticks(rock(target), item(name)),
                    Some(ticks),
                    "{name}, {target}",
                );
            }
        }
        assert!(!is_supported_pickaxe_target(rock("gilded_blackstone")));
    }

    #[test]
    fn end_stone_and_its_bricks_use_hardness_three_for_all_pickaxes() {
        for (name, ticks) in [
            ("wooden_pickaxe", 45),
            ("stone_pickaxe", 23),
            ("copper_pickaxe", 18),
            ("iron_pickaxe", 15),
            ("golden_pickaxe", 8),
            ("diamond_pickaxe", 12),
            ("netherite_pickaxe", 10),
        ] {
            for target in ["end_stone", "end_stone_bricks"] {
                assert_eq!(
                    pickaxe_break_ticks(rock(target), item(name)),
                    Some(ticks),
                    "{name}, {target}",
                );
            }
        }
        assert!(!is_supported_pickaxe_target(rock("purpur_block")));
    }

    #[test]
    fn mineral_storage_blocks_apply_their_harvest_level_and_hardness() {
        for (target, correct, expected, rejected) in [
            ("iron_block", "stone_pickaxe", 38, "golden_pickaxe"),
            ("lapis_block", "copper_pickaxe", 18, "wooden_pickaxe"),
            ("gold_block", "iron_pickaxe", 15, "copper_pickaxe"),
            ("diamond_block", "iron_pickaxe", 25, "stone_pickaxe"),
            ("emerald_block", "iron_pickaxe", 25, "golden_pickaxe"),
            ("redstone_block", "wooden_pickaxe", 75, "iron_shovel"),
            ("netherite_block", "diamond_pickaxe", 188, "iron_pickaxe"),
        ] {
            let state = rock(target);
            assert_eq!(
                pickaxe_break_ticks(state, item(correct)),
                Some(expected),
                "{target}"
            );
            assert_eq!(pickaxe_break_ticks(state, item(rejected)), None, "{target}");
        }
    }

    #[test]
    fn exact_full_quartz_budgets_exclude_partial_blocks_and_wrong_tools() {
        for name in [
            "quartz_block",
            "quartz_bricks",
            "quartz_pillar",
            "chiseled_quartz_block",
        ] {
            let state = rock(name);
            assert_eq!(pickaxe_break_ticks(state, item("wooden_pickaxe")), Some(12));
            assert_eq!(pickaxe_break_ticks(state, item("stone_pickaxe")), Some(6));
            assert_eq!(pickaxe_break_ticks(state, item("diamond_pickaxe")), Some(3));
            assert_eq!(pickaxe_break_ticks(state, item("golden_pickaxe")), Some(2));
            assert_eq!(pickaxe_break_ticks(state, item("wooden_axe")), None);
        }
        let smooth = rock("smooth_quartz");
        assert_eq!(pickaxe_break_ticks(smooth, item("wooden_pickaxe")), Some(30));
        assert_eq!(pickaxe_break_ticks(smooth, item("golden_pickaxe")), Some(5));
        for name in [
            "quartz_slab",
            "quartz_stairs",
            "smooth_quartz_slab",
            "smooth_quartz_stairs",
        ] {
            assert_eq!(pickaxe_break_ticks(rock(name), item("wooden_pickaxe")), None);
        }
    }

    #[test]
    fn full_nether_bricks_have_the_same_tick_budget_for_every_tier() {
        for (name, ticks) in [
            ("wooden_pickaxe", 30),
            ("stone_pickaxe", 15),
            ("copper_pickaxe", 12),
            ("iron_pickaxe", 10),
            ("golden_pickaxe", 5),
            ("diamond_pickaxe", 8),
            ("netherite_pickaxe", 7),
        ] {
            for target in [
                "nether_bricks",
                "red_nether_bricks",
                "chiseled_nether_bricks",
                "cracked_nether_bricks",
            ] {
                let state = rock(target);
                assert!(is_supported_pickaxe_target(state));
                assert_eq!(
                    pickaxe_break_ticks(state, item(name)),
                    Some(ticks),
                    "{name}, {target}"
                );
                assert_eq!(pickaxe_break_ticks(state, item("wooden_axe")), None);
            }
        }
        // The narrower full-cube slice does not opt in decorative partial blocks or
        // netherrack, which can use the vanilla client's immediate START-only path.
        for target in ["nether_brick_fence", "red_nether_brick_slab", "netherrack"] {
            assert!(!is_supported_pickaxe_target(rock(target)), "{target}");
        }
    }

    #[test]
    fn deepslate_and_cobbled_deepslate_have_distinct_break_budgets() {
        for (name, base, cobbled) in [
            ("wooden_pickaxe", 45, 53),
            ("stone_pickaxe", 23, 27),
            ("copper_pickaxe", 18, 21),
            ("iron_pickaxe", 15, 18),
            ("golden_pickaxe", 8, 9),
            ("diamond_pickaxe", 12, 14),
            ("netherite_pickaxe", 10, 12),
        ] {
            let held = item(name);
            for axis in ["x", "y", "z"] {
                let state = rock("deepslate").with("axis", axis).unwrap();
                assert_eq!(pickaxe_break_ticks(state, held), Some(base), "{name}, {axis}");
            }
            assert_eq!(
                pickaxe_break_ticks(rock("cobbled_deepslate"), held),
                Some(cobbled),
                "{name}"
            );
        }
        assert!(!is_supported_pickaxe_target(rock("deepslate_coal_ore")));
    }

    #[test]
    fn ordinary_deepslate_building_blocks_match_cobbled_hardness_for_every_tier() {
        for (name, ticks) in [
            ("wooden_pickaxe", 53),
            ("stone_pickaxe", 27),
            ("copper_pickaxe", 21),
            ("iron_pickaxe", 18),
            ("golden_pickaxe", 9),
            ("diamond_pickaxe", 14),
            ("netherite_pickaxe", 12),
        ] {
            for target in ["polished_deepslate", "deepslate_bricks", "deepslate_tiles"] {
                let state = rock(target);
                assert!(is_supported_pickaxe_target(state));
                assert_eq!(
                    pickaxe_break_ticks(state, item(name)),
                    Some(ticks),
                    "{name}, {target}"
                );
                assert_eq!(pickaxe_break_ticks(state, item("wooden_axe")), None);
            }
        }
        for target in [
            "deepslate_brick_slab",
            "deepslate_tile_wall",
            "cracked_deepslate_bricks",
        ] {
            assert!(!is_supported_pickaxe_target(rock(target)), "{target}");
        }
    }

    #[test]
    fn official_pickaxe_durability_bounds_wear_without_changing_timing() {
        for (name, cap) in [
            ("wooden_pickaxe", 59),
            ("stone_pickaxe", 131),
            ("copper_pickaxe", 190),
            ("iron_pickaxe", 250),
            ("golden_pickaxe", 32),
            ("diamond_pickaxe", 1561),
            ("netherite_pickaxe", 2031),
        ] {
            let fresh = item(name);
            let final_use = fresh.with_damage(cap - 1);
            let broken = fresh.with_damage(cap);
            assert_eq!(pickaxe_max_damage(fresh), Some(cap), "{name}");
            assert_eq!(pickaxe_max_damage(broken), Some(cap), "{name}");
            assert!(is_supported_pickaxe(final_use));
            assert!(!is_supported_pickaxe(broken));
            let stone = rock("stone");
            assert_eq!(
                pickaxe_break_ticks(stone, fresh),
                pickaxe_break_ticks(stone, final_use)
            );
            assert_eq!(pickaxe_break_ticks(stone, broken), None);
            assert_eq!(pickaxe_max_damage(ItemStack::new(fresh.item, 2)), None);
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
    fn obsidian_and_ancient_debris_require_diamond_or_netherite() {
        for (target, diamond, netherite) in [
            ("obsidian", 188, 167),
            ("crying_obsidian", 188, 167),
            ("ancient_debris", 113, 100),
        ] {
            let state = rock(target);
            assert!(is_supported_pickaxe_target(state));
            for tier in ["wooden", "stone", "copper", "iron", "golden"] {
                let held = item(&format!("{tier}_pickaxe"));
                assert_eq!(pickaxe_break_ticks(state, held), None, "{target}, {tier}");
            }
            assert_eq!(pickaxe_break_ticks(state, item("diamond_pickaxe")), Some(diamond));
            assert_eq!(
                pickaxe_break_ticks(state, item("netherite_pickaxe")),
                Some(netherite)
            );
        }
    }

    #[test]
    fn effective_pickaxe_tag_does_not_add_unimplemented_blocks() {
        let diamond = item("diamond_pickaxe");
        for bad in [
            rock("deepslate_diamond_ore"),
            rock("polished_granite_slab"),
            rock("polished_diorite_stairs"),
            rock("infested_stone_bricks"),
            rock("cobbled_deepslate_slab"),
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
