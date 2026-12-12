//! Loaded-neighbor shapes for a conservative subset of masonry walls.
//! Perpendicular fence gates and pane/bar faces connect; partial caps and
//! exact collision are outside this model.

use morecore_data::{BlockState, block_has_tag};
use morecore_types::Direction;

use super::pane_connections::is_pane_or_iron_bars;

const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

fn fence_gate_axis(state: BlockState) -> Option<&'static str> {
    if !state.is_valid() || !state.block().name.ends_with("_fence_gate") {
        return None;
    }
    match state.get("facing") {
        Some("north" | "south") => Some("z"),
        Some("east" | "west") => Some("x"),
        _ => None,
    }
}

/// Vanilla lowers a fence gate if a wall sits at either hinge, not in
/// front of the opening. Unknown backing cannot clear an existing flag.
pub(in crate::game) fn connected_gate(
    gate: BlockState,
    neighbors: [Option<BlockState>; 4],
) -> Option<BlockState> {
    let axis = fence_gate_axis(gate)?;
    let mut known = true;
    for (side, neighbor) in SIDES.into_iter().zip(neighbors) {
        if side.axis() == axis {
            continue;
        }
        let Some(neighbor) = neighbor.filter(|state| state.is_valid()) else {
            known = false;
            continue;
        };
        if block_has_tag(neighbor.block_id(), "walls") {
            return gate.with("in_wall", "true");
        }
    }
    if known {
        gate.with("in_wall", "false")
    } else {
        Some(gate)
    }
}

fn full_cube(name: &str) -> bool {
    matches!(
        name,
        "stone"
            | "cobblestone"
            | "granite"
            | "diorite"
            | "andesite"
            | "grass_block"
            | "dirt"
            | "bedrock"
            | "oak_planks"
            | "spruce_planks"
            | "birch_planks"
            | "jungle_planks"
            | "acacia_planks"
            | "dark_oak_planks"
    )
}

