//! Deterministic foundation for ordinary falling blocks. This module owns only
//! capped deadlines and read-only revalidation. It does not move blocks, start
//! entities, load terrain, or expose a live gameplay mode.

use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::BlockPos;

const DELAY_TICKS: u64 = 2;
pub const MAX_PENDING: usize = 128;
pub const MAX_DUE_PER_TICK: usize = 4;
type CellKey = (i32, i32, i32);
type Deadline = (u64, CellKey);

fn key(pos: BlockPos) -> CellKey {
    (pos.x, pos.y, pos.z)
}

/// Only the first ordinary gravity block families are in scope. Sand-like
/// decorative blocks, anvils and concrete powder are not eligible.
pub fn is_ordinary_gravity(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "sand" | "red_sand" | "gravel")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GravityIntent {
    pub source: BlockPos,
    pub expected: BlockState,
    pub due: u64,
}

/// Exact read set for a possible future block→entity transition. A caller
/// must still validate ownership, entities, capacity, and commit atomically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GravityStart {
    pub source: BlockPos,
    pub source_state: BlockState,
    pub below: BlockPos,
    pub below_state: BlockState,
}

impl GravityIntent {
    /// Re-read both known cells at execution time. Only empty air is safe in
    /// this foundation: do not infer free space from fluids, replaceables,
    /// partial blocks, unknown chunks or failed entity-occupancy checks.
    pub fn revalidate(
        self,
        min_y: i32,
        max_y: i32,
        mut loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
        mut known_entity_clear: impl FnMut(BlockPos) -> bool,
    ) -> Option<GravityStart> {
        if !(min_y..=max_y).contains(&self.source.y)
            || self.source.y <= min_y
            || !is_ordinary_gravity(self.expected)
            || loaded_state(self.source) != Some(self.expected)
            || !known_entity_clear(self.source)
        {
            return None;
        }
        let below = BlockPos::new(self.source.x, self.source.y.checked_sub(1)?, self.source.z);
        let below_state = loaded_state(below)?;
        if !below_state.is_valid() || !below_state.is_air() || !known_entity_clear(below) {
            return None;
        }
        Some(GravityStart {
            source: self.source,
            source_state: self.expected,
            below,
            below_state,
        })
    }
}

/// One bounded work list for a region or test fixture. It does not hold
/// tickets or prevent a chunk from unloading before a deadline.
#[derive(Default)]
pub struct GravityQueue {
    ordered: BTreeMap<Deadline, GravityIntent>,
    by_cell: BTreeMap<CellKey, Deadline>,
}

impl GravityQueue {
    fn remove(&mut self, cell: CellKey) {
        if let Some(key) = self.by_cell.remove(&cell) {
            self.ordered.remove(&key);
        }
    }

