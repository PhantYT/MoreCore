//! Ordinary carrot loot for an accepted, unenchanted manual harvest.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

pub(in crate::game) fn is_carrot(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "carrots"
}

/// The vanilla 1.21.11 loot table always gives one carrot. Age 7 adds
/// another carrot and three independent 4/7 bonus trials. Combine the two
/// identical loot pools into one ordinary stack for admission and pickup.
pub(in crate::game) fn drops(state: BlockState, rolls: [u8; 3]) -> Option<ItemStack> {
    if !is_carrot(state) || rolls.into_iter().any(|roll| roll >= 7) {
        return None;
    }
    let count = match state.get("age")?.parse::<u8>().ok()? {
        0..=6 => 1,
        7 => 2 + rolls.into_iter().filter(|&roll| roll < 4).count() as i32,
        _ => return None,
    };
    Some(ItemStack::new(item_by_name("carrot")?, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_immature_age_drops_exactly_one_carrot() {
        let item = item_by_name("carrot").unwrap();
        for age in 0..7 {
            let state = BlockState::parse(&format!("carrots[age={age}]")).unwrap();
            assert_eq!(drops(state, [0; 3]), Some(ItemStack::new(item, 1)));
            assert_eq!(drops(state, [6; 3]), Some(ItemStack::new(item, 1)));
        }
    }

    #[test]
    fn mature_carrot_counts_match_extra_loot_pool_and_probability() {
        let state = BlockState::parse("carrots[age=7]").unwrap();
        let item = item_by_name("carrot").unwrap();
        let mut totals = [0; 4];
        for a in 0..7 {
            for b in 0..7 {
                for c in 0..7 {
                    let loot = drops(state, [a, b, c]).unwrap();
                    assert_eq!(loot.item, item);
                    assert_eq!(loot.damage, 0);
                    totals[usize::try_from(loot.count - 2).unwrap()] += 1;
                }
            }
        }
        assert_eq!(totals, [27, 108, 144, 64]);
    }

    #[test]
    fn rejects_other_plants_unknown_states_and_out_of_range_rolls() {
        for state in ["potatoes[age=7]", "wheat[age=7]", "beetroots", "air"] {
            assert!(drops(BlockState::parse(state).unwrap(), [0; 3]).is_none());
        }
        assert!(drops(BlockState(u16::MAX), [0; 3]).is_none());
        let mature = BlockState::parse("carrots[age=7]").unwrap();
        assert!(drops(mature, [0, 7, 0]).is_none());
    }
}
