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
    BasaltPillarUnavailable(ChunkPos),
    DeltaUnavailable(ChunkPos),
    SelectedStagesUnavailable(ChunkPos),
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
    let invalid = BatchError::EnvelopeUnavailable(center);
    let mut complete: [Chunk; 9] = chunks.try_into().map_err(|_| invalid)?;
    morecore_world::block_light::relight_complete_center(&mut complete).ok_or(invalid)?;
    let [_, _, _, _, center, ..] = complete;
    Ok(center)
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

/// Preview the default basalt pillar feature on a freshly staged 3×3 carved neighborhood.
/// Only the intent trace and final random stream escape; no terrain is changed.
pub fn stage_nether_basalt_pillar_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<
    (
        Vec<morecore_world::worldgen_basalt_pillar::NetherPlacedPillarAttempt>,
        morecore_world::worldgen_random::DecorationRandom,
    ),
    BatchError,
> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::BasaltPillarUnavailable(center))?;
    morecore_world::worldgen_basalt_pillar::preview_carved_nether_basalt_pillar(&chunks, seed)
        .ok_or(BatchError::BasaltPillarUnavailable(center))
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

/// The relit center of the owned post-quartz neighborhood.
pub struct QuartzLightPreview {
    pub center: Chunk,
    pub variants: [morecore_world::worldgen_magma::NetherQuartzOreRun; 2],
}

/// Apply the two selected Java quartz variants before rebuilding center light.
/// No other features, runtime structures, or saved chunks are touched.
pub fn stage_lit_nether_quartz_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<QuartzLightPreview, BatchError> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let mut chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::QuartzOreUnavailable(center))?;
    let variants =
        morecore_world::worldgen_features::place_seeded_offline_nether_quartz_pair(&mut chunks, seed)
            .ok_or(BatchError::QuartzOreUnavailable(center))?;
    let lit_inputs = chunks
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(QuartzLightPreview {
        center: light_center(lit_inputs),
        variants,
    })
}

#[cfg(test)]
mod quartz_light_tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn native_quartz_writes_reach_lit_center_without_changing_lava_light() {
        let center = ChunkPos::new(0, -16);
        let before = stage_lit_carved_nether_center(0, center, 2).unwrap();
        let QuartzLightPreview {
            center: after,
            variants,
        } = stage_lit_nether_quartz_preview(0, center, 2).unwrap();
        let native_writes =
            include_str!("../../../tools/datagen/worldgen-nether-natural-quartz-ore-1.21.11.txt")
                .lines()
                .filter_map(|line| {
                    let mut coords = line.strip_prefix("write ")?.split_whitespace();
                    let mut next = || coords.next().unwrap().parse::<i32>().unwrap();
                    Some([next(), next(), next()])
                })
                .collect::<Vec<_>>();
        let staged_writes = variants
            .iter()
            .flat_map(|run| &run.attempts)
            .flat_map(|call| call.writes.iter().copied())
            .collect::<Vec<_>>();
        assert_eq!(native_writes.len(), 183);
        assert_eq!(staged_writes, native_writes);
        let local = native_writes
            .into_iter()
            .filter(|[x, _, z]| x.div_euclid(16) == center.x && z.div_euclid(16) == center.z)
            .collect::<BTreeSet<_>>();
        assert_eq!(local.len(), 167);
        for x in 0..16 {
            for z in -256..-240 {
                for y in 0..128 {
                    if local.contains(&[x, y, z]) {
                        assert_eq!(before.block(x, y, z).block().name, "netherrack");
                        assert_eq!(after.block(x, y, z).block().name, "nether_quartz_ore");
                    } else {
                        assert_eq!(before.block(x, y, z), after.block(x, y, z));
                    }
                }
            }
        }
        let (old, new) = (before.block_light(), after.block_light());
        assert_eq!((old.len(), new.len()), (18, 18));
        assert!(old.iter().any(|layer| (0..4096).any(|i| layer.get(i) > 0)));
        for (old, new) in old.iter().zip(new) {
            assert!((0..4096).all(|i| old.get(i) == new.get(i)));
        }
    }
}

