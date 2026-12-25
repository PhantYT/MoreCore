//! Conservative fence connections using loaded, canonical block states only.

use morecore_data::{BlockState, block_has_tag};
use morecore_types::Direction;

use super::place::known_full_attachment_face;

const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

fn wooden_fence(state: BlockState) -> Option<bool> {
    (state.is_valid() && block_has_tag(state.block_id(), "fences"))
        .then(|| block_has_tag(state.block_id(), "wooden_fences"))
}

fn connects(wooden: bool, side: Direction, neighbor: BlockState) -> Option<bool> {
    let name = neighbor.block().name;
    if let Some(other_wooden) = wooden_fence(neighbor) {
        return Some(wooden == other_wooden);
    }
    if name.ends_with("_fence_gate") {
        let facing = neighbor.get("facing")?;
        let direction = SIDES.iter().find(|d| d.name() == facing)?;
        return Some(direction.axis() != side.axis());
    }
    if name.ends_with("_slab") || name.ends_with("_stairs") {
        return Some(known_full_attachment_face(neighbor, side.opposite()));
    }
    if neighbor.is_air()
        || block_has_tag(neighbor.block_id(), "walls")
        || super::pane_connections::is_pane_or_bars(neighbor)
        || block_has_tag(neighbor.block_id(), "leaves")
        || matches!(name, "water" | "lava" | "barrier")
    {
        return Some(false);
    }
    // Tagged planks are full cubes, unlike stairs, slabs or other wooden blocks.
    if block_has_tag(neighbor.block_id(), "planks") {
        return Some(true);
    }
    // Only the known ordinary full cubes, not a generic collision test.
    matches!(
        name,
        "stone" | "cobblestone" | "granite" | "diorite" | "andesite" | "grass_block" | "dirt" | "bedrock"
    )
    .then_some(true)
}

/// Compute North, East, South and West connections in that order. An
/// unavailable neighbor or an unknown support shape leaves its side unchanged.
/// Returns None only for an invalid/unsupported source or missing canonical side property.
pub(in crate::game) fn connected_fence(
    state: BlockState,
    neighbors: [Option<BlockState>; 4],
) -> Option<BlockState> {
    let wooden = wooden_fence(state)?;
    let mut result = state;
    for (side, neighbor) in SIDES.into_iter().zip(neighbors) {
        let Some(connect) = neighbor
            .filter(|s| s.is_valid())
            .and_then(|s| connects(wooden, side, s))
        else {
            continue;
        };
        let value = if connect { "true" } else { "false" };
        if result.get(side.name()) != Some(value) {
            result = result.with(side.name(), value)?;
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
    fn fence_drops_arms_towards_barrier_or_leaves_without_guessing_other_geometry() {
        for fence in ["oak_fence", "nether_brick_fence"] {
            let wet = state(&format!(
                "{fence}[north=true,east=true,south=true,west=true,waterlogged=true]"
            ));
            let expected = wet.with("north", "false").unwrap().with("east", "false").unwrap();
            let neighbors = [
                Some(state("barrier")),
                Some(state("oak_leaves")),
                Some(state("enchanting_table")),
                None,
            ];
            assert_eq!(connected_fence(wet, neighbors), Some(expected));
        }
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
    fn all_full_planks_join_both_fence_families_without_changing_contained_water() {
        let oak = state("oak_fence[waterlogged=true]");
        let nether = state("nether_brick_fence");
        let mut count = 0;
        for (index, block) in morecore_data::BLOCKS.iter().enumerate() {
            if block_has_tag(u16::try_from(index).unwrap(), "planks") {
                count += 1;
                let neighbor = Some(BlockState(block.default_state));
                for fence in [oak, nether] {
                    let connected = connected_fence(fence, [neighbor; 4]).unwrap();
                    assert!(
                        SIDES
                            .iter()
                            .all(|side| connected.get(side.name()) == Some("true"))
                    );
                    assert_eq!(connected.get("waterlogged"), fence.get("waterlogged"));
                    let removed = connected_fence(connected, [None, Some(BlockState::AIR), None, None]);
                    assert_eq!(removed, connected.with("east", "false"));
                }
            }
        }
        assert!(count >= 10);
        let slab = Some(state("bamboo_slab[type=top]"));
        assert_eq!(connected_fence(oak, [slab; 4]), Some(oak));
    }

    #[test]
    fn known_faces_connect_and_unproved_shapes_preserve_the_existing_arm() {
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
                Some(state("oak_slab[type=top]")),
                Some(state("crimson_fence")),
                Some(state("glass")),
            ],
        )
        .unwrap();
        assert_eq!(result, state("oak_fence[north=true,south=true,west=true]"));
        let stair = Some(state("oak_stairs[facing=west,shape=straight]"));
        assert_eq!(
            connected_fence(state("oak_fence"), [stair; 4]),
            Some(state("oak_fence[east=true]"))
        );
    }

    #[test]
    fn all_canonical_gate_families_join_perpendicular_to_facing_even_when_open() {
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
            Some(state("oak_fence[north=true,south=true]"))
        );
    }

    #[test]
    fn unavailable_neighbors_keep_their_bits_and_unsupported_sources_are_ignored() {
        let fence = state("oak_fence[north=true,west=true,waterlogged=true]");
        assert_eq!(
            connected_fence(fence, [None, None, None, Some(BlockState(u16::MAX))]),
            Some(fence)
        );
        for unsupported in [state("stone"), state("air"), BlockState(u16::MAX)] {
            assert_eq!(connected_fence(unsupported, [None; 4]), None);
        }
    }
}
