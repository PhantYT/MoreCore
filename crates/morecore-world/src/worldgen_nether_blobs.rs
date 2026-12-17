//! Offline Java 1.21.11 configured netherrack replacement blobs.
use morecore_data::BlockState;

use crate::worldgen_random::{DecorationRandom, LegacyRandom};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherReplacementBlob {
    Basalt,
    Blackstone,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetherReplacementBlobPlan {
    pub replacement: BlockState,
    pub writes: Vec<[i32; 3]>,
}

/// Plan one default netherrack replacement blob (build Y 0..255). Missing
/// data returns no plan and leaves RNG unchanged. No writes are made; outer
/// placement modifiers and decoration order are separate.
pub fn plan_nether_replacement_blob(
    [x, y, z]: [i32; 3],
    kind: NetherReplacementBlob,
    random: &mut LegacyRandom,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<NetherReplacementBlobPlan> {
    plan_blob(
        [x, y, z],
        kind,
        random,
        writable,
        read,
        LegacyRandom::next_bounded,
    )
}

fn plan_blob<R: Clone>(
    [x, y, z]: [i32; 3],
    kind: NetherReplacementBlob,
    random: &mut R,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
    draw: impl Fn(&mut R, i32) -> Option<i32>,
) -> Option<NetherReplacementBlobPlan> {
    let replacement = match kind {
        NetherReplacementBlob::Basalt => BlockState::parse("basalt[axis=y]")?,
        NetherReplacementBlob::Blackstone => BlockState::default_of("blackstone")?,
    };
    let mut plan = NetherReplacementBlobPlan {
        replacement,
        writes: Vec::new(),
    };
    for coord in [x, z] {
        coord.checked_sub(7)?;
        coord.checked_add(7)?;
    }
    if !writable([x, y, z])? {
        return Some(plan);
    }
    let mut target_y = y.clamp(1, 255);
    while target_y > 1 {
        if read([x, target_y, z])?.block().name == "netherrack" {
            break;
        }
        target_y -= 1;
    }
    if target_y <= 1 {
        return Some(plan);
    }
    let mut rng = random.clone();
    let rx = 3 + draw(&mut rng, 5)?;
    let ry = 3 + draw(&mut rng, 5)?;
    let rz = 3 + draw(&mut rng, 5)?;
    // Native withinManhattan enumerates depth, ascending X, ascending Y;
    // positive Z is emitted before the negative mirror.
    for depth in 0..=rx.max(ry).max(rz) {
        let reach_x = rx.min(depth);
        for dx in -reach_x..=reach_x {
            let reach_y = ry.min(depth - dx.abs());
            for dy in -reach_y..=reach_y {
                let dz = depth - dx.abs() - dy.abs();
                if dz > rz {
                    continue;
                }
                let yy = target_y + dy;
                for zz in [z + dz, z - dz].into_iter().take(if dz == 0 { 1 } else { 2 }) {
                    let at = [x + dx, yy, zz];
                    if read(at)?.block().name == "netherrack" {
                        plan.writes.push(at);
                    }
                }
            }
        }
    }
    *random = rng;
    Some(plan)
}

#[derive(Clone, Debug)]
pub struct NetherPlacedBlobAttempt {
    pub origin: [i32; 3],
    pub biome_accepted: bool,
    pub writes: Vec<[i32; 3]>,
}

#[derive(Clone, Debug)]
pub struct NetherPlacedBlobRun {
    pub kind: NetherReplacementBlob,
    pub attempts: Vec<NetherPlacedBlobAttempt>,
    pub random: DecorationRandom,
}

/// Preview the two early stage-7 blobs, basalt (0) then blackstone (1). Both
/// are native Basalt Deltas features. Each has a separate RNG, but sees the
/// earlier replacement intents via a shared overlay; the source is borrowed.
pub fn preview_carved_nether_replacement_blobs(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<[NetherPlacedBlobRun; 2]> {
    preview_carved_nether_replacement_blobs_with_overlay(chunks, seed, std::collections::HashMap::new())
}

// Earlier stage writes have already been checked against the snapshot extent.
// Blob placement does not query heightmaps, so only resulting block states matter.
pub(crate) fn preview_carved_nether_replacement_blobs_with_overlay(
    chunks: &[crate::Chunk; 9],
    seed: i64,
    mut previous: std::collections::HashMap<[i32; 3], BlockState>,
) -> Option<[NetherPlacedBlobRun; 2]> {
    use crate::{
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
    let zoom = biome_zoom_seed(seed);
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    let mut run = |kind, index, count| {
        let (_, mut random) = DecorationRandom::feature(seed, x, z, index, 7);
        let mut attempts = Vec::new();
        for _ in 0..count {
            let px = x + random.next_bounded(16)?;
            let pz = z + random.next_bounded(16)?;
            let py = random.next_bounded(128)?;
            let origin = [px, py, pz];
            let biome = nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?)?;
            let biome_accepted = biome.strip_prefix("minecraft:").unwrap_or(biome) == "basalt_deltas";
            let writes = if biome_accepted {
                let plan = plan_blob(
                    origin,
                    kind,
                    &mut random,
                    |_| Some(true),
                    |pos @ [x, y, z]| {
                        if let Some(state) = previous.get(&pos) {
                            Some(*state)
                        } else {
                            Some(at(x, z)?.block(x, y, z))
                        }
                    },
                    DecorationRandom::next_bounded,
                )?;
                previous.extend(plan.writes.iter().copied().map(|pos| (pos, plan.replacement)));
                plan.writes
            } else {
                Vec::new()
            };
            attempts.push(NetherPlacedBlobAttempt {
                origin,
                biome_accepted,
                writes,
            });
        }
        Some(NetherPlacedBlobRun {
            kind,
            attempts,
            random,
        })
    };
    Some([
        run(NetherReplacementBlob::Basalt, 0, 75)?,
        run(NetherReplacementBlob::Blackstone, 1, 25)?,
    ])
}

#[cfg(test)]
mod placed_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::{collections::HashSet, fmt::Write};

    #[test]
    fn natural_placed_replacement_blobs_match_java_order_biomes_and_write_digest() {
        let chunks: [_; 9] = std::array::from_fn(|i| {
            let pos = ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let mut actual = String::from("seed 0 0 -16\n");
        let mut applied = HashSet::new();
        let runs = preview_carved_nether_replacement_blobs(&chunks, 0).unwrap();
        let mut seam = 0;
        for mut run in runs {
            let name = match run.kind {
                NetherReplacementBlob::Basalt => "basalt_blobs",
                NetherReplacementBlob::Blackstone => "blackstone_blobs",
            };
            writeln!(actual, "variant {name}").unwrap();
            let (mut accepted, mut writes) = (0, 0);
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            let count = run.attempts.len();
            for attempt in run.attempts {
                let [x, y, z] = attempt.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if attempt.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for pos @ [x, y, z] in attempt.writes {
                    let dx = x.div_euclid(16) + 1;
                    let dz = z.div_euclid(16) + 17;
                    let slot = (dz * 3 + dx) as usize;
                    assert_eq!(chunks[slot].block(x, y, z).block().name, "netherrack");
                    assert!(applied.insert(pos));
                    seam += usize::from(slot != 4);
                    writes += 1;
                    for word in [2, x, y, z] {
                        hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                    }
                }
            }
            assert!(accepted > 0 && accepted < count && writes > 0);
            writeln!(
                actual,
                "end {} {count} {accepted} {writes} {hash:016x} {:016x}",
                writes > 0,
                run.random.next_u64()
            )
            .unwrap();
        }
        assert!(seam > 0);
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-placed-replace-blobs-1.21.11.txt")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::collections::{HashMap, VecDeque};

    #[test]
    fn natural_configured_replacement_blobs_match_java_descent_and_manhattan_order() {
        let native = include_str!("../../../tools/datagen/worldgen-nether-natural-replace-blobs-1.21.11.txt");
        let mut lines: VecDeque<_> = native.lines().collect();
        assert_eq!(lines.pop_front(), Some("seed 0 0 -16"));
        let chunks: [_; 9] = std::array::from_fn(|i| {
            let pos = ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17);
            stage_carved_nether_chunk(0, pos).unwrap().chunk
        });
        let mut overlay = HashMap::new();
        let mut counts = Vec::new();
        let mut seam = false;
        while let Some(header) = lines.pop_front() {
            let mut fields = header.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("case"));
            let kind = match fields.next() {
                Some("basalt_blobs") => NetherReplacementBlob::Basalt,
                Some("blackstone_blobs") => NetherReplacementBlob::Blackstone,
                _ => panic!("blob kind"),
            };
            let seed = fields.next().unwrap().parse().unwrap();
            let origin = std::array::from_fn(|_| fields.next().unwrap().parse::<i32>().unwrap());
            let mut reads = Vec::new();
            let mut rng = LegacyRandom::from_seed(seed);
            let plan = plan_nether_replacement_blob(
                origin,
                kind,
                &mut rng,
                |_| Some(true),
                |at @ [x, y, z]| {
                    reads.push(at);
                    let dx = x.div_euclid(16) + 1;
                    let dz = z.div_euclid(16) + 17;
                    let source = &chunks[(dz * 3 + dx) as usize];
                    Some(overlay.get(&at).copied().unwrap_or_else(|| source.block(x, y, z)))
                },
            )
            .unwrap();
            let mut expected_reads = Vec::new();
            let mut expected_writes = Vec::new();
            let end = loop {
                let line = lines.pop_front().unwrap();
                let mut words = line.split_ascii_whitespace();
                let label = words.next().unwrap();
                if label == "end" {
                    break line;
                }
                let pos = std::array::from_fn(|_| words.next().unwrap().parse::<i32>().unwrap());
                match label {
                    "read" => expected_reads.push(pos),
                    "write" => expected_writes.push(pos),
                    _ => panic!("unexpected witness entry"),
                }
            };
            assert_eq!(reads, expected_reads, "{header}");
            assert_eq!(plan.writes, expected_writes, "{header}");
            if !reads.is_empty() {
                assert!(reads[1][1] < origin[1]);
            }
            assert_eq!(
                end,
                format!("end {} {:016x}", !plan.writes.is_empty(), rng.next_u64())
            );
            let expected = match kind {
                NetherReplacementBlob::Basalt => "basalt[axis=y]",
                NetherReplacementBlob::Blackstone => "blackstone",
            };
            assert_eq!(plan.replacement, BlockState::parse(expected).unwrap());
            counts.push(plan.writes.len());
            for at @ [x, _, z] in plan.writes {
                assert!(overlay.insert(at, plan.replacement).is_none());
                seam |= x.div_euclid(16) != 0 || z.div_euclid(16) != -16;
            }
        }
        assert_eq!(counts, [235, 385, 0]);
        assert!(seam);
    }
}
