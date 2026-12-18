//! One known tip of a Nether vine loses its proven vertical support.

use morecore_data::BlockState;
use morecore_types::Direction;

pub(in crate::game) fn known_substrate(support: BlockState) -> bool {
    support.is_valid()
        && matches!(
            support.block().name,
            "netherrack" | "crimson_nylium" | "warped_nylium" | "basalt" | "polished_basalt"
        )
}

/// Directly adding one tip in its growth direction turns the old,
/// independently rooted tip into the corresponding stem/body state.
pub fn extension(
    old_tip: BlockState,
    new_tip: BlockState,
    before_target: Option<BlockState>,
    root: Option<BlockState>,
    out: Direction,
) -> Option<BlockState> {
    if !old_tip.is_valid()
        || !new_tip.is_valid()
        || old_tip.block_id() != new_tip.block_id()
        || !root.is_some_and(known_substrate)
        || !before_target.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    let body = match (old_tip.block().name, out) {
        ("weeping_vines", Direction::Down) => "weeping_vines_plant",
        ("twisting_vines", Direction::Up) => "twisting_vines_plant",
        _ => return None,
    };
    BlockState::default_of(body)
}

/// When a rooted body's only outer tip is directly broken, the remaining
/// body becomes the growing head. Body states do not retain an old age.
pub fn reform_tip(
    old_tip: BlockState,
    body: Option<BlockState>,
    root: Option<BlockState>,
    out: Direction,
    age: u8,
) -> Option<BlockState> {
    let body = body.filter(|s| s.is_valid())?;
    if !old_tip.is_valid() || !root.is_some_and(known_substrate) || age >= 25 {
        return None;
    }
    match (old_tip.block().name, body.block().name, out) {
        ("weeping_vines", "weeping_vines_plant", Direction::Down)
        | ("twisting_vines", "twisting_vines_plant", Direction::Up) => old_tip.with("age", &age.to_string()),
        _ => None,
    }
}

/// Admit only a closed two-cell stem and head on the lost root. An
/// unknown or non-air cell after the tip refuses the whole expansion.
pub fn short_chain_falls(
    root: BlockState,
    body: Option<BlockState>,
    tip: Option<BlockState>,
    beyond: Option<BlockState>,
    out: Direction,
) -> bool {
    if !falls(root, tip, beyond, out) {
        return false;
    }
    body.is_some_and(|s| {
        s.is_valid()
            && matches!(
                (s.block().name, out),
                ("weeping_vines_plant", Direction::Down) | ("twisting_vines_plant", Direction::Up)
            )
    })
}

/// A short chain comprises one or two consecutive bodies, the tip, and
/// a proven air cell beyond it. Return only the number of cells to detach.
pub fn short_chain_len(
    root: BlockState,
    out: Direction,
    mut read: impl FnMut(i32) -> Option<BlockState>,
) -> Option<i32> {
    let first = read(1);
    let second = read(2);
    let third = read(3);
    if short_chain_falls(root, first, second, third, out) {
        return Some(2);
    }
    let body = match out {
        Direction::Down => "weeping_vines_plant",
        Direction::Up => "twisting_vines_plant",
        _ => return None,
    };
    if !first.is_some_and(|s| s.is_valid() && s.block().name == body)
        || !second.is_some_and(|s| s.is_valid() && s.block().name == body)
    {
        return None;
    }
    short_chain_falls(root, second, third, read(4), out).then_some(3)
}

