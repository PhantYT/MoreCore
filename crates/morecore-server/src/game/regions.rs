//! Regions (TZ §6.2, ADR-004): the world is cut into sections of 8×8 chunks. A section that
//! something needs (a player's view, a loaded chunk) belongs to exactly one region, and regions that
//! come within the merge radius of each other become one. A region's tick has `&mut` access to all
//! of its contents, so regions tick in parallel without locks (TZ §6.7).
//!
//! Regions change only between ticks, in [`Regionizer::resolve`]: sections a region started to need
//! are assigned to it, merging regions that come too close; and once enough of a region's sections
//! are no longer needed, they are dropped and the region is split into its connected parts. Moving
//! contents between regions is a move of ownership, never a copy.

use std::collections::hash_map::Entry;
use std::time::{Duration, Instant};

use morecore_types::ChunkPos;
use rustc_hash::{FxHashMap, FxHashSet};

/// log2 of a section's width in chunks (8 chunks, 128 blocks).
pub const SECTION_SHIFT: i32 = 3;
/// Sections at most this many sections apart (Chebyshev distance) belong to one region.
pub const MERGE_RADIUS: i32 = 1;
/// Upper bound for distinct regions encountered in one neighbourhood scan.
const MERGE_NEIGHBOURS: usize = ((2 * MERGE_RADIUS + 1) * (2 * MERGE_RADIUS + 1)) as usize;
/// Dead sections are dropped (and the region checked for a split) at least this often.
const CHECK_INTERVAL_TICKS: u64 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SectionPos {
    pub x: i32,
    pub z: i32,
}

impl SectionPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// The section a chunk lies in.
    pub fn of(chunk: ChunkPos) -> Self {
        Self::new(chunk.x >> SECTION_SHIFT, chunk.z >> SECTION_SHIFT)
    }

    fn near(self, radius: i32) -> impl Iterator<Item = SectionPos> {
        let min_x = self.x.saturating_sub(radius);
        let max_x = self.x.saturating_add(radius);
        let min_z = self.z.saturating_sub(radius);
        let max_z = self.z.saturating_add(radius);
        (min_x..=max_x).flat_map(move |x| (min_z..=max_z).map(move |z| SectionPos::new(x, z)))
    }
}

/// The sections that cover a square of chunks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionRect {
    min: SectionPos,
    max: SectionPos,
}

impl SectionRect {
    /// Sections covering representable chunks within `radius` (Chebyshev) of `center`.
    pub fn around(center: ChunkPos, radius: i32) -> Self {
        let r = radius.max(0);
        Self {
            min: SectionPos::of(ChunkPos::new(
                center.x.saturating_sub(r),
                center.z.saturating_sub(r),
            )),
            max: SectionPos::of(ChunkPos::new(
                center.x.saturating_add(r),
                center.z.saturating_add(r),
            )),
        }
    }

    #[cfg(test)]
    pub fn contains(&self, s: SectionPos) -> bool {
        (self.min.x..=self.max.x).contains(&s.x) && (self.min.z..=self.max.z).contains(&s.z)
    }

    pub fn iter(&self) -> impl Iterator<Item = SectionPos> {
        let (min, max) = (self.min, self.max);
        (min.x..=max.x).flat_map(move |x| (min.z..=max.z).map(move |z| SectionPos::new(x, z)))
    }

    /// Sections in self but not other, preserving iter()'s x-then-z order.
    /// Enumerate only the uncovered bands, not the shared interior of the two claims.
    pub fn difference(self, other: Self) -> impl Iterator<Item = SectionPos> {
        let (x0, x1) = (i64::from(self.min.x), i64::from(self.max.x) + 1);
        let (z0, z1) = (i64::from(self.min.z), i64::from(self.max.z) + 1);
        let left = i64::from(other.min.x).max(x0);
        let right = (i64::from(other.max.x) + 1).min(x1);
        let bottom = i64::from(other.min.z).max(z0);
        let top = (i64::from(other.max.z) + 1).min(z1);
        // No intersection on either axis: emit one band of whole rows rather
        // than walking an unchanged x span through two separate z ranges.
        let (left, right) = if left >= right || bottom >= top {
            (x1, x1)
        } else {
            (left, right)
        };
        let whole_row = move |x| (z0..z1).map(move |z| SectionPos::new(x as i32, z as i32));
        let middle_start = if bottom == z0 && top == z1 { right } else { left };
        (x0..left)
            .flat_map(whole_row)
            .chain((middle_start..right).flat_map(move |x| {
                (z0..bottom)
                    .chain(top..z1)
                    .map(move |z| SectionPos::new(x as i32, z as i32))
            }))
            .chain((right..x1).flat_map(whole_row))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Section {
    /// Things in the region that need the section (player views, loaded chunks).
    refs: u32,
    /// Assigned to the region; only owned sections may be used.
    owned: bool,
}

impl Section {
    fn is_dead(self) -> bool {
        self.owned && self.refs == 0
    }
}

/// A region's sections: how many things need each, and which ones the region owns.
#[derive(Debug, Default)]
pub struct Sections {
    map: FxHashMap<SectionPos, Section>,
    /// Sections that became needed while not owned; assigned at the next resolve.
    wanted: Vec<SectionPos>,
    /// Owned sections nothing needs any more.
    dead: usize,
    /// XOR of coordinates of the dead sections. If the count is one, this is its exact key.
    dead_xor: (i32, i32),
    /// Tick of the last removal of dead sections.
    checked: u64,
    check_connectivity: bool,
}

impl Sections {
    fn set_dead(&mut self, pos: SectionPos, was_dead: bool, is_dead: bool) {
        if was_dead != is_dead {
            self.dead += usize::from(is_dead);
            self.dead -= usize::from(was_dead);
            self.dead_xor.0 ^= pos.x;
            self.dead_xor.1 ^= pos.z;
        }
    }

    fn remove_single_dead(&mut self) -> Option<SectionPos> {
        if self.dead != 1 {
            return None;
        }
        let pos = SectionPos::new(self.dead_xor.0, self.dead_xor.1);
        // Keep the established full scan as a conservative fallback, never remove a live key.
        let Entry::Occupied(entry) = self.map.entry(pos) else {
            return None;
        };
        if !entry.get().is_dead() {
            return None;
        }
        entry.remove();
        self.set_dead(pos, true, false);
        Some(pos)
    }

    /// Something in the region needs `s`.
    pub fn add_ref(&mut self, s: SectionPos) {
        match self.map.entry(s) {
            Entry::Occupied(e) => {
                let sec = e.into_mut();
                let was_dead = sec.is_dead();
                sec.refs += 1;
                self.set_dead(s, was_dead, false);
            }
            Entry::Vacant(e) => {
                e.insert(Section {
                    refs: 1,
                    owned: false,
                });
                self.wanted.push(s);
            }
        }
    }

    /// Something in the region no longer needs `s`.
    pub fn remove_ref(&mut self, s: SectionPos) {
        let Entry::Occupied(mut entry) = self.map.entry(s) else {
            debug_assert!(false, "section {s:?} released more often than needed");
            return;
        };
        let sec = entry.get_mut();
        if sec.refs == 0 {
            debug_assert!(false, "section {s:?} released more often than needed");
            return;
        }
        sec.refs -= 1;
        if sec.refs == 0 {
            if sec.owned {
                self.set_dead(s, false, true);
            } else {
                // Never assigned: remove through the occupied entry, keeping wanted order.
                entry.remove();
                // A region whose only claim was cancelled has no owned
                // dead section to trigger normal end-of-tick reclamation.
                if self.map.is_empty() {
                    self.check_connectivity = true;
                }
            }
        }
    }

    /// Whether the region may use the section (it owns it).
    pub fn owns(&self, s: SectionPos) -> bool {
        self.map.get(&s).is_some_and(|sec| sec.owned)
    }

    /// Adds a merge's incoming section without rescanning the surviving map.
    fn merge_section(&mut self, pos: SectionPos, incoming: Section) {
        match self.map.entry(pos) {
            Entry::Occupied(entry) => {
                let current = entry.into_mut();
                let was_dead = current.is_dead();
                current.refs += incoming.refs;
                current.owned |= incoming.owned;
                let is_dead = current.is_dead();
                self.set_dead(pos, was_dead, is_dead);
            }
            Entry::Vacant(entry) => {
                entry.insert(incoming);
                self.set_dead(pos, false, incoming.is_dead());
            }
        }
    }
}

pub type RegionId = u32;

/// What the regionizer needs from a region's contents.
pub trait RegionData: Default {
    fn sections(&self) -> &Sections;
    fn sections_mut(&mut self) -> &mut Sections;
    /// Takes everything `other` holds (its sections are already moved to `self`).
    fn absorb(&mut self, other: Self);
    /// Moves what lies in the sections of `part` out into a new region (the sections themselves
    /// are moved by the caller).
    fn split_off(&mut self, part: &FxHashSet<SectionPos>, timing: Option<&mut SplitPayloadTiming>) -> Self;
}

/// Disjoint payload steps, accumulated only inside the opt-in slow-tick report.
#[derive(Default)]
pub struct SplitPayloadTiming {
    pub chunks: Duration,
    pub players: Duration,
    pub auxiliary: Duration,
    pub indexes: Duration,
    pub viewers: Duration,
    pub item_viewers: Duration,
    pub moved_chunks: usize,
    pub moved_players: usize,
    pub kept_players: usize,
    pub viewer_removals: usize,
    pub(super) player_plans: PlayerSplitPlans,
}

/// Exact plan counts and algorithmic work (entries, not bytes or new clock samples).
#[derive(Default)]
pub(super) struct PlayerSplitPlans {
    pub empty: usize,
    pub all: usize,
    pub one: usize,
    pub two: usize,
    pub fallback: usize,
    pub drain_tail_values: usize,
    pub fallback_inputs: usize,
}

/// Nested resolver subtotals for the opt-in slow-tick report. None by default.
#[derive(Default)]
pub(super) struct ResolverTiming {
    pub wanted_entries: usize,
    pub merges: usize,
    pub checks: usize,
    pub splits: usize,
    pub assignment: Duration,
    pub merge: Duration,
    pub absorb_contents: Duration,
    pub connectivity: Duration,
    pub split: Duration,
    pub split_contents: Duration,
    pub payload: SplitPayloadTiming,
}

fn timer(timing: &Option<&mut ResolverTiming>) -> Option<Instant> {
    timing.as_ref().map(|_| Instant::now())
}

fn record(
    timing: &mut Option<&mut ResolverTiming>,
    started: Option<Instant>,
    subtotal: impl FnOnce(&mut ResolverTiming) -> &mut Duration,
) {
    if let (Some(timing), Some(started)) = (timing, started) {
        *subtotal(timing) += started.elapsed();
    }
}

/// Cap the retained scratch allocation after a large one-off claim.
const RETAINED_ASSIGNMENTS: usize = 1024;

/// The regions of one world.
pub struct Regionizer<T> {
    slots: Vec<Option<T>>,
    free: Vec<RegionId>,
    assignment_work: Vec<(RegionId, SectionPos)>,
    owner: FxHashMap<SectionPos, RegionId>,
    /// One region for everything (`threading.mode = single`).
    single: bool,
}

impl<T: RegionData> Regionizer<T> {
    pub fn new(single: bool) -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            assignment_work: Vec::new(),
            owner: FxHashMap::default(),
            single,
        }
    }

