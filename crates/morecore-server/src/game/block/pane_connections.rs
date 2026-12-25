//! Bounded horizontal connections for panes and bars, including the copper family,
//! and known wall neighbors. Unknown solid geometry remains outside this slice.

use morecore_data::{BlockState, block_has_tag};

pub(in crate::game) fn is_pane_or_bars(state: BlockState) -> bool {
    if !state.is_valid() {
        return false;
    }
    let name = state.block().name;
    name == "glass_pane"
        || name.ends_with("_stained_glass_pane")
        || (name.ends_with("_bars") && block_has_tag(state.block_id(), "bars"))
}

fn ordinary_full_block(name: &str) -> bool {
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
            | "glass"
            | "tinted_glass"
    ) || name.ends_with("_stained_glass")
}

fn connection(neighbor: BlockState, slab_faces: bool) -> Option<bool> {
    let name = neighbor.block().name;
    if is_pane_or_bars(neighbor)
        || block_has_tag(neighbor.block_id(), "walls")
        || block_has_tag(neighbor.block_id(), "planks")
        || ordinary_full_block(name)
    {
        return Some(true);
    }
    if block_has_tag(neighbor.block_id(), "slabs") {
        // Single slabs never have a full side. Double slabs remain opt-in.
        return Some(
            slab_faces
                && neighbor.get("type") == Some("double")
                && neighbor.get("waterlogged") == Some("false"),
        );
    }
    if neighbor.is_air()
        || matches!(name, "barrier" | "water" | "lava")
        || block_has_tag(neighbor.block_id(), "leaves")
        || block_has_tag(neighbor.block_id(), "fences")
    {
        return Some(false);
    }
    None
}

