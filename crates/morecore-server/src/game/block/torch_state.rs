//! Pure state and directional rules for the limited redstone torch implementation.

use morecore_data::BlockState;
use morecore_types::Direction;

use super::toggle_use::{ButtonPress, press_button};

fn facing(state: BlockState) -> Option<Direction> {
    let name = state.get("facing")?;
    [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ]
    .into_iter()
    .find(|direction| direction.name() == name)
}

/// Direction from the torch to its supporting block.
pub(in crate::game) fn support_direction(state: BlockState) -> Option<Direction> {
    if !state.is_valid() {
        return None;
    }
    match state.block().name {
        "redstone_torch" => Some(Direction::Down),
        "redstone_wall_torch" => facing(state).map(Direction::opposite),
        _ => None,
    }
}

/// Exact removal of ordinary stone or an admitted dry stone slab. Unlit
/// torches use the same backing; side edits must not change either state.
pub(in crate::game) fn loses_stone_backing(state: BlockState, backing: BlockState, face: Direction) -> bool {
    backing.is_valid()
        && (backing.block().name == "stone"
            || (backing.block().name == "stone_slab"
                && backing.get("waterlogged") == Some("false")
                && (backing.get("type") == Some("double")
                    || (face == Direction::Up && backing.get("type") == Some("top")))))
        && support_direction(state) == Some(face.opposite())
}

/// Direct weak output: a lit torch does not emit toward its own mounting block.
pub(in crate::game) fn emits_towards(state: BlockState, toward: Direction) -> bool {
    support_direction(state).is_some_and(|support| support != toward) && state.get("lit") == Some("true")
}

/// Invert the supporting block's power after two game ticks. No event if already in
/// the desired state. The caller determines support power and schedules the change.
pub(in crate::game) fn transition(state: BlockState, support_powered: bool) -> Option<(BlockState, u64)> {
    support_direction(state)?;
    let next = match (state.get("lit")?, support_powered) {
        ("true", true) => "false",
        ("false", false) => "true",
        _ => return None,
    };
    Some((state.with("lit", next)?, 2))
}

