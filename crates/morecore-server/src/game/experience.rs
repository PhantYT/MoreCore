//! Volatile player experience. No orb producer or persistence yet.

use morecore_protocol::packets::play::SetExperience;

const MAX_GRANT_POINTS: i32 = 64;
const MAX_VOLATILE_POINTS: u32 = 10_000;
const MAX_VOLATILE_LEVEL: u32 = 1024;

#[derive(Default)]
pub(super) struct Experience {
    total_points: u32,
    /// Present after a native-style award, whose float rounding is not recoverable from the total.
    displayed: Option<(u32, f32)>,
}

impl Experience {
    pub(super) fn packet(&self) -> SetExperience {
        self.snapshot().0
    }

    /// The Java command uses the displayed fraction, not the exact earned remainder.
    pub(super) fn query_points(&self) -> i32 {
        let (packet, span) = self.snapshot();
        (packet.progress * span as f32).floor() as i32
    }

    pub(super) fn query_level(&self) -> i32 {
        self.snapshot().0.level
    }

    /// Bounded signed point adjustments preserve Java's sequence of float operations.
    pub(super) fn add_points(&mut self, amount: i32) -> Result<SetExperience, &'static str> {
        if amount == 0 || !(-MAX_GRANT_POINTS..=MAX_GRANT_POINTS).contains(&amount) {
            return Err("Expected 1–64 experience points (positive or negative).");
        }
        let mut total = self.total_points.saturating_add_signed(amount);
        if total > MAX_VOLATILE_POINTS {
            return Err("Volatile experience limit of 10000 points reached.");
        }
        let (old, span) = self.snapshot();
        let mut level = old.level as u32;
        let mut progress = old.progress + amount as f32 / span as f32;
        while progress < 0.0 {
            let remainder = progress * level_span(level) as f32;
            if level == 0 {
                total = 0;
                progress = 0.0;
                break;
            }
            level -= 1;
            progress = 1.0 + remainder / level_span(level) as f32;
        }
        while progress >= 1.0 {
            progress = (progress - 1.0) * level_span(level) as f32;
            level += 1;
            progress /= level_span(level) as f32;
        }
        if amount > 0 && level > MAX_VOLATILE_LEVEL {
            return Err("Volatile experience level award cannot exceed level 1024.");
        }
        self.total_points = total;
        self.displayed = Some((level, progress));
        Ok(SetExperience {
            progress,
            level: level as i32,
            total: total as i32,
        })
    }

    /// Signed level changes preserve the fraction and earned XP unless the result falls below zero.
    pub(super) fn add_levels(&mut self, amount: i32) -> Result<SetExperience, &'static str> {
        if amount == 0 || !(-64..=64).contains(&amount) {
            return Err("Expected 1–64 experience levels (positive or negative).");
        }
        let old = self.packet();
        let level = old.level + amount;
        if amount > 0 && level > MAX_VOLATILE_LEVEL as i32 {
            return Err("Volatile experience level award cannot exceed level 1024.");
        }
        if level < 0 {
            self.total_points = 0;
            self.displayed = Some((0, 0.0));
        } else {
            self.displayed = Some((level as u32, old.progress));
        }
        Ok(self.packet())
    }

    /// Setting points adjusts only progress at the displayed level, not earned XP.
    pub(super) fn set_points(&mut self, amount: i32) -> Result<SetExperience, &'static str> {
        let (old, span) = self.snapshot();
        if amount < 0 || amount as u64 >= span {
            return Err("Experience points must be less than the cost of the next level.");
        }
        self.displayed = Some((old.level as u32, amount as f32 / span as f32));
        Ok(self.packet())
    }

    pub(super) fn set_level(&mut self, amount: i32) -> Result<SetExperience, &'static str> {
        if !(0..=MAX_VOLATILE_LEVEL as i32).contains(&amount) {
            return Err("Expected an experience level from 0 to 1024.");
        }
        let old = self.packet();
        self.displayed = Some((amount as u32, old.progress));
        Ok(self.packet())
    }

    fn snapshot(&self) -> (SetExperience, u64) {
        if let Some((level, progress)) = self.displayed {
            return (
                SetExperience {
                    progress,
                    level: level as i32,
                    total: self.total_points as i32,
                },
                level_span(level),
            );
        }
        // Bound to the largest positive vanilla totalExperience VarInt. Binary search
        // finds the greatest level attained, without a per-level or per-point loop.
        let total = self.total_points.min(i32::MAX as u32);
        let mut attained = 0;
        let mut unattained = 32_768;
        while attained + 1 < unattained {
            let mid = (attained + unattained) / 2;
            if level_start(mid) <= u64::from(total) {
                attained = mid;
            } else {
                unattained = mid;
            }
        }
        let start = level_start(attained);
        let span = level_start(attained + 1) - start;
        (
            SetExperience {
                progress: (u64::from(total) - start) as f32 / span as f32,
                level: attained as i32,
                total: total as i32,
            },
            span,
        )
    }
}

