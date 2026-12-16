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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherStructureBiomeSample {
    pub block: [i32; 3],
    pub quart: [i32; 3],
    pub biome: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetherComplexBiomeRoute {
    FortressFirst {
        fortress: NetherStructureBiomeSample,
    },
    FortressAfterBastionBiomeRejection {
        bastion: NetherStructureBiomeSample,
        fortress: NetherStructureBiomeSample,
    },
    /// The Bastion biome gate passed. No jigsaw assembly or winner is implied.
    BastionBiomeEligible {
        bastion: NetherStructureBiomeSample,
    },
}

/// Java 1.21.11 default Nether-complex biome gate for an exact random-spread
/// candidate. The selected structure samples the vanilla noise biome at its
/// own generation stub, not at the clip, block biome, or final bounding box.
/// Unresolved climate ties and out-of-scope coordinates refuse. This does
/// not query saved starts, world borders, mods/datapacks, or place anything.
pub fn nether_complex_biome_route(seed: i64, pos: ChunkPos) -> Option<NetherComplexBiomeRoute> {
    use crate::worldgen_climate::LegacyNetherClimate;

    if pos.x.unsigned_abs() > 1_874_998 || pos.z.unsigned_abs() > 1_874_998 {
        return None;
    }
    let order = nether_complex_attempt_order(seed, pos)?;
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let fortress = || {
        let block = [pos.x.checked_mul(16)?, 64, pos.z.checked_mul(16)?];
        let sample = sample_structure_biome(&climate, block)?;
        NetherComplexStructure::Fortress
            .allows_biome(sample.biome)?
            .then_some(sample)
    };
    if order.first == NetherComplexStructure::Fortress {
        return Some(NetherComplexBiomeRoute::FortressFirst {
            fortress: fortress()?,
        });
    }
    let bastion = sample_structure_biome(&climate, bastion_biome_stub(seed, pos)?.0)?;
    if NetherComplexStructure::BastionRemnant.allows_biome(bastion.biome)? {
        Some(NetherComplexBiomeRoute::BastionBiomeEligible { bastion })
    } else {
        Some(NetherComplexBiomeRoute::FortressAfterBastionBiomeRejection {
            bastion,
            fortress: fortress()?,
        })
    }
}

fn sample_structure_biome(
    climate: &crate::worldgen_climate::LegacyNetherClimate,
    block: [i32; 3],
) -> Option<NetherStructureBiomeSample> {
    let quart = block.map(|axis| axis.div_euclid(4));
    let biome = crate::worldgen_climate::nether_biome(climate.sample(quart)?)?;
    Some(NetherStructureBiomeSample { block, quart, biome })
}

const BASTION_START_SIZES: [[i32; 3]; 4] = [[46, 24, 46], [30, 24, 48], [38, 48, 38], [16, 32, 32]];

fn bastion_biome_stub(seed: i64, pos: ChunkPos) -> Option<([i32; 3], i32, usize)> {
    // Default Bastion uses absolute Y=33, no projection/named jigsaw,
    // a separate generation RNG, then random rotation and one of four
    // equal start templates in registered pool order.
    let mut random = structure_feature_random(seed, pos);
    let rotation = random.next_bounded(4)?;
    let slot = usize::try_from(random.next_bounded(4)?).ok()?;
    let [width, _, depth] = BASTION_START_SIZES[slot];
    let (dx, dz) = (width - 1, depth - 1);
    let (rx, rz) = match rotation {
        0 => (dx, dz),
        1 => (-dz, dx),
        2 => (-dx, -dz),
        3 => (dz, -dx),
        _ => return None,
    };
    // Java divides (max + min) by two toward zero, even for a negative chunk.
    let center = |axis: i32, delta: i32| axis.checked_mul(32)?.checked_add(delta).map(|value| value / 2);
    Some(([center(pos.x, rx)?, 33, center(pos.z, rz)?], rotation, slot))
}

#[cfg(test)]
mod native_biome_gate_tests {
    use super::*;
    use crate::worldgen_climate::LegacyNetherClimate;

    #[test]
    fn native_nether_biome_gate_uses_both_generation_stubs_and_exact_fallback() {
        let rows = include_str!("../../../tools/datagen/nether-native-biome-gate-1.21.11.txt");
        let mut lines = rows.lines();
        for (i, expected) in BASTION_START_SIZES.into_iter().enumerate() {
            let f = lines.next().unwrap().split_whitespace().collect::<Vec<_>>();
            assert_eq!(f[0], "size");
            assert_eq!(f[1].parse::<usize>().unwrap(), i);
            assert_eq!(expected, [2, 3, 4].map(|i| f[i].parse::<i32>().unwrap()));
        }
        let mut routes = [0; 3];
        let mut count = 0;
        for line in lines {
            count += 1;
            let f = line.split_whitespace().collect::<Vec<_>>();
            let read = |i: usize| f[i].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let pos = ChunkPos::new(read(3), read(4));
            assert_eq!(
                nether_complex_candidate(seed, ChunkPos::new(read(1), read(2))),
                Some(pos)
            );
            let (block, rotation, slot) = bastion_biome_stub(seed, pos).unwrap();
            assert_eq!(
                (block, rotation, slot),
                ([read(8), read(9), read(10)], read(6), read(7) as usize),
                "{line}"
            );
            assert_eq!(
                nether_complex_attempt_order(seed, pos).unwrap().first_roll,
                read(5)
            );
            let climate = LegacyNetherClimate::from_seed(seed).unwrap();
            let bastion = sample_structure_biome(&climate, block).unwrap();
            assert_eq!(bastion.biome, f[12], "{line}");
            let fortress = sample_structure_biome(&climate, [pos.x * 16, 64, pos.z * 16]).unwrap();
            assert_eq!(fortress.biome, f[11], "{line}");
            match nether_complex_biome_route(seed, pos).unwrap() {
                NetherComplexBiomeRoute::FortressFirst { fortress: actual } => {
                    routes[0] += 1;
                    assert_eq!(actual, fortress);
                    assert!(read(5) < 2);
                }
                NetherComplexBiomeRoute::FortressAfterBastionBiomeRejection {
                    fortress: actual,
                    bastion: rejected,
                } => {
                    routes[1] += 1;
                    assert_eq!((actual, rejected), (fortress, bastion));
                    assert_eq!(rejected.biome, "minecraft:basalt_deltas");
                    assert!(read(5) >= 2);
                }
                NetherComplexBiomeRoute::BastionBiomeEligible { bastion: actual } => {
                    routes[2] += 1;
                    assert_eq!(actual, bastion);
                    assert_eq!(f[13], "bastion_remnant");
                    assert!(read(5) >= 2);
                    continue;
                }
            }
            assert_eq!(f[13], "fortress");
            assert_eq!(
                nether_fortress_height_plan(seed, pos).unwrap().queue.pieces.len() + 1,
                read(14) as usize,
                "{line}"
            );
        }
        assert_eq!(count, 17);
        assert!(routes.into_iter().all(|count| count > 0));
        assert!(nether_complex_biome_route(0, ChunkPos::new(0, 0)).is_none());
        assert!(nether_complex_biome_route(0, ChunkPos::new(i32::MAX, 0)).is_none());
    }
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressBridgePieceKind {
    Straight,
    Crossing,
    Room,
    Stairs,
    Throne,
    Entrance,
    EndFiller,
}

impl FortressBridgePieceKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Straight => "minecraft:nebs",
            Self::Crossing => "minecraft:nebcr",
            Self::Room => "minecraft:nerc",
            Self::Stairs => "minecraft:nesr",
            Self::Throne => "minecraft:nemt",
            Self::Entrance => "minecraft:nece",
            Self::EndFiller => "minecraft:nebef",
        }
    }

    /// Local offset and inclusive bounding-box dimensions.
    const fn geometry(self) -> ([i32; 3], [i32; 3]) {
        match self {
            Self::Straight => ([-1, -3, 0], [5, 10, 19]),
            Self::Crossing => ([-8, -3, 0], [19, 10, 19]),
            Self::Room => ([-2, 0, 0], [7, 9, 7]),
            Self::Stairs => ([-2, 0, 0], [7, 11, 7]),
            Self::Throne => ([-2, 0, 0], [7, 8, 9]),
            Self::Entrance => ([-5, -3, 0], [13, 14, 13]),
            Self::EndFiller => ([-1, -3, 0], [5, 10, 8]),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressBridgePiece {
    pub kind: FortressBridgePieceKind,
    pub facing: FortressFacing,
    pub min: [i32; 3],
    pub max: [i32; 3],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressChildPort {
    pub port: FortressPort,
    pub castle_pool: bool,
}

/// Geometry-only exit ports from a bridge piece. Does not select, collide,
/// enqueue or place the next piece.
pub fn nether_fortress_bridge_child_ports(piece: FortressBridgePiece) -> Option<Vec<FortressChildPort>> {
    use FortressBridgePieceKind::*;
    // (side, horizontal, vertical, pool); side -1/+1 are native Left/Right.
    let spec: &[(i8, i32, i32, bool)] = match piece.kind {
        Straight => &[(0, 1, 3, false)],
        Crossing => &[(0, 8, 3, false), (-1, 8, 3, false), (1, 8, 3, false)],
        Room => &[(0, 2, 0, false), (-1, 2, 0, false), (1, 2, 0, false)],
        Stairs => &[(1, 2, 6, false)],
        Entrance => &[(0, 5, 3, true)],
        Throne | EndFiller => &[],
    };
    fortress_ports(piece.min, piece.max, piece.facing, spec)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressCastlePieceKind {
    Corridor,
    Crossing,
    RightTurn,
    LeftTurn,
    Stairs,
    Balcony,
    StalkRoom,
}

impl FortressCastlePieceKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Corridor => "minecraft:nesc",
            Self::Crossing => "minecraft:nescsc",
            Self::RightTurn => "minecraft:nescrt",
            Self::LeftTurn => "minecraft:nesclt",
            Self::Stairs => "minecraft:neccs",
            Self::Balcony => "minecraft:nectb",
            Self::StalkRoom => "minecraft:necsr",
        }
    }
}

/// Castle exit geometry only. Balcony takes the actual native pool draws, in
/// left/right order. The caller must interleave each draw with that exit's
/// selection; this helper does not advance RNG or place either exit.
pub fn nether_fortress_castle_child_ports(
    kind: FortressCastlePieceKind,
    min: [i32; 3],
    max: [i32; 3],
    facing: FortressFacing,
    balcony_draws: Option<[u8; 2]>,
) -> Option<Vec<FortressChildPort>> {
    use FortressCastlePieceKind::*;
    let balcony;
    let spec: &[(i8, i32, i32, bool)] = match (kind, balcony_draws) {
        (Corridor | Stairs, None) => &[(0, 1, 0, true)],
        (Crossing, None) => &[(0, 1, 0, true), (-1, 1, 0, true), (1, 1, 0, true)],
        (RightTurn, None) => &[(1, 1, 0, true)],
        (LeftTurn, None) => &[(-1, 1, 0, true)],
        (StalkRoom, None) => &[(0, 5, 3, true), (0, 5, 11, true)],
        (Balcony, Some([left, right])) if left < 8 && right < 8 => {
            let offset = if matches!(facing, FortressFacing::North | FortressFacing::West) {
                5
            } else {
                1
            };
            balcony = [(-1, offset, 0, left != 0), (1, offset, 0, right != 0)];
            &balcony
        }
        _ => return None,
    };
    fortress_ports(min, max, facing, spec)
}

fn fortress_ports(
    min: [i32; 3],
    max: [i32; 3],
    facing: FortressFacing,
    spec: &[(i8, i32, i32, bool)],
) -> Option<Vec<FortressChildPort>> {
    let [x0, y0, z0] = min;
    let [x1, _, z1] = max;
    spec.iter()
        .map(|&(side, horizontal, vertical, castle_pool)| {
            use FortressFacing::*;
            let y = y0.checked_add(vertical)?;
            let (x, z, toward) = match (side, facing) {
                (0, North) => (x0.checked_add(horizontal)?, z0.checked_sub(1)?, North),
                (0, South) => (x0.checked_add(horizontal)?, z1.checked_add(1)?, South),
                (0, West) => (x0.checked_sub(1)?, z0.checked_add(horizontal)?, West),
                (0, East) => (x1.checked_add(1)?, z0.checked_add(horizontal)?, East),
                (-1, North | South) => (x0.checked_sub(1)?, z0.checked_add(horizontal)?, West),
                (1, North | South) => (x1.checked_add(1)?, z0.checked_add(horizontal)?, East),
                (-1, West | East) => (x0.checked_add(horizontal)?, z0.checked_sub(1)?, North),
                (1, West | East) => (x0.checked_add(horizontal)?, z1.checked_add(1)?, South),
                _ => unreachable!("fixed port side"),
            };
            Some(FortressChildPort {
                port: FortressPort {
                    position: [x, y, z],
                    toward,
                },
                castle_pool,
            })
        })
        .collect()
}

fn bridge_piece(kind: FortressBridgePieceKind, port: FortressPort) -> Option<FortressBridgePiece> {
    let (min, max) = fortress_bounds(port, kind.geometry())?;
    Some(FortressBridgePiece {
        kind,
        facing: port.toward,
        min,
        max,
    })
}

fn fortress_bounds(port: FortressPort, geometry: ([i32; 3], [i32; 3])) -> Option<([i32; 3], [i32; 3])> {
    let [x, y, z] = port.position.map(i64::from);
    let ([ox, oy, oz], [w, h, d]) = geometry;
    let (ox, oy, oz, w, h, d) = (
        i64::from(ox),
        i64::from(oy),
        i64::from(oz),
        i64::from(w),
        i64::from(h),
        i64::from(d),
    );
    let (min_x, min_z, max_x, max_z) = match port.toward {
        FortressFacing::North => (x + ox, z + oz - d + 1, x + ox + w - 1, z + oz),
        FortressFacing::South => (x + ox, z + oz, x + ox + w - 1, z + oz + d - 1),
        FortressFacing::West => (x + oz - d + 1, z + ox, x + oz, z + ox + w - 1),
        FortressFacing::East => (x + oz, z + ox, x + oz + d - 1, z + ox + w - 1),
    };
    let point = |x, y, z| {
        Some([
            i32::try_from(x).ok()?,
            i32::try_from(y).ok()?,
            i32::try_from(z).ok()?,
        ])
    };
    Some((point(min_x, y + oy, min_z)?, point(max_x, y + oy + h - 1, max_z)?))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressCastleSelection {
    /// None means the bridge end-filler was selected as the fallback.
    pub kind: Option<FortressCastlePieceKind>,
    pub min: [i32; 3],
    pub max: [i32; 3],
    pub chest_pending: bool,
    pub filler_seed: Option<i32>,
}

#[derive(Default)]
pub struct FortressCastlePool {
    used: [u8; 7],
    last: Option<FortressCastlePieceKind>,
}

impl FortressCastlePool {
    /// Clears the consecutive-choice restriction after a successful bridge
    /// choice elsewhere in the tree. A filler does not reset that restriction.
    pub fn note_bridge_selection(&mut self) {
        self.last = None;
    }

    /// One castle-pool choice at the supplied port and depth. The caller
    /// supplies the existing-piece collision predicate and the live random
    /// stream. Does not insert or expand pieces or consume balcony draws.
    pub fn select(
        &mut self,
        port: FortressPort,
        depth: u8,
        random: &mut LegacyRandom,
        mut collides: impl FnMut([i32; 3], [i32; 3]) -> bool,
    ) -> Option<FortressCastleSelection> {
        use FortressCastlePieceKind::*;
        let pool = [
            Corridor, Crossing, RightTurn, LeftTurn, Stairs, Balcony, StalkRoom,
        ];
        let weights = [25, 15, 5, 5, 10, 7, 5];
        let caps = [0, 5, 10, 10, 3, 2, 2];
        let available = |i: usize| caps[i] == 0 || self.used[i] < caps[i];
        if depth <= 30 && (1..pool.len()).any(available) {
            let total = weights
                .iter()
                .copied()
                .enumerate()
                .filter(|&(i, _)| available(i))
                .map(|(_, w)| w)
                .sum();
            for _ in 0..5 {
                let mut draw = random.next_bounded(total)?;
                for (i, kind) in pool.into_iter().enumerate() {
                    if !available(i) {
                        continue;
                    }
                    draw -= weights[i];
                    if draw >= 0 {
                        continue;
                    }
                    if self.last == Some(kind) && !matches!(kind, Corridor | Stairs) {
                        break;
                    }
                    let geometry = match kind {
                        Corridor | Crossing | RightTurn | LeftTurn => ([-1, 0, 0], [5, 7, 5]),
                        Stairs => ([-1, -7, 0], [5, 14, 10]),
                        Balcony => ([-3, 0, 0], [9, 7, 9]),
                        StalkRoom => ([-5, -3, 0], [13, 14, 13]),
                    };
                    let (min, max) = fortress_bounds(port, geometry)?;
                    if min[1] <= 10 || collides(min, max) {
                        continue;
                    }
                    if caps[i] > 0 {
                        self.used[i] += 1;
                    }
                    self.last = Some(kind);
                    let chest_pending = matches!(kind, RightTurn | LeftTurn) && random.next_bounded(3)? == 0;
                    return Some(FortressCastleSelection {
                        kind: Some(kind),
                        min,
                        max,
                        chest_pending,
                        filler_seed: None,
                    });
                }
            }
        }
        let (min, max) = fortress_bounds(port, FortressBridgePieceKind::EndFiller.geometry())?;
        if min[1] <= 10 || collides(min, max) {
            return None;
        }
        Some(FortressCastleSelection {
            kind: None,
            min,
            max,
            chest_pending: false,
            filler_seed: Some(random.next_i32()),
        })
    }
}

fn boxes_overlap(a0: [i32; 3], a1: [i32; 3], b0: [i32; 3], b1: [i32; 3]) -> bool {
    (0..3).all(|axis| a0[axis] <= b1[axis] && a1[axis] >= b0[axis])
}

/// Only depth-one bridge children with the canonical start's initial boxes.
/// No extension queue, castle interior, random blocks, or final Y translation.
pub fn nether_fortress_first_children(seed: i64, pos: ChunkPos) -> Option<Vec<FortressBridgePiece>> {
    fortress_first_children_with(seed, pos, || false).map(|(pieces, _)| pieces)
}

/// Removes the first pending bridge child using the same RNG stream as the
/// initial bridge draws. Returns it and the remaining children in insertion
/// order. This does not expand the selected child or perform final Y placement.
pub fn nether_fortress_first_pending_child(
    seed: i64,
    pos: ChunkPos,
) -> Option<(FortressBridgePiece, Vec<FortressBridgePiece>)> {
    let (mut pending, mut random) = fortress_first_children_with(seed, pos, || false)?;
    let next = pop_fortress_pending(&mut pending, &mut random)?;
    Some((next, pending))
}

fn pop_fortress_pending<T>(pending: &mut Vec<T>, random: &mut LegacyRandom) -> Option<T> {
    if pending.is_empty() {
        return None;
    }
    let index = random.next_bounded(i32::try_from(pending.len()).ok()?)? as usize;
    Some(pending.remove(index))
}

fn fortress_first_children_with(
    seed: i64,
    pos: ChunkPos,
    reject: impl FnMut() -> bool,
) -> Option<(Vec<FortressBridgePiece>, LegacyRandom)> {
    fortress_first_children_state(seed, pos, reject).map(|(pieces, rng, _)| (pieces, rng))
}

#[derive(Default)]
struct FirstBridgeState {
    used: [u8; 6],
    last: Option<FortressBridgePieceKind>,
    initial_filler_seeds: [Option<i32>; 3],
}

type FirstBridgeSelection = (FortressBridgePiece, Option<i32>);

fn select_first_bridge(
    state: &mut FirstBridgeState,
    port: FortressPort,
    depth: u8,
    random: &mut LegacyRandom,
    mut collides: impl FnMut([i32; 3], [i32; 3]) -> bool,
) -> Option<Option<FirstBridgeSelection>> {
    use FortressBridgePieceKind::*;
    let pool = [Straight, Crossing, Room, Stairs, Throne, Entrance];
    let weights = [30, 10, 10, 10, 5, 5];
    let caps = [u8::MAX, 4, 4, 3, 2, 1];
    let total: i32 = weights
        .iter()
        .copied()
        .enumerate()
        .filter(|(index, _)| state.used[*index] < caps[*index])
        .map(|(_, weight)| weight)
        .sum();
    for _ in 0..if depth <= 30 && (1..pool.len()).any(|i| state.used[i] < caps[i]) {
        5
    } else {
        0
    } {
        let mut draw = random.next_bounded(total)?;
        for (index, kind) in pool.into_iter().enumerate() {
            if state.used[index] >= caps[index] {
                continue;
            }
            draw -= weights[index];
            if draw >= 0 {
                continue;
            }
            if state.last == Some(kind) && kind != Straight {
                break;
            }
            let candidate = bridge_piece(kind, port)?;
            if candidate.min[1] <= 10 || collides(candidate.min, candidate.max) {
                continue;
            }
            if index != 0 {
                state.used[index] += 1;
            }
            state.last = Some(kind);
            return Some(Some((candidate, None)));
        }
    }
    let filler = bridge_piece(EndFiller, port)?;
    if filler.min[1] <= 10 || collides(filler.min, filler.max) {
        return Some(None);
    }
    Some(Some((filler, Some(random.next_i32()))))
}

fn fortress_first_children_state(
    seed: i64,
    pos: ChunkPos,
    mut reject: impl FnMut() -> bool,
) -> Option<(Vec<FortressBridgePiece>, LegacyRandom, FirstBridgeState)> {
    let center = nether_fortress_first_piece(seed, pos)?;
    let ports = nether_fortress_initial_ports(seed, pos)?;
    let mut state = FirstBridgeState::default();
    let mut children = Vec::new();
    let mut random = structure_feature_random(seed, pos);
    random.next_bounded(4)?;
    for port in ports {
        let clip = |min, max| {
            reject()
                || boxes_overlap(min, max, center.min, center.max)
                || children
                    .iter()
                    .any(|e: &FortressBridgePiece| boxes_overlap(min, max, e.min, e.max))
        };
        if let Some((piece, filler_seed)) = select_first_bridge(&mut state, port, 1, &mut random, clip)? {
            state.initial_filler_seeds[children.len()] = filler_seed;
            children.push(piece);
        }
    }
    Some((children, random, state))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressFirstExpansionPiece {
    Bridge {
        piece: FortressBridgePiece,
        filler_seed: Option<i32>,
    },
    Castle {
        piece: FortressCastleSelection,
        facing: FortressFacing,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FortressFirstExpansion {
    pub popped_index: usize,
    pub expanded: FortressBridgePiece,
    pub added: Vec<FortressFirstExpansionPiece>,
}

/// Expands exactly one pending child from a canonical start, before final Y
/// relocation. The returned pieces are not inserted into a world.
pub fn nether_fortress_first_expansion(seed: i64, pos: ChunkPos) -> Option<FortressFirstExpansion> {
    fortress_first_expansion_with(seed, pos, || false).map(|(result, _)| result)
}

fn fortress_first_expansion_with(
    seed: i64,
    pos: ChunkPos,
    mut reject: impl FnMut() -> bool,
) -> Option<(FortressFirstExpansion, LegacyRandom)> {
    let center = nether_fortress_first_piece(seed, pos)?;
    let (children, mut rng, mut bridge) = fortress_first_children_state(seed, pos, || false)?;
    let popped_index = rng.next_bounded(i32::try_from(children.len()).ok()?)? as usize;
    let expanded = *children.get(popped_index)?;
    let mut occupied = vec![(center.min, center.max)];
    occupied.extend(children.iter().map(|p| (p.min, p.max)));
    let mut castle = FortressCastlePool::default();
    let mut added = Vec::new();
    for exit in nether_fortress_bridge_child_ports(expanded)? {
        let clip = |min, max| {
            reject()
                || occupied
                    .iter()
                    .copied()
                    .any(|(q0, q1)| boxes_overlap(min, max, q0, q1))
        };
        if exit.castle_pool {
            if let Some(piece) = castle.select(exit.port, 2, &mut rng, clip) {
                occupied.push((piece.min, piece.max));
                added.push(FortressFirstExpansionPiece::Castle {
                    piece,
                    facing: exit.port.toward,
                });
            }
        } else if let Some((piece, filler_seed)) =
            select_first_bridge(&mut bridge, exit.port, 2, &mut rng, clip)?
        {
            occupied.push((piece.min, piece.max));
            added.push(FortressFirstExpansionPiece::Bridge { piece, filler_seed });
        }
    }
    Some((
        FortressFirstExpansion {
            popped_index,
            expanded,
            added,
        },
        rng,
    ))
}

const FORTRESS_QUEUE_LIMIT: usize = 2048;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressQueuePiece {
    pub depth: u8,
    pub piece: FortressFirstExpansionPiece,
}

impl FortressQueuePiece {
    fn bounds(self) -> ([i32; 3], [i32; 3]) {
        match self.piece {
            FortressFirstExpansionPiece::Bridge { piece, .. } => (piece.min, piece.max),
            FortressFirstExpansionPiece::Castle { piece, .. } => (piece.min, piece.max),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FortressQueue {
    /// Excludes the center piece. Entries follow native insertion order.
    pub pieces: Vec<FortressQueuePiece>,
    /// Indices into `pieces` in the order each was selected for expansion.
    pub pop_order: Vec<usize>,
}

/// Bounded offline plan of the pending queue before the fortress height move.
/// A missing candidate or a budget/coordinate refusal returns no partial plan.
pub fn nether_fortress_queue(seed: i64, pos: ChunkPos) -> Option<FortressQueue> {
    fortress_queue_with_limit(seed, pos, FORTRESS_QUEUE_LIMIT).map(|(plan, _, _)| plan)
}

fn fortress_queue_with_limit(
    seed: i64,
    pos: ChunkPos,
    limit: usize,
) -> Option<(FortressQueue, LegacyRandom, usize)> {
    if limit > FORTRESS_QUEUE_LIMIT {
        return None;
    }
    let center = nether_fortress_first_piece(seed, pos)?;
    let mut probes = 0;
    let (children, mut rng, mut bridge) = fortress_first_children_state(seed, pos, || {
        probes += 1;
        false
    })?;
    if children.len() > limit {
        return None;
    }
    let mut pieces: Vec<_> = children
        .into_iter()
        .enumerate()
        .map(|(i, piece)| FortressQueuePiece {
            depth: 1,
            piece: FortressFirstExpansionPiece::Bridge {
                piece,
                filler_seed: bridge.initial_filler_seeds[i],
            },
        })
        .collect();
    let mut pending = (0..pieces.len()).collect::<Vec<_>>();
    let mut pop_order = Vec::new();
    let mut castle = FortressCastlePool::default();

    while let Some(index) = pop_fortress_pending(&mut pending, &mut rng) {
        pop_order.push(index);
        let parent = pieces[index];
        let (mut exits, balcony) = match parent.piece {
            FortressFirstExpansionPiece::Bridge { piece, .. } => {
                (nether_fortress_bridge_child_ports(piece)?, false)
            }
            FortressFirstExpansionPiece::Castle { piece, facing } => {
                let Some(kind) = piece.kind else {
                    continue;
                };
                let balcony = kind == FortressCastlePieceKind::Balcony;
                (
                    nether_fortress_castle_child_ports(
                        kind,
                        piece.min,
                        piece.max,
                        facing,
                        balcony.then_some([0, 0]),
                    )?,
                    balcony,
                )
            }
        };
        let depth = parent.depth.checked_add(1)?;
        for exit in &mut exits {
            if balcony {
                // Native second side draw follows the first side's selection,
                // constructor and possible filler draw.
                exit.castle_pool = rng.next_bounded(8)? != 0;
            }
            let clip = |min, max| {
                probes += 1;
                boxes_overlap(min, max, center.min, center.max)
                    || pieces.iter().any(|e| {
                        let (p0, p1) = e.bounds();
                        boxes_overlap(min, max, p0, p1)
                    })
            };
            let [x, _, z] = exit.port.position;
            if (i64::from(x) - i64::from(center.min[0])).abs() > 112
                || (i64::from(z) - i64::from(center.min[2])).abs() > 112
            {
                // Java creates a possible filler at the parent depth but
                // returns it without inserting or queuing it.
                let filler = bridge_piece(FortressBridgePieceKind::EndFiller, exit.port)?;
                apply_discarded_filler(filler, &mut rng, clip);
                continue;
            }

            let result = if exit.castle_pool {
                castle.select(exit.port, depth, &mut rng, clip).map(|piece| {
                    if piece.kind.is_some() {
                        bridge.last = None;
                    }
                    FortressFirstExpansionPiece::Castle {
                        piece,
                        facing: exit.port.toward,
                    }
                })
            } else {
                select_first_bridge(&mut bridge, exit.port, depth, &mut rng, clip)?.map(
                    |(piece, filler_seed)| {
                        if filler_seed.is_none() {
                            castle.note_bridge_selection();
                        }
                        FortressFirstExpansionPiece::Bridge { piece, filler_seed }
                    },
                )
            };
            if let Some(piece) = result {
                if pieces.len() >= limit {
                    return None;
                }
                pending.push(pieces.len());
                pieces.push(FortressQueuePiece { depth, piece });
            }
        }
    }
    Some((FortressQueue { pieces, pop_order }, rng, probes))
}

fn apply_discarded_filler(
    filler: FortressBridgePiece,
    random: &mut LegacyRandom,
    mut collides: impl FnMut([i32; 3], [i32; 3]) -> bool,
) {
    if filler.min[1] > 10 && !collides(filler.min, filler.max) {
        random.next_i32();
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FortressHeightPlan {
    pub center: FortressFirstPiece,
    pub queue: FortressQueue,
    pub min: [i32; 3],
    pub max: [i32; 3],
    pub offset_y: i32,
}

/// Final native horizontal bounds and vertical placement of a fortress piece
/// plan. Taller plans start at Y=48 and may extend above Y=70, as in Java.
/// No block or entity placement is performed.
pub fn nether_fortress_height_plan(seed: i64, pos: ChunkPos) -> Option<FortressHeightPlan> {
    fortress_height_plan_with(seed, pos).map(|(plan, _, _)| plan)
}

fn fortress_height_plan_with(
    seed: i64,
    pos: ChunkPos,
) -> Option<(FortressHeightPlan, LegacyRandom, [i32; 2])> {
    let (mut queue, mut rng, _) = fortress_queue_with_limit(seed, pos, FORTRESS_QUEUE_LIMIT)?;
    let mut center = nether_fortress_first_piece(seed, pos)?;
    let (mut min, mut max) = (center.min, center.max);
    for entry in &queue.pieces {
        let (p0, p1) = entry.bounds();
        for axis in 0..3 {
            min[axis] = min[axis].min(p0[axis]);
            max[axis] = max[axis].max(p1[axis]);
        }
    }
    let previous_y = [min[1], max[1]];
    let span = max[1].checked_sub(min[1])?.checked_add(1)?;
    // Native moveInsideHeights(48,70) uses (23 - span) as an
    // exclusive random bound, without a draw for bounds <= 1.
    let slack = 23_i32.checked_sub(span)?;
    let mut target = 48_i32;
    if slack > 1 {
        target = target.checked_add(rng.next_bounded(slack)?)?;
    }
    let offset_y = target.checked_sub(min[1])?;
    let shift = |point: &mut [i32; 3]| -> Option<()> {
        point[1] = point[1].checked_add(offset_y)?;
        Some(())
    };
    shift(&mut min)?;
    shift(&mut max)?;
    shift(&mut center.min)?;
    shift(&mut center.max)?;
    for entry in &mut queue.pieces {
        match &mut entry.piece {
            FortressFirstExpansionPiece::Bridge { piece, .. } => {
                shift(&mut piece.min)?;
                shift(&mut piece.max)?;
            }
            FortressFirstExpansionPiece::Castle { piece, .. } => {
                shift(&mut piece.min)?;
                shift(&mut piece.max)?;
            }
        }
    }
    Some((
        FortressHeightPlan {
            center,
            queue,
            min,
            max,
            offset_y,
        },
        rng,
        previous_y,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_fortress_final_height_matches_generated_bounds_and_rng() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-final-height-1.21.11.txt");
        assert_eq!(cases.lines().count(), 64);
        let mut randomized = 0;
        let mut fixed = 0;
        let feed = |h: u64, v: i32| (h ^ u64::from(v as u32)).wrapping_mul(0x0000_0100_0000_01b3);
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let pos = ChunkPos::new(parse(3), parse(4));
            assert_eq!(
                nether_complex_candidate(seed, ChunkPos::new(parse(1), parse(2))),
                Some(pos)
            );
            let (plan, mut rng, before) = fortress_height_plan_with(seed, pos).unwrap();
            assert_eq!(plan.queue.pieces.len() + 1, parse(5) as usize, "{line}");
            assert_eq!(before, [parse(6), parse(7)], "{line}");
            assert_eq!(plan.offset_y, parse(8), "{line}");
            assert_eq!(plan.min, [parse(9), parse(10), parse(11)], "{line}");
            assert_eq!(plan.max, [parse(12), parse(13), parse(14)], "{line}");
            if 23 - (before[1] - before[0] + 1) > 1 {
                randomized += 1;
            } else {
                fixed += 1;
            }
            let mut hash = 0xcbf2_9ce4_8422_2325;
            let mut append = |facing, min: [i32; 3], max: [i32; 3]| {
                let name = match facing {
                    FortressFacing::North => "north",
                    FortressFacing::South => "south",
                    FortressFacing::West => "west",
                    FortressFacing::East => "east",
                };
                for c in name.bytes() {
                    hash = feed(hash, i32::from(c));
                }
                for v in min.into_iter().chain(max) {
                    hash = feed(hash, v);
                }
            };
            append(plan.center.facing, plan.center.min, plan.center.max);
            for entry in plan.queue.pieces {
                let (min, max) = entry.bounds();
                let facing = match entry.piece {
                    FortressFirstExpansionPiece::Bridge { piece, .. } => piece.facing,
                    FortressFirstExpansionPiece::Castle { facing, .. } => facing,
                };
                append(facing, min, max);
            }
            assert_eq!(hash, u64::from_str_radix(f[15], 16).unwrap(), "{line}");
            assert_eq!(rng.next_i32(), parse(16), "{line}");
        }
        assert!(randomized > 0 && fixed > 0);
        let pos = nether_complex_candidate(0, ChunkPos::new(0, 0)).unwrap();
        assert!(nether_fortress_height_plan(0, ChunkPos::new(pos.x + 1, pos.z)).is_none());
    }
    #[test]
    fn native_fortress_full_queue_matches_order_rng_and_bounds() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-full-queue-1.21.11.txt");
        assert_eq!(cases.lines().count(), 64);
        const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        let feed = |h: u64, v: i32| (h ^ u64::from(v as u32)).wrapping_mul(0x0000_0100_0000_01b3);
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let query = ChunkPos::new(parse(1), parse(2));
            let pos = ChunkPos::new(parse(3), parse(4));
            assert_eq!(nether_complex_candidate(seed, query), Some(pos), "{line}");
            let (plan, mut rng, probes) = fortress_queue_with_limit(seed, pos, FORTRESS_QUEUE_LIMIT).unwrap();
            let pop_hash = plan.pop_order.iter().fold(OFFSET, |h, &i| feed(h, i as i32));
            let mut piece_hash = OFFSET;
            let mut max_depth = 0;
            for entry in &plan.pieces {
                let (name, facing, extra) = match entry.piece {
                    FortressFirstExpansionPiece::Bridge { piece, filler_seed } => {
                        (piece.kind.name(), piece.facing, filler_seed.unwrap_or(0))
                    }
                    FortressFirstExpansionPiece::Castle { piece, facing } => (
                        piece
                            .kind
                            .map_or("minecraft:nebef", FortressCastlePieceKind::name),
                        facing,
                        piece.filler_seed.unwrap_or(i32::from(piece.chest_pending)),
                    ),
                };
                let direction = match facing {
                    FortressFacing::North => "north",
                    FortressFacing::South => "south",
                    FortressFacing::West => "west",
                    FortressFacing::East => "east",
                };
                for c in name.bytes().chain(direction.bytes()) {
                    piece_hash = feed(piece_hash, i32::from(c));
                }
                let (min, max) = entry.bounds();
                max_depth = max_depth.max(entry.depth);
                for v in std::iter::once(i32::from(entry.depth))
                    .chain(min)
                    .chain(max)
                    .chain([extra])
                {
                    piece_hash = feed(piece_hash, v);
                }
            }
            assert_eq!(plan.pop_order.len(), parse(5) as usize, "{line}");
            assert_eq!(plan.pieces.len(), plan.pop_order.len(), "{line}");
            assert_eq!(max_depth, parse(6) as u8, "{line}");
            assert_eq!(probes, parse(7) as usize, "{line}");
            assert_eq!(pop_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert_eq!(piece_hash, u64::from_str_radix(f[9], 16).unwrap(), "{line}");
            assert_eq!(rng.next_i32(), parse(10), "{line}");
        }
        let pos = nether_complex_candidate(0, ChunkPos::new(0, 0)).unwrap();
        let count = nether_fortress_queue(0, pos).unwrap().pieces.len();
        assert!(fortress_queue_with_limit(0, pos, count - 1).is_none());
        assert_eq!(
            fortress_queue_with_limit(0, pos, count).unwrap().0.pieces.len(),
            count
        );
        assert!(fortress_queue_with_limit(0, pos, FORTRESS_QUEUE_LIMIT + 1).is_none());
        assert!(nether_fortress_queue(0, ChunkPos::new(pos.x + 1, pos.z)).is_none());
    }

    #[test]
    fn native_fortress_first_expansion_matches_one_popped_child_and_rng() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-first-expansion-1.21.11.txt");
        assert_eq!(cases.lines().count(), 192);
        let mut castle = 0;
        let mut terminal = 0;
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[1].parse().unwrap();
            let query = ChunkPos::new(parse(2), parse(3));
            let pos = ChunkPos::new(parse(4), parse(5));
            assert_eq!(nether_complex_candidate(seed, query), Some(pos), "{line}");
            let mut checks = 0;
            let (result, mut rng) = fortress_first_expansion_with(seed, pos, || {
                checks += 1;
                f[0] == "all-blocked" || f[0] == "first-blocked" && checks == 1
            })
            .unwrap();
            assert_eq!(result.popped_index, parse(6) as usize, "{line}");
            assert_eq!(result.expanded.kind.name(), f[7], "{line}");
            assert_eq!(checks, parse(8), "{line}");
            assert_eq!(rng.next_i32(), parse(9), "{line}");
            assert_eq!(result.added.len(), parse(10) as usize, "{line}");
            assert_eq!(f.len(), 11 + 9 * result.added.len());
            if f[7] == "minecraft:nemt" {
                assert_eq!(checks, 0);
                assert!(result.added.is_empty());
                terminal += 1;
            }
            if f[0] == "normal" {
                assert_eq!(nether_fortress_first_expansion(seed, pos), Some(result.clone()));
            }
            for (i, p) in result.added.into_iter().enumerate() {
                let b = 11 + 9 * i;
                let (id, face, min, max, extra) = match p {
                    FortressFirstExpansionPiece::Bridge { piece, filler_seed } => (
                        piece.kind.name(),
                        piece.facing,
                        piece.min,
                        piece.max,
                        filler_seed.unwrap_or(0),
                    ),
                    FortressFirstExpansionPiece::Castle { piece, facing } => {
                        castle += 1;
                        use FortressCastlePieceKind::*;
                        let id = match piece.kind {
                            Some(Corridor) => "minecraft:nesc",
                            Some(Crossing) => "minecraft:nescsc",
                            Some(RightTurn) => "minecraft:nescrt",
                            Some(LeftTurn) => "minecraft:nesclt",
                            Some(Stairs) => "minecraft:neccs",
                            Some(Balcony) => "minecraft:nectb",
                            Some(StalkRoom) => "minecraft:necsr",
                            None => "minecraft:nebef",
                        };
                        (
                            id,
                            facing,
                            piece.min,
                            piece.max,
                            piece.filler_seed.unwrap_or(i32::from(piece.chest_pending)),
                        )
                    }
                };
                let expected_face = match f[b + 1] {
                    "north" => FortressFacing::North,
                    "south" => FortressFacing::South,
                    "west" => FortressFacing::West,
                    "east" => FortressFacing::East,
                    _ => panic!("invalid native orientation"),
                };
                assert_eq!((id, face), (f[b], expected_face), "{line}");
                assert_eq!(min, [parse(b + 2), parse(b + 3), parse(b + 4)], "{line}");
                assert_eq!(max, [parse(b + 5), parse(b + 6), parse(b + 7)], "{line}");
                assert_eq!(extra, parse(b + 8), "{line}");
            }
        }
        assert!(castle > 0 && terminal > 0);
    }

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
    fn native_fortress_first_children_match_weighted_and_blocked_controls() {
        let native = include_str!("../../../tools/datagen/nether-fortress-first-children-1.21.11.txt");
        assert_eq!(native.lines().count(), 45);
        for line in native.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[1].parse().unwrap();
            let query = ChunkPos::new(parse(2), parse(3));
            let pos = ChunkPos::new(parse(4), parse(5));
            assert_eq!(nether_complex_candidate(seed, query), Some(pos));
            let mut probes = 0;
            let (pieces, mut rng) = fortress_first_children_with(seed, pos, || {
                probes += 1;
                f[0] == "all-blocked" || f[0] == "first-blocked" && probes == 1
            })
            .unwrap();
            assert_eq!(rng.next_i32(), parse(6), "{line}");
            assert_eq!(pieces.len(), parse(7) as usize, "{line}");
            assert_eq!(f.len(), 8 + 8 * pieces.len());
            for (i, piece) in pieces.iter().enumerate() {
                let base = 8 + i * 8;
                let facing = match f[base + 1] {
                    "north" => FortressFacing::North,
                    "south" => FortressFacing::South,
                    "west" => FortressFacing::West,
                    "east" => FortressFacing::East,
                    _ => panic!("unexpected native facing"),
                };
                assert_eq!((piece.kind.name(), piece.facing), (f[base], facing), "{line}");
                assert_eq!(
                    piece.min,
                    [parse(base + 2), parse(base + 3), parse(base + 4)],
                    "{line}"
                );
                assert_eq!(
                    piece.max,
                    [parse(base + 5), parse(base + 6), parse(base + 7)],
                    "{line}"
                );
            }
            if f[0] == "normal" {
                assert_eq!(nether_fortress_first_children(seed, pos), Some(pieces));
            }
        }
    }

    #[test]
    fn native_fortress_pending_remove_preserves_order_and_rng() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-pending-order-1.21.11.txt");
        assert_eq!(cases.lines().count(), 45);
        let mut first_indices = [0; 3];
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let seed = f[1].parse().unwrap();
            let query = ChunkPos::new(parse(2), parse(3));
            let pos = ChunkPos::new(parse(4), parse(5));
            assert_eq!(nether_complex_candidate(seed, query), Some(pos));
            let mut probes = 0;
            let (pieces, mut rng) = fortress_first_children_with(seed, pos, || {
                probes += 1;
                f[0] == "all-blocked" || f[0] == "first-blocked" && probes == 1
            })
            .unwrap();
            let mut pending = (0..pieces.len()).collect::<Vec<_>>();
            if f[0] == "normal" {
                let first = parse(7) as usize;
                first_indices[first] += 1;
                let mut expected = pieces.clone();
                let next = expected.remove(first);
                assert_eq!(
                    nether_fortress_first_pending_child(seed, pos),
                    Some((next, expected))
                );
            }
            for i in 7..f.len() {
                assert_eq!(
                    pop_fortress_pending(&mut pending, &mut rng),
                    Some(parse(i) as usize),
                    "{line}"
                );
            }
            assert!(pending.is_empty());
            assert_eq!(pop_fortress_pending(&mut pending, &mut rng), None);
            assert_eq!(rng.next_i32(), parse(6), "{line}");
        }
        assert!(first_indices.iter().all(|count| *count > 0));
    }

    #[test]
    fn native_fortress_child_ports_match_every_bridge_kind_and_facing() {
        use FortressBridgePieceKind::*;
        let cases = include_str!("../../../tools/datagen/nether-fortress-child-ports-1.21.11.txt");
        assert_eq!(cases.lines().count(), 28);
        let mut observed = 0;
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let facing = |at: usize| match f[at] {
                "north" => FortressFacing::North,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                "east" => FortressFacing::East,
                _ => panic!("unexpected native facing"),
            };
            let kind = [Straight, Crossing, Room, Stairs, Throne, Entrance, EndFiller]
                .into_iter()
                .find(|k| k.name() == f[0])
                .unwrap();
            let parent = FortressBridgePiece {
                kind,
                facing: facing(1),
                min: [parse(2), parse(3), parse(4)],
                max: [parse(5), parse(6), parse(7)],
            };
            let ports = nether_fortress_bridge_child_ports(parent).unwrap();
            assert_eq!(ports.len(), parse(8) as usize, "{line}");
            assert_eq!(f.len(), 9 + ports.len() * 8);
            for (i, p) in ports.into_iter().enumerate() {
                let b = 9 + i * 8;
                let [x0, y0, z0] = [parse(b + 2), parse(b + 3), parse(b + 4)];
                let [x1, z1] = [parse(b + 5), parse(b + 7)];
                let direction = facing(b + 1);
                // The native zero-draw piece has transverse offset -1.
                // Bridge first entry has Y offset -3; castle first entry has 0.
                let y = y0 + if p.castle_pool { 0 } else { 3 };
                let expected = match direction {
                    FortressFacing::North => [x0 + 1, y, z1],
                    FortressFacing::South => [x0 + 1, y, z0],
                    FortressFacing::West => [x1, y, z0 + 1],
                    FortressFacing::East => [x0, y, z0 + 1],
                };
                assert_eq!(
                    p.port,
                    FortressPort {
                        position: expected,
                        toward: direction
                    },
                    "{line}"
                );
                assert_eq!(
                    f[b],
                    if p.castle_pool {
                        "minecraft:nesc"
                    } else {
                        "minecraft:nebs"
                    },
                    "{line}"
                );
                observed += 1;
            }
        }
        assert_eq!(observed, 36);
    }

    #[test]
    fn native_fortress_castle_ports_match_shapes_and_balcony_pool_draws() {
        use FortressCastlePieceKind::*;
        let cases = include_str!("../../../tools/datagen/nether-fortress-castle-ports-1.21.11.txt");
        assert_eq!(cases.lines().count(), 40);
        let mut observed = 0;
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let facing = |at: usize| match f[at] {
                "north" => FortressFacing::North,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                "east" => FortressFacing::East,
                _ => panic!("unexpected native facing"),
            };
            let kind = [
                Corridor, Crossing, RightTurn, LeftTurn, Stairs, Balcony, StalkRoom,
            ][parse(0) as usize];
            let mode = parse(1) as u8;
            let draws = (kind == Balcony).then_some([(mode & 1) * 7, (mode >> 1) * 7]);
            let ports = nether_fortress_castle_child_ports(
                kind,
                [parse(4), parse(5), parse(6)],
                [parse(7), parse(8), parse(9)],
                facing(3),
                draws,
            )
            .unwrap();
            assert_eq!(ports.len(), parse(10) as usize, "{line}");
            assert_eq!(f.len(), 11 + ports.len() * 8);
            for (i, p) in ports.into_iter().enumerate() {
                let b = 11 + i * 8;
                let [x0, y0, z0] = [parse(b + 2), parse(b + 3), parse(b + 4)];
                let [x1, z1] = [parse(b + 5), parse(b + 7)];
                let direction = facing(b + 1);
                let y = y0 + if p.castle_pool { 0 } else { 3 };
                let expected = match direction {
                    FortressFacing::North => [x0 + 1, y, z1],
                    FortressFacing::South => [x0 + 1, y, z0],
                    FortressFacing::West => [x1, y, z0 + 1],
                    FortressFacing::East => [x0, y, z0 + 1],
                };
                assert_eq!(
                    p.port,
                    FortressPort {
                        position: expected,
                        toward: direction
                    },
                    "{line}"
                );
                assert_eq!(
                    f[b],
                    if p.castle_pool {
                        "minecraft:nesc"
                    } else {
                        "minecraft:nebs"
                    },
                    "{line}"
                );
                observed += 1;
            }
        }
        assert_eq!(observed, 68);
        let bad = |kind, draws| {
            nether_fortress_castle_child_ports(kind, [0; 3], [4; 3], FortressFacing::North, draws)
        };
        assert!(bad(Balcony, None).is_none());
        assert!(bad(Balcony, Some([0, 8])).is_none());
        assert!(bad(Corridor, Some([0, 0])).is_none());
    }

    #[test]
    fn native_fortress_castle_selection_matches_weights_constructors_and_fallbacks() {
        use FortressCastlePieceKind::*;
        let cases = include_str!("../../../tools/datagen/nether-fortress-castle-selection-1.21.11.txt");
        assert_eq!(cases.lines().count(), 576);
        let mut pool = FortressCastlePool::default();
        let mut rng = LegacyRandom::from_seed(0);
        let mut covered = [0; 9];
        for line in cases.lines() {
            let f = line.split(' ').collect::<Vec<_>>();
            let parse = |at: usize| f[at].parse::<i32>().unwrap();
            let mode = parse(1);
            if parse(2) == 0 {
                pool = FortressCastlePool::default();
                rng = LegacyRandom::from_seed(f[0].parse().unwrap());
                rng.next_bounded(4).unwrap(); // native StartPiece orientation
            }
            let facing = match f[5] {
                "north" => FortressFacing::North,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                "east" => FortressFacing::East,
                _ => panic!("unexpected native facing"),
            };
            let mut probes = 0;
            let selected = pool.select(
                FortressPort {
                    position: [-17, parse(4), 29],
                    toward: facing,
                },
                parse(3) as u8,
                &mut rng,
                |_, _| {
                    probes += 1;
                    mode == 2 || mode == 1 && probes == 1
                },
            );
            assert_eq!(probes, parse(6), "{line}");
            assert_eq!(rng.next_i32(), parse(f.len() - 1), "{line}");
            if let Some(piece) = selected {
                let (index, id, extra) = match piece.kind {
                    Some(Corridor) => (0, "minecraft:nesc", 0),
                    Some(Crossing) => (1, "minecraft:nescsc", 0),
                    Some(RightTurn) => (2, "minecraft:nescrt", i32::from(piece.chest_pending)),
                    Some(LeftTurn) => (3, "minecraft:nesclt", i32::from(piece.chest_pending)),
                    Some(Stairs) => (4, "minecraft:neccs", 0),
                    Some(Balcony) => (5, "minecraft:nectb", 0),
                    Some(StalkRoom) => (6, "minecraft:necsr", 0),
                    None => (7, "minecraft:nebef", piece.filler_seed.unwrap()),
                };
                covered[index] += 1;
                assert_eq!(id, f[7], "{line}");
                assert_eq!(piece.min, [parse(8), parse(9), parse(10)], "{line}");
                assert_eq!(piece.max, [parse(11), parse(12), parse(13)], "{line}");
                assert_eq!(extra, parse(14), "{line}");
            } else {
                covered[8] += 1;
                assert_eq!(f[7], "-", "{line}");
            }
        }
        assert!(covered.iter().all(|count| *count > 0));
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
            (0..32)
                .any(|seed| { nether_complex_candidate(seed, ChunkPos::new(i32::MAX, i32::MIN)).is_none() })
        );
    }
}
