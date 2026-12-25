//! A world (dimension): its server-wide state ([`WorldInfo`]: time, spawn point, generator) and the
//! chunks of one region ([`Chunks`]).
//!
//! Chunks are kept as `Arc<Chunk>` snapshots: sending a chunk hands the snapshot to network
//! threads, which encode and compress it once per protocol version; a later change copies the chunk only if a send is still in flight.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU64;
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicU64, Ordering},
};

use morecore_data::BlockState;
use morecore_types::{BlockPos, ChunkPos, Dimension, ProtocolVersion};
use morecore_world::{Chunk, FlatGenerator, FlatSettings, StateInfo, block_light, palette::View};
use rustc_hash::{FxHashMap, FxHashSet};

use super::block::{BlockGetter, ItemBlock, PlaceContext, place};
use super::world_disk::{PreparedChestAdoption, StoredChunk};

use crate::net::outbound::ChunkFrames;
use crate::plugin_block_view::{BlockView, ViewStamp};

pub const OVERWORLD_MIN_Y: i32 = Dimension::Overworld.min_y();
pub const OVERWORLD_HEIGHT: u32 = Dimension::Overworld.height();
/// Clean chunks nobody sees are dropped after this many ticks; their next load starts at disk.
const UNLOAD_DELAY_TICKS: u64 = 20 * 30;

/// What the whole server shares about a world. Regions read it during their tick; only the global
/// phase between region ticks changes it (TZ MT-11).
pub struct WorldInfo {
    pub name: &'static str,
    pub dimension: Dimension,
    generator: Arc<FlatGenerator>,
    flat_sky_exact: bool,
    /// Ticks since the world was created.
    pub age: i64,
    pub day_time: i64,
    pub(super) daylight_clock_epoch: u64,
    /// Exact saved generation seed, if known. The volatile flat generator has no seed.
    pub seed: Option<i64>,
    pub spawn: BlockPos,
    pub spawn_rotation: [f32; 2],
    pub(super) piston_budget: super::block::pulse_budget::PulseBudget,
    pub(super) observer_lamp_budget: super::block::pulse_budget::PulseBudget,
    pub(super) observer_budget: super::block::pulse_budget::PulseBudget,
    pub(super) daylight_budget: super::daylight_watches::DaylightBudget,
}

impl WorldInfo {
    pub fn flat_overworld(settings: FlatSettings) -> Self {
        Self::flat(Dimension::Overworld, settings)
    }

    pub fn flat(dimension: Dimension, settings: FlatSettings) -> Self {
        let spawn = BlockPos::new(0, settings.surface_y(), 0);
        // The default flat template stays on the cheap path. Partial filters or faces can
        // need diffusion, especially next to a later terrain edit.
        let flat_sky_exact = !dimension.has_skylight()
            || settings.layers.iter().all(|l| {
                let info = StateInfo::of(l.block.0);
                info.light_filter() == 15 || (info.light_filter() == 0 && info.light_shape() == 0)
            });
        Self {
            name: dimension.key(),
            dimension,
            generator: Arc::new(FlatGenerator::new_in_dimension(
                settings,
                dimension.min_y(),
                dimension.height(),
                dimension,
            )),
            flat_sky_exact,
            age: 0,
            day_time: 6000,
            daylight_clock_epoch: 0,
            seed: None,
            spawn,
            spawn_rotation: [0.0; 2],
            observer_budget: Default::default(),
            daylight_budget: Default::default(),
            observer_lamp_budget: Default::default(),
            piston_budget: Default::default(),
        }
    }

    pub(super) fn set_day_time_command(&mut self, is_add: bool, value: i64) {
        self.daylight_clock_epoch = self
            .daylight_clock_epoch
            .checked_add(1)
            .expect("daylight clock epoch never wraps");
        self.day_time = if is_add {
            self.day_time.saturating_add(value)
        } else {
            value
        };
    }

    pub(super) fn flat_generator(&self) -> Arc<FlatGenerator> {
        Arc::clone(&self.generator)
    }

    pub(super) fn default_biome(&self) -> u16 {
        self.generator.settings().biome
    }

    /// The lowest block y of the world.
    pub fn min_y(&self) -> i32 {
        self.dimension.min_y()
    }

    /// The highest block y of the world.
    pub fn max_y(&self) -> i32 {
        self.dimension.min_y() + self.dimension.height() as i32 - 1
    }
}

/// A queued write is valid only for this holder incarnation and this particular attempt.
/// A later edit to that holder has a greater revision but can still incorporate this write's
/// new on-disk baseline.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChunkSaveToken {
    pub pos: ChunkPos,
    holder: u64,
    revision: u64,
    attempt: u64,
}

pub struct ChunkSave {
    pub token: ChunkSaveToken,
    pub stored: StoredChunk,
}

fn next_stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let mut stamp = NEXT.load(Ordering::Relaxed);
    loop {
        let next = stamp.checked_add(1).expect("chunk save stamps never wrap");
        match NEXT.compare_exchange_weak(stamp, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return stamp,
            Err(actual) => stamp = actual,
        }
    }
}

// The portal's X/Z axis variants are consecutive in the canonical block-state table.
static NETHER_PORTAL_STATES: LazyLock<std::ops::Range<u16>> = LazyLock::new(|| {
    let block = BlockState::default_of("nether_portal")
        .expect("canonical portal state")
        .block();
    block.first_state..block.first_state + block.state_count()
});

fn index_nether_portals(chunk: &Chunk) -> FxHashSet<BlockPos> {
    let mut portals = FxHashSet::default();
    let pos = chunk.pos();
    let (Some(base_x), Some(base_z)) = (pos.x.checked_mul(16), pos.z.checked_mul(16)) else {
        return portals;
    };
    for (i, section) in chunk.sections().iter().enumerate() {
        let may_contain_portal = match section.blocks().view() {
            View::Single(state) => NETHER_PORTAL_STATES.contains(&state),
            View::Packed { palette, .. } => palette.iter().any(|s| NETHER_PORTAL_STATES.contains(s)),
            View::Direct(states) => states.iter().any(|s| NETHER_PORTAL_STATES.contains(s)),
        };
        if !may_contain_portal {
            continue;
        }
        let base_y = chunk.min_y() + i as i32 * 16;
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    if NETHER_PORTAL_STATES.contains(&section.block(x, y, z)) {
                        portals.insert(BlockPos::new(
                            base_x + x as i32,
                            base_y + y as i32,
                            base_z + z as i32,
                        ));
                    }
                }
            }
        }
    }
    portals
}

fn has_safe_portal_exit(chunk: &Chunk, pos: BlockPos) -> bool {
    if pos.y <= chunk.min_y() || pos.y >= chunk.min_y() + chunk.height() as i32 - 1 {
        return false;
    }
    let (x, z) = (pos.x & 15, pos.z & 15);
    let head = chunk.block(x, pos.y + 1, z);
    if !head.is_air() && !NETHER_PORTAL_STATES.contains(&head.0) {
        return false;
    }
    let support = chunk.block(x, pos.y - 1, z);
    let info = StateInfo::of(support.0);
    // Conservative full-cube approximation: ordinary obsidian and stone work, but not
    // partial blocks, fluidlogged blocks, or a hot magma floor.
    info.blocks_motion()
        && !info.has_fluid()
        && info.light_filter() == 15
        && support.block().name != "magma_block"
}

/// Owned by one scheduled obligation; move with its region, never clone.
#[derive(Debug)]
pub(super) struct SimulationPin {
    pos: ChunkPos,
    incarnation: u64,
    bit: u64,
}

struct ChunkHolder {
    // Lives and moves with the holder, not its region or a section id.
    #[cfg(test)]
    lamp_cells: Option<Box<super::daylight_watches::lamp_cells::Lamps>>,
    furnace_heat: super::furnace::FurnaceHeatCache,
    stored: StoredChunk,
    placeholder: bool,
    nether_portals: FxHashSet<BlockPos>,
    frames: Option<Arc<ChunkFrames>>,
    viewers: u32,
    simulation_pins: u64,
    unused_since: u64,
    incarnation: u64,
    revision: u64,
    saved_revision: u64,
    pending: Option<ChunkSaveToken>,
    ready_since: Option<NonZeroU64>,
    may_emit: bool,
    has_block_light: bool,
    sky_nonflat: bool,
    sky_relit: bool,
}

impl ChunkHolder {
    fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }
    // Only the retained inline template qualifies. A generated holder can look
    // clean before its first persistent revision.
    fn has_clean_chest_checkpoint(&self) -> bool {
        !self.placeholder
            && !self.is_dirty()
            && self.pending.is_none()
            && self.stored.retained_checkpoint_available()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct TerrainStamp(u64, u64);

#[derive(Clone, Copy)]
pub(super) struct LightStatus {
    pub stamp: TerrainStamp,
    pub emits: bool,
    pub block_lit: bool,
    /// Nonuniform/unknown terrain that may alter neighboring sky patches.
    pub has_skylight: bool,
    pub sky_nonflat: bool,
    /// This chunk's prior sky diffusion may need clearing after a neighbor unloads.
    pub sky_relit: bool,
}

// Key order gives deterministic, bounded cursor advancement even in sparse
// worlds. There is no per-tick scan of loaded chunks or a column's blocks.
type CandidateChunkKey = (i32, i32);
type CandidateKey = (i32, i32, i32);
const TERRAIN_CANDIDATES_PER_CHUNK: usize = 256;

#[derive(Default)]
struct ChunkCandidates {
    positions: BTreeSet<CandidateKey>,
    cursor: Option<CandidateKey>,
}

impl ChunkCandidates {
    fn next(&mut self) -> Option<BlockPos> {
        let key = self
            .cursor
            .and_then(|cursor| self.positions.range((Excluded(cursor), Unbounded)).next())
            .or_else(|| self.positions.first())
            .copied()?;
        self.cursor = Some(key);
        Some(BlockPos::new(key.0, key.1, key.2))
    }
}

#[derive(Default)]
struct TerrainCandidates {
    chunks: BTreeMap<CandidateChunkKey, ChunkCandidates>,
    cursor: Option<CandidateChunkKey>,
}

impl TerrainCandidates {
    fn record(&mut self, pos: BlockPos, candidate: bool) {
        let chunk = pos.chunk();
        let key = (chunk.x, chunk.z);
        let point = (pos.x, pos.y, pos.z);
        if candidate {
            let entries = self.chunks.entry(key).or_default();
            if entries.positions.len() < TERRAIN_CANDIDATES_PER_CHUNK {
                entries.positions.insert(point);
            }
        } else if let Some(entries) = self.chunks.get_mut(&key) {
            entries.positions.remove(&point);
            if entries.positions.is_empty() {
                self.chunks.remove(&key);
            }
        }
    }

    fn next(&mut self) -> Option<BlockPos> {
        let key = self
            .cursor
            .and_then(|cursor| self.chunks.range((Excluded(cursor), Unbounded)).next())
            .or_else(|| self.chunks.first_key_value())
            .map(|(key, _)| *key)?;
        self.cursor = Some(key);
        self.chunks.get_mut(&key)?.next()
    }

    fn forget(&mut self, chunk: ChunkPos) {
        self.chunks.remove(&(chunk.x, chunk.z));
    }

    fn absorb(&mut self, other: Self) {
        self.chunks.extend(other.chunks);
    }

    fn move_chunk(&mut self, chunk: ChunkPos, to: &mut Self) {
        let key = (chunk.x, chunk.z);
        if let Some(candidates) = self.chunks.remove(&key) {
            to.chunks.insert(key, candidates);
        }
    }
}

/// Prepared only for a native oak-door placement inside one already loaded holder.
#[derive(Debug)]
#[allow(dead_code)] // Owned bridge preflight, not a gameplay caller or permit.
pub(super) struct OakDoorPreflight {
    stamp: ViewStamp,
    parts: [(BlockPos, BlockState, BlockState); 2],
}

/// Candidate terrain only. No caches, observers, or live holder are changed.
#[allow(dead_code)] // Owned bridge proposal; no installation path.
struct OakDoorProposal {
    base: ViewStamp,
    revision: u64,
    stored: StoredChunk,
}

/// Binds the exact native plan to a host-selected region and parking ticket.
#[allow(dead_code)] // Owned proof only; no gameplay adapter.
struct AdmittedOakDoor {
    owner: crate::plugin_block_place::PlacementOwner,
    prepared: OakDoorPreflight,
}

/// A positive scoped callback binds the staged copy to the originating ticket.
#[allow(dead_code)] // Owned proof only; no installation path.
struct AdmittedOakDoorProposal {
    parts: [(BlockPos, BlockState, BlockState); 2],
    owner: crate::plugin_block_place::PlacementOwner,
    proposal: OakDoorProposal,
}

/// A read-only reservation of one attested door item, tied to the exact plan.
#[allow(dead_code)] // Owned proof only; no gameplay adapter.
struct OakDoorDebitWitness {
    owner: crate::plugin_block_place::PlacementOwner,
    base: ViewStamp,
    parts: [(BlockPos, BlockState, BlockState); 2],
    debit: super::inventory::PlainDropPlan,
}

/// Matched terrain and debit witnesses. Neither is installed or consumed.
#[allow(dead_code)] // Owned proof only; no commit entrypoint.
struct OakDoorCommitPreparation {
    approved: AdmittedOakDoorProposal,
    debit: super::inventory::PlainDropPlan,
}

/// A consumed preparation yields private terrain and only a slot projection.
#[allow(dead_code)] // Offline rehearsal; no live installation path.
struct OakDoorRehearsal {
    terrain: OakDoorProposal,
    hand_after: Option<morecore_protocol::packets::play::ItemStack>,
}

struct PlacementSnapshot<'a> {
    stamp: ViewStamp,
    view: BlockView<'a>,
    unavailable: Cell<bool>,
}

impl BlockGetter for PlacementSnapshot<'_> {
    fn block(&mut self, pos: BlockPos) -> BlockState {
        self.loaded_block(pos).unwrap_or(BlockState::AIR)
    }

    fn loaded_block(&self, pos: BlockPos) -> Option<BlockState> {
        let state = self.view.read_state(self.stamp, pos);
        if state.is_none() {
            self.unavailable.set(true);
        }
        state
    }
}

/// Loaded chunks of one region. A chunk that is not loaded reads as `None`: loading is explicit,
/// so the region can account for what it holds.
#[derive(Default)]
pub struct Chunks {
    map: FxHashMap<ChunkPos, ChunkHolder>,
    crops: TerrainCandidates,
    lightless_crops: TerrainCandidates,
    farmland: TerrainCandidates,
    /// Only eligible dirty holders, ordered by when they first became ready.
    ready: BTreeSet<(NonZeroU64, ChunkPos)>,
    pending: usize,
    // true = also invalidate adjacent loaded columns, false = inspect just the new chunk.
    light_changes: FxHashMap<ChunkPos, bool>,
}

impl Chunks {
    pub fn is_loaded(&self, pos: ChunkPos) -> bool {
        self.map.contains_key(&pos)
    }

    /// Record only accepted edits in the opt-in volatile world. Full/removed
    /// chunks or mature/broken crops never create unload pins.
    pub(super) fn index_crop_edit(&mut self, pos: BlockPos, state: BlockState, stem_fruit: bool) {
        use super::block::crop_grow;
        self.crops.record(
            pos,
            crop_grow::can_grow_naturally(state) || (stem_fruit && crop_grow::is_ripe_stem(state)),
        );
    }

    pub(super) fn has_crop_candidates(&self) -> bool {
        !self.crops.chunks.is_empty()
    }

    pub(super) fn next_crop_candidate(&mut self) -> Option<BlockPos> {
        self.crops.next()
    }

