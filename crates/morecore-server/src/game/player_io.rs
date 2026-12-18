//! Single-writer player record lifecycle. The coordinator admits a login only after any older
//! save for its UUID completes. Network session IDs are separate from UUIDs: cancellation of an
//! old connection never cancels a newer connection with the same profile.

#[cfg(test)]
use std::path::Path;
use std::{collections::VecDeque, io};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    JoinRequest, PlayerId,
    playerdata::PlayerData,
    storage_io::{Completion, DiskReply, DiskWork, StorageIo, SubmitFailure, Ticket},
    world_disk::WorldDiskError,
};

const CAPACITY: usize = 96;
const BUDGET: usize = 24;
const MAX_WAITING: usize = 96;

enum Pending {
    Load(Box<JoinRequest>),
    Save(u128),
}

impl Pending {
    /// Ticket delivery and account identity are both required before releasing reservations.
    fn matches_completion(&self, result: &Result<DiskReply, super::storage_io::DiskFailure>) -> bool {
        match (self, result) {
            (Self::Load(request), Ok(DiskReply::PlayerLoaded { uuid, player })) => {
                request.profile.uuid == *uuid && player.as_ref().is_none_or(|data| data.uuid() == *uuid)
            }
            (Self::Load(request), Err(fail)) => {
                matches!(&fail.work, DiskWork::LoadPlayer(uuid) if request.profile.uuid == *uuid)
            }
            (Self::Save(expected), Ok(DiskReply::PlayerSaved { uuid })) => expected == uuid,
            (Self::Save(expected), Err(fail)) => {
                matches!(&fail.work, DiskWork::SavePlayer(data) if *expected == data.uuid())
            }
            _ => false,
        }
    }
}

pub(super) struct LoginReady {
    #[cfg(test)]
    pub(super) worker_ticket: Ticket,
    pub request: Box<JoinRequest>,
    pub result: Result<Option<Box<PlayerData>>, WorldDiskError>,
}

pub(super) struct PlayerIo {
    io: StorageIo,
    pending: FxHashMap<Ticket, Pending>,
    waiting: VecDeque<Box<JoinRequest>>,
    writes: VecDeque<Box<PlayerData>>,
    joining: FxHashSet<u128>,
    saving: FxHashSet<u128>,
    // Final logout snapshot, replacing any older queued/in-flight checkpoint once it completes.
    final_saves: FxHashMap<u128, Box<PlayerData>>,
}

impl PlayerIo {
    #[cfg(test)]
    pub fn start(root: &Path) -> io::Result<Self> {
        Ok(Self::with_storage(StorageIo::start(root.to_owned(), CAPACITY)?))
    }

    pub(super) fn start_disk(disk: super::world_disk::WorldDisk) -> io::Result<Self> {
        Ok(Self::with_storage(StorageIo::start_disk(disk, CAPACITY)?))
    }

    fn with_storage(io: StorageIo) -> Self {
        Self {
            io,
            pending: FxHashMap::default(),
            waiting: VecDeque::new(),
            writes: VecDeque::new(),
            joining: FxHashSet::default(),
            saving: FxHashSet::default(),
            final_saves: FxHashMap::default(),
        }
    }

    pub fn may_queue(&self, uuid: u128) -> bool {
        !self.joining.contains(&uuid) && self.joining.len() + self.saving.len() < MAX_WAITING
    }

    #[cfg(test)]
    pub(super) fn fixture_pending_login_ticket(&self, id: PlayerId) -> Option<Ticket> {
        self.pending.iter().find_map(|(&ticket, pending)| match pending {
            Pending::Load(req) if req.id == id => Some(ticket),
            _ => None,
        })
    }

    pub fn queue_join(&mut self, req: Box<JoinRequest>) {
        assert!(self.joining.insert(req.profile.uuid));
        self.waiting.push_back(req);
    }

    pub fn cancel_join(&mut self, id: PlayerId) {
        if let Some(i) = self.waiting.iter().position(|req| req.id == id) {
            let req = self.waiting.remove(i).expect("waiting index valid");
            self.joining.remove(&req.profile.uuid);
        }
        // In-flight reads are consumed normally. The connection is already closed and cannot join.
    }

