//! One known upward bubble cell, without a column propagator or player force.

use morecore_data::BlockState;

use super::concrete_contact::free_source;

pub const SOUL_DELAY_TICKS: u64 = 20;

fn known_soul_sand(support: Option<BlockState>) -> bool {
    support.is_some_and(|s| s.is_valid() && s.block().name == "soul_sand")
}

fn open(top: Option<BlockState>) -> bool {
    top.is_some_and(|s| s.is_valid() && s.is_air())
}

pub fn create(
    support: Option<BlockState>,
    source: Option<BlockState>,
    top: Option<BlockState>,
) -> Option<BlockState> {
    if !known_soul_sand(support) || !source.is_some_and(|s| s.is_valid() && free_source(s)) || !open(top) {
        return None;
    }
    BlockState::default_of("bubble_column")?.with("drag", "false")
}

pub fn restore_source(
    old_support: Option<BlockState>,
    bubble: Option<BlockState>,
    top: Option<BlockState>,
) -> Option<BlockState> {
    if !known_soul_sand(old_support)
        || !bubble.is_some_and(|s| {
            s.is_valid() && s.block().name == "bubble_column" && s.get("drag") == Some("false")
        })
        || !open(top)
    {
        return None;
    }
    BlockState::default_of("water").filter(|&s| free_source(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_free_source_over_soul_sand_sets_only_upward_bubble_state() {
        let water = BlockState::parse("water[level=0]");
        let flowing = BlockState::parse("water[level=3]");
        let soul = BlockState::default_of("soul_sand");
        let magma = BlockState::default_of("magma_block");
        let bubble = BlockState::parse("bubble_column[drag=false]");
        let descending = BlockState::parse("bubble_column[drag=true]");
        let air = Some(BlockState::AIR);
        assert_eq!(create(soul, water, air), bubble);
        assert_eq!(restore_source(soul, bubble, air), water);
        for triple in [
            (magma, water, air),
            (soul, flowing, air),
            (soul, water, water),
            (soul, water, None),
            (None, water, air),
        ] {
            assert_eq!(create(triple.0, triple.1, triple.2), None);
        }
        assert_eq!(restore_source(soul, descending, air), None);
        assert_eq!(restore_source(soul, bubble, bubble), None);
        assert_eq!(restore_source(None, bubble, air), None);
    }
}
