//! A region: the chunks and players of a connected group of sections, ticked by one thread at a
//! time (TZ §6.2, MT-4). Everything a region's tick touches belongs to the region; what concerns
//! other regions or the whole server (chat, commands, the tab list, removing a player) is handed to
//! the global phase as a [`GlobalTask`].
//!
//! Order of a region's tick (TZ MT-6): players' packets, unconfirmed teleports, chunk sending, the
//! entity tracker, unloading unused chunks, block change acknowledgements and inventory slots, and
//! slow connections.

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use morecore_data::BlockState;
use morecore_protocol::packets::play::{
    ChunkBatchFinished, ChunkBatchStart, ContainerClick, ForgetChunk, MovePlayer, PlayPacket,
    PlayerCommandAction, RemoveEntities, SetCenterChunk, SyncPlayerPosition, input,
};
use morecore_text::Text;
use morecore_types::{BlockPos, ChunkPos, Dimension, GameMode};
use rustc_hash::{FxHashMap, FxHashSet};

use super::button_queue::{ButtonQueue, ButtonRelease, ReleaseKind};
use super::chest_storage::ChestStorage;
use super::comparator_runtime::ComparatorRuntime;
use super::daylight_watches::{DaylightWatches, SampleStamp, periodic_daylight_due};
use super::falling_block::FallingBlock;
use super::ground_item::GroundItem;
use super::passive_fixture::{PassiveMob, PassiveRetirement};
use super::player::Player;
use super::regions::{PlayerSplitPlans, RegionData, SectionPos, SectionRect, Sections, SplitPayloadTiming};
use super::world::Chunks;
use super::{PlayerId, Shared, tracker};
use crate::net::outbound::{ChunkFrames, InlineRemoveFanout};

// The idle timeout is configured at startup. When disabled, ordinary player
// input does not need a clock read or an update to the last-activity field.
#[inline]
fn record_idle_activity(last: &mut Instant, timeout_minutes: u32, clock: impl FnOnce() -> Instant) {
    if timeout_minutes != 0 {
        *last = clock();
    }
}

/// 1.16.5 clients get chunks only while their outbound queue is below this.
const LEGACY_QUEUE_LIMIT: usize = 512 * 1024;
/// A teleport the client has not confirmed is sent again after this many ticks.
const TELEPORT_RESEND_TICKS: u64 = 20;
/// Unused chunks are looked for this often.
const UNLOAD_INTERVAL_TICKS: u64 = 200;
/// Bound per-plot simulation checks in crowded regions.
const TERRAIN_VIEWERS_PER_PROBE: usize = 32;

/// Bound discovered stationary item plate contacts before sorting them for publication.
const STATIONARY_PLATE_CONTACT_LIMIT: usize = 32;

fn bounded_stationary_plate_contacts(
    slots: &mut [BlockPos; STATIONARY_PLATE_CONTACT_LIMIT],
    positions: impl Iterator<Item = BlockPos>,
    mut admits: impl FnMut(BlockPos) -> bool,
) -> &[BlockPos] {
    let mut len = 0;
    for pos in positions {
        if !slots[..len].contains(&pos) && admits(pos) {
            slots[len] = pos;
            len += 1;
            if len == STATIONARY_PLATE_CONTACT_LIMIT {
                break;
            }
        }
    }
    let contacts = &mut slots[..len];
    contacts.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
    contacts
}

/// Work for the global phase, which runs after all regions finished their tick.
#[derive(Debug)]
pub enum GlobalTask {
    /// Revalidate the exact captured chest window in the global durable owner.
    RetainedChestShift {
        player: PlayerId,
        click: ContainerClick,
        state_id: i32,
        pos: BlockPos,
    },
    /// A block mutation or a flight clearing its origin; the coordinator re-reads the affected column.
    GravityChanged {
        dimension: morecore_types::Dimension,
        pos: BlockPos,
        tick: u64,
    },
    /// A dead player has requested respawn; rebuild the view on the coordinator.
    Respawn(PlayerId),
    Portal {
        player: PlayerId,
        source: morecore_types::Dimension,
        position: [f64; 3],
        kind: super::portal::PortalKind,
    },
    /// A player's server-list sample preference changed.
    StatusSampleChanged,
    /// A chat message for everyone.
    Chat { player: PlayerId, message: String },
    /// The player's next packet is a command: it and the packets after it run in the global phase,
    /// in order.
    Deferred(PlayerId),
    /// Remove the player; `kick` is shown to the client.
    Remove {
        player: PlayerId,
        reason: String,
        kick: Option<Box<Text>>,
    },
}

pub(super) const GROUND_ITEM_ADMISSION: usize = 32;

#[derive(Default)]
pub struct Region {
    pub sections: Sections,
    pub chunks: Chunks,
    pub players: Vec<Player>,
    pub(super) ground_items: Vec<GroundItem>,
    pub(super) falling_blocks: Vec<FallingBlock>,
    // Migration payload only; the live diagnostic actor still uses its global slot.
    passive_actors: Vec<PassiveMob>,
    pub(super) gravity_notification_budget: (u64, u8),
    pub(super) buttons: ButtonQueue,
    pub(super) comparators: ComparatorRuntime,
    daylight_watches: DaylightWatches,
    pub(super) pistons: super::block::piston_stroke::Strokes<super::world::SimulationPin>,
    pub(super) observer_lamps: super::block::lamp_lease::Holds<super::world::SimulationPin>,
    pub(super) block_hold_retirements: Vec<(
        BlockPos,
        super::block::lamp_lease::Retired<super::world::SimulationPin>,
    )>,
    pub(super) observers: super::block::pulse_queue::PulseQueue<super::world::SimulationPin>,
    pub(super) observer_retirements: Vec<(
        BlockPos,
        super::block::pulse_queue::Retired<super::world::SimulationPin>,
    )>,
    pub(super) chests: FxHashMap<BlockPos, ChestStorage>,
    index: FxHashMap<PlayerId, usize>,
    pub tasks: Vec<GlobalTask>,
    pub visibility_dirty: bool,
    /// How long the region's last tick took.
    pub last_tick: Duration,
}

/// The sections a player's view needs: the view's chunks reach `radius + 1` chunks from its centre.
pub fn claim_of(center: ChunkPos, radius: i32) -> SectionRect {
    SectionRect::around(center, radius + 1)
}

/// Loads a chunk if the region owns its section; false if the region may not use the chunk.
/// The same bounded cyclic sample as modular indexing, without a division per candidate.
fn terrain_viewer_window<T>(players: &[T], start: usize) -> impl Iterator<Item = &T> {
    let (before, after) = players.split_at(start);
    after.iter().chain(before).take(TERRAIN_VIEWERS_PER_PROBE)
}

fn load(chunks: &mut Chunks, sections: &mut Sections, pos: ChunkPos, ctx: &Shared<'_>) -> bool {
    let s = SectionPos::of(pos);
    if !sections.owns(s) {
        return false;
    }
    if ctx.config.persistent_world {
        return chunks.is_loaded(pos);
    }
    if chunks.load(pos, ctx.tick, ctx.world) {
        sections.add_ref(s);
    }
    true
}

impl RegionData for Region {
    fn sections(&self) -> &Sections {
        &self.sections
    }

    fn sections_mut(&mut self) -> &mut Sections {
        &mut self.sections
    }

    fn absorb(&mut self, mut other: Self) {
        self.chunks.absorb(other.chunks);
        self.ground_items.extend(other.ground_items);
        self.falling_blocks.append(&mut other.falling_blocks);
        self.passive_actors.append(&mut other.passive_actors);
        self.buttons.absorb(other.buttons);
        self.comparators.absorb(other.comparators);
        self.daylight_watches.absorb(other.daylight_watches);
        self.observers.absorb(other.observers);
        self.observer_lamps.absorb(other.observer_lamps);
        self.pistons.absorb(other.pistons);
        self.block_hold_retirements
            .append(&mut other.block_hold_retirements);
        self.observer_retirements.append(&mut other.observer_retirements);
        for (pos, storage) in other.chests {
            let previous = self.chests.insert(pos, storage);
            debug_assert!(previous.is_none(), "region chest ownership must be disjoint");
        }
        let offset = self.players.len();
        self.index.reserve(other.players.len());
        self.index
            .extend(other.players.iter().enumerate().map(|(i, p)| (p.id, offset + i)));
        self.players.append(&mut other.players);
        self.tasks.extend(other.tasks);
        self.visibility_dirty = true;
    }

    fn split_off(&mut self, part: &FxHashSet<SectionPos>, timing: Option<&mut SplitPayloadTiming>) -> Self {
        let mut watch = timing.map(|timing| SplitWatch {
            timing,
            last: Instant::now(),
        });
        let in_part = |pos: ChunkPos| part.contains(&SectionPos::of(pos));
        let chunks = self.chunks.split_off(in_part);
        if let Some(watch) = &mut watch {
            watch.timing.moved_chunks += chunks.len();
            watch.record(|t| &mut t.chunks);
        }
        let plans = watch.as_mut().map(|watch| &mut watch.timing.player_plans);
        let moved = split_region_players(&mut self.players, in_part, plans);
        if let Some(watch) = &mut watch {
            watch.timing.moved_players += moved.len();
            watch.timing.kept_players += self.players.len();
            watch.record(|t| &mut t.players);
        }
        let moved_items = split_ordered(&mut self.ground_items, |item| in_part(item.chunk()));
        let falling_blocks = split_ordered(&mut self.falling_blocks, |entity| in_part(entity.chunk()));
        let passive_actors = split_ordered(&mut self.passive_actors, |actor| in_part(actor.feet().chunk()));
        let buttons = self.buttons.split_off(|pos| in_part(pos.chunk()));
        let comparators = self.comparators.split_off(|pos| in_part(pos.chunk()));
        let daylight_watches = self.daylight_watches.split_off(|pos| in_part(pos.chunk()));
        let observers = self.observers.split_off(|pos| in_part(pos.chunk()));
        let observer_lamps = self.observer_lamps.split_off(|pos| in_part(pos.chunk()));
        let pistons = self.pistons.split_off(|pos| in_part(pos.chunk()));
        let block_hold_retirements = split_positioned(&mut self.block_hold_retirements, in_part);
        let observer_retirements = split_positioned(&mut self.observer_retirements, in_part);
        let (chests, kept_chests) = std::mem::take(&mut self.chests)
            .into_iter()
            .partition(|(pos, _)| in_part(pos.chunk()));
        self.chests = kept_chests;
        let mut new = Region {
            buttons,
            comparators,
            daylight_watches,
            observers,
            observer_retirements,
            observer_lamps,
            block_hold_retirements,
            pistons,
            chests,
            chunks,
            players: moved,
            ground_items: moved_items,
            falling_blocks,
            passive_actors,
            visibility_dirty: true,
            ..Region::default()
        };
        self.visibility_dirty = true;
        if let Some(watch) = &mut watch {
            watch.record(|t| &mut t.auxiliary);
        }
        // A player's view lies in its own part, so nobody sees across the cut. Should a stale view
        // remain anyway, it ends here: no client keeps an entity nobody updates.
        if !new.players.is_empty() {
            self.reindex();
            new.reindex();
        }
        if let Some(watch) = &mut watch {
            watch.record(|t| &mut t.indexes);
        }
        if !new.players.is_empty() {
            if let Some(watch) = &mut watch {
                watch.timing.viewer_removals +=
                    forget_viewers::<true>(&mut self.players, &mut new.players, &new.index);
                watch.timing.viewer_removals +=
                    forget_viewers::<true>(&mut new.players, &mut self.players, &self.index);
            } else {
                forget_viewers::<false>(&mut self.players, &mut new.players, &new.index);
                forget_viewers::<false>(&mut new.players, &mut self.players, &self.index);
            }
        }
        if let Some(watch) = &mut watch {
            watch.record(|t| &mut t.viewers);
        }
        for entity in &mut new.falling_blocks {
            for player in &mut self.players {
                entity.forget_viewer(player);
            }
        }
        for entity in &mut self.falling_blocks {
            for player in &mut new.players {
                entity.forget_viewer(player);
            }
        }
        forget_split_ground_item_viewers(&mut new.ground_items, &mut self.players, &self.index);
        forget_split_ground_item_viewers(&mut self.ground_items, &mut new.players, &new.index);
        if let Some(watch) = &mut watch {
            watch.record(|t| &mut t.item_viewers);
        }
        new
    }
}

struct SplitWatch<'a> {
    timing: &'a mut SplitPayloadTiming,
    last: Instant,
}

impl SplitWatch<'_> {
    fn record(&mut self, elapsed: impl FnOnce(&mut SplitPayloadTiming) -> &mut Duration) {
        let now = Instant::now();
        *elapsed(self.timing) += now.duration_since(self.last);
        self.last = now;
    }
}

type HorizontalPosition = [f64; 2];

/// A split often classifies long runs of players at exactly the same X/Z. Cache only
/// after a uniform prefix in a large vector; stop after three consecutive misses.
struct SplitMembershipMemo(Cell<Option<(HorizontalPosition, bool, u8)>>);

impl SplitMembershipMemo {
    fn for_prefix<T>(
        values: &[T],
        position: impl Fn(&T) -> HorizontalPosition,
        classify: impl FnOnce(&T) -> bool,
    ) -> Option<Self> {
        if values.len() < 32 {
            return None;
        }
        let first = position(&values[0]);
        if values[1..4].iter().all(|value| position(value) == first) {
            Some(Self(Cell::new(Some((first, classify(&values[0]), 0)))))
        } else {
            None
        }
    }

    fn contains(&self, position: HorizontalPosition, classify: impl FnOnce() -> bool) -> bool {
        let Some((previous, allowed, misses)) = self.0.get() else {
            return classify();
        };
        if previous == position {
            if misses != 0 {
                self.0.set(Some((previous, allowed, 0)));
            }
            return allowed;
        }
        let result = classify();
        self.0.set((misses < 2).then_some((position, result, misses + 1)));
        result
    }
}

fn split_region_players(
    players: &mut Vec<Player>,
    in_part: impl Fn(ChunkPos) -> bool,
    plans: Option<&mut PlayerSplitPlans>,
) -> Vec<Player> {
    fn split(
        players: &mut Vec<Player>,
        take: impl Fn(&Player) -> bool,
        plans: Option<&mut PlayerSplitPlans>,
    ) -> Vec<Player> {
        if let Some(plans) = plans {
            split_ordered_observed(players, take, |plan| plan.record(plans))
        } else {
            split_ordered(players, take)
        }
    }
    let position = |player: &Player| [player.pos[0], player.pos[2]];
    if let Some(memo) = SplitMembershipMemo::for_prefix(players, position, |p| in_part(p.chunk())) {
        split(
            players,
            |p| memo.contains(position(p), || in_part(p.chunk())),
            plans,
        )
    } else {
        split(players, |p| in_part(p.chunk()), plans)
    }
}

fn split_positioned<T>(
    values: &mut Vec<(BlockPos, T)>,
    in_part: impl Fn(ChunkPos) -> bool,
) -> Vec<(BlockPos, T)> {
    split_ordered(values, |(pos, _)| in_part(pos.chunk()))
}

/// Takes matching elements, preserving order on both sides. A teleport after an absorb
/// often selects a player in the old source plus an appended group: up to two runs can
/// be drained without allocating a new kept vector or rebuilding both sides.
/// The predicate must give the same answer when evaluated again.
fn split_ordered<T>(values: &mut Vec<T>, take: impl Fn(&T) -> bool) -> Vec<T> {
    split_ordered_observed(values, take, |_| {})
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayerSplitPlan {
    Empty,
    All,
    One { shifted: usize },
    Two { shifted: usize },
    Fallback { inputs: usize },
}

impl PlayerSplitPlan {
    fn record(self, counts: &mut PlayerSplitPlans) {
        match self {
            Self::Empty => counts.empty += 1,
            Self::All => counts.all += 1,
            Self::One { shifted } => {
                counts.one += 1;
                counts.drain_tail_values += shifted;
            }
            Self::Two { shifted } => {
                counts.two += 1;
                counts.drain_tail_values += shifted;
            }
            Self::Fallback { inputs } => {
                counts.fallback += 1;
                counts.fallback_inputs += inputs;
            }
        }
    }
}

fn split_ordered_observed<T>(
    values: &mut Vec<T>,
    take: impl Fn(&T) -> bool,
    observe: impl FnOnce(PlayerSplitPlan),
) -> Vec<T> {
    let len = values.len();
    let mut matching = values.iter().map(&take).enumerate();
    let Some(first_start) = matching.find_map(|(i, selected)| selected.then_some(i)) else {
        observe(PlayerSplitPlan::Empty);
        return Vec::new();
    };
    let first_end = matching
        .find_map(|(i, selected)| (!selected).then_some(i))
        .unwrap_or(len);
    if first_start == 0 && first_end == len {
        observe(PlayerSplitPlan::All);
        return std::mem::take(values);
    }
    let Some(second_start) = matching.find_map(|(i, selected)| selected.then_some(i)) else {
        observe(PlayerSplitPlan::One {
            shifted: len - first_end,
        });
        return values.drain(first_start..first_end).collect();
    };
    let second_end = matching
        .find_map(|(i, selected)| (!selected).then_some(i))
        .unwrap_or(len);
    if !matching.any(|(_, selected)| selected) {
        observe(PlayerSplitPlan::Two {
            shifted: (len - first_end) + (len - second_end),
        });
        let extracted = first_end - first_start;
        let mut moved = Vec::with_capacity(extracted + (second_end - second_start));
        moved.extend(values.drain(first_start..first_end));
        // The second run's original positions have shifted left by the first run's length.
        moved.extend(values.drain(second_start - extracted..second_end - extracted));
        return moved;
    }
    observe(PlayerSplitPlan::Fallback { inputs: len });
    let (moved, kept) = std::mem::take(values).into_iter().partition(take);
    *values = kept;
    moved
}

/// Removes cross-region audiences and sends each viewer's removals in the same target order.
/// The order in which different connections receive a packet for the same target is immaterial.
fn forget_viewers<const MEASURE: bool>(
    targets: &mut [Player],
    others: &mut [Player],
    other_index: &FxHashMap<PlayerId, usize>,
) -> usize {
    if other_index.is_empty() {
        return 0;
    }
    let mut removed = 0;
    let mut audience = SplitAudience::new(other_index);
    for target in targets {
        if target.viewers.is_empty() {
            continue;
        }
        let before = if MEASURE { target.viewers.len() } else { 0 };
        let mut first: Option<usize> = None;
        let mut fanout: Option<InlineRemoveFanout> = None;
        audience.remove_cross_region_viewers(&mut target.viewers, |viewer| {
            if let Some(bodies) = &mut fanout {
                bodies.send(&mut others[viewer].conn);
            } else if let Some(first) = first.take() {
                let mut bodies = InlineRemoveFanout::new(target.entity_id);
                bodies.send(&mut others[first].conn);
                bodies.send(&mut others[viewer].conn);
                fanout = Some(bodies);
            } else {
                first = Some(viewer);
            }
        });
        if let Some(viewer) = first {
            others[viewer].conn.send_remove_entity(target.entity_id);
        }
        if MEASURE {
            removed += before - target.viewers.len();
        }
    }
    removed
}

/// In the opposite-side-driven branch, many dense audiences iterate this same side.
/// Compact once instead of repeatedly walking the hash table's buckets. A one-player
/// split needs no allocation, and sparse audiences still use direct index lookups.
fn forget_split_ground_item_viewers<'a>(
    items: impl IntoIterator<Item = &'a mut GroundItem>,
    players: &mut [Player],
    other_index: &FxHashMap<PlayerId, usize>,
) {
    // A chunk-only split side has no observers to revoke. Do not visit
    // item payloads or their audience sets when there is no opposite player.
    if other_index.is_empty() {
        return;
    }
    let mut audience = SplitAudience::new(other_index);
    for item in items {
        let entity_id = item.entity_id;
        audience.remove_cross_region_viewers(item.split_viewers(), |viewer| {
            tracker::forget_ground_item(&mut players[viewer], entity_id);
        });
    }
}

struct SplitAudience<'a> {
    other_index: &'a FxHashMap<PlayerId, usize>,
    saw_dense: bool,
    compact: Option<OppositePlayers>,
}

enum OppositePlayers {
    One((PlayerId, usize)),
    Many(Vec<(PlayerId, usize)>),
}

impl OppositePlayers {
    fn players(&self) -> &[(PlayerId, usize)] {
        match self {
            Self::One(player) => std::slice::from_ref(player),
            Self::Many(players) => players,
        }
    }
}

impl<'a> SplitAudience<'a> {
    fn new(other_index: &'a FxHashMap<PlayerId, usize>) -> Self {
        Self {
            other_index,
            saw_dense: false,
            compact: None,
        }
    }

    fn remove_cross_region_viewers(
        &mut self,
        viewers: &mut FxHashSet<PlayerId>,
        mut notify: impl FnMut(usize),
    ) {
        let other_index = self.other_index;
        if viewers.is_empty() || other_index.is_empty() {
            return;
        }
        if viewers.len() <= other_index.len() {
            viewers.retain(|id| {
                if let Some(&viewer) = other_index.get(id) {
                    notify(viewer);
                    false
                } else {
                    true
                }
            });
        } else if other_index.len() > 1 && !self.saw_dense {
            // A single dense audience does not need a compact allocation at all.
            self.saw_dense = true;
            for (id, &viewer) in other_index {
                if viewers.remove(id) {
                    notify(viewer);
                }
            }
        } else {
            let compact = self.compact.get_or_insert_with(|| {
                // Preserve the existing iteration order among different connections.
                let mut players = other_index.iter().map(|(&id, &index)| (id, index));
                if other_index.len() == 1 {
                    OppositePlayers::One(players.next().expect("single opposite player"))
                } else {
                    OppositePlayers::Many(players.collect())
                }
            });
            for &(id, viewer) in compact.players() {
                if viewers.remove(&id) {
                    notify(viewer);
                }
            }
        }
    }
}

impl Region {
    /// Pin an already-owned section before admitting any regional actor.
    #[allow(dead_code)] // Not wired to the global diagnostic actor.
    pub(super) fn admit_passive_actor(&mut self, actor: PassiveMob) -> Result<(), Box<PassiveMob>> {
        let section = SectionPos::of(actor.feet().chunk());
        if !self.sections.owns(section) || self.passive_actors.iter().any(|resident| resident.id == actor.id)
        {
            return Err(Box::new(actor));
        }
        self.sections.add_ref(section);
        self.passive_actors.push(actor);
        Ok(())
    }

