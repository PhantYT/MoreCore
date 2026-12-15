//! Offline default Java 1.21.11 configured basalt pillars.

use morecore_data::BlockState;
use std::collections::HashSet;

use crate::worldgen_random::LegacyRandom;

const FACES: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

/// Plan the configured hanging basalt pillar in the default Nether build range.
/// The snapshot is untouched. Missing input returns no plan and preserves RNG.
/// Repeated native write intents are retained in order.
pub fn plan_nether_basalt_pillar(
    origin @ [x, y, z]: [i32; 3],
    random: &mut LegacyRandom,
    writable: impl FnOnce([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    if !(0..256).contains(&y) {
        return None;
    }
    for coord in [x, z] {
        coord.checked_sub(3)?;
        coord.checked_add(3)?;
    }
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
                *on = rng.next_bounded(10)? != 0;
                if *on {
                    put([x + dx, yy, z + dz], &mut placed);
                }
            }
        }
        yy -= 1;
    }
    for (dx, dz) in FACES {
        // Java nextBoolean consumes the same high bit as a power-of-two nextInt(2).
        if rng.next_bounded(2)? != 0 {
            put([x + dx, yy + 1, z + dz], &mut placed);
        }
    }
    for dx in -3_i32..=3 {
        for dz in -3_i32..=3 {
            if rng.next_bounded(10)? >= 10 - dx.abs() * dz.abs() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::collections::{HashMap, VecDeque};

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
