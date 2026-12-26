//! Exact free-water placement and direct floor loss for plain seagrass.

use morecore_data::BlockState;

use super::concrete_contact::free_source;

fn known_floor(state: BlockState) -> bool {
    if !state.is_valid() {
        return false;
    }
    match state.block().name {
        "dirt" | "grass_block" | "stone" | "sand" | "red_sand" | "clay" | "gravel" => true,
        "stone_slab" => {
            state.get("waterlogged") == Some("false") && matches!(state.get("type"), Some("top" | "double"))
        }
        _ => false,
    }
}

pub fn can_place(target: Option<BlockState>, floor: Option<BlockState>) -> bool {
    target.is_some_and(|s| s.is_valid() && free_source(s)) && floor.is_some_and(known_floor)
}

/// A short plant may become both halves only if the upper source, exact
/// rooted cell and chosen known floor are all present before the edit.
pub fn fertilize(
    existing: BlockState,
    above: Option<BlockState>,
    floor: Option<BlockState>,
) -> Option<(BlockState, BlockState)> {
    if !existing.is_valid() || existing.block().name != "seagrass" || !can_place(above, floor) {
        return None;
    }
    let lower = BlockState::parse("tall_seagrass[half=lower]")?;
    Some((lower, lower.with("half", "upper")?))
}

pub fn after_floor_break(
    plant: Option<BlockState>,
    original_floor: Option<BlockState>,
    new_floor: BlockState,
) -> Option<BlockState> {
    if !new_floor.is_valid()
        || !new_floor.is_air()
        || !original_floor.is_some_and(known_floor)
        || !plant.is_some_and(|p| p.is_valid() && p.block().name == "seagrass")
    {
        return None;
    }
    BlockState::default_of("water").filter(|&state| free_source(state))
}

