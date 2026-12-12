//! One small, fully loaded same-height component of ordinary dry rails.
use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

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
        if known(seed, pos.relative(Direction::Down), &mut loaded)?
            .block()
            .name
            != "stone"
        {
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

/// Only a two-cell dry straight pair on stone. Recompute from the adjacent
/// redstone blocks, not the rails' old powered bits, so the pair cannot latch.
pub(in crate::game) fn powered_pair(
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
    let mut second = None;
    for side in sides {
        let pos = seed.relative(side);
        let state = known(seed, pos, &mut loaded)?;
        if state.block_id() == initial.block_id()
            && state.get("shape") == initial.get("shape")
            && state.get("waterlogged") == Some("false")
        {
            if second.is_some() {
                return None;
            }
            second = Some((pos, state));
        }
    }
    let (other, second) = second?;
    let pair = [(seed, initial), (other, second)];
    let mut powered = false;
    for &(pos, _) in &pair {
        if known(seed, pos.relative(Direction::Down), &mut loaded)?
            .block()
            .name
            != "stone"
        {
            return None;
        }
        for side in Direction::ALL {
            let at = pos.relative(side);
            let state = known(seed, at, &mut loaded)?;
            if track(state) && !pair.iter().any(|&(member, _)| at == member) {
                return None;
            }
            if state.block().name == "redstone_block" {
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
    pair.into_iter()
        .filter(|&(_, state)| state.get("powered") != Some(desired))
        .map(|(pos, state)| Some((pos, state.with("powered", desired)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

    #[test]
    fn exact_two_powered_rails_share_only_real_local_source_and_never_latch() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let base = BlockPos::new(4, 5, 5);
        let second = base.relative(East);
        let beyond = second.relative(East);
        let south = second.relative(South);
        let stone = parse("stone");
        let expected = |rails: &[(BlockPos, BlockState)], unknown| {
            powered_pair(base, rails[0].1, |p| {
                if Some(p) == unknown {
                    return None;
                }
                Some(rails.iter().find(|&&(at, _)| at == p).map_or_else(
                    || if p.y == 4 { stone } else { BlockState::AIR },
                    |&(_, state)| state,
                ))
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
            assert_eq!(expected(&[(base, off), (second, off), (beyond, off)], None), None);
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
                Some(rails.iter().find(|&&(at, _)| at == pos).map_or_else(
                    || if pos.y == 4 { stone } else { BlockState::AIR },
                    |&(_, state)| state,
                ))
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
