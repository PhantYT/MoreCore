//! Offline default Java 1.21.11 configured Basalt Deltas lava and magma patch.

use morecore_data::BlockState;
use std::collections::HashMap;

use crate::worldgen_random::LegacyRandom;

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
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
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
    let mut rng = random.clone();
    let chance = rng.next_f64() < 0.9;
    let (shift_x, shift_z) = if chance {
        (rng.next_bounded(3)?, rng.next_bounded(3)?)
    } else {
        (0, 0)
    };
    let rim = shift_x != 0 && shift_z != 0;
    let rx = 3 + rng.next_bounded(5)?;
    let rz = 3 + rng.next_bounded(5)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worldgen_carver::stage_carved_nether_chunk;
    use morecore_types::ChunkPos;
    use std::collections::VecDeque;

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
