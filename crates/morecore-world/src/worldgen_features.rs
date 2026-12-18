//! Bounded, offline primitives for Java 1.21.11 Nether configured features.
//! The biome decoration scheduler and live terrain integration are separate.

use std::collections::HashSet;

use morecore_data::BlockState;

use crate::worldgen_random::{DecorationRandom, LegacyRandom};

/// Plan ordered glowstone placements for one supplied origin and Legacy RNG.
/// The reader sees only the original snapshot; the planner overlays earlier placements.
/// An empty result is a native unsupported/occupied origin. Missing data or an origin
/// outside the safe extent returns None without changing the caller's RNG or snapshot.
pub fn plan_nether_glowstone(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    plan_glowstone(origin, random, &mut read, LegacyRandom::next_bounded)
}

fn plan_glowstone<R: Clone>(
    origin: [i32; 3],
    random: &mut R,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
    draw: impl Fn(&mut R, i32) -> Option<i32>,
) -> Option<Vec<[i32; 3]>> {
    let [x, y, z] = origin;
    for coordinate in [x, z] {
        coordinate.checked_sub(8)?;
        coordinate.checked_add(8)?;
    }
    if !(0..=127).contains(&y) {
        return None;
    }
    if !read(origin)?.is_air() {
        return Some(Vec::new());
    }
    // A Nether snapshot ends at Y=127. An occupied cell is a known
    // refusal, but an air cell here has no in-bounds ceiling to sample.
    if y == 127 {
        return None;
    }
    if !matches!(
        read([x, y + 1, z])?.block().name,
        "netherrack" | "basalt" | "blackstone"
    ) {
        return Some(Vec::new());
    }
    if !(12..=126).contains(&y) {
        return None;
    }
    let mut rng = random.clone();
    let mut ordered = vec![origin];
    let mut overlay = HashSet::from([origin]);
    for _ in 0..1500 {
        let dx = draw(&mut rng, 8)? - draw(&mut rng, 8)?;
        let dy = -draw(&mut rng, 12)?;
        let dz = draw(&mut rng, 8)? - draw(&mut rng, 8)?;
        let p = [x + dx, y + dy, z + dz];
        if overlay.contains(&p) || !read(p)?.is_air() {
            continue;
        }
        let [px, py, pz] = p;
        let neighbors = [
            [px, py - 1, pz],
            [px, py + 1, pz],
            [px, py, pz - 1],
            [px, py, pz + 1],
            [px - 1, py, pz],
            [px + 1, py, pz],
        ];
        let mut glowing = 0;
        let mut unknown = false;
        for neighbor in neighbors {
            if overlay.contains(&neighbor) {
                glowing += 1;
            } else {
                match read(neighbor) {
                    Some(state) if state.block().name == "glowstone" => glowing += 1,
                    Some(_) => {}
                    None => unknown = true,
                }
            }
            if glowing == 2 {
                break;
            }
        }
        // Two known neighbors already rule out placement regardless of missing data.
        if glowing < 2 && unknown {
            return None;
        }
        if glowing == 1 {
            overlay.insert(p);
            ordered.push(p);
        }
    }
    *random = rng;
    Some(ordered)
}

/// Apply one bounded glowstone feature to nine owned unlit Nether snapshots in row-major
/// order. Unknown/mismatched neighbors fail before any terrain mutation.
pub fn place_offline_nether_glowstone(
    chunks: &mut [crate::Chunk; 9],
    origin: [i32; 3],
    random: &mut LegacyRandom,
) -> Option<usize> {
    Some(place_glowstone(chunks, origin, random, LegacyRandom::next_bounded)?.len())
}

fn place_glowstone<R: Clone>(
    chunks: &mut [crate::Chunk; 9],
    origin: [i32; 3],
    random: &mut R,
    draw: impl Fn(&mut R, i32) -> Option<i32>,
) -> Option<Vec<[i32; 3]>> {
    let center = chunks[4].pos();
    if origin[0].div_euclid(16) != center.x || origin[2].div_euclid(16) != center.z {
        return None;
    }
    validate_unlit_nether_neighborhood(chunks)?;
    let slot = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then_some((dz * 3 + dx) as usize)
    };
    let glowstone = BlockState::default_of("glowstone")?;
    let changes = plan_glowstone(
        origin,
        random,
        |[x, y, z]| Some(chunks[slot(x, z)?].block(x, y, z)),
        draw,
    )?;
    for &[x, y, z] in &changes {
        chunks[slot(x, z).expect("validated glowstone extent")]
            .set_block_deferred_light(x, y, z, glowstone)
            .expect("validated glowstone height");
    }
    Some(changes)
}

pub(crate) fn validate_unlit_nether_neighborhood(chunks: &[crate::Chunk; 9]) -> Option<()> {
    let center = chunks[4].pos();
    for (i, chunk) in chunks.iter().enumerate() {
        if chunk.pos().x != center.x.checked_add((i % 3) as i32 - 1)?
            || chunk.pos().z != center.z.checked_add((i / 3) as i32 - 1)?
            || chunk.dimension() != morecore_types::Dimension::Nether
            || chunk.min_y() != 0
            || chunk.height() != 128
            || chunk.block_light().iter().any(|layer| !layer.is_dark())
        {
            return None;
        }
    }
    Some(())
}

/// Preview only the closed lava spring on a carved 3×3 Nether snapshot, with
/// native seeded biome lookup. The snapshot is borrowed and never mutated.
pub fn preview_carved_nether_closed_spring(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<(Vec<NetherLavaSpringInvocation>, DecorationRandom)> {
    preview_carved_nether_lava_spring_variant(chunks, seed, NetherLavaSpringPlacement::Closed)
}

/// Preview one of the four default placed lava spring variants independently
/// on a borrowed, carved 3×3 Nether snapshot. Unlike the selected stage
/// pipeline, this does not replay earlier features or apply even scratch
/// writes. Source placement and tick delay are proposals only.
pub fn preview_carved_nether_lava_spring(
    chunks: &[crate::Chunk; 9],
    seed: i64,
    variant: NetherLavaSpringPlacement,
) -> Option<NetherSpringRun> {
    let (attempts, random) = preview_carved_nether_lava_spring_variant(chunks, seed, variant)?;
    Some(NetherSpringRun {
        variant,
        attempts,
        random,
    })
}

fn preview_carved_nether_lava_spring_variant(
    chunks: &[crate::Chunk; 9],
    seed: i64,
    variant: NetherLavaSpringPlacement,
) -> Option<(Vec<NetherLavaSpringInvocation>, DecorationRandom)> {
    use crate::{
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    plan_seeded_offline_nether_lava_spring(
        seed,
        center,
        variant,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |[x, y, z]| {
            let dx = x.div_euclid(16) - center.x + 1;
            let dz = z.div_euclid(16) - center.z + 1;
            if !(0..3).contains(&dx) || !(0..3).contains(&dz) || !(0..128).contains(&y) {
                return None;
            }
            Some(chunks[(dz * 3 + dx) as usize].block(x, y, z))
        },
    )
}

/// One default placed lava spring's intents (the native tick remains metadata).
#[derive(Clone, Debug)]
pub struct NetherSpringRun {
    pub variant: NetherLavaSpringPlacement,
    pub attempts: Vec<NetherLavaSpringInvocation>,
    pub random: DecorationRandom,
}

/// Selected scratch-only Nether fluid-source pipeline. Other stage-4 and
/// stage-7 features, fluid propagation, and saved worlds are out of scope.
#[derive(Clone, Debug)]
pub struct NetherFluidSourcePreview {
    pub early: crate::worldgen_nether_delta::NetherDeltaThenBlobsPreview,
    pub open: [NetherSpringRun; 2],
    pub magma: Vec<crate::worldgen_magma::NetherMagmaOreInvocation>,
    pub magma_random: DecorationRandom,
    pub closed: [NetherSpringRun; 2],
}

/// Run the stage-4 delta, then selected stage-7 indices 0/1/2/3/11/12/15.
/// The input is borrowed; source-lava proposals are visible in private scratch
/// to later features. Nothing schedules a tick or changes caller-owned chunks.
pub fn preview_carved_nether_fluid_sources(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<NetherFluidSourcePreview> {
    let (_, report) = stage_carved_nether_fluid_sources(chunks, seed)?;
    Some(report)
}

/// Apply the selected delta, blob, spring and magma sequence to caller-owned
/// Nether scratch terrain. All stages must succeed before publishing the
/// snapshot. Lava sources stay static: no fluid ticks, lighting, or I/O run.
pub fn place_seeded_offline_nether_fluid_sources(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<NetherFluidSourcePreview> {
    let (staged, report) = stage_carved_nether_fluid_sources(chunks, seed)?;
    *chunks = staged;
    Some(report)
}

fn stage_carved_nether_fluid_sources(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<([crate::Chunk; 9], NetherFluidSourcePreview)> {
    use crate::worldgen_nether_delta::stage_seeded_offline_nether_delta_then_blobs;
    let (mut scratch, early) = stage_seeded_offline_nether_delta_then_blobs(chunks, seed)?;
    let center = chunks[4].pos();
    let apply = |scratch: &mut [crate::Chunk; 9], [x, y, z]: [i32; 3], state| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
            return None;
        }
        scratch[(dz * 3 + dx) as usize].set_block_deferred_light(x, y, z, state)
    };
    let spring = |scratch: &mut [crate::Chunk; 9], variant| {
        let run = preview_carved_nether_lava_spring(scratch, seed, variant)?;
        for call in &run.attempts {
            if let Some(intent) = call.intent {
                apply(scratch, intent.origin, intent.lava)?;
            }
        }
        Some(run)
    };
    let open = [
        spring(&mut scratch, NetherLavaSpringPlacement::Delta)?,
        spring(&mut scratch, NetherLavaSpringPlacement::Open)?,
    ];
    let (magma, magma_random) = preview_carved_nether_magma_ore(&scratch, seed)?;
    let state = BlockState::default_of("magma_block")?;
    for call in &magma {
        for &pos in &call.writes {
            apply(&mut scratch, pos, state)?;
        }
    }
    let closed = [
        spring(&mut scratch, NetherLavaSpringPlacement::ClosedDouble)?,
        spring(&mut scratch, NetherLavaSpringPlacement::Closed)?,
    ];
    Some((
        scratch,
        NetherFluidSourcePreview {
            early,
            open,
            magma,
            magma_random,
            closed,
        },
    ))
}

#[cfg(test)]
mod natural_fluid_source_stage_tests {
    use super::*;
    use crate::{worldgen_carver::stage_carved_nether_chunk, worldgen_nether_blobs::NetherReplacementBlob};
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    struct Recorder {
        out: String,
        scans: usize,
        attempts: usize,
        accepted: usize,
        writes: usize,
        seams: usize,
        hash: u64,
        final_kinds: std::collections::HashMap<[i32; 3], i32>,
    }
    impl Recorder {
        fn feature(&mut self, name: &str) {
            writeln!(self.out, "variant {name}").unwrap();
            (self.scans, self.attempts, self.accepted, self.writes, self.seams) = (0, 0, 0, 0, 0);
            self.hash = 0xcbf2_9ce4_8422_2325;
        }
        fn origin(&mut self, [x, y, z]: [i32; 3], accept: bool) {
            self.attempts += 1;
            writeln!(self.out, "candidate {x} {y} {z}").unwrap();
            if accept {
                self.accepted += 1;
                writeln!(self.out, "accepted {x} {y} {z}").unwrap();
            }
        }
        fn write(&mut self, [x, y, z]: [i32; 3], kind: i32) {
            self.writes += 1;
            self.final_kinds.insert([x, y, z], kind);
            self.seams += usize::from(x.div_euclid(16) != 0 || z.div_euclid(16) != -16);
            for word in [x, y, z, kind] {
                self.hash = (self.hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            }
        }
        fn end(&mut self, mut rng: DecorationRandom) {
            writeln!(
                self.out,
                "end {} {} {} {} {} {} {:016x} {:016x}",
                self.writes > 0,
                self.scans,
                self.attempts,
                self.accepted,
                self.writes,
                self.seams,
                self.hash,
                rng.next_u64()
            )
            .unwrap();
        }
        fn spring(&mut self, run: NetherSpringRun) -> usize {
            let name = match run.variant {
                NetherLavaSpringPlacement::Delta => "spring_delta",
                NetherLavaSpringPlacement::Open => "spring_open",
                NetherLavaSpringPlacement::ClosedDouble => "spring_closed_double",
                NetherLavaSpringPlacement::Closed => "spring_closed",
            };
            self.feature(name);
            for call in run.attempts {
                self.origin(call.origin, call.biome_accepted);
                if let Some(intent) = call.intent {
                    assert_eq!(intent.lava_tick_delay, 0);
                    assert_eq!(intent.lava, BlockState::parse("lava[level=0]").unwrap());
                    let [x, y, z] = intent.origin;
                    self.write(intent.origin, 1);
                    writeln!(self.out, "tick {x} {y} {z}").unwrap();
                }
            }
            self.end(run.random);
            self.writes
        }
    }

    #[test]
    fn offline_fluid_source_application_preserves_native_stage_order() {
        let mut chunks = std::array::from_fn(|i| {
            stage_carved_nether_chunk(0, ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17))
                .unwrap()
                .chunk
        });
        let variants = [
            NetherLavaSpringPlacement::Delta,
            NetherLavaSpringPlacement::Open,
            NetherLavaSpringPlacement::ClosedDouble,
            NetherLavaSpringPlacement::Closed,
        ];
        let independent = variants.map(|variant| {
            let run = preview_carved_nether_lava_spring(&chunks, 0, variant).unwrap();
            assert_eq!(run.variant, variant);
            run.attempts.iter().filter(|call| call.intent.is_some()).count()
        });
        assert_eq!(independent, [0, 1, 4, 6]);
        let source = chunks.clone();
        let NetherFluidSourcePreview {
            early,
            open,
            magma,
            magma_random,
            closed,
        } = place_seeded_offline_nether_fluid_sources(&mut chunks, 0).unwrap();
        let mut r = Recorder {
            out: String::from("seed 0 0 -16\n"),
            scans: 0,
            attempts: 0,
            accepted: 0,
            writes: 0,
            seams: 0,
            hash: 0,
            final_kinds: std::collections::HashMap::new(),
        };
        r.feature("delta");
        for s in early.delta.searches {
            r.scans += 1;
            writeln!(r.out, "scan {} {} {}", s.x, s.z, s.height).unwrap();
        }
        for call in early.delta.attempts {
            r.origin(call.origin, call.biome_accepted);
            for w in call.writes {
                r.write(w.at, i32::from(w.state.block().name == "lava"));
            }
        }
        r.end(early.delta.random);
        for run in early.blobs {
            let (name, state) = match run.kind {
                NetherReplacementBlob::Basalt => ("basalt_blobs", 2),
                NetherReplacementBlob::Blackstone => ("blackstone_blobs", 3),
            };
            r.feature(name);
            for call in run.attempts {
                r.origin(call.origin, call.biome_accepted);
                for at in call.writes {
                    r.write(at, state);
                }
            }
            r.end(run.random);
        }
        let open_counts = open.map(|run| r.spring(run));
        r.feature("ore_magma");
        for call in magma {
            r.origin(call.origin, true);
            for at in call.writes {
                r.write(at, 0);
            }
        }
        r.end(magma_random);
        let closed_counts = closed.map(|run| r.spring(run));
        assert_eq!(open_counts, [0, 1]);
        assert_eq!(closed_counts, [1, 5]);
        assert_eq!(
            r.out,
            include_str!("../../../tools/datagen/worldgen-nether-fluid-source-stages-1.21.11.txt")
        );
        let states = [
            BlockState::default_of("magma_block").unwrap(),
            BlockState::parse("lava[level=0]").unwrap(),
            BlockState::parse("basalt[axis=y]").unwrap(),
            BlockState::default_of("blackstone").unwrap(),
        ];
        for (after, before) in chunks.iter().zip(&source) {
            let pos = after.pos();
            for y in 0..128 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for x in pos.x * 16..pos.x * 16 + 16 {
                        let expected = r
                            .final_kinds
                            .get(&[x, y, z])
                            .map_or_else(|| before.block(x, y, z), |kind| states[*kind as usize]);
                        assert_eq!(after.block(x, y, z), expected);
                    }
                }
            }
        }
        let mut malformed = chunks;
        malformed.swap(0, 1);
        let held = malformed.clone();
        assert!(place_seeded_offline_nether_fluid_sources(&mut malformed, 0).is_none());
        for (after, before) in malformed.iter().zip(&held) {
            let pos = before.pos();
            assert_eq!(after.pos(), pos);
            for y in 0..128 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for x in pos.x * 16..pos.x * 16 + 16 {
                        assert_eq!(after.block(x, y, z), before.block(x, y, z));
                    }
                }
            }
        }
        for variant in variants {
            assert!(preview_carved_nether_lava_spring(&malformed, 0, variant).is_none());
        }
    }
}

