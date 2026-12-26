//! A narrowly authenticated top-down Use Item lily-pad placement.

use morecore_data::BlockState;
use morecore_types::BlockPos;

use super::concrete_contact::free_source;

const REACH: f64 = 5.0;
// Match the source-fluid surface used by bucket and breathing checks.
const WATER_SURFACE: f64 = (8.0_f32 / 9.0) as f64;

fn ice_surface(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "ice" | "frosted_ice")
}

pub fn accepted_surface(state: BlockState, allow_ice: bool) -> bool {
    state.is_valid() && (free_source(state) || (allow_ice && ice_surface(state)))
}

pub fn aimed_air_above_source(
    eye: [f64; 3],
    yaw: f32,
    pitch: f32,
    allow_ice: bool,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockPos> {
    if !eye.iter().all(|v| v.is_finite() && v.abs() < 3.0e7)
        || !yaw.is_finite()
        || !(75.0..=90.0).contains(&pitch)
    {
        return None;
    }
    let [x, y, z] = eye;
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    let vertical = pitch.sin();
    // Exactly down has no horizontal component. cos(pi/2) is not
    // exactly zero, which would select a neighboring column on a seam.
    let horizontal = if pitch == std::f64::consts::FRAC_PI_2 {
        0.0
    } else {
        pitch.cos() * REACH
    };
    let (cx, cz) = (x.floor() as i32, z.floor() as i32);
    // A one-column slice, not a generic collision/shape ray. Any
    // horizontal seam crossing is refused before it reads terrain.
    if (x - yaw.sin() * horizontal).floor() as i32 != cx || (z + yaw.cos() * horizontal).floor() as i32 != cz
    {
        return None;
    }
    // A ray ending exactly on the full-height ice face still hits the
    // block beneath that boundary; source-water height is fractional.
    let last_y = (y - REACH * vertical - if allow_ice { 1e-9 } else { 0.0 }).floor() as i32;
    for cy in (last_y..=y.floor() as i32).rev() {
        let pos = BlockPos::new(cx, cy, cz);
        let state = loaded(pos).filter(|s| s.is_valid())?;
        if state.is_air() {
            continue;
        }
        let surface = if ice_surface(state) { 1.0 } else { WATER_SURFACE };
        let distance = (y - (f64::from(cy) + surface)) / vertical;
        if accepted_surface(state, allow_ice) && (0.0..=REACH).contains(&distance) {
            let at = BlockPos::new(cx, cy.checked_add(1)?, cz);
            return loaded(at)
                .is_some_and(|s| s.is_valid() && s.is_air())
                .then_some(at);
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_ordinary_ice_has_a_full_height_top_but_packed_ice_is_not_admitted() {
        let below = BlockPos::new(4, 3, 5);
        let target = BlockPos::new(4, 4, 5);
        let eye = [4.5, 9.0, 5.5];
        let ice = |p| {
            Some(if p == below {
                BlockState::default_of("ice").unwrap()
            } else {
                BlockState::AIR
            })
        };
        assert_eq!(aimed_air_above_source(eye, 0.0, 90.0, true, ice), Some(target));
        assert_eq!(aimed_air_above_source(eye, 0.0, 90.0, false, ice), None);
        let packed = BlockState::default_of("packed_ice").unwrap();
        assert!(!accepted_surface(packed, true));
    }

    #[test]
    fn exact_frosted_ice_uses_full_upper_face_at_every_age() {
        let below = BlockPos::new(4, 3, 5);
        let target = BlockPos::new(4, 4, 5);
        let eye = [4.5, 9.0, 5.5];
        for age in 0..=3 {
            let state = BlockState::parse(&format!("frosted_ice[age={age}]")).unwrap();
            let read = |p| Some(if p == below { state } else { BlockState::AIR });
            assert_eq!(aimed_air_above_source(eye, 0.0, 90.0, true, read), Some(target));
            assert_eq!(aimed_air_above_source(eye, 0.0, 90.0, false, read), None);
        }
        let blue = BlockState::default_of("blue_ice").unwrap();
        assert!(!accepted_surface(blue, true));
    }

    #[test]
    fn exact_vertical_ray_stays_on_source_column_at_integer_seams() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let source = BlockPos::new(0, 3, 0);
        let target = BlockPos::new(0, 4, 0);
        let read = |p: BlockPos| {
            assert_eq!((p.x, p.z), (0, 0));
            Some(if p == source { water } else { BlockState::AIR })
        };
        for yaw in [0.0, 90.0, 180.0, 270.0] {
            assert_eq!(
                aimed_air_above_source([0.0, 6.0, 0.0], yaw, 90.0, false, read),
                Some(target)
            );
        }
        assert_eq!(
            aimed_air_above_source([0.0, 6.0, 0.0], 90.0, 89.0, false, |_| {
                panic!("an inclined seam-crossing ray must refuse before reading")
            }),
            None
        );
    }

    #[test]
    fn exact_source_water_surface_is_reachable_at_five_blocks() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let source = BlockPos::new(4, 3, 5);
        let target = BlockPos::new(4, 4, 5);
        let max_eye_y = f64::from(source.y) + f64::from(8.0_f32 / 9.0) + 5.0;
        let read = |p| Some(if p == source { water } else { BlockState::AIR });
        for allow_ice in [false, true] {
            assert_eq!(
                aimed_air_above_source([4.5, max_eye_y, 5.5], 0.0, 90.0, allow_ice, read),
                Some(target)
            );
            assert_eq!(
                aimed_air_above_source([4.5, max_eye_y.next_up(), 5.5], 0.0, 90.0, allow_ice, read),
                None
            );
        }
    }

    #[test]
    fn exact_water_source_clear_column_and_reach_are_required() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let source = BlockPos::new(4, 3, 5);
        let target = BlockPos::new(4, 4, 5);
        let eye = [4.5, 7.62, 5.5];
        let read = |p| Some(if p == source { water } else { BlockState::AIR });
        assert_eq!(aimed_air_above_source(eye, 0.0, 90.0, false, read), Some(target));
        assert_eq!(aimed_air_above_source(eye, 0.0, 0.0, false, read), None);
        assert_eq!(aimed_air_above_source(eye, 0.0, 75.0, false, read), None);
        assert_eq!(
            aimed_air_above_source([4.5, 9.0, 5.5], 0.0, 90.0, false, read),
            None
        );
        assert_eq!(
            aimed_air_above_source(eye, 0.0, 90.0, false, |p| (p != target)
                .then(|| read(p))
                .flatten()),
            None
        );
        assert_eq!(
            aimed_air_above_source(eye, 0.0, 90.0, false, |p| Some(if p == target {
                stone
            } else if p == source {
                water
            } else {
                BlockState::AIR
            })),
            None
        );
        assert_eq!(
            aimed_air_above_source(eye, 0.0, 90.0, false, |p| Some(if p == source {
                flowing
            } else {
                BlockState::AIR
            })),
            None
        );
    }
}
