//! Supported mounted bells accept distinct low horizontal strikes.

use morecore_data::BlockState;
use morecore_types::Direction;

pub fn strike(state: BlockState, floor: Option<BlockState>, face: Direction, height: f32) -> bool {
    if !face.is_horizontal()
        || !(0.0..=0.8124).contains(&height)
        || !floor.is_some_and(|floor| super::place::vertical_bell_uses_support(state, floor, Direction::Up))
    {
        return false;
    }
    Direction::ALL.into_iter().any(|facing| {
        facing.is_horizontal() && state.get("facing") == Some(facing.name()) && facing.axis() == face.axis()
    })
}

pub fn strike_ceiling(state: BlockState, ceiling: Option<BlockState>, face: Direction, height: f32) -> bool {
    face.is_horizontal()
        && (0.0..=0.8124).contains(&height)
        && ceiling
            .is_some_and(|support| super::place::vertical_bell_uses_support(state, support, Direction::Down))
}

/// Wall-mounted bells swing across their attachment axis. A double
/// attachment needs both known full faces, not one guessed backing.
pub fn strike_wall(
    state: BlockState,
    face: Direction,
    height: f32,
    loaded: impl FnMut(Direction) -> Option<BlockState>,
) -> bool {
    if !state.is_valid()
        || state.block().name != "bell"
        || !face.is_horizontal()
        || !(0.0..=0.8124).contains(&height)
    {
        return false;
    }
    let Some(facing) = Direction::ALL
        .into_iter()
        .find(|side| side.is_horizontal() && state.get("facing") == Some(side.name()))
    else {
        return false;
    };
    if face.axis() == facing.axis() {
        return false;
    }
    known_wall_mount(state, facing, loaded)
}

fn known_wall_mount(
    state: BlockState,
    facing: Direction,
    mut loaded: impl FnMut(Direction) -> Option<BlockState>,
) -> bool {
    let mut support = |side: Direction| {
        loaded(side).is_some_and(|s| super::place::known_full_attachment_face(s, side.opposite()))
    };
    match state.get("attachment") {
        Some("single_wall") => support(facing),
        Some("double_wall") => support(facing) && support(facing.opposite()),
        _ => false,
    }
}