#[cfg(test)]
mod natural_closed_spring_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn natural_carved_closed_spring_preview_matches_native_java() {
        let chunks = std::array::from_fn(|i| {
            let pos = ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let (trace, mut random) = preview_carved_nether_closed_spring(&chunks, 0).unwrap();
        let mut actual = String::from("seed 0 0 -16\n");
        let (mut accepted, mut writes) = (0, 0);
        for call in &trace {
            let [x, y, z] = call.origin;
            writeln!(actual, "candidate {x} {y} {z}").unwrap();
            if call.biome_accepted {
                writeln!(actual, "accepted {x} {y} {z}").unwrap();
                accepted += 1;
            }
            if let Some(intent) = call.intent {
                assert_eq!(intent.origin, call.origin);
                assert_eq!(intent.lava, BlockState::parse("lava[level=0]").unwrap());
                assert_eq!(intent.lava_tick_delay, 0);
                assert_ne!(chunks[4].block(x, y, z), intent.lava);
                writeln!(actual, "lava {x} {y} {z}\ntick {x} {y} {z}").unwrap();
                writes += 1;
            }
        }
        assert_eq!((trace.len(), accepted, writes), (16, 8, 6));
        writeln!(
            actual,
            "end {} {accepted} {writes} {:016x}",
            trace.len(),
            random.next_u64()
        )
        .unwrap();
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-natural-closed-spring-1.21.11.txt")
        );
        let mut invalid = chunks;
        invalid.swap(0, 1);
        assert!(preview_carved_nether_closed_spring(&invalid, 0).is_none());
    }
}

/// Preview the default magma ore feature over a borrowed carved Nether 3×3.
/// Uses the snapshot's ocean-floor heightmap and native seeded biome lookup.
/// Returns intentions only; no light, terrain, or data files are changed.
pub fn preview_carved_nether_magma_ore(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<(
    Vec<crate::worldgen_magma::NetherMagmaOreInvocation>,
    DecorationRandom,
)> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_magma_ore,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_magma_ore(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Apply the vanilla magma ore feature to owned carved Nether scratch only.
pub fn place_seeded_offline_nether_magma_ore(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<(
    Vec<crate::worldgen_magma::NetherMagmaOreInvocation>,
    DecorationRandom,
)> {
    let (trace, random) = preview_carved_nether_magma_ore(chunks, seed)?;
    let magma = BlockState::default_of("magma_block")?;
    let writes = trace
        .iter()
        .flat_map(|call| call.writes.iter().copied())
        .map(|at| (at, magma));
    apply_selected_nether_ore_writes(chunks, writes)?;
    Some((trace, random))
}

/// The selected blob-to-ore pipeline's intended writes. This subsequence
/// omits all other decoration steps and stage-7 features.
#[derive(Clone, Debug)]
pub struct NetherBlobsThenOresPreview {
    pub blobs: [crate::worldgen_nether_blobs::NetherPlacedBlobRun; 2],
    pub ores: NetherSelectedOrePreview,
}

/// Preview the Java 1.21.11 relative order 0 basalt, 1 blackstone, 11 magma,
/// 14 delta quartz, 20 regular quartz. Earlier blob replacements are staged in
/// private scratch chunks before subsequent features inspect the snapshot.
pub fn preview_carved_nether_blobs_then_ores(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<NetherBlobsThenOresPreview> {
    use crate::worldgen_nether_blobs::{NetherReplacementBlob, preview_carved_nether_replacement_blobs};
    let blobs = preview_carved_nether_replacement_blobs(chunks, seed)?;
    let center = chunks[4].pos();
    let mut scratch = chunks.clone();
    for run in &blobs {
        let state = match run.kind {
            NetherReplacementBlob::Basalt => BlockState::parse("basalt[axis=y]")?,
            NetherReplacementBlob::Blackstone => BlockState::default_of("blackstone")?,
        };
        for call in &run.attempts {
            for &[x, y, z] in &call.writes {
                let dx = x.div_euclid(16) - center.x + 1;
                let dz = z.div_euclid(16) - center.z + 1;
                if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
                    return None;
                }
                scratch[(dz * 3 + dx) as usize].set_block_deferred_light(x, y, z, state)?;
            }
        }
    }
    let ores = preview_carved_nether_selected_ores(&scratch, seed)?;
    Some(NetherBlobsThenOresPreview { blobs, ores })
}

#[cfg(test)]
mod blobs_then_ores_tests {
    use super::*;
    use crate::{worldgen_carver::stage_carved_nether_chunk, worldgen_nether_blobs::NetherReplacementBlob};
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    fn end(
        out: &mut String,
        count: usize,
        accepted: usize,
        writes: &[[i32; 3]],
        mut random: DecorationRandom,
        list: bool,
    ) {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for &[x, y, z] in writes {
            if list {
                writeln!(out, "write {x} {y} {z}").unwrap();
            }
            for word in [x, y, z] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            }
        }
        writeln!(
            out,
            "end {} {count} {accepted} {} {hash:016x} {:016x}",
            !writes.is_empty(),
            writes.len(),
            random.next_u64()
        )
        .unwrap();
    }

    #[test]
    fn natural_blobs_then_ores_match_native_read_after_write() {
        let chunks = std::array::from_fn(|i| {
            stage_carved_nether_chunk(0, ChunkPos::new((i % 3) as i32 - 2, (i / 3) as i32 - 17))
                .unwrap()
                .chunk
        });
        let independent = preview_carved_nether_selected_ores(&chunks, 0).unwrap();
        assert_eq!(
            independent
                .magma
                .iter()
                .map(|call| call.writes.len())
                .sum::<usize>(),
            249
        );
        assert_eq!(
            independent.quartz[0]
                .attempts
                .iter()
                .map(|call| call.writes.len())
                .sum::<usize>(),
            176
        );
        let NetherBlobsThenOresPreview { blobs, ores } =
            preview_carved_nether_blobs_then_ores(&chunks, 0).unwrap();
        let mut actual = String::from("seed 0 -1 -16\n");
        let mut count_by_variant = Vec::new();
        for run in blobs {
            let name = match run.kind {
                NetherReplacementBlob::Basalt => "basalt_blobs",
                NetherReplacementBlob::Blackstone => "blackstone_blobs",
            };
            writeln!(actual, "variant {name}").unwrap();
            let count = run.attempts.len();
            let mut accepted = 0;
            let mut writes = Vec::new();
            for attempt in run.attempts {
                let [x, y, z] = attempt.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if attempt.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                writes.extend(attempt.writes);
            }
            count_by_variant.push(writes.len());
            end(&mut actual, count, accepted, &writes, run.random, false);
        }
        writeln!(actual, "variant ore_magma").unwrap();
        let magma_count = ores.magma.len();
        let mut writes = Vec::new();
        for call in ores.magma {
            let [x, y, z] = call.origin;
            writeln!(actual, "candidate {x} {y} {z}\naccepted {x} {y} {z}").unwrap();
            writes.extend(call.writes);
        }
        count_by_variant.push(writes.len());
        end(
            &mut actual,
            magma_count,
            magma_count,
            &writes,
            ores.magma_random,
            true,
        );
        for run in ores.quartz {
            let name = match run.variant {
                NetherQuartzOrePlacement::Deltas => "ore_quartz_deltas",
                NetherQuartzOrePlacement::Nether => "ore_quartz_nether",
            };
            writeln!(actual, "variant {name}").unwrap();
            let count = run.attempts.len();
            let mut accepted = 0;
            let mut writes = Vec::new();
            for attempt in run.attempts {
                let [x, y, z] = attempt.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if attempt.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                writes.extend(attempt.writes);
            }
            count_by_variant.push(writes.len());
            end(&mut actual, count, accepted, &writes, run.random, true);
        }
        assert_eq!(count_by_variant, [11424, 1703, 13, 37, 0]);
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-blobs-then-ores-1.21.11.txt")
        );
    }
}

/// The selected ore features' intended changes and independent feature streams.
#[derive(Clone, Debug)]
pub struct NetherSelectedOrePreview {
    pub magma: Vec<crate::worldgen_magma::NetherMagmaOreInvocation>,
    pub magma_random: DecorationRandom,
    pub quartz: [crate::worldgen_magma::NetherQuartzOreRun; 2],
}

/// Preview a selected subsequence of Java 1.21.11 step 7: magma (11), deltas
/// quartz (14), then regular Nether quartz (20). The quartz planner reads the
/// earlier magma edits through a private overlay. This omits other features
/// between the three indices; it does not mutate the source or stage live data.
pub fn preview_carved_nether_selected_ores(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<NetherSelectedOrePreview> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_quartz_pair,
    };
    let (magma, magma_random) = preview_carved_nether_magma_ore(chunks, seed)?;
    let center = chunks[4].pos();
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    let magma_block = BlockState::default_of("magma_block")?;
    let placed: HashSet<_> = magma
        .iter()
        .flat_map(|call| call.writes.iter().copied())
        .collect();
    let quartz = plan_seeded_offline_nether_quartz_pair(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        // Replacing motion-blocking netherrack with magma does not change ocean-floor height.
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |pos @ [x, y, z]| {
            if placed.contains(&pos) {
                Some(magma_block)
            } else {
                Some(at(x, z)?.block(x, y, z))
            }
        },
    )?;
    Some(NetherSelectedOrePreview {
        magma,
        magma_random,
        quartz,
    })
}

/// The selected ore features' intended changes and independent feature streams.
#[derive(Clone, Debug)]
pub struct NetherGoldQuartzOrePreview {
    pub magma: Vec<crate::worldgen_magma::NetherMagmaOreInvocation>,
    pub magma_random: DecorationRandom,
    pub banded:
        [crate::worldgen_magma::NetherPairedOreRun<crate::worldgen_magma::NetherSelectedBandedOre>; 4],
}

/// Preview selected Java 1.21.11 step 7 ores: magma (11), deltas gold (13),
/// deltas quartz (14), regular gold (19), regular quartz (20). Later runs see
/// earlier ore edits through a private overlay. This omits other features
/// between the five indices; it does not mutate the source or stage live data.
pub fn preview_carved_nether_selected_ores_with_gold(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<NetherGoldQuartzOrePreview> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_selected_banded_ores,
    };
    let (magma, magma_random) = preview_carved_nether_magma_ore(chunks, seed)?;
    let center = chunks[4].pos();
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    let magma_block = BlockState::default_of("magma_block")?;
    let placed: HashSet<_> = magma
        .iter()
        .flat_map(|call| call.writes.iter().copied())
        .collect();
    let banded = plan_seeded_offline_nether_selected_banded_ores(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        // Replacing motion-blocking netherrack with magma does not change ocean-floor height.
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |pos @ [x, y, z]| {
            if placed.contains(&pos) {
                Some(magma_block)
            } else {
                Some(at(x, z)?.block(x, y, z))
            }
        },
    )?;
    Some(NetherGoldQuartzOrePreview {
        magma,
        magma_random,
        banded,
    })
}

