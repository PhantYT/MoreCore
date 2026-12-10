//! Opt-in command timing: bounded aggregate histograms with no player data in the report.
//! The ordinary packet path neither collects timestamps nor allocates a timing stamp.
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use morecore_protocol::packets::play::PlayPacket;

pub enum QueuedPacket {
    Ordinary(PlayPacket),
    Timed(Box<(PlayPacket, Stamp)>),
}

impl QueuedPacket {
    pub fn packet(&self) -> &PlayPacket {
        match self {
            Self::Ordinary(p) => p,
            Self::Timed(pair) => &pair.0,
        }
    }

    pub fn unpack(self) -> (PlayPacket, Option<Stamp>) {
        match self {
            Self::Ordinary(p) => (p, None),
            Self::Timed(pair) => {
                let (p, stamp) = *pair;
                (p, Some(stamp))
            }
        }
    }

    pub fn mark_admitted(&mut self) {
        if let Self::Timed(pair) = self {
            pair.1.admitted(Instant::now());
        }
    }
}

#[derive(Default)]
pub struct Budget {
    reserved: AtomicU16,
    skipped: AtomicU64,
}

impl Budget {
    pub fn wrap(&self, p: PlayPacket) -> QueuedPacket {
        if matches!(&p, PlayPacket::Command { command, .. } if eligible(command)) {
            let mut n = self.reserved.load(Relaxed);
            while n < SAMPLE_LIMIT {
                match self.reserved.compare_exchange_weak(n, n + 1, Relaxed, Relaxed) {
                    Ok(_) => return QueuedPacket::Timed(Box::new((p, Stamp::decoded(Instant::now())))),
                    Err(current) => n = current,
                }
            }
            // A diagnostic-only total; wrapping does not affect the ticket cap.
            self.skipped.fetch_add(1, Relaxed);
        }
        QueuedPacket::Ordinary(p)
    }
}

fn eligible(line: &str) -> bool {
    let line = line.trim().trim_start_matches('/');
    let Some((label, args)) = line.split_once(' ') else {
        return false;
    };
    ["tp", "teleport", "minecraft:tp", "minecraft:teleport"]
        .iter()
        .any(|tag| label.eq_ignore_ascii_case(tag))
        && args.split_whitespace().take(4).count() == 3
}

impl Report {
    pub fn rejected(&mut self) {
        self.rejected = self.rejected.saturating_add(1);
    }

    pub fn log(&self, budget: &Budget) {
        let reserved = u64::from(budget.reserved.load(Relaxed));
        let classified = u64::from(self.sampled) + self.rejected + self.invalid_stamp + self.over_limit;
        tracing::info!(
            reserved,
            sampled = self.sampled,
            rejected = self.rejected,
            invalid = self.invalid_stamp,
            abandoned = reserved.saturating_sub(classified),
            skipped = budget.skipped.load(Relaxed),
            bounds_us = ?UPPER_US,
            decode_to_inbox = ?self.histograms[0],
            inbox_to_command = ?self.histograms[1],
            command_to_position_enqueue_attempt = ?self.histograms[2],
            total = ?self.histograms[3],
            "opt-in self-teleport command timing"
        );
    }
}

const UPPER_US: [u64; 17] = [
    100, 250, 500, 1_000, 2_000, 5_000, 10_000, 20_000, 35_000, 50_000, 75_000, 100_000, 150_000, 250_000,
    500_000, 1_000_000, 2_000_000,
];
const BUCKETS: usize = UPPER_US.len() + 1;
const SAMPLE_LIMIT: u16 = 256;

#[derive(Debug)]
pub struct Stamp {
    decoded: Instant,
    admitted: Option<Instant>,
    entered: Option<Instant>,
}

impl Stamp {
    pub fn decoded(now: Instant) -> Self {
        Self {
            decoded: now,
            admitted: None,
            entered: None,
        }
    }

    pub fn admitted(&mut self, now: Instant) {
        self.admitted = Some(now);
    }

    pub fn entered(&mut self, now: Instant) {
        self.entered = Some(now);
    }

    fn finish(self, now: Instant) -> Option<[u128; 4]> {
        let admitted = self.admitted?;
        let entered = self.entered?;
        let delta = |end: Instant, start| Some(end.checked_duration_since(start)?.as_micros());
        Some([
            delta(admitted, self.decoded)?,
            delta(entered, admitted)?,
            delta(now, entered)?,
            delta(now, self.decoded)?,
        ])
    }
}

