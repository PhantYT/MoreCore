//! Offline start, origin, and tunnel ellipsoid primitives for the default Java 1.21.11 Nether carver.
//! These primitives can update an owned offline snapshot, never a running world or saved data.

use std::sync::OnceLock;

use morecore_types::ChunkPos;

use crate::worldgen_random::LegacyRandom;

const SOURCE_RADIUS: i32 = 8;
// All five default Nether biomes have the same sole 1.21.11 carver at index zero.
const NETHER_CAVE_PROBABILITY: f32 = 0.2;

#[derive(Clone, Debug)]
pub struct NetherCaveStart {
    pub source: ChunkPos,
    /// The source's random stream immediately after the successful start test.
    pub random: LegacyRandom,
}

/// Enumerate potential starts in Java's X-outer, Z-inner source order.
/// A start may ultimately carve nothing in the target, even when the source is the target.
/// Returns `None` if the search area does not fit signed chunk coordinates.
pub fn nether_cave_starts(seed: i64, target: ChunkPos) -> Option<Vec<NetherCaveStart>> {
    let x = target.x.checked_sub(SOURCE_RADIUS)?..=target.x.checked_add(SOURCE_RADIUS)?;
    let z = target.z.checked_sub(SOURCE_RADIUS)?..=target.z.checked_add(SOURCE_RADIUS)?;
    // Legacy WorldgenRandom.setLargeFeatureSeed uses two nextLong values, signed Java
    // multiplication with wrapping and XOR. The configured carver's list index is zero.
    let mut parent = LegacyRandom::from_seed(seed);
    let x_scale = parent.next_u64() as i64;
    let z_scale = parent.next_u64() as i64;
    let mut starts = Vec::new();
    for x in x {
        for z in z.clone() {
            let mixed = x_scale.wrapping_mul(i64::from(x)) ^ z_scale.wrapping_mul(i64::from(z)) ^ seed;
            let mut random = LegacyRandom::from_seed(mixed);
            if random.next_f32() <= NETHER_CAVE_PROBABILITY {
                starts.push(NetherCaveStart {
                    source: ChunkPos::new(x, z),
                    random,
                });
            }
        }
    }
    Some(starts)
}

/// A geometry request from an ordered cave start. These describe the
/// primitive, not any excavated blocks, tunnel recursion or later world stages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NetherCavePrimitive {
    Room {
        origin: [i32; 3],
        width: f32,
    },
    Tunnel {
        origin: [i32; 3],
        seed: u64,
        thickness: f32,
        yaw: f32,
        pitch: f32,
        steps: i32,
    },
}

/// Sample the ordered room and top-level tunnel inputs of one selected start.
/// The default Nether generator covers Y=0..128; the configured height provider
/// samples from 0 through 126. Fixed room scale is 0.5; fixed tunnel X/Y multipliers
/// are 1 and initial tunnel Y scale is 5. No terrain is actually carved here.
pub fn nether_cave_primitives(start: NetherCaveStart) -> Option<Vec<NetherCavePrimitive>> {
    let x0 = start.source.x.checked_mul(16)?;
    let z0 = start.source.z.checked_mul(16)?;
    x0.checked_add(15)?;
    z0.checked_add(15)?;
    let mut rng = start.random;
    let inner = rng.next_bounded(10)? + 1;
    let middle = rng.next_bounded(inner)? + 1;
    let systems = rng.next_bounded(middle)?;
    let mut primitives = Vec::new();
    for _ in 0..systems {
        let origin = [
            x0 + rng.next_bounded(16)?,
            rng.next_bounded(127)?,
            z0 + rng.next_bounded(16)?,
        ];
        let mut tunnels = 1;
        if rng.next_bounded(4)? == 0 {
            let width = 1.0 + rng.next_f32() * 6.0;
            primitives.push(NetherCavePrimitive::Room { origin, width });
            tunnels += rng.next_bounded(4)?;
        }
        for _ in 0..tunnels {
            let yaw = rng.next_f32() * std::f32::consts::TAU;
            let pitch = (rng.next_f32() - 0.5) / 4.0;
            let thickness = (rng.next_f32() * 2.0 + rng.next_f32()) * 2.0;
            // Four-chunk carver range: (4 * 2 - 1) * 16 = maximum raw steps.
            let steps = 112 - rng.next_bounded(28)?;
            primitives.push(NetherCavePrimitive::Tunnel {
                origin,
                seed: rng.next_u64(),
                thickness,
                yaw,
                pitch,
                steps,
            });
        }
    }
    Some(primitives)
}

