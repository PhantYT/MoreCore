//! Pure bounded ordinary crafting in the player inventory. The caller attests that
//! visible stacks have no unrepresented components and atomically applies a plan.

use morecore_data::{ITEMS, item_by_name};
use morecore_protocol::packets::play::ItemStack;

use super::super::workbench::{
    blackstone_square, chiseled_masonry, cut_copper_result, dye_blend, primary_dye, tuff_square,
    wooden_controls, wool_carpet,
};

const WOOD: [(&str, &str); 6] = [
    ("oak_log", "oak_planks"),
    ("spruce_log", "spruce_planks"),
    ("birch_log", "birch_planks"),
    ("jungle_log", "jungle_planks"),
    ("acacia_log", "acacia_planks"),
    ("dark_oak_log", "dark_oak_planks"),
];

#[derive(Debug, PartialEq, Eq)]
pub(super) struct CraftPlan {
    pub output: ItemStack,
    pub remaining: [Option<ItemStack>; 4],
}

/// Plan one craft from four row-major slots. This is a conservative subset of vanilla:
/// six old log/plank families plus exact torch, white wool, sandstone, stone, sugar and book recipes.
pub(super) fn plan(grid: [Option<ItemStack>; 4]) -> Option<CraftPlan> {
    let mut mask = 0u8;
    let mut planks = true;
    let mut matching_planks = None;
    let mut materials = [None; 4];
    for (i, stack) in grid.iter().enumerate() {
        let Some(stack) = stack else { continue };
        let item = ITEMS.get(usize::from(stack.item))?;
        if stack.damage != 0 || !(1..=i32::from(item.max_stack)).contains(&stack.count) {
            return None;
        }
        mask |= 1 << i;
        materials[i] = Some(item.name);
        planks &= WOOD.iter().any(|&(_, plank)| plank == item.name);
        matching_planks = WOOD
            .iter()
            .find_map(|&(log, plank)| (log == item.name).then_some(plank));
    }
    let first_material = materials.into_iter().flatten().next();
    let (result, count) = match mask {
        0b0101 | 0b1010 if planks => ("stick", 4),
        0b0101 | 0b1010 if materials.iter().flatten().all(|&item| item == "quartz_block") => {
            ("quartz_pillar", 2)
        }
        0b0101 | 0b1010
            if matches!(materials[0].or(materials[1]), Some("coal" | "charcoal"))
                && materials[2].or(materials[3]) == Some("stick") =>
        {
            ("torch", 4)
        }
        // A two-cell vertical recipe can be shifted sideways, not turned or inverted.
        0b0101 | 0b1010
            if materials[0].or(materials[1]) == Some("stick")
                && materials[2].or(materials[3]) == Some("cobblestone") =>
        {
            ("lever", 1)
        }
        0b0101 | 0b1010
            if materials[0].or(materials[1]) == Some("redstone")
                && materials[2].or(materials[3]) == Some("stick") =>
        {
            ("redstone_torch", 1)
        }
        0b0101 | 0b1010
            if materials[0].or(materials[1]) == Some("slime_ball")
                && materials[2].or(materials[3]) == Some("piston") =>
        {
            ("sticky_piston", 1)
        }
        0b0101 | 0b1010
            if materials[0].or(materials[1]) == Some("carved_pumpkin")
                && materials[2].or(materials[3]) == Some("torch") =>
        {
            ("jack_o_lantern", 1)
        }
        0b0101 | 0b1010
            if materials[0].or(materials[1]) == materials[2].or(materials[3])
                && first_material.and_then(chiseled_masonry).is_some() =>
        {
            (chiseled_masonry(first_material?)?, 1)
        }
        0b0110 | 0b1001 if materials.iter().flatten().all(|&item| item == "iron_ingot") => ("shears", 1),
        m if m.count_ones() == 2 && materials.contains(&Some("minecart")) => {
            if materials.contains(&Some("chest")) {
                ("chest_minecart", 1)
            } else if materials.contains(&Some("hopper")) {
                ("hopper_minecart", 1)
            } else if materials.contains(&Some("furnace")) {
                ("furnace_minecart", 1)
            } else if materials.contains(&Some("tnt")) {
                ("tnt_minecart", 1)
            } else {
                return None;
            }
        }
        m if m.count_ones() == 2
            && materials.contains(&Some("chest"))
            && materials.contains(&Some("tripwire_hook")) =>
        {
            ("trapped_chest", 1)
        }
        m if m.count_ones() == 2
            && materials.contains(&Some("iron_ingot"))
            && materials.contains(&Some("flint")) =>
        {
            ("flint_and_steel", 1)
        }
        m if m.count_ones() == 3
            && ["pumpkin", "sugar", "egg"]
                .iter()
                .all(|&item| materials.contains(&Some(item))) =>
        {
            ("pumpkin_pie", 1)
        }
        m if m.count_ones() == 3
            && ["brown_mushroom", "red_mushroom", "bowl"]
                .iter()
                .all(|&item| materials.contains(&Some(item))) =>
        {
            ("mushroom_stew", 1)
        }
        m if m.count_ones() == 2
            && materials.contains(&Some("blaze_powder"))
            && materials.contains(&Some("slime_ball")) =>
        {
            ("magma_cream", 1)
        }
        m if m.count_ones() == 3
            && ["spider_eye", "brown_mushroom", "sugar"]
                .iter()
                .all(|&item| materials.contains(&Some(item))) =>
        {
            ("fermented_spider_eye", 1)
        }
        m if m.count_ones() == 3
            && materials.contains(&Some("gunpowder"))
            && materials.contains(&Some("blaze_powder"))
            && (materials.contains(&Some("coal")) || materials.contains(&Some("charcoal"))) =>
        {
            ("fire_charge", 3)
        }
        0b1111 if planks => ("crafting_table", 1),
        0b1111
            if materials[..2] == [Some("string"); 2]
                && materials[2..]
                    .iter()
                    .all(|name| WOOD.iter().any(|&(_, plank)| *name == Some(plank))) =>
        {
            ("loom", 1)
        }
        0b1111 if materials == [Some("string"); 4] => ("white_wool", 1),
        m if m.count_ones() == 2
            && materials.contains(&Some("cobblestone"))
            && (materials.contains(&Some("vine")) || materials.contains(&Some("moss_block"))) =>
        {
            ("mossy_cobblestone", 1)
        }
        m if m.count_ones() == 2
            && materials.contains(&Some("stone_bricks"))
            && (materials.contains(&Some("vine")) || materials.contains(&Some("moss_block"))) =>
        {
            ("mossy_stone_bricks", 1)
        }
        0b1111 if materials == [Some("stone"); 4] => ("stone_bricks", 4),
        0b1111 if materials == [Some("sand"); 4] => ("sandstone", 1),
        0b1111 if materials == [Some("red_sand"); 4] => ("red_sandstone", 1),
        0b1111 if materials == [Some("brick"); 4] => ("bricks", 1),
        0b1111 if materials == [Some("resin_brick"); 4] => ("resin_bricks", 1),
        0b1111 if materials == [Some("magma_cream"); 4] => ("magma_block", 1),
        m if m.count_ones() == 2 && materials.contains(&Some("honeycomb")) => (
            match materials
                .into_iter()
                .flatten()
                .find(|&item| item != "honeycomb")?
            {
                "copper_block" => "waxed_copper_block",
                "exposed_copper" => "waxed_exposed_copper",
                "weathered_copper" => "waxed_weathered_copper",
                "oxidized_copper" => "waxed_oxidized_copper",
                "cut_copper" => "waxed_cut_copper",
                "exposed_cut_copper" => "waxed_exposed_cut_copper",
                "weathered_cut_copper" => "waxed_weathered_cut_copper",
                "oxidized_cut_copper" => "waxed_oxidized_cut_copper",
                _ => return None,
            },
            1,
        ),
        0b1111 if materials == [Some("honeycomb"); 4] => ("honeycomb_block", 1),
        0b1111 if materials == [Some("prismarine_shard"); 4] => ("prismarine", 1),
        0b1111 if materials == [Some("amethyst_shard"); 4] => ("amethyst_block", 1),
        0b1111 if materials == [Some("clay_ball"); 4] => ("clay", 1),
        0b1111 if materials == [Some("iron_ingot"); 4] => ("iron_trapdoor", 1),
        0b1111 if materials == [Some("copper_ingot"); 4] => ("copper_trapdoor", 1),
        0b1111 if materials == [Some("glowstone_dust"); 4] => ("glowstone", 1),
        0b1111 if materials == [Some("quartz"); 4] => ("quartz_block", 1),
        0b1111 if materials == [Some("quartz_block"); 4] => ("quartz_bricks", 4),
        0b1111 if materials == [Some("nether_brick"); 4] => ("nether_bricks", 1),
        0b1111
            if matches!(
                materials,
                [
                    Some("nether_brick"),
                    Some("nether_wart"),
                    Some("nether_wart"),
                    Some("nether_brick")
                ] | [
                    Some("nether_wart"),
                    Some("nether_brick"),
                    Some("nether_brick"),
                    Some("nether_wart")
                ]
            ) =>
        {
            ("red_nether_bricks", 1)
        }
        0b1111
            if matches!(
                materials,
                [
                    Some("cobblestone"),
                    Some("quartz"),
                    Some("quartz"),
                    Some("cobblestone")
                ] | [
                    Some("quartz"),
                    Some("cobblestone"),
                    Some("cobblestone"),
                    Some("quartz")
                ]
            ) =>
        {
            ("diorite", 2)
        }
        m if m.count_ones() == 2
            && materials.contains(&Some("diorite"))
            && materials.contains(&Some("cobblestone")) =>
        {
            ("andesite", 2)
        }
        m if m.count_ones() == 2
            && materials.contains(&Some("diorite"))
            && materials.contains(&Some("quartz")) =>
        {
            ("granite", 1)
        }
        0b1111 if materials == [Some("andesite"); 4] => ("polished_andesite", 4),
        0b1111 if materials == [Some("diorite"); 4] => ("polished_diorite", 4),
        0b1111 if materials == [Some("granite"); 4] => ("polished_granite", 4),
        0b1111
            if matches!(
                materials,
                [Some("dirt"), Some("gravel"), Some("gravel"), Some("dirt")]
                    | [Some("gravel"), Some("dirt"), Some("dirt"), Some("gravel")]
            ) =>
        {
            ("coarse_dirt", 4)
        }
        0b1111 if materials == [Some("snowball"); 4] => ("snow_block", 1),
        0b0011 | 0b1100
            if first_material.and_then(wool_carpet).is_some()
                && materials
                    .iter()
                    .flatten()
                    .all(|&item| Some(item) == first_material) =>
        {
            (wool_carpet(first_material?)?, 3)
        }
        0b1111
            if materials.iter().filter(|&&m| m == Some("paper")).count() == 3
                && materials.contains(&Some("leather")) =>
        {
            ("book", 1)
        }
        0b0011 | 0b1100
            if planks
                && materials
                    .iter()
                    .flatten()
                    .all(|&name| Some(name) == first_material) =>
        {
            (wooden_controls(first_material?)?.1, 1)
        }
        m if m.count_ones() == 1 && planks => (wooden_controls(first_material?)?.0, 1),
        0b0011 | 0b1100 if materials.iter().flatten().all(|&item| item == "stone") => {
            ("stone_pressure_plate", 1)
        }
        0b0011 | 0b1100
            if materials
                .iter()
                .flatten()
                .all(|&item| item == "polished_blackstone") =>
        {
            ("polished_blackstone_pressure_plate", 1)
        }
        0b0011 | 0b1100 if materials.iter().flatten().all(|&item| item == "iron_ingot") => {
            ("heavy_weighted_pressure_plate", 1)
        }
        0b0011 | 0b1100 if materials.iter().flatten().all(|&item| item == "gold_ingot") => {
            ("light_weighted_pressure_plate", 1)
        }
        _ if mask.count_ones() == 1 && materials.contains(&Some("polished_blackstone")) => {
            ("polished_blackstone_button", 1)
        }
        _ if mask.count_ones() == 1 && materials.contains(&Some("stone")) => ("stone_button", 1),
        _ if mask.count_ones() == 1 && materials.contains(&Some("sugar_cane")) => ("sugar", 1),
        m if m.count_ones() == 2
            && materials.contains(&Some("blaze_powder"))
            && materials.contains(&Some("ender_pearl")) =>
        {
            ("ender_eye", 1)
        }
        _ if mask.count_ones() == 1 && materials.contains(&Some("blaze_rod")) => ("blaze_powder", 2),
        _ if mask.count_ones() == 1 && materials.contains(&Some("bone")) => ("bone_meal", 3),
        _ if mask.count_ones() == 1 && materials.contains(&Some("bone_block")) => ("bone_meal", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("gold_ingot")) => ("gold_nugget", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("iron_ingot")) => ("iron_nugget", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("redstone_block")) => ("redstone", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("slime_block")) => ("slime_ball", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("dried_kelp_block")) => ("dried_kelp", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("diamond_block")) => ("diamond", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("emerald_block")) => ("emerald", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("lapis_block")) => ("lapis_lazuli", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("iron_block")) => ("iron_ingot", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("gold_block")) => ("gold_ingot", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("netherite_block")) => ("netherite_ingot", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("copper_block")) => ("copper_ingot", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("raw_iron_block")) => ("raw_iron", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("raw_gold_block")) => ("raw_gold", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("raw_copper_block")) => ("raw_copper", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("hay_block")) => ("wheat", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("coal_block")) => ("coal", 9),
        _ if mask.count_ones() == 1 && materials.contains(&Some("melon_slice")) => ("melon_seeds", 1),
        _ if mask.count_ones() == 1 && materials.contains(&Some("pumpkin")) => ("pumpkin_seeds", 4),
        _ if mask.count_ones() == 1 && materials.contains(&Some("beetroot")) => ("red_dye", 1),
        _ if mask.count_ones() == 1 && first_material.and_then(primary_dye).is_some() => {
            primary_dye(first_material?)?
        }
        _ if mask.count_ones() == 1 && materials.contains(&Some("bone_meal")) => ("white_dye", 1),
        m if m.count_ones() >= 2 && materials.iter().flatten().all(|item| item.ends_with("_dye")) => {
            dye_blend(materials.into_iter().flatten())?
        }
        0b1111 if materials == [materials[0]; 4] && first_material.and_then(blackstone_square).is_some() => {
            (blackstone_square(first_material?)?, 4)
        }
        0b1111 if materials == [materials[0]; 4] && first_material.and_then(tuff_square).is_some() => {
            (tuff_square(first_material?)?, 4)
        }
        0b1111 if materials == [materials[0]; 4] => (cut_copper_result(materials[0]?)?, 4),
        _ if mask.count_ones() == 1 => (matching_planks?, 4),
        _ => return None,
    };
    Some(CraftPlan {
        output: ItemStack::new(item_by_name(result)?, count),
        remaining: grid.map(|slot| {
            slot.filter(|stack| stack.count > 1)
                .map(|stack| ItemStack::new(stack.item, stack.count - 1))
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_cut_copper_wax_preserves_cut_shape_and_oxidation() {
        let comb = Some(item("honeycomb", 2));
        for (copper, waxed) in [
            ("cut_copper", "waxed_cut_copper"),
            ("exposed_cut_copper", "waxed_exposed_cut_copper"),
            ("weathered_cut_copper", "waxed_weathered_cut_copper"),
            ("oxidized_cut_copper", "waxed_oxidized_cut_copper"),
        ] {
            for raw in 0..4 {
                for wax in (0..4).filter(|&slot| slot != raw) {
                    let mut cells = [None; 4];
                    cells[raw] = Some(item(copper, 2));
                    cells[wax] = comb;
                    let mut remaining = [None; 4];
                    remaining[raw] = Some(item(copper, 1));
                    remaining[wax] = Some(item("honeycomb", 1));
                    assert_eq!(
                        plan(cells),
                        Some(CraftPlan {
                            output: item(waxed, 1),
                            remaining
                        })
                    );
                    cells[raw] = Some(item(waxed, 2));
                    assert!(plan(cells).is_none());
                    cells[raw] = Some(item(copper, 2));
                    cells[(0..4).find(|&slot| slot != raw && slot != wax).unwrap()] = comb;
                    assert!(plan(cells).is_none());
                }
            }
        }
    }

    #[test]
    fn exact_base_copper_waxing_preserves_oxidation_and_debits_one_of_each() {
        for (copper, waxed) in [
            ("copper_block", "waxed_copper_block"),
            ("exposed_copper", "waxed_exposed_copper"),
            ("weathered_copper", "waxed_weathered_copper"),
            ("oxidized_copper", "waxed_oxidized_copper"),
        ] {
            for raw in 0..4 {
                for wax in (0..4).filter(|&slot| slot != raw) {
                    let mut cells = [None; 4];
                    cells[raw] = Some(item(copper, 3));
                    cells[wax] = Some(item("honeycomb", 2));
                    let mut remaining = [None; 4];
                    remaining[raw] = Some(item(copper, 2));
                    remaining[wax] = Some(item("honeycomb", 1));
                    assert_eq!(
                        plan(cells),
                        Some(CraftPlan {
                            output: item(waxed, 1),
                            remaining
                        })
                    );
                    cells[raw] = Some(item(waxed, 3));
                    assert!(plan(cells).is_none());
                    cells[raw] = Some(item(copper, 3));
                    cells[(0..4).find(|&i| i != raw && i != wax).unwrap()] = Some(item("honeycomb", 1));
                    assert!(plan(cells).is_none());
                }
            }
        }
        let honeycomb = Some(item("honeycomb", 2));
        for other in ["stone", "copper_ingot", "cut_copper_slab"] {
            assert!(plan([honeycomb, Some(item(other, 2)), None, None]).is_none());
        }
    }

    #[test]
    fn exact_granite_is_shapeless_and_rejects_repeated_or_extra_quartz() {
        for diorite in 0..4 {
            for quartz in (0..4).filter(|&slot| slot != diorite) {
                let mut cells = [None; 4];
                cells[diorite] = Some(item("diorite", 3));
                cells[quartz] = Some(item("quartz", 2));
                let mut expected = [None; 4];
                expected[diorite] = Some(item("diorite", 2));
                expected[quartz] = Some(item("quartz", 1));
                assert_eq!(
                    plan(cells),
                    Some(CraftPlan {
                        output: item("granite", 1),
                        remaining: expected,
                    })
                );
                cells[diorite] = Some(item("quartz", 3));
                assert!(plan(cells).is_none());
                cells[diorite] = Some(item("diorite", 3));
                cells[(0..4).find(|&i| i != diorite && i != quartz).unwrap()] = Some(item("quartz", 1));
                assert!(plan(cells).is_none());
            }
        }
        assert!(plan([Some(item("diorite", 3)), None, None, None]).is_none());
    }

    #[test]
    fn exact_andesite_is_shapeless_and_debits_one_of_each() {
        for diorite in 0..4 {
            for cobble in (0..4).filter(|&slot| slot != diorite) {
                let mut cells = [None; 4];
                cells[diorite] = Some(item("diorite", 3));
                cells[cobble] = Some(item("cobblestone", 2));
                let mut expected = [None; 4];
                expected[diorite] = Some(item("diorite", 2));
                expected[cobble] = Some(item("cobblestone", 1));
                assert_eq!(
                    plan(cells),
                    Some(CraftPlan {
                        output: item("andesite", 2),
                        remaining: expected,
                    })
                );
                cells[cobble] = Some(item("stone", 2));
                assert!(plan(cells).is_none());
                cells[cobble] = Some(item("cobblestone", 2));
                cells[(0..4).find(|&i| i != diorite && i != cobble).unwrap()] = Some(item("diorite", 1));
                assert!(plan(cells).is_none());
            }
        }
        assert!(plan([Some(item("diorite", 3)), None, None, None]).is_none());
    }

    #[test]
    fn exact_diorite_requires_a_complete_mirrored_checkerboard() {
        let c = Some(item("cobblestone", 3));
        let q = Some(item("quartz", 2));
        for mask in 0u8..16 {
            let valid = matches!(mask, 0b1001 | 0b0110);
            let mut cells = std::array::from_fn(|i| if mask & (1 << i) != 0 { c } else { q });
            let expected = cells.map(|cell| cell.map(|stack| ItemStack::new(stack.item, stack.count - 1)));
            let output = if valid {
                Some(item("diorite", 2))
            } else if mask == 0 {
                // All-quartz is the existing quartz block recipe, not diorite.
                Some(item("quartz_block", 1))
            } else {
                None
            };
            assert_eq!(
                plan(cells),
                output.map(|output| CraftPlan {
                    output,
                    remaining: expected
                })
            );
            cells[1] = None;
            assert!(plan(cells).is_none());
        }
    }

    #[test]
    fn trapped_chest_is_shapeless_and_debits_one_of_each() {
        for chest in 0..4 {
            for hook in (0..4).filter(|&slot| slot != chest) {
                let mut grid = [None; 4];
                grid[chest] = Some(item("chest", 1));
                grid[hook] = Some(item("tripwire_hook", 2));
                let crafted = plan(grid).unwrap();
                assert_eq!(crafted.output, item("trapped_chest", 1));
                grid[chest] = None;
                grid[hook] = Some(item("tripwire_hook", 1));
                assert_eq!(crafted.remaining, grid);
                grid[chest] = Some(item("chest", 1));
                grid[(0..4).find(|&slot| slot != chest && slot != hook).unwrap()] = Some(item("stick", 1));
                assert!(plan(grid).is_none());
            }
        }
    }

    #[test]
    fn beetroot_and_bone_meal_make_one_dye_and_leave_the_rest_of_the_stack() {
        for (input, dye) in [("beetroot", "red_dye"), ("bone_meal", "white_dye")] {
            for at in 0..4 {
                let mut grid = [None; 4];
                grid[at] = Some(item(input, 3));
                let crafted = plan(grid).unwrap();
                assert_eq!(crafted.output, item(dye, 1));
                grid[at] = Some(item(input, 2));
                assert_eq!(crafted.remaining, grid);
                grid[(at + 1) % 4] = Some(item("pumpkin_seeds", 1));
                assert_eq!(plan(grid), None);
            }
        }
        assert_eq!(plan([Some(item("beetroot_seeds", 1)), None, None, None]), None);
    }

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    #[test]
    fn vertical_redstone_recipes_accept_either_column_but_not_rotation_or_extra_ingredients() {
        for (top, bottom, output) in [
            ("stick", "cobblestone", "lever"),
            ("redstone", "stick", "redstone_torch"),
            ("slime_ball", "piston", "sticky_piston"),
        ] {
            let upper = Some(item(top, 2));
            let lower = Some(item(bottom, 1));
            let expected = item(output, 1);
            for (grid, remaining) in [
                ([upper, None, lower, None], [Some(item(top, 1)), None, None, None]),
                ([None, upper, None, lower], [None, Some(item(top, 1)), None, None]),
            ] {
                let crafted = plan(grid).unwrap();
                assert_eq!(crafted.output, expected);
                assert_eq!(crafted.remaining, remaining);
            }
            for grid in [
                [upper, lower, None, None],
                [upper, None, None, lower],
                [lower, None, upper, None],
                [upper, None, lower, Some(item("glass", 1))],
            ] {
                assert_eq!(plan(grid), None);
            }
        }
    }

    #[test]
    fn nether_masonry_requires_a_full_brick_square_or_a_wart_checkerboard() {
        let brick = Some(item("nether_brick", 2));
        let wart = Some(item("nether_wart", 3));
        for (grid, output) in [
            ([brick; 4], "nether_bricks"),
            ([brick, wart, wart, brick], "red_nether_bricks"),
            ([wart, brick, brick, wart], "red_nether_bricks"),
        ] {
            let crafted = plan(grid).unwrap();
            assert_eq!(crafted.output, item(output, 1));
            assert_eq!(
                crafted.remaining,
                grid.map(|slot| { slot.map(|stack| ItemStack::new(stack.item, stack.count - 1)) })
            );
        }
        for grid in [
            [brick, brick, brick, None],
            [brick, brick, wart, wart],
            [brick, wart, brick, wart],
            [brick, wart, wart, Some(item("nether_bricks", 1))],
            [Some(item("red_nether_bricks", 1)); 4],
        ] {
            assert_eq!(plan(grid), None);
        }
    }

    #[test]
    fn six_logs_craft_in_any_slot_and_consume_one() {
        for (log, plank) in WOOD {
            for i in 0..4 {
                let mut grid = [None; 4];
                grid[i] = Some(item(log, 64));
                let crafted = plan(grid).unwrap();
                grid[i] = Some(item(log, 63));
                assert_eq!(crafted.remaining, grid);
                assert_eq!(crafted.output, item(plank, 4));
            }
        }
    }

    #[test]
    fn mixed_planks_make_sticks_in_either_column() {
        for i in 0..2 {
            let mut grid = [None; 4];
            grid[i] = Some(item("oak_planks", 1));
            grid[i + 2] = Some(item("dark_oak_planks", 2));
            let crafted = plan(grid).unwrap();
            grid[i] = None;
            grid[i + 2] = Some(item("dark_oak_planks", 1));
            assert_eq!(crafted.remaining, grid);
            assert_eq!(crafted.output, item("stick", 4));
        }
    }

    #[test]
    fn four_matching_rough_stones_make_four_polished_stones() {
        for (rough, polished, foreign) in [
            ("andesite", "polished_andesite", "diorite"),
            ("diorite", "polished_diorite", "granite"),
            ("granite", "polished_granite", "andesite"),
        ] {
            let square = [
                Some(item(rough, 2)),
                Some(item(rough, 1)),
                Some(item(rough, 64)),
                Some(item(rough, 1)),
            ];
            let result = plan(square).unwrap();
            assert_eq!(result.output, item(polished, 4));
            assert_eq!(
                result.remaining,
                [Some(item(rough, 1)), None, Some(item(rough, 63)), None]
            );
            for slot in 0..4 {
                let mut invalid = square;
                invalid[slot] = None;
                assert_eq!(plan(invalid), None);
                invalid[slot] = Some(item(foreign, 1));
                assert_eq!(plan(invalid), None);
                invalid[slot] = Some(item(polished, 1));
                assert_eq!(plan(invalid), None);
            }
        }
        assert_eq!(plan([Some(item("smooth_stone", 1)); 4]), None);
    }

    #[test]
    fn coarse_dirt_requires_alternating_dirt_and_gravel() {
        let dirt = Some(item("dirt", 3));
        let gravel = Some(item("gravel", 2));
        for grid in [[dirt, gravel, gravel, dirt], [gravel, dirt, dirt, gravel]] {
            let result = plan(grid).unwrap();
            assert_eq!(result.output, item("coarse_dirt", 4));
            assert_eq!(
                result.remaining,
                grid.map(|slot| slot.map(|stack| ItemStack::new(stack.item, stack.count - 1)))
            );
        }
        let coarse = Some(item("coarse_dirt", 1));
        for invalid in [
            [dirt, dirt, gravel, gravel],
            [dirt, gravel, dirt, gravel],
            [dirt, gravel, gravel, None],
            [coarse, gravel, gravel, dirt],
            [dirt, Some(item("sand", 1)), gravel, dirt],
        ] {
            assert_eq!(plan(invalid), None);
        }
    }

    #[test]
    fn full_mixed_square_makes_one_table() {
        let grid = [
            Some(item("spruce_planks", 1)),
            Some(item("acacia_planks", 2)),
            Some(item("birch_planks", 3)),
            Some(item("jungle_planks", 4)),
        ];
        let crafted = plan(grid).unwrap();
        assert_eq!(crafted.output, item("crafting_table", 1));
        assert_eq!(
            crafted.remaining,
            [
                None,
                Some(item("acacia_planks", 1)),
                Some(item("birch_planks", 2)),
                Some(item("jungle_planks", 3))
            ]
        );
    }

    #[test]
    fn both_torch_fuels_work_in_both_columns_and_take_one_each() {
        for fuel in ["coal", "charcoal"] {
            for col in 0..2 {
                let mut grid = [None; 4];
                grid[col] = Some(item(fuel, 2));
                grid[col + 2] = Some(item("stick", 4));
                let crafted = plan(grid).unwrap();
                assert_eq!(crafted.output, item("torch", 4));
                grid[col] = Some(item(fuel, 1));
                grid[col + 2] = Some(item("stick", 3));
                assert_eq!(crafted.remaining, grid);
            }
        }
    }

    #[test]
    fn material_squares_consume_one_from_every_slot() {
        for (ingredient, output) in [
            ("string", "white_wool"),
            ("sand", "sandstone"),
            ("red_sand", "red_sandstone"),
            ("brick", "bricks"),
        ] {
            let grid = [1, 2, 3, 64].map(|count| Some(item(ingredient, count)));
            let crafted = plan(grid).unwrap();
            assert_eq!(crafted.output, item(output, 1));
            assert_eq!(
                crafted.remaining,
                [
                    None,
                    Some(item(ingredient, 1)),
                    Some(item(ingredient, 2)),
                    Some(item(ingredient, 63))
                ]
            );
        }
    }

    #[test]
    fn exact_clay_square_reconstitutes_one_block_and_never_uses_a_partial_mix() {
        let ball = Some(item("clay_ball", 1));
        let extra = Some(item("clay_ball", 2));
        let clay = Some(item("clay", 1));
        assert_eq!(plan([ball, ball, ball, None]), None);
        assert_eq!(plan([ball, ball, ball, clay]), None);
        let done = plan([ball, ball, ball, extra]).unwrap();
        assert_eq!(done.output, item("clay", 1));
        assert_eq!(done.remaining, [None, None, None, ball]);
    }

    #[test]
    fn masonry_squares_do_not_mix_materials_or_accept_partial_grids() {
        let sand = Some(item("sand", 1));
        let red = Some(item("red_sand", 1));
        let brick = Some(item("brick", 1));
        assert_eq!(plan([sand, red, red, red]), None);
        assert_eq!(plan([brick, brick, brick, None]), None);
        assert_eq!(plan([brick, brick, brick, Some(item("bricks", 1))]), None);
    }

    #[test]
    fn stone_buttons_and_plates_use_exact_shape_and_one_per_occupied_slot() {
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = Some(item("stone", 2));
            let crafted = plan(grid).unwrap();
            grid[slot] = Some(item("stone", 1));
            assert_eq!(crafted.output, item("stone_button", 1));
            assert_eq!(crafted.remaining, grid);
        }
        for left in [0, 2] {
            let mut grid = [None; 4];
            grid[left] = Some(item("stone", 2));
            grid[left + 1] = Some(item("stone", 1));
            let crafted = plan(grid).unwrap();
            grid[left] = Some(item("stone", 1));
            grid[left + 1] = None;
            assert_eq!(crafted.output, item("stone_pressure_plate", 1));
            assert_eq!(crafted.remaining, grid);
        }
        for second in [2, 3] {
            let mut grid = [None; 4];
            grid[0] = Some(item("stone", 1));
            grid[second] = Some(item("stone", 1));
            assert_eq!(plan(grid), None);
        }
        assert_eq!(
            plan([Some(item("stone", 1)), Some(item("cobblestone", 1)), None, None]),
            None
        );
    }

    #[test]
    fn sugar_and_book_accept_only_exact_shapeless_ingredients() {
        for position in 0..4 {
            let mut sugar = [None; 4];
            sugar[position] = Some(item("sugar_cane", 2));
            let out = plan(sugar).unwrap();
            sugar[position] = Some(item("sugar_cane", 1));
            assert_eq!(out.output, item("sugar", 1));
            assert_eq!(out.remaining, sugar);
            sugar[(position + 1) % 4] = Some(item("paper", 1));
            assert_eq!(plan(sugar), None);

            let mut grid = [Some(item("paper", 2)); 4];
            grid[position] = Some(item("leather", 1));
            let out = plan(grid).unwrap();
            let mut remaining = [Some(item("paper", 1)); 4];
            remaining[position] = None;
            assert_eq!(out.output, item("book", 1));
            assert_eq!(out.remaining, remaining);
            grid[position] = Some(item("rabbit_hide", 1));
            assert_eq!(plan(grid), None);
        }
    }

    #[test]
    fn mushroom_stew_consumes_one_of_each_exact_shapeless_ingredient() {
        let bowl = Some(item("bowl", 2));
        let brown = Some(item("brown_mushroom", 1));
        let red = Some(item("red_mushroom", 1));
        for b in 0..4 {
            for m in (0..4).filter(|&m| m != b) {
                for r in (0..4).filter(|&r| r != b && r != m) {
                    let mut grid = [None; 4];
                    grid[b] = bowl;
                    grid[m] = brown;
                    grid[r] = red;
                    let mut remaining = [None; 4];
                    remaining[b] = Some(item("bowl", 1));
                    let out = plan(grid).unwrap();
                    assert_eq!(out.output, item("mushroom_stew", 1));
                    assert_eq!(out.remaining, remaining);
                }
            }
        }
        assert_eq!(plan([bowl, brown, brown, None]), None);
        assert_eq!(plan([bowl, brown, red, Some(item("dandelion", 1))]), None);
        assert_eq!(
            plan([bowl, brown, Some(item("red_mushroom_block", 1)), None]),
            None
        );
    }

    #[test]
    fn exact_slime_block_unpacks_from_one_personal_slot_only() {
        let block = Some(item("slime_block", 2));
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = block;
            let crafted = plan(grid).unwrap();
            grid[slot] = Some(item("slime_block", 1));
            assert_eq!(crafted.output, item("slime_ball", 9));
            assert_eq!(crafted.remaining, grid);
        }
        assert_eq!(plan([block, block, None, None]), None);
        assert_eq!(plan([block, None, Some(item("slime_ball", 1)), None]), None);
        assert_eq!(plan([Some(item("slime_ball", 1)); 4]), None);
    }

    #[test]
    fn exact_magma_block_needs_four_cream_and_preserves_surplus() {
        let cream = Some(item("magma_cream", 1));
        let extra = Some(item("magma_cream", 2));
        let crafted = plan([cream, extra, cream, cream]).unwrap();
        assert_eq!(crafted.output, item("magma_block", 1));
        assert_eq!(crafted.remaining, [None, cream, None, None]);
        assert_eq!(plan([cream, cream, cream, None]), None);
        assert_eq!(plan([cream, cream, cream, Some(item("slime_ball", 1))]), None);
    }

    #[test]
    fn exact_fire_charge_personal_grid_accepts_all_positions_with_either_fuel() {
        let powder = Some(item("gunpowder", 2));
        let blaze = Some(item("blaze_powder", 1));
        for fuel in [Some(item("coal", 1)), Some(item("charcoal", 1))] {
            for a in 0..4 {
                for b in (0..4).filter(|&b| b != a) {
                    for c in (0..4).filter(|&c| c != a && c != b) {
                        let mut grid = [None; 4];
                        grid[a] = powder;
                        grid[b] = blaze;
                        grid[c] = fuel;
                        let crafted = plan(grid).unwrap();
                        let mut remaining = [None; 4];
                        remaining[a] = Some(item("gunpowder", 1));
                        assert_eq!(crafted.output, item("fire_charge", 3));
                        assert_eq!(crafted.remaining, remaining);
                    }
                }
            }
        }
        assert_eq!(plan([powder, blaze, None, None]), None);
        assert_eq!(plan([powder, blaze, Some(item("coal_block", 1)), None]), None);
        assert_eq!(plan([powder, blaze, Some(item("coal", 1)), powder]), None);
    }

    #[test]
    fn exact_resin_bricks_personal_grid_rejects_mixed_bricks_and_leaves_spares() {
        let resin = Some(item("resin_brick", 1));
        let extra = Some(item("resin_brick", 2));
        let built = plan([resin, extra, resin, resin]).unwrap();
        assert_eq!(built.output, item("resin_bricks", 1));
        assert_eq!(built.remaining, [None, resin, None, None]);
        assert_eq!(plan([resin, resin, Some(item("brick", 1)), resin]), None);
        assert_eq!(plan([resin, resin, resin, None]), None);
    }

    #[test]
    fn exact_honeycomb_block_personal_grid_is_one_way_and_debits_one_per_cell() {
        let comb = Some(item("honeycomb", 1));
        let extra = Some(item("honeycomb", 2));
        let block = item("honeycomb_block", 1);
        let crafted = plan([comb, extra, comb, comb]).unwrap();
        assert_eq!(crafted.output, block);
        assert_eq!(crafted.remaining, [None, comb, None, None]);
        assert_eq!(plan([comb, comb, comb, None]), None);
        assert_eq!(plan([comb, comb, comb, Some(item("honey_bottle", 1))]), None);
        assert_eq!(plan([None, Some(block), None, None]), None);
    }

    #[test]
    fn magma_cream_consumes_exactly_one_of_each_shapeless_ingredient() {
        let blaze = Some(item("blaze_powder", 2));
        let slime = Some(item("slime_ball", 3));
        for powder in 0..4 {
            for ball in (0..4).filter(|&ball| ball != powder) {
                let mut grid = [None; 4];
                grid[powder] = blaze;
                grid[ball] = slime;
                let crafted = plan(grid).unwrap();
                grid[powder] = Some(item("blaze_powder", 1));
                grid[ball] = Some(item("slime_ball", 2));
                assert_eq!(crafted.output, item("magma_cream", 1));
                assert_eq!(crafted.remaining, grid);
            }
        }
        assert_eq!(plan([blaze, None, blaze, None]), None);
        assert_eq!(plan([slime, None, None, slime]), None);
        assert_eq!(plan([blaze, Some(item("slime_block", 1)), None, None]), None);
        assert_eq!(plan([blaze, slime, Some(item("coal", 1)), None]), None);
    }

    #[test]
    fn fermented_spider_eye_accepts_any_layout_and_takes_one_of_each() {
        let eye = Some(item("spider_eye", 2));
        let mushroom = Some(item("brown_mushroom", 3));
        let sugar = Some(item("sugar", 4));
        for a in 0..4 {
            for b in (0..4).filter(|&b| b != a) {
                for c in (0..4).filter(|&c| c != a && c != b) {
                    let mut grid = [None; 4];
                    grid[a] = eye;
                    grid[b] = mushroom;
                    grid[c] = sugar;
                    let crafted = plan(grid).unwrap();
                    grid[a] = Some(item("spider_eye", 1));
                    grid[b] = Some(item("brown_mushroom", 2));
                    grid[c] = Some(item("sugar", 3));
                    assert_eq!(crafted.output, item("fermented_spider_eye", 1));
                    assert_eq!(crafted.remaining, grid);
                }
            }
        }
        assert_eq!(plan([eye, mushroom, None, None]), None);
        assert_eq!(plan([eye, mushroom, eye, None]), None);
        assert_eq!(plan([eye, sugar, Some(item("red_mushroom", 1)), None]), None);
        assert_eq!(plan([eye, mushroom, sugar, eye]), None);
    }

    #[test]
    fn one_melon_slice_or_pumpkin_yields_seeds_in_any_grid_cell() {
        for (material, output, count) in [("melon_slice", "melon_seeds", 1), ("pumpkin", "pumpkin_seeds", 4)]
        {
            for i in 0..4 {
                let mut grid = [None; 4];
                grid[i] = Some(item(material, 2));
                let crafted = plan(grid).unwrap();
                grid[i] = Some(item(material, 1));
                assert_eq!(crafted.output, item(output, count));
                assert_eq!(crafted.remaining, grid);
            }
            assert_eq!(
                plan([Some(item(material, 1)), Some(item(material, 1)), None, None]),
                None
            );
        }
        for other in ["melon", "carved_pumpkin", "jack_o_lantern"] {
            assert_eq!(plan([None, Some(item(other, 1)), None, None]), None);
        }
    }

    #[test]
    fn exact_quartz_finishes_keep_distinct_shapes_and_counts() {
        let q = Some(item("quartz_block", 2));
        for grid in [[q, None, q, None], [None, q, None, q]] {
            let result = plan(grid).unwrap();
            assert_eq!(result.output, item("quartz_pillar", 2));
            assert_eq!(
                result.remaining,
                grid.map(|slot| slot.map(|_| item("quartz_block", 1)))
            );
        }
        let result = plan([q; 4]).unwrap();
        assert_eq!(result.output, item("quartz_bricks", 4));
        assert_eq!(result.remaining, [Some(item("quartz_block", 1)); 4]);
        for bad in [
            [q, q, None, None],
            [q, None, None, q],
            [q, q, q, None],
            [q, q, q, Some(item("smooth_quartz", 1))],
        ] {
            assert_eq!(plan(bad), None);
        }
    }

    #[test]
    fn exact_quartz_block_requires_four_distinct_plain_quartz_cells() {
        let grid = [
            Some(item("quartz", 2)),
            Some(item("quartz", 1)),
            Some(item("quartz", 3)),
            Some(item("quartz", 1)),
        ];
        let result = plan(grid).unwrap();
        assert_eq!(result.output, item("quartz_block", 1));
        assert_eq!(
            result.remaining,
            [Some(item("quartz", 1)), None, Some(item("quartz", 2)), None]
        );
        let mut wrong = grid;
        wrong[3] = None;
        assert_eq!(plan(wrong), None);
        wrong[3] = Some(item("quartz_block", 1));
        assert_eq!(plan(wrong), None);
        assert_eq!(plan([Some(item("quartz", 4)), None, None, None]), None);
    }

    #[test]
    fn exact_raw_iron_and_gold_storage_personal_returns_raw_material() {
        for (resource, block) in [("raw_iron", "raw_iron_block"), ("raw_gold", "raw_gold_block")] {
            let block = Some(item(block, 2));
            let result = plan([None, block, None, None]).unwrap();
            assert_eq!(result.output, item(resource, 9));
            assert_eq!(result.remaining[1].unwrap().count, 1);
            assert!(plan([None, block, Some(item(resource, 1)), None]).is_none());
        }
    }

    #[test]
    fn exact_bulk_resource_storage_personal_unpack() {
        for (resource, block) in [
            ("bone_meal", "bone_block"),
            ("redstone", "redstone_block"),
            ("dried_kelp", "dried_kelp_block"),
        ] {
            let block = Some(item(block, 2));
            let result = plan([None, block, None, None]).unwrap();
            assert_eq!(result.output, item(resource, 9));
            assert_eq!(result.remaining[1].unwrap().count, 1);
            assert!(plan([None, block, Some(item(resource, 1)), None]).is_none());
        }
    }

    #[test]
    fn exact_gem_storage_personal_unpack_needs_one_block() {
        for (gem, block) in [
            ("diamond", "diamond_block"),
            ("emerald", "emerald_block"),
            ("lapis_lazuli", "lapis_block"),
        ] {
            let block = Some(item(block, 2));
            let result = plan([None, block, None, None]).unwrap();
            assert_eq!(result.output, item(gem, 9));
            assert_eq!(result.remaining[1].unwrap().count, 1);
            assert!(plan([None, block, Some(item(gem, 1)), None]).is_none());
        }
    }

    #[test]
    fn exact_polished_blackstone_personal_uses_square_or_vertical_slabs() {
        for (source, output) in [
            ("blackstone", "polished_blackstone"),
            ("polished_blackstone", "polished_blackstone_bricks"),
        ] {
            let stack = Some(item(source, 2));
            let out = plan([stack; 4]).unwrap();
            assert_eq!(out.output, item(output, 4));
            assert_eq!(out.remaining, [Some(item(source, 1)); 4]);
        }
        let slab = Some(item("polished_blackstone_slab", 2));
        for grid in [[slab, None, slab, None], [None, slab, None, slab]] {
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("chiseled_polished_blackstone", 1));
            assert_eq!(
                out.remaining,
                grid.map(|slot| slot.map(|_| item("polished_blackstone_slab", 1)))
            );
        }
        assert!(plan([slab, slab, None, None]).is_none());
        assert!(plan([Some(item("cobbled_deepslate", 1)); 4]).is_none());
        assert!(
            plan([
                Some(item("blackstone", 1)),
                Some(item("blackstone", 1)),
                Some(item("blackstone", 1)),
                Some(item("polished_blackstone", 1))
            ])
            .is_none()
        );
    }

    #[test]
    fn exact_tuff_masonry_personal_needs_square_or_vertical_matching_slabs() {
        for (source, output) in [("tuff", "polished_tuff"), ("polished_tuff", "tuff_bricks")] {
            let stack = Some(item(source, 2));
            let out = plan([stack; 4]).unwrap();
            assert_eq!(out.output, item(output, 4));
            assert_eq!(out.remaining, [Some(item(source, 1)); 4]);
            assert!(plan([stack, stack, stack, None]).is_none());
        }
        for (source, output) in [
            ("tuff_slab", "chiseled_tuff"),
            ("tuff_brick_slab", "chiseled_tuff_bricks"),
        ] {
            let stack = Some(item(source, 2));
            for grid in [[stack, None, stack, None], [None, stack, None, stack]] {
                let out = plan(grid).unwrap();
                assert_eq!(out.output, item(output, 1));
                assert_eq!(out.remaining, grid.map(|slot| slot.map(|_| item(source, 1))));
            }
            assert!(plan([stack, stack, None, None]).is_none());
        }
        assert!(
            plan([
                Some(item("tuff_slab", 1)),
                None,
                Some(item("tuff_brick_slab", 1)),
                None
            ])
            .is_none()
        );
        assert!(
            plan([
                Some(item("tuff", 1)),
                Some(item("tuff", 1)),
                Some(item("tuff", 1)),
                Some(item("polished_tuff", 1))
            ])
            .is_none()
        );
    }

    #[test]
    fn exact_chiseled_masonry_personal_outputs() {
        for (source, output) in [
            ("stone_brick_slab", "chiseled_stone_bricks"),
            ("quartz_slab", "chiseled_quartz_block"),
            ("sandstone_slab", "chiseled_sandstone"),
            ("red_sandstone_slab", "chiseled_red_sandstone"),
        ] {
            let slab = Some(item(source, 2));
            let result = plan([None, slab, None, slab]).unwrap();
            assert_eq!(result.output, item(output, 1));
            let spare = Some(item(source, 1));
            assert_eq!(result.remaining, [None, spare, None, spare]);
            assert!(plan([slab, slab, None, None]).is_none());
        }
    }

    #[test]
    fn exact_mossy_brick_personal_sources() {
        let brick = Some(item("stone_bricks", 2));
        for source in ["vine", "moss_block"] {
            let moss = Some(item(source, 1));
            let result = plan([moss, None, None, brick]).unwrap();
            assert_eq!(result.output, item("mossy_stone_bricks", 1));
            assert_eq!(
                result.remaining,
                [None, None, None, Some(item("stone_bricks", 1))]
            );
            assert!(plan([moss, brick, brick, None]).is_none());
        }
    }

    #[test]
    fn exact_mossy_cobble_personal_sources() {
        let cobble = Some(item("cobblestone", 2));
        for source in ["vine", "moss_block"] {
            let moss = Some(item(source, 1));
            let result = plan([None, moss, cobble, None]).unwrap();
            assert_eq!(result.output, item("mossy_cobblestone", 1));
            assert_eq!(result.remaining, [None, None, Some(item("cobblestone", 1)), None]);
            assert!(plan([moss, moss, cobble, None]).is_none());
        }
    }

    #[test]
    fn exact_stone_brick_personal_square_preserves_spares() {
        let stone = Some(item("stone", 2));
        let result = plan([stone; 4]).unwrap();
        assert_eq!(result.output, item("stone_bricks", 4));
        assert_eq!(result.remaining, [Some(item("stone", 1)); 4]);
        assert!(plan([stone, stone, stone, Some(item("cobblestone", 1))]).is_none());
    }

    #[test]
    fn exact_jack_o_lantern_personal() {
        let carve = Some(item("carved_pumpkin", 2));
        let torch = Some(item("torch", 1));
        let plan_one = plan([None, carve, None, torch]).unwrap();
        assert_eq!(plan_one.output, item("jack_o_lantern", 1));
        assert_eq!(
            plan_one.remaining,
            [None, Some(item("carved_pumpkin", 1)), None, None]
        );
        assert!(plan([None, torch, None, carve]).is_none());
        assert!(plan([carve, torch, None, None]).is_none());
    }

    #[test]
    fn exact_ender_eye_and_powder_personal() {
        let rod = Some(item("blaze_rod", 2));
        let result = plan([None, rod, None, None]).unwrap();
        assert_eq!(result.output, item("blaze_powder", 2));
        assert_eq!(result.remaining, [None, Some(item("blaze_rod", 1)), None, None]);
        let powder = Some(item("blaze_powder", 2));
        let pearl = Some(item("ender_pearl", 1));
        let result = plan([pearl, None, None, powder]).unwrap();
        assert_eq!(result.output, item("ender_eye", 1));
        assert_eq!(
            result.remaining,
            [None, None, None, Some(item("blaze_powder", 1))]
        );
        assert!(plan([pearl, None, pearl, powder]).is_none());
    }

    #[test]
    fn exact_loom_personal_recipe_accepts_mixed_classic_planks_but_not_inversion() {
        let grid = [
            Some(item("string", 2)),
            Some(item("string", 1)),
            Some(item("birch_planks", 3)),
            Some(item("oak_planks", 1)),
        ];
        let result = plan(grid).unwrap();
        assert_eq!(result.output, item("loom", 1));
        assert_eq!(
            result.remaining,
            [Some(item("string", 1)), None, Some(item("birch_planks", 2)), None],
        );
        assert!(plan([grid[2], grid[3], grid[0], grid[1]]).is_none());
    }

    #[test]
    fn exact_wooden_control_recipes_in_personal_grid() {
        for species in ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"] {
            let input = Some(item(&format!("{species}_planks"), 2));
            assert_eq!(
                plan([None, input, None, None]).unwrap().output,
                item(&format!("{species}_button"), 1)
            );
            let result = plan([None, None, input, input]).unwrap();
            assert_eq!(result.output, item(&format!("{species}_pressure_plate"), 1));
            let spare = Some(item(&format!("{species}_planks"), 1));
            assert_eq!(result.remaining, [None, None, spare, spare]);
            let sticks = plan([input, None, input, None]).unwrap();
            assert_eq!(sticks.output, item("stick", 4));
            assert_eq!(sticks.remaining, [spare, None, spare, None]);
        }
        assert!(
            plan([
                Some(item("oak_planks", 1)),
                Some(item("birch_planks", 1)),
                None,
                None
            ])
            .is_none()
        );
    }

    #[test]
    fn exact_masonry_and_weighted_controls_in_personal_grid() {
        for (source, output) in [
            ("polished_blackstone", "polished_blackstone_pressure_plate"),
            ("iron_ingot", "heavy_weighted_pressure_plate"),
            ("gold_ingot", "light_weighted_pressure_plate"),
        ] {
            let input = Some(item(source, 2));
            let result = plan([None, None, input, input]).unwrap();
            assert_eq!(result.output, item(output, 1));
            assert_eq!(
                result.remaining,
                [None, None, Some(item(source, 1)), Some(item(source, 1))]
            );
        }
        assert_eq!(
            plan([None, None, None, Some(item("polished_blackstone", 1))])
                .unwrap()
                .output,
            item("polished_blackstone_button", 1),
        );
        assert!(
            plan([
                None,
                None,
                Some(item("polished_blackstone", 1)),
                Some(item("stone", 1))
            ])
            .is_none()
        );
    }

    #[test]
    fn exact_utility_minecart_personal_recipes_are_shapeless_and_bounded() {
        let cart = Some(item("minecart", 1));
        for (source, output) in [
            ("chest", "chest_minecart"),
            ("hopper", "hopper_minecart"),
            ("furnace", "furnace_minecart"),
            ("tnt", "tnt_minecart"),
        ] {
            let add_on = Some(item(source, 2));
            let result = plan([None, cart, add_on, None]).unwrap();
            assert_eq!(result.output, item(output, 1));
            assert_eq!(result.remaining, [None, None, Some(item(source, 1)), None]);
            assert!(plan([cart, add_on, add_on, None]).is_none());
        }
        assert!(plan([cart, Some(item("trapped_chest", 1)), None, None]).is_none());
    }

    #[test]
    fn exact_glowstone_needs_four_dust_and_preserves_every_extra_unit() {
        let grid = [
            Some(item("glowstone_dust", 4)),
            Some(item("glowstone_dust", 3)),
            Some(item("glowstone_dust", 1)),
            Some(item("glowstone_dust", 1)),
        ];
        let result = plan(grid).unwrap();
        assert_eq!(result.output, item("glowstone", 1));
        assert_eq!(
            result.remaining,
            [
                Some(item("glowstone_dust", 3)),
                Some(item("glowstone_dust", 2)),
                None,
                None
            ]
        );
        let mut wrong = grid;
        wrong[3] = Some(item("redstone", 1));
        assert_eq!(plan(wrong), None);
        wrong[3] = None;
        assert_eq!(plan(wrong), None);
    }

    #[test]
    fn gold_ingot_unpacks_in_any_single_personal_slot_but_not_with_other_materials() {
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = Some(item("gold_ingot", 2));
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("gold_nugget", 9));
            grid[(slot + 1) % 4] = Some(item("charcoal", 1));
            assert!(plan(grid).is_none());
        }
    }

    #[test]
    fn iron_ingot_unpacks_in_any_single_personal_slot_but_not_with_other_materials() {
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = Some(item("iron_ingot", 2));
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("iron_nugget", 9));
            grid[(slot + 1) % 4] = Some(item("charcoal", 1));
            assert!(plan(grid).is_none());
        }
    }

    #[test]
    fn exact_personal_metal_trapdoors_need_four_matching_ingots() {
        for (ingot, trapdoor, other) in [
            ("iron_ingot", "iron_trapdoor", "copper_ingot"),
            ("copper_ingot", "copper_trapdoor", "iron_ingot"),
        ] {
            let source = Some(item(ingot, 2));
            let out = plan([source; 4]).unwrap();
            assert_eq!(out.output, item(trapdoor, 1));
            assert_eq!(out.remaining, [Some(item(ingot, 1)); 4]);
            assert_eq!(plan([source, source, source, Some(item(other, 1))]), None);
            assert_eq!(plan([source, source, source, None]), None);
        }
    }

    #[test]
    fn exact_cut_copper_square_retains_age_and_wax_without_mixing() {
        for (block, cut) in [
            ("copper_block", "cut_copper"),
            ("exposed_copper", "exposed_cut_copper"),
            ("weathered_copper", "weathered_cut_copper"),
            ("oxidized_copper", "oxidized_cut_copper"),
            ("waxed_copper_block", "waxed_cut_copper"),
            ("waxed_exposed_copper", "waxed_exposed_cut_copper"),
            ("waxed_weathered_copper", "waxed_weathered_cut_copper"),
            ("waxed_oxidized_copper", "waxed_oxidized_cut_copper"),
        ] {
            let source = Some(item(block, 2));
            let out = plan([source; 4]).unwrap();
            assert_eq!(out.output, item(cut, 4));
            assert_eq!(out.remaining, [Some(item(block, 1)); 4]);
            let other = if block == "copper_block" {
                "waxed_copper_block"
            } else {
                "copper_block"
            };
            assert_eq!(plan([source, source, source, Some(item(other, 1))]), None);
            assert_eq!(plan([source, source, source, None]), None);
        }
        assert_eq!(plan([Some(item("raw_copper_block", 1)); 4]), None);
    }

    #[test]
    fn exact_copper_blocks_unpack_raw_and_smelted_material_separately() {
        for (block, ingredient) in [
            ("copper_block", "copper_ingot"),
            ("raw_copper_block", "raw_copper"),
        ] {
            for at in 0..4 {
                let mut grid = [None; 4];
                grid[at] = Some(item(block, 2));
                let out = plan(grid).unwrap();
                assert_eq!(out.output, item(ingredient, 9));
                assert_eq!(out.remaining[at], Some(item(block, 1)));
                grid[(at + 1) % 4] = Some(item("raw_copper", 1));
                assert_eq!(plan(grid), None);
            }
        }
        assert_eq!(plan([Some(item("exposed_copper", 1)), None, None, None]), None);
        assert_eq!(
            plan([Some(item("waxed_copper_block", 1)), None, None, None]),
            None
        );
    }

    #[test]
    fn exact_metal_blocks_unpack_in_any_personal_cell_and_refuse_mixed_grid() {
        for (block, ingot) in [("iron_block", "iron_ingot"), ("gold_block", "gold_ingot")] {
            for slot in 0..4 {
                let mut grid = [None; 4];
                grid[slot] = Some(item(block, 2));
                let out = plan(grid).unwrap();
                assert_eq!(out.output, item(ingot, 9));
                assert_eq!(out.remaining[slot], Some(item(block, 1)));
                grid[(slot + 1) % 4] = Some(item(ingot, 1));
                assert_eq!(plan(grid), None);
            }
        }
    }

    #[test]
    fn exact_primary_dye_personal_grid_debits_only_one_native_source() {
        for (input, output, count) in [
            ("ink_sac", "black_dye", 1),
            ("wither_rose", "black_dye", 1),
            ("cornflower", "blue_dye", 1),
            ("lapis_lazuli", "blue_dye", 1),
            ("dandelion", "yellow_dye", 1),
            ("sunflower", "yellow_dye", 2),
            ("orange_tulip", "orange_dye", 1),
            ("lily_of_the_valley", "white_dye", 1),
            ("allium", "magenta_dye", 1),
            ("azure_bluet", "light_gray_dye", 1),
            ("blue_orchid", "light_blue_dye", 1),
            ("cactus_flower", "pink_dye", 1),
            ("closed_eyeblossom", "gray_dye", 1),
            ("cocoa_beans", "brown_dye", 1),
            ("lilac", "magenta_dye", 2),
            ("open_eyeblossom", "orange_dye", 1),
            ("oxeye_daisy", "light_gray_dye", 1),
            ("peony", "pink_dye", 2),
            ("pink_petals", "pink_dye", 1),
            ("pink_tulip", "pink_dye", 1),
            ("pitcher_plant", "cyan_dye", 2),
            ("poppy", "red_dye", 1),
            ("red_tulip", "red_dye", 1),
            ("rose_bush", "red_dye", 2),
            ("torchflower", "orange_dye", 1),
            ("white_tulip", "light_gray_dye", 1),
            ("wildflowers", "yellow_dye", 1),
        ] {
            for slot in 0..4 {
                let mut grid = [None; 4];
                grid[slot] = Some(item(input, 2));
                let result = plan(grid).unwrap();
                assert_eq!(result.output, item(output, count));
                assert_eq!(result.remaining[slot], Some(item(input, 1)));
                grid[(slot + 1) % 4] = Some(item(input, 1));
                assert!(plan(grid).is_none());
            }
        }
        for wrong in [
            "glow_ink_sac",
            "crimson_fungus",
            "black_dye",
            "blue_dye",
            "yellow_dye",
        ] {
            assert!(plan([Some(item(wrong, 1)), None, None, None]).is_none());
        }
    }

    #[test]
    fn exact_two_dye_blends_share_personal_shapeless_counts_and_materials() {
        let blends = [
            ("black_dye", "white_dye", "gray_dye"),
            ("blue_dye", "green_dye", "cyan_dye"),
            ("blue_dye", "red_dye", "purple_dye"),
            ("blue_dye", "white_dye", "light_blue_dye"),
            ("gray_dye", "white_dye", "light_gray_dye"),
            ("green_dye", "white_dye", "lime_dye"),
            ("pink_dye", "purple_dye", "magenta_dye"),
            ("red_dye", "white_dye", "pink_dye"),
            ("red_dye", "yellow_dye", "orange_dye"),
        ];
        for (first, second, output) in blends {
            for a in 0..4 {
                for b in (0..4).filter(|&b| b != a) {
                    let mut grid = [None; 4];
                    grid[a] = Some(item(first, 3));
                    grid[b] = Some(item(second, 1));
                    let result = plan(grid).unwrap();
                    let mut remaining = [None; 4];
                    remaining[a] = Some(item(first, 2));
                    assert_eq!(result.output, item(output, 2));
                    assert_eq!(result.remaining, remaining);
                    let extra = (0..4).find(|&i| i != a && i != b).unwrap();
                    grid[extra] = Some(item("stick", 1));
                    assert!(plan(grid).is_none());
                }
            }
        }
        for (a, b) in [
            ("blue_dye", "blue_dye"),
            ("white_dye", "white_dye"),
            ("blue_dye", "black_dye"),
            ("lapis_lazuli", "green_dye"),
            ("blue_dye", "bone_meal"),
        ] {
            assert!(plan([Some(item(a, 2)), None, None, Some(item(b, 1))]).is_none());
        }
    }

    #[test]
    fn exact_multi_dye_blends_need_each_repeated_personal_cell() {
        let cases: [(&[&str], &str, i32); 3] = [
            (&["black_dye", "white_dye", "white_dye"], "light_gray_dye", 3),
            (&["blue_dye", "red_dye", "pink_dye"], "magenta_dye", 3),
            (&["blue_dye", "red_dye", "red_dye", "white_dye"], "magenta_dye", 4),
        ];
        for (inputs, output, count) in cases {
            for a in 0..4 {
                for b in (0..4).filter(|&b| b != a) {
                    for c in (0..4).filter(|&c| c != a && c != b) {
                        let d = (0..4).find(|&d| d != a && d != b && d != c).unwrap();
                        let mut grid = [None; 4];
                        let mut remaining = [None; 4];
                        for (i, (&name, slot)) in inputs.iter().zip([a, b, c, d]).enumerate() {
                            grid[slot] = Some(item(name, i as i32 + 1));
                            remaining[slot] = (i != 0).then(|| item(name, i as i32));
                        }
                        let out = plan(grid).unwrap();
                        assert_eq!(out.output, item(output, count));
                        assert_eq!(out.remaining, remaining);
                    }
                }
            }
        }
        // Extra units inside a stack are not extra recipe cells.
        let gray = plan([Some(item("black_dye", 1)), Some(item("white_dye", 2)), None, None]).unwrap();
        assert_eq!(gray.output, item("gray_dye", 2));
        for inputs in [
            ["black_dye", "black_dye", "white_dye", ""],
            ["blue_dye", "red_dye", "white_dye", ""],
            ["blue_dye", "red_dye", "white_dye", "white_dye"],
            ["lapis_lazuli", "red_dye", "red_dye", "white_dye"],
        ] {
            assert!(plan(inputs.map(|name| (!name.is_empty()).then(|| item(name, 2)))).is_none());
        }
    }

    #[test]
    fn exact_colored_carpet_personal_grid_needs_matching_wool_in_one_row() {
        for (wool, output) in [
            ("red_wool", "red_carpet"),
            ("light_blue_wool", "light_blue_carpet"),
        ] {
            let stack = Some(item(wool, 2));
            for grid in [[stack, stack, None, None], [None, None, stack, stack]] {
                let crafted = plan(grid).unwrap();
                assert_eq!(crafted.output, item(output, 3));
                assert_eq!(crafted.remaining, grid.map(|slot| slot.map(|_| item(wool, 1))));
            }
            assert!(plan([stack, None, stack, None]).is_none());
            assert!(plan([stack, Some(item("white_wool", 1)), None, None]).is_none());
        }
    }

    #[test]
    fn exact_amethyst_personal_grid_accepts_four_shards_without_unpacking() {
        let shard = Some(item("amethyst_shard", 2));
        let result = plan([shard; 4]).unwrap();
        assert_eq!(result.output, item("amethyst_block", 1));
        assert_eq!(result.remaining, [Some(item("amethyst_shard", 1)); 4]);
        assert!(plan([shard, shard, shard, Some(item("glass", 1))]).is_none());
        assert!(plan([Some(item("amethyst_block", 1)), None, None, None]).is_none());
    }

    #[test]
    fn exact_prismarine_personal_grid_is_one_way_and_debits_each_shard() {
        let shard = Some(item("prismarine_shard", 2));
        let recipe = [shard; 4];
        let crafted = plan(recipe).unwrap();
        assert_eq!(crafted.output, item("prismarine", 1));
        assert_eq!(crafted.remaining, [Some(item("prismarine_shard", 1)); 4]);
        for replacement in [
            None,
            Some(item("prismarine_crystals", 1)),
            Some(item("prismarine", 1)),
        ] {
            let mut grid = recipe;
            grid[3] = replacement;
            assert!(plan(grid).is_none());
        }
        assert!(plan([Some(item("prismarine", 1)), None, None, None]).is_none());
    }

    #[test]
    fn exact_netherite_block_unpacks_from_one_personal_slot_only() {
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = Some(item("netherite_block", 2));
            let crafted = plan(grid).unwrap();
            assert_eq!(crafted.output, item("netherite_ingot", 9));
            assert_eq!(crafted.remaining[slot], Some(item("netherite_block", 1)));
            grid[(slot + 1) % 4] = Some(item("gold_ingot", 1));
            assert!(plan(grid).is_none());
        }
    }

    #[test]
    fn hay_block_unpacks_in_any_single_personal_slot_but_not_with_other_materials() {
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = Some(item("hay_block", 2));
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("wheat", 9));
            grid[(slot + 1) % 4] = Some(item("charcoal", 1));
            assert!(plan(grid).is_none());
        }
    }

    #[test]
    fn coal_block_unpacks_in_any_single_personal_slot_but_not_with_other_materials() {
        for slot in 0..4 {
            let mut grid = [None; 4];
            grid[slot] = Some(item("coal_block", 2));
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("coal", 9));
            grid[(slot + 1) % 4] = Some(item("charcoal", 1));
            assert!(plan(grid).is_none());
        }
    }

    #[test]
    fn single_bone_or_bone_block_make_distinct_meal_quantities() {
        for (material, count) in [("bone", 3), ("bone_block", 9)] {
            for i in 0..4 {
                let mut grid = [None; 4];
                grid[i] = Some(item(material, 2));
                let out = plan(grid).unwrap();
                assert_eq!(out.output, item("bone_meal", count));
                grid[i] = Some(item(material, 1));
                assert_eq!(out.remaining, grid);
                grid[(i + 1) % 4] = Some(item("bone", 1));
                assert_eq!(plan(grid), None);
            }
        }
    }

    #[test]
    fn carpet_and_snow_require_exact_rows_and_square() {
        let white = Some(item("white_wool", 2));
        for (row, rest) in [
            (
                [white, white, None, None],
                [
                    Some(item("white_wool", 1)),
                    Some(item("white_wool", 1)),
                    None,
                    None,
                ],
            ),
            (
                [None, None, white, white],
                [
                    None,
                    None,
                    Some(item("white_wool", 1)),
                    Some(item("white_wool", 1)),
                ],
            ),
        ] {
            let out = plan(row).unwrap();
            assert_eq!(out.output, item("white_carpet", 3));
            assert_eq!(out.remaining, rest);
        }
        assert_eq!(plan([white, None, white, None]), None);
        assert_eq!(plan([white, Some(item("gray_wool", 1)), None, None]), None);
        let snow = Some(item("snowball", 3));
        let out = plan([snow; 4]).unwrap();
        assert_eq!(out.output, item("snow_block", 1));
        assert_eq!(out.remaining, [Some(item("snowball", 2)); 4]);
        assert_eq!(plan([snow, snow, snow, None]), None);
    }

    #[test]
    fn pumpkin_pie_requires_three_exact_shapeless_ingredients() {
        for empty in 0..4 {
            let mut grid = [None; 4];
            for (slot, ingredient) in (0..4).filter(|&i| i != empty).zip(["egg", "sugar", "pumpkin"]) {
                grid[slot] = Some(item(ingredient, 2));
            }
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("pumpkin_pie", 1));
            assert_eq!(
                out.remaining,
                grid.map(|slot| slot.map(|s| ItemStack::new(s.item, 1)))
            );
            grid[empty] = Some(item("sugar", 1));
            assert_eq!(plan(grid), None);
        }
        assert_eq!(
            plan([
                Some(item("egg", 1)),
                Some(item("sugar", 1)),
                Some(item("carved_pumpkin", 1)),
                None
            ]),
            None
        );
    }

    #[test]
    fn iron_tools_use_valid_patterns_and_craft_at_full_durability() {
        for (a, b) in [(0, 3), (1, 2)] {
            let mut grid = [None; 4];
            grid[a] = Some(item("iron_ingot", 2));
            grid[b] = Some(item("iron_ingot", 1));
            let out = plan(grid).unwrap();
            assert_eq!(out.output, item("shears", 1));
            grid[a] = Some(item("iron_ingot", 1));
            grid[b] = None;
            assert_eq!(out.remaining, grid);
        }
        for a in 0..4 {
            for b in (0..4).filter(|b| *b != a) {
                let mut grid = [None; 4];
                grid[a] = Some(item("iron_ingot", 1));
                grid[b] = Some(item("flint", 1));
                assert_eq!(
                    plan(grid).map(|p| (p.output, p.remaining)),
                    Some((item("flint_and_steel", 1), [None; 4]))
                );
            }
        }
        let iron = Some(item("iron_ingot", 1));
        assert_eq!(plan([iron, None, iron, None]), None);
        assert_eq!(plan([iron, None, None, Some(item("iron_nugget", 1))]), None);
    }

    #[test]
    fn new_recipes_reject_extra_slots_reversed_torches_and_mixed_squares() {
        let coal = Some(item("coal", 1));
        let stick = Some(item("stick", 1));
        let sand = Some(item("sand", 1));
        let red_sand = Some(item("red_sand", 1));
        let string = Some(item("string", 1));
        for grid in [
            [stick, None, coal, None],
            [coal, stick, None, None],
            [coal, None, None, stick],
            [coal, string, stick, None],
            [Some(item("coal_block", 1)), None, stick, None],
            [Some(item("coal", 1).with_damage(1)), None, stick, None],
            [sand, sand, sand, red_sand],
            [sand, sand, string, string],
            [sand, sand, sand, None],
            [string, string, string, None],
        ] {
            assert_eq!(plan(grid), None, "{grid:?}");
        }
    }

    #[test]
    fn wrong_shapes_materials_and_noncanonical_counts_never_craft() {
        let plank = Some(item("oak_planks", 1));
        let log = Some(item("oak_log", 1));
        for grid in [
            [None; 4],
            [plank, Some(item("birch_planks", 1)), None, None],
            [plank, None, None, plank],
            [plank, plank, plank, None],
            [plank, None, log, None],
            [plank, plank, plank, log],
            [log, None, log, None],
            [Some(item("stripped_oak_log", 1)), None, None, None],
            [Some(item("cherry_log", 1)), None, None, None],
            [Some(item("cherry_planks", 1)), None, plank, None],
            [Some(item("oak_log", 65)), None, None, None],
            [Some(item("oak_log", 0)), None, None, None],
            [Some(item("oak_log", -1)), None, None, None],
            [Some(item("oak_log", 1).with_damage(1)), None, None, None],
            [Some(ItemStack::new(u16::MAX, 1)), None, None, None],
            [Some(ItemStack::new(morecore_data::AIR_ITEM, 1)), None, None, None],
        ] {
            assert_eq!(plan(grid), None, "{grid:?}");
        }
    }
}
