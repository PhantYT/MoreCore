//! Bounded, detached comparator delay and analog state. No world writes or IO.
//! The caller owns invalidation on replacement/unload (including same-state
//! replacement), and samples current inputs only after validating a due job.

use std::collections::BTreeSet;

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};
use rustc_hash::FxHashMap;

use super::block::{comparator_state as comparator, repeater_state as repeater};

const CAPACITY: usize = 512;
const MAX_BATCH: usize = 64;
const DELAY: u64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ComparatorTick {
    pub pos: BlockPos,
    pub due: u64,
    facing: Direction,
}

impl ComparatorTick {
    /// Detects removal or rotation; deliberate mode/powered changes are resampled.
    pub fn matches(self, current: BlockState) -> bool {
        comparator::input_direction(current) == Some(self.facing)
    }

    fn key(self) -> (u64, i32, i32, i32) {
        (self.due, self.pos.x, self.pos.y, self.pos.z)
    }
}

#[derive(Default)]
pub(super) struct ComparatorTicks {
    at_pos: FxHashMap<BlockPos, ComparatorTick>,
    ordered: BTreeSet<(u64, i32, i32, i32)>,
}

impl ComparatorTicks {
    pub fn split_off(&mut self, mut moving: impl FnMut(BlockPos) -> bool) -> Self {
        let mut other = Self::default();
        for job in self.jobs() {
            if moving(job.pos) {
                self.cancel(job.pos);
                other.insert(job);
            }
        }
        other
    }

    pub fn absorb(&mut self, other: Self) {
        let mut jobs = self.jobs();
        jobs.extend(other.jobs());
        jobs.sort_unstable_by_key(|job| job.key());
        *self = Self::default();
        for job in jobs {
            if self.at_pos.len() == CAPACITY {
                break;
            }
            if !self.at_pos.contains_key(&job.pos) {
                self.insert(job);
            }
        }
    }

    fn jobs(&self) -> Vec<ComparatorTick> {
        self.at_pos.values().copied().collect()
    }

    pub fn discard_where(&mut self, mut discard: impl FnMut(BlockPos) -> bool) {
        for job in self.jobs() {
            if discard(job.pos) {
                self.cancel(job.pos);
            }
        }
    }

    fn insert(&mut self, job: ComparatorTick) {
        if let Some(old) = self.at_pos.insert(job.pos, job) {
            self.ordered.remove(&old.key());
        }
        self.ordered.insert(job.key());
    }

    /// Coalesces repeat notices without postponing the first due tick. A new
    /// direction replaces an obsolete ticket, fresh two-tick delay included.
    /// Invalid state, clock overflow or full capacity leaves the queue unchanged.
    pub fn schedule(&mut self, now: u64, pos: BlockPos, state: BlockState) -> bool {
        let Some(facing) = comparator::input_direction(state) else {
            return false;
        };
        if let Some(old) = self.at_pos.get(&pos) {
            if old.facing == facing {
                return true;
            }
        } else if self.at_pos.len() >= CAPACITY {
            return false;
        }
        let Some(due) = now.checked_add(DELAY) else {
            return false;
        };
        let job = ComparatorTick { pos, due, facing };
        self.insert(job);
        true
    }

    pub fn cancel(&mut self, pos: BlockPos) {
        if let Some(job) = self.at_pos.remove(&pos) {
            self.ordered.remove(&job.key());
        }
    }

    /// Pops at most the requested budget (and never more than MAX_BATCH).
    /// Old due work is sampled once, not replayed for every elapsed tick.
    pub fn take_due(&mut self, now: u64, limit: usize) -> Vec<ComparatorTick> {
        let mut jobs = Vec::new();
        for _ in 0..limit.min(MAX_BATCH) {
            let Some(&(due, x, y, z)) = self.ordered.first() else {
                break;
            };
            if due > now {
                break;
            }
            let pos = BlockPos::new(x, y, z);
            if let Some(job) = self.at_pos.get(&pos).copied() {
                jobs.push(job);
            }
            self.cancel(pos);
        }
        jobs
    }
}

