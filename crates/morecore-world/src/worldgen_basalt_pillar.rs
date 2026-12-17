//! Offline default Java 1.21.11 configured basalt pillars.

use morecore_data::BlockState;
use std::collections::HashSet;

use crate::worldgen_random::{DecorationRandom, LegacyRandom};

const FACES: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

/// Plan the configured hanging basalt pillar in the default Nether build range.
/// The snapshot is untouched. Missing input returns no plan and preserves RNG.
/// Repeated native write intents are retained in order.
pub fn plan_nether_basalt_pillar(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    plan_basalt_pillar(origin, random, writable, read, LegacyRandom::next_bounded)
}

fn plan_basalt_pillar<R: Clone>(
    origin @ [x, y, z]: [i32; 3],
    random: &mut R,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    mut snapshot: impl FnMut([i32; 3]) -> Option<BlockState>,
    draw: impl Fn(&mut R, i32) -> Option<i32>,
) -> Option<Vec<[i32; 3]>> {
    if !(0..256).contains(&y) {
        return None;
    }
    for coord in [x, z] {
        coord.checked_sub(3)?;
        coord.checked_add(3)?;
    }
    // Vanilla reads outside build height as air. A bounded snapshot has no
    // such cells, so resolve them here instead of querying its reader.
    let mut read = |pos @ [_, y, _]: [i32; 3]| {
        if (0..256).contains(&y) {
            snapshot(pos)
        } else {
            Some(BlockState::AIR)
        }
    };
    if !writable(origin)? || !read(origin)?.is_air() || read([x, y + 1, z])?.is_air() {
        return Some(Vec::new());
    }
    let mut placed = HashSet::new();
    let mut writes = Vec::new();
    let mut rng = random.clone();
    let mut active = [true; 4];
    let mut yy = y;
    let empty = |pos, placed: &HashSet<[i32; 3]>, read: &mut dyn FnMut([i32; 3]) -> Option<BlockState>| {
        if placed.contains(&pos) {
            Some(false)
        } else {
            Some(read(pos)?.is_air())
        }
    };
    let mut put = |pos, placed: &mut HashSet<[i32; 3]>| {
        placed.insert(pos);
        writes.push(pos);
    };
    while empty([x, yy, z], &placed, &mut read)? {
        if !(0..256).contains(&yy) {
            *random = rng;
            return Some(writes);
        }
        put([x, yy, z], &mut placed);
        for (on, (dx, dz)) in active.iter_mut().zip(FACES) {
            if *on {
                *on = draw(&mut rng, 10)? != 0;
                if *on {
                    put([x + dx, yy, z + dz], &mut placed);
                }
            }
        }
        yy -= 1;
    }
    for (dx, dz) in FACES {
        // Java nextBoolean consumes the same high bit as a power-of-two nextInt(2).
        if draw(&mut rng, 2)? != 0 {
            put([x + dx, yy + 1, z + dz], &mut placed);
        }
    }
    for dx in -3_i32..=3 {
        for dz in -3_i32..=3 {
            if draw(&mut rng, 10)? >= 10 - dx.abs() * dz.abs() {
                continue;
            }
            let mut base_y = yy;
            for _ in 0..3 {
                if !empty([x + dx, base_y - 1, z + dz], &placed, &mut read)? {
                    break;
                }
                base_y -= 1;
            }
            if !empty([x + dx, base_y - 1, z + dz], &placed, &mut read)? {
                put([x + dx, base_y, z + dz], &mut placed);
            }
        }
    }
    *random = rng;
    Some(writes)
}

#[derive(Clone, Debug)]
pub struct NetherPlacedPillarAttempt {
    pub origin: [i32; 3],
    pub biome_accepted: bool,
    pub writes: Vec<[i32; 3]>,
}

/// Default Java 1.21.11 step 2 index 0 basalt pillar placement over borrowed
/// carved Nether terrain. Ten opportunities are sampled lazily; configured
/// writes are visible to later opportunities only through a private overlay.
pub fn preview_carved_nether_basalt_pillar(
    chunks: &[crate::Chunk; 9],
    seed: i64,
) -> Option<(Vec<NetherPlacedPillarAttempt>, DecorationRandom)> {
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
    let base_x = center.x.checked_mul(16)?;
    let base_z = center.z.checked_mul(16)?;
    let zoom = biome_zoom_seed(seed);
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let at = |x: i32, z: i32| {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        ((0..3).contains(&dx) && (0..3).contains(&dz)).then(|| &chunks[(dz * 3 + dx) as usize])
    };
    let basalt = BlockState::parse("basalt[axis=y]")?;
    let (_, mut random) = DecorationRandom::feature(seed, base_x, base_z, 0, 2);
    let mut previous = HashSet::new();
    let mut attempts = Vec::new();
    for _ in 0..10 {
        let x = base_x + random.next_bounded(16)?;
        let z = base_z + random.next_bounded(16)?;
        let y = random.next_bounded(128)?;
        let origin = [x, y, z];
        let name = nether_biome(climate.sample(nearest_biome_quart(zoom, origin))?)?;
        let biome_accepted = name.strip_prefix("minecraft:").unwrap_or(name) == "soul_sand_valley";
        let writes = if biome_accepted {
            plan_basalt_pillar(
                origin,
                &mut random,
                |_| Some(true),
                |pos @ [x, y, z]| {
                    if previous.contains(&pos) {
                        Some(basalt)
                    } else {
                        Some(at(x, z)?.block(x, y, z))
                    }
                },
                DecorationRandom::next_bounded,
            )?
        } else {
            Vec::new()
        };
        previous.extend(writes.iter().copied());
        attempts.push(NetherPlacedPillarAttempt {
            origin,
            biome_accepted,
            writes,
        });
    }
    Some((attempts, random))
}

