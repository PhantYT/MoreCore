//! A chunk column: sections from the dimension's bottom to its top, light layers (one extra below
//! and above, as on the wire) and heightmaps.

#[path = "chunk_nbt.rs"]
pub mod nbt;

use morecore_data::BlockState;
use morecore_types::{ChunkPos, Dimension, Direction, ProtocolVersion};

use crate::light::LightLayer;
use crate::section::{Section, block_index};
use crate::state::StateInfo;

/// Quick vertical estimate for newly loaded terrain; the background engine adds diffusion.
#[inline]
fn light_below(level: u8, above: StateInfo, here: StateInfo) -> u8 {
    if level == 0 || above.occludes_toward(here, Direction::Down) {
        0
    } else {
        level.saturating_sub(here.light_filter())
    }
}

/// Heightmaps kept for every chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightmapKind {
    /// Highest non-air block.
    WorldSurface,
    /// Highest block that blocks motion or contains a fluid.
    MotionBlocking,
    /// Like `MotionBlocking`, ignoring leaves.
    MotionBlockingNoLeaves,
    /// Highest block that blocks motion.
    OceanFloor,
}

impl HeightmapKind {
    pub const ALL: [HeightmapKind; 4] = [
        HeightmapKind::WorldSurface,
        HeightmapKind::MotionBlocking,
        HeightmapKind::MotionBlockingNoLeaves,
        HeightmapKind::OceanFloor,
    ];

    #[inline]
    pub fn matches(self, s: StateInfo) -> bool {
        match self {
            Self::WorldSurface => !s.is_air(),
            Self::MotionBlocking => s.blocks_motion() || s.has_fluid(),
            Self::MotionBlockingNoLeaves => (s.blocks_motion() || s.has_fluid()) && !s.is_leaves(),
            Self::OceanFloor => s.blocks_motion(),
        }
    }

    /// Key in NBT (chunk packets before 1.21.5, Anvil).
    pub fn key(self) -> &'static str {
        match self {
            Self::WorldSurface => "WORLD_SURFACE",
            Self::MotionBlocking => "MOTION_BLOCKING",
            Self::MotionBlockingNoLeaves => "MOTION_BLOCKING_NO_LEAVES",
            Self::OceanFloor => "OCEAN_FLOOR",
        }
    }

    /// Network id in chunk packets since 1.21.5.
    pub fn network_id(self) -> i32 {
        match self {
            Self::WorldSurface => 1,
            Self::OceanFloor => 3,
            Self::MotionBlocking => 4,
            Self::MotionBlockingNoLeaves => 5,
        }
    }

    fn slot(self) -> usize {
        self as usize
    }
}

/// Per column (index `x + z * 16`): first free height above the highest matching block, counted
/// from the chunk bottom (0 = no matching block in the column).
type Heightmap = Box<[u16; 256]>;

#[derive(Clone, Debug)]
pub struct Chunk {
    pos: ChunkPos,
    min_y: i32,
    sections: Box<[Section]>,
    dimension: Dimension,
    /// `sections.len() + 2` layers; layer 0 is the section below the bottom.
    sky_light: Box<[LightLayer]>,
    block_light: Box<[LightLayer]>,
    heightmaps: [Heightmap; 4],
}

impl Chunk {
    /// An all-air chunk. `min_y` and `height` must be multiples of 16 (as in dimension types).
    pub fn new(pos: ChunkPos, min_y: i32, height: u32, biome: u16) -> Self {
        Self::new_in_dimension(pos, min_y, height, biome, Dimension::Overworld)
    }

    /// An all-air chunk in the specified lighting dimension.
    pub fn new_in_dimension(
        pos: ChunkPos,
        min_y: i32,
        height: u32,
        biome: u16,
        dimension: Dimension,
    ) -> Self {
        assert!(
            min_y % 16 == 0 && height % 16 == 0 && height > 0,
            "invalid chunk dimensions"
        );
        let count = (height / 16) as usize;
        Self {
            pos,
            min_y,
            sections: vec![Section::filled(BlockState::AIR.0, biome); count].into_boxed_slice(),
            dimension,
            // Even dimensions without a sky retain valid light-layer indices for packet masks.
            sky_light: vec![LightLayer::Uniform(if dimension.has_skylight() { 15 } else { 0 }); count + 2]
                .into_boxed_slice(),
            block_light: vec![LightLayer::Uniform(0); count + 2].into_boxed_slice(),
            heightmaps: std::array::from_fn(|_| Box::new([0u16; 256])),
        }
    }

