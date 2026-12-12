//! Bounded fixed-point biome climate scoring, not wired to the world.

/// Quantizes finite bounded coordinates using Java's f32 multiplication then truncation.
pub fn quantize(value: f32) -> Option<i32> {
    (-8.0..=8.0).contains(&value).then_some((value * 10_000.0) as i32)
}

pub fn unquantize(value: i32) -> Option<f32> {
    (-80_000..=80_000)
        .contains(&value)
        .then_some(value as f32 / 10_000.0)
}

#[derive(Clone, Copy, Debug)]
pub struct ClimateBand {
    lo: i32,
    hi: i32,
}

impl ClimateBand {
    pub fn new(lo: f32, hi: f32) -> Option<Self> {
        (lo <= hi).then_some(Self {
            lo: quantize(lo)?,
            hi: quantize(hi)?,
        })
    }

    pub fn distance(self, value: i32) -> i64 {
        let v = i64::from(value);
        (i64::from(self.lo) - v).max(v - i64::from(self.hi)).max(0)
    }
}

/// Java climate sampler callback order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClimateAxis {
    Temperature,
    Humidity,
    Continentalness,
    Erosion,
    Depth,
    Weirdness,
}
impl ClimateAxis {
    pub const ORDER: [Self; 6] = [
        Self::Temperature,
        Self::Humidity,
        Self::Continentalness,
        Self::Erosion,
        Self::Depth,
        Self::Weirdness,
    ];
}

/// Axis order: temperature, humidity, continentalness, erosion, depth, weirdness.
#[derive(Clone, Copy, Debug)]
pub struct ClimateTarget([i32; 6]);

impl ClimateTarget {
    pub fn new(input: [f32; 6]) -> Option<Self> {
        let mut out = [0; 6];
        for (slot, value) in out.iter_mut().zip(input) {
            *slot = quantize(value)?;
        }
        Some(Self(out))
    }

    /// Samples the lower block origin of a quart. Overflow is rejected before any density runs.
    /// On unavailable or unsupported density, stops without exposing a partial target.
    pub fn sample_quart(
        [x, y, z]: [i32; 3],
        mut density: impl FnMut(ClimateAxis, [i32; 3]) -> Option<f64>,
    ) -> Option<Self> {
        let block = [x.checked_mul(4)?, y.checked_mul(4)?, z.checked_mul(4)?];
        let mut coordinates = [0; 6];
        for (out, axis) in coordinates.iter_mut().zip(ClimateAxis::ORDER) {
            *out = quantize(density(axis, block)? as f32)?;
        }
        Some(Self(coordinates))
    }

    pub fn quantized(self) -> [i32; 6] {
        self.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClimateProfile {
    bands: [ClimateBand; 6],
    offset: i32,
}

impl ClimateProfile {
    pub fn new(bands: [ClimateBand; 6], offset: f32) -> Option<Self> {
        Some(Self {
            bands,
            offset: quantize(offset)?,
        })
    }

    pub fn squared_distance(&self, target: ClimateTarget) -> i64 {
        self.bands
            .iter()
            .zip(target.0)
            .map(|(band, q)| band.distance(q).pow(2))
            .sum::<i64>()
            + i64::from(self.offset).pow(2)
    }
}

/// Returns the unique closest profile in a bounded table; a Java R-tree tie is not modelled.
pub fn unique_nearest(target: ClimateTarget, profiles: &[ClimateProfile]) -> Option<usize> {
    if profiles.len() > 1024 {
        return None;
    }
    let (mut best, mut best_score) = (None, i64::MAX);
    for (i, p) in profiles.iter().enumerate() {
        let score = p.squared_distance(target);
        if score < best_score {
            best = Some(i);
            best_score = score;
        } else if score == best_score {
            best = None;
        }
    }
    best
}

// Registry keys and quantized point parameters from the Java 1.21.11 Nether preset.
const NETHER_BIOMES: [&str; 5] = [
    "minecraft:nether_wastes",
    "minecraft:soul_sand_valley",
    "minecraft:crimson_forest",
    "minecraft:warped_forest",
    "minecraft:basalt_deltas",
];

const fn nether_profile(temperature: i32, humidity: i32, offset: i32) -> ClimateProfile {
    let mut bands = [ClimateBand { lo: 0, hi: 0 }; 6];
    bands[0] = ClimateBand {
        lo: temperature,
        hi: temperature,
    };
    bands[1] = ClimateBand {
        lo: humidity,
        hi: humidity,
    };
    ClimateProfile { bands, offset }
}

const NETHER_PROFILES: [ClimateProfile; 5] = [
    nether_profile(0, 0, 0),
    nether_profile(0, -5000, 0),
    nether_profile(4000, 0, 0),
    nether_profile(0, 5000, 3750),
    nether_profile(-5000, 0, 1750),
];

/// The preset's uniquely closest biome key. Exact ties remain unresolved: the Java R-tree
/// can return different winners for the same tied point depending on its prior lookup.
pub fn nether_biome(target: ClimateTarget) -> Option<&'static str> {
    unique_nearest(target, &NETHER_PROFILES).map(|i| NETHER_BIOMES[i])
}

/// The actual seeded Java 1.21.11 Nether climate router, independent of terrain and biome ties.
pub struct LegacyNetherClimate {
    temperature: crate::worldgen_octaves::NormalNoise,
    humidity: crate::worldgen_octaves::NormalNoise,
}

impl LegacyNetherClimate {
    pub fn from_seed(seed: i64) -> Option<Self> {
        use crate::worldgen_octaves::NormalNoise;
        use crate::worldgen_random::LegacyRandom;

        let mut temperature = LegacyRandom::from_seed(seed);
        let mut humidity = LegacyRandom::from_seed(seed.wrapping_add(1));
        Some(Self {
            temperature: NormalNoise::legacy_nether_biome(&mut temperature)?,
            humidity: NormalNoise::legacy_nether_biome(&mut humidity)?,
        })
    }

