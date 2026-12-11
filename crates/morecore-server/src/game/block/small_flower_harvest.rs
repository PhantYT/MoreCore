//! Bare-hand harvest of common single-block flowers shared by all supported versions.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

const FLOWERS: &[&str] = &[
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "wither_rose",
];

pub(in crate::game) fn is_flower(state: BlockState) -> bool {
    state.is_valid() && FLOWERS.contains(&state.block().name)
}

pub(in crate::game) fn drop(state: BlockState) -> Option<ItemStack> {
    if !is_flower(state) {
        return None;
    }
    Some(ItemStack::new(item_by_name(state.block().name)?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_small_flowers_each_drop_exactly_one_of_themselves() {
        for &name in FLOWERS {
            let state = BlockState::default_of(name).unwrap();
            assert!(is_flower(state));
            assert_eq!(state.block().hardness, 0.0);
            assert_eq!(drop(state), Some(ItemStack::new(item_by_name(name).unwrap(), 1)));
        }
        for state in [
            "sunflower",
            "potted_poppy",
            "brown_mushroom",
            "torchflower",
            "air",
        ] {
            let state = BlockState::default_of(state).unwrap();
            assert!(!is_flower(state));
            assert_eq!(drop(state), None);
        }
        assert_eq!(drop(BlockState(u16::MAX)), None);
    }
}
