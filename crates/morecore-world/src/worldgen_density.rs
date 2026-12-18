//! Bounded Java 1.21.11 scalar density-router primitives, not wired to terrain.

/// Derive Java 1.21.11's biome zoom seed without exposing the original seed to a sampler.
pub fn biome_zoom_seed(seed: i64) -> i64 {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(seed.to_le_bytes());
    i64::from_le_bytes(std::array::from_fn(|i| hash[i]))
}

/// Locate the quart sampled for a block by the Java 1.21.11 biome zoom.
///
/// The caller supplies the already-obfuscated zoom seed and owns the quart data,
/// including neighboring chunks. Ties keep the first candidate in scan order.
/// This function neither generates a biome nor reads terrain.
pub fn nearest_biome_quart(zoom_seed: i64, pos: [i32; 3]) -> [i32; 3] {
    let shifted = pos.map(|v| v.wrapping_sub(2));
    let q = shifted.map(|v| v >> 2);
    let f = shifted.map(|v| f64::from(v & 3) / 4.0);
    let step = |s: i64, salt| {
        s.wrapping_mul(
            s.wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407),
        )
        .wrapping_add(salt)
    };
    let jitter = |s: i64| (((s >> 24) & 1023) as f64 / 1024.0 - 0.5) * 0.9;
    let mut best = f64::INFINITY;
    let mut selected = q;
    for i in 0..8 {
        let [dx, dy, dz] = [(i >> 2) & 1, (i >> 1) & 1, i & 1];
        let [a, b, c] = [q[0] + dx, q[1] + dy, q[2] + dz];
        let [rx, ry, rz] = [f[0] - f64::from(dx), f[1] - f64::from(dy), f[2] - f64::from(dz)];
        let mut s = [a, b, c, a, b, c]
            .into_iter()
            .fold(zoom_seed, |s, k| step(s, i64::from(k)));
        let ax = rx + jitter(s);
        s = step(s, zoom_seed);
        let ay = ry + jitter(s);
        s = step(s, zoom_seed);
        let az = rz + jitter(s);
        let distance = az * az + ay * ay + ax * ax;
        if distance < best {
            best = distance;
            selected = [a, b, c];
        }
    }
    selected
}

/// A height-based density ramp, clamped outside the configured Y interval.
#[derive(Clone, Copy, Debug)]
pub struct YClampedGradient {
    from_y: i32,
    to_y: i32,
    from: f64,
    to: f64,
}

impl YClampedGradient {
    /// Supports -2032..=2032 heights and finite densities in -64..=64.
    pub fn new(from_y: i32, to_y: i32, from: f64, to: f64) -> Option<Self> {
        if from_y >= to_y
            || !(-2032..=2032).contains(&from_y)
            || !(-2032..=2032).contains(&to_y)
            || !(-64.0..=64.0).contains(&from)
            || !(-64.0..=64.0).contains(&to)
        {
            return None;
        }
        Some(Self {
            from_y,
            to_y,
            from,
            to,
        })
    }

    pub fn sample(&self, y: i32) -> f64 {
        let t = (f64::from(y) - f64::from(self.from_y)) / (f64::from(self.to_y) - f64::from(self.from_y));
        if t < 0.0 {
            self.from
        } else if t > 1.0 {
            self.to
        } else {
            // At the exact upper endpoint Java still evaluates the lerp.
            self.from + t * (self.to - self.from)
        }
    }
}

/// Java's finite density squeeze, which saturates at ±11/24.
pub fn squeeze(value: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let x = value.clamp(-1.0, 1.0);
    Some(x / 2.0 - x * x * x / 24.0)
}

/// One constant-valued knot of a Java-compatible cubic spline.
#[derive(Clone, Copy, Debug)]
pub struct SplineKnot {
    pub at: f32,
    pub value: f32,
    pub derivative: f32,
}

/// A finite, bounded constant-knot spline. Nested spline values are not supported.
#[derive(Clone, Debug)]
pub struct ConstantSpline {
    knots: Box<[SplineKnot]>,
}

impl ConstantSpline {
    pub fn new(knots: &[SplineKnot]) -> Option<Self> {
        if knots.is_empty()
            || knots.len() > 32
            || knots.iter().any(|k| {
                !(-1024.0..=1024.0).contains(&k.at)
                    || !(-64.0..=64.0).contains(&k.value)
                    || !(-64.0..=64.0).contains(&k.derivative)
            })
            || knots.windows(2).any(|p| p[0].at >= p[1].at)
        {
            return None;
        }
        Some(Self { knots: knots.into() })
    }

    pub fn sample(&self, x: f32) -> Option<f32> {
        if !(-1024.0..=1024.0).contains(&x) {
            return None;
        }
        let upper = self.knots.partition_point(|k| k.at <= x);
        let extrapolate = |k: SplineKnot| {
            if k.derivative == 0.0 {
                k.value
            } else {
                k.value + k.derivative * (x - k.at)
            }
        };
        if upper == 0 {
            return Some(extrapolate(self.knots[0]));
        }
        if upper == self.knots.len() {
            return Some(extrapolate(self.knots[upper - 1]));
        }
        let left = self.knots[upper - 1];
        let right = self.knots[upper];
        let width = right.at - left.at;
        let t = (x - left.at) / width;
        let dv = right.value - left.value;
        let p = left.derivative * width - dv;
        let q = -right.derivative * width + dv;
        let lerp = |a: f32, b: f32| a + t * (b - a);
        Some(lerp(left.value, right.value) + t * (1.0 - t) * lerp(p, q))
    }
}

/// A bounded Java density branch with inclusive lower and exclusive upper endpoint.
#[derive(Clone, Copy, Debug)]
pub struct RangeChoice {
    min_inclusive: f64,
    max_exclusive: f64,
}

impl RangeChoice {
    pub fn new(min_inclusive: f64, max_exclusive: f64) -> Option<Self> {
        const LIMIT: f64 = 1_000_000.0;
        if !(-LIMIT..=LIMIT).contains(&min_inclusive)
            || !(-LIMIT..=LIMIT).contains(&max_exclusive)
            || min_inclusive >= max_exclusive
        {
            return None;
        }
        Some(Self {
            min_inclusive,
            max_exclusive,
        })
    }

    /// Calls exactly the selected branch for a finite input; no fallback on failure.
    pub fn evaluate<T>(
        &self,
        input: f64,
        in_range: impl FnOnce() -> Option<T>,
        out_of_range: impl FnOnce() -> Option<T>,
    ) -> Option<T> {
        if !input.is_finite() {
            return None;
        }
        if input >= self.min_inclusive && input < self.max_exclusive {
            in_range()
        } else {
            out_of_range()
        }
    }
}

/// Dimensions of a bounded density cell, in blocks.
#[derive(Clone, Copy, Debug)]
pub struct DensityCellSize {
    horizontal: i32,
    vertical: i32,
}

impl DensityCellSize {
    pub fn new(horizontal: i32, vertical: i32) -> Option<Self> {
        if !matches!(horizontal, 4 | 8 | 12 | 16) || !matches!(vertical, 4 | 8 | 12 | 16) {
            return None;
        }
        Some(Self { horizontal, vertical })
    }

    /// The cell containing the block, including negative grid boundaries.
    pub fn cell_of(self, [x, y, z]: [i32; 3]) -> [i32; 3] {
        [
            x.div_euclid(self.horizontal),
            y.div_euclid(self.vertical),
            z.div_euclid(self.horizontal),
        ]
    }

    pub fn fractions(self, [x, y, z]: [i32; 3]) -> [f64; 3] {
        let fraction = |value: i32, width: i32| f64::from(value.rem_euclid(width)) / f64::from(width);
        [
            fraction(x, self.horizontal),
            fraction(y, self.vertical),
            fraction(z, self.horizontal),
        ]
    }
}

/// Cell corners in physical XYZ bit notation: 000,010,100,110,001,011,101,111.
#[derive(Clone, Copy, Debug)]
pub struct DensityCell {
    corners: [f64; 8],
}

impl DensityCell {
    pub fn new(corners: [f64; 8]) -> Option<Self> {
        corners
            .iter()
            .all(|v| (-1_000_000.0..=1_000_000.0).contains(v))
            .then_some(Self { corners })
    }

    pub fn sample(&self, fractions: [f64; 3]) -> Option<f64> {
        fractions
            .iter()
            .all(|f| (0.0..=1.0).contains(f))
            .then(|| self.interpolate(fractions))
    }

    /// The caller supplies the corners of the cell containing this block.
    pub fn sample_block(&self, size: DensityCellSize, block: [i32; 3]) -> f64 {
        self.interpolate(size.fractions(block))
    }

    fn interpolate(&self, [x, y, z]: [f64; 3]) -> f64 {
        let [a, b, c, d, e, f, g, h] = self.corners;
        let lerp = |t: f64, lo: f64, hi: f64| lo + t * (hi - lo);
        lerp(
            z,
            lerp(x, lerp(y, a, b), lerp(y, c, d)),
            lerp(x, lerp(y, e, f), lerp(y, g, h)),
        )
    }
}

/// Two nonoverlapping density slides: first the upper fade, then the lower fade.
#[derive(Clone, Copy, Debug)]
pub struct VerticalSlide {
    bottom_blend: YClampedGradient,
    top_blend: YClampedGradient,
    bottom_target: f64,
    top_target: f64,
}

impl VerticalSlide {
    /// Supports finite nonzero targets in -64..=64 and local height ranges.
    pub fn new(bottom: [i32; 2], top: [i32; 2], targets: [f64; 2]) -> Option<Self> {
        if bottom[1] > top[0] || !targets.iter().all(|v| *v != 0.0 && (-64.0..=64.0).contains(v)) {
            return None;
        }
        Some(Self {
            bottom_blend: YClampedGradient::new(bottom[0], bottom[1], 0.0, 1.0)?,
            top_blend: YClampedGradient::new(top[0], top[1], 1.0, 0.0)?,
            bottom_target: targets[0],
            top_target: targets[1],
        })
    }

    pub fn sample(&self, y: i32, source: f64) -> Option<f64> {
        if !(-1_000_000.0..=1_000_000.0).contains(&source) {
            return None;
        }
        let upper = self.top_target + self.top_blend.sample(y) * (source - self.top_target);
        Some(self.bottom_target + self.bottom_blend.sample(y) * (upper - self.bottom_target))
    }
}

/// A bounded Java shifted-noise node with a fixed Y input of zero.
#[derive(Clone, Copy, Debug)]
pub struct ShiftedNoise2d {
    xz_scale: f64,
}

impl ShiftedNoise2d {
    /// Supports finite scales from 0 to 4 inclusive.
    pub fn new(xz_scale: f64) -> Option<Self> {
        (0.0..=4.0).contains(&xz_scale).then_some(Self { xz_scale })
    }

    /// The caller evaluates both shifts at the original 3D position.
    pub fn sample(
        &self,
        noise: &crate::worldgen_octaves::NormalNoise,
        [x, z]: [i32; 2],
        [shift_x, shift_z]: [f64; 2],
    ) -> Option<f64> {
        const MAX_SHIFT: f64 = 1_000_000.0;
        if !(-MAX_SHIFT..=MAX_SHIFT).contains(&shift_x) || !(-MAX_SHIFT..=MAX_SHIFT).contains(&shift_z) {
            return None;
        }
        noise.sample(
            f64::from(x) * self.xz_scale + shift_x,
            0.0,
            f64::from(z) * self.xz_scale + shift_z,
        )
    }
}

/// Java 1.21.11 Nether final density with no Blender or structure contributions.
/// This scalar sampler has no chunk-generation, surface, or aquifer side effects.
pub struct LegacyNetherDensity {
    base: crate::worldgen_octaves::BlendedNoise,
    slide: VerticalSlide,
    size: DensityCellSize,
}

impl LegacyNetherDensity {
    pub fn from_seed(seed: i64) -> Option<Self> {
        Some(Self {
            base: crate::worldgen_octaves::BlendedNoise::legacy_nether_base(seed)?,
            slide: VerticalSlide::new([-8, 24], [104, 128], [2.5, 0.9375])?,
            size: DensityCellSize::new(4, 8)?,
        })
    }

    /// Samples only the official 128-block generation interval.
    pub fn sample(&self, block @ [_, y, _]: [i32; 3]) -> Option<f64> {
        if !(0..128).contains(&y) {
            return None;
        }
        let [x, y, z] = self.size.cell_of(block);
        let x = x.checked_mul(4)?;
        let y = y.checked_mul(8)?;
        let z = z.checked_mul(4)?;
        let x_edges = [x, x.checked_add(4)?];
        let y_edges = [y, y.checked_add(8)?];
        let z_edges = [z, z.checked_add(4)?];
        let mut corners = [0.0; 8];
        for (i, corner) in corners.iter_mut().enumerate() {
            let at = [x_edges[(i >> 1) & 1], y_edges[i & 1], z_edges[(i >> 2) & 1]];
            *corner = self.corner(at)?;
        }
        let interpolated = DensityCell::new(corners)?.sample_block(self.size, block);
        squeeze(0.64 * interpolated)
    }

    /// Default block before surfaces, carvers, and features in the bounded Nether model.
    pub fn base_material(&self, block: [i32; 3]) -> Option<morecore_data::BlockState> {
        nether_base_material(block[1], self.sample(block)?)
    }

    /// Fresh pre-surface column at Y=0..127. No world load, save, or placement.
    pub fn base_column(&self, x: i32, z: i32) -> Option<[morecore_data::BlockState; 128]> {
        let densities = self.column_densities(x, z, |at| self.corner(at))?;
        let mut blocks = [morecore_data::BlockState::AIR; 128];
        for (y, (block, density)) in blocks.iter_mut().zip(densities).enumerate() {
            *block = nether_base_material(y as i32, density)?;
        }
        Some(blocks)
    }

    fn corner(&self, [x, y, z]: [i32; 3]) -> Option<f64> {
        self.slide.sample(y, self.base.sample(x, y, z)?)
    }

    // An XZ column shares each horizontal plane between the two adjacent Y cells.
    // Keep only two planes at a time: 17 * 4 real samples instead of 128 * 8.
    fn column_densities(
        &self,
        x: i32,
        z: i32,
        mut corner: impl FnMut([i32; 3]) -> Option<f64>,
    ) -> Option<[f64; 128]> {
        let [cx, _, cz] = self.size.cell_of([x, 0, z]);
        let x0 = cx.checked_mul(4)?;
        let z0 = cz.checked_mul(4)?;
        let (x1, z1) = (x0.checked_add(4)?, z0.checked_add(4)?);
        let mut plane = |y| {
            Some([
                corner([x0, y, z0])?,
                corner([x1, y, z0])?,
                corner([x0, y, z1])?,
                corner([x1, y, z1])?,
            ])
        };
        let mut lower = plane(0)?;
        let mut out = [0.0; 128];
        for y0 in (0..128).step_by(8) {
            let layer = &mut out[y0..y0 + 8];
            let y0 = y0 as i32;
            let upper = plane(y0 + 8)?;
            let cell = DensityCell::new([
                lower[0], upper[0], lower[1], upper[1], lower[2], upper[2], lower[3], upper[3],
            ])?;
            for (dy, value) in layer.iter_mut().enumerate() {
                *value = squeeze(0.64 * cell.sample_block(self.size, [x, y0 + dy as i32, z]))?;
            }
            lower = upper;
        }
        Some(out)
    }

    /// A fresh 16×16×128 pre-surface slab in [Y][Z][X] order. No placement or storage.
    pub fn base_slab(&self, chunk: morecore_types::ChunkPos) -> Option<Vec<morecore_data::BlockState>> {
        use morecore_data::BlockState;
        let palette = [
            BlockState::default_of("netherrack")?,
            BlockState::parse("lava[level=0]")?,
            BlockState::AIR,
        ];
        self.slab_densities(chunk, |at| self.corner(at))?
            .into_iter()
            .enumerate()
            .map(|(i, d)| Some(palette[nether_base_code((i / 256) as i32, d)?]))
            .collect()
    }

    fn slab_densities(
        &self,
        chunk: morecore_types::ChunkPos,
        mut corner: impl FnMut([i32; 3]) -> Option<f64>,
    ) -> Option<Vec<f64>> {
        let x0 = chunk.x.checked_mul(16)?;
        let z0 = chunk.z.checked_mul(16)?;
        x0.checked_add(16)?;
        z0.checked_add(16)?;
        // Two shared 5-by-5 corner planes cover the whole slab, including both far edges.
        let mut plane = |y| {
            let mut plane = [0.0; 25];
            for (i, d) in plane.iter_mut().enumerate() {
                *d = corner([x0 + (i % 5 * 4) as i32, y, z0 + (i / 5 * 4) as i32])?;
            }
            Some(plane)
        };
        let mut lower = plane(0)?;
        let mut densities = vec![0.0; 16 * 16 * 128];
        for cy in 0..16 {
            let y0 = cy * 8;
            let upper = plane((y0 + 8) as i32)?;
            for cz in 0..4 {
                for cx in 0..4 {
                    let i = cz * 5 + cx;
                    let cell = DensityCell::new([
                        lower[i],
                        upper[i],
                        lower[i + 1],
                        upper[i + 1],
                        lower[i + 5],
                        upper[i + 5],
                        lower[i + 6],
                        upper[i + 6],
                    ])?;
                    for y in y0..y0 + 8 {
                        for z in cz * 4..cz * 4 + 4 {
                            for x in cx * 4..cx * 4 + 4 {
                                let v =
                                    cell.sample_block(self.size, [x0 + x as i32, y as i32, z0 + z as i32]);
                                densities[(y * 16 + z) * 16 + x] = squeeze(0.64 * v)?;
                            }
                        }
                    }
                }
            }
            lower = upper;
        }
        Some(densities)
    }
}

fn nether_base_code(y: i32, density: f64) -> Option<usize> {
    if !(0..128).contains(&y) || !density.is_finite() {
        return None;
    }
    Some(if density > 0.0 {
        0
    } else if y < 32 {
        1
    } else {
        2
    })
}

fn nether_base_material(y: i32, density: f64) -> Option<morecore_data::BlockState> {
    use morecore_data::BlockState;
    match nether_base_code(y, density)? {
        0 => BlockState::default_of("netherrack"),
        1 => BlockState::parse("lava[level=0]"),
        _ => Some(BlockState::AIR),
    }
}

/// The two Java 1.21.11 Nether bedrock rules only, not the remaining surface sequence.
#[derive(Clone, Copy, Debug)]
pub struct LegacyNetherBedrock {
    floor: i64,
    roof: i64,
}

impl LegacyNetherBedrock {
    pub fn from_seed(seed: i64) -> Self {
        use crate::worldgen_random::LegacyRandom;

        let root = LegacyRandom::from_seed(seed).next_u64() as i64;
        let named = |hash: i32| LegacyRandom::from_seed(root ^ i64::from(hash)).next_u64() as i64;
        // Java String.hashCode for the two namespaced surface-rule random factories.
        Self {
            floor: named(0x79bd_6ae6),
            roof: named(0x1476_f6ba),
        }
    }

    fn positional_float(seed: i64, [x, y, z]: [i32; 3]) -> f32 {
        use crate::worldgen_random::{LegacyRandom, positional_seed};
        LegacyRandom::from_seed(seed ^ positional_seed(x, y, z)).next_f32()
    }

    /// The raw rule ignores underlying material; `mask` enforces the default-block predicate.
    fn selects(&self, at @ [_, y, _]: [i32; 3]) -> bool {
        match y {
            0 | 127 => true,
            1..=4 => f64::from(Self::positional_float(self.floor, at)) < 1.0 - f64::from(y) / 5.0,
            123..=126 => f64::from(Self::positional_float(self.roof, at)) >= 1.0 - f64::from(y - 122) / 5.0,
            _ => false,
        }
    }

    /// Bedrock replacement decisions for a fresh Nether 16×16×128 pre-surface slab.
    /// Input and output use [Y][Z][X] order. Neither a loaded chunk nor storage is changed.
    pub fn mask(
        &self,
        chunk: morecore_types::ChunkPos,
        base: &[morecore_data::BlockState],
    ) -> Option<Vec<bool>> {
        let x0 = chunk.x.checked_mul(16)?;
        let z0 = chunk.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        if base.len() != 32768 || base.iter().any(|b| !b.is_valid()) {
            return None;
        }
        let default = morecore_data::BlockState::default_of("netherrack")?;
        Some(
            base.iter()
                .enumerate()
                .map(|(i, &b)| {
                    b == default
                        && self.selects([x0 + (i & 15) as i32, (i >> 8) as i32, z0 + ((i >> 4) & 15) as i32])
                })
                .collect(),
        )
    }
}

