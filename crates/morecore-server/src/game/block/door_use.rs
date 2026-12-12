//! Pure two-block edits for supported hand-operated wooden and copper doors.
//! The caller supplies an authoritative clicked state and a read-only loaded-block
//! lookup, and must preflight and apply both edits atomically.

use morecore_data::{BlockState, block_has_tag};
use morecore_types::BlockPos;

pub(in crate::game) fn toggle_door(
    clicked: BlockPos,
    state: BlockState,
    mut get: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<[(BlockPos, BlockState); 2]> {
    if !state.is_valid()
        || !(block_has_tag(state.block_id(), "wooden_doors")
            || matches!(
                state.block().name,
                "copper_door"
                    | "exposed_copper_door"
                    | "weathered_copper_door"
                    | "oxidized_copper_door"
                    | "waxed_copper_door"
                    | "waxed_exposed_copper_door"
                    | "waxed_weathered_copper_door"
                    | "waxed_oxidized_copper_door"
            ))
    {
        return None;
    }
    let lower = match state.get("half")? {
        "lower" => true,
        "upper" => false,
        _ => return None,
    };
    let other = BlockPos::new(
        clicked.x,
        clicked.y.checked_add(if lower { 1 } else { -1 })?,
        clicked.z,
    );
    let other_half = if lower { "upper" } else { "lower" };
    // Comparing the encoded state after changing only its half checks every other
    // canonical property together (block ID, facing, hinge, power and open).
    let expected = state.with("half", other_half)?;
    if get(other)? != expected {
        return None;
    }
    let open = match state.get("open")? {
        "true" => "false",
        "false" => "true",
        _ => return None,
    };
    let a = (clicked, state.with("open", open)?);
    let b = (other, expected.with("open", open)?);
    Some(if lower { [a, b] } else { [b, a] })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOWER: BlockPos = BlockPos::new(0, 64, -16);
    const UPPER: BlockPos = BlockPos::new(0, 65, -16);

    fn door(name: &str) -> BlockState {
        BlockState::parse(&format!(
            "{name}[half=lower,facing=west,hinge=right,powered=true,open=true]"
        ))
        .unwrap()
    }

    #[test]
    fn both_halves_click_and_toggle_only_open_for_supported_doors() {
        for name in [
            "oak_door",
            "spruce_door",
            "birch_door",
            "jungle_door",
            "acacia_door",
            "dark_oak_door",
            "crimson_door",
            "warped_door",
            "mangrove_door",
            "bamboo_door",
            "cherry_door",
            "pale_oak_door",
            "copper_door",
            "exposed_copper_door",
            "weathered_copper_door",
            "oxidized_copper_door",
            "waxed_copper_door",
            "waxed_exposed_copper_door",
            "waxed_weathered_copper_door",
            "waxed_oxidized_copper_door",
        ] {
            let lower = door(name);
            let upper = lower.with("half", "upper").unwrap();
            let closed_lower = lower.with("open", "false").unwrap();
            let closed_upper = upper.with("open", "false").unwrap();
            let closed = Some([(LOWER, closed_lower), (UPPER, closed_upper)]);
            assert_eq!(
                toggle_door(LOWER, lower, |p| (p == UPPER).then_some(upper)),
                closed
            );
            assert_eq!(
                toggle_door(UPPER, upper, |p| (p == LOWER).then_some(lower)),
                closed
            );
            assert_eq!(
                toggle_door(UPPER, closed_upper, |p| (p == LOWER).then_some(closed_lower)),
                Some([(LOWER, lower), (UPPER, upper)])
            );
        }
    }

    #[test]
    fn unsupported_malformed_missing_and_y_overflow_are_not_edits() {
        let lower = door("oak_door");
        let upper = lower.with("half", "upper").unwrap();
        for other in [
            None,
            Some(BlockState(u16::MAX)),
            Some(lower),
            door("spruce_door").with("half", "upper"),
            upper.with("facing", "east"),
            upper.with("hinge", "left"),
            upper.with("open", "false"),
            upper.with("powered", "false"),
        ] {
            assert_eq!(toggle_door(LOWER, lower, |_| other), None);
        }
        for state in [door("iron_door"), BlockState::AIR, BlockState(u16::MAX)] {
            assert_eq!(toggle_door(LOWER, state, |_| panic!("unexpected lookup")), None);
        }
        for (height, state) in [(i32::MAX, lower), (i32::MIN, upper)] {
            assert_eq!(
                toggle_door(BlockPos::new(0, height, 0), state, |_| panic!(
                    "unexpected lookup"
                )),
                None
            );
        }
    }
}
