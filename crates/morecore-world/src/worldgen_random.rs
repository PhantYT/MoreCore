//! Deterministic random streams matching the Java 1.21.11 Xoroshiro random source.
//! A terrain-generation building block, not used by the flat generator or runtime simulation.

use md5::{Digest, Md5};

const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;
const SILVER: u64 = 0x6a09_e667_f3bc_c909;

fn mix_stafford13(mut bits: u64) -> u64 {
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    bits ^ (bits >> 31)
}

/// A world-generation stream. Not a source of cryptographic randomness.
#[derive(Clone, Debug)]
pub struct XoroshiroRandom {
    lo: u64,
    hi: u64,
}

impl XoroshiroRandom {
    /// Expand a signed Java world seed as two independently mixed words.
    pub fn from_seed(seed: i64) -> Self {
        let start = seed as u64 ^ SILVER;
        Self::from_words(mix_stafford13(start), mix_stafford13(start.wrapping_add(GOLDEN)))
    }

    fn from_words(lo: u64, hi: u64) -> Self {
        if (lo | hi) == 0 {
            Self {
                lo: GOLDEN,
                hi: SILVER,
            }
        } else {
            Self { lo, hi }
        }
    }

    /// The bit pattern of Java's signed `nextLong()`.
    pub fn next_u64(&mut self) -> u64 {
        let value = self
            .lo
            .wrapping_add(self.hi)
            .rotate_left(17)
            .wrapping_add(self.lo);
        let x = self.hi ^ self.lo;
        self.lo = self.lo.rotate_left(49) ^ x ^ (x << 21);
        self.hi = x.rotate_left(28);
        value
    }

    /// Java's `nextInt(bound)`, including rejection and its effect on subsequent draws.
    /// A nonpositive bound returns `None` without consuming the stream.
    pub fn next_bounded(&mut self, bound: i32) -> Option<i32> {
        if bound <= 0 {
            return None;
        }
        let bound = bound as u32;
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let product = u64::from(self.next_u64() as u32) * u64::from(bound);
            if product as u32 >= threshold {
                return Some((product >> 32) as i32);
            }
        }
    }

    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 * (1.0 / (1_u32 << 24) as f32)
    }

    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1_u64 << 53) as f64)
    }

    /// Draw two words to make a repeatable, order-independent coordinate stream factory.
    pub fn fork_positional(&mut self) -> XoroshiroPositional {
        XoroshiroPositional {
            lo: self.next_u64(),
            hi: self.next_u64(),
        }
    }
}

/// Coordinate streams of a single Java positional fork.
#[derive(Clone, Debug)]
pub struct XoroshiroPositional {
    lo: u64,
    hi: u64,
}

impl XoroshiroPositional {
    /// Derives the Java `fromHashOf` stream without advancing the factory or its parent.
    /// The name is hashed as exact UTF-8 bytes, with no case folding or normalization;
    /// MD5 here is solely a vanilla-compatible deterministic mixer.
    pub fn from_hash_of(&self, name: &str) -> XoroshiroRandom {
        let digest: [u8; 16] = Md5::digest(name.as_bytes()).into();
        let (lo, hi) = digest.split_at(8);
        XoroshiroRandom::from_words(
            self.lo ^ u64::from_be_bytes(lo.try_into().expect("eight-byte low word")),
            self.hi ^ u64::from_be_bytes(hi.try_into().expect("eight-byte high word")),
        )
    }

    pub fn at(&self, x: i32, y: i32, z: i32) -> XoroshiroRandom {
        XoroshiroRandom::from_words(self.lo ^ positional_seed(x, y, z) as u64, self.hi)
    }
}

/// Java's coordinate hash, shared by both positional random sources.
pub(crate) fn positional_seed(x: i32, y: i32, z: i32) -> i64 {
    // Java sign-extends X after i32 wrapping, but Z before multiplication.
    let linear = i64::from(x.wrapping_mul(3_129_871)) ^ (i64::from(z) * 116_129_781) ^ i64::from(y);
    let mixed = linear
        .wrapping_mul(linear)
        .wrapping_mul(42_317_861)
        .wrapping_add(linear.wrapping_mul(11));
    mixed >> 16
}

/// Java's legacy 48-bit LCG for deterministic world-generation sampling.
#[derive(Clone, Debug)]
pub struct LegacyRandom {
    state: u64,
}

impl LegacyRandom {
    const MULTIPLIER: u64 = 0x0005_deec_e66d;
    const MASK: u64 = (1_u64 << 48) - 1;

    pub fn from_seed(seed: i64) -> Self {
        Self {
            state: (seed as u64 ^ Self::MULTIPLIER) & Self::MASK,
        }
    }

    fn next_bits(&mut self, bits: u32) -> u32 {
        self.state = self.state.wrapping_mul(Self::MULTIPLIER).wrapping_add(11) & Self::MASK;
        (self.state >> (48 - bits)) as u32
    }