/// Execute the selected magma, gold, and quartz subsequence on owned carved
/// Nether scratch. Both ore bands preserve native relative order. Only chunks
/// with writes are staged, and all writes commit together without lighting or I/O.
pub fn place_seeded_offline_nether_selected_ores_with_gold(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<NetherGoldQuartzOrePreview> {
    use crate::worldgen_magma::NetherSelectedBandedOre;
    let report = preview_carved_nether_selected_ores_with_gold(chunks, seed)?;
    let magma = BlockState::default_of("magma_block")?;
    let gold = BlockState::default_of("nether_gold_ore")?;
    let quartz = BlockState::default_of("nether_quartz_ore")?;
    let magma_writes = report
        .magma
        .iter()
        .flat_map(|call| call.writes.iter().copied())
        .map(|at| (at, magma));
    let banded_writes = report.banded.iter().flat_map(|run| {
        let state = match run.variant {
            NetherSelectedBandedOre::Gold(_) => gold,
            NetherSelectedBandedOre::Quartz(_) => quartz,
        };
        run.attempts
            .iter()
            .flat_map(|call| call.writes.iter().copied())
            .map(move |at| (at, state))
    });
    apply_selected_nether_ore_writes(chunks, magma_writes.chain(banded_writes))?;
    Some(report)
}

// Callers have validated their snapshot. Stage each touched chunk once and
// publish only if every ordered write is within the owned build volume.
fn apply_selected_nether_ore_writes(
    chunks: &mut [crate::Chunk; 9],
    writes: impl IntoIterator<Item = ([i32; 3], BlockState)>,
) -> Option<()> {
    let center = chunks[4].pos();
    let mut staged: [Option<crate::Chunk>; 9] = std::array::from_fn(|_| None);
    for ([x, y, z], state) in writes {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        if !(0..3).contains(&dx) || !(0..3).contains(&dz) || !(0..128).contains(&y) {
            return None;
        }
        let slot = (dz * 3 + dx) as usize;
        staged[slot]
            .get_or_insert_with(|| chunks[slot].clone())
            .set_block_deferred_light(x, y, z, state)?;
    }
    for (chunk, proposed) in chunks.iter_mut().zip(staged) {
        if let Some(proposed) = proposed {
            *chunk = proposed;
        }
    }
    Some(())
}

#[cfg(test)]
mod gold_ore_pipeline_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn offline_gold_ore_application_matches_native_shared_scratch() {
        for (center_x, expected_counts, native) in [
            (
                0,
                [38, 27, 139, 19, 44],
                include_str!("../../../tools/datagen/worldgen-nether-gold-pipeline-mixed-1.21.11.txt"),
            ),
            (
                4,
                [208, 0, 0, 64, 170],
                include_str!("../../../tools/datagen/worldgen-nether-gold-pipeline-overlap-1.21.11.txt"),
            ),
        ] {
            let mut chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(center_x + (i % 3) as i32 - 1, (i / 3) as i32 - 17);
                stage_carved_nether_chunk(0, pos).unwrap().chunk
            });
            let source = chunks.clone();
            let NetherGoldQuartzOrePreview {
                magma,
                mut magma_random,
                banded,
            } = place_seeded_offline_nether_selected_ores_with_gold(&mut chunks, 0).unwrap();
            let mut actual = format!("seed 0 {center_x} -16\nvariant ore_magma\n");
            let mut all_writes = HashSet::new();
            let mut record_writes = |actual: &mut String, writes: Vec<[i32; 3]>, expected, block| {
                let state = BlockState::default_of(block).unwrap();
                assert_eq!(writes.len(), expected);
                for at @ [x, y, z] in writes {
                    let dx = x.div_euclid(16) - center_x + 1;
                    let dz = z.div_euclid(16) + 17;
                    assert_eq!(
                        source[(dz * 3 + dx) as usize].block(x, y, z).block().name,
                        "netherrack"
                    );
                    assert_eq!(chunks[(dz * 3 + dx) as usize].block(x, y, z), state);
                    assert!(all_writes.insert(at));
                    writeln!(actual, "write {x} {y} {z}").unwrap();
                }
            };
            let mut writes = Vec::new();
            for run in magma {
                let [x, y, z] = run.origin;
                writeln!(actual, "candidate {x} {y} {z}\naccepted {x} {y} {z}").unwrap();
                writes.extend(run.writes);
            }
            if center_x == 4 {
                // Both of these cells become quartz when placed ahead of gold.
                // With native relative order, gold reserves them before quartz.
                let independent = preview_carved_nether_selected_ores(&source, 0).unwrap();
                for overlap in [[65, 48, -257], [66, 48, -257]] {
                    assert!(
                        independent.quartz[1]
                            .attempts
                            .iter()
                            .any(|call| call.writes.contains(&overlap))
                    );
                    assert!(
                        banded[2]
                            .attempts
                            .iter()
                            .any(|call| call.writes.contains(&overlap))
                    );
                    assert!(
                        !banded[3]
                            .attempts
                            .iter()
                            .any(|call| call.writes.contains(&overlap))
                    );
                }
            }
            record_writes(&mut actual, writes, expected_counts[0], "magma_block");
            writeln!(
                actual,
                "end {} {:016x}",
                expected_counts[0],
                magma_random.next_u64()
            )
            .unwrap();
            for (mut run, expected) in banded.into_iter().zip(expected_counts.into_iter().skip(1)) {
                use crate::worldgen_magma::{NetherGoldOrePlacement, NetherSelectedBandedOre};
                let name = match run.variant {
                    NetherSelectedBandedOre::Gold(NetherGoldOrePlacement::Deltas) => "ore_gold_deltas",
                    NetherSelectedBandedOre::Gold(NetherGoldOrePlacement::Nether) => "ore_gold_nether",
                    NetherSelectedBandedOre::Quartz(NetherQuartzOrePlacement::Deltas) => "ore_quartz_deltas",
                    NetherSelectedBandedOre::Quartz(NetherQuartzOrePlacement::Nether) => "ore_quartz_nether",
                };
                writeln!(actual, "variant {name}").unwrap();
                let mut writes = Vec::new();
                for call in run.attempts {
                    let [x, y, z] = call.origin;
                    writeln!(actual, "candidate {x} {y} {z}").unwrap();
                    if call.biome_accepted {
                        writeln!(actual, "accepted {x} {y} {z}").unwrap();
                    }
                    writes.extend(call.writes);
                }
                let block = match run.variant {
                    NetherSelectedBandedOre::Gold(_) => "nether_gold_ore",
                    NetherSelectedBandedOre::Quartz(_) => "nether_quartz_ore",
                };
                record_writes(&mut actual, writes, expected, block);
                writeln!(actual, "end {expected} {:016x}", run.random.next_u64()).unwrap();
            }
            assert_eq!(actual, native);
            for (after, before) in chunks.iter().zip(&source) {
                let pos = after.pos();
                for y in 0..128 {
                    for z in pos.z * 16..pos.z * 16 + 16 {
                        for x in pos.x * 16..pos.x * 16 + 16 {
                            if !all_writes.contains(&[x, y, z]) {
                                assert_eq!(after.block(x, y, z), before.block(x, y, z));
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod selected_ore_pipeline_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn natural_selected_ore_pipeline_matches_native_shared_scratch() {
        for (center_x, expected_counts, native) in [
            (
                0,
                [38, 139, 44],
                include_str!(
                    "../../../tools/datagen/worldgen-nether-selected-ore-pipeline-mixed-1.21.11.txt"
                ),
            ),
            (
                4,
                [208, 0, 172],
                include_str!(
                    "../../../tools/datagen/worldgen-nether-selected-ore-pipeline-overlap-1.21.11.txt"
                ),
            ),
        ] {
            let chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(center_x + (i % 3) as i32 - 1, (i / 3) as i32 - 17);
                stage_carved_nether_chunk(0, pos).unwrap().chunk
            });
            let NetherSelectedOrePreview {
                magma,
                mut magma_random,
                quartz,
            } = preview_carved_nether_selected_ores(&chunks, 0).unwrap();
            let mut actual = format!("seed 0 {center_x} -16\nvariant ore_magma\n");
            let mut all_writes = HashSet::new();
            let mut record_writes = |actual: &mut String, writes: Vec<[i32; 3]>, expected| {
                assert_eq!(writes.len(), expected);
                for at @ [x, y, z] in writes {
                    let dx = x.div_euclid(16) - center_x + 1;
                    let dz = z.div_euclid(16) + 17;
                    assert_eq!(
                        chunks[(dz * 3 + dx) as usize].block(x, y, z).block().name,
                        "netherrack"
                    );
                    assert!(all_writes.insert(at));
                    writeln!(actual, "write {x} {y} {z}").unwrap();
                }
            };
            let mut writes = Vec::new();
            for run in magma {
                let [x, y, z] = run.origin;
                writeln!(actual, "candidate {x} {y} {z}\naccepted {x} {y} {z}").unwrap();
                writes.extend(run.writes);
            }
            if center_x == 4 {
                // In the independent quartz-only run this cell is quartz; native Java
                // also makes it quartz when the pair precedes magma. Native order
                // gives it to magma, and the borrowed original remains netherrack.
                let overlap = [72, 26, -252];
                assert!(writes.contains(&overlap));
                let independent = preview_carved_nether_quartz_pair(&chunks, 0).unwrap();
                assert!(
                    independent[1]
                        .attempts
                        .iter()
                        .any(|call| call.writes.contains(&overlap))
                );
                assert!(
                    !quartz[1]
                        .attempts
                        .iter()
                        .any(|call| call.writes.contains(&overlap))
                );
            }
            record_writes(&mut actual, writes, expected_counts[0]);
            writeln!(
                actual,
                "end {} {:016x}",
                expected_counts[0],
                magma_random.next_u64()
            )
            .unwrap();
            for (mut run, expected) in quartz.into_iter().zip(expected_counts.into_iter().skip(1)) {
                let name = match run.variant {
                    NetherQuartzOrePlacement::Deltas => "ore_quartz_deltas",
                    NetherQuartzOrePlacement::Nether => "ore_quartz_nether",
                };
                writeln!(actual, "variant {name}").unwrap();
                let mut writes = Vec::new();
                for call in run.attempts {
                    let [x, y, z] = call.origin;
                    writeln!(actual, "candidate {x} {y} {z}").unwrap();
                    if call.biome_accepted {
                        writeln!(actual, "accepted {x} {y} {z}").unwrap();
                    }
                    writes.extend(call.writes);
                }
                record_writes(&mut actual, writes, expected);
                writeln!(actual, "end {expected} {:016x}", run.random.next_u64()).unwrap();
            }
            assert_eq!(actual, native);
        }
    }
}

#[cfg(test)]
mod natural_magma_ore_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::{collections::BTreeSet, fmt::Write};

    #[test]
    fn natural_carved_magma_ore_application_matches_native_java() {
        let chunks = std::array::from_fn(|i| {
            let pos = ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let mut applied = chunks.clone();
        let (trace, mut random) = place_seeded_offline_nether_magma_ore(&mut applied, 0).unwrap();
        let mut positions = HashSet::new();
        let mut actual = String::from("seed 0 0 -16\n");
        let mut writes = BTreeSet::new();
        let mut seam = false;
        for call in &trace {
            let [x, y, z] = call.origin;
            writeln!(actual, "candidate {x} {y} {z}").unwrap();
            for &[x, y, z] in &call.writes {
                let dx = x.div_euclid(16) + 1;
                let dz = z.div_euclid(16) + 17;
                let slot = (dz * 3 + dx) as usize;
                assert_eq!(chunks[slot].block(x, y, z).block().name, "netherrack");
                assert!(writes.insert(format!("write {x} {y} {z}")));
                assert!(positions.insert([x, y, z]));
                seam |= slot != 4;
            }
        }
        assert!(seam);
        let count = writes.len();
        assert_eq!((trace.len(), count), (4, 38));
        for line in writes {
            writeln!(actual, "{line}").unwrap();
        }
        writeln!(actual, "end {} {count} {:016x}", trace.len(), random.next_u64()).unwrap();
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-natural-magma-ore-1.21.11.txt")
        );
        for (source, placed) in chunks.iter().zip(&applied) {
            let pos = source.pos();
            for x in pos.x * 16..pos.x * 16 + 16 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for y in 0..128 {
                        if positions.contains(&[x, y, z]) {
                            assert_eq!(placed.block(x, y, z).block().name, "magma_block");
                        } else {
                            assert_eq!(placed.block(x, y, z), source.block(x, y, z));
                        }
                    }
                }
            }
        }
        let mut invalid = chunks;
        invalid.swap(0, 1);
        assert!(place_seeded_offline_nether_magma_ore(&mut invalid, 0).is_none());
    }
}

/// Preview the two quartz variants over a borrowed carved Nether 3×3. Uses
/// native seeded biome lookup and the snapshot's ocean-floor heightmaps;
/// only returns intended changes and never mutates terrain or light.
pub fn preview_carved_nether_quartz_pair(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<[crate::worldgen_magma::NetherQuartzOreRun; 2]> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_quartz_pair,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_quartz_pair(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Apply only the two vanilla quartz variants, in their placement order, to
/// owned carved Nether scratch. No live world, lighting, or disk writes.
pub fn place_seeded_offline_nether_quartz_pair(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[crate::worldgen_magma::NetherQuartzOreRun; 2]> {
    let report = preview_carved_nether_quartz_pair(chunks, seed)?;
    let quartz = BlockState::default_of("nether_quartz_ore")?;
    let writes = report
        .iter()
        .flat_map(|run| &run.attempts)
        .flat_map(|call| call.writes.iter().copied())
        .map(|at| (at, quartz));
    apply_selected_nether_ore_writes(chunks, writes)?;
    Some(report)
}

#[cfg(test)]
mod natural_quartz_ore_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn natural_carved_quartz_pair_application_matches_native_java() {
        let chunks = std::array::from_fn(|i| {
            let pos = ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let mut applied = chunks.clone();
        let runs = place_seeded_offline_nether_quartz_pair(&mut applied, 0).unwrap();
        let mut actual = String::from("seed 0 0 -16\n");
        let (mut seam, mut accepted) = (0, 0);
        let mut all_writes = HashSet::new();
        for (mut run, (expected_attempts, expected_writes)) in runs.into_iter().zip([(32, 139), (16, 44)]) {
            let name = match run.variant {
                NetherQuartzOrePlacement::Deltas => "ore_quartz_deltas",
                NetherQuartzOrePlacement::Nether => "ore_quartz_nether",
            };
            writeln!(actual, "variant {name}").unwrap();
            assert_eq!(run.attempts.len(), expected_attempts);
            let mut writes = Vec::new();
            for call in run.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                    accepted += 1;
                }
                for at @ [x, y, z] in call.writes {
                    let dx = x.div_euclid(16) + 1;
                    let dz = z.div_euclid(16) + 17;
                    let slot = (dz * 3 + dx) as usize;
                    assert_eq!(chunks[slot].block(x, y, z).block().name, "netherrack");
                    assert!(all_writes.insert(at));
                    seam += usize::from(slot != 4);
                    writes.push(at);
                }
            }
            assert_eq!(writes.len(), expected_writes);
            for [x, y, z] in writes {
                writeln!(actual, "write {x} {y} {z}").unwrap();
            }
            writeln!(actual, "end {expected_writes} {:016x}", run.random.next_u64()).unwrap();
        }
        assert_eq!((all_writes.len(), accepted, seam), (183, 26, 16));
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-natural-quartz-ore-1.21.11.txt")
        );
        for (source, placed) in chunks.iter().zip(&applied) {
            let pos = source.pos();
            for x in pos.x * 16..pos.x * 16 + 16 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for y in 0..128 {
                        if all_writes.contains(&[x, y, z]) {
                            assert_eq!(placed.block(x, y, z).block().name, "nether_quartz_ore");
                        } else {
                            assert_eq!(placed.block(x, y, z), source.block(x, y, z));
                        }
                    }
                }
            }
        }
        let mut invalid = chunks;
        invalid.swap(0, 1);
        assert!(place_seeded_offline_nether_quartz_pair(&mut invalid, 0).is_none());
        assert_eq!(invalid[0].pos(), applied[1].pos());
    }
}

/// Preview the two gold variants over a borrowed carved Nether 3×3. Uses
/// native seeded biome lookup and the snapshot's ocean-floor heightmaps;
/// only returns intended changes and never mutates terrain or light.
pub fn preview_carved_nether_gold_pair(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<[crate::worldgen_magma::NetherGoldOreRun; 2]> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_gold_pair,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_gold_pair(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Apply only the two vanilla gold variants, in their placement order, to
/// owned carved Nether scratch. No live world, lighting, or disk writes.
pub fn place_seeded_offline_nether_gold_pair(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[crate::worldgen_magma::NetherGoldOreRun; 2]> {
    let report = preview_carved_nether_gold_pair(chunks, seed)?;
    let gold = BlockState::default_of("nether_gold_ore")?;
    let writes = report
        .iter()
        .flat_map(|run| &run.attempts)
        .flat_map(|call| call.writes.iter().copied())
        .map(|at| (at, gold));
    apply_selected_nether_ore_writes(chunks, writes)?;
    Some(report)
}

#[cfg(test)]
mod natural_gold_ore_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn natural_carved_gold_pair_application_matches_native_java() {
        let chunks = std::array::from_fn(|i| {
            let pos = ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let mut applied = chunks.clone();
        let runs = place_seeded_offline_nether_gold_pair(&mut applied, 0).unwrap();
        let mut actual = String::from("seed 0 0 -16\n");
        let (mut seam, mut accepted) = (0, 0);
        let mut all_writes = HashSet::new();
        for (mut run, (expected_attempts, expected_writes)) in runs.into_iter().zip([(20, 27), (10, 19)]) {
            let name = match run.variant {
                crate::worldgen_magma::NetherGoldOrePlacement::Deltas => "ore_gold_deltas",
                crate::worldgen_magma::NetherGoldOrePlacement::Nether => "ore_gold_nether",
            };
            writeln!(actual, "variant {name}").unwrap();
            assert_eq!(run.attempts.len(), expected_attempts);
            let mut writes = Vec::new();
            for call in run.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                    accepted += 1;
                }
                for at @ [x, y, z] in call.writes {
                    let dx = x.div_euclid(16) + 1;
                    let dz = z.div_euclid(16) + 17;
                    let slot = (dz * 3 + dx) as usize;
                    assert_eq!(chunks[slot].block(x, y, z).block().name, "netherrack");
                    assert!(all_writes.insert(at));
                    seam += usize::from(slot != 4);
                    writes.push(at);
                }
            }
            assert_eq!(writes.len(), expected_writes);
            for [x, y, z] in writes {
                writeln!(actual, "write {x} {y} {z}").unwrap();
            }
            writeln!(actual, "end {expected_writes} {:016x}", run.random.next_u64()).unwrap();
        }
        assert_eq!((all_writes.len(), accepted, seam), (46, 14, 3));
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-natural-gold-ore-1.21.11.txt")
        );
        for (original, placed) in chunks.iter().zip(&applied) {
            let pos = original.pos();
            for x in pos.x * 16..pos.x * 16 + 16 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for y in 0..128 {
                        if all_writes.contains(&[x, y, z]) {
                            assert_eq!(placed.block(x, y, z).block().name, "nether_gold_ore");
                        } else {
                            assert_eq!(placed.block(x, y, z), original.block(x, y, z));
                        }
                    }
                }
            }
        }
        let mut invalid = chunks;
        invalid.swap(0, 1);
        assert!(place_seeded_offline_nether_gold_pair(&mut invalid, 0).is_none());
        assert_eq!(invalid[0].pos(), applied[1].pos());
    }
}

/// Preview only the soul-sand ore feature over a borrowed natural carved
/// Nether 3×3. No terrain, lighting, or world files are changed.
pub fn preview_carved_nether_soul_sand_ore(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<crate::worldgen_magma::NetherSoulSandOreRun> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_soul_sand_ore,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_soul_sand_ore(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Execute just the default 1.21.11 soul-sand ore on an owned carved Nether
/// 3×3. Only the exact biome-admitted writes are published, all together;
/// no lighting, live block updates, or world files are touched.
pub fn place_seeded_offline_nether_soul_sand_ore(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<crate::worldgen_magma::NetherSoulSandOreRun> {
    let report = preview_carved_nether_soul_sand_ore(chunks, seed)?;
    let soul_sand = BlockState::default_of("soul_sand")?;
    let writes = report
        .attempts
        .iter()
        .flat_map(|call| call.writes.iter().copied())
        .map(|at| (at, soul_sand));
    apply_selected_nether_ore_writes(chunks, writes)?;
    Some(report)
}

#[cfg(test)]
mod natural_soul_sand_ore_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn offline_soul_sand_ore_application_matches_native_writes_and_biome_rejection() {
        for (seed, x_center, z_center, count, native) in [
            (
                -1,
                31,
                18,
                78,
                include_str!("../../../tools/datagen/worldgen-nether-natural-soul-sand-ore-1.21.11.txt"),
            ),
            (
                0,
                0,
                -16,
                0,
                include_str!(
                    "../../../tools/datagen/worldgen-nether-natural-soul-sand-ore-rejected-1.21.11.txt"
                ),
            ),
        ] {
            let mut chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(x_center + (i % 3) as i32 - 1, z_center + (i / 3) as i32 - 1);
                stage_carved_nether_chunk(seed, pos).unwrap().chunk
            });
            let source = chunks.clone();
            let mut trace = place_seeded_offline_nether_soul_sand_ore(&mut chunks, seed).unwrap();
            let soul_sand = BlockState::default_of("soul_sand").unwrap();
            let mut actual = format!("seed {seed} {x_center} {z_center}\nvariant ore_soul_sand\n");
            let mut changed = Vec::new();
            let mut seams = 0;
            assert_eq!(trace.attempts.len(), 12);
            for call in trace.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    assert!(count > 0);
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for at @ [x, y, z] in call.writes {
                    let dx = x.div_euclid(16) - x_center;
                    let dz = z.div_euclid(16) - z_center;
                    assert_eq!(
                        source[((dz + 1) * 3 + dx + 1) as usize]
                            .block(x, y, z)
                            .block()
                            .name,
                        "netherrack"
                    );
                    seams += usize::from(dx != 0 || dz != 0);
                    changed.push(at);
                }
            }
            assert_eq!(changed.len(), count);
            if count > 0 {
                assert!(seams > 0);
            }
            let written: std::collections::HashSet<_> = changed.iter().copied().collect();
            for (after, before) in chunks.iter().zip(&source) {
                let pos = after.pos();
                for y in 0..128 {
                    for z in pos.z * 16..pos.z * 16 + 16 {
                        for x in pos.x * 16..pos.x * 16 + 16 {
                            let expected = if written.contains(&[x, y, z]) {
                                soul_sand
                            } else {
                                before.block(x, y, z)
                            };
                            assert_eq!(after.block(x, y, z), expected);
                        }
                    }
                }
            }
            for [x, y, z] in changed {
                writeln!(actual, "write {x} {y} {z}").unwrap();
            }
            writeln!(actual, "end {count} {:016x}", trace.random.next_u64()).unwrap();
            assert_eq!(actual, native);
            chunks.swap(0, 1);
            let held_pos = chunks[0].pos();
            assert!(place_seeded_offline_nether_soul_sand_ore(&mut chunks, seed).is_none());
            assert_eq!(chunks[0].pos(), held_pos);
        }
    }
}

