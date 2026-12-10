//! A world (dimension): its server-wide state ([`WorldInfo`]: time, spawn point, generator) and the
//! chunks of one region ([`Chunks`]).
//!
//! Chunks are kept as `Arc<Chunk>` snapshots: sending a chunk hands the snapshot to network
//! threads, which encode and compress it once per protocol version; a later change copies the chunk only if a send is still in flight.

use std::sync::Arc;

use morecore_data::BlockState;
use morecore_types::{BlockPos, ChunkPos};
use morecore_world::{FlatGenerator, FlatSettings};
use rustc_hash::FxHashMap;

use crate::net::outbound::ChunkFrames;

pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_HEIGHT: u32 = 384;
/// Chunks nobody sees are dropped after this many ticks (they are regenerated on demand).
const UNLOAD_DELAY_TICKS: u64 = 20 * 30;

/// What the whole server shares about a world. Regions read it during their tick; only the global
/// phase between region ticks changes it (TZ MT-11).
pub struct WorldInfo {
    pub name: &'static str,
    pub dimension_type: &'static str,
    generator: FlatGenerator,
    /// Ticks since the world was created.
    pub age: i64,
    pub day_time: i64,
    pub spawn: BlockPos,
}

impl WorldInfo {
    pub fn flat_overworld(settings: FlatSettings) -> Self {
        let spawn = BlockPos::new(0, settings.surface_y(), 0);
        Self {
            name: "minecraft:overworld",
            dimension_type: "minecraft:overworld",
            generator: FlatGenerator::new(settings, OVERWORLD_MIN_Y, OVERWORLD_HEIGHT),
            age: 0,
            day_time: 6000,
            spawn,
        }
    }

    /// The lowest block y of the world.
    pub fn min_y(&self) -> i32 {
        OVERWORLD_MIN_Y
    }

    /// The highest block y of the world.
    pub fn max_y(&self) -> i32 {
        OVERWORLD_MIN_Y + OVERWORLD_HEIGHT as i32 - 1
    }
}

struct ChunkHolder {
    chunk: Arc<morecore_world::Chunk>,
    frames: Option<Arc<ChunkFrames>>,
    viewers: u32,
    unused_since: u64,
    /// Changed since it was generated: kept loaded, as nothing saves it yet (M2, ADR-016).
    changed: bool,
}

/// Loaded chunks of one region. A chunk that is not loaded reads as `None`: loading is explicit,
/// so the region can account for what it holds.
#[derive(Default)]
pub struct Chunks {
    map: FxHashMap<ChunkPos, ChunkHolder>,
}

impl Chunks {
    pub fn is_loaded(&self, pos: ChunkPos) -> bool {
        self.map.contains_key(&pos)
    }

    /// Loads (generates) the chunk; returns false if it was loaded already.
    pub fn load(&mut self, pos: ChunkPos, tick: u64, world: &WorldInfo) -> bool {
        if self.map.contains_key(&pos) {
            return false;
        }
        self.map.insert(
            pos,
            ChunkHolder {
                chunk: Arc::new(world.generator.generate(pos)),
                frames: None,
                viewers: 0,
                unused_since: tick,
                changed: false,
            },
        );
        true
    }

    /// The chunk's snapshot with its frame cache.
    pub fn frames(&mut self, pos: ChunkPos) -> Option<Arc<ChunkFrames>> {
        let h = self.map.get_mut(&pos)?;
        Some(Arc::clone(h.frames.get_or_insert_with(|| {
            Arc::new(ChunkFrames::new(Arc::clone(&h.chunk)))
        })))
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

    pub fn block(&self, pos: BlockPos) -> Option<BlockState> {
        let h = self.map.get(&pos.chunk())?;
        Some(h.chunk.block(pos.x & 15, pos.y, pos.z & 15))
    }

    /// Sets a block; returns the previous state, or `None` if the chunk is not loaded or `pos` is
    /// outside the world's height.
    pub fn set_block(&mut self, pos: BlockPos, state: BlockState) -> Option<BlockState> {
        let h = self.map.get_mut(&pos.chunk())?;
        let old = Arc::make_mut(&mut h.chunk).set_block(pos.x & 15, pos.y, pos.z & 15, state)?;
        if old != state {
            h.frames = None;
            h.changed = true;
        }
        Some(old)
    }

    /// Drops unchanged chunks nobody has seen for a while; returns them.
    pub fn unload_unused(&mut self, tick: u64) -> Vec<ChunkPos> {
        let mut gone = Vec::new();
        self.map.retain(|pos, h| {
            let keep = h.changed || h.viewers > 0 || tick.saturating_sub(h.unused_since) < UNLOAD_DELAY_TICKS;
            if !keep {
                gone.push(*pos);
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
        self.map.values().map(|h| h.chunk.heap_size()).sum()
    }

    pub fn positions(&self) -> impl Iterator<Item = ChunkPos> + '_ {
        self.map.keys().copied()
    }

    /// Takes all chunks of `other`.
    pub fn absorb(&mut self, other: Chunks) {
        self.map.extend(other.map);
    }

    /// Moves the chunks for which `take` holds into a new store.
    pub fn split_off(&mut self, take: impl Fn(ChunkPos) -> bool) -> Chunks {
        let positions: Vec<ChunkPos> = self.map.keys().copied().filter(|p| take(*p)).collect();
        let mut moved = FxHashMap::default();
        for pos in positions {
            if let Some(h) = self.map.remove(&pos) {
                moved.insert(pos, h);
            }
        }
        Chunks { map: moved }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> WorldInfo {
        WorldInfo::flat_overworld(FlatSettings::default())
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
