//! Rebuild skylight from terrain only. Level 15 falls straight down through transparent states;
//! after the first attenuation, every step costs at least one, including steps down.
//! The limited diffuse range makes loaded snapshots in the 3×3 neighborhood sufficient.

use std::sync::Arc;

use morecore_types::ChunkPos;

use crate::{Chunk, LightLayer, Section, palette::View, section::SECTION_BLOCKS, state::StateInfo};

const SIDE: usize = 48;
const PLANE: usize = SIDE * SIDE;
const CHUNK_SIDE: usize = 16;
const MAX_LEVEL: u8 = 15;

fn position_for(center: ChunkPos, slot: usize) -> Option<ChunkPos> {
    Some(ChunkPos::new(
        center.x.checked_add(slot as i32 % 3 - 1)?,
        center.z.checked_add(slot as i32 / 3 - 1)?,
    ))
}

// First directly attenuated cell plus one. Zero means the column is sunlit all the way through
// the bottom pad. Sections with all-transparent palettes cannot contain the attenuation boundary.
fn opacity(state: u16) -> u8 {
    StateInfo::of(state).light_filter()
}

fn possibly_filtered(section: &Section) -> bool {
    match section.blocks().view() {
        View::Single(state) => opacity(state) != 0,
        View::Packed { palette, .. } => palette.iter().copied().any(|s| opacity(s) != 0),
        View::Direct(_) => true,
    }
}

fn sun_floor(sections: &[(usize, &Section)], x: usize, z: usize) -> (usize, u8) {
    for &(i, section) in sections {
        if let Some(state) = section.blocks().single() {
            return ((i + 2) * CHUNK_SIDE, MAX_LEVEL - opacity(state));
        }
        for y in (0..CHUNK_SIDE).rev() {
            let filter = opacity(section.block(x as u32, y as u32, z as u32));
            if filter > 0 {
                return ((i + 1) * CHUNK_SIDE + y + 1, MAX_LEVEL - filter);
            }
        }
    }
    (0, 0)
}

struct Grid<'a> {
    levels: Vec<u8>,
    chunks: [Option<&'a Chunk>; 9],
    buckets: [Vec<usize>; 15],
}

