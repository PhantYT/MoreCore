//! Bounded horizontal connections for panes, iron bars and known wall
//! neighbors. Copper bars and unknown solid geometry remain outside this slice.

use morecore_data::{BlockState, block_has_tag};

pub(in crate::game) fn is_pane_or_iron_bars(name: &str) -> bool {
    matches!(name, "iron_bars" | "glass_pane") || name.ends_with("_stained_glass_pane")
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
            | "oak_planks"
            | "spruce_planks"
            | "birch_planks"
            | "jungle_planks"
            | "acacia_planks"
            | "dark_oak_planks"
    )
}

/// Neighbors must be supplied in North, East, South, West order. An unknown
/// neighbor leaves the existing side unchanged. No other properties are written.
pub(in crate::game) fn connected_pane(
    mut state: BlockState,
    neighbors: [Option<BlockState>; 4],
) -> Option<BlockState> {
    if !state.is_valid() || !is_pane_or_iron_bars(state.block().name) {
        return None;
    }
    for (side, neighbor) in ["north", "east", "south", "west"].into_iter().zip(neighbors) {
        let Some(neighbor) = neighbor.filter(|neighbor| neighbor.is_valid()) else {
            continue;
        };
        let name = neighbor.block().name;
        let connect = is_pane_or_iron_bars(name)
            || block_has_tag(neighbor.block_id(), "walls")
            || ordinary_full_block(name);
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
            let connected = connected_pane(plain, [Some(neighbor), None, None, None]).unwrap();
            assert!(connections(connected)[0]);
            let connected = connected_pane(neighbor, [None, Some(plain), None, None]).unwrap();
            assert!(connections(connected)[1]);
        }
    }

    #[test]
    fn edits_exact_sides_and_preserves_water_and_unknown_neighbor_bits() {
        let initial = BlockState::parse(
            "blue_stained_glass_pane[north=false,east=true,south=true,west=true,waterlogged=true]",
        )
        .unwrap();
        let connected = connected_pane(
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
    fn panes_bars_and_walls_join_symmetrically_without_using_glass_cubes() {
        for name in ["iron_bars", "glass_pane", "red_stained_glass_pane"] {
            let initial = block(name);
            let connected = connected_pane(
                initial,
                [
                    Some(block("iron_bars")),
                    Some(block("red_stained_glass_pane")),
                    Some(block("brick_wall")),
                    Some(block("glass")),
                ],
            )
            .unwrap();
            assert_eq!(connections(connected), [true, true, true, false]);
        }
        assert_eq!(connected_pane(BlockState(u16::MAX), [None; 4]), None);
        assert_eq!(connected_pane(block("oak_fence"), [None; 4]), None);
    }
}
