//! Ordinary potato loot for accepted unenchanted manual harvests.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

pub(in crate::game) fn is_potato(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "potatoes"
}

/// Vanilla 1.21.11 gives one potato at every age. Age seven adds
/// another potato, three independent 4/7 bonus trials and an independent
/// 2% chance of exactly one poisonous potato. Merge ordinary potatoes
/// into a single stack; the distinct poisonous potato uses a second entity.
pub(in crate::game) fn drops(
    state: BlockState,
    rolls: [u8; 3],
    poison_roll: u8,
) -> Option<[Option<ItemStack>; 2]> {
    if !is_potato(state) || rolls.into_iter().any(|roll| roll >= 7) || poison_roll >= 100 {
        return None;
    }
    let potato = item_by_name("potato")?;
    match state.get("age")? {
        "0" | "1" | "2" | "3" | "4" | "5" | "6" => Some([Some(ItemStack::new(potato, 1)), None]),
        "7" => {
            let count = 2 + rolls.into_iter().filter(|&roll| roll < 4).count() as i32;
            let poison = if poison_roll < 2 {
                Some(ItemStack::new(item_by_name("poisonous_potato")?, 1))
            } else {
                None
            };
            Some([Some(ItemStack::new(potato, count)), poison])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immature_ages_have_one_potato_and_never_poison() {
        let potato = ItemStack::new(item_by_name("potato").unwrap(), 1);
        for age in 0..7 {
            let state = BlockState::parse(&format!("potatoes[age={age}]")).unwrap();
            assert_eq!(drops(state, [0; 3], 0), Some([Some(potato), None]));
            assert_eq!(drops(state, [6; 3], 99), Some([Some(potato), None]));
        }
    }

    #[test]
    fn mature_potatoes_match_both_independent_loot_rolls() {
        let mature = BlockState::parse("potatoes[age=7]").unwrap();
        let potato = item_by_name("potato").unwrap();
        let poisoned = ItemStack::new(item_by_name("poisonous_potato").unwrap(), 1);
        let mut totals = [0; 4];
        for a in 0..7 {
            for b in 0..7 {
                for c in 0..7 {
                    for rare in 0..100 {
                        let [ordinary, poison] = drops(mature, [a, b, c], rare).unwrap();
                        let ordinary = ordinary.unwrap();
                        assert_eq!(ordinary.item, potato);
                        assert_eq!(poison, (rare < 2).then_some(poisoned));
                        totals[usize::try_from(ordinary.count - 2).unwrap()] += 1;
                    }
                }
            }
        }
        assert_eq!(totals, [2700, 10800, 14400, 6400]);
    }

    #[test]
    fn wrong_plants_unknown_states_and_out_of_range_rolls_do_not_drop() {
        for name in ["wheat[age=7]", "carrots[age=7]", "beetroots", "air"] {
            assert_eq!(drops(BlockState::parse(name).unwrap(), [0; 3], 0), None);
        }
        assert_eq!(drops(BlockState(u16::MAX), [0; 3], 0), None);
        let mature = BlockState::parse("potatoes[age=7]").unwrap();
        assert_eq!(drops(mature, [0, 0, 7], 0), None);
        assert_eq!(drops(mature, [0; 3], 100), None);
    }
}
