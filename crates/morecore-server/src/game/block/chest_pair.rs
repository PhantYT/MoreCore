//! Pairing and validation of ordinary double chests. No world or inventory reads.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

fn facing(state: BlockState) -> Option<Direction> {
    if !state.is_valid() || state.block().name != "chest" {
        return None;
    }
    let facing = state.get("facing")?;
    [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ]
    .into_iter()
    .find(|direction| direction.name() == facing)
}

fn relative(pos: BlockPos, direction: Direction) -> Option<BlockPos> {
    let [x, y, z] = direction.normal();
    Some(BlockPos::new(
        pos.x.checked_add(x)?,
        pos.y.checked_add(y)?,
        pos.z.checked_add(z)?,
    ))
}

/// Direction from a valid chest half to its partner. A left half looks toward
/// the right half along the clockwise direction from the chest front. Verified
/// by vanilla Java 1.21.11 neighbor updates (north-facing left joins east).
pub(in crate::game) fn adjacent_half(state: BlockState) -> Option<Direction> {
    let right = facing(state)?.clockwise();
    match state.get("type")? {
        "left" => Some(right),
        "right" => Some(right.opposite()),
        _ => None,
    }
}

/// Pair two horizontally adjacent same-facing normal single chests. Return the
/// updated halves in canonical [left, right] order, preserving other properties.
pub(in crate::game) fn pair(
    a_pos: BlockPos,
    a: BlockState,
    b_pos: BlockPos,
    b: BlockState,
) -> Option<[(BlockPos, BlockState); 2]> {
    let a_facing = facing(a)?;
    if a_facing != facing(b)? || a.get("type") != Some("single") || b.get("type") != Some("single") {
        return None;
    }
    let right = a_facing.clockwise();
    let ((left_pos, left_state), (right_pos, right_state)) = if relative(a_pos, right) == Some(b_pos) {
        ((a_pos, a), (b_pos, b))
    } else if relative(b_pos, right) == Some(a_pos) {
        ((b_pos, b), (a_pos, a))
    } else {
        return None;
    };
    Some([
        (left_pos, left_state.with("type", "left")?),
        (right_pos, right_state.with("type", "right")?),
    ])
}

/// Validate that two halves of the same facing reference each other; return
/// their ordered [left, right] positions. Never reinterpret a missing half.
pub(in crate::game) fn verify_pair(
    a_pos: BlockPos,
    a: BlockState,
    b_pos: BlockPos,
    b: BlockState,
) -> Option<[BlockPos; 2]> {
    if facing(a)? != facing(b)?
        || relative(a_pos, adjacent_half(a)?) != Some(b_pos)
        || relative(b_pos, adjacent_half(b)?) != Some(a_pos)
    {
        return None;
    }
    match (a.get("type")?, b.get("type")?) {
        ("left", "right") => Some([a_pos, b_pos]),
        ("right", "left") => Some([b_pos, a_pos]),
        _ => None,
    }
}

/// Restore one known orphaned normal half to single; the caller checks the world.
pub(in crate::game) fn reset_single(state: BlockState) -> Option<BlockState> {
    adjacent_half(state)?;
    state.with("type", "single")
}

