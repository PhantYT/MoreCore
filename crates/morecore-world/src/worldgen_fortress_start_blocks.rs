//! Offline StartPiece in-box writes only. Terrain-dependent supports are excluded.
use crate::worldgen_structure_candidates::{FortressFacing, FortressFirstPiece};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartBlock {
    Air,
    NetherBricks,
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

/// Return ordered block-state intents within the piece and an inclusive clip.
/// No terrain reads, downward supports, block updates, or world writes.
pub fn fortress_start_block_intents(
    piece: FortressFirstPiece,
    clip_min: [i32; 3],
    clip_max: [i32; 3],
) -> Option<Vec<([i32; 3], StartBlock)>> {
    for (i, extent) in [18, 9, 18].into_iter().enumerate() {
        if piece.min[i].checked_add(extent)? != piece.max[i] || clip_min[i] > clip_max[i] {
            return None;
        }
    }
    let [a, b, c] = piece.min;
    let [d, _, e] = piece.max;
    let mut result = Vec::new();
    for ([x0, y0, z0, x1, y1, z1], kind) in BOXES {
        for y in y0..=y1 {
            for x in x0..=x1 {
                for z in z0..=z1 {
                    use FortressFacing::*;
                    let at = match piece.facing {
                        North => [a + x, b + y, e - z],
                        South => [a + x, b + y, c + z],
                        West => [d - z, b + y, c + x],
                        East => [a + z, b + y, c + x],
                    };
                    if (0..3).all(|i| (clip_min[i]..=clip_max[i]).contains(&at[i])) {
                        result.push((at, kind));
                    }
                }
            }
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_fortress_start_blocks_match_order_orientations_and_clips() {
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
            let writes = fortress_start_block_intents(piece, lo, hi).unwrap();
            let mut digest = 0xcbf2_9ce4_8422_2325_u64;
            for ([x, y, z], kind) in &writes {
                for word in [*x, *y, *z, i32::from(*kind == NetherBricks)] {
                    digest = (digest ^ u64::from(word as u32)).wrapping_mul(0x100_0000_01b3);
                }
            }
            assert_eq!(writes.len(), f[5].parse::<usize>().unwrap(), "{line}");
            assert_eq!(digest, u64::from_str_radix(f[6], 16).unwrap(), "{line}");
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