/// One Java tunnel ellipsoid request, before block bounds or replaceability checks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetherTunnelEllipsoid {
    pub center: [f64; 3],
    pub horizontal_radius: f64,
    pub vertical_radius: f64,
}

const MTH_TRIG_INDEX_SCALE: f64 = 10_430.378_350_470_453;

fn mth_trig_table() -> &'static [f32] {
    static TABLE: OnceLock<Box<[f32]>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..65_536)
            .map(|index| (f64::from(index) / MTH_TRIG_INDEX_SCALE).sin() as f32)
            .collect()
    })
}

pub(crate) fn mth_trig(angle: f32, offset: f64) -> f32 {
    let index = (f64::from(angle) * MTH_TRIG_INDEX_SCALE + offset) as i64;
    mth_trig_table()[(index & 65_535) as usize]
}

#[derive(Clone, Copy)]
struct TunnelCursor {
    center: [f64; 3],
    seed: u64,
    thickness: f32,
    yaw: f32,
    pitch: f32,
    end_step: i32,
    first_step: i32,
    y_scale: f64,
}

/// Trace an offline top-level tunnel's bounded Vanilla path, including its potential
/// pair of narrower children in depth-first order. The output is only requests that
/// reached the native ellipsoid callback; it is not a block mask or modified world.
pub fn nether_tunnel_ellipsoids(
    target: ChunkPos,
    primitive: NetherCavePrimitive,
) -> Option<Vec<NetherTunnelEllipsoid>> {
    let NetherCavePrimitive::Tunnel {
        origin,
        seed,
        thickness,
        yaw,
        pitch,
        steps,
    } = primitive
    else {
        return None;
    };
    if !(2..=112).contains(&steps)
        || !(0.0..=6.0).contains(&thickness)
        || !(0.0..=std::f32::consts::TAU).contains(&yaw)
        || !(-0.125..=0.125).contains(&pitch)
    {
        return None;
    }
    let middle = |chunk: i32| Some(f64::from(chunk.checked_mul(16)?.checked_add(8)?));
    let target_middle = [middle(target.x)?, middle(target.z)?];
    let root = TunnelCursor {
        center: origin.map(f64::from),
        seed,
        thickness,
        yaw,
        pitch,
        end_step: steps,
        first_step: 0,
        y_scale: 5.0,
    };
    let mut ellipsoids = Vec::new();
    collect_tunnel_ellipsoids(root, target_middle, &mut ellipsoids);
    Some(ellipsoids)
}

fn collect_tunnel_ellipsoids(
    mut path: TunnelCursor,
    target_middle: [f64; 2],
    ellipsoids: &mut Vec<NetherTunnelEllipsoid>,
) {
    let mut rng = LegacyRandom::from_seed(path.seed as i64);
    // The validated root length is inherited unchanged by the children.
    let branch_at = rng
        .next_bounded(path.end_step / 2)
        .expect("validated tunnel length")
        + path.end_step / 4;
    let gentle_pitch = rng.next_bounded(6) == Some(0);
    let (mut yaw_delta, mut pitch_delta) = (0.0, 0.0);
    for step in path.first_step..path.end_step {
        // Vanilla rounds the angle and the sine-times-thickness to binary32 before
        // accumulating positions and computing the radii in binary64.
        let angle = std::f32::consts::PI * step as f32 / path.end_step as f32;
        let horizontal_radius = 1.5 + f64::from(mth_trig(angle, 0.0) * path.thickness);
        let vertical_radius = horizontal_radius * path.y_scale;
        let cos_pitch = mth_trig(path.pitch, 16_384.0);
        path.center[0] += f64::from(mth_trig(path.yaw, 16_384.0) * cos_pitch);
        path.center[1] += f64::from(mth_trig(path.pitch, 0.0));
        path.center[2] += f64::from(mth_trig(path.yaw, 0.0) * cos_pitch);

        path.pitch *= if gentle_pitch { 0.92 } else { 0.7 };
        path.pitch += pitch_delta * 0.1;
        path.yaw += yaw_delta * 0.1;
        pitch_delta *= 0.9;
        yaw_delta *= 0.75;
        pitch_delta += (rng.next_f32() - rng.next_f32()) * rng.next_f32() * 2.0;
        yaw_delta += (rng.next_f32() - rng.next_f32()) * rng.next_f32() * 4.0;

        if step == branch_at && path.thickness > 1.0 {
            for offset in [-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2] {
                let child = TunnelCursor {
                    seed: rng.next_u64(),
                    // Each child has thickness <= 1, so this bounded branch cannot recurse further.
                    thickness: rng.next_f32() * 0.5 + 0.5,
                    yaw: path.yaw + offset,
                    pitch: path.pitch / 3.0,
                    first_step: step,
                    y_scale: 1.0,
                    ..path
                };
                collect_tunnel_ellipsoids(child, target_middle, ellipsoids);
            }
            return;
        }
        if rng.next_bounded(4) == Some(0) {
            continue;
        }
        let dx = path.center[0] - target_middle[0];
        let dz = path.center[2] - target_middle[1];
        let remaining = f64::from(path.end_step - step);
        let reach = f64::from(path.thickness + 2.0 + 16.0);
        if dx * dx + dz * dz - remaining * remaining > reach * reach {
            return;
        }
        ellipsoids.push(NetherTunnelEllipsoid {
            center: path.center,
            horizontal_radius,
            vertical_radius,
        });
    }
}

