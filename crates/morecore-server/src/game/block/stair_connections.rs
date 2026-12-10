//! Stair corner shapes from loaded horizontal neighbors. No placement or neighbor writes.

use morecore_data::BlockState;
use morecore_types::Direction;

const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

fn stair_properties(state: BlockState) -> Option<(Direction, &'static str)> {
    if !state.is_valid() || !state.block().name.ends_with("_stairs") {
        return None;
    }
    let facing = state.get("facing")?;
    let facing = SIDES.into_iter().find(|dir| dir.name() == facing)?;
    let half = state.get("half")?;
    matches!(half, "top" | "bottom").then_some((facing, half))
}

fn neighbor(neighbors: &[Option<BlockState>; 4], at: Direction) -> Option<BlockState> {
    let index = SIDES.iter().position(|&dir| dir == at)?;
    neighbors[index].filter(|s| s.is_valid())
}

fn corner(
    neighbors: &[Option<BlockState>; 4],
    facing: Direction,
    half: &str,
    outer: bool,
) -> Option<Option<&'static str>> {
    let at = if outer { facing } else { facing.opposite() };
    let other = neighbor(neighbors, at)?;
    let Some((turn, other_half)) = stair_properties(other) else {
        return Some(None);
    };
    if turn.axis() == facing.axis() || other_half != half {
        return Some(None);
    }
    let blocker = neighbor(neighbors, if outer { turn.opposite() } else { turn })?;
    if stair_properties(blocker) == Some((facing, half)) {
        return Some(None);
    }
    let left = turn == facing.clockwise().opposite();
    Some(Some(match (outer, left) {
        (true, true) => "outer_left",
        (true, false) => "outer_right",
        (false, true) => "inner_left",
        (false, false) => "inner_right",
    }))
}

/// Compute a stair's shape using North, East, South and West neighbors. A relevant unknown
/// neighbor leaves the shape unchanged. For a known front, an eligible outer corner takes
/// precedence; otherwise, try the back for an inner corner before restoring straight.
pub(in crate::game) fn connected_stair(
    state: BlockState,
    neighbors: [Option<BlockState>; 4],
) -> Option<BlockState> {
    let (facing, half) = stair_properties(state)?;
    let shape = match corner(&neighbors, facing, half, true) {
        Some(Some(shape)) => shape,
        Some(None) => match corner(&neighbors, facing, half, false) {
            Some(Some(shape)) => shape,
            Some(None) => "straight",
            None => return Some(state),
        },
        None => return Some(state),
    };
    if state.get("shape") == Some(shape) {
        Some(state)
    } else {
        state.with("shape", shape)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    fn stair(facing: Direction, half: &str) -> BlockState {
        BlockState::from_properties(
            "oak_stairs",
            [("facing", facing.name()), ("half", half), ("waterlogged", "true")],
        )
        .unwrap()
    }

    fn set(neighbors: &mut [Option<BlockState>; 4], at: Direction, state: Option<BlockState>) {
        neighbors[SIDES.iter().position(|&dir| dir == at).unwrap()] = state;
    }

    #[test]
    fn all_directions_halves_and_corner_quadrants_preserve_other_properties() {
        for facing in SIDES {
            for half in ["top", "bottom"] {
                let base = stair(facing, half);
                for (turn, outer_shape, inner_shape) in [
                    (facing.clockwise(), "outer_right", "inner_right"),
                    (facing.clockwise().opposite(), "outer_left", "inner_left"),
                ] {
                    let mixed_stair = BlockState::from_properties(
                        "stone_stairs",
                        [("facing", turn.name()), ("half", half)],
                    )
                    .unwrap();
                    for (at, shape) in [(facing, outer_shape), (facing.opposite(), inner_shape)] {
                        let mut neighbors = [Some(BlockState::AIR); 4];
                        set(&mut neighbors, at, Some(mixed_stair));
                        assert_eq!(connected_stair(base, neighbors), base.with("shape", shape));
                    }
                }
            }
        }
    }

    #[test]
    fn matching_side_veto_removes_outer_or_inner_but_wrong_half_or_solid_does_not() {
        let base = stair(North, "top");
        let turn = stair(East, "top");
        for (at, side, expected) in [(North, West, "outer_right"), (South, East, "inner_right")] {
            let mut neighbors = [Some(BlockState::AIR); 4];
            set(&mut neighbors, at, Some(turn));
            set(&mut neighbors, side, Some(base));
            assert_eq!(connected_stair(base, neighbors), base.with("shape", "straight"));
            for not_a_blocker in [stair(North, "bottom"), stair(South, "top"), block("stone")] {
                set(&mut neighbors, side, Some(not_a_blocker));
                assert_eq!(connected_stair(base, neighbors), base.with("shape", expected));
            }
        }
    }

    #[test]
    fn front_precedence_and_straight_restoration_with_wrong_half_or_parallel_neighbors() {
        let base = stair(North, "bottom");
        let shaped = base.with("shape", "outer_left").unwrap();
        let rear = Some(stair(West, "bottom"));
        let front = Some(stair(East, "bottom"));
        let air = Some(BlockState::AIR);
        assert_eq!(
            connected_stair(shaped, [front, air, rear, air]),
            base.with("shape", "outer_right")
        );
        assert_eq!(
            connected_stair(
                shaped,
                [front, air, rear, Some(base.with("half", "top").unwrap())]
            ),
            base.with("shape", "outer_right")
        );
        // Veto the front via its side while allowing an inner corner on the other side.
        assert_eq!(
            connected_stair(shaped, [front, air, Some(stair(East, "bottom")), Some(base)]),
            base.with("shape", "inner_right")
        );
        assert_eq!(
            connected_stair(shaped, [Some(stair(East, "top")), air, Some(base), air]),
            base.with("shape", "straight")
        );
        assert_eq!(
            connected_stair(shaped, [Some(block("stone")); 4]),
            base.with("shape", "straight")
        );
    }

    #[test]
    fn only_unknown_neighbors_relevant_to_choice_defer_an_update() {
        let base = stair(North, "bottom");
        let shaped = base.with("shape", "inner_left").unwrap();
        let front = Some(stair(East, "bottom"));
        let rear = Some(stair(West, "bottom"));
        let air = Some(BlockState::AIR);
        assert_eq!(connected_stair(shaped, [None, air, rear, air]), Some(shaped));
        assert_eq!(connected_stair(shaped, [front, air, rear, None]), Some(shaped));
        assert_eq!(connected_stair(shaped, [air, air, None, air]), Some(shaped));
        assert_eq!(
            connected_stair(shaped, [air, air, rear, Some(BlockState(u16::MAX))]),
            Some(shaped)
        );
        assert_eq!(
            connected_stair(shaped, [front, None, None, air]),
            base.with("shape", "outer_right")
        );
        assert_eq!(connected_stair(shaped, [air, None, air, None]), Some(base));
        assert_eq!(connected_stair(block("stone"), [air; 4]), None);
        assert_eq!(connected_stair(BlockState(u16::MAX), [air; 4]), None);
    }
}
