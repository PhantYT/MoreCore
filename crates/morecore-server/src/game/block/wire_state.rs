//! Pure state derivation for the bounded same-height redstone subset. No slopes,
//! conducting solid blocks or implicit terrain reads.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

use super::toggle_use::{ButtonPress, press_button};

const SIDES: [&str; 4] = ["north", "east", "south", "west"];
pub(super) const LEVELS: [&str; 16] = [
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) enum WireArm {
    Side,
    Up,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) struct WireRoute {
    pub pos: BlockPos,
    pub arm: WireArm,
}

fn step_cube(state: BlockState) -> bool {
    matches!(
        state.block().name,
        "stone"
            | "cobblestone"
            | "granite"
            | "diorite"
            | "andesite"
            | "bedrock"
            | "grass_block"
            | "dirt"
            | "oak_planks"
            | "spruce_planks"
            | "birch_planks"
            | "jungle_planks"
            | "acacia_planks"
            | "dark_oak_planks"
    )
}

fn offset(pos: BlockPos, direction: Direction) -> Option<BlockPos> {
    let [x, y, z] = direction.normal();
    Some(BlockPos::new(
        pos.x.checked_add(x)?,
        pos.y.checked_add(y)?,
        pos.z.checked_add(z)?,
    ))
}

/// One loaded same-level or one-block offset wire neighbor. On a slope, the
/// lower endpoint observes an upward arm and the upper observes a side arm.
/// Headroom is known air above the lower endpoint. Only conservative ordinary
/// full cubes are supported; transparent and partial-special geometry is not
/// interpreted. Outer None means a needed observation was unavailable.
pub(in crate::game) fn vertical_wire_route(
    center: BlockPos,
    side: Direction,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Option<WireRoute>> {
    if !side.is_horizontal() {
        return None;
    }
    let mut observe = |pos| read(pos).filter(|state| state.is_valid());
    let beside = offset(center, side)?;
    let adjacent = observe(beside)?;
    let route = |pos, arm| Some(Some(WireRoute { pos, arm }));
    if is_wire(adjacent) {
        return route(beside, WireArm::Side);
    }
    if step_cube(adjacent) {
        let upper = offset(beside, Direction::Up)?;
        if is_wire(observe(upper)?) && observe(offset(center, Direction::Up)?)?.is_air() {
            return route(upper, WireArm::Up);
        }
    } else if adjacent.is_air() {
        let lower = offset(beside, Direction::Down)?;
        if is_wire(observe(lower)?) && step_cube(observe(offset(center, Direction::Down)?)?) {
            return route(lower, WireArm::Side);
        }
    }
    Some(None)
}

/// Upgrade already connected N/E/S/W visual arms to upward arms after
/// ordinary straight/corner shape resolution. This doesn't change power or
/// infer any extra neighbor links.
pub(in crate::game) fn apply_up_arms(mut state: BlockState, upward: [bool; 4]) -> Option<BlockState> {
    if !is_wire(state) {
        return None;
    }
    for (side, up) in SIDES.into_iter().zip(upward) {
        if up {
            match state.get(side)? {
                "side" => state = state.with(side, "up")?,
                "up" => (),
                _ => return None,
            }
        }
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
            "crimson_button[powered=true]",
            "cherry_button[powered=true]",
            "stone_button[powered=true]",
            "polished_blackstone_button[powered=true]",
        ] {
            assert!(direct_source(block(name)), "{name}");
        }
        for name in [
            "lever[powered=false]",
            "oak_button[powered=false]",
            "cherry_button[powered=false]",
            "tripwire_hook[powered=true]",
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

    #[test]
    fn slope_links_are_reciprocal_across_every_horizontal_axis_with_air_headroom() {
        let lower = BlockPos::new(-16, 40, 15);
        let wire = block("redstone_wire");
        for side in [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ] {
            let step = lower.relative(side);
            let above_lower = lower.relative(Direction::Up);
            let upper = step.relative(Direction::Up);
            let build = |pos| {
                Some(if pos == step {
                    block("stone")
                } else if pos == lower || pos == upper {
                    wire
                } else {
                    AIR
                })
            };
            assert_eq!(
                vertical_wire_route(lower, side, build),
                Some(Some(WireRoute {
                    pos: upper,
                    arm: WireArm::Up
                }))
            );
            assert_eq!(
                vertical_wire_route(upper, side.opposite(), build),
                Some(Some(WireRoute {
                    pos: lower,
                    arm: WireArm::Side
                }))
            );
            let capped = |pos| {
                if pos == above_lower {
                    Some(block("stone"))
                } else {
                    build(pos)
                }
            };
            assert_eq!(vertical_wire_route(lower, side, capped), Some(None));
            assert_eq!(vertical_wire_route(upper, side.opposite(), capped), Some(None));
            let unknown_head = |pos| if pos == above_lower { None } else { build(pos) };
            assert_eq!(vertical_wire_route(lower, side, unknown_head), None);
            assert_eq!(vertical_wire_route(upper, side.opposite(), unknown_head), None);
            for unsupported in ["glass", "oak_slab", "oak_stairs"] {
                let read = |pos| {
                    if pos == step {
                        Some(block(unsupported))
                    } else {
                        build(pos)
                    }
                };
                assert_eq!(vertical_wire_route(lower, side, read), Some(None));
                assert_eq!(vertical_wire_route(upper, side.opposite(), read), Some(None));
            }
        }
    }

    #[test]
    fn flat_routes_and_upward_visual_only_changes_preserve_shape_and_power() {
        let pos = BlockPos::new(0, 40, 0);
        let east = pos.relative(Direction::East);
        let wire = block("redstone_wire");
        assert_eq!(
            vertical_wire_route(pos, Direction::East, |p| (p == east).then_some(wire)),
            Some(Some(WireRoute {
                pos: east,
                arm: WireArm::Side
            }))
        );
        assert_eq!(vertical_wire_route(pos, Direction::Up, |_| panic!()), None);
        assert_eq!(
            vertical_wire_route(BlockPos::new(i32::MAX, 0, 0), Direction::East, |_| panic!()),
            None
        );
        let shaped = shape_wire(wire, [wire, wire, AIR, AIR], 8).unwrap();
        let upgraded = apply_up_arms(shaped, [false, true, false, false]).unwrap();
        assert_eq!(upgraded, shaped.with("east", "up").unwrap());
        assert_eq!(wire_power(upgraded), Some(8));
        assert_eq!(apply_up_arms(shaped, [false, false, true, false]), None);
        assert_eq!(apply_up_arms(AIR, [false; 4]), None);
    }
}
