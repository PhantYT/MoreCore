//! Canonical block states.

use std::collections::HashMap;
use std::fmt;
use std::sync::LazyLock;

use crate::{BLOCKS, BlockInfo, Prop, STATE_COUNT};

/// A canonical (1.21.11) block state id.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct BlockState(pub u16);

static STATE_TO_BLOCK: LazyLock<Box<[u16]>> = LazyLock::new(|| {
    let mut v = vec![0u16; STATE_COUNT];
    for (id, b) in BLOCKS.iter().enumerate() {
        let start = b.first_state as usize;
        v[start..start + b.state_count() as usize].fill(id as u16);
    }
    v.into_boxed_slice()
});

static BLOCK_BY_NAME: LazyLock<HashMap<&'static str, u16>> = LazyLock::new(|| {
    BLOCKS
        .iter()
        .enumerate()
        .map(|(i, b)| (b.name, i as u16))
        .collect()
});

/// Canonical block id by name (`stone` or `minecraft:stone`).
pub fn block_by_name(name: &str) -> Option<u16> {
    BLOCK_BY_NAME
        .get(name.strip_prefix("minecraft:").unwrap_or(name))
        .copied()
}

// Generated from vanilla by tools/DumpLightFaces.java and tools/pack_light_faces.py.
const LIGHT_FACES: &[u8] = include_bytes!("block_light_faces.bin");
const LIGHT_FACE_CLASSES: usize = LIGHT_FACES[0] as usize;
const LIGHT_FACE_PAIR_START: usize = 1 + (STATE_COUNT * 6).div_ceil(8);
const _: () = {
    assert!(LIGHT_FACE_CLASSES > 0 && LIGHT_FACE_CLASSES <= 64);
    assert!(LIGHT_FACES.len() == LIGHT_FACE_PAIR_START + (6 * LIGHT_FACE_CLASSES.pow(2)).div_ceil(8));
};

/// Whether the two vanilla light-face classes jointly occlude their shared face.
/// Direction goes from source to destination: down, up, north, south, west, east.
/// This is separate from the destination state's scalar [`BlockState::light_filter`].
/// Invalid class IDs or directions return false.
#[inline]
pub fn light_faces_occlude(source: u8, destination: u8, direction: usize) -> bool {
    let (a, b) = (usize::from(source), usize::from(destination));
    if direction >= 6 || a >= LIGHT_FACE_CLASSES || b >= LIGHT_FACE_CLASSES {
        return false;
    }
    let bit = (direction * LIGHT_FACE_CLASSES + a) * LIGHT_FACE_CLASSES + b;
    LIGHT_FACES[LIGHT_FACE_PAIR_START + bit / 8] >> (bit % 8) & 1 != 0
}

impl BlockState {
    pub const AIR: BlockState = BlockState(0);

    /// Default state of the named block.
    pub fn default_of(name: &str) -> Option<Self> {
        block_by_name(name).map(|b| BlockState(BLOCKS[b as usize].default_state))
    }

    pub fn is_valid(self) -> bool {
        (self.0 as usize) < STATE_COUNT
    }

    /// Scalar light blocked by this canonical state, as in vanilla 1.21.11.
    ///
    /// Does not account for occlusion by either state's face at a shared edge.
    /// Invalid state IDs return zero.
    #[inline]
    pub fn light_filter(self) -> u8 {
        // Generated and checked against the canonical registry by tools/pack_opacity.py.
        const PACKED: &[u8; STATE_COUNT.div_ceil(4)] = include_bytes!("block_opacity.bin");
        const LEVELS: [u8; 4] = [0, 1, 15, 0];
        let id = self.0 as usize;
        let byte = PACKED.get(id / 4).copied().unwrap_or(0);
        LEVELS[usize::from((byte >> (2 * (id % 4))) & 3)]
    }

