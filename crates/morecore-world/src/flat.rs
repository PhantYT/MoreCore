//! Superflat generator: horizontal layers of blocks over one biome.

use morecore_data::BlockState;
use morecore_types::{ChunkPos, Dimension};

use crate::chunk::Chunk;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatLayer {
    pub block: BlockState,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlatSettings {
    /// Layers from the bottom up.
    pub layers: Vec<FlatLayer>,
    /// Canonical biome id.
    pub biome: u16,
    /// Y of the lowest layer. Vanilla 1.18+ starts at the world bottom (−64 in the overworld); the
    /// default 0 keeps the ground inside the 0–255 range that 1.16.5 clients can see.
    pub base_y: i32,
}

impl Default for FlatSettings {
    /// The classic preset: bedrock, two dirt, grass block; plains.
    fn default() -> Self {
        let layer = |name: &str, height| FlatLayer {
            block: BlockState::default_of(name).unwrap_or(BlockState::AIR),
            height,
        };
        Self {
            layers: vec![layer("bedrock", 1), layer("dirt", 2), layer("grass_block", 1)],
            biome: morecore_data::biome_by_name("plains").unwrap_or(0),
            base_y: 0,
        }
    }
}

impl FlatSettings {
    /// World y just above the top layer (where players stand).
    pub fn surface_y(&self) -> i32 {
        self.base_y + self.layers.iter().map(|l| l.height as i32).sum::<i32>()
    }
}

/// Generates flat chunks by copying one prepared column.
#[derive(Clone, Debug)]
pub struct FlatGenerator {
    settings: FlatSettings,
    template: Chunk,
}

impl FlatGenerator {
    pub fn new(settings: FlatSettings, min_y: i32, height: u32) -> Self {
        Self::new_in_dimension(settings, min_y, height, Dimension::Overworld)
    }

    pub fn new_in_dimension(settings: FlatSettings, min_y: i32, height: u32, dimension: Dimension) -> Self {
        let mut c = Chunk::new_in_dimension(ChunkPos::new(0, 0), min_y, height, settings.biome, dimension);
        let mut y = settings.base_y;
        for layer in &settings.layers {
            for _ in 0..layer.height {
                for z in 0..16 {
                    for x in 0..16 {
                        c.set_block(x, y, z, layer.block);
                    }
                }
                y += 1;
            }
        }
        c.recalculate_heightmaps();
        c.recalculate_light();
        c.compact();
        Self {
            settings,
            template: c,
        }
    }

    pub fn settings(&self) -> &FlatSettings {
        &self.settings
    }

    pub fn dimension_geometry(&self) -> (Dimension, i32, u32) {
        (
            self.template.dimension(),
            self.template.min_y(),
            self.template.height(),
        )
    }

    pub fn generate(&self, pos: ChunkPos) -> Chunk {
        self.template.clone().with_pos(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::HeightmapKind;

    #[test]
    fn default_preset() {
        let g = FlatGenerator::new(FlatSettings::default(), -64, 384);
        let c = g.generate(ChunkPos::new(3, -7));
        assert_eq!(c.pos(), ChunkPos::new(3, -7));
        assert_eq!(c.block(0, 0, 0), BlockState::default_of("bedrock").unwrap());
        assert_eq!(c.block(5, 2, 9), BlockState::default_of("dirt").unwrap());
        assert_eq!(c.block(15, 3, 15), BlockState::default_of("grass_block").unwrap());
        assert_eq!(c.block(15, 4, 15), BlockState::AIR);
        assert_eq!(c.block(15, -1, 15), BlockState::AIR);
        assert_eq!(g.settings().surface_y(), 4);
        assert_eq!(c.height_at(HeightmapKind::MotionBlocking, 7, 7), 4);
        assert_eq!(c.sky_light_at(7, 4, 7), 15);
        assert_eq!(c.sky_light_at(7, 3, 7), 0);
        // Only the ground section holds data; everything else is a single value.
        assert_eq!(
            c.sections()
                .iter()
                .filter(|s| s.blocks().single().is_none())
                .count(),
            1
        );
        assert!(c.heap_size() < 16 * 1024, "{} bytes", c.heap_size());
    }
    #[test]
    fn flat_generator_keeps_skyless_dimension_identity() {
        let generator = FlatGenerator::new_in_dimension(FlatSettings::default(), 0, 256, Dimension::Nether);
        let chunk = generator.generate(ChunkPos::new(-2, 4));
        assert_eq!(chunk.pos(), ChunkPos::new(-2, 4));
        assert!(!chunk.has_skylight());
        assert_eq!(chunk.sky_light().len(), 18);
        assert!(chunk.sky_light().iter().all(crate::LightLayer::is_dark));
        assert_ne!(chunk.block(0, 3, 0), BlockState::AIR);
    }
}
