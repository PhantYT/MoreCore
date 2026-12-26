//! Basic player-only pressure plates: pure contact and state helpers.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

const HORIZONTAL: std::ops::RangeInclusive<f64> = 0.125..=0.875;
const VERTICAL: std::ops::RangeInclusive<f64> = 0.0..=0.188;

pub(in crate::game) fn is_plate(state: BlockState) -> bool {
    state.is_valid()
        && (matches!(
            state.block().name,
            "stone_pressure_plate" | "polished_blackstone_pressure_plate"
        ) || morecore_data::block_has_tag(state.block_id(), "wooden_pressure_plates"))
}

pub(in crate::game) fn wooden_accepts_items(state: BlockState) -> bool {
    state.is_valid() && morecore_data::block_has_tag(state.block_id(), "wooden_pressure_plates")
}

/// Only a stationary quarter-block item centered within the plate's
/// horizontal sensing footprint, with its feet in the existing contact band.
pub(in crate::game) fn stationary_item_contact_cell([x, y, z]: [f64; 3]) -> Option<BlockPos> {
    let cell = [x, y, z].map(f64::floor);
    if !cell
        .into_iter()
        .all(|axis| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&axis))
    {
        return None;
    }
    let [bx, by, bz] = cell.map(|axis| axis as i32);
    (within(bx, x, 0.25..=0.75) && within(bz, z, 0.25..=0.75) && within(by, y, VERTICAL))
        .then_some(BlockPos::new(bx, by, bz))
}

