//! Owned placement transaction model, separate from the server's live block
//! placement path. The host supplies the current chunk and its revision.
use morecore_data::BlockState;
use morecore_types::BlockPos;
use morecore_world::Chunk;

use crate::{
    plugin_block_view::{RegionBlockLease, ScopedBlockReader, ViewStamp},
    plugin_coordination::{
        BlockPlaceDecision, BlockPlaceDispatchError, PluginCoordination, ScopedBlockPlaceError,
    },
    plugin_event_interest::EventInterest,
    plugin_gate::Actor,
    plugin_parking::{RegionId, Ticket},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlacementOwner {
    pub actor: Actor,
    pub ticket: Ticket,
    /// Must identify the region that supplied the snapshot, not a plugin value.
    pub region: RegionId,
}

#[must_use]
pub struct PreparedBlockPlace {
    owner: PlacementOwner,
    stamp: ViewStamp,
    pos: BlockPos,
    expected: BlockState,
    replacement: BlockState,
}

#[must_use]
pub struct ApprovedBlockPlace(PreparedBlockPlace);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlacementError {
    NotAdmitted,
    InvalidTarget,
    StaleSnapshot,
    ChangedBlock,
    RevisionExhausted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreparedDispatchError<E> {
    Snapshot(PlacementError),
    Dispatch(ScopedBlockPlaceError<E>),
    ListenerPanicked,
}

#[derive(Debug, Eq, PartialEq)]
pub enum FailureRelease {
    /// Input/admission failed before the listener ran; the owner retains its scope.
    NotNeeded,
    /// Release was started. The host must acknowledge these peers and finish
    /// release, even when the list is empty.
    Started(Vec<RegionId>),
    /// The coordinator could not start release; do not assume ownership changed.
    Unavailable,
}

#[derive(Debug, Eq, PartialEq)]
pub struct PreparedReleaseError<E> {
    pub cause: PreparedDispatchError<E>,
    pub release: FailureRelease,
}

#[must_use]
pub enum TerminalPlacement {
    Approved(ApprovedBlockPlace),
    /// Release started. The host must acknowledge these peers and finish
    /// release, even when the list is empty.
    Cancelled(Vec<RegionId>),
    /// The listener cancelled, but the coordinator could not start release.
    CancelReleaseUnavailable,
}

#[derive(Debug, Eq, PartialEq)]
pub enum CommitRelease {
    /// The supplied owner or ticket was not admitted. No release was attempted.
    NotAdmitted,
    /// Release started. Acknowledge these peers and finish, even when empty.
    Started(Vec<RegionId>),
    /// Do not assume the ownership ended. Consult the separate commit result.
    Unavailable,
}

#[must_use]
pub struct TerminalCommit {
    pub commit: Result<(), PlacementError>,
    pub release: CommitRelease,
}

fn local_coords(chunk: &Chunk, stamp: ViewStamp, pos: BlockPos) -> Option<(i32, i32, i32)> {
    let offset = pos
        .y
        .checked_sub(chunk.min_y())
        .and_then(|y| u32::try_from(y).ok())?;
    (stamp.dimension == chunk.dimension()
        && stamp.chunk == chunk.pos()
        && pos.chunk() == chunk.pos()
        && offset < chunk.height())
    .then(|| (pos.x.rem_euclid(16), pos.y, pos.z.rem_euclid(16)))
}

impl PreparedBlockPlace {
    /// Start from a host-owned snapshot while the relevant region is admitted.
    pub fn prepare(
        coordinator: &PluginCoordination,
        owner: PlacementOwner,
        chunk: &Chunk,
        stamp: ViewStamp,
        pos: BlockPos,
        replacement: BlockState,
    ) -> Result<Self, PlacementError> {
        if !coordinator.may_read_region(owner.actor, owner.ticket, owner.region) {
            return Err(PlacementError::NotAdmitted);
        }
        let (x, y, z) = local_coords(chunk, stamp, pos).ok_or(PlacementError::InvalidTarget)?;
        let expected = chunk.block(x, y, z);
        if !replacement.is_valid() || !expected.is_valid() || replacement == expected {
            return Err(PlacementError::InvalidTarget);
        }
        // A terminal revision can never publish a change. Refuse before
        // allocating a callback lease or letting a listener observe it.
        if stamp.revision == u64::MAX {
            return Err(PlacementError::RevisionExhausted);
        }
        Ok(Self {
            owner,
            stamp,
            pos,
            expected,
            replacement,
        })
    }

    fn recheck(&self, chunk: &Chunk, stamp: ViewStamp) -> Result<(i32, i32, i32), PlacementError> {
        if stamp != self.stamp {
            return Err(PlacementError::StaleSnapshot);
        }
        let (x, y, z) = local_coords(chunk, stamp, self.pos).ok_or(PlacementError::InvalidTarget)?;
        if chunk.block(x, y, z) != self.expected {
            return Err(PlacementError::ChangedBlock);
        }
        Ok((x, y, z))
    }

    /// Revalidate before exposing this same immutable snapshot to a budgeted
    /// listener. After it returns, a successful decision is still only a
    /// permit: the exclusive host must separately compare-and-commit.
    pub fn dispatch_scoped<E>(
        self,
        coordinator: &mut PluginCoordination,
        chunk: &Chunk,
        stamp: ViewStamp,
        interest: &EventInterest,
        listener: impl FnOnce(&mut ScopedBlockReader<'_, '_>) -> Result<BlockPlaceDecision, E>,
    ) -> Result<Option<ApprovedBlockPlace>, PreparedDispatchError<E>> {
        if !coordinator.may_read_region(self.owner.actor, self.owner.ticket, self.owner.region) {
            return Err(PreparedDispatchError::Dispatch(
                ScopedBlockPlaceError::NotAdmitted,
            ));
        }
        self.recheck(chunk, stamp)
            .map_err(PreparedDispatchError::Snapshot)?;
        let snapshot = RegionBlockLease::from_snapshot(self.owner.region, chunk, stamp)
            .ok_or(PreparedDispatchError::Snapshot(PlacementError::InvalidTarget))?;
        let decision = coordinator
            .before_block_place_with_reader(
                self.owner.actor,
                self.owner.ticket,
                &snapshot,
                interest,
                listener,
            )
            .map_err(PreparedDispatchError::Dispatch)?;
        Ok((decision == BlockPlaceDecision::Proceed).then_some(ApprovedBlockPlace(self)))
    }

    /// Start releasing the owning attempt on an admitted listener error or unwind.
    /// Ordinary cancellation and rejected input do not affect ownership.
    pub fn dispatch_scoped_or_release<E>(
        self,
        coordinator: &mut PluginCoordination,
        chunk: &Chunk,
        stamp: ViewStamp,
        interest: &EventInterest,
        listener: impl FnOnce(&mut ScopedBlockReader<'_, '_>) -> Result<BlockPlaceDecision, E>,
    ) -> Result<Option<ApprovedBlockPlace>, PreparedReleaseError<E>> {
        enum ListenerExit<E> {
            Error(E),
            Unwound,
        }
        let owner = self.owner;
        self.dispatch_scoped(coordinator, chunk, stamp, interest, |reader| {
            // The owned host boundary does not unwind through its coordinator.
            // Catch only while this particular listener is running.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(reader)))
                .map_err(|_| ListenerExit::Unwound)?
                .map_err(ListenerExit::Error)
        })
        .map_err(|cause| {
            use PreparedDispatchError::{Dispatch, ListenerPanicked, Snapshot};
            use ScopedBlockPlaceError::{HostUnavailable, Listener, NotAdmitted};

            let cause = match cause {
                Snapshot(error) => Snapshot(error),
                Dispatch(NotAdmitted) => Dispatch(NotAdmitted),
                Dispatch(HostUnavailable) => Dispatch(HostUnavailable),
                Dispatch(Listener(ListenerExit::Error(error))) => Dispatch(Listener(error)),
                Dispatch(Listener(ListenerExit::Unwound)) | ListenerPanicked => ListenerPanicked,
            };
            let release = if matches!(&cause, Dispatch(Listener(_)) | ListenerPanicked) {
                coordinator
                    .release(owner.actor, owner.ticket)
                    .map_or(FailureRelease::Unavailable, FailureRelease::Started)
            } else {
                FailureRelease::NotNeeded
            };
            PreparedReleaseError { cause, release }
        })
    }

    /// Dispatch the final placement callback for this attempt. Cancellation
    /// starts release because there is no further write to commit. Approval
    /// intentionally leaves the attempt parked for compare-and-commit.
    pub fn dispatch_terminal_scoped<E>(
        self,
        coordinator: &mut PluginCoordination,
        chunk: &Chunk,
        stamp: ViewStamp,
        interest: &EventInterest,
        listener: impl FnOnce(&mut ScopedBlockReader<'_, '_>) -> Result<BlockPlaceDecision, E>,
    ) -> Result<TerminalPlacement, PreparedReleaseError<E>> {
        let owner = self.owner;
        match self.dispatch_scoped_or_release(coordinator, chunk, stamp, interest, listener)? {
            Some(permit) => Ok(TerminalPlacement::Approved(permit)),
            None => Ok(coordinator.release(owner.actor, owner.ticket).map_or(
                TerminalPlacement::CancelReleaseUnavailable,
                TerminalPlacement::Cancelled,
            )),
        }
    }

    /// Cancellation produces no permit, and callback errors propagate.
    pub fn dispatch<E>(
        self,
        coordinator: &PluginCoordination,
        interest: &EventInterest,
        listener: impl FnOnce() -> Result<BlockPlaceDecision, E>,
    ) -> Result<Option<ApprovedBlockPlace>, BlockPlaceDispatchError<E>> {
        let decision = coordinator.before_block_place(
            self.owner.actor,
            self.owner.ticket,
            self.owner.region,
            interest,
            listener,
        )?;
        Ok((decision == BlockPlaceDecision::Proceed).then_some(ApprovedBlockPlace(self)))
    }
}

impl ApprovedBlockPlace {
    /// Complete an owned terminal write attempt and start releasing its scope.
    /// Even failed snapshot revalidation ends a valid owner's attempt; a stale
    /// ticket or different owner can neither write nor release another scope.
    pub fn compare_and_commit_then_release(
        self,
        coordinator: &mut PluginCoordination,
        owner: PlacementOwner,
        stamp: &mut ViewStamp,
        chunk: &mut Chunk,
    ) -> TerminalCommit {
        let commit = self.compare_and_commit(coordinator, owner, stamp, chunk);
        let release = if commit == Err(PlacementError::NotAdmitted) {
            CommitRelease::NotAdmitted
        } else {
            coordinator
                .release(owner.actor, owner.ticket)
                .map_or(CommitRelease::Unavailable, CommitRelease::Started)
        };
        TerminalCommit { commit, release }
    }

    /// Consume the permit, compare the owner, snapshot revision and old block,
    /// then replace exactly one block and advance the host revision.
    /// The caller must present the actual owner and current revision together
    /// with exclusive access to its chunk; this helper never finds or loads one.
    pub fn compare_and_commit(
        self,
        coordinator: &PluginCoordination,
        owner: PlacementOwner,
        stamp: &mut ViewStamp,
        chunk: &mut Chunk,
    ) -> Result<(), PlacementError> {
        let prepared = self.0;
        if owner != prepared.owner || !coordinator.may_read_region(owner.actor, owner.ticket, owner.region) {
            return Err(PlacementError::NotAdmitted);
        }
        let (x, y, z) = prepared.recheck(chunk, *stamp)?;
        let revision = stamp
            .revision
            .checked_add(1)
            .ok_or(PlacementError::RevisionExhausted)?;
        chunk
            .set_block(x, y, z, prepared.replacement)
            .ok_or(PlacementError::InvalidTarget)?;
        stamp.revision = revision;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{plugin_event_interest::EventKind, plugin_gate::Admission};
    use morecore_types::{ChunkPos, Dimension};

    #[test]
    fn approved_block_place_cannot_commit_to_a_stale_owned_chunk() {
        let mut coordinator = PluginCoordination::default();
        let actor = Actor(10);
        let [own, peer] = [RegionId(3), RegionId(4)];
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let ticket = coordinator.park(actor, own, &[(peer, false)]).unwrap();
        let owner = PlacementOwner {
            actor,
            ticket,
            region: own,
        };
        let pos = BlockPos::new(-17, -64, -16);
        let baseline = ViewStamp {
            dimension: Dimension::Overworld,
            chunk: pos.chunk(),
            incarnation: 1,
            revision: 5,
        };
        let mut chunk = Chunk::new(baseline.chunk, -64, 384, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let build = |coordinator: &PluginCoordination, chunk: &Chunk, stamp| {
            PreparedBlockPlace::prepare(coordinator, owner, chunk, stamp, pos, stone)
        };
        assert!(matches!(
            build(&coordinator, &chunk, baseline),
            Err(PlacementError::NotAdmitted)
        ));
        assert!(coordinator.parked(ticket, peer));

        for invalid in [
            BlockPos::new(-16, -64, -16),
            BlockPos::new(-17, -65, -16),
            BlockPos::new(-17, 320, -16),
        ] {
            assert!(matches!(
                PreparedBlockPlace::prepare(&coordinator, owner, &chunk, baseline, invalid, stone),
                Err(PlacementError::InvalidTarget)
            ));
        }
        assert!(matches!(
            PreparedBlockPlace::prepare(&coordinator, owner, &chunk, baseline, pos, BlockState(u16::MAX)),
            Err(PlacementError::InvalidTarget)
        ));

        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        let approve = |coordinator: &PluginCoordination, chunk: &Chunk, stamp| {
            build(coordinator, chunk, stamp)
                .unwrap()
                .dispatch(coordinator, &interest, || {
                    Ok::<_, ()>(BlockPlaceDecision::Proceed)
                })
                .unwrap()
                .unwrap()
        };
        assert!(
            build(&coordinator, &chunk, baseline)
                .unwrap()
                .dispatch(&coordinator, &interest, || Ok::<_, ()>(
                    BlockPlaceDecision::Cancelled
                ))
                .unwrap()
                .is_none()
        );
        for spoofed in [
            PlacementOwner {
                actor: Actor(99),
                ..owner
            },
            PlacementOwner {
                region: peer,
                ..owner
            },
        ] {
            let mut current = baseline;
            assert_eq!(
                approve(&coordinator, &chunk, baseline).compare_and_commit(
                    &coordinator,
                    spoofed,
                    &mut current,
                    &mut chunk
                ),
                Err(PlacementError::NotAdmitted)
            );
            assert_eq!(current, baseline);
        }
        let mut wrong_chunk = Chunk::new(ChunkPos::new(-1, -1), -64, 384, 0);
        let mut current = baseline;
        assert_eq!(
            approve(&coordinator, &chunk, baseline).compare_and_commit(
                &coordinator,
                owner,
                &mut current,
                &mut wrong_chunk
            ),
            Err(PlacementError::InvalidTarget)
        );
        assert_eq!(current, baseline);
        assert_eq!(wrong_chunk.block(15, -64, 0), BlockState::AIR);

        // A revision change must refuse even if the expected block is unchanged.
        let mut current = ViewStamp {
            revision: 6,
            ..baseline
        };
        assert_eq!(
            approve(&coordinator, &chunk, baseline).compare_and_commit(
                &coordinator,
                owner,
                &mut current,
                &mut chunk
            ),
            Err(PlacementError::StaleSnapshot)
        );
        assert_eq!(current.revision, 6);
        assert_eq!(chunk.block(15, -64, 0), BlockState::AIR);

        // Defense in depth: a bad host revision cannot hide a changed target.
        let approved = approve(&coordinator, &chunk, current);
        chunk.set_block(15, -64, 0, dirt).unwrap();
        assert_eq!(
            approved.compare_and_commit(&coordinator, owner, &mut current, &mut chunk),
            Err(PlacementError::ChangedBlock)
        );
        assert_eq!(chunk.block(15, -64, 0), dirt);
        assert_eq!(current.revision, 6);

        let maxed = ViewStamp {
            revision: u64::MAX,
            ..baseline
        };
        assert!(matches!(
            build(&coordinator, &chunk, maxed),
            Err(PlacementError::RevisionExhausted)
        ));
        assert_eq!(chunk.block(15, -64, 0), dirt);

        let stale_permit = approve(&coordinator, &chunk, current);
        approve(&coordinator, &chunk, current)
            .compare_and_commit(&coordinator, owner, &mut current, &mut chunk)
            .unwrap();
        assert_eq!(chunk.block(15, -64, 0), stone);
        assert_eq!(current.revision, 7);
        assert_eq!(
            stale_permit.compare_and_commit(&coordinator, owner, &mut current, &mut chunk),
            Err(PlacementError::StaleSnapshot)
        );

        chunk.set_block(15, -64, 0, BlockState::AIR).unwrap();
        let released = approve(&coordinator, &chunk, current);
        assert_eq!(coordinator.release(actor, ticket), Some(vec![peer]));
        assert!(coordinator.resumed(ticket, peer));
        assert!(coordinator.finish_release(actor, ticket));
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let fresh = coordinator.park(actor, own, &[]).unwrap();
        assert_eq!(
            released.compare_and_commit(
                &coordinator,
                PlacementOwner {
                    ticket: fresh,
                    ..owner
                },
                &mut current,
                &mut chunk
            ),
            Err(PlacementError::NotAdmitted)
        );
        assert_eq!(chunk.block(15, -64, 0), BlockState::AIR);
        assert_eq!(current.revision, 7);
    }

    #[test]
    fn terminal_cancel_starts_even_empty_release_and_approval_retains_gate() {
        let mut coordinator = PluginCoordination::default();
        let [actor, next] = [Actor(10), Actor(11)];
        let region = RegionId(3);
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let ticket = coordinator.park(actor, region, &[]).unwrap();
        assert_eq!(coordinator.enter(next), Some(Admission::Queued));
        let owner = PlacementOwner {
            actor,
            ticket,
            region,
        };
        let pos = BlockPos::new(0, 0, 0);
        let mut stamp = ViewStamp {
            dimension: Dimension::Overworld,
            chunk: pos.chunk(),
            incarnation: 1,
            revision: 1,
        };
        let mut chunk = Chunk::new(stamp.chunk, -64, 384, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        let prepared = PreparedBlockPlace::prepare(&coordinator, owner, &chunk, stamp, pos, stone).unwrap();
        let cancelled = prepared
            .dispatch_terminal_scoped(&mut coordinator, &chunk, stamp, &interest, |_| {
                Ok::<_, ()>(BlockPlaceDecision::Cancelled)
            })
            .unwrap();
        assert!(matches!(cancelled, TerminalPlacement::Cancelled(ref peers) if peers.is_empty()));
        assert!(!coordinator.may_read_region(actor, ticket, region));
        assert_eq!(coordinator.enter(next), Some(Admission::Queued));
        assert!(coordinator.finish_release(actor, ticket));
        assert_eq!(chunk.block(0, 0, 0), BlockState::AIR);
        assert_eq!(stamp.revision, 1);

        assert_eq!(coordinator.enter(next), Some(Admission::Acquired));
        let fresh = coordinator.park(next, region, &[]).unwrap();
        let successor = PlacementOwner {
            actor: next,
            ticket: fresh,
            region,
        };
        let prepared =
            PreparedBlockPlace::prepare(&coordinator, successor, &chunk, stamp, pos, stone).unwrap();
        let TerminalPlacement::Approved(permit) = prepared
            .dispatch_terminal_scoped(&mut coordinator, &chunk, stamp, &interest, |_| {
                Ok::<_, ()>(BlockPlaceDecision::Proceed)
            })
            .unwrap()
        else {
            panic!("approval was not carried to the host");
        };
        assert!(coordinator.may_read_region(next, fresh, region));
        permit
            .compare_and_commit(&coordinator, successor, &mut stamp, &mut chunk)
            .unwrap();
        assert_eq!(chunk.block(0, 0, 0), stone);
        assert_eq!(stamp.revision, 2);
    }

    #[test]
    fn terminal_commit_starts_release_but_never_releases_the_wrong_owner() {
        let mut coordinator = PluginCoordination::default();
        let [actor, next] = [Actor(18), Actor(19)];
        let [region, peer] = [RegionId(4), RegionId(5)];
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let ticket = coordinator.park(actor, region, &[(peer, false)]).unwrap();
        assert!(coordinator.parked(ticket, peer));
        assert_eq!(coordinator.enter(next), Some(Admission::Queued));
        let owner = PlacementOwner {
            actor,
            ticket,
            region,
        };
        let pos = BlockPos::new(0, 1, 0);
        let mut stamp = ViewStamp {
            dimension: Dimension::Overworld,
            chunk: pos.chunk(),
            incarnation: 1,
            revision: 1,
        };
        let mut chunk = Chunk::new(stamp.chunk, -64, 384, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let interest = EventInterest::default();
        let approve = |coordinator: &mut PluginCoordination, who, chunk: &Chunk, stamp| {
            let prepared = PreparedBlockPlace::prepare(coordinator, who, chunk, stamp, pos, stone).unwrap();
            let TerminalPlacement::Approved(permit) = prepared
                .dispatch_terminal_scoped(
                    coordinator,
                    chunk,
                    stamp,
                    &interest,
                    |_| -> Result<BlockPlaceDecision, ()> { panic!("no listener is registered") },
                )
                .unwrap()
            else {
                panic!("expected permit");
            };
            permit
        };

        let attempt = approve(&mut coordinator, owner, &chunk, stamp).compare_and_commit_then_release(
            &mut coordinator,
            PlacementOwner { actor: next, ..owner },
            &mut stamp,
            &mut chunk,
        );
        assert_eq!(attempt.commit, Err(PlacementError::NotAdmitted));
        assert_eq!(attempt.release, CommitRelease::NotAdmitted);
        assert!(coordinator.may_read_region(actor, ticket, region));

        let stale = approve(&mut coordinator, owner, &chunk, stamp);
        stamp.revision = 2;
        let attempt = stale.compare_and_commit_then_release(&mut coordinator, owner, &mut stamp, &mut chunk);
        assert_eq!(attempt.commit, Err(PlacementError::StaleSnapshot));
        assert_eq!(attempt.release, CommitRelease::Started(vec![peer]));
        assert_eq!(chunk.block(0, 1, 0), BlockState::AIR);
        assert_eq!(stamp.revision, 2);
        assert_eq!(coordinator.enter(next), Some(Admission::Queued));
        assert!(!coordinator.finish_release(actor, ticket));
        assert!(coordinator.resumed(ticket, peer));
        assert!(coordinator.finish_release(actor, ticket));

        assert_eq!(coordinator.enter(next), Some(Admission::Acquired));
        let ticket = coordinator.park(next, region, &[]).unwrap();
        let owner = PlacementOwner {
            actor: next,
            ticket,
            region,
        };
        let permit = approve(&mut coordinator, owner, &chunk, stamp);
        let attempt = permit.compare_and_commit_then_release(&mut coordinator, owner, &mut stamp, &mut chunk);
        assert_eq!(attempt.commit, Ok(()));
        assert_eq!(attempt.release, CommitRelease::Started(vec![]));
        assert_eq!(chunk.block(0, 1, 0), stone);
        assert_eq!(stamp.revision, 3);
        assert!(!coordinator.may_read_region(next, ticket, region));
        assert!(coordinator.finish_release(next, ticket));
    }

    #[test]
    fn last_placement_revision_commits_once_without_opening_another_callback() {
        let mut coordinator = PluginCoordination::default();
        let actor = Actor(51);
        let region = RegionId(10);
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        let ticket = coordinator.park(actor, region, &[]).unwrap();
        let owner = PlacementOwner {
            actor,
            ticket,
            region,
        };
        let pos = BlockPos::new(0, 1, 0);
        let mut stamp = ViewStamp {
            dimension: Dimension::Overworld,
            chunk: pos.chunk(),
            incarnation: 1,
            revision: u64::MAX - 1,
        };
        let mut chunk = Chunk::new(stamp.chunk, -64, 384, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        let prepared = PreparedBlockPlace::prepare(&coordinator, owner, &chunk, stamp, pos, stone).unwrap();
        let permit = prepared
            .dispatch_scoped(&mut coordinator, &chunk, stamp, &interest, |reader| {
                assert_eq!(reader.read(stamp, pos).unwrap().block_data, "minecraft:air");
                Ok::<_, ()>(BlockPlaceDecision::Proceed)
            })
            .unwrap()
            .unwrap();
        permit
            .compare_and_commit(&coordinator, owner, &mut stamp, &mut chunk)
            .unwrap();
        assert_eq!(stamp.revision, u64::MAX);
        assert_eq!(chunk.block(0, 1, 0), stone);
        assert!(matches!(
            PreparedBlockPlace::prepare(&coordinator, owner, &chunk, stamp, pos, BlockState::AIR),
            Err(PlacementError::RevisionExhausted)
        ));
        assert_eq!(chunk.block(0, 1, 0), stone);
    }

    #[test]
    fn terminal_listener_unwind_revokes_the_scope_before_fifo_handoff() {
        let mut coordinator = PluginCoordination::default();
        let [actor, next] = [Actor(50), Actor(51)];
        let [own, peer] = [RegionId(1), RegionId(2)];
        assert_eq!(coordinator.enter(actor), Some(Admission::Acquired));
        assert_eq!(coordinator.enter(next), Some(Admission::Queued));
        let ticket = coordinator.park(actor, own, &[(peer, false)]).unwrap();
        assert!(coordinator.parked(ticket, peer));
        let owner = PlacementOwner {
            actor,
            ticket,
            region: peer,
        };
        let pos = BlockPos::new(0, 1, 0);
        let stamp = ViewStamp {
            dimension: Dimension::Overworld,
            chunk: pos.chunk(),
            incarnation: 1,
            revision: 1,
        };
        let chunk = Chunk::new(stamp.chunk, -64, 384, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let interest = EventInterest::default();
        interest.publish(&[EventKind::BlockPlace]);
        let prepared = PreparedBlockPlace::prepare(&coordinator, owner, &chunk, stamp, pos, stone).unwrap();
        let failed = prepared.dispatch_terminal_scoped(
            &mut coordinator,
            &chunk,
            stamp,
            &interest,
            |reader| -> Result<BlockPlaceDecision, ()> {
                assert!(reader.read(stamp, pos).is_some());
                panic!("fixed owned listener unwind");
            },
        );
        assert!(matches!(failed, Err(PreparedReleaseError {
            cause: PreparedDispatchError::ListenerPanicked,
            release: FailureRelease::Started(ref peers),
        }) if peers.as_slice() == [peer]));
        assert_eq!(chunk.block(0, 1, 0), BlockState::AIR);
        assert!(!coordinator.may_read_region(actor, ticket, peer));
        assert_eq!(coordinator.enter(next), Some(Admission::Queued));
        assert!(!coordinator.finish_release(actor, ticket));
        assert!(coordinator.resumed(ticket, peer));
        assert!(coordinator.finish_release(actor, ticket));

        assert_eq!(coordinator.enter(next), Some(Admission::Acquired));
        let fresh = coordinator.park(next, peer, &[]).unwrap();
        let successor = PlacementOwner {
            actor: next,
            ticket: fresh,
            region: peer,
        };
        let prepared =
            PreparedBlockPlace::prepare(&coordinator, successor, &chunk, stamp, pos, stone).unwrap();
        let decision =
            prepared.dispatch_terminal_scoped(&mut coordinator, &chunk, stamp, &interest, |reader| {
                assert!(reader.read(stamp, pos).is_some());
                assert!(reader.read(stamp, pos).is_some());
                assert!(reader.read(stamp, pos).is_none());
                Ok::<_, ()>(BlockPlaceDecision::Cancelled)
            });
        assert!(matches!(decision, Ok(TerminalPlacement::Cancelled(ref peers)) if peers.is_empty()));
        assert!(coordinator.finish_release(next, fresh));
    }
}
