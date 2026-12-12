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

/// The first horizontal step out from a stone-rooted anchor has distance
/// one and the bottom brace, provided its own cell below is known air.
pub fn cantilever(
    new: BlockState,
    anchor: Option<BlockState>,
    root: Option<BlockState>,
    below: Option<BlockState>,
) -> Option<BlockState> {
    let anchor = anchor?;
    if !dry_scaffold(new)
        || !dry_scaffold(anchor)
        || anchor.get("bottom") != Some("false")
        || anchor.get("distance") != Some("0")
        || !root.is_some_and(stone)
        || !below.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    new.with("distance", "1")?.with("bottom", "true")
}

/// Neighbor updates ground a dry scaffold one tick after a known stone
/// arrives immediately below it. The caller rechecks both exact cells.
pub const GROUNDING_TICKS: u64 = 1;

pub fn grounded(scaffold: BlockState, floor: Option<BlockState>) -> Option<BlockState> {
    if !dry_scaffold(scaffold) || !floor.is_some_and(stone) {
        return None;
    }
    let next = scaffold.with("distance", "0")?.with("bottom", "false")?;
    (next != scaffold).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newly_grounded_scaffold_loses_its_brace_but_unchanged_or_wet_do_not_transition() {
        let arm = BlockState::parse("scaffolding[bottom=true,distance=1,waterlogged=false]").unwrap();
        let base = BlockState::parse("scaffolding[bottom=false,distance=0,waterlogged=false]").unwrap();
        let stone = BlockState::default_of("stone");
        assert_eq!(grounded(arm, stone), Some(base));
        assert_eq!(grounded(base, stone), None);
        assert_eq!(grounded(arm, None), None);
        assert_eq!(grounded(arm, Some(BlockState::AIR)), None);
        assert_eq!(grounded(arm.with("waterlogged", "true").unwrap(), stone), None);
    }

    #[test]
    fn one_braced_horizontal_step_needs_a_grounded_anchor_and_open_below() {
        let new = BlockState::parse("scaffolding[bottom=false,distance=7,waterlogged=false]").unwrap();
        let anchor = new.with("distance", "0");
        let stone = BlockState::default_of("stone");
        let air = Some(BlockState::AIR);
        assert_eq!(
            cantilever(new, anchor, stone, air),
            BlockState::parse("scaffolding[bottom=true,distance=1,waterlogged=false]")
        );
        assert_eq!(cantilever(new, Some(new), stone, air), None);
        assert_eq!(cantilever(new, anchor, None, air), None);
        assert_eq!(cantilever(new, anchor, stone, None), None);
        assert_eq!(cantilever(new, anchor, stone, stone), None);
        assert_eq!(
            cantilever(new.with("waterlogged", "true").unwrap(), anchor, stone, air),
            None
        );
    }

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