    pub(super) fn has_regional_fixture(&self) -> bool {
        !self.passive_actors.is_empty()
    }

    pub(super) fn regional_actor_at(&self, wire: i32, creator: PlayerId, feet: BlockPos) -> bool {
        self.passive_actors
            .iter()
            .any(|actor| actor.id == wire && actor.creator() == creator && actor.feet() == feet)
    }

    /// One request-time direction towards the creator, not an autonomous goal.
    pub(super) fn regional_follow_plan(
        &self,
        wire: i32,
        creator: PlayerId,
        now: u64,
        mut in_scope: impl FnMut(BlockPos, BlockPos) -> bool,
    ) -> Option<(BlockPos, super::passive_fixture::Step)> {
        let actor = self
            .passive_actors
            .iter()
            .find(|actor| actor.id == wire && actor.creator() == creator && !actor.expired(now))?;
        let player = &self.players[self.player_index(creator)?];
        let from = actor.feet();
        if !self.regional_step_cell_clear(from) {
            return None;
        }
        actor
            .planned_follow_step(player.pos, now.checked_add(1)?, |from, to| {
                in_scope(from, to) && self.regional_step_cell_clear(to)
            })
            .map(|step| (from, step))
    }

    pub(super) fn try_arm_regional_step(
        &mut self,
        wire: i32,
        creator: PlayerId,
        expected_feet: BlockPos,
        step: super::passive_fixture::Step,
        due: u64,
    ) -> bool {
        self.passive_actors
            .iter_mut()
            .find(|actor| actor.id == wire && actor.creator() == creator)
            .is_some_and(|actor| actor.try_arm_cardinal_step(expected_feet, step, due))
    }

    pub(super) fn take_regional_cardinal_step(
        &mut self,
        tick: u64,
    ) -> Option<(i32, PlayerId, super::passive_fixture::Step, BlockPos, BlockPos)> {
        self.passive_actors.iter_mut().find_map(|actor| {
            let (step, from, to) = actor.take_cardinal_step(tick)?;
            Some((actor.id, actor.creator(), step, from, to))
        })
    }

    /// Revalidate the exact actor and endpoints before either terrain probe.
    pub(super) fn apply_checked_regional_passive_step(
        &mut self,
        id: i32,
        creator: PlayerId,
        expected: (BlockPos, BlockPos),
        step: super::passive_fixture::Step,
        tick: u64,
    ) -> bool {
        self.apply_regional_passive_step(id, creator, expected, step, tick, Self::regional_step_cell_clear)
    }

    fn apply_regional_passive_step(
        &mut self,
        id: i32,
        creator: PlayerId,
        expected: (BlockPos, BlockPos),
        step: super::passive_fixture::Step,
        tick: u64,
        mut cell_clear: impl FnMut(&Self, BlockPos) -> bool,
    ) -> bool {
        let Some(index) = self
            .passive_actors
            .iter()
            .position(|actor| actor.id == id && actor.creator() == creator)
        else {
            return false;
        };
        let Ok((from, to)) = self.passive_actors[index].plan_step(step, tick) else {
            return false;
        };
        if (from, to) != expected {
            return false;
        }
        let source = SectionPos::of(from.chunk());
        let target = SectionPos::of(to.chunk());
        if !self.sections.owns(source)
            || !self.sections.owns(target)
            || !cell_clear(self, from)
            || !cell_clear(self, to)
        {
            return false;
        }
        if source != target {
            self.sections.add_ref(target);
        }
        self.passive_actors[index].commit_step(to, step, tick);
        if source != target {
            self.sections.remove_ref(source);
        }
        true
    }

    fn regional_step_cell_clear(&self, pos: BlockPos) -> bool {
        // A retained holder is not evidence that this region still owns its section.
        if !self.sections.owns(SectionPos::of(pos.chunk())) {
            return false;
        }
        let (Some(below), Some(above)) = (pos.y.checked_sub(1), pos.y.checked_add(1)) else {
            return false;
        };
        let block = |y| self.chunks.loaded_terrain_block(BlockPos::new(pos.x, y, pos.z));
        block(below)
            .is_some_and(|floor| matches!(floor.block().name, "stone" | "dirt" | "grass_block" | "bedrock"))
            && block(pos.y) == Some(BlockState::AIR)
            && block(above) == Some(BlockState::AIR)
    }

    /// Withdraw this exact actor and return it for visibility revocation by the caller.
    #[allow(dead_code)] // Not wired to the global diagnostic actor.
    fn withdraw_passive_actor(&mut self, id: i32) -> Option<PassiveMob> {
        let index = self.passive_actors.iter().position(|actor| actor.id == id)?;
        let actor = self.passive_actors.remove(index);
        self.sections.remove_ref(SectionPos::of(actor.feet().chunk()));
        Some(actor)
    }

    pub(super) fn retire_owned_regional_fixture(
        &mut self,
        creator: PlayerId,
        wire: i32,
    ) -> Option<PassiveRetirement> {
        if !self
            .passive_actors
            .iter()
            .any(|actor| actor.id == wire && actor.creator() == creator)
        {
            return None;
        }
        self.withdraw_passive_actor(wire)
            .map(|mut actor| actor.take_retirement())
    }

    #[cfg(test)]
    pub(super) fn test_regional_actor_feet(&self, wire: i32) -> Option<BlockPos> {
        self.passive_actors
            .iter()
            .find(|actor| actor.id == wire)
            .map(PassiveMob::feet)
    }

    /// At the resolved region barrier, retire expired actors and actors whose
    /// exact creator connection no longer belongs to the world. The caller
    /// owns that connection snapshot and must revoke visibility for the returned audiences.
    pub(super) fn sync_stationary_test_actors(
        &mut self,
        mut retain: impl FnMut(PlayerId) -> bool,
        revoked: &mut Vec<(PlayerId, i32)>,
        stepped: Option<i32>,
    ) {
        for actor in &mut self.passive_actors {
            actor.prune_fixture_viewers(&mut retain, revoked);
            for player in self.players.iter_mut() {
                let update = if stepped == Some(actor.id) {
                    super::passive_fixture::ViewUpdate::Step
                } else {
                    super::passive_fixture::ViewUpdate::Unchanged
                };
                actor.sync(player, true, update);
            }
        }
    }

    #[allow(dead_code)] // Not wired to the global diagnostic actor.
    pub(super) fn sweep_regional_passive_actors(
        &mut self,
        tick: u64,
        mut creator_is_current: impl FnMut(PlayerId) -> bool,
        retired: &mut Vec<PassiveRetirement>,
    ) {
        let sections = &mut self.sections;
        self.passive_actors.retain_mut(|actor| {
            if !actor.expired(tick) && creator_is_current(actor.creator()) {
                return true;
            }
            sections.remove_ref(SectionPos::of(actor.feet().chunk()));
            retired.push(actor.take_retirement());
            false
        });
    }

    fn reindex(&mut self) {
        self.index.clear();
        self.index
            .extend(self.players.iter().enumerate().map(|(i, p)| (p.id, i)));
    }

    pub fn player_index(&self, id: PlayerId) -> Option<usize> {
        self.index.get(&id).copied()
    }

    /// Takes in a player; its view's sections are claimed for the region.
    pub fn add_player(&mut self, p: Player) {
        for s in p.claim.iter() {
            self.sections.add_ref(s);
        }
        self.index.insert(p.id, self.players.len());
        self.players.push(p);
        self.visibility_dirty = true;
    }

    /// Install transferred ownership in an already selected live region.
    /// The coordinator resolves ownership and publishes the global index separately.
    #[cfg(test)]
    pub(super) fn admit_detached_player(
        &mut self,
        ctx: &Shared<'_>,
        mut player: Player,
        destination: [f64; 3],
    ) -> PlayerId {
        player.removed = false;
        player.pos = destination;
        player.on_ground = false;
        player.viewers.clear();
        player.visibility_moved = true;
        player.metadata_dirty = true;
        player.sent = super::player::SentPosition {
            pos: super::player::quantize(destination),
            ..Default::default()
        };
        player.movement_raw = None;
        player.swings.clear();
        player.block_ack = None;
        let center = player.chunk();
        let radius = player.view_radius(ctx.config.view_distance);
        player.view = super::ChunkView::new(center, radius);
        player.claim = super::claim_of(center, radius);
        let id = player.id;
        let yaw = player.yaw;
        let pitch = player.pitch;
        self.add_player(player);
        let index = self.player_index(id).expect("destination player indexed");
        self.teleport(ctx, index, destination, yaw, pitch);
        self.players[index].conn.send(&SetCenterChunk {
            x: center.x,
            z: center.z,
        });
        id
    }

    pub(super) fn schedule_button(&mut self, release: ButtonRelease) -> bool {
        let pos = release.pos;
        if !self.may_use(pos.chunk()) || !self.buttons.schedule(release) {
            return false;
        }
        self.sections.add_ref(SectionPos::of(pos.chunk()));
        true
    }

    pub(super) fn schedule_lamp_off(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        released: BlockState,
        now: u64,
    ) {
        if self.may_use(pos.chunk()) && self.buttons.schedule_lamp_off(pos, expected, released, now) {
            self.sections.add_ref(SectionPos::of(pos.chunk()));
        }
    }

    pub(super) fn schedule_repeater(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        replacement: BlockState,
        now: u64,
        delay: u64,
    ) {
        if self.may_use(pos.chunk())
            && self
                .buttons
                .schedule_repeater(pos, expected, replacement, now, delay)
        {
            self.sections.add_ref(SectionPos::of(pos.chunk()));
        }
    }

    pub(super) fn schedule_torch(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        replacement: BlockState,
        now: u64,
    ) {
        if self.may_use(pos.chunk()) && self.buttons.schedule_torch(pos, expected, replacement, now) {
            self.sections.add_ref(SectionPos::of(pos.chunk()));
        }
    }

    fn plate_player_ready(p: &Player, pos: BlockPos) -> bool {
        !p.removed
            && !p.conn.is_closed()
            && p.vitals.is_alive()
            && p.game_mode != morecore_types::GameMode::Spectator
            && p.on_ground
            && p.awaiting_teleport.is_none()
            && !p.dimension_switch_pending
            && p.view.sent.contains(&pos.chunk())
    }

    fn plate_occupant(p: &Player, pos: BlockPos) -> bool {
        Self::plate_player_ready(p, pos) && super::block::plate_state::touches(pos, p.pos)
    }

    fn weighted_occupant(p: &Player, pos: BlockPos) -> bool {
        Self::plate_player_ready(p, pos) && super::block::plate_state::weighted_touches(pos, p.pos)
    }

    pub(super) fn press_stationary_item_plates(&mut self, ctx: &Shared<'_>) {
        use super::block::plate_state::{powered, wooden_accepts_items};
        if !ctx.config.experimental_pressure_plates || !ctx.config.experimental_ground_items {
            return;
        }
        let mut slots = [BlockPos::new(0, 0, 0); STATIONARY_PLATE_CONTACT_LIMIT];
        let candidates = bounded_stationary_plate_contacts(
            &mut slots,
            self.ground_items
                .iter()
                .filter_map(|item| item.stationary_plate_cell(ctx.tick)),
            |pos| {
                self.may_use(pos.chunk())
                    && self
                        .chunks
                        .loaded_terrain_block(pos)
                        .is_some_and(|s| wooden_accepts_items(s) && powered(s) == Some(false))
            },
        );
        for &pos in candidates {
            if let Some(pressed) = self.press_loaded_plate(ctx, pos) {
                self.notify_block_changes(ctx, &[(pos, pressed)]);
            }
        }
    }

    fn schedule_plate_release(&mut self, pos: BlockPos, pressed: BlockState, released: BlockState, now: u64) {
        if self.may_use(pos.chunk()) && self.buttons.schedule_plate_release(pos, pressed, released, now) {
            self.sections.add_ref(SectionPos::of(pos.chunk()));
        }
    }

    fn activate_plate(&mut self, ctx: &Shared<'_>, i: usize) {
        let p = &self.players[i];
        let [x, y, z] = p.pos;
        let pos = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        if Self::plate_occupant(p, pos) {
            if let Some(pressed) = self.press_loaded_plate(ctx, pos) {
                self.notify_block_changes(ctx, &[(pos, pressed)]);
            }
        }
        if ctx.config.experimental_weighted_plates {
            for dx in -1..=1 {
                for dz in -1..=1 {
                    let at = pos.offset(dx, 0, dz);
                    if Self::weighted_occupant(&self.players[i], at)
                        && let Some(pressed) = self.press_loaded_weighted_plate(ctx, at)
                    {
                        self.notify_block_changes(ctx, &[(at, pressed)]);
                    }
                }
            }
        }
    }

    fn weighted_plate_strength(
        &self,
        pos: BlockPos,
        weight: super::block::plate_state::Weight,
    ) -> Option<u8> {
        let support = self
            .chunks
            .loaded_terrain_block(pos.relative(morecore_types::Direction::Down))?;
        if !support.is_valid() {
            return None;
        }
        let count = if super::block::plate_state::supports_contact(support) {
            self.players
                .iter()
                .filter(|p| Self::weighted_occupant(p, pos))
                .count()
        } else {
            0
        };
        Some(weight.signal(count))
    }

    fn press_loaded_weighted_plate(&mut self, ctx: &Shared<'_>, pos: BlockPos) -> Option<BlockState> {
        use super::{
            block::plate_state::{Weight, weighted_power, with_weighted_power},
            button_queue::WEIGHTED_PLATE_TICKS,
        };
        if !self.may_use(pos.chunk()) || !self.buttons.can_schedule(pos) {
            return None;
        }
        let due = ctx.tick.checked_add(WEIGHTED_PLATE_TICKS)?;
        let state = self
            .chunks
            .loaded_terrain_block(pos)
            .filter(|&s| weighted_power(s) == Some(0))?;
        let level = self.weighted_plate_strength(pos, Weight::of(state)?)?;
        let pressed = with_weighted_power(state, level).filter(|_| level > 0)?;
        if !self.change_blocks_raw(ctx, &[(pos, pressed)], None) {
            return None;
        }
        let retained = self.schedule_button(ButtonRelease {
            kind: ReleaseKind::WeightedPlate,
            pos,
            expected: pressed,
            released: state,
            due,
        });
        debug_assert!(retained, "checked weighted plate admission must remain available");
        Some(pressed)
    }

    fn sample_due_weighted_plate(&mut self, ctx: &Shared<'_>, entry: ButtonRelease) {
        use super::{
            block::plate_state::{Weight, with_weighted_power},
            button_queue::WEIGHTED_PLATE_TICKS,
        };
        let pos = entry.pos;
        if !ctx.config.experimental_weighted_plates
            || !self.may_use(pos.chunk())
            || self.chunks.loaded_terrain_block(pos) != Some(entry.expected)
        {
            return;
        }
        let Some(weight) = Weight::of(entry.expected) else {
            return;
        };
        let future = ctx.tick.checked_add(WEIGHTED_PLATE_TICKS);
        let Some(level) = self.weighted_plate_strength(pos, weight) else {
            if let Some(due) = future {
                self.restore_weighted_event(ButtonRelease { due, ..entry });
            }
            return;
        };
        let level = future.map_or(0, |_| level);
        let Some(new) = with_weighted_power(entry.expected, level) else {
            return;
        };
        let changed = new != entry.expected;
        if changed && !self.change_blocks_raw(ctx, &[(pos, new)], None) {
            if let Some(due) = future {
                self.restore_weighted_event(ButtonRelease { due, ..entry });
            }
            return;
        }
        if let Some(due) = future.filter(|_| level > 0) {
            self.restore_weighted_event(ButtonRelease {
                expected: new,
                due,
                ..entry
            });
        }
        if changed {
            self.notify_block_changes(ctx, &[(pos, new)]);
        }
    }

    fn restore_weighted_event(&mut self, entry: ButtonRelease) {
        let restored = self.buttons.requeue_weighted_plate(entry);
        debug_assert!(restored, "a due weighted event should own its retired slot");
        if restored {
            self.sections.add_ref(SectionPos::of(entry.pos.chunk()));
        }
    }

    fn press_loaded_plate(&mut self, ctx: &Shared<'_>, pos: BlockPos) -> Option<BlockState> {
        use super::block::plate_state::{powered, set_pressed, supports_contact};
        use morecore_types::Direction;
        if !self.may_use(pos.chunk()) || !self.buttons.can_schedule(pos) {
            return None;
        }
        ctx.tick.checked_add(20)?;
        let state = self.chunks.loaded_terrain_block(pos)?;
        if powered(state) != Some(false) {
            return None;
        }
        let support = self.chunks.loaded_terrain_block(pos.relative(Direction::Down))?;
        if !supports_contact(support) {
            return None;
        }
        let pressed = set_pressed(state, true)?;
        if !self.change_blocks_raw(ctx, &[(pos, pressed)], None) {
            return None;
        }
        // Block publication cannot insert a button event; the checked slot
        // is still available. Own the release before downstream propagation.
        self.schedule_plate_release(pos, pressed, state, ctx.tick);
        Some(pressed)
    }

    pub(super) fn press_plates_over_support_edits(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
    ) -> Vec<(BlockPos, BlockState)> {
        use super::block::plate_state::{contact_above_support, idle_plate_edit, powered, weighted_power};
        if changes.len() > 32 {
            return Vec::new();
        }
        let allow_weighted = ctx.config.experimental_weighted_plates;
        let mut candidates: Vec<_> = changes
            .iter()
            .filter_map(|&(pos, state)| {
                if idle_plate_edit(state, allow_weighted) {
                    self.may_use(pos.chunk())
                        .then(|| self.chunks.loaded_terrain_block(pos))
                        .flatten()
                        .filter(|&current| current == state)
                        .map(|_| pos)
                } else {
                    contact_above_support(pos, state, ctx.world.max_y())
                }
            })
            .collect();
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        let mut pressed = Vec::new();
        for pos in candidates {
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.loaded_terrain_block(pos) else {
                continue;
            };
            let next = if powered(state) == Some(false)
                && self.players.iter().any(|p| Self::plate_occupant(p, pos))
            {
                self.press_loaded_plate(ctx, pos)
            } else if allow_weighted && weighted_power(state) == Some(0) {
                self.press_loaded_weighted_plate(ctx, pos)
            } else {
                None
            };
            if let Some(state) = next {
                pressed.push((pos, state));
            }
        }
        pressed
    }

    pub(super) fn cancel_button(&mut self, pos: BlockPos) {
        if self.buttons.cancel(pos) {
            self.sections.remove_ref(SectionPos::of(pos.chunk()));
        }
    }

    fn release_due_buttons(&mut self, ctx: &Shared<'_>, daylight_phase: bool) {
        use super::block::toggle_use::is_daylight_detector;
        use morecore_types::Direction;
        let daylight =
            ctx.config.experimental_daylight_detector_lamps && ctx.world.dimension == Dimension::Overworld;
        let entries = if daylight_phase {
            self.buttons
                .take_due_matching(ctx.tick, Some(|e: &ButtonRelease| e.kind == ReleaseKind::Lamp))
        } else if daylight {
            let chunks = &self.chunks;
            self.buttons.take_due_matching(
                ctx.tick,
                Some(|e: &ButtonRelease| {
                    e.kind != ReleaseKind::Lamp
                        || !chunks
                            .daylight_holder(e.pos.chunk())
                            .is_some_and(|(_, sent)| sent)
                        || !Direction::ALL.into_iter().any(|side| {
                            let source = e.pos.relative(side);
                            side != Direction::Down
                                && source.chunk() == e.pos.chunk()
                                && chunks
                                    .loaded_terrain_block(source)
                                    .is_some_and(is_daylight_detector)
                        })
                }),
            )
        } else {
            self.buttons.take_due(ctx.tick)
        };
        for entry in entries {
            self.sections.remove_ref(SectionPos::of(entry.pos.chunk()));
            if entry.kind == ReleaseKind::WeightedPlate {
                self.sample_due_weighted_plate(ctx, entry);
                continue;
            }
            if entry.kind == ReleaseKind::ScaffoldGrounded {
                if ctx.config.experimental_scaffolding_grounding
                    && self.may_use(entry.pos.chunk())
                    && self.chunks.loaded_terrain_block(entry.pos) == Some(entry.expected)
                    && self.grounded_scaffold(entry.pos, entry.expected) == Some(entry.released)
                {
                    self.change_blocks(ctx, &[(entry.pos, entry.released)], None);
                }
                continue;
            }
            if entry.kind == ReleaseKind::CoralDry {
                if self.may_use(entry.pos.chunk())
                    && self.chunks.loaded_terrain_block(entry.pos) == Some(entry.expected)
                    && self.dry_coral_replacement(ctx, entry.pos, entry.expected) == Some(entry.released)
                {
                    self.change_blocks(ctx, &[(entry.pos, entry.released)], None);
                }
                continue;
            }
            if entry.kind == ReleaseKind::Composter {
                if ctx.config.experimental_plain_composters
                    && self.may_use(entry.pos.chunk())
                    && self.chunks.loaded_terrain_block(entry.pos) == Some(entry.expected)
                {
                    self.change_blocks(ctx, &[(entry.pos, entry.released)], None);
                }
                continue;
            }
            if entry.kind == ReleaseKind::DirtPathCover {
                let current = self.chunks.loaded_terrain_block(entry.pos);
                if self.may_use(entry.pos.chunk())
                    && current == Some(entry.expected)
                    && self.covered_soil_replacement(ctx, entry.pos, entry.expected) == Some(entry.released)
                {
                    self.change_blocks(ctx, &[(entry.pos, entry.released)], None);
                }
                continue;
            }
            if entry.kind == ReleaseKind::SoulBubble {
                let current = self.chunks.loaded_terrain_block(entry.pos);
                let support = self
                    .chunks
                    .loaded_terrain_block(entry.pos.relative(morecore_types::Direction::Down));
                let top = self
                    .chunks
                    .loaded_terrain_block(entry.pos.relative(morecore_types::Direction::Up));
                if self.may_use(entry.pos.chunk())
                    && current == Some(entry.expected)
                    && super::block::soul_bubble::create(Self::single_bubbles(ctx), support, current, top)
                        == Some(entry.released)
                {
                    self.change_blocks(ctx, &[(entry.pos, entry.released)], None);
                }
                continue;
            }
            // The release belongs only to the exact original powered state, never a new block.
            if self.chunks.block(entry.pos) != Some(entry.expected) {
                continue;
            }
            if entry.kind == ReleaseKind::Lamp
                && (!ctx.config.experimental_direct_redstone
                    || !matches!(
                        self.lamp_action_with_daylight(ctx, entry.pos, entry.expected, true),
                        Some(super::block::lamp_power::LampAction::Unpowered(state)) if state == entry.released
                    ))
            {
                continue;
            }
            if entry.kind == ReleaseKind::Repeater {
                if ctx.config.experimental_repeaters {
                    self.apply_repeater_due(ctx, entry.pos, entry.expected, entry.released);
                }
                continue;
            }
            if entry.kind == ReleaseKind::Torch
                && (!ctx.config.experimental_redstone_torches
                    || self
                        .torch_target_at(ctx, entry.pos, entry.expected)
                        .map(|(state, _)| state)
                        != Some(entry.released))
            {
                continue;
            }
            if entry.kind == ReleaseKind::Plate {
                if !ctx.config.experimental_pressure_plates {
                    continue;
                }
                let item_holds = ctx.config.experimental_ground_items
                    && super::block::plate_state::wooden_accepts_items(entry.expected)
                    && self
                        .chunks
                        .loaded_terrain_block(entry.pos.relative(morecore_types::Direction::Down))
                        .is_some_and(super::block::plate_state::supports_contact)
                    && self
                        .ground_items
                        .iter()
                        .any(|item| item.stationary_plate_cell(ctx.tick) == Some(entry.pos));
                if item_holds || self.players.iter().any(|p| Self::plate_occupant(p, entry.pos)) {
                    self.schedule_plate_release(entry.pos, entry.expected, entry.released, ctx.tick);
                    continue;
                }
            }
            self.change_blocks(ctx, &[(entry.pos, entry.released)], None);
        }
    }

