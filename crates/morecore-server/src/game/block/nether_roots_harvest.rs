//! Bare-hand harvest of the two ordinary Nether root species, excluding sprouts.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

pub(in crate::game) fn is_roots(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "crimson_roots" | "warped_roots")
}

pub(in crate::game) fn drop(state: BlockState) -> Option<ItemStack> {
    if !is_roots(state) {
        return None;
    }
    Some(ItemStack::new(item_by_name(state.block().name)?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_root_species_drop_one_matching_item_and_never_admit_sprouts() {
        for name in ["crimson_roots", "warped_roots"] {
            let state = BlockState::default_of(name).unwrap();
            assert!(is_roots(state));
            assert_eq!(state.block().hardness, 0.0);
            assert_eq!(drop(state), Some(ItemStack::new(item_by_name(name).unwrap(), 1)));
        }
        for state in [
            "hanging_roots",
            "nether_sprouts",
            "potted_crimson_roots",
            "potted_warped_roots",
            "nether_wart",
            "warped_fungus",
            "air",
        ] {
            let state = BlockState::default_of(state).unwrap();
            assert!(!is_roots(state));
            assert_eq!(drop(state), None);
        }
        assert_eq!(drop(BlockState(u16::MAX)), None);
    }
}
