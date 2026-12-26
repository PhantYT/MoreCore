//! Coordinates disk work only at tick boundaries. Results are delivered to the *current* region
//! owner, rather than the region that happened to request them before a merge or split.

use std::{
    collections::VecDeque,
    io,
    time::{Duration, Instant},
};

#[cfg(test)]
use std::path::Path;

use morecore_types::{ChunkPos, Dimension};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    PlayerId,
    chest_fenced_job::{FencedChestOutcome, FencedChestRequest, LiveChestOutcome, LiveChestWork},
    pregen::Pregen,
    region::Region,
    regions::{RegionId, Regionizer, SectionPos},
    storage_io::{Completion, DiskReply, DiskWork, Rejected, StorageIo, SubmitFailure, Ticket},
    world::{ChunkSaveToken, WorldInfo},
    world_disk::{WorldDisk, WorldDiskError},
};

#[cfg(test)]
use super::native_chunk_admission::{
    NativeComputeLane, NativeComputePoll, NativeGenerationReceipt, NativeProbeFence, NativeProbeOutcome,
    NativeSaveFence,
};
#[cfg(test)]
use super::world::SimulationPin;
#[cfg(test)]
use std::num::NonZeroU64;

#[cfg(test)]
pub(super) type LoopbackTrace = std::sync::Arc<std::sync::atomic::AtomicU8>;

#[cfg(test)]
enum NativeDispatchProgress {
    Pending,
    Present,
    Rejected,
}

#[cfg(test)]
struct DispatchedNativeCompute {
    owner: NonZeroU64,
    ticket: Ticket,
    revoked: bool,
    probe: Option<NativeProbeFence>,
    ready: Option<NativeGenerationReceipt>,
    lane: NativeComputeLane,
}

const CAPACITY: usize = 96;
const READ_BUDGET: usize = 32;
const WRITE_BUDGET: usize = 6;
// Look past the head batch while it is queued, loaded but not sent, or waiting on its
// client acknowledgement. This is a search window only: admission remains 32/tick and
// 96 outstanding, shared fairly across players; never increase either from a client ACK.
const READ_AHEAD: usize = 80;
const COMPLETION_BUDGET: usize = 48;
// Only admit background jobs after normal saves and player read-ahead, with a small bound
// even when all other queues are empty. No filesystem call is performed by the game tick.
const PREGEN_ADMIT: usize = 2;
const PREGEN_OUTSTANDING: usize = 4;
const PREGEN_SCAN: usize = 8;
const RESTORE_OUTSTANDING: usize = 4;
const PORTAL_OUTSTANDING: usize = 4;
const PORTAL_FAILURES: usize = 128;
// A failed speculative read should not keep retrying every tick for the active portal
// ticket (at most two seconds), or blacklist a repaired/restored chunk until restart.
const PORTAL_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChestKind {
    Audit,
    Live,
}