    pub(super) fn commit_chest_storage(&mut self, pos: BlockPos, storage: ChestStorage) {
        let section = SectionPos::of(pos.chunk());
        if storage.is_empty() {
            if self.chests.remove(&pos).is_some() {
                self.sections.remove_ref(section);
            }
        } else if self.chests.insert(pos, storage).is_none() {
            self.sections.add_ref(section);
        }
    }

    /// Each active flight owns an existing item admission slot for recovery.
    pub(super) fn drop_slot_count(&self) -> usize {
        self.ground_items.len() + self.falling_blocks.len()
    }

    pub(super) fn add_ground_item(&mut self, item: GroundItem) {
        debug_assert!(self.may_use(item.chunk()));
        self.sections.add_ref(SectionPos::of(item.chunk()));
        self.ground_items.push(item);
    }

    pub(super) fn remove_ground_item(&mut self, index: usize) {
        let mut item = self.ground_items.swap_remove(index);
        let id = item.entity_id;
        self.sections.remove_ref(SectionPos::of(item.chunk()));
        for viewer in item.drain_viewers() {
            if let Some(&v) = self.index.get(&viewer) {
                tracker::forget_ground_item(&mut self.players[v], id);
            }
        }
    }

    /// Retire the source view and return the sole player value for the next tick.
    /// No destination or global routing state is touched by the region.
    #[cfg(test)]
    pub(super) fn retire_player_for_handoff(&mut self, ctx: &Shared<'_>, id: PlayerId) -> Option<Player> {
        use morecore_protocol::packets::play::ForgetChunk;
        let original = self.players.get(self.player_index(id)?)?;
        if original.removed || original.conn.is_closed() || original.awaiting_teleport.is_some() {
            return None;
        }
        let mut chunks: Vec<_> = original.view.sent.iter().copied().collect();
        chunks.sort_unstable();
        let source_entities: Vec<_> = self
            .players
            .iter()
            .filter(|p| p.viewers.contains(&id))
            .map(|p| p.entity_id)
            .collect();
        let mut player = self.remove_player(ctx, id)?;
        player.inbox.clear();
        if !source_entities.is_empty() {
            player.conn.send(&RemoveEntities { ids: source_entities });
        }
        for pos in chunks {
            player.conn.send(&ForgetChunk { x: pos.x, z: pos.z });
        }
        player.conn.flush();
        Some(player)
    }

    /// Takes a player out: others stop seeing it, its chunks and sections are released.
    pub fn remove_player(&mut self, ctx: &Shared<'_>, id: PlayerId) -> Option<Player> {
        let i = self.index.remove(&id)?;
        let mut p = self.players.swap_remove(i);
        if let Some(moved) = self.players.get(i) {
            self.index.insert(moved.id, i);
        }
        p.removed = true;
        for entity in &mut self.falling_blocks {
            entity.forget_viewer(&mut p);
        }
        for item in &mut self.ground_items {
            if item.remove_viewer(p.id) {
                tracker::forget_ground_item(&mut p, item.entity_id);
            }
        }
        let remove = RemoveEntities {
            ids: vec![p.entity_id],
        };
        for viewer in &p.viewers {
            if let Some(&vi) = self.index.get(viewer) {
                self.players[vi].conn.send(&remove);
            }
        }
        for other in &mut self.players {
            other.viewers.remove(&p.id);
        }
        for pos in p.view.sent.drain() {
            self.chunks.remove_viewer(pos, ctx.tick);
        }
        for s in p.claim.iter() {
            self.sections.remove_ref(s);
        }
        Some(p)
    }

    /// Whether the region may use the chunk (it owns its section).
    pub fn may_use(&self, pos: ChunkPos) -> bool {
        self.sections.owns(SectionPos::of(pos))
    }

    /// A block, loading its chunk; `None` if the region may not use the chunk.
    pub fn block(&mut self, pos: BlockPos, ctx: &Shared<'_>) -> Option<BlockState> {
        if !load(&mut self.chunks, &mut self.sections, pos.chunk(), ctx) {
            return None;
        }
        self.chunks.block(pos)
    }

    /// Preflight a write without force-loading any chunks. Nonpersistent regions may materialize
    /// missing chunks in their own sections; persistent regions require a writable loaded record.
    pub(super) fn can_change_block(&self, pos: BlockPos, ctx: &Shared<'_>) -> bool {
        (ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y)
            && self.may_use(pos.chunk())
            && !self.falling_blocks.iter().any(|flight| flight.origin() == pos)
            && (self.pistons.is_empty() || !self.pistons.protects(pos))
            && (self.chunks.can_edit_block(pos, ctx.config.pregen_only)
                || (!ctx.config.persistent_world && !self.chunks.is_loaded(pos.chunk())))
    }

    /// Sets a block; returns the previous state, or `None` if the region may not use the chunk or
    /// `pos` is outside the world's height.
    pub fn set_block(&mut self, pos: BlockPos, state: BlockState, ctx: &Shared<'_>) -> Option<BlockState> {
        if !self.can_change_block(pos, ctx) || !load(&mut self.chunks, &mut self.sections, pos.chunk(), ctx) {
            return None;
        }
        let old = self.chunks.set_block(pos, state)?;
        if !self.daylight_watches.is_empty() {
            // Even an accepted same-state detector command is not a sample.
            // Roof insertion/removal invalidates, never resurrects after removal.
            self.daylight_watches.invalidate_edit(pos, old != state);
            #[cfg(test)]
            self.daylight_watches.record_source_edit(pos, old, state);
            if super::block::toggle_use::is_daylight_detector(old)
                && !super::block::toggle_use::is_daylight_detector(state)
            {
                self.daylight_watches.forget(pos);
            }
        }

        if ctx.config.experimental_natural_crop_growth && old != state {
            if ctx.world.dimension == Dimension::Overworld {
                self.chunks
                    .index_crop_edit(pos, state, ctx.config.experimental_stem_fruit);
            }
            if super::block::crop_grow::can_grow_without_daylight(old)
                || super::block::crop_grow::can_grow_without_daylight(state)
            {
                self.chunks.index_lightless_crop_edit(pos, state);
            }
        }
        if ctx.config.experimental_farmland_moisture && old != state {
            self.chunks.index_farmland_edit(pos, state);
        }
        if ctx.config.experimental_comparators {
            self.comparators.invalidate(pos, old, state);
        }
        Some(old)
    }

