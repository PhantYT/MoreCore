//! Scheduler for one bounded chunk pregeneration job. The game loop owns this cursor; the disk
//! worker owns submitted jobs. Cancellation stops new submissions but cannot retract disk work.

use morecore_types::ChunkPos;

use super::interact::BORDER;

#[derive(Default)]
pub struct Pregen {
    job: Option<Job>,
    notice: Option<String>,
}

struct Job {
    first: ChunkPos,
    side: u32,
    audit: bool,
    next: u32,
    pending: usize,
    created: u32,
    existing: u32,
    skipped: u32,
    stop: Option<Stop>,
}

enum Stop {
    Cancelled,
    Failed(String),
}

impl Job {
    fn total(&self) -> u32 {
        self.side * self.side
    }

    fn finished(&self) -> bool {
        self.pending == 0 && (self.stop.is_some() || self.next == self.total())
    }

    fn description(&self) -> String {
        let phase = match (&self.stop, self.finished()) {
            (Some(Stop::Cancelled), false) => "Pregen cancelling",
            (Some(Stop::Cancelled), true) => "Pregen cancelled",
            (Some(Stop::Failed(_)), false) => "Pregen failed; draining",
            (Some(Stop::Failed(_)), true) => "Pregen failed",
            (None, false) => "Pregen running",
            (None, true) => "Pregen complete",
        };
        let details = match &self.stop {
            Some(Stop::Failed(error)) => format!(": {error}"),
            _ => String::new(),
        };
        if self.audit {
            let phase = phase.replace("Pregen", "Pregen audit");
            return format!(
                "{phase}: missing {}, existing {}, pending {}, selected {}/{}{details}",
                self.created,
                self.existing,
                self.pending,
                self.next,
                self.total(),
            );
        }
        format!(
            "{phase}: created {}, existing {}, skipped {}, pending {}, selected {}/{}{details}",
            self.created,
            self.existing,
            self.skipped,
            self.pending,
            self.next,
            self.total(),
        )
    }

    fn peek(&self) -> Option<ChunkPos> {
        if self.stop.is_some() || self.next == self.total() {
            return None;
        }
        let x = self.first.x + (self.next % self.side) as i32;
        let z = self.first.z + (self.next / self.side) as i32;
        Some(ChunkPos::new(x, z))
    }
}

impl Pregen {
    /// An inclusive square: radius 1 selects 3×3 chunks.
    pub fn start(&mut self, center: ChunkPos, radius: u32) -> Result<String, String> {
        self.start_impl(center, radius, false)
    }

    pub fn start_audit(&mut self, center: ChunkPos, radius: u32) -> Result<String, String> {
        self.start_impl(center, radius, true)
    }

    pub fn is_audit(&self) -> bool {
        self.job.as_ref().is_some_and(|job| job.audit)
    }

    fn start_impl(&mut self, center: ChunkPos, radius: u32, audit: bool) -> Result<String, String> {
        if self.job.as_ref().is_some_and(|job| !job.finished()) {
            return Err("Pregen already running; wait for its pending work to finish".into());
        }
        if !(1..=64).contains(&radius) {
            return Err("Pregen radius must be 1..64 chunks".into());
        }
        let r = radius as i32;
        let invalid = || "Pregen square would overflow chunk coordinates".to_owned();
        let x = center.x.checked_sub(r).ok_or_else(invalid)?;
        let z = center.z.checked_sub(r).ok_or_else(invalid)?;
        let last_x = center.x.checked_add(r).ok_or_else(invalid)?;
        let last_z = center.z.checked_add(r).ok_or_else(invalid)?;
        // Keep the requested inclusive square exact, but do not generate chunks
        // wholly outside the hard terrain coordinate boundary.
        let min = (-BORDER + 1).div_euclid(16);
        let max = (BORDER - 1).div_euclid(16);
        if x < min || z < min || last_x > max || last_z > max {
            return Err("Pregen square would cross the hard world coordinate limit".into());
        }
        self.notice = None;
        self.job = Some(Job {
            first: ChunkPos::new(x, z),
            side: radius * 2 + 1,
            audit,
            next: 0,
            pending: 0,
            created: 0,
            existing: 0,
            skipped: 0,
            stop: None,
        });
        let label = if audit { "Pregen audit" } else { "Pregen" };
        Ok(format!("{label} started: {} chunks", (radius * 2 + 1).pow(2)))
    }

    pub fn status(&self) -> String {
        self.job
            .as_ref()
            .map_or_else(|| "No pregeneration job".into(), Job::description)
    }

    pub fn cancel(&mut self) -> String {
        if let Some(job) = &mut self.job {
            if !job.finished() && job.stop.is_none() {
                job.stop = Some(Stop::Cancelled);
            }
        }
        // The command itself returns the notification if nothing needed draining.
        self.status()
    }

    pub fn pending(&self) -> usize {
        self.job.as_ref().map_or(0, |job| job.pending)
    }