/// Execute only the default Java 1.21.11 basalt pillar placed feature on
/// caller-owned Nether scratch chunks. The ordered attempts and RNG come from
/// the same preview used by read-only callers. Neither light nor any world file
/// is written; a failed stage leaves all input chunks unchanged.
pub fn place_seeded_offline_nether_basalt_pillar(
    chunks: &mut [crate::Chunk; 9],
    seed: i64,
) -> Option<(Vec<NetherPlacedPillarAttempt>, DecorationRandom)> {
    let (attempts, rng) = preview_carved_nether_basalt_pillar(chunks, seed)?;
    if attempts.iter().all(|attempt| attempt.writes.is_empty()) {
        return Some((attempts, rng));
    }
    let basalt = BlockState::parse("basalt[axis=y]")?;
    let center = chunks[4].pos();
    let mut staged = chunks.clone();
    for [x, y, z] in attempts.iter().flat_map(|attempt| attempt.writes.iter().copied()) {
        let dx = x.div_euclid(16) - center.x + 1;
        let dz = z.div_euclid(16) - center.z + 1;
        if !(0..3).contains(&dx) || !(0..3).contains(&dz) {
            return None;
        }
        staged[(dz * 3 + dx) as usize].set_block_deferred_light(x, y, z, basalt)?;
    }
    *chunks = staged;
    Some((attempts, rng))
}

