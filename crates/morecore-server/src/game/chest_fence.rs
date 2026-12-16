//! Proposed single-world transfer lifecycle. No game/worker activates it yet.
//! The actor owns the write-admission gate while this machine owns a
//! reservation. It performs no I/O and cannot clear an uncertain journal.

use std::sync::Arc;

use morecore_types::BlockPos;

use super::storage_io::Ticket;

/// Identity is opaque and not interchangeable between world owners.
#[derive(Clone, Debug)]
pub struct FenceId(Arc<()>);

impl PartialEq for FenceId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for FenceId {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FenceTarget {
    pub player: u128,
    pub chest: BlockPos,
}

/// The exact ticket returned by the owning worker on accepting a write.
/// Neither this nor a received completion proves cache adoption.
#[derive(Clone)]
pub struct AcceptedWrite {
    id: FenceId,
    ticket: Ticket,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FencePhase {
    Idle,
    Draining,
    InFlight,
    Adopting,
    Poisoned,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteOutcome {
    Applied,
    /// The caller can prove that no journal or participant write began.
    NotStarted,
    /// The caller cannot prove a complete durable outcome or clean non-start.
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheLane {
    Player = 1,
    Terrain = 2,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Draining,
    Submitted(Ticket),
    Adopting {
        ticket: Ticket,
        adopted: u8,
    },
    Poisoned,
}

/// Actor-owned reservation. Must not be dropped/recreated to clear a failing
/// world; the real owner will have to stop or complete explicit recovery.
#[derive(Default)]
pub struct ChestFence {
    active: Option<(FenceId, FenceTarget)>,
    state: State,
}

impl ChestFence {
    pub fn begin(&mut self, target: FenceTarget) -> Option<FenceId> {
        if self.active.is_some() {
            return None;
        }
        let id = FenceId(Arc::new(()));
        self.active = Some((id.clone(), target));
        self.state = State::Draining;
        Some(id)
    }

    /// Check the owner-observed drain predicates before trying the actual
    /// worker submission. Both calls must happen on one serialized owner
    /// turn without allowing either ordinary writer to run in between.
    pub fn may_submit(&self, id: &FenceId, player_drained: bool, terrain_drained: bool) -> bool {
        player_drained && terrain_drained && self.matches(id) && matches!(self.state, State::Draining)
    }

    /// Record the real worker acceptance, never a speculative next ticket.
    pub fn accepted(
        &mut self,
        id: &FenceId,
        player_drained: bool,
        terrain_drained: bool,
        ticket: Ticket,
    ) -> Option<AcceptedWrite> {
        if !self.may_submit(id, player_drained, terrain_drained) {
            return None;
        }
        self.state = State::Submitted(ticket);
        Some(AcceptedWrite {
            id: id.clone(),
            ticket,
        })
    }

    /// Ordinary release is allowed before acceptance only.
    pub fn cancel(&mut self, id: &FenceId) -> bool {
        if !self.matches(id) || !matches!(self.state, State::Draining) {
            return false;
        }
        self.release();
        true
    }

    /// A physical completion has to match the accepted write ticket. An
    /// Applied completion enters adoption; it cannot reopen ordinary I/O.
    pub fn complete(&mut self, write: &AcceptedWrite, delivered: Ticket, outcome: WriteOutcome) -> bool {
        if !self.matches(&write.id)
            || write.ticket != delivered
            || !matches!(self.state, State::Submitted(ticket) if ticket == delivered)
        {
            return false;
        }
        match outcome {
            WriteOutcome::NotStarted => self.release(),
            WriteOutcome::Uncertain => self.state = State::Poisoned,
            WriteOutcome::Applied => {
                self.state = State::Adopting {
                    ticket: delivered,
                    adopted: 0,
                }
            }
        }
        true
    }

    /// The actor calls this only after checking/reconciling that cache against
    /// the exact receipt. A failed lane poisons even after the other adopted.
    pub fn adopt(&mut self, write: &AcceptedWrite, lane: CacheLane, success: bool) -> bool {
        if !self.matches(&write.id) {
            return false;
        }
        let State::Adopting { ticket, adopted } = &mut self.state else {
            return false;
        };
        let lane = lane as u8;
        if *ticket != write.ticket || *adopted & lane != 0 {
            return false;
        }
        if !success {
            self.state = State::Poisoned;
            return true;
        }
        *adopted |= lane;
        if *adopted == (CacheLane::Player as u8 | CacheLane::Terrain as u8) {
            self.release();
        }
        true
    }

    pub fn phase(&self) -> FencePhase {
        match self.state {
            State::Idle => FencePhase::Idle,
            State::Draining => FencePhase::Draining,
            State::Submitted(_) => FencePhase::InFlight,
            State::Adopting { .. } => FencePhase::Adopting,
            State::Poisoned => FencePhase::Poisoned,
        }
    }

    pub fn active(&self) -> Option<(&FenceId, FenceTarget)> {
        self.active.as_ref().map(|(id, target)| (id, *target))
    }

    /// The first actor integration must park all ordinary persistence. A
    /// future targeted gate needs independent proofs for unrelated work.
    pub fn ordinary_admission_open(&self) -> bool {
        matches!(self.state, State::Idle)
    }

    fn matches(&self, id: &FenceId) -> bool {
        self.active.as_ref().is_some_and(|(active, _)| active == id)
    }

    fn release(&mut self) {
        self.state = State::Idle;
        self.active = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: FenceTarget = FenceTarget {
        player: 11,
        chest: BlockPos::new(1, 50, 2),
    };

    #[test]
    fn exact_write_and_both_cache_acks_keep_admission_closed_in_either_order() {
        for (first, last) in [
            (CacheLane::Player, CacheLane::Terrain),
            (CacheLane::Terrain, CacheLane::Player),
        ] {
            let mut fence = ChestFence::default();
            let id = fence.begin(TARGET).unwrap();
            assert!(!fence.ordinary_admission_open());
            assert!(fence.begin(TARGET).is_none());
            assert!(fence.accepted(&id, false, true, 6).is_none());
            assert!(fence.accepted(&id, true, false, 6).is_none());
            let accepted = fence.accepted(&id, true, true, 6).unwrap();
            assert!(!fence.cancel(&id));
            assert!(!fence.adopt(&accepted, first, true));
            assert!(!fence.complete(&accepted, 7, WriteOutcome::NotStarted));
            assert!(fence.complete(&accepted, 6, WriteOutcome::Applied));
            assert_eq!(fence.phase(), FencePhase::Adopting);
            assert!(!fence.ordinary_admission_open());
            assert!(fence.adopt(&accepted, first, true));
            assert!(!fence.adopt(&accepted, first, true));
            assert!(!fence.complete(&accepted, 6, WriteOutcome::Applied));
            assert!(!fence.ordinary_admission_open());
            assert!(fence.adopt(&accepted, last, true));
            assert!(fence.ordinary_admission_open());
            assert!(!fence.adopt(&accepted, last, true));
        }
    }

    #[test]
    fn cancelled_stale_and_foreign_handles_cannot_reopen_reused_worker_ticket() {
        let mut fence = ChestFence::default();
        let cancelled = fence.begin(TARGET).unwrap();
        assert!(fence.cancel(&cancelled));
        assert!(fence.ordinary_admission_open());
        let old_id = fence.begin(TARGET).unwrap();
        let old = fence.accepted(&old_id, true, true, 6).unwrap();
        assert!(fence.complete(&old, 6, WriteOutcome::NotStarted));
        assert!(fence.ordinary_admission_open());
        let current = fence.begin(TARGET).unwrap();
        assert_ne!(current, cancelled);
        assert!(fence.accepted(&cancelled, true, true, 6).is_none());
        let accepted = fence.accepted(&current, true, true, 6).unwrap();
        let mut foreign = ChestFence::default();
        let foreign_id = foreign.begin(TARGET).unwrap();
        let foreign = foreign.accepted(&foreign_id, true, true, 6).unwrap();
        assert!(!fence.complete(&old, 6, WriteOutcome::NotStarted));
        assert!(!fence.complete(&foreign, 6, WriteOutcome::Applied));
        assert!(fence.complete(&accepted, 6, WriteOutcome::Applied));
        assert!(!fence.adopt(&old, CacheLane::Terrain, true));
        assert!(!fence.adopt(&foreign, CacheLane::Player, true));
        assert_eq!(fence.active(), Some((&current, TARGET)));
    }

    #[test]
    fn indeterminate_write_and_partial_adoption_failure_are_both_terminal() {
        for partial in [true, false] {
            let mut fence = ChestFence::default();
            let id = fence.begin(TARGET).unwrap();
            let write = fence.accepted(&id, true, true, 6).unwrap();
            if partial {
                assert!(fence.complete(&write, 6, WriteOutcome::Applied));
                assert!(fence.adopt(&write, CacheLane::Player, true));
                assert!(fence.adopt(&write, CacheLane::Terrain, false));
            } else {
                assert!(fence.complete(&write, 6, WriteOutcome::Uncertain));
            }
            assert_eq!(fence.phase(), FencePhase::Poisoned);
            assert_eq!(fence.active(), Some((&id, TARGET)));
            assert!(!fence.ordinary_admission_open());
            assert!(!fence.cancel(&id));
            assert!(fence.begin(TARGET).is_none());
            assert!(!fence.complete(&write, 6, WriteOutcome::NotStarted));
            assert!(!fence.adopt(&write, CacheLane::Terrain, true));
        }
    }
}