pub(in crate::game) fn powered(state: BlockState) -> Option<bool> {
    if !is_plate(state) {
        return None;
    }
    match state.get("powered")? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// The conservative contact path accepts dry full blocks and registered
/// slabs and stairs whose upper face covers the same ground height as a full block.
pub(in crate::game) fn supports_contact(state: BlockState) -> bool {
    if !state.is_valid() {
        return false;
    }
    if morecore_data::block_has_tag(state.block_id(), "slabs") {
        return state.get("waterlogged") == Some("false")
            && matches!(state.get("type"), Some("top" | "double"));
    }
    if state.block().name.ends_with("_stairs") {
        // An upside-down stair has a complete collision top regardless of
        // its corner shape, even though its scalar light opacity is low.
        return state.get("waterlogged") == Some("false") && state.get("half") == Some("top");
    }
    let info = morecore_world::state::StateInfo::of(state.0);
    info.blocks_motion() && info.light_filter() == 15 && !info.has_fluid()
}

/// A direct support edit can only affect the plate immediately above it.
pub(in crate::game) fn contact_above_support(
    pos: BlockPos,
    support: BlockState,
    max_y: i32,
) -> Option<BlockPos> {
    let y = pos.y.checked_add(1).filter(|&y| y <= max_y)?;
    supports_contact(support).then_some(BlockPos::new(pos.x, y, pos.z))
}

/// Strong power reaches only the block directly under a pressed plate.
pub(in crate::game) fn powers_mount(state: BlockState, toward_mount: Direction) -> bool {
    toward_mount == Direction::Down && powered(state) == Some(true)
}

pub(in crate::game) fn set_pressed(state: BlockState, value: bool) -> Option<BlockState> {
    if powered(state)? == value {
        Some(state)
    } else {
        state.with("powered", if value { "true" } else { "false" })
    }
}

/// Only an idle plate actually written by the current bounded edit may
/// request a contact check at its own position.
pub(in crate::game) fn idle_plate_edit(state: BlockState, allow_weighted: bool) -> bool {
    powered(state) == Some(false) || (allow_weighted && weighted_power(state) == Some(0))
}

/// A conservative feet-point test, not vanilla's entity hitbox intersection.
/// Bounds are closed. The caller separately checks grounding and support.
pub(in crate::game) fn touches(pos: BlockPos, feet: [f64; 3]) -> bool {
    let [x, y, z] = feet;
    within(pos.x, x, HORIZONTAL) && within(pos.y, y, VERTICAL) && within(pos.z, z, HORIZONTAL)
}

// Translate bounds rather than subtracting: e.g. y=10.188 minus 10
// can round beyond 0.188, wrongly rejecting a point on the absolute edge.
fn within(origin: i32, coordinate: f64, bounds: std::ops::RangeInclusive<f64>) -> bool {
    let origin = f64::from(origin);
    (origin + bounds.start()..=origin + bounds.end()).contains(&coordinate)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::game) enum Weight {
    Light,
    Heavy,
}

impl Weight {
    pub(in crate::game) fn of(state: BlockState) -> Option<Self> {
        if !state.is_valid() {
            return None;
        }
        match state.block().name {
            "light_weighted_pressure_plate" => Some(Self::Light),
            "heavy_weighted_pressure_plate" => Some(Self::Heavy),
            _ => None,
        }
    }

    pub(in crate::game) fn signal(self, players: usize) -> u8 {
        match self {
            Self::Light => players.min(15) as u8,
            Self::Heavy => players.min(150).div_ceil(10) as u8,
        }
    }
}

pub(in crate::game) fn weighted_power(state: BlockState) -> Option<u8> {
    Weight::of(state)?;
    state.get("power")?.parse::<u8>().ok().filter(|n| *n <= 15)
}

pub(in crate::game) fn with_weighted_power(state: BlockState, level: u8) -> Option<BlockState> {
    weighted_power(state)?;
    let value = super::wire_state::LEVELS.get(usize::from(level))?;
    state.with("power", value)
}

/// Known player width intersects the inset horizontally. We intentionally
/// require grounded feet within the plate's shallow vertical contact band.
pub(in crate::game) fn weighted_touches(pos: BlockPos, feet: [f64; 3]) -> bool {
    let [x, y, z] = feet;
    let horizontal = |origin: i32, coordinate: f64| {
        let origin = f64::from(origin);
        let half = 0.3;
        coordinate + half > origin + 0.125 && coordinate - half < origin + 0.875
    };
    (f64::from(pos.y)..=f64::from(pos.y) + 0.25).contains(&y) && horizontal(pos.x, x) && horizontal(pos.z, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stationary_item_respects_the_absolute_plate_contact_edges() {
        let target = BlockPos::new(-2, 10, 4);
        let edge = [-1.75, 10.188_f64, 4.75];
        assert_eq!(stationary_item_contact_cell(edge), Some(target));
        assert!(touches(target, edge));
        assert_eq!(
            stationary_item_contact_cell([edge[0], edge[1].next_up(), edge[2]]),
            None
        );
        assert_eq!(
            stationary_item_contact_cell([edge[0].next_down(), edge[1], edge[2]]),
            None
        );
        assert_eq!(
            stationary_item_contact_cell([f64::from(i32::MAX) + 1.5, 10.125, 4.5]),
            None
        );
        assert_eq!(stationary_item_contact_cell([f64::NAN, 10.125, 4.5]), None);
    }

    #[test]
    fn only_wooden_plates_admit_exact_stationary_item_contact() {
        let block = |name| BlockState::parse(name).unwrap();
        assert!(wooden_accepts_items(block("oak_pressure_plate")));
        assert!(wooden_accepts_items(block(
            "crimson_pressure_plate[powered=true]"
        )));
        for name in [
            "stone_pressure_plate",
            "polished_blackstone_pressure_plate",
            "light_weighted_pressure_plate",
            "air",
        ] {
            assert!(!wooden_accepts_items(block(name)));
        }
        let center = [-1.5, 4.125, 5.5];
        assert_eq!(
            stationary_item_contact_cell(center),
            Some(BlockPos::new(-2, 4, 5))
        );
        for outside in [[-1.8, 4.125, 5.5], [-1.5, 4.2, 5.5], [-1.5, 4.125, f64::NAN]] {
            assert_eq!(stationary_item_contact_cell(outside), None);
        }
    }

    #[test]
    fn exact_weighted_levels_and_horizontal_player_footprint() {
        let light = BlockState::default_of("light_weighted_pressure_plate").unwrap();
        let heavy = BlockState::default_of("heavy_weighted_pressure_plate").unwrap();
        for (count, light_level, heavy_level) in [
            (0, 0, 0),
            (1, 1, 1),
            (2, 2, 1),
            (10, 10, 1),
            (11, 11, 2),
            (15, 15, 2),
            (150, 15, 15),
            (usize::MAX, 15, 15),
        ] {
            for (at, level) in [(light, light_level), (heavy, heavy_level)] {
                assert_eq!(Weight::of(at).unwrap().signal(count), level);
                assert_eq!(
                    with_weighted_power(at, level).and_then(weighted_power),
                    Some(level)
                );
            }
        }
        assert_eq!(
            weighted_power(BlockState::default_of("stone_pressure_plate").unwrap()),
            None
        );
        let pos = BlockPos::new(-16, 5, 15);
        assert!(weighted_touches(pos, [-16.1, 5.1, 15.5]));
        assert!(!touches(pos, [-16.1, 5.1, 15.5]));
        assert!(!weighted_touches(pos, [-16.18, 5.1, 15.5]));
        assert!(!weighted_touches(pos, [-16.1, 5.251, 15.5]));
        assert!(!weighted_touches(pos, [-16.1, 5.1, f64::NAN]));
    }

    #[test]
    fn only_idle_supported_plate_edits_request_a_stationary_contact_check() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        assert!(idle_plate_edit(block("oak_pressure_plate[powered=false]"), false));
        assert!(!idle_plate_edit(block("oak_pressure_plate[powered=true]"), true));
        for kind in ["light_weighted_pressure_plate", "heavy_weighted_pressure_plate"] {
            let at_rest = block(&format!("{kind}[power=0]"));
            let pressed = block(&format!("{kind}[power=1]"));
            assert!(!idle_plate_edit(at_rest, false));
            assert!(idle_plate_edit(at_rest, true));
            assert!(!idle_plate_edit(pressed, true));
        }
        assert!(!idle_plate_edit(block("stone"), true));
        assert!(!idle_plate_edit(BlockState(u16::MAX), true));
    }

    #[test]
    fn exact_vanilla_wood_tag_keeps_nether_and_new_plates_boolean() {
        for name in [
            "crimson_pressure_plate",
            "warped_pressure_plate",
            "mangrove_pressure_plate",
            "bamboo_pressure_plate",
            "cherry_pressure_plate",
            "pale_oak_pressure_plate",
        ] {
            let at_rest = BlockState::default_of(name).unwrap();
            let pressed = set_pressed(at_rest, true).unwrap();
            assert_eq!(pressed.block_id(), at_rest.block_id());
            assert_eq!(powered(at_rest), Some(false));
            assert_eq!(powered(pressed), Some(true));
            assert_eq!(set_pressed(pressed, false), Some(at_rest));
            assert!(powers_mount(pressed, Direction::Down));
            assert!(!powers_mount(pressed, Direction::Up));
            assert!(!powers_mount(at_rest, Direction::Down));
            assert_eq!(weighted_power(pressed), None);
        }
    }

    #[test]
    fn supported_boolean_pressure_plates_only() {
        for name in [
            "stone_pressure_plate",
            "polished_blackstone_pressure_plate",
            "oak_pressure_plate",
            "spruce_pressure_plate",
            "birch_pressure_plate",
            "jungle_pressure_plate",
            "acacia_pressure_plate",
            "dark_oak_pressure_plate",
        ] {
            let up = BlockState::default_of(name).unwrap();
            let down = up.with("powered", "true").unwrap();
            assert!(is_plate(up));
            assert!(is_plate(down));
            assert_eq!(powered(up), Some(false));
            assert_eq!(powered(down), Some(true));
            assert_eq!(set_pressed(up, true), Some(down));
            assert_eq!(set_pressed(down, true), Some(down));
            assert_eq!(set_pressed(down, false), Some(up));
            assert_eq!(set_pressed(up, false), Some(up));
        }
        for state in [
            BlockState::default_of("light_weighted_pressure_plate").unwrap(),
            BlockState::default_of("heavy_weighted_pressure_plate").unwrap(),
            BlockState::default_of("cherry_planks").unwrap(),
            BlockState::default_of("stone_button").unwrap(),
            BlockState(u16::MAX),
        ] {
            assert!(!is_plate(state));
            assert_eq!(powered(state), None);
            assert_eq!(set_pressed(state, true), None);
        }
    }

    #[test]
    fn exact_dry_stone_slab_supports_plate_contact_on_its_full_upper_plane_only() {
        let p = BlockPos::new(4, 5, 6);
        for half in ["top", "bottom", "double"] {
            for wet in [false, true] {
                let state = BlockState::parse(&format!("stone_slab[type={half},waterlogged={wet}]")).unwrap();
                let supported = !wet && half != "bottom";
                assert_eq!(supports_contact(state), supported);
                assert_eq!(
                    contact_above_support(p, state, 6),
                    supported.then_some(p.relative(Direction::Up))
                );
            }
        }
    }

    #[test]
    fn all_registered_dry_full_height_slabs_can_support_an_occupied_plate() {
        let p = BlockPos::new(4, 5, 6);
        let all_slabs = morecore_data::block_tag("slabs").unwrap();
        assert!(all_slabs.len() > 1);
        for &id in all_slabs {
            let name = morecore_data::BLOCKS[id as usize].name;
            for half in ["top", "bottom", "double"] {
                for wet in [false, true] {
                    let state = BlockState::parse(&format!("{name}[type={half},waterlogged={wet}]")).unwrap();
                    let supported = !wet && half != "bottom";
                    assert_eq!(supports_contact(state), supported, "{name} {half} wet={wet}");
                    assert_eq!(
                        contact_above_support(p, state, p.y + 1),
                        supported.then_some(p.relative(Direction::Up)),
                        "{name} {half} wet={wet}"
                    );
                }
            }
        }
    }

    #[test]
    fn dry_upside_down_stairs_support_all_plate_contact_checks() {
        let p = BlockPos::new(4, 5, 6);
        for name in ["oak_stairs", "stone_brick_stairs"] {
            for shape in [
                "straight",
                "inner_left",
                "inner_right",
                "outer_left",
                "outer_right",
            ] {
                for (half, wet, expected) in [
                    ("top", false, true),
                    ("bottom", false, false),
                    ("top", true, false),
                ] {
                    let state = BlockState::parse(&format!(
                        "{name}[facing=north,half={half},shape={shape},waterlogged={wet}]"
                    ))
                    .unwrap();
                    assert_eq!(supports_contact(state), expected);
                    assert_eq!(
                        contact_above_support(p, state, p.y + 1),
                        expected.then_some(p.relative(Direction::Up))
                    );
                }
            }
        }
    }

    #[test]
    fn only_known_full_dry_support_edits_probe_the_cell_above() {
        let p = BlockPos::new(-16, 5, 15);
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(
            contact_above_support(p, stone, 6),
            Some(BlockPos::new(-16, 6, 15))
        );
        assert_eq!(contact_above_support(p, stone, 5), None);
        assert_eq!(
            contact_above_support(BlockPos::new(0, i32::MAX, 0), stone, i32::MAX),
            None
        );
        for support in [
            BlockState::AIR,
            BlockState::default_of("water").unwrap(),
            BlockState(u16::MAX),
        ] {
            assert_eq!(contact_above_support(p, support, 6), None);
        }
    }

    #[test]
    fn only_a_pressed_boolean_plate_strongly_powers_its_floor() {
        for name in ["stone_pressure_plate", "oak_pressure_plate"] {
            let up = BlockState::default_of(name).unwrap();
            let pressed = set_pressed(up, true).unwrap();
            for side in Direction::ALL {
                assert_eq!(powers_mount(pressed, side), side == Direction::Down);
                assert!(!powers_mount(up, side));
            }
        }
        let weighted = BlockState::parse("light_weighted_pressure_plate[power=15]").unwrap();
        assert!(!powers_mount(weighted, Direction::Down));
        assert!(!powers_mount(BlockState(u16::MAX), Direction::Down));
    }

    #[test]
    fn touching_the_center_and_closed_edges_at_positive_and_negative_coordinates() {
        for pos in [
            BlockPos::new(0, 0, 0),
            BlockPos::new(25, 10, -12),
            BlockPos::new(-8, -16, 11),
        ] {
            let [x, y, z] = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
            assert!(touches(pos, [x + 0.5, y + 0.1, z + 0.5]));
            for dx in [0.125, 0.875] {
                for dy in [0.0, 0.188] {
                    for dz in [0.125, 0.875] {
                        assert!(touches(pos, [x + dx, y + dy, z + dz]));
                    }
                }
            }
        }
    }

    #[test]
    fn excludes_outside_coordinates_and_nonfinite_components() {
        let pos = BlockPos::new(-3, 10, 4);
        for feet in [
            [-2.876, 10.1, 4.5],
            [-2.124, 10.1, 4.5],
            [-2.5, 9.999, 4.5],
            [-2.5, 10.189, 4.5],
            [-2.5, 10.1, 4.124],
            [-2.5, 10.1, 4.876],
        ] {
            assert!(!touches(pos, feet));
        }
        for nonfinite in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            for axis in 0..3 {
                let mut feet = [-2.5, 10.1, 4.5];
                feet[axis] = nonfinite;
                assert!(!touches(pos, feet));
            }
        }
    }
}
