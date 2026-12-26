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

/// A live observer pulse can drive the exact rear of a repeater, never its sides.
pub(in crate::game) fn powered_observer_input(state: BlockState, rear: BlockState, owes_fall: bool) -> bool {
    owes_fall
        && input_direction(state).is_some_and(|input| super::observer_state::facing(rear) == Some(input))
        && rear.get("powered") == Some("true")
}

/// A live repeater drives a full block only in its output direction.
pub(in crate::game) fn powers_toward(state: BlockState, toward: Direction) -> bool {
    output_direction(state) == Some(toward) && state.get("powered") == Some("true")
}

/// A sideways repeater or comparator may lock the target only when its
/// output is aimed into the target. A known positive source wins over an
/// unavailable side; absence of locking is certain only with both sides known.
pub(in crate::game) fn side_lock(
    state: BlockState,
    mut neighbor: impl FnMut(Direction) -> Option<BlockState>,
    mut comparator_level: impl FnMut(Direction, BlockState) -> Option<u8>,
) -> Option<bool> {
    let side = input_direction(state)?.clockwise();
    let mut unknown = false;
    for side in [side, side.opposite()] {
        let Some(source) = neighbor(side).filter(|source| source.is_valid()) else {
            unknown = true;
            continue;
        };
        let toward = side.opposite();
        if powers_toward(source, toward) {
            return Some(true);
        }
        if super::comparator_state::output_direction(source) == Some(toward) {
            match comparator_level(side, source) {
                Some(1..=15) => return Some(true),
                Some(0) => (),
                _ => unknown = true,
            }
        }
    }
    (!unknown).then_some(false)
}

