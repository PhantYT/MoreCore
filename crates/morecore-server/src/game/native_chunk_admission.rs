//! An inactive, read-only barrier before possible off-tick Nether generation.
//! No caller is wired to normal world opening, view requests, or the save lane.
//! A missing observation is not a write permit: a future commit must recheck
//! durable absence on the same admitted owner before publishing anything.

use std::num::NonZeroU64;

use morecore_types::{ChunkPos, Dimension};
use morecore_world::Chunk;

use super::storage_io::{Completion, DiskReply, DiskWork, StorageIo, SubmitFailure, Ticket};
use crate::offline_nether_batch::{
    BatchError, MAX_NETHER_PREVIEW_CENTER, stage_selected_nether_stages_preview,
};

/// Correlates a probe with its worker owner and exact proposed work. The
/// coordinator supplies a fresh epoch per worker/lease, never a region id.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct NativeReadKey {
    owner: NonZeroU64,
    ticket: Ticket,
    seed: i64,
    pos: ChunkPos,
}

pub(super) struct NativeProbeFence {
    live: Option<NativeReadKey>,
    default_biome: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProbeStartError {
    OutsideOwnedWindow,
    Worker(SubmitFailure),
}

pub(super) enum NativeProbeOutcome {
    /// An alien reply cannot retire the reservation.
    Unrelated,
    Cancelled,
    AlreadyRetired,
    Present,
    /// Failed/corrupt reads are never equivalent to confirmed absence.
    ReadFailed,
    Missing(NativeGenerationRequest),
}

impl NativeProbeFence {
    pub(super) fn submit(
        io: &mut StorageIo,
        owner: NonZeroU64,
        seed: i64,
        pos: ChunkPos,
        default_biome: u16,
    ) -> Result<Self, ProbeStartError> {
        let allowed = -MAX_NETHER_PREVIEW_CENTER..=MAX_NETHER_PREVIEW_CENTER;
        if !allowed.contains(&pos.x) || !allowed.contains(&pos.z) {
            return Err(ProbeStartError::OutsideOwnedWindow);
        }
        let ticket = io
            .submit(DiskWork::ProbeSavedTerrain {
                pos,
                dimension: Dimension::Nether,
                default_biome,
            })
            .map_err(|refused| ProbeStartError::Worker(refused.why))?;
        Ok(Self {
            live: Some(NativeReadKey {
                owner,
                ticket,
                seed,
                pos,
            }),
            default_biome,
        })
    }

    #[cfg(test)]
    pub(super) fn for_dispatched_probe(
        owner: NonZeroU64,
        ticket: Ticket,
        seed: i64,
        pos: ChunkPos,
        default_biome: u16,
    ) -> Result<Self, ProbeStartError> {
        let allowed = -MAX_NETHER_PREVIEW_CENTER..=MAX_NETHER_PREVIEW_CENTER;
        if !allowed.contains(&pos.x) || !allowed.contains(&pos.z) {
            return Err(ProbeStartError::OutsideOwnedWindow);
        }
        Ok(Self {
            live: Some(NativeReadKey {
                owner,
                ticket,
                seed,
                pos,
            }),
            default_biome,
        })
    }

    pub(super) fn observe(
        &mut self,
        owner: Option<NonZeroU64>,
        completion: &Completion,
    ) -> NativeProbeOutcome {
        use NativeProbeOutcome::*;
        let Some(key) = self.live else {
            return AlreadyRetired;
        };
        if owner != Some(key.owner) {
            self.live = None;
            return Cancelled;
        }
        if completion.ticket != key.ticket {
            return Unrelated;
        }
        let outcome = match &completion.result {
            Ok(DiskReply::SavedTerrain {
                pos,
                dimension: Dimension::Nether,
                present,
            }) if *pos == key.pos => {
                if *present {
                    Present
                } else {
                    Missing(NativeGenerationRequest(key))
                }
            }
            Err(failure)
                if matches!(
                    &failure.work,
                    DiskWork::ProbeSavedTerrain { pos, dimension: Dimension::Nether, default_biome }
                        if *pos == key.pos && *default_biome == self.default_biome
                ) =>
            {
                ReadFailed
            }
            _ => return Unrelated,
        };
        self.live = None;
        outcome
    }
}

/// Single-use permission to compute one private candidate, not an instruction
/// to write a world or publish a chunk to players.
pub(super) struct NativeGenerationRequest(NativeReadKey);

impl NativeGenerationRequest {
    pub(super) fn key(&self) -> NativeReadKey {
        self.0
    }

