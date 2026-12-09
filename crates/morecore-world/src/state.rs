//! Per-state properties used by chunk bookkeeping (heightmaps, light, block counts), computed once
//! from the generated block table.

use std::sync::LazyLock;

use morecore_data::{BLOCKS, BlockState, STATE_COUNT};

const AIR: u8 = 1;
const MOTION_BLOCKING: u8 = 2;
const FLUID: u8 = 4;
const LEAVES: u8 = 8;

/// Blocks that always contain water although they have no `waterlogged` property.
const ALWAYS_WATER: &[&str] = &[
    "water",
    "lava",
    "bubble_column",
    "kelp",
    "kelp_plant",
    "seagrass",
    "tall_seagrass",
];

/// Low nibble: flags; high nibble: light filter (0–15).
static STATE_INFO: LazyLock<Box<[u8]>> = LazyLock::new(|| {
    let mut table = vec![0u8; STATE_COUNT];
    for block in BLOCKS.iter() {
        let mut flags = 0;
        if matches!(block.name, "air" | "cave_air" | "void_air") {
            flags |= AIR;
        }
        // Approximation of vanilla `blocksMotion`: a collision box, except cobweb-like blocks.
        if block.has_collision() && !matches!(block.name, "cobweb" | "bamboo_sapling") {
            flags |= MOTION_BLOCKING;
        }
        if ALWAYS_WATER.contains(&block.name) {
            flags |= FLUID;
        }
        if block.name.ends_with("_leaves") {
            flags |= LEAVES;
        }
        let filter = block.filter_light.min(15) << 4;
        let first = block.first_state as usize;
        let states = &mut table[first..first + block.state_count() as usize];
        for (s, slot) in (first..).zip(states.iter_mut()) {
            let mut f = flags;
            if BlockState(s as u16).get("waterlogged") == Some("true") {
                f |= FLUID;
            }
            *slot = f | filter;
        }
    }
    table.into_boxed_slice()
});

/// Cached properties of a canonical block state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateInfo(u8);

impl StateInfo {
    #[inline]
    pub fn of(state: u16) -> Self {
        Self(STATE_INFO.get(state as usize).copied().unwrap_or(0))
    }

    /// Air, cave air or void air.
    #[inline]
    pub fn is_air(self) -> bool {
        self.0 & AIR != 0
    }

    /// Blocks movement (approximation of vanilla `blocksMotion`).
    #[inline]
    pub fn blocks_motion(self) -> bool {
        self.0 & MOTION_BLOCKING != 0
    }

    /// Contains a fluid (water, lava, waterlogged blocks).
    #[inline]
    pub fn has_fluid(self) -> bool {
        self.0 & FLUID != 0
    }

    #[inline]
    pub fn is_leaves(self) -> bool {
        self.0 & LEAVES != 0
    }

    /// How much sky or block light the state absorbs (15 = opaque).
    #[inline]
    pub fn light_filter(self) -> u8 {
        self.0 >> 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> StateInfo {
        StateInfo::of(BlockState::parse(name).unwrap().0)
    }

    #[test]
    fn common_blocks() {
        assert!(info("minecraft:air").is_air());
        assert!(info("minecraft:cave_air").is_air());
        assert!(!info("minecraft:stone").is_air());
        assert!(info("minecraft:stone").blocks_motion());
        assert_eq!(info("minecraft:stone").light_filter(), 15);
        assert_eq!(info("minecraft:glass").light_filter(), 0);
        assert!(info("minecraft:water").has_fluid());
        assert!(!info("minecraft:water").blocks_motion());
        assert!(info("minecraft:oak_leaves").is_leaves());
        assert!(info("minecraft:oak_slab[waterlogged=true]").has_fluid());
        assert!(!info("minecraft:oak_slab[waterlogged=false]").has_fluid());
        assert!(!info("minecraft:short_grass").blocks_motion());
    }
}