    pub fn can_checkpoint(&self, uuid: u128) -> bool {
        self.saving.len() < CAPACITY / 2 && !self.saving.contains(&uuid)
    }

    /// Read-only proof scoped to the current player coordinator. Joining covers
    /// waiting requests and in-flight loads; saving covers queued and in-flight
    /// writes including a superseding final logout snapshot.
    #[allow(dead_code)] // Consumed by the future guarded runtime transfer coordinator.
    pub(super) fn participant_is_drained(&self, uuid: u128) -> bool {
        !self.joining.contains(&uuid) && !self.saving.contains(&uuid) && !self.final_saves.contains_key(&uuid)
    }

    /// Includes queued snapshots, in-flight saves and superseding final logout snapshots.
    pub(super) fn has_pending_writes(&self) -> bool {
        !self.saving.is_empty()
    }

    pub fn checkpoint_backlogged(&self) -> bool {
        self.saving.len() >= CAPACITY / 2
    }

    pub fn queue_save(&mut self, player: PlayerData) {
        let uuid = player.uuid();
        if self.saving.insert(uuid) {
            self.writes.push_back(Box::new(player));
        } else if let Some(queued) = self.writes.iter_mut().find(|queued| queued.uuid() == uuid) {
            // Not admitted to the worker yet: preserve this UUID's FIFO position but
            // write the newest complete snapshot directly, without publishing its predecessor.
            **queued = player;
        } else {
            // The admitted checkpoint cannot be retracted. Keep the UUID in saving so
            // no login can read that checkpoint before the final snapshot follows.
            self.final_saves.insert(uuid, Box::new(player));
        }
    }

