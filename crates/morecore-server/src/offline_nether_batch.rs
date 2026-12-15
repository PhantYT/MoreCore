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
    EnvelopeUnavailable(ChunkPos),
    GlowstoneUnavailable(ChunkPos),
    FireUnavailable(ChunkPos),
    ClosedSpringUnavailable(ChunkPos),
    MagmaOreUnavailable(ChunkPos),
    QuartzOreUnavailable(ChunkPos),
}

/// Returns snapshots in caller order. The first failure is reported in caller
/// order too, regardless of which worker happens to finish first.
pub fn stage_nether_surface_batch(
    seed: i64,
    positions: &[ChunkPos],
    workers: usize,
) -> Result<Vec<Chunk>, BatchError> {
    stage_nether_batch(seed, positions, workers, false)
}

fn stage_nether_batch(
    seed: i64,
    positions: &[ChunkPos],
    workers: usize,
    carved: bool,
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
                let snapshot = if carved {
                    morecore_world::worldgen_carver::stage_carved_nether_chunk(seed, pos)
                        .map(|result| result.chunk)
                } else {
                    surface.stage_mixed_supported_surface(pos)
                };
                snapshot.ok_or(BatchError::SnapshotUnavailable(pos))
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .collect()
}

/// Stage a complete 3×3 base-surface neighborhood off-tick and rebuild
/// center block light in the full dimension envelope from emitting states across its
/// edges. No sky light, saved data, or runtime generation is involved.
pub fn stage_lit_nether_center(seed: i64, center: ChunkPos, workers: usize) -> Result<Chunk, BatchError> {
    stage_lit_center(seed, center, workers, false)
}

/// Stage and relight the full offline post-carver neighborhood. Neither the raw
/// surface path nor a partial neighborhood is substituted on a failed carve.
pub fn stage_lit_carved_nether_center(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<Chunk, BatchError> {
    stage_lit_center(seed, center, workers, true)
}

fn stage_lit_center(seed: i64, center: ChunkPos, workers: usize, carved: bool) -> Result<Chunk, BatchError> {
    let positions = neighborhood(center)?;
    let chunks = stage_nether_batch(seed, &positions, workers, carved)?;
    let chunks = chunks
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(light_center(chunks))
}

fn neighborhood(center: ChunkPos) -> Result<Vec<ChunkPos>, BatchError> {
    let mut positions = Vec::with_capacity(9);
    for dz in -1..=1 {
        for dx in -1..=1 {
            let x = center.x.checked_add(dx).ok_or(BatchError::OutOfBounds(center))?;
            let z = center.z.checked_add(dz).ok_or(BatchError::OutOfBounds(center))?;
            positions.push(ChunkPos::new(x, z));
        }
    }
    Ok(positions)
}

/// Run only the two supported glowstone variants on the owned carved 3×3 snapshot.
/// The returned traces are diagnostics, not an eligible runtime chunk or a save.
pub fn stage_nether_glowstone_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<[morecore_world::worldgen_features::GlowstoneVariantResult; 2], BatchError> {
    Ok(stage_nether_glowstone_neighborhood(seed, center, workers)?.1)
}

type GlowstonePair = [morecore_world::worldgen_features::GlowstoneVariantResult; 2];

fn stage_nether_glowstone_neighborhood(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<([Chunk; 9], GlowstonePair), BatchError> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let mut chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::GlowstoneUnavailable(center))?;
    let variants =
        morecore_world::worldgen_features::place_seeded_offline_nether_glowstone_pair(&mut chunks, seed)
            .ok_or(BatchError::GlowstoneUnavailable(center))?;
    Ok((chunks, variants))
}

/// The relit center of the owned post-pair neighborhood and its two feature traces.
pub struct GlowstoneLightPreview {
    pub center: Chunk,
    pub variants: GlowstonePair,
}

/// Relight once, after both glowstone variants finish on the full neighborhood.
pub fn stage_lit_nether_glowstone_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<GlowstoneLightPreview, BatchError> {
    let (chunks, variants) = stage_nether_glowstone_neighborhood(seed, center, workers)?;
    let chunks = chunks
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(GlowstoneLightPreview {
        center: light_center(chunks),
        variants,
    })
}

/// Run only the normal-fire feature over an owned natural carved neighborhood.
pub fn stage_nether_fire_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<Vec<morecore_world::worldgen_features::NetherFireInvocation>, BatchError> {
    stage_nether_fire_variant_preview(seed, center, workers, false)
}

/// Stage only the normal or soul-fire variant on the natural carved scratch neighborhood.
pub fn stage_nether_fire_variant_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
    soul: bool,
) -> Result<Vec<morecore_world::worldgen_features::NetherFireInvocation>, BatchError> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let mut chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::FireUnavailable(center))?;
    let place = if soul {
        morecore_world::worldgen_features::place_seeded_offline_nether_soul_fire
    } else {
        morecore_world::worldgen_features::place_seeded_offline_nether_fire
    };
    place(&mut chunks, seed)
        .map(|(trace, _)| trace)
        .ok_or(BatchError::FireUnavailable(center))
}