    /// Wart and cocoa candidates have their own cursor so a night or no-skylight
    /// dimension does not have to cycle through dormant farmland crops.
    pub(super) fn index_lightless_crop_edit(&mut self, pos: BlockPos, state: BlockState) {
        self.lightless_crops
            .record(pos, super::block::crop_grow::can_grow_without_daylight(state));
    }

    pub(super) fn has_lightless_crop_candidates(&self) -> bool {
        !self.lightless_crops.chunks.is_empty()
    }

    pub(super) fn next_lightless_crop_candidate(&mut self) -> Option<BlockPos> {
        self.lightless_crops.next()
    }

    /// Keep dry and saturated farmland eligible: neighboring water can change.
    pub(super) fn index_farmland_edit(&mut self, pos: BlockPos, state: BlockState) {
        self.farmland
            .record(pos, super::block::farmland_moisture::is_farmland(state));
    }

    pub(super) fn has_farmland_candidates(&self) -> bool {
        !self.farmland.chunks.is_empty()
    }

    pub(super) fn next_farmland_candidate(&mut self) -> Option<BlockPos> {
        self.farmland.next()
    }

    /// A probe never opens or generates another chunk, and placeholders are
    /// not observations of the terrain they represent.
    pub(super) fn loaded_terrain_block(&self, pos: BlockPos) -> Option<BlockState> {
        let holder = self.map.get(&pos.chunk()).filter(|h| !h.placeholder)?;
        Some(holder.stored.chunk().block(pos.x & 15, pos.y, pos.z & 15))
    }

    /// Borrow the current host terrain view and both holder stamps in one
    /// lookup; missing or placeholder terrain stays unavailable. The region
    /// owner, not this storage helper, controls future bridge admission.
    #[allow(dead_code)] // Owned bridge adapter; intentionally not called by gameplay.
    pub(super) fn loaded_plugin_view(
        &self,
        dimension: Dimension,
        pos: ChunkPos,
    ) -> Option<(ViewStamp, BlockView<'_>)> {
        let holder = self.map.get(&pos).filter(|holder| !holder.placeholder)?;
        let stamp = ViewStamp {
            dimension,
            chunk: pos,
            incarnation: holder.incarnation,
            revision: holder.revision,
        };
        let view = BlockView::from_snapshot(holder.stored.chunk(), stamp)?;
        Some((stamp, view))
    }

    /// Compute both ordered native parts and remember their exact old states.
    /// No missing or out-of-height read can become an observed air block.
    #[allow(dead_code)] // Owned bridge preflight; intentionally not wired to placement.
    pub(super) fn prepare_loaded_oak_door(
        &self,
        dimension: Dimension,
        ctx: &PlaceContext,
    ) -> Option<OakDoorPreflight> {
        // Native offsets may step twice from the clicked coordinate.
        if [ctx.clicked.x, ctx.clicked.y, ctx.clicked.z]
            .iter()
            .any(|v| v.checked_add(2).is_none() || v.checked_sub(2).is_none())
        {
            return None;
        }
        let (stamp, view) = self.loaded_plugin_view(dimension, ctx.clicked.chunk())?;
        let mut snapshot = PlacementSnapshot {
            stamp,
            view,
            unavailable: Cell::new(false),
        };
        let item = ItemBlock::Block(morecore_data::block::block_by_name("oak_door")?);
        let placement = place(&mut snapshot, item, ctx)?;
        let [(first, lower), (second, upper)] = placement.parts.try_into().ok()?;
        if snapshot.unavailable.get() || first == second {
            return None;
        }
        // BlockView also checks both positions are in-height and in this holder.
        let first = (first, snapshot.loaded_block(first)?, lower);
        let second = (second, snapshot.loaded_block(second)?, upper);
        Some(OakDoorPreflight {
            stamp,
            parts: [first, second],
        })
    }

    /// Check the currently held terrain, not a caller-provided identity.
    /// A successful check alone is not authorization to write.
    #[allow(dead_code)] // Owned bridge preflight; intentionally not wired to placement.
    pub(super) fn loaded_oak_door_is_current(&self, prepared: &OakDoorPreflight) -> bool {
        let Some((stamp, view)) = self.loaded_plugin_view(prepared.stamp.dimension, prepared.stamp.chunk)
        else {
            return false;
        };
        stamp == prepared.stamp
            && prepared
                .parts
                .iter()
                .all(|(pos, old, _)| view.read_state(stamp, *pos) == Some(*old))
    }

    /// Revalidate and stage both edits on a private clone. Boundary cells
    /// are out of scope because retained tick protections can cross a holder.
    #[allow(dead_code)] // Owned bridge proposal; no installation path.
    fn stage_loaded_oak_door(&self, prepared: &OakDoorPreflight) -> Option<OakDoorProposal> {
        if prepared.parts.iter().any(|(pos, old, next)| {
            pos.chunk() != prepared.stamp.chunk
                || !(1..15).contains(&pos.x.rem_euclid(16))
                || !(1..15).contains(&pos.z.rem_euclid(16))
                || old == next
        }) || prepared.parts[0].0 == prepared.parts[1].0
            || !self.loaded_oak_door_is_current(prepared)
        {
            return None;
        }
        let revision = prepared.stamp.revision.checked_add(2)?;
        let holder = self.map.get(&prepared.stamp.chunk)?;
        let mut stored = holder.stored.clone();
        for (pos, old, next) in prepared.parts {
            if stored.edit_block(pos, next)? != old {
                return None;
            }
        }
        Some(OakDoorProposal {
            base: prepared.stamp,
            revision,
            stored,
        })
    }

    /// The trusted host supplies the owner of this holder; it is not derived
    /// from plugin input or from a chunk coordinate alone.
    #[allow(dead_code)] // Owned proof only; no gameplay adapter.
    fn admit_loaded_oak_door(
        &self,
        coordinator: &crate::plugin_coordination::PluginCoordination,
        owner: crate::plugin_block_place::PlacementOwner,
        prepared: OakDoorPreflight,
    ) -> Option<AdmittedOakDoor> {
        (coordinator.may_read_region(owner.actor, owner.ticket, owner.region)
            && self.loaded_oak_door_is_current(&prepared)
            && prepared.stamp.revision.checked_add(2).is_some())
        .then_some(AdmittedOakDoor { owner, prepared })
    }

    /// Recheck before lending a budgeted immutable reader. Cancellation,
    /// listener error, and stale admission produce no staged terrain.
    #[allow(dead_code)] // Owned proof only; a proposal cannot write.
    fn dispatch_and_stage_oak_door<E>(
        &self,
        coordinator: &mut crate::plugin_coordination::PluginCoordination,
        admitted: AdmittedOakDoor,
        interest: &crate::plugin_event_interest::EventInterest,
        listener: impl FnOnce(
            &mut crate::plugin_block_view::ScopedBlockReader<'_, '_>,
        ) -> Result<crate::plugin_coordination::BlockPlaceDecision, E>,
    ) -> Result<Option<AdmittedOakDoorProposal>, crate::plugin_coordination::ScopedBlockPlaceError<E>> {
        use crate::plugin_block_view::RegionBlockLease;
        use crate::plugin_coordination::{BlockPlaceDecision, ScopedBlockPlaceError};
        let AdmittedOakDoor { owner, prepared } = admitted;
        if !coordinator.may_read_region(owner.actor, owner.ticket, owner.region) {
            return Err(ScopedBlockPlaceError::NotAdmitted);
        }
        if !self.loaded_oak_door_is_current(&prepared) {
            return Ok(None);
        }
        let Some(holder) = self.map.get(&prepared.stamp.chunk) else {
            return Ok(None);
        };
        let Some(snapshot) =
            RegionBlockLease::from_snapshot(owner.region, holder.stored.chunk(), prepared.stamp)
        else {
            return Ok(None);
        };
        let decision = coordinator.before_block_place_with_reader(
            owner.actor,
            owner.ticket,
            &snapshot,
            interest,
            listener,
        )?;
        Ok((decision == BlockPlaceDecision::Proceed
            && coordinator.may_read_region(owner.actor, owner.ticket, owner.region))
        .then(|| self.stage_loaded_oak_door(&prepared))
        .flatten()
        .map(|proposal| AdmittedOakDoorProposal {
            owner,
            proposal,
            parts: prepared.parts,
        }))
    }

    /// Revalidate the exact source identity, not merely equal old block states.
    /// This does not install the proposal or acquire a new admission.
    #[allow(dead_code)] // Owned proof only; no installation path.
    fn recheck_admitted_oak_door_proposal(
        &self,
        coordinator: &crate::plugin_coordination::PluginCoordination,
        approved: &AdmittedOakDoorProposal,
    ) -> Result<(), crate::plugin_block_place::PlacementError> {
        use crate::plugin_block_place::PlacementError;
        let owner = approved.owner;
        if !coordinator.may_read_region(owner.actor, owner.ticket, owner.region) {
            return Err(PlacementError::NotAdmitted);
        }
        let base = approved.proposal.base;
        let (current, _) = self
            .loaded_plugin_view(base.dimension, base.chunk)
            .ok_or(PlacementError::StaleSnapshot)?;
        if current != base {
            return Err(PlacementError::StaleSnapshot);
        }
        Ok(())
    }

    #[allow(dead_code)] // Owned proof only; host supplies the owned inventory.
    fn reserve_oak_door_debit(
        &self,
        coordinator: &crate::plugin_coordination::PluginCoordination,
        armed: &AdmittedOakDoor,
        inventory: &super::inventory::Inventory,
    ) -> Option<OakDoorDebitWitness> {
        use morecore_protocol::packets::play::Hand;
        let owner = armed.owner;
        if !coordinator.may_read_region(owner.actor, owner.ticket, owner.region)
            || !self.loaded_oak_door_is_current(&armed.prepared)
        {
            return None;
        }
        let debit = inventory.plan_plain_hand_unit(Hand::Main)?;
        if debit.stack().item != morecore_data::item_by_name("oak_door")? {
            return None;
        }
        Some(OakDoorDebitWitness {
            owner,
            base: armed.prepared.stamp,
            parts: armed.prepared.parts,
            debit,
        })
    }

    /// Assemble both witnesses only after a positive callback and exact live
    /// revalidation. The module deliberately has no consuming game operation.
    #[allow(dead_code)] // Owned proof only; no commit entrypoint.
    fn prepare_oak_door_commit(
        &self,
        coordinator: &crate::plugin_coordination::PluginCoordination,
        approved: AdmittedOakDoorProposal,
        witness: OakDoorDebitWitness,
        inventory: &super::inventory::Inventory,
    ) -> Option<OakDoorCommitPreparation> {
        use morecore_protocol::packets::play::Hand;
        self.recheck_admitted_oak_door_proposal(coordinator, &approved)
            .ok()?;
        if witness.owner != approved.owner
            || witness.base != approved.proposal.base
            || witness.parts != approved.parts
            || inventory.plan_plain_hand_unit(Hand::Main) != Some(witness.debit)
        {
            return None;
        }
        Some(OakDoorCommitPreparation {
            approved,
            debit: witness.debit,
        })
    }

    /// Final dry-run boundary: the host must own both resources and supply
    /// them under the original admission. No dirty state or live slot changes.
    #[allow(dead_code)] // Offline rehearsal; no live installation path.
    fn rehearse_oak_door_commit(
        &self,
        coordinator: &crate::plugin_coordination::PluginCoordination,
        preparation: OakDoorCommitPreparation,
        inventory: &super::inventory::Inventory,
    ) -> Option<OakDoorRehearsal> {
        self.recheck_admitted_oak_door_proposal(coordinator, &preparation.approved)
            .ok()?;
        let hand_after = inventory.rehearse_plain_hand_unit(preparation.debit)?;
        Some(OakDoorRehearsal {
            terrain: preparation.approved.proposal,
            hand_after,
        })
    }

    /// The stored quart-cell biome, without probing disk or clamping out-of-height positions.
    pub(super) fn loaded_terrain_biome(&self, pos: BlockPos) -> Option<u16> {
        let holder = self.map.get(&pos.chunk()).filter(|h| !h.placeholder)?;
        let chunk = holder.stored.chunk();
        let top = chunk.min_y() + chunk.height() as i32;
        (chunk.min_y()..top)
            .contains(&pos.y)
            .then(|| chunk.biome(pos.x & 15, pos.y, pos.z & 15))
    }

    /// Identify an authoritative loaded holder without pinning or loading it.
    /// The ordinary viewer count follows chunks sent to current region clients.
    pub(super) fn daylight_holder(&self, pos: ChunkPos) -> Option<(u64, bool)> {
        let holder = self.map.get(&pos).filter(|holder| !holder.placeholder)?;
        Some((holder.incarnation, holder.viewers > 0))
    }

    #[cfg(test)]
    fn lamp_cell_observation(&self, pos: BlockPos) -> Option<(u64, BlockState)> {
        let holder = self.map.get(&pos.chunk())?;
        if holder.placeholder || holder.viewers == 0 || holder.stored.has_disk_revision() {
            return None;
        }
        let state = self.loaded_terrain_block(pos)?;
        (state.is_valid() && state.block().name == "redstone_lamp").then_some((holder.incarnation, state))
    }

    #[cfg(test)]
    pub(super) fn rehearse_lamp_cell_enrollment(
        &mut self,
        pos: BlockPos,
        budget: &super::daylight_watches::lamp_cells::Budget,
    ) -> Option<super::daylight_watches::lamp_cells::Stamp> {
        let (holder, state) = self.lamp_cell_observation(pos)?;
        let chunk = self.map.get_mut(&pos.chunk())?;
        if let Some(lamps) = &mut chunk.lamp_cells {
            return lamps.enroll(pos, holder, state, budget);
        }
        let mut lamps = super::daylight_watches::lamp_cells::Lamps::default();
        let stamp = lamps.enroll(pos, holder, state, budget)?;
        chunk.lamp_cells = Some(Box::new(lamps));
        Some(stamp)
    }

    #[cfg(test)]
    pub(super) fn rehearsed_lamp_cell(
        &self,
        pos: BlockPos,
    ) -> Option<super::daylight_watches::lamp_cells::Stamp> {
        let (holder, state) = self.lamp_cell_observation(pos)?;
        self.map
            .get(&pos.chunk())?
            .lamp_cells
            .as_ref()?
            .stamped(pos, holder, state)
    }

    /// The actual signed terrain heightmap, not potentially delayed wire light.
    /// Even transparent coverage rejects this strict open-sky check.
    pub(super) fn loaded_surface_open_sky(&self, pos: BlockPos) -> bool {
        let Some(holder) = self.map.get(&pos.chunk()).filter(|h| !h.placeholder) else {
            return false;
        };
        let chunk = holder.stored.chunk();
        chunk.has_skylight()
            && chunk.height_at(morecore_world::chunk::HeightmapKind::WorldSurface, pos.x, pos.z)
                == pos.y.saturating_add(1)
    }

    /// Whether the loaded record supports unrestricted whole-chunk edits. Per-block changes
    /// must use `can_edit_block` to admit scoped edits without ignoring scheduled ticks.
    pub fn is_writable(&self, pos: ChunkPos) -> bool {
        self.map
            .get(&pos)
            .is_some_and(|h| !h.placeholder && h.stored.permits_terrain_edit())
    }

