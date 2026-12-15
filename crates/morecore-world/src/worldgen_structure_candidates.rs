//! Scoped Java 1.21.11 Nether structure-set placement, not structure generation.

use morecore_types::ChunkPos;

use crate::worldgen_random::LegacyRandom;

const SPACING: i32 = 27;
const SEPARATION: i32 = 4;
const SALT: i64 = 30_084_232;

/// Only the one random-spread candidate of the fortress/bastion set's region.
/// No biome check, weighting choice, world-border admission or start creation.
/// Unrepresentable coordinates return None rather than wrapping at i32 limits.
pub fn nether_complex_candidate(seed: i64, query: ChunkPos) -> Option<ChunkPos> {
    let rx = i64::from(query.x.div_euclid(SPACING));
    let rz = i64::from(query.z.div_euclid(SPACING));
    let seed = seed
        .wrapping_add(rx.wrapping_mul(341_873_128_712))
        .wrapping_add(rz.wrapping_mul(132_897_987_541))
        .wrapping_add(SALT);
    let mut random = LegacyRandom::from_seed(seed);
    let offset = SPACING - SEPARATION;
    let x = rx * i64::from(SPACING) + i64::from(random.next_bounded(offset)?);
    let z = rz * i64::from(SPACING) + i64::from(random.next_bounded(offset)?);
    Some(ChunkPos::new(i32::try_from(x).ok()?, i32::try_from(z).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_nether_complex_candidates_match_region_seed_and_negative_coordinates() {
        let vectors = include_str!("../../../tools/datagen/nether-structure-candidates-1.21.11.txt");
        let mut lines = vectors.lines();
        assert_eq!(lines.next(), Some("spacing=27 separation=4 spread=LINEAR"));
        assert_eq!(lines.next(), Some("minecraft:fortress 2"));
        assert_eq!(lines.next(), Some("minecraft:bastion_remnant 3"));
        assert_eq!(lines.clone().count(), 54);
        for line in lines {
            let [seed, x, z, want_x, want_z]: [i64; 5] = line
                .split(' ')
                .map(|w| w.parse().unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap();
            let query = ChunkPos::new(i32::try_from(x).unwrap(), i32::try_from(z).unwrap());
            let expected = ChunkPos::new(i32::try_from(want_x).unwrap(), i32::try_from(want_z).unwrap());
            assert_eq!(nether_complex_candidate(seed, query), Some(expected), "{line}");
            assert_eq!(nether_complex_candidate(seed, expected), Some(expected));
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let neighbor = ChunkPos::new(expected.x + dx, expected.z + dz);
                assert_ne!(nether_complex_candidate(seed, neighbor), Some(neighbor));
            }
        }
        assert!(
            (0..32).any(|seed| nether_complex_candidate(seed, ChunkPos::new(i32::MAX, i32::MIN)).is_none())
        );
    }
}
