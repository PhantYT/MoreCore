//! Bounded offline Java 1.21.11 configured magma ore planning.

use std::collections::HashSet;

use morecore_data::BlockState;

use crate::worldgen_random::LegacyRandom;

/// Plan one default Java 1.21.11 configured magma ore vein (size 33).
/// The provided heightmap is OCEAN_FLOOR_WG. No output is committed; unavailable
/// input returns None without advancing the caller's RNG. The simulated world has
/// build bounds [0,128); this adapter does not schedule placement or run decoration.
pub fn plan_nether_magma_ore(
    origin: [i32; 3],
    random: &mut LegacyRandom,
    mut ocean_floor: impl FnMut(i32, i32) -> Option<i32>,
    mut writable: impl FnMut([i32; 3]) -> Option<bool>,
    mut read: impl FnMut([i32; 3]) -> Option<BlockState>,
) -> Option<Vec<[i32; 3]>> {
    const SIZE: usize = 33;
    const SPREAD: f64 = 33.0 / 8.0;
    const WIDTH: i32 = 16;
    const HEIGHT: i32 = 10;
    let [x, y, z] = origin;
    if !(0..128).contains(&y) {
        return None;
    }
    let base_x = x.checked_sub(8)?;
    let base_y = y - 5;
    let base_z = z.checked_sub(8)?;
    // Include a guard for the upper end of both the gate and ellipsoid iteration.
    x.checked_add(9)?;
    z.checked_add(9)?;
    if !writable(origin)? {
        return Some(Vec::new());
    }
    let mut rng = random.clone();
    let angle = f64::from(rng.next_f32() * std::f32::consts::PI);
    let dx = angle.sin() * SPREAD;
    let dz = angle.cos() * SPREAD;
    let a = [
        f64::from(x) + dx,
        f64::from(y + rng.next_bounded(3)? - 2),
        f64::from(z) + dz,
    ];
    let b = [
        f64::from(x) - dx,
        f64::from(y + rng.next_bounded(3)? - 2),
        f64::from(z) - dz,
    ];

    let mut available = false;
    'floor: for x in base_x..=base_x + WIDTH {
        for z in base_z..=base_z + WIDTH {
            if base_y <= ocean_floor(x, z)? {
                available = true;
                break 'floor;
            }
        }
    }
    if !available {
        *random = rng;
        return Some(Vec::new());
    }

    let mut spheres: [([f64; 3], f64); SIZE] = std::array::from_fn(|i| {
        let factor = i as f32 / SIZE as f32;
        let t = f64::from(factor);
        let center = std::array::from_fn(|axis| a[axis] + t * (b[axis] - a[axis]));
        let amplitude = rng.next_f64() * SIZE as f64 / 16.0;
        let sine = crate::worldgen_carver::mth_trig(std::f32::consts::PI * factor, 0.0);
        (center, (f64::from(sine + 1.0) * amplitude + 1.0) / 2.0)
    });
    for i in 0..SIZE - 1 {
        if spheres[i].1 <= 0.0 {
            continue;
        }
        for j in i + 1..SIZE {
            if spheres[j].1 <= 0.0 {
                continue;
            }
            let (a, ar) = spheres[i];
            let (b, br) = spheres[j];
            let [dx, dy, dz] = std::array::from_fn(|axis| a[axis] - b[axis]);
            let dr = ar - br;
            if dr * dr > dx * dx + dy * dy + dz * dz {
                spheres[if dr > 0.0 { j } else { i }].1 = -1.0;
            }
        }
    }

    let mut visited = HashSet::new();
    let mut writes = Vec::new();
    for ([cx, cy, cz], radius) in spheres {
        if radius < 0.0 {
            continue;
        }
        let x0 = base_x.max((cx - radius).floor() as i32);
        let y0 = base_y.max((cy - radius).floor() as i32);
        let z0 = base_z.max((cz - radius).floor() as i32);
        let x1 = x0.max((cx + radius).floor() as i32);
        let y1 = y0.max((cy + radius).floor() as i32);
        let z1 = z0.max((cz + radius).floor() as i32);
        for x in x0..=x1 {
            let dx = (f64::from(x) + 0.5 - cx) / radius;
            if dx * dx >= 1.0 {
                continue;
            }
            for y in y0..=y1 {
                let dy = (f64::from(y) + 0.5 - cy) / radius;
                let horizontal = dx * dx + dy * dy;
                if horizontal >= 1.0 {
                    continue;
                }
                for z in z0..=z1 {
                    let dz = (f64::from(z) + 0.5 - cz) / radius;
                    if horizontal + dz * dz >= 1.0 || !(0..128).contains(&y) {
                        continue;
                    }
                    // Match Java's exact bit-set flattening and mark before the write guard.
                    let index = x - base_x + (y - base_y) * WIDTH + (z - base_z) * WIDTH * HEIGHT;
                    let at = [x, y, z];
                    if visited.insert(index) && writable(at)? && read(at)?.block().name == "netherrack" {
                        // This configuration has zero air-exposure discard chance;
                        // native does not check neighbors or draw a random value.
                        writes.push(at);
                    }
                }
            }
        }
    }
    *random = rng;
    Some(writes)
}

