//! Pure two-block edits for supported hand-operated wooden and copper doors.
//! The caller supplies an authoritative clicked state and a read-only loaded-block
//! lookup, and must preflight and apply both edits atomically.

use morecore_data::{BlockState, block_has_tag};
use morecore_types::{BlockPos, Direction};

fn copper_door(name: &str) -> bool {
    matches!(
        name,
        "copper_door"
            | "exposed_copper_door"
            | "weathered_copper_door"
            | "oxidized_copper_door"
            | "waxed_copper_door"
            | "waxed_exposed_copper_door"
            | "waxed_weathered_copper_door"
            | "waxed_oxidized_copper_door"
    )
}

pub(in crate::game) fn toggle_door(
    clicked: BlockPos,
    state: BlockState,
    mut get: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<[(BlockPos, BlockState); 2]> {
    if !state.is_valid()
        || !(block_has_tag(state.block_id(), "wooden_doors") || copper_door(state.block().name))
    {
        return None;
    }
    let lower = match state.get("half")? {
        "lower" => true,
        "upper" => false,
        _ => return None,
    };
    let other = BlockPos::new(
        clicked.x,
        clicked.y.checked_add(if lower { 1 } else { -1 })?,
        clicked.z,
    );
    let other_half = if lower { "upper" } else { "lower" };
    // Comparing the encoded state after changing only its half checks every other
    // canonical property together (block ID, facing, hinge, power and open).
    let expected = state.with("half", other_half)?;
    if get(other)? != expected {
        return None;
    }
    let open = match state.get("open")? {
        "true" => "false",
        "false" => "true",
        _ => return None,
    };
    let a = (clicked, state.with("open", open)?);
    let b = (other, expected.with("open", open)?);
    Some(if lower { [a, b] } else { [b, a] })
}

/// Ordinary wooden door sound set. Other door sound families are not inferred.
pub(in crate::game) fn plain_door_sound(next: BlockState) -> Option<&'static str> {
    if !next.is_valid()
        || !matches!(
            next.block().name,
            "oak_door"
                | "spruce_door"
                | "birch_door"
                | "jungle_door"
                | "acacia_door"
                | "dark_oak_door"
                | "mangrove_door"
                | "pale_oak_door"
        )
    {
        return None;
    }
    match next.get("open")? {
        "true" => Some("minecraft:block.wooden_door.open"),
        "false" => Some("minecraft:block.wooden_door.close"),
        _ => None,
    }
}

pub(in crate::game) fn known_door_floor(floor: BlockState) -> bool {
    floor.is_valid()
        && (floor.block().name == "stone"
            || (floor.block().name == "stone_slab"
                && floor.get("waterlogged") == Some("false")
                && matches!(floor.get("type"), Some("top" | "double"))))
}

/// Only a known full upper stone face and an exact wooden, iron or copper door
/// pair are in scope. Never infer the missing half from the visible half.
pub(in crate::game) fn door_loses_known_floor(
    floor: BlockState,
    lower: Option<BlockState>,
    upper: Option<BlockState>,
) -> bool {
    if !known_door_floor(floor) {
        return false;
    }
    let Some(lower) = lower.filter(|state| state.is_valid()) else {
        return false;
    };
    (lower.block().name == "iron_door"
        || block_has_tag(lower.block_id(), "wooden_doors")
        || copper_door(lower.block().name))
        && lower.get("half") == Some("lower")
        && lower
            .with("half", "upper")
            .is_some_and(|expected| upper == Some(expected))
}

#[derive(Clone, Copy, Default)]
pub(in crate::game) struct DoorPowerSources {
    pub repeaters: bool,
    pub torches: bool,
    pub ordinary_plates: bool,
    pub weighted_plates: bool,
}

