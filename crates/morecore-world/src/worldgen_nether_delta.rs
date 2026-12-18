//! Offline default Java 1.21.11 configured Basalt Deltas lava and magma patch.

use morecore_data::BlockState;
use std::collections::HashMap;

use crate::worldgen_random::{DecorationRandom, LegacyRandom};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherDeltaWrite {
    pub at: [i32; 3],
    pub state: BlockState,
}

const NEIGHBORS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

fn delta_clear(
    at @ [x, y, z]: [i32; 3],
    overlay: &HashMap<[i32; 3], BlockState>,
    read: &mut impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<bool> {
    let mut get = |pos| overlay.get(&pos).copied().or_else(|| read(pos));
    if matches!(
        get(at)?.block().name,
        "lava"
            | "bedrock"
            | "nether_bricks"
            | "nether_brick_fence"
            | "nether_brick_stairs"
            | "nether_wart"
            | "chest"
            | "spawner"
    ) {
        return Some(false);
    }
    for (i, [dx, dy, dz]) in NEIGHBORS.into_iter().enumerate() {
        if get([x + dx, y + dy, z + dz])?.is_air() != (i == 1) {
            return Some(false);
        }
    }
    Some(true)
}

/// Preview a configured delta invocation. Both rim and offset lava inspect
/// prior intents from the same patch. Missing data rolls back the RNG and
/// returns no partial plan. Nothing is written and no lava ticks are scheduled.
pub fn plan_nether_delta(
    [x, y, z]: [i32; 3],
    random: &mut LegacyRandom,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<NetherDeltaWrite>> {
    plan_delta(
        [x, y, z],
        random,
        writable,
        read,
        (LegacyRandom::next_f64, LegacyRandom::next_bounded),
    )
}

type DeltaDraws<R> = (fn(&mut R) -> f64, fn(&mut R, i32) -> Option<i32>);

fn plan_delta<R: Clone>(
    [x, y, z]: [i32; 3],
    random: &mut R,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    mut snapshot: impl FnMut([i32; 3]) -> Option<BlockState>,
    draws: DeltaDraws<R>,
) -> Option<Vec<NetherDeltaWrite>> {
    if !(0..256).contains(&y) {
        return None;
    }
    for coord in [x, z] {
        coord.checked_sub(10)?;
        coord.checked_add(10)?;
    }
    if !writable([x, y, z])? {
        return Some(Vec::new());
    }
    // The build-height predicate bounds writes to this horizontal plane.
    // Vanilla sees virtual air beyond that height; a bounded reader does not
    // have real cells there and must not be asked for them.
    let mut read = |pos: [i32; 3]| {
        if (0..256).contains(&pos[1]) {
            snapshot(pos)
        } else {
            Some(BlockState::AIR)
        }
    };
    let mut rng = random.clone();
    let chance = (draws.0)(&mut rng) < 0.9;
    let (shift_x, shift_z) = if chance {
        ((draws.1)(&mut rng, 3)?, (draws.1)(&mut rng, 3)?)
    } else {
        (0, 0)
    };
    let rim = shift_x != 0 && shift_z != 0;
    let rx = 3 + (draws.1)(&mut rng, 5)?;
    let rz = 3 + (draws.1)(&mut rng, 5)?;
    let magma = BlockState::default_of("magma_block")?;
    let lava = BlockState::parse("lava[level=0]")?;
    let mut overlay = HashMap::new();
    let mut writes = Vec::new();
    for depth in 0..=rx.max(rz) {
        let reach = rx.min(depth);
        for dx in -reach..=reach {
            let dz = depth - dx.abs();
            if dz > rz {
                continue;
            }
            for nz in [z + dz, z - dz].into_iter().take(if dz == 0 { 1 } else { 2 }) {
                let at = [x + dx, y, nz];
                if !delta_clear(at, &overlay, &mut read)? {
                    continue;
                }
                if rim {
                    overlay.insert(at, magma);
                    writes.push(NetherDeltaWrite { at, state: magma });
                }
                let at = [x + dx + shift_x, y, nz + shift_z];
                if delta_clear(at, &overlay, &mut read)? {
                    overlay.insert(at, lava);
                    writes.push(NetherDeltaWrite { at, state: lava });
                }
            }
        }
    }
    *random = rng;
    Some(writes)
}

/// One complete top-down placement search, in native eager iteration order.
#[derive(Clone, Copy, Debug)]
pub struct DeltaLayerSearch {
    pub x: i32,
    pub z: i32,
    pub height: i32,
}

#[derive(Clone, Debug)]
pub struct PlacedDeltaAttempt {
    pub origin: [i32; 3],
    pub biome_accepted: bool,
    pub writes: Vec<NetherDeltaWrite>,
}

#[derive(Clone, Debug)]
pub struct PlacedNetherDeltaPreview {
    pub searches: Vec<DeltaLayerSearch>,
    pub attempts: Vec<PlacedDeltaAttempt>,
    pub random: DecorationRandom,
}

fn empty_for_layer(state: BlockState) -> bool {
    state.is_air() || matches!(state.block().name, "water" | "lava")
}

fn find_layer(
    x: i32,
    height: i32,
    z: i32,
    target: usize,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Option<i32>> {
    if !(0..=128).contains(&height) {
        return None;
    }
    let mut above = read([x, height, z])?;
    let mut layer = 0;
    for y in (1..=height).rev() {
        let below = read([x, y - 1, z])?;
        if empty_for_layer(above) && !empty_for_layer(below) && below.block().name != "bedrock" {
            if layer == target {
                return Some(Some(y));
            }
            layer += 1;
        }
        above = below;
    }
    Some(None)
}

/// Preview the stage-4 index-0 placed delta on borrowed carved terrain. Native
/// CountOnEveryLayer completes all 40 searches per layer (including the first
/// empty layer) before the biome filter or configured feature sees an origin.
pub fn preview_carved_nether_delta(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<PlacedNetherDeltaPreview> {
    use crate::{
        HeightmapKind,
        worldgen_climate::{LegacyNetherClimate, nether_biome},
        worldgen_density::{biome_zoom_seed, nearest_biome_quart},
        worldgen_features::validate_unlit_nether_neighborhood,
    };
    validate_unlit_nether_neighborhood(chunks)?;
    let center = chunks[4].pos();
    if !(-1_874_998..=1_874_998).contains(&center.x) || !(-1_874_998..=1_874_998).contains(&center.z) {
        return None;
    }
    let x = center.x.checked_mul(16)?;
    let z = center.z.checked_mul(16)?;
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    let (_, mut random) = DecorationRandom::feature(seed, x, z, 0, 4);
    let mut searches = Vec::new();
    let mut candidates = Vec::new();
    for layer in 0..=128 {
        let mut found = false;
        for _ in 0..40 {
            let px = x + random.next_bounded(16)?;
            let pz = z + random.next_bounded(16)?;
            let height = chunks[4].height_at(HeightmapKind::MotionBlocking, px, pz);
            searches.push(DeltaLayerSearch { x: px, z: pz, height });
            if let Some(y) = find_layer(px, height, pz, layer, |[x, y, z]| Some(chunks[4].block(x, y, z)))? {
                found = true;
                candidates.push([px, y, pz]);
            }
        }
        if !found {
            break;
        }
    }
    let mut overlay = HashMap::new();
    let mut attempts = Vec::new();
    for origin in candidates {
        let name = nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?)?;
        let biome_accepted = name.strip_prefix("minecraft:").unwrap_or(name) == "basalt_deltas";
        let writes = if biome_accepted {
            let writes = plan_delta(
                origin,
                &mut random,
                |_| Some(true),
                |pos @ [x, y, z]| {
                    if let Some(state) = overlay.get(&pos) {
                        Some(*state)
                    } else {
                        Some(at(x, z)?.block(x, y, z))
                    }
                },
                (DecorationRandom::next_f64, DecorationRandom::next_bounded),
            )?;
            overlay.extend(writes.iter().map(|w| (w.at, w.state)));
            writes
        } else {
            Vec::new()
        };
        attempts.push(PlacedDeltaAttempt {
            origin,
            biome_accepted,
            writes,
        });
    }
    Some(PlacedNetherDeltaPreview {
        searches,
        attempts,
        random,
    })
}

/// Execute only the default Java 1.21.11 placed delta on owned 3×3 Nether
/// scratch terrain. Lava blocks are placed as static source states: no fluids
/// tick, no light is calculated, and no files are changed. A refused write
/// leaves the entire snapshot unchanged.
pub fn place_seeded_offline_nether_delta(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<PlacedNetherDeltaPreview> {
    let report = preview_carved_nether_delta(chunks, seed)?;
    apply_writes_to_owned_snapshot(
        chunks,
        report
            .attempts
            .iter()
            .flat_map(|attempt| attempt.writes.iter().copied()),
    )?;
    Some(report)
}

fn apply_writes_to_owned_snapshot(
    chunks: &mut [crate::Chunk; 9],
    writes: impl IntoIterator<Item = NetherDeltaWrite>,
) -> Option<()> {
    let mut writes = writes.into_iter().peekable();
    if writes.peek().is_none() {
        return Some(());
    }
    let mut staged = chunks.clone();
    apply_writes_to_private_snapshot(&mut staged, writes)?;
    *chunks = staged;
    Some(())
}

fn apply_writes_to_private_snapshot(
    chunks: &mut [crate::Chunk; 9],
    writes: impl IntoIterator<Item = NetherDeltaWrite>,
) -> Option<()> {
    let center = chunks[4].pos();
    for write in writes {
        let [x, y, z] = write.at;
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
            return None;
        }
        chunks[(dz * 3 + dx) as usize].set_block_deferred_light(x, y, z, write.state)?;
    }
    Some(())
}

/// The selected stage-4 delta and stage-7 basalt/blackstone blob traces.
#[derive(Clone, Debug)]
pub struct NetherDeltaThenBlobsPreview {
    pub delta: PlacedNetherDeltaPreview,
    pub blobs: [crate::worldgen_nether_blobs::NetherPlacedBlobRun; 2],
}

/// Preview a selected subsequence of Java 1.21.11 decoration: stage-4 delta
/// first, then stage-7 basalt and blackstone blobs. Earlier lava and magma
/// edits are visible only in a private block overlay; no fluid ticks or source writes.
pub fn preview_carved_nether_delta_then_blobs(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<NetherDeltaThenBlobsPreview> {
    use crate::worldgen_nether_blobs::preview_carved_nether_replacement_blobs_with_overlay;
    let delta = preview_carved_nether_delta(chunks, seed)?;
    let center = chunks[4].pos();
    let mut overlay = HashMap::new();
    for call in &delta.attempts {
        for write in &call.writes {
            let [x, y, z] = write.at;
            let dx = x.div_euclid(16) - center.x + 1;
            let dz = z.div_euclid(16) - center.z + 1;
            if !(0..3).contains(&dx) || !(0..3).contains(&dz) || !(0..128).contains(&y) {
                return None;
            }
            overlay.insert(write.at, write.state);
        }
    }
    let blobs = preview_carved_nether_replacement_blobs_with_overlay(chunks, seed, overlay)?;
    Some(NetherDeltaThenBlobsPreview { delta, blobs })
}

/// Execute the selected delta → basalt blob → blackstone blob sequence on
/// owned Nether scratch terrain. All three stages commit to the caller's
/// snapshot together. Lava remains static; no ticks, lighting, or I/O run.
pub fn place_seeded_offline_nether_delta_then_blobs(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<NetherDeltaThenBlobsPreview> {
    let (staged, report) = stage_seeded_offline_nether_delta_then_blobs(chunks, seed)?;
    *chunks = staged;
    Some(report)
}

/// Build a private image for callers that stage additional decorations before
/// publishing. On failure this image is dropped, leaving the input unchanged.
pub(crate) fn stage_seeded_offline_nether_delta_then_blobs(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<([crate::Chunk; 9], NetherDeltaThenBlobsPreview)> {
    use crate::worldgen_nether_blobs::NetherReplacementBlob;
    let report = preview_carved_nether_delta_then_blobs(chunks, seed)?;
    let basalt = BlockState::parse("basalt[axis=y]")?;
    let blackstone = BlockState::default_of("blackstone")?;
    let delta = report
        .delta
        .attempts
        .iter()
        .flat_map(|attempt| attempt.writes.iter().copied());
    let blobs = report.blobs.iter().flat_map(|run| {
        let state = match run.kind {
            NetherReplacementBlob::Basalt => basalt,
            NetherReplacementBlob::Blackstone => blackstone,
        };
        run.attempts
            .iter()
            .flat_map(|attempt| attempt.writes.iter().copied())
            .map(move |at| NetherDeltaWrite { at, state })
    });
    let mut staged = chunks.clone();
    apply_writes_to_private_snapshot(&mut staged, delta.chain(blobs))?;
    Some((staged, report))
}

#[cfg(test)]
mod delta_blob_tests {
    use super::*;
    use crate::{
        worldgen_carver::stage_carved_nether_chunk,
        worldgen_nether_blobs::{NetherReplacementBlob, preview_carved_nether_replacement_blobs},
    };
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    fn emit_end(
        actual: &mut String,
        count: [usize; 3],
        writes: &[(i32, [i32; 3])],
        mut random: DecorationRandom,
    ) {
        let [searches, candidates, accepted] = count;
        let mut totals = [0; 4];
        let mut seams = 0;
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for &(kind, [x, y, z]) in writes {
            totals[kind as usize] += 1;
            seams += usize::from(x.div_euclid(16) != -1 || z.div_euclid(16) != -16);
            for word in [x, y, z, kind] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            }
        }
        let [magma, lava, basalt, blackstone] = totals;
        writeln!(actual,"end {} {searches} {candidates} {accepted} {magma} {lava} {basalt} {blackstone} {seams} {hash:016x} {:016x}",!writes.is_empty(),random.next_u64()).unwrap();
    }

    #[test]
    fn offline_delta_then_blobs_application_matches_native_cross_stage_order() {
        let mut chunks = std::array::from_fn(|i| {
            stage_carved_nether_chunk(0, ChunkPos::new((i % 3) as i32 - 2, (i / 3) as i32 - 17))
                .unwrap()
                .chunk
        });
        let independent = preview_carved_nether_replacement_blobs(&chunks, 0).unwrap();
        assert_eq!(
            independent.map(|run| run.attempts.iter().map(|call| call.writes.len()).sum::<usize>()),
            [11424, 1703]
        );
        let source = chunks.clone();
        let NetherDeltaThenBlobsPreview { delta, blobs } =
            place_seeded_offline_nether_delta_then_blobs(&mut chunks, 0).unwrap();
        let mut actual = String::from("seed 0 -1 -16\nvariant delta\n");
        let searches = delta.searches.len();
        for scan in delta.searches {
            writeln!(actual, "scan {} {} {}", scan.x, scan.z, scan.height).unwrap();
        }
        let count = delta.attempts.len();
        let mut accepted = 0;
        let mut writes = Vec::new();
        for call in delta.attempts {
            let [x, y, z] = call.origin;
            writeln!(actual, "candidate {x} {y} {z}").unwrap();
            if call.biome_accepted {
                accepted += 1;
                writeln!(actual, "accepted {x} {y} {z}").unwrap();
            }
            writes.extend(
                call.writes
                    .into_iter()
                    .map(|w| (i32::from(w.state.block().name == "lava"), w.at)),
            );
        }
        emit_end(&mut actual, [searches, count, accepted], &writes, delta.random);
        let mut final_states: HashMap<[i32; 3], i32> =
            writes.into_iter().map(|(kind, at)| (at, kind)).collect();
        for (run, expected_writes) in blobs.into_iter().zip([11425, 1686]) {
            let (name, kind) = match run.kind {
                NetherReplacementBlob::Basalt => ("basalt_blobs", 2),
                NetherReplacementBlob::Blackstone => ("blackstone_blobs", 3),
            };
            writeln!(actual, "variant {name}").unwrap();
            let count = run.attempts.len();
            let mut accepted = 0;
            let mut writes = Vec::new();
            for call in run.attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                writes.extend(call.writes.into_iter().map(|pos| (kind, pos)));
            }
            assert_eq!(writes.len(), expected_writes);
            emit_end(&mut actual, [0, count, accepted], &writes, run.random);
            final_states.extend(writes.into_iter().map(|(kind, at)| (at, kind)));
        }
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
                        let expected = final_states
                            .get(&[x, y, z])
                            .map_or_else(|| before.block(x, y, z), |kind| states[*kind as usize]);
                        assert_eq!(after.block(x, y, z), expected);
                    }
                }
            }
        }
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-delta-then-blobs-1.21.11.txt")
        );
    }
}

