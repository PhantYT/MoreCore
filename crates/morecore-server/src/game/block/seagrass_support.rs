//! Exact free-water placement and direct floor loss for plain seagrass.

use morecore_data::BlockState;

use super::concrete_contact::free_source;

fn known_floor(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "dirt" | "grass_block" | "stone")
}

pub fn can_place(target: Option<BlockState>, floor: Option<BlockState>) -> bool {
    target.is_some_and(|s| s.is_valid() && free_source(s)) && floor.is_some_and(known_floor)
}

pub fn after_floor_break(
    plant: Option<BlockState>,
    original_floor: Option<BlockState>,
    new_floor: BlockState,
) -> Option<BlockState> {
    if !new_floor.is_valid()
        || !new_floor.is_air()
        || !original_floor.is_some_and(known_floor)
        || !plant.is_some_and(|p| p.is_valid() && p.block().name == "seagrass")
    {
        return None;
    }
    BlockState::default_of("water").filter(|&state| free_source(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_seagrass_requires_known_water_and_simple_floor() {
        let block = |name| BlockState::parse(name).unwrap();
        let water = block("water[level=0]");
        let flowing = block("water[level=3]");
        let wet = block("oak_slab[type=bottom,waterlogged=true]");
        let dirt = block("dirt");
        let stone = block("stone");
        let grass = block("seagrass");
        assert!(can_place(Some(water), Some(dirt)));
        assert!(can_place(Some(water), Some(stone)));
        assert!(!can_place(Some(flowing), Some(dirt)));
        assert!(!can_place(Some(wet), Some(dirt)));
        assert!(!can_place(Some(water), Some(block("magma_block"))));
        assert!(!can_place(Some(water), None));
        assert!(!can_place(Some(BlockState(u16::MAX)), Some(dirt)));
        assert_eq!(
            after_floor_break(Some(grass), Some(dirt), BlockState::AIR),
            Some(water)
        );
        assert_eq!(after_floor_break(Some(grass), Some(dirt), stone), None);
        assert_eq!(after_floor_break(Some(grass), None, BlockState::AIR), None);
        assert_eq!(
            after_floor_break(
                Some(block("tall_seagrass[half=lower]")),
                Some(dirt),
                BlockState::AIR
            ),
            None
        );
    }
}
