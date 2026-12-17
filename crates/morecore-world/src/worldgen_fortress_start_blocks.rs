//! Offline StartPiece in-box writes only. Terrain-dependent supports are excluded.
use crate::worldgen_structure_candidates::{
    FortressBridgePiece, FortressBridgePieceKind, FortressCastlePieceKind, FortressCastleSelection,
    FortressFacing, FortressFirstPiece,
};

/// Select piece indices in supplied container order, as in 1.21.11
/// `StructureStart.placeInChunk`: bounding boxes overlap inclusively in
/// all three axes. This does not evaluate pieces or authorize their effects.
/// Malformed boxes are refused rather than implicitly corrected.
pub fn fortress_chunk_piece_indices(
    piece_bounds: &[([i32; 3], [i32; 3])],
    clip_min: [i32; 3],
    clip_max: [i32; 3],
) -> Option<Vec<usize>> {
    if (0..3).any(|axis| clip_min[axis] > clip_max[axis]) {
        return None;
    }
    let mut selected = Vec::new();
    for (index, &(min, max)) in piece_bounds.iter().enumerate() {
        if (0..3).any(|axis| min[axis] > max[axis]) {
            return None;
        }
        if (0..3).all(|axis| min[axis] <= clip_max[axis] && max[axis] >= clip_min[axis]) {
            selected.push(index);
        }
    }
    Some(selected)
}

#[cfg(test)]
mod chunk_piece_selection_tests {
    use super::*;

    #[test]
    fn native_structure_start_selects_inclusive_xyz_in_container_order() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-chunk-selection-1.21.11.txt");
        assert_eq!(cases.lines().count(), 8);
        let source = [
            [16, 40, 0],
            [15, 50, 0],
            [0, 30, 0],
            [-18, 60, -18],
            [0, 61, 0],
            [0, 39, 16],
            [0, 60, 0],
        ];
        for line in cases.lines() {
            let f = line
                .split_whitespace()
                .map(|s| s.parse::<i32>().unwrap())
                .collect::<Vec<_>>();
            let mut ids = [0, 1, 2, 3, 4, 5, 6];
            if f[0] == 1 {
                ids.reverse();
            }
            let bounds = ids.map(|id| {
                let [x, y, z] = source[id];
                ([x, y, z], [x + 18, y + 9, z + 18])
            });
            let actual = fortress_chunk_piece_indices(&bounds, [0, f[1], 0], [15, f[2], 15])
                .unwrap()
                .into_iter()
                .map(|index| ids[index] as i32)
                .collect::<Vec<_>>();
            assert_eq!(actual, f[3..], "{line}");
        }
        assert_eq!(fortress_chunk_piece_indices(&[], [0; 3], [0; 3]), Some(vec![]));
        assert!(fortress_chunk_piece_indices(&[], [1; 3], [0; 3]).is_none());
        assert!(fortress_chunk_piece_indices(&[([1; 3], [0; 3])], [0; 3], [0; 3]).is_none());
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartBlock {
    Air,
    NetherBricks,
    SoulSand,
    NetherWartAgeZero,
    SourceLava,
    /// Dry fence with NESW connection bits. Each placement requires the native shape check.
    DryFence(u8),
    /// Default half and shape, not waterlogged; only facing varies.
    DryStraightStair(FortressFacing),
}

use StartBlock::{Air, NetherBricks};
const BOXES: [([i32; 6], StartBlock); 20] = [
    ([7, 3, 0, 11, 4, 18], NetherBricks),
    ([0, 3, 7, 18, 4, 11], NetherBricks),
    ([8, 5, 0, 10, 7, 18], Air),
    ([0, 5, 8, 18, 7, 10], Air),
    ([7, 5, 0, 7, 5, 7], NetherBricks),
    ([7, 5, 11, 7, 5, 18], NetherBricks),
    ([11, 5, 0, 11, 5, 7], NetherBricks),
    ([11, 5, 11, 11, 5, 18], NetherBricks),
    ([0, 5, 7, 7, 5, 7], NetherBricks),
    ([11, 5, 7, 18, 5, 7], NetherBricks),
    ([0, 5, 11, 7, 5, 11], NetherBricks),
    ([11, 5, 11, 18, 5, 11], NetherBricks),
    ([7, 2, 0, 11, 2, 5], NetherBricks),
    ([7, 2, 13, 11, 2, 18], NetherBricks),
    ([7, 0, 0, 11, 1, 3], NetherBricks),
    ([7, 0, 15, 11, 1, 18], NetherBricks),
    ([0, 2, 7, 5, 2, 11], NetherBricks),
    ([13, 2, 7, 18, 2, 11], NetherBricks),
    ([0, 0, 7, 3, 1, 11], NetherBricks),
    ([15, 0, 7, 18, 1, 11], NetherBricks),
];

const STRAIGHT_BOXES: [([i32; 6], StartBlock); 16] = [
    ([0, 3, 0, 4, 4, 18], NetherBricks),
    ([1, 5, 0, 3, 7, 18], Air),
    ([0, 5, 0, 0, 5, 18], NetherBricks),
    ([4, 5, 0, 4, 5, 18], NetherBricks),
    ([0, 2, 0, 4, 2, 5], NetherBricks),
    ([0, 2, 13, 4, 2, 18], NetherBricks),
    ([0, 0, 0, 4, 1, 3], NetherBricks),
    ([0, 0, 15, 4, 1, 18], NetherBricks),
    ([0, 1, 1, 0, 4, 1], StartBlock::DryFence(7)),
    ([0, 3, 4, 0, 4, 4], StartBlock::DryFence(7)),
    ([0, 3, 14, 0, 4, 14], StartBlock::DryFence(7)),
    ([0, 1, 17, 0, 4, 17], StartBlock::DryFence(7)),
    ([4, 1, 1, 4, 4, 1], StartBlock::DryFence(13)),
    ([4, 3, 4, 4, 4, 4], StartBlock::DryFence(13)),
    ([4, 3, 14, 4, 4, 14], StartBlock::DryFence(13)),
    ([4, 1, 17, 4, 4, 17], StartBlock::DryFence(13)),
];

const ROOM_BOXES: [([i32; 6], StartBlock); 18] = [
    ([0, 0, 0, 6, 1, 6], NetherBricks),
    ([0, 2, 0, 6, 7, 6], Air),
    ([0, 2, 0, 1, 6, 0], NetherBricks),
    ([0, 2, 6, 1, 6, 6], NetherBricks),
    ([5, 2, 0, 6, 6, 0], NetherBricks),
    ([5, 2, 6, 6, 6, 6], NetherBricks),
    ([0, 2, 0, 0, 6, 1], NetherBricks),
    ([0, 2, 5, 0, 6, 6], NetherBricks),
    ([6, 2, 0, 6, 6, 1], NetherBricks),
    ([6, 2, 5, 6, 6, 6], NetherBricks),
    ([2, 6, 0, 4, 6, 0], NetherBricks),
    ([2, 5, 0, 4, 5, 0], StartBlock::DryFence(10)),
    ([2, 6, 6, 4, 6, 6], NetherBricks),
    ([2, 5, 6, 4, 5, 6], StartBlock::DryFence(10)),
    ([0, 6, 2, 0, 6, 4], NetherBricks),
    ([0, 5, 2, 0, 5, 4], StartBlock::DryFence(5)),
    ([6, 6, 2, 6, 6, 4], NetherBricks),
    ([6, 5, 2, 6, 5, 4], StartBlock::DryFence(5)),
];

const BRIDGE_STAIRS_BOXES: [([i32; 6], StartBlock); 19] = [
    ([0, 0, 0, 6, 1, 6], NetherBricks),
    ([0, 2, 0, 6, 10, 6], Air),
    ([0, 2, 0, 1, 8, 0], NetherBricks),
    ([5, 2, 0, 6, 8, 0], NetherBricks),
    ([0, 2, 1, 0, 8, 6], NetherBricks),
    ([6, 2, 1, 6, 8, 6], NetherBricks),
    ([1, 2, 6, 5, 8, 6], NetherBricks),
    ([0, 3, 2, 0, 5, 4], StartBlock::DryFence(5)),
    ([6, 3, 2, 6, 5, 2], StartBlock::DryFence(5)),
    ([6, 3, 4, 6, 5, 4], StartBlock::DryFence(5)),
    ([5, 2, 5, 5, 2, 5], NetherBricks),
    ([4, 2, 5, 4, 3, 5], NetherBricks),
    ([3, 2, 5, 3, 4, 5], NetherBricks),
    ([2, 2, 5, 2, 5, 5], NetherBricks),
    ([1, 2, 5, 1, 6, 5], NetherBricks),
    ([1, 7, 1, 5, 7, 4], NetherBricks),
    ([6, 8, 2, 6, 8, 4], Air),
    ([2, 6, 0, 4, 8, 0], NetherBricks),
    ([2, 5, 0, 4, 5, 0], StartBlock::DryFence(10)),
];

const SMALL_CORRIDOR_BOXES: [([i32; 6], StartBlock); 9] = [
    ([0, 0, 0, 4, 1, 4], NetherBricks),
    ([0, 2, 0, 4, 5, 4], Air),
    ([0, 2, 0, 0, 5, 4], NetherBricks),
    ([4, 2, 0, 4, 5, 4], NetherBricks),
    ([0, 3, 1, 0, 4, 1], StartBlock::DryFence(5)),
    ([0, 3, 3, 0, 4, 3], StartBlock::DryFence(5)),
    ([4, 3, 1, 4, 4, 1], StartBlock::DryFence(5)),
    ([4, 3, 3, 4, 4, 3], StartBlock::DryFence(5)),
    ([0, 6, 0, 4, 6, 4], NetherBricks),
];

const SMALL_CROSSING_BOXES: [([i32; 6], StartBlock); 7] = [
    ([0, 0, 0, 4, 1, 4], NetherBricks),
    ([0, 2, 0, 4, 5, 4], Air),
    ([0, 2, 0, 0, 5, 0], NetherBricks),
    ([4, 2, 0, 4, 5, 0], NetherBricks),
    ([0, 2, 4, 0, 5, 4], NetherBricks),
    ([4, 2, 4, 4, 5, 4], NetherBricks),
    ([0, 6, 0, 4, 6, 4], NetherBricks),
];

const LEFT_TURN_BOXES: [([i32; 6], StartBlock); 10] = [
    ([0, 0, 0, 4, 1, 4], NetherBricks),
    ([0, 2, 0, 4, 5, 4], Air),
    ([4, 2, 0, 4, 5, 4], NetherBricks),
    ([4, 3, 1, 4, 4, 1], StartBlock::DryFence(5)),
    ([4, 3, 3, 4, 4, 3], StartBlock::DryFence(5)),
    ([0, 2, 0, 0, 5, 0], NetherBricks),
    ([0, 2, 4, 3, 5, 4], NetherBricks),
    ([1, 3, 4, 1, 4, 4], StartBlock::DryFence(10)),
    ([3, 3, 4, 3, 4, 4], StartBlock::DryFence(10)),
    ([0, 6, 0, 4, 6, 4], NetherBricks),
];

const RIGHT_TURN_BOXES: [([i32; 6], StartBlock); 10] = [
    ([0, 0, 0, 4, 1, 4], NetherBricks),
    ([0, 2, 0, 4, 5, 4], Air),
    ([0, 2, 0, 0, 5, 4], NetherBricks),
    ([0, 3, 1, 0, 4, 1], StartBlock::DryFence(5)),
    ([0, 3, 3, 0, 4, 3], StartBlock::DryFence(5)),
    ([4, 2, 0, 4, 5, 0], NetherBricks),
    ([1, 2, 4, 4, 5, 4], NetherBricks),
    ([1, 3, 4, 1, 4, 4], StartBlock::DryFence(10)),
    ([3, 3, 4, 3, 4, 4], StartBlock::DryFence(10)),
    ([0, 6, 0, 4, 6, 4], NetherBricks),
];

const BALCONY_BOXES: [([i32; 6], StartBlock); 21] = [
    ([0, 0, 0, 8, 1, 8], NetherBricks),
    ([0, 2, 0, 8, 5, 8], Air),
    ([0, 6, 0, 8, 6, 5], NetherBricks),
    ([0, 2, 0, 2, 5, 0], NetherBricks),
    ([6, 2, 0, 8, 5, 0], NetherBricks),
    ([1, 3, 0, 1, 4, 0], StartBlock::DryFence(10)),
    ([7, 3, 0, 7, 4, 0], StartBlock::DryFence(10)),
    ([0, 2, 4, 8, 2, 8], NetherBricks),
    ([1, 1, 4, 2, 2, 4], Air),
    ([6, 1, 4, 7, 2, 4], Air),
    ([1, 3, 8, 7, 3, 8], StartBlock::DryFence(10)),
    ([0, 3, 8, 0, 3, 8], StartBlock::DryFence(6)),
    ([8, 3, 8, 8, 3, 8], StartBlock::DryFence(12)),
    ([0, 3, 6, 0, 3, 7], StartBlock::DryFence(5)),
    ([8, 3, 6, 8, 3, 7], StartBlock::DryFence(5)),
    ([0, 3, 4, 0, 5, 5], NetherBricks),
    ([8, 3, 4, 8, 5, 5], NetherBricks),
    ([1, 3, 5, 2, 5, 5], NetherBricks),
    ([6, 3, 5, 7, 5, 5], NetherBricks),
    ([1, 4, 5, 1, 5, 5], StartBlock::DryFence(10)),
    ([7, 4, 5, 7, 5, 5], StartBlock::DryFence(10)),
];

const THRONE_BOXES: [([i32; 6], StartBlock); 27] = [
    ([0, 2, 0, 6, 7, 7], Air),
    ([1, 0, 0, 5, 1, 7], NetherBricks),
    ([1, 2, 1, 5, 2, 7], NetherBricks),
    ([1, 3, 2, 5, 3, 7], NetherBricks),
    ([1, 4, 3, 5, 4, 7], NetherBricks),
    ([1, 2, 0, 1, 4, 2], NetherBricks),
    ([5, 2, 0, 5, 4, 2], NetherBricks),
    ([1, 5, 2, 1, 5, 3], NetherBricks),
    ([5, 5, 2, 5, 5, 3], NetherBricks),
    ([0, 5, 3, 0, 5, 8], NetherBricks),
    ([6, 5, 3, 6, 5, 8], NetherBricks),
    ([1, 5, 8, 5, 5, 8], NetherBricks),
    ([1, 6, 3, 1, 6, 3], StartBlock::DryFence(8)),
    ([5, 6, 3, 5, 6, 3], StartBlock::DryFence(2)),
    ([0, 6, 3, 0, 6, 3], StartBlock::DryFence(3)),
    ([6, 6, 3, 6, 6, 3], StartBlock::DryFence(9)),
    ([0, 6, 4, 0, 6, 7], StartBlock::DryFence(5)),
    ([6, 6, 4, 6, 6, 7], StartBlock::DryFence(5)),
    ([0, 6, 8, 0, 6, 8], StartBlock::DryFence(6)),
    ([6, 6, 8, 6, 6, 8], StartBlock::DryFence(12)),
    ([1, 6, 8, 5, 6, 8], StartBlock::DryFence(10)),
    ([1, 7, 8, 1, 7, 8], StartBlock::DryFence(2)),
    ([2, 7, 8, 4, 7, 8], StartBlock::DryFence(10)),
    ([5, 7, 8, 5, 7, 8], StartBlock::DryFence(8)),
    ([2, 8, 8, 2, 8, 8], StartBlock::DryFence(2)),
    ([3, 8, 8, 3, 8, 8], StartBlock::DryFence(10)),
    ([4, 8, 8, 4, 8, 8], StartBlock::DryFence(8)),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Entrance,
    Throne,
    StalkRoom,
    Balcony,
    EndFiller(i32),
    LeftTurn,
    RightTurn,
    SmallCrossing,
    SmallCorridor,
    BridgeStairs,
    Crossing,
    Straight,
    Room,
    CastleStairs,
}

impl StartBlock {
    pub fn needs_shape_recheck(self) -> bool {
        matches!(self, Self::DryFence(_))
    }

