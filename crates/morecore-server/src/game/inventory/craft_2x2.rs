//! Pure bounded ordinary crafting in the player inventory. The caller attests that
//! visible stacks have no unrepresented components and atomically applies a plan.

use morecore_data::{ITEMS, item_by_name};
use morecore_protocol::packets::play::ItemStack;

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

/// Plan one craft from four row-major slots. This is a conservative subset
/// of the vanilla recipe ingredient tags: no stripped logs, wood, or newer species.
pub(super) fn plan(grid: [Option<ItemStack>; 4]) -> Option<CraftPlan> {
    let mut mask = 0u8;
    let mut planks = true;
    let mut matching_planks = None;
    for (i, stack) in grid.iter().enumerate() {
        let Some(stack) = stack else { continue };
        let item = ITEMS.get(usize::from(stack.item))?;
        if stack.damage != 0 || !(1..=i32::from(item.max_stack)).contains(&stack.count) {
            return None;
        }
        mask |= 1 << i;
        planks &= WOOD.iter().any(|&(_, plank)| plank == item.name);
        matching_planks = WOOD
            .iter()
            .find_map(|&(log, plank)| (log == item.name).then_some(plank));
    }
    let (result, count) = match mask {
        0b0101 | 0b1010 if planks => ("stick", 4),
        0b1111 if planks => ("crafting_table", 1),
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

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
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
    fn wrong_shapes_materials_and_noncanonical_counts_never_craft() {
        let plank = Some(item("oak_planks", 1));
        let log = Some(item("oak_log", 1));
        for grid in [
            [None; 4],
            [plank, plank, None, None],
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
