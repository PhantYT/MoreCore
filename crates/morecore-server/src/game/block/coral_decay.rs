//! Known dry full coral blocks, upright plants and mounted fans share a bounded vanilla tick delay.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub const DELAY: std::ops::Range<u64> = 60..100;

pub fn dry_replacement(
    pos: BlockPos,
    coral: BlockState,
    full_blocks: bool,
    floor_fans: bool,
    wall_fans: bool,
    upright_plants: bool,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !coral.is_valid() {
        return None;
    }
    let dead = match coral.block().name {
        "tube_coral_block" if full_blocks => "dead_tube_coral_block",
        "brain_coral_block" if full_blocks => "dead_brain_coral_block",
        "bubble_coral_block" if full_blocks => "dead_bubble_coral_block",
        "fire_coral_block" if full_blocks => "dead_fire_coral_block",
        "horn_coral_block" if full_blocks => "dead_horn_coral_block",
        "tube_coral_fan" if floor_fans => "dead_tube_coral_fan",
        "brain_coral_fan" if floor_fans => "dead_brain_coral_fan",
        "bubble_coral_fan" if floor_fans => "dead_bubble_coral_fan",
        "fire_coral_fan" if floor_fans => "dead_fire_coral_fan",
        "horn_coral_fan" if floor_fans => "dead_horn_coral_fan",
        "tube_coral_wall_fan" if wall_fans => "dead_tube_coral_wall_fan",
        "brain_coral_wall_fan" if wall_fans => "dead_brain_coral_wall_fan",
        "bubble_coral_wall_fan" if wall_fans => "dead_bubble_coral_wall_fan",
        "fire_coral_wall_fan" if wall_fans => "dead_fire_coral_wall_fan",
        "horn_coral_wall_fan" if wall_fans => "dead_horn_coral_wall_fan",
        "tube_coral" if upright_plants => "dead_tube_coral",
        "brain_coral" if upright_plants => "dead_brain_coral",
        "bubble_coral" if upright_plants => "dead_bubble_coral",
        "fire_coral" if upright_plants => "dead_fire_coral",
        "horn_coral" if upright_plants => "dead_horn_coral",
        _ => return None,
    };
    let needs_floor_or_wall = !dead.ends_with("_block");
    if needs_floor_or_wall && coral.get("waterlogged") != Some("false") {
        return None;
    }
    let mounting = if dead.ends_with("_wall_fan") {
        Some(
            Direction::ALL
                .into_iter()
                .find(|side| side.is_horizontal() && coral.get("facing") == Some(side.name()))?
                .opposite(),
        )
    } else if needs_floor_or_wall {
        Some(Direction::Down)
    } else {
        None
    };
    for side in Direction::ALL {
        let p = pos.relative(side);
        if p.chunk() != pos.chunk() {
            return None;
        }
        let state = loaded(p).filter(|s| s.is_valid())?;
        let known_mount = state.block().name == "stone"
            || (state.block().name == "stone_slab"
                && ((side == Direction::Down && matches!(state.get("type"), Some("top" | "double")))
                    || (side.is_horizontal() && state.get("type") == Some("double"))));
        if (mounting == Some(side) && !known_mount)
            || state.block().name == "water"
            || super::holds_water(state)
        {
            return None;
        }
    }
    let dead = BlockState::default_of(dead)?;
    if needs_floor_or_wall {
        let dry = dead.with("waterlogged", "false")?;
        if let Some(facing) = coral.get("facing") {
            dry.with("facing", facing)
        } else {
            Some(dry)
        }
    } else {
        Some(dead)
    }
}