/// A tall seagrass pair restores two contained sources together. An
/// unknown, missing or different upper half is never reconstructed.
pub fn tall_after_floor_break(
    lower: BlockState,
    upper: Option<BlockState>,
    original_floor: Option<BlockState>,
    new_floor: BlockState,
) -> Option<BlockState> {
    if !lower.is_valid()
        || lower.block().name != "tall_seagrass"
        || lower.get("half") != Some("lower")
        || lower
            .with("half", "upper")
            .is_none_or(|expected| upper != Some(expected))
        || !original_floor.is_some_and(known_floor)
        || !new_floor.is_valid()
        || !new_floor.is_air()
    {
        return None;
    }
    BlockState::parse("water[level=0]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_dry_stone_slab_upper_face_supports_both_seagrass_heights() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let short = BlockState::parse("seagrass").unwrap();
        let lower = BlockState::parse("tall_seagrass[half=lower]").unwrap();
        let upper = lower.with("half", "upper").unwrap();
        for kind in ["top", "double", "bottom"] {
            let floor = BlockState::parse(&format!("stone_slab[type={kind},waterlogged=false]"));
            assert!(floor.is_some());
            let supported = kind != "bottom";
            assert_eq!(can_place(Some(water), floor), supported);
            assert_eq!(
                fertilize(short, Some(water), floor),
                supported.then_some((lower, upper))
            );
            assert_eq!(
                after_floor_break(Some(short), floor, BlockState::AIR),
                supported.then_some(water)
            );
            assert_eq!(
                tall_after_floor_break(lower, Some(upper), floor, BlockState::AIR),
                supported.then_some(water)
            );
        }
        let unverified_wet_floor = BlockState::parse("stone_slab[type=top,waterlogged=true]");
        assert!(!can_place(Some(water), unverified_wet_floor));
    }

    #[test]
    fn exact_tall_pair_releases_source_only_on_direct_known_floor_break() {
        let lower = BlockState::parse("tall_seagrass[half=lower]").unwrap();
        let upper = lower.with("half", "upper").unwrap();
        let dirt = BlockState::default_of("dirt");
        let water = BlockState::parse("water[level=0]");
        assert_eq!(
            tall_after_floor_break(lower, Some(upper), dirt, BlockState::AIR),
            water
        );
        assert_eq!(
            tall_after_floor_break(lower, Some(lower), dirt, BlockState::AIR),
            None
        );
        assert_eq!(tall_after_floor_break(lower, water, dirt, BlockState::AIR), None);
        assert_eq!(tall_after_floor_break(lower, None, dirt, BlockState::AIR), None);
        assert_eq!(
            tall_after_floor_break(upper, Some(lower), dirt, BlockState::AIR),
            None
        );
        assert_eq!(
            tall_after_floor_break(lower, Some(upper), None, BlockState::AIR),
            None
        );
        assert_eq!(
            tall_after_floor_break(lower, Some(upper), dirt, dirt.unwrap()),
            None
        );
    }

    #[test]
    fn exact_short_seagrass_needs_known_upper_source_to_grow_both_halves() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        let short = read("seagrass");
        let tall = read("tall_seagrass[half=lower]");
        let source = Some(read("water[level=0]"));
        let floor = Some(read("dirt"));
        assert_eq!(
            fertilize(short, source, floor),
            Some((tall, tall.with("half", "upper").unwrap()))
        );
        for above in [
            None,
            Some(BlockState::AIR),
            Some(read("water[level=3]")),
            Some(read("stone")),
        ] {
            assert_eq!(fertilize(short, above, floor), None);
        }
        assert_eq!(fertilize(tall, source, floor), None);
        assert_eq!(fertilize(short, source, None), None);
    }

    #[test]
    fn short_seagrass_on_exact_sand_floors_retains_source_after_direct_loss() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let plant = BlockState::default_of("seagrass").unwrap();
        for name in ["sand", "red_sand"] {
            let floor = BlockState::default_of(name).unwrap();
            assert!(can_place(Some(water), Some(floor)));
            assert_eq!(
                after_floor_break(Some(plant), Some(floor), BlockState::AIR),
                Some(water)
            );
            assert_eq!(after_floor_break(Some(plant), Some(floor), floor), None);
        }
        let magma = BlockState::default_of("magma_block").unwrap();
        assert!(!can_place(Some(water), Some(magma)));
        assert_eq!(after_floor_break(Some(plant), Some(magma), BlockState::AIR), None);
    }

    #[test]
    fn exact_clay_and_gravel_support_short_and_tall_seagrass() {
        let read = |name| BlockState::parse(name).unwrap();
        let water = read("water[level=0]");
        let flowing = read("water[level=1]");
        let short = read("seagrass");
        let lower = read("tall_seagrass[half=lower]");
        let upper = read("tall_seagrass[half=upper]");
        for name in ["clay", "gravel", "magma_block"] {
            let floor = Some(read(name));
            let supported = name != "magma_block";
            assert_eq!(can_place(Some(water), floor), supported, "{name}");
            assert!(!can_place(Some(flowing), floor), "{name}");
            assert_eq!(
                fertilize(short, Some(water), floor),
                supported.then_some((lower, upper)),
                "{name}"
            );
            assert_eq!(fertilize(short, Some(flowing), floor), None, "{name}");
            assert_eq!(
                after_floor_break(Some(short), floor, BlockState::AIR),
                supported.then_some(water),
                "{name}"
            );
            assert_eq!(
                tall_after_floor_break(lower, Some(upper), floor, BlockState::AIR),
                supported.then_some(water),
                "{name}"
            );
            assert_eq!(tall_after_floor_break(lower, None, floor, BlockState::AIR), None);
        }
    }

    #[test]
    fn short_seagrass_requires_known_water_and_simple_floor() {
        let block = |name| BlockState::parse(name).unwrap();
        let water = block("water[level=0]");
        let flowing = block("water[level=3]");
        let wet = block("oak_slab[type=bottom,waterlogged=true]");
        let dirt = block("dirt");
        let stone = block("stone");
        let grass = block("seagrass");
        assert!(can_place(Some(water), Some(dirt)));
        assert!(can_place(Some(water), Some(stone)));
        assert!(!can_place(Some(flowing), Some(dirt)));
        assert!(!can_place(Some(wet), Some(dirt)));
        assert!(!can_place(Some(water), Some(block("magma_block"))));
        assert!(!can_place(Some(water), None));
        assert!(!can_place(Some(BlockState(u16::MAX)), Some(dirt)));
        assert_eq!(
            after_floor_break(Some(grass), Some(dirt), BlockState::AIR),
            Some(water)
        );
        assert_eq!(after_floor_break(Some(grass), Some(dirt), stone), None);
        assert_eq!(after_floor_break(Some(grass), None, BlockState::AIR), None);
        assert_eq!(
            after_floor_break(
                Some(block("tall_seagrass[half=lower]")),
                Some(dirt),
                BlockState::AIR
            ),
            None
        );
    }
}
