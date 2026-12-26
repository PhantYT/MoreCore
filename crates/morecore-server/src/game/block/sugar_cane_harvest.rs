//! Bare-hand harvest of exposed sugar cane with a separately enabled bounded collapse.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

pub(in crate::game) fn is_cane(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "sugar_cane"
}

pub(in crate::game) fn is_exposed_tip(above: Option<BlockState>) -> bool {
    above.is_some_and(|state| state.is_valid() && state.is_air())
}

pub(in crate::game) const MAX_COLUMN_HARVEST: usize = 3;

/// Gather only the clicked cane and its contiguous column above. A known
/// air terminator is required: refuse a roof, unknown cell, or taller run
/// rather than partially remove a column. Never read more than four cells.
pub(in crate::game) fn exposed_column(
    clicked: BlockPos,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<([BlockPos; MAX_COLUMN_HARVEST], usize)> {
    let mut positions = [clicked; MAX_COLUMN_HARVEST];
    for index in 0..=MAX_COLUMN_HARVEST {
        let next = BlockPos::new(clicked.x, clicked.y.checked_add(index as i32)?, clicked.z);
        let state = read(next)?;
        if state.is_valid() && state.is_air() {
            return (index > 0).then_some((positions, index));
        }
        if !is_cane(state) {
            return None;
        }
        *positions.get_mut(index)? = next;
    }
    None
}

/// A Creative stone replacement may retire a short exposed cane column
/// only when its admitted soil has no reachable water left on any side.
pub(in crate::game) fn soil_known_dry(soil: Option<BlockState>, adjacent: [Option<BlockState>; 4]) -> bool {
    soil.is_some_and(|s| {
        s.is_valid()
            && (morecore_data::block_has_tag(s.block_id(), "sand")
                || morecore_data::block_has_tag(s.block_id(), "dirt"))
    }) && adjacent.into_iter().all(|side| {
        side.is_some_and(|s| {
            s.is_valid() && !matches!(s.block().name, "water" | "frosted_ice") && !super::holds_water(s)
        })
    })
}

/// Only directly witnessed edits covered by the bounded drying update.
pub(in crate::game) fn loses_lateral_wet_source(before: BlockState, after: BlockState) -> bool {
    before.is_valid()
        && after.is_valid()
        && ((super::concrete_contact::free_source(before) && after.block().name == "stone")
            || (before.block().name == "frosted_ice" && after.is_air())
            || (matches!(before.block().name, "stone_slab" | "oak_slab")
                && before.get("waterlogged") == Some("true")
                && matches!(before.get("type"), Some("top" | "bottom"))
                && before.with("waterlogged", "false") == Some(after)))
}

/// The admitted sponge batch can retire only an actual free source.
pub(in crate::game) fn loses_sponge_lateral_wet_source(before: BlockState, after: BlockState) -> bool {
    before.is_valid() && super::concrete_contact::free_source(before) && after.is_valid() && after.is_air()
}

/// Ordinary Java block loot is exactly one cane, irrespective of age.
pub(in crate::game) fn drop(state: BlockState) -> Option<ItemStack> {
    is_cane(state).then_some(())?;
    Some(ItemStack::new(item_by_name("sugar_cane")?, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_sponge_drying_distinguishes_source_loss_from_flow_or_replacement() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let air = BlockState::AIR;
        let water = block("water[level=0]");
        assert!(loses_sponge_lateral_wet_source(water, air));
        assert!(!loses_lateral_wet_source(water, air));
        assert!(!loses_sponge_lateral_wet_source(block("water[level=3]"), air));
        assert!(!loses_sponge_lateral_wet_source(block("stone"), air));
        assert!(!loses_sponge_lateral_wet_source(water, block("wet_sponge")));
    }

    #[test]
    fn exact_drained_stone_slab_can_remove_the_last_lateral_hydration() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let sand = Some(block("sand"));
        let air = Some(BlockState::AIR);
        for half in ["bottom", "top"] {
            let wet = block(&format!("stone_slab[type={half},waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            assert!(loses_lateral_wet_source(wet, dry));
            assert!(!loses_lateral_wet_source(wet, BlockState::AIR));
            assert!(!loses_lateral_wet_source(wet, block("stone")));
            assert!(!loses_lateral_wet_source(wet, block("oak_slab")));
            assert!(!soil_known_dry(sand, [air, Some(wet), Some(dry), air]));
            assert!(soil_known_dry(sand, [air, Some(dry), Some(dry), air]));
        }
    }

    #[test]
    fn exact_oak_slab_water_only_transition_triggers_cane_dry_check() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for half in ["top", "bottom"] {
            let wet = block(&format!("oak_slab[type={half},waterlogged=true]"));
            let dry = wet.with("waterlogged", "false").unwrap();
            let other = if half == "top" { "bottom" } else { "top" };
            assert!(loses_lateral_wet_source(wet, dry));
            assert!(!loses_lateral_wet_source(wet, dry.with("type", other).unwrap()));
            assert!(!loses_lateral_wet_source(dry, wet));
            assert!(!loses_lateral_wet_source(wet, BlockState::AIR));
        }
    }

    #[test]
    fn exact_frosted_ice_break_triggers_dry_check_but_melt_does_not() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let air = BlockState::AIR;
        let water = block("water[level=0]");
        let ice = block("frosted_ice[age=2]");
        assert!(loses_lateral_wet_source(ice, air));
        assert!(loses_lateral_wet_source(water, block("stone")));
        assert!(!loses_lateral_wet_source(ice, water));
        assert!(!loses_lateral_wet_source(block("ice"), air));
        assert!(!loses_lateral_wet_source(water, air));
        assert!(!loses_lateral_wet_source(ice, BlockState(u16::MAX)));
        assert!(!soil_known_dry(
            Some(block("sand")),
            [Some(air), Some(ice), Some(air), Some(air)]
        ));
        assert!(soil_known_dry(Some(block("sand")), [Some(air); 4]));
    }

    #[test]
    fn cane_dry_soil_requires_four_known_non_wet_sides() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let sand = Some(block("red_sand"));
        let dry = [Some(block("stone")); 4];
        assert!(soil_known_dry(sand, dry));
        assert!(soil_known_dry(Some(block("dirt")), dry));
        assert!(!soil_known_dry(None, dry));
        assert!(!soil_known_dry(Some(block("stone")), dry));
        for wet in [
            "water[level=0]",
            "water[level=3]",
            "frosted_ice",
            "oak_slab[waterlogged=true]",
        ] {
            for index in 0..4 {
                let mut adjacent = dry;
                adjacent[index] = Some(block(wet));
                assert!(!soil_known_dry(sand, adjacent));
            }
        }
        let mut unknown = dry;
        unknown[0] = None;
        assert!(!soil_known_dry(sand, unknown));
        unknown[0] = Some(BlockState(u16::MAX));
        assert!(!soil_known_dry(sand, unknown));
    }

    #[test]
    fn exposed_column_is_bounded_and_never_partially_admits_a_tall_run() {
        let base = BlockPos::new(1, 10, 2);
        let cane = BlockState::default_of("sugar_cane").unwrap();
        let other = BlockState::default_of("stone").unwrap();
        for count in 1..=4 {
            let mut reads = 0;
            let plan = exposed_column(base, |p| {
                reads += 1;
                Some(if p.y < base.y + count {
                    cane
                } else {
                    BlockState::AIR
                })
            });
            assert!(reads <= 4);
            if count <= 3 {
                let (cells, length) = plan.unwrap();
                assert_eq!(length, count as usize);
                assert!(
                    cells[..length]
                        .iter()
                        .enumerate()
                        .all(|(i, p)| p.y == base.y + i as i32)
                );
            } else {
                assert!(plan.is_none());
            }
        }
        assert!(exposed_column(base, |_| Some(BlockState::AIR)).is_none());
        assert!(exposed_column(base, |p| (p == base).then_some(cane)).is_none());
        assert!(exposed_column(base, |p| Some(if p == base { cane } else { other })).is_none());
    }

    #[test]
    fn exact_single_drop_for_every_cane_age_only() {
        let expected = ItemStack::new(item_by_name("sugar_cane").unwrap(), 1);
        for age in 0..=15 {
            let state = BlockState::parse(&format!("sugar_cane[age={age}]")).unwrap();
            assert!(is_cane(state));
            assert_eq!(drop(state), Some(expected));
            assert!(!is_exposed_tip(Some(state)));
        }
        let cactus = BlockState::default_of("cactus").unwrap();
        assert_eq!(drop(cactus), None);
        assert_eq!(drop(BlockState(u16::MAX)), None);
        assert!(!is_exposed_tip(None));
        assert!(!is_exposed_tip(Some(BlockState(u16::MAX))));
        assert!(!is_exposed_tip(Some(cactus)));
        assert!(is_exposed_tip(Some(BlockState::AIR)));
    }
}
