//! Bare-hand harvest of an exposed sugar cane segment. Lower segments
//! supporting a stack require neighbor physics outside this slice.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

pub(in crate::game) fn is_cane(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "sugar_cane"
}

pub(in crate::game) fn is_exposed_tip(above: Option<BlockState>) -> bool {
    above.is_some_and(|state| state.is_valid() && state.is_air())
}

/// Ordinary Java block loot is exactly one cane, irrespective of age.
pub(in crate::game) fn drop(state: BlockState) -> Option<ItemStack> {
    is_cane(state).then_some(())?;
    Some(ItemStack::new(item_by_name("sugar_cane")?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_single_drop_for_every_cane_age_only() {
        let expected = ItemStack::new(item_by_name("sugar_cane").unwrap(), 1);
        for age in 0..=15 {
            let state = BlockState::parse(&format!("sugar_cane[age={age}]")).unwrap();
            assert!(is_cane(state));
            assert_eq!(drop(state), Some(expected));
            assert!(!is_exposed_tip(Some(state)));
        }
        let cactus = BlockState::default_of("cactus").unwrap();
        assert_eq!(drop(cactus), None);
        assert_eq!(drop(BlockState(u16::MAX)), None);
        assert!(!is_exposed_tip(None));
        assert!(!is_exposed_tip(Some(BlockState(u16::MAX))));
        assert!(!is_exposed_tip(Some(cactus)));
        assert!(is_exposed_tip(Some(BlockState::AIR)));
    }
}
