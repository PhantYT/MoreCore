//! Rebuild skylight from terrain only. Level 15 falls straight down through transparent states;
//! after the first attenuation, every step costs at least one, including steps down.
//! The limited diffuse range makes loaded snapshots in the 3×3 neighborhood sufficient.

use std::sync::Arc;

use morecore_data::BlockState;
use morecore_types::{ChunkPos, Direction};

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
// the bottom pad. A shape-only state can stop the ray on entry, or on exit one cell further down.
fn relevant(state: u16) -> bool {
    let state = StateInfo::of(state);
    state.light_filter() != 0 || state.light_shape() != 0
}

fn possibly_filtered(section: &Section) -> bool {
    match section.blocks().view() {
        View::Single(state) => relevant(state),
        View::Packed { palette, .. } => palette.iter().copied().any(relevant),
        View::Direct(_) => true,
    }
}

fn direct_step(above: StateInfo, here: StateInfo) -> Option<u8> {
    if here.light_filter() == MAX_LEVEL || above.occludes_toward(here, Direction::Down) {
        Some(0)
    } else {
        let filter = here.light_filter();
        (filter != 0).then_some(MAX_LEVEL - filter)
    }
}

fn sun_floor(sections: &[(usize, &Section)], x: usize, z: usize) -> (usize, u8) {
    let air = StateInfo::of(BlockState::AIR.0);
    let mut above = air;
    // One past the first cell just below the prior visited section, including the bottom pad.
    let mut exit = None;
    for &(i, section) in sections {
        let base = (i + 1) * CHUNK_SIDE;
        let ceiling = base + CHUNK_SIDE;
        if let Some(exit) = exit.filter(|&y| y != ceiling) {
            // At least one skipped section: its cells have no filter or light shape, but the
            // source on the preceding section's bottom face can still block entry to the gap.
            if let Some(level) = direct_step(above, air) {
                return (exit, level);
            }
            above = air;
        }
        if let Some(state) = section.blocks().single() {
            let here = StateInfo::of(state);
            if let Some(level) = direct_step(above, here) {
                return (ceiling, level);
            }
            if here.light_shape() != 0 {
                if let Some(level) = direct_step(here, here) {
                    return (ceiling - 1, level);
                }
            }
            above = here;
        } else {
            for y in (0..CHUNK_SIDE).rev() {
                let here = StateInfo::of(section.block(x as u32, y as u32, z as u32));
                if let Some(level) = direct_step(above, here) {
                    return (base + y + 1, level);
                }
                above = here;
            }
        }
        exit = Some(base);
    }
    if let Some(exit) = exit {
        if let Some(level) = direct_step(above, air) {
            return (exit, level);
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

    fn state_at(&self, index: usize) -> Option<StateInfo> {
        let x = index % SIDE;
        let y = index / PLANE;
        let z = index % PLANE / SIDE;
        let chunk = self.chunks[z / CHUNK_SIDE * 3 + x / CHUNK_SIDE]?;
        let state = (y / CHUNK_SIDE)
            .checked_sub(1)
            .and_then(|section| chunk.sections().get(section))
            .map_or(BlockState::AIR.0, |section| {
                section.block(x as u32, y as u32, z as u32)
            });
        Some(StateInfo::of(state))
    }

    fn visit(&mut self, source: usize, target: usize, direction: Direction, level: u8) {
        if self.levels[target] >= level - 1 {
            return;
        }
        let Some(here) = self.state_at(target) else { return };
        let next = level.saturating_sub(here.light_filter().max(1));
        if next <= self.levels[target] {
            return;
        }
        if let Some(from) = self.state_at(source) {
            if !from.occludes_toward(here, direction) {
                self.seed(target, next);
            }
        }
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
                    self.visit(index, index - 1, Direction::West, level);
                }
                if x + 1 < SIDE {
                    self.visit(index, index + 1, Direction::East, level);
                }
                if z > 0 {
                    self.visit(index, index - SIDE, Direction::North, level);
                }
                if z + 1 < SIDE {
                    self.visit(index, index + SIDE, Direction::South, level);
                }
                if index >= PLANE {
                    self.visit(index, index - PLANE, Direction::Down, level);
                }
                if index + PLANE < self.levels.len() {
                    self.visit(index, index + PLANE, Direction::Up, level);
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
    if !center.has_skylight() {
        return vec![LightLayer::Uniform(0); center.sections().len() + 2];
    }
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

pub(crate) fn calculate_from_chunks(center: &Chunk, chunks: [Option<&Chunk>; 9]) -> Vec<LightLayer> {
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
            (x > 0).then(|| (col - 1, Direction::West)),
            (x + 1 < SIDE).then(|| (col + 1, Direction::East)),
            (z > 0).then(|| (col - SIDE, Direction::North)),
            (z + 1 < SIDE).then(|| (col + SIDE, Direction::South)),
        ];
        for (other, direction) in horizontal.into_iter().flatten() {
            let other_floor = floors[other].0;
            if other_floor != height {
                for y in floor..other_floor {
                    grid.visit(y * PLANE + col, y * PLANE + other, direction, MAX_LEVEL);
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
    fn skylight_solver_keeps_a_nether_chunk_dark() {
        let center =
            Chunk::new_in_dimension(ChunkPos::new(0, 0), 0, 256, 0, morecore_types::Dimension::Nether);
        let chunks = std::array::from_fn(|_| None);
        assert_eq!(calculate(&center, &chunks), vec![LightLayer::Uniform(0); 18]);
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
            ("type=bottom,waterlogged=false", [15, 0, 0]),
            ("type=bottom,waterlogged=true", [14, 0, 0]),
            ("type=top,waterlogged=false", [0, 0, 0]),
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
    fn shape_only_block_stops_direct_sun_at_section_boundaries_and_bottom_pad() {
        let chunks = std::array::from_fn(|_| None);
        let bottom = BlockState::parse("oak_slab[type=bottom,waterlogged=false]").unwrap();
        assert_eq!(StateInfo::of(bottom.0).light_filter(), 0);
        for y in [-16, 0] {
            let mut center = empty(0, 0);
            for z in 0..16 {
                for x in 0..16 {
                    center.set_block_deferred_light(x, y, z, bottom);
                }
            }
            let layers = calculate(&center, &chunks);
            assert_eq!(light(&layers, 8, y + 1, 8), 15);
            assert_eq!(light(&layers, 8, y, 8), 15);
            assert_eq!(light(&layers, 8, y - 1, 8), 0);
        }
    }

    #[test]
    fn horizontal_light_passes_matching_slab_halves_but_not_opposite_halves() {
        let bottom = BlockState::parse("oak_slab[type=bottom,waterlogged=false]").unwrap();
        let top = BlockState::parse("oak_slab[type=top,waterlogged=false]").unwrap();
        for (next, expected) in [(bottom, 14), (top, 0)] {
            let mut center = empty(0, 0);
            center.set_block_deferred_light(7, 0, 8, bottom);
            center.set_block_deferred_light(8, 0, 8, next);
            // Isolate this edge rather than allowing light to diffuse around it through air.
            let source = 32 * PLANE + (16 + 8) * SIDE + 16 + 7;
            let mut chunks = [None; 9];
            chunks[4] = Some(&center);
            let mut grid = Grid {
                levels: vec![0; PLANE * 64],
                chunks,
                buckets: std::array::from_fn(|_| Vec::new()),
            };
            for level in [15, 11] {
                grid.levels[source] = level;
                grid.levels[source + 1] = 0;
                grid.visit(source, source + 1, Direction::East, level);
                assert_eq!(grid.levels[source + 1], if expected > 0 { level - 1 } else { 0 });
            }
        }
    }

    #[test]
    fn directly_sunlit_frontier_respects_the_shared_face() {
        let bottom = BlockState::parse("oak_slab[type=bottom,waterlogged=false]").unwrap();
        let top = BlockState::parse("oak_slab[type=top,waterlogged=false]").unwrap();
        for (next, expected) in [(bottom, 14), (top, 0)] {
            let mut center = empty(0, 0);
            center.set_block_deferred_light(7, 0, 8, bottom);
            center.set_block_deferred_light(8, 0, 8, next);
            // Roof and walls leave only the west shared face as an incoming edge.
            for (x, y, z) in [(8, 1, 8), (8, -1, 8), (9, 0, 8), (8, 0, 7), (8, 0, 9)] {
                center.set_block_deferred_light(x, y, z, stone());
            }
            let layers = calculate(&center, &std::array::from_fn(|_| None));
            assert_eq!(light(&layers, 7, 0, 8), 15);
            assert_eq!(light(&layers, 8, 0, 8), expected);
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