#[derive(Default)]
pub(super) struct ComparatorOutputs {
    cells: FxHashMap<BlockPos, (Direction, u8)>,
}

impl ComparatorOutputs {
    pub fn split_off(&mut self, mut moving: impl FnMut(BlockPos) -> bool) -> Self {
        let mut other = Self::default();
        self.cells.retain(|&pos, value| {
            if moving(pos) {
                other.cells.insert(pos, *value);
                false
            } else {
                true
            }
        });
        other
    }

    pub fn absorb(&mut self, other: Self) {
        // Retaining incumbent cells avoids a gratuitous reset. Entries that
        // cannot be adopted are unknown and never emit synthetic 15 power.
        for pos in other.positions() {
            if self.cells.len() == CAPACITY {
                break;
            }
            self.cells.entry(pos).or_insert(other.cells[&pos]);
        }
    }

    pub fn positions(&self) -> Vec<BlockPos> {
        let mut positions: Vec<_> = self.cells.keys().copied().collect();
        positions.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        positions
    }

    pub fn discard_where(&mut self, mut discard: impl FnMut(BlockPos) -> bool) {
        self.cells.retain(|&pos, _| !discard(pos));
    }

    /// A known zero differs from missing data or a different orientation.
    pub fn get(&self, pos: BlockPos, state: BlockState) -> Option<u8> {
        let facing = comparator::input_direction(state)?;
        let &(stored, level) = self.cells.get(&pos)?;
        (stored == facing).then_some(level)
    }

    /// Call before exposing a matching powered-bit update, so capacity refusal
    /// cannot produce an accepted partial update.
    pub fn set(&mut self, pos: BlockPos, state: BlockState, level: u8) -> bool {
        let Some(facing) = comparator::input_direction(state) else {
            return false;
        };
        if level > 15 || (self.cells.len() >= CAPACITY && !self.cells.contains_key(&pos)) {
            return false;
        }
        self.cells.insert(pos, (facing, level));
        true
    }

