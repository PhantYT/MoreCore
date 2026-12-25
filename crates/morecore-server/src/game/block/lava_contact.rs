//! A direct, known free-water contact may cool an exact lava source.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

use super::concrete_contact::{CONTACT_FACES, exposed_wet_stone_slab};

/// All represented free water levels cool lava, without simulating flow.
pub fn free_contact_water(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "water"
}

pub fn contact_water(state: BlockState, side: Direction) -> bool {
    side != Direction::Down
        && (free_contact_water(state) || (side.is_horizontal() && exposed_wet_stone_slab(state)))
}

pub fn product(lava: BlockState, allow_flowing: bool) -> Option<&'static str> {
    if !lava.is_valid() || lava.block().name != "lava" {
        return None;
    }
    match lava.get("level")? {
        "0" => Some("obsidian"),
        // Horizontal flow levels only. Falling flow is left unchanged.
        "1" | "2" | "3" | "4" | "5" | "6" | "7" if allow_flowing => Some("cobblestone"),
        _ => None,
    }
}

pub fn contact(
    pos: BlockPos,
    lava: BlockState,
    loaded: impl Fn(BlockPos) -> Option<BlockState>,
    allow_flowing: bool,
) -> Option<BlockState> {
    let output = product(lava, allow_flowing)?;
    if !CONTACT_FACES.into_iter().any(|side| {
        let neighbor = pos.relative(side);
        neighbor.chunk() == pos.chunk() && loaded(neighbor).is_some_and(|state| contact_water(state, side))
    }) {
        return None;
    }
    BlockState::default_of(output)
}

/// Only represented horizontal flow is convertible in this bounded pass.
pub fn horizontal_lava(state: BlockState) -> bool {
    state.is_valid()
        && state.block().name == "lava"
        && matches!(state.get("level"), Some("1" | "2" | "3" | "4" | "5" | "6" | "7"))
}