/// Preview only the blackstone ore feature over a borrowed natural carved
/// Nether 3×3. No terrain, lighting, or world files are changed.
pub fn preview_carved_nether_blackstone_ore(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<crate::worldgen_magma::NetherBlackstoneOreRun> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_blackstone_ore,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_blackstone_ore(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Preview gravel before blackstone over a borrowed natural carved
/// Nether 3×3. No terrain, lighting, or world files are changed.
pub fn preview_carved_nether_gravel_blackstone(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<[crate::worldgen_magma::NetherPairedOreRun<crate::worldgen_magma::NetherGravelBlackstoneOre>; 2]>
{
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_magma::plan_seeded_offline_nether_gravel_blackstone,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_gravel_blackstone(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |x, z| Some(at(x, z)?.height_at(HeightmapKind::OceanFloor, x, z)),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Execute the selected gravel and blackstone ores in Java order on owned
/// Nether scratch. Gravel reserves its writes before blackstone; both runs
/// commit together without lighting, gravity, or world I/O.
pub fn place_seeded_offline_nether_gravel_blackstone(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[crate::worldgen_magma::NetherPairedOreRun<crate::worldgen_magma::NetherGravelBlackstoneOre>; 2]>
{
    use crate::worldgen_magma::NetherGravelBlackstoneOre;
    let runs = preview_carved_nether_gravel_blackstone(chunks, seed)?;
    let gravel = BlockState::default_of("gravel")?;
    let blackstone = BlockState::default_of("blackstone")?;
    let writes = runs.iter().flat_map(|run| {
        let state = match run.variant {
            NetherGravelBlackstoneOre::Gravel => gravel,
            NetherGravelBlackstoneOre::Blackstone => blackstone,
        };
        run.attempts
            .iter()
            .flat_map(|call| call.writes.iter().copied())
            .map(move |at| (at, state))
    });
    apply_selected_nether_ore_writes(chunks, writes)?;
    Some(runs)
}

#[cfg(test)]
mod natural_gravel_blackstone_tests {
    use super::*;
    use crate::{worldgen_carver::stage_carved_nether_chunk, worldgen_magma::NetherGravelBlackstoneOre};
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn offline_gravel_then_blackstone_application_matches_native_shared_landscape() {
        let mut chunks = std::array::from_fn(|i| {
            let pos = ChunkPos::new(-33 + (i % 3) as i32, -33 + (i / 3) as i32);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let source = chunks.clone();
        let gravel = BlockState::default_of("gravel").unwrap();
        assert!(
            apply_selected_nether_ore_writes(
                &mut chunks,
                [([-506, 20, -506], gravel), ([-506, 128, -506], gravel)]
            )
            .is_none()
        );
        assert_eq!(chunks[4].block(-506, 20, -506), source[4].block(-506, 20, -506));
        let runs = place_seeded_offline_nether_gravel_blackstone(&mut chunks, 0).unwrap();
        let alone = preview_carved_nether_blackstone_ore(&source, 0).unwrap();
        for overlap in [[-506, 20, -506], [-505, 19, -505], [-506, 20, -505]] {
            assert!(
                alone
                    .attempts
                    .iter()
                    .any(|attempt| attempt.writes.contains(&overlap))
            );
            assert!(
                runs[0]
                    .attempts
                    .iter()
                    .any(|attempt| attempt.writes.contains(&overlap))
            );
            assert!(
                !runs[1]
                    .attempts
                    .iter()
                    .any(|attempt| attempt.writes.contains(&overlap))
            );
        }
        let mut actual = String::from("seed 0 -32 -32\n");
        let mut owned = HashSet::new();
        for (mut run, count) in runs.into_iter().zip([237, 204]) {
            let (name, state) = match run.variant {
                NetherGravelBlackstoneOre::Gravel => ("ore_gravel_nether", gravel),
                NetherGravelBlackstoneOre::Blackstone => {
                    ("ore_blackstone", BlockState::default_of("blackstone").unwrap())
                }
            };
            writeln!(actual, "variant {name}").unwrap();
            let mut writes = Vec::new();
            assert_eq!(run.attempts.len(), 2);
            for call in run.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for at @ [x, y, z] in call.writes {
                    let dx = x.div_euclid(16) + 33;
                    let dz = z.div_euclid(16) + 33;
                    assert_eq!(
                        source[(dz * 3 + dx) as usize].block(x, y, z).block().name,
                        "netherrack"
                    );
                    assert_eq!(chunks[(dz * 3 + dx) as usize].block(x, y, z), state);
                    assert!(owned.insert(at));
                    writes.push(at);
                }
            }
            assert_eq!(writes.len(), count);
            for [x, y, z] in writes {
                writeln!(actual, "write {x} {y} {z}").unwrap();
            }
            writeln!(actual, "end {count} {:016x}", run.random.next_u64()).unwrap();
        }
        for (after, before) in chunks.iter().zip(&source) {
            let pos = after.pos();
            for y in 0..128 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for x in pos.x * 16..pos.x * 16 + 16 {
                        if !owned.contains(&[x, y, z]) {
                            assert_eq!(after.block(x, y, z), before.block(x, y, z));
                        }
                    }
                }
            }
        }
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-natural-gravel-blackstone-1.21.11.txt")
        );
    }
}

/// Apply just the default blackstone ore feature to an owned carved Nether
/// 3×3. All writes are published together without lighting or world I/O.
pub fn place_seeded_offline_nether_blackstone_ore(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<crate::worldgen_magma::NetherBlackstoneOreRun> {
    let report = preview_carved_nether_blackstone_ore(chunks, seed)?;
    let blackstone = BlockState::default_of("blackstone")?;
    let writes = report
        .attempts
        .iter()
        .flat_map(|call| call.writes.iter().copied());
    apply_selected_nether_ore_writes(chunks, writes.map(|at| (at, blackstone)))?;
    Some(report)
}

#[cfg(test)]
mod natural_blackstone_ore_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn offline_blackstone_ore_application_matches_native_writes_and_biome_rejection() {
        for (center_x, native) in [
            (
                4,
                include_str!("../../../tools/datagen/worldgen-nether-natural-blackstone-ore-1.21.11.txt"),
            ),
            (
                -2,
                include_str!(
                    "../../../tools/datagen/worldgen-nether-natural-blackstone-ore-rejected-1.21.11.txt"
                ),
            ),
        ] {
            let mut chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(center_x + (i % 3) as i32 - 1, -16 + (i / 3) as i32 - 1);
                stage_carved_nether_chunk(0, pos).unwrap().chunk
            });
            let expected: Vec<[i32; 3]> = native
                .lines()
                .filter_map(|line| {
                    let coordinates = line.strip_prefix("write ")?;
                    Some(
                        coordinates
                            .split_whitespace()
                            .map(|n| n.parse().unwrap())
                            .collect::<Vec<_>>()
                            .try_into()
                            .unwrap(),
                    )
                })
                .collect();
            let source = chunks.clone();
            let result = place_seeded_offline_nether_blackstone_ore(&mut chunks, 0).unwrap();
            assert_eq!(
                result
                    .attempts
                    .into_iter()
                    .flat_map(|a| a.writes)
                    .collect::<Vec<_>>(),
                expected
            );
            let blackstone = BlockState::default_of("blackstone").unwrap();
            let expected: std::collections::BTreeSet<_> = expected.into_iter().collect();
            for (before, after) in source.iter().zip(&chunks) {
                let pos = before.pos();
                for x in pos.x * 16..pos.x * 16 + 16 {
                    for z in pos.z * 16..pos.z * 16 + 16 {
                        for y in 0..128 {
                            let state = if expected.contains(&[x, y, z]) {
                                blackstone
                            } else {
                                before.block(x, y, z)
                            };
                            assert_eq!(after.block(x, y, z), state, "{x},{y},{z}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn natural_blackstone_ore_preview_matches_native_writes_and_biome_rejection() {
        for (seed, x_center, z_center, count, native) in [
            (
                0,
                4,
                -16,
                209,
                include_str!("../../../tools/datagen/worldgen-nether-natural-blackstone-ore-1.21.11.txt"),
            ),
            (
                0,
                -2,
                -16,
                0,
                include_str!(
                    "../../../tools/datagen/worldgen-nether-natural-blackstone-ore-rejected-1.21.11.txt"
                ),
            ),
        ] {
            let chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(x_center + (i % 3) as i32 - 1, z_center + (i / 3) as i32 - 1);
                stage_carved_nether_chunk(seed, pos).unwrap().chunk
            });
            let mut trace = preview_carved_nether_blackstone_ore(&chunks, seed).unwrap();
            let mut actual = format!("seed {seed} {x_center} {z_center}\nvariant ore_blackstone\n");
            let mut changed = Vec::new();
            let mut seams = 0;
            assert_eq!(trace.attempts.len(), 2);
            for call in trace.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    assert!(count > 0);
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for at @ [x, y, z] in call.writes {
                    let dx = x.div_euclid(16) - x_center;
                    let dz = z.div_euclid(16) - z_center;
                    assert_eq!(
                        chunks[((dz + 1) * 3 + dx + 1) as usize]
                            .block(x, y, z)
                            .block()
                            .name,
                        "netherrack"
                    );
                    seams += usize::from(dx != 0 || dz != 0);
                    changed.push(at);
                }
            }
            assert_eq!(changed.len(), count);
            if count > 0 {
                assert!(seams > 0);
            }
            for [x, y, z] in changed {
                writeln!(actual, "write {x} {y} {z}").unwrap();
            }
            writeln!(actual, "end {count} {:016x}", trace.random.next_u64()).unwrap();
            assert_eq!(actual, native);
        }
    }
}

/// Java 1.21.11 default Nether placed glowstone feature variant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherGlowstonePlacement {
    Glowstone,
    GlowstoneExtra,
}

/// Visit each ordered candidate before the biome predicate, given an already-seeded
/// Legacy feature stream. The callback may consume the same stream: subsequent origins
/// are sampled lazily after it, as in Java. This does not seed a decoration stream,
/// check the biome, place a feature, or touch terrain.
pub fn for_each_nether_glowstone_origin(
    chunk: morecore_types::ChunkPos,
    kind: NetherGlowstonePlacement,
    rng: &mut LegacyRandom,
    mut visit: impl FnMut([i32; 3], &mut LegacyRandom),
) -> Option<usize> {
    visit_glowstone_origins(chunk, kind, rng, &mut visit, LegacyRandom::next_bounded)
}

/// Offline handoff for one caller-selected placed feature and actual Java feature index/step.
/// Does not derive feature order, evaluate the biome filter, or implement other decoration stages.
pub fn seeded_nether_glowstone_origins(
    world_seed: i64,
    chunk: morecore_types::ChunkPos,
    kind: NetherGlowstonePlacement,
    index: i32,
    step: i32,
    mut visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    if index < 0 || step < 0 {
        return None;
    }
    let (decoration, mut rng) = DecorationRandom::feature(
        world_seed,
        chunk.x.checked_mul(16)?,
        chunk.z.checked_mul(16)?,
        index,
        step,
    );
    visit_glowstone_origins(chunk, kind, &mut rng, &mut visit, DecorationRandom::next_bounded)?;
    Some((decoration, rng))
}

fn visit_glowstone_origins<R>(
    chunk: morecore_types::ChunkPos,
    kind: NetherGlowstonePlacement,
    rng: &mut R,
    mut visit: impl FnMut([i32; 3], &mut R),
    draw: impl Fn(&mut R, i32) -> Option<i32>,
) -> Option<usize> {
    let x = chunk.x.checked_mul(16)?;
    let z = chunk.z.checked_mul(16)?;
    x.checked_add(15)?;
    z.checked_add(15)?;
    let (count, bottom, height) = match kind {
        NetherGlowstonePlacement::Glowstone => (10, 0, 128),
        NetherGlowstonePlacement::GlowstoneExtra => {
            let bound = draw(rng, 10)? + 1;
            (draw(rng, bound)?, 4, 120)
        }
    };
    for _ in 0..count {
        let px = x + draw(rng, 16)?;
        let pz = z + draw(rng, 16)?;
        let py = bottom + draw(rng, height)?;
        visit([px, py, pz], rng);
    }
    Some(count as usize)
}

/// Default Java 1.21.11 BiomeFilter membership for the two Nether glowstone variants.
/// Both have identical membership across the canonical biome registry.
pub fn default_nether_glowstone_biome(biome: &str) -> Option<bool> {
    let biome = biome.strip_prefix("minecraft:").unwrap_or(biome);
    morecore_data::biome_by_name(biome)?;
    Some(matches!(
        biome,
        "nether_wastes" | "crimson_forest" | "warped_forest" | "basalt_deltas" | "soul_sand_valley"
    ))
}

/// One offline candidate and its native-style position-zoomed biome decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GlowstoneBiomeCandidate {
    pub pos: [i32; 3],
    pub biome: &'static str,
    pub accepted: bool,
}

/// Evaluate the default glowstone biome gate over single-feature seeded candidates.
/// No feature is invoked and no placement consumes random draws in this diagnostic.
pub fn seeded_glowstone_biome_candidates(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    kind: NetherGlowstonePlacement,
    index: i32,
    step: i32,
) -> Option<(Vec<GlowstoneBiomeCandidate>, DecorationRandom)> {
    use crate::{
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
    };
    if !(-1_874_998..=1_874_998).contains(&chunk.x) || !(-1_874_998..=1_874_998).contains(&chunk.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let mut positions = Vec::new();
    let (_, rng) =
        seeded_nether_glowstone_origins(seed, chunk, kind, index, step, |pos, _| positions.push(pos))?;
    let matches = positions
        .into_iter()
        .map(|pos| {
            let biome = nether_biome(climate.sample(nearest_biome_quart(zoom, pos))?)?;
            let accepted = default_nether_glowstone_biome(biome)?;
            Some(GlowstoneBiomeCandidate { pos, biome, accepted })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((matches, rng))
}

/// One candidate in the offline, single-feature decoration trace.
#[derive(Debug, PartialEq, Eq)]
pub struct GlowstoneInvocation {
    pub origin: [i32; 3],
    pub accepted_biome: bool,
    pub placements: Vec<[i32; 3]>,
}

/// Invoke only the ordinary default Nether glowstone placed feature (Java 1.21.11
/// index 7, underground-decoration step 7) on nine owned scratch chunks.
/// The supplied world seed selects biomes/RNG, not the terrain contents. Other
/// features, lighting, and live world storage are not involved.
pub fn place_seeded_offline_nether_glowstone(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<(Vec<GlowstoneInvocation>, DecorationRandom)> {
    place_seeded_offline_nether_glowstone_variant(chunks, seed, NetherGlowstonePlacement::Glowstone)
}

/// Invoke one vanilla glowstone variant (but not both, or any other decoration).
pub fn place_seeded_offline_nether_glowstone_variant(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
    kind: NetherGlowstonePlacement,
) -> Option<(Vec<GlowstoneInvocation>, DecorationRandom)> {
    let (candidate, trace, rng) = stage_seeded_nether_glowstone_variant(chunks, seed, kind)?;
    *chunks = candidate;
    Some((trace, rng))
}

/// Preview one default Java 1.21.11 glowstone variant over a borrowed Nether 3×3.
/// Earlier placements are visible to later attempts in private scratch chunks;
/// the caller's chunks, lighting, and world files are not changed.
pub fn preview_seeded_offline_nether_glowstone_variant(
    chunks: &[crate::Chunk; 9],
    seed: i64,
    kind: NetherGlowstonePlacement,
) -> Option<(Vec<GlowstoneInvocation>, DecorationRandom)> {
    let (_, trace, rng) = stage_seeded_nether_glowstone_variant(chunks, seed, kind)?;
    Some((trace, rng))
}

fn stage_seeded_nether_glowstone_variant(
    chunks: &[crate::Chunk; 9],
    seed: i64,
    kind: NetherGlowstonePlacement,
) -> Option<([crate::Chunk; 9], Vec<GlowstoneInvocation>, DecorationRandom)> {
    let mut candidate = chunks.clone();
    let (trace, rng) = place_glowstone_in_staged_neighborhood(&mut candidate, seed, kind)?;
    Some((candidate, trace, rng))
}

// May partially mutate on failure. Only call with private staged chunks.
fn place_glowstone_in_staged_neighborhood(
    candidate: &mut [crate::Chunk; 9],
    seed: i64,
    kind: NetherGlowstonePlacement,
) -> Option<(Vec<GlowstoneInvocation>, DecorationRandom)> {
    validate_unlit_nether_neighborhood(candidate)?;
    let index = match kind {
        NetherGlowstonePlacement::Glowstone => 7,
        NetherGlowstonePlacement::GlowstoneExtra => 6,
    };
    use crate::{
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
    };
    let center = candidate[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let mut trace = Some(Vec::new());
    let (_, rng) = seeded_nether_glowstone_origins(seed, center, kind, index, 7, |origin, rng| {
        if let Some(mut steps) = trace.take() {
            let mut next = || {
                let biome = nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?)?;
                let accepted_biome = default_nether_glowstone_biome(biome)?;
                let placements = if accepted_biome {
                    place_glowstone(candidate, origin, rng, DecorationRandom::next_bounded)?
                } else {
                    Vec::new()
                };
                Some(GlowstoneInvocation {
                    origin,
                    accepted_biome,
                    placements,
                })
            };
            if let Some(invocation) = next() {
                steps.push(invocation);
                trace = Some(steps);
            }
        }
    })?;
    Some((trace?, rng))
}

/// The trace and remaining independent feature stream for one variant.
pub struct GlowstoneVariantResult {
    pub kind: NetherGlowstonePlacement,
    pub invocations: Vec<GlowstoneInvocation>,
    pub random: DecorationRandom,
}

/// Execute only the two supported step-7 glowstone indexes in their native relative
/// order (extra index 6, then ordinary index 7). Each variant is reseeded independently;
/// ordinary glowstone sees the writes from extra. No intervening or other decoration
/// features are run. If either variant fails, the caller's snapshots remain unchanged.
pub fn place_seeded_offline_nether_glowstone_pair(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[GlowstoneVariantResult; 2]> {
    let mut staged = chunks.clone();
    let results = stage_seeded_nether_glowstone_pair(&mut staged, seed)?;
    *chunks = staged;
    Some(results)
}

fn stage_seeded_nether_glowstone_pair(
    staged: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[GlowstoneVariantResult; 2]> {
    let mut place = |kind| {
        let (invocations, random) = place_glowstone_in_staged_neighborhood(staged, seed, kind)?;
        Some(GlowstoneVariantResult {
            kind,
            invocations,
            random,
        })
    };
    Some([
        place(NetherGlowstonePlacement::GlowstoneExtra)?,
        place(NetherGlowstonePlacement::Glowstone)?,
    ])
}

/// Plan a single native-style configured fire patch over an owned snapshot reader.
/// Reports ordered new fire cells; no fluid ticks or runtime block updates are made.
/// A missing cell rejects the patch and leaves the supplied RNG untouched.
pub fn plan_nether_fire_patch(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    plan_fire_patch(
        origin,
        "netherrack",
        random,
        &mut read,
        LegacyRandom::next_bounded,
    )
}

/// Plan the configured Nether soul-fire patch. Its exact configured predicate
/// requires ordinary air over soul soil; soul sand supports survival but is not
/// a valid base for this placed feature's inner predicate.
pub fn plan_nether_soul_fire_patch(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    plan_fire_patch(origin, "soul_soil", random, &mut read, LegacyRandom::next_bounded)
}

fn plan_fire_patch<R: Clone>(
    origin: [i32; 3],
    support: &str,
    random: &mut R,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
    draw: impl Fn(&mut R, i32) -> Option<i32>,
) -> Option<Vec<[i32; 3]>> {
    let [x, y, z] = origin;
    for coordinate in [x, z] {
        coordinate.checked_sub(7)?;
        coordinate.checked_add(7)?;
    }
    if !(4..=124).contains(&y) {
        return None;
    }
    let mut rng = random.clone();
    let mut occupied = HashSet::new();
    let mut result = Vec::new();
    for _ in 0..96 {
        let px = x + (draw(&mut rng, 8)? - draw(&mut rng, 8)?);
        let py = y + draw(&mut rng, 4)? - draw(&mut rng, 4)?;
        let pz = z + (draw(&mut rng, 8)? - draw(&mut rng, 8)?);
        let pos = [px, py, pz];
        // The real placement filter tests the exact air block, not BlockState::isAir.
        if !occupied.contains(&pos)
            && read(pos)?.block().name == "air"
            && read([px, py - 1, pz])?.block().name == support
        {
            occupied.insert(pos);
            result.push(pos);
        }
    }
    *random = rng;
    Some(result)
}

/// The default Java 1.21.11 placed Nether lava spring variants. Closed and
/// ClosedDouble share one configured feature but have separate outer streams.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherLavaSpringPlacement {
    Delta,
    Open,
    ClosedDouble,
    Closed,
}

impl NetherLavaSpringPlacement {
    const fn placement(self) -> (i32, i32, i32) {
        match self {
            Self::Delta => (2, 16, 4),
            Self::Open => (3, 8, 4),
            Self::ClosedDouble => (12, 32, 10),
            Self::Closed => (15, 16, 10),
        }
    }
}

/// Visit native ordered spring origins before BiomeFilter or configured feature
/// invocation. A callback can borrow the stream before the next lazy origin.
/// The vanilla Nether placement height context uses generation depth 128,
/// not the full 256-block terrain storage height.
pub fn seeded_nether_lava_spring_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    variant: NetherLavaSpringPlacement,
    mut visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    let (index, count, padding) = variant.placement();
    let x = chunk.x.checked_mul(16)?;
    let z = chunk.z.checked_mul(16)?;
    x.checked_add(15)?;
    z.checked_add(15)?;
    let (decoration, mut random) = DecorationRandom::feature(seed, x, z, index, 7);
    for _ in 0..count {
        let px = x + random.next_bounded(16)?;
        let pz = z + random.next_bounded(16)?;
        let py = padding + random.next_bounded(128 - 2 * padding)?;
        visit([px, py, pz], &mut random);
    }
    Some((decoration, random))
}

#[cfg(test)]
mod spring_placement_tests {
    use super::*;
    use morecore_types::ChunkPos;

    #[test]
    fn nether_lava_spring_placed_feature_prefix_matches_native_java() {
        let vectors =
            include_str!("../../../tools/datagen/worldgen-nether-lava-spring-placement-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 16);
        let mut counts = [0; 4];
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            let (variant, slot) = match fields.next() {
                Some("spring_delta") => (NetherLavaSpringPlacement::Delta, 0),
                Some("spring_open") => (NetherLavaSpringPlacement::Open, 1),
                Some("spring_closed_double") => (NetherLavaSpringPlacement::ClosedDouble, 2),
                Some("spring_closed") => (NetherLavaSpringPlacement::Closed, 3),
                _ => panic!("placed spring identifier"),
            };
            let seed = fields.next().unwrap().parse().unwrap();
            let pos = ChunkPos::new(
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap(),
            );
            assert_eq!(fields.next().unwrap().parse(), Ok(variant.placement().0));
            assert_eq!(fields.next(), Some("7"));
            let expected_decoration = fields.next().unwrap();
            let expected_end = fields.next().unwrap();
            let (decoration, mut rng) =
                seeded_nether_lava_spring_origins(seed, pos, variant, |[x, y, z], rng| {
                    let draw = rng.next_bounded(7).unwrap();
                    assert_eq!(fields.next().unwrap(), format!("{x},{y},{z}:{draw}"));
                    counts[slot] += 1;
                })
                .unwrap();
            assert!(fields.next().is_none());
            assert_eq!(format!("{decoration:016x}"), expected_decoration);
            assert_eq!(format!("{:016x}", rng.next_u64()), expected_end);
        }
        assert_eq!(counts, [64, 32, 128, 64]);
        assert!(
            seeded_nether_lava_spring_origins(
                0,
                ChunkPos::new(i32::MAX, 0),
                NetherLavaSpringPlacement::Delta,
                |_, _| panic!("out of range")
            )
            .is_none()
        );
    }
}

/// Default Java 1.21.11 quartz placed variants share a configured vein,
/// but have separate feature indices, counts, and biome membership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherQuartzOrePlacement {
    Deltas,
    Nether,
}

/// Relative order of the two variants in step 7, not a decoration schedule:
/// other features occur between them.
pub const NETHER_QUARTZ_ORE_ORDER: [NetherQuartzOrePlacement; 2] =
    [NetherQuartzOrePlacement::Deltas, NetherQuartzOrePlacement::Nether];

impl NetherQuartzOrePlacement {
    pub(crate) const fn placement(self) -> (i32, i32) {
        match self {
            Self::Deltas => (14, 32),
            Self::Nether => (20, 16),
        }
    }
}

/// Native BiomeFilter membership for the five default Nether biomes.
pub fn default_nether_quartz_ore_biome(variant: NetherQuartzOrePlacement, biome: &str) -> Option<bool> {
    let deltas = match biome.strip_prefix("minecraft:").unwrap_or(biome) {
        "basalt_deltas" => true,
        "nether_wastes" | "warped_forest" | "soul_sand_valley" | "crimson_forest" => false,
        _ => return None,
    };
    Some(deltas == (variant == NetherQuartzOrePlacement::Deltas))
}

/// Visit one variant's seeded, lazy placement prefix. Invoke the biome predicate
/// and any subsequent RNG draws from the visitor before sampling the next origin.
pub fn seeded_nether_quartz_ore_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    variant: NetherQuartzOrePlacement,
    visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    let (index, count) = variant.placement();
    seeded_nether_banded_ore_origins(seed, chunk, index, count, (10, 108), visit)
}

pub(crate) fn seeded_nether_banded_ore_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    index: i32,
    count: i32,
    (min_y, y_count): (i32, i32),
    mut visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    let x = chunk.x.checked_mul(16)?;
    let z = chunk.z.checked_mul(16)?;
    x.checked_add(15)?;
    z.checked_add(15)?;
    let (decoration, mut random) = DecorationRandom::feature(seed, x, z, index, 7);
    for _ in 0..count {
        let px = x + random.next_bounded(16)?;
        let pz = z + random.next_bounded(16)?;
        let py = min_y + random.next_bounded(y_count)?;
        visit([px, py, pz], &mut random);
    }
    Some((decoration, random))
}

#[cfg(test)]
mod quartz_placement_tests {
    use super::*;
    use morecore_types::ChunkPos;

    #[test]
    fn nether_quartz_ore_placement_order_and_biome_match_native_java() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-quartz-ore-placement-1.21.11.txt");
        let mut lines = vectors.lines();
        let names = [
            "nether_wastes",
            "warped_forest",
            "soul_sand_valley",
            "basalt_deltas",
            "crimson_forest",
        ];
        let mut counts = [0; 2];
        let mut accepted = [0; 2];
        for (slot, (variant, identifier)) in NETHER_QUARTZ_ORE_ORDER
            .into_iter()
            .zip(["ore_quartz_deltas", "ore_quartz_nether"])
            .enumerate()
        {
            let mut fields = lines.next().unwrap().split_ascii_whitespace();
            assert_eq!(fields.next(), Some("biomes"));
            assert_eq!(fields.next(), Some(identifier));
            for biome in names {
                assert_eq!(
                    default_nether_quartz_ore_biome(variant, biome),
                    Some(fields.next().unwrap().parse().unwrap())
                );
            }
            assert!(fields.next().is_none());
            for _ in 0..6 {
                let mut fields = lines.next().unwrap().split_ascii_whitespace();
                assert_eq!(fields.next(), Some(identifier));
                let seed = fields.next().unwrap().parse().unwrap();
                let chunk = ChunkPos::new(
                    fields.next().unwrap().parse().unwrap(),
                    fields.next().unwrap().parse().unwrap(),
                );
                assert_eq!(fields.next().unwrap().parse(), Ok(variant.placement().0));
                assert_eq!(fields.next(), Some("7"));
                let salt = fields.next().unwrap();
                let end = fields.next().unwrap();
                let (decoration, mut rng) =
                    seeded_nether_quartz_ore_origins(seed, chunk, variant, |[x, y, z], rng| {
                        let biome = names[(x + y + z).rem_euclid(5) as usize];
                        let draw = if default_nether_quartz_ore_biome(variant, biome).unwrap() {
                            accepted[slot] += 1;
                            rng.next_bounded(7).unwrap().to_string()
                        } else {
                            String::from("-")
                        };
                        counts[slot] += 1;
                        assert_eq!(fields.next().unwrap(), format!("{x},{y},{z}:{biome}:{draw}"));
                    })
                    .unwrap();
                assert!(fields.next().is_none());
                assert_eq!(format!("{decoration:016x}"), salt);
                assert_eq!(format!("{:016x}", rng.next_u64()), end);
            }
            assert!(accepted[slot] > 0 && accepted[slot] < counts[slot]);
            assert_eq!(default_nether_quartz_ore_biome(variant, "unknown"), None);
        }
        assert!(lines.next().is_none());
        assert_eq!(counts, [192, 96]);
    }
}

/// Visit the Java 1.21.11 default Nether magma ore placement prefix (step 7,
/// index 11) before BiomeFilter and configured feature invocation. The visitor
/// borrows the same stream before the next candidate, matching Java's lazy order.
pub fn seeded_nether_magma_ore_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    mut visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    let x = chunk.x.checked_mul(16)?;
    let z = chunk.z.checked_mul(16)?;
    x.checked_add(15)?;
    z.checked_add(15)?;
    let (decoration, mut random) = DecorationRandom::feature(seed, x, z, 11, 7);
    for _ in 0..4 {
        let px = x + random.next_bounded(16)?;
        let pz = z + random.next_bounded(16)?;
        let py = 27 + random.next_bounded(10)?;
        visit([px, py, pz], &mut random);
    }
    Some((decoration, random))
}

#[cfg(test)]
mod magma_placement_tests {
    use super::*;
    use morecore_types::ChunkPos;

    #[test]
    fn nether_magma_ore_placement_prefix_matches_native_java() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-magma-ore-placement-1.21.11.txt");
        let mut cases = 0;
        let mut count = 0;
        let mut extremes = [false; 2];
        for line in vectors.lines() {
            let mut fields = line.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("ore_magma"));
            let seed = fields.next().unwrap().parse().unwrap();
            let pos = ChunkPos::new(
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap(),
            );
            assert_eq!(fields.next(), Some("11"));
            assert_eq!(fields.next(), Some("7"));
            let salt = fields.next().unwrap();
            let end = fields.next().unwrap();
            let (decoration, mut rng) = seeded_nether_magma_ore_origins(seed, pos, |[x, y, z], rng| {
                let draw = rng.next_bounded(7).unwrap();
                assert_eq!(fields.next().unwrap(), format!("{x},{y},{z}:{draw}"));
                count += 1;
                extremes[0] |= y == 27;
                extremes[1] |= y == 36;
            })
            .unwrap();
            assert!(fields.next().is_none());
            assert_eq!(format!("{decoration:016x}"), salt);
            assert_eq!(format!("{:016x}", rng.next_u64()), end);
            cases += 1;
        }
        assert_eq!((cases, count, extremes), (6, 24, [true; 2]));
        assert!(
            seeded_nether_magma_ore_origins(0, ChunkPos::new(0, i32::MIN), |_, _| {
                panic!("overflowing chunk must not yield a candidate")
            })
            .is_none()
        );
    }
}