/// Admit free water and the proved non-conducting glass and ice cubes. Tinted
/// glass blocks light but not vanilla chest lids. Unknown covers stay
/// blocked rather than inferring redstone conductivity from appearance.
pub(in crate::game) fn clear_lid(above: BlockState) -> bool {
    if !above.is_valid() {
        return false;
    }
    let cover = above.block().name;
    above.is_air()
        || matches!(cover, "water" | "glass" | "tinted_glass" | "ice" | "frosted_ice")
        || cover.ends_with("_stained_glass")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn chest(facing: Direction, kind: &str, waterlogged: bool) -> BlockState {
        BlockState::from_properties(
            "chest",
            [
                ("facing", facing.name()),
                ("type", kind),
                ("waterlogged", if waterlogged { "true" } else { "false" }),
            ],
        )
        .unwrap()
    }

    #[test]
    fn proved_glass_and_nonconducting_ice_cubes_do_not_obstruct_chest_lids() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        assert!(clear_lid(BlockState::AIR));
        for cover in ["glass", "tinted_glass", "ice"] {
            assert!(clear_lid(block(cover)), "{cover}");
        }
        for age in 0..=3 {
            assert!(clear_lid(block(&format!("frosted_ice[age={age}]"))));
        }
        for color in [
            "white",
            "orange",
            "magenta",
            "light_blue",
            "yellow",
            "lime",
            "pink",
            "gray",
            "light_gray",
            "cyan",
            "purple",
            "blue",
            "brown",
            "green",
            "red",
            "black",
        ] {
            assert!(clear_lid(block(&format!("{color}_stained_glass"))));
            assert!(!clear_lid(block(&format!("{color}_stained_glass_pane"))));
        }
        for cover in [
            "stone",
            "dirt",
            "oak_slab[type=top]",
            "packed_ice",
            "blue_ice",
            "glass_pane",
            "barrier",
        ] {
            assert!(!clear_lid(block(cover)), "{cover} not in the supported subset");
        }
        assert!(!clear_lid(BlockState(u16::MAX)));
    }

    #[test]
    fn free_water_above_a_chest_does_not_obstruct_its_lid() {
        for level in 0..=15 {
            let water = BlockState::parse(&format!("water[level={level}]")).unwrap();
            assert!(clear_lid(water), "water level {level}");
        }
        let waterlogged_cover = BlockState::parse("oak_slab[type=top,waterlogged=true]").unwrap();
        assert!(!clear_lid(waterlogged_cover));
    }

    #[test]
    fn all_facings_pair_in_stable_left_right_order_and_keep_water_on_each_half() {
        let l = BlockPos::new(-8, -20, 6);
        for (facing, to_right) in [(North, East), (East, South), (South, West), (West, North)] {
            let r = l.relative(to_right);
            let wet = chest(facing, "single", true);
            let dry = chest(facing, "single", false);
            let left = chest(facing, "left", true);
            let right = chest(facing, "right", false);
            let expected = Some([(l, left), (r, right)]);
            assert_eq!(pair(l, wet, r, dry), expected);
            assert_eq!(pair(r, dry, l, wet), expected);
            assert_eq!(adjacent_half(left), Some(to_right));
            assert_eq!(adjacent_half(right), Some(to_right.opposite()));
            assert_eq!(verify_pair(l, left, r, right), Some([l, r]));
            assert_eq!(verify_pair(r, right, l, left), Some([l, r]));
            assert_eq!(reset_single(left), Some(wet));
            assert_eq!(reset_single(right), Some(dry));
        }
    }

    #[test]
    fn pairing_refuses_other_chests_or_nonadjacent_and_overflowing_positions() {
        let pos = BlockPos::new(0, 0, 0);
        let side = pos.relative(East);
        let single = chest(North, "single", false);
        for other in [
            chest(South, "single", false),
            chest(North, "left", false),
            chest(North, "right", false),
            BlockState::parse("trapped_chest[facing=north,type=single]").unwrap(),
            BlockState::default_of("ender_chest").unwrap(),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert_eq!(pair(pos, single, side, other), None);
        }
        for other_pos in [pos, pos.relative(North), pos.relative(Up), side.relative(East)] {
            assert_eq!(pair(pos, single, other_pos, single), None);
        }
        assert_eq!(
            pair(
                BlockPos::new(i32::MAX, 0, 0),
                single,
                BlockPos::new(i32::MIN, 0, 0),
                single
            ),
            None
        );
    }

    #[test]
    fn verification_requires_reciprocal_halves_not_a_single_or_missing_neighbor() {
        let pos = BlockPos::new(0, 0, 0);
        let l = chest(North, "left", false);
        let r = chest(North, "right", true);
        let side = pos.relative(East);
        for other in [
            BlockState::AIR,
            BlockState(u16::MAX),
            chest(North, "single", false),
            l,
            chest(South, "right", false),
        ] {
            assert_eq!(verify_pair(pos, l, side, other), None);
        }
        assert_eq!(verify_pair(pos, l, pos.relative(West), r), None);
        assert_eq!(adjacent_half(chest(North, "single", true)), None);
        assert_eq!(reset_single(chest(North, "single", true)), None);
        assert_eq!(reset_single(BlockState(u16::MAX)), None);
    }
}
