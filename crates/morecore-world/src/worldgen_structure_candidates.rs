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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherComplexAttemptOrder {
    pub first_roll: i32,
    pub first: NetherComplexStructure,
    /// The remaining entry if the caller's independent first-start attempt fails.
    pub fallback: NetherComplexStructure,
}

/// First weighted draw and remaining entry for the selected candidate only.
/// This does not attempt a start or decide whether the first one succeeds.
pub fn nether_complex_attempt_order(seed: i64, pos: ChunkPos) -> Option<NetherComplexAttemptOrder> {
    if nether_complex_candidate(seed, pos) != Some(pos) {
        return None;
    }
    let mut selection = structure_feature_random(seed, pos);
    let first_roll = selection.next_bounded(5)?;
    let (first, fallback) = if first_roll < 2 {
        (
            NetherComplexStructure::Fortress,
            NetherComplexStructure::BastionRemnant,
        )
    } else {
        (
            NetherComplexStructure::BastionRemnant,
            NetherComplexStructure::Fortress,
        )
    };
    Some(NetherComplexAttemptOrder {
        first_roll,
        first,
        fallback,
    })
}

fn structure_feature_random(seed: i64, pos: ChunkPos) -> LegacyRandom {
    let mut random = LegacyRandom::from_seed(seed);
    let x = random.next_u64() as i64;
    let z = random.next_u64() as i64;
    LegacyRandom::from_seed(x.wrapping_mul(i64::from(pos.x)) ^ z.wrapping_mul(i64::from(pos.z)) ^ seed)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressFacing {
    North,
    East,
    South,
    West,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressFirstPiece {
    pub facing: FortressFacing,
    pub min: [i32; 3],
    pub max: [i32; 3],
}

/// Isolated first-piece geometry, before native tree expansion and its later height move.
/// This does not accept a biome, grow children, or create a start.
pub fn nether_fortress_first_piece(seed: i64, candidate: ChunkPos) -> Option<FortressFirstPiece> {
    if nether_complex_candidate(seed, candidate) != Some(candidate) {
        return None;
    }
    let x = candidate.x.checked_mul(16)?.checked_add(2)?;
    let z = candidate.z.checked_mul(16)?.checked_add(2)?;
    let facing = [
        FortressFacing::North,
        FortressFacing::East,
        FortressFacing::South,
        FortressFacing::West,
    ][structure_feature_random(seed, candidate).next_bounded(4)? as usize];
    Some(FortressFirstPiece {
        facing,
        min: [x, 64, z],
        max: [x.checked_add(18)?, 73, z.checked_add(18)?],
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressPort {
    pub position: [i32; 3],
    pub toward: FortressFacing,
}

/// Coordinates of the first three bridge attempts, in native forward/left/right
/// call order. Native left/right are axis-fixed, not relative turning requests.
/// This does not select child types, collide pieces, or retry a connection.
pub fn nether_fortress_initial_ports(seed: i64, candidate: ChunkPos) -> Option<[FortressPort; 3]> {
    let first = nether_fortress_first_piece(seed, candidate)?;
    let [x, y, z] = first.min;
    let [x_max, _, z_max] = first.max;
    let y = y.checked_add(3)?;
    let center_x = x.checked_add(8)?;
    let center_z = z.checked_add(8)?;
    let north = FortressPort {
        position: [center_x, y, z.checked_sub(1)?],
        toward: FortressFacing::North,
    };
    let south = FortressPort {
        position: [center_x, y, z_max.checked_add(1)?],
        toward: FortressFacing::South,
    };
    let west = FortressPort {
        position: [x.checked_sub(1)?, y, center_z],
        toward: FortressFacing::West,
    };
    let east = FortressPort {
        position: [x_max.checked_add(1)?, y, center_z],
        toward: FortressFacing::East,
    };
    Some(match first.facing {
        FortressFacing::North => [north, west, east],
        FortressFacing::South => [south, west, east],
        FortressFacing::West => [west, north, south],
        FortressFacing::East => [east, north, south],
    })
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
    fn native_weighted_nether_attempt_order_preserves_bastion_biome_fallback_witness() {
        let native = include_str!("../../../tools/datagen/nether-weighted-starts-1.21.11.txt");
        assert_eq!(native.lines().count(), 4);
        let mut fallback_witness = false;
        for line in native.lines() {
            let fields = line.split(' ').collect::<Vec<_>>();
            assert_eq!(fields.len(), 9);
            let parse = |at: usize| fields[at].parse::<i32>().unwrap();
            let seed = fields[0].parse().unwrap();
            let query = ChunkPos::new(parse(1), parse(2));
            let pos = ChunkPos::new(parse(3), parse(4));
            assert_eq!(nether_complex_candidate(seed, query), Some(pos));
            let order = nether_complex_attempt_order(seed, pos).unwrap();
            assert_eq!(order.first_roll, parse(5));
            let winner = match fields[7] {
                "fortress" => NetherComplexStructure::Fortress,
                "bastion_remnant" => NetherComplexStructure::BastionRemnant,
                _ => panic!("unexpected native fixture structure"),
            };
            if order.first.allows_biome(fields[6]) == Some(false) {
                assert_eq!(order.first, NetherComplexStructure::BastionRemnant);
                assert_eq!(order.fallback, winner);
                fallback_witness = true;
            } else {
                assert_eq!(order.first, winner);
            }
            assert!(nether_complex_attempt_order(seed, ChunkPos::new(pos.x + 1, pos.z)).is_none());
        }
        assert!(fallback_witness);
    }

    #[test]
    fn native_fortress_initial_ports_match_three_owned_child_boxes_in_order() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-initial-ports-1.21.11.txt");
        assert_eq!(cases.lines().count(), 30);
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            assert_eq!(f.len(), 14);
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let query = ChunkPos::new(parse(1), parse(2));
            let candidate = ChunkPos::new(parse(3), parse(4));
            assert_eq!(nether_complex_candidate(seed, query), Some(candidate));
            let plan = nether_fortress_initial_ports(seed, candidate).unwrap();
            let expected = std::array::from_fn(|i| [parse(5 + 3 * i), parse(6 + 3 * i), parse(7 + 3 * i)]);
            assert_eq!(plan.map(|port| port.position), expected);
        }
    }

    #[test]
    fn native_fortress_first_piece_matches_facing_and_pre_height_bounds() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-first-piece-1.21.11.txt");
        assert_eq!(cases.lines().count(), 30);
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            assert_eq!(f.len(), 13);
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let query = ChunkPos::new(parse(1), parse(2));
            let candidate = ChunkPos::new(parse(3), parse(4));
            assert_eq!(nether_complex_candidate(seed, query), Some(candidate));
            let facing = match f[5] {
                "north" => FortressFacing::North,
                "east" => FortressFacing::East,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                _ => panic!("unrecognized native facing"),
            };
            assert_eq!(
                nether_fortress_first_piece(seed, candidate),
                Some(FortressFirstPiece {
                    facing,
                    min: [parse(6), parse(7), parse(8)],
                    max: [parse(9), parse(10), parse(11)],
                }),
                "{line}"
            );
            assert!(nether_fortress_first_piece(seed, ChunkPos::new(candidate.x + 1, candidate.z)).is_none());
        }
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