pub fn falls(
    support: BlockState,
    tip: Option<BlockState>,
    beyond: Option<BlockState>,
    out: Direction,
) -> bool {
    if !known_substrate(support) || !beyond.is_some_and(|s| s.is_valid() && s.is_air()) {
        return false;
    }
    tip.is_some_and(|s| {
        s.is_valid()
            && matches!(
                (s.block().name, out),
                ("weeping_vines", Direction::Down) | ("twisting_vines", Direction::Up)
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_nether_vine_root_loss_admits_only_complete_two_or_three_cell_chains() {
        let root = BlockState::parse("netherrack").unwrap();
        let air = Some(BlockState::AIR);
        for (dir, body, tip, wrong) in [
            (
                Direction::Up,
                "twisting_vines_plant",
                "twisting_vines",
                "weeping_vines_plant",
            ),
            (
                Direction::Down,
                "weeping_vines_plant",
                "weeping_vines",
                "twisting_vines_plant",
            ),
        ] {
            let body = BlockState::parse(body);
            let tip = BlockState::parse(tip);
            let wrong = BlockState::parse(wrong);
            let check =
                |cells: [Option<BlockState>; 4]| short_chain_len(root, dir, |i| cells[(i - 1) as usize]);
            assert_eq!(check([body, tip, air, None]), Some(2));
            assert_eq!(check([body, body, tip, air]), Some(3));
            assert_eq!(check([body, body, tip, None]), None);
            assert_eq!(check([body, body, tip, body]), None);
            assert_eq!(check([body, body, body, tip]), None);
            assert_eq!(check([wrong, body, tip, air]), None);
            assert_eq!(check([body, None, tip, air]), None);
        }
    }

    #[test]
    fn exact_nether_basalt_support_applies_to_both_vine_directions() {
        let air = Some(BlockState::AIR);
        for (root, tip, body, dir) in [
            (
                "basalt[axis=x]",
                "weeping_vines",
                "weeping_vines_plant",
                Direction::Down,
            ),
            (
                "polished_basalt[axis=z]",
                "twisting_vines",
                "twisting_vines_plant",
                Direction::Up,
            ),
        ] {
            let root = BlockState::parse(root).unwrap();
            let tip = BlockState::default_of(tip).unwrap();
            let body = BlockState::default_of(body);
            assert!(falls(root, Some(tip), air, dir));
            assert!(short_chain_falls(root, body, Some(tip), air, dir));
            assert_eq!(extension(tip, tip, air, Some(root), dir), body);
            assert_eq!(reform_tip(tip, body, Some(root), dir, 7), tip.with("age", "7"));
            assert!(!falls(root, Some(tip), air, dir.opposite()));
            assert!(!falls(root, Some(tip), None, dir));
        }
    }

    #[test]
    fn only_a_matching_rooted_tip_can_turn_into_the_right_body() {
        let support = BlockState::default_of("netherrack");
        let air = Some(BlockState::AIR);
        for (tip, body, dir) in [
            ("weeping_vines", "weeping_vines_plant", Direction::Down),
            ("twisting_vines", "twisting_vines_plant", Direction::Up),
        ] {
            let tip = BlockState::default_of(tip).unwrap();
            assert_eq!(
                extension(tip, tip, air, support, dir),
                BlockState::default_of(body)
            );
            assert_eq!(extension(tip, tip, air, support, dir.opposite()), None);
            assert_eq!(extension(tip, tip, air, None, dir), None);
            assert_eq!(extension(tip, tip, support, support, dir), None);
            assert_eq!(extension(tip, BlockState::AIR, air, support, dir), None);
        }
    }

    #[test]
    fn direct_outer_tip_break_reforms_only_matching_known_rooted_body() {
        let support = BlockState::default_of("netherrack");
        for (tip, body, dir) in [
            ("weeping_vines", "weeping_vines_plant", Direction::Down),
            ("twisting_vines", "twisting_vines_plant", Direction::Up),
        ] {
            let tip = BlockState::default_of(tip).unwrap();
            let body = BlockState::default_of(body);
            assert_eq!(reform_tip(tip, body, support, dir, 7), tip.with("age", "7"));
            assert_eq!(reform_tip(tip, body, support, dir.opposite(), 0), None);
            assert_eq!(reform_tip(tip, body, None, dir, 0), None);
            assert_eq!(reform_tip(tip, Some(tip), support, dir, 0), None);
            assert_eq!(reform_tip(tip, body, support, dir, 25), None);
        }
    }

    #[test]
    fn short_chain_requires_matching_body_tip_and_known_clear_end() {
        let root = BlockState::default_of("netherrack").unwrap();
        let body = BlockState::default_of("weeping_vines_plant");
        let tip = BlockState::default_of("weeping_vines");
        let air = Some(BlockState::AIR);
        assert!(short_chain_falls(root, body, tip, air, Direction::Down));
        assert!(!short_chain_falls(root, body, tip, tip, Direction::Down));
        assert!(!short_chain_falls(root, body, tip, None, Direction::Down));
        assert!(!short_chain_falls(root, body, tip, air, Direction::Up));
        assert!(!short_chain_falls(
            root,
            BlockState::default_of("twisting_vines_plant"),
            tip,
            air,
            Direction::Down
        ));
        assert!(!short_chain_falls(root, body, None, air, Direction::Down));
    }

    #[test]
    fn exact_tip_direction_substrate_and_clear_extent_are_required() {
        let rack = BlockState::default_of("netherrack").unwrap();
        let weep = BlockState::default_of("weeping_vines");
        let twist = BlockState::default_of("twisting_vines");
        let air = Some(BlockState::AIR);
        assert!(falls(rack, weep, air, Direction::Down));
        assert!(falls(rack, twist, air, Direction::Up));
        assert!(!falls(rack, twist, air, Direction::Down));
        assert!(!falls(rack, weep, air, Direction::East));
        assert!(!falls(rack, weep, None, Direction::Down));
        assert!(!falls(rack, weep, twist, Direction::Down));
        assert!(!falls(
            rack,
            BlockState::default_of("weeping_vines_plant"),
            air,
            Direction::Down
        ));
        assert!(!falls(
            BlockState::default_of("stone").unwrap(),
            twist,
            air,
            Direction::Up
        ));
    }
}
