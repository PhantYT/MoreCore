//! One ordinary hoe-tilling operation; the caller checks the held item, game
//! mode, permissions, loaded observations and whether the edit can commit.

use morecore_data::BlockState;
use morecore_types::Direction;

/// The clicked face may be up or horizontal, but not down. The block above
/// must be observed air, not simply replaceable. Coarse dirt has an extra
/// ordinary-dirt step; rooted dirt and its item drop are outside this subset.
pub(in crate::game) fn till(
    state: BlockState,
    above: Option<BlockState>,
    face: Direction,
) -> Option<BlockState> {
    if face == Direction::Down || !state.is_valid() || !above.is_some_and(|s| s.is_valid() && s.is_air()) {
        return None;
    }
    match state.block().name {
        "dirt" | "grass_block" | "dirt_path" => BlockState::default_of("farmland")?.with("moisture", "0"),
        "coarse_dirt" => BlockState::default_of("dirt"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn supported_substrates_are_dry_and_coarse_dirt_needs_two_uses() {
        for face in [Up, North, South, East, West] {
            for ordinary in ["dirt", "grass_block", "dirt_path"] {
                assert_eq!(
                    till(block(ordinary), Some(BlockState::AIR), face),
                    Some(block("farmland[moisture=0]"))
                );
            }
            let dirt = till(block("coarse_dirt"), Some(BlockState::AIR), face);
            assert_eq!(dirt, Some(block("dirt")));
            assert_eq!(
                till(dirt.unwrap(), Some(BlockState::AIR), face),
                Some(block("farmland[moisture=0]"))
            );
        }
    }

    #[test]
    fn requires_known_air_and_rejects_bottom_face_and_unsupported_types() {
        let ordinary = block("dirt");
        assert_eq!(till(ordinary, Some(BlockState::AIR), Down), None);
        for above in [
            None,
            Some(BlockState(u16::MAX)),
            Some(block("stone")),
            Some(block("short_grass")),
            Some(block("water")),
        ] {
            assert_eq!(till(ordinary, above, Up), None);
            assert_eq!(till(block("coarse_dirt"), above, East), None);
        }
        for state in [
            block("rooted_dirt"),
            block("warped_nylium"),
            block("podzol"),
            block("mud"),
            block("farmland[moisture=7]"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(till(state, Some(BlockState::AIR), Up), None);
        }
    }
}
