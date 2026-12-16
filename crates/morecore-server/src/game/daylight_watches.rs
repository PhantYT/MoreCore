//! Owned, bounded periodic detector registrations. No chunk probes or leases.
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use morecore_data::BlockState;
use morecore_types::BlockPos;

const LIMIT: usize = 64;
const PERIOD: i64 = 20;

#[derive(Default)]
pub(super) struct DaylightBudget(Arc<AtomicUsize>);

struct Slot(Arc<AtomicUsize>);

impl DaylightBudget {
    fn slot(&self) -> Option<Slot> {
        let mut count = self.0.load(Ordering::Relaxed);
        while count < LIMIT {
            match self
                .0
                .compare_exchange_weak(count, count + 1, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Some(Slot(Arc::clone(&self.0))),
                Err(observed) => count = observed,
            }
        }
        None
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let before = self.0.fetch_sub(1, Ordering::Relaxed);
        debug_assert!(before > 0);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SampleStamp {
    pub(super) state: BlockState,
    pub(super) world_age: i64,
    pub(super) clock_epoch: u64,
}

impl SampleStamp {
    fn is_current(self, now: Self) -> bool {
        self.state == now.state
            && self.clock_epoch == now.clock_epoch
            && (0..i64::MAX).contains(&self.world_age)
            && (self.world_age..i64::MAX).contains(&now.world_age)
            && self.world_age / PERIOD == now.world_age / PERIOD
    }
}

struct Watch {
    holder: u64,
    sample: Option<SampleStamp>,
    _slot: Slot,
}

#[derive(Default)]
pub(super) struct DaylightWatches(BTreeMap<(i32, i32, i32), Watch>);

fn key(pos: BlockPos) -> (i32, i32, i32) {
    (pos.x, pos.y, pos.z)
}

fn pos((x, y, z): (i32, i32, i32)) -> BlockPos {
    BlockPos::new(x, y, z)
}

pub(super) fn periodic_daylight_due(world_age: i64) -> bool {
    world_age >= 0 && world_age % PERIOD == 0
}

impl DaylightWatches {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn watch(&mut self, at: BlockPos, holder: u64, budget: &DaylightBudget) {
        let key = key(at);
        if let Some(watch) = self.0.get_mut(&key) {
            // Called only for a newly confirmed placement or click at this
            // exact position. No additional budget is needed for re-admission.
            if watch.holder != holder {
                watch.holder = holder;
                watch.sample = None;
            }
        } else if let Some(slot) = budget.slot() {
            self.0.insert(
                key,
                Watch {
                    holder,
                    sample: None,
                    _slot: slot,
                },
            );
        }
    }

    pub(super) fn certify(&mut self, at: BlockPos, holder: u64, sample: SampleStamp) {
        if let Some(watch) = self.0.get_mut(&key(at)).filter(|watch| watch.holder == holder) {
            watch.sample = Some(sample);
        }
    }

    pub(super) fn sampled(&self, at: BlockPos, holder: u64, sample: SampleStamp) -> bool {
        self.0.get(&key(at)).is_some_and(|watch| {
            watch.holder == holder && watch.sample.is_some_and(|prior| prior.is_current(sample))
        })
    }

    pub(super) fn invalidate_edit(&mut self, at: BlockPos, above_also: bool) {
        // Lexicographic keys restrict inspection to the matching x and y<=edit.
        // The entire map is bounded by the existing per-world budget.
        for (&(_, y, z), watch) in self
            .0
            .range_mut((at.x, i32::MIN, i32::MIN)..=(at.x, at.y, i32::MAX))
        {
            if z == at.z && (y == at.y || above_also) {
                watch.sample = None;
            }
        }
    }

    pub(super) fn forget(&mut self, at: BlockPos) {
        self.0.remove(&key(at));
    }

    pub(super) fn retain(&mut self, mut live: impl FnMut(BlockPos) -> bool) {
        self.0.retain(|&key, _| live(pos(key)));
    }

    pub(super) fn snapshot(&self) -> Vec<(BlockPos, u64)> {
        self.0
            .iter()
            .map(|(&key, watch)| (pos(key), watch.holder))
            .collect()
    }

    pub(super) fn split_off(&mut self, mut moving: impl FnMut(BlockPos) -> bool) -> Self {
        let mut moved = Self::default();
        for (key, watch) in std::mem::take(&mut self.0) {
            if moving(pos(key)) {
                moved.0.insert(key, watch);
            } else {
                self.0.insert(key, watch);
            }
        }
        moved
    }

    pub(super) fn absorb(&mut self, other: Self) {
        for (key, watch) in other.0 {
            use std::collections::btree_map::Entry;
            match self.0.entry(key) {
                Entry::Vacant(slot) => {
                    slot.insert(watch);
                }
                Entry::Occupied(occupied) => {
                    // Ownership is expected to be disjoint; on overlap,
                    // cancel both observations rather than selecting a stamp.
                    occupied.remove();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detector_budget_survives_split_absorb_and_refuses_duplicate_overlap() {
        let budget = DaylightBudget::default();
        let mut watches = DaylightWatches::default();
        for i in 0..=LIMIT as i32 {
            watches.watch(BlockPos::new(i, 4, 0), i as u64, &budget);
        }
        assert_eq!(watches.snapshot().len(), LIMIT);
        let mut other = watches.split_off(|p| p.x % 2 == 0);
        assert!(budget.slot().is_none());
        assert_eq!(other.snapshot().len(), LIMIT / 2);
        watches.absorb(other);
        assert_eq!(watches.snapshot().len(), LIMIT);
        let p = BlockPos::new(1, 4, 0);
        watches.watch(p, 999, &budget);
        assert!(watches.snapshot().contains(&(p, 999)));
        assert!(budget.slot().is_none());
        watches.forget(BlockPos::new(0, 4, 0));
        other = DaylightWatches::default();
        other.watch(p, 202, &budget);
        watches.absorb(other);
        assert!(!watches.snapshot().iter().any(|&(at, _)| at == p));
        assert_eq!(watches.snapshot().len(), LIMIT - 2);
        assert!(budget.slot().is_some());
        assert!(!watches.is_empty());
        watches.retain(|_| false);
        assert_eq!(budget.0.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn exact_sample_never_invents_enrollment_and_roof_aba_requires_a_new_sample() {
        let budget = DaylightBudget::default();
        let mut watches = DaylightWatches::default();
        let at = BlockPos::new(1, 4, 2);
        let sample = SampleStamp {
            state: BlockState(123),
            world_age: 20,
            clock_epoch: 7,
        };
        watches.certify(at, 11, sample);
        assert!(watches.is_empty());
        watches.watch(at, 11, &budget);
        watches.certify(at, 10, sample);
        assert!(!watches.sampled(at, 11, sample));
        watches.certify(at, 11, sample);
        assert!(watches.sampled(at, 11, sample));
        assert!(!watches.sampled(at, 12, sample));
        assert!(!watches.sampled(
            at,
            11,
            SampleStamp {
                clock_epoch: 8,
                ..sample
            }
        ));
        assert!(!watches.sampled(
            at,
            11,
            SampleStamp {
                state: BlockState(124),
                ..sample
            }
        ));
        assert!(!watches.sampled(
            at,
            11,
            SampleStamp {
                world_age: 40,
                ..sample
            }
        ));
        watches.invalidate_edit(BlockPos::new(1, 5, 0), true);
        watches.invalidate_edit(BlockPos::new(1, 3, 2), true);
        watches.invalidate_edit(BlockPos::new(1, 5, 2), false);
        assert!(watches.sampled(at, 11, sample));

        let roof = BlockPos::new(1, 5, 2);
        watches.invalidate_edit(roof, true);
        watches.invalidate_edit(roof, true);
        assert!(!watches.sampled(at, 11, sample));
        assert_eq!(watches.snapshot(), vec![(at, 11)]);
        watches.certify(at, 11, sample);
        let moved = watches.split_off(|_| true);
        assert!(moved.sampled(at, 11, sample));
        watches.absorb(moved);
        assert!(watches.sampled(at, 11, sample));
        watches.invalidate_edit(at, false);
        assert!(!watches.sampled(at, 11, sample));
        watches.certify(at, 11, sample);
        watches.watch(at, 12, &budget);
        assert!(!watches.sampled(at, 12, sample));
    }

    #[test]
    fn sample_is_exact_for_all_remaining_ages_in_its_phase_and_no_others() {
        let open = SampleStamp {
            state: BlockState(123),
            world_age: 0,
            clock_epoch: 7,
        };
        for age in 0..=60 {
            let from = SampleStamp {
                world_age: age,
                ..open
            };
            for at in -1..=80 {
                assert_eq!(
                    from.is_current(SampleStamp {
                        world_age: at,
                        ..open
                    }),
                    at >= age && at / 20 == age / 20,
                    "sample {age}, read {at}",
                );
            }
        }
        let terminal = SampleStamp {
            world_age: i64::MAX,
            ..open
        };
        assert!(
            !terminal.is_current(terminal),
            "saturated clocks cannot mint a permanent stamp"
        );
    }

    #[test]
    fn only_world_age_phase_is_admitted() {
        for age in 1..=240 {
            assert_eq!(periodic_daylight_due(age), age % 20 == 0);
        }
        assert!(!periodic_daylight_due(-20));
        assert!(!periodic_daylight_due(i64::MAX));
    }
}
