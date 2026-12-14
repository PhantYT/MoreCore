//! Start streams for the default Java 1.21.11 Nether cave carver.
//! This is an offline primitive, not the caves' geometry or a write to world data.

use morecore_types::ChunkPos;

use crate::worldgen_random::LegacyRandom;

const SOURCE_RADIUS: i32 = 8;
// All five default Nether biomes have the same sole 1.21.11 carver at index zero.
const NETHER_CAVE_PROBABILITY: f32 = 0.2;

#[derive(Clone, Debug)]
pub struct NetherCaveStart {
    pub source: ChunkPos,
    /// The source's random stream immediately after the successful start test.
    pub random: LegacyRandom,
}

/// Enumerate potential starts in Java's X-outer, Z-inner source order.
/// A start may ultimately carve nothing in the target, even when the source is the target.
/// Returns `None` if the search area does not fit signed chunk coordinates.
pub fn nether_cave_starts(seed: i64, target: ChunkPos) -> Option<Vec<NetherCaveStart>> {
    let x = target.x.checked_sub(SOURCE_RADIUS)?..=target.x.checked_add(SOURCE_RADIUS)?;
    let z = target.z.checked_sub(SOURCE_RADIUS)?..=target.z.checked_add(SOURCE_RADIUS)?;
    // Legacy WorldgenRandom.setLargeFeatureSeed uses two nextLong values, signed Java
    // multiplication with wrapping and XOR. The configured carver's list index is zero.
    let mut parent = LegacyRandom::from_seed(seed);
    let x_scale = parent.next_u64() as i64;
    let z_scale = parent.next_u64() as i64;
    let mut starts = Vec::new();
    for x in x {
        for z in z.clone() {
            let mixed = x_scale.wrapping_mul(i64::from(x)) ^ z_scale.wrapping_mul(i64::from(z)) ^ seed;
            let mut random = LegacyRandom::from_seed(mixed);
            if random.next_f32() <= NETHER_CAVE_PROBABILITY {
                starts.push(NetherCaveStart {
                    source: ChunkPos::new(x, z),
                    random,
                });
            }
        }
    }
    Some(starts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_order_and_post_trigger_state_match_native_nether_carver() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-carver-starts-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            let seed = fields.next().unwrap().parse().unwrap();
            let x = fields.next().unwrap().parse().unwrap();
            let z = fields.next().unwrap().parse().unwrap();
            let n = fields.next().unwrap().parse::<usize>().unwrap();
            let starts = nether_cave_starts(seed, ChunkPos::new(x, z)).unwrap();
            assert_eq!(starts.len(), n);
            assert!((1..289).contains(&n));
            for mut start in starts {
                let source = start.source;
                let first = start.random.next_u64();
                assert_eq!(
                    fields.next().unwrap(),
                    format!("{},{},{first:016x}", source.x, source.z)
                );
            }
            assert!(fields.next().is_none());
        }
        assert!(nether_cave_starts(0, ChunkPos::new(i32::MAX, 0)).is_none());
        assert!(nether_cave_starts(0, ChunkPos::new(0, i32::MIN)).is_none());
    }
}