enum Pending {
    Load(ChunkPos),
    PortalLoad(ChunkPos),
    #[cfg(test)]
    OwnedSavedLoad {
        pos: ChunkPos,
        claimed: bool,
    },
    RestoreProbe {
        player: Option<PlayerId>,
        pos: ChunkPos,
        dimension: Dimension,
    },
    Save(ChunkSaveToken),
    Pregen(ChunkPos),
    PregenAudit(ChunkPos, Dimension),
    PregenSave(ChunkSaveToken),
    #[cfg(test)]
    NativeFixtureProbe(ChunkPos),
    #[cfg(test)]
    NativeFixtureSave(ChunkPos),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum RestoreResult {
    Present,
    Missing,
    Refused(String),
}

/// Spend a shared budget one successful read per player per round. Player ids are stable
/// across topology changes; a removed cursor naturally resumes at its next surviving id.
fn admit_read_rounds<I>(
    mut readers: Vec<(PlayerId, I)>,
    cursor: &mut Option<PlayerId>,
    mut budget: usize,
    mut admit: impl FnMut(ChunkPos) -> io::Result<bool>,
) -> io::Result<()>
where
    I: Iterator<Item = ChunkPos>,
{
    if readers.is_empty() || budget == 0 {
        return Ok(());
    }
    readers.sort_unstable_by_key(|(id, _)| *id);
    if let Some(last) = *cursor {
        let start = readers.partition_point(|(id, _)| *id <= last);
        readers.rotate_left(start);
    }
    let mut readers = VecDeque::from(readers);
    while budget > 0 {
        let Some((id, mut positions)) = readers.pop_front() else {
            break;
        };
        for pos in positions.by_ref() {
            if admit(pos)? {
                budget -= 1;
                *cursor = Some(id);
                readers.push_back((id, positions));
                break;
            }
        }
        // No admissible chunks left for this player: discard its iterator until the next tick.
    }
    Ok(())
}

fn save_scan_start(last: Option<RegionId>, len: usize) -> usize {
    last.and_then(|id| (id as usize).checked_add(1))
        .filter(|&start| start < len)
        .unwrap_or(0)
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum OwnedSavedReadOutcome {
    Pinned,
    Missing,
    Refused,
}

pub(super) struct PersistentChunks {
    io: StorageIo,
    pregen_only: bool,
    pending: FxHashMap<Ticket, Pending>,
    chest_in_flight: Option<(Ticket, ChestKind)>,
    chest_completion: Option<Completion>,
    chest_adoption: Option<Ticket>,
    chest_recovery_required: bool,
    loading: FxHashSet<ChunkPos>,
    read_cursor: Option<PlayerId>,
    save_cursor: Option<RegionId>,
    portal_reads: usize,
    restore_reads: usize,
    restore_done: FxHashMap<PlayerId, RestoreResult>,
    #[cfg(test)]
    fixture_probe_ack: Option<(Ticket, Option<PlayerId>, ChunkPos, Dimension, bool)>,
    #[cfg(test)]
    owned_saved_pin: Option<(Ticket, ChunkPos, SimulationPin)>,
    #[cfg(test)]
    owned_saved_negative: Option<(Ticket, OwnedSavedReadOutcome)>,
    #[cfg(test)]
    native_fixture_slot: Option<(Ticket, ChunkPos, Option<Completion>)>,
    #[cfg(test)]
    native_compute: Option<DispatchedNativeCompute>,
    #[cfg(test)]
    native_save: Option<(NonZeroU64, bool, NativeSaveFence)>,
    #[cfg(test)]
    native_loopback: [Option<(ChunkPos, LoopbackTrace)>; 2],
    #[cfg(test)]
    native_loopback_owner: Option<NonZeroU64>,
    failed_portal_loads: VecDeque<(ChunkPos, Instant)>,
    pub(super) pregen: Pregen,
}

impl PersistentChunks {
    #[cfg(test)]
    pub fn start(root: &Path, dimension: Dimension, pregen_only: bool) -> io::Result<Self> {
        Ok(Self::with_storage(
            StorageIo::start_in_dimension(root.to_owned(), CAPACITY, dimension)?,
            pregen_only,
        ))
    }

    pub(super) fn start_disk(disk: WorldDisk, pregen_only: bool) -> io::Result<Self> {
        Ok(Self::with_storage(
            StorageIo::start_disk(disk, CAPACITY)?,
            pregen_only,
        ))
    }

    #[cfg(test)]
    pub(super) fn configure_native_loopback(
        &mut self,
        owner: NonZeroU64,
        targets: [Option<(ChunkPos, LoopbackTrace)>; 2],
    ) {
        assert!(targets[1].is_none() || targets[0].is_some());
        assert!(!matches!((&targets[0], &targets[1]), (Some((a, _)), Some((b, _))) if a == b));
        assert!(self.native_loopback_owner.is_none());
        self.native_loopback_owner = Some(owner);
        // Preserve the fixture's read-only air behavior for unenrolled misses.
        self.pregen_only = true;
        self.native_loopback = targets;
    }

    #[cfg(test)]
    fn reserve_dispatched_loopback(
        &mut self,
        owner: NonZeroU64,
        pos: ChunkPos,
        world: &WorldInfo,
        trace: &LoopbackTrace,
    ) -> io::Result<()> {
        let seed = world
            .seed
            .ok_or_else(|| io::Error::other("loopback world seed is unknown"))?;
        if !self.start_dispatched_native_compute(owner, seed, pos, world)? {
            return Err(io::Error::other("loopback demand could not reserve target"));
        }
        trace.store(1, std::sync::atomic::Ordering::Release);
        Ok(())
    }

    #[cfg(test)]
    fn advance_dispatched_loopback(
        &mut self,
        regions: &Regionizer<Region>,
        world: &WorldInfo,
    ) -> io::Result<()> {
        use std::sync::atomic::Ordering;
        let targets = self.native_loopback.iter().flatten();
        let phase = |trace: &LoopbackTrace| trace.load(Ordering::Acquire);
        let selected = targets
            .clone()
            .find(|(_, trace)| matches!(phase(trace), 1 | 2))
            .or_else(|| {
                targets.clone().find(|(pos, trace)| {
                    phase(trace) == 0
                        && regions.iter().any(|(_, region)| {
                            region.may_use(*pos)
                                && !region.chunks.is_loaded(*pos)
                                && region
                                    .players
                                    .iter()
                                    .any(|p| !p.removed && p.view.next_pending(READ_AHEAD).any(|p| p == *pos))
                        })
                })
            });
        let Some((pos, trace)) = selected.cloned() else {
            return Ok(());
        };
        let owner = self
            .native_loopback_owner
            .ok_or_else(|| io::Error::other("loopback world session was not bound"))?;
        match trace.load(Ordering::Acquire) {
            0 => self.reserve_dispatched_loopback(owner, pos, world, &trace)?,
            1 => {
                let (ticket, _, _) = self
                    .native_fixture_slot
                    .as_ref()
                    .ok_or_else(|| io::Error::other("loopback lost its probe"))?;
                let ticket = *ticket;
                match self.poll_dispatched_native_compute(Some(owner)) {
                    NativeDispatchProgress::Present => {
                        trace.store(4, Ordering::Release);
                        return Ok(());
                    }
                    NativeDispatchProgress::Rejected => {
                        return Err(io::Error::other("loopback generation was not admitted"));
                    }
                    NativeDispatchProgress::Pending => {}
                }
                if self
                    .submit_dispatched_native_save(Some(owner), ticket, pos)?
                    .is_some()
                {
                    trace.store(2, Ordering::Release);
                } else if self.native_compute.is_none() {
                    return Err(io::Error::other("loopback generation was not admitted"));
                }
            }
            2 => {
                let (ticket, _, reply) = self
                    .native_fixture_slot
                    .as_ref()
                    .ok_or_else(|| io::Error::other("loopback lost its save"))?;
                if reply.is_some() {
                    self.take_dispatched_native_saved(Some(owner), *ticket, pos)
                        .ok_or_else(|| io::Error::other("loopback durable save was not acknowledged"))?;
                    // Normal ChunkView admission now rereads durable terrain, not the compute receipt.
                    trace.store(3, Ordering::Release);
                }
            }
            3 | 4 => {}
            _ => unreachable!("invalid dispatched loopback phase"),
        }
        Ok(())
    }

    fn with_storage(io: StorageIo, pregen_only: bool) -> Self {
        Self {
            io,
            pregen_only,
            pending: FxHashMap::default(),
            chest_in_flight: None,
            chest_completion: None,
            chest_adoption: None,
            chest_recovery_required: false,
            loading: FxHashSet::default(),
            read_cursor: None,
            save_cursor: None,
            portal_reads: 0,
            restore_reads: 0,
            restore_done: FxHashMap::default(),
            #[cfg(test)]
            fixture_probe_ack: None,
            #[cfg(test)]
            owned_saved_pin: None,
            #[cfg(test)]
            owned_saved_negative: None,
            #[cfg(test)]
            native_fixture_slot: None,
            #[cfg(test)]
            native_compute: None,
            #[cfg(test)]
            native_save: None,
            #[cfg(test)]
            native_loopback: [None, None],
            #[cfg(test)]
            native_loopback_owner: None,
            failed_portal_loads: VecDeque::new(),
            pregen: Pregen::default(),
        }
    }

    /// Queue a chest job only after this owner's earlier disk work has been
    /// drained and its single-slot completion mailbox is empty. The caller
    /// must independently own the world lease and fence other owners (notably
    /// player autosaves), and reconcile caches after receiving the result.
    #[allow(dead_code, reason = "reserved for the fenced chest coordinator")]
    pub(super) fn try_submit_chest_transfer(
        &mut self,
        request: Box<FencedChestRequest>,
    ) -> Result<Ticket, Rejected> {
        self.try_submit_chest(DiskWork::TransferChest(request), ChestKind::Audit)
    }

    /// The live form returns a worker-built adoption receipt on success.
    /// It shares the same exclusive lane and acknowledgement fence as audit work.
    #[allow(dead_code, reason = "reserved for the fenced chest coordinator")]
    pub(super) fn try_submit_live_chest_transfer(
        &mut self,
        request: Box<LiveChestWork>,
    ) -> Result<Ticket, Rejected> {
        self.try_submit_chest(DiskWork::TransferChestLive(request), ChestKind::Live)
    }

    fn try_submit_chest(&mut self, work: DiskWork, kind: ChestKind) -> Result<Ticket, Rejected> {
        if self.chest_recovery_required {
            return Err(Rejected {
                why: SubmitFailure::Closed,
                work,
            });
        }
        if !self.is_drained() || self.chest_fenced() {
            return Err(Rejected {
                why: SubmitFailure::Busy,
                work,
            });
        }
        let ticket = self.io.submit(work)?;
        self.chest_in_flight = Some((ticket, kind));
        Ok(ticket)
    }

    /// Whether all previously admitted disk jobs have been delivered into
    /// owner state. An unread chest result or recovery status can still
    /// fence later writes even though the worker queue itself has drained.
    pub(super) fn is_drained(&self) -> bool {
        self.pending.is_empty() && self.chest_in_flight.is_none()
    }

    /// Retrieve the exact ticket and reply for the coordinator, including
    /// any anomalous envelope that could not safely be associated/applied.
    #[allow(dead_code, reason = "reserved for the fenced chest coordinator")]
    pub(super) fn take_chest_completion(&mut self) -> Option<Completion> {
        self.chest_completion.take()
    }

    /// Release a committed transfer's save fence only after adopting both new
    /// snapshots in memory. Report failure to keep the owner blocked; stale,
    /// unread, repeated or unrelated acknowledgements have no effect.
    #[allow(dead_code, reason = "reserved for the fenced chest coordinator")]
    pub(super) fn acknowledge_chest_adoption(&mut self, ticket: Ticket, ok: bool) -> bool {
        if self.chest_recovery_required
            || self.chest_completion.is_some()
            || self.chest_adoption != Some(ticket)
        {
            return false;
        }
        self.chest_adoption = None;
        self.chest_recovery_required = !ok;
        true
    }

    fn chest_fenced(&self) -> bool {
        self.chest_in_flight.is_some()
            || self.chest_completion.is_some()
            || self.chest_adoption.is_some()
            || self.chest_recovery_required
    }

    fn chest_shutdown_guard(&self) -> io::Result<()> {
        if self.chest_recovery_required {
            return Err(io::Error::other(
                "chest transfer requires recovery; chunk saves refused",
            ));
        }
        if self.chest_completion.is_some() || self.chest_adoption.is_some() {
            return Err(io::Error::other(
                "unreconciled chest transfer completion; chunk saves refused",
            ));
        }
        Ok(())
    }

    /// Admitted chunk work still awaiting its coordinator result, plus lane capacity.
    /// This does not inspect terrain, drain completions, or count unadmitted requests.
    pub(super) fn admitted_depth(&self) -> (usize, usize) {
        (
            self.pending.len() + usize::from(self.chest_in_flight.is_some()),
            CAPACITY,
        )
    }

    /// Snapshot of work already admitted to the bounded disk queue. Waiting views and
    /// dirty chunks not yet admitted are not included.
    pub(super) fn work_summary(&self) -> String {
        let [mut load, mut portal, mut save, mut pregen] = [0; 4];
        for pending in self.pending.values() {
            match pending {
                Pending::Load(_) => load += 1,
                Pending::PortalLoad(_) => portal += 1,
                #[cfg(test)]
                Pending::OwnedSavedLoad { .. } => load += 1,
                Pending::RestoreProbe { .. } => {}
                #[cfg(test)]
                Pending::NativeFixtureProbe(_) | Pending::NativeFixtureSave(_) => {}
                Pending::Save(_) => save += 1,
                Pending::Pregen(_) | Pending::PregenAudit(_, _) | Pending::PregenSave(_) => pregen += 1,
            }
        }
        let chest = usize::from(self.chest_in_flight.is_some());
        let (admitted, capacity) = self.admitted_depth();
        let mut summary = format!(
            "chunk I/O outstanding {admitted}/{capacity} (load {load}, portal {portal}, save {save}, pregen {pregen})"
        );
        if self.restore_reads != 0 {
            use std::fmt::Write as _;
            let _ = write!(summary, ", saved terrain probes {}", self.restore_reads);
        }
        if self.chest_fenced() {
            use std::fmt::Write as _;
            let _ = write!(summary, ", chest transfer fenced (pending {chest})");
        }
        summary
    }

    /// Queue a read-only admission probe, keyed by connection incarnation.
    /// No section ticket or region owner is needed because no snapshot is delivered.
    #[allow(dead_code, reason = "reserved for the pregen-only login coordinator")]
    pub(super) fn try_restore_probe(
        &mut self,
        player: PlayerId,
        pos: ChunkPos,
        world: &WorldInfo,
    ) -> io::Result<bool> {
        if !self.pregen_only
            || self.chest_fenced()
            || self.restore_reads + self.restore_done.len() >= RESTORE_OUTSTANDING
            || self.pending.len() >= CAPACITY - READ_BUDGET - WRITE_BUDGET
            || self.restore_done.contains_key(&player)
            || self.pending.values().any(|work| {
                matches!(
                    work, Pending::RestoreProbe { player: Some(got), .. } if *got == player
                )
            })
        {
            return Ok(false);
        }
        let dimension = world.dimension;
        let ticket = match self.io.submit(DiskWork::ProbeSavedTerrain {
            pos,
            dimension,
            default_biome: world.default_biome(),
        }) {
            Ok(ticket) => ticket,
            Err(e) if e.why == SubmitFailure::Busy => return Ok(false),
            Err(e) => {
                return Err(io::Error::other(format!(
                    "could not queue saved chunk probe: {:?}",
                    e.why
                )));
            }
        };
        self.pending.insert(
            ticket,
            Pending::RestoreProbe {
                player: Some(player),
                pos,
                dimension,
            },
        );
        self.restore_reads += 1;
        Ok(true)
    }

    #[allow(dead_code, reason = "reserved for the pregen-only login coordinator")]
    pub(super) fn cancel_restore_probe(&mut self, player: PlayerId) {
        self.restore_done.remove(&player);
        for pending in self.pending.values_mut() {
            match pending {
                Pending::RestoreProbe { player: source, .. } if *source == Some(player) => {
                    *source = None;
                }
                _ => {}
            }
        }
    }

    #[allow(dead_code, reason = "reserved for the pregen-only login coordinator")]
    pub(super) fn take_restore_probe(&mut self, player: PlayerId) -> Option<RestoreResult> {
        self.restore_done.remove(&player)
    }

    #[cfg(test)]
    pub(super) fn fixture_pending_probe_ticket(&self, id: PlayerId) -> Option<Ticket> {
        self.pending.iter().find_map(|(&ticket, pending)| match pending {
            Pending::RestoreProbe {
                player: Some(got), ..
            } if *got == id => Some(ticket),
            _ => None,
        })
    }

    #[cfg(test)]
    pub(super) fn fixture_take_probe_ack(
        &mut self,
    ) -> Option<(Ticket, Option<PlayerId>, ChunkPos, Dimension, bool)> {
        self.fixture_probe_ack.take()
    }

    /// Test-only native admission on the ordinary disk worker. The target's
    /// ordinary load slot remains reserved until the exact reply is collected.
    #[cfg(test)]
    fn reserve_native_fixture_probe(
        &mut self,
        pos: ChunkPos,
        world: &WorldInfo,
    ) -> io::Result<Option<Ticket>> {
        if world.dimension != Dimension::Nether
            || self.chest_fenced()
            || self.native_fixture_slot.is_some()
            || self.loading.contains(&pos)
            || self.pending.len() >= CAPACITY - READ_BUDGET - WRITE_BUDGET
            || self.pending.values().any(|work| match work {
                Pending::Pregen(queued) => *queued == pos,
                Pending::Save(token) | Pending::PregenSave(token) => token.pos == pos,
                _ => false,
            })
        {
            return Ok(None);
        }
        let ticket = match self.io.submit(DiskWork::ProbeSavedTerrain {
            pos,
            dimension: Dimension::Nether,
            default_biome: world.default_biome(),
        }) {
            Ok(ticket) => ticket,
            Err(error) if error.why == SubmitFailure::Busy => return Ok(None),
            Err(error) => return Err(io::Error::other(format!("{:?}", error.why))),
        };
        self.pending.insert(ticket, Pending::NativeFixtureProbe(pos));
        self.loading.insert(pos);
        self.native_fixture_slot = Some((ticket, pos, None));
        Ok(Some(ticket))
    }

    #[cfg(test)]
    fn take_native_fixture_probe(&mut self, ticket: Ticket) -> Option<Completion> {
        let (expected, pos, reply) = self.native_fixture_slot.as_ref()?;
        if self.native_compute.is_some()
            || self.native_save.is_some()
            || ticket != *expected
            || reply.is_none()
        {
            return None;
        }
        self.loading.remove(pos);
        self.native_fixture_slot.take()?.2
    }

    #[cfg(test)]
    fn start_dispatched_native_compute(
        &mut self,
        owner: NonZeroU64,
        seed: i64,
        pos: ChunkPos,
        world: &WorldInfo,
    ) -> io::Result<bool> {
        let biome = world.default_biome();
        // Validate the site before reserving shared worker capacity.
        if self.native_fixture_slot.is_some()
            || NativeProbeFence::for_dispatched_probe(owner, 0, seed, pos, biome).is_err()
        {
            return Ok(false);
        }
        let lane = NativeComputeLane::new().map_err(io::Error::other)?;
        let Some(ticket) = self.reserve_native_fixture_probe(pos, world)? else {
            return Ok(false);
        };
        let probe = NativeProbeFence::for_dispatched_probe(owner, ticket, seed, pos, biome)
            .expect("site validated before reservation");
        self.native_compute = Some(DispatchedNativeCompute {
            owner,
            ticket,
            revoked: false,
            probe: Some(probe),
            ready: None,
            lane,
        });
        Ok(true)
    }

    /// Advance the private bounded compute without publishing its receipt.
    /// A ready result keeps its coordinate reserved until exact collection.
    #[cfg(test)]
    fn poll_dispatched_native_compute(&mut self, owner: Option<NonZeroU64>) -> NativeDispatchProgress {
        let Some(job) = self.native_compute.as_mut() else {
            return NativeDispatchProgress::Pending;
        };
        job.revoked |= owner != Some(job.owner);
        let owner = (!job.revoked).then_some(job.owner);
        let (ticket, pos, reply) = self.native_fixture_slot.as_mut().expect("native reserved slot");
        assert_eq!(*ticket, job.ticket);
        let mut outcome = NativeDispatchProgress::Rejected;
        if job.ready.is_some() {
            if !job.revoked {
                return NativeDispatchProgress::Pending;
            }
        } else if let Some(probe) = job.probe.as_mut() {
            let Some(completion) = reply.take() else {
                return NativeDispatchProgress::Pending;
            };
            let result = probe.observe(owner, &completion);
            job.probe = None;
            if matches!(result, NativeProbeOutcome::Present) {
                outcome = NativeDispatchProgress::Present;
            }
            if let NativeProbeOutcome::Missing(request) = result {
                assert!(
                    job.lane.submit(owner, request).is_ok(),
                    "one job owns an empty lane"
                );
                return NativeDispatchProgress::Pending;
            }
        } else {
            match job.lane.poll(owner) {
                NativeComputePoll::Pending => return NativeDispatchProgress::Pending,
                NativeComputePoll::Ready(receipt) => {
                    job.ready = Some(receipt);
                    return NativeDispatchProgress::Pending;
                }
                NativeComputePoll::Cancelled | NativeComputePoll::Failed(_) => {}
            }
        }
        self.loading.remove(pos);
        self.native_fixture_slot = None;
        self.native_compute = None;
        outcome
    }

    /// Only the exact reserved ticket and coordinate may collect or revoke
    /// a staged result. Returning it does not authorize any durable write.
    #[cfg(test)]
    fn take_dispatched_native_compute(
        &mut self,
        owner: Option<NonZeroU64>,
        ticket: Ticket,
        pos: ChunkPos,
    ) -> Option<NativeGenerationReceipt> {
        let (reserved_ticket, reserved_pos, _) = self.native_fixture_slot.as_ref()?;
        if ticket != *reserved_ticket || pos != *reserved_pos {
            return None;
        }
        self.poll_dispatched_native_compute(owner);
        let job = self.native_compute.as_mut()?;
        let receipt = job.ready.take()?;
        self.loading.remove(&pos);
        self.native_fixture_slot = None;
        self.native_compute = None;
        Some(receipt)
    }

    #[cfg(test)]
    fn submit_dispatched_native_save(
        &mut self,
        owner: Option<NonZeroU64>,
        ticket: Ticket,
        pos: ChunkPos,
    ) -> io::Result<Option<Ticket>> {
        let Some((reserved, coord, _)) = self.native_fixture_slot.as_ref() else {
            return Ok(None);
        };
        if (*reserved, *coord) != (ticket, pos) || self.native_save.is_some() {
            return Ok(None);
        }
        self.poll_dispatched_native_compute(owner);
        let Some(job) = self.native_compute.as_mut() else {
            return Ok(None);
        };
        let Some(receipt) = job.ready.take() else {
            return Ok(None);
        };
        let expected_owner = job.owner;
        let key = receipt.key();
        let submission = receipt.submit_new(owner, key, &mut self.io);
        self.native_compute = None;
        match submission {
            Ok(Some(fence)) => {
                let ticket = fence.ticket();
                self.pending.insert(ticket, Pending::NativeFixtureSave(pos));
                self.native_fixture_slot = Some((ticket, pos, None));
                self.native_save = Some((expected_owner, false, fence));
                Ok(Some(ticket))
            }
            // A rejected one-shot save cannot be retried from this volatile receipt.
            other => {
                self.native_fixture_slot = None;
                self.loading.remove(&pos);
                match other {
                    Err(error) => Err(io::Error::other(format!("native save not admitted: {error:?}"))),
                    _ => Ok(None),
                }
            }
        }
    }

    #[cfg(test)]
    fn observe_dispatched_native_save_owner(&mut self, current: Option<NonZeroU64>) {
        if let Some((owner, revoked, _)) = &mut self.native_save {
            *revoked |= current != Some(*owner);
        }
    }

    #[cfg(test)]
    fn take_dispatched_native_saved(
        &mut self,
        owner: Option<NonZeroU64>,
        ticket: Ticket,
        pos: ChunkPos,
    ) -> Option<Box<super::world_disk::StoredChunk>> {
        let (reserved, coord, _) = self.native_fixture_slot.as_ref()?;
        if (*reserved, *coord) != (ticket, pos) || self.native_save.is_none() {
            return None;
        }
        self.observe_dispatched_native_save_owner(owner);
        let done = self.native_fixture_slot.as_mut()?.2.take()?;
        let (_, revoked, mut fence) = self.native_save.take()?;
        self.native_fixture_slot = None;
        self.loading.remove(&pos);
        if revoked || !fence.acknowledge(owner, &done) {
            return None;
        }
        match done.result {
            Ok(DiskReply::ChunkSaved(saved)) => Some(saved),
            _ => unreachable!("acknowledge requires a durable save"),
        }
    }

    #[cfg(test)]
    fn native_fixture_save_matches(reply: &Completion, pos: ChunkPos) -> bool {
        match &reply.result {
            Ok(DiskReply::ChunkSaved(saved)) => {
                saved.has_disk_revision()
                    && saved.chunk().pos() == pos
                    && saved.chunk().dimension() == Dimension::Nether
            }
            Err(failure) => matches!(&failure.work, DiskWork::SaveChunk(saved)
                if saved.chunk().pos() == pos && saved.chunk().dimension() == Dimension::Nether),
            _ => false,
        }
    }

    #[cfg(test)]
    fn native_fixture_reply_matches(reply: &Completion, pos: ChunkPos) -> bool {
        match &reply.result {
            Ok(DiskReply::SavedTerrain {
                pos: got,
                dimension: Dimension::Nether,
                ..
            }) => *got == pos,
            Err(failure) => matches!(&failure.work, DiskWork::ProbeSavedTerrain {
                pos: got, dimension: Dimension::Nether, ..
            } if *got == pos),
            _ => false,
        }
    }

    /// Submit a speculative portal read after normal tick admission. Calls never block.
    /// The caller holds a section ticket; delivery uses the current owner like an ordinary load.
    pub fn preload_portal(&mut self, pos: ChunkPos, world: &WorldInfo) -> io::Result<bool> {
        if self.chest_fenced()
            || self.portal_reads >= PORTAL_OUTSTANDING
            || self.pending.len() >= CAPACITY - READ_BUDGET - WRITE_BUDGET
            || self.loading.contains(&pos)
            || self.portal_load_failed(pos)
        {
            return Ok(false);
        }
        let ticket = match self.io.submit(DiskWork::LoadChunk {
            pos,
            dimension: world.dimension,
            default_biome: world.default_biome(),
        }) {
            Ok(ticket) => ticket,
            Err(e) if e.why == SubmitFailure::Busy => return Ok(false),
            Err(e) => {
                return Err(io::Error::other(format!(
                    "could not queue portal chunk {pos:?}: {:?}",
                    e.why
                )));
            }
        };
        self.pending.insert(ticket, Pending::PortalLoad(pos));
        self.loading.insert(pos);
        self.portal_reads += 1;
        Ok(true)
    }

    /// One owned lane, fed only by a consumed durable registry reply.
    /// No normal view/portal request can install a substitute for this read.
    #[cfg(test)]
    pub(super) fn queue_owned_saved_read(
        &mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        pos: ChunkPos,
        tick: u64,
    ) -> io::Result<Option<Ticket>> {
        let section = SectionPos::of(pos);
        if self.chest_fenced()
            || self.pending.len() >= CAPACITY - READ_BUDGET - WRITE_BUDGET
            || self.loading.contains(&pos)
            || self.owned_saved_pin.is_some()
            || self
                .pending
                .values()
                .any(|p| matches!(p, Pending::OwnedSavedLoad { .. }))
            || regions
                .owner_of(section)
                .and_then(|id| regions.get(id))
                .is_some_and(|region| region.chunks.is_loaded(pos))
        {
            return Ok(None);
        }
        let ticket = match self.io.submit(DiskWork::LoadChunk {
            pos,
            dimension: world.dimension,
            default_biome: world.default_biome(),
        }) {
            Ok(ticket) => ticket,
            Err(error) if error.why == SubmitFailure::Busy => return Ok(None),
            Err(error) => {
                return Err(io::Error::other(format!(
                    "saved-only terrain submission: {:?}",
                    error.why
                )));
            }
        };
        let owner = regions.owner_of(section).unwrap_or_else(|| regions.create());
        regions
            .get_mut(owner)
            .expect("live region")
            .sections
            .add_ref(section);
        regions.resolve(tick);
        self.loading.insert(pos);
        self.pending
            .insert(ticket, Pending::OwnedSavedLoad { pos, claimed: true });
        Ok(Some(ticket))
    }

    #[cfg(test)]
    fn release_owned_saved_section(regions: &mut Regionizer<Region>, section: SectionPos) -> io::Result<()> {
        let region = regions
            .owner_of(section)
            .and_then(|owner| regions.get_mut(owner))
            .ok_or_else(|| io::Error::other("saved-only section claim lost its owner"))?;
        region.sections.remove_ref(section);
        Ok(())
    }

    #[cfg(test)]
    fn release_ready_owned_saved_pin(&mut self, regions: &mut Regionizer<Region>) -> io::Result<()> {
        let Some((ticket, pos, pin)) = self.owned_saved_pin.take() else {
            return Ok(());
        };
        let Some(region) = regions
            .owner_of(SectionPos::of(pos))
            .and_then(|owner| regions.get_mut(owner))
        else {
            self.owned_saved_pin = Some((ticket, pos, pin));
            return Err(io::Error::other("ready saved-only pin lost its owner"));
        };
        if let Err(pin) = region.chunks.release_simulation(pin) {
            self.owned_saved_pin = Some((ticket, pos, pin));
            return Err(io::Error::other("ready saved-only pin changed holder"));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn retire_owned_saved_read(
        &mut self,
        regions: &mut Regionizer<Region>,
        ticket: Ticket,
    ) -> io::Result<bool> {
        if self
            .owned_saved_pin
            .as_ref()
            .is_some_and(|(ready, _, _)| *ready == ticket)
        {
            self.release_ready_owned_saved_pin(regions)?;
            return Ok(true);
        }
        if self
            .owned_saved_negative
            .is_some_and(|(ready, _)| ready == ticket)
        {
            self.owned_saved_negative = None;
            return Ok(true);
        }
        let Some(Pending::OwnedSavedLoad { pos, claimed }) = self.pending.get_mut(&ticket) else {
            return Ok(false);
        };
        if !*claimed {
            return Ok(false);
        }
        Self::release_owned_saved_section(regions, SectionPos::of(*pos))?;
        *claimed = false;
        // Keep the worker slot reserved until its actual completion is drained.
        Ok(true)
    }

    #[cfg(test)]
    fn take_owned_saved_pin(&mut self, ticket: Ticket) -> Option<SimulationPin> {
        if self
            .owned_saved_pin
            .as_ref()
            .is_some_and(|(ready, _, _)| *ready == ticket)
        {
            self.owned_saved_pin.take().map(|(_, _, pin)| pin)
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(super) fn owned_saved_read_outcome(&mut self, ticket: Ticket) -> Option<OwnedSavedReadOutcome> {
        if self
            .owned_saved_pin
            .as_ref()
            .is_some_and(|(ready, _, _)| *ready == ticket)
        {
            return Some(OwnedSavedReadOutcome::Pinned);
        }
        if self
            .owned_saved_negative
            .is_some_and(|(ready, _)| ready == ticket)
        {
            return self.owned_saved_negative.take().map(|(_, outcome)| outcome);
        }
        None
    }

    pub fn portal_load_failed(&self, pos: ChunkPos) -> bool {
        let now = Instant::now();
        self.failed_portal_loads
            .iter()
            .any(|&(failed, retry_at)| failed == pos && retry_at > now)
    }

    /// Poll existing jobs only, without queuing any further reads, saves or
    /// pre-generation. A chest completion is left for its explicit consumer.
    pub(super) fn poll_completions(
        &mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        tick: u64,
    ) -> io::Result<()> {
        if self.chest_recovery_required && self.chest_completion.is_none() {
            return Err(io::Error::other("chest transfer requires recovery"));
        }
        for _ in 0..COMPLETION_BUDGET {
            if self.chest_completion.is_some() {
                break;
            }
            match self.io.poll() {
                Ok(result) => self.apply_result(regions, world, tick, result, false)?,
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(error) => return Err(io::Error::other(error)),
            }
        }

        Ok(())
    }

    pub fn before_tick(
        &mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        biome: u16,
        tick: u64,
    ) -> io::Result<()> {
        self.poll_completions(regions, world, tick)?;
        if self.chest_fenced() {
            return Ok(());
        }
        // Writes get queue space before read-ahead. Limit total admitted work regardless of view
        // distance, number of players or count of pending chunks.
        self.queue_saves(regions, WRITE_BUDGET.min(CAPACITY - self.pending.len()))?;
        #[cfg(test)]
        self.advance_dispatched_loopback(regions, world)?;
        let budget = READ_BUDGET.min(CAPACITY - self.pending.len());
        if budget > 0 {
            self.queue_player_reads(regions, world, biome, budget)?;
        }
        self.queue_pregen(regions, world)?;
        if let Some(message) = self.pregen.take_notice() {
            tracing::info!("{message}");
        }
        Ok(())
    }

    fn queue_player_reads(
        &mut self,
        regions: &Regionizer<Region>,
        world: &WorldInfo,
        biome: u16,
        budget: usize,
    ) -> io::Result<()> {
        let mut readers = Vec::new();
        for (_, region) in regions.iter() {
            for p in &region.players {
                if p.removed || !p.view.has_pending() {
                    continue;
                }
                let mut candidates = p
                    .view
                    .next_pending(READ_AHEAD)
                    .filter(|&pos| region.may_use(pos) && !region.chunks.is_loaded(pos))
                    .peekable();
                if candidates.peek().is_some() {
                    readers.push((p.id, candidates));
                }
            }
        }
        admit_read_rounds(readers, &mut self.read_cursor, budget, |pos| {
            #[cfg(test)]
            if self.native_loopback.iter().flatten().any(|(target, trace)| {
                *target == pos && !matches!(trace.load(std::sync::atomic::Ordering::Acquire), 3 | 4)
            }) {
                return Ok(false);
            }
            if self.loading.contains(&pos) {
                return Ok(false);
            }
            let ticket = self
                .io
                .submit(DiskWork::LoadChunk {
                    pos,
                    dimension: world.dimension,
                    default_biome: biome,
                })
                .map_err(|e| io::Error::other(format!("could not queue chunk {pos:?}: {:?}", e.why)))?;
            self.pending.insert(ticket, Pending::Load(pos));
            self.loading.insert(pos);
            Ok(true)
        })
    }

    fn queue_pregen(&mut self, regions: &mut Regionizer<Region>, world: &WorldInfo) -> io::Result<()> {
        let mut budget = PREGEN_ADMIT
            .min(PREGEN_OUTSTANDING.saturating_sub(self.pregen.pending()))
            .min(CAPACITY - self.pending.len());
        for _ in 0..PREGEN_SCAN {
            if budget == 0 {
                break;
            }
            let Some(pos) = self.pregen.peek() else { break };
            if self.pregen.is_audit() {
                let ticket = self
                    .io
                    .submit(DiskWork::ProbeSavedTerrain {
                        pos,
                        dimension: world.dimension,
                        default_biome: world.default_biome(),
                    })
                    .map_err(|e| {
                        io::Error::other(format!("could not queue pregen audit {pos:?}: {:?}", e.why))
                    })?;
                self.pending
                    .insert(ticket, Pending::PregenAudit(pos, world.dimension));
                self.pregen.submit();
                budget -= 1;
                continue;
            }
            if self.loading.contains(&pos) {
                // A completion can be discarded if its viewer left the section. Keep this
                // position at the cursor until the bounded, already-admitted read resolves;
                // otherwise pregen reports success with a hole in the requested square.
                break;
            }
            if let Some(region) = regions
                .owner_of(SectionPos::of(pos))
                .and_then(|id| regions.get_mut(id))
                .filter(|region| region.chunks.is_loaded(pos))
            {
                if let Some(save) = region.chunks.prepare_pregen_save(pos) {
                    let token = save.token;
                    let ticket = self
                        .io
                        .submit(DiskWork::SaveChunk(Box::new(save.stored)))
                        .map_err(|e| {
                            region.chunks.apply_save(token, None);
                            io::Error::other(format!("could not queue pregen save {pos:?}: {:?}", e.why))
                        })?;
                    self.pending.insert(ticket, Pending::PregenSave(token));
                    self.pregen.submit();
                    budget -= 1;
                } else if region.chunks.pregen_waits_for_first_save(pos) {
                    // Dirty or in-flight no longer means this slot exists on disk.
                    // Retry at the same cursor after the ordinary writer confirms it.
                    break;
                } else {
                    // Existing disk revisions retain ownership.
                    self.pregen.skip();
                }
                continue;
            }

            // The same disk worker handles pregen and regular loads. A subsequent player load
            // of this position is queued after its pregen and receives the correct disk revision.
            let ticket = self
                .io
                .submit(DiskWork::PregenChunk {
                    pos,
                    generator: world.flat_generator(),
                })
                .map_err(|e| {
                    io::Error::other(format!("could not queue pregen chunk {pos:?}: {:?}", e.why))
                })?;
            self.pending.insert(ticket, Pending::Pregen(pos));
            self.pregen.submit();
            budget -= 1;
        }
        Ok(())
    }

    fn queue_saves(&mut self, regions: &mut Regionizer<Region>, budget: usize) -> io::Result<()> {
        self.queue_saves_except(regions, budget, None)
    }

    fn queue_saves_except(
        &mut self,
        regions: &mut Regionizer<Region>,
        mut budget: usize,
        failed: Option<&FxHashSet<ChunkPos>>,
    ) -> io::Result<()> {
        // Dirty regions can keep refilling the six-slot tick budget, so restart after the
        // last writer instead of always draining the lowest numbered slot first. A cursor
        // may outlive a merged/split region; it is only a slot boundary, not an owner reference.
        if budget == 0 {
            return Ok(());
        }
        let slots = regions.slots_mut();
        let start = save_scan_start(self.save_cursor, slots.len());
        let (head, tail) = slots.split_at_mut(start);
        let order = tail.iter_mut().zip(start..).chain(head.iter_mut().zip(0..start));
        for (slot, index) in order {
            if budget == 0 {
                break;
            }
            let Some(region) = slot else { continue };
            let saves = match failed {
                Some(failed) => region.chunks.prepare_saves_except(budget, failed),
                None => region.chunks.prepare_saves(budget),
            };
            let mut queue_error = None;
            for save in saves {
                if queue_error.is_some() {
                    region.chunks.apply_save(save.token, None);
                    continue;
                }
                match self.io.submit(DiskWork::SaveChunk(Box::new(save.stored))) {
                    Ok(ticket) => {
                        self.pending.insert(ticket, Pending::Save(save.token));
                        self.save_cursor = Some(index as RegionId);
                        budget -= 1;
                    }
                    Err(e) => {
                        region.chunks.apply_save(save.token, None);
                        queue_error = Some(io::Error::other(format!(
                            "could not queue chunk save: {:?}",
                            e.why
                        )));
                    }
                }
            }
            if let Some(error) = queue_error {
                return Err(error);
            }
        }
        Ok(())
    }

    fn apply_result(
        &mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        tick: u64,
        work: Completion,
        closing: bool,
    ) -> io::Result<()> {
        let expected = self
            .chest_in_flight
            .filter(|&(ticket, _)| ticket == work.ticket)
            .map(|(_, kind)| kind);
        let (seen, valid_reply, applied, ambiguous) = match &work.result {
            Ok(DiskReply::ChestTransfer(outcome)) => (
                Some(ChestKind::Audit),
                true,
                matches!(outcome, FencedChestOutcome::Applied(_)),
                matches!(outcome, FencedChestOutcome::NeedsRecovery(_)),
            ),
            Ok(DiskReply::ChestTransferLive(outcome)) => (
                Some(ChestKind::Live),
                true,
                matches!(outcome, LiveChestOutcome::Applied(_)),
                matches!(outcome, LiveChestOutcome::NeedsRecovery(_)),
            ),
            Err(error) => {
                let kind = match error.work {
                    DiskWork::TransferChest(_) => Some(ChestKind::Audit),
                    DiskWork::TransferChestLive(_) => Some(ChestKind::Live),
                    _ => None,
                };
                (kind, false, false, false)
            }
            _ => (None, false, false, false),
        };
        if expected.is_some() || seen.is_some() {
            // Normal polling stops once this slot is set; neither ordinary
            // ticket routing nor a second submission can overwrite it.
            if expected.is_some() {
                self.chest_in_flight = None;
            }
            let valid = valid_reply && expected == seen;
            self.chest_recovery_required |= !valid || ambiguous;
            if valid && applied {
                self.chest_adoption = Some(work.ticket);
            }
            self.chest_completion = Some(work);
            return if valid {
                Ok(())
            } else {
                Err(io::Error::other("mismatched chest transfer completion"))
            };
        }
        // A save reply must refer to the snapshot admitted under this ticket.
        // Otherwise dropping the reservation could allow a second writer while
        // the real write is still outstanding, or advance pregen prematurely.
        if let Some(Pending::Save(token) | Pending::PregenSave(token)) = self.pending.get(&work.ticket) {
            let matching = match &work.result {
                Ok(DiskReply::ChunkSaved(snapshot)) => snapshot.chunk().pos() == token.pos,
                Err(failure) => matches!(&failure.work, DiskWork::SaveChunk(snapshot)
                    if snapshot.chunk().pos() == token.pos),
                _ => false,
            };
            if !matching {
                return Err(io::Error::other(format!(
                    "mismatched chunk save reply for {:?}",
                    token.pos
                )));
            }
        }
        if let Some(Pending::Load(pos) | Pending::PortalLoad(pos)) = self.pending.get(&work.ticket) {
            let matching = match &work.result {
                Ok(DiskReply::Chunk { pos: got, chunk }) => {
                    got == pos
                        && chunk
                            .as_ref()
                            .is_none_or(|snapshot| snapshot.chunk().pos() == *pos)
                }
                Err(failure) => {
                    matches!(&failure.work, DiskWork::LoadChunk { pos: got, dimension, .. } if got == pos && *dimension == world.dimension)
                }
                _ => false,
            };
            if !matching {
                return Err(io::Error::other(format!(
                    "world IO returned a different chunk or reply for {pos:?}"
                )));
            }
        }
        #[cfg(test)]
        if let Some(Pending::NativeFixtureProbe(pos)) = self.pending.get(&work.ticket) {
            let matching = Self::native_fixture_reply_matches(&work, *pos);
            if !matching {
                return Err(io::Error::other("mismatched native fixture probe reply"));
            }
        }
        #[cfg(test)]
        if let Some(Pending::NativeFixtureSave(pos)) = self.pending.get(&work.ticket) {
            if !Self::native_fixture_save_matches(&work, *pos) {
                return Err(io::Error::other("mismatched native fixture save reply"));
            }
            let Some((ticket, coord, reply)) = self.native_fixture_slot.as_mut() else {
                return Err(io::Error::other("missing native fixture save reservation"));
            };
            if *ticket != work.ticket || *coord != *pos || reply.is_some() || self.native_save.is_none() {
                return Err(io::Error::other("mismatched native fixture save reservation"));
            }
            let ticket = work.ticket;
            if closing {
                self.loading.remove(pos);
                self.native_fixture_slot = None;
                self.native_save = None;
            } else {
                *reply = Some(work);
            }
            self.pending.remove(&ticket);
            return Ok(());
        }
        let pending = self
            .pending
            .remove(&work.ticket)
            .ok_or_else(|| io::Error::other("unknown world IO completion"))?;
        match pending {
            #[cfg(test)]
            Pending::NativeFixtureSave(_) => unreachable!("handled before completion dispatch"),
            #[cfg(test)]
            Pending::NativeFixtureProbe(pos) => {
                let Some((ticket, reserved, reply)) = self.native_fixture_slot.as_mut() else {
                    return Err(io::Error::other("missing native fixture reservation"));
                };
                if *ticket != work.ticket || *reserved != pos || reply.is_some() {
                    return Err(io::Error::other("mismatched native fixture reservation"));
                }
                *reply = Some(work);
            }
            #[cfg(test)]
            Pending::OwnedSavedLoad { pos, claimed } => {
                self.loading.remove(&pos);
                let section = SectionPos::of(pos);
                if claimed {
                    Self::release_owned_saved_section(regions, section)?;
                }
                let loaded = match work.result {
                    Ok(DiskReply::Chunk { pos: returned, chunk })
                        if returned == pos
                            && chunk.as_ref().is_none_or(|stored| stored.chunk().pos() == pos) =>
                    {
                        chunk
                    }
                    Err(fail)
                        if matches!(fail.work, DiskWork::LoadChunk { pos: requested, dimension, .. }
                        if requested == pos && dimension == world.dimension) =>
                    {
                        if claimed && !closing {
                            self.owned_saved_negative = Some((work.ticket, OwnedSavedReadOutcome::Refused));
                        }
                        return Ok(());
                    }
                    _ => return Err(io::Error::other("mismatched saved-only load completion")),
                };
                if !claimed || closing {
                    return Ok(());
                }
                if let Some(stored) = loaded {
                    let region = regions
                        .owner_of(section)
                        .and_then(|owner| regions.get_mut(owner))
                        .ok_or_else(|| io::Error::other("saved-only load lost its current region"))?;
                    if region.chunks.insert_stored(*stored, tick) {
                        region.sections.add_ref(section);
                        let pin = region
                            .chunks
                            .pin_simulation(pos)
                            .ok_or_else(|| io::Error::other("verified stored holder could not be pinned"))?;
                        self.owned_saved_pin = Some((work.ticket, pos, pin));
                    } else {
                        self.owned_saved_negative = Some((work.ticket, OwnedSavedReadOutcome::Refused));
                    }
                } else {
                    self.owned_saved_negative = Some((work.ticket, OwnedSavedReadOutcome::Missing));
                }
            }
            Pending::Load(pos) | Pending::PortalLoad(pos) => {
                let portal = matches!(pending, Pending::PortalLoad(_));
                if portal {
                    self.portal_reads -= 1;
                }
                self.loading.remove(&pos);
                if closing {
                    return Ok(());
                }
                let (loaded, outside) = match work.result {
                    Ok(DiskReply::Chunk { chunk, .. }) => (chunk, false),
                    Err(fail)
                        if !portal
                            && matches!(fail.error, WorldDiskError::OutsidePlayableTerrain(got) if got == pos) =>
                    {
                        // View distance can include columns beyond the playable
                        // edge. Serve air without creating editable terrain.
                        (None, true)
                    }
                    Err(fail) if portal => {
                        tracing::warn!("portal preload refused chunk {pos:?}: {}", fail.error);
                        let now = Instant::now();
                        while self
                            .failed_portal_loads
                            .front()
                            .is_some_and(|&(_, retry_at)| retry_at <= now)
                        {
                            self.failed_portal_loads.pop_front();
                        }
                        if self.failed_portal_loads.len() == PORTAL_FAILURES {
                            self.failed_portal_loads.pop_front();
                        }
                        self.failed_portal_loads
                            .push_back((pos, now + PORTAL_RETRY_COOLDOWN));
                        return Ok(());
                    }
                    Err(fail) => {
                        return Err(io::Error::other(format!(
                            "could not load chunk {pos:?}: {}",
                            fail.error
                        )));
                    }
                    _ => return Err(io::Error::other("wrong disk response for load")),
                };
                let section = SectionPos::of(pos);
                if let Some(region) = regions.owner_of(section).and_then(|id| regions.get_mut(id)) {
                    // There may be no viewers left by the time the result arrives. Loaded chunks
                    // carry a section reference and are reclaimed by the normal unload timer.
                    let added = match loaded {
                        Some(chunk) => region.chunks.insert_stored(*chunk, tick),
                        None if self.pregen_only || outside => {
                            region.chunks.insert_placeholder(pos, tick, world)
                        }
                        None => region.chunks.load(pos, tick, world),
                    };
                    if added {
                        region.sections.add_ref(section);
                    }
                }
            }
            Pending::RestoreProbe {
                player,
                pos,
                dimension,
            } => {
                self.restore_reads -= 1;
                let result = match work.result {
                    Ok(DiskReply::SavedTerrain {
                        pos: got,
                        dimension: got_dim,
                        present,
                    }) if got == pos && got_dim == dimension => {
                        if present {
                            RestoreResult::Present
                        } else {
                            RestoreResult::Missing
                        }
                    }
                    Err(fail)
                        if matches!(
                            fail.work,
                            DiskWork::ProbeSavedTerrain { pos: got, dimension: got_dim, .. }
                                if got == pos && got_dim == dimension
                        ) =>
                    {
                        RestoreResult::Refused(fail.error.to_string())
                    }
                    _ => return Err(io::Error::other("mismatched saved terrain reply")),
                };
                #[cfg(test)]
                {
                    self.fixture_probe_ack = Some((
                        work.ticket,
                        player,
                        pos,
                        dimension,
                        !matches!(result, RestoreResult::Refused(_)),
                    ));
                }
                if let (false, Some(player)) = (closing, player) {
                    self.restore_done.insert(player, result);
                }
            }
            Pending::PregenAudit(pos, dimension) => {
                let result = match work.result {
                    Ok(DiskReply::SavedTerrain {
                        pos: got,
                        dimension: actual,
                        present,
                    }) if got == pos && actual == dimension => Ok(!present),
                    Err(fail)
                        if matches!(fail.work, DiskWork::ProbeSavedTerrain { pos: got, dimension: actual, .. }
                        if got == pos && actual == dimension) =>
                    {
                        Err(format!("chunk ({}, {}): {}", pos.x, pos.z, fail.error))
                    }
                    _ => return Err(io::Error::other("wrong disk response for pregen audit")),
                };
                if let Some(message) = self.pregen.complete(result) {
                    tracing::info!("{message}");
                }
            }
            Pending::Pregen(pos) => {
                let result = match work.result {
                    Ok(DiskReply::Pregen { created }) => Ok(created),
                    Err(fail) => Err(format!("chunk ({}, {}): {}", pos.x, pos.z, fail.error)),
                    _ => return Err(io::Error::other("wrong disk response for pregen")),
                };
                if let Some(message) = self.pregen.complete(result) {
                    tracing::info!("{message}");
                }
            }
            Pending::Save(token) | Pending::PregenSave(token) => {
                let pregen = matches!(pending, Pending::PregenSave(_));
                let pos = token.pos;
                let region = regions
                    .owner_of(SectionPos::of(pos))
                    .and_then(|id| regions.get_mut(id))
                    .ok_or_else(|| io::Error::other(format!("lost ownership of dirty chunk {pos:?}")))?;
                let saved = match work.result {
                    Ok(DiskReply::ChunkSaved(snapshot)) => *snapshot,
                    Err(fail) => {
                        if !region.chunks.apply_save(token, None) {
                            return Err(io::Error::other(format!(
                                "stale failed save completion for chunk {pos:?}"
                            )));
                        }
                        if pregen {
                            if let Some(message) = self
                                .pregen
                                .complete(Err(format!("chunk {pos:?}: {}", fail.error)))
                            {
                                tracing::info!("{message}");
                            }
                            return Ok(());
                        }
                        return Err(io::Error::other(format!(
                            "could not save chunk {pos:?}: {}",
                            fail.error
                        )));
                    }
                    _ => return Err(io::Error::other("wrong disk response for save")),
                };
                if !region.chunks.apply_save(token, Some(saved)) {
                    return Err(io::Error::other(format!(
                        "stale save completion for chunk {pos:?}"
                    )));
                }
                if pregen {
                    if let Some(message) = self.pregen.complete(Ok(true)) {
                        tracing::info!("{message}");
                    }
                }
            }
        }
        Ok(())
    }

    /// Emergency drain. Do not route worker results back into potentially
    /// failed owners, dispatch new writes, or interpret a fenced chest reply
    /// as a recovered transaction.
    pub(super) fn finish_admitted(self) -> io::Result<()> {
        let chest_fenced = self.chest_fenced();
        let Self {
            io,
            mut pending,
            chest_in_flight,
            ..
        } = self;
        let mut first_error = chest_fenced.then(|| {
            io::Error::other("emergency drain left fenced chest state unreconciled; inspect recovery state before any retry")
        });
        let completions = io.finish().map_err(|error| {
            if chest_fenced {
                io::Error::other(format!("{error}; fenced chest state remains unreconciled"))
            } else {
                error
            }
        })?;
        for completion in completions {
            if chest_in_flight.is_some_and(|(ticket, _)| ticket == completion.ticket) {
                continue;
            }
            #[cfg(test)]
            if let Some(Pending::NativeFixtureProbe(pos)) = pending.get(&completion.ticket) {
                if Self::native_fixture_reply_matches(&completion, *pos) {
                    pending.remove(&completion.ticket);
                    continue;
                }
            }
            #[cfg(test)]
            if let Some(Pending::NativeFixtureSave(pos)) = pending.get(&completion.ticket) {
                if completion.result.is_ok() && Self::native_fixture_save_matches(&completion, *pos) {
                    pending.remove(&completion.ticket);
                    continue;
                }
            }
            #[cfg(test)]
            if matches!(
                pending.get(&completion.ticket),
                Some(Pending::OwnedSavedLoad { .. })
            ) {
                // This read-only lane can confirm nothing during emergency
                // shutdown; ownership is already unavailable.
                pending.remove(&completion.ticket);
                continue;
            }
            let error = match (pending.remove(&completion.ticket), completion.result) {
                (
                    Some(Pending::Load(pos) | Pending::PortalLoad(pos)),
                    Ok(DiskReply::Chunk { pos: got, chunk }),
                ) if got == pos && chunk.as_ref().is_none_or(|chunk| chunk.chunk().pos() == pos) => {
                    continue;
                }
                (
                    Some(Pending::Save(token) | Pending::PregenSave(token)),
                    Ok(DiskReply::ChunkSaved(chunk)),
                ) if chunk.chunk().pos() == token.pos => continue,
                (
                    Some(Pending::RestoreProbe { pos, dimension, .. }),
                    Ok(DiskReply::SavedTerrain {
                        pos: got,
                        dimension: got_dim,
                        ..
                    }),
                ) if got == pos && got_dim == dimension => continue,
                (Some(Pending::RestoreProbe { pos, dimension, .. }), Err(fail))
                    if matches!(fail.work, DiskWork::ProbeSavedTerrain {
                        pos: got, dimension: got_dim, ..
                    } if got == pos && got_dim == dimension) =>
                {
                    // Read-only admission refusal cannot leave a durable write uncertain.
                    continue;
                }
                (
                    Some(Pending::PregenAudit(pos, dim)),
                    Ok(DiskReply::SavedTerrain {
                        pos: got, dimension, ..
                    }),
                ) if got == pos && dimension == dim => continue,
                (Some(Pending::PregenAudit(pos, dim)), Err(fail)) if matches!(fail.work, DiskWork::ProbeSavedTerrain { pos: got, dimension, .. } if got == pos && dimension == dim) =>
                {
                    continue;
                }
                (Some(Pending::Pregen(_)), Ok(DiskReply::Pregen { .. })) => continue,
                (Some(Pending::Load(pos) | Pending::PortalLoad(pos)), Err(fail))
                    if matches!(fail.error, WorldDiskError::OutsidePlayableTerrain(got) if got == pos)
                        && matches!(fail.work, DiskWork::LoadChunk { pos: got, .. } if got == pos) =>
                {
                    continue;
                }
                (Some(Pending::Load(pos) | Pending::PortalLoad(pos)), Err(fail)) => {
                    io::Error::other(format!("admitted terrain read {pos:?} failed: {}", fail.error))
                }
                (Some(Pending::Save(token) | Pending::PregenSave(token)), Err(fail)) => {
                    io::Error::other(format!(
                        "admitted terrain write {:?} was not confirmed: {}",
                        token.pos, fail.error
                    ))
                }
                (Some(Pending::Pregen(pos)), Err(fail)) => io::Error::other(format!(
                    "admitted terrain generation {pos:?} was not confirmed: {}",
                    fail.error
                )),
                _ => io::Error::other("unexpected admitted terrain reply; outcome not confirmed"),
            };
            tracing::error!(ticket = completion.ticket, %error, "Emergency terrain disk reply");
            first_error.get_or_insert(error);
        }
        if !pending.is_empty() {
            first_error.get_or_insert_with(|| io::Error::other("admitted terrain replies are missing"));
        }
        first_error.map_or(Ok(()), Err)
    }

    pub fn finish(
        mut self,
        regions: &mut Regionizer<Region>,
        world: &WorldInfo,
        tick: u64,
    ) -> io::Result<()> {
        #[cfg(test)]
        self.release_ready_owned_saved_pin(regions)?;
        // Drain results first, then submit remaining edits (including edits newer than an in-flight
        // snapshot). A failed chunk remains dirty, but must not prevent unrelated chunks from
        // reaching disk or enter a retry loop. A chest fence or unexpected completion still stops us.
        let mut failed = FxHashSet::default();
        let mut first_error = None;
        loop {
            self.chest_shutdown_guard()?;
            while !self.is_drained() {
                let result = self.io.wait()?;
                let rejected_save = match (self.pending.get(&result.ticket), &result.result) {
                    (Some(Pending::Save(token)), Err(failure)) if matches!(&failure.work, DiskWork::SaveChunk(chunk) if chunk.chunk().pos() == token.pos) => {
                        Some(token.pos)
                    }
                    _ => None,
                };
                if let Err(error) = self.apply_result(regions, world, tick, result, true) {
                    let Some(pos) = rejected_save else {
                        return Err(error);
                    };
                    failed.insert(pos);
                    if first_error.is_some() {
                        tracing::error!(%error, "another chunk could not be saved at shutdown");
                    } else {
                        first_error = Some(error);
                    }
                }
                self.chest_shutdown_guard()?;
            }
            if !regions.iter().any(|(_, region)| region.chunks.has_unsaved()) {
                break;
            }
            self.queue_saves_except(regions, CAPACITY, Some(&failed))?;
            if self.pending.is_empty() {
                if first_error.is_some() {
                    break;
                }
                return Err(io::Error::other("dirty chunks made no progress at shutdown"));
            }
        }
        if !self.io.finish()?.is_empty() {
            return Err(io::Error::other("untracked world IO completion at shutdown"));
        }
        first_error.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use morecore_types::BlockPos;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("morecore-portal-load-{:032x}", rand::random::<u128>())))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn dispatched_loopback_unknown_seed_does_not_reserve_or_write() {
        use super::super::world_disk::WorldDisk;
        use std::sync::atomic::{AtomicU8, Ordering};

        let f = Fixture::new();
        let mut world = WorldInfo::flat(Dimension::Nether, Default::default());
        world.seed = None;
        let mut storage = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let trace = std::sync::Arc::new(AtomicU8::new(0));
        let target = ChunkPos::new(-2, -16);
        let failure = storage
            .reserve_dispatched_loopback(NonZeroU64::MIN, target, &world, &trace)
            .unwrap_err();
        assert_eq!(failure.to_string(), "loopback world seed is unknown");
        assert_eq!(trace.load(Ordering::Acquire), 0);
        assert!(storage.native_fixture_slot.is_none());
        assert!(storage.native_compute.is_none());
        assert!(storage.pending.is_empty());

        let mut regions = Regionizer::<Region>::new(false);
        storage.finish(&mut regions, &world, 0).unwrap();
        assert!(!f.0.join("DIM-1/region/r.-1.-1.mca").exists());
        let mut disk = WorldDisk::open_in_dimension(&f.0, world.dimension).unwrap();
        assert!(
            disk.load_chunk(
                target,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome()
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn foreign_chunk_save_reply_does_not_release_the_admitted_write() {
        use super::super::{
            storage_io::DiskFailure,
            world_disk::{StoredChunk, WorldDisk, WorldDiskError},
        };

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut disk = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let target = BlockPos::new(0, 8, 0);
        let foreign = ChunkPos::new(64, 0);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(target.chunk()));
        regions.resolve(1);
        let id = regions.owner_of(SectionPos::of(target.chunk())).unwrap();
        let stone = morecore_data::BlockState::default_of("stone").unwrap();
        let chunks = &mut regions.get_mut(id).unwrap().chunks;
        assert!(chunks.load(target.chunk(), 0, &world));
        assert_eq!(
            chunks.set_block(target, stone),
            Some(morecore_data::BlockState::AIR)
        );
        disk.queue_saves(&mut regions, 1).unwrap();
        let ticket = *disk.pending.keys().next().unwrap();
        let snapshot = || Box::new(StoredChunk::new(world.flat_generator().generate(foreign)));
        for result in [
            Ok(DiskReply::ChunkSaved(snapshot())),
            Err(DiskFailure {
                work: DiskWork::SaveChunk(snapshot()),
                error: WorldDiskError::Io(io::Error::other("foreign snapshot")),
            }),
        ] {
            let failure = disk.apply_result(&mut regions, &world, 1, Completion { ticket, result }, false);
            assert!(
                failure
                    .unwrap_err()
                    .to_string()
                    .contains("mismatched chunk save reply")
            );
            disk.queue_saves(&mut regions, 1).unwrap();
            assert_eq!(disk.pending.len(), 1);
            assert!(disk.pending.contains_key(&ticket));
        }
        let done = disk.io.wait().unwrap();
        assert_eq!(done.ticket, ticket);
        disk.apply_result(&mut regions, &world, 2, done, false).unwrap();
        assert!(!regions.get_mut(id).unwrap().chunks.has_unsaved());
        disk.finish(&mut regions, &world, 2).unwrap();
        let mut actual = WorldDisk::open(&f.0).unwrap();
        let stored = actual
            .load_chunk(
                target.chunk(),
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(stored.chunk().block(0, target.y, 0), stone);
    }

    #[test]
    fn queued_chunk_save_follows_holder_across_merge_split_and_slot_reuse() {
        use morecore_data::BlockState;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut disk = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let anchor = regions.create();
        let original = regions.create();
        let west = SectionPos::new(0, 0);
        let bridge = SectionPos::new(1, 0);
        let target = ChunkPos::new(16, 0);
        let east = SectionPos::of(target);
        assert_eq!(east, SectionPos::new(2, 0));
        regions.get_mut(anchor).unwrap().sections.add_ref(west);
        let region = regions.get_mut(original).unwrap();
        region.sections.add_ref(east);
        assert!(region.chunks.load(target, 0, &world));
        regions.resolve(1);
        assert_eq!(regions.owner_of(east), Some(original));
        let at = BlockPos::new(target.x * 16, 8, 0);
        let first = BlockState::default_of("stone").unwrap();
        let later = BlockState::default_of("dirt").unwrap();
        let region = regions.get_mut(original).unwrap();
        assert_eq!(region.chunks.set_block(at, first), Some(BlockState::AIR));
        disk.queue_saves(&mut regions, 1).unwrap();
        let (&ticket, pending) = disk.pending.iter().next().unwrap();
        assert!(matches!(pending, Pending::Save(token) if token.pos == target));
        assert_eq!(
            regions.get_mut(original).unwrap().chunks.set_block(at, later),
            Some(first)
        );

        regions.get_mut(anchor).unwrap().sections.add_ref(bridge);
        regions.resolve(2);
        let merged = regions.owner_of(east).unwrap();
        assert_eq!(merged, anchor);
        let reused = regions.create();
        assert_eq!(reused, original);
        let distant = SectionPos::new(20, 0);
        regions.get_mut(reused).unwrap().sections.add_ref(distant);
        regions.get_mut(merged).unwrap().sections.remove_ref(bridge);
        regions.resolve(3);
        regions.check();
        let current = regions.owner_of(east).unwrap();
        assert_ne!(current, merged);
        assert_ne!(current, original);
        assert_eq!(regions.owner_of(distant), Some(original));
        assert!(!regions.get(original).unwrap().chunks.is_loaded(target));

        // The second edit cannot bypass the pending snapshot, even after
        // both owner changes. Acknowledgment updates only the current holder.
        disk.queue_saves(&mut regions, 1).unwrap();
        assert_eq!(disk.pending.len(), 1);
        let done = disk.io.wait().unwrap();
        assert_eq!(done.ticket, ticket);
        match &done.result {
            Ok(DiskReply::ChunkSaved(snapshot)) => {
                assert_eq!(snapshot.chunk().block(0, at.y, 0), first);
            }
            _ => panic!("missing first durable save result"),
        }
        disk.apply_result(&mut regions, &world, 4, done, false).unwrap();
        let region = regions.get(current).unwrap();
        assert_eq!(region.chunks.block(at), Some(later));
        assert!(region.chunks.has_unsaved());
        disk.finish(&mut regions, &world, 5).unwrap();

        let mut reopened = WorldDisk::open(&f.0).unwrap();
        let saved = reopened
            .load_chunk(
                target,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(saved.chunk().block(0, at.y, 0), later);
    }

    #[test]
    fn dirty_region_cannot_consume_the_next_regions_save_budget() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut disk = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let busy = regions.create();
        let later = regions.create();
        let distant = ChunkPos::new(64, 0);
        let stone = morecore_data::BlockState::default_of("stone").unwrap();
        for (id, x) in [(busy, 0), (busy, 1), (later, distant.x)] {
            let pos = ChunkPos::new(x, 0);
            let r = regions.get_mut(id).unwrap();
            assert!(r.chunks.load(pos, 0, &world));
            assert_eq!(
                r.chunks.set_block(BlockPos::new(x * 16, 8, 0), stone),
                Some(morecore_data::BlockState::AIR)
            );
        }

        // Without rotation the second call spends the whole budget on the busy region again.
        disk.queue_saves(&mut regions, 1).unwrap();
        assert_eq!(disk.save_cursor, Some(busy));
        disk.queue_saves(&mut regions, 1).unwrap();
        assert_eq!(disk.save_cursor, Some(later));
        let queued = |pos| {
            disk.pending
                .values()
                .any(|work| matches!(work, Pending::Save(token) if token.pos == pos))
        };
        assert!(queued(distant));
        assert_eq!(disk.pending.len(), 2);

        disk.queue_saves(&mut regions, 1).unwrap();
        assert_eq!(disk.save_cursor, Some(busy));
        assert_eq!(disk.pending.len(), 3);
    }

    fn missing_chest_request() -> Box<FencedChestRequest> {
        Box::new(FencedChestRequest {
            pos: BlockPos::new(1, 0, 1),
            uuid: 123,
            source: crate::game::chest_prepare::TransferSource::Chest(0),
            default_biome: morecore_data::biome_by_name("plains").unwrap(),
            expected_player: [None; 36],
            expected_chest: [None; 27],
        })
    }

    fn wait_for_poll(io: &mut PersistentChunks, regions: &mut Regionizer<Region>, world: &WorldInfo) {
        let start = std::time::Instant::now();
        while !io.is_drained() {
            io.poll_completions(regions, world, 1).unwrap();
            assert!(start.elapsed() < std::time::Duration::from_secs(3));
            std::thread::yield_now();
        }
    }

    #[test]
    fn dispatched_native_compute_keeps_reservation_and_revokes_stale_owner() {
        let f = Fixture::new();
        let world = WorldInfo::flat(Dimension::Nether, Default::default());
        let target = ChunkPos::new(-1, -16);
        let owner = NonZeroU64::new(1).unwrap();
        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        for revoke in [true, false] {
            let neighbor = ChunkPos::new(if revoke { -2 } else { -3 }, -16);
            assert!(
                io.start_dispatched_native_compute(owner, 0, target, &world)
                    .unwrap()
            );
            assert!(io.preload_portal(neighbor, &world).unwrap());
            wait_for_poll(&mut io, &mut regions, &world);
            assert!(!io.loading.contains(&neighbor));
            io.poll_dispatched_native_compute(Some(owner));
            assert!(io.loading.contains(&target));
            assert!(!io.preload_portal(target, &world).unwrap());
            if revoke {
                io.poll_dispatched_native_compute(NonZeroU64::new(2));
            }
            let ticket = io.native_fixture_slot.as_ref().map(|slot| slot.0);
            let start = Instant::now();
            let receipt = loop {
                let receipt =
                    ticket.and_then(|ticket| io.take_dispatched_native_compute(Some(owner), ticket, target));
                if receipt.is_some() || io.native_compute.is_none() {
                    break receipt;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            };
            assert_eq!(receipt.is_some(), !revoke);
            assert!(!io.loading.contains(&target));
        }
        assert_eq!(regions.iter().count(), 0);
        assert!(!f.0.join("DIM-1/region/r.-1.-1.mca").exists());
    }

    #[test]
    fn dispatched_native_ready_stays_reserved_until_exact_collection_or_owner_change() {
        let f = Fixture::new();
        let world = WorldInfo::flat(Dimension::Nether, Default::default());
        let target = ChunkPos::new(-1, -16);
        let owner = NonZeroU64::new(1).unwrap();
        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        for stale in [true, false] {
            let neighbor = ChunkPos::new(if stale { -2 } else { -3 }, -16);
            assert!(
                io.start_dispatched_native_compute(owner, 0, target, &world)
                    .unwrap()
            );
            wait_for_poll(&mut io, &mut regions, &world);
            let ticket = io.native_fixture_slot.as_ref().unwrap().0;
            let start = Instant::now();
            while io.native_compute.as_ref().unwrap().ready.is_none() {
                io.poll_dispatched_native_compute(Some(owner));
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(io.preload_portal(neighbor, &world).unwrap());
            wait_for_poll(&mut io, &mut regions, &world);
            assert!(!io.loading.contains(&neighbor));
            assert!(
                io.take_dispatched_native_compute(None, ticket.wrapping_add(1), target)
                    .is_none()
            );
            assert!(
                io.take_dispatched_native_compute(None, ticket, neighbor)
                    .is_none()
            );
            assert!(!io.preload_portal(target, &world).unwrap());
            let collector = if stale { NonZeroU64::new(2) } else { Some(owner) };
            assert_eq!(
                io.take_dispatched_native_compute(collector, ticket, target)
                    .is_some(),
                !stale
            );
            assert!(!io.loading.contains(&target));
            assert!(
                io.take_dispatched_native_compute(Some(owner), ticket, target)
                    .is_none()
            );
        }
        assert_eq!(regions.iter().count(), 0);
        assert!(!f.0.join("DIM-1/region/r.-1.-1.mca").exists());
    }

    #[test]
    fn dispatched_native_save_retains_reservation_through_exact_durable_readback() {
        use super::super::{world::Chunks, world_disk::StoredChunk};
        let dim = Dimension::Nether;
        let world = WorldInfo::flat(dim, Default::default());
        let target = ChunkPos::new(-1, -16);
        let neighbor = ChunkPos::new(-33, -16);
        let owner = NonZeroU64::new(1).unwrap();
        for revoke in [false, true] {
            let f = Fixture::new();
            let biome = world.default_biome();
            let mut disk = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
            disk.save_chunk(&mut StoredChunk::new(world.flat_generator().generate(neighbor)))
                .unwrap();
            assert!(
                disk.load_chunk(target, dim.min_y(), dim.height(), biome)
                    .unwrap()
                    .is_none()
            );
            drop(disk);
            let path = f.0.join("DIM-1/region/r.-2.-1.mca");
            let neighbor_before = std::fs::read(&path).unwrap();
            let mut io = PersistentChunks::start(&f.0, dim, true).unwrap();
            let mut regions = Regionizer::<Region>::new(false);
            assert!(
                io.start_dispatched_native_compute(owner, 0, target, &world)
                    .unwrap()
            );
            wait_for_poll(&mut io, &mut regions, &world);
            let probe = io.native_fixture_slot.as_ref().unwrap().0;
            let start = Instant::now();
            let save = loop {
                if let Some(ticket) = io
                    .submit_dispatched_native_save(Some(owner), probe, target)
                    .unwrap()
                {
                    break ticket;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            };
            let mut cache = Chunks::default();
            assert!(
                io.take_dispatched_native_saved(Some(owner), save, target)
                    .is_none()
            );
            assert!(!cache.is_loaded(target));
            assert!(!io.preload_portal(target, &world).unwrap());
            assert!(io.preload_portal(neighbor, &world).unwrap());
            wait_for_poll(&mut io, &mut regions, &world);
            assert!(!io.loading.contains(&neighbor));
            assert!(io.loading.contains(&target));
            assert!(io.take_dispatched_native_saved(None, probe, target).is_none());
            assert!(io.take_dispatched_native_saved(None, save, neighbor).is_none());
            assert!(io.take_native_fixture_probe(save).is_none());
            if revoke {
                io.observe_dispatched_native_save_owner(NonZeroU64::new(2));
            }
            if let Some(saved) = io.take_dispatched_native_saved(Some(owner), save, target) {
                assert!(cache.insert_stored(*saved, 1));
            }
            assert_eq!(cache.is_loaded(target), !revoke);
            assert!(!io.loading.contains(&target));
            assert!(
                io.take_dispatched_native_saved(Some(owner), save, target)
                    .is_none()
            );
            io.finish_admitted().unwrap();
            assert_eq!(std::fs::read(path).unwrap(), neighbor_before);
            let mut restarted = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
            assert!(
                restarted
                    .load_chunk(target, dim.min_y(), dim.height(), biome)
                    .unwrap()
                    .is_some()
            );
        }
    }

    #[test]
    fn same_root_reopen_rejects_old_managed_save_receipt_but_reads_durable_chunk() {
        use super::super::{persistent_level::PersistentLevel, world::Chunks};
        use morecore_types::GameMode;

        let fixture = Fixture::new();
        fs::create_dir(&fixture.0).unwrap();
        let dim = Dimension::Nether;
        let open = || {
            PersistentLevel::open_in_dimension(
                &fixture.0,
                &Default::default(),
                "Managed receipt test",
                GameMode::Survival,
                dim,
            )
            .unwrap()
        };
        let initial = open();
        let root = initial.world_root().to_owned();
        drop(initial);
        let path = root.join("level.dat");
        let mut data = super::super::level_data::LevelData::read(&path).unwrap();
        let seed = 42;
        data.set_imported_generation_seed(seed).unwrap();
        data.write_atomic(&path).unwrap();
        let first = open();
        let old_owner = first.test_session_generation();
        assert_eq!(first.seed(), Some(seed));
        let world = WorldInfo::flat(dim, Default::default());
        let target = ChunkPos::new(-1, -16);
        let mut io = PersistentChunks::start_disk(first.open_terrain_disk().unwrap(), true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        assert!(
            io.start_dispatched_native_compute(old_owner, seed, target, &world)
                .unwrap()
        );
        wait_for_poll(&mut io, &mut regions, &world);
        let probe = io.native_fixture_slot.as_ref().unwrap().0;
        let start = Instant::now();
        let save = loop {
            if let Some(ticket) = io
                .submit_dispatched_native_save(Some(old_owner), probe, target)
                .unwrap()
            {
                break ticket;
            }
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(1));
        };
        wait_for_poll(&mut io, &mut regions, &world);
        let (ticket, pos, completion) = io.native_fixture_slot.take().unwrap();
        assert_eq!((ticket, pos), (save, target));
        let completion = completion.unwrap();
        assert_eq!(completion.ticket, save);
        assert!(matches!(&completion.result, Ok(DiskReply::ChunkSaved(saved))
            if saved.has_disk_revision() && saved.chunk().pos() == target && saved.chunk().dimension() == dim));
        let (owner, revoked, mut fence) = io.native_save.take().unwrap();
        assert_eq!(owner, old_owner);
        assert!(!revoked);
        io.finish_admitted().unwrap();
        drop(first);

        let next = open();
        assert_eq!(next.world_root(), root.as_path());
        assert_eq!(next.seed(), Some(seed));
        assert_ne!(next.test_session_generation(), old_owner);
        let mut cache = Chunks::default();
        assert!(matches!(
            fence.publish(Some(next.test_session_generation()), completion, &mut cache, 1),
            Ok(false)
        ));
        assert!(!cache.is_loaded(target));
        let mut disk = next.open_terrain_disk().unwrap();
        assert!(
            disk.load_chunk(target, dim.min_y(), dim.height(), world.default_biome())
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn managed_native_probe_rejects_unreadable_region_without_regeneration() {
        use super::super::{persistent_level::PersistentLevel, world_disk::StoredChunk};
        use morecore_types::GameMode;

        let fixture = Fixture::new();
        fs::create_dir(&fixture.0).unwrap();
        let dim = Dimension::Nether;
        let level = PersistentLevel::open_in_dimension(
            &fixture.0,
            &Default::default(),
            "Native read failure test",
            GameMode::Survival,
            dim,
        )
        .unwrap();
        let region_dir = level.world_root().join("DIM-1/region");
        fs::create_dir_all(&region_dir).unwrap();
        let bad_path = region_dir.join("r.-1.-1.mca");
        let bad_bytes = b"truncated header";
        fs::write(&bad_path, bad_bytes).unwrap();

        let world = WorldInfo::flat(dim, Default::default());
        let target = ChunkPos::new(-1, -16);
        let healthy = ChunkPos::new(0, -16);
        let mut disk = level.open_terrain_disk().unwrap();
        disk.save_chunk(&mut StoredChunk::new(world.flat_generator().generate(healthy)))
            .unwrap();
        let good_path = region_dir.join("r.0.-1.mca");
        let good_bytes = fs::read(&good_path).unwrap();

        let owner = level.test_session_generation();
        let mut io = PersistentChunks::start_disk(disk, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        assert!(
            io.start_dispatched_native_compute(owner, 42, target, &world)
                .unwrap()
        );
        assert!(io.loading.contains(&target));
        wait_for_poll(&mut io, &mut regions, &world);
        let reply = io.native_fixture_slot.as_ref().unwrap().2.as_ref().unwrap();
        assert!(matches!(&reply.result, Err(fail) if matches!(
            &fail.work, DiskWork::ProbeSavedTerrain { pos, dimension, .. }
                if *pos == target && *dimension == dim
        )));

        assert!(matches!(
            io.poll_dispatched_native_compute(Some(owner)),
            NativeDispatchProgress::Rejected
        ));
        assert!(!io.loading.contains(&target));
        assert!(io.native_fixture_slot.is_none());
        assert!(io.native_compute.is_none());
        assert!(io.native_save.is_none());

        let healthy_read = io
            .io
            .submit(DiskWork::LoadChunk {
                pos: healthy,
                dimension: dim,
                default_biome: world.default_biome(),
            })
            .map_err(|error| error.why)
            .unwrap();
        let done = io.io.wait().unwrap();
        assert_eq!(done.ticket, healthy_read);
        assert!(matches!(
            done.result, Ok(DiskReply::Chunk { pos, chunk: Some(chunk) })
                if pos == healthy && chunk.chunk().pos() == healthy && chunk.chunk().dimension() == dim
        ));
        assert_eq!(regions.iter().count(), 0);
        io.finish_admitted().unwrap();
        assert_eq!(fs::read(bad_path).unwrap(), bad_bytes);
        assert_eq!(fs::read(good_path).unwrap(), good_bytes);
    }

    #[test]
    fn native_fixture_probe_reserves_only_exact_coordinate_while_normal_worker_loads_neighbor() {
        let f = Fixture::new();
        let world = WorldInfo::flat(Dimension::Nether, Default::default());
        let target = ChunkPos::new(-1, -16);
        let neighbor = ChunkPos::new(-2, -16);
        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let ticket = io.reserve_native_fixture_probe(target, &world).unwrap().unwrap();
        assert!(io.take_native_fixture_probe(ticket).is_none());
        assert!(!io.preload_portal(target, &world).unwrap());
        assert!(io.preload_portal(neighbor, &world).unwrap());
        assert_eq!(io.pending.len(), 2);
        wait_for_poll(&mut io, &mut regions, &world);
        assert_eq!(io.portal_reads, 0);
        assert!(!io.loading.contains(&neighbor));
        assert!(io.loading.contains(&target));
        assert!(io.take_native_fixture_probe(ticket.wrapping_add(1)).is_none());
        assert!(!io.preload_portal(target, &world).unwrap());
        let actual = io.take_native_fixture_probe(ticket).unwrap();
        assert_eq!(actual.ticket, ticket);
        assert!(matches!(actual.result, Ok(DiskReply::SavedTerrain {
            pos, dimension: Dimension::Nether, present: false
        }) if pos == target));
        assert!(io.take_native_fixture_probe(ticket).is_none());
        assert!(io.preload_portal(target, &world).unwrap());
        wait_for_poll(&mut io, &mut regions, &world);
        assert_eq!(regions.iter().count(), 0);
        assert!(!f.0.join("DIM-1/region/r.-1.-1.mca").exists());
    }

    #[test]
    fn pregen_probe_routes_worker_completion_to_only_the_live_connection_without_chunk_insertion() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, 0);
        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        assert!(io.try_restore_probe(41, target, &world).unwrap());
        assert!(!io.try_restore_probe(41, target, &world).unwrap());
        io.cancel_restore_probe(41);
        assert!(io.try_restore_probe(42, target, &world).unwrap());
        wait_for_poll(&mut io, &mut regions, &world);
        assert_eq!(io.take_restore_probe(41), None);
        assert_eq!(io.take_restore_probe(42), Some(RestoreResult::Missing));
        assert_eq!(io.take_restore_probe(42), None);
        assert_eq!(io.restore_reads, 0);
        assert_eq!(regions.iter().count(), 0);
        assert!(!f.0.join("region/r.-1.0.mca").exists());
    }

    #[test]
    fn chest_admission_preserves_request_and_routes_completion_only_to_explicit_consumer() {
        use crate::game::{chest_disk_prepare::OfflinePrepareError, world_disk::WorldDiskError};
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        assert!(io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
        let earlier = *io.pending.keys().next().unwrap();
        let request = missing_chest_request();
        let original_ptr = std::ptr::from_ref(request.as_ref());
        let busy = io.try_submit_chest_transfer(request).err().unwrap();
        assert_eq!(busy.why, SubmitFailure::Busy);
        let DiskWork::TransferChest(request) = busy.work else {
            panic!("request lost")
        };
        assert_eq!(std::ptr::from_ref(request.as_ref()), original_ptr);
        wait_for_poll(&mut io, &mut regions, &world);
        assert!(io.take_chest_completion().is_none());

        let ticket = io
            .try_submit_chest_transfer(request)
            .map_err(|error| error.why)
            .unwrap();
        assert_eq!(ticket, earlier + 1);
        assert!(!io.preload_portal(ChunkPos::new(1, 0), &world).unwrap());
        wait_for_poll(&mut io, &mut regions, &world);
        assert_eq!(
            io.try_submit_chest_transfer(missing_chest_request())
                .err()
                .unwrap()
                .why,
            SubmitFailure::Busy
        );
        assert!(!io.preload_portal(ChunkPos::new(1, 0), &world).unwrap());
        let completion = io.take_chest_completion().unwrap();
        assert_eq!(completion.ticket, ticket);
        assert!(matches!(
            completion.result,
            Ok(DiskReply::ChestTransfer(FencedChestOutcome::RejectedNoJournal(
                OfflinePrepareError::Chest(WorldDiskError::MissingRetainedChest(_))
            )))
        ));
        assert!(io.preload_portal(ChunkPos::new(1, 0), &world).unwrap());
        io.finish(&mut regions, &world, 2).unwrap();
    }

    #[test]
    fn live_chest_jobs_share_the_fence_and_return_only_live_completions() {
        use crate::game::{chest_fenced_job::LiveChestRejection, world_disk::StoredChunk};
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let mut request = *missing_chest_request();
        request.source = crate::game::chest_prepare::TransferSource::Player(0);
        // Ensure the planner succeeds before the worker gets the missing disk chunk.
        let stone = morecore_data::item_by_name("stone").unwrap();
        request.expected_player[0] = Some(morecore_protocol::packets::play::ItemStack::new(stone, 1));
        let work = Box::new(LiveChestWork {
            checkpoint: StoredChunk::new(world.flat_generator().generate(request.pos.chunk())),
            request,
        });
        let ticket = io
            .try_submit_live_chest_transfer(work)
            .map_err(|error| error.why)
            .unwrap();
        assert_eq!(
            io.try_submit_chest_transfer(missing_chest_request())
                .err()
                .unwrap()
                .why,
            SubmitFailure::Busy
        );
        wait_for_poll(&mut io, &mut regions, &world);
        let result = io.take_chest_completion().unwrap();
        assert_eq!(result.ticket, ticket);
        assert!(matches!(
            result.result,
            Ok(DiskReply::ChestTransferLive(LiveChestOutcome::RejectedNoJournal(
                LiveChestRejection::CheckpointMismatch
            )))
        ));
        assert!(!io.acknowledge_chest_adoption(ticket, true));
        io.finish(&mut regions, &world, 2).unwrap();
    }

    #[test]
    fn audit_reply_cannot_acknowledge_a_live_ticket_even_with_same_number() {
        use crate::game::chest_replay::ReplayOutcome;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let ticket = 5;
        io.chest_in_flight = Some((ticket, ChestKind::Live));
        let audit = Completion {
            ticket,
            result: Ok(DiskReply::ChestTransfer(FencedChestOutcome::Applied(
                ReplayOutcome { synced_writes: 2 },
            ))),
        };
        assert!(io.apply_result(&mut regions, &world, 1, audit, false).is_err());
        assert_eq!(io.take_chest_completion().unwrap().ticket, ticket);
        assert!(!io.acknowledge_chest_adoption(ticket, true));
        assert!(io.finish(&mut regions, &world, 2).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn needs_recovery_keeps_disk_marker_and_refuses_shutdown_after_consumption() {
        use crate::game::{
            chest_fenced_job::FencedChestRecoveryReason,
            chest_journal_file::{prepare_pending, read_pending},
        };
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let root = f.0.canonicalize().unwrap();
        let prior = b"existing pending journal";
        prepare_pending(&root, prior).unwrap();
        let ticket = io
            .try_submit_chest_transfer(missing_chest_request())
            .map_err(|error| error.why)
            .unwrap();
        wait_for_poll(&mut io, &mut regions, &world);
        let completed = io.take_chest_completion().unwrap();
        assert_eq!(completed.ticket, ticket);
        assert!(matches!(
            completed.result,
            Ok(DiskReply::ChestTransfer(FencedChestOutcome::NeedsRecovery(
                FencedChestRecoveryReason::ExistingJournal
            )))
        ));
        assert!(io.is_drained());
        assert_eq!(
            io.try_submit_chest_transfer(missing_chest_request())
                .err()
                .unwrap()
                .why,
            SubmitFailure::Closed
        );
        assert!(!io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
        let error = io.finish(&mut regions, &world, 2).unwrap_err();
        assert!(error.to_string().contains("requires recovery"));
        assert_eq!(read_pending(&root).unwrap().as_deref(), Some(prior.as_slice()));
    }

    #[test]
    fn foreign_chunk_load_cannot_cross_the_ticket_ownership_boundary() {
        use super::super::world_disk::StoredChunk;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let requested = ChunkPos::new(0, 0);
        let foreign = ChunkPos::new(64, 0);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(requested));
        regions.resolve(1);
        let owner = regions.owner_of(SectionPos::of(requested)).unwrap();
        assert_ne!(regions.owner_of(SectionPos::of(foreign)), Some(owner));

        let ticket = 0;
        io.pending.insert(ticket, Pending::Load(requested));
        io.loading.insert(requested);
        for (pos, snapshot) in [(foreign, None), (requested, Some(foreign))] {
            let work = Completion {
                ticket,
                result: Ok(DiskReply::Chunk {
                    pos,
                    chunk: snapshot
                        .map(|pos| Box::new(StoredChunk::new(world.flat_generator().generate(pos)))),
                }),
            };
            let error = io.apply_result(&mut regions, &world, 1, work, false).unwrap_err();
            assert!(error.to_string().contains("different chunk"));
            assert!(io.loading.contains(&requested));
            assert!(io.pending.contains_key(&ticket));
            assert!(!regions.get_mut(owner).unwrap().chunks.is_loaded(requested));
        }
        let work = Completion {
            ticket,
            result: Ok(DiskReply::Chunk {
                pos: requested,
                chunk: None,
            }),
        };
        io.apply_result(&mut regions, &world, 1, work, false).unwrap();
        assert!(!io.loading.contains(&requested));
        assert!(!io.pending.contains_key(&ticket));
        assert!(regions.get_mut(owner).unwrap().chunks.is_loaded(requested));
    }

    #[test]
    fn unassociated_reply_is_retained_and_never_treated_as_an_ordinary_load() {
        use crate::game::chest_fenced_job::FencedChestRecoveryReason;
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let pos = ChunkPos::new(0, 0);
        assert!(io.preload_portal(pos, &world).unwrap());
        let ticket = *io.pending.keys().next().unwrap();
        let unexpected = Completion {
            ticket,
            result: Ok(DiskReply::ChestTransfer(FencedChestOutcome::NeedsRecovery(
                FencedChestRecoveryReason::ExistingJournal,
            ))),
        };
        assert!(
            io.apply_result(&mut regions, &world, 1, unexpected, false)
                .is_err()
        );
        assert!(io.pending.contains_key(&ticket));
        assert!(io.loading.contains(&pos));
        let stored = io.take_chest_completion().unwrap();
        assert_eq!(stored.ticket, ticket);
        assert!(matches!(stored.result, Ok(DiskReply::ChestTransfer(_))));
        assert!(io.finish(&mut regions, &world, 2).is_err());
    }

    #[test]
    fn receiving_applied_does_not_unfence_until_exact_live_adoption_acknowledgement() {
        use crate::game::chest_replay::ReplayOutcome;

        for adopted in [true, false] {
            let f = Fixture::new();
            let world = WorldInfo::flat_overworld(Default::default());
            let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
            let mut regions = Regionizer::<Region>::new(false);
            // Inject the successful envelope without constructing another native map.
            let ticket = 123;
            io.chest_in_flight = Some((ticket, ChestKind::Audit));
            io.apply_result(
                &mut regions,
                &world,
                1,
                Completion {
                    ticket,
                    result: Ok(DiskReply::ChestTransfer(FencedChestOutcome::Applied(
                        ReplayOutcome { synced_writes: 2 },
                    ))),
                },
                false,
            )
            .unwrap();
            assert!(!io.acknowledge_chest_adoption(ticket, true), "unread completion");
            assert_eq!(io.take_chest_completion().unwrap().ticket, ticket);
            assert!(io.is_drained());
            assert!(!io.acknowledge_chest_adoption(ticket + 1, true));
            assert!(!io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
            assert_eq!(
                io.try_submit_chest_transfer(missing_chest_request())
                    .err()
                    .unwrap()
                    .why,
                SubmitFailure::Busy
            );

            assert!(io.acknowledge_chest_adoption(ticket, adopted));
            assert!(!io.acknowledge_chest_adoption(ticket, true));
            if adopted {
                assert!(io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
                io.finish(&mut regions, &world, 2).unwrap();
            } else {
                assert!(!io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
                assert!(
                    io.finish(&mut regions, &world, 2)
                        .unwrap_err()
                        .to_string()
                        .contains("requires recovery")
                );
            }
        }
    }

    #[test]
    fn shutdown_reports_failed_chunk_and_still_flushes_newer_healthy_edit() {
        use super::super::world_disk::WorldDisk;
        use morecore_data::BlockState;
        use morecore_world::anvil::RegionPos;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let bad = BlockPos::new(0, 8, 0);
        let healthy = BlockPos::new(64 * 16, 8, 0);
        for pos in [bad, healthy] {
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(pos.chunk()));
        }
        regions.resolve(1);
        let stone = BlockState::parse("stone").unwrap();
        let diamond = BlockState::parse("diamond_block").unwrap();
        let bad_file =
            f.0.join("region")
                .join(RegionPos::from_chunk(bad.chunk()).file_name());
        fs::create_dir(bad_file.parent().unwrap()).unwrap();
        fs::write(&bad_file, b"preserve corrupt header").unwrap();
        for pos in [bad, healthy] {
            let id = regions.owner_of(SectionPos::of(pos.chunk())).unwrap();
            let chunks = &mut regions.get_mut(id).unwrap().chunks;
            assert!(chunks.load(pos.chunk(), 0, &world));
            assert_eq!(chunks.set_block(pos, stone), Some(BlockState::AIR));
        }

        // Both saves are in flight. The newer edit requires a second shutdown admission,
        // not merely letting already queued work finish after receiving the error.
        io.queue_saves(&mut regions, 2).unwrap();
        assert_eq!(io.pending.len(), 2);
        let id = regions.owner_of(SectionPos::of(healthy.chunk())).unwrap();
        assert_eq!(
            regions.get_mut(id).unwrap().chunks.set_block(healthy, diamond),
            Some(stone)
        );
        let error = io.finish(&mut regions, &world, 2).unwrap_err();
        assert!(error.to_string().contains("could not save chunk"));
        assert_eq!(fs::read(bad_file).unwrap(), b"preserve corrupt header");
        let mut disk = WorldDisk::open(&f.0).unwrap();
        let stored = disk
            .load_chunk(
                healthy.chunk(),
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(stored.chunk().block(0, healthy.y, 0), diamond);
    }

    #[test]
    fn emergency_terrain_drain_reports_admitted_error_without_new_snapshots() {
        use super::super::world_disk::WorldDisk;
        use morecore_data::BlockState;
        use morecore_world::anvil::RegionPos;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let bad = BlockPos::new(0, 8, 0);
        let healthy = BlockPos::new(64 * 16, 8, 0);
        for pos in [bad, healthy] {
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(pos.chunk()));
        }
        regions.resolve(1);
        let stone = BlockState::parse("stone").unwrap();
        let diamond = BlockState::parse("diamond_block").unwrap();
        let bad_file =
            f.0.join("region")
                .join(RegionPos::from_chunk(bad.chunk()).file_name());
        fs::create_dir(bad_file.parent().unwrap()).unwrap();
        fs::write(&bad_file, b"preserve corrupt header").unwrap();
        for pos in [bad, healthy] {
            let id = regions.owner_of(SectionPos::of(pos.chunk())).unwrap();
            let chunks = &mut regions.get_mut(id).unwrap().chunks;
            assert!(chunks.load(pos.chunk(), 0, &world));
            assert_eq!(chunks.set_block(pos, stone), Some(BlockState::AIR));
        }
        io.queue_saves(&mut regions, 2).unwrap();
        assert_eq!(io.pending.len(), 2);

        let id = regions.owner_of(SectionPos::of(healthy.chunk())).unwrap();
        let chunks = &mut regions.get_mut(id).unwrap().chunks;
        assert_eq!(chunks.set_block(healthy, diamond), Some(stone));
        let error = io.finish_admitted().unwrap_err().to_string();
        assert!(error.contains("admitted terrain write") && error.contains("was not confirmed"));
        assert_eq!(fs::read(bad_file).unwrap(), b"preserve corrupt header");
        assert_eq!(chunks.block(healthy), Some(diamond));
        let mut disk = WorldDisk::open(&f.0).unwrap();
        let stored = disk
            .load_chunk(
                healthy.chunk(),
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(stored.chunk().block(0, healthy.y, 0), stone);
    }

    #[cfg(unix)]
    #[test]
    fn emergency_terrain_drain_leaves_a_fenced_journal_unchanged() {
        use crate::game::chest_journal_file::{prepare_pending, read_pending};

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let root = f.0.canonicalize().unwrap();
        let prior = b"existing pending bytes";
        prepare_pending(&root, prior).unwrap();
        io.try_submit_chest_transfer(missing_chest_request())
            .map_err(|error| error.why)
            .unwrap();
        let error = io.finish_admitted().unwrap_err().to_string();
        assert!(error.contains("fenced chest state unreconciled"));
        assert_eq!(read_pending(&root).unwrap().as_deref(), Some(prior.as_slice()));
    }

    #[test]
    fn emergency_terrain_drain_reports_unreconciled_fence_without_creating_journal() {
        use crate::game::chest_journal_file::read_pending;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let root = f.0.canonicalize().unwrap();
        io.try_submit_chest_transfer(missing_chest_request())
            .map_err(|error| error.why)
            .unwrap();
        let error = io.finish_admitted().unwrap_err().to_string();
        assert!(error.contains("fenced chest state unreconciled"));
        assert!(read_pending(&root).unwrap().is_none());
    }

    #[test]
    fn shutdown_drains_but_refuses_to_ignore_an_unread_chest_reply() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        io.try_submit_chest_transfer(missing_chest_request())
            .map_err(|error| error.why)
            .unwrap();
        let error = io.finish(&mut regions, &world, 1).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("unreconciled chest transfer completion")
        );
    }

    #[test]
    fn work_summary_and_admitted_depth_count_portal_ticket_without_touching_disk() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        assert_eq!(io.admitted_depth(), (0, CAPACITY));
        assert_eq!(
            io.work_summary(),
            "chunk I/O outstanding 0/96 (load 0, portal 0, save 0, pregen 0)"
        );
        assert!(io.preload_portal(ChunkPos::new(0, 0), &world).unwrap());
        assert_eq!(io.admitted_depth(), (1, CAPACITY));
        assert_eq!(
            io.work_summary(),
            "chunk I/O outstanding 1/96 (load 0, portal 1, save 0, pregen 0)"
        );
    }

    #[test]
    fn read_admission_rotates_across_more_players_than_fit_in_one_tick() {
        let mut cursor = None;
        let mut served = Vec::new();
        let readers = |tick| {
            (1..=40)
                .rev()
                .map(|id| {
                    (
                        id,
                        (0..24).map(move |offset| ChunkPos::new(id as i32, tick * 24 + offset)),
                    )
                })
                .collect()
        };

        admit_read_rounds(readers(0), &mut cursor, READ_BUDGET, |pos| {
            served.push(pos.x);
            Ok(true)
        })
        .unwrap();
        assert_eq!(served, (1..=32).collect::<Vec<_>>());
        assert_eq!(cursor, Some(32));

        // Player 32 left while regions reordered. Resume at 33 even without a live cursor owner.
        let mut second: Vec<_> = readers(1);
        second.retain(|(id, _)| *id != 32);
        served.clear();
        admit_read_rounds(second, &mut cursor, READ_BUDGET, |pos| {
            served.push(pos.x);
            Ok(true)
        })
        .unwrap();
        assert_eq!(served, (33..=40).chain(1..=24).collect::<Vec<_>>());
        assert_eq!(cursor, Some(24));
    }

    #[test]
    fn read_ahead_can_admit_after_two_ticks_of_inflight_work_without_skipping_nearby_chunks() {
        let mut cursor = None;
        let mut loading: FxHashSet<_> = (0..2 * READ_BUDGET as i32).map(|x| ChunkPos::new(x, 0)).collect();
        let mut accepted = Vec::new();
        let view = (0..200).map(|x| ChunkPos::new(x, 0)).take(READ_AHEAD);
        admit_read_rounds(vec![(1, view)], &mut cursor, READ_BUDGET, |pos| {
            let new = loading.insert(pos);
            if new {
                accepted.push(pos.x);
            }
            Ok(new)
        })
        .unwrap();
        assert_eq!(
            accepted,
            (2 * READ_BUDGET as i32..READ_AHEAD as i32).collect::<Vec<_>>()
        );
        assert_eq!(loading.len(), READ_AHEAD);
    }

    #[test]
    fn read_admission_shares_overlapping_windows_then_recycles_unused_turns() {
        let mut cursor = None;
        let mut loading = FxHashSet::default();
        loading.insert(ChunkPos::new(1, 0));
        let mut accepted = Vec::new();
        let readers = [(3, vec![2, 4, 5, 6]), (1, vec![1]), (2, vec![1, 2, 3])]
            .into_iter()
            .map(|(id, cols)| (id, cols.into_iter().map(|x| ChunkPos::new(x, 0))))
            .collect();
        admit_read_rounds(readers, &mut cursor, 5, |pos| {
            let new = loading.insert(pos);
            if new {
                accepted.push(pos.x);
            }
            Ok(new)
        })
        .unwrap();
        // One already pending, two shared, five new loads, with the most demanding player
        // using surplus slots after the other two readers are exhausted.
        assert_eq!(accepted, [2, 4, 3, 5, 6]);
        assert_eq!(cursor, Some(3));
    }

    #[test]
    fn portal_loads_deduplicate_apply_to_current_owner_and_respect_shutdown() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let pos = ChunkPos::new(0, 0);
        assert!(io.preload_portal(pos, &world).unwrap());
        assert!(!io.preload_portal(pos, &world).unwrap());
        let region = regions.create();
        let section = SectionPos::of(pos);
        regions.get_mut(region).unwrap().sections.add_ref(section);
        regions.resolve(1);
        let completed = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, completed, false)
            .unwrap();
        let region = regions.owner_of(section).unwrap();
        let chunks = &regions.get(region).unwrap().chunks;
        assert!(chunks.is_loaded(pos));
        assert!(chunks.block(BlockPos::new(0, 3, 0)).is_some_and(|s| !s.is_air()));
        let skipped = ChunkPos::new(1, 0);
        assert!(io.preload_portal(skipped, &world).unwrap());
        io.finish(&mut regions, &world, 2).unwrap();
        assert!(!regions.get(region).unwrap().chunks.is_loaded(skipped));
    }

    #[test]
    fn departed_portal_read_never_installs_in_recycled_region_slot() {
        use super::super::world_disk::StoredChunk;
        use morecore_data::BlockState;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(0, 0);
        let section = SectionPos::of(target);
        let at = BlockPos::new(0, 8, 0);
        let stone = BlockState::default_of("stone").unwrap();
        {
            let mut disk = WorldDisk::open(&f.0).unwrap();
            let mut stored = StoredChunk::new(world.flat_generator().generate(target));
            assert_eq!(stored.edit_block(at, stone), Some(BlockState::AIR));
            disk.save_chunk(&mut stored).unwrap();
        }
        let path = f.0.join("region/r.0.0.mca");
        let before = fs::read(&path).unwrap();
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let original = regions.create();
        regions.get_mut(original).unwrap().sections.add_ref(section);
        regions.resolve(1);
        assert!(io.preload_portal(target, &world).unwrap());

        regions.get_mut(original).unwrap().sections.remove_ref(section);
        regions.resolve(2);
        let reused = regions.create();
        assert_eq!(reused, original);
        let unrelated = SectionPos::new(16, 0);
        regions.get_mut(reused).unwrap().sections.add_ref(unrelated);
        regions.resolve(3);
        assert_eq!(regions.owner_of(unrelated), Some(original));
        assert_eq!(regions.owner_of(section), None);
        let done = io.io.wait().unwrap();
        match &done.result {
            Ok(DiskReply::Chunk {
                pos,
                chunk: Some(stored),
            }) => {
                assert_eq!(*pos, target);
                assert_eq!(stored.chunk().block(0, at.y, 0), stone);
            }
            _ => panic!("missing actual saved portal preload"),
        }
        io.apply_result(&mut regions, &world, 3, done, false).unwrap();
        assert!(regions.get(original).unwrap().chunks.is_empty());
        assert_eq!(regions.owner_of(section), None);
        assert!(!io.loading.contains(&target));
        assert_eq!(io.portal_reads, 0);

        // No orphan reservation survives cancellation: a new claimant can
        // read the exact same saved chunk and receive one normal holder.
        let current = regions.create();
        assert_ne!(current, original);
        regions.get_mut(current).unwrap().sections.add_ref(section);
        regions.resolve(4);
        assert!(io.preload_portal(target, &world).unwrap());
        let done = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 5, done, false).unwrap();
        assert_eq!(regions.owner_of(section), Some(current));
        assert_eq!(regions.get(current).unwrap().chunks.block(at), Some(stone));
        assert!(regions.get(original).unwrap().chunks.is_empty());
        regions.check();
        io.finish(&mut regions, &world, 6).unwrap();
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn pregen_audit_counts_missing_without_writing_managed_terrain() {
        use super::super::world_disk::StoredChunk;
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let present = ChunkPos::new(0, 0);
        let mut disk = WorldDisk::open(&f.0).unwrap();
        disk.save_chunk(&mut StoredChunk::new(world.flat_generator().generate(present)))
            .unwrap();
        drop(disk);
        let path = f.0.join("region/r.0.0.mca");
        let before = std::fs::read(path).unwrap();
        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        io.pregen.start_audit(present, 1).unwrap();
        for tick in 1..=9 {
            io.queue_pregen(&mut regions, &world).unwrap();
            while io.pregen.pending() > 0 {
                let completed = io.io.wait().unwrap();
                io.apply_result(&mut regions, &world, tick, completed, false)
                    .unwrap();
            }
        }
        let status = io.pregen.status();
        assert!(
            status.contains("Pregen audit complete: missing 8, existing 1, pending 0, selected 9/9"),
            "{status}"
        );
        io.finish(&mut regions, &world, 10).unwrap();
        assert_eq!(std::fs::read(f.0.join("region/r.0.0.mca")).unwrap(), before);
        assert_eq!(std::fs::read_dir(f.0.join("region")).unwrap().count(), 1);
    }

    #[test]
    fn pregen_audit_ignores_resident_terrain_without_a_disk_revision() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, -1);
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let section = SectionPos::of(target);
        let region = regions.create();
        regions.get_mut(region).unwrap().sections.add_ref(section);
        regions.resolve(1);
        assert!(io.preload_portal(target, &world).unwrap());
        let completed = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, completed, false)
            .unwrap();
        let region = regions.owner_of(section).unwrap();
        let chunks = &regions.get(region).unwrap().chunks;
        assert!(chunks.is_loaded(target));
        assert!(
            chunks
                .block(BlockPos::new(-16, 3, -16))
                .is_some_and(|s| !s.is_air())
        );

        let path = f.0.join("region/r.-1.-1.mca");
        assert!(!path.exists());
        io.pregen.start_audit(target, 1).unwrap();
        for tick in 2..=10 {
            io.queue_pregen(&mut regions, &world).unwrap();
            while io.pregen.pending() > 0 {
                let completed = io.io.wait().unwrap();
                io.apply_result(&mut regions, &world, tick, completed, false)
                    .unwrap();
            }
        }
        let status = io.pregen.status();
        assert!(
            status.contains("Pregen audit complete: missing 9, existing 0, pending 0, selected 9/9"),
            "{status}"
        );
        assert!(!path.exists());
        assert!(regions.get(region).unwrap().chunks.is_loaded(target));
        io.finish(&mut regions, &world, 11).unwrap();
    }

    #[test]
    fn pregen_revisits_in_flight_player_read_after_its_section_loses_all_owners() {
        use super::super::world_disk::WorldDisk;
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, -1);
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);

        // A normal player read was already admitted; by the time the result arrives
        // all claims have gone away (no live owner can retain or save this chunk).
        let ticket = io
            .io
            .submit(DiskWork::LoadChunk {
                pos: target,
                dimension: world.dimension,
                default_biome: world.default_biome(),
            })
            .map_err(|error| error.why)
            .unwrap();
        io.pending.insert(ticket, Pending::Load(target));
        io.loading.insert(target);

        io.pregen.start(ChunkPos::new(0, 0), 1).unwrap();
        io.queue_pregen(&mut regions, &world).unwrap();
        assert_eq!(io.pregen.peek(), Some(target));
        assert_eq!(io.pregen.pending(), 0);

        let read = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, read, false).unwrap();
        assert!(regions.owner_of(SectionPos::of(target)).is_none());
        assert!(!io.loading.contains(&target));
        for tick in 2..12 {
            io.queue_pregen(&mut regions, &world).unwrap();
            while io.pregen.pending() != 0 {
                let outcome = io.io.wait().unwrap();
                io.apply_result(&mut regions, &world, tick, outcome, false)
                    .unwrap();
            }
            if io.pregen.peek().is_none() {
                break;
            }
        }
        assert!(
            io.pregen
                .status()
                .contains("Pregen complete: created 9, existing 0, skipped 0")
        );
        io.finish(&mut regions, &world, 12).unwrap();

        let mut disk = WorldDisk::open(&f.0).unwrap();
        for x in -1..=1 {
            for z in -1..=1 {
                let pos = ChunkPos::new(x, z);
                let stored = disk
                    .load_chunk(
                        pos,
                        world.dimension.min_y(),
                        world.dimension.height(),
                        world.default_biome(),
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(stored.chunk().pos(), pos);
            }
        }
    }

    #[test]
    fn pregen_write_precedes_ordinary_view_read_delivered_after_region_merge() {
        use crate::game::tracker;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, -1);
        let section = SectionPos::of(target);
        let mut io = PersistentChunks::start(&f.0, world.dimension, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        io.pregen.start(ChunkPos::new(0, 0), 1).unwrap();
        io.queue_pregen(&mut regions, &world).unwrap();
        let pregen_ticket = io
            .pending
            .iter()
            .find_map(|(&ticket, pending)| {
                matches!(pending, Pending::Pregen(pos) if *pos == target).then_some(ticket)
            })
            .expect("first pregen coordinate is admitted");

        let original = regions.create();
        let viewer = tracker::tests::player(1, [-15.5, 4.0, -15.5], 2);
        regions.get_mut(original).unwrap().add_player(viewer);
        regions.resolve(1);
        assert_eq!(regions.owner_of(section), Some(original));
        io.queue_player_reads(&regions, &world, world.default_biome(), 1)
            .unwrap();
        let read_ticket = io
            .pending
            .iter()
            .find_map(|(&ticket, pending)| {
                matches!(pending, Pending::Load(pos) if *pos == target).then_some(ticket)
            })
            .expect("normal viewer queues its own center first");

        // A larger neighboring region absorbs the viewer's claims while both
        // callbacks are still pending in the coordinator.
        let adjacent = regions.create();
        for x in -6..=-2 {
            regions
                .get_mut(adjacent)
                .unwrap()
                .sections
                .add_ref(SectionPos::new(x, -1));
        }
        regions.resolve(2);
        regions.check();
        assert_eq!(regions.owner_of(section), Some(adjacent));
        assert!(regions.get(original).is_none());
        assert_eq!(regions.get(adjacent).unwrap().player_index(1), Some(0));

        let mut saw_pregen = false;
        while !io.pending.is_empty() {
            let done = io.io.wait().unwrap();
            if done.ticket == pregen_ticket {
                assert!(matches!(&done.result, Ok(DiskReply::Pregen { created: true })));
                saw_pregen = true;
            }
            if done.ticket == read_ticket {
                assert!(saw_pregen, "worker publishes the pregen record before reading it");
                assert!(matches!(
                    &done.result,
                    Ok(DiskReply::Chunk { pos, chunk: Some(stored) }) if *pos == target && stored.chunk().pos() == target
                ));
            }
            assert!(!regions.get(adjacent).unwrap().chunks.is_loaded(target));
            let finished_read = done.ticket == read_ticket;
            io.apply_result(&mut regions, &world, 3, done, false).unwrap();
            if finished_read {
                break;
            }
        }
        assert!(saw_pregen && !io.pending.contains_key(&read_ticket));
        let region = regions.get_mut(adjacent).unwrap();
        assert!(region.chunks.is_loaded(target));
        // A pregen-only fallback would be a read-only air placeholder.
        assert!(region.chunks.can_edit_block(BlockPos::new(-16, 8, -16), false));
        assert!(
            region.chunks.prepare_pregen_save(target).is_none(),
            "read retained the disk revision"
        );
        io.finish(&mut regions, &world, 4).unwrap();
    }

    #[test]
    fn pregen_checkpoints_a_clean_holder_and_later_edits_follow_its_disk_revision() {
        use super::super::world_disk::WorldDisk;
        use morecore_data::BlockState;
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, -1);
        let point = BlockPos::new(-16, 8, -16);
        let stone = BlockState::default_of("stone").unwrap();
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let section = SectionPos::of(target);
        let region = regions.get_mut(id).unwrap();
        region.sections.add_ref(section);
        assert!(region.chunks.load(target, 0, &world));
        regions.resolve(1);
        let owner = regions.owner_of(section).unwrap();

        io.pregen.start(ChunkPos::new(0, 0), 1).unwrap();
        io.queue_pregen(&mut regions, &world).unwrap();
        assert!(
            io.pending
                .values()
                .any(|work| matches!(work, Pending::PregenSave(t) if t.pos == target))
        );
        assert_eq!(
            regions.get_mut(owner).unwrap().chunks.set_block(point, stone),
            Some(BlockState::AIR)
        );
        io.queue_saves(&mut regions, WRITE_BUDGET).unwrap();
        assert!(
            !io.pending
                .values()
                .any(|work| matches!(work, Pending::Save(t) if t.pos == target)),
            "A later edit cannot issue a competing write against the old baseline"
        );

        let completion = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 2, completion, false)
            .unwrap();
        assert_eq!(regions.get(owner).unwrap().chunks.block(point), Some(stone));
        io.finish(&mut regions, &world, 3).unwrap();
        let mut disk = WorldDisk::open(&f.0).unwrap();
        let reread = disk
            .load_chunk(
                target,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(reread.chunk().block(point.x & 15, point.y, point.z & 15), stone);
    }

    #[test]
    fn pregen_waits_for_first_durable_save_of_an_edited_loaded_chunk() {
        use super::super::world_disk::WorldDisk;
        use morecore_data::BlockState;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(-1, -1);
        let point = BlockPos::new(-16, 8, -16);
        let stone = BlockState::default_of("stone").unwrap();
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let section = SectionPos::of(target);
        let region = regions.get_mut(id).unwrap();
        region.sections.add_ref(section);
        assert!(region.chunks.load(target, 0, &world));
        assert_eq!(region.chunks.set_block(point, stone), Some(BlockState::AIR));
        regions.resolve(1);

        io.pregen.start(ChunkPos::new(0, 0), 1).unwrap();
        io.queue_pregen(&mut regions, &world).unwrap();
        assert_eq!(
            io.pregen.peek(),
            Some(target),
            "unsubmitted live save cannot authorize a skip"
        );
        assert!(io.pending.is_empty());

        io.queue_saves(&mut regions, WRITE_BUDGET).unwrap();
        assert_eq!(io.pending.len(), 1);
        io.queue_pregen(&mut regions, &world).unwrap();
        assert_eq!(
            io.pregen.peek(),
            Some(target),
            "unacknowledged live save cannot authorize a skip"
        );
        assert_eq!(io.pending.len(), 1);
        let completion = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 2, completion, false)
            .unwrap();

        io.queue_pregen(&mut regions, &world).unwrap();
        assert_ne!(io.pregen.peek(), Some(target));
        assert!(io.pregen.status().contains("skipped 1"));
        assert!(!io.pending.values().any(|work| matches!(work,
            Pending::Save(t) | Pending::PregenSave(t) if t.pos == target)));
        io.finish(&mut regions, &world, 3).unwrap();
        let mut disk = WorldDisk::open(&f.0).unwrap();
        let saved = disk
            .load_chunk(
                target,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(saved.chunk().block(point.x & 15, point.y, point.z & 15), stone);
    }

    #[test]
    fn native_fixture_view_waits_for_durable_record_and_queues_reloaded_chunk() {
        use crate::{
            config::{ServerConfig, core::CoreFile, properties::Properties},
            game::{Shared, tracker, world_disk::StoredChunk},
            net::outbound::{ConnState, Outbound, PlayerConn},
            offline_nether_batch::stage_selected_nether_stages_preview,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_types::ProtocolVersion;
        use std::{path::Path, sync::Arc};
        use tokio::sync::mpsc;

        // A private fixture intercepts exactly one ordinary view read. No
        // live-world configuration points at this single-slot generator.
        let root = std::env::temp_dir().join(format!(
            "morecore-native-missing-view-{:032x}",
            rand::random::<u128>()
        ));
        fs::create_dir(&root).unwrap();
        let f = Fixture(root);
        let dim = Dimension::Nether;
        let world = WorldInfo::flat(dim, Default::default());
        let target = ChunkPos::new(-1, -16);
        let section = SectionPos::of(target);
        let magma = morecore_data::BlockState::default_of("magma_block").unwrap();
        let mut props = Properties::default();
        props.fill_defaults();
        let mut config = ServerConfig::from_parts(Path::new("."), &props, &CoreFile::default()).unwrap();
        // Keep unloaded columns out of the region's delivery loop until the
        // regular persistent load completion has installed a holder.
        config.persistent_world = true;
        let ctx = Shared {
            config: &config,
            world: &world,
            tick: 2,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let mut regions = Regionizer::<Region>::new(false);
        let owner = regions.create();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let version = ProtocolVersion::V1_21_11;
        let mut viewer = tracker::tests::player(1, [-11.5, 39.0, -244.5], 1);
        viewer.conn = PlayerConn::new(tx, Arc::new(ConnState::new()), version, 1 << 20);
        regions.get_mut(owner).unwrap().add_player(viewer);
        regions.resolve(1);
        let owner = regions.owner_of(section).unwrap();

        let mut disk = PersistentChunks::start(&f.0, dim, true).unwrap();
        disk.queue_player_reads(&regions, &world, world.default_biome(), 1)
            .unwrap();
        let missing = disk.io.wait().unwrap();
        let first = *disk.pending.keys().next().unwrap();
        assert_eq!(disk.pending.len(), 1);
        let same_target_missing = |completion: &Completion| {
            completion.ticket == first
                && matches!(&completion.result, Ok(DiskReply::Chunk { pos, chunk: None }) if *pos == target)
        };
        assert!(!same_target_missing(&Completion {
            ticket: first.wrapping_add(1),
            result: Ok(DiskReply::Chunk {
                pos: target,
                chunk: None
            }),
        }));
        assert!(!same_target_missing(&Completion {
            ticket: first,
            result: Ok(DiskReply::Chunk {
                pos: ChunkPos::new(0, -16),
                chunk: None
            }),
        }));
        assert!(!same_target_missing(&Completion {
            ticket: first,
            result: Ok(DiskReply::Chunk {
                pos: target,
                chunk: Some(Box::new(StoredChunk::new(
                    world.flat_generator().generate(target)
                ))),
            }),
        }));
        assert!(same_target_missing(&missing));
        assert!(matches!(disk.pending.remove(&first), Some(Pending::Load(pos)) if pos == target));
        assert!(disk.loading.remove(&target));
        // Permit no normal fallback/placeholder publication for the intercepted
        // test request. The real region send loop must still wait.
        let region = regions.get_mut(owner).unwrap();
        region.tick(&ctx, 2, None, None);
        assert!(region.players[0].view.has_pending());
        assert!(!region.chunks.is_loaded(target));
        while let Ok(message) = rx.try_recv() {
            assert!(!matches!(message, Outbound::Chunk(_)));
        }

        let generated = stage_selected_nether_stages_preview(0, target, 2).unwrap().center;
        let ticket = disk
            .io
            .submit(DiskWork::SaveChunk(Box::new(StoredChunk::new(generated))))
            .map_err(|error| error.why)
            .unwrap();
        let saved = disk.io.wait().unwrap();
        assert_eq!(saved.ticket, ticket);
        assert!(matches!(
            saved.result,
            Ok(DiskReply::ChunkSaved(snapshot))
                if snapshot.has_disk_revision() && snapshot.chunk().pos() == target && snapshot.chunk().dimension() == dim
        ));
        assert!(!regions.get_mut(owner).unwrap().chunks.is_loaded(target));
        disk.finish(&mut regions, &world, ctx.tick).unwrap();

        // Do not install the generator's memory snapshot: reopen the real disk
        // and route the still-pending player view through the ordinary read path.
        let mut restarted = PersistentChunks::start(&f.0, dim, true).unwrap();
        restarted
            .queue_player_reads(&regions, &world, world.default_biome(), 1)
            .unwrap();
        let loaded = restarted.io.wait().unwrap();
        assert!(matches!(
            &loaded.result,
            Ok(DiskReply::Chunk { pos, chunk: Some(saved) }) if *pos == target && saved.has_disk_revision()
        ));
        restarted
            .apply_result(&mut regions, &world, ctx.tick, loaded, false)
            .unwrap();

        let region = regions.get_mut(owner).unwrap();
        region.tick(&ctx, 2, None, None);
        assert!(region.players[0].view.sent.contains(&target));
        let mut chunks = 0;
        while let Ok(message) = rx.try_recv() {
            if let Outbound::Chunk(frame) = message {
                assert_eq!(frame.chunk().pos(), target);
                assert_eq!(frame.chunk().block(-11, 38, -245), magma);
                assert!(!frame.frames(version, ctx.encoder).is_empty());
                chunks += 1;
            }
        }
        assert_eq!(chunks, 1);
        restarted.finish(&mut regions, &world, ctx.tick).unwrap();
    }

    #[test]
    fn pregen_only_serves_absent_chunks_as_readonly_air_and_saves_real_edits() {
        managed_holder_fixture(false);
    }

    #[test]
    fn managed_holder_pin_follows_real_region_ownership_and_releases_last_claim() {
        managed_holder_fixture(true);
    }

    #[test]
    fn managed_forced_saved_read_only_pins_live_claim_after_durable_ack() {
        use super::super::{
            level_io::{ForcedChunksRequest, LevelIo},
            persistent_level::PersistentLevel,
            world_disk::StoredChunk,
        };
        use morecore_data::BlockState;
        use morecore_types::GameMode;

        let fixture = Fixture::new();
        fs::create_dir(&fixture.0).unwrap();
        let open = || {
            PersistentLevel::open(&fixture.0, &Default::default(), "Saved claim", GameMode::Survival).unwrap()
        };
        let level = open();
        let metadata = level.metadata();
        let path = level.world_root().join("region/r.0.0.mca");
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(0, 0);
        let section = SectionPos::of(target);
        let marker = BlockPos::new(0, 8, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let mut disk = level.open_terrain_disk().unwrap();
        let mut chunk = StoredChunk::new(world.flat_generator().generate(target));
        assert_eq!(chunk.edit_block(marker, stone), Some(BlockState::AIR));
        disk.save_chunk(&mut chunk).unwrap();
        let before = fs::read(&path).unwrap();

        let mut terrain = PersistentChunks::start_disk(disk, false).unwrap();
        let mut writer = LevelIo::start(level).unwrap();
        let replace = |writer: &mut LevelIo, positions: Vec<_>| {
            let ticket = writer
                .try_forced_chunks(ForcedChunksRequest::Replace(positions.clone()))
                .unwrap()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(confirmed) = writer.take_forced_chunks(ticket).unwrap() {
                    assert_eq!(confirmed, positions);
                    return confirmed;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        let mut regions = Regionizer::<Region>::new(false);
        let owner = regions.create();
        // An unrelated section user remains after this particular claim is
        // retired, so looking up any current owner is not enough to install.
        regions.get_mut(owner).unwrap().sections.add_ref(section);
        regions.resolve(1);
        assert!(regions.get(owner).unwrap().chunks.is_empty());

        let confirmed = replace(&mut writer, vec![target]);
        let retired = terrain
            .queue_owned_saved_read(&mut regions, &world, confirmed[0], 1)
            .unwrap()
            .unwrap();
        assert_eq!(terrain.admitted_depth().0, 1);
        assert!(replace(&mut writer, vec![]).is_empty());
        assert!(terrain.retire_owned_saved_read(&mut regions, retired).unwrap());
        assert!(!terrain.retire_owned_saved_read(&mut regions, retired).unwrap());

        let poll = |terrain: &mut PersistentChunks, regions: &mut Regionizer<Region>, tick| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while terrain.admitted_depth().0 != 0 {
                terrain.poll_completions(regions, &world, tick).unwrap();
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            regions.resolve(tick);
        };
        poll(&mut terrain, &mut regions, 2);
        assert!(terrain.take_owned_saved_pin(retired).is_none());
        assert!(regions.get(owner).unwrap().chunks.is_empty());
        regions.get_mut(owner).unwrap().sections.remove_ref(section);
        regions.resolve(3);
        assert!(regions.owner_of(section).is_none());

        // The same disk lane now admits a fresh claim with no pre-existing
        // holder or section owner. A stale cancellation cannot consume it.
        let confirmed = replace(&mut writer, vec![target]);
        let active = terrain
            .queue_owned_saved_read(&mut regions, &world, confirmed[0], 4)
            .unwrap()
            .unwrap();
        assert_ne!(retired, active);
        assert!(!terrain.retire_owned_saved_read(&mut regions, retired).unwrap());
        poll(&mut terrain, &mut regions, 5);
        assert!(terrain.take_owned_saved_pin(retired).is_none());
        let pin = terrain.take_owned_saved_pin(active).unwrap();
        assert!(terrain.take_owned_saved_pin(active).is_none());
        let current = regions.owner_of(section).unwrap();
        let region = regions.get_mut(current).unwrap();
        assert!(region.chunks.is_writable(target));
        assert_eq!(region.chunks.viewer_count(target), 0);
        assert_eq!(region.chunks.block(marker), Some(stone));
        assert!(replace(&mut writer, vec![]).is_empty());
        region.chunks.release_simulation(pin).unwrap();
        assert_eq!(region.chunks.unload_unused(1000), vec![target]);
        region.sections.remove_ref(section);
        regions.resolve(1001);

        // A missing disk record must not become flat generated terrain
        // even though the storage/world profile is non-pregen.
        let absent = ChunkPos::new(1, 0);
        let confirmed = replace(&mut writer, vec![absent]);
        let missing = terrain
            .queue_owned_saved_read(&mut regions, &world, confirmed[0], 1002)
            .unwrap()
            .unwrap();
        poll(&mut terrain, &mut regions, 1003);
        assert!(terrain.take_owned_saved_pin(missing).is_none());
        assert!(replace(&mut writer, vec![]).is_empty());
        regions.check();
        assert_eq!(regions.owner_of(section), None);
        let confirmed = replace(&mut writer, vec![target]);
        let closing = terrain
            .queue_owned_saved_read(&mut regions, &world, confirmed[0], 1004)
            .unwrap()
            .unwrap();
        assert_ne!(closing, missing);
        terrain.finish(&mut regions, &world, 1005).unwrap();
        regions.resolve(1005);
        assert!(regions.owner_of(section).is_none());
        assert!(replace(&mut writer, vec![]).is_empty());
        writer.finish(metadata).unwrap();
        assert!(open().forced_chunks().unwrap().is_empty());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn owned_saved_read_and_arriving_player_share_one_holder() {
        use super::super::{
            Shared,
            level_io::{ForcedChunksRequest, LevelIo},
            persistent_level::PersistentLevel,
            tracker,
            world_disk::StoredChunk,
        };
        use crate::{
            config::{ServerConfig, core::CoreFile, properties::Properties},
            net::outbound::{ConnState, Outbound, PlayerConn},
        };
        use morecore_data::BlockState;
        use morecore_protocol::frame::FrameEncoder;
        use morecore_types::GameMode;
        use std::sync::Arc;

        let fixture = Fixture::new();
        fs::create_dir(&fixture.0).unwrap();
        let open = || {
            PersistentLevel::open(
                &fixture.0,
                &Default::default(),
                "Shared saved holder",
                GameMode::Survival,
            )
            .unwrap()
        };
        let level = open();
        let meta = level.metadata();
        let mut disk = level.open_terrain_disk().unwrap();
        let world = WorldInfo::flat_overworld(Default::default());
        let target = ChunkPos::new(0, 0);
        let section = SectionPos::of(target);
        let point = BlockPos::new(0, 8, 0);
        let stone = BlockState::default_of("stone").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let mut stored = StoredChunk::new(world.flat_generator().generate(target));
        assert_eq!(stored.edit_block(point, stone), Some(BlockState::AIR));
        disk.save_chunk(&mut stored).unwrap();

        // The ordinary side's one neighboring miss is allowed to become a
        // read-only air placeholder, but cannot create or save terrain.
        let mut chunks = PersistentChunks::start_disk(disk, true).unwrap();
        let mut writer = LevelIo::start(level).unwrap();
        let replace = |writer: &mut LevelIo, positions: Vec<_>| {
            let ticket = writer
                .try_forced_chunks(ForcedChunksRequest::Replace(positions.clone()))
                .unwrap()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(confirmed) = writer.take_forced_chunks(ticket).unwrap() {
                    assert_eq!(confirmed, positions);
                    return confirmed;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        };
        let confirmed = replace(&mut writer, vec![target]);
        let mut regions = Regionizer::<Region>::new(false);
        let forced = chunks
            .queue_owned_saved_read(&mut regions, &world, confirmed[0], 1)
            .unwrap()
            .unwrap();

        let owner = regions.owner_of(section).unwrap();
        let mut player = tracker::tests::player(1, [0.5, 9.0, 0.5], 2);
        let (tx, mut output) = tokio::sync::mpsc::unbounded_channel();
        player.conn = PlayerConn::new(tx, Arc::new(ConnState::new()), player.version, 1 << 20);
        assert_eq!(player.view.next_pending(1).next(), Some(target));
        regions.get_mut(owner).unwrap().add_player(player);
        regions.resolve(2);
        chunks
            .queue_player_reads(&regions, &world, world.default_biome(), 1)
            .unwrap();
        assert_eq!(chunks.admitted_depth().0, 2);
        assert!(
            matches!(chunks.pending.get(&forced), Some(Pending::OwnedSavedLoad { pos, claimed: true }) if *pos == target)
        );
        let ordinary = chunks
            .pending
            .iter()
            .find_map(|(&ticket, request)| match request {
                Pending::Load(pos) => Some((ticket, *pos)),
                _ => None,
            })
            .unwrap();
        assert_ne!(ordinary.1, target);
        assert!(chunks.loading.contains(&target));

        let first = chunks.io.wait().unwrap();
        assert_eq!(first.ticket, forced);
        chunks
            .apply_result(&mut regions, &world, 3, first, false)
            .unwrap();
        let pin = chunks.take_owned_saved_pin(forced).unwrap();
        let current = regions.owner_of(section).unwrap();
        let mut props = Properties::default();
        props.fill_defaults();
        let mut config = ServerConfig::from_parts(&fixture.0, &props, &CoreFile::default()).unwrap();
        config.persistent_world = true;
        config.pregen_only = true;
        let ctx = Shared {
            config: &config,
            world: &world,
            tick: 3,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let region = regions.get_mut(current).unwrap();
        assert_eq!(region.chunks.len(), 1);
        assert_eq!(region.chunks.block(point), Some(stone));
        region.tick(&ctx, 2, None, None);
        assert!(region.players[0].view.sent.contains(&target));
        assert_eq!(region.chunks.viewer_count(target), 1);
        let frames = region.chunks.frames(target).unwrap();
        let mut maps = vec![];
        while let Ok(message) = output.try_recv() {
            if let Outbound::Chunk(chunk) = message {
                maps.push(chunk);
            }
        }
        assert_eq!(maps.len(), 1);
        assert!(Arc::ptr_eq(&maps[0], &frames));
        assert_eq!(region.chunks.set_block(point, dirt), Some(stone));

        let second = chunks.io.wait().unwrap();
        assert_eq!(second.ticket, ordinary.0);
        chunks
            .apply_result(&mut regions, &world, 4, second, false)
            .unwrap();
        let region = regions.get_mut(current).unwrap();
        assert_eq!(region.chunks.len(), 2);
        assert!(!region.chunks.is_writable(ordinary.1));
        assert_eq!(region.chunks.block(point), Some(dirt));
        assert!(replace(&mut writer, vec![]).is_empty());
        region.chunks.release_simulation(pin).unwrap();
        assert_eq!(region.chunks.viewer_count(target), 1);

        chunks.finish(&mut regions, &world, 5).unwrap();
        writer.finish(meta).unwrap();
        let level = open();
        assert!(level.forced_chunks().unwrap().is_empty());
        let mut disk = level.open_terrain_disk().unwrap();
        let load = |disk: &mut WorldDisk, pos| {
            disk.load_chunk(
                pos,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
        };
        assert_eq!(
            load(&mut disk, target).unwrap().chunk().block(0, point.y, 0),
            dirt
        );
        assert!(load(&mut disk, ordinary.1).is_none());
    }

    fn managed_holder_fixture(check_residency: bool) {
        use super::super::{
            level_io::{ForcedChunksRequest, LevelIo},
            persistent_level::PersistentLevel,
            world_disk::{StoredChunk, WorldDisk},
        };
        use morecore_data::BlockState;
        use morecore_types::GameMode;
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let present = ChunkPos::new(0, 0);
        let absent = ChunkPos::new(1, 0);
        let open_level = || {
            PersistentLevel::open(&f.0, &Default::default(), "Managed holder", GameMode::Survival).unwrap()
        };
        if check_residency {
            fs::create_dir(&f.0).unwrap();
        }
        let level = check_residency.then(open_level);
        let mut disk = match &level {
            Some(level) => level.open_terrain_disk().unwrap(),
            None => WorldDisk::open(&f.0).unwrap(),
        };
        disk.save_chunk(&mut StoredChunk::new(world.flat_generator().generate(present)))
            .unwrap();

        let mut io = PersistentChunks::start_disk(disk, true).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let region = regions.create();
        let section = SectionPos::of(present);
        regions.get_mut(region).unwrap().sections.add_ref(section);
        regions.resolve(1);
        for pos in [present, absent] {
            let ticket = io
                .io
                .submit(DiskWork::LoadChunk {
                    pos,
                    dimension: world.dimension,
                    default_biome: world.default_biome(),
                })
                .map_err(|e| e.why)
                .unwrap();
            io.loading.insert(pos);
            io.pending.insert(ticket, Pending::Load(pos));
            let completed = io.io.wait().unwrap();
            io.apply_result(&mut regions, &world, 1, completed, false)
                .unwrap();
        }
        let region = regions.owner_of(section).unwrap();
        let chunks = &mut regions.get_mut(region).unwrap().chunks;
        assert!(chunks.is_writable(present));
        assert!(chunks.is_loaded(absent));
        assert!(!chunks.is_writable(absent));
        assert!(chunks.frames(absent).is_some());
        assert!(chunks.light_snapshot(absent).is_none());
        if check_residency {
            use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
            use crate::game::Shared;
            use morecore_protocol::frame::FrameEncoder;

            // The real workers share the admitted level's root. Both terrain
            // reads are complete; from here only the registry changes on disk.
            let level = level.unwrap();
            let path = level.world_root().join("region/r.0.0.mca");
            let metadata = level.metadata();
            let mut writer = LevelIo::start(level).unwrap();
            let acknowledge = |writer: &mut LevelIo, ticket| {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                loop {
                    if let Some(positions) = writer.take_forced_chunks(ticket).unwrap() {
                        return positions;
                    }
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::yield_now();
                }
            };
            let before = fs::read(&path).unwrap();
            assert!(chunks.pin_simulation(absent).is_none());
            assert!(chunks.is_writable(present));
            let add = writer
                .try_forced_chunks(ForcedChunksRequest::Replace(vec![present]))
                .unwrap()
                .unwrap();
            let positions = acknowledge(&mut writer, add);
            assert_eq!(positions, [present]);
            let pin = chunks.pin_simulation(positions[0]).unwrap();
            assert!(writer.take_forced_chunks(add).unwrap().is_none());
            assert_eq!(chunks.viewer_count(present), 0);
            let original = region;
            regions.get_mut(original).unwrap().sections.remove_ref(section);
            let west = SectionPos::new(-2, 0);
            let bridge = SectionPos::new(-1, 0);
            let anchor = regions.create();
            for section in [west, bridge] {
                regions.get_mut(anchor).unwrap().sections.add_ref(section);
            }
            regions.resolve(2);
            assert_eq!(
                regions.owner_of(section),
                Some(anchor),
                "holder merged with anchor"
            );
            assert!(regions.get(original).is_none());
            let recycled = regions.create();
            assert_eq!(recycled, original);
            let unrelated = SectionPos::new(20, 0);
            regions.get_mut(recycled).unwrap().sections.add_ref(unrelated);
            regions.get_mut(anchor).unwrap().sections.remove_ref(bridge);
            regions.resolve(3);
            regions.check();
            let current = regions.owner_of(section).unwrap();
            assert_ne!(current, anchor);
            assert_ne!(current, recycled);
            let pin = regions
                .get_mut(recycled)
                .unwrap()
                .chunks
                .release_simulation(pin)
                .unwrap_err();
            let pin = regions
                .get_mut(anchor)
                .unwrap()
                .chunks
                .release_simulation(pin)
                .unwrap_err();

            let mut props = Properties::default();
            props.fill_defaults();
            let mut config = ServerConfig::from_parts(&f.0, &props, &CoreFile::default()).unwrap();
            config.persistent_world = true;
            config.pregen_only = true;
            let tick_owner = |regions: &mut Regionizer<Region>, tick| {
                let owner = regions.owner_of(section).unwrap();
                let ctx = Shared {
                    config: &config,
                    world: &world,
                    tick,
                    encoder: FrameEncoder::new(None, 4),
                    has_ops: false,
                    ground_drop_id: None,
                };
                regions.get_mut(owner).unwrap().tick(&ctx, 2, None, None);
                regions.resolve(tick);
                regions.check();
            };
            tick_owner(&mut regions, 800);
            assert_eq!(regions.owner_of(section), Some(current));
            let holder = &mut regions.get_mut(current).unwrap().chunks;
            assert!(holder.is_writable(present));
            assert!(
                !holder.is_loaded(absent),
                "unpinned placeholder unloads at the same tick"
            );
            let remove = writer
                .try_forced_chunks(ForcedChunksRequest::Replace(vec![]))
                .unwrap()
                .unwrap();
            // Submission is not publication to the residency consumer. Even
            // if the worker has already finished, no ack is consumed yet.
            tick_owner(&mut regions, 1000);
            assert_eq!(regions.owner_of(section), Some(current));
            assert!(regions.get(current).unwrap().chunks.is_writable(present));
            assert!(acknowledge(&mut writer, remove).is_empty());
            regions
                .get_mut(current)
                .unwrap()
                .chunks
                .release_simulation(pin)
                .unwrap();
            assert!(writer.take_forced_chunks(remove).unwrap().is_none());
            tick_owner(&mut regions, 1200);
            assert!(
                regions.owner_of(section).is_none(),
                "last holder drops its ordinary section ref"
            );
            assert!(regions.get(current).is_none());
            assert_eq!(regions.owner_of(west), Some(anchor));
            assert_eq!(regions.owner_of(unrelated), Some(recycled));
            io.finish(&mut regions, &world, 1201).unwrap();
            writer.finish(metadata).unwrap();
            assert!(open_level().forced_chunks().unwrap().is_empty());
            assert_eq!(fs::read(path).unwrap(), before);
            return;
        }
        let real_pos = BlockPos::new(0, 5, 0);
        let void_pos = BlockPos::new(16, 5, 0);
        let stone = BlockState::parse("stone").unwrap();
        assert_eq!(chunks.set_block(real_pos, stone), Some(BlockState::AIR));
        assert_eq!(chunks.set_block(void_pos, stone), None);
        assert_eq!(chunks.block(void_pos), Some(BlockState::AIR));
        io.finish(&mut regions, &world, 2).unwrap();

        let mut disk = WorldDisk::open(&f.0).unwrap();
        let mut load = |p| {
            disk.load_chunk(
                p,
                world.dimension.min_y(),
                world.dimension.height(),
                world.default_biome(),
            )
            .unwrap()
        };
        assert_eq!(load(present).unwrap().chunk().block(0, 5, 0), stone);
        assert!(load(absent).is_none());
    }

    #[test]
    fn managed_view_at_playable_edge_serves_beyond_border_as_read_only_air() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let inside = ChunkPos::new(1_874_999, 0);
        let outside = ChunkPos::new(1_875_000, 0);
        for pos in [inside, outside] {
            regions.get_mut(id).unwrap().sections.add_ref(SectionPos::of(pos));
        }
        regions.resolve(1);
        for pos in [inside, outside] {
            let ticket = io
                .io
                .submit(DiskWork::LoadChunk {
                    pos,
                    dimension: world.dimension,
                    default_biome: world.default_biome(),
                })
                .map_err(|e| e.why)
                .unwrap();
            io.loading.insert(pos);
            io.pending.insert(ticket, Pending::Load(pos));
            let done = io.io.wait().unwrap();
            io.apply_result(&mut regions, &world, 1, done, false).unwrap();
        }
        let owner = regions.owner_of(SectionPos::of(inside)).unwrap();
        assert!(regions.get_mut(owner).unwrap().chunks.is_writable(inside));
        let owner = regions.owner_of(SectionPos::of(outside)).unwrap();
        let chunks = &mut regions.get_mut(owner).unwrap().chunks;
        assert!(chunks.is_loaded(outside));
        assert!(chunks.frames(outside).is_some());
        assert!(!chunks.is_writable(outside));
        assert!(chunks.light_snapshot(outside).is_none());
        assert!(!f.0.join("region").exists());
    }

    #[test]
    fn portal_load_retries_after_not_before_backoff_and_reads_restored_chunk() {
        use super::super::world_disk::{StoredChunk, WorldDisk};
        use morecore_data::BlockState;

        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let pos = ChunkPos::new(0, 0);
        let section = SectionPos::of(pos);
        let id = regions.create();
        regions.get_mut(id).unwrap().sections.add_ref(section);
        regions.resolve(1);
        let dir = f.0.join("region");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("r.0.0.mca");
        fs::write(&path, b"incomplete fixture").unwrap();
        assert!(io.preload_portal(pos, &world).unwrap());
        let complete = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, complete, false).unwrap();
        assert!(io.portal_load_failed(pos));
        assert_eq!(fs::read(&path).unwrap(), b"incomplete fixture");
        assert!(!io.preload_portal(pos, &world).unwrap());

        // Restore the fixture while no disk work is queued. A failed speculative read
        // does not mutate the file or fall back to generated terrain.
        assert!(io.is_drained());
        fs::remove_file(&path).unwrap();
        let diamond = BlockState::parse("diamond_block").unwrap();
        let mut restored = world.flat_generator().generate(pos);
        restored.set_block(0, 8, 0, diamond);
        WorldDisk::open(&f.0)
            .unwrap()
            .save_chunk(&mut StoredChunk::new(restored))
            .unwrap();
        assert!(!io.preload_portal(pos, &world).unwrap());

        // Exercise the real inclusive retry deadline without sleeping for 30 seconds.
        io.failed_portal_loads.front_mut().unwrap().1 = Instant::now();
        assert!(!io.portal_load_failed(pos));
        assert!(io.preload_portal(pos, &world).unwrap());
        let complete = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 2, complete, false).unwrap();
        let id = regions.owner_of(section).unwrap();
        assert_eq!(
            regions.get(id).unwrap().chunks.block(BlockPos::new(0, 8, 0)),
            Some(diamond)
        );
        assert!(!io.portal_load_failed(pos));
        io.finish(&mut regions, &world, 3).unwrap();
    }

    #[test]
    fn corrupt_speculative_read_refuses_retry_without_masking_normal_error() {
        let f = Fixture::new();
        let world = WorldInfo::flat_overworld(Default::default());
        let mut io = PersistentChunks::start(&f.0, world.dimension, false).unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let pos = ChunkPos::new(0, 0);
        let dir = f.0.join("region");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("r.0.0.mca");
        fs::write(&path, b"broken header").unwrap();

        assert!(io.preload_portal(pos, &world).unwrap());
        let completed = io.io.wait().unwrap();
        io.apply_result(&mut regions, &world, 1, completed, false)
            .unwrap();
        assert!(io.portal_load_failed(pos));
        assert!(!io.preload_portal(pos, &world).unwrap());
        assert!(io.loading.is_empty());
        assert_eq!(io.portal_reads, 0);

        let ticket = io
            .io
            .submit(DiskWork::LoadChunk {
                pos,
                dimension: world.dimension,
                default_biome: world.default_biome(),
            })
            .map_err(|e| e.why)
            .unwrap();
        io.pending.insert(ticket, Pending::Load(pos));
        io.loading.insert(pos);
        let completed = io.io.wait().unwrap();
        assert!(
            io.apply_result(&mut regions, &world, 2, completed, false)
                .is_err()
        );
        assert_eq!(fs::read(path).unwrap(), b"broken header");
    }
}