impl LegacyNetherBedrock {
    /// Apply the complete verified surface for a fully packed netherrack column
    /// in a supported, uniform biome. Basalt Deltas and Soul Sand Valley may
    /// alter material near the ceiling or floor and are deliberately rejected.
    pub fn classify_solid_column(
        &self,
        x: i32,
        z: i32,
        base: &[morecore_data::BlockState; 128],
        biome: NetherDrySurfaceBiome,
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;
        if !matches!(
            biome,
            NetherDrySurfaceBiome::Wastes | NetherDrySurfaceBiome::Forest(_)
        ) {
            return None;
        }
        let rock = BlockState::default_of("netherrack")?;
        let bedrock = BlockState::default_of("bedrock")?;
        if base.iter().any(|&b| b != rock) {
            return None;
        }
        Some(std::array::from_fn(|y| {
            if self.selects([x, y as i32, z]) {
                bedrock
            } else {
                rock
            }
        }))
    }
}

/// Verified legacy-named Nether surface signals; no full surface or biome pipeline.
pub struct LegacyNetherSurfaceSignals {
    factory: crate::worldgen_random::LegacyPositional,
    surface: crate::worldgen_octaves::NormalNoise,
    selector: crate::worldgen_octaves::NormalNoise,
    patch: crate::worldgen_octaves::NormalNoise,
    netherrack: crate::worldgen_octaves::NormalNoise,
    wart: crate::worldgen_octaves::NormalNoise,
    soul_sand_layer: crate::worldgen_octaves::NormalNoise,
    gravel_layer: crate::worldgen_octaves::NormalNoise,
}

/// Forest biomes with the shared Nether `ON_FLOOR` nylium and wart rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetherForestSurface {
    Crimson,
    Warped,
}

/// The Java Nether biomes admitted by the bounded dry-column surface adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetherDrySurfaceBiome {
    Forest(NetherForestSurface),
    Wastes,
    BasaltDeltas,
    SoulSandValley,
}

/// A diagnostic Nether chunk before the surface stage, using the seeded density
/// and unique climate selection. Lava is represented only as a raw block.
/// This has no surface, bedrock, light, structures or liquid ticks, and is not
/// suitable for writing to a playable world.
pub fn stage_base_nether_chunk(seed: i64, pos: morecore_types::ChunkPos) -> Option<crate::Chunk> {
    stage_nether_chunk_preview(seed, pos, false)
}

/// The diagnostic base snapshot with the verified floor and roof bedrock mask.
/// This is still not the complete Java surface and must not be served to players.
pub fn stage_bedrock_nether_chunk(seed: i64, pos: morecore_types::ChunkPos) -> Option<crate::Chunk> {
    stage_nether_chunk_preview(seed, pos, true)
}

/// Apply the native-matched Nether floor and roof bedrock mask to caller-owned
/// pre-surface terrain without regenerating the underlying noise. Accepts only
/// the seeded, unlit logical envelope, and replaces netherrack only. The caller
/// provides terrain provenance; no other surface rules or live writes run.
pub fn apply_owned_nether_bedrock(seed: i64, mut base: crate::Chunk) -> Option<crate::Chunk> {
    use morecore_data::BlockState;

    let x0 = base.pos().x.checked_mul(16)?;
    let z0 = base.pos().z.checked_mul(16)?;
    x0.checked_add(15)?;
    z0.checked_add(15)?;
    validate_seeded_unlit_nether_snapshot(seed, &base)?;
    let rock = BlockState::default_of("netherrack")?;
    let bedrock = BlockState::default_of("bedrock")?;
    let rule = LegacyNetherBedrock::from_seed(seed);
    for y in (0..5).chain(123..128) {
        for dz in 0..16 {
            for dx in 0..16 {
                let (x, z) = (x0 + dx, z0 + dz);
                if base.block(x, y, z) == rock && rule.selects([x, y, z]) {
                    base.set_block_deferred_light(x, y, z, bedrock)?;
                }
            }
        }
    }
    Some(base)
}

#[test]
fn owned_nether_bedrock_matches_seeded_preview_and_preserves_caller_material() {
    use morecore_data::BlockState;
    use morecore_types::ChunkPos;

    let pos = ChunkPos::new(0, -16);
    let base = stage_base_nether_chunk(0, pos).unwrap();
    let direct = stage_bedrock_nether_chunk(0, pos).unwrap();
    let owned = apply_owned_nether_bedrock(0, base.clone()).unwrap();
    let bedrock = BlockState::default_of("bedrock").unwrap();
    let mut floor = None;
    for y in 0..128 {
        for z in -256..-240 {
            for x in 0..16 {
                let expected = direct.block(x, y, z);
                assert_eq!(owned.block(x, y, z), expected);
                if y == 0 && expected == bedrock {
                    floor = Some((x, z));
                }
            }
        }
    }
    let (x, z) = floor.unwrap();
    let mut changed = base.clone();
    changed
        .set_block_deferred_light(x, 0, z, BlockState::AIR)
        .unwrap();
    assert_eq!(
        apply_owned_nether_bedrock(0, changed).unwrap().block(x, 0, z),
        BlockState::AIR
    );
    let mut wrong_biome = base;
    let wrong = ["nether_wastes", "basalt_deltas"]
        .map(|name| morecore_data::biome_by_name(name).unwrap())
        .into_iter()
        .find(|&biome| biome != wrong_biome.biome(12, 124, 12))
        .unwrap();
    wrong_biome.set_biome(12, 124, 12, wrong);
    assert!(apply_owned_nether_bedrock(0, wrong_biome).is_none());
}

/// Promote a prepared Nether surface or carved snapshot without regenerating
/// its blocks. Before copying any vertical biome column to the empty upper
/// sections, check it against the default seed's canonical quart biomes.
/// This refuses climate ties or an inconsistent donor palette; matching biomes
/// alone do not authenticate the snapshot's terrain or generation stage.
pub fn expand_seeded_nether_envelope(seed: i64, chunk: crate::Chunk) -> Option<crate::Chunk> {
    validate_seeded_unlit_nether_snapshot(seed, &chunk)?;
    chunk.into_unlit_nether_envelope()
}

/// Validate the complete logical biome palette and unlit geometry without
/// consuming or modifying the donor. This is not a terrain provenance check.
pub fn validate_seeded_unlit_nether_snapshot(seed: i64, chunk: &crate::Chunk) -> Option<()> {
    use crate::worldgen_climate::{LegacyNetherClimate, nether_biome};
    use morecore_data::biome_by_name;
    use morecore_types::Dimension;

    let dim = Dimension::Nether;
    if chunk.dimension() != dim
        || chunk.min_y() != dim.min_y()
        || chunk.height() != dim.logical_height()
        || chunk.block_light().iter().any(|layer| !layer.is_dark())
    {
        return None;
    }
    let pos = chunk.pos();
    let x = pos.x.checked_mul(4)?;
    let z = pos.z.checked_mul(4)?;
    x.checked_add(3)?;
    z.checked_add(3)?;
    let climate = LegacyNetherClimate::from_seed(seed)?;
    for dz in 0..4 {
        for dx in 0..4 {
            // The native legacy Nether climate ignores quart Y.
            let expected = biome_by_name(nether_biome(climate.sample([x + dx, 0, z + dz])?)?)?;
            for y in (0..dim.logical_height() as i32).step_by(4) {
                if chunk.biome(dx * 4, y, dz * 4) != expected {
                    return None;
                }
            }
        }
    }
    Some(())
}

fn stage_nether_chunk_preview(
    seed: i64,
    pos: morecore_types::ChunkPos,
    bedrock: bool,
) -> Option<crate::Chunk> {
    use crate::worldgen_climate::{LegacyNetherClimate, nether_biome};
    use morecore_data::biome_by_name;

    let x = pos.x.checked_mul(4)?;
    let z = pos.z.checked_mul(4)?;
    x.checked_add(3)?;
    z.checked_add(3)?;
    let climate = LegacyNetherClimate::from_seed(seed)?;
    let mut biomes = [0; 512];
    for (i, dst) in biomes.iter_mut().enumerate() {
        let q = [x + (i & 3) as i32, (i >> 4) as i32, z + ((i >> 2) & 3) as i32];
        *dst = biome_by_name(nether_biome(climate.sample(q)?)?)?;
    }
    let mut base = LegacyNetherDensity::from_seed(seed)?.base_slab(pos)?;
    if bedrock {
        let mask = LegacyNetherBedrock::from_seed(seed).mask(pos, &base)?;
        let bedrock = morecore_data::BlockState::default_of("bedrock")?;
        for (block, replace) in base.iter_mut().zip(mask) {
            if replace {
                *block = bedrock;
            }
        }
    }
    assemble_base_nether_chunk(pos, &base, &biomes)
}

fn assemble_base_nether_chunk(
    pos: morecore_types::ChunkPos,
    blocks: &[morecore_data::BlockState],
    biomes: &[u16; 512],
) -> Option<crate::Chunk> {
    use morecore_data::{BlockState, biome_by_name};
    use morecore_types::Dimension;

    if blocks.len() != 32_768 {
        return None;
    }
    let mut chunk = crate::Chunk::new_in_dimension(
        pos,
        0,
        128,
        biome_by_name("minecraft:nether_wastes")?,
        Dimension::Nether,
    );
    for (i, &state) in blocks.iter().enumerate() {
        if state != BlockState::AIR {
            chunk.set_block_deferred_light(
                (i & 15) as i32,
                (i >> 8) as i32,
                ((i >> 4) & 15) as i32,
                state,
            )?;
        }
    }
    for (i, &biome) in biomes.iter().enumerate() {
        chunk.set_biome(
            ((i & 3) * 4) as i32,
            ((i >> 4) * 4) as i32,
            (((i >> 2) & 3) * 4) as i32,
            biome,
        );
    }
    chunk.compact();
    Some(chunk)
}

/// Counts supported and unsupported input geometry for one natural base chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetherSurfaceCoverage {
    pub air: u16,
    pub dry: u16,
    pub lava_platform: u16,
    pub fully_solid: u16,
    pub lava_floor: u16,
    pub natural_wastes: u16,
    pub unsupported: u16,
    /// One conservative primary reason per unsupported column.
    pub unsupported_lava: u16,
    pub unsupported_edge: u16,
    pub unsupported_biome: u16,
    pub unsupported_dry_shape: u16,
}

/// Reusable offline interpolation inputs tied to one world seed.
pub struct SeededDryNether {
    bedrock: LegacyNetherBedrock,
    seed: i64,
    surface: LegacyNetherSurfaceSignals,
    climate: crate::worldgen_climate::LegacyNetherClimate,
    zoom_seed: i64,
}

impl SeededDryNether {
    pub fn from_seed(seed: i64) -> Option<Self> {
        Some(Self {
            bedrock: LegacyNetherBedrock::from_seed(seed),
            seed,
            surface: LegacyNetherSurfaceSignals::from_seed(seed)?,
            climate: crate::worldgen_climate::LegacyNetherClimate::from_seed(seed)?,
            zoom_seed: biome_zoom_seed(seed),
        })
    }

    /// One verified shape for a caller-attested uniform Nether Wastes column:
    /// netherrack from Y0 through a top in Y12–30, then source lava through Y31,
    /// then air. The bottom mask and surface both use the same world seed.
    pub fn classify_wastes_lava_floor(
        &self,
        x: i32,
        z: i32,
        base: &[morecore_data::BlockState; 128],
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack")?;
        let lava = BlockState::parse("lava[level=0]")?;
        let bedrock = BlockState::default_of("bedrock")?;
        let first = base[..32].iter().position(|&b| b == lava)?;
        if !(13..32).contains(&first)
            || base[..first].iter().any(|&b| b != rock)
            || base[first..32].iter().any(|&b| b != lava)
            || base[32..].iter().any(|&b| b != BlockState::AIR)
        {
            return None;
        }
        let (depth, _) = self.surface.sample(x, z)?;
        let top = first as i32 - 1;
        if depth > top - 5 {
            // The putative surface would touch the low bedrock band; do not
            // combine phases whose interaction is outside the verified geometry.
            return None;
        }
        let mut output = *base;
        output[5..first].copy_from_slice(&self.surface.wastes_run(x, z, 5, top, &base[5..first])?);
        for (y, block) in output[..5].iter_mut().enumerate() {
            if self.bedrock.selects([x, y as i32, z]) {
                *block = bedrock;
            }
        }
        Some(output)
    }

    /// The verified Wastes floor/lava run plus a continuous netherrack roof.
    /// Requires an air gap above the source lava. The caller attests uniform
    /// Wastes and a known roof band; no liquid ticks or structures are scheduled.
    pub fn classify_wastes_lava_with_roof(
        &self,
        x: i32,
        z: i32,
        base: &[morecore_data::BlockState; 128],
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;

        let rock = BlockState::default_of("netherrack")?;
        let bedrock = BlockState::default_of("bedrock")?;
        let roof = (32..128).find(|&y| base[y] != BlockState::AIR)?;
        if !(36..=122).contains(&roof) || base[roof..].iter().any(|&b| b != rock) {
            return None;
        }
        let mut lower = *base;
        lower[roof..].fill(BlockState::AIR);
        let mut output = self.classify_wastes_lava_floor(x, z, &lower)?;
        output[roof..].copy_from_slice(&base[roof..]);
        for (i, state) in output[123..].iter_mut().enumerate() {
            if self.bedrock.selects([x, (i + 123) as i32, z]) {
                *state = bedrock;
            }
        }
        Some(output)
    }

    /// Classify a canonical base-noise column when the caller has independently
    /// resolved the whole column to Nether Wastes. The result is a static surface,
    /// not a playable chunk: no structures, scheduled ticks or lighting.
    pub fn classify_wastes_natural_column(
        &self,
        x: i32,
        z: i32,
        base: &[morecore_data::BlockState; 128],
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;

        let rock = BlockState::default_of("netherrack")?;
        let bedrock = BlockState::default_of("bedrock")?;
        let lava = BlockState::parse("lava[level=0]")?;
        let souls = BlockState::default_of("soul_sand")?;
        let gravel = BlockState::default_of("gravel")?;
        if base
            .iter()
            .any(|&b| b != rock && b != lava && b != BlockState::AIR)
        {
            return None;
        }
        let (depth, _) = self.surface.sample(x, z)?;
        let (soul_layer, gravel_layer) = self.surface.wastes_noises(x, z)?;
        let mut output = *base;
        let mut down = 0;
        for y in (0..128).rev() {
            if base[y] == BlockState::AIR {
                down = 0;
                continue;
            }
            if base[y] == lava {
                continue;
            }
            down += 1;
            let in_band = (30..35).contains(&(y as i32 + down));
            output[y] = if self.bedrock.selects([x, y as i32, z]) {
                bedrock
            } else if down == 1 && y < 32 && depth <= 0 {
                lava
            } else if down <= depth + 1 && soul_layer >= -0.012 {
                if depth > 0 && in_band { souls } else { rock }
            } else if down == 1 && y >= 31 && in_band && gravel_layer >= -0.012 {
                gravel
            } else {
                rock
            };
        }
        Some(output)
    }

    /// Classify a canonical base-noise column independently attested as a
    /// uniform Crimson or Warped Forest. The bedrock mask is applied first;
    /// capped stone changes only at an exposed run top. No live light/ticks.
    pub fn classify_forest_natural_column(
        &self,
        forest: NetherForestSurface,
        x: i32,
        z: i32,
        base: &[morecore_data::BlockState; 128],
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack")?;
        let bedrock = BlockState::default_of("bedrock")?;
        let lava = BlockState::parse("lava[level=0]")?;
        if base
            .iter()
            .any(|&b| b != rock && b != lava && b != BlockState::AIR)
        {
            return None;
        }
        let (depth, _) = self.surface.sample(x, z)?;
        let (netherrack, wart) = self.surface.forest_noises(x, z)?;
        let mut output = *base;
        let mut down = 0;
        for y in (0..128).rev() {
            if base[y] == BlockState::AIR {
                down = 0;
                continue;
            }
            if base[y] == lava {
                continue;
            }
            down += 1;
            if self.bedrock.selects([x, y as i32, z]) {
                output[y] = bedrock;
            } else if down == 1 {
                output[y] = forest_floor_choice(forest, y as i32, depth, netherrack, wart)?;
            }
        }
        Some(output)
    }

    /// Classify baseline noise in a caller-attested uniform Basalt Deltas
    /// or Soul Sand Valley column. No features, lighting or fluid simulation.
    pub fn classify_deltas_or_soul_natural_column(
        &self,
        biome: NetherDrySurfaceBiome,
        x: i32,
        z: i32,
        base: &[morecore_data::BlockState; 128],
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;
        let basalt_biome = match biome {
            NetherDrySurfaceBiome::BasaltDeltas => true,
            NetherDrySurfaceBiome::SoulSandValley => false,
            _ => return None,
        };
        let rock = BlockState::default_of("netherrack")?;
        let bedrock = BlockState::default_of("bedrock")?;
        let lava = BlockState::parse("lava[level=0]")?;
        let basalt = BlockState::parse("basalt[axis=y]")?;
        let (depth, selector) = self.surface.sample(x, z)?;
        let patch = self.surface.patch(x, z)?;
        let floor_material = BlockState::default_of(match (basalt_biome, selector >= 0.0) {
            (true, true) => "basalt",
            (true, false) => "blackstone",
            (false, true) => "soul_sand",
            (false, false) => "soul_soil",
        })?;
        let gravel = BlockState::default_of("gravel")?;
        let mut output = *base;
        let mut ceiling_depth = [0; 128];
        let mut up = 0;
        for (i, &state) in base.iter().enumerate() {
            if state == rock {
                up += 1;
            } else if state == lava || state == BlockState::AIR {
                up = 0;
            } else {
                return None;
            }
            ceiling_depth[i] = up;
        }
        let mut down = 0;
        for y in (0..128).rev() {
            if base[y] == BlockState::AIR {
                down = 0;
                continue;
            }
            if base[y] == lava {
                continue;
            }
            down += 1;
            let ceiling = ceiling_depth[y] <= depth + 1;
            let floor = down <= depth + 1;
            output[y] = if self.bedrock.selects([x, y as i32, z]) {
                bedrock
            } else if y >= 123 {
                rock
            } else if !ceiling && floor && (30..35).contains(&(y as i32 + down)) && patch >= -0.012 {
                gravel
            } else if ceiling && basalt_biome {
                basalt
            } else if ceiling || floor {
                floor_material
            } else if down == 1 && y < 32 && depth <= 0 {
                lava
            } else {
                rock
            };
        }
        Some(output)
    }