    pub fn advance(&mut self) -> io::Result<Vec<LoginReady>> {
        let mut ready = Vec::new();
        for _ in 0..BUDGET {
            match self.io.poll() {
                Ok(done) => {
                    if let Some(login) = self.complete(done, true)? {
                        ready.push(login);
                    }
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(e) => return Err(io::Error::other(e)),
            }
        }
        self.submit_writes(CAPACITY.saturating_sub(self.pending.len()).min(BUDGET))?;
        self.submit_loads(CAPACITY.saturating_sub(self.pending.len()).min(BUDGET))?;
        Ok(ready)
    }

    fn submit_loads(&mut self, mut budget: usize) -> io::Result<()> {
        for _ in 0..self.waiting.len() {
            if budget == 0 {
                break;
            }
            let req = self.waiting.pop_front().expect("waiting count fixed");
            let uuid = req.profile.uuid;
            if req.conn.is_closed() {
                self.joining.remove(&uuid);
            } else if self.saving.contains(&uuid) {
                self.waiting.push_back(req);
            } else {
                match self.io.submit(DiskWork::LoadPlayer(uuid)) {
                    Ok(ticket) => {
                        self.pending.insert(ticket, Pending::Load(req));
                        budget -= 1;
                    }
                    Err(reject) => {
                        // This request still owns its UUID reservation. Restore it
                        // at the front rather than stranding the reservation.
                        self.waiting.push_front(req);
                        match reject.why {
                            SubmitFailure::Busy => break,
                            SubmitFailure::Closed => {
                                return Err(io::Error::other("player storage worker closed"));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn submit_writes(&mut self, budget: usize) -> io::Result<()> {
        for _ in 0..budget {
            let Some(data) = self.writes.pop_front() else {
                break;
            };
            let uuid = data.uuid();
            match self.io.submit(DiskWork::SavePlayer(data)) {
                Ok(ticket) => {
                    self.pending.insert(ticket, Pending::Save(uuid));
                }
                Err(reject) => {
                    if let DiskWork::SavePlayer(data) = reject.work {
                        self.writes.push_front(data);
                    }
                    return Err(io::Error::other(format!(
                        "could not queue player save: {:?}",
                        reject.why
                    )));
                }
            }
        }
        Ok(())
    }

    fn complete(&mut self, done: Completion, retry_failed: bool) -> io::Result<Option<LoginReady>> {
        let pending = self
            .pending
            .get(&done.ticket)
            .ok_or_else(|| io::Error::other("unknown player storage completion"))?;
        if !pending.matches_completion(&done.result) {
            return Err(io::Error::other("mismatched player storage completion"));
        }
        match self.pending.remove(&done.ticket) {
            Some(Pending::Load(request)) => {
                self.joining.remove(&request.profile.uuid);
                let result = match done.result {
                    Ok(DiskReply::PlayerLoaded { player, .. }) => Ok(player),
                    Err(fail) => Err(fail.error),
                    _ => return Err(io::Error::other("unexpected player load reply")),
                };
                Ok(Some(LoginReady {
                    #[cfg(test)]
                    worker_ticket: done.ticket,
                    request,
                    result,
                }))
            }
            Some(Pending::Save(uuid)) => match done.result {
                Ok(DiskReply::PlayerSaved { .. }) => {
                    if let Some(final_save) = self.final_saves.remove(&uuid) {
                        self.writes.push_back(final_save);
                    } else {
                        self.saving.remove(&uuid);
                    }
                    Ok(None)
                }
                Err(fail) => {
                    if let Some(final_save) = self.final_saves.remove(&uuid) {
                        // A newer complete snapshot supersedes this work; still attempt it.
                        tracing::warn!(error = %fail.error, "retrying player save with newer state");
                        self.writes.push_back(final_save);
                        return Ok(None);
                    }
                    if retry_failed {
                        if let DiskWork::SavePlayer(data) = fail.work {
                            self.writes.push_front(data);
                        }
                    }
                    Err(io::Error::other(format!(
                        "could not save player {uuid:032x}: {}",
                        fail.error
                    )))
                }
                _ => Err(io::Error::other("unexpected player save reply")),
            },
            None => Err(io::Error::other("unknown player storage completion")),
        }
    }

    /// Emergency drain. Do not admit coordinator-only queued saves, newer
    /// snapshots, or login continuations; observe just the submitted work.
    pub(super) fn finish_admitted(self) -> io::Result<()> {
        let Self { io, mut pending, .. } = self;
        let mut first_error = None;
        for completion in io.finish()? {
            let expected = pending.get(&completion.ticket);
            if !expected.is_some_and(|job| job.matches_completion(&completion.result)) {
                let error = io::Error::other("mismatched admitted player storage reply");
                tracing::error!(ticket = completion.ticket, %error, "Emergency player disk reply");
                first_error.get_or_insert(error);
                continue;
            }
            let error = match (pending.remove(&completion.ticket), completion.result) {
                (Some(Pending::Save(_)), Ok(DiskReply::PlayerSaved { .. }))
                | (Some(Pending::Load(_)), Ok(DiskReply::PlayerLoaded { .. })) => continue,
                (Some(Pending::Save(uuid)), Err(fail)) => io::Error::other(format!(
                    "admitted player save {uuid:032x} was not confirmed: {}",
                    fail.error
                )),
                (Some(Pending::Load(_)), Err(fail)) => {
                    io::Error::other(format!("admitted player read failed: {}", fail.error))
                }
                _ => io::Error::other("unexpected admitted player storage reply"),
            };
            tracing::error!(ticket = completion.ticket, %error, "Emergency player disk reply");
            first_error.get_or_insert(error);
        }
        if !pending.is_empty() {
            first_error.get_or_insert_with(|| io::Error::other("admitted player replies are missing"));
        }
        first_error.map_or(Ok(()), Err)
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.waiting.clear();
        // Drain all other accounts even if a single save failed. Errors remain visible and no
        // subsequent login can read a stale copy while an earlier save is unresolved.
        let mut first_error = None;
        loop {
            while !self.pending.is_empty() {
                let done = self.io.wait()?;
                if let Err(e) = self.complete(done, false) {
                    tracing::error!(%e, "failed to flush player record");
                    first_error.get_or_insert(e);
                }
            }
            if self.writes.is_empty() {
                break;
            }
            self.submit_writes(CAPACITY)?;
        }
        self.io.finish()?;
        first_error.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::world_disk::WorldDisk;
    use morecore_types::GameMode;

    fn join_requests(
        tx: tokio::sync::mpsc::UnboundedSender<crate::net::outbound::Outbound>,
    ) -> impl Fn(PlayerId) -> Box<JoinRequest> {
        use crate::{
            net::outbound::{ConnState, PlayerConn},
            profile::GameProfile,
        };
        use morecore_protocol::packets::ClientInformation;
        use morecore_types::ProtocolVersion;
        use std::{net::Ipv4Addr, sync::Arc};

        move |id| {
            let version = ProtocolVersion::CANONICAL;
            Box::new(JoinRequest {
                id,
                profile: GameProfile::offline("DrainedFixture"),
                version,
                address: Ipv4Addr::LOCALHOST.into(),
                conn: PlayerConn::new(tx.clone(), Arc::new(ConnState::new()), version, 1 << 20),
                info: ClientInformation {
                    locale: "en_us".into(),
                    view_distance: 2,
                    chat_mode: 0,
                    chat_colors: true,
                    skin_parts: 0x7f,
                    main_hand: 1,
                    text_filtering: false,
                    allow_server_listing: true,
                    particle_status: 0,
                },
                brand: None,
            })
        }
    }

    #[test]
    fn participant_drain_proof_includes_waiting_and_inflight_loads() {
        let path =
            std::env::temp_dir().join(format!("morecore-player-drained-{:016x}", rand::random::<u64>()));
        let mut io = PlayerIo::start(&path).unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let request = join_requests(tx);
        let request1 = request(1);
        let uuid = request1.profile.uuid;
        assert!(io.participant_is_drained(uuid));
        io.queue_join(request1);
        assert!(!io.participant_is_drained(uuid));
        io.cancel_join(1);
        assert!(io.participant_is_drained(uuid));
        io.queue_join(request(2));
        assert!(io.advance().unwrap().is_empty());
        assert!(!io.participant_is_drained(uuid));
        io.cancel_join(2);
        assert!(!io.participant_is_drained(uuid));
        let done = io.io.wait().unwrap();
        assert_eq!(io.complete(done, true).unwrap().unwrap().request.id, 2);
        assert!(io.participant_is_drained(uuid));
        io.finish().unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn busy_player_load_keeps_reserved_login_at_front_until_read_is_admitted() {
        let path = std::env::temp_dir().join(format!(
            "morecore-player-load-busy-{:016x}",
            rand::random::<u64>()
        ));
        let worker = StorageIo::start(path.clone(), 1).unwrap();
        let mut io = PlayerIo::with_storage(worker);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let req = join_requests(tx)(17);
        let uuid = req.profile.uuid;
        let blocker = io
            .io
            .submit(DiskWork::LoadPlayer(uuid))
            .map_err(|e| e.why)
            .unwrap();
        io.queue_join(req);

        // A completed but unconsumed result also holds worker capacity.
        io.submit_loads(1).unwrap();
        assert_eq!(io.waiting.front().unwrap().id, 17);
        assert!(io.pending.is_empty());
        assert!(!io.may_queue(uuid));
        assert_eq!(io.io.wait().unwrap().ticket, blocker);

        assert!(io.advance().unwrap().is_empty());
        assert!(io.waiting.is_empty());
        let reply = io.io.wait().unwrap();
        let ready = io.complete(reply, true).unwrap().unwrap();
        assert_eq!(ready.request.id, 17);
        assert!(ready.result.unwrap().is_none());
        assert!(io.may_queue(uuid));
        io.finish().unwrap();
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn foreign_failed_snapshot_cannot_enter_the_player_save_fifo() {
        use crate::game::storage_io::DiskFailure;

        let path = std::env::temp_dir().join(format!(
            "morecore-player-foreign-failure-{:016x}",
            rand::random::<u64>()
        ));
        let mut io = PlayerIo::start(&path).unwrap();
        let snapshot = |uuid| {
            PlayerData::new(
                uuid,
                [3.0, 4.0, 0.0],
                [0.0; 2],
                GameMode::Creative,
                "minecraft:overworld",
            )
        };
        let failure = |uuid| Completion {
            ticket: 17,
            result: Err(DiskFailure {
                error: WorldDiskError::Io(io::Error::other("injected save rejection")),
                work: DiskWork::SavePlayer(Box::new(snapshot(uuid))),
            }),
        };
        io.pending.insert(17, Pending::Save(42));
        io.saving.insert(42);
        assert!(io.complete(failure(43), true).is_err());
        assert!(io.writes.is_empty());
        assert!(io.pending.contains_key(&17));
        assert!(!io.participant_is_drained(42));
        assert!(io.participant_is_drained(43));

        io.queue_save(snapshot(42));
        assert!(io.final_saves.contains_key(&42));
        assert!(io.complete(failure(43), true).is_err());
        assert!(io.writes.is_empty());
        assert!(io.final_saves.contains_key(&42));
        assert!(io.complete(failure(42), true).unwrap().is_none());
        assert_eq!(io.writes.front().unwrap().uuid(), 42);
        io.finish().unwrap();
        let disk = WorldDisk::open(&path).unwrap();
        assert!(disk.load_player(42).unwrap().is_some());
        assert!(disk.load_player(43).unwrap().is_none());
        let _ = std::fs::remove_dir_all(path);
    }

    #[test]
    fn player_worker_replies_cannot_release_another_accounts_reservation() {
        use crate::game::storage_io::DiskFailure;

        let path = std::env::temp_dir().join(format!(
            "morecore-player-reply-identity-{:016x}",
            rand::random::<u64>()
        ));
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(path.clone());
        let mut io = PlayerIo::start(&path).unwrap();
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let req = join_requests(tx)(17);
        let uuid = req.profile.uuid;
        let other_uuid = uuid ^ 1;
        let snapshot = |uuid| {
            PlayerData::new(
                uuid,
                [3.0, 4.0, 0.0],
                [0.0; 2],
                GameMode::Creative,
                "minecraft:overworld",
            )
        };

        io.queue_save(snapshot(uuid));
        io.queue_join(req);
        assert!(io.advance().unwrap().is_empty());
        let save_ticket = *io.pending.keys().next().unwrap();
        for wrong in [DiskReply::PlayerSaved { uuid: other_uuid }, DiskReply::Saved] {
            assert!(
                io.complete(
                    Completion {
                        ticket: save_ticket,
                        result: Ok(wrong)
                    },
                    true
                )
                .is_err()
            );
            assert!(io.pending.contains_key(&save_ticket));
            assert!(!io.can_checkpoint(uuid));
        }
        assert_eq!(io.waiting.front().unwrap().id, 17);
        let done = io.io.wait().unwrap();
        assert!(io.complete(done, true).unwrap().is_none());
        assert!(io.advance().unwrap().is_empty());
        let load_ticket = io.fixture_pending_login_ticket(17).unwrap();
        for wrong in [
            Ok(DiskReply::PlayerLoaded {
                uuid: other_uuid,
                player: None,
            }),
            Ok(DiskReply::PlayerLoaded {
                uuid,
                player: Some(Box::new(snapshot(other_uuid))),
            }),
            Err(DiskFailure {
                error: WorldDiskError::Io(io::Error::other("injected stale worker reply")),
                work: DiskWork::LoadPlayer(other_uuid),
            }),
        ] {
            assert!(
                io.complete(
                    Completion {
                        ticket: load_ticket,
                        result: wrong
                    },
                    true
                )
                .is_err()
            );
            assert_eq!(io.fixture_pending_login_ticket(17), Some(load_ticket));
            assert!(!io.may_queue(uuid));
        }
        let done = io.io.wait().unwrap();
        let ready = io.complete(done, true).unwrap().unwrap();
        assert_eq!(ready.request.id, 17);
        let loaded = ready.result.unwrap().unwrap();
        assert_eq!(loaded.uuid(), uuid);
        assert_eq!(loaded.position, [3.0, 4.0, 0.0]);
        assert!(io.participant_is_drained(uuid));
        io.finish().unwrap();
    }

    #[test]
    fn final_save_replaces_an_unsent_checkpoint_without_losing_fifo_position() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let fixture = Fixture(
            std::env::temp_dir().join(format!("morecore-player-unsent-{:016x}", rand::random::<u64>())),
        );
        let mut io = PlayerIo::start(&fixture.0).unwrap();
        let snapshot = |uuid, x| {
            PlayerData::new(
                uuid,
                [x, 4.0, 0.0],
                [0.0; 2],
                GameMode::Creative,
                "minecraft:overworld",
            )
        };

        io.queue_save(snapshot(42, 2.0));
        io.queue_save(snapshot(43, 3.0));
        io.queue_save(snapshot(42, 8.0));
        io.queue_save(snapshot(42, 9.0));
        assert_eq!(io.writes.len(), 2);
        assert!(io.final_saves.is_empty());
        assert!(!io.participant_is_drained(42));
        io.submit_writes(1).unwrap();
        assert_eq!(io.writes.front().unwrap().uuid(), 43);
        let done = io.io.wait().unwrap();
        io.complete(done, false).unwrap();
        assert!(io.participant_is_drained(42));
        assert!(!io.participant_is_drained(43));

        let disk = WorldDisk::open(&fixture.0).unwrap();
        assert_eq!(disk.load_player(42).unwrap().unwrap().position, [9.0, 4.0, 0.0]);
        assert!(disk.load_player(43).unwrap().is_none());
        io.finish().unwrap();
        assert_eq!(disk.load_player(43).unwrap().unwrap().position, [3.0, 4.0, 0.0]);
    }

    #[test]
    fn emergency_player_drain_keeps_only_admitted_work_and_reports_failure() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let fixture = Fixture(std::env::temp_dir().join(format!(
            "morecore-player-emergency-{:016x}",
            rand::random::<u64>()
        )));
        let disk = WorldDisk::open(&fixture.0).unwrap();
        let data_dir = disk.root().join("playerdata");
        std::fs::create_dir(&data_dir).unwrap();
        let invalid = data_dir.join(format!("{}.dat", crate::profile::uuid_string(42)));
        std::fs::write(&invalid, b"preserve corrupt original").unwrap();
        drop(disk);
        let mut io = PlayerIo::start(&fixture.0).unwrap();
        let checkpoint = |uuid, x| {
            PlayerData::new(
                uuid,
                [x, 4.0, 0.0],
                [0.0; 2],
                GameMode::Creative,
                "minecraft:overworld",
            )
        };
        io.queue_save(checkpoint(42, 2.0));
        io.queue_save(checkpoint(43, 3.0));
        io.submit_writes(2).unwrap();
        io.queue_save(checkpoint(43, 9.0)); // Not submitted.
        io.queue_save(checkpoint(44, 4.0)); // Never admitted.
        let error = io.finish_admitted().unwrap_err().to_string();
        assert!(error.contains("admitted player save 0000000000000000000000000000002a was not confirmed"));
        let reopened = WorldDisk::open(&fixture.0).unwrap();
        assert_eq!(std::fs::read(&invalid).unwrap(), b"preserve corrupt original");
        assert_eq!(
            reopened.load_player(43).unwrap().unwrap().position,
            [3.0, 4.0, 0.0]
        );
        assert!(reopened.load_player(44).unwrap().is_none());
    }

    #[test]
    fn final_save_supersedes_an_inflight_checkpoint() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let fixture = Fixture(std::env::temp_dir().join(format!(
            "morecore-player-checkpoint-{:016x}",
            rand::random::<u64>()
        )));
        let mut io = PlayerIo::start(&fixture.0).unwrap();
        let uuid = 42;
        let snapshot = |x| {
            PlayerData::new(
                uuid,
                [x, 4.0, 0.0],
                [0.0; 2],
                GameMode::Creative,
                "minecraft:overworld",
            )
        };
        assert!(!io.has_pending_writes());
        assert!(io.participant_is_drained(uuid));
        io.queue_save(snapshot(2.0));
        assert!(io.has_pending_writes());
        assert!(!io.participant_is_drained(uuid));
        io.submit_writes(CAPACITY).unwrap();
        assert!(io.has_pending_writes());
        assert!(!io.participant_is_drained(uuid));
        assert!(!io.can_checkpoint(uuid));
        io.queue_save(snapshot(9.0));
        assert!(io.has_pending_writes());
        assert!(!io.participant_is_drained(uuid));
        assert!(io.participant_is_drained(uuid + 1));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while io.has_pending_writes() {
            io.advance().unwrap();
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(io.participant_is_drained(uuid));
        io.finish().unwrap();
        let stored = WorldDisk::open(&fixture.0)
            .unwrap()
            .load_player(uuid)
            .unwrap()
            .unwrap();
        assert_eq!(stored.position, [9.0, 4.0, 0.0]);
    }
}
