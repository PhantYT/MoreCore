//! Rebuild block light from emitting states, never from possibly stale saved light arrays.
//!
//! The strongest source emits 15 and every crossed block costs at least one, so a target
//! column cannot depend on terrain outside its loaded 3×3 chunk neighborhood. Descending
//! brightness buckets settle the maximum light first and handle removals without keeping stale
//! edge values. This pass uses terrain face occlusion but does not recompute sky light.

use std::sync::Arc;

use morecore_types::{ChunkPos, Direction};

use crate::{Chunk, LightLayer, Section, palette::View, section::SECTION_BLOCKS, state::StateInfo};

const SIDE: usize = 48;
const PLANE: usize = SIDE * SIDE;
const CHUNK_SIDE: usize = 16;
const MAX_LEVEL: u8 = 15;

fn section_may_emit(section: &Section) -> bool {
    if section.is_empty() {
        return false;
    }
    let emits = |state| StateInfo::of(state).emission() > 0;
    match section.blocks().view() {
        View::Single(state) => emits(state),
        View::Packed { palette, .. } => palette.iter().copied().any(emits),
        // No palette: avoid a full block scan just for a preliminary query.
        View::Direct(_) => true,
    }
}

/// Cheap conservative prefilter. A positive result can include unused palette entries or a
/// section without a palette; a negative result guarantees the chunk has no emitting state.
pub fn may_emit(chunk: &Chunk) -> bool {
    chunk.sections().iter().any(section_may_emit)
}

struct Grid<'a> {
    chunks: [Option<&'a Chunk>; 9],
    levels: Vec<u8>,
    buckets: [Vec<usize>; 16],
}

