//! A bounded farmland tick: plain water and known source-containing states supply moisture.
//! Dry farmland loses one point; no rain, trampling, or dirt conversion.

use morecore_data::BlockState;
use morecore_types::BlockPos;

const MOISTURE: [&str; 8] = ["0", "1", "2", "3", "4", "5", "6", "7"];
const MAX_MOISTURE: usize = MOISTURE.len() - 1;

/// Is this a canonical farmland block, regardless of its moisture?
pub(in crate::game) fn is_farmland(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "farmland"
}

/// Return a changed state only. Unknown water presence never dries a block,
/// and moisture-zero farmland is retained rather than converting to dirt.
pub(in crate::game) fn moisture_state(state: BlockState, water: Option<bool>) -> Option<BlockState> {
    let water = water?;
    if !is_farmland(state) {
        return None;
    }
    let raw = state.get("moisture")?;
    let old = MOISTURE.iter().position(|&value| value == raw)?;
    let next = if water {
        MAX_MOISTURE
    } else {
        old.saturating_sub(1)
    };
    if old == next {
        None
    } else {
        state.with("moisture", MOISTURE[next])
    }
}

/// Search the bounded 9×9 square at the farmland's Y and one Y above.
/// Known water, including contained source water, wins immediately; a negative result requires every
/// cell to be observed. Unknown or invalid cells are never assumed dry.
/// The reader owns chunk/load policy; this method performs at most 162 reads.
pub(in crate::game) fn nearby_water(
    pos: BlockPos,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<bool> {
    let mut unknown = false;
    for dy in 0..=1 {
        for dx in -4..=4 {
            for dz in -4..=4 {
                let observed = pos
                    .x
                    .checked_add(dx)
                    .zip(pos.y.checked_add(dy))
                    .zip(pos.z.checked_add(dz))
                    .and_then(|((x, y), z)| read(BlockPos::new(x, y, z)))
                    .filter(|state| state.is_valid());
                match observed {
                    Some(state) if state.block().name == "water" || super::holds_water(state) => {
                        return Some(true);
                    }
                    Some(_) => (),
                    None => unknown = true,
                }
            }
        }
    }
    (!unknown).then_some(false)
}

/// Cap the synchronous fanout to four distinct source cells per small direct
/// commit. It never schedules a replay or loads terrain for overflow.
pub(in crate::game) fn contact_sources(
    sources: impl Iterator<Item = BlockPos>,
) -> impl Iterator<Item = BlockPos> {
    let mut admitted = Vec::with_capacity(4);
    for pos in sources {
        if !admitted.contains(&pos) {
            admitted.push(pos);
            if admitted.len() == 4 {
                break;
            }
        }
    }
    admitted.into_iter()
}

/// Invert the supported hydration volume around a committed water source.
/// Only loaded candidates in the source chunk are queried by the caller.
pub(in crate::game) fn source_farmland(source: BlockPos) -> impl Iterator<Item = BlockPos> {
    (-1..=0).flat_map(move |dy| {
        (-4..=4).flat_map(move |dx| {
            (-4..=4).filter_map(move |dz| {
                let pos = BlockPos::new(
                    source.x.checked_add(dx)?,
                    source.y.checked_add(dy)?,
                    source.z.checked_add(dz)?,
                );
                (pos != source && pos.chunk() == source.chunk()).then_some(pos)
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn wet_resets_and_dry_decrements_each_exact_state_without_dirt_conversion() {
        let state = block("farmland");
        for (old, value) in MOISTURE.into_iter().enumerate() {
            let at = state.with("moisture", value).unwrap();
            assert!(is_farmland(at));
            let wet = (old != MAX_MOISTURE).then(|| state.with("moisture", MOISTURE[MAX_MOISTURE]).unwrap());
            let dry = old
                .checked_sub(1)
                .map(|p| state.with("moisture", MOISTURE[p]).unwrap());
            assert_eq!(moisture_state(at, Some(true)), wet);
            assert_eq!(moisture_state(at, Some(false)), dry);
            assert_eq!(moisture_state(at, None), None);
        }
        for state in [block("dirt"), BlockState::AIR, BlockState(u16::MAX)] {
            assert!(!is_farmland(state));
            assert_eq!(moisture_state(state, Some(true)), None);
            assert_eq!(moisture_state(state, Some(false)), None);
        }
    }

    #[test]
    fn water_box_includes_horizontal_diagonals_and_only_two_y_levels() {
        let pos = BlockPos::new(-16, 40, 15);
        for (dx, dy, dz, expected) in [
            (0, 0, 1, true),
            (4, 0, 4, true),
            (-4, 1, -4, true),
            (5, 0, 0, false),
            (-5, 1, -4, false),
            (0, 2, 0, false),
            (0, -1, 0, false),
        ] {
            let water = BlockPos::new(pos.x + dx, pos.y + dy, pos.z + dz);
            let observations = Cell::new(0);
            let actual = nearby_water(pos, |p| {
                observations.set(observations.get() + 1);
                Some(if p == water {
                    block("water[level=7]")
                } else {
                    BlockState::AIR
                })
            });
            assert_eq!(actual, Some(expected), "water offset {dx},{dy},{dz}");
            if expected {
                assert!(observations.get() <= 162);
            } else {
                assert_eq!(observations.get(), 162);
            }
        }
    }

    #[test]
    fn contained_water_hydrates_inside_the_same_exact_scan_bounds() {
        let root = BlockPos::new(13, 70, 5);
        let wet = block("stone_slab[type=bottom,waterlogged=true]");
        let dry = block("stone_slab[type=bottom,waterlogged=false]");
        for (x, y, z, expected) in [
            (4, 0, 0, true),
            (4, 1, 4, true),
            (5, 0, 0, false),
            (0, 2, 0, false),
        ] {
            let at = BlockPos::new(root.x + x, root.y + y, root.z + z);
            assert_eq!(
                nearby_water(root, |pos| Some(if pos == at { wet } else { dry })),
                Some(expected)
            );
        }
        let adjacent = BlockPos::new(root.x + 1, root.y, root.z);
        assert_eq!(
            nearby_water(root, |pos| (pos == adjacent).then_some(wet)),
            Some(true)
        );
        assert_eq!(nearby_water(root, |pos| (pos == adjacent).then_some(dry)), None);
        assert_eq!(
            nearby_water(root, |_| Some(block("water_cauldron[level=3]"))),
            Some(false)
        );
        assert_eq!(nearby_water(root, |_| Some(block("ice"))), Some(false));
    }

    #[test]
    fn unknown_cells_fail_dry_closed_but_do_not_hide_known_plain_water() {
        let pos = BlockPos::new(0, 70, 0);
        let water = BlockPos::new(4, 71, 4);
        assert_eq!(
            nearby_water(pos, |p| (p == water).then(|| block("water"))),
            Some(true)
        );
        assert_eq!(
            nearby_water(pos, |_| Some(block("oak_slab[waterlogged=false]"))),
            Some(false)
        );
        for fluid_host in ["seagrass", "tall_seagrass", "kelp", "kelp_plant", "bubble_column"] {
            assert_eq!(nearby_water(pos, |_| Some(block(fluid_host))), Some(true));
        }
        assert_eq!(nearby_water(pos, |_| Some(block("water[level=6]"))), Some(true));
        assert_eq!(nearby_water(pos, |_| Some(BlockState(u16::MAX))), None);
        assert_eq!(nearby_water(pos, |_| None), None);
        assert_eq!(
            nearby_water(BlockPos::new(i32::MAX, 70, 0), |_| Some(BlockState::AIR)),
            None
        );
    }
    #[test]
    fn source_hydration_fanout_is_same_chunk_and_caps_four_unique_sources() {
        let p = BlockPos::new(8, 40, 8);
        let cells = source_farmland(p).collect::<Vec<_>>();
        assert_eq!(cells.len(), 161);
        assert!(cells.contains(&BlockPos::new(12, 39, 12)));
        assert!(cells.contains(&BlockPos::new(4, 40, 4)));
        assert!(!cells.contains(&BlockPos::new(8, 41, 8)));
        assert!(!cells.contains(&BlockPos::new(13, 40, 8)));
        let edge = BlockPos::new(-16, 40, 8);
        assert!(source_farmland(edge).all(|pos| pos.chunk() == edge.chunk()));
        let mut input = vec![p, p];
        input.extend((1..=5).map(|dx| BlockPos::new(p.x + dx, p.y, p.z)));
        let accepted = contact_sources(input.into_iter()).collect::<Vec<_>>();
        assert_eq!(accepted.len(), 4);
        assert_eq!(accepted[3], BlockPos::new(p.x + 3, p.y, p.z));
        assert!(
            accepted
                .into_iter()
                .map(|pos| source_farmland(pos).count())
                .sum::<usize>()
                <= 644
        );
    }
}
