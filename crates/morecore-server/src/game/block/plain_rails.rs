//! One small, fully loaded same-height component of ordinary dry rails.
use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

use super::toggle_use::{ButtonPress, press_button};

const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::South,
    Direction::East,
    Direction::West,
];
const MAX_RAILS: usize = 3;

pub(in crate::game) fn plain_track(state: BlockState) -> bool {
    state.is_valid()
        && state.block().name == "rail"
        && state.get("waterlogged") == Some("false")
        && matches!(
            state.get("shape"),
            Some("north_south" | "east_west" | "north_east" | "north_west" | "south_east" | "south_west")
        )
}

fn track(state: BlockState) -> bool {
    matches!(
        state.block().name,
        "rail" | "powered_rail" | "detector_rail" | "activator_rail"
    )
}

fn known(
    seed: BlockPos,
    pos: BlockPos,
    loaded: &mut impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    (pos.chunk() == seed.chunk())
        .then(|| loaded(pos))
        .flatten()
        .filter(|state| state.is_valid())
}

pub(in crate::game) fn reconcile(
    seed: BlockPos,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Vec<(BlockPos, BlockState)>> {
    let initial = known(seed, seed, &mut loaded)?;
    if !plain_track(initial) {
        return None;
    }
    let mut component = vec![(seed, initial)];
    let mut index = 0;
    while let Some(&(pos, _)) = component.get(index) {
        index += 1;
        let floor = known(seed, pos.relative(Direction::Down), &mut loaded)?;
        if floor.get("waterlogged") == Some("true") || super::place::known_rail_floor(floor) != Some(true) {
            return None;
        }
        for side in SIDES {
            let neighbor = pos.relative(side);
            let adjacent = known(seed, neighbor, &mut loaded)?;
            for vertical in [Direction::Down, Direction::Up] {
                if track(known(seed, neighbor.relative(vertical), &mut loaded)?) {
                    return None; // Slopes and unsupported overlapping routes.
                }
            }
            if !track(adjacent) {
                continue;
            }
            if !plain_track(adjacent) {
                return None;
            }
            if !component.iter().any(|&(at, _)| at == neighbor) {
                if component.len() == MAX_RAILS {
                    return None;
                }
                component.push((neighbor, adjacent));
            }
        }
    }

    let mut edits = Vec::new();
    for &(pos, current) in &component {
        let shape = match SIDES.map(|side| component.iter().any(|&(at, _)| at == pos.relative(side))) {
            [false, false, false, false] => continue, // Unconnected track keeps its orientation.
            [true, false, false, false] | [false, true, false, false] | [true, true, false, false] => {
                "north_south"
            }
            [false, false, true, false] | [false, false, false, true] | [false, false, true, true] => {
                "east_west"
            }
            [true, false, true, false] => "north_east",
            [true, false, false, true] => "north_west",
            [false, true, true, false] => "south_east",
            [false, true, false, true] => "south_west",
            _ => return None,
        };
        let next = current.with("shape", shape)?;
        if next != current {
            edits.push((pos, next));
        }
    }
    edits.sort_unstable_by_key(|&(pos, _)| (pos.x, pos.y, pos.z));
    Some(edits)
}

/// Only two or three dry, straight, matching rails on known dry support. Recompute from
/// adjacent redstone blocks and active direct switches, not old powered bits.
pub(in crate::game) fn powered_line(
    seed: BlockPos,
    initial: BlockState,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Vec<(BlockPos, BlockState)>> {
    if !initial.is_valid()
        || !matches!(initial.block().name, "powered_rail" | "activator_rail")
        || initial.get("waterlogged") != Some("false")
    {
        return None;
    }
    let sides = match initial.get("shape")? {
        "north_south" => [Direction::North, Direction::South],
        "east_west" => [Direction::East, Direction::West],
        _ => return None,
    };
    let mut line = Vec::with_capacity(MAX_RAILS);
    line.push((seed, initial));
    for side in sides {
        let mut pos = seed.relative(side);
        loop {
            let state = known(seed, pos, &mut loaded)?;
            if state.block_id() != initial.block_id()
                || state.get("shape") != initial.get("shape")
                || state.get("waterlogged") != Some("false")
            {
                break;
            }
            if line.len() == MAX_RAILS {
                return None;
            }
            line.push((pos, state));
            pos = pos.relative(side);
        }
    }
    if line.len() < 2 {
        return None;
    }
    let mut powered = false;
    for &(pos, _) in &line {
        let floor = known(seed, pos.relative(Direction::Down), &mut loaded)?;
        if floor.get("waterlogged") == Some("true") || super::place::known_rail_floor(floor) != Some(true) {
            return None;
        }
        for side in Direction::ALL {
            let at = pos.relative(side);
            let state = known(seed, at, &mut loaded)?;
            if track(state) && !line.iter().any(|&(member, _)| at == member) {
                return None;
            }
            if state.block().name == "redstone_block"
                || (state.block().name == "lever" && state.get("powered") == Some("true"))
                || press_button(state) == Some(ButtonPress::AlreadyPowered)
            {
                powered = true;
            }
            if side.is_horizontal()
                && [Direction::Down, Direction::Up]
                    .into_iter()
                    .any(|vertical| known(seed, at.relative(vertical), &mut loaded).is_none_or(track))
            {
                return None;
            }
        }
    }
    let desired = if powered { "true" } else { "false" };
    line.into_iter()
        .filter(|&(_, state)| state.get("powered") != Some(desired))
        .map(|(pos, state)| Some((pos, state.with("powered", desired)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    #[test]
    fn both_local_rail_paths_use_the_existing_dry_rail_floor_predicate() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let start = BlockPos::new(6, 8, 6);
        let end = start.relative(East);
        let source = end.relative(East);
        let wrong_axis = parse("rail[shape=north_south,waterlogged=false]");
        let aligned = wrong_axis.with("shape", "east_west").unwrap();
        let off = parse("powered_rail[shape=east_west,powered=false,waterlogged=false]");
        let on = off.with("powered", "true").unwrap();
        for (floor, supported) in [
            ("stone", true),
            ("stone_slab[type=top,waterlogged=false]", true),
            (
                "oak_stairs[facing=north,half=top,shape=straight,waterlogged=false]",
                true,
            ),
            ("stone_slab[type=bottom,waterlogged=false]", false),
            ("stone_slab[type=top,waterlogged=true]", false),
            ("glass", false),
        ] {
            let read = |rail| {
                move |pos: BlockPos| {
                    Some(if pos == start || pos == end {
                        rail
                    } else if pos == source {
                        parse("redstone_block")
                    } else if pos.y == 7 {
                        parse(floor)
                    } else {
                        BlockState::AIR
                    })
                }
            };
            assert_eq!(
                reconcile(start, read(wrong_axis)),
                supported.then_some(vec![(start, aligned), (end, aligned)]),
                "{floor}"
            );
            assert_eq!(
                powered_line(start, off, read(off)),
                supported.then_some(vec![(start, on), (end, on)]),
                "{floor}"
            );
        }
    }

    #[test]
    fn exact_two_powered_rails_share_only_real_local_source_and_never_latch() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let base = BlockPos::new(4, 5, 5);
        let second = base.relative(East);
        let beyond = second.relative(East);
        let south = second.relative(South);
        let stone = parse("stone");
        let expected = |rails: &[(BlockPos, BlockState)], unknown| {
            powered_line(base, rails[0].1, |p| {
                if Some(p) == unknown {
                    return None;
                }
                Some(
                    rails
                        .iter()
                        .find(|&&(at, _)| at == p)
                        .map_or(if p.y == 4 { stone } else { BlockState::AIR }, |&(_, state)| {
                            state
                        }),
                )
            })
        };
        for name in ["powered_rail", "activator_rail"] {
            let off = parse(&format!(
                "{name}[shape=east_west,powered=false,waterlogged=false]"
            ));
            let on = off.with("powered", "true").unwrap();
            let source = parse("redstone_block");
            assert_eq!(
                expected(&[(base, off), (second, off), (beyond, source)], None),
                Some(vec![(base, on), (second, on)])
            );
            assert_eq!(
                expected(&[(base, on), (second, on)], None),
                Some(vec![(base, off), (second, off)])
            );
            assert_eq!(
                expected(&[(base, off), (second, off), (south, parse("rail"))], None),
                None
            );
            assert_eq!(
                expected(
                    &[(base, off), (second, off.with("shape", "north_south").unwrap())],
                    None
                ),
                None
            );
            assert_eq!(expected(&[(base, off), (second, off)], Some(beyond)), None);
        }
    }

    #[test]
    fn short_rail_line_follows_direct_lever_and_button_press_and_release() {
        let start = BlockPos::new(6, 8, 6);
        let end = start.relative(East);
        let switch = end.relative(North);
        let stone = BlockState::default_of("stone").unwrap();
        for name in ["powered_rail", "activator_rail"] {
            let off = BlockState::parse(&format!(
                "{name}[shape=east_west,powered=false,waterlogged=false]"
            ))
            .unwrap();
            let on = off.with("powered", "true").unwrap();
            for switch_name in ["lever", "stone_button", "oak_button"] {
                let inactive = BlockState::default_of(switch_name)
                    .unwrap()
                    .with("powered", "false")
                    .unwrap();
                let active = inactive.with("powered", "true").unwrap();
                let read = |rail, source| {
                    move |pos: BlockPos| {
                        Some(if pos == start || pos == end {
                            rail
                        } else if pos == switch {
                            source
                        } else if pos.y == 7 {
                            stone
                        } else {
                            BlockState::AIR
                        })
                    }
                };
                assert_eq!(
                    powered_line(start, off, read(off, active)),
                    Some(vec![(start, on), (end, on)])
                );
                assert_eq!(
                    powered_line(start, on, read(on, inactive)),
                    Some(vec![(start, off), (end, off)])
                );
            }
        }
    }

    #[test]
    fn exact_three_rail_line_propagates_and_clears_end_to_end_without_old_power() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for (axis, ahead, behind, branch) in [
            ("east_west", East, West, North),
            ("north_south", South, North, West),
        ] {
            let middle = BlockPos::new(8, 8, 8);
            let first = middle.relative(behind);
            let last = middle.relative(ahead);
            let end = last.relative(ahead);
            let side = middle.relative(branch);
            for name in ["powered_rail", "activator_rail"] {
                let dry = block(&format!("{name}[shape={axis},powered=false,waterlogged=false]"));
                let on = dry.with("powered", "true").unwrap();
                let simulate = |seed, states: [(BlockPos, BlockState); 3], extra, unknown| {
                    let initial = states.iter().find(|entry| entry.0 == seed).unwrap().1;
                    powered_line(seed, initial, |pos| {
                        if Some(pos) == unknown {
                            return None;
                        }
                        Some(
                            states
                                .iter()
                                .copied()
                                .chain(extra)
                                .find(|&(at, _)| at == pos)
                                .map(|(_, state)| state)
                                .unwrap_or_else(|| {
                                    if pos.y == 7 {
                                        block("stone")
                                    } else {
                                        BlockState::AIR
                                    }
                                }),
                        )
                    })
                };
                let unpowered = [(first, dry), (middle, dry), (last, dry)];
                let powered = [(first, on), (middle, on), (last, on)];
                let source = Some((end, block("redstone_block")));
                assert_eq!(simulate(first, unpowered, source, None), Some(powered.to_vec()));
                let mut middle_edits = simulate(middle, unpowered, source, None).unwrap();
                middle_edits.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
                assert_eq!(middle_edits, powered);
                assert_eq!(
                    simulate(last, powered, None, None),
                    Some(vec![(last, dry), (middle, dry), (first, dry)])
                );
                assert_eq!(simulate(first, powered, source, None), Some(Vec::new()));
                assert_eq!(simulate(first, unpowered, Some((end, dry)), None), None);
                assert_eq!(
                    simulate(first, unpowered, Some((side, block("rail"))), None),
                    None
                );
                assert_eq!(simulate(first, unpowered, source, Some(end)), None);
                let mut wet = unpowered;
                wet[1].1 = dry.with("waterlogged", "true").unwrap();
                assert_eq!(simulate(first, wet, source, None), None);
                let mut mixed = unpowered;
                mixed[1].1 = block("detector_rail");
                assert_eq!(simulate(first, mixed, source, None), None);
            }
        }
    }

    #[test]
    fn exact_three_track_component_curves_and_realigns_without_extending_scope() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let base = BlockPos::new(4, 5, 5);
        let east = base.relative(East);
        let turn = east.relative(North);
        let west = base.relative(West);
        let straight = parse("rail[shape=north_south,waterlogged=false]");
        let cross = straight.with("shape", "east_west").unwrap();
        let corner = straight.with("shape", "north_west").unwrap();
        let stone = parse("stone");
        let fixture = |rails: &[(BlockPos, BlockState)], seed, missing| {
            reconcile(seed, |pos| {
                if Some(pos) == missing {
                    return None;
                }
                Some(
                    rails
                        .iter()
                        .find(|&&(at, _)| at == pos)
                        .map_or(if pos.y == 4 { stone } else { BlockState::AIR }, |&(_, state)| {
                            state
                        }),
                )
            })
        };
        assert_eq!(
            fixture(&[(base, straight), (east, straight)], east, None),
            Some(vec![(base, cross), (east, cross)])
        );
        assert_eq!(
            fixture(&[(base, cross), (east, cross), (turn, straight)], turn, None),
            Some(vec![(east, corner)])
        );
        assert_eq!(
            fixture(&[(base, cross), (east, corner)], east, None),
            Some(vec![(east, cross)])
        );
        assert_eq!(
            fixture(
                &[(base, cross), (east, corner), (turn, straight), (west, straight)],
                west,
                None
            ),
            None
        );
        for blocked in [
            (turn, parse("powered_rail")),
            (turn, straight.with("waterlogged", "true").unwrap()),
            (turn.relative(Up), straight),
        ] {
            assert_eq!(
                fixture(&[(base, cross), (east, corner), blocked], east, None),
                None
            );
        }
        assert_eq!(fixture(&[(base, cross), (east, corner)], east, Some(turn)), None);
        let seam = BlockPos::new(15, 5, 5);
        assert_eq!(fixture(&[(seam, straight)], seam, None), None);
    }
}
