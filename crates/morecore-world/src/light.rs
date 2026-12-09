//! Light layers: one nibble (0–15) per block of a section, 2048 bytes, vanilla layout (even index in
//! the low nibble). Uniform layers (all dark, all lit) take no heap memory.

/// Bytes in a light layer.
pub const LAYER_BYTES: usize = 2048;

/// A full-bright layer, shared by every uniform sky-lit section on the wire.
pub static FULL_BRIGHT: [u8; LAYER_BYTES] = [0xFF; LAYER_BYTES];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LightLayer {
    /// Every block has this level.
    Uniform(u8),
    Data(Box<[u8; LAYER_BYTES]>),
}

impl Default for LightLayer {
    fn default() -> Self {
        Self::Uniform(0)
    }
}

impl LightLayer {
    /// Level at block index `i` (see [`crate::section::block_index`]).
    #[inline]
    pub fn get(&self, i: usize) -> u8 {
        match self {
            Self::Uniform(l) => *l,
            Self::Data(d) => (d[i >> 1] >> ((i & 1) << 2)) & 0xF,
        }
    }

    pub fn set(&mut self, i: usize, level: u8) {
        let level = level & 0xF;
        if let Self::Uniform(l) = *self {
            if l == level {
                return;
            }
            *self = Self::Data(Box::new([l | (l << 4); LAYER_BYTES]));
        }
        if let Self::Data(d) = self {
            let shift = (i & 1) << 2;
            let b = &mut d[i >> 1];
            *b = (*b & !(0xF << shift)) | (level << shift);
        }
    }

    /// Builds a layer from per-block levels (index = block index), collapsing uniform data.
    pub fn from_levels(levels: &[u8; 4096]) -> Self {
        let first = levels[0];
        if levels.iter().all(|&l| l == first) {
            return Self::Uniform(first & 0xF);
        }
        let mut d = Box::new([0u8; LAYER_BYTES]);
        for (byte, pair) in d.iter_mut().zip(levels.chunks_exact(2)) {
            *byte = (pair[0] & 0xF) | ((pair[1] & 0xF) << 4);
        }
        Self::Data(d)
    }

    /// Whether every level is 0 (sent as an "empty" section on the wire).
    pub fn is_dark(&self) -> bool {
        match self {
            Self::Uniform(l) => *l == 0,
            Self::Data(d) => d.iter().all(|&b| b == 0),
        }
    }

    /// Appends the 2048 raw bytes.
    pub fn write_bytes(&self, out: &mut Vec<u8>) {
        match self {
            Self::Uniform(15) => out.extend_from_slice(&FULL_BRIGHT),
            Self::Uniform(l) => out.resize(out.len() + LAYER_BYTES, l | (l << 4)),
            Self::Data(d) => out.extend_from_slice(&d[..]),
        }
    }

    /// Collapses data that became uniform.
    pub fn compact(&mut self) {
        if let Self::Data(d) = self {
            let b = d[0];
            if (b & 0xF) == (b >> 4) && d.iter().all(|&x| x == b) {
                *self = Self::Uniform(b & 0xF);
            }
        }
    }

    pub fn heap_size(&self) -> usize {
        match self {
            Self::Uniform(_) => 0,
            Self::Data(_) => LAYER_BYTES,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nibbles_round_trip_and_collapse() {
        let mut l = LightLayer::Uniform(15);
        assert_eq!(l.get(100), 15);
        l.set(100, 3);
        l.set(101, 7);
        assert_eq!(l.get(100), 3);
        assert_eq!(l.get(101), 7);
        assert_eq!(l.get(102), 15);
        let mut bytes = Vec::new();
        l.write_bytes(&mut bytes);
        assert_eq!(bytes.len(), LAYER_BYTES);
        assert_eq!(bytes[50], 0x73);
        l.set(100, 15);
        l.set(101, 15);
        l.compact();
        assert_eq!(l, LightLayer::Uniform(15));
        let mut levels = [0u8; 4096];
        assert!(LightLayer::from_levels(&levels).is_dark());
        levels[4095] = 9;
        let l = LightLayer::from_levels(&levels);
        assert_eq!(l.get(4095), 9);
        assert!(!l.is_dark());
    }
}
