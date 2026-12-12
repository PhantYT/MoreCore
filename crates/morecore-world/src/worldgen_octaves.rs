//! Bounded Java 1.21.11 Perlin octave accumulation.
//! Not wired to terrain generation; only a bounded subset of both seed modes is supported.

use crate::worldgen_noise::ImprovedNoise;
use crate::worldgen_random::{LegacyRandom, XoroshiroRandom};

const MAX_OCTAVES: usize = 32;
const MAX_AMPLITUDE: f64 = 32.0;
const MAX_COORDINATE: f64 = 1_099_511_627_776.0; // 2^40
const WRAP_PERIOD: f64 = 33_554_432.0; // 2^25

/// A contiguous list of octave weights; zero slots affect scales but need no sampler.
#[derive(Clone, Debug)]
pub struct PerlinOctaves {
    octaves: Vec<Option<(f64, ImprovedNoise)>>,
    input_factor: f64,
    value_factor: f64,
}

impl PerlinOctaves {
    /// Accepts 1–32 weights in [-32,32] and octave indices in [-32,16].
    /// Invalid layouts are rejected before touching the parent random stream.
    pub fn new(random: &mut XoroshiroRandom, first_octave: i32, amplitudes: &[f64]) -> Option<Self> {
        if amplitudes.is_empty()
            || amplitudes.len() > MAX_OCTAVES
            || !(-32..=16).contains(&first_octave)
            || first_octave + amplitudes.len() as i32 - 1 > 16
            || amplitudes
                .iter()
                .any(|a| !(-MAX_AMPLITUDE..=MAX_AMPLITUDE).contains(a))
        {
            return None;
        }
        let fork = random.fork_positional();
        let octaves = amplitudes
            .iter()
            .enumerate()
            .map(|(i, &amplitude)| {
                (amplitude != 0.0).then(|| {
                    let key = format!("octave_{}", first_octave + i as i32);
                    (amplitude, ImprovedNoise::new(&mut fork.from_hash_of(&key)))
                })
            })
            .collect();
        let n = 2.0_f64.powi(amplitudes.len() as i32);
        Some(Self {
            octaves,
            input_factor: 2.0_f64.powi(first_octave),
            value_factor: (n * 0.5) / (n - 1.0),
        })
    }

    /// Legacy source with the named octave layout used by ordinary Nether surface noises.
    fn from_named_legacy(random: &mut LegacyRandom, first: i32, weights: &[f64]) -> Option<Self> {
        if weights.is_empty()
            || weights.len() > MAX_OCTAVES
            || !(-32..=16).contains(&first)
            || first + weights.len() as i32 - 1 > 16
            || weights
                .iter()
                .any(|a| !(-MAX_AMPLITUDE..=MAX_AMPLITUDE).contains(a))
        {
            return None;
        }
        let fork = crate::worldgen_random::LegacyPositional::fork(random);
        let octaves = weights
            .iter()
            .enumerate()
            .map(|(i, &weight)| {
                (weight != 0.0).then(|| {
                    let key = format!("octave_{}", first + i as i32);
                    (weight, ImprovedNoise::from_legacy(&mut fork.named(&key)))
                })
            })
            .collect();
        let n = 2.0_f64.powi(weights.len() as i32);
        Some(Self {
            octaves,
            input_factor: 2.0_f64.powi(first),
            value_factor: (n * 0.5) / (n - 1.0),
        })
    }

    /// Builds the legacy sequential stream for strictly increasing active indices in -31..=0.
    /// The zero anchor consumes a sampler even when absent; invalid layouts consume nothing.
    pub fn from_legacy(random: &mut LegacyRandom, active: &[i32]) -> Option<Self> {
        if active.is_empty()
            || active.len() > MAX_OCTAVES
            || !(-31..=0).contains(&active[0])
            || *active.last()? > 0
            || active.windows(2).any(|p| p[0] >= p[1])
        {
            return None;
        }
        let (first, last) = (active[0], *active.last()?);
        let len = (last - first + 1) as usize;
        let mut octaves = vec![None; len];
        let zero = ImprovedNoise::from_legacy(random);
        if last == 0 {
            octaves[len - 1] = Some((1.0, zero));
        }
        for octave in (first..0).rev() {
            if active.binary_search(&octave).is_ok() {
                octaves[(octave - first) as usize] = Some((1.0, ImprovedNoise::from_legacy(random)));
            } else {
                random.skip_octave();
            }
        }
        let n = 2.0_f64.powi(len as i32);
        Some(Self {
            octaves,
            input_factor: 2.0_f64.powi(first),
            value_factor: (n * 0.5) / (n - 1.0),
        })
    }

