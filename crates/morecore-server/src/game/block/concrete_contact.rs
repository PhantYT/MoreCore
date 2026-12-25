//! Same-chunk contact with known water; no fluid ticks or generation.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub const CONTACT_FACES: [Direction; 5] = [
    Direction::Up,
    Direction::North,
    Direction::South,
    Direction::East,
    Direction::West,
];

pub fn free_source(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "water" && state.get("level") == Some("0")
}

fn exposed_wet_slab(state: BlockState) -> bool {
    state.is_valid()
        && morecore_data::block_has_tag(state.block_id(), "slabs")
        && state.get("waterlogged") == Some("true")
        && matches!(state.get("type"), Some("bottom" | "top"))
}

pub(super) fn exposed_wet_stone_slab(state: BlockState) -> bool {
    exposed_wet_slab(state) && state.block().name == "stone_slab"
}

pub fn contact_source(state: BlockState) -> bool {
    free_source(state) || exposed_wet_stone_slab(state)
}

/// Any represented free water wets powder, including falling water.
/// This classifier does not admit fluid simulation or broaden lava cooling.
pub fn powder_free_water(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "water"
}

fn wet_lantern(state: BlockState) -> bool {
    super::place::is_known_lantern(state) && state.get("waterlogged") == Some("true")
}

fn wet_amethyst_growth(state: BlockState) -> bool {
    state.is_valid()
        && super::place::is_amethyst_growth(state.block().name)
        && state.get("waterlogged") == Some("true")
}

fn wet_candle(state: BlockState) -> bool {
    state.is_valid()
        && morecore_data::block_has_tag(state.block_id(), "candles")
        && state.get("waterlogged") == Some("true")
        && state.get("lit") == Some("false")
}

/// A changed cell that may supply concrete moisture. Deliberately separate
/// from the other fluid classifiers (including the lava cooling subset).
pub fn powder_water_source(state: BlockState) -> bool {
    powder_free_water(state)
        || exposed_wet_slab(state)
        || wet_lantern(state)
        || wet_amethyst_growth(state)
        || wet_candle(state)
}

/// The actual face of a changed neighbor that can wake nearby powder.
pub fn powder_contact_face(state: BlockState, side: Direction) -> bool {
    powder_free_water(state)
        // A top slab's lower face exposes water to the powder beneath it;
        // the lower slab instead presents a full solid lower face.
        || (exposed_wet_slab(state)
            && (side.is_horizontal() || (side == Direction::Up && state.get("type") == Some("top"))))
        || (side != Direction::Down && (wet_lantern(state) || wet_amethyst_growth(state) || wet_candle(state)))
}

