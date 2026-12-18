//! Default Java 1.21.11 Nether feature dispatch schedule, without structures.
//! A scheduled feature is not necessarily implemented; this module never runs it.

use morecore_types::ChunkPos;

use crate::worldgen_random::DecorationRandom;

/// One native placed-feature slot. Neither modifiers nor terrain are touched.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherDecorationSlot {
    pub step: i32,
    pub index: i32,
    pub placed: &'static str,
    pub configured: &'static str,
    biomes: u8,
}

impl NetherDecorationSlot {
    /// Borrow the native-independent feature stream for this slot. The next
    /// slot must be reseeded, regardless of RNG consumed by the feature.
    pub fn random(self, seed: i64, pos: ChunkPos) -> Option<DecorationRandom> {
        Some(
            DecorationRandom::feature(
                seed,
                pos.x.checked_mul(16)?,
                pos.z.checked_mul(16)?,
                self.index,
                self.step,
            )
            .1,
        )
    }
}

fn biome_mask(name: &str) -> u8 {
    match name.strip_prefix("minecraft:").unwrap_or(name) {
        "basalt_deltas" => 1,
        "crimson_forest" => 2,
        "nether_wastes" => 4,
        "soul_sand_valley" => 8,
        "warped_forest" => 16,
        _ => 0,
    }
}

/// Schedule the union of canonical Nether biomes present in all sections of
/// a 3×3 neighborhood, in native step and feature index order. Unknown biome
/// names are outside the default Nether source and do not admit any feature.
pub fn default_nether_decoration_schedule(neighbor_biomes: [&[&str]; 9]) -> Vec<NetherDecorationSlot> {
    admitted_slots(neighbor_biomes).collect()
}

/// Plan independently seeded native feature streams in dispatch order without
/// allocating a schedule or re-deriving the chunk seed for each slot.
/// An out-of-range block origin rejects the entire plan before iteration.
pub fn seeded_nether_decoration_schedule(
    neighbor_biomes: [&[&str]; 9],
    world_seed: i64,
    pos: ChunkPos,
) -> Option<impl Iterator<Item = (NetherDecorationSlot, DecorationRandom)> + use<>> {
    seed_slots(admitted_slots(neighbor_biomes), world_seed, pos)
}

/// Dispatch from the actual quart-biome cells of nine prepared Nether chunks,
/// in row-major order. Both terrain-height snapshots and full Nether envelopes
/// are accepted, but all neighbors must use the same height and origin.
/// This API is read-only and does not apply the per-position feature filter.
pub fn seeded_nether_decoration_for_chunks(
    chunks: &[crate::Chunk; 9],
    world_seed: i64,
) -> Option<impl Iterator<Item = (NetherDecorationSlot, DecorationRandom)> + use<>> {
    use morecore_types::Dimension;

    let center = chunks[4].pos();
    let height = chunks[4].height();
    if height != 128 && height != Dimension::Nether.height() {
        return None;
    }
    for (i, chunk) in chunks.iter().enumerate() {
        if chunk.pos().x != center.x.checked_add((i % 3) as i32 - 1)?
            || chunk.pos().z != center.z.checked_add((i / 3) as i32 - 1)?
            || chunk.dimension() != Dimension::Nether
            || chunk.min_y() != Dimension::Nether.min_y()
            || chunk.height() != height
        {
            return None;
        }
    }

    let mut mask = 0;
    for chunk in chunks {
        for section in chunk.sections() {
            let palette = section.biomes();
            let mut add = |id| {
                if let Some(name) = morecore_data::BIOMES.get(usize::from(id)) {
                    mask |= biome_mask(name);
                }
            };
            if let Some(id) = palette.single() {
                add(id);
            } else {
                for i in 0..crate::section::SECTION_BIOMES {
                    add(palette.get(i));
                }
            }
        }
    }
    seed_slots(slots_for_mask(mask), world_seed, center)
}

fn seed_slots(
    slots: impl Iterator<Item = NetherDecorationSlot>,
    world_seed: i64,
    pos: ChunkPos,
) -> Option<impl Iterator<Item = (NetherDecorationSlot, DecorationRandom)>> {
    let seed = DecorationRandom::decoration_seed(world_seed, pos.x.checked_mul(16)?, pos.z.checked_mul(16)?);
    Some(slots.map(move |slot| {
        (
            slot,
            DecorationRandom::from_decoration_seed(seed, slot.index, slot.step),
        )
    }))
}