    pub(super) fn generate(
        self,
        owner: Option<NonZeroU64>,
    ) -> Result<Option<NativeGenerationReceipt>, BatchError> {
        let key = self.0;
        if owner != Some(key.owner) {
            return Ok(None);
        }
        let terrain = stage_selected_nether_stages_preview(key.seed, key.pos, 2)?.center;
        Ok(Some(NativeGenerationReceipt { key, terrain }))
    }
}

/// Volatile result only. Revalidate the caller's current lease and exact
/// request even if a different region now holds the view ticket.
pub(super) struct NativeGenerationReceipt {
    key: NativeReadKey,
    terrain: Chunk,
}

impl NativeGenerationReceipt {
    pub(super) fn into_terrain(self, owner: Option<NonZeroU64>, expected: NativeReadKey) -> Option<Chunk> {
        (owner == Some(expected.owner)
            && self.key == expected
            && self.terrain.pos() == expected.pos
            && self.terrain.dimension() == Dimension::Nether
            && self.terrain.min_y() == Dimension::Nether.min_y()
            && self.terrain.height() == Dimension::Nether.height())
        .then_some(self.terrain)
    }
}

/// A caller must keep the same exclusive world-owner lease and disk worker
/// from probe through acknowledgement. The worker's new-record save rechecks
/// the physical slot; this private contract does not install any terrain.
pub(super) struct NativeSaveFence {
    key: NativeReadKey,
    ticket: Ticket,
    consumed: bool,
}

impl NativeGenerationReceipt {
    pub(super) fn key(&self) -> NativeReadKey {
        self.key
    }

    pub(super) fn submit_new(
        self,
        owner: Option<NonZeroU64>,
        expected: NativeReadKey,
        io: &mut StorageIo,
    ) -> Result<Option<NativeSaveFence>, SubmitFailure> {
        let Some(terrain) = self.into_terrain(owner, expected) else {
            return Ok(None);
        };
        let ticket = io
            .submit(DiskWork::SaveChunk(Box::new(
                super::world_disk::StoredChunk::new(terrain),
            )))
            .map_err(|rejected| rejected.why)?;
        Ok(Some(NativeSaveFence {
            key: expected,
            ticket,
            consumed: false,
        }))
    }
}

impl NativeSaveFence {
    pub(super) fn ticket(&self) -> Ticket {
        self.ticket
    }

    /// Adopt exactly the snapshot attached to the accepted durable reply.
    /// Return unrelated completions unconsumed for the shared worker dispatcher.
    pub(super) fn publish(
        &mut self,
        owner: Option<NonZeroU64>,
        completed: Completion,
        chunks: &mut super::world::Chunks,
        tick: u64,
    ) -> Result<bool, Completion> {
        if completed.ticket != self.ticket {
            // An ownership change still permanently invalidates the fence.
            self.acknowledge(owner, &completed);
            return Err(completed);
        }
        if !self.acknowledge(owner, &completed) {
            return Ok(false);
        }
        let Ok(DiskReply::ChunkSaved(stored)) = completed.result else {
            unreachable!("acknowledge requires a saved chunk");
        };
        Ok(chunks.insert_stored(*stored, tick))
    }

    pub(super) fn acknowledge(&mut self, owner: Option<NonZeroU64>, completed: &Completion) -> bool {
        if self.consumed || owner != Some(self.key.owner) {
            self.consumed = true;
            return false;
        }
        if completed.ticket != self.ticket {
            return false;
        }
        self.consumed = true;
        matches!(&completed.result, Ok(DiskReply::ChunkSaved(saved))
            if saved.has_disk_revision()
                && saved.chunk().pos() == self.key.pos
                && saved.chunk().dimension() == Dimension::Nether)
    }
}

/// At most one selected generation may run or wait to be collected. The
/// coordinator cannot queue a second full window behind an uncollected result.
pub(super) struct NativeComputeLane {
    pool: rayon::ThreadPool,
    send: crossbeam_channel::Sender<NativeComputeReply>,
    recv: crossbeam_channel::Receiver<NativeComputeReply>,
    active: Option<NativeReadKey>,
    cancelled: bool,
}

struct NativeComputeReply {
    key: NativeReadKey,
    outcome: Result<Option<NativeGenerationReceipt>, BatchError>,
}

pub(super) enum NativeComputePoll {
    Pending,
    Cancelled,
    Failed(BatchError),
    Ready(NativeGenerationReceipt),
}

impl NativeComputeLane {
    pub(super) fn new() -> Result<Self, rayon::ThreadPoolBuildError> {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .thread_name(|_| "morecore-native-preview-dispatch".into())
            .build()?;
        let (send, recv) = crossbeam_channel::bounded(1);
        Ok(Self {
            pool,
            send,
            recv,
            active: None,
            cancelled: false,
        })
    }