    fn orient(self, facing: FortressFacing) -> Self {
        match (self, facing) {
            (Self::DryStraightStair(mut stair), facing) => {
                use FortressFacing::*;
                if matches!(facing, South | West) {
                    stair = match stair {
                        North => South,
                        South => North,
                        horizontal => horizontal,
                    };
                }
                if matches!(facing, East | West) {
                    stair = match stair {
                        North => East,
                        East => South,
                        South => West,
                        West => North,
                    };
                }
                Self::DryStraightStair(stair)
            }
            (Self::DryFence(mut bits), facing) => {
                use FortressFacing::*;
                if matches!(facing, South | West) {
                    bits = (bits & 10) | ((bits & 1) << 2) | ((bits & 4) >> 2);
                }
                if matches!(facing, East | West) {
                    bits = ((bits << 1) & 15) | (bits >> 3);
                }
                Self::DryFence(bits)
            }
            _ => self,
        }
    }
}

/// Return ordered block-state intents within the piece and an inclusive clip.
/// No terrain reads, downward supports, block updates, or world writes.
pub fn fortress_start_block_intents(
    piece: FortressFirstPiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
) -> Option<Vec<([i32; 3], StartBlock)>> {
    start_intents(piece, Shape::Crossing, clip_min, clip_max, None, |_| Some(false))
}

/// Compose in-box writes and downward support writes in native order. The
/// provider classifies the exact preexisting block using the structure
/// replacement rule (air, liquid blocks, glow lichen, seagrasses). Unknown
/// samples abort the entire plan, and no caller-owned world is mutated.
pub fn fortress_start_intents_with_supports(
    piece: FortressFirstPiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    let descent = piece.min[1].checked_sub(world_min_y)?;
    if !(1..=384).contains(&descent) {
        return None;
    }
    start_intents(
        piece,
        Shape::Crossing,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Non-start crossing uses the same native body and support program as
/// the inherited StartPiece. Refuse all other bridge variants.
pub fn fortress_crossing_intents_with_supports(
    piece: FortressBridgePiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != FortressBridgePieceKind::Crossing {
        return None;
    }
    fortress_start_intents_with_supports(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        clip_min,
        clip_max,
        world_min_y,
        replaceable,
    )
}

/// Compose the proven crossing subset in the caller's native insertion order.
/// Other pieces (including spawners, chests, and lava ticks) fail closed before
/// the first terrain sample. This diagnostic never changes backing terrain.
pub fn fortress_crossing_chunk_overlay(
    pieces: &[FortressBridgePiece],
    chunk_origin: [i32; 2],
    min_y: i32,
    max_y: i32,
    mut replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    use std::collections::BTreeMap;

    let [x, z] = chunk_origin;
    if pieces.len() > 8
        || x.rem_euclid(16) != 0
        || z.rem_euclid(16) != 0
        || !(0..384).contains(&max_y.checked_sub(min_y)?)
        || pieces
            .iter()
            .any(|piece| piece.kind != FortressBridgePieceKind::Crossing)
    {
        return None;
    }
    let lo = [x, min_y, z];
    let hi = [x.checked_add(15)?, max_y, z.checked_add(15)?];
    let mut overlay = BTreeMap::new();
    let mut result = Vec::new();
    for &piece in pieces {
        // A crossing's two banks of support columns are disjoint, and
        // always start below its body: they only depend on earlier pieces.
        let writes =
            fortress_crossing_intents_with_supports(piece, lo, hi, min_y, |pos| match overlay.get(&pos) {
                Some(StartBlock::Air) => Some(true),
                Some(StartBlock::NetherBricks) => Some(false),
                Some(_) => None,
                None => replaceable(pos),
            })?;
        overlay.extend(writes.iter().copied());
        result.extend(writes);
    }
    Some(result)
}

#[cfg(test)]
mod crossing_overlay_tests {
    use super::*;

    #[test]
    fn native_crossing_chunk_overlay_observes_preceding_piece_in_order() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-crossing-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 8);
        for line in cases.lines() {
            let f = line.split_ascii_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => FortressFacing::North,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                "east" => FortressFacing::East,
                _ => panic!("{line}"),
            };
            let order = if f[1] == "0" { [38, 59] } else { [59, 38] };
            let pieces = order.map(|y| FortressBridgePiece {
                kind: FortressBridgePieceKind::Crossing,
                facing,
                min: [0, y, 0],
                max: [18, y + 9, 18],
            });
            let actual =
                fortress_crossing_chunk_overlay(&pieces, [0, 0], 0, 127, |p| Some(p[1] > 32)).unwrap();
            assert_eq!(actual.len(), f[2].parse::<usize>().unwrap(), "{line}");
            let mut hash = 0xcbf29ce484222325_u64;
            for ([x, y, z], block) in actual {
                let kind = match block {
                    StartBlock::Air => 0,
                    StartBlock::NetherBricks => 1,
                    _ => panic!(),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");
            assert!(fortress_crossing_chunk_overlay(&pieces, [0, 0], 0, 127, |_| None).is_none());
            let mut unsupported = pieces;
            unsupported[1].kind = FortressBridgePieceKind::Throne;
            assert!(fortress_crossing_chunk_overlay(&unsupported, [0, 0], 0, 127, |_| panic!()).is_none());
        }
    }
}

/// Ordered writes for the straight bridge, including downward supports
/// and rotated dry fence states. Shape rechecks are separate world work.
pub fn fortress_straight_intents_with_supports(
    piece: FortressBridgePiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != FortressBridgePieceKind::Straight
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::Straight,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Ordered offline room-crossing writes with a replaceability lookup for its
/// 7×7 support footprint. Fences denote a later shape recheck; nothing is applied.
pub fn fortress_room_intents_with_supports(
    piece: FortressBridgePiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != FortressBridgePieceKind::Room
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::Room,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Ordered offline bridge stairs room writes with a replaceability lookup for its
/// 7×7 support footprint. Fences denote a later shape recheck; nothing is applied.
pub fn fortress_bridge_stairs_intents_with_supports(
    piece: FortressBridgePiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != FortressBridgePieceKind::Stairs
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::BridgeStairs,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Native descending castle stairs. Terrain sampling is only for the support
/// columns; stairs are bottom-half/straight/dry on placement.
pub fn fortress_castle_stairs_intents_with_supports(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != Some(FortressCastlePieceKind::Stairs)
        || piece.chest_pending
        || piece.filler_seed.is_some()
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::CastleStairs,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Native small castle corridor; supports are sampled without applying writes.
pub fn fortress_small_corridor_intents_with_supports(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != Some(FortressCastlePieceKind::Corridor)
        || piece.chest_pending
        || piece.filler_seed.is_some()
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::SmallCorridor,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Native small castle corridor crossing; supports are sampled without applying writes.
pub fn fortress_small_crossing_intents_with_supports(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != Some(FortressCastlePieceKind::Crossing)
        || piece.chest_pending
        || piece.filler_seed.is_some()
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::SmallCrossing,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Native balcony block and support intents; does not determine exits.
pub fn fortress_balcony_intents_with_supports(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != Some(FortressCastlePieceKind::Balcony)
        || piece.chest_pending
        || piece.filler_seed.is_some()
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::Balcony,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Native stalk-room states, including age-zero wart over soul sand.
/// No crop ticks or world effects are executed.
pub fn fortress_stalk_room_intents_with_supports(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != Some(FortressCastlePieceKind::StalkRoom)
        || piece.chest_pending
        || piece.filler_seed.is_some()
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::StalkRoom,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Caller observation at the native chest attempt point, after earlier block intents.
/// An unknown target is represented by None rather than a guessed empty block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TurnChestTarget {
    ExistingChest,
    WritableWithChestEntity,
    WritableWithoutChestEntity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TurnChestIntent {
    pub position: [i32; 3],
    pub clear_pending: bool,
    pub write_chest: bool,
    /// When present, seed for the vanilla Nether Bridge loot table.
    pub nether_bridge_loot_seed: Option<i64>,
}

/// Plan only the chest attempt, not its block state, neighbouring reads, or loot contents.
/// Unknown observation/invalid geometry refuses without advancing RNG; an inactive or
/// clipped attempt returns Some(None) without sampling the target.
pub fn fortress_corridor_turn_chest_intent(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    random: &mut crate::worldgen_random::LegacyRandom,
    observe: impl FnOnce([i32; 3]) -> Option<TurnChestTarget>,
) -> Option<Option<TurnChestIntent>> {
    if (0..3).any(|axis| clip_min[axis] > clip_max[axis]) {
        return None;
    }
    let position = fortress_corridor_turn_chest_position(piece, facing)?;
    if !piece.chest_pending || !(0..3).all(|axis| (clip_min[axis]..=clip_max[axis]).contains(&position[axis]))
    {
        return Some(None);
    }
    let target = observe(position)?;
    Some(Some(TurnChestIntent {
        position,
        clear_pending: true,
        write_chest: target != TurnChestTarget::ExistingChest,
        nether_bridge_loot_seed: (target == TurnChestTarget::WritableWithChestEntity)
            .then(|| random.next_u64() as i64),
    }))
}

fn fortress_corridor_turn_chest_position(
    piece: FortressCastleSelection,
    facing: FortressFacing,
) -> Option<[i32; 3]> {
    let x = match piece.kind {
        Some(FortressCastlePieceKind::LeftTurn) => 3,
        Some(FortressCastlePieceKind::RightTurn) => 1,
        _ => return None,
    };
    let [a, b, c] = piece.min;
    let [d, _, e] = piece.max;
    if piece.filler_seed.is_some() || [a.checked_add(4)?, b.checked_add(6)?, c.checked_add(4)?] != piece.max {
        return None;
    }
    Some(match facing {
        FortressFacing::North => [a + x, b + 2, e - 3],
        FortressFacing::South => [a + x, b + 2, c + 3],
        FortressFacing::West => [d - 3, b + 2, c + x],
        FortressFacing::East => [a + 3, b + 2, c + x],
    })
}

fn dry_turn_in_clip(
    mut piece: FortressCastleSelection,
    facing: FortressFacing,
    lo: [i32; 3],
    hi: [i32; 3],
) -> Option<FortressCastleSelection> {
    let pos = fortress_corridor_turn_chest_position(piece, facing)?;
    if piece.chest_pending && (0..3).all(|axis| (lo[axis]..=hi[axis]).contains(&pos[axis])) {
        return None;
    }
    // A clipped-out chest does not consume native RNG or clear pending state.
    // Normalize only this private value for the geometry-only primitive.
    piece.chest_pending = false;
    Some(piece)
}

#[cfg(test)]
mod pending_chest_tests {
    use super::*;
    use crate::worldgen_random::LegacyRandom;

    #[test]
    fn native_turn_chest_intent_matches_position_clip_and_exact_loot_draw() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-pending-chest-1.21.11.txt");
        assert_eq!(cases.lines().count(), 32);
        for line in cases.lines() {
            let f = line.split_ascii_whitespace().collect::<Vec<_>>();
            let num = |i: usize| f[i].parse::<i32>().unwrap();
            let facing = match f[1] {
                "north" => FortressFacing::North,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                "east" => FortressFacing::East,
                _ => panic!("{line}"),
            };
            let mut piece = FortressCastleSelection {
                kind: Some(match f[0] {
                    "left" => FortressCastlePieceKind::LeftTurn,
                    "right" => FortressCastlePieceKind::RightTurn,
                    _ => panic!("{line}"),
                }),
                min: [-21, 48, 29],
                max: [-17, 54, 33],
                chest_pending: true,
                filler_seed: None,
            };
            let pos = [num(3), num(4), num(5)];
            let mode = num(2);
            let mut rng = LegacyRandom::from_seed(42);
            let mut reference = LegacyRandom::from_seed(42);
            assert_eq!(
                fortress_corridor_turn_chest_intent(
                    piece,
                    facing,
                    [100; 3],
                    [115; 3],
                    &mut rng,
                    |_| panic!()
                ),
                Some(None)
            );
            assert_eq!(
                fortress_corridor_turn_chest_intent(piece, facing, piece.min, piece.max, &mut rng, |_| None),
                None
            );
            let (lo, hi) = if mode == 1 {
                (pos, pos)
            } else {
                (piece.min, piece.max)
            };
            let intent = fortress_corridor_turn_chest_intent(piece, facing, lo, hi, &mut rng, |observed| {
                assert_eq!(observed, pos);
                Some(match mode {
                    0 | 1 => TurnChestTarget::WritableWithChestEntity,
                    2 => TurnChestTarget::ExistingChest,
                    3 => TurnChestTarget::WritableWithoutChestEntity,
                    _ => panic!("{line}"),
                })
            })
            .unwrap()
            .unwrap();
            assert!(intent.clear_pending);
            assert_eq!(intent.position, pos);
            assert_eq!(intent.write_chest, num(6) != 0);
            let expected = (mode <= 1).then(|| f[7].parse::<i64>().unwrap());
            assert_eq!(intent.nether_bridge_loot_seed, expected);
            if mode <= 1 {
                assert_eq!(Some(reference.next_u64() as i64), expected);
            }
            piece.chest_pending = false;
            assert_eq!(
                fortress_corridor_turn_chest_intent(
                    piece,
                    facing,
                    piece.min,
                    piece.max,
                    &mut rng,
                    |_| panic!()
                ),
                Some(None)
            );
            assert_eq!(rng.next_u64(), reference.next_u64());
        }
    }
}

/// Native small castle corridor turns without a pending chest.
/// Pending chest requires a separate world-sensitive placement plan.
pub fn fortress_corridor_turn_intents_with_supports(
    piece: FortressCastleSelection,
    facing: FortressFacing,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    let shape = match piece.kind {
        Some(FortressCastlePieceKind::LeftTurn) => Shape::LeftTurn,
        Some(FortressCastlePieceKind::RightTurn) => Shape::RightTurn,
        _ => return None,
    };
    if piece.chest_pending
        || piece.filler_seed.is_some()
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing,
            min: piece.min,
            max: piece.max,
        },
        shape,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

/// Native bridge terminator. The seed belongs to this piece, not the
/// caller's placement stream. It never needs a block read or support.
pub fn fortress_end_filler_intents(
    piece: FortressBridgePiece,
    filler_seed: Option<i32>,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != FortressBridgePieceKind::EndFiller {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::EndFiller(filler_seed?),
        clip_min,
        clip_max,
        None,
        |_| Some(false),
    )
}

/// Native throne geometry for the persisted already-placed spawner path.
/// An unplaced spawner requires a separate world-sensitive plan.
pub fn fortress_throne_intents_with_supports(
    piece: FortressBridgePiece,
    has_placed_spawner: bool,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if !has_placed_spawner {
        return None;
    }
    fortress_throne_geometry(piece, clip_min, clip_max, world_min_y, replaceable)
}

fn throne_dimensions(facing: FortressFacing) -> [i32; 3] {
    if matches!(facing, FortressFacing::East | FortressFacing::West) {
        [8, 7, 6]
    } else {
        [6, 7, 8]
    }
}

fn fortress_throne_spawner_position(piece: FortressBridgePiece) -> Option<[i32; 3]> {
    let [a, b, c] = piece.min;
    let [d, _, e] = piece.max;
    let [dx, dy, dz] = throne_dimensions(piece.facing);
    if piece.kind != FortressBridgePieceKind::Throne
        || [a.checked_add(dx)?, b.checked_add(dy)?, c.checked_add(dz)?] != piece.max
    {
        return None;
    }
    // Native throne spawner is local (3, 5, 5); only its rotated box position
    // matters here. No placed-state, block entity, or RNG is consulted.
    Some(match piece.facing {
        FortressFacing::North => [a + 3, b + 5, e - 5],
        FortressFacing::South => [a + 3, b + 5, c + 5],
        FortressFacing::West => [d - 5, b + 5, c + 3],
        FortressFacing::East => [a + 5, b + 5, c + 3],
    })
}

fn fortress_throne_geometry(
    piece: FortressBridgePiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    if piece.kind != FortressBridgePieceKind::Throne
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    start_intents(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::Throne,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )
}

const ENTRANCE_LAVA_LOCAL: [i32; 3] = [6, 5, 6];

fn fortress_entrance_lava_position(piece: FortressBridgePiece) -> Option<[i32; 3]> {
    // The local center of the 13×13 footprint is invariant under rotation.
    let [x, y, z] = piece.min;
    let [dx, dy, dz] = ENTRANCE_LAVA_LOCAL;
    Some([x.checked_add(dx)?, y.checked_add(dy)?, z.checked_add(dz)?])
}

/// Ordered entrance block intents plus the optional final, delay-zero lava tick.
/// The tick is only described; the caller must not run it before all writes.
pub struct FortressEntrancePlan {
    pub blocks: Vec<([i32; 3], StartBlock)>,
    pub lava_tick_after_blocks: Option<[i32; 3]>,
}

pub fn fortress_entrance_intents_with_supports(
    piece: FortressBridgePiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    world_min_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<FortressEntrancePlan> {
    if piece.kind != FortressBridgePieceKind::Entrance
        || !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?)
    {
        return None;
    }
    let blocks = start_intents(
        FortressFirstPiece {
            facing: piece.facing,
            min: piece.min,
            max: piece.max,
        },
        Shape::Entrance,
        clip_min,
        clip_max,
        Some(world_min_y + 1),
        replaceable,
    )?;
    let lava_tick_after_blocks = blocks
        .last()
        .and_then(|&(pos, block)| (block == StartBlock::SourceLava).then_some(pos));
    Some(FortressEntrancePlan {
        blocks,
        lava_tick_after_blocks,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressDryFenceShapeChange {
    pub pos: [i32; 3],
    pub before_nesw: u8,
    pub after_nesw: u8,
}

/// Resolve generated fence marks against the complete owned scratch write
/// list and explicitly observed neighbors, including across chunk seams.
/// This is only the dry air/brick/nether-fence subset of the native shape
/// calculation. Changes are returned in section/list order; no ticks,
/// propagation, block-entity work, upgrade work, or writes are performed.
pub fn fortress_dry_fence_shape_changes(
    intents: &[FortressChunkIntent],
    chunk_origin: [i32; 2],
    min_y: i32,
    max_y: i32,
    observe: impl FnMut([i32; 3]) -> Option<StartBlock>,
) -> Option<Vec<FortressDryFenceShapeChange>> {
    fortress_dry_fence_shape_changes_impl(intents, chunk_origin, min_y, max_y, false, observe)
}

/// Resolve only marked, dry Nether brick fences while allowing observed dry
/// bottom-half straight stairs, soul sand and age-zero Nether wart neighbors.
/// Unmarked tiles are never modified. The whole preview is refused if a
/// later write leaves one of these additional kinds on a marked coordinate,
/// or if any required neighbor is unknown or outside the supported palette.
pub fn fortress_dry_typed_fence_shape_changes(
    intents: &[FortressChunkIntent],
    chunk_origin: [i32; 2],
    min_y: i32,
    max_y: i32,
    observe: impl FnMut([i32; 3]) -> Option<StartBlock>,
) -> Option<Vec<FortressDryFenceShapeChange>> {
    fortress_dry_fence_shape_changes_impl(intents, chunk_origin, min_y, max_y, true, observe)
}

const FORTRESS_FENCE_SIDES: [&str; 4] = ["north", "east", "south", "west"];

fn offline_dry_fortress_fence_state(bits: u8) -> Option<morecore_data::BlockState> {
    if bits >= 16 {
        return None;
    }
    let base = morecore_data::BlockState::default_of("nether_brick_fence")?.with("waterlogged", "false")?;
    FORTRESS_FENCE_SIDES
        .into_iter()
        .enumerate()
        .try_fold(base, |state, (i, side)| {
            state.with(side, if bits & (1 << i) == 0 { "false" } else { "true" })
        })
}

fn offline_dry_fortress_block_state(block: StartBlock) -> Option<morecore_data::BlockState> {
    use morecore_data::BlockState;
    match block {
        StartBlock::Air => Some(BlockState::AIR),
        StartBlock::NetherBricks => BlockState::default_of("nether_bricks"),
        StartBlock::SoulSand => BlockState::default_of("soul_sand"),
        StartBlock::NetherWartAgeZero => BlockState::parse("nether_wart[age=0]"),
        StartBlock::DryFence(bits) => offline_dry_fortress_fence_state(bits),
        StartBlock::DryStraightStair(facing) => {
            let facing = match facing {
                FortressFacing::North => "north",
                FortressFacing::East => "east",
                FortressFacing::South => "south",
                FortressFacing::West => "west",
            };
            BlockState::parse("nether_brick_stairs[half=bottom,shape=straight,waterlogged=false]")?
                .with("facing", facing)
        }
        StartBlock::SourceLava => None,
    }
}

fn observe_offline_dry_fortress_block(state: morecore_data::BlockState) -> Option<StartBlock> {
    if !state.is_valid() {
        return None;
    }
    if state.is_air() {
        return Some(StartBlock::Air);
    }
    match state.block().name {
        "nether_bricks" => Some(StartBlock::NetherBricks),
        "soul_sand" => Some(StartBlock::SoulSand),
        "nether_wart" if state.get("age") == Some("0") => Some(StartBlock::NetherWartAgeZero),
        "nether_brick_stairs"
            if state.get("half") == Some("bottom")
                && state.get("shape") == Some("straight")
                && state.get("waterlogged") == Some("false") =>
        {
            let facing = match state.get("facing")? {
                "north" => FortressFacing::North,
                "east" => FortressFacing::East,
                "south" => FortressFacing::South,
                "west" => FortressFacing::West,
                _ => return None,
            };
            Some(StartBlock::DryStraightStair(facing))
        }
        "nether_brick_fence" if state.get("waterlogged") == Some("false") => {
            let bits = FORTRESS_FENCE_SIDES
                .into_iter()
                .enumerate()
                .try_fold(0_u8, |bits, (i, side)| match state.get(side)? {
                    "false" => Some(bits),
                    "true" => Some(bits | (1 << i)),
                    _ => None,
                })?;
            Some(StartBlock::DryFence(bits))
        }
        _ => None,
    }
}

/// Apply the ordered dry fortress palette, including straight bottom stairs,
/// soul sand, and age-zero Nether wart, plus the proven fence postpass to
/// one owned unlit Nether scratch chunk. Read the other chunks solely through
/// the seam callback. Unknown neighbors, unmodeled states, or malformed marks
/// refuse the entire transaction. No ticks, propagation, or files are touched.
pub fn apply_offline_dry_fortress_fence_intents(
    chunk: &mut crate::Chunk,
    intents: &[FortressChunkIntent],
    mut observe_seam: impl FnMut([i32; 3]) -> Option<morecore_data::BlockState>,
) -> Option<Vec<FortressDryFenceShapeChange>> {
    if chunk.dimension() != morecore_types::Dimension::Nether
        || chunk.min_y() != 0
        || chunk.height() != 128
        || chunk.block_light().iter().any(|layer| !layer.is_dark())
    {
        return None;
    }
    let pos = chunk.pos();
    let origin = [pos.x.checked_mul(16)?, pos.z.checked_mul(16)?];
    let changes = fortress_dry_typed_fence_shape_changes(intents, origin, 0, 127, |at @ [x, y, z]| {
        let state = if x.div_euclid(16) == pos.x && z.div_euclid(16) == pos.z {
            chunk.block(x, y, z)
        } else {
            observe_seam(at)?
        };
        observe_offline_dry_fortress_block(state)
    })?;
    if intents.is_empty() {
        return Some(changes);
    }
    let mut staged = chunk.clone();
    for &intent in intents {
        let FortressChunkIntent::SetBlock {
            pos: [x, y, z],
            block,
        } = intent
        else {
            continue;
        };
        let prior = staged.block(x, y, z);
        if observe_offline_dry_fortress_block(prior).is_none() && prior.block().name != "netherrack" {
            return None;
        }
        let state = offline_dry_fortress_block_state(block)?;
        staged.set_block_deferred_light(x, y, z, state)?;
    }
    for change in &changes {
        let [x, y, z] = change.pos;
        let expected = offline_dry_fortress_fence_state(change.before_nesw)?;
        if staged.block(x, y, z) != expected {
            return None;
        }
        let state = offline_dry_fortress_fence_state(change.after_nesw)?;
        staged.set_block_deferred_light(x, y, z, state)?;
    }
    *chunk = staged;
    Some(changes)
}

fn fortress_dry_fence_shape_changes_impl(
    intents: &[FortressChunkIntent],
    chunk_origin: [i32; 2],
    min_y: i32,
    max_y: i32,
    allow_typed: bool,
    mut observe: impl FnMut([i32; 3]) -> Option<StartBlock>,
) -> Option<Vec<FortressDryFenceShapeChange>> {
    use std::collections::BTreeMap;

    let [x, z] = chunk_origin;
    if intents.len() > 262_144
        || x.rem_euclid(16) != 0
        || z.rem_euclid(16) != 0
        || !(0..384).contains(&max_y.checked_sub(min_y)?)
    {
        return None;
    }
    let inside = |[px, py, pz]: [i32; 3]| {
        px.div_euclid(16) == x.div_euclid(16)
            && pz.div_euclid(16) == z.div_euclid(16)
            && (min_y..=max_y).contains(&py)
    };
    let mut snapshot = BTreeMap::new();
    let mut marks = Vec::new();
    let mut expected = None;
    for &intent in intents {
        match intent {
            FortressChunkIntent::SetBlock { pos, block } if expected.is_none() && inside(pos) => {
                match block {
                    StartBlock::Air | StartBlock::NetherBricks => {}
                    StartBlock::DryFence(bits) if bits < 16 => expected = Some(pos),
                    StartBlock::DryStraightStair(_)
                    | StartBlock::SoulSand
                    | StartBlock::NetherWartAgeZero
                        if allow_typed => {}
                    _ => return None,
                }
                snapshot.insert(pos, block);
            }
            FortressChunkIntent::MarkFenceShape { pos } if expected == Some(pos) => {
                expected = None;
                marks.push(pos);
            }
            _ => return None,
        }
    }
    if expected.is_some() {
        return None;
    }

    // A native mark can outlive the fence that generated it. Only resolve
    // marks that still point to fences or prior verified invariant blocks.
    if marks.iter().any(|pos| {
        !matches!(
            snapshot.get(pos),
            Some(StartBlock::Air | StartBlock::NetherBricks | StartBlock::DryFence(_))
        )
    }) {
        return None;
    }

    // Horizontal neighbors may come from an adjacent chunk, but the
    // observer must never be called outside the declared world height.
    if marks.iter().any(|pos| {
        matches!(snapshot.get(pos), Some(StartBlock::DryFence(_))) && (pos[1] == min_y || pos[1] == max_y)
    }) {
        return None;
    }

    // Generated per-section mark lists preserve insertion order within a section.
    marks.sort_by_key(|pos| pos[1].div_euclid(16));
    let mut changes = Vec::new();
    for pos in marks {
        let before_nesw = match *snapshot.get(&pos)? {
            StartBlock::DryFence(bits) => bits,
            // A later placement can overwrite a marked fence with an
            // invariant dry block before the postprocessing pass.
            StartBlock::Air | StartBlock::NetherBricks => continue,
            _ => return None,
        };
        let mut after_nesw = 0;
        // Block.updateFromNeighbourShapes visits W/E/N/S/down/up. Vertical
        // samples cannot change this fence but still must be in our domain.
        for ([dx, dy, dz], bit) in [
            ([-1, 0, 0], 8),
            ([1, 0, 0], 2),
            ([0, 0, -1], 1),
            ([0, 0, 1], 4),
            ([0, -1, 0], 0),
            ([0, 1, 0], 0),
        ] {
            let at = [
                pos[0].checked_add(dx)?,
                pos[1].checked_add(dy)?,
                pos[2].checked_add(dz)?,
            ];
            let seen = snapshot.get(&at).copied().or_else(|| observe(at))?;
            match seen {
                StartBlock::Air => {}
                StartBlock::NetherBricks => after_nesw |= bit,
                StartBlock::DryFence(bits) if bits < 16 => after_nesw |= bit,
                StartBlock::SoulSand if allow_typed => after_nesw |= bit,
                StartBlock::NetherWartAgeZero if allow_typed => {}
                StartBlock::DryStraightStair(facing) if allow_typed => {
                    // The single full horizontal face of the straight
                    // bottom-half stair faces its ascending direction.
                    let opposite_from_fence = match facing {
                        FortressFacing::North => 4,
                        FortressFacing::East => 8,
                        FortressFacing::South => 1,
                        FortressFacing::West => 2,
                    };
                    after_nesw |= bit & opposite_from_fence;
                }
                _ => return None,
            }
        }
        if after_nesw != before_nesw {
            snapshot.insert(pos, StartBlock::DryFence(after_nesw));
            changes.push(FortressDryFenceShapeChange {
                pos,
                before_nesw,
                after_nesw,
            });
        }
    }
    Some(changes)
}

#[cfg(test)]
mod typed_dry_fence_shape_tests {
    use super::*;
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressFacing::{East, North, South, West};
    use StartBlock::{Air, DryFence, DryStraightStair, NetherBricks, NetherWartAgeZero, SoulSand};

    #[test]
    fn offline_typed_fortress_application_matches_native_stairs_and_crop_neighbors() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-typed-fence-shape-1.21.11.txt");
        assert_eq!(cases.lines().count(), 344);
        let pos = [15, 47, 0];
        let neighbors = [
            [15, 47, -1],
            [16, 47, 0],
            [15, 47, 1],
            [14, 47, 0],
            [15, 46, 0],
            [15, 48, 0],
        ];
        let mapping = [
            Air,
            NetherBricks,
            DryFence(9),
            DryStraightStair(North),
            DryStraightStair(East),
            DryStraightStair(South),
            DryStraightStair(West),
            SoulSand,
            NetherWartAgeZero,
        ];
        for line in cases.lines() {
            let f = line
                .split_whitespace()
                .map(|s| s.parse::<u8>().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(f.len(), 8);
            let states = [0, 1, 2, 3, 4, 5].map(|i| mapping[usize::from(f[i])]);
            let (before_nesw, after_nesw) = (f[6], f[7]);
            let mut intents = vec![
                SetBlock {
                    pos,
                    block: DryFence(before_nesw),
                },
                MarkFenceShape { pos },
            ];
            // Keep seam samples external, use the completed scratch overlay
            // for all other types except a second, independently marked fence.
            for i in 2..6 {
                if !matches!(states[i], DryFence(_)) {
                    intents.push(SetBlock {
                        pos: neighbors[i],
                        block: states[i],
                    });
                }
            }
            let mut external = Vec::new();
            let actual = fortress_dry_typed_fence_shape_changes(&intents, [0, 0], 0, 127, |at| {
                let i = neighbors.iter().position(|&p| p == at).unwrap();
                assert!(i < 2 || matches!(states[i], DryFence(_)));
                external.push(i);
                Some(states[i])
            })
            .unwrap();
            let mut chunk = crate::Chunk::new_in_dimension(
                morecore_types::ChunkPos::new(0, 0),
                0,
                128,
                0,
                morecore_types::Dimension::Nether,
            );
            let encode = |state| offline_dry_fortress_block_state(state).unwrap();
            for i in 2..6 {
                if matches!(states[i], DryFence(_)) {
                    let [x, y, z] = neighbors[i];
                    chunk
                        .set_block_deferred_light(x, y, z, encode(states[i]))
                        .unwrap();
                }
            }
            let bad_seam = morecore_data::BlockState::parse("nether_brick_stairs[half=top]").unwrap();
            assert!(
                apply_offline_dry_fortress_fence_intents(&mut chunk, &intents, |_| Some(bad_seam)).is_none()
            );
            assert_eq!(chunk.block(15, 47, 0), encode(Air));
            let applied = apply_offline_dry_fortress_fence_intents(&mut chunk, &intents, |at| {
                (0..2).find(|&i| neighbors[i] == at).map(|i| encode(states[i]))
            })
            .unwrap();
            assert_eq!(applied, actual, "{line}");
            assert_eq!(chunk.block(15, 47, 0), encode(DryFence(after_nesw)), "{line}");
            for i in 2..6 {
                let [x, y, z] = neighbors[i];
                let state = chunk.block(x, y, z);
                assert_eq!(
                    observe_offline_dry_fortress_block(state),
                    Some(states[i]),
                    "{line}"
                );
                match states[i] {
                    DryStraightStair(facing) => {
                        let direction = match facing {
                            North => "north",
                            East => "east",
                            South => "south",
                            West => "west",
                        };
                        assert_eq!(state.get("facing"), Some(direction));
                        assert_eq!(state.get("half"), Some("bottom"));
                        assert_eq!(state.get("shape"), Some("straight"));
                        assert_eq!(state.get("waterlogged"), Some("false"));
                    }
                    NetherWartAgeZero => assert_eq!(state.get("age"), Some("0")),
                    _ => {}
                }
            }
            assert!(external.contains(&0) && external.contains(&1));
            if before_nesw == after_nesw {
                assert!(actual.is_empty(), "{line}");
            } else {
                assert_eq!(
                    actual,
                    [FortressDryFenceShapeChange {
                        pos,
                        before_nesw,
                        after_nesw
                    }],
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn typed_shape_pass_does_not_process_stairs_or_crops_as_mark_centers() {
        let first = [15, 47, 0];
        let second = [15, 63, 0];
        let marked = |pos| {
            [
                SetBlock {
                    pos,
                    block: DryFence(0),
                },
                MarkFenceShape { pos },
            ]
        };
        for block in [DryStraightStair(East), SoulSand, NetherWartAgeZero] {
            let plain = SetBlock { pos: second, block };
            assert!(
                fortress_dry_typed_fence_shape_changes(&[plain], [0, 0], 0, 127, |_| panic!(
                    "unmarked dry tile sampled terrain"
                ))
                .unwrap()
                .is_empty()
            );
            let mut events = [marked(first), marked(second)].concat();
            events.push(plain);
            assert!(
                fortress_dry_typed_fence_shape_changes(&events, [0, 0], 0, 127, |_| panic!(
                    "unmodeled overwritten mark sampled terrain"
                ))
                .is_none()
            );
        }

        let events = marked(first);
        assert!(
            fortress_dry_typed_fence_shape_changes(&events, [0, 0], 0, 127, |[x, _, _]| {
                if x == 16 { None } else { Some(Air) }
            })
            .is_none()
        );
        assert!(
            fortress_dry_typed_fence_shape_changes(&events, [0, 0], 0, 127, |[x, _, _]| Some(if x == 16 {
                StartBlock::SourceLava
            } else {
                Air
            }))
            .is_none()
        );
        assert!(
            fortress_dry_typed_fence_shape_changes(&events, [0, 0], 0, 127, |[x, _, _]| Some(if x == 16 {
                DryFence(16)
            } else {
                Air
            }))
            .is_none()
        );
    }
}

#[cfg(test)]
mod dry_fence_shape_tests {
    use super::*;
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use StartBlock::{Air, DryFence, NetherBricks};

    #[test]
    fn offline_dry_fortress_fence_application_matches_native_palette_and_seams() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-dry-fence-shape-1.21.11.txt");
        assert_eq!(cases.lines().count(), 162);
        let pos = [15, 47, 0];
        let nesw = [[15, 47, -1], [16, 47, 0], [15, 47, 1], [14, 47, 0]];
        for line in cases.lines() {
            let f = line
                .split_whitespace()
                .map(|s| s.parse::<u8>().unwrap())
                .collect::<Vec<_>>();
            let [layout, before_nesw, after_nesw] = f[..] else {
                panic!("{line}")
            };
            let mut code = layout;
            let states = [0u8, 1, 2, 3].map(|i| {
                let state = match code % 3 {
                    0 => Air,
                    1 => NetherBricks,
                    _ => DryFence((layout + i * 7) & 15),
                };
                code /= 3;
                state
            });
            let mut intents = vec![
                SetBlock {
                    pos,
                    block: DryFence(before_nesw),
                },
                MarkFenceShape { pos },
            ];
            let mut sampled_after_writes = Vec::new();
            for i in [2, 3] {
                if !matches!(states[i], DryFence(_)) {
                    intents.push(SetBlock {
                        pos: nesw[i],
                        block: states[i],
                    });
                }
            }
            let actual = fortress_dry_fence_shape_changes(&intents, [0, 0], 0, 127, |at| {
                sampled_after_writes.push(at);
                if let Some(i) = nesw.iter().position(|&p| p == at) {
                    assert!(
                        i < 2 || matches!(states[i], DryFence(_)),
                        "sampled an owned write"
                    );
                    Some(states[i])
                } else {
                    Some(match at {
                        [15, 46, 0] => NetherBricks,
                        [15, 48, 0] => Air,
                        _ => panic!("unexpected neighbor"),
                    })
                }
            })
            .unwrap();
            let mut chunk = crate::Chunk::new_in_dimension(
                morecore_types::ChunkPos::new(0, 0),
                0,
                128,
                0,
                morecore_types::Dimension::Nether,
            );
            let encode = |state| match state {
                Air => morecore_data::BlockState::AIR,
                NetherBricks => morecore_data::BlockState::default_of("nether_bricks").unwrap(),
                DryFence(bits) => offline_dry_fortress_fence_state(bits).unwrap(),
                _ => panic!("unsupported fixture"),
            };
            for i in [2, 3] {
                let [x, y, z] = nesw[i];
                let prior = if matches!(states[i], DryFence(_)) {
                    states[i]
                } else {
                    Air
                };
                chunk.set_block_deferred_light(x, y, z, encode(prior)).unwrap();
            }
            chunk
                .set_block_deferred_light(15, 46, 0, encode(NetherBricks))
                .unwrap();
            assert!(apply_offline_dry_fortress_fence_intents(&mut chunk, &intents, |_| None).is_none());
            assert_eq!(chunk.block(15, 47, 0), encode(Air));
            let applied = apply_offline_dry_fortress_fence_intents(&mut chunk, &intents, |at| {
                (0..2).find(|&i| nesw[i] == at).map(|i| encode(states[i]))
            })
            .unwrap();
            assert_eq!(applied, actual, "{line}");
            assert_eq!(chunk.block(15, 47, 0), encode(DryFence(after_nesw)), "{line}");
            for i in [2, 3] {
                let [x, y, z] = nesw[i];
                assert_eq!(chunk.block(x, y, z), encode(states[i]), "{line}");
            }
            assert_eq!(chunk.block(15, 46, 0), encode(NetherBricks));
            assert!(sampled_after_writes.contains(&nesw[0]) && sampled_after_writes.contains(&nesw[1]));
            if before_nesw == after_nesw {
                assert!(actual.is_empty(), "{line}");
            } else {
                assert_eq!(
                    actual,
                    [FortressDryFenceShapeChange {
                        pos,
                        before_nesw,
                        after_nesw
                    }],
                    "{line}"
                );
            }
        }
    }

    #[test]
    fn fence_postprocessing_refuses_vertical_edges_before_observing() {
        let fence = |pos| {
            [
                SetBlock {
                    pos,
                    block: DryFence(0),
                },
                MarkFenceShape { pos },
            ]
        };
        let interior = [15, 40, 0];
        for edge in [[15, -16, 0], [15, 63, 0]] {
            let mut events = [fence(interior), fence(edge)].concat();
            assert!(fortress_dry_fence_shape_changes(&events, [0, 0], -16, 63, |_| panic!()).is_none());
            events.push(SetBlock {
                pos: edge,
                block: Air,
            });
            let changes = fortress_dry_fence_shape_changes(&events, [0, 0], -16, 63, |[x, y, _]| {
                assert!((-16..=63).contains(&y));
                Some(if x == 16 { NetherBricks } else { Air })
            })
            .unwrap();
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].pos, interior);
            assert_eq!(changes[0].after_nesw, 2);
        }
    }

    #[test]
    fn postprocessing_is_bounded_and_refuses_unknown_neighbors() {
        let upper = [15, 63, 0];
        let lower = [15, 47, 0];
        let fence = |pos| {
            [
                SetBlock {
                    pos,
                    block: DryFence(0),
                },
                MarkFenceShape { pos },
            ]
        };
        let mut events = [fence(upper), fence(lower), fence(lower)].concat();
        let resolved = fortress_dry_fence_shape_changes(&events, [0, 0], 0, 127, |[x, _, _]| {
            Some(if x == 16 { NetherBricks } else { Air })
        })
        .unwrap();
        assert_eq!(
            resolved.iter().map(|change| change.pos).collect::<Vec<_>>(),
            [lower, upper]
        );
        assert!(resolved.iter().all(|change| change.after_nesw == 2));
        assert!(
            fortress_dry_fence_shape_changes(&events, [0, 0], 0, 127, |[x, _, _]| {
                if x == 16 { None } else { Some(Air) }
            })
            .is_none()
        );
        assert!(
            fortress_dry_fence_shape_changes(&events, [0, 0], 0, 127, |[x, _, _]| {
                Some(if x == 16 { StartBlock::SourceLava } else { Air })
            })
            .is_none()
        );
        events.push(SetBlock {
            pos: upper,
            block: NetherBricks,
        });
        events.push(SetBlock {
            pos: lower,
            block: Air,
        });
        assert!(
            fortress_dry_fence_shape_changes(&events, [0, 0], 0, 127, |_| panic!())
                .unwrap()
                .is_empty()
        );
        events.extend(fence([16, 47, 0]));
        assert!(fortress_dry_fence_shape_changes(&events, [0, 0], 0, 127, |_| panic!()).is_none());
    }
}

/// Preview a flat list of crossing and bridge-end-filler pieces for one
/// full-height chunk. Select as StructureStart does, then apply each modeled
/// piece to a private overlay in its original container order. The optional
/// seed is required only for an intersecting end filler. Unsupported selected
/// pieces (including live effects) are refused before any terrain samples.
pub fn fortress_simple_start_chunk_overlay(
    pieces: &[(FortressBridgePiece, Option<i32>)],
    chunk_origin: [i32; 2],
    world_min_y: i32,
    world_max_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    fortress_start_chunk_overlay_impl(
        bridge_chunk_pieces(pieces),
        chunk_origin,
        world_min_y,
        world_max_y,
        false,
        8,
        replaceable,
    )?
    .into_iter()
    .map(|intent| match intent {
        FortressChunkIntent::SetBlock { pos, block } => Some((pos, block)),
        FortressChunkIntent::MarkFenceShape { .. } => None,
    })
    .collect()
}

/// Apply the dry crossing/end-filler subset to a single owned, unlit Nether
/// scratch chunk. Actual blocks supply the support observations; unsupported
/// effects and invalid clips leave the chunk untouched. No lighting, ticks,
/// structure metadata, block entities, or world files are updated.
pub fn place_offline_fortress_crossings_and_fillers(
    pieces: &[(FortressBridgePiece, Option<i32>)],
    chunk: &mut crate::Chunk,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    use morecore_data::BlockState;
    if chunk.dimension() != morecore_types::Dimension::Nether
        || chunk.min_y() != 0
        || chunk.height() != 128
        || chunk.block_light().iter().any(|layer| !layer.is_dark())
    {
        return None;
    }
    let pos = chunk.pos();
    let x0 = pos.x.checked_mul(16)?;
    let z0 = pos.z.checked_mul(16)?;
    let intents = fortress_simple_start_chunk_overlay(pieces, [x0, z0], 0, 127, |[x, y, z]| {
        if x.div_euclid(16) != pos.x || z.div_euclid(16) != pos.z || !(0..128).contains(&y) {
            return None;
        }
        let block = chunk.block(x, y, z);
        Some(
            block.is_air()
                || matches!(
                    block.block().name,
                    "water" | "lava" | "glow_lichen" | "seagrass" | "tall_seagrass"
                ),
        )
    })?;
    if intents.is_empty() {
        return Some(intents);
    }
    let mut staged = chunk.clone();
    let bricks = BlockState::default_of("nether_bricks")?;
    for &([x, y, z], block) in &intents {
        if x.div_euclid(16) != pos.x || z.div_euclid(16) != pos.z || !(0..128).contains(&y) {
            return None;
        }
        // A carved scratch input has no block entities. Refuse unmodeled
        // target states rather than silently dropping effects such as a chest.
        let prior = staged.block(x, y, z);
        if !prior.is_air()
            && !matches!(
                prior.block().name,
                "netherrack"
                    | "basalt"
                    | "blackstone"
                    | "bedrock"
                    | "soul_sand"
                    | "soul_soil"
                    | "gravel"
                    | "magma_block"
                    | "glowstone"
                    | "water"
                    | "lava"
                    | "glow_lichen"
                    | "seagrass"
                    | "tall_seagrass"
                    | "nether_bricks"
            )
        {
            return None;
        }
        let state = match block {
            StartBlock::Air => BlockState::AIR,
            StartBlock::NetherBricks => bricks,
            _ => return None,
        };
        staged.set_block_deferred_light(x, y, z, state)?;
    }
    *chunk = staged;
    Some(intents)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressChunkIntent {
    SetBlock {
        pos: [i32; 3],
        block: StartBlock,
    },
    /// Schedule a fence shape recheck, not the result of performing it.
    MarkFenceShape {
        pos: [i32; 3],
    },
}

/// Preview supported bridge crossing, end filler, straight bridge, room
/// crossing, and bridge stair room pieces in StructureStart order. Native fence marks are emitted
/// immediately after their block intent, but are never executed here.
pub fn fortress_start_chunk_overlay_intents(
    pieces: &[(FortressBridgePiece, Option<i32>)],
    chunk_origin: [i32; 2],
    world_min_y: i32,
    world_max_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<FortressChunkIntent>> {
    fortress_start_chunk_overlay_impl(
        bridge_chunk_pieces(pieces),
        chunk_origin,
        world_min_y,
        world_max_y,
        true,
        8,
        replaceable,
    )
}

/// Piece metadata for the supported no-write diagnostic. Live piece effects,
/// including pending chest work, are not represented as executable operations.
#[derive(Clone, Copy, Debug)]
pub enum FortressChunkPiece {
    Bridge {
        piece: FortressBridgePiece,
        filler_seed: Option<i32>,
    },
    Castle {
        piece: FortressCastleSelection,
        facing: FortressFacing,
    },
}

/// Preview supported bridge pieces, small castle corridors, small castle
/// corridor crossings, castle corridor stairs and balconies in native list order.
/// Stalk rooms preserve dry crop states without growth. Corridor turns allow
/// only no pending chest or a pending chest outside the clip. Entrance geometry is
/// supported only when its lava source is outside the clip; a throne likewise
/// requires its spawner position outside. Any other selected program is refused.
pub fn fortress_mixed_start_chunk_overlay_intents(
    pieces: &[FortressChunkPiece],
    chunk_origin: [i32; 2],
    world_min_y: i32,
    world_max_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<FortressChunkIntent>> {
    fortress_start_chunk_overlay_impl(
        pieces.iter().copied(),
        chunk_origin,
        world_min_y,
        world_max_y,
        true,
        8,
        replaceable,
    )
}

fn bridge_chunk_pieces(
    pieces: &[(FortressBridgePiece, Option<i32>)],
) -> impl Iterator<Item = FortressChunkPiece> + '_ {
    pieces
        .iter()
        .map(|&(piece, filler_seed)| FortressChunkPiece::Bridge { piece, filler_seed })
}

fn fortress_start_chunk_overlay_impl(
    pieces: impl Iterator<Item = FortressChunkPiece>,
    chunk_origin: [i32; 2],
    world_min_y: i32,
    world_max_y: i32,
    admit_fences: bool,
    piece_limit: usize,
    mut replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<FortressChunkIntent>> {
    use std::collections::BTreeMap;

    let pieces = pieces.take(piece_limit + 1).collect::<Vec<_>>();
    let [x, z] = chunk_origin;
    if pieces.len() > piece_limit
        || x.rem_euclid(16) != 0
        || z.rem_euclid(16) != 0
        || !(0..384).contains(&world_max_y.checked_sub(world_min_y)?)
    {
        return None;
    }
    let lo = [x, world_min_y, z];
    let hi = [x.checked_add(15)?, world_max_y, z.checked_add(15)?];
    let bounds = pieces
        .iter()
        .map(|p| match p {
            FortressChunkPiece::Bridge { piece, .. } => (piece.min, piece.max),
            FortressChunkPiece::Castle { piece, .. } => (piece.min, piece.max),
        })
        .collect::<Vec<_>>();
    let selected = fortress_chunk_piece_indices(&bounds, lo, hi)?;

    for &index in &selected {
        let dimensions = match pieces[index] {
            FortressChunkPiece::Castle { piece, facing }
                if admit_fences
                    && matches!(
                        piece.kind,
                        Some(
                            FortressCastlePieceKind::Corridor
                                | FortressCastlePieceKind::Crossing
                                | FortressCastlePieceKind::Stairs
                                | FortressCastlePieceKind::StalkRoom
                                | FortressCastlePieceKind::Balcony
                        )
                    )
                    && !piece.chest_pending
                    && piece.filler_seed.is_none()
                    && (1..=384).contains(&piece.min[1].checked_sub(world_min_y)?) =>
            {
                match piece.kind {
                    Some(FortressCastlePieceKind::Stairs) => {
                        if matches!(facing, FortressFacing::East | FortressFacing::West) {
                            [9, 13, 4]
                        } else {
                            [4, 13, 9]
                        }
                    }
                    Some(FortressCastlePieceKind::StalkRoom) => [12, 13, 12],
                    Some(FortressCastlePieceKind::Balcony) => [8, 6, 8],
                    _ => [4, 6, 4],
                }
            }
            FortressChunkPiece::Castle { piece, facing }
                if admit_fences
                    && matches!(
                        piece.kind,
                        Some(FortressCastlePieceKind::LeftTurn | FortressCastlePieceKind::RightTurn)
                    )
                    && (1..=384).contains(&piece.min[1].checked_sub(world_min_y)?) =>
            {
                dry_turn_in_clip(piece, facing, lo, hi)?;
                [4, 6, 4]
            }
            FortressChunkPiece::Castle { .. } => return None,
            FortressChunkPiece::Bridge {
                piece,
                filler_seed: seed,
            } => match piece.kind {
                FortressBridgePieceKind::Crossing
                | FortressBridgePieceKind::Straight
                | FortressBridgePieceKind::Room
                | FortressBridgePieceKind::Stairs
                    if seed.is_none()
                        && (admit_fences || piece.kind == FortressBridgePieceKind::Crossing) =>
                {
                    if !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?) {
                        return None;
                    }
                    match piece.kind {
                        FortressBridgePieceKind::Crossing => [18, 9, 18],
                        FortressBridgePieceKind::Room => [6, 8, 6],
                        FortressBridgePieceKind::Stairs => [6, 10, 6],
                        _ if matches!(piece.facing, FortressFacing::East | FortressFacing::West) => {
                            [18, 9, 4]
                        }
                        _ => [4, 9, 18],
                    }
                }
                FortressBridgePieceKind::Entrance if admit_fences && seed.is_none() => {
                    if !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?) {
                        return None;
                    }
                    let lava = fortress_entrance_lava_position(piece)?;
                    if (0..3).all(|axis| (lo[axis]..=hi[axis]).contains(&lava[axis])) {
                        return None;
                    }
                    [12, 13, 12]
                }
                FortressBridgePieceKind::Throne if admit_fences && seed.is_none() => {
                    if !(1..=384).contains(&piece.min[1].checked_sub(world_min_y)?) {
                        return None;
                    }
                    // The native upper fence extends above the saved box.
                    // Reject an unrepresentable ceiling before other pieces sample.
                    piece.max[1].checked_add(1)?;
                    let center = fortress_throne_spawner_position(piece)?;
                    if (0..3).all(|axis| (lo[axis]..=hi[axis]).contains(&center[axis])) {
                        return None;
                    }
                    throne_dimensions(piece.facing)
                }
                FortressBridgePieceKind::EndFiller if seed.is_some() => {
                    if matches!(piece.facing, FortressFacing::East | FortressFacing::West) {
                        [7, 9, 4]
                    } else {
                        [4, 9, 7]
                    }
                }
                _ => return None,
            },
        };
        let (min, max) = bounds[index];
        if (0..3).any(|axis| max[axis].checked_sub(min[axis]) != Some(dimensions[axis])) {
            return None;
        }
    }

    let mut overlay = BTreeMap::new();
    let mut result = Vec::new();
    for index in selected {
        // In the supported programs, supports start below the body and
        // their columns are disjoint, so only preceding pieces can affect reads.
        let sample = |pos| match overlay.get(&pos) {
            Some(StartBlock::Air) => Some(true),
            Some(
                StartBlock::NetherBricks
                | StartBlock::DryFence(_)
                | StartBlock::DryStraightStair(_)
                | StartBlock::SoulSand
                | StartBlock::NetherWartAgeZero,
            ) => Some(false),
            Some(_) => None,
            None => replaceable(pos),
        };
        let writes = match pieces[index] {
            FortressChunkPiece::Castle { piece, facing } => match piece.kind {
                Some(FortressCastlePieceKind::Corridor) => {
                    fortress_small_corridor_intents_with_supports(piece, facing, lo, hi, world_min_y, sample)?
                }
                Some(FortressCastlePieceKind::Crossing) => {
                    fortress_small_crossing_intents_with_supports(piece, facing, lo, hi, world_min_y, sample)?
                }
                Some(FortressCastlePieceKind::Stairs) => {
                    fortress_castle_stairs_intents_with_supports(piece, facing, lo, hi, world_min_y, sample)?
                }
                Some(FortressCastlePieceKind::StalkRoom) => {
                    fortress_stalk_room_intents_with_supports(piece, facing, lo, hi, world_min_y, sample)?
                }
                Some(FortressCastlePieceKind::Balcony) => {
                    fortress_balcony_intents_with_supports(piece, facing, lo, hi, world_min_y, sample)?
                }
                Some(FortressCastlePieceKind::LeftTurn | FortressCastlePieceKind::RightTurn) => {
                    let dry = dry_turn_in_clip(piece, facing, lo, hi)?;
                    fortress_corridor_turn_intents_with_supports(dry, facing, lo, hi, world_min_y, sample)?
                }
                _ => return None,
            },
            FortressChunkPiece::Bridge {
                piece,
                filler_seed: seed,
            } => match piece.kind {
                FortressBridgePieceKind::Crossing => {
                    fortress_crossing_intents_with_supports(piece, lo, hi, world_min_y, sample)?
                }
                FortressBridgePieceKind::Straight => {
                    fortress_straight_intents_with_supports(piece, lo, hi, world_min_y, sample)?
                }
                FortressBridgePieceKind::Room => {
                    fortress_room_intents_with_supports(piece, lo, hi, world_min_y, sample)?
                }
                FortressBridgePieceKind::Stairs => {
                    fortress_bridge_stairs_intents_with_supports(piece, lo, hi, world_min_y, sample)?
                }
                FortressBridgePieceKind::Entrance => {
                    let entrance =
                        fortress_entrance_intents_with_supports(piece, lo, hi, world_min_y, sample)?;
                    if entrance.lava_tick_after_blocks.is_some() {
                        return None;
                    }
                    entrance.blocks
                }
                FortressBridgePieceKind::Throne => {
                    fortress_throne_geometry(piece, lo, hi, world_min_y, sample)?
                }
                FortressBridgePieceKind::EndFiller => fortress_end_filler_intents(piece, seed, lo, hi)?,
            },
        };
        for (pos, block) in writes {
            overlay.insert(pos, block);
            result.push(FortressChunkIntent::SetBlock { pos, block });
            match block {
                StartBlock::DryFence(_) => result.push(FortressChunkIntent::MarkFenceShape { pos }),
                StartBlock::Air
                | StartBlock::NetherBricks
                | StartBlock::DryStraightStair(_)
                | StartBlock::SoulSand
                | StartBlock::NetherWartAgeZero => {}
                _ => return None,
            }
        }
    }
    Some(result)
}

#[cfg(test)]
mod dry_throne_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::{Room, Throne};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::Bridge;
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_throne_dry_clip_matches_and_spawner_center_refuses_before_sampling() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-dry-throne-1.21.11.txt");
        assert_eq!(cases.lines().count(), 24);
        let mut observed = 0;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let (dx, dz) = if matches!(facing, East | West) {
                (8, 6)
            } else {
                (6, 8)
            };
            let offset = if facing == East { 5 } else { 3 };
            let x = if f[2] == "spawner" { 15 } else { 16 } - offset;
            let bridge = |kind, facing, min, max| Bridge {
                piece: FortressBridgePiece {
                    kind,
                    facing,
                    min,
                    max,
                },
                filler_seed: None,
            };
            let mut pieces = [
                bridge(Room, opposite, [9, 39, 0], [15, 47, 6]),
                bridge(Throne, facing, [16, 54, 0], [16 + dx, 61, dz]),
                bridge(Throne, facing, [x, 48, 0], [x + dx, 55, dz]),
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            if f[2] == "spawner" {
                assert!(
                    fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |_| panic!(
                        "in-clip spawner sampled terrain"
                    ))
                    .is_none(),
                    "{line}"
                );
                continue;
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[2] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[2] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }
            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[3].parse::<usize>().unwrap(), "{line}");
            observed += f[6].parse::<usize>().unwrap();
            let mut hash = 0xcbf29ce484222325_u64;
            let mut marks = 0;
            for step in actual {
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!("{line}"),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[4], 16).unwrap(), "{line}");
            assert_eq!(marks, f[5].parse::<usize>().unwrap(), "{line}");
        }
        assert!(observed > 0);
    }
}

#[cfg(test)]
mod dry_turn_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::Room;
    use FortressCastlePieceKind::{Balcony, LeftTurn, RightTurn};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::{Bridge, Castle};
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_turns_match_dry_clip_without_chest_access_or_pending_consumption() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-dry-turn-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 64);
        let mut observed = 0;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[1] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let (kind, local_x) = if f[0] == "left" {
                (LeftTurn, 3)
            } else {
                (RightTurn, 1)
            };
            let offset = match facing {
                North | South => local_x,
                East => 3,
                West => 1,
            };
            let x = if f[3] == "pending-out" { 16 } else { 15 } - offset;
            let turn = FortressCastleSelection {
                kind: Some(kind),
                min: [x, 48, 0],
                max: [x + 4, 54, 4],
                chest_pending: f[3].starts_with("pending"),
                filler_seed: None,
            };
            let mut pieces = [
                Bridge {
                    piece: FortressBridgePiece {
                        kind: Room,
                        facing: opposite,
                        min: [9, 39, 0],
                        max: [15, 47, 6],
                    },
                    filler_seed: None,
                },
                Castle {
                    piece: FortressCastleSelection {
                        kind: Some(Balcony),
                        min: [16, 54, 0],
                        max: [24, 60, 8],
                        chest_pending: false,
                        filler_seed: None,
                    },
                    facing,
                },
                Castle { piece: turn, facing },
            ];
            if f[2] == "1" {
                pieces.reverse();
            }
            if f[3] == "pending-in" {
                assert!(
                    fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |_| panic!(
                        "in-clip pending chest sampled terrain"
                    ))
                    .is_none(),
                    "{line}"
                );
                continue;
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[3] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[3] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }
            if f[3] == "pending-out" {
                assert!(
                    pieces
                        .iter()
                        .any(|p| matches!(p, Castle { piece, .. } if piece.chest_pending))
                );
            }
            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[4].parse::<usize>().unwrap(), "{line}");
            let mut hash = 0xcbf29ce484222325_u64;
            let mut marks = 0;
            for step in actual {
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!("{line}"),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[5], 16).unwrap(), "{line}");
            assert_eq!(marks, f[6].parse::<usize>().unwrap(), "{line}");
            observed += f[7].parse::<usize>().unwrap();
        }
        assert!(observed > 0);
    }
}

#[cfg(test)]
mod balcony_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::Room;
    use FortressCastlePieceKind::{Balcony, LeftTurn};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::{Bridge, Castle};
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_clipped_balcony_matches_shared_supports_and_fence_marks() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-balcony-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        let mut observed = 0;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let castle = |kind, min, max| Castle {
                piece: FortressCastleSelection {
                    kind: Some(kind),
                    min,
                    max,
                    chest_pending: false,
                    filler_seed: None,
                },
                facing,
            };
            let mut pieces = [
                castle(Balcony, [-2, 38, 0], [6, 44, 8]),
                castle(LeftTurn, [16, 54, 0], [20, 60, 4]),
                Bridge {
                    piece: FortressBridgePiece {
                        kind: Room,
                        facing: opposite,
                        min: [0, 51, 0],
                        max: [6, 59, 6],
                    },
                    filler_seed: None,
                },
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[2] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[2] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }

            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[2].parse::<usize>().unwrap(), "{line}");
            let mut hash = 0xcbf29ce484222325_u64;
            let mut marks = 0;
            for step in actual {
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!("{line}"),
                };
                assert!((0..16).contains(&x) && (0..16).contains(&z));
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");
            assert_eq!(marks, f[4].parse::<usize>().unwrap(), "{line}");
            observed += f[6].parse::<usize>().unwrap();
            let balcony = pieces
                .iter_mut()
                .find_map(|p| match p {
                    Castle { piece, .. } if piece.kind == Some(Balcony) => Some(piece),
                    _ => None,
                })
                .unwrap();
            balcony.chest_pending = true;
            assert!(
                fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |_| panic!()).is_none()
            );
        }
        assert!(observed > 0);
    }
}

