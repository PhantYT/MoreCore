//! Bounded, read-only scan of a rectangular Nether portal frame. The caller treats unreadable
//! cells as unavailable rather than air and applies all returned changes together.

use morecore_data::BlockState;
use morecore_types::BlockPos;
use rustc_hash::FxHashSet;

const MAX_SIZE: i32 = 21;

#[derive(Clone, Copy)]
enum Axis {
    X,
    Z,
}

impl Axis {
    fn offset(self, pos: BlockPos, across: i32, above: i32) -> Option<BlockPos> {
        Some(BlockPos::new(
            pos.x
                .checked_add(if matches!(self, Self::X) { across } else { 0 })?,
            pos.y.checked_add(above)?,
            pos.z
                .checked_add(if matches!(self, Self::Z) { across } else { 0 })?,
        ))
    }

    fn portal(self) -> BlockState {
        let state = match self {
            Self::X => "nether_portal[axis=x]",
            Self::Z => "nether_portal[axis=z]",
        };
        BlockState::parse(state).expect("canonical portal state")
    }
}

fn interior(state: BlockState) -> bool {
    matches!(
        state.block().name,
        "air" | "cave_air" | "void_air" | "fire" | "soul_fire"
    )
}

fn obsidian(state: BlockState) -> bool {
    state.block().name == "obsidian"
}

/// Keep the existing flint path intact. Creative charge use needs
/// no inventory transaction; Survival charge consumption stays out of scope.
pub(in super::super) fn portal_igniter(item: &str, creative: bool, count: i32, damage: u16) -> bool {
    item == "flint_and_steel"
        || (creative && item == "fire_charge" && super::soul_fire::is_igniter(item, count, damage))
}

