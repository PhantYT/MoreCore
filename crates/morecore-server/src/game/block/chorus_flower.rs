//! A known direct chorus flower support, not stem growth or propagation.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

pub fn flower(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "chorus_flower"
}

pub fn known_support(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "end_stone" | "chorus_plant")
}

/// A floor of End stone/chorus plant wins. Over proved air, a flower can
/// hang beside exactly one stem with known air on the remaining three sides.
pub fn supported(pos: BlockPos, mut read: impl FnMut(BlockPos) -> Option<BlockState>) -> Option<bool> {
    let floor = read(pos.relative(Direction::Down)).filter(|s| s.is_valid())?;
    if known_support(floor) {
        return Some(true);
    }
    if !floor.is_air() {
        return Some(false);
    }
    let sides = SIDES.map(|direction| read(pos.relative(direction)).filter(|s| s.is_valid()));
    let mut stems = 0;
    let mut blocked = false;
    for side in sides {
        let side = side?;
        if side.block().name == "chorus_plant" {
            stems += 1;
        } else if !side.is_air() {
            blocked = true;
        }
    }
    Some(stems == 1 && !blocked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_floor_or_unblocked_single_side_with_known_air_only() {
        let p = BlockPos::new(4, 9, 5);
        let below = p.relative(Direction::Down);
        let east = p.relative(Direction::East);
        let west = p.relative(Direction::West);
        let stone = BlockState::default_of("stone").unwrap();
        let end = BlockState::default_of("end_stone").unwrap();
        let stem = BlockState::default_of("chorus_plant").unwrap();
        assert_eq!(supported(p, |q| (q == below).then_some(end)), Some(true));
        assert_eq!(supported(p, |q| (q == below).then_some(stem)), Some(true));
        assert_eq!(supported(p, |q| (q == below).then_some(stone)), Some(false));
        assert_eq!(
            supported(p, |q| Some(if q == east { stem } else { BlockState::AIR })),
            Some(true)
        );
        assert_eq!(
            supported(p, |q| Some(if q == east || q == west {
                stem
            } else {
                BlockState::AIR
            })),
            Some(false)
        );
        assert_eq!(
            supported(p, |q| Some(if q == east {
                stem
            } else if q == west {
                stone
            } else {
                BlockState::AIR
            })),
            Some(false)
        );
        assert_eq!(
            supported(p, |q| (q != west).then_some(if q == east {
                stem
            } else {
                BlockState::AIR
            })),
            None
        );
    }
}