#[cfg(test)]
mod stalk_room_overlay_tests {
    use super::*;
    use FortressCastlePieceKind::{Crossing, LeftTurn, StalkRoom};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::Castle;
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_stalk_overlay_preserves_age_zero_and_stops_supports_on_dry_crops() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-stalk-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        let mut crop_reads = [0; 2];
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let castle = |kind, facing, min, max| Castle {
                piece: FortressCastleSelection {
                    kind: Some(kind),
                    min,
                    max,
                    chest_pending: false,
                    filler_seed: None,
                },
                facing,
            };
            let (w, s) = if matches!(facing, East | West) {
                ([4, 44, 2], [4, 43, 8])
            } else {
                ([2, 44, 4], [8, 43, 4])
            };
            let max = |[x, y, z]: [i32; 3]| [x + 4, y + 6, z + 4];
            let mut pieces = [
                castle(StalkRoom, facing, [0, 38, 0], [12, 51, 12]),
                castle(Crossing, opposite, w, max(w)),
                castle(LeftTurn, facing, [16, 54, 0], [20, 60, 4]),
                castle(Crossing, facing, s, max(s)),
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[2] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[2] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }

            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[2].parse::<usize>().unwrap(), "{line}");
            assert!(fortress_dry_fence_shape_changes(&actual, [0, 0], 0, 127, |_| panic!()).is_none());
            let mut hash = 0xcbf29ce484222325_u64;
            let mut marks = 0;
            let mut crops = [0, 0];
            for step in actual {
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    SetBlock {
                        pos,
                        block: StartBlock::DryStraightStair(facing),
                    } => (
                        pos,
                        40 + match facing {
                            North => 0,
                            East => 1,
                            South => 2,
                            West => 3,
                        },
                    ),
                    SetBlock {
                        pos,
                        block: StartBlock::SoulSand,
                    } => {
                        crops[0] += 1;
                        (pos, 44)
                    }
                    SetBlock {
                        pos,
                        block: StartBlock::NetherWartAgeZero,
                    } => {
                        crops[1] += 1;
                        (pos, 45)
                    }
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!("{line}"),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");
            assert_eq!(marks, f[4].parse::<usize>().unwrap(), "{line}");
            assert_eq!(crops, [20, 20], "{line}");
            crop_reads[0] += f[5].parse::<usize>().unwrap();
            crop_reads[1] += f[6].parse::<usize>().unwrap();
        }
        assert!(crop_reads.into_iter().all(|count| count > 0));
    }
}

