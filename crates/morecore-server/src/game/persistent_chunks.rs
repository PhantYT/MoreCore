//! Coordinates disk work only at tick boundaries. Results are delivered to the *current* region
//! owner, rather than the region that happened to request them before a merge or split.

use std::{io, path::Path};

use morecore_types::{ChunkPos, Dimension};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    pregen::Pregen,
    region::Region,
    regions::{Regionizer, SectionPos},
    storage_io::{Completion, DiskReply, DiskWork, StorageIo, Ticket},
    world::{ChunkSaveToken, WorldInfo},
};

const CAPACITY: usize = 96;
const READ_BUDGET: usize = 32;
const WRITE_BUDGET: usize = 6;
const READ_AHEAD: usize = 24;
const COMPLETION_BUDGET: usize = 48;
// Only admit background jobs after normal saves and player read-ahead, with a small bound
// even when all other queues are empty. No filesystem call is performed by the game tick.
const PREGEN_ADMIT: usize = 2;
const PREGEN_OUTSTANDING: usize = 4;
const PREGEN_SCAN: usize = 8;

enum Pending {
    Load(ChunkPos),
    Save(ChunkSaveToken),
    Pregen(ChunkPos),
}

pub(super) struct PersistentChunks {
    io: StorageIo,
    pending: FxHashMap<Ticket, Pending>,
    loading: FxHashSet<ChunkPos>,
    pub(super) pregen: Pregen,
}

impl PersistentChunks {
    pub fn start(root: &Path, dimension: Dimension) -> io::Result<Self> {
        Ok(Self {
            io: StorageIo::start_in_dimension(root.to_owned(), CAPACITY, dimension)?,
            pending: FxHashMap::default(),
            loading: FxHashSet::default(),
            pregen: Pregen::default(),
        })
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
        let mut budget = READ_BUDGET.min(CAPACITY - self.pending.len());
        for (_, region) in regions.iter() {
            if budget == 0 {
                break;
            }
            for p in &region.players {
                for pos in p.view.next_pending(READ_AHEAD) {
                    if budget == 0 {
                        break;
                    }
                    if !region.may_use(pos) || region.chunks.is_loaded(pos) || self.loading.contains(&pos) {
                        continue;
                    }
                    let ticket = self
                        .io
                        .submit(DiskWork::LoadChunk {
                            pos,
                            min_y: world.dimension.min_y(),
                            height: world.dimension.height(),
                            default_biome: biome,
                        })
                        .map_err(|e| {
                            io::Error::other(format!("could not queue chunk {pos:?}: {:?}", e.why))
                        })?;
                    self.pending.insert(ticket, Pending::Load(pos));
                    self.loading.insert(pos);
                    budget -= 1;
                }
                if budget == 0 {
                    break;
                }
            }
        }
        self.queue_pregen(regions, world)?;
        if let Some(message) = self.pregen.take_notice() {
            tracing::info!("{message}");
        }
        Ok(())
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
            Pending::Load(pos) => {
                self.loading.remove(&pos);
                if closing {
                    return Ok(());
                }
                let loaded = match work.result {
                    Ok(DiskReply::Chunk(chunk)) => chunk,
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
