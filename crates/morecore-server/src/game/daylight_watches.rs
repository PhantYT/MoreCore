//! Owned, bounded periodic detector registrations. No chunk probes or leases.
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use morecore_types::BlockPos;

const LIMIT: usize = 64;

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

struct Watch {
    holder: u64,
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
    world_age >= 0 && world_age % 20 == 0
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
            watch.holder = holder;
        } else if let Some(slot) = budget.slot() {
            self.0.insert(key, Watch { holder, _slot: slot });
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
    fn only_world_age_phase_is_admitted() {
        for age in 1..=240 {
            assert_eq!(periodic_daylight_due(age), age % 20 == 0);
        }
        assert!(!periodic_daylight_due(-20));
        assert!(!periodic_daylight_due(i64::MAX));
    }
}