    /// The caller retains ownership of a request refused for capacity or epoch.
    pub(super) fn submit(
        &mut self,
        owner: Option<NonZeroU64>,
        request: NativeGenerationRequest,
    ) -> Result<(), NativeGenerationRequest> {
        let key = request.key();
        if self.active.is_some() || owner != Some(key.owner) {
            return Err(request);
        }
        self.active = Some(key);
        self.cancelled = false;
        let send = self.send.clone();
        self.pool.spawn(move || {
            let outcome = request.generate(owner);
            // Capacity is one and no second task can be admitted before
            // collection, so the compute thread never waits for the caller.
            let _ = send.try_send(NativeComputeReply { key, outcome });
        });
        Ok(())
    }

    pub(super) fn poll(&mut self, owner: Option<NonZeroU64>) -> NativeComputePoll {
        if self.active.is_some_and(|key| owner != Some(key.owner)) {
            self.cancelled = true;
        }
        let Ok(reply) = self.recv.try_recv() else {
            return NativeComputePoll::Pending;
        };
        if self.active != Some(reply.key) {
            return NativeComputePoll::Pending;
        }
        self.active = None;
        if self.cancelled {
            return NativeComputePoll::Cancelled;
        }
        match reply.outcome {
            Ok(Some(receipt)) => NativeComputePoll::Ready(receipt),
            Ok(None) => NativeComputePoll::Cancelled,
            Err(error) => NativeComputePoll::Failed(error),
        }
    }
}

/// Single operation owning its storage worker from the first probe through
/// durable adoption, and borrowing the original volatile destination for the
/// whole operation. Neither the worker nor the destination can be retargeted
/// while a reply is outstanding.
pub(super) struct NativeLeaseJob<'holder> {
    owner: NonZeroU64,
    holder: &'holder mut super::world::Chunks,
    io: StorageIo,
    compute: NativeComputeLane,
    phase: NativeLeasePhase,
}

enum NativeLeasePhase {
    Probe(NativeProbeFence),
    Compute(NativeReadKey),
    Save(NativeSaveFence),
    Retired,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum NativeLeasePoll {
    Pending,
    Present,
    Published,
    Refused,
    Retired,
}

impl<'holder> NativeLeaseJob<'holder> {
    pub(super) fn start(
        root: std::path::PathBuf,
        owner: NonZeroU64,
        seed: i64,
        pos: ChunkPos,
        default_biome: u16,
        holder: &'holder mut super::world::Chunks,
    ) -> std::io::Result<Self> {
        let compute = NativeComputeLane::new().map_err(std::io::Error::other)?;
        let mut io = StorageIo::start_in_dimension(root, 1, Dimension::Nether)?;
        let probe = NativeProbeFence::submit(&mut io, owner, seed, pos, default_biome)
            .map_err(|error| std::io::Error::other(format!("{error:?}")))?;
        Ok(Self {
            owner,
            holder,
            io,
            compute,
            phase: NativeLeasePhase::Probe(probe),
        })
    }

    /// Revoke publication and stop accepting saves. Advance once per tick
    /// until true; dropping the job before then can still join the disk worker.
    /// A save already accepted by storage may finish durably, but cannot update
    /// the volatile holder after revocation.
    pub(super) fn poll_cancelled_drained(&mut self) -> bool {
        self.phase = NativeLeasePhase::Retired;
        self.io.begin_close();
        let _ = self.compute.poll(None);
        if !self.io.worker_exited() || self.compute.active.is_some() {
            return false;
        }
        // The worker has exited, so any accepted acknowledgement is already
        // visible. Capacity is one. Consume without calling publish.
        let _ = self.io.poll();
        true
    }

