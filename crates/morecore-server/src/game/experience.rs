//! Volatile player experience. No orb producer or persistence yet.

use morecore_protocol::packets::play::SetExperience;

const MAX_GRANT_POINTS: u32 = 64;
const MAX_VOLATILE_POINTS: u32 = 10_000;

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

    /// Bounded positive awards preserve Java's sequence of float operations.
    pub(super) fn add_points(&mut self, amount: u32) -> Result<SetExperience, &'static str> {
        if !(1..=MAX_GRANT_POINTS).contains(&amount) {
            return Err("Expected 1–64 experience points.");
        }
        let total = self
            .total_points
            .checked_add(amount)
            .filter(|&n| n <= MAX_VOLATILE_POINTS)
            .ok_or("Volatile experience limit of 10000 points reached.")?;
        let (old, span) = self.snapshot();
        let mut level = old.level as u32;
        let mut progress = old.progress + amount as f32 / span as f32;
        while progress >= 1.0 {
            progress = (progress - 1.0) * level_span(level) as f32;
            level += 1;
            progress /= level_span(level) as f32;
        }
        self.total_points = total;
        self.displayed = Some((level, progress));
        Ok(SetExperience {
            progress,
            level: level as i32,
            total: total as i32,
        })
    }

    /// Positive level awards leave both the displayed fraction and earned XP unchanged.
    pub(super) fn add_levels(&mut self, amount: u32) -> Result<SetExperience, &'static str> {
        if !(1..=64).contains(&amount) {
            return Err("Expected 1–64 experience levels.");
        }
        let old = self.packet();
        let level = old.level as u32 + amount;
        if level > 1024 {
            return Err("Volatile experience level award cannot exceed level 1024.");
        }
        self.displayed = Some((level, old.progress));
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
    use super::*;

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
        for amount in [0, 1, 65, u32::MAX] {
            assert!(xp.add_levels(amount).is_err());
            assert_eq!(xp.packet(), cap);
        }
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
