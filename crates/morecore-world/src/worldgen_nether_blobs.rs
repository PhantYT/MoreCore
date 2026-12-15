//! Offline Java 1.21.11 configured netherrack replacement blobs.
use morecore_data::BlockState;

use crate::worldgen_random::LegacyRandom;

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
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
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
    let rx = 3 + rng.next_bounded(5)?;
    let ry = 3 + rng.next_bounded(5)?;
    let rz = 3 + rng.next_bounded(5)?;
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
