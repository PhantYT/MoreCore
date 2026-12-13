//! A small exact flower-pot lifecycle, without block entities or drops.

use morecore_data::{BlockState, item_by_name};

const PLANTS: [(&str, &str); 31] = [
    ("poppy", "potted_poppy"),
    ("dandelion", "potted_dandelion"),
    ("blue_orchid", "potted_blue_orchid"),
    ("allium", "potted_allium"),
    ("azure_bluet", "potted_azure_bluet"),
    ("red_tulip", "potted_red_tulip"),
    ("orange_tulip", "potted_orange_tulip"),
    ("white_tulip", "potted_white_tulip"),
    ("pink_tulip", "potted_pink_tulip"),
    ("oxeye_daisy", "potted_oxeye_daisy"),
    ("cornflower", "potted_cornflower"),
    ("lily_of_the_valley", "potted_lily_of_the_valley"),
    ("wither_rose", "potted_wither_rose"),
    ("dead_bush", "potted_dead_bush"),
    ("red_mushroom", "potted_red_mushroom"),
    ("brown_mushroom", "potted_brown_mushroom"),
    ("cactus", "potted_cactus"),
    ("oak_sapling", "potted_oak_sapling"),
    ("spruce_sapling", "potted_spruce_sapling"),
    ("birch_sapling", "potted_birch_sapling"),
    ("jungle_sapling", "potted_jungle_sapling"),
    ("acacia_sapling", "potted_acacia_sapling"),
    ("dark_oak_sapling", "potted_dark_oak_sapling"),
    ("bamboo", "potted_bamboo"),
    ("fern", "potted_fern"),
    ("crimson_fungus", "potted_crimson_fungus"),
    ("warped_fungus", "potted_warped_fungus"),
    ("crimson_roots", "potted_crimson_roots"),
    ("warped_roots", "potted_warped_roots"),
    ("azalea", "potted_azalea_bush"),
    ("flowering_azalea", "potted_flowering_azalea_bush"),
];

const MODERN_PLANTS: [(&str, &str); 6] = [
    ("cherry_sapling", "potted_cherry_sapling"),
    ("mangrove_propagule", "potted_mangrove_propagule"),
    ("pale_oak_sapling", "potted_pale_oak_sapling"),
    ("torchflower", "potted_torchflower"),
    ("open_eyeblossom", "potted_open_eyeblossom"),
    ("closed_eyeblossom", "potted_closed_eyeblossom"),
];

fn plants(modern: bool) -> impl Iterator<Item = (&'static str, &'static str)> {
    PLANTS
        .into_iter()
        .chain(MODERN_PLANTS.into_iter().filter(move |_| modern))
}

#[derive(Debug, PartialEq, Eq)]
pub enum PotUse {
    Edit {
        replacement: BlockState,
        reward: Option<u16>,
    },
    /// A recognized planting item must not overwrite an occupied pot.
    Occupied,
}

pub fn plan(state: BlockState, held: Option<&str>, modern: bool) -> Option<PotUse> {
    if !state.is_valid() {
        return None;
    }
    let old = state.block().name;
    if let Some(held) = held {
        let (_, new) = plants(modern).find(|&(item, _)| item == held)?;
        if old == "flower_pot" {
            return Some(PotUse::Edit {
                replacement: BlockState::default_of(new)?,
                reward: None,
            });
        }
        return plants(modern)
            .any(|(_, pot)| pot == old)
            .then_some(PotUse::Occupied);
    }
    let (item, _) = plants(modern).find(|&(_, pot)| pot == old)?;
    Some(PotUse::Edit {
        replacement: BlockState::default_of("flower_pot")?,
        reward: Some(item_by_name(item)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modern_plan(state: BlockState, held: Option<&str>) -> Option<PotUse> {
        plan(state, held, true)
    }

    #[test]
    fn exact_six_post_legacy_plants_use_native_pots_and_refuse_legacy_access() {
        let empty = BlockState::default_of("flower_pot").unwrap();
        for (item, potted) in MODERN_PLANTS {
            let filled = BlockState::default_of(potted).unwrap();
            let id = item_by_name(item).unwrap();
            assert_eq!(plan(empty, Some(item), false), None);
            assert_eq!(plan(filled, None, false), None);
            assert_eq!(
                modern_plan(empty, Some(item)),
                Some(PotUse::Edit {
                    replacement: filled,
                    reward: None
                })
            );
            assert_eq!(modern_plan(filled, Some("poppy")), Some(PotUse::Occupied));
            assert_eq!(
                modern_plan(filled, None),
                Some(PotUse::Edit {
                    replacement: empty,
                    reward: Some(id)
                })
            );
        }
        assert_eq!(modern_plan(empty, Some("cherry_leaves")), None);
        assert_eq!(modern_plan(empty, Some("torchflower_seeds")), None);
        assert_eq!(modern_plan(empty, Some("cactus_flower")), None);
    }

    #[test]
    fn exact_azalea_shrubs_round_trip_their_registered_bush_states() {
        let empty = BlockState::default_of("flower_pot").unwrap();
        for (item, potted) in [
            ("azalea", "potted_azalea_bush"),
            ("flowering_azalea", "potted_flowering_azalea_bush"),
        ] {
            let variant = BlockState::default_of(potted).unwrap();
            assert_eq!(
                modern_plan(empty, Some(item)),
                Some(PotUse::Edit {
                    replacement: variant,
                    reward: None
                })
            );
            assert_eq!(modern_plan(variant, Some(item)), Some(PotUse::Occupied));
            assert_eq!(
                modern_plan(variant, None),
                Some(PotUse::Edit {
                    replacement: empty,
                    reward: item_by_name(item)
                })
            );
        }
        assert_eq!(modern_plan(empty, Some("azalea_leaves")), None);
        assert_eq!(modern_plan(empty, Some("flowering_azalea_leaves")), None);
    }

    #[test]
    fn exact_known_pot_round_trips_one_matching_item_without_replacement() {
        let empty = BlockState::default_of("flower_pot").unwrap();
        for (item, variant) in PLANTS {
            let filled = BlockState::default_of(variant).unwrap();
            assert_eq!(
                modern_plan(empty, Some(item)),
                Some(PotUse::Edit {
                    replacement: filled,
                    reward: None
                })
            );
            assert_eq!(
                modern_plan(filled, None),
                Some(PotUse::Edit {
                    replacement: empty,
                    reward: item_by_name(item)
                })
            );
            assert_eq!(modern_plan(filled, Some("poppy")), Some(PotUse::Occupied));
            assert_eq!(modern_plan(filled, Some("stone")), None);
        }
        assert_eq!(modern_plan(BlockState::AIR, Some("poppy")), None);
        assert_eq!(modern_plan(BlockState(u16::MAX), Some("poppy")), None);
        assert_eq!(modern_plan(empty, None), None);
        assert_eq!(modern_plan(empty, Some("cocoa_beans")), None);
        assert_eq!(modern_plan(empty, Some("sugar_cane")), None);
    }
}
