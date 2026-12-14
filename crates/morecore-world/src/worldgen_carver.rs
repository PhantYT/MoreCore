//! Start streams for the default Java 1.21.11 Nether cave carver.
//! This is an offline primitive, not the caves' geometry or a write to world data.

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
}