/// The freshly lit center and the earlier magma write intentions used for it.
pub struct MagmaLightPreview {
    pub center: Chunk,
    pub trace: Vec<morecore_world::worldgen_magma::NetherMagmaOreInvocation>,
    pub random: morecore_world::worldgen_random::DecorationRandom,
}

/// Run just the selected magma ore feature, then recompute block light after
/// all its writes on the owned neighborhood. Neither stage reads or saves files.
pub fn stage_lit_nether_magma_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<MagmaLightPreview, BatchError> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let mut chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::MagmaOreUnavailable(center))?;
    let (trace, random) = morecore_world::worldgen_features::preview_carved_nether_magma_ore(&chunks, seed)
        .ok_or(BatchError::MagmaOreUnavailable(center))?;
    let magma = morecore_data::BlockState::default_of("magma_block")
        .ok_or(BatchError::MagmaOreUnavailable(center))?;
    for call in &trace {
        for &[x, y, z] in &call.writes {
            let dx = x.div_euclid(16) - center.x + 1;
            let dz = z.div_euclid(16) - center.z + 1;
            if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
                return Err(BatchError::MagmaOreUnavailable(center));
            }
            chunks[(dz * 3 + dx) as usize]
                .set_block_deferred_light(x, y, z, magma)
                .ok_or(BatchError::MagmaOreUnavailable(center))?;
        }
    }
    let chunks = chunks
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(MagmaLightPreview {
        center: light_center(chunks),
        trace,
        random,
    })
}

#[cfg(test)]
mod magma_light_tests {
    use super::*;
    use std::{collections::BTreeSet, fmt::Write};

    #[test]
    fn natural_magma_then_light_matches_java_and_changes_center_edges() {
        let pos = ChunkPos::new(4, -16);
        let before = stage_lit_carved_nether_center(0, pos, 2).unwrap();
        let MagmaLightPreview {
            center,
            trace,
            mut random,
        } = stage_lit_nether_magma_preview(0, pos, 2).unwrap();
        let mut actual = String::from("seed 0 4 -16\n");
        let mut writes = BTreeSet::new();
        for call in &trace {
            let [x, y, z] = call.origin;
            writeln!(actual, "candidate {x} {y} {z}").unwrap();
            for [x, y, z] in &call.writes {
                assert!(writes.insert(format!("write {x} {y} {z}")));
            }
        }
        for row in &writes {
            writeln!(actual, "{row}").unwrap();
        }
        writeln!(
            actual,
            "end {} {} {:016x}",
            trace.len(),
            writes.len(),
            random.next_u64()
        )
        .unwrap();
        let old = before.block_light();
        let new = center.block_light();
        assert_eq!((old.len(), new.len()), (18, 18));
        let (mut changed, mut edge, mut lower) = (0, 0, 0);
        for (section, (old, new)) in old.iter().zip(new).enumerate() {
            for i in 0..4096 {
                let (previous, after) = (old.get(i), new.get(i));
                if previous == after {
                    continue;
                }
                let (x, y, z) = (i % 16, section as i32 * 16 - 16 + (i / 256) as i32, (i / 16) % 16);
                changed += 1;
                edge += usize::from(x == 0 || x == 15 || z == 0 || z == 15);
                lower += usize::from(after < previous);
                writeln!(actual, "delta {x} {y} {z} {previous} {after}").unwrap();
            }
        }
        assert_eq!((changed, edge, lower), (144, 38, 0));
        writeln!(actual, "light_changed {changed} {edge} {lower}").unwrap();
        for (section, layer) in new.iter().enumerate() {
            write!(actual, "light {} ", section as i32 - 1).unwrap();
            let (mut previous, mut count) = (layer.get(0), 0);
            for i in 0..4096 {
                let value = layer.get(i);
                if value != previous {
                    write!(actual, "{count}:{previous:x},").unwrap();
                    previous = value;
                    count = 0;
                }
                count += 1;
            }
            writeln!(actual, "{count}:{previous:x}").unwrap();
        }
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-magma-then-light-1.21.11.txt")
        );
    }
}

