//! Execute recovery against an exclusively held, already validated chest transfer.
//!
//! The backend owns the actual participant identities, payloads, and durable marker. This layer
//! neither decodes them nor opens storage and never interprets an unknown digest as a valid state.

use super::chest_recovery::{ParticipantRevision, RecoveryDecision, RevisionDigest, classify_recovery};

/// Which participant the backend must write and durably sync.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Participant {
    Chest,
    Player,
}

/// One paired observation of the two identified participant records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ObservedRevisions {
    pub chest: RevisionDigest,
    pub player: RevisionDigest,
}

pub trait ChestReplayBackend {
    type Error;

    /// Read both current digests with exclusive access to the exact participants in the marker.
    fn observe(&mut self) -> Result<ObservedRevisions, Self::Error>;

    /// Conditionally apply the selected participant's validated payload, with exact before/after
    /// revisions, then sync it. Never touch the other participant or the journal marker. An
    /// error can leave the attempted participant either before or after and must be retryable.
    fn write_and_sync(
        &mut self,
        participant: Participant,
        revision: ParticipantRevision,
    ) -> Result<(), Self::Error>;

    /// Durably clear the exact marker owned by this backend. An error after removal but before
    /// directory sync is ambiguous; on reopen the marker may remain retryable or be absent.
    /// The caller only invokes this after observing both expected after images.
    fn clear_completed_marker(&mut self) -> Result<(), Self::Error>;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReplayError<E> {
    /// Backend failure. Before the final clear, the marker has not been removed.
    Backend(E),
    /// An initial observation is unknown or the revision plan is ambiguous.
    Conflict,
    /// A reported successful write did not produce the exact expected paired observation.
    UnexpectedProgress(Participant),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReplayOutcome {
    /// Number of synced writes this replay performed before completing the marker.
    pub synced_writes: u8,
}

/// Continue a verified journal operation. At most two participant writes are attempted; if
/// both are needed the chest is always first. Every write is followed by a fresh paired read.
pub fn replay_recovery<B: ChestReplayBackend>(
    backend: &mut B,
    chest: ParticipantRevision,
    player: ParticipantRevision,
) -> Result<ReplayOutcome, ReplayError<B::Error>> {
    use Participant::{Chest, Player};

    let mut observed = backend.observe().map_err(ReplayError::Backend)?;
    let needed: &[Participant] = match classify_recovery(chest, player, &observed.chest, &observed.player) {
        RecoveryDecision::ApplyBoth => &[Chest, Player],
        RecoveryDecision::ApplyChest => &[Chest],
        RecoveryDecision::ApplyPlayer => &[Player],
        RecoveryDecision::AlreadyApplied => &[],
        RecoveryDecision::Conflict => return Err(ReplayError::Conflict),
    };

    let mut synced_writes = 0;
    for &participant in needed {
        let (revision, expected) = match participant {
            Chest => (
                chest,
                ObservedRevisions {
                    chest: chest.after,
                    ..observed
                },
            ),
            Player => (
                player,
                ObservedRevisions {
                    player: player.after,
                    ..observed
                },
            ),
        };
        backend
            .write_and_sync(participant, revision)
            .map_err(ReplayError::Backend)?;
        observed = backend.observe().map_err(ReplayError::Backend)?;
        if observed != expected {
            return Err(ReplayError::UnexpectedProgress(participant));
        }
        synced_writes += 1;
    }

    // The initial classification and exact after-write checks establish this invariant.
    debug_assert_eq!(
        observed,
        ObservedRevisions {
            chest: chest.after,
            player: player.after
        }
    );
    backend.clear_completed_marker().map_err(ReplayError::Backend)?;
    Ok(ReplayOutcome { synced_writes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Participant::{Chest, Player};

    const CHEST: ParticipantRevision = ParticipantRevision {
        before: [0; 32],
        after: [1; 32],
    };
    const PLAYER: ParticipantRevision = ParticipantRevision {
        before: [2; 32],
        after: [3; 32],
    };
    const BOTH_BEFORE: ObservedRevisions = ObservedRevisions {
        chest: CHEST.before,
        player: PLAYER.before,
    };
    const BOTH_AFTER: ObservedRevisions = ObservedRevisions {
        chest: CHEST.after,
        player: PLAYER.after,
    };

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Event {
        Observe,
        Write(Participant),
        Clear,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Fault {
        Observe(usize),
        BeforeWrite(Participant),
        AfterWrite(Participant),
        WrongTarget(Participant),
        RegressOther(Participant),
        Clear,
    }

    struct Fake {
        observed: ObservedRevisions,
        marker: bool,
        fault: Option<Fault>,
        reads: usize,
        events: Vec<Event>,
    }

    impl Fake {
        fn new(observed: ObservedRevisions) -> Self {
            Self {
                observed,
                marker: true,
                fault: None,
                reads: 0,
                events: Vec::new(),
            }
        }

        fn replay(&mut self) -> Result<ReplayOutcome, ReplayError<Fault>> {
            replay_recovery(self, CHEST, PLAYER)
        }
    }

    impl ChestReplayBackend for Fake {
        type Error = Fault;

        fn observe(&mut self) -> Result<ObservedRevisions, Self::Error> {
            self.events.push(Event::Observe);
            self.reads += 1;
            let fault = Fault::Observe(self.reads);
            if self.fault == Some(fault) {
                return Err(fault);
            }
            Ok(self.observed)
        }

        fn write_and_sync(
            &mut self,
            participant: Participant,
            revision: ParticipantRevision,
        ) -> Result<(), Self::Error> {
            assert!(self.marker, "write after marker clear");
            self.events.push(Event::Write(participant));
            let fail = Fault::BeforeWrite(participant);
            if self.fault == Some(fail) {
                return Err(fail);
            }
            let target = match participant {
                Chest => {
                    assert_eq!(revision, CHEST);
                    &mut self.observed.chest
                }
                Player => {
                    assert_eq!(revision, PLAYER);
                    &mut self.observed.player
                }
            };
            assert_eq!(*target, revision.before, "rewrite already completed participant");
            *target = if self.fault == Some(Fault::WrongTarget(participant)) {
                [255; 32]
            } else {
                revision.after
            };
            if self.fault == Some(Fault::RegressOther(participant)) {
                match participant {
                    Chest => self.observed.player = PLAYER.before,
                    Player => self.observed.chest = CHEST.before,
                }
            }
            let interrupted = Fault::AfterWrite(participant);
            if self.fault == Some(interrupted) {
                return Err(interrupted);
            }
            Ok(())
        }

        fn clear_completed_marker(&mut self) -> Result<(), Self::Error> {
            self.events.push(Event::Clear);
            assert!(
                self.marker && self.observed == BOTH_AFTER,
                "clear before both match"
            );
            if self.fault == Some(Fault::Clear) {
                return Err(Fault::Clear);
            }
            self.marker = false;
            Ok(())
        }
    }

    #[test]
    fn both_before_observes_around_each_synced_write() {
        let mut backend = Fake::new(BOTH_BEFORE);
        assert_eq!(backend.replay(), Ok(ReplayOutcome { synced_writes: 2 }));
        assert!(!backend.marker);
        assert_eq!(
            backend.events,
            [
                Event::Observe,
                Event::Write(Chest),
                Event::Observe,
                Event::Write(Player),
                Event::Observe,
                Event::Clear
            ]
        );
    }

    #[test]
    fn initial_conflict_does_not_write_or_clear() {
        for observed in [
            ObservedRevisions {
                chest: [255; 32],
                ..BOTH_BEFORE
            },
            ObservedRevisions {
                player: [255; 32],
                ..BOTH_AFTER
            },
        ] {
            let mut backend = Fake::new(observed);
            assert_eq!(backend.replay(), Err(ReplayError::Conflict));
            assert!(backend.marker);
            assert_eq!(backend.observed, observed);
            assert_eq!(backend.events, [Event::Observe]);
        }
    }

    #[test]
    fn replay_after_every_crash_cut_resumes_without_duplicate_writes() {
        for (start, fault, persisted_after_fault, remaining) in [
            (BOTH_BEFORE, Fault::Observe(1), BOTH_BEFORE, 2),
            (BOTH_BEFORE, Fault::BeforeWrite(Chest), BOTH_BEFORE, 2),
            (
                BOTH_BEFORE,
                Fault::AfterWrite(Chest),
                ObservedRevisions {
                    chest: CHEST.after,
                    ..BOTH_BEFORE
                },
                1,
            ),
            (
                BOTH_BEFORE,
                Fault::BeforeWrite(Player),
                ObservedRevisions {
                    chest: CHEST.after,
                    ..BOTH_BEFORE
                },
                1,
            ),
            (BOTH_BEFORE, Fault::AfterWrite(Player), BOTH_AFTER, 0),
            (BOTH_BEFORE, Fault::Observe(3), BOTH_AFTER, 0),
            (BOTH_BEFORE, Fault::Clear, BOTH_AFTER, 0),
            (
                ObservedRevisions {
                    player: PLAYER.after,
                    ..BOTH_BEFORE
                },
                Fault::BeforeWrite(Chest),
                ObservedRevisions {
                    player: PLAYER.after,
                    ..BOTH_BEFORE
                },
                1,
            ),
            (
                ObservedRevisions {
                    player: PLAYER.after,
                    ..BOTH_BEFORE
                },
                Fault::AfterWrite(Chest),
                BOTH_AFTER,
                0,
            ),
        ] {
            let mut backend = Fake::new(start);
            backend.fault = Some(fault);
            assert_eq!(backend.replay(), Err(ReplayError::Backend(fault)));
            assert_eq!(backend.observed, persisted_after_fault);
            assert!(backend.marker, "lost marker on failure: {fault:?}");
            let mut restarted = Fake::new(backend.observed);
            assert_eq!(
                restarted.replay(),
                Ok(ReplayOutcome {
                    synced_writes: remaining
                })
            );
            assert!(!restarted.marker);
        }
    }

    #[test]
    fn already_applied_never_overwrites_participants() {
        let mut backend = Fake::new(BOTH_AFTER);
        assert_eq!(backend.replay(), Ok(ReplayOutcome { synced_writes: 0 }));
        assert_eq!(backend.events, [Event::Observe, Event::Clear]);
    }

    #[test]
    fn wrong_target_after_sync_stops_before_touching_other_record() {
        let mut backend = Fake::new(BOTH_BEFORE);
        backend.fault = Some(Fault::WrongTarget(Chest));
        assert_eq!(backend.replay(), Err(ReplayError::UnexpectedProgress(Chest)));
        assert_eq!(
            backend.events,
            [Event::Observe, Event::Write(Chest), Event::Observe]
        );
        assert_eq!(backend.observed.player, PLAYER.before);
        assert!(backend.marker);
        assert_eq!(Fake::new(backend.observed).replay(), Err(ReplayError::Conflict));
    }

    #[test]
    fn unseen_regression_of_the_other_record_does_not_clear_marker() {
        let mut backend = Fake::new(ObservedRevisions {
            chest: CHEST.after,
            ..BOTH_BEFORE
        });
        backend.fault = Some(Fault::RegressOther(Player));
        assert_eq!(backend.replay(), Err(ReplayError::UnexpectedProgress(Player)));
        assert_eq!(
            backend.events,
            [Event::Observe, Event::Write(Player), Event::Observe]
        );
        assert!(backend.marker);
    }
}
