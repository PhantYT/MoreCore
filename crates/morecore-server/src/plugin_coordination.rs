//! Owned, nonblocking coordinator state for the future PluginLock adapter.
//! It issues no OS or Java calls and never changes game or thread state.
use std::collections::BTreeSet;

use crate::plugin_block_view::{RegionBlockLease, ScopedBlockReader};
use crate::plugin_event_interest::{EventInterest, EventKind};
use crate::plugin_gate::{Actor, Admission, PluginGate};
use crate::plugin_host_scope::{HostLease, HostScope};
use crate::plugin_parking::{PluginParking, RegionId, Ticket};

#[derive(Default)]
pub struct PluginCoordination {
    gate: PluginGate,
    host_scope: HostScope,
    parking: PluginParking,
    active: Option<(Actor, Ticket)>,
    resuming: Option<Resume>,
}

struct Resume {
    owner: Actor,
    ticket: Ticket,
    pending: BTreeSet<RegionId>,
}

/// Notifications that need a ready parking generation but never grant a host
/// read lease. A mutable world event must use its dedicated placement path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PluginNotification {
    Join,
    Quit,
    Chat,
}

impl PluginNotification {
    fn interest(self) -> EventKind {
        match self {
            Self::Join => EventKind::Join,
            Self::Quit => EventKind::Quit,
            Self::Chat => EventKind::Chat,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NotificationNotAdmitted;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockPlaceDecision {
    Proceed,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BlockPlaceDispatchError<E> {
    NotAdmitted,
    Listener(E),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScopedBlockPlaceError<E> {
    NotAdmitted,
    HostUnavailable,
    Listener(E),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChatDecision {
    Deliver,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChatDispatchError<E> {
    NotAdmitted,
    Listener(E),
}

/// The fixed J0 worker has two synthetic generations; these identifiers are
/// not connection IDs and do not accept arbitrary chat payloads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedChatGeneration {
    First,
    Second,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedChatCase {
    AllowCandidate,
    CancelCandidate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedChatWireError<E> {
    Transport(E),
    InvalidReply,
}

impl OwnedChatGeneration {
    fn request(self, case: OwnedChatCase) -> &'static str {
        use OwnedChatCase::{AllowCandidate, CancelCandidate};
        match (self, case) {
            (Self::First, AllowCandidate) => "SESSION decide-chat 1 allow",
            (Self::First, CancelCandidate) => "SESSION decide-chat 1 cancel",
            (Self::Second, AllowCandidate) => "SESSION decide-chat 2 allow",
            (Self::Second, CancelCandidate) => "SESSION decide-chat 2 cancel",
        }
    }

    fn decision(self, reply: &str) -> Option<ChatDecision> {
        match (self, reply) {
            (Self::First, "OK SESSION CHAT 1 delivered") | (Self::Second, "OK SESSION CHAT 2 delivered") => {
                Some(ChatDecision::Deliver)
            }
            (Self::First, "OK SESSION CHAT 1 cancelled") | (Self::Second, "OK SESSION CHAT 2 cancelled") => {
                Some(ChatDecision::Cancelled)
            }
            _ => None,
        }
    }
}

impl PluginCoordination {
    /// None means the current owner is releasing parked peers and cannot reenter.
    pub fn enter(&mut self, actor: Actor) -> Option<Admission> {
        if self.resuming.as_ref().is_some_and(|resume| resume.owner == actor) {
            return None;
        }
        Some(self.gate.enter(actor))
    }

    pub fn cancel_waiter(&mut self, actor: Actor) -> bool {
        self.gate.cancel(actor)
    }

    pub fn leave(&mut self, actor: Actor) -> bool {
        if self.active.is_some() || self.resuming.is_some() {
            return false;
        }
        self.gate.leave(actor)
    }

    pub fn park(&mut self, actor: Actor, own_region: RegionId, peers: &[(RegionId, bool)]) -> Option<Ticket> {
        if self.resuming.is_some() {
            return None;
        }
        let ticket = self.parking.begin(&self.gate, actor, own_region, peers)?;
        self.active = Some((actor, ticket));
        Some(ticket)
    }

    pub fn parked(&mut self, ticket: Ticket, region: RegionId) -> bool {
        self.parking.acknowledge(&self.gate, ticket, region)
    }

    /// The host reports that a previously gate-waiting peer is about to
    /// resume. Revoke that acknowledgement before allowing work or callbacks.
    pub fn waiting_peer_withdrawn(&mut self, ticket: Ticket, peer: RegionId) -> bool {
        self.parking.withdraw_waiting(&self.gate, ticket, peer)
    }

    pub fn may_call(&self, actor: Actor, ticket: Ticket) -> bool {
        self.parking.ready(&self.gate, actor, ticket)
    }

    pub fn may_read_region(&self, actor: Actor, ticket: Ticket, region: RegionId) -> bool {
        self.parking.allows_region(&self.gate, actor, ticket, region)
    }

    /// Invoke an interested notification only under this actor's ready ticket.
    /// No interest is a successful skip, distinct from failed admission.
    pub fn dispatch_notification<T>(
        &self,
        actor: Actor,
        ticket: Ticket,
        interest: &EventInterest,
        notification: PluginNotification,
        notify: impl FnOnce() -> T,
    ) -> Result<Option<T>, NotificationNotAdmitted> {
        if !self.may_call(actor, ticket) {
            return Err(NotificationNotAdmitted);
        }
        Ok(interest.if_interested(notification.interest(), notify))
    }

    /// Decide whether to deliver an admitted chat without lending a world-read
    /// lease. No listener preserves delivery, but a listener error must not be
    /// mistaken for an allow result. The host still owns any actual delivery.
    pub fn before_chat<E>(
        &self,
        actor: Actor,
        ticket: Ticket,
        interest: &EventInterest,
        listener: impl FnOnce() -> Result<ChatDecision, E>,
    ) -> Result<ChatDecision, ChatDispatchError<E>> {
        self.dispatch_notification(actor, ticket, interest, PluginNotification::Chat, listener)
            .map_err(|_| ChatDispatchError::NotAdmitted)?
            .unwrap_or(Ok(ChatDecision::Deliver))
            .map_err(ChatDispatchError::Listener)
    }

    /// Adapt the explicitly selected J0 transport without letting malformed or
    /// foreign-generation replies authorize delivery. The injected exchange is
    /// not reached for denied admission or empty listener interest.
    pub fn before_owned_j0_chat<E>(
        &self,
        actor: Actor,
        ticket: Ticket,
        interest: &EventInterest,
        generation: OwnedChatGeneration,
        case: OwnedChatCase,
        exchange: impl FnOnce(&'static str) -> Result<String, E>,
    ) -> Result<ChatDecision, ChatDispatchError<OwnedChatWireError<E>>> {
        self.before_chat(actor, ticket, interest, || {
            let reply = exchange(generation.request(case)).map_err(OwnedChatWireError::Transport)?;
            generation
                .decision(&reply)
                .ok_or(OwnedChatWireError::InvalidReply)
        })
    }

    /// Ask about a proposed placement only inside the actor's ready region scope.
    /// An empty listener hint skips the callback, not admission. The caller must
    /// treat cancellation or any error as a refusal to commit the proposal.
    /// This does not mutate a chunk or change the underlying server placement path.
    pub fn before_block_place<E>(
        &self,
        actor: Actor,
        ticket: Ticket,
        region: RegionId,
        interest: &EventInterest,
        listener: impl FnOnce() -> Result<BlockPlaceDecision, E>,
    ) -> Result<BlockPlaceDecision, BlockPlaceDispatchError<E>> {
        if !self.may_read_region(actor, ticket, region) {
            return Err(BlockPlaceDispatchError::NotAdmitted);
        }
        interest
            .if_interested(EventKind::BlockPlace, listener)
            .unwrap_or(Ok(BlockPlaceDecision::Proceed))
            .map_err(BlockPlaceDispatchError::Listener)
    }

    /// Let an admitted listener spend host requests only while its callback runs.
    /// No listener means no lease; any error refuses to commit the placement.
    pub fn before_scoped_block_place<E>(
        &mut self,
        actor: Actor,
        ticket: Ticket,
        region: RegionId,
        interest: &EventInterest,
        listener: impl FnOnce(&mut HostLease<'_>) -> Result<BlockPlaceDecision, E>,
    ) -> Result<BlockPlaceDecision, ScopedBlockPlaceError<E>> {
        if !self.may_read_region(actor, ticket, region) {
            return Err(ScopedBlockPlaceError::NotAdmitted);
        }
        if !interest.might_dispatch(EventKind::BlockPlace) {
            return Ok(BlockPlaceDecision::Proceed);
        }
        self.host_scope
            .with_lease(actor.0, listener)
            .ok_or(ScopedBlockPlaceError::HostUnavailable)?
            .map_err(ScopedBlockPlaceError::Listener)
    }

    /// Expose only a borrowed read capability for the admitted host snapshot.
    pub fn before_block_place_with_reader<E>(
        &mut self,
        actor: Actor,
        ticket: Ticket,
        snapshot: &RegionBlockLease<'_>,
        interest: &EventInterest,
        listener: impl FnOnce(&mut ScopedBlockReader<'_, '_>) -> Result<BlockPlaceDecision, E>,
    ) -> Result<BlockPlaceDecision, ScopedBlockPlaceError<E>> {
        self.before_scoped_block_place(actor, ticket, snapshot.region(), interest, |lease| {
            listener(&mut snapshot.scoped(lease))
        })
    }

    /// Begin normal release or abort. The returned peers must confirm their
    /// resumes before another owner is allowed to acquire the gate.
    pub fn release(&mut self, actor: Actor, ticket: Ticket) -> Option<Vec<RegionId>> {
        if self.active != Some((actor, ticket)) {
            return None;
        }
        let regions = self.parking.finish(actor, ticket)?;
        self.active = None;
        self.resuming = Some(Resume {
            owner: actor,
            ticket,
            pending: regions.iter().copied().collect(),
        });
        Some(regions)
    }

    pub fn resumed(&mut self, ticket: Ticket, region: RegionId) -> bool {
        self.resuming
            .as_mut()
            .is_some_and(|r| r.ticket == ticket && r.pending.remove(&region))
    }

    pub fn finish_release(&mut self, actor: Actor, ticket: Ticket) -> bool {
        if !self
            .resuming
            .as_ref()
            .is_some_and(|r| r.owner == actor && r.ticket == ticket && r.pending.is_empty())
        {
            return false;
        }
        if !self.gate.leave(actor) {
            return false;
        }
        self.resuming = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_gate::Admission::{Acquired, Queued};

    #[test]
    fn owned_chat_wire_rejects_foreign_and_nonexact_replies() {
        use OwnedChatCase::AllowCandidate;
        use OwnedChatGeneration::Second;
        let actor = Actor(9);
        let mut coordinator = PluginCoordination::default();
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let ticket = coordinator.park(actor, RegionId(1), &[]).unwrap();
        let interest = EventInterest::default();
        assert_eq!(
            coordinator.before_owned_j0_chat::<()>(actor, ticket, &interest, Second, AllowCandidate, |_| {
                panic!("uninterested")
            }),
            Ok(ChatDecision::Deliver)
        );
        interest.publish(&[EventKind::Chat]);
        for malformed in [
            "OK SESSION CHAT 1 delivered",
            "OK SESSION CHAT 2 delivered\n",
            "ERR SESSION",
        ] {
            assert_eq!(
                coordinator.before_owned_j0_chat::<()>(
                    actor,
                    ticket,
                    &interest,
                    Second,
                    AllowCandidate,
                    |request| {
                        assert_eq!(request, "SESSION decide-chat 2 allow");
                        Ok(malformed.into())
                    }
                ),
                Err(ChatDispatchError::Listener(OwnedChatWireError::InvalidReply))
            );
        }
        assert_eq!(
            coordinator.before_owned_j0_chat(actor, ticket, &interest, Second, AllowCandidate, |_| Err(
                "offline"
            )),
            Err(ChatDispatchError::Listener(OwnedChatWireError::Transport(
                "offline"
            )))
        );
    }

    #[test]
    fn notification_preserves_pending_foreign_uninterested_and_revoked_outcomes() {
        let mut coordinator = PluginCoordination::default();
        let [owner, foreign] = [Actor(5), Actor(6)];
        let [own, peer] = [RegionId(7), RegionId(8)];
        let interest = EventInterest::default();
        assert_eq!(coordinator.enter(owner), Some(Acquired));
        let ticket = coordinator.park(owner, own, &[(peer, false)]).unwrap();
        let dispatch = |coordinator: &PluginCoordination, actor, notification| {
            coordinator.dispatch_notification(actor, ticket, &interest, notification, || "notified")
        };
        use PluginNotification::{Chat, Join, Quit};
        assert_eq!(dispatch(&coordinator, owner, Join), Err(NotificationNotAdmitted));
        interest.publish(&[EventKind::Join, EventKind::Quit, EventKind::BlockPlace]);
        assert_eq!(dispatch(&coordinator, owner, Join), Err(NotificationNotAdmitted));
        assert!(coordinator.parked(ticket, peer));
        assert_eq!(
            dispatch(&coordinator, foreign, Join),
            Err(NotificationNotAdmitted)
        );
        assert_eq!(dispatch(&coordinator, owner, Join), Ok(Some("notified")));
        assert_eq!(dispatch(&coordinator, owner, Quit), Ok(Some("notified")));
        assert_eq!(
            coordinator.dispatch_notification(owner, ticket, &interest, Chat, || panic!("uninterested")),
            Ok(None::<()>)
        );
        assert_eq!(coordinator.release(owner, ticket), Some(vec![peer]));
        assert_eq!(
            coordinator.dispatch_notification(owner, ticket, &interest, Quit, || panic!("released")),
            Err(NotificationNotAdmitted)
        );
        assert!(coordinator.resumed(ticket, peer));
        assert!(coordinator.finish_release(owner, ticket));
    }

    #[test]
    fn scoped_placement_revokes_host_calls_on_error_and_unwind() {
        let mut coordinator = PluginCoordination::default();
        let [actor, foreign] = [Actor(17), Actor(19)];
        let region = RegionId(12);
        assert_eq!(coordinator.enter(actor), Some(Acquired));
        let ticket = coordinator.park(actor, region, &[]).unwrap();
        let interest = EventInterest::default();
        assert_eq!(
            coordinator.before_scoped_block_place(actor, ticket, region, &interest, |_| -> Result<_, ()> {
                panic!("uninterested")
            }),
            Ok(BlockPlaceDecision::Proceed)
        );
        interest.publish(&[EventKind::BlockPlace]);
        assert_eq!(
            coordinator.before_scoped_block_place(foreign, ticket, region, &interest, |_| -> Result<_, ()> {
                panic!("foreign")
            }),
            Err(ScopedBlockPlaceError::NotAdmitted)
        );

        let mut generation = 0;
        assert_eq!(
            coordinator.before_scoped_block_place(actor, ticket, region, &interest, |lease| {
                generation = lease.generation();
                assert!(lease.consume());
                Err("bad reply")
            }),
            Err(ScopedBlockPlaceError::Listener("bad reply"))
        );
        assert!(!coordinator.host_scope.consume(17, generation));

        let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = coordinator.before_scoped_block_place(
                actor,
                ticket,
                region,
                &interest,
                |lease| -> Result<_, ()> {
                    generation = lease.generation();
                    assert!(lease.consume());
                    panic!("owned fixture unwind");
                },
            );
        }));
        assert!(panic_result.is_err());
        assert!(!coordinator.host_scope.consume(17, generation));

        assert_eq!(
            coordinator.before_scoped_block_place(actor, ticket, region, &interest, |lease| {
                assert_ne!(lease.generation(), generation);
                assert!(lease.consume());
                assert!(lease.consume());
                assert!(!lease.consume());
                Ok::<_, ()>(BlockPlaceDecision::Cancelled)
            }),
            Ok(BlockPlaceDecision::Cancelled)
        );
    }

    #[test]
    fn admission_and_interest_control_block_place_callback() {
        use BlockPlaceDecision::{Cancelled, Proceed};
        use BlockPlaceDispatchError::{Listener, NotAdmitted};
        let actor = Actor(1);
        let region = RegionId(2);
        let unlisted = RegionId(3);
        let events = EventInterest::default();
        let mut coord = PluginCoordination::default();
        assert_eq!(coord.enter(actor), Some(Acquired));
        let ticket = coord.park(actor, region, &[]).unwrap();
        let must_not_call = || -> Result<BlockPlaceDecision, ()> { panic!("called outside event scope") };
        assert_eq!(
            coord.before_block_place(actor, ticket, unlisted, &events, must_not_call),
            Err(NotAdmitted)
        );
        events.publish(&[EventKind::Join]);
        assert_eq!(
            coord.before_block_place(actor, ticket, region, &events, must_not_call),
            Ok(Proceed)
        );
        events.publish(&[EventKind::BlockPlace]);
        assert_eq!(
            coord.before_block_place(actor, ticket, region, &events, || Ok::<_, ()>(Cancelled)),
            Ok(Cancelled)
        );
        assert_eq!(
            coord.before_block_place(actor, ticket, region, &events, || Err(())),
            Err(Listener(()))
        );
        assert_eq!(coord.release(actor, ticket), Some(vec![]));
        assert_eq!(
            coord.before_block_place(actor, ticket, region, &events, must_not_call),
            Err(NotAdmitted)
        );
    }

    #[test]
    fn ready_scope_cannot_be_reused_for_an_unrequested_region() {
        let a = Actor(1);
        let [own, target, stranger] = [RegionId(1), RegionId(2), RegionId(3)];
        let mut coordinator = PluginCoordination::default();
        assert_eq!(coordinator.enter(a), Some(Acquired));
        let ticket = coordinator.park(a, own, &[(target, false)]).unwrap();
        assert!(!coordinator.may_read_region(a, ticket, own));
        assert!(coordinator.parked(ticket, target));
        assert!(coordinator.may_read_region(a, ticket, own));
        assert!(coordinator.may_read_region(a, ticket, target));
        assert!(!coordinator.may_read_region(a, ticket, stranger));
        assert_eq!(coordinator.release(a, ticket), Some(vec![target]));
        assert!(!coordinator.may_read_region(a, ticket, target));
    }

    #[test]
    fn caller_holds_gate_until_every_parked_region_has_resumed() {
        let [a, b] = [Actor(1), Actor(2)];
        let [mine, first, second, already_waiting] = [RegionId(1), RegionId(2), RegionId(3), RegionId(4)];
        let mut coordinator = PluginCoordination::default();
        assert_eq!(coordinator.enter(a), Some(Acquired));
        assert_eq!(coordinator.enter(b), Some(Queued));
        let ticket = coordinator
            .park(
                a,
                mine,
                &[(first, false), (second, false), (already_waiting, true)],
            )
            .unwrap();
        assert!(coordinator.parked(ticket, first));
        assert!(!coordinator.may_call(a, ticket));
        assert!(!coordinator.leave(a));
        assert!(coordinator.parked(ticket, second));
        assert!(coordinator.may_call(a, ticket));
        assert_eq!(coordinator.release(a, ticket), Some(vec![first, second]));
        assert!(!coordinator.may_call(a, ticket));
        assert_eq!(coordinator.enter(a), None);
        assert!(coordinator.resumed(ticket, first));
        assert!(!coordinator.resumed(ticket, already_waiting));
        assert!(!coordinator.finish_release(a, ticket));
        assert_eq!(coordinator.enter(b), Some(Queued));
        assert!(coordinator.resumed(ticket, second));
        assert!(coordinator.finish_release(a, ticket));
        assert_eq!(coordinator.enter(b), Some(Acquired));
    }

    #[test]
    fn abort_preserves_outer_reentry_and_rejects_stale_resume() {
        let a = Actor(1);
        let mut coordinator = PluginCoordination::default();
        assert_eq!(coordinator.enter(a), Some(Acquired));
        assert_eq!(coordinator.enter(a), Some(Acquired));
        let first = coordinator.park(a, RegionId(1), &[(RegionId(2), false)]).unwrap();
        assert_eq!(coordinator.release(a, first), Some(vec![]));
        assert!(coordinator.finish_release(a, first));
        let next = coordinator.park(a, RegionId(1), &[(RegionId(2), false)]).unwrap();
        assert!(!coordinator.parked(first, RegionId(2)));
        assert!(coordinator.parked(next, RegionId(2)));
        assert_eq!(coordinator.release(a, next), Some(vec![RegionId(2)]));
        assert!(!coordinator.resumed(first, RegionId(2)));
        assert!(coordinator.resumed(next, RegionId(2)));
        assert!(coordinator.finish_release(a, next));
    }

    #[test]
    fn bounded_worker_channels_preserve_safe_point_and_resume_order() {
        use std::{sync::mpsc, thread, time::Duration};

        let within = Duration::from_secs(8);
        thread::scope(|threads| {
            let [a, b] = [Actor(1), Actor(2)];
            let [own, north, south] = [RegionId(1), RegionId(2), RegionId(3)];
            let mut coordinator = PluginCoordination::default();
            assert_eq!(coordinator.enter(a), Some(Acquired));
            let ticket = coordinator
                .park(a, own, &[(north, false), (south, false)])
                .unwrap();
            let (events, rx) = mpsc::sync_channel(2);
            let worker = |region: RegionId| {
                let (command, inbox) = mpsc::sync_channel::<bool>(1);
                let witness = events.clone();
                threads.spawn(move || {
                    assert!(inbox.recv_timeout(within).unwrap(), "must park first");
                    witness.send((true, ticket, region)).unwrap();
                    assert!(!inbox.recv_timeout(within).unwrap(), "must resume second");
                    witness.send((false, ticket, region)).unwrap();
                });
                command
            };
            let n = worker(north);
            let s = worker(south);
            n.send(true).unwrap();
            assert_eq!(rx.recv_timeout(within).unwrap(), (true, ticket, north));
            assert!(coordinator.parked(ticket, north));
            assert!(!coordinator.may_call(a, ticket));
            s.send(true).unwrap();
            assert_eq!(rx.recv_timeout(within).unwrap(), (true, ticket, south));
            assert!(coordinator.parked(ticket, south));
            assert!(coordinator.may_call(a, ticket));
            assert_eq!(coordinator.release(a, ticket), Some(vec![north, south]));
            assert_eq!(coordinator.enter(b), Some(Queued));
            s.send(false).unwrap();
            assert_eq!(rx.recv_timeout(within).unwrap(), (false, ticket, south));
            assert!(coordinator.resumed(ticket, south));
            assert!(!coordinator.finish_release(a, ticket));
            n.send(false).unwrap();
            assert_eq!(rx.recv_timeout(within).unwrap(), (false, ticket, north));
            assert!(coordinator.resumed(ticket, north));
            assert!(coordinator.finish_release(a, ticket));
            assert_eq!(coordinator.enter(b), Some(Acquired));
        });
    }

    #[test]
    fn scoped_callback_preserves_every_rust_actor_identity_bit() {
        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        let region = RegionId(5);
        for id in [0, i32::MAX as u32 + 1, u32::MAX] {
            let actor = Actor(id);
            let mut coordinator = PluginCoordination::default();
            assert_eq!(coordinator.enter(actor), Some(Acquired));
            let ticket = coordinator.park(actor, region, &[]).unwrap();
            assert_eq!(
                coordinator.before_scoped_block_place(
                    Actor(id ^ 1),
                    ticket,
                    region,
                    &interest,
                    |_| -> Result<BlockPlaceDecision, ()> { panic!("foreign actor called") },
                ),
                Err(ScopedBlockPlaceError::NotAdmitted)
            );
            assert_eq!(
                coordinator.before_scoped_block_place(actor, ticket, region, &interest, |scope| {
                    assert!(scope.consume());
                    assert!(scope.consume());
                    assert!(!scope.consume());
                    Ok::<_, ()>(BlockPlaceDecision::Proceed)
                }),
                Ok(BlockPlaceDecision::Proceed)
            );
        }
    }

    #[test]
    fn withdrawing_a_waiting_peer_revokes_admission_until_it_parks() {
        let mut coordinator = PluginCoordination::default();
        let owner = Actor(27);
        let [own, waiting, parked, foreign] = [RegionId(2), RegionId(3), RegionId(4), RegionId(5)];
        assert_eq!(coordinator.enter(owner), Some(Acquired));
        let ticket = coordinator
            .park(owner, own, &[(waiting, true), (parked, false)])
            .unwrap();
        assert!(coordinator.parked(ticket, parked));
        assert!(coordinator.may_read_region(owner, ticket, waiting));
        assert!(!coordinator.waiting_peer_withdrawn(ticket, foreign));
        assert!(!coordinator.waiting_peer_withdrawn(ticket, parked));
        assert!(coordinator.waiting_peer_withdrawn(ticket, waiting));
        assert!(!coordinator.waiting_peer_withdrawn(ticket, waiting));
        assert!(!coordinator.may_call(owner, ticket));

        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        assert_eq!(
            coordinator.before_scoped_block_place(
                owner,
                ticket,
                own,
                &interest,
                |_| -> Result<BlockPlaceDecision, ()> { panic!("pending peer allowed a listener") },
            ),
            Err(ScopedBlockPlaceError::NotAdmitted)
        );

        assert!(coordinator.parked(ticket, waiting));
        assert!(coordinator.may_call(owner, ticket));
        assert_eq!(coordinator.release(owner, ticket), Some(vec![waiting, parked]));
        assert!(coordinator.resumed(ticket, waiting));
        assert!(coordinator.resumed(ticket, parked));
        assert!(coordinator.finish_release(owner, ticket));

        assert_eq!(coordinator.enter(owner), Some(Acquired));
        let fresh = coordinator.park(owner, own, &[(waiting, true)]).unwrap();
        assert!(!coordinator.waiting_peer_withdrawn(ticket, waiting));
        assert!(coordinator.may_call(owner, fresh));
    }
}