    pub fn pos(&self) -> ChunkPos {
        self.pos
    }

    /// The same contents at another position (used to stamp out generated templates).
    pub fn with_pos(mut self, pos: ChunkPos) -> Self {
        self.pos = pos;
        self
    }

    /// Expand an offline, pre-lighting Nether surface snapshot to the dimension's full
    /// height. This is only valid for the verified vertical biome layout; it rejects
    /// already lit or differently shaped data instead of discarding information.
    pub fn into_unlit_nether_envelope(mut self) -> Option<Self> {
        let dim = Dimension::Nether;
        if self.dimension != dim
            || self.min_y != dim.min_y()
            || self.height() != dim.logical_height()
            || self.block_light.iter().any(|layer| !layer.is_dark())
        {
            return None;
        }
        let first = self.sections.first()?;
        let mut upper = Section::filled(BlockState::AIR.0, first.biome(0, 0, 0));
        for z in 0..4 {
            for x in 0..4 {
                let biome = first.biome(x, 0, z);
                if self
                    .sections
                    .iter()
                    .any(|section| (0..4).any(|y| section.biome(x, y, z) != biome))
                {
                    return None;
                }
                for y in 0..4 {
                    upper.set_biome(x, y, z, biome);
                }
            }
        }
        upper.compact();
        let section_count = (dim.height() / 16) as usize;
        let mut sections = self.sections.into_vec();
        sections.resize(section_count, upper);
        self.sections = sections.into_boxed_slice();
        self.sky_light = vec![LightLayer::Uniform(0); section_count + 2].into_boxed_slice();
        self.block_light = self.sky_light.clone();
        Some(self)
    }

    /// Lowest block y.
    pub fn min_y(&self) -> i32 {
        self.min_y
    }

    /// Height in blocks.
    pub fn height(&self) -> u32 {
        self.sections.len() as u32 * 16
    }

    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// Section containing block `y`, if inside the chunk.
    pub fn section_at(&self, y: i32) -> Option<&Section> {
        self.section_index(y).map(|i| &self.sections[i])
    }

    #[inline]
    fn section_index(&self, y: i32) -> Option<usize> {
        let rel = y.checked_sub(self.min_y)?;
        if rel < 0 {
            return None;
        }
        let i = (rel >> 4) as usize;
        (i < self.sections.len()).then_some(i)
    }