/// Neighbors are North, East, South, West. If any observation is unknown, or
/// the cap isn't recognized as air or a full cube, keep the full shape tuple:
/// the shared post depends on all four arms. Retain all other properties.
pub(in crate::game) fn connected_wall(
    mut state: BlockState,
    neighbors: [Option<BlockState>; 4],
    above: Option<BlockState>,
) -> Option<BlockState> {
    if !state.is_valid() || !block_has_tag(state.block_id(), "walls") {
        return None;
    }
    let Some(above) = above.filter(|block| block.is_valid()) else {
        return Some(state);
    };
    let capped = full_cube(above.block().name);
    if !capped && !above.is_air() {
        return Some(state);
    }
    let mut arms = [false; 4];
    for ((arm, side), neighbor) in arms.iter_mut().zip(SIDES).zip(neighbors) {
        let Some(neighbor) = neighbor.filter(|block| block.is_valid()) else {
            return Some(state);
        };
        let name = neighbor.block().name;
        *arm = block_has_tag(neighbor.block_id(), "walls")
            || is_pane_or_iron_bars(name)
            || full_cube(name)
            || fence_gate_axis(neighbor).is_some_and(|axis| side.axis() != axis);
    }
    let straight = matches!(arms, [true, false, true, false] | [false, true, false, true]);
    for (side, connected) in ["north", "east", "south", "west"].into_iter().zip(arms) {
        let value = match (connected, capped) {
            (false, _) => "none",
            (true, false) => "low",
            (true, true) => "tall",
        };
        if state.get(side) != Some(value) {
            state = state.with(side, value)?;
        }
    }
    let post = if capped || !straight { "true" } else { "false" };
    if state.get("up") != Some(post) {
        state = state.with("up", post)?;
    }
    Some(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::default_of(name).unwrap()
    }

    fn shape(state: BlockState) -> [&'static str; 5] {
        ["north", "east", "south", "west", "up"].map(|prop| state.get(prop).unwrap())
    }

    const AIR: Option<BlockState> = Some(BlockState::AIR);

    #[test]
    fn isolated_straight_and_corner_posts_depend_on_exact_arms() {
        let initial = block("cobblestone_wall");
        let mossy = Some(block("mossy_cobblestone_wall"));
        let brick = Some(block("stone_brick_wall"));
        let stone = Some(block("stone"));
        for (neighbors, expected) in [
            ([AIR; 4], ["none", "none", "none", "none", "true"]),
            ([mossy, AIR, brick, AIR], ["low", "none", "low", "none", "false"]),
            ([AIR, brick, AIR, stone], ["none", "low", "none", "low", "false"]),
            ([mossy, stone, AIR, AIR], ["low", "low", "none", "none", "true"]),
            ([mossy, stone, brick, AIR], ["low", "low", "low", "none", "true"]),
        ] {
            assert_eq!(shape(connected_wall(initial, neighbors, AIR).unwrap()), expected);
        }
    }

    #[test]
    fn cap_raises_arms_and_post_and_removal_restores_straight_arms_without_draining() {
        let initial = block("mossy_stone_brick_wall")
            .with("waterlogged", "true")
            .unwrap();
        let beside = [Some(initial), AIR, Some(block("oak_planks")), AIR];
        let raised = connected_wall(initial, beside, Some(block("bedrock"))).unwrap();
        assert_eq!(shape(raised), ["tall", "none", "tall", "none", "true"]);
        let lowered = connected_wall(raised, beside, Some(block("cave_air"))).unwrap();
        assert_eq!(shape(lowered), ["low", "none", "low", "none", "false"]);
        assert_eq!(lowered.get("waterlogged"), Some("true"));
        assert_eq!(lowered.block_id(), initial.block_id());
    }

    #[test]
    fn lower_gate_and_join_masonry_only_across_gate_facing_axis() {
        let wall_state = block("cobblestone_wall");
        let wall = Some(wall_state);
        let mismatched_wall = Some(block("brick_wall"));
        let gate = BlockState::parse("oak_fence_gate[facing=north,open=true,powered=true]").unwrap();
        let lower_east = connected_gate(gate, [AIR, wall, AIR, None]).unwrap();
        let lower_west = connected_gate(gate, [AIR, None, AIR, mismatched_wall]).unwrap();
        for lowered in [lower_east, lower_west] {
            assert_eq!(lowered.get("in_wall"), Some("true"));
            for prop in ["facing", "open", "powered"] {
                assert_eq!(lowered.get(prop), gate.get(prop));
            }
        }
        assert_eq!(connected_gate(gate, [wall, AIR, wall, AIR]), Some(gate));
        assert_eq!(
            connected_gate(lower_east, [None, AIR, None, None]),
            Some(lower_east)
        );
        assert_eq!(connected_gate(lower_east, [None, AIR, None, AIR]), Some(gate));
        let turn = gate.with("facing", "east").unwrap();
        assert_eq!(
            connected_gate(turn, [wall, AIR, AIR, AIR])
                .unwrap()
                .get("in_wall"),
            Some("true")
        );
        let shape = connected_wall(wall_state, [Some(turn), Some(gate), AIR, AIR], AIR).unwrap();
        assert_eq!(shape.get("north"), Some("low"));
        assert_eq!(shape.get("east"), Some("low"));
        let axial = connected_wall(wall_state, [Some(gate), Some(turn), AIR, AIR], AIR).unwrap();
        assert_eq!(axial.get("north"), Some("none"));
        assert_eq!(axial.get("east"), Some("none"));
        assert_eq!(connected_gate(wall_state, [AIR; 4]), None);
    }

    #[test]
    fn uncertain_shapes_unchanged_and_known_mixed_neighbors_connect() {
        let initial = BlockState::parse("cobblestone_wall[north=tall,east=low,up=false]").unwrap();
        for above in [None, Some(block("stone_slab")), Some(BlockState(u16::MAX))] {
            assert_eq!(connected_wall(initial, [AIR; 4], above), Some(initial));
        }
        for unavailable in [None, Some(BlockState(u16::MAX))] {
            assert_eq!(
                connected_wall(initial, [AIR, unavailable, AIR, AIR], AIR),
                Some(initial)
            );
        }
        let cross = [
            Some(block("iron_bars")),
            Some(BlockState::parse("oak_fence_gate[facing=east]").unwrap()),
            Some(block("brick_wall")),
            Some(block("glass")),
        ];
        assert_eq!(
            shape(connected_wall(initial, cross, AIR).unwrap()),
            ["low", "none", "low", "none", "false"]
        );
        let brick = block("brick_wall");
        let with_panes = connected_wall(
            brick,
            [
                AIR,
                Some(block("glass_pane")),
                AIR,
                Some(block("blue_stained_glass_pane")),
            ],
            AIR,
        )
        .unwrap();
        assert_eq!(shape(with_panes), ["none", "low", "none", "low", "false"]);
        assert_eq!(with_panes.block_id(), brick.block_id());
        assert_eq!(connected_wall(BlockState(u16::MAX), [AIR; 4], AIR), None);
    }
}
