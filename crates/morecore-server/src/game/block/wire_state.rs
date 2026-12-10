//! Pure state derivation for the bounded same-height redstone subset. No slopes,
//! conducting solid blocks or implicit terrain reads.

use morecore_data::BlockState;
use morecore_types::Direction;

use super::toggle_use::{ButtonPress, press_button};

const SIDES: [&str; 4] = ["north", "east", "south", "west"];
const LEVELS: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
];

pub(in crate::game) fn is_wire(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "redstone_wire"
}

pub(in crate::game) fn wire_power(state: BlockState) -> Option<u8> {
    if !is_wire(state) {
        return None;
    }
    let power = state.get("power")?;
    LEVELS.iter().position(|&value| value == power).map(|p| p as u8)
}

/// A presently powered direct source of the supported families. Invalid and
/// unsupported states cannot supply power. Wire itself is never a direct source.
pub(in crate::game) fn direct_source(state: BlockState) -> bool {
    if !state.is_valid() {
        return false;
    }
    match state.block().name {
        "redstone_block" => true,
        "lever" => state.get("powered") == Some("true"),
        name if name.ends_with("_button") => press_button(state) == Some(ButtonPress::AlreadyPowered),
        _ => false,
    }
}

fn terminal(state: BlockState) -> bool {
    match state.block().name {
        "redstone_wire" | "redstone_block" | "lever" | "redstone_lamp" => true,
        name if name.ends_with("_button") => press_button(state).is_some(),
        _ => false,
    }
}

/// Compute N/E/S/W side arms and an externally calculated 0..15 power. All
/// four inputs must be valid observed states; no unknown is converted into air.
pub(in crate::game) fn shape_wire(
    state: BlockState,
    neighbors: [BlockState; 4],
    power: u8,
) -> Option<BlockState> {
    shape_wire_with_devices(state, neighbors, power, false, false, false)
}

pub(in crate::game) fn shape_wire_with_devices(
    state: BlockState,
    neighbors: [BlockState; 4],
    power: u8,
    allow_repeaters: bool,
    allow_torches: bool,
    allow_plates: bool,
) -> Option<BlockState> {
    shape_wire_with_comparators(
        state,
        neighbors,
        power,
        allow_repeaters,
        allow_torches,
        allow_plates,
        false,
    )
}

pub(in crate::game) fn shape_wire_with_comparators(
    mut state: BlockState,
    neighbors: [BlockState; 4],
    power: u8,
    allow_repeaters: bool,
    allow_torches: bool,
    allow_plates: bool,
    allow_comparators: bool,
) -> Option<BlockState> {
    if !is_wire(state) || neighbors.iter().any(|neighbor| !neighbor.is_valid()) {
        return None;
    }
    let level = *LEVELS.get(usize::from(power))?;
    let sides = [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ];
    let mut arms: [bool; 4] = std::array::from_fn(|i| {
        terminal(neighbors[i])
            || (allow_torches && super::torch_state::support_direction(neighbors[i]).is_some())
            || (allow_plates && super::plate_state::is_plate(neighbors[i]))
            || (allow_repeaters
                && super::repeater_state::input_direction(neighbors[i])
                    .is_some_and(|input| input.axis() == sides[i].axis()))
            // Vanilla 1.21.11 dust has an arm toward the comparator from
            // the front, back and sides. Shape does not imply output.
            || (allow_comparators && super::comparator_state::input_direction(neighbors[i]).is_some())
    });
    if let Some(first) = arms.iter().position(|&connected| connected) {
        if arms.iter().filter(|&&connected| connected).count() == 1 {
            arms[(first + 2) % 4] = true;
        }
    } else {
        arms.fill(true);
    }
    for (side, connected) in SIDES.into_iter().zip(arms) {
        let value = if connected { "side" } else { "none" };
        if state.get(side) != Some(value) {
            state = state.with(side, value)?;
        }
    }
    if state.get("power") != Some(level) {
        state = state.with("power", level)?;
    }
    Some(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    fn arms(state: BlockState) -> [bool; 4] {
        SIDES.map(|side| state.get(side) == Some("side"))
    }

    const AIR: BlockState = BlockState::AIR;

    #[test]
    fn isolated_cross_lone_arm_straight_and_mixed_corners() {
        let wire = block("redstone_wire[north=up,power=2]");
        assert_eq!(arms(shape_wire(wire, [AIR; 4], 0).unwrap()), [true; 4]);
        for i in 0..4 {
            let mut adjacent = [AIR; 4];
            adjacent[i] = wire;
            let mut expected = [false; 4];
            expected[i] = true;
            expected[(i + 2) % 4] = true;
            assert_eq!(arms(shape_wire(wire, adjacent, 1).unwrap()), expected);
        }
        let adjacent = [block("oak_button"), block("redstone_lamp"), block("stone"), AIR];
        assert_eq!(
            arms(shape_wire(wire, adjacent, 15).unwrap()),
            [true, true, false, false]
        );
    }

    #[test]
    fn validated_power_and_unknown_states_are_not_treated_as_air() {
        let wire = block("redstone_wire");
        for level in 0..=15 {
            assert_eq!(
                wire_power(shape_wire(wire, [AIR; 4], level).unwrap()),
                Some(level)
            );
        }
        let invalid = BlockState(u16::MAX);
        assert!(is_wire(wire));
        assert!(!is_wire(invalid));
        assert_eq!(wire_power(invalid), None);
        assert_eq!(wire_power(AIR), None);
        assert_eq!(shape_wire(wire, [invalid, AIR, AIR, AIR], 0), None);
        assert_eq!(shape_wire(AIR, [AIR; 4], 0), None);
        assert_eq!(shape_wire(wire, [AIR; 4], 16), None);
    }

    #[test]
    fn only_supported_powered_sources_and_redstone_block_emit() {
        for name in [
            "redstone_block",
            "lever[powered=true]",
            "oak_button[powered=true]",
            "stone_button[powered=true]",
            "polished_blackstone_button[powered=true]",
        ] {
            assert!(direct_source(block(name)), "{name}");
        }
        for name in [
            "lever[powered=false]",
            "oak_button[powered=false]",
            "cherry_button[powered=true]",
            "redstone_wire[power=15]",
            "redstone_lamp[lit=true]",
            "redstone_torch[lit=true]",
        ] {
            assert!(!direct_source(block(name)), "{name}");
        }
        assert!(!direct_source(BlockState(u16::MAX)));
    }

    #[test]
    fn comparator_arms_connect_visually_on_all_horizontal_faces_only_when_enabled() {
        let wire = block("redstone_wire");
        for (i, allowed, side) in [
            (0, "north", "east"),
            (1, "east", "south"),
            (2, "south", "west"),
            (3, "west", "north"),
        ] {
            let anchor = (i + 1) % 4;
            let mut neighbors = [AIR; 4];
            neighbors[anchor] = wire;
            let legacy = arms(shape_wire(wire, neighbors, 0).unwrap());
            assert!(!legacy[i]);
            neighbors[i] = block(&format!("comparator[facing={side}]"));
            let shape = |neighbors| {
                arms(shape_wire_with_comparators(wire, neighbors, 5, false, false, false, true).unwrap())
            };
            assert!(shape(neighbors)[i]);
            neighbors[i] = block(&format!("comparator[facing={allowed}]"));
            assert!(shape(neighbors)[i]);
            let opposite = ["south", "west", "north", "east"][i];
            neighbors[i] = block(&format!("comparator[facing={opposite}]"));
            assert!(shape(neighbors)[i]);
            assert_eq!(arms(shape_wire(wire, neighbors, 5).unwrap()), legacy);
        }
    }
}