/// Enumerate the standard Java 1.21.11 Nether normal-fire placed-feature prefix
/// (step 7, index 4), before the biome filter. The caller receives the borrowed
/// feature stream so any downstream draws occur before the subsequent origin.
pub fn seeded_nether_fire_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    visit_seeded_fire_origins(seed, chunk, 4, visit)
}

/// Vanilla soul fire (step 7, index 5) before the biome filter or patch invocation.
/// Shares the normal fire modifiers but not the seeded feature stream.
pub fn seeded_nether_soul_fire_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    visit_seeded_fire_origins(seed, chunk, 5, visit)
}

fn visit_seeded_fire_origins(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    index: i32,
    mut visit: impl FnMut([i32; 3], &mut DecorationRandom),
) -> Option<(i64, DecorationRandom)> {
    let x = chunk.x.checked_mul(16)?;
    let z = chunk.z.checked_mul(16)?;
    x.checked_add(15)?;
    z.checked_add(15)?;
    let (decoration, mut random) = DecorationRandom::feature(seed, x, z, index, 7);
    let count = random.next_bounded(6)?;
    for _ in 0..count {
        let px = x + random.next_bounded(16)?;
        let pz = z + random.next_bounded(16)?;
        let py = 4 + random.next_bounded(120)?;
        visit([px, py, pz], &mut random);
    }
    Some((decoration, random))
}

