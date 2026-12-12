//! A small verified same-height landing subset of dragon-egg teleportation.

use morecore_data::BlockState;
use morecore_types::BlockPos;

pub const OFFSETS: [(i32, i32); 8] = [
    (-1, -1),
    (-1, 0),
    (-1, 1),
    (0, -1),
    (0, 1),
    (1, -1),
    (1, 0),
    (1, 1),
];

pub fn candidate(
    origin: BlockPos,
    offset: (i32, i32),
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockPos> {
    if !OFFSETS.contains(&offset) {
        return None;
    }
    let (dx, dz) = offset;
    let pos = BlockPos::new(origin.x.checked_add(dx)?, origin.y, origin.z.checked_add(dz)?);
    if pos.chunk() != origin.chunk() {
        return None;
    }
    let floor = BlockPos::new(pos.x, pos.y.checked_sub(1)?, pos.z);
    (loaded(pos).is_some_and(|s| s.is_valid() && s.is_air())
        && loaded(floor)
            .is_some_and(|s| s.is_valid() && matches!(s.block().name, "stone" | "grass_block" | "dirt")))
    .then_some(pos)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn egg_destination_requires_exact_same_chunk_known_air_and_stable_floor() {
        let start = BlockPos::new(0, 4, 5);
        let stone = BlockState::default_of("stone").unwrap();
        let solid = |p: BlockPos| Some(if p.y == 3 { stone } else { BlockState::AIR });
        assert_eq!(candidate(start, (0, 1), solid), Some(BlockPos::new(0, 4, 6)));
        assert_eq!(candidate(start, (0, 0), solid), None);
        assert_eq!(candidate(start, (0, 2), solid), None);
        assert_eq!(candidate(start, (-1, 0), |_| panic!("cross-chunk reads")), None);
        assert_eq!(candidate(start, (0, 1), |_| None), None);
        assert_eq!(candidate(start, (0, 1), |_| Some(stone)), None);
        assert_eq!(candidate(start, (0, 1), |_| Some(BlockState::AIR)), None);
    }
}