    /// Both the edited point and the face-neighbors of retained block ticks are guarded.
    /// An imported-only world must know any adjacent chunk on the other side of a boundary;
    /// a loaded void placeholder is an authoritative absence and has no protected ticks.
    pub(super) fn can_edit_block(&self, pos: BlockPos, require_neighbors: bool) -> bool {
        let home = pos.chunk();
        if !self
            .map
            .get(&home)
            .is_some_and(|h| !h.placeholder && h.stored.can_edit_block(pos))
        {
            return false;
        }
        let edge = |coord| match coord & 15 {
            0 => Some(-1),
            15 => Some(1),
            _ => None,
        };
        let neighbors = [
            edge(pos.x).map(|dx| ChunkPos::new(home.x + dx, home.z)),
            edge(pos.z).map(|dz| ChunkPos::new(home.x, home.z + dz)),
        ];
        neighbors.into_iter().flatten().all(|neighbor| {
            self.map.get(&neighbor).map_or(!require_neighbors, |h| {
                h.placeholder || !h.stored.blocks_neighbor_edits(pos)
            })
        })
    }

    pub(super) fn insert_placeholder(&mut self, pos: ChunkPos, tick: u64, world: &WorldInfo) -> bool {
        if self.is_loaded(pos) {
            return false;
        }
        let biome = morecore_data::biome_by_name("the_void").unwrap_or(world.default_biome());
        let chunk = Chunk::new_in_dimension(
            pos,
            world.dimension.min_y(),
            world.dimension.height(),
            biome,
            world.dimension,
        );
        self.insert(StoredChunk::new(chunk), tick, false, true)
    }

    /// Generates only after the caller has confirmed the slot is absent (or has disabled disk).
    /// Returns false if already loaded.
    pub fn load(&mut self, pos: ChunkPos, tick: u64, world: &WorldInfo) -> bool {
        if self.is_loaded(pos) {
            return false;
        }
        self.insert(
            StoredChunk::new(world.generator.generate(pos)),
            tick,
            !world.flat_sky_exact,
            false,
        )
    }

    /// Installs a successfully loaded snapshot, including its original NBT and disk revision.
    /// A late result must not overwrite an existing holder.
    pub fn insert_stored(&mut self, stored: StoredChunk, tick: u64) -> bool {
        let has_skylight = stored.chunk().has_skylight();
        self.insert(stored, tick, has_skylight, false)
    }

    fn insert(&mut self, stored: StoredChunk, tick: u64, sky_nonflat: bool, placeholder: bool) -> bool {
        let pos = stored.chunk().pos();
        let std::collections::hash_map::Entry::Vacant(slot) = self.map.entry(pos) else {
            return false;
        };
        let may_emit = block_light::may_emit(stored.chunk());
        let has_block_light = stored.chunk().block_light().iter().any(|layer| !layer.is_dark());
        let nether_portals = index_nether_portals(stored.chunk());
        slot.insert(ChunkHolder {
            #[cfg(test)]
            lamp_cells: None,
            furnace_heat: Default::default(),
            stored,
            placeholder,
            nether_portals,
            frames: None,
            viewers: 0,
            simulation_pins: 0,
            unused_since: tick,
            incarnation: next_stamp(),
            revision: 0,
            saved_revision: 0,
            pending: None,
            ready_since: None,
            may_emit,
            has_block_light,
            sky_nonflat,
            sky_relit: false,
        });
        if !placeholder {
            self.mark_light(pos, may_emit || has_block_light || sky_nonflat);
        }
        true
    }

    fn mark_light(&mut self, pos: ChunkPos, adjacent: bool) {
        *self.light_changes.entry(pos).or_default() |= adjacent;
    }