fn admitted_slots(neighbor_biomes: [&[&str]; 9]) -> impl Iterator<Item = NetherDecorationSlot> + use<> {
    slots_for_mask(
        neighbor_biomes
            .into_iter()
            .flatten()
            .fold(0, |mask, name| mask | biome_mask(name)),
    )
}

fn slots_for_mask(mask: u8) -> impl Iterator<Item = NetherDecorationSlot> {
    CATALOG
        .iter()
        .copied()
        .filter(move |slot| slot.biomes & mask != 0)
}

const fn slot(
    step: i32,
    index: i32,
    placed: &'static str,
    configured: &'static str,
    biomes: u8,
) -> NetherDecorationSlot {
    NetherDecorationSlot {
        step,
        index,
        placed,
        configured,
        biomes,
    }
}

const CATALOG: &[NetherDecorationSlot] = &[
    slot(2, 0, "basalt_pillar", "basalt_pillar", 8),
    slot(4, 0, "delta", "delta", 1),
    slot(4, 1, "small_basalt_columns", "small_basalt_columns", 1),
    slot(4, 2, "large_basalt_columns", "large_basalt_columns", 1),
    slot(7, 0, "basalt_blobs", "basalt_blobs", 1),
    slot(7, 1, "blackstone_blobs", "blackstone_blobs", 1),
    slot(7, 2, "spring_delta", "spring_lava_nether", 1),
    slot(7, 3, "spring_open", "spring_nether_open", 30),
    slot(7, 4, "patch_fire", "patch_fire", 31),
    slot(7, 5, "patch_soul_fire", "patch_soul_fire", 29),
    slot(7, 6, "glowstone_extra", "glowstone_extra", 31),
    slot(7, 7, "glowstone", "glowstone_extra", 31),
    slot(7, 8, "patch_crimson_roots", "patch_crimson_roots", 8),
    slot(7, 9, "brown_mushroom_nether", "patch_brown_mushroom", 5),
    slot(7, 10, "red_mushroom_nether", "patch_red_mushroom", 5),
    slot(7, 11, "ore_magma", "ore_magma", 31),
    slot(7, 12, "spring_closed_double", "spring_nether_closed", 1),
    slot(7, 13, "ore_gold_deltas", "ore_nether_gold", 1),
    slot(7, 14, "ore_quartz_deltas", "ore_quartz", 1),
    slot(7, 15, "spring_closed", "spring_nether_closed", 30),
    slot(7, 16, "ore_soul_sand", "ore_soul_sand", 8),
    slot(7, 17, "ore_gravel_nether", "ore_gravel_nether", 30),
    slot(7, 18, "ore_blackstone", "ore_blackstone", 30),
    slot(7, 19, "ore_gold_nether", "ore_nether_gold", 30),
    slot(7, 20, "ore_quartz_nether", "ore_quartz", 30),
    slot(7, 21, "ore_ancient_debris_large", "ore_ancient_debris_large", 31),
    slot(7, 22, "ore_debris_small", "ore_ancient_debris_small", 31),
    slot(9, 0, "spring_lava", "spring_lava_overworld", 30),
    slot(9, 1, "brown_mushroom_normal", "patch_brown_mushroom", 22),
    slot(9, 2, "red_mushroom_normal", "patch_red_mushroom", 22),
    slot(9, 3, "warped_fungi", "warped_fungus", 16),
    slot(9, 4, "warped_forest_vegetation", "warped_forest_vegetation", 16),
    slot(9, 5, "nether_sprouts", "nether_sprouts", 16),
    slot(9, 6, "twisting_vines", "twisting_vines", 16),
    slot(9, 7, "weeping_vines", "weeping_vines", 2),
    slot(9, 8, "crimson_fungi", "crimson_fungus", 2),
    slot(9, 9, "crimson_forest_vegetation", "crimson_forest_vegetation", 2),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn native_nether_catalog_matches_all_variants_and_configured_links() {
        let catalog = include_str!("../../../tools/datagen/worldgen-nether-decoration-catalog-1.21.11.txt");
        let mut lines = catalog.lines().skip(1);
        for slot in CATALOG {
            let mask: String = (0..5)
                .map(|i| if slot.biomes & (1 << i) != 0 { '1' } else { '0' })
                .collect();
            assert_eq!(
                lines.next().unwrap(),
                format!(
                    "{} {} minecraft:{} minecraft:{} {mask}",
                    slot.step, slot.index, slot.placed, slot.configured
                )
            );
        }
        assert!(lines.next().is_none());
    }

    #[test]
    fn native_nether_dispatch_from_actual_quart_biomes() {
        use morecore_data::biome_by_name;
        use morecore_types::Dimension;

        let center = ChunkPos::new(-3, 4);
        let waste = biome_by_name("nether_wastes").unwrap();
        let delta = biome_by_name("basalt_deltas").unwrap();
        let mut chunks = std::array::from_fn(|i| {
            crate::Chunk::new_in_dimension(
                ChunkPos::new(center.x + (i % 3) as i32 - 1, center.z + (i / 3) as i32 - 1),
                0,
                128,
                waste,
                Dimension::Nether,
            )
        });
        // A single quart at the upper outer corner must admit basalt features.
        chunks[8].set_biome(12, 124, 12, delta);
        let actual: Vec<_> = seeded_nether_decoration_for_chunks(&chunks, -815)
            .unwrap()
            .map(|(slot, mut rng)| {
                format!(
                    "feature {} {} {} -48,0,64 {:016x}",
                    slot.step,
                    slot.index,
                    slot.placed,
                    rng.next_u64()
                )
            })
            .collect();
        let expected: Vec<_> =
            include_str!("../../../tools/datagen/worldgen-nether-decoration-dispatch-1.21.11.txt")
                .lines()
                .skip_while(|line| *line != "case 1")
                .skip(1)
                .take_while(|line| !line.starts_with("case "))
                .collect();
        assert!(!expected.is_empty());
        assert_eq!(actual, expected);

        // A removed biome must not remain admitted via an unused palette entry.
        chunks[8].set_biome(12, 124, 12, waste);
        let observed: Vec<_> = seeded_nether_decoration_for_chunks(&chunks, -815)
            .unwrap()
            .map(|(slot, _)| slot)
            .collect();
        assert_eq!(
            observed,
            default_nether_decoration_schedule([&["nether_wastes"]; 9])
        );
        chunks.swap(0, 1);
        assert!(seeded_nether_decoration_for_chunks(&chunks, -815).is_none());
    }

    #[test]
    fn native_nether_decoration_dispatch_matches_union_order_and_reseeding() {
        let w: &[&str] = &["nether_wastes"];
        let d: &[&str] = &["minecraft:basalt_deltas"];
        let p: &[&str] = &["plains"];
        let s: &[&str] = &["soul_sand_valley"];
        let all: &[&str] = &[
            "nether_wastes",
            "minecraft:basalt_deltas",
            "soul_sand_valley",
            "crimson_forest",
            "warped_forest",
        ];
        let center = ChunkPos::new(-3, 4);
        let mut actual = String::new();
        for (i, palettes) in [
            [w; 9],
            [w, w, w, w, w, w, w, w, d],
            [s, p, p, s, p, p, s, p, p],
            [all; 9],
        ]
        .into_iter()
        .enumerate()
        {
            writeln!(actual, "case {i}").unwrap();
            let mut observed = Vec::new();
            for (slot, mut random) in seeded_nether_decoration_schedule(palettes, -815, center).unwrap() {
                observed.push(slot);
                let mut single = slot.random(-815, center).unwrap();
                let first = random.next_u64();
                assert_eq!(single.next_u64(), first);
                for _ in 0..=observed.len() {
                    assert_eq!(random.next_u64(), single.next_u64());
                }
                writeln!(
                    actual,
                    "feature {} {} {} -48,0,64 {:016x}",
                    slot.step, slot.index, slot.placed, first
                )
                .unwrap();
            }
            assert_eq!(observed, default_nether_decoration_schedule(palettes));
        }
        assert_eq!(
            actual,
            include_str!("../../../tools/datagen/worldgen-nether-decoration-dispatch-1.21.11.txt")
        );
        assert!(default_nether_decoration_schedule([p; 9]).is_empty());
        assert_eq!(CATALOG.len(), 37);
        assert!(seeded_nether_decoration_schedule([w; 9], 0, ChunkPos::new(i32::MAX, 0)).is_none());
        assert!(seeded_nether_decoration_schedule([w; 9], 0, ChunkPos::new(0, i32::MIN)).is_none());
        assert!(
            seeded_nether_decoration_schedule([w; 9], 0, ChunkPos::new(i32::MIN / 16, i32::MAX / 16))
                .is_some()
        );
        assert_eq!(
            seeded_nether_decoration_schedule([p; 9], 0, center)
                .unwrap()
                .count(),
            0
        );
    }
}