/// Preview the closed lava spring on a freshly staged 3×3 carved neighborhood.
/// Only the intent trace and final random stream escape; no terrain is changed.
pub fn stage_nether_closed_spring_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<
    (
        Vec<morecore_world::worldgen_features::NetherLavaSpringInvocation>,
        morecore_world::worldgen_random::DecorationRandom,
    ),
    BatchError,
> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::ClosedSpringUnavailable(center))?;
    morecore_world::worldgen_features::preview_carved_nether_closed_spring(&chunks, seed)
        .ok_or(BatchError::ClosedSpringUnavailable(center))
}

/// Preview the default magma ore feature on a freshly staged 3×3 carved neighborhood.
/// Only the intent trace and final random stream escape; no terrain is changed.
pub fn stage_nether_magma_ore_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<
    (
        Vec<morecore_world::worldgen_magma::NetherMagmaOreInvocation>,
        morecore_world::worldgen_random::DecorationRandom,
    ),
    BatchError,
> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::MagmaOreUnavailable(center))?;
    morecore_world::worldgen_features::preview_carved_nether_magma_ore(&chunks, seed)
        .ok_or(BatchError::MagmaOreUnavailable(center))
}

/// Preview the two quartz variants on freshly carved 3×3 scratch terrain.
pub fn stage_nether_quartz_ore_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<[morecore_world::worldgen_magma::NetherQuartzOreRun; 2], BatchError> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::QuartzOreUnavailable(center))?;
    morecore_world::worldgen_features::preview_carved_nether_quartz_pair(&chunks, seed)
        .ok_or(BatchError::QuartzOreUnavailable(center))
}

// Only called with the exact row-major 3×3 neighborhood above.
fn light_center(chunks: Vec<Chunk>) -> Chunk {
    use std::sync::Arc;
    let mut neighbors = std::array::from_fn(|_| None);
    for (slot, chunk) in neighbors.iter_mut().zip(chunks) {
        *slot = Some(Arc::new(chunk));
    }
    let center = neighbors[4].take().expect("internal 3x3 center");
    let light = morecore_world::block_light::calculate(&center, &neighbors);
    let mut center = Arc::unwrap_or_clone(center);
    center.replace_block_light(light);
    center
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

    #[test]
    fn offline_nether_lighting_collects_emitters_across_the_center_boundary() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::Dimension;
        let biome = biome_by_name("minecraft:nether_wastes").unwrap();
        let mut chunks = Vec::new();
        for z in -1..=1 {
            for x in -1..=1 {
                chunks.push(Chunk::new_in_dimension(
                    ChunkPos::new(x, z),
                    0,
                    128,
                    biome,
                    Dimension::Nether,
                ));
            }
        }
        chunks[3]
            .set_block_deferred_light(15, 64, 7, BlockState::parse("lava[level=0]").unwrap())
            .unwrap();
        assert_eq!(chunks[4].block_light_at(0, 64, 7), 0);
        let center = light_center(chunks);
        assert_eq!(center.pos(), ChunkPos::new(0, 0));
        assert_eq!(center.block_light_at(0, 64, 7), 14);
        assert_eq!(center.block_light_at(1, 64, 7), 13);
        assert_eq!(center.sky_light_at(0, 64, 7), 0);
        assert!(stage_lit_nether_center(0, ChunkPos::new(i32::MAX, 0), 2).is_err());
    }

    #[test]
    fn nether_light_reaches_upper_envelope_across_the_chunk_edge() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::Dimension;
        let biome = biome_by_name("minecraft:nether_wastes").unwrap();
        let mut chunks = Vec::new();
        for z in -1..=1 {
            for x in -1..=1 {
                chunks.push(Chunk::new_in_dimension(
                    ChunkPos::new(x, z),
                    0,
                    128,
                    biome,
                    Dimension::Nether,
                ));
            }
        }
        chunks[3]
            .set_block_deferred_light(15, 127, 7, BlockState::parse("lava[level=0]").unwrap())
            .unwrap();
        let center = light_center(
            chunks
                .into_iter()
                .map(|chunk| chunk.into_unlit_nether_envelope().unwrap())
                .collect(),
        );
        assert_eq!(center.height(), Dimension::Nether.height());
        assert_eq!(center.block_light().len(), 18);
        assert_eq!(center.block_light_at(0, 127, 7), 14);
        assert_eq!(center.block_light_at(0, 128, 7), 13);
        assert_eq!(center.block_light_at(0, 140, 7), 1);
        assert_eq!(center.block_light_at(0, 141, 7), 0);
        assert_eq!(center.sky_light_at(0, 128, 7), 0);
        assert_eq!(center.block(0, 128, 7), BlockState::AIR);
    }
}
