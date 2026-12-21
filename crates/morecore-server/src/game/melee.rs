//! Narrow empty-hand player hit geometry. No terrain loads, state changes or allocation.

use morecore_types::BlockPos;

const REACH: f64 = 3.0;
const COOLDOWN_TICKS: u64 = 10;
const BORDER: f64 = 30_000_000.0;
const EPS: f64 = 1e-8;

pub(super) fn cooldown_ready(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|last| now.checked_sub(last).is_some_and(|age| age >= COOLDOWN_TICKS))
}

fn within_bounds([x, y, z]: [f64; 3]) -> bool {
    x.abs() < BORDER && z.abs() < BORDER && y.abs() < 20_000_000.0
}

/// A forward hit on the near side of the target's body, with only known air on the
/// complete closed segment. Overlapping eyes/hitbox and tangent-only rays are refused.
pub(super) fn clear_hit(
    eyes: [f64; 3],
    yaw: f32,
    pitch: f32,
    target: [f64; 3],
    sneaking: bool,
    air: impl FnMut(BlockPos) -> bool,
) -> bool {
    if !within_bounds(target) {
        return false;
    }
    let [x, y, z] = target;
    let min = [x - 0.3, y, z - 0.3];
    let max = [x + 0.3, y + if sneaking { 1.5 } else { 1.8 }, z + 0.3];
    clear_hit_box(eyes, yaw, pitch, min, max, air)
}

/// The same conservative ray against the adult chicken's 0.4 × 0.7 body.
pub(super) fn clear_chicken_contact(
    eyes: [f64; 3],
    yaw: f32,
    pitch: f32,
    [x, y, z]: [f64; 3],
    air: impl FnMut(BlockPos) -> bool,
) -> bool {
    clear_hit_box(
        eyes,
        yaw,
        pitch,
        [x - 0.2, y, z - 0.2],
        [x + 0.2, y + 0.7, z + 0.2],
        air,
    )
}

/// Strict forward ray to the adult cow's 0.9 × 1.4 body.
pub(super) fn clear_cow_contact(
    eyes: [f64; 3],
    yaw: f32,
    pitch: f32,
    [x, y, z]: [f64; 3],
    air: impl FnMut(BlockPos) -> bool,
) -> bool {
    clear_hit_box(
        eyes,
        yaw,
        pitch,
        [x - 0.45, y, z - 0.45],
        [x + 0.45, y + 1.4, z + 0.45],
        air,
    )
}

fn clear_hit_box(
    eyes: [f64; 3],
    yaw: f32,
    pitch: f32,
    min: [f64; 3],
    max: [f64; 3],
    mut air: impl FnMut(BlockPos) -> bool,
) -> bool {
    if !within_bounds(eyes)
        || !within_bounds(min)
        || !within_bounds(max)
        || !yaw.is_finite()
        || !pitch.is_finite()
        || !(-90.0..=90.0).contains(&pitch)
    {
        return false;
    }
    let (sin_yaw, cos_yaw) = f64::from(yaw).rem_euclid(360.0).to_radians().sin_cos();
    let (sin_pitch, cos_pitch) = f64::from(pitch).to_radians().sin_cos();
    let ray = [-sin_yaw * cos_pitch, -sin_pitch, cos_yaw * cos_pitch]
        .map(|component| if component.abs() <= EPS { 0.0 } else { component });
    let (mut enter, mut exit) = (0.0_f64, f64::INFINITY);
    for i in 0..3 {
        if ray[i] == 0.0 {
            if eyes[i] <= min[i] || eyes[i] >= max[i] {
                return false;
            }
        } else {
            let a = (min[i] - eyes[i]) / ray[i];
            let b = (max[i] - eyes[i]) / ray[i];
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
        }
    }
    if enter <= 0.0 || enter > REACH || exit - enter <= EPS {
        return false;
    }
    let end = std::array::from_fn(|i| eyes[i] + ray[i] * enter);
    within_bounds(end) && clear_segment(eyes, ray, enter, &mut air)
}

/// Supercover voxel traversal: at a tied boundary check every incident voxel, not
/// just the one chosen by an axis tie-break. A ray lying on a voxel plane checks
/// both sides all the way. Near-ties are conservatively treated as ties.
fn clear_segment(
    eyes: [f64; 3],
    ray: [f64; 3],
    distance: f64,
    air: &mut impl FnMut(BlockPos) -> bool,
) -> bool {
    let mut cell = eyes.map(|v| v.floor() as i32);
    let at_boundary = (0..3).fold(0u8, |mask, i| {
        mask | (u8::from(eyes[i] == f64::from(cell[i])) << i)
    });
    let stationary = (0..3).fold(0u8, |mask, i| mask | (u8::from(ray[i] == 0.0) << i));
    let on_plane = stationary & at_boundary;
    let neg = [-1; 3];
    let step = ray.map(|d| if d > 0.0 { 1 } else { -1 });
    if !check_incident(cell, at_boundary, neg, on_plane, air) {
        return false;
    }
    // With unit direction and reach 3 there can be at most nine axis crossings
    // (including the starting and ending boundary), even with negative coordinates.
    for _ in 0..10 {
        let crossing: [f64; 3] = std::array::from_fn(|i| {
            if ray[i] == 0.0 {
                f64::INFINITY
            } else {
                (f64::from(cell[i] + i32::from(step[i] > 0)) - eyes[i]) / ray[i]
            }
        });
        let next = crossing.into_iter().fold(f64::INFINITY, f64::min);
        if next > distance + EPS {
            return true;
        }
        let tied = (0..3).fold(0, |mask, i| {
            mask | (u8::from((crossing[i] - next).abs() <= EPS) << i)
        });
        if !check_incident(cell, tied, step, on_plane, air) {
            return false;
        }
        for i in 0..3 {
            if tied & (1 << i) != 0 {
                cell[i] += step[i];
            }
        }
    }
    false
}