/// The freshly lit center and the earlier lava/magma intents used for it.
pub struct DeltaLightPreview {
    pub center: Chunk,
    pub delta: morecore_world::worldgen_nether_delta::PlacedNetherDeltaPreview,
}

/// Apply just the placed delta preview to private carved scratch, then compute
/// block light. Source lava is static: no fluid tick queue or data files exist.
pub fn stage_lit_nether_delta_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<DeltaLightPreview, BatchError> {
    let positions = neighborhood(center)?;
    let snapshots = stage_nether_batch(seed, &positions, workers, true)?;
    let mut chunks: [Chunk; 9] = snapshots
        .try_into()
        .map_err(|_| BatchError::DeltaUnavailable(center))?;
    let delta = morecore_world::worldgen_nether_delta::place_seeded_offline_nether_delta(&mut chunks, seed)
        .ok_or(BatchError::DeltaUnavailable(center))?;
    let chunks = chunks
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(DeltaLightPreview {
        center: light_center(chunks),
        delta,
    })
}

#[cfg(test)]
mod delta_light_tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn natural_delta_then_light_matches_java_and_rejected_control() {
        for (center_x, expected) in [
            (
                -1,
                include_str!("../../../tools/datagen/worldgen-nether-delta-then-light-1.21.11.txt"),
            ),
            (
                4,
                include_str!("../../../tools/datagen/worldgen-nether-delta-then-light-rejected-1.21.11.txt"),
            ),
        ] {
            let pos = ChunkPos::new(center_x, -16);
            let before = stage_lit_carved_nether_center(0, pos, 2).unwrap();
            let DeltaLightPreview { center, mut delta } = stage_lit_nether_delta_preview(0, pos, 2).unwrap();
            let mut actual = String::new();
            for s in &delta.searches {
                writeln!(actual, "scan {} {} {}", s.x, s.z, s.height).unwrap();
            }
            let (mut accepted, mut magma, mut lava, mut seam) = (0, 0, 0, 0);
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for call in &delta.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for w in &call.writes {
                    let [x, y, z] = w.at;
                    let is_lava = w.state.block().name == "lava";
                    if is_lava {
                        lava += 1;
                    } else {
                        magma += 1;
                    }
                    seam += usize::from(x.div_euclid(16) != center_x || z.div_euclid(16) != -16);
                    for word in [x, y, z, i32::from(is_lava)] {
                        hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                    }
                }
            }
            writeln!(
                actual,
                "end {} {} {} {accepted} {magma} {lava} {seam} {hash:016x} {:016x}",
                magma + lava > 0,
                delta.searches.len(),
                delta.attempts.len(),
                delta.random.next_u64()
            )
            .unwrap();
            let old = before.block_light();
            let new = center.block_light();
            assert_eq!((old.len(), new.len()), (18, 18));
            let (mut changed, mut edge, mut lower) = (0, 0, 0);
            let mut delta_hash = 0xcbf2_9ce4_8422_2325_u64;
            for (section, (old, new)) in old.iter().zip(new).enumerate() {
                for i in 0..4096 {
                    let (previous, after) = (old.get(i), new.get(i));
                    if previous == after {
                        continue;
                    }
                    let (x, y, z) = (i % 16, section as i32 * 16 - 16 + (i / 256) as i32, (i / 16) % 16);
                    changed += 1;
                    edge += usize::from(x == 0 || x == 15 || z == 0 || z == 15);
                    lower += usize::from(after < previous);
                    for word in [x as i32, y, z as i32, i32::from(previous), i32::from(after)] {
                        delta_hash = (delta_hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                    }
                }
            }
            if center_x < 0 {
                assert!(changed > 0 && edge > 0 && magma > 0 && lava > 0);
            } else {
                assert_eq!((changed, edge, lower, magma, lava), (0, 0, 0, 0, 0));
            }
            writeln!(actual, "light_changed {changed} {edge} {lower} {delta_hash:016x}").unwrap();
            for (section, layer) in new.iter().enumerate() {
                write!(actual, "light {} ", section as i32 - 1).unwrap();
                let (mut previous, mut count) = (layer.get(0), 0);
                for i in 0..4096 {
                    let value = layer.get(i);
                    if value != previous {
                        write!(actual, "{count}:{previous:x},").unwrap();
                        previous = value;
                        count = 0;
                    }
                    count += 1;
                }
                writeln!(actual, "{count}:{previous:x}").unwrap();
            }
            assert_eq!(
                actual,
                expected
                    .lines()
                    .skip(1)
                    .map(|s| format!("{s}\n"))
                    .collect::<String>()
            );
        }
    }
}