/// Strong output of enabled supported controls into the block they are mounted on.
/// The caller checks that the target is indeed the control's full supporting block.
pub(in crate::game) fn powers_mount(control: BlockState, toward_mount: Direction) -> bool {
    if !control.is_valid() {
        return false;
    }
    let powered = if control.block().name == "lever" {
        control.get("powered") == Some("true")
    } else {
        press_button(control) == Some(ButtonPress::AlreadyPowered)
    };
    if !powered {
        return false;
    }
    let mount = match control.get("face") {
        Some("floor") => Some(Direction::Down),
        Some("ceiling") => Some(Direction::Up),
        Some("wall") => facing(control).map(Direction::opposite),
        _ => None,
    };
    mount == Some(toward_mount)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn dry_double_stone_slab_supports_both_torch_mounts_on_the_exact_face() {
        let slab = block("stone_slab[type=double,waterlogged=false]");
        for lit in [false, true] {
            for (name, mount) in [("redstone_torch", Up), ("redstone_wall_torch[facing=east]", East)] {
                let torch = block(name)
                    .with("lit", if lit { "true" } else { "false" })
                    .unwrap();
                for face in Direction::ALL {
                    assert_eq!(loses_stone_backing(torch, slab, face), face == mount);
                }
                for excluded in [
                    "stone_slab[type=bottom]",
                    "stone_slab[type=top,waterlogged=true]",
                    "oak_slab[type=double]",
                ] {
                    assert!(!loses_stone_backing(torch, block(excluded), mount));
                }
            }
        }
        assert!(!loses_stone_backing(block("torch"), slab, Up));
    }

    #[test]
    fn dry_top_stone_slab_loses_only_its_standing_redstone_torch() {
        let slab = block("stone_slab[type=top,waterlogged=false]");
        for lit in ["true", "false"] {
            let floor = block("redstone_torch").with("lit", lit).unwrap();
            let wall = block("redstone_wall_torch[facing=east]")
                .with("lit", lit)
                .unwrap();
            for face in Direction::ALL {
                assert_eq!(loses_stone_backing(floor, slab, face), face == Up);
                assert!(!loses_stone_backing(wall, slab, face));
            }
        }
    }

    #[test]
    fn lit_and_unlit_redstone_torches_use_only_their_own_stone_attachment() {
        let stone = block("stone");
        for lit in [false, true] {
            let floor = block(&format!("redstone_torch[lit={lit}]"));
            for face in Direction::ALL {
                assert_eq!(loses_stone_backing(floor, stone, face), face == Up);
            }
            for face in [North, South, East, West] {
                let wall = block(&format!("redstone_wall_torch[facing={},lit={lit}]", face.name()));
                for removed_face in Direction::ALL {
                    assert_eq!(
                        loses_stone_backing(wall, stone, removed_face),
                        removed_face == face
                    );
                }
            }
        }
        assert!(!loses_stone_backing(block("torch"), stone, Up));
        assert!(!loses_stone_backing(
            block("soul_wall_torch[facing=east]"),
            stone,
            East
        ));
        assert!(!loses_stone_backing(
            block("redstone_torch"),
            BlockState(u16::MAX),
            Up
        ));
    }

    #[test]
    fn floor_and_wall_torches_emit_to_every_side_except_their_mount() {
        let floor = block("redstone_torch[lit=true]");
        assert_eq!(support_direction(floor), Some(Down));
        for dir in Direction::ALL {
            assert_eq!(emits_towards(floor, dir), dir != Down);
        }
        for facing in [North, East, South, West] {
            let wall = block("redstone_wall_torch[lit=true]")
                .with("facing", facing.name())
                .unwrap();
            assert_eq!(support_direction(wall), Some(facing.opposite()));
            let off = wall.with("lit", "false").unwrap();
            assert_eq!(support_direction(off), support_direction(wall));
            for dir in Direction::ALL {
                assert_eq!(emits_towards(wall, dir), dir != facing.opposite());
                assert!(!emits_towards(off, dir));
            }
        }
        for state in [block("torch"), block("wall_torch"), BlockState(u16::MAX)] {
            assert_eq!(support_direction(state), None);
            assert!(!emits_towards(state, Up));
            assert_eq!(transition(state, true), None);
        }
    }

    #[test]
    fn inversion_preserves_orientation_and_only_triggers_on_change() {
        for name in ["redstone_torch", "redstone_wall_torch[facing=east]"] {
            let on = block(name).with("lit", "true").unwrap();
            let off = on.with("lit", "false").unwrap();
            assert_eq!(transition(on, false), None);
            assert_eq!(transition(off, true), None);
            assert_eq!(transition(on, true), Some((off, 2)));
            assert_eq!(transition(off, false), Some((on, 2)));
        }
    }

    #[test]
    fn enabled_controls_strongly_power_only_their_own_mount() {
        for name in [
            "lever",
            "oak_button",
            "spruce_button",
            "birch_button",
            "jungle_button",
            "acacia_button",
            "dark_oak_button",
            "crimson_button",
            "cherry_button",
            "stone_button",
            "polished_blackstone_button",
        ] {
            for (face, facing, mount) in [
                ("floor", South, Down),
                ("ceiling", North, Up),
                ("wall", North, South),
                ("wall", East, West),
                ("wall", South, North),
                ("wall", West, East),
            ] {
                let on = BlockState::from_properties(
                    name,
                    [("powered", "true"), ("face", face), ("facing", facing.name())],
                )
                .unwrap();
                let off = on.with("powered", "false").unwrap();
                for dir in Direction::ALL {
                    assert_eq!(powers_mount(on, dir), dir == mount);
                    assert!(!powers_mount(off, dir));
                }
            }
        }
        for state in [
            block("tripwire_hook[powered=true]"),
            block("redstone_block"),
            BlockState(u16::MAX),
        ] {
            for dir in Direction::ALL {
                assert!(!powers_mount(state, dir));
            }
        }
    }
}
