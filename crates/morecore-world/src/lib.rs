//! World storage for MoreCore: paletted sections, chunk columns with heightmaps and light, world
//! generators, and per-version chunk packet encoding.
//!
//! All block states and biomes are canonical (1.21.11) ids; [`net`] remaps them for each client.

pub mod anvil;
pub mod block_light;
pub mod chest_nbt;
pub mod chunk;
pub mod daylight_detector;
pub mod flat;
pub mod gravity;
pub mod light;
pub mod net;
pub mod palette;
pub mod section;
pub mod sky_light;
pub mod state;
pub mod worldgen_ancient_debris;
pub mod worldgen_basalt_pillar;
pub mod worldgen_carver;
pub mod worldgen_climate;
pub mod worldgen_decoration;
pub mod worldgen_density;
pub mod worldgen_features;
pub mod worldgen_fortress_start_blocks;
pub mod worldgen_magma;
pub mod worldgen_nether_blobs;
pub mod worldgen_nether_delta;
pub mod worldgen_noise;
pub mod worldgen_octaves;
pub mod worldgen_random;
pub mod worldgen_structure_candidates;
pub mod worldgen_structure_references;

pub use chunk::nbt as chunk_nbt;
pub use chunk::{Chunk, HeightmapKind};
pub use flat::{FlatGenerator, FlatLayer, FlatSettings};
pub use light::LightLayer;
pub use palette::PalettedContainer;
pub use section::Section;
pub use state::StateInfo;

#[cfg(test)]
mod tests;

pub mod worldgen_status;