/// Scratch-only selected early decorations and the downstream center block light.
pub struct SelectedNetherStagesPreview {
    pub center: Chunk,
    pub early: morecore_world::worldgen_nether_delta::NetherDeltaThenBlobsPreview,
    pub ores: morecore_world::worldgen_features::NetherGoldQuartzOrePreview,
}

/// Stage-4 delta, then stage-7 basalt/blackstone blobs, magma, gold, quartz
/// in verified relative order, then block light. Other native features and
/// structure stages are deliberately absent. No writes escape scratch.
pub fn stage_selected_nether_stages_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<SelectedNetherStagesPreview, BatchError> {
    use morecore_data::BlockState;
    use morecore_world::{
        worldgen_features::preview_carved_nether_selected_ores_with_gold,
        worldgen_magma::NetherSelectedBandedOre,
        worldgen_nether_delta::place_seeded_offline_nether_delta_then_blobs,
    };
    let err = BatchError::SelectedStagesUnavailable(center);
    let snapshots = stage_nether_batch(seed, &neighborhood(center)?, workers, true)?;
    let mut scratch: [Chunk; 9] = snapshots.try_into().map_err(|_| err)?;
    let early = place_seeded_offline_nether_delta_then_blobs(&mut scratch, seed).ok_or(err)?;
    let apply =
        |scratch: &mut [Chunk; 9], [x, y, z]: [i32; 3], state: BlockState| -> Result<(), BatchError> {
            let dx = x.div_euclid(16) - center.x + 1;
            let dz = z.div_euclid(16) - center.z + 1;
            if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
                return Err(err);
            }
            scratch[(dz * 3 + dx) as usize]
                .set_block_deferred_light(x, y, z, state)
                .ok_or(err)?;
            Ok(())
        };
    let ores = preview_carved_nether_selected_ores_with_gold(&scratch, seed).ok_or(err)?;
    let magma = BlockState::default_of("magma_block").ok_or(err)?;
    for call in &ores.magma {
        for &pos in &call.writes {
            apply(&mut scratch, pos, magma)?;
        }
    }
    for run in &ores.banded {
        let state = match run.variant {
            NetherSelectedBandedOre::Gold(_) => BlockState::default_of("nether_gold_ore"),
            NetherSelectedBandedOre::Quartz(_) => BlockState::default_of("nether_quartz_ore"),
        }
        .ok_or(err)?;
        for call in &run.attempts {
            for &pos in &call.writes {
                apply(&mut scratch, pos, state)?;
            }
        }
    }
    let chunks = scratch
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(SelectedNetherStagesPreview {
        center: light_center(chunks),
        early,
        ores,
    })
}

#[cfg(test)]
mod selected_stages_tests {
    use super::*;
    use morecore_world::{
        worldgen_features::NetherQuartzOrePlacement,
        worldgen_magma::{NetherGoldOrePlacement, NetherSelectedBandedOre},
        worldgen_nether_blobs::NetherReplacementBlob,
    };
    use std::fmt::Write;