    /// Class of the six effective vanilla faces used for light occlusion.
    /// Class zero is all-empty. Invalid state IDs return zero.
    #[inline]
    pub fn light_shape(self) -> u8 {
        if !self.is_valid() {
            return 0;
        }
        let bit = usize::from(self.0) * 6;
        let byte = 1 + bit / 8;
        let shift = bit % 8;
        let mut class = LIGHT_FACES[byte] >> shift;
        if shift > 2 {
            class |= LIGHT_FACES[byte + 1] << (8 - shift);
        }
        class & 63
    }

    pub fn block_id(self) -> u16 {
        STATE_TO_BLOCK[self.0 as usize]
    }

    pub fn block(self) -> &'static BlockInfo {
        &BLOCKS[self.block_id() as usize]
    }

    /// Air, cave air and void air.
    pub fn is_air(self) -> bool {
        matches!(self.block().name, "air" | "cave_air" | "void_air")
    }

    fn value_indices(self) -> impl Iterator<Item = (&'static Prop, usize)> {
        let block = self.block();
        let mut idx = (self.0 - block.first_state) as usize;
        let mut out: Vec<(&'static Prop, usize)> = Vec::with_capacity(block.props.len());
        for p in block.props().rev() {
            out.push((p, idx % p.values.len()));
            idx /= p.values.len();
        }
        out.into_iter().rev()
    }

    /// Value of a property, e.g. `get("facing") == Some("north")`.
    pub fn get(self, prop: &str) -> Option<&'static str> {
        self.value_indices()
            .find(|(p, _)| p.name == prop)
            .map(|(p, i)| p.values[i])
    }

    /// The same block with one property changed.
    pub fn with(self, prop: &str, value: &str) -> Option<Self> {
        let block = self.block();
        let mut idx = 0usize;
        let mut found = false;
        for (p, cur) in self.value_indices() {
            let v = if p.name == prop {
                found = true;
                p.values.iter().position(|x| *x == value)?
            } else {
                cur
            };
            idx = idx * p.values.len() + v;
        }
        found.then(|| BlockState(block.first_state + idx as u16))
    }

    /// Parses `minecraft:oak_stairs[facing=north,half=bottom]`; unspecified properties keep defaults.
    pub fn parse(s: &str) -> Option<Self> {
        let (name, props) = match s.split_once('[') {
            Some((n, rest)) => (n, Some(rest.strip_suffix(']')?)),
            None => (s, None),
        };
        let mut state = Self::default_of(name.trim())?;
        if let Some(props) = props {
            for kv in props.split(',').filter(|x| !x.trim().is_empty()) {
                let (k, v) = kv.split_once('=')?;
                state = state.with(k.trim(), v.trim())?;
            }
        }
        Some(state)
    }

    /// Builds a state from a block name and (property, value) pairs; unknown values → `None`.
    pub fn from_properties<'a>(
        name: &str,
        props: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Option<Self> {
        let mut state = Self::default_of(name)?;
        for (k, v) in props {
            state = state.with(k, v)?;
        }
        Some(state)
    }
}

impl fmt::Display for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "minecraft:{}", self.block().name)?;
        let mut first = true;
        for (p, i) in self.value_indices() {
            f.write_str(if first { "[" } else { "," })?;
            first = false;
            write!(f, "{}={}", p.name, p.values[i])?;
        }
        if !first {
            f.write_str("]")?;
        }
        Ok(())
    }
}

