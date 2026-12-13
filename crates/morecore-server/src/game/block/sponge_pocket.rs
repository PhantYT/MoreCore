//! A small sealed source-water pocket can be absorbed atomically on dry sponge placement.

use std::collections::VecDeque;

use morecore_data::BlockState;
use morecore_types::{BlockPos, Dimension, Direction};
use rustc_hash::FxHashSet;

use super::concrete_contact::free_source;

const MAX_SOURCES: usize = 8;
const MAX_DEPTH: u8 = 6;

/// Traverse only connected free still water, short seagrass and exact contained cells.
/// In an open/oversized pocket or at unknown terrain, change nothing.
pub fn absorb(
    center: BlockPos,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Vec<(BlockPos, BlockState)>> {
    let mut visit = VecDeque::from([(center, 0)]);
    let mut seen = FxHashSet::from_iter([center]);
    let mut sources = Vec::new();
    while let Some((pos, depth)) = visit.pop_front() {
        for direction in Direction::ALL {
            let neighbor = pos.relative(direction);
            if neighbor.chunk() != center.chunk() {
                return None;
            }
            if !seen.insert(neighbor) {
                continue;
            }
            let state = loaded(neighbor).filter(|s| s.is_valid())?;
            let floor_lantern =
                super::place::is_known_lantern(state) && state.get("hanging") == Some("false");
            let replacement = if free_source(state) || state.block().name == "seagrass" {
                BlockState::AIR
            } else if state.block().name == "stone_slab"
                && state.get("waterlogged") == Some("true")
                && matches!(state.get("type"), Some("top" | "bottom"))
            {
                state.with("waterlogged", "false")?
            } else if (floor_lantern || state.block().name == "sea_pickle")
                && state.get("waterlogged") == Some("true")
            {
                let dry = state.with("waterlogged", "false")?;
                let floor = loaded(neighbor.relative(Direction::Down)).filter(|floor| floor.is_valid())?;
                let supported = if floor_lantern {
                    super::place::dry_lantern_uses_support(dry, floor, Direction::Up)
                } else {
                    super::place::dry_sea_pickle_uses_support(dry, floor, Direction::Up)
                };
                if !supported {
                    // A possibly unsupported decoration is not a trusted
                    // part of the all-or-nothing pocket.
                    return None;
                }
                dry
            } else {
                continue;
            };
            if sources.len() == MAX_SOURCES || depth == MAX_DEPTH {
                return None;
            }
            sources.push((neighbor, replacement));
            visit.push_back((neighbor, depth + 1));
        }
    }
    (!sources.is_empty()).then_some(sources)
}

/// A placed wet sponge dries immediately in this server's only
/// ultrawarm dimension. No fluid or placement cascade is implied.
pub fn dry_after_placement(state: BlockState, dimension: Dimension) -> Option<BlockState> {
    (dimension == Dimension::Nether && state.is_valid() && state.block().name == "wet_sponge")
        .then(|| BlockState::default_of("sponge"))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_seagrass_counts_as_one_water_cell_but_tall_plants_are_not_admitted() {
        let start = BlockPos::new(8, 40, 8);
        let plant = start.relative(Direction::East);
        let water = plant.relative(Direction::East);
        let short = BlockState::default_of("seagrass").unwrap();
        let tall = BlockState::parse("tall_seagrass[half=lower]").unwrap();
        let source = BlockState::parse("water[level=0]").unwrap();
        let wet = |placed| {
            move |pos| {
                Some(if pos == plant {
                    placed
                } else if pos == water {
                    source
                } else {
                    BlockState::AIR
                })
            }
        };
        assert_eq!(
            absorb(start, wet(short)),
            Some(vec![(plant, BlockState::AIR), (water, BlockState::AIR)])
        );
        assert_eq!(absorb(start, wet(tall)), None);
        let unknown = |pos| (pos != water).then_some(if pos == plant { short } else { BlockState::AIR });
        assert_eq!(absorb(start, unknown), None);
    }

    #[test]
    fn exact_stone_slab_keeps_its_half_and_admits_connected_water_only_inside_bounds() {
        let start = BlockPos::new(8, 40, 8);
        let slab = start.relative(Direction::East);
        let source = slab.relative(Direction::East);
        let water = BlockState::parse("water[level=0]").unwrap();
        for half in ["top", "bottom"] {
            let wet = BlockState::parse(&format!("stone_slab[type={half},waterlogged=true]")).unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            assert_eq!(
                absorb(start, |p| Some(if p == slab {
                    wet
                } else if p == source {
                    water
                } else {
                    BlockState::AIR
                })),
                Some(vec![(slab, dry), (source, BlockState::AIR)])
            );
            assert!(
                absorb(start, |p| if p == source {
                    None
                } else if p == slab {
                    Some(wet)
                } else {
                    Some(BlockState::AIR)
                })
                .is_none()
            );
            assert!(
                absorb(start, |p| Some(if p == slab {
                    dry
                } else if p == source {
                    water
                } else {
                    BlockState::AIR
                }))
                .is_none()
            );
        }
    }

    #[test]
    fn wet_sea_pickles_count_as_one_source_without_removing_the_stack() {
        let start = BlockPos::new(8, 40, 8);
        let pickles = start.relative(Direction::East);
        let source = pickles.relative(Direction::East);
        let floor = pickles.relative(Direction::Down);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let stone = parse("stone");
        for count in 1..=4 {
            let wet = parse(&format!("sea_pickle[pickles={count},waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let loaded = |p, support| {
                if p == floor {
                    support
                } else if p == pickles {
                    Some(wet)
                } else if p == source {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            };
            assert_eq!(
                absorb(start, |p| loaded(p, Some(stone))),
                Some(vec![(pickles, dry), (source, BlockState::AIR)])
            );
            for invalid in [None, Some(parse("stone_slab[type=bottom]"))] {
                assert_eq!(absorb(start, |p| loaded(p, invalid)), None);
            }
            assert_eq!(
                absorb(start, |p| {
                    if p == pickles {
                        Some(dry)
                    } else {
                        loaded(p, Some(stone))
                    }
                }),
                None
            );
        }
    }

    #[test]
    fn exact_floor_lantern_counts_as_one_source_without_changing_finish() {
        let start = BlockPos::new(8, 40, 8);
        let lamp = start.relative(Direction::East);
        let floor = lamp.relative(Direction::Down);
        let next = lamp.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let stone = parse("stone");
        for name in ["lantern", "soul_lantern", "waxed_oxidized_copper_lantern"] {
            let wet = parse(&format!("{name}[waterlogged=true,hanging=false]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let loaded = |p, lamp_state, below| {
                if p == floor {
                    below
                } else if p == lamp {
                    Some(lamp_state)
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            };
            assert_eq!(
                absorb(start, |p| loaded(p, wet, Some(stone))),
                Some(vec![(lamp, dry), (next, BlockState::AIR)])
            );
            let hanging = wet.with("hanging", "true").unwrap();
            assert_eq!(absorb(start, |p| loaded(p, hanging, Some(stone))), None);
            assert_eq!(absorb(start, |p| loaded(p, dry, Some(stone))), None);
            assert_eq!(
                absorb(start, |p| loaded(p, wet, Some(parse("stone_slab[type=bottom]")))),
                None
            );
            assert_eq!(absorb(start, |p| loaded(p, wet, None)), None);
        }
    }

    #[test]
    fn exact_source_pocket_rejects_flow_unknown_chunk_and_oversize() {
        let start = BlockPos::new(8, 40, 8);
        let east = start.relative(Direction::East);
        let east2 = east.relative(Direction::East);
        let beyond = east2.relative(Direction::East);
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        assert_eq!(
            absorb(start, |p| Some(if p == east || p == east2 { water } else { wet })),
            Some(vec![(east, BlockState::AIR), (east2, BlockState::AIR)])
        );
        assert_eq!(
            absorb(start, |p| Some(if p == east || p == beyond {
                water
            } else {
                flowing
            })),
            Some(vec![(east, BlockState::AIR)])
        );
        assert_eq!(
            absorb(start, |p| if p == east2 {
                None
            } else if p == east {
                Some(water)
            } else {
                Some(wet)
            }),
            None
        );
        assert!(absorb(BlockPos::new(15, 40, 8), |_| Some(water)).is_none());
        assert_eq!(absorb(start, |_| Some(water)), None);
        assert_eq!(absorb(start, |_| Some(BlockState::AIR)), None);
    }
    #[test]
    fn wet_sponge_only_dries_on_nether_placement() {
        let wet = BlockState::default_of("wet_sponge").unwrap();
        let dry = BlockState::default_of("sponge");
        assert_eq!(dry_after_placement(wet, Dimension::Nether), dry);
        assert_eq!(dry_after_placement(wet, Dimension::Overworld), None);
        assert_eq!(dry_after_placement(wet, Dimension::End), None);
        assert_eq!(dry_after_placement(dry.unwrap(), Dimension::Nether), None);
        assert_eq!(dry_after_placement(BlockState(u16::MAX), Dimension::Nether), None);
    }
}
