//! Single-writer player record lifecycle. The coordinator admits a login only after any older
//! save for its UUID completes. Network session IDs are separate from UUIDs: cancellation of an
//! old connection never cancels a newer connection with the same profile.

use std::{collections::VecDeque, io, path::Path};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    JoinRequest, PlayerId,
    playerdata::PlayerData,
    storage_io::{Completion, DiskReply, DiskWork, StorageIo, Ticket},
    world_disk::WorldDiskError,
};

const CAPACITY: usize = 96;
const BUDGET: usize = 24;
const MAX_WAITING: usize = 96;

enum Pending {
    Load(Box<JoinRequest>),
    Save(u128),
}

pub(super) struct LoginReady {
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
    pub fn start(root: &Path) -> io::Result<Self> {
        Ok(Self {
            io: StorageIo::start(root.to_owned(), CAPACITY)?,
            pending: FxHashMap::default(),
            waiting: VecDeque::new(),
            writes: VecDeque::new(),
            joining: FxHashSet::default(),
            saving: FxHashSet::default(),
            final_saves: FxHashMap::default(),
        })
    }

    pub fn may_queue(&self, uuid: u128) -> bool {
        !self.joining.contains(&uuid) && self.joining.len() + self.saving.len() < MAX_WAITING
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
        } else {
            // The UUID remains in saving, preventing a concurrent login from loading old state.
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
        let mut budget = CAPACITY.saturating_sub(self.pending.len()).min(BUDGET);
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
                let ticket = self
                    .io
                    .submit(DiskWork::LoadPlayer(uuid))
                    .map_err(|e| io::Error::other(format!("could not queue player load: {:?}", e.why)))?;
                self.pending.insert(ticket, Pending::Load(req));
                budget -= 1;
            }
        }
        Ok(ready)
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
        match self.pending.remove(&done.ticket) {
            Some(Pending::Load(request)) => {
                self.joining.remove(&request.profile.uuid);
                let result = match done.result {
                    Ok(DiskReply::Player(player)) => Ok(player),
                    Err(fail) => Err(fail.error),
                    _ => return Err(io::Error::other("unexpected player load reply")),
                };
                Ok(Some(LoginReady { request, result }))
            }
            Some(Pending::Save(uuid)) => match done.result {
                Ok(DiskReply::Saved) => {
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
        io.queue_save(snapshot(2.0));
        assert!(io.has_pending_writes());
        io.submit_writes(CAPACITY).unwrap();
        assert!(io.has_pending_writes());
        assert!(!io.can_checkpoint(uuid));
        io.queue_save(snapshot(9.0));
        assert!(io.has_pending_writes());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while io.has_pending_writes() {
            io.advance().unwrap();
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        io.finish().unwrap();
        let stored = WorldDisk::open(&fixture.0)
            .unwrap()
            .load_player(uuid)
            .unwrap()
            .unwrap();
        assert_eq!(stored.position, [9.0, 4.0, 0.0]);
    }
}
