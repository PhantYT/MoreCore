//! A small sealed source-water pocket can be absorbed atomically on dry sponge placement.

use std::collections::VecDeque;

use morecore_data::BlockState;
use morecore_types::{BlockPos, Dimension, Direction};
use rustc_hash::FxHashSet;

use super::concrete_contact::free_source;

const MAX_SOURCES: usize = 8;
const MAX_DEPTH: u8 = 6;

type MountSupport = fn(BlockState, BlockState, Direction) -> bool;

fn contained_decoration_mount(state: BlockState) -> Option<(Direction, MountSupport)> {
    use super::place::{
        dry_floor_candle_uses_support, dry_lantern_uses_support, dry_sea_pickle_uses_support,
        is_known_lantern,
    };
    if state.get("waterlogged") != Some("true") {
        return None;
    }
    if state.block().name == "sea_pickle" {
        Some((Direction::Up, dry_sea_pickle_uses_support))
    } else if is_known_lantern(state) {
        let face = match state.get("hanging") {
            Some("true") => Direction::Down,
            Some("false") => Direction::Up,
            _ => return None,
        };
        Some((face, dry_lantern_uses_support))
    } else if state.get("lit") == Some("false") && morecore_data::block_has_tag(state.block_id(), "candles") {
        Some((Direction::Up, dry_floor_candle_uses_support))
    } else {
        None
    }
}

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
            let replacement = if free_source(state) || state.block().name == "seagrass" {
                BlockState::AIR
            } else if state.block().name == "stone_slab"
                && state.get("waterlogged") == Some("true")
                && matches!(state.get("type"), Some("top" | "bottom"))
            {
                state.with("waterlogged", "false")?
            } else if state.block().name == "stone_stairs" && state.get("waterlogged") == Some("true") {
                if state.get("shape") != Some("straight") {
                    return None;
                }
                // Straight stone stairs have no support or block-entity state.
                state.with("waterlogged", "false")?
            } else if morecore_data::block_has_tag(state.block_id(), "chains")
                && state.get("waterlogged") == Some("true")
                && matches!(state.get("axis"), Some("x" | "y" | "z"))
            {
                // A free-standing chain retains its axis and copper finish.
                state.with("waterlogged", "false")?
            } else if (super::pane_connections::is_pane_or_bars(state)
                || matches!(
                    state.block().name,
                    "copper_grate"
                        | "exposed_copper_grate"
                        | "weathered_copper_grate"
                        | "oxidized_copper_grate"
                        | "waxed_copper_grate"
                        | "waxed_exposed_copper_grate"
                        | "waxed_weathered_copper_grate"
                        | "waxed_oxidized_copper_grate"
                ))
                && state.get("waterlogged") == Some("true")
            {
                // Panes, bars and grates stand without an attachment.
                // Draining alone keeps all connections and the exact corrosion/wax state.
                state.with("waterlogged", "false")?
            } else if state.block().name == "rail" && state.get("waterlogged") == Some("true") {
                if !matches!(state.get("shape"), Some("north_south" | "east_west")) {
                    return None;
                }
                let dry = state.with("waterlogged", "false")?;
                let floor = loaded(neighbor.relative(Direction::Down)).filter(|floor| floor.is_valid())?;
                if !super::place::isolated_rail_uses_floor(dry, floor, Direction::Up, false, |side, dy| {
                    let p = neighbor.relative(side).offset(0, dy, 0);
                    (p.chunk() == center.chunk()).then(|| loaded(p)).flatten()
                }) {
                    return None;
                }
                dry
            } else if state.get("waterlogged") == Some("true")
                && (state.block().name == "ladder" || super::place::is_amethyst_growth(state.block().name))
            {
                let out = Direction::ALL
                    .into_iter()
                    .find(|side| state.get("facing") == Some(side.name()))?;
                let wall = neighbor.relative(out.opposite());
                if wall.chunk() != center.chunk() {
                    return None;
                }
                let backing = loaded(wall).filter(|s| s.is_valid())?;
                // Reuse the exact support predicates for these waterlogged mounts.
                if state.block().name == "ladder" {
                    super::place::wet_ladder_after_support_loss(state, backing, out)?;
                } else {
                    super::place::wet_amethyst_after_full_face_loss(state, backing, out)?;
                }
                state.with("waterlogged", "false")?
            } else if state.get("waterlogged") == Some("true")
                && state.block().name.ends_with("_coral_wall_fan")
            {
                let out = Direction::ALL
                    .into_iter()
                    .find(|side| side.is_horizontal() && state.get("facing") == Some(side.name()))?;
                let wall = neighbor.relative(out.opposite());
                if wall.chunk() != center.chunk() {
                    return None;
                }
                let backing = loaded(wall)?;
                super::coral_decay::wall_coral_after_support_loss(state, backing, out)?;
                state.with("waterlogged", "false")?
            } else if state.get("waterlogged") == Some("true")
                && (state.block().name.ends_with("_coral") || state.block().name.ends_with("_coral_fan"))
            {
                let floor = loaded(neighbor.relative(Direction::Down))?;
                super::coral_decay::floor_coral_after_support_loss(state, floor, Direction::Up)?;
                state.with("waterlogged", "false")?
            } else if state.block().name == "hanging_roots" && state.get("waterlogged") == Some("true") {
                // Keep the roots in place; only a known stone ceiling proves
                // the dry result is still attached in this bounded pocket.
                let ceiling = loaded(neighbor.relative(Direction::Up)).filter(|s| s.is_valid())?;
                if ceiling.block().name != "stone" {
                    return None;
                }
                state.with("waterlogged", "false")?
            } else if state.block().name == "pointed_dripstone" && state.get("waterlogged") == Some("true") {
                let dry = state.with("waterlogged", "false")?;
                let floor = loaded(neighbor.relative(Direction::Down)).filter(|floor| floor.is_valid())?;
                if !super::place::isolated_stalagmite_uses_floor(dry, floor, Direction::Up, || {
                    loaded(neighbor.relative(Direction::Up))
                }) {
                    return None;
                }
                dry
            } else if matches!(state.block().name, "glow_lichen" | "sculk_vein")
                && state.get("waterlogged") == Some("true")
            {
                let mut attached = false;
                for side in Direction::ALL {
                    if state.get(side.name()) != Some("true") {
                        continue;
                    }
                    let support = neighbor.relative(side);
                    if support.chunk() != center.chunk() {
                        return None;
                    }
                    let backing = loaded(support).filter(|s| s.is_valid())?;
                    if backing.get("waterlogged") == Some("true")
                        || !super::place::known_full_attachment_face(backing, side.opposite())
                    {
                        return None;
                    }
                    attached = true;
                }
                if !attached {
                    return None;
                }
                state.with("waterlogged", "false")?
            } else if let Some((face, supported_on)) = contained_decoration_mount(state) {
                let dry = state.with("waterlogged", "false")?;
                let mount = loaded(neighbor.relative(face.opposite())).filter(|mount| mount.is_valid())?;
                if !supported_on(dry, mount, face) {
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
    fn exact_wet_candle_stack_contributes_one_source_without_changing_its_stack() {
        let start = BlockPos::new(8, 40, 8);
        let candle = start.relative(Direction::East);
        let floor = candle.relative(Direction::Down);
        let next = candle.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let stone = parse("stone");
        for count in 1..=4 {
            let wet = parse(&format!("red_candle[candles={count},waterlogged=true,lit=false]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let loaded = |p, candle_state, below| {
                if p == floor {
                    below
                } else if p == candle {
                    Some(candle_state)
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            };
            assert_eq!(
                absorb(start, |p| loaded(p, wet, Some(stone))),
                Some(vec![(candle, dry), (next, BlockState::AIR)])
            );
            let inconsistent = wet.with("lit", "true").unwrap();
            assert_eq!(absorb(start, |p| loaded(p, inconsistent, Some(stone))), None);
            assert_eq!(
                absorb(start, |p| loaded(p, parse("red_candle_cake"), Some(stone))),
                None
            );
            assert_eq!(absorb(start, |p| loaded(p, wet, None)), None);
        }
    }

    #[test]
    fn exact_wet_straight_rail_drains_only_on_known_isolated_track() {
        let start = BlockPos::new(8, 40, 8);
        let rail = start.relative(Direction::East);
        let floor = rail.relative(Direction::Down);
        let other = rail.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = parse("water[level=0]");
        let wet = parse("rail[shape=east_west,waterlogged=true]");
        let dry = wet.with("waterlogged", "false").unwrap();
        let plan = |track, support, beside| {
            absorb(start, |p| {
                if p == rail {
                    Some(track)
                } else if p == floor {
                    support
                } else if p == other {
                    beside
                } else {
                    Some(BlockState::AIR)
                }
            })
        };
        assert_eq!(
            plan(wet, Some(stone), Some(water)),
            Some(vec![(rail, dry), (other, BlockState::AIR)])
        );
        assert_eq!(plan(wet, Some(stone), Some(dry)), None);
        assert_eq!(plan(wet, None, Some(water)), None);
        for shape in ["ascending_east", "south_east"] {
            assert_eq!(
                plan(wet.with("shape", shape).unwrap(), Some(stone), Some(water)),
                None
            );
        }
    }

    #[test]
    fn exact_wet_ladder_drains_only_with_confirmed_stone_backing() {
        let start = BlockPos::new(8, 40, 8);
        let ladder = start.relative(Direction::East);
        let backing = ladder.relative(Direction::South);
        let next = ladder.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = parse("water[level=0]");
        let wet = parse("ladder[facing=north,waterlogged=true]");
        let dry = wet.with("waterlogged", "false").unwrap();
        let plan = |mounted, support| {
            absorb(start, |p| {
                if p == ladder {
                    Some(mounted)
                } else if p == backing {
                    support
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            })
        };
        assert_eq!(
            plan(wet, Some(stone)),
            Some(vec![(ladder, dry), (next, BlockState::AIR)])
        );
        assert_eq!(plan(wet, None), None);
        assert_eq!(plan(wet, Some(BlockState::AIR)), None);
        assert_eq!(plan(wet.with("facing", "south").unwrap(), Some(stone)), None);
    }

    #[test]
    fn exact_wet_wall_coral_drains_only_with_confirmed_backing() {
        let start = BlockPos::new(8, 40, 8);
        let fan = start.relative(Direction::East);
        let backing = fan.relative(Direction::South);
        let next = fan.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let wet = parse("brain_coral_wall_fan[facing=north,waterlogged=true]");
        let dry = wet.with("waterlogged", "false").unwrap();
        let plan = |mounted, support| {
            absorb(start, |p| {
                if p == fan {
                    Some(mounted)
                } else if p == backing {
                    support
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            })
        };
        for support in ["stone", "stone_slab[type=double]"] {
            assert_eq!(
                plan(wet, Some(parse(support))),
                Some(vec![(fan, dry), (next, BlockState::AIR)])
            );
        }
        assert_eq!(plan(wet, None), None);
        assert_eq!(plan(wet, Some(parse("stone_slab[type=top]"))), None);
        assert_eq!(
            plan(wet.with("facing", "south").unwrap(), Some(parse("stone"))),
            None
        );
    }

    #[test]
    fn exact_wet_floor_coral_drains_only_with_confirmed_floor() {
        let start = BlockPos::new(8, 40, 8);
        let coral = start.relative(Direction::East);
        let floor = coral.relative(Direction::Down);
        let next = coral.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let plan = |mounted, support| {
            absorb(start, |p| {
                if p == coral {
                    Some(mounted)
                } else if p == floor {
                    support
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            })
        };
        for name in ["brain_coral", "dead_fire_coral_fan"] {
            let wet = parse(name).with("waterlogged", "true").unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            for support in ["stone", "stone_slab[type=top]", "stone_slab[type=double]"] {
                assert_eq!(
                    plan(wet, Some(parse(support))),
                    Some(vec![(coral, dry), (next, BlockState::AIR)])
                );
            }
            assert_eq!(plan(wet, None), None);
            assert_eq!(plan(wet, Some(parse("stone_slab[type=bottom]"))), None);
            assert_eq!(
                plan(wet, Some(parse("stone_slab[type=top,waterlogged=true]"))),
                None
            );
        }
    }

    #[test]
    fn exact_wet_hanging_lantern_drains_only_with_confirmed_ceiling() {
        let start = BlockPos::new(8, 40, 8);
        let lamp = start.relative(Direction::East);
        let ceiling = lamp.relative(Direction::Up);
        let next = lamp.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = parse("water[level=0]");
        let wet = parse("waxed_oxidized_copper_lantern[hanging=true,waterlogged=true]");
        let dry = wet.with("waterlogged", "false").unwrap();
        let plan = |cap| {
            absorb(start, |p| {
                if p == lamp {
                    Some(wet)
                } else if p == ceiling {
                    cap
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            })
        };
        assert_eq!(
            plan(Some(stone)),
            Some(vec![(lamp, dry), (next, BlockState::AIR)])
        );
        assert_eq!(plan(Some(parse("stone_slab[type=top]"))), None);
        assert_eq!(plan(Some(BlockState::AIR)), None);
        assert_eq!(plan(None), None);
    }

    #[test]
    fn exact_wet_amethyst_growth_drains_only_with_confirmed_full_backing() {
        let start = BlockPos::new(8, 40, 8);
        let bud = start.relative(Direction::East);
        let cap = bud.relative(Direction::Up);
        let next = bud.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = parse("water[level=0]");
        for name in [
            "small_amethyst_bud",
            "medium_amethyst_bud",
            "large_amethyst_bud",
            "amethyst_cluster",
        ] {
            let wet = parse(&format!("{name}[facing=down,waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let plan = |mounted, support| {
                absorb(start, |p| {
                    if p == bud {
                        Some(mounted)
                    } else if p == cap {
                        support
                    } else if p == next {
                        Some(water)
                    } else {
                        Some(BlockState::AIR)
                    }
                })
            };
            assert_eq!(
                plan(wet, Some(stone)),
                Some(vec![(bud, dry), (next, BlockState::AIR)])
            );
            assert_eq!(plan(wet, Some(parse("stone_slab[type=top]"))), None);
            assert_eq!(plan(wet, None), None);
            assert_eq!(plan(wet.with("facing", "up").unwrap(), Some(stone)), None);
        }
    }

    #[test]
    fn wet_hanging_roots_drain_only_beneath_confirmed_stone() {
        let start = BlockPos::new(8, 40, 8);
        let roots = start.relative(Direction::East);
        let ceiling = roots.relative(Direction::Up);
        let next = roots.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let wet = parse("hanging_roots[waterlogged=true]");
        let dry = parse("hanging_roots[waterlogged=false]");
        let water = parse("water[level=0]");
        let plan = |mounted, support| {
            absorb(start, |p| {
                if p == roots {
                    Some(mounted)
                } else if p == ceiling {
                    support
                } else if p == next {
                    Some(water)
                } else {
                    Some(BlockState::AIR)
                }
            })
        };
        let stone = Some(parse("stone"));
        assert_eq!(
            plan(wet, stone),
            Some(vec![(roots, dry), (next, BlockState::AIR)])
        );
        assert_eq!(plan(dry, stone), None);
        for unsupported in ["air", "dirt", "stone_slab[type=top]"] {
            assert_eq!(plan(wet, Some(parse(unsupported))), None);
        }
        assert_eq!(plan(wet, None), None);
    }

    #[test]
    fn exact_wet_upright_dripstone_drains_only_with_confirmed_floor_and_clear_tip() {
        let start = BlockPos::new(8, 40, 8);
        let tip = start.relative(Direction::East);
        let floor = tip.relative(Direction::Down);
        let cap = tip.relative(Direction::Up);
        let next = tip.relative(Direction::East);
        let parse = |s| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = parse("water[level=0]");
        let wet = parse("pointed_dripstone[vertical_direction=up,thickness=tip,waterlogged=true]");
        let dry = wet.with("waterlogged", "false").unwrap();
        let air = Some(BlockState::AIR);
        let plan = |mounted, support, above| {
            absorb(start, |p| {
                if p == tip {
                    Some(mounted)
                } else if p == floor {
                    support
                } else if p == cap {
                    above
                } else if p == next {
                    Some(water)
                } else {
                    air
                }
            })
        };
        assert_eq!(
            plan(wet, Some(stone), air),
            Some(vec![(tip, dry), (next, BlockState::AIR)])
        );
        assert_eq!(plan(wet, None, air), None);
        assert_eq!(plan(wet, Some(stone), Some(dry)), None);
        assert_eq!(
            plan(wet.with("thickness", "tip_merge").unwrap(), Some(stone), air),
            None
        );
        assert_eq!(
            plan(wet.with("vertical_direction", "down").unwrap(), Some(stone), air),
            None
        );
    }

    #[test]
    fn exact_multiface_wet_growth_drains_only_with_all_confirmed_backing_faces() {
        let start = BlockPos::new(8, 40, 8);
        let growth = start.relative(Direction::East);
        let north = growth.relative(Direction::North);
        let south = growth.relative(Direction::South);
        let next = growth.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = parse("water[level=0]");
        for name in ["glow_lichen", "sculk_vein"] {
            let wet = parse(&format!("{name}[north=true,south=true,waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let plan = |mounted, support| {
                absorb(start, |p| {
                    if p == growth {
                        Some(mounted)
                    } else if p == north {
                        support
                    } else if p == south {
                        Some(stone)
                    } else if p == next {
                        Some(water)
                    } else {
                        Some(BlockState::AIR)
                    }
                })
            };
            assert_eq!(
                plan(wet, Some(stone)),
                Some(vec![(growth, dry), (next, BlockState::AIR)])
            );
            assert_eq!(plan(wet, Some(BlockState::AIR)), None);
            assert_eq!(
                plan(wet, Some(parse("stone_slab[type=double,waterlogged=true]"))),
                None
            );
            assert_eq!(plan(wet, None), None);
            assert_eq!(
                plan(
                    wet.with("north", "false")
                        .unwrap()
                        .with("south", "false")
                        .unwrap(),
                    Some(stone)
                ),
                None
            );
        }
    }

    #[test]
    fn exact_straight_stone_stairs_keep_half_and_orientation_when_drained() {
        let start = BlockPos::new(8, 40, 8);
        let stair = start.relative(Direction::East);
        let next = stair.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let plan = |step| {
            absorb(start, |p| {
                Some(if p == stair {
                    step
                } else if p == next {
                    water
                } else {
                    BlockState::AIR
                })
            })
        };
        for half in ["bottom", "top"] {
            for facing in ["north", "east", "south", "west"] {
                let wet = parse(&format!(
                    "stone_stairs[half={half},facing={facing},shape=straight,waterlogged=true]"
                ));
                let dry = wet.with("waterlogged", "false").unwrap();
                assert_eq!(plan(wet), Some(vec![(stair, dry), (next, BlockState::AIR)]));
                assert_eq!(plan(dry), None);
                assert_eq!(plan(wet.with("shape", "inner_left").unwrap()), None);
            }
        }
        assert_eq!(plan(parse("cobblestone_stairs[waterlogged=true]")), None);
    }

    #[test]
    fn exact_wet_chains_keep_axis_finish_and_admit_connected_water() {
        let start = BlockPos::new(8, 40, 8);
        let chain = start.relative(Direction::East);
        let next = chain.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let plan = |link| {
            absorb(start, |p| {
                Some(if p == chain {
                    link
                } else if p == next {
                    water
                } else {
                    BlockState::AIR
                })
            })
        };
        for kind in [
            "iron_chain",
            "copper_chain",
            "exposed_copper_chain",
            "weathered_copper_chain",
            "oxidized_copper_chain",
            "waxed_copper_chain",
            "waxed_exposed_copper_chain",
            "waxed_weathered_copper_chain",
            "waxed_oxidized_copper_chain",
        ] {
            for axis in ["x", "y", "z"] {
                let wet = parse(&format!("{kind}[axis={axis},waterlogged=true]"));
                let dry = wet.with("waterlogged", "false").unwrap();
                assert_eq!(
                    plan(wet),
                    Some(vec![(chain, dry), (next, BlockState::AIR)]),
                    "{kind} axis {axis}"
                );
                assert_eq!(plan(dry), None);
            }
        }
        assert_eq!(plan(parse("copper_trapdoor[waterlogged=true]")), None);
    }

    #[test]
    fn exact_wet_copper_grates_drain_without_changing_finish() {
        let start = BlockPos::new(8, 40, 8);
        let grate = start.relative(Direction::East);
        let next = grate.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let plan = |fixture| {
            absorb(start, |p| {
                Some(if p == grate {
                    fixture
                } else if p == next {
                    water
                } else {
                    BlockState::AIR
                })
            })
        };
        for name in [
            "copper_grate",
            "exposed_copper_grate",
            "weathered_copper_grate",
            "oxidized_copper_grate",
            "waxed_copper_grate",
            "waxed_exposed_copper_grate",
            "waxed_weathered_copper_grate",
            "waxed_oxidized_copper_grate",
        ] {
            let wet = parse(&format!("{name}[waterlogged=true]"));
            let dry = parse(&format!("{name}[waterlogged=false]"));
            assert_eq!(plan(wet), Some(vec![(grate, dry), (next, BlockState::AIR)]));
            assert_eq!(plan(dry), None);
        }
        assert_eq!(plan(parse("copper_trapdoor[waterlogged=true]")), None);
    }

    #[test]
    fn exact_wet_clear_pane_and_all_bars_keep_all_connections() {
        let start = BlockPos::new(8, 40, 8);
        let pane = start.relative(Direction::East);
        let next = pane.relative(Direction::East);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let water = parse("water[level=0]");
        let plan = |barrier| {
            absorb(start, |p| {
                Some(if p == pane {
                    barrier
                } else if p == next {
                    water
                } else {
                    BlockState::AIR
                })
            })
        };
        for name in [
            "glass_pane",
            "iron_bars",
            "copper_bars",
            "exposed_copper_bars",
            "weathered_copper_bars",
            "oxidized_copper_bars",
            "waxed_copper_bars",
            "waxed_exposed_copper_bars",
            "waxed_weathered_copper_bars",
            "waxed_oxidized_copper_bars",
        ] {
            for mask in 0..16 {
                let mut wet = parse(&format!("{name}[waterlogged=true]"));
                for (i, face) in ["north", "east", "south", "west"].into_iter().enumerate() {
                    wet = wet
                        .with(face, if mask & (1 << i) != 0 { "true" } else { "false" })
                        .unwrap();
                }
                let dry = wet.with("waterlogged", "false").unwrap();
                assert_eq!(plan(wet), Some(vec![(pane, dry), (next, BlockState::AIR)]));
                assert_eq!(plan(dry), None);
            }
        }
    }

    #[test]
    fn exact_wet_stained_panes_keep_their_color_and_connection_mask() {
        let start = BlockPos::new(8, 40, 8);
        let pane = start.relative(Direction::East);
        let next = pane.relative(Direction::East);
        let source = BlockState::parse("water[level=0]").unwrap();
        for color in [
            "white",
            "orange",
            "magenta",
            "light_blue",
            "yellow",
            "lime",
            "pink",
            "gray",
            "light_gray",
            "cyan",
            "purple",
            "blue",
            "brown",
            "green",
            "red",
            "black",
        ] {
            let wet = BlockState::parse(&format!(
                "{color}_stained_glass_pane[north=true,east=false,south=true,west=false,waterlogged=true]"
            ))
            .unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let read = |state, p| {
                Some(if p == pane {
                    state
                } else if p == next {
                    source
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(
                absorb(start, |p| read(wet, p)),
                Some(vec![(pane, dry), (next, BlockState::AIR)])
            );
            assert_eq!(absorb(start, |p| read(dry, p)), None);
            assert_eq!(
                absorb(start, |p| if p == next { None } else { read(wet, p) }),
                None
            );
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
