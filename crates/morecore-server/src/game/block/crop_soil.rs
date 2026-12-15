//! Soil for a narrow set of common plants. Does not implement farmland
//! hydration, growth, light, breaking drops or wider plant survival.

use morecore_data::BlockState;

/// The mushroom-grow blocks permit either ordinary mushroom regardless of light.
/// We only use this predicate for direct removal into air, not for judging
/// a replacement surface that would instead depend on exact lighting.
pub(in crate::game) fn mushroom_loses_special_floor(
    plant: Option<BlockState>,
    floor: Option<BlockState>,
    replacement: BlockState,
) -> bool {
    replacement.is_air()
        && plant.is_some_and(|s| s.is_valid() && matches!(s.block().name, "red_mushroom" | "brown_mushroom"))
        && floor.is_some_and(|s| {
            s.is_valid()
                && matches!(
                    s.block().name,
                    "mycelium" | "podzol" | "crimson_nylium" | "warped_nylium"
                )
        })
}

#[cfg(test)]
mod mushroom_floor_tests {
    use super::*;

    #[test]
    fn only_known_mushrooms_lose_a_light_independent_floor_replaced_by_air() {
        let air = BlockState::AIR;
        let stone = BlockState::default_of("stone").unwrap();
        for name in ["red_mushroom", "brown_mushroom"] {
            let mushroom = BlockState::default_of(name);
            for floor in ["mycelium", "podzol", "crimson_nylium", "warped_nylium"] {
                let floor = BlockState::default_of(floor);
                assert!(mushroom_loses_special_floor(mushroom, floor, air));
                assert!(!mushroom_loses_special_floor(mushroom, floor, stone));
            }
            assert!(!mushroom_loses_special_floor(mushroom, Some(stone), air));
            assert!(!mushroom_loses_special_floor(mushroom, None, air));
        }
        let floor = BlockState::default_of("mycelium");
        assert!(!mushroom_loses_special_floor(
            BlockState::default_of("warped_fungus"),
            floor,
            air
        ));
        assert!(!mushroom_loses_special_floor(None, floor, air));
    }
}

