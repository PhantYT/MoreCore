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

#[cfg(test)]
mod tests {
    use super::*;
    use Direction::*;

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