#[cfg(test)]
mod dry_entrance_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::{Entrance, Room};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::Bridge;
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_entrance_dry_clip_matches_and_lava_center_refuses_before_sampling() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-dry-entrance-1.21.11.txt");
        assert_eq!(cases.lines().count(), 24);
        let mut observed = 0;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let x = if f[2] == "lava" { 9 } else { 10 };
            let bridge = |kind, facing, min, max| Bridge {
                piece: FortressBridgePiece {
                    kind,
                    facing,
                    min,
                    max,
                },
                filler_seed: None,
            };
            let mut pieces = [
                bridge(Room, opposite, [9, 40, 0], [15, 48, 6]),
                bridge(Entrance, facing, [16, 54, 0], [28, 67, 12]),
                bridge(Entrance, facing, [x, 48, 0], [x + 12, 61, 12]),
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            if f[2] == "lava" {
                assert!(
                    fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |_| panic!(
                        "lava-bearing clip sampled terrain"
                    ))
                    .is_none(),
                    "{line}"
                );
                continue;
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[2] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[2] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }
            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[3].parse::<usize>().unwrap(), "{line}");
            observed += f[6].parse::<usize>().unwrap();
            let mut hash = 0xcbf29ce484222325_u64;
            let mut marks = 0;
            for step in actual {
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    SetBlock {
                        pos,
                        block: StartBlock::DryStraightStair(facing),
                    } => (
                        pos,
                        40 + match facing {
                            North => 0,
                            East => 1,
                            South => 2,
                            West => 3,
                        },
                    ),
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!("{line}"),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[4], 16).unwrap(), "{line}");
            assert_eq!(marks, f[5].parse::<usize>().unwrap(), "{line}");
        }
        assert!(observed > 0);
    }
}

