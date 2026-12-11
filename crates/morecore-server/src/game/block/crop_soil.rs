//! Soil for a narrow set of common plants. Does not implement farmland
//! hydration, growth, light, breaking drops or wider plant survival.

use morecore_data::BlockState;

#[derive(Clone, Copy)]
enum Plant {
    Crop,
    Wart,
    Flower,
    Sapling,
    WitherRose,
}

fn family(plant: BlockState) -> Option<Plant> {
    if !plant.is_valid() {
        return None;
    }
    match plant.block().name {
        "wheat" | "carrots" | "potatoes" | "beetroots" => Some(Plant::Crop),
        "nether_wart" => Some(Plant::Wart),
        "dandelion" | "poppy" => Some(Plant::Flower),
        "wither_rose" => Some(Plant::WitherRose),
        "oak_sapling" | "spruce_sapling" | "birch_sapling" | "jungle_sapling" | "acacia_sapling"
        | "dark_oak_sapling" => Some(Plant::Sapling),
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
        Plant::Crop => soil == "farmland",
        Plant::Wart => soil == "soul_sand",
        Plant::Sapling => ordinary_bush_soil(below),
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

#[cfg(test)]
mod tests {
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
    fn ordinary_flowers_use_confirmed_soil_not_other_solid_blocks() {
        for flower in ["dandelion", "poppy"] {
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
}
