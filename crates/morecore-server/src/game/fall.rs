//! Bounded fall-distance tracking for contiguous, server-validated movement in dry air.
//! The caller decides whether a surface is a supported full floor and resets on teleports,
//! dimension or game mode changes. It owns damage exemptions and health updates.

use morecore_types::BlockPos;

const MAX_SAMPLE_GAP: u64 = 5;
const MAX_SAMPLE_DELTA: f64 = 10.0;
const MAX_WORLD_Y: f64 = 20_000_000.0;
const SAFE_DISTANCE: f64 = 3.0;
pub(super) const DRY_LOWER_STONE_SLAB_HEIGHT: f64 = 0.5;

// Vanilla's stock first displacement is the promotion of 0.42_f32.
const MIN_JUMP_RISE: f64 = 0.40;
const MAX_JUMP_RISE: f64 = 0.44;
const MAX_JUMP_HORIZONTAL: f64 = 0.45;
const JUMP_MIN_GAP: u64 = 8;

/// Admit one cardinal crossing only within the same already-loaded chunk.
/// Require the whole swept interval plus conservative headroom to be air
/// in both columns: unknown, fluid or partial obstruction is a refusal.
pub(super) fn clear_cardinal_fall_span(
    from: BlockPos,
    to: BlockPos,
    mut air: impl FnMut(BlockPos) -> bool,
) -> bool {
    if from.chunk() != to.chunk()
        || !matches!((from.x.abs_diff(to.x), from.z.abs_diff(to.z)), (1, 0) | (0, 1))
        || from.y < to.y
        || from.y.abs_diff(to.y) > MAX_SAMPLE_DELTA as u32
    {
        return false;
    }
    let Some(top) = from.y.checked_add(2) else {
        return false;
    };
    (to.y..=top).all(|y| air(BlockPos::new(from.x, y, from.z)) && air(BlockPos::new(to.x, y, to.z)))
}

/// A short takeoff can cross one face while remaining in the same vertical
/// block layer. Require both actual air columns, including head clearance.
pub(super) fn clear_cardinal_jump_span(
    from: BlockPos,
    to: BlockPos,
    air: impl FnMut(BlockPos) -> bool,
) -> bool {
    from.y == to.y && clear_cardinal_fall_span(from, to, air)
}

/// Only the stable middle of a known fractional-height landing surface.
pub(super) fn partial_landing_height(x: f64, y: f64, z: f64, height: f64) -> bool {
    let center = |axis: f64| (0.25..=0.75).contains(&(axis - axis.floor()));
    center(x) && center(z) && ((y - y.floor()) - height).abs() < 0.001
}

/// A wool carpet over known ordinary stone has an exact 1/16-block top.
pub(super) fn wool_on_stone_landing([x, y, z]: [f64; 3], wool_carpet: bool, support: Option<&str>) -> bool {
    wool_carpet && support == Some("stone") && partial_landing_height(x, y, z, 1.0 / 16.0)
}

/// Dirt paths and ordinary farmland share a full horizontal top at 15/16.
/// Farmland collision is unchanged by moisture; this is not crop trampling.
pub(super) fn soil_landing_top(name: &str, moisture: Option<&str>) -> Option<f64> {
    match (name, moisture) {
        ("dirt_path", None) | ("farmland", Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7")) => {
            Some(15.0 / 16.0)
        }
        _ => None,
    }
}

/// A top slab's whole upper face supports a landing even though the
/// block's scalar light filter is not that of an opaque full cube.
pub(super) fn dry_upper_stone_slab(name: &str, slab_type: Option<&str>, waterlogged: Option<&str>) -> bool {
    name == "stone_slab" && slab_type == Some("top") && waterlogged == Some("false")
}