    struct Recorder {
        out: String,
        chunk: ChunkPos,
        scans: usize,
        candidates: usize,
        accepted: usize,
        writes: usize,
        seams: usize,
        digest: u64,
    }
    impl Recorder {
        fn section(&mut self, name: &str) {
            writeln!(self.out, "variant {name}").unwrap();
            (
                self.scans,
                self.candidates,
                self.accepted,
                self.writes,
                self.seams,
            ) = (0, 0, 0, 0, 0);
            self.digest = 0xcbf2_9ce4_8422_2325;
        }
        fn scan(&mut self, x: i32, z: i32, y: i32) {
            self.scans += 1;
            writeln!(self.out, "scan {x} {z} {y}").unwrap();
        }
        fn candidate(&mut self, [x, y, z]: [i32; 3], accepted: bool) {
            self.candidates += 1;
            writeln!(self.out, "candidate {x} {y} {z}").unwrap();
            if accepted {
                self.accepted += 1;
                writeln!(self.out, "accepted {x} {y} {z}").unwrap();
            }
        }
        fn write(&mut self, [x, y, z]: [i32; 3], state: i32) {
            self.writes += 1;
            self.seams += usize::from(x.div_euclid(16) != self.chunk.x || z.div_euclid(16) != self.chunk.z);
            for word in [x, y, z, state] {
                self.digest = (self.digest ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            }
        }
        fn end(&mut self, next_random: u64) {
            writeln!(
                self.out,
                "end {} {} {} {} {} {} {:016x} {next_random:016x}",
                self.writes > 0,
                self.scans,
                self.candidates,
                self.accepted,
                self.writes,
                self.seams,
                self.digest
            )
            .unwrap();
        }
    }