    fn reconsider(
        &mut self,
        pos: BlockPos,
        now: u64,
        min_y: i32,
        max_y: i32,
        loaded_state: &mut impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> bool {
        let cell = key(pos);
        let expected = if (min_y..=max_y).contains(&pos.y) && pos.y > min_y {
            loaded_state(pos).filter(|&state| is_ordinary_gravity(state))
        } else {
            None
        };
        let Some(expected) = expected else {
            self.remove(cell);
            return false;
        };
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        if !loaded_state(below).is_some_and(|state| state.is_valid() && state.is_air()) {
            self.remove(cell);
            return false;
        }
        if let Some(old) = self.by_cell.get(&cell) {
            if self.ordered[old].expected == expected {
                return false; // Duplicate does not push an existing deadline back.
            }
            self.remove(cell); // A different block at this position needs its own delay.
        }
        if self.ordered.len() >= MAX_PENDING {
            return false;
        }
        let Some(due) = now.checked_add(DELAY_TICKS) else {
            return false;
        };
        let deadline = (due, cell);
        self.by_cell.insert(cell, deadline);
        self.ordered.insert(
            deadline,
            GravityIntent {
                source: pos,
                expected,
                due,
            },
        );
        true
    }

    /// Consider placement at the changed cell and loss of support immediately
    /// above it. Only a caller's known terrain reads are used.
    pub fn note_change(
        &mut self,
        changed: BlockPos,
        now: u64,
        min_y: i32,
        max_y: i32,
        mut loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> usize {
        let placed = self.reconsider(changed, now, min_y, max_y, &mut loaded_state);
        let above = changed.y.checked_add(1).is_some_and(|y| {
            self.reconsider(
                BlockPos::new(changed.x, y, changed.z),
                now,
                min_y,
                max_y,
                &mut loaded_state,
            )
        });
        usize::from(placed) + usize::from(above)
    }

    /// The caller invokes this once per simulation tick. Stable coordinate
    /// ordering resolves equal deadlines; remaining due work stays queued.
    pub fn take_due(&mut self, now: u64) -> [Option<GravityIntent>; MAX_DUE_PER_TICK] {
        std::array::from_fn(|_| {
            let (&(tick, cell), _) = self.ordered.first_key_value()?;
            if tick > now {
                return None;
            }
            let (_, entry) = self.ordered.pop_first()?;
            self.by_cell.remove(&cell);
            Some(entry)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn placement_and_support_loss_queue_once_with_two_tick_delay() {
        let mut queue = GravityQueue::default();
        let lower = BlockPos::new(0, 3, 0);
        let pos = BlockPos::new(0, 4, 0);
        let sand = block("sand");
        let probe = |p| {
            if p == pos {
                Some(sand)
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(queue.note_change(lower, 10, 0, 255, probe), 1);
        assert_eq!(queue.note_change(pos, 11, 0, 255, probe), 0);
        assert_eq!(queue.take_due(11), [None; MAX_DUE_PER_TICK]);
        let due = queue.take_due(12);
        assert_eq!(
            due[0],
            Some(GravityIntent {
                source: pos,
                expected: sand,
                due: 12
            })
        );
        assert!(due[1..].iter().all(Option::is_none));
        assert_eq!(queue.take_due(99), [None; MAX_DUE_PER_TICK]);
    }

    #[test]
    fn ordering_and_admission_are_bounded_and_do_not_evict_earlier_work() {
        let mut queue = GravityQueue::default();
        for index in (0..MAX_PENDING).rev() {
            let x = i32::try_from(index).unwrap();
            let pos = BlockPos::new(x, 10, 0);
            let probe = |p| {
                if p == pos {
                    Some(block("gravel"))
                } else {
                    Some(BlockState::AIR)
                }
            };
            assert_eq!(queue.note_change(pos, 100, -64, 319, probe), 1);
        }
        let extra = BlockPos::new(-1, 10, 0);
        assert_eq!(
            queue.note_change(extra, 100, -64, 319, |p| if p == extra {
                Some(block("sand"))
            } else {
                Some(BlockState::AIR)
            }),
            0
        );
        let xs: Vec<_> = (0..MAX_PENDING.div_ceil(MAX_DUE_PER_TICK))
            .flat_map(|tick| queue.take_due(102 + tick as u64).into_iter().flatten())
            .map(|entry| entry.source.x)
            .collect();
        assert_eq!(xs, (0..MAX_PENDING as i32).collect::<Vec<_>>());
        assert_eq!(queue.take_due(1_000), [None; MAX_DUE_PER_TICK]);
    }

    #[test]
    fn support_restoration_cancels_and_replacement_gets_a_new_deadline() {
        let mut queue = GravityQueue::default();
        let pos = BlockPos::new(1, 9, 1);
        let probe = |p| {
            if p == pos {
                Some(block("sand"))
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(queue.note_change(pos, 0, 0, 255, probe), 1);
        assert_eq!(
            queue.note_change(pos, 1, 0, 255, |p| if p == pos {
                Some(block("red_sand"))
            } else {
                Some(BlockState::AIR)
            }),
            1
        );
        assert_eq!(queue.take_due(2), [None; MAX_DUE_PER_TICK]);
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        assert_eq!(
            queue.note_change(below, 2, 0, 255, |p| if p == below {
                Some(block("stone"))
            } else {
                probe(p)
            }),
            0
        );
        assert_eq!(queue.take_due(3), [None; MAX_DUE_PER_TICK]);
        assert_eq!(queue.note_change(pos, u64::MAX, 0, 255, probe), 0);
    }

    #[test]
    fn execution_rejects_stale_unknown_fluid_occupied_and_floor_boundaries() {
        let source = BlockPos::new(-16, 1, 5);
        let below = BlockPos::new(-16, 0, 5);
        let expected = block("red_sand");
        let entry = GravityIntent {
            source,
            expected,
            due: 2,
        };
        let probe = |p| {
            if p == source {
                Some(expected)
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(
            entry.revalidate(0, 255, probe, |_| true),
            Some(GravityStart {
                source,
                source_state: expected,
                below,
                below_state: BlockState::AIR,
            })
        );
        assert_eq!(entry.revalidate(1, 255, probe, |_| true), None);
        assert_eq!(entry.revalidate(0, 0, probe, |_| true), None);
        assert_eq!(entry.revalidate(0, 255, probe, |p| p != below), None);
        assert_eq!(entry.revalidate(0, 255, probe, |p| p != source), None);
        assert_eq!(entry.revalidate(0, 255, |_| None, |_| true), None);
        assert_eq!(
            entry.revalidate(0, 255, |p| if p == below { None } else { probe(p) }, |_| true),
            None
        );
        for obstacle in ["water", "lava", "stone", "stone_slab", "short_grass"] {
            let blocked = |p| {
                if p == below {
                    Some(block(obstacle))
                } else {
                    probe(p)
                }
            };
            assert_eq!(entry.revalidate(0, 255, blocked, |_| true), None, "{obstacle}");
        }
        let replaced = |p| {
            if p == source {
                Some(block("gravel"))
            } else {
                probe(p)
            }
        };
        assert_eq!(entry.revalidate(0, 255, replaced, |_| true), None);
        assert!(!is_ordinary_gravity(block("anvil")));
        assert!(!is_ordinary_gravity(block("white_concrete_powder")));
        assert!(!is_ordinary_gravity(BlockState(u16::MAX)));
    }
}