/// Candidate and normal-fire cells produced from the default Nether placed patch.
pub struct NetherFireInvocation {
    pub origin: [i32; 3],
    pub placements: Vec<[i32; 3]>,
}

/// Run only normal Nether fire (step 7, index 4) on a checked owned 3×3 snapshot.
/// The 1.21.11 default placed feature belongs to each of the five Nether biomes.
/// Each successful gate runs the configured patch on the same lazy feature stream.
/// No live updates or ticks are scheduled. A failed stage leaves the input untouched.
pub fn place_seeded_offline_nether_fire(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<(Vec<NetherFireInvocation>, DecorationRandom)> {
    place_seeded_offline_nether_fire_variant(chunks, seed, false)
}

/// Execute the default soul-fire feature (step 7/index 5), respecting its distinct
/// biome and soul-soil predicates, on an owned scratch neighborhood.
pub fn place_seeded_offline_nether_soul_fire(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<(Vec<NetherFireInvocation>, DecorationRandom)> {
    place_seeded_offline_nether_fire_variant(chunks, seed, true)
}

fn place_seeded_offline_nether_fire_variant(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
    soul: bool,
) -> Option<(Vec<NetherFireInvocation>, DecorationRandom)> {
    validate_unlit_nether_neighborhood(chunks)?;
    let mut staged = chunks.clone();
    let result = stage_seeded_nether_fire_variant(&mut staged, seed, soul)?;
    *chunks = staged;
    Some(result)
}

// This mutates private scratch terrain. A failed stage must not be published.
fn stage_seeded_nether_fire_variant(
    staged: &mut [crate::Chunk; 9],
    seed: i64,
    soul: bool,
) -> Option<(Vec<NetherFireInvocation>, DecorationRandom)> {
    use crate::{
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
    };
    let center = staged[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let fire = BlockState::default_of(if soul { "soul_fire" } else { "fire" })?;
    let mut trace = Some(Vec::new());
    let slot = |x: i32, z: i32| {
        let x = x.div_euclid(16) - center.x + 1;
        let z = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&x) && (0..3).contains(&z)).then_some((z * 3 + x) as usize)
    };
    let (_, random) = visit_seeded_fire_origins(seed, center, if soul { 5 } else { 4 }, |origin, rng| {
        if let Some(mut visits) = trace.take() {
            let mut attempt = || {
                let biome = nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?)?;
                if soul && biome.strip_prefix("minecraft:").unwrap_or(biome) == "crimson_forest" {
                    return Some(None);
                }
                let placements = plan_fire_patch(
                    origin,
                    if soul { "soul_soil" } else { "netherrack" },
                    rng,
                    |[x, y, z]| Some(staged[slot(x, z)?].block(x, y, z)),
                    DecorationRandom::next_bounded,
                )?;
                for &[x, y, z] in &placements {
                    staged[slot(x, z)?].set_block_deferred_light(x, y, z, fire)?;
                }
                Some(Some(NetherFireInvocation { origin, placements }))
            };
            if let Some(invocation) = attempt() {
                visits.extend(invocation);
                trace = Some(visits);
            }
        }
    })?;
    Some((trace?, random))
}

/// Trace and remaining feature RNG for one default Nether fire variant.
pub struct NetherFireVariantRun {
    pub invocations: Vec<NetherFireInvocation>,
    pub random: DecorationRandom,
}

