//! Bare-hand harvest of small Overworld mushrooms and Nether fungi.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

const FUNGI: &[&str] = &[
    "brown_mushroom",
    "red_mushroom",
    "crimson_fungus",
    "warped_fungus",
];

pub(in crate::game) fn is_fungus(state: BlockState) -> bool {
    state.is_valid() && FUNGI.contains(&state.block().name)
}

pub(in crate::game) fn drop(state: BlockState) -> Option<ItemStack> {
    if !is_fungus(state) {
        return None;
    }
    Some(ItemStack::new(item_by_name(state.block().name)?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_fungi_each_drop_exactly_one_of_themselves() {
        for &name in FUNGI {
            let state = BlockState::default_of(name).unwrap();
            assert!(is_fungus(state));
            assert_eq!(state.block().hardness, 0.0);
            assert_eq!(drop(state), Some(ItemStack::new(item_by_name(name).unwrap(), 1)));
        }
        for state in [
            "brown_mushroom_block",
            "red_mushroom_block",
            "mushroom_stem",
            "potted_red_mushroom",
            "nether_sprouts",
            "warped_roots",
            "dandelion",
            "air",
        ] {
            let state = BlockState::default_of(state).unwrap();
            assert!(!is_fungus(state));
            assert_eq!(drop(state), None);
        }
        assert_eq!(drop(BlockState(u16::MAX)), None);
    }
}
