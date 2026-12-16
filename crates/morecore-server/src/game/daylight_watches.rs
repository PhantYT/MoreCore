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

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SourceGeneration(u64);

/// Identity of a specific currently certified source, excluding sampled power
/// so the same physical route survives its own periodic power transition.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CertifiedSourceRoute {
    source: BlockPos,
    holder: u64,
    generation: SourceGeneration,
    epoch: u64,
}

#[cfg(test)]
impl CertifiedSourceRoute {
    pub(super) fn identity(self) -> (BlockPos, u64, u64, u64) {
        (self.source, self.holder, self.generation.0, self.epoch)
    }
}

#[cfg(test)]
fn next_source() -> SourceGeneration {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut current = NEXT.load(Ordering::Relaxed);
    loop {
        let next = current.checked_add(1).expect("source generation exhausted");
        match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return SourceGeneration(current),
            Err(actual) => current = actual,
        }
    }
}

#[cfg(test)]
type Edit = (BlockPos, BlockState, BlockState);

struct Watch {
    #[cfg(test)]
    generation: SourceGeneration,
    #[cfg(test)]
    enrollment: SourceGeneration,
    #[cfg(test)]
    edits: u64,
    #[cfg(test)]
    last_edit: Option<Edit>,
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
                #[cfg(test)]
                {
                    watch.generation = next_source();
                    watch.enrollment = next_source();
                    watch.last_edit = None;
                }
            }
        } else if let Some(slot) = budget.slot() {
            self.0.insert(
                key,
                Watch {
                    holder,
                    sample: None,
                    #[cfg(test)]
                    generation: next_source(),
                    #[cfg(test)]
                    enrollment: next_source(),
                    #[cfg(test)]
                    edits: 0,
                    #[cfg(test)]
                    last_edit: None,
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

    #[cfg(test)]
    pub(super) fn certified_source_route(
        &self,
        at: BlockPos,
        holder: u64,
        current: SampleStamp,
    ) -> Option<CertifiedSourceRoute> {
        let watch = self.0.get(&key(at))?;
        self.sampled(at, holder, current).then_some(CertifiedSourceRoute {
            source: at,
            holder,
            generation: watch.generation,
            epoch: current.clock_epoch,
        })
    }

    #[cfg(test)]
    pub(super) fn source_snapshot(
        &self,
        at: BlockPos,
    ) -> Option<(u64, SourceGeneration, u64, SourceGeneration)> {
        self.0
            .get(&key(at))
            .map(|w| (w.holder, w.generation, w.edits, w.enrollment))
    }

    #[cfg(test)]
    pub(super) fn record_source_edit(&mut self, at: BlockPos, old: BlockState, new: BlockState) {
        for (&(x, y, z), watch) in &mut self.0 {
            if x == at.x && z == at.z && (y == at.y || (y < at.y && old != new)) {
                watch.generation = next_source();
                watch.edits = watch.edits.checked_add(1).expect("source edit count exhausted");
                watch.last_edit = Some((at, old, new));
            }
        }
    }

    // Only the synchronous periodic edit owner can carry a generation across
    // an exact own write. Additional edits, holder changes and replacement
    // of the watch cannot carry forward the old identity.
    #[cfg(test)]
    pub(super) fn preserve_periodic_source(
        &mut self,
        at: BlockPos,
        old: BlockState,
        new: BlockState,
        before: (u64, SourceGeneration, u64, SourceGeneration),
    ) {
        let Some(watch) = self.0.get_mut(&key(at)) else {
            return;
        };
        let (holder, prior, edits, enrollment) = before;
        if watch.holder == holder
            && watch.enrollment == enrollment
            && edits.checked_add(1) == Some(watch.edits)
            && watch.last_edit == Some((at, old, new))
            && watch.sample.is_some()
        {
            watch.generation = prior;
            watch.last_edit = None;
        }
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

// Owned rehearsal only. The actual chunk owner provides the holder, exact
// loaded block and successful edit hook; no gameplay code enrolls lamps.
#[cfg(test)]
pub(super) mod lamp_cells {
    use super::*;
    use std::{collections::btree_map::Entry, sync::atomic::AtomicU64};

    static NEXT: AtomicU64 = AtomicU64::new(1);

    fn next_incarnation() -> Option<u64> {
        let mut current = NEXT.load(Ordering::Relaxed);
        loop {
            let next = current.checked_add(1)?;
            match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Some(current),
                Err(actual) => current = actual,
            }
        }
    }

    // Independent capacity; a lamp rehearsal cannot consume detector slots.
    // The future world owner must provide one shared budget per world.
    #[derive(Default)]
    pub(in crate::game) struct Budget(DaylightBudget);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in crate::game) struct Stamp {
        holder: u64,
        state: BlockState,
        incarnation: u64,
    }

    impl Stamp {
        pub(in crate::game) fn release_identity(self) -> (u64, u64, BlockState) {
            (self.holder, self.incarnation, self.state)
        }
    }

    #[derive(Default)]
    pub(in crate::game) struct Lamps(BTreeMap<(i32, i32, i32), (Stamp, Slot)>);

    impl Lamps {
        pub(in crate::game) fn enroll(
            &mut self,
            at: BlockPos,
            holder: u64,
            state: BlockState,
            budget: &Budget,
        ) -> Option<Stamp> {
            match self.0.entry(key(at)) {
                Entry::Occupied(entry) => {
                    let stamp = entry.get().0;
                    (stamp.holder == holder && stamp.state == state).then_some(stamp)
                }
                Entry::Vacant(slot) => {
                    let permit = budget.0.slot()?;
                    let incarnation = next_incarnation()?;
                    let stamp = Stamp {
                        holder,
                        state,
                        incarnation,
                    };
                    slot.insert((stamp, permit));
                    Some(stamp)
                }
            }
        }

        pub(in crate::game) fn stamped(&self, at: BlockPos, holder: u64, state: BlockState) -> Option<Stamp> {
            self.0
                .get(&key(at))
                .map(|&(stamp, _)| stamp)
                .filter(|stamp| stamp.holder == holder && stamp.state == state)
        }

        /// Called after an accepted write to the exact cell, including
        /// same-state requests. Unrelated cells do not affect its incarnation.
        /// Returns true if there are no remaining watches in this holder.
        pub(in crate::game) fn retire_cell(&mut self, at: BlockPos) -> bool {
            self.0.remove(&key(at));
            self.0.is_empty()
        }
    }

    #[test]
    fn generations_are_non_reusable_and_budget_moves_with_entries() {
        let budget = Budget::default();
        let other_world = Budget::default();
        let pos = BlockPos::new(8, 4, 8);
        let state = BlockState(123);
        let mut a = Lamps::default();
        let mut b = Lamps::default();
        let original = a.enroll(pos, 11, state, &budget).unwrap();
        assert_eq!(a.enroll(pos, 11, state, &budget), Some(original));
        assert_eq!(a.stamped(pos, 11, BlockState(124)), None);
        assert_eq!(a.stamped(pos, 22, state), None);
        let cross_world = b.enroll(pos, 11, state, &other_world).unwrap();
        assert_ne!(original, cross_world);
        b.retire_cell(pos);
        for x in 20..(20 + LIMIT as i32 - 1) {
            assert!(b.enroll(BlockPos::new(x, 4, 8), 22, state, &budget).is_some());
        }
        let other = BlockPos::new(7, 4, 8);
        assert_eq!(b.enroll(other, 22, state, &budget), None);
        assert!(a.retire_cell(pos));
        assert!(b.enroll(other, 22, state, &budget).is_some());
        drop(b);
        assert_ne!(a.enroll(pos, 11, state, &budget), Some(original));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_owned_publication_carries_route_but_an_extra_roof_edit_does_not() {
        let p = BlockPos::new(1, 4, 2);
        let roof = BlockPos::new(1, 5, 2);
        let old = BlockState(123);
        let next = BlockState(124);
        let budget = DaylightBudget::default();
        let mut book = DaylightWatches::default();
        book.watch(p, 7, &budget);
        let stamp = SampleStamp {
            state: next,
            world_age: 20,
            clock_epoch: 0,
        };
        let before = book.source_snapshot(p).unwrap();
        book.record_source_edit(p, old, next);
        book.certify(p, 7, stamp);
        book.preserve_periodic_source(p, old, next, before);
        assert_eq!(book.source_snapshot(p).unwrap().1, before.1);

        let before = book.source_snapshot(p).unwrap();
        book.record_source_edit(roof, old, next);
        book.record_source_edit(p, old, next);
        book.certify(p, 7, stamp);
        book.preserve_periodic_source(p, old, next, before);
        assert_ne!(book.source_snapshot(p).unwrap().1, before.1);

        let before = book.source_snapshot(p).unwrap();
        book.forget(p);
        book.watch(p, 7, &budget);
        book.record_source_edit(p, old, next);
        book.certify(p, 7, stamp);
        book.preserve_periodic_source(p, old, next, before);
        assert_ne!(book.source_snapshot(p).unwrap().1, before.1);
    }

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