    /// Consumes the single-draw steps for an omitted legacy noise octave.
    pub(crate) fn skip_octave(&mut self) {
        for _ in 0..262 {
            self.next_bits(32);
        }
    }

    pub(crate) fn next_i32(&mut self) -> i32 {
        self.next_bits(32) as i32
    }

    /// Returns exact Java nextLong bits; its low draw is sign-extended before addition.
    pub fn next_u64(&mut self) -> u64 {
        let hi = i64::from(self.next_bits(32) as i32) << 32;
        let lo = i64::from(self.next_bits(32) as i32);
        hi.wrapping_add(lo) as u64
    }

    pub fn next_bounded(&mut self, bound: i32) -> Option<i32> {
        if bound <= 0 {
            return None;
        }
        let limit = bound - 1;
        if bound & limit == 0 {
            return Some(((i64::from(bound) * i64::from(self.next_bits(31))) >> 31) as i32);
        }
        loop {
            let bits = self.next_bits(31) as i32;
            let value = bits % bound;
            if (bits - value).wrapping_add(limit) >= 0 {
                return Some(value);
            }
        }
    }

    pub fn next_f32(&mut self) -> f32 {
        self.next_bits(24) as f32 * (1.0 / (1_u32 << 24) as f32)
    }

    pub fn next_f64(&mut self) -> f64 {
        let high = u64::from(self.next_bits(26)) << 27;
        let low = u64::from(self.next_bits(27));
        (high | low) as f64 * (1.0 / (1_u64 << 53) as f64)
    }
}

/// Java LegacyRandomSource positional fork: one signed nextLong seed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LegacyPositional(i64);

impl LegacyPositional {
    pub(crate) fn fork(random: &mut LegacyRandom) -> Self {
        Self(random.next_u64() as i64)
    }