    pub fn get(&self, id: RegionId) -> Option<&T> {
        self.slots.get(id as usize)?.as_ref()
    }

    pub fn get_mut(&mut self, id: RegionId) -> Option<&mut T> {
        self.slots.get_mut(id as usize)?.as_mut()
    }

    /// The region that owns `s`.
    pub fn owner_of(&self, s: SectionPos) -> Option<RegionId> {
        self.owner.get(&s).copied()
    }

    pub fn len(&self) -> usize {
        // The resolver and insert reclaim every vacant slot before returning.
        // Tick scheduling asks for the live count even after large split bursts.
        self.slots.len() - self.free.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (RegionId, &T)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((i as RegionId, s.as_ref()?)))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (RegionId, &mut T)> {
        self.slots
            .iter_mut()
            .enumerate()
            .filter_map(|(i, s)| Some((i as RegionId, s.as_mut()?)))
    }

    /// Region storage for parallel iteration (empty slots are `None`).
    pub fn slots_mut(&mut self) -> &mut [Option<T>] {
        &mut self.slots
    }

    /// A region for something new that is not near any region yet (in single mode, the region).
    pub fn create(&mut self) -> RegionId {
        if self.single {
            if let Some((id, _)) = self.iter().next() {
                return id;
            }
        }
        self.insert(T::default())
    }

    fn insert(&mut self, data: T) -> RegionId {
        match self.free.pop() {
            Some(id) => {
                self.slots[id as usize] = Some(data);
                id
            }
            None => {
                self.slots.push(Some(data));
                (self.slots.len() - 1) as RegionId
            }
        }
    }

    fn slot_mut(&mut self, id: RegionId) -> &mut T {
        self.slots[id as usize]
            .as_mut()
            .expect("region ids handed out by the regionizer stay valid until it frees them")
    }

    /// Applies the section changes regions made since the last call: assigns needed sections
    /// (merging regions that come within the merge radius) and drops sections nothing needs
    /// (splitting regions that fall apart). Returns the regions whose contents changed.
    pub fn resolve(&mut self, tick: u64) -> Vec<RegionId> {
        self.resolve_timed(tick, None)
    }

    pub(super) fn resolve_timed(
        &mut self,
        tick: u64,
        mut timing: Option<&mut ResolverTiming>,
    ) -> Vec<RegionId> {
        let assignment_start = timer(&timing);
        let mut changed = Vec::new();
        let mut work = std::mem::take(&mut self.assignment_work);
        for (id, region) in self.iter_mut() {
            work.extend(region.sections_mut().wanted.drain(..).map(|s| (id, s)));
        }
        if let Some(timing) = &mut timing {
            timing.wanted_entries += work.len();
        }
        // Regions absorbed during this call, to their surviving region.
        let mut absorbed: FxHashMap<RegionId, RegionId> = FxHashMap::default();
        for (id, s) in work.drain(..) {
            let mut id = current_region(id, &mut absorbed);
            match self.slot_mut(id).sections().map.get(&s) {
                Some(sec) if !sec.owned => {}
                // Released again, or owned already (a duplicate entry).
                _ => continue,
            }
            if !self.single {
                let mut near = [0; MERGE_NEIGHBOURS];
                let mut near_len = 0;
                let mut has_local_neighbor = false;
                for n in s.near(MERGE_RADIUS) {
                    if let Some(&o) = self.owner.get(&n) {
                        has_local_neighbor |= o == id;
                        if o != id && !near[..near_len].contains(&o) {
                            near[near_len] = o;
                            near_len += 1;
                        }
                    }
                }
                // A long teleport can append a disconnected component even when every
                // old section is live. A foreign neighbor alone still leaves the requesting
                // region's old section group disconnected from the merged destination.
                if !has_local_neighbor {
                    self.slot_mut(id).sections_mut().check_connectivity = true;
                }
                for &o in &near[..near_len] {
                    let (keep, gone) = self.merge(id, o, &mut timing);
                    absorbed.insert(gone, keep);
                    id = keep;
                    changed.push(keep);
                }
            }
            let sec = self
                .slot_mut(id)
                .sections_mut()
                .map
                .get_mut(&s)
                .expect("a merge keeps every section of both regions");
            if !sec.owned {
                sec.owned = true;
                self.owner.insert(s, id);
            }
        }
        if work.capacity() <= RETAINED_ASSIGNMENTS {
            self.assignment_work = work;
        }
        self.free.extend(absorbed.keys().copied());
        record(&mut timing, assignment_start, |t| &mut t.assignment);

        let connectivity_start = timer(&timing);
        for id in 0..self.slots.len() as RegionId {
            let Some(region) = self.get(id) else { continue };
            let sections = region.sections();
            let due = sections.check_connectivity
                || (sections.dead > 0
                    && (sections.dead * 4 >= sections.map.len()
                        || tick.saturating_sub(sections.checked) >= CHECK_INTERVAL_TICKS));
            if due {
                if let Some(timing) = &mut timing {
                    timing.checks += 1;
                }
                self.drop_dead_sections(id, tick, &mut changed, &mut timing);
            }
        }
        record(&mut timing, connectivity_start, |t| &mut t.connectivity);

        changed.sort_unstable();
        changed.dedup();
        changed.retain(|&id| self.get(id).is_some());
        changed
    }

