//! The game coordinator owns global state and runs independent regions on a dedicated pool.
//! Network tasks communicate via [`GameEvent`] and connections' outbound queues (TZ §6.7).

mod actor_bindings;
mod autosave;
pub mod block;
mod bossbar;
pub mod broadcast;
mod button_queue;
pub mod chest_disk_prepare;
pub mod chest_disk_replay;
pub mod chest_fence;
pub mod chest_fenced_job;
pub mod chest_journal_file;
pub mod chest_journal_record;
mod chest_live;
pub mod chest_prepare;
pub mod chest_recovery;
#[cfg(test)]
mod chest_recovery_integration;
pub mod chest_replay;
mod chest_storage;
mod chest_view;
mod combat_gear;
#[doc(hidden)]
pub mod command_timing;
pub mod commands;
mod comparator_power;
mod comparator_runtime;
mod daylight_watches;
mod end_gateway;
mod experience;
mod fall;
mod falling_block;
mod food;
mod furnace;
mod ground_item;
mod interact;
pub mod inventory;
mod join;
pub mod level_data;
mod level_io;
mod light_engine;
mod melee;
pub mod mining;
#[allow(
    dead_code,
    reason = "inactive native generation admission contract; no runtime caller"
)]
mod native_chunk_admission;
pub(crate) mod ops;
#[allow(dead_code)] // Private checkpoint recovery model, not yet wired to storage.
mod pair_checkpoint_recovery;
#[cfg(test)]
mod pair_drain_fixture;
#[cfg(test)]
mod pair_drain_state;
mod passive_fixture;
mod persistent_chunks;
pub mod persistent_level;
pub mod persistent_player;
mod pickup_range;
pub mod player;
mod player_io;
mod player_tags;
pub mod playerdata;
mod portal;
mod portal_exit;
mod pregen;
mod region;
mod region_tick_fault;
mod regions;
mod respawn;
mod scoreboard;
mod snowball_flight;
mod stand_fixture;
pub mod storage_io;
mod team;
mod tracker;
pub mod view;
mod vitals;
mod weather;
mod wire_signal;
mod workbench;
pub mod world;
pub mod world_border_data;
pub mod world_disk;

use std::collections::VecDeque;
use std::net::IpAddr;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use morecore_protocol::frame::FrameEncoder;
use morecore_protocol::packets::ClientInformation;
use morecore_protocol::packets::play::{
    PlayDisconnect, PlayPacket, PlayerInfoEntry, PlayerInfoRemove, PlayerInfoUpdate, RemoveEntities,
    SystemChat, UpdateTime, player_info,
};
use morecore_protocol::packets::{Clientbound, encode};
use morecore_text::{NamedColor, Text};
use morecore_types::{BlockPos, ChunkPos, Dimension, ProtocolVersion};
use rayon::prelude::*;
use rustc_hash::FxHashMap;
use tokio::sync::watch;

use self::broadcast::Frames;
use self::level_io::{ForcedChunksRequest, ForcedChunksTicket, LevelIo};
use self::light_engine::LightEngine;
use self::persistent_chunks::PersistentChunks;
use self::persistent_level::{PersistentLevel, WorldMetadata, multiworld_root, open_pregen_group};
use self::persistent_player::PersistentPlayer;
use self::player::Player;
use self::player_io::PlayerIo;
use self::playerdata::PlayerData;
use self::region::{GlobalTask, Region, claim_of};
use self::regions::{RegionId, Regionizer, SectionPos, SectionRect};
use self::view::ChunkView;
use self::world::WorldInfo;
use crate::config::ServerConfig;
use crate::net::NetShared;
use crate::net::outbound::PlayerConn;
use crate::net::status::StatusInfo;
use crate::profile::GameProfile;

/// Connection-scoped player id (assigned by the network layer, never reused).
pub type PlayerId = u64;

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OwnedFixtureLabel {
    Info,
    Report,
}

#[cfg(test)]
impl OwnedFixtureLabel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Info => "vault-info",
            Self::Report => "vault-report",
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct OwnedFixtureIngress {
    label: OwnedFixtureLabel,
    id: PlayerId,
    uuid: u128,
    operator: bool,
}

/// A player who finished login (and configuration) and enters the game.
pub struct JoinRequest {
    pub id: PlayerId,
    pub profile: GameProfile,
    pub version: ProtocolVersion,
    pub address: IpAddr,
    pub conn: PlayerConn,
    pub info: ClientInformation,
    pub brand: Option<String>,
}

/// Messages to the game thread.
pub enum GameEvent {
    Join(Box<JoinRequest>),
    Packet(PlayerId, command_timing::QueuedPacket),
    /// Private one-shot intake for the owned loopback matrix; never decoded from the network.
    #[cfg(test)]
    OwnedTeleport {
        requester: PlayerId,
        subject: PlayerId,
        destination: [f64; 3],
    },
    /// The connection ended (reason for the log).
    Left(PlayerId, String),
    /// A console command line.
    Console(String),
    PinnedVaultInfo(commands::Source, Option<String>),
    OwnedJavaPong(Arc<std::sync::atomic::AtomicBool>, u64, bool),
    Access(Box<crate::net::access::AccessResult>),
    Shutdown,
}

const TICK: Duration = Duration::from_millis(50);
// Local, opt-in phase diagnostics. No account data, packet content, or command text is sampled.
const SLOW_TICK_REPORT_LIMIT: u8 = 16;

#[derive(Clone, Copy)]
enum TickPhase {
    Resume,
    Dequeue,
    PlayerIoAndClock,
    OwnershipBefore,
    PrepareTerrain,
    Regions,
    CollectTasks,
    GlobalTasks,
    OwnershipAfter,
    PortalAndLighting,
    Checkpoint,
    Flush,
}

#[derive(Default)]
struct OwnershipTiming {
    calls: u32,
    total: Duration,
    resolver: regions::ResolverTiming,
    index: Duration,
}

struct TickTiming {
    phase: TickPhase,
    since: Instant,
    micros: [u64; TickPhase::Flush as usize + 1],
    regions: usize,
    region_max: Duration,
    region_sum: Duration,
    global_tasks: usize,
}

impl TickTiming {
    fn new(start: Instant) -> Self {
        Self {
            phase: TickPhase::Resume,
            since: start,
            micros: [0; TickPhase::Flush as usize + 1],
            regions: 0,
            region_max: Duration::ZERO,
            region_sum: Duration::ZERO,
            global_tasks: 0,
        }
    }

    fn elapsed_us(duration: Duration) -> u64 {
        duration.as_micros().try_into().unwrap_or(u64::MAX)
    }

    fn phase_end(&mut self, now: Instant) {
        self.micros[self.phase as usize] = Self::elapsed_us(now.duration_since(self.since));
        self.since = now;
    }

    fn advance(trace: &mut Option<&mut Self>, phase: TickPhase) {
        if let Some(trace) = trace {
            trace.phase_end(Instant::now());
            trace.phase = phase;
        }
    }

    fn report(
        mut self,
        tick: u64,
        total: Duration,
        end: Instant,
        ownership: OwnershipTiming,
        splits_only: bool,
    ) {
        self.phase_end(end);
        let phase = |p: TickPhase| self.micros[p as usize];
        tracing::info!(
            target: "morecore::slow_tick",
            tick,
            total_us = Self::elapsed_us(total),
            resume_us = phase(TickPhase::Resume),
            dequeue_us = phase(TickPhase::Dequeue),
            player_io_clock_us = phase(TickPhase::PlayerIoAndClock),
            ownership_before_us = phase(TickPhase::OwnershipBefore),
            prepare_terrain_us = phase(TickPhase::PrepareTerrain),
            regions_us = phase(TickPhase::Regions),
            collect_tasks_us = phase(TickPhase::CollectTasks),
            global_tasks_us = phase(TickPhase::GlobalTasks),
            ownership_after_us = phase(TickPhase::OwnershipAfter),
            portal_lighting_us = phase(TickPhase::PortalAndLighting),
            checkpoint_us = phase(TickPhase::Checkpoint),
            flush_us = phase(TickPhase::Flush),
            regions = self.regions,
            region_max_us = Self::elapsed_us(self.region_max),
            region_sum_us = Self::elapsed_us(self.region_sum),
            ownership_calls = ownership.calls,
            ownership_total_us = Self::elapsed_us(ownership.total),
            ownership_wanted = ownership.resolver.wanted_entries,
            ownership_merges = ownership.resolver.merges,
            ownership_checks = ownership.resolver.checks,
            ownership_splits = ownership.resolver.splits,
            ownership_assignment_us = Self::elapsed_us(ownership.resolver.assignment),
            ownership_merge_us = Self::elapsed_us(ownership.resolver.merge),
            ownership_absorb_us = Self::elapsed_us(ownership.resolver.absorb_contents),
            ownership_connectivity_us = Self::elapsed_us(ownership.resolver.connectivity),
            ownership_split_us = Self::elapsed_us(ownership.resolver.split),
            ownership_split_contents_us = Self::elapsed_us(ownership.resolver.split_contents),
            ownership_split_chunks_us = Self::elapsed_us(ownership.resolver.payload.chunks),
            ownership_split_players_us = Self::elapsed_us(ownership.resolver.payload.players),
            ownership_split_aux_us = Self::elapsed_us(ownership.resolver.payload.auxiliary),
            ownership_split_indexes_us = Self::elapsed_us(ownership.resolver.payload.indexes),
            ownership_split_viewers_us = Self::elapsed_us(ownership.resolver.payload.viewers),
            ownership_split_item_viewers_us = Self::elapsed_us(ownership.resolver.payload.item_viewers),
            ownership_split_moved_chunks = ownership.resolver.payload.moved_chunks,
            ownership_split_moved_players = ownership.resolver.payload.moved_players,
            ownership_split_kept_players = ownership.resolver.payload.kept_players,
            ownership_split_viewer_removals = ownership.resolver.payload.viewer_removals,
            ownership_split_plan_empty = ownership.resolver.payload.player_plans.empty,
            ownership_split_plan_all = ownership.resolver.payload.player_plans.all,
            ownership_split_plan_one = ownership.resolver.payload.player_plans.one,
            ownership_split_plan_two = ownership.resolver.payload.player_plans.two,
            ownership_split_plan_fallback = ownership.resolver.payload.player_plans.fallback,
            ownership_split_drain_tail_values = ownership.resolver.payload.player_plans.drain_tail_values,
            ownership_split_fallback_inputs = ownership.resolver.payload.player_plans.fallback_inputs,
            ownership_index_us = Self::elapsed_us(ownership.index),
            global_tasks = self.global_tasks,
            "{}", if splits_only { "Ownership split tick timing" } else { "Slow tick timing" }
        );
    }
}

fn reserve_slow_tick_report(remaining: &mut u8, elapsed: Duration) -> bool {
    if *remaining == 0 || elapsed < TICK {
        return false;
    }
    *remaining -= 1;
    true
}

fn reserve_split_tick_report(remaining: &mut u8, ownership: Option<&OwnershipTiming>) -> bool {
    if *remaining == 0 || !ownership.is_some_and(|timing| timing.resolver.splits != 0) {
        return false;
    }
    *remaining -= 1;
    true
}

const TICK_STATS_CAPACITY: usize = 1200;

/// Tick time statistics for `/tps`.
pub struct TickStats {
    /// Durations of the most recent 1200 completed ticks in microseconds.
    mspt: Vec<u32>,
    next: usize,
    started: Instant,
    ticks: u64,
    budget_ticks: u64,
}

impl TickStats {
    fn new() -> Self {
        Self {
            mspt: Vec::with_capacity(TICK_STATS_CAPACITY),
            next: 0,
            started: Instant::now(),
            ticks: 0,
            budget_ticks: 0,
        }
    }

    fn record(&mut self, d: Duration) {
        let us = d.as_micros().min(u128::from(u32::MAX)) as u32;
        if self.mspt.len() < TICK_STATS_CAPACITY {
            self.mspt.push(us);
        } else {
            self.mspt[self.next] = us;
        }
        self.next = (self.next + 1) % TICK_STATS_CAPACITY;
        self.ticks += 1;
        self.budget_ticks += u64::from(d >= TICK);
    }

    /// Completed ticks at or above the tick budget, and total completed ticks since start.
    fn lifetime_budget(&self) -> (u64, u64) {
        (self.budget_ticks, self.ticks)
    }

    /// (average, maximum) milliseconds per tick in the current rolling window.
    pub fn mspt(&self) -> (f64, f64) {
        if self.mspt.is_empty() {
            return (0.0, 0.0);
        }
        let sum: u64 = self.mspt.iter().map(|&u| u64::from(u)).sum();
        let max = self.mspt.iter().copied().max().unwrap_or(0);
        (
            sum as f64 / self.mspt.len() as f64 / 1000.0,
            f64::from(max) / 1000.0,
        )
    }

    /// Nearest-rank percentiles. Sort a copy only when diagnostics are requested, not on the tick.
    pub fn mspt_percentiles(&self) -> [f64; 3] {
        let mut samples = self.mspt.clone();
        if samples.is_empty() {
            return [0.0; 3];
        }
        samples.sort_unstable();
        [50, 95, 99].map(|p| {
            let i = (p * samples.len()).div_ceil(100) - 1;
            f64::from(samples[i]) / 1000.0
        })
    }

    /// Completed ticks since start and samples retained in the current rolling window.
    fn window_coverage(&self) -> (u64, usize) {
        (self.ticks, self.mspt.len())
    }

    /// Samples currently retained and ticks at or beyond the 50-ms budget;
    /// reading diagnostics adds no work to recording a tick.
    fn window_budget(&self) -> (usize, usize) {
        let over = self
            .mspt
            .iter()
            .filter(|&&micros| u128::from(micros) >= TICK.as_micros())
            .count();
        (self.mspt.len(), over)
    }

    /// Ticks per second since start, at most 20.
    pub fn tps(&self) -> f64 {
        let secs = self.started.elapsed().as_secs_f64();
        if secs < 1.0 {
            20.0
        } else {
            (self.ticks as f64 / secs).min(20.0)
        }
    }
}

/// A coordinator-only positive contiguous entity-ID reservation for one packet.
#[derive(Clone, Copy)]
struct GroundDropIds {
    first: i32,
    count: usize,
}

impl GroundDropIds {
    fn reserve(first: i32, count: usize, world_items: usize) -> Option<Self> {
        if first <= 0
            || !(1..=block::sugar_cane_harvest::MAX_COLUMN_HARVEST).contains(&count)
            || world_items.checked_add(count)? > 128
        {
            return None;
        }
        first.checked_add((count - 1) as i32)?;
        Some(Self { first, count })
    }

    fn at(self, index: usize) -> Option<i32> {
        (index < self.count).then(|| self.first + index as i32)
    }
}

#[cfg(test)]
mod ground_id_tests {
    use super::GroundDropIds;

    #[test]
    fn wheat_ground_reservation_checks_two_ids_and_never_partially_admits() {
        let reservation = GroundDropIds::reserve(i32::MAX - 1, 2, 126).unwrap();
        assert_eq!(reservation.at(0), Some(i32::MAX - 1));
        assert_eq!(reservation.at(1), Some(i32::MAX));
        assert!(reservation.at(2).is_none());
        assert!(GroundDropIds::reserve(i32::MAX, 2, 0).is_none());
        assert!(GroundDropIds::reserve(1, 2, 127).is_none());
        assert!(GroundDropIds::reserve(1, 1, 127).is_some());
        assert!(GroundDropIds::reserve(1, 1, 128).is_none());
        assert!(GroundDropIds::reserve(0, 1, 0).is_none());
        assert!(GroundDropIds::reserve(1, 4, 0).is_none());
    }

    #[test]
    fn cane_column_reservation_checks_three_ids_without_partial_admission() {
        let ids = GroundDropIds::reserve(i32::MAX - 2, 3, 125).unwrap();
        assert_eq!(ids.at(0), Some(i32::MAX - 2));
        assert_eq!(ids.at(2), Some(i32::MAX));
        assert_eq!(ids.at(3), None);
        assert!(GroundDropIds::reserve(i32::MAX - 1, 3, 125).is_none());
        assert!(GroundDropIds::reserve(1, 3, 126).is_none());
    }
}

/// Immutable snapshot borrowed for the regional phase; workers only mutate their assigned region.
pub(super) struct Shared<'a> {
    config: &'a ServerConfig,
    world: &'a WorldInfo,
    tick: u64,
    encoder: FrameEncoder,
    has_ops: bool,
    /// Candidate IDs for this coordinator packet; consumed only for committed drops.
    ground_drop_id: Option<GroundDropIds>,
}

struct OnlineRecord {
    data: PersistentPlayer,
    checkpoint_at: u64,
}

const SAVE_ALL_MAX_PLAYERS: usize = 4096;
const SAVE_ALL_TIMEOUT: u64 = 1200;

struct ManualCheckpoint {
    requester: commands::Source,
    pending_players: VecDeque<PlayerId>,
    levels_offered: bool,
    deadline: u64,
}

impl ManualCheckpoint {
    fn outcome(
        &self,
        tick: u64,
        level_writes: bool,
        player_writes: bool,
        chunk_writes: bool,
    ) -> Option<&'static str> {
        if self.levels_offered
            && self.pending_players.is_empty()
            && !level_writes
            && !player_writes
            && !chunk_writes
        {
            Some("Save checkpoint completed: level, player and chunk writes acknowledged.")
        } else if tick >= self.deadline {
            Some(
                "Save checkpoint timed out: not all disk writes were confirmed; queued writes will continue.",
            )
        } else {
            None
        }
    }
}

const MAX_PORTAL_TICKETS: usize = 8;
const PORTAL_LOADS_PER_TICK: usize = 2;
const PORTAL_WAIT_TICKS: u64 = 40;

struct PortalTicket {
    source: Dimension,
    target: Dimension,
    origin: [f64; 3],
    kind: portal::PortalKind,
    center: ChunkPos,
    sections: SectionRect,
    deadline: u64,
}

const SAVED_TERRAIN_WAIT: Duration = Duration::from_secs(5);
const SAVED_TERRAIN_QUEUE: usize = 32;

#[cfg(test)]
enum OwnedTeleportFixture {
    Requested {
        id: PlayerId,
        destination: [f64; 3],
        requester: Option<PlayerId>,
    },
    Detached {
        player: Box<Player>,
        // Source checkpoint provenance; this fixture transfers within one world.
        dimension: Dimension,
        destination: [f64; 3],
        target: SectionPos,
        requester: Option<PlayerId>,
        arrive_tick: u64,
    },
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct OwnedTeleportIngress {
    requester: (PlayerId, u128),
    subject: (PlayerId, u128),
    destination: [f64; 3],
    consume_tick: u64,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OwnedTeleportOutcome {
    Arrived,
    Cancelled,
}

struct RestoreJoin {
    request: JoinRequest,
    saved: Box<PlayerData>,
    dimension: Dimension,
    target: ChunkPos,
    deadline: Instant,
    admitted: bool,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OwnedForcedResidency {
    Registry(ChunkPos, level_io::ForcedChunksTicket, u64),
    DrainTimedOutRegistry(level_io::ForcedChunksTicket),
    Admitted(ChunkPos, u64),
    Read(storage_io::Ticket, u64),
    Resident(storage_io::Ticket),
    Withdrawing(storage_io::Ticket, level_io::ForcedChunksTicket),
    WithdrawalRefused(storage_io::Ticket),
    Withdrawn,
    Missing,
    Refused,
    TimedOut,
}

#[cfg(test)]
const OWNED_REGISTRY_WAIT_TICKS: u64 = 2048;
#[cfg(test)]
const OWNED_SAVED_WAIT_TICKS: u64 = 128;

struct WorldRuntime {
    info: WorldInfo,
    imported_difficulty: Option<(u8, bool)>,
    regions: Regionizer<Region>,
    lighting: LightEngine,
    storage: Option<(PersistentChunks, LevelIo)>,
    #[cfg(test)]
    test_session_generation: Option<std::num::NonZeroU64>,
    #[cfg(test)]
    owned_forced_residency: Option<OwnedForcedResidency>,
    gravity: Option<Box<morecore_world::gravity::GravityQueue>>,
}

impl WorldRuntime {
    fn open(
        config: &ServerConfig,
        dim: Dimension,
        save_dir: Option<&Path>,
        host_profiles: bool,
    ) -> Result<(Self, Option<world_disk::WorldDisk>), String> {
        let flat = config.flat_for(dim);
        let mut info = WorldInfo::flat(dim, flat.clone());
        let mut profiles = None;
        let mut imported_difficulty = None;
        #[cfg(test)]
        let mut test_session_generation = None;
        let storage = if let Some(dir) = save_dir {
            let level = if config.pregen_only {
                PersistentLevel::open_pregen_in_dimension(dir, dim)
            } else if dim == Dimension::Overworld {
                PersistentLevel::open(dir, &flat, "MoreCore", config.game_mode)
            } else {
                PersistentLevel::open_in_dimension(dir, &flat, "MoreCore", config.game_mode, dim)
            }
            .map_err(|e| format!("cannot open the managed MoreCore world {}: {e}", dim.key()))?;
            #[cfg(test)]
            {
                test_session_generation = Some(level.test_session_generation());
            }
            let metadata = level.metadata();
            if config.use_imported_difficulty {
                imported_difficulty = level.native_difficulty();
            }
            if let Some(biome) = level.fixed_pregen_biome().filter(|_| config.pregen_only) {
                info = WorldInfo::flat(
                    dim,
                    morecore_world::FlatSettings {
                        biome,
                        ..flat.clone()
                    },
                );
            }
            let mut disk = level
                .open_terrain_disk()
                .map_err(|e| format!("cannot open owned terrain storage for {}: {e}", dim.key()))?;
            if config.pregen_only {
                // Refuse to join into a placeholder if copied terrain was moved or damaged
                // after import. Only validate the spawn record here; players may legitimately
                // change the original floor/ceiling once the world is running.
                let spawn_chunk = metadata.spawn.chunk();
                if disk
                    .load_chunk(spawn_chunk, dim.min_y(), dim.height(), info.default_biome())
                    .map_err(|e| {
                        format!(
                            "cannot read imported spawn chunk {spawn_chunk:?} for {}: {e}",
                            dim.key()
                        )
                    })?
                    .is_none()
                {
                    return Err(format!(
                        "imported spawn chunk {spawn_chunk:?} is missing for {}",
                        dim.key()
                    ));
                }
            }
            info.seed = level.seed();
            info.age = metadata.age;
            info.day_time = metadata.day_time;
            info.spawn = metadata.spawn;
            info.spawn_rotation = level.spawn_rotation();
            if host_profiles {
                profiles = Some(
                    disk.share_admitted()
                        .map_err(|e| format!("cannot share owned profile world: {e}"))?,
                );
            }
            let chunks = PersistentChunks::start_disk(disk, config.pregen_only)
                .map_err(|e| format!("cannot start world storage for {}: {e}", dim.key()))?;
            let writer = LevelIo::start(level)
                .map_err(|e| format!("cannot start level storage for {}: {e}", dim.key()))?;
            Some((chunks, writer))
        } else {
            None
        };
        Ok((
            Self {
                info,
                imported_difficulty,
                regions: Regionizer::new(config.single_region),
                lighting: LightEngine::new()
                    .map_err(|error| format!("cannot start light workers: {error}"))?,
                storage,
                #[cfg(test)]
                test_session_generation,
                #[cfg(test)]
                owned_forced_residency: None,
                gravity: (config.gravity_integration && !config.persistent_world && !config.pregen_only)
                    .then(|| {
                        Box::new(
                            morecore_world::gravity::GravityQueue::new(config.falling_concrete_powder)
                                .with_water_sources(config.falling_water_sources),
                        )
                    }),
            },
            profiles,
        ))
    }

    // Called at the terrain preparation barrier; normal ticks have no
    // selected operation and never read or activate a registry on startup.
    #[cfg(test)]
    fn advance_owned_forced_residency(&mut self, tick: u64) {
        use OwnedForcedResidency::*;
        let Some(state) = self.owned_forced_residency else {
            return;
        };
        let Some((chunks, level)) = &mut self.storage else {
            self.owned_forced_residency = Some(Refused);
            return;
        };
        use persistent_chunks::OwnedSavedReadOutcome;
        let next = match state {
            Registry(_, ticket, deadline) if tick >= deadline => DrainTimedOutRegistry(ticket),
            Registry(pos, ticket, _) => match level.take_forced_chunks(ticket) {
                Ok(None) => state,
                Ok(Some(confirmed)) if confirmed == [pos] => {
                    Admitted(pos, tick.saturating_add(OWNED_SAVED_WAIT_TICKS))
                }
                _ => Refused,
            },
            // Cannot cancel a submitted durable replace. Its completion must
            // still be consumed, but may never schedule terrain after expiry.
            DrainTimedOutRegistry(ticket) => match level.take_forced_chunks(ticket) {
                Ok(None) => state,
                _ => TimedOut,
            },
            Admitted(_, deadline) if tick >= deadline => TimedOut,
            Admitted(pos, deadline) => {
                match chunks.queue_owned_saved_read(&mut self.regions, &self.info, pos, tick) {
                    Ok(Some(ticket)) => Read(ticket, deadline),
                    Ok(None) => state,
                    Err(_) => Refused,
                }
            }
            Read(ticket, deadline) if tick >= deadline => {
                match chunks.retire_owned_saved_read(&mut self.regions, ticket) {
                    Ok(_) => TimedOut,
                    Err(_) => Refused,
                }
            }
            Read(ticket, _) => match chunks.owned_saved_read_outcome(ticket) {
                None => state,
                Some(OwnedSavedReadOutcome::Pinned) => Resident(ticket),
                Some(OwnedSavedReadOutcome::Missing) => Missing,
                Some(OwnedSavedReadOutcome::Refused) => Refused,
            },
            // Withdrawal is a durable registry transaction for an already
            // resident holder. Admission expiry never releases this token.
            Withdrawing(read, registry) => match level.take_forced_chunks(registry) {
                Ok(None) => state,
                Ok(Some(confirmed)) if confirmed.is_empty() => {
                    match chunks.retire_owned_saved_read(&mut self.regions, read) {
                        Ok(true) => Withdrawn,
                        _ => WithdrawalRefused(read),
                    }
                }
                _ => WithdrawalRefused(read),
            },
            Resident(_) | WithdrawalRefused(_) | Withdrawn | Missing | Refused | TimedOut => state,
        };
        self.owned_forced_residency = Some(next);
    }

    fn note_gravity_change(&mut self, pos: BlockPos, at: u64) {
        let Some(queue) = &mut self.gravity else {
            return;
        };
        let Some(owner) = self.regions.owner_of(SectionPos::of(pos.chunk())) else {
            return;
        };
        let Some(region) = self.regions.get(owner) else {
            return;
        };
        queue.note_change(pos, at, self.info.min_y(), self.info.max_y(), |p| {
            region.chunks.loaded_terrain_block(p)
        });
    }

    fn level_metadata(&self, game_mode: morecore_types::GameMode) -> WorldMetadata {
        WorldMetadata {
            age: self.info.age,
            day_time: self.info.day_time,
            spawn: self.info.spawn,
            game_mode,
        }
    }

    /// Only consider existing, usable portal interiors near the scaled coordinates in loaded
    /// chunks. Unloaded terrain is never generated or synchronously read to satisfy a portal.
    fn nether_exit(&self, center: BlockPos, version: ProtocolVersion) -> Option<BlockPos> {
        const RADIUS: i32 = 16;
        let chunk = center.chunk();
        let mut owners = [None; 9];
        let mut count = 0;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let pos = ChunkPos::new(chunk.x + dx, chunk.z + dz);
                if let Some(owner) = self.regions.owner_of(SectionPos::of(pos)) {
                    if !owners[..count].contains(&Some(owner)) {
                        owners[count] = Some(owner);
                        count += 1;
                    }
                }
            }
        }
        owners[..count]
            .iter()
            .flatten()
            .filter_map(|&id| self.regions.get(id))
            .filter_map(|r| r.chunks.nether_portal_exit_near(center, RADIUS, version))
            .min_by_key(|pos| {
                let dx = i64::from(pos.x) - i64::from(center.x);
                let dy = i64::from(pos.y) - i64::from(center.y);
                let dz = i64::from(pos.z) - i64::from(center.z);
                (dx * dx + dy * dy + dz * dz, pos.x, pos.y, pos.z)
            })
    }

    fn portal_chunks(center: ChunkPos) -> impl Iterator<Item = ChunkPos> {
        // Center first, then its immediately surrounding columns.
        std::iter::once(center).chain((-1..=1).flat_map(move |dz| {
            (-1..=1).filter_map(move |dx| {
                (dx != 0 || dz != 0).then_some(ChunkPos::new(center.x + dx, center.z + dz))
            })
        }))
    }

    /// Look for a known obstruction or a proven missing or hazardous floor. Missing
    /// terrain does not justify generation or moving the configured spawn.
    fn known_bad_spawn_landing(&self, pos: BlockPos) -> bool {
        let Some(region) = self
            .regions
            .owner_of(SectionPos::of(pos.chunk()))
            .and_then(|owner| self.regions.get(owner))
        else {
            return false;
        };
        let loaded = |cell| region.chunks.loaded_terrain_block(cell);
        respawn::known_bad_landing(
            pos,
            |cell| loaded(cell).map(morecore_data::BlockState::is_air),
            |cell| loaded(cell).map(|state| respawn::known_bad_floor(state.is_air(), state.block().name)),
        )
    }

    fn validate_spawn_landing(&self, pos: BlockPos) -> Result<(), &'static str> {
        if pos.x.unsigned_abs() >= 29_999_984
            || pos.z.unsigned_abs() >= 29_999_984
            || !(self.info.min_y().max(0) + 1..self.info.max_y().min(255)).contains(&pos.y)
        {
            return Err("Spawn coordinates are outside the supported Overworld bounds.");
        }
        let region = self
            .regions
            .owner_of(SectionPos::of(pos.chunk()))
            .and_then(|owner| self.regions.get(owner))
            .ok_or("Spawn must be in already loaded terrain.")?;
        let support = BlockPos::new(pos.x, pos.y - 1, pos.z);
        let head = BlockPos::new(pos.x, pos.y + 1, pos.z);
        let [Some(floor), Some(feet), Some(head)] =
            [support, pos, head].map(|cell| region.chunks.loaded_terrain_block(cell))
        else {
            return Err("Spawn must be in already loaded terrain.");
        };
        if !matches!(floor.block().name, "stone" | "dirt" | "grass_block" | "bedrock")
            || feet != morecore_data::BlockState::AIR
            || head != morecore_data::BlockState::AIR
        {
            return Err("Spawn needs a safe floor and two clear blocks.");
        }
        Ok(())
    }

    fn has_chunk(&self, pos: ChunkPos) -> bool {
        self.regions
            .owner_of(SectionPos::of(pos))
            .and_then(|id| self.regions.get(id))
            .is_some_and(|region| region.chunks.is_loaded(pos))
    }

    fn hold_portal_sections(&mut self, center: ChunkPos) -> SectionRect {
        let sections = SectionRect::around(center, 1);
        let seed = self
            .regions
            .owner_of(SectionPos::of(center))
            .unwrap_or_else(|| self.regions.create());
        for section in sections.iter() {
            let id = self.regions.owner_of(section).unwrap_or(seed);
            self.regions
                .get_mut(id)
                .expect("live region")
                .sections
                .add_ref(section);
        }
        sections
    }

    fn release_portal_sections(&mut self, sections: SectionRect) {
        for section in sections.iter() {
            if let Some(region) = self
                .regions
                .owner_of(section)
                .and_then(|id| self.regions.get_mut(id))
            {
                region.sections.remove_ref(section);
            }
        }
    }

    fn advance_portal_ticket(
        &mut self,
        center: ChunkPos,
        budget: &mut usize,
        tick: u64,
    ) -> std::io::Result<bool> {
        let mut complete = true;
        for pos in Self::portal_chunks(center) {
            if self.has_chunk(pos) {
                continue;
            }
            if *budget == 0 {
                complete = false;
                continue;
            }
            let section = SectionPos::of(pos);
            let Some(id) = self.regions.owner_of(section) else {
                complete = false;
                continue;
            };
            if let Some((store, _)) = &mut self.storage {
                complete = false;
                if store.preload_portal(pos, &self.info)? {
                    *budget -= 1;
                }
            } else {
                let region = self.regions.get_mut(id).expect("owned region");
                if region.chunks.load(pos, tick, &self.info) {
                    region.sections.add_ref(section);
                    *budget -= 1;
                } else {
                    complete = false;
                }
            }
        }
        Ok(complete)
    }

    fn plan_nether_exit(
        &self,
        center: BlockPos,
        version: ProtocolVersion,
        protected_radius: i32,
    ) -> Option<portal_exit::ExitPlan> {
        let region = self
            .regions
            .owner_of(SectionPos::of(center.chunk()))
            .and_then(|id| self.regions.get(id))?;
        let (min, max) = if version == ProtocolVersion::V1_16_5 {
            (self.info.min_y().max(0), self.info.max_y().min(255))
        } else {
            (self.info.min_y(), self.info.max_y())
        };
        let spawn = self.info.spawn;
        let search = |hint| {
            portal_exit::plan(hint, min, max, |pos| {
                if !region.chunks.can_edit_block(pos, false)
                    || (protected_radius > 0
                        && pos.x.abs_diff(spawn.x).max(pos.z.abs_diff(spawn.z)) <= protected_radius as u32)
                {
                    return None;
                }
                region.chunks.block(pos)
            })
        };
        let plan = search(center).or_else(|| {
            // Different flat presets need not share a surface Y. Don't change the target X/Z.
            (center.y != spawn.y)
                .then(|| search(BlockPos::new(center.x, spawn.y, center.z)))
                .flatten()
        })?;
        // Never build a wall through a player, or create a portal in a bystander's place.
        if plan.blocks.iter().any(|(pos, _)| {
            region
                .players
                .iter()
                .filter(|p| !p.removed && p.game_mode != morecore_types::GameMode::Spectator)
                .any(|p| {
                    let [x, y, z] = p.pos;
                    let (px, py, pz) = (f64::from(pos.x), f64::from(pos.y), f64::from(pos.z));
                    x + 0.3 > px
                        && x - 0.3 < px + 1.0
                        && y + 1.8 > py
                        && y < py + 1.0
                        && z + 0.3 > pz
                        && z - 0.3 < pz + 1.0
                })
        }) {
            return None;
        }
        Some(plan)
    }

    /// Resolve a live owner without creating a replacement for a stale section entry.
    #[cfg(test)]
    fn owned_handoff_section_owner(&self, section: SectionPos) -> Option<RegionId> {
        let owner = self.regions.owner_of(section)?;
        self.regions.get(owner)?.sections.owns(section).then_some(owner)
    }

    fn add_player(&mut self, player: Player) -> RegionId {
        let section = SectionPos::of(player.chunk());
        let id = self
            .regions
            .owner_of(section)
            .unwrap_or_else(|| self.regions.create());
        self.regions
            .get_mut(id)
            .expect("player region exists")
            .add_player(player);
        id
    }
}

/// Lazy admission totals for one exclusive coordinator phase only.
#[derive(Default)]
struct GravityAdmission {
    world_slots: [Option<usize>; Dimension::ALL.len()],
    server_flights: Option<usize>,
}

pub struct Game {
    pub config: Arc<ServerConfig>,
    net: Arc<NetShared>,
    events: crossbeam_channel::Receiver<GameEvent>,
    shutdown: watch::Sender<bool>,
    pub encoder: FrameEncoder,
    // Fields are dropped in declaration order: close player IO before releasing the world locks.
    player_io: Option<PlayerIo>,
    restore_joins: VecDeque<RestoreJoin>,
    worlds: [Option<WorldRuntime>; 3],
    storage_error: Option<std::io::Error>,
    region_tick_faults: Vec<region_tick_fault::RegionTickFault>,
    #[cfg(test)]
    inject_region_tick_fault: Option<fn(&mut Region, &Shared<'_>)>,
    #[cfg(test)]
    owned_teleport_fixture: Option<OwnedTeleportFixture>,
    #[cfg(test)]
    owned_teleport_ingress: Option<OwnedTeleportIngress>,
    #[cfg(test)]
    tick_regional_passive_fixtures: bool,
    #[cfg(test)]
    owned_command_ingress: Option<crossbeam_channel::Sender<OwnedFixtureIngress>>,
    player_records: FxHashMap<PlayerId, OnlineRecord>,
    autosave: autosave::Autosave,
    manual_checkpoint: Option<ManualCheckpoint>,
    live_chest: chest_live::LiveChestCoordinator,
    pool: Option<rayon::ThreadPool>,
    index: FxHashMap<PlayerId, (Dimension, RegionId)>,
    pub tick: u64,
    next_entity_id: i32,
    pub stats: TickStats,
    timing_ownership: Option<OwnershipTiming>,
    command_timing: command_timing::Report,
    pub stopping: bool,
    status_dirty: bool,
    portal_build_available: bool,
    portal_tickets: FxHashMap<PlayerId, PortalTicket>,
    end_gateway_passages: FxHashMap<PlayerId, end_gateway::Passage>,
    snowball: Option<snowball_flight::LocalSnowball>,
    snowball_ready_tick: u64,
    passive_chicken: actor_bindings::ActorSlots<passive_fixture::PassiveMob, 1>,
    owned_java_fixture: Option<OwnedJavaRoute>,
    owned_forced_registry_read: Option<ForcedChunksTicket>,
    pinned_vault: Option<PinnedVaultRoute>,
    passive_stand: Option<stand_fixture::Stand>,
    boss_bars: bossbar::BossBars,
    scoreboard: scoreboard::Scoreboard,
    teams: team::Teams,
    weather: weather::State,
    /// Session-only warning values; geometry is fixed by the shared packet default.
    overworld_border: morecore_protocol::packets::play::InitializeWorldBorder,
    difficulty: u8,
    difficulty_locked: bool,
    /// Initial mode of future sessions, settable only when no world is saved.
    join_game_mode: morecore_types::GameMode,
    advance_day_time: bool,
}

struct OwnedJavaRoute {
    epoch: Arc<std::sync::atomic::AtomicBool>,
    send: Box<dyn Fn(u64) -> bool + Send + Sync>,
    last_ticket: u64,
    pending: Option<(u64, Instant)>,
}

impl OwnedJavaRoute {
    fn take_current(
        &mut self,
        epoch: &Arc<std::sync::atomic::AtomicBool>,
        ticket: u64,
        now: Instant,
    ) -> bool {
        let Some((pending, deadline)) = self.pending else {
            return false;
        };
        if !Arc::ptr_eq(&self.epoch, epoch) || pending != ticket {
            return false;
        }
        self.pending = None;
        now < deadline
    }
}

#[cfg(test)]
#[test]
fn owned_java_reply_consumes_only_current_worker_ticket_once() {
    use std::sync::atomic::AtomicBool;
    let now = Instant::now();
    let epoch = Arc::new(AtomicBool::new(true));
    let retired = Arc::new(AtomicBool::new(false));
    let mut route = OwnedJavaRoute {
        epoch: Arc::clone(&epoch),
        send: Box::new(|_| true),
        last_ticket: 3,
        pending: Some((3, now + Duration::from_secs(1))),
    };
    assert!(!route.take_current(&retired, 3, now));
    assert!(!route.take_current(&epoch, 2, now));
    assert!(route.take_current(&epoch, 3, now));
    assert!(!route.take_current(&epoch, 3, now));
    route.pending = Some((4, now));
    assert!(!route.take_current(&epoch, 4, now));
    assert!(route.pending.is_none());
}

struct PinnedVaultRoute {
    active: Arc<std::sync::atomic::AtomicBool>,
    send: Box<dyn Fn(commands::Source, u16) -> bool + Send + Sync>,
}

impl Game {
    pub fn set_pinned_vault_info(
        &mut self,
        active: Arc<std::sync::atomic::AtomicBool>,
        send: Box<dyn Fn(commands::Source, u16) -> bool + Send + Sync>,
    ) {
        self.pinned_vault = Some(PinnedVaultRoute { active, send });
    }

    fn pinned_vault_active(&self) -> bool {
        self.pinned_vault
            .as_ref()
            .is_some_and(|route| route.active.load(std::sync::atomic::Ordering::Acquire))
    }

    pub fn set_owned_java_fixture(
        &mut self,
        epoch: Arc<std::sync::atomic::AtomicBool>,
        send: Box<dyn Fn(u64) -> bool + Send + Sync>,
    ) {
        self.owned_java_fixture = Some(OwnedJavaRoute {
            epoch,
            send,
            last_ticket: 0,
            pending: None,
        });
    }

    fn owned_java_fixture_active(&self) -> bool {
        self.owned_java_fixture
            .as_ref()
            .is_some_and(|route| route.epoch.load(std::sync::atomic::Ordering::Acquire))
    }

    fn request_owned_java_ping(&mut self) -> Result<(), &'static str> {
        if self.stopping || !self.owned_java_fixture_active() {
            return Err("Owned Java fixture is not available.");
        }
        let route = self.owned_java_fixture.as_mut().expect("checked route");
        let now = Instant::now();
        if route.pending.is_some_and(|(_, deadline)| now < deadline) {
            return Err("Owned Java fixture is busy.");
        }
        route.pending = None;
        let ticket = route
            .last_ticket
            .checked_add(1)
            .ok_or("Owned Java ticket range exhausted.")?;
        if !(route.send)(ticket) {
            return Err("Owned Java fixture is busy or unavailable.");
        }
        route.last_ticket = ticket;
        route.pending = Some((ticket, now + Duration::from_secs(16)));
        Ok(())
    }

    fn complete_owned_java_ping(
        &mut self,
        epoch: &Arc<std::sync::atomic::AtomicBool>,
        ticket: u64,
        success: bool,
    ) {
        let Some(route) = &mut self.owned_java_fixture else {
            return;
        };
        if self.stopping || !route.take_current(epoch, ticket, Instant::now()) {
            return;
        }
        if success && epoch.load(std::sync::atomic::Ordering::Acquire) {
            tracing::info!("Owned Java: pong");
        } else if !success {
            tracing::warn!("Owned Java fixture did not answer.");
        }
    }

    fn request_owned_forced_registry(&mut self) -> Result<(), &'static str> {
        if self.stopping
            || !self.config.bind.ip().is_loopback()
            || !self.owned_java_fixture_active()
            || !self.config.persistent_world
            || self.config.pregen_only
            || self.config.multiworld
            || self.config.dimension != Dimension::Overworld
        {
            return Err("Owned forced registry is not available.");
        }
        if self.owned_forced_registry_read.is_some() {
            return Err("Owned forced registry read is already queued.");
        }
        let Some((_, level)) = self.worlds[Dimension::Overworld as usize]
            .as_mut()
            .and_then(|world| world.storage.as_mut())
        else {
            return Err("Owned forced registry is not available.");
        };
        let ticket = level
            .try_forced_chunks(ForcedChunksRequest::Read)
            .map_err(|_| "Owned forced registry read could not be queued.")?
            .ok_or("Owned forced registry worker is busy.")?;
        self.owned_forced_registry_read = Some(ticket);
        tracing::info!("Owned forced registry read queued.");
        Ok(())
    }

    fn poll_owned_forced_registry(&mut self) {
        let Some(ticket) = self.owned_forced_registry_read else {
            return;
        };
        let result = self.worlds[Dimension::Overworld as usize]
            .as_mut()
            .and_then(|world| world.storage.as_mut())
            .ok_or_else(|| std::io::Error::other("level storage unavailable"))
            .and_then(|(_, level)| level.take_forced_chunks(ticket));
        match result {
            Ok(None) => {}
            Ok(Some(positions)) => {
                self.owned_forced_registry_read = None;
                if positions.is_empty() {
                    tracing::info!("Owned forced registry is empty.");
                } else {
                    let keys = positions
                        .iter()
                        .map(|pos| format!("{},{}", pos.x, pos.z))
                        .collect::<Vec<_>>()
                        .join("; ");
                    tracing::info!(
                        "Owned forced registry durable keys: {keys}. No chunks loaded by this query."
                    );
                }
            }
            Err(error) => {
                self.owned_forced_registry_read = None;
                tracing::warn!(%error, "Owned forced registry read was not confirmed.");
            }
        }
    }

    pub fn new(
        config: Arc<ServerConfig>,
        net: Arc<NetShared>,
        events: crossbeam_channel::Receiver<GameEvent>,
        shutdown: watch::Sender<bool>,
        server_dir: &Path,
    ) -> Result<Self, String> {
        let grouped = (config.persistent_world && config.multiworld)
            .then(|| {
                if config.pregen_only {
                    open_pregen_group(server_dir)
                } else {
                    multiworld_root(server_dir)
                }
            })
            .transpose()
            .map_err(|e| format!("cannot open the managed MoreCore multiworld group: {e}"))?;
        let save_dir = config
            .persistent_world
            .then(|| grouped.as_deref().unwrap_or(server_dir));
        let profile_dim = if config.multiworld {
            Dimension::Overworld
        } else {
            config.dimension
        };
        let mut worlds = [None, None, None];
        let mut profile_disk = None;
        // A group always opens locks in Overworld, Nether, End order, independent of join dimension.
        for dim in Dimension::ALL
            .into_iter()
            .filter(|dim| config.multiworld || *dim == config.dimension)
        {
            let (world, disk) = WorldRuntime::open(&config, dim, save_dir, dim == profile_dim)?;
            if dim == profile_dim {
                profile_disk = disk;
            }
            worlds[dim as usize] = Some(world);
        }
        let player_io = profile_disk
            .map(PlayerIo::start_disk)
            .transpose()
            .map_err(|e| format!("cannot start player storage: {e}"))?;
        if player_io.is_some() {
            tracing::info!("Experimental world and player persistence enabled");
        }
        let pool = if config.single_region || config.tick_threads == 1 {
            None
        } else {
            match rayon::ThreadPoolBuilder::new()
                .num_threads(config.tick_threads)
                .thread_name(|i| format!("tick-{i}"))
                .build()
            {
                Ok(pool) => Some(pool),
                Err(err) => {
                    tracing::warn!(%err, "regional tick will run sequentially");
                    None
                }
            }
        };
        let (difficulty, difficulty_locked) = worlds[profile_dim as usize]
            .as_ref()
            .and_then(|world| world.imported_difficulty)
            .unwrap_or((config.difficulty, false));
        Ok(Self {
            encoder: crate::net::play_encoder(&config),
            difficulty,
            difficulty_locked,
            join_game_mode: config.game_mode,
            advance_day_time: true,
            config,
            net,
            events,
            shutdown,
            worlds,
            storage_error: None,
            region_tick_faults: Vec::new(),
            #[cfg(test)]
            inject_region_tick_fault: None,
            #[cfg(test)]
            owned_teleport_fixture: None,
            #[cfg(test)]
            owned_teleport_ingress: None,
            #[cfg(test)]
            tick_regional_passive_fixtures: false,
            #[cfg(test)]
            owned_command_ingress: None,
            player_io,
            restore_joins: VecDeque::new(),
            player_records: FxHashMap::default(),
            autosave: autosave::Autosave::default(),
            manual_checkpoint: None,
            live_chest: chest_live::LiveChestCoordinator::default(),
            pool,
            index: FxHashMap::default(),
            tick: 0,
            next_entity_id: 1,
            stats: TickStats::new(),
            timing_ownership: None,
            command_timing: command_timing::Report::default(),
            stopping: false,
            status_dirty: true,
            portal_build_available: true,
            portal_tickets: FxHashMap::default(),
            end_gateway_passages: FxHashMap::default(),
            passive_chicken: actor_bindings::ActorSlots::default(),
            snowball: None,
            snowball_ready_tick: 0,
            owned_java_fixture: None,
            owned_forced_registry_read: None,
            pinned_vault: None,
            passive_stand: None,
            boss_bars: bossbar::BossBars::default(),
            scoreboard: scoreboard::Scoreboard::default(),
            teams: team::Teams::default(),
            weather: weather::State::default(),
            overworld_border: morecore_protocol::packets::play::InitializeWorldBorder::DEFAULT,
        })
    }

    fn finish_admitted_world_storage(world: &mut WorldRuntime) {
        if let Some((chunks, level)) = world.storage.take() {
            if let Err(error) = chunks.finish_admitted() {
                tracing::error!(
                    %error,
                    dimension = world.info.name,
                    "Admitted terrain work was not confirmed during emergency drain"
                );
            }
            if let Err(error) = level.finish_admitted() {
                tracing::error!(
                    %error,
                    dimension = world.info.name,
                    "Admitted level write was not confirmed during emergency drain"
                );
            }
        }
    }

    /// Runs ticks until the server stops.
    pub fn run(mut self) -> std::io::Result<()> {
        let timing_enabled = std::env::var("MORECORE_TIMING_SLOW_TICKS").as_deref() == Ok("1");
        let splits_only = std::env::var("MORECORE_TIMING_OWNERSHIP_SPLITS").as_deref() == Ok("1");
        let mut timing_reports = if timing_enabled || splits_only {
            SLOW_TICK_REPORT_LIMIT
        } else {
            0
        };
        let mut next = Instant::now();
        while !self.stopping {
            let start = Instant::now();
            let mut timing = (timing_reports > 0).then(|| TickTiming::new(start));
            self.timing_ownership = timing.as_ref().map(|_| OwnershipTiming::default());
            self.tick_once(timing.as_mut());
            if !self.region_tick_faults.is_empty() {
                break;
            }
            let end = Instant::now();
            let elapsed = end.duration_since(start);
            self.stats.record(elapsed);
            let ownership = self.timing_ownership.take();
            if let Some(timing) = timing.filter(|_| {
                if splits_only {
                    reserve_split_tick_report(&mut timing_reports, ownership.as_ref())
                } else {
                    reserve_slow_tick_report(&mut timing_reports, elapsed)
                }
            }) {
                timing.report(
                    self.tick,
                    elapsed,
                    end,
                    ownership.unwrap_or_default(),
                    splits_only,
                );
            }
            next += TICK;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > Duration::from_secs(2) {
                let behind = now - next;
                tracing::warn!(
                    "Can't keep up! Is the server overloaded? Running {}ms or {} ticks behind",
                    behind.as_millis(),
                    behind.as_millis() / TICK.as_millis()
                );
                next = now;
            }
        }
        if !self.region_tick_faults.is_empty() {
            for fault in &self.region_tick_faults {
                tracing::error!(
                    tick = fault.tick,
                    dimension = fault.dimension.key(),
                    region = fault.region,
                    "Region tick panicked; closing without new snapshots"
                );
            }
            // Normal stop walks player/region state and stages logout saves.
            // Close transport directly instead. The storage drops only close
            // and join: submitted worker jobs drain, coordinator-only pending
            // snapshots are discarded. Keep world locks through worker joins.
            let _ = self.shutdown.send(true);
            if let Some(players) = self.player_io.take() {
                if let Err(error) = players.finish_admitted() {
                    tracing::error!(%error, "Admitted player disk work was not confirmed during emergency drain");
                }
            }
            for world in self.worlds.iter_mut().flatten() {
                Self::finish_admitted_world_storage(world);
            }
            return Err(std::io::Error::other(region_tick_fault::RegionTickFailure(
                std::mem::take(&mut self.region_tick_faults),
            )));
        }
        self.stop();
        if let Some(budget) = &self.net.command_timing {
            self.command_timing.log(budget);
        }
        if self.live_chest.poisoned {
            // Drop drains only work already admitted before the fence; avoid final stale
            // level, terrain and player snapshots. Workers release before the world lock.
            if let Some(players) = self.player_io.take() {
                if let Err(error) = players.finish_admitted() {
                    tracing::error!(%error, "Admitted player disk work was not confirmed during emergency drain");
                }
            }
            for world in self.worlds.iter_mut().flatten() {
                Self::finish_admitted_world_storage(world);
            }
            return self.storage_error.map_or(Ok(()), Err);
        }
        // Keep the managed-world session locked until *both* disk workers have stopped.
        if let Some(players) = self.player_io.take() {
            if let Err(error) = players.finish() {
                tracing::error!(%error, "player storage did not finish");
                self.storage_error.get_or_insert(error);
            }
        }
        for world in self.worlds.iter_mut().flatten() {
            if let Some((chunks, level)) = world.storage.take() {
                let snapshot = world.level_metadata(self.config.game_mode);
                if let Err(error) = chunks.finish(&mut world.regions, &world.info, self.tick) {
                    tracing::error!(%error, dimension = world.info.name, "chunk storage did not finish");
                    self.storage_error.get_or_insert(error);
                }
                if let Err(error) = level.finish(snapshot) {
                    tracing::error!(%error, dimension = world.info.name, "level storage did not finish");
                    self.storage_error.get_or_insert(error);
                }
            }
        }
        self.storage_error.map_or(Ok(()), Err)
    }

    fn allocate_entity_id(&mut self) -> Option<i32> {
        let id = self.next_entity_id;
        if id <= 0 {
            return None;
        }
        self.next_entity_id = id.checked_add(1).unwrap_or(0);
        Some(id)
    }

    #[cfg(test)]
    fn begin_falling_block(
        &mut self,
        dimension: Dimension,
        intent: morecore_world::gravity::GravityIntent,
    ) -> bool {
        self.admit_falling_with_budget(dimension, intent, &mut GravityAdmission::default())
    }

    /// The batch owns all regions until return. No tick, chunk or drop mutation
    /// occurs between attempts here other than a committed one-for-one start.
    fn admit_falling_with_budget(
        &mut self,
        dimension: Dimension,
        intent: morecore_world::gravity::GravityIntent,
        budget: &mut GravityAdmission,
    ) -> bool {
        if self.config.persistent_world || self.config.pregen_only {
            return false;
        }
        let Some(region_id) = self.worlds[dimension as usize]
            .as_ref()
            .and_then(|world| world.regions.owner_of(SectionPos::of(intent.source.chunk())))
        else {
            return false;
        };
        let world = self.worlds[dimension as usize]
            .as_ref()
            .expect("world checked above");
        let world_slots = budget.world_slots[dimension as usize].get_or_insert_with(|| {
            world
                .regions
                .iter()
                .map(|(_, region)| region.drop_slot_count())
                .sum()
        });
        if *world_slots >= 128 {
            return false;
        }
        let flights = budget.server_flights.get_or_insert_with(|| {
            self.worlds
                .iter()
                .flatten()
                .flat_map(|w| w.regions.iter())
                .map(|(_, region)| region.falling_blocks.len())
                .sum()
        });
        if *flights >= falling_block::FLIGHTS_PER_SERVER {
            return false;
        }
        // A coordinator turn has exclusive access to the shared ID space.
        // Validate and commit the flight first; refused work must not burn IDs.
        let id = self.next_entity_id;
        if id <= 0 {
            return false;
        }
        let world = self.worlds[dimension as usize]
            .as_mut()
            .expect("world checked above");
        let ctx = Shared {
            config: &self.config,
            world: &world.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: self.net.access.has_operators(),
            ground_drop_id: None,
        };
        let accepted = world.regions.get_mut(region_id).is_some_and(|region| {
            region.admit_falling_block(&ctx, intent, id, rand::random::<u128>().max(1))
        });
        if accepted {
            self.next_entity_id = id.checked_add(1).unwrap_or(0);
            *world_slots += 1;
            *flights += 1;
        }
        accepted
    }

    fn advance_gravity(&mut self) {
        let mut budget = GravityAdmission::default();
        for dimension in Dimension::ALL {
            let Some(queue) = self.worlds[dimension as usize]
                .as_mut()
                .and_then(|world| world.gravity.as_deref_mut())
            else {
                continue;
            };
            for intent in queue.take_due(self.tick).into_iter().flatten() {
                self.admit_falling_with_budget(dimension, intent, &mut budget);
            }
        }
    }

    pub(super) fn change_test_vitals(
        &mut self,
        player: PlayerId,
        kind: &str,
        value: f32,
    ) -> Result<bool, &'static str> {
        if !self.config.experimental_vitals {
            return Err("Experimental vitals are disabled.");
        }
        let lethal = self.config.experimental_death;
        let p = self.player_mut(player);
        if !matches!(
            p.game_mode,
            morecore_types::GameMode::Survival | morecore_types::GameMode::Adventure
        ) {
            return Err("The vitals fixture requires survival or adventure mode.");
        }
        if !(0.0..=20.0).contains(&value) || value == 0.0 {
            return Err("Choose a positive amount no greater than 20.");
        }
        let changed = match kind {
            "damage" => return Ok(p.apply_hurt(value, lethal, "You died in a test.")),
            "heal" => p.vitals.heal(value),
            "exhaust" => p.vitals.exhaust(value),
            _ => return Err("Choose damage, heal, or exhaust."),
        };
        if changed {
            p.send_vitals();
        }
        Ok(changed)
    }

    pub(super) fn issue_test_combat_gear(
        &mut self,
        player: PlayerId,
        name: &str,
    ) -> Result<(), &'static str> {
        if !self.config.experimental_combat_gear {
            return Err("Experimental combat gear is disabled.");
        }
        let item = morecore_data::item_by_name(name).ok_or("Unknown gear item.")?;
        let p = self.player_mut(player);
        if !p.vitals.is_alive() || !p.inventory.issue_combat_gear(item) {
            return Err("Choose a supported item, with an empty held or armor slot.");
        }
        p.cancel_mining();
        p.cancel_eating();
        Ok(())
    }

    pub(super) fn issue_test_pickaxe(&mut self, player: PlayerId, name: &str) -> Result<(), &'static str> {
        if !self.config.experimental_pickaxe_mining {
            return Err("Experimental pickaxe mining is disabled.");
        }
        let item = morecore_data::item_by_name(name).ok_or("Unknown pickaxe")?;
        let p = self.player_mut(player);
        if morecore_data::remap::item_substituted(p.version, item) {
            return Err("Choose a pickaxe supported by your client version.");
        }
        let slot = p.inventory.selected_slot();
        if !p.inventory.issue_pickaxe(slot, item) {
            return Err("Select an empty hotbar slot and choose an ordinary pickaxe.");
        }
        p.cancel_mining();
        Ok(())
    }

    pub(super) fn issue_test_hoe(&mut self, player: PlayerId, name: &str) -> Result<(), &'static str> {
        if !self.config.experimental_survival_farmland_tilling {
            return Err("Experimental survival farmland tilling is disabled.");
        }
        let item = morecore_data::item_by_name(name).ok_or("Unknown hoe.")?;
        let p = self.player_mut(player);
        if p.op_level < 3
            || p.game_mode != morecore_types::GameMode::Survival
            || p.removed
            || !p.vitals.is_alive()
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || p.open_chest.is_some()
            || p.inventory.cursor().is_some()
        {
            return Err("The hoe fixture requires an active in-game Survival operator.");
        }
        if morecore_data::remap::item_substituted(p.version, item) {
            return Err("Choose a hoe supported by your client version.");
        }
        let slot = p.inventory.selected_slot();
        if !p.inventory.issue_hoe(slot, item) {
            return Err("Select an empty hotbar slot and choose an ordinary hoe.");
        }
        p.cancel_mining();
        p.cancel_eating();
        Ok(())
    }

    pub(super) fn spawn_test_item(
        &mut self,
        player: PlayerId,
        name: &str,
        count: i32,
    ) -> Result<String, String> {
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::state::StateInfo;

        if !self.config.experimental_ground_items {
            return Err("Experimental ground items are disabled.".to_owned());
        }
        let allowed = commands::TEST_ITEM_NAMES.contains(&name)
            || (commands::CRAFTING_FIXTURE_NAMES.contains(&name) && self.config.experimental_plain_crafting)
            || (commands::FOOD_FIXTURE_NAMES.contains(&name) && self.config.experimental_food)
            || (name == "wet_sponge" && self.config.experimental_survival_sponge_pockets)
            || (name == "bone_meal" && self.config.experimental_crop_fertilization);
        if !allowed || !(1..=64).contains(&count) {
            return Err(
                "Fixture item unavailable; enable its specific experiment or choose a stone-family block."
                    .to_owned(),
            );
        }
        let item = morecore_data::item_by_name(name).ok_or("Unknown fixture item")?;
        let &(dim, region) = self.index.get(&player).ok_or("Player is no longer online")?;
        let p = self.player(player);
        if p.removed || p.awaiting_teleport.is_some() || p.dimension_switch_pending {
            return Err("Wait for the current teleport before spawning a fixture.".to_owned());
        }
        // Fixed offset from the issuer avoids instantaneous pickup and makes the fixture reproducible.
        let x = p.pos[0].floor() as i32 + 2;
        let y = p.pos[1].round() as i32;
        let z = p.pos[2].floor() as i32;
        let feet = BlockPos::new(x, y, z);
        let chunk = feet.chunk();
        let world = self.worlds[dim as usize].as_ref().expect("indexed world");
        let target = world.regions.get(region).expect("indexed region");
        if !p.view.sent.contains(&chunk) || !target.may_use(chunk) || !target.chunks.is_loaded(chunk) {
            return Err(
                "The fixture location two blocks east must already be loaded and visible.".to_owned(),
            );
        }
        if target.drop_slot_count() >= region::GROUND_ITEM_ADMISSION
            || world
                .regions
                .iter()
                .map(|(_, r)| r.drop_slot_count())
                .sum::<usize>()
                >= 128
        {
            return Err(
                "Ground-item limit reached; pick up existing fixtures or wait for expiry.".to_owned(),
            );
        }
        if !(world.info.min_y() + 1..world.info.max_y()).contains(&y)
            || (p.pos[1] - f64::from(y)).abs() > 0.001
        {
            return Err("The fixture needs an ordinary dry floor at the player's Y.".to_owned());
        }
        let Some(floor) = target
            .chunks
            .block(feet.relative(morecore_types::Direction::Down))
        else {
            return Err("The fixture floor is not loaded.".to_owned());
        };
        let support = StateInfo::of(floor.0);
        if !support.blocks_motion()
            || support.light_filter() != 15
            || support.has_fluid()
            || matches!(floor.block().name, "magma_block")
            || !target
                .chunks
                .block(feet)
                .is_some_and(morecore_data::BlockState::is_air)
            || !target
                .chunks
                .block(feet.relative(morecore_types::Direction::Up))
                .is_some_and(morecore_data::BlockState::is_air)
        {
            return Err("The fixture needs a safe solid floor with dry air above.".to_owned());
        }

        let (min, max) = (world.info.min_y(), world.info.max_y());
        let id = self.allocate_entity_id().ok_or("Entity id space is exhausted")?;
        let pos = [f64::from(x) + 0.5, f64::from(y) + 0.125, f64::from(z) + 0.5];
        let stack = ItemStack::new(item, count);
        let uuid = rand::random::<u128>().max(1);
        let entity = ground_item::GroundItem::new(id, uuid, pos, stack, self.tick, min, max)
            .ok_or("Cannot create the ground-item fixture at that location")?;
        self.worlds[dim as usize]
            .as_mut()
            .expect("indexed world")
            .regions
            .get_mut(region)
            .expect("indexed region")
            .add_ground_item(entity);
        Ok(format!(
            "Spawned ground-item fixture {id}: {count} {name} at {x} {y} {z}."
        ))
    }

    pub(super) fn spawn_test_stand(&mut self, player: PlayerId) -> Result<i32, &'static str> {
        if !self.config.experimental_static_armor_stand
            || self.config.persistent_world
            || self.config.pregen_only
        {
            return Err("The armor stand fixture is disabled.");
        }
        if self.passive_stand.is_some() {
            return Err("One static armor stand already exists.");
        }
        let Some(&(Dimension::Overworld, _)) = self.index.get(&player) else {
            return Err("The armor stand fixture requires the volatile Overworld.");
        };
        let p = self.player(player);
        let [x, y, z] = p.pos;
        if p.removed
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || !p.pos.iter().all(|coordinate| coordinate.is_finite())
            || x.abs() >= 29_999_982.0
            || z.abs() >= 29_999_984.0
            || !(0.0..256.0).contains(&y)
        {
            return Err("Wait for a stable, known Overworld position.");
        }
        let feet = BlockPos::new(x.floor() as i32 + 2, y.round() as i32, z.floor() as i32);
        if (f64::from(feet.y) - y).abs() > 0.001 || !p.view.sent.contains(&feet.chunk()) {
            return Err("Stand on a dry floor with the chunk two blocks east visible.");
        }
        self.worlds[Dimension::Overworld as usize]
            .as_ref()
            .expect("indexed world")
            .validate_spawn_landing(feet)?;
        let canonical =
            morecore_data::entity_type_by_name("armor_stand").ok_or("Armor stand registry unavailable.")?;
        let id = self.allocate_entity_id().ok_or("Entity id space is exhausted.")?;
        self.passive_stand = Some(stand_fixture::Stand::new(id, player, feet, self.tick, canonical));
        Ok(id)
    }

    pub(super) fn remove_test_stand(&mut self, player: PlayerId) -> bool {
        if self.passive_stand.as_ref().is_none_or(|s| s.owner != player) {
            return false;
        }
        let stand = self.passive_stand.take().expect("checked stand");
        if stand.visible && self.index.contains_key(&player) {
            self.player_mut(player).conn.send_remove_entity(stand.id);
        }
        true
    }

    pub(super) fn set_test_stand_flag(&mut self, player: PlayerId, arms: bool, visible: bool) -> bool {
        let Some(stand) = self
            .passive_stand
            .as_mut()
            .filter(|s| s.owner == player && !s.expired(self.tick))
        else {
            return false;
        };
        if arms {
            stand.arms = visible;
        } else {
            stand.base_plate = visible;
        }
        true
    }

    fn refresh_test_stand(&mut self) {
        let Some(mut stand) = self.passive_stand.take() else {
            return;
        };
        let Some(&(Dimension::Overworld, _)) = self.index.get(&stand.owner) else {
            return;
        };
        let expired = stand.expired(self.tick);
        let owner = self.player_mut(stand.owner);
        if owner.removed {
            return;
        }
        let visible = !expired
            && !owner.dimension_switch_pending
            && owner.awaiting_teleport.is_none()
            && owner.view.sent.contains(&stand.feet.chunk())
            && stand.nearby(owner.pos);
        if visible && !stand.visible {
            if let Some(packet) = stand.spawn(owner.version) {
                owner.conn.send(&packet);
                if let Some(flags) = stand.flags_update(owner.version, true) {
                    owner.conn.send(&flags);
                }
                stand.visible = true;
            }
        } else if visible && stand.visible {
            if let Some(flags) = stand.flags_update(owner.version, false) {
                owner.conn.send(&flags);
            }
        } else if stand.visible {
            owner.conn.send_remove_entity(stand.id);
            stand.visible = false;
        }
        if !expired {
            self.passive_stand = Some(stand);
        }
    }

    fn spawn_test_passive(
        &mut self,
        player: PlayerId,
        species: passive_fixture::Species,
    ) -> Result<i32, &'static str> {
        if self.config.persistent_world || self.config.pregen_only {
            return Err("The passive fixture requires a volatile Overworld.");
        }
        if self.config.regional_chicken_step_enabled()
            && self.worlds[Dimension::Overworld as usize]
                .as_ref()
                .is_some_and(|world| {
                    world
                        .regions
                        .iter()
                        .any(|(_, region)| region.has_regional_fixture())
                })
        {
            return Err("A regional chicken canary already exists.");
        }
        if let Some(current) = self.passive_chicken.first() {
            return Err(match current.species {
                passive_fixture::Species::Chicken => "One passive chicken already exists.",
                passive_fixture::Species::Cow => "One passive cow already exists.",
            });
        }
        let Some(&(dimension, _)) = self.index.get(&player) else {
            return Err("The operator is no longer online.");
        };
        if dimension != Dimension::Overworld {
            return Err("The passive fixture requires a volatile Overworld.");
        }
        let p = self.player(player);
        if p.removed || p.awaiting_teleport.is_some() || p.dimension_switch_pending {
            return Err("Wait for the current teleport before spawning a fixture.");
        }
        let [x, y, z] = p.pos;
        if !p.pos.iter().all(|coordinate| coordinate.is_finite())
            || x.abs() >= 29_999_982.0
            || z.abs() >= 29_999_984.0
            || !(0.0..256.0).contains(&y)
        {
            return Err("The passive fixture location is outside the supported Overworld bounds.");
        }
        let feet = BlockPos::new(x.floor() as i32 + 2, y.round() as i32, z.floor() as i32);
        if (f64::from(feet.y) - y).abs() > 0.001 || !p.view.sent.contains(&feet.chunk()) {
            return Err("Stand on a dry floor with the chunk two blocks east visible.");
        }
        self.worlds[dimension as usize]
            .as_ref()
            .expect("indexed world")
            .validate_spawn_landing(feet)?;
        let canonical =
            morecore_data::entity_type_by_name(species.name()).ok_or("Passive mob registry unavailable.")?;
        let id = self.allocate_entity_id().ok_or("Entity id space is exhausted.")?;
        let entity = passive_fixture::PassiveMob::new(id, player, feet, self.tick, species, canonical);
        if !self.passive_chicken.admit(entity) {
            return Err("The passive actor slot could not be admitted.");
        }
        self.net.set_passive_target(Some(id));
        Ok(id)
    }

    fn regional_passive_active(&self) -> bool {
        #[cfg(test)]
        if self.tick_regional_passive_fixtures {
            return true;
        }
        self.config.regional_chicken_enabled()
    }

    fn check_regional_chicken_operator(&self, creator: PlayerId) -> Result<(), &'static str> {
        if !self.config.regional_chicken_enabled() {
            return Err(
                "The regional chicken requires explicit opt-in, a volatile world and direct online-mode loopback.",
            );
        }
        let &(dimension, _) = self.index.get(&creator).ok_or("Missing creator session.")?;
        if dimension != Dimension::Overworld {
            return Err("The regional chicken requires the Overworld.");
        }
        let p = self.player(creator);
        if p.op_level < 4
            || self.net.access.operator_level(p.profile.uuid) < 4
            || !p.address.to_canonical().is_loopback()
        {
            return Err("The regional chicken requires a local level-four operator.");
        }
        Ok(())
    }

    fn remove_regional_chicken(&mut self, creator: PlayerId, wire: i32) -> Result<(), &'static str> {
        self.check_regional_chicken_operator(creator)?;
        let &(dimension, owner) = self.index.get(&creator).ok_or("Missing creator session.")?;
        let world = self.worlds[dimension as usize]
            .as_mut()
            .ok_or("Missing creator world.")?;
        let region = world.regions.get_mut(owner).ok_or("Missing creator region.")?;
        let index = region.player_index(creator).ok_or("Missing creator player.")?;
        let player = &region.players[index];
        if player.removed
            || player.conn.is_closed()
            || player.awaiting_teleport.is_some()
            || player.dimension_switch_pending
        {
            return Err("Missing live creator session.");
        }
        let receipt = region
            .retire_owned_regional_fixture(creator, wire)
            .ok_or("No matching regional chicken in your current region.")?;
        Self::deliver_passive_retirement(world, receipt);
        Ok(())
    }

    fn spawn_regional_chicken(&mut self, creator: PlayerId) -> Result<i32, &'static str> {
        self.check_regional_chicken_operator(creator)?;
        let p = self.player(creator);
        let [x, y, z] = p.pos;
        if !p.pos.iter().all(|coordinate| coordinate.is_finite())
            || x.abs() >= 29_999_982.0
            || z.abs() >= 29_999_984.0
            || !(0.0..256.0).contains(&y)
        {
            return Err("The regional chicken location is outside the supported Overworld bounds.");
        }
        let feet = BlockPos::new(x.floor() as i32 + 2, y.round() as i32, z.floor() as i32);
        let canary = self.config.regional_chicken_step_enabled();
        if canary && self.passive_chicken.first().is_some() {
            return Err("Remove the global passive fixture before starting the regional canary.");
        }
        let wire = self.admit_live_stationary_regional_fixture(creator, feet)?;
        if canary {
            self.arm_regional_fixture_step(creator, wire, feet, passive_fixture::Step::East);
        }
        Ok(wire)
    }

    /// An opt-in local diagnostic, resolving one cardinal direction from the
    /// creator position at request time. The existing due-tick gate still
    /// verifies the session, privilege, ownership, view and landing.
    fn approach_regional_chicken(&mut self, creator: PlayerId, wire: i32) -> Result<(), &'static str> {
        self.check_regional_chicken_operator(creator)?;
        if !self.config.regional_chicken_step_enabled() {
            return Err("The regional chicken step requires separate explicit opt-in.");
        }
        let &(dimension, owner) = self.index.get(&creator).ok_or("Missing creator session.")?;
        let (from, step) = self.worlds[dimension as usize]
            .as_ref()
            .and_then(|world| world.regions.get(owner))
            .and_then(|region| {
                region.regional_follow_plan(wire, creator, self.tick, |from, to| {
                    Self::regional_fixture_step_scope(region, creator, from, to)
                })
            })
            .ok_or("No matching regional chicken with a local approach direction.")?;
        if !self.arm_regional_fixture_step(creator, wire, from, step) {
            return Err("Unable to queue exactly one regional chicken step.");
        }
        Ok(())
    }

    fn admit_stationary_regional_fixture(
        &mut self,
        creator: PlayerId,
        dimension: Dimension,
        feet: BlockPos,
    ) -> Result<i32, &'static str> {
        if !self.regional_passive_active()
            || self.config.persistent_world
            || self.config.pregen_only
            || dimension != Dimension::Overworld
        {
            return Err("The stationary fixture is not enabled for this world.");
        }
        let world = self.worlds[dimension as usize]
            .as_mut()
            .ok_or("Missing fixture world.")?;
        world.validate_spawn_landing(feet)?;
        let region_id = world
            .regions
            .owner_of(SectionPos::of(feet.chunk()))
            .ok_or("Missing fixture section owner.")?;
        if world
            .regions
            .iter()
            .any(|(_, region)| region.has_regional_fixture())
        {
            return Err("A stationary regional fixture already exists.");
        }
        let id = self.next_entity_id;
        if id <= 0 {
            return Err("Entity id space is exhausted.");
        }
        let species = passive_fixture::Species::Chicken;
        let canonical =
            morecore_data::entity_type_by_name(species.name()).ok_or("Passive mob registry unavailable.")?;
        let actor = passive_fixture::PassiveMob::new(id, creator, feet, self.tick, species, canonical);
        world
            .regions
            .get_mut(region_id)
            .ok_or("Missing fixture region.")?
            .admit_passive_actor(actor)
            .map_err(|_| "The stationary fixture section could not be pinned.")?;
        self.next_entity_id = id.checked_add(1).unwrap_or(0);
        Ok(id)
    }

    fn admit_live_stationary_regional_fixture(
        &mut self,
        creator: PlayerId,
        feet: BlockPos,
    ) -> Result<i32, &'static str> {
        let &(dimension, owner) = self.index.get(&creator).ok_or("Missing creator session.")?;
        let world = self.worlds[dimension as usize]
            .as_ref()
            .ok_or("Missing creator world.")?;
        let region = world.regions.get(owner).ok_or("Missing creator region.")?;
        let index = region.player_index(creator).ok_or("Missing creator player.")?;
        let player = &region.players[index];
        if player.removed
            || player.conn.is_closed()
            || player.awaiting_teleport.is_some()
            || player.dimension_switch_pending
            || !player.view.sent.contains(&feet.chunk())
            || world.regions.owner_of(SectionPos::of(feet.chunk())) != Some(owner)
        {
            return Err("Creator does not have a live view of that section.");
        }
        self.admit_stationary_regional_fixture(creator, dimension, feet)
    }

    // Internal request boundary for the owned socket canary, not a game command.
    #[cfg(test)]
    fn request_regional_fixture_step(
        &mut self,
        creator: PlayerId,
        wire: i32,
        from: BlockPos,
        step: passive_fixture::Step,
    ) -> bool {
        if !self.tick_regional_passive_fixtures || self.config.persistent_world || self.config.pregen_only {
            return false;
        }
        self.arm_regional_fixture_step(creator, wire, from, step)
    }

    fn arm_regional_fixture_step(
        &mut self,
        creator: PlayerId,
        wire: i32,
        from: BlockPos,
        step: passive_fixture::Step,
    ) -> bool {
        let Some(&(Dimension::Overworld, owner)) = self.index.get(&creator) else {
            return false;
        };
        let Some(world) = &mut self.worlds[Dimension::Overworld as usize] else {
            return false;
        };
        let Some(region) = world.regions.get_mut(owner) else {
            return false;
        };
        if !region.regional_actor_at(wire, creator, from) {
            return false;
        }
        let to = step.destination(from);
        if !Self::regional_fixture_step_scope(region, creator, from, to) {
            return false;
        }
        let Some(due) = self.tick.checked_add(1) else {
            return false;
        };
        region.try_arm_regional_step(wire, creator, from, step, due)
    }

    fn regional_fixture_step_scope(region: &Region, creator: PlayerId, from: BlockPos, to: BlockPos) -> bool {
        region.sections.owns(SectionPos::of(from.chunk()))
            && region.sections.owns(SectionPos::of(to.chunk()))
            && region.player_index(creator).is_some_and(|index| {
                let player = &region.players[index];
                !player.removed
                    && !player.conn.is_closed()
                    && player.awaiting_teleport.is_none()
                    && !player.dimension_switch_pending
                    && player.view.sent.contains(&from.chunk())
                    && player.view.sent.contains(&to.chunk())
            })
    }

    fn step_test_chicken(&mut self, step: passive_fixture::Step) -> Result<BlockPos, &'static str> {
        let entity = self.passive_chicken.first().ok_or("No passive chicken exists.")?;
        let to = self.check_chicken_step(entity, step, false)?;
        let mut entity = self
            .passive_chicken
            .take_first()
            .expect("checked passive chicken");
        entity.commit_step(to, step, self.tick);
        self.sync_chicken(&mut entity, true, passive_fixture::ViewUpdate::Step);
        assert!(
            self.passive_chicken.restore(entity).is_ok(),
            "checked passive actor lease"
        );
        Ok(to)
    }

    fn set_test_chicken_wandering(&mut self, mode: &str) -> Result<(), &'static str> {
        let entity = self
            .passive_chicken
            .first_mut()
            .ok_or("No passive chicken exists.")?;
        if entity.expired(self.tick) {
            return Err("The passive chicken has expired.");
        }
        entity.set_wandering(mode != "off", self.tick);
        entity.set_wander_avoidance(mode == "avoid");
        entity.set_wander_climbing(mode == "climb");
        entity.set_wander_following(matches!(mode, "follow" | "navigate" | "lure" | "tether"));
        entity.set_wander_navigating(matches!(mode, "navigate" | "lure" | "tether"), self.tick);
        entity.set_wander_lure(mode == "lure");
        entity.set_tether(mode == "tether");
        Ok(())
    }

    fn set_test_chicken_glowing(&mut self, glowing: bool) -> Result<(), &'static str> {
        let mut entity = self
            .passive_chicken
            .take_first()
            .ok_or("No passive chicken exists.")?;
        let result = if entity.expired(self.tick) {
            Err("The passive chicken has expired.")
        } else {
            if entity.set_glowing(glowing) {
                self.sync_chicken(&mut entity, true, passive_fixture::ViewUpdate::Glow);
            }
            Ok(())
        };
        assert!(
            self.passive_chicken.restore(entity).is_ok(),
            "checked passive actor lease"
        );
        result
    }

    fn set_test_chicken_pecking(&mut self, enabled: bool) -> Result<(), &'static str> {
        let entity = self
            .passive_chicken
            .first_mut()
            .ok_or("No passive chicken exists.")?;
        if !entity.species.supports_chicken_interactions() {
            return Err("This action requires a chicken fixture.");
        }
        if entity.expired(self.tick) {
            return Err("The passive chicken has expired.");
        }
        entity.set_pecking(enabled, self.tick);
        Ok(())
    }

    fn check_chicken_step(
        &self,
        entity: &passive_fixture::PassiveMob,
        step: passive_fixture::Step,
        autonomously: bool,
    ) -> Result<BlockPos, &'static str> {
        let (from, to) = entity.plan_step(step, self.tick)?;
        let world = self.worlds[Dimension::Overworld as usize]
            .as_ref()
            .expect("passive chicken admitted in Overworld");
        let from_owner = world.regions.owner_of(SectionPos::of(from.chunk()));
        let to_owner = world.regions.owner_of(SectionPos::of(to.chunk()));
        if from_owner.is_none() || from_owner != to_owner {
            return Err("The passive chicken can only step inside one loaded region.");
        }
        world.validate_spawn_landing(from)?;
        let landing = world.validate_spawn_landing(to);
        if landing.is_ok() {
            return Ok(to);
        }
        if let Some(down) = entity.wander_step_down(to).filter(|_| autonomously) {
            // The lower landing's head cell is the original horizontal target,
            // so this checks clearance along the downward step as well.
            world.validate_spawn_landing(down)?;
            return Ok(down);
        }
        let Some(up) = entity.wander_step_up(to).filter(|_| autonomously) else {
            return landing.map(|()| to);
        };
        let clear_overhead = from_owner
            .and_then(|owner| world.regions.get(owner))
            .and_then(|region| {
                region
                    .chunks
                    .loaded_terrain_block(BlockPos::new(from.x, from.y + 2, from.z))
            })
            == Some(morecore_data::BlockState::AIR);
        if !clear_overhead {
            return Err("The passive chicken needs clear overhead for an elevated step.");
        }
        world.validate_spawn_landing(up)?;
        Ok(up)
    }

    fn set_test_chicken_sparring(&mut self, enabled: bool, flee: bool) -> Result<(), &'static str> {
        let entity = self
            .passive_chicken
            .first_mut()
            .ok_or("No passive chicken exists.")?;
        if !entity.species.supports_chicken_interactions() {
            return Err("This action requires a chicken fixture.");
        }
        if entity.expired(self.tick) {
            return Err("The passive chicken has expired.");
        }
        entity.set_sparring(enabled);
        entity.set_flee_when_hurt(flee);
        Ok(())
    }

    fn milk_test_cow(&mut self, actor: PlayerId, target: i32) {
        if !self.config.cow_milking_enabled() {
            return;
        }
        let Some(&(Dimension::Overworld, owner)) = self.index.get(&actor) else {
            return;
        };
        let Some(cow) = self
            .passive_chicken
            .get_mut(target)
            .filter(|entity| entity.species == passive_fixture::Species::Cow && entity.creator() == actor)
        else {
            return;
        };
        let Some(world) = &self.worlds[Dimension::Overworld as usize] else {
            return;
        };
        let chunk = cow.feet().chunk();
        let Some(region) = world.regions.get(owner) else {
            return;
        };
        let Some(index) = region.player_index(actor) else {
            return;
        };
        let player = &region.players[index];
        if world.regions.owner_of(SectionPos::of(chunk)) != Some(owner)
            || player.removed
            || player.conn.is_closed()
            || !player.vitals.is_alive()
            || player.game_mode != morecore_types::GameMode::Survival
            || player.op_level < 3
            || self.net.access.operator_level(player.profile.uuid) < 3
            || !player.address.to_canonical().is_loopback()
            || player.awaiting_teleport.is_some()
            || player.dimension_switch_pending
            || player.inventory.cursor().is_some()
            || player.open_chest.is_some()
            || player.open_workbench.is_some()
            || !player.view.sent.contains(&chunk)
        {
            return;
        }
        let Some(plan) = player.inventory.plan_cow_milking() else {
            return;
        };
        let [x, y, z] = player.pos;
        let eyes = [x, y + interact::eye_height(player), z];
        let now = self.tick;
        if !cow.begin_contact(actor, eyes, now)
            || !melee::clear_cow_contact(eyes, player.yaw, player.pitch, cow.position(), |pos| {
                player.view.sent.contains(&pos.chunk())
                    && region.may_use(pos.chunk())
                    && region
                        .chunks
                        .loaded_terrain_block(pos)
                        .is_some_and(morecore_data::BlockState::is_air)
            })
        {
            return;
        }
        let player = self.player_mut(actor);
        if player.inventory.commit_cow_milking(plan) {
            player.last_activity = Instant::now();
            self.passive_chicken
                .get_mut(target)
                .expect("validated cow")
                .mark_milked(now);
        }
    }

    fn touch_test_chicken(&mut self, actor: PlayerId, target: i32, attack: bool) {
        let Some(&(Dimension::Overworld, owner)) = self.index.get(&actor) else {
            return;
        };
        let Some(entity) = self
            .passive_chicken
            .get_mut(target)
            .filter(|entity| entity.species.supports_chicken_interactions())
        else {
            return;
        };
        let world = self.worlds[Dimension::Overworld as usize]
            .as_ref()
            .expect("indexed world");
        let target_chunk = entity.feet().chunk();
        if world.regions.owner_of(SectionPos::of(target_chunk)) != Some(owner) {
            return;
        }
        let Some(region) = world.regions.get(owner) else {
            return;
        };
        let Some(index) = region.player_index(actor) else {
            return;
        };
        let p = &region.players[index];
        if p.removed
            || p.conn.is_closed()
            || !p.vitals.is_alive()
            || p.game_mode == morecore_types::GameMode::Spectator
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || p.inventory.cursor().is_some()
            || !p.view.sent.contains(&target_chunk)
        {
            return;
        }
        if attack
            && (p.op_level < 3
                || p.game_mode != morecore_types::GameMode::Survival
                || p.open_chest.is_some()
                || p.open_workbench.is_some()
                || p.inventory.main_hand().is_some()
                || !entity.may_take_spar_hit(actor, self.tick))
        {
            return;
        }
        let heal = self.config.spar_chicken_heal_enabled()
            && p.address.to_canonical().is_loopback()
            && self.net.access.operator_level(p.profile.uuid) >= 3
            && entity.is_sparring();
        let seeds = if p.inventory.main_hand().is_none() {
            None
        } else {
            if p.op_level < 3
                || p.game_mode != morecore_types::GameMode::Survival
                || p.open_chest.is_some()
                || p.open_workbench.is_some()
                || if heal {
                    !entity.may_heal_spar_chicken(actor, self.tick)
                } else {
                    !entity.may_feed(actor)
                }
            {
                return;
            }
            let Some(seeds) = p.inventory.plan_chicken_feed() else {
                return;
            };
            Some(seeds)
        };
        let [x, y, z] = p.pos;
        let eyes = [x, y + interact::eye_height(p), z];
        if !entity.begin_contact(actor, eyes, self.tick) {
            return;
        }
        if !melee::clear_chicken_contact(eyes, p.yaw, p.pitch, entity.position(), |pos| {
            p.view.sent.contains(&pos.chunk())
                && region.may_use(pos.chunk())
                && region
                    .chunks
                    .loaded_terrain_block(pos)
                    .is_some_and(morecore_data::BlockState::is_air)
        }) {
            return;
        }
        if attack {
            let Some(exhausted) = entity.commit_spar_hit(actor, self.tick) else {
                return;
            };
            entity.schedule_spar_panic(eyes, self.tick);
            self.player_mut(actor).last_activity = Instant::now();
            let mut entity = self
                .passive_chicken
                .take_first()
                .expect("validated passive target");
            self.sync_chicken(&mut entity, true, passive_fixture::ViewUpdate::Hurt);
            if exhausted {
                self.retire_test_passive(&mut entity);
            } else {
                assert!(
                    self.passive_chicken.restore(entity).is_ok(),
                    "checked passive actor lease"
                );
            }
            return;
        }
        let egg = self.config.chicken_egg_enabled()
            && p.address.to_canonical().is_loopback()
            && self.net.access.operator_level(p.profile.uuid) >= 3;
        let update = if let Some(seeds) = seeds {
            if !self.player_mut(actor).inventory.commit_chicken_feed(seeds) {
                return;
            }
            let chicken = self
                .passive_chicken
                .first_mut()
                .expect("validated passive target");
            if heal {
                chicken.heal_spar_chicken(eyes, self.tick)
            } else {
                let update = chicken.mark_fed(eyes, self.tick);
                if egg {
                    chicken.schedule_feed_egg(self.tick);
                }
                update
            }
        } else {
            if !entity.face_actor(eyes, self.tick) {
                return;
            }
            passive_fixture::ViewUpdate::Look
        };
        self.player_mut(actor).last_activity = Instant::now();
        let mut entity = self
            .passive_chicken
            .take_first()
            .expect("validated passive target");
        self.sync_chicken(&mut entity, true, update);
        assert!(
            self.passive_chicken.restore(entity).is_ok(),
            "checked passive actor lease"
        );
    }

    pub(super) fn remove_test_chicken(&mut self) -> bool {
        let Some(mut entity) = self.passive_chicken.take_first() else {
            return false;
        };
        self.retire_test_passive(&mut entity);
        true
    }

    fn retire_test_passive(&mut self, entity: &mut passive_fixture::PassiveMob) {
        if !self.passive_chicken.retire_taken(entity) {
            return;
        }
        self.net.set_passive_target(None);
        if let Some(world) = &mut self.worlds[Dimension::Overworld as usize] {
            Self::deliver_passive_retirement(world, entity.take_retirement());
        }
    }

    fn deliver_passive_retirement(world: &mut WorldRuntime, mut retired: passive_fixture::PassiveRetirement) {
        for player in world
            .regions
            .iter_mut()
            .flat_map(|(_, region)| region.players.iter_mut())
        {
            if let Some(id) = retired.take_for(player.id).filter(|_| !player.conn.is_closed()) {
                player.conn.send_remove_entity(id);
            }
        }
    }

    fn sync_chicken(
        &mut self,
        entity: &mut passive_fixture::PassiveMob,
        active: bool,
        update: passive_fixture::ViewUpdate,
    ) {
        let Some(world) = &mut self.worlds[Dimension::Overworld as usize] else {
            return;
        };
        for player in world
            .regions
            .iter_mut()
            .flat_map(|(_, region)| region.players.iter_mut())
        {
            entity.sync(player, active, update);
        }
    }

    fn deliver_local_chicken_egg(&mut self, entity: &passive_fixture::PassiveMob) {
        if !self.config.chicken_egg_enabled() {
            return;
        }
        let owner = entity.creator();
        let Some(&(Dimension::Overworld, region_id)) = self.index.get(&owner) else {
            return;
        };
        let Some(world) = &self.worlds[Dimension::Overworld as usize] else {
            return;
        };
        let feet = entity.feet();
        let chunk = feet.chunk();
        let Some(region) = world.regions.get(region_id) else {
            return;
        };
        let p = self.player(owner);
        if world.regions.owner_of(SectionPos::of(chunk)) != Some(region_id)
            || !region.may_use(chunk)
            || !region.chunks.is_loaded(chunk)
            || !p.view.sent.contains(&chunk)
            || p.removed
            || p.conn.is_closed()
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || !p.vitals.is_alive()
            || p.game_mode != morecore_types::GameMode::Survival
            || p.op_level < 3
            || self.net.access.operator_level(p.profile.uuid) < 3
            || !p.address.to_canonical().is_loopback()
            || p.inventory.cursor().is_some()
            || p.open_chest.is_some()
            || p.open_workbench.is_some()
        {
            return;
        }
        let Some(item) = morecore_data::item_by_name("egg") else {
            return;
        };
        // Bounded local prototype: the owner gets the exact egg directly, not a world drop.
        // The consumed actor receipt is never retried, including when inventory is full.
        let egg = morecore_protocol::packets::play::ItemStack::new(item, 1);
        let _ = self.player_mut(owner).inventory.insert_plain_exact(egg);
    }

    fn refresh_test_chicken(&mut self) {
        let Some(mut entity) = self.passive_chicken.take_first() else {
            return;
        };
        // The lifetime cap belongs to a connection, not a username. Retire the
        // fixture before considering movement if its owner disconnected.
        let owner = entity.creator();
        let active = !entity.expired(self.tick)
            && self.index.contains_key(&owner)
            && !self.player(owner).removed
            && !self.player(owner).conn.is_closed();
        if entity.take_due_egg(self.tick) && active {
            self.deliver_local_chicken_egg(&entity);
        }
        if active && entity.has_detour() {
            let player = self.player(owner);
            let owner_ready = self.index[&owner].0 == Dimension::Overworld
                && player.awaiting_teleport.is_none()
                && !player.dimension_switch_pending
                && player.vitals.is_alive()
                && player.game_mode != morecore_types::GameMode::Spectator
                && player.view.sent.contains(&entity.feet().chunk());
            entity.observe_detour_owner(owner_ready.then_some(player.pos));
        }
        let panicking = active && entity.has_panic();
        let movement = if panicking {
            entity.clear_detour();
            entity
                .due_panic_candidates(self.tick)
                .into_iter()
                .flatten()
                .find_map(|step| {
                    self.check_chicken_step(&entity, step, false)
                        .ok()
                        .map(|to| (to, step))
                })
        } else if active {
            entity.due_wander_step(self.tick).and_then(|preferred| {
                let step_to = |entity: &passive_fixture::PassiveMob, step| {
                    self.check_chicken_step(entity, step, true)
                        .ok()
                        .map(|to| (to, step))
                };
                let return_home = |entity: &mut passive_fixture::PassiveMob| {
                    entity.lost_owner_return().into_iter().flatten().find_map(|step| {
                        self.check_chicken_step(entity, step, false)
                            .ok()
                            .map(|to| (to, step))
                    })
                };
                if entity.follows_owner() {
                    let player = self.player(owner);
                    if self.index[&owner].0 != Dimension::Overworld
                        || player.awaiting_teleport.is_some()
                        || player.dimension_switch_pending
                        || !player.vitals.is_alive()
                        || player.game_mode == morecore_types::GameMode::Spectator
                        || !player.view.sent.contains(&entity.feet().chunk())
                        || !entity.local_follow_target(player.pos)
                    {
                        entity.clear_detour();
                        entity.observe_navigation_attempt(self.tick, false);
                        return return_home(&mut entity);
                    }
                    if !entity.permits_follow_item(|| {
                        player.inventory.main_hand().and_then(|item| {
                            morecore_data::ITEMS
                                .get(usize::from(item.item))
                                .map(|entry| entry.name)
                        })
                    }) {
                        entity.clear_detour();
                        entity.observe_navigation_attempt(self.tick, false);
                        return None;
                    }
                    let candidates = entity.follow_candidates(player.pos);
                    if !entity.has_detour() && candidates.iter().all(Option::is_none) {
                        entity.clear_detour();
                        entity.observe_navigation_attempt(self.tick, false);
                        return None;
                    }
                    let next = if entity.is_navigating() {
                        let world = self.worlds[Dimension::Overworld as usize].as_ref()?;
                        let goal = ChunkPos::from_block_coords(player.pos[0], player.pos[2]);
                        let region_at = |chunk| world.regions.owner_of(SectionPos::of(chunk));
                        let Some(scope) = passive_fixture::NavigationScope::admit(
                            region_at(entity.feet().chunk()),
                            region_at(goal),
                            player.view.sent.contains(&goal),
                        ) else {
                            entity.clear_detour();
                            entity.observe_navigation_attempt(self.tick, false);
                            return return_home(&mut entity);
                        };
                        let permits = |pos: BlockPos| {
                            let chunk = pos.chunk();
                            scope.permits(region_at(chunk), player.view.sent.contains(&chunk))
                        };
                        let valid = |pos| permits(pos) && world.validate_spawn_landing(pos).is_ok();
                        if let Some(step) = entity.continue_detour(player.pos, self.tick, valid) {
                            step_to(&entity, step)
                        } else {
                            candidates
                                .into_iter()
                                .flatten()
                                .filter(|&step| permits(step.destination(entity.feet())))
                                .find_map(|step| step_to(&entity, step))
                                .or_else(|| {
                                    entity
                                        .follow_detour(player.pos, self.tick, valid)
                                        .and_then(|step| step_to(&entity, step))
                                })
                        }
                    } else {
                        candidates
                            .into_iter()
                            .flatten()
                            .find_map(|step| step_to(&entity, step))
                    };
                    if next.is_some() {
                        entity.mark_owner_step();
                    } else {
                        entity.clear_detour();
                    }
                    entity.observe_navigation_attempt(
                        self.tick,
                        next.is_none() && candidates.iter().any(Option::is_some),
                    );
                    next
                } else {
                    entity
                        .wander_candidates(preferred)
                        .find_map(|step| step_to(&entity, step))
                }
            })
        } else {
            None
        };
        if let Some((to, step)) = movement {
            entity.commit_step(to, step, self.tick);
        }
        let update = if movement.is_some() {
            passive_fixture::ViewUpdate::Step
        } else if active && !panicking && entity.poll_peck(self.tick) {
            passive_fixture::ViewUpdate::Look
        } else {
            passive_fixture::ViewUpdate::Unchanged
        };
        if active {
            self.sync_chicken(&mut entity, true, update);
            assert!(
                self.passive_chicken.restore(entity).is_ok(),
                "checked passive actor lease"
            );
        } else {
            self.retire_test_passive(&mut entity);
        }
    }

    pub fn players(&self) -> impl Iterator<Item = &Player> {
        self.worlds
            .iter()
            .flatten()
            .flat_map(|w| w.regions.iter())
            .flat_map(|(_, r)| r.players.iter())
            .filter(|p| !p.removed)
    }

    pub fn dimension_of(&self, id: PlayerId) -> Dimension {
        self.index[&id].0
    }

    pub fn world_for(&self, dimension: Dimension) -> &WorldInfo {
        &self.worlds[dimension as usize]
            .as_ref()
            .expect("enabled world")
            .info
    }

    pub(super) fn world_seed(&self, dimension: Dimension) -> Option<i64> {
        self.worlds[dimension as usize].as_ref()?.info.seed
    }

    pub(super) fn world_names(&self) -> Vec<&'static str> {
        self.worlds
            .iter()
            .flatten()
            .map(|world| world.info.name)
            .collect()
    }

    pub fn player(&self, id: PlayerId) -> &Player {
        let (dim, region) = self.index[&id];
        let r = self.worlds[dim as usize]
            .as_ref()
            .expect("indexed world")
            .regions
            .get(region)
            .expect("indexed region exists");
        &r.players[r.player_index(id).expect("indexed player exists")]
    }

    pub fn player_mut(&mut self, id: PlayerId) -> &mut Player {
        let (dim, region) = self.index[&id];
        let r = self.worlds[dim as usize]
            .as_mut()
            .expect("indexed world")
            .regions
            .get_mut(region)
            .expect("indexed region exists");
        let i = r.player_index(id).expect("indexed player exists");
        &mut r.players[i]
    }

    pub fn find_player(&self, name: &str) -> Option<PlayerId> {
        self.players()
            .find(|p| p.profile.name.eq_ignore_ascii_case(name))
            .map(|p| p.id)
    }

    pub fn chunk_stats(&self) -> (usize, usize) {
        self.worlds
            .iter()
            .flatten()
            .flat_map(|w| w.regions.iter())
            .map(|(_, r)| r.chunk_stats())
            .fold((0, 0), |(n, m), (x, y)| (n + x, m + y))
    }

    pub fn region_stats(&self) -> (usize, usize, f64) {
        let count = self.worlds.iter().flatten().map(|w| w.regions.len()).sum();
        let longest = self
            .worlds
            .iter()
            .flatten()
            .flat_map(|w| w.regions.iter())
            .map(|(_, region)| region.last_tick)
            .max()
            .unwrap_or_default();
        (
            count,
            self.pool.as_ref().map_or(1, |p| p.current_num_threads()),
            longest.as_secs_f64() * 1000.0,
        )
    }

    /// Pools and owned workers actually initialized by the game. This excludes
    /// networking and the access-list worker, which are external to Game.
    fn thread_summary(&self) -> String {
        let mode = if self.config.single_region {
            "single"
        } else {
            "regions"
        };
        let (tick_count, tick_owner) = self
            .pool
            .as_ref()
            .map_or((1, "main"), |pool| (pool.current_num_threads(), "pool"));
        let mut light_workers = 0;
        let mut persistent_worlds = 0;
        for world in self.worlds.iter().flatten() {
            light_workers += world.lighting.worker_count();
            persistent_worlds += usize::from(world.storage.is_some());
        }
        let player_io = usize::from(self.player_io.is_some());
        format!(
            "MoreCore threads: mode {mode}; tick workers: {tick_count} ({tick_owner}, normalized budget {}); lighting workers: {light_workers}; chunk I/O: {persistent_worlds}; level I/O: {persistent_worlds}; player I/O: {player_io}",
            self.config.tick_threads
        )
    }

    /// Instantaneous queue occupancies, not rates. Read in the coordinator
    /// without probing terrain; outbound counters can drain concurrently.
    fn queue_summary(&self) -> String {
        let mut pending = 0usize;
        let mut unacked = 0u64;
        let mut inbox = 0usize;
        let mut outbound = 0usize;
        let mut players = 0usize;
        for player in self.players() {
            let (chunks, acks) = player.view.queue_depth();
            pending += chunks;
            unacked += u64::from(acks);
            inbox += player.inbox.len();
            outbound = outbound.saturating_add(player.conn.queued());
            players += 1;
        }
        let (mut light_queued, mut light_in_flight) = (0usize, 0usize);
        let (mut disk_admitted, mut disk_capacity) = (0usize, 0usize);
        for world in self.worlds.iter().flatten() {
            let (queued, in_flight) = world.lighting.queue_depth();
            light_queued += queued;
            light_in_flight += in_flight;
            if let Some((chunks, _)) = &world.storage {
                let (admitted, capacity) = chunks.admitted_depth();
                disk_admitted += admitted;
                disk_capacity += capacity;
            }
        }
        let events = self.events.len();
        format!(
            "MoreCore queues: {players} players; chunk views pending: {pending}, batches awaiting acknowledgement: {unacked}; lighting queued: {light_queued}, in flight: {light_in_flight}; ingress events: {events}, player inbox packets: {inbox}; outbound bytes: {outbound}; chunk I/O admitted: {disk_admitted}/{disk_capacity}"
        )
    }

    /// Summary of resident dimensions; does not load or inspect individual chunks.
    fn region_summary(&self) -> impl Iterator<Item = (Dimension, usize, f64)> + '_ {
        self.worlds.iter().flatten().map(|world| {
            let longest = world
                .regions
                .iter()
                .map(|(_, region)| region.last_tick)
                .max()
                .unwrap_or_default();
            (
                world.info.dimension,
                world.regions.len(),
                longest.as_secs_f64() * 1000.0,
            )
        })
    }

    /// Rebuild mappings only for regions changed by this boundary. Region IDs are world-local.
    fn resolve_regions(&mut self) {
        let start = self.timing_ownership.as_ref().map(|_| Instant::now());
        for world in self.worlds.iter_mut().flatten() {
            let changed = if let Some(timing) = &mut self.timing_ownership {
                world.regions.resolve_timed(self.tick, Some(&mut timing.resolver))
            } else {
                world.regions.resolve(self.tick)
            };
            let index_start = self.timing_ownership.as_ref().map(|_| Instant::now());
            for id in changed {
                if let Some(region) = world.regions.get(id) {
                    for p in &region.players {
                        self.index.insert(p.id, (world.info.dimension, id));
                    }
                }
            }
            if let (Some(timing), Some(index_start)) = (&mut self.timing_ownership, index_start) {
                timing.index += index_start.elapsed();
            }
        }
        if let (Some(timing), Some(start)) = (&mut self.timing_ownership, start) {
            timing.calls = timing.calls.saturating_add(1);
            timing.total += start.elapsed();
        }
    }

    pub(super) fn set_overworld_spawn(
        &mut self,
        pos: BlockPos,
        yaw: Option<f32>,
        pitch: Option<f32>,
    ) -> Result<bool, &'static str> {
        if self.config.pregen_only {
            return Err("Changing the world spawn is unavailable in pregen-only mode.");
        }
        if (yaw.is_some() || pitch.is_some()) && self.config.persistent_world {
            return Err("Changing the world spawn angle requires a volatile world.");
        }
        let world = self.worlds[Dimension::Overworld as usize]
            .as_mut()
            .ok_or("The Overworld is not available.")?;
        world.validate_spawn_landing(pos)?;
        let yaw = yaw.unwrap_or(world.info.spawn_rotation[0]);
        let pitch = pitch.unwrap_or(world.info.spawn_rotation[1]);
        if world.info.spawn == pos && world.info.spawn_rotation == [yaw, pitch] {
            return Ok(false);
        }

        world.info.spawn = pos;
        world.info.spawn_rotation = [yaw, pitch];
        let packet = morecore_protocol::packets::play::SetDefaultSpawnPosition {
            dimension: world.info.name,
            pos,
            yaw,
            pitch,
        };
        let mut frames = Frames::new(&packet, self.encoder);
        for player in world
            .regions
            .iter_mut()
            .flat_map(|(_, region)| region.players.iter_mut())
            .filter(|player| !player.removed)
        {
            if let Some(frame) = frames.get(player.version) {
                player.conn.send_frame(frame);
            }
        }
        Ok(true)
    }

    pub(super) fn set_personal_spawn(
        &mut self,
        player: PlayerId,
        pos: BlockPos,
        rotation: [f32; 2],
    ) -> Result<(), &'static str> {
        if self.config.persistent_world || self.config.pregen_only || !self.config.experimental_death {
            return Err("Personal spawn requires enabled experimental death in a volatile world.");
        }
        let Some(&(dimension, _)) = self.index.get(&player) else {
            return Err("Expected one online player or @s.");
        };
        if dimension != Dimension::Overworld {
            return Err("Personal spawn is only available to players in the Overworld.");
        }
        if !self.player(player).vitals.is_alive() || self.player(player).removed {
            return Err("The selected player is not available.");
        }
        let world = self.worlds[dimension as usize].as_ref().expect("indexed world");
        world.validate_spawn_landing(pos)?;
        self.player_mut(player).personal_spawn = Some((pos, rotation));
        Ok(())
    }

    pub(super) fn set_time(&mut self, dimension: Dimension, is_add: bool, value: i64) -> i64 {
        let world = self.worlds[dimension as usize].as_mut().expect("enabled world");
        world.info.set_day_time_command(is_add, value);
        Self::send_time(world, self.encoder, self.advance_day_time);
        world.info.day_time
    }

    fn set_day_time_advancing(&mut self, advancing: bool) {
        if self.advance_day_time != advancing {
            self.advance_day_time = advancing;
            for world in self.worlds.iter_mut().flatten() {
                Self::send_time(world, self.encoder, advancing);
            }
        }
    }

    fn send_time(world: &mut WorldRuntime, encoder: FrameEncoder, ticking: bool) {
        let packet = UpdateTime {
            world_age: world.info.age,
            time_of_day: world.info.day_time,
            ticking,
        };
        let mut frames = Frames::new(&packet, encoder);
        for p in world
            .regions
            .iter_mut()
            .flat_map(|(_, r)| r.players.iter_mut())
            .filter(|p| !p.removed)
        {
            if let Some(frame) = frames.get(p.version) {
                p.conn.send_frame(frame);
            }
        }
    }

    pub(super) fn pregen_start(
        &mut self,
        dimension: Dimension,
        radius: u32,
        center: Option<morecore_types::ChunkPos>,
    ) -> Result<String, String> {
        if self.config.pregen_only {
            return Err("Pregen is disabled in pregen-only worlds; import more terrain offline.".to_owned());
        }
        let world = self.worlds[dimension as usize].as_mut().expect("enabled world");
        let Some((chunks, _)) = &mut world.storage else {
            return Err("Pregen requires world.persistent = true.".to_owned());
        };
        chunks
            .pregen
            .start(center.unwrap_or_else(|| world.info.spawn.chunk()), radius)
    }

    pub(super) fn pregen_audit(
        &mut self,
        dimension: Dimension,
        radius: u32,
        center: Option<morecore_types::ChunkPos>,
    ) -> Result<String, String> {
        let world = self.worlds[dimension as usize].as_mut().expect("enabled world");
        let Some((chunks, _)) = &mut world.storage else {
            return Err("Pregen audit requires world.persistent = true.".to_owned());
        };
        chunks
            .pregen
            .start_audit(center.unwrap_or_else(|| world.info.spawn.chunk()), radius)
    }

    pub(super) fn pregen_status(&self, dimension: Dimension) -> String {
        self.worlds[dimension as usize]
            .as_ref()
            .expect("enabled world")
            .storage
            .as_ref()
            .map_or_else(
                || "Pregen requires world.persistent = true.".to_owned(),
                |(chunks, _)| chunks.pregen.status(),
            )
    }

    pub(super) fn pregen_cancel(&mut self, dimension: Dimension) -> String {
        self.worlds[dimension as usize]
            .as_mut()
            .expect("enabled world")
            .storage
            .as_mut()
            .map_or_else(
                || "Pregen requires world.persistent = true.".to_owned(),
                |(chunks, _)| chunks.pregen.cancel(),
            )
    }

    #[cfg(test)]
    fn arm_owned_forced_residency(&mut self, pos: ChunkPos) -> std::io::Result<bool> {
        if !self.config.bind.ip().is_loopback()
            || self.config.proxy != crate::config::ProxyMode::None
            || self.config.proxy_protocol.is_some()
            || !self.config.persistent_world
            || self.config.pregen_only
            || self.config.multiworld
        {
            return Ok(false);
        }
        let world = self.worlds[Dimension::Overworld as usize]
            .as_mut()
            .expect("Overworld");
        if world.owned_forced_residency.is_some() {
            return Ok(false);
        }
        let Some((_, level)) = &mut world.storage else {
            return Ok(false);
        };
        let Some(ticket) = level.try_forced_chunks(level_io::ForcedChunksRequest::Replace(vec![pos]))? else {
            return Ok(false);
        };
        world.owned_forced_residency = Some(OwnedForcedResidency::Registry(
            pos,
            ticket,
            self.tick.saturating_add(OWNED_REGISTRY_WAIT_TICKS),
        ));
        Ok(true)
    }

    #[cfg(test)]
    fn withdraw_owned_forced_residency(&mut self) -> std::io::Result<bool> {
        use OwnedForcedResidency::*;
        let world = self.worlds[Dimension::Overworld as usize]
            .as_mut()
            .expect("Overworld");
        let Some(Resident(read) | WithdrawalRefused(read)) = world.owned_forced_residency else {
            return Ok(false);
        };
        let Some((_, level)) = &mut world.storage else {
            return Ok(false);
        };
        let Some(ticket) = level.try_forced_chunks(level_io::ForcedChunksRequest::Replace(vec![]))? else {
            return Ok(false);
        };
        world.owned_forced_residency = Some(Withdrawing(read, ticket));
        Ok(true)
    }

    fn tick_once(&mut self, mut timing: Option<&mut TickTiming>) {
        self.tick += 1;
        #[cfg(test)]
        if self
            .owned_teleport_ingress
            .is_some_and(|grant| self.tick > grant.consume_tick)
        {
            self.owned_teleport_ingress = None;
        }
        if self.config.experimental_weather && self.weather.expire(self.tick) {
            self.send_overworld_weather();
        }
        self.portal_build_available = true;
        if self.live_chest.reservation.is_some() {
            self.advance_live_chest();
            return;
        }
        for ready in std::mem::take(&mut self.live_chest.ready) {
            self.complete_login(ready);
            if self.stopping {
                return;
            }
        }
        if !self.live_chest.tasks.is_empty() {
            let tasks = std::mem::take(&mut self.live_chest.tasks);
            self.process_global_tasks(tasks);
            if self.stopping || self.live_chest.reservation.is_some() {
                return;
            }
        }
        TickTiming::advance(&mut timing, TickPhase::Dequeue);
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                GameEvent::Join(req) => self.join(*req),
                GameEvent::Packet(id, mut packet) => {
                    if self.index.contains_key(&id) {
                        packet.mark_admitted();
                        self.player_mut(id).inbox.push_back(packet);
                    }
                }
                #[cfg(test)]
                GameEvent::OwnedTeleport {
                    requester,
                    subject,
                    destination,
                } => {
                    self.handle_owned_teleport_ingress(requester, subject, destination);
                }
                GameEvent::Left(id, reason) => self.remove_player(id, &reason, None),
                GameEvent::Console(line) => commands::run(self, commands::Source::Console, &line),
                GameEvent::PinnedVaultInfo(source, response) => {
                    commands::pinned_vault_reply(self, source, response)
                }
                GameEvent::OwnedJavaPong(epoch, ticket, success) => {
                    self.complete_owned_java_ping(&epoch, ticket, success);
                }
                GameEvent::Access(result) => self.access_changed(*result),
                GameEvent::Shutdown => self.stopping = true,
            }
            if self.stopping {
                return;
            }
        }

        self.poll_owned_forced_registry();
        #[cfg(test)]
        self.admit_owned_teleport_fixture();
        TickTiming::advance(&mut timing, TickPhase::PlayerIoAndClock);
        if let Some(io) = &mut self.player_io {
            let ready = match io.advance() {
                Ok(ready) => ready,
                Err(error) => {
                    tracing::error!(%error, "player storage failed; stopping without accepting stale data");
                    self.report_save_all("Save checkpoint failed: player disk writes were not confirmed.");
                    self.storage_error = Some(error);
                    self.stopping = true;
                    return;
                }
            };
            for ready in ready {
                self.complete_login(ready);
            }
        }

        self.advance_restore_joins();

        for world in self.worlds.iter_mut().flatten() {
            world.info.age = world.info.age.saturating_add(1);
            if self.advance_day_time {
                world.info.day_time = world.info.day_time.saturating_add(1);
            }
            if self.tick % 20 == 0 && world.regions.len() > 0 {
                Self::send_time(world, self.encoder, self.advance_day_time);
            }
        }
        TickTiming::advance(&mut timing, TickPhase::OwnershipBefore);
        self.resolve_regions();
        TickTiming::advance(&mut timing, TickPhase::PrepareTerrain);
        for world in self.worlds.iter_mut().flatten() {
            #[cfg(test)]
            world.advance_owned_forced_residency(self.tick);
            if let Some((chunks, _)) = &mut world.storage {
                if let Err(error) = chunks.before_tick(
                    &mut world.regions,
                    &world.info,
                    world.info.default_biome(),
                    self.tick,
                ) {
                    tracing::error!(%error, dimension = world.info.name, "world storage failed; stopping without replacing unreadable terrain");
                    self.report_save_all("Save checkpoint failed: terrain disk writes were not confirmed.");
                    self.storage_error = Some(error);
                    self.stopping = true;
                    return;
                }
            }
        }
        TickTiming::advance(&mut timing, TickPhase::Regions);
        let (config, tick, encoder, has_ops) = (
            &self.config,
            self.tick,
            self.encoder,
            self.net.access.has_operators(),
        );
        let difficulty = self.difficulty;
        let passive_target = self.passive_chicken.first().map(|entity| entity.id);
        #[cfg(test)]
        let inject_region_tick_fault = self.inject_region_tick_fault;
        let teams = &self.teams;
        let tick_world = |world: &mut WorldRuntime, parallel| {
            let passive_target = if world.info.dimension == Dimension::Overworld {
                passive_target
            } else {
                None
            };
            let ctx = Shared {
                config,
                world: &world.info,
                tick,
                encoder,
                has_ops,
                ground_drop_id: None,
            };
            let use_parallel = parallel && world.regions.len() > 1;
            region_tick_fault::tick_regions(
                world.regions.slots_mut(),
                world.info.dimension,
                tick,
                use_parallel,
                |r| {
                    #[cfg(test)]
                    if let Some(inject) = inject_region_tick_fault {
                        inject(r, &ctx);
                    }
                    r.tick(&ctx, difficulty, passive_target, Some(teams));
                },
            )
        };
        // One active region still bypasses Rayon. Multiple worlds share, not multiply, the tick pool.
        let active_regions: usize = self
            .worlds
            .iter()
            .flatten()
            .map(|world| world.regions.len())
            .sum();
        let faults: Vec<_> = if let Some(pool) = self.pool.as_ref().filter(|_| active_regions > 1) {
            pool.install(|| {
                self.worlds
                    .par_iter_mut()
                    .flatten()
                    .flat_map_iter(|w| tick_world(w, true))
                    .collect()
            })
        } else {
            self.worlds
                .iter_mut()
                .flatten()
                .flat_map(|w| tick_world(w, false))
                .collect()
        };
        if !faults.is_empty() {
            self.region_tick_faults = faults;
            self.stopping = true;
            return;
        }

        TickTiming::advance(&mut timing, TickPhase::CollectTasks);
        if let Some(trace) = &mut timing {
            trace.regions = active_regions;
            for world in self.worlds.iter().flatten() {
                for (_, region) in world.regions.iter() {
                    trace.region_max = trace.region_max.max(region.last_tick);
                    trace.region_sum += region.last_tick;
                }
            }
        }
        let tasks: VecDeque<_> = self
            .worlds
            .iter_mut()
            .flatten()
            .flat_map(|w| w.regions.iter_mut())
            .flat_map(|(_, r)| r.tasks.drain(..))
            .collect();
        TickTiming::advance(&mut timing, TickPhase::GlobalTasks);
        if let Some(trace) = &mut timing {
            trace.global_tasks = tasks.len();
        }
        self.process_global_tasks(tasks);
        if self.stopping || self.live_chest.reservation.is_some() {
            return;
        }
        TickTiming::advance(&mut timing, TickPhase::OwnershipAfter);
        self.resolve_regions();
        if self.config.gravity_integration {
            self.advance_gravity();
        }
        if self.regional_passive_active() {
            self.advance_regional_passive_fixtures();
        }
        TickTiming::advance(&mut timing, TickPhase::PortalAndLighting);
        self.advance_portal_tickets();
        self.advance_end_gateways();
        self.refresh_test_chicken();
        self.refresh_test_stand();
        self.advance_local_snowball();
        for world in self.worlds.iter_mut().flatten() {
            world.lighting.step(&mut world.regions, self.encoder);
        }

        TickTiming::advance(&mut timing, TickPhase::Checkpoint);
        if let Err(error) = self.checkpoint() {
            tracing::error!(%error, "world checkpoint failed; stopping safely");
            self.report_save_all("Save checkpoint failed: disk writes were not confirmed.");
            self.storage_error = Some(error);
            self.stopping = true;
            return;
        }

        #[cfg(test)]
        self.detach_owned_teleport_fixture();
        TickTiming::advance(&mut timing, TickPhase::Flush);
        if self.tick % 600 == 0 {
            self.broadcast_latency();
        }
        if self.status_dirty {
            self.publish_status();
        }
        for (_, region) in self
            .worlds
            .iter_mut()
            .flatten()
            .flat_map(|w| w.regions.iter_mut())
        {
            for p in &mut region.players {
                p.conn.flush();
            }
        }
    }

    /// Ownership of login identity outlives the source region index.
    #[cfg(test)]
    fn owned_handoff_reserves_profile(&self, uuid: u128) -> bool {
        matches!(
            &self.owned_teleport_fixture,
            Some(OwnedTeleportFixture::Detached { player, .. }) if player.profile.uuid == uuid
        )
    }

    #[cfg(test)]
    fn owned_teleport_session(&self, id: PlayerId, operator: bool) -> Option<(PlayerId, u128)> {
        let &(Dimension::Overworld, _) = self.index.get(&id)? else {
            return None;
        };
        let player = self.player(id);
        (!player.removed
            && !player.conn.is_closed()
            && player.address.to_canonical().is_loopback()
            && (!operator
                || (player.op_level >= 4 && self.net.access.operator_level(player.profile.uuid) >= 4)))
            .then_some((id, player.profile.uuid))
    }

    // Match the existing command-coordinate envelope before deriving chunk
    // ownership. Float-to-integer saturation must not conceal an invalid target.
    #[cfg(test)]
    fn owned_handoff_destination_in_bounds([x, y, z]: [f64; 3]) -> bool {
        x.abs() < 3.0e7 && y.abs() < 2.0e7 && z.abs() < 3.0e7
    }

    /// The harness grants one exact local operator/subject pair and one target.
    /// No normal command or decoded packet can construct this intake.
    #[cfg(test)]
    fn arm_owned_teleport_ingress(
        &mut self,
        requester: PlayerId,
        subject: PlayerId,
        destination: [f64; 3],
    ) -> bool {
        if self.owned_teleport_ingress.is_some()
            || self.owned_teleport_fixture.is_some()
            || self.config.persistent_world
            || self.config.single_region
            || self.config.pregen_only
            || !Self::owned_handoff_destination_in_bounds(destination)
        {
            return false;
        }
        let Some(requester) = self.owned_teleport_session(requester, true) else {
            return false;
        };
        let Some(subject) = self.owned_teleport_session(subject, false) else {
            return false;
        };
        let Some(consume_tick) = self.tick.checked_add(1) else {
            return false;
        };
        self.owned_teleport_ingress = Some(OwnedTeleportIngress {
            requester,
            subject,
            destination,
            consume_tick,
        });
        true
    }

    #[cfg(test)]
    fn handle_owned_teleport_ingress(
        &mut self,
        requester: PlayerId,
        subject: PlayerId,
        destination: [f64; 3],
    ) {
        let Some(grant) = self.owned_teleport_ingress else {
            return;
        };
        if grant.consume_tick != self.tick {
            return;
        }
        if grant.requester.0 != requester || grant.subject.0 != subject || grant.destination != destination {
            return;
        }
        self.owned_teleport_ingress = None;
        if self.owned_teleport_session(requester, true) == Some(grant.requester)
            && self.owned_teleport_session(subject, false) == Some(grant.subject)
        {
            self.queue_owned_teleport_fixture(requester, subject, destination);
        }
    }

    /// Enqueue an owned fixture request without acknowledging completed movement.
    #[cfg(test)]
    fn queue_owned_teleport_fixture(
        &mut self,
        requester: PlayerId,
        id: PlayerId,
        destination: [f64; 3],
    ) -> bool {
        if self.owned_teleport_fixture.is_some()
            || !self.index.contains_key(&requester)
            || !self.index.contains_key(&id)
        {
            return false;
        }
        self.owned_teleport_fixture = Some(OwnedTeleportFixture::Requested {
            id,
            destination,
            requester: Some(requester),
        });
        true
    }

    #[cfg(test)]
    fn owned_teleport_result_packet(result: OwnedTeleportOutcome) -> SystemChat {
        SystemChat {
            content: Text::literal(match result {
                OwnedTeleportOutcome::Arrived => "Owned teleport arrived.",
                OwnedTeleportOutcome::Cancelled => "Owned teleport cancelled.",
            }),
            overlay: false,
        }
    }

    #[cfg(test)]
    fn finish_owned_teleport_reply(&mut self, requester: Option<PlayerId>, result: OwnedTeleportOutcome) {
        if let Some(id) = requester.filter(|id| self.index.contains_key(id)) {
            let player = self.player_mut(id);
            if !player.removed && !player.conn.is_closed() {
                player.conn.send(&Self::owned_teleport_result_packet(result));
            }
        }
    }

    /// Owned MT-8 fixture only. Normal commands retain their existing contract.
    /// The coordinator owns the noncopyable player across exactly one barrier.
    #[cfg(test)]
    fn detach_owned_teleport_fixture(&mut self) {
        use morecore_protocol::packets::play::ForgetChunk;
        let Some(OwnedTeleportFixture::Requested {
            id,
            destination,
            requester,
        }) = &self.owned_teleport_fixture
        else {
            return;
        };
        let (id, destination, requester) = (*id, *destination, *requester);
        self.owned_teleport_fixture = None;
        if self.config.pregen_only
            || self.config.single_region
            || (self.config.persistent_world
                && (self.player_io.is_none() || !self.player_records.contains_key(&id)))
            || !Self::owned_handoff_destination_in_bounds(destination)
        {
            self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Cancelled);
            return;
        }
        let Some(arrive_tick) = self.tick.checked_add(1) else {
            self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Cancelled);
            return;
        };
        let Some(&(dimension @ Dimension::Overworld, source)) = self.index.get(&id) else {
            self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Cancelled);
            return;
        };
        let world = self.worlds[dimension as usize].as_mut().expect("source world");
        let target = SectionPos::of(ChunkPos::from_block_coords(destination[0], destination[2]));
        if world
            .owned_handoff_section_owner(target)
            .is_none_or(|owner| owner == source)
        {
            self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Cancelled);
            return;
        }
        let ctx = Shared {
            config: &self.config,
            world: &world.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: false,
            ground_drop_id: None,
        };
        let region = world.regions.get_mut(source).expect("indexed source region");
        let original = &region.players[region.player_index(id).expect("indexed player")];
        if original.removed || original.conn.is_closed() || original.awaiting_teleport.is_some() {
            self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Cancelled);
            return;
        }
        let mut chunks: Vec<_> = original.view.sent.iter().copied().collect();
        chunks.sort_unstable();
        let source_entities: Vec<_> = region
            .players
            .iter()
            .filter(|p| p.viewers.contains(&id))
            .map(|p| p.entity_id)
            .collect();
        let mut player = region.remove_player(&ctx, id).expect("checked source player");
        self.index.remove(&id);
        player.inbox.clear();
        if !source_entities.is_empty() {
            player.conn.send(&RemoveEntities { ids: source_entities });
        }
        for pos in chunks {
            player.conn.send(&ForgetChunk { x: pos.x, z: pos.z });
        }
        player.conn.flush();
        self.owned_teleport_fixture = Some(OwnedTeleportFixture::Detached {
            player: Box::new(player),
            dimension,
            destination,
            target,
            requester,
            arrive_tick,
        });
    }

    /// Run after dequeue so a leave cancels and old packets cannot be replayed
    /// into a newly visible destination session.
    #[cfg(test)]
    fn admit_owned_teleport_fixture(&mut self) {
        use morecore_protocol::packets::play::SetCenterChunk;
        let Some(OwnedTeleportFixture::Detached {
            player,
            dimension,
            target,
            arrive_tick,
            ..
        }) = &self.owned_teleport_fixture
        else {
            return;
        };
        if self.tick < *arrive_tick {
            return;
        }
        if self.tick != *arrive_tick || player.conn.is_closed() {
            let id = player.id;
            self.remove_player(id, "owned handoff missed its arrival barrier", None);
            return;
        }
        // A vanished target does not authorize creating replacement ownership.
        let dimension = *dimension;
        let Some(owner) = self.worlds[dimension as usize]
            .as_ref()
            .and_then(|world| world.owned_handoff_section_owner(*target))
        else {
            let id = player.id;
            self.remove_player(
                id,
                "owned handoff target lost its section owner",
                Some(Text::literal("Teleport destination is no longer available.")),
            );
            return;
        };
        let Some(OwnedTeleportFixture::Detached {
            player,
            destination,
            requester,
            ..
        }) = self.owned_teleport_fixture.take()
        else {
            unreachable!("detached fixture checked")
        };
        let world = self.worlds[dimension as usize]
            .as_mut()
            .expect("destination world");
        let mut player = *player;
        player.removed = false;
        player.pos = destination;
        player.on_ground = false;
        player.viewers.clear();
        player.visibility_moved = true;
        player.metadata_dirty = true;
        player.sent = player::SentPosition {
            pos: player::quantize(destination),
            ..Default::default()
        };
        player.movement_raw = None;
        player.swings.clear();
        player.block_ack = None;
        let center = player.chunk();
        let radius = player.view_radius(self.config.view_distance);
        player.view = ChunkView::new(center, radius);
        player.claim = claim_of(center, radius);
        let id = player.id;
        let yaw = player.yaw;
        let pitch = player.pitch;
        // The coordinator owns the world exclusively until insertion. Do not
        // use normal join admission, which is allowed to create a fresh region.
        let ctx = Shared {
            config: &self.config,
            world: &world.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: false,
            ground_drop_id: None,
        };
        let region = world
            .regions
            .get_mut(owner)
            .expect("checked destination section owner");
        region.add_player(player);
        let index = region.player_index(id).expect("destination player indexed");
        region.teleport(&ctx, index, destination, yaw, pitch);
        region.players[index].conn.send(&SetCenterChunk {
            x: center.x,
            z: center.z,
        });
        self.index.insert(id, (dimension, owner));
        self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Arrived);
    }

    fn advance_regional_passive_fixtures(&mut self) {
        let live = &self.index;
        let canary = self.config.regional_chicken_step_enabled();
        #[cfg(test)]
        let fixture_step = self.tick_regional_passive_fixtures;
        #[cfg(not(test))]
        let fixture_step = false;
        let mut revocations = Vec::new();
        for world in self.worlds.iter_mut().flatten() {
            let dimension = world.info.dimension;
            let mut retired = Vec::new();
            let mut revoked = Vec::new();
            for (region_id, region) in world.regions.iter_mut() {
                region.sweep_regional_passive_actors(
                    self.tick,
                    |creator| {
                        live.get(&creator)
                            .is_some_and(|(current, _)| *current == dimension)
                    },
                    &mut retired,
                );

                let stepped = region
                    .take_regional_cardinal_step(self.tick)
                    .filter(|&(_, creator, _, from, to)| {
                        dimension == Dimension::Overworld
                            && live.get(&creator) == Some(&(dimension, region_id))
                            && Self::regional_fixture_step_scope(region, creator, from, to)
                            && (fixture_step
                                || (canary
                                    && region.player_index(creator).is_some_and(|index| {
                                        let player = &region.players[index];
                                        player.op_level >= 4
                                            && self.net.access.operator_level(player.profile.uuid) >= 4
                                            && player.address.to_canonical().is_loopback()
                                    })))
                    })
                    .and_then(|(wire, creator, step, from, to)| {
                        region
                            .apply_checked_regional_passive_step(wire, creator, (from, to), step, self.tick)
                            .then_some(wire)
                    });
                region.sync_stationary_test_actors(
                    |viewer| live.get(&viewer) == Some(&(dimension, region_id)),
                    &mut revoked,
                    stepped,
                );
            }
            for receipt in retired {
                Self::deliver_passive_retirement(world, receipt);
            }
            revocations.extend(
                revoked
                    .into_iter()
                    .map(|(viewer, wire)| (dimension, viewer, wire)),
            );
        }
        for (dimension, viewer, wire) in revocations {
            if self
                .index
                .get(&viewer)
                .is_some_and(|(current, _)| *current == dimension)
            {
                let player = self.player_mut(viewer);
                if !player.conn.is_closed() {
                    player.conn.send_remove_entity(wire);
                }
            }
        }
    }

    fn process_global_tasks(&mut self, mut tasks: VecDeque<GlobalTask>) {
        while let Some(task) = tasks.pop_front() {
            self.handle_global(task, &mut tasks);
            if self.stopping || self.live_chest.reservation.is_some() {
                self.live_chest.tasks = tasks;
                break;
            }
        }
    }

    fn complete_login(&mut self, ready: player_io::LoginReady) {
        let mut req = *ready.request;
        if req.conn.is_closed() {
            return;
        }
        match ready.result {
            Ok(Some(saved)) if self.config.pregen_only => {
                self.queue_restore_join(req, saved);
            }
            Ok(player) => self.enter_world(req, player),
            Err(error) => {
                tracing::warn!(%error, "could not load player {}", req.profile.name);
                reject_join(&mut req, Text::literal("Could not load your saved player data."));
            }
        }
    }

    fn queue_restore_join(&mut self, mut request: JoinRequest, saved: Box<PlayerData>) {
        let dimension = saved.dimension.parse::<Dimension>().ok().filter(|dim| {
            dim.key() == saved.dimension
                && (self.config.multiworld || *dim == self.config.dimension)
                && self.worlds[*dim as usize]
                    .as_ref()
                    .is_some_and(|world| world.storage.is_some())
        });
        let Some(dimension) = dimension else {
            reject_join(
                &mut request,
                Text::literal("Your saved dimension is not available on this server."),
            );
            return;
        };
        if saved.uuid() != request.profile.uuid {
            reject_join(
                &mut request,
                Text::literal("Could not restore your saved player data."),
            );
            return;
        }
        if self.restore_joins.len() >= SAVED_TERRAIN_QUEUE {
            reject_join(
                &mut request,
                Text::literal("Player storage is busy. Please reconnect."),
            );
            return;
        }
        let target = ChunkPos::from_block_coords(saved.position[0], saved.position[2]);
        self.restore_joins.push_back(RestoreJoin {
            request,
            saved,
            dimension,
            target,
            deadline: Instant::now() + SAVED_TERRAIN_WAIT,
            admitted: false,
        });
    }

    fn advance_restore_joins(&mut self) {
        use self::persistent_chunks::RestoreResult;

        if self.restore_joins.is_empty() {
            return;
        }
        let now = Instant::now();
        // Process only the entries present at tick entry and reuse the queue allocation.
        for _ in 0..self.restore_joins.len() {
            let mut join = self.restore_joins.pop_front().expect("sized restore queue");
            let world = self.worlds[join.dimension as usize]
                .as_mut()
                .expect("restore join world");
            let (chunks, _) = world.storage.as_mut().expect("restore join terrain");
            let id = join.request.id;
            if join.request.conn.is_closed() || now >= join.deadline {
                chunks.cancel_restore_probe(id);
                if !join.request.conn.is_closed() {
                    reject_join(
                        &mut join.request,
                        Text::literal("Saved terrain check timed out. Please reconnect."),
                    );
                }
                continue;
            }

            if join.admitted {
                match chunks.take_restore_probe(id) {
                    Some(RestoreResult::Present) => self.enter_world(join.request, Some(join.saved)),
                    Some(RestoreResult::Missing) => reject_join(
                        &mut join.request,
                        Text::literal("The chunk at your saved position is not imported."),
                    ),
                    Some(RestoreResult::Refused(error)) => {
                        tracing::warn!(%error, "saved terrain check refused for {}", join.request.profile.name);
                        reject_join(
                            &mut join.request,
                            Text::literal("Could not read the terrain at your saved position."),
                        );
                    }
                    None => self.restore_joins.push_back(join),
                }
            } else {
                match chunks.try_restore_probe(id, join.target, &world.info) {
                    Ok(admitted) => {
                        join.admitted = admitted;
                        self.restore_joins.push_back(join);
                    }
                    Err(error) => {
                        tracing::warn!(%error, "could not queue saved terrain check for {}", join.request.profile.name);
                        reject_join(
                            &mut join.request,
                            Text::literal("Could not check the terrain at your saved position."),
                        );
                    }
                }
            }
        }
    }

    fn cancel_restore_join(&mut self, id: PlayerId) {
        if let Some(i) = self.restore_joins.iter().position(|join| join.request.id == id) {
            let join = self.restore_joins.remove(i).expect("located restore join");
            if let Some((chunks, _)) = self.worlds[join.dimension as usize]
                .as_mut()
                .and_then(|world| world.storage.as_mut())
            {
                chunks.cancel_restore_probe(id);
            }
        }
    }

    pub(super) fn request_save_all(&mut self, requester: commands::Source) -> Result<String, String> {
        if self.player_io.is_none() {
            return Err("World persistence is disabled; nothing can be saved to disk.".to_owned());
        }
        if let Some(active) = &self.manual_checkpoint {
            return Ok(format!(
                "Save checkpoint still pending: {} player snapshots left to check; waiting for disk acknowledgements.",
                active.pending_players.len()
            ));
        }
        if self.player_records.len() > SAVE_ALL_MAX_PLAYERS {
            return Err(format!(
                "Save checkpoint was not queued: more than {SAVE_ALL_MAX_PLAYERS} online player records."
            ));
        }
        self.manual_checkpoint = Some(ManualCheckpoint {
            requester,
            pending_players: self.player_records.keys().copied().collect(),
            levels_offered: false,
            deadline: self.tick.saturating_add(SAVE_ALL_TIMEOUT),
        });
        Ok("Save checkpoint queued; waiting for disk acknowledgements.".to_owned())
    }

    fn report_save_all(&mut self, message: &'static str) {
        let Some(active) = self.manual_checkpoint.take() else {
            return;
        };
        tracing::info!("{message}");
        if let commands::Source::Player(id) = active.requester {
            if self.index.contains_key(&id) {
                self.send_message(id, Text::literal(message));
            }
        }
    }

    /// Checkpoint of an active world, not a blocking filesystem flush or a cross-file atomic
    /// instant. Online snapshots are captured under the ordinary per-tick admission budget;
    /// new terrain edits or logout writes can keep the barrier pending until they are acknowledged.
    fn advance_save_all(&mut self) -> std::io::Result<()> {
        let active = self.manual_checkpoint.as_mut().expect("manual checkpoint exists");
        let mut level_writes = false;
        let mut chunk_writes = false;
        for world in self.worlds.iter_mut().flatten() {
            let snapshot = (!active.levels_offered).then(|| world.level_metadata(self.config.game_mode));
            if let Some((_, level)) = &mut world.storage {
                if let Some(snapshot) = snapshot {
                    level.offer(snapshot)?;
                } else {
                    level.poll()?;
                }
                level_writes |= level.has_pending_write();
                chunk_writes |= world
                    .regions
                    .iter()
                    .any(|(_, region)| region.chunks.has_unsaved());
            }
        }
        active.levels_offered = true;

        let io = self
            .player_io
            .as_mut()
            .expect("manual checkpoint needs persistent player storage");
        for _ in 0..active.pending_players.len().min(autosave::CHECKS_PER_TICK) {
            if io.checkpoint_backlogged() {
                break;
            }
            let Some(id) = active.pending_players.pop_front() else {
                break;
            };
            let Some(record) = self.player_records.get_mut(&id) else {
                // Departure already queued the final authoritative snapshot.
                continue;
            };
            #[cfg(test)]
            if matches!(&self.owned_teleport_fixture,
                Some(OwnedTeleportFixture::Detached { player, .. }) if player.id == id)
            {
                // A manual save must not snapshot an active profile at either
                // pose while its only live player is between region owners.
                active.pending_players.push_back(id);
                continue;
            }
            let &(dimension, region) = self
                .index
                .get(&id)
                .ok_or_else(|| std::io::Error::other("save checkpoint record missing its player index"))?;
            let player = self.worlds[dimension as usize]
                .as_ref()
                .and_then(|world| world.regions.get(region))
                .and_then(|region| region.player_index(id).map(|i| &region.players[i]))
                .ok_or_else(|| std::io::Error::other("save checkpoint record missing its online player"))?;
            if !io.can_checkpoint(player.profile.uuid) {
                active.pending_players.push_back(id);
                continue;
            }
            if let Some(snapshot) = record
                .data
                .checkpoint(player, dimension.key())
                .map_err(std::io::Error::other)?
            {
                io.queue_save(snapshot);
            }
        }
        if let Some(message) = active.outcome(self.tick, level_writes, io.has_pending_writes(), chunk_writes)
        {
            self.report_save_all(message);
        }
        Ok(())
    }

    fn checkpoint(&mut self) -> std::io::Result<()> {
        if self.manual_checkpoint.is_some() {
            return self.advance_save_all();
        }
        let interval = self.config.autosave_interval_ticks;
        let level_due = interval > 0 && self.tick % interval == 0;
        for world in self.worlds.iter_mut().flatten() {
            let level_snapshot = level_due.then(|| world.level_metadata(self.config.game_mode));
            if let Some((_, level)) = &mut world.storage {
                if let Some(snapshot) = level_snapshot {
                    level.offer(snapshot)?;
                } else {
                    level.poll()?;
                }
            }
        }
        let Some(io) = &mut self.player_io else {
            return Ok(());
        };
        if interval == 0 || io.checkpoint_backlogged() {
            return Ok(());
        }
        for _ in 0..autosave::CHECKS_PER_TICK {
            let Some(id) = self.autosave.take_due(self.tick) else {
                break;
            };
            let Some(record) = self.player_records.get_mut(&id) else {
                continue;
            };
            let Some(&(dimension, region)) = self.index.get(&id) else {
                continue;
            };
            let Some(player) = self.worlds[dimension as usize]
                .as_ref()
                .and_then(|world| world.regions.get(region))
                .and_then(|region| region.player_index(id).map(|i| &region.players[i]))
            else {
                continue;
            };
            let uuid = player.profile.uuid;
            if io.can_checkpoint(uuid) {
                if let Some(snapshot) = record
                    .data
                    .checkpoint(player, dimension.key())
                    .map_err(std::io::Error::other)?
                {
                    io.queue_save(snapshot);
                }
                record.checkpoint_at = self.tick.saturating_add(interval);
            } else {
                // Older write still running. No clone is made until the UUID is writable.
                record.checkpoint_at = self.tick.saturating_add(1);
            }
            self.autosave.schedule(record.checkpoint_at, id);
            if io.checkpoint_backlogged() {
                break;
            }
        }
        Ok(())
    }

    /// Handle exact saved End gateways only. Never load a target as a side effect of transit.
    fn advance_end_gateways(&mut self) {
        const TRANSIT_BUDGET: usize = 8;
        let Some(world) = self.worlds[Dimension::End as usize]
            .as_ref()
            .filter(|w| w.storage.is_some())
        else {
            return;
        };
        let mut moves = Vec::new();
        let mut resolved = FxHashMap::default();
        'scan: for (_, region) in world.regions.iter() {
            for p in &region.players {
                if p.removed
                    || p.awaiting_teleport.is_some()
                    || p.dimension_switch_pending
                    || !p.view.sent.contains(&p.chunk())
                    || p.game_mode == morecore_types::GameMode::Spectator
                    || self.tick.wrapping_add(p.id) & 3 != 0
                {
                    continue;
                }
                let Some(contact) = end_gateway::sample_contact(p.pos, p.sneaking, |pos| {
                    p.view.sent.contains(&pos.chunk()).then_some(())?;
                    region.chunks.loaded_terrain_block(pos)
                }) else {
                    continue;
                };
                if let Some(passage) = self.end_gateway_passages.get_mut(&p.id) {
                    if !passage.allows(contact.is_some(), self.tick) {
                        continue;
                    }
                    if contact.is_none() {
                        self.end_gateway_passages.remove(&p.id);
                    }
                }
                let Some(source) = contact else { continue };
                let landing = *resolved.entry(source).or_insert_with(|| {
                    region.chunks.end_gateway_exit(source).and_then(|target| {
                        end_gateway::exact_landing(source, target, |pos| {
                            let owner = world.regions.owner_of(SectionPos::of(pos.chunk()))?;
                            world.regions.get(owner)?.chunks.loaded_terrain_block(pos)
                        })
                    })
                });
                let Some(landing) = landing else {
                    self.end_gateway_passages
                        .insert(p.id, end_gateway::Passage::retry_after(self.tick));
                    continue;
                };
                moves.push((p.id, landing, p.yaw, p.pitch));
                if moves.len() == TRANSIT_BUDGET {
                    break 'scan;
                }
            }
        }
        for (id, landing, yaw, pitch) in moves {
            self.end_gateway_passages
                .insert(id, end_gateway::Passage::start(self.tick));
            self.teleport(id, landing, yaw, pitch);
        }
    }

    fn portal_contact_is_current(&self, id: PlayerId, source: Dimension, kind: portal::PortalKind) -> bool {
        let Some(&(dimension, region)) = self.index.get(&id) else {
            return false;
        };
        if dimension != source {
            return false;
        }
        let p = self.player(id);
        if p.removed || p.awaiting_teleport.is_some() {
            return false;
        }
        let source_region = self.worlds[source as usize]
            .as_ref()
            .and_then(|w| w.regions.get(region))
            .expect("indexed region exists");
        portal::detect(p.pos, p.sneaking, |pos| {
            p.view.sent.contains(&pos.chunk()).then_some(())?;
            source_region.chunks.block(pos)
        }) == Some(kind)
    }

    fn advance_portal_tickets(&mut self) {
        if self.portal_tickets.is_empty() {
            return;
        }
        let mut ready = Vec::new();
        // Sort by connection id for repeatable admission/fairness inside the bounded set.
        let mut queue: Vec<_> = self.portal_tickets.keys().copied().collect();
        queue.sort_unstable_by_key(|id| (self.portal_tickets[id].deadline, *id));
        let mut budget = PORTAL_LOADS_PER_TICK;
        for id in queue {
            let ticket = &self.portal_tickets[&id];
            if !self.portal_contact_is_current(id, ticket.source, ticket.kind)
                || self
                    .player(id)
                    .pos
                    .iter()
                    .zip(ticket.origin)
                    .any(|(a, b)| (a - b).abs() >= 3.0)
            {
                ready.push((id, false));
                continue;
            }
            let world = self.worlds[ticket.target as usize]
                .as_mut()
                .expect("portal world");
            let failed = world.storage.as_ref().is_some_and(|(store, _)| {
                WorldRuntime::portal_chunks(ticket.center)
                    .any(|pos| !world.has_chunk(pos) && store.portal_load_failed(pos))
            });
            if failed || self.tick >= ticket.deadline {
                // Refuse to read or create anything further; the regular checked-exit/spawn
                // path remains available without loading unknown terrain synchronously.
                ready.push((id, true));
                continue;
            }
            match world.advance_portal_ticket(ticket.center, &mut budget, self.tick) {
                Ok(true) => ready.push((id, true)),
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%error, "could not queue portal preloading");
                    ready.push((id, true));
                }
            }
        }
        for (id, should_travel) in ready {
            let ticket = self
                .portal_tickets
                .remove(&id)
                .expect("queued portal ticket exists");
            if should_travel {
                let pos = self.player(id).pos;
                self.portal_travel_inner(id, ticket.source, pos, ticket.kind, false);
            }
            self.worlds[ticket.target as usize]
                .as_mut()
                .expect("portal world")
                .release_portal_sections(ticket.sections);
        }
    }

    fn portal_travel(
        &mut self,
        id: PlayerId,
        source: Dimension,
        observed: [f64; 3],
        kind: portal::PortalKind,
    ) {
        if !self.portal_tickets.contains_key(&id) {
            self.portal_travel_inner(id, source, observed, kind, true);
        }
    }

    fn portal_travel_inner(
        &mut self,
        id: PlayerId,
        source: Dimension,
        observed: [f64; 3],
        kind: portal::PortalKind,
        may_preload: bool,
    ) {
        if !self.config.multiworld || !self.portal_contact_is_current(id, source, kind) {
            return;
        }
        let Some(target) = kind.destination(source) else {
            return;
        };
        let Some(destination) = self.worlds[target as usize].as_ref() else {
            return;
        };
        let p = self.player(id);
        // Earlier global commands can have moved the player after the original observation.
        if p.pos != observed {
            return;
        }
        let [x, y, z] = portal::scaled_target(source, target, observed);
        let center = BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32);
        let version = p.version;
        let (yaw, pitch) = (p.yaw, p.pitch);
        let is_nether = kind == portal::PortalKind::Nether;
        let land = is_nether
            .then(|| destination.nether_exit(center, version))
            .flatten();
        if is_nether
            && land.is_none()
            && !self.config.pregen_only
            && self.config.portal_preload
            && may_preload
            && self.portal_tickets.len() < MAX_PORTAL_TICKETS
            && WorldRuntime::portal_chunks(center.chunk()).any(|pos| !destination.has_chunk(pos))
        {
            let world = self.worlds[target as usize].as_mut().expect("portal world");
            let sections = world.hold_portal_sections(center.chunk());
            self.portal_tickets.insert(
                id,
                PortalTicket {
                    source,
                    target,
                    origin: observed,
                    kind,
                    center: center.chunk(),
                    sections,
                    deadline: self.tick.saturating_add(PORTAL_WAIT_TICKS),
                },
            );
            return;
        }
        let construction =
            if is_nether && land.is_none() && !self.config.pregen_only && self.portal_build_available {
                // At most one bounded search per tick, independent of how many players enter.
                self.portal_build_available = false;
                let protection = if !self.net.access.has_operators() {
                    0
                } else {
                    self.config.spawn_protection
                };
                destination.plan_nether_exit(center, version, protection)
            } else {
                None
            };
        let land = land
            .or_else(|| construction.as_ref().map(|plan| plan.arrival))
            .unwrap_or(destination.info.spawn);
        let pos = [
            f64::from(land.x) + 0.5,
            f64::from(land.y),
            f64::from(land.z) + 0.5,
        ];
        if let Err(error) = self.teleport_in_dimension(id, target, pos, yaw, pitch) {
            self.send_message(id, Text::literal(error));
            return;
        }
        if let Some(plan) = construction {
            // Publishing happens in the same global phase, before chunk send/flush. The
            // destination region owns all loaded construction cells, and no blocks were changed
            // while moving the player between worlds.
            let (_, region) = self.index[&id];
            let world = self.worlds[target as usize]
                .as_mut()
                .expect("destination stayed enabled");
            let region = world
                .regions
                .get_mut(region)
                .expect("player attached to destination");
            let ctx = Shared {
                config: &self.config,
                world: &world.info,
                tick: self.tick,
                encoder: self.encoder,
                has_ops: self.net.access.has_operators(),
                ground_drop_id: None,
            };
            let safe = plan.blocks.iter().all(|(p, _)| {
                region.may_use(p.chunk())
                    && region.chunks.can_edit_block(*p, ctx.config.pregen_only)
                    && region.chunks.block(*p).is_some_and(|b| b.is_air())
            });
            if !safe || !region.change_blocks(&ctx, &plan.blocks, None) {
                // Refuse to overwrite anything if the set is no longer wholly writable after
                // the region topology changed. The new dimension stays, with normal spawn fallback.
                let spawn = world.info.spawn;
                self.teleport(
                    id,
                    [
                        f64::from(spawn.x) + 0.5,
                        f64::from(spawn.y),
                        f64::from(spawn.z) + 0.5,
                    ],
                    yaw,
                    pitch,
                );
            }
        }
    }

    fn handle_global(&mut self, task: GlobalTask, tasks: &mut VecDeque<GlobalTask>) {
        match task {
            GlobalTask::RetainedChestShift {
                player,
                click,
                state_id,
                pos,
            } => self.begin_live_chest(player, click, state_id, pos),
            GlobalTask::GravityChanged { dimension, pos, tick } => {
                if let Some(world) = &mut self.worlds[dimension as usize] {
                    world.note_gravity_change(pos, tick);
                }
            }
            GlobalTask::Respawn(player) => self.respawn_player(player),
            GlobalTask::Portal {
                player,
                source,
                position,
                kind,
            } => {
                self.portal_travel(player, source, position, kind);
            }
            GlobalTask::StatusSampleChanged => self.status_dirty = true,
            GlobalTask::Chat { player, message } => {
                let message = message.trim();
                if self.index.contains_key(&player) && !message.is_empty() {
                    let name = self.player(player).display_name();
                    self.broadcast_message(Text::translatable(
                        "chat.type.text",
                        vec![name, Text::literal(message)],
                    ));
                }
            }
            GlobalTask::Remove { player, reason, kick } => {
                self.remove_player(player, &reason, kick.map(|text| *text))
            }
            GlobalTask::Deferred(id) => {
                if !self.index.contains_key(&id) {
                    return;
                }
                let p = self.player_mut(id);
                if p.removed {
                    return;
                }
                let Some(packet) = p.inbox.pop_front() else {
                    return;
                };
                let (packet, stamp) = packet.unpack();
                match packet {
                    PlayPacket::UseItem { hand, sequence }
                        if self.try_launch_local_snowball(id, hand, sequence) => {}
                    PlayPacket::InteractEntity { target } => {
                        if self.passive_chicken.first().is_some_and(|entity| {
                            entity.id == target && entity.species == passive_fixture::Species::Cow
                        }) {
                            self.milk_test_cow(id, target);
                        } else {
                            self.touch_test_chicken(id, target, false);
                        }
                    }
                    PlayPacket::AttackEntity { target }
                        if self
                            .passive_chicken
                            .first()
                            .is_some_and(|entity| entity.id == target) =>
                    {
                        self.touch_test_chicken(id, target, true);
                    }
                    PlayPacket::TabComplete { transaction_id, text } => {
                        let suggestions = commands::suggest(self, id, transaction_id, &text);
                        self.player_mut(id).conn.send(&suggestions);
                    }
                    PlayPacket::Command { command, .. } => {
                        self.player_mut(id).last_activity = Instant::now();
                        if let Some(mut stamp) = stamp {
                            stamp.entered(Instant::now());
                            let mut stamp = Some(stamp);
                            commands::run_measured(self, commands::Source::Player(id), &command, &mut stamp);
                            if stamp.is_some() {
                                self.command_timing.rejected();
                            }
                        } else {
                            commands::run(self, commands::Source::Player(id), &command);
                        }
                    }
                    p => {
                        let (dim, region) = self.index[&id];
                        let world = self.worlds[dim as usize].as_mut().expect("indexed world");
                        let runtime = world.regions.get(region).expect("indexed region exists");
                        let i = runtime.player_index(id).expect("indexed player exists");
                        let needed = Region::ground_ids_needed(
                            &runtime.chunks,
                            &runtime.players[i],
                            &self.config,
                            Some(&p),
                        );
                        let ground_drop_id = (needed != 0)
                            .then(|| {
                                GroundDropIds::reserve(
                                    self.next_entity_id,
                                    needed,
                                    world.regions.iter().map(|(_, r)| r.drop_slot_count()).sum(),
                                )
                            })
                            .flatten();
                        let ctx = Shared {
                            config: &self.config,
                            world: &world.info,
                            tick: self.tick,
                            encoder: self.encoder,
                            has_ops: self.net.access.has_operators(),
                            ground_drop_id,
                        };
                        let region = world.regions.get_mut(region).expect("indexed region exists");
                        let i = region.player_index(id).expect("indexed player exists");
                        let before = region.ground_items.len();
                        region.handle_packet(&ctx, i, p, Some(&self.teams));
                        let spawned = region
                            .ground_items
                            .get(before..)
                            .and_then(|items| Some((items, items.last()?)));
                        if let (Some(reserved), Some((new_items, last))) = (ground_drop_id, spawned) {
                            debug_assert!(
                                new_items
                                    .iter()
                                    .enumerate()
                                    .all(|(index, item)| { reserved.at(index) == Some(item.entity_id) })
                            );
                            self.next_entity_id = last.entity_id.checked_add(1).unwrap_or(0);
                        }
                        // Preserve per-player packet order, including globally observable effects.
                        tasks.push_front(GlobalTask::Deferred(id));
                        for next in region.tasks.drain(..).rev() {
                            tasks.push_front(next);
                        }
                        self.resolve_regions();
                        return;
                    }
                }
                tasks.push_front(GlobalTask::Deferred(id));
            }
        }
    }

    fn access_changed(&mut self, result: crate::net::access::AccessResult) {
        let recheck = result.recheck;
        commands::access_done(self, result);
        if recheck {
            let removed: Vec<_> = self
                .players()
                .filter_map(|p| {
                    self.net
                        .access_denial(p.profile.uuid, p.address, self.config.enforce_whitelist)
                        .map(|reason| (p.id, reason))
                })
                .collect();
            for (id, reason) in removed {
                self.kick(id, reason);
            }
        }
    }

    fn join(&mut self, mut req: JoinRequest) {
        if req.conn.is_closed() {
            return;
        }
        if let Some(reason) = self.net.access_denial(req.profile.uuid, req.address, true) {
            reject_join(&mut req, reason);
            return;
        }
        #[cfg(test)]
        if self.owned_handoff_reserves_profile(req.profile.uuid) {
            reject_join(
                &mut req,
                Text::literal("Player transfer is still in progress. Please reconnect."),
            );
            return;
        }
        if self
            .restore_joins
            .iter()
            .any(|join| join.request.profile.uuid == req.profile.uuid)
            || self
                .player_io
                .as_ref()
                .is_some_and(|io| !io.may_queue(req.profile.uuid))
        {
            reject_join(
                &mut req,
                Text::literal("Player storage is busy. Please reconnect."),
            );
            return;
        }

        let old = self
            .players()
            .find(|p| p.profile.uuid == req.profile.uuid)
            .map(|p| p.id);
        if let Some(old) = old {
            let reason = Text::translatable("multiplayer.disconnect.duplicate_login", Vec::new());
            self.remove_player(old, "logged in from another location", Some(reason));
        }
        if let Some(io) = &mut self.player_io {
            io.queue_join(Box::new(req));
        } else {
            self.enter_world(req, None);
        }
    }

    /// Admission counts sessions, not only currently routable region actors.
    fn admission_population(&self) -> usize {
        let active = self.index.len();
        #[cfg(test)]
        if matches!(
            &self.owned_teleport_fixture,
            Some(OwnedTeleportFixture::Detached { .. })
        ) {
            return active.saturating_add(1);
        }
        active
    }

    fn enter_world(&mut self, mut req: JoinRequest, saved: Option<Box<PlayerData>>) {
        // Access lists may have changed since this login requested its record.
        if let Some(reason) = self.net.access_denial(req.profile.uuid, req.address, true) {
            reject_join(&mut req, reason);
            return;
        }
        #[cfg(test)]
        if self.owned_handoff_reserves_profile(req.profile.uuid) {
            reject_join(
                &mut req,
                Text::literal("Player transfer is still in progress. Please reconnect."),
            );
            return;
        }
        if self.net.access.player_limit_reached(
            req.profile.uuid,
            self.admission_population(),
            self.config.max_players,
        ) {
            reject_join(
                &mut req,
                Text::translatable("multiplayer.disconnect.server_full", Vec::new()),
            );
            return;
        }
        let Some(entity_id) = self.allocate_entity_id() else {
            reject_join(&mut req, Text::literal("Entity id space is exhausted."));
            return;
        };
        let initial = if self.config.multiworld {
            if let Some(saved) = &saved {
                let restored = saved
                    .dimension
                    .parse::<Dimension>()
                    .ok()
                    .filter(|dim| dim.key() == saved.dimension && self.worlds[*dim as usize].is_some());
                let Some(restored) = restored else {
                    reject_join(
                        &mut req,
                        Text::literal("Your saved dimension is not available on this server."),
                    );
                    return;
                };
                restored
            } else {
                self.config.dimension
            }
        } else {
            self.config.dimension
        };
        let world = self.world_for(initial);
        let spawn = world.spawn;
        let [yaw, pitch] = world.spawn_rotation;
        let pos = [
            f64::from(spawn.x) + 0.5,
            f64::from(spawn.y),
            f64::from(spawn.z) + 0.5,
        ];
        let op_level = self.net.access.operator_level(req.profile.uuid);
        let mut player = Player {
            id: req.id,
            entity_id,
            profile: req.profile,
            version: req.version,
            conn: req.conn,
            address: req.address,
            info: req.info,
            brand: req.brand,
            game_mode: self.join_game_mode,
            op_level,
            pos,
            yaw,
            pitch,
            on_ground: true,
            sneaking: false,
            sprinting: false,
            awaiting_teleport: None,
            dimension_switch_pending: false,
            portal_timer: portal::PortalTimer::default(),
            mining: mining::MiningState::default(),
            pickaxe_mining: Default::default(),
            mining_face: None,
            vitals: Default::default(),
            last_air_sent: 300,
            persist_vitals: self.config.experimental_persistent_vitals,
            last_melee_attempt: None,
            last_attack: None,
            last_melee_hurt: None,
            fall: Default::default(),
            eating: Default::default(),
            regen: Default::default(),
            last_sprint_cost: None,
            next_teleport_id: 0,
            view: ChunkView::new(morecore_types::ChunkPos::from_block_coords(pos[0], pos[2]), 2),
            viewers: Default::default(),
            sent: Default::default(),
            movement_raw: None,
            metadata_dirty: false,
            swings: Default::default(),
            inventory: Default::default(),
            experience: Default::default(),
            rejected_inventory_action: None,
            open_chest: None,
            open_workbench: None,
            open_furnace: None,
            last_chest_window: 0,
            equipment_sent: Default::default(),
            block_ack: None,
            last_crop_harvest_sequence: None,
            last_snowball_sequence: None,
            last_cake_bite_sequence: None,
            last_daylight_use_sequence: None,
            last_floor_bell_ring: None,
            last_note_attack: None,
            last_cauldron_use: None,
            last_beetroot_fertilize_sequence: None,
            joined_tick: self.tick,
            last_activity: Instant::now(),
            visibility_moved: false,
            tags: Default::default(),
            personal_spawn: None,
            claim: claim_of(morecore_types::ChunkPos::from_block_coords(pos[0], pos[2]), 2),
            inbox: VecDeque::new(),
            removed: false,
        };
        if self.player_io.is_some() {
            let restored_position = saved.is_some();
            if restored_position {
                player.portal_timer.guard_restored_position();
            }
            let record = match saved {
                Some(saved) => PersistentPlayer::from_loaded(*saved, player.profile.uuid, initial.key()),
                None => PersistentPlayer::from_live(&player, initial.key()),
            };
            let restored = record.and_then(|record| {
                if self.config.experimental_retained_chest_transfer && restored_position {
                    record.restore_with_plain_inventory(&mut player)?;
                } else {
                    record.restore(&mut player)?;
                }
                Ok(record)
            });
            match restored {
                Ok(record) => {
                    if restored_position && initial == Dimension::End {
                        self.end_gateway_passages
                            .insert(player.id, end_gateway::Passage::start(self.tick));
                    }
                    let interval = self.config.autosave_interval_ticks;
                    let checkpoint_at = self.tick.saturating_add(interval);
                    if interval > 0 {
                        self.autosave.schedule(checkpoint_at, player.id);
                    }
                    self.player_records.insert(
                        player.id,
                        OnlineRecord {
                            data: record,
                            checkpoint_at,
                        },
                    );
                }
                Err(error) => {
                    tracing::warn!(%error, "could not restore player {}", player.profile.name);
                    let reason = Text::literal("Could not restore your saved player data.");
                    if let Ok(packet) = encode(&PlayDisconnect { reason }, player.version) {
                        player.conn.disconnect_with(packet);
                    }
                    return;
                }
            }
        }
        let radius = player.view_radius(self.config.view_distance);
        player.view = ChunkView::new(player.chunk(), radius);
        player.claim = claim_of(player.chunk(), radius);
        player.sent.pos = player::quantize(player.pos);

        join::send_join(self, initial, &mut player);

        // Tab list: everyone learns about the new player, the new player about everyone.
        let new_entry = info_entry(&player);
        let others: Vec<PlayerInfoEntry> = self.players().map(info_entry).collect();
        let actions = player_info::ADD_PLAYER
            | player_info::UPDATE_GAME_MODE
            | player_info::UPDATE_LISTED
            | player_info::UPDATE_LATENCY;
        self.broadcast(&PlayerInfoUpdate {
            actions,
            entries: vec![new_entry.clone()],
        });
        let mut all = others;
        all.push(new_entry);
        player.conn.send(&PlayerInfoUpdate {
            actions,
            entries: all,
        });

        if self.config.experimental_weather
            && initial == Dimension::Overworld
            && self.weather.current() != weather::Kind::Clear
        {
            self.weather.current().send(&mut player);
        }
        for event in &self.scoreboard.snapshot() {
            player.conn.send(&scoreboard::Wire(event));
        }
        for event in &self.teams.snapshot() {
            player.conn.send(&team::Wire(event));
        }
        let name = player.profile.name.clone();
        let player_id = player.id;
        let id = self.worlds[initial as usize]
            .as_mut()
            .expect("initial world")
            .add_player(player);
        self.index.insert(player_id, (initial, id));
        let msg = Text::translatable("multiplayer.player.joined", vec![Text::literal(name.clone())])
            .color(NamedColor::Yellow);
        self.broadcast(&SystemChat {
            content: msg,
            overlay: false,
        });
        tracing::info!("{name} joined the game");
        self.resolve_regions();
        self.status_dirty = true;
    }

    /// Removes a player; with `kick` the client gets that message first.
    pub fn remove_player(&mut self, id: PlayerId, reason: &str, kick: Option<Text>) {
        self.end_gateway_passages.remove(&id);
        self.boss_bars.forget_viewer(id);
        if let Some(entity) = self.passive_chicken.first_mut() {
            entity.forget(id);
        }
        if self.passive_stand.as_ref().is_some_and(|stand| stand.owner == id) {
            // The closing connection needs no packet, and the next join gets a new identity.
            self.passive_stand = None;
        }
        #[cfg(test)]
        if matches!(&self.owned_teleport_fixture,
            Some(OwnedTeleportFixture::Detached { player, .. }) if player.id == id)
        {
            let Some(OwnedTeleportFixture::Detached {
                player,
                dimension,
                requester,
                ..
            }) = self.owned_teleport_fixture.take()
            else {
                unreachable!("detached fixture checked")
            };
            self.finish_removed_player(*player, dimension, reason, kick);
            self.finish_owned_teleport_reply(requester, OwnedTeleportOutcome::Cancelled);
            return;
        }
        let Some((dim, region)) = self.index.remove(&id) else {
            self.cancel_restore_join(id);
            if let Some(io) = &mut self.player_io {
                io.cancel_join(id);
            }
            return;
        };
        let world = self.worlds[dim as usize].as_mut().expect("indexed world");
        let ctx = Shared {
            config: &self.config,
            world: &world.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: self.net.access.has_operators(),
            ground_drop_id: None,
        };
        let Some(p) = world
            .regions
            .get_mut(region)
            .and_then(|r| r.remove_player(&ctx, id))
        else {
            return;
        };
        self.finish_removed_player(p, dim, reason, kick);
    }

    /// The caller relinquishes the sole live player value. Snapshot ownership
    /// does not depend on a region index surviving until logout.
    fn finish_removed_player(&mut self, mut p: Player, dim: Dimension, reason: &str, kick: Option<Text>) {
        let id = p.id;
        if let Some(record) = self.player_records.remove(&id) {
            self.autosave.cancel(record.checkpoint_at, id);
            if !self.live_chest.poisoned {
                match record.data.into_snapshot(&p, dim.key()) {
                    Ok(data) => self
                        .player_io
                        .as_mut()
                        .expect("player storage active")
                        .queue_save(data),
                    Err(error) => {
                        tracing::error!(%error, "could not snapshot player {}", p.profile.name);
                        self.storage_error
                            .get_or_insert_with(|| std::io::Error::other(error));
                        self.stopping = true;
                    }
                }
            }
        }
        if let Some(text) = kick {
            if let Ok(packet) = encode(&PlayDisconnect { reason: text }, p.version) {
                p.conn.disconnect_with(packet);
            }
        }
        self.broadcast(&PlayerInfoRemove {
            uuids: vec![p.profile.uuid],
        });
        let msg = Text::translatable(
            "multiplayer.player.left",
            vec![Text::literal(p.profile.name.clone())],
        )
        .color(NamedColor::Yellow);
        self.broadcast(&SystemChat {
            content: msg,
            overlay: false,
        });
        tracing::info!("{} left the game ({reason})", p.profile.name);
        self.status_dirty = true;
    }

    pub fn kick(&mut self, id: PlayerId, reason: Text) {
        let plain = reason.to_plain();
        self.remove_player(id, &format!("kicked: {plain}"), Some(reason));
    }

    fn border_for(&self, dimension: Dimension) -> morecore_protocol::packets::play::InitializeWorldBorder {
        if dimension == Dimension::Overworld {
            self.overworld_border
        } else {
            morecore_protocol::packets::play::InitializeWorldBorder::DEFAULT
        }
    }

    fn update_border_warning(
        &mut self,
        packet: morecore_protocol::packets::play::WorldBorderWarning,
    ) -> bool {
        use morecore_protocol::packets::play::WorldBorderWarning;
        let Some(world) = &mut self.worlds[Dimension::Overworld as usize] else {
            return false;
        };
        let (field, value) = match packet {
            WorldBorderWarning::Distance(value) => (&mut self.overworld_border.warning_blocks, value),
            WorldBorderWarning::Time(value) => (&mut self.overworld_border.warning_time, value),
        };
        if *field == value {
            return false;
        }
        *field = value;
        let mut frames = Frames::new(&packet, self.encoder);
        for player in world
            .regions
            .iter_mut()
            .flat_map(|(_, region)| region.players.iter_mut())
            .filter(|player| !player.removed)
        {
            if let Some(frame) = frames.get(player.version) {
                player.conn.send_frame(frame);
            }
        }
        true
    }

    fn send_overworld_weather(&mut self) {
        let Some(world) = &mut self.worlds[Dimension::Overworld as usize] else {
            return;
        };
        for packet in self.weather.current().events() {
            let mut frames = Frames::new(&packet, self.encoder);
            for player in world
                .regions
                .iter_mut()
                .flat_map(|(_, region)| region.players.iter_mut())
                .filter(|player| !player.removed)
            {
                if let Some(frame) = frames.get(player.version) {
                    player.conn.send_frame(frame);
                }
            }
        }
    }

    /// Sends a packet to every player, encoding it once per version.
    pub fn broadcast<P: Clientbound>(&mut self, packet: &P) {
        let mut frames = Frames::new(packet, self.encoder);
        for p in self
            .worlds
            .iter_mut()
            .flatten()
            .flat_map(|w| w.regions.iter_mut())
            .flat_map(|(_, r)| r.players.iter_mut())
            .filter(|p| !p.removed)
        {
            if let Some(f) = frames.get(p.version) {
                p.conn.send_frame(f);
            }
        }
    }

    pub fn broadcast_message(&mut self, text: Text) {
        tracing::info!("{}", text.to_plain());
        self.broadcast(&SystemChat {
            content: text,
            overlay: false,
        });
    }

    fn publish_status(&mut self) {
        self.status_dirty = false;
        let info = StatusInfo::from_players(
            self.index.len() as u32,
            self.players().map(|p| {
                (
                    p.profile.name.as_str(),
                    p.profile.uuid,
                    p.info.allow_server_listing,
                )
            }),
        );
        self.net.status.store(Arc::new(info));
    }

    fn broadcast_latency(&mut self) {
        if self.index.is_empty() {
            return;
        }
        let entries = self.players().map(info_entry).collect();
        self.broadcast(&PlayerInfoUpdate {
            actions: player_info::UPDATE_LATENCY,
            entries,
        });
    }

    pub fn teleport(&mut self, id: PlayerId, pos: [f64; 3], yaw: f32, pitch: f32) {
        self.teleport_measured(id, pos, yaw, pitch, None);
    }

    fn teleport_measured(
        &mut self,
        id: PlayerId,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
        stamp: Option<command_timing::Stamp>,
    ) {
        let (dim, rid) = self.index[&id];
        let world = self.worlds[dim as usize].as_mut().expect("indexed world");
        let ctx = Shared {
            config: &self.config,
            world: &world.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: self.net.access.has_operators(),
            ground_drop_id: None,
        };
        let region = world.regions.get_mut(rid).expect("indexed region exists");
        let i = region.player_index(id).expect("indexed player exists");
        let end = region.teleport_measured(&ctx, i, pos, yaw, pitch, stamp.is_some());
        if let (Some(stamp), Some(end)) = (stamp, end) {
            self.command_timing.record(stamp, end);
        }
        self.resolve_regions();
    }

    pub(super) fn change_dimension(&mut self, id: PlayerId, dimension: Dimension) -> Result<String, String> {
        let target = self.worlds[dimension as usize]
            .as_ref()
            .ok_or_else(|| "This dimension is disabled. Enable world.multiworld = true.".to_owned())?;
        let source = self.dimension_of(id);
        if source == dimension {
            return Ok(format!(
                "{} is already in {}.",
                self.player(id).name(),
                dimension.key()
            ));
        }
        let spawn = target.info.spawn;
        let pos = [
            f64::from(spawn.x) + 0.5,
            f64::from(spawn.y),
            f64::from(spawn.z) + 0.5,
        ];
        self.teleport_in_dimension(id, dimension, pos, 0.0, 0.0)?;
        Ok(format!(
            "Moved {} to {}.",
            self.player(id).name(),
            dimension.key()
        ))
    }

    pub(super) fn teleport_in_dimension(
        &mut self,
        id: PlayerId,
        dimension: Dimension,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
    ) -> Result<(), String> {
        self.relocate_player(id, dimension, pos, yaw, pitch, false)
    }

    fn respawn_player(&mut self, id: PlayerId) {
        let Some(&(dimension, _)) = self.index.get(&id) else {
            return;
        };
        if !self.config.experimental_death || self.player(id).vitals.is_alive() {
            return;
        }
        // Until dimension-local beds/anchors are modeled, the supported
        // volatile multiworld profile uses the player's validated Overworld
        // point (or the Overworld spawn), not the death dimension's entry pad.
        let dimension = if self.config.multiworld
            && !self.config.persistent_world
            && !self.config.pregen_only
            && self.worlds[Dimension::Overworld as usize].is_some()
        {
            Dimension::Overworld
        } else {
            dimension
        };
        let world = self.worlds[dimension as usize].as_ref().expect("indexed world");
        let (spawn, [yaw, pitch]) = if dimension == Dimension::Overworld {
            if let Some((personal, rotation)) = self
                .player(id)
                .personal_spawn
                .filter(|&(pos, _)| world.validate_spawn_landing(pos).is_ok())
            {
                (personal, rotation)
            } else {
                let configured = world.info.spawn;
                let landing = if world.known_bad_spawn_landing(configured) {
                    respawn::adjacent_landing(configured, |pos| world.validate_spawn_landing(pos).is_ok())
                        .unwrap_or(configured)
                } else {
                    configured
                };
                (landing, world.info.spawn_rotation)
            }
        } else {
            (world.info.spawn, [0.0, 0.0])
        };
        let pos = [
            f64::from(spawn.x) + 0.5,
            f64::from(spawn.y),
            f64::from(spawn.z) + 0.5,
        ];
        if let Err(error) = self.relocate_player(id, dimension, pos, yaw, pitch, true) {
            tracing::warn!(player = id, %error, "could not respawn player");
        }
    }

    fn relocate_player(
        &mut self,
        id: PlayerId,
        dimension: Dimension,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
        respawning: bool,
    ) -> Result<(), String> {
        let (source, region) = self.index[&id];
        if source == dimension && !respawning {
            self.teleport(id, pos, yaw, pitch);
            return Ok(());
        }
        if self.worlds[dimension as usize].is_none() || (!respawning && !self.config.multiworld) {
            return Err("This dimension is disabled. Enable world.multiworld = true.".to_owned());
        }
        if self.player(id).dimension_switch_pending {
            return Err("The previous dimension change is not confirmed yet.".to_owned());
        }
        let previous = self.worlds[source as usize].as_mut().expect("indexed world");
        let ctx = Shared {
            config: &self.config,
            world: &previous.info,
            tick: self.tick,
            encoder: self.encoder,
            has_ops: self.net.access.has_operators(),
            ground_drop_id: None,
        };
        let region = previous
            .regions
            .get_mut(region)
            .ok_or_else(|| "Player is no longer in the source region.".to_owned())?;
        let index = region
            .player_index(id)
            .ok_or_else(|| "Player is no longer in the source region.".to_owned())?;
        if self.player_io.is_some() {
            let record = self
                .player_records
                .get_mut(&id)
                .ok_or_else(|| "Player storage record is not ready.".to_owned())?;
            record
                .data
                .change_dimension(&region.players[index], source, dimension)
                .map_err(|e| format!("Cannot preserve player data for dimension change: {e}"))?;
            if self.config.autosave_interval_ticks != 0 {
                self.autosave.cancel(record.checkpoint_at, id);
                record.checkpoint_at = self.tick.saturating_add(1);
                self.autosave.schedule(record.checkpoint_at, id);
            }
        }
        if self.config.experimental_plain_crafting
            && !region.players[index].inventory.close_plain_crafting()
            && !respawning
        {
            return Err("Make room in your inventory to take the crafting ingredients first.".to_owned());
        }
        let source_entities: Vec<_> = region
            .players
            .iter()
            .filter(|entity| entity.viewers.contains(&id))
            .map(|entity| entity.entity_id)
            .collect();
        let mut p = region
            .remove_player(&ctx, id)
            .ok_or_else(|| "Player is no longer in the source region.".to_owned())?;
        if !source_entities.is_empty() {
            p.conn.send(&RemoveEntities { ids: source_entities });
        }
        if let Some(entity) = self.passive_chicken.first_mut() {
            entity.leave(&mut p);
        }

        if let Some(stand) = self.passive_stand.as_mut().filter(|stand| stand.owner == id) {
            if stand.visible {
                p.conn.send_remove_entity(stand.id);
                stand.visible = false;
            }
            if dimension != Dimension::Overworld {
                // A fixture belongs to the source Overworld, not to the connecting identity.
                self.passive_stand = None;
            }
        }

        // All world-specific state belongs to the source view. The connection, entity identity,
        // inventory and tab-list entry survive, without simulating a logout or new login.
        p.removed = false;
        p.close_chest(true);
        if p.close_projected_menu(true) {
            Region::send_plain_inventory_snapshot(&mut p);
        }
        if respawning {
            p.vitals = Default::default();
            p.last_sprint_cost = None;
        }
        p.pos = pos;
        p.yaw = yaw;
        p.pitch = pitch;
        p.on_ground = false;
        p.sprinting = false;
        p.sneaking = false;
        p.viewers.clear();
        p.inbox.clear();
        p.swings.clear();
        p.block_ack = None;
        p.last_crop_harvest_sequence = None;
        p.last_beetroot_fertilize_sequence = None;
        p.visibility_moved = true;
        p.metadata_dirty = true;
        p.sent = player::SentPosition {
            pos: player::quantize(pos),
            ..Default::default()
        };
        p.movement_raw = None;
        p.equipment_sent = Default::default();
        p.next_teleport_id = p.next_teleport_id.wrapping_add(1);
        p.awaiting_teleport = Some((p.next_teleport_id, self.tick));
        p.dimension_switch_pending = true;
        p.portal_timer.reset_at(self.tick);
        p.cancel_mining();
        let radius = p.view_radius(self.config.view_distance);
        p.view = ChunkView::new(p.chunk(), radius);
        p.claim = claim_of(p.chunk(), radius);
        let border = self.border_for(dimension);
        let target = self.worlds[dimension as usize]
            .as_mut()
            .expect("checked destination");
        if self.config.experimental_plain_inventory {
            p.inventory.close_plain_cursor();
            p.rejected_inventory_action = None;
        }
        p.fall.reset();
        p.cancel_eating();
        p.regen.reset();
        join::send_dimension_change(&target.info, &mut p, self.advance_day_time, border);
        if self.difficulty_locked || self.difficulty != self.config.difficulty {
            p.conn.send(&morecore_protocol::packets::play::ChangeDifficulty {
                difficulty: self.difficulty,
                locked: self.difficulty_locked,
            });
        }
        if self.config.experimental_weather && self.weather.current() != weather::Kind::Clear {
            if dimension == Dimension::Overworld {
                self.weather.current().send(&mut p);
            } else if source == Dimension::Overworld {
                weather::Kind::Clear.send(&mut p);
            }
        }
        if self.config.experimental_vitals {
            p.send_vitals();
        }
        let region = target.add_player(p);
        self.index.insert(id, (dimension, region));
        self.resolve_regions();
        Ok(())
    }

    pub fn send_message(&mut self, id: PlayerId, text: Text) {
        self.player_mut(id).conn.send(&SystemChat {
            content: text,
            overlay: false,
        });
    }

    /// Kicks everyone and stops the network listener.
    fn stop(&mut self) {
        self.report_save_all("Save checkpoint interrupted by shutdown; completion was not confirmed.");
        tracing::info!("Stopping the server");
        let reason = Text::translatable("multiplayer.disconnect.server_shutdown", Vec::new());
        while let Some(&id) = self.index.keys().next() {
            self.remove_player(id, "server stopped", Some(reason.clone()));
        }
        #[cfg(test)]
        if let Some(OwnedTeleportFixture::Detached { player, .. }) = &self.owned_teleport_fixture {
            let id = player.id;
            self.remove_player(id, "server stopped during owned handoff", Some(reason));
        }
        let _ = self.shutdown.send(true);
    }
}

fn reject_join(req: &mut JoinRequest, reason: Text) {
    if let Ok(packet) = encode(&PlayDisconnect { reason }, req.version) {
        req.conn.disconnect_with(packet);
    }
}

fn info_entry(p: &Player) -> PlayerInfoEntry {
    PlayerInfoEntry {
        uuid: p.profile.uuid,
        name: p.profile.name.clone(),
        properties: p.profile.properties.clone(),
        game_mode: p.game_mode,
        listed: true,
        latency: p.conn.latency_ms() as i32,
        display_name: None,
        list_order: 0,
        show_hat: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_game_reopens_forced_registry_without_loading_terrain() {
        use super::level_io::ForcedChunksRequest;
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};

        let dir = std::env::temp_dir().join(format!(
            "morecore-game-forced-registry-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let properties = Properties::parse("online-mode=false\nserver-ip=127.0.0.1\n");
        let core: CoreFile = toml::from_str("[world]\npersistent = true").unwrap();
        let mut config = ServerConfig::from_parts(&dir, &properties, &core).unwrap();
        config.single_region = true;
        assert!(config.persistent_world && !config.multiworld && !config.pregen_only);
        let config = Arc::new(config);

        let boot = || {
            let (events_tx, events_rx) = crossbeam_channel::unbounded();
            let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
            let net = NetShared::new(
                Arc::clone(&config),
                events_tx.clone(),
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 0,
                    hide_online_players: true,
                    favicon: None,
                },
                access,
            )
            .unwrap();
            let (shutdown, _rx) = watch::channel(false);
            let game = Game::new(Arc::clone(&config), Arc::new(net), events_rx, shutdown, &dir).unwrap();
            (game, events_tx)
        };
        fn level_io(game: &mut Game) -> &mut LevelIo {
            &mut game.worlds[Dimension::Overworld as usize]
                .as_mut()
                .unwrap()
                .storage
                .as_mut()
                .unwrap()
                .1
        }
        fn read(game: &mut Game) -> Vec<ChunkPos> {
            let ticket = level_io(game)
                .try_forced_chunks(ForcedChunksRequest::Read)
                .unwrap()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                game.tick_once(None);
                if let Some(positions) = level_io(game).take_forced_chunks(ticket).unwrap() {
                    return positions;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        let initial = ChunkPos::new(-8, -9);
        let replacement = ChunkPos::new(20, -4);
        let mut stopped = PersistentLevel::open(
            &dir,
            &config.flat_for(Dimension::Overworld),
            "MoreCore",
            config.game_mode,
        )
        .unwrap();
        stopped.save_forced_chunks(&[initial]).unwrap();
        let root = stopped.world_root().to_owned();
        drop(stopped);

        let (mut first, events) = boot();
        assert_eq!(read(&mut first), vec![initial]);
        let world = first.worlds[Dimension::Overworld as usize].as_ref().unwrap();
        assert!(!world.has_chunk(initial));
        assert!(world.regions.iter().all(|(_, region)| region.chunks.is_empty()));
        assert!(!root.join("region").exists());
        assert!(
            level_io(&mut first)
                .try_forced_chunks(ForcedChunksRequest::Replace(vec![replacement]))
                .unwrap()
                .is_some()
        );
        // Normal Game shutdown must drain admitted storage work even if
        // the test does not observe the registry acknowledgment itself.
        events.send(GameEvent::Shutdown).unwrap();
        first.run().unwrap();

        let (mut second, events) = boot();
        assert_eq!(read(&mut second), vec![replacement]);
        let world = second.worlds[Dimension::Overworld as usize].as_ref().unwrap();
        assert!(!world.has_chunk(initial) && !world.has_chunk(replacement));
        assert!(world.regions.iter().all(|(_, region)| region.chunks.is_empty()));
        assert!(!root.join("region").exists());
        events.send(GameEvent::Shutdown).unwrap();
        second.run().unwrap();
    }

    #[test]
    fn loopback_owned_game_tick_resides_only_verified_saved_chunk() {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::BlockState;

        let dir = std::env::temp_dir().join(format!(
            "morecore-game-saved-residency-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let properties = Properties::parse("online-mode=false\nserver-ip=127.0.0.1\n");
        let core: CoreFile = toml::from_str("[world]\npersistent = true").unwrap();
        let config = Arc::new(ServerConfig::from_parts(&dir, &properties, &core).unwrap());
        let flat = config.flat_for(Dimension::Overworld);
        let present = ChunkPos::new(0, 0);
        let missing = ChunkPos::new(1, 0);
        let marker = BlockPos::new(0, 8, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let open = || PersistentLevel::open(&dir, &flat, "MoreCore", config.game_mode).unwrap();
        let path = {
            let level = open();
            let world = WorldInfo::flat_overworld(flat.clone());
            let mut stored = world_disk::StoredChunk::new(world.flat_generator().generate(present));
            assert_eq!(stored.edit_block(marker, stone), Some(BlockState::AIR));
            level
                .open_terrain_disk()
                .unwrap()
                .save_chunk(&mut stored)
                .unwrap();
            level.world_root().join("region/r.0.0.mca")
        };
        let before = std::fs::read(&path).unwrap();

        for (requested, failure, unavailable_checkpoint, busy, unreadable_terrain, withdraw) in [
            (present, None, false, false, false, false),
            (present, None, false, false, false, true),
            (
                present,
                Some(OwnedForcedResidency::Refused),
                false,
                false,
                true,
                false,
            ),
            (
                missing,
                Some(OwnedForcedResidency::Missing),
                false,
                false,
                false,
                false,
            ),
            (
                missing,
                Some(OwnedForcedResidency::TimedOut),
                false,
                true,
                false,
                false,
            ),
            (
                present,
                Some(OwnedForcedResidency::Refused),
                true,
                false,
                false,
                false,
            ),
        ] {
            let (events_tx, events_rx) = crossbeam_channel::unbounded();
            let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
            let net = NetShared::new(
                Arc::clone(&config),
                events_tx.clone(),
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 0,
                    hide_online_players: true,
                    favicon: None,
                },
                access,
            )
            .unwrap();
            let (shutdown, _rx) = watch::channel(false);
            let mut game = Game::new(Arc::clone(&config), Arc::new(net), events_rx, shutdown, &dir).unwrap();
            game.tick_once(None);
            let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
            assert!(world.regions.iter().all(|(_, region)| region.chunks.is_empty()));
            let level_path = path.parent().unwrap().parent().unwrap().join("level.dat");
            let backup = level_path.with_extension("test-hidden");
            if unavailable_checkpoint {
                std::fs::rename(&level_path, &backup).unwrap();
            }
            if unreadable_terrain {
                std::fs::write(&path, b"truncated Anvil header").unwrap();
            }
            let independent = if busy {
                let w = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                let (chunks, _) = w.storage.as_mut().unwrap();
                let occupied = chunks
                    .queue_owned_saved_read(&mut w.regions, &w.info, present, game.tick)
                    .unwrap()
                    .unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    game.tick_once(None);
                    let w = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                    let (chunks, _) = w.storage.as_mut().unwrap();
                    if chunks.owned_saved_read_outcome(occupied)
                        == Some(persistent_chunks::OwnedSavedReadOutcome::Pinned)
                    {
                        break;
                    }
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                Some(occupied)
            } else {
                None
            };
            assert!(game.arm_owned_forced_residency(requested).unwrap());
            assert!(!game.arm_owned_forced_residency(requested).unwrap());

            let deadline = Instant::now() + Duration::from_secs(3);
            let mut registry_ack = None;
            let mut saw_read = false;
            loop {
                game.tick_once(None);
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                let state = world.owned_forced_residency.unwrap();
                if let OwnedForcedResidency::Admitted(pos, _) = state {
                    assert_eq!(pos, requested);
                    assert!(!world.has_chunk(requested));
                    registry_ack.get_or_insert(game.tick);
                }
                if matches!(state, OwnedForcedResidency::Read(..)) {
                    assert!(registry_ack.is_some());
                    saw_read = true;
                }
                if matches!(
                    state,
                    OwnedForcedResidency::Resident(_)
                        | OwnedForcedResidency::Missing
                        | OwnedForcedResidency::Refused
                        | OwnedForcedResidency::TimedOut
                ) {
                    if let Some(expected) = failure {
                        assert_eq!(state, expected);
                    } else {
                        assert!(matches!(state, OwnedForcedResidency::Resident(_)));
                    }
                    assert_eq!(saw_read, !unavailable_checkpoint && !busy);
                    assert_eq!(registry_ack.is_some(), !unavailable_checkpoint);
                    if busy {
                        assert_eq!(game.tick, registry_ack.unwrap() + OWNED_SAVED_WAIT_TICKS);
                        assert_eq!(world.storage.as_ref().unwrap().0.admitted_depth().0, 0);
                        assert!(world.has_chunk(present));
                        assert!(!world.has_chunk(requested));
                    }
                    if failure.is_none() {
                        let owner = world.regions.owner_of(SectionPos::of(present)).unwrap();
                        let region = world.regions.get(owner).unwrap();
                        assert!(region.players.is_empty() && region.chunks.is_writable(present));
                        assert_eq!(region.chunks.viewer_count(present), 0);
                        assert_eq!(region.chunks.block(marker), Some(stone));
                    } else if !busy {
                        assert!(world.regions.iter().all(|(_, region)| region.chunks.is_empty()));
                    }
                    break;
                }
                assert!(Instant::now() < deadline);
                if !busy || registry_ack.is_none() {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            if let Some(occupied) = independent {
                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                let (chunks, _) = world.storage.as_mut().unwrap();
                assert!(
                    chunks
                        .retire_owned_saved_read(&mut world.regions, occupied)
                        .unwrap()
                );
                assert!(
                    !chunks
                        .retire_owned_saved_read(&mut world.regions, occupied)
                        .unwrap()
                );
                for _ in 0..3 {
                    game.tick_once(None);
                }
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                assert_eq!(world.owned_forced_residency, Some(OwnedForcedResidency::TimedOut));
                assert!(!world.has_chunk(requested));
                assert_eq!(world.storage.as_ref().unwrap().0.admitted_depth().0, 0);
            }
            if failure.is_none() {
                // Reach an actual unload pass with no viewer or edits. Then
                // add one independent pin to the same holder. Withdrawing
                // the registry entry must release only the tracked token.
                let world_idx = Dimension::Overworld as usize;
                game.tick = 999;
                game.tick_once(None);
                assert!(game.worlds[world_idx].as_ref().unwrap().has_chunk(present));
            }
            if withdraw {
                let world_idx = Dimension::Overworld as usize;
                let world = game.worlds[world_idx].as_mut().unwrap();
                let section = SectionPos::of(present);
                let owner = world.regions.owner_of(section).unwrap();
                let independent = world
                    .regions
                    .get_mut(owner)
                    .unwrap()
                    .chunks
                    .pin_simulation(present)
                    .unwrap();
                assert!(game.withdraw_owned_forced_residency().unwrap());
                assert!(!game.withdraw_owned_forced_residency().unwrap());
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    game.tick_once(None);
                    let world = game.worlds[world_idx].as_ref().unwrap();
                    assert!(world.has_chunk(present));
                    match world.owned_forced_residency.unwrap() {
                        OwnedForcedResidency::Withdrawn => break,
                        OwnedForcedResidency::Withdrawing(..) => {}
                        state => panic!("unexpected withdrawal state: {state:?}"),
                    }
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(!game.withdraw_owned_forced_residency().unwrap());
                let unload_tick = (game.tick / 200 + 1) * 200;
                game.tick = unload_tick - 1;
                game.tick_once(None);
                let world = game.worlds[world_idx].as_mut().unwrap();
                let current = world.regions.owner_of(section).unwrap();
                let holder = &mut world.regions.get_mut(current).unwrap().chunks;
                assert!(holder.is_writable(present));
                holder.release_simulation(independent).unwrap();
                game.tick = unload_tick + 199;
                game.tick_once(None);
                let world = game.worlds[world_idx].as_ref().unwrap();
                assert!(!world.has_chunk(present));
                assert!(world.regions.owner_of(section).is_none());
            }
            if unavailable_checkpoint {
                std::fs::rename(&backup, &level_path).unwrap();
            }
            if unreadable_terrain {
                std::fs::write(&path, &before).unwrap();
            }
            events_tx.send(GameEvent::Shutdown).unwrap();
            assert_eq!(game.run().is_err(), unavailable_checkpoint);
            let expected = if withdraw {
                vec![]
            } else if unavailable_checkpoint {
                vec![missing]
            } else {
                vec![requested]
            };
            assert_eq!(open().forced_chunks().unwrap(), expected);
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_loopback_client_requests_missing_chunk_and_rejoins_after_restart() {
        native_fixture_loopback(
            ProtocolVersion::V1_16_5,
            false,
            false,
            false,
            NativeLoopbackFault::None,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_modern_loopback_client_requests_missing_chunk_and_rejoins_after_restart() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_11,
            false,
            false,
            false,
            NativeLoopbackFault::None,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_1_21_4_loopback_client_requests_missing_chunk_and_rejoins_after_restart() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_4,
            false,
            false,
            false,
            NativeLoopbackFault::None,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_loopback_recalculates_java_light_before_and_after_restart() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_11,
            true,
            false,
            false,
            NativeLoopbackFault::None,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_loopback_preserves_enrolled_existing_terrain() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_11,
            false,
            true,
            false,
            NativeLoopbackFault::None,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_modern_loopback_reenrolls_durable_target_after_restart() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_11,
            false,
            false,
            true,
            NativeLoopbackFault::None,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_modern_loopback_recovers_after_offline_region_restore() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_11,
            false,
            false,
            true,
            NativeLoopbackFault::EmptyPayload,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn native_fixture_modern_loopback_refuses_partial_then_recovers_after_offline_restore() {
        native_fixture_loopback(
            ProtocolVersion::V1_21_11,
            false,
            false,
            true,
            NativeLoopbackFault::PartialStatus,
        )
        .await;
    }

    #[derive(Clone, Copy)]
    enum NativeLoopbackFault {
        None,
        EmptyPayload,
        PartialStatus,
    }

    async fn native_fixture_loopback(
        version: ProtocolVersion,
        check_light: bool,
        mixed: bool,
        reenroll: bool,
        fault: NativeLoopbackFault,
    ) {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::{
            BlockState, biome_by_name,
            packets::{ConfigurationC2S, ConfigurationS2C, LoginC2S, LoginS2C, PlayC2S, PlayS2C},
        };
        use morecore_protocol::{Reader, Write, frame::FrameDecoder};
        use morecore_world::{
            Chunk,
            anvil::{RegionFile, RegionPos},
            net::chunk_packets,
        };
        use std::{io, net::SocketAddr};
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::{TcpListener, TcpStream},
            task,
            time::timeout,
        };

        const DIM: Dimension = Dimension::Nether;
        const DEADLINE: Duration = Duration::from_secs(15);
        const TARGET: ChunkPos = storage_io::NativeNetherFixtureRoot::TARGET;

        async fn receive_target(
            addr: SocketAddr,
            name: &str,
            version: ProtocolVersion,
            expected_light: Option<&[u8]>,
            extra: Option<ChunkPos>,
        ) -> io::Result<(Vec<u8>, Option<Vec<u8>>)> {
            let mut socket = TcpStream::connect(addr).await?;
            let encoder = FrameEncoder::new(None, 4);
            let mut handshake = vec![0];
            handshake.write_varint(version.protocol());
            handshake
                .write_string_checked("127.0.0.1", 255)
                .map_err(io::Error::other)?;
            Write::write_u16(&mut handshake, addr.port());
            handshake.write_varint(2);
            socket.write_all(&encoder.frame_to_vec(&handshake)).await?;
            let mut login = vec![0];
            login.write_string_checked(name, 16).map_err(io::Error::other)?;
            let modern = version.has_configuration_state();
            if modern {
                login.write_uuid(crate::profile::GameProfile::offline(name).uuid);
            }
            socket.write_all(&encoder.frame_to_vec(&login)).await?;

            let mut decoder = FrameDecoder::new();
            let mut scratch = [0; 8192];
            #[derive(PartialEq, Eq)]
            enum Phase {
                Login,
                Configuration,
                Play,
            }
            let mut phase = Phase::Login;
            let mut selected_pack = false;
            let mut saw_registry = false;
            let mut joined = false;
            let mut loaded = false;
            let mut target_terrain = None;
            let mut primary = None;
            let mut extra_packet = None;
            loop {
                while let Some(packet) = decoder.next_packet().map_err(io::Error::other)? {
                    let mut r = Reader::new(&packet);
                    let id = Some(r.varint().map_err(io::Error::other)?);
                    if phase == Phase::Login {
                        if id != LoginS2C::Success.id(version) {
                            return Err(io::Error::other("local fixture login refused"));
                        }
                        if modern {
                            let mut reply = Vec::new();
                            reply.write_varint(LoginC2S::LoginAcknowledged.id(version).unwrap());
                            socket.write_all(&encoder.frame_to_vec(&reply)).await?;
                            phase = Phase::Configuration;
                        } else {
                            phase = Phase::Play;
                        }
                        continue;
                    }
                    if phase == Phase::Configuration {
                        let mut reply = Vec::new();
                        if id == ConfigurationS2C::SelectKnownPacks.id(version) {
                            let mut known = Vec::new();
                            known.write_varint(1);
                            known.write_string("minecraft");
                            known.write_string("core");
                            known.write_string(version.name());
                            if selected_pack || r.rest() != known {
                                return Err(io::Error::other("unexpected local known pack offer"));
                            }
                            selected_pack = true;
                            reply.write_varint(ConfigurationC2S::SelectKnownPacks.id(version).unwrap());
                            reply.extend_from_slice(&known);
                        } else if id == ConfigurationS2C::RegistryData.id(version) {
                            saw_registry = true;
                            continue;
                        } else if id == ConfigurationS2C::FinishConfiguration.id(version) {
                            if !selected_pack || !saw_registry || !r.is_empty() {
                                return Err(io::Error::other("incomplete local configuration"));
                            }
                            reply.write_varint(ConfigurationC2S::FinishConfiguration.id(version).unwrap());
                            phase = Phase::Play;
                        } else {
                            continue;
                        }
                        socket.write_all(&encoder.frame_to_vec(&reply)).await?;
                        continue;
                    }
                    if id == PlayS2C::Login.id(version) {
                        joined = true;
                    }
                    if modern && id == PlayS2C::ChunkBatchFinished.id(version) {
                        let mut ack = Vec::new();
                        ack.write_varint(PlayC2S::ChunkBatchReceived.id(version).unwrap());
                        Write::write_f32(&mut ack, 8.0);
                        socket.write_all(&encoder.frame_to_vec(&ack)).await?;
                    }
                    if joined && id == PlayS2C::MapChunk.id(version) {
                        if modern && !loaded {
                            let mut ack = Vec::new();
                            ack.write_varint(PlayC2S::PlayerLoaded.id(version).unwrap());
                            socket.write_all(&encoder.frame_to_vec(&ack)).await?;
                            loaded = true;
                        }
                        let x = r.i32().map_err(io::Error::other)?;
                        let z = r.i32().map_err(io::Error::other)?;
                        let pos = ChunkPos::new(x, z);
                        if extra == Some(pos) {
                            extra_packet = Some(packet);
                            if let Some(packet) = primary.take() {
                                return Ok((packet, extra_packet));
                            }
                            continue;
                        }
                        if pos == TARGET {
                            let Some(expected_light) = expected_light else {
                                if extra.is_none() || extra_packet.is_some() {
                                    return Ok((packet, extra_packet));
                                }
                                primary = Some(packet);
                                continue;
                            };
                            let split = terrain_prefix(&packet, version).len();
                            let actual =
                                light_engine::decode_native_fixture_light(Reader::new(&packet[split..]))
                                    .map_err(io::Error::other)?;
                            if actual == expected_light {
                                return Ok((packet, None));
                            }
                            // The terrain may arrive before the full relight.
                            // Wait for a later edge-complete target update.
                            target_terrain = Some(packet);
                        }
                    } else if joined
                        && id == PlayS2C::UpdateLight.id(version)
                        && let (Some(expected_light), Some(_)) = (expected_light, &target_terrain)
                    {
                        let x = r.varint().map_err(io::Error::other)?;
                        let z = r.varint().map_err(io::Error::other)?;
                        if ChunkPos::new(x, z) == TARGET
                            && light_engine::decode_native_fixture_light(r).map_err(io::Error::other)?
                                == expected_light
                        {
                            return Ok((target_terrain.take().unwrap(), None));
                        }
                    }
                }
                let n = socket.read(&mut scratch).await?;
                if n == 0 {
                    return Err(io::Error::other("local client closed before requested chunk"));
                }
                decoder.feed(&scratch[..n]);
            }
        }

        fn fixture_config(dir: &Path) -> ServerConfig {
            let mut props = Properties::default();
            props.fill_defaults();
            let mut config = ServerConfig::from_parts(dir, &props, &CoreFile::default()).unwrap();
            config.online_mode = false;
            config.compression_threshold = None;
            config.multiworld = false;
            config.persistent_world = true;
            config.dimension = DIM;
            config.view_distance = 2;
            config.tick_threads = 1;
            config
        }

        async fn play_fixture(
            dir: &Path,
            targets: [Option<(ChunkPos, persistent_chunks::LoopbackTrace)>; 2],
            name: &str,
            version: ProtocolVersion,
            (spawn, expected_seed, refuse): (BlockPos, i64, bool),
            expected_light: Option<&[u8]>,
            extra: Option<ChunkPos>,
        ) -> io::Result<(Vec<u8>, Option<Vec<u8>>, std::num::NonZeroU64)> {
            let config = Arc::new(fixture_config(dir));
            let (events_tx, events_rx) = crossbeam_channel::unbounded();
            let access = AccessControl::start(dir, false, events_tx.clone()).unwrap();
            let net = Arc::new(
                NetShared::new(
                    config.clone(),
                    events_tx.clone(),
                    StatusStatic {
                        motd: Text::literal("Native Nether test"),
                        max_players: 1,
                        hide_online_players: true,
                        favicon: None,
                    },
                    access,
                )
                .unwrap(),
            );
            let (shutdown, shutdown_rx) = watch::channel(false);
            let mut game = Game::new(config, Arc::clone(&net), events_rx, shutdown.clone(), dir).unwrap();
            let world = game.worlds[DIM as usize].as_mut().unwrap();
            assert_eq!(world.info.seed, Some(expected_seed));
            world.info.spawn = spawn;
            let (chunks, _) = world.storage.as_mut().unwrap();
            let generation = world.test_session_generation.unwrap();
            chunks.configure_native_loopback(generation, targets);

            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let network = task::spawn(crate::net::listen(listener, net, shutdown_rx));
            let running = task::spawn_blocking(move || game.run());
            if refuse {
                let reader = async {
                    timeout(
                        DEADLINE,
                        receive_target(addr, name, version, expected_light, extra),
                    )
                    .await
                };
                let (result, packet) = tokio::join!(timeout(DEADLINE, running), reader);
                let _ = shutdown.send(true);
                timeout(DEADLINE, network).await.unwrap().unwrap();
                assert!(
                    packet.expect("client did not observe shutdown").is_err(),
                    "unreadable target was sent"
                );
                return Err(result
                    .expect("Game did not stop on unreadable terrain")
                    .unwrap()
                    .expect_err("Game stopped without reporting the terrain failure"));
            }
            let packet = timeout(
                DEADLINE,
                receive_target(addr, name, version, expected_light, extra),
            )
            .await;
            let _ = events_tx.send(GameEvent::Shutdown);
            let _ = shutdown.send(true);
            timeout(DEADLINE, network).await.unwrap().unwrap();
            timeout(DEADLINE, running).await.unwrap().unwrap().unwrap();
            let (target, extra) = packet
                .expect("local client did not receive target on time")
                .unwrap();
            Ok((target, extra, generation))
        }

        let dir = std::env::temp_dir().join(format!(
            "morecore-native-nether-loopback-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let dir = Cleanup(dir);
        // A joined player's read-ahead can fill the normal bounded storage budget.
        let seed = if mixed { 42 } else { 0 };
        let config = fixture_config(&dir.0);
        let metadata = PersistentLevel::open_in_dimension(
            &dir.0,
            &config.flat_for(DIM),
            "MoreCore",
            config.game_mode,
            DIM,
        )
        .unwrap();
        let root = metadata.world_root().to_owned();
        assert_eq!(metadata.seed(), Some(0));
        drop(metadata);
        if mixed {
            let path = root.join("level.dat");
            let mut level = level_data::LevelData::read(&path).unwrap();
            level.set_imported_generation_seed(seed).unwrap();
            level.write_atomic(&path).unwrap();
        }
        let donor_level = PersistentLevel::open_in_dimension(
            &dir.0,
            &config.flat_for(DIM),
            "MoreCore",
            config.game_mode,
            DIM,
        )
        .unwrap();
        assert_eq!(donor_level.seed(), Some(seed));
        let disk = donor_level.open_terrain_disk().unwrap();
        let mut worker = storage_io::StorageIo::start_disk(disk, 96).unwrap();
        let biome = biome_by_name("nether_wastes").unwrap();
        let neighbor = ChunkPos::new(-2, -16);
        let region = RegionPos::from_chunk(neighbor);
        assert_eq!(region, RegionPos::from_chunk(TARGET));
        let path = root.as_path().join("DIM-1/region").join(region.file_name());
        let mut spawn = BlockPos::new(-17, 41, -245);
        let mut donors = if check_light {
            assert_eq!(version, ProtocolVersion::V1_21_11);
            let snapshots =
                crate::offline_nether_batch::stage_selected_nether_relight_fixture(0, TARGET).unwrap();
            let west = snapshots.iter().find(|chunk| chunk.pos() == neighbor).unwrap();
            // The complete oracle window may not have a safe floor at the
            // synthetic neighbor's fixed spawn. Pick known natural support
            // with two empty boxes, without altering the oracle blocks.
            spawn = (16..125)
                .flat_map(|y| (2..14).flat_map(move |z| (2..14).map(move |x| (x, y, z))))
                .find_map(|(x, y, z)| {
                    (matches!(
                        west.block(x, y, z).block().name,
                        "netherrack" | "blackstone" | "basalt"
                    ) && west.block(x, y + 1, z).is_air()
                        && west.block(x, y + 2, z).is_air())
                    .then(|| BlockPos::new(neighbor.x * 16 + x, y + 1, neighbor.z * 16 + z))
                })
                .expect("native west donor must provide a safe fixture spawn");
            snapshots
                .into_iter()
                .filter(|chunk| chunk.pos() != TARGET)
                .collect::<Vec<_>>()
        } else {
            let mut existing = Chunk::new_in_dimension(neighbor, DIM.min_y(), DIM.height(), biome, DIM);
            let blackstone = BlockState::default_of("blackstone").unwrap();
            assert_eq!(existing.set_block(15, 40, 11, blackstone), Some(BlockState::AIR));
            vec![existing]
        };
        let extra = (version == ProtocolVersion::V1_21_11 && !check_light).then_some(ChunkPos::new(-3, -16));
        if mixed {
            let mut existing = Chunk::new_in_dimension(extra.unwrap(), DIM.min_y(), DIM.height(), biome, DIM);
            let basalt = BlockState::default_of("basalt").unwrap();
            assert_eq!(existing.set_block(8, 44, 8, basalt), Some(BlockState::AIR));
            donors.push(existing);
        }
        let positions = donors.iter().map(Chunk::pos).collect::<Vec<_>>();
        assert_eq!(
            positions.len(),
            if check_light {
                8
            } else if mixed {
                2
            } else {
                1
            }
        );
        for donor in donors {
            assert!(donor.block_light().iter().all(|layer| layer.is_dark()));
            let ticket = worker
                .submit(storage_io::DiskWork::SaveChunk(Box::new(
                    world_disk::StoredChunk::new(donor),
                )))
                .map_err(|error| error.why)
                .unwrap();
            let saved = worker.wait().unwrap();
            assert_eq!(saved.ticket, ticket);
            assert!(matches!(saved.result, Ok(storage_io::DiskReply::ChunkSaved(_))));
        }
        let read_slot = |pos| {
            let region = RegionPos::from_chunk(pos);
            let path = root.as_path().join("DIM-1/region").join(region.file_name());
            RegionFile::open(&path, region).unwrap().read_chunk(pos).unwrap()
        };
        let before = positions
            .iter()
            .map(|&pos| read_slot(pos).unwrap())
            .collect::<Vec<_>>();
        assert!(read_slot(TARGET).is_none());
        let negative = ChunkPos::new(-2, -15);
        if let Some(pos) = extra {
            assert_eq!(read_slot(pos).is_some(), mixed);
            assert!(read_slot(negative).is_none());
        }
        let oracle = check_light.then(light_engine::native_fixture_java_light);
        let dispatch_trace = Arc::new(std::sync::atomic::AtomicU8::new(0));
        // Drain the donor worker before releasing its admitted world session.
        assert!(worker.finish().unwrap().is_empty());
        drop(donor_level);
        let extra_trace = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let targets = [
            Some((TARGET, Arc::clone(&dispatch_trace))),
            extra.map(|pos| (pos, Arc::clone(&extra_trace))),
        ];
        let (first, extra_first, first_generation) = play_fixture(
            &dir.0,
            targets,
            "NativeFirst",
            version,
            (spawn, seed, false),
            oracle.as_deref(),
            extra,
        )
        .await
        .unwrap();
        if let Some(pos) = extra {
            assert_eq!(
                extra_trace.load(std::sync::atomic::Ordering::Acquire),
                if mixed { 4 } else { 3 }
            );
            assert!(extra_first.is_some());
            assert!(read_slot(pos).is_some());
            assert!(read_slot(negative).is_none());
        }
        assert_eq!(
            dispatch_trace.load(std::sync::atomic::Ordering::Acquire),
            3,
            "target packet must follow ChunkView demand, native compute and exact save acknowledgement"
        );
        assert!(
            positions
                .iter()
                .zip(&before)
                .all(|(&pos, prior)| read_slot(pos).as_ref() == Some(prior))
        );
        let mut disk = world_disk::WorldDisk::open_in_dimension(root.as_path(), DIM).unwrap();
        let chunk = disk
            .load_chunk(TARGET, DIM.min_y(), DIM.height(), biome)
            .unwrap()
            .unwrap();
        if mixed {
            let staged = crate::offline_nether_batch::stage_selected_nether_stages_preview(seed, TARGET, 2)
                .unwrap()
                .center;
            let zero = crate::offline_nether_batch::stage_selected_nether_stages_preview(0, TARGET, 2)
                .unwrap()
                .center;
            let mut differs_from_zero = false;
            for x in TARGET.x * 16..TARGET.x * 16 + 16 {
                for z in TARGET.z * 16..TARGET.z * 16 + 16 {
                    for y in DIM.min_y()..DIM.min_y() + DIM.height() as i32 {
                        let actual = chunk.chunk().block(x, y, z);
                        assert_eq!(actual, staged.block(x, y, z));
                        differs_from_zero |= actual != zero.block(x, y, z);
                    }
                }
            }
            assert!(differs_from_zero);
        } else {
            assert_eq!(chunk.chunk().block(-11, 38, -245).block().name, "magma_block");
        }
        assert!(chunk.chunk().block_light().iter().all(|layer| layer.is_dark()));
        let body = chunk_packets(chunk.chunk(), version)
            .into_iter()
            .find_map(|(kind, bytes)| (kind == PlayS2C::MapChunk).then_some(bytes))
            .unwrap();
        let mut expected = Vec::new();
        expected.write_varint(PlayS2C::MapChunk.id(version).unwrap());
        expected.extend_from_slice(&body);
        // Modern MapChunk carries relight state. Compare the authoritative
        // terrain prefix (coordinates, heightmaps, sections/biomes and block
        // entity count) without relying on asynchronous light completion.
        fn terrain_prefix(packet: &[u8], version: ProtocolVersion) -> &[u8] {
            terrain_prefix_at(packet, version, TARGET)
        }
        fn terrain_prefix_at(packet: &[u8], version: ProtocolVersion, pos: ChunkPos) -> &[u8] {
            if !version.chunk_packet_has_light() {
                return packet;
            }
            let mut r = Reader::new(packet);
            assert_eq!(r.varint().ok(), PlayS2C::MapChunk.id(version));
            assert_eq!(ChunkPos::new(r.i32().unwrap(), r.i32().unwrap()), pos);
            if version.heightmaps_as_nbt() {
                // 1.21.4 has the modern inline light field but still sends
                // nameless NBT heightmaps, unlike the numbered 1.21.11 table.
                let heightmaps = r.nbt(version).unwrap().unwrap();
                for name in ["WORLD_SURFACE", "MOTION_BLOCKING", "MOTION_BLOCKING_NO_LEAVES"] {
                    assert!(matches!(
                        heightmaps.get(name),
                        Some(morecore_nbt::Tag::LongArray(longs)) if !longs.is_empty()
                    ));
                }
            } else {
                for _ in 0..r.len_prefix(6).unwrap() {
                    r.varint().unwrap();
                    let byte_count = r.len_prefix(512).unwrap() * 8;
                    r.bytes(byte_count).unwrap();
                }
            }
            assert!(!r.byte_array(1024 * 1024).unwrap().is_empty());
            assert_eq!(r.varint().unwrap(), 0);
            &packet[..packet.len() - r.remaining()]
        }
        assert_eq!(
            terrain_prefix(&first, version),
            terrain_prefix(&expected, version)
        );
        drop(disk);

        let persisted = std::fs::read(&path).unwrap();
        if !matches!(fault, NativeLoopbackFault::None) {
            let failed_trace = Arc::new(std::sync::atomic::AtomicU8::new(0));
            // Change only the target payload. The surrounding Anvil table and
            // the spawn donor remain valid, so login reaches normal view demand.
            let mut file = RegionFile::open_for_update(&path, region).unwrap();
            let refused = match fault {
                NativeLoopbackFault::None => unreachable!(),
                NativeLoopbackFault::EmptyPayload => Vec::new(),
                NativeLoopbackFault::PartialStatus => {
                    use morecore_nbt::{ReadLimits, read_named, write_named};
                    use morecore_world::anvil::ChunkPayload;

                    // Decode the exact durable target, not a second generated
                    // approximation. Only its generation status changes.
                    let record = file.read_chunk(TARGET).unwrap().unwrap();
                    let ChunkPayload::Inline(encoded) = record.payload else {
                        panic!("local target must have inline NBT");
                    };
                    let full = world_disk::inflate(record.compression, encoded).unwrap();
                    let (name, mut document) =
                        read_named(&mut full.as_slice(), ReadLimits::default()).unwrap();
                    assert_eq!(document.get_str("Status"), Some("minecraft:full"));
                    document.insert("Status", "minecraft:noise");
                    let mut partial = Vec::new();
                    write_named(&mut partial, &name, &document).unwrap();
                    assert_ne!(partial, full);
                    partial
                }
            };
            file.write_chunk(
                TARGET,
                morecore_world::anvil::Compression::Uncompressed,
                1,
                &refused,
            )
            .unwrap();
            drop(file);
            let refused_region = std::fs::read(&path).unwrap();
            let error = play_fixture(
                &dir.0,
                [Some((TARGET, Arc::clone(&failed_trace))), None],
                "NativeUnreadable",
                version,
                (spawn, seed, true),
                None,
                None,
            )
            .await
            .unwrap_err();
            assert_eq!(error.to_string(), "loopback generation was not admitted");
            assert_eq!(failed_trace.load(std::sync::atomic::Ordering::Acquire), 1);
            assert_eq!(std::fs::read(&path).unwrap(), refused_region);
            if matches!(fault, NativeLoopbackFault::PartialStatus) {
                assert!(
                    positions
                        .iter()
                        .zip(&before)
                        .all(|(&pos, prior)| read_slot(pos).as_ref() == Some(prior))
                );
                // Both tasks have stopped. The unchanged donor remains a
                // decodable full chunk while the target remains partial.
                let mut disk = world_disk::WorldDisk::open_in_dimension(root.as_path(), DIM).unwrap();
                let healthy = disk
                    .load_chunk(neighbor, DIM.min_y(), DIM.height(), biome)
                    .unwrap()
                    .unwrap();
                assert_eq!(healthy.chunk().block(-17, 40, -245).block().name, "blackstone");
                assert!(matches!(
                    disk.load_chunk(TARGET, DIM.min_y(), DIM.height(), biome),
                    Err(world_disk::WorldDiskError::Chunk(
                        morecore_world::chunk_nbt::ChunkNbtError::Invalid(
                            "Status (only full chunks are supported)"
                        )
                    ))
                ));
                drop(disk);
            }
            // The test operator restores the known healthy region offline,
            // after both Game and its network task have fully stopped.
            std::fs::write(&path, &persisted).unwrap();
        }
        let second_trace = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let (second, extra_second, second_generation) = play_fixture(
            &dir.0,
            [reenroll.then(|| (TARGET, Arc::clone(&second_trace))), None],
            "NativeSecond",
            version,
            (spawn, seed, false),
            oracle.as_deref(),
            extra,
        )
        .await
        .unwrap();
        if reenroll {
            assert_ne!(first_generation, second_generation);
            assert_eq!(
                second_trace.load(std::sync::atomic::Ordering::Acquire),
                4,
                "fresh managed session must admit the re-enrolled target as already present"
            );
        }
        assert_eq!(terrain_prefix(&second, version), terrain_prefix(&first, version));
        if let Some(pos) = extra {
            assert_eq!(
                terrain_prefix_at(&extra_second.unwrap(), version, pos),
                terrain_prefix_at(&extra_first.unwrap(), version, pos),
            );
            assert!(read_slot(negative).is_none());
        }
        assert!(
            positions
                .iter()
                .zip(&before)
                .all(|(&pos, prior)| read_slot(pos).as_ref() == Some(prior))
        );
        assert_eq!(std::fs::read(&path).unwrap(), persisted);
    }

    #[test]
    fn owned_distant_teleport_crosses_tick_barrier_once_or_cancels_on_leave() {
        owned_distant_teleport_barrier(&[(false, false, false), (true, false, false)]);
    }

    #[test]
    fn owned_distant_teleport_uses_current_target_after_region_slot_reuse() {
        owned_distant_teleport_barrier(&[(false, true, false)]);
    }

    #[test]
    fn owned_distant_teleport_reserves_capacity_until_detached_session_leaves() {
        owned_distant_teleport_barrier(&[(true, false, true)]);
    }

    fn owned_distant_teleport_barrier(scenarios: &[(bool, bool, bool)]) {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{
            access::AccessControl,
            outbound::{ConnState, Outbound, PlayerConn},
            status::StatusStatic,
        };
        use morecore_data::packets::PlayS2C;
        use morecore_protocol::{Reader, packets::play::ItemStack};

        for &(leave, churn_target, check_capacity) in scenarios {
            let dir =
                std::env::temp_dir().join(format!("morecore-two-phase-tp-{:032x}", rand::random::<u128>()));
            std::fs::create_dir(&dir).unwrap();
            let mut props = Properties::default();
            props.fill_defaults();
            let mut config = ServerConfig::from_parts(&dir, &props, &CoreFile::default()).unwrap();
            config.online_mode = false;
            config.single_region = false;
            if check_capacity {
                config.max_players = 1;
            }
            let config = Arc::new(config);
            let (events_tx, events_rx) = crossbeam_channel::unbounded();
            let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
            let net = NetShared::new(
                config.clone(),
                events_tx.clone(),
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 1,
                    hide_online_players: false,
                    favicon: None,
                },
                access,
            )
            .unwrap();
            let (shutdown, _) = watch::channel(false);
            let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();
            let destination = [1024.5, 4.0, 0.5];
            let mut player = tracker::tests::player(7, [0.5, 4.0, 0.5], 2);
            let uuid = player.profile.uuid;
            let peer_info = player.info.clone();
            let unrelated = crate::profile::GameProfile::offline("unrelated_profile").uuid;
            assert_ne!(uuid, unrelated);
            let entity = player.entity_id;
            let item = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 3);
            player.inventory.set_known(36, Some(item));
            let (wire, mut outbound) = tokio::sync::mpsc::unbounded_channel();
            let version = ProtocolVersion::V1_21_11;
            player.conn = PlayerConn::new(wire, Arc::new(ConnState::new()), version, 1 << 20);
            let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
            let origin = SectionPos::of(player.chunk());
            let target = SectionPos::of(ChunkPos::from_block_coords(destination[0], destination[2]));
            for section in [origin, target] {
                let owner = world.regions.create();
                world.regions.get_mut(owner).unwrap().sections.add_ref(section);
            }
            world.regions.resolve(0);
            let source = world.add_player(player);
            game.index.insert(7, (Dimension::Overworld, source));
            let owners = |game: &Game| -> Vec<_> {
                game.worlds[Dimension::Overworld as usize]
                    .as_ref()
                    .unwrap()
                    .regions
                    .iter()
                    .filter(|(_, region)| region.player_index(7).is_some())
                    .map(|(owner, _)| owner)
                    .collect()
            };
            let peer_join = |id| {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                let req = JoinRequest {
                    id,
                    profile: crate::profile::GameProfile::offline("capacity_peer"),
                    version,
                    address: std::net::Ipv4Addr::LOCALHOST.into(),
                    conn: PlayerConn::new(tx, Arc::new(ConnState::new()), version, 1 << 20),
                    info: peer_info.clone(),
                    brand: None,
                };
                (req, rx)
            };
            let mut positions = || -> Vec<_> {
                let mut teleports = Vec::new();
                while let Ok(message) = outbound.try_recv() {
                    let Outbound::Packet(bytes) = message else {
                        continue;
                    };
                    let mut reader = Reader::new(&bytes);
                    if Some(reader.varint().unwrap()) == PlayS2C::Position.id(version) {
                        let id = reader.varint().unwrap();
                        let position = std::array::from_fn(|_| {
                            f64::from_be_bytes(reader.bytes(8).unwrap().try_into().unwrap())
                        });
                        teleports.push((id, position));
                    }
                }
                teleports
            };
            // The same owned horizontal target section is available, but a
            // finite out-of-envelope height must not retire the source player.
            game.owned_teleport_fixture = Some(OwnedTeleportFixture::Requested {
                id: 7,
                destination: [destination[0], 2.0e7, destination[2]],
                requester: None,
            });
            game.tick_once(None);
            assert!(game.owned_teleport_fixture.is_none());
            assert_eq!(owners(&game), [source]);
            assert_eq!(game.index[&7].1, source);
            assert!(positions().is_empty());

            game.owned_teleport_fixture = Some(OwnedTeleportFixture::Requested {
                id: 7,
                destination,
                requester: None,
            });
            assert_eq!(owners(&game), [source]);
            assert!(
                !game.owned_handoff_reserves_profile(uuid),
                "active source has the regular online identity"
            );
            game.tick_once(None);
            assert!(owners(&game).is_empty());
            assert!(
                game.owned_handoff_reserves_profile(uuid),
                "the gap retains exactly the migrating identity"
            );
            assert!(!game.owned_handoff_reserves_profile(unrelated));
            assert!(!game.index.contains_key(&7));
            assert!(matches!(
                &game.owned_teleport_fixture,
                Some(OwnedTeleportFixture::Detached {
                    player, dimension: Dimension::Overworld, target: section, arrive_tick, ..
                }) if player.id == 7 && *section == target && *arrive_tick == game.tick + 1
            ));
            assert!(
                positions().is_empty(),
                "destination position cannot be published in source tick"
            );
            if check_capacity {
                assert_eq!(game.admission_population(), 1);
                let next_entity = game.next_entity_id;
                let (request, mut peer_wire) = peer_join(8);
                game.join(request);
                let expected = encode(
                    &PlayDisconnect {
                        reason: Text::translatable("multiplayer.disconnect.server_full", Vec::new()),
                    },
                    version,
                )
                .unwrap();
                assert!(
                    matches!(peer_wire.try_recv().unwrap(), Outbound::Disconnect(bytes) if bytes == expected)
                );
                assert!(!game.index.contains_key(&8));
                assert_eq!(
                    game.next_entity_id, next_entity,
                    "refusal cannot consume an entity id"
                );
                assert!(owners(&game).is_empty());
                assert!(game.owned_handoff_reserves_profile(uuid));
            }
            let rebound_target = if churn_target {
                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                let retired = world.regions.owner_of(target).unwrap();
                let current = world.regions.create();
                for offset in 1..=3 {
                    world
                        .regions
                        .get_mut(current)
                        .unwrap()
                        .sections
                        .add_ref(SectionPos::new(target.x + offset, target.z));
                }
                // Drive the same coordinator resolver used before region ticks;
                // the held player is deliberately absent from both sides.
                game.resolve_regions();
                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                assert_eq!(world.regions.owner_of(target), Some(current));
                assert!(world.regions.get(retired).is_none());
                let recycled = world.regions.create();
                assert_eq!(recycled, retired);
                let unrelated = SectionPos::new(target.x + 20, target.z);
                world
                    .regions
                    .get_mut(recycled)
                    .unwrap()
                    .sections
                    .add_ref(unrelated);
                game.resolve_regions();
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                assert_eq!(world.regions.owner_of(unrelated), Some(recycled));
                assert_eq!(world.regions.owner_of(target), Some(current));
                assert!(owners(&game).is_empty());
                assert!(positions().is_empty());
                Some((current, recycled, unrelated))
            } else {
                None
            };
            let confirm = |id| {
                GameEvent::Packet(
                    7,
                    command_timing::QueuedPacket::Ordinary(PlayPacket::ConfirmTeleport { id }),
                )
            };
            events_tx.send(confirm(1)).unwrap(); // stale even though it guesses the next sequence
            if leave {
                events_tx
                    .send(GameEvent::Left(7, "fixture disconnected between ticks".into()))
                    .unwrap();
            }
            game.tick_once(None);
            assert!(game.owned_teleport_fixture.is_none());
            assert!(!game.owned_handoff_reserves_profile(uuid));
            if leave {
                assert!(owners(&game).is_empty());
                assert!(!game.index.contains_key(&7));
                assert!(positions().is_empty());
            } else {
                let owner = game.index[&7].1;
                assert_eq!(owners(&game), [owner]);
                assert_ne!(owner, source);
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                assert_eq!(world.regions.owner_of(target), Some(owner));
                if let Some((current, recycled, unrelated)) = rebound_target {
                    assert_eq!(owner, current);
                    assert_eq!(world.regions.owner_of(unrelated), Some(recycled));
                    let former = world.regions.get(recycled).unwrap();
                    assert!(former.players.is_empty() && former.chunks.is_empty());
                }
                let arrived = game.player(7);
                assert_eq!(
                    (arrived.pos, arrived.profile.uuid, arrived.entity_id),
                    (destination, uuid, entity)
                );
                assert_eq!(arrived.inventory.get(36), Some(item));
                assert_eq!(arrived.awaiting_teleport, Some((1, game.tick)));
                assert_eq!(positions(), [(1, destination)]);
                events_tx.send(confirm(1)).unwrap();
                game.tick_once(None);
                assert!(game.player(7).awaiting_teleport.is_none());
                assert_eq!(owners(&game), [owner]);
                assert!(positions().is_empty());
            }
            if check_capacity {
                assert_eq!(game.admission_population(), 0);
                let (request, _peer_wire) = peer_join(9);
                game.join(request);
                assert!(game.index.contains_key(&9));
                assert_eq!(game.admission_population(), 1);
                assert!(owners(&game).is_empty());
            }
            drop(game);
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_teleport_retires_source_socket_view_before_destination_packets() {
        owned_teleport_socket_barriers([ProtocolVersion::V1_21_11; 3], None).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_teleport_command_replies_only_after_arrival_or_cancellation() {
        owned_teleport_socket_barriers(
            [ProtocolVersion::V1_21_11; 3],
            Some(OwnedTeleportOutcome::Arrived),
        )
        .await;
        owned_teleport_socket_barriers(
            [ProtocolVersion::V1_21_11; 3],
            Some(OwnedTeleportOutcome::Cancelled),
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_teleport_legacy_and_1_21_4_wire_preserve_retirement_before_arrival() {
        use ProtocolVersion::{V1_16_5, V1_21_4};
        for versions in [[V1_16_5, V1_21_4, V1_16_5], [V1_21_4, V1_16_5, V1_21_4]] {
            owned_teleport_socket_barriers(versions, Some(OwnedTeleportOutcome::Arrived)).await;
        }
    }

    async fn owned_teleport_socket_barriers(
        versions: [ProtocolVersion; 3],
        command: Option<OwnedTeleportOutcome>,
    ) {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::packets::{PlayC2S, PlayS2C};
        use morecore_protocol::{Reader, Write};
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
            sync::mpsc,
            time::timeout,
        };

        const DESTINATION: [f64; 3] = [1024.5, 4.0, 0.5];
        const LIMIT: Duration = Duration::from_secs(8);
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Wire {
            Position(i32, [f64; 3]),
            Spawn(i32, [f64; 3]),
            Remove(i32),
            Chunk(i32, i32),
            Center(ChunkPos),
            Forget(ChunkPos),
            CommandResult(OwnedTeleportOutcome),
        }
        fn position(reader: &mut Reader<'_>) -> [f64; 3] {
            std::array::from_fn(|_| f64::from_be_bytes(reader.bytes(8).unwrap().try_into().unwrap()))
        }
        async fn client(
            addr: std::net::SocketAddr,
            name: &'static str,
            version: ProtocolVersion,
            sender: mpsc::UnboundedSender<(&'static str, Wire)>,
        ) {
            let (mut socket, encoder, mut decoder) = connect_fixture_play(addr, name, version).await.unwrap();
            let legacy = version == ProtocolVersion::V1_16_5;
            let player_spawn = if legacy {
                PlayS2C::NamedEntitySpawn
            } else {
                PlayS2C::SpawnEntity
            };
            let notices = [OwnedTeleportOutcome::Arrived, OwnedTeleportOutcome::Cancelled].map(|result| {
                (
                    result,
                    encode(&Game::owned_teleport_result_packet(result), version).unwrap(),
                )
            });
            let mut scratch = [0; 8192];
            let mut loaded = false;
            loop {
                while let Some(packet) = decoder.next_packet().unwrap() {
                    if let Some((result, _)) = notices.iter().find(|(_, body)| body.as_slice() == &packet[..])
                    {
                        let _ = sender.send((name, Wire::CommandResult(*result)));
                        continue;
                    }
                    let mut r = Reader::new(&packet);
                    let kind = Some(r.varint().unwrap());
                    let mut reply = Vec::new();
                    if kind == PlayS2C::Position.id(version) {
                        let (id, pos) = if legacy {
                            let pos = position(&mut r);
                            r.bytes(9).unwrap(); // yaw, pitch and legacy relative flags
                            (r.varint().unwrap(), pos)
                        } else {
                            let id = r.varint().unwrap();
                            (id, position(&mut r))
                        };
                        let _ = sender.send((name, Wire::Position(id, pos)));
                        reply.write_varint(PlayC2S::TeleportConfirm.id(version).unwrap());
                        reply.write_varint(id);
                    } else if kind == player_spawn.id(version) {
                        let id = r.varint().unwrap();
                        r.bytes(16).unwrap(); // UUID
                        if !legacy {
                            r.varint().unwrap(); // entity type
                        }
                        let _ = sender.send((name, Wire::Spawn(id, position(&mut r))));
                    } else if kind == PlayS2C::EntityDestroy.id(version) {
                        let count = r.varint().unwrap();
                        for _ in 0..count {
                            let _ = sender.send((name, Wire::Remove(r.varint().unwrap())));
                        }
                    } else if kind == PlayS2C::UnloadChunk.id(version) {
                        let first = i32::from_be_bytes(r.bytes(4).unwrap().try_into().unwrap());
                        let second = i32::from_be_bytes(r.bytes(4).unwrap().try_into().unwrap());
                        assert!(r.is_empty());
                        let pos = if legacy {
                            ChunkPos::new(first, second)
                        } else {
                            ChunkPos::new(second, first)
                        };
                        let _ = sender.send((name, Wire::Forget(pos)));
                    } else if kind == PlayS2C::UpdateViewPosition.id(version) {
                        let pos = ChunkPos::new(r.varint().unwrap(), r.varint().unwrap());
                        assert!(r.is_empty());
                        let _ = sender.send((name, Wire::Center(pos)));
                    } else if kind == PlayS2C::MapChunk.id(version) {
                        let x = i32::from_be_bytes(r.bytes(4).unwrap().try_into().unwrap());
                        let z = i32::from_be_bytes(r.bytes(4).unwrap().try_into().unwrap());
                        let _ = sender.send((name, Wire::Chunk(x, z)));
                        if !legacy && !loaded {
                            loaded = true;
                            reply.write_varint(PlayC2S::PlayerLoaded.id(version).unwrap());
                        }
                    } else if kind == PlayS2C::ChunkBatchFinished.id(version) {
                        reply.write_varint(PlayC2S::ChunkBatchReceived.id(version).unwrap());
                        Write::write_f32(&mut reply, 8.0);
                    }
                    if !reply.is_empty() {
                        socket.write_all(&encoder.frame_to_vec(&reply)).await.unwrap();
                    }
                }
                let n = socket.read(&mut scratch).await.unwrap();
                if n == 0 {
                    return;
                }
                decoder.feed(&scratch[..n]);
            }
        }

        let dir =
            std::env::temp_dir().join(format!("morecore-two-phase-wire-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        let mut props = Properties::default();
        props.fill_defaults();
        let mut config = ServerConfig::from_parts(&dir, &props, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.compression_threshold = None;
        config.view_distance = 2;
        config.tick_threads = 1;
        config.single_region = false;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        if command.is_some() {
            let uuid = crate::profile::uuid_string(GameProfile::offline("sourcewatch").uuid);
            std::fs::write(
                dir.join("ops.json"),
                format!(
                    r#"[{{"uuid":"{uuid}","name":"sourcewatch","level":4,"bypassesPlayerLimit":false}}]"#
                ),
            )
            .unwrap();
        }
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = Arc::new(
            NetShared::new(
                config.clone(),
                events_tx.clone(),
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 3,
                    hide_online_players: true,
                    favicon: None,
                },
                access,
            )
            .unwrap(),
        );
        let (shutdown, shutdown_rx) = watch::channel(false);
        let mut game = Game::new(config, Arc::clone(&net), events_rx, shutdown.clone(), &dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let network = tokio::spawn(crate::net::listen(listener, net, shutdown_rx));
        let (seen_tx, mut seen_rx) = mpsc::unbounded_channel();
        let [mover_version, source_version, dest_version] = versions;
        let clients = [
            ("mover", mover_version),
            ("sourcewatch", source_version),
            ("destwatch", dest_version),
        ]
        .map(|(name, version)| tokio::spawn(client(addr, name, version, seen_tx.clone())));
        let mut baseline = Vec::new();
        let deadline = tokio::time::Instant::now() + LIMIT;
        let (mover, sourcewatch, destwatch, entity) = loop {
            assert!(
                tokio::time::Instant::now() < deadline,
                "source sockets did not establish visibility"
            );
            game.tick_once(None);
            baseline.extend(std::iter::from_fn(|| seen_rx.try_recv().ok()));
            if let (Some(mover), Some(sourcewatch), Some(destwatch)) = (
                game.find_player("mover"),
                game.find_player("sourcewatch"),
                game.find_player("destwatch"),
            ) {
                let entity = game.player(mover).entity_id;
                let old_observed = game.player(sourcewatch).entity_id;
                if [mover, sourcewatch, destwatch]
                    .iter()
                    .all(|&id| game.player(id).awaiting_teleport.is_none())
                    && baseline
                        .iter()
                        .any(|entry| matches!(entry, ("sourcewatch", Wire::Spawn(id, _)) if *id == entity))
                    && baseline
                        .iter()
                        .any(|entry| matches!(entry, ("mover", Wire::Spawn(id, _)) if *id == old_observed))
                {
                    break (mover, sourcewatch, destwatch, entity);
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let target_column = ChunkPos::from_block_coords(DESTINATION[0], DESTINATION[2]);
        let source_owner = game.index[&mover].1;
        let old_observed = game.player(sourcewatch).entity_id;
        let new_observed = game.player(destwatch).entity_id;
        assert_eq!(game.index[&sourcewatch].1, source_owner);
        game.teleport(destwatch, DESTINATION, 0.0, 0.0);
        let deadline = tokio::time::Instant::now() + LIMIT;
        loop {
            assert!(
                tokio::time::Instant::now() < deadline,
                "destination watcher never became ready"
            );
            game.tick_once(None);
            baseline.extend(std::iter::from_fn(|| seen_rx.try_recv().ok()));
            if game.index[&destwatch].1 != source_owner
                && !game.player(mover).view.has_pending()
                && game.player(destwatch).awaiting_teleport.is_none()
                && baseline.contains(&("destwatch", Wire::Chunk(target_column.x, target_column.z)))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        if command.is_some() {
            let request = || GameEvent::OwnedTeleport {
                requester: sourcewatch,
                subject: mover,
                destination: DESTINATION,
            };
            assert!(game.arm_owned_teleport_ingress(sourcewatch, mover, DESTINATION));
            game.tick_once(None); // No matching event was dequeued in the granted tick.
            events_tx.send(request()).unwrap();
            game.tick_once(None);
            assert!(game.owned_teleport_ingress.is_none());
            assert!(game.owned_teleport_fixture.is_none());
            assert_eq!(game.index[&mover].1, source_owner);

            // The identical private event has no action until this matrix
            // explicitly authorizes its exact ordinary-access session pair.
            events_tx.send(request()).unwrap();
            game.tick_once(None);
            assert!(game.owned_teleport_fixture.is_none());
            assert_eq!(game.index[&mover].1, source_owner);
            assert!(!game.arm_owned_teleport_ingress(destwatch, mover, DESTINATION));
            assert!(game.arm_owned_teleport_ingress(sourcewatch, mover, DESTINATION));
            events_tx.send(request()).unwrap();
        } else {
            game.owned_teleport_fixture = Some(OwnedTeleportFixture::Requested {
                id: mover,
                destination: DESTINATION,
                requester: None,
            });
        }
        let mut expected_forgets: Vec<_> = game.player(mover).view.sent.iter().copied().collect();
        expected_forgets.sort_unstable();
        assert!(!expected_forgets.is_empty());
        game.tick_once(None);
        assert!(!game.index.contains_key(&mover));
        assert!(game.owned_teleport_ingress.is_none());
        let departure_tick = game.tick;
        // Hold the real game at the retirement barrier until the source client
        // has read its removal. Later destination processing cannot cause it.
        let mut forgets = Vec::new();
        let mut removed = false;
        let mut reciprocal_removal = false;
        timeout(LIMIT, async {
            while !removed || !reciprocal_removal || forgets.len() < expected_forgets.len() {
                let event = seen_rx.recv().await.unwrap();
                assert!(!matches!(event, (_, Wire::CommandResult(_))), "queue acceptance is not a wire result");
                assert!(!matches!(event, ("mover", Wire::Position(_, pos)) if pos == DESTINATION));
                assert!(!matches!(event, ("destwatch", Wire::Spawn(id, pos)) if id == entity && pos == DESTINATION));
                if event == ("sourcewatch", Wire::Remove(entity)) {
                    assert!(!removed);
                    removed = true;
                }
                assert_ne!(event, ("mover", Wire::Center(target_column)), "no destination cache center in the detached tick");
                if event == ("mover", Wire::Remove(old_observed)) {
                    assert!(!reciprocal_removal);
                    reciprocal_removal = true;
                }
                if let ("mover", Wire::Forget(pos)) = event {
                    assert!(reciprocal_removal, "old player visibility must retire before old chunks on the moving socket");
                    forgets.push(pos);
                    assert!(expected_forgets.starts_with(&forgets));
                }
            }
        }).await.expect("source retirement and old chunk unloads precede destination tick");
        assert_eq!(forgets, expected_forgets);
        assert!(
            timeout(Duration::from_millis(40), async {
                loop {
                    let event = seen_rx.recv().await.unwrap();
                assert!(!matches!(event, (_, Wire::CommandResult(_))), "queue acceptance is not a wire result");
                    assert!(!matches!(event, ("mover", Wire::Position(_, pos)) if pos == DESTINATION));
                    assert!(!matches!(event, ("destwatch", Wire::Spawn(id, pos)) if id == entity && pos == DESTINATION));
                    assert_ne!(event, ("sourcewatch", Wire::Remove(entity)));
                    assert_ne!(event, ("mover", Wire::Remove(old_observed)));
                    assert_ne!(event, ("mover", Wire::Center(target_column)));
                    assert!(!matches!(event, ("mover", Wire::Forget(_))), "old chunks must not be retired twice");
                }
            }).await.is_err(),
            "hold the coordinator with no destination tick"
        );
        assert_eq!(game.tick, departure_tick);
        if command == Some(OwnedTeleportOutcome::Cancelled) {
            events_tx
                .send(GameEvent::Left(
                    mover,
                    "owned request cancelled in transit".into(),
                ))
                .unwrap();
            game.tick_once(None);
            assert_eq!(game.tick, departure_tick + 1);
            assert!(!game.index.contains_key(&mover));
            assert!(game.owned_teleport_fixture.is_none());
            let mut results = Vec::new();
            let deadline = tokio::time::Instant::now() + LIMIT;
            while results.is_empty() {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "requester never received cancellation"
                );
                game.tick_once(None);
                tokio::time::sleep(Duration::from_millis(10)).await;
                while let Ok(event) = seen_rx.try_recv() {
                    assert!(!matches!(event, ("mover", Wire::Position(_, pos)) if pos == DESTINATION));
                    assert!(
                        !matches!(event, ("destwatch", Wire::Spawn(id, pos)) if id == entity && pos == DESTINATION)
                    );
                    assert_ne!(event, ("mover", Wire::Center(target_column)));
                    assert_ne!(event, ("mover", Wire::Remove(old_observed)));
                    if matches!(event, (_, Wire::CommandResult(_))) {
                        results.push(event);
                    }
                }
            }
            // A repeated close and further ticks cannot complete the command again.
            events_tx
                .send(GameEvent::Left(mover, "second owned close".into()))
                .unwrap();
            for _ in 0..20 {
                game.tick_once(None);
                tokio::time::sleep(Duration::from_millis(2)).await;
                while let Ok(event) = seen_rx.try_recv() {
                    assert!(!matches!(event, ("mover", Wire::Position(_, pos)) if pos == DESTINATION));
                    assert!(
                        !matches!(event, ("destwatch", Wire::Spawn(id, pos)) if id == entity && pos == DESTINATION)
                    );
                    assert_ne!(event, ("mover", Wire::Center(target_column)));
                    assert_ne!(event, ("mover", Wire::Remove(old_observed)));
                    if matches!(event, (_, Wire::CommandResult(_))) {
                        results.push(event);
                    }
                }
            }
            assert_eq!(
                results,
                [(
                    "sourcewatch",
                    Wire::CommandResult(OwnedTeleportOutcome::Cancelled)
                )]
            );
            shutdown.send(true).unwrap();
            timeout(Duration::from_secs(5), network).await.unwrap().unwrap();
            for client in clients {
                client.abort();
            }
            drop(game);
            std::fs::remove_dir_all(dir).unwrap();
            return;
        }
        game.tick_once(None);
        assert_eq!(game.tick, departure_tick + 1);
        assert_eq!(game.index[&mover], game.index[&destwatch]);

        let mut arrival = Vec::new();
        let deadline = tokio::time::Instant::now() + LIMIT;
        while !arrival.contains(&("destwatch", Wire::Spawn(entity, DESTINATION)))
            || !arrival.contains(&("mover", Wire::Chunk(target_column.x, target_column.z)))
            || !arrival.contains(&("mover", Wire::Spawn(new_observed, DESTINATION)))
            || game
                .index
                .get(&mover)
                .is_none_or(|_| game.player(mover).awaiting_teleport.is_some())
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "destination socket did not complete handoff"
            );
            game.tick_once(None);
            tokio::time::sleep(Duration::from_millis(10)).await;
            arrival.extend(std::iter::from_fn(|| seen_rx.try_recv().ok()));
        }
        assert_eq!(game.index[&mover], game.index[&destwatch]);
        assert_eq!(game.player(mover).entity_id, entity);
        for _ in 0..20 {
            game.tick_once(None);
            tokio::time::sleep(Duration::from_millis(2)).await;
            arrival.extend(std::iter::from_fn(|| seen_rx.try_recv().ok()));
        }
        let positions: Vec<_> = arrival
            .iter()
            .enumerate()
            .filter_map(|(i, event)| {
                matches!(event, ("mover", Wire::Position(_, pos)) if *pos == DESTINATION).then_some(i)
            })
            .collect();
        let center = arrival
            .iter()
            .position(|event| *event == ("mover", Wire::Chunk(target_column.x, target_column.z)))
            .unwrap();
        let cache_centers: Vec<_> = arrival
            .iter()
            .enumerate()
            .filter_map(|(i, event)| (*event == ("mover", Wire::Center(target_column))).then_some(i))
            .collect();
        let reciprocal_spawns: Vec<_> = arrival
            .iter()
            .enumerate()
            .filter_map(|(i, event)| {
                (*event == ("mover", Wire::Spawn(new_observed, DESTINATION))).then_some(i)
            })
            .collect();
        assert_eq!(positions.len(), 1);
        assert_eq!(cache_centers.len(), 1);
        assert_eq!(reciprocal_spawns.len(), 1);
        assert!(
            positions[0] < cache_centers[0] && cache_centers[0] < center && center < reciprocal_spawns[0],
            "mover must receive position, cache center, destination terrain, then reciprocal spawn"
        );
        assert!(!arrival.contains(&("mover", Wire::Remove(old_observed))));
        assert!(
            !arrival
                .iter()
                .any(|e| matches!(e, ("mover", Wire::Spawn(id, _)) if *id == old_observed))
        );
        assert_eq!(
            arrival
                .iter()
                .filter(|&&e| e == ("destwatch", Wire::Spawn(entity, DESTINATION)))
                .count(),
            1
        );
        assert!(
            !arrival
                .iter()
                .any(|event| matches!(event, ("mover", Wire::Forget(_))))
        );
        assert!(
            !arrival.contains(&("sourcewatch", Wire::Remove(entity))),
            "source removal cannot repeat"
        );
        let replies: Vec<_> = arrival
            .iter()
            .copied()
            .filter(|event| matches!(event, (_, Wire::CommandResult(_))))
            .collect();
        if let Some(result) = command {
            assert_eq!(replies, [("sourcewatch", Wire::CommandResult(result))]);
        } else {
            assert!(replies.is_empty());
        }
        assert!(clients.iter().all(|client| !client.is_finished()));
        shutdown.send(true).unwrap();
        timeout(Duration::from_secs(5), network).await.unwrap().unwrap();
        for client in clients {
            client.abort();
        }
        drop(game);
        std::fs::remove_dir_all(dir).unwrap();
    }

    enum OwnedHandoffEnding {
        Arrive,
        ArriveWithManualSave,
        Disconnect,
        TargetGone,
        Shutdown,
    }

    #[test]
    fn persistent_owned_handoff_disconnect_finalizes_one_source_logout() {
        persistent_owned_handoff_checkpoint(OwnedHandoffEnding::Disconnect);
    }

    #[test]
    fn persistent_owned_handoff_checkpoints_destination_without_source_logout() {
        persistent_owned_handoff_checkpoint(OwnedHandoffEnding::Arrive);
    }

    #[test]
    fn persistent_owned_handoff_graceful_stop_drains_detached_source_player() {
        persistent_owned_handoff_checkpoint(OwnedHandoffEnding::Shutdown);
    }

    #[test]
    fn persistent_owned_handoff_save_all_waits_for_destination_owner() {
        persistent_owned_handoff_checkpoint(OwnedHandoffEnding::ArriveWithManualSave);
    }

    #[test]
    fn persistent_owned_handoff_lost_target_saves_source_without_publication() {
        persistent_owned_handoff_checkpoint(OwnedHandoffEnding::TargetGone);
    }

    fn persistent_owned_handoff_checkpoint(ending: OwnedHandoffEnding) {
        let manual_save = matches!(ending, OwnedHandoffEnding::ArriveWithManualSave);
        let leave = matches!(
            ending,
            OwnedHandoffEnding::Disconnect | OwnedHandoffEnding::Shutdown | OwnedHandoffEnding::TargetGone
        );
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{
            access::AccessControl,
            outbound::{ConnState, Outbound, PlayerConn},
            status::StatusStatic,
        };
        use morecore_protocol::packets::play::ItemStack;

        let dir =
            std::env::temp_dir().join(format!("morecore-two-phase-save-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        let mut props = Properties::default();
        props.fill_defaults();
        let mut config = ServerConfig::from_parts(&dir, &props, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.persistent_world = true;
        config.single_region = false;
        config.dimension = Dimension::Overworld;
        config.autosave_interval_ticks = 40;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = NetShared::new(
            config.clone(),
            events_tx.clone(),
            StatusStatic {
                motd: Text::literal("test"),
                max_players: 1,
                hide_online_players: true,
                favicon: None,
            },
            access,
        )
        .unwrap();
        let (shutdown, _) = watch::channel(false);
        let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();

        let source = [0.5, 4.0, 0.5];
        let destination = [1024.5, 4.0, 0.5];
        let mut player = tracker::tests::player(7, source, 2);
        let uuid = player.profile.uuid;
        let stone = morecore_data::item_by_name("stone").unwrap();
        let (wire, mut outbound) = tokio::sync::mpsc::unbounded_channel();
        player.conn = PlayerConn::new(wire, Arc::new(ConnState::new()), player.version, 1 << 20);
        player.inventory.set_known(36, Some(ItemStack::new(stone, 1)));
        let record = PersistentPlayer::from_live(&player, Dimension::Overworld.key()).unwrap();
        let older = record.snapshot(&player, Dimension::Overworld.key()).unwrap();
        game.player_io.as_mut().unwrap().queue_save(older);
        let playerdata = dir.join(persistent_level::WORLD_DIRECTORY).join("playerdata");
        let drain = |game: &mut Game| {
            let io = game.player_io.as_mut().unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !io.participant_is_drained(uuid) {
                assert!(
                    Instant::now() < deadline,
                    "player checkpoint never became durable"
                );
                assert!(io.advance().unwrap().is_empty());
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        if !leave {
            drain(&mut game);
            let before = PlayerData::load(&playerdata, uuid).unwrap().unwrap();
            assert_eq!(before.position, source);
            assert_eq!(before.inventory.get(36), Some(ItemStack::new(stone, 1)));
        }
        player.inventory.set_known(36, Some(ItemStack::new(stone, 3)));
        let due = if manual_save {
            10_000
        } else if leave {
            20
        } else {
            game.tick + 2
        };
        game.player_records.insert(
            7,
            OnlineRecord {
                data: record,
                checkpoint_at: due,
            },
        );
        game.autosave.schedule(due, 7);

        let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
        let origin = SectionPos::of(player.chunk());
        let target = SectionPos::of(ChunkPos::from_block_coords(destination[0], destination[2]));
        for section in [origin, target] {
            let owner = world.regions.create();
            world.regions.get_mut(owner).unwrap().sections.add_ref(section);
        }
        world.regions.resolve(0);
        let owner = world.add_player(player);
        game.index.insert(7, (Dimension::Overworld, owner));

        game.owned_teleport_fixture = Some(OwnedTeleportFixture::Requested {
            id: 7,
            destination,
            requester: None,
        });
        game.tick_once(None);
        assert!(matches!(
            &game.owned_teleport_fixture,
            Some(OwnedTeleportFixture::Detached { .. })
        ));
        assert!(!game.index.contains_key(&7));
        assert!(
            game.player_records.contains_key(&7),
            "handoff is not an implicit logout"
        );
        let verify_saved = |expected| {
            let saved = PlayerData::load(&playerdata, uuid).unwrap().unwrap();
            assert_eq!(saved.position, expected);
            assert_eq!(saved.dimension, Dimension::Overworld.key());
            assert_eq!(saved.inventory.get(36), Some(ItemStack::new(stone, 3)));
            let profiles = std::fs::read_dir(&playerdata)
                .unwrap()
                .filter(|entry| {
                    entry
                        .as_ref()
                        .unwrap()
                        .path()
                        .extension()
                        .is_some_and(|ext| ext == "dat")
                })
                .count();
            assert_eq!(profiles, 1);
            std::fs::remove_dir_all(dir).unwrap();
        };
        let mut assert_no_arrival_packets = || {
            let mut kicks = 0;
            while let Ok(message) = outbound.try_recv() {
                match message {
                    Outbound::Disconnect(_) => kicks += 1,
                    Outbound::Packet(bytes) => {
                        let mut reader = morecore_protocol::Reader::new(&bytes);
                        assert_ne!(
                            Some(reader.varint().unwrap()),
                            morecore_data::packets::PlayS2C::Position.id(ProtocolVersion::CANONICAL),
                            "a cancelled transfer cannot publish a destination position"
                        );
                    }
                    _ => {}
                }
            }
            assert_eq!(kicks, 1, "the detached socket closes exactly once");
        };
        if matches!(ending, OwnedHandoffEnding::Shutdown) {
            assert!(!game.player_io.as_ref().unwrap().participant_is_drained(uuid));
            events_tx.send(GameEvent::Shutdown).unwrap();
            game.run().unwrap();
            assert_no_arrival_packets();
            verify_saved(source);
            return;
        }
        if leave {
            assert!(
                !game.player_io.as_ref().unwrap().participant_is_drained(uuid),
                "older checkpoint is admitted"
            );
            let target_gone = matches!(ending, OwnedHandoffEnding::TargetGone);
            if target_gone {
                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                let former = world.regions.owner_of(target).unwrap();
                world.regions.get_mut(former).unwrap().sections.remove_ref(target);
                game.resolve_regions();
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                assert!(world.regions.owner_of(target).is_none());
                assert!(world.regions.get(former).is_none());
            } else {
                events_tx
                    .send(GameEvent::Left(7, "lost in transit".into()))
                    .unwrap();
                events_tx
                    .send(GameEvent::Left(7, "duplicate leave".into()))
                    .unwrap();
            }
            game.tick_once(None);
            if target_gone {
                assert_no_arrival_packets();
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                assert!(world.regions.owner_of(target).is_none());
                assert!(world.regions.iter().all(|(_, region)| {
                    !region
                        .chunks
                        .is_loaded(ChunkPos::from_block_coords(destination[0], destination[2]))
                }));
                // A reader may still report closing the kicked transport.
                events_tx
                    .send(GameEvent::Left(7, "closed after refusal".into()))
                    .unwrap();
                game.tick_once(None);
            }
            assert!(!game.stopping);
            assert!(game.owned_teleport_fixture.is_none());
            assert!(!game.index.contains_key(&7));
            assert!(!game.player_records.contains_key(&7));
            assert!(game.autosave.take_due(u64::MAX).is_none());
            assert!(game.players().all(|p| p.id != 7));
        } else {
            assert!(game.player_io.as_ref().unwrap().participant_is_drained(uuid));
            let departure_tick = game.tick;
            if manual_save {
                assert!(
                    game.request_save_all(commands::Source::Console)
                        .unwrap()
                        .contains("queued")
                );
                // Exercise the real checkpoint consumer while the coordinator
                // is paused between the two owned transfer barriers.
                game.advance_save_all().unwrap();
                assert_eq!(
                    game.manual_checkpoint
                        .as_ref()
                        .unwrap()
                        .pending_players
                        .iter()
                        .copied()
                        .collect::<Vec<_>>(),
                    [7]
                );
                assert!(game.player_io.as_ref().unwrap().participant_is_drained(uuid));
                assert!(!game.index.contains_key(&7));
            }
            let during = PlayerData::load(&playerdata, uuid).unwrap().unwrap();
            assert_eq!(during.position, source);
            assert_eq!(during.inventory.get(36), Some(ItemStack::new(stone, 1)));
            game.tick_once(None);
            assert_eq!(game.tick, departure_tick + 1);
            assert!(!game.stopping);
            assert!(game.owned_teleport_fixture.is_none());
            let (dimension, new_owner) = game.index[&7];
            assert_eq!(dimension, Dimension::Overworld);
            assert_ne!(new_owner, owner);
            let world = game.worlds[dimension as usize].as_ref().unwrap();
            assert_eq!(world.regions.owner_of(target), Some(new_owner));
            assert_eq!(
                world
                    .regions
                    .iter()
                    .filter(|(_, r)| r.player_index(7).is_some())
                    .count(),
                1
            );
            assert_eq!(game.player(7).inventory.get(36), Some(ItemStack::new(stone, 3)));
            assert_eq!(game.player_records.len(), 1);
            let next_checkpoint = if manual_save {
                due
            } else {
                due + game.config.autosave_interval_ticks
            };
            assert_eq!(game.player_records[&7].checkpoint_at, next_checkpoint);
            if manual_save {
                assert!(
                    game.manual_checkpoint
                        .as_ref()
                        .unwrap()
                        .pending_players
                        .is_empty()
                );
            }
            assert!(game.player_io.as_ref().unwrap().has_pending_writes());
            let (teleport_id, _) = game.player(7).awaiting_teleport.unwrap();
            events_tx
                .send(GameEvent::Packet(
                    7,
                    command_timing::QueuedPacket::Ordinary(PlayPacket::ConfirmTeleport { id: teleport_id }),
                ))
                .unwrap();
            game.tick_once(None);
            assert!(game.player(7).awaiting_teleport.is_none());
            drain(&mut game);
            game.tick_once(None);
            if manual_save {
                let deadline = Instant::now() + Duration::from_secs(5);
                while game.manual_checkpoint.is_some() {
                    assert!(
                        Instant::now() < deadline,
                        "save-all did not finish its acknowledged writes"
                    );
                    game.tick_once(None);
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(!game.stopping);
            }
            assert!(game.player_io.as_ref().unwrap().participant_is_drained(uuid));
            assert_eq!(game.player_records[&7].checkpoint_at, next_checkpoint);
        }
        game.player_io.take().unwrap().finish().unwrap();
        drop(game);
        verify_saved(if leave { source } else { destination });
    }

    #[test]
    fn region_tick_fault_shuts_down_without_persisting_partially_edited_region() {
        for tick_threads in [1, 2] {
            region_tick_fault_joins_siblings_without_staging_snapshots(tick_threads);
        }
    }

    fn region_tick_fault_joins_siblings_without_staging_snapshots(tick_threads: usize) {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};

        use std::sync::atomic::{AtomicUsize, Ordering};
        static MUTATED: AtomicUsize = AtomicUsize::new(0);
        static WORKERS: AtomicUsize = AtomicUsize::new(0);
        MUTATED.store(0, Ordering::Relaxed);
        WORKERS.store(0, Ordering::Relaxed);

        let dir = std::env::temp_dir().join(format!("morecore-fault-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let properties = Properties::default();
        let mut config = ServerConfig::from_parts(&dir, &properties, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.persistent_world = true;
        config.single_region = false;
        config.tick_threads = tick_threads;
        config.dimension = Dimension::Overworld;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = NetShared::new(
            config.clone(),
            events_tx,
            StatusStatic {
                motd: Text::literal("test"),
                max_players: 0,
                hide_online_players: true,
                favicon: None,
            },
            access,
        )
        .unwrap();
        let (shutdown, shutdown_rx) = watch::channel(false);
        let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();
        let root = dir.join(persistent_level::WORLD_DIRECTORY);
        let level = std::fs::read(root.join("level.dat")).unwrap();
        let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
        let failed = BlockPos::new(8, 24, 8);
        let healthy = BlockPos::new(1032, 24, 8);
        let seed_region = |world: &mut WorldRuntime, pos: BlockPos| {
            let id = world.regions.create();
            let region = world.regions.get_mut(id).unwrap();
            region.sections.add_ref(SectionPos::of(pos.chunk()));
            assert!(region.chunks.load(pos.chunk(), 0, &world.info));
            id
        };
        let id = seed_region(world, failed);
        assert_ne!(id, seed_region(world, healthy));
        game.inject_region_tick_fault = Some(|r, ctx| {
            let failed = BlockPos::new(8, 24, 8);
            let healthy = BlockPos::new(1032, 24, 8);
            let (pos, bit) = if r.chunks.loaded_terrain_block(failed).is_some() {
                (failed, 1)
            } else {
                (healthy, 2)
            };
            let stone = morecore_data::BlockState::parse("stone").unwrap();
            assert!(r.set_block(pos, stone, ctx).is_some());
            assert_eq!(r.chunks.loaded_terrain_block(pos), Some(stone));
            MUTATED.fetch_or(bit, Ordering::Relaxed);
            if let Some(index) = rayon::current_thread_index() {
                assert!(index < 2);
                WORKERS.fetch_or(1 << index, Ordering::Relaxed);
            }
            if bit == 1 {
                std::panic::panic_any("injected partial terrain mutation");
            }
        });
        let error = game.run().unwrap_err();
        assert_eq!(MUTATED.load(Ordering::Relaxed), 3, "healthy sibling must finish");
        assert_eq!(WORKERS.load(Ordering::Relaxed) != 0, tick_threads == 2);
        let fault = error
            .get_ref()
            .unwrap()
            .downcast_ref::<region_tick_fault::RegionTickFailure>()
            .unwrap();
        assert_eq!(
            fault.0,
            [region_tick_fault::RegionTickFault {
                tick: 1,
                dimension: Dimension::Overworld,
                region: id
            }]
        );
        assert!(*shutdown_rx.borrow());
        assert_eq!(std::fs::read(root.join("level.dat")).unwrap(), level);
        let mut disk = world_disk::WorldDisk::open(&root).unwrap();
        for pos in [failed, healthy] {
            assert!(
                disk.load_chunk(
                    pos.chunk(),
                    Dimension::Overworld.min_y(),
                    Dimension::Overworld.height(),
                    morecore_world::FlatSettings::default().biome,
                )
                .unwrap()
                .is_none(),
                "safe-stop does not stage new snapshots",
            );
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum RegionalActorDeparture {
        Disconnect,
        ChangeDimension,
        SameWorldHandoff,
        BridgeSplit,
        EndPortal,
        WatcherRoundTrip,
        WatcherLosesStepDestination,
        Expire,
        ExpireArmed,
    }

    /// Local fixture login, leaving any buffered Play packets with the caller.
    async fn connect_fixture_play(
        addr: std::net::SocketAddr,
        name: &str,
        version: ProtocolVersion,
    ) -> Option<(
        tokio::net::TcpStream,
        FrameEncoder,
        morecore_protocol::frame::FrameDecoder,
    )> {
        use morecore_data::packets::{ConfigurationC2S, ConfigurationS2C, LoginC2S, LoginS2C};
        use morecore_protocol::{Reader, Write, frame::FrameDecoder};
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpStream,
        };

        assert!(addr.ip().is_loopback());
        let mut socket = TcpStream::connect(addr).await.unwrap();
        let encoder = FrameEncoder::new(None, 4);
        let mut handshake = vec![0];
        handshake.write_varint(version.protocol());
        handshake.write_string("127.0.0.1");
        Write::write_u16(&mut handshake, addr.port());
        handshake.write_varint(2);
        socket.write_all(&encoder.frame_to_vec(&handshake)).await.unwrap();
        let mut login = vec![0];
        login.write_string(name);
        let modern = version.has_configuration_state();
        if modern {
            login.write_uuid(crate::profile::GameProfile::offline(name).uuid);
        }
        socket.write_all(&encoder.frame_to_vec(&login)).await.unwrap();
        let mut decoder = FrameDecoder::new();
        let mut scratch = [0; 8192];
        #[derive(PartialEq, Eq)]
        enum Phase {
            Login,
            Configuration,
        }
        let mut phase = Phase::Login;
        let mut selected_pack = false;
        let mut saw_registry = false;
        loop {
            while let Some(packet) = decoder.next_packet().unwrap() {
                let mut r = Reader::new(&packet);
                let id = Some(r.varint().unwrap());
                if phase == Phase::Login {
                    assert_eq!(id, LoginS2C::Success.id(version));
                    if modern {
                        let mut reply = Vec::new();
                        reply.write_varint(LoginC2S::LoginAcknowledged.id(version).unwrap());
                        socket.write_all(&encoder.frame_to_vec(&reply)).await.unwrap();
                        phase = Phase::Configuration;
                    } else {
                        return Some((socket, encoder, decoder));
                    }
                    continue;
                }
                if phase == Phase::Configuration {
                    let mut reply = Vec::new();
                    if id == ConfigurationS2C::SelectKnownPacks.id(version) {
                        let mut known = Vec::new();
                        known.write_varint(1);
                        known.write_string("minecraft");
                        known.write_string("core");
                        known.write_string(version.name());
                        assert!(!selected_pack && r.rest() == known);
                        selected_pack = true;
                        reply.write_varint(ConfigurationC2S::SelectKnownPacks.id(version).unwrap());
                        reply.extend_from_slice(&known);
                    } else if id == ConfigurationS2C::RegistryData.id(version) {
                        saw_registry = true;
                        continue;
                    } else if id == ConfigurationS2C::FinishConfiguration.id(version) {
                        assert!(selected_pack && saw_registry && r.is_empty());
                        reply.write_varint(ConfigurationC2S::FinishConfiguration.id(version).unwrap());
                        socket.write_all(&encoder.frame_to_vec(&reply)).await.unwrap();
                        return Some((socket, encoder, decoder));
                    } else {
                        continue;
                    }
                    socket.write_all(&encoder.frame_to_vec(&reply)).await.unwrap();
                    continue;
                }
            }
            let n = socket.read(&mut scratch).await.unwrap();
            if n == 0 {
                return None;
            }
            decoder.feed(&scratch[..n]);
        }
    }

    mod owned_dialogue {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/support/owned_dialogue.rs"
        ));
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum FixtureOutcome {
        Handled,
        Denied,
    }

    fn deliver_owned_fixture_reply(
        game: &mut Game,
        pending: &mut [Option<OwnedFixtureIngress>],
        ticket: usize,
        label: OwnedFixtureLabel,
        outcome: FixtureOutcome,
    ) -> bool {
        let Some(slot) = ticket.checked_sub(1).and_then(|i| pending.get_mut(i)) else {
            return false;
        };
        let Some(req) = *slot else {
            return false;
        };
        if req.label != label || req.operator != (outcome == FixtureOutcome::Handled) {
            return false;
        }
        *slot = None;
        if game.stopping || !game.index.contains_key(&req.id) {
            return false;
        }
        let player = game.player(req.id);
        if player.profile.uuid != req.uuid
            || (req.operator && (player.op_level < 2 || game.net.access.operator_level(req.uuid) < 2))
        {
            return false;
        }
        let verdict = match outcome {
            FixtureOutcome::Handled => "handled",
            FixtureOutcome::Denied => "denied",
        };
        game.send_message(
            req.id,
            Text::literal(format!("owned-transport {ticket} {} {verdict}", label.as_str())),
        );
        true
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum OwnedFixtureMode {
        Capture,
        SyntheticReplies,
        PaperReplies,
        OwnedJavaReplies,
        RegionalChickenDenied,
        RegionalChickenStep,
        Snowball,
        SnowballObserver,
        SnowballObserverViewLoss,
        CowMilk,
        ChickenEgg,
        SparChickenHeal,
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_chicken_command_refuses_default_offline_operator_without_mutation() {
        capture_owned_command_loopback(OwnedFixtureMode::RegionalChickenDenied).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_chicken_command_schedules_exact_local_canary_step() {
        capture_owned_command_loopback(OwnedFixtureMode::RegionalChickenStep).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cow_milking_loopback_requires_opt_in_and_exact_creating_operator() {
        capture_owned_command_loopback(OwnedFixtureMode::CowMilk).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_local_snowball_charges_only_one_authorized_main_hand_item() {
        capture_owned_command_loopback(OwnedFixtureMode::Snowball).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_local_snowball_reaches_one_eligible_observer() {
        capture_owned_command_loopback(OwnedFixtureMode::SnowballObserver).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_local_snowball_observer_view_loss_removes_without_replay() {
        capture_owned_command_loopback(OwnedFixtureMode::SnowballObserverViewLoss).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn diagnostic_chicken_egg_follows_one_owned_tcp_seed_feed() {
        capture_owned_command_loopback(OwnedFixtureMode::ChickenEgg).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn diagnostic_spar_chicken_owned_tcp_seed_heals_only_while_wounded() {
        capture_owned_command_loopback(OwnedFixtureMode::SparChickenHeal).await;
    }

    async fn capture_owned_command_loopback(mode: OwnedFixtureMode) -> Vec<(&'static str, bool)> {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::packets::{PlayC2S, PlayS2C};
        use morecore_protocol::{Reader, Write};
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
            time::timeout,
        };

        let dir =
            std::env::temp_dir().join(format!("morecore-owned-ingress-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        let mut ops = ops::Ops::default();
        ops.set(
            crate::profile::GameProfile::offline("fixtureop").uuid,
            "fixtureop",
            Some(4),
        );
        if matches!(
            mode,
            OwnedFixtureMode::CowMilk
                | OwnedFixtureMode::SnowballObserver
                | OwnedFixtureMode::SnowballObserverViewLoss
        ) {
            ops.set(
                crate::profile::GameProfile::offline("fixtureguest").uuid,
                "fixtureguest",
                Some(if mode == OwnedFixtureMode::CowMilk { 3 } else { 4 }),
            );
        }
        std::fs::write(dir.join("ops.json"), ops.encode().unwrap()).unwrap();
        let mut props = Properties::default();
        props.fill_defaults();
        let mut config = ServerConfig::from_parts(&dir, &props, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.compression_threshold = None;
        config.view_distance = 2;
        config.tick_threads = 1;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = Arc::new(
            NetShared::new(
                config.clone(),
                events_tx,
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 2,
                    hide_online_players: true,
                    favicon: None,
                },
                access,
            )
            .unwrap(),
        );
        let (shutdown, shutdown_rx) = watch::channel(false);
        let mut game = Game::new(config, Arc::clone(&net), events_rx, shutdown.clone(), &dir).unwrap();
        let deliver = matches!(
            mode,
            OwnedFixtureMode::SyntheticReplies
                | OwnedFixtureMode::PaperReplies
                | OwnedFixtureMode::OwnedJavaReplies
        );
        let (sent, captured) = crossbeam_channel::bounded(if deliver { 5 } else { 3 });
        game.owned_command_ingress = Some(sent);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let network = tokio::spawn(crate::net::listen(listener, net, shutdown_rx));

        let mut observed = Vec::new();
        let mut clients = Vec::new();
        for (name, commands) in [
            ("fixtureguest", &["VAULT-REPORT"][..]),
            (
                "fixtureop",
                if deliver {
                    &["vault-info", "vault-report", "vault-report", "vault-report"][..]
                } else {
                    &["vault-info", "vault-report"][..]
                },
            ),
        ] {
            let client = tokio::spawn(async move {
                let version = ProtocolVersion::V1_21_11;
                let (mut socket, encoder, decoder) = connect_fixture_play(addr, name, version).await.unwrap();
                for command in commands {
                    let mut frame = Vec::new();
                    frame.write_varint(PlayC2S::ChatCommand.id(version).unwrap());
                    frame.write_string(command);
                    socket.write_all(&encoder.frame_to_vec(&frame)).await.unwrap();
                }
                (socket, decoder)
            });
            let expected = observed.len() + commands.len();
            for _ in 0..500 {
                game.tick_once(None);
                observed.extend(captured.try_iter());
                if observed.len() >= expected {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_eq!(
                observed.len(),
                expected,
                "missing or duplicate command capture for {name}"
            );
            let socket = timeout(Duration::from_secs(5), client).await.unwrap().unwrap();
            clients.push(socket);
        }
        if deliver {
            use FixtureOutcome::{Denied, Handled};
            use OwnedFixtureLabel::{Info, Report};
            let mut pending = observed.iter().copied().map(Some).collect::<Vec<_>>();
            for invalid_ticket in [0, pending.len() + 1, usize::MAX] {
                assert!(!deliver_owned_fixture_reply(
                    &mut game,
                    &mut pending,
                    invalid_ticket,
                    Info,
                    Handled
                ));
            }
            assert!(pending.iter().all(Option::is_some));
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                1,
                Info,
                Denied
            ));
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                1,
                Report,
                Handled
            ));
            let mut replies = [(1, Report, Denied), (2, Info, Handled), (3, Report, Handled)];
            if matches!(
                mode,
                OwnedFixtureMode::PaperReplies | OwnedFixtureMode::OwnedJavaReplies
            ) {
                let requests = std::array::from_fn::<_, 4, _>(|index| {
                    if index == 3 {
                        // Retirement is a harness control, never a reply to the fourth Play command.
                        return "4 vault-report retired".to_owned();
                    }
                    let ingress = observed[index];
                    let role = if ingress.operator { "owner" } else { "guest" };
                    format!("{} {} {role}", index + 1, ingress.label.as_str())
                });
                let mut worker = tokio::task::spawn_blocking(move || {
                    let frames = requests.each_ref().map(String::as_str);
                    if mode == OwnedFixtureMode::OwnedJavaReplies {
                        owned_dialogue::run_fixture_dialogue(frames)
                    } else {
                        owned_dialogue::run_owned_dialogue(frames)
                    }
                });
                let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
                let actual = loop {
                    tokio::select! {
                        report = &mut worker => break report.unwrap(),
                        () = tokio::time::sleep(Duration::from_millis(50)) => {
                            assert!(tokio::time::Instant::now() < deadline, "Paper fixture timed out");
                            game.tick_once(None);
                        }
                    }
                };
                assert_eq!(actual.len(), 4);
                assert_eq!(actual[3], "OWNED 4 UNKNOWN vault-report");
                for (index, line) in actual[..3].iter().enumerate() {
                    let mut fields = line.split(' ');
                    assert_eq!(fields.next(), Some("OWNED"));
                    let ticket: usize = fields.next().unwrap().parse().unwrap();
                    assert_eq!(ticket, index + 1);
                    let outcome = match fields.next() {
                        Some("DENIED") => Denied,
                        Some("HANDLED") => Handled,
                        _ => panic!("unexpected Paper fixture outcome"),
                    };
                    let label = match fields.next() {
                        Some("vault-info") => Info,
                        Some("vault-report") => Report,
                        _ => panic!("unexpected Paper fixture label"),
                    };
                    assert!(fields.next().is_none());
                    replies[index] = (ticket, label, outcome);
                }
            }
            // Transport delivery order is deliberately distinct from Java batch order.
            for index in [2, 0, 1] {
                let (ticket, label, outcome) = replies[index];
                assert!(deliver_owned_fixture_reply(
                    &mut game,
                    &mut pending,
                    ticket,
                    label,
                    outcome
                ));
            }
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                2,
                Info,
                Handled
            ));

            // The fifth Play request was accepted while the live socket was
            // operator. Change the durable access snapshot through the normal
            // console command while the Game's cached operator level is stale.
            let revoked = observed[4];
            assert!(revoked.operator);
            assert_eq!(revoked.id, observed[3].id);
            commands::run(&mut game, commands::Source::Console, "deop fixtureop");
            timeout(Duration::from_secs(5), async {
                while game.net.access.operator_level(revoked.uuid) != 0 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("deop did not publish its access snapshot");
            assert!(game.index.contains_key(&revoked.id));
            assert!(game.player(revoked.id).op_level >= 2);
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                5,
                Report,
                Handled
            ));
            assert!(pending[4].is_none());
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                5,
                Report,
                Handled
            ));

            // Queued SystemChat is written at the normal end-of-tick flush.
            game.tick_once(None);

            for ((socket, decoder), expected) in clients.iter_mut().zip([
                &["owned-transport 1 vault-report denied"][..],
                &[
                    "owned-transport 3 vault-report handled",
                    "owned-transport 2 vault-info handled",
                ][..],
            ]) {
                let mut seen = Vec::new();
                let mut scratch = [0; 8192];
                let version = ProtocolVersion::V1_21_11;
                let mut deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                loop {
                    while let Some(packet) = decoder.next_packet().unwrap() {
                        let mut reader = Reader::new(&packet);
                        if Some(reader.varint().unwrap()) != PlayS2C::SystemChat.id(version) {
                            continue;
                        }
                        let payload = String::from_utf8_lossy(reader.rest());
                        if payload.contains("owned-transport ") {
                            let next = expected.get(seen.len()).expect("unexpected private response");
                            assert!(payload.contains(*next), "misrouted reply: {payload}");
                            seen.push(*next);
                            if seen.len() == expected.len() {
                                deadline = tokio::time::Instant::now() + Duration::from_millis(100);
                            }
                        }
                    }
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    let Ok(result) = timeout(remaining, socket.read(&mut scratch)).await else {
                        break;
                    };
                    let bytes = result.unwrap();
                    assert_ne!(bytes, 0);
                    decoder.feed(&scratch[..bytes]);
                }
                assert_eq!(seen.as_slice(), expected);
            }

            // Restore permission so the reconnect negative below isolates
            // connection identity rather than failing merely because of deop.
            commands::run(&mut game, commands::Source::Console, "op fixtureop");
            timeout(Duration::from_secs(5), async {
                while game.net.access.operator_level(revoked.uuid) < 2 {
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("op did not restore its access snapshot");

            // A pending success cannot outlive its original connection.
            game.remove_player(observed[3].id, "fixture disconnect", None);
            // A replacement session has the same UUID but a different indexed ID.
            let (mut replacement, mut replacement_decoder) = {
                let replacement = tokio::spawn(async move {
                    let (socket, _, decoder) =
                        connect_fixture_play(addr, "fixtureop", ProtocolVersion::V1_21_11)
                            .await
                            .unwrap();
                    (socket, decoder)
                });
                for _ in 0..500 {
                    game.tick_once(None);
                    if replacement.is_finished() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                timeout(Duration::from_secs(5), replacement)
                    .await
                    .unwrap()
                    .unwrap()
            };
            let old = observed[3];
            assert!(!game.index.contains_key(&old.id));
            // The socket can finish configuration before Game handles its join event.
            // Wait for that actual admission rather than assuming it arrived with the socket.
            let replacement_id = timeout(Duration::from_secs(5), async {
                loop {
                    if let Some(id) = game
                        .index
                        .keys()
                        .copied()
                        .find(|&id| game.player(id).profile.uuid == old.uuid)
                    {
                        break id;
                    }
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("replacement session indexed");
            assert_ne!(replacement_id, old.id);
            assert!(game.player(replacement_id).op_level >= 2);
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                4,
                Report,
                Handled
            ));
            assert!(pending[3].is_none());
            assert!(!deliver_owned_fixture_reply(
                &mut game,
                &mut pending,
                4,
                Report,
                Handled
            ));
            // Positive control proves the new socket drains this flush.
            game.send_message(replacement_id, Text::literal("replacement-session-control"));
            game.tick_once(None);
            let mut bytes = [0; 8192];
            timeout(Duration::from_secs(5), async {
                loop {
                    while let Some(packet) = replacement_decoder.next_packet().unwrap() {
                        let mut reader = Reader::new(&packet);
                        if Some(reader.varint().unwrap()) != PlayS2C::SystemChat.id(ProtocolVersion::V1_21_11)
                        {
                            continue;
                        }
                        let payload = String::from_utf8_lossy(reader.rest());
                        assert!(!payload.contains("owned-transport "));
                        if payload.contains("replacement-session-control") {
                            return;
                        }
                    }
                    let n = replacement.read(&mut bytes).await.unwrap();
                    assert_ne!(n, 0);
                    replacement_decoder.feed(&bytes[..n]);
                }
            })
            .await
            .expect("replacement socket did not receive control message");
        }
        if mode == OwnedFixtureMode::RegionalChickenDenied {
            // The same server-assigned operator sends a normal Play command.
            // Switching off authentication for this loopback fixture must not
            // make the experimental production route available.
            assert!(observed[1].operator);
            let before = game.next_entity_id;
            let (socket, decoder) = &mut clients[1];
            let version = ProtocolVersion::V1_21_11;
            let mut frame = Vec::new();
            frame.write_varint(PlayC2S::ChatCommand.id(version).unwrap());
            frame.write_string("morecore test-regional-chicken spawn");
            let encoder = FrameEncoder::new(None, 4);
            socket.write_all(&encoder.frame_to_vec(&frame)).await.unwrap();
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let mut denied = false;
            let mut bytes = [0; 8192];
            while !denied && tokio::time::Instant::now() < deadline {
                game.tick_once(None);
                if let Ok(result) = timeout(Duration::from_millis(10), socket.read(&mut bytes)).await {
                    let n = result.unwrap();
                    assert_ne!(n, 0, "operator socket closed before command refusal");
                    decoder.feed(&bytes[..n]);
                }
                while let Some(packet) = decoder.next_packet().unwrap() {
                    let mut reader = Reader::new(&packet);
                    if Some(reader.varint().unwrap()) == PlayS2C::SystemChat.id(version) {
                        let contents = String::from_utf8_lossy(reader.rest());
                        assert!(!contents.contains("Spawned stationary regional chicken"));
                        denied |= contents.contains("The regional chicken requires explicit opt-in");
                    }
                }
            }
            assert!(denied, "command did not return the disabled-profile diagnostic");
            assert_eq!(game.next_entity_id, before);
            let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
            assert!(
                !world
                    .regions
                    .iter()
                    .any(|(_, region)| region.has_regional_fixture())
            );
        }
        if matches!(
            mode,
            OwnedFixtureMode::RegionalChickenStep
                | OwnedFixtureMode::Snowball
                | OwnedFixtureMode::SnowballObserver
                | OwnedFixtureMode::SnowballObserverViewLoss
        ) {
            // The transport remains offline; swap only Game's config after login to
            // exercise the real command's profile predicate without Mojang traffic.
            assert!(observed[1].operator);
            let owner = observed[1].id;
            let mut canary_props = Properties::parse("server-ip=127.0.0.1\nonline-mode=true\n");
            canary_props.fill_defaults();
            let mut core = CoreFile::default();
            core.world.experimental_regional_chicken = true;
            core.world.experimental_regional_chicken_step = true;
            let lose_view = mode == OwnedFixtureMode::SnowballObserverViewLoss;
            let watching = lose_view || mode == OwnedFixtureMode::SnowballObserver;
            let watcher = observed[0].id;
            core.world.experimental_snowball_flight = watching || mode == OwnedFixtureMode::Snowball;
            let cfg = ServerConfig::from_parts(&dir, &canary_props, &core).unwrap();
            assert!(cfg.regional_chicken_step_enabled());
            let version = ProtocolVersion::V1_21_11;
            let encoder = FrameEncoder::new(None, 4);
            let mut bytes = [0; 8192];
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let from = loop {
                let p = game.player(owner);
                let [x, y, z] = p.pos;
                let from = BlockPos::new(x.floor() as i32 + 2, y.round() as i32, z.floor() as i32);
                if p.awaiting_teleport.is_none()
                    && p.view.sent.contains(&from.chunk())
                    && (!watching || {
                        let p = game.player(watcher);
                        p.awaiting_teleport.is_none() && p.view.sent.contains(&from.chunk())
                    })
                {
                    break from;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "creator view is not ready"
                );
                game.tick_once(None);
                for (socket, decoder) in clients.iter_mut().skip(usize::from(!watching)) {
                    if let Ok(result) = timeout(Duration::from_millis(10), socket.read(&mut bytes)).await {
                        let n = result.unwrap();
                        assert_ne!(n, 0);
                        decoder.feed(&bytes[..n]);
                    }
                    while let Some(packet) = decoder.next_packet().unwrap() {
                        let mut r = Reader::new(&packet);
                        let kind = Some(r.varint().unwrap());
                        let mut ack = Vec::new();
                        if kind == PlayS2C::Position.id(version) {
                            ack.write_varint(PlayC2S::TeleportConfirm.id(version).unwrap());
                            ack.write_varint(r.varint().unwrap());
                        } else if kind == PlayS2C::ChunkBatchFinished.id(version) {
                            ack.write_varint(PlayC2S::ChunkBatchReceived.id(version).unwrap());
                            Write::write_f32(&mut ack, 8.0);
                        }
                        if !ack.is_empty() {
                            socket.write_all(&encoder.frame_to_vec(&ack)).await.unwrap();
                        }
                    }
                }
            };
            let (socket, _) = &mut clients[1];
            if core.world.experimental_snowball_flight {
                if watching {
                    game.player_mut(watcher).game_mode = morecore_types::GameMode::Survival;
                }
                use morecore_protocol::packets::play::{Hand, ItemStack};
                let item = morecore_data::item_by_name("snowball").unwrap();
                let p = game.player_mut(owner);
                p.game_mode = morecore_types::GameMode::Survival;
                // The normal server-side ordinary-item insertion, not client-created data.
                assert!(p.inventory.insert_plain_exact(ItemStack::new(item, 2)));
                p.inventory.select(0);
                p.yaw = -90.0;
                p.pitch = 0.0;
                let held = |game: &Game| {
                    let inv = &game.player(owner).inventory;
                    inv.get(inv.selected_slot())
                };
                assert_eq!(held(&game), Some(ItemStack::new(item, 2)));
                assert!(!game.try_launch_local_snowball(owner, Hand::Main, 70));
                assert_eq!(held(&game), Some(ItemStack::new(item, 2)));
                game.config = Arc::new(cfg);
                assert!(game.config.snowball_flight_enabled());
                assert!(!game.try_launch_local_snowball(owner, Hand::Off, 71));
                let next_id = game.next_entity_id;
                let origin_chunk = {
                    let [x, y, z] = game.player(owner).pos;
                    BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32).chunk()
                };
                assert!(game.player_mut(owner).view.sent.remove(&origin_chunk));
                assert!(!game.try_launch_local_snowball(owner, Hand::Main, 72));
                assert_eq!(held(&game), Some(ItemStack::new(item, 2)));
                assert_eq!(game.next_entity_id, next_id);
                game.player_mut(owner).view.sent.insert(origin_chunk);
                let mut packet = Vec::new();
                packet.write_varint(PlayC2S::UseItem.id(version).unwrap());
                packet.write_varint(0); // Main hand.
                packet.write_varint(72);
                Write::write_f32(&mut packet, -90.0);
                Write::write_f32(&mut packet, 0.0);
                let frame = encoder.frame_to_vec(&packet);
                socket.write_all(&frame).await.unwrap();
                socket.write_all(&frame).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while game.snowball.is_none() {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "snowball was not admitted"
                    );
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(game.next_entity_id, next_id + 1);
                assert_eq!(held(&game), Some(ItemStack::new(item, 1)));
                if lose_view {
                    game.tick_once(None); // A first real flight step while the observer still has its chunk.
                    assert!(game.snowball.is_some());
                    // Inject sent-view loss at the flight boundary, not a client movement claim.
                    assert!(game.player_mut(watcher).view.sent.remove(&origin_chunk));
                    game.advance_local_snowball();
                    assert!(game.snowball.is_some());
                    assert!(game.player_mut(watcher).view.sent.insert(origin_chunk));
                }
                for _ in 0..24 {
                    game.tick_once(None);
                }
                assert!(game.snowball.is_none());
                assert!(!game.try_launch_local_snowball(owner, Hand::Main, 72));
                assert_eq!(held(&game), Some(ItemStack::new(item, 1)));
                assert_eq!(game.next_entity_id, next_id + 1);
                for (index, (socket, decoder)) in clients.iter_mut().enumerate().skip(usize::from(!watching))
                {
                    let mut entity_events = Vec::new();
                    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                    let mut removed = false;
                    while tokio::time::Instant::now() < deadline {
                        if let Ok(result) = timeout(Duration::from_millis(10), socket.read(&mut bytes)).await
                        {
                            let n = result.unwrap();
                            assert_ne!(n, 0);
                            decoder.feed(&bytes[..n]);
                        }
                        while let Some(packet) = decoder.next_packet().unwrap() {
                            let mut r = Reader::new(&packet);
                            let kind = Some(r.varint().unwrap());
                            if kind == PlayS2C::SpawnEntity.id(version) && r.varint().unwrap() == next_id {
                                entity_events.push("spawn");
                            } else if kind
                                == (morecore_protocol::packets::play::TeleportEntity {
                                    entity_id: 0,
                                    pos: [0.0; 3],
                                    velocity: [0.0; 3],
                                    yaw: 0.0,
                                    pitch: 0.0,
                                    on_ground: false,
                                })
                                .id(version)
                                && r.varint().unwrap() == next_id
                            {
                                entity_events.push("move");
                            } else if kind == PlayS2C::EntityDestroy.id(version) {
                                let count = r.varint().unwrap();
                                if (0..count).any(|_| r.varint().unwrap() == next_id) {
                                    entity_events.push("remove");
                                    if !removed {
                                        removed = true;
                                        deadline = tokio::time::Instant::now() + Duration::from_millis(150);
                                    }
                                }
                            }
                        }
                    }
                    assert_eq!(entity_events.first(), Some(&"spawn"));
                    assert_eq!(entity_events.last(), Some(&"remove"));
                    assert_eq!(entity_events.iter().filter(|&&e| e == "spawn").count(), 1);
                    assert_eq!(entity_events.iter().filter(|&&e| e == "remove").count(), 1);
                    let moves = entity_events.iter().filter(|&&e| e == "move").count();
                    if lose_view && index == 0 {
                        assert_eq!(entity_events, ["spawn", "move", "remove"]);
                    } else {
                        assert!((1..=20).contains(&moves));
                    }
                }
            } else {
                game.config = Arc::new(cfg);
                assert!(!game.tick_regional_passive_fixtures);
                let to = passive_fixture::Step::East.destination(from);
                let feet = |game: &Game, wire| {
                    game.worlds[Dimension::Overworld as usize]
                        .as_ref()
                        .unwrap()
                        .regions
                        .iter()
                        .find_map(|(_, region)| region.test_regional_actor_feet(wire))
                };
                let wire = game.next_entity_id;
                let mut frame = Vec::new();
                frame.write_varint(PlayC2S::ChatCommand.id(version).unwrap());
                frame.write_string("morecore test-regional-chicken spawn");
                socket.write_all(&encoder.frame_to_vec(&frame)).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while feet(&game, wire).is_none() {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "operator command did not admit actor"
                    );
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(feet(&game, wire), Some(from), "stationary on the admission tick");
                let start = game.tick;
                game.tick_once(None);
                assert_eq!(game.tick, start + 1);
                assert_eq!(feet(&game, wire), Some(to), "exact next tick");
                for _ in 0..20 {
                    game.tick_once(None);
                    assert_eq!(feet(&game, wire), Some(to), "must not walk twice");
                }
                assert!(game.approach_regional_chicken(owner, wire + 1).is_err());
                assert!(game.approach_regional_chicken(observed[0].id, wire).is_err());

                // Actual Play command, one direction computed from the owner.
                let mut frame = Vec::new();
                frame.write_varint(PlayC2S::ChatCommand.id(version).unwrap());
                frame.write_string(&format!("morecore test-regional-chicken approach {wire}"));
                socket.write_all(&encoder.frame_to_vec(&frame)).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while feet(&game, wire) == Some(to) {
                    assert!(tokio::time::Instant::now() < deadline, "approach did not move");
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(feet(&game, wire), Some(from), "step towards request-time owner");
                for _ in 0..20 {
                    game.tick_once(None);
                    assert_eq!(feet(&game, wire), Some(from), "no autonomous repeat");
                }

                // Two local cardinal choices: West is preferred but obstructed.
                // With both blocked the request must refuse, then select South
                // after that cell is cleared in this owned fixture.
                let west = passive_fixture::Step::West.destination(from);
                let south = passive_fixture::Step::South.destination(from);
                let set_cell = |game: &mut Game, at, state| {
                    let (dimension, region) = game.index[&owner];
                    let world = game.worlds[dimension as usize].as_mut().unwrap();
                    let region = world.regions.get_mut(region).unwrap();
                    assert!(region.chunks.set_block(at, state).is_some());
                };
                let original = game.player(owner).pos;
                game.player_mut(owner).pos = [
                    f64::from(from.x) - 2.5,
                    f64::from(from.y),
                    f64::from(from.z) + 1.5,
                ];
                let stone = morecore_data::BlockState::parse("stone").unwrap();
                set_cell(&mut game, west, stone);
                set_cell(&mut game, south, stone);
                assert!(game.approach_regional_chicken(owner, wire).is_err());
                set_cell(&mut game, south, morecore_data::BlockState::AIR);
                // Send the fallback request through the same actual Play connection.
                // Keep the owner offset until the server has consumed the request.
                socket.write_all(&encoder.frame_to_vec(&frame)).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while feet(&game, wire) == Some(from) {
                    assert!(tokio::time::Instant::now() < deadline, "fallback did not move");
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(
                    feet(&game, wire),
                    Some(south),
                    "fallback used the unobstructed axis"
                );
                game.player_mut(owner).pos = original;
                for _ in 0..20 {
                    game.tick_once(None);
                    assert_eq!(feet(&game, wire), Some(south), "fallback must not repeat");
                }

                // A request accepted against clear terrain must not move if the
                // exact destination changes before the application tick.
                let next = passive_fixture::Step::West.destination(south);
                game.player_mut(owner).pos = [
                    f64::from(south.x) - 2.5,
                    f64::from(south.y),
                    f64::from(south.z) + 0.5,
                ];
                set_cell(&mut game, next, morecore_data::BlockState::AIR);
                game.approach_regional_chicken(owner, wire).unwrap();
                set_cell(&mut game, next, stone);
                game.tick_once(None);
                assert_eq!(feet(&game, wire), Some(south), "blocked on the due tick");

                set_cell(&mut game, next, morecore_data::BlockState::AIR);
                for _ in 0..20 {
                    game.tick_once(None);
                    assert_eq!(feet(&game, wire), Some(south), "a rejected step cannot replay");
                }
                game.approach_regional_chicken(owner, wire).unwrap();
                game.tick_once(None);
                assert_eq!(feet(&game, wire), Some(next), "a fresh request can move");
                game.player_mut(owner).pos = original;
            }
        }
        if matches!(
            mode,
            OwnedFixtureMode::CowMilk | OwnedFixtureMode::ChickenEgg | OwnedFixtureMode::SparChickenHeal
        ) {
            let eggs = mode == OwnedFixtureMode::ChickenEgg;
            let healing = mode == OwnedFixtureMode::SparChickenHeal;
            let chicken = eggs || healing;
            let ids = [observed[0].id, observed[1].id];
            assert_eq!(
                game.net.access.operator_level(game.player(ids[0]).profile.uuid) >= 3,
                !chicken
            );
            assert!(game.net.access.operator_level(game.player(ids[1]).profile.uuid) >= 3);
            let owner = ids[1];
            let version = ProtocolVersion::V1_21_11;
            let encoder = FrameEncoder::new(None, 4);
            let mut bytes = [0; 8192];
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while ids.iter().any(|&id| {
                let p = game.player(id);
                let [x, _, z] = p.pos;
                let chunk = BlockPos::new(x.floor() as i32 + 2, 0, z.floor() as i32).chunk();
                p.awaiting_teleport.is_some() || !p.view.sent.contains(&chunk)
            }) {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "cow fixture view is not ready"
                );
                game.tick_once(None);
                for (socket, decoder) in &mut clients {
                    if let Ok(result) = timeout(Duration::from_millis(10), socket.read(&mut bytes)).await {
                        let n = result.unwrap();
                        assert_ne!(n, 0);
                        decoder.feed(&bytes[..n]);
                    }
                    while let Some(packet) = decoder.next_packet().unwrap() {
                        let mut r = Reader::new(&packet);
                        let kind = Some(r.varint().unwrap());
                        let mut ack = Vec::new();
                        if kind == PlayS2C::Position.id(version) {
                            ack.write_varint(PlayC2S::TeleportConfirm.id(version).unwrap());
                            ack.write_varint(r.varint().unwrap());
                        } else if kind == PlayS2C::ChunkBatchFinished.id(version) {
                            ack.write_varint(PlayC2S::ChunkBatchReceived.id(version).unwrap());
                            Write::write_f32(&mut ack, 8.0);
                        }
                        if !ack.is_empty() {
                            socket.write_all(&encoder.frame_to_vec(&ack)).await.unwrap();
                        }
                    }
                }
            }

            let wire = game
                .spawn_test_passive(
                    owner,
                    if chicken {
                        passive_fixture::Species::Chicken
                    } else {
                        passive_fixture::Species::Cow
                    },
                )
                .unwrap();
            let position = game.passive_chicken.first().unwrap().position();
            let bucket = morecore_protocol::packets::play::ItemStack::new(
                morecore_data::item_by_name(if chicken { "wheat_seeds" } else { "bucket" }).unwrap(),
                if chicken { 1 } else { 2 },
            );
            let milk = morecore_protocol::packets::play::ItemStack::new(
                morecore_data::item_by_name("milk_bucket").unwrap(),
                1,
            );
            for &id in &ids {
                let p = game.player_mut(id);
                p.game_mode = morecore_types::GameMode::Survival;
                // Seed through the server-authoritative ordinary inventory insertion path.
                // This fixture does not claim that the socket crafted the bucket.
                assert!(p.inventory.insert_plain_exact(bucket));
                let slot = (9..45)
                    .find(|&slot| p.inventory.get(slot) == Some(bucket))
                    .unwrap();
                // Inventory issues into the main band first. Swap the attested stack
                // through the existing hotbar operation rather than forging provenance.
                if slot < 36 {
                    assert!(p.inventory.click_plain_hotbar_swap(slot as i16, 0));
                }
                p.inventory.select(if slot < 36 { 0 } else { (slot - 36) as u8 });
                assert_eq!(p.inventory.main_hand(), Some(bucket));
                let eyes = p.pos[1] + interact::eye_height(p);
                let dx = position[0] - p.pos[0];
                let dz = position[2] - p.pos[2];
                p.yaw = (-dx).atan2(dz).to_degrees() as f32;
                p.pitch = (eyes - position[1] - if chicken { 0.35 } else { 0.8 })
                    .atan2(dx.hypot(dz))
                    .to_degrees() as f32;
            }
            game.tick_once(None);
            if chicken {
                assert!(!game.config.chicken_egg_enabled());
                assert!(!game.config.spar_chicken_heal_enabled());
                let mut core = CoreFile::default();
                core.world.experimental_chicken_egg = eggs;
                core.world.experimental_spar_chicken_heal = healing;
                let mut local = Properties::parse("server-ip=127.0.0.1\nonline-mode=false\n");
                local.fill_defaults();
                game.config = Arc::new(ServerConfig::from_parts(&dir, &local, &core).unwrap());
                assert!(!game.config.chicken_egg_enabled());
                assert!(!game.config.spar_chicken_heal_enabled());
                let mut auth = Properties::parse("server-ip=127.0.0.1\nonline-mode=true\n");
                auth.fill_defaults();
                // Only swap Game's profile; the owned fixture transport stays offline.
                game.config = Arc::new(ServerConfig::from_parts(&dir, &auth, &core).unwrap());
                assert_eq!(game.config.chicken_egg_enabled(), eggs);
                assert_eq!(game.config.spar_chicken_heal_enabled(), healing);
            } else {
                assert!(!game.config.cow_milking_enabled());
                game.milk_test_cow(owner, wire);
                assert_eq!(game.player(owner).inventory.main_hand(), Some(bucket));

                let mut local = Properties::parse("server-ip=127.0.0.1\nonline-mode=false\n");
                local.fill_defaults();
                let mut core = CoreFile::default();
                core.world.experimental_cow_milking = true;
                game.config = Arc::new(ServerConfig::from_parts(&dir, &local, &core).unwrap());
                assert!(!game.config.cow_milking_enabled());
                game.milk_test_cow(owner, wire);
                assert_eq!(game.player(owner).inventory.main_hand(), Some(bucket));

                // Exercise the authenticated-only Game profile without using an external auth service.
                let mut auth = Properties::parse("server-ip=127.0.0.1\nonline-mode=true\n");
                auth.fill_defaults();
                game.config = Arc::new(ServerConfig::from_parts(&dir, &auth, &core).unwrap());
                assert!(game.config.cow_milking_enabled());
                game.milk_test_cow(ids[0], wire);
                assert_eq!(game.player(ids[0]).inventory.main_hand(), Some(bucket));
                assert_eq!(game.player(owner).inventory.main_hand(), Some(bucket));
            }

            let mut frame = Vec::new();
            frame.write_varint(PlayC2S::UseEntity.id(version).unwrap());
            frame.write_varint(wire);
            frame.write_varint(0); // interact, not an attack
            frame.write_varint(0); // main hand
            frame.push(0); // sneaking
            let frame = encoder.frame_to_vec(&frame);
            if healing {
                game.passive_chicken.first_mut().unwrap().set_sparring(true);
            }
            clients[1].0.write_all(&frame).await.unwrap();
            if healing {
                // The socket's initial full-health interaction may not take the seed.
                for _ in 0..15 {
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(game.player(owner).inventory.main_hand(), Some(bucket));
                let now = game.tick;
                let fixture = game.passive_chicken.first_mut().unwrap();
                // Inject one accepted health debit, without claiming an attack was sent.
                assert_eq!(fixture.commit_spar_hit(owner, now), Some(false));
                for _ in 0..10 {
                    game.tick_once(None);
                }
                clients[1].0.write_all(&frame).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while game.player(owner).inventory.main_hand().is_some() {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "wounded fixture did not heal"
                    );
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                let now = game.tick;
                for _ in 0..10 {
                    game.tick_once(None);
                }
                let fixture = game.passive_chicken.first_mut().unwrap();
                assert!(!fixture.may_heal_spar_chicken(owner, now + 10));
                assert!(fixture.may_feed(owner));
                for tick in [now + 10, now + 20, now + 30] {
                    assert_eq!(fixture.commit_spar_hit(owner, tick), Some(false));
                }
                assert_eq!(fixture.commit_spar_hit(owner, now + 40), Some(true));
                assert_eq!(game.player(ids[0]).inventory.main_hand(), Some(bucket));
            } else if eggs {
                let egg = morecore_data::item_by_name("egg").unwrap();
                let count = |game: &Game, id| -> i32 {
                    (9..45)
                        .filter_map(|slot| game.player(id).inventory.get(slot))
                        .filter(|stack| stack.item == egg)
                        .map(|stack| stack.count)
                        .sum()
                };
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while game.player(owner).inventory.main_hand().is_some() {
                    assert!(tokio::time::Instant::now() < deadline, "seed feed not committed");
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(count(&game, owner), 0);
                for _ in 1..passive_fixture::PassiveMob::EGG_DELAY {
                    game.tick_once(None);
                    assert_eq!(count(&game, owner), 0);
                }
                game.tick_once(None);
                assert_eq!(count(&game, owner), 1);
                // Install another ordinary seed and interact again; the same chicken's
                // single-feed lease must not admit another seed or egg.
                let owner_player = game.player_mut(owner);
                assert!(owner_player.inventory.insert_plain_exact(bucket));
                let source = (9..45)
                    .find(|&slot| owner_player.inventory.get(slot) == Some(bucket))
                    .unwrap();
                if source < 36 {
                    assert!(owner_player.inventory.click_plain_hotbar_swap(source as i16, 0));
                }
                owner_player
                    .inventory
                    .select(if source < 36 { 0 } else { (source - 36) as u8 });
                clients[1].0.write_all(&frame).await.unwrap();
                for _ in 0..=passive_fixture::PassiveMob::EGG_DELAY {
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(game.player(owner).inventory.main_hand(), Some(bucket));
                assert_eq!(count(&game, owner), 1);
                assert_eq!(count(&game, ids[0]), 0);
                assert_eq!(game.passive_chicken.first().unwrap().id, wire);
            } else {
                let single = morecore_protocol::packets::play::ItemStack { count: 1, ..bucket };
                let milk_count = |game: &Game, actor| -> i32 {
                    (9..45)
                        .filter_map(|slot| game.player(actor).inventory.get(slot))
                        .filter(|stack| stack.item == milk.item)
                        .map(|stack| stack.count)
                        .sum()
                };
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while game.player(owner).inventory.main_hand() != Some(single) {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "real interaction did not debit one bucket"
                    );
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(milk_count(&game, owner), 1);
                assert_eq!(milk_count(&game, ids[0]), 0);
                assert_eq!(game.player(ids[0]).inventory.main_hand(), Some(bucket));
                assert_eq!(game.passive_chicken.first().unwrap().id, wire);
                // After the owner-facing cooldown, the remaining singleton
                // transforms in place instead of adding a third container.
                for _ in 0..10 {
                    game.tick_once(None);
                }
                clients[1].0.write_all(&frame).await.unwrap();
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                while game.player(owner).inventory.main_hand() != Some(milk) {
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "remaining bucket did not exchange"
                    );
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                clients[1].0.write_all(&frame).await.unwrap();
                for _ in 0..15 {
                    game.tick_once(None);
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                assert_eq!(milk_count(&game, owner), 2);
                assert_eq!(milk_count(&game, ids[0]), 0);
                assert_eq!(game.player(owner).inventory.main_hand(), Some(milk));
                assert_eq!(game.player(ids[0]).inventory.main_hand(), Some(bucket));
                assert_eq!(game.passive_chicken.first().unwrap().id, wire);
            }
        }
        drop(clients);
        let _ = shutdown.send(true);
        timeout(Duration::from_secs(5), network).await.unwrap().unwrap();
        drop(game);
        std::fs::remove_dir_all(dir).unwrap();
        observed
            .into_iter()
            .map(|r| (r.label.as_str(), r.operator))
            .collect()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_command_loopback_classifies_guest_and_operator() {
        let observed = capture_owned_command_loopback(OwnedFixtureMode::Capture).await;
        assert_eq!(
            observed,
            [
                ("vault-report", false),
                ("vault-info", true),
                ("vault-report", true)
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn owned_command_loopback_correlates_private_transport_replies() {
        capture_owned_command_loopback(OwnedFixtureMode::SyntheticReplies).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires pinned Paper API, dependency libraries, and JDK 21"]
    async fn owned_command_loopback_feeds_pinned_java_dialogue() {
        let captured = capture_owned_command_loopback(OwnedFixtureMode::Capture).await;
        let mut frames: Vec<_> = captured
            .into_iter()
            .enumerate()
            .map(|(i, (label, operator))| {
                let role = if operator { "owner" } else { "guest" };
                format!("{} {label} {role}", i + 1)
            })
            .collect();
        // Direct harness control, not a fourth Play packet. The Java fixture
        // retires the owner before routing this final command.
        frames.push("4 vault-report retired".to_owned());
        let requests: [&str; 4] = frames
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let actual = owned_dialogue::run_owned_dialogue(requests);
        assert_eq!(
            actual,
            [
                "OWNED 1 DENIED vault-report",
                "OWNED 2 HANDLED vault-info",
                "OWNED 3 HANDLED vault-report",
                "OWNED 4 UNKNOWN vault-report",
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires pinned Paper API, dependency libraries, and JDK 21"]
    async fn owned_command_loopback_delivers_pinned_java_replies() {
        capture_owned_command_loopback(OwnedFixtureMode::PaperReplies).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires JDK 21 and uses owned API-shaped fixture classes, not Paper"]
    async fn owned_command_loopback_delivers_owned_java_replies() {
        capture_owned_command_loopback(OwnedFixtureMode::OwnedJavaReplies).await;
    }

    async fn regional_stationary_actor_socket(version: ProtocolVersion, departure: RegionalActorDeparture) {
        regional_stationary_actor_socket_pair(version, version, departure).await;
    }

    async fn regional_stationary_actor_socket_pair(
        version: ProtocolVersion,
        viewer_version: ProtocolVersion,
        departure: RegionalActorDeparture,
    ) {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::packets::{PlayC2S, PlayS2C};
        use morecore_protocol::{Reader, Write};
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
            time::timeout,
        };

        use std::sync::atomic::{AtomicI32, Ordering};
        enum Observation {
            Spawn,
            Move([f64; 3]),
            Remove,
        }
        async fn client(
            addr: std::net::SocketAddr,
            name: &str,
            version: ProtocolVersion,
            observed: crossbeam_channel::Sender<Observation>,
            actor: Arc<AtomicI32>,
            mut movement: Option<tokio::sync::oneshot::Receiver<[f64; 3]>>,
        ) {
            let Some((mut socket, encoder, mut decoder)) = connect_fixture_play(addr, name, version).await
            else {
                return;
            };
            let modern = version.has_configuration_state();
            let mut scratch = [0; 8192];
            let mut joined = false;
            let mut loaded = false;
            loop {
                while let Some(packet) = decoder.next_packet().unwrap() {
                    let mut r = Reader::new(&packet);
                    let id = Some(r.varint().unwrap());
                    if id == PlayS2C::Login.id(version) {
                        joined = true;
                    }
                    if modern && id == PlayS2C::ChunkBatchFinished.id(version) {
                        let mut ack = Vec::new();
                        ack.write_varint(PlayC2S::ChunkBatchReceived.id(version).unwrap());
                        Write::write_f32(&mut ack, 8.0);
                        socket.write_all(&encoder.frame_to_vec(&ack)).await.unwrap();
                    }
                    if modern && !loaded && joined && id == PlayS2C::MapChunk.id(version) {
                        let mut ack = Vec::new();
                        ack.write_varint(PlayC2S::PlayerLoaded.id(version).unwrap());
                        socket.write_all(&encoder.frame_to_vec(&ack)).await.unwrap();
                        loaded = true;
                    }
                    if id == PlayS2C::Position.id(version) {
                        if !modern {
                            r.bytes(33).unwrap();
                        }
                        let mut ack = Vec::new();
                        ack.write_varint(PlayC2S::TeleportConfirm.id(version).unwrap());
                        ack.write_varint(r.varint().unwrap());
                        socket.write_all(&encoder.frame_to_vec(&ack)).await.unwrap();
                    } else if id
                        == (if modern {
                            PlayS2C::SpawnEntity
                        } else {
                            PlayS2C::SpawnEntityLiving
                        })
                        .id(version)
                        && r.varint().unwrap() == actor.load(Ordering::Acquire)
                    {
                        let _ = observed.send(Observation::Spawn);
                    } else if id
                        == (if modern {
                            PlayS2C::SyncEntityPosition
                        } else {
                            PlayS2C::EntityTeleport
                        })
                        .id(version)
                        && r.varint().unwrap() == actor.load(Ordering::Acquire)
                    {
                        let pos = std::array::from_fn(|_| {
                            f64::from_be_bytes(r.bytes(8).unwrap().try_into().unwrap())
                        });
                        let _ = observed.send(Observation::Move(pos));
                    } else if id == PlayS2C::EntityDestroy.id(version) {
                        let count = r.varint().unwrap();
                        for _ in 0..count {
                            if r.varint().unwrap() == actor.load(Ordering::Acquire) {
                                let _ = observed.send(Observation::Remove);
                            }
                        }
                    }
                }
                let n = tokio::select! {
                    pos = async { movement.as_mut().unwrap().await }, if movement.is_some() => {
                        let mut packet = Vec::new();
                        packet.write_varint(PlayC2S::Position.id(version).unwrap());
                        for coord in pos.unwrap() {
                            Write::write_f64(&mut packet, coord);
                        }
                        packet.push(1); // on ground; no horizontal collision
                        socket.write_all(&encoder.frame_to_vec(&packet)).await.unwrap();
                        movement = None;
                        continue;
                    }
                    result = socket.read(&mut scratch) => result.unwrap(),
                };
                if n == 0 {
                    break;
                }
                decoder.feed(&scratch[..n]);
            }
        }

        let dir = std::env::temp_dir().join(format!("morecore-region-wire-{:032x}", rand::random::<u128>()));
        let mut props = Properties::default();
        props.fill_defaults();
        let mut config = ServerConfig::from_parts(&dir, &props, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.compression_threshold = None;
        config.view_distance = 2;
        config.tick_threads = 1;
        config.multiworld = matches!(
            departure,
            RegionalActorDeparture::ChangeDimension | RegionalActorDeparture::EndPortal
        );
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = Arc::new(
            NetShared::new(
                config.clone(),
                events_tx,
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 2,
                    hide_online_players: true,
                    favicon: None,
                },
                access,
            )
            .unwrap(),
        );
        let (shutdown, shutdown_rx) = watch::channel(false);
        let mut game = Game::new(config, Arc::clone(&net), events_rx, shutdown.clone(), &dir).unwrap();
        game.tick_regional_passive_fixtures = true;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let network = tokio::spawn(crate::net::listen(listener, net, shutdown_rx));
        let (owner_tx, owner_rx) = crossbeam_channel::unbounded();
        let (viewer_tx, viewer_rx) = crossbeam_channel::unbounded();
        let (movement_tx, movement_rx) = tokio::sync::oneshot::channel();
        let mut movement_tx = Some(movement_tx);
        let actor = Arc::new(AtomicI32::new(-1));
        let owner = tokio::spawn(client(
            addr,
            "regionowner",
            version,
            owner_tx,
            Arc::clone(&actor),
            (departure == RegionalActorDeparture::EndPortal).then_some(movement_rx),
        ));
        let viewer = tokio::spawn(client(
            addr,
            "regionviewer",
            viewer_version,
            viewer_tx,
            Arc::clone(&actor),
            None,
        ));
        let mut creator = None;
        let mut watcher = None;
        let mut watcher_phase = 0;
        let mut actor_expires_at = None;
        let mut admitted = false;
        let mut departed = false;
        let mut handed_off = None;
        let mut handoff_settle = 0;
        let mut bridge: Option<(SectionPos, bool)> = None;
        let mut split_settle = 0;
        let mut spawn = 0;
        let mut removal = 0;
        let mut moved = 0;
        let mut creator_actor_packets = 0;
        let mut anchor_settle = 0;
        let mut step_requested = false;
        let mut settle = 0;
        let mut portal_placed = false;
        for _ in 0..500 {
            game.tick_once(None);
            let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
            // The flat spawn is at x=0: exercise a real section boundary for the step.
            let (at, step_destination) = if matches!(
                departure,
                RegionalActorDeparture::Expire
                    | RegionalActorDeparture::ExpireArmed
                    | RegionalActorDeparture::WatcherLosesStepDestination
            ) {
                let east = world.info.spawn;
                let west = BlockPos::new(east.x - 1, east.y, east.z);
                assert_ne!(SectionPos::of(west.chunk()), SectionPos::of(east.chunk()));
                (west, Some(east))
            } else {
                (world.info.spawn, None)
            };
            if !admitted && let Some(region_id) = world.regions.owner_of(SectionPos::of(at.chunk())) {
                let region = world.regions.get_mut(region_id).unwrap();
                let ready = |name| {
                    region
                        .players
                        .iter()
                        .find(|p| {
                            p.name() == name
                                && p.awaiting_teleport.is_none()
                                && p.view.sent.contains(&at.chunk())
                                && step_destination.is_none_or(|to| p.view.sent.contains(&to.chunk()))
                        })
                        .map(|p| p.id)
                };
                if let (Some(id), Some(watching)) = (ready("regionowner"), ready("regionviewer")) {
                    let next = game.next_entity_id;
                    assert!(game.admit_live_stationary_regional_fixture(0, at).is_err());
                    assert_eq!(game.next_entity_id, next, "missing creator does not spend ID");
                    let allocated = game.admit_live_stationary_regional_fixture(id, at).unwrap();
                    actor.store(allocated, Ordering::Release);
                    creator = Some(id);
                    if matches!(
                        departure,
                        RegionalActorDeparture::Expire | RegionalActorDeparture::ExpireArmed
                    ) {
                        actor_expires_at = Some(game.tick + 2_400);
                    }
                    watcher = Some(watching);
                    admitted = true;
                }
            }
            for event in owner_rx.try_iter() {
                if departure != RegionalActorDeparture::WatcherLosesStepDestination {
                    continue;
                }
                match (creator_actor_packets, event) {
                    (0, Observation::Spawn) => creator_actor_packets += 1,
                    (1, Observation::Move(pos)) => {
                        let to = step_destination.expect("boundary step");
                        assert_eq!(
                            pos,
                            [f64::from(to.x) + 0.5, f64::from(to.y), f64::from(to.z) + 0.5]
                        );
                        creator_actor_packets += 1;
                    }
                    _ => panic!("unexpected actor packet for creator with both chunks in view"),
                }
            }
            for event in viewer_rx.try_iter() {
                match event {
                    Observation::Spawn => spawn += 1,
                    Observation::Remove => removal += 1,
                    Observation::Move(pos) => {
                        assert!(departure == RegionalActorDeparture::Expire);
                        assert!(step_requested);
                        assert_eq!((spawn, moved, removal), (1, 0, 0));
                        assert_eq!(
                            pos,
                            [f64::from(at.x) + 1.5, f64::from(at.y), f64::from(at.z) + 0.5]
                        );
                        moved += 1;
                    }
                }
            }
            if spawn != 0 && !departed {
                let id = creator.unwrap();
                if departure != RegionalActorDeparture::EndPortal {
                    assert_eq!(game.index[&id].0, Dimension::Overworld);
                }
                match departure {
                    RegionalActorDeparture::WatcherRoundTrip => {
                        let watcher = watcher.unwrap();
                        assert!(!owner.is_finished() && !viewer.is_finished());
                        let (_, origin) = game.index[&id];
                        let (world, region) = game.index[&watcher];
                        assert_eq!(world, Dimension::Overworld);
                        match watcher_phase {
                            0 => {
                                assert_eq!((spawn, removal, region), (1, 0, origin));
                                game.teleport(
                                    watcher,
                                    [
                                        f64::from(at.x + 512) + 0.5,
                                        f64::from(at.y),
                                        f64::from(at.z) + 0.5,
                                    ],
                                    0.0,
                                    0.0,
                                );
                                watcher_phase = 1;
                            }
                            1 if removal == 1 => {
                                assert_eq!(spawn, 1);
                                assert_ne!(region, origin);
                                game.teleport(
                                    watcher,
                                    [f64::from(at.x) + 0.5, f64::from(at.y), f64::from(at.z) + 0.5],
                                    0.0,
                                    0.0,
                                );
                                watcher_phase = 2;
                            }
                            2 if spawn == 2 => {
                                assert_eq!((removal, region), (1, origin));
                                assert!(game.player(watcher).awaiting_teleport.is_none());
                                watcher_phase = 3;
                                departed = true;
                            }
                            _ => assert!(spawn <= 2 && removal <= 1),
                        }
                    }
                    RegionalActorDeparture::WatcherLosesStepDestination => {
                        let watcher = watcher.unwrap();
                        let to = step_destination.unwrap();
                        let wire = actor.load(Ordering::Acquire);
                        let owner_region = game.index[&id];
                        assert_eq!(owner_region, game.index[&watcher]);
                        assert!(!owner.is_finished() && !viewer.is_finished());
                        let feet = |game: &Game| {
                            let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                            world
                                .regions
                                .get(owner_region.1)
                                .unwrap()
                                .test_regional_actor_feet(wire)
                        };
                        match watcher_phase {
                            0 => {
                                assert_eq!((spawn, removal, feet(&game)), (1, 0, Some(at)));
                                // Model a watcher missing the destination chunk at the
                                // movement barrier while its source view stays live.
                                assert!(game.player_mut(watcher).view.sent.remove(&to.chunk()));
                                assert!(game.request_regional_fixture_step(
                                    id,
                                    wire,
                                    at,
                                    passive_fixture::Step::East
                                ));
                                watcher_phase = 1;
                            }
                            1 => {
                                assert_eq!(feet(&game), Some(to));
                                assert!(game.player(watcher).view.sent.contains(&at.chunk()));
                                assert!(!game.player(watcher).view.sent.contains(&to.chunk()));
                                assert_eq!(spawn, 1, "destination spawn without view");
                                if removal == 1 {
                                    assert!(game.player_mut(watcher).view.sent.insert(to.chunk()));
                                    watcher_phase = 2;
                                }
                            }
                            2 if spawn == 2 => {
                                assert_eq!((removal, moved, feet(&game)), (1, 0, Some(to)));
                                watcher_phase = 3;
                                departed = true;
                            }
                            _ => assert!(spawn <= 2 && removal <= 1),
                        }
                    }
                    RegionalActorDeparture::ExpireArmed => {
                        let expiry = actor_expires_at.unwrap();
                        assert!(!owner.is_finished() && !viewer.is_finished());
                        let (_, region) = game.index[&id];
                        let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                        let wire = actor.load(Ordering::Acquire);
                        if game.tick < expiry - 1 {
                            assert_eq!((spawn, moved, removal), (1, 0, 0));
                            game.tick = expiry - 2;
                        } else if game.tick == expiry - 1 {
                            assert_eq!((spawn, moved, removal), (1, 0, 0));
                            let to = step_destination.unwrap();
                            assert_eq!(world.regions.owner_of(SectionPos::of(at.chunk())), Some(region));
                            assert_eq!(world.regions.owner_of(SectionPos::of(to.chunk())), Some(region));
                            let region = world.regions.get_mut(region).unwrap();
                            assert_eq!(region.test_regional_actor_feet(wire), Some(at));
                            assert!(region.try_arm_regional_step(
                                wire,
                                id,
                                at,
                                passive_fixture::Step::East,
                                expiry
                            ));
                            step_requested = true;
                        } else {
                            assert!(step_requested);
                            assert_eq!(moved, 0);
                            assert_eq!(
                                world.regions.get(region).unwrap().test_regional_actor_feet(wire),
                                None
                            );
                            departed = true;
                        }
                    }
                    RegionalActorDeparture::Expire => {
                        let expiry = actor_expires_at.unwrap();
                        assert!(!owner.is_finished() && !viewer.is_finished());
                        let (_, region) = game.index[&id];
                        let actor_present = game.worlds[Dimension::Overworld as usize]
                            .as_ref()
                            .unwrap()
                            .regions
                            .get(region)
                            .unwrap()
                            .has_regional_fixture();
                        if game.tick < expiry - 1 {
                            assert!(actor_present);
                            assert_eq!((spawn, removal), (1, 0));
                            if !step_requested {
                                let to = step_destination.unwrap();
                                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                                assert_eq!(world.regions.owner_of(SectionPos::of(at.chunk())), Some(region));
                                assert_eq!(world.regions.owner_of(SectionPos::of(to.chunk())), Some(region));
                                let wire = actor.load(Ordering::Acquire);
                                let east = passive_fixture::Step::East;
                                assert!(!game.request_regional_fixture_step(id, wire, to, east));
                                assert!(game.request_regional_fixture_step(id, wire, at, east));
                                // Fault-inject the creator's lost destination view between
                                // admission and the real tick barrier. The independent
                                // watcher and ownership of both sections remain intact.
                                let destination_chunk = to.chunk();
                                assert!(game.player_mut(id).view.sent.remove(&destination_chunk));
                                let feet = |game: &Game| {
                                    let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                                    let owner = world.regions.owner_of(SectionPos::of(at.chunk())).unwrap();
                                    assert_eq!(
                                        world.regions.owner_of(SectionPos::of(destination_chunk)),
                                        Some(owner)
                                    );
                                    assert_eq!(game.index[&id], (Dimension::Overworld, owner));
                                    world.regions.get(owner).unwrap().test_regional_actor_feet(wire)
                                };
                                game.tick_once(None);
                                assert!(!game.player(id).view.sent.contains(&destination_chunk));
                                assert!(game.player(id).view.sent.contains(&at.chunk()));
                                assert_eq!(feet(&game), Some(at), "lost target view must stop the step");
                                assert!(game.player_mut(id).view.sent.insert(destination_chunk));
                                game.tick_once(None);
                                assert_eq!(feet(&game), Some(at), "restoring view must not replay");
                                assert!(game.request_regional_fixture_step(id, wire, at, east));
                                step_requested = true;
                            }
                            if moved == 0 {
                                tokio::time::sleep(Duration::from_millis(10)).await;
                                continue;
                            }
                            assert_eq!(
                                game.worlds[Dimension::Overworld as usize]
                                    .as_ref()
                                    .unwrap()
                                    .regions
                                    .get(region)
                                    .unwrap()
                                    .test_regional_actor_feet(actor.load(Ordering::Acquire)),
                                Some(BlockPos::new(at.x + 1, at.y, at.z))
                            );
                            if anchor_settle < 4 {
                                anchor_settle += 1;
                                tokio::time::sleep(Duration::from_millis(10)).await;
                                continue;
                            }
                            // Advance game time without waiting two minutes. Ticks at the
                            // expiry boundary still run the normal region and packet paths.
                            game.tick = expiry - 2;
                        } else if game.tick == expiry - 1 {
                            assert!(actor_present);
                            assert_eq!(removal, 0);
                        } else {
                            assert!(!actor_present);
                            departed = true;
                        }
                    }
                    RegionalActorDeparture::EndPortal => {
                        let (dimension, region) = game.index[&id];
                        assert!(!owner.is_finished());
                        if dimension == Dimension::End {
                            assert!(portal_placed);
                            departed = true;
                        } else {
                            assert_eq!((dimension, spawn, removal), (Dimension::Overworld, 1, 0));
                            let feet = BlockPos::new(at.x + 3, at.y, at.z);
                            let target = [
                                f64::from(feet.x) + 0.5,
                                f64::from(feet.y),
                                f64::from(feet.z) + 0.5,
                            ];
                            let player = game.player(id);
                            if player.awaiting_teleport.is_none() && player.view.sent.contains(&feet.chunk())
                            {
                                if let Some(tx) = movement_tx.take() {
                                    tx.send(target).unwrap();
                                } else if !portal_placed && player.pos == target {
                                    let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                                    let region = world.regions.get_mut(region).unwrap();
                                    assert!(
                                        region
                                            .chunks
                                            .set_block(
                                                feet,
                                                morecore_data::BlockState::parse("end_portal").unwrap()
                                            )
                                            .is_some()
                                    );
                                    portal_placed = true;
                                }
                            }
                        }
                    }
                    RegionalActorDeparture::ChangeDimension => {
                        let spawn = game.worlds[Dimension::Nether as usize]
                            .as_ref()
                            .unwrap()
                            .info
                            .spawn;
                        let pos = [
                            f64::from(spawn.x) + 0.5,
                            f64::from(spawn.y),
                            f64::from(spawn.z) + 0.5,
                        ];
                        game.teleport_in_dimension(id, Dimension::Nether, pos, 0.0, 0.0)
                            .unwrap();
                        assert_eq!(game.index[&id].0, Dimension::Nether);
                        departed = true;
                    }
                    RegionalActorDeparture::Disconnect => {
                        owner.abort();
                        departed = true;
                    }
                    RegionalActorDeparture::SameWorldHandoff | RegionalActorDeparture::BridgeSplit => {
                        assert_eq!((spawn, removal), (1, 0));
                        assert!(!owner.is_finished());
                        let destination = BlockPos::new(at.x + 512, at.y, at.z);
                        if handed_off.is_none() {
                            let old_region = game.index[&id].1;
                            let pos = [
                                f64::from(destination.x) + 0.5,
                                f64::from(destination.y),
                                f64::from(destination.z) + 0.5,
                            ];
                            game.teleport(id, pos, 0.0, 0.0);
                            handed_off = Some(old_region);
                        }
                        let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                        let region = game.index[&id].1;
                        let origin = world.regions.owner_of(SectionPos::of(at.chunk())).unwrap();
                        let player = game.player(id);
                        let start = SectionPos::of(at.chunk());
                        let end = SectionPos::of(destination.chunk());
                        let ready = world.regions.owner_of(end) == Some(region)
                            && player.awaiting_teleport.is_none()
                            && player.view.sent.contains(&destination.chunk());
                        if let Some((middle, released)) = bridge {
                            if !released {
                                if region == origin && ready {
                                    assert_eq!(world.regions.owner_of(middle), Some(origin));
                                    let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                                    world.regions.get_mut(origin).unwrap().sections.remove_ref(middle);
                                    bridge = Some((middle, true));
                                }
                            } else if ready && region != origin && world.regions.owner_of(middle).is_none() {
                                let viewer = watcher.expect("admitted watcher");
                                assert_eq!(game.index[&viewer], (Dimension::Overworld, origin));
                                let wire = actor.load(Ordering::Acquire);
                                assert_eq!(
                                    world.regions.get(origin).unwrap().test_regional_actor_feet(wire),
                                    Some(at)
                                );
                                assert_eq!(
                                    world.regions.get(region).unwrap().test_regional_actor_feet(wire),
                                    None
                                );
                                assert_eq!((spawn, moved, removal), (1, 0, 0));
                                split_settle += 1;
                                if split_settle == 20 {
                                    owner.abort();
                                    departed = true;
                                }
                            } else {
                                split_settle = 0;
                            }
                        } else if ready && Some(region) != handed_off && region != origin {
                            handoff_settle += 1;
                            if departure == RegionalActorDeparture::SameWorldHandoff {
                                let wire = actor.load(Ordering::Acquire);
                                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                                let origin = world.regions.get_mut(origin).unwrap();
                                assert_eq!(origin.test_regional_actor_feet(wire), Some(at));
                                if handoff_settle == 1 {
                                    let step = passive_fixture::Step::East;
                                    assert_eq!(at.chunk(), step.destination(at).chunk());
                                    assert!(origin.try_arm_regional_step(wire, id, at, step, game.tick + 1));
                                } else {
                                    assert!(origin.take_regional_cardinal_step(game.tick).is_none());
                                    assert_eq!(moved, 0);
                                }
                            }
                            if handoff_settle == 20 {
                                if departure == RegionalActorDeparture::BridgeSplit {
                                    assert_eq!((end.x - start.x, end.z - start.z), (4, 0));
                                    let middle = SectionPos::new(start.x + 2, start.z);
                                    let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                                    assert!(world.regions.owner_of(middle).is_none());
                                    let sections = &mut world.regions.get_mut(origin).unwrap().sections;
                                    // A unique cardinal bridge; retain both stubs after removing the middle.
                                    for x in start.x + 1..end.x {
                                        sections.add_ref(SectionPos::new(x, start.z));
                                    }
                                    bridge = Some((middle, false));
                                } else {
                                    owner.abort();
                                    departed = true;
                                }
                            }
                        } else {
                            handoff_settle = 0;
                        }
                    }
                }
            }
            if removal > 0
                && (!matches!(
                    departure,
                    RegionalActorDeparture::WatcherRoundTrip
                        | RegionalActorDeparture::WatcherLosesStepDestination
                ) || watcher_phase == 3)
            {
                settle += 1;
                if settle == 20 {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let creator = creator.expect("regional actor was never admitted");
        if departure == RegionalActorDeparture::ChangeDimension {
            assert_eq!(game.index[&creator].0, Dimension::Nether);
            assert!(
                !owner.is_finished(),
                "creator socket disconnected during transfer"
            );
        } else if departure == RegionalActorDeparture::EndPortal {
            assert!(portal_placed && departed);
            assert_eq!(game.index[&creator].0, Dimension::End);
            assert!(
                !owner.is_finished(),
                "creator socket disconnected during portal travel"
            );
        } else if matches!(
            departure,
            RegionalActorDeparture::Expire | RegionalActorDeparture::ExpireArmed
        ) {
            assert!(departed && step_requested);
            assert_eq!(moved, usize::from(departure == RegionalActorDeparture::Expire));
            assert_eq!(game.index[&creator], game.index[&watcher.unwrap()]);
            assert!(!owner.is_finished() && !viewer.is_finished());
        } else if matches!(
            departure,
            RegionalActorDeparture::WatcherRoundTrip | RegionalActorDeparture::WatcherLosesStepDestination
        ) {
            assert_eq!(watcher_phase, 3);
            if departure == RegionalActorDeparture::WatcherLosesStepDestination {
                assert_eq!(
                    creator_actor_packets, 2,
                    "creator sees one spawn and one movement"
                );
            }
            assert_eq!(game.index[&creator], game.index[&watcher.unwrap()]);
            assert!(!owner.is_finished() && !viewer.is_finished());
        } else {
            assert!(!game.index.contains_key(&creator));
        }
        let _ = shutdown.send(true);
        timeout(Duration::from_secs(5), network).await.unwrap().unwrap();
        viewer.abort();
        owner.abort();
        let expected_spawns = if matches!(
            departure,
            RegionalActorDeparture::WatcherRoundTrip | RegionalActorDeparture::WatcherLosesStepDestination
        ) {
            2
        } else {
            1
        };
        assert_eq!((spawn, removal, settle), (expected_spawns, 1, 20));
        if departure == RegionalActorDeparture::SameWorldHandoff {
            assert_eq!(handoff_settle, 20);
        }
        if departure == RegionalActorDeparture::BridgeSplit {
            assert!(bridge.is_some_and(|(_, released)| released));
            assert_eq!(split_settle, 20);
        }
        assert!(game.passive_chicken.take_first().is_none());
        drop(game);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_sends_one_removal_to_socket_watcher() {
        regional_stationary_actor_socket(ProtocolVersion::V1_16_5, RegionalActorDeparture::Disconnect).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_sends_one_removal_to_socket_watcher_1_21_4() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_4, RegionalActorDeparture::Disconnect).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_sends_one_removal_to_socket_watcher_1_21_11() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_11, RegionalActorDeparture::Disconnect).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_retires_after_creator_changes_dimension() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_11, RegionalActorDeparture::ChangeDimension)
            .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_survives_creator_same_world_handoff() {
        regional_stationary_actor_socket(
            ProtocolVersion::V1_21_11,
            RegionalActorDeparture::SameWorldHandoff,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_survives_bridge_section_split() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_11, RegionalActorDeparture::BridgeSplit)
            .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_actor_bridge_split_keeps_one_legacy_watcher_entity() {
        regional_stationary_actor_socket_pair(
            ProtocolVersion::V1_21_4,
            ProtocolVersion::V1_16_5,
            RegionalActorDeparture::BridgeSplit,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_actor_bridge_split_keeps_one_1_21_4_watcher_entity() {
        regional_stationary_actor_socket_pair(
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            RegionalActorDeparture::BridgeSplit,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_retires_after_creator_contacts_end_portal() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_11, RegionalActorDeparture::EndPortal).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_reappears_once_after_watcher_round_trip() {
        regional_stationary_actor_socket(
            ProtocolVersion::V1_21_11,
            RegionalActorDeparture::WatcherRoundTrip,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_actor_step_removes_watcher_without_destination_view() {
        regional_stationary_actor_socket(
            ProtocolVersion::V1_21_11,
            RegionalActorDeparture::WatcherLosesStepDestination,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_actor_boundary_step_routes_move_and_removal_to_different_protocols() {
        regional_stationary_actor_socket_pair(
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            RegionalActorDeparture::WatcherLosesStepDestination,
        )
        .await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_expires_once_with_both_sockets_live() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_11, RegionalActorDeparture::Expire).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn regional_stationary_actor_expiry_precedes_armed_anchor() {
        regional_stationary_actor_socket(ProtocolVersion::V1_21_11, RegionalActorDeparture::ExpireArmed)
            .await;
    }

    #[test]
    fn game_region_retires_stationary_actor_without_global_slot() {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};

        let mut properties = Properties::default();
        properties.fill_defaults();
        let dir = std::env::temp_dir().join(format!(
            "morecore-regional-passive-{:032x}",
            rand::random::<u128>()
        ));
        let mut config = ServerConfig::from_parts(&dir, &properties, &CoreFile::default()).unwrap();
        config.online_mode = false;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = NetShared::new(
            config.clone(),
            events_tx,
            StatusStatic {
                motd: Text::literal("test"),
                max_players: 0,
                hide_online_players: true,
                favicon: None,
            },
            access,
        )
        .unwrap();
        let (shutdown, _) = watch::channel(false);
        let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();

        let at = BlockPos::new(0, 4, 0);
        let section = SectionPos::of(at.chunk());
        let next = game.next_entity_id;
        let admit = |game: &mut Game| game.admit_stationary_regional_fixture(7, Dimension::Overworld, at);
        assert!(admit(&mut game).is_err(), "disabled");
        game.tick_regional_passive_fixtures = true;
        Arc::make_mut(&mut game.config).persistent_world = true;
        assert!(admit(&mut game).is_err(), "persistent");
        Arc::make_mut(&mut game.config).persistent_world = false;
        Arc::make_mut(&mut game.config).pregen_only = true;
        assert!(admit(&mut game).is_err(), "pregen-only");
        Arc::make_mut(&mut game.config).pregen_only = false;
        assert!(
            game.admit_stationary_regional_fixture(7, Dimension::Nether, at)
                .is_err()
        );
        assert!(admit(&mut game).is_err(), "unowned");
        {
            let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
            let initial = world.regions.create();
            world.regions.get_mut(initial).unwrap().sections.add_ref(section);
            world.regions.resolve(game.tick);
        }
        assert!(admit(&mut game).is_err(), "owned but not loaded");
        assert_eq!(game.next_entity_id, next, "no rejected request spends an ID");
        {
            let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
            let owner = world.regions.owner_of(section).unwrap();
            let region = world.regions.get_mut(owner).unwrap();
            assert!(region.chunks.load(at.chunk(), 2, &world.info));
        }
        assert!(
            game.admit_stationary_regional_fixture(7, Dimension::Overworld, BlockPos::new(0, 5, 0))
                .is_err(),
            "unsafe footing"
        );
        assert_eq!(game.next_entity_id, next);
        assert_eq!(admit(&mut game), Ok(next));
        assert!(admit(&mut game).is_err(), "occupied");
        assert_eq!(game.next_entity_id, next + 1);
        let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
        let owner = world.regions.owner_of(section).unwrap();
        world.regions.get_mut(owner).unwrap().sections.remove_ref(section);
        world.regions.resolve(game.tick);
        assert_eq!(
            world.regions.owner_of(section),
            Some(owner),
            "resident pins its section"
        );
        // Tick one retires the actor after the owner table was resolved.
        game.tick_once(None);
        assert!(
            game.worlds[Dimension::Overworld as usize]
                .as_ref()
                .unwrap()
                .regions
                .owner_of(section)
                .is_some()
        );
        // The next ownership barrier drops the section; no test-side resolve.
        game.tick_once(None);
        let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
        assert!(world.regions.owner_of(section).is_none());
        assert!(game.passive_chicken.take_first().is_none());
        drop(game);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn internal_gravity_routes_committed_neighbor_changes_through_coordinator() {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::BlockState;
        use morecore_protocol::packets::play::ItemStack;

        let mut properties = Properties::default();
        properties.fill_defaults();
        // These isolated servers have no level I/O and no listener.
        for enabled in [false, true] {
            let dir = std::env::temp_dir().join(format!("morecore-gravity-{:032x}", rand::random::<u128>()));
            let mut config = ServerConfig::from_parts(&dir, &properties, &CoreFile::default()).unwrap();
            assert!(!config.gravity_integration);
            config.online_mode = false;
            config.gravity_integration = enabled;
            let config = Arc::new(config);
            let (events_tx, events_rx) = crossbeam_channel::unbounded();
            let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
            let net = NetShared::new(
                config.clone(),
                events_tx,
                StatusStatic {
                    motd: Text::literal("test"),
                    max_players: 0,
                    hide_online_players: true,
                    favicon: None,
                },
                access,
            )
            .unwrap();
            let (shutdown, _) = watch::channel(false);
            let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();
            let stone = BlockState::parse("stone").unwrap();
            let sand = BlockState::parse("sand").unwrap();
            let source = BlockPos::new(8, 67, 8);
            let support = BlockPos::new(8, 66, 8);
            let landing = BlockPos::new(8, 65, 8);
            let floor = BlockPos::new(8, 64, 8);
            let restored_source = BlockPos::new(10, 67, 8);
            let restored_support = BlockPos::new(10, 66, 8);
            let region_id = {
                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                assert_eq!(world.gravity.is_some(), enabled);
                let region_id = world.regions.create();
                world
                    .regions
                    .get_mut(region_id)
                    .unwrap()
                    .sections
                    .add_ref(SectionPos::of(source.chunk()));
                world.regions.resolve(0);
                let ctx = Shared {
                    config: &game.config,
                    world: &world.info,
                    tick: game.tick,
                    encoder: game.encoder,
                    has_ops: false,
                    ground_drop_id: None,
                };
                let region = world.regions.get_mut(region_id).unwrap();
                for (p, state) in [
                    (source, sand),
                    (support, stone),
                    (landing, BlockState::AIR),
                    (floor, stone),
                    (restored_source, BlockState::AIR),
                    (restored_support, BlockState::AIR),
                ] {
                    region.set_block(p, state, &ctx).unwrap();
                }
                // Remove support under pre-existing sand, and separately place floating sand.
                assert!(region.change_blocks(
                    &ctx,
                    &[(support, BlockState::AIR), (restored_source, sand)],
                    None
                ));
                assert_eq!(region.tasks.len(), if enabled { 2 } else { 0 });
                region_id
            };
            let snapshot = |game: &Game, pos| {
                let world = game.worlds[Dimension::Overworld as usize].as_ref().unwrap();
                let region = world.regions.get(region_id).unwrap();
                (
                    region.chunks.loaded_terrain_block(pos),
                    region.falling_blocks.len(),
                )
            };
            // Exercise refused work through the same serial allocator used by
            // player joins and ground items. Neither stale input, support nor
            // saturation may consume the candidate.
            let dimension = Dimension::Overworld;
            let reserved_player = game.allocate_entity_id().unwrap();
            let first_drop_id = game.next_entity_id;
            let stale = morecore_world::gravity::GravityIntent {
                source,
                expected: stone,
                due: 0,
            };
            let ready = morecore_world::gravity::GravityIntent {
                source,
                expected: sand,
                due: 0,
            };
            let blocked = morecore_world::gravity::GravityIntent {
                source,
                expected: sand,
                due: 40,
            };
            assert!(!game.begin_falling_block(dimension, stale));
            assert!(!game.begin_falling_block(dimension, blocked));
            assert_eq!(game.next_entity_id, first_drop_id);
            for _ in 0..region::GROUND_ITEM_ADMISSION {
                let id = game.allocate_entity_id().unwrap();
                assert_ne!(id, reserved_player);
                let world = game.worlds[dimension as usize].as_mut().unwrap();
                let item = ground_item::GroundItem::new(
                    id,
                    id as u128 + 1,
                    [14.5, 65.125, 14.5],
                    ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1),
                    game.tick,
                    world.info.min_y(),
                    world.info.max_y(),
                )
                .unwrap();
                world.regions.get_mut(region_id).unwrap().add_ground_item(item);
            }
            let candidate = game.next_entity_id;
            assert!(!game.begin_falling_block(dimension, ready));
            assert_eq!(game.next_entity_id, candidate);
            {
                let world = game.worlds[dimension as usize].as_mut().unwrap();
                let region = world.regions.get_mut(region_id).unwrap();
                while region.ground_items.len() > 1 {
                    region.remove_ground_item(region.ground_items.len() - 1);
                }
                assert_eq!(region.ground_items[0].entity_id, first_drop_id);
            }
            let replace_support = |game: &mut Game, state| {
                let world = game.worlds[dimension as usize].as_mut().unwrap();
                let ctx = Shared {
                    config: &game.config,
                    world: &world.info,
                    tick: game.tick,
                    encoder: game.encoder,
                    has_ops: false,
                    ground_drop_id: None,
                };
                world
                    .regions
                    .get_mut(region_id)
                    .unwrap()
                    .set_block(support, state, &ctx)
                    .unwrap()
            };
            assert_eq!(replace_support(&mut game, stone), BlockState::AIR);
            assert!(!game.begin_falling_block(dimension, ready));
            assert_eq!(game.next_entity_id, candidate);
            assert_eq!(replace_support(&mut game, BlockState::AIR), stone);
            game.tick_once(None);
            assert_eq!(snapshot(&game, source), (Some(sand), 0)); // Not due at t=1.
            {
                let world = game.worlds[Dimension::Overworld as usize].as_mut().unwrap();
                let ctx = Shared {
                    config: &game.config,
                    world: &world.info,
                    tick: game.tick,
                    encoder: game.encoder,
                    has_ops: false,
                    ground_drop_id: None,
                };
                let region = world.regions.get_mut(region_id).unwrap();
                assert!(region.change_blocks(&ctx, &[(restored_support, stone)], None));
            }
            game.tick_once(None);
            assert_eq!(game.next_entity_id, candidate + i32::from(enabled));
            assert_eq!(game.allocate_entity_id(), Some(candidate + i32::from(enabled)));
            assert_eq!(
                snapshot(&game, source),
                if enabled {
                    (Some(BlockState::AIR), 1)
                } else {
                    (Some(sand), 0)
                }
            );
            assert_eq!(snapshot(&game, restored_source).0, Some(sand));
            for _ in 0..20 {
                game.tick_once(None);
            }
            assert_eq!(
                snapshot(&game, landing),
                (Some(if enabled { sand } else { BlockState::AIR }), 0)
            );
            assert_eq!(snapshot(&game, floor), (Some(stone), 0));
            assert_eq!(snapshot(&game, restored_source), (Some(sand), 0));
        }
    }

    #[test]
    fn pending_gravity_deadline_uses_new_region_owner_after_merge() {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::BlockState;

        let mut properties = Properties::default();
        properties.fill_defaults();
        let dir =
            std::env::temp_dir().join(format!("morecore-gravity-merge-{:032x}", rand::random::<u128>()));
        let mut config = ServerConfig::from_parts(&dir, &properties, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.gravity_integration = true;
        config.single_region = false;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = NetShared::new(
            config.clone(),
            events_tx,
            StatusStatic {
                motd: Text::literal("test"),
                max_players: 0,
                hide_online_players: true,
                favicon: None,
            },
            access,
        )
        .unwrap();
        let (shutdown, _) = watch::channel(false);
        let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();
        let dimension = Dimension::Overworld as usize;
        let source = BlockPos::new(8, 6, 8);
        let section = SectionPos::of(source.chunk());
        let sand = BlockState::parse("sand").unwrap();
        let new_owner = {
            let world = game.worlds[dimension].as_mut().unwrap();
            let from = world.regions.create();
            let into = world.regions.create();
            world.regions.get_mut(from).unwrap().sections.add_ref(section);
            for x in [2, 3] {
                world
                    .regions
                    .get_mut(into)
                    .unwrap()
                    .sections
                    .add_ref(SectionPos::new(x, 0));
            }
            world.regions.resolve(game.tick);
            assert_eq!(world.regions.owner_of(section), Some(from));
            let ctx = Shared {
                config: &game.config,
                world: &world.info,
                tick: game.tick,
                encoder: game.encoder,
                has_ops: false,
                ground_drop_id: None,
            };
            let region = world.regions.get_mut(from).unwrap();
            assert!(region.set_block(source, sand, &ctx).is_some());
            world.note_gravity_change(source, game.tick);
            // Give the larger region the bridging section, ensuring the
            // queue's pending job outlives removal of the old owner's slot.
            world
                .regions
                .get_mut(into)
                .unwrap()
                .sections
                .add_ref(SectionPos::new(1, 0));
            world.regions.resolve(game.tick + 1);
            assert_eq!(world.regions.owner_of(section), Some(into));
            assert!(world.regions.get(from).is_none());
            into
        };
        let snapshot = |game: &Game| {
            let world = game.worlds[dimension].as_ref().unwrap();
            let region = world.regions.get(new_owner).unwrap();
            (
                region.chunks.loaded_terrain_block(source),
                region.falling_blocks.len(),
            )
        };
        let now = game.tick;
        game.tick = now + 1;
        game.advance_gravity();
        assert_eq!(snapshot(&game), (Some(sand), 0));
        game.tick = now + 2;
        game.advance_gravity();
        assert_eq!(snapshot(&game), (Some(BlockState::AIR), 1));
        game.advance_gravity();
        assert_eq!(snapshot(&game), (Some(BlockState::AIR), 1));
    }

    #[test]
    fn falling_block_respects_world_slots_when_target_region_has_room() {
        use crate::config::{core::CoreFile, properties::Properties};
        use crate::net::{access::AccessControl, status::StatusStatic};
        use morecore_data::{BlockState, item_by_name};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::gravity::GravityIntent;

        let mut properties = Properties::default();
        properties.fill_defaults();
        let dir = std::env::temp_dir().join(format!("morecore-gravity-cap-{:032x}", rand::random::<u128>()));
        let mut config = ServerConfig::from_parts(&dir, &properties, &CoreFile::default()).unwrap();
        config.online_mode = false;
        config.gravity_integration = true;
        config.single_region = false;
        let config = Arc::new(config);
        let (events_tx, events_rx) = crossbeam_channel::unbounded();
        let access = AccessControl::start(&dir, false, events_tx.clone()).unwrap();
        let net = NetShared::new(
            config.clone(),
            events_tx,
            StatusStatic {
                motd: Text::literal("test"),
                max_players: 0,
                hide_online_players: true,
                favicon: None,
            },
            access,
        )
        .unwrap();
        let (shutdown, _) = watch::channel(false);
        let mut game = Game::new(config, Arc::new(net), events_rx, shutdown, &dir).unwrap();
        let dimension = Dimension::Overworld;
        let source = BlockPos::new(8, 6, 8);
        let other_source = BlockPos::new(10, 6, 8);
        let sand = BlockState::parse("sand").unwrap();
        let east_sections = [3, 6, 9, 12].map(|x| SectionPos::new(x, 0));
        let (target, owners) = {
            let world = game.worlds[dimension as usize].as_mut().unwrap();
            let target = world.regions.create();
            world
                .regions
                .get_mut(target)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(source.chunk()));
            let owners = east_sections.map(|section| {
                let owner = world.regions.create();
                world.regions.get_mut(owner).unwrap().sections.add_ref(section);
                owner
            });
            world.regions.resolve(game.tick);
            assert_eq!(world.regions.len(), 5);
            let ctx = Shared {
                config: &game.config,
                world: &world.info,
                tick: game.tick,
                encoder: game.encoder,
                has_ops: false,
                ground_drop_id: None,
            };
            assert!(
                world
                    .regions
                    .get_mut(target)
                    .unwrap()
                    .set_block(source, sand, &ctx)
                    .is_some()
            );
            assert!(
                world
                    .regions
                    .get_mut(target)
                    .unwrap()
                    .set_block(other_source, sand, &ctx)
                    .is_some()
            );
            (target, owners)
        };
        let stack = ItemStack::new(item_by_name("stone").unwrap(), 1);
        for (section, owner) in east_sections.into_iter().zip(owners) {
            for _ in 0..region::GROUND_ITEM_ADMISSION {
                let id = game.allocate_entity_id().unwrap();
                let world = game.worlds[dimension as usize].as_mut().unwrap();
                let x = f64::from(section.x << (regions::SECTION_SHIFT + 4)) + 8.5;
                let item = ground_item::GroundItem::new(
                    id,
                    id as u128 + 1,
                    [x, 65.125, 8.5],
                    stack,
                    game.tick,
                    world.info.min_y(),
                    world.info.max_y(),
                )
                .unwrap();
                world.regions.get_mut(owner).unwrap().add_ground_item(item);
            }
        }
        let snapshot = |game: &Game| {
            let world = game.worlds[dimension as usize].as_ref().unwrap();
            let region = world.regions.get(target).unwrap();
            (
                world
                    .regions
                    .iter()
                    .map(|(_, r)| r.drop_slot_count())
                    .sum::<usize>(),
                region.drop_slot_count(),
                region.chunks.loaded_terrain_block(source),
            )
        };
        assert_eq!(snapshot(&game), (128, 0, Some(sand)));
        let before = game.next_entity_id;
        let intent = GravityIntent {
            source,
            expected: sand,
            due: game.tick,
        };
        assert!(!game.begin_falling_block(dimension, intent));
        assert_eq!(game.next_entity_id, before);
        assert_eq!(snapshot(&game), (128, 0, Some(sand)));
        {
            let world = game.worlds[dimension as usize].as_mut().unwrap();
            world.regions.get_mut(owners[0]).unwrap().remove_ground_item(0);
        }
        assert_eq!(snapshot(&game), (127, 0, Some(sand)));
        let mut batch = GravityAdmission::default();
        // Rejected stale cells cannot increment the lazy snapshot.
        let stale = GravityIntent {
            source: source.relative(morecore_types::Direction::Up),
            ..intent
        };
        assert!(!game.admit_falling_with_budget(dimension, stale, &mut batch));
        assert_eq!(batch.world_slots[dimension as usize], Some(127));
        assert_eq!(batch.server_flights, Some(0));
        assert!(game.admit_falling_with_budget(dimension, intent, &mut batch));
        let other = GravityIntent {
            source: other_source,
            ..intent
        };
        assert!(!game.admit_falling_with_budget(dimension, other, &mut batch));
        assert_eq!(batch.world_slots[dimension as usize], Some(128));
        assert_eq!(batch.server_flights, Some(1));
        assert_eq!(game.next_entity_id, before + 1);
        assert_eq!(snapshot(&game), (128, 1, Some(BlockState::AIR)));
        {
            let world = game.worlds[dimension as usize].as_ref().unwrap();
            let region = world.regions.get(target).unwrap();
            assert_eq!(region.chunks.loaded_terrain_block(other_source), Some(sand));
        }
        // A replay of the consumed intent cannot duplicate the block even
        // after another slot opens (so the world limit cannot mask it).
        {
            let world = game.worlds[dimension as usize].as_mut().unwrap();
            world.regions.get_mut(owners[0]).unwrap().remove_ground_item(0);
        }
        assert!(!game.begin_falling_block(dimension, intent));
        assert_eq!(game.next_entity_id, before + 1);
        assert_eq!(snapshot(&game), (127, 1, Some(BlockState::AIR)));
    }

    #[test]
    fn manual_save_all_requires_every_worker_acknowledgement() {
        let mut checkpoint = ManualCheckpoint {
            requester: commands::Source::Console,
            pending_players: [1].into(),
            levels_offered: false,
            deadline: 1200,
        };
        assert_eq!(checkpoint.outcome(1, false, false, false), None);
        checkpoint.levels_offered = true;
        assert_eq!(checkpoint.outcome(1, false, false, false), None);
        checkpoint.pending_players.clear();
        assert_eq!(checkpoint.outcome(1, true, false, false), None);
        assert_eq!(checkpoint.outcome(1, false, true, false), None);
        assert_eq!(checkpoint.outcome(1, false, false, true), None);
        assert!(
            checkpoint
                .outcome(1200, false, false, true)
                .unwrap()
                .starts_with("Save checkpoint timed out:")
        );
        assert!(
            checkpoint
                .outcome(1200, false, false, false)
                .unwrap()
                .starts_with("Save checkpoint completed:")
        );
    }

    #[test]
    fn temporary_portal_window_respects_budget_and_releases_section_tickets() {
        let mut world = WorldRuntime {
            info: WorldInfo::flat_overworld(Default::default()),
            imported_difficulty: None,
            regions: Regionizer::new(false),
            lighting: LightEngine::new().unwrap(),
            storage: None,
            test_session_generation: None,
            owned_forced_residency: None,
            gravity: None,
        };
        // At a section boundary the 3x3 window claims four distinct sections.
        let center = ChunkPos::new(8, 8);
        let sections = world.hold_portal_sections(center);
        assert_eq!(sections.iter().count(), 4);
        world.regions.resolve(0);
        let mut budget = 2;
        assert!(!world.advance_portal_ticket(center, &mut budget, 1).unwrap());
        assert_eq!(budget, 0);
        assert_eq!(
            WorldRuntime::portal_chunks(center)
                .filter(|p| world.has_chunk(*p))
                .count(),
            2
        );
        for tick in 2..6 {
            let mut budget = 2;
            world.advance_portal_ticket(center, &mut budget, tick).unwrap();
        }
        assert!(WorldRuntime::portal_chunks(center).all(|p| world.has_chunk(p)));
        world.release_portal_sections(sections);
        for (_, region) in world.regions.iter_mut() {
            for pos in region.chunks.unload_unused(1_000) {
                region.sections.remove_ref(SectionPos::of(pos));
            }
        }
        world.regions.resolve(1_000);
        assert!(
            sections
                .iter()
                .all(|section| world.regions.owner_of(section).is_none())
        );
    }

    #[test]
    fn slow_tick_timing_is_bounded_and_reports_only_ticks_at_least_50_ms() {
        let mut budget = SLOW_TICK_REPORT_LIMIT;
        assert!(!reserve_slow_tick_report(
            &mut budget,
            Duration::from_micros(49_999)
        ));
        assert_eq!(budget, SLOW_TICK_REPORT_LIMIT);
        for _ in 0..SLOW_TICK_REPORT_LIMIT {
            assert!(reserve_slow_tick_report(&mut budget, TICK));
        }
        assert!(!reserve_slow_tick_report(&mut budget, Duration::from_secs(5)));
    }

    #[test]
    fn split_tick_diagnostics_consume_budget_only_for_actual_splits() {
        let mut budget = SLOW_TICK_REPORT_LIMIT;
        let mut ownership = OwnershipTiming::default();
        for _ in 0..100 {
            assert!(!reserve_split_tick_report(&mut budget, Some(&ownership)));
        }
        assert!(!reserve_split_tick_report(&mut budget, None));
        assert_eq!(budget, SLOW_TICK_REPORT_LIMIT);
        ownership.resolver.splits = 7;
        for _ in 0..SLOW_TICK_REPORT_LIMIT {
            assert!(reserve_split_tick_report(&mut budget, Some(&ownership)));
        }
        assert!(!reserve_split_tick_report(&mut budget, Some(&ownership)));
    }

    #[test]
    fn slow_tick_timing_records_elapsed_in_the_previous_phase() {
        let start = Instant::now();
        let mut timing = TickTiming::new(start);
        timing.phase_end(start + Duration::from_micros(23));
        timing.phase = TickPhase::Dequeue;
        timing.phase_end(start + Duration::from_micros(901));
        assert_eq!(timing.micros[TickPhase::Resume as usize], 23);
        assert_eq!(timing.micros[TickPhase::Dequeue as usize], 878);
        assert_eq!(timing.micros[TickPhase::Regions as usize], 0);
    }

    #[test]
    fn tick_window_budget_count_respects_boundary_and_ring_eviction() {
        let mut stats = TickStats::new();
        assert_eq!(stats.window_budget(), (0, 0));
        stats.record(Duration::from_micros(49_999));
        stats.record(Duration::from_micros(50_000));
        stats.record(Duration::from_secs(8));
        assert_eq!(stats.window_budget(), (3, 2));
        for _ in 3..TICK_STATS_CAPACITY {
            stats.record(Duration::ZERO);
        }
        assert_eq!(stats.window_budget(), (TICK_STATS_CAPACITY, 2));
        for over in [2, 1, 0] {
            stats.record(Duration::ZERO);
            assert_eq!(stats.window_budget(), (TICK_STATS_CAPACITY, over));
        }
    }

    #[test]
    fn lifetime_tick_budget_keeps_evicted_slow_ticks() {
        let mut stats = TickStats::new();
        assert_eq!(stats.lifetime_budget(), (0, 0));
        stats.record(TICK - Duration::from_nanos(1));
        assert_eq!(stats.lifetime_budget(), (0, 1));
        stats.record(TICK);
        assert_eq!(stats.lifetime_budget(), (1, 2));
        stats.record(Duration::MAX);
        assert_eq!(stats.lifetime_budget(), (2, 3));
        assert_eq!(stats.window_budget(), (3, 2));
        for _ in 0..TICK_STATS_CAPACITY {
            stats.record(Duration::ZERO);
        }
        assert_eq!(stats.window_budget(), (TICK_STATS_CAPACITY, 0));
        assert_eq!(stats.lifetime_budget(), (2, TICK_STATS_CAPACITY as u64 + 3));
    }

    #[test]
    fn tick_percentiles_use_the_last_1200_samples() {
        let mut stats = TickStats::new();
        assert_eq!(stats.mspt_percentiles(), [0.0; 3]);
        stats.record(Duration::from_secs(8));
        for n in 1..=1200 {
            stats.record(Duration::from_micros(n * 10));
        }
        assert_eq!(stats.mspt_percentiles(), [6.0, 11.4, 11.88]);
        assert_eq!(stats.mspt().1, 12.0);
    }
}