fn level_span(level: u32) -> u64 {
    level_start(level + 1) - level_start(level)
}

/// Sum the Java next-level costs: 2L+7 below 15, 5L−38 until 30, then 9L−158.
/// The boundary totals are 315 (level 15) and 1395 (level 30).
fn level_start(level: u32) -> u64 {
    let n = u64::from(level);
    match level {
        0..=15 => n * (n + 6),
        16..=30 => {
            let d = n - 15;
            315 + d * (2 * 37 + 5 * (d - 1)) / 2
        }
        _ => {
            let d = n - 30;
            1395 + d * (2 * 112 + 9 * (d - 1)) / 2
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn point_award_respects_level_cap_without_mutating_progress_or_total() {
        let mut xp = Experience::default();
        xp.set_level(MAX_VOLATILE_LEVEL as i32).unwrap();
        xp.set_points(level_span(MAX_VOLATILE_LEVEL) as i32 - 2).unwrap();
        let before = xp.packet();
        assert!(xp.add_points(4).is_err());
        let after = xp.packet();
        assert_eq!(after.progress.to_bits(), before.progress.to_bits());
        assert_eq!((after.level, after.total), (before.level, before.total));

        let accepted = xp.add_points(-4).unwrap();
        assert_eq!(accepted.level, MAX_VOLATILE_LEVEL as i32);
        assert!(accepted.progress < before.progress);
        xp.set_level(MAX_VOLATILE_LEVEL as i32 - 1).unwrap();
        xp.set_points(level_span(MAX_VOLATILE_LEVEL - 1) as i32 - 2)
            .unwrap();
        let accepted = xp.add_points(4).unwrap();
        assert_eq!(accepted.level, MAX_VOLATILE_LEVEL as i32);
        assert_eq!(accepted.total, 4);
    }

    use super::*;

    #[test]
    fn signed_point_awards_cross_level_and_clear_underflow() {
        let mut xp = Experience::default();
        xp.add_points(7).unwrap();
        let lower = xp.add_points(-1).unwrap();
        assert_eq!((lower.level, lower.total), (0, 6));
        let fraction = 1.0_f32 + (-1.0_f32 / 9.0 * 9.0) / 7.0;
        assert_eq!(lower.progress.to_bits(), fraction.to_bits());
        assert!(xp.add_points(-65).is_err());
        assert_eq!(xp.packet().progress.to_bits(), fraction.to_bits());
        let reset = xp.add_points(-64).unwrap();
        assert_eq!((reset.level, reset.total, reset.progress.to_bits()), (0, 0, 0));

        xp.set_level(2).unwrap();
        let from_display = xp.add_points(-1).unwrap();
        assert_eq!((from_display.level, from_display.total), (1, 0));
        assert_eq!(from_display.progress.to_bits(), (1.0_f32 - 1.0 / 9.0).to_bits());
    }

    #[test]
    fn level_awards_preserve_progress_and_total_and_refuse_overflow() {
        let mut xp = Experience::default();
        let old = xp.add_points(9).unwrap();
        let new = xp.add_levels(2).unwrap();
        assert_eq!(
            (new.level, new.total, new.progress.to_bits()),
            (3, 9, old.progress.to_bits())
        );
        assert_eq!(xp.query_points(), 2);
        let next = xp.add_points(1).unwrap();
        assert_eq!((next.level, next.total), (3, 10));
        assert_eq!(next.progress.to_bits(), (new.progress + 1.0 / 13.0).to_bits());
        for _ in 0..15 {
            xp.add_levels(64).unwrap();
        }
        let cap = xp.add_levels(61).unwrap();
        assert_eq!(cap.level, 1024);
        for amount in [0, 1, 65, i32::MAX] {
            assert!(xp.add_levels(amount).is_err());
            assert_eq!(xp.packet(), cap);
        }
    }

    #[test]
    fn level_removal_preserves_exact_zero_fraction_but_clears_on_underflow() {
        let mut xp = Experience::default();
        let earned = xp.add_points(9).unwrap();
        xp.add_levels(2).unwrap();
        let lowered = xp.add_levels(-1).unwrap();
        assert_eq!(
            (lowered.level, lowered.total, lowered.progress.to_bits()),
            (2, 9, earned.progress.to_bits())
        );
        assert!(xp.add_levels(-65).is_err());
        assert_eq!(xp.packet(), lowered);
        let zero = xp.add_levels(-2).unwrap();
        assert_eq!(
            (zero.level, zero.total, zero.progress.to_bits()),
            (0, 9, earned.progress.to_bits())
        );
        let cleared = xp.add_levels(-1).unwrap();
        assert_eq!(
            (cleared.level, cleared.total, cleared.progress.to_bits()),
            (0, 0, 0)
        );
        let next = xp.add_points(7).unwrap();
        assert_eq!((next.level, next.total, next.progress.to_bits()), (1, 7, 0));
    }

    #[test]
    fn exact_xp_set_changes_only_selected_field_without_changing_earned_total() {
        let mut xp = Experience::default();
        xp.add_points(9).unwrap();
        let points = xp.set_points(8).unwrap();
        assert_eq!(
            (points.level, points.total, points.progress.to_bits()),
            (1, 9, (8.0f32 / 9.0).to_bits())
        );
        assert_eq!(xp.query_points(), 8);
        for amount in [-1, 9, i32::MAX] {
            assert!(xp.set_points(amount).is_err());
            assert_eq!(xp.packet(), points);
        }
        for amount in [-1, 1025] {
            assert!(xp.set_level(amount).is_err());
            assert_eq!(xp.packet(), points);
        }
        let level = xp.set_level(0).unwrap();
        assert_eq!(
            (level.level, level.total, level.progress.to_bits()),
            (0, 9, points.progress.to_bits())
        );
        let clear = xp.set_points(0).unwrap();
        assert_eq!((clear.level, clear.total, clear.progress.to_bits()), (0, 9, 0));
        assert_eq!(xp.set_level(1024).unwrap().level, 1024);
    }

    #[test]
    fn exact_java_totals_and_piecewise_costs() {
        let mut expected = 0;
        for level in 0..32_768 {
            assert_eq!(level_start(level), expected, "level {level}");
            let n = u64::from(level);
            expected += match level {
                0..=14 => 2 * n + 7,
                15..=29 => 5 * n - 38,
                _ => 9 * n - 158,
            };
        }
    }

    #[test]
    fn positive_awards_preserve_native_rounding_and_reject_bounds_without_mutation() {
        let mut nine = Experience::default();
        let first = nine.add_points(9).unwrap();
        assert_eq!(
            (first.level, first.total, first.progress.to_bits()),
            (1, 9, 0x3e63_8e38)
        );
        assert_eq!(nine.query_points(), 1);
        assert!(nine.add_points(0).is_err());
        assert!(nine.add_points(65).is_err());
        assert_eq!(nine.packet(), first);

        let mut stepped = Experience::default();
        stepped.add_points(1).unwrap();
        let second = stepped.add_points(14).unwrap();
        assert_eq!(
            (second.level, second.total, second.progress.to_bits()),
            (1, 15, 0x3f63_8e38)
        );
        assert_eq!(stepped.query_points(), 7);

        let mut full = Experience {
            total_points: MAX_VOLATILE_POINTS,
            ..Default::default()
        };
        let before = full.packet();
        assert!(full.add_points(1).is_err());
        assert_eq!(full.packet(), before);
    }

    #[test]
    fn read_only_query_uses_java_float_then_floor() {
        for (total_points, level, points) in [
            (0, 0, 0),
            (6, 0, 6),
            (7, 1, 0),
            (119, 8, 6),
            (315, 15, 0),
            (1395, 30, 0),
        ] {
            let experience = Experience {
                total_points,
                ..Default::default()
            };
            assert_eq!(experience.query_level(), level, "total {total_points}");
            assert_eq!(experience.query_points(), points, "total {total_points}");
            assert_eq!(experience.packet().total, total_points as i32);
        }
    }

    #[test]
    fn packet_uses_earned_total_and_fraction_between_level_boundaries() {
        for (total_points, level, since, span) in [
            (0, 0, 0, 7),
            (6, 0, 6, 7),
            (7, 1, 0, 9),
            (314, 14, 34, 35),
            (315, 15, 0, 37),
            (351, 15, 36, 37),
            (352, 16, 0, 42),
            (1394, 29, 106, 107),
            (1395, 30, 0, 112),
            (1506, 30, 111, 112),
            (1507, 31, 0, 121),
        ] {
            let update = Experience {
                total_points,
                ..Default::default()
            }
            .packet();
            assert_eq!(update.level, level, "total {total_points}");
            assert_eq!(update.total, total_points as i32);
            assert_eq!(update.progress, since as f32 / span as f32);
        }
        let capped = Experience {
            total_points: u32::MAX,
            ..Default::default()
        }
        .packet();
        assert_eq!(capped.total, i32::MAX);
        assert!(level_start(capped.level as u32) <= i32::MAX as u64);
        assert!(level_start(capped.level as u32 + 1) > i32::MAX as u64);
        assert!((0.0..1.0).contains(&capped.progress));
    }
}
