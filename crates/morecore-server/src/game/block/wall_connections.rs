//! Loaded-neighbor shapes for a conservative subset of masonry walls.
//! Perpendicular fence gates and pane/bar faces connect. Of the partial
//! caps, only the explicitly known slab underside shapes are recognized.

use morecore_data::{BlockState, block_has_tag};
use morecore_types::Direction;

use super::pane_connections::is_pane_or_bars;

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

fn full_cube(state: BlockState) -> bool {
    block_has_tag(state.block_id(), "planks")
        || matches!(
            state.block().name,
            "stone" | "cobblestone" | "granite" | "diorite" | "andesite" | "grass_block" | "dirt" | "bedrock"
        )
}

/// A full lower-face slice covers every wall arm test; an empty slice
/// covers none. A slab's mirrored half is not the relevant face here.
fn full_underside(above: BlockState) -> Option<bool> {
    if !above.is_valid() {
        return None;
    }
    let name = above.block().name;
    if full_cube(above) {
        Some(true)
    } else if above.is_air() {
        Some(false)
    } else if name.ends_with("_slab") {
        match above.get("type") {
            Some("bottom" | "double") => Some(true),
            Some("top") => Some(false),
            _ => None,
        }
    } else {
        None
    }
}

/// Neighbors are North, East, South, West. Unknown neighbors or cap geometry
/// preserve the whole tuple: the shared post depends on all four arms.
pub(in crate::game) fn connected_wall(
    mut state: BlockState,
    neighbors: [Option<BlockState>; 4],
    above: Option<BlockState>,
) -> Option<BlockState> {
    if !state.is_valid() || !block_has_tag(state.block_id(), "walls") {
        return None;
    }
    let Some(capped) = above.and_then(full_underside) else {
        return Some(state);
    };
    let mut arms = [false; 4];
    for ((arm, side), neighbor) in arms.iter_mut().zip(SIDES).zip(neighbors) {
        let Some(neighbor) = neighbor.filter(|block| block.is_valid()) else {
            return Some(state);
        };
        *arm = block_has_tag(neighbor.block_id(), "walls")
            || is_pane_or_bars(neighbor)
            || full_cube(neighbor)
            || fence_gate_axis(neighbor).is_some_and(|axis| side.axis() != axis);
    }
    // Vanilla raises a post for no arms or an asymmetric outline.
    // Symmetric tall pairs suppress it; symmetric low arms above an empty
    // slice (which cannot override the post) do too.
    let [north, east, south, west] = arms;
    let raise_post = !(north || east || south || west) || north != south || east != west;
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
    let post = if raise_post { "true" } else { "false" };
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
    fn slab_underside_raises_only_arms_on_a_straight_wall_without_draining() {
        let initial = block("mossy_stone_brick_wall")
            .with("waterlogged", "true")
            .unwrap();
        let beside = [Some(initial), AIR, Some(block("oak_planks")), AIR];
        for (cap, arm) in [
            ("bedrock", "tall"),
            ("oak_slab[type=bottom]", "tall"),
            ("oak_slab[type=double]", "tall"),
            ("oak_slab[type=top]", "low"),
            ("cave_air", "low"),
        ] {
            let above = Some(BlockState::parse(cap).unwrap());
            let shaped = connected_wall(initial, beside, above).unwrap();
            assert_eq!(shape(shaped), [arm, "none", arm, "none", "false"], "{cap}");
            assert_eq!(shaped.get("waterlogged"), Some("true"));
            assert_eq!(shaped.block_id(), initial.block_id());
        }
    }

    #[test]
    fn registered_planks_connect_wall_arms_and_cover_their_underside() {
        let wall = block("cobblestone_wall").with("waterlogged", "true").unwrap();
        let other_wall = Some(block("brick_wall"));
        for name in [
            "oak_planks",
            "spruce_planks",
            "birch_planks",
            "jungle_planks",
            "acacia_planks",
            "dark_oak_planks",
            "crimson_planks",
            "warped_planks",
            "mangrove_planks",
            "cherry_planks",
            "bamboo_planks",
            "pale_oak_planks",
        ] {
            let planks = Some(block(name));
            let neighbors = [AIR, planks, AIR, other_wall];
            let flat = connected_wall(wall, neighbors, AIR).unwrap();
            assert_eq!(shape(flat), ["none", "low", "none", "low", "false"], "{name}");
            let capped = connected_wall(flat, neighbors, planks).unwrap();
            assert_eq!(shape(capped), ["none", "tall", "none", "tall", "false"], "{name}");
            assert_eq!(capped.get("waterlogged"), Some("true"));
            assert_eq!(connected_wall(capped, neighbors, AIR), Some(flat));
        }

        let slab = Some(BlockState::parse("bamboo_slab[type=top]").unwrap());
        let slab_beside = connected_wall(wall, [AIR, slab, AIR, other_wall], AIR).unwrap();
        assert_eq!(shape(slab_beside), ["none", "none", "none", "low", "true"]);
    }

    #[test]
    fn symmetric_cross_does_not_get_a_post_but_an_asymmetric_corner_does() {
        let wall = block("cobblestone_wall");
        for (above, arm) in [(AIR, "low"), (Some(block("stone")), "tall")] {
            let cross = connected_wall(wall, [Some(wall); 4], above).unwrap();
            assert_eq!(shape(cross), [arm, arm, arm, arm, "false"]);
            let corner = connected_wall(wall, [AIR, Some(wall), Some(wall), AIR], above).unwrap();
            assert_eq!(shape(corner), ["none", arm, arm, "none", "true"]);
        }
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
        for above in [None, Some(block("oak_stairs")), Some(BlockState(u16::MAX))] {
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