#[cfg(test)]
mod magma_tests {
    use super::*;
    use std::fmt::Write;

    #[test]
    fn configured_nether_magma_ore_matches_native_visit_order_and_rng() {
        let rock = BlockState::default_of("netherrack").unwrap();
        let basalt = BlockState::default_of("basalt").unwrap();
        let vectors = include_str!("../../../tools/datagen/worldgen-nether-magma-ore-1.21.11.txt");
        let mut actual = String::new();
        let mut total = 0;
        let mut cases = 0;
        for line in vectors.lines().filter(|line| line.starts_with("case ")) {
            let mut fields = line.split_ascii_whitespace().skip(1);
            let seed = fields.next().unwrap().parse::<i64>().unwrap();
            let [x, y, z] = std::array::from_fn(|_| fields.next().unwrap().parse::<i32>().unwrap());
            let mode = fields.next().unwrap().parse::<i32>().unwrap();
            let origin = [x, y, z];
            let mut rng = LegacyRandom::from_seed(seed);
            let mut heights = Vec::new();
            let mut visits = Vec::new();
            let writes = plan_nether_magma_ore(
                origin,
                &mut rng,
                |x, z| {
                    heights.push(format!("{x},{z}"));
                    Some(if mode == 2 || (mode == 1 && heights.len() < 4) {
                        0
                    } else {
                        128
                    })
                },
                |[x, y, z]| {
                    let allowed = if visits.is_empty() {
                        mode != 4
                    } else {
                        mode != 1 || (x + y + z).rem_euclid(7) != 0
                    };
                    visits.push(([x, y, z], allowed));
                    Some(allowed)
                },
                |[x, y, z]| {
                    Some(if mode != 1 {
                        rock
                    } else {
                        match (x * 17 + y * 71 + z * 29).rem_euclid(7) {
                            0 => BlockState::AIR,
                            1 => basalt,
                            _ => rock,
                        }
                    })
                },
            )
            .unwrap();
            total += writes.len();
            cases += 1;
            writeln!(
                actual,
                "case {seed} {x} {y} {z} {mode} {} {:016x}",
                !writes.is_empty(),
                rng.next_u64()
            )
            .unwrap();
            assert_eq!(visits[0].0, origin);
            writeln!(actual, "entry {}", visits[0].1).unwrap();
            let first = heights.first().map_or("-", String::as_str);
            let last = heights.last().map_or("-", String::as_str);
            writeln!(actual, "height {} {first} {last}", heights.len()).unwrap();
            let mut written = writes.iter().peekable();
            for ([x, y, z], allowed) in visits.into_iter().skip(1) {
                let changed = written.peek().is_some_and(|at| **at == [x, y, z]);
                if changed {
                    written.next();
                }
                writeln!(actual, "cell {x} {y} {z} {allowed} {changed}").unwrap();
            }
            assert!(written.next().is_none());
            writeln!(actual, "writes {}", writes.len()).unwrap();
        }
        assert_eq!((cases, total), (7, 409));
        assert_eq!(actual, vectors);
        let mut rng = LegacyRandom::from_seed(1);
        let mut expected = rng.clone();
        assert!(
            plan_nether_magma_ore([0, 64, 0], &mut rng, |_, _| None, |_| Some(true), |_| Some(rock))
                .is_none()
        );
        assert_eq!(rng.next_u64(), expected.next_u64());
    }
}