    pub fn peek(&self) -> Option<ChunkPos> {
        self.job.as_ref().and_then(Job::peek)
    }

    pub fn submit(&mut self) {
        if let Some(job) = &mut self.job {
            if job.peek().is_some() {
                job.next += 1;
                job.pending += 1;
            }
        }
    }

    pub fn skip(&mut self) {
        if let Some(job) = &mut self.job {
            if job.peek().is_some() {
                job.next += 1;
                job.skipped += 1;
                if job.finished() {
                    self.notice = Some(job.description());
                }
            }
        }
    }

    /// The boolean indicates whether the worker created (`true`) or found (`false`) the chunk.
    /// On the first error, stop submitting immediately and wait for any other writes to finish.
    pub fn complete(&mut self, result: Result<bool, String>) -> Option<String> {
        let job = self.job.as_mut()?;
        if job.pending == 0 {
            return None;
        }
        job.pending -= 1;
        match result {
            Ok(true) => job.created += 1,
            Ok(false) => job.existing += 1,
            Err(error) if !matches!(job.stop, Some(Stop::Failed(_))) => {
                job.stop = Some(Stop::Failed(error));
            }
            Err(_) => {}
        }
        if job.finished() {
            self.notice = Some(job.description());
        }
        self.take_notice()
    }

    pub fn take_notice(&mut self) -> Option<String> {
        self.notice.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traverses_inclusive_square_and_reports_exact_counts() {
        let mut job = Pregen::default();
        job.start(ChunkPos::new(-8, 10), 1).unwrap();
        let mut visited = Vec::new();
        // Leave the last coordinate as a skip to exercise that terminal-notice path.
        while let Some(pos) = job.peek() {
            visited.push(pos);
            let count = visited.len();
            if count % 3 == 0 {
                job.skip();
            } else {
                job.submit();
                assert!(job.complete(Ok(count % 3 == 1)).is_none());
            }
        }
        assert_eq!(
            visited,
            (9..=11)
                .flat_map(|z| (-9..=-7).map(move |x| ChunkPos::new(x, z)))
                .collect::<Vec<_>>(),
        );
        let notice = job.take_notice().unwrap();
        assert!(notice.contains("Pregen complete: created 3, existing 3, skipped 3, pending 0"));
        assert!(job.take_notice().is_none());
    }

    #[test]
    fn cancellation_drains_and_a_write_failure_takes_precedence() {
        let mut job = Pregen::default();
        job.start(ChunkPos::new(0, 0), 64).unwrap();
        job.submit();
        job.submit();
        job.submit();
        assert!(job.cancel().contains("Pregen cancelling"));
        assert!(job.peek().is_none());
        assert!(job.start(ChunkPos::new(0, 0), 1).is_err());
        assert!(job.complete(Err("storage offline".into())).is_none());
        assert!(job.status().contains("Pregen failed; draining"));
        assert!(job.complete(Ok(true)).is_none());
        let done = job.complete(Ok(false)).unwrap();
        assert!(done.contains("Pregen failed: created 1, existing 1, skipped 0, pending 0"));
        assert!(done.contains("storage offline"));
        assert!(job.start(ChunkPos::new(0, 0), 1).is_ok());
    }

    #[test]
    fn pregen_admits_exact_boundary_chunks_but_not_squares_outside_playable_terrain() {
        let min = (-BORDER + 1).div_euclid(16);
        let max = (BORDER - 1).div_euclid(16);
        for (center, corner) in [
            (ChunkPos::new(min + 1, min + 1), ChunkPos::new(min, min)),
            (ChunkPos::new(max - 1, max - 1), ChunkPos::new(max, max)),
        ] {
            let mut pregen = Pregen::default();
            pregen.start(center, 1).unwrap();
            let mut selected = Vec::new();
            while let Some(pos) = pregen.peek() {
                selected.push(pos);
                pregen.skip();
            }
            assert_eq!(selected.len(), 9);
            assert!(selected.contains(&corner));
            let complete = pregen.status();
            assert!(
                pregen
                    .start(corner, 1)
                    .unwrap_err()
                    .contains("hard world coordinate limit")
            );
            assert_eq!(pregen.status(), complete);
        }
    }

    #[test]
    fn rejects_invalid_bounds_and_can_cancel_without_submissions() {
        let mut job = Pregen::default();
        assert!(job.start(ChunkPos::new(0, 0), 0).is_err());
        assert!(job.start(ChunkPos::new(0, 0), 65).is_err());
        assert!(job.start(ChunkPos::new(i32::MAX, 0), 1).is_err());
        assert!(job.start(ChunkPos::new(0, i32::MIN), 1).is_err());
        job.start(ChunkPos::new(0, 0), 1).unwrap();
        assert!(job.cancel().contains("Pregen cancelled"));
        assert!(job.peek().is_none());
        assert!(job.start(ChunkPos::new(0, 0), 64).unwrap().contains("16641"));
    }
}