pub fn harden(
    pos: BlockPos,
    powder: BlockState,
    replaced: Option<BlockState>,
    loaded: impl Fn(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !powder.is_valid() {
        return None;
    }
    let name = powder.block().name.strip_suffix("_powder")?;
    if !name.ends_with("_concrete") {
        return None;
    }
    (replaced.is_some_and(powder_free_water)
        || CONTACT_FACES.into_iter().any(|side| {
            let neighbor = pos.relative(side);
            neighbor.chunk() == pos.chunk()
                && loaded(neighbor).is_some_and(|state| powder_contact_face(state, side))
        }))
    .then(|| BlockState::default_of(name))
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concrete_contact_rejects_invalid_states_without_guessing_water_or_powder() {
        let p = BlockPos::new(8, 4, 8);
        let invalid = BlockState(u16::MAX);
        let powder = BlockState::parse("blue_concrete_powder").unwrap();
        let concrete = BlockState::parse("blue_concrete").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();

        assert!(!contact_source(invalid));
        assert!(!powder_water_source(invalid));
        assert_eq!(
            harden(p, invalid, Some(water), |_| panic!("unexpected read")),
            None
        );
        assert_eq!(harden(p, powder, Some(invalid), |_| Some(invalid)), None);
        assert_eq!(harden(p, powder, Some(water), |_| None), Some(concrete));
    }

    #[test]
    fn exact_waterlogged_stone_slab_hardens_exposed_faces_and_preserves_color() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let powder = parse("blue_concrete_powder");
        let blue = Some(parse("blue_concrete"));
        for half in ["bottom", "top"] {
            let wet = parse(&format!("stone_slab[type={half},waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            assert!(contact_source(wet));
            assert!(!contact_source(dry));
            for face in Direction::ALL {
                let read = |state| move |q| (q == p.relative(face)).then_some(state);
                assert_eq!(
                    harden(p, powder, None, read(wet)),
                    if face.is_horizontal() || (face == Direction::Up && half == "top") {
                        blue
                    } else {
                        None
                    }
                );
                assert_eq!(harden(p, powder, None, read(dry)), None);
            }
            assert_eq!(harden(p, powder, Some(wet), |_| None), None);
        }
    }

    #[test]
    fn registered_slab_water_hardens_powder_without_expanding_lava_cooling() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let powder = parse("purple_concrete_powder");
        let concrete = Some(parse("purple_concrete"));
        let slabs = morecore_data::block_tag("slabs").unwrap();
        assert!(slabs.len() > 1);
        for &id in slabs {
            let name = morecore_data::BLOCKS[id as usize].name;
            if name == "stone_slab" {
                continue;
            }
            for half in ["bottom", "top"] {
                let wet = parse(&format!("{name}[type={half},waterlogged=true]"));
                assert!(powder_water_source(wet));
                assert!(!contact_source(wet));
                for face in Direction::ALL {
                    let neighbor = |state| move |q| (q == p.relative(face)).then_some(state);
                    assert_eq!(
                        harden(p, powder, None, neighbor(wet)),
                        if face.is_horizontal() || (face == Direction::Up && half == "top") {
                            concrete
                        } else {
                            None
                        },
                        "{name} {half} {face:?}"
                    );
                    assert_eq!(
                        harden(
                            p,
                            powder,
                            None,
                            neighbor(wet.with("waterlogged", "false").unwrap())
                        ),
                        None
                    );
                }
                assert_eq!(harden(p, powder, Some(wet), |_| None), None);
            }
            assert!(!powder_water_source(parse(&format!(
                "{name}[type=double,waterlogged=true]"
            ))));
        }
    }

    #[test]
    fn exact_waterlogged_candle_supplies_powder_through_exposed_faces() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let powder = parse("red_concrete_powder");
        let concrete = Some(parse("red_concrete"));
        for name in ["candle", "red_candle"] {
            for count in 1..=4 {
                let wet = parse(&format!("{name}[candles={count},waterlogged=true,lit=false]"));
                let dry = wet.with("waterlogged", "false").unwrap();
                let inconsistent = wet.with("lit", "true").unwrap();
                assert!(powder_water_source(wet));
                assert!(!contact_source(wet));
                assert!(!powder_water_source(dry));
                assert!(!powder_water_source(inconsistent));
                for face in Direction::ALL {
                    let neighbor = p.relative(face);
                    assert_eq!(
                        harden(p, powder, None, |other| (neighbor == other).then_some(wet)),
                        if face == Direction::Down { None } else { concrete }
                    );
                }
            }
        }
        assert!(!powder_water_source(parse("red_candle_cake[lit=false]")));
    }

    #[test]
    fn only_a_wet_top_slab_exposes_water_directly_to_powder_below() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let powder = parse("red_concrete_powder");
        for (slab, accepts) in [
            ("stone_slab[type=top,waterlogged=true]", true),
            ("stone_slab[type=top,waterlogged=false]", false),
            ("stone_slab[type=bottom,waterlogged=true]", false),
            ("stone_slab[type=double]", false),
            ("oak_slab[type=top,waterlogged=true]", true),
            ("oak_slab[type=bottom,waterlogged=true]", false),
            ("waxed_oxidized_cut_copper_slab[type=top,waterlogged=true]", true),
        ] {
            let wet = parse(slab);
            for (at, face) in [
                (p.relative(Direction::Up), Direction::Up),
                (p.relative(Direction::Down), Direction::Down),
            ] {
                let allowed = accepts && face == Direction::Up;
                assert_eq!(powder_contact_face(wet, face), allowed);
                assert_eq!(
                    harden(p, powder, None, |q| (q == at).then_some(wet)),
                    allowed.then(|| parse("red_concrete"))
                );
            }
        }
        let edge = BlockPos::new(15, 4, 4);
        let top = parse("stone_slab[type=top,waterlogged=true]");
        assert_eq!(
            harden(edge, powder, None, |q| (q == edge.relative(Direction::East))
                .then_some(top)),
            None
        );
    }

    #[test]
    fn exact_wet_amethyst_contacts_powder_without_becoming_free_water() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let powder = parse("red_concrete_powder");
        let concrete = Some(parse("red_concrete"));
        for name in [
            "small_amethyst_bud",
            "medium_amethyst_bud",
            "large_amethyst_bud",
            "amethyst_cluster",
        ] {
            for facing in Direction::ALL {
                let wet = parse(&format!("{name}[waterlogged=true,facing={}]", facing.name()));
                let dry = wet.with("waterlogged", "false").unwrap();
                assert!(powder_water_source(wet));
                assert!(!powder_water_source(dry));
                assert!(!powder_free_water(wet));
                assert!(!contact_source(wet));
                for face in Direction::ALL {
                    let neighbor = |state| move |q| (q == p.relative(face)).then_some(state);
                    assert_eq!(
                        harden(p, powder, None, neighbor(wet)),
                        if face == Direction::Down { None } else { concrete }
                    );
                    assert_eq!(harden(p, powder, None, neighbor(dry)), None);
                }
                assert_eq!(harden(p, powder, Some(wet), |_| None), None);
            }
        }
        assert!(!powder_water_source(parse("amethyst_block")));
        assert!(!powder_water_source(BlockState(u16::MAX)));
    }

    #[test]
    fn exact_waterlogged_lantern_reaches_powder_from_above_or_lateral_but_not_below() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let powder = parse("blue_concrete_powder");
        let blue = Some(parse("blue_concrete"));
        for name in ["lantern", "soul_lantern", "waxed_oxidized_copper_lantern"] {
            for hanging in [false, true] {
                let wet = parse(&format!("{name}[waterlogged=true,hanging={hanging}]"));
                let dry = wet.with("waterlogged", "false").unwrap();
                assert!(powder_water_source(wet));
                assert!(!powder_water_source(dry));
                assert!(!contact_source(wet), "do not change lava cooling");
                for face in Direction::ALL {
                    let neighbor = |state| move |q| (q == p.relative(face)).then_some(state);
                    assert_eq!(
                        harden(p, powder, None, neighbor(wet)),
                        if face == Direction::Down { None } else { blue }
                    );
                    assert_eq!(harden(p, powder, None, neighbor(dry)), None);
                }
                assert_eq!(harden(p, powder, Some(wet), |_| None), None);
            }
        }
    }

    #[test]
    fn concrete_contact_hardens_from_free_horizontal_flow_and_keeps_color() {
        let p = BlockPos::new(0, 4, 5);
        let red = BlockState::default_of("red_concrete_powder").unwrap();
        let solid = BlockState::default_of("red_concrete");
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        assert_eq!(harden(p, red, Some(water), |_| None), solid);
        assert_eq!(
            harden(p, red, None, |q| (q == p.relative(Direction::Up))
                .then_some(water)),
            solid
        );
        assert_eq!(
            harden(p, red, None, |q| (q == p.relative(Direction::Down))
                .then_some(water)),
            None
        );
        assert_eq!(
            harden(p, red, None, |q| (q == p.relative(Direction::West))
                .then_some(water)),
            None
        );
        assert_eq!(harden(p, red, Some(flowing), |_| Some(wet)), solid);
        assert_eq!(harden(p, red, Some(wet), |_| Some(flowing)), solid);
        assert!(
            !contact_source(flowing),
            "lava source classifier must remain separate"
        );
        assert!(!powder_contact_face(wet, Direction::Up));
        assert_eq!(harden(p, red, None, |_| None), None);
    }
    #[test]
    fn falling_free_water_hardens_powder_without_widening_cooling_or_faces() {
        let p = BlockPos::new(4, 8, 4);
        let powder = BlockState::default_of("lime_concrete_powder").unwrap();
        let solid = BlockState::default_of("lime_concrete");
        for level in 8..=15 {
            let falling = BlockState::parse(&format!("water[level={level}]")).unwrap();
            assert!(powder_water_source(falling));
            assert!(!contact_source(falling));
            assert_eq!(harden(p, powder, Some(falling), |_| None), solid);
            for side in Direction::ALL {
                let read = |q| (q == p.relative(side)).then_some(falling);
                assert_eq!(
                    harden(p, powder, None, read),
                    if side == Direction::Down { None } else { solid }
                );
            }
        }
        let lava = BlockState::parse("lava[level=8]").unwrap();
        assert_eq!(harden(p, powder, Some(lava), |_| Some(lava)), None);
    }
}