/// Retire a wall coral fan from its broken known dry backing, preserving contained water.
pub(in crate::game) fn wall_coral_after_support_loss(
    coral: BlockState,
    support: BlockState,
    face: Direction,
) -> Option<BlockState> {
    if !face.is_horizontal()
        || !coral.is_valid()
        || !support.is_valid()
        || coral.get("facing") != Some(face.name())
        || !matches!(coral.get("waterlogged"), Some("true" | "false"))
    {
        return None;
    }
    let name = coral.block().name;
    if !matches!(
        name.strip_prefix("dead_").unwrap_or(name),
        "tube_coral_wall_fan"
            | "brain_coral_wall_fan"
            | "bubble_coral_wall_fan"
            | "fire_coral_wall_fan"
            | "horn_coral_wall_fan"
    ) {
        return None;
    }
    let backing = support.block().name == "stone"
        || (support.block().name == "stone_slab"
            && support.get("type") == Some("double")
            && support.get("waterlogged") == Some("false"));
    backing.then(|| super::remains_of(coral))
}

/// Retire an exact upright coral plant/fan from its broken known dry floor.
pub(in crate::game) fn floor_coral_after_support_loss(
    coral: BlockState,
    support: BlockState,
    face: Direction,
) -> Option<BlockState> {
    if face != Direction::Up
        || !coral.is_valid()
        || !support.is_valid()
        || !matches!(coral.get("waterlogged"), Some("true" | "false"))
    {
        return None;
    }
    let name = coral.block().name;
    let live_name = name.strip_prefix("dead_").unwrap_or(name);
    if !matches!(
        live_name,
        "tube_coral"
            | "brain_coral"
            | "bubble_coral"
            | "fire_coral"
            | "horn_coral"
            | "tube_coral_fan"
            | "brain_coral_fan"
            | "bubble_coral_fan"
            | "fire_coral_fan"
            | "horn_coral_fan"
    ) {
        return None;
    }
    let floor = support.block().name == "stone"
        || (support.block().name == "stone_slab"
            && matches!(support.get("type"), Some("top" | "double"))
            && support.get("waterlogged") == Some("false"));
    floor.then(|| super::remains_of(coral))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn older_kinds(
        pos: BlockPos,
        coral: BlockState,
        full_blocks: bool,
        floor_fans: bool,
        wall_fans: bool,
        loaded: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> Option<BlockState> {
        dry_replacement(pos, coral, full_blocks, floor_fans, wall_fans, false, loaded)
    }

    #[test]
    fn exact_wall_coral_break_uses_matching_horizontal_face_and_restores_water() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let wet = parse("brain_coral_wall_fan[facing=east,waterlogged=true]");
        let dry = parse("dead_horn_coral_wall_fan[facing=east,waterlogged=false]");
        for backing in [parse("stone"), parse("stone_slab[type=double]")] {
            assert_eq!(
                wall_coral_after_support_loss(wet, backing, Direction::East),
                Some(parse("water[level=0]"))
            );
            assert_eq!(
                wall_coral_after_support_loss(dry, backing, Direction::East),
                Some(BlockState::AIR)
            );
            for face in [
                Direction::West,
                Direction::North,
                Direction::South,
                Direction::Up,
                Direction::Down,
            ] {
                assert_eq!(wall_coral_after_support_loss(wet, backing, face), None);
            }
            assert_eq!(
                wall_coral_after_support_loss(parse("tube_coral_fan"), backing, Direction::East),
                None
            );
        }
        for backing in [
            "stone_slab[type=top]",
            "stone_slab[type=bottom]",
            "oak_slab[type=double]",
        ] {
            assert_eq!(
                wall_coral_after_support_loss(wet, parse(backing), Direction::East),
                None
            );
        }
    }

    #[test]
    fn exact_floor_coral_break_retains_only_its_contained_source() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let floor = parse("stone_slab[type=top,waterlogged=false]");
        let water = BlockState::parse("water[level=0]");
        for name in [
            "tube_coral",
            "brain_coral_fan",
            "dead_fire_coral",
            "dead_horn_coral_fan",
        ] {
            let wet = parse(&format!("{name}[waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            assert_eq!(floor_coral_after_support_loss(wet, floor, Direction::Up), water);
            assert_eq!(
                floor_coral_after_support_loss(dry, floor, Direction::Up),
                Some(BlockState::AIR)
            );
            assert_eq!(floor_coral_after_support_loss(wet, floor, Direction::East), None);
            assert_eq!(
                floor_coral_after_support_loss(wet, parse("stone_slab[type=bottom]"), Direction::Up),
                None
            );
            assert_eq!(
                floor_coral_after_support_loss(
                    wet,
                    floor.with("waterlogged", "true").unwrap(),
                    Direction::Up
                ),
                None
            );
        }
        for other in ["horn_coral_wall_fan", "bubble_coral_block", "seagrass"] {
            assert_eq!(
                floor_coral_after_support_loss(parse(other), floor, Direction::Up),
                None
            );
        }
    }

    #[test]
    fn exact_double_stone_slab_is_a_wall_coral_mount_on_any_horizontal_face() {
        let p = BlockPos::new(4, 10, 4);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let full = parse("stone_slab[type=double,waterlogged=false]");
        for out in Direction::ALL.into_iter().filter(|side| side.is_horizontal()) {
            let wet = parse(&format!(
                "brain_coral_wall_fan[facing={},waterlogged=true]",
                out.name()
            ));
            let dry = wet.with("waterlogged", "false").unwrap();
            let dead = BlockState::parse(&format!(
                "dead_brain_coral_wall_fan[facing={},waterlogged=false]",
                out.name()
            ));
            let mounted = |kind, s| {
                dry_replacement(p, kind, false, false, true, false, |at| {
                    Some(if at == p.relative(out.opposite()) {
                        s
                    } else {
                        BlockState::AIR
                    })
                })
            };
            assert_eq!(mounted(dry, full), dead);
            assert_eq!(mounted(wet, full), None);
            assert_eq!(mounted(dry, parse("stone_slab[type=bottom]")), None);
            assert_eq!(mounted(dry, parse("oak_slab[type=double]")), None);
            assert_eq!(mounted(dry, full.with("waterlogged", "true").unwrap()), None);
        }
    }

    #[test]
    fn exact_dry_stone_slab_top_supports_floor_corals_but_not_partial_wall_mounts() {
        let p = BlockPos::new(4, 10, 4);
        let floor = p.relative(Direction::Down);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let top = parse("stone_slab[type=top,waterlogged=false]");
        let bottom = parse("stone_slab[type=bottom,waterlogged=false]");
        let double = parse("stone_slab[type=double,waterlogged=false]");
        let wet_top = parse("stone_slab[type=top,waterlogged=true]");
        for (name, fan) in [("tube_coral", false), ("tube_coral_fan", true)] {
            let coral = parse(&format!("{name}[waterlogged=false]"));
            let dead = BlockState::parse(&format!("dead_{name}[waterlogged=false]"));
            let plan = |stone| {
                dry_replacement(p, coral, false, fan, false, !fan, |at| {
                    Some(if at == floor { stone } else { BlockState::AIR })
                })
            };
            assert_eq!(plan(top), dead);
            assert_eq!(plan(double), dead);
            assert_eq!(plan(bottom), None);
            assert_eq!(plan(wet_top), None);
            assert_eq!(plan(parse("oak_slab[type=top,waterlogged=false]")), None);
        }
        let wall = parse("tube_coral_wall_fan[facing=north,waterlogged=false]");
        assert_eq!(
            dry_replacement(p, wall, false, false, true, false, |at| {
                Some(if at == p.relative(Direction::South) {
                    top
                } else {
                    BlockState::AIR
                })
            }),
            None
        );
    }

    #[test]
    fn exact_dry_upright_coral_uses_its_own_gate_and_known_stone_floor() {
        let p = BlockPos::new(4, 10, 4);
        let floor = p.relative(Direction::Down);
        let side = p.relative(Direction::North);
        let pass = |sample| {
            Some(if sample == floor {
                BlockState::default_of("stone").unwrap()
            } else {
                BlockState::AIR
            })
        };
        for color in ["tube", "brain", "bubble", "fire", "horn"] {
            let wet = BlockState::parse(&format!("{color}_coral[waterlogged=true]")).unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let dead = BlockState::parse(&format!("dead_{color}_coral[waterlogged=false]"));
            assert_eq!(dry_replacement(p, dry, false, false, false, true, pass), dead);
            assert_eq!(dry_replacement(p, dry, true, true, true, false, pass), None);
            assert_eq!(dry_replacement(p, wet, false, false, false, true, pass), None);
            assert_eq!(
                dry_replacement(p, dry, false, false, false, true, |_| Some(BlockState::AIR)),
                None
            );
            assert_eq!(
                dry_replacement(p, dry, false, false, false, true, |cell| {
                    if cell == side {
                        BlockState::parse("stone_slab[waterlogged=true]")
                    } else {
                        pass(cell)
                    }
                }),
                None
            );
        }
    }

    #[test]
    fn wall_coral_stays_wall_mounted_faces_correctly_and_uses_its_own_option() {
        let p = BlockPos::new(4, 10, 4);
        for out in [Direction::North, Direction::West] {
            let wet = BlockState::parse(&format!(
                "fire_coral_wall_fan[facing={},waterlogged=true]",
                out.name()
            ))
            .unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let expected = BlockState::parse(&format!(
                "dead_fire_coral_wall_fan[facing={},waterlogged=false]",
                out.name()
            ));
            let loaded = |at| {
                Some(if at == p.relative(out.opposite()) {
                    BlockState::default_of("stone").unwrap()
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(older_kinds(p, dry, false, false, true, loaded), expected);
            assert_eq!(older_kinds(p, dry, false, true, false, loaded), None);
            assert_eq!(older_kinds(p, wet, false, false, true, loaded), None);
            assert_eq!(
                older_kinds(p, dry, false, false, true, |_| Some(BlockState::AIR)),
                None
            );
        }
    }

    #[test]
    fn dry_floor_fan_requires_its_option_exact_floor_and_no_contained_water() {
        let p = BlockPos::new(4, 10, 4);
        let wet = BlockState::parse("tube_coral_fan[waterlogged=true]").unwrap();
        let dry = wet.with("waterlogged", "false").unwrap();
        let dead = BlockState::parse("dead_tube_coral_fan[waterlogged=false]");
        let state = |sample| {
            if p.relative(Direction::Down) == sample {
                BlockState::default_of("stone")
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(older_kinds(p, dry, false, true, false, state), dead);
        assert_eq!(older_kinds(p, dry, true, false, false, state), None);
        assert_eq!(older_kinds(p, wet, false, true, false, state), None);
        assert_eq!(
            older_kinds(p, dry, false, true, false, |_| Some(BlockState::AIR)),
            None
        );
        assert_eq!(
            older_kinds(
                p,
                BlockState::default_of("tube_coral_wall_fan").unwrap(),
                false,
                true,
                false,
                state
            ),
            None
        );
    }

    #[test]
    fn only_a_known_dry_same_chunk_neighborhood_kills_a_full_coral() {
        let p = BlockPos::new(4, 10, 4);
        for family in ["brain", "fire", "tube", "bubble", "horn"] {
            let coral = BlockState::default_of(&format!("{family}_coral_block")).unwrap();
            let dead = BlockState::default_of(&format!("dead_{family}_coral_block"));
            assert_eq!(
                older_kinds(p, coral, true, false, false, |_| Some(BlockState::AIR)),
                dead
            );
            let below = p.relative(Direction::Down);
            for s in ["water[level=3]", "sea_pickle[pickles=2,waterlogged=true]"] {
                let wet = BlockState::parse(s);
                assert!(wet.is_some());
                assert_eq!(
                    older_kinds(p, coral, true, false, false, |pos| if pos == below {
                        wet
                    } else {
                        Some(BlockState::AIR)
                    }),
                    None
                );
            }
            assert_eq!(older_kinds(p, coral, true, false, false, |_| None), None);
            assert_eq!(
                older_kinds(BlockPos::new(0, 10, 1), coral, true, false, false, |_| Some(
                    BlockState::AIR
                )),
                None
            );
        }
    }
}