    /// Block at local `x`, `z` (taken modulo 16) and world `y`; air outside the height range.
    #[inline]
    pub fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
        match self.section_index(y) {
            Some(i) => BlockState(self.sections[i].block(x as u32, y as u32, z as u32)),
            None => BlockState::AIR,
        }
    }

    /// Sets a block and returns the previous state, or `None` if `y` is outside the chunk.
    /// Heightmaps and sky light of the column are updated.
    pub fn set_block(&mut self, x: i32, y: i32, z: i32, state: BlockState) -> Option<BlockState> {
        self.set_block_inner(x, y, z, state, true)
    }

    /// Edit terrain and heightmaps without changing the last published light. A region can hand
    /// the new terrain to the background engine and publish its result as one coherent update.
    pub fn set_block_deferred_light(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        state: BlockState,
    ) -> Option<BlockState> {
        self.set_block_inner(x, y, z, state, false)
    }

    fn set_block_inner(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        state: BlockState,
        update_sky: bool,
    ) -> Option<BlockState> {
        let i = self.section_index(y)?;
        let old = self.sections[i].set_block(x as u32, y as u32, z as u32, state.0);
        if old != state.0 {
            let (x, z) = ((x & 15) as usize, (z & 15) as usize);
            let new = StateInfo::of(state.0);
            self.update_heightmaps(x, (y - self.min_y) as usize, z, new);
            if self.has_skylight() && update_sky && new.light_blocking_changed(StateInfo::of(old)) {
                self.recalculate_sky_column(x, z);
            }
        }
        Some(BlockState(old))
    }

    /// Biome at local `x`, `z` and world `y` (in blocks).
    pub fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        let y = y.clamp(self.min_y, self.min_y + self.height() as i32 - 1);
        let i = ((y - self.min_y) >> 4) as usize;
        self.sections[i].biome((x as u32 >> 2) & 3, (y as u32 >> 2) & 3, (z as u32 >> 2) & 3)
    }

    pub fn set_biome(&mut self, x: i32, y: i32, z: i32, biome: u16) {
        if let Some(i) = self.section_index(y) {
            self.sections[i].set_biome(
                (x as u32 >> 2) & 3,
                (y as u32 >> 2) & 3,
                (z as u32 >> 2) & 3,
                biome,
            );
        }
    }

    /// World y of the first free block above the highest block matching `kind` (the chunk bottom
    /// if the column has none).
    pub fn height_at(&self, kind: HeightmapKind, x: i32, z: i32) -> i32 {
        self.min_y + i32::from(self.heightmaps[kind.slot()][((x & 15) + (z & 15) * 16) as usize])
    }

    /// Raw heightmap values (first free height above the chunk bottom per `x + z * 16` column).
    pub fn heightmap(&self, kind: HeightmapKind) -> &[u16; 256] {
        &self.heightmaps[kind.slot()]
    }

    /// Whether this chunk belongs to a dimension with sky light.
    pub fn has_skylight(&self) -> bool {
        self.dimension.has_skylight()
    }

    /// Whether this dimension's registry enables sky light for the specified client.
    pub fn has_skylight_for(&self, version: ProtocolVersion) -> bool {
        self.dimension.has_skylight_for(version)
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }

    /// Light layers including the one below and the one above the chunk.
    pub fn sky_light(&self) -> &[LightLayer] {
        &self.sky_light
    }

    pub fn block_light(&self) -> &[LightLayer] {
        &self.block_light
    }

    /// Install calculated block light, including the two padding layers; sky is independent.
    pub fn replace_block_light(&mut self, layers: Vec<LightLayer>) {
        assert_eq!(layers.len(), self.block_light.len(), "wrong block light height");
        self.block_light = layers.into_boxed_slice();
    }

    /// Install calculated sky light independently of block light.
    pub fn replace_sky_light(&mut self, layers: Vec<LightLayer>) {
        assert_eq!(layers.len(), self.sky_light.len(), "wrong sky light height");
        if self.has_skylight() {
            self.sky_light = layers.into_boxed_slice();
        }
    }

    /// Sky light at local `x`, `z` and world `y` (outside lighting depends on the dimension).
    pub fn sky_light_at(&self, x: i32, y: i32, z: i32) -> u8 {
        self.light_at(&self.sky_light, x, y, z, if self.has_skylight() { 15 } else { 0 })
    }

    pub fn block_light_at(&self, x: i32, y: i32, z: i32) -> u8 {
        self.light_at(&self.block_light, x, y, z, 0)
    }

    fn light_at(&self, layers: &[LightLayer], x: i32, y: i32, z: i32, outside: u8) -> u8 {
        let layer = ((i64::from(y) - i64::from(self.min_y)) >> 4) + 1;
        match usize::try_from(layer).ok().and_then(|l| layers.get(l)) {
            Some(l) => l.get(block_index(x as u32, y as u32, z as u32)),
            None => outside,
        }
    }

    fn update_heightmaps(&mut self, x: usize, rel_y: usize, z: usize, info: StateInfo) {
        let col = x + z * 16;
        for kind in HeightmapKind::ALL {
            let h = self.heightmaps[kind.slot()][col] as usize;
            if kind.matches(info) {
                if rel_y + 1 > h {
                    self.heightmaps[kind.slot()][col] = (rel_y + 1) as u16;
                }
            } else if rel_y + 1 == h {
                let new = self.scan_down(kind, x, z, rel_y);
                self.heightmaps[kind.slot()][col] = new;
            }
        }
    }

    /// First free height above the highest matching block strictly below `below` (relative y).
    fn scan_down(&self, kind: HeightmapKind, x: usize, z: usize, below: usize) -> u16 {
        let mut y = below;
        while y > 0 {
            y -= 1;
            let s = &self.sections[y >> 4];
            if s.is_empty() && !kind.matches(StateInfo::of(BlockState::AIR.0)) {
                y &= !15; // skip the rest of an empty section
                continue;
            }
            if kind.matches(StateInfo::of(s.block(x as u32, y as u32, z as u32))) {
                return (y + 1) as u16;
            }
        }
        0
    }

    /// Recomputes all heightmaps with one descending scan per column. A block's
    /// decoded state is shared by the remaining predicates; a map stops at its first hit.
    pub fn recalculate_heightmaps(&mut self) {
        let skip_empty = !HeightmapKind::ALL
            .into_iter()
            .any(|kind| kind.matches(StateInfo::of(BlockState::AIR.0)));
        for z in 0..16 {
            for x in 0..16 {
                let heights = self.scan_heightmaps(x, z, skip_empty);
                for (map, height) in self.heightmaps.iter_mut().zip(heights) {
                    map[x as usize + z as usize * 16] = height;
                }
            }
        }
    }

    fn scan_heightmaps(&self, x: u32, z: u32, skip_empty: bool) -> [u16; 4] {
        let mut heights = [0; 4];
        let mut pending = (1_u8 << HeightmapKind::ALL.len()) - 1;
        for (index, section) in self.sections.iter().enumerate().rev() {
            if skip_empty && section.is_empty() {
                continue;
            }
            for y in (0..16_u32).rev() {
                let info = StateInfo::of(section.block(x, y, z));
                for kind in HeightmapKind::ALL {
                    let slot = kind.slot();
                    let bit = 1 << slot;
                    if pending & bit != 0 && kind.matches(info) {
                        heights[slot] = (index * 16 + y as usize + 1) as u16;
                        pending &= !bit;
                    }
                }
                if pending == 0 {
                    return heights;
                }
            }
        }
        heights
    }

    /// Recomputes sky light top-down per column, using opacity and occluding vertical faces,
    /// and resets block light. Horizontal propagation and block light sources are handled by the
    /// light engine (milestone M2); flat and empty worlds are exact with this.
    pub fn recalculate_light(&mut self) {
        self.block_light.fill(LightLayer::Uniform(0));
        if !self.has_skylight() {
            return;
        }
        let mut levels = [15u8; 256];
        // This vertical estimate only subtracts light. Background lateral diffusion is
        // separate, so a dark column cannot light up again at a lower block.
        let mut lit_columns = levels.len();
        let air = StateInfo::of(BlockState::AIR.0);
        let mut above = [air; 256];
        let layers = self.sky_light.len();
        let mut buf = [0u8; 4096];
        for li in (0..layers).rev() {
            if lit_columns == 0 {
                // Includes the packet padding layer below the world.
                self.sky_light[..=li].fill(LightLayer::Uniform(0));
                break;
            }
            let section = li.checked_sub(1).and_then(|i| self.sections.get(i));
            let uniform = match section {
                None => Some(air),
                Some(s) => s.blocks().single().map(StateInfo::of),
            };
            let pass_through = uniform.is_some_and(|s| s.light_filter() == 0 && s.light_shape() == 0)
                && above.iter().all(|s| s.light_shape() == 0);
            if pass_through {
                let first = levels[0];
                if levels.iter().all(|&l| l == first) {
                    self.sky_light[li] = LightLayer::Uniform(first);
                    continue;
                }
                for y in 0..16 {
                    buf[y << 8..(y + 1) << 8].copy_from_slice(&levels);
                }
            } else {
                for y in (0..16u32).rev() {
                    for col in 0..256u32 {
                        let i = col as usize;
                        let n = ((y << 8) | col) as usize;
                        if levels[i] == 0 {
                            buf[n] = 0;
                            continue;
                        }
                        let here = uniform.unwrap_or_else(|| {
                            StateInfo::of(section.expect("padding is uniform air").block(
                                col & 15,
                                y,
                                col >> 4,
                            ))
                        });
                        let level = light_below(levels[i], above[i], here);
                        levels[i] = level;
                        if level == 0 {
                            lit_columns -= 1;
                            above[i] = air; // Its shape cannot affect any lower result.
                        } else {
                            above[i] = here;
                        }
                        buf[n] = level;
                    }
                    if lit_columns == 0 {
                        buf[..(y as usize * 256)].fill(0);
                        break;
                    }
                }
            }
            self.sky_light[li] = LightLayer::from_levels(&buf);
        }
    }

    /// Recomputes the sky light of one column (after a block change).
    fn recalculate_sky_column(&mut self, x: usize, z: usize) {
        let mut level = 15u8;
        let air = StateInfo::of(BlockState::AIR.0);
        let mut above = air;
        for li in (0..self.sky_light.len()).rev() {
            let section = li.checked_sub(1).and_then(|i| self.sections.get(i));
            for y in (0..16u32).rev() {
                let here = section.map_or(air, |s| StateInfo::of(s.block(x as u32, y, z as u32)));
                level = light_below(level, above, here);
                above = here;
                self.sky_light[li].set(block_index(x as u32, y, z as u32), level);
            }
            self.sky_light[li].compact();
        }
    }

    /// Shrinks palettes and light layers.
    pub fn compact(&mut self) {
        self.sections.iter_mut().for_each(Section::compact);
        self.sky_light.iter_mut().for_each(LightLayer::compact);
        self.block_light.iter_mut().for_each(LightLayer::compact);
    }

    /// Approximate heap bytes used (sections, light, heightmaps).
    pub fn heap_size(&self) -> usize {
        self.sections
            .iter()
            .map(|s| s.heap_size() + std::mem::size_of::<Section>())
            .sum::<usize>()
            + self
                .sky_light
                .iter()
                .chain(self.block_light.iter())
                .map(|l| l.heap_size() + 16)
                .sum::<usize>()
            + 4 * 512
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dimensions_without_skylight_remain_dark_after_edits_and_relighting() {
        let mut chunk = Chunk::new_in_dimension(ChunkPos::new(0, 0), 0, 16, 0, Dimension::Nether);
        assert!(!chunk.has_skylight());
        chunk.replace_sky_light(vec![LightLayer::Uniform(15); 3]);
        let torch = BlockState::parse("minecraft:torch").unwrap();
        let stone = BlockState::parse("minecraft:stone").unwrap();
        chunk.set_block(0, 1, 0, stone);
        chunk.set_block(0, 1, 0, torch);
        chunk.recalculate_light();
        let block = crate::block_light::calculate(&chunk, &std::array::from_fn(|_| None));
        chunk.replace_block_light(block);
        for y in [i32::MIN, -16, 1, 16, i32::MAX] {
            assert_eq!(chunk.sky_light_at(0, y, 0), 0);
        }
        assert_eq!(chunk.sky_light(), vec![LightLayer::Uniform(0); 3]);
        assert_eq!(chunk.block_light_at(0, 1, 0), 14);
        assert_eq!(chunk.block_light_at(1, 1, 0), 13);
    }

    use super::*;

    fn state(s: &str) -> BlockState {
        BlockState::parse(s).unwrap()
    }

    #[test]
    fn vertical_faces_are_checked_across_light_sections() {
        let mut chunk = Chunk::new(ChunkPos::new(0, 0), 0, 32, 0);
        let top = BlockState::parse("oak_slab[type=top,waterlogged=false]").unwrap();
        let bottom = BlockState::parse("oak_slab[type=bottom,waterlogged=false]").unwrap();

        chunk.set_block(5, 16, 5, bottom);
        assert_eq!(chunk.sky_light_at(5, 16, 5), 15);
        assert_eq!(chunk.sky_light_at(5, 15, 5), 0);
        chunk.recalculate_light();
        assert_eq!(chunk.sky_light_at(5, 16, 5), 15);
        assert_eq!(chunk.sky_light_at(5, 15, 5), 0);

        chunk.set_block(5, 16, 5, top);
        assert_eq!(chunk.sky_light_at(5, 17, 5), 15);
        assert_eq!(chunk.sky_light_at(5, 16, 5), 0);
        assert_eq!(chunk.sky_light_at(5, 15, 5), 0);
        chunk.recalculate_light();
        assert_eq!(chunk.sky_light_at(5, 16, 5), 0);
        assert_eq!(chunk.sky_light_at(5, 15, 5), 0);

        chunk.set_block(5, 16, 5, BlockState::AIR);
        assert_eq!(chunk.sky_light_at(5, 15, 5), 15);
    }

    fn recalculate_light_before(c: &mut Chunk) {
        c.block_light.fill(LightLayer::Uniform(0));
        if !c.has_skylight() {
            return;
        }
        let mut levels = [15u8; 256];
        let air = StateInfo::of(BlockState::AIR.0);
        let mut above = [air; 256];
        let layers = c.sky_light.len();
        let mut buf = [0u8; 4096];
        for li in (0..layers).rev() {
            let section = li.checked_sub(1).and_then(|i| c.sections.get(i));
            let uniform = match section {
                None => Some(air),
                Some(s) => s.blocks().single().map(StateInfo::of),
            };
            let pass_through = uniform.is_some_and(|s| s.light_filter() == 0 && s.light_shape() == 0)
                && above.iter().all(|s| s.light_shape() == 0);
            if pass_through {
                let first = levels[0];
                if levels.iter().all(|&l| l == first) {
                    c.sky_light[li] = LightLayer::Uniform(first);
                    continue;
                }
                for y in 0..16 {
                    buf[y << 8..(y + 1) << 8].copy_from_slice(&levels);
                }
            } else {
                for y in (0..16u32).rev() {
                    for col in 0..256u32 {
                        let here = uniform.unwrap_or_else(|| {
                            StateInfo::of(section.expect("padding is uniform air").block(
                                col & 15,
                                y,
                                col >> 4,
                            ))
                        });
                        let i = col as usize;
                        levels[i] = light_below(levels[i], above[i], here);
                        above[i] = here;
                        buf[((y << 8) | col) as usize] = levels[i];
                    }
                }
            }
            c.sky_light[li] = LightLayer::from_levels(&buf);
        }
    }

    #[test]
    fn dark_skylight_short_circuit_matches_the_original_layers() {
        let palette = [
            BlockState::AIR,
            state("stone"),
            state("glass"),
            state("water"),
            state("oak_leaves"),
            state("oak_slab[type=top,waterlogged=false]"),
            state("oak_slab[type=bottom,waterlogged=false]"),
            state("oak_stairs[facing=north,half=bottom]"),
            state("glowstone"),
        ];

        for dimension in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
            for scenario in 0..4 {
                let min = dimension.min_y();
                let h = dimension.height();
                let mut chunk = Chunk::new_in_dimension(ChunkPos::new(-1, 2), min, h, 0, dimension);
                let mut seed = 0xa1b2_c3d4_u32 ^ h ^ scenario;
                for z in 0..16 {
                    for x in 0..16 {
                        match scenario {
                            0 => continue, // All-air and padding.
                            1 => {
                                // All columns hit zero on a row in the upper section. Lower
                                // portions must be explicitly zeroed, regardless of old contents.
                                chunk.set_block_deferred_light(x, min + h as i32 - 4, z, palette[1]);
                                chunk.set_block_deferred_light(x, min + 1, z, palette[8]);
                            }
                            2 => {
                                // Most columns go dark but an opening, filters and partial
                                // faces let some retain skylight through several sections.
                                if (x + z * 2) % 7 != 0 {
                                    chunk.set_block_deferred_light(x, min + h as i32 - 17, z, palette[1]);
                                }
                                for n in 1..16 {
                                    let b = palette[2 + ((x + z + n) as usize % 7)];
                                    chunk.set_block_deferred_light(x, min + h as i32 - 18 - n, z, b);
                                }
                            }
                            _ => {
                                for _ in 0..33 {
                                    seed ^= seed << 13;
                                    seed ^= seed >> 17;
                                    seed ^= seed << 5;
                                    let block = palette[seed.rotate_right(11) as usize % palette.len()];
                                    chunk.set_block_deferred_light(x, min + (seed % h) as i32, z, block);
                                }
                            }
                        }
                    }
                }
                // A stale previous result must not survive, including in the lower padding.
                if chunk.has_skylight() {
                    chunk.sky_light.fill(LightLayer::Uniform(7));
                }
                chunk.block_light.fill(LightLayer::Uniform(9));
                let mut expected = chunk.clone();
                recalculate_light_before(&mut expected);
                chunk.recalculate_light();
                assert_eq!(
                    chunk.sky_light, expected.sky_light,
                    "sky layers differ in {dimension:?}, scenario {scenario}"
                );
                assert_eq!(
                    chunk.block_light, expected.block_light,
                    "block layers differ in {dimension:?}, scenario {scenario}"
                );
            }
        }
    }

    #[test]
    fn heightmaps_follow_edits() {
        let mut c = Chunk::new(ChunkPos::new(0, 0), -64, 384, 0);
        c.recalculate_light();
        assert_eq!(c.height_at(HeightmapKind::WorldSurface, 3, 4), -64);
        c.set_block(3, 10, 4, state("minecraft:stone"));
        c.set_block(3, 20, 4, state("minecraft:oak_leaves"));
        c.set_block(3, 30, 4, state("minecraft:short_grass"));
        assert_eq!(c.height_at(HeightmapKind::WorldSurface, 3, 4), 31);
        assert_eq!(c.height_at(HeightmapKind::MotionBlocking, 3, 4), 21);
        assert_eq!(c.height_at(HeightmapKind::MotionBlockingNoLeaves, 3, 4), 11);
        c.set_block(3, 20, 4, BlockState::AIR);
        assert_eq!(c.height_at(HeightmapKind::MotionBlocking, 3, 4), 11);
        c.set_block(3, 30, 4, BlockState::AIR);
        c.set_block(3, 10, 4, BlockState::AIR);
        assert_eq!(c.height_at(HeightmapKind::WorldSurface, 3, 4), -64);
        assert_eq!(c.set_block(0, 320, 0, BlockState::AIR), None);
        assert_eq!(c.set_block(0, -65, 0, BlockState::AIR), None);
    }

    #[test]
    fn heightmap_rebuild_matches_the_per_kind_scan_in_all_dimensions() {
        fn compare(chunk: &mut Chunk) {
            let top = chunk.height() as usize;
            let expected: [[u16; 256]; 4] = HeightmapKind::ALL
                .map(|kind| std::array::from_fn(|col| chunk.scan_down(kind, col & 15, col >> 4, top)));
            for map in &mut chunk.heightmaps {
                map.fill(u16::MAX);
            }
            chunk.recalculate_heightmaps();
            for kind in HeightmapKind::ALL {
                assert_eq!(
                    chunk.heightmap(kind),
                    &expected[kind.slot()],
                    "heightmap mismatch on {kind:?} in {:?}",
                    chunk.dimension()
                );
            }
        }

        // Edit section palettes directly so this checks the rebuild rather than incremental heights.
        fn put(chunk: &mut Chunk, x: u32, y: u32, z: u32, block: BlockState) {
            chunk.sections[(y >> 4) as usize].set_block(x, y & 15, z, block.0);
        }

        let palette = [
            BlockState::AIR,
            state("cave_air"),
            state("void_air"),
            state("stone"),
            state("short_grass"),
            state("water"),
            state("oak_leaves"),
            state("oak_slab[type=top,waterlogged=true]"),
        ];
        for dimension in [Dimension::Overworld, Dimension::Nether, Dimension::End] {
            let h = dimension.height();
            let mut chunk =
                Chunk::new_in_dimension(ChunkPos::new(-8, 11), dimension.min_y(), h, 0, dimension);
            compare(&mut chunk); // Entirely empty: every height must be reset to zero.

            // Separate highest hits for all four predicates, empty sections between them,
            // and representative bottom/top edge and alternate air codes.
            for (relative_y, block) in [
                (0, palette[3]),
                (h / 2, palette[5]),
                (h - 17, palette[6]),
                (h - 1, palette[4]),
            ] {
                put(&mut chunk, 0, relative_y, 0, block);
            }
            put(&mut chunk, 15, h - 1, 15, palette[3]);
            put(&mut chunk, 0, h - 1, 15, palette[1]);
            put(&mut chunk, 15, 0, 0, palette[2]);
            compare(&mut chunk);

            let mut seed = 0x9e37_79b9_u32 ^ h;
            let mut next = || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed
            };
            for z in 0..16 {
                for x in 0..16 {
                    if (x + 3 * z) % 7 == 0 {
                        continue; // Leave some columns sparse even in nonempty sections.
                    }
                    for _ in 0..30 {
                        let y = next() % h;
                        let block = palette[next() as usize % palette.len()];
                        put(&mut chunk, x, y, z, block);
                    }
                }
            }
            compare(&mut chunk);
        }
    }

    #[test]
    fn sky_light_columns() {
        let mut c = Chunk::new(ChunkPos::new(0, 0), -64, 384, 0);
        for x in 0..16 {
            for z in 0..16 {
                c.set_block(x, 0, z, state("minecraft:stone"));
            }
        }
        c.recalculate_light();
        assert_eq!(c.sky_light_at(5, 1, 5), 15);
        assert_eq!(c.sky_light_at(5, 0, 5), 0);
        assert_eq!(c.sky_light_at(5, -64, 5), 0);
        // Uniform layers stay off the heap.
        assert_eq!(c.sky_light()[0], LightLayer::Uniform(0));
        assert_eq!(c.sky_light()[25], LightLayer::Uniform(15));
        // Opening a hole lets the sky in for that column only.
        c.set_block(5, 0, 5, state("minecraft:water"));
        assert_eq!(c.sky_light_at(5, 0, 5), 14);
        assert_eq!(c.sky_light_at(5, -10, 5), 14);
        assert_eq!(c.sky_light_at(6, -10, 6), 0);
    }

    #[test]
    fn unlit_nether_envelope_preserves_terrain_and_rejects_other_snapshots() {
        let pos = ChunkPos::new(-7, 4);
        let mut small = Chunk::new_in_dimension(pos, 0, 128, 0, Dimension::Nether);
        let rock = BlockState::default_of("netherrack").unwrap();
        small.set_block_deferred_light(3, 127, 11, rock).unwrap();
        for y in (0..128).step_by(4) {
            small.set_biome(12, y, 8, 7);
        }
        let full = small.clone().into_unlit_nether_envelope().unwrap();
        assert_eq!(full.pos(), pos);
        assert_eq!(full.min_y(), 0);
        assert_eq!(full.height(), 256);
        assert_eq!(&full.sections()[..8], small.sections());
        assert!(full.sections()[8..].iter().all(Section::is_empty));
        for kind in HeightmapKind::ALL {
            assert_eq!(full.heightmap(kind), small.heightmap(kind));
        }
        for y in 128..256 {
            assert_eq!(full.biome(12, y, 8), 7);
            assert_eq!(full.biome(11, y, 8), 0);
        }
        assert_eq!(full.block_light().len(), 18);
        assert!(full.block_light().iter().all(LightLayer::is_dark));
        assert_eq!(full.sky_light().len(), 18);
        assert!(full.sky_light().iter().all(LightLayer::is_dark));
        assert!(full.into_unlit_nether_envelope().is_none());
        assert!(Chunk::new(pos, 0, 128, 0).into_unlit_nether_envelope().is_none());
        let mut changed = small.clone();
        changed.set_biome(12, 4, 8, 0);
        assert!(changed.into_unlit_nether_envelope().is_none());
        small.block_light[1].set(0, 1);
        assert!(small.into_unlit_nether_envelope().is_none());
    }
}