/// Run just the default normal and soul fire features, in their native step-7
/// relative index order (4, then 5). Each has its own feature seed and shares
/// the staged terrain. Other decoration features, runtime ticks and I/O are excluded.
pub fn place_seeded_offline_nether_fire_pair(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[NetherFireVariantRun; 2]> {
    validate_unlit_nether_neighborhood(chunks)?;
    let mut staged = chunks.clone();
    let runs = stage_seeded_nether_fire_pair(&mut staged, seed)?;
    *chunks = staged;
    Some(runs)
}

fn stage_seeded_nether_fire_pair(
    staged: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[NetherFireVariantRun; 2]> {
    let (normal, normal_rng) = stage_seeded_nether_fire_variant(staged, seed, false)?;
    let (soul, soul_rng) = stage_seeded_nether_fire_variant(staged, seed, true)?;
    Some([
        NetherFireVariantRun {
            invocations: normal,
            random: normal_rng,
        },
        NetherFireVariantRun {
            invocations: soul,
            random: soul_rng,
        },
    ])
}

/// Bounded, offline step-7 window: normal fire, soul fire, extra glowstone,
/// and ordinary glowstone (indexes 4–7). All share one private terrain image
/// but each retains its independent native RNG. No other slots or light ticks
/// execute. A failed stage leaves the original neighborhood unchanged.
pub fn place_seeded_offline_nether_fire_then_glowstone(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<([NetherFireVariantRun; 2], [GlowstoneVariantResult; 2])> {
    validate_unlit_nether_neighborhood(chunks)?;
    let mut staged = chunks.clone();
    let fire = stage_seeded_nether_fire_pair(&mut staged, seed)?;
    let glowstone = stage_seeded_nether_glowstone_pair(&mut staged, seed)?;
    *chunks = staged;
    Some((fire, glowstone))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    #[test]
    fn glowstone_feature_growth_and_rng_match_native_java() {
        let state = |name| BlockState::default_of(name).unwrap();
        let mut actual = String::new();
        for (mode, roof) in ["netherrack", "basalt", "blackstone", "stone", "netherrack"]
            .into_iter()
            .enumerate()
        {
            let seed = match mode {
                1 => -1,
                2 => i64::MIN,
                _ => 0,
            };
            let [x, y, z] = [if mode == 1 { -1 } else { 15 }, 70, -16];
            let mut rng = LegacyRandom::from_seed(seed);
            let placements = plan_nether_glowstone([x, y, z], &mut rng, |p| {
                Some(state(if p == [x, y + 1, z] {
                    roof
                } else if p == [x, y - 1, z] {
                    "blackstone"
                } else if p == [x + 2, y - 2, z] {
                    "glowstone"
                } else if mode == 4 && p == [x, y, z] {
                    "lava"
                } else {
                    "cave_air"
                }))
            })
            .unwrap();
            write!(
                actual,
                "{mode} {} {:016x}",
                !placements.is_empty(),
                rng.next_u64()
            )
            .unwrap();
            for [x, y, z] in placements {
                write!(actual, " {x},{y},{z}").unwrap();
            }
            actual.push('\n');
        }
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-glowstone-1.21.11.txt")
        );
        let mut rng = LegacyRandom::from_seed(0);
        assert!(
            plan_nether_glowstone([0, 70, 0], &mut rng, |p| if p == [0, 71, 0] {
                Some(state("basalt"))
            } else if p == [0, 70, 0] {
                Some(state("air"))
            } else {
                None
            })
            .is_none()
        );
        assert_eq!(rng.next_u64(), LegacyRandom::from_seed(0).next_u64());
    }
    #[test]
    fn glowstone_top_air_never_reads_beyond_nether_snapshot() {
        let origin = [15, 127, -16];
        for (block, expected) in [("air", None), ("netherrack", Some(Vec::new()))] {
            let mut rng = LegacyRandom::from_seed(13);
            let mut reads = Vec::new();
            assert_eq!(
                plan_nether_glowstone(origin, &mut rng, |p| {
                    reads.push(p);
                    Some(BlockState::default_of(block).unwrap())
                }),
                expected,
            );
            assert_eq!(reads, [origin]);
            assert_eq!(rng.next_u64(), LegacyRandom::from_seed(13).next_u64());
        }
    }

    #[test]
    fn two_known_glowstone_neighbors_refuse_growth_with_missing_terrain() {
        let origin = [0, 64, 0];
        let air = BlockState::default_of("air").unwrap();
        let rock = BlockState::default_of("netherrack").unwrap();
        let glowstone = BlockState::default_of("glowstone").unwrap();
        for other in [air, glowstone] {
            let mut rng = 0usize;
            let plan = plan_glowstone(
                origin,
                &mut rng,
                |p| match p {
                    [0, 65, 0] => Some(rock),
                    [1, 63, 0] => None,
                    [1, 65, 0] => Some(other),
                    _ => Some(air),
                },
                |draw, _| {
                    let result = i32::from(draw.is_multiple_of(5));
                    *draw += 1;
                    Some(result)
                },
            );
            if other == glowstone {
                assert_eq!(plan, Some(vec![origin]));
                assert_eq!(rng, 1500 * 5);
            } else {
                assert_eq!(plan, None);
                assert_eq!(rng, 0);
            }
        }
    }

    #[test]
    fn owned_glowstone_placement_crosses_a_chunk_boundary() {
        use morecore_types::{ChunkPos, Dimension};
        let mut chunks = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 2),
                0,
                128,
                0,
                Dimension::Nether,
            )
        });
        chunks[4]
            .set_block_deferred_light(15, 71, -16, BlockState::default_of("netherrack").unwrap())
            .unwrap();
        chunks[4]
            .set_block_deferred_light(15, 69, -16, BlockState::default_of("blackstone").unwrap())
            .unwrap();
        chunks[5]
            .set_block_deferred_light(17, 68, -16, BlockState::default_of("glowstone").unwrap())
            .unwrap();
        let mut rng = LegacyRandom::from_seed(0);
        assert_eq!(
            place_offline_nether_glowstone(&mut chunks, [15, 70, -16], &mut rng),
            Some(67)
        );
        let reference = include_str!("../../../tools/datagen/worldgen-nether-glowstone-1.21.11.txt");
        for point in reference.lines().next().unwrap().split_ascii_whitespace().skip(3) {
            let mut p = point.split(',').map(|n| n.parse::<i32>().unwrap());
            let [x, y, z] = std::array::from_fn(|_| p.next().unwrap());
            let i = ((z.div_euclid(16) + 2) * 3 + x.div_euclid(16) + 1) as usize;
            assert_eq!(chunks[i].block(x, y, z).block().name, "glowstone");
        }
    }

    #[test]
    fn glowstone_placed_origins_and_interleaved_rng_match_native_modifiers() {
        use morecore_types::ChunkPos;
        let reference =
            include_str!("../../../tools/datagen/worldgen-nether-glowstone-placement-1.21.11.txt");
        assert_eq!(reference.lines().count(), 8);
        let mut zero = false;
        for row in reference.lines() {
            let mut fields = row.split_ascii_whitespace();
            let kind = match fields.next() {
                Some("glowstone") => NetherGlowstonePlacement::Glowstone,
                Some("glowstone_extra") => NetherGlowstonePlacement::GlowstoneExtra,
                _ => panic!("unexpected native placed feature"),
            };
            let mut rng = LegacyRandom::from_seed(fields.next().unwrap().parse().unwrap());
            let chunk = ChunkPos::new(
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap(),
            );
            let after = fields.next().unwrap();
            let count = for_each_nether_glowstone_origin(chunk, kind, &mut rng, |[x, y, z], rng| {
                let interleaved = rng.next_bounded(7).unwrap();
                assert_eq!(fields.next().unwrap(), format!("{x},{y},{z}:{interleaved}"));
            })
            .unwrap();
            assert!(fields.next().is_none());
            assert_eq!(format!("{:016x}", rng.next_u64()), after);
            zero |= count == 0;
        }
        assert!(zero);
        let mut rng = LegacyRandom::from_seed(0);
        assert!(
            for_each_nether_glowstone_origin(
                ChunkPos::new(i32::MAX, 0),
                NetherGlowstonePlacement::GlowstoneExtra,
                &mut rng,
                |_, _| panic!("overflow")
            )
            .is_none()
        );
        assert_eq!(rng.next_u64(), LegacyRandom::from_seed(0).next_u64());
    }
    #[test]
    fn glowstone_decoration_feature_seed_handoff_matches_native_java() {
        use morecore_types::ChunkPos;
        let reference = include_str!("../../../tools/datagen/worldgen-nether-glowstone-seed-1.21.11.txt");
        assert_eq!(reference.lines().count(), 8);
        for row in reference.lines() {
            let mut f = row.split_ascii_whitespace();
            let kind = match f.next() {
                Some("glowstone") => NetherGlowstonePlacement::Glowstone,
                Some("glowstone_extra") => NetherGlowstonePlacement::GlowstoneExtra,
                _ => panic!("unknown feature"),
            };
            let seed = f.next().unwrap().parse().unwrap();
            let chunk = ChunkPos::new(
                f.next().unwrap().parse().unwrap(),
                f.next().unwrap().parse().unwrap(),
            );
            let index = f.next().unwrap().parse().unwrap();
            let step = f.next().unwrap().parse().unwrap();
            let decoration_bits = f.next().unwrap();
            let final_bits = f.next().unwrap();
            let (decoration, mut rng) =
                seeded_nether_glowstone_origins(seed, chunk, kind, index, step, |[x, y, z], rng| {
                    let draw = rng.next_bounded(7).unwrap();
                    assert_eq!(f.next().unwrap(), format!("{x},{y},{z}:{draw}"));
                })
                .unwrap();
            assert_eq!(format!("{decoration:016x}"), decoration_bits);
            assert_eq!(format!("{:016x}", rng.next_u64()), final_bits);
            assert!(f.next().is_none());
        }
    }

    #[test]
    fn glowstone_biome_filter_matches_native_registry_and_seeded_origins() {
        use morecore_types::ChunkPos;
        let mut yes = 0;
        let mut no = 0;
        let mut seeded = 0;
        for row in include_str!("../../../tools/datagen/worldgen-nether-glowstone-biome-1.21.11.txt").lines()
        {
            let mut f = row.split_ascii_whitespace();
            match f.next().unwrap() {
                "biome" => {
                    assert!(matches!(f.next(), Some("glowstone" | "glowstone_extra")));
                    let name = f.next().unwrap();
                    let expected = f.next().unwrap().parse::<bool>().unwrap();
                    assert_eq!(default_nether_glowstone_biome(name), Some(expected), "{name}");
                    yes += usize::from(expected);
                    no += usize::from(!expected);
                }
                "seed" => {
                    let kind = match f.next() {
                        Some("glowstone") => NetherGlowstonePlacement::Glowstone,
                        Some("glowstone_extra") => NetherGlowstonePlacement::GlowstoneExtra,
                        _ => panic!("feature"),
                    };
                    let seed = f.next().unwrap().parse().unwrap();
                    let chunk = ChunkPos::new(
                        f.next().unwrap().parse().unwrap(),
                        f.next().unwrap().parse().unwrap(),
                    );
                    let index = f.next().unwrap().parse().unwrap();
                    let step = f.next().unwrap().parse().unwrap();
                    let _ = f.next().unwrap();
                    let after = f.next().unwrap();
                    let (candidates, mut rng) =
                        seeded_glowstone_biome_candidates(seed, chunk, kind, index, step).unwrap();
                    for candidate in candidates {
                        let [x, y, z] = candidate.pos;
                        let biome = candidate
                            .biome
                            .strip_prefix("minecraft:")
                            .unwrap_or(candidate.biome);
                        assert_eq!(
                            f.next().unwrap(),
                            format!("{x},{y},{z}:{biome}:{}", candidate.accepted)
                        );
                        seeded += 1;
                    }
                    assert_eq!(format!("{:016x}", rng.next_u64()), after);
                }
                _ => panic!("vector kind"),
            }
            assert!(f.next().is_none());
        }
        assert_eq!(yes, 10);
        assert!(no > 100 && seeded > 40);
        assert!(default_nether_glowstone_biome("other:unknown").is_none());
    }
    #[test]
    fn offline_glowstone_composition_matches_native_lazy_feature_invocations() {
        use morecore_types::{ChunkPos, Dimension};
        let mut chunks = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new((i % 3) as i32 - 2, (i / 3) as i32),
                0,
                128,
                0,
                Dimension::Nether,
            )
        });
        for (x, y, z, name) in [
            (-7, 39, 29, "netherrack"),
            (-7, 37, 29, "blackstone"),
            (-5, 36, 29, "glowstone"),
        ] {
            chunks[4]
                .set_block_deferred_light(x, y, z, BlockState::default_of(name).unwrap())
                .unwrap();
        }
        let (trace, mut rng) = place_seeded_offline_nether_glowstone(&mut chunks, 0).unwrap();
        let mut report = String::new();
        let mut placements = 0;
        for invocation in trace {
            assert!(invocation.accepted_biome);
            let [x, y, z] = invocation.origin;
            writeln!(report, "candidate {x} {y} {z}").unwrap();
            let grew = !invocation.placements.is_empty();
            for [x, y, z] in invocation.placements {
                writeln!(report, "write {x} {y} {z}").unwrap();
                let chunk = ((z.div_euclid(16)) * 3 + x.div_euclid(16) + 2) as usize;
                assert_eq!(chunks[chunk].block(x, y, z).block().name, "glowstone");
                placements += 1;
            }
            writeln!(report, "result {grew}").unwrap();
        }
        assert!(placements > 0);
        writeln!(report, "end {:016x}", rng.next_u64()).unwrap();
        assert_eq!(
            report,
            include_str!("../../../tools/datagen/worldgen-nether-glowstone-compose-1.21.11.txt")
        );
    }
    #[test]
    fn borrowed_glowstone_extra_preview_matches_native_and_owned_staging() {
        use morecore_types::{ChunkPos, Dimension};
        let mut chunks = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 2),
                0,
                128,
                0,
                Dimension::Nether,
            )
        });
        for (x, y, z, name) in [
            (4, 54, -2, "netherrack"),
            (4, 52, -2, "blackstone"),
            (6, 51, -2, "glowstone"),
        ] {
            chunks[4]
                .set_block_deferred_light(x, y, z, BlockState::default_of(name).unwrap())
                .unwrap();
        }
        let base = chunks.clone();
        let (preview, mut preview_rng) = preview_seeded_offline_nether_glowstone_variant(
            &base,
            i64::MIN,
            NetherGlowstonePlacement::GlowstoneExtra,
        )
        .unwrap();
        let (trace, mut rng) = place_seeded_offline_nether_glowstone_variant(
            &mut chunks,
            i64::MIN,
            NetherGlowstonePlacement::GlowstoneExtra,
        )
        .unwrap();
        let mut report = String::new();
        let mut touched = 0;
        assert_eq!(trace, preview);
        for invocation in preview {
            assert!(invocation.accepted_biome);
            let [x, y, z] = invocation.origin;
            writeln!(report, "candidate {x} {y} {z}").unwrap();
            let grew = !invocation.placements.is_empty();
            for [x, y, z] in invocation.placements {
                writeln!(report, "write {x} {y} {z}").unwrap();
                let i = ((z.div_euclid(16) + 2) * 3 + x.div_euclid(16) + 1) as usize;
                assert_eq!(chunks[i].block(x, y, z).block().name, "glowstone");
                assert!(base[i].block(x, y, z).is_air());
                touched += 1;
            }
            writeln!(report, "result {grew}").unwrap();
        }
        assert!(touched > 0);
        let differences = chunks
            .iter()
            .zip(&base)
            .map(|(a, b)| {
                (0..128)
                    .flat_map(|y| (0..16).flat_map(move |z| (0..16).map(move |x| (x, y, z))))
                    .filter(|&(x, y, z)| a.block(x, y, z) != b.block(x, y, z))
                    .count()
            })
            .sum::<usize>();
        assert_eq!(differences, touched);
        let suffix = preview_rng.next_u64();
        assert_eq!(rng.next_u64(), suffix);
        writeln!(report, "end {suffix:016x}").unwrap();
        assert_eq!(
            report,
            include_str!("../../../tools/datagen/worldgen-nether-glowstone-extra-compose-1.21.11.txt")
        );
    }
    #[test]
    fn both_glowstone_variants_share_terrain_but_reseed_in_native_order() {
        use morecore_types::{ChunkPos, Dimension};
        const SEED: i64 = i64::MIN;
        let mut base = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 2),
                0,
                128,
                0,
                Dimension::Nether,
            )
        });
        for (x, y, z, name) in [
            (4, 54, -2, "netherrack"),
            (4, 52, -2, "blackstone"),
            (6, 51, -2, "glowstone"),
            (7, 53, -1, "basalt"),
        ] {
            base[4]
                .set_block_deferred_light(x, y, z, BlockState::default_of(name).unwrap())
                .unwrap();
        }
        let mut report = String::new();
        let mut final_paths = Vec::new();
        for reversed in [false, true] {
            let mut chunks = base.clone();
            writeln!(report, "order {}", if reversed { "reverse" } else { "native" }).unwrap();
            let runs = if reversed {
                [
                    NetherGlowstonePlacement::Glowstone,
                    NetherGlowstonePlacement::GlowstoneExtra,
                ]
                .map(|kind| {
                    let (invocations, random) =
                        place_seeded_offline_nether_glowstone_variant(&mut chunks, SEED, kind).unwrap();
                    GlowstoneVariantResult {
                        kind,
                        invocations,
                        random,
                    }
                })
            } else {
                place_seeded_offline_nether_glowstone_pair(&mut chunks, SEED).unwrap()
            };
            let mut changed = HashSet::new();
            for mut run in runs {
                let name = match run.kind {
                    NetherGlowstonePlacement::Glowstone => "glowstone",
                    NetherGlowstonePlacement::GlowstoneExtra => "glowstone_extra",
                };
                writeln!(report, "variant {name}").unwrap();
                let before = changed.len();
                for invocation in run.invocations {
                    assert!(invocation.accepted_biome);
                    let [x, y, z] = invocation.origin;
                    writeln!(report, "candidate {x} {y} {z}").unwrap();
                    let grew = !invocation.placements.is_empty();
                    for [x, y, z] in invocation.placements {
                        assert!(changed.insert([x, y, z]));
                        writeln!(report, "write {x} {y} {z}").unwrap();
                        let i = ((z.div_euclid(16) + 2) * 3 + x.div_euclid(16) + 1) as usize;
                        assert_eq!(chunks[i].block(x, y, z).block().name, "glowstone");
                    }
                    writeln!(report, "result {grew}").unwrap();
                }
                assert!(changed.len() > before, "both variant invocations must write");
                writeln!(report, "end {:016x}", run.random.next_u64()).unwrap();
            }
            final_paths.push(changed);
        }
        assert_eq!(
            report,
            include_str!("../../../tools/datagen/worldgen-nether-glowstone-pair-1.21.11.txt")
        );
        assert_ne!(
            final_paths[0], final_paths[1],
            "native witness must depend on relative feature order"
        );
    }
    #[test]
    fn configured_nether_fire_patch_matches_native_order_and_rng() {
        let fixture = include_str!("../../../tools/datagen/worldgen-nether-fire-patch-1.21.11.txt");
        assert_eq!(fixture.lines().count(), 3);
        for row in fixture.lines() {
            let mut fields = row.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("patch_fire"));
            let seed = fields.next().unwrap().parse().unwrap();
            let expected = fields.next().unwrap().parse::<bool>().unwrap();
            let after = fields.next().unwrap();
            let mut rng = LegacyRandom::from_seed(seed);
            let writes = plan_nether_fire_patch([-1, 70, 15], &mut rng, |[x, y, z]| {
                let pattern = ((x + 1) * 7 + (z - 15) * 11).rem_euclid(6);
                BlockState::default_of(match (y, pattern) {
                    (69, p) if p % 2 == 0 => "netherrack",
                    (69, _) => "soul_soil",
                    (70, 4) => "cave_air",
                    (70, 5) => "lava",
                    _ => "air",
                })
            })
            .unwrap();
            assert_eq!(!writes.is_empty(), expected);
            assert!(expected);
            for [x, y, z] in writes {
                assert_eq!(fields.next().unwrap(), format!("{x},{y},{z}"));
            }
            assert!(fields.next().is_none());
            assert_eq!(format!("{:016x}", rng.next_u64()), after);
        }
        let mut rng = LegacyRandom::from_seed(0);
        assert!(plan_nether_fire_patch([0, 70, 0], &mut rng, |_| None).is_none());
        assert_eq!(rng.next_u64(), LegacyRandom::from_seed(0).next_u64());
    }
    #[test]
    fn nether_fire_placed_feature_prefix_matches_native_java() {
        use morecore_types::ChunkPos;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-fire-placement-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        let mut count = 0;
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("patch_fire"));
            let seed = fields.next().unwrap().parse().unwrap();
            let pos = ChunkPos::new(
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap(),
            );
            assert_eq!(fields.next(), Some("4"));
            assert_eq!(fields.next(), Some("7"));
            let salt = fields.next().unwrap();
            let end = fields.next().unwrap();
            let (decoration, mut rng) = seeded_nether_fire_origins(seed, pos, |[x, y, z], rng| {
                assert_eq!(
                    fields.next().unwrap(),
                    format!("{x},{y},{z}:{}", rng.next_bounded(7).unwrap())
                );
                count += 1;
            })
            .unwrap();
            assert_eq!(format!("{decoration:016x}"), salt);
            assert_eq!(format!("{:016x}", rng.next_u64()), end);
            assert!(fields.next().is_none());
        }
        assert_eq!(count, 11);
    }
    #[test]
    fn normal_nether_fire_composition_matches_native_placed_feature() {
        use morecore_types::{ChunkPos, Dimension};
        let mut chunks = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new((i % 3) as i32 - 2, (i / 3) as i32),
                0,
                128,
                0,
                Dimension::Nether,
            )
        });
        for chunk in &mut chunks {
            let pos = chunk.pos();
            for z in 0..16 {
                for x in 0..16 {
                    let pattern = ((pos.x * 16 + x) * 7 + (pos.z * 16 + z) * 11).rem_euclid(6);
                    let floor = if pattern % 2 == 0 {
                        "netherrack"
                    } else {
                        "soul_soil"
                    };
                    chunk
                        .set_block_deferred_light(x, 20, z, BlockState::default_of(floor).unwrap())
                        .unwrap();
                    if pattern == 4 {
                        chunk
                            .set_block_deferred_light(x, 21, z, BlockState::default_of("cave_air").unwrap())
                            .unwrap();
                    }
                }
            }
        }
        let original = chunks.clone();
        let (trace, mut rng) = place_seeded_offline_nether_fire(&mut chunks, 0).unwrap();
        let mut actual = String::new();
        let mut writes = 0;
        for visit in trace {
            let [x, y, z] = visit.origin;
            writeln!(actual, "candidate {x} {y} {z}").unwrap();
            let grew = !visit.placements.is_empty();
            for [x, y, z] in visit.placements {
                writeln!(actual, "write {x} {y} {z}").unwrap();
                let i = ((z.div_euclid(16)) * 3 + x.div_euclid(16) + 2) as usize;
                assert_eq!(original[i].block(x, y, z).block().name, "air");
                assert_eq!(chunks[i].block(x, y, z), BlockState::default_of("fire").unwrap());
                writes += 1;
            }
            writeln!(actual, "result {grew}").unwrap();
        }
        assert!(writes > 0);
        writeln!(actual, "end {:016x}", rng.next_u64()).unwrap();
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-fire-compose-1.21.11.txt")
        );
    }
    #[test]
    fn configured_nether_soul_fire_matches_native_soil_predicate_and_rng() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-soul-fire-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 3);
        fn material([x, y, z]: [i32; 3]) -> Option<BlockState> {
            let pattern = ((x + 1) * 7 + (z - 15) * 11).rem_euclid(6);
            BlockState::default_of(match (y, pattern) {
                (69, p) if p % 3 == 0 => "soul_soil",
                (69, p) if p % 3 == 1 => "soul_sand",
                (69, _) => "netherrack",
                (70, 4) => "cave_air",
                (70, 5) => "lava",
                _ => "air",
            })
        }
        let mut total = 0;
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("patch_soul_fire"));
            let seed = fields.next().unwrap().parse().unwrap();
            let grew = fields.next().unwrap().parse::<bool>().unwrap();
            let after = fields.next().unwrap();
            let mut rng = LegacyRandom::from_seed(seed);
            let writes = plan_nether_soul_fire_patch([-1, 70, 15], &mut rng, material).unwrap();
            assert_eq!(!writes.is_empty(), grew);
            for [x, y, z] in writes {
                assert_eq!(fields.next().unwrap(), format!("{x},{y},{z}"));
                assert_eq!(material([x, y - 1, z]).unwrap().block().name, "soul_soil");
                total += 1;
            }
            assert!(fields.next().is_none());
            assert_eq!(format!("{:016x}", rng.next_u64()), after);
        }
        assert!(total > 0);
        let mut rng = LegacyRandom::from_seed(0);
        let none = plan_nether_soul_fire_patch([0, 70, 0], &mut rng, |[_, y, _]| {
            BlockState::default_of(if y == 69 { "soul_sand" } else { "air" })
        })
        .unwrap();
        assert!(none.is_empty());
    }
    #[test]
    fn nether_soul_fire_placed_feature_prefix_matches_native_java() {
        use morecore_types::ChunkPos;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-soul-fire-placement-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        let mut count = 0;
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("patch_soul_fire"));
            let seed = fields.next().unwrap().parse().unwrap();
            let pos = ChunkPos::new(
                fields.next().unwrap().parse().unwrap(),
                fields.next().unwrap().parse().unwrap(),
            );
            assert_eq!(fields.next(), Some("5"));
            assert_eq!(fields.next(), Some("7"));
            let salt = fields.next().unwrap();
            let end = fields.next().unwrap();
            let (decoration, mut rng) = seeded_nether_soul_fire_origins(seed, pos, |[x, y, z], rng| {
                assert_eq!(
                    fields.next().unwrap(),
                    format!("{x},{y},{z}:{}", rng.next_bounded(7).unwrap())
                );
                count += 1;
            })
            .unwrap();
            assert_eq!(format!("{decoration:016x}"), salt);
            assert_eq!(format!("{:016x}", rng.next_u64()), end);
            assert!(fields.next().is_none());
        }
        assert_eq!(count, 13);
    }
    #[test]
    fn nether_soul_fire_composition_matches_native_placed_feature() {
        use morecore_types::{ChunkPos, Dimension};
        let mut chunks = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new((i % 3) as i32 - 2, (i / 3) as i32),
                0,
                128,
                0,
                Dimension::Nether,
            )
        });
        for chunk in &mut chunks {
            let pos = chunk.pos();
            for z in 0..16 {
                for x in 0..16 {
                    let pattern = ((pos.x * 16 + x) * 7 + (pos.z * 16 + z) * 11).rem_euclid(6);
                    let floor = if pattern % 2 == 0 {
                        "soul_soil"
                    } else {
                        "soul_sand"
                    };
                    chunk
                        .set_block_deferred_light(x, 44, z, BlockState::default_of(floor).unwrap())
                        .unwrap();
                    if pattern == 4 {
                        chunk
                            .set_block_deferred_light(x, 45, z, BlockState::default_of("cave_air").unwrap())
                            .unwrap();
                    }
                }
            }
        }
        let mut invalid = chunks.clone();
        invalid.swap(0, 1);
        assert!(place_seeded_offline_nether_soul_fire(&mut invalid, 0).is_none());
        assert_eq!(invalid[4].block(-7, 45, 16).block().name, "air");
        let (trace, mut rng) = place_seeded_offline_nether_soul_fire(&mut chunks, 0).unwrap();
        let mut actual = String::new();
        let mut count = 0;
        for visit in trace {
            let [x, y, z] = visit.origin;
            writeln!(actual, "candidate {x} {y} {z}").unwrap();
            let grew = !visit.placements.is_empty();
            for [x, y, z] in visit.placements {
                writeln!(actual, "write {x} {y} {z}").unwrap();
                let i = ((z.div_euclid(16)) * 3 + x.div_euclid(16) + 2) as usize;
                assert_eq!(chunks[i].block(x, y - 1, z).block().name, "soul_soil");
                assert_eq!(
                    chunks[i].block(x, y, z),
                    BlockState::default_of("soul_fire").unwrap()
                );
                count += 1;
            }
            writeln!(actual, "result {grew}").unwrap();
        }
        assert!(count > 0);
        writeln!(actual, "end {:016x}", rng.next_u64()).unwrap();
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-soul-fire-compose-1.21.11.txt")
        );
    }
    #[test]
    fn carved_nether_fire_pair_matches_native_order_and_separate_rng() {
        use crate::worldgen_carver::stage_carved_nether_chunk;
        use morecore_types::ChunkPos;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-natural-fire-pair-1.21.11.txt");
        let mut header = vectors.lines().next().unwrap().split_ascii_whitespace();
        assert_eq!(header.next(), Some("seed"));
        let seed = header.next().unwrap().parse().unwrap();
        let x = header.next().unwrap().parse::<i32>().unwrap();
        let z = header.next().unwrap().parse::<i32>().unwrap();
        let mut chunks = std::array::from_fn(|i| {
            stage_carved_nether_chunk(
                seed,
                ChunkPos::new(x + (i % 3) as i32 - 1, z + (i / 3) as i32 - 1),
            )
            .unwrap()
            .chunk
        });
        for bx in -3_i32..=11 {
            for bz in -253_i32..=-239 {
                let i = ((bz.div_euclid(16) - z + 1) * 3 + bx.div_euclid(16) - x + 1) as usize;
                chunks[i]
                    .set_block_deferred_light(bx, 119, bz, BlockState::default_of("soul_soil").unwrap())
                    .unwrap();
                chunks[i]
                    .set_block_deferred_light(bx, 120, bz, BlockState::AIR)
                    .unwrap();
            }
        }
        let before = chunks.clone();
        chunks.swap(0, 1);
        assert!(place_seeded_offline_nether_fire_pair(&mut chunks, seed).is_none());
        assert_eq!(chunks[0].pos(), before[1].pos());
        assert_eq!(chunks[1].pos(), before[0].pos());
        chunks.swap(0, 1);
        let mut malformed = chunks.clone();
        malformed.swap(0, 1);
        assert!(place_seeded_offline_nether_fire_then_glowstone(&mut malformed, seed).is_none());
        assert_eq!(malformed[0].pos(), before[1].pos());
        assert_eq!(malformed[8].pos(), before[8].pos());
        let mut sequential = chunks.clone();
        place_seeded_offline_nether_fire_pair(&mut sequential, seed).unwrap();
        let expected_glow = place_seeded_offline_nether_glowstone_pair(&mut sequential, seed).unwrap();
        let (result, combined_glow) =
            place_seeded_offline_nether_fire_then_glowstone(&mut chunks, seed).unwrap();
        for (mut actual, mut expected) in combined_glow.into_iter().zip(expected_glow) {
            assert_eq!(actual.random.next_u64(), expected.random.next_u64());
            assert_eq!(actual.invocations.len(), expected.invocations.len());
            for (a, b) in actual.invocations.into_iter().zip(expected.invocations) {
                assert_eq!(
                    (a.origin, a.accepted_biome, a.placements),
                    (b.origin, b.accepted_biome, b.placements)
                );
            }
        }
        for (actual, expected) in chunks.iter().zip(&sequential) {
            let pos = actual.pos();
            for y in 0..128 {
                for z in pos.z * 16..pos.z * 16 + 16 {
                    for x in pos.x * 16..pos.x * 16 + 16 {
                        assert_eq!(actual.block(x, y, z), expected.block(x, y, z));
                    }
                }
            }
        }
        let mut report = format!("seed {seed} {x} {z}\n");
        for (mut run, name, block) in result
            .into_iter()
            .zip([("patch_fire", "fire"), ("patch_soul_fire", "soul_fire")])
            .map(|(run, (name, block))| (run, name, block))
        {
            writeln!(report, "variant {name}").unwrap();
            let attempts = run.invocations.len();
            let mut writes = 0;
            for invocation in run.invocations {
                let [bx, by, bz] = invocation.origin;
                writeln!(report, "origin {bx} {by} {bz} {}", invocation.placements.len()).unwrap();
                for [bx, by, bz] in invocation.placements {
                    let i = ((bz.div_euclid(16) - z + 1) * 3 + bx.div_euclid(16) - x + 1) as usize;
                    assert_eq!(before[i].block(bx, by, bz).block().name, "air");
                    assert_eq!(chunks[i].block(bx, by, bz).block().name, block);
                    writeln!(report, "write {bx} {by} {bz}").unwrap();
                    writes += 1;
                }
            }
            assert!(writes > 0);
            writeln!(report, "end {attempts} {writes} {:016x}", run.random.next_u64()).unwrap();
        }
        assert_eq!(report, vectors);
    }
}