#[cfg(test)]
mod placed_pillar_tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::fmt::Write;

    #[test]
    fn offline_basalt_pillar_application_matches_native_write_order_and_biome_filter() {
        let evidence = [
            include_str!("../../../tools/datagen/worldgen-nether-placed-basalt-pillar-1.21.11.txt"),
            include_str!("../../../tools/datagen/worldgen-nether-placed-basalt-pillar-rejected-1.21.11.txt"),
        ];
        for (case, expected) in evidence.into_iter().enumerate() {
            let mut input = expected.lines().next().unwrap().split_ascii_whitespace().skip(1);
            let seed = input.next().unwrap().parse().unwrap();
            let x_center = input.next().unwrap().parse::<i32>().unwrap();
            let z_center = input.next().unwrap().parse::<i32>().unwrap();
            let mut chunks = std::array::from_fn(|i| {
                let pos = ChunkPos::new(x_center + (i % 3) as i32 - 1, z_center + (i / 3) as i32 - 1);
                stage_carved_nether_chunk(seed, pos).unwrap().chunk
            });
            let source = chunks.clone();
            let basalt = BlockState::parse("basalt[axis=y]").unwrap();
            let (attempts, mut rng) = place_seeded_offline_nether_basalt_pillar(&mut chunks, seed).unwrap();
            let mut touched = HashSet::new();
            let mut actual = format!("seed {seed} {x_center} {z_center}\n");
            let (mut accepted, mut writes) = (0, 0);
            let count = attempts.len();
            assert_eq!(count, 10);
            for call in attempts {
                let [x, y, z] = call.origin;
                writeln!(actual, "candidate {x} {y} {z}").unwrap();
                if call.biome_accepted {
                    accepted += 1;
                    writeln!(actual, "accepted {x} {y} {z}").unwrap();
                }
                for [x, y, z] in call.writes {
                    writes += 1;
                    touched.insert([x, y, z]);
                    let dx = x.div_euclid(16) - x_center + 1;
                    let dz = z.div_euclid(16) - z_center + 1;
                    assert_eq!(chunks[(dz * 3 + dx) as usize].block(x, y, z), basalt);
                    writeln!(actual, "write {x} {y} {z}").unwrap();
                }
            }
            for (after, before) in chunks.iter().zip(&source) {
                let pos = after.pos();
                for y in 0..128 {
                    for z in pos.z * 16..pos.z * 16 + 16 {
                        for x in pos.x * 16..pos.x * 16 + 16 {
                            if !touched.contains(&[x, y, z]) {
                                assert_eq!(after.block(x, y, z), before.block(x, y, z));
                            }
                        }
                    }
                }
            }
            if case == 0 {
                assert!(writes > 0);
            } else {
                assert_eq!((accepted, writes), (if case == 1 { 0 } else { 10 }, 0));
            }
            writeln!(
                actual,
                "end {} {count} {accepted} {writes} {:016x}",
                writes > 0,
                rng.next_u64()
            )
            .unwrap();
            assert_eq!(actual, expected);
            chunks.swap(0, 1);
            let held_pos = chunks[0].pos();
            assert!(place_seeded_offline_nether_basalt_pillar(&mut chunks, seed).is_none());
            assert_eq!(chunks[0].pos(), held_pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::collections::{HashMap, VecDeque};

    #[test]
    fn bounded_basalt_pillar_does_not_read_or_write_outside_nether_height() {
        let roof = BlockState::default_of("netherrack").unwrap();
        let mut rng = LegacyRandom::from_seed(23);
        let mut unchanged = rng.clone();
        let mut top_reads = Vec::new();
        let top = plan_nether_basalt_pillar(
            [0, 255, 0],
            &mut rng,
            |_| Some(true),
            |pos @ [_, y, _]| {
                assert!((0..256).contains(&y));
                top_reads.push(pos);
                Some(BlockState::AIR)
            },
        )
        .unwrap();
        assert_eq!(top_reads, [[0, 255, 0]]);
        assert!(top.is_empty());
        assert_eq!(rng.next_bounded(17), unchanged.next_bounded(17));

        let bottom = plan_nether_basalt_pillar(
            [0, 0, 0],
            &mut rng,
            |_| Some(true),
            |[_, y, _]| {
                assert!((0..256).contains(&y));
                Some(if y == 1 { roof } else { BlockState::AIR })
            },
        )
        .unwrap();
        assert_eq!(bottom.first(), Some(&[0, 0, 0]));
        assert!(bottom.iter().all(|pos| pos[1] == 0));
    }

    #[test]
    fn natural_configured_basalt_pillar_matches_java_hanging_sides_and_skirt() {
        let native = include_str!("../../../tools/datagen/worldgen-nether-natural-basalt-pillar-1.21.11.txt");
        let mut lines: VecDeque<_> = native.lines().collect();
        assert_eq!(lines.pop_front(), Some("seed 0 0 -16"));
        let chunks: [_; 9] = std::array::from_fn(|i| {
            stage_carved_nether_chunk(0, ChunkPos::new((i % 3) as i32 - 1, (i / 3) as i32 - 17))
                .unwrap()
                .chunk
        });
        let basalt = BlockState::parse("basalt[axis=y]").unwrap();
        let mut overlay = HashMap::new();
        let mut count = 0;
        let mut seam = false;
        while let Some(header) = lines.pop_front() {
            let mut words = header.split_ascii_whitespace();
            assert_eq!(words.next(), Some("case"));
            let seed = words.next().unwrap().parse().unwrap();
            let origin = std::array::from_fn(|_| words.next().unwrap().parse::<i32>().unwrap());
            let mut rng = LegacyRandom::from_seed(seed);
            let mut reads = Vec::new();
            let writes = plan_nether_basalt_pillar(
                origin,
                &mut rng,
                |_| Some(true),
                |at @ [x, y, z]| {
                    let dx = x.div_euclid(16) + 1;
                    let dz = z.div_euclid(16) + 17;
                    let source = &chunks[(dz * 3 + dx) as usize];
                    let state = overlay.get(&at).copied().unwrap_or_else(|| source.block(x, y, z));
                    reads.push((at, state.is_air()));
                    Some(state)
                },
            )
            .unwrap();
            let mut expected_reads = Vec::new();
            let mut expected_writes = Vec::new();
            let end = loop {
                let row = lines.pop_front().unwrap();
                let mut fields = row.split_ascii_whitespace();
                let label = fields.next().unwrap();
                if label == "end" {
                    break row;
                }
                let at = std::array::from_fn(|_| fields.next().unwrap().parse::<i32>().unwrap());
                match label {
                    "read" if !expected_writes.contains(&at) => {
                        expected_reads.push((at, fields.next().unwrap().parse::<bool>().unwrap()))
                    }
                    "read" => (),
                    "write" => expected_writes.push(at),
                    _ => panic!("invalid native evidence"),
                }
            };
            assert_eq!(reads, expected_reads, "{header}");
            assert_eq!(writes, expected_writes, "{header}");
            assert_eq!(end, format!("end {} {:016x}", !writes.is_empty(), rng.next_u64()));
            count += writes.len();
            for at @ [x, _, z] in writes {
                overlay.insert(at, basalt);
                seam |= x.div_euclid(16) != 0 || z.div_euclid(16) != -16;
            }
        }
        assert!(count > 20 && seam);
    }
}