    /// Compute an offline native surface for the five Nether biomes, with
    /// exact biome zoom and a bounded quart margin. Climate ties fail closed.
    /// No server, light, structures, features or fluid ticks are started.
    pub fn stage_mixed_supported_surface(&self, pos: morecore_types::ChunkPos) -> Option<crate::Chunk> {
        use morecore_data::{BlockState, biome_by_name};

        let x0 = pos.x.checked_mul(16)?;
        let z0 = pos.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        let (qx, qz) = ((x0 >> 2) - 1, (z0 >> 2) - 1);
        let mut labels = [[NetherDrySurfaceBiome::Wastes; 6]; 6];
        let mut ids = [[0; 6]; 6];
        for (z, row) in labels.iter_mut().enumerate() {
            for (x, slot) in row.iter_mut().enumerate() {
                *slot = self.biome_at([qx + x as i32, 0, qz + z as i32])?;
                ids[z][x] = biome_by_name(match *slot {
                    NetherDrySurfaceBiome::Wastes => "minecraft:nether_wastes",
                    NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson) => "minecraft:crimson_forest",
                    NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped) => "minecraft:warped_forest",
                    NetherDrySurfaceBiome::BasaltDeltas => "minecraft:basalt_deltas",
                    NetherDrySurfaceBiome::SoulSandValley => "minecraft:soul_sand_valley",
                })?;
            }
        }
        let base = LegacyNetherDensity::from_seed(self.seed)?.base_slab(pos)?;
        let mut blocks = base.clone();
        let rock = BlockState::default_of("netherrack")?;
        let bedrock = BlockState::default_of("bedrock")?;
        let lava = BlockState::parse("lava[level=0]")?;
        let souls = BlockState::default_of("soul_sand")?;
        let gravel = BlockState::default_of("gravel")?;
        let basalt = BlockState::parse("basalt[axis=y]")?;
        let blackstone = BlockState::default_of("blackstone")?;
        let soul_soil = BlockState::default_of("soul_soil")?;
        for z in 0..16 {
            for x in 0..16 {
                let col = |y: usize| y * 256 + z * 16 + x;
                let absolute_x = x0 + x as i32;
                let absolute_z = z0 + z as i32;
                let (depth, selector) = self.surface.sample(absolute_x, absolute_z)?;
                let (soul_layer, gravel_layer) = self.surface.wastes_noises(absolute_x, absolute_z)?;
                let (netherrack, wart) = self.surface.forest_noises(absolute_x, absolute_z)?;
                let patch = self.surface.patch(absolute_x, absolute_z)?;
                let mut ceiling_depth = [0; 128];
                let mut up = 0;
                for (y, entry) in ceiling_depth.iter_mut().enumerate() {
                    up = if base[col(y)] == rock { up + 1 } else { 0 };
                    *entry = up;
                }
                let mut down = 0;
                for y in (0..128).rev() {
                    let i = col(y);
                    if base[i] == BlockState::AIR {
                        down = 0;
                        continue;
                    }
                    if base[i] == lava {
                        continue;
                    }
                    if base[i] != rock {
                        return None;
                    }
                    down += 1;
                    if self.bedrock.selects([absolute_x, y as i32, absolute_z]) {
                        blocks[i] = bedrock;
                        continue;
                    }
                    let in_band = (30..35).contains(&(y as i32 + down));
                    let [bx, _, bz] = nearest_biome_quart(self.zoom_seed, [absolute_x, y as i32, absolute_z]);
                    let uz = usize::try_from(bz.checked_sub(qz)?).ok()?;
                    let ux = usize::try_from(bx.checked_sub(qx)?).ok()?;
                    let biome = *labels.get(uz)?.get(ux)?;
                    blocks[i] = match biome {
                        NetherDrySurfaceBiome::Wastes => {
                            if down == 1 && y < 32 && depth <= 0 {
                                lava
                            } else if down <= depth + 1 && soul_layer >= -0.012 {
                                if depth > 0 && in_band { souls } else { rock }
                            } else if down == 1 && y >= 31 && in_band && gravel_layer >= -0.012 {
                                gravel
                            } else {
                                rock
                            }
                        }
                        NetherDrySurfaceBiome::Forest(forest) if down == 1 => {
                            forest_floor_choice(forest, y as i32, depth, netherrack, wart)?
                        }
                        NetherDrySurfaceBiome::Forest(_) => rock,
                        NetherDrySurfaceBiome::BasaltDeltas | NetherDrySurfaceBiome::SoulSandValley => {
                            let delta = biome == NetherDrySurfaceBiome::BasaltDeltas;
                            let ceiling = ceiling_depth[y] <= depth + 1;
                            let floor = down <= depth + 1;
                            if y >= 123 {
                                rock
                            } else if !ceiling && floor && in_band && patch >= -0.012 {
                                gravel
                            } else if delta && ceiling {
                                basalt
                            } else if ceiling || floor {
                                match (delta, selector >= 0.0) {
                                    (true, true) => basalt,
                                    (true, false) => blackstone,
                                    (false, true) => souls,
                                    (false, false) => soul_soil,
                                }
                            } else if down == 1 && y < 32 && depth <= 0 {
                                lava
                            } else {
                                rock
                            }
                        }
                    };
                }
            }
        }
        let palette = std::array::from_fn(|i| ids[1 + ((i >> 2) & 3)][1 + (i & 3)]);
        assemble_base_nether_chunk(pos, &blocks, &palette)
    }

    /// Build a complete offline surface snapshot only when the inner quart
    /// palette and its one-cell zoom margin are uniformly Nether Wastes.
    /// The legacy Nether climate ignores Y. This stage never writes a world,
    /// does not generate structures or light, and is not server terrain.
    pub fn stage_uniform_wastes_surface(&self, pos: morecore_types::ChunkPos) -> Option<crate::Chunk> {
        self.stage_uniform_surface(pos, NetherDrySurfaceBiome::Wastes)
    }

    /// The same offline snapshot for an attested naturally uniform forest.
    pub fn stage_uniform_forest_surface(
        &self,
        pos: morecore_types::ChunkPos,
        forest: NetherForestSurface,
    ) -> Option<crate::Chunk> {
        self.stage_uniform_surface(pos, NetherDrySurfaceBiome::Forest(forest))
    }

    /// Select only one of the naturally uniform biomes with a verified surface
    /// adapter. Mixed or unsupported biome palettes are still refused.
    pub fn stage_supported_uniform_surface(
        &self,
        pos: morecore_types::ChunkPos,
    ) -> Option<(NetherDrySurfaceBiome, crate::Chunk)> {
        let q = [pos.x.checked_mul(4)?, 0, pos.z.checked_mul(4)?];
        let kind = self.biome_at(q)?;
        if !matches!(
            kind,
            NetherDrySurfaceBiome::Wastes | NetherDrySurfaceBiome::Forest(_)
        ) {
            return None;
        }
        Some((kind, self.stage_uniform_surface(pos, kind)?))
    }

    fn stage_uniform_surface(
        &self,
        pos: morecore_types::ChunkPos,
        expected: NetherDrySurfaceBiome,
    ) -> Option<crate::Chunk> {
        use morecore_data::{BlockState, biome_by_name};
        let x0 = pos.x.checked_mul(16)?;
        let z0 = pos.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        for qz in (z0 >> 2) - 1..=(z0 >> 2) + 4 {
            for qx in (x0 >> 2) - 1..=(x0 >> 2) + 4 {
                if self.biome_at([qx, 0, qz]) != Some(expected) {
                    return None;
                }
            }
        }
        let base = LegacyNetherDensity::from_seed(self.seed)?.base_slab(pos)?;
        let mut blocks = base.clone();
        for z in 0..16 {
            for x in 0..16 {
                let col = |y: usize| y * 256 + z * 16 + x;
                let input: [BlockState; 128] = std::array::from_fn(|y| base[col(y)]);
                let surface = match expected {
                    NetherDrySurfaceBiome::Wastes => {
                        self.classify_wastes_natural_column(x0 + x as i32, z0 + z as i32, &input)?
                    }
                    NetherDrySurfaceBiome::Forest(forest) => {
                        self.classify_forest_natural_column(forest, x0 + x as i32, z0 + z as i32, &input)?
                    }
                    _ => return None,
                };
                for (y, output) in surface.into_iter().enumerate() {
                    blocks[col(y)] = output;
                }
            }
        }
        let name = match expected {
            NetherDrySurfaceBiome::Wastes => "minecraft:nether_wastes",
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson) => "minecraft:crimson_forest",
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped) => "minecraft:warped_forest",
            _ => return None,
        };
        assemble_base_nether_chunk(pos, &blocks, &[biome_by_name(name)?; 512])
    }

    /// Reuse the attested terrain and climate to locate the next unsupported
    /// cases. This builds no playable chunk, and reports counts, not block edits.
    pub fn coverage(&self, pos: morecore_types::ChunkPos) -> Option<NetherSurfaceCoverage> {
        use morecore_data::BlockState;
        use std::collections::BTreeMap;

        let x0 = pos.x.checked_mul(16)?;
        let z0 = pos.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        let base = LegacyNetherDensity::from_seed(self.seed)?.base_slab(pos)?;
        let lava = BlockState::parse("lava[level=0]")?;
        let mut counts = NetherSurfaceCoverage::default();
        let mut cache = BTreeMap::new();
        for z in 0..16 {
            for x in 0..16 {
                let col: [BlockState; 128] = std::array::from_fn(|y| base[y * 256 + z * 16 + x]);
                let Some(first) = col.iter().position(|&b| b != BlockState::AIR) else {
                    counts.air += 1;
                    continue;
                };
                let absolute_x = x0 + x as i32;
                let absolute_z = z0 + z as i32;
                let labels = std::array::from_fn(|y| {
                    if col[y] == BlockState::AIR {
                        return None;
                    }
                    let q = nearest_biome_quart(self.zoom_seed, [absolute_x, y as i32, absolute_z]);
                    *cache.entry(q).or_insert_with(|| self.biome_at(q))
                });
                if col
                    .iter()
                    .zip(labels.iter())
                    .all(|(&b, &biome)| b == BlockState::AIR || biome == Some(NetherDrySurfaceBiome::Wastes))
                    && self
                        .classify_wastes_natural_column(absolute_x, absolute_z, &col)
                        .is_some()
                {
                    counts.natural_wastes += 1;
                    continue;
                }
                if let Some(biome) = labels[0] {
                    if labels.iter().all(|&b| b == Some(biome))
                        && self
                            .bedrock
                            .classify_solid_column(absolute_x, absolute_z, &col, biome)
                            .is_some()
                    {
                        counts.fully_solid += 1;
                        continue;
                    }
                }
                if col.contains(&lava) {
                    if first == 0
                        && labels[..32]
                            .iter()
                            .all(|&b| b == Some(NetherDrySurfaceBiome::Wastes))
                        && self
                            .classify_wastes_lava_floor(absolute_x, absolute_z, &col)
                            .is_some()
                    {
                        counts.lava_floor += 1;
                        continue;
                    }
                    let end = col.iter().rposition(|&b| b != BlockState::AIR)?;
                    let first_lava = col.iter().position(|&b| b == lava)?;
                    if first == 18
                        && labels[first..=end]
                            .iter()
                            .all(|&b| b == Some(NetherDrySurfaceBiome::Wastes))
                        && self
                            .surface
                            .wastes_lava_platform(
                                absolute_x,
                                absolute_z,
                                first_lava as i32 - 1,
                                end as i32,
                                &col[first..=end],
                            )
                            .is_some()
                    {
                        counts.lava_platform += 1;
                    } else {
                        counts.unsupported += 1;
                        counts.unsupported_lava += 1;
                    }
                } else if self
                    .surface
                    .classify_dry_column(absolute_x, absolute_z, &col, &labels)
                    .is_some()
                {
                    counts.dry += 1;
                } else {
                    counts.unsupported += 1;
                    if first < 5 || col[122..].iter().any(|&b| b != BlockState::AIR) {
                        counts.unsupported_edge += 1;
                    } else if (first..128).any(|at| {
                        col[at] != BlockState::AIR
                            && (labels[at].is_none()
                                || at > 0 && col[at - 1] != BlockState::AIR && labels[at - 1] != labels[at])
                    }) {
                        counts.unsupported_biome += 1;
                    } else {
                        counts.unsupported_dry_shape += 1;
                    }
                }
            }
        }
        Some(counts)
    }

    /// Build the supported dry snapshot for externally supplied pre-surface blocks.
    /// Ambiguous biome ties, invalid coordinates and unsupported materials fail closed.
    /// There is no world, disk, chunk neighbor, or player involved in this API.
    pub fn classify(
        &self,
        pos: morecore_types::ChunkPos,
        base: &[morecore_data::BlockState],
    ) -> Option<crate::Chunk> {
        self.surface
            .classify_dry_chunk_with_biomes(pos, base, self.zoom_seed, |quart| self.biome_at(quart))
    }

    fn biome_at(&self, quart: [i32; 3]) -> Option<NetherDrySurfaceBiome> {
        use crate::worldgen_climate::nether_biome;
        Some(match nether_biome(self.climate.sample(quart)?)? {
            "minecraft:nether_wastes" => NetherDrySurfaceBiome::Wastes,
            "minecraft:soul_sand_valley" => NetherDrySurfaceBiome::SoulSandValley,
            "minecraft:crimson_forest" => NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson),
            "minecraft:warped_forest" => NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped),
            "minecraft:basalt_deltas" => NetherDrySurfaceBiome::BasaltDeltas,
            _ => return None,
        })
    }
}

impl LegacyNetherSurfaceSignals {
    pub fn from_seed(seed: i64) -> Option<Self> {
        use crate::worldgen_octaves::NormalNoise;
        use crate::worldgen_random::{LegacyPositional, LegacyRandom};

        let factory = LegacyPositional::fork(&mut LegacyRandom::from_seed(seed));
        const LAYER_WEIGHTS: [f64; 9] = [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.013333333333333334];
        Some(Self {
            factory,
            surface: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:surface"),
                -6,
                &[1.0; 3],
            )?,
            selector: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:nether_state_selector"),
                -4,
                &[1.0],
            )?,
            patch: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:patch"),
                -5,
                &[1.0, 0.0, 0.0, 0.0, 0.0, 0.013333333333333334],
            )?,
            netherrack: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:netherrack"),
                -3,
                &[1.0, 0.0, 0.0, 0.35],
            )?,
            wart: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:nether_wart"),
                -3,
                &[1.0, 0.0, 0.0, 0.9],
            )?,
            soul_sand_layer: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:soul_sand_layer"),
                -8,
                &LAYER_WEIGHTS,
            )?,
            gravel_layer: NormalNoise::legacy_surface_noise(
                &mut factory.named("minecraft:gravel_layer"),
                -8,
                &LAYER_WEIGHTS,
            )?,
        })
    }

    /// The official integer surface depth and raw Nether state-selector at this column.
    pub fn sample(&self, x: i32, z: i32) -> Option<(i32, f64)> {
        let surface = self.surface.sample(f64::from(x), 0.0, f64::from(z))?;
        let selector = self.selector.sample(f64::from(x), 0.0, f64::from(z))?;
        let random = self.factory.at(x, 0, z).next_f64();
        Some(((surface * 2.75 + 3.0 + random * 0.25) as i32, selector))
    }

    /// Raw named PATCH sampled by the Nether surface rules; not a biome or floor decision.
    pub fn patch(&self, x: i32, z: i32) -> Option<f64> {
        self.patch.sample(f64::from(x), 0.0, f64::from(z))
    }

    fn forest_noises(&self, x: i32, z: i32) -> Option<(f64, f64)> {
        let (x, z) = (f64::from(x), f64::from(z));
        Some((self.netherrack.sample(x, 0.0, z)?, self.wart.sample(x, 0.0, z)?))
    }

    /// The top block of a known dry, exposed run in one of the Nether forests.
    /// The caller establishes the fixed biome and the air boundary; this is not a full
    /// surface pass. Excludes the bedrock bands, preserves a supported foreign solid, and
    /// handles the earlier lava-hole rule before nylium or wart.
    pub fn forest_floor(
        &self,
        biome: NetherForestSurface,
        [x, y, z]: [i32; 3],
        top: morecore_data::BlockState,
    ) -> Option<morecore_data::BlockState> {
        use morecore_data::BlockState;
        if !(5..122).contains(&y) {
            return None;
        }
        let default = BlockState::default_of("netherrack")?;
        if top != default {
            return (top == BlockState::default_of("blackstone")?).then_some(top);
        }
        let depth = self.sample(x, z)?.0;
        let (netherrack, wart) = self.forest_noises(x, z)?;
        forest_floor_choice(biome, y, depth, netherrack, wart)
    }

    fn wastes_noises(&self, x: i32, z: i32) -> Option<(f64, f64)> {
        let (x, z) = (f64::from(x), f64::from(z));
        Some((
            self.soul_sand_layer.sample(x, 0.0, z)?,
            self.gravel_layer.sample(x, 0.0, z)?,
        ))
    }

    /// The floor surface of one independently known dry, contiguous run in the Nether Wastes.
    /// Input is bottom-to-top and excludes the bedrock bands. No region or storage is changed.
    pub fn wastes_run(
        &self,
        x: i32,
        z: i32,
        bottom: i32,
        top: i32,
        base: &[morecore_data::BlockState],
    ) -> Option<Vec<morecore_data::BlockState>> {
        use morecore_data::BlockState;
        if bottom < 5 || top >= 122 || bottom > top || base.len() != (top - bottom + 1) as usize {
            return None;
        }
        let default = BlockState::default_of("netherrack")?;
        let blackstone = BlockState::default_of("blackstone")?;
        if base.iter().any(|&block| block != default && block != blackstone) {
            return None;
        }
        let soul_sand = BlockState::default_of("soul_sand")?;
        let gravel = BlockState::default_of("gravel")?;
        let lava = BlockState::parse("lava[level=0]")?;
        let depth = self.sample(x, z)?.0;
        let (soul_layer, gravel_layer) = self.wastes_noises(x, z)?;
        let in_layer_band = (30..35).contains(&(top + 1));
        Some(
            base.iter()
                .enumerate()
                .map(|(i, &block)| {
                    if block != default {
                        return block;
                    }
                    let y = bottom + i as i32;
                    let surface_depth = top + 1 - y;
                    if surface_depth == 1 && y < 32 && depth <= 0 {
                        lava
                    } else if surface_depth <= depth + 1 && soul_layer >= -0.012 {
                        if depth > 0 && in_layer_band {
                            soul_sand
                        } else {
                            default
                        }
                    } else if surface_depth == 1 && y >= 31 && in_layer_band && gravel_layer >= -0.012 {
                        gravel
                    } else {
                        default
                    }
                })
                .collect(),
        )
    }

    /// One verified Nether Wastes run: netherrack from Y18 to Y27–31,
    /// immediately under a contiguous layer of source lava ending by Y33.
    /// This is a local surface classification, not liquid spreading.
    pub fn wastes_lava_platform(
        &self,
        x: i32,
        z: i32,
        rock_top: i32,
        lava_top: i32,
        input: &[morecore_data::BlockState],
    ) -> Option<Vec<morecore_data::BlockState>> {
        use morecore_data::BlockState;

        if !(27..=31).contains(&rock_top)
            || !(rock_top + 1..=33).contains(&lava_top)
            || input.len() != (lava_top - 17) as usize
        {
            return None;
        }
        let rock = BlockState::default_of("netherrack")?;
        let lava = BlockState::parse("lava[level=0]")?;
        let (floor, fluid) = input.split_at((rock_top - 17) as usize);
        if floor.iter().any(|&b| b != rock) || fluid.iter().any(|&b| b != lava) {
            return None;
        }
        let mut output = self.wastes_run(x, z, 18, rock_top, floor)?;
        output.extend_from_slice(fluid);
        Some(output)
    }

    /// Build an offline snapshot with an explicitly uniform Nether Wastes biome.
    /// Each column must be all air or the verified Y18 rock/lava platform.
    /// Unsupported data anywhere abandons the whole snapshot without mutation.
    pub fn classify_wastes_lava_snapshot(
        &self,
        pos: morecore_types::ChunkPos,
        base: &[morecore_data::BlockState],
    ) -> Option<crate::Chunk> {
        use morecore_data::{BlockState, biome_by_name};

        if base.len() != 32_768 {
            return None;
        }
        let x0 = pos.x.checked_mul(16)?;
        let z0 = pos.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        let lava = BlockState::parse("lava[level=0]")?;
        let mut blocks = base.to_vec();
        for z in 0..16 {
            for x in 0..16 {
                let col = |y: usize| y * 256 + z * 16 + x;
                let Some(first) = (0..128).find(|&y| base[col(y)] != BlockState::AIR) else {
                    continue;
                };
                if first != 18 {
                    return None;
                }
                let last = (18..128).rfind(|&y| base[col(y)] != BlockState::AIR)?;
                let first_lava = (18..=last).find(|&y| base[col(y)] == lava)?;
                let states: Vec<_> = (18..=last).map(|y| base[col(y)]).collect();
                for (i, state) in self
                    .wastes_lava_platform(
                        x0 + x as i32,
                        z0 + z as i32,
                        (first_lava as i32) - 1,
                        last as i32,
                        &states,
                    )?
                    .into_iter()
                    .enumerate()
                {
                    blocks[col(i + 18)] = state;
                }
            }
        }
        let biomes = [biome_by_name("minecraft:nether_wastes")?; 512];
        assemble_base_nether_chunk(pos, &blocks, &biomes)
    }

    /// One in-memory dry Y0–127 column at an already resolved horizontal position.
    ///
    /// The caller supplies the resolved biome at each solid block, after biome zoom.
    /// Supports dry constant-biome netherrack runs separated by air. Forests and
    /// wastes also accept blackstone; basalt-delta runs accept soul soil, only
    /// between the supported lower and upper surface bands.
    /// Refuses a whole input if any solid run changes biome, has no known biome,
    /// contains fluid or another material, or enters a bedrock band. Not a chunk generator.
    pub fn classify_dry_column(
        &self,
        x: i32,
        z: i32,
        input: &[morecore_data::BlockState; 128],
        biomes: &[Option<NetherDrySurfaceBiome>; 128],
    ) -> Option<[morecore_data::BlockState; 128]> {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack")?;
        let blackstone = BlockState::default_of("blackstone")?;
        let soul_soil = BlockState::default_of("soul_soil")?;
        let mut output = *input;
        let mut start = 0;
        while start < input.len() {
            if input[start] == BlockState::AIR {
                start += 1;
                continue;
            }
            let end = (start + 1..input.len())
                .find(|&at| input[at] == BlockState::AIR)
                .unwrap_or(input.len());
            let biome = biomes[start]?;
            let foreign = if biome == NetherDrySurfaceBiome::BasaltDeltas {
                soul_soil
            } else {
                blackstone
            };
            if start < 5
                || end > 122
                || input[start..end].iter().any(|&b| b != rock && b != foreign)
                || biomes[start..end].iter().any(|&b| b != Some(biome))
            {
                return None;
            }
            match biome {
                NetherDrySurfaceBiome::Forest(forest) => {
                    let top = end - 1;
                    output[top] = self.forest_floor(forest, [x, top as i32, z], input[top])?;
                }
                NetherDrySurfaceBiome::SoulSandValley => {
                    if start != 12 {
                        return None;
                    }
                    output[start..end].copy_from_slice(&self.soul_valley_platform(
                        x,
                        z,
                        (end - 1) as i32,
                        &input[start..end],
                    )?);
                }
                NetherDrySurfaceBiome::BasaltDeltas => {
                    output[start..end].copy_from_slice(&self.basalt_deltas_run(
                        x,
                        z,
                        start as i32,
                        (end - 1) as i32,
                        &input[start..end],
                    )?);
                }
                NetherDrySurfaceBiome::Wastes => {
                    output[start..end].copy_from_slice(&self.wastes_run(
                        x,
                        z,
                        start as i32,
                        (end - 1) as i32,
                        &input[start..end],
                    )?);
                }
            }
            start = end;
        }
        Some(output)
    }

    /// Reproduce the verified dry Soul Sand Valley platform only: a netherrack
    /// run starting at Y12, with top at Y28–35 and air immediately above and below.
    /// This does not cover flooded or naturally mixed-biome terrain.
    pub fn soul_valley_platform(
        &self,
        x: i32,
        z: i32,
        top: i32,
        base: &[morecore_data::BlockState],
    ) -> Option<Vec<morecore_data::BlockState>> {
        use morecore_data::BlockState;

        if !(28..=35).contains(&top) || base.len() != (top - 11) as usize {
            return None;
        }
        let rock = BlockState::default_of("netherrack")?;
        if base.iter().any(|&block| block != rock) {
            return None;
        }
        let (depth, selector) = self.sample(x, z)?;
        let patch = self.patch(x, z)?;
        let soul = BlockState::default_of(if selector >= 0.0 { "soul_sand" } else { "soul_soil" })?;
        let gravel = BlockState::default_of("gravel")?;
        Some(
            (12..=top)
                .map(|y| {
                    let ceiling = y - 11 <= depth + 1;
                    let floor = top + 1 - y <= depth + 1;
                    if !ceiling && floor && (30..35).contains(&(top + 1)) && patch >= -0.012 {
                        gravel
                    } else if ceiling || floor {
                        soul
                    } else {
                        rock
                    }
                })
                .collect(),
        )
    }

    /// Classify a fresh, unlit Nether snapshot offline. This is not a world generator.
    ///
    /// Block inputs are Y,Z,X ordered (32,768 blocks), the raw biome palette is Y,Z,X
    /// quart ordered (512 cells), and resolved labels use block positions. The caller must
    /// supply biome zoom results separately from the raw palette. Returns no chunk if a
    /// column is unsupported; input buffers are not modified. No light, liquid ticks, or
    /// generation stages are scheduled, so this snapshot is not ready to serve to clients.
    pub fn classify_dry_chunk(
        &self,
        pos: morecore_types::ChunkPos,
        base: &[morecore_data::BlockState],
        resolved: &[Option<NetherDrySurfaceBiome>],
        quart_biomes: &[NetherDrySurfaceBiome; 512],
    ) -> Option<crate::Chunk> {
        use morecore_data::{BlockState, biome_by_name};

        if base.len() != 32768 || resolved.len() != base.len() {
            return None;
        }
        let x0 = pos.x.checked_mul(16)?;
        let z0 = pos.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        let (wastes, crimson, warped, basalt, soul_valley) = (
            biome_by_name("minecraft:nether_wastes")?,
            biome_by_name("minecraft:crimson_forest")?,
            biome_by_name("minecraft:warped_forest")?,
            biome_by_name("minecraft:basalt_deltas")?,
            biome_by_name("minecraft:soul_sand_valley")?,
        );
        let palette_ids = quart_biomes.map(|b| match b {
            NetherDrySurfaceBiome::Wastes => wastes,
            NetherDrySurfaceBiome::BasaltDeltas => basalt,
            NetherDrySurfaceBiome::SoulSandValley => soul_valley,
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson) => crimson,
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped) => warped,
        });
        let mut staged = Vec::with_capacity(256);
        for z in 0..16 {
            for x in 0..16 {
                let read = |y: usize| y * 256 + z * 16 + x;
                let input = std::array::from_fn(|y| base[read(y)]);
                let labels = std::array::from_fn(|y| resolved[read(y)]);
                staged.push(self.classify_dry_column(x0 + x as i32, z0 + z as i32, &input, &labels)?);
            }
        }
        let mut chunk =
            crate::Chunk::new_in_dimension(pos, 0, 128, wastes, morecore_types::Dimension::Nether);
        for (i, states) in staged.into_iter().enumerate() {
            for (y, b) in states.into_iter().enumerate() {
                if b != BlockState::AIR {
                    chunk.set_block_deferred_light((i & 15) as i32, y as i32, (i >> 4) as i32, b)?;
                }
            }
        }
        for (i, id) in palette_ids.into_iter().enumerate() {
            chunk.set_biome(
                ((i & 3) * 4) as i32,
                ((i >> 4) * 4) as i32,
                (((i >> 2) & 3) * 4) as i32,
                id,
            );
        }
        chunk.compact();
        Some(chunk)
    }

    /// Build the same offline snapshot using caller-provided absolute quart biomes.
    ///
    /// The sampler is called once per required quart, including any neighbors reached
    /// by biome zoom. A missing palette cell or a biome needed by a solid rejects the
    /// entire chunk. Air blocks do not require zoom samples. The sampler must be in-memory;
    /// this adapter never opens other chunks itself or starts live generation.
    pub fn classify_dry_chunk_with_biomes(
        &self,
        pos: morecore_types::ChunkPos,
        base: &[morecore_data::BlockState],
        zoom_seed: i64,
        mut biome_at: impl FnMut([i32; 3]) -> Option<NetherDrySurfaceBiome>,
    ) -> Option<crate::Chunk> {
        use morecore_data::BlockState;
        use std::collections::{BTreeMap, btree_map::Entry};

        if base.len() != 32_768 {
            return None;
        }
        let x0 = pos.x.checked_mul(16)?;
        let z0 = pos.z.checked_mul(16)?;
        x0.checked_add(15)?;
        z0.checked_add(15)?;
        let mut cache = BTreeMap::new();
        let mut lookup = |quart| match cache.entry(quart) {
            Entry::Occupied(entry) => Some(*entry.get()),
            Entry::Vacant(entry) => Some(*entry.insert(biome_at(quart)?)),
        };
        let mut palette = [NetherDrySurfaceBiome::Wastes; 512];
        for (i, dst) in palette.iter_mut().enumerate() {
            *dst = lookup([
                (x0 >> 2) + (i & 3) as i32,
                (i >> 4) as i32,
                (z0 >> 2) + ((i >> 2) & 3) as i32,
            ])?;
        }
        let mut resolved = vec![None; base.len()];
        for (i, &block) in base.iter().enumerate() {
            if block != BlockState::AIR {
                let quart = nearest_biome_quart(
                    zoom_seed,
                    [x0 + (i & 15) as i32, (i >> 8) as i32, z0 + ((i >> 4) & 15) as i32],
                );
                resolved[i] = Some(lookup(quart)?);
            }
        }
        self.classify_dry_chunk(pos, base, &resolved, &palette)
    }

    /// A known dry, contiguous stone run in Basalt Deltas, above the gravel band and
    /// below the upper blanket rule. The caller must supply independently verified bounds.
    /// Applies the ceiling rule before the floor rule, as in the official sequence.
    pub fn basalt_deltas_run(
        &self,
        x: i32,
        z: i32,
        bottom: i32,
        top: i32,
        base: &[morecore_data::BlockState],
    ) -> Option<Vec<morecore_data::BlockState>> {
        use morecore_data::BlockState;
        if bottom < 36 || top >= 122 || bottom > top || base.len() != (top - bottom + 1) as usize {
            return None;
        }
        let default = BlockState::default_of("netherrack")?;
        let basalt = BlockState::parse("basalt[axis=y]")?;
        let blackstone = BlockState::default_of("blackstone")?;
        let foreign_solid = BlockState::default_of("soul_soil")?;
        if base.iter().any(|&b| b != default && b != foreign_solid) {
            return None;
        }
        let (depth, selector) = self.sample(x, z)?;
        Some(
            base.iter()
                .enumerate()
                .map(|(i, &b)| {
                    if b != default {
                        b
                    } else if (i as i32) < depth + 1 {
                        basalt
                    } else if (base.len() - i) as i32 <= depth + 1 {
                        if selector >= 0.0 { basalt } else { blackstone }
                    } else {
                        b
                    }
                })
                .collect(),
        )
    }
}