#[cfg(test)]
mod castle_stairs_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::Room;
    use FortressCastlePieceKind::{Crossing, LeftTurn, Stairs};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::{Bridge, Castle};
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_castle_stairs_preserve_facing_and_add_only_fence_marks() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-castle-stairs-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        let mut stair_support_reads = 0;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let (x, z) = if matches!(facing, East | West) {
                (9, 4)
            } else {
                (4, 9)
            };
            let castle = |kind, min, max| Castle {
                piece: FortressCastleSelection {
                    kind: Some(kind),
                    min,
                    max,
                    chest_pending: false,
                    filler_seed: None,
                },
                facing,
            };
            let mut pieces = [
                castle(Stairs, [0, 38, 0], [x, 51, z]),
                castle(Crossing, [0, 45, 0], [4, 51, 4]),
                castle(LeftTurn, [16, 54, 0], [20, 60, 4]),
                Bridge {
                    piece: FortressBridgePiece {
                        kind: Room,
                        facing: opposite,
                        min: [0, 59, 0],
                        max: [6, 67, 6],
                    },
                    filler_seed: None,
                },
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[2] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[2] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }

            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[2].parse::<usize>().unwrap(), "{line}");
            stair_support_reads += f[8].parse::<usize>().unwrap();
            let mut hash = 0xcbf29ce484222325_u64;
            let mut marks = 0;
            let mut stairs = 0;
            for step in &actual {
                let ([x, y, z], kind) = match *step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    SetBlock {
                        pos,
                        block: StartBlock::DryStraightStair(facing),
                    } => {
                        stairs += 1;
                        (
                            pos,
                            40 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            },
                        )
                    }
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!(),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert!(stairs > 0);
            assert_eq!(marks, f[4].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");
            assert!(fortress_dry_fence_shape_changes(&actual, [0, 0], 0, 127, |_| panic!()).is_none());
        }
        assert!(stair_support_reads > 0);
    }
}

#[cfg(test)]
mod castle_start_chunk_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::EndFiller;
    use FortressCastlePieceKind::{Corridor, Crossing, LeftTurn};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressChunkPiece::{Bridge, Castle};
    use FortressFacing::{East, North, South, West};

    #[test]
    fn native_mixed_castle_preview_matches_selected_clipped_order() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-castle-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let castle = |kind, facing, min, max| Castle {
                piece: FortressCastleSelection {
                    kind: Some(kind),
                    min,
                    max,
                    chest_pending: false,
                    filler_seed: None,
                },
                facing,
            };
            let mut pieces = [
                castle(Corridor, facing, [-1, 38, 0], [3, 44, 4]),
                castle(LeftTurn, facing, [16, 54, 0], [20, 60, 4]),
                Bridge {
                    piece: FortressBridgePiece {
                        kind: EndFiller,
                        facing: South,
                        min: [0, 49, 1],
                        max: [4, 58, 8],
                    },
                    filler_seed: Some(-1_155_099_828),
                },
                castle(Crossing, opposite, [-1, 59, 0], [3, 65, 4]),
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            let actual = fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |p| {
                if f[2] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[2] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }

            let actual = actual.unwrap();
            assert_eq!(actual.len(), f[2].parse::<usize>().unwrap(), "{line}");
            assert_eq!(
                actual
                    .iter()
                    .filter(|e| matches!(e, MarkFenceShape { .. }))
                    .count(),
                f[4].parse::<usize>().unwrap(),
                "{line}"
            );
            let mut hash = 0xcbf29ce484222325_u64;
            for step in actual {
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    MarkFenceShape { pos } => (pos, 32),
                    _ => panic!(),
                };
                assert!((0..16).contains(&x) && (0..16).contains(&z));
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");

            pieces[3] = castle(LeftTurn, facing, [0, 54, 0], [4, 60, 4]);
            if let Castle { piece, .. } = &mut pieces[3] {
                piece.chest_pending = true;
            }
            assert!(
                fortress_mixed_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |_| panic!()).is_none()
            );
        }
    }
}

#[cfg(test)]
mod fenced_start_chunk_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::{Room, Straight, Throne};
    use FortressChunkIntent::{MarkFenceShape, SetBlock};
    use FortressFacing::{East, North, South, West};

    #[test]
    fn unrepresentable_throne_ceiling_refuses_before_other_piece_terrain_reads() {
        let ceiling = i32::MAX;
        let floor = ceiling - 50;
        let first = (
            FortressBridgePiece {
                kind: Straight,
                facing: South,
                min: [0, ceiling - 30, 0],
                max: [4, ceiling - 21, 18],
            },
            None,
        );
        let invalid = (
            FortressBridgePiece {
                kind: Throne,
                facing: South,
                min: [15, ceiling - 7, 0],
                max: [21, ceiling, 8],
            },
            None,
        );
        assert_eq!(fortress_throne_spawner_position(invalid.0).unwrap()[0], 18);
        let mut reads = 0;
        assert!(
            fortress_start_chunk_overlay_intents(&[first], [0, 0], floor, ceiling, |_| {
                reads += 1;
                Some(false)
            })
            .is_some()
        );
        assert!(reads > 0);
        assert!(
            fortress_start_chunk_overlay_intents(&[first, invalid], [0, 0], floor, ceiling, |_| {
                panic!("invalid selected throne must be refused before terrain observation")
            })
            .is_none()
        );
    }

    #[test]
    fn native_straight_and_room_overlay_matches_ordered_fence_marks() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-fenced-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let (x, z) = if matches!(facing, East | West) {
                (18, 4)
            } else {
                (4, 18)
            };
            let piece = |kind, facing, min, max| FortressBridgePiece {
                kind,
                facing,
                min,
                max,
            };
            let mut pieces = [
                (piece(Straight, facing, [0, 38, 0], [x, 47, z]), None),
                (piece(Straight, facing, [0, 43, 0], [x, 52, z]), None),
                (piece(Throne, facing, [16, 54, 0], [22, 62, 6]), None),
                (piece(Room, opposite, [0, 59, 0], [6, 67, 6]), None),
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            // The native oracle is captured at the origin. Translate its
            // entire synthetic scene, normalize each emitted coordinate and
            // compare the same ordered digest, including fence marks.
            for [dx, dy, dz] in [[0, 0, 0], [-32, -64, 48], [64, 16, -80]] {
                let translated = pieces.map(|(mut p, seed)| {
                    for (axis, delta) in [dx, dy, dz].into_iter().enumerate() {
                        p.min[axis] += delta;
                        p.max[axis] += delta;
                    }
                    (p, seed)
                });
                let actual = fortress_start_chunk_overlay_intents(&translated, [dx, dz], dy, dy + 127, |p| {
                    assert!((dx..=dx + 15).contains(&p[0]));
                    assert!((dz..=dz + 15).contains(&p[2]));
                    if f[2] == "unknown" {
                        None
                    } else {
                        Some(p[1] > dy + 32)
                    }
                });
                if f[2] == "unknown" {
                    assert!(actual.is_none(), "{line}");
                    continue;
                }

                let actual = actual.unwrap();
                assert_eq!(actual.len(), f[2].parse::<usize>().unwrap(), "{line}");
                assert_eq!(
                    actual
                        .iter()
                        .filter(|e| matches!(e, MarkFenceShape { .. }))
                        .count(),
                    f[4].parse::<usize>().unwrap(),
                    "{line}"
                );
                let mut hash = 0xcbf29ce484222325_u64;
                for step in actual {
                    let ([x, y, z], kind) = match step {
                        SetBlock {
                            pos,
                            block: StartBlock::Air,
                        } => (pos, 0),
                        SetBlock {
                            pos,
                            block: StartBlock::NetherBricks,
                        } => (pos, 1),
                        SetBlock {
                            pos,
                            block: StartBlock::DryFence(bits),
                        } => (pos, 16 + i32::from(bits)),
                        MarkFenceShape { pos } => (pos, 32),
                        _ => panic!(),
                    };
                    assert!((dx..=dx + 15).contains(&x), "{line}");
                    assert!((dy..=dy + 127).contains(&y), "{line}");
                    assert!((dz..=dz + 15).contains(&z), "{line}");
                    for word in [x - dx, y - dy, z - dz, kind] {
                        hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                    }
                }
                assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");
            }
            assert!(fortress_simple_start_chunk_overlay(&pieces, [0, 0], 0, 127, |_| panic!()).is_none());
            pieces
                .iter_mut()
                .find(|(piece, _)| piece.kind == Throne)
                .unwrap()
                .0
                .min[0] = 0;
            assert!(fortress_start_chunk_overlay_intents(&pieces, [0, 0], 0, 127, |_| panic!()).is_none());
        }
    }
}

#[cfg(test)]
mod simple_start_chunk_overlay_tests {
    use super::*;
    use FortressBridgePieceKind::{Crossing, EndFiller, Throne};
    use FortressFacing::{East, North, South, West};

    #[test]
    fn offline_fortress_crossings_and_fillers_match_native_order_and_final_blocks() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-start-overlay-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let (facing, opposite) = match f[0] {
                "north" => (North, South),
                "south" => (South, North),
                "west" => (West, East),
                "east" => (East, West),
                _ => panic!("{line}"),
            };
            let piece = |kind, facing, min, max| FortressBridgePiece {
                kind,
                facing,
                min,
                max,
            };
            let mut pieces = [
                (piece(Throne, South, [0, 128, 0], [18, 137, 18]), None),
                (piece(Crossing, facing, [0, 38, 0], [18, 47, 18]), None),
                (piece(EndFiller, South, [16, 46, 0], [20, 55, 7]), None),
                (
                    piece(EndFiller, South, [7, 46, 0], [11, 55, 7]),
                    Some(f[2].parse().unwrap()),
                ),
                (piece(Crossing, opposite, [0, 59, 0], [18, 68, 18]), None),
            ];
            if f[1] == "1" {
                pieces.reverse();
            }
            let actual = fortress_simple_start_chunk_overlay(&pieces, [0, 0], 0, 127, |p| {
                if f[3] == "unknown" { None } else { Some(p[1] > 32) }
            });
            if f[3] == "unknown" {
                assert!(actual.is_none(), "{line}");
                continue;
            }

