//! Ordinary beetroot drops for accepted manual harvesting.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

pub(in crate::game) fn is_beetroot(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "beetroots"
}

/// A vanilla 1.21.11 immature crop yields a seed only. At age 3 the
/// first pool yields one beetroot instead, and a second pool yields one
/// seed plus three independent 4/7 bonus trials without Fortune.
pub(in crate::game) fn drops(state: BlockState, rolls: [u8; 3]) -> Option<[Option<ItemStack>; 2]> {
    if !is_beetroot(state) || rolls.into_iter().any(|roll| roll >= 7) {
        return None;
    }
    let seed_id = item_by_name("beetroot_seeds")?;
    match state.get("age")? {
        "0" | "1" | "2" => Some([None, Some(ItemStack::new(seed_id, 1))]),
        "3" => Some([
            Some(ItemStack::new(item_by_name("beetroot")?, 1)),
            Some(ItemStack::new(
                seed_id,
                1 + rolls.into_iter().filter(|&roll| roll < 4).count() as i32,
            )),
        ]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_immature_age_drops_exactly_one_seed_and_no_beetroot() {
        let seed = ItemStack::new(item_by_name("beetroot_seeds").unwrap(), 1);
        for age in 0..3 {
            let state = BlockState::parse(&format!("beetroots[age={age}]")).unwrap();
            assert_eq!(drops(state, [0; 3]), Some([None, Some(seed)]));
            assert_eq!(drops(state, [6; 3]), Some([None, Some(seed)]));
        }
    }

    #[test]
    fn mature_crop_has_one_beetroot_and_one_to_four_seeds() {
        let state = BlockState::parse("beetroots[age=3]").unwrap();
        let beetroot = ItemStack::new(item_by_name("beetroot").unwrap(), 1);
        let seed_id = item_by_name("beetroot_seeds").unwrap();
        let mut totals = [0; 4];
        for a in 0..7 {
            for b in 0..7 {
                for c in 0..7 {
                    let [root, seed] = drops(state, [a, b, c]).unwrap();
                    assert_eq!(root, Some(beetroot));
                    let seed = seed.unwrap();
                    assert_eq!(seed.item, seed_id);
                    totals[usize::try_from(seed.count - 1).unwrap()] += 1;
                }
            }
        }
        assert_eq!(totals, [27, 108, 144, 64]);
    }

    #[test]
    fn rejects_other_plants_unknown_states_and_out_of_range_rolls() {
        for name in ["wheat[age=7]", "carrots[age=3]", "potatoes", "air"] {
            assert_eq!(drops(BlockState::parse(name).unwrap(), [0; 3]), None);
        }
        assert_eq!(drops(BlockState(u16::MAX), [0; 3]), None);
        let mature = BlockState::parse("beetroots[age=3]").unwrap();
        assert_eq!(drops(mature, [0, 0, 7]), None);
    }
}