impl fmt::Debug for BlockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BlockState({} = {self})", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_opacity_is_state_specific() {
        for (name, expected) in [
            ("air", 0),
            ("stone", 15),
            ("glass", 0),
            ("water[level=15]", 1),
            ("oak_leaves[waterlogged=false]", 1),
            ("oak_leaves[waterlogged=true]", 1),
            ("oak_slab[type=top,waterlogged=false]", 0),
            ("oak_slab[type=bottom,waterlogged=true]", 1),
            ("oak_slab[type=double]", 15),
            ("oak_stairs[waterlogged=true]", 1),
            ("oak_door[open=false]", 0),
            ("oak_trapdoor[open=false,waterlogged=true]", 1),
            ("piston[extended=false]", 15),
            ("piston[extended=true]", 0),
            ("brain_coral[waterlogged=false]", 0),
            ("brain_coral[waterlogged=true]", 1),
        ] {
            assert_eq!(
                BlockState::parse(name).unwrap().light_filter(),
                expected,
                "{name}"
            );
        }
        assert_eq!(BlockState(STATE_COUNT as u16).light_filter(), 0);
        assert_eq!(BlockState(u16::MAX).light_filter(), 0);
    }

    #[test]
    fn vanilla_opacity_registry_totals() {
        let mut totals = [0; 16];
        for id in 0..STATE_COUNT {
            totals[usize::from(BlockState(id as u16).light_filter())] += 1;
        }
        assert_eq!((totals[0], totals[1], totals[15]), (16_240, 10_872, 2_559));
        assert_eq!(totals[2..15], [0; 13]);
    }

    #[test]
    fn exact_directional_light_faces() {
        let class = |name| BlockState::parse(name).unwrap().light_shape();
        let top = class("oak_slab[type=top]");
        let bottom = class("oak_slab[type=bottom]");
        assert_ne!(top, 0);
        assert_ne!(bottom, 0);
        assert_eq!(class("air"), 0);
        assert_eq!(class("stone"), 0); // Full via scalar opacity, not effective faces.
        assert_eq!(class("oak_door[open=false]"), 0);
        assert_eq!(class("oak_slab[type=top,waterlogged=true]"), top);
        // North shares lateral slab faces: complementary halves close an edge together.
        assert!(light_faces_occlude(top, bottom, 2));
        assert!(!light_faces_occlude(top, top, 2));
        assert!(!light_faces_occlude(0, bottom, 2));
        // Light traveling down enters the up face of the receiver.
        assert!(light_faces_occlude(0, top, 0));
        assert!(!light_faces_occlude(0, bottom, 0));
        assert!(light_faces_occlude(bottom, 0, 0));
        assert!(!light_faces_occlude(top, 0, 0));
        assert!(!light_faces_occlude(u8::MAX, top, 0));
        assert!(!light_faces_occlude(top, 0, 6));
        assert_eq!(BlockState(u16::MAX).light_shape(), 0);
    }

    #[test]
    fn exact_face_classes_cover_the_registry_and_pairs_are_reciprocal() {
        let mut counts = [0; LIGHT_FACE_CLASSES];
        for id in 0..STATE_COUNT {
            counts[usize::from(BlockState(id as u16).light_shape())] += 1;
        }
        assert_eq!(STATE_COUNT - counts[0], 6_258);
        assert!(counts.into_iter().all(|count| count > 0));
        for dir in 0..6 {
            for a in 0..LIGHT_FACE_CLASSES as u8 {
                for b in 0..LIGHT_FACE_CLASSES as u8 {
                    assert_eq!(light_faces_occlude(a, b, dir), light_faces_occlude(b, a, dir ^ 1));
                }
            }
        }
    }

    #[test]
    fn parse_and_format() {
        let s = BlockState::parse("minecraft:oak_stairs[facing=east,half=top]").unwrap();
        assert_eq!(s.get("facing"), Some("east"));
        assert_eq!(s.get("half"), Some("top"));
        assert_eq!(s.get("shape"), Some("straight"));
        assert_eq!(BlockState::parse(&s.to_string()), Some(s));
        assert_eq!(BlockState::parse("stone").unwrap().block().name, "stone");
        assert!(BlockState::parse("oak_stairs[facing=up]").is_none());
        assert!(BlockState::parse("not_a_block").is_none());
        assert!(BlockState::AIR.is_air());
        let grass = BlockState::default_of("grass_block").unwrap();
        assert_eq!(grass.get("snowy"), Some("false"));
        assert_eq!(grass.with("snowy", "true").unwrap().get("snowy"), Some("true"));
    }
}