#[cfg(test)]
mod placed_delta_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn offline_delta_application_matches_java_eager_layers_biomes_and_writes() {
        let cases = [
            (
                -1,
                include_str!("../../../tools/datagen/worldgen-nether-placed-delta-1.21.11.txt"),
            ),
            (
                4,
                include_str!("../../../tools/datagen/worldgen-nether-placed-delta-rejected-1.21.11.txt"),
            ),
        ];
        for (center_x, expected) in cases {
            let mut chunks = std::array::from_fn(|i| {
                stage_carved_nether_chunk(
                    0,
                    ChunkPos::new(center_x + (i % 3) as i32 - 1, (i / 3) as i32 - 17),
                )
                .unwrap()
                .chunk
            });
            let source = chunks.clone();
            let PlacedNetherDeltaPreview {
                searches,
                attempts,
                mut random,
            } = place_seeded_offline_nether_delta(&mut chunks, 0).unwrap();
            let mut actual = format!("seed 0 {center_x} -16\n");
            let search_count = searches.len();
            assert_eq!(search_count % 40, 0);
            for search in searches {
                writeln!(actual, "scan {} {} {}", search.x, search.z, search.height).unwrap();
            }
            let count = attempts.len();
            let (mut accepted, mut magma, mut lava, mut seam) = (0, 0, 0, 0);
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            let mut final_states = HashMap::new();
            for call in attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for w in call.writes {
                    final_states.insert(w.at, w.state);
                    let [x, y, z] = w.at;
                    let is_lava = w.state == BlockState::parse("lava[level=0]").unwrap();
                    if is_lava {
                        lava += 1;
                    } else {
                        assert_eq!(w.state.block().name, "magma_block");
                        magma += 1;
                    }
                    seam += usize::from(x.div_euclid(16) != center_x || z.div_euclid(16) != -16);
                    for word in [x, y, z, i32::from(is_lava)] {
                        hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                    }
                }
            }
            for (after, before) in chunks.iter().zip(&source) {
                let pos = after.pos();
                for y in 0..128 {
                    for z in pos.z * 16..pos.z * 16 + 16 {
                        for x in pos.x * 16..pos.x * 16 + 16 {
                            let expected = final_states
                                .get(&[x, y, z])
                                .copied()
                                .unwrap_or_else(|| before.block(x, y, z));
                            assert_eq!(after.block(x, y, z), expected);
                        }
                    }
                }
            }
            if center_x == -1 {
                assert_eq!(
                    (search_count, count, accepted, magma, lava, seam),
                    (240, 133, 133, 149, 125, 65)
                );
            } else {
                assert!(count > 0);
                assert_eq!((accepted, magma, lava, seam), (0, 0, 0, 0));
            }
            writeln!(
                actual,
                "end {} {search_count} {count} {accepted} {magma} {lava} {seam} {hash:016x} {:016x}",
                magma + lava > 0,
                random.next_u64()
            )
            .unwrap();
            assert_eq!(actual, expected);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::collections::VecDeque;