    pub(crate) fn named(self, key: &str) -> LegacyRandom {
        let hash = key
            .encode_utf16()
            .fold(0_i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)));
        LegacyRandom::from_seed(self.0 ^ i64::from(hash))
    }

    pub(crate) fn at(self, x: i32, y: i32, z: i32) -> LegacyRandom {
        LegacyRandom::from_seed(self.0 ^ positional_seed(x, y, z))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_1_21_11_legacy_stream_and_noise_vectors() {
        let vectors = include_str!("../../../tools/datagen/worldgen-legacy-random-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 21);
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            let kind = fields.next().unwrap();
            let mut words = fields.map(|word| u64::from_str_radix(word, 16).unwrap());
            let mut random = LegacyRandom::from_seed(words.next().unwrap() as i64);
            match kind {
                "stream" => {
                    for _ in 0..6 {
                        assert_eq!(random.next_u64(), words.next().unwrap(), "{row}");
                    }
                }
                "mixed" => {
                    assert_eq!(random.next_bounded(0), None);
                    assert_eq!(random.next_bounded(-1), None);
                    for bound in [1, 16, 255, 17, 1_073_741_825, 1_073_741_825, i32::MAX] {
                        assert_eq!(
                            random.next_bounded(bound).unwrap() as u64,
                            words.next().unwrap(),
                            "{row}"
                        );
                    }
                    assert_eq!(
                        u64::from(random.next_f32().to_bits()),
                        words.next().unwrap(),
                        "{row}"
                    );
                    assert_eq!(random.next_f64().to_bits(), words.next().unwrap(), "{row}");
                    assert_eq!(random.next_u64(), words.next().unwrap(), "{row}");
                }
                "noise" => {
                    let noise = crate::worldgen_noise::ImprovedNoise::from_legacy(&mut random);
                    assert_eq!(random.next_u64(), words.next().unwrap(), "{row}");
                    for [x, y, z] in [
                        [0.0, 0.0, 0.0],
                        [-31.25, -64.125, 16.75],
                        [4.25, -9.75, 0.125],
                        [30_000_000.5, 319.125, -30_000_000.25],
                        [2.0_f64.powi(-20), -0.5, -12.125],
                    ] {
                        assert_eq!(
                            noise.sample(x, y, z).unwrap().to_bits(),
                            words.next().unwrap(),
                            "{row}"
                        );
                    }
                }
                _ => panic!("unknown vector kind {kind}"),
            }
            assert!(words.next().is_none());
        }
    }

    #[test]
    fn java_1_21_11_vectors() {
        let vectors = include_str!("../../../tools/datagen/worldgen-random-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 18);
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            let kind = fields.next().unwrap();
            let seed = u64::from_str_radix(fields.next().unwrap(), 16).unwrap() as i64;
            let expected: Vec<_> = fields
                .map(|word| u64::from_str_radix(word, 16).unwrap())
                .collect();
            let mut random = XoroshiroRandom::from_seed(seed);
            let actual: Vec<_> = match kind {
                "stream" => (0..6).map(|_| random.next_u64()).collect(),
                "mixed" => {
                    let mut words: Vec<_> = [1, 16, 255, 17, 1_073_741_825, 1_073_741_825, i32::MAX]
                        .into_iter()
                        .map(|n| random.next_bounded(n).unwrap() as u64)
                        .collect();
                    words.push(u64::from(random.next_f32().to_bits()));
                    words.push(random.next_f64().to_bits());
                    words.push(random.next_u64());
                    words
                }
                "pos" => {
                    let factory = random.fork_positional();
                    let mut words: Vec<_> = [
                        (0, 0, 0),
                        (-31, -64, 16),
                        (30_000_000, 319, -30_000_000),
                        (i32::MIN, 0, i32::MAX),
                        (-31, -64, 16),
                    ]
                    .into_iter()
                    .map(|(x, y, z)| factory.at(x, y, z).next_u64())
                    .collect();
                    words.push(random.next_u64());
                    words
                }
                _ => panic!("unknown vector format: {kind}"),
            };
            assert_eq!(actual, expected, "{kind} seed {seed}");
        }
    }

    #[test]
    fn java_1_21_11_named_forks() {
        let vectors = include_str!("../../../tools/datagen/worldgen-named-random-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 5);
        for row in vectors.lines() {
            let mut numbers = row
                .split_ascii_whitespace()
                .map(|word| u64::from_str_radix(word, 16).unwrap());
            let seed = numbers.next().unwrap() as i64;
            let mut random = XoroshiroRandom::from_seed(seed);
            let factory = random.fork_positional();
            for name in [
                "",
                "octave_-15",
                "octave_-1",
                "octave_0",
                "octave_1",
                "minecraft:temperature",
                "octave_-15",
                "OCTAVE_-15",
                "\u{e9}",
                "e\u{301}",
                "雪🌱",
            ] {
                let mut named = factory.from_hash_of(name);
                for i in 0..2 {
                    assert_eq!(
                        named.next_u64(),
                        numbers.next().unwrap(),
                        "seed {seed}, {name:?}, draw {i}"
                    );
                }
            }
            assert_eq!(
                random.next_u64(),
                numbers.next().unwrap(),
                "parent stream for seed {seed}"
            );
            assert!(numbers.next().is_none());
        }
    }

    #[test]
    fn invalid_bounds_do_not_advance_the_stream() {
        let mut random = XoroshiroRandom::from_seed(99);
        let mut same = random.clone();
        assert_eq!(random.next_bounded(0), None);
        assert_eq!(random.next_bounded(i32::MIN), None);
        assert_eq!(random.next_u64(), same.next_u64());
    }
}

/// Java decoration's WorldgenRandom wrapper around Xoroshiro. The wrapper uses
/// Java legacy-width draws from the high bits, not XoroshiroRandom::next_bounded.
#[derive(Clone, Debug)]
pub struct DecorationRandom(XoroshiroRandom);

impl DecorationRandom {
    pub fn feature(world_seed: i64, x: i32, z: i32, index: i32, step: i32) -> (i64, Self) {
        let decoration = Self::decoration_seed(world_seed, x, z);
        (decoration, Self::from_decoration_seed(decoration, index, step))
    }

    pub(crate) fn decoration_seed(world_seed: i64, x: i32, z: i32) -> i64 {
        let mut root = Self(XoroshiroRandom::from_seed(world_seed));
        let x_factor = root.next_u64() as i64 | 1;
        let z_factor = root.next_u64() as i64 | 1;
        i64::from(x)
            .wrapping_mul(x_factor)
            .wrapping_add(i64::from(z).wrapping_mul(z_factor))
            ^ world_seed
    }

    pub(crate) fn from_decoration_seed(decoration: i64, index: i32, step: i32) -> Self {
        let feature = decoration
            .wrapping_add(i64::from(index))
            .wrapping_add(i64::from(step.wrapping_mul(10_000)));
        Self(XoroshiroRandom::from_seed(feature))
    }

    fn next_bits(&mut self, width: u32) -> u32 {
        (self.0.next_u64() >> (64 - width)) as u32
    }

    pub(crate) fn next_f32(&mut self) -> f32 {
        self.next_bits(24) as f32 * (1.0 / (1_u32 << 24) as f32)
    }

    pub(crate) fn next_f64(&mut self) -> f64 {
        let high = u64::from(self.next_bits(26)) << 27;
        let low = u64::from(self.next_bits(27));
        (high | low) as f64 * (1.0 / (1_u64 << 53) as f64)
    }

    pub fn next_u64(&mut self) -> u64 {
        let hi = i64::from(self.next_bits(32) as i32) << 32;
        let lo = i64::from(self.next_bits(32) as i32);
        hi.wrapping_add(lo) as u64
    }

    pub fn next_bounded(&mut self, bound: i32) -> Option<i32> {
        if bound <= 0 {
            return None;
        }
        let limit = bound - 1;
        if bound & limit == 0 {
            return Some(((i64::from(bound) * i64::from(self.next_bits(31))) >> 31) as i32);
        }
        loop {
            let bits = self.next_bits(31) as i32;
            let value = bits % bound;
            if (bits - value).wrapping_add(limit) >= 0 {
                return Some(value);
            }
        }
    }
}