    /// The registry XZ scale is .25 on block coordinates. Legacy wiring has zero offsets
    /// and a fixed Y input of zero, so the two queries use the exact original quart X and Z.
    pub fn raw_fields(&self, [x, y, z]: [i32; 3]) -> Option<[f64; 2]> {
        x.checked_mul(4)?;
        y.checked_mul(4)?;
        z.checked_mul(4)?;
        let (x, z) = (f64::from(x), f64::from(z));
        Some([
            self.temperature.sample(x, 0.0, z)?,
            self.humidity.sample(x, 0.0, z)?,
        ])
    }

    pub fn sample(&self, quart: [i32; 3]) -> Option<ClimateTarget> {
        let [temperature, humidity] = self.raw_fields(quart)?;
        ClimateTarget::new([temperature as f32, humidity as f32, 0.0, 0.0, 0.0, 0.0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{Chunk, HeightmapKind};
    use morecore_data::{BlockState, biome_by_name};
    use morecore_types::{ChunkPos, Dimension};

    #[test]
    fn seeded_nether_climate_matches_the_actual_java_router() {
        let rows = include_str!("../../../tools/datagen/worldgen-nether-seeded-climate-1.21.11.txt");
        assert_eq!(rows.lines().count(), 10);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("seeded-climate"));
            let seed = cells.next().unwrap().parse().unwrap();
            let quart = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let fixed: [i32; 2] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let bits: [u64; 2] =
                std::array::from_fn(|_| u64::from_str_radix(cells.next().unwrap(), 16).unwrap());
            assert!(cells.next().is_none());
            let router = LegacyNetherClimate::from_seed(seed).unwrap();
            assert_eq!(router.raw_fields(quart).unwrap().map(f64::to_bits), bits, "{row}");
            assert_eq!(
                router.sample(quart).unwrap().quantized(),
                [fixed[0], fixed[1], 0, 0, 0, 0],
                "{row}"
            );
        }
        let router = LegacyNetherClimate::from_seed(1).unwrap();
        assert!(router.sample([i32::MAX, 0, 0]).is_none());
        assert!(router.sample([0, i32::MIN, 0]).is_none());
        assert!(router.sample([0, 0, i32::MAX]).is_none());
    }

    fn resolve_nether_ids() -> Option<[u16; 5]> {
        let mut ids = [0; 5];
        for (id, key) in ids.iter_mut().zip(NETHER_BIOMES) {
            *id = biome_by_name(key)?;
        }
        Some(ids)
    }

    fn fresh_nether_palette_fixture(
        pos: ChunkPos,
        mut density: impl FnMut(ClimateAxis, [i32; 3]) -> Option<f64>,
    ) -> Option<Chunk> {
        let (qx, qz) = (pos.x.checked_mul(4)?, pos.z.checked_mul(4)?);
        qx.checked_mul(4)?;
        qx.checked_add(3)?.checked_mul(4)?;
        qz.checked_mul(4)?;
        qz.checked_add(3)?.checked_mul(4)?;
        let ids = resolve_nether_ids()?;
        let mut staged = [0_u16; 128];
        // Java traverses each section X, then Y, then Z. The palette has a different order.
        for sy in 0..2_i32 {
            for x in 0..4 {
                for y in 0..4 {
                    for z in 0..4 {
                        let local_y = sy * 4 + y;
                        let target = ClimateTarget::sample_quart([qx + x, local_y, qz + z], &mut density)?;
                        let key = nether_biome(target)?;
                        let index = NETHER_BIOMES.iter().position(|&candidate| candidate == key)?;
                        staged[(local_y * 16 + z * 4 + x) as usize] = ids[index];
                    }
                }
            }
        }
        let mut chunk = Chunk::new_in_dimension(pos, 0, 32, ids[0], Dimension::Nether);
        chunk.set_block(0, 0, 0, BlockState::default_of("netherrack")?)?;
        for (i, id) in staged.into_iter().enumerate() {
            chunk.set_biome(
                ((i & 3) * 4) as i32,
                ((i >> 4) * 4) as i32,
                (((i >> 2) & 3) * 4) as i32,
                id,
            );
        }
        Some(chunk)
    }

    fn fixture_density(axis: ClimateAxis, [x, y, z]: [i32; 3]) -> f64 {
        let values = [[0.0, 0.0], [0.0, -0.8], [0.9, 0.0], [0.0, 0.8], [-0.9, 0.0]];
        let index =
            (i64::from(x.div_euclid(4)) + 2 * i64::from(y.div_euclid(4)) + 3 * i64::from(z.div_euclid(4)))
                .rem_euclid(5) as usize;
        match axis {
            ClimateAxis::Temperature => values[index][0],
            ClimateAxis::Humidity => values[index][1],
            _ => 0.0,
        }
    }

    #[test]
    fn java_nether_resolver_fills_two_fresh_palette_sections() {
        let pos = ChunkPos::new(-2, 3);
        let mut trace = Vec::new();
        let c = fresh_nether_palette_fixture(pos, |axis, block| {
            if axis == ClimateAxis::Temperature {
                trace.push(block);
            }
            Some(fixture_density(axis, block))
        })
        .unwrap();
        let mut expected_trace = Vec::new();
        for sy in 0..2_i32 {
            for x in 0..4 {
                for y in 0..4 {
                    for z in 0..4 {
                        expected_trace.push([4 * (-8 + x), 4 * (sy * 4 + y), 4 * (12 + z)]);
                    }
                }
            }
        }
        assert_eq!(trace, expected_trace);
        assert_eq!(c.pos(), pos);
        assert_eq!(c.dimension(), Dimension::Nether);
        assert_eq!(c.height(), 32);
        let ids = resolve_nether_ids().unwrap();
        let fixtures = include_str!("../../../tools/datagen/worldgen-nether-palette-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 2);
        for (sy, row) in fixtures.lines().enumerate() {
            let mut fields = row.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("palette"));
            assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), sy * 4);
            let row = fields.next().unwrap().as_bytes();
            assert!(fields.next().is_none());
            assert_eq!(row.len(), 64);
            for (i, &label) in row.iter().enumerate() {
                let expected = ids[usize::from(label - b'0')];
                assert_eq!(c.sections()[sy].biomes().get(i), expected);
                assert_eq!(
                    c.biome(
                        ((i & 3) * 4 + 3) as i32,
                        (sy * 16 + (i >> 4) * 4 + 3) as i32,
                        (((i >> 2) & 3) * 4 + 3) as i32
                    ),
                    expected
                );
            }
        }
        assert_eq!(c.block(0, 0, 0), BlockState::default_of("netherrack").unwrap());
        assert_eq!(c.height_at(HeightmapKind::WorldSurface, 0, 0), 1);
        assert_eq!(c.height_at(HeightmapKind::WorldSurface, 1, 1), 0);
        assert_eq!(c.sky_light_at(0, 0, 0), 0);
        assert_eq!(c.block_light_at(0, 0, 0), 0);
    }

