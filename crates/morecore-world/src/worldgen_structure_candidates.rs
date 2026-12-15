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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherComplexStructure {
    Fortress,
    BastionRemnant,
}

impl NetherComplexStructure {
    /// Canonical Java 1.21.11 Nether biome tag membership, not a weighted
    /// draw, biome sampling or structure start. An unknown biome stays unknown.
    pub fn allows_biome(self, name: &str) -> Option<bool> {
        match name {
            "minecraft:basalt_deltas" => Some(self == Self::Fortress),
            "minecraft:crimson_forest"
            | "minecraft:nether_wastes"
            | "minecraft:soul_sand_valley"
            | "minecraft:warped_forest" => Some(true),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_nether_complex_tags_match_direct_fortress_observations() {
        let native = include_str!("../../../tools/datagen/nether-fortress-start-1.21.11.txt");
        let mut lines = native.lines();
        let fortress = lines.next().unwrap().strip_prefix("fortress=").unwrap();
        let bastion = lines.next().unwrap().strip_prefix("bastion_remnant=").unwrap();
        assert_eq!(fortress.split(',').count(), 5);
        assert_eq!(bastion.split(',').count(), 4);
        for biome in fortress.split(',') {
            assert_eq!(NetherComplexStructure::Fortress.allows_biome(biome), Some(true));
            assert_eq!(
                NetherComplexStructure::BastionRemnant.allows_biome(biome),
                Some(bastion.split(',').any(|allowed| allowed == biome))
            );
        }
        assert_eq!(
            NetherComplexStructure::BastionRemnant.allows_biome("minecraft:basalt_deltas"),
            Some(false)
        );
        assert_eq!(NetherComplexStructure::Fortress.allows_biome("unknown"), None);
        assert_eq!(lines.clone().count(), 9);
        let mut basalt_start_seen = false;
        for line in lines {
            let fields = line.split(' ').collect::<Vec<_>>();
            assert_eq!(fields.len(), 13);
            let parse = |at: usize| fields[at].parse::<i32>().unwrap();
            let seed = fields[0].parse().unwrap();
            let query = ChunkPos::new(parse(1), parse(2));
            assert_eq!(
                nether_complex_candidate(seed, query),
                Some(ChunkPos::new(parse(3), parse(4)))
            );
            assert_eq!(
                NetherComplexStructure::Fortress.allows_biome(fields[5]),
                Some(true)
            );
            if fields[5] == "minecraft:basalt_deltas" {
                assert_eq!(
                    NetherComplexStructure::BastionRemnant.allows_biome(fields[5]),
                    Some(false)
                );
                basalt_start_seen = true;
            }
        }
        assert!(basalt_start_seen);
        // Fixture geometry is supplied by Java only; Rust does not place fortress pieces here.
    }

    #[test]
    fn native_bastion_starts_agree_with_candidate_and_biome_gate() {
        let native = include_str!("../../../tools/datagen/nether-bastion-start-1.21.11.txt");
        let mut lines = native.lines();
        assert_eq!(lines.next(), Some("templates=167"));
        assert_eq!(lines.next_back(), Some("valid=14 invalid=1"));
        let mut admitted = 0;
        let mut refused = 0;
        for line in lines {
            let fields = line.split(' ').collect::<Vec<_>>();
            assert!(matches!(fields.len(), 7 | 13));
            let parse = |at: usize| fields[at].parse::<i32>().unwrap();
            let seed = fields[0].parse().unwrap();
            let query = ChunkPos::new(parse(1), parse(2));
            assert_eq!(
                nether_complex_candidate(seed, query),
                Some(ChunkPos::new(parse(3), parse(4)))
            );
            let allowed = fields[6] != "invalid";
            assert_eq!(
                NetherComplexStructure::BastionRemnant.allows_biome(fields[5]),
                Some(allowed)
            );
            if allowed {
                admitted += 1;
            } else {
                assert_eq!(fields[5], "minecraft:basalt_deltas");
                refused += 1;
            }
        }
        assert_eq!((admitted, refused), (14, 1));
        // The Java witness, not Rust, loads the Jigsaw templates and creates pieces.
    }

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
