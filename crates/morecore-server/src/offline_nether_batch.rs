//! Off-tick, in-memory Nether surface staging for fixed requests.
//! This owns its workers and returns no partial array if any column fails.
//! It never touches a server world, chunk files, or runtime chunk queues.
use std::collections::BTreeSet;

use morecore_types::ChunkPos;
use morecore_world::{Chunk, worldgen_density::SeededDryNether};
use rayon::prelude::*;

const MAX_CHUNKS: usize = 16;
const MAX_WORKERS: usize = 4;
const MAX_CHUNK_COORD: i32 = 1_874_998;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BatchError {
    Limits,
    OutOfBounds(ChunkPos),
    Duplicate(ChunkPos),
    WorkerPool,
    SeedUnsupported,
    SnapshotUnavailable(ChunkPos),
}

/// Returns snapshots in caller order. The first failure is reported in caller
/// order too, regardless of which worker happens to finish first.
pub fn stage_nether_surface_batch(
    seed: i64,
    positions: &[ChunkPos],
    workers: usize,
) -> Result<Vec<Chunk>, BatchError> {
    if !(1..=MAX_CHUNKS).contains(&positions.len()) || !(1..=MAX_WORKERS).contains(&workers) {
        return Err(BatchError::Limits);
    }
    let mut seen = BTreeSet::new();
    for &pos in positions {
        if !(-MAX_CHUNK_COORD..=MAX_CHUNK_COORD).contains(&pos.x)
            || !(-MAX_CHUNK_COORD..=MAX_CHUNK_COORD).contains(&pos.z)
        {
            return Err(BatchError::OutOfBounds(pos));
        }
        if !seen.insert((pos.x, pos.z)) {
            return Err(BatchError::Duplicate(pos));
        }
    }
    let surface = SeededDryNether::from_seed(seed).ok_or(BatchError::SeedUnsupported)?;
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(workers.min(positions.len()))
        .build()
        .map_err(|_| BatchError::WorkerPool)?;
    pool.install(|| {
        positions
            .par_iter()
            .map(|&pos| {
                surface
                    .stage_mixed_supported_surface(pos)
                    .ok_or(BatchError::SnapshotUnavailable(pos))
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_surface_batch_keeps_exact_inputs_and_error_order() {
        let [a, b] = [ChunkPos::new(-32, -32), ChunkPos::new(0, -16)];
        let request = [b, a];
        let single = stage_nether_surface_batch(0, &request, 1).unwrap();
        let multi = stage_nether_surface_batch(0, &request, 2).unwrap();
        assert_eq!(multi.iter().map(Chunk::pos).collect::<Vec<_>>(), request);
        for (x, y) in single.iter().zip(&multi) {
            for z in 0..16 {
                for y0 in 0..128 {
                    for x0 in 0..16 {
                        assert_eq!(x.block(x0, y0, z), y.block(x0, y0, z));
                        assert_eq!(x.biome(x0, y0, z), y.biome(x0, y0, z));
                    }
                }
            }
        }
        let [ambiguous, outside] = [ChunkPos::new(-12, 4), ChunkPos::new(i32::MAX, 0)];
        assert_eq!(
            stage_nether_surface_batch(0, &[a, ambiguous, b], 3).err(),
            Some(BatchError::SnapshotUnavailable(ambiguous))
        );
        assert_eq!(
            stage_nether_surface_batch(0, &[a, a], 2).err(),
            Some(BatchError::Duplicate(a))
        );
        assert_eq!(
            stage_nether_surface_batch(0, &[outside], 1).err(),
            Some(BatchError::OutOfBounds(outside))
        );
        assert_eq!(
            stage_nether_surface_batch(0, &[a], 0).err(),
            Some(BatchError::Limits)
        );
    }
}