const NETHER_LOGICAL_CELLS: usize = 16 * 128 * 16;

/// The visitation mask of one fresh, non-upgrading Nether chunk, before material replacement.
#[derive(Clone, Debug)]
pub struct NetherCarveMask {
    target: ChunkPos,
    words: [u64; NETHER_LOGICAL_CELLS / 64],
}

impl NetherCarveMask {
    pub fn new(target: ChunkPos) -> Self {
        Self {
            target,
            words: [0; NETHER_LOGICAL_CELLS / 64],
        }
    }

    /// Check the native ordinal: x in bits 0–3, z in 4–7 and y in 8–14.
    pub fn contains(&self, ordinal: u16) -> bool {
        let index = usize::from(ordinal);
        self.words
            .get(index / 64)
            .is_some_and(|word| word & (1 << (index % 64)) != 0)
    }

    /// Set a native ordinal, returning whether it was newly visited; outside the mask returns None.
    pub fn mark(&mut self, ordinal: u16) -> Option<bool> {
        let index = usize::from(ordinal);
        let word = self.words.get_mut(index / 64)?;
        let bit = 1 << (index % 64);
        let new = *word & bit == 0;
        *word |= bit;
        Some(new)
    }
}

/// Visit previously unmasked local block ordinals in native X/Z/descending-Y order.
/// Geometry is scoped to Java 1.21.11's default Nether carving context, floor and
/// fresh-chunk bounds. An ordinal is marked before the caller decides whether to replace it.
/// This routine only changes its separate visitation mask, never terrain.
pub fn visit_nether_ellipsoid_cells(
    mask: &mut NetherCarveMask,
    ellipsoid: NetherTunnelEllipsoid,
    mut visit: impl FnMut(u16),
) -> Option<()> {
    let [cx, cy, cz] = ellipsoid.center;
    let (hr, vr) = (ellipsoid.horizontal_radius, ellipsoid.vertical_radius);
    if !ellipsoid.center.iter().all(|value| value.is_finite())
        || !(hr > 0.0 && hr <= 64.0 && vr > 0.0 && vr <= 64.0)
    {
        return None;
    }
    let x0 = mask.target.x.checked_mul(16)?;
    let z0 = mask.target.z.checked_mul(16)?;
    let mx = f64::from(x0.checked_add(8)?);
    let mz = f64::from(z0.checked_add(8)?);
    let limit = 16.0 + hr * 2.0;
    if (cx - mx).abs() > limit || (cz - mz).abs() > limit {
        return Some(());
    }
    let local_bounds = |center: f64, block: i32| {
        let start = ((center - hr).floor() as i64 - i64::from(block) - 1).max(0);
        let end = ((center + hr).floor() as i64 - i64::from(block)).min(15);
        start..=end
    };
    // Native loops from inclusive max down to exclusive min. Vanilla's fresh-chunk
    // ceiling keeps seven blocks clear beneath max generation Y=127.
    let min_y = ((cy - vr).floor() as i32).saturating_sub(1).max(1);
    let max_y = ((cy + vr).floor() as i32).saturating_add(1).min(120);
    let zs = local_bounds(cz, z0);
    for x in local_bounds(cx, x0) {
        let nx = (f64::from(x0) + x as f64 + 0.5 - cx) / hr;
        let xx = nx * nx;
        for z in zs.clone() {
            let nz = (f64::from(z0) + z as f64 + 0.5 - cz) / hr;
            let zz = nz * nz;
            if xx + zz >= 1.0 {
                continue;
            }
            for y in (min_y.saturating_add(1)..=max_y).rev() {
                let ny = (f64::from(y) - 0.5 - cy) / vr;
                if ny <= f64::from(-0.7_f32) || xx + ny * ny + zz >= 1.0 {
                    continue;
                }
                let ordinal = (x as u16) | ((z as u16) << 4) | ((y as u16) << 8);
                if mask.mark(ordinal).expect("bounded native mask index") {
                    visit(ordinal);
                }
            }
        }
    }
    Some(())
}

