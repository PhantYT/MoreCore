//! A world (dimension): its chunks, time and spawn point.
//!
//! Chunks are kept as `Arc<Chunk>` snapshots: sending a chunk hands the snapshot to network
//! threads, which encode and compress it once per protocol version; a later change copies the
//! chunk only if a send is still in flight (`Arc::make_mut`).

use std::sync::Arc;

use morecore_data::BlockState;
use morecore_types::{BlockPos, ChunkPos};
use morecore_world::{Chunk, FlatGenerator, FlatSettings};
use rustc_hash::FxHashMap;

use crate::net::outbound::ChunkFrames;

/// Overworld height range of 1.18+ (`minecraft:overworld` dimension type).
pub const OVERWORLD_MIN_Y: i32 = -64;
pub const OVERWORLD_HEIGHT: u32 = 384;
/// Chunks nobody sees are dropped after this many ticks (they are regenerated on demand).
const UNLOAD_DELAY_TICKS: u64 = 20 * 30;

struct ChunkHolder {
    chunk: Arc<Chunk>,
    frames: Option<Arc<ChunkFrames>>,
    viewers: u32,
    unused_since: u64,
    /// Changed since it was generated: kept loaded, as nothing saves it yet (M2).
    changed: bool,
}

pub struct World {
    pub name: &'static str,
    pub dimension_type: &'static str,
    generator: FlatGenerator,
    chunks: FxHashMap<ChunkPos, ChunkHolder>,
    /// Ticks since the world was created.
    pub age: i64,
    pub day_time: i64,
    pub spawn: BlockPos,
}

impl World {
    pub fn flat_overworld(settings: FlatSettings) -> Self {
        let spawn = BlockPos::new(0, settings.surface_y(), 0);
        Self {
            name: "minecraft:overworld",
            dimension_type: "minecraft:overworld",
            generator: FlatGenerator::new(settings, OVERWORLD_MIN_Y, OVERWORLD_HEIGHT),
            chunks: FxHashMap::default(),
            age: 0,
            day_time: 6000,
            spawn,
        }
    }

    fn holder(&mut self, pos: ChunkPos, tick: u64) -> &mut ChunkHolder {
        let generator = &self.generator;
        self.chunks.entry(pos).or_insert_with(|| ChunkHolder {
            chunk: Arc::new(generator.generate(pos)),
            frames: None,
            viewers: 0,
            unused_since: tick,
            changed: false,
        })
    }

    /// The chunk's snapshot with its frame cache, loading the chunk if needed.
    pub fn chunk_frames(&mut self, pos: ChunkPos, tick: u64) -> Arc<ChunkFrames> {
        let h = self.holder(pos, tick);
        Arc::clone(
            h.frames
                .get_or_insert_with(|| Arc::new(ChunkFrames::new(Arc::clone(&h.chunk)))),
        )
    }

    pub fn add_viewer(&mut self, pos: ChunkPos, tick: u64) {
        self.holder(pos, tick).viewers += 1;
    }

    pub fn remove_viewer(&mut self, pos: ChunkPos, tick: u64) {
        if let Some(h) = self.chunks.get_mut(&pos) {
            h.viewers = h.viewers.saturating_sub(1);
            if h.viewers == 0 {
                h.unused_since = tick;
            }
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

    pub fn is_loaded(&self, pos: ChunkPos) -> bool {
        self.chunks.contains_key(&pos)
    }

    pub fn loaded_chunks(&self) -> usize {
        self.chunks.len()
    }

    pub fn block(&mut self, pos: BlockPos, tick: u64) -> BlockState {
        let h = self.holder(pos.chunk(), tick);
        h.chunk.block(pos.x & 15, pos.y, pos.z & 15)
    }

    /// Sets a block; returns the previous state, or `None` outside the world's height.
    pub fn set_block(&mut self, pos: BlockPos, state: BlockState, tick: u64) -> Option<BlockState> {
        let h = self.holder(pos.chunk(), tick);
        let old = Arc::make_mut(&mut h.chunk).set_block(pos.x & 15, pos.y, pos.z & 15, state)?;
        if old != state {
            h.frames = None;
            h.changed = true;
        }
        Some(old)
    }

    /// Drops unchanged chunks nobody has seen for a while; returns how many.
    pub fn unload_unused(&mut self, tick: u64) -> usize {
        let before = self.chunks.len();
        self.chunks.retain(|_, h| {
            h.changed || h.viewers > 0 || tick.saturating_sub(h.unused_since) < UNLOAD_DELAY_TICKS
        });
        before - self.chunks.len()
    }

    /// Approximate heap memory of loaded chunks.
    pub fn chunk_memory(&self) -> usize {
        self.chunks.values().map(|h| h.chunk.heap_size()).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_on_write_keeps_sent_snapshots() {
        let mut w = World::flat_overworld(FlatSettings::default());
        let pos = BlockPos::new(5, 10, -3);
        let frames = w.chunk_frames(pos.chunk(), 0);
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(w.set_block(pos, stone, 0), Some(BlockState::AIR));
        // The snapshot handed out earlier is unchanged; a new one has the block.
        assert_eq!(frames.chunk().block(5, 10, 13), BlockState::AIR);
        let again = w.chunk_frames(pos.chunk(), 0);
        assert_eq!(again.chunk().block(5, 10, 13), stone);
        assert_eq!(w.block(pos, 0), stone);
        assert_eq!(w.set_block(BlockPos::new(0, 400, 0), stone, 0), None);
    }

    #[test]
    fn unloads_only_unwatched_chunks() {
        let mut w = World::flat_overworld(FlatSettings::default());
        let a = ChunkPos::new(0, 0);
        let b = ChunkPos::new(1, 0);
        w.add_viewer(a, 0);
        w.chunk_frames(b, 0);
        assert_eq!(w.unload_unused(10), 0);
        assert_eq!(w.unload_unused(UNLOAD_DELAY_TICKS + 1), 1);
        assert!(w.is_loaded(a) && !w.is_loaded(b));
        w.remove_viewer(a, 100);
        assert_eq!(w.unload_unused(100 + UNLOAD_DELAY_TICKS), 1);
    }

    #[test]
    fn keeps_changed_chunks() {
        let mut w = World::flat_overworld(FlatSettings::default());
        let stone = BlockState::default_of("stone").unwrap();
        let changed = BlockPos::new(40, 10, 40);
        w.set_block(changed, stone, 0);
        // Setting a block to what it already is changes nothing.
        w.set_block(BlockPos::new(-80, 10, -80), BlockState::AIR, 0);
        assert_eq!(w.unload_unused(UNLOAD_DELAY_TICKS + 1), 1);
        assert_eq!(w.block(changed, UNLOAD_DELAY_TICKS + 1), stone);
    }
}
