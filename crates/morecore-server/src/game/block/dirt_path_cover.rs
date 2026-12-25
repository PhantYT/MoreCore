//! A small scheduled soil-to-dirt update under exact solid terrain blocks.

use morecore_data::BlockState;

pub const CONVERSION_TICKS: u64 = 1;

pub fn replacement(path: Option<BlockState>, cover: Option<BlockState>) -> Option<BlockState> {
    let path = path.filter(|s| s.is_valid())?;
    let cover = cover.filter(|s| s.is_valid())?;
    (path.block().name == "dirt_path" && solid_cover(cover))
        .then(|| BlockState::default_of("dirt"))
        .flatten()
}

pub fn farmland_replacement(farm: BlockState, cover: Option<BlockState>) -> Option<BlockState> {
    (farm.is_valid()
        && farm.block().name == "farmland"
        && cover.is_some_and(|s| s.is_valid() && solid_cover(s)))
    .then(|| BlockState::default_of("dirt"))
    .flatten()
}

// Do not treat generic collision (e.g. fences or slabs) as a full soil cover.
fn solid_cover(cover: BlockState) -> bool {
    if cover.get("type") == Some("double")
        && cover.get("waterlogged") == Some("false")
        && matches!(
            cover.block().name,
            "stone_slab"
                | "smooth_stone_slab"
                | "cobblestone_slab"
                | "mossy_cobblestone_slab"
                | "stone_brick_slab"
                | "mossy_stone_brick_slab"
        )
    {
        return true;
    }
    let id = cover.block_id();
    matches!(
        cover.block().name,
        "stone"
            | "dirt"
            | "cobblestone"
            | "mossy_cobblestone"
            | "stone_bricks"
            | "mossy_stone_bricks"
            | "cracked_stone_bricks"
            | "chiseled_stone_bricks"
            | "smooth_stone"
            | "sand"
            | "red_sand"
            | "gravel"
            | "sandstone"
            | "chiseled_sandstone"
            | "cut_sandstone"
            | "smooth_sandstone"
            | "red_sandstone"
            | "chiseled_red_sandstone"
            | "cut_red_sandstone"
            | "smooth_red_sandstone"
            | "quartz_block"
            | "chiseled_quartz_block"
            | "quartz_pillar"
            | "quartz_bricks"
            | "smooth_quartz"
            | "white_concrete"
            | "orange_concrete"
            | "magenta_concrete"
            | "light_blue_concrete"
            | "yellow_concrete"
            | "lime_concrete"
            | "pink_concrete"
            | "gray_concrete"
            | "light_gray_concrete"
            | "cyan_concrete"
            | "purple_concrete"
            | "blue_concrete"
            | "brown_concrete"
            | "green_concrete"
            | "red_concrete"
            | "black_concrete"
    ) || morecore_data::block_has_tag(id, "planks")
        || morecore_data::block_has_tag(id, "terracotta")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::button_queue::{ButtonQueue, ButtonRelease, ReleaseKind};
    use morecore_types::BlockPos;

    #[test]
    fn exact_stone_masonry_covers_soil_but_partial_masonry_does_not() {
        let path = BlockState::default_of("dirt_path").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        for (name, solid) in [
            ("mossy_cobblestone", true),
            ("stone_bricks", true),
            ("mossy_stone_bricks", true),
            ("cracked_stone_bricks", true),
            ("chiseled_stone_bricks", true),
            ("smooth_stone", true),
            ("mossy_cobblestone_wall", false),
            ("stone_brick_stairs", false),
            ("mossy_stone_brick_slab[type=top]", false),
            ("smooth_stone_slab[type=bottom]", false),
        ] {
            let cover = BlockState::parse(name).unwrap();
            let expected = solid.then_some(dirt);
            assert_eq!(replacement(Some(path), Some(cover)), expected, "{name}");
            assert_eq!(replacement(Some(dirt), Some(cover)), None, "{name}");
            for moisture in [0, 7] {
                let farm = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
                assert_eq!(farmland_replacement(farm, Some(cover)), expected, "{name}");
            }
        }
    }

    #[test]
    fn exact_double_stone_slabs_cover_path_and_farmland_but_single_slabs_do_not() {
        let path = BlockState::default_of("dirt_path").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let farm = BlockState::parse("farmland[moisture=7]").unwrap();
        for name in [
            "stone_slab",
            "smooth_stone_slab",
            "cobblestone_slab",
            "mossy_cobblestone_slab",
            "stone_brick_slab",
            "mossy_stone_brick_slab",
        ] {
            for (kind, wet) in [
                ("top", false),
                ("bottom", false),
                ("top", true),
                ("bottom", true),
                ("double", false),
                ("double", true),
            ] {
                let key = format!("{name}[type={kind},waterlogged={wet}]");
                let cover = BlockState::parse(&key).unwrap();
                let expected = (kind == "double" && !wet).then_some(dirt);
                assert_eq!(replacement(Some(path), Some(cover)), expected, "{key}");
                assert_eq!(farmland_replacement(farm, Some(cover)), expected, "{key}");
            }
        }
        assert_eq!(replacement(Some(path), Some(BlockState(u16::MAX))), None);
        assert_eq!(farmland_replacement(farm, None), None);
    }

    #[test]
    fn exact_quartz_cubes_cover_soil_but_quartz_partial_shapes_do_not() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        assert!(path.is_some() && dirt.is_some());
        for (name, expected) in [
            ("quartz_block", dirt),
            ("chiseled_quartz_block", dirt),
            ("quartz_pillar[axis=x]", dirt),
            ("quartz_pillar[axis=y]", dirt),
            ("quartz_pillar[axis=z]", dirt),
            ("quartz_bricks", dirt),
            ("smooth_quartz", dirt),
            ("quartz_slab[type=top]", None),
            ("quartz_slab[type=bottom]", None),
            ("smooth_quartz_slab[type=top]", None),
            ("quartz_stairs", None),
            ("smooth_quartz_stairs", None),
        ] {
            let cover = Some(BlockState::parse(name).unwrap());
            assert_eq!(replacement(path, cover), expected, "{name}");
            for moisture in [0, 7] {
                let farm = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
                assert_eq!(farmland_replacement(farm, cover), expected, "{name}");
            }
        }
        assert_eq!(replacement(path, None), None);
    }

    #[test]
    fn resting_sand_and_gravel_cover_path_and_farmland() {
        let path = BlockState::default_of("dirt_path").unwrap();
        let farm = BlockState::parse("farmland[moisture=7]").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        for name in ["sand", "red_sand", "gravel"] {
            let cover = BlockState::default_of(name).unwrap();
            assert_eq!(replacement(Some(path), Some(cover)), Some(dirt));
            assert_eq!(farmland_replacement(farm, Some(cover)), Some(dirt));
        }
        for name in ["suspicious_sand", "suspicious_gravel", "sandstone_slab"] {
            let cover = BlockState::default_of(name).unwrap();
            assert_eq!(replacement(Some(path), Some(cover)), None);
            assert_eq!(farmland_replacement(farm, Some(cover)), None);
        }
    }

    #[test]
    fn exact_sandstone_cubes_cover_path_and_farmland_but_partial_shapes_do_not() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        assert!(dirt.is_some());
        for (name, expected) in [
            ("sandstone", dirt),
            ("chiseled_sandstone", dirt),
            ("cut_sandstone", dirt),
            ("smooth_sandstone", dirt),
            ("red_sandstone", dirt),
            ("chiseled_red_sandstone", dirt),
            ("cut_red_sandstone", dirt),
            ("smooth_red_sandstone", dirt),
            ("sandstone_slab[type=top]", None),
            ("sandstone_slab[type=bottom]", None),
            ("red_sandstone_stairs", None),
            ("sandstone_wall", None),
            ("oak_fence_gate", None),
        ] {
            let cover = Some(BlockState::parse(name).unwrap());
            assert_eq!(replacement(path, cover), expected, "{name}");
            for moisture in [0, 7] {
                let farm = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
                assert_eq!(farmland_replacement(farm, cover), expected, "{name}");
            }
        }
    }

    #[test]
    fn exact_concrete_cubes_cover_path_and_farmland_without_widening_to_other_blocks() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        assert!(dirt.is_some());
        let mut tested = 0;
        for block in &morecore_data::BLOCKS {
            if !block.name.ends_with("_concrete") {
                continue;
            }
            let cover = Some(BlockState(block.default_state));
            assert_eq!(replacement(path, cover), dirt, "{}", block.name);
            for moisture in [0, 7] {
                let farm = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
                assert_eq!(farmland_replacement(farm, cover), dirt, "{}", block.name);
            }
            tested += 1;
        }
        assert_eq!(tested, 16);
        let farm = BlockState::parse("farmland[moisture=7]").unwrap();
        for name in ["white_carpet", "glass_pane", "smooth_stone_slab[type=top]"] {
            let cover = Some(BlockState::parse(name).unwrap());
            assert_eq!(replacement(path, cover), None, "{name}");
            assert_eq!(farmland_replacement(farm, cover), None, "{name}");
        }
    }

    #[test]
    fn cobblestone_covers_both_soils_but_partial_cobblestone_does_not() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        let full = BlockState::default_of("cobblestone");
        for moisture in [0, 7] {
            let farm = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
            assert_eq!(replacement(path, full), dirt);
            assert_eq!(farmland_replacement(farm, full), dirt);
            for name in ["cobblestone_wall", "cobblestone_slab", "cobblestone_stairs"] {
                let partial = Some(BlockState::default_of(name).unwrap());
                assert_eq!(replacement(path, partial), None, "{name}");
                assert_eq!(farmland_replacement(farm, partial), None, "{name}");
            }
        }
    }

    #[test]
    fn all_registered_full_planks_cover_both_soils_but_partial_wood_does_not() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        let farmland = BlockState::parse("farmland[moisture=7]").unwrap();
        let mut tested = 0;
        for (index, block) in morecore_data::BLOCKS.iter().enumerate() {
            if morecore_data::block_has_tag(u16::try_from(index).unwrap(), "planks") {
                let cover = Some(BlockState(block.default_state));
                assert_eq!(replacement(path, cover), dirt, "{}", block.name);
                assert_eq!(farmland_replacement(farmland, cover), dirt, "{}", block.name);
                tested += 1;
            }
        }
        assert!(tested >= 10);
        for name in [
            "oak_slab",
            "oak_stairs",
            "spruce_fence_gate",
            "bamboo_mosaic_slab",
            "crimson_trapdoor",
        ] {
            let cover = BlockState::default_of(name);
            assert!(cover.is_some());
            assert_eq!(replacement(path, cover), None);
            assert_eq!(farmland_replacement(farmland, cover), None);
        }
    }

    #[test]
    fn registered_plain_and_dyed_terracotta_cover_both_soils() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        let farm = BlockState::parse("farmland[moisture=7]").unwrap();
        let terracotta = morecore_data::block_tag("terracotta").unwrap();
        assert_eq!(terracotta.len(), 17);
        for &id in terracotta {
            let block = &morecore_data::BLOCKS[id as usize];
            let cover = Some(BlockState(block.default_state));
            assert_eq!(replacement(path, cover), dirt, "{}", block.name);
            assert_eq!(farmland_replacement(farm, cover), dirt, "{}", block.name);
        }
        for cover in [
            BlockState::default_of("brick_slab"),
            BlockState::default_of("oak_fence_gate"),
        ] {
            assert_eq!(replacement(path, cover), None);
            assert_eq!(farmland_replacement(farm, cover), None);
        }
    }

    #[test]
    fn exact_dirt_above_converts_path_and_farmland_but_non_full_cover_does_not() {
        let path = BlockState::default_of("dirt_path");
        let dirt = BlockState::default_of("dirt");
        assert_eq!(replacement(path, dirt), dirt);
        for moisture in [0, 7] {
            let farm = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
            assert_eq!(farmland_replacement(farm, dirt), dirt);
            for name in ["oak_fence_gate", "stone_slab", "dirt_path", "farmland"] {
                let cover = BlockState::default_of(name);
                assert_eq!(replacement(path, cover), None);
                assert_eq!(farmland_replacement(farm, cover), None);
            }
        }
    }

    #[test]
    fn exact_stone_cover_converts_moist_or_dry_farmland_but_never_a_gate() {
        let stone = BlockState::default_of("stone");
        let gate = BlockState::default_of("oak_fence_gate");
        for value in [0, 7] {
            let farm = BlockState::parse(&format!("farmland[moisture={value}]")).unwrap();
            assert_eq!(farmland_replacement(farm, stone), BlockState::default_of("dirt"));
            assert_eq!(farmland_replacement(farm, gate), None);
            assert_eq!(farmland_replacement(farm, Some(BlockState::AIR)), None);
            assert_eq!(farmland_replacement(farm, None), None);
        }
        assert_eq!(farmland_replacement(BlockState::AIR, stone), None);
    }

    #[test]
    fn exact_cover_and_lifecycle_refuse_unknown_gate_or_replaced_path() {
        let path = BlockState::default_of("dirt_path");
        let stone = BlockState::default_of("stone");
        let gate = BlockState::default_of("oak_fence_gate");
        let dirt = BlockState::default_of("dirt");
        assert_eq!(replacement(path, stone), dirt);
        assert_eq!(replacement(path, gate), None);
        assert_eq!(replacement(path, Some(BlockState::AIR)), None);
        assert_eq!(replacement(path, None), None);
        assert_eq!(replacement(dirt, stone), None);

        let pos = BlockPos::new(4, 8, 5);
        let mut queue = ButtonQueue::default();
        let entry = ButtonRelease {
            pos,
            expected: path.unwrap(),
            released: dirt.unwrap(),
            kind: ReleaseKind::DirtPathCover,
            due: 10 + CONVERSION_TICKS,
        };
        assert!(queue.schedule(entry));
        assert!(queue.take_due(10).is_empty());
        assert_eq!(queue.take_due(11), vec![entry]);
        assert!(queue.schedule(entry));
        assert!(queue.cancel(pos));
        assert!(queue.take_due(11).is_empty());
    }
}
