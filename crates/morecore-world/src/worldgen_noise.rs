//! One improved gradient-noise octave for the Java 1.21.11 generation model.
//! This is an offline building block, not a terrain generator or a density router.

use crate::worldgen_random::XoroshiroRandom;

// The 12 edge directions of a cube plus four repeated directions to use four hash bits.
const GRADIENTS: [[f64; 3]; 16] = [
    [1., 1., 0.],
    [-1., 1., 0.],
    [1., -1., 0.],
    [-1., -1., 0.],
    [1., 0., 1.],
    [-1., 0., 1.],
    [1., 0., -1.],
    [-1., 0., -1.],
    [0., 1., 1.],
    [0., -1., 1.],
    [0., 1., -1.],
    [0., -1., -1.],
    [1., 1., 0.],
    [0., -1., 1.],
    [-1., 1., 0.],
    [0., -1., -1.],
];

/// A seeded permutation and its three fractional offsets.
#[derive(Clone, Debug)]
pub struct ImprovedNoise {
    offset: [f64; 3],
    permutation: [u8; 256],
}

impl ImprovedNoise {
    pub fn new(random: &mut XoroshiroRandom) -> Self {
        let offset = std::array::from_fn(|_| random.next_f64() * 256.0);
        let mut permutation = std::array::from_fn(|i| i as u8);
        for i in 0..256 {
            let swap = random
                .next_bounded(256 - i as i32)
                .expect("positive shuffle bound");
            permutation.swap(i, i + swap as usize);
        }
        Self { offset, permutation }
    }

    /// The unscaled scalar sample. Nonfinite coordinates and points outside the Java signed
    /// integer lattice after adding the offsets are outside this primitive's supported domain.
    pub fn sample(&self, x: f64, y: f64, z: f64) -> Option<f64> {
        let point = [x + self.offset[0], y + self.offset[1], z + self.offset[2]];
        let integer = point.map(f64::floor);
        if integer
            .iter()
            .any(|v| !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(v))
        {
            return None;
        }
        let coords = integer.map(|v| v as i32 as u8);
        let [dx, dy, dz] = std::array::from_fn(|i| point[i] - integer[i]);
        let [tx, ty, tz] = [dx, dy, dz].map(fade);
        let layer = |z: u8, dz: f64| {
            let row = |y: u8, dy: f64| {
                lerp(
                    tx,
                    self.corner(coords, [0, y, z], [dx, dy, dz]),
                    self.corner(coords, [1, y, z], [dx - 1.0, dy, dz]),
                )
            };
            lerp(ty, row(0, dy), row(1, dy - 1.0))
        };
        Some(lerp(tz, layer(0, dz), layer(1, dz - 1.0)))
    }

    fn corner(&self, coords: [u8; 3], step: [u8; 3], delta: [f64; 3]) -> f64 {
        let [x, y, z] = std::array::from_fn(|i| coords[i].wrapping_add(step[i]));
        let p = |i: u8| self.permutation[usize::from(i)];
        let hashed = p(p(p(x).wrapping_add(y)).wrapping_add(z));
        let g = GRADIENTS[usize::from(hashed & 15)];
        g[0] * delta[0] + g[1] * delta[1] + g[2] * delta[2]
    }
}

fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(t: f64, a: f64, b: f64) -> f64 {
    a + t * (b - a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_1_21_11_octave_samples_and_rng_position() {
        let vectors = include_str!("../../../tools/datagen/worldgen-noise-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 6);
        for line in vectors.lines() {
            let mut numbers = line
                .split_ascii_whitespace()
                .map(|s| u64::from_str_radix(s, 16).unwrap());
            let seed = numbers.next().unwrap() as i64;
            let mut random = XoroshiroRandom::from_seed(seed);
            let noise = ImprovedNoise::new(&mut random);
            assert_eq!(
                random.next_u64(),
                numbers.next().unwrap(),
                "shuffle draws for {seed}"
            );
            let [x, y, z] = noise.offset.map(|v| -v);
            let cases = [
                [0.0, 0.0, 0.0],
                [-31.25, -64.125, 16.75],
                [4.25, -9.75, 0.125],
                [30_000_000.5, 319.125, -30_000_000.25],
                [1.0 / (1_u64 << 20) as f64, -0.5, -12.125],
                [-256.25, 16.25, -128.75],
                [-0.25, 16.25, -128.75],
                [x, y, z],
                [x - 1.0 / (1_u64 << 32) as f64, y, z],
                [x + 1.0 / (1_u64 << 32) as f64, y, z],
            ];
            for [x, y, z] in cases {
                assert_eq!(
                    noise.sample(x, y, z).unwrap().to_bits(),
                    numbers.next().unwrap(),
                    "seed {seed}, sample at {x},{y},{z}"
                );
            }
            assert!(numbers.next().is_none());
        }
    }

    #[test]
    fn invalid_points_are_rejected() {
        let sampler = ImprovedNoise::new(&mut XoroshiroRandom::from_seed(0));
        assert_eq!(sampler.sample(f64::NAN, 0.0, 0.0), None);
        assert_eq!(sampler.sample(0.0, f64::INFINITY, 0.0), None);
        assert_eq!(sampler.sample(0.0, 0.0, -3.0e9), None);
    }
}
