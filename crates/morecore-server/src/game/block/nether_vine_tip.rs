//! One known tip of a Nether vine loses its proven vertical support.

use morecore_data::BlockState;
use morecore_types::Direction;

pub fn falls(
    support: BlockState,
    tip: Option<BlockState>,
    beyond: Option<BlockState>,
    out: Direction,
) -> bool {
    if !support.is_valid()
        || !matches!(
            support.block().name,
            "netherrack" | "crimson_nylium" | "warped_nylium"
        )
        || !beyond.is_some_and(|s| s.is_valid() && s.is_air())
    {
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
