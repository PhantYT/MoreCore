//! Single-world reservation state for a prepared chest transfer. The world owner
//! alone drives this machine, including both queue-drain proofs. It performs no
//! I/O and cannot clear an uncertain journal; only a new recovered world can.

use morecore_types::BlockPos;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct FenceId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FenceTarget {
    pub player: u128,
    pub chest: BlockPos,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FencePhase {
    Idle,
    Draining,
    InFlight,
    Poisoned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FenceOutcome {
    Success,
    /// The caller can prove that no journal or participant write began.
    NotStarted,
    /// The caller cannot prove a complete durable outcome or clean non-start.
    Uncertain,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Draining(FenceId, FenceTarget),
    InFlight(FenceId, FenceTarget),
    Poisoned(FenceId, FenceTarget),
}

/// An exclusive transfer fence scoped to one world lifetime. Deliberately not
/// Clone: duplicating it would reuse IDs and detach ownership facts.
#[derive(Default)]
pub struct ChestFence {
    last: u64,
    state: State,
}

impl ChestFence {
    pub fn begin(&mut self, target: FenceTarget) -> Option<FenceId> {
        if !matches!(self.state, State::Idle) {
            return None;
        }
        let next = self.last.checked_add(1)?;
        let id = FenceId(next);
        self.last = next;
        self.state = State::Draining(id, target);
        Some(id)
    }

    /// The owner may submit only when both earlier queues are drained. A false
    /// return does not change the phase or release either participant.
    pub fn submit(&mut self, id: FenceId, player_queue_drained: bool, chest_queue_drained: bool) -> bool {
        if !player_queue_drained || !chest_queue_drained {
            return false;
        }
        let State::Draining(active, target) = self.state else {
            return false;
        };
        if active != id {
            return false;
        }
        self.state = State::InFlight(id, target);
        true
    }

    /// Cancellation is allowed before submission only.
    pub fn cancel(&mut self, id: FenceId) -> bool {
        if !matches!(self.state, State::Draining(active, _) if active == id) {
            return false;
        }
        self.state = State::Idle;
        true
    }

    /// Accept completion only from the precise submitted reservation.
    pub fn complete(&mut self, id: FenceId, outcome: FenceOutcome) -> bool {
        let State::InFlight(active, target) = self.state else {
            return false;
        };
        if active != id {
            return false;
        }
        self.state = match outcome {
            FenceOutcome::Success | FenceOutcome::NotStarted => State::Idle,
            FenceOutcome::Uncertain => State::Poisoned(id, target),
        };
        true
    }

    pub fn phase(&self) -> FencePhase {
        match self.state {
            State::Idle => FencePhase::Idle,
            State::Draining(..) => FencePhase::Draining,
            State::InFlight(..) => FencePhase::InFlight,
            State::Poisoned(..) => FencePhase::Poisoned,
        }
    }

    /// Diagnosable reservation kept even when frozen for manual recovery.
    pub fn active(&self) -> Option<(FenceId, FenceTarget)> {
        match self.state {
            State::Idle => None,
            State::Draining(id, target) | State::InFlight(id, target) | State::Poisoned(id, target) => {
                Some((id, target))
            }
        }
    }

    pub fn player_reserved(&self, player: u128) -> bool {
        !self.storage_safe() || self.active().is_some_and(|(_, target)| target.player == player)
    }

    pub fn chest_reserved(&self, chest: BlockPos) -> bool {
        !self.storage_safe() || self.active().is_some_and(|(_, target)| target.chest == chest)
    }

    /// An uncertain completion freezes all storage, not merely the original target.
    pub fn storage_safe(&self) -> bool {
        !matches!(self.state, State::Poisoned(..))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: FenceTarget = FenceTarget {
        player: 11,
        chest: BlockPos::new(1, 50, 2),
    };
    const SECOND: FenceTarget = FenceTarget {
        player: 22,
        chest: BlockPos::new(-1, 51, 2),
    };

    #[test]
    fn both_queues_must_drain_and_only_matching_inflight_completion_releases() {
        let mut fence = ChestFence::default();
        let id = fence.begin(FIRST).unwrap();
        assert_eq!(fence.phase(), FencePhase::Draining);
        assert!(fence.player_reserved(FIRST.player));
        assert!(fence.chest_reserved(FIRST.chest));
        assert!(!fence.player_reserved(SECOND.player));
        assert!(!fence.chest_reserved(SECOND.chest));
        assert_eq!(fence.begin(SECOND), None);
        assert!(!fence.complete(id, FenceOutcome::Success));
        assert!(!fence.submit(id, true, false));
        assert!(!fence.submit(id, false, true));
        assert!(fence.submit(id, true, true));
        assert!(!fence.submit(id, true, true));
        assert!(!fence.cancel(id));
        assert_eq!(fence.phase(), FencePhase::InFlight);
        assert!(fence.complete(id, FenceOutcome::Success));
        assert_eq!(fence.phase(), FencePhase::Idle);
        assert_eq!(fence.active(), None);
        assert!(!fence.player_reserved(FIRST.player));
    }

    #[test]
    fn cancel_then_begin_allocates_fresh_id_and_ignores_stale_completions() {
        let mut fence = ChestFence::default();
        let old = fence.begin(FIRST).unwrap();
        assert!(fence.cancel(old));
        let current = fence.begin(SECOND).unwrap();
        assert_ne!(old, current);
        assert!(!fence.cancel(old));
        assert!(!fence.submit(old, true, true));
        assert!(fence.submit(current, true, true));
        assert!(!fence.complete(old, FenceOutcome::Success));
        assert_eq!(fence.active(), Some((current, SECOND)));
        assert!(fence.complete(current, FenceOutcome::NotStarted));
        assert_eq!(fence.phase(), FencePhase::Idle);
    }

    #[test]
    fn uncertain_is_terminal_and_blocks_all_storage() {
        let mut fence = ChestFence::default();
        let id = fence.begin(FIRST).unwrap();
        assert!(fence.submit(id, true, true));
        assert!(fence.complete(id, FenceOutcome::Uncertain));
        assert_eq!(fence.phase(), FencePhase::Poisoned);
        assert_eq!(fence.active(), Some((id, FIRST)));
        assert!(!fence.storage_safe());
        assert!(fence.player_reserved(SECOND.player));
        assert!(fence.chest_reserved(SECOND.chest));
        assert!(!fence.complete(id, FenceOutcome::Success));
        assert!(!fence.cancel(id));
        assert_eq!(fence.begin(SECOND), None);
    }

    #[test]
    fn id_exhaustion_never_wraps_or_reuses_ids() {
        let mut fence = ChestFence {
            last: u64::MAX - 1,
            ..ChestFence::default()
        };
        let final_id = fence.begin(FIRST).unwrap();
        assert_eq!(final_id, FenceId(u64::MAX));
        assert!(fence.cancel(final_id));
        assert_eq!(fence.begin(SECOND), None);
        assert_eq!(fence.phase(), FencePhase::Idle);
        assert!(fence.storage_safe());
    }
}
