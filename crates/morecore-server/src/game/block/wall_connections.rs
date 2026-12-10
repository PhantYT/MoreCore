//! Loaded-neighbor shapes for a conservative subset of masonry walls.
//! Partial caps, cross-family connections and exact collision are outside this model.

use morecore_data::BlockState;

fn masonry(name: &str) -> bool {
    matches!(
        name,
        "cobblestone_wall" | "mossy_cobblestone_wall" | "stone_brick_wall" | "mossy_stone_brick_wall"
    )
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
    if !state.is_valid() || !masonry(state.block().name) {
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
    for (arm, neighbor) in arms.iter_mut().zip(neighbors) {
        let Some(neighbor) = neighbor.filter(|block| block.is_valid()) else {
            return Some(state);
        };
        let name = neighbor.block().name;
        *arm = masonry(name) || full_cube(name);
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
    fn uncertain_shapes_are_unchanged_and_recognized_cross_types_do_not_connect() {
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
            Some(block("oak_fence_gate")),
            Some(block("brick_wall")),
            Some(block("glass")),
        ];
        assert_eq!(
            shape(connected_wall(initial, cross, AIR).unwrap()),
            ["none", "none", "none", "none", "true"]
        );
        assert_eq!(connected_wall(block("brick_wall"), [AIR; 4], AIR), None);
        assert_eq!(connected_wall(BlockState(u16::MAX), [AIR; 4], AIR), None);
    }
}
