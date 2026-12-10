//! Pure two-participant recovery decision for a future durable chest transfer journal.
//!
//! The caller supplies digests of the exact, separately identified chest and player records.
//! This module does not compute digests, load records, authorize a transfer, or do any I/O.
//! An unknown or ambiguous record is never an instruction to overwrite either participant.

/// Opaque digest computed by the journal/storage layer.
pub type RevisionDigest = [u8; 32];

/// The expected images of one participant before and after a real transfer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParticipantRevision {
    pub before: RevisionDigest,
    pub after: RevisionDigest,
}

/// Writes still needed after comparing both participants with a verified journal record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryDecision {
    /// Neither participant reflects the move.
    ApplyBoth,
    /// The player already reflects the move; only the chest needs applying.
    ApplyChest,
    /// The chest already reflects the move; only the player needs applying.
    ApplyPlayer,
    /// Both participants already reflect the move; no further writes are needed.
    AlreadyApplied,
    /// At least one participant is missing expected evidence or has ambiguous revisions.
    Conflict,
}

#[derive(Clone, Copy)]
enum Match {
    Before,
    After,
}

fn image(plan: ParticipantRevision, observed: &RevisionDigest) -> Option<Match> {
    match (observed == &plan.before, observed == &plan.after) {
        (true, false) => Some(Match::Before),
        (false, true) => Some(Match::After),
        // Both matches are invalid too: a transfer must change each participant.
        _ => None,
    }
}

/// Compare independent observations in role order: chest, then player.
///
/// This decision is not a storage transaction. Actual recovery must verify participant
/// identity and revalidate the observation under exclusive access before applying a write.
#[must_use]
pub fn classify_recovery(
    chest: ParticipantRevision,
    player: ParticipantRevision,
    observed_chest: &RevisionDigest,
    observed_player: &RevisionDigest,
) -> RecoveryDecision {
    use Match::{After, Before};
    match (image(chest, observed_chest), image(player, observed_player)) {
        (Some(Before), Some(Before)) => RecoveryDecision::ApplyBoth,
        (Some(Before), Some(After)) => RecoveryDecision::ApplyChest,
        (Some(After), Some(Before)) => RecoveryDecision::ApplyPlayer,
        (Some(After), Some(After)) => RecoveryDecision::AlreadyApplied,
        _ => RecoveryDecision::Conflict,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use RecoveryDecision::{AlreadyApplied, ApplyBoth, ApplyChest, ApplyPlayer, Conflict};

    const CHEST: ParticipantRevision = ParticipantRevision {
        before: [0; 32],
        after: [1; 32],
    };
    const PLAYER: ParticipantRevision = ParticipantRevision {
        before: [2; 32],
        after: [255; 32],
    };

    #[test]
    fn all_four_crash_cutpoints() {
        for (c, p, expected) in [
            (CHEST.before, PLAYER.before, ApplyBoth),
            (CHEST.before, PLAYER.after, ApplyChest),
            (CHEST.after, PLAYER.before, ApplyPlayer),
            (CHEST.after, PLAYER.after, AlreadyApplied),
        ] {
            assert_eq!(classify_recovery(CHEST, PLAYER, &c, &p), expected);
        }
    }

    #[test]
    fn a_single_mismatching_byte_on_either_side_fails_closed() {
        for observed_chest in [CHEST.before, CHEST.after] {
            for observed_player in [PLAYER.before, PLAYER.after] {
                let mut other_chest = observed_chest;
                let mut other_player = observed_player;
                other_chest[31] ^= 0x80;
                other_player[31] ^= 0x80;
                assert_eq!(
                    classify_recovery(CHEST, PLAYER, &other_chest, &observed_player),
                    Conflict
                );
                assert_eq!(
                    classify_recovery(CHEST, PLAYER, &observed_chest, &other_player),
                    Conflict
                );
            }
        }
    }

    #[test]
    fn equal_revisions_are_ambiguous_even_with_a_known_other_participant() {
        let no_chest_change = ParticipantRevision {
            after: CHEST.before,
            ..CHEST
        };
        let no_player_change = ParticipantRevision {
            after: PLAYER.before,
            ..PLAYER
        };
        for other in [PLAYER.before, PLAYER.after] {
            assert_eq!(
                classify_recovery(no_chest_change, PLAYER, &CHEST.before, &other),
                Conflict
            );
        }
        for other in [CHEST.before, CHEST.after] {
            assert_eq!(
                classify_recovery(CHEST, no_player_change, &other, &PLAYER.before),
                Conflict
            );
        }
    }

    #[test]
    fn swapped_storage_observations_do_not_recover() {
        for seen_chest in [CHEST.before, CHEST.after] {
            for seen_player in [PLAYER.before, PLAYER.after] {
                assert_eq!(
                    classify_recovery(CHEST, PLAYER, &seen_player, &seen_chest),
                    Conflict
                );
            }
        }
    }

    #[test]
    fn replay_after_each_applied_image_requests_only_remaining_writes() {
        // Recovery can itself stop after either write. Once both match the
        // after images, repeated starts must never apply anything else.
        for chest_first in [true, false] {
            let (mut c, mut p) = (CHEST.before, PLAYER.before);
            assert_eq!(classify_recovery(CHEST, PLAYER, &c, &p), ApplyBoth);
            if chest_first {
                c = CHEST.after;
                assert_eq!(classify_recovery(CHEST, PLAYER, &c, &p), ApplyPlayer);
                p = PLAYER.after;
            } else {
                p = PLAYER.after;
                assert_eq!(classify_recovery(CHEST, PLAYER, &c, &p), ApplyChest);
                c = CHEST.after;
            }
            for _ in 0..3 {
                assert_eq!(classify_recovery(CHEST, PLAYER, &c, &p), AlreadyApplied);
            }
        }
    }
}
