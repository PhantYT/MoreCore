//! Bounded, read-only construction planning for a return Nether portal. This only plans a frame
//! and empty passage; the caller owns protection, entity occupancy, and atomic application.

use morecore_data::BlockState;
use morecore_types::BlockPos;
use rustc_hash::FxHashMap;

const HORIZONTAL: i32 = 4;
const VERTICAL: i32 = 8;
const BORDER: i32 = 29_999_984;

pub(super) struct ExitPlan {
    /// Lower first interior block; its center is directly above the new obsidian base.
    pub arrival: BlockPos,
    pub blocks: Vec<(BlockPos, BlockState)>,
}

#[derive(Clone, Copy)]
enum Axis {
    X,
    Z,
}

impl Axis {
    fn at(self, p: BlockPos, across: i32, up: i32, normal: i32) -> BlockPos {
        match self {
            Self::X => BlockPos::new(p.x + across, p.y + up, p.z + normal),
            Self::Z => BlockPos::new(p.x + normal, p.y + up, p.z + across),
        }
    }

    fn portal(self) -> BlockState {
        BlockState::parse(match self {
            Self::X => "nether_portal[axis=x]",
            Self::Z => "nether_portal[axis=z]",
        })
        .expect("built-in Nether portal state")
    }
}

fn air(s: BlockState) -> bool {
    matches!(s.block().name, "air" | "cave_air" | "void_air")
}

fn dry_foundation(s: BlockState) -> bool {
    // Until full collision data exists, accept known dry full natural blocks only. In particular,
    // a collision box alone would accept slabs, fences, magma, and waterlogged blocks.
    matches!(
        s.block().name,
        "bedrock"
            | "stone"
            | "cobblestone"
            | "deepslate"
            | "cobbled_deepslate"
            | "dirt"
            | "grass_block"
            | "coarse_dirt"
            | "rooted_dirt"
            | "podzol"
            | "mycelium"
            | "sandstone"
            | "red_sandstone"
            | "netherrack"
            | "basalt"
            | "blackstone"
            | "end_stone"
            | "obsidian"
            | "crying_obsidian"
            | "granite"
            | "andesite"
            | "diorite"
            | "tuff"
            | "calcite"
    )
}

fn candidate(center: BlockPos, axis: Axis, read: &mut impl FnMut(BlockPos) -> Option<BlockState>) -> bool {
    for across in -1..=2 {
        if !read(axis.at(center, across, -2, 0)).is_some_and(dry_foundation) {
            return false;
        }
    }
    for up in -1..=3 {
        for across in -1..=2 {
            // Validate untouched corners too, but do not require them to be vacant: no writes
            // land there. Their chunks must still be readable to keep the footprint local.
            let state = read(axis.at(center, across, up, 0));
            let corner = (up == -1 || up == 3) && (across == -1 || across == 2);
            if if corner {
                state.is_none()
            } else {
                !state.is_some_and(air)
            } {
                return false;
            }
        }
    }
    for normal in [-1, 1] {
        for across in 0..=1 {
            let below = read(axis.at(center, across, -1, normal));
            // Either walk out at the portal's feet or make a single-block step down to the
            // same natural floor supporting the frame. Never plan a platform over a void.
            if !below.is_some_and(dry_foundation)
                && !(below.is_some_and(air)
                    && read(axis.at(center, across, -2, normal)).is_some_and(dry_foundation))
            {
                return false;
            }
            for up in 0..=2 {
                if !read(axis.at(center, across, up, normal)).is_some_and(air) {
                    return false;
                }
            }
        }
    }
    true
}