    pub(super) fn poll(&mut self, owner: Option<NonZeroU64>, tick: u64) -> NativeLeasePoll {
        use NativeLeasePoll::*;
        use crossbeam_channel::TryRecvError;
        let phase = std::mem::replace(&mut self.phase, NativeLeasePhase::Retired);
        if matches!(phase, NativeLeasePhase::Retired) {
            return Retired;
        }
        if owner != Some(self.owner) {
            return Refused;
        }
        self.phase = match phase {
            NativeLeasePhase::Probe(mut probe) => match self.io.poll() {
                Ok(reply) => match probe.observe(owner, &reply) {
                    NativeProbeOutcome::Present => return Present,
                    NativeProbeOutcome::Missing(request) => {
                        let key = request.key();
                        if self.compute.submit(owner, request).is_err() {
                            return Refused;
                        }
                        NativeLeasePhase::Compute(key)
                    }
                    _ => return Refused,
                },
                Err(TryRecvError::Empty) => NativeLeasePhase::Probe(probe),
                Err(TryRecvError::Disconnected) => return Refused,
            },
            NativeLeasePhase::Compute(key) => match self.compute.poll(owner) {
                NativeComputePoll::Pending => NativeLeasePhase::Compute(key),
                NativeComputePoll::Ready(receipt) => {
                    let Ok(Some(save)) = receipt.submit_new(owner, key, &mut self.io) else {
                        return Refused;
                    };
                    NativeLeasePhase::Save(save)
                }
                _ => return Refused,
            },
            NativeLeasePhase::Save(mut save) => match self.io.poll() {
                Ok(reply) => {
                    return if matches!(save.publish(owner, reply, self.holder, tick), Ok(true)) {
                        Published
                    } else {
                        Refused
                    };
                }
                Err(TryRecvError::Empty) => NativeLeasePhase::Save(save),
                Err(TryRecvError::Disconnected) => return Refused,
            },
            NativeLeasePhase::Retired => return Retired,
        };
        Pending
    }
}

#[cfg(test)]
mod tests {
    use super::super::{storage_io::DiskFailure, world_disk::WorldDiskError};
    use super::*;

    const CENTER: ChunkPos = ChunkPos::new(-1, -16);

    fn key() -> NativeReadKey {
        NativeReadKey {
            owner: NonZeroU64::new(1).unwrap(),
            ticket: 5,
            seed: 0,
            pos: CENTER,
        }
    }

    fn fence(key: NativeReadKey) -> NativeProbeFence {
        NativeProbeFence {
            live: Some(key),
            default_biome: 8,
        }
    }

    fn probe(ticket: Ticket, pos: ChunkPos, dimension: Dimension, present: bool) -> Completion {
        Completion {
            ticket,
            result: Ok(DiskReply::SavedTerrain {
                pos,
                dimension,
                present,
            }),
        }
    }