    #[test]
    fn natural_selected_early_ore_and_light_stages_match_native_dimension_order() {
        let pos = ChunkPos::new(-1, -16);
        let before = stage_lit_carved_nether_center(0, pos, 2).unwrap();
        let SelectedNetherStagesPreview {
            center,
            mut early,
            mut ores,
        } = stage_selected_nether_stages_preview(0, pos, 2).unwrap();
        let mut r = Recorder {
            out: String::from("seed 0 -1 -16\n"),
            chunk: pos,
            scans: 0,
            candidates: 0,
            accepted: 0,
            writes: 0,
            seams: 0,
            digest: 0,
        };
        r.section("delta");
        for s in early.delta.searches {
            r.scan(s.x, s.z, s.height);
        }
        for call in early.delta.attempts {
            r.candidate(call.origin, call.biome_accepted);
            for w in call.writes {
                r.write(w.at, i32::from(w.state.block().name == "lava"));
            }
        }
        r.end(early.delta.random.next_u64());
        for mut run in early.blobs {
            let (name, state) = match run.kind {
                NetherReplacementBlob::Basalt => ("basalt_blobs", 2),
                NetherReplacementBlob::Blackstone => ("blackstone_blobs", 3),
            };
            r.section(name);
            for call in run.attempts {
                r.candidate(call.origin, call.biome_accepted);
                for at in call.writes {
                    r.write(at, state);
                }
            }
            r.end(run.random.next_u64());
        }
        r.section("ore_magma");
        for call in ores.magma {
            r.candidate(call.origin, true);
            for at in call.writes {
                r.write(at, 0);
            }
        }
        r.end(ores.magma_random.next_u64());
        for mut run in ores.banded {
            let (name, state) = match run.variant {
                NetherSelectedBandedOre::Gold(NetherGoldOrePlacement::Deltas) => ("ore_gold_deltas", 4),
                NetherSelectedBandedOre::Gold(NetherGoldOrePlacement::Nether) => ("ore_gold_nether", 4),
                NetherSelectedBandedOre::Quartz(NetherQuartzOrePlacement::Deltas) => ("ore_quartz_deltas", 5),
                NetherSelectedBandedOre::Quartz(NetherQuartzOrePlacement::Nether) => ("ore_quartz_nether", 5),
            };
            r.section(name);
            for call in run.attempts {
                r.candidate(call.origin, call.biome_accepted);
                for at in call.writes {
                    r.write(at, state);
                }
            }
            r.end(run.random.next_u64());
        }
        let old = before.block_light();
        let new = center.block_light();
        let delta_only = stage_lit_nether_delta_preview(0, pos, 2).unwrap();
        let delta_light = delta_only.center.block_light();
        assert_eq!(
            delta_light
                .iter()
                .zip(new)
                .map(|(delta, final_layer)| {
                    (0..4096).filter(|&i| delta.get(i) != final_layer.get(i)).count()
                })
                .sum::<usize>(),
            9
        );
        assert_eq!((old.len(), new.len()), (18, 18));
        let (mut changed, mut edge, mut lower) = (0, 0, 0);
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for (section, (old, new)) in old.iter().zip(new).enumerate() {
            for i in 0..4096 {
                let (previous, after) = (old.get(i), new.get(i));
                if previous == after {
                    continue;
                }
                let (x, y, z) = (
                    (i % 16) as i32,
                    section as i32 * 16 - 16 + (i / 256) as i32,
                    ((i / 16) % 16) as i32,
                );
                changed += 1;
                edge += usize::from(x == 0 || x == 15 || z == 0 || z == 15);
                lower += usize::from(after < previous);
                for word in [x, y, z, i32::from(previous), i32::from(after)] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        assert!(changed > 0 && edge > 0);
        writeln!(r.out, "light_changed {changed} {edge} {lower} {hash:016x}").unwrap();
        for (section, layer) in new.iter().enumerate() {
            write!(r.out, "light {} ", section as i32 - 1).unwrap();
            let (mut previous, mut count) = (layer.get(0), 0);
            for i in 0..4096 {
                let value = layer.get(i);
                if value != previous {
                    write!(r.out, "{count}:{previous:x},").unwrap();
                    previous = value;
                    count = 0;
                }
                count += 1;
            }
            writeln!(r.out, "{count}:{previous:x}").unwrap();
        }
        assert_eq!(
            r.out,
            include_str!("../../../tools/datagen/worldgen-nether-selected-stages-1.21.11.txt")
        );
    }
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

/// The center light envelope after the selected static lava-source stages.
pub struct FluidSourceLightPreview {
    pub center: Chunk,
    pub stages: morecore_world::worldgen_features::NetherFluidSourcePreview,
}

/// Apply the selected decoration sequence to private carved snapshots, then
/// light the center with its neighbors. This does not schedule fluid ticks
/// or publish any runtime chunks or files.
pub fn stage_lit_nether_fluid_source_preview(
    seed: i64,
    center: ChunkPos,
    workers: usize,
) -> Result<FluidSourceLightPreview, BatchError> {
    use morecore_world::worldgen_features::place_seeded_offline_nether_fluid_sources;

    let err = BatchError::SelectedStagesUnavailable(center);
    let snapshots = stage_nether_batch(seed, &neighborhood(center)?, workers, true)?;
    let mut scratch: [Chunk; 9] = snapshots.try_into().map_err(|_| err)?;
    let stages = place_seeded_offline_nether_fluid_sources(&mut scratch, seed).ok_or(err)?;
    let envelopes = scratch
        .into_iter()
        .map(|chunk| {
            let pos = chunk.pos();
            chunk
                .into_unlit_nether_envelope()
                .ok_or(BatchError::EnvelopeUnavailable(pos))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(FluidSourceLightPreview {
        center: light_center(envelopes),
        stages,
    })
}

#[cfg(test)]
mod source_intent_light_tests {
    use super::*;
    use morecore_data::BlockState;
    use morecore_world::{
        worldgen_features::preview_carved_nether_magma_ore, worldgen_nether_blobs::NetherReplacementBlob,
    };
    use std::fmt::Write;

    fn scratch(seed: i64, center: ChunkPos) -> Result<[Chunk; 9], BatchError> {
        stage_nether_batch(seed, &neighborhood(center)?, 2, true)?
            .try_into()
            .map_err(|_| BatchError::SnapshotUnavailable(center))
    }

    fn set(scratch: &mut [Chunk; 9], center: ChunkPos, [x, y, z]: [i32; 3], state: BlockState) {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        assert!((0..3).contains(&dx) && (0..3).contains(&dz));
        scratch[(dz * 3 + dx) as usize]
            .set_block_deferred_light(x, y, z, state)
            .unwrap();
    }

    fn light(scratch: [Chunk; 9]) -> Chunk {
        light_center(
            scratch
                .into_iter()
                .map(|chunk| chunk.into_unlit_nether_envelope().unwrap())
                .collect(),
        )
    }

    fn rle(center: &Chunk) -> String {
        let mut output = String::new();
        for (section, layer) in center.block_light().iter().enumerate() {
            write!(output, "light {} ", section as i32 - 1).unwrap();
            let (mut value, mut count) = (layer.get(0), 0);
            for i in 0..4096 {
                let v = layer.get(i);
                if v != value {
                    write!(output, "{count}:{value:x},").unwrap();
                    value = v;
                    count = 0;
                }
                count += 1;
            }
            writeln!(output, "{count}:{value:x}").unwrap();
        }
        output
    }

    #[test]
    fn native_lava_source_intents_affect_light_without_advancing_fluid_ticks() {
        let center = ChunkPos::new(0, -16);
        let mut control = scratch(0, center).unwrap();
        let FluidSourceLightPreview {
            center: seeded,
            stages: plan,
        } = stage_lit_nether_fluid_source_preview(0, center, 2).unwrap();
        let edge = ChunkPos::new(1_874_998, 0);
        // Cannot stage even a partial result if a requested neighbor crosses the bound.
        assert!(matches!(
            stage_lit_nether_fluid_source_preview(0, edge, 2),
            Err(BatchError::OutOfBounds(_))
        ));
        for call in &plan.early.delta.attempts {
            for w in &call.writes {
                set(&mut control, center, w.at, w.state);
            }
        }
        for run in &plan.early.blobs {
            let state = match run.kind {
                NetherReplacementBlob::Basalt => BlockState::parse("basalt[axis=y]"),
                NetherReplacementBlob::Blackstone => BlockState::default_of("blackstone"),
            }
            .unwrap();
            for attempt in &run.attempts {
                for &at in &attempt.writes {
                    set(&mut control, center, at, state);
                }
            }
        }
        let mut sources = 0;
        for run in plan.open.iter().chain(&plan.closed) {
            for call in &run.attempts {
                if let Some(intent) = call.intent {
                    assert_eq!(intent.lava_tick_delay, 0);
                    sources += 1;
                }
            }
        }
        let (control_magma, mut control_rng) = preview_carved_nether_magma_ore(&control, 0).unwrap();
        // Native no-springs control preserves the ordered magma trace.
        assert_eq!(control_magma, plan.magma);
        assert_eq!(control_rng.next_u64(), plan.magma_random.clone().next_u64());
        let magma = BlockState::default_of("magma_block").unwrap();
        for call in &plan.magma {
            for &at in &call.writes {
                set(&mut control, center, at, magma);
            }
        }
        assert_eq!(sources, 7);
        let control = light(control);
        assert_eq!(
            seeded.block(13, 52, -244),
            BlockState::parse("lava[level=0]").unwrap()
        );
        assert_eq!(
            rle(&control),
            include_str!("../../../tools/datagen/worldgen-nether-without-spring-source-light-1.21.11.txt")
        );
        assert_eq!(
            rle(&seeded),
            include_str!("../../../tools/datagen/worldgen-nether-fluid-source-light-1.21.11.txt")
        );
        let (mut changed, mut edge_cells, mut lower) = (0, 0, 0);
        for (a, b) in control.block_light().iter().zip(seeded.block_light()) {
            for i in 0..4096 {
                if a.get(i) != b.get(i) {
                    changed += 1;
                    edge_cells += usize::from(matches!(i % 16, 0 | 15) || matches!(i / 16 % 16, 0 | 15));
                    lower += usize::from(b.get(i) < a.get(i));
                }
            }
        }
        assert_eq!((changed, edge_cells, lower), (1405, 190, 0));
        assert_eq!(
            (
                control.block_light_at(13, 52, -244),
                seeded.block_light_at(13, 52, -244)
            ),
            (0, 15)
        );
        assert_eq!(
            (
                control.block_light_at(15, 44, -246),
                seeded.block_light_at(15, 44, -246)
            ),
            (2, 3)
        );
    }
}
