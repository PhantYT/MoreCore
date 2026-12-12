//! One known soul-fire cell; no ordinary fire, spreading or portal behavior.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

/// The exact supported Creative-held ignition tools. Preserve the existing
/// single flint-and-steel rule and accept ordinary undamaged fire-charge stacks.
pub fn is_igniter(name: &str, count: i32, damage: u16) -> bool {
    match name {
        "flint_and_steel" => count == 1,
        "fire_charge" => damage == 0 && (1..=64).contains(&count),
        _ => false,
    }
}

/// The clicked face locates the fire; the block under that air cell
/// determines its kind, not necessarily the block the player touched.
pub fn cells(clicked: BlockPos, face: Direction) -> Option<(BlockPos, BlockPos)> {
    if face == Direction::Down {
        return None;
    }
    let fire = clicked.relative(face);
    (fire.chunk() == clicked.chunk()).then(|| (fire.relative(Direction::Down), fire))
}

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
    fn creative_ignition_accepts_exact_fire_charge_stacks_and_single_flint() {
        for count in [1, 2, 64] {
            assert!(is_igniter("fire_charge", count, 0));
        }
        for count in [-1, 0, 65] {
            assert!(!is_igniter("fire_charge", count, 0));
        }
        assert!(!is_igniter("fire_charge", 1, 1));
        assert!(is_igniter("flint_and_steel", 1, 23));
        assert!(!is_igniter("flint_and_steel", 2, 0));
        assert!(!is_igniter("blaze_powder", 1, 0));
    }

    #[test]
    fn side_ignition_uses_the_neighboring_floor_without_crossing_chunks() {
        let p = BlockPos::new(4, 10, 4);
        assert_eq!(cells(p, Direction::Up), Some((p, BlockPos::new(4, 11, 4))));
        assert_eq!(
            cells(p, Direction::East),
            Some((BlockPos::new(5, 9, 4), BlockPos::new(5, 10, 4)))
        );
        assert_eq!(cells(p, Direction::Down), None);
        assert_eq!(cells(BlockPos::new(15, 10, 4), Direction::East), None);
    }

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