    #[test]
    fn bounded_delta_resolves_vertical_exterior_without_snapshot_reads() {
        let netherrack = BlockState::default_of("netherrack").unwrap();
        for y in [0, 255] {
            let mut rng = LegacyRandom::from_seed(9);
            let mut reads = 0;
            let writes = plan_nether_delta(
                [0, y, 0],
                &mut rng,
                |_| Some(true),
                |[_, py, _]| {
                    assert!((0..256).contains(&py));
                    reads += 1;
                    Some(netherrack)
                },
            )
            .unwrap();
            assert!(reads > 0);
            assert_eq!(writes.is_empty(), y == 0);
            assert!(writes.iter().all(|write| write.at[1] == y));
        }
    }

    #[test]
    fn natural_configured_delta_matches_native_rim_lava_and_rejection() {
        let native = include_str!("../../../tools/datagen/worldgen-nether-natural-delta-1.21.11.txt");
        let mut lines: VecDeque<_> = native.lines().collect();
        assert_eq!(lines.pop_front(), Some("seed 0 0 -16"));
        let chunks: [_; 9] = std::array::from_fn(|i| {
            stage_carved_nether_chunk(0, ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17))
                .unwrap()
                .chunk
        });
        let mut prior = HashMap::new();
        let mut total = [0; 2];
        while let Some(header) = lines.pop_front() {
            let mut fields = header.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("case"));
            let seed = fields.next().unwrap().parse().unwrap();
            let origin = std::array::from_fn(|_| fields.next().unwrap().parse::<i32>().unwrap());
            let mut reads = Vec::new();
            let mut rng = LegacyRandom::from_seed(seed);
            let writes = plan_nether_delta(
                origin,
                &mut rng,
                |_| Some(true),
                |at @ [x, y, z]| {
                    let dx = x.div_euclid(16) + 1;
                    let dz = z.div_euclid(16) + 17;
                    let source = &chunks[(dz * 3 + dx) as usize];
                    let state = prior.get(&at).copied().unwrap_or_else(|| source.block(x, y, z));
                    reads.push((at, state.block().name, state.is_air()));
                    Some(state)
                },
            )
            .unwrap();
            let mut expected_reads = Vec::new();
            let mut expected_writes = Vec::new();
            let mut written = HashMap::new();
            let end = loop {
                let line = lines.pop_front().unwrap();
                let mut words = line.split_ascii_whitespace();
                let label = words.next().unwrap();
                if label == "end" {
                    break line;
                }
                let pos = std::array::from_fn(|_| words.next().unwrap().parse::<i32>().unwrap());
                let name = words.next().unwrap();
                match label {
                    "read" if !written.contains_key(&pos) => {
                        expected_reads.push((pos, name, words.next().unwrap().parse::<bool>().unwrap()))
                    }
                    "read" => (),
                    "write" => {
                        written.insert(pos, name);
                        expected_writes.push((pos, name));
                    }
                    _ => panic!("unexpected witness entry"),
                }
            };
            assert_eq!(reads, expected_reads, "{header}");
            assert_eq!(
                writes
                    .iter()
                    .map(|w| (w.at, w.state.block().name))
                    .collect::<Vec<_>>(),
                expected_writes,
                "{header}"
            );
            assert_eq!(end, format!("end {} {:016x}", !writes.is_empty(), rng.next_u64()));
            for w in writes {
                if w.state.block().name == "lava" {
                    total[0] += 1;
                } else {
                    total[1] += 1;
                }
                prior.insert(w.at, w.state);
            }
        }
        assert!(total.into_iter().all(|count| count > 0));
    }
}