fn valid_offline_nether_carving_input(chunk: &crate::Chunk) -> bool {
    chunk.dimension() == morecore_types::Dimension::Nether
        && chunk.min_y() == 0
        && chunk.height() == 128
        && chunk.block_light().iter().all(|layer| layer.is_dark())
}

/// Apply one default Nether ellipsoid to an owned, unlit 128-block snapshot, before extending
/// its wire envelope or computing light. Uses the exact canonical Java 1.21.11 replacement tag.
/// The floor (Y <= 31) becomes source lava; changed blocks above become cave air.
/// Returns no result and leaves both arguments unchanged for an incompatible snapshot.
pub fn carve_offline_nether_ellipsoid(
    chunk: &mut crate::Chunk,
    mask: &mut NetherCarveMask,
    ellipsoid: NetherTunnelEllipsoid,
) -> Option<usize> {
    use morecore_data::{BlockState, block_tag};
    if chunk.pos() != mask.target || !valid_offline_nether_carving_input(chunk) {
        return None;
    }
    let replaceable = block_tag("nether_carver_replaceables")?;
    let lava = BlockState::parse("lava[level=0]")?;
    let air = BlockState::default_of("cave_air")?;
    let mut changed = 0;
    visit_nether_ellipsoid_cells(mask, ellipsoid, |ordinal| {
        let (x, y, z) = (
            i32::from(ordinal & 15),
            i32::from(ordinal >> 8),
            i32::from((ordinal >> 4) & 15),
        );
        if replaceable
            .binary_search(&chunk.block(x, y, z).block_id())
            .is_ok()
        {
            chunk
                .set_block_deferred_light(x, y, z, if y <= 31 { lava } else { air })
                .expect("bounded offline Nether snapshot");
            changed += 1;
        }
    })?;
    Some(changed)
}

/// One fresh offline Nether snapshot after the default carver, before extra generation stages.
#[derive(Debug)]
pub struct OfflineCarvedNether {
    pub chunk: crate::Chunk,
    pub source_starts: usize,
    pub visited_cells: u32,
    pub mask: NetherCarveMask,
}

/// Produce one seeded Nether snapshot through surfaces and the default native carver order.
/// The result has no computed lighting, structures, features, or disk/runtime integration.
/// Any unsupported surface or out-of-bounds origin rejects the entire staged chunk.
pub fn stage_carved_nether_chunk(seed: i64, target: ChunkPos) -> Option<OfflineCarvedNether> {
    let chunk =
        crate::worldgen_density::SeededDryNether::from_seed(seed)?.stage_mixed_supported_surface(target)?;
    carve_offline_nether_surface(seed, chunk)
}