    #[test]
    fn fresh_palette_matches_java_anvil_nbt_words() {
        use crate::chunk_nbt::ChunkNbt;
        use morecore_nbt::{List, ReadLimits, Tag, read_named};

        let p = ChunkPos::new(-2, 3);
        let chunk =
            fresh_nether_palette_fixture(p, |axis, block| Some(fixture_density(axis, block))).unwrap();
        let fresh = ChunkNbt::from_chunk(chunk);
        let encoded = fresh.encode().unwrap();
        let mut input = encoded.as_slice();
        let (_, root) = read_named(&mut input, ReadLimits::default()).unwrap();
        assert!(input.is_empty());
        assert_eq!(root.get_i64("DataVersion"), Some(4671));
        assert_eq!(root.get_i64("xPos"), Some(-2));
        assert_eq!(root.get_i64("zPos"), Some(3));
        let Some(Tag::List(List::Compound(sections))) = root.get("sections") else {
            panic!("missing chunk sections");
        };
        assert_eq!(sections.len(), 2);
        let fixtures = include_str!("../../../tools/datagen/worldgen-nether-palette-nbt-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 2);
        for (y, (section, line)) in sections.iter().zip(fixtures.lines()).enumerate() {
            assert_eq!(section.get_i64("Y"), Some(y as i64));
            let biome = section.get_compound("biomes").unwrap();
            let Some(Tag::List(List::String(entries))) = biome.get("palette") else {
                panic!("missing biome palette names");
            };
            let Some(Tag::LongArray(actual)) = biome.get("data") else {
                panic!("missing packed biome data");
            };
            let mut fields = line.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("packed"));
            assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), y);
            assert_eq!(fields.next(), Some("3"));
            assert_eq!(entries.len(), 5);
            for name in entries {
                assert_eq!(fields.next(), Some(name.as_str()));
            }
            assert_eq!(actual.len(), 4);
            for &word in actual {
                assert_eq!(i64::from_str_radix(fields.next().unwrap(), 16).unwrap(), word);
            }
            assert!(fields.next().is_none());
        }
        let restored = ChunkNbt::decode_in_dimension(
            &encoded,
            p,
            0,
            32,
            resolve_nether_ids().unwrap()[0],
            Dimension::Nether,
        )
        .unwrap();
        assert_eq!(restored.chunk().dimension(), Dimension::Nether);
        for (wanted, got) in fresh.chunk().sections().iter().zip(restored.chunk().sections()) {
            for i in 0..64 {
                assert_eq!(got.biomes().get(i), wanted.biomes().get(i));
            }
        }
    }

    #[test]
    fn fresh_palette_never_returns_a_partial_chunk() {
        let pos = ChunkPos::new(-2, 3);
        let mut examined = 0;
        assert!(
            fresh_nether_palette_fixture(pos, |axis, block| {
                examined += 1;
                if axis == ClimateAxis::Weirdness && block == [-20, 28, 60] {
                    None
                } else {
                    Some(fixture_density(axis, block))
                }
            })
            .is_none()
        );
        assert_eq!(examined, 128 * 6);
        assert!(
            fresh_nether_palette_fixture(ChunkPos::new(i32::MAX, 0), |_, _| panic!("invalid base sampled"))
                .is_none()
        );
        assert!(
            fresh_nether_palette_fixture(pos, |axis, _| Some(if axis == ClimateAxis::Temperature {
                0.2
            } else {
                0.0
            }))
            .is_none()
        );
    }

    #[test]
    fn java_1_21_11_nether_climate_preset() {
        let rows = include_str!("../../../tools/datagen/worldgen-nether-climate-1.21.11.txt");
        let (mut unique, mut tied) = (0, 0);
        for row in rows.lines() {
            let mut fields = row.split_ascii_whitespace();
            assert_eq!(fields.next(), Some("nether"));
            let input = std::array::from_fn(|_| fields.next().unwrap().parse().unwrap());
            let actual = nether_biome(ClimateTarget::new(input).unwrap());
            match fields.next().unwrap() {
                "-" => {
                    assert_eq!(actual, None, "{row}");
                    tied += 1;
                }
                expected => {
                    assert_eq!(actual, Some(expected), "{row}");
                    unique += 1;
                }
            }
            assert!(fields.next().is_none());
        }
        assert_eq!((unique, tied), (18, 3));
    }

    #[test]
    fn java_1_21_11_climate_quart_bridge() {
        let rows = include_str!("../../../tools/datagen/worldgen-climate-quart-1.21.11.txt");
        assert_eq!(rows.lines().count(), 9);
        for row in rows.lines() {
            let mut numbers = row.split_ascii_whitespace();
            assert_eq!(numbers.next(), Some("quart"));
            let mut numbers = numbers.map(|v| v.parse::<i32>().unwrap());
            let quart = std::array::from_fn(|_| numbers.next().unwrap());
            let expected = std::array::from_fn(|_| numbers.next().unwrap());
            assert!(numbers.next().is_none());
            let mut calls = Vec::new();
            let target = ClimateTarget::sample_quart(quart, |axis, block @ [x, y, z]| {
                assert_eq!(block, quart.map(|a| a * 4));
                calls.push(axis);
                Some(match axis {
                    ClimateAxis::Temperature => f64::from(x % 97) / 113.0 + 0.0000999999997,
                    ClimateAxis::Humidity => f64::from(z % 89) / 97.0 - 0.0001,
                    ClimateAxis::Continentalness => f64::from(y % 101) / 123.0 + 0.0001,
                    ClimateAxis::Erosion => f64::from(x % 31) / 90.0 - f64::from(z % 17) / 73.0,
                    ClimateAxis::Depth => f64::from(y % 17) / 45.0 - f64::from(x % 23) / 91.0,
                    ClimateAxis::Weirdness => f64::from(z % 29) / 71.0 + f64::from(y % 19) / 85.0,
                })
            })
            .unwrap();
            assert_eq!(calls, ClimateAxis::ORDER);
            assert_eq!(target.quantized(), expected, "{row}");
        }
    }

    #[test]
    fn quart_bridge_checks_bounds_before_call_and_fails_closed() {
        for quart in [
            [536870912, 0, 0],
            [-536870913, 0, 0],
            [0, i32::MAX, 0],
            [0, 0, i32::MIN],
        ] {
            assert!(ClimateTarget::sample_quart(quart, |_, _| panic!("overflowing context")).is_none());
        }
        for bad in [None, Some(f64::NAN), Some(9.0)] {
            let mut calls = Vec::new();
            assert!(
                ClimateTarget::sample_quart([0, 0, 0], |axis, _| {
                    calls.push(axis);
                    if axis == ClimateAxis::Continentalness {
                        bad
                    } else {
                        Some(0.0)
                    }
                })
                .is_none()
            );
            assert_eq!(calls, ClimateAxis::ORDER[..3]);
        }
    }

    fn profiles() -> [ClimateProfile; 3] {
        let n = [-1.0, 1.0];
        [
            ([[-0.8, -0.2], [0.1, 0.3], n, n, [-0.5, 0.5], n], 0.15),
            ([[0.15, 0.6], n, [0.3, 0.6], n, n, [-0.2, 0.2]], 0.1),
            (
                [
                    [-0.1, 0.15],
                    [-0.5, 0.5],
                    [-0.25, 0.25],
                    [-0.4, 0.4],
                    [-0.3, 0.3],
                    [-0.2, 0.2],
                ],
                0.0,
            ),
        ]
        .map(|(bands, bias)| {
            ClimateProfile::new(bands.map(|[lo, hi]| ClimateBand::new(lo, hi).unwrap()), bias).unwrap()
        })
    }

    #[test]
    fn java_1_21_11_climate_vectors() {
        let profiles = profiles();
        let band = ClimateBand::new(-0.35, 0.2).unwrap();
        let mut counts = [0; 3];
        for row in include_str!("../../../tools/datagen/worldgen-climate-1.21.11.txt").lines() {
            let mut cells = row.split_ascii_whitespace();
            match cells.next() {
                Some("quant") => {
                    let input = f32::from_bits(u32::from_str_radix(cells.next().unwrap(), 16).unwrap());
                    let q = cells.next().unwrap().parse().unwrap();
                    let value_bits = u32::from_str_radix(cells.next().unwrap(), 16).unwrap();
                    assert_eq!(quantize(input), Some(q), "{row}");
                    assert_eq!(unquantize(q).unwrap().to_bits(), value_bits, "{row}");
                    counts[0] += 1;
                }
                Some("band") => {
                    let q = cells.next().unwrap().parse().unwrap();
                    let d: i64 = cells.next().unwrap().parse().unwrap();
                    assert_eq!(band.distance(q), d, "{row}");
                    counts[1] += 1;
                }
                Some("rank") => {
                    let points = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
                    let expected = cells.next().unwrap().parse().unwrap();
                    let target = ClimateTarget::new(points).unwrap();
                    assert_eq!(unique_nearest(target, &profiles), Some(expected), "{row}");
                    counts[2] += 1;
                }
                _ => panic!("Invalid fixture: {row}"),
            }
            assert!(cells.next().is_none());
        }
        assert_eq!(counts, [12, 9, 10]);
    }

    #[test]
    fn rejects_ties_and_invalid_inputs() {
        let mut coordinates = [0.0; 6];
        let target = ClimateTarget::new(coordinates).unwrap();
        let [a, b, _] = profiles();
        assert_eq!(unique_nearest(target, &[a, a]), None);
        assert_eq!(unique_nearest(target, &[]), None);
        assert_eq!(unique_nearest(target, &vec![b; 1025]), None);
        coordinates[5] = f32::NAN;
        assert!(ClimateTarget::new(coordinates).is_none());
        assert!(ClimateBand::new(1.0, 0.0).is_none());
        assert!(ClimateBand::new(-8.001, 0.0).is_none());
        assert!(quantize(f32::INFINITY).is_none());
        assert!(unquantize(i32::MIN).is_none());
    }
}