    /// Moves everything of the smaller region into the larger one; returns (kept, absorbed).
    fn merge(
        &mut self,
        a: RegionId,
        b: RegionId,
        timing: &mut Option<&mut ResolverTiming>,
    ) -> (RegionId, RegionId) {
        let merge_start = timer(timing);
        if let Some(timing) = &mut *timing {
            timing.merges += 1;
        }
        let len = |r: &Self, id: RegionId| r.get(id).map_or(0, |d| d.sections().map.len());
        let (keep, gone) = if len(self, a) >= len(self, b) {
            (a, b)
        } else {
            (b, a)
        };
        let mut other = self.slots[gone as usize].take().expect("merged regions exist");
        let theirs = std::mem::take(other.sections_mut());
        let owner = &mut self.owner;
        let mine = self.slots[keep as usize].as_mut().expect("merged regions exist");
        let sections = mine.sections_mut();
        for (s, sec) in theirs.map {
            if sec.owned {
                owner.insert(s, keep);
            }
            sections.merge_section(s, sec);
        }
        sections.wanted.extend(theirs.wanted);
        sections.checked = sections.checked.min(theirs.checked);
        sections.check_connectivity |= theirs.check_connectivity;
        let absorb_start = timer(timing);
        mine.absorb(other);
        record(timing, absorb_start, |t| &mut t.absorb_contents);
        record(timing, merge_start, |t| &mut t.merge);
        (keep, gone)
    }

    /// Drops the region's dead sections; the region goes away if nothing is left, or is split if
    /// it fell apart.
    fn drop_dead_sections(
        &mut self,
        id: RegionId,
        tick: u64,
        changed: &mut Vec<RegionId>,
        timing: &mut Option<&mut ResolverTiming>,
    ) {
        let owner = &mut self.owner;
        let region = self.slots[id as usize].as_mut().expect("checked region exists");
        let sections = region.sections_mut();
        let local_check = !self.single && !sections.check_connectivity && (1..=2).contains(&sections.dead);
        let mut removed = [SectionPos::new(0, 0); 2];
        let mut removed_len = 0;
        sections.checked = tick;
        sections.check_connectivity = false;
        // A far teleport can request connectivity checking while every old section
        // is alive. Avoid the retain-all pass; component discovery stays identical.
        if let Some(pos) = sections.remove_single_dead() {
            owner.remove(&pos);
            if local_check {
                removed[0] = pos;
                removed_len = 1;
            }
        } else if sections.dead != 0 {
            sections.map.retain(|s, sec| {
                let dead = sec.is_dead();
                if dead {
                    if local_check && removed_len < removed.len() {
                        removed[removed_len] = *s;
                        removed_len += 1;
                    }
                    owner.remove(s);
                }
                !dead
            });
            sections.dead = 0;
            sections.dead_xor = (0, 0);
        }
        if sections.map.is_empty() {
            // Nothing needs the region: whatever it holds needs no section (nothing, by design).
            self.slots[id as usize] = None;
            self.free.push(id);
            return;
        }
        // A singleton cannot split. Newly assigned isolated regions can
        // request this check, so spare them the component set and queue.
        if self.single
            || sections.map.len() == 1
            || deletion_has_local_detour(&removed[..removed_len], &sections.map)
        {
            return;
        }
        let mut parts = connected_parts(sections.map.keys().copied());
        if parts.len() < 2 {
            return;
        }
        // Keep the largest component; ties and new slot assignment must not
        // depend on section insertion order or the hash table's bucket order.
        parts = ordered_split_parts(parts);
        for part in parts.into_iter().skip(1) {
            let split_start = timer(timing);
            if let Some(timing) = &mut *timing {
                timing.splits += 1;
            }
            let set: FxHashSet<SectionPos> = part.into_iter().collect();
            let region = self.slots[id as usize].as_mut().expect("checked region exists");
            let sections = region.sections_mut();
            let mut moved = Sections {
                checked: tick,
                ..Sections::default()
            };
            for s in &set {
                let sec = sections
                    .map
                    .remove(s)
                    .expect("parts come from the region's sections");
                moved.map.insert(*s, sec);
            }
            let split_data_start = timer(timing);
            let mut data = region.split_off(&set, timing.as_deref_mut().map(|t| &mut t.payload));
            record(timing, split_data_start, |t| &mut t.split_contents);
            *data.sections_mut() = moved;
            let new_id = self.insert(data);
            for s in &set {
                if let Some(owner) = self.owner.get_mut(s) {
                    *owner = new_id;
                }
            }
            changed.push(new_id);
            record(timing, split_start, |t| &mut t.split);
        }
        changed.push(id);
    }

    /// Checks the bookkeeping (tests and debug builds).
    #[cfg(test)]
    pub fn check(&self) {
        let free: FxHashSet<_> = self.free.iter().copied().collect();
        assert_eq!(free.len(), self.free.len(), "duplicate recycled slot");
        assert!(free.iter().all(|&id| (id as usize) < self.slots.len()));
        for (index, slot) in self.slots.iter().enumerate() {
            assert_eq!(
                slot.is_none(),
                free.contains(&(index as RegionId)),
                "slot {index}"
            );
        }
        let mut seen = 0;
        for (id, region) in self.iter() {
            let sections = region.sections();
            for (s, sec) in &sections.map {
                if sec.owned {
                    seen += 1;
                    assert_eq!(self.owner.get(s), Some(&id), "owner of {s:?}");
                } else {
                    assert!(sec.refs > 0, "pending {s:?} without references");
                }
            }
            assert_eq!(
                sections.dead,
                sections.map.values().filter(|s| s.owned && s.refs == 0).count()
            );
            assert_eq!(sections.dead_xor, dead_section_xor(&sections.map));
        }
        assert_eq!(seen, self.owner.len(), "owned sections");
        // Different regions never come within the merge radius of each other.
        if !self.single {
            for (s, id) in &self.owner {
                for n in s.near(MERGE_RADIUS) {
                    if let Some(o) = self.owner.get(&n) {
                        assert_eq!(o, id, "{s:?} and {n:?} are near but in different regions");
                    }
                }
            }
        }
    }
}

#[cfg(test)]
fn dead_section_xor(sections: &FxHashMap<SectionPos, Section>) -> (i32, i32) {
    sections
        .iter()
        .filter(|(_, s)| s.is_dead())
        .fold((0, 0), |(x, z), (p, _)| (x ^ p.x, z ^ p.z))
}

