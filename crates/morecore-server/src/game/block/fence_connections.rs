//! Conservative fence connections using loaded, canonical block states only.

use morecore_data::BlockState;
use morecore_types::Direction;

const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fence {
    Wood,
    NetherBrick,
}

fn fence(name: &str) -> Option<Fence> {
    match name {
        "oak_fence" | "spruce_fence" | "birch_fence" | "jungle_fence" | "acacia_fence" | "dark_oak_fence" => {
            Some(Fence::Wood)
        }
        "nether_brick_fence" => Some(Fence::NetherBrick),
        _ => None,
    }
}

fn connects(kind: Fence, side: Direction, neighbor: BlockState) -> bool {
    let name = neighbor.block().name;
    if let Some(other) = fence(name) {
        return kind == other;
    }
    match name {
        "oak_fence_gate"
        | "spruce_fence_gate"
        | "birch_fence_gate"
        | "jungle_fence_gate"
        | "acacia_fence_gate"
        | "dark_oak_fence_gate" => neighbor.get("facing").is_some_and(|facing| {
            SIDES
                .iter()
                .any(|d| d.name() == facing && d.axis() != side.axis())
        }),
        // Explicit full cubes only, until the shape-aware connection rules are available.
        "stone" | "cobblestone" | "granite" | "diorite" | "andesite" | "grass_block" | "dirt" | "bedrock"
        | "oak_planks" | "spruce_planks" | "birch_planks" | "jungle_planks" | "acacia_planks"
        | "dark_oak_planks" => true,
        _ => false,
    }
}

/// Compute North, East, South and West connections in that order. Unavailable or invalid
/// neighbors leave their side unchanged; valid neighbors use the explicit supported rules.
/// Returns None only for an invalid/unsupported source or missing canonical side property.
pub(in crate::game) fn connected_fence(
    state: BlockState,
    neighbors: [Option<BlockState>; 4],
) -> Option<BlockState> {
    if !state.is_valid() {
        return None;
    }
    let kind = fence(state.block().name)?;
    let mut result = state;
    for (side, neighbor) in SIDES.into_iter().zip(neighbors) {
        if let Some(neighbor) = neighbor.filter(|state| state.is_valid()) {
            let value = if connects(kind, side, neighbor) {
                "true"
            } else {
                "false"
            };
            if result.get(side.name()) != Some(value) {
                result = result.with(side.name(), value)?;
            }
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn wood_mixes_with_wood_but_not_nether_brick_and_removal_clears_one_side() {
        let oak = state("oak_fence[waterlogged=true]");
        let wet_connected = connected_fence(
            oak,
            [
                Some(state("birch_fence")),
                Some(state("nether_brick_fence")),
                Some(state("dark_oak_fence")),
                Some(state("air")),
            ],
        )
        .unwrap();
        assert_eq!(
            wet_connected,
            state("oak_fence[north=true,east=false,south=true,west=false,waterlogged=true]")
        );
        assert_eq!(
            connected_fence(wet_connected, [None, None, Some(BlockState::AIR), None]),
            wet_connected.with("south", "false")
        );
        assert_eq!(
            connected_fence(
                state("nether_brick_fence"),
                [Some(oak), Some(state("nether_brick_fence")), None, None],
            ),
            Some(state("nether_brick_fence[north=false,east=true]"))
        );
    }

    #[test]
    fn whitelist_connects_full_cubes_but_excludes_unproved_shapes_and_fences() {
        for name in [
            "stone",
            "cobblestone",
            "granite",
            "diorite",
            "andesite",
            "grass_block",
            "dirt",
            "bedrock",
            "oak_planks",
            "spruce_planks",
            "birch_planks",
            "jungle_planks",
            "acacia_planks",
            "dark_oak_planks",
        ] {
            let result = connected_fence(state("oak_fence"), [Some(state(name)); 4]).unwrap();
            assert!(SIDES.iter().all(|d| result.get(d.name()) == Some("true")));
        }
        let oak = state("oak_fence[north=true,east=true,south=true,west=true]");
        let result = connected_fence(
            oak,
            [
                Some(state("oak_slab[type=double]")),
                Some(state("oak_stairs")),
                Some(state("crimson_fence")),
                Some(state("glass")),
            ],
        )
        .unwrap();
        assert_eq!(result, state("oak_fence"));
    }

    #[test]
    fn classic_gate_connects_perpendicular_to_facing_even_when_open() {
        let east = Some(state("spruce_fence_gate[facing=east,open=true]"));
        let south = Some(state("oak_fence_gate[facing=south,powered=true]"));
        let oak = state("oak_fence");
        assert_eq!(
            connected_fence(oak, [east, south, east, south]),
            Some(state("oak_fence[north=true,east=true,south=true,west=true]"))
        );
        assert_eq!(connected_fence(oak, [south, east, south, east]), Some(oak));
        assert_eq!(
            connected_fence(oak, [Some(state("cherry_fence_gate[facing=east]")); 4]),
            Some(oak)
        );
    }

    #[test]
    fn unavailable_neighbors_keep_their_bits_and_unsupported_sources_are_ignored() {
        let fence = state("oak_fence[north=true,west=true,waterlogged=true]");
        assert_eq!(
            connected_fence(fence, [None, None, None, Some(BlockState(u16::MAX))]),
            Some(fence)
        );
        for unsupported in [state("crimson_fence"), state("air"), BlockState(u16::MAX)] {
            assert_eq!(connected_fence(unsupported, [None; 4]), None);
        }
    }
}
