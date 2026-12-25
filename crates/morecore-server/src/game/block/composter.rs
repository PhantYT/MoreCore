//! A small deterministic composter: guaranteed ingredients and a bounded first-layer subset.

use morecore_data::{BlockState, ITEMS};
use morecore_protocol::packets::play::ItemStack;

pub const MATURATION_TICKS: u64 = 20;
const LEVELS: [&str; 9] = ["0", "1", "2", "3", "4", "5", "6", "7", "8"];

#[derive(Debug, PartialEq, Eq)]
pub enum Use {
    Fill {
        replacement: BlockState,
        maturation: Option<BlockState>,
    },
    Extract {
        replacement: BlockState,
    },
    Unchanged,
}

/// Distinguishes an empty hand from a noncanonical held stack.
pub fn held_name(stack: Option<ItemStack>) -> Option<Option<&'static str>> {
    let Some(stack) = stack else {
        return Some(None);
    };
    let item = ITEMS.get(usize::from(stack.item))?;
    (stack.damage == 0 && (1..=i32::from(item.max_stack)).contains(&stack.count)).then_some(Some(item.name))
}

pub fn needs_ground_id(state: BlockState, stack: Option<ItemStack>) -> bool {
    held_name(stack).is_some_and(|item| matches!(plan(state, item), Some(Use::Extract { .. })))
}