fn check_incident(
    cell: [i32; 3],
    mask: u8,
    step: [i32; 3],
    on_plane: u8,
    air: &mut impl FnMut(BlockPos) -> bool,
) -> bool {
    let available = mask | on_plane;
    let mut offset = available;
    loop {
        let [x, y, z] = std::array::from_fn(|i| {
            let bit = 1 << i;
            cell[i]
                + if offset & bit == 0 {
                    0
                } else if on_plane & bit != 0 {
                    -1
                } else {
                    step[i]
                }
        });
        let border = BORDER as i32;
        if !(-border..border).contains(&x) || !(-border..border).contains(&z) || !air(BlockPos::new(x, y, z))
        {
            return false;
        }
        if offset == 0 {
            return true;
        }
        offset = (offset - 1) & available;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cow_contact_requires_forward_reach_and_known_air() {
        let eyes = [0.5, 65.2, 0.5];
        let cow = [0.5, 64.0, 3.0];
        assert!(clear_cow_contact(eyes, 0.0, 0.0, cow, |_| true));
        assert!(!clear_cow_contact(eyes, 180.0, 0.0, cow, |_| true));
        assert!(!clear_cow_contact(eyes, 0.0, 0.0, [0.5, 64.0, 4.0], |_| true));
        assert!(!clear_cow_contact(eyes, 0.0, 0.0, cow, |cell| cell.z != 1));
    }

    #[test]
    fn chicken_contact_uses_its_small_hitbox_and_complete_air_ray() {
        let eyes = [0.5, 5.62, 0.5];
        let chicken = [2.5, 4.0, 0.5];
        assert!(!clear_chicken_contact(eyes, -90.0, 0.0, chicken, |_| true));
        assert!(clear_chicken_contact(eyes, -90.0, 32.4, chicken, |_| true));
        assert!(!clear_chicken_contact(eyes, -90.0, 32.4, chicken, |p| p.x != 1));
        assert!(!clear_chicken_contact(eyes, -90.0, 32.4, [5.5, 4.0, 0.5], |_| {
            true
        }));
    }

    #[test]
    fn reach_is_measured_to_near_side_and_requires_forward_positive_entry() {
        let eyes = [0.5, 65.62, 0.5];
        let near = [0.5, 64.0, 3.75];
        assert!(clear_hit(eyes, 0.0, 0.0, near, false, |_| true));
        assert!(!clear_hit(eyes, 0.0, 0.0, near, true, |_| true));
        assert!(!clear_hit(eyes, 0.0, 0.0, [0.5, 64.0, 3.81], false, |_| true));
        assert!(!clear_hit(eyes, 180.0, 0.0, near, false, |_| true));
        assert!(!clear_hit(eyes, 0.0, 0.0, [0.5, 64.0, 0.6], false, |_| true));
        assert!(clear_hit(eyes, 0.0, -90.0, [0.5, 67.0, 0.5], false, |_| true));
    }

    #[test]
    fn refuses_walls_negative_cells_corner_gaps_and_rays_on_voxel_planes() {
        assert!(!clear_hit(
            [0.5, 65.62, -2.5],
            0.0,
            0.0,
            [0.5, 64.0, 0.5],
            false,
            |p| p.z != -1
        ));
        assert!(!clear_hit(
            [0.5, 65.62, 0.5],
            -45.0,
            0.0,
            [2.5, 64.0, 2.5],
            false,
            |p| p != BlockPos::new(1, 65, 0)
        ));
        assert!(!clear_hit(
            [0.5, 65.62, 0.5],
            -45.0,
            0.0,
            [2.5, 64.0, 2.5],
            false,
            |p| p != BlockPos::new(0, 65, 1)
        ));
        assert!(!clear_hit(
            [0.0, 65.62, 0.5],
            0.0,
            0.0,
            [0.0, 64.0, 3.0],
            false,
            |p| p != BlockPos::new(-1, 65, 1)
        ));
    }

    #[test]
    fn invalid_or_out_of_border_never_queries_terrain_and_clock_is_checked() {
        for (eyes, yaw, pitch, target) in [
            ([f64::NAN, 1.0, 0.0], 0.0, 0.0, [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], f32::INFINITY, 0.0, [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], 0.0, 91.0, [0.0, 0.0, 1.0]),
            ([BORDER - 1.0, 1.0, 0.0], -90.0, 0.0, [BORDER - 0.1, 0.0, 0.0]),
        ] {
            assert!(!clear_hit(eyes, yaw, pitch, target, false, |_| panic!(
                "terrain query"
            )));
        }
        assert!(cooldown_ready(None, 0));
        assert!(!cooldown_ready(Some(20), 29));
        assert!(cooldown_ready(Some(20), 30));
        assert!(!cooldown_ready(Some(u64::MAX), 0));
    }
}