/// Change only the physical lock state, independent of the retained output
/// and selected delay; a locked repeater can remain powered indefinitely.
pub(in crate::game) fn set_locked(state: BlockState, locked: bool) -> Option<BlockState> {
    if !repeater(state) {
        return None;
    }
    state.with("locked", if locked { "true" } else { "false" })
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

/// A delay-only use must not invalidate an admitted exact edge. Both old and
/// rebound snapshots must still be a matching unlocked opposite power pair.
pub(in crate::game) fn rebind_delay(
    old: BlockState,
    scheduled: BlockState,
    new: BlockState,
) -> Option<BlockState> {
    if cycle_delay(old) != Some(new) {
        return None;
    }
    let previous_target = mature_transition(old, scheduled, false)?;
    let next = previous_target.with("delay", new.get("delay")?)?;
    mature_transition(new, next, false)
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

/// Decide whether an exact scheduled edge may fire when it becomes due.
/// A rising edge is retained despite a short rear pulse. If rear is already
/// low when it rises, the caller schedules the subsequent fall using the
/// ordinary selected delay. A falling edge must still see low rear input.
/// Native Java 1.21.11 delay 3: a rear pulse at ticks 0–1 produces output
/// high at tick 6 and low at tick 12.
pub(in crate::game) fn mature_transition(
    state: BlockState,
    scheduled: BlockState,
    rear: bool,
) -> Option<BlockState> {
    if !repeater(scheduled) {
        return None;
    }
    let power = match scheduled.get("powered")? {
        "true" => true,
        "false" => false,
        _ => return None,
    };
    let (replacement, _) = transition(state, power)?;
    (replacement == scheduled && (power || !rear)).then_some(replacement)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn exact_observer_pulse_feeds_only_the_repeater_rear() {
        let repeater = block("repeater[facing=south]");
        let high = block("observer[facing=south,powered=true]");
        assert!(powered_observer_input(repeater, high, true));
        assert!(!powered_observer_input(repeater, high, false));
        for face in ["north", "east", "west", "up", "down"] {
            assert!(!powered_observer_input(
                repeater,
                high.with("facing", face).unwrap(),
                true
            ));
        }
        assert!(!powered_observer_input(
            repeater,
            high.with("powered", "false").unwrap(),
            true
        ));
    }

    #[test]
    fn powered_repeater_drives_only_its_output_even_when_locked() {
        for facing in [
            Direction::North,
            Direction::South,
            Direction::East,
            Direction::West,
        ] {
            let on = BlockState::default_of("repeater")
                .unwrap()
                .with("facing", facing.name())
                .unwrap()
                .with("powered", "true")
                .unwrap();
            let locked = on.with("locked", "true").unwrap();
            let off = on.with("powered", "false").unwrap();
            for side in Direction::ALL {
                let emits = side == facing.opposite();
                assert_eq!(powers_toward(on, side), emits);
                assert_eq!(powers_toward(locked, side), emits);
                assert!(!powers_toward(off, side));
                assert!(!powers_toward(BlockState(u16::MAX), side));
            }
        }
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

    #[test]
    fn side_lock_requires_inward_powered_diodes_on_perpendicular_faces() {
        let state = block("repeater[facing=north]");
        for side in [East, West] {
            let inward = |name| block(&format!("{name}[facing={},powered=true]", side.name()));
            let wrong = block("repeater[facing=north,powered=true]");
            for source in [inward("repeater"), inward("comparator")] {
                let read = |dir| {
                    assert!(matches!(dir, East | West));
                    Some(if dir == side { source } else { BlockState::AIR })
                };
                assert_eq!(side_lock(state, read, |_, _| Some(1)), Some(true));
                if source.block().name == "comparator" {
                    assert_eq!(side_lock(state, read, |_, _| Some(0)), Some(false));
                    assert_eq!(side_lock(state, read, |_, _| None), None);
                    assert_eq!(side_lock(state, read, |_, _| Some(16)), None);
                }
            }
            for source in [
                wrong,
                inward("repeater").with("powered", "false").unwrap(),
                block("comparator[facing=north,powered=true]"),
                block("redstone_wire[power=15]"),
                block("redstone_block"),
            ] {
                assert_eq!(
                    side_lock(
                        state,
                        |dir| Some(if dir == side { source } else { BlockState::AIR }),
                        |_, _| panic!("unmatched comparator must not be sampled"),
                    ),
                    Some(false)
                );
            }
        }
    }

    #[test]
    fn lock_preserves_signal_and_delay_while_unavailable_side_does_not_invent_release() {
        let state = block("repeater[facing=west,powered=true,delay=4]");
        let locked = set_locked(state, true).unwrap();
        assert_eq!(locked, state.with("locked", "true").unwrap());
        assert_eq!(set_locked(locked, false), Some(state));
        assert_eq!(set_locked(BlockState::AIR, true), None);
        assert_eq!(side_lock(BlockState::AIR, |_| panic!(), |_, _| panic!()), None);
        assert_eq!(
            side_lock(
                locked,
                |dir| (dir == North).then_some(BlockState::AIR),
                |_, _| None
            ),
            None,
        );
        assert_eq!(
            side_lock(
                locked,
                |dir| (dir == North).then(|| block("repeater[facing=north,powered=true]")),
                |_, _| None,
            ),
            Some(true),
        );
        assert_eq!(transition(locked, false), None);
        assert_eq!(
            transition(set_locked(locked, false).unwrap(), false).unwrap().1,
            8
        );
    }

    #[test]
    fn short_rise_survives_low_rear_and_fall_still_checks_current_input() {
        for (delay, ticks) in [("1", 2), ("2", 4), ("3", 6), ("4", 8)] {
            let off = block("repeater[facing=south,powered=false,locked=false]")
                .with("delay", delay)
                .unwrap();
            let (on, rise_after) = transition(off, true).unwrap();
            assert_eq!(rise_after, ticks);
            assert_eq!(mature_transition(off, on, false), Some(on));
            assert_eq!(mature_transition(off, on, true), Some(on));
            let (fall, fall_after) = transition(on, false).unwrap();
            assert_eq!((fall, fall_after), (off, ticks));
            assert_eq!(mature_transition(on, fall, false), Some(off));
            assert_eq!(mature_transition(on, fall, true), None);
        }
    }

    #[test]
    fn due_edge_never_overwrites_lock_rotation_delay_or_unrelated_blocks() {
        let off = block("repeater[facing=south,powered=false,locked=false,delay=3]");
        let (on, _) = transition(off, true).unwrap();
        for changed in [
            set_locked(off, true).unwrap(),
            cycle_delay(off).unwrap(),
            off.with("facing", "north").unwrap(),
            on,
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert_eq!(mature_transition(changed, on, false), None);
        }
        assert_eq!(mature_transition(off, cycle_delay(on).unwrap(), false), None);
        assert_eq!(mature_transition(off, BlockState(u16::MAX), false), None);
    }
}
