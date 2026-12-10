//! Coordinates disk work only at tick boundaries. Results are delivered to the *current* region
//! owner, rather than the region that happened to request them before a merge or split.

use std::{collections::VecDeque, io, path::Path};

use morecore_types::{ChunkPos, Dimension};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    PlayerId,
    pregen::Pregen,
    region::Region,
    regions::{Regionizer, SectionPos},
    storage_io::{Completion, DiskReply, DiskWork, StorageIo, SubmitFailure, Ticket},
    world::{ChunkSaveToken, WorldInfo},
};

const CAPACITY: usize = 96;
const READ_BUDGET: usize = 32;
const WRITE_BUDGET: usize = 6;
// Look past the head batch while it is queued, loaded but not sent, or waiting on its
// client acknowledgement. This is a search window only: admission remains 32/tick and
// 96 outstanding, shared fairly across players; never increase either from a client ACK.
const READ_AHEAD: usize = 80;
const COMPLETION_BUDGET: usize = 48;
// Only admit background jobs after normal saves and player read-ahead, with a small bound
// even when all other queues are empty. No filesystem call is performed by the game tick.
const PREGEN_ADMIT: usize = 2;
const PREGEN_OUTSTANDING: usize = 4;
const PREGEN_SCAN: usize = 8;
const PORTAL_OUTSTANDING: usize = 4;
const PORTAL_FAILURES: usize = 128;

enum Pending {
    Load(ChunkPos),
    PortalLoad(ChunkPos),
    Save(ChunkSaveToken),
    Pregen(ChunkPos),
}

/// Spend a shared budget one successful read per player per round. Player ids are stable
/// across topology changes; a removed cursor naturally resumes at its next surviving id.
fn admit_read_rounds<I>(
    mut readers: Vec<(PlayerId, I)>,
    cursor: &mut Option<PlayerId>,
    mut budget: usize,
    mut admit: impl FnMut(ChunkPos) -> io::Result<bool>,
) -> io::Result<()>
where
    I: Iterator<Item = ChunkPos>,
{
    if readers.is_empty() || budget == 0 {
        return Ok(());
    }
    readers.sort_unstable_by_key(|(id, _)| *id);
    if let Some(last) = *cursor {
        let start = readers.partition_point(|(id, _)| *id <= last);
        readers.rotate_left(start);
    }
    let mut readers = VecDeque::from(readers);
    while budget > 0 {
        let Some((id, mut positions)) = readers.pop_front() else {
            break;
        };
        for pos in positions.by_ref() {
            if admit(pos)? {
                budget -= 1;
                *cursor = Some(id);
                readers.push_back((id, positions));
                break;
            }
        }
        // No admissible chunks left for this player: discard its iterator until the next tick.
    }
    Ok(())
}

pub(super) struct PersistentChunks {
    io: StorageIo,
    pregen_only: bool,
    pending: FxHashMap<Ticket, Pending>,
    loading: FxHashSet<ChunkPos>,
    read_cursor: Option<PlayerId>,
    portal_reads: usize,
    failed_portal_loads: VecDeque<ChunkPos>,
    pub(super) pregen: Pregen,
}

impl PersistentChunks {
    pub fn start(root: &Path, dimension: Dimension, pregen_only: bool) -> io::Result<Self> {
        Ok(Self {
            io: StorageIo::start_in_dimension(root.to_owned(), CAPACITY, dimension)?,
            pregen_only,
            pending: FxHashMap::default(),
            loading: FxHashSet::default(),
            read_cursor: None,
            portal_reads: 0,
            failed_portal_loads: VecDeque::new(),
            pregen: Pregen::default(),
        })
    }

    /// Snapshot of work already admitted to the bounded disk queue. Waiting views and
    /// dirty chunks not yet admitted are not included.
    pub(super) fn work_summary(&self) -> String {
        let [mut load, mut portal, mut save, mut pregen] = [0; 4];
        for pending in self.pending.values() {
            match pending {
                Pending::Load(_) => load += 1,
                Pending::PortalLoad(_) => portal += 1,
                Pending::Save(_) => save += 1,
                Pending::Pregen(_) => pregen += 1,
            }
        }
        let admitted = self.pending.len();
        format!(
            "chunk I/O outstanding {admitted}/{CAPACITY} (load {load}, portal {portal}, save {save}, pregen {pregen})"
        )
    }