/// Reconcile a bell on known mounting with adjacent direct sources
/// only. The optional strike is emitted after the rising edge commits.
pub fn direct_mounted_power(
    state: BlockState,
    adjacent: [Option<BlockState>; 6],
    comparator: Option<bool>,
) -> Option<(BlockState, Option<Direction>)> {
    if !state.is_valid()
        || state.block().name != "bell"
        || adjacent
            .iter()
            .any(|cell| !cell.is_some_and(BlockState::is_valid))
    {
        return None;
    }
    let facing = Direction::ALL
        .into_iter()
        .find(|side| side.is_horizontal() && state.get("facing") == Some(side.name()))?;
    let mounted = match state.get("attachment") {
        Some("floor") => {
            adjacent[Direction::Down.id() as usize].is_some_and(|floor| floor.block().name == "stone")
        }
        Some("ceiling") => adjacent[Direction::Up.id() as usize]
            .is_some_and(|roof| super::place::vertical_bell_uses_support(state, roof, Direction::Down)),
        Some("single_wall" | "double_wall") => {
            known_wall_mount(state, facing, |side| adjacent[side.id() as usize])
        }
        _ => false,
    };
    if !mounted {
        return None;
    }
    let powered = adjacent.into_iter().flatten().any(|source| {
        use super::toggle_use::{ButtonPress, press_button};
        source.block().name == "redstone_block"
            || (source.block().name == "lever" && source.get("powered") == Some("true"))
            || press_button(source) == Some(ButtonPress::AlreadyPowered)
    });
    let powered = if powered { true } else { comparator? };
    let value = if powered { "true" } else { "false" };
    if state.get("powered")? == value {
        return None;
    }
    Some((state.with("powered", value)?, powered.then_some(facing)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_floor_bell_rings_only_at_direct_rising_edge_in_its_facing() {
        let parse = |s| BlockState::parse(s).unwrap();
        let off = parse("bell[attachment=floor,facing=west,powered=false]");
        let on = off.with("powered", "true").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let floor = Direction::Down.id() as usize;
        let east = Direction::East.id() as usize;
        let north = Direction::North.id() as usize;
        let redstone = Some(parse("redstone_block"));
        cells[floor] = Some(parse("stone"));
        assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
        cells[east] = redstone;
        assert_eq!(
            direct_mounted_power(off, cells, Some(false)),
            Some((on, Some(Direction::West)))
        );
        cells[north] = redstone;
        assert_eq!(direct_mounted_power(on, cells, Some(false)), None);
        cells[east] = Some(BlockState::AIR);
        assert_eq!(direct_mounted_power(on, cells, Some(false)), None);
        assert_eq!(
            direct_mounted_power(off.with("attachment", "ceiling").unwrap(), cells, Some(false)),
            None
        );
        cells[east] = None;
        assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
        cells[east] = Some(BlockState::AIR);
        cells[north] = Some(BlockState::AIR);
        assert_eq!(direct_mounted_power(on, cells, Some(false)), Some((off, None)));
        cells[floor] = Some(parse("oak_slab[type=top]"));
        cells[north] = redstone;
        assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
    }

    #[test]
    fn floor_bell_accepts_pressed_timed_button_and_powered_lever_without_retrigger() {
        let parse = |s| BlockState::parse(s).unwrap();
        let off = parse("bell[attachment=floor,facing=east,powered=false]");
        let on = off.with("powered", "true").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        cells[Direction::Down.id() as usize] = Some(parse("stone"));
        let east = Direction::East.id() as usize;
        let north = Direction::North.id() as usize;
        for name in ["stone_button", "oak_button", "lever"] {
            let switch = parse(name);
            cells[east] = Some(switch);
            assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
            cells[east] = switch.with("powered", "true");
            assert_eq!(
                direct_mounted_power(off, cells, Some(false)),
                Some((on, Some(Direction::East)))
            );
            cells[north] = Some(parse("redstone_block"));
            cells[east] = Some(switch);
            assert_eq!(direct_mounted_power(on, cells, Some(false)), None);
            cells[north] = Some(BlockState::AIR);
            assert_eq!(direct_mounted_power(on, cells, Some(false)), Some((off, None)));
        }
        cells[east] = Some(parse("stone_pressure_plate[powered=true]"));
        assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
    }

    #[test]
    fn powered_ceiling_bell_needs_known_valid_underside_and_still_uses_its_facing() {
        let parse = |s| BlockState::parse(s).unwrap();
        let off = parse("bell[attachment=ceiling,facing=north,powered=false]");
        let on = off.with("powered", "true").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let roof = Direction::Up.id() as usize;
        let east = Direction::East.id() as usize;
        for support in ["stone", "stone_slab[type=bottom]", "iron_chain[axis=y]"] {
            cells[roof] = Some(parse(support));
            cells[east] = Some(parse("redstone_block"));
            assert_eq!(
                direct_mounted_power(off, cells, Some(false)),
                Some((on, Some(Direction::North)))
            );
            assert_eq!(direct_mounted_power(on, cells, Some(false)), None);
            cells[east] = Some(BlockState::AIR);
            assert_eq!(direct_mounted_power(on, cells, Some(false)), Some((off, None)));
        }
        cells[east] = Some(parse("redstone_block"));
        for support in ["air", "stone_slab[type=top]", "iron_chain[axis=z]"] {
            cells[roof] = Some(parse(support));
            assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
        }
        cells[roof] = None;
        assert_eq!(direct_mounted_power(off, cells, Some(false)), None);
    }

    #[test]
    fn powered_wall_bells_use_exact_single_or_double_backing_and_their_own_facing() {
        let parse = |s| BlockState::parse(s).unwrap();
        let single = parse("bell[attachment=single_wall,facing=west,powered=false]");
        let double = single.with("attachment", "double_wall").unwrap();
        let off = Some(BlockState::AIR);
        let mut cells = [off; 6];
        let west = Direction::West.id() as usize;
        let east = Direction::East.id() as usize;
        let north = Direction::North.id() as usize;
        cells[north] = Some(parse("redstone_block"));
        cells[west] = Some(parse("stone_slab[type=top]"));
        cells[east] = Some(parse("stone"));
        assert_eq!(direct_mounted_power(single, cells, Some(false)), None);
        cells[west] = Some(parse("stone_slab[type=double]"));
        cells[east] = off;
        assert_eq!(direct_mounted_power(double, cells, Some(false)), None);
        assert_eq!(
            direct_mounted_power(single, cells, Some(false)),
            Some((single.with("powered", "true").unwrap(), Some(Direction::West)))
        );
        cells[east] = Some(parse("stone"));
        let on = double.with("powered", "true").unwrap();
        assert_eq!(
            direct_mounted_power(double, cells, Some(false)),
            Some((on, Some(Direction::West)))
        );
        assert_eq!(direct_mounted_power(on, cells, Some(false)), None);
        cells[north] = off;
        assert_eq!(direct_mounted_power(on, cells, Some(false)), Some((double, None)));
        cells[east] = None;
        assert_eq!(direct_mounted_power(on, cells, Some(false)), None);
    }

    #[test]
    fn known_comparator_bell_rises_once_and_unknown_analog_holds_the_latch() {
        let parse = |s| BlockState::parse(s).unwrap();
        let off = parse("bell[attachment=floor,facing=north,powered=false]");
        let on = off.with("powered", "true").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        cells[Direction::Down.id() as usize] = Some(parse("stone"));
        assert_eq!(
            direct_mounted_power(off, cells, Some(true)),
            Some((on, Some(Direction::North)))
        );
        assert_eq!(direct_mounted_power(on, cells, Some(true)), None);
        assert_eq!(direct_mounted_power(on, cells, None), None);
        assert_eq!(direct_mounted_power(on, cells, Some(false)), Some((off, None)));
        cells[Direction::East.id() as usize] = Some(parse("redstone_block"));
        assert_eq!(
            direct_mounted_power(off, cells, None),
            Some((on, Some(Direction::North)))
        );
    }

    #[test]
    fn known_double_slab_wall_face_rings_but_half_and_unknown_do_not() {
        let single = BlockState::parse("bell[attachment=single_wall,facing=west,powered=false]").unwrap();
        let double = single.with("attachment", "double_wall").unwrap();
        let solid = BlockState::parse("stone_slab[type=double]").unwrap();
        let half = BlockState::parse("stone_slab[type=top]").unwrap();
        let west = |state| move |side| (side == Direction::West).then_some(state);
        assert!(strike_wall(single, Direction::North, 0.5, west(solid)));
        assert!(!strike_wall(single, Direction::North, 0.5, west(half)));
        assert!(!strike_wall(single, Direction::East, 0.5, west(solid)));
        assert!(!strike_wall(double, Direction::North, 0.5, west(solid)));
        assert!(strike_wall(double, Direction::North, 0.5, |_| Some(solid)));
    }

    #[test]
    fn ceiling_strike_uses_the_same_exact_slab_underside_as_mounting() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let bell = parse("bell[attachment=ceiling,facing=south,powered=false]");
        for half in ["bottom", "double", "top"] {
            let mount = Some(parse(&format!("stone_slab[type={half}]")));
            for face in Direction::ALL {
                assert_eq!(
                    strike_ceiling(bell, mount, face, 0.5),
                    half != "top" && face.is_horizontal()
                );
            }
        }
        let mount = Some(parse("stone_slab[type=bottom]"));
        assert!(!strike_ceiling(bell, mount, Direction::North, 0.95));
        assert!(!strike_ceiling(
            parse("bell[attachment=floor]"),
            mount,
            Direction::North,
            0.5
        ));
    }

    #[test]
    fn known_wall_supports_ring_only_perpendicular_to_backing_axis() {
        let single = BlockState::parse("bell[attachment=single_wall,facing=west,powered=false]").unwrap();
        let double = single.with("attachment", "double_wall").unwrap();
        let stone = BlockState::default_of("stone");
        let west = |side| if side == Direction::West { stone } else { None };
        assert!(strike_wall(single, Direction::North, 0.5, west));
        assert!(strike_wall(single, Direction::South, 0.5, west));
        assert!(!strike_wall(single, Direction::East, 0.5, west));
        assert!(!strike_wall(single, Direction::North, 0.9, west));
        assert!(!strike_wall(double, Direction::North, 0.5, west));
        assert!(strike_wall(double, Direction::North, 0.5, |_| stone));
        assert!(!strike_wall(single, Direction::North, 0.5, |_| None));
    }

    #[test]
    fn supported_ceiling_bell_rings_low_from_either_horizontal_axis() {
        let bell = BlockState::parse("bell[attachment=ceiling,facing=north,powered=false]").unwrap();
        let ceiling = BlockState::default_of("stone");
        for face in [
            Direction::North,
            Direction::South,
            Direction::East,
            Direction::West,
        ] {
            assert!(strike_ceiling(bell, ceiling, face, 0.5));
            assert!(!strike_ceiling(bell, ceiling, face, 0.9));
            assert!(!strike_ceiling(bell, None, face, 0.5));
        }
        assert!(!strike_ceiling(bell, ceiling, Direction::Up, 0.5));
        assert!(!strike_ceiling(bell, ceiling, Direction::Down, 0.5));
        assert!(!strike_ceiling(
            bell.with("attachment", "floor").unwrap(),
            ceiling,
            Direction::North,
            0.5
        ));
    }

    #[test]
    fn actual_ceiling_chain_accepts_only_center_support_and_low_horizontal_hit() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let bell = block("bell[attachment=ceiling,facing=north]");
        for wet in [false, true] {
            let chain = block(&format!("iron_chain[axis=y,waterlogged={wet}]"));
            assert!(strike_ceiling(bell, Some(chain), Direction::West, 0.5));
            assert!(strike_ceiling(bell, Some(chain), Direction::North, 0.5));
            assert!(!strike_ceiling(bell, Some(chain), Direction::Down, 0.5));
            assert!(!strike_ceiling(bell, Some(chain), Direction::West, 0.9));
            for axis in ["x", "z"] {
                assert!(!strike_ceiling(
                    bell,
                    chain.with("axis", axis),
                    Direction::West,
                    0.5
                ));
            }
        }
        assert!(!strike_ceiling(
            bell,
            Some(block("stone_slab[type=top]")),
            Direction::West,
            0.5
        ));
    }

    #[test]
    fn supported_floor_bell_rings_only_low_on_swing_axis() {
        let bell = BlockState::parse("bell[attachment=floor,facing=north,powered=false]").unwrap();
        let floor = BlockState::default_of("stone");
        for face in [Direction::North, Direction::South] {
            assert!(strike(bell, floor, face, 0.5));
            assert!(!strike(bell, floor, face, 0.9));
            assert!(!strike(bell, None, face, 0.5));
            assert!(!strike(bell, Some(BlockState::AIR), face, 0.5));
        }
        for face in [Direction::East, Direction::West, Direction::Up, Direction::Down] {
            assert!(!strike(bell, floor, face, 0.5));
        }
        assert!(!strike(
            bell.with("attachment", "ceiling").unwrap(),
            floor,
            Direction::North,
            0.5
        ));
        assert!(!strike(bell, floor, Direction::North, f32::NAN));
    }
}
