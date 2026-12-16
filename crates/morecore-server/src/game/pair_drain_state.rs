//! Private reference state, not a live coordinator or authority to publish.
use std::sync::Arc;

use morecore_types::ChunkPos;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Scope {
    pub(super) login: u64,
    pub(super) dimension: &'static str,
    pub(super) chunk: ChunkPos,
    pub(super) generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Lane {
    Player = 0,
    Terrain = 1,
}

#[derive(Clone)]
pub(super) struct Ticket {
    id: Arc<()>,
    lane: Lane,
    scope: Scope,
}

enum LaneState {
    NotSubmitted,
    Submitted(Arc<()>),
    Acknowledged,
}

pub(super) struct AttemptId(Arc<()>);

struct Attempt {
    id: Arc<()>,
    scope: Scope,
    cancelled: bool,
    lanes: [LaneState; 2],
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Outcome {
    Ready,
    Released,
}

#[derive(Default)]
pub(super) struct PairDrain {
    active: Option<Attempt>,
}

impl PairDrain {
    pub(super) fn begin(&mut self, scope: Scope) -> Option<AttemptId> {
        if self.active.is_some() {
            return None;
        }
        let id = Arc::new(());
        self.active = Some(Attempt {
            id: id.clone(),
            scope,
            cancelled: false,
            lanes: [LaneState::NotSubmitted, LaneState::NotSubmitted],
        });
        Some(AttemptId(id))
    }

    /// Register only after a worker accepts the submission, on the same
    /// serialized owner turn. Delivery has to return this exact handle.
    pub(super) fn submitted(&mut self, attempt: &AttemptId, scope: Scope, lane: Lane) -> Option<Ticket> {
        let active = self.active.as_mut()?;
        let state = &mut active.lanes[lane as usize];
        if !Arc::ptr_eq(&active.id, &attempt.0)
            || active.cancelled
            || active.scope != scope
            || !matches!(state, LaneState::NotSubmitted)
        {
            return None;
        }
        let id = Arc::new(());
        *state = LaneState::Submitted(id.clone());
        Some(Ticket { id, lane, scope })
    }

    pub(super) fn cancel(&mut self, attempt: &AttemptId, scope: Scope) -> bool {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|active| active.scope == scope && Arc::ptr_eq(&active.id, &attempt.0))
        else {
            return false;
        };
        active.cancelled = true;
        true
    }

    /// A failed completion still drains its own lane, but no failed attempt
    /// can yield Ready. An unknown envelope never drains anything.
    pub(super) fn acknowledge(&mut self, scope: Scope, lane: Lane, ticket: &Ticket, success: bool) -> bool {
        let Some(active) = self.active.as_mut() else {
            return false;
        };
        let state = &mut active.lanes[lane as usize];
        if active.scope != scope
            || ticket.scope != scope
            || ticket.lane != lane
            || !matches!(state, LaneState::Submitted(id) if Arc::ptr_eq(id, &ticket.id))
        {
            return false;
        }
        *state = LaneState::Acknowledged;
        active.cancelled |= !success;
        true
    }

    /// Taking the outcome, not observing an intermediate ack, unlocks reuse.
    pub(super) fn finish(&mut self) -> Option<Outcome> {
        let active = self.active.as_ref()?;
        let outcome = if active.cancelled {
            if active
                .lanes
                .iter()
                .any(|lane| matches!(lane, LaneState::Submitted(_)))
            {
                return None;
            }
            Outcome::Released
        } else {
            if !active
                .lanes
                .iter()
                .all(|lane| matches!(lane, LaneState::Acknowledged))
            {
                return None;
            }
            Outcome::Ready
        };
        self.active = None;
        Some(outcome)
    }
}

#[test]
fn bound_acknowledgements_reject_wrong_scope_lane_duplicate_and_old_attempt() {
    let scope = Scope {
        login: 8,
        dimension: "minecraft:overworld",
        chunk: ChunkPos::new(-1, 0),
        generation: 1,
    };
    let mut drain = PairDrain::default();
    for player_first in [true, false] {
        let attempt = drain.begin(scope).unwrap();
        let player = drain.submitted(&attempt, scope, Lane::Player).unwrap();
        let terrain = drain.submitted(&attempt, scope, Lane::Terrain).unwrap();
        assert!(drain.submitted(&attempt, scope, Lane::Player).is_none());
        for wrong in [
            Scope { login: 9, ..scope },
            Scope {
                dimension: "minecraft:the_nether",
                ..scope
            },
            Scope {
                chunk: ChunkPos::new(0, -1),
                ..scope
            },
            Scope {
                generation: 2,
                ..scope
            },
        ] {
            assert!(!drain.acknowledge(wrong, Lane::Player, &player, true));
            assert!(!drain.cancel(&attempt, wrong));
        }
        let mut foreign = PairDrain::default();
        let foreign_attempt = foreign.begin(scope).unwrap();
        let foreign = foreign.submitted(&foreign_attempt, scope, Lane::Player).unwrap();
        assert!(!drain.acknowledge(scope, Lane::Player, &foreign, true));
        assert!(!drain.acknowledge(scope, Lane::Player, &terrain, true));
        let (first, last) = if player_first {
            (player, terrain)
        } else {
            (terrain, player)
        };
        assert!(drain.acknowledge(scope, first.lane, &first, true));
        assert!(!drain.acknowledge(scope, first.lane, &first, true));
        assert_eq!(drain.finish(), None);
        assert!(drain.acknowledge(scope, last.lane, &last, true));
        assert!(drain.begin(scope).is_none());
        assert_eq!(drain.finish(), Some(Outcome::Ready));
        assert_eq!(drain.finish(), None);

        // Even accidental reuse of the exact scope cannot revalidate old handles.
        let old_attempt = attempt;
        let attempt = drain.begin(scope).unwrap();
        assert!(!drain.cancel(&old_attempt, scope));
        assert!(drain.submitted(&old_attempt, scope, first.lane).is_none());
        let reset = drain.submitted(&attempt, scope, first.lane).unwrap();
        assert!(!drain.acknowledge(scope, first.lane, &first, true));
        assert!(!drain.acknowledge(scope, last.lane, &last, true));
        assert!(drain.cancel(&attempt, scope));
        assert_eq!(drain.finish(), None);
        assert!(drain.acknowledge(scope, reset.lane, &reset, true));
        assert_eq!(drain.finish(), Some(Outcome::Released));
    }
}

#[test]
fn cancellation_before_submission_releases_but_after_submission_drains_exact_lanes() {
    let scope = Scope {
        login: 8,
        dimension: "minecraft:overworld",
        chunk: ChunkPos::new(-1, 0),
        generation: 1,
    };
    let mut drain = PairDrain::default();
    let attempt = drain.begin(scope).unwrap();
    assert!(drain.cancel(&attempt, scope));
    assert!(drain.submitted(&attempt, scope, Lane::Player).is_none());
    assert_eq!(drain.finish(), Some(Outcome::Released));
    let attempt = drain.begin(scope).unwrap();
    let player = drain.submitted(&attempt, scope, Lane::Player).unwrap();
    let terrain = drain.submitted(&attempt, scope, Lane::Terrain).unwrap();
    assert!(drain.acknowledge(scope, Lane::Terrain, &terrain, false));
    assert!(
        drain
            .begin(Scope {
                generation: 2,
                ..scope
            })
            .is_none()
    );
    assert_eq!(drain.finish(), None);
    assert!(!drain.acknowledge(scope, Lane::Terrain, &terrain, true));
    assert!(drain.acknowledge(scope, Lane::Player, &player, true));
    assert_eq!(drain.finish(), Some(Outcome::Released));
    assert!(
        drain
            .begin(Scope {
                generation: 2,
                ..scope
            })
            .is_some()
    );
}
