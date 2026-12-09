//! A 16×16×16 chunk section: block states, biomes (4×4×4 cells) and counters.

use crate::palette::PalettedContainer;
use crate::state::StateInfo;

/// Block states per section.
pub const SECTION_BLOCKS: usize = 4096;
/// Biome cells per section.
pub const SECTION_BIOMES: usize = 64;

/// Index of a block in a section (`x`, `y`, `z` are taken modulo 16): `y << 8 | z << 4 | x`.
#[inline]
pub const fn block_index(x: u32, y: u32, z: u32) -> usize {
    (((y & 15) << 8) | ((z & 15) << 4) | (x & 15)) as usize
}

/// Index of a biome cell in a section (cell coordinates modulo 4): `y << 4 | z << 2 | x`.
#[inline]
pub const fn biome_index(x: u32, y: u32, z: u32) -> usize {
    (((y & 3) << 4) | ((z & 3) << 2) | (x & 3)) as usize
}

/// Block states and biomes of one section. States are canonical (1.21.11) ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    blocks: PalettedContainer<SECTION_BLOCKS>,
    biomes: PalettedContainer<SECTION_BIOMES>,
    non_air: u16,
}

impl Section {
    /// A section filled with `state` and `biome`.
    pub fn filled(state: u16, biome: u16) -> Self {
        let non_air = if StateInfo::of(state).is_air() {
            0
        } else {
            SECTION_BLOCKS as u16
        };
        Self {
            blocks: PalettedContainer::new(state),
            biomes: PalettedContainer::new(biome),
            non_air,
        }
    }

    #[inline]
    pub fn block(&self, x: u32, y: u32, z: u32) -> u16 {
        self.blocks.get(block_index(x, y, z))
    }

    /// Sets a block and returns the previous state.
    pub fn set_block(&mut self, x: u32, y: u32, z: u32, state: u16) -> u16 {
        let old = self.blocks.set(block_index(x, y, z), state);
        if old != state {
            let (was_air, is_air) = (StateInfo::of(old).is_air(), StateInfo::of(state).is_air());
            if was_air && !is_air {
                self.non_air += 1;
            } else if !was_air && is_air {
                self.non_air -= 1;
            }
        }
        old
    }

    pub fn fill(&mut self, state: u16) {
        self.blocks.fill(state);
        self.non_air = if StateInfo::of(state).is_air() {
            0
        } else {
            SECTION_BLOCKS as u16
        };
    }

    /// Biome of a 4×4×4 cell (cell coordinates 0–3).
    #[inline]
    pub fn biome(&self, x: u32, y: u32, z: u32) -> u16 {
        self.biomes.get(biome_index(x, y, z))
    }

    pub fn set_biome(&mut self, x: u32, y: u32, z: u32, biome: u16) -> u16 {
        self.biomes.set(biome_index(x, y, z), biome)
    }

    pub fn fill_biome(&mut self, biome: u16) {
        self.biomes.fill(biome);
    }

    /// Number of blocks that are not air (sent to clients, used to skip empty sections).
    #[inline]
    pub fn non_air(&self) -> u16 {
        self.non_air
    }

    /// Only air.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.non_air == 0
    }

    pub fn blocks(&self) -> &PalettedContainer<SECTION_BLOCKS> {
        &self.blocks
    }

    pub fn biomes(&self) -> &PalettedContainer<SECTION_BIOMES> {
        &self.biomes
    }

    /// Shrinks palettes to the values in use (uniform sections become single values).
    pub fn compact(&mut self) {
        self.blocks.compact();
        self.biomes.compact();
    }

    /// Approximate heap bytes used.
    pub fn heap_size(&self) -> usize {
        self.blocks.heap_size() + self.biomes.heap_size()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::BlockState;

    #[test]
    fn non_air_counter_follows_changes() {
        let air = BlockState::AIR.0;
        let stone = BlockState::default_of("stone").unwrap().0;
        let cave_air = BlockState::default_of("cave_air").unwrap().0;
        let mut s = Section::filled(air, 0);
        assert!(s.is_empty());
        s.set_block(1, 2, 3, stone);
        s.set_block(1, 2, 3, stone);
        assert_eq!(s.non_air(), 1);
        s.set_block(4, 5, 6, cave_air);
        assert_eq!(s.non_air(), 1);
        assert_eq!(s.set_block(1, 2, 3, cave_air), stone);
        assert!(s.is_empty());
        s.fill(stone);
        assert_eq!(s.non_air(), 4096);
        assert_eq!(block_index(15, 15, 15), 4095);
        assert_eq!(block_index(1, 0, 0), 1);
        assert_eq!(block_index(0, 0, 1), 16);
        assert_eq!(block_index(0, 1, 0), 256);
        assert_eq!(biome_index(1, 2, 3), 0b10_11_01);
    }
}
