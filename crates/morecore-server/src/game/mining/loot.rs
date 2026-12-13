//! Minimum ordinary drops for bounded, trusted plain-pickaxe mining.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

use super::tool::{can_harvest, terracotta_target};

/// Resolve the base unenchanted stack of one ordinary mined block. The held stack format does not retain
/// enchantments or custom components: its caller must independently verify a plain vanilla
/// tool and pass `false` when provenance is uncertain. This does not spawn entities or
/// account for XP, tool damage, explosives or any non-mining break.
pub fn resolve(
    state: BlockState,
    tool: Option<ItemStack>,
    tool_known_unenchanted: bool,
) -> Option<ItemStack> {
    if !tool_known_unenchanted || !tool.is_some_and(|tool| can_harvest(state, tool)) {
        return None;
    }
    // Verified against the separate vanilla 1.21.11 block loot tables.
    // Silk Touch, Fortune and ore experience orbs are still out of scope.
    let drop = match state.block().name {
        "stone" => "cobblestone",
        "coal_ore" => "coal",
        "diamond_ore" => "diamond",
        "iron_ore" | "deepslate_iron_ore" => "raw_iron",
        "copper_ore" | "deepslate_copper_ore" => return Some(ItemStack::new(item_by_name("raw_copper")?, 2)),
        "nether_quartz_ore" => "quartz",
        "nether_gold_ore" => return Some(ItemStack::new(item_by_name("gold_nugget")?, 2)),
        "emerald_ore" => "emerald",
        "lapis_ore" => return Some(ItemStack::new(item_by_name("lapis_lazuli")?, 4)),
        "redstone_ore" => return Some(ItemStack::new(item_by_name("redstone")?, 4)),
        "deepslate" => "cobbled_deepslate",
        name @ ("cobblestone"
        | "smooth_stone"
        | "quartz_block"
        | "quartz_bricks"
        | "quartz_pillar"
        | "chiseled_quartz_block"
        | "smooth_quartz"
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
        | "netherite_block") => name,
        name if terracotta_target(state) => name,
        _ => return None,
    };
    Some(ItemStack::new(item_by_name(drop)?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn state(name: &str) -> BlockState {
        BlockState::default_of(name).unwrap()
    }

    #[test]
    fn polished_blackstone_full_blocks_drop_only_themselves() {
        let tool = Some(item("wooden_pickaxe", 1));
        for name in [
            "polished_blackstone",
            "polished_blackstone_bricks",
            "cracked_polished_blackstone_bricks",
            "chiseled_polished_blackstone",
        ] {
            assert_eq!(resolve(state(name), tool, true), Some(item(name, 1)));
            assert_eq!(resolve(state(name), tool, false), None);
        }
        for name in [
            "polished_blackstone_slab",
            "polished_blackstone_brick_stairs",
            "polished_blackstone_brick_wall",
            "gilded_blackstone",
        ] {
            assert_eq!(resolve(state(name), tool, true), None);
        }
    }

    #[test]
    fn full_quartz_variants_drop_exactly_themselves() {
        let tool = Some(item("wooden_pickaxe", 1));
        for name in [
            "quartz_block",
            "quartz_bricks",
            "quartz_pillar",
            "chiseled_quartz_block",
            "smooth_quartz",
        ] {
            assert_eq!(resolve(state(name), tool, true), Some(item(name, 1)));
            assert_eq!(resolve(state(name), tool, false), None);
        }
        assert_eq!(resolve(state("quartz_slab"), tool, true), None);
        assert_eq!(resolve(state("smooth_quartz_stairs"), tool, true), None);
    }

    #[test]
    fn each_prismarine_returns_itself_but_not_slab_wall_or_sea_lantern() {
        let tool = Some(item("wooden_pickaxe", 1));
        for name in ["prismarine", "prismarine_bricks", "dark_prismarine"] {
            assert_eq!(resolve(state(name), tool, true), Some(item(name, 1)));
            assert_eq!(resolve(state(name), tool, false), None);
        }
        for name in ["sea_lantern", "prismarine_slab", "prismarine_wall"] {
            assert_eq!(resolve(state(name), tool, true), None);
        }
    }

    #[test]
    fn every_vanilla_terracotta_color_returns_its_exact_original_item() {
        let tool = Some(item("wooden_pickaxe", 1));
        for name in [
            "terracotta",
            "white_terracotta",
            "orange_terracotta",
            "magenta_terracotta",
            "light_blue_terracotta",
            "yellow_terracotta",
            "lime_terracotta",
            "pink_terracotta",
            "gray_terracotta",
            "light_gray_terracotta",
            "cyan_terracotta",
            "purple_terracotta",
            "blue_terracotta",
            "brown_terracotta",
            "green_terracotta",
            "red_terracotta",
            "black_terracotta",
        ] {
            assert_eq!(resolve(state(name), tool, true), Some(item(name, 1)));
            assert_eq!(resolve(state(name), tool, false), None);
        }
        assert_eq!(resolve(state("red_glazed_terracotta"), tool, true), None);
    }

    #[test]
    fn supported_stone_family_drops_exactly_one_canonical_item() {
        for tier in [
            "wooden",
            "stone",
            "copper",
            "iron",
            "golden",
            "diamond",
            "netherite",
        ] {
            let held = item(&format!("{tier}_pickaxe"), 1);
            for (block, drop) in [
                ("stone", "cobblestone"),
                ("cobblestone", "cobblestone"),
                ("smooth_stone", "smooth_stone"),
                ("granite", "granite"),
                ("diorite", "diorite"),
                ("andesite", "andesite"),
                ("stone_bricks", "stone_bricks"),
                ("polished_andesite", "polished_andesite"),
                ("polished_granite", "polished_granite"),
                ("polished_diorite", "polished_diorite"),
                ("cracked_stone_bricks", "cracked_stone_bricks"),
                ("mossy_stone_bricks", "mossy_stone_bricks"),
                ("chiseled_stone_bricks", "chiseled_stone_bricks"),
                ("basalt", "basalt"),
                ("polished_basalt", "polished_basalt"),
                ("blackstone", "blackstone"),
                ("nether_bricks", "nether_bricks"),
                ("red_nether_bricks", "red_nether_bricks"),
                ("chiseled_nether_bricks", "chiseled_nether_bricks"),
                ("cracked_nether_bricks", "cracked_nether_bricks"),
                ("end_stone", "end_stone"),
                ("end_stone_bricks", "end_stone_bricks"),
                ("deepslate", "cobbled_deepslate"),
                ("cobbled_deepslate", "cobbled_deepslate"),
                ("polished_deepslate", "polished_deepslate"),
                ("deepslate_bricks", "deepslate_bricks"),
                ("deepslate_tiles", "deepslate_tiles"),
            ] {
                assert_eq!(
                    resolve(state(block), Some(held), true),
                    Some(item(drop, 1)),
                    "{tier} pickaxe on {block}"
                );
            }
        }
    }

    #[test]
    fn high_tier_rocks_drop_only_after_the_right_tool() {
        for name in ["obsidian", "crying_obsidian", "ancient_debris"] {
            for tool in [
                "wooden_pickaxe",
                "stone_pickaxe",
                "copper_pickaxe",
                "iron_pickaxe",
                "golden_pickaxe",
            ] {
                assert_eq!(resolve(state(name), Some(item(tool, 1)), true), None);
            }
            for tool in ["diamond_pickaxe", "netherite_pickaxe"] {
                assert_eq!(
                    resolve(state(name), Some(item(tool, 1)), true),
                    Some(item(name, 1))
                );
                assert_eq!(resolve(state(name), Some(item(tool, 1)), false), None);
            }
        }
    }

    #[test]
    fn accepted_mineral_storage_blocks_drop_one_unchanged_block() {
        for name in [
            "iron_block",
            "lapis_block",
            "gold_block",
            "diamond_block",
            "emerald_block",
            "redstone_block",
            "netherite_block",
        ] {
            let tool = Some(item("diamond_pickaxe", 1));
            assert_eq!(resolve(state(name), tool, true), Some(item(name, 1)));
            assert_eq!(resolve(state(name), tool, false), None);
        }
        assert_eq!(
            resolve(state("diamond_block"), Some(item("stone_pickaxe", 1)), true),
            None
        );
    }

    #[test]
    fn refuses_unknown_or_nonordinary_tools_and_invalid_counts() {
        let stone = state("stone");
        let pickaxe = item("diamond_pickaxe", 1);
        assert_eq!(resolve(stone, Some(pickaxe), false), None);
        for tool in [
            None,
            Some(item("air", 1)),
            Some(item("diamond_axe", 1)),
            Some(item("diamond_shovel", 1)),
            Some(ItemStack::new(u16::MAX, 1)),
            Some(ItemStack::new(pickaxe.item, 0)),
            Some(ItemStack::new(pickaxe.item, -1)),
            Some(ItemStack::new(pickaxe.item, 2)),
        ] {
            assert_eq!(resolve(stone, tool, true), None, "{tool:?}");
        }
    }

    #[test]
    fn exact_coal_ore_yields_one_coal_to_plain_verified_pickaxes_only() {
        let ore = state("coal_ore");
        for name in ["wooden_pickaxe", "stone_pickaxe", "iron_pickaxe"] {
            let tool = Some(item(name, 1));
            assert_eq!(resolve(ore, tool, true), Some(item("coal", 1)));
            assert_eq!(resolve(ore, tool, false), None);
        }
        let wood = item("wooden_pickaxe", 1);
        assert_eq!(super::super::tool::pickaxe_break_ticks(ore, wood), Some(45));
        assert_eq!(resolve(ore, None, true), None);
        assert_eq!(resolve(state("deepslate_coal_ore"), Some(wood), true), None);
    }

    #[test]
    fn exact_nether_quartz_accepts_wood_and_returns_one_plain_quartz() {
        let ore = state("nether_quartz_ore");
        let wood = item("wooden_pickaxe", 1);
        assert_eq!(super::super::tool::pickaxe_break_ticks(ore, wood), Some(45));
        assert_eq!(resolve(ore, Some(wood), true), Some(item("quartz", 1)));
        assert_eq!(resolve(ore, Some(wood), false), None);
        assert_eq!(resolve(ore, None, true), None);
        assert_eq!(resolve(ore, Some(item("wooden_axe", 1)), true), None);
        assert_eq!(resolve(state("gold_ore"), Some(wood), true), None);
    }

    #[test]
    fn exact_diamond_ore_requires_iron_tier_and_returns_one_unenchanted_gem() {
        let ore = state("diamond_ore");
        for name in [
            "wooden_pickaxe",
            "stone_pickaxe",
            "copper_pickaxe",
            "golden_pickaxe",
        ] {
            let tool = item(name, 1);
            assert_eq!(super::super::tool::pickaxe_break_ticks(ore, tool), None);
            assert_eq!(resolve(ore, Some(tool), true), None);
        }
        for (name, ticks) in [
            ("iron_pickaxe", 15),
            ("diamond_pickaxe", 12),
            ("netherite_pickaxe", 10),
        ] {
            let tool = item(name, 1);
            assert_eq!(super::super::tool::pickaxe_break_ticks(ore, tool), Some(ticks));
            assert_eq!(resolve(ore, Some(tool), true), Some(item("diamond", 1)));
            assert_eq!(resolve(ore, Some(tool), false), None);
        }
    }

    #[test]
    fn exact_emerald_ore_requires_iron_tier_and_returns_one_unenchanted_gem() {
        let ore = state("emerald_ore");
        for name in [
            "wooden_pickaxe",
            "stone_pickaxe",
            "copper_pickaxe",
            "golden_pickaxe",
        ] {
            let tool = item(name, 1);
            assert_eq!(super::super::tool::pickaxe_break_ticks(ore, tool), None);
            assert_eq!(resolve(ore, Some(tool), true), None);
        }
        for (name, ticks) in [
            ("iron_pickaxe", 15),
            ("diamond_pickaxe", 12),
            ("netherite_pickaxe", 10),
        ] {
            let tool = item(name, 1);
            assert_eq!(super::super::tool::pickaxe_break_ticks(ore, tool), Some(ticks));
            assert_eq!(resolve(ore, Some(tool), true), Some(item("emerald", 1)));
            assert_eq!(resolve(ore, Some(tool), false), None);
        }
        assert_eq!(
            resolve(
                state("deepslate_emerald_ore"),
                Some(item("iron_pickaxe", 1)),
                true
            ),
            None
        );
    }

    #[test]
    fn unsupported_blocks_including_ores_never_drop_here() {
        let held = Some(item("netherite_pickaxe", 1));
        for block in [
            "air",
            "bedrock",
            "dirt",
            "deepslate_brick_slab",
            "deepslate_tile_wall",
            "cracked_deepslate_bricks",
            "deepslate_coal_ore",
            "deepslate_diamond_ore",
            "gilded_blackstone",
            "netherrack",
            "nether_brick_wall",
            "red_nether_brick_stairs",
            "purpur_block",
        ] {
            assert_eq!(resolve(state(block), held, true), None, "{block}");
        }
        assert_eq!(resolve(BlockState(u16::MAX), held, true), None);
    }
}
