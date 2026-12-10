//! Single-block toggles. No neighbor changes or redstone propagation.

use morecore_data::BlockState;

/// Flip only the selected Boolean property, leaving the rest of the state intact.
pub(in super::super) fn toggle_single(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() {
        return None;
    }
    let property = match state.block().name {
        "oak_trapdoor" | "spruce_trapdoor" | "birch_trapdoor" | "jungle_trapdoor" | "acacia_trapdoor"
        | "dark_oak_trapdoor" => "open",
        "lever" => "powered",
        _ => return None,
    };
    let next = match state.get(property)? {
        "false" => "true",
        "true" => "false",
        _ => return None,
    };
    state.with(property, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_trapdoors_toggle_open_without_changing_power_water_or_orientation() {
        for name in [
            "oak_trapdoor",
            "spruce_trapdoor",
            "birch_trapdoor",
            "jungle_trapdoor",
            "acacia_trapdoor",
            "dark_oak_trapdoor",
        ] {
            for facing in ["north", "south", "east", "west"] {
                for half in ["top", "bottom"] {
                    for powered in ["false", "true"] {
                        for waterlogged in ["false", "true"] {
                            let closed = BlockState::from_properties(
                                name,
                                [
                                    ("facing", facing),
                                    ("half", half),
                                    ("powered", powered),
                                    ("waterlogged", waterlogged),
                                    ("open", "false"),
                                ],
                            )
                            .unwrap();
                            let open = toggle_single(closed).unwrap();
                            assert_eq!(open, closed.with("open", "true").unwrap());
                            assert_eq!(toggle_single(open), Some(closed));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn lever_flips_only_power_regardless_of_mount() {
        for face in ["floor", "wall", "ceiling"] {
            for facing in ["north", "south", "east", "west"] {
                let off = BlockState::from_properties(
                    "lever",
                    [("face", face), ("facing", facing), ("powered", "false")],
                )
                .unwrap();
                let on = toggle_single(off).unwrap();
                assert_eq!(on, off.with("powered", "true").unwrap());
                assert_eq!(toggle_single(on), Some(off));
            }
        }
    }

    #[test]
    fn unrelated_unsupported_and_invalid_states_are_refused() {
        for name in [
            "air",
            "oak_door",
            "iron_trapdoor",
            "copper_trapdoor",
            "waxed_oxidized_copper_trapdoor",
            "crimson_trapdoor",
            "mangrove_trapdoor",
            "oak_button",
        ] {
            assert_eq!(toggle_single(BlockState::default_of(name).unwrap()), None);
        }
        assert_eq!(toggle_single(BlockState(u16::MAX)), None);
    }
}
