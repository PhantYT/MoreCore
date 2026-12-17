//! Bounded default Java 1.21.11 ancient debris scattered-ore planning.
//! This feature does not use the vein/heightmap kernel.

use morecore_data::BlockState;

use crate::worldgen_random::{DecorationRandom, LegacyRandom};

const NEIGHBORS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];
const BASE_STONE_NETHER: [&str; 3] = ["basalt", "blackstone", "netherrack"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherAncientDebris {
    Large,
    Small,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetherAncientDebrisPlan {
    /// Native configured return value, true even with zero actual changes
    /// after a successful origin write gate.
    pub accepted: bool,
    pub writes: Vec<[i32; 3]>,
    pub attempts: i32,
    pub air_rejections: usize,
}

/// Plan one configured debris invocation for a bounded [0,128) Nether reader.
/// Any missing read aborts the whole operation and leaves the caller's RNG
/// unchanged. The returned coordinates would become ancient debris; nothing is
/// written and no biome filtering or outer scheduling is performed.
pub fn plan_nether_ancient_debris(
    origin: [i32; 3],
    variant: NetherAncientDebris,
    random: &mut LegacyRandom,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<NetherAncientDebrisPlan> {
    plan_debris(
        origin,
        variant,
        random,
        writable,
        read,
        (LegacyRandom::next_bounded, LegacyRandom::next_f32),
    )
}

type DebrisDraws<R> = (fn(&mut R, i32) -> Option<i32>, fn(&mut R) -> f32);

fn plan_debris<R: Clone>(
    origin: [i32; 3],
    variant: NetherAncientDebris,
    random: &mut R,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
    draws: DebrisDraws<R>,
) -> Option<NetherAncientDebrisPlan> {
    if !(3..=124).contains(&origin[1]) {
        return None;
    }
    for value in [origin[0], origin[2]] {
        value.checked_sub(3)?;
        value.checked_add(3)?;
    }
    let accepted = writable(origin)?;
    let mut writes = Vec::new();
    if !accepted {
        return Some(NetherAncientDebrisPlan {
            accepted,
            writes,
            attempts: 0,
            air_rejections: 0,
        });
    }
    let size = match variant {
        NetherAncientDebris::Large => 3,
        NetherAncientDebris::Small => 2,
    };
    let mut rng = random.clone();
    let attempts = (draws.0)(&mut rng, size + 1)?;
    let mut air_rejections = 0;
    'candidate: for i in 0..attempts {
        let at = origin.map(|coord| {
            let step = ((draws.1)(&mut rng) - (draws.1)(&mut rng)) * i as f32;
            // Java Math.round(float) is floor of the exact float plus 0.5.
            coord + (f64::from(step) + 0.5).floor() as i32
        });
        if writes.contains(&at) || !BASE_STONE_NETHER.contains(&read(at)?.block().name) {
            continue;
        }
        // A discard chance of exactly 1.0 does not draw random bits. Native
        // checks faces only, in Direction.values() order, and stops at first air.
        for [dx, dy, dz] in NEIGHBORS {
            let [x, y, z] = at;
            let near = [x + dx, y + dy, z + dz];
            if !writes.contains(&near) && read(near)?.is_air() {
                air_rejections += 1;
                continue 'candidate;
            }
        }
        writes.push(at);
    }
    *random = rng;
    Some(NetherAncientDebrisPlan {
        accepted,
        writes,
        attempts,
        air_rejections,
    })
}

/// One vanilla placed variant has one outer candidate; its configured scattered
/// feature can attempt multiple offsets, including when the origin is exposed.
#[derive(Clone, Debug)]
pub struct NetherPlacedDebrisRun {
    pub variant: NetherAncientDebris,
    pub origin: [i32; 3],
    pub plan: NetherAncientDebrisPlan,
    pub random: DecorationRandom,
}

/// Preview the two default placed variants in relative order 21 then 22 of
/// step 7, with separate feature seeds and a shared in-memory block overlay.
pub fn plan_seeded_offline_nether_debris_pair<'a>(
    seed: i64,
    chunk: morecore_types::ChunkPos,
    mut biome: impl FnMut([i32; 3]) -> Option<&'a str>,
    mut writable: impl FnMut([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<[NetherPlacedDebrisRun; 2]> {
    let x = chunk.x.checked_mul(16)?;
    let z = chunk.z.checked_mul(16)?;
    x.checked_add(15)?;
    z.checked_add(15)?;
    let debris = BlockState::default_of("ancient_debris")?;
    let mut previous = Vec::new();
    let mut run = |variant, index| {
        let (_, mut rng) = DecorationRandom::feature(seed, x, z, index, 7);
        let px = x + rng.next_bounded(16)?;
        let pz = z + rng.next_bounded(16)?;
        let y = match variant {
            // Trapezoid with plateau zero, absolute anchors [8,24].
            NetherAncientDebris::Large => 8 + rng.next_bounded(9)? + rng.next_bounded(9)?,
            // Uniform between 8 above the bottom and 8 below generation depth 128.
            NetherAncientDebris::Small => 8 + rng.next_bounded(112)?,
        };
        let origin = [px, y, pz];
        let name = biome(origin)?;
        // Both actual PlacedFeatures belong to all five default Nether biomes.
        if !matches!(
            name.strip_prefix("minecraft:").unwrap_or(name),
            "basalt_deltas" | "crimson_forest" | "nether_wastes" | "soul_sand_valley" | "warped_forest"
        ) {
            return None;
        }
        let plan = plan_debris(
            origin,
            variant,
            &mut rng,
            &mut writable,
            |at| {
                if previous.contains(&at) {
                    Some(debris)
                } else {
                    read(at)
                }
            },
            (DecorationRandom::next_bounded, DecorationRandom::next_f32),
        )?;
        previous.extend(plan.writes.iter().copied());
        Some(NetherPlacedDebrisRun {
            variant,
            origin,
            plan,
            random: rng,
        })
    };
    Some([
        run(NetherAncientDebris::Large, 21)?,
        run(NetherAncientDebris::Small, 22)?,
    ])
}

/// Preview debris on a borrowed carved Nether neighborhood. No block writes,
/// complete decoration, saves or runtime activation are performed.
pub fn preview_carved_nether_debris_pair(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<[NetherPlacedDebrisRun; 2]> {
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
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let zoom = biome_zoom_seed(seed);
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    plan_seeded_offline_nether_debris_pair(
        seed,
        center,
        |origin| nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?),
        |[x, y, z]| at(x, z).map(|_| (0..128).contains(&y)),
        |[x, y, z]| Some(at(x, z)?.block(x, y, z)),
    )
}

/// Execute the default large-then-small debris sequence on owned carved
/// Nether scratch terrain. Stages share the native-matched preview; only chunks
/// with writes are cloned, and both variants commit together. No light, live
/// terrain, or files are updated.
pub fn place_seeded_offline_nether_debris_pair(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<[NetherPlacedDebrisRun; 2]> {
    let report = preview_carved_nether_debris_pair(chunks, seed)?;
    let center = chunks[4].pos();
    let state = BlockState::default_of("ancient_debris")?;
    let mut staged: [Option<crate::Chunk>; 9] = std::array::from_fn(|_| None);
    for [x, y, z] in report.iter().flat_map(|run| run.plan.writes.iter().copied()) {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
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
    Some(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[test]
    fn configured_ancient_debris_matches_native_scatter_and_air_exposure() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-ancient-debris-1.21.11.txt");
        let mut lines: VecDeque<_> = vectors.lines().collect();
        let tag = BASE_STONE_NETHER
            .map(|name| format!("minecraft:{name}"))
            .join(" ");
        assert_eq!(lines.pop_front().unwrap(), format!("tag {tag}"));
        let origin = [-16, 21, 15];
        let rock = BlockState::default_of("netherrack").unwrap();
        let mut cases = 0;
        let mut nonempty = [0; 2];
        while let Some(header) = lines.pop_front() {
            let mut fields = header.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("case"));
            let (variant, slot) = match fields.next() {
                Some("large") => (NetherAncientDebris::Large, 0),
                Some("small") => (NetherAncientDebris::Small, 1),
                _ => panic!("debris variant"),
            };
            let seed = fields.next().unwrap().parse().unwrap();
            let mode = fields.next().unwrap().parse::<usize>().unwrap();
            let mut expected_reads = Vec::new();
            let mut expected_writes = Vec::new();
            let end = loop {
                let row = lines.pop_front().unwrap();
                let mut words = row.split_ascii_whitespace();
                let label = words.next().unwrap();
                if label == "end" {
                    break row;
                }
                let at = std::array::from_fn(|_| words.next().unwrap().parse::<i32>().unwrap());
                match label {
                    "read" if !expected_writes.contains(&at) => expected_reads.push(at),
                    "read" => (),
                    "write" => expected_writes.push(at),
                    _ => panic!("unexpected evidence"),
                }
            };
            let mut rng = LegacyRandom::from_seed(seed);
            let mut reads = Vec::new();
            let plan = plan_nether_ancient_debris(
                origin,
                variant,
                &mut rng,
                |at| {
                    assert_eq!(at, origin);
                    Some(mode != 13)
                },
                |at| {
                    let pos = std::array::from_fn(|i| at[i] - origin[i]);
                    reads.push(pos);
                    if (1..=6).contains(&mode) && pos == NEIGHBORS[mode - 1] {
                        return BlockState::default_of(if mode % 2 == 0 { "cave_air" } else { "air" });
                    }
                    match (mode, pos) {
                        (7, [1, 1, 0]) => Some(BlockState::AIR),
                        (8, [0, -1, 0]) => BlockState::default_of("lava"),
                        (9, [0, 0, 0]) => BlockState::default_of("soul_sand"),
                        (10, _) => BlockState::default_of("basalt"),
                        (11, _) => BlockState::default_of("blackstone"),
                        (12, [0, 1, 0]) => BlockState::default_of("void_air"),
                        _ => Some(rock),
                    }
                },
            )
            .unwrap();
            let writes: Vec<_> = plan
                .writes
                .iter()
                .map(|pos| std::array::from_fn(|i| pos[i] - origin[i]))
                .collect();
            assert_eq!(reads, expected_reads, "{header}");
            assert_eq!(writes, expected_writes, "{header}");
            assert_eq!(
                end,
                format!("end {} {} {:016x}", plan.accepted, writes.len(), rng.next_u64()),
                "{header}"
            );
            cases += 1;
            nonempty[slot] += usize::from(!writes.is_empty());
        }
        assert_eq!(cases, 30);
        assert!(nonempty.into_iter().all(|count| count >= 4));
        let mut rng = LegacyRandom::from_seed(7);
        let mut before = rng.clone();
        assert!(
            plan_nether_ancient_debris(
                origin,
                NetherAncientDebris::Large,
                &mut rng,
                |_| Some(true),
                |at| (at == origin).then_some(rock)
            )
            .is_none()
        );
        assert_eq!(rng.next_u64(), before.next_u64());
    }
}
#[cfg(test)]
mod natural_debris_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::{collections::HashSet, fmt::Write};

    #[test]
    fn offline_debris_application_matches_native_carved_terrain_and_exposure() {
        let vectors = [
            include_str!("../../../tools/datagen/worldgen-nether-natural-debris-seam-1.21.11.txt"),
            include_str!("../../../tools/datagen/worldgen-nether-natural-debris-exposure-1.21.11.txt"),
        ];
        let mut seam = false;
        let mut air = 0;
        let mut writes_by_variant = [0; 2];
        for expected in vectors {
            let mut input = expected.lines().next().unwrap().split_ascii_whitespace().skip(1);
            let seed = input.next().unwrap().parse().unwrap();
            let x_center = input.next().unwrap().parse::<i32>().unwrap();
            let z_center = input.next().unwrap().parse::<i32>().unwrap();
            let mut chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(x_center + (i % 3) as i32 - 1, z_center + (i / 3) as i32 - 1);
                stage_carved_nether_chunk(seed, pos).unwrap().chunk
            });
            let source = chunks.clone();
            let runs = place_seeded_offline_nether_debris_pair(&mut chunks, seed).unwrap();
            let debris = BlockState::default_of("ancient_debris").unwrap();
            let mut written = HashSet::new();
            let mut actual = format!("seed {seed} {x_center} {z_center}\n");
            for (slot, mut run) in runs.into_iter().enumerate() {
                let name = match run.variant {
                    NetherAncientDebris::Large => "ore_ancient_debris_large",
                    NetherAncientDebris::Small => "ore_debris_small",
                };
                let [x, y, z] = run.origin;
                writeln!(
                    actual,
                    "variant {name}\ncandidate {x} {y} {z}\naccepted {x} {y} {z}"
                )
                .unwrap();
                for [x, y, z] in run.plan.writes.iter().copied() {
                    let dx = x.div_euclid(16) - x_center;
                    let dz = z.div_euclid(16) - z_center;
                    let at = &source[((dz + 1) * 3 + dx + 1) as usize];
                    assert!(written.insert([x, y, z]));
                    assert!(BASE_STONE_NETHER.contains(&at.block(x, y, z).block().name));
                    seam |= dx != 0 || dz != 0;
                    writeln!(actual, "write {x} {y} {z}").unwrap();
                }
                air += run.plan.air_rejections;
                writes_by_variant[slot] += run.plan.writes.len();
                writeln!(
                    actual,
                    "end {} {} {} {} {:016x}",
                    run.plan.accepted,
                    run.plan.attempts,
                    run.plan.air_rejections,
                    run.plan.writes.len(),
                    run.random.next_u64()
                )
                .unwrap();
            }
            assert_eq!(actual, expected);
            for (after, before) in chunks.iter().zip(&source) {
                let pos = after.pos();
                for y in 0..128 {
                    for z in pos.z * 16..pos.z * 16 + 16 {
                        for x in pos.x * 16..pos.x * 16 + 16 {
                            let state = if written.contains(&[x, y, z]) {
                                debris
                            } else {
                                before.block(x, y, z)
                            };
                            assert_eq!(after.block(x, y, z), state);
                        }
                    }
                }
            }
            chunks.swap(0, 1);
            let held_pos = chunks[0].pos();
            assert!(place_seeded_offline_nether_debris_pair(&mut chunks, seed).is_none());
            assert_eq!(chunks[0].pos(), held_pos);
        }
        assert!(seam && air > 0 && writes_by_variant.into_iter().all(|n| n > 0));
    }
}