/// An exact iron pair responds to a direct redstone block next to either
/// half. Both one-hop neighborhoods must be known, so a supported
/// opening can also be closed. Never reads a different chunk.
pub(in crate::game) fn iron_door_direct_power(
    pos: BlockPos,
    state: BlockState,
    sources: DoorPowerSources,
    comparator: impl FnMut(BlockPos, BlockState, Direction) -> Option<u8>,
    loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<[(BlockPos, BlockState); 2]> {
    if !state.is_valid() || state.block().name != "iron_door" {
        return None;
    }
    door_pair_direct_power(pos, state, false, sources, comparator, loaded)
}

pub(in crate::game) fn wooden_door_direct_power(
    pos: BlockPos,
    state: BlockState,
    sources: DoorPowerSources,
    comparator: impl FnMut(BlockPos, BlockState, Direction) -> Option<u8>,
    loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<[(BlockPos, BlockState); 2]> {
    if !state.is_valid() || !block_has_tag(state.block_id(), "wooden_doors") {
        return None;
    }
    door_pair_direct_power(pos, state, true, sources, comparator, loaded)
}

fn door_pair_direct_power(
    pos: BlockPos,
    state: BlockState,
    edge_only: bool,
    sources: DoorPowerSources,
    mut comparator: impl FnMut(BlockPos, BlockState, Direction) -> Option<u8>,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<[(BlockPos, BlockState); 2]> {
    use super::toggle_use::{ButtonPress, press_button};
    let lower = match state.get("half")? {
        "lower" => pos,
        "upper" => BlockPos::new(pos.x, pos.y.checked_sub(1)?, pos.z),
        _ => return None,
    };
    let upper = BlockPos::new(lower.x, lower.y.checked_add(1)?, lower.z);
    let base = state.with("half", "lower")?;
    let top = base.with("half", "upper")?;
    if loaded(lower) != Some(base) || loaded(upper) != Some(top) {
        return None;
    }
    let mut powered = false;
    let mut complete = true;
    let mut known_comparators = true;
    for half in [lower, upper] {
        for side in Direction::ALL {
            let other = half.relative(side);
            if other == lower || other == upper {
                continue;
            }
            if other.chunk() != lower.chunk() {
                complete = false;
                continue;
            }
            match loaded(other).filter(|state| state.is_valid()) {
                Some(source)
                    if source.block().name == "redstone_block"
                        || (source.block().name == "lever" && source.get("powered") == Some("true"))
                        || press_button(source) == Some(ButtonPress::AlreadyPowered)
                        || (sources.repeaters
                            && super::repeater_state::powers_toward(source, side.opposite()))
                        || (sources.torches
                            && super::torch_state::emits_towards(source, side.opposite()))
                        || (sources.ordinary_plates && super::plate_state::powered(source) == Some(true))
                        || (sources.weighted_plates
                            && super::plate_state::weighted_power(source)
                                .is_some_and(|strength| strength > 0)) =>
                {
                    powered = true;
                }
                Some(source)
                    if super::comparator_state::output_direction(source) == Some(side.opposite()) =>
                {
                    match comparator(other, source, side.opposite()) {
                        Some(level) => powered |= level > 0,
                        None => known_comparators = false,
                    }
                }
                Some(_) => (),
                None => complete = false,
            }
        }
    }
    if !complete || (!powered && !known_comparators) {
        return None;
    }
    let power = if powered { "true" } else { "false" };
    if edge_only && base.get("powered")? == power {
        return None;
    }
    let replacement = base.with("powered", power)?.with("open", power)?;
    (replacement != base).then_some([(lower, replacement), (upper, replacement.with("half", "upper")?)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_wooden_sound_follows_the_committed_open_bit() {
        let oak = BlockState::parse("oak_door[half=upper,open=false,powered=true]").unwrap();
        assert_eq!(plain_door_sound(oak), Some("minecraft:block.wooden_door.close"));
        assert_eq!(
            plain_door_sound(oak.with("open", "true").unwrap()),
            Some("minecraft:block.wooden_door.open")
        );
        for name in ["iron_door", "copper_door", "crimson_door", "oak_trapdoor"] {
            assert_eq!(plain_door_sound(BlockState::default_of(name).unwrap()), None);
        }
        assert_eq!(plain_door_sound(BlockState(u16::MAX)), None);
    }

    const LOWER: BlockPos = BlockPos::new(0, 64, -16);
    const UPPER: BlockPos = BlockPos::new(0, 65, -16);

    fn door(name: &str) -> BlockState {
        BlockState::parse(&format!(
            "{name}[half=lower,facing=west,hinge=right,powered=true,open=true]"
        ))
        .unwrap()
    }

    fn binary_iron_power(
        pos: BlockPos,
        state: BlockState,
        read: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> Option<[(BlockPos, BlockState); 2]> {
        iron_door_direct_power(pos, state, DoorPowerSources::default(), |_, _, _| Some(0), read)
    }

    fn binary_wood_power(
        pos: BlockPos,
        state: BlockState,
        read: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> Option<[(BlockPos, BlockState); 2]> {
        wooden_door_direct_power(pos, state, DoorPowerSources::default(), |_, _, _| Some(0), read)
    }

    #[test]
    fn exact_direct_wall_torch_opens_and_releases_both_door_halves() {
        let lower = BlockPos::new(8, 64, 8);
        let upper = lower.relative(Direction::Up);
        let input = lower.relative(Direction::West);
        let state = |name| BlockState::parse(name).unwrap();
        let outward = state("redstone_wall_torch[facing=east,lit=true]");
        let into_mount = outward.with("facing", "west").unwrap();
        let dark = outward.with("lit", "false").unwrap();
        let enabled = DoorPowerSources {
            torches: true,
            ..DoorPowerSources::default()
        };
        for name in ["iron_door", "oak_door"] {
            let on = door(name);
            let off = on
                .with("powered", "false")
                .unwrap()
                .with("open", "false")
                .unwrap();
            let resolve = |current: BlockState, torch, sources| {
                let top = current.with("half", "upper").unwrap();
                let read = |p| {
                    Some(if p == lower {
                        current
                    } else if p == upper {
                        top
                    } else if p == input {
                        torch
                    } else {
                        BlockState::AIR
                    })
                };
                if name == "iron_door" {
                    iron_door_direct_power(lower, current, sources, |_, _, _| Some(0), read)
                } else {
                    wooden_door_direct_power(lower, current, sources, |_, _, _| Some(0), read)
                }
            };
            assert_eq!(
                resolve(off, outward, enabled),
                Some([(lower, on), (upper, on.with("half", "upper").unwrap())])
            );
            assert_eq!(
                resolve(on, dark, enabled),
                Some([(lower, off), (upper, off.with("half", "upper").unwrap())])
            );
            assert_eq!(resolve(off, into_mount, enabled), None);
            assert_eq!(resolve(off, outward, DoorPowerSources::default()), None);
        }
    }

    #[test]
    fn exact_adjacent_plates_power_both_door_halves_only_when_admitted() {
        let lower = BlockPos::new(8, 64, 8);
        let upper = lower.relative(Direction::Up);
        let input = lower.relative(Direction::East);
        for name in ["oak_door", "iron_door"] {
            let on = door(name);
            let off = on
                .with("powered", "false")
                .unwrap()
                .with("open", "false")
                .unwrap();
            let manual = on.with("open", "false").unwrap();
            let resolve = |current: BlockState, plate, sources| {
                let top = current.with("half", "upper")?;
                let read = |p| {
                    Some(if p == lower {
                        current
                    } else if p == upper {
                        top
                    } else if p == input {
                        plate
                    } else {
                        BlockState::AIR
                    })
                };
                if name == "iron_door" {
                    iron_door_direct_power(lower, current, sources, |_, _, _| Some(0), read)
                } else {
                    wooden_door_direct_power(lower, current, sources, |_, _, _| Some(0), read)
                }
            };
            for (active, idle, sources) in [
                (
                    "stone_pressure_plate[powered=true]",
                    "stone_pressure_plate[powered=false]",
                    DoorPowerSources {
                        ordinary_plates: true,
                        ..DoorPowerSources::default()
                    },
                ),
                (
                    "light_weighted_pressure_plate[power=2]",
                    "light_weighted_pressure_plate[power=0]",
                    DoorPowerSources {
                        weighted_plates: true,
                        ..DoorPowerSources::default()
                    },
                ),
            ] {
                let active = BlockState::parse(active).unwrap();
                let idle = BlockState::parse(idle).unwrap();
                assert_eq!(resolve(off, active, DoorPowerSources::default()), None);
                assert_eq!(
                    resolve(off, active, sources),
                    Some([(lower, on), (upper, on.with("half", "upper").unwrap())])
                );
                assert_eq!(
                    resolve(on, idle, sources),
                    Some([(lower, off), (upper, off.with("half", "upper").unwrap())])
                );
                if name == "oak_door" {
                    assert_eq!(resolve(manual, active, sources), None);
                }
            }
        }
    }

    #[test]
    fn exact_sampled_comparator_door_power_keeps_unknown_and_positive_handoff_distinct() {
        let lower = BlockPos::new(8, 64, 8);
        let upper = lower.relative(Direction::Up);
        let parse = |s| BlockState::parse(s).unwrap();
        let aimed = parse("comparator[facing=east,powered=true]");
        for name in ["oak_door", "iron_door"] {
            let on = door(name);
            let off = on
                .with("powered", "false")
                .unwrap()
                .with("open", "false")
                .unwrap();
            let manual = on.with("open", "false").unwrap();
            for half in [lower, upper] {
                let input = half.relative(Direction::East);
                let supplemental = lower.relative(Direction::West);
                let power = |current: BlockState, source, level, handoff| {
                    let top = current.with("half", "upper")?;
                    let read = |p| {
                        if p == lower {
                            Some(current)
                        } else if p == upper {
                            Some(top)
                        } else if p == input {
                            Some(source)
                        } else if p == supplemental && handoff {
                            Some(parse("redstone_block"))
                        } else {
                            Some(BlockState::AIR)
                        }
                    };
                    let sample = |pos, sampled, toward| {
                        assert_eq!((pos, sampled, toward), (input, aimed, Direction::West));
                        level
                    };
                    if name == "iron_door" {
                        iron_door_direct_power(upper, top, DoorPowerSources::default(), sample, read)
                    } else {
                        wooden_door_direct_power(lower, current, DoorPowerSources::default(), sample, read)
                    }
                };
                assert_eq!(
                    power(off, aimed, Some(1), false),
                    Some([(lower, on), (upper, on.with("half", "upper").unwrap())])
                );
                assert_eq!(power(on, aimed, None, false), None);
                assert_eq!(power(on, aimed, None, true), None);
                assert_eq!(
                    power(off, aimed.with("facing", "north").unwrap(), Some(1), false),
                    None
                );
                if name == "oak_door" {
                    assert_eq!(power(manual, aimed, Some(7), false), None);
                }
                assert_eq!(
                    power(on, aimed, Some(0), false),
                    Some([(lower, off), (upper, off.with("half", "upper").unwrap())])
                );
            }
        }
    }

    #[test]
    fn exact_delayed_aimed_repeater_drives_both_door_halves() {
        let lower = BlockPos::new(8, 64, 8);
        let upper = lower.relative(Direction::Up);
        let parse = |s| BlockState::parse(s).unwrap();
        let aimed = parse("repeater[facing=east,delay=4,powered=true]");
        for name in ["oak_door", "iron_door"] {
            let on = door(name);
            let off = on
                .with("powered", "false")
                .unwrap()
                .with("open", "false")
                .unwrap();
            let manual = on.with("open", "false").unwrap();
            for half in [lower, upper] {
                let input = half.relative(Direction::East);
                let power = |current: BlockState, enabled, source| {
                    let top = current.with("half", "upper")?;
                    let read = |p| {
                        if p == lower {
                            Some(current)
                        } else if p == upper {
                            Some(top)
                        } else if p == input {
                            source
                        } else {
                            Some(BlockState::AIR)
                        }
                    };
                    if name == "iron_door" {
                        iron_door_direct_power(
                            upper,
                            top,
                            DoorPowerSources {
                                repeaters: enabled,
                                ..DoorPowerSources::default()
                            },
                            |_, _, _| Some(0),
                            read,
                        )
                    } else {
                        wooden_door_direct_power(
                            lower,
                            current,
                            DoorPowerSources {
                                repeaters: enabled,
                                ..DoorPowerSources::default()
                            },
                            |_, _, _| Some(0),
                            read,
                        )
                    }
                };
                assert_eq!(
                    power(off, true, Some(aimed)),
                    Some([(lower, on), (upper, on.with("half", "upper").unwrap())])
                );
                assert_eq!(power(off, false, Some(aimed)), None);
                assert_eq!(power(off, true, aimed.with("facing", "north")), None);
                if name == "oak_door" {
                    assert_eq!(power(manual, true, Some(aimed)), None);
                }
                assert_eq!(
                    power(on, true, aimed.with("powered", "false")),
                    Some([(lower, off), (upper, off.with("half", "upper").unwrap())])
                );
                assert_eq!(power(on, true, None), None);
            }
        }
    }

    #[test]
    fn exact_timed_button_powers_both_door_halves_from_only_known_adjacent_input() {
        let lower = BlockPos::new(8, 64, 8);
        let upper = lower.relative(Direction::Up);
        let next = upper.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for name in ["oak_door", "iron_door"] {
            let on = door(name);
            let off = on
                .with("powered", "false")
                .unwrap()
                .with("open", "false")
                .unwrap();
            let manual = on.with("open", "false").unwrap();
            let power = |current: BlockState, source, at| {
                let read = |p| {
                    if p == lower {
                        Some(current)
                    } else if p == upper {
                        current.with("half", "upper")
                    } else if p == at {
                        source
                    } else {
                        Some(BlockState::AIR)
                    }
                };
                if name == "iron_door" {
                    binary_iron_power(upper, current.with("half", "upper")?, read)
                } else {
                    binary_wood_power(lower, current, read)
                }
            };
            for button in ["oak_button", "stone_button"] {
                let pressed = parse(&format!("{button}[face=floor,powered=true]"));
                let done = pressed.with("powered", "false");
                assert_eq!(
                    power(off, Some(pressed), next),
                    Some([(lower, on), (upper, on.with("half", "upper").unwrap())])
                );
                assert_eq!(power(off, Some(pressed), next.relative(Direction::East)), None);
                if name == "oak_door" {
                    assert_eq!(power(manual, Some(pressed), next), None);
                }
                assert_eq!(
                    power(on, done, next),
                    Some([(lower, off), (upper, off.with("half", "upper").unwrap())])
                );
                assert_eq!(power(on, None, next), None);
            }
        }
    }

    #[test]
    fn exact_paired_door_loses_dry_upper_slab_but_not_partial_or_wet_floor() {
        for name in ["oak_door", "iron_door", "waxed_copper_door"] {
            let lower = door(name);
            let upper = lower.with("half", "upper");
            for half in ["top", "bottom", "double"] {
                let dry = BlockState::parse(&format!("stone_slab[type={half},waterlogged=false]")).unwrap();
                assert_eq!(door_loses_known_floor(dry, Some(lower), upper), half != "bottom");
                assert!(!door_loses_known_floor(dry, Some(lower), None));
            }
            let wet = BlockState::parse("stone_slab[type=top,waterlogged=true]").unwrap();
            assert!(!door_loses_known_floor(wet, Some(lower), upper));
        }
    }

    #[test]
    fn exact_wooden_iron_and_copper_pairs_lose_only_a_known_stone_floor() {
        let stone = BlockState::default_of("stone").unwrap();
        for name in [
            "oak_door",
            "spruce_door",
            "iron_door",
            "copper_door",
            "exposed_copper_door",
            "weathered_copper_door",
            "oxidized_copper_door",
            "waxed_copper_door",
            "waxed_exposed_copper_door",
            "waxed_weathered_copper_door",
            "waxed_oxidized_copper_door",
        ] {
            let lower = door(name);
            let upper = lower.with("half", "upper");
            assert!(door_loses_known_floor(stone, Some(lower), upper));
            assert!(!door_loses_known_floor(BlockState::AIR, Some(lower), upper));
            assert!(!door_loses_known_floor(stone, None, upper));
            assert!(!door_loses_known_floor(stone, Some(lower), None));
            assert!(!door_loses_known_floor(stone, upper, Some(lower)));
            assert!(!door_loses_known_floor(
                stone,
                Some(lower),
                upper.unwrap().with("open", "false")
            ));
            assert!(!door_loses_known_floor(
                stone,
                Some(lower),
                upper.unwrap().with("hinge", "left")
            ));
        }
        let copper = door("copper_door");
        assert!(!door_loses_known_floor(
            stone,
            Some(copper),
            door("waxed_copper_door").with("half", "upper")
        ));
    }

    #[test]
    fn both_halves_click_and_toggle_only_open_for_supported_doors() {
        for name in [
            "oak_door",
            "spruce_door",
            "birch_door",
            "jungle_door",
            "acacia_door",
            "dark_oak_door",
            "crimson_door",
            "warped_door",
            "mangrove_door",
            "bamboo_door",
            "cherry_door",
            "pale_oak_door",
            "copper_door",
            "exposed_copper_door",
            "weathered_copper_door",
            "oxidized_copper_door",
            "waxed_copper_door",
            "waxed_exposed_copper_door",
            "waxed_weathered_copper_door",
            "waxed_oxidized_copper_door",
        ] {
            let lower = door(name);
            let upper = lower.with("half", "upper").unwrap();
            let closed_lower = lower.with("open", "false").unwrap();
            let closed_upper = upper.with("open", "false").unwrap();
            let closed = Some([(LOWER, closed_lower), (UPPER, closed_upper)]);
            assert_eq!(
                toggle_door(LOWER, lower, |p| (p == UPPER).then_some(upper)),
                closed
            );
            assert_eq!(
                toggle_door(UPPER, upper, |p| (p == LOWER).then_some(lower)),
                closed
            );
            assert_eq!(
                toggle_door(UPPER, closed_upper, |p| (p == LOWER).then_some(closed_lower)),
                Some([(LOWER, lower), (UPPER, upper)])
            );
        }
    }

    #[test]
    fn unsupported_malformed_missing_and_y_overflow_are_not_edits() {
        let lower = door("oak_door");
        let upper = lower.with("half", "upper").unwrap();
        for other in [
            None,
            Some(BlockState(u16::MAX)),
            Some(lower),
            door("spruce_door").with("half", "upper"),
            upper.with("facing", "east"),
            upper.with("hinge", "left"),
            upper.with("open", "false"),
            upper.with("powered", "false"),
        ] {
            assert_eq!(toggle_door(LOWER, lower, |_| other), None);
        }
        for state in [door("iron_door"), BlockState::AIR, BlockState(u16::MAX)] {
            assert_eq!(toggle_door(LOWER, state, |_| panic!("unexpected lookup")), None);
        }
        for (height, state) in [(i32::MAX, lower), (i32::MIN, upper)] {
            assert_eq!(
                toggle_door(BlockPos::new(0, height, 0), state, |_| panic!(
                    "unexpected lookup"
                )),
                None
            );
        }
    }
    #[test]
    fn wooden_door_preserves_manual_open_on_no_edge_and_updates_both_halves_on_real_edge() {
        let lower = BlockPos::new(4, 8, 4);
        let upper = lower.relative(Direction::Up);
        let source_pos = upper.relative(Direction::East);
        let base = BlockState::parse("oak_door[half=lower,facing=west,hinge=right,powered=false,open=true]")
            .unwrap();
        let top = base.with("half", "upper").unwrap();
        let lookup = |p, source| {
            Some(if p == lower {
                base
            } else if p == upper {
                top
            } else if p == source_pos && source {
                BlockState::default_of("redstone_block").unwrap()
            } else {
                BlockState::AIR
            })
        };
        assert_eq!(binary_wood_power(lower, base, |p| lookup(p, false)), None);
        let edits = binary_wood_power(upper, top, |p| lookup(p, true)).unwrap();
        assert_eq!(
            edits,
            [
                (lower, base.with("powered", "true").unwrap()),
                (upper, top.with("powered", "true").unwrap())
            ]
        );
        assert_eq!(
            binary_wood_power(lower, base, |p| if p == upper { None } else { lookup(p, true) }),
            None
        );
        let down = binary_wood_power(lower, edits[0].1, |p| {
            if p == lower {
                Some(edits[0].1)
            } else if p == upper {
                Some(edits[1].1)
            } else {
                lookup(p, false)
            }
        })
        .unwrap();
        assert_eq!(
            down,
            [
                (lower, base.with("open", "false").unwrap()),
                (upper, top.with("open", "false").unwrap())
            ]
        );
    }

    #[test]
    fn exact_adjacent_levers_drive_both_matching_halves_without_changing_door_geometry() {
        let lower = BlockPos::new(4, 8, 4);
        let upper = lower.relative(Direction::Up);
        let lever = BlockState::parse("lever[face=floor,powered=true]").unwrap();
        let lever_off = lever.with("powered", "false").unwrap();
        for name in ["iron_door", "oak_door"] {
            let iron = name == "iron_door";
            let raised = door(name);
            let raised_top = raised.with("half", "upper").unwrap();
            let shut = raised
                .with("powered", "false")
                .unwrap()
                .with("open", "false")
                .unwrap();
            let shut_top = shut.with("half", "upper").unwrap();
            let manual_closed = raised.with("open", "false").unwrap();
            for half in [lower, upper] {
                let side = half.relative(Direction::East);
                let read = |current: BlockState, source: BlockState| {
                    move |p| {
                        Some(if p == lower {
                            current
                        } else if p == upper {
                            current.with("half", "upper").unwrap()
                        } else if p == side {
                            source
                        } else {
                            BlockState::AIR
                        })
                    }
                };
                assert_eq!(
                    door_pair_direct_power(
                        lower,
                        shut,
                        !iron,
                        DoorPowerSources::default(),
                        |_, _, _| Some(0),
                        read(shut, lever)
                    ),
                    Some([(lower, raised), (upper, raised_top)])
                );
                assert_eq!(
                    door_pair_direct_power(
                        upper,
                        raised_top,
                        !iron,
                        DoorPowerSources::default(),
                        |_, _, _| Some(0),
                        read(raised, lever_off)
                    ),
                    Some([(lower, shut), (upper, shut_top)])
                );
                assert_eq!(
                    door_pair_direct_power(
                        lower,
                        manual_closed,
                        !iron,
                        DoorPowerSources::default(),
                        |_, _, _| Some(0),
                        read(manual_closed, lever)
                    ),
                    iron.then_some([(lower, raised), (upper, raised_top)])
                );
                assert_eq!(
                    door_pair_direct_power(
                        lower,
                        raised,
                        !iron,
                        DoorPowerSources::default(),
                        |_, _, _| Some(0),
                        |p| (p != side).then(|| read(raised, lever_off)(p)).flatten()
                    ),
                    None
                );
            }
        }
    }

    #[test]
    fn iron_door_uses_both_validated_halves_and_refuses_unknown_falling_edge() {
        let lower = BlockPos::new(4, 8, 4);
        let upper = lower.relative(Direction::Up);
        let side = upper.relative(Direction::East);
        let door = BlockState::parse("iron_door[half=lower,facing=west,hinge=left,powered=false,open=false]")
            .unwrap();
        let top = door.with("half", "upper").unwrap();
        let redstone = BlockState::default_of("redstone_block").unwrap();
        let open = door
            .with("powered", "true")
            .unwrap()
            .with("open", "true")
            .unwrap();
        let open_top = open.with("half", "upper").unwrap();
        let read = |p| {
            Some(if p == lower {
                door
            } else if p == upper {
                top
            } else if p == side {
                redstone
            } else {
                BlockState::AIR
            })
        };
        assert_eq!(
            binary_iron_power(upper, top, read),
            Some([(lower, open), (upper, open_top)])
        );
        assert_eq!(
            binary_iron_power(lower, door, |p| if p == upper { None } else { read(p) }),
            None
        );
        let off = |p| {
            Some(if p == lower {
                open
            } else if p == upper {
                open_top
            } else {
                BlockState::AIR
            })
        };
        assert_eq!(
            binary_iron_power(lower, open, off),
            Some([(lower, door), (upper, top)])
        );
        assert_eq!(
            binary_iron_power(lower, open, |p| (p != side).then(|| off(p)).flatten()),
            None
        );
        let edge = BlockPos::new(0, 8, 4);
        let edge_upper = edge.relative(Direction::Up);
        assert!(
            binary_iron_power(edge, door, |p| {
                assert_eq!(p.chunk(), edge.chunk());
                Some(if p == edge {
                    door
                } else if p == edge_upper {
                    top
                } else {
                    BlockState::AIR
                })
            })
            .is_none()
        );
    }
}
