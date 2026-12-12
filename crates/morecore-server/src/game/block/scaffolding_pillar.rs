//! A small placement-only slice of scaffolding's known vertical support distance.

use morecore_data::BlockState;

fn stone(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "stone"
}

fn dry_scaffold(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "scaffolding" && state.get("waterlogged") == Some("false")
}

pub fn stable(
    new: BlockState,
    immediate: Option<BlockState>,
    second: impl FnOnce() -> Option<BlockState>,
) -> Option<BlockState> {
    if !dry_scaffold(new) {
        return None;
    }
    let below = immediate?;
    if stone(below)
        || (dry_scaffold(below)
            && below.get("distance") == Some("0")
            && below.get("bottom") == Some("false")
            && second().is_some_and(stone))
    {
        new.with("distance", "0")?.with("bottom", "false")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_stone_and_one_proved_vertical_neighbor_are_the_only_admitted_base() {
        let stone = BlockState::default_of("stone");
        let generic = BlockState::parse("scaffolding[bottom=false,distance=7,waterlogged=false]").unwrap();
        let correct = generic.with("distance", "0").unwrap();
        assert_eq!(
            stable(generic, stone, || panic!("stone does not need a second probe")),
            Some(correct)
        );
        assert_eq!(stable(generic, Some(correct), || stone), Some(correct));
        assert_eq!(stable(generic, Some(correct), || None), None);
        assert_eq!(stable(generic, Some(generic), || stone), None);
        let wet = generic.with("waterlogged", "true").unwrap();
        assert_eq!(stable(wet, stone, || None), None);
        assert_eq!(stable(BlockState::AIR, stone, || None), None);
    }
}
