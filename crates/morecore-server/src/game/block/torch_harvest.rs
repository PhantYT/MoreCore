//! Ordinary instant bare-hand harvesting for non-redstone torches.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

fn species(state: BlockState) -> Option<&'static str> {
    if !state.is_valid() {
        return None;
    }
    match state.block().name {
        "torch" | "wall_torch" => Some("torch"),
        "soul_torch" | "soul_wall_torch" => Some("soul_torch"),
        _ => None,
    }
}

pub(in crate::game) fn is_plain_torch(state: BlockState) -> bool {
    species(state).is_some()
}

/// Both mount variants yield their corresponding ordinary inventory item.
pub(in crate::game) fn drop(state: BlockState) -> Option<ItemStack> {
    Some(ItemStack::new(item_by_name(species(state)?)?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_plain_torch_states_yield_exactly_one_of_the_matching_item() {
        for (block, item) in [
            ("torch", "torch"),
            ("wall_torch[facing=east]", "torch"),
            ("soul_torch", "soul_torch"),
            ("soul_wall_torch[facing=south]", "soul_torch"),
        ] {
            let state = BlockState::parse(block).unwrap();
            assert!(is_plain_torch(state));
            assert_eq!(state.block().hardness, 0.0);
            assert_eq!(drop(state), Some(ItemStack::new(item_by_name(item).unwrap(), 1)));
        }
        for block in ["redstone_torch", "redstone_wall_torch", "lantern", "air"] {
            let state = BlockState::default_of(block).unwrap();
            assert!(!is_plain_torch(state));
            assert_eq!(drop(state), None);
        }
        assert_eq!(drop(BlockState(u16::MAX)), None);
    }
}