    /// The block getter placement rules use: chunks the region may not use read as air.
    pub fn blocks<'a>(&'a mut self, ctx: &'a Shared<'a>) -> Blocks<'a> {
        Blocks {
            chunks: &mut self.chunks,
            sections: &mut self.sections,
            ctx,
            missing: false,
        }
    }

    pub fn tick(
        &mut self,
        ctx: &Shared<'_>,
        difficulty: u8,
        passive_target: Option<i32>,
        teams: Option<&super::team::Teams>,
    ) {
        let started = Instant::now();
        if ctx.config.experimental_block_use {
            self.release_due_buttons(ctx, false);
        }
        if ctx.config.experimental_comparators {
            self.tick_comparators(ctx);
        }
        if !self.observers.is_empty() || !self.observer_retirements.is_empty() {
            self.tick_observer_pulses(ctx);
        }
        self.process_inboxes(ctx, passive_target, teams);
        if !self.pistons.is_empty() {
            self.tick_empty_pistons(ctx, passive_target.is_some());
        }
        if !self.observer_lamps.is_empty() || !self.block_hold_retirements.is_empty() {
            self.tick_observer_lamps(ctx, false);
        }
        if ctx.config.experimental_vitals {
            self.tick_hot_floor(ctx);
            if ctx.config.experimental_campfire_contact {
                self.tick_campfire_contact(ctx);
            }
            self.tick_drowning(ctx);
            self.tick_void(ctx);
        }
        if ctx.config.experimental_chests || ctx.config.experimental_retained_chest_view {
            self.validate_chest_views();
        }
        if ctx.config.experimental_workbench {
            self.validate_workbenches();
        }
        if ctx.config.experimental_furnace {
            self.tick_furnaces(ctx.tick);
        }
        if ctx.config.experimental_food {
            self.tick_food(ctx, difficulty);
        }
        if ctx.config.experimental_starvation {
            self.tick_starvation(ctx, difficulty);
        }
        if ctx.config.experimental_survival_mining {
            self.validate_survival_mining(ctx);
        }
        self.probe_portals(ctx);
        self.kick_idle(ctx, started);
        self.resend_teleports(ctx);
        self.send_chunks(ctx);
        self.tick_daylight_detector_watches(ctx);
        if ctx.config.experimental_daylight_detector_lamps && ctx.world.dimension == Dimension::Overworld {
            if !self.observer_lamps.is_empty() {
                self.tick_observer_lamps(ctx, true);
            }
            self.release_due_buttons(ctx, true);
        }
        if ctx.config.experimental_natural_crop_growth {
            self.tick_natural_crops(ctx);
        }
        if ctx.config.experimental_farmland_moisture
            && ctx.tick % ctx.config.farmland_moisture_interval_ticks == 0
        {
            self.tick_farmland_moisture(ctx);
        }
        if !self.ground_items.is_empty() {
            tracker::tick_ground_items(self, ctx);
        }
        if !self.falling_blocks.is_empty() {
            self.tick_falling_blocks(ctx);
        }
        tracker::tick(self, ctx);
        if ctx.tick % UNLOAD_INTERVAL_TICKS == 0 {
            let gone = self.chunks.unload_unused(ctx.tick);
            if !gone.is_empty() && !self.daylight_watches.is_empty() {
                let chunks = &self.chunks;
                self.daylight_watches.retain(|pos| chunks.is_loaded(pos.chunk()));
            }

            if ctx.config.experimental_comparators {
                self.comparators.unload(&gone);
            }
            for pos in gone {
                self.sections.remove_ref(SectionPos::of(pos));
            }
        }
        self.send_player_updates();
        self.kick_overloaded();
        self.last_tick = started.elapsed();
    }

    pub(super) fn watch_daylight_detector(&mut self, ctx: &Shared<'_>, pos: BlockPos) {
        if !ctx.config.experimental_daylight_detector_periodic
            || ctx.world.dimension != Dimension::Overworld
            || !self.may_use(pos.chunk())
            || !self
                .chunks
                .loaded_terrain_block(pos)
                .is_some_and(super::block::toggle_use::is_daylight_detector)
        {
            return;
        }
        if let Some((holder, true)) = self.chunks.daylight_holder(pos.chunk()) {
            self.daylight_watches
                .watch(pos, holder, &ctx.world.daylight_budget);
        }
    }

    fn daylight_sample_stamp(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<(u64, SampleStamp)> {
        if !ctx.config.experimental_daylight_detector_periodic
            || ctx.world.dimension != Dimension::Overworld
            || !self.may_use(pos.chunk())
            || self.chunks.loaded_terrain_block(pos) != Some(state)
            || !self.chunks.loaded_surface_open_sky(pos)
        {
            return None;
        }
        let (holder, true) = self.chunks.daylight_holder(pos.chunk())? else {
            return None;
        };
        Some((
            holder,
            SampleStamp {
                state,
                world_age: ctx.world.age,
                clock_epoch: ctx.world.daylight_clock_epoch,
            },
        ))
    }

    pub(super) fn certify_daylight_sample(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        // The evaluator guards minting only. A source read confirms the exact
        // sampled display, not the value from recomputing it between phases.
        use super::block::toggle_use::sample_daylight_detector_stable_mode;
        if sample_daylight_detector_stable_mode(state, ctx.world.day_time) == Some(state)
            && let Some((holder, stamp)) = self.daylight_sample_stamp(ctx, pos, state)
        {
            self.daylight_watches.certify(pos, holder, stamp);
        }
    }

    // Intentionally only a read-only observation; a stamp isn't a redstone edge.
    pub(super) fn sampled_daylight_is_current(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
    ) -> bool {
        self.daylight_sample_stamp(ctx, pos, state)
            .is_some_and(|(holder, stamp)| self.daylight_watches.sampled(pos, holder, stamp))
    }

    #[cfg(test)]
    fn certified_lamp_source_route(
        &self,
        ctx: &Shared<'_>,
        source: BlockPos,
        lamp: BlockPos,
    ) -> Option<(super::daylight_watches::CertifiedSourceRoute, u8)> {
        use super::block::toggle_use::is_daylight_detector;
        use morecore_types::Direction;
        if source.chunk() != lamp.chunk()
            || !Direction::ALL
                .into_iter()
                .any(|side| side != Direction::Up && source.relative(side) == lamp)
        {
            return None;
        }
        let state = self
            .chunks
            .loaded_terrain_block(source)
            .filter(|&s| is_daylight_detector(s))?;
        let (holder, stamp) = self.daylight_sample_stamp(ctx, source, state)?;
        let route = self
            .daylight_watches
            .certified_source_route(source, holder, stamp)?;
        Some((route, state.get("power")?.parse().ok()?))
    }

    fn tick_daylight_detector_watches(&mut self, ctx: &Shared<'_>) {
        use super::block::toggle_use::{is_daylight_detector, sample_daylight_detector_stable_mode};
        if !ctx.config.experimental_daylight_detector_periodic
            || ctx.world.dimension != Dimension::Overworld
            || !periodic_daylight_due(ctx.world.age)
            || self.daylight_watches.is_empty()
        {
            return;
        }
        // The global world budget bounds this entire pass. It never searches
        // terrain or allocates tickets for previously unseen blocks.
        let mut verified_detectors = Vec::new();
        for (pos, expected_holder) in self.daylight_watches.snapshot() {
            let identity = self.chunks.daylight_holder(pos.chunk());
            let detector = self
                .chunks
                .loaded_terrain_block(pos)
                .filter(|&state| is_daylight_detector(state));
            if !self.may_use(pos.chunk())
                || identity.is_none_or(|(holder, _)| holder != expected_holder)
                || detector.is_none()
            {
                self.daylight_watches.forget(pos);
                continue;
            }
            if identity.is_some_and(|(_, sent)| sent)
                && self.chunks.loaded_surface_open_sky(pos)
                && let Some(old) = detector
                && let Some(next) = sample_daylight_detector_stable_mode(old, ctx.world.day_time)
            {
                #[cfg(test)]
                let before = self.daylight_watches.source_snapshot(pos);
                if next != old && !self.change_blocks(ctx, &[(pos, next)], None) {
                    continue;
                }
                // An unchanged result of an actual admitted sample also counts.
                // Re-read exact state and holder after the normal mutation path.
                if self.chunks.daylight_holder(pos.chunk()) == Some((expected_holder, true)) {
                    self.certify_daylight_sample(ctx, pos, next);
                    if ctx.config.experimental_daylight_detector_lamps
                        && self.sampled_daylight_is_current(ctx, pos, next)
                    {
                        verified_detectors.push((pos, next));
                    }
                    #[cfg(test)]
                    if next != old
                        && let Some(before) = before
                    {
                        self.daylight_watches
                            .preserve_periodic_source(pos, old, next, before);
                    }
                }
            }
        }
        for detectors in verified_detectors.chunks(32) {
            self.refresh_direct_lamps(ctx, detectors);
        }
    }

    fn terrain_viewer_start(&self, rng: &mut impl rand::Rng) -> usize {
        if self.players.len() <= TERRAIN_VIEWERS_PER_PROBE {
            0
        } else {
            rng.gen_range(0..self.players.len())
        }
    }

    fn has_active_terrain_viewer(&self, chunk: ChunkPos, range: u32, start: usize) -> bool {
        terrain_viewer_window(&self.players, start).any(|p| {
            if p.removed
                || !p.vitals.is_alive()
                || p.game_mode == GameMode::Spectator
                || p.awaiting_teleport.is_some()
                || p.dimension_switch_pending
            {
                return false;
            }
            let center = p.chunk();
            center.x.abs_diff(chunk.x) <= range
                && center.z.abs_diff(chunk.z) <= range
                && p.view.sent.contains(&chunk)
        })
    }

    fn farmland_moisture_at(&self, pos: BlockPos) -> Option<BlockState> {
        use super::block::farmland_moisture::{is_farmland, moisture_state, nearby_water};

        let observe = |sample: BlockPos| {
            self.may_use(sample.chunk())
                .then(|| self.chunks.loaded_terrain_block(sample))
                .flatten()
        };
        let state = observe(pos).filter(|&state| is_farmland(state))?;
        moisture_state(state, nearby_water(pos, observe))
    }

    fn tick_farmland_moisture(&mut self, ctx: &Shared<'_>) {
        const PROBES: usize = 2;
        if self.players.is_empty() || !self.chunks.has_farmland_candidates() {
            return;
        }
        let start = self.terrain_viewer_start(&mut rand::thread_rng());
        let positions: [Option<BlockPos>; PROBES] =
            std::array::from_fn(|_| self.chunks.next_farmland_candidate());
        let range = u32::from(ctx.config.simulation_distance);
        for (i, pos) in positions.into_iter().enumerate() {
            let Some(pos) = pos.filter(|p| !positions[..i].contains(&Some(*p))) else {
                continue;
            };
            let next = self
                .has_active_terrain_viewer(pos.chunk(), range, start)
                .then(|| self.farmland_moisture_at(pos))
                .flatten();
            if let Some(next) = next {
                self.change_blocks(ctx, &[(pos, next)], None);
            }
        }
    }

    fn tick_natural_crops(&mut self, ctx: &Shared<'_>) {
        use rand::Rng;

        const CROP_PROBES_PER_TICK: usize = 4;
        // Preserve the conservative trusted-light fallback for farmland
        // crops. Wart, cocoa, sugar cane and cactus do not need daylight or open sky.
        let has_crops = self.chunks.has_crop_candidates()
            && ctx.world.dimension == Dimension::Overworld
            && (0..12_000).contains(&ctx.world.day_time.rem_euclid(24_000));
        let has_lightless = self.chunks.has_lightless_crop_candidates();
        if self.players.is_empty() || (!has_crops && !has_lightless) {
            return;
        }
        let denominator = ctx.config.natural_crop_growth_chance_denominator;
        let mut rng = rand::thread_rng();
        let viewer_start = self.terrain_viewer_start(&mut rng);
        // Share the fixed total budget fairly: two probes each when both
        // lists are active, four when only one is. Each keeps its own cursor.
        let observed: [(bool, Option<BlockPos>); CROP_PROBES_PER_TICK] = std::array::from_fn(|i| {
            let lightless = has_lightless && (!has_crops || i % 2 == 1);
            let pos = if lightless {
                self.chunks.next_lightless_crop_candidate()
            } else {
                self.chunks.next_crop_candidate()
            };
            (lightless, pos)
        });
        let range = u32::from(ctx.config.simulation_distance);
        let mut changes = Vec::new();
        for (i, (lightless, pos)) in observed.iter().copied().enumerate() {
            let Some(pos) = pos.filter(|p| !observed[..i].iter().any(|(_, other)| *other == Some(*p))) else {
                continue;
            };
            let chunk = pos.chunk();
            if !self.may_use(chunk)
                || (!lightless && !self.chunks.loaded_surface_open_sky(pos))
                || !self.has_active_terrain_viewer(chunk, range, viewer_start)
            {
                continue;
            }
            let Some(state) = self.chunks.loaded_terrain_block(pos) else {
                continue;
            };
            if ctx.config.experimental_stem_fruit && super::block::crop_grow::is_ripe_stem(state) {
                if denominator != 0 && rng.gen_range(0..denominator) == 0 {
                    use morecore_types::Direction::{East, North, South, West};
                    self.advance_ripe_stem(ctx, pos, state, [North, South, East, West][rng.gen_range(0..4)]);
                }
                continue;
            }
            let cactus = super::block::crop_grow::is_cactus(state);
            if cactus || super::block::crop_grow::is_sugar_cane(state) {
                if denominator != 0 && rng.gen_range(0..denominator) == 0 {
                    self.advance_column_crop(ctx, pos, state, cactus);
                }
                continue;
            }
            let Some(support) = super::block::crop_grow::natural_support(state, pos)
                .filter(|p| self.may_use(p.chunk()))
                .and_then(|p| self.chunks.loaded_terrain_block(p))
            else {
                continue;
            };
            let Some(bound) = super::block::crop_grow::natural_roll_bound(state, denominator) else {
                continue;
            };
            if let Some(new) = super::block::crop_grow::grow_naturally(
                state,
                support,
                (!lightless).then_some(15),
                rng.gen_range(0..bound),
                denominator,
            ) {
                changes.push((pos, new));
            }
        }
        if !changes.is_empty() {
            self.change_blocks(ctx, &changes, None);
        }
    }

    fn advance_ripe_stem(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
        facing: morecore_types::Direction,
    ) {
        use morecore_types::Direction::Down;

        let read = |at: BlockPos| {
            if (ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) && self.may_use(at.chunk()) {
                self.chunks.loaded_terrain_block(at)
            } else {
                None
            }
        };
        let target = pos.relative(facing);
        let (Some(soil), Some(existing), Some(target_soil)) = (
            read(pos.relative(Down)),
            read(target),
            read(target.relative(Down)),
        ) else {
            return;
        };
        let Some((fruit, attached)) =
            super::block::crop_grow::grow_stem_fruit(state, soil, facing, existing, target_soil)
        else {
            return;
        };
        if self.players.iter().any(|p| {
            !p.removed
                && p.vitals.is_alive()
                && p.game_mode != GameMode::Spectator
                && super::interact::overlaps(p, target)
        }) {
            return;
        }
        // Commit before a different stem's probe observes this candidate fruit cell.
        self.change_blocks(ctx, &[(target, fruit), (pos, attached)], None);
    }

    fn advance_column_crop(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState, cactus: bool) {
        let read = |at: BlockPos| {
            if (ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) && self.may_use(at.chunk()) {
                self.chunks.loaded_terrain_block(at)
            } else {
                None
            }
        };
        let next = if cactus {
            super::block::crop_grow::grow_cactus(pos, state, read)
        } else {
            super::block::crop_grow::grow_sugar_cane(pos, state, read)
        };
        let Some((new, extension)) = next else { return };
        // One preflight for both edits avoids resetting the old tip when
        // the extension cannot be written (e.g. a read-only chunk).
        if let Some(top) = extension {
            let above = pos.relative(morecore_types::Direction::Up);
            // Do not grow a colliding block into a live non-Spectator.
            if cactus
                && self.players.iter().any(|p| {
                    !p.removed
                        && p.vitals.is_alive()
                        && p.game_mode != GameMode::Spectator
                        && super::interact::overlaps(p, above)
                })
            {
                return;
            }
            self.change_blocks(ctx, &[(above, top), (pos, new)], None);
        } else {
            self.change_blocks(ctx, &[(pos, new)], None);
        }
    }

    fn probe_portals(&mut self, ctx: &Shared<'_>) {
        if !ctx.config.multiworld {
            return;
        }
        for player in &mut self.players {
            // Fixed, staggered budget per player. Never load a chunk to look for contact.
            if player.removed
                || !player.vitals.is_alive()
                || player.awaiting_teleport.is_some()
                || (ctx.tick.wrapping_add(player.id) & 3) != 0
            {
                continue;
            }
            // In persistent worlds the join position's chunk may not be ready yet. Missing
            // data must not count as stepping out of a portal saved at the player's feet.
            if !player.view.sent.contains(&player.chunk()) {
                continue;
            }
            let source = ctx.world.dimension;
            let position = player.pos;
            let Some(contact) = super::portal::sample_contact(position, player.sneaking, |pos| {
                if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y) {
                    return Some(BlockState::AIR);
                }
                player.view.sent.contains(&pos.chunk()).then_some(())?;
                self.chunks.loaded_terrain_block(pos)
            }) else {
                player.portal_timer.observe_uncertain();
                continue;
            };
            let contact = contact.filter(|portal| portal.destination(source).is_some());
            if let Some(kind) = player.portal_timer.observe(contact, player.game_mode, ctx.tick) {
                self.tasks.push(GlobalTask::Portal {
                    player: player.id,
                    source,
                    position,
                    kind,
                });
            }
        }
    }

    pub(super) fn ground_ids_needed(
        chunks: &Chunks,
        p: &Player,
        config: &crate::config::ServerConfig,
        packet: Option<&PlayPacket>,
    ) -> usize {
        use morecore_protocol::packets::play::PlayerActionKind as Action;
        match packet {
            Some(PlayPacket::PlayerAction {
                action: Action::StartDestroyBlock,
                pos,
                ..
            }) if super::interact::ManualHarvest::any_enabled(config)
                && p.game_mode == GameMode::Survival
                && p.inventory.main_hand().is_none() =>
            {
                chunks
                    .loaded_terrain_block(*pos)
                    .and_then(|state| {
                        let harvest = super::interact::ManualHarvest::enabled(config, state)?;
                        if config.experimental_sugar_cane_column_harvest
                            && matches!(harvest, super::interact::ManualHarvest::SugarCane)
                        {
                            super::block::sugar_cane_harvest::exposed_column(*pos, |cell| {
                                chunks.loaded_terrain_block(cell)
                            })
                            .map(|(_, length)| length)
                        } else {
                            Some(harvest.required_ground_ids(state))
                        }
                    })
                    .unwrap_or(0)
            }
            Some(PlayPacket::UseItemOn {
                hand: morecore_protocol::packets::play::Hand::Main,
                pos,
                ..
            }) if config.experimental_tall_flower_fertilization
                && p.game_mode == GameMode::Survival
                && p.vitals.is_alive()
                && super::interact::survival_fertilizer(
                    &p.inventory,
                    morecore_protocol::packets::play::Hand::Main,
                )
                .is_some() =>
            {
                usize::from(
                    chunks
                        .loaded_terrain_block(*pos)
                        .and_then(super::interact::tall_flower_drop)
                        .is_some(),
                )
            }
            Some(PlayPacket::UseItemOn {
                hand: morecore_protocol::packets::play::Hand::Main,
                pos,
                ..
            }) if config.experimental_plain_composters
                && p.game_mode == GameMode::Creative
                && p.inventory.off_hand().is_none() =>
            {
                usize::from(chunks.loaded_terrain_block(*pos).is_some_and(|state| {
                    super::block::composter::needs_ground_id(state, p.inventory.main_hand())
                }))
            }
            Some(PlayPacket::UseItemOn {
                hand: morecore_protocol::packets::play::Hand::Main,
                pos,
                ..
            }) if config.experimental_sweet_berry_harvest
                && p.game_mode == GameMode::Survival
                && p.vitals.is_alive()
                && p.inventory.main_hand().is_none()
                && p.inventory.off_hand().is_none() =>
            {
                usize::from(
                    chunks
                        .loaded_terrain_block(*pos)
                        .is_some_and(super::block::crop_grow::can_pick_sweet_berries),
                )
            }
            Some(PlayPacket::PlayerAction {
                action: Action::StopDestroyBlock,
                pos,
                ..
            }) => usize::from(
                (config.experimental_pickaxe_mining && p.pickaxe_mining.target().is_some())
                    || (p.mining.target() == Some(*pos)
                        && chunks
                            .loaded_terrain_block(*pos)
                            .is_some_and(|state| super::mining::plain_harvest_drops(config, state))),
            ),
            Some(PlayPacket::ContainerClick(click))
                if config.experimental_ground_drops
                    && p.open_furnace.as_ref().is_some_and(|view| {
                        click.window == i32::from(view.window_id)
                            && view
                                .drop_click_plan(click.mode, click.slot, click.button)
                                .is_some()
                    }) =>
            {
                1
            }
            Some(PlayPacket::ContainerClick(click))
                if config.experimental_ground_drops
                    && p.open_workbench.as_ref().is_some_and(|view| {
                        click.window == i32::from(view.window_id)
                            && (((click.mode, click.slot, click.button) == (4, 0, 0)
                                && view.throw_result_plan().is_some())
                                || (click.mode == 4
                                    && matches!(click.button, 0 | 1)
                                    && view.throw_grid_plan(click.slot, click.button == 1).is_some())
                                || (click.mode == 4
                                    && matches!(click.button, 0 | 1)
                                    && view.throw_backpack_plan(click.slot, click.button == 1).is_some())
                                || (click.slot == -999
                                    && click.mode == 0
                                    && matches!(click.button, 0 | 1)
                                    && view.drop_cursor_plan(click.button == 0).is_some()))
                    }) =>
            {
                1
            }
            Some(PlayPacket::ContainerClick(click))
                if config.experimental_ground_drops
                    && config.experimental_plain_inventory
                    && p.open_chest.is_none()
                    && matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
                    && click.window == 0
                    && click.slot == -999
                    && click.mode == 0
                    && matches!(click.button, 0 | 1) =>
            {
                usize::from(p.inventory.plain_cursor_drop(click.button == 0).is_some())
            }
            Some(PlayPacket::ContainerClick(click))
                if config.experimental_ground_drops
                    && config.experimental_plain_inventory
                    && p.open_chest.is_none()
                    && matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
                    && click.window == 0
                    && click.mode == 4
                    && matches!(click.button, 0 | 1) =>
            {
                let stack = if click.slot == 0 {
                    if !config.experimental_plain_crafting || click.button != 0 {
                        return 0;
                    }
                    p.inventory.plain_craft_result_throw()
                } else {
                    p.inventory.plain_window_throw(
                        click.slot,
                        click.button == 1,
                        config.experimental_plain_crafting,
                    )
                };
                usize::from(stack.is_some())
            }
            Some(PlayPacket::PlayerAction {
                action: Action::DropItem | Action::DropAllItems,
                ..
            }) => usize::from(config.experimental_ground_drops && p.game_mode != GameMode::Spectator),
            _ => 0,
        }
    }

    /// Players' packets in the order they came. A command stops a player's packets here: the
    /// global phase runs it and the packets after it (commands may reach other regions).
    fn process_inboxes(
        &mut self,
        ctx: &Shared<'_>,
        passive_target: Option<i32>,
        teams: Option<&super::team::Teams>,
    ) {
        for i in 0..self.players.len() {
            loop {
                let p = &mut self.players[i];
                if p.removed {
                    p.inbox.clear();
                    break;
                }
                let first = p.inbox.front().map(super::command_timing::QueuedPacket::packet);
                let local_snowball = ctx.config.snowball_flight_enabled()
                    && matches!(
                        first,
                        Some(PlayPacket::UseItem {
                            hand: morecore_protocol::packets::play::Hand::Main,
                            ..
                        })
                    )
                    && p.inventory
                        .get(p.inventory.selected_slot())
                        .is_some_and(|stack| Some(stack.item) == morecore_data::item_by_name("snowball"));
                if local_snowball
                    || Self::ground_ids_needed(&self.chunks, p, ctx.config, first) != 0
                    || matches!(
                        first,
                        Some(PlayPacket::Command { .. } | PlayPacket::TabComplete { .. })
                    )
                    || matches!(first, Some(PlayPacket::InteractEntity { target } | PlayPacket::AttackEntity { target }) if passive_target == Some(*target))
                {
                    // Commands use global state. Completion alone need not reset AFK.
                    if matches!(first, Some(PlayPacket::Command { .. })) {
                        record_idle_activity(
                            &mut p.last_activity,
                            ctx.config.player_idle_timeout_minutes,
                            Instant::now,
                        );
                    }
                    self.tasks.push(GlobalTask::Deferred(p.id));
                    break;
                }
                let Some(packet) = p.inbox.pop_front() else {
                    break;
                };
                let (packet, stamp) = packet.unpack();
                debug_assert!(stamp.is_none());
                let before = self.players[i].claim;
                let watch_chest = ctx.config.experimental_retained_chest_transfer
                    && matches!(packet, PlayPacket::ContainerClick(_));
                let task_count = self.tasks.len();
                self.handle_packet(ctx, i, packet, teams);
                if watch_chest
                    && self.tasks.len() != task_count
                    && matches!(self.tasks.last(), Some(GlobalTask::RetainedChestShift { .. }))
                {
                    // This actor's later packets must not run ahead of durable admission.
                    break;
                }
                // Resolve new section ownership before processing later packets. The inbox
                // moves with the player if these claims cause a merge or split.
                let claim = self.players[i].claim;
                if claim != before && claim.iter().any(|s| !self.sections.owns(s)) {
                    break;
                }
            }
        }
    }

    /// Acts on one packet of player `i` (commands are run by the global phase, not here).
    pub fn handle_packet(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        packet: PlayPacket,
        teams: Option<&super::team::Teams>,
    ) {
        if ctx.config.experimental_death
            && !self.players[i].vitals.is_alive()
            && !matches!(
                &packet,
                PlayPacket::RequestRespawn
                    | PlayPacket::Chat { .. }
                    | PlayPacket::KeepAlive(_)
                    | PlayPacket::Pong(_)
            )
        {
            return;
        }
        if matches!(
            packet,
            PlayPacket::Chat { .. }
                | PlayPacket::Swing { .. }
                | PlayPacket::AttackEntity { .. }
                | PlayPacket::SetHeldItem { .. }
                | PlayPacket::PlayerAction { .. }
                | PlayPacket::UseItemOn { .. }
                | PlayPacket::UseItem { .. }
                | PlayPacket::SetCreativeSlot { .. }
                | PlayPacket::PickItemFromBlock { .. }
                | PlayPacket::PickInventorySlot { .. }
                | PlayPacket::ContainerClick(_)
                | PlayPacket::ContainerClose { .. }
        ) {
            record_idle_activity(
                &mut self.players[i].last_activity,
                ctx.config.player_idle_timeout_minutes,
                Instant::now,
            );
        }
        // A late world-action packet from before Respawn must never edit the new dimension.
        // TCP orders that old input before the teleport confirmation from the new dimension.
        if self.players[i].dimension_switch_pending
            && matches!(
                packet,
                PlayPacket::PlayerAction { .. }
                    | PlayPacket::UseItemOn { .. }
                    | PlayPacket::UseItem { .. }
                    | PlayPacket::PickItemFromBlock { .. }
                    | PlayPacket::Swing { .. }
                    | PlayPacket::AttackEntity { .. }
                    | PlayPacket::ChunkBatchReceived { .. }
                    | PlayPacket::ContainerClick(_)
                    | PlayPacket::ContainerClose { .. }
                    | PlayPacket::ContainerAck(_)
            )
        {
            return;
        }
        match packet {
            PlayPacket::RequestRespawn => {
                let p = &mut self.players[i];
                if ctx.config.experimental_death && !p.vitals.is_alive() {
                    record_idle_activity(
                        &mut p.last_activity,
                        ctx.config.player_idle_timeout_minutes,
                        Instant::now,
                    );
                    self.tasks.push(GlobalTask::Respawn(p.id));
                }
            }
            PlayPacket::ConfirmTeleport { id } => {
                let p = &mut self.players[i];
                if p.awaiting_teleport.is_some_and(|(want, _)| want == id) {
                    p.awaiting_teleport = None;
                    p.dimension_switch_pending = false;
                }
            }
            PlayPacket::Move(m) => self.handle_move(ctx, i, m),
            PlayPacket::Chat { message } => {
                if message.chars().any(|c| c == '§' || c < ' ' || c == '\u{7f}') {
                    self.kick(
                        i,
                        Text::translatable("multiplayer.disconnect.illegal_characters", Vec::new()),
                    );
                } else {
                    let player = self.players[i].id;
                    self.tasks.push(GlobalTask::Chat { player, message });
                }
            }
            PlayPacket::ClientInformation(info) => {
                let p = &mut self.players[i];
                if p.info.skin_parts != info.skin_parts {
                    p.metadata_dirty = true;
                }
                let view_changed = p.info.view_distance != info.view_distance;
                if p.info.allow_server_listing != info.allow_server_listing {
                    self.tasks.push(GlobalTask::StatusSampleChanged);
                }
                p.info = info;
                if view_changed {
                    self.update_view(ctx, i);
                }
            }
            PlayPacket::CustomPayload(payload) => {
                if payload.channel == "minecraft:brand" {
                    let brand = morecore_protocol::Reader::new(&payload.data)
                        .string(64)
                        .ok()
                        .map(|s| s.into_owned());
                    self.players[i].brand = brand;
                }
            }
            PlayPacket::ChunkBatchReceived { chunks_per_tick } => {
                self.players[i].view.batch_received(chunks_per_tick);
            }
            PlayPacket::AttackEntity { target } => {
                if ctx.config.experimental_melee {
                    self.handle_melee_attack(ctx, i, target, teams);
                }
            }
            PlayPacket::Swing { offhand } => {
                self.players[i].swings.push(offhand);
            }
            PlayPacket::PlayerCommand { action, .. } => {
                let p = &mut self.players[i];
                let (sneak, sprint) = (p.sneaking, p.sprinting);
                match action {
                    PlayerCommandAction::StartSneaking => p.sneaking = true,
                    PlayerCommandAction::StopSneaking => p.sneaking = false,
                    PlayerCommandAction::StartSprinting => {
                        p.sprinting = !ctx.config.experimental_vitals || p.sprint_permitted();
                    }
                    PlayerCommandAction::StopSprinting => p.sprinting = false,
                    _ => {}
                }
                if ctx.config.experimental_vitals {
                    p.clear_disallowed_sprint();
                }
                if (sneak, sprint) != (p.sneaking, p.sprinting) {
                    p.metadata_dirty = true;
                    record_idle_activity(
                        &mut p.last_activity,
                        ctx.config.player_idle_timeout_minutes,
                        Instant::now,
                    );
                }
            }
            PlayPacket::PlayerInput { flags } => {
                let p = &mut self.players[i];
                let sneaking = flags & input::SHIFT != 0;
                if sneaking != p.sneaking {
                    p.sneaking = sneaking;
                    if ctx.config.experimental_vitals {
                        p.clear_disallowed_sprint();
                    }
                    p.metadata_dirty = true;
                    record_idle_activity(
                        &mut p.last_activity,
                        ctx.config.player_idle_timeout_minutes,
                        Instant::now,
                    );
                }
            }
            PlayPacket::ContainerClick(click) => {
                if self.players[i].open_furnace.is_some() {
                    self.handle_furnace_click(ctx, i, click);
                } else if self.players[i].open_workbench.is_some() {
                    self.handle_workbench_click(ctx, i, click);
                } else if self.players[i].open_chest.is_some() {
                    if ctx.config.experimental_retained_chest_transfer {
                        if let Some(prepared) = self.prepare_retained_shift_request(ctx, i, &click) {
                            self.tasks.push(GlobalTask::RetainedChestShift {
                                player: self.players[i].id,
                                click,
                                state_id: prepared.state_id,
                                pos: prepared.request.pos,
                            });
                            return;
                        }
                    }
                    self.handle_chest_click(ctx, i, click);
                } else if ctx.config.experimental_plain_inventory {
                    self.handle_plain_inventory_click(ctx, i, click, ctx.config.experimental_plain_crafting);
                }
            }
            PlayPacket::ContainerClose { window } => {
                let p = &mut self.players[i];
                if let Some(view) = &p.open_furnace {
                    if window == i32::from(view.window_id) {
                        let pos = view.pos;
                        if !p.removed && p.inventory.workbench_backpack() == Some(view.backpack) {
                            if let Some((stamp, heat)) = view.terrain_stamp.zip(view.cooling_heat(ctx.tick)) {
                                self.chunks.store_furnace_heat(pos, stamp, heat, ctx.tick);
                            }
                        }
                        p.close_furnace(false);
                        Self::send_plain_inventory_snapshot(p);
                    }
                } else if let Some(view) = &p.open_workbench {
                    if window == i32::from(view.window_id) {
                        p.close_workbench(false);
                        Self::send_plain_inventory_snapshot(p);
                    }
                } else if let Some(view) = &p.open_chest {
                    if window == i32::from(view.window_id) {
                        p.close_chest(false);
                        Self::send_plain_inventory_snapshot(p);
                    }
                } else if ctx.config.experimental_plain_inventory && window == 0 {
                    self.handle_plain_inventory_close(i, ctx.config.experimental_plain_crafting);
                }
            }
            PlayPacket::ContainerAck(ack) => {
                let p = &mut self.players[i];
                if let Some(view) = &mut p.open_furnace {
                    if ack.accepted
                        && ack.window == view.window_id as i8
                        && view.legacy_rejection == Some(ack.action)
                    {
                        view.legacy_rejection = None;
                    }
                    return;
                }
                if let Some(view) = &mut p.open_workbench {
                    if ack.accepted
                        && ack.window == view.window_id as i8
                        && view.legacy_rejection == Some(ack.action)
                    {
                        view.legacy_rejection = None;
                    }
                    return;
                }
                if let Some(view) = &mut p.open_chest {
                    if ack.accepted {
                        view.acknowledge_legacy(i32::from(ack.window), ack.action);
                    }
                    return;
                }
                if ctx.config.experimental_plain_inventory
                    && ack.window == 0
                    && ack.accepted
                    && p.rejected_inventory_action == Some(ack.action)
                {
                    p.rejected_inventory_action = None;
                }
            }
            PlayPacket::SetHeldItem { slot } => self.handle_set_held_item(i, slot),
            PlayPacket::PlayerAction {
                action,
                pos,
                face,
                sequence,
            } => self.handle_player_action(ctx, i, action, pos, face, sequence),
            PlayPacket::UseItemOn {
                hand,
                pos,
                face,
                cursor,
                inside_block: _,
                sequence,
            } => self.handle_use_item_on(ctx, i, hand, (pos, face, cursor), sequence),
            PlayPacket::UseItem { hand, sequence } => {
                let placed = (ctx.config.experimental_water_bucket_slab
                    && self.try_fill_plain_contained_water(ctx, i, hand))
                    || (ctx.config.experimental_empty_bucket_slab
                        && self.try_drain_plain_contained_water(ctx, i, hand))
                    || (ctx.config.experimental_lily_pad_surface
                        && self.try_place_plain_lily_pad(ctx, i, hand));
                if ctx.config.experimental_food && !placed {
                    self.start_food(ctx, i, hand);
                }
                self.ack_block_changes(i, sequence);
            }
            PlayPacket::SetCreativeSlot { slot, item } => {
                if ctx.config.experimental_plain_crafting && (0..5).contains(&slot) {
                    Self::send_plain_inventory_snapshot(&mut self.players[i]);
                } else if !ctx.config.persistent_world || slot >= 5 {
                    self.handle_set_creative_slot(i, slot, item);
                }
            }
            PlayPacket::PickItemFromBlock { pos, include_data: _ } => self.handle_pick_block(ctx, i, pos),
            PlayPacket::PickInventorySlot { slot } => self.handle_pick_slot(i, slot),
            PlayPacket::Command { .. } | PlayPacket::TabComplete { .. } => {
                debug_assert!(false, "commands are run by the global phase");
            }
            PlayPacket::KeepAlive(_)
            | PlayPacket::Pong(_)
            | PlayPacket::PlayerLoaded
            | PlayPacket::ClientTickEnd
            | PlayPacket::InteractEntity { .. }
            | PlayPacket::Other(_) => {}
        }
    }

    fn handle_move(&mut self, ctx: &Shared<'_>, i: usize, m: MovePlayer) {
        let p = &mut self.players[i];
        if p.awaiting_teleport.is_some() {
            return;
        }
        if let Some((yaw, pitch)) = m.rotation {
            if !yaw.is_finite() || !pitch.is_finite() {
                self.kick(
                    i,
                    Text::translatable("multiplayer.disconnect.invalid_player_movement", Vec::new()),
                );
                return;
            }
            let yaw = yaw.rem_euclid(360.0);
            let pitch = pitch.clamp(-90.0, 90.0);
            if (yaw, pitch) != (p.yaw, p.pitch) {
                record_idle_activity(
                    &mut p.last_activity,
                    ctx.config.player_idle_timeout_minutes,
                    Instant::now,
                );
            }
            p.yaw = yaw;
            p.pitch = pitch;
        }
        let was_on_ground = p.on_ground;
        p.on_ground = m.on_ground;
        if !m.on_ground {
            p.cancel_mining();
            if ctx.config.experimental_vitals {
                p.vitals.set_hot_floor_sample(None);
            }
        }
        let Some(new) = m.pos else {
            if ctx.config.experimental_pressure_plates && m.on_ground && !was_on_ground {
                self.activate_plate(ctx, i);
            }
            return;
        };
        let valid = new.iter().all(|c| c.is_finite())
            && new[0].abs() < 3.0e7
            && new[2].abs() < 3.0e7
            && new[1].abs() < 2.0e7;
        if !valid {
            self.kick(
                i,
                Text::translatable("multiplayer.disconnect.invalid_player_movement", Vec::new()),
            );
            return;
        }
        let d2: f64 = (0..3).map(|k| (new[k] - p.pos[k]).powi(2)).sum();
        // Vanilla's "moved too quickly" threshold: 10 blocks per packet.
        if d2 > 100.0 {
            tracing::warn!("{} moved too quickly! {:.1} blocks", p.name(), d2.sqrt());
            let (pos, yaw, pitch) = (p.pos, p.yaw, p.pitch);
            self.teleport(ctx, i, pos, yaw, pitch);
            return;
        }
        let old_chunk = p.chunk();
        if new != p.pos {
            record_idle_activity(
                &mut p.last_activity,
                ctx.config.player_idle_timeout_minutes,
                Instant::now,
            );
            p.cancel_mining();
        }
        let previous = p.pos;
        p.visibility_moved |= (new[0], new[2]) != (previous[0], previous[2]);
        p.pos = new;
        if ctx.config.experimental_vitals {
            p.vitals.set_hot_floor_sample(m.on_ground.then_some(ctx.tick));
            p.vitals.sample_water_position(Some(ctx.tick));
            if new != previous || was_on_ground != m.on_ground {
                self.observe_vitals(ctx, i, previous, new, was_on_ground, m.on_ground);
            }
        }
        if self.players[i].chunk() != old_chunk {
            self.update_view(ctx, i);
        }
        if ctx.config.experimental_pressure_plates && (new != previous || was_on_ground != m.on_ground) {
            self.activate_plate(ctx, i);
        }
        if ctx.config.experimental_redstone_ore_step && m.on_ground && (new != previous || !was_on_ground) {
            self.step_on_redstone_ore(ctx, i, previous, was_on_ground);
        }
    }

    fn step_on_redstone_ore(&mut self, ctx: &Shared<'_>, i: usize, previous: [f64; 3], was_on_ground: bool) {
        use super::block::redstone_ore_touch::{lit, standing_cell};
        use morecore_types::Direction;

        let p = &self.players[i];
        let Some(feet) = standing_cell(p.pos) else {
            return;
        };
        let chunk = feet.chunk();
        if p.game_mode != GameMode::Creative
            || p.sneaking
            || !Self::plate_player_ready(p, feet)
            || (was_on_ground && standing_cell(previous) == Some(feet))
            || !(ctx.world.min_y() + 1..ctx.world.max_y()).contains(&feet.y)
            || !self.may_use(chunk)
        {
            return;
        }
        if ![feet, feet.relative(Direction::Up)].into_iter().all(|pos| {
            self.chunks
                .loaded_terrain_block(pos)
                .is_some_and(BlockState::is_air)
        }) {
            return;
        }
        let floor = feet.relative(Direction::Down);
        let Some(current) = self.chunks.loaded_terrain_block(floor) else {
            return;
        };
        if let Some(next) = lit(current).filter(|&next| next != current) {
            self.change_blocks(ctx, &[(floor, next)], None);
        }
    }

    /// One conservative hot-floor contact: grounded over the centre of an owned,
    /// already-sent magma block, with air at feet and head. Never loads terrain.
    fn tick_hot_floor(&mut self, ctx: &Shared<'_>) {
        use morecore_types::{Direction, GameMode};

        let mut hurt = Vec::new();
        for (index, p) in self.players.iter_mut().enumerate() {
            if p.removed
                || !p.vitals.is_alive()
                || p.awaiting_teleport.is_some()
                || p.dimension_switch_pending
                || !p.on_ground
                || p.sneaking
                || !matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
                || !p.vitals.has_recent_hot_floor_sample(ctx.tick)
            {
                continue;
            }
            let [x, y, z] = p.pos;
            if (y - y.round()).abs() >= 0.001
                || !(0.3..=0.7).contains(&(x - x.floor()))
                || !(0.3..=0.7).contains(&(z - z.floor()))
            {
                continue;
            }
            let feet = BlockPos::new(x.floor() as i32, y.round() as i32, z.floor() as i32);
            let chunk = feet.chunk();
            if !self.sections.owns(SectionPos::of(chunk)) || !p.view.sent.contains(&chunk) {
                continue;
            }
            if self.chunks.block(feet).is_some_and(BlockState::is_air)
                && self
                    .chunks
                    .block(feet.relative(Direction::Up))
                    .is_some_and(BlockState::is_air)
                && self
                    .chunks
                    .block(feet.relative(Direction::Down))
                    .is_some_and(|floor| floor.block().name == "magma_block")
                && p.vitals.hot_floor_due(ctx.tick)
                && p.apply_hurt_with_exhaustion(
                    1.0,
                    ctx.config.experimental_death,
                    "You discovered the floor was lava.",
                    Some(0.1), // Java minecraft:hot_floor damage source exhaustion.
                )
            {
                hurt.push(index);
            }
        }
        for index in hurt {
            tracker::broadcast_environmental_hurt(self, ctx, index, "minecraft:hot_floor");
        }
    }

    /// Tick confirmed Survival/Adventure players below the dimension's void
    /// threshold without reading chunks or demanding movement packet spam.
    fn tick_void(&mut self, ctx: &Shared<'_>) {
        use morecore_types::GameMode;

        let mut hurt = Vec::new();
        for (index, player) in self.players.iter_mut().enumerate() {
            if !player.removed
                && player.awaiting_teleport.is_none()
                && !player.dimension_switch_pending
                && matches!(player.game_mode, GameMode::Survival | GameMode::Adventure)
                && player
                    .vitals
                    .void_hurt_due(ctx.tick, player.pos[1], ctx.world.min_y())
                && player.apply_hurt(
                    super::vitals::VOID_DAMAGE,
                    ctx.config.experimental_death,
                    "You fell out of the world.",
                )
            {
                hurt.push(index);
            }
        }
        for index in hurt {
            tracker::broadcast_environmental_hurt(self, ctx, index, "minecraft:out_of_world");
        }
    }

    /// Damage on the exact dry center of an already-sent campfire. The
    /// existing hot-contact cadence is shared, so crossing to magma cannot double-hit.
    fn tick_campfire_contact(&mut self, ctx: &Shared<'_>) {
        use morecore_types::{Direction, GameMode};

        let mut hurt = Vec::new();
        for (index, player) in self.players.iter_mut().enumerate() {
            if player.removed
                || !player.vitals.is_alive()
                || player.awaiting_teleport.is_some()
                || player.dimension_switch_pending
                || !player.on_ground
                || !matches!(player.game_mode, GameMode::Survival | GameMode::Adventure)
                || !player.vitals.has_recent_hot_floor_sample(ctx.tick)
            {
                continue;
            }
            let [x, y, z] = player.pos;
            if !super::fall::partial_landing_height(x, y, z, super::vitals::CAMPFIRE_CONTACT_HEIGHT) {
                continue;
            }
            let cell = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
            let chunk = cell.chunk();
            if !self.sections.owns(SectionPos::of(chunk)) || !player.view.sent.contains(&chunk) {
                continue;
            }
            let Some(state) = self.chunks.loaded_terrain_block(cell) else {
                continue;
            };
            let Some(damage) = super::vitals::campfire_contact_damage(
                state.block().name,
                state.get("lit"),
                state.get("waterlogged"),
            ) else {
                continue;
            };
            if self
                .chunks
                .loaded_terrain_block(cell.relative(Direction::Up))
                .is_some_and(BlockState::is_air)
                && self
                    .chunks
                    .loaded_terrain_block(cell.relative(Direction::Up).relative(Direction::Up))
                    .is_some_and(BlockState::is_air)
                && player.vitals.hot_floor_due(ctx.tick)
                && player.apply_hurt_with_exhaustion(
                    damage,
                    ctx.config.experimental_death,
                    "You walked into a campfire.",
                    Some(0.1),
                )
            {
                hurt.push(index);
            }
        }
        for index in hurt {
            tracker::broadcast_environmental_hurt(self, ctx, index, "minecraft:campfire");
        }
    }

    /// Bounded no-Respiration drowning for fresh positions in source water or
    /// known dry air. Publish the exact reducer's air supply only to its
    /// owner, without loading terrain or simulating fluids.
    fn tick_drowning(&mut self, ctx: &Shared<'_>) {
        use super::vitals::{AirMedium, source_air_medium, water_continues_above};
        use morecore_types::Direction;

        let source_water =
            |block: BlockState| block.block().name == "water" && block.get("level") == Some("0");
        let dry_air = |block: BlockState| matches!(block.block().name, "air" | "cave_air" | "void_air");
        let mut hurt = Vec::new();
        for (index, p) in self.players.iter_mut().enumerate() {
            let medium = if !p.removed
                && p.awaiting_teleport.is_none()
                && !p.dimension_switch_pending
                && matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
                && p.inventory.has_known_unprotected_air_supply()
                && p.vitals.has_recent_water_position(ctx.tick)
            {
                let [x, y, z] = p.pos;
                let eye = y + super::interact::eye_height(p);
                let feet = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
                let head = BlockPos::new(feet.x, eye.floor() as i32, feet.z);
                let chunk = feet.chunk();
                if self.sections.owns(SectionPos::of(chunk)) && p.view.sent.contains(&chunk) {
                    match self.chunks.loaded_terrain_block(head) {
                        Some(block) if dry_air(block) => AirMedium::Dry,
                        Some(block)
                            if source_water(block)
                                && self.chunks.loaded_terrain_block(feet).is_some_and(source_water) =>
                        {
                            let above = self.chunks.loaded_terrain_block(head.relative(Direction::Up));
                            source_air_medium(eye - eye.floor(), water_continues_above(above))
                        }
                        _ => AirMedium::Uncertain,
                    }
                } else {
                    AirMedium::Uncertain
                }
            } else {
                AirMedium::Uncertain
            };
            if p.vitals.drowning_due(ctx.tick, medium)
                && p.apply_hurt(2.0, ctx.config.experimental_death, "You drowned.")
            {
                hurt.push(index);
            }
            if !p.removed && !p.conn.is_closed() {
                p.sync_own_air_supply(ctx.tick);
            }
        }
        for index in hurt {
            tracker::broadcast_environmental_hurt(self, ctx, index, "minecraft:drown");
        }
    }

    fn observe_vitals(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        previous: [f64; 3],
        next: [f64; 3],
        was_on_ground: bool,
        on_ground: bool,
    ) {
        use super::fall::FallSurface;
        use morecore_types::{Direction, GameMode};

        let p = &mut self.players[i];
        if !matches!(p.game_mode, GameMode::Survival | GameMode::Adventure) {
            p.fall.reset();
            return;
        }
        let [x, y, z] = next;
        let feet = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        let chunk = feet.chunk();
        let air = |pos| self.chunks.block(pos).is_some_and(BlockState::is_air);
        let owned = self.sections.owns(SectionPos::of(chunk)) && p.view.sent.contains(&chunk);
        let straight = previous[0].floor() == x.floor() && previous[2].floor() == z.floor();
        let partial_floor = if owned
            && on_ground
            && straight
            && air(feet.relative(Direction::Up))
            && air(feet.relative(Direction::Up).relative(Direction::Up))
        {
            self.chunks
                .loaded_terrain_block(feet)
                .and_then(|floor| {
                    let name = floor.block().name;
                    let (height, surface) = if name == "honey_block" {
                        (15.0 / 16.0, FallSurface::ReducedDamage)
                    } else if let Some(top) = super::fall::soil_landing_top(name, floor.get("moisture")) {
                        (top, FallSurface::Landed)
                    } else if name.ends_with("_bed") && matches!(floor.get("part"), Some("head" | "foot")) {
                        (9.0 / 16.0, FallSurface::Bed)
                    } else if super::mining::dry_stone_slab_floor(floor, y - y.floor()) {
                        (super::fall::DRY_LOWER_STONE_SLAB_HEIGHT, FallSurface::Landed)
                    } else if morecore_data::block_has_tag(floor.block_id(), "wool_carpets") {
                        let support = self.chunks.loaded_terrain_block(feet.relative(Direction::Down));
                        return super::fall::wool_on_stone_landing(
                            next,
                            true,
                            support.map(|floor| floor.block().name),
                        )
                        .then_some(FallSurface::Landed);
                    } else {
                        return None;
                    };
                    super::fall::partial_landing_height(x, y, z, height).then_some(surface)
                })
                .or_else(|| {
                    if ((y - y.floor()) - 0.5).abs() >= 0.001 || !air(feet) {
                        return None;
                    }
                    self.chunks
                        .loaded_terrain_block(feet.relative(Direction::Down))
                        .and_then(|floor| {
                            super::fall::centered_oak_fence_landing(
                                next,
                                true,
                                floor.block().name,
                                floor.get("waterlogged"),
                            )
                            .then_some(FallSurface::Landed)
                        })
                })
        } else {
            None
        };
        let loaded = owned && (partial_floor.is_some() || air(feet)) && air(feet.relative(Direction::Up));
        let dry_full_floor = |pos: BlockPos| {
            self.chunks.block(pos.relative(Direction::Down)).filter(|floor| {
                let info = morecore_world::state::StateInfo::of(floor.0);
                info.blocks_motion()
                    && !info.has_fluid()
                    && (info.light_filter() == 15
                        || super::fall::dry_upper_stone_slab(
                            floor.block().name,
                            floor.get("type"),
                            floor.get("waterlogged"),
                        ))
            })
        };
        let floor = (loaded && (y - y.round()).abs() < 0.001)
            .then(|| dry_full_floor(feet))
            .flatten();
        let clear_column = loaded
            && if straight {
                let from = previous[1].floor() as i32;
                let (low, high) = (feet.y.min(from), feet.y.max(from));
                (low..=high).all(|fy| {
                    (partial_floor.is_some() && fy == feet.y) || air(BlockPos::new(feet.x, fy, feet.z))
                })
            } else {
                let from = BlockPos::new(
                    previous[0].floor() as i32,
                    previous[1].floor() as i32,
                    previous[2].floor() as i32,
                );
                y <= previous[1] && super::fall::clear_cardinal_fall_span(from, feet, air)
            };
        let surface = if !clear_column {
            FallSurface::Unknown
        } else if !on_ground {
            FallSurface::Air
        } else if let Some(partial) = partial_floor {
            partial
        } else {
            match floor {
                Some(floor) if floor.block().name == "hay_block" => FallSurface::ReducedDamage,
                Some(_) => FallSurface::Landed,
                None if (y - y.round()).abs() < 0.001
                    && self
                        .chunks
                        .loaded_terrain_block(feet.relative(Direction::Down))
                        .is_some_and(|floor| floor.block().name == "slime_block") =>
                {
                    super::fall::slime_landing_surface(p.sneaking)
                }
                None => FallSurface::Unknown,
            }
        };
        let was_hurt = p
            .fall
            .observe(previous[1], y, surface, ctx.tick)
            .is_some_and(|amount| {
                p.apply_hurt(
                    amount,
                    ctx.config.experimental_death,
                    "You fell from a high place.",
                )
            });
        let mut changed = false;
        let distance = (x - previous[0]).hypot(z - previous[2]);
        // A stock jump can cross an adjacent face in the same dry chunk.
        // Verify support at the launch point, not at the destination.
        let launch = BlockPos::new(
            previous[0].floor() as i32,
            previous[1].floor() as i32,
            previous[2].floor() as i32,
        );
        let dry_slab_at_feet = |height_in_block| {
            self.chunks
                .loaded_terrain_block(feet)
                .is_some_and(|state| super::mining::dry_stone_slab_floor(state, height_in_block))
        };
        if was_on_ground && !on_ground {
            let full_jump = (previous[1] - previous[1].round()).abs() < 0.001
                && launch.y == feet.y
                && (if straight {
                    clear_column
                } else {
                    owned && super::fall::clear_cardinal_jump_span(launch, feet, air)
                })
                && dry_full_floor(launch).is_some();
            let slab_jump = !full_jump
                && owned
                && super::fall::centered_slab_jump_span(previous, next)
                && dry_slab_at_feet(previous[1] - previous[1].floor())
                && air(feet.relative(Direction::Up))
                && air(feet.relative(Direction::Up).relative(Direction::Up));
            if full_jump || slab_jump {
                changed |= p
                    .fall
                    .jump_cost(y - previous[1], distance, p.sprinting, ctx.tick)
                    .is_some_and(|cost| p.vitals.exhaust(cost));
            }
        }
        // A small verified underwater slice: both eyes lie well inside source
        // water in one loaded chunk; the swept same or cardinal columns
        // must be known source water through both eyes. Excludes diagonals,
        // chunk boundaries, flow, waterlogging and inferred swimming pose.
        let prior_feet = BlockPos::new(previous[0].floor() as i32, feet.y, previous[2].floor() as i32);
        if !on_ground
            && !was_on_ground
            && p.last_sprint_cost != Some(ctx.tick)
            && p.vitals.is_alive()
            && prior_feet.chunk() == chunk
            && super::vitals::water_columns_adjacent([prior_feet.x, prior_feet.z], [feet.x, feet.z])
            && self.sections.owns(SectionPos::of(chunk))
            && p.view.sent.contains(&chunk)
            && let Some(cost) =
                super::vitals::submerged_movement_cost([x - previous[0], y - previous[1], z - previous[2]])
        {
            let eye_height = super::interact::eye_height(p);
            let low_eye = previous[1].min(y) + eye_height;
            let high_eye = previous[1].max(y) + eye_height;
            if [low_eye, high_eye]
                .into_iter()
                .all(|eye| eye - eye.floor() <= 0.8)
                && super::vitals::source_water_span(
                    [prior_feet.x, prior_feet.z],
                    [feet.x, feet.z],
                    previous[1].min(y).floor() as i32,
                    high_eye.floor() as i32,
                    |x, y, z| {
                        self.chunks
                            .loaded_terrain_block(BlockPos::new(x, y, z))
                            .is_some_and(|block| {
                                block.block().name == "water" && block.get("level") == Some("0")
                            })
                    },
                )
            {
                p.last_sprint_cost = Some(ctx.tick);
                changed |= p.vitals.exhaust(cost);
            }
        }
        // Surface wading: within one loaded and sent chunk, both endpoint
        // columns must have exact source feet and dry air above. A straight
        // segment between cardinal neighbors crosses no unverified third cell.
        if !on_ground
            && !was_on_ground
            && p.last_sprint_cost != Some(ctx.tick)
            && p.vitals.is_alive()
            && prior_feet.chunk() == chunk
            && super::vitals::water_columns_adjacent([prior_feet.x, prior_feet.z], [feet.x, feet.z])
            && previous[1].floor() as i32 == feet.y
            && previous[1].max(y) - f64::from(feet.y) <= 0.8
            && self.sections.owns(SectionPos::of(chunk))
            && p.view.sent.contains(&chunk)
            && let Some(cost) =
                super::vitals::wading_movement_cost([x - previous[0], y - previous[1], z - previous[2]])
        {
            let eye_height = super::interact::eye_height(p);
            let low_eye = previous[1].min(y) + eye_height;
            let high_eye = previous[1].max(y) + eye_height;
            if low_eye.floor() as i32 > feet.y
                && [prior_feet, feet].into_iter().enumerate().all(|(index, column)| {
                    (index == 1 && prior_feet == feet)
                        || (self.chunks.loaded_terrain_block(column).is_some_and(|block| {
                            block.block().name == "water" && block.get("level") == Some("0")
                        }) && (feet.y + 1..=high_eye.floor() as i32).all(|cell_y| {
                            self.chunks
                                .loaded_terrain_block(BlockPos::new(column.x, cell_y, column.z))
                                .is_some_and(BlockState::is_air)
                        }))
                })
            {
                p.last_sprint_cost = Some(ctx.tick);
                changed |= p.vitals.exhaust(cost);
            }
        }
        // A partial Landed surface can also be the top of a fence;
        // the slab-specific horizontal sprint budget needs the actual slab.
        let on_slab = partial_floor == Some(FallSurface::Landed)
            && super::vitals::same_grounded_slab_height(previous[1], y, was_on_ground)
            && dry_slab_at_feet(y - y.floor());
        if p.sprinting
            && on_ground
            && (floor.is_some() || on_slab)
            && p.last_sprint_cost != Some(ctx.tick)
            && let Some(cost) = super::vitals::sprint_movement_cost(distance)
        {
            p.last_sprint_cost = Some(ctx.tick);
            changed |= p.vitals.exhaust(cost);
        }
        if changed {
            p.send_vitals();
        }
        if was_hurt {
            tracker::broadcast_environmental_hurt(self, ctx, i, "minecraft:fall");
        }
    }

    /// Disconnects player `i` with `reason`: its packets stop now, the global phase removes it.
    pub fn kick(&mut self, i: usize, reason: Text) {
        let p = &mut self.players[i];
        if p.removed {
            return;
        }
        p.removed = true;
        p.cancel_mining();
        let player = p.id;
        self.tasks.push(GlobalTask::Remove {
            player,
            reason: format!("kicked: {}", reason.to_plain()),
            kick: Some(Box::new(reason)),
        });
    }

    /// Moves a player (server-side teleport) and waits for the client to confirm it.
    pub fn teleport(&mut self, ctx: &Shared<'_>, i: usize, pos: [f64; 3], yaw: f32, pitch: f32) {
        self.teleport_measured(ctx, i, pos, yaw, pitch, false);
    }

    pub(super) fn teleport_measured(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
        measured: bool,
    ) -> Option<Instant> {
        let p = &mut self.players[i];
        p.next_teleport_id = p.next_teleport_id.wrapping_add(1);
        let id = p.next_teleport_id;
        p.awaiting_teleport = Some((id, ctx.tick));
        p.close_chest(true);
        if p.close_projected_menu(true) {
            Self::send_plain_inventory_snapshot(p);
        }
        p.cancel_mining();
        p.fall.reset();
        p.cancel_eating();
        p.regen.reset();
        p.vitals.reset_starvation();
        p.vitals.set_hot_floor_sample(None);
        p.vitals.sample_water_position(None);
        p.pos = pos;
        p.yaw = yaw;
        p.pitch = pitch;
        p.conn.send(&SyncPlayerPosition {
            teleport_id: id,
            pos,
            velocity: [0.0; 3],
            yaw,
            pitch,
            relative: 0,
        });
        let enqueue_attempt = measured.then(Instant::now);
        self.update_view(ctx, i);
        self.visibility_dirty = true;
        enqueue_attempt
    }

    /// Re-centres a player's chunk view after a move or a view distance change; the sections the
    /// region needs follow the view.
    pub fn update_view(&mut self, ctx: &Shared<'_>, i: usize) {
        let radius = self.players[i].view_radius(ctx.config.view_distance);
        let p = &mut self.players[i];
        let center = p.chunk();
        if center == p.view.center && radius == p.view.radius {
            return;
        }
        if center != p.view.center {
            p.conn.send(&SetCenterChunk {
                x: center.x,
                z: center.z,
            });
        }
        let change = p.view.update(center, radius);
        for pos in change.forget {
            p.conn.send(&ForgetChunk { x: pos.x, z: pos.z });
            self.chunks.remove_viewer(pos, ctx.tick);
        }
        let claim = claim_of(center, radius);
        if claim != p.claim {
            // New sections first, so a section in both never drops to no references.
            for s in claim.difference(p.claim) {
                self.sections.add_ref(s);
            }
            for s in p.claim.difference(claim) {
                self.sections.remove_ref(s);
            }
            p.claim = claim;
        }
        self.visibility_dirty = true;
    }

    fn resend_teleports(&mut self, ctx: &Shared<'_>) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let due = !p.removed
                && p.awaiting_teleport
                    .is_some_and(|(_, sent)| ctx.tick - sent >= TELEPORT_RESEND_TICKS);
            if due {
                let (pos, yaw, pitch) = (p.pos, p.yaw, p.pitch);
                self.teleport(ctx, i, pos, yaw, pitch);
            }
        }
    }

    fn send_chunks(&mut self, ctx: &Shared<'_>) {
        let legacy_limit = ctx.config.legacy_chunk_sends_per_tick as usize;
        let Region {
            players,
            chunks,
            sections,
            visibility_dirty,
            ..
        } = self;
        // One batch buffer for the region's delivery pass, not one allocation per player.
        let mut positions = Vec::new();
        for p in players.iter_mut() {
            if !p.view.has_pending() || p.removed {
                continue;
            }
            // Chunks in sections the region does not own yet wait for the next tick.
            let owned = |pos: ChunkPos| {
                sections.owns(SectionPos::of(pos)) && (!ctx.config.persistent_world || chunks.is_loaded(pos))
            };
            let batching = p.version.has_configuration_state();
            if batching {
                p.view.next_batch_into(&mut positions, owned);
            } else if p.conn.queued() < LEGACY_QUEUE_LIMIT {
                p.view.next_legacy_into(&mut positions, legacy_limit, owned);
            } else {
                continue;
            }
            if positions.is_empty() {
                continue;
            }
            if batching {
                p.conn.send(&ChunkBatchStart);
            }
            for &pos in &positions {
                let frames: Option<Arc<ChunkFrames>> = if load(chunks, sections, pos, ctx) {
                    chunks.frames(pos)
                } else {
                    None
                };
                if let Some(frames) = frames {
                    chunks.add_viewer(pos);
                    p.conn.send_chunk(&frames);
                }
            }
            if batching {
                p.conn.send(&ChunkBatchFinished {
                    size: positions.len() as i32,
                });
            }
            *visibility_dirty = true;
        }
    }

    fn kick_idle(&mut self, ctx: &Shared<'_>, now: Instant) {
        let minutes = ctx.config.player_idle_timeout_minutes;
        if minutes == 0 {
            return;
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        for i in 0..self.players.len() {
            let p = &self.players[i];
            if !p.removed && now.saturating_duration_since(p.last_activity) >= limit {
                self.kick(i, Text::translatable("multiplayer.disconnect.idling", Vec::new()));
            }
        }
    }

    fn kick_overloaded(&mut self) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            if p.conn.overloaded() && !p.removed {
                tracing::warn!(
                    "{} is not reading fast enough ({} bytes queued)",
                    p.name(),
                    p.conn.queued()
                );
                self.kick(i, Text::translatable("disconnect.timeout", Vec::new()));
            }
        }
    }

    /// Loaded chunks and their approximate memory.
    pub fn chunk_stats(&self) -> (usize, usize) {
        (self.chunks.len(), self.chunks.memory())
    }
}