/// Run the complete default carver on an already staged, owned surface snapshot.
/// A coordinator can stage terrain once, pass it here before lighting, and use
/// the returned native mask for subsequent decisions. The supplied snapshot must
/// be fresh (no prior carver pass); this API does not authenticate its provenance.
pub fn carve_offline_nether_surface(seed: i64, mut chunk: crate::Chunk) -> Option<OfflineCarvedNether> {
    if !valid_offline_nether_carving_input(&chunk) {
        return None;
    }
    let target = chunk.pos();
    let starts = nether_cave_starts(seed, target)?;
    let source_starts = starts.len();
    let mut mask = NetherCarveMask::new(target);
    for start in starts {
        for primitive in nether_cave_primitives(start)? {
            match primitive {
                NetherCavePrimitive::Room { origin, width } => {
                    let mut center = origin.map(f64::from);
                    center[0] += 1.0;
                    let horizontal_radius =
                        1.5 + f64::from(mth_trig(std::f32::consts::FRAC_PI_2, 0.0) * width);
                    carve_offline_nether_ellipsoid(
                        &mut chunk,
                        &mut mask,
                        NetherTunnelEllipsoid {
                            center,
                            horizontal_radius,
                            vertical_radius: horizontal_radius * 0.5,
                        },
                    )?;
                }
                NetherCavePrimitive::Tunnel { .. } => {
                    for ellipsoid in nether_tunnel_ellipsoids(target, primitive)? {
                        carve_offline_nether_ellipsoid(&mut chunk, &mut mask, ellipsoid)?;
                    }
                }
            }
        }
    }
    chunk.compact();
    let visited_cells = mask.words.iter().map(|word| word.count_ones()).sum();
    Some(OfflineCarvedNether {
        chunk,
        source_starts,
        visited_cells,
        mask,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_order_and_post_trigger_state_match_native_nether_carver() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-carver-starts-1.21.11.txt");
        assert_eq!(vectors.lines().count(), 4);
        for row in vectors.lines() {
            let mut fields = row.split_ascii_whitespace();
            let seed = fields.next().unwrap().parse().unwrap();
            let x = fields.next().unwrap().parse().unwrap();
            let z = fields.next().unwrap().parse().unwrap();
            let n = fields.next().unwrap().parse::<usize>().unwrap();
            let starts = nether_cave_starts(seed, ChunkPos::new(x, z)).unwrap();
            assert_eq!(starts.len(), n);
            assert!((1..289).contains(&n));
            for mut start in starts {
                let source = start.source;
                let first = start.random.next_u64();
                assert_eq!(
                    fields.next().unwrap(),
                    format!("{},{},{first:016x}", source.x, source.z)
                );
            }
            assert!(fields.next().is_none());
        }
        assert!(nether_cave_starts(0, ChunkPos::new(i32::MAX, 0)).is_none());
        assert!(nether_cave_starts(0, ChunkPos::new(0, i32::MIN)).is_none());
    }

    #[test]
    fn initial_nether_cave_origins_and_primitives_match_native_java_callbacks() {
        use std::fmt::Write as _;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-carver-origins-1.21.11.txt");
        let mut actual = String::new();
        let mut room_count = 0;
        let mut tunnel_count = 0;
        let mut empty_starts = 0;
        for (seed, x, z) in [
            (0, 0, -16),
            (-1, -4, 7),
            (i64::MIN, -1_874_998, 1_874_998),
            (i64::MAX, 1_874_998, -1_874_998),
        ] {
            writeln!(actual, "target {seed} {x} {z}").unwrap();
            let candidates = nether_cave_starts(seed, ChunkPos::new(x, z)).unwrap();
            assert!(candidates.len() >= 12);
            for start in candidates.into_iter().take(12) {
                writeln!(actual, "start {} {}", start.source.x, start.source.z).unwrap();
                let primitives = nether_cave_primitives(start).unwrap();
                empty_starts += usize::from(primitives.is_empty());
                for primitive in primitives {
                    match primitive {
                        NetherCavePrimitive::Room {
                            origin: [x, y, z],
                            width,
                        } => {
                            room_count += 1;
                            writeln!(actual, "room {x} {y} {z} {:08x}", width.to_bits()).unwrap();
                        }
                        NetherCavePrimitive::Tunnel {
                            origin: [x, y, z],
                            seed,
                            thickness,
                            yaw,
                            pitch,
                            steps,
                        } => {
                            tunnel_count += 1;
                            writeln!(
                                actual,
                                "tunnel {x} {y} {z} {seed:016x} {:08x} {:08x} {:08x} {steps}",
                                thickness.to_bits(),
                                yaw.to_bits(),
                                pitch.to_bits()
                            )
                            .unwrap();
                        }
                    }
                }
            }
        }
        assert!(empty_starts > 0 && room_count > 0 && tunnel_count > 0);
        assert_eq!(actual, vectors);
        assert!(
            nether_cave_primitives(NetherCaveStart {
                source: ChunkPos::new(i32::MAX, 0),
                random: LegacyRandom::from_seed(0)
            })
            .is_none()
        );
    }

    #[test]
    fn nether_tunnel_ellipsoid_progression_matches_native_java_callback_bits() {
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-tunnel-path-1.21.11.txt");
        let mut lines = vectors.lines();
        let trig_digest = mth_trig_table()
            .iter()
            .fold(0xcbf2_9ce4_8422_2325_u64, |h, sample| {
                (h ^ u64::from(sample.to_bits())).wrapping_mul(0x0100_0000_01b3)
            });
        assert_eq!(lines.next().unwrap(), format!("trig {trig_digest:016x}"));

        for (expected_count, expected_children) in [(38, 0), (53, 0), (89, 56), (13, 0), (0, 0)] {
            let mut input = lines.next().unwrap().split_ascii_whitespace();
            assert_eq!(input.next(), Some("path"));
            let seed = input.next().unwrap().parse::<i64>().unwrap() as u64;
            let target = ChunkPos::new(
                input.next().unwrap().parse().unwrap(),
                input.next().unwrap().parse().unwrap(),
            );
            let origin = std::array::from_fn(|_| input.next().unwrap().parse().unwrap());
            let mut float = || f32::from_bits(u32::from_str_radix(input.next().unwrap(), 16).unwrap());
            let [thickness, yaw, pitch] = [float(), float(), float()];
            let steps = input.next().unwrap().parse().unwrap();
            assert!(input.next().is_none());
            let primitive = NetherCavePrimitive::Tunnel {
                origin,
                seed,
                thickness,
                yaw,
                pitch,
                steps,
            };
            let path = nether_tunnel_ellipsoids(target, primitive).unwrap();
            assert_eq!(path.len(), expected_count);
            assert_eq!(
                path.iter()
                    .filter(|sample| sample.horizontal_radius.to_bits() == sample.vertical_radius.to_bits())
                    .count(),
                expected_children
            );
            for ellipsoid in path {
                let [x, y, z] = ellipsoid.center.map(f64::to_bits);
                let horizontal = ellipsoid.horizontal_radius.to_bits();
                let vertical = ellipsoid.vertical_radius.to_bits();
                assert_eq!(
                    lines.next().unwrap(),
                    format!("ellipsoid {x:016x} {y:016x} {z:016x} {horizontal:016x} {vertical:016x}")
                );
            }
            assert_eq!(lines.next().unwrap(), format!("end {expected_count}"));
        }
        assert!(lines.next().is_none());
        assert!(
            nether_tunnel_ellipsoids(
                ChunkPos::new(0, 0),
                NetherCavePrimitive::Room {
                    origin: [0; 3],
                    width: 2.0
                }
            )
            .is_none()
        );
        assert!(
            nether_tunnel_ellipsoids(
                ChunkPos::new(0, 0),
                NetherCavePrimitive::Tunnel {
                    origin: [0; 3],
                    seed: 0,
                    thickness: 1.0,
                    yaw: f32::NAN,
                    pitch: 0.0,
                    steps: 112
                }
            )
            .is_none()
        );
    }

    #[test]
    fn nether_ellipsoid_visitation_and_mask_match_native_scratch_carving() {
        use std::fmt::Write as _;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-tunnel-mask-1.21.11.txt");
        const SEED_MASK_ORDINAL: u16 = 8 | (8 << 4) | (31 << 8);

        fn report_sweep(
            output: &mut String,
            label: &str,
            mask: &mut NetherCarveMask,
            ellipsoids: impl IntoIterator<Item = NetherTunnelEllipsoid>,
            chunk: &mut crate::Chunk,
        ) {
            let (mut visited, mut lava, mut air, mut unchanged) = (0, 0, 0, 0);
            let mut digest = 0xcbf2_9ce4_8422_2325_u64;
            let mut material_digest = digest;
            let mut independent_mask = mask.clone();
            let mut changes = 0;
            for ellipsoid in ellipsoids {
                changes += carve_offline_nether_ellipsoid(chunk, mask, ellipsoid).unwrap();
                visit_nether_ellipsoid_cells(&mut independent_mask, ellipsoid, |ordinal| {
                    visited += 1;
                    digest = (digest ^ u64::from(ordinal)).wrapping_mul(0x0100_0000_01b3);
                    let (x, y, z) = (ordinal & 15, ordinal >> 8, (ordinal >> 4) & 15);
                    assert!((2..=120).contains(&y));
                    assert_ne!(ordinal, SEED_MASK_ORDINAL);
                    // Material classification is only for the deliberately small fixture,
                    // not a claim about runtime tags or replacement implementation.
                    let result = if (x * 17 + y * 13 + z * 7) % 19 < 4 {
                        unchanged += 1;
                        0
                    } else if y <= 31 {
                        lava += 1;
                        1
                    } else {
                        air += 1;
                        2
                    };
                    material_digest = (material_digest ^ ((u64::from(ordinal) << 2) | result))
                        .wrapping_mul(0x0100_0000_01b3);
                })
                .unwrap();
            }
            assert_eq!(changes, lava + air);
            let changed = changes > 0;
            writeln!(
                output,
                "sweep {label} {visited} {digest:016x} {material_digest:016x} {lava} {air} {unchanged} {changed}"
            )
            .unwrap();
        }

        fn report_mask(output: &mut String, mask: &NetherCarveMask) {
            let mut runs = Vec::new();
            let mut count = 0;
            let mut i = 0;
            while i < NETHER_LOGICAL_CELLS as u16 {
                if !mask.contains(i) {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < NETHER_LOGICAL_CELLS as u16 && mask.contains(i) {
                    i += 1;
                }
                runs.push(format!("{start}:{}", i - start));
                count += i - start;
            }
            writeln!(output, "mask {count} {}", runs.join(",")).unwrap();
        }

        const KINDS: [&str; 9] = [
            "bedrock",
            "glass",
            "air",
            "lava",
            "basalt",
            "warped_nylium",
            "soul_sand",
            "netherrack",
            "cave_air",
        ];
        fn sample(target: ChunkPos) -> crate::Chunk {
            let mut chunk =
                crate::Chunk::new_in_dimension(target, 0, 128, 0, morecore_types::Dimension::Nether);
            let states = KINDS.map(|name| morecore_data::BlockState::default_of(name).unwrap());
            for y in 0..128 {
                for z in 0..16 {
                    for x in 0..16 {
                        let kind = ((x * 17 + y * 13 + z * 7) % 19).min(7) as usize;
                        chunk.set_block_deferred_light(x, y, z, states[kind]).unwrap();
                    }
                }
            }
            chunk
        }
        fn report_terrain(output: &mut String, chunk: &crate::Chunk) {
            let mut hash = 0xcbf2_9ce4_8422_2325_u64;
            for y in 0..128 {
                for z in 0..16 {
                    for x in 0..16 {
                        let name = chunk.block(x, y, z).block().name;
                        let kind = KINDS.iter().position(|&k| k == name).unwrap();
                        hash = (hash ^ kind as u64).wrapping_mul(0x0100_0000_01b3);
                    }
                }
            }
            writeln!(output, "terrain {hash:016x}").unwrap();
        }
        let mut output = String::new();
        let mut names = morecore_data::block_tag("nether_carver_replaceables")
            .unwrap()
            .iter()
            .map(|&id| morecore_data::BLOCKS[usize::from(id)].name)
            .collect::<Vec<_>>();
        names.sort_unstable();
        writeln!(output, "tag {}", names.join(",")).unwrap();
        let mut chunk = sample(ChunkPos::new(-1, 2));
        let mut mask = NetherCarveMask::new(ChunkPos::new(-1, 2));
        assert_eq!(mask.mark(SEED_MASK_ORDINAL), Some(true));
        assert_eq!(mask.mark(u16::MAX), None);
        for (label, x, y, z, hr, vr) in [
            ("floor", 2.5, 2.0, 1.5, 5.0, 12.0),
            ("waterline", 8.5, 33.0, 8.5, 4.0, 6.0),
            ("overlap", 10.0, 32.5, 9.0, 4.0, 6.0),
            ("duplicate", 10.0, 32.5, 9.0, 4.0, 6.0),
            ("roof", 14.5, 121.0, 14.5, 5.0, 12.0),
            ("cull", 200.0, 60.0, 8.5, 3.0, 10.0),
        ] {
            report_sweep(
                &mut output,
                label,
                &mut mask,
                [NetherTunnelEllipsoid {
                    center: [-16.0 + x, y, 32.0 + z],
                    horizontal_radius: hr,
                    vertical_radius: vr,
                }],
                &mut chunk,
            );
        }
        report_mask(&mut output, &mask);
        report_terrain(&mut output, &chunk);

        let target = ChunkPos::new(1_874_998, -1_874_998);
        let mut mask = NetherCarveMask::new(target);
        mask.mark(SEED_MASK_ORDINAL).unwrap();
        let path = nether_tunnel_ellipsoids(
            target,
            NetherCavePrimitive::Tunnel {
                origin: [29_999_975, 40, -29_999_965],
                seed: 0x7fff_0000_0000_0032,
                thickness: f32::from_bits(0x4093_3333),
                yaw: f32::from_bits(0x3f19_999a),
                pitch: f32::from_bits(0x3dcc_cccd),
                steps: 90,
            },
        )
        .unwrap();
        let mut chunk = sample(target);
        report_sweep(&mut output, "path", &mut mask, path, &mut chunk);
        report_mask(&mut output, &mask);
        report_terrain(&mut output, &chunk);
        assert_eq!(output, vectors);
    }

    #[test]
    fn staged_seeded_nether_post_carver_matches_native_java() {
        use crate::HeightmapKind;
        use morecore_data::biome_by_name;
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-carved-surface-1.21.11.txt");
        let ids = [
            "nether_wastes",
            "crimson_forest",
            "warped_forest",
            "basalt_deltas",
            "soul_sand_valley",
        ]
        .map(|name| biome_by_name(name).unwrap());
        let kinds = [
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
            "cave_air",
        ];
        let hash = |h: u64, v: usize| (h ^ v as u64).wrapping_mul(0x0100_0000_01b3);
        let mut caves = 0;
        assert_eq!(vectors.lines().count(), 3);
        for row in vectors.lines() {
            let f: Vec<_> = row.split_ascii_whitespace().collect();
            let pos = ChunkPos::new(f[1].parse().unwrap(), f[2].parse().unwrap());
            let seed = f[0].parse().unwrap();
            let surface = crate::worldgen_density::SeededDryNether::from_seed(seed)
                .unwrap()
                .stage_mixed_supported_surface(pos)
                .unwrap();
            let result = carve_offline_nether_surface(seed, surface.clone()).unwrap();
            assert_eq!(
                result.visited_cells as usize,
                (0..32_768_u16)
                    .filter(|ordinal| result.mask.contains(*ordinal))
                    .count(),
            );
            for y in 0..128 {
                for z in 0..16 {
                    for x in 0..16 {
                        if !result.mask.contains((x | (z << 4) | (y << 8)) as u16) {
                            assert_eq!(result.chunk.block(x, y, z), surface.block(x, y, z));
                        }
                    }
                }
            }
            assert!(
                carve_offline_nether_surface(seed, surface.into_unlit_nether_envelope().unwrap()).is_none()
            );
            assert!(carve_offline_nether_surface(seed, crate::Chunk::new(pos, 0, 128, 0)).is_none());
            assert_eq!(result.source_starts, f[6].parse::<usize>().unwrap());
            assert_eq!(result.visited_cells, f[7].parse::<u32>().unwrap());
            let chunk = result.chunk.into_unlit_nether_envelope().unwrap();
            let mut digests = [0xcbf2_9ce4_8422_2325_u64; 3];
            let mut counts = [0; 14];
            for z in 0..16 {
                for x in 0..16 {
                    for y in 0..256 {
                        let id = kinds
                            .iter()
                            .position(|&kind| kind == chunk.block(x, y, z).block().name)
                            .unwrap();
                        counts[id] += 1;
                        digests[0] = hash(digests[0], id);
                    }
                    for kind in [
                        HeightmapKind::WorldSurface,
                        HeightmapKind::OceanFloor,
                        HeightmapKind::MotionBlocking,
                    ] {
                        digests[1] = hash(digests[1], chunk.height_at(kind, x, z) as usize);
                    }
                }
            }
            for y in 0..64 {
                for z in 0..4 {
                    for x in 0..4 {
                        let id = ids
                            .iter()
                            .position(|&id| id == chunk.biome(x * 4, y * 4, z * 4))
                            .unwrap();
                        digests[2] = hash(digests[2], id);
                    }
                }
            }
            caves += counts[13];
            assert_eq!(
                digests,
                std::array::from_fn(|i| u64::from_str_radix(f[i + 3], 16).unwrap()),
                "{row}"
            );
            assert_eq!(
                counts.as_slice(),
                f[8..]
                    .iter()
                    .map(|n| n.parse::<usize>().unwrap())
                    .collect::<Vec<_>>()
            );
        }
        assert!(caves > 0);
    }
}
