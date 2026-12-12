//! Exact direction and timing for the narrow ordinary observer slice.
//! The caller owns tracking, bounded scheduling, and block transactions.
use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

const START_DELAY: u64 = 2;
const PULSE_WIDTH: u64 = 2;

pub(in crate::game) fn facing(state: BlockState) -> Option<Direction> {
    if !state.is_valid() || state.block().name != "observer" {
        return None;
    }
    let facing = state.get("facing")?;
    Direction::ALL.into_iter().find(|dir| dir.name() == facing)
}

/// Direction of signal travel, not the direction argument used by vanilla’s
/// receiving-cell power query.
pub(in crate::game) fn output(state: BlockState) -> Option<Direction> {
    let toward = facing(state)?;
    (state.get("powered") == Some("true")).then(|| toward.opposite())
}

/// The receiver and every input position must share the source's retained chunk.
pub(in crate::game) fn interior_receiver(pos: BlockPos) -> bool {
    (1..=14).contains(&pos.x.rem_euclid(16)) && (1..=14).contains(&pos.z.rem_euclid(16))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Rise { fall_due: u64 },
    Fall,
}

/// Keep one admission slot for both edges. A caller replaces the rise with
/// its fall only *after* a successful terrain write; a failed write cannot
/// orphan a powered observer. Observer edits invalidate this slot, even if an
/// intervening removal/replacement eventually restores the same block state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) struct Pulse {
    pub due: u64,
    expected: BlockState,
    phase: Phase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) enum Plan {
    Wait,
    Cancel,
    Commit { state: BlockState, then: Option<Pulse> },
}

impl Pulse {
    pub(in crate::game) fn on_front_change(
        observer: BlockPos,
        state: BlockState,
        changed: BlockPos,
        old: BlockState,
        new: BlockState,
        now: u64,
    ) -> Option<Self> {
        if old == new
            || !old.is_valid()
            || !new.is_valid()
            || observer.relative(facing(state)?) != changed
            || state.get("powered") != Some("false")
        {
            return None;
        }
        let due = now.checked_add(START_DELAY)?;
        let fall_due = due.checked_add(PULSE_WIDTH)?;
        Some(Self {
            due,
            expected: state,
            phase: Phase::Rise { fall_due },
        })
    }

    pub(in crate::game) fn owes_fall(self, state: BlockState) -> bool {
        self.expected == state && self.phase == Phase::Fall
    }

    pub(in crate::game) fn plan(self, now: u64, loaded: Option<BlockState>) -> Plan {
        let Some(loaded) = loaded.filter(|_| now >= self.due) else {
            return Plan::Wait;
        };
        if loaded != self.expected {
            return Plan::Cancel;
        }
        match self.phase {
            Phase::Rise { fall_due } => {
                let Some(state) = loaded.with("powered", "true") else {
                    return Plan::Cancel;
                };
                // A late rise still holds for the full width; reserve a valid
                // off deadline before granting power, including overflow.
                let Some(actual_end) = now.checked_add(PULSE_WIDTH) else {
                    return Plan::Cancel;
                };
                Plan::Commit {
                    state,
                    then: Some(Self {
                        due: fall_due.max(actual_end),
                        expected: state,
                        phase: Phase::Fall,
                    }),
                }
            }
            Phase::Fall => loaded
                .with("powered", "false")
                .map_or(Plan::Cancel, |state| Plan::Commit { state, then: None }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn only_interior_targets_share_the_source_pin_at_chunk_boundaries() {
        for x in -18..=17 {
            for z in -18..=17 {
                let pos = BlockPos::new(x, 64, z);
                assert_eq!(
                    interior_receiver(pos),
                    Direction::ALL
                        .into_iter()
                        .all(|side| pos.relative(side).chunk() == pos.chunk()),
                );
            }
        }
    }

    #[test]
    fn only_a_real_front_change_arms_unpowered_observer_and_back_emits() {
        let p = BlockPos::new(0, 40, 0);
        let stone = state("stone");
        for dir in Direction::ALL {
            let off = state(&format!("observer[facing={},powered=false]", dir.name()));
            for changed in Direction::ALL {
                let pulse = Pulse::on_front_change(p, off, p.relative(changed), stone, BlockState::AIR, 10);
                assert_eq!(pulse.is_some(), dir == changed);
                assert!(Pulse::on_front_change(p, off, p.relative(changed), stone, stone, 10).is_none());
            }
            let on = off.with("powered", "true").unwrap();
            assert_eq!(output(off), None);
            assert_eq!(output(on), Some(dir.opposite()));
            assert!(Pulse::on_front_change(p, on, p.relative(dir), stone, BlockState::AIR, 10).is_none());
        }
    }

    #[test]
    fn timed_pulse_revalidates_both_edges_and_never_arms_without_time_for_off() {
        let p = BlockPos::new(0, 40, 0);
        let off = state("observer[facing=west,powered=false]");
        let on = state("observer[facing=west,powered=true]");
        let arming = |now| {
            Pulse::on_front_change(
                p,
                off,
                p.relative(Direction::West),
                BlockState::AIR,
                state("stone"),
                now,
            )
        };
        let rise = arming(10).unwrap();
        assert_eq!(rise.plan(11, Some(off)), Plan::Wait);
        assert_eq!(rise.plan(12, None), Plan::Wait);
        assert_eq!(rise.plan(12, Some(BlockState::AIR)), Plan::Cancel);
        assert!(arming(u64::MAX - 3).is_none());
        assert_eq!(rise.plan(u64::MAX, Some(off)), Plan::Cancel);
        let Plan::Commit {
            state: powered,
            then: Some(fall),
        } = rise.plan(12, Some(off))
        else {
            panic!("missing committing rise");
        };
        assert_eq!(powered, on);
        assert_eq!(fall.plan(13, Some(on)), Plan::Wait);
        assert_eq!(
            fall.plan(14, Some(on)),
            Plan::Commit {
                state: off,
                then: None
            }
        );
        let Plan::Commit { then: Some(late), .. } = rise.plan(15, Some(off)) else {
            panic!("missing late rise");
        };
        assert_eq!(late.due, 17);
        assert_eq!(late.plan(17, Some(off)), Plan::Cancel);
    }
}