/// Only the three default 1.21.11 configured Nether lava spring rules.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherLavaSpring {
    Open,
    Closed,
    MixedRock,
}

/// An offline spring proposal. The delay records what Java would schedule;
/// this type neither writes a block nor schedules a live tick.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherLavaSpringPlan {
    pub origin: [i32; 3],
    pub lava: BlockState,
    pub lava_tick_delay: u32,
}

/// Check a seven-cell spring candidate. `None` is missing/out-of-scope input;
/// `Some(None)` is a fully determined native refusal. No RNG is consumed.
pub fn plan_nether_lava_spring(
    origin: [i32; 3],
    variant: NetherLavaSpring,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Option<NetherLavaSpringPlan>> {
    let [x, y, z] = origin;
    if !(1..=126).contains(&y) {
        return None;
    }
    let rock = |state: BlockState| {
        let name = state.block().name;
        name == "netherrack"
            || (variant == NetherLavaSpring::MixedRock
                && matches!(name, "soul_sand" | "gravel" | "magma_block" | "blackstone"))
    };
    // A known-invalid prerequisite determines refusal independently of
    // missing lateral terrain. Keep geometry admission ahead of observations.
    let [west, east, north, south] = [
        [x.checked_sub(1)?, y, z],
        [x.checked_add(1)?, y, z],
        [x, y, z.checked_sub(1)?],
        [x, y, z.checked_add(1)?],
    ];
    if !rock(read([x, y + 1, z])?) {
        return Some(None);
    }
    let below = read([x, y - 1, z])?;
    if variant == NetherLavaSpring::MixedRock && !rock(below) {
        return Some(None);
    }
    let center = read(origin)?;
    if !center.is_air() && !rock(center) {
        return Some(None);
    }
    let (need_rock, need_air) = if variant == NetherLavaSpring::Closed {
        (5, 0)
    } else {
        (4, 1)
    };
    let (mut rocks, mut air, mut unknown) = (0, 0, 0);
    for state in std::iter::once(Some(below)).chain([west, east, north, south].into_iter().map(read)) {
        match state {
            Some(state) if rock(state) => rocks += 1,
            Some(state) if state.is_air() => air += 1,
            Some(_) => return Some(None),
            None => unknown += 1,
        }
        if rocks > need_rock || air > need_air {
            return Some(None);
        }
    }
    if unknown != 0 {
        return None;
    }
    Some(Some(NetherLavaSpringPlan {
        origin,
        lava: BlockState::parse("lava[level=0]")?,
        lava_tick_delay: 0,
    }))
}

/// Default Java 1.21.11 BiomeFilter membership for canonical Nether biomes.
pub fn default_nether_lava_spring_biome(variant: NetherLavaSpringPlacement, biome: &str) -> Option<bool> {
    let basalt = match biome.strip_prefix("minecraft:").unwrap_or(biome) {
        "basalt_deltas" => true,
        "nether_wastes" | "warped_forest" | "soul_sand_valley" | "crimson_forest" => false,
        _ => return None,
    };
    Some(
        basalt
            == matches!(
                variant,
                NetherLavaSpringPlacement::Delta | NetherLavaSpringPlacement::ClosedDouble
            ),
    )
}

/// One ordered outer invocation and its configured placement, if any.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherLavaSpringInvocation {
    pub origin: [i32; 3],
    pub biome_accepted: bool,
    pub intent: Option<NetherLavaSpringPlan>,
}

/// Compose one placed spring feature over a caller-owned offline snapshot. Earlier
/// successful placements overlay the reader during this run. No blocks are committed
/// and no fluid ticks are scheduled. Unsupported or incomplete data returns no trace.
pub fn plan_seeded_offline_nether_lava_spring<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    variant: NetherLavaSpringPlacement,
    mut biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<(Vec<NetherLavaSpringInvocation>, DecorationRandom)> {
    let configured = match variant {
        NetherLavaSpringPlacement::Delta => NetherLavaSpring::MixedRock,
        NetherLavaSpringPlacement::Open => NetherLavaSpring::Open,
        NetherLavaSpringPlacement::Closed | NetherLavaSpringPlacement::ClosedDouble => {
            NetherLavaSpring::Closed
        }
    };
    let mut placed = std::collections::HashMap::new();
    let mut trace = Some(Vec::new());
    let (_, random) = seeded_nether_lava_spring_origins(seed, chunk, variant, |origin, _| {
        let Some(mut visits) = trace.take() else {
            return;
        };
        let mut report = || {
            let biome_accepted = default_nether_lava_spring_biome(variant, biome(origin)?)?;
            let intent = if biome_accepted {
                plan_nether_lava_spring(origin, configured, |at| {
                    placed.get(&at).copied().or_else(|| read(at))
                })?
            } else {
                None
            };
            Some(NetherLavaSpringInvocation {
                origin,
                biome_accepted,
                intent,
            })
        };
        if let Some(invocation) = report() {
            if let Some(intent) = invocation.intent {
                placed.insert(intent.origin, intent.lava);
            }
            visits.push(invocation);
            trace = Some(visits);
        }
    })?;
    Some((trace?, random))
}

#[cfg(test)]
mod spring_compose_tests {
    use super::*;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn seeded_nether_lava_springs_match_native_biome_writes_and_tick_intent() {
        let names = [
            "nether_wastes",
            "warped_forest",
            "soul_sand_valley",
            "basalt_deltas",
            "crimson_forest",
        ];
        let rock = BlockState::default_of("netherrack").unwrap();
        let cave = BlockState::default_of("cave_air").unwrap();
        let read = |[x, y, z]: [i32; 3]| {
            Some(match (x * 17 + y * 71 + z * 29).rem_euclid(19) {
                2 => cave,
                7 => BlockState::AIR,
                _ => rock,
            })
        };
        let biome = |[x, y, z]: [i32; 3]| Some(names[(x + y + z).rem_euclid(5) as usize]);
        let chunk = ChunkPos::new(-1, 1);
        let mut actual = String::new();
        let mut rejected = 0;
        for (variant, name, writes_expected) in [
            (NetherLavaSpringPlacement::Delta, "spring_delta", 2),
            (NetherLavaSpringPlacement::Open, "spring_open", 4),
            (NetherLavaSpringPlacement::ClosedDouble, "spring_closed_double", 5),
            (NetherLavaSpringPlacement::Closed, "spring_closed", 6),
        ] {
            write!(actual, "feature {name} {}", variant.placement().0).unwrap();
            for member in names {
                write!(
                    actual,
                    " {}",
                    default_nether_lava_spring_biome(variant, member).unwrap()
                )
                .unwrap();
            }
            writeln!(actual).unwrap();
            let (trace, mut random) =
                plan_seeded_offline_nether_lava_spring(0, chunk, variant, biome, read).unwrap();
            let mut writes = 0;
            rejected += trace.iter().filter(|entry| !entry.biome_accepted).count();
            for entry in trace {
                let [x, y, z] = entry.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if entry.biome_accepted {
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                if let Some(intent) = entry.intent {
                    writes += 1;
                    assert_eq!(intent.origin, entry.origin);
                    assert_eq!(intent.lava, BlockState::parse("lava[level=0]").unwrap());
                    assert_eq!(intent.lava_tick_delay, 0);
                    writeln!(actual, "write {x} {y} {z}\ntick {x} {y} {z}").unwrap();
                }
            }
            assert_eq!(writes, writes_expected);
            writeln!(actual, "end true {writes} {:016x}", random.next_u64()).unwrap();
        }
        assert!(rejected > 0);
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-lava-spring-compose-1.21.11.txt")
        );
        assert!(
            plan_seeded_offline_nether_lava_spring(
                0,
                chunk,
                NetherLavaSpringPlacement::Open,
                |_| Some("unknown"),
                |_| panic!("unexpected block read")
            )
            .is_none()
        );
        assert!(
            plan_seeded_offline_nether_lava_spring(0, chunk, NetherLavaSpringPlacement::Open, biome, |_| {
                None
            })
            .is_none()
        );
    }
}

#[cfg(test)]
mod spring_tests {
    use super::*;

    #[test]
    fn known_invalid_spring_prerequisites_do_not_require_lateral_terrain() {
        let origin = [-16, 40, 15];
        let roof = [-16, 41, 15];
        let below = [-16, 39, 15];
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::default_of("lava").unwrap();
        for (variant, changed) in [
            (NetherLavaSpring::Open, roof),
            (NetherLavaSpring::Closed, origin),
            (NetherLavaSpring::MixedRock, below),
        ] {
            let actual = plan_nether_lava_spring(origin, variant, |at| {
                assert!([origin, roof, below].contains(&at));
                Some(if at == changed { lava } else { rock })
            });
            assert_eq!(actual, Some(None));
        }
        let unknown = plan_nether_lava_spring(origin, NetherLavaSpring::Open, |at| {
            [origin, roof, below].contains(&at).then_some(rock)
        });
        assert_eq!(unknown, None);
    }

    #[test]
    fn known_lateral_spring_refusals_survive_missing_terrain() {
        let origin = [-16, 40, 15];
        let west = [-17, 40, 15];
        let east = [-15, 40, 15];
        let north = [-16, 40, 14];
        let south = [-16, 40, 16];
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::default_of("lava").unwrap();
        let air = BlockState::default_of("air").unwrap();

        for (variant, east_state, north_state, expected) in [
            (NetherLavaSpring::Open, lava, rock, Some(None)),
            (NetherLavaSpring::Open, air, air, Some(None)),
            (NetherLavaSpring::Closed, air, rock, Some(None)),
            (NetherLavaSpring::Open, air, rock, None),
        ] {
            let actual = plan_nether_lava_spring(origin, variant, |at| {
                if at == west {
                    None
                } else if at == east {
                    Some(east_state)
                } else if at == north {
                    Some(north_state)
                } else {
                    assert!(at != south || expected.is_none());
                    Some(rock)
                }
            });
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn configured_nether_lava_springs_match_native_blocks_and_tick_intent() {
        let origin = [-16, 40, 15];
        let positions = [
            origin,
            [-16, 41, 15],
            [-16, 39, 15],
            [-17, 40, 15],
            [-15, 40, 15],
            [-16, 40, 14],
            [-16, 40, 16],
        ];
        let states = [
            "netherrack",
            "air",
            "cave_air",
            "soul_sand",
            "gravel",
            "magma_block",
            "blackstone",
            "basalt",
            "lava",
        ]
        .map(|name| BlockState::default_of(name).unwrap());
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-lava-spring-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 42);
        let mut accepted = 0;
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            let kind = match fields.next() {
                Some("spring_nether_open") => NetherLavaSpring::Open,
                Some("spring_nether_closed") => NetherLavaSpring::Closed,
                Some("spring_lava_nether") => NetherLavaSpring::MixedRock,
                _ => panic!("spring kind"),
            };
            let mut materials = fields
                .next()
                .unwrap()
                .bytes()
                .map(|b| states[usize::from(b - b'0')]);
            let cells: [_; 7] = std::array::from_fn(|_| materials.next().unwrap());
            let expected = fields.next().unwrap().parse::<bool>().unwrap();
            let result = plan_nether_lava_spring(origin, kind, |p| {
                positions.iter().position(|&at| at == p).map(|i| cells[i])
            })
            .unwrap();
            assert_eq!(result.is_some(), expected, "{row}");
            if let Some(plan) = result {
                accepted += 1;
                assert_eq!(fields.next(), Some("lava:0"));
                assert_eq!(fields.next(), Some("lava_tick:0"));
                assert_eq!(plan.origin, origin);
                assert_eq!(plan.lava, BlockState::parse("lava[level=0]").unwrap());
                assert_eq!(plan.lava_tick_delay, 0);
            }
            assert!(fields.next().is_none());
        }
        assert_eq!(accepted, 11);
        assert!(
            plan_nether_lava_spring(origin, NetherLavaSpring::Open, |p| (p != positions[6])
                .then_some(states[0]))
            .is_none()
        );
    }
}
