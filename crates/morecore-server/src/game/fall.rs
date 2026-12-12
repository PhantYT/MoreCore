//! Bounded fall-distance tracking for contiguous, server-validated movement in dry air.
//! The caller decides whether a surface is a supported full floor and resets on teleports,
//! dimension or game mode changes. It owns damage exemptions and health updates.

const MAX_SAMPLE_GAP: u64 = 5;
const MAX_SAMPLE_DELTA: f64 = 10.0;
const MAX_WORLD_Y: f64 = 20_000_000.0;
const SAFE_DISTANCE: f64 = 3.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FallSurface {
    Air,
    Landed,
    HayBale,
    Unknown,
}

struct Trace {
    peak_y: f64,
    last_y: f64,
    tick: u64,
}

#[derive(Default)]
pub(super) struct FallTracker {
    airborne: Option<Trace>,
}

impl FallTracker {
    pub(super) fn reset(&mut self) {
        self.airborne = None;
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
                });
                None
            }
            FallSurface::Landed | FallSurface::HayBale => {
                let trace = prior?;
                let distance = trace.peak_y - next_y;
                let damage = if surface == FallSurface::HayBale {
                    // Vanilla 1.21.11 HayBlock and LivingEntity: safe-distance epsilon,
                    // multiply by the promoted float constant, then floor.
                    ((distance + 1.0e-6 - SAFE_DISTANCE) * f64::from(0.2_f32)).floor()
                } else {
                    (distance - SAFE_DISTANCE).ceil()
                };
                (next_y <= prev_y && damage > 0.0).then_some(damage as f32)
            }
            FallSurface::Unknown => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FallSurface::*, *};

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
    fn hay_cushions_verified_landings_and_uses_modern_multiplier_before_flooring() {
        for (height, expected) in [(7.0, None), (7.99, None), (8.0, Some(1.0)), (13.0, Some(2.0))] {
            let mut fall = FallTracker::default();
            let top = 60.0 + height;
            assert_eq!(fall.observe(top, 65.0, Air, 10), None);
            assert_eq!(fall.observe(65.0, 60.0, HayBale, 11), expected);
            assert_eq!(fall.observe(60.0, 60.0, HayBale, 12), None);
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