pub(super) fn plan(
    center: BlockPos,
    min_y: i32,
    max_y: i32,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<ExitPlan> {
    let lowest = min_y.checked_add(2)?;
    let highest = max_y.checked_sub(3)?;
    if lowest > highest || center.x.unsigned_abs() > BORDER as u32 || center.z.unsigned_abs() > BORDER as u32
    {
        return None;
    }
    // Clamp a scaled source altitude to this world's usable range before the bounded search.
    let origin = BlockPos::new(center.x, center.y.clamp(lowest, highest), center.z);
    let mut offsets = Vec::new();
    for dy in -VERTICAL..=VERTICAL {
        for dz in -HORIZONTAL..=HORIZONTAL {
            for dx in -HORIZONTAL..=HORIZONTAL {
                offsets.push((dx * dx + dy * dy + dz * dz, dy.abs(), dy, dz, dx));
            }
        }
    }
    offsets.sort_unstable();
    // Bound actual world reads to the union of small candidate footprints, even on bad terrain.
    let mut memo = FxHashMap::default();
    let mut read = |p: BlockPos| {
        if p.x.unsigned_abs() > BORDER as u32
            || p.z.unsigned_abs() > BORDER as u32
            || !(min_y..=max_y).contains(&p.y)
        {
            return None;
        }
        // Unknown registry states are not confirmed terrain, even at an
        // untouched corner. Never send them into block classifiers.
        *memo
            .entry(p)
            .or_insert_with(|| read(p).filter(|state| state.is_valid()))
    };
    for (_, _, dy, dz, dx) in offsets {
        let Some(y) = origin
            .y
            .checked_add(dy)
            .filter(|y| (lowest..=highest).contains(y))
        else {
            continue;
        };
        let p = BlockPos::new(origin.x + dx, y, origin.z + dz);
        for axis in [Axis::X, Axis::Z] {
            if !candidate(p, axis, &mut read) {
                continue;
            }
            let obsidian = BlockState::parse("obsidian").expect("built-in frame state");
            let portal = axis.portal();
            let mut blocks = Vec::with_capacity(16);
            for up in -1..=3 {
                for across in -1..=2 {
                    let outer_row = up == -1 || up == 3;
                    let outer_column = across == -1 || across == 2;
                    if outer_row && outer_column {
                        continue;
                    }
                    let state = if outer_column || outer_row {
                        obsidian
                    } else {
                        portal
                    };
                    blocks.push((axis.at(p, across, up, 0), state));
                }
            }
            return Some(ExitPlan { arrival: p, blocks });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn constructs_complete_cornerless_frame_on_dry_flat_land() {
        let center = BlockPos::new(0, 65, 0);
        let mut probes = HashSet::new();
        let result = plan(center, 0, 127, |p| {
            assert!(probes.insert(p), "query must only happen once per position");
            Some(if p.y <= 63 {
                block("netherrack")
            } else {
                BlockState::AIR
            })
        })
        .unwrap();
        assert_eq!(result.arrival, center);
        assert!(probes.len() < 60);
        assert_eq!(result.blocks.len(), 16);
        assert_eq!(
            result
                .blocks
                .iter()
                .filter(|(_, s)| *s == block("obsidian"))
                .count(),
            10
        );
        assert_eq!(
            result
                .blocks
                .iter()
                .filter(|(_, s)| *s == block("nether_portal[axis=x]"))
                .count(),
            6
        );
        for (p, _) in result.blocks {
            assert!(p.y > 63);
            assert!(p.z == 0);
        }
    }

    #[test]
    fn portal_exit_refuses_unrecognized_foundation_passage_and_untouched_corner() {
        let center = BlockPos::new(0, 65, 0);
        let invalid = BlockState(u16::MAX);
        assert!(!invalid.is_valid());
        for pos in [
            BlockPos::new(0, 63, 0),
            BlockPos::new(0, 65, 0),
            BlockPos::new(-1, 68, 0),
        ] {
            let terrain = |p: BlockPos| {
                Some(if p == pos {
                    invalid
                } else if p.y <= 63 {
                    block("netherrack")
                } else {
                    BlockState::AIR
                })
            };
            let (min, max) = (63, 68); // Exactly one candidate height.
            let expected = plan(center, min, max, |p| if p == pos { None } else { terrain(p) })
                .map(|plan| (plan.arrival, plan.blocks));
            let actual = plan(center, min, max, terrain).map(|plan| (plan.arrival, plan.blocks));
            assert_eq!(actual, expected);
            assert!(actual.is_some(), "unaffected candidate remains eligible");
        }
    }

    #[test]
    fn tries_z_when_x_is_obstructed_without_replacing_the_obstacle() {
        let center = BlockPos::new(0, 65, 0);
        let obstruction = BlockPos::new(2, 65, 0);
        let result = plan(center, 0, 127, |p| {
            Some(if p == obstruction || p.y <= 63 {
                block("stone")
            } else {
                BlockState::AIR
            })
        })
        .unwrap();
        assert_eq!(result.arrival, center);
        assert_eq!(
            result
                .blocks
                .iter()
                .filter(|(_, s)| *s == block("nether_portal[axis=z]"))
                .count(),
            6
        );
        assert!(result.blocks.iter().all(|(p, _)| p.x == 0 && *p != obstruction));
    }

    #[test]
    fn refuses_unsafe_support_or_read_failures_with_bounded_probes() {
        for floor in [
            "lava",
            "water",
            "magma_block",
            "oak_slab[type=bottom,waterlogged=true]",
            "air",
        ] {
            let mut reads = 0;
            let floor = block(floor);
            assert!(
                plan(BlockPos::new(0, 65, 0), 0, 127, |p| {
                    reads += 1;
                    Some(if p.y <= 63 { floor } else { BlockState::AIR })
                })
                .is_none()
            );
            assert!(reads < 5_000, "{reads} terrain reads");
        }
        assert!(
            plan(BlockPos::new(0, 65, 0), 0, 127, |p| {
                (p.x == 0 && p.z == 0).then(|| block("stone"))
            })
            .is_none()
        );
    }

    #[test]
    fn frame_stays_inside_world_bounds() {
        let p = BlockPos::new(BORDER, 500, -BORDER);
        let plan = plan(p, 0, 127, |p| {
            assert!(p.x.abs() <= BORDER && p.z.abs() <= BORDER);
            assert!((0..=127).contains(&p.y));
            Some(if p.y == 120 {
                block("stone")
            } else {
                BlockState::AIR
            })
        })
        .unwrap();
        assert_eq!(plan.arrival.y, 122);
        assert!(
            plan.blocks
                .iter()
                .all(|(p, _)| p.x.abs() <= BORDER && p.z.abs() <= BORDER)
        );
    }
}
