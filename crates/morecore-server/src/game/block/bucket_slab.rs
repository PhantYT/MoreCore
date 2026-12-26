//! A narrowly authenticated vertical bucket hit on one supported waterlogged block.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub fn aimed_dry_block(
    eye: [f64; 3],
    pitch: f32,
    loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockPos, BlockState)> {
    aimed_transition(eye, pitch, true, false, loaded)
}

pub fn aimed_wet_block(
    eye: [f64; 3],
    pitch: f32,
    allow_campfire: bool,
    loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockPos, BlockState)> {
    aimed_transition(eye, pitch, false, allow_campfire, loaded)
}

fn aimed_transition(
    eye: [f64; 3],
    pitch: f32,
    fill: bool,
    allow_campfire: bool,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockPos, BlockState)> {
    if pitch != 90.0
        || !eye
            .into_iter()
            .all(|coordinate| coordinate.is_finite() && coordinate.abs() < 3e7)
    {
        return None;
    }
    let [x, y, z] = eye;
    let (x, z) = (x.floor() as i32, z.floor() as i32);
    // Include a full-height slab face exactly at the reach boundary.
    let last_y = (y - 5.0 - 1e-9).floor() as i32;
    for cy in (last_y..=y.floor() as i32).rev() {
        let pos = BlockPos::new(x, cy, z);
        let hit = loaded(pos).filter(|s| s.is_valid())?;
        if hit.is_air() {
            continue;
        }
        if hit.get("waterlogged") != Some(if fill { "false" } else { "true" }) {
            return None;
        }
        let top = match hit.block().name {
            "stone_slab" | "oak_slab" => match hit.get("type") {
                Some("top") => 1.0,
                Some("bottom") if !fill => f64::from(8.0_f32 / 9.0),
                Some("bottom") => 0.5,
                _ => return None,
            },
            "rail" if matches!(hit.get("shape"), Some("north_south" | "east_west")) => {
                let below = loaded(pos.relative(Direction::Down))?;
                if super::place::known_rail_floor(below) != Some(true) {
                    return None;
                }
                // A fill hit clips the flat rail outline; empty-bucket use
                // instead reaches the source fluid above that low outline.
                if fill {
                    2.0 / 16.0
                } else {
                    f64::from(8.0_f32 / 9.0)
                }
            }
            // The empty bucket clips source water above the campfire's outline.
            "campfire" | "soul_campfire" if allow_campfire && !fill => f64::from(8.0_f32 / 9.0),
            _ if !fill => {
                let dry = hit.with("waterlogged", "false")?;
                let supported = if super::place::is_known_lantern(hit) {
                    let below = loaded(pos.relative(Direction::Down))?;
                    super::place::dry_lantern_uses_support(dry, below, Direction::Up)
                } else if hit.block().name == "sea_pickle" {
                    let below = loaded(pos.relative(Direction::Down))?;
                    super::place::dry_sea_pickle_uses_support(dry, below, Direction::Up)
                } else if hit.block().name.ends_with("_sign") && hit.get("rotation").is_some() {
                    let below = loaded(pos.relative(Direction::Down))?;
                    super::place::dry_standing_sign_uses_support(dry, below, Direction::Up)
                } else if hit.get("lit") == Some("false")
                    && morecore_data::block_has_tag(hit.block_id(), "candles")
                {
                    let below = loaded(pos.relative(Direction::Down))?;
                    super::place::dry_floor_candle_uses_support(dry, below, Direction::Up)
                } else {
                    false
                };
                if !supported {
                    return None;
                }
                // A vertical bucket clips the source fluid above these small
                // outlines. The checked column has open air above the source.
                f64::from(8.0_f32 / 9.0)
            }
            _ => return None,
        };
        let distance = y - (f64::from(cy) + top);
        return (0.0..=5.0)
            .contains(&distance)
            .then(|| {
                hit.with("waterlogged", if fill { "true" } else { "false" })
                    .map(|next| (pos, next))
            })
            .flatten();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_oak_single_slab_transitions_keep_the_half_and_reject_double() {
        let p = BlockPos::new(4, 3, 5);
        let eye = [4.5, 6.0, 5.5];
        for half in ["bottom", "top"] {
            let dry = BlockState::parse(&format!("oak_slab[type={half},waterlogged=false]")).unwrap();
            let wet = dry.with("waterlogged", "true").unwrap();
            assert_eq!(
                aimed_dry_block(eye, 90.0, |q| Some(if q == p { dry } else { BlockState::AIR })),
                Some((p, wet))
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    wet
                } else {
                    BlockState::AIR
                })),
                Some((p, dry))
            );
        }
        let double = BlockState::parse("oak_slab[type=double,waterlogged=false]").unwrap();
        assert_eq!(
            aimed_dry_block(eye, 90.0, |q| Some(if q == p { double } else { BlockState::AIR })),
            None
        );
    }

    #[test]
    fn lower_slab_drain_reaches_the_water_surface_not_just_the_outline() {
        let p = BlockPos::new(0, 3, 0);
        let surface = f64::from(p.y) + f64::from(8.0_f32 / 9.0);
        let eye = [0.5, surface + 5.0, 0.5];
        for name in ["stone_slab", "oak_slab"] {
            let wet = BlockState::parse(&format!("{name}[type=bottom,waterlogged=true]")).unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let read = |state| move |q| Some(if q == p { state } else { BlockState::AIR });
            assert_eq!(aimed_wet_block(eye, 90.0, false, read(wet)), Some((p, dry)));
            assert_eq!(
                aimed_wet_block([0.5, eye[1] + 0.01, 0.5], 90.0, false, read(wet)),
                None
            );
            assert_eq!(aimed_dry_block(eye, 90.0, read(dry)), None);
            assert_eq!(aimed_dry_block([0.5, 8.5, 0.5], 90.0, read(dry)), Some((p, wet)));
        }
    }

    #[test]
    fn contained_candle_drain_respects_source_height_and_preserves_exact_stack() {
        let p = BlockPos::new(0, 3, 0);
        let floor = BlockPos::new(0, 2, 0);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let source_top = f64::from(p.y) + f64::from(8.0_f32 / 9.0);
        let eye = [0.5, source_top + 5.0, 0.5];
        for name in ["candle", "red_candle"] {
            for count in 1..=4 {
                let wet = parse(&format!("{name}[candles={count},lit=false,waterlogged=true]"));
                let dry = wet.with("waterlogged", "false").unwrap();
                let lookup = |q| {
                    Some(if q == p {
                        wet
                    } else if q == floor {
                        parse("stone")
                    } else {
                        BlockState::AIR
                    })
                };
                assert_eq!(aimed_wet_block(eye, 90.0, false, lookup), Some((p, dry)));
                assert_eq!(
                    aimed_wet_block([0.5, eye[1] + 0.01, 0.5], 90.0, false, lookup),
                    None
                );
                assert_eq!(aimed_wet_block(eye, 89.0, false, lookup), None);
                assert_eq!(
                    aimed_wet_block(eye, 90.0, false, |q| (q != floor).then(|| lookup(q).unwrap())),
                    None
                );
                assert_eq!(
                    aimed_wet_block(eye, 90.0, false, |q| {
                        if q.y == 4 { Some(parse("glass")) } else { lookup(q) }
                    }),
                    None
                );
                for invalid in [dry, wet.with("lit", "true").unwrap(), parse("red_candle_cake")] {
                    assert_eq!(
                        aimed_wet_block(eye, 90.0, false, |q| {
                            if q == p { Some(invalid) } else { lookup(q) }
                        }),
                        None
                    );
                }
            }
        }
    }

    #[test]
    fn contained_floor_lantern_drain_keeps_its_finish_and_refuses_hanging_or_blocked() {
        let p = BlockPos::new(0, 3, 0);
        let floor = p.relative(Direction::Down);
        let eye = [0.5, 6.0, 0.5];
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for name in ["lantern", "soul_lantern", "waxed_oxidized_copper_lantern"] {
            let wet = parse(&format!("{name}[waterlogged=true,hanging=false]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let stone = parse("stone");
            let lookup = |q| {
                Some(if q == p {
                    wet
                } else if q == floor {
                    stone
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(aimed_wet_block(eye, 90.0, false, lookup), Some((p, dry)));
            assert_eq!(aimed_wet_block(eye, 80.0, false, lookup), None);
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == p {
                        wet.with("hanging", "true")
                    } else {
                        lookup(q)
                    }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == floor { None } else { lookup(q) }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == floor {
                        Some(parse("stone_slab[type=bottom]"))
                    } else {
                        lookup(q)
                    }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == p.relative(Direction::Up) {
                        Some(stone)
                    } else {
                        lookup(q)
                    }
                }),
                None
            );
        }
    }

    #[test]
    fn contained_pickle_drain_preserves_cluster_size_and_checks_known_floor() {
        let p = BlockPos::new(0, 3, 0);
        let floor = p.relative(Direction::Down);
        let eye = [0.5, 6.0, 0.5];
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for count in 1..=4 {
            let wet = parse(&format!("sea_pickle[pickles={count},waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let stone = parse("stone");
            let lookup = |q| {
                Some(if q == p {
                    wet
                } else if q == floor {
                    stone
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(aimed_wet_block(eye, 90.0, false, lookup), Some((p, dry)));
            assert_eq!(aimed_wet_block(eye, 85.0, false, lookup), None);
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == p { Some(dry) } else { lookup(q) }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == floor { None } else { lookup(q) }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == floor {
                        Some(parse("stone_slab[type=bottom]"))
                    } else {
                        lookup(q)
                    }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| {
                    if q == p.relative(Direction::Up) {
                        Some(stone)
                    } else {
                        lookup(q)
                    }
                }),
                None
            );
        }
    }

    #[test]
    fn contained_standing_sign_drain_keeps_exact_wood_and_rotation() {
        let p = BlockPos::new(0, 3, 0);
        let floor = p.relative(Direction::Down);
        let eye = [0.5, 6.0, 0.5];
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        for name in ["oak_sign", "spruce_sign"] {
            for i in [0, 7, 15] {
                let wet = parse(&format!("{name}[rotation={i},waterlogged=true]"));
                let dry = wet.with("waterlogged", "false").unwrap();
                let lookup = |q| {
                    Some(if q == p {
                        wet
                    } else if q == floor {
                        stone
                    } else {
                        BlockState::AIR
                    })
                };
                assert_eq!(aimed_wet_block(eye, 90.0, false, lookup), Some((p, dry)));
                assert_eq!(aimed_wet_block(eye, 80.0, false, lookup), None);
                assert_eq!(
                    aimed_wet_block(eye, 90.0, false, |q| {
                        if q == floor {
                            Some(parse("stone_slab[type=bottom]"))
                        } else {
                            lookup(q)
                        }
                    }),
                    None
                );
                assert_eq!(
                    aimed_wet_block(eye, 90.0, false, |q| {
                        if q == floor { None } else { lookup(q) }
                    }),
                    None
                );
            }
        }
        for other in [
            "oak_wall_sign[waterlogged=true]",
            "oak_hanging_sign[waterlogged=true]",
        ] {
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    parse(other)
                } else if q == floor {
                    stone
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }

    #[test]
    fn exact_flat_rail_has_outline_for_fill_and_source_surface_for_drain() {
        let p = BlockPos::new(0, 3, 0);
        let floor = p.relative(Direction::Down);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let fill_eye = [0.5, 8.125, 0.5];
        let drain_eye = [0.5, f64::from(p.y) + f64::from(8.0_f32 / 9.0) + 5.0, 0.5];
        for shape in ["east_west", "north_south"] {
            let dry = parse(&format!("rail[shape={shape},waterlogged=false]"));
            let wet = dry.with("waterlogged", "true").unwrap();
            let lookup = |q, state| {
                Some(if q == p {
                    state
                } else if q == floor {
                    stone
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(
                aimed_dry_block(fill_eye, 90.0, |q| lookup(q, dry)),
                Some((p, wet))
            );
            assert_eq!(aimed_dry_block(drain_eye, 90.0, |q| lookup(q, dry)), None);
            assert_eq!(
                aimed_wet_block(drain_eye, 90.0, false, |q| lookup(q, wet)),
                Some((p, dry))
            );
            assert_eq!(
                aimed_wet_block(drain_eye, 90.0, false, |q| {
                    if q == floor { None } else { lookup(q, wet) }
                }),
                None
            );
        }
        for other in [
            "rail[shape=ascending_east]",
            "rail[shape=north_west]",
            "powered_rail",
        ] {
            let dry = parse(other).with("waterlogged", "false").unwrap();
            assert_eq!(
                aimed_dry_block(fill_eye, 90.0, |q| Some(if q == p {
                    dry
                } else if q == floor {
                    stone
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }

    #[test]
    fn contained_campfire_drain_keeps_exact_facing_signal_and_extinguished_state() {
        let p = BlockPos::new(0, 3, 0);
        let surface = f64::from(p.y) + f64::from(8.0_f32 / 9.0);
        let eye = [0.5, surface + 5.0, 0.5];
        for name in ["campfire", "soul_campfire"] {
            let wet = BlockState::parse(&format!(
                "{name}[facing=east,signal_fire=true,lit=false,waterlogged=true]"
            ))
            .unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let loaded = |q| Some(if q == p { wet } else { BlockState::AIR });
            assert_eq!(aimed_wet_block(eye, 90.0, true, loaded), Some((p, dry)));
            assert_eq!(aimed_wet_block(eye, 90.0, false, loaded), None);
            let beyond = [0.5, eye[1].next_up(), 0.5];
            assert_eq!(aimed_wet_block(beyond, 90.0, true, loaded), None);
            let above = p.relative(Direction::Up);
            assert_eq!(
                aimed_wet_block(eye, 90.0, true, |q| {
                    if q == above {
                        BlockState::default_of("glass")
                    } else {
                        loaded(q)
                    }
                }),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, true, |q| Some(if q == p {
                    dry
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }

    #[test]
    fn extracting_contained_water_keeps_the_exact_slab_half() {
        let p = BlockPos::new(4, 3, 5);
        let eye = [4.5, 6.0, 5.5];
        for half in ["bottom", "top"] {
            let wet = BlockState::parse(&format!("stone_slab[type={half},waterlogged=true]")).unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    wet
                } else {
                    BlockState::AIR
                })),
                Some((p, dry))
            );
            assert_eq!(
                aimed_wet_block(eye, 90.0, false, |q| Some(if q == p {
                    dry
                } else {
                    BlockState::AIR
                })),
                None
            );
            assert_eq!(
                aimed_wet_block(eye, 0.0, false, |q| Some(if q == p {
                    wet
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }

    #[test]
    fn vertical_use_preserves_half_and_refuses_double_wet_unknown_and_occluded() {
        let p = BlockPos::new(4, 3, 5);
        let eye = [4.5, 6.0, 5.5];
        let bottom = BlockState::parse("stone_slab[type=bottom,waterlogged=false]").unwrap();
        let top = bottom.with("type", "top").unwrap();
        for dry in [bottom, top] {
            let wet = dry.with("waterlogged", "true").unwrap();
            let read = |q| Some(if q == p { dry } else { BlockState::AIR });
            assert_eq!(aimed_dry_block(eye, 90.0, read), Some((p, wet)));
            assert_eq!(aimed_dry_block(eye, 0.0, read), None);
            assert_eq!(aimed_dry_block(eye, 90.0, |_| None), None);
            assert_eq!(
                aimed_dry_block(eye, 90.0, |q| if q.y == 4 { Some(dry) } else { read(q) }),
                Some((BlockPos::new(4, 4, 5), wet))
            );
        }
        let read = |q| Some(if q == p { top } else { BlockState::AIR });
        assert!(aimed_dry_block([4.5, 9.0, 5.5], 90.0, read).is_some());
        assert_eq!(aimed_dry_block([4.5, 9.1, 5.5], 90.0, read), None);
        for b in [
            "stone",
            "stone_slab[type=double,waterlogged=false]",
            "stone_slab[type=bottom,waterlogged=true]",
        ] {
            let blocked = BlockState::parse(b).unwrap();
            assert_eq!(
                aimed_dry_block(eye, 90.0, |q| Some(if q.y == 4 {
                    blocked
                } else if q == p {
                    bottom
                } else {
                    BlockState::AIR
                })),
                None
            );
        }
    }
}
