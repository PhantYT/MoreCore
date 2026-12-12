//! Direct power for ordinary redstone lamps. This does not model wire or conducting blocks.

use morecore_data::BlockState;

use super::toggle_use::{ButtonPress, press_button};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) enum LampAction {
    Powered(BlockState),
    Unpowered(BlockState),
    Unknown,
}

fn direct_source(state: BlockState) -> bool {
    match state.block().name {
        "redstone_block" => true,
        "lever" => state.get("powered") == Some("true"),
        name if name.ends_with("_button") => press_button(state) == Some(ButtonPress::AlreadyPowered),
        _ => false,
    }
}

/// Read all six direct neighbors (order is immaterial). A known positive source wins over
/// unknowns; turning off is certain only when all six neighboring states are valid and loaded.
/// This returns the desired state, not the current state or the time to apply a change.
pub(in crate::game) fn lamp_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
) -> Option<LampAction> {
    if !state.is_valid() || state.block().name != "redstone_lamp" {
        return None;
    }
    let mut unknown = false;
    for neighbor in neighbors {
        match neighbor.filter(|neighbor| neighbor.is_valid()) {
            Some(neighbor) if direct_source(neighbor) => {
                return state.with("lit", "true").map(LampAction::Powered);
            }
            Some(_) => (),
            None => unknown = true,
        }
    }
    if unknown {
        Some(LampAction::Unknown)
    } else {
        state.with("lit", "false").map(LampAction::Unpowered)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn recognized_power_on_every_face_wins_over_unknown() {
        let lamp = block("redstone_lamp[lit=false]");
        let lit = block("redstone_lamp[lit=true]");
        for name in [
            "redstone_block",
            "lever[powered=true]",
            "oak_button[powered=true]",
            "spruce_button[powered=true]",
            "birch_button[powered=true]",
            "jungle_button[powered=true]",
            "acacia_button[powered=true]",
            "dark_oak_button[powered=true]",
            "crimson_button[powered=true]",
            "cherry_button[powered=true]",
            "stone_button[powered=true]",
            "polished_blackstone_button[powered=true]",
        ] {
            for face in 0..6 {
                let mut adjacent = [None; 6];
                adjacent[face] = Some(block(name));
                assert_eq!(lamp_power(lamp, adjacent), Some(LampAction::Powered(lit)));
                assert_eq!(lamp_power(lit, adjacent), Some(LampAction::Powered(lit)));
            }
        }
    }

    #[test]
    fn known_negative_requires_all_six_valid_neighbors() {
        let lamp = block("redstone_lamp[lit=true]");
        let unlit = block("redstone_lamp[lit=false]");
        let air = Some(BlockState::AIR);
        assert_eq!(lamp_power(lamp, [air; 6]), Some(LampAction::Unpowered(unlit)));
        assert_eq!(lamp_power(unlit, [air; 6]), Some(LampAction::Unpowered(unlit)));
        for face in 0..6 {
            for missing in [None, Some(BlockState(u16::MAX))] {
                let mut adjacent = [air; 6];
                adjacent[face] = missing;
                assert_eq!(lamp_power(lamp, adjacent), Some(LampAction::Unknown));
                assert_eq!(lamp_power(unlit, adjacent), Some(LampAction::Unknown));
            }
        }
    }

    #[test]
    fn no_power_from_unsupported_devices_or_through_neighbor_solids() {
        let lamp = block("redstone_lamp[lit=true]");
        let unlit = block("redstone_lamp[lit=false]");
        for name in [
            "lever[powered=false]",
            "oak_button[powered=false]",
            "stone_button[powered=false]",
            "crimson_button[powered=false]",
            "tripwire_hook[powered=true]",
            "redstone_wire[power=15]",
            "redstone_torch[lit=true]",
            "redstone_lamp[lit=true]",
            "oak_fence_gate[powered=true]",
            "stone",
        ] {
            assert_eq!(
                lamp_power(lamp, [Some(block(name)); 6]),
                Some(LampAction::Unpowered(unlit))
            );
        }
        let source = Some(block("redstone_block"));
        assert_eq!(lamp_power(block("copper_bulb[lit=true]"), [source; 6]), None);
        assert_eq!(lamp_power(BlockState(u16::MAX), [source; 6]), None);
    }
}
