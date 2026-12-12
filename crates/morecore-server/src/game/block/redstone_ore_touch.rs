//! The authoritative lit state for an empty-hand touch on ordinary redstone ore.

use morecore_data::BlockState;

pub fn lit(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || !matches!(state.block().name, "redstone_ore" | "deepslate_redstone_ore") {
        return None;
    }
    state.with("lit", "true")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_preserves_ore_family_and_returns_exact_lit_state() {
        for ore in ["redstone_ore", "deepslate_redstone_ore"] {
            let dark = BlockState::parse(&format!("{ore}[lit=false]")).unwrap();
            let bright = BlockState::parse(&format!("{ore}[lit=true]")).unwrap();
            assert_eq!(lit(dark), Some(bright));
            assert_eq!(lit(bright), Some(bright));
        }
        assert_eq!(lit(BlockState::default_of("redstone_block").unwrap()), None);
        assert_eq!(lit(BlockState::AIR), None);
        assert_eq!(lit(BlockState(u16::MAX)), None);
    }
}