    pub(super) fn take_light_changes(&mut self) -> impl Iterator<Item = (ChunkPos, bool)> + '_ {
        self.light_changes.drain()
    }

    pub(super) fn light_status(&self, pos: ChunkPos) -> Option<LightStatus> {
        let h = self.map.get(&pos).filter(|h| !h.placeholder)?;
        Some(LightStatus {
            stamp: TerrainStamp(h.incarnation, h.revision),
            emits: h.may_emit,
            block_lit: h.has_block_light,
            has_skylight: h.stored.chunk().has_skylight(),
            sky_nonflat: h.sky_nonflat,
            sky_relit: h.sky_relit,
        })
    }

    /// A paid window must still belong to the same loaded, unchanged terrain.
    /// Non-retained windows have no stamp and keep their old validation rules.
    pub(super) fn furnace_stamp_is_current(&self, pos: BlockPos, expected: Option<TerrainStamp>) -> bool {
        expected.is_none_or(|stamp| self.light_status(pos.chunk()).is_some_and(|s| s.stamp == stamp))
    }

    pub(super) fn take_furnace_heat(&mut self, pos: BlockPos) -> Option<super::furnace::CoolingHeat> {
        let h = self.map.get_mut(&pos.chunk()).filter(|h| !h.placeholder)?;
        h.furnace_heat.take(pos)
    }

    pub(super) fn store_furnace_heat(
        &mut self,
        pos: BlockPos,
        stamp: TerrainStamp,
        heat: super::furnace::CoolingHeat,
        tick: u64,
    ) {
        if let Some(h) = self.map.get_mut(&pos.chunk()).filter(|h| !h.placeholder) {
            if stamp == TerrainStamp(h.incarnation, h.revision) {
                h.furnace_heat.store(pos, heat, tick);
            }
        }
    }

    pub(super) fn light_snapshot(&self, pos: ChunkPos) -> Option<Arc<Chunk>> {
        self.map
            .get(&pos)
            .filter(|h| !h.placeholder)
            .map(|h| h.stored.snapshot())
    }

    pub(super) fn apply_light(&mut self, chunk: Arc<Chunk>) -> bool {
        let Some(h) = self.map.get_mut(&chunk.pos()).filter(|h| !h.placeholder) else {
            return false;
        };
        h.has_block_light = chunk.block_light().iter().any(|layer| !layer.is_dark());
        // Conservative until unload; recompute after a changed neighborhood becomes flat.
        h.sky_relit |= chunk.sky_light() != h.stored.chunk().sky_light();
        h.stored.apply_light_snapshot(chunk);
        h.frames = None;
        true
    }

    /// The ordinary save queue owns the first durable revision of an edited
    /// holder. Pregen must not count this slot yet, even if a save was admitted.
    pub(super) fn pregen_waits_for_first_save(&self, pos: ChunkPos) -> bool {
        self.map.get(&pos).is_some_and(|h| {
            !h.placeholder && !h.stored.has_disk_revision() && (h.is_dirty() || h.pending.is_some())
        })
    }

    /// An explicit pregen can persist a viewed but not yet edited flat chunk. Use
    /// the same holder token as ordinary saves so subsequent edits reconcile to
    /// this write's baseline instead of trying to write against an empty slot.
    pub(super) fn prepare_pregen_save(&mut self, pos: ChunkPos) -> Option<ChunkSave> {
        let h = self.map.get_mut(&pos)?;
        if h.placeholder || h.stored.has_disk_revision() || h.pending.is_some() || h.is_dirty() {
            return None;
        }
        let save = Self::reserve_save(pos, h);
        self.pending += 1;
        Some(save)
    }

    fn mark_save_ready(ready: &mut BTreeSet<(NonZeroU64, ChunkPos)>, pos: ChunkPos, h: &mut ChunkHolder) {
        debug_assert!(h.is_dirty() && h.pending.is_none());
        if h.ready_since.is_none() {
            let since = NonZeroU64::new(next_stamp()).expect("chunk save stamps start at one");
            h.ready_since = Some(since);
            ready.insert((since, pos));
        }
    }

    fn reserve_save(pos: ChunkPos, h: &mut ChunkHolder) -> ChunkSave {
        let token = ChunkSaveToken {
            pos,
            holder: h.incarnation,
            revision: h.revision,
            attempt: next_stamp(),
        };
        h.pending = Some(token);
        ChunkSave {
            token,
            stored: h.stored.clone(),
        }
    }

    /// Captures at most `limit` dirty snapshots to send to the I/O owner. At most one write
    /// per chunk may be in flight, since each write must use its predecessor's disk baseline.
    pub fn prepare_saves(&mut self, limit: usize) -> Vec<ChunkSave> {
        self.prepare_saves_where(limit, |_| true)
    }

    /// During final drain, never retry a chunk that has already failed to save.
    pub fn prepare_saves_except(&mut self, limit: usize, failed: &FxHashSet<ChunkPos>) -> Vec<ChunkSave> {
        self.prepare_saves_where(limit, |pos| !failed.contains(pos))
    }

    fn prepare_saves_where(&mut self, limit: usize, allowed: impl Fn(&ChunkPos) -> bool) -> Vec<ChunkSave> {
        let positions: Vec<_> = self
            .ready
            .iter()
            .filter(|(_, pos)| allowed(pos))
            .take(limit)
            .copied()
            .collect();
        let mut saves = Vec::with_capacity(positions.len());
        for (since, pos) in positions {
            self.ready.remove(&(since, pos));
            let h = self.map.get_mut(&pos).expect("dirty holder exists");
            let previous = h.ready_since.take();
            debug_assert_eq!(previous, Some(since));
            debug_assert!(h.is_dirty() && h.pending.is_none());
            let save = Self::reserve_save(pos, h);
            self.pending += 1;
            saves.push(save);
        }
        saves
    }

    /// Reconciles a result on the region owning the holder now. `None` means the worker failed
    /// or the write could not be dispatched: the dirty holder remains retryable. Returns false
    /// for stale results (such as a duplicate completion after a later attempt).
    pub fn apply_save(&mut self, token: ChunkSaveToken, saved: Option<StoredChunk>) -> bool {
        let Some(h) = self.map.get_mut(&token.pos) else {
            return false;
        };
        if h.pending != Some(token) {
            return false;
        }
        h.pending = None;
        self.pending -= 1;
        if let Some(saved) = saved.filter(|s| s.chunk().pos() == token.pos) {
            // Preserve any edits since the snapshot. Only the disk conflict baseline advances.
            h.stored.adopt_saved_revision(&saved);
            h.saved_revision = token.revision;
        }
        if h.is_dirty() {
            Self::mark_save_ready(&mut self.ready, token.pos, h);
        }
        true
    }

    pub fn has_unsaved(&self) -> bool {
        self.pending > 0 || !self.ready.is_empty()
    }

    /// The chunk's snapshot with its frame cache.
    pub fn frames(&mut self, pos: ChunkPos) -> Option<Arc<ChunkFrames>> {
        let h = self.map.get_mut(&pos)?;
        Some(Arc::clone(h.frames.get_or_insert_with(|| {
            Arc::new(ChunkFrames::new(h.stored.snapshot()))
        })))
    }

    #[cfg(test)]
    pub(super) fn viewer_count(&self, pos: ChunkPos) -> usize {
        self.map.get(&pos).map_or(0, |holder| holder.viewers as usize)
    }

    pub fn add_viewer(&mut self, pos: ChunkPos) {
        if let Some(h) = self.map.get_mut(&pos) {
            h.viewers += 1;
        }
    }

    pub fn remove_viewer(&mut self, pos: ChunkPos, tick: u64) {
        if let Some(h) = self.map.get_mut(&pos) {
            h.viewers = h.viewers.saturating_sub(1);
            if h.viewers == 0 {
                h.unused_since = tick;
            }
        }
    }

    /// Pin only an existing authoritative holder. Its ordinary loaded-section
    /// ref remains attached until it is actually removed by normal unload.
    pub(super) fn pin_simulation(&mut self, pos: ChunkPos) -> Option<SimulationPin> {
        let h = self.map.get_mut(&pos)?;
        if h.placeholder {
            return None;
        }
        let bit = 1u64.checked_shl(h.simulation_pins.trailing_ones())?;
        h.simulation_pins |= bit;
        Some(SimulationPin {
            pos,
            incarnation: h.incarnation,
            bit,
        })
    }

    /// Wrong ownership retains the token; the new owner can still release it.
    pub(super) fn release_simulation(&mut self, pin: SimulationPin) -> Result<(), SimulationPin> {
        let Some(h) = self.map.get_mut(&pin.pos) else {
            return Err(pin);
        };
        if h.incarnation != pin.incarnation || h.simulation_pins & pin.bit == 0 {
            return Err(pin);
        }
        h.simulation_pins &= !pin.bit;
        Ok(())
    }

    pub fn block(&self, pos: BlockPos) -> Option<BlockState> {
        let h = self.map.get(&pos.chunk())?;
        Some(h.stored.chunk().block(pos.x & 15, pos.y, pos.z & 15))
    }

    /// Read a validated single chest from an already loaded Anvil chunk.
    pub(super) fn retained_plain_chest(&self, pos: BlockPos) -> Option<super::chest_view::ChestSnapshot> {
        self.map.get(&pos.chunk())?.stored.retained_plain_chest(pos)
    }

    /// Snapshot a supported retained chest only from the loaded, unmodified
    /// inline checkpoint. The disk worker verifies the checkpoint again.
    #[allow(dead_code, reason = "reserved for the fenced chest coordinator")]
    pub(super) fn retained_chest_checkpoint(&self, pos: BlockPos) -> Option<StoredChunk> {
        let h = self.map.get(&pos.chunk())?;
        if !h.has_clean_chest_checkpoint() {
            return None;
        }
        h.stored.retained_plain_chest(pos)?;
        Some(h.stored.clone())
    }

    /// Install a worker-validated chest-only successor. This changes neither
    /// terrain/lighting nor holder stamps, viewers, saving state or frames.
    #[allow(dead_code, reason = "reserved for the fenced chest coordinator")]
    pub(super) fn apply_retained_chest_adoption(
        &mut self,
        pos: BlockPos,
        adoption: &PreparedChestAdoption,
    ) -> bool {
        if pos != adoption.pos() {
            return false;
        }
        self.map.get_mut(&pos.chunk()).is_some_and(|h| {
            h.has_clean_chest_checkpoint() && h.stored.apply_retained_chest_adoption(adoption)
        })
    }

    /// Read an exact retained End gateway link, using only the already-loaded source chunk.
    pub(super) fn end_gateway_exit(&self, pos: BlockPos) -> Option<BlockPos> {
        self.map.get(&pos.chunk())?.stored.end_gateway_exit(pos)
    }

    /// Finds the nearest safe portal cell in loaded chunks only. The horizontal search is
    /// capped to 16 blocks and examines at most a 3×3 chunk window, never loading terrain.
    pub(super) fn nether_portal_exit_near(
        &self,
        center: BlockPos,
        radius: i32,
        version: ProtocolVersion,
    ) -> Option<BlockPos> {
        const BORDER: i32 = 29_999_984;
        if radius < 0 {
            return None;
        }
        let radius = radius.min(16);
        let x_min = center.x.saturating_sub(radius).max(-BORDER + 1);
        let x_max = center.x.saturating_add(radius).min(BORDER - 1);
        let z_min = center.z.saturating_sub(radius).max(-BORDER + 1);
        let z_max = center.z.saturating_add(radius).min(BORDER - 1);
        if x_min > x_max || z_min > z_max {
            return None;
        }

        let r2 = (radius as u64).pow(2);
        let mut nearest = None;
        for cz in (z_min >> 4)..=(z_max >> 4) {
            for cx in (x_min >> 4)..=(x_max >> 4) {
                let Some(holder) = self.map.get(&ChunkPos::new(cx, cz)) else {
                    continue;
                };
                for &p in &holder.nether_portals {
                    if !(x_min..=x_max).contains(&p.x)
                        || !(z_min..=z_max).contains(&p.z)
                        || (version == ProtocolVersion::V1_16_5 && !(0..=254).contains(&p.y))
                    {
                        continue;
                    }
                    let h2 =
                        u64::from(p.x.abs_diff(center.x)).pow(2) + u64::from(p.z.abs_diff(center.z)).pow(2);
                    if h2 > r2 || !has_safe_portal_exit(holder.stored.chunk(), p) {
                        continue;
                    }
                    let distance = h2 + u64::from(p.y.abs_diff(center.y)).pow(2);
                    let key = (distance, p.x, p.y, p.z);
                    if nearest.is_none_or(|(best, _)| key < best) {
                        nearest = Some((key, p));
                    }
                }
            }
        }
        nearest.map(|(_, p)| p)
    }

    /// Sets a block; returns the previous state, or `None` if the chunk is not loaded or `pos` is
    /// outside the world's height.
    pub fn set_block(&mut self, pos: BlockPos, state: BlockState) -> Option<BlockState> {
        if !self.can_edit_block(pos, false) {
            return None;
        }
        let h = self.map.get_mut(&pos.chunk())?;
        let old = h.stored.edit_block(pos, state)?;
        #[cfg(test)]
        if h.lamp_cells.as_mut().is_some_and(|lamps| lamps.retire_cell(pos)) {
            h.lamp_cells = None;
        }
        if old != state {
            h.furnace_heat.clear();
            if NETHER_PORTAL_STATES.contains(&state.0) {
                h.nether_portals.insert(pos);
            } else if NETHER_PORTAL_STATES.contains(&old.0) {
                h.nether_portals.remove(&pos);
            }
            h.frames = None;
            h.revision = h
                .revision
                .checked_add(1)
                .expect("chunk edit revision never wraps");
            if h.pending.is_none() {
                Self::mark_save_ready(&mut self.ready, pos.chunk(), h);
            }
            let old_info = StateInfo::of(old.0);
            let new_info = StateInfo::of(state.0);
            if old_info.emission() != new_info.emission() {
                h.may_emit = block_light::may_emit(h.stored.chunk());
            }
            let blocking_changed = new_info.light_blocking_changed(old_info);
            h.sky_nonflat |= blocking_changed && h.stored.chunk().has_skylight();
            if old_info.emission() != new_info.emission() || blocking_changed {
                self.mark_light(pos.chunk(), true);
            }
        }
        Some(old)
    }

    /// Drops clean chunks nobody has seen for a while; queued and unsaved writes pin their holders.
    pub fn unload_unused(&mut self, tick: u64) -> Vec<ChunkPos> {
        let mut gone = Vec::new();
        self.map.retain(|pos, h| {
            let keep = h.is_dirty()
                || h.pending.is_some()
                || h.viewers > 0
                || tick.saturating_sub(h.unused_since) < UNLOAD_DELAY_TICKS;
            let keep = keep || h.simulation_pins != 0;
            if !keep {
                gone.push(*pos);
                self.crops.forget(*pos);
                self.lightless_crops.forget(*pos);
                self.farmland.forget(*pos);
                if h.may_emit || h.has_block_light || h.sky_nonflat || h.sky_relit {
                    self.light_changes.insert(*pos, true);
                } else {
                    self.light_changes.remove(pos);
                }
            }
            keep
        });
        gone
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Approximate heap memory of the chunks.
    pub fn memory(&self) -> usize {
        self.map.values().map(|h| h.stored.chunk().heap_size()).sum()
    }

    pub fn positions(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.map.keys().copied()
    }

    /// Takes all chunks of `other`.
    pub fn absorb(&mut self, other: Chunks) {
        assert!(
            other.map.keys().all(|pos| !self.map.contains_key(pos)),
            "regions share a loaded chunk"
        );
        self.map.extend(other.map);
        self.crops.absorb(other.crops);
        self.lightless_crops.absorb(other.lightless_crops);
        self.farmland.absorb(other.farmland);
        self.ready.extend(other.ready);
        for (pos, adjacent) in other.light_changes {
            self.mark_light(pos, adjacent);
        }
        self.pending += other.pending;
    }

    /// Moves the chunks for which `take` holds into a new store.
    pub fn split_off(&mut self, take: impl Fn(ChunkPos) -> bool) -> Chunks {
        let positions: Vec<ChunkPos> = self.map.keys().copied().filter(|p| take(*p)).collect();
        let mut moved = Chunks::default();
        // Lighting changes belong to the same section as their source,
        // including a source that unloaded before this split.
        self.light_changes.retain(|&pos, adjacent| {
            if take(pos) {
                moved.mark_light(pos, *adjacent);
                false
            } else {
                true
            }
        });
        for pos in positions {
            if let Some(h) = self.map.remove(&pos) {
                if let Some(since) = h.ready_since {
                    let key = (since, pos);
                    let removed = self.ready.remove(&key);
                    debug_assert!(removed);
                    moved.ready.insert(key);
                }
                if h.pending.is_some() {
                    self.pending -= 1;
                    moved.pending += 1;
                }
                moved.map.insert(pos, h);
                self.crops.move_chunk(pos, &mut moved.crops);
                self.lightless_crops.move_chunk(pos, &mut moved.lightless_crops);
                self.farmland.move_chunk(pos, &mut moved.farmland);
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod owned_worker_batch {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tools/plugin-preflight/owned_worker_batch.rs"
        ));
    }

    #[test]
    fn split_moves_lighting_invalidation_with_source_section_even_after_unload() {
        let w = world();
        let mut chunks = Chunks::default();
        let keep = ChunkPos::new(0, 0);
        let move_loaded = ChunkPos::new(16, 0);
        let move_unloaded = ChunkPos::new(17, 0);
        assert!(chunks.load(keep, 0, &w));
        assert!(chunks.load(move_loaded, 0, &w));
        let mut glowing_flat = FlatSettings::default();
        glowing_flat.layers.push(morecore_world::flat::FlatLayer {
            block: BlockState::default_of("glowstone").unwrap(),
            height: 1,
        });
        let glowing = WorldInfo::flat_overworld(glowing_flat);
        assert!(chunks.load(move_unloaded, 0, &glowing));
        chunks.take_light_changes().for_each(drop);
        chunks.mark_light(keep, true);
        chunks.mark_light(move_loaded, false);
        chunks.add_viewer(keep);
        chunks.add_viewer(move_loaded);
        assert_eq!(chunks.unload_unused(UNLOAD_DELAY_TICKS), vec![move_unloaded]);
        let mut moved = chunks.split_off(|pos| pos.x >= 16);
        assert!(chunks.is_loaded(keep));
        assert!(moved.is_loaded(move_loaded));
        assert!(!moved.is_loaded(move_unloaded));
        assert_eq!(chunks.take_light_changes().collect::<Vec<_>>(), [(keep, true)]);
        assert_eq!(
            moved.take_light_changes().collect::<BTreeMap<_, _>>(),
            BTreeMap::from([(move_loaded, false), (move_unloaded, true)])
        );
    }

    #[test]
    fn watched_lamp_identity_follows_actual_holder_but_not_accepted_cell_replacement() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let budget = super::super::daylight_watches::lamp_cells::Budget::default();
        let pos = BlockPos::new(8, 5, 8);
        let other = pos.offset(1, 0, 0);
        let lamp = BlockState::parse("redstone_lamp[lit=true]").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let mut chunks = Chunks::default();
        assert!(chunks.load(pos.chunk(), 0, &world));
        assert_eq!(chunks.set_block(pos, lamp), Some(BlockState::AIR));
        assert_eq!(chunks.rehearse_lamp_cell_enrollment(pos, &budget), None);
        chunks.add_viewer(pos.chunk());
        assert_eq!(chunks.rehearse_lamp_cell_enrollment(other, &budget), None);
        let initial = chunks.rehearse_lamp_cell_enrollment(pos, &budget).unwrap();
        assert_eq!(chunks.set_block(other, stone), Some(BlockState::AIR));
        assert_eq!(chunks.rehearsed_lamp_cell(pos), Some(initial));

        let mut moved = chunks.split_off(|chunk| chunk == pos.chunk());
        assert_eq!(chunks.rehearsed_lamp_cell(pos), None);
        assert_eq!(moved.rehearsed_lamp_cell(pos), Some(initial));
        moved.remove_viewer(pos.chunk(), 1);
        assert_eq!(moved.rehearsed_lamp_cell(pos), None);
        moved.add_viewer(pos.chunk());
        chunks.absorb(moved);
        assert_eq!(chunks.rehearsed_lamp_cell(pos), Some(initial));

        assert_eq!(chunks.set_block(pos, BlockState::AIR), Some(lamp));
        assert_eq!(chunks.set_block(pos, lamp), Some(BlockState::AIR));
        assert_eq!(chunks.rehearsed_lamp_cell(pos), None);
        let next = chunks.rehearse_lamp_cell_enrollment(pos, &budget).unwrap();
        assert_ne!(next, initial);
        assert_eq!(chunks.set_block(pos, lamp), Some(lamp));
        assert_eq!(chunks.rehearsed_lamp_cell(pos), None);
        let last = chunks.rehearse_lamp_cell_enrollment(pos, &budget).unwrap();
        assert_ne!(last, next);

        // A different holder at the same coordinate, even with exact
        // encoded bytes, cannot expose the old watch or reuse its identity.
        drop(chunks.split_off(|chunk| chunk == pos.chunk()));
        assert!(chunks.load(pos.chunk(), 2, &world));
        chunks.add_viewer(pos.chunk());
        assert_eq!(chunks.set_block(pos, lamp), Some(BlockState::AIR));
        assert_eq!(chunks.rehearsed_lamp_cell(pos), None);
        let fresh = chunks.rehearse_lamp_cell_enrollment(pos, &budget).unwrap();
        assert_ne!(fresh, last);
    }

    #[test]
    #[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
    fn owned_java_reads_retained_holder_data_and_distinguishes_unavailable_from_air() {
        use std::{path::PathBuf, time::Duration};

        let java = PathBuf::from(std::env::var_os("MC_OWNED_DISPATCH_JAVA").unwrap());
        let classes = PathBuf::from(std::env::var_os("MC_OWNED_DISPATCH_CLASSES").unwrap());
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let pos = BlockPos::new(-1, 25, -1);
        let location = pos.chunk();
        let mut chunks = Chunks::default();
        assert!(chunks.load(location, 0, &world));
        let original = chunks
            .loaded_plugin_view(Dimension::Overworld, location)
            .unwrap()
            .0;

        let read = |holders: &Chunks, stamp: ViewStamp| {
            let (_, view) = holders.loaded_plugin_view(stamp.dimension, stamp.chunk)?;
            view.read(stamp, pos).map(|value| value.block_data)
        };
        let log = BlockState::parse("oak_log[axis=x]").unwrap();
        assert!(chunks.set_block(pos, log).is_some());
        let edited = chunks
            .loaded_plugin_view(Dimension::Overworld, location)
            .unwrap()
            .0;
        let archived_block = read(&chunks, edited);
        assert_eq!(archived_block.as_deref(), Some("minecraft:oak_log[axis=x]"));

        chunks.map.remove(&location).unwrap();
        let missing = read(&chunks, original);
        assert!(missing.is_none());
        assert_eq!(chunks.len(), 0, "observer must not load a missing holder");
        assert!(chunks.load(location, 1, &world));
        let replacement = chunks
            .loaded_plugin_view(Dimension::Overworld, location)
            .unwrap()
            .0;
        assert_ne!(replacement.incarnation, original.incarnation);
        assert_eq!(replacement.revision, original.revision);
        let stale = read(&chunks, original);
        let available_air = read(&chunks, replacement);
        assert!(stale.is_none());
        assert_eq!(available_air.as_deref(), Some("minecraft:air"));
        assert_eq!(chunks.len(), 1);

        let mut commands = String::from("HELLO J0-1\nLOAD\nENABLE\nEVENT join\n");
        for value in [archived_block, missing, stale, available_air] {
            commands.push_str(&format!(
                "BLOCKDATA {}\n",
                value.as_deref().unwrap_or("unavailable")
            ));
        }
        commands.push_str("DISABLE\nSTOP\n");
        let (success, output) = owned_worker_batch::run_worker(
            &java,
            &classes,
            commands.as_bytes(),
            Duration::from_secs(8),
            false,
        )
        .unwrap()
        .expect("owned JDK worker timed out");
        assert!(success);
        assert_eq!(
            String::from_utf8(output).unwrap().replace("\r\n", "\n"),
            concat!(
                "OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\n",
                "OK CONSUMED minecraft:oak_log[axis=x]\nOK CONSUMED unavailable\n",
                "OK CONSUMED unavailable\nOK CONSUMED minecraft:air\nOK DISABLE\nOK STOP\n"
            ),
        );
    }

    #[test]
    fn furnace_stamp_rejects_an_edited_or_replaced_chunk_without_loading_it() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let pos = BlockPos::new(1, 3, 5);
        let chunk = pos.chunk();
        let other = BlockPos::new(2, 5, 5);
        let mut chunks = Chunks::default();
        assert!(chunks.furnace_stamp_is_current(pos, None));
        assert!(chunks.load(chunk, 0, &world));
        let stamp = chunks.light_status(chunk).unwrap().stamp;
        assert!(chunks.furnace_stamp_is_current(pos, Some(stamp)));
        assert!(chunks.set_block(other, BlockState::AIR).is_some());
        assert!(
            chunks.furnace_stamp_is_current(pos, Some(stamp)),
            "a no-op is not a revision"
        );
        assert!(
            chunks
                .set_block(other, BlockState::default_of("stone").unwrap())
                .is_some()
        );
        assert!(!chunks.furnace_stamp_is_current(pos, Some(stamp)));
        let before_unload = chunks.light_status(chunk).unwrap().stamp;
        assert!(chunks.furnace_stamp_is_current(pos, Some(before_unload)));
        chunks.map.remove(&chunk);
        assert!(!chunks.furnace_stamp_is_current(pos, Some(before_unload)));
        assert_eq!(chunks.len(), 0, "validating a projection must not reload a chunk");
        assert!(chunks.load(chunk, 1, &world));
        assert!(!chunks.furnace_stamp_is_current(pos, Some(before_unload)));
        assert!(chunks.furnace_stamp_is_current(pos, None));
    }

    #[test]
    fn native_two_part_preflight_observes_and_revalidates_one_real_holder() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let mut chunks = Chunks::default();
        let bottom = BlockPos::new(8, 24, 8);
        let top = bottom.relative(morecore_types::Direction::Up);
        let chunk = bottom.chunk();
        let ctx = PlaceContext {
            clicked: bottom.relative(morecore_types::Direction::Down),
            face: morecore_types::Direction::Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: OVERWORLD_MIN_Y,
            max_y: OVERWORLD_MIN_Y + OVERWORLD_HEIGHT as i32 - 1,
        };
        let dim = Dimension::Overworld;
        let stone = BlockState::default_of("stone").unwrap();
        assert!(chunks.prepare_loaded_oak_door(dim, &ctx).is_none());
        assert_eq!(chunks.len(), 0);
        assert!(chunks.load(chunk, 0, &world));
        assert!(chunks.set_block(ctx.clicked, stone).is_some());
        let prepared = chunks.prepare_loaded_oak_door(dim, &ctx).unwrap();
        for ((pos, previous, next), (expected, half)) in
            prepared.parts.iter().zip([(bottom, "lower"), (top, "upper")])
        {
            assert_eq!((*pos, *previous), (expected, BlockState::AIR));
            assert_eq!(next.block().name, "oak_door");
            assert_eq!(next.get("half"), Some(half));
            assert_eq!(chunks.loaded_terrain_block(*pos), Some(BlockState::AIR));
        }
        assert!(chunks.loaded_oak_door_is_current(&prepared));
        let proposal = chunks.stage_loaded_oak_door(&prepared).unwrap();
        assert_eq!(proposal.base, prepared.stamp);
        assert_eq!(proposal.revision, prepared.stamp.revision + 2);
        for (pos, old, next) in prepared.parts {
            assert_eq!(proposal.stored.chunk().block(pos.x & 15, pos.y, pos.z & 15), next);
            assert_eq!(chunks.loaded_terrain_block(pos), Some(old));
        }
        assert!(chunks.loaded_oak_door_is_current(&prepared));
        chunks.map.get_mut(&chunk).unwrap().revision = u64::MAX - 1;
        let overflow = chunks.prepare_loaded_oak_door(dim, &ctx).unwrap();
        assert!(chunks.stage_loaded_oak_door(&overflow).is_none());
        assert_eq!(chunks.loaded_terrain_block(bottom), Some(BlockState::AIR));
        assert_eq!(chunks.loaded_terrain_block(top), Some(BlockState::AIR));
        chunks.map.get_mut(&chunk).unwrap().revision = prepared.stamp.revision;

        assert!(chunks.prepare_loaded_oak_door(Dimension::Nether, &ctx).is_none());
        let build_limit = PlaceContext {
            max_y: bottom.y,
            ..ctx
        };
        assert!(chunks.prepare_loaded_oak_door(dim, &build_limit).is_none());

        // Door hinge sampling reaches an adjacent holder here. Even if its
        // fallback air would be usable, an unloaded read invalidates the plan.
        let edge = PlaceContext {
            clicked: BlockPos::new(15, 23, 8),
            ..ctx
        };
        assert!(chunks.set_block(edge.clicked, stone).is_some());
        let mut fallback_only = FxHashMap::default();
        fallback_only.insert(edge.clicked, stone);
        let item = ItemBlock::Block(morecore_data::block::block_by_name("oak_door").unwrap());
        assert_eq!(place(&mut fallback_only, item, &edge).unwrap().parts.len(), 2);
        assert!(chunks.prepare_loaded_oak_door(dim, &edge).is_none());
        assert_eq!(chunks.len(), 1);
        let neighbor = ChunkPos::new(1, 0);
        assert!(chunks.load(neighbor, 0, &world));
        assert!(chunks.prepare_loaded_oak_door(dim, &edge).is_none());
        chunks.map.remove(&neighbor).unwrap();
        let prepared = chunks.prepare_loaded_oak_door(dim, &ctx).unwrap();
        assert!(chunks.set_block(top, stone).is_some());
        assert!(!chunks.loaded_oak_door_is_current(&prepared));
        assert!(chunks.stage_loaded_oak_door(&prepared).is_none());
        // Even if presented with the current stamp, the old upper cell differs.
        let (stamp, _) = chunks.loaded_plugin_view(dim, chunk).unwrap();
        assert!(!chunks.loaded_oak_door_is_current(&OakDoorPreflight { stamp, ..prepared }));

        assert!(chunks.set_block(top, BlockState::AIR).is_some());
        let prepared = chunks.prepare_loaded_oak_door(dim, &ctx).unwrap();
        let previous = chunks.map.remove(&chunk).unwrap();
        assert!(!chunks.loaded_oak_door_is_current(&prepared));
        assert!(chunks.stage_loaded_oak_door(&prepared).is_none());
        assert_eq!(chunks.len(), 0);
        assert!(chunks.load(chunk, 1, &world));
        let replacement = chunks.map.get_mut(&chunk).unwrap();
        // Keep terrain and revision identical, changing only holder incarnation.
        replacement.stored = previous.stored;
        replacement.revision = previous.revision;
        assert!(!chunks.loaded_oak_door_is_current(&prepared));
        assert!(chunks.stage_loaded_oak_door(&prepared).is_none());
        assert!(chunks.loaded_oak_door_is_current(&chunks.prepare_loaded_oak_door(dim, &ctx).unwrap()));
    }

    #[test]
    fn native_door_proposal_preserves_durable_source_and_retained_metadata() {
        use super::super::world_disk::WorldDisk;
        use morecore_nbt::{ReadLimits, read_named, write_named};
        use morecore_world::{HeightmapKind, chunk_nbt::ChunkNbt};

        let temp = TestDir::new();
        let dim = Dimension::Overworld;
        let home = ChunkPos::new(0, 0);
        let biome = FlatSettings::default().biome;
        let bottom = BlockPos::new(8, 24, 8);
        let support = BlockPos::new(8, 23, 8);
        let ctx = PlaceContext {
            clicked: support,
            face: morecore_types::Direction::Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: dim.min_y(),
            max_y: dim.min_y() + dim.height() as i32 - 1,
        };
        let mut initial = world().generator.generate(home);
        initial.set_block(
            support.x,
            support.y,
            support.z,
            BlockState::default_of("stone").unwrap(),
        );
        let encoded = ChunkNbt::from_chunk(initial).encode().unwrap();
        let (name, mut nbt) = read_named(&mut encoded.as_slice(), ReadLimits::default()).unwrap();
        nbt.insert("MoreCoreFixtureOpaque", "preserve");
        let mut tagged = Vec::new();
        write_named(&mut tagged, &name, &nbt).unwrap();
        let doc =
            ChunkNbt::decode_in_dimension(&tagged, home, dim.min_y(), dim.height(), biome, dim).unwrap();

        let mut disk = WorldDisk::open(&temp.0).unwrap();
        disk.save_chunk(&mut StoredChunk::from_fixture_document(doc))
            .unwrap();
        let region = temp.0.join("region/r.0.0.mca");
        let durable = std::fs::read(&region).unwrap();
        let retained = disk
            .load_chunk(home, dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let old_encoded = retained.fixture_document().encode().unwrap();
        let before = retained.snapshot();
        let mut holders = Chunks::default();
        assert!(holders.insert_stored(retained, 0));
        holders.take_light_changes().for_each(drop);
        let prepared = holders.prepare_loaded_oak_door(dim, &ctx).unwrap();
        let proposal = holders.stage_loaded_oak_door(&prepared).unwrap();
        let edited = proposal.stored.fixture_document().encode().unwrap();
        let (_, new_nbt) = read_named(&mut edited.as_slice(), ReadLimits::default()).unwrap();
        assert_eq!(
            new_nbt.get("MoreCoreFixtureOpaque"),
            nbt.get("MoreCoreFixtureOpaque")
        );
        let decoded =
            ChunkNbt::decode_in_dimension(&edited, home, dim.min_y(), dim.height(), biome, dim).unwrap();
        for kind in HeightmapKind::ALL {
            assert_eq!(
                decoded.chunk().heightmap(kind),
                proposal.stored.chunk().heightmap(kind)
            );
            for column in 0..256 {
                if column != 8 + 8 * 16 {
                    assert_eq!(
                        decoded.chunk().heightmap(kind)[column],
                        before.heightmap(kind)[column]
                    );
                }
            }
        }
        assert_eq!(decoded.chunk().height_at(HeightmapKind::WorldSurface, 8, 8), 26);
        for (pos, _, next) in prepared.parts {
            assert_eq!(decoded.chunk().block(pos.x, pos.y, pos.z), next);
        }
        let mut bad = prepared;
        bad.parts[1].1 = BlockState::default_of("stone").unwrap();
        assert!(holders.stage_loaded_oak_door(&bad).is_none());
        assert_eq!(
            holders.map[&home].stored.fixture_document().encode().unwrap(),
            old_encoded
        );
        assert!(Arc::ptr_eq(&before, &holders.map[&home].stored.snapshot()));
        assert!(holders.take_light_changes().next().is_none());
        assert!(!holders.has_unsaved());
        assert!(holders.prepare_saves(1).is_empty());
        assert_eq!(std::fs::read(region).unwrap(), durable);
        assert_eq!(holders.loaded_terrain_block(bottom), Some(BlockState::AIR));
    }

    #[test]
    fn native_oak_door_stage_requires_live_owner_and_budgeted_snapshot() {
        use crate::{
            plugin_block_place::PlacementOwner,
            plugin_coordination::{BlockPlaceDecision, PluginCoordination, ScopedBlockPlaceError},
            plugin_event_interest::{EventInterest, EventKind},
            plugin_gate::Actor,
            plugin_parking::RegionId,
        };
        let mut chunks = Chunks::default();
        let dim = Dimension::Overworld;
        let support = BlockPos::new(8, 23, 8);
        let chunk = support.chunk();
        let mut coordinator = PluginCoordination::default();
        let actor = Actor(1);
        let region = RegionId(1);
        let peer = RegionId(2);
        coordinator.enter(actor).unwrap();
        let ticket = coordinator.park(actor, region, &[(peer, false)]).unwrap();
        let owner = PlacementOwner {
            actor,
            ticket,
            region,
        };
        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        assert!(chunks.load(chunk, 0, &world()));
        let stone = BlockState::default_of("stone").unwrap();
        assert!(chunks.set_block(support, stone).is_some());
        let ctx = PlaceContext {
            clicked: support,
            face: morecore_types::Direction::Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: dim.min_y(),
            max_y: 100,
        };
        let prepare = |c: &Chunks| c.prepare_loaded_oak_door(dim, &ctx).unwrap();
        assert!(
            chunks
                .admit_loaded_oak_door(&coordinator, owner, prepare(&chunks))
                .is_none()
        );
        assert!(coordinator.parked(ticket, peer));
        let foreign = PlacementOwner {
            region: RegionId(3),
            ..owner
        };
        assert!(
            chunks
                .admit_loaded_oak_door(&coordinator, foreign, prepare(&chunks))
                .is_none()
        );
        let arm = |c: &Chunks, k: &PluginCoordination| c.admit_loaded_oak_door(k, owner, prepare(c)).unwrap();
        let armed = arm(&chunks, &coordinator);
        let stamp = armed.prepared.stamp;
        let y24 = BlockPos::new(8, 24, 8);
        let y25 = BlockPos::new(8, 25, 8);
        use super::super::inventory::Inventory;
        use morecore_protocol::packets::play::{Hand, ItemStack};
        let item = morecore_data::item_by_name("oak_door").unwrap();
        let held = ItemStack::new(item, 2);
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(held), None);
        let debit = chunks
            .reserve_oak_door_debit(&coordinator, &armed, &inventory)
            .unwrap();
        let proposal = chunks
            .dispatch_and_stage_oak_door(&mut coordinator, armed, &interest, |read| {
                assert!(read.read(stamp, y24).is_some());
                assert!(read.read(stamp, y25).is_some());
                assert!(read.read(stamp, y25).is_none());
                Ok::<_, ()>(BlockPlaceDecision::Proceed)
            })
            .unwrap()
            .unwrap();
        assert_eq!(
            proposal.proposal.stored.chunk().block(8, 24, 8).get("half"),
            Some("lower")
        );
        assert_eq!(chunks.loaded_terrain_block(y24), Some(BlockState::AIR));
        let preparation = chunks
            .prepare_oak_door_commit(&coordinator, proposal, debit, &inventory)
            .unwrap();
        assert_eq!(preparation.debit.stack(), ItemStack::new(item, 1));
        assert_eq!(
            preparation
                .approved
                .proposal
                .stored
                .chunk()
                .block(8, 25, 8)
                .get("half"),
            Some("upper")
        );
        assert_eq!(inventory.get(inventory.selected_slot()), Some(held));
        let rehearsal = chunks
            .rehearse_oak_door_commit(&coordinator, preparation, &inventory)
            .unwrap();
        assert_eq!(rehearsal.hand_after, Some(ItemStack::new(item, 1)));
        assert_eq!(
            rehearsal.terrain.stored.chunk().block(8, 24, 8).get("half"),
            Some("lower")
        );
        assert_eq!(
            rehearsal.terrain.stored.chunk().block(8, 25, 8).get("half"),
            Some("upper")
        );
        assert_eq!(inventory.get(inventory.selected_slot()), Some(held));
        let armed = arm(&chunks, &coordinator);
        let debit = chunks
            .reserve_oak_door_debit(&coordinator, &armed, &inventory)
            .unwrap();
        let proposal = chunks
            .dispatch_and_stage_oak_door(&mut coordinator, armed, &interest, |_| {
                Ok::<_, ()>(BlockPlaceDecision::Proceed)
            })
            .unwrap()
            .unwrap();
        let prepared = chunks
            .prepare_oak_door_commit(&coordinator, proposal, debit, &inventory)
            .unwrap();
        // Recreate the same count and type after a real debit; generation differs.
        inventory.consume(Hand::Main);
        assert_eq!(inventory.insert_plain(ItemStack::new(item, 1)), None);
        assert_eq!(inventory.get(inventory.selected_slot()), Some(held));
        assert!(
            chunks
                .rehearse_oak_door_commit(&coordinator, prepared, &inventory)
                .is_none()
        );
        assert_eq!(inventory.get(inventory.selected_slot()), Some(held));
        assert_eq!(chunks.loaded_terrain_block(y24), Some(BlockState::AIR));
        assert_eq!(chunks.loaded_terrain_block(y25), Some(BlockState::AIR));
        let armed = arm(&chunks, &coordinator);
        assert!(
            chunks
                .dispatch_and_stage_oak_door(&mut coordinator, armed, &interest, |_| {
                    Ok::<_, ()>(BlockPlaceDecision::Cancelled)
                })
                .unwrap()
                .is_none()
        );
        let armed = arm(&chunks, &coordinator);
        assert!(chunks.set_block(y25, stone).is_some());
        assert!(
            chunks
                .dispatch_and_stage_oak_door::<()>(&mut coordinator, armed, &interest, |_| panic!(
                    "stale callback"
                ))
                .unwrap()
                .is_none()
        );
        assert!(chunks.set_block(y25, BlockState::AIR).is_some());
        let armed = arm(&chunks, &coordinator);
        coordinator.release(actor, ticket).unwrap();
        assert!(matches!(
            chunks.dispatch_and_stage_oak_door::<()>(&mut coordinator, armed, &interest, |_| panic!(
                "released callback"
            )),
            Err(ScopedBlockPlaceError::NotAdmitted)
        ));
    }

    #[test]
    #[ignore = "requires an explicitly verified JDK and compiled repository-owned worker"]
    fn owned_java_decides_only_on_admitted_native_two_cell_snapshot() {
        use crate::{
            plugin_block_place::PlacementOwner,
            plugin_coordination::{BlockPlaceDecision, PluginCoordination, ScopedBlockPlaceError},
            plugin_event_interest::{EventInterest, EventKind},
            plugin_gate::Actor,
            plugin_parking::RegionId,
        };
        use std::{path::PathBuf, time::Duration};

        let java = PathBuf::from(std::env::var_os("MC_OWNED_DISPATCH_JAVA").unwrap());
        let classes = PathBuf::from(std::env::var_os("MC_OWNED_DISPATCH_CLASSES").unwrap());
        let mut chunks = Chunks::default();
        let dim = Dimension::Overworld;
        let support = BlockPos::new(8, 23, 8);
        let chunk = support.chunk();
        let mut coordinator = PluginCoordination::default();
        let actor = Actor(1);
        let region = RegionId(1);
        coordinator.enter(actor).unwrap();
        let ticket = coordinator.park(actor, region, &[]).unwrap();
        let owner = PlacementOwner {
            actor,
            ticket,
            region,
        };
        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        assert!(chunks.load(chunk, 0, &world()));
        let stone = BlockState::default_of("stone").unwrap();
        assert!(chunks.set_block(support, stone).is_some());
        let ctx = PlaceContext {
            clicked: support,
            face: morecore_types::Direction::Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: dim.min_y(),
            max_y: 100,
        };
        let arm = |c: &Chunks, k: &PluginCoordination| {
            let prepared = c.prepare_loaded_oak_door(dim, &ctx).unwrap();
            c.admit_loaded_oak_door(k, owner, prepared).unwrap()
        };
        let y24 = BlockPos::new(8, 24, 8);
        let y25 = BlockPos::new(8, 25, 8);
        let mut approved = None;
        for (command, strict_request, expected) in [
            ("41 allow", 41, Some(BlockPlaceDecision::Proceed)),
            ("42 cancel", 42, Some(BlockPlaceDecision::Cancelled)),
            ("43 allow", 41, None),
        ] {
            let armed = arm(&chunks, &coordinator);
            let stamp = armed.prepared.stamp;
            let result = chunks.dispatch_and_stage_oak_door(&mut coordinator, armed, &interest, |read| {
                assert!(read.read(stamp, BlockPos::new(16, 24, 8)).is_none());
                let lower = read.read(stamp, y24).ok_or("missing lower")?;
                let upper = read.read(stamp, y25).ok_or("missing upper")?;
                assert!(read.read(stamp, y25).is_none());
                let frames = format!("HELLO J0-1\nLOAD\nENABLE\nEVENT join\nBLOCKDATA {}\nBLOCKDATA {}\nBLOCKDATA exhausted\nBLOCKPLACE {command}\nDISABLE\nSTOP\n", lower.block_data, upper.block_data);
                let (success, output) = owned_worker_batch::run_worker(
                    &java, &classes, frames.as_bytes(), Duration::from_secs(8), false,
                ).map_err(|_| "worker failed")?.ok_or("worker timed out")?;
                if !success {
                    return Err("worker failed");
                }
                let output = String::from_utf8(output).map_err(|_| "invalid output")?.replace("\r\n", "\n");
                let strict = |decision| format!("OK READY\nOK LOAD\nOK ENABLE\nOK EVENT join\nOK CONSUMED minecraft:air\nOK CONSUMED minecraft:air\nOK CONSUMED exhausted\nOK BLOCKPLACE {strict_request} {decision}\nOK DISABLE\nOK STOP\n");
                if output == strict("proceed") {
                    Ok(BlockPlaceDecision::Proceed)
                } else if output == strict("cancelled") {
                    Ok(BlockPlaceDecision::Cancelled)
                } else {
                    Err("uncorrelated or invalid worker transcript")
                }
            });
            match expected {
                Some(BlockPlaceDecision::Proceed) => {
                    let staged = result.unwrap().unwrap();
                    assert_eq!(
                        staged.proposal.stored.chunk().block(8, 24, 8).get("half"),
                        Some("lower")
                    );
                    assert_eq!(
                        staged.proposal.stored.chunk().block(8, 25, 8).get("half"),
                        Some("upper")
                    );
                    approved = Some(staged);
                }
                Some(BlockPlaceDecision::Cancelled) => assert!(result.unwrap().is_none()),
                None => assert!(matches!(
                    result,
                    Err(ScopedBlockPlaceError::Listener(
                        "uncorrelated or invalid worker transcript"
                    ))
                )),
            }
            assert_eq!(chunks.loaded_terrain_block(y24), Some(BlockState::AIR));
            assert_eq!(chunks.loaded_terrain_block(y25), Some(BlockState::AIR));
        }

        use crate::plugin_block_place::PlacementError;
        let approved = approved.unwrap();
        assert_eq!(
            chunks.recheck_admitted_oak_door_proposal(&coordinator, &approved),
            Ok(())
        );
        let base = approved.proposal.base;
        let previous = chunks.map.remove(&chunk).unwrap();
        assert!(chunks.load(chunk, 1, &world()));
        let replacement = chunks.map.get_mut(&chunk).unwrap();
        replacement.revision = previous.revision;
        replacement.stored = previous.stored;
        let (same_terrain_stamp, _) = chunks.loaded_plugin_view(dim, chunk).unwrap();
        assert_eq!(same_terrain_stamp.revision, base.revision);
        assert_ne!(same_terrain_stamp.incarnation, base.incarnation);
        assert_eq!(chunks.loaded_terrain_block(y24), Some(BlockState::AIR));
        assert_eq!(chunks.loaded_terrain_block(y25), Some(BlockState::AIR));
        assert_eq!(
            chunks.recheck_admitted_oak_door_proposal(&coordinator, &approved),
            Err(PlacementError::StaleSnapshot)
        );

        let armed = arm(&chunks, &coordinator);
        assert!(chunks.set_block(y25, stone).is_some());
        assert!(
            chunks
                .dispatch_and_stage_oak_door::<()>(&mut coordinator, armed, &interest, |_| panic!(
                    "stale snapshot reached worker"
                ))
                .unwrap()
                .is_none()
        );
        assert!(chunks.set_block(y25, BlockState::AIR).is_some());
        let armed = arm(&chunks, &coordinator);
        coordinator.release(actor, ticket).unwrap();
        assert_eq!(
            chunks.recheck_admitted_oak_door_proposal(&coordinator, &approved),
            Err(PlacementError::NotAdmitted)
        );
        assert!(matches!(
            chunks.dispatch_and_stage_oak_door::<()>(&mut coordinator, armed, &interest, |_| panic!(
                "released ticket reached worker"
            )),
            Err(ScopedBlockPlaceError::NotAdmitted)
        ));
    }

    #[test]
    fn loaded_plugin_view_borrows_one_real_holder_and_never_opens_missing_terrain() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let mut chunks = Chunks::default();
        let pos = BlockPos::new(-1, 25, -1);
        let chunk = pos.chunk();
        let foreign = ChunkPos::new(0, -1);
        assert!(chunks.loaded_plugin_view(Dimension::Overworld, chunk).is_none());
        assert_eq!(chunks.len(), 0);
        assert!(chunks.insert_placeholder(foreign, 0, &world));
        assert!(chunks.loaded_plugin_view(Dimension::Overworld, foreign).is_none());
        assert_eq!(chunks.len(), 1);
        assert!(chunks.load(chunk, 0, &world));
        assert!(chunks.loaded_plugin_view(Dimension::Nether, chunk).is_none());
        let (original, view) = chunks.loaded_plugin_view(Dimension::Overworld, chunk).unwrap();
        assert_eq!(
            chunks.light_status(chunk).unwrap().stamp,
            TerrainStamp(original.incarnation, original.revision)
        );
        assert_eq!(view.read(original, pos).unwrap().block_data, "minecraft:air");
        assert!(view.read(original, BlockPos::new(0, 25, -1)).is_none());

        let stone = BlockState::default_of("stone").unwrap();
        assert!(chunks.set_block(pos, stone).is_some());
        let (edited, view) = chunks.loaded_plugin_view(Dimension::Overworld, chunk).unwrap();
        assert_eq!(edited.incarnation, original.incarnation);
        assert_ne!(edited.revision, original.revision);
        assert!(view.read(original, pos).is_none());
        assert_eq!(view.read(edited, pos).unwrap().block_data, "minecraft:stone");

        chunks.map.remove(&chunk);
        assert!(chunks.loaded_plugin_view(Dimension::Overworld, chunk).is_none());
        assert_eq!(chunks.len(), 1);
        assert!(chunks.load(chunk, 1, &world));
        let (replacement, view) = chunks.loaded_plugin_view(Dimension::Overworld, chunk).unwrap();
        assert_ne!(replacement.incarnation, original.incarnation);
        assert_eq!(replacement.revision, original.revision);
        assert!(view.read(original, pos).is_none());
        assert_eq!(view.read(replacement, pos).unwrap().block_data, "minecraft:air");
        assert_eq!(chunks.len(), 2);
    }

    #[test]
    fn loaded_terrain_biomes_are_observed_without_loading_or_clamping() {
        let desert = morecore_data::biome_by_name("desert").unwrap();
        let world = WorldInfo::flat_overworld(FlatSettings {
            biome: desert,
            ..FlatSettings::default()
        });
        let mut chunks = Chunks::default();
        let lower_edge = BlockPos::new(-16, world.min_y(), -9);
        let upper_edge = BlockPos::new(-16, world.max_y(), -9);
        let placeholder = BlockPos::new(0, world.min_y(), 0);

        assert_eq!(chunks.loaded_terrain_biome(lower_edge), None);
        assert!(chunks.insert_placeholder(placeholder.chunk(), 0, &world));
        assert_eq!(chunks.loaded_terrain_biome(placeholder), None);
        assert!(chunks.load(lower_edge.chunk(), 0, &world));
        assert_eq!(chunks.loaded_terrain_biome(lower_edge), Some(desert));
        assert_eq!(chunks.loaded_terrain_biome(upper_edge), Some(desert));
        assert_eq!(
            chunks.loaded_terrain_biome(BlockPos::new(-17, world.min_y(), -9)),
            None
        );
        assert_eq!(
            chunks.loaded_terrain_biome(BlockPos::new(-16, world.min_y() - 1, -9)),
            None
        );
        assert_eq!(
            chunks.loaded_terrain_biome(BlockPos::new(-16, world.max_y() + 1, -9)),
            None
        );
        assert_eq!(chunks.len(), 2);
    }

    #[test]
    fn bounded_simulation_pin_stays_with_holder_across_split_and_merge() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let pinned = BlockPos::new(-16, 5, -9).chunk();
        let other = BlockPos::new(1, 5, 2).chunk();
        let mut chunks = Chunks::default();
        assert!(chunks.pin_simulation(pinned).is_none());
        assert!(chunks.load(pinned, 0, &world));
        assert!(chunks.load(other, 0, &world));
        let mut pins: Vec<_> = (0..64).map(|_| chunks.pin_simulation(pinned).unwrap()).collect();
        assert!(chunks.pin_simulation(pinned).is_none());
        assert_eq!(chunks.viewer_count(pinned), 0);
        let mut moved = chunks.split_off(|pos| pos == pinned);
        let pin = chunks.release_simulation(pins.pop().unwrap()).unwrap_err();
        assert_eq!(chunks.unload_unused(UNLOAD_DELAY_TICKS), vec![other]);
        assert!(moved.unload_unused(UNLOAD_DELAY_TICKS).is_empty());
        moved.release_simulation(pin).unwrap();
        pins.push(moved.pin_simulation(pinned).unwrap());
        chunks.absorb(moved);
        for pin in pins.drain(..63) {
            chunks.release_simulation(pin).unwrap();
        }
        assert!(chunks.unload_unused(UNLOAD_DELAY_TICKS + 1).is_empty());
        chunks.release_simulation(pins.pop().unwrap()).unwrap();
        assert_eq!(chunks.unload_unused(UNLOAD_DELAY_TICKS + 1), vec![pinned]);
    }

    #[test]
    fn natural_crop_index_cursors_move_with_chunks_and_never_pin_unloads() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let mut chunks = Chunks::default();
        let a = BlockPos::new(-16, 5, -9);
        let b = BlockPos::new(1, 5, 2);
        let c = BlockPos::new(2, 5, 2);
        let seedling = BlockState::parse("wheat[age=0]").unwrap();
        let mature = BlockState::parse("wheat[age=7]").unwrap();
        assert!(chunks.load(a.chunk(), 0, &world));
        assert!(chunks.load(b.chunk(), 0, &world));

        // Index insertion alone does not dirty the terrain or add a viewer.
        for pos in [c, a, b] {
            chunks.index_crop_edit(pos, seedling, false);
        }
        let first = std::array::from_fn::<_, 4, _>(|_| chunks.next_crop_candidate());
        assert_eq!(first, [Some(a), Some(b), Some(a), Some(c)]);
        let mut other = chunks.split_off(|chunk| chunk == a.chunk());
        assert_eq!(other.next_crop_candidate(), Some(a));
        assert_eq!(chunks.next_crop_candidate(), Some(b));
        other.index_crop_edit(a, mature, false);
        assert!(!other.has_crop_candidates());
        other.index_crop_edit(a, seedling, false);
        chunks.absorb(other);
        assert!(chunks.has_crop_candidates());
        let gone = chunks.unload_unused(UNLOAD_DELAY_TICKS);
        assert!(gone.contains(&a.chunk()) && gone.contains(&b.chunk()));
        assert!(!chunks.has_crop_candidates());
        assert_eq!(chunks.next_crop_candidate(), None);
    }

    #[test]
    fn beetroot_age_three_is_removed_from_natural_growth_index() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let mut chunks = Chunks::default();
        let pos = BlockPos::new(1, 5, 2);
        assert!(chunks.load(pos.chunk(), 0, &world));
        for age in 0..=3 {
            let state = BlockState::parse(&format!("beetroots[age={age}]")).unwrap();
            chunks.index_crop_edit(pos, state, false);
            assert_eq!(chunks.next_crop_candidate(), (age < 3).then_some(pos));
        }
    }

    #[test]
    fn wart_candidates_move_between_regions_and_stop_at_maturity_or_unload() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let mut chunks = Chunks::default();
        let a = BlockPos::new(-16, 5, -9);
        let b = BlockPos::new(1, 5, 2);
        let seedling = BlockState::parse("nether_wart[age=0]").unwrap();
        let mature = BlockState::parse("nether_wart[age=3]").unwrap();
        for pos in [a, b] {
            assert!(chunks.load(pos.chunk(), 0, &world));
            chunks.index_lightless_crop_edit(pos, seedling);
            chunks.index_crop_edit(pos, seedling, false);
        }
        assert!(!chunks.has_crop_candidates());
        let mut other = chunks.split_off(|chunk| chunk == a.chunk());
        assert_eq!(other.next_lightless_crop_candidate(), Some(a));
        assert_eq!(chunks.next_lightless_crop_candidate(), Some(b));
        other.index_lightless_crop_edit(a, mature);
        assert!(!other.has_lightless_crop_candidates());
        other.index_lightless_crop_edit(a, seedling);
        chunks.absorb(other);
        assert!(chunks.has_lightless_crop_candidates());
        chunks.unload_unused(UNLOAD_DELAY_TICKS);
        assert!(!chunks.has_lightless_crop_candidates());
    }

    #[test]
    fn farmland_index_moves_and_unloads_independently_of_crops() {
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let mut chunks = Chunks::default();
        let a = BlockPos::new(-16, 5, -9);
        let b = BlockPos::new(1, 5, 2);
        let farmland = BlockState::parse("farmland[moisture=0]").unwrap();
        for pos in [a, b] {
            chunks.load(pos.chunk(), 0, &world);
            chunks.index_farmland_edit(pos, farmland);
        }
        assert!(!chunks.has_crop_candidates());
        let mut other = chunks.split_off(|chunk| chunk == a.chunk());
        assert_eq!(other.next_farmland_candidate(), Some(a));
        assert_eq!(chunks.next_farmland_candidate(), Some(b));
        other.index_farmland_edit(a, BlockState::AIR);
        assert!(!other.has_farmland_candidates());
        other.index_farmland_edit(a, farmland);
        chunks.absorb(other);
        let gone = chunks.unload_unused(UNLOAD_DELAY_TICKS);
        assert!(gone.contains(&a.chunk()) && gone.contains(&b.chunk()));
        assert!(!chunks.has_farmland_candidates());
    }

    #[test]
    fn natural_crop_overtop_reads_authoritative_terrain_height() {
        let mut chunks = Chunks::default();
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let pos = BlockPos::new(3, 5, 5);
        let crop = BlockState::parse("potatoes[age=0]").unwrap();
        let stone = BlockState::parse("stone").unwrap();
        let cover = BlockPos::new(3, 7, 5);
        assert!(!chunks.loaded_surface_open_sky(pos));
        assert!(chunks.load(pos.chunk(), 0, &world));
        chunks.set_block(pos, crop).unwrap();
        assert!(chunks.loaded_surface_open_sky(pos));
        chunks.set_block(cover, stone).unwrap();
        assert!(!chunks.loaded_surface_open_sky(pos));
        chunks.set_block(cover, BlockState::AIR).unwrap();
        assert!(chunks.loaded_surface_open_sky(pos));
    }

    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!(
                "mc-chunk-holder-test-{}-{}",
                std::process::id(),
                next_stamp()
            )))
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn world() -> WorldInfo {
        WorldInfo::flat_overworld(FlatSettings::default())
    }

    #[test]
    fn nearby_portals_are_indexed_and_revalidated_after_edits() {
        let w = world();
        let mut chunks = Chunks::default();
        let center = BlockPos::new(-16, 4, -1);
        let west = center.offset(-1, 0, 0);
        let east = center.offset(1, 0, 0);
        let portal_x = BlockState::parse("nether_portal[axis=x]").unwrap();
        let portal_z = BlockState::parse("nether_portal[axis=z]").unwrap();
        let obsidian = BlockState::default_of("obsidian").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(
            chunks.nether_portal_exit_near(center, 16, ProtocolVersion::V1_21_11),
            None
        );
        for p in [west, east] {
            assert!(chunks.load(p.chunk(), 0, &w));
            assert!(chunks.map[&p.chunk()].nether_portals.is_empty());
            chunks.set_block(p.offset(0, -1, 0), obsidian).unwrap();
            chunks.set_block(p, portal_x).unwrap();
            chunks.set_block(p.offset(0, 1, 0), portal_z).unwrap();
        }
        assert_eq!(
            chunks.nether_portal_exit_near(center, 1, ProtocolVersion::V1_21_11),
            Some(west)
        );
        chunks.set_block(west.offset(0, 1, 0), stone).unwrap();
        assert_eq!(
            chunks.nether_portal_exit_near(center, 1, ProtocolVersion::V1_21_11),
            Some(east)
        );
        chunks.set_block(east.offset(0, -1, 0), BlockState::AIR).unwrap();
        assert_eq!(
            chunks.nether_portal_exit_near(center, 16, ProtocolVersion::V1_21_11),
            None
        );
        chunks.set_block(west.offset(0, 1, 0), BlockState::AIR).unwrap();
        assert_eq!(
            chunks.nether_portal_exit_near(center, 1, ProtocolVersion::V1_21_11),
            Some(west)
        );
        chunks.set_block(west, BlockState::AIR).unwrap();
        assert!(!chunks.map[&west.chunk()].nether_portals.contains(&west));
        assert_eq!(
            chunks.nether_portal_exit_near(center, 16, ProtocolVersion::V1_21_11),
            None
        );
        assert_eq!(
            chunks.nether_portal_exit_near(center, -1, ProtocolVersion::V1_21_11),
            None
        );
        assert_eq!(
            chunks.nether_portal_exit_near(BlockPos::new(i32::MIN, 4, 0), 16, ProtocolVersion::V1_21_11),
            None
        );
    }

    #[test]
    fn legacy_portal_search_chooses_nearest_usable_exit_in_same_region() {
        let w = world();
        let mut chunks = Chunks::default();
        let high = BlockPos::new(1, 255, 1);
        let low = high.offset(0, -1, 0);
        let portal = BlockState::default_of("nether_portal").unwrap();
        let base = BlockState::default_of("obsidian").unwrap();
        assert!(chunks.load(high.chunk(), 0, &w));
        chunks.set_block(low.offset(0, -1, 0), base).unwrap();
        chunks.set_block(low, portal).unwrap();
        // Separate X coordinates keep each portal's solid floor below it.
        let high = high.offset(1, 0, 0);
        chunks.set_block(high.offset(0, -1, 0), base).unwrap();
        chunks.set_block(high, portal).unwrap();
        assert_eq!(
            chunks.nether_portal_exit_near(high, 2, ProtocolVersion::V1_21_11),
            Some(high)
        );
        assert_eq!(
            chunks.nether_portal_exit_near(high, 2, ProtocolVersion::V1_16_5),
            Some(low)
        );
    }

    #[test]
    fn portal_index_covers_loaded_snapshots_and_configured_flat_scenery() {
        let p = BlockPos::new(-35, 4, -2);
        let portal = BlockState::default_of("nether_portal").unwrap();
        let mut flat = FlatSettings::default();
        flat.layers.push(morecore_world::flat::FlatLayer {
            block: portal,
            height: 1,
        });
        let w = WorldInfo::flat_overworld(flat);
        let mut generated = Chunks::default();
        assert!(generated.load(p.chunk(), 0, &w));
        assert_eq!(
            generated.nether_portal_exit_near(p, 0, ProtocolVersion::V1_21_11),
            Some(p)
        );
        assert_eq!(generated.unload_unused(UNLOAD_DELAY_TICKS), vec![p.chunk()]);
        assert_eq!(
            generated.nether_portal_exit_near(p, i32::MAX, ProtocolVersion::V1_21_11),
            None
        );

        let mut chunk = world().generator.generate(p.chunk());
        chunk.set_block(p.x & 15, p.y, p.z & 15, portal).unwrap();
        chunk.compact();
        let mut restored = Chunks::default();
        assert!(restored.insert_stored(StoredChunk::new(chunk), 0));
        assert_eq!(
            restored.nether_portal_exit_near(p, 0, ProtocolVersion::V1_21_11),
            Some(p)
        );
        let distant = p.offset(17, 0, 0);
        assert_eq!(
            restored.nether_portal_exit_near(distant, i32::MAX, ProtocolVersion::V1_21_11),
            None
        );
    }

    #[test]
    fn a_terrain_edit_does_not_replace_published_sky_before_the_worker() {
        let w = world();
        let mut chunks = Chunks::default();
        let roof = BlockPos::new(1, 6, 1);
        let pos = roof.chunk();
        assert!(chunks.load(pos, 0, &w));
        let before = chunks.light_status(pos).unwrap();
        assert!(!before.sky_nonflat);
        assert_eq!(chunks.light_snapshot(pos).unwrap().sky_light_at(1, 5, 1), 15);

        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(chunks.set_block(roof, stone), Some(BlockState::AIR));
        let after = chunks.light_status(pos).unwrap();
        assert_ne!(before.stamp, after.stamp);
        assert!(after.sky_nonflat);
        assert_eq!(chunks.light_snapshot(pos).unwrap().sky_light_at(1, 5, 1), 15);
        assert_eq!(chunks.take_light_changes().collect::<Vec<_>>(), [(pos, true)]);
    }

    #[test]
    fn opacity_change_without_block_type_change_enqueues_relight() {
        let w = world();
        let mut chunks = Chunks::default();
        let pos = BlockPos::new(1, 6, 1);
        assert!(chunks.load(pos.chunk(), 0, &w));
        let dry = BlockState::parse("oak_slab[type=bottom,waterlogged=false]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        assert_eq!(chunks.set_block(pos, dry), Some(BlockState::AIR));
        chunks.take_light_changes().for_each(drop);

        assert_eq!(chunks.set_block(pos, wet), Some(dry));
        assert_eq!(
            chunks.take_light_changes().collect::<Vec<_>>(),
            [(pos.chunk(), true)]
        );

        assert_eq!(chunks.set_block(pos, dry), Some(wet));
        assert_eq!(
            chunks.take_light_changes().collect::<Vec<_>>(),
            [(pos.chunk(), true)]
        );
    }

    #[test]
    fn changing_only_the_shape_enqueues_relight() {
        let mut chunks = Chunks::default();
        let pos = BlockPos::new(1, 16, 1);
        assert!(chunks.load(pos.chunk(), 0, &world()));
        let slab = |half| BlockState::parse(&format!("oak_slab[type={half},waterlogged=false]")).unwrap();
        let bottom = slab("bottom");
        let top = slab("top");
        assert_eq!(
            StateInfo::of(bottom.0).light_filter(),
            StateInfo::of(top.0).light_filter()
        );
        assert_eq!(chunks.set_block(pos, bottom), Some(BlockState::AIR));
        chunks.take_light_changes().for_each(drop);
        assert_eq!(chunks.set_block(pos, top), Some(bottom));
        assert_eq!(
            chunks.take_light_changes().collect::<Vec<_>>(),
            [(pos.chunk(), true)]
        );
    }

    #[test]
    fn copy_on_write_keeps_sent_snapshots() {
        let w = world();
        let mut c = Chunks::default();
        let pos = BlockPos::new(5, 10, -3);
        assert_eq!(c.block(pos), None, "not loaded");
        assert!(c.load(pos.chunk(), 0, &w));
        assert!(!c.load(pos.chunk(), 0, &w));
        let frames = c.frames(pos.chunk()).unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(c.set_block(pos, stone), Some(BlockState::AIR));
        // The snapshot handed out earlier is unchanged; a new one has the block.
        assert_eq!(frames.chunk().block(5, 10, 13), BlockState::AIR);
        let again = c.frames(pos.chunk()).unwrap();
        assert_eq!(again.chunk().block(5, 10, 13), stone);
        assert_eq!(c.block(pos), Some(stone));
        assert_eq!(c.set_block(BlockPos::new(0, 400, 0), stone), None);
    }

    #[test]
    fn unloads_only_unwatched_unchanged_chunks() {
        let w = world();
        let mut c = Chunks::default();
        let (a, b, changed) = (ChunkPos::new(0, 0), ChunkPos::new(1, 0), ChunkPos::new(5, 5));
        for pos in [a, b, changed] {
            c.load(pos, 0, &w);
        }
        c.add_viewer(a);
        let stone = BlockState::default_of("stone").unwrap();
        c.set_block(BlockPos::new(80, 10, 80), stone);
        // Setting a block to what it already is changes nothing.
        c.set_block(BlockPos::new(16, 10, 0), BlockState::AIR);
        assert!(c.unload_unused(10).is_empty());
        assert_eq!(c.unload_unused(UNLOAD_DELAY_TICKS + 1), vec![b]);
        assert!(c.is_loaded(a) && c.is_loaded(changed));
        c.remove_viewer(a, 100);
        assert_eq!(c.unload_unused(100 + UNLOAD_DELAY_TICKS), vec![a]);
        assert_eq!(c.block(BlockPos::new(80, 10, 80)), Some(stone));
    }

    #[test]
    fn failed_and_duplicate_results_do_not_clear_dirty_state_after_a_region_move() {
        let w = world();
        let mut a = Chunks::default();
        let one = BlockPos::new(0, 10, 0);
        let two = BlockPos::new(16, 10, 0);
        let stone = BlockState::default_of("stone").unwrap();
        assert!(a.load(one.chunk(), 0, &w));
        assert!(a.load(two.chunk(), 0, &w));
        assert_eq!(a.set_block(one, stone), Some(BlockState::AIR));
        let first = a.prepare_saves(1).pop().unwrap();
        assert!(a.prepare_saves(1).is_empty());
        assert_eq!(a.set_block(two, stone), Some(BlockState::AIR));

        let mut b = a.split_off(|pos| pos == one.chunk());
        assert!(a.has_unsaved() && b.has_unsaved());
        assert!(!a.apply_save(first.token, None));
        assert!(b.unload_unused(UNLOAD_DELAY_TICKS).is_empty());
        assert!(b.apply_save(first.token, None));
        let mut retry = b.prepare_saves(1).pop().unwrap();
        assert_ne!(retry.token, first.token);
        assert!(!b.apply_save(first.token, Some(first.stored)));

        a.absorb(b);
        let temp = TestDir::new();
        let mut disk = super::super::world_disk::WorldDisk::open(&temp.0).unwrap();
        disk.save_chunk(&mut retry.stored).unwrap();
        assert!(a.apply_save(retry.token, Some(retry.stored)));
        assert_eq!(a.unload_unused(UNLOAD_DELAY_TICKS), vec![one.chunk()]);
        assert_eq!(a.prepare_saves(1).pop().unwrap().token.pos, two.chunk());
    }

    #[test]
    fn owned_paired_terrain_and_inventory_fixture_refuses_mixed_disk_observations() {
        use super::super::{playerdata::PlayerData, world_disk::WorldDisk};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_types::GameMode;

        // Explicit owned before/after pair. This is not a journal, an admission
        // signal for normal survival placement, or an emergency save route.
        #[derive(Debug, PartialEq, Eq)]
        enum Observed {
            Before,
            After,
            Unconfirmed,
        }
        let block = BlockPos::new(0, 20, 0);
        let item = morecore_data::item_by_name("stone").unwrap();
        let state = BlockState::parse("stone").unwrap();
        let b = FlatSettings::default().biome;
        let uuid = 42;

        for terrain_first in [true, false] {
            let temp = TestDir::new();
            let mut disk = WorldDisk::open(&temp.0).unwrap();
            let mut terrain = StoredChunk::new(world().generator.generate(block.chunk()));
            let mut player = PlayerData::new(
                uuid,
                [0.0, 21.0, 0.0],
                [0.0, 0.0],
                GameMode::Survival,
                "minecraft:overworld",
            );
            player.inventory.set(36, Some(ItemStack::new(item, 2)));
            disk.save_chunk(&mut terrain).unwrap();
            disk.save_player(&player).unwrap();
            // The test changes one terrain record and one retained player record.
            let before = (
                terrain.fixture_document().encode().unwrap(),
                disk.load_player(uuid).unwrap().unwrap().encode().unwrap(),
            );
            let mut player = disk.load_player(uuid).unwrap().unwrap();
            player.inventory.set(36, Some(ItemStack::new(item, 1)));
            assert_eq!(terrain.edit_block(block, state), Some(BlockState::AIR));
            let after = (
                terrain.fixture_document().encode().unwrap(),
                player.encode().unwrap(),
            );
            let follow_disk = |disk: &mut WorldDisk| {
                let current = (
                    disk.load_chunk(block.chunk(), OVERWORLD_MIN_Y, OVERWORLD_HEIGHT, b)
                        .unwrap()
                        .unwrap()
                        .fixture_document()
                        .encode()
                        .unwrap(),
                    disk.load_player(uuid).unwrap().unwrap().encode().unwrap(),
                );
                if current == before {
                    Observed::Before
                } else if current == after {
                    Observed::After
                } else {
                    Observed::Unconfirmed
                }
            };
            assert_eq!(follow_disk(&mut disk), Observed::Before);
            if terrain_first {
                disk.save_chunk(&mut terrain).unwrap();
            } else {
                disk.save_player(&player).unwrap();
            }
            drop(disk);
            let mut disk = WorldDisk::open(&temp.0).unwrap();
            assert_eq!(follow_disk(&mut disk), Observed::Unconfirmed);
            if terrain_first {
                disk.save_player(&player).unwrap();
            } else {
                disk.save_chunk(&mut terrain).unwrap();
            }
            drop(disk);
            let mut disk = WorldDisk::open(&temp.0).unwrap();
            assert_eq!(follow_disk(&mut disk), Observed::After);
        }
    }

    #[test]
    fn owned_emergency_witness_reopens_only_healthy_pre_tick_terrain() {
        use super::super::{region_tick_fault, world_disk::WorldDisk};
        use morecore_world::anvil::RegionPos;

        // Private terrain-only fixture. Does not authorize a live snapshot,
        // player-dependent changes, journal writes or shared MCA updates.
        struct Witness {
            owner: u32,
            tick: u64,
            pos: ChunkPos,
            incarnation: u64,
            revision: u64,
            stored: StoredChunk,
        }
        impl Witness {
            fn capture(chunks: &Chunks, owner: u32, tick: u64, pos: ChunkPos, fenced: bool) -> Option<Self> {
                let h = chunks.map.get(&pos)?;
                if fenced || h.placeholder || h.pending.is_some() || !h.is_dirty() || h.ready_since.is_none()
                {
                    return None;
                }
                Some(Self {
                    owner,
                    tick,
                    pos,
                    incarnation: h.incarnation,
                    revision: h.revision,
                    stored: h.stored.clone(),
                })
            }

            fn consider<'a>(
                &'a self,
                chunks: &Chunks,
                owner: u32,
                tick: u64,
                faults: &[region_tick_fault::RegionTickFault],
            ) -> Option<&'a StoredChunk> {
                if self.owner != owner
                    || self.tick != tick
                    || faults
                        .iter()
                        .any(|f| f.tick != tick || f.dimension != Dimension::Overworld || f.region == owner)
                {
                    return None;
                }
                let h = chunks.map.get(&self.pos)?;
                if h.incarnation != self.incarnation || h.revision < self.revision || h.pending.is_some() {
                    return None;
                }
                Some(&self.stored)
            }
        }

        let temp = TestDir::new();
        let mut disk = WorldDisk::open(&temp.0).unwrap();
        let w = world();
        let bad = BlockPos::new(0, 10, 0);
        let healthy = BlockPos::new(64 * 16, 10, 0);
        let waiting = BlockPos::new(128 * 16, 10, 0);
        let stone = BlockState::parse("stone").unwrap();
        let dirt = BlockState::parse("dirt").unwrap();
        let diamond = BlockState::parse("diamond_block").unwrap();
        let prepare = |disk: &mut WorldDisk, pos: BlockPos| {
            let biome = FlatSettings::default().biome;
            let mut initial = StoredChunk::new(w.generator.generate(pos.chunk()));
            assert_eq!(initial.edit_block(pos, stone), Some(BlockState::AIR));
            disk.save_chunk(&mut initial).unwrap();
            let original = disk
                .load_chunk(pos.chunk(), OVERWORLD_MIN_Y, OVERWORLD_HEIGHT, biome)
                .unwrap()
                .unwrap();
            let mut chunks = Chunks::default();
            assert!(chunks.insert_stored(original, 0));
            assert_eq!(chunks.set_block(pos, dirt), Some(stone));
            chunks
        };
        let mut regions = [Some(prepare(&mut disk, bad)), Some(prepare(&mut disk, healthy))];
        let mut waiting_chunks = prepare(&mut disk, waiting);
        let submitted = waiting_chunks.prepare_saves(1).pop().unwrap();
        assert_eq!(submitted.token.pos, waiting.chunk());
        let tick = 4;
        assert!(Witness::capture(&waiting_chunks, 2, tick, waiting.chunk(), false).is_none());
        assert!(Witness::capture(regions[1].as_ref().unwrap(), 1, tick, healthy.chunk(), true).is_none());
        let bad_witness =
            Witness::capture(regions[0].as_ref().unwrap(), 0, tick, bad.chunk(), false).unwrap();
        let good_witness =
            Witness::capture(regions[1].as_ref().unwrap(), 1, tick, healthy.chunk(), false).unwrap();
        let bad_file = disk
            .root()
            .join("region")
            .join(RegionPos::from_chunk(bad.chunk()).file_name());
        let before = std::fs::read(&bad_file).unwrap();

        let faults =
            region_tick_fault::tick_regions(&mut regions, Dimension::Overworld, tick, false, |chunks| {
                let pos = if chunks.block(bad).is_some() { bad } else { healthy };
                assert_eq!(chunks.set_block(pos, diamond), Some(dirt));
                if pos == bad {
                    panic!("owned terrain-only fault");
                }
            });
        assert_eq!(faults.len(), 1);
        assert_eq!(faults[0].region, 0);
        let good = regions[1].as_ref().unwrap();
        assert!(
            bad_witness
                .consider(regions[0].as_ref().unwrap(), 0, tick, &faults)
                .is_none()
        );
        assert!(good_witness.consider(good, 3, tick, &faults).is_none());
        assert!(good_witness.consider(good, 1, tick + 1, &faults).is_none());
        let mut before_tick = good_witness.consider(good, 1, tick, &faults).unwrap().clone();
        assert_eq!(good.block(healthy), Some(diamond));
        disk.save_chunk(&mut before_tick).unwrap();
        drop(disk);
        assert_eq!(std::fs::read(&bad_file).unwrap(), before);
        let mut disk = WorldDisk::open(&temp.0).unwrap();
        for (pos, expected) in [(bad, stone), (healthy, dirt), (waiting, stone)] {
            let reopened = disk
                .load_chunk(
                    pos.chunk(),
                    OVERWORLD_MIN_Y,
                    OVERWORLD_HEIGHT,
                    FlatSettings::default().biome,
                )
                .unwrap()
                .unwrap();
            assert_eq!(reopened.chunk().block(pos.x & 15, pos.y, pos.z & 15), expected);
        }
    }

    #[test]
    fn waiting_chunk_saves_precede_hot_retries_across_region_moves() {
        let temp = TestDir::new();
        let mut disk = super::super::world_disk::WorldDisk::open(&temp.0).unwrap();
        let w = world();
        let hot = BlockPos::new(-1, 10, -1);
        let cold = BlockPos::new(32, 10, 32);
        let later = BlockPos::new(64, 10, 64);
        let stone = BlockState::default_of("stone").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let mut chunks = Chunks::default();
        for pos in [hot, cold, later] {
            assert!(chunks.load(pos.chunk(), 0, &w));
        }
        chunks.set_block(hot, stone).unwrap();
        let mut old_hot = chunks.prepare_saves(1).pop().unwrap();
        assert_eq!(old_hot.token.pos, hot.chunk());
        chunks.set_block(cold, stone).unwrap();
        let old_priority = chunks.map[&cold.chunk()].ready_since.unwrap();
        chunks.set_block(later, stone).unwrap();
        chunks.set_block(hot, dirt).unwrap(); // Still has exactly one write in flight.
        chunks.set_block(cold, dirt).unwrap(); // Further edits do not erase its place.
        assert_eq!(chunks.map[&cold.chunk()].ready_since, Some(old_priority));
        disk.save_chunk(&mut old_hot.stored).unwrap();
        assert!(chunks.apply_save(old_hot.token, Some(old_hot.stored)));
        assert!(!chunks.apply_save(old_hot.token, None), "duplicate ACK is inert");

        let cold_store = chunks.split_off(|pos| pos == cold.chunk());
        assert_eq!(cold_store.map[&cold.chunk()].ready_since, Some(old_priority));
        chunks.absorb(cold_store);
        for pos in [cold, later, hot] {
            let mut save = chunks.prepare_saves(1).pop().unwrap();
            assert_eq!(save.token.pos, pos.chunk());
            disk.save_chunk(&mut save.stored).unwrap();
            assert!(chunks.apply_save(save.token, Some(save.stored)));
        }
        assert!(!chunks.has_unsaved());
        drop(disk);
        let mut disk = super::super::world_disk::WorldDisk::open(&temp.0).unwrap();
        for (pos, expected) in [(hot, dirt), (cold, dirt), (later, stone)] {
            let stored = disk
                .load_chunk(
                    pos.chunk(),
                    OVERWORLD_MIN_Y,
                    OVERWORLD_HEIGHT,
                    FlatSettings::default().biome,
                )
                .unwrap()
                .unwrap();
            assert_eq!(stored.chunk().block(pos.x & 15, pos.y, pos.z & 15), expected);
        }
    }

    #[test]
    fn older_write_advances_disk_baseline_without_overwriting_live_edits() {
        let temp = TestDir::new();
        let mut disk = super::super::world_disk::WorldDisk::open(&temp.0).unwrap();
        let w = world();
        let block = BlockPos::new(-1, 10, -1);
        let pos = block.chunk();
        let biome = FlatSettings::default().biome;
        let mut initial = StoredChunk::new(w.generator.generate(pos));
        disk.save_chunk(&mut initial).unwrap();
        let loaded = disk
            .load_chunk(pos, OVERWORLD_MIN_Y, OVERWORLD_HEIGHT, biome)
            .unwrap()
            .unwrap();
        let mut c = Chunks::default();
        assert!(c.insert_stored(loaded.clone(), 0));
        assert!(Arc::ptr_eq(&loaded.snapshot(), &c.map[&pos].stored.snapshot()));
        let stone = BlockState::default_of("stone").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        assert_eq!(c.set_block(block, stone), Some(BlockState::AIR));
        assert!(!c.insert_stored(loaded, 0), "late load cannot replace live edits");
        let mut older = c.prepare_saves(4).pop().unwrap();
        assert_eq!(older.stored.chunk().block(15, 10, 15), stone);
        assert_eq!(c.set_block(block, dirt), Some(stone));
        disk.save_chunk(&mut older.stored).unwrap();
        assert!(c.apply_save(older.token, Some(older.stored)));
        assert_eq!(c.block(block), Some(dirt));
        assert!(c.has_unsaved());
        let mut latest = c.prepare_saves(4).pop().unwrap();
        disk.save_chunk(&mut latest.stored).unwrap();
        assert!(c.apply_save(latest.token, Some(latest.stored)));
        assert!(!c.has_unsaved());
        assert_eq!(c.unload_unused(UNLOAD_DELAY_TICKS), vec![pos]);
        assert_eq!(
            disk.load_chunk(pos, OVERWORLD_MIN_Y, OVERWORLD_HEIGHT, biome)
                .unwrap()
                .unwrap()
                .chunk()
                .block(15, 10, 15),
            dirt
        );
    }

    #[test]
    fn retained_chest_adoption_requires_same_clean_holder_and_keeps_live_state() {
        use morecore_nbt::{List, ReadLimits, read_named, write_named};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::{
            anvil::{Compression, RegionFile, RegionPos},
            chest_nbt::write_plain_chest,
            chunk_nbt::ChunkNbt,
        };
        use sha2::{Digest, Sha256};

        let temp = TestDir::new();
        let dim = Dimension::Overworld;
        let mut disk = super::super::world_disk::WorldDisk::open(&temp.0).unwrap();
        let biome = FlatSettings::default().biome;
        let pos = BlockPos::new(1, 0, 1);
        let other = BlockPos::new(3, 0, 1);
        let cp = pos.chunk();
        let mut chunk = Chunk::new(cp, dim.min_y(), dim.height(), biome);
        let block = BlockState::default_of("chest").unwrap();
        chunk.set_block(pos.x, pos.y, pos.z, block).unwrap();
        chunk.set_block(other.x, other.y, other.z, block).unwrap();
        let empty = [None; 27];
        let raw = ChunkNbt::from_chunk(chunk).encode().unwrap();
        let (name, mut terrain) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
        terrain.insert(
            "block_entities",
            List::Compound(vec![
                write_plain_chest(pos, &empty).unwrap(),
                write_plain_chest(other, &empty).unwrap(),
            ]),
        );
        let mut old = Vec::new();
        write_named(&mut old, &name, &terrain).unwrap();
        let dir = disk.root().join("region");
        std::fs::create_dir(&dir).unwrap();
        let region = RegionPos::from_chunk(cp);
        RegionFile::open_or_create(dir.join(region.file_name()), region)
            .unwrap()
            .write_chunk(cp, Compression::Uncompressed, 10, &old)
            .unwrap();
        let load = |disk: &mut super::super::world_disk::WorldDisk| {
            disk.load_chunk(cp, dim.min_y(), dim.height(), biome)
                .unwrap()
                .unwrap()
        };
        let mut chunks = Chunks::default();
        assert!(chunks.retained_chest_checkpoint(pos).is_none());
        assert!(chunks.insert_stored(load(&mut disk), 4));
        chunks.take_light_changes().for_each(drop);
        chunks.add_viewer(cp);
        let before = chunks.retained_chest_checkpoint(pos).unwrap();
        let same_bytes_different_checkpoint = load(&mut disk);
        assert!(chunks.retained_chest_checkpoint(other).is_some());
        assert!(
            chunks
                .retained_chest_checkpoint(pos.relative(morecore_types::Direction::Up))
                .is_none()
        );

        let mut document = ChunkNbt::decode(&old, cp, dim.min_y(), dim.height(), biome).unwrap();
        let mut next = empty;
        next[3] = Some(ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1));
        assert!(document.replace_retained_plain_chest(pos, &empty, &next));
        disk.replace_retained_chest_image(
            pos,
            dim.min_y(),
            dim.height(),
            biome,
            Sha256::digest(&old).into(),
            &document.encode().unwrap(),
        )
        .unwrap();
        let adoption =
            StoredChunk::prepare_retained_chest_adoption(&before, &load(&mut disk), pos, &empty, &next)
                .unwrap();

        // A reloaded equal before holder is not the identical retained checkpoint,
        // and a different block in the same holder must not consume this receipt.
        let mut missing = Chunks::default();
        assert!(!missing.apply_retained_chest_adoption(pos, &adoption));
        assert!(missing.insert_stored(same_bytes_different_checkpoint, 0));
        assert!(!missing.apply_retained_chest_adoption(pos, &adoption));
        assert!(!chunks.apply_retained_chest_adoption(other, &adoption));
        {
            let h = chunks.map.get_mut(&cp).unwrap();
            h.revision = 1;
        }
        assert!(chunks.retained_chest_checkpoint(pos).is_none());
        assert!(!chunks.apply_retained_chest_adoption(pos, &adoption));
        {
            let h = chunks.map.get_mut(&cp).unwrap();
            h.revision = 0;
            h.pending = Some(ChunkSaveToken {
                pos: cp,
                holder: h.incarnation,
                revision: 0,
                attempt: 9,
            });
        }
        assert!(chunks.retained_chest_checkpoint(pos).is_none());
        assert!(!chunks.apply_retained_chest_adoption(pos, &adoption));
        chunks.map.get_mut(&cp).unwrap().pending = None;

        // A light refresh after queuing can change the terrain Arc. Adoption
        // does not change it, the cached frames, trackers or light work stamps.
        let mut relit = (*chunks.light_snapshot(cp).unwrap()).clone();
        relit.replace_block_light(vec![
            morecore_world::LightLayer::Uniform(3);
            relit.block_light().len()
        ]);
        assert!(chunks.apply_light(Arc::new(relit)));
        let terrain = chunks.light_snapshot(cp).unwrap();
        let cached = chunks.frames(cp).unwrap();
        let stamp = chunks.light_status(cp).unwrap().stamp;
        let viewed = chunks.map[&cp].viewers;
        let unused_since = chunks.map[&cp].unused_since;
        assert!(chunks.apply_retained_chest_adoption(pos, &adoption));
        assert!(!chunks.apply_retained_chest_adoption(pos, &adoption));
        assert_eq!(chunks.retained_plain_chest(pos), Some(next));
        assert_eq!(chunks.retained_plain_chest(other), Some(empty));
        assert!(Arc::ptr_eq(&terrain, &chunks.light_snapshot(cp).unwrap()));
        assert!(Arc::ptr_eq(&cached, &chunks.frames(cp).unwrap()));
        assert_eq!(chunks.light_status(cp).unwrap().stamp, stamp);
        assert_eq!(chunks.map[&cp].viewers, viewed);
        assert_eq!(chunks.map[&cp].unused_since, unused_since);
        assert_eq!(chunks.take_light_changes().count(), 0);
        assert!(!chunks.has_unsaved());
    }

    #[test]
    fn split_and_absorb_move_chunks() {
        let w = world();
        let mut c = Chunks::default();
        for x in 0..4 {
            c.load(ChunkPos::new(x, 0), 0, &w);
        }
        let moved = c.split_off(|pos| pos.x >= 2);
        assert_eq!((c.len(), moved.len()), (2, 2));
        assert!(moved.is_loaded(ChunkPos::new(3, 0)) && !c.is_loaded(ChunkPos::new(3, 0)));
        c.absorb(moved);
        assert_eq!(c.len(), 4);
    }
}
