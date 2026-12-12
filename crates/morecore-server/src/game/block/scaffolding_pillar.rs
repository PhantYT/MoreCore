//! A small placement-only slice of scaffolding's known vertical support distance.

use morecore_data::BlockState;
use morecore_types::Direction;

fn stone(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "stone"
}

// Keep this placement-only addition separate from the stone-only
// cantilever and scheduled grounding contracts.
fn pillar_floor(state: BlockState) -> bool {
    stone(state)
        || (state.is_valid()
            && state.block().name == "stone_slab"
            && state.get("waterlogged") == Some("false")
            && matches!(state.get("type"), Some("top" | "double")))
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
    if pillar_floor(below)
        || (dry_scaffold(below)
            && below.get("distance") == Some("0")
            && below.get("bottom") == Some("false")
            && second().is_some_and(pillar_floor))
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

/// A single rise over a one-step arm inherits distance one but not the
/// bottom brace. Require its original stone-rooted neighbor to be loaded now.
pub fn above_braced_arm(
    new: BlockState,
    arm: Option<BlockState>,
    mut adjacent: impl FnMut(Direction) -> Option<(BlockState, BlockState)>,
) -> Option<BlockState> {
    let arm = arm?;
    if !dry_scaffold(new)
        || !dry_scaffold(arm)
        || arm.get("distance") != Some("1")
        || arm.get("bottom") != Some("true")
    {
        return None;
    }
    for side in Direction::ALL.into_iter().filter(|side| side.is_horizontal()) {
        if let Some((anchor, root)) = adjacent(side)
            && dry_scaffold(anchor)
            && anchor.get("distance") == Some("0")
            && anchor.get("bottom") == Some("false")
            && stone(root)
        {
            return new.with("distance", "1")?.with("bottom", "false");
        }
    }
    None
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
    fn exact_dry_upper_slab_face_grounds_direct_and_one_proved_vertical_placement() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        let new = read("scaffolding[bottom=false,distance=7,waterlogged=false]");
        let correct = new.with("distance", "0").unwrap();
        for half in ["top", "double", "bottom"] {
            let slab = read(&format!("stone_slab[type={half},waterlogged=false]"));
            let want = (half != "bottom").then_some(correct);
            assert_eq!(stable(new, Some(slab), || None), want);
            assert_eq!(stable(new, Some(correct), || Some(slab)), want);
            assert_eq!(grounded(new, Some(slab)), None);
        }
        let wet = read("stone_slab[type=top,waterlogged=true]");
        assert_eq!(stable(new, Some(wet), || None), None);
        assert_eq!(stable(new, Some(correct), || Some(wet)), None);
    }

    #[test]
    fn one_rise_over_a_proved_arm_inherits_distance_but_not_its_bottom_brace() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let new = block("scaffolding[distance=7,bottom=false,waterlogged=false]");
        let arm = block("scaffolding[distance=1,bottom=true,waterlogged=false]");
        let base = block("scaffolding[distance=0,bottom=false,waterlogged=false]");
        let stone = block("stone");
        let anchor = |side| (side == Direction::North).then_some((base, stone));
        assert_eq!(
            above_braced_arm(new, Some(arm), anchor),
            arm.with("bottom", "false")
        );
        assert_eq!(above_braced_arm(new, Some(arm), |_| None), None);
        assert_eq!(
            above_braced_arm(new, Some(arm), |_| Some((base, BlockState::AIR))),
            None
        );
        assert_eq!(above_braced_arm(new, Some(arm), |_| Some((arm, stone))), None);
        assert_eq!(above_braced_arm(new, arm.with("bottom", "false"), anchor), None);
        assert_eq!(
            above_braced_arm(new, arm.with("waterlogged", "true"), anchor),
            None
        );
    }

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