    #[test]
    fn native_lease_cancel_after_save_drains_without_volatile_adoption() {
        use std::{
            fs,
            time::{Duration, Instant},
        };

        let dir = std::env::temp_dir().join(format!("morecore-native-drain-{:032x}", rand::random::<u128>()));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fs::create_dir(&dir).unwrap();
        let root = Cleanup(dir);
        let owner = NonZeroU64::new(1).unwrap();
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        let mut holder = super::super::world::Chunks::default();
        let mut job = NativeLeaseJob::start(root.0.clone(), owner, 0, CENTER, biome, &mut holder).unwrap();
        let start = Instant::now();
        while !matches!(job.phase, NativeLeasePhase::Save(_)) {
            assert_eq!(job.poll(Some(owner), 1), NativeLeasePoll::Pending);
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        while !job.poll_cancelled_drained() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(job.poll(Some(owner), 1), NativeLeasePoll::Retired);
        drop(job);
        assert!(!holder.is_loaded(CENTER));
        let dim = Dimension::Nether;
        let mut disk = super::super::world_disk::WorldDisk::open_in_dimension(&root.0, dim).unwrap();
        assert!(
            disk.load_chunk(CENTER, dim.min_y(), dim.height(), biome)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn native_lease_owned_worker_revokes_permanently_and_only_publishes_durable_nether() {
        use std::{
            fs,
            time::{Duration, Instant},
        };
        let dir = std::env::temp_dir().join(format!("morecore-native-lease-{:032x}", rand::random::<u128>()));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        fs::create_dir(&dir).unwrap();
        let root = Cleanup(dir);
        let owner = NonZeroU64::new(1).unwrap();
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        let mut chunks = super::super::world::Chunks::default();
        {
            let mut job =
                NativeLeaseJob::start(root.0.clone(), owner, 0, CENTER, biome, &mut chunks).unwrap();
            assert_eq!(job.poll(NonZeroU64::new(2), 1), NativeLeasePoll::Refused);
            assert_eq!(job.poll(Some(owner), 1), NativeLeasePoll::Retired);
            assert!(!job.holder.is_loaded(CENTER));
        }
        let mut job = NativeLeaseJob::start(root.0.clone(), owner, 0, CENTER, biome, &mut chunks).unwrap();
        let start = Instant::now();
        loop {
            match job.poll(Some(owner), 1) {
                NativeLeasePoll::Pending => {
                    assert!(!job.holder.is_loaded(CENTER));
                    assert!(start.elapsed() < Duration::from_secs(10));
                    std::thread::sleep(Duration::from_millis(1));
                }
                NativeLeasePoll::Published => break,
                other => panic!("unexpected lease result: {other:?}"),
            }
        }
        assert!(job.holder.is_loaded(CENTER));
        assert_eq!(job.poll(Some(owner), 1), NativeLeasePoll::Retired);
        drop(job);
        assert!(chunks.is_loaded(CENTER));
        let dim = Dimension::Nether;
        let mut disk = super::super::world_disk::WorldDisk::open_in_dimension(&root.0, dim).unwrap();
        assert!(
            disk.load_chunk(CENTER, dim.min_y(), dim.height(), biome)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn native_compute_lane_bounds_outstanding_work_and_discards_old_owner_receipt() {
        use std::time::{Duration, Instant};
        let key = key();
        let other_owner = NonZeroU64::new(2).unwrap();
        let mut lane = NativeComputeLane::new().unwrap();
        assert!(
            lane.submit(Some(other_owner), NativeGenerationRequest(key))
                .is_err()
        );
        assert!(lane.submit(Some(key.owner), NativeGenerationRequest(key)).is_ok());
        let next = NativeReadKey {
            owner: other_owner,
            ticket: key.ticket + 1,
            ..key
        };
        let request = lane
            .submit(Some(other_owner), NativeGenerationRequest(next))
            .err()
            .unwrap();
        assert_eq!(request.key(), next);
        let wait = |lane: &mut NativeComputeLane| {
            let start = Instant::now();
            loop {
                match lane.poll(Some(other_owner)) {
                    NativeComputePoll::Pending => {
                        assert!(start.elapsed() < Duration::from_secs(10));
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    result => break result,
                }
            }
        };
        assert!(matches!(wait(&mut lane), NativeComputePoll::Cancelled));
        assert!(lane.submit(Some(other_owner), request).is_ok());
        let receipt = match wait(&mut lane) {
            NativeComputePoll::Ready(receipt) => receipt,
            NativeComputePoll::Failed(error) => panic!("native compute failed: {error:?}"),
            _ => panic!("expected the new owner's receipt"),
        };
        let terrain = receipt.into_terrain(Some(other_owner), next).unwrap();
        assert_eq!(terrain.block(-11, 38, -245).block().name, "magma_block");
        assert!(matches!(lane.poll(Some(other_owner)), NativeComputePoll::Pending));
    }

    #[test]
    fn native_probe_only_issues_generation_for_exact_live_confirmed_absence() {
        use NativeProbeOutcome::*;
        let key = key();
        let ordinary = probe(key.ticket, key.pos, Dimension::Nether, false);
        assert!(matches!(fence(key).observe(None, &ordinary), Cancelled));
        let mut pending = fence(key);
        for foreign in [
            probe(key.ticket + 1, key.pos, Dimension::Nether, false),
            probe(key.ticket, ChunkPos::new(0, -16), Dimension::Nether, false),
            probe(key.ticket, key.pos, Dimension::Overworld, false),
            Completion {
                ticket: key.ticket,
                result: Ok(DiskReply::Chunk {
                    pos: key.pos,
                    chunk: None,
                }),
            },
        ] {
            assert!(matches!(pending.observe(Some(key.owner), &foreign), Unrelated));
        }
        let Missing(request) = pending.observe(Some(key.owner), &ordinary) else {
            panic!("exact negative read did not issue a generation request");
        };
        assert_eq!(request.key(), key);
        assert!(matches!(
            pending.observe(Some(key.owner), &ordinary),
            AlreadyRetired
        ));

        let mut stale = fence(key);
        assert!(matches!(stale.observe(NonZeroU64::new(2), &ordinary), Cancelled));
        assert!(matches!(
            stale.observe(Some(key.owner), &ordinary),
            AlreadyRetired
        ));

        let failure = Completion {
            ticket: key.ticket,
            result: Err(DiskFailure {
                error: WorldDiskError::Io(std::io::Error::other("invalid stored record")),
                work: DiskWork::ProbeSavedTerrain {
                    pos: key.pos,
                    dimension: Dimension::Nether,
                    default_biome: 8,
                },
            }),
        };
        let mut corrupt = fence(key);
        assert!(matches!(corrupt.observe(Some(key.owner), &failure), ReadFailed));
        assert!(matches!(
            corrupt.observe(Some(key.owner), &ordinary),
            AlreadyRetired
        ));
        assert!(matches!(
            fence(key).observe(
                Some(key.owner),
                &probe(key.ticket, key.pos, Dimension::Nether, true)
            ),
            Present
        ));
    }

    #[test]
    fn native_owner_fixture_publishes_only_after_current_durable_ack() {
        use super::super::world::Chunks;
        use std::{
            fs,
            path::PathBuf,
            time::{Duration, Instant},
        };

        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dim = Dimension::Nether;
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        let owner = NonZeroU64::new(1).unwrap();
        for change_owner in [false, true] {
            let path = std::env::temp_dir().join(format!(
                "morecore-native-ack-publication-{:032x}",
                rand::random::<u128>()
            ));
            fs::create_dir(&path).unwrap();
            let root = Cleanup(path);
            let mut io = StorageIo::start_in_dimension(root.0.clone(), 1, dim).unwrap();
            let mut pending = NativeProbeFence::submit(&mut io, owner, 0, CENTER, biome).unwrap();
            let observed = io.wait().unwrap();
            let NativeProbeOutcome::Missing(request) = pending.observe(Some(owner), &observed) else {
                panic!("expected exact durable absence");
            };
            let key = request.key();
            let mut lane = NativeComputeLane::new().unwrap();
            assert!(lane.submit(Some(owner), request).is_ok());
            let start = Instant::now();
            let receipt = loop {
                match lane.poll(Some(owner)) {
                    NativeComputePoll::Ready(receipt) => break receipt,
                    NativeComputePoll::Pending => {
                        assert!(start.elapsed() < Duration::from_secs(10));
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    NativeComputePoll::Failed(error) => {
                        panic!("fixture generation failed: {error:?}")
                    }
                    NativeComputePoll::Cancelled => panic!("unexpected cancellation"),
                }
            };
            let mut save = receipt.submit_new(Some(owner), key, &mut io).unwrap().unwrap();
            let mut volatile = Chunks::default();
            assert!(!volatile.is_loaded(CENTER));
            let complete = io.wait().unwrap();
            let current = if change_owner {
                NonZeroU64::new(2)
            } else {
                Some(owner)
            };
            let unrelated = probe(complete.ticket.wrapping_add(1), CENTER, Dimension::Nether, false);
            assert!(save.publish(Some(owner), unrelated, &mut volatile, 1).is_err());
            assert!(!volatile.is_loaded(CENTER));
            let Ok(accepted) = save.publish(current, complete, &mut volatile, 1) else {
                panic!("exact durable reply was not consumed");
            };
            assert_eq!(accepted, !change_owner);
            if accepted {
                assert_eq!(
                    volatile
                        .light_snapshot(CENTER)
                        .unwrap()
                        .block(-11, 38, -245)
                        .block()
                        .name,
                    "magma_block"
                );
            }
            assert_eq!(volatile.is_loaded(CENTER), !change_owner);
            assert!(io.finish().unwrap().is_empty());
            let mut disk = super::super::world_disk::WorldDisk::open_in_dimension(&root.0, dim).unwrap();
            assert!(
                disk.load_chunk(CENTER, dim.min_y(), dim.height(), biome)
                    .unwrap()
                    .is_some()
            );
        }
    }

    #[test]
    fn native_admission_save_rechecks_absence_and_refuses_intervening_commit() {
        use std::{fs, path::PathBuf};
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let path = std::env::temp_dir().join(format!(
            "morecore-native-save-fence-{:032x}",
            rand::random::<u128>()
        ));
        fs::create_dir(&path).unwrap();
        let root = Cleanup(path);
        let dim = Dimension::Nether;
        let owner = NonZeroU64::new(1).unwrap();
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        let mut io = StorageIo::start_in_dimension(root.0.clone(), 1, dim).unwrap();
        let mut read = NativeProbeFence::submit(&mut io, owner, 0, CENTER, biome).unwrap();
        let NativeProbeOutcome::Missing(request) = read.observe(Some(owner), &io.wait().unwrap()) else {
            panic!("expected an exact missing result");
        };
        let key = request.key();
        let candidate = request.generate(Some(owner)).unwrap().unwrap();

        // Another operation on this same exclusive worker wins the slot while
        // the generated candidate is detached. Its compressed record must survive.
        let mut winner = Chunk::new_in_dimension(CENTER, dim.min_y(), dim.height(), biome, dim);
        let expected = morecore_data::BlockState::default_of("blackstone").unwrap();
        winner.set_block(1, 38, 1, expected).unwrap();
        let ticket = io
            .submit(DiskWork::SaveChunk(Box::new(
                super::super::world_disk::StoredChunk::new(winner),
            )))
            .map_err(|e| e.why)
            .unwrap();
        let won = io.wait().unwrap();
        assert_eq!(won.ticket, ticket);
        assert!(matches!(won.result, Ok(DiskReply::ChunkSaved(_))));
        let path = root.0.join("DIM-1/region/r.-1.-1.mca");
        let before = fs::read(&path).unwrap();

        let mut pending = candidate.submit_new(Some(owner), key, &mut io).unwrap().unwrap();
        assert!(!pending.acknowledge(Some(owner), &won));
        let result = io.wait().unwrap();
        assert!(!pending.acknowledge(Some(owner), &result));
        assert!(
            matches!(result.result, Err(DiskFailure { error: WorldDiskError::StaleChunk(pos), .. }) if pos == CENTER)
        );
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn native_probe_returns_typed_scratch_without_touching_a_saved_slot() {
        use std::{fs, path::PathBuf};
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "morecore-native-admission-{:032x}",
            rand::random::<u128>()
        ));
        fs::create_dir(&dir).unwrap();
        let dir = Cleanup(dir);
        let mut io = StorageIo::start_in_dimension(dir.0.clone(), 1, Dimension::Nether).unwrap();
        let owner = NonZeroU64::new(1).unwrap();
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        assert!(matches!(
            NativeProbeFence::submit(&mut io, owner, 0, ChunkPos::new(i32::MIN, 0), biome),
            Err(ProbeStartError::OutsideOwnedWindow)
        ));
        let mut fence = NativeProbeFence::submit(&mut io, owner, 0, CENTER, biome).unwrap();
        let completion = io.wait().unwrap();
        let NativeProbeOutcome::Missing(request) = fence.observe(Some(owner), &completion) else {
            panic!("owned blank fixture must produce an exact missing result");
        };
        let expected = request.key();
        assert!(
            NativeGenerationRequest(expected)
                .generate(None)
                .unwrap()
                .is_none()
        );
        let receipt = request.generate(Some(owner)).unwrap().unwrap();
        let terrain = receipt.into_terrain(Some(owner), expected).unwrap();
        assert_eq!(terrain.block(-11, 38, -245).block().name, "magma_block");
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);

        let other_seed = NativeReadKey {
            seed: expected.seed + 1,
            ..expected
        };
        let other_ticket = NativeReadKey {
            ticket: expected.ticket + 1,
            ..expected
        };
        for foreign in [other_seed, other_ticket] {
            let receipt = NativeGenerationReceipt {
                key: expected,
                terrain: terrain.clone(),
            };
            assert!(receipt.into_terrain(Some(owner), foreign).is_none());
        }
        let cancelled = NativeGenerationReceipt {
            key: expected,
            terrain,
        };
        assert!(cancelled.into_terrain(None, expected).is_none());
    }
}