/// Resolve an absorbed slot and shorten traversed paths without changing the
/// absorbed key set (its iteration order is also used to recycle slots).
fn current_region(mut id: RegionId, absorbed: &mut FxHashMap<RegionId, RegionId>) -> RegionId {
    while let Some(&parent) = absorbed.get(&id) {
        if let Some(&grandparent) = absorbed.get(&parent) {
            *absorbed.get_mut(&id).expect("absorbed slot was just found") = grandparent;
            id = grandparent;
        } else {
            return parent;
        }
    }
    id
}

fn adjacent(a: SectionPos, b: SectionPos) -> bool {
    a.x.abs_diff(b.x) <= MERGE_RADIUS as u32 && a.z.abs_diff(b.z) <= MERGE_RADIUS as u32
}

/// Sufficient for at most two deletions in a previously connected region. The
/// surviving neighbours of each removed component must have a common hub, so
/// any path through that component can instead use the hub. If the check can't
/// prove this, or there was a separate connectivity request, use the full scan.
fn deletion_has_local_detour(removed: &[SectionPos], sections: &FxHashMap<SectionPos, Section>) -> bool {
    match removed {
        [] => false,
        [a, b] if !adjacent(*a, *b) => {
            component_neighbors_share_hub(&[*a], sections) && component_neighbors_share_hub(&[*b], sections)
        }
        [_, ..] if removed.len() <= 2 => component_neighbors_share_hub(removed, sections),
        _ => false,
    }
}

fn component_neighbors_share_hub(removed: &[SectionPos], sections: &FxHashMap<SectionPos, Section>) -> bool {
    let mut neighbors = [SectionPos::new(0, 0); 2 * MERGE_NEIGHBOURS];
    let mut len = 0;
    let mut previous = None;
    for &section in removed {
        for pos in section.near(MERGE_RADIUS) {
            // The component has at most two removed sections. Their overlapping
            // squares have the same occupancy, so only probe that area once.
            if !previous.is_some_and(|first| adjacent(first, pos)) && sections.contains_key(&pos) {
                neighbors[len] = pos;
                len += 1;
            }
        }
        previous = Some(section);
    }
    let live = &neighbors[..len];
    neighbors_share_hub(live)
}

fn neighbors_share_hub(live: &[SectionPos]) -> bool {
    let Some((&first, rest)) = live.split_first() else {
        return false;
    };
    let (min, max) = rest.iter().fold((first, first), |(min, max), p| {
        (
            SectionPos::new(min.x.min(p.x), min.z.min(p.z)),
            SectionPos::new(max.x.max(p.x), max.z.max(p.z)),
        )
    });
    // Distance is bounded per axis, so the two corners suffice even if
    // neither corner is occupied. The hub itself must still be occupied.
    live.iter().any(|&hub| adjacent(hub, min) && adjacent(hub, max))
}

/// Groups sections into parts where each section is within the merge radius of another one of its
/// part.
fn ordered_split_parts(parts: Vec<Vec<SectionPos>>) -> Vec<Vec<SectionPos>> {
    let mut keyed: Vec<_> = parts
        .into_iter()
        .map(|part| {
            let anchor = part
                .iter()
                .map(|pos| (pos.x, pos.z))
                .min()
                .expect("nonempty component");
            ((std::cmp::Reverse(part.len()), anchor), part)
        })
        .collect();
    keyed.sort_unstable_by_key(|(key, _)| *key);
    keyed.into_iter().map(|(_, part)| part).collect()
}