/// Blocks as placement rules see them: loaded on demand, unusable chunks read as air.
pub struct Blocks<'a> {
    chunks: &'a mut Chunks,
    sections: &'a mut Sections,
    ctx: &'a Shared<'a>,
    pub(super) missing: bool,
}

impl super::block::BlockGetter for Blocks<'_> {
    fn loaded_block(&self, pos: BlockPos) -> Option<BlockState> {
        self.sections
            .owns(SectionPos::of(pos.chunk()))
            .then(|| self.chunks.loaded_terrain_block(pos))
            .flatten()
    }

    fn block(&mut self, pos: BlockPos) -> BlockState {
        if load(self.chunks, self.sections, pos.chunk(), self.ctx) {
            self.chunks.block(pos).unwrap_or(BlockState::AIR)
        } else {
            self.missing = self.ctx.config.persistent_world;
            BlockState::AIR
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_protocol::packets::play::ItemStack;

    #[test]
    fn periodic_detector_uses_world_age_not_server_or_daytime_and_drops_stale_work() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::regions::Regionizer;
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        fn scene<'a>(
            config: &'a ServerConfig,
            world: &'a super::super::world::WorldInfo,
            tick: u64,
        ) -> Shared<'a> {
            Shared {
                config,
                world,
                tick,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            }
        }

        for enabled in [false, true] {
            let mut props = Properties::default();
            props.fill_defaults();
            let mut core = CoreFile::default();
            core.world.experimental_block_use = true;
            core.world.experimental_daylight_detector_use = true;
            core.world.experimental_daylight_detector_periodic = enabled;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            let mut world = super::super::world::WorldInfo::flat_overworld(FlatSettings::default());
            let detector = BlockPos::new(8, 4, 8);
            let roof = detector.relative(morecore_types::Direction::Up);
            let initial = BlockState::parse("daylight_detector[inverted=false,power=4]").unwrap();
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(detector.chunk()));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();

            assert_eq!(
                region.set_block(detector, initial, &scene(&config, &world, 1)),
                Some(BlockState::AIR)
            );
            region.watch_daylight_detector(&scene(&config, &world, 1), detector);
            assert!(
                region.daylight_watches.is_empty(),
                "a loaded but unsent holder is not admitted"
            );
            region.chunks.add_viewer(detector.chunk());
            region.watch_daylight_detector(&scene(&config, &world, 1), detector);
            assert_eq!(region.daylight_watches.is_empty(), !enabled);

            world.age = 19;
            world.day_time = 12_031;
            region.tick_daylight_detector_watches(&scene(&config, &world, 20)); // Server tick divisible by 20.
            assert_eq!(region.chunks.block(detector), Some(initial));
            world.day_time = 6_000; // Manual clock jump to another multiple of 20.
            region.tick_daylight_detector_watches(&scene(&config, &world, 40));
            assert_eq!(region.chunks.block(detector), Some(initial));

            world.age = 20;
            world.day_time = 12_031; // Native first-dusk periodic witness.
            let generation_before = region.daylight_watches.source_snapshot(detector).map(|s| s.1);
            region.tick_daylight_detector_watches(&scene(&config, &world, 41));
            assert_eq!(
                region.daylight_watches.source_snapshot(detector).map(|s| s.1),
                generation_before
            );
            let sampled = initial.with("power", "6").unwrap();
            assert_eq!(
                region.chunks.block(detector),
                Some(if enabled { sampled } else { initial })
            );
            if !enabled {
                assert!(!region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, initial));
                continue;
            }
            assert!(region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            // The same clock command helper as Game::set_time. Jump out and
            // back without a tick: identical display/age/time is still stale.
            world.set_day_time_command(false, 6000);
            world.set_day_time_command(false, 12_031);
            assert_eq!(world.day_time, 12_031);
            assert!(!region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            world.age = 40;
            region.tick_daylight_detector_watches(&scene(&config, &world, 41));
            assert!(region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            assert_eq!(
                region.set_block(detector, sampled, &scene(&config, &world, 41)),
                Some(sampled)
            );
            assert!(!region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            assert!(
                !region.daylight_watches.is_empty(),
                "same-state write retains enrollment"
            );
            world.age = 60;
            region.tick_daylight_detector_watches(&scene(&config, &world, 41));
            assert!(region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            let before_roof = region.daylight_watches.source_snapshot(detector).unwrap().1;
            let sky_test = BlockState::default_of("glass").unwrap();
            region
                .set_block(roof, sky_test, &scene(&config, &world, 41))
                .unwrap();
            assert!(!region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            region
                .set_block(roof, BlockState::AIR, &scene(&config, &world, 41))
                .unwrap();
            assert!(!region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));
            assert_ne!(
                region.daylight_watches.source_snapshot(detector).unwrap().1,
                before_roof
            );
            world.age = 80;
            region.tick_daylight_detector_watches(&scene(&config, &world, 41));
            assert!(region.sampled_daylight_is_current(&scene(&config, &world, 41), detector, sampled));

            world.day_time = 13_015;
            world.age = 100;
            region.chunks.remove_viewer(detector.chunk(), 42);
            region.tick_daylight_detector_watches(&scene(&config, &world, 43));
            assert_eq!(
                region.chunks.block(detector),
                Some(sampled),
                "invisible registered detector stays unchanged"
            );
            region.chunks.add_viewer(detector.chunk());
            region
                .set_block(
                    roof,
                    BlockState::default_of("glass").unwrap(),
                    &scene(&config, &world, 44),
                )
                .unwrap();
            world.age = 120;
            region.tick_daylight_detector_watches(&scene(&config, &world, 45));
            assert_eq!(
                region.chunks.block(detector),
                Some(sampled),
                "transparent roof still denies this clear-sky slice"
            );
            region
                .set_block(roof, BlockState::AIR, &scene(&config, &world, 46))
                .unwrap();
            world.age = 140;
            region.tick_daylight_detector_watches(&scene(&config, &world, 47));
            assert_eq!(region.chunks.block(detector), initial.with("power", "2"));

            region
                .set_block(detector, BlockState::AIR, &scene(&config, &world, 48))
                .unwrap();
            assert!(region.daylight_watches.is_empty());
            // A plain raw/command replacement is not a confirmed use or placement.
            region
                .set_block(detector, initial, &scene(&config, &world, 49))
                .unwrap();
            world.age = 160;
            world.day_time = 6_000;
            region.tick_daylight_detector_watches(&scene(&config, &world, 50));
            assert_eq!(region.chunks.block(detector), Some(initial));

            // Independently enrolled detector: the native normal output
            // changes 15→14 at 7705, but display remains 15 until age 200.
            world.age = 180;
            world.set_day_time_command(false, 7_704);
            region.watch_daylight_detector(&scene(&config, &world, 51), detector);
            region.tick_daylight_detector_watches(&scene(&config, &world, 51));
            let sun = initial.with("power", "15").unwrap();
            assert!(region.sampled_daylight_is_current(&scene(&config, &world, 51), detector, sun));
            for age in [181, 184, 199] {
                world.age = age;
                world.day_time = 7_704 + (age - 180);
                assert_eq!(region.chunks.block(detector), Some(sun));
                assert!(region.sampled_daylight_is_current(&scene(&config, &world, 52), detector, sun));
            }
            world.age = 200;
            world.day_time += 1;
            // An inbox or early-stage release sees no old sample at age 200.
            assert!(!region.sampled_daylight_is_current(&scene(&config, &world, 53), detector, sun));
            assert_eq!(region.chunks.block(detector), Some(sun));
            region.tick_daylight_detector_watches(&scene(&config, &world, 53));
            let refreshed = initial.with("power", "14").unwrap();
            assert_eq!(region.chunks.block(detector), Some(refreshed));
            assert!(region.sampled_daylight_is_current(&scene(&config, &world, 53), detector, refreshed));
        }
    }

    #[test]
    fn observed_lamp_input_needs_certified_same_holder_source_and_never_mutates() {
        use super::super::block::lamp_power::DaylightLampObservation::{KnownZero, Powered, Unknown};
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::regions::Regionizer;
        use morecore_protocol::frame::FrameEncoder;
        use morecore_types::Direction;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        core.world.experimental_daylight_detector_use = true;
        core.world.experimental_daylight_detector_periodic = true;
        core.world.experimental_direct_redstone = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        let mut world = super::super::world::WorldInfo::flat_overworld(FlatSettings::default());
        let source = BlockPos::new(8, 4, 8);
        let boundary_source = BlockPos::new(15, 4, 8);
        let boundary_lamp = boundary_source.relative(Direction::East);
        let lamp = BlockState::parse("redstone_lamp[lit=false]").unwrap();
        let daylight = BlockState::parse("daylight_detector[inverted=false,power=15]").unwrap();
        let night = daylight.with("power", "0").unwrap();
        let redstone = BlockState::default_of("redstone_block").unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(source.chunk()));
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();
        fn at<'a>(config: &'a ServerConfig, world: &'a super::super::world::WorldInfo) -> Shared<'a> {
            Shared {
                config,
                world,
                tick: 1,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            }
        }

        assert!(region.set_block(source, daylight, &at(&config, &world)).is_some());
        region.chunks.add_viewer(source.chunk());
        for side in Direction::ALL.into_iter().filter(|&side| side != Direction::Up) {
            assert!(
                region
                    .set_block(source.relative(side), lamp, &at(&config, &world))
                    .is_some()
            );
        }
        let east = source.relative(Direction::East);
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), east),
            Some(Unknown)
        );
        region.watch_daylight_detector(&at(&config, &world), source);
        region.certify_daylight_sample(&at(&config, &world), source, daylight);
        for side in Direction::ALL.into_iter().filter(|&side| side != Direction::Up) {
            let neighbor = source.relative(side);
            assert_eq!(
                region.observe_sampled_daylight_lamp(&at(&config, &world), neighbor),
                Some(Powered)
            );
            assert_eq!(region.chunks.block(neighbor), Some(lamp));
        }

        let roof = source.relative(Direction::Up);
        assert!(region.set_block(roof, lamp, &at(&config, &world)).is_some());
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), roof),
            Some(Unknown)
        );
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), east),
            Some(Unknown)
        );
        assert!(
            region
                .set_block(roof, BlockState::AIR, &at(&config, &world))
                .is_some()
        );
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), east),
            Some(Unknown)
        );

        let backup = east.relative(Direction::East);
        assert!(region.set_block(backup, redstone, &at(&config, &world)).is_some());
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), east),
            Some(Powered)
        );
        assert!(
            region
                .set_block(backup, BlockState::AIR, &at(&config, &world))
                .is_some()
        );

        world.set_day_time_command(false, 18_000);
        world.age = 20;
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), east),
            Some(Unknown)
        );
        region.tick_daylight_detector_watches(&at(&config, &world));
        assert_eq!(region.chunks.block(source), Some(night));
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), east),
            Some(KnownZero)
        );

        world.set_day_time_command(false, 6000);
        assert!(
            region
                .set_block(boundary_source, daylight, &at(&config, &world))
                .is_some()
        );
        assert!(
            region
                .set_block(boundary_lamp, lamp, &at(&config, &world))
                .is_some()
        );
        region.chunks.add_viewer(boundary_lamp.chunk());
        region.watch_daylight_detector(&at(&config, &world), boundary_source);
        region.certify_daylight_sample(&at(&config, &world), boundary_source, daylight);
        assert!(region.sampled_daylight_is_current(&at(&config, &world), boundary_source, daylight));
        assert_eq!(
            region.observe_sampled_daylight_lamp(&at(&config, &world), boundary_lamp),
            Some(Unknown)
        );
        assert_eq!(region.chunks.block(boundary_lamp), Some(lamp));
    }

    #[test]
    fn serial_and_parallel_region_ticks_preserve_button_deadlines_through_topology() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{region_tick_fault::tick_regions, regions::Regionizer, world::WorldInfo};
        use morecore_protocol::frame::FrameEncoder;
        use std::path::Path;

        let mut properties = Properties::default();
        properties.fill_defaults();
        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        let config = ServerConfig::from_parts(Path::new("."), &properties, &core).unwrap();
        let world = WorldInfo::flat_overworld(Default::default());
        let positions = [BlockPos::new(8, 4, 8), BlockPos::new(264, 4, 8)];
        let endpoints = positions.map(|pos| SectionPos::of(pos.chunk()));
        let bridge = SectionPos::new(1, 0);
        let on = BlockState::parse("stone_button[face=floor,facing=north,powered=true]").unwrap();
        let off = on.with("powered", "false").unwrap();
        let ctx = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let run = |parallel| {
            let mut regions = Regionizer::<Region>::new(false);
            for section in endpoints {
                let owner = regions.create();
                regions.get_mut(owner).unwrap().sections.add_ref(section);
            }
            regions.resolve(0);
            for (i, pos) in positions.into_iter().enumerate() {
                let owner = regions.owner_of(endpoints[i]).unwrap();
                let region = regions.get_mut(owner).unwrap();
                assert_eq!(region.set_block(pos, on, &ctx(0)), Some(BlockState::AIR));
                assert!(region.schedule_button(ButtonRelease {
                    kind: ReleaseKind::Button,
                    pos,
                    expected: on,
                    released: off,
                    due: 4 + i as u64,
                }));
            }
            let mut states = Vec::new();
            for tick in 1..=6 {
                let owner = regions.owner_of(endpoints[0]).unwrap();
                if tick == 2 {
                    regions.get_mut(owner).unwrap().sections.add_ref(bridge);
                } else if tick == 3 {
                    regions.get_mut(owner).unwrap().sections.remove_ref(bridge);
                }
                regions.resolve(tick);
                regions.check();
                assert_eq!(regions.len(), if tick == 2 { 1 } else { 2 });
                let parallel_phase = parallel && regions.len() > 1;
                let slots = regions.slots_mut();
                let mut tick_regions = move || {
                    tick_regions(slots, world.dimension, tick, parallel_phase, |region| {
                        if parallel_phase {
                            assert_eq!(rayon::current_num_threads(), 2);
                        }
                        region.tick(&ctx(tick), 2, None, None);
                    })
                };
                let faults = if parallel_phase {
                    pool.install(tick_regions)
                } else {
                    tick_regions()
                };
                assert!(faults.is_empty());
                regions.check();
                states.push(positions.map(|pos| {
                    let owner = regions.owner_of(SectionPos::of(pos.chunk())).unwrap();
                    regions.get(owner).unwrap().chunks.block(pos).unwrap()
                }));
            }
            states
        };
        let expected = vec![[on, on], [on, on], [on, on], [off, on], [off, off], [off, off]];
        assert_eq!(run(false), expected);
        assert_eq!(run(true), expected);
    }

    #[test]
    fn daylight_lamp_runtime_lights_and_releases_after_four_ticks_only_when_opted_in() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::regions::Regionizer;
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        fn ctx<'a>(config: &'a ServerConfig, world: &'a super::super::world::WorldInfo) -> Shared<'a> {
            Shared {
                config,
                world,
                tick: 100 + world.age as u64,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            }
        }

        for enabled in [false, true] {
            let mut props = Properties::default();
            props.fill_defaults();
            let mut core = CoreFile::default();
            core.world.experimental_block_use = true;
            core.world.experimental_daylight_detector_use = true;
            core.world.experimental_daylight_detector_periodic = true;
            core.world.experimental_direct_redstone = true;
            core.world.experimental_daylight_detector_lamps = enabled;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            let mut world = super::super::world::WorldInfo::flat_overworld(FlatSettings::default());
            let source = BlockPos::new(8, 4, 8);
            let lamp = source.offset(1, 0, 0);
            let ordinary = source.offset(-3, 0, 0);
            let dark = BlockState::parse("redstone_lamp[lit=false]").unwrap();
            let lit = dark.with("lit", "true").unwrap();
            let detector = BlockState::parse("daylight_detector[inverted=false,power=1]").unwrap();
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(source.chunk()));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            world.set_day_time_command(false, 13_650);
            region.set_block(source, detector, &ctx(&config, &world)).unwrap();
            region.set_block(lamp, dark, &ctx(&config, &world)).unwrap();
            region.set_block(ordinary, lit, &ctx(&config, &world)).unwrap();
            region.chunks.add_viewer(source.chunk());
            region.watch_daylight_detector(&ctx(&config, &world), source);
            region.tick_daylight_detector_watches(&ctx(&config, &world));
            assert_eq!(region.chunks.block(lamp), Some(if enabled { lit } else { dark }));
            region.schedule_lamp_off(ordinary, lit, dark, 120);
            for age in 20..=24 {
                world.age = age;
                world.day_time = 13_650 + age;
                let shared = ctx(&config, &world);
                region.release_due_buttons(&shared, false);
                assert_eq!(
                    region.chunks.block(ordinary),
                    Some(if age == 24 { dark } else { lit }),
                );
                region.tick_daylight_detector_watches(&shared);
                if enabled {
                    assert_eq!(region.chunks.block(lamp), Some(lit));
                    region.release_due_buttons(&shared, true);
                }
                assert_eq!(
                    region.chunks.block(lamp),
                    Some(if enabled && age < 24 { lit } else { dark })
                );
            }
        }
    }

    #[test]
    fn opposite_daylight_detectors_handoff_same_lamp_without_release() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{regions::Regionizer, world::WorldInfo};
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::{FlatSettings, daylight_detector::daylight_detector_open_sky_1_21_11};
        use std::path::Path;

        fn ctx<'a>(config: &'a ServerConfig, world: &'a WorldInfo) -> Shared<'a> {
            Shared {
                config,
                world,
                tick: 100 + world.age as u64,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            }
        }

        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        core.world.experimental_direct_redstone = true;
        core.world.experimental_daylight_detector_use = true;
        core.world.experimental_daylight_detector_periodic = true;
        core.world.experimental_daylight_detector_lamps = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();

        let lamp = BlockPos::new(8, 4, 8);
        let off = BlockState::parse("redstone_lamp[lit=false]").unwrap();
        let on = off.with("lit", "true").unwrap();
        let normal_zero = BlockState::parse("daylight_detector[inverted=false,power=0]").unwrap();
        let inverted_zero = BlockState::parse("daylight_detector[inverted=true,power=0]").unwrap();
        for direction in [-1, 1] {
            let normal = lamp.offset(direction, 0, 0);
            let inverted = lamp.offset(-direction, 0, 0);
            let mut world = WorldInfo::flat_overworld(FlatSettings::default());
            world.set_day_time_command(false, 6000);
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(lamp.chunk()));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            let initial = ctx(&config, &world);
            for (p, state) in [(normal, normal_zero), (inverted, inverted_zero), (lamp, off)] {
                assert_eq!(region.set_block(p, state, &initial), Some(BlockState::AIR));
            }
            region.chunks.add_viewer(lamp.chunk());
            for p in [normal, inverted] {
                region.watch_daylight_detector(&initial, p);
            }
            // Sample each source in both roles; mirror the layout so either
            // coordinate order can contain the falling edge.
            for age in 0..=45 {
                world.age = age;
                let daytime = if (20..40).contains(&age) { 18000 } else { 6000 };
                world.day_time = i64::from(daytime);
                region.tick(&ctx(&config, &world), 0, None, None);
                let power = daylight_detector_open_sky_1_21_11(daytime).unwrap();
                assert_ne!(power.normal > 0, power.inverted > 0);
                assert_eq!(
                    region.chunks.block(normal),
                    normal_zero.with("power", &power.normal.to_string())
                );
                assert_eq!(
                    region.chunks.block(inverted),
                    inverted_zero.with("power", &power.inverted.to_string())
                );
                assert_eq!(
                    region.chunks.block(lamp),
                    Some(on),
                    "age {age}, direction {direction}"
                );
                assert!(
                    region.buttons.peek(lamp).is_none(),
                    "age {age}, direction {direction}"
                );
            }
        }
    }

    #[test]
    fn observer_lease_survives_daylight_fall_and_does_not_transfer_to_identical_replacement() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{regions::Regionizer, world::WorldInfo};
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        fn ctx<'a>(config: &'a ServerConfig, world: &'a WorldInfo) -> Shared<'a> {
            Shared {
                config,
                world,
                tick: 100 + world.age as u64,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            }
        }

        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        core.world.experimental_direct_redstone = true;
        core.world.experimental_observer_pulses = true;
        core.world.experimental_observer_lamps = true;
        core.world.experimental_daylight_detector_use = true;
        core.world.experimental_daylight_detector_periodic = true;
        core.world.experimental_daylight_detector_lamps = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(config.experimental_observer_lamps && config.experimental_daylight_detector_lamps);

        let source = BlockPos::new(8, 4, 8);
        let lamp = source.offset(1, 0, 0);
        let observer = source.offset(2, 0, 0);
        let trigger = source.offset(3, 0, 0);
        let light = BlockState::parse("daylight_detector[inverted=false,power=1]").unwrap();
        let dark = light.with("power", "0").unwrap();
        let off = BlockState::parse("redstone_lamp[lit=false]").unwrap();
        let on = off.with("lit", "true").unwrap();
        let listening = BlockState::parse("observer[facing=east,powered=false]").unwrap();
        let pulsing = listening.with("powered", "true").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        for replace in [false, true] {
            let mut world = WorldInfo::flat_overworld(FlatSettings::default());
            world.set_day_time_command(false, 13_650);
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(source.chunk()));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            let initial = ctx(&config, &world);
            for (p, state) in [(source, light), (lamp, off), (observer, listening)] {
                assert_eq!(region.set_block(p, state, &initial), Some(BlockState::AIR));
            }
            region.chunks.add_viewer(source.chunk());
            region.watch_daylight_detector(&initial, source);
            region.tick(&initial, 0, None, None);
            assert_eq!(region.chunks.block(lamp), Some(on));
            assert!(!region.observer_lamps.contains(lamp));
            for age in 17..=28 {
                world.age = age;
                world.day_time = 13_650 + age;
                let shared = ctx(&config, &world);
                if age == 17 {
                    assert!(region.change_blocks(&shared, &[(trigger, stone)], None));
                }
                if replace && age == 24 {
                    assert!(region.observer_lamps.contains(lamp));
                    assert!(region.buttons.peek(lamp).is_none());
                    assert!(region.change_blocks(&shared, &[(lamp, BlockState::AIR)], None));
                    assert!(region.change_blocks(&shared, &[(lamp, on)], None));
                    assert!(!region.observer_lamps.contains(lamp));
                    assert_eq!(region.buttons.peek(lamp).map(|event| event.due), Some(128));
                }
                region.tick(&shared, 0, None, None);
                if age == 20 {
                    assert_eq!(region.chunks.block(source), Some(dark));
                    assert_eq!(region.chunks.block(observer), Some(pulsing));
                }
                if age == 21 {
                    assert_eq!(region.chunks.block(observer), Some(listening));
                }
                if (19..=23).contains(&age) {
                    assert!(region.observer_lamps.contains(lamp), "age {age}");
                    assert!(region.buttons.peek(lamp).is_none(), "age {age}");
                }
                let deadline = if replace { 28 } else { 25 };
                assert_eq!(
                    region.chunks.block(lamp),
                    Some(if age < deadline { on } else { off }),
                    "age {age}, replacement {replace}"
                );
            }
            assert!(!region.observer_lamps.contains(lamp));
            assert!(region.buttons.peek(lamp).is_none());
        }
    }

    #[test]
    fn owned_post_periodic_lamp_debt_accepts_same_receiver_but_not_identical_replacement() {
        use super::super::block::daylight_lamp_release::OwnedLampRelease;
        use super::super::block::lamp_power::DaylightLampObservation::{KnownZero, Powered, Unknown};
        use super::super::daylight_watches::lamp_cells::Budget;
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::regions::Regionizer;
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        fn scene<'a>(config: &'a ServerConfig, world: &'a super::super::world::WorldInfo) -> Shared<'a> {
            Shared {
                config,
                world,
                tick: 1000 + world.age as u64,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            }
        }

        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        core.world.experimental_daylight_detector_use = true;
        core.world.experimental_daylight_detector_periodic = true;
        core.world.experimental_direct_redstone = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        let mut world = super::super::world::WorldInfo::flat_overworld(FlatSettings::default());
        let source = BlockPos::new(8, 4, 8);
        let kept = source.offset(-1, 0, 0);
        let replaced = source.offset(1, 0, 0);
        let detector = BlockState::parse("daylight_detector[inverted=false,power=1]").unwrap();
        let lamp = BlockState::parse("redstone_lamp[lit=true]").unwrap();
        let budget = Budget::default();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(source.chunk()));
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();

        world.set_day_time_command(false, 13_650);
        let mut debt = OwnedLampRelease::default();
        for (pos, state) in [(source, detector), (kept, lamp), (replaced, lamp)] {
            assert_eq!(
                region.set_block(pos, state, &scene(&config, &world)),
                Some(BlockState::AIR)
            );
        }
        region.chunks.add_viewer(source.chunk());
        region.watch_daylight_detector(&scene(&config, &world), source);
        region.tick_daylight_detector_watches(&scene(&config, &world));

        world.age = 19;
        world.day_time = 13_669;
        for pos in [kept, replaced] {
            let stamp = region.chunks.rehearse_lamp_cell_enrollment(pos, &budget).unwrap();
            let input = region.observe_sampled_daylight_lamp(&scene(&config, &world), pos);
            assert_eq!(input, Some(Powered));
            let (route, power) = region
                .certified_lamp_source_route(&scene(&config, &world), source, pos)
                .unwrap();
            assert!(power > 0);
            assert!(debt.enroll_after_periodic(world.age, pos, stamp, route, input));
        }

        world.age = 20;
        world.day_time = 13_670;
        assert_eq!(
            region.observe_sampled_daylight_lamp(&scene(&config, &world), kept),
            Some(Unknown)
        );
        assert!(
            region
                .certified_lamp_source_route(&scene(&config, &world), source, kept)
                .is_none()
        );
        region.tick_daylight_detector_watches(&scene(&config, &world));
        assert_eq!(region.chunks.block(source), detector.with("power", "0"));

        for age in 20..=24 {
            world.age = age;
            world.day_time = 13_650 + age;
            if age == 22 {
                let old = region.chunks.rehearsed_lamp_cell(replaced).unwrap();
                assert_eq!(
                    region.set_block(replaced, BlockState::AIR, &scene(&config, &world)),
                    Some(lamp)
                );
                assert_eq!(
                    region.set_block(replaced, lamp, &scene(&config, &world)),
                    Some(BlockState::AIR)
                );
                let fresh = region
                    .chunks
                    .rehearse_lamp_cell_enrollment(replaced, &budget)
                    .unwrap();
                assert_ne!(
                    fresh, old,
                    "byte-identical replacement has a new receiver identity"
                );
            }
            region.tick_daylight_detector_watches(&scene(&config, &world));
            for pos in [kept, replaced] {
                let input = region.observe_sampled_daylight_lamp(&scene(&config, &world), pos);
                assert_eq!(input, Some(KnownZero));
                assert_eq!(
                    debt.decide_after_periodic(
                        age,
                        pos,
                        region.chunks.rehearsed_lamp_cell(pos),
                        region
                            .certified_lamp_source_route(&scene(&config, &world), source, pos)
                            .map(|(route, power)| {
                                assert_eq!(power, 0);
                                route
                            }),
                        input
                    ),
                    age == 24 && pos == kept
                );
                assert_eq!(
                    region.chunks.block(pos),
                    Some(lamp),
                    "decision must never mutate terrain"
                );
            }
        }
        assert!(
            !debt.decide_after_periodic(
                world.age,
                kept,
                region.chunks.rehearsed_lamp_cell(kept),
                region
                    .certified_lamp_source_route(&scene(&config, &world), source, kept)
                    .map(|(route, _)| route),
                Some(KnownZero)
            )
        );
    }

    #[test]
    fn disabled_idle_timeout_skips_activity_clock_but_enabled_timeout_records_input() {
        let start = Instant::now();
        let later = start + Duration::from_secs(30);
        let mut last = start;
        record_idle_activity(&mut last, 0, || {
            panic!("disabled timeout must not read the clock")
        });
        assert_eq!(last, start);
        record_idle_activity(&mut last, 1, || later);
        assert_eq!(last, later);
        assert!(later.saturating_duration_since(last) < Duration::from_secs(60));
    }

    #[test]
    fn ground_item_split_with_no_opposite_players_never_visits_payloads() {
        let no_item_visits = std::iter::from_fn(|| -> Option<&'static mut GroundItem> {
            panic!("a chunk-only split side cannot hold an opposite viewer")
        });
        forget_split_ground_item_viewers(no_item_visits, &mut [], &FxHashMap::default());
    }

    #[test]
    fn player_split_preserves_old_partition_order_for_every_small_mask() {
        for mask in 0..(1 << 8) {
            let input: Vec<_> = (0..8).collect();
            let take = |index: &i32| mask & (1 << index) != 0;
            let (moved, kept): (Vec<_>, Vec<_>) = input.iter().copied().partition(take);
            let mut input = input;
            assert_eq!(split_ordered(&mut input, take), moved, "mask {mask:08b}");
            assert_eq!(input, kept, "mask {mask:08b}");
        }
        let mut input: Vec<_> = (0..500).collect();
        let base = input.as_ptr();
        assert_eq!(split_ordered(&mut input, |&i| i == 271), vec![271]);
        assert_eq!(base, input.as_ptr(), "the kept player allocation stays in place");
    }

    #[test]
    fn two_run_split_reuses_kept_storage_and_preserves_shifted_boundaries() {
        for (first, second) in [(0..1, 438..500), (123..124, 438..500), (0..199, 200..438)] {
            let mut input: Vec<_> = (0..500).collect();
            let base = input.as_ptr();
            let take = |index: &i32| first.contains(index) || second.contains(index);
            let (moved, kept): (Vec<_>, Vec<_>) = input.iter().copied().partition(take);
            assert_eq!(split_ordered(&mut input, take), moved);
            assert_eq!(input, kept);
            assert_eq!(
                base,
                input.as_ptr(),
                "both drains must keep the original allocation"
            );
        }
    }

    #[test]
    fn clustered_split_membership_matches_direct_lookups_and_disables_on_misses() {
        let parts: FxHashSet<_> = [SectionPos::new(0, 0), SectionPos::new(-1, 0)]
            .into_iter()
            .collect();
        let direct =
            |[x, z]: HorizontalPosition| parts.contains(&SectionPos::of(ChunkPos::from_block_coords(x, z)));
        let calls = Cell::new(0);
        let lookup = |position: HorizontalPosition| {
            calls.set(calls.get() + 1);
            direct(position)
        };
        let start = [-0.5, 0.5];
        let other = [128.5, 0.5];
        let memo = SplitMembershipMemo::for_prefix(&[start; 32], |p| *p, |&p| lookup(p)).unwrap();
        for position in [start, start, other, other, other] {
            assert_eq!(memo.contains(position, || lookup(position)), direct(position));
        }
        assert_eq!(calls.get(), 2, "one lookup per coordinate run");
        for position in [[0.5, 0.5], [256.5, 0.5], [-256.5, 0.5]] {
            assert_eq!(memo.contains(position, || lookup(position)), direct(position));
        }
        assert!(memo.0.get().is_none());
        for _ in 0..3 {
            assert_eq!(memo.contains(start, || lookup(start)), direct(start));
        }
        assert_eq!(
            calls.get(),
            8,
            "three misses disable reuse for the rest of the split"
        );
        assert!(SplitMembershipMemo::for_prefix(&[start; 8], |p| *p, |&p| direct(p)).is_none());
        let spread = std::array::from_fn::<_, 32, _>(|i| [i as f64, 0.5]);
        assert!(SplitMembershipMemo::for_prefix(&spread, |p| *p, |&p| direct(p)).is_none());
    }

    #[test]
    fn observed_player_split_counts_the_exact_plan_without_changing_order() {
        let cases: &[(&[i32], PlayerSplitPlan)] = &[
            (&[], PlayerSplitPlan::Empty),
            (&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], PlayerSplitPlan::All),
            (&[2, 3], PlayerSplitPlan::One { shifted: 6 }),
            (&[2, 3, 6, 7, 8], PlayerSplitPlan::Two { shifted: 7 }),
            (&[1, 3, 7], PlayerSplitPlan::Fallback { inputs: 10 }),
        ];
        let mut counts = PlayerSplitPlans::default();
        for &(selected, plan) in cases {
            let mut plain: Vec<_> = (0..10).collect();
            let mut observed = plain.clone();
            let take = |index: &i32| selected.contains(index);
            let mut actual = None;
            let moved = split_ordered_observed(&mut observed, take, |actual_plan| {
                actual = Some(actual_plan);
                actual_plan.record(&mut counts);
            });
            assert_eq!(actual, Some(plan));
            assert_eq!(moved, split_ordered(&mut plain, take));
            assert_eq!(observed, plain);
        }
        assert_eq!(
            (counts.empty, counts.all, counts.one, counts.two, counts.fallback),
            (1, 1, 1, 1, 1)
        );
        assert_eq!(counts.drain_tail_values, 13);
        assert_eq!(counts.fallback_inputs, 10);
    }

    #[test]
    fn ground_item_split_audience_intersection_preserves_each_connection_order() {
        let stack = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1);
        let mut ids: Vec<PlayerId> = (1..=64).map(|id| id * 3).collect();
        ids.reverse();
        for other_ids in [&ids[..], &ids[4..7], &ids[4..5], &ids[..0]] {
            let other_index = other_ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
            let mut audience = SplitAudience::new(&other_index);
            let mut actual = vec![Vec::new(); other_ids.len()];
            let mut expected = actual.clone();
            for entity_id in 1..=48 {
                let mut item =
                    GroundItem::new(entity_id, entity_id as u128, [0.5, 65.0, 0.5], stack, 0, -64, 319)
                        .unwrap();
                for id in match entity_id % 3 {
                    0 => vec![],
                    1 => vec![ids[0], ids[4], 999],
                    _ => ids.iter().copied().chain([999]).collect(),
                } {
                    assert!(item.add_viewer(id));
                }
                let mut remaining: FxHashSet<_> = item.viewers().collect();
                for (offset, id) in other_ids.iter().enumerate() {
                    if remaining.remove(id) {
                        expected[offset].push(entity_id);
                    }
                }
                audience.remove_cross_region_viewers(item.split_viewers(), |viewer| {
                    actual[viewer].push(entity_id);
                });
                assert_eq!(item.viewers().collect::<FxHashSet<_>>(), remaining);
            }
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn split_viewer_intersection_matches_old_audiences_and_per_connection_order() {
        let other_index: FxHashMap<PlayerId, usize> =
            (0..100).map(|i| ((i * 3 + 2) as PlayerId, 99 - i)).collect();
        // Sparse audiences, dense audiences, unknown IDs, and a one-player split.
        for other_index in [other_index.clone(), [(2, 0)].into_iter().collect()] {
            let mut split_audience = SplitAudience::new(&other_index);
            let mut expected = vec![Vec::new(); 100];
            let mut actual = vec![Vec::new(); 100];
            for target in 0..120 {
                let mut audience: FxHashSet<PlayerId> = if target % 2 == 0 {
                    [2, 5, 10_000].into_iter().collect()
                } else {
                    (0..400).map(|id| id as PlayerId).collect()
                };
                let original = audience.clone();
                let mut remaining = original.clone();
                for &viewer in &original {
                    if let Some(&index) = other_index.get(&viewer) {
                        remaining.remove(&viewer);
                        expected[index].push(target);
                    }
                }
                split_audience.remove_cross_region_viewers(&mut audience, |viewer| {
                    actual[viewer].push(target);
                });
                assert_eq!(audience, remaining, "target {target}");
            }
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn dense_split_audiences_reuse_the_compact_opposite_iteration_in_order() {
        let opposite: FxHashMap<_, _> = [(42, 3), (17, 1), (12, 0), (91, 2)].into_iter().collect();
        let expected = opposite.values().copied().collect::<Vec<_>>();
        let mut split = SplitAudience::new(&opposite);
        let mut empty = FxHashSet::default();
        split.remove_cross_region_viewers(&mut empty, |_| panic!("empty audience notified"));
        let mut sparse = [42].into_iter().collect();
        split.remove_cross_region_viewers(&mut sparse, |index| assert_eq!(index, 3));
        assert!(split.compact.is_none());
        let mut first_allocation = None;
        for run in 0..3 {
            let mut dense = (0..100).collect();
            let mut notified = Vec::new();
            split.remove_cross_region_viewers(&mut dense, |index| notified.push(index));
            assert_eq!(notified, expected);
            assert_eq!(dense.len(), 96);
            if run == 0 {
                assert!(split.compact.is_none());
                continue;
            }
            let compact = split.compact.as_ref().unwrap();
            let ptr = compact.players().as_ptr();
            assert_eq!(*first_allocation.get_or_insert(ptr), ptr);
        }

        let one = [(42, 0)].into_iter().collect();
        let mut split = SplitAudience::new(&one);
        let mut dense = (0..100).collect();
        split.remove_cross_region_viewers(&mut dense, |index| assert_eq!(index, 0));
        assert!(matches!(split.compact, Some(OppositePlayers::One((42, 0)))));
    }

    #[test]
    fn terrain_viewer_window_matches_bounded_cyclic_probe_order() {
        let input: Vec<_> = (0..=96).collect();
        assert_eq!(terrain_viewer_window::<u32>(&[], 0).next(), None);
        for len in 1..=input.len() {
            for start in 0..len {
                let players = &input[..len];
                let expected =
                    (0..len.min(TERRAIN_VIEWERS_PER_PROBE)).map(|offset| players[(start + offset) % len]);
                assert!(
                    terrain_viewer_window(players, start).copied().eq(expected),
                    "len={len} start={start}"
                );
            }
        }
        let mut visited = Vec::new();
        assert!(terrain_viewer_window(&input, input.len() - 2).any(|&p| {
            visited.push(p);
            p == 0
        }));
        assert_eq!(visited, [95, 96, 0]);
    }

    #[test]
    fn farmland_moisture_checks_cross_chunk_water_but_never_dries_unknown_terrain() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{regions::Regionizer, world::WorldInfo};
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut core = CoreFile::default();
        core.world.experimental_farmland_moisture = true;
        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let pos = BlockPos::new(15, 4, 8);
        let local = BlockPos::new(11, 4, 8);
        let across = BlockPos::new(19, 5, 12);
        for chunk in [pos.chunk(), across.chunk()] {
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(chunk));
        }
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();
        let parse = |text| BlockState::parse(text).unwrap();
        let saturated = parse("farmland[moisture=7]");
        let damp = parse("farmland[moisture=6]");
        let dry = parse("farmland[moisture=0]");
        let water = parse("water[level=1]");
        assert!(!region.chunks.is_loaded(across.chunk()));
        region.set_block(pos, saturated, &tick(1)).unwrap();
        assert_eq!(region.chunks.next_farmland_candidate(), Some(pos));
        assert_eq!(region.farmland_moisture_at(pos), None);
        assert!(!region.chunks.is_loaded(across.chunk()));
        region.set_block(pos, dry, &tick(1)).unwrap();
        region.set_block(local, water, &tick(1)).unwrap();
        assert_eq!(region.farmland_moisture_at(pos), Some(saturated));

        region.set_block(local, BlockState::AIR, &tick(2)).unwrap();
        region.set_block(across, BlockState::AIR, &tick(2)).unwrap();
        region.set_block(pos, saturated, &tick(2)).unwrap();
        assert_eq!(region.farmland_moisture_at(pos), Some(damp));

        region.set_block(pos, dry, &tick(3)).unwrap();
        region.set_block(across, water, &tick(3)).unwrap();
        assert_eq!(region.farmland_moisture_at(pos), Some(saturated));
        region.set_block(pos, BlockState::AIR, &tick(4)).unwrap();
        assert!(!region.chunks.has_farmland_candidates());
    }

    #[test]
    fn positioned_retirements_keep_partition_order_and_reuse_whole_buffers() {
        let sections = [0, -1, 1, -3, 0, 3, 1, -1];
        for mask in 0u8..32 {
            let in_part = |chunk: ChunkPos| {
                let x = SectionPos::of(chunk).x;
                let bit = [0, -1, 1, -3, 3].iter().position(|&s| s == x).unwrap();
                mask & (1 << bit) != 0
            };
            let mut queue: Vec<_> = sections
                .into_iter()
                .enumerate()
                .map(|(i, x)| (BlockPos::new(x * 128 + (i % 5) as i32, 64, 0), i))
                .collect();
            let allocation = queue.as_ptr();
            let (moved, kept): (Vec<_>, Vec<_>) =
                queue.iter().copied().partition(|(pos, _)| in_part(pos.chunk()));
            let actual = split_positioned(&mut queue, in_part);
            assert_eq!(actual, moved, "moved mask={mask:05b}");
            assert_eq!(queue, kept, "kept mask={mask:05b}");
            if moved.is_empty() {
                assert_eq!(queue.as_ptr(), allocation);
            } else if kept.is_empty() {
                assert_eq!(actual.as_ptr(), allocation);
            }
        }
    }

    #[test]
    fn ground_item_split_matches_stable_partition_for_all_side_masks() {
        let stack = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1);
        for mask in 0u16..256 {
            let part: FxHashSet<_> = (0..8)
                .filter(|&i| mask & (1 << i) != 0)
                .map(|i| SectionPos::of(ChunkPos::new(i * 8, 0)))
                .collect();
            let mut region = Region {
                ground_items: (0..8)
                    .map(|i| {
                        GroundItem::new(
                            i + 1,
                            (i + 1) as u128,
                            [f64::from(i * 128) + 0.5, 65.0, 0.5],
                            stack,
                            0,
                            -64,
                            319,
                        )
                        .unwrap()
                    })
                    .collect(),
                ..Region::default()
            };
            let allocation = region.ground_items.as_ptr();
            let (moved, kept): (Vec<_>, Vec<_>) = region
                .ground_items
                .iter()
                .map(|item| item.entity_id)
                .partition(|&id| mask & (1 << (id - 1)) != 0);
            let result = region.split_off(&part, None);
            let ids = |items: &[GroundItem]| items.iter().map(|item| item.entity_id).collect::<Vec<_>>();
            assert_eq!(ids(&region.ground_items), kept, "kept mask={mask:08b}");
            assert_eq!(ids(&result.ground_items), moved, "moved mask={mask:08b}");
            if mask == 0 {
                assert_eq!(region.ground_items.as_ptr(), allocation);
            } else if mask == 255 {
                assert_eq!(result.ground_items.as_ptr(), allocation);
            }
        }
    }

    #[test]
    fn ground_items_move_with_their_sections_through_split_and_merge() {
        let stack = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1);
        let mut region = Region {
            ground_items: vec![
                GroundItem::new(1, 1, [0.5, 4.125, 0.5], stack, 0, -64, 319).unwrap(),
                GroundItem::new(2, 2, [256.5, 4.125, 0.5], stack, 0, -64, 319).unwrap(),
            ],
            ..Region::default()
        };
        let mut timing = SplitPayloadTiming::default();
        let moved = region.split_off(
            &[SectionPos::of(ChunkPos::new(16, 0))].into_iter().collect(),
            Some(&mut timing),
        );
        assert_eq!(
            (
                timing.moved_chunks,
                timing.moved_players,
                timing.kept_players,
                timing.viewer_removals
            ),
            (0, 0, 0, 0),
        );
        assert_eq!(region.ground_items.len(), 1);
        assert_eq!(region.ground_items[0].entity_id, 1);
        assert_eq!(moved.ground_items.len(), 1);
        assert_eq!(moved.ground_items[0].entity_id, 2);
        region.absorb(moved);
        assert_eq!(
            region
                .ground_items
                .iter()
                .map(|item| item.entity_id)
                .collect::<Vec<_>>(),
            [1, 2]
        );
    }

    #[test]
    fn regional_passive_checked_step_and_retirement_use_real_terrain() {
        use super::super::{
            passive_fixture::{Species, Step},
            regions::Regionizer,
            world::WorldInfo,
        };
        use morecore_world::FlatSettings;

        let from = BlockPos::new(-1, 4, 0);
        let to = BlockPos::new(0, 4, 0);
        let source = SectionPos::of(from.chunk());
        let target = SectionPos::of(to.chunk());
        let mut world = Regionizer::<Region>::new(false);
        let initial = world.create();
        let region = world.get_mut(initial).unwrap();
        region.sections.add_ref(source);
        region.sections.add_ref(target);
        world.resolve(1);
        let owner = world.owner_of(source).unwrap();
        assert_eq!(world.owner_of(target), Some(owner));
        let region = world.get_mut(owner).unwrap();
        let flat = WorldInfo::flat_overworld(FlatSettings::default());
        assert!(region.chunks.load(from.chunk(), 2, &flat));
        assert!(
            region
                .admit_passive_actor(PassiveMob::new(42, 7, from, 100, Species::Chicken, 1))
                .is_ok()
        );
        assert!(!region.apply_checked_regional_passive_step(42, 7, (from, to), Step::East, 200));
        assert!(region.chunks.load(to.chunk(), 2, &flat));
        assert!(!region.apply_checked_regional_passive_step(42, 8, (from, to), Step::East, 200));
        let stone = BlockState::parse("stone").unwrap();
        assert_eq!(region.chunks.set_block(to, stone), Some(BlockState::AIR));
        assert!(!region.apply_checked_regional_passive_step(42, 7, (from, to), Step::East, 200));
        assert_eq!(region.passive_actors[0].feet(), from);
        assert_eq!(region.chunks.set_block(to, BlockState::AIR), Some(stone));
        assert!(region.apply_checked_regional_passive_step(42, 7, (from, to), Step::East, 200));
        assert_eq!(region.passive_actors[0].feet(), to);
        let mut retired = Vec::new();
        region.sweep_regional_passive_actors(201, |creator| creator != 7, &mut retired);
        assert_eq!(retired.len(), 1);
        assert_eq!((retired[0].wire_id, retired[0].creator), (42, 7));
        assert!(!region.apply_checked_regional_passive_step(42, 7, (to, from), Step::West, 202));
    }

    #[test]
    fn regional_removal_matches_exact_creator_and_wire_once() {
        use crate::game::{passive_fixture::Species, regions::Regionizer};

        let feet = BlockPos::new(0, 4, 0);
        let section = SectionPos::of(feet.chunk());
        let mut world = Regionizer::<Region>::new(false);
        let initial = world.create();
        world.get_mut(initial).unwrap().sections.add_ref(section);
        world.resolve(1);
        let owner = world.owner_of(section).unwrap();
        let region = world.get_mut(owner).unwrap();
        assert!(
            region
                .admit_passive_actor(PassiveMob::new(42, 7, feet, 100, Species::Chicken, 1))
                .is_ok()
        );
        assert!(region.retire_owned_regional_fixture(8, 42).is_none());
        assert!(region.retire_owned_regional_fixture(7, 41).is_none());
        region.passive_actors[0].remember_test_viewer(51);
        let mut receipt = region.retire_owned_regional_fixture(7, 42).unwrap();
        assert_eq!((receipt.wire_id, receipt.creator), (42, 7));
        assert!(region.retire_owned_regional_fixture(7, 42).is_none());
        assert_eq!(receipt.take_for(52), None);
        assert_eq!(receipt.take_for(51), Some(42));
        assert_eq!(receipt.take_for(51), None);
        assert!(!region.has_regional_fixture());
        region.sections.remove_ref(section);
        world.resolve(201);
        assert!(world.owner_of(section).is_none());
    }

    #[test]
    fn regional_passive_sweep_retires_exact_ids_and_releases_only_their_pins() {
        use super::super::{passive_fixture::Species, regions::Regionizer};

        let feet = BlockPos::new(0, 4, 0);
        let section = SectionPos::of(feet.chunk());
        let mut world = Regionizer::<Region>::new(false);
        let owner = world.create();
        world.get_mut(owner).unwrap().sections.add_ref(section);
        world.resolve(1);
        let region = world.get_mut(owner).unwrap();
        for (id, creator, spawned) in [(41, 7, 100), (42, 8, 200), (43, 7, 300)] {
            assert!(
                region
                    .admit_passive_actor(PassiveMob::new(id, creator, feet, spawned, Species::Chicken, 1,))
                    .is_ok()
            );
        }
        region.sections.remove_ref(section);

        region.passive_actors[0].remember_test_viewer(51);
        region.passive_actors[0].remember_test_viewer(52);
        region.passive_actors[1].remember_test_viewer(52);
        let mut retired = Vec::new();
        region.sweep_regional_passive_actors(2499, |_| true, &mut retired);
        assert!(retired.is_empty());
        region.sweep_regional_passive_actors(2500, |creator| creator != 8, &mut retired);
        assert_eq!(
            retired.iter().map(|actor| actor.wire_id).collect::<Vec<_>>(),
            [41, 42]
        );
        assert_eq!(retired[0].creator, 7);
        assert_eq!(retired[0].take_for(53), None);
        assert_eq!(retired[0].take_for(51), Some(41));
        assert_eq!(retired[0].take_for(51), None);
        assert_eq!(retired[0].take_for(52), Some(41));
        assert_eq!(retired[1].take_for(51), None);
        assert_eq!(retired[1].take_for(52), Some(42));
        assert_eq!(retired[1].take_for(52), None);
        assert_eq!(region.passive_actors.len(), 1);
        assert_eq!(region.passive_actors[0].id, 43);
        world.resolve(2501);
        assert_eq!(world.owner_of(section), Some(owner));

        let region = world.get_mut(owner).unwrap();
        region.sweep_regional_passive_actors(2700, |_| true, &mut retired);
        region.sweep_regional_passive_actors(2701, |_| false, &mut retired);
        assert_eq!(
            retired.iter().map(|actor| actor.wire_id).collect::<Vec<_>>(),
            [41, 42, 43]
        );
        world.resolve(2901);
        assert_eq!(world.owner_of(section), None);
        assert!(world.get(owner).is_none());
    }

    #[test]
    fn regional_passive_step_rejects_unowned_landing_then_transfers_pin() {
        use super::super::{
            passive_fixture::{Species, Step},
            regions::Regionizer,
        };

        let west = BlockPos::new(-1, 4, 0);
        let east = BlockPos::new(0, 4, 0);
        let source = SectionPos::of(west.chunk());
        let target = SectionPos::of(east.chunk());
        let mut world = Regionizer::<Region>::new(false);
        let id = world.create();
        world.get_mut(id).unwrap().sections.add_ref(source);
        world.resolve(1);
        let region = world.get_mut(id).unwrap();
        assert!(
            region
                .admit_passive_actor(PassiveMob::new(42, 7, west, 100, Species::Chicken, 1))
                .is_ok()
        );
        region.sections.remove_ref(source);
        assert!(
            !region.apply_regional_passive_step(42, 7, (west, east), Step::East, 200, |_, _| panic!(
                "unowned endpoint must not read terrain"
            ))
        );
        assert_eq!(region.passive_actors[0].feet(), west);

        let other = world.create();
        world.get_mut(other).unwrap().sections.add_ref(target);
        world.resolve(200);
        let owner = world.owner_of(source).unwrap();
        assert_eq!(world.owner_of(target), Some(owner));
        let region = world.get_mut(owner).unwrap();
        assert!(
            !region.apply_regional_passive_step(42, 7, (east, west), Step::East, 201, |_, _| panic!(
                "stale endpoints must not read terrain"
            ))
        );
        assert!(
            !region.apply_regional_passive_step(42, 8, (west, east), Step::East, 201, |_, _| panic!(
                "wrong creator must not read terrain"
            ))
        );
        let mut probes = Vec::new();
        assert!(
            region.apply_regional_passive_step(42, 7, (west, east), Step::East, 201, |_, pos| {
                probes.push(pos);
                true
            })
        );
        assert_eq!(probes, [west, east]);
        region.sections.remove_ref(target);
        world.resolve(401);
        assert_eq!(world.owner_of(source), None);
        let owner = world.owner_of(target).unwrap();
        let region = world.get_mut(owner).unwrap();
        let actor = region.withdraw_passive_actor(42).unwrap();
        assert_eq!((actor.id, actor.creator(), actor.feet()), (42, 7, east));
        assert!(actor.expired(2500));
        world.resolve(501);
        assert_eq!(world.owner_of(target), None);
    }

    #[test]
    fn regional_step_probe_refuses_loaded_terrain_without_section_ownership() {
        use super::super::{regions::Regionizer, world::WorldInfo};
        use morecore_world::FlatSettings;

        let mut world = Regionizer::<Region>::new(false);
        let id = world.create();
        let pos = BlockPos::new(-1, 4, 0);
        let section = SectionPos::of(pos.chunk());
        let flat = WorldInfo::flat_overworld(FlatSettings::default());
        let region = world.get_mut(id).unwrap();
        assert!(region.chunks.load(pos.chunk(), 2, &flat));
        assert_eq!(region.chunks.loaded_terrain_block(pos), Some(BlockState::AIR));
        assert!(!region.regional_step_cell_clear(pos));

        region.sections.add_ref(section);
        assert!(!region.regional_step_cell_clear(pos));
        world.resolve(1);
        assert!(world.get(id).unwrap().regional_step_cell_clear(pos));
    }

    #[test]
    fn regional_passive_checked_step_survives_section_prune_and_target_obstruction() {
        use super::super::{
            passive_fixture::{Species, Step},
            regions::Regionizer,
            world::WorldInfo,
        };
        use morecore_world::FlatSettings;

        let west = BlockPos::new(-1, 4, 0);
        let east = BlockPos::new(0, 4, 0);
        let source = SectionPos::of(west.chunk());
        let target = SectionPos::of(east.chunk());
        let mut world = Regionizer::<Region>::new(false);
        let id = world.create();
        world.get_mut(id).unwrap().sections.add_ref(source);
        world.resolve(1);
        let region = world.get_mut(id).unwrap();
        let flat = WorldInfo::flat_overworld(FlatSettings::default());
        assert!(region.chunks.load(west.chunk(), 2, &flat));
        assert!(
            region
                .admit_passive_actor(PassiveMob::new(42, 7, west, 100, Species::Chicken, 1))
                .is_ok()
        );
        region.sections.remove_ref(source);
        assert!(!region.apply_checked_regional_passive_step(42, 7, (west, east), Step::East, 200));
        assert_eq!(region.passive_actors[0].feet(), west);

        let other = world.create();
        world.get_mut(other).unwrap().sections.add_ref(target);
        world.resolve(200);
        let owner = world.owner_of(source).unwrap();
        assert_eq!(world.owner_of(target), Some(owner));
        let region = world.get_mut(owner).unwrap();
        assert!(region.chunks.load(east.chunk(), 2, &flat));
        assert!(!region.apply_checked_regional_passive_step(42, 7, (east, west), Step::East, 201));
        assert!(region.apply_checked_regional_passive_step(42, 7, (west, east), Step::East, 201));
        region.sections.remove_ref(target);
        world.resolve(401);
        assert_eq!(world.owner_of(source), None);
        let owner = world.owner_of(target).unwrap();
        let region = world.get_mut(owner).unwrap();
        let next = BlockPos::new(1, 4, 0);
        let head = BlockPos::new(1, 5, 0);
        let stone = BlockState::parse("stone").unwrap();
        assert_eq!(region.chunks.set_block(head, stone), Some(BlockState::AIR));
        assert!(!region.apply_checked_regional_passive_step(42, 7, (east, next), Step::East, 402));
        assert_eq!(region.passive_actors[0].feet(), east);
        assert_eq!(region.chunks.set_block(head, BlockState::AIR), Some(stone));
        // A refused move must not consume the exact in-tick step opportunity.
        assert!(region.apply_checked_regional_passive_step(42, 7, (east, next), Step::East, 402));
        let actor = region.withdraw_passive_actor(42).unwrap();
        assert_eq!((actor.id, actor.creator(), actor.feet()), (42, 7, next));
        assert!(actor.expired(2500));
        world.resolve(501);
        assert_eq!(world.owner_of(target), None);
    }

    #[test]
    fn denied_regional_anchor_is_consumed_before_obstacle_clears() {
        use super::super::{
            passive_fixture::{Species, Step},
            regions::Regionizer,
            world::WorldInfo,
        };
        use morecore_world::FlatSettings;

        let from = BlockPos::new(0, 4, 0);
        let to = BlockPos::new(1, 4, 0);
        let head = BlockPos::new(1, 5, 0);
        let section = SectionPos::of(from.chunk());
        let mut world = Regionizer::<Region>::new(false);
        let id = world.create();
        world.get_mut(id).unwrap().sections.add_ref(section);
        world.resolve(1);
        let region = world.get_mut(id).unwrap();
        let flat = WorldInfo::flat_overworld(FlatSettings::default());
        assert!(region.chunks.load(from.chunk(), 2, &flat));
        assert!(
            region
                .admit_passive_actor(PassiveMob::new(42, 7, from, 100, Species::Chicken, 1))
                .is_ok()
        );

        let stone = BlockState::parse("stone").unwrap();
        assert_eq!(region.chunks.set_block(head, stone), Some(BlockState::AIR));
        assert!(region.try_arm_regional_step(42, 7, from, Step::East, 200));
        assert!(region.take_regional_cardinal_step(199).is_none());
        assert!(!region.try_arm_regional_step(42, 7, from, Step::West, 200));
        let (wire, creator, step, start, end) = region.take_regional_cardinal_step(200).unwrap();
        assert_eq!((wire, creator, step, start, end), (42, 7, Step::East, from, to));
        assert!(!region.apply_checked_regional_passive_step(wire, creator, (start, end), step, 200));
        assert_eq!(region.test_regional_actor_feet(42), Some(from));

        assert_eq!(region.chunks.set_block(head, BlockState::AIR), Some(stone));
        assert!(region.take_regional_cardinal_step(201).is_none());
        assert_eq!(region.test_regional_actor_feet(42), Some(from));

        // A missed due tick is discarded, even if the terrain is now clear.
        assert!(region.try_arm_regional_step(42, 7, from, Step::East, 201));
        assert!(region.take_regional_cardinal_step(202).is_none());
        assert!(region.take_regional_cardinal_step(203).is_none());
        assert_eq!(region.test_regional_actor_feet(42), Some(from));

        // A fresh intent can still move through the now-clear terrain.
        assert!(region.try_arm_regional_step(42, 7, from, Step::East, 203));
        let (wire, creator, step, start, end) = region.take_regional_cardinal_step(203).unwrap();
        assert!(region.apply_checked_regional_passive_step(wire, creator, (start, end), step, 203));
        assert_eq!(region.test_regional_actor_feet(42), Some(to));
    }

    #[test]
    fn regional_passive_pin_survives_prune_until_exact_withdrawal() {
        use super::super::{passive_fixture::Species, regions::Regionizer};

        let feet = BlockPos::new(0, 4, 0);
        let section = SectionPos::of(feet.chunk());
        let make_actor = || PassiveMob::new(42, 7, feet, 100, Species::Chicken, 1);
        let mut world = Regionizer::<Region>::new(false);
        let id = world.create();
        let region = world.get_mut(id).unwrap();
        assert!(region.admit_passive_actor(make_actor()).is_err());
        region.sections.add_ref(section);
        world.resolve(1);
        let region = world.get_mut(id).unwrap();
        assert!(region.admit_passive_actor(make_actor()).is_ok());
        assert!(region.admit_passive_actor(make_actor()).is_err());
        region.sections.remove_ref(section);
        world.resolve(201);
        assert_eq!(world.owner_of(section), Some(id));
        let region = world.get_mut(id).unwrap();
        assert!(region.withdraw_passive_actor(43).is_none());
        assert_eq!(region.withdraw_passive_actor(42).map(|actor| actor.id), Some(42));
        assert!(region.withdraw_passive_actor(42).is_none());
        world.resolve(401);
        assert_eq!(world.owner_of(section), None);
        assert!(world.get(id).is_none());
    }

    #[test]
    fn passive_payload_moves_by_current_feet_without_resetting_identity_or_lifetime() {
        use super::super::passive_fixture::{Species, Step};

        let west = BlockPos::new(-1, 4, 0);
        let east = BlockPos::new(0, 4, 0);
        let mut crossing = PassiveMob::new(42, 7, west, 100, Species::Chicken, 1);
        crossing.commit_step(east, Step::East, 200);
        let mut region = Region {
            passive_actors: vec![PassiveMob::new(41, 8, west, 101, Species::Chicken, 1), crossing],
            ..Region::default()
        };
        let moved = region.split_off(&[SectionPos::of(east.chunk())].into_iter().collect(), None);
        assert_eq!(region.passive_actors.len(), 1);
        assert_eq!(region.passive_actors[0].id, 41);
        assert_eq!(moved.passive_actors.len(), 1);
        let actor = &moved.passive_actors[0];
        assert_eq!((actor.id, actor.creator(), actor.feet()), (42, 7, east));
        assert!(!actor.expired(2499));
        assert!(actor.expired(2500));
        region.absorb(moved);
        assert_eq!(
            region
                .passive_actors
                .iter()
                .map(|actor| actor.id)
                .collect::<Vec<_>>(),
            [41, 42]
        );
    }

    #[test]
    fn bounded_stationary_plate_contacts_match_original_order_and_checks() {
        for count in [0, 1, 16, 54, 80] {
            let positions = (0..count)
                .rev()
                .flat_map(|i| {
                    let pos = BlockPos::new(i % 5 - 2, i / 5 - 3, 10 - i);
                    [pos, pos]
                })
                .collect::<Vec<_>>();
            let mut original_checks = Vec::new();
            let mut original = Vec::new();
            for &pos in &positions {
                if !original.contains(&pos) {
                    original_checks.push(pos);
                    if pos.z % 3 != 0 {
                        original.push(pos);
                        if original.len() == 32 {
                            break;
                        }
                    }
                }
            }
            original.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));

            let mut checks = Vec::new();
            let mut slots = [BlockPos::new(0, 0, 0); STATIONARY_PLATE_CONTACT_LIMIT];
            let contacts = bounded_stationary_plate_contacts(&mut slots, positions.into_iter(), |pos| {
                checks.push(pos);
                pos.z % 3 != 0
            });
            assert_eq!(checks, original_checks);
            assert_eq!(contacts, original);
        }
    }
}