/// A stock jump off a half-height slab begins and ends in its block.
/// Admit only endpoints in the stable center of that same dry column.
pub(super) fn centered_slab_jump_span(from: [f64; 3], to: [f64; 3]) -> bool {
    let center = |axis: f64| (0.25..=0.75).contains(&(axis - axis.floor()));
    partial_landing_height(from[0], from[1], from[2], DRY_LOWER_STONE_SLAB_HEIGHT)
        && (0..3).all(|axis| from[axis].floor() == to[axis].floor())
        && center(to[0])
        && center(to[2])
        && (MIN_JUMP_RISE..=MAX_JUMP_RISE).contains(&(to[1] - from[1]))
}

/// A dry oak fence has a 1½-block-high post rising into the next
/// cell. Only its centered 4/16-wide post is modeled, not the arms.
pub(super) fn centered_oak_fence_landing(
    [x, y, z]: [f64; 3],
    feet_clear: bool,
    block_name: &str,
    waterlogged: Option<&str>,
) -> bool {
    let within_post = |coordinate: f64| (0.375..=0.625).contains(&(coordinate - coordinate.floor()));
    feet_clear
        && block_name == "oak_fence"
        && waterlogged == Some("false")
        && within_post(x)
        && within_post(z)
        && ((y - y.floor()) - 0.5).abs() < 0.001
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FallSurface {
    Air,
    Landed,
    ReducedDamage,
    Bed,
    Cushioned,
    Unknown,
}

/// On an exact slime-block landing, sneaking suppresses the damage exemption.
/// This reducer models the damage decision, not a velocity bounce.
pub(super) fn slime_landing_surface(sneaking: bool) -> FallSurface {
    if sneaking {
        FallSurface::Landed
    } else {
        FallSurface::Cushioned
    }
}

struct Trace {
    peak_y: f64,
    last_y: f64,
    tick: u64,
    descending: bool,
}

#[derive(Default)]
pub(super) struct FallTracker {
    airborne: Option<Trace>,
    last_jump: Option<u64>,
}

impl FallTracker {
    pub(super) fn reset(&mut self) {
        self.airborne = None;
        self.last_jump = None;
    }

    /// Take one stock-sized jump from an independently checked dry takeoff floor.
    pub(super) fn jump_cost(
        &mut self,
        rise: f64,
        horizontal: f64,
        sprinting: bool,
        tick: u64,
    ) -> Option<f32> {
        if !(MIN_JUMP_RISE..=MAX_JUMP_RISE).contains(&rise)
            || !(0.0..=MAX_JUMP_HORIZONTAL).contains(&horizontal)
            || self
                .last_jump
                .is_some_and(|then| tick.checked_sub(then).is_none_or(|age| age < JUMP_MIN_GAP))
        {
            return None;
        }
        self.last_jump = Some(tick);
        Some(if sprinting { 0.2 } else { 0.05 })
    }

    /// Combat consumes no fall state. Only a fresh confirmed descending dry
    /// motion sample for the actual current feet position can empower a hit.
    pub(super) fn recent_descent(&self, y: f64, tick: u64) -> bool {
        self.airborne.as_ref().is_some_and(|trace| {
            trace.descending
                && trace.peak_y > y
                && trace.last_y == y
                && tick.checked_sub(trace.tick).is_some_and(|age| age <= 2)
        })
    }

    /// Returns damage at most once for a validated landing with a prior observed airborne
    /// trace. A discontinuity discards the old trace and does not count the broken sample.
    pub(super) fn observe(
        &mut self,
        prev_y: f64,
        next_y: f64,
        surface: FallSurface,
        tick: u64,
    ) -> Option<f32> {
        let prior = self.airborne.take();
        if surface == FallSurface::Unknown
            || !prev_y.is_finite()
            || !next_y.is_finite()
            || prev_y.abs() >= MAX_WORLD_Y
            || next_y.abs() >= MAX_WORLD_Y
            || (next_y - prev_y).abs() > MAX_SAMPLE_DELTA
            || prior.as_ref().is_some_and(|trace| {
                prev_y != trace.last_y
                    || !tick
                        .checked_sub(trace.tick)
                        .is_some_and(|gap| gap <= MAX_SAMPLE_GAP)
            })
        {
            return None;
        }
        match surface {
            FallSurface::Air => {
                self.airborne = Some(Trace {
                    peak_y: prior.map_or(prev_y, |trace| trace.peak_y).max(next_y),
                    last_y: next_y,
                    tick,
                    descending: next_y < prev_y,
                });
                None
            }
            FallSurface::Landed | FallSurface::ReducedDamage | FallSurface::Bed => {
                let trace = prior?;
                let distance = trace.peak_y - next_y;
                let damage = if surface == FallSurface::ReducedDamage {
                    // Vanilla 1.21.11 HayBlock and LivingEntity: safe-distance epsilon,
                    // multiply by the promoted float constant, then floor.
                    ((distance + 1.0e-6 - SAFE_DISTANCE) * f64::from(0.2_f32)).floor()
                } else if surface == FallSurface::Bed {
                    // BedBlock halves the fall distance before the living
                    // entity's normal three-block allowance is applied.
                    (distance * 0.5 - SAFE_DISTANCE).ceil()
                } else {
                    (distance - SAFE_DISTANCE).ceil()
                };
                (next_y <= prev_y && damage > 0.0).then_some(damage as f32)
            }
            FallSurface::Cushioned | FallSurface::Unknown => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FallSurface::*, *};

    #[test]
    fn exact_farmland_top_does_not_depend_on_valid_moisture() {
        for moisture in 0..=7 {
            let top = soil_landing_top("farmland", Some(&moisture.to_string())).unwrap();
            assert!(partial_landing_height(4.5, 3.9375, -0.5, top));
            assert!(!partial_landing_height(4.5, 3.9525, -0.5, top));
        }
        assert_eq!(soil_landing_top("dirt", Some("0")), None);
        assert_eq!(soil_landing_top("farmland", Some("8")), None);
        assert_eq!(soil_landing_top("farmland", None), None);
    }

    #[test]
    fn exact_dirt_path_top_supports_one_normal_fall_without_moisture() {
        let surface = soil_landing_top("dirt_path", None).unwrap();
        let landing = 3.0 + surface;
        assert!(partial_landing_height(4.5, landing, -0.5, surface));
        assert!(!partial_landing_height(4.5, landing + 0.015, -0.5, surface));
        assert_eq!(soil_landing_top("dirt_path", Some("7")), None);
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(10.0, 7.0, Air, 1), None);
        assert_eq!(fall.observe(7.0, landing, Landed, 2), Some(4.0));
        assert_eq!(fall.observe(landing, landing, Landed, 3), None);
    }

    #[test]
    fn exact_wool_on_stone_landing_needs_the_carpet_top_and_known_support() {
        let feet = [0.5, 4.0625, -0.5];
        assert!(wool_on_stone_landing(feet, true, Some("stone")));
        assert!(!wool_on_stone_landing([0.5, 4.08, -0.5], true, Some("stone")));
        assert!(!wool_on_stone_landing([0.01, 4.0625, -0.5], true, Some("stone")));
        assert!(!wool_on_stone_landing(feet, false, Some("stone")));
        assert!(!wool_on_stone_landing(feet, true, None));
        assert!(!wool_on_stone_landing(feet, true, Some("hay_block")));
    }

    #[test]
    fn exact_dry_upper_stone_slab_support_excludes_other_types_and_water() {
        assert!(dry_upper_stone_slab("stone_slab", Some("top"), Some("false")));
        assert!(!dry_upper_stone_slab("stone_slab", Some("top"), Some("true")));
        assert!(!dry_upper_stone_slab("stone_slab", Some("top"), None));
        assert!(!dry_upper_stone_slab("stone_slab", Some("bottom"), Some("false")));
        assert!(!dry_upper_stone_slab("stone_slab", Some("double"), Some("false")));
        assert!(!dry_upper_stone_slab("oak_slab", Some("top"), Some("false")));
    }

    #[test]
    fn slab_jump_span_requires_the_exact_top_and_same_centered_column() {
        let start = [-4.5, 4.5, 5.5];
        assert!(centered_slab_jump_span(start, [-4.45, 4.92, 5.55]));
        assert!(!centered_slab_jump_span([-4.5, 4.515, 5.5], [-4.45, 4.935, 5.55]));
        assert!(!centered_slab_jump_span(start, [-3.5, 4.92, 5.55]));
        assert!(!centered_slab_jump_span(start, [-4.1, 4.92, 5.55]));
        assert!(!centered_slab_jump_span(start, [-4.45, 4.60, 5.55]));
    }

    #[test]
    fn exact_oak_fence_height_requires_a_dry_centered_post_below_air() {
        let feet = [-4.5, 5.5, 5.5];
        assert!(centered_oak_fence_landing(feet, true, "oak_fence", Some("false")));
        assert!(!centered_oak_fence_landing(
            feet,
            false,
            "oak_fence",
            Some("false")
        ));
        assert!(!centered_oak_fence_landing(feet, true, "oak_fence", Some("true")));
        assert!(!centered_oak_fence_landing(feet, true, "oak_fence", None));
        assert!(!centered_oak_fence_landing(
            feet,
            true,
            "nether_brick_fence",
            Some("false")
        ));
        assert!(!centered_oak_fence_landing(
            [-4.7, 5.5, 5.5],
            true,
            "oak_fence",
            Some("false")
        ));
        assert!(!centered_oak_fence_landing(
            [-4.5, 5.515, 5.5],
            true,
            "oak_fence",
            Some("false")
        ));
        let mut tracker = FallTracker::default();
        assert_eq!(tracker.observe(12.0, 12.0, FallSurface::Air, 1), None);
        assert_eq!(tracker.observe(12.0, 8.0, FallSurface::Air, 2), None);
        assert_eq!(tracker.observe(8.0, 5.5, FallSurface::Landed, 3), Some(4.0));
        assert_eq!(tracker.observe(5.5, 5.5, FallSurface::Landed, 4), None);
    }

    #[test]
    fn melee_critical_requires_fresh_actual_descent_not_a_rise_or_stale_trace() {
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(4.0, 5.25, Air, 10), None);
        assert!(!fall.recent_descent(5.25, 10));
        assert_eq!(fall.observe(5.25, 5.0, Air, 11), None);
        assert!(fall.recent_descent(5.0, 11));
        assert!(fall.recent_descent(5.0, 13));
        assert!(!fall.recent_descent(5.0, 10));
        assert!(!fall.recent_descent(5.0, 14));
        assert!(!fall.recent_descent(5.01, 11));
        assert_eq!(fall.observe(5.0, 5.125, Air, 12), None);
        assert!(!fall.recent_descent(5.125, 12));
        assert_eq!(fall.observe(5.125, 5.0, Unknown, 13), None);
        assert!(!fall.recent_descent(5.0, 13));
    }

    #[test]
    fn cardinal_takeoff_requires_same_layer_and_both_clear_columns() {
        let start = BlockPos::new(5, 4, 5);
        let end = BlockPos::new(6, 4, 5);
        let mut cells = Vec::new();
        assert!(clear_cardinal_jump_span(start, end, |cell| {
            cells.push(cell);
            true
        }));
        assert_eq!(cells.len(), 6);
        for obstacle in cells {
            assert!(!clear_cardinal_jump_span(start, end, |cell| cell != obstacle));
        }
        for end in [
            BlockPos::new(6, 4, 6),
            BlockPos::new(6, 3, 5),
            BlockPos::new(6, 5, 5),
        ] {
            assert!(!clear_cardinal_jump_span(start, end, |_| panic!(
                "unsupported takeoff must not probe terrain"
            )));
        }
        assert!(!clear_cardinal_jump_span(
            BlockPos::new(15, 4, 5),
            BlockPos::new(16, 4, 5),
            |_| panic!("unowned side must not be sampled"),
        ));
    }

    #[test]
    fn cardinal_fall_span_probes_both_columns_and_rejects_diagonal_gaps_and_obstructions() {
        let start = BlockPos::new(5, 7, 5);
        let end = BlockPos::new(6, 5, 5);
        let mut cells = Vec::new();
        assert!(clear_cardinal_fall_span(start, end, |cell| {
            cells.push(cell);
            true
        }));
        assert_eq!(cells.len(), 10);
        assert!(cells.contains(&BlockPos::new(5, 9, 5)));
        assert!(cells.contains(&BlockPos::new(6, 5, 5)));
        assert!(!clear_cardinal_fall_span(start, end, |cell| cell != BlockPos::new(5, 6, 5)));
        assert!(!clear_cardinal_fall_span(start, end, |cell| cell != BlockPos::new(6, 9, 5)));
        for (from, to) in [
            (start, BlockPos::new(6, 5, 6)),
            (start, BlockPos::new(7, 5, 5)),
            (start, BlockPos::new(6, 8, 5)),
            (start, BlockPos::new(6, -4, 5)),
            (BlockPos::new(15, 7, 5), BlockPos::new(16, 5, 5)),
        ] {
            assert!(!clear_cardinal_fall_span(from, to, |_| panic!(
                "ineligible span must not probe terrain"
            )));
        }
    }

    #[test]
    fn stock_jump_has_exact_sprint_or_walk_cost_and_bounded_repetition() {
        let mut fall = FallTracker::default();
        for (rise, horizontal) in [(0.1, 0.0), (0.55, 0.0), (f64::NAN, 0.2), (0.42, 0.6)] {
            assert_eq!(fall.jump_cost(rise, horizontal, true, 10), None);
        }
        assert_eq!(fall.jump_cost(f64::from(0.42_f32), 0.0, false, 10), Some(0.05));
        assert_eq!(fall.jump_cost(0.42, 0.25, true, 10), None);
        assert_eq!(fall.jump_cost(0.42, 0.25, true, 17), None);
        assert_eq!(fall.jump_cost(0.42, 0.25, true, 9), None);
        assert_eq!(fall.jump_cost(0.42, 0.25, true, 18), Some(0.2));
        fall.reset();
        assert_eq!(fall.jump_cost(0.42, 0.25, true, 21), Some(0.2));
    }

    #[test]
    fn jumps_track_peak_and_apply_landing_damage_once() {
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(64.0, 65.5, Air, 10), None);
        assert_eq!(fall.observe(65.5, 65.0, Air, 10), None);
        assert_eq!(fall.observe(65.0, 62.0, Air, 11), None);
        assert_eq!(fall.observe(62.0, 60.0, Landed, 12), Some(3.0));
        assert_eq!(fall.observe(60.0, 60.0, Landed, 13), None);
    }

    #[test]
    fn three_blocks_safe_but_fraction_over_three_rounds_up() {
        for (ground, expected) in [(61.0, None), (60.875, Some(1.0))] {
            let mut fall = FallTracker::default();
            assert_eq!(fall.observe(64.0, 62.0, Air, 0), None);
            assert_eq!(fall.observe(62.0, ground, Landed, 1), expected);
        }
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(65.0, 60.0, Landed, 1), None);
    }

    #[test]
    fn exact_slime_landing_cushions_only_without_sneaking_and_consumes_one_trace() {
        for (sneaking, expected) in [(false, None), (true, Some(5.0))] {
            let mut fall = FallTracker::default();
            assert_eq!(fall.observe(13.0, 10.0, Air, 10), None);
            assert_eq!(fall.observe(10.0, 7.0, Air, 11), None);
            assert_eq!(
                fall.observe(7.0, 5.0, slime_landing_surface(sneaking), 12),
                expected
            );
            assert_eq!(fall.observe(5.0, 5.0, Landed, 13), None);
        }
    }

    #[test]
    fn exact_honey_landing_surface_samples_center_height_and_consumes_trace_once() {
        let landing = 4.0 + 15.0 / 16.0;
        assert!(partial_landing_height(-4.5, landing, 5.5, 15.0 / 16.0));
        assert!(!partial_landing_height(-4.9, landing, 5.5, 15.0 / 16.0));
        assert!(!partial_landing_height(-4.5, landing + 0.015, 5.5, 15.0 / 16.0));
        assert!(!partial_landing_height(-4.5, landing.ceil(), 5.5, 15.0 / 16.0));
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(landing + 8.0, landing + 3.0, Air, 10), None);
        assert_eq!(fall.observe(landing + 3.0, landing, ReducedDamage, 11), Some(1.0));
        assert_eq!(fall.observe(landing, landing, ReducedDamage, 12), None);
    }

    #[test]
    fn exact_half_block_landing_keeps_normal_fall_distance_and_cannot_repeat() {
        let landing = 4.0 + DRY_LOWER_STONE_SLAB_HEIGHT;
        assert!(partial_landing_height(
            -4.5,
            landing,
            5.5,
            DRY_LOWER_STONE_SLAB_HEIGHT
        ));
        assert!(!partial_landing_height(
            -4.5,
            landing + 0.015,
            5.5,
            DRY_LOWER_STONE_SLAB_HEIGHT
        ));
        assert!(!partial_landing_height(
            -4.9,
            landing,
            5.5,
            DRY_LOWER_STONE_SLAB_HEIGHT
        ));
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(landing + 6.5, landing + 4.0, Air, 10), None);
        assert_eq!(fall.observe(landing + 4.0, landing, Landed, 11), Some(4.0));
        assert_eq!(fall.observe(landing, landing, Landed, 12), None);
    }

    #[test]
    fn exact_bed_landing_halves_distance_before_safe_allowance() {
        let landing = 4.0 + 9.0 / 16.0;
        assert!(partial_landing_height(-4.5, landing, 5.5, 9.0 / 16.0));
        assert!(!partial_landing_height(-4.5, landing, 5.5, 15.0 / 16.0));
        for (height, expected) in [
            (6.0, None),
            (6.25, Some(1.0)),
            (8.0, Some(1.0)),
            (10.0, Some(2.0)),
        ] {
            let mut fall = FallTracker::default();
            assert_eq!(fall.observe(landing + height, landing + 3.0, Air, 10), None);
            assert_eq!(fall.observe(landing + 3.0, landing, Bed, 11), expected);
            assert_eq!(fall.observe(landing, landing, Bed, 12), None);
        }
    }

    #[test]
    fn hay_cushions_verified_landings_and_uses_modern_multiplier_before_flooring() {
        for (height, expected) in [(7.0, None), (7.99, None), (8.0, Some(1.0)), (13.0, Some(2.0))] {
            let mut fall = FallTracker::default();
            let top = 60.0 + height;
            assert_eq!(fall.observe(top, 65.0, Air, 10), None);
            assert_eq!(fall.observe(65.0, 60.0, ReducedDamage, 11), expected);
            assert_eq!(fall.observe(60.0, 60.0, ReducedDamage, 12), None);
        }
    }

    #[test]
    fn reset_unknown_and_invalid_trajectory_discard_peak() {
        for (prev, next, surface, tick) in [
            (60.0, 59.0, Unknown, 11),
            (60.0, f64::NAN, Air, 11),
            (60.0, f64::INFINITY, Air, 11),
            (60.0, 49.0, Air, 11),
            (60.0, 59.0, Air, 9),
            (60.0, 59.0, Air, 16),
            (61.0, 60.0, Air, 11),
        ] {
            let mut fall = FallTracker::default();
            assert_eq!(fall.observe(64.0, 60.0, Air, 10), None);
            assert_eq!(fall.observe(prev, next, surface, tick), None);
            assert_eq!(fall.observe(59.0, 58.0, Landed, 17), None);
        }
        let mut fall = FallTracker::default();
        assert_eq!(fall.observe(64.0, 60.0, Air, 0), None);
        fall.reset();
        assert_eq!(fall.observe(60.0, 59.0, Landed, 1), None);
    }
}
