//! Ordinary Nether wart loot for accepted unenchanted manual harvests.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

pub(in crate::game) fn is_wart(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "nether_wart"
}

/// Vanilla Java 1.21.11 gives one wart at ages zero through two and
/// a uniform two through four at age three. The caller supplies one
/// uniform sample from 0..3. Fortune and explosions are out of scope.
pub(in crate::game) fn drops(state: BlockState, mature_roll: u8) -> Option<ItemStack> {
    if !is_wart(state) || mature_roll >= 3 {
        return None;
    }
    let count = match state.get("age")? {
        "0" | "1" | "2" => 1,
        "3" => 2 + i32::from(mature_roll),
        _ => return None,
    };
    Some(ItemStack::new(item_by_name("nether_wart")?, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immature_ages_always_drop_one_wart() {
        let wart = item_by_name("nether_wart").unwrap();
        for age in 0..3 {
            let state = BlockState::parse(&format!("nether_wart[age={age}]")).unwrap();
            for roll in 0..3 {
                assert_eq!(drops(state, roll), Some(ItemStack::new(wart, 1)));
            }
        }
    }

    #[test]
    fn mature_wart_samples_map_to_two_through_four_once_each() {
        let state = BlockState::parse("nether_wart[age=3]").unwrap();
        let wart = item_by_name("nether_wart").unwrap();
        for roll in 0..3 {
            assert_eq!(
                drops(state, roll),
                Some(ItemStack::new(wart, 2 + i32::from(roll)))
            );
        }
    }

    #[test]
    fn invalid_states_and_rolls_are_rejected() {
        for name in [
            "nether_wart_block",
            "warped_wart_block",
            "beetroots[age=3]",
            "air",
        ] {
            assert_eq!(drops(BlockState::parse(name).unwrap(), 0), None);
        }
        assert_eq!(drops(BlockState(u16::MAX), 0), None);
        assert_eq!(drops(BlockState::parse("nether_wart[age=3]").unwrap(), 3), None);
    }
}