    /// Samples in octave order with Java's coordinate wrapping and normalization.
    /// This supported interface bounds finite input coordinates to ±2^40.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> Option<f64> {
        if [x, y, z]
            .iter()
            .any(|c| !(-MAX_COORDINATE..=MAX_COORDINATE).contains(c))
        {
            return None;
        }
        let mut input = self.input_factor;
        let mut weight = self.value_factor;
        let mut sum = 0.0;
        for octave in &self.octaves {
            if let Some((amplitude, noise)) = octave {
                let sample = noise.sample(wrap(x * input), wrap(y * input), wrap(z * input))?;
                sum += amplitude * sample * weight;
            }
            input *= 2.0;
            weight *= 0.5;
        }
        Some(sum)
    }
}

fn wrap(value: f64) -> f64 {
    value - (value / WRAP_PERIOD + 0.5).floor() * WRAP_PERIOD
}

/// Two octave stacks, normalized as Java 1.21.11.
#[derive(Clone, Debug)]
pub struct NormalNoise {
    first: PerlinOctaves,
    second: PerlinOctaves,
    value_factor: f64,
}

impl NormalNoise {
    /// Requires at least one nonzero octave; rejected layouts leave the parent unchanged.
    pub fn new(random: &mut XoroshiroRandom, first_octave: i32, amplitudes: &[f64]) -> Option<Self> {
        if amplitudes.len() > MAX_OCTAVES {
            return None;
        }
        let start = amplitudes.iter().position(|&a| a != 0.0)?;
        let end = amplitudes.iter().rposition(|&a| a != 0.0)?;
        let first = PerlinOctaves::new(random, first_octave, amplitudes)?;
        let second = PerlinOctaves::new(random, first_octave, amplitudes)?;
        let expected_deviation = 0.1 * (1.0 + 1.0 / (end - start + 1) as f64);
        Some(Self {
            first,
            second,
            value_factor: (1.0 / 6.0) / expected_deviation,
        })
    }

    /// Legacy Java Nether biome climate noise: two consecutive octave stacks at -7 and -6.
    pub(crate) fn legacy_nether_biome(random: &mut LegacyRandom) -> Option<Self> {
        let first = PerlinOctaves::from_legacy(random, &[-7, -6])?;
        let second = PerlinOctaves::from_legacy(random, &[-7, -6])?;
        let expected_deviation = 0.1 * (1.0 + 1.0 / 2.0);
        Some(Self {
            first,
            second,
            value_factor: (1.0 / 6.0) / expected_deviation,
        })
    }

    pub(crate) fn legacy_surface_noise(
        random: &mut LegacyRandom,
        first: i32,
        weights: &[f64],
    ) -> Option<Self> {
        if weights.len() > MAX_OCTAVES {
            return None;
        }
        let start = weights.iter().position(|&w| w != 0.0)?;
        let end = weights.iter().rposition(|&w| w != 0.0)?;
        let first_stack = PerlinOctaves::from_named_legacy(random, first, weights)?;
        let second = PerlinOctaves::from_named_legacy(random, first, weights)?;
        let expected_deviation = 0.1 * (1.0 + 1.0 / (end - start + 1) as f64);
        Some(Self {
            first: first_stack,
            second,
            value_factor: (1.0 / 6.0) / expected_deviation,
        })
    }

    /// The second stack samples at Java's slightly larger spatial scale.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> Option<f64> {
        const SCALE: f64 = 1.018_126_888_217_522_7;
        let a = self.first.sample(x, y, z)?;
        let b = self.second.sample(x * SCALE, y * SCALE, z * SCALE)?;
        Some((a + b) * self.value_factor)
    }
}

/// The legacy scalar blend of two 16-octave stacks and an 8-octave selector.
/// This is a bounded sampler, not a terrain router or biome generator.
#[derive(Clone, Debug)]
pub struct BlendedNoise {
    min: [ImprovedNoise; 16],
    max: [ImprovedNoise; 16],
    main: [ImprovedNoise; 8],
    xz_multiplier: f64,
    y_multiplier: f64,
    xz_factor: f64,
    y_factor: f64,
    smear: f64,
}