/// Neighbors must be supplied in North, East, South, West order. An unknown
/// neighbor leaves the existing side unchanged. No other properties are written.
pub(in crate::game) fn connected_pane(
    mut state: BlockState,
    neighbors: [Option<BlockState>; 4],
    slab_faces: bool,
) -> Option<BlockState> {
    if !is_pane_or_bars(state) {
        return None;
    }
    for (side, neighbor) in ["north", "east", "south", "west"].into_iter().zip(neighbors) {
        let Some(connect) = neighbor
            .filter(|neighbor| neighbor.is_valid())
            .and_then(|state| connection(state, slab_faces))
        else {
            continue;
        };
        let value = if connect { "true" } else { "false" };
        if state.get(side) != Some(value) {
            state = state.with(side, value)?;
        }
    }
    Some(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::default_of(name).unwrap()
    }

    fn legacy(state: BlockState, neighbors: [Option<BlockState>; 4]) -> Option<BlockState> {
        connected_pane(state, neighbors, false)
    }

    fn connections(state: BlockState) -> [bool; 4] {
        ["north", "east", "south", "west"].map(|side| state.get(side).unwrap() == "true")
    }

    #[test]
    fn plain_and_all_stained_colors_share_the_pane_group() {
        for color in [
            "white",
            "orange",
            "magenta",
            "light_blue",
            "yellow",
            "lime",
            "pink",
            "gray",
            "light_gray",
            "cyan",
            "purple",
            "blue",
            "brown",
            "green",
            "red",
            "black",
        ] {
            let plain = block("glass_pane");
            let neighbor = block(&format!("{color}_stained_glass_pane"));
            let connected = legacy(plain, [Some(neighbor), None, None, None]).unwrap();
            assert!(connections(connected)[0]);
            let connected = legacy(neighbor, [None, Some(plain), None, None]).unwrap();
            assert!(connections(connected)[1]);
        }
    }

    #[test]
    fn edits_exact_sides_and_preserves_water_and_unknown_neighbor_bits() {
        let initial = BlockState::parse(
            "blue_stained_glass_pane[north=false,east=true,south=true,west=true,waterlogged=true]",
        )
        .unwrap();
        let connected = legacy(
            initial,
            [
                Some(block("andesite")),
                Some(BlockState::AIR),
                None,
                Some(BlockState(u16::MAX)),
            ],
        )
        .unwrap();
        assert_eq!(connections(connected), [true, false, true, true]);
        assert_eq!(connected.get("waterlogged"), Some("true"));
        assert_eq!(connected.block_id(), initial.block_id());
    }

    #[test]
    fn known_planks_connect_but_unmodeled_geometry_does_not_clear_other_arms() {
        let start = BlockState::parse(
            "blue_stained_glass_pane[north=false,east=true,south=true,west=true,waterlogged=true]",
        )
        .unwrap();
        let other = block("obsidian");
        for name in ["crimson_planks", "mangrove_planks", "pale_oak_planks"] {
            let neighbors = [
                Some(block(name)),
                Some(other),
                Some(BlockState::AIR),
                Some(block("oak_leaves")),
            ];
            let after = legacy(start, neighbors).unwrap();
            assert_eq!(connections(after), [true, true, false, false]);
            assert_eq!(after.get("waterlogged"), Some("true"));
            let disconnected = start.with("east", "false").unwrap();
            assert!(!connections(legacy(disconnected, neighbors).unwrap())[1]);
        }
    }

    #[test]
    fn panes_bars_and_walls_join_symmetrically_along_verified_full_glass_faces() {
        for name in ["iron_bars", "glass_pane", "red_stained_glass_pane"] {
            let initial = block(name);
            let connected = legacy(
                initial,
                [
                    Some(block("iron_bars")),
                    Some(block("red_stained_glass_pane")),
                    Some(block("brick_wall")),
                    Some(block("glass")),
                ],
            )
            .unwrap();
            assert_eq!(connections(connected), [true, true, true, true]);
            let more = legacy(
                initial,
                [
                    Some(block("red_stained_glass")),
                    Some(block("tinted_glass")),
                    Some(block("barrier")),
                    Some(block("oak_leaves")),
                ],
            )
            .unwrap();
            assert_eq!(connections(more), [true, true, false, false]);
        }
        assert_eq!(legacy(BlockState(u16::MAX), [None; 4]), None);
        assert_eq!(legacy(block("oak_fence"), [None; 4]), None);
    }

    #[test]
    fn all_copper_bar_states_join_other_bars_panes_and_walls_without_losing_water() {
        for name in [
            "copper_bars",
            "exposed_copper_bars",
            "weathered_copper_bars",
            "oxidized_copper_bars",
            "waxed_copper_bars",
            "waxed_exposed_copper_bars",
            "waxed_weathered_copper_bars",
            "waxed_oxidized_copper_bars",
        ] {
            let wet = block(name).with("waterlogged", "true").unwrap();
            let iron = block("iron_bars");
            let red = block("red_stained_glass_pane");
            let wall = block("brick_wall");
            let linked = legacy(
                wet,
                [Some(iron), Some(red), Some(wall), Some(block("oak_leaves"))],
            )
            .unwrap();
            assert_eq!(connections(linked), [true, true, true, false]);
            assert_eq!(linked.get("waterlogged"), Some("true"));
            for other in [iron, red] {
                let reciprocated = legacy(other, [None, None, None, Some(wet)]).unwrap();
                assert!(connections(reciprocated)[3]);
            }
        }
    }
    #[test]
    fn only_dry_double_slab_supports_the_opted_in_pane_face() {
        let wet = block("blue_stained_glass_pane")
            .with("waterlogged", "true")
            .unwrap();
        let initial = wet.with("east", "true").unwrap();
        let slab = block("stone_slab").with("type", "double").unwrap();
        let partial = block("oak_slab");
        let impossible_wet_double = slab.with("waterlogged", "true").unwrap();
        let neighbors = [Some(slab), None, Some(partial), Some(impossible_wet_double)];
        let connected = connected_pane(initial, neighbors, true).unwrap();
        assert_eq!(connections(connected), [true, true, false, false]);
        assert_eq!(connected.get("waterlogged"), Some("true"));
        assert_eq!(connected.block_id(), wet.block_id());
        assert_eq!(
            connections(connected_pane(initial, neighbors, false).unwrap()),
            [false, true, false, false]
        );
        assert_eq!(
            connections(connected_pane(connected, [Some(BlockState::AIR), None, None, None], true).unwrap()),
            [false, true, false, false]
        );
    }
}