            let predicted = actual.unwrap();
            let mut chunk = crate::Chunk::new_in_dimension(
                morecore_types::ChunkPos::new(0, 0),
                0,
                128,
                0,
                morecore_types::Dimension::Nether,
            );
            let ground = morecore_data::BlockState::default_of("netherrack").unwrap();
            let air = morecore_data::BlockState::AIR;
            let bricks = morecore_data::BlockState::default_of("nether_bricks").unwrap();
            for z in 0..16 {
                for x in 0..16 {
                    chunk.set_block_deferred_light(x, 32, z, ground).unwrap();
                }
            }
            let actual = place_offline_fortress_crossings_and_fillers(&pieces, &mut chunk).unwrap();
            assert_eq!(actual, predicted, "{line}");
            let [test_x, test_y, test_z] = actual[0].0;
            assert_eq!(actual.len(), f[3].parse::<usize>().unwrap(), "{line}");
            let mut hash = 0xcbf29ce484222325_u64;
            let mut final_states = std::collections::HashMap::new();
            for ([x, y, z], block) in actual {
                final_states.insert([x, y, z], if block == StartBlock::Air { air } else { bricks });
                let kind = match block {
                    StartBlock::Air => 0,
                    StartBlock::NetherBricks => 1,
                    _ => panic!(),
                };
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[4], 16).unwrap(), "{line}");

            let mut unsupported = pieces;
            unsupported[4] = (piece(Throne, South, [0, 60, 0], [6, 67, 8]), None);
            assert!(
                fortress_simple_start_chunk_overlay(&unsupported, [0, 0], 0, 127, |_| panic!()).is_none()
            );
            assert!(place_offline_fortress_crossings_and_fillers(&unsupported, &mut chunk).is_none());
            let chest = morecore_data::BlockState::default_of("chest").unwrap();
            chunk
                .set_block_deferred_light(test_x, test_y, test_z, chest)
                .unwrap();
            final_states.insert([test_x, test_y, test_z], chest);
            assert!(place_offline_fortress_crossings_and_fillers(&pieces, &mut chunk).is_none());
            for y in 0..128 {
                for z in 0..16 {
                    for x in 0..16 {
                        let expected = final_states.get(&[x, y, z]).copied().unwrap_or(if y == 32 {
                            ground
                        } else {
                            air
                        });
                        assert_eq!(chunk.block(x, y, z), expected, "{line}");
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FortressCandidateChunkOverlay {
    pub piece_count: usize,
    /// Zero-based native insertion indices; zero is the fortress start.
    pub selected_indices: Vec<usize>,
    pub intents: Vec<FortressChunkIntent>,
}

/// Preview one explicit chunk clip of a deterministic first-choice Nether
/// fortress candidate. This maps the real geometry plan, not an arbitrary
/// list, and only evaluates supported selected pieces. Terrain observations
/// come exclusively from the caller; this is not biome/start admission or a
/// terrain generation hook. A clip with no pieces or with an unsupported
/// selected piece is refused before sampling.
pub fn fortress_candidate_chunk_overlay_intents(
    seed: i64,
    candidate: morecore_types::ChunkPos,
    clip: morecore_types::ChunkPos,
    world_min_y: i32,
    world_max_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<FortressCandidateChunkOverlay> {
    use crate::worldgen_structure_candidates::{NetherComplexStructure, nether_complex_attempt_order};
    if nether_complex_attempt_order(seed, candidate)?.first != NetherComplexStructure::Fortress {
        return None;
    }
    fortress_overlay_for_admitted_candidate(seed, candidate, clip, world_min_y, world_max_y, replaceable).ok()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressBiomeOverlayRefusal {
    UnresolvedBiomeRoute,
    BastionBiomeEligible,
    UnsupportedClip,
    UnknownTerrain {
        position: [i32; 3],
    },
    InClipEffect {
        piece_index: usize,
        kind: FortressClipEffectKind,
        position: [i32; 3],
    },
}

/// Identifies a known geometry-only refusal, not an executable world operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressClipEffectKind {
    PendingChest,
    EntranceLava,
    ThroneSpawner,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FortressOverlayBiomeEvidence {
    pub fortress: crate::worldgen_structure_candidates::NetherStructureBiomeSample,
    pub rejected_bastion: Option<crate::worldgen_structure_candidates::NetherStructureBiomeSample>,
}

/// Check the default Nether biome gate before constructing this scratch
/// preview. Only Fortress-first and a proven Bastion biome rejection admit
/// the Fortress geometry. This is not a world admission or chunk write.
pub fn fortress_biome_checked_candidate_chunk_overlay_intents(
    seed: i64,
    candidate: morecore_types::ChunkPos,
    clip: morecore_types::ChunkPos,
    world_min_y: i32,
    world_max_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Result<(FortressOverlayBiomeEvidence, FortressCandidateChunkOverlay), FortressBiomeOverlayRefusal> {
    use crate::worldgen_structure_candidates::{NetherComplexBiomeRoute, nether_complex_biome_route};
    let route = nether_complex_biome_route(seed, candidate)
        .ok_or(FortressBiomeOverlayRefusal::UnresolvedBiomeRoute)?;
    let (fortress, rejected_bastion) = match route {
        NetherComplexBiomeRoute::FortressFirst { fortress } => (fortress, None),
        NetherComplexBiomeRoute::FortressAfterBastionBiomeRejection { fortress, bastion } => {
            (fortress, Some(bastion))
        }
        NetherComplexBiomeRoute::BastionBiomeEligible { .. } => {
            return Err(FortressBiomeOverlayRefusal::BastionBiomeEligible);
        }
    };
    let overlay = fortress_overlay_for_admitted_candidate(
        seed,
        candidate,
        clip,
        world_min_y,
        world_max_y,
        replaceable,
    )?;
    Ok((
        FortressOverlayBiomeEvidence {
            fortress,
            rejected_bastion,
        },
        overlay,
    ))
}

fn fortress_generated_piece_effect(
    piece: FortressChunkPiece,
) -> Option<Option<(FortressClipEffectKind, [i32; 3])>> {
    use FortressClipEffectKind::{EntranceLava, PendingChest, ThroneSpawner};
    Some(match piece {
        FortressChunkPiece::Castle { piece, facing } if piece.chest_pending => Some((
            PendingChest,
            fortress_corridor_turn_chest_position(piece, facing)?,
        )),
        FortressChunkPiece::Bridge { piece, .. } if piece.kind == FortressBridgePieceKind::Entrance => {
            Some((EntranceLava, fortress_entrance_lava_position(piece)?))
        }
        FortressChunkPiece::Bridge { piece, .. } if piece.kind == FortressBridgePieceKind::Throne => {
            Some((ThroneSpawner, fortress_throne_spawner_position(piece)?))
        }
        _ => None,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FortressScratchApplicationError {
    InvalidOwnedSnapshot,
    Preview(FortressBiomeOverlayRefusal),
    DryApplicationRefused,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FortressScratchApplication {
    pub biome: FortressOverlayBiomeEvidence,
    pub overlay: FortressCandidateChunkOverlay,
    pub fence_changes: Vec<FortressDryFenceShapeChange>,
}

/// Plan and apply one biome-checked generated fortress clip directly on
/// isolated owned Nether scratch. The real chunk supplies support observations;
/// the immutable seam callback is only used for dry postprocessing. Unsupported
/// selected effects or unknown neighbors leave the owned snapshot unchanged.
pub fn place_seeded_offline_fortress_candidate_chunk(
    seed: i64,
    candidate: morecore_types::ChunkPos,
    chunk: &mut crate::Chunk,
    observe_seam: impl FnMut([i32; 3]) -> Option<morecore_data::BlockState>,
) -> Result<FortressScratchApplication, FortressScratchApplicationError> {
    use FortressScratchApplicationError::{DryApplicationRefused, InvalidOwnedSnapshot, Preview};
    if chunk.dimension() != morecore_types::Dimension::Nether
        || chunk.min_y() != 0
        || chunk.height() != 128
        || chunk.block_light().iter().any(|layer| !layer.is_dark())
    {
        return Err(InvalidOwnedSnapshot);
    }
    let clip = chunk.pos();
    let (biome, overlay) =
        fortress_biome_checked_candidate_chunk_overlay_intents(seed, candidate, clip, 0, 127, |[x, y, z]| {
            if x.div_euclid(16) != clip.x || z.div_euclid(16) != clip.z || !(0..128).contains(&y) {
                return None;
            }
            let state = chunk.block(x, y, z);
            if !state.is_valid() {
                return None;
            }
            Some(
                state.is_air()
                    || matches!(
                        state.block().name,
                        "water" | "lava" | "glow_lichen" | "seagrass" | "tall_seagrass"
                    ),
            )
        })
        .map_err(Preview)?;
    let fence_changes = apply_offline_dry_fortress_fence_intents(chunk, &overlay.intents, observe_seam)
        .ok_or(DryApplicationRefused)?;
    Ok(FortressScratchApplication {
        biome,
        overlay,
        fence_changes,
    })
}

fn fortress_overlay_for_admitted_candidate(
    seed: i64,
    candidate: morecore_types::ChunkPos,
    clip: morecore_types::ChunkPos,
    world_min_y: i32,
    world_max_y: i32,
    replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Result<FortressCandidateChunkOverlay, FortressBiomeOverlayRefusal> {
    use crate::worldgen_structure_candidates::{FortressFirstExpansionPiece, nether_fortress_height_plan};
    use FortressBiomeOverlayRefusal::UnsupportedClip;
    if !(0..384).contains(&world_max_y.checked_sub(world_min_y).ok_or(UnsupportedClip)?) {
        return Err(UnsupportedClip);
    }
    let origin = [
        clip.x.checked_mul(16).ok_or(UnsupportedClip)?,
        clip.z.checked_mul(16).ok_or(UnsupportedClip)?,
    ];
    let [x, z] = origin;
    let clip_min = [x, world_min_y, z];
    let clip_max = [
        x.checked_add(15).ok_or(UnsupportedClip)?,
        world_max_y,
        z.checked_add(15).ok_or(UnsupportedClip)?,
    ];
    let plan = nether_fortress_height_plan(seed, candidate).ok_or(UnsupportedClip)?;
    let center = FortressChunkPiece::Bridge {
        piece: FortressBridgePiece {
            kind: FortressBridgePieceKind::Crossing,
            facing: plan.center.facing,
            min: plan.center.min,
            max: plan.center.max,
        },
        filler_seed: None,
    };
    let pieces = std::iter::once(center)
        .chain(plan.queue.pieces.into_iter().map(|entry| match entry.piece {
            FortressFirstExpansionPiece::Bridge { piece, filler_seed } => {
                FortressChunkPiece::Bridge { piece, filler_seed }
            }
            FortressFirstExpansionPiece::Castle { piece, facing }
                if piece.kind.is_none() && !piece.chest_pending =>
            {
                FortressChunkPiece::Bridge {
                    piece: FortressBridgePiece {
                        kind: FortressBridgePieceKind::EndFiller,
                        facing,
                        min: piece.min,
                        max: piece.max,
                    },
                    filler_seed: piece.filler_seed,
                }
            }
            FortressFirstExpansionPiece::Castle { piece, facing } => {
                FortressChunkPiece::Castle { piece, facing }
            }
        }))
        .collect::<Vec<_>>();
    let bounds = pieces
        .iter()
        .map(|p| match p {
            FortressChunkPiece::Bridge { piece, .. } => (piece.min, piece.max),
            FortressChunkPiece::Castle { piece, .. } => (piece.min, piece.max),
        })
        .collect::<Vec<_>>();
    // Actual native starts can select more than the eight-piece caller-supplied
    // fixture cap. Stay bounded at the largest witnessed exact dry composition.
    const CANDIDATE_PIECE_LIMIT: usize = 13;
    let selected_indices =
        fortress_chunk_piece_indices(&bounds, clip_min, clip_max).ok_or(UnsupportedClip)?;
    if selected_indices.is_empty() || selected_indices.len() > CANDIDATE_PIECE_LIMIT {
        return Err(UnsupportedClip);
    }
    // Report the first known in-clip effect in native piece order before
    // constructing scratch state or calling the terrain observer.
    for &piece_index in &selected_indices {
        if let Some((kind, position)) =
            fortress_generated_piece_effect(pieces[piece_index]).ok_or(UnsupportedClip)?
            && (0..3).all(|axis| (clip_min[axis]..=clip_max[axis]).contains(&position[axis]))
        {
            return Err(FortressBiomeOverlayRefusal::InClipEffect {
                piece_index,
                kind,
                position,
            });
        }
    }
    let mut replaceable = replaceable;
    let mut missing = None;
    let intents = fortress_start_chunk_overlay_impl(
        selected_indices.iter().map(|&i| pieces[i]),
        origin,
        world_min_y,
        world_max_y,
        true,
        CANDIDATE_PIECE_LIMIT,
        |position| match replaceable(position) {
            Some(value) => Some(value),
            None => {
                missing.get_or_insert(position);
                None
            }
        },
    )
    .ok_or_else(|| {
        missing.map_or(UnsupportedClip, |position| {
            FortressBiomeOverlayRefusal::UnknownTerrain { position }
        })
    })?;
    Ok(FortressCandidateChunkOverlay {
        piece_count: pieces.len(),
        selected_indices,
        intents,
    })
}

#[cfg(test)]
mod candidate_chunk_overlay_tests {
    use super::*;
    use morecore_types::ChunkPos;

    #[test]
    fn native_in_clip_effects_report_exact_position_without_sampling_terrain() {
        let cases = [
            (
                include_str!("../../../tools/datagen/nether-fortress-generated-dry-turn-1.21.11.txt"),
                "pending-in",
                [79, 72].as_slice(),
                FortressClipEffectKind::PendingChest,
            ),
            (
                include_str!("../../../tools/datagen/nether-fortress-generated-dry-entrance-1.21.11.txt"),
                "lava",
                [23, 17].as_slice(),
                FortressClipEffectKind::EntranceLava,
            ),
            (
                include_str!("../../../tools/datagen/nether-fortress-generated-dry-throne-1.21.11.txt"),
                "spawner",
                [11].as_slice(),
                FortressClipEffectKind::ThroneSpawner,
            ),
        ];
        for (fixture, label, indices, kind) in cases {
            let rows = fixture
                .lines()
                .filter_map(|line| {
                    let f = line.split_whitespace().collect::<Vec<_>>();
                    let effect = f.iter().position(|word| *word == label)?;
                    Some((f, effect))
                })
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), indices.len());
            for ((f, effect), &piece_index) in rows.into_iter().zip(indices) {
                let int = |i: usize| f[i].parse::<i32>().unwrap();
                // Each diagnostic points to a piece actually selected by the native fixture.
                assert!(f[9].split(',').any(|i| i.parse::<usize>() == Ok(piece_index)));
                let result = fortress_biome_checked_candidate_chunk_overlay_intents(
                    f[0].parse().unwrap(),
                    ChunkPos::new(int(1), int(2)),
                    ChunkPos::new(int(3), int(4)),
                    0,
                    127,
                    |_| panic!("in-clip effect sampled terrain"),
                );
                assert_eq!(
                    result.expect_err("expected in-clip effect refusal"),
                    FortressBiomeOverlayRefusal::InClipEffect {
                        piece_index,
                        kind,
                        position: [int(effect + 1), int(effect + 2), int(effect + 3)],
                    }
                );
            }
        }
    }

    #[test]
    fn offline_generated_fortress_application_preserves_native_dry_clip() {
        use morecore_data::BlockState;
        use std::collections::BTreeMap;
        let mut routes = [0; 2];
        for line in
            include_str!("../../../tools/datagen/nether-fortress-generated-crowded-dry-1.21.11.txt").lines()
        {
            let f = line.split_whitespace().collect::<Vec<_>>();
            // Column 12 counts dry fence marks; skip only typed stairs or crops.
            if f[13..16] != ["0", "0", "0"] {
                continue;
            }
            let int = |i: usize| f[i].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let candidate = ChunkPos::new(int(1), int(2));
            let clip = ChunkPos::new(int(3), int(4));
            let route = f[5].parse::<usize>().unwrap();
            routes[route] += 1;
            let mut chunk =
                crate::Chunk::new_in_dimension(clip, 0, 128, 0, morecore_types::Dimension::Nether);
            let ground = BlockState::default_of("nether_bricks").unwrap();
            for y in 0..=32 {
                for z in clip.z * 16..clip.z * 16 + 16 {
                    for x in clip.x * 16..clip.x * 16 + 16 {
                        chunk.set_block_deferred_light(x, y, z, ground).unwrap();
                    }
                }
            }
            let source = chunk.clone();
            let applied = place_seeded_offline_fortress_candidate_chunk(seed, candidate, &mut chunk, |_| {
                Some(BlockState::AIR)
            })
            .unwrap_or_else(|err| panic!("{line}: {err:?}"));
            assert_eq!(applied.biome.rejected_bastion.is_some(), route == 1, "{line}");
            assert_eq!(applied.overlay.intents.len(), int(10) as usize, "{line}");
            let mut hash = 0xcbf29ce484222325_u64;
            let mut expected = BTreeMap::new();
            for intent in applied.overlay.intents {
                let (at, kind) = match intent {
                    FortressChunkIntent::SetBlock { pos, block } => {
                        expected.insert(pos, block);
                        let kind = match block {
                            StartBlock::Air => 0,
                            StartBlock::NetherBricks => 1,
                            StartBlock::DryFence(bits) => 16 + i32::from(bits),
                            _ => panic!("{line}"),
                        };
                        (pos, kind)
                    }
                    FortressChunkIntent::MarkFenceShape { pos } => (pos, 32),
                };
                for word in [at[0], at[1], at[2], kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[11], 16).unwrap(), "{line}");
            for change in applied.fence_changes {
                expected.insert(change.pos, StartBlock::DryFence(change.after_nesw));
            }
            for y in 0..128 {
                for z in clip.z * 16..clip.z * 16 + 16 {
                    for x in clip.x * 16..clip.x * 16 + 16 {
                        let after = chunk.block(x, y, z);
                        if let Some(state) = expected.get(&[x, y, z]) {
                            assert_eq!(observe_offline_dry_fortress_block(after), Some(*state), "{line}");
                        } else {
                            assert_eq!(after, source.block(x, y, z), "{line}");
                        }
                    }
                }
            }
        }
        assert_eq!(routes, [1, 1]);
        let fixture = include_str!("../../../tools/datagen/nether-fortress-generated-dry-turn-1.21.11.txt");
        let f = fixture
            .lines()
            .find(|line| line.contains(" pending-in "))
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>();
        let int = |i: usize| f[i].parse::<i32>().unwrap();
        let mut protected = crate::Chunk::new_in_dimension(
            ChunkPos::new(int(3), int(4)),
            0,
            128,
            0,
            morecore_types::Dimension::Nether,
        );
        let marker = [int(3) * 16, 0, int(4) * 16];
        protected
            .set_block_deferred_light(
                marker[0],
                marker[1],
                marker[2],
                BlockState::default_of("bedrock").unwrap(),
            )
            .unwrap();
        assert!(matches!(
            place_seeded_offline_fortress_candidate_chunk(
                f[0].parse().unwrap(),
                ChunkPos::new(int(1), int(2)),
                &mut protected,
                |_| panic!("pending chest reached fence postpass"),
            ),
            Err(FortressScratchApplicationError::Preview(
                FortressBiomeOverlayRefusal::InClipEffect {
                    kind: FortressClipEffectKind::PendingChest,
                    ..
                }
            ))
        ));
        assert_eq!(
            protected.block(marker[0], marker[1], marker[2]).block().name,
            "bedrock"
        );
    }

    #[test]
    fn native_weighted_fortress_crowded_clips_match_with_sparse_terrain() {
        use std::collections::BTreeMap;

        let cases = include_str!("../../../tools/datagen/nether-fortress-generated-crowded-dry-1.21.11.txt");
        assert_eq!(cases.lines().count(), 5);
        let mut routes = [0; 2];
        let mut max_selected = 0;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let int = |i: usize| f[i].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let candidate = ChunkPos::new(int(1), int(2));
            let clip = ChunkPos::new(int(3), int(4));
            let route = f[5].parse::<usize>().unwrap();
            routes[route] += 1;
            assert_eq!(
                f[7],
                if route == 0 {
                    "-"
                } else {
                    "minecraft:basalt_deltas"
                }
            );
            let expected = f[9]
                .split(',')
                .map(|i| i.parse().unwrap())
                .collect::<Vec<usize>>();
            assert!(expected.len() > 8);
            max_selected = max_selected.max(expected.len());
            let mut observed_terrain = BTreeMap::new();
            let (evidence, got) =
                fortress_biome_checked_candidate_chunk_overlay_intents(seed, candidate, clip, 0, 127, |p| {
                    let [x, y, z] = p;
                    assert_eq!((x.div_euclid(16), z.div_euclid(16)), (clip.x, clip.z), "{line}");
                    assert!((0..=127).contains(&y), "{line}: {p:?}");
                    let replaceable = y > 32;
                    observed_terrain.insert(p, replaceable);
                    Some(replaceable)
                })
                .unwrap_or_else(|err| panic!("{line}: {err:?}"));
            // Replay using only the actual queried cells, not a fully known chunk.
            assert!(!observed_terrain.is_empty());
            assert!(observed_terrain.len() < 16 * 128 * 16);
            let sparse = fortress_biome_checked_candidate_chunk_overlay_intents(
                seed,
                candidate,
                clip,
                0,
                127,
                |position| observed_terrain.get(&position).copied(),
            )
            .unwrap_or_else(|err| panic!("{line}: {err:?}"));
            assert_eq!(sparse, (evidence, got.clone()), "{line}");
            assert_eq!(evidence.rejected_bastion.is_some(), route == 1, "{line}");
            assert_eq!(got.piece_count, int(8) as usize, "{line}");
            assert_eq!(got.selected_indices, expected, "{line}");
            assert_eq!(got.intents.len(), int(10) as usize, "{line}");
            let mut typed = [0; 4];
            let mut hash = 0xcbf29ce484222325_u64;
            for step in got.intents {
                use FortressChunkIntent::{MarkFenceShape, SetBlock};
                let (pos, kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    MarkFenceShape { pos } => {
                        typed[0] += 1;
                        (pos, 32)
                    }
                    SetBlock {
                        pos,
                        block: StartBlock::DryStraightStair(facing),
                    } => {
                        typed[1] += 1;
                        (
                            pos,
                            40 + match facing {
                                FortressFacing::North => 0,
                                FortressFacing::East => 1,
                                FortressFacing::South => 2,
                                FortressFacing::West => 3,
                            },
                        )
                    }
                    SetBlock {
                        pos,
                        block: StartBlock::SoulSand,
                    } => {
                        typed[2] += 1;
                        (pos, 44)
                    }
                    SetBlock {
                        pos,
                        block: StartBlock::NetherWartAgeZero,
                    } => {
                        typed[3] += 1;
                        (pos, 45)
                    }
                    _ => panic!("{line}: {step:?}"),
                };
                let [x, y, z] = pos;
                assert_eq!((x.div_euclid(16), z.div_euclid(16)), (clip.x, clip.z));
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[11], 16).unwrap(), "{line}");
            assert_eq!(typed, [int(12), int(13), int(14), int(15)], "{line}");
            // Use each known Java-backed dry clip, then withdraw one sample
            // after several admitted observations. No partial preview escapes.
            let mut observed = Vec::new();
            let refusal = fortress_biome_checked_candidate_chunk_overlay_intents(
                seed,
                candidate,
                clip,
                0,
                127,
                |position| {
                    observed.push(position);
                    (observed.len() < 5).then_some(position[1] > 32)
                },
            );
            assert_eq!(observed.len(), 5, "{line}");
            assert_eq!(
                refusal,
                Err(FortressBiomeOverlayRefusal::UnknownTerrain {
                    position: observed[4],
                }),
                "{line}"
            );
        }
        assert_eq!(routes, [2, 3]);
        assert_eq!(max_selected, 13);
    }

    #[test]
    fn native_generated_fortress_candidate_matches_supported_chunk_clips() {
        let cases = include_str!("../../../tools/datagen/nether-fortress-candidate-overlay-1.21.11.txt");
        let mut stair_clips = 0;
        let mut previously_refused = false;
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let parse = |i: usize| f[i].parse::<i32>().unwrap();
            let seed = f[0].parse().unwrap();
            let candidate = ChunkPos::new(parse(1), parse(2));
            let clip = ChunkPos::new(parse(3), parse(4));
            if f[7] == "refused" {
                assert!(
                    fortress_candidate_chunk_overlay_intents(seed, candidate, clip, 0, 127, |_| panic!(
                        "unsupported selected piece sampled terrain"
                    ))
                    .is_none()
                );
                continue;
            }

            if parse(7) & 128 != 0 {
                stair_clips += 1;
                previously_refused |= clip == ChunkPos::new(15, 1);
            }
            let result =
                fortress_candidate_chunk_overlay_intents(seed, candidate, clip, 0, 127, |p| Some(p[1] > 32))
                    .unwrap();
            assert_eq!(result.piece_count, parse(5) as usize, "{line}");
            assert_eq!(result.selected_indices.len(), parse(6) as usize, "{line}");
            assert!(result.selected_indices.is_sorted());
            assert_eq!(result.intents.len(), parse(8) as usize, "{line}");
            let mut marks = 0;
            let mut hash = 0xcbf29ce484222325_u64;
            for step in result.intents {
                use FortressChunkIntent::{MarkFenceShape, SetBlock};
                let ([x, y, z], kind) = match step {
                    SetBlock {
                        pos,
                        block: StartBlock::Air,
                    } => (pos, 0),
                    SetBlock {
                        pos,
                        block: StartBlock::NetherBricks,
                    } => (pos, 1),
                    SetBlock {
                        pos,
                        block: StartBlock::DryFence(bits),
                    } => (pos, 16 + i32::from(bits)),
                    MarkFenceShape { pos } => {
                        marks += 1;
                        (pos, 32)
                    }
                    _ => panic!(),
                };
                assert_eq!((x.div_euclid(16), z.div_euclid(16)), (clip.x, clip.z));
                for word in [x, y, z, kind] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(hash, u64::from_str_radix(f[9], 16).unwrap(), "{line}");
            assert_eq!(marks, parse(10), "{line}");
        }

        assert_eq!(stair_clips, 8);
        assert!(previously_refused);

        let no_sample = |_| panic!("rejected candidate sampled terrain");
        let preview =
            |candidate, clip| fortress_candidate_chunk_overlay_intents(0, candidate, clip, 0, 127, no_sample);
        assert!(preview(ChunkPos::new(0, 0), ChunkPos::new(10, 6)).is_none());
        assert!(preview(ChunkPos::new(-27, -10), ChunkPos::new(10, 6)).is_none());
        assert!(preview(ChunkPos::new(15, 2), ChunkPos::new(500, 500)).is_none());
        assert!(preview(ChunkPos::new(15, 2), ChunkPos::new(i32::MAX, 0)).is_none());
        assert!(
            fortress_candidate_chunk_overlay_intents(
                0,
                ChunkPos::new(15, 2),
                ChunkPos::new(15, 3),
                0,
                127,
                |_| None
            )
            .is_none()
        );
    }
}

fn start_intents(
    piece: FortressFirstPiece,
    shape: Shape,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
    floor: Option<i32>,
    mut replaceable: impl FnMut([i32; 3]) -> Option<bool>,
) -> Option<Vec<([i32; 3], StartBlock)>> {
    let extents = match shape {
        Shape::EndFiller(_) if matches!(piece.facing, FortressFacing::East | FortressFacing::West) => {
            [7, 9, 4]
        }
        Shape::EndFiller(_) => [4, 9, 7],
        Shape::Crossing => [18, 9, 18],
        Shape::Room => [6, 8, 6],
        Shape::Balcony => [8, 6, 8],
        Shape::Throne => throne_dimensions(piece.facing),
        Shape::StalkRoom | Shape::Entrance => [12, 13, 12],
        Shape::SmallCorridor | Shape::SmallCrossing | Shape::LeftTurn | Shape::RightTurn => [4, 6, 4],
        Shape::BridgeStairs => [6, 10, 6],
        Shape::CastleStairs if matches!(piece.facing, FortressFacing::East | FortressFacing::West) => {
            [9, 13, 4]
        }
        Shape::CastleStairs => [4, 13, 9],
        Shape::Straight if matches!(piece.facing, FortressFacing::East | FortressFacing::West) => [18, 9, 4],
        Shape::Straight => [4, 9, 18],
    };
    for (i, extent) in extents.into_iter().enumerate() {
        if piece.min[i].checked_add(extent)? != piece.max[i] || clip_min[i] > clip_max[i] {
            return None;
        }
    }
    if shape == Shape::Throne {
        // Java's upper fence is one block above the saved piece box.
        piece.max[1].checked_add(1)?;
    }
    let [a, b, c] = piece.min;
    let [d, _, e] = piece.max;
    let inside = |at: [i32; 3]| (0..3).all(|i| (clip_min[i]..=clip_max[i]).contains(&at[i]));
    let at = |x, y, z| match piece.facing {
        FortressFacing::North => [a + x, b + y, e - z],
        FortressFacing::South => [a + x, b + y, c + z],
        FortressFacing::West => [d - z, b + y, c + x],
        FortressFacing::East => [a + z, b + y, c + x],
    };
    let support =
        |mut column: [i32; 3], result: &mut Vec<_>, read: &mut dyn FnMut([i32; 3]) -> Option<bool>| {
            if let Some(bottom) = floor.filter(|_| inside(column)) {
                // Native clips the column's starting coordinate only, then reads
                // the stopping state even at the min-Y + 1 guard.
                while read(column)? && column[1] > bottom {
                    result.push((column, NetherBricks));
                    column[1] -= 1;
                }
            }
            Some(())
        };
    let mut result = Vec::new();
    let fill = |[x0, y0, z0, x1, y1, z1]: [i32; 6], unrotated: StartBlock, result: &mut Vec<_>| {
        let block = unrotated.orient(piece.facing);
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    let pos = at(x, y, z);
                    if inside(pos) {
                        result.push((pos, block));
                    }
                }
            }
        }
    };
    if let Shape::EndFiller(seed) = shape {
        let mut random = crate::worldgen_random::LegacyRandom::from_seed(i64::from(seed));
        let mut column = |x, y, bound| {
            let z = random.next_bounded(bound)?;
            fill([x, y, 0, x, y, z], NetherBricks, &mut result);
            Some(())
        };
        for x in 0..=4 {
            for y in 3..=4 {
                column(x, y, 8)?;
            }
        }
        column(0, 5, 8)?;
        column(4, 5, 8)?;
        for x in 0..=4 {
            column(x, 2, 5)?;
        }
        for x in 0..=4 {
            for y in 0..=1 {
                column(x, y, 3)?;
            }
        }
        return Some(result);
    }
    if matches!(shape, Shape::StalkRoom | Shape::Entrance) {
        let fence = StartBlock::DryFence;
        use FortressFacing::{East, North, West};
        use StartBlock::DryStraightStair as stair;
        for (bounds, kind) in [
            ([0, 3, 0, 12, 4, 12], NetherBricks),
            ([0, 5, 0, 12, 13, 12], Air),
            ([0, 5, 0, 1, 12, 12], NetherBricks),
            ([11, 5, 0, 12, 12, 12], NetherBricks),
            ([2, 5, 11, 4, 12, 12], NetherBricks),
            ([8, 5, 11, 10, 12, 12], NetherBricks),
            ([5, 9, 11, 7, 12, 12], NetherBricks),
            ([2, 5, 0, 4, 12, 1], NetherBricks),
            ([8, 5, 0, 10, 12, 1], NetherBricks),
            ([5, 9, 0, 7, 12, 1], NetherBricks),
            ([2, 11, 2, 10, 12, 10], NetherBricks),
        ] {
            fill(bounds, kind, &mut result);
        }
        if shape == Shape::Entrance {
            fill([5, 8, 0, 7, 8, 0], fence(0), &mut result);
        }
        for i in (1..=11).step_by(2) {
            for (bounds, kind) in [
                ([i, 10, 0, i, 11, 0], fence(10)),
                ([i, 10, 12, i, 11, 12], fence(10)),
                ([0, 10, i, 0, 11, i], fence(5)),
                ([12, 10, i, 12, 11, i], fence(5)),
                ([i, 13, 0, i, 13, 0], NetherBricks),
                ([i, 13, 12, i, 13, 12], NetherBricks),
                ([0, 13, i, 0, 13, i], NetherBricks),
                ([12, 13, i, 12, 13, i], NetherBricks),
            ] {
                fill(bounds, kind, &mut result);
            }
            if i != 11 {
                let j = i + 1;
                for (bounds, kind) in [
                    ([j, 13, 0, j, 13, 0], fence(10)),
                    ([j, 13, 12, j, 13, 12], fence(10)),
                    ([0, 13, j, 0, 13, j], fence(5)),
                    ([12, 13, j, 12, 13, j], fence(5)),
                ] {
                    fill(bounds, kind, &mut result);
                }
            }
        }
        for (x, z, mask) in [(0, 0, 3), (0, 12, 6), (12, 12, 12), (12, 0, 9)] {
            fill([x, 13, z, x, 13, z], fence(mask), &mut result);
        }
        for z in (3..=9).step_by(2) {
            fill([1, 7, z, 1, 8, z], fence(13), &mut result);
            fill([11, 7, z, 11, 8, z], fence(7), &mut result);
        }
        if shape == Shape::StalkRoom {
            for step in 0..=6 {
                let z = step + 4;
                fill([5, 5 + step, z, 7, 5 + step, z], stair(North), &mut result);
                if (5..=8).contains(&z) {
                    fill([5, 5, z, 7, step + 4, z], NetherBricks, &mut result);
                } else if (9..=10).contains(&z) {
                    fill([5, 8, z, 7, step + 4, z], NetherBricks, &mut result);
                }
                if step >= 1 {
                    fill([5, 6 + step, z, 7, 9 + step, z], Air, &mut result);
                }
            }
            for (bounds, kind) in [
                ([5, 12, 11, 7, 12, 11], stair(North)),
                ([5, 6, 7, 5, 7, 7], fence(7)),
                ([7, 6, 7, 7, 7, 7], fence(13)),
                ([5, 13, 12, 7, 13, 12], Air),
                ([2, 5, 2, 3, 5, 3], NetherBricks),
                ([2, 5, 9, 3, 5, 10], NetherBricks),
                ([2, 5, 4, 2, 5, 8], NetherBricks),
                ([9, 5, 2, 10, 5, 3], NetherBricks),
                ([9, 5, 9, 10, 5, 10], NetherBricks),
                ([10, 5, 4, 10, 5, 8], NetherBricks),
            ] {
                fill(bounds, kind, &mut result);
            }
            for (x, facing) in [(4, West), (8, East)] {
                for z in [2, 3, 9, 10] {
                    fill([x, 5, z, x, 5, z], stair(facing), &mut result);
                }
            }
            for (bounds, kind) in [
                ([3, 4, 4, 4, 4, 8], StartBlock::SoulSand),
                ([8, 4, 4, 9, 4, 8], StartBlock::SoulSand),
                ([3, 5, 4, 4, 5, 8], StartBlock::NetherWartAgeZero),
                ([8, 5, 4, 9, 5, 8], StartBlock::NetherWartAgeZero),
            ] {
                fill(bounds, kind, &mut result);
            }
        }
        for (bounds, kind) in [
            ([4, 2, 0, 8, 2, 12], NetherBricks),
            ([0, 2, 4, 12, 2, 8], NetherBricks),
            ([4, 0, 0, 8, 1, 3], NetherBricks),
            ([4, 0, 9, 8, 1, 12], NetherBricks),
            ([0, 0, 4, 3, 1, 8], NetherBricks),
            ([9, 0, 4, 12, 1, 8], NetherBricks),
        ] {
            fill(bounds, kind, &mut result);
        }
        for x in 4..=8 {
            for z in 0..=2 {
                support(at(x, -1, z), &mut result, &mut replaceable)?;
                support(at(x, -1, 12 - z), &mut result, &mut replaceable)?;
            }
        }
        for x in 0..=2 {
            for z in 4..=8 {
                support(at(x, -1, z), &mut result, &mut replaceable)?;
                support(at(12 - x, -1, z), &mut result, &mut replaceable)?;
            }
        }
        if shape == Shape::Entrance {
            fill([5, 5, 5, 7, 5, 7], NetherBricks, &mut result);
            fill([6, 1, 6, 6, 4, 6], Air, &mut result);
            fill([6, 0, 6, 6, 0, 6], NetherBricks, &mut result);
            let [x, y, z] = ENTRANCE_LAVA_LOCAL;
            fill([x, y, z, x, y, z], StartBlock::SourceLava, &mut result);
        }
        return Some(result);
    }
    let boxes = match shape {
        Shape::Crossing => &BOXES[..],
        Shape::Room => &ROOM_BOXES[..],
        Shape::Balcony => &BALCONY_BOXES[..],
        Shape::Throne => &THRONE_BOXES[..],
        Shape::StalkRoom | Shape::Entrance => &[],
        Shape::SmallCorridor => &SMALL_CORRIDOR_BOXES[..],
        Shape::SmallCrossing => &SMALL_CROSSING_BOXES[..],
        Shape::LeftTurn => &LEFT_TURN_BOXES[..],
        Shape::RightTurn => &RIGHT_TURN_BOXES[..],
        Shape::BridgeStairs => &BRIDGE_STAIRS_BOXES[..],
        Shape::Straight => &STRAIGHT_BOXES[..],
        Shape::CastleStairs | Shape::EndFiller(_) => &[],
    };
    for (index, &(bounds, block)) in boxes.iter().enumerate() {
        fill(bounds, block, &mut result);
        if (shape == Shape::Straight && index == 7) || (shape == Shape::Crossing && index == 15) {
            for x in if shape == Shape::Straight { 0..=4 } else { 7..=11 } {
                for z in 0..=2 {
                    support(at(x, -1, z), &mut result, &mut replaceable)?;
                    support(at(x, -1, 18 - z), &mut result, &mut replaceable)?;
                }
            }
        } else if shape == Shape::Crossing && index == 19 {
            for x in 0..=2 {
                for z in 7..=11 {
                    support(at(x, -1, z), &mut result, &mut replaceable)?;
                    support(at(18 - x, -1, z), &mut result, &mut replaceable)?;
                }
            }
        }
    }
    if matches!(
        shape,
        Shape::Room
            | Shape::Throne
            | Shape::BridgeStairs
            | Shape::SmallCorridor
            | Shape::SmallCrossing
            | Shape::LeftTurn
            | Shape::RightTurn
    ) {
        let edge = if matches!(
            shape,
            Shape::SmallCorridor | Shape::SmallCrossing | Shape::LeftTurn | Shape::RightTurn
        ) {
            4
        } else {
            6
        };
        for x in 0..=edge {
            for z in 0..=edge {
                support(at(x, -1, z), &mut result, &mut replaceable)?;
            }
        }
    }
    if shape == Shape::Balcony {
        for z in 0..=5 {
            for x in 0..=8 {
                support(at(x, -1, z), &mut result, &mut replaceable)?;
            }
        }
    }
    if shape == Shape::CastleStairs {
        for z in 0_i32..=9 {
            let base = (7 - z).max(1);
            let roof = (base + 5).max(14 - z).min(13);
            fill([0, 0, z, 4, base, z], NetherBricks, &mut result);
            fill([1, base + 1, z, 3, roof - 1, z], Air, &mut result);
            if z <= 6 {
                fill(
                    [1, base + 1, z, 3, base + 1, z],
                    StartBlock::DryStraightStair(FortressFacing::South),
                    &mut result,
                );
            }
            fill([0, roof, z, 4, roof, z], NetherBricks, &mut result);
            fill([0, base + 1, z, 0, roof - 1, z], NetherBricks, &mut result);
            fill([4, base + 1, z, 4, roof - 1, z], NetherBricks, &mut result);
            if z % 2 == 0 {
                for x in [0, 4] {
                    fill(
                        [x, base + 2, z, x, base + 3, z],
                        StartBlock::DryFence(5),
                        &mut result,
                    );
                }
            }
            for x in 0..=4 {
                support(at(x, -1, z), &mut result, &mut replaceable)?;
            }
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    #[test]
    fn native_fortress_end_filler_matches_seeded_order_and_clips() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-end-filler-1.21.11.txt");
        assert_eq!(rows.lines().count(), 100);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "east" => East,
                "west" => West,
                _ => panic!("unexpected facing"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let mut extent = [4, 9, 7];
            if matches!(facing, East | West) {
                extent.swap(0, 2);
            }
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unexpected clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::EndFiller,
                facing,
                min,
                max,
            };
            let seed = f[10].parse::<i32>().unwrap();
            let writes = fortress_end_filler_intents(piece, Some(seed), lo, hi).unwrap();
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for ([x, y, z], block) in &writes {
                assert_eq!(*block, NetherBricks);
                for word in [*x, *y, *z, 1] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                }
            }
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert!(fortress_end_filler_intents(piece, None, lo, hi).is_none());
            assert!(
                fortress_end_filler_intents(
                    FortressBridgePiece {
                        kind: FortressBridgePieceKind::Straight,
                        ..piece
                    },
                    Some(seed),
                    lo,
                    hi
                )
                .is_none()
            );
        }
    }

    use super::*;

    #[test]
    fn native_fortress_room_matches_supports_and_fence_states() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-room-blocks-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [6, 8, 6];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::Room,
                facing,
                min,
                max,
            };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_room_intents_with_supports(piece, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_room_intents_with_supports(piece, lo, hi, -400, |_| panic!("over budget")).is_none()
            );
            if reads > 0 {
                assert!(fortress_room_intents_with_supports(piece, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_bridge_stairs_matches_supports_and_fence_states() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-bridge-stairs-blocks-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [6, 10, 6];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::Stairs,
                facing,
                min,
                max,
            };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_bridge_stairs_intents_with_supports(piece, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_bridge_stairs_intents_with_supports(piece, lo, hi, -400, |_| panic!("over budget"))
                    .is_none()
            );
            if reads > 0 {
                assert!(fortress_bridge_stairs_intents_with_supports(piece, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_throne_already_placed_matches_geometry() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-throne-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let mut extent = [6, 7, 8];
            if matches!(facing, East | West) {
                extent.swap(0, 2);
            }
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], [max[0], max[1] + 1, max[2]]),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::Throne,
                facing,
                min,
                max,
            };
            assert!(
                fortress_throne_intents_with_supports(piece, false, lo, hi, 0, |_| panic!(
                    "unplaced spawner must refuse before reads"
                ))
                .is_none()
            );
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_throne_intents_with_supports(piece, true, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_throne_intents_with_supports(piece, true, lo, hi, -400, |_| panic!("over budget"))
                    .is_none()
            );
            if reads > 0 {
                assert!(fortress_throne_intents_with_supports(piece, true, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_entrance_matches_order_and_final_lava_tick() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-entrance-1.21.11.txt");
        assert_eq!(rows.lines().count(), 24);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [12, 13, 12];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                "5" => ([-15, 53, 35], [-15, 53, 35]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::Entrance,
                facing,
                min,
                max,
            };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let plan = fortress_entrance_intents_with_supports(piece, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let writes = plan.blocks;
            let tick_hash = plan.lava_tick_after_blocks.map_or(initial, |[x, y, z]| {
                assert_eq!(writes.last(), Some(&([x, y, z], StartBlock::SourceLava)));
                [x, y, z, writes.len() as i32].into_iter().fold(initial, extend)
            });
            assert_eq!(
                usize::from(plan.lava_tick_after_blocks.is_some()),
                f[10].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(tick_hash, u64::from_str_radix(f[11], 16).unwrap(), "{line}");
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_entrance_intents_with_supports(piece, lo, hi, -400, |_| panic!("over budget"))
                    .is_none()
            );
            if reads > 0 {
                assert!(fortress_entrance_intents_with_supports(piece, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_small_corridor_matches_supports_and_fence_states() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-small-corridor-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [4, 6, 4];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressCastleSelection {
                kind: Some(FortressCastlePieceKind::Corridor),
                chest_pending: false,
                filler_seed: None,
                min,
                max,
            };
            for refused in [
                FortressCastleSelection {
                    kind: Some(FortressCastlePieceKind::Stairs),
                    ..piece
                },
                FortressCastleSelection {
                    chest_pending: true,
                    ..piece
                },
                FortressCastleSelection {
                    filler_seed: Some(1),
                    ..piece
                },
            ] {
                assert!(
                    fortress_small_corridor_intents_with_supports(refused, facing, lo, hi, 0, |_| panic!(
                        "unexpected terrain read"
                    ))
                    .is_none()
                );
            }
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes =
                fortress_small_corridor_intents_with_supports(piece, facing, lo, hi, 0, |[x, y, z]| {
                    reads += 1;
                    read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                    // Mixed native profile progresses through air, lava, water,
                    // glow lichen, seagrass and tall seagrass to solid netherrack.
                    Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
                })
                .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_small_corridor_intents_with_supports(piece, facing, lo, hi, -400, |_| panic!(
                    "over budget"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(
                    fortress_small_corridor_intents_with_supports(piece, facing, lo, hi, 0, |_| { None })
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn native_fortress_small_crossing_matches_order_and_supports() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-small-crossing-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [4, 6, 4];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressCastleSelection {
                kind: Some(FortressCastlePieceKind::Crossing),
                chest_pending: false,
                filler_seed: None,
                min,
                max,
            };
            for refused in [
                FortressCastleSelection {
                    kind: Some(FortressCastlePieceKind::Stairs),
                    ..piece
                },
                FortressCastleSelection {
                    chest_pending: true,
                    ..piece
                },
                FortressCastleSelection {
                    filler_seed: Some(1),
                    ..piece
                },
            ] {
                assert!(
                    fortress_small_crossing_intents_with_supports(refused, facing, lo, hi, 0, |_| panic!(
                        "unexpected terrain read"
                    ))
                    .is_none()
                );
            }
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes =
                fortress_small_crossing_intents_with_supports(piece, facing, lo, hi, 0, |[x, y, z]| {
                    reads += 1;
                    read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                    // Mixed native profile progresses through air, lava, water,
                    // glow lichen, seagrass and tall seagrass to solid netherrack.
                    Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
                })
                .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_small_crossing_intents_with_supports(piece, facing, lo, hi, -400, |_| panic!(
                    "over budget"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(
                    fortress_small_crossing_intents_with_supports(piece, facing, lo, hi, 0, |_| { None })
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn native_fortress_balcony_matches_order_supports_and_fence_states() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-balcony-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [8, 6, 8];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressCastleSelection {
                kind: Some(FortressCastlePieceKind::Balcony),
                chest_pending: false,
                filler_seed: None,
                min,
                max,
            };
            for refused in [
                FortressCastleSelection {
                    kind: Some(FortressCastlePieceKind::Stairs),
                    ..piece
                },
                FortressCastleSelection {
                    chest_pending: true,
                    ..piece
                },
                FortressCastleSelection {
                    filler_seed: Some(1),
                    ..piece
                },
            ] {
                assert!(
                    fortress_balcony_intents_with_supports(refused, facing, lo, hi, 0, |_| panic!(
                        "unexpected terrain read"
                    ))
                    .is_none()
                );
            }
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_balcony_intents_with_supports(piece, facing, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_balcony_intents_with_supports(piece, facing, lo, hi, -400, |_| panic!(
                    "over budget"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(fortress_balcony_intents_with_supports(piece, facing, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_stalk_room_matches_ordered_states_and_supports() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-stalk-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [12, 13, 12];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressCastleSelection {
                kind: Some(FortressCastlePieceKind::StalkRoom),
                chest_pending: false,
                filler_seed: None,
                min,
                max,
            };
            for refused in [
                FortressCastleSelection {
                    kind: Some(FortressCastlePieceKind::Stairs),
                    ..piece
                },
                FortressCastleSelection {
                    chest_pending: true,
                    ..piece
                },
                FortressCastleSelection {
                    filler_seed: Some(1),
                    ..piece
                },
            ] {
                assert!(
                    fortress_stalk_room_intents_with_supports(refused, facing, lo, hi, 0, |_| panic!(
                        "unexpected terrain read"
                    ))
                    .is_none()
                );
            }
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_stalk_room_intents_with_supports(piece, facing, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_stalk_room_intents_with_supports(piece, facing, lo, hi, -400, |_| panic!(
                    "over budget"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(
                    fortress_stalk_room_intents_with_supports(piece, facing, lo, hi, 0, |_| None).is_none()
                );
            }
        }
    }

    #[test]
    fn native_fortress_corridor_turns_match_order_fences_and_supports() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-corridor-turns-1.21.11.txt");
        assert_eq!(rows.lines().count(), 40);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = [4, 6, 4];
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let variant = f[1].parse::<u8>().unwrap();
            let mode = variant % 5;
            let (lo, hi) = match mode {
                0 | 4 => ([min[0], 0, min[2]], max),
                1 => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                2 => (min, max),
                3 => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressCastleSelection {
                kind: Some(if variant < 5 {
                    FortressCastlePieceKind::LeftTurn
                } else {
                    FortressCastlePieceKind::RightTurn
                }),
                chest_pending: false,
                filler_seed: None,
                min,
                max,
            };
            for refused in [
                FortressCastleSelection {
                    kind: Some(FortressCastlePieceKind::Stairs),
                    ..piece
                },
                FortressCastleSelection {
                    chest_pending: true,
                    ..piece
                },
                FortressCastleSelection {
                    filler_seed: Some(1),
                    ..piece
                },
            ] {
                assert!(
                    fortress_corridor_turn_intents_with_supports(refused, facing, lo, hi, 0, |_| panic!(
                        "unexpected terrain read"
                    ))
                    .is_none()
                );
            }
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes =
                fortress_corridor_turn_intents_with_supports(piece, facing, lo, hi, 0, |[x, y, z]| {
                    reads += 1;
                    read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                    // Mixed native profile progresses through air, lava, water,
                    // glow lichen, seagrass and tall seagrass to solid netherrack.
                    Some(mode == 4 || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
                })
                .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_corridor_turn_intents_with_supports(piece, facing, lo, hi, -400, |_| panic!(
                    "over budget"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(
                    fortress_corridor_turn_intents_with_supports(piece, facing, lo, hi, 0, |_| { None })
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn native_fortress_castle_stairs_match_supports_and_oriented_states() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-stairs-blocks-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = if matches!(facing, East | West) {
                [9, 13, 4]
            } else {
                [4, 13, 9]
            };
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressCastleSelection {
                kind: Some(FortressCastlePieceKind::Stairs),
                min,
                max,
                chest_pending: false,
                filler_seed: None,
            };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes =
                fortress_castle_stairs_intents_with_supports(piece, facing, lo, hi, 0, |[x, y, z]| {
                    reads += 1;
                    read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                    // Mixed native profile progresses through air, lava, water,
                    // glow lichen, seagrass and tall seagrass to solid netherrack.
                    Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
                })
                .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_castle_stairs_intents_with_supports(piece, facing, lo, hi, -400, |_| panic!(
                    "over budget"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(
                    fortress_castle_stairs_intents_with_supports(piece, facing, lo, hi, 0, |_| { None })
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn native_fortress_straight_matches_supports_and_fence_states() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-straight-blocks-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let extent = if matches!(facing, East | West) {
                [18, 9, 4]
            } else {
                [4, 9, 18]
            };
            let max = std::array::from_fn(|i| min[i] + extent[i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::Straight,
                facing,
                min,
                max,
            };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_straight_intents_with_supports(piece, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [
                    x,
                    y,
                    z,
                    match kind {
                        Air => 0,
                        NetherBricks => 1,
                        StartBlock::SoulSand => 40,
                        StartBlock::NetherWartAgeZero => 41,
                        StartBlock::SourceLava => 42,
                        StartBlock::DryFence(bits) => 16 + i32::from(bits),
                        StartBlock::DryStraightStair(facing) => {
                            32 + match facing {
                                North => 0,
                                East => 1,
                                South => 2,
                                West => 3,
                            }
                        }
                    },
                ]
                .into_iter()
                .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(
                writes.iter().filter(|(_, s)| s.needs_shape_recheck()).count(),
                f[9].parse::<usize>().unwrap(),
                "{line}"
            );
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_straight_intents_with_supports(piece, lo, hi, -400, |_| panic!("over budget"))
                    .is_none()
            );
            if reads > 0 {
                assert!(fortress_straight_intents_with_supports(piece, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_non_start_crossing_matches_inherited_support_program() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-crossing-blocks-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let max = std::array::from_fn(|i| min[i] + [18, 9, 18][i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressBridgePiece {
                kind: FortressBridgePieceKind::Crossing,
                facing,
                min,
                max,
            };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_crossing_intents_with_supports(piece, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [x, y, z, i32::from(kind == NetherBricks)]
                    .into_iter()
                    .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_crossing_intents_with_supports(piece, lo, hi, -400, |_| panic!("over budget"))
                    .is_none()
            );
            let wrong_kind = FortressBridgePiece {
                kind: FortressBridgePieceKind::Straight,
                ..piece
            };
            assert!(
                fortress_crossing_intents_with_supports(wrong_kind, lo, hi, 0, |_| panic!(
                    "unexpected terrain read"
                ))
                .is_none()
            );
            if reads > 0 {
                assert!(fortress_crossing_intents_with_supports(piece, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_supports_match_order_stops_and_clip() {
        use FortressFacing::*;
        let rows = include_str!("../../../tools/datagen/nether-fortress-supports-1.21.11.txt");
        assert_eq!(rows.lines().count(), 20);
        for line in rows.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let max = std::array::from_fn(|i| min[i] + [18, 9, 18][i]);
            let (lo, hi) = match f[1] {
                "0" | "4" => ([min[0], 0, min[2]], max),
                "1" => ([-16, min[1] - 1, 32], [-1, max[1], 47]),
                "2" => (min, max),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressFirstPiece { facing, min, max };
            let mut reads = 0;
            let extend = |hash: u64, word: i32| (hash ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
            let initial = 0xcbf2_9ce4_8422_2325_u64;
            let mut read_hash = initial;
            let writes = fortress_start_intents_with_supports(piece, lo, hi, 0, |[x, y, z]| {
                reads += 1;
                read_hash = [x, y, z].into_iter().fold(read_hash, extend);
                // Mixed native profile progresses through air, lava, water,
                // glow lichen, seagrass and tall seagrass to solid netherrack.
                Some(f[1] == "4" || (x + z).rem_euclid(7) + min[1] - 1 - y < 6)
            })
            .unwrap();
            let hash = writes.iter().fold(initial, |digest, &([x, y, z], kind)| {
                [x, y, z, i32::from(kind == NetherBricks)]
                    .into_iter()
                    .fold(digest, extend)
            });
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
            assert_eq!(reads, f[7].parse::<usize>().unwrap(), "{line}");
            assert_eq!(read_hash, u64::from_str_radix(f[8], 16).unwrap(), "{line}");
            assert!(
                fortress_start_intents_with_supports(piece, lo, hi, -400, |_| panic!("over budget"))
                    .is_none()
            );
            if reads > 0 {
                assert!(fortress_start_intents_with_supports(piece, lo, hi, 0, |_| None).is_none());
            }
        }
    }

    #[test]
    fn native_fortress_start_blocks_match_order_clips_and_signed_translations() {
        use FortressFacing::*;
        let cases = include_str!("../../../tools/datagen/nether-fortress-start-blocks-1.21.11.txt");
        assert_eq!(cases.lines().count(), 16);
        for line in cases.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let facing = match f[0] {
                "north" => North,
                "south" => South,
                "west" => West,
                "east" => East,
                _ => panic!("unknown native orientation"),
            };
            let min = std::array::from_fn(|i| f[i + 2].parse::<i32>().unwrap());
            let max = std::array::from_fn(|i| min[i] + [18, 9, 18][i]);
            let (lo, hi) = match f[1] {
                "0" => (min, max),
                "1" => ([-16, min[1], 32], [-1, max[1], 47]),
                "2" => ([min[0], min[1] + 6, min[2]], [max[0], min[1] + 6, max[2]]),
                "3" => ([100, min[1], 100], [115, max[1], 115]),
                _ => panic!("unknown native clip"),
            };
            let piece = FortressFirstPiece { facing, min, max };
            for offset in [[0, 0, 0], [-131, 7, 85], [77, -19, -112]] {
                let shift = |point: [i32; 3]| std::array::from_fn(|i| point[i] + offset[i]);
                let moved = FortressFirstPiece {
                    facing,
                    min: shift(min),
                    max: shift(max),
                };
                let writes = fortress_start_block_intents(moved, shift(lo), shift(hi)).unwrap();
                let mut digest = 0xcbf2_9ce4_8422_2325_u64;
                for ([x, y, z], kind) in &writes {
                    let words = [
                        x - offset[0],
                        y - offset[1],
                        z - offset[2],
                        i32::from(*kind == NetherBricks),
                    ];
                    for word in words {
                        digest = (digest ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                    }
                }
                assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line} {offset:?}");
                assert_eq!(
                    digest,
                    u64::from_str_radix(f[6], 16).unwrap(),
                    "{line} {offset:?}"
                );
            }
            assert!(fortress_start_block_intents(piece, [1; 3], [0; 3]).is_none());
        }
        let malformed = FortressFirstPiece {
            facing: North,
            min: [i32::MAX; 3],
            max: [i32::MAX; 3],
        };
        assert!(fortress_start_block_intents(malformed, [0; 3], [0; 3]).is_none());
    }
}
