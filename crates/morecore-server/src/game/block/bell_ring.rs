//! Supported floor and ceiling bells accept distinct low horizontal strikes.

use morecore_data::BlockState;
use morecore_types::Direction;

pub fn strike(state: BlockState, floor: Option<BlockState>, face: Direction, height: f32) -> bool {
    if !face.is_horizontal()
        || !(0.0..=0.8124).contains(&height)
        || !floor.is_some_and(|floor| super::place::vertical_bell_uses_support(state, floor, Direction::Up))
    {
        return false;
    }
    Direction::ALL.into_iter().any(|facing| {
        facing.is_horizontal() && state.get("facing") == Some(facing.name()) && facing.axis() == face.axis()
    })
}

pub fn strike_ceiling(state: BlockState, ceiling: Option<BlockState>, face: Direction, height: f32) -> bool {
    face.is_horizontal()
        && (0.0..=0.8124).contains(&height)
        && ceiling.is_some_and(|support| {
            support.is_valid()
                && support.block().name == "stone"
                && super::place::vertical_bell_uses_support(state, support, Direction::Down)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_ceiling_bell_rings_low_from_either_horizontal_axis() {
        let bell = BlockState::parse("bell[attachment=ceiling,facing=north,powered=false]").unwrap();
        let ceiling = BlockState::default_of("stone");
        for face in [
            Direction::North,
            Direction::South,
            Direction::East,
            Direction::West,
        ] {
            assert!(strike_ceiling(bell, ceiling, face, 0.5));
            assert!(!strike_ceiling(bell, ceiling, face, 0.9));
            assert!(!strike_ceiling(bell, None, face, 0.5));
        }
        assert!(!strike_ceiling(bell, ceiling, Direction::Up, 0.5));
        assert!(!strike_ceiling(bell, ceiling, Direction::Down, 0.5));
        assert!(!strike_ceiling(
            bell.with("attachment", "floor").unwrap(),
            ceiling,
            Direction::North,
            0.5
        ));
    }

    #[test]
    fn supported_floor_bell_rings_only_low_on_swing_axis() {
        let bell = BlockState::parse("bell[attachment=floor,facing=north,powered=false]").unwrap();
        let floor = BlockState::default_of("stone");
        for face in [Direction::North, Direction::South] {
            assert!(strike(bell, floor, face, 0.5));
            assert!(!strike(bell, floor, face, 0.9));
            assert!(!strike(bell, None, face, 0.5));
            assert!(!strike(bell, Some(BlockState::AIR), face, 0.5));
        }
        for face in [Direction::East, Direction::West, Direction::Up, Direction::Down] {
            assert!(!strike(bell, floor, face, 0.5));
        }
        assert!(!strike(
            bell.with("attachment", "ceiling").unwrap(),
            floor,
            Direction::North,
            0.5
        ));
        assert!(!strike(bell, floor, Direction::North, f32::NAN));
    }
}
