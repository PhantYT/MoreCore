//! Pure state operations for ordinary redstone repeaters.
//! Trigger scheduling, input reads and propagation belong to the caller.

use morecore_data::BlockState;
use morecore_types::Direction;

fn repeater(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "repeater"
}

fn delay(state: BlockState) -> Option<u64> {
    match state.get("delay")? {
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        "4" => Some(4),
        _ => None,
    }
}

/// Direction from the repeater to its input. On vanilla Java 1.21.11, a
/// north-facing repeater powered by a block on its north side lights a lamp
/// on its south side; reversing the two neighbors does not power the repeater.
pub(in crate::game) fn input_direction(state: BlockState) -> Option<Direction> {
    if !repeater(state) {
        return None;
    }
    let facing = state.get("facing")?;
    [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ]
    .into_iter()
    .find(|direction| direction.name() == facing)
}

/// Direction from the repeater to its output.
pub(in crate::game) fn output_direction(state: BlockState) -> Option<Direction> {
    input_direction(state).map(Direction::opposite)
}

/// A use cycles the selected delay, independent of the current powered/locked state.
pub(in crate::game) fn cycle_delay(state: BlockState) -> Option<BlockState> {
    if !repeater(state) {
        return None;
    }
    let next = match state.get("delay")? {
        "1" => "2",
        "2" => "3",
        "3" => "4",
        "4" => "1",
        _ => return None,
    };
    state.with("delay", next)
}

/// Propose one powered-state transition and its delay in game ticks. Locked repeaters
/// and states already matching their input have no transition.
pub(in crate::game) fn transition(state: BlockState, input: bool) -> Option<(BlockState, u64)> {
    if !repeater(state) || state.get("locked") != Some("false") {
        return None;
    }
    let old = match state.get("powered")? {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    if old == input {
        return None;
    }
    let next = state.with("powered", if input { "true" } else { "false" })?;
    Some((next, 2 * delay(state)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn block_facing_points_to_input_and_output_is_opposite() {
        for (facing, output) in [(North, South), (South, North), (East, West), (West, East)] {
            let state = block("repeater").with("facing", facing.name()).unwrap();
            assert_eq!(input_direction(state), Some(facing));
            assert_eq!(output_direction(state), Some(output));
        }
    }

    #[test]
    fn delay_cycles_while_preserving_every_other_property_even_when_locked() {
        for locked in ["false", "true"] {
            let state = BlockState::from_properties(
                "repeater",
                [
                    ("facing", "east"),
                    ("locked", locked),
                    ("powered", "true"),
                    ("delay", "1"),
                ],
            )
            .unwrap();
            let mut current = state;
            for step in ["2", "3", "4", "1"] {
                current = cycle_delay(current).unwrap();
                assert_eq!(current, state.with("delay", step).unwrap());
            }
            assert_eq!(current, state);
        }
    }

    #[test]
    fn toggles_power_after_two_game_ticks_per_step_and_skips_noop_or_locked() {
        for (delay, ticks) in [("1", 2), ("2", 4), ("3", 6), ("4", 8)] {
            let off = block("repeater[facing=west,powered=false,locked=false]")
                .with("delay", delay)
                .unwrap();
            let on = off.with("powered", "true").unwrap();
            assert_eq!(transition(off, true), Some((on, ticks)));
            assert_eq!(transition(on, false), Some((off, ticks)));
            assert_eq!(transition(off, false), None);
            assert_eq!(transition(on, true), None);
            assert_eq!(transition(off.with("locked", "true").unwrap(), true), None);
            assert_eq!(transition(on.with("locked", "true").unwrap(), false), None);
        }
        for state in [block("redstone_wire"), block("comparator"), BlockState(u16::MAX)] {
            assert_eq!(input_direction(state), None);
            assert_eq!(output_direction(state), None);
            assert_eq!(cycle_delay(state), None);
            assert_eq!(transition(state, true), None);
        }
    }
}