impl<'a> Grid<'a> {
    fn new(height: usize, chunks: [Option<&'a Chunk>; 9]) -> Self {
        Self {
            chunks,
            levels: vec![0; PLANE * height],
            buckets: std::array::from_fn(|_| Vec::new()),
        }
    }

    fn set(&mut self, index: usize, level: u8) {
        self.levels[index] = level;
        if level > 1 {
            self.buckets[usize::from(level)].push(index);
        }
    }

    fn state(&self, x: usize, y: usize, z: usize) -> Option<StateInfo> {
        let chunk = self.chunks[z / CHUNK_SIDE * 3 + x / CHUNK_SIDE]?;
        let state = (y / CHUNK_SIDE)
            .checked_sub(1)
            .and_then(|section| chunk.sections().get(section))
            .map_or(morecore_data::BlockState::AIR.0, |section| {
                section.block(x as u32, y as u32, z as u32)
            });
        Some(StateInfo::of(state))
    }

    fn visit(&mut self, index: usize, level: u8, source: StateInfo, direction: Direction) {
        if self.levels[index] >= level - 1 {
            return;
        }
        let Some(destination) = self.state(index % SIDE, index / PLANE, index % PLANE / SIDE) else {
            // No terrain was provided here. Do not invent a light tunnel through unknown blocks.
            return;
        };
        let next = level.saturating_sub(destination.light_filter().max(1));
        if next > self.levels[index] && !source.occludes_toward(destination, direction) {
            self.set(index, next);
        }
    }

    fn spread(&mut self, height: usize) {
        for level in (2..=MAX_LEVEL).rev() {
            while let Some(index) = self.buckets[usize::from(level)].pop() {
                if self.levels[index] != level {
                    continue;
                }
                let x = index % SIDE;
                let y = index / PLANE;
                let z = index % PLANE / SIDE;
                let Some(source) = self.state(x, y, z) else {
                    continue;
                };
                if x > 0 {
                    self.visit(index - 1, level, source, Direction::West);
                }
                if x + 1 < SIDE {
                    self.visit(index + 1, level, source, Direction::East);
                }
                if z > 0 {
                    self.visit(index - SIDE, level, source, Direction::North);
                }
                if z + 1 < SIDE {
                    self.visit(index + SIDE, level, source, Direction::South);
                }
                if y > 0 {
                    self.visit(index - PLANE, level, source, Direction::Down);
                }
                if y + 1 < height {
                    self.visit(index + PLANE, level, source, Direction::Up);
                }
            }
        }
    }

    fn center_layers(&self, layers: usize) -> Vec<LightLayer> {
        (0..layers)
            .map(|section| {
                let mut values = [0; SECTION_BLOCKS];
                for y in 0..CHUNK_SIDE {
                    for z in 0..CHUNK_SIDE {
                        let at = (section * CHUNK_SIDE + y) * PLANE + (CHUNK_SIDE + z) * SIDE + CHUNK_SIDE;
                        let out = (y * CHUNK_SIDE + z) * CHUNK_SIDE;
                        values[out..out + CHUNK_SIDE].copy_from_slice(&self.levels[at..at + CHUNK_SIDE]);
                    }
                }
                LightLayer::from_levels(&values)
            })
            .collect()
    }
}

fn position_for(center: ChunkPos, slot: usize) -> Option<ChunkPos> {
    Some(ChunkPos::new(
        center.x.checked_add(slot as i32 % 3 - 1)?,
        center.z.checked_add(slot as i32 / 3 - 1)?,
    ))
}

fn distance_from_center(axis: usize) -> usize {
    if axis < CHUNK_SIDE {
        CHUNK_SIDE - axis
    } else {
        axis.saturating_sub(CHUNK_SIDE * 2 - 1)
    }
}

/// Recompute the target's block-light layers, including the two vertical padding sections.
/// Slots are row-major (northwest, north, northeast, west, center, east, southwest, south,
/// southeast). Slot 4 is always replaced by `center`. Missing or mismatched neighbors provide
/// no illumination and are never generated or loaded by this function.
pub fn calculate(center: &Chunk, neighbors: &[Option<Arc<Chunk>>; 9]) -> Vec<LightLayer> {
    let chunks = std::array::from_fn(|slot| {
        if slot == 4 {
            Some(center)
        } else {
            neighbors[slot].as_deref().filter(|chunk| {
                Some(chunk.pos()) == position_for(center.pos(), slot)
                    && chunk.dimension() == center.dimension()
                    && chunk.min_y() == center.min_y()
                    && chunk.sections().len() == center.sections().len()
            })
        }
    });
    calculate_from_chunks(center, chunks)
}

/// Atomically relight the center of a complete, owned 3×3 neighborhood.
/// Unlike the live best-effort calculation, no malformed or missing neighbor
/// is silently treated as dark terrain. Other chunks and sky light are untouched.
/// Saved block light, even if stale, is never used as an input.
pub fn relight_complete_center(chunks: &mut [Chunk; 9]) -> Option<()> {
    let center = &chunks[4];
    for (slot, chunk) in chunks.iter().enumerate() {
        if Some(chunk.pos()) != position_for(center.pos(), slot)
            || chunk.dimension() != center.dimension()
            || chunk.min_y() != center.min_y()
            || chunk.sections().len() != center.sections().len()
        {
            return None;
        }
    }
    let light = calculate_from_chunks(center, std::array::from_fn(|slot| Some(&chunks[slot])));
    chunks[4].replace_block_light(light);
    Some(())
}

pub(crate) fn calculate_from_chunks(center: &Chunk, chunks: [Option<&Chunk>; 9]) -> Vec<LightLayer> {
    let layers = center.sections().len() + 2;
    let height = layers * CHUNK_SIDE;
    let mut grid = None;
    for (slot, chunk) in chunks.iter().enumerate() {
        let Some(chunk) = chunk else { continue };
        let x_base = slot % 3 * CHUNK_SIDE;
        let z_base = slot / 3 * CHUNK_SIDE;
        for (section, blocks) in chunk.sections().iter().enumerate() {
            if !section_may_emit(blocks) {
                continue;
            }
            let y_base = (section + 1) * CHUNK_SIDE;
            for local in 0..SECTION_BLOCKS {
                let level = StateInfo::of(blocks.blocks().get(local))
                    .emission()
                    .min(MAX_LEVEL);
                if level == 0 {
                    continue;
                }
                let x = x_base + (local & 15);
                let z = z_base + (local >> 4 & 15);
                if distance_from_center(x) + distance_from_center(z) >= usize::from(level) {
                    // This source cannot reach the requested column even with an all-air path.
                    continue;
                }
                let y = y_base + (local >> 8);
                grid.get_or_insert_with(|| Grid::new(height, chunks))
                    .set(y * PLANE + z * SIDE + x, level);
            }
        }
    }
    if let Some(mut grid) = grid {
        grid.spread(height);
        grid.center_layers(layers)
    } else {
        vec![LightLayer::Uniform(0); layers]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::BlockState;

    fn empty(x: i32, z: i32) -> Chunk {
        Chunk::new(ChunkPos::new(x, z), -16, 32, 0)
    }

    fn state(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    fn light(layers: &[LightLayer], x: i32, y: i32, z: i32) -> u8 {
        layers[(((y + 16) >> 4) + 1) as usize].get(crate::section::block_index(x as u32, y as u32, z as u32))
    }

    #[test]
    fn rechecks_live_emission_instead_of_trusting_prior_light() {
        let mut center = empty(0, 0);
        let neighbors = std::array::from_fn(|_| None);
        let on = state("minecraft:redstone_lamp[lit=true]");
        let off = state("minecraft:redstone_lamp[lit=false]");
        assert!(!may_emit(&center));
        assert_eq!(calculate(&center, &neighbors), vec![LightLayer::Uniform(0); 4]);
        center.set_block(0, 0, 0, on);
        assert!(may_emit(&center));
        let lit = calculate(&center, &neighbors);
        assert_eq!(light(&lit, 0, 0, 0), 15);
        assert_eq!(light(&lit, 14, 0, 0), 1);
        assert_eq!(light(&lit, 15, 0, 0), 0);
        center.set_block(0, 0, 0, off);
        assert_eq!(calculate(&center, &neighbors), vec![LightLayer::Uniform(0); 4]);
    }

    #[test]
    fn opacity_routes_around_a_wall_and_padding_has_block_light_but_unchanged_sky() {
        let mut center = empty(0, 0);
        let wall = state("minecraft:stone");
        center.set_block(8, -16, 8, state("minecraft:glowstone"));
        center.set_block(9, -16, 8, wall);
        let prior_sky = center.sky_light().to_vec();
        let layers = calculate(&center, &std::array::from_fn(|_| None));
        assert_eq!(light(&layers, 8, -16, 8), 15);
        assert_eq!(light(&layers, 9, -16, 8), 0);
        assert_eq!(light(&layers, 10, -16, 8), 11);
        assert_eq!(light(&layers, 8, -17, 8), 14);
        assert_eq!(light(&layers, 8, -30, 8), 1);
        assert_eq!(light(&layers, 8, -31, 8), 0);
        assert_eq!(center.sky_light(), prior_sky);
    }

    #[test]
    fn double_slabs_block_light_while_single_slabs_only_attenuate() {
        let mut center = empty(0, 0);
        let neighbors = std::array::from_fn(|_| None);
        center.set_block(8, 0, 8, state("glowstone"));
        center.set_block(9, 0, 8, state("oak_slab[type=bottom,waterlogged=false]"));
        let layers = calculate(&center, &neighbors);
        assert_eq!(light(&layers, 9, 0, 8), 14);
        assert_eq!(light(&layers, 10, 0, 8), 13);

        center.set_block(9, 0, 8, state("oak_slab[type=double,waterlogged=false]"));
        let layers = calculate(&center, &neighbors);
        assert_eq!(light(&layers, 9, 0, 8), 0);
        assert_eq!(light(&layers, 10, 0, 8), 11); // around, not through the slab
    }

    #[test]
    fn diagonals_cross_two_loaded_faces_and_wrong_snapshots_are_ignored() {
        let center = empty(-2, -3);
        let mut northwest = empty(-3, -4);
        northwest.set_block(15, 0, 15, state("minecraft:glowstone"));
        let mut chunks = std::array::from_fn(|_| None);
        chunks[0] = Some(Arc::new(northwest));
        assert_eq!(light(&calculate(&center, &chunks), 0, 0, 0), 0);
        chunks[1] = Some(Arc::new(empty(-2, -4)));
        assert_eq!(light(&calculate(&center, &chunks), 0, 0, 0), 13);
        assert_eq!(light(&calculate(&center, &chunks), 1, 0, 0), 12);
        chunks[1] = Some(Arc::new(empty(-1, -3))); // wrong slot, not a way from NW to center
        assert_eq!(light(&calculate(&center, &chunks), 0, 0, 0), 0);
    }

    #[test]
    fn stronger_light_wins_across_a_negative_coordinate_seam() {
        let mut center = empty(-2, -3);
        center.set_block(2, 0, 8, state("minecraft:torch"));
        let mut west = empty(-3, -3);
        west.set_block(15, 0, 8, state("minecraft:glowstone"));
        let mut chunks = std::array::from_fn(|_| None);
        chunks[3] = Some(Arc::new(west));
        let layers = calculate(&center, &chunks);
        assert_eq!(light(&layers, 0, 0, 8), 14);
        assert_eq!(light(&layers, 1, 0, 8), 13);
        assert_eq!(light(&layers, 2, 0, 8), 14);
        assert_eq!(light(&layers, 3, 0, 8), 13);
    }
    #[test]
    fn complementary_slab_faces_stop_block_light_but_matching_faces_are_open() {
        let mut center = empty(0, 0);
        let chunks = std::array::from_fn(|_| None);
        let bottom = state("minecraft:stone_slab[type=bottom]");
        let top = state("minecraft:stone_slab[type=top]");
        center.set_block(4, 0, 8, state("minecraft:torch"));
        center.set_block(5, 0, 8, bottom);
        center.set_block(6, 0, 8, top);
        let levels = calculate(&center, &chunks);
        assert_eq!(light(&levels, 5, 0, 8), 13);
        assert_eq!(
            light(&levels, 6, 0, 8),
            10,
            "light must take the four-step detour"
        );
        center.set_block(6, 0, 8, bottom);
        let levels = calculate(&center, &chunks);
        assert_eq!(
            light(&levels, 6, 0, 8),
            12,
            "matching slab halves leave a direct path"
        );
    }

    #[test]
    fn padded_nether_block_light_matches_native_java_neighborhood() {
        use morecore_data::biome_by_name;
        use morecore_types::Dimension;
        use std::fmt::Write as _;

        let biome = biome_by_name("minecraft:nether_wastes").unwrap();
        let mut chunks = std::array::from_fn::<_, 9, _>(|index| {
            let x = (index % 3) as i32 - 1;
            let z = (index / 3) as i32 - 1;
            Chunk::new_in_dimension(ChunkPos::new(x, z), 0, 128, biome, Dimension::Nether)
        });
        let lava = state("lava[level=0]");
        chunks[3].set_block_deferred_light(15, 127, 7, lava).unwrap();
        chunks[0]
            .set_block_deferred_light(15, 80, 15, state("glowstone"))
            .unwrap();
        chunks[5].set_block_deferred_light(0, 1, 12, lava).unwrap();
        chunks[4]
            .set_block_deferred_light(0, 127, 7, state("basalt"))
            .unwrap();
        chunks[4]
            .set_block_deferred_light(1, 127, 8, state("blackstone"))
            .unwrap();
        let mut complete = chunks.map(|chunk| chunk.into_unlit_nether_envelope().unwrap());
        // A dirty saved layer and an unavailable neighbor must not accidentally
        // produce a partially admitted offline image.
        let stale = vec![LightLayer::Uniform(15); 18];
        complete[4].replace_block_light(stale.clone());
        complete.swap(0, 3);
        assert_eq!(relight_complete_center(&mut complete), None);
        assert_eq!(complete[4].block_light(), stale);
        complete.swap(0, 3);
        let invalid = Chunk::new_in_dimension(complete[5].pos(), 0, 128, biome, Dimension::Nether);
        let east = std::mem::replace(&mut complete[5], invalid);
        assert_eq!(relight_complete_center(&mut complete), None);
        assert_eq!(complete[4].block_light(), stale);
        complete[5] = east;
        let old_neighbor_light = complete[3].block_light().to_vec();
        let old_sky = complete[4].sky_light().to_vec();
        assert_eq!(relight_complete_center(&mut complete), Some(()));
        assert_eq!(complete[3].block_light(), old_neighbor_light);
        assert_eq!(complete[4].sky_light(), old_sky);
        let layers = complete[4].block_light();
        assert_eq!(layers.len(), 18);

        let mut actual = String::new();
        for (i, layer) in layers.iter().enumerate() {
            let mut digest = 0xcbf2_9ce4_8422_2325_u64;
            let mut count = 0;
            let mut total = 0;
            for index in 0..SECTION_BLOCKS {
                let value = layer.get(index);
                digest = (digest ^ u64::from(value)).wrapping_mul(0x0100_0000_01b3);
                count += usize::from(value != 0);
                total += usize::from(value);
            }
            writeln!(actual, "section {} {digest:016x} {count} {total}", i as i32 - 1).unwrap();
        }

        // Opaque basalt, light around it, air above the roof, extinction,
        // diagonal chunk, and bottom padding, in the same order as the native probe.
        for (x, y, z) in [
            (0, 127, 7),
            (1, 127, 7),
            (0, 128, 7),
            (0, 140, 7),
            (0, 141, 7),
            (0, 80, 0),
            (15, 0, 12),
            (15, -1, 12),
            (15, -12, 12),
            (15, -13, 12),
        ] {
            let layer = ((y >> 4) + 1) as usize;
            let index = crate::section::block_index(x, y as u32, z);
            let value = layers[layer].get(index);
            writeln!(actual, "block {x} {y} {z} {value}").unwrap();
        }
        let reference = include_str!("../../../tools/datagen/worldgen-nether-block-light-1.21.11.txt");
        assert_eq!(actual, reference.replace("\r\n", "\n"));
        // The Windows checkout previously used CRLF even though light levels matched.
        let windows_checkout = reference.replace("\r\n", "\n").replace('\n', "\r\n");
        assert_eq!(actual, windows_checkout.replace("\r\n", "\n"));
    }
}