    /// Submit a speculative portal read after normal tick admission. Calls never block.
    /// The caller holds a section ticket; delivery uses the current owner like an ordinary load.
    pub fn preload_portal(&mut self, pos: ChunkPos, world: &WorldInfo) -> io::Result<bool> {
        if self.portal_reads >= PORTAL_OUTSTANDING
            || self.pending.len() >= CAPACITY - READ_BUDGET - WRITE_BUDGET
            || self.loading.contains(&pos)
            || self.portal_load_failed(pos)
        {
            return Ok(false);
        }
        let ticket = match self.io.submit(DiskWork::LoadChunk {
            pos,
            min_y: world.dimension.min_y(),
            height: world.dimension.height(),
            default_biome: world.default_biome(),
        }) {
            Ok(ticket) => ticket,
            Err(e) if e.why == SubmitFailure::Busy => return Ok(false),
            Err(e) => {
                return Err(io::Error::other(format!(
                    "could not queue portal chunk {pos:?}: {:?}",
                    e.why
                )));
            }
        };
        self.pending.insert(ticket, Pending::PortalLoad(pos));
        self.loading.insert(pos);
        self.portal_reads += 1;
        Ok(true)
    }

    pub fn portal_load_failed(&self, pos: ChunkPos) -> bool {
        self.failed_portal_loads.contains(&pos)
    }

    pub fn before_tick(
        &mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        biome: u16,
        tick: u64,
    ) -> io::Result<()> {
        for _ in 0..COMPLETION_BUDGET {
            match self.io.poll() {
                Ok(result) => self.apply_result(regions, world, tick, result, false)?,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(error) => return Err(io::Error::other(error)),
            }
        }

        // Writes get queue space before read-ahead. Limit total admitted work regardless of view
        // distance, number of players or count of pending chunks.
        self.queue_saves(regions, WRITE_BUDGET.min(CAPACITY - self.pending.len()))?;
        let budget = READ_BUDGET.min(CAPACITY - self.pending.len());
        if budget > 0 {
            self.queue_player_reads(regions, world, biome, budget)?;
        }
        self.queue_pregen(regions, world)?;
        if let Some(message) = self.pregen.take_notice() {
            tracing::info!("{message}");
        }
        Ok(())
    }

    fn queue_player_reads(
        &mut self,
        regions: &Regionizer<Region>,
        world: &WorldInfo,
        biome: u16,
        budget: usize,
    ) -> io::Result<()> {
        let mut readers = Vec::new();
        for (_, region) in regions.iter() {
            for p in &region.players {
                if p.removed || !p.view.has_pending() {
                    continue;
                }
                let mut candidates = p
                    .view
                    .next_pending(READ_AHEAD)
                    .filter(|&pos| region.may_use(pos) && !region.chunks.is_loaded(pos))
                    .peekable();
                if candidates.peek().is_some() {
                    readers.push((p.id, candidates));
                }
            }
        }
        admit_read_rounds(readers, &mut self.read_cursor, budget, |pos| {
            if self.loading.contains(&pos) {
                return Ok(false);
            }
            let ticket = self
                .io
                .submit(DiskWork::LoadChunk {
                    pos,
                    min_y: world.dimension.min_y(),
                    height: world.dimension.height(),
                    default_biome: biome,
                })
                .map_err(|e| io::Error::other(format!("could not queue chunk {pos:?}: {:?}", e.why)))?;
            self.pending.insert(ticket, Pending::Load(pos));
            self.loading.insert(pos);
            Ok(true)
        })
    }

    fn queue_pregen(&mut self, regions: &Regionizer<Region>, world: &WorldInfo) -> io::Result<()> {
        let mut budget = PREGEN_ADMIT
            .min(PREGEN_OUTSTANDING.saturating_sub(self.pregen.pending()))
            .min(CAPACITY - self.pending.len());
        for _ in 0..PREGEN_SCAN {
            if budget == 0 {
                break;
            }
            let Some(pos) = self.pregen.peek() else { break };
            if self.loading.contains(&pos)
                || regions
                    .owner_of(SectionPos::of(pos))
                    .and_then(|id| regions.get(id))
                    .is_some_and(|region| region.chunks.is_loaded(pos))
            {
                // In-memory chunks may have no disk revision yet. Let normal saves own them;
                // writing behind their back would cause a stale-revision failure on live edits.
                self.pregen.skip();
                continue;
            }

            // The same disk worker handles pregen and regular loads. A subsequent player load
            // of this position is queued after its pregen and receives the correct disk revision.
            let ticket = self
                .io
                .submit(DiskWork::PregenChunk {
                    pos,
                    generator: world.flat_generator(),
                })
                .map_err(|e| {
                    io::Error::other(format!("could not queue pregen chunk {pos:?}: {:?}", e.why))
                })?;
            self.pending.insert(ticket, Pending::Pregen(pos));
            self.pregen.submit();
            budget -= 1;
        }
        Ok(())
    }