pub fn plan(state: BlockState, item: Option<&str>) -> Option<Use> {
    if !state.is_valid() || state.block().name != "composter" {
        return None;
    }
    let level = state.get("level")?;
    let old = LEVELS.iter().position(|&n| n == level)?;
    // A ready composter's default block interaction wins even when the
    // held item is not compostable. The caller has already validated it.
    if old == 8 {
        return Some(Use::Extract {
            replacement: state.with("level", "0")?,
        });
    }
    let first_only = matches!(
        item,
        Some(
            "wheat_seeds"
                | "beetroot_seeds"
                | "melon_seeds"
                | "pumpkin_seeds"
                | "hanging_roots"
                | "spore_blossom"
                | "poppy"
                | "dandelion"
        )
    );
    let guaranteed = matches!(item, Some("cake" | "pumpkin_pie"));
    if item.is_none() {
        return Some(Use::Unchanged);
    }
    // A recognized but unsupported random input still belongs to this
    // interaction. Passing it through could place a held block above the pot.
    if first_only && old != 0 {
        return Some(Use::Unchanged);
    }
    if !(first_only || guaranteed) {
        return None;
    }
    if old >= 7 {
        return Some(Use::Unchanged);
    }
    let next = old + 1;
    Some(Use::Fill {
        replacement: state.with("level", LEVELS[next])?,
        maturation: (next == 7).then(|| state.with("level", "8")).flatten(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_supported_ingredient_extracts_only_ready_compost_without_a_fill() {
        let empty = BlockState::default_of("composter").unwrap();
        let maturing = empty.with("level", "7").unwrap();
        let ready = empty.with("level", "8").unwrap();
        for ingredient in [
            "cake",
            "pumpkin_pie",
            "wheat_seeds",
            "beetroot_seeds",
            "melon_seeds",
            "pumpkin_seeds",
        ] {
            assert_eq!(plan(maturing, Some(ingredient)), Some(Use::Unchanged));
            assert_eq!(
                plan(ready, Some(ingredient)),
                Some(Use::Extract { replacement: empty })
            );
        }
        let pie = morecore_data::item_by_name("pumpkin_pie").unwrap();
        assert!(needs_ground_id(ready, None));
        assert!(needs_ground_id(ready, Some(ItemStack::new(pie, 1))));
        assert!(!needs_ground_id(maturing, Some(ItemStack::new(pie, 1))));
        assert!(!needs_ground_id(ready, Some(ItemStack::new(pie, 0))));
    }

    #[test]
    fn ready_composter_extracts_before_an_unrelated_held_item_can_be_used() {
        let empty = BlockState::default_of("composter").unwrap();
        let ready = empty.with("level", "8").unwrap();
        for name in ["stone", "stick", "iron_pickaxe"] {
            let item = morecore_data::item_by_name(name).unwrap();
            let held = ItemStack::new(item, 1);
            assert_eq!(held_name(Some(held)), Some(Some(name)));
            assert!(needs_ground_id(ready, Some(held)));
            assert!(!needs_ground_id(ready, Some(ItemStack::new(item, 0))));
            assert_eq!(plan(ready, Some(name)), Some(Use::Extract { replacement: empty }));
            for level in &LEVELS[..8] {
                let unready = empty.with("level", level).unwrap();
                assert!(!needs_ground_id(unready, Some(held)));
                assert_eq!(plan(unready, Some(name)), None);
            }
        }
        let stone = morecore_data::item_by_name("stone").unwrap();
        assert!(!needs_ground_id(ready, Some(ItemStack::new(stone, 65))));
        assert!(!needs_ground_id(BlockState::AIR, Some(ItemStack::new(stone, 1))));
    }

    #[test]
    fn four_crop_seeds_only_guarantee_the_empty_first_layer() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let layer_one = parse("composter[level=1]");
        for seed in ["wheat_seeds", "beetroot_seeds", "melon_seeds", "pumpkin_seeds"] {
            assert_eq!(
                plan(parse("composter[level=0]"), Some(seed)),
                Some(Use::Fill {
                    replacement: layer_one,
                    maturation: None
                })
            );
            for level in 1..=7 {
                assert_eq!(
                    plan(parse(&format!("composter[level={level}]")), Some(seed)),
                    Some(Use::Unchanged)
                );
            }
        }
        assert_eq!(plan(parse("composter[level=0]"), Some("stick")), None);
    }

    #[test]
    fn hanging_roots_and_spore_blossom_fill_only_the_guaranteed_empty_layer() {
        let empty = BlockState::default_of("composter").unwrap();
        let layer_one = empty.with("level", "1").unwrap();
        for ingredient in ["hanging_roots", "spore_blossom"] {
            assert_eq!(
                plan(empty, Some(ingredient)),
                Some(Use::Fill {
                    replacement: layer_one,
                    maturation: None
                })
            );
            for level in &LEVELS[1..8] {
                assert_eq!(
                    plan(empty.with("level", level).unwrap(), Some(ingredient)),
                    Some(Use::Unchanged)
                );
            }
            let ready = empty.with("level", "8").unwrap();
            assert_eq!(
                plan(ready, Some(ingredient)),
                Some(Use::Extract { replacement: empty })
            );
            let stack = ItemStack::new(morecore_data::item_by_name(ingredient).unwrap(), 1);
            assert!(needs_ground_id(ready, Some(stack)));
            assert!(!needs_ground_id(layer_one, Some(stack)));
        }
        assert_eq!(plan(empty, Some("rooted_dirt")), None);
    }

    #[test]
    fn common_flowers_fill_empty_composter_without_falling_through_to_placement() {
        let empty = BlockState::default_of("composter").unwrap();
        for flower in ["poppy", "dandelion"] {
            assert_eq!(
                plan(empty, Some(flower)),
                Some(Use::Fill {
                    replacement: empty.with("level", "1").unwrap(),
                    maturation: None
                })
            );
            for layer in &LEVELS[1..8] {
                assert_eq!(
                    plan(empty.with("level", layer).unwrap(), Some(flower)),
                    Some(Use::Unchanged)
                );
            }
        }
        assert_eq!(plan(empty, Some("flower_pot")), None);
    }

    #[test]
    fn guaranteed_fill_schedules_only_final_layer_and_pays_one_ready_extraction() {
        let empty = BlockState::default_of("composter").unwrap();
        for (i, &level) in LEVELS.iter().enumerate() {
            let state = empty.with("level", level).unwrap();
            if i < 7 {
                let replacement = empty.with("level", LEVELS[i + 1]).unwrap();
                let maturation = (i == 6).then(|| empty.with("level", "8").unwrap());
                for input in ["cake", "pumpkin_pie"] {
                    assert_eq!(
                        plan(state, Some(input)),
                        Some(Use::Fill {
                            replacement,
                            maturation
                        })
                    );
                }
            } else if i == 7 {
                assert_eq!(plan(state, Some("cake")), Some(Use::Unchanged));
            }
            if i == 8 {
                assert_eq!(plan(state, None), Some(Use::Extract { replacement: empty }));
            } else {
                assert_eq!(plan(state, None), Some(Use::Unchanged));
            }
        }
        assert_eq!(plan(BlockState::AIR, Some("cake")), None);
        assert_eq!(plan(BlockState(u16::MAX), None), None);
    }
}
