//! Per-state properties used by chunk bookkeeping (heightmaps, light, block counts), computed once
//! from the generated block table.

use std::sync::LazyLock;

use morecore_data::{BLOCKS, BlockState, STATE_COUNT};
use morecore_types::Direction;

#[path = "state_emission.rs"]
mod emission;

const SHAPE_SHIFT: u32 = 12;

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

/// Low nibble: flags; then light filter, light emission and the face shape class.
static STATE_INFO: LazyLock<Box<[u32]>> = LazyLock::new(|| {
    let mut table = vec![0u32; STATE_COUNT];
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
        let first = block.first_state as usize;
        let states = &mut table[first..first + block.state_count() as usize];
        for (s, slot) in (first..).zip(states.iter_mut()) {
            let mut f = flags;
            let state = BlockState(s as u16);
            if state.get("waterlogged") == Some("true") {
                f |= FLUID;
            }
            *slot =
                u32::from(f | (state.light_filter() << 4)) | (u32::from(state.light_shape()) << SHAPE_SHIFT);
        }
    }
    for &(first, last, level) in emission::RANGES {
        for entry in &mut table[first..=last] {
            *entry |= u32::from(level) << 8;
        }
    }
    table.into_boxed_slice()
});

/// Cached properties of a canonical block state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StateInfo(u32);

impl StateInfo {
    #[inline]
    pub fn of(state: u16) -> Self {
        Self(STATE_INFO.get(state as usize).copied().unwrap_or(0))
    }

    /// Air, cave air or void air.
    #[inline]
    pub fn is_air(self) -> bool {
        self.0 & u32::from(AIR) != 0
    }

    /// Blocks movement (approximation of vanilla `blocksMotion`).
    #[inline]
    pub fn blocks_motion(self) -> bool {
        self.0 & u32::from(MOTION_BLOCKING) != 0
    }

    /// Contains a fluid (water, lava, waterlogged blocks).
    #[inline]
    pub fn has_fluid(self) -> bool {
        self.0 & u32::from(FLUID) != 0
    }

    #[inline]
    pub fn is_leaves(self) -> bool {
        self.0 & u32::from(LEAVES) != 0
    }

    /// How much sky or block light the state absorbs (15 = opaque).
    #[inline]
    pub fn light_filter(self) -> u8 {
        ((self.0 >> 4) & 15) as u8
    }

    /// Canonical light-occlusion shape class; zero has no closed faces.
    #[inline]
    pub fn light_shape(self) -> u8 {
        (self.0 >> SHAPE_SHIFT) as u8
    }

    /// The outgoing face and the adjacent state's incoming face together close this edge.
    #[inline]
    pub fn occludes_toward(self, destination: Self, direction: Direction) -> bool {
        let source = self.light_shape();
        let target = destination.light_shape();
        (source | target) != 0 && morecore_data::light_faces_occlude(source, target, direction.id() as usize)
    }

    #[inline]
    pub fn light_blocking_changed(self, previous: Self) -> bool {
        self.light_filter() != previous.light_filter() || self.light_shape() != previous.light_shape()
    }

    /// Light emitted by this state (0–15), independently of opacity.
    #[inline]
    pub fn emission(self) -> u8 {
        ((self.0 >> 8) & 15) as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> StateInfo {
        StateInfo::of(BlockState::parse(name).unwrap().0)
    }

    #[test]
    fn exact_vanilla_state_emissions() {
        for (state, level) in [
            ("air", 0),
            ("torch", 14),
            ("lava[level=15]", 15),
            ("furnace[lit=false]", 0),
            ("furnace[lit=true]", 13),
            ("redstone_torch[lit=false]", 0),
            ("redstone_torch[lit=true]", 7),
            ("candle[candles=1,lit=true,waterlogged=false]", 3),
            ("candle[candles=4,lit=true,waterlogged=false]", 12),
            ("candle[candles=4,lit=false,waterlogged=false]", 0),
            ("sea_pickle[pickles=4,waterlogged=false]", 0),
            ("sea_pickle[pickles=4,waterlogged=true]", 15),
            ("light[level=8,waterlogged=true]", 8),
            ("light[level=0,waterlogged=false]", 0),
            ("respawn_anchor[charges=0]", 0),
            ("respawn_anchor[charges=2]", 7),
            ("respawn_anchor[charges=4]", 15),
            ("oxidized_copper_bulb[lit=true,powered=false]", 4),
            ("oxidized_copper_bulb[lit=false,powered=true]", 0),
            ("firefly_bush", 2),
        ] {
            assert_eq!(info(state).emission(), level, "{state}");
        }
        assert_eq!(
            info("furnace[lit=true]").light_filter(),
            info("furnace").light_filter()
        );
        assert_eq!(StateInfo::of(u16::MAX).emission(), 0);
    }

    #[test]
    fn emission_ranges_are_valid_and_disjoint() {
        let mut end = 0;
        for &(first, last, level) in emission::RANGES {
            assert!(end < first && first <= last && last < STATE_COUNT);
            assert!((1..=15).contains(&level));
            end = last;
        }
    }

    #[test]
    fn exact_opacity_distinguishes_states_of_the_same_block() {
        for (name, level) in [
            ("oak_slab[type=bottom,waterlogged=false]", 0),
            ("oak_slab[type=bottom,waterlogged=true]", 1),
            ("oak_slab[type=double,waterlogged=false]", 15),
            ("water[level=0]", 1),
            ("water[level=15]", 1),
            ("ice", 1),
            ("tube_coral_fan[waterlogged=false]", 0),
            ("tube_coral_fan[waterlogged=true]", 1),
            ("piston[extended=true,facing=up]", 0),
            ("piston[extended=false,facing=up]", 15),
        ] {
            assert_eq!(info(name).light_filter(), level, "{name}");
        }
    }

    #[test]
    fn stair_occlusion_rotates_with_position_and_half() {
        let air = info("air");
        let north = info("oak_stairs[facing=north,half=bottom,shape=straight,waterlogged=false]");
        let south = info("oak_stairs[facing=south,half=bottom,shape=straight,waterlogged=false]");
        let upside_down = info("oak_stairs[facing=north,half=top,shape=straight,waterlogged=false]");
        assert_eq!(north.light_filter(), south.light_filter());
        assert_eq!(north.light_filter(), upside_down.light_filter());
        assert!(north.occludes_toward(air, Direction::North));
        assert!(!south.occludes_toward(air, Direction::North));
        assert!(north.occludes_toward(air, Direction::Down));
        assert!(!upside_down.occludes_toward(air, Direction::Down));
        assert!(air.occludes_toward(upside_down, Direction::Down));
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