    fn queue_saves(&mut self, regions: &mut Regionizer<Region>, mut budget: usize) -> io::Result<()> {
        for (_, region) in regions.iter_mut() {
            if budget == 0 {
                break;
            }
            let saves = region.chunks.prepare_saves(budget);
            let mut queue_error = None;
            for save in saves {
                if queue_error.is_some() {
                    region.chunks.apply_save(save.token, None);
                    continue;
                }
                match self.io.submit(DiskWork::SaveChunk(Box::new(save.stored))) {
                    Ok(ticket) => {
                        self.pending.insert(ticket, Pending::Save(save.token));
                        budget -= 1;
                    }
                    Err(e) => {
                        region.chunks.apply_save(save.token, None);
                        queue_error = Some(io::Error::other(format!(
                            "could not queue chunk save: {:?}",
                            e.why
                        )));
                    }
                }
            }
            if let Some(error) = queue_error {
                return Err(error);
            }
        }
        Ok(())
    }

    fn apply_result(
        &mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        tick: u64,
        work: Completion,
        closing: bool,
    ) -> io::Result<()> {
        let pending = self
            .pending
            .remove(&work.ticket)
            .ok_or_else(|| io::Error::other("unknown world IO completion"))?;
        match pending {
            Pending::Load(pos) | Pending::PortalLoad(pos) => {
                let portal = matches!(pending, Pending::PortalLoad(_));
                if portal {
                    self.portal_reads -= 1;
                }
                self.loading.remove(&pos);
                if closing {
                    return Ok(());
                }
                let loaded = match work.result {
                    Ok(DiskReply::Chunk(chunk)) => chunk,
                    Err(fail) if portal => {
                        tracing::warn!("portal preload refused chunk {pos:?}: {}", fail.error);
                        if self.failed_portal_loads.len() == PORTAL_FAILURES {
                            self.failed_portal_loads.pop_front();
                        }
                        self.failed_portal_loads.push_back(pos);
                        return Ok(());
                    }
                    Err(fail) => {
                        return Err(io::Error::other(format!(
                            "could not load chunk {pos:?}: {}",
                            fail.error
                        )));
                    }
                    _ => return Err(io::Error::other("wrong disk response for load")),
                };
                let section = SectionPos::of(pos);
                if let Some(region) = regions.owner_of(section).and_then(|id| regions.get_mut(id)) {
                    // There may be no viewers left by the time the result arrives. Loaded chunks
                    // carry a section reference and are reclaimed by the normal unload timer.
                    let added = match loaded {
                        Some(chunk) => region.chunks.insert_stored(*chunk, tick),
                        None if self.pregen_only => region.chunks.insert_placeholder(pos, tick, world),
                        None => region.chunks.load(pos, tick, world),
                    };
                    if added {
                        region.sections.add_ref(section);
                    }
                }
            }
            Pending::Pregen(pos) => {
                let result = match work.result {
                    Ok(DiskReply::Pregen { created }) => Ok(created),
                    Err(fail) => Err(format!("chunk ({}, {}): {}", pos.x, pos.z, fail.error)),
                    _ => return Err(io::Error::other("wrong disk response for pregen")),
                };
                if let Some(message) = self.pregen.complete(result) {
                    tracing::info!("{message}");
                }
            }
            Pending::Save(token) => {
                let pos = token.pos;
                let region = regions
                    .owner_of(SectionPos::of(pos))
                    .and_then(|id| regions.get_mut(id))
                    .ok_or_else(|| io::Error::other(format!("lost ownership of dirty chunk {pos:?}")))?;
                let saved = match work.result {
                    Ok(DiskReply::ChunkSaved(snapshot)) => *snapshot,
                    Err(fail) => {
                        region.chunks.apply_save(token, None);
                        return Err(io::Error::other(format!(
                            "could not save chunk {pos:?}: {}",
                            fail.error
                        )));
                    }
                    _ => return Err(io::Error::other("wrong disk response for save")),
                };
                if !region.chunks.apply_save(token, Some(saved)) {
                    return Err(io::Error::other(format!(
                        "stale save completion for chunk {pos:?}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        tick: u64,
    ) -> io::Result<()> {
        // Drain results first, then submit remaining edits (including edits newer than an in-flight
        // snapshot). Never spin retrying a persistent error on shutdown.
        loop {
            while !self.pending.is_empty() {
                let result = self.io.wait()?;
                self.apply_result(regions, world, tick, result, true)?;
            }
            if !regions.iter().any(|(_, region)| region.chunks.has_unsaved()) {
                break;
            }
            self.queue_saves(regions, CAPACITY)?;
            if self.pending.is_empty() {
                return Err(io::Error::other("dirty chunks made no progress at shutdown"));
            }
        }
        self.io.finish()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use morecore_types::BlockPos;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("morecore-portal-load-{:032x}", rand::random::<u128>())))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn work_summary_counts_pending_kinds_without_touching_disk() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        assert_eq!(
            io.work_summary(),
            "chunk I/O outstanding 0/96 (load 0, portal 0, save 0, pregen 0)"
        );
        assert!(io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
        assert_eq!(
            io.work_summary(),
            "chunk I/O outstanding 1/96 (load 0, portal 1, save 0, pregen 0)"
        );
    }

    #[test]
    fn read_admission_rotates_across_more_players_than_fit_in_one_tick() {
        let mut cursor = None;
        let mut served = Vec::new();
        let readers = |tick| {
            (1..=40)
                .rev()
                .map(|id| {
                    (
                        id,
                        (0..24).map(move |offset| ChunkPos::new(id as i32, tick * 24 + offset)),
                    )
                })
                .collect()
        };

        admit_read_rounds(readers(0), &mut cursor, READ_BUDGET, |pos| {
            served.push(pos.x);
            Ok(true)
        })
        .unwrap();
        assert_eq!(served, (1..=32).collect::<Vec<_>>());
        assert_eq!(cursor, Some(32));

        // Player 32 left while regions reordered. Resume at 33 even without a live cursor owner.
        let mut second: Vec<_> = readers(1);
        second.retain(|(id, _)| *id != 32);
        served.clear();
        admit_read_rounds(second, &mut cursor, READ_BUDGET, |pos| {
            served.push(pos.x);
            Ok(true)
        })
        .unwrap();
        assert_eq!(served, (33..=40).chain(1..=24).collect::<Vec<_>>());
        assert_eq!(cursor, Some(24));
    }

    #[test]
    fn read_ahead_can_admit_after_two_ticks_of_inflight_work_without_skipping_nearby_chunks() {
        let mut cursor = None;
        let mut loading: FxHashSet<_> = (0..2 * READ_BUDGET as i32).map(|x| ChunkPos::new(x, 0)).collect();
        let mut accepted = Vec::new();
        let view = (0..200).map(|x| ChunkPos::new(x, 0)).take(READ_AHEAD);
        admit_read_rounds(vec![(1, view)], &mut cursor, READ_BUDGET, |pos| {
            let new = loading.insert(pos);
            if new {
                accepted.push(pos.x);
            }
            Ok(new)
        })
        .unwrap();
        assert_eq!(
            accepted,
            (2 * READ_BUDGET as i32..READ_AHEAD as i32).collect::<Vec<_>>()
        );
        assert_eq!(loading.len(), READ_AHEAD);
    }

    #[test]
    fn read_admission_shares_overlapping_windows_then_recycles_unused_turns() {
        let mut cursor = None;
        let mut loading = FxHashSet::default();
        loading.insert(ChunkPos::new(1, 0));
        let mut accepted = Vec::new();
        let readers = [(3, vec![2, 4, 5, 6]), (1, vec![1]), (2, vec![1, 2, 3])]
            .into_iter()
            .map(|(id, cols)| (id, cols.into_iter().map(|x| ChunkPos::new(x, 0))))
            .collect();
        admit_read_rounds(readers, &mut cursor, 5, |pos| {
            let new = loading.insert(pos);
            if new {
                accepted.push(pos.x);
            }
            Ok(new)
        })
        .unwrap();
        // One already pending, two shared, five new loads, with the most demanding player
        // using surplus slots after the other two readers are exhausted.
        assert_eq!(accepted, [2, 4, 3, 5, 6]);
        assert_eq!(cursor, Some(3));
    }

    #[test]
    fn portal_loads_deduplicate_apply_to_current_owner_and_respect_shutdown() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let pos = ChunkPos::new(0, 0);
        assert!(io.preload_portal(pos, &world).unwrap());
        assert!(!io.preload_portal(pos, &world).unwrap());
        let region = regions.create();
        let section = SectionPos::of(pos);
        regions.get_mut(region).unwrap().sections.add_ref(section);
        regions.resolve(1);
        let completed = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, completed, false)
            .unwrap();
        let region = regions.owner_of(section).unwrap();
        let chunks = &regions.get(region).unwrap().chunks;
        assert!(chunks.is_loaded(pos));
        assert!(chunks.block(BlockPos::new(0, 3, 0)).is_some_and(|s| !s.is_air()));
        let skipped = ChunkPos::new(1, 0);
        assert!(io.preload_portal(skipped, &world).unwrap());
        io.finish(&mut regions, &world, 2).unwrap();
        assert!(!regions.get(region).unwrap().chunks.is_loaded(skipped));
    }

    #[test]
    fn pregen_only_serves_absent_chunks_as_readonly_air_and_saves_real_edits() {
        use super::super::world_disk::{StoredChunk, WorldDisk};
        use morecore_data::BlockState;
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let present = ChunkPos::new(0, 0);
        let absent = ChunkPos::new(1, 0);
        let mut disk = WorldDisk::open(&f.0).unwrap();
        disk.save_chunk(&mut StoredChunk::new(world.flat_generator().generate(present)))
            .unwrap();
        drop(disk);

        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let region = regions.create();
        let section = SectionPos::of(present);
        regions.get_mut(region).unwrap().sections.add_ref(section);
        regions.resolve(1);
        for pos in [present, absent] {
            let ticket = io
                .io
                .submit(DiskWork::LoadChunk {
                    pos,
                    min_y: world.dimension.min_y(),
                    height: world.dimension.height(),
                    default_biome: world.default_biome(),
                })
                .map_err(|e| e.why)
                .unwrap();
            io.loading.insert(pos);
            io.pending.insert(ticket, Pending::Load(pos));
            let completed = io.io.wait().unwrap();
            io.apply_result(&mut regions, &world, 1, completed, false)
                .unwrap();
        }
        let region = regions.owner_of(section).unwrap();
        let chunks = &mut regions.get_mut(region).unwrap().chunks;
        assert!(chunks.is_writable(present));
        assert!(chunks.is_loaded(absent));
        assert!(!chunks.is_writable(absent));
        assert!(chunks.frames(absent).is_some());
        assert!(chunks.light_snapshot(absent).is_none());
        let real_pos = BlockPos::new(0, 5, 0);
        let void_pos = BlockPos::new(16, 5, 0);
        let stone = BlockState::parse("stone").unwrap();
        assert_eq!(chunks.set_block(real_pos, stone), Some(BlockState::AIR));
        assert_eq!(chunks.set_block(void_pos, stone), None);
        assert_eq!(chunks.block(void_pos), Some(BlockState::AIR));
        io.finish(&mut regions, &world, 2).unwrap();

        let mut disk = WorldDisk::open(&f.0).unwrap();
        let mut load = |p| {
            disk.load_chunk(
                p,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
        };
        assert_eq!(load(present).unwrap().chunk().block(0, 5, 0), stone);
        assert!(load(absent).is_none());
    }

    #[test]
    fn corrupt_speculative_read_refuses_retry_without_masking_normal_error() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let pos = ChunkPos::new(0, 0);
        let dir = f.0.join("region");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("r.0.0.mca");
        fs::write(&path, b"broken header").unwrap();

        assert!(io.preload_portal(pos, &world).unwrap());
        let completed = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, completed, false)
            .unwrap();
        assert!(io.portal_load_failed(pos));
        assert!(!io.preload_portal(pos, &world).unwrap());
        assert!(io.loading.is_empty());
        assert_eq!(io.portal_reads, 0);

        let ticket = io
            .io
            .submit(DiskWork::LoadChunk {
                pos,
                min_y: world.dimension.min_y(),
                height: world.dimension.height(),
                default_biome: world.default_biome(),
            })
            .map_err(|e| e.why)
            .unwrap();
        io.pending.insert(ticket, Pending::Load(pos));
        io.loading.insert(pos);
        let completed = io.io.wait().unwrap();
        assert!(
            io.apply_result(&mut regions, &world, 2, completed, false)
                .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), b"broken header");
    }
}