/// Find a normal obsidian frame containing the proposed fire cell. The four corners may be
/// missing. Existing portal blocks are not treated as an empty rectangle to avoid partial fills.
pub(in super::super) fn ignition(
    pos: BlockPos,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Vec<(BlockPos, BlockState)>> {
    let mut read = |p| read(p).filter(|s| s.is_valid());
    if !interior(read(pos)?) {
        return None;
    }
    let mut bottom = pos;
    for _ in 1..MAX_SIZE {
        let below = Axis::X.offset(bottom, 0, -1)?;
        if !interior(read(below)?) {
            break;
        }
        bottom = below;
    }
    let hit_height = pos.y.checked_sub(bottom.y)?;
    for axis in [Axis::X, Axis::Z] {
        if let Some(bounds) = bounds(bottom, hit_height, axis, &mut read) {
            let (left, right, height) = bounds;
            let state = axis.portal();
            let mut changes = Vec::with_capacity(((right - left) * height) as usize);
            for y in 0..height {
                for across in left..right {
                    changes.push((axis.offset(bottom, across, y)?, state));
                }
            }
            return Some(changes);
        }
    }
    None
}

fn bounds(
    bottom: BlockPos,
    hit_height: i32,
    axis: Axis,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(i32, i32, i32)> {
    let mut state = |across, above| read(axis.offset(bottom, across, above)?);
    let edge = |step, state: &mut dyn FnMut(i32, i32) -> Option<BlockState>| {
        for n in 1..=MAX_SIZE {
            if !interior(state(n * step, 0)?) {
                return Some(n * step);
            }
        }
        None
    };
    let left_pillar = edge(-1, &mut state)?;
    let right_pillar = edge(1, &mut state)?;
    let first = left_pillar + 1;
    let width = right_pillar - first;
    if !(2..=MAX_SIZE).contains(&width) {
        return None;
    }
    for across in first..right_pillar {
        if !obsidian(state(across, -1)?) {
            return None;
        }
    }
    for y in 0..=MAX_SIZE {
        let mut blocks = (first..right_pillar).map(|across| state(across, y));
        let first_cell = blocks.next()??;
        if obsidian(first_cell) {
            if y >= 3 && hit_height < y && blocks.all(|block| block.is_some_and(obsidian)) {
                return Some((first, right_pillar, y));
            }
            return None;
        }
        if !interior(first_cell) || !blocks.all(|block| block.is_some_and(interior)) {
            return None;
        }
        if y == MAX_SIZE || !obsidian(state(left_pillar, y)?) || !obsidian(state(right_pillar, y)?) {
            return None;
        }
    }
    None
}

/// Interior cells connected to the removed frame member (or removed portal cell), excluding
/// that member itself. Search stays within the portal's plane, and an unavailable neighbor or
/// oversized component is rejected before the caller changes any block.
pub(in super::super) fn collapse(
    removed: BlockPos,
    state: BlockState,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Vec<BlockPos>> {
    const STEPS: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];
    if !state.is_valid() {
        return None;
    }
    let mut read = |p| read(p).filter(|s| s.is_valid());
    let frame = obsidian(state);
    let mut broken = Vec::new();
    for axis in [Axis::X, Axis::Z] {
        let portal = axis.portal();
        if !frame && state != portal {
            continue;
        }
        let mut visited = FxHashSet::default();
        visited.insert(removed);
        let mut pending = vec![removed];
        let mut portal_count = usize::from(!frame);
        while let Some(cell) = pending.pop() {
            for (across, above) in STEPS {
                let other = axis.offset(cell, across, above)?;
                if !visited.insert(other) || read(other)? != portal {
                    continue;
                }
                portal_count += 1;
                // Even if frame removal touched multiple valid components, refuse any
                // oversized scan rather than removing only part of what could be one portal.
                if portal_count > (MAX_SIZE * MAX_SIZE * 4) as usize {
                    return None;
                }
                pending.push(other);
                broken.push(other);
            }
        }
    }
    Some(broken)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashMap;

    fn frame(axis: Axis, width: i32, height: i32, pos: BlockPos) -> FxHashMap<BlockPos, BlockState> {
        let obsidian = BlockState::parse("obsidian").unwrap();
        let mut map = FxHashMap::default();
        for x in 0..width {
            for y in [-1, height] {
                map.insert(axis.offset(pos, x, y).unwrap(), obsidian);
            }
        }
        for y in 0..height {
            for x in [-1, width] {
                map.insert(axis.offset(pos, x, y).unwrap(), obsidian);
            }
        }
        map
    }

    #[test]
    fn creative_charge_is_an_exact_plain_stack_and_survival_is_not_admitted() {
        for count in [1, 3, 64] {
            assert!(portal_igniter("fire_charge", true, count, 0));
            assert!(!portal_igniter("fire_charge", false, count, 0));
            assert!(!portal_igniter("fire_charge", true, count, 1));
        }
        for count in [0, 65] {
            assert!(!portal_igniter("fire_charge", true, count, 0));
        }
        assert!(portal_igniter("flint_and_steel", false, 1, 8));
        assert!(!portal_igniter("blaze_powder", true, 1, 0));
    }

    #[test]
    fn cornerless_frames_work_in_both_axes_and_at_maximum_size() {
        let pos = BlockPos::new(-16, 10, 15);
        for axis in [Axis::X, Axis::Z] {
            for (width, height) in [(2, 3), (MAX_SIZE, MAX_SIZE)] {
                let map = frame(axis, width, height, pos);
                let top = axis.offset(pos, width - 1, height - 1).unwrap();
                let changes =
                    ignition(top, |p| Some(map.get(&p).copied().unwrap_or(BlockState::AIR))).unwrap();
                assert_eq!(changes.len(), (width * height) as usize);
                assert!(changes.contains(&(pos, axis.portal())));
                assert!(changes.contains(&(top, axis.portal())));
            }
        }
    }

    #[test]
    fn invalid_bounds_and_inaccessible_cells_do_not_partially_ignite() {
        let pos = BlockPos::new(0, 10, 0);
        for (width, height) in [(1, 3), (2, 2), (22, 3), (2, 22)] {
            let map = frame(Axis::X, width, height, pos);
            assert!(ignition(pos, |p| Some(map.get(&p).copied().unwrap_or(BlockState::AIR))).is_none());
        }
        let mut map = frame(Axis::X, 2, 3, pos);
        let side = Axis::X.offset(pos, -1, 1).unwrap();
        assert!(
            ignition(pos, |p| (p != side)
                .then(|| map.get(&p).copied().unwrap_or(BlockState::AIR)))
            .is_none()
        );
        let other = Axis::X.offset(pos, 1, 1).unwrap();
        map.insert(other, Axis::X.portal());
        assert!(ignition(pos, |p| Some(map.get(&p).copied().unwrap_or(BlockState::AIR))).is_none());
        map.remove(&other);
        map.insert(side, BlockState::parse("crying_obsidian").unwrap());
        assert!(ignition(pos, |p| Some(map.get(&p).copied().unwrap_or(BlockState::AIR))).is_none());
    }
    #[test]
    fn unknown_block_state_refuses_portal_ignition_and_collapse() {
        let pos = BlockPos::new(0, 10, 0);
        let invalid = BlockState(u16::MAX);
        let map = frame(Axis::X, 2, 3, pos);
        for unknown in [
            pos,
            pos.relative(morecore_types::Direction::Down),
            BlockPos::new(2, 11, 0),
        ] {
            let read = |p| {
                Some(if p == unknown {
                    invalid
                } else {
                    map.get(&p).copied().unwrap_or(BlockState::AIR)
                })
            };
            assert!(ignition(pos, read).is_none());
        }
        let removed = BlockPos::new(0, 9, 0);
        assert!(collapse(removed, invalid, |_| panic!("invalid origin read terrain")).is_none());
        let obsidian = BlockState::parse("obsidian").unwrap();
        let unreadable = BlockPos::new(-1, 10, 0);
        let read = |p| {
            Some(if p == unreadable {
                invalid
            } else if p == pos {
                Axis::X.portal()
            } else {
                BlockState::AIR
            })
        };
        assert!(collapse(removed, obsidian, read).is_none());
    }

    #[test]
    fn collapse_follows_only_connected_same_axis_cells_and_rejects_unknown_edges() {
        let removed = BlockPos::new(0, 9, 0);
        let obsidian = BlockState::parse("obsidian").unwrap();
        let portal_x = Axis::X.portal();
        let portal_z = Axis::Z.portal();
        let a = Axis::X.offset(removed, 0, 1).unwrap();
        let b = Axis::X.offset(removed, 1, 1).unwrap();
        let c = Axis::X.offset(removed, 1, 2).unwrap();
        let diagonal_or_disconnected = Axis::X.offset(removed, -1, 1).unwrap();
        let other_axis = Axis::X.offset(removed, 2, 1).unwrap();
        let map: FxHashMap<_, _> = [
            (a, portal_x),
            (b, portal_x),
            (c, portal_x),
            (other_axis, portal_z),
        ]
        .into_iter()
        .collect();
        let read = |p| Some(map.get(&p).copied().unwrap_or(BlockState::AIR));
        let out: FxHashSet<_> = collapse(removed, obsidian, read).unwrap().into_iter().collect();
        assert_eq!(out, [a, b, c].into_iter().collect());
        assert!(
            collapse(diagonal_or_disconnected, obsidian, |p| {
                // No face connects this corner to a portal when its one neighbor is moved diagonally.
                Some(if p == Axis::X.offset(diagonal_or_disconnected, 1, 1).unwrap() {
                    portal_x
                } else {
                    BlockState::AIR
                })
            })
            .unwrap()
            .is_empty()
        );
        assert_eq!(collapse(a, portal_x, read).unwrap().len(), 2);
        assert!(
            collapse(removed, obsidian, |p| if p == other_axis {
                None
            } else {
                read(p)
            })
            .is_none()
        );
    }
}