impl BlendedNoise {
    /// The official Java 1.21.11 Nether base_3d_noise seeded by the world legacy stream.
    /// This does not apply the registered final-density graph or its interpolation.
    pub fn legacy_nether_base(seed: i64) -> Option<Self> {
        Self::from_legacy(&mut LegacyRandom::from_seed(seed), 0.25, 0.375, 80.0, 60.0, 8.0)
    }

    /// Builds the stacks in Java order; invalid parameters consume no random draws.
    pub fn from_legacy(
        rng: &mut LegacyRandom,
        xz_scale: f64,
        y_scale: f64,
        xz_factor: f64,
        y_factor: f64,
        smear_scale: f64,
    ) -> Option<Self> {
        if ![xz_scale, y_scale].iter().all(|v| (0.01..=4.0).contains(v))
            || ![xz_factor, y_factor].iter().all(|v| (1.0..=512.0).contains(v))
            || !(1.0..=32.0).contains(&smear_scale)
        {
            return None;
        }
        let xz_multiplier = 684.412 * xz_scale;
        let y_multiplier = 684.412 * y_scale;
        Some(Self {
            min: std::array::from_fn(|_| ImprovedNoise::from_legacy(rng)),
            max: std::array::from_fn(|_| ImprovedNoise::from_legacy(rng)),
            main: std::array::from_fn(|_| ImprovedNoise::from_legacy(rng)),
            xz_multiplier,
            y_multiplier,
            xz_factor,
            y_factor,
            smear: y_multiplier * smear_scale,
        })
    }

    /// Samples at an integer block position with the Java wrapping and vertical quantization.
    pub fn sample(&self, x: i32, y: i32, z: i32) -> Option<f64> {
        let [x, y, z] = [
            f64::from(x) * self.xz_multiplier,
            f64::from(y) * self.y_multiplier,
            f64::from(z) * self.xz_multiplier,
        ];
        let main = [x / self.xz_factor, y / self.y_factor, z / self.xz_factor];
        let blend = (blended_stack(&self.main, main, self.smear / self.y_factor)? / 10.0 + 1.0) / 2.0;
        let low = if blend < 1.0 {
            blended_stack(&self.min, [x, y, z], self.smear)? / 512.0
        } else {
            0.0
        };
        let high = if blend > 0.0 {
            blended_stack(&self.max, [x, y, z], self.smear)? / 512.0
        } else {
            0.0
        };
        let mixed = if blend < 0.0 {
            low
        } else if blend > 1.0 {
            high
        } else {
            low + blend * (high - low)
        };
        Some(mixed / 128.0)
    }
}