    pub fn remove(&mut self, pos: BlockPos) {
        self.cells.remove(&pos);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ComparatorInputs {
    pub rear: u8,
    pub left: u8,
    pub right: u8,
}

/// Three adjacent horizontal neighbors. An unavailable relevant neighbor is
/// not equivalent to air. Direct cake, cauldron, honey, composter and attested chest values are rear
/// inputs only, and only an inward-facing comparator consults its exact
/// analog output. This subset excludes conductor chains and distant override
/// sources. Direct redstone blocks, aligned repeaters and level dust are read
/// on rear and side; directly adjacent switches only on the rear. Strong
/// power through their mounts is not modeled.
pub(super) fn sample_inputs(
    state: BlockState,
    mut neighbor: impl FnMut(Direction) -> Option<BlockState>,
    mut analog: impl FnMut(Direction, BlockState) -> Option<u8>,
    mut container_signal: impl FnMut(Direction, BlockState) -> Option<u8>,
) -> Option<ComparatorInputs> {
    let rear = comparator::input_direction(state)?;
    let left = rear.clockwise().opposite();
    let right = rear.clockwise();
    let mut read = |direction: Direction| {
        let source = neighbor(direction).filter(|s| s.is_valid())?;
        let toward = direction.opposite();
        let value = match source.block().name {
            "chest" | "composter" if direction == rear => container_signal(direction, source)?,
            "redstone_block" => 15,
            "redstone_wire" => source.get("power")?.parse().ok()?,
            "observer" if direction == rear => {
                if super::block::observer_state::output(source) == Some(toward) {
                    15
                } else {
                    0
                }
            }
            "lever" if direction == rear => match source.get("powered")? {
                "true" => 15,
                "false" => 0,
                _ => return None,
            },
            _ if direction == rear
                && super::block::toggle_use::press_button(source)
                    == Some(super::block::toggle_use::ButtonPress::AlreadyPowered) =>
            {
                15
            }
            "redstone_torch" | "redstone_wall_torch" if direction == rear => {
                if super::block::torch_state::emits_towards(source, toward) {
                    15
                } else {
                    0
                }
            }
            "repeater" if repeater::output_direction(source) == Some(toward) => {
                match source.get("powered")? {
                    "true" => 15,
                    "false" => 0,
                    _ => return None,
                }
            }
            "comparator" if comparator::output_direction(source) == Some(toward) => {
                analog(direction, source)?
            }
            _ if direction == rear => comparator::cake_signal(source)
                .or_else(|| comparator::cauldron_signal(source))
                .or_else(|| comparator::respawn_anchor_signal(source))
                .or_else(|| comparator::end_portal_frame_signal(source))
                .or_else(|| comparator::copper_bulb_signal(source))
                .or_else(|| comparator::honey_signal(source))
                .unwrap_or(0),
            _ => 0,
        };
        (value <= 15).then_some(value)
    };
    Some(ComparatorInputs {
        rear: read(rear)?,
        left: read(left)?,
        right: read(right)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn exact_observer_output_reaches_only_comparator_rear_in_its_direction() {
        for rear in [North, South, East, West] {
            let cmp = block("comparator").with("facing", rear.name()).unwrap();
            let aimed = block("observer[powered=true]")
                .with("facing", rear.name())
                .unwrap();
            let dark = aimed.with("powered", "false").unwrap();
            let opposite = aimed.with("facing", rear.opposite().name()).unwrap();
            for (at, source, expected) in [
                (rear, aimed, 15),
                (rear, opposite, 0),
                (rear, dark, 0),
                (
                    rear.clockwise(),
                    aimed.with("facing", rear.clockwise().name()).unwrap(),
                    0,
                ),
            ] {
                assert_eq!(
                    sample_inputs(
                        cmp,
                        |side| Some(if side == at { source } else { BlockState::AIR }),
                        |_, _| panic!("observer is not a retained comparator output"),
                        |_, _| panic!("observer is not a container")
                    ),
                    Some(ComparatorInputs {
                        rear: expected,
                        left: 0,
                        right: 0
                    })
                );
            }
        }
    }

    #[test]
    fn comparator_direct_switch_signal_is_rear_only_and_releases() {
        for rear in [North, South, East, West] {
            let cmp = block("comparator").with("facing", rear.name()).unwrap();
            let flank = rear.clockwise();
            for name in ["lever", "stone_button", "oak_button"] {
                let off = block(name).with("powered", "false").unwrap();
                let on = off.with("powered", "true").unwrap();
                for (switch, expected) in [(on, 15), (off, 0)] {
                    let sampled = sample_inputs(
                        cmp,
                        |side| {
                            Some(if side == rear {
                                switch
                            } else if side == flank {
                                on
                            } else {
                                BlockState::AIR
                            })
                        },
                        |_, _| panic!("switch did not supply a linked analog value"),
                        |_, _| panic!("switch did not supply a container value"),
                    );
                    assert_eq!(
                        sampled,
                        Some(ComparatorInputs {
                            rear: expected,
                            left: 0,
                            right: 0
                        })
                    );
                }
            }
        }
    }

    #[test]
    fn exact_end_frame_eye_signal_is_rear_only_and_independent_of_facing() {
        let cmp = block("comparator[facing=north]");
        for frame_facing in ["north", "south", "east", "west"] {
            for eye in [false, true] {
                let frame = block(&format!("end_portal_frame[facing={frame_facing},eye={eye}]"));
                let inputs = sample_inputs(
                    cmp,
                    |dir| {
                        Some(if matches!(dir, North | East) {
                            frame
                        } else {
                            BlockState::AIR
                        })
                    },
                    |_, _| None,
                    |_, _| None,
                )
                .unwrap();
                assert_eq!(inputs.rear, if eye { 15 } else { 0 });
                assert_eq!(inputs.left, 0);
                assert_eq!(inputs.right, 0);
            }
        }
        assert_eq!(comparator::end_portal_frame_signal(block("end_portal")), None);
        assert_eq!(comparator::end_portal_frame_signal(BlockState(u16::MAX)), None);
    }

    #[test]
    fn exact_hive_signal_is_rear_only_and_unknown_rear_stays_unknown() {
        let comparator = block("comparator[facing=north]");
        let hive = block("beehive[facing=south,honey_level=3]");
        let nest = block("bee_nest[facing=west,honey_level=5]");
        let never = |_: Direction, _: BlockState| -> Option<u8> {
            panic!("honey is not container/linked comparator data")
        };
        assert_eq!(
            sample_inputs(
                comparator,
                |side| Some(if side == North { hive } else { nest }),
                never,
                never
            ),
            Some(ComparatorInputs {
                rear: 3,
                left: 0,
                right: 0
            })
        );
        assert_eq!(
            sample_inputs(
                comparator,
                |side| if side == North { None } else { Some(nest) },
                never,
                never
            ),
            None
        );
    }

    #[test]
    fn coalesces_without_postponing_and_checks_facing_on_due() {
        let n = block("comparator[facing=north]");
        let e = block("comparator[facing=east]");
        let p = BlockPos::new(1, 0, 0);
        let mut queue = ComparatorTicks::default();
        assert!(queue.schedule(10, p, n));
        assert!(queue.schedule(11, p, n));
        assert!(queue.take_due(11, 64).is_empty());
        let jobs = queue.take_due(12, 64);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].due, 12);
        assert!(jobs[0].matches(block("comparator[facing=north,mode=subtract]")));
        assert!(!jobs[0].matches(e));
        assert!(!jobs[0].matches(BlockState::AIR));
        assert!(queue.schedule(20, p, n));
        assert!(!queue.schedule(u64::MAX, p, e));
        assert!(queue.schedule(21, p, e));
        assert!(queue.take_due(22, 64).is_empty());
        assert!(queue.take_due(23, 64)[0].matches(e));
        assert!(queue.schedule(30, p, e));
        queue.cancel(p);
        assert!(queue.take_due(100, 64).is_empty());
    }

    #[test]
    fn cap_and_budget_are_hard_and_positions_are_not_packed_aliases() {
        let state = block("comparator[facing=north]");
        let mut queue = ComparatorTicks::default();
        for y in 0..CAPACITY as i32 {
            assert!(queue.schedule(1, BlockPos::new(0, y, 0), state));
        }
        assert!(!queue.schedule(1, BlockPos::new(0, 4096, 0), state));
        assert_eq!(queue.at_pos.len(), CAPACITY);
        assert!(queue.take_due(3, 0).is_empty());
        let jobs = queue.take_due(300, usize::MAX);
        assert_eq!(jobs.len(), MAX_BATCH);
        assert_eq!(jobs[0].pos, BlockPos::new(0, 0, 0));
        assert_eq!(queue.at_pos.len(), CAPACITY - MAX_BATCH);
        assert!(queue.schedule(1, BlockPos::new(0, 4096, 0), state));
    }

    #[test]
    fn analog_preserves_exact_zero_and_rotation_rejects_stale_values() {
        let n = block("comparator[facing=north]");
        let w = block("comparator[facing=west]");
        let mut out = ComparatorOutputs::default();
        let p = BlockPos::default();
        assert!(out.set(p, n, 7));
        assert_eq!(out.get(p, n), Some(7));
        assert_eq!(out.get(p, w), None);
        assert!(!out.set(p, n, 16));
        assert_eq!(out.get(p, n), Some(7));
        assert!(out.set(p, n, 0));
        assert_eq!(out.get(p, n), Some(0));
        out.remove(p);
        assert_eq!(out.get(p, n), None);
        for y in 0..CAPACITY as i32 {
            assert!(out.set(BlockPos::new(0, y, 0), n, 15));
        }
        let other = BlockPos::new(0, CAPACITY as i32, 0);
        assert!(!out.set(other, n, 4));
        assert_eq!(out.get(other, n), None);
        assert!(out.set(p, n, 4));
        assert_eq!(out.get(p, n), Some(4));
    }

    #[test]
    fn only_a_direct_rear_cake_contributes_analog_strength() {
        let comparator = block("comparator[facing=north]");
        let cake = || block("cake[bites=2]");
        let read = |side| {
            Some(if side == North || side == East {
                cake()
            } else {
                BlockState::AIR
            })
        };
        assert_eq!(
            sample_inputs(comparator, read, |_, _| None, |_, _| None),
            Some(ComparatorInputs {
                rear: 10,
                left: 0,
                right: 0
            })
        );
        let missing = |side| if side == North { None } else { Some(cake()) };
        assert_eq!(sample_inputs(comparator, missing, |_, _| None, |_, _| None), None);
    }

    #[test]
    fn only_a_rear_torch_emitting_towards_the_comparator_is_counted() {
        let comparator = block("comparator[facing=north]");
        for (rear, expected) in [
            ("redstone_torch[lit=true]", 15),
            ("redstone_torch[lit=false]", 0),
            ("redstone_wall_torch[facing=south,lit=true]", 15),
            ("redstone_wall_torch[facing=north,lit=true]", 0),
            ("torch", 0),
        ] {
            let neighbor = |side| {
                Some(if side == North {
                    block(rear)
                } else {
                    block("redstone_torch[lit=true]")
                })
            };
            assert_eq!(
                sample_inputs(comparator, neighbor, |_, _| None, |_, _| None),
                Some(ComparatorInputs {
                    rear: expected,
                    left: 0,
                    right: 0
                })
            );
        }
    }

    #[test]
    fn directional_inputs_read_exact_analog_and_only_rear_chest() {
        let state = block("comparator[facing=north]");
        let signal = sample_inputs(
            state,
            |d| {
                Some(block(match d {
                    North => "chest",
                    West => "comparator[facing=west,powered=true]",
                    East => "repeater[facing=west,powered=true]",
                    _ => panic!("not an input direction"),
                }))
            },
            |d, _| (d == West).then_some(9),
            |d, _| (d == North).then_some(13),
        );
        assert_eq!(
            signal,
            Some(ComparatorInputs {
                rear: 13,
                left: 9,
                right: 0
            })
        );
        let signal = sample_inputs(
            state,
            |d| {
                Some(block(match d {
                    North => "repeater[facing=north,powered=true]",
                    West => "redstone_block",
                    East => "redstone_wire[power=5]",
                    _ => panic!("not an input direction"),
                }))
            },
            |_, _| None,
            |_, _| None,
        );
        assert_eq!(
            signal,
            Some(ComparatorInputs {
                rear: 15,
                left: 15,
                right: 5
            })
        );
        assert_eq!(
            sample_inputs(
                state,
                |d| (d != East).then_some(BlockState::AIR),
                |_, _| None,
                |_, _| None
            ),
            None
        );
    }
    #[test]
    fn composter_rear_signal_is_not_used_for_side_inputs() {
        let cmp = block("comparator[facing=north,mode=compare,powered=false]");
        let composter = block("composter[level=8]");
        assert_eq!(
            sample_inputs(
                cmp,
                |_| Some(composter),
                |_, _| None,
                |_, source| comparator::composter_signal(source)
            ),
            Some(ComparatorInputs {
                rear: 8,
                left: 0,
                right: 0
            })
        );
        assert_eq!(
            sample_inputs(cmp, |_| Some(composter), |_, _| None, |_, _| Some(0)),
            Some(ComparatorInputs {
                rear: 0,
                left: 0,
                right: 0
            })
        );
    }
}