impl Grid<'_> {
    fn seed(&mut self, index: usize, level: u8) {
        if level > self.levels[index] {
            self.levels[index] = level;
            if level > 1 {
                self.buckets[usize::from(level)].push(index);
            }
        }
    }

    fn visit(&mut self, index: usize, level: u8) {
        if self.levels[index] >= level - 1 {
            return;
        }
        let x = index % SIDE;
        let y = index / PLANE;
        let z = index % PLANE / SIDE;
        let Some(chunk) = self.chunks[z / CHUNK_SIDE * 3 + x / CHUNK_SIDE] else {
            return;
        };
        let opacity = (y / CHUNK_SIDE)
            .checked_sub(1)
            .and_then(|section| chunk.sections().get(section))
            .map_or(1, |section| {
                StateInfo::of(section.block(x as u32, y as u32, z as u32))
                    .light_filter()
                    .max(1)
            });
        self.seed(index, level.saturating_sub(opacity));
    }

    fn spread(&mut self) {
        for level in (2..MAX_LEVEL).rev() {
            while let Some(index) = self.buckets[usize::from(level)].pop() {
                if self.levels[index] != level {
                    continue;
                }
                let x = index % SIDE;
                let z = index % PLANE / SIDE;
                if x > 0 {
                    self.visit(index - 1, level);
                }
                if x + 1 < SIDE {
                    self.visit(index + 1, level);
                }
                if z > 0 {
                    self.visit(index - SIDE, level);
                }
                if z + 1 < SIDE {
                    self.visit(index + SIDE, level);
                }
                if index >= PLANE {
                    self.visit(index - PLANE, level);
                }
                if index + PLANE < self.levels.len() {
                    self.visit(index + PLANE, level);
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

/// Recompute target skylight, including the two vertical padding sections. Slots are row-major
/// (northwest through southeast); slot 4 is replaced by the target. Missing or mismatched chunks
/// cannot supply light or carry a path. Dimensions without skylight should not invoke this pass.
pub fn calculate(center: &Chunk, neighbors: &[Option<Arc<Chunk>>; 9]) -> Vec<LightLayer> {
    let chunks = std::array::from_fn(|slot| {
        if slot == 4 {
            Some(center)
        } else {
            neighbors[slot].as_deref().filter(|chunk| {
                Some(chunk.pos()) == position_for(center.pos(), slot)
                    && chunk.min_y() == center.min_y()
                    && chunk.sections().len() == center.sections().len()
            })
        }
    });
    let layers = center.sections().len() + 2;
    let height = layers * CHUNK_SIDE;
    let mut floors = [(height, 0); PLANE];
    for (slot, chunk) in chunks.iter().enumerate() {
        let Some(chunk) = chunk else { continue };
        let x_base = slot % 3 * CHUNK_SIDE;
        let z_base = slot / 3 * CHUNK_SIDE;
        let sections: Vec<_> = chunk
            .sections()
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, s)| possibly_filtered(s))
            .collect();
        for z in 0..CHUNK_SIDE {
            for x in 0..CHUNK_SIDE {
                floors[(z_base + z) * SIDE + x_base + x] = sun_floor(&sections, x, z);
            }
        }
    }

    // Identically flat opaque roofs (and entirely transparent neighborhoods) have no diffuser
    // frontier. Missing columns cannot provide any light, so they do not prevent this shortcut.
    let reference = floors[CHUNK_SIDE * SIDE + CHUNK_SIDE];
    if reference.1 == 0 && floors.iter().all(|&f| f == reference || f.0 == height) {
        return (0..layers)
            .map(|layer| {
                let base = layer * CHUNK_SIDE;
                if reference.0 <= base {
                    LightLayer::Uniform(MAX_LEVEL)
                } else if reference.0 >= base + CHUNK_SIDE {
                    LightLayer::Uniform(0)
                } else {
                    let mut values = [MAX_LEVEL; SECTION_BLOCKS];
                    values[..(reference.0 - base) * CHUNK_SIDE * CHUNK_SIDE].fill(0);
                    LightLayer::from_levels(&values)
                }
            })
            .collect();
    }

    let mut grid = Grid {
        levels: vec![0; PLANE * height],
        chunks,
        buckets: std::array::from_fn(|_| Vec::new()),
    };
    for (y, row) in grid.levels.chunks_exact_mut(PLANE).enumerate() {
        for (out, &(floor, _)) in row.iter_mut().zip(&floors) {
            if y >= floor {
                *out = MAX_LEVEL;
            }
        }
    }
    for (col, &(floor, first)) in floors.iter().enumerate() {
        if floor == height {
            continue;
        }
        if first > 0 {
            grid.seed((floor - 1) * PLANE + col, first);
        }
        // Only a boundary between a level-15 column and a shadow can seed horizontal diffusion.
        let x = col % SIDE;
        let z = col / SIDE;
        let horizontal = [
            (x > 0).then(|| col - 1),
            (x + 1 < SIDE).then(|| col + 1),
            (z > 0).then(|| col - SIDE),
            (z + 1 < SIDE).then(|| col + SIDE),
        ];
        for other in horizontal.into_iter().flatten() {
            let other_floor = floors[other].0;
            if other_floor != height {
                for y in floor..other_floor {
                    grid.visit(y * PLANE + other, MAX_LEVEL);
                }
            }
        }
    }
    grid.spread();
    grid.center_layers(layers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::BlockState;

    fn empty(x: i32, z: i32) -> Chunk {
        Chunk::new(ChunkPos::new(x, z), -16, 32, 0)
    }

    fn stone() -> BlockState {
        BlockState::parse("minecraft:stone").unwrap()
    }

    fn light(layers: &[LightLayer], x: i32, y: i32, z: i32) -> u8 {
        layers[(((y + 16) >> 4) + 1) as usize].get(crate::section::block_index(x as u32, y as u32, z as u32))
    }

    #[test]
    fn direct_sun_uses_the_world_and_padding_bounds() {
        let center = empty(0, 0);
        let chunks = std::array::from_fn(|_| None);
        assert_eq!(calculate(&center, &chunks), vec![LightLayer::Uniform(15); 4]);

        let mut center = center;
        for z in 0..16 {
            for x in 0..16 {
                center.set_block(x, -6, z, stone());
            }
        }
        let levels = calculate(&center, &chunks);
        assert_eq!(levels[0], LightLayer::Uniform(0));
        assert_eq!(levels[3], LightLayer::Uniform(15));
        assert_eq!(light(&levels, 8, -7, 8), 0);
        assert_eq!(light(&levels, 8, -6, 8), 0);
        assert_eq!(light(&levels, 8, -5, 8), 15);
    }

    #[test]
    fn filtered_sun_is_diffuse_even_directly_below_its_first_filter() {
        let mut center = empty(0, 0);
        let leaves = BlockState::parse("minecraft:oak_leaves").unwrap();
        let opacity = StateInfo::of(leaves.0).light_filter();
        assert!((1..=12).contains(&opacity));
        for z in 0..16 {
            for x in 0..16 {
                center.set_block(x, 0, z, leaves);
            }
        }
        let chunks = std::array::from_fn(|_| None);
        let levels = calculate(&center, &chunks);
        assert_eq!(light(&levels, 8, 1, 8), 15);
        assert_eq!(light(&levels, 8, 0, 8), 15 - opacity);
        assert_eq!(light(&levels, 8, -1, 8), 14 - opacity);
        assert_eq!(light(&levels, 8, -2, 8), 13 - opacity);
        assert_eq!(light(&levels, 8, -17, 8), 0);
    }

    #[test]
    fn a_waterlogged_slab_starts_diffusion_and_a_double_slab_stops_sun() {
        let chunks = std::array::from_fn(|_| None);
        let mut center = empty(0, 0);
        for (kind, expected) in [
            ("type=bottom,waterlogged=false", [15, 15, 15]),
            ("type=bottom,waterlogged=true", [14, 13, 12]),
            ("type=double,waterlogged=false", [0, 0, 0]),
        ] {
            let state = BlockState::parse(&format!("oak_slab[{kind}]")).unwrap();
            for z in 0..16 {
                for x in 0..16 {
                    center.set_block_deferred_light(x, 0, z, state);
                }
            }
            let layers = calculate(&center, &chunks);
            assert_eq!(light(&layers, 8, 1, 8), 15);
            assert_eq!([0, -1, -2].map(|y| light(&layers, 8, y, 8)), expected, "{kind}");
        }
    }

    #[test]
    fn open_column_illuminates_under_a_roof_and_diffuses_around_wall() {
        let mut center = empty(0, 0);
        for z in 0..16 {
            for x in 0..16 {
                if x != 0 {
                    center.set_block(x, 4, z, stone());
                }
            }
        }
        center.set_block(1, 0, 8, stone());
        let levels = calculate(&center, &std::array::from_fn(|_| None));
        assert_eq!(light(&levels, 0, -16, 8), 15);
        assert_eq!(light(&levels, 1, 0, 8), 0);
        assert_eq!(light(&levels, 2, 0, 8), 12);
        assert_eq!(light(&levels, 2, 1, 8), 13);
        assert_eq!(light(&levels, 15, 1, 8), 0);
    }

    #[test]
    fn loaded_neighbor_lights_across_negative_coordinate_seam() {
        let mut center = empty(-2, -3);
        for z in 0..16 {
            for x in 0..16 {
                center.set_block(x, 0, z, stone());
            }
        }
        let mut chunks = std::array::from_fn(|_| None);
        assert_eq!(light(&calculate(&center, &chunks), 0, -1, 8), 0);
        chunks[3] = Some(Arc::new(empty(-3, -3)));
        let levels = calculate(&center, &chunks);
        assert_eq!(light(&levels, 0, -1, 8), 14);
        assert_eq!(light(&levels, 2, -1, 8), 12);
        assert_eq!(light(&levels, 0, -17, 8), 14);
        chunks[3] = Some(Arc::new(empty(-1, -3))); // wrong slot
        assert_eq!(light(&calculate(&center, &chunks), 0, -1, 8), 0);
    }
}