fn blended_stack(stack: &[ImprovedNoise], [x, y, z]: [f64; 3], smear: f64) -> Option<f64> {
    let mut sum = 0.0;
    let mut frequency = 1.0;
    for noise in stack {
        sum += noise.sample_vertical(
            wrap(x * frequency),
            wrap(y * frequency),
            wrap(z * frequency),
            smear * frequency,
            y * frequency,
        )? / frequency;
        frequency *= 0.5;
    }
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_nether_base_matches_official_java_density_holder() {
        let rows = include_str!("../../../tools/datagen/worldgen-nether-base-noise-1.21.11.txt");
        assert_eq!(rows.lines().count(), 35);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-base"));
            let seed = cells.next().unwrap().parse().unwrap();
            let [x, y, z] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let bits = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let raw = BlendedNoise::legacy_nether_base(seed)
                .unwrap()
                .sample(x, y, z)
                .unwrap();
            assert_eq!(raw.to_bits(), bits, "{row}");
        }
    }

    #[test]
    fn java_1_21_11_blended_samples_and_parent_stream() {
        let rows = include_str!("../../../tools/datagen/worldgen-blended-noise-1.21.11.txt");
        assert_eq!(rows.lines().count(), 9);
        let settings = [
            [0.25, 0.125, 80.0, 160.0, 8.0],
            [1.0, 1.0, 80.0, 160.0, 8.0],
            [0.5, 0.25, 40.0, 120.0, 4.0],
        ];
        for row in rows.lines() {
            let mut words = row
                .split_ascii_whitespace()
                .map(|word| u64::from_str_radix(word, 16).unwrap());
            let mut rng = LegacyRandom::from_seed(words.next().unwrap() as i64);
            let [xz, y, xf, yf, smear] = settings[words.next().unwrap() as usize];
            let noise = BlendedNoise::from_legacy(&mut rng, xz, y, xf, yf, smear).unwrap();
            assert_eq!(rng.next_u64(), words.next().unwrap(), "{row}");
            for [x, y, z] in [
                [0, 0, 0],
                [-31, -64, 16],
                [17, 63, -29],
                [30_000_000, 319, -30_000_000],
                [128, -50, 512],
                [22, 0, -13],
                [314_159, -1, -271_828],
            ] {
                assert_eq!(
                    noise.sample(x, y, z).unwrap().to_bits(),
                    words.next().unwrap(),
                    "{row}"
                );
            }
            assert!(words.next().is_none());
        }
    }

    #[test]
    fn invalid_blended_parameters_do_not_touch_rng() {
        let mut rng = LegacyRandom::from_seed(-73);
        let mut same = rng.clone();
        assert!(BlendedNoise::from_legacy(&mut rng, f64::NAN, 1., 80., 160., 8.).is_none());
        assert!(BlendedNoise::from_legacy(&mut rng, 1., 1., 0., 160., 8.).is_none());
        assert!(BlendedNoise::from_legacy(&mut rng, 1., 1., 80., 160., 33.).is_none());
        assert_eq!(rng.next_u64(), same.next_u64());
    }

    #[test]
    fn java_1_21_11_legacy_octaves_and_parent_stream() {
        let vectors = include_str!("../../../tools/datagen/worldgen-legacy-octaves-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 15);
        let layouts: [&[i32]; 5] = [
            &[0],
            &[-2, 0],
            &[-3, -1],
            &[-5, -4, -1, 0],
            &[-7, -6, -5, -4, -3, -2, -1, 0],
        ];
        for row in vectors.lines() {
            let mut words = row
                .split_ascii_whitespace()
                .map(|word| u64::from_str_radix(word, 16).unwrap());
            let seed = words.next().unwrap() as i64;
            let layout = words.next().unwrap() as usize;
            let mut random = LegacyRandom::from_seed(seed);
            let perlin = PerlinOctaves::from_legacy(&mut random, layouts[layout]).unwrap();
            assert_eq!(random.next_u64(), words.next().unwrap(), "{row}");
            for [x, y, z] in [
                [0.0, 0.0, 0.0],
                [-31.25, -64.125, 16.75],
                [30_000_000.5, 319.125, -30_000_000.25],
                [2_147_483_648.0, 2_147_483_647.0, -2_147_483_648.0],
            ] {
                assert_eq!(
                    perlin.sample(x, y, z).unwrap().to_bits(),
                    words.next().unwrap(),
                    "{row}"
                );
            }
            assert!(words.next().is_none());
        }
    }

    #[test]
    fn invalid_legacy_indices_do_not_advance_the_stream() {
        let mut random = LegacyRandom::from_seed(-73);
        let mut same = random.clone();
        for wrong in [&[][..], &[-2, -3][..], &[-1, -1][..], &[-2, 1][..], &[-32][..]] {
            assert!(PerlinOctaves::from_legacy(&mut random, wrong).is_none());
        }
        assert_eq!(random.next_u64(), same.next_u64());
    }

    #[test]
    fn java_1_21_11_normal_and_parent_stream() {
        let vectors = include_str!("../../../tools/datagen/worldgen-normal-noise-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 16);
        let layouts: [(i32, &[f64]); 4] = [
            (-7, &[1.0]),
            (-5, &[0.0, 0.75, 0.0, 1.0, 0.0]),
            (-2, &[-0.25, 0.0, 0.5]),
            (0, &[0.0, 1.0, 0.0, 0.0]),
        ];
        for row in vectors.lines() {
            let mut numbers = row
                .split_ascii_whitespace()
                .map(|s| u64::from_str_radix(s, 16).unwrap());
            let seed = numbers.next().unwrap() as i64;
            let layout = numbers.next().unwrap() as usize;
            let (first, weights) = layouts[layout];
            let mut random = XoroshiroRandom::from_seed(seed);
            let noise = NormalNoise::new(&mut random, first, weights).unwrap();
            assert_eq!(
                random.next_u64(),
                numbers.next().unwrap(),
                "parent seed {seed}, layout {layout}"
            );
            for [x, y, z] in [
                [0.0, 0.0, 0.0],
                [-31.25, -64.125, 16.75],
                [4.25, -9.75, 0.125],
                [-2.25, 9.0, -16.5],
                [30_000_000.5, 319.125, -30_000_000.25],
                [2_147_483_648.0, 2_147_483_647.0, -2_147_483_648.0],
                [2_147_483_649.0, 2_147_483_648.0, -2_147_483_649.0],
            ] {
                assert_eq!(
                    noise.sample(x, y, z).unwrap().to_bits(),
                    numbers.next().unwrap(),
                    "seed {seed}, layout {layout}, at {x},{y},{z}"
                );
            }
            assert!(numbers.next().is_none());
        }
    }

    #[test]
    fn normal_rejects_all_zero_and_invalid_layouts_without_advancing() {
        let mut random = XoroshiroRandom::from_seed(-73);
        let mut same = random.clone();
        assert!(NormalNoise::new(&mut random, -7, &[0.0, -0.0]).is_none());
        assert!(NormalNoise::new(&mut random, -7, &[f64::NAN]).is_none());
        assert_eq!(random.next_u64(), same.next_u64());
        let valid = NormalNoise::new(&mut random, -7, &[1.0]).unwrap();
        assert!(valid.sample(MAX_COORDINATE, 0.0, 0.0).is_none());
    }

    #[test]
    fn java_1_21_11_octaves_and_parent_stream() {
        let vectors = include_str!("../../../tools/datagen/worldgen-octaves-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 16);
        let layouts: [(i32, &[f64]); 4] = [
            (-7, &[1.0]),
            (-5, &[0.0, 0.75, 0.0, 1.0, 0.0]),
            (-2, &[-0.25, 0.0, 0.5]),
            (-2, &[0.0, 0.0]),
        ];
        for row in vectors.lines() {
            let mut numbers = row
                .split_ascii_whitespace()
                .map(|s| u64::from_str_radix(s, 16).unwrap());
            let seed = numbers.next().unwrap() as i64;
            let layout = numbers.next().unwrap() as usize;
            let (first, weights) = layouts[layout];
            let mut random = XoroshiroRandom::from_seed(seed);
            let perlin = PerlinOctaves::new(&mut random, first, weights).unwrap();
            assert_eq!(
                random.next_u64(),
                numbers.next().unwrap(),
                "parent seed {seed}, layout {layout}"
            );
            for [x, y, z] in [
                [0.0, 0.0, 0.0],
                [-31.25, -64.125, 16.75],
                [4.25, -9.75, 0.125],
                [-2.25, 9.0, -16.5],
                [30_000_000.5, 319.125, -30_000_000.25],
                [2_147_483_648.0, 2_147_483_647.0, -2_147_483_648.0],
                [2_147_483_649.0, 2_147_483_648.0, -2_147_483_649.0],
            ] {
                assert_eq!(
                    perlin.sample(x, y, z).unwrap().to_bits(),
                    numbers.next().unwrap(),
                    "seed {seed}, layout {layout}, at {x},{y},{z}"
                );
            }
            assert!(numbers.next().is_none());
        }
    }

    #[test]
    fn invalid_layouts_leave_parent_untouched_and_invalid_points_fail() {
        let mut random = XoroshiroRandom::from_seed(99);
        let mut same = random.clone();
        assert!(PerlinOctaves::new(&mut random, 0, &[]).is_none());
        assert!(PerlinOctaves::new(&mut random, 16, &[0.0, 1.0]).is_none());
        assert!(PerlinOctaves::new(&mut random, i32::MAX, &[0.0]).is_none());
        assert!(PerlinOctaves::new(&mut random, -32, &[0.0; 33]).is_none());
        assert!(PerlinOctaves::new(&mut random, -2, &[f64::NAN]).is_none());
        assert!(PerlinOctaves::new(&mut random, -2, &[32.1]).is_none());
        assert_eq!(random.next_u64(), same.next_u64());
        let valid = PerlinOctaves::new(&mut random, -2, &[1.0]).unwrap();
        assert_eq!(valid.sample(MAX_COORDINATE + 1.0, 0.0, 0.0), None);
        assert_eq!(valid.sample(0.0, f64::INFINITY, 0.0), None);
    }
}