/// Basalt needs known soul soil beneath the flow and a lateral blue ice
/// block. Unknown terrain or competing water contact prevents this edit.
pub fn basalt_contact(
    pos: BlockPos,
    lava: BlockState,
    loaded: impl Fn(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !horizontal_lava(lava) {
        return None;
    }
    let soil = loaded(pos.relative(Direction::Down)).filter(|state| state.is_valid())?;
    if soil.block().name != "soul_soil" {
        return None;
    }
    let mut blue_ice = false;
    for face in CONTACT_FACES {
        let q = pos.relative(face);
        if q.chunk() != pos.chunk() {
            return None;
        }
        let neighbor = loaded(q).filter(|state| state.is_valid())?;
        if neighbor.block().name == "water" || super::holds_water(neighbor) {
            return None;
        }
        blue_ice |= face.is_horizontal() && neighbor.block().name == "blue_ice";
    }
    if !blue_ice {
        return None;
    }
    BlockState::default_of("basalt")?.with("axis", "y")
}

#[cfg(test)]
mod tests {
    use morecore_types::Direction::{Down, East, North, Up, West};

    use super::*;

    #[test]
    fn exact_lateral_contained_water_cools_sources_but_preserves_the_flow_gate() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let lava = parse("lava[level=0]");
        let flow = parse("lava[level=3]");
        for half in ["bottom", "top"] {
            let wet = parse(&format!("stone_slab[type={half},waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let read = |state, side| move |q| (q == p.relative(side)).then_some(state);
            for side in Direction::ALL {
                let lateral = side.is_horizontal();
                assert_eq!(
                    contact(p, lava, read(wet, side), false),
                    lateral.then(|| parse("obsidian"))
                );
                assert_eq!(contact(p, lava, read(dry, side), false), None);
                assert_eq!(contact(p, flow, read(wet, side), false), None);
                assert_eq!(
                    contact(p, flow, read(wet, side), true),
                    lateral.then(|| parse("cobblestone"))
                );
            }
        }
        let seam = BlockPos::new(15, 4, 8);
        assert_eq!(
            contact(
                seam,
                lava,
                |q| (q == seam.relative(East)).then(|| parse("stone_slab[type=top,waterlogged=true]")),
                false
            ),
            None
        );
    }

    #[test]
    fn exact_source_lava_requires_known_water_at_side_or_above() {
        let p = BlockPos::new(0, 4, 5);
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let lava_flow = BlockState::parse("lava[level=3]").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        let water_flow = BlockState::parse("water[level=3]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        let obsidian = BlockState::default_of("obsidian");
        for side in [Up, East] {
            assert_eq!(
                contact(p, lava, |q| (q == p.relative(side)).then_some(water), false),
                obsidian
            );
        }
        // Down is not a contact face and West is in a different chunk.
        for side in [Down, West] {
            assert_eq!(
                contact(p, lava, |q| (q == p.relative(side)).then_some(water), false),
                None
            );
        }
        assert_eq!(contact(p, lava_flow, |_| Some(water), false), None);
        assert_eq!(contact(p, lava, |_| Some(water_flow), false), obsidian);
        assert_eq!(contact(p, lava, |_| Some(wet), false), None);
        assert_eq!(contact(p, lava, |_| None, false), None);
    }
    #[test]
    fn basalt_contact_needs_exact_lateral_ice_and_soul_soil() {
        let p = BlockPos::new(4, 4, 5);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let lava = parse("lava[level=3]");
        let ice = parse("blue_ice");
        let soil = parse("soul_soil");
        let map = |ice_face: Direction, substrate: BlockState| {
            move |q| {
                Some(if q == p.relative(Down) {
                    substrate
                } else if q == p.relative(ice_face) {
                    ice
                } else {
                    BlockState::AIR
                })
            }
        };
        assert_eq!(
            basalt_contact(p, lava, map(North, soil)),
            Some(parse("basalt[axis=y]"))
        );
        assert_eq!(basalt_contact(p, lava, map(Up, soil)), None);
        assert_eq!(basalt_contact(p, lava, map(North, parse("soul_sand"))), None);
        for disallowed in [parse("lava[level=0]"), parse("lava[level=8]")] {
            assert_eq!(basalt_contact(p, disallowed, map(North, soil)), None);
        }
        for conflict in [
            None,
            Some(parse("water[level=3]")),
            Some(parse("stone_slab[type=top,waterlogged=true]")),
        ] {
            assert_eq!(
                basalt_contact(p, lava, |q| {
                    if q == p.relative(East) {
                        conflict
                    } else {
                        map(North, soil)(q)
                    }
                }),
                None
            );
        }
        let edge = BlockPos::new(15, 4, 5);
        assert_eq!(
            basalt_contact(edge, lava, |q| {
                Some(if q == edge.relative(Down) { soil } else { ice })
            }),
            None
        );
    }

    #[test]
    fn cooling_and_basalt_ignore_invalid_states_without_guessing_terrain() {
        let p = BlockPos::new(4, 4, 5);
        let invalid = BlockState(u16::MAX);
        let lava = BlockState::parse("lava[level=3]").unwrap();
        let soil = BlockState::default_of("soul_soil").unwrap();
        let ice = BlockState::default_of("blue_ice").unwrap();
        let water = BlockState::default_of("water").unwrap();
        assert_eq!(contact(p, invalid, |_| Some(water), true), None);
        assert_eq!(contact(p, lava, |_| Some(invalid), true), None);
        let terrain = |q| {
            if q == p.relative(Down) {
                soil
            } else if q == p.relative(North) {
                ice
            } else {
                BlockState::AIR
            }
        };
        assert_eq!(
            basalt_contact(p, lava, |q| Some(terrain(q))),
            BlockState::parse("basalt[axis=y]")
        );
        for direction in Direction::ALL {
            if direction == Direction::Down || CONTACT_FACES.contains(&direction) {
                assert_eq!(
                    basalt_contact(p, lava, |q| {
                        Some(if q == p.relative(direction) {
                            invalid
                        } else {
                            terrain(q)
                        })
                    }),
                    None,
                    "{direction:?} must not be interpreted as known terrain"
                );
            }
        }
    }

    #[test]
    fn horizontal_flow_is_separate_and_keeps_source_and_falling_behavior() {
        let p = BlockPos::new(4, 4, 5);
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let lava_flow = BlockState::parse("lava[level=3]").unwrap();
        let lava_falling = BlockState::parse("lava[level=8]").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        let water_flow = BlockState::parse("water[level=3]").unwrap();
        assert_eq!(
            contact(p, lava, |_| Some(water), true),
            BlockState::default_of("obsidian")
        );
        assert_eq!(
            contact(p, lava_flow, |_| Some(water), true),
            BlockState::default_of("cobblestone")
        );
        assert_eq!(contact(p, lava_flow, |_| Some(water), false), None);
        assert_eq!(
            contact(p, lava_flow, |_| Some(water_flow), true),
            BlockState::default_of("cobblestone")
        );
        assert_eq!(contact(p, lava_falling, |_| Some(water), true), None);
    }
    #[test]
    fn falling_free_water_cools_lava_only_on_existing_contact_faces() {
        let p = BlockPos::new(4, 9, 5);
        let source = BlockState::parse("lava[level=0]").unwrap();
        let flow = BlockState::parse("lava[level=7]").unwrap();
        let falling_lava = BlockState::parse("lava[level=8]").unwrap();
        for level in 0..=15 {
            let water = BlockState::parse(&format!("water[level={level}]")).unwrap();
            for side in Direction::ALL {
                let read = |q| (q == p.relative(side)).then_some(water);
                let visible = side != Down;
                assert_eq!(contact_water(water, side), visible);
                assert_eq!(
                    contact(p, source, read, false),
                    visible.then(|| BlockState::parse("obsidian").unwrap())
                );
                assert_eq!(
                    contact(p, flow, read, true),
                    visible.then(|| BlockState::parse("cobblestone").unwrap())
                );
                assert_eq!(contact(p, flow, read, false), None);
                assert_eq!(contact(p, falling_lava, read, true), None);
            }
        }
        assert!(!free_contact_water(BlockState(u16::MAX)));
    }
}
