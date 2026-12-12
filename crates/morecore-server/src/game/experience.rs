//! Volatile, earned-points-only experience baseline. No award producer or persistence yet.

use morecore_protocol::packets::play::SetExperience;

#[derive(Default)]
pub(super) struct Experience {
    total_points: u32,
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

    fn snapshot(&self) -> (SetExperience, u64) {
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
    fn read_only_query_uses_java_float_then_floor() {
        for (total_points, level, points) in [
            (0, 0, 0),
            (6, 0, 6),
            (7, 1, 0),
            (119, 8, 6),
            (315, 15, 0),
            (1395, 30, 0),
        ] {
            let experience = Experience { total_points };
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
            let update = Experience { total_points }.packet();
            assert_eq!(update.level, level, "total {total_points}");
            assert_eq!(update.total, total_points as i32);
            assert_eq!(update.progress, since as f32 / span as f32);
        }
        let capped = Experience {
            total_points: u32::MAX,
        }
        .packet();
        assert_eq!(capped.total, i32::MAX);
        assert!(level_start(capped.level as u32) <= i32::MAX as u64);
        assert!(level_start(capped.level as u32 + 1) > i32::MAX as u64);
        assert!((0.0..1.0).contains(&capped.progress));
    }
}
