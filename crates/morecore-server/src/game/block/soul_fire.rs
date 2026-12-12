//! One known soul-fire cell; no ordinary fire, spreading or portal behavior.

use morecore_data::BlockState;

pub fn supports(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "soul_sand" | "soul_soil")
}

pub fn ignition(support: BlockState, target: Option<BlockState>) -> Option<BlockState> {
    (supports(support) && target.is_some_and(|s| s.is_valid() && s.is_air()))
        .then(|| BlockState::default_of("soul_fire"))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_air_over_soul_bases_ignites_only_soul_fire() {
        let stone = BlockState::default_of("stone").unwrap();
        let fire = BlockState::default_of("soul_fire").unwrap();
        for base in ["soul_soil", "soul_sand"] {
            let base = BlockState::default_of(base).unwrap();
            assert_eq!(ignition(base, Some(BlockState::AIR)), Some(fire));
            for target in [None, Some(stone), Some(fire), BlockState::default_of("water")] {
                assert_eq!(ignition(base, target), None);
            }
        }
        assert_eq!(ignition(stone, Some(BlockState::AIR)), None);
        assert_eq!(ignition(BlockState(u16::MAX), Some(BlockState::AIR)), None);
    }
}