/// Stable subset of the recorded dead-bush substrates. This deliberately
/// avoids treating all solid blocks as equivalent and does not infer a list
/// for blocks absent from the legacy registry data.
pub(in crate::game) fn dead_bush_known_soil(soil: BlockState) -> Option<bool> {
    if !soil.is_valid() {
        return None;
    }
    let name = soil.block().name;
    if matches!(name, "sand" | "red_sand" | "terracotta" | "dirt" | "coarse_dirt")
        || morecore_data::block_has_tag(soil.block_id(), "terracotta")
    {
        Some(true)
    } else if name == "stone" {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod dead_bush_soil_tests {
    use super::*;
    #[test]
    fn known_substrate_subset_accepts_sands_terracotta_and_legacy_dirt_but_not_stone() {
        for name in [
            "sand",
            "red_sand",
            "terracotta",
            "orange_terracotta",
            "dirt",
            "coarse_dirt",
        ] {
            assert_eq!(
                dead_bush_known_soil(BlockState::default_of(name).unwrap()),
                Some(true)
            );
        }
        assert_eq!(
            dead_bush_known_soil(BlockState::default_of("stone").unwrap()),
            Some(false)
        );
        assert_eq!(
            dead_bush_known_soil(BlockState::default_of("glass").unwrap()),
            None
        );
        assert_eq!(dead_bush_known_soil(BlockState(u16::MAX)), None);
    }
}

#[derive(Clone, Copy)]
enum Plant {
    Crop,
    Stem,
    SweetBerry,
    Wart,
    Flower,
    Sapling,
    Azalea,
    WitherRose,
    NetherRoots,
}

fn family(plant: BlockState) -> Option<Plant> {
    if !plant.is_valid() {
        return None;
    }
    match plant.block().name {
        "wheat" | "carrots" | "potatoes" | "beetroots" => Some(Plant::Crop),
        "melon_stem" | "pumpkin_stem" => Some(Plant::Stem),
        "nether_wart" => Some(Plant::Wart),
        "sweet_berry_bush" => Some(Plant::SweetBerry),
        "dandelion" | "poppy" | "blue_orchid" | "allium" | "azure_bluet" | "red_tulip" | "orange_tulip"
        | "white_tulip" | "pink_tulip" | "oxeye_daisy" | "cornflower" | "lily_of_the_valley" => {
            Some(Plant::Flower)
        }
        "azalea" | "flowering_azalea" => Some(Plant::Azalea),
        "wither_rose" => Some(Plant::WitherRose),
        "crimson_roots" | "warped_roots" => Some(Plant::NetherRoots),
        "oak_sapling" | "spruce_sapling" | "birch_sapling" | "jungle_sapling" | "acacia_sapling"
        | "dark_oak_sapling" | "cherry_sapling" | "pale_oak_sapling" => Some(Plant::Sapling),
        _ => None,
    }
}

/// Is this block one of the plants governed by the explicit soil rules?
pub(in crate::game) fn applies_to(plant: BlockState) -> bool {
    family(plant).is_some()
}

/// The substrate must be a loaded, validated block below this plant. Out of
/// scope plant states return None, so old behavior can handle them. Invalid
/// substrate IDs never support a recognized plant. Flower substrates are an
/// explicit list observed in native Java 1.21.11, not a generic solid-block
/// or namespace-prefix rule.
pub(in crate::game) fn supports(plant: BlockState, below: BlockState) -> Option<bool> {
    let kind = family(plant)?;
    if !below.is_valid() {
        return Some(false);
    }
    let soil = below.block().name;
    Some(match kind {
        // Java StemBlock.mayPlaceOn requires Blocks.FARMLAND.
        Plant::Crop | Plant::Stem => soil == "farmland",
        Plant::Wart => soil == "soul_sand",
        Plant::Sapling | Plant::SweetBerry => ordinary_bush_soil(below),
        Plant::Azalea => soil == "clay" || ordinary_bush_soil(below),
        // Java RootsBlock adds both nyliums and soul soil to the ordinary vegetation substrate.
        Plant::NetherRoots => {
            ordinary_bush_soil(below)
                || soil == "soul_soil"
                || morecore_data::block_has_tag(below.block_id(), "nylium")
        }
        Plant::WitherRose => {
            ordinary_bush_soil(below) || matches!(soil, "netherrack" | "soul_sand" | "soul_soil")
        }
        Plant::Flower => matches!(
            soil,
            "dirt"
                | "grass_block"
                | "coarse_dirt"
                | "rooted_dirt"
                | "podzol"
                | "mycelium"
                | "moss_block"
                | "pale_moss_block"
                | "farmland"
                | "mud"
                | "muddy_mangrove_roots"
        ),
    })
}

fn ordinary_bush_soil(below: BlockState) -> bool {
    below.block().name == "farmland" || morecore_data::block_has_tag(below.block_id(), "dirt")
}

/// Plant a new, dry sapling only on the canonical substrate set. The
/// bamboo entries in that set are stalk extension, not initial planting.
pub(in crate::game) fn bamboo_sapling_floor(floor: BlockState) -> bool {
    floor.is_valid()
        && !matches!(floor.block().name, "bamboo" | "bamboo_sapling")
        && morecore_data::block_has_tag(floor.block_id(), "bamboo_plantable_on")
}

pub(in crate::game) fn bamboo_sapling_loses_floor(
    plant: Option<BlockState>,
    above_plant: Option<BlockState>,
    old_floor: Option<BlockState>,
    new_floor: BlockState,
) -> bool {
    let dry_air = |s: BlockState| s.is_valid() && s.is_air();
    plant.is_some_and(|s| s.is_valid() && s.block().name == "bamboo_sapling")
        && above_plant.is_some_and(dry_air)
        && old_floor.is_some_and(bamboo_sapling_floor)
        && dry_air(new_floor)
}

/// A flower directly on a cactus loses that attachment only on a known break.
pub(in crate::game) fn cactus_flower_loses_cactus(
    flower: BlockState,
    before: BlockState,
    after: BlockState,
) -> bool {
    flower.is_valid()
        && flower.block().name == "cactus_flower"
        && before.is_valid()
        && before.block().name == "cactus"
        && after.is_valid()
        && after.is_air()
}

/// A short cactus with a flower rooted in confirmed sand, not a cactus tower.
pub(in crate::game) fn flowering_cactus_loses_sand(
    stem: BlockState,
    flower: BlockState,
    before: BlockState,
    after: BlockState,
) -> bool {
    before.is_valid()
        && morecore_data::block_has_tag(before.block_id(), "sand")
        && after.is_valid()
        && after.is_air()
        && cactus_flower_loses_cactus(flower, stem, after)
}

/// The exact first stalk produced by the bounded fertilizer feature.
pub(in crate::game) fn first_bamboo_stalk_loses_floor(
    base: Option<BlockState>,
    tip: Option<BlockState>,
    above_tip: Option<BlockState>,
    old_floor: Option<BlockState>,
    new_floor: BlockState,
) -> bool {
    let Some(initial) = BlockState::default_of("bamboo") else {
        return false;
    };
    let air = |s: BlockState| s.is_valid() && s.is_air();
    base == Some(initial)
        && tip == initial.with("leaves", "small")
        && above_tip.is_some_and(air)
        && old_floor.is_some_and(bamboo_sapling_floor)
        && air(new_floor)
}

/// Known dry two-cell plants for the opted-in Creative soil path.
pub(in crate::game) fn is_lower_tall_land_plant(state: BlockState) -> bool {
    state.is_valid()
        && matches!(
            state.block().name,
            "sunflower" | "lilac" | "rose_bush" | "peony" | "tall_grass" | "large_fern"
        )
        && state.get("half") == Some("lower")
}

pub(in crate::game) fn tall_flower_floor(floor: BlockState) -> bool {
    floor.is_valid() && ordinary_bush_soil(floor)
}

pub(in crate::game) fn matching_tall_land_plant_pair(
    lower: Option<BlockState>,
    upper: Option<BlockState>,
) -> bool {
    lower.filter(|&s| is_lower_tall_land_plant(s)).is_some_and(|s| {
        s.with("half", "upper")
            .is_some_and(|expected| upper == Some(expected))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn exact_tall_grass_and_large_fern_pairs_qualify_for_soil_updates() {
        for (lower, upper) in [("tall_grass", "large_fern"), ("large_fern", "tall_grass")] {
            let root = BlockState::parse(&format!("{lower}[half=lower]")).unwrap();
            let top = root.with("half", "upper").unwrap();
            let unrelated = BlockState::parse(&format!("{upper}[half=upper]")).unwrap();
            assert!(is_lower_tall_land_plant(root));
            assert!(!is_lower_tall_land_plant(top));
            assert!(matching_tall_land_plant_pair(Some(root), Some(top)));
            assert!(!matching_tall_land_plant_pair(Some(root), Some(unrelated)));
            assert!(!matching_tall_land_plant_pair(Some(root), None));
        }
        let seagrass = BlockState::parse("tall_seagrass[half=lower]").unwrap();
        assert!(!is_lower_tall_land_plant(seagrass));
    }

    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn exact_crop_substrates_ignore_plant_age_and_farmland_moisture() {
        for crop in ["wheat", "carrots", "potatoes", "beetroots"] {
            let crop = block(crop).with("age", "3").unwrap();
            assert!(applies_to(crop));
            for soil in ["farmland[moisture=0]", "farmland[moisture=7]"] {
                assert_eq!(supports(crop, block(soil)), Some(true));
            }
            for soil in ["dirt", "grass_block", "podzol", "stone", "soul_sand"] {
                assert_eq!(supports(crop, block(soil)), Some(false));
            }
        }
        let wart = block("nether_wart[age=3]");
        assert!(applies_to(wart));
        assert_eq!(supports(wart, block("soul_sand")), Some(true));
        for soil in ["soul_soil", "dirt", "farmland", "netherrack"] {
            assert_eq!(supports(wart, block(soil)), Some(false));
        }
    }

    #[test]
    fn berry_bush_uses_vanilla_dirt_tag_and_farmland_at_every_age() {
        for age in 0..=3 {
            let berry = block(&format!("sweet_berry_bush[age={age}]"));
            for proper in ["grass_block", "coarse_dirt", "podzol", "farmland", "mud"] {
                assert_eq!(supports(berry, block(proper)), Some(true));
            }
            for bad in ["red_sand", "sand", "stone", "soul_sand", "air"] {
                assert_eq!(supports(berry, block(bad)), Some(false));
            }
            assert_eq!(supports(berry, BlockState(u16::MAX)), Some(false));
        }
    }

    #[test]
    fn unattached_stems_at_each_age_require_farmland() {
        for name in ["melon_stem", "pumpkin_stem"] {
            for age in 0..=7 {
                let stem = block(name).with("age", &age.to_string()).unwrap();
                assert!(applies_to(stem));
                for soil in ["farmland[moisture=0]", "farmland[moisture=7]"] {
                    assert_eq!(supports(stem, block(soil)), Some(true));
                }
                for wrong in ["dirt", "grass_block", "stone", "soul_sand", "air"] {
                    assert_eq!(supports(stem, block(wrong)), Some(false));
                }
                assert_eq!(supports(stem, BlockState(u16::MAX)), Some(false));
            }
        }
        // Fruit attachment transitions have separate rules, beyond this slice.
        for attached in ["attached_melon_stem", "attached_pumpkin_stem"] {
            assert_eq!(supports(block(attached), block("farmland")), None);
        }
    }

    #[test]
    fn both_nether_roots_use_nylium_soul_soil_or_ordinary_vegetation_soil() {
        for name in ["crimson_roots", "warped_roots"] {
            let roots = block(name);
            assert!(applies_to(roots));
            for soil in [
                "crimson_nylium",
                "warped_nylium",
                "soul_soil",
                "dirt",
                "farmland",
                "mud",
            ] {
                assert_eq!(supports(roots, block(soil)), Some(true), "{name}: {soil}");
            }
            for soil in ["soul_sand", "netherrack", "stone", "sand", "air"] {
                assert_eq!(supports(roots, block(soil)), Some(false), "{name}: {soil}");
            }
            assert_eq!(supports(roots, BlockState(u16::MAX)), Some(false));
        }
    }

    #[test]
    fn ordinary_flowers_use_confirmed_soil_not_other_solid_blocks() {
        for flower in [
            "dandelion",
            "poppy",
            "blue_orchid",
            "allium",
            "azure_bluet",
            "red_tulip",
            "orange_tulip",
            "white_tulip",
            "pink_tulip",
            "oxeye_daisy",
            "cornflower",
            "lily_of_the_valley",
        ] {
            let flower = block(flower);
            assert!(applies_to(flower));
            for soil in [
                "dirt",
                "grass_block",
                "coarse_dirt",
                "rooted_dirt",
                "podzol",
                "mycelium",
                "moss_block",
                "pale_moss_block",
                "farmland",
                "mud",
                "muddy_mangrove_roots",
            ] {
                assert_eq!(supports(flower, block(soil)), Some(true), "{soil}");
            }
            for soil in ["dirt_path", "stone", "sand", "soul_sand", "glass", "oak_planks"] {
                assert_eq!(supports(flower, block(soil)), Some(false), "{soil}");
            }
            assert_eq!(supports(flower, BlockState(u16::MAX)), Some(false));
            assert_eq!(supports(flower, BlockState::AIR), Some(false));
        }
    }

    #[test]
    fn ordinary_saplings_at_both_stages_use_dirt_tag_and_farmland() {
        for name in [
            "oak_sapling",
            "spruce_sapling",
            "birch_sapling",
            "jungle_sapling",
            "acacia_sapling",
            "dark_oak_sapling",
        ] {
            for stage in ["0", "1"] {
                let sapling = block(name).with("stage", stage).unwrap();
                for soil in [
                    "dirt",
                    "coarse_dirt",
                    "grass_block",
                    "podzol",
                    "moss_block",
                    "farmland",
                ] {
                    assert_eq!(supports(sapling, block(soil)), Some(true), "{name} on {soil}");
                }
                for soil in ["stone", "dirt_path", "netherrack", "sand"] {
                    assert_eq!(supports(sapling, block(soil)), Some(false), "{name} on {soil}");
                }
                assert_eq!(supports(sapling, BlockState(u16::MAX)), Some(false));
            }
        }
    }

    #[test]
    fn wither_rose_allows_exact_nether_substrates_beyond_bush_soil() {
        let rose = block("wither_rose");
        for soil in ["netherrack", "soul_sand", "soul_soil", "dirt", "farmland"] {
            assert_eq!(supports(rose, block(soil)), Some(true), "{soil}");
        }
        for soil in ["stone", "basalt", "lava", "dirt_path", "air"] {
            assert_eq!(supports(rose, block(soil)), Some(false), "{soil}");
        }
        assert_eq!(supports(rose, BlockState(u16::MAX)), Some(false));
        assert_eq!(supports(block("poppy"), block("soul_soil")), Some(false));
    }

    #[test]
    fn all_other_plants_stay_out_of_scope() {
        for plant in [
            "sugar_cane",
            "cactus",
            "torchflower",
            "sunflower",
            "mangrove_propagule",
        ] {
            let plant = block(plant);
            assert!(!applies_to(plant));
            assert_eq!(supports(plant, block("farmland")), None);
        }
        assert_eq!(supports(BlockState(u16::MAX), block("dirt")), None);
    }
    #[test]
    fn new_bamboo_sapling_keeps_canonical_sand_and_soil_but_not_stone_or_stalk() {
        let sapling = Some(block("bamboo_sapling"));
        let air = Some(BlockState::AIR);
        for name in ["grass_block", "dirt", "sand", "red_sand", "gravel"] {
            let floor = block(name);
            assert!(bamboo_sapling_floor(floor));
            assert!(bamboo_sapling_loses_floor(
                sapling,
                air,
                Some(floor),
                BlockState::AIR
            ));
        }
        for name in ["stone", "water", "farmland", "bamboo", "bamboo_sapling"] {
            assert!(!bamboo_sapling_floor(block(name)));
        }
        assert!(!bamboo_sapling_loses_floor(
            sapling,
            None,
            Some(block("dirt")),
            BlockState::AIR
        ));
        assert!(!bamboo_sapling_loses_floor(
            sapling,
            Some(block("bamboo")),
            Some(block("dirt")),
            BlockState::AIR
        ));
        assert!(!bamboo_sapling_loses_floor(sapling, air, None, BlockState::AIR));
        assert!(!bamboo_sapling_loses_floor(
            sapling,
            air,
            Some(block("dirt")),
            block("sand")
        ));
    }
    #[test]
    fn exact_flowering_cactus_pair_recognizes_only_break_of_sand_root() {
        let flower = block("cactus_flower");
        let cactus = block("cactus");
        let air = BlockState::AIR;
        for sand in ["sand", "red_sand"] {
            assert!(flowering_cactus_loses_sand(cactus, flower, block(sand), air));
        }
        assert!(!flowering_cactus_loses_sand(cactus, flower, cactus, air));
        assert!(!flowering_cactus_loses_sand(cactus, cactus, block("sand"), air));
        assert!(!flowering_cactus_loses_sand(
            cactus,
            flower,
            block("sand"),
            block("red_sand")
        ));
        assert!(!flowering_cactus_loses_sand(cactus, flower, block("dirt"), air));
        assert!(!flowering_cactus_loses_sand(
            cactus,
            BlockState(u16::MAX),
            block("sand"),
            air
        ));
    }

    #[test]
    fn exact_cactus_flower_retires_only_on_known_underlying_cactus_break() {
        let flower = block("cactus_flower");
        let cactus = block("cactus");
        let air = BlockState::AIR;
        assert!(cactus_flower_loses_cactus(flower, cactus, air));
        assert!(cactus_flower_loses_cactus(
            flower,
            cactus.with("age", "12").unwrap(),
            air
        ));
        assert!(!cactus_flower_loses_cactus(flower, block("stone"), air));
        assert!(!cactus_flower_loses_cactus(flower, cactus, block("stone")));
        assert!(!cactus_flower_loses_cactus(flower, cactus, BlockState(u16::MAX)));
        assert!(!cactus_flower_loses_cactus(block("poppy"), cactus, air));
    }

    #[test]
    fn exact_first_bamboo_stalk_loses_only_known_floor_with_a_clear_crown() {
        let base = BlockState::default_of("bamboo");
        let tip = base.unwrap().with("leaves", "small");
        let air = Some(BlockState::AIR);
        let soil = Some(block("grass_block"));
        let check =
            |base, tip, above, soil, after| first_bamboo_stalk_loses_floor(base, tip, above, soil, after);
        assert!(check(base, tip, air, soil, BlockState::AIR));
        assert!(!check(base, tip, None, soil, BlockState::AIR));
        assert!(!check(base, tip, base, soil, BlockState::AIR));
        assert!(!check(base, base, air, soil, BlockState::AIR));
        assert!(!check(base, tip, air, None, BlockState::AIR));
        assert!(!check(base, tip, air, soil, block("sand")));
        assert!(!check(
            base,
            tip.unwrap().with("stage", "1"),
            air,
            soil,
            BlockState::AIR
        ));
    }

    #[test]
    fn tall_flower_soil_and_exact_pair_are_not_interchangeable() {
        for name in ["sunflower", "lilac", "rose_bush", "peony"] {
            let lower = block(name).with("half", "lower").unwrap();
            let upper = lower.with("half", "upper").unwrap();
            assert!(is_lower_tall_land_plant(lower));
            assert!(!is_lower_tall_land_plant(upper));
            assert!(matching_tall_land_plant_pair(Some(lower), Some(upper)));
            assert!(!matching_tall_land_plant_pair(Some(lower), Some(lower)));
            assert!(!matching_tall_land_plant_pair(Some(lower), None));
            let other = if name == "lilac" { "peony" } else { "lilac" };
            assert!(!matching_tall_land_plant_pair(
                Some(lower),
                block(other).with("half", "upper")
            ));
        }
        for name in ["dirt", "grass_block", "moss_block", "farmland[moisture=7]"] {
            assert!(tall_flower_floor(block(name)));
        }
        for name in ["stone", "sand", "water"] {
            assert!(!tall_flower_floor(block(name)));
        }
        assert!(!tall_flower_floor(BlockState(u16::MAX)));
    }
}