#[derive(Debug, Default)]
pub struct Report {
    sampled: u16,
    invalid_stamp: u64,
    rejected: u64,
    over_limit: u64,
    histograms: [[u16; BUCKETS]; 4],
}

impl Report {
    pub fn record(&mut self, stamp: Stamp, now: Instant) {
        let Some(samples) = stamp.finish(now) else {
            self.invalid_stamp = self.invalid_stamp.saturating_add(1);
            return;
        };
        if self.sampled == SAMPLE_LIMIT {
            self.over_limit = self.over_limit.saturating_add(1);
            return;
        }
        self.sampled += 1;
        for (hist, us) in self.histograms.iter_mut().zip(samples) {
            let idx = UPPER_US.partition_point(|upper| u128::from(*upper) < us);
            hist[idx] += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn sample(t: Instant) -> (Stamp, Instant) {
        let mut stamp = Stamp::decoded(t);
        stamp.admitted(t + Duration::from_micros(100));
        stamp.entered(t + Duration::from_micros(350));
        (stamp, t + Duration::from_micros(850))
    }

    #[test]
    fn lexical_scope_matches_dispatcher() {
        for line in ["tp 1 4 0.5", " /MINECRAFT:TeLePoRt ~ 4 0.5 ", "tp 1  4\t0.5"] {
            assert!(eligible(line), "{line}");
        }
        for line in ["tp", "tp target", "tp 1 2 3 4", "say a b c", "tp\t1 2 3"] {
            assert!(!eligible(line), "{line}");
        }
    }

    #[test]
    fn reader_budget_preserves_each_packet_and_caps_reserved() {
        let b = Budget::default();
        for n in 0..SAMPLE_LIMIT + 2 {
            let cmd = format!("tp {n} 4 0.5");
            let queued = b.wrap(PlayPacket::Command { command: cmd.clone() });
            let (packet, stamp) = queued.unpack();
            assert!(matches!(packet, PlayPacket::Command { command } if command == cmd));
            assert_eq!(stamp.is_some(), n < SAMPLE_LIMIT);
        }
        assert_eq!(b.reserved.load(Relaxed), SAMPLE_LIMIT);
        assert_eq!(b.skipped.load(Relaxed), 2);
    }

    #[test]
    fn concurrent_readers_cannot_exceed_ticket_budget() {
        let budget = Budget::default();
        let kept = std::thread::scope(|scope| {
            let jobs: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        (0..128)
                            .filter(|_| {
                                matches!(
                                    budget.wrap(PlayPacket::Command {
                                        command: "tp ~ 4 0.5".to_owned()
                                    }),
                                    QueuedPacket::Timed(_)
                                )
                            })
                            .count()
                    })
                })
                .collect();
            jobs.into_iter().map(|j| j.join().unwrap()).sum::<usize>()
        });
        assert_eq!(kept, usize::from(SAMPLE_LIMIT));
        assert_eq!(budget.reserved.load(Relaxed), SAMPLE_LIMIT);
        assert_eq!(budget.skipped.load(Relaxed), 512 - u64::from(SAMPLE_LIMIT));
    }

    #[test]
    fn exact_boundaries_and_same_sample_total() {
        let mut report = Report::default();
        let (stamp, last) = sample(Instant::now());
        report.record(stamp, last);
        assert_eq!(report.sampled, 1);
        for (hist, index) in report.histograms.iter().zip([0, 1, 2, 3]) {
            assert_eq!(hist.iter().sum::<u16>(), 1);
            assert_eq!(hist[index], 1);
        }
    }

    #[test]
    fn caps_samples_without_corrupting_counts_and_rejects_bad_order() {
        let mut report = Report::default();
        let now = Instant::now();
        for _ in 0..SAMPLE_LIMIT + 2 {
            let (stamp, last) = sample(now);
            report.record(stamp, last);
        }
        report.record(Stamp::decoded(now), now);
        let mut stamp = Stamp::decoded(now);
        stamp.admitted(now + Duration::from_secs(1));
        stamp.entered(now);
        report.record(stamp, now);
        assert_eq!(report.over_limit, 2);
        assert_eq!(report.invalid_stamp, 2);
        for hist in report.histograms {
            assert_eq!(hist.iter().sum::<u16>(), SAMPLE_LIMIT);
        }
    }
}