fn connected_parts(sections: impl Iterator<Item = SectionPos>) -> Vec<Vec<SectionPos>> {
    let mut left: FxHashSet<SectionPos> = sections.collect();
    let mut parts = Vec::new();
    while let Some(&start) = left.iter().next() {
        left.remove(&start);
        let mut part = vec![start];
        let mut next = 0;
        // A connected part may still have queued nodes after claiming the
        // final section. There are no neighbours left for them to discover.
        while next < part.len() && !left.is_empty() {
            let s = part[next];
            next += 1;
            for n in s.near(MERGE_RADIUS) {
                if left.remove(&n) {
                    part.push(n);
                }
            }
        }
        parts.push(part);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test contents: labelled things at sections, each holding a reference to its section.
    #[derive(Default)]
    struct Things {
        sections: Sections,
        items: Vec<(u32, SectionPos)>,
    }

    impl RegionData for Things {
        fn sections(&self) -> &Sections {
            &self.sections
        }

        fn sections_mut(&mut self) -> &mut Sections {
            &mut self.sections
        }

        fn absorb(&mut self, other: Self) {
            self.items.extend(other.items);
        }

        fn split_off(&mut self, part: &FxHashSet<SectionPos>, _: Option<&mut SplitPayloadTiming>) -> Self {
            let (moved, kept) = self.items.drain(..).partition(|(_, s)| part.contains(s));
            self.items = kept;
            Things {
                sections: Sections::default(),
                items: moved,
            }
        }
    }

    fn s(x: i32, z: i32) -> SectionPos {
        SectionPos::new(x, z)
    }

    /// Adds a thing to the region owning its section, or a new region.
    fn add(r: &mut Regionizer<Things>, label: u32, at: SectionPos) -> RegionId {
        let id = r.owner_of(at).unwrap_or_else(|| r.create());
        let region = r.get_mut(id).unwrap();
        region.sections.add_ref(at);
        region.items.push((label, at));
        id
    }

    fn remove(r: &mut Regionizer<Things>, label: u32) {
        for (_, region) in r.iter_mut() {
            if let Some(i) = region.items.iter().position(|(l, _)| *l == label) {
                let (_, at) = region.items.swap_remove(i);
                region.sections.remove_ref(at);
                return;
            }
        }
        panic!("no thing {label}");
    }

    fn region_of(r: &Regionizer<Things>, label: u32) -> RegionId {
        r.iter()
            .find(|(_, d)| d.items.iter().any(|(l, _)| *l == label))
            .map(|(id, _)| id)
            .unwrap()
    }

    #[test]
    fn absorbed_region_shortcuts_preserve_survivors_and_recycle_order() {
        let mut reference = FxHashMap::default();
        let mut compressed = FxHashMap::default();
        // Queue probes from earlier slots while their surviving slot also keeps merging.
        for start in 1..=64 {
            reference.insert(start, start + 1);
            compressed.insert(start, start + 1);
            for origin in [start / 2, 1, start, 0, start + 1] {
                let mut expected = origin;
                while let Some(&next) = reference.get(&expected) {
                    expected = next;
                }
                assert_eq!(current_region(origin, &mut compressed), expected);
            }
            assert!(compressed.keys().eq(reference.keys()));
        }
        let mut id = 1;
        let mut hops = 0;
        while let Some(&next) = compressed.get(&id) {
            id = next;
            hops += 1;
        }
        assert_eq!(id, 65);
        assert!(hops < reference.len());
    }

    #[test]
    fn section_release_matches_original_lookup_and_preserves_wanted_order() {
        let coords = [
            SectionPos::new(-8, 3),
            SectionPos::new(0, 0),
            SectionPos::new(4, -5),
        ];
        for owned_mask in 0u8..8 {
            let mut original = Sections::default();
            let mut actual = Sections::default();
            for (i, &pos) in coords.iter().enumerate() {
                for sections in [&mut original, &mut actual] {
                    sections.add_ref(pos);
                    if owned_mask & (1 << i) != 0 {
                        sections.map.get_mut(&pos).unwrap().owned = true;
                    }
                    sections.add_ref(pos);
                }
            }
            for (pos, retain) in coords.map(|p| (p, false)).into_iter().chain([
                (coords[2], false),
                (coords[0], false),
                (coords[1], false),
                (coords[0], true),
                (coords[2], true),
                (coords[2], false),
            ]) {
                if retain {
                    original.add_ref(pos);
                    actual.add_ref(pos);
                } else {
                    let sec = original.map.get_mut(&pos).unwrap();
                    sec.refs -= 1;
                    if sec.refs == 0 {
                        if sec.owned {
                            original.set_dead(pos, false, true);
                        } else {
                            original.map.remove(&pos);
                        }
                    }
                    actual.remove_ref(pos);
                }
                assert_eq!(actual.map, original.map);
                assert!(actual.map.keys().eq(original.map.keys()));
                assert_eq!(actual.dead, original.dead);
                assert_eq!(actual.dead_xor, original.dead_xor);
                assert_eq!(actual.wanted, original.wanted);
            }
        }
    }

    #[test]
    fn merged_dead_count_matches_full_recount_for_all_section_states() {
        let options = [
            Section { refs: 0, owned: true },
            Section { refs: 2, owned: true },
            Section {
                refs: 3,
                owned: false,
            },
        ];
        let pos = s(0, 0);
        let unrelated = s(2, 0);
        for before in std::iter::once(None).chain(options.into_iter().map(Some)) {
            for incoming in options {
                let mut sections = Sections::default();
                sections.map.insert(unrelated, options[0]);
                if let Some(before) = before {
                    sections.map.insert(pos, before);
                }
                sections.dead = sections.map.values().filter(|sec| sec.is_dead()).count();
                sections.dead_xor = dead_section_xor(&sections.map);
                sections.merge_section(pos, incoming);
                assert_eq!(
                    sections.map.get(&pos),
                    Some(&before.map_or(incoming, |prior| Section {
                        refs: prior.refs + incoming.refs,
                        owned: prior.owned || incoming.owned,
                    }))
                );
                assert_eq!(
                    sections.dead,
                    sections.map.values().filter(|sec| sec.is_dead()).count()
                );
                assert_eq!(sections.dead_xor, dead_section_xor(&sections.map));
            }
        }
    }

    #[test]
    fn singleton_dead_key_survives_revives_merges_and_signed_coordinates() {
        let mut sections = Sections::default();
        let a = s(-31, 99);
        let b = s(0, 0);
        let c = s(17, -100);
        for pos in [a, b, c] {
            sections.merge_section(pos, Section { refs: 1, owned: true });
            sections.remove_ref(pos);
        }
        assert_eq!(sections.dead, 3);
        assert!(sections.remove_single_dead().is_none());
        sections.add_ref(a);
        sections.merge_section(
            c,
            Section {
                refs: 8,
                owned: false,
            },
        );
        assert_eq!(sections.dead, 1);
        assert_eq!(sections.remove_single_dead(), Some(b)); // zero XOR is a valid key
        assert!(sections.owns(a) && sections.owns(c));
        assert_eq!(sections.dead, 0);
        sections.remove_ref(a);
        assert_eq!(sections.remove_single_dead(), Some(a));
        assert_eq!(sections.dead_xor, (0, 0));
    }

    #[test]
    fn taking_a_dead_foreign_section_revives_it_without_a_second_prune() {
        let mut r = Regionizer::<Things>::new(false);
        for i in 0..10 {
            add(&mut r, i, s(i as i32, 0));
        }
        add(&mut r, 20, s(20, 0));
        r.resolve(1);
        remove(&mut r, 0);
        r.resolve(2);
        let stale_owner = r.owner_of(s(0, 0)).expect("dead below the prune threshold");
        assert_eq!(r.get(stale_owner).unwrap().sections.dead, 1);
        let distant = region_of(&r, 20);
        let data = r.get_mut(distant).unwrap();
        data.sections.add_ref(s(0, 0));
        data.items.push((21, s(0, 0)));
        r.resolve(3);
        r.check();
        assert_eq!(r.owner_of(s(0, 0)), Some(stale_owner));
        assert_eq!(r.get(stale_owner).unwrap().sections.dead, 0);
        assert_eq!(region_of(&r, 21), stale_owner);
        assert_ne!(region_of(&r, 20), stale_owner);
    }

    #[test]
    fn local_hub_bounds_match_pairwise_check_on_all_small_neighborhoods() {
        let grid: Vec<_> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| s(x, z))).collect();
        for mask in 0..(1 << grid.len()) {
            let mut candidates: Vec<_> = grid
                .iter()
                .enumerate()
                .filter_map(|(i, &pos)| (mask & (1 << i) != 0).then_some(pos))
                .collect();
            if let Some(&first) = candidates.first() {
                candidates.push(first);
            }
            let expected = candidates
                .iter()
                .any(|&hub| candidates.iter().all(|&other| adjacent(hub, other)));
            assert_eq!(neighbors_share_hub(&candidates), expected, "mask {mask:09b}");
        }
        let extremes = [s(i32::MIN, 0), s(i32::MAX, 0)];
        assert!(!neighbors_share_hub(&extremes));
    }

    #[test]
    fn singleton_region_matches_full_component_scan_before_and_after_prune() {
        let origin = s(0, 0);
        let neighbor = s(1, 0);
        let mut r = Regionizer::<Things>::new(false);
        let region = add(&mut r, 1, origin);
        for (tick, expected_dead) in [(1, 0), (3, 1)] {
            if expected_dead != 0 {
                let owner = r.get_mut(region).unwrap();
                owner.sections.add_ref(neighbor);
                owner.items.push((2, neighbor));
                r.resolve(tick - 1);
                remove(&mut r, 2);
            }
            let sections = &r.get(region).unwrap().sections;
            assert_eq!(sections.dead, expected_dead);
            assert_eq!(
                connected_parts(sections.map.iter().filter(|(_, s)| !s.is_dead()).map(|(&p, _)| p)),
                vec![vec![origin]]
            );
            let mut timing = ResolverTiming::default();
            assert!(r.resolve_timed(tick, Some(&mut timing)).is_empty());
            assert_eq!((timing.checks, timing.splits), (1, 0));
            let sections = &r.get(region).unwrap().sections;
            assert_eq!((sections.checked, sections.dead), (tick, 0));
            assert!(!sections.check_connectivity);
            assert_eq!(r.owner.len(), 1);
            assert_eq!(r.owner.get(&origin), Some(&region));
            assert_eq!(region_of(&r, 1), region);
            r.check();
        }
    }

    #[test]
    fn assignment_scratch_matches_fresh_buffer_and_drops_large_allocations() {
        let run = |reuse: bool| {
            let mut r = Regionizer::<Things>::new(false);
            let mut trace = Vec::new();
            for tick in 1..=12 {
                if tick >= 3 {
                    remove(&mut r, (tick - 2) as u32);
                }
                add(&mut r, tick as u32, s((tick % 4) as i32, 0));
                if !reuse {
                    r.assignment_work = Vec::new();
                }
                let mut timing = ResolverTiming::default();
                let changed = r.resolve_timed(tick, Some(&mut timing));
                assert!(r.assignment_work.is_empty());
                assert!(r.assignment_work.capacity() > 0);
                assert!(r.assignment_work.capacity() <= RETAINED_ASSIGNMENTS);
                r.check();
                trace.push((
                    changed,
                    r.free.clone(),
                    r.owner.clone(),
                    r.iter().map(|(id, d)| (id, d.items.clone())).collect::<Vec<_>>(),
                    timing.wanted_entries,
                ));
            }
            trace
        };
        assert_eq!(run(true), run(false));

        let mut large = Regionizer::<Things>::new(true);
        for i in 0..=RETAINED_ASSIGNMENTS {
            add(&mut large, i as u32, s(i as i32, 0));
        }
        large.resolve(1);
        assert!(large.assignment_work.is_empty());
        assert_eq!(large.assignment_work.capacity(), 0);
        assert_eq!(large.owner.len(), RETAINED_ASSIGNMENTS + 1);
    }

    #[test]
    fn resolver_telemetry_preserves_split_and_merge_order() {
        let mut outcomes = Vec::new();
        for measured in [false, true] {
            let mut r = Regionizer::<Things>::new(false);
            add(&mut r, 1, s(0, 0));
            add(&mut r, 2, s(10, 0));
            r.resolve(1);
            let source = region_of(&r, 1);
            let region = r.get_mut(source).unwrap();
            region.sections.add_ref(s(10, 0));
            region.items.push((3, s(10, 0)));

            let mut timing = ResolverTiming::default();
            let changed = r.resolve_timed(2, measured.then_some(&mut timing));
            r.check();
            outcomes.push((
                changed,
                r.owner.clone(),
                r.iter().map(|(id, d)| (id, d.items.clone())).collect::<Vec<_>>(),
            ));
            if measured {
                assert_eq!((timing.wanted_entries, timing.merges, timing.splits), (1, 1, 1));
                assert_eq!(timing.checks, 1);
                assert!(timing.absorb_contents <= timing.merge && timing.merge <= timing.assignment);
                assert!(timing.split_contents <= timing.split && timing.split <= timing.connectivity);
            } else {
                assert_eq!(
                    (timing.wanted_entries, timing.merges, timing.checks, timing.splits),
                    (0, 0, 0, 0)
                );
            }
        }
        assert_eq!(outcomes[0], outcomes[1]);
    }

    #[test]
    fn component_walk_stops_after_last_claim_without_changing_breadth_first_order() {
        let before = |sections: &[SectionPos]| {
            let mut left: FxHashSet<_> = sections.iter().copied().collect();
            let mut parts = Vec::new();
            while let Some(&seed) = left.iter().next() {
                left.remove(&seed);
                let mut part = vec![seed];
                let mut next = 0;
                while next < part.len() {
                    let pos = part[next];
                    next += 1;
                    part.extend(pos.near(MERGE_RADIUS).filter(|p| left.remove(p)));
                }
                parts.push(part);
            }
            parts
        };
        let pool = [
            s(-2, -1),
            s(-1, -1),
            s(-1, 0),
            s(0, -1),
            s(0, 0),
            s(2, 1),
            s(3, 0),
            s(3, 2),
            s(4, 1),
            s(i32::MIN, 0),
            s(i32::MIN + 1, 1),
            s(i32::MAX, 0),
        ];
        for mask in 0..(1 << pool.len()) {
            let mut sections: Vec<_> = pool
                .iter()
                .enumerate()
                .filter_map(|(i, &p)| (mask & (1 << i) != 0).then_some(p))
                .collect();
            for _ in 0..2 {
                assert_eq!(
                    connected_parts(sections.iter().copied()),
                    before(&sections),
                    "mask={mask:012b}"
                );
                sections.reverse();
            }
        }
        let dense: Vec<_> = (-8..=8).flat_map(|x| (-8..=8).map(move |z| s(x, z))).collect();
        assert_eq!(connected_parts(dense.iter().copied()), before(&dense));
    }

    #[test]
    fn disjoint_claim_bands_match_ordered_filter_on_both_axes() {
        let rect = |x0, x1, z0, z1| SectionRect {
            min: s(x0, z0),
            max: s(x1, z1),
        };
        let center = rect(-64, 64, -1, 1);
        for other in [
            rect(-70, 30, -5, -2),
            rect(-30, 70, 2, 5),
            rect(-70, -65, -1, 1),
            rect(65, 70, -1, 1),
            rect(-70, 30, -5, -1),
            rect(64, 70, 1, 5),
        ] {
            for (a, b) in [(center, other), (other, center)] {
                assert!(a.difference(b).eq(a.iter().filter(|point| !b.contains(*point))));
            }
        }
        let edge = rect(i32::MAX - 2, i32::MAX, i32::MIN, i32::MIN + 1);
        let other = rect(i32::MAX, i32::MAX, i32::MIN + 2, i32::MIN + 2);
        assert!(edge.difference(other).eq(edge.iter()));
    }

    #[test]
    fn rectangular_claim_difference_matches_filter_in_exact_order() {
        let cases: Vec<SectionRect> = (-2..=2)
            .flat_map(|x| {
                (-2..=2).flat_map(move |z| {
                    (0..=2).flat_map(move |w| {
                        (0..=2).map(move |h| SectionRect {
                            min: s(x, z),
                            max: s(x + w, z + h),
                        })
                    })
                })
            })
            .collect();
        for &a in &cases {
            for &b in &cases {
                assert!(a.difference(b).eq(a.iter().filter(|pos| !b.contains(*pos))));
            }
        }
        let edge = SectionRect {
            min: s(i32::MAX - 1, i32::MIN),
            max: s(i32::MAX, i32::MIN + 1),
        };
        let corner = SectionRect {
            min: s(i32::MAX, i32::MIN),
            max: s(i32::MAX, i32::MIN),
        };
        assert!(
            edge.difference(corner)
                .eq(edge.iter().filter(|pos| !corner.contains(*pos)))
        );
    }

    #[test]
    fn rectangular_claim_clips_signed_chunk_edges_before_section_conversion() {
        let coords = [i32::MIN, i32::MIN + 1, -1, 0, i32::MAX - 1, i32::MAX];
        for x in coords {
            for z in coords {
                let center = ChunkPos::new(x, z);
                for radius in [-1, 0, 1, 2, 8] {
                    let actual: Vec<_> = SectionRect::around(center, radius).iter().collect();
                    let mut expected = Vec::new();
                    let r = i64::from(radius.max(0));
                    for cx in i64::from(x) - r..=i64::from(x) + r {
                        for cz in i64::from(z) - r..=i64::from(z) + r {
                            if let (Ok(cx), Ok(cz)) = (i32::try_from(cx), i32::try_from(cz)) {
                                expected.push(SectionPos::of(ChunkPos::new(cx, cz)));
                            }
                        }
                    }
                    expected.sort_unstable_by_key(|s| (s.x, s.z));
                    expected.dedup();
                    assert_eq!(actual, expected, "center=({x}, {z}) radius={radius}");
                }
            }
        }
        let huge = SectionRect::around(ChunkPos::new(i32::MAX, i32::MIN), i32::MAX);
        assert_eq!(huge.min, SectionPos::of(ChunkPos::new(0, i32::MIN)));
        assert_eq!(huge.max, SectionPos::of(ChunkPos::new(i32::MAX, -1)));
    }

    #[test]
    fn equal_split_components_keep_stable_owner_across_insertion_orders() {
        let sections = [s(-10, 0), s(-9, 0), s(9, 0), s(10, 0), s(0, 3)];
        for order in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [1, 4, 3, 0, 2]] {
            let mut r = Regionizer::<Things>::new(false);
            let id = r.create();
            for i in order {
                r.get_mut(id).unwrap().sections_mut().add_ref(sections[i]);
            }
            assert_eq!(r.resolve(1), vec![id, id + 1, id + 2]);
            r.check();
            assert_eq!(r.owner_of(sections[0]), Some(id));
            assert_eq!(r.owner_of(sections[1]), Some(id));
            assert_eq!(r.owner_of(sections[2]), Some(id + 1));
            assert_eq!(r.owner_of(sections[3]), Some(id + 1));
            assert_eq!(r.owner_of(sections[4]), Some(id + 2));
        }
    }

    #[test]
    fn sections_of_chunks() {
        assert_eq!(SectionPos::of(ChunkPos::new(0, 7)), s(0, 0));
        assert_eq!(SectionPos::of(ChunkPos::new(8, -1)), s(1, -1));
        assert_eq!(SectionPos::of(ChunkPos::new(-8, -9)), s(-1, -2));
        let rect = SectionRect::around(ChunkPos::new(0, 0), 10);
        assert_eq!(rect.iter().count(), 16);
        assert!(rect.contains(s(-2, 1)) && !rect.contains(s(2, 0)));
        assert_eq!(SectionRect::around(ChunkPos::new(3, 3), 2).iter().count(), 1);
    }

    #[test]
    fn far_things_get_their_own_regions_and_near_ones_merge() {
        let mut r = Regionizer::<Things>::new(false);
        add(&mut r, 1, s(0, 0));
        add(&mut r, 2, s(10, 0));
        r.resolve(1);
        r.check();
        assert_eq!(r.len(), 2);
        assert_ne!(region_of(&r, 1), region_of(&r, 2));
        // Within the merge radius of the first: joins its region.
        add(&mut r, 3, s(1, 1));
        r.resolve(2);
        r.check();
        assert_eq!(region_of(&r, 1), region_of(&r, 3));
        // A thing between them (radius 1 reaches both neighbours) merges everything.
        add(&mut r, 4, s(2, 0));
        add(&mut r, 5, s(4, 0));
        add(&mut r, 6, s(6, 0));
        add(&mut r, 7, s(8, 0));
        add(&mut r, 8, s(3, 0));
        add(&mut r, 9, s(5, 0));
        add(&mut r, 10, s(7, 0));
        add(&mut r, 11, s(9, 0));
        let changed = r.resolve(3);
        r.check();
        assert_eq!(r.len(), 1);
        assert!(!changed.is_empty());
        let (_, all) = r.iter().next().unwrap();
        assert_eq!(all.items.len(), 11);
    }

    #[test]
    fn regions_split_when_the_bridge_goes() {
        let mut r = Regionizer::<Things>::new(false);
        for (label, x) in [(1, 0), (2, 1), (3, 2), (4, 3), (5, 4)] {
            add(&mut r, label, s(x, 0));
        }
        r.resolve(1);
        r.check();
        assert_eq!(r.len(), 1);
        // Removing the middle leaves sections 0..=1 and 3..=4, two apart: a split.
        remove(&mut r, 3);
        r.resolve(2);
        assert_eq!(
            r.len(),
            1,
            "one dead section out of five waits for the periodic check"
        );
        let changed = r.resolve(2 + CHECK_INTERVAL_TICKS);
        r.check();
        assert_eq!(r.len(), 2);
        assert_eq!(changed.len(), 2);
        assert_eq!(region_of(&r, 1), region_of(&r, 2));
        assert_eq!(region_of(&r, 4), region_of(&r, 5));
        assert_ne!(region_of(&r, 1), region_of(&r, 4));
        // Empty regions go away.
        remove(&mut r, 4);
        remove(&mut r, 5);
        r.resolve(3 + CHECK_INTERVAL_TICKS);
        r.check();
        assert_eq!(r.len(), 1);
        assert_eq!(r.owner_of(s(3, 0)), None);
    }

    #[test]
    fn splits_new_distant_claim_even_when_every_old_section_is_live() {
        let mut r = Regionizer::<Things>::new(false);
        let id = add(&mut r, 1, s(0, 0));
        r.resolve(1);
        let data = r.get_mut(id).unwrap();
        data.sections.add_ref(s(10, -5));
        data.items.push((2, s(10, -5)));
        let changed = r.resolve(2);
        assert_eq!(changed.len(), 2);
        assert_ne!(region_of(&r, 1), region_of(&r, 2));
        r.check();
    }

    #[test]
    fn distant_claim_into_another_region_does_not_glue_two_live_groups() {
        let mut r = Regionizer::<Things>::new(false);
        add(&mut r, 1, s(0, 0));
        add(&mut r, 2, s(10, 0));
        r.resolve(1);
        let source = region_of(&r, 1);
        let old_region = r.get_mut(source).unwrap();
        old_region.sections.add_ref(s(10, 0));
        old_region.items.push((3, s(10, 0)));
        r.resolve(2);
        r.check();
        assert_eq!(r.len(), 2);
        assert_ne!(region_of(&r, 1), region_of(&r, 3));
        assert_eq!(region_of(&r, 2), region_of(&r, 3));
    }

    #[test]
    fn section_neighbors_preserve_order_without_overflow_at_signed_edges() {
        for center in [s(0, 0), s(-10, 4), s(i32::MIN, i32::MAX), s(i32::MAX, i32::MIN)] {
            for radius in 0..=2 {
                let x = i64::from(center.x);
                let z = i64::from(center.z);
                let radius64 = i64::from(radius);
                let coordinate_bounds = i64::from(i32::MIN)..=i64::from(i32::MAX);
                let expected: Vec<_> = (x - radius64..=x + radius64)
                    .flat_map(|x| (z - radius64..=z + radius64).map(move |z| (x, z)))
                    .filter(|(x, z)| coordinate_bounds.contains(x) && coordinate_bounds.contains(z))
                    .map(|(x, z)| s(x as i32, z as i32))
                    .collect();
                assert_eq!(center.near(radius).collect::<Vec<_>>(), expected);
            }
        }
        let split = connected_parts([s(i32::MIN, 0), s(i32::MAX, 0)].into_iter());
        assert_eq!(
            split.len(),
            2,
            "opposite signed edges must not wrap into one region"
        );
        assert!(split.iter().all(|part| part.len() == 1));
    }

    #[test]
    fn overlapping_removed_neighborhoods_match_duplicated_hub_oracle() {
        for (x, z) in [(0, 0), (i32::MIN + 1, i32::MAX - 1)] {
            for (dx, dz) in [(1, 0), (-1, 0), (1, -1), (-1, 1)] {
                let first = SectionPos::new(x, z);
                let second = SectionPos::new(x + dx, z + dz);
                let mut possible: Vec<_> = first
                    .near(MERGE_RADIUS)
                    .chain(second.near(MERGE_RADIUS))
                    .filter(|&p| p != first && p != second)
                    .collect();
                possible.sort_unstable_by_key(|p| (p.x, p.z));
                possible.dedup();

                for mask in 0..(1usize << possible.len()) {
                    let map: FxHashMap<_, _> = possible
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask & (1 << i) != 0)
                        .map(|(_, &p)| (p, Section { refs: 1, owned: true }))
                        .collect();
                    let duplicated: Vec<_> = first
                        .near(MERGE_RADIUS)
                        .chain(second.near(MERGE_RADIUS))
                        .filter(|p| map.contains_key(p))
                        .collect();
                    let expected = duplicated
                        .iter()
                        .any(|&hub| duplicated.iter().all(|&p| adjacent(hub, p)));
                    assert_eq!(component_neighbors_share_hub(&[first, second], &map), expected);
                    assert_eq!(component_neighbors_share_hub(&[second, first], &map), expected);
                }
            }
        }
    }

    #[test]
    fn local_deletion_shortcut_implies_connected_survivors_exhaustively() {
        let lattice: Vec<_> = (-1..=1).flat_map(|x| (-1..=1).map(move |z| s(x, z))).collect();
        let mut proven = [0; 2];
        for occupied in 1usize..(1 << lattice.len()) {
            let initial: Vec<_> = lattice
                .iter()
                .enumerate()
                .filter_map(|(i, &pos)| ((occupied >> i) & 1 != 0).then_some(pos))
                .collect();
            if connected_parts(initial.iter().copied()).len() != 1 {
                continue;
            }
            for first in 0..initial.len() {
                for second in first..initial.len() {
                    let removed = [initial[first], initial[second]];
                    let removed = &removed[..if first == second { 1 } else { 2 }];
                    let remaining: FxHashMap<_, _> = initial
                        .iter()
                        .filter(|pos| !removed.contains(pos))
                        .map(|&pos| (pos, Section { refs: 1, owned: true }))
                        .collect();
                    if deletion_has_local_detour(removed, &remaining) {
                        proven[removed.len() - 1] += 1;
                        assert_eq!(
                            connected_parts(remaining.keys().copied()).len(),
                            1,
                            "shortcut accepted disconnected field {initial:?} after {removed:?}"
                        );
                    }
                }
            }
        }
        assert!(proven.into_iter().all(|count| count > 0));
    }

    #[test]
    fn single_pruned_section_uses_local_hub_without_hiding_real_splits() {
        let center = s(0, 0);
        let positions: Vec<_> = center.near(MERGE_RADIUS).filter(|&p| p != center).collect();
        for mask in 0..1 << positions.len() {
            let map: FxHashMap<_, _> = positions
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, &p)| (p, Section { refs: 1, owned: true }))
                .collect();
            if deletion_has_local_detour(&[center], &map) {
                assert_eq!(connected_parts(map.keys().copied()).len(), 1);
            }
        }
        let mut r = Regionizer::<Things>::new(false);
        for label in 0..10 {
            add(&mut r, label, s(label as i32, 0));
        }
        r.resolve(1);
        remove(&mut r, 9);
        assert!(r.resolve(1 + CHECK_INTERVAL_TICKS).is_empty());
        assert_eq!(r.owner_of(s(9, 0)), None);
        remove(&mut r, 4);
        assert_eq!(r.resolve(1 + 2 * CHECK_INTERVAL_TICKS).len(), 2);
        r.check();
        assert_ne!(region_of(&r, 3), region_of(&r, 5));
    }

    #[test]
    fn two_removed_sections_need_a_detour_for_each_removed_component() {
        let dropped = [s(0, 0), s(1, 0)];
        let around: Vec<_> = dropped
            .iter()
            .flat_map(|&p| p.near(MERGE_RADIUS))
            .filter(|p| !dropped.contains(p))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let live = Section { refs: 1, owned: true };
        for mask in 0..1 << around.len() {
            let map: FxHashMap<_, _> = around
                .iter()
                .enumerate()
                .filter(|(index, _)| mask & (1 << index) != 0)
                .map(|(_, &p)| (p, live))
                .collect();
            if deletion_has_local_detour(&dropped, &map) {
                assert_eq!(connected_parts(map.keys().copied()).len(), 1);
            }
        }
        let bridge = FxHashMap::from_iter([(s(-1, 0), live), (s(2, 0), live)]);
        assert!(!deletion_has_local_detour(&dropped, &bridge));

        let mut r = Regionizer::<Things>::new(false);
        for label in 0..10 {
            add(&mut r, label, s(label as i32, 0));
        }
        r.resolve(1);
        remove(&mut r, 0);
        remove(&mut r, 9);
        assert!(r.resolve(1 + CHECK_INTERVAL_TICKS).is_empty());
        remove(&mut r, 4);
        remove(&mut r, 5);
        assert_eq!(r.resolve(1 + 2 * CHECK_INTERVAL_TICKS).len(), 2);
        r.check();
        assert_ne!(region_of(&r, 3), region_of(&r, 6));
    }

    #[test]
    fn dead_sections_wait_for_the_threshold() {
        let mut r = Regionizer::<Things>::new(false);
        for label in 0..10 {
            add(&mut r, label, s(label as i32, 0));
        }
        r.resolve(1);
        // One dead section of ten: kept (still owned) until the periodic check.
        remove(&mut r, 9);
        r.resolve(2);
        r.check();
        assert!(r.owner_of(s(9, 0)).is_some());
        // Needed again before it was dropped: no reassignment needed.
        add(&mut r, 9, s(9, 0));
        r.resolve(3);
        r.check();
        remove(&mut r, 9);
        r.resolve(4);
        assert!(r.owner_of(s(9, 0)).is_some());
        r.resolve(4 + CHECK_INTERVAL_TICKS);
        r.check();
        assert_eq!(r.owner_of(s(9, 0)), None);
    }

    #[test]
    fn needed_and_released_in_one_tick() {
        let mut r = Regionizer::<Things>::new(false);
        add(&mut r, 1, s(0, 0));
        let id = r.owner_of(s(0, 0)).unwrap_or_else(|| region_of(&r, 1));
        r.get_mut(id).unwrap().sections.add_ref(s(5, 5));
        r.get_mut(id).unwrap().sections.remove_ref(s(5, 5));
        r.resolve(1);
        r.check();
        assert_eq!(r.owner_of(s(5, 5)), None);
        assert!(r.owner_of(s(0, 0)).is_some());
    }

    #[test]
    fn cancelled_first_claim_reclaims_region_slot_at_resolve() {
        for single in [false, true] {
            let mut r = Regionizer::<Things>::new(single);
            let section = s(-8, 3);
            let id = add(&mut r, 1, section);
            remove(&mut r, 1);
            assert!(r.get(id).is_some());
            assert!(r.resolve(1).is_empty());
            assert!(r.get(id).is_none());
            assert_eq!(r.owner_of(section), None);
            assert_eq!(r.len(), 0);

            let destination = s(19, -4);
            assert_eq!(add(&mut r, 2, destination), id);
            r.resolve(2);
            r.check();
            assert_eq!(r.owner_of(destination), Some(id));
            assert_eq!(r.owner_of(section), None);
        }
    }

    #[test]
    fn live_region_count_tracks_vacant_slots_after_churn_merge_and_split() {
        let mut r = Regionizer::<Things>::new(false);
        for label in 0..256 {
            add(&mut r, label, s(label as i32 * 4, 0));
        }
        r.resolve(1);
        assert_eq!(r.len(), 256);
        r.check();
        for label in 1..256 {
            remove(&mut r, label);
        }
        r.resolve(2);
        r.check();
        assert_eq!((r.slots.len(), r.free.len(), r.len()), (256, 255, 1));
        add(&mut r, 256, s(1, 0));
        assert_eq!(r.len(), 2);
        r.resolve(3);
        r.check();
        assert_eq!(r.len(), 1);
        let owner = r.owner_of(s(0, 0)).unwrap();
        r.get_mut(owner).unwrap().sections_mut().add_ref(s(-9, 0));
        r.resolve(4);
        r.check();
        assert_eq!((r.slots.len(), r.free.len(), r.len()), (256, 254, 2));
    }

    #[test]
    fn single_mode_keeps_one_region() {
        let mut r = Regionizer::<Things>::new(true);
        add(&mut r, 1, s(0, 0));
        add(&mut r, 2, s(100, 100));
        r.resolve(1);
        r.check();
        assert_eq!(r.len(), 1);
        remove(&mut r, 1);
        r.resolve(1000);
        r.check();
        assert_eq!(r.len(), 1);
        assert_eq!(region_of(&r, 2), r.owner_of(s(100, 100)).unwrap());
    }

    #[test]
    fn random_changes_keep_the_bookkeeping_right() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut r = Regionizer::<Things>::new(false);
        let mut alive: Vec<u32> = Vec::new();
        let mut label = 0;
        for tick in 1..3000 {
            for _ in 0..next(4) {
                if alive.len() > 5 && next(2) == 0 {
                    let i = next(alive.len() as u64) as usize;
                    remove(&mut r, alive.swap_remove(i));
                } else {
                    label += 1;
                    let at = s(next(40) as i32 - 20, next(40) as i32 - 20);
                    add(&mut r, label, at);
                    alive.push(label);
                }
            }
            r.resolve(tick);
            r.check();
            // Every thing is in the region that owns its section.
            for (id, region) in r.iter() {
                for (_, at) in &region.items {
                    assert_eq!(r.owner_of(*at), Some(id));
                }
            }
        }
        let things: usize = r.iter().map(|(_, d)| d.items.len()).sum();
        assert_eq!(things, alive.len());
    }
}