fn forest_floor_choice(
    biome: NetherForestSurface,
    y: i32,
    depth: i32,
    netherrack: f64,
    wart: f64,
) -> Option<morecore_data::BlockState> {
    use morecore_data::BlockState;
    if y < 32 && depth <= 0 {
        return BlockState::parse("lava[level=0]");
    }
    BlockState::default_of(if y < 31 || netherrack >= 0.54 {
        "netherrack"
    } else {
        match (biome, wart >= 1.17) {
            (NetherForestSurface::Crimson, true) => "nether_wart_block",
            (NetherForestSurface::Warped, true) => "warped_wart_block",
            (NetherForestSurface::Crimson, false) => "crimson_nylium",
            (NetherForestSurface::Warped, false) => "warped_nylium",
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Geometry is intentionally limited to the fixture's single solid run and fixed biome.
    fn soul_gravel_fixture_kind(y: i32, column_top: i32, depth: i32, selector: f64, patch: f64) -> u8 {
        if y < 12 || y > column_top {
            return 0;
        }
        let ceiling = y - 11 <= depth + 1;
        let floor = column_top + 1 - y <= depth + 1;
        if !ceiling && floor && (30..35).contains(&(column_top + 1)) && patch >= -0.012 {
            5
        } else if ceiling || floor {
            if selector >= 0.0 { 2 } else { 3 }
        } else {
            1
        }
    }

    const NETHER_BIOME_KEYS: [&str; 5] = [
        "minecraft:nether_wastes",
        "minecraft:soul_sand_valley",
        "minecraft:crimson_forest",
        "minecraft:warped_forest",
        "minecraft:basalt_deltas",
    ];

    fn base_chunk_with_unique_nether_biomes(
        seed: i64,
        pos: morecore_types::ChunkPos,
    ) -> Option<(crate::Chunk, u64)> {
        staged_nether_test_chunk(seed, pos, false)
    }

    fn staged_nether_test_chunk(
        seed: i64,
        pos: morecore_types::ChunkPos,
        bedrock_only: bool,
    ) -> Option<(crate::Chunk, u64)> {
        use crate::worldgen_climate::{LegacyNetherClimate, nether_biome};
        use morecore_data::{BlockState, biome_by_name};

        let x0 = pos.x.checked_mul(4)?;
        let z0 = pos.z.checked_mul(4)?;
        x0.checked_add(3)?;
        z0.checked_add(3)?;
        let climate = LegacyNetherClimate::from_seed(seed)?;
        let mut biomes = [0_u16; 512];
        let mut digest = 0xcbf2_9ce4_8422_2325_u64;
        for (i, id) in biomes.iter_mut().enumerate() {
            let at = [x0 + (i & 3) as i32, (i >> 4) as i32, z0 + ((i >> 2) & 3) as i32];
            let target = climate.sample(at)?;
            // Reject every ambiguous climate before allocating or changing a Chunk.
            *id = biome_by_name(nether_biome(target)?)?;
            let [temperature, humidity, continentalness, erosion, depth, weirdness] = target.quantized();
            if [continentalness, erosion, depth, weirdness] != [0; 4] {
                return None;
            }
            for word in [temperature, humidity] {
                digest = (digest ^ (i64::from(word) as u64)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        let mut terrain = LegacyNetherDensity::from_seed(seed)?.base_slab(pos)?;
        if bedrock_only {
            let mask = LegacyNetherBedrock::from_seed(seed).mask(pos, &terrain)?;
            let bedrock = BlockState::default_of("bedrock")?;
            for (b, replace) in terrain.iter_mut().zip(mask) {
                if replace {
                    *b = bedrock;
                }
            }
        }
        Some((assemble_base_nether_chunk(pos, &terrain, &biomes)?, digest))
    }

    #[test]
    fn java_bedrock_only_changes_the_expected_cells_in_seeded_mixed_biomes() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::ChunkPos;

        let fixture = include_str!("../../../tools/datagen/worldgen-nether-mixed-bedrock-1.21.11.txt");
        assert_eq!(fixture.lines().count(), 3);
        for row in fixture.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-mixed-bedrock"));
            let seed = cells.next().unwrap().parse().unwrap();
            let pos = ChunkPos::new(
                cells.next().unwrap().parse().unwrap(),
                cells.next().unwrap().parse().unwrap(),
            );
            let refs: [u64; 5] =
                std::array::from_fn(|_| u64::from_str_radix(cells.next().unwrap(), 16).unwrap());
            let floor = cells.next().unwrap().parse::<usize>().unwrap();
            let roof = cells.next().unwrap().parse::<usize>().unwrap();
            let other = cells.next().unwrap().parse::<usize>().unwrap();
            assert!(other > 0);
            assert!(cells.next().is_none());

            let (chunk, climate_hash) = base_chunk_with_unique_nether_biomes(seed, pos).unwrap();
            assert_eq!(climate_hash, refs[1]);
            let ids = NETHER_BIOME_KEYS.map(|key| biome_by_name(key).unwrap());
            let hash_word = |h: u64, code: u64| (h ^ code).wrapping_mul(0x0000_0100_0000_01b3);
            let hash_biomes = |c: &crate::Chunk| {
                (0..512).fold(0xcbf2_9ce4_8422_2325, |h, i| {
                    let biome = c.sections()[i >> 6].biomes().get(i % 64);
                    hash_word(h, ids.iter().position(|&id| id == biome).unwrap() as u64)
                })
            };
            assert_eq!(hash_biomes(&chunk), refs[2]);

            let at = |i: usize| [(i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32];
            let base: Vec<_> = (0..32768)
                .map(|i| {
                    let [x, y, z] = at(i);
                    chunk.block(x, y, z)
                })
                .collect();
            let codes = [
                BlockState::default_of("netherrack").unwrap(),
                BlockState::parse("lava[level=0]").unwrap(),
                BlockState::AIR,
                BlockState::default_of("bedrock").unwrap(),
            ];
            let hash_blocks = |b: &[BlockState]| {
                b.iter().fold(0xcbf2_9ce4_8422_2325, |h, &s| {
                    hash_word(h, codes.iter().position(|&p| p == s).unwrap() as u64)
                })
            };
            let api = stage_base_nether_chunk(seed, pos).unwrap();
            assert_eq!(hash_biomes(&api), refs[2]);
            for (i, &state) in base.iter().enumerate() {
                let [x, y, z] = at(i);
                assert_eq!(api.block(x, y, z), state);
            }
            assert_eq!(hash_blocks(&base), refs[0]);

            let mask = LegacyNetherBedrock::from_seed(seed).mask(pos, &base).unwrap();
            assert_eq!(mask[..5 * 256].iter().filter(|&&b| b).count(), floor);
            assert_eq!(mask[123 * 256..].iter().filter(|&&b| b).count(), roof);
            assert!(!mask[5 * 256..123 * 256].contains(&true));
            let mask_hash = mask
                .iter()
                .fold(0xcbf2_9ce4_8422_2325, |h, &b| hash_word(h, u64::from(b)));
            assert_eq!(mask_hash, refs[3]);
            let (after_chunk, after_climate) = staged_nether_test_chunk(seed, pos, true).unwrap();
            let api_bedrock = stage_bedrock_nether_chunk(seed, pos).unwrap();
            assert_eq!(hash_biomes(&api_bedrock), refs[2]);
            for i in 0..32768 {
                let [x, y, z] = at(i);
                assert_eq!(api_bedrock.block(x, y, z), after_chunk.block(x, y, z));
            }
            assert_eq!(after_climate, refs[1]);
            let after: Vec<_> = base
                .iter()
                .enumerate()
                .map(|(i, &old)| {
                    let [x, y, z] = at(i);
                    let block = after_chunk.block(x, y, z);
                    assert_eq!(block, if mask[i] { codes[3] } else { old });
                    block
                })
                .collect();
            assert_eq!(hash_blocks(&after), refs[4]);
            assert_eq!(hash_biomes(&after_chunk), refs[2]);
        }
        for (seed, x, z) in [(0, -12, 4), (-1, -11, -2), (-123456789012345, 4, 9)] {
            assert!(staged_nether_test_chunk(seed, ChunkPos::new(x, z), true).is_none());
        }
    }

    #[test]
    fn java_fresh_seeded_nether_blocks_and_biomes_together() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::ChunkPos;

        let biome_ids = NETHER_BIOME_KEYS.map(|key| biome_by_name(key).unwrap());
        let block_ids = [
            BlockState::default_of("netherrack").unwrap(),
            BlockState::parse("lava[level=0]").unwrap(),
            BlockState::AIR,
        ];
        let rows = include_str!("../../../tools/datagen/worldgen-nether-base-biomes-1.21.11.txt");
        assert_eq!(rows.lines().count(), 3);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-base-biomes"));
            let seed = cells.next().unwrap().parse().unwrap();
            let x = cells.next().unwrap().parse().unwrap();
            let z = cells.next().unwrap().parse().unwrap();
            let expected: [u64; 3] =
                std::array::from_fn(|_| u64::from_str_radix(cells.next().unwrap(), 16).unwrap());
            let expected_blocks: [usize; 3] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let expected_biomes: [usize; 5] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            assert!(cells.next().is_none());
            let (chunk, climate_hash) =
                base_chunk_with_unique_nether_biomes(seed, ChunkPos::new(x, z)).unwrap();
            let mut block_hash = 0xcbf2_9ce4_8422_2325_u64;
            let mut biome_hash = block_hash;
            let mut blocks = [0; 3];
            let mut biomes = [0; 5];
            for i in 0_usize..32768 {
                let b = chunk.block((i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32);
                let label = block_ids.iter().position(|&id| id == b).unwrap();
                blocks[label] += 1;
                block_hash = (block_hash ^ label as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
            for i in 0..512 {
                let section = &chunk.sections()[i >> 6];
                let label = biome_ids
                    .iter()
                    .position(|&id| id == section.biomes().get(i % 64))
                    .unwrap();
                biomes[label] += 1;
                biome_hash = (biome_hash ^ label as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
            assert_eq!([block_hash, climate_hash, biome_hash], expected, "{row}");
            assert_eq!((blocks, biomes), (expected_blocks, expected_biomes), "{row}");
        }
    }

    #[test]
    fn seeded_nether_biome_ties_never_make_a_partial_chunk() {
        use crate::worldgen_climate::{LegacyNetherClimate, nether_biome};
        use morecore_types::ChunkPos;

        for (seed, x, z, qx, qz, expected) in [
            (0, -12, 4, -46, 18, [-553, -2500]),
            (-1, -11, -2, -42, -6, [928, -2500]),
            (-123456789012345, 4, 9, 17, 37, [-2832, 3932]),
        ] {
            let climate = LegacyNetherClimate::from_seed(seed).unwrap();
            for y in [0, 31] {
                let target = climate.sample([qx, y, qz]).unwrap();
                assert_eq!(&target.quantized()[..2], &expected);
                assert_eq!(nether_biome(target), None);
            }
            assert!(base_chunk_with_unique_nether_biomes(seed, ChunkPos::new(x, z)).is_none());
        }
        assert!(base_chunk_with_unique_nether_biomes(0, ChunkPos::new(i32::MAX, 0)).is_none());
    }

    #[test]
    fn java_basalt_deltas_surface_restarts_at_each_dry_run() {
        use morecore_data::BlockState;

        let labels = [
            BlockState::AIR,
            BlockState::default_of("netherrack").unwrap(),
            BlockState::parse("basalt[axis=y]").unwrap(),
            BlockState::default_of("blackstone").unwrap(),
            BlockState::default_of("soul_soil").unwrap(),
        ];
        let windows = [(45, 55), (58, 60), (64, 84)];
        let rows = include_str!("../../../tools/datagen/worldgen-nether-basalt-runs-1.21.11.txt");
        assert_eq!(rows.lines().count(), 6);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("basalt-runs"));
            let seed = cells.next().unwrap().parse().unwrap();
            let basalt = match cells.next().unwrap() {
                "deltas" => true,
                "wastes" => false,
                _ => panic!("{row}"),
            };
            let totals: [usize; 3] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let surface = LegacyNetherSurfaceSignals::from_seed(seed).unwrap();
            let mut slab = vec![labels[0]; 42 * 256];
            for i in 0..256 {
                let x = -48 + (i % 16) as i32;
                let z = 48 + (i / 16) as i32;
                for (lo, hi) in windows {
                    let mut base = vec![labels[1]; (hi - lo + 1) as usize];
                    if i == 0 && hi == 55 {
                        base[(hi - lo) as usize] = labels[4];
                    }
                    let result = if basalt {
                        surface.basalt_deltas_run(x, z, lo, hi, &base).unwrap()
                    } else {
                        base
                    };
                    for (dy, b) in result.into_iter().enumerate() {
                        slab[((lo - 44) as usize + dy) * 256 + i] = b;
                    }
                }
            }
            if basalt && seed == -1 {
                let i = 7 + 9 * 16;
                let kind = |y| slab[((y - 44) as usize) * 256 + i];
                for y in 58..=60 {
                    assert_eq!(kind(y), labels[2]);
                }
                assert_eq!(kind(50), labels[1]);
                assert_eq!(kind(55), labels[3]);
                assert_eq!(kind(56), labels[0]);
                assert_eq!(kind(68), labels[2]);
                assert_eq!(kind(80), labels[3]);
            }
            let mut counts = [0; 5];
            let mut digest = 0xcbf2_9ce4_8422_2325_u64;
            for b in slab {
                let i = labels.iter().position(|&s| s == b).unwrap();
                counts[i] += 1;
                digest = (digest ^ i as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
            assert_eq!(&counts[1..4], &totals, "{row}");
            assert_eq!(digest, expected, "{row}");
        }
        let surface = LegacyNetherSurfaceSignals::from_seed(1).unwrap();
        assert_eq!(
            surface.basalt_deltas_run(0, 0, 45, 46, &[labels[1], labels[0]]),
            None
        );
        assert_eq!(surface.basalt_deltas_run(0, 0, 35, 35, &[labels[1]]), None);
        assert_eq!(surface.basalt_deltas_run(0, 0, 122, 122, &[labels[1]]), None);
    }

    #[test]
    fn java_soul_valley_gravel_band_respects_floor_depth_and_patch_threshold() {
        let cases = include_str!("../../../tools/datagen/worldgen-nether-soul-gravel-points-1.21.11.txt");
        assert_eq!(cases.lines().count(), 6);
        let signals = LegacyNetherSurfaceSignals::from_seed(-1).unwrap();
        for row in cases.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("gravel-point"));
            let x = cells.next().unwrap().parse().unwrap();
            let top = cells.next().unwrap().parse().unwrap();
            let z = cells.next().unwrap().parse().unwrap();
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            let material = cells.next().unwrap().parse::<u8>().unwrap();
            assert!(cells.next().is_none());
            let (depth, selector) = signals.sample(x, z).unwrap();
            let patch = signals.patch(x, z).unwrap();
            assert_eq!(depth, 4);
            assert_eq!(patch.to_bits(), expected, "{row}");
            assert_eq!(
                soul_gravel_fixture_kind(top, top, depth, selector, patch),
                material,
                "{row}"
            );
            assert_eq!(soul_gravel_fixture_kind(top - 5, top, depth, selector, patch), 1);
            assert_ne!(soul_gravel_fixture_kind(12, top, depth, selector, patch), 5);
        }

        let rows = include_str!("../../../tools/datagen/worldgen-nether-soul-gravel-platform-1.21.11.txt");
        assert_eq!(rows.lines().count(), 3);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("gravel-platform"));
            let seed = cells.next().unwrap().parse().unwrap();
            let totals: [usize; 4] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            let by_top: [usize; 8] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            assert!(cells.next().is_none());
            let surface = LegacyNetherSurfaceSignals::from_seed(seed).unwrap();
            let mut columns = [(0, 0.0, 0.0); 256];
            for (i, column) in columns.iter_mut().enumerate() {
                let x = -48 + (i % 16) as i32;
                let z = 48 + (i / 16) as i32;
                let (d, s) = surface.sample(x, z).unwrap();
                *column = (d, s, surface.patch(x, z).unwrap());
            }
            let mut counts = [0; 4];
            let mut gravel = [0; 8];
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for y in 11..=36 {
                for (i, &(d, s, p)) in columns.iter().enumerate() {
                    let top = 28 + (i % 8) as i32;
                    let kind = if y == 29 && i == 1 {
                        4
                    } else {
                        soul_gravel_fixture_kind(y, top, d, s, p)
                    };
                    match kind {
                        1..=3 => counts[usize::from(kind) - 1] += 1,
                        5 => {
                            counts[3] += 1;
                            gravel[i % 8] += 1;
                        }
                        _ => {}
                    }
                    hash = (hash ^ u64::from(kind)).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            assert_eq!((counts, gravel, hash), (totals, by_top, expected), "{row}");
        }
    }

    fn mixed_dry_biome(zoom_seed: i64, pos: [i32; 3]) -> usize {
        let [a, b, c] = nearest_biome_quart(zoom_seed, pos);
        (a + c + i32::from(b >= 5)).rem_euclid(3) as usize
    }

    #[test]
    fn java_biome_zoom_seed_matches_public_api_vectors() {
        let vectors = include_str!("../../../tools/datagen/worldgen-biome-zoom-seed-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 7);
        for row in vectors.lines() {
            let (seed, hash) = row.split_once(' ').unwrap();
            assert_eq!(
                biome_zoom_seed(seed.parse().unwrap()),
                u64::from_str_radix(hash, 16).unwrap() as i64
            );
        }
    }

    #[test]
    fn biome_zoom_only_uses_the_eight_candidate_quarts_even_at_signed_boundaries() {
        for seed in [i64::MIN, 0, i64::MAX] {
            for pos in [[i32::MIN, 0, i32::MAX], [-16, -1, 15], [16, 127, -16]] {
                let origin = pos.map(|v| v.wrapping_sub(2) >> 2);
                for (q, base) in nearest_biome_quart(seed, pos).into_iter().zip(origin) {
                    assert!(q == base || q == base + 1);
                }
            }
        }
    }

    #[test]
    fn java_mixed_dry_nether_columns_match_the_offline_adapter() {
        use morecore_data::BlockState;

        let biome_kind = [
            NetherDrySurfaceBiome::Wastes,
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson),
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped),
        ];
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let states = [
            BlockState::AIR,
            rock,
            BlockState::default_of("soul_sand").unwrap(),
            BlockState::default_of("gravel").unwrap(),
            lava,
            BlockState::default_of("crimson_nylium").unwrap(),
            BlockState::default_of("warped_nylium").unwrap(),
            BlockState::default_of("nether_wart_block").unwrap(),
            BlockState::default_of("warped_wart_block").unwrap(),
        ];
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-mixed-dry-1.21.11.txt");
        let mut measured = 0;
        let extend = |hash: u64, index| (hash ^ index as u64).wrapping_mul(0x0000_0100_0000_01b3);
        for line in vectors.lines() {
            let f: Vec<_> = line.split_whitespace().collect();
            assert_eq!(f.len(), 18);
            let signals = LegacyNetherSurfaceSignals::from_seed(f[0].parse().unwrap()).unwrap();
            let x0 = 16 * f[1].parse::<i32>().unwrap();
            let z0 = 16 * f[2].parse::<i32>().unwrap();
            let bits = |word| u64::from_str_radix(word, 16).unwrap();
            let zoom = bits(f[3]) as i64;
            let (mut biome_hash, mut material_hash) = (0xcbf2_9ce4_8422_2325, 0xcbf2_9ce4_8422_2325);
            let mut counts = [0; 12];
            for dz in 0..16 {
                for dx in 0..16 {
                    let (x, z) = (x0 + dx, z0 + dz);
                    let top = (28 + dx % 7) as usize;
                    let biome: [usize; 128] =
                        std::array::from_fn(|y| mixed_dry_biome(zoom, [x, y as i32, z]));
                    let stable = |range: std::ops::RangeInclusive<usize>| {
                        biome[range.clone()].iter().all(|&b| b == biome[*range.start()])
                    };
                    let accepted = stable(12..=18) && stable(24..=top);
                    let mut input = [BlockState::AIR; 128];
                    input[12..=18].fill(rock);
                    input[24..=top].fill(rock);
                    let found =
                        signals.classify_dry_column(x, z, &input, &biome.map(|b| Some(biome_kind[b])));
                    assert_eq!(found.is_some(), accepted);
                    let output = found.unwrap_or([BlockState::AIR; 128]);
                    counts[0] += usize::from(accepted);
                    counts[1] += usize::from(accepted && biome[12] != biome[24]);
                    for (&b, &block) in biome[11..=35].iter().zip(&output[11..=35]) {
                        biome_hash = extend(biome_hash, b);
                        let material = states.iter().position(|&s| s == block).unwrap();
                        material_hash = extend(material_hash, material);
                        if material != 0 {
                            counts[2 + b] += 1;
                        }
                        if material >= 2 {
                            counts[3 + material] += 1;
                        }
                        measured += 1;
                    }
                }
            }
            assert_eq!((biome_hash, material_hash), (bits(f[4]), bits(f[5])), "{line}");
            assert_eq!(
                counts.as_slice(),
                f[6..].iter().map(|n| n.parse().unwrap()).collect::<Vec<usize>>()
            );
        }
        assert_eq!(measured, 32_000);
    }

    #[test]
    fn java_mixed_dry_nether_chunks_match_materials_palette_and_incremental_heightmaps() {
        use crate::HeightmapKind;
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::ChunkPos;

        let biome_kind = [
            NetherDrySurfaceBiome::Wastes,
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson),
            NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped),
        ];
        let biome_id = [
            "minecraft:nether_wastes",
            "minecraft:crimson_forest",
            "minecraft:warped_forest",
        ]
        .map(|name| biome_by_name(name).unwrap());
        let states = [
            BlockState::AIR,
            BlockState::default_of("netherrack").unwrap(),
            BlockState::default_of("soul_sand").unwrap(),
            BlockState::default_of("gravel").unwrap(),
            BlockState::parse("lava[level=0]").unwrap(),
            BlockState::default_of("crimson_nylium").unwrap(),
            BlockState::default_of("warped_nylium").unwrap(),
            BlockState::default_of("nether_wart_block").unwrap(),
            BlockState::default_of("warped_wart_block").unwrap(),
        ];
        let kinds = [
            HeightmapKind::WorldSurface,
            HeightmapKind::OceanFloor,
            HeightmapKind::MotionBlocking,
        ];
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-mixed-dry-chunk-1.21.11.txt");
        let extend = |hash: u64, index| (hash ^ index as u64).wrapping_mul(0x0000_0100_0000_01b3);
        assert_eq!(vectors.lines().count(), 5);
        for line in vectors.lines() {
            let f: Vec<_> = line.split_whitespace().collect();
            assert_eq!(f.len(), 15);
            let seed = f[0].parse().unwrap();
            let signals = LegacyNetherSurfaceSignals::from_seed(seed).unwrap();
            let pos = ChunkPos::new(f[1].parse().unwrap(), f[2].parse().unwrap());
            let bits = |word| u64::from_str_radix(word, 16).unwrap();
            let zoom = biome_zoom_seed(seed);
            let (mut h_blocks, mut h_heights, mut h_quarts) = (
                0xcbf2_9ce4_8422_2325,
                0xcbf2_9ce4_8422_2325,
                0xcbf2_9ce4_8422_2325,
            );
            let raw = std::array::from_fn(|i| {
                let (qx, qy, qz) = (
                    pos.x * 4 + (i & 3) as i32,
                    (i >> 4) as i32,
                    pos.z * 4 + ((i >> 2) & 3) as i32,
                );
                biome_kind[(qx + qz + i32::from(qy >= 5)).rem_euclid(3) as usize]
            });
            let mut base = vec![BlockState::AIR; 32768];
            let mut resolved = vec![None; 32768];
            let mut rejected = None;
            for z in 0..16 {
                for x in 0..16 {
                    let top = 28 + x % 7;
                    let biome = |y: usize| {
                        biome_kind
                            [mixed_dry_biome(zoom, [pos.x * 16 + x as i32, y as i32, pos.z * 16 + z as i32])]
                    };
                    let cells = (12..=18).chain(24..=top);
                    let accepted =
                        (12..=18).all(|y| biome(y) == biome(12)) && (24..=top).all(|y| biome(y) == biome(24));
                    if accepted {
                        for y in cells {
                            let at = y * 256 + z * 16 + x;
                            base[at] = states[1];
                            resolved[at] = Some(biome(y));
                        }
                    } else {
                        rejected = Some(12 * 256 + z * 16 + x);
                    }
                }
            }
            let chunk = signals
                .classify_dry_chunk_with_biomes(pos, &base, zoom, |[qx, qy, qz]| {
                    Some(biome_kind[(qx + qz + i32::from(qy >= 5)).rem_euclid(3) as usize])
                })
                .unwrap();
            let explicit = signals.classify_dry_chunk(pos, &base, &resolved, &raw).unwrap();
            let mut quantities = [0; 9];
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..128 {
                        assert_eq!(chunk.block(x, y, z), explicit.block(x, y, z));
                        let found = states.iter().position(|&b| b == chunk.block(x, y, z)).unwrap();
                        h_blocks = extend(h_blocks, found);
                        quantities[found] += 1;
                    }
                    for kind in kinds {
                        h_heights = extend(h_heights, chunk.height_at(kind, x, z) as usize);
                    }
                }
            }
            for i in 0..512 {
                let id = chunk.biome((i & 3) * 4, (i >> 4) * 4, ((i >> 2) & 3) * 4);
                h_quarts = extend(h_quarts, biome_id.iter().position(|&b| b == id).unwrap());
            }
            assert_eq!(
                [h_blocks, h_heights, h_quarts],
                [bits(f[3]), bits(f[4]), bits(f[5])],
                "{line}"
            );
            assert_eq!(
                quantities.as_slice(),
                f[6..].iter().map(|n| n.parse().unwrap()).collect::<Vec<usize>>()
            );
            // A deliberately omitted all-air column is valid, but an unsupported solid in it
            // cannot be converted to air and must reject the entire in-memory snapshot.
            base[rejected.unwrap()] = states[1];
            assert!(signals.classify_dry_chunk(pos, &base, &resolved, &raw).is_none());
            assert!(
                signals
                    .classify_dry_chunk(pos, &base[..32767], &resolved, &raw)
                    .is_none()
            );
        }
    }

    #[test]
    fn offline_dry_chunk_checks_coordinate_and_label_bounds_before_returning() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::{ChunkPos, Dimension};

        let signals = LegacyNetherSurfaceSignals::from_seed(0).unwrap();
        let base = vec![BlockState::AIR; 32_768];
        let resolved = vec![None; base.len()];
        let raw = [NetherDrySurfaceBiome::Wastes; 512];
        for pos in [ChunkPos::new(i32::MAX, 0), ChunkPos::new(0, i32::MIN)] {
            assert!(signals.classify_dry_chunk(pos, &base, &resolved, &raw).is_none());
        }
        let pos = ChunkPos::new(-1, -2);
        assert!(
            signals
                .classify_dry_chunk(pos, &base, &resolved[1..], &raw)
                .is_none()
        );
        let chunk = signals.classify_dry_chunk(pos, &base, &resolved, &raw).unwrap();
        assert_eq!((chunk.pos(), chunk.min_y(), chunk.height()), (pos, 0, 128));
        assert_eq!(chunk.dimension(), Dimension::Nether);
        assert_eq!(
            chunk.biome(15, 127, 15),
            biome_by_name("minecraft:nether_wastes").unwrap()
        );
    }

    #[test]
    fn offline_dry_chunk_sampler_requires_quart_neighbors_once_and_fails_closed() {
        use morecore_data::BlockState;
        use morecore_types::ChunkPos;
        use std::collections::BTreeSet;

        let signals = LegacyNetherSurfaceSignals::from_seed(0).unwrap();
        let pos = ChunkPos::new(-1, 0);
        let seed = 0x7a0b_81a1_f570_55af;
        let mut blocks = vec![BlockState::AIR; 32_768];
        let index = (6..120)
            .map(|y| y * 256)
            .find(|&at| {
                let [qx, _, qz] = nearest_biome_quart(seed, [-16, (at >> 8) as i32, 0]);
                !(-4..0).contains(&qx) || !(0..4).contains(&qz)
            })
            .unwrap();
        blocks[index] = BlockState::default_of("netherrack").unwrap();
        let missing = nearest_biome_quart(seed, [-16, (index >> 8) as i32, 0]);
        let kind = NetherDrySurfaceBiome::Wastes;
        assert!(
            signals
                .classify_dry_chunk_with_biomes(pos, &blocks, seed, |quart| (quart != missing)
                    .then_some(kind))
                .is_none()
        );
        let mut seen = BTreeSet::new();
        let chunk = signals
            .classify_dry_chunk_with_biomes(pos, &blocks, seed, |quart| {
                assert!(seen.insert(quart));
                Some(kind)
            })
            .unwrap();
        assert_eq!(seen.len(), 513);
        assert!(seen.contains(&missing));
        assert_eq!(chunk.height(), 128);
        assert_eq!(blocks[index], BlockState::default_of("netherrack").unwrap());
    }

    #[test]
    fn offline_basalt_deltas_use_only_the_verified_dry_band() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::ChunkPos;

        let signals = LegacyNetherSurfaceSignals::from_seed(1).unwrap();
        let rock = BlockState::default_of("netherrack").unwrap();
        let soil = BlockState::default_of("soul_soil").unwrap();
        let biome = NetherDrySurfaceBiome::BasaltDeltas;
        let mut blocks = vec![BlockState::AIR; 32_768];
        let mut labels = vec![None; blocks.len()];
        let pos = ChunkPos::new(-1, 0);
        let x = -16;
        let mut run = [rock; 4];
        run[1] = soil;
        for (i, &block) in run.iter().enumerate() {
            blocks[(40 + i) * 256] = block;
            labels[(40 + i) * 256] = Some(biome);
        }
        let chunk = signals
            .classify_dry_chunk(pos, &blocks, &labels, &[biome; 512])
            .unwrap();
        let expected = signals.basalt_deltas_run(x, 0, 40, 43, &run).unwrap();
        assert_eq!(
            (40..44).map(|y| chunk.block(0, y, 0)).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(chunk.block(0, 41, 0), soil);
        assert_eq!(
            chunk.biome(15, 127, 15),
            biome_by_name("minecraft:basalt_deltas").unwrap()
        );
        blocks[35 * 256] = rock;
        labels[35 * 256] = Some(biome);
        assert!(
            signals
                .classify_dry_chunk(pos, &blocks, &labels, &[biome; 512])
                .is_none()
        );
    }

    #[test]
    fn offline_soul_valley_platform_matches_java_gravel_materials() {
        use morecore_data::BlockState;

        let kinds = ["", "netherrack", "soul_sand", "soul_soil", "", "gravel"];
        let rock = BlockState::default_of("netherrack").unwrap();
        let data = include_str!("../../../tools/datagen/worldgen-nether-soul-gravel-platform-1.21.11.txt");
        for row in data.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let surface = LegacyNetherSurfaceSignals::from_seed(f[1].parse().unwrap()).unwrap();
            let expected = u64::from_str_radix(f[6], 16).unwrap();
            let columns: Vec<_> = (0..256)
                .map(|i| {
                    let top = 28 + i % 8;
                    surface
                        .soul_valley_platform(
                            -48 + i % 16,
                            48 + i / 16,
                            top,
                            &vec![rock; (top - 11) as usize],
                        )
                        .unwrap()
                })
                .collect();
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for y in 11..=36 {
                for (i, column) in columns.iter().enumerate() {
                    let kind = if y == 29 && i == 1 {
                        4
                    } else if y < 12 {
                        0
                    } else {
                        column.get((y - 12) as usize).map_or(0, |block| {
                            kinds.iter().position(|&s| s == block.block().name).unwrap() as u64
                        })
                    };
                    hash = (hash ^ kind).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            assert_eq!(hash, expected, "{row}");
            assert!(surface.soul_valley_platform(-48, 48, 27, &[rock; 16]).is_none());
        }
    }

    #[test]
    fn offline_soul_valley_snapshot_accepts_only_the_verified_platform_shape() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::ChunkPos;

        let surface = LegacyNetherSurfaceSignals::from_seed(-1).unwrap();
        let kind = NetherDrySurfaceBiome::SoulSandValley;
        let rock = BlockState::default_of("netherrack").unwrap();
        let mut blocks = vec![BlockState::AIR; 32_768];
        let pos = ChunkPos::new(-3, 3);
        for y in 12..=33 {
            blocks[y * 256] = rock;
        }
        let chunk = surface
            .classify_dry_chunk_with_biomes(pos, &blocks, biome_zoom_seed(-1), |_| Some(kind))
            .unwrap();
        let expected = surface.soul_valley_platform(-48, 48, 33, &[rock; 22]).unwrap();
        assert_eq!(
            (12..=33).map(|y| chunk.block(0, y, 0)).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            chunk.biome(15, 127, 15),
            biome_by_name("minecraft:soul_sand_valley").unwrap()
        );
        blocks[11 * 256] = rock;
        assert!(
            surface
                .classify_dry_chunk_with_biomes(pos, &blocks, biome_zoom_seed(-1), |_| Some(kind))
                .is_none()
        );
    }

    #[test]
    fn seeded_dry_nether_stages_exact_raw_climate_palette_and_rejects_lava() {
        use crate::worldgen_climate::{LegacyNetherClimate, nether_biome};
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::ChunkPos;

        let mut base = vec![BlockState::AIR; 32_768];
        let seed = 0;
        let climate = LegacyNetherClimate::from_seed(seed).unwrap();
        let surface = SeededDryNether::from_seed(seed).unwrap();
        // Locate an attested, unambiguous fixture instead of making a policy for Java ties.
        let pos = (-8..=8)
            .map(|x| ChunkPos::new(x, -2))
            .find(|pos| {
                (0..4).all(|x| {
                    (0..4).all(|z| {
                        nether_biome(climate.sample([pos.x * 4 + x, 0, pos.z * 4 + z]).unwrap()).is_some()
                    })
                })
            })
            .unwrap();
        let chunk = surface.classify(pos, &base).unwrap();
        for y in 0..32 {
            for z in 0..4 {
                for x in 0..4 {
                    let quart = [pos.x * 4 + x, y, pos.z * 4 + z];
                    let key = nether_biome(climate.sample(quart).unwrap()).unwrap();
                    assert_eq!(chunk.biome(4 * x, 4 * y, 4 * z), biome_by_name(key).unwrap());
                }
            }
        }
        base[24 * 256] = BlockState::parse("lava[level=0]").unwrap();
        assert!(surface.classify(pos, &base).is_none());
    }

    #[test]
    fn offline_wastes_lava_platform_matches_java_and_preserves_input_lava() {
        use morecore_data::BlockState;

        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let flowing = BlockState::parse("lava[level=1]").unwrap();
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-wastes-lava-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 140);
        for row in vectors.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let x = f[1].parse().unwrap();
            let z = f[2].parse().unwrap();
            let rock_top: i32 = f[6].parse().unwrap();
            let lava_top: i32 = f[7].parse().unwrap();
            let surface = LegacyNetherSurfaceSignals::from_seed(seed).unwrap();
            let mut input = vec![rock; (rock_top - 17) as usize];
            input.resize((lava_top - 17) as usize, lava);
            let out = surface
                .wastes_lava_platform(x, z, rock_top, lava_top, &input)
                .unwrap();
            let mut actual = String::new();
            for y in 17..=34 {
                let b = if (18..=lava_top).contains(&y) {
                    out[(y - 18) as usize]
                } else {
                    BlockState::AIR
                };
                actual.push(match b.block().name {
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "soul_sand" => 's',
                    "gravel" => 'g',
                    "air" => 'a',
                    _ => panic!("unexpected local surface result"),
                });
            }
            assert_eq!(actual, f[8], "{row}");
            for y in rock_top + 1..=lava_top {
                assert_eq!(out[(y - 18) as usize], lava);
                assert_eq!(input[(y - 18) as usize], lava);
            }
            *input.last_mut().unwrap() = flowing;
            assert!(
                surface
                    .wastes_lava_platform(x, z, rock_top, lava_top, &input)
                    .is_none()
            );
        }
    }

    #[test]
    fn offline_wastes_lava_snapshot_is_atomic_and_uses_absolute_coordinates() {
        use morecore_data::BlockState;
        use morecore_types::ChunkPos;

        let surface = LegacyNetherSurfaceSignals::from_seed(0).unwrap();
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let souls = BlockState::default_of("soul_sand").unwrap();
        let pos = ChunkPos::new(-128, -128);
        let mut base = vec![BlockState::AIR; 32_768];
        for y in 18..=30 {
            base[y * 256] = rock;
        }
        base[31 * 256] = lava;
        let original = base.clone();
        let chunk = surface.classify_wastes_lava_snapshot(pos, &base).unwrap();
        // This absolute column is present in the Java data with a 3-block soul sand cap.
        for y in 28..=30 {
            assert_eq!(chunk.block(0, y, 0), souls);
        }
        assert_eq!(chunk.block(0, 31, 0), lava);
        assert_eq!(chunk.block(1, 31, 0), BlockState::AIR);
        assert_eq!(base, original);
        base[31 * 256 + 255] = lava;
        assert!(surface.classify_wastes_lava_snapshot(pos, &base).is_none());
        assert_eq!(base[30 * 256], rock);
    }

    #[test]
    fn seeded_surface_coverage_accounts_for_every_column_without_claiming_generation() {
        use morecore_types::ChunkPos;

        for (seed, pos) in [(0, ChunkPos::new(0, -16)), (-1, ChunkPos::new(-1, -16))] {
            let pipeline = SeededDryNether::from_seed(seed).unwrap();
            let counts = pipeline.coverage(pos).unwrap();
            assert_eq!(
                counts.air
                    + counts.dry
                    + counts.lava_platform
                    + counts.fully_solid
                    + counts.lava_floor
                    + counts.natural_wastes
                    + counts.unsupported,
                256
            );

            assert_eq!(
                counts.unsupported,
                counts.unsupported_lava
                    + counts.unsupported_edge
                    + counts.unsupported_biome
                    + counts.unsupported_dry_shape
            );

            assert_eq!(pipeline.coverage(pos), Some(counts));
            assert!(pipeline.coverage(ChunkPos::new(i32::MAX, 0)).is_none());
        }
    }

    #[test]
    fn full_solid_nether_columns_match_java_for_three_uniform_biomes() {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack").unwrap();
        let data = include_str!("../../../tools/datagen/worldgen-nether-solid-column-1.21.11.txt");
        let (mut verified, mut refused) = (0, 0);
        for row in data.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let x = f[1].parse().unwrap();
            let z = f[2].parse().unwrap();
            let (biome, supported) = match f[3] {
                "minecraft:nether_wastes" => (NetherDrySurfaceBiome::Wastes, true),
                "minecraft:crimson_forest" => {
                    (NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson), true)
                }
                "minecraft:warped_forest" => {
                    (NetherDrySurfaceBiome::Forest(NetherForestSurface::Warped), true)
                }
                "minecraft:soul_sand_valley" => (NetherDrySurfaceBiome::SoulSandValley, false),
                "minecraft:basalt_deltas" => (NetherDrySurfaceBiome::BasaltDeltas, false),
                _ => panic!("unknown Java fixture biome"),
            };
            let bedrock = LegacyNetherBedrock::from_seed(seed);
            let result = bedrock.classify_solid_column(x, z, &[rock; 128], biome);
            if supported {
                let actual: String = result
                    .unwrap()
                    .iter()
                    .map(|b| match b.block().name {
                        "netherrack" => 'n',
                        "bedrock" => 'b',
                        _ => panic!("unexpected material"),
                    })
                    .collect();
                assert_eq!(actual, f[4], "{row}");
                let mut gap = [rock; 128];
                gap[64] = BlockState::AIR;
                assert!(bedrock.classify_solid_column(x, z, &gap, biome).is_none());
                verified += 1;
            } else {
                assert!(result.is_none());
                refused += 1;
            }
        }
        assert_eq!((verified, refused), (15, 10));
    }

    #[test]
    fn wastes_lava_floor_and_surface_match_forty_nine_java_columns() {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let data = include_str!("../../../tools/datagen/worldgen-nether-wastes-lava-floor-1.21.11.txt");
        assert_eq!(data.lines().count(), 49);
        for row in data.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let x = f[1].parse().unwrap();
            let z = f[2].parse().unwrap();
            let top: usize = f[6].parse().unwrap();
            let surface = SeededDryNether::from_seed(seed).unwrap();
            let mut input = [BlockState::AIR; 128];
            input[..=top].fill(rock);
            input[top + 1..32].fill(lava);
            let result = surface.classify_wastes_lava_floor(x, z, &input).unwrap();
            let observed: String = result[..35]
                .iter()
                .map(|b| match b.block().name {
                    "air" => 'a',
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "bedrock" => 'b',
                    "soul_sand" => 's',
                    "gravel" => 'g',
                    _ => panic!("unexpected local surface result"),
                })
                .collect();
            assert_eq!(observed, f[8], "{row}");
            input[31] = BlockState::AIR;
            assert!(surface.classify_wastes_lava_floor(x, z, &input).is_none());
        }
    }

    #[test]
    fn wastes_lava_floor_with_separate_roof_matches_four_hundred_eighty_three_java_columns() {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let data = include_str!("../../../tools/datagen/worldgen-nether-wastes-lava-roof-1.21.11.txt");
        assert_eq!(data.lines().count(), 483);
        for row in data.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let x = f[1].parse().unwrap();
            let z = f[2].parse().unwrap();
            let top: usize = f[6].parse().unwrap();
            let roof: usize = f[8].parse().unwrap();
            let surface = SeededDryNether::from_seed(seed).unwrap();
            let mut input = [BlockState::AIR; 128];
            input[..=top].fill(rock);
            input[top + 1..32].fill(lava);
            input[roof..].fill(rock);
            let result = surface.classify_wastes_lava_with_roof(x, z, &input).unwrap();
            let observed: String = result
                .iter()
                .map(|b| match b.block().name {
                    "air" => 'a',
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "bedrock" => 'b',
                    "soul_sand" => 's',
                    "gravel" => 'g',
                    _ => panic!("unexpected local surface result"),
                })
                .collect();
            assert_eq!(observed, f[9], "{row}");
            input[126] = BlockState::AIR;
            assert!(surface.classify_wastes_lava_with_roof(x, z, &input).is_none());
        }
    }

    #[test]
    fn natural_wastes_columns_match_java_base_and_surface_with_uniform_biome() {
        use morecore_data::BlockState;
        let data = include_str!("../../../tools/datagen/worldgen-nether-wastes-natural-1.21.11.txt");
        let encode = |states: &[BlockState; 128]| {
            states
                .iter()
                .map(|b| match b.block().name {
                    "air" => 'a',
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "bedrock" => 'b',
                    "soul_sand" => 's',
                    "gravel" => 'g',
                    _ => panic!("unexpected local surface result"),
                })
                .collect::<String>()
        };
        assert_eq!(data.lines().count(), 144);
        for row in data.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let x = f[1].parse().unwrap();
            let z = f[2].parse().unwrap();
            let density = LegacyNetherDensity::from_seed(seed).unwrap();
            let surface = SeededDryNether::from_seed(seed).unwrap();
            let base = density.base_column(x, z).unwrap();
            assert_eq!(encode(&base), f[6], "{row}");
            let result = surface.classify_wastes_natural_column(x, z, &base).unwrap();
            assert_eq!(encode(&result), f[7], "{row}");
        }
    }

    #[test]
    fn seeded_uniform_wastes_chunks_match_java_blocks_heights_and_biomes() {
        use crate::HeightmapKind;
        use morecore_data::biome_by_name;
        use morecore_types::ChunkPos;

        let vectors = include_str!("../../../tools/datagen/worldgen-nether-wastes-uniform-chunk-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        for row in vectors.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let pos = ChunkPos::new(f[1].parse().unwrap(), f[2].parse().unwrap());
            let chunk = SeededDryNether::from_seed(seed)
                .unwrap()
                .stage_uniform_wastes_surface(pos)
                .unwrap();
            let (mut blocks, mut heights) = (0xcbf2_9ce4_8422_2325_u64, 0xcbf2_9ce4_8422_2325_u64);
            let add = |h: u64, v: u64| (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
            let mut counts = [0; 6];
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..128 {
                        let index = ["air", "netherrack", "lava", "bedrock", "soul_sand", "gravel"]
                            .iter()
                            .position(|&b| b == chunk.block(x, y, z).block().name)
                            .unwrap();
                        blocks = add(blocks, index as u64);
                        counts[index] += 1;
                    }
                    for kind in [
                        HeightmapKind::WorldSurface,
                        HeightmapKind::OceanFloor,
                        HeightmapKind::MotionBlocking,
                    ] {
                        heights = add(heights, chunk.height_at(kind, x, z) as u64);
                    }
                }
            }
            assert_eq!(blocks, u64::from_str_radix(f[3], 16).unwrap(), "{row}");
            assert_eq!(heights, u64::from_str_radix(f[4], 16).unwrap(), "{row}");
            assert_eq!(
                counts.as_slice(),
                f[5..].iter().map(|n| n.parse().unwrap()).collect::<Vec<usize>>()
            );
            for i in 0..512 {
                assert_eq!(
                    chunk.biome((i & 3) * 4, (i >> 4) * 4, ((i >> 2) & 3) * 4),
                    biome_by_name("minecraft:nether_wastes").unwrap()
                );
            }
        }
        assert!(
            SeededDryNether::from_seed(0)
                .unwrap()
                .stage_uniform_wastes_surface(ChunkPos::new(0, -16))
                .is_none()
        );
    }

    #[test]
    fn natural_forest_columns_match_nether_crimson_and_warped_java_surface_rules() {
        use morecore_data::BlockState;
        let data = include_str!("../../../tools/datagen/worldgen-nether-forest-natural-1.21.11.txt");
        let encode = |states: &[BlockState; 128]| {
            states
                .iter()
                .map(|b| match b.block().name {
                    "air" => 'a',
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "bedrock" => 'b',
                    "crimson_nylium" => 'c',
                    "warped_nylium" => 'w',
                    "nether_wart_block" => 'k',
                    "warped_wart_block" => 'v',
                    _ => panic!("unexpected local surface result"),
                })
                .collect::<String>()
        };
        assert_eq!(data.lines().count(), 288);
        for row in data.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let forest = match f[0] {
                "0" => NetherForestSurface::Crimson,
                "1" => NetherForestSurface::Warped,
                _ => unreachable!(),
            };
            let seed = f[1].parse().unwrap();
            let x = f[2].parse().unwrap();
            let z = f[3].parse().unwrap();
            let density = LegacyNetherDensity::from_seed(seed).unwrap();
            let surface = SeededDryNether::from_seed(seed).unwrap();
            let base = density.base_column(x, z).unwrap();
            assert_eq!(encode(&base), f[7], "{row}");
            let result = surface
                .classify_forest_natural_column(forest, x, z, &base)
                .unwrap();
            assert_eq!(encode(&result), f[8], "{row}");
        }
    }

    #[test]
    fn seeded_uniform_forest_chunks_match_java_blocks_heights_and_biomes() {
        use crate::HeightmapKind;
        use morecore_data::biome_by_name;
        use morecore_types::ChunkPos;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-forest-uniform-chunk-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        for row in vectors.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let pos = ChunkPos::new(f[1].parse().unwrap(), f[2].parse().unwrap());
            let (forest, key, wrong) = if f[3] == "0" {
                (
                    NetherForestSurface::Crimson,
                    "minecraft:crimson_forest",
                    NetherForestSurface::Warped,
                )
            } else {
                (
                    NetherForestSurface::Warped,
                    "minecraft:warped_forest",
                    NetherForestSurface::Crimson,
                )
            };
            let surface = SeededDryNether::from_seed(seed).unwrap();
            let chunk = surface.stage_uniform_forest_surface(pos, forest).unwrap();
            assert!(surface.stage_uniform_forest_surface(pos, wrong).is_none());
            let (mut blocks, mut heights) = (0xcbf2_9ce4_8422_2325_u64, 0xcbf2_9ce4_8422_2325_u64);
            let add = |h: u64, v: u64| (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
            let mut counts = [0; 8];
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..128 {
                        let index = [
                            "air",
                            "netherrack",
                            "lava",
                            "bedrock",
                            "crimson_nylium",
                            "warped_nylium",
                            "nether_wart_block",
                            "warped_wart_block",
                        ]
                        .iter()
                        .position(|&b| b == chunk.block(x, y, z).block().name)
                        .unwrap();
                        blocks = add(blocks, index as u64);
                        counts[index] += 1;
                    }
                    for kind in [
                        HeightmapKind::WorldSurface,
                        HeightmapKind::OceanFloor,
                        HeightmapKind::MotionBlocking,
                    ] {
                        heights = add(heights, chunk.height_at(kind, x, z) as u64);
                    }
                }
            }
            assert_eq!(blocks, u64::from_str_radix(f[4], 16).unwrap(), "{row}");
            assert_eq!(heights, u64::from_str_radix(f[5], 16).unwrap(), "{row}");
            assert_eq!(
                counts.as_slice(),
                f[6..].iter().map(|n| n.parse().unwrap()).collect::<Vec<usize>>()
            );
            for i in 0..512 {
                assert_eq!(
                    chunk.biome((i & 3) * 4, (i >> 4) * 4, ((i >> 2) & 3) * 4),
                    biome_by_name(key).unwrap()
                );
            }
        }
    }

    #[test]
    fn seeded_mixed_surface_chunks_match_java_blocks_heights_and_biomes() {
        use crate::HeightmapKind;
        use morecore_data::biome_by_name;
        use morecore_types::ChunkPos;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-mixed-natural-chunk-1.21.11.txt");
        let ids = [
            "minecraft:nether_wastes",
            "minecraft:crimson_forest",
            "minecraft:warped_forest",
        ]
        .map(|name| biome_by_name(name).unwrap());
        assert_eq!(vectors.lines().count(), 4);
        for row in vectors.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let pos = ChunkPos::new(f[1].parse().unwrap(), f[2].parse().unwrap());
            let chunk = SeededDryNether::from_seed(seed)
                .unwrap()
                .stage_mixed_supported_surface(pos)
                .unwrap();
            let mut hashes = [0xcbf2_9ce4_8422_2325_u64; 3];
            let add = |h: u64, v: u64| (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
            let mut counts = [0; 10];
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..128 {
                        let index = [
                            "air",
                            "netherrack",
                            "lava",
                            "bedrock",
                            "soul_sand",
                            "gravel",
                            "crimson_nylium",
                            "warped_nylium",
                            "nether_wart_block",
                            "warped_wart_block",
                        ]
                        .iter()
                        .position(|&b| b == chunk.block(x, y, z).block().name)
                        .unwrap();
                        hashes[0] = add(hashes[0], index as u64);
                        counts[index] += 1;
                    }
                    for kind in [
                        HeightmapKind::WorldSurface,
                        HeightmapKind::OceanFloor,
                        HeightmapKind::MotionBlocking,
                    ] {
                        hashes[1] = add(hashes[1], chunk.height_at(kind, x, z) as u64);
                    }
                }
            }
            for i in 0..512 {
                let id = chunk.biome((i & 3) * 4, (i >> 4) * 4, ((i >> 2) & 3) * 4);
                hashes[2] = add(hashes[2], ids.iter().position(|&v| v == id).unwrap() as u64);
            }
            assert_eq!(
                hashes,
                std::array::from_fn(|i| u64::from_str_radix(f[i + 3], 16).unwrap()),
                "{row}"
            );
            assert_eq!(
                counts.as_slice(),
                f[6..].iter().map(|n| n.parse().unwrap()).collect::<Vec<usize>>()
            );
        }
    }

    #[test]
    fn seeded_all_biome_surface_chunks_match_native_java() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-all-biome-surface-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        let additional = include_str!("../../../tools/datagen/worldgen-nether-surface-grid-1.21.11.txt");
        assert_eq!(additional.lines().count(), 16);
        assert_seeded_surface_vectors(vectors.lines().chain(additional.lines()), false);
    }

    #[test]
    fn seeded_nether_full_envelope_matches_native_java() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-height-envelope-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 20);
        assert_seeded_surface_vectors(vectors.lines(), true);
        use morecore_data::biome_by_name;
        use morecore_types::ChunkPos;
        let mut donor = SeededDryNether::from_seed(0)
            .unwrap()
            .stage_mixed_supported_surface(ChunkPos::new(0, 0))
            .unwrap();
        let other = ["nether_wastes", "basalt_deltas"]
            .map(|name| biome_by_name(name).unwrap())
            .into_iter()
            .find(|&id| id != donor.biome(0, 0, 0))
            .unwrap();
        for y in (0..128).step_by(4) {
            donor.set_biome(0, y, 0, other);
        }
        // Its quart column is internally uniform, but does not belong to this seed.
        assert!(donor.clone().into_unlit_nether_envelope().is_some());
        assert!(expand_seeded_nether_envelope(0, donor).is_none());
    }

    fn assert_seeded_surface_vectors<'a>(vectors: impl Iterator<Item = &'a str>, full_height: bool) {
        use crate::HeightmapKind;
        use morecore_data::biome_by_name;
        use morecore_types::ChunkPos;
        let ids = [
            "minecraft:nether_wastes",
            "minecraft:crimson_forest",
            "minecraft:warped_forest",
            "minecraft:basalt_deltas",
            "minecraft:soul_sand_valley",
        ]
        .map(|name| biome_by_name(name).unwrap());
        for row in vectors {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[0].parse().unwrap();
            let pos = ChunkPos::new(f[1].parse().unwrap(), f[2].parse().unwrap());
            let chunk = SeededDryNether::from_seed(seed)
                .unwrap()
                .stage_mixed_supported_surface(pos)
                .unwrap();
            let chunk = if full_height {
                expand_seeded_nether_envelope(seed, chunk).unwrap()
            } else {
                chunk
            };
            let height = chunk.height() as i32;
            let mut hashes = [0xcbf2_9ce4_8422_2325_u64; 3];
            let add = |h: u64, v: u64| (h ^ v).wrapping_mul(0x0000_0100_0000_01b3);
            let mut counts = [0; 13];
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..height {
                        let index = [
                            "air",
                            "netherrack",
                            "lava",
                            "bedrock",
                            "soul_sand",
                            "gravel",
                            "crimson_nylium",
                            "warped_nylium",
                            "nether_wart_block",
                            "warped_wart_block",
                            "basalt",
                            "blackstone",
                            "soul_soil",
                        ]
                        .iter()
                        .position(|&b| b == chunk.block(x, y, z).block().name)
                        .unwrap();
                        hashes[0] = add(hashes[0], index as u64);
                        counts[index] += 1;
                    }
                    for kind in [
                        HeightmapKind::WorldSurface,
                        HeightmapKind::OceanFloor,
                        HeightmapKind::MotionBlocking,
                    ] {
                        hashes[1] = add(hashes[1], chunk.height_at(kind, x, z) as u64);
                    }
                }
            }
            for i in 0..(height / 4 * 16) {
                let id = chunk.biome((i & 3) * 4, (i >> 4) * 4, ((i >> 2) & 3) * 4);
                hashes[2] = add(hashes[2], ids.iter().position(|&v| v == id).unwrap() as u64);
            }
            assert_eq!(
                hashes,
                std::array::from_fn(|i| u64::from_str_radix(f[i + 3], 16).unwrap()),
                "{row}"
            );
            assert_eq!(
                counts.as_slice(),
                f[6..].iter().map(|n| n.parse().unwrap()).collect::<Vec<usize>>()
            );
        }
    }

    #[test]
    fn native_deltas_and_soul_surface_match_noise_and_capped_lava_vectors() {
        use morecore_data::BlockState;
        let natural = include_str!("../../../tools/datagen/worldgen-nether-deltas-soul-natural-1.21.11.txt");
        let sandwich = include_str!("../../../tools/datagen/worldgen-nether-deltas-soul-lava-1.21.11.txt");
        let encode = |states: &[BlockState; 128]| {
            states
                .iter()
                .map(|b| match b.block().name {
                    "air" => 'a',
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "bedrock" => 'b',
                    "basalt" => 't',
                    "blackstone" => 'k',
                    "soul_sand" => 's',
                    "soul_soil" => 'o',
                    "gravel" => 'g',
                    _ => panic!("unexpected fixture state"),
                })
                .collect::<String>()
        };
        assert_eq!((natural.lines().count(), sandwich.lines().count()), (288, 336));
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        for (data, seeded) in [(natural, true), (sandwich, false)] {
            for row in data.lines() {
                let f: Vec<_> = row.split_ascii_whitespace().collect();
                let biome = match f[0] {
                    "0" => NetherDrySurfaceBiome::BasaltDeltas,
                    "1" => NetherDrySurfaceBiome::SoulSandValley,
                    _ => unreachable!(),
                };
                let seed = f[1].parse().unwrap();
                let x = f[2].parse().unwrap();
                let z = f[3].parse().unwrap();
                let surface = SeededDryNether::from_seed(seed).unwrap();
                let base = if seeded {
                    LegacyNetherDensity::from_seed(seed)
                        .unwrap()
                        .base_column(x, z)
                        .unwrap()
                } else {
                    std::array::from_fn(|i| match f[7].as_bytes()[i] {
                        b'a' => BlockState::AIR,
                        b'n' => rock,
                        b'l' => lava,
                        _ => unreachable!(),
                    })
                };
                assert_eq!(encode(&base), f[7], "{row}");
                let result = surface
                    .classify_deltas_or_soul_natural_column(biome, x, z, &base)
                    .unwrap();
                assert_eq!(encode(&result), f[8], "{row}");
            }
        }
    }

    #[test]
    fn native_wastes_and_forest_depth_resets_on_air_but_not_covered_lava() {
        use morecore_data::BlockState;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-wastes-forest-lava-1.21.11.txt");
        let encode = |states: &[BlockState; 128]| {
            states
                .iter()
                .map(|b| match b.block().name {
                    "air" => 'a',
                    "netherrack" => 'n',
                    "lava" => 'l',
                    "bedrock" => 'b',
                    "soul_sand" => 's',
                    "gravel" => 'g',
                    "crimson_nylium" => 'c',
                    "warped_nylium" => 'w',
                    "nether_wart_block" => 'h',
                    "warped_wart_block" => 'j',
                    _ => panic!("unexpected local surface result"),
                })
                .collect::<String>()
        };
        assert_eq!(vectors.lines().count(), 504);
        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        for row in vectors.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let seed = f[1].parse().unwrap();
            let x = f[2].parse().unwrap();
            let z = f[3].parse().unwrap();
            let surface = SeededDryNether::from_seed(seed).unwrap();
            let base = std::array::from_fn(|i| match f[7].as_bytes()[i] {
                b'a' => BlockState::AIR,
                b'n' => rock,
                b'l' => lava,
                _ => unreachable!(),
            });
            let result = match f[0] {
                "0" => surface.classify_wastes_natural_column(x, z, &base),
                "1" => surface.classify_forest_natural_column(NetherForestSurface::Crimson, x, z, &base),
                "2" => surface.classify_forest_natural_column(NetherForestSurface::Warped, x, z, &base),
                _ => unreachable!(),
            }
            .unwrap();
            assert_eq!(encode(&result), f[8], "{row}");
        }
    }

    #[test]
    fn bounded_dry_column_rejects_an_unresolved_run_without_changing_input() {
        use morecore_data::BlockState;

        let s = LegacyNetherSurfaceSignals::from_seed(0).unwrap();
        let rock = BlockState::default_of("netherrack").unwrap();
        let crimson = NetherDrySurfaceBiome::Forest(NetherForestSurface::Crimson);
        let empty = [BlockState::AIR; 128];
        assert_eq!(
            s.classify_dry_column(-2048, -2048, &empty, &[None; 128]),
            Some(empty)
        );
        let mut input = empty;
        input[12..19].fill(rock);
        input[24..33].fill(rock);
        let mut biomes = [None; 128];
        biomes[12..19].fill(Some(NetherDrySurfaceBiome::Wastes));
        biomes[24..33].fill(Some(crimson));
        let original = input;
        let output = s.classify_dry_column(-2048, -2048, &input, &biomes).unwrap();
        assert_eq!(output[18], rock);
        assert_eq!(output[32], BlockState::default_of("crimson_nylium").unwrap());
        assert_eq!(output[20], BlockState::AIR);
        biomes[29] = None;
        assert!(s.classify_dry_column(-2048, -2048, &input, &biomes).is_none());
        biomes[29] = Some(NetherDrySurfaceBiome::Wastes);
        assert!(s.classify_dry_column(-2048, -2048, &input, &biomes).is_none());
        biomes[29] = Some(crimson);
        assert_eq!(input, original);
        input[22] = BlockState::parse("lava[level=0]").unwrap();
        biomes[22] = Some(crimson);
        assert!(s.classify_dry_column(-2048, -2048, &input, &biomes).is_none());
        input[22] = BlockState::AIR;
        input[4] = rock;
        biomes[4] = Some(crimson);
        assert!(s.classify_dry_column(-2048, -2048, &input, &biomes).is_none());
    }

    #[test]
    fn java_nether_wastes_runs_match_bands_for_two_air_separated_runs() {
        use morecore_data::BlockState;

        let rock = BlockState::default_of("netherrack").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let blackstone = BlockState::default_of("blackstone").unwrap();
        let code = |c| match c {
            b'n' => rock,
            b's' => BlockState::default_of("soul_sand").unwrap(),
            b'g' => BlockState::default_of("gravel").unwrap(),
            b'l' => lava,
            b'b' => blackstone,
            _ => panic!("unexpected Java wastes block"),
        };
        let rows = include_str!("../../../tools/datagen/worldgen-nether-wastes-runs-1.21.11.txt");
        let mut profiles = 0;
        for row in rows.lines() {
            let f: Vec<_> = row.split_whitespace().collect();
            assert_eq!(f.len(), 14);
            let coord = |value: &str| value.parse::<i32>().unwrap();
            let (x, z, depth) = (coord(f[1]), coord(f[2]), coord(f[3]));
            let signals = LegacyNetherSurfaceSignals::from_seed(f[0].parse().unwrap()).unwrap();
            let bits = |value| u64::from_str_radix(value, 16).unwrap();
            let (soul, gravel) = signals.wastes_noises(x, z).unwrap();
            assert_eq!(signals.sample(x, z).unwrap().0, depth);
            assert_eq!((soul.to_bits(), gravel.to_bits()), (bits(f[4]), bits(f[5])));
            let mut lower = vec![rock; 7];
            if depth == 0 {
                lower[6] = lava;
            }
            assert_eq!(signals.wastes_run(x, z, 12, 18, &[rock; 7]), Some(lower));
            for (cap, expected) in [28_i32, 29, 30, 31, 32, 33, 34, -32].into_iter().zip(&f[6..]) {
                let top = cap.abs();
                let mut input = vec![rock; (top - 23) as usize];
                if cap < 0 {
                    *input.last_mut().unwrap() = blackstone;
                }
                let mut output = vec![rock; input.len()];
                if *expected != "-" {
                    let start = output.len() - expected.len();
                    for (dst, c) in output[start..].iter_mut().zip(expected.bytes()) {
                        *dst = code(c);
                    }
                }
                assert_eq!(
                    signals.wastes_run(x, z, 24, top, &input),
                    Some(output),
                    "{row}, cap {cap}"
                );
                profiles += 1;
            }
            for (bottom, top, input) in [(4, 4, rock), (122, 122, rock), (32, 32, lava)] {
                assert!(signals.wastes_run(x, z, bottom, top, &[input]).is_none());
            }
        }
        assert_eq!(profiles, 56);
    }

    #[test]
    fn java_nether_forest_cap_keeps_exact_noise_height_and_material_order() {
        use morecore_data::BlockState;

        let signals = LegacyNetherSurfaceSignals::from_seed(0).unwrap();
        let rock = BlockState::default_of("netherrack").unwrap();
        let blackstone = BlockState::default_of("blackstone").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let fixtures = include_str!("../../../tools/datagen/worldgen-nether-forest-1.21.11.txt");
        let mut counts = [0; 3];
        for line in fixtures.lines() {
            let words: Vec<_> = line.split_whitespace().collect();
            let ["forest", biome, x, z, y, kind, depth, netherrack, wart, material] = words.as_slice() else {
                panic!("malformed Java forest vector: {line}");
            };
            let coord = |value: &str| value.parse::<i32>().unwrap();
            let (x, y, z) = (coord(x), coord(y), coord(z));
            let biome = if biome.parse::<bool>().unwrap() {
                NetherForestSurface::Warped
            } else {
                NetherForestSurface::Crimson
            };
            let (n, w) = signals.forest_noises(x, z).unwrap();
            let bits = |value| u64::from_str_radix(value, 16).unwrap();
            assert_eq!(n.to_bits(), bits(netherrack));
            let depth = coord(depth);
            assert_eq!(signals.sample(x, z).unwrap().0, depth);
            let expected = if *material == "lava" {
                Some(lava)
            } else {
                BlockState::default_of(material)
            };
            assert!(expected.is_some());
            let kind = kind.parse::<usize>().unwrap();
            counts[kind] += 1;
            if kind == 1 {
                // Java exercised this branch with only its wart-noise entry amplified.
                let amplified = f64::from_bits(bits(wart));
                assert_eq!(w * 4.0, amplified);
                assert_eq!(forest_floor_choice(biome, y, depth, n, amplified), expected);
                assert_eq!(forest_floor_choice(biome, y, depth, n, 1.17), expected);
                assert_eq!(forest_floor_choice(biome, y, depth, 0.54, amplified), Some(rock));
            } else {
                assert_eq!(w.to_bits(), bits(wart));
                let base = if kind == 2 { blackstone } else { rock };
                assert_eq!(signals.forest_floor(biome, [x, y, z], base), expected);
            }
        }
        assert_eq!(counts, [14, 2, 2]);
        for (y, top) in [(4, rock), (122, rock), (32, BlockState::AIR), (32, lava)] {
            assert!(
                signals
                    .forest_floor(NetherForestSurface::Crimson, [-2048, y, -2048], top)
                    .is_none()
            );
        }
    }

    #[test]
    fn java_nether_surface_signals_and_controlled_soul_valley_platform() {
        let signals = include_str!("../../../tools/datagen/worldgen-nether-surface-signals-1.21.11.txt");
        assert_eq!(signals.lines().count(), 6);
        for row in signals.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-surface-signal"));
            let seed = cells.next().unwrap().parse().unwrap();
            let x = cells.next().unwrap().parse().unwrap();
            let z = cells.next().unwrap().parse().unwrap();
            let depth = cells.next().unwrap().parse::<i32>().unwrap();
            let bits = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let (found, selector) = LegacyNetherSurfaceSignals::from_seed(seed)
                .unwrap()
                .sample(x, z)
                .unwrap();
            assert_eq!((found, selector.to_bits()), (depth, bits), "{row}");
        }
        let fixtures = include_str!("../../../tools/datagen/worldgen-nether-soul-platform-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 6);
        for row in fixtures.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("soul-platform"));
            let seed = cells.next().unwrap().parse().unwrap();
            let valley = match cells.next().unwrap() {
                "valley" => true,
                "wastes" => false,
                _ => panic!("{row}"),
            };
            let totals: [usize; 3] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let signals = LegacyNetherSurfaceSignals::from_seed(seed).unwrap();
            let mut columns = [(0, 0.0); 256];
            for (i, column) in columns.iter_mut().enumerate() {
                *column = signals
                    .sample(-48 + (i % 16) as i32, 48 + (i / 16) as i32)
                    .unwrap();
            }
            let mut digest = 0xcbf2_9ce4_8422_2325_u64;
            let mut counts = [0; 3];
            for y in 49..=80 {
                for (i, &(depth, selector)) in columns.iter().enumerate() {
                    let kind = if y == 49 || y == 80 {
                        0
                    } else if y == 50 && i == 0 {
                        4
                    } else if valley && (y - 49).min(80 - y) <= depth + 1 {
                        if selector >= 0.0 { 2 } else { 3 }
                    } else {
                        1
                    };
                    if (1..=3).contains(&kind) {
                        counts[kind - 1] += 1;
                    }
                    digest = (digest ^ kind as u64).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            assert_eq!((counts, digest), (totals, expected), "{row}");
        }
    }

    #[test]
    fn java_nether_bedrock_mask_and_legacy_named_randomness() {
        use morecore_data::BlockState;
        use morecore_types::ChunkPos;
        let slab = ChunkPos::new(-3, 3);
        let reference = include_str!("../../../tools/datagen/worldgen-nether-bedrock-mask-1.21.11.txt");
        assert_eq!(reference.lines().count(), 3);
        for row in reference.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("bedrock-mask"));
            let seed = cells.next().unwrap().parse().unwrap();
            let floor = cells.next().unwrap().parse::<usize>().unwrap();
            let roof = cells.next().unwrap().parse::<usize>().unwrap();
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let mut base = LegacyNetherDensity::from_seed(seed)
                .unwrap()
                .base_slab(slab)
                .unwrap();
            base[0] = BlockState::default_of("blackstone").unwrap();
            base[127 * 256 + 1] = BlockState::AIR;
            let mask = LegacyNetherBedrock::from_seed(seed).mask(slab, &base).unwrap();
            assert!(!mask[0]);
            assert!(!mask[127 * 256 + 1]);
            assert!(!mask[5 * 256..123 * 256].contains(&true));
            assert_eq!(mask[..5 * 256].iter().filter(|&&b| b).count(), floor, "{row}");
            assert_eq!(mask[123 * 256..].iter().filter(|&&b| b).count(), roof, "{row}");
            let digest = mask.into_iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
            });
            assert_eq!(digest, expected, "{row}");
        }
        let bedrock = LegacyNetherBedrock::from_seed(0);
        let positions = [
            [0, 1, 0],
            [-41, 4, 57],
            [-41, 123, 57],
            [-30_000_000, 125, 30_000_000],
        ];
        assert_eq!(
            positions.map(|p| LegacyNetherBedrock::positional_float(bedrock.floor, p).to_bits()),
            [0x3f2746f0, 0x3f501c73, 0x3e2e562c, 0x3db2fba8]
        );
        assert_eq!(
            positions.map(|p| LegacyNetherBedrock::positional_float(bedrock.roof, p).to_bits()),
            [0x3f507669, 0x3e2ddda8, 0x3f4558ab, 0x3d11b860]
        );
        assert!(bedrock.mask(slab, &[]).is_none());
        assert!(bedrock.mask(ChunkPos::new(i32::MAX, 0), &[]).is_none());
    }

    #[test]
    fn fresh_nether_palettes_and_heightmaps_match_java_base_heights() {
        use crate::{Chunk, HeightmapKind};
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::{ChunkPos, Dimension};

        let pos = ChunkPos::new(-3, 3);
        let rows = include_str!("../../../tools/datagen/worldgen-nether-base-heights-1.21.11.txt");
        assert_eq!(rows.lines().count(), 16);
        let mut references = std::collections::BTreeMap::new();
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-height"));
            let seed = cells.next().unwrap().parse::<i64>().unwrap();
            let x = cells.next().unwrap().parse::<i32>().unwrap();
            let z = cells.next().unwrap().parse::<i32>().unwrap();
            let height = cells.next().unwrap().parse::<u32>().unwrap();
            let expected: [i32; 4] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            assert!(cells.next().is_none());
            assert!(references.insert((seed, x, z, height), expected).is_none());
        }
        let biome = biome_by_name("nether_wastes").unwrap();
        for seed in [0, -1] {
            let slab = LegacyNetherDensity::from_seed(seed)
                .unwrap()
                .base_slab(pos)
                .unwrap();
            for height in [32, 64, 96, 128] {
                let prefix = &slab[..height as usize * 256];
                let mut chunk = Chunk::new_in_dimension(pos, 0, height, biome, Dimension::Nether);
                for (i, &state) in prefix.iter().enumerate() {
                    if state != BlockState::AIR {
                        assert_eq!(
                            chunk.set_block_deferred_light(
                                (i & 15) as i32,
                                (i >> 8) as i32,
                                ((i >> 4) & 15) as i32,
                                state
                            ),
                            Some(BlockState::AIR)
                        );
                    }
                }
                let check = |chunk: &Chunk| {
                    for (x, z) in [(7, 9), (11, 10)] {
                        let found = HeightmapKind::ALL.map(|kind| chunk.height_at(kind, x, z));
                        assert_eq!(
                            found,
                            references[&(seed, x, z, height)],
                            "seed {seed}, column ({x},{z}), height {height}"
                        );
                    }
                };
                check(&chunk);
                chunk.recalculate_heightmaps();
                chunk.compact();
                check(&chunk);
                assert!(prefix.iter().enumerate().all(|(i, &s)| chunk.block(
                    (i & 15) as i32,
                    (i >> 8) as i32,
                    ((i >> 4) & 15) as i32
                ) == s));
            }
        }
    }

    #[test]
    fn java_base_slab_reuses_a_single_corner_grid() {
        use morecore_data::BlockState;
        use morecore_types::ChunkPos;

        let labels = [
            BlockState::default_of("netherrack").unwrap(),
            BlockState::parse("lava[level=0]").unwrap(),
            BlockState::AIR,
        ];
        let rows = include_str!("../../../tools/datagen/worldgen-nether-base-slab-1.21.11.txt");
        assert_eq!(rows.lines().count(), 3);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-slab"));
            let seed = cells.next().unwrap().parse().unwrap();
            let x = cells.next().unwrap().parse().unwrap();
            let z = cells.next().unwrap().parse().unwrap();
            let expected_density = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            let expected_blocks = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            let expected_counts: [usize; 3] = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            assert!(cells.next().is_none());
            let chunk = ChunkPos::new(x, z);
            let density = LegacyNetherDensity::from_seed(seed).unwrap();
            let mut count = 0;
            let samples = density
                .slab_densities(chunk, |at| {
                    count += 1;
                    density.corner(at)
                })
                .unwrap();
            assert_eq!(count, 425);
            let blocks = density.base_slab(chunk).unwrap();
            assert_eq!(samples.len(), 32768);
            assert_eq!(blocks.len(), 32768);
            let (mut digest_d, mut digest_b) = (0xcbf2_9ce4_8422_2325_u64, 0xcbf2_9ce4_8422_2325_u64);
            let mut counts = [0; 3];
            for (sample, block) in samples.into_iter().zip(blocks) {
                digest_d = (digest_d ^ sample.to_bits()).wrapping_mul(0x0000_0100_0000_01b3);
                let label = labels.iter().position(|&b| b == block).unwrap();
                counts[label] += 1;
                digest_b = (digest_b ^ label as u64).wrapping_mul(0x0000_0100_0000_01b3);
            }
            assert_eq!(
                (digest_d, digest_b, counts),
                (expected_density, expected_blocks, expected_counts),
                "{row}"
            );
        }
        let density = LegacyNetherDensity::from_seed(0).unwrap();
        assert_eq!(
            density.slab_densities(ChunkPos::new(i32::MAX, 0), |_| panic!("out of range sampled")),
            None
        );
        let mut count = 0;
        assert_eq!(
            density.slab_densities(ChunkPos::new(0, 0), |at| {
                count += 1;
                if at == [16, 128, 16] {
                    None
                } else {
                    density.corner(at)
                }
            }),
            None
        );
        assert_eq!(count, 425);
    }

    #[test]
    fn cached_columns_match_java_materials_and_exact_scalar_bits() {
        use morecore_data::BlockState;

        let labels = [
            (b'N', BlockState::default_of("netherrack").unwrap()),
            (b'L', BlockState::parse("lava[level=0]").unwrap()),
            (b'A', BlockState::AIR),
        ];
        let rows = include_str!("../../../tools/datagen/worldgen-nether-base-column-1.21.11.txt");
        assert_eq!(rows.lines().count(), 12);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-column"));
            let seed = cells.next().unwrap().parse().unwrap();
            let x = cells.next().unwrap().parse().unwrap();
            let z = cells.next().unwrap().parse().unwrap();
            let hash: u64 = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            let runs = cells.next().unwrap();
            assert!(cells.next().is_none());
            let mut expected = Vec::new();
            for run in runs.split(',') {
                let value = labels
                    .iter()
                    .find(|&(key, _)| *key == run.as_bytes()[0])
                    .unwrap()
                    .1;
                expected.extend(std::iter::repeat_n(value, run[1..].parse().unwrap()));
            }
            assert_eq!(expected.len(), 128);
            let density = LegacyNetherDensity::from_seed(seed).unwrap();
            let mut calls = 0;
            let cached = density
                .column_densities(x, z, |at| {
                    calls += 1;
                    density.corner(at)
                })
                .unwrap();
            assert_eq!(calls, 68);
            let mut digest = 0xcbf2_9ce4_8422_2325_u64;
            for (y, value) in cached.into_iter().enumerate() {
                let bits = value.to_bits();
                assert_eq!(
                    density.sample([x, y as i32, z]).unwrap().to_bits(),
                    bits,
                    "{row}, Y {y}"
                );
                digest = (digest ^ bits).wrapping_mul(0x0000_0100_0000_01b3);
            }
            assert_eq!(digest, hash, "{row}");
            assert_eq!(
                density.base_column(x, z).unwrap().as_slice(),
                expected.as_slice(),
                "{row}"
            );
        }
    }

    #[test]
    fn cached_column_fails_closed_before_overflow_and_after_late_corruption() {
        let density = LegacyNetherDensity::from_seed(0).unwrap();
        assert_eq!(
            density.column_densities(i32::MAX, 0, |_| panic!("overflow sampled")),
            None
        );
        let mut calls = 0;
        assert_eq!(
            density.column_densities(0, 0, |at| {
                calls += 1;
                if at == [4, 128, 4] {
                    None
                } else {
                    density.corner(at)
                }
            }),
            None
        );
        assert_eq!(calls, 68);
    }

    #[test]
    fn java_nether_default_base_column_material() {
        let rows = include_str!("../../../tools/datagen/worldgen-nether-base-material-1.21.11.txt");
        assert_eq!(rows.lines().count(), 9);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-material"));
            let seed = cells.next().unwrap().parse().unwrap();
            let block = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            let expected_block = morecore_data::BlockState::parse(cells.next().unwrap()).unwrap();
            assert!(cells.next().is_none());
            let density = LegacyNetherDensity::from_seed(seed).unwrap();
            assert_eq!(density.sample(block).unwrap().to_bits(), expected, "{row}");
            assert_eq!(density.base_material(block), Some(expected_block), "{row}");
        }
    }

    #[test]
    fn nether_base_material_uses_strict_sign_and_sea_level() {
        use morecore_data::BlockState;
        let rock = BlockState::default_of("netherrack");
        let lava = BlockState::parse("lava[level=0]");
        for y in [0, 30, 31, 32, 33, 63, 127] {
            for density in [1.0e-12, 0.125] {
                assert_eq!(nether_base_material(y, density), rock);
            }
            for density in [-0.125, -1.0e-12, -0.0, 0.0] {
                assert_eq!(
                    nether_base_material(y, density),
                    if y < 32 { lava } else { Some(BlockState::AIR) }
                );
            }
        }
        for y in [-1, 128] {
            assert_eq!(nether_base_material(y, 1.0), None);
        }
        for density in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(nether_base_material(31, density), None);
        }
    }

    #[test]
    fn java_noise_chunk_matches_nether_final_density() {
        let rows = include_str!("../../../tools/datagen/worldgen-nether-final-density-1.21.11.txt");
        assert_eq!(rows.lines().count(), 24);
        for row in rows.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("nether-final"));
            let seed = cells.next().unwrap().parse().unwrap();
            let block = std::array::from_fn(|_| cells.next().unwrap().parse().unwrap());
            let expected = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let actual = LegacyNetherDensity::from_seed(seed)
                .unwrap()
                .sample(block)
                .unwrap();
            assert_eq!(actual.to_bits(), expected, "{row}");
        }
        let density = LegacyNetherDensity::from_seed(0).unwrap();
        assert_eq!(density.sample([0, -1, 0]), None);
        assert_eq!(density.sample([0, 128, 0]), None);
        assert_eq!(density.sample([i32::MAX, 0, 0]), None);
        assert_eq!(density.sample([0, 0, i32::MAX]), None);
    }

    #[test]
    fn java_1_21_11_shifted_noise_router() {
        use crate::worldgen_octaves::NormalNoise;
        use crate::worldgen_random::XoroshiroRandom;

        let fixtures = include_str!("../../../tools/datagen/worldgen-shifted-noise-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 36);
        let layouts = [
            (0.25, [-2.0, 3.75], [0.125, -0.875]),
            (0.0734375, [0.3, 0.95], [-0.2625, -4.0]),
        ];
        for row in fixtures.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("shift"));
            let seed = cells.next().unwrap().parse().unwrap();
            let layout: usize = cells.next().unwrap().parse().unwrap();
            let x = cells.next().unwrap().parse().unwrap();
            let y = cells.next().unwrap().parse().unwrap();
            let z = cells.next().unwrap().parse().unwrap();
            let bits = u64::from_str_radix(cells.next().unwrap(), 16).unwrap();
            assert!(cells.next().is_none());
            let (scale, [x0, x1], [z0, z1]) = layouts[layout];
            let sx = YClampedGradient::new(-64, 320, x0, x1).unwrap().sample(y);
            let sz = YClampedGradient::new(-64, 320, z0, z1).unwrap().sample(y);
            let mut random = XoroshiroRandom::from_seed(seed);
            let noise = NormalNoise::new(&mut random, -5, &[0.0, 0.75, 0.0, 1.0, 0.0]).unwrap();
            let route = ShiftedNoise2d::new(scale).unwrap();
            assert_eq!(
                route.sample(&noise, [x, z], [sx, sz]).unwrap().to_bits(),
                bits,
                "{row}"
            );
        }
    }

    #[test]
    fn shifted_noise_validates_scale_and_additive_shifts() {
        use crate::worldgen_octaves::NormalNoise;
        use crate::worldgen_random::XoroshiroRandom;

        for scale in [-0.001, 4.001, f64::NAN, f64::INFINITY] {
            assert!(ShiftedNoise2d::new(scale).is_none());
        }
        let mut random = XoroshiroRandom::from_seed(72);
        let noise = NormalNoise::new(&mut random, -5, &[1.0]).unwrap();
        let zero = ShiftedNoise2d::new(0.0).unwrap();
        let shift = [-1.25, 2.5];
        assert_eq!(
            zero.sample(&noise, [i32::MIN, i32::MAX], shift),
            noise.sample(shift[0], 0.0, shift[1])
        );
        assert_eq!(zero.sample(&noise, [0, 0], [f64::NAN, 1.0]), None);
        assert_eq!(zero.sample(&noise, [0, 0], [0.0, -1_000_001.0]), None);
    }

    #[test]
    fn java_1_21_11_vertical_density_slides() {
        let fixtures = include_str!("../../../tools/datagen/worldgen-vertical-slide-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 45);
        let layouts = [
            ([-64, -40], [240, 256], [0.1171875, -0.078125], [-0.3125, 0.9375]),
            ([-64, -40], [304, 320], [0.4, -0.078125], [1.3, -0.25]),
            ([0, 24], [112, 128], [-0.55, 0.725], [-0.95, 1.7]),
        ];
        for row in fixtures.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("slide"));
            let i: usize = cells.next().unwrap().parse().unwrap();
            let y = cells.next().unwrap().parse().unwrap();
            let (bottom, top, target, [from, to]) = layouts[i];
            let source = YClampedGradient::new(-100, 420, from, to).unwrap().sample(y);
            assert_eq!(
                source.to_bits(),
                u64::from_str_radix(cells.next().unwrap(), 16).unwrap(),
                "{row}"
            );
            let output = VerticalSlide::new(bottom, top, target)
                .unwrap()
                .sample(y, source)
                .unwrap();
            assert_eq!(
                output.to_bits(),
                u64::from_str_radix(cells.next().unwrap(), 16).unwrap(),
                "{row}"
            );
            assert!(cells.next().is_none());
        }
    }

    #[test]
    fn vertical_slide_rejects_invalid_tapers_and_density() {
        assert!(VerticalSlide::new([0, 24], [23, 40], [1.0, -1.0]).is_none());
        assert!(VerticalSlide::new([4, 0], [24, 40], [1.0, -1.0]).is_none());
        assert!(VerticalSlide::new([0, 24], [40, 24], [1.0, -1.0]).is_none());
        assert!(VerticalSlide::new([0, 24], [24, 40], [0.0, -1.0]).is_none());
        assert!(VerticalSlide::new([0, 24], [24, 40], [1.0, f64::INFINITY]).is_none());
        let slide = VerticalSlide::new([0, 24], [24, 40], [1.0, -1.0]).unwrap();
        assert_eq!(slide.sample(24, f64::NAN), None);
        assert_eq!(slide.sample(24, 1_000_002.0), None);
    }

    #[test]
    fn java_1_21_11_density_cell_interpolation() {
        let vectors = include_str!("../../../tools/datagen/worldgen-density-cell-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        let corners = [
            [1.0e-10, -9.0, 4.0, 0.75, -0.3, 1.0e-6, -40.0, 0.125],
            [-0.0, 0.7, -1.25, 8.5, 23.0, -7.2, -3.0, 99.0],
        ];
        for row in vectors.lines() {
            let mut cells = row.split_ascii_whitespace();
            let index: usize = cells.next().unwrap().parse().unwrap();
            let width = cells.next().unwrap().parse().unwrap();
            let height = cells.next().unwrap().parse().unwrap();
            let size = DensityCellSize::new(width, height).unwrap();
            let cell = DensityCell::new(corners[index]).unwrap();
            for point in [
                [-1, -1, -1],
                [-5, -9, -3],
                [-4, -8, -4],
                [0, 0, 0],
                [1, 2, 3],
                [7, 15, 0],
                [-9, 127, -17],
                [i32::MIN, i32::MIN + 1, i32::MAX],
                [i32::MAX, i32::MAX, i32::MIN],
                [-16, -9, -8],
            ] {
                assert_eq!(
                    cell.sample_block(size, point).to_bits(),
                    u64::from_str_radix(cells.next().unwrap(), 16).unwrap(),
                    "{row}",
                );
            }
            assert!(cells.next().is_none());
        }
    }

    #[test]
    fn density_cells_reject_invalid_bounds_and_use_floor_coordinates() {
        assert!(DensityCellSize::new(0, 8).is_none());
        assert!(DensityCellSize::new(4, 5).is_none());
        assert!(DensityCell::new([f64::NAN; 8]).is_none());
        let cell = DensityCell::new([0.0; 8]).unwrap();
        assert_eq!(cell.sample([0.0, 0.0, 1.0001]), None);
        let size = DensityCellSize::new(4, 8).unwrap();
        assert_eq!(size.cell_of([-5, -9, -3]), [-2, -2, -1]);
        assert_eq!(size.fractions([-1, -1, -1]), [0.75, 0.875, 0.75]);
        let size = DensityCellSize::new(12, 16).unwrap();
        assert_eq!(
            size.cell_of([i32::MIN, i32::MIN + 1, i32::MAX]),
            [-178_956_971, -134_217_728, 178_956_970]
        );
    }

    #[test]
    fn java_1_21_11_density_range_choice_graph() {
        let fixtures = include_str!("../../../tools/datagen/worldgen-range-choice-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 18);
        let input = YClampedGradient::new(-64, 320, 1.5, -1.5).unwrap();
        let yes = YClampedGradient::new(-64, 320, -0.75, 0.9).unwrap();
        let no = YClampedGradient::new(-64, 320, 1.25, -0.375).unwrap();
        let range = RangeChoice::new(-0.5, 0.75).unwrap();
        for row in fixtures.lines() {
            let mut cells = row.split_ascii_whitespace();
            assert_eq!(cells.next(), Some("range"));
            let y = cells.next().unwrap().parse().unwrap();
            let selector = input.sample(y);
            assert_eq!(
                selector.to_bits(),
                u64::from_str_radix(cells.next().unwrap(), 16).unwrap(),
                "{row}"
            );
            let output = range
                .evaluate(selector, || squeeze(yes.sample(y)), || Some(no.sample(y)))
                .unwrap();
            assert_eq!(
                output.to_bits(),
                u64::from_str_radix(cells.next().unwrap(), 16).unwrap(),
                "{row}"
            );
            assert!(cells.next().is_none());
        }
    }

    #[test]
    fn range_choice_is_lazy_and_boundaries_are_exact() {
        assert!(RangeChoice::new(1.0, 1.0).is_none());
        assert!(RangeChoice::new(f64::NAN, 1.0).is_none());
        assert!(RangeChoice::new(0.0, 1_000_001.0).is_none());
        let range = RangeChoice::new(-0.5, 0.75).unwrap();
        assert_eq!(
            range.evaluate(-0.5, || Some(7), || panic!("outside branch")),
            Some(7)
        );
        assert_eq!(
            range.evaluate(0.75, || panic!("inside branch"), || Some(-13)),
            Some(-13)
        );
        assert_eq!(
            range.evaluate(0.0, || None, || panic!("no fallback")),
            None::<i32>
        );
        assert_eq!(
            range.evaluate(
                f64::NAN,
                || panic!("invalid selector"),
                || panic!("invalid selector")
            ),
            None::<i32>
        );
    }

    #[test]
    fn java_1_21_11_bounded_constant_spline() {
        let fixtures = include_str!("../../../tools/datagen/worldgen-spline-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 4);
        let layouts: [&[(f32, f32, f32)]; 4] = [
            &[(0.0, 0.0, 1.0), (1.0, 1.0, 1.0)],
            &[
                (-2.0, 0.75, -0.5),
                (-0.5, -1.0, 1.3),
                (0.4, 1.2, -0.7),
                (2.0, -0.25, 3.0),
            ],
            &[(0.25, 0.33333334, -0.75)],
            &[(-1.0, -0.0, -0.0), (0.0, 0.0, 0.0), (1.0, -0.0, 0.0)],
        ];
        for row in fixtures.lines() {
            let mut fields = row.split_ascii_whitespace();
            let index: usize = fields.next().unwrap().parse().unwrap();
            let knots: Vec<_> = layouts[index]
                .iter()
                .map(|&(at, value, derivative)| SplineKnot {
                    at,
                    value,
                    derivative,
                })
                .collect();
            let spline = ConstantSpline::new(&knots).unwrap();
            for x in [
                -6.0,
                -2.0,
                f32::from_bits(0xbf000001),
                -0.5,
                f32::from_bits(0xbeffffff),
                -0.3,
                -0.0,
                0.0,
                0.125,
                0.25,
                0.4,
                0.55,
                1.0,
                1.25,
                2.0,
                9.0,
            ] {
                assert_eq!(
                    spline.sample(x).unwrap().to_bits(),
                    u32::from_str_radix(fields.next().unwrap(), 16).unwrap(),
                    "layout {index} at {x}",
                );
            }
            assert!(fields.next().is_none());
        }
    }

    #[test]
    fn spline_refuses_invalid_layouts_and_queries() {
        let knot = SplineKnot {
            at: 0.0,
            value: 0.5,
            derivative: 1.0,
        };
        assert!(ConstantSpline::new(&[]).is_none());
        assert!(ConstantSpline::new(&[knot; 33]).is_none());
        assert!(ConstantSpline::new(&[knot, knot]).is_none());
        assert!(ConstantSpline::new(&[knot, SplineKnot { at: -1.0, ..knot }]).is_none());
        assert!(
            ConstantSpline::new(&[SplineKnot {
                derivative: f32::NAN,
                ..knot
            }])
            .is_none()
        );
        assert!(ConstantSpline::new(&[SplineKnot { value: 65.0, ..knot }]).is_none());
        let spline = ConstantSpline::new(&[knot]).unwrap();
        assert_eq!(spline.sample(1024.1), None);
        assert_eq!(spline.sample(f32::NAN), None);
    }

    #[test]
    fn java_1_21_11_density_gradient_and_squeeze() {
        let fixtures = include_str!("../../../tools/datagen/worldgen-density-1.21.11.txt");
        assert_eq!(fixtures.lines().count(), 99);
        let gradients = [
            (-64, 320, 1.5, -1.5),
            (12, 15, 0.9, -0.35),
            (-2032, 2031, -0.24, 2.4),
            (-80, 100, 0.2, 0.8),
        ];
        let bits = |word| u64::from_str_radix(word, 16).unwrap();
        for row in fixtures.lines() {
            let mut fields = row.split_ascii_whitespace();
            match fields.next().unwrap() {
                "grad" => {
                    let i: usize = fields.next().unwrap().parse().unwrap();
                    let y: i32 = fields.next().unwrap().parse().unwrap();
                    let (a, b, from, to) = gradients[i];
                    let sample = YClampedGradient::new(a, b, from, to).unwrap().sample(y);
                    assert_eq!(sample.to_bits(), bits(fields.next().unwrap()), "{row}");
                }
                "squeeze" => {
                    let input = f64::from_bits(bits(fields.next().unwrap()));
                    assert_eq!(
                        squeeze(input).unwrap().to_bits(),
                        bits(fields.next().unwrap()),
                        "{row}"
                    );
                }
                _ => panic!("unexpected fixture row {row}"),
            }
            assert!(fields.next().is_none());
        }
    }

    #[test]
    fn rejects_invalid_gradient_and_nonfinite_squeeze() {
        assert!(YClampedGradient::new(0, 0, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(1, 0, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(-2033, 0, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(0, 2080, 0.0, 1.0).is_none());
        assert!(YClampedGradient::new(0, 1, f64::NAN, 1.0).is_none());
        assert!(YClampedGradient::new(0, 1, 0.0, 65.0).is_none());
        assert_eq!(squeeze(f64::NAN), None);
        assert_eq!(squeeze(f64::INFINITY), None);
    }
}
