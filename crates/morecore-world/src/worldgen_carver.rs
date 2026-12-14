//! Offline start, origin, and tunnel ellipsoid primitives for the default Java 1.21.11 Nether carver.
//! These do not compute an excavated block mask or write world data.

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

fn mth_trig(angle: f32, offset: f64) -> f32 {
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
}
