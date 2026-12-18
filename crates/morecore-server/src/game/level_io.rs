//! Single-stream writer for managed level metadata. The tick loop exchanges only snapshots and
//! acknowledgements; disk validation, compression and atomic publication run on the worker.

use std::{
    io,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
};

use super::persistent_level::{PersistentLevel, WorldMetadata};

pub struct LevelIo {
    requests: Option<SyncSender<WorldMetadata>>,
    results: Receiver<io::Result<()>>,
    worker: Option<JoinHandle<()>>,
    in_flight: Option<Checkpoint>,
    // A prior error may already have reached the tick loop. Emergency
    // shutdown still cannot claim the last admitted checkpoint is durable.
    last_failure: Option<(io::ErrorKind, String)>,
    pending: Option<Checkpoint>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Checkpoint {
    metadata: WorldMetadata,
    retried: bool,
}

impl From<WorldMetadata> for Checkpoint {
    fn from(metadata: WorldMetadata) -> Self {
        Self {
            metadata,
            retried: false,
        }
    }
}

fn disconnected() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "managed level writer stopped")
}

impl LevelIo {
    pub fn start(mut level: PersistentLevel) -> io::Result<Self> {
        Self::spawn(move |metadata| level.save(metadata).map_err(io::Error::other))
    }

    fn spawn(mut save: impl FnMut(WorldMetadata) -> io::Result<()> + Send + 'static) -> io::Result<Self> {
        // Only one request can be outstanding, including completed but unacknowledged writes.
        // Another snapshot can be held by the caller, but it never grows a request backlog.
        let (requests, jobs) = mpsc::sync_channel(1);
        let (finished, results) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("morecore-level-io".into())
            .spawn(move || {
                while let Ok(metadata) = jobs.recv() {
                    if finished.send(save(metadata)).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            results,
            worker: Some(worker),
            in_flight: None,
            last_failure: None,
            pending: None,
        })
    }

    /// True while a snapshot is coalesced, in flight, or waiting for its acknowledgment.
    pub(super) fn has_pending_write(&self) -> bool {
        self.in_flight.is_some() || self.pending.is_some()
    }

    pub fn offer(&mut self, metadata: WorldMetadata) -> io::Result<()> {
        self.pending = Some(metadata.into());
        self.poll()
    }

    pub fn poll(&mut self) -> io::Result<()> {
        let completed = if self.in_flight.is_some() {
            match self.results.try_recv() {
                Ok(result) => {
                    let checkpoint = self.in_flight.take().expect("checked in-flight checkpoint");
                    self.last_failure = result
                        .as_ref()
                        .err()
                        .map(|error| (error.kind(), error.to_string()));
                    if result.is_err() && self.pending.is_none() && !checkpoint.retried {
                        self.pending = Some(Checkpoint {
                            retried: true,
                            ..checkpoint
                        });
                    }
                    result
                }
                Err(TryRecvError::Empty) => return Ok(()),
                Err(TryRecvError::Disconnected) => return Err(disconnected()),
            }
        } else {
            Ok(())
        };
        // Surface a previous failure, but still let fresher state try to save.
        let submitted = if let Some(checkpoint) = self.pending {
            match self
                .requests
                .as_ref()
                .ok_or_else(disconnected)?
                .try_send(checkpoint.metadata)
            {
                Ok(()) => {
                    self.pending = None;
                    self.in_flight = Some(checkpoint);
                    Ok(())
                }
                Err(error) => Err(io::Error::other(format!(
                    "managed level submission failed: {error}"
                ))),
            }
        } else {
            Ok(())
        };
        completed.and(submitted)
    }

    /// Call after chunk/player workers drain. The latest shutdown snapshot supersedes pending
    /// autosaves, but an already issued write completes before the final save starts.
    pub fn finish(mut self, final_metadata: WorldMetadata) -> io::Result<()> {
        let previous = if self.in_flight.is_some() {
            self.results.recv().map_err(|_| disconnected())?
        } else {
            Ok(())
        };
        self.requests
            .as_ref()
            .ok_or_else(disconnected)?
            .send(final_metadata)
            .map_err(|_| disconnected())?;
        let saved = self.results.recv().map_err(|_| disconnected())?;
        // A final failure is the more relevant diagnostic; don't silently drop an earlier error.
        saved.and(previous).and(self.join())
    }

    /// Emergency drain: observe only the acknowledgment of work already sent
    /// to the writer. Do not send a coalesced or shutdown snapshot.
    pub(super) fn finish_admitted(mut self) -> io::Result<()> {
        self.join()?;
        if self.in_flight.take().is_some() {
            self.results.try_recv().map_err(|_| disconnected())?
        } else if let Some((kind, message)) = self.last_failure.take() {
            Err(io::Error::new(kind, message))
        } else {
            Ok(())
        }
    }

    fn join(&mut self) -> io::Result<()> {
        self.requests.take();
        self.worker.take().map_or(Ok(()), |worker| {
            worker
                .join()
                .map_err(|_| io::Error::other("managed level writer panicked"))
        })
    }
}

impl Drop for LevelIo {
    fn drop(&mut self) {
        // On unwinding, drain the submitted write before releasing its world guard. The result
        // slot holds one acknowledgment; the worker never blocks on a second one.
        if let Err(error) = self.join() {
            tracing::error!(%error, "managed level writer did not shut down cleanly");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use morecore_types::{BlockPos, GameMode};

    use super::*;

    fn snapshot(age: i64) -> WorldMetadata {
        WorldMetadata {
            age,
            day_time: age,
            spawn: BlockPos { x: 0, y: 4, z: 0 },
            game_mode: GameMode::Creative,
        }
    }

    #[test]
    fn checkpoint_ack_waits_for_worker_to_finish_not_just_to_receive_snapshot() {
        let (began, seen) = mpsc::channel();
        let (unblock, wait) = mpsc::channel();
        let mut writer = LevelIo::spawn(move |metadata| {
            began.send(metadata.age).unwrap();
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
            Ok(())
        })
        .unwrap();
        assert!(!writer.has_pending_write());
        writer.offer(snapshot(1)).unwrap();
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        writer.offer(snapshot(2)).unwrap();
        assert!(writer.has_pending_write());
        unblock.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while writer.pending.is_some() {
            writer.poll().unwrap();
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 2);
        assert!(writer.has_pending_write());
        unblock.send(()).unwrap();
        while writer.has_pending_write() {
            writer.poll().unwrap();
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
    }

    #[test]
    fn coalesces_pending_snapshots_and_drains_final_snapshot() {
        let (began, seen) = mpsc::channel();
        let (unblock, wait) = mpsc::channel();
        let mut writer = LevelIo::spawn(move |metadata| {
            began.send(metadata.age).unwrap();
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
            Ok(())
        })
        .unwrap();
        writer.offer(snapshot(1)).unwrap();
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        writer.offer(snapshot(2)).unwrap();
        writer.offer(snapshot(3)).unwrap();
        assert_eq!(writer.pending, Some(snapshot(3).into()));
        unblock.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while writer.pending.is_some() {
            writer.poll().unwrap();
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
        writer.offer(snapshot(4)).unwrap();
        unblock.send(()).unwrap();
        unblock.send(()).unwrap();
        writer.finish(snapshot(5)).unwrap();
        assert_eq!(seen.into_iter().collect::<Vec<_>>(), vec![5]);
    }

    #[test]
    fn emergency_drain_surfaces_admitted_level_failure_without_sending_pending_state() {
        for failed in [false, true] {
            let (began, seen) = mpsc::channel();
            let (unblock, wait) = mpsc::channel();
            let mut writer = LevelIo::spawn(move |metadata| {
                began.send(metadata.age).unwrap();
                wait.recv_timeout(Duration::from_secs(3)).unwrap();
                if failed {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "admitted fixture failure",
                    ))
                } else {
                    Ok(())
                }
            })
            .unwrap();
            writer.offer(snapshot(1)).unwrap();
            assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
            writer.offer(snapshot(2)).unwrap();
            assert_eq!(writer.pending, Some(snapshot(2).into()));
            unblock.send(()).unwrap();
            let result = writer.finish_admitted();
            if failed {
                let error = result.unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(error.to_string(), "admitted fixture failure");
            } else {
                result.unwrap();
            }
            assert!(matches!(seen.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
        }
        LevelIo::spawn(|_| panic!("no admitted metadata"))
            .unwrap()
            .finish_admitted()
            .unwrap();
    }

    #[test]
    fn failed_checkpoint_still_submits_the_latest_coalesced_metadata() {
        let (began, seen) = mpsc::channel();
        let (unblock, wait) = mpsc::channel();
        let mut writer = LevelIo::spawn(move |metadata| {
            began.send(metadata.age).unwrap();
            wait.recv_timeout(Duration::from_secs(3)).unwrap();
            if metadata.age == 1 {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "fixture"))
            } else {
                Ok(())
            }
        })
        .unwrap();

        writer.offer(snapshot(1)).unwrap();
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        writer.offer(snapshot(2)).unwrap();
        writer.offer(snapshot(3)).unwrap();
        unblock.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let failure = loop {
            if let Err(failure) = writer.poll() {
                break failure;
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        };
        assert_eq!(failure.kind(), io::ErrorKind::PermissionDenied);
        assert!(writer.has_pending_write());
        assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 3);
        unblock.send(()).unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while writer.has_pending_write() {
            writer.poll().unwrap();
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        writer.join().unwrap();
        assert!(seen.try_recv().is_err());
    }

    #[test]
    fn emergency_drain_keeps_consumed_level_failure_until_a_durable_success() {
        for recover in [false, true] {
            let (attempted, seen) = mpsc::channel();
            let mut attempts = 0;
            let mut writer = LevelIo::spawn(move |metadata| {
                attempts += 1;
                attempted.send(metadata.age).unwrap();
                if recover && attempts == 2 {
                    Ok(())
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "fixture checkpoint failed",
                    ))
                }
            })
            .unwrap();
            writer.offer(snapshot(1)).unwrap();
            assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if let Err(failure) = writer.poll() {
                    assert_eq!(failure.kind(), io::ErrorKind::PermissionDenied);
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                thread::yield_now();
            }
            assert_eq!(seen.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
            while writer.has_pending_write() {
                let _ = writer.poll();
                assert!(std::time::Instant::now() < deadline);
                thread::yield_now();
            }
            let drained = writer.finish_admitted();
            if recover {
                drained.unwrap();
            } else {
                let failure = drained.unwrap_err();
                assert_eq!(failure.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(failure.to_string(), "fixture checkpoint failed");
            }
            assert!(matches!(seen.try_recv(), Err(mpsc::TryRecvError::Disconnected)));
        }
    }

    #[test]
    fn failed_unsuperseded_level_checkpoint_is_retried_only_once() {
        let (writes, written) = mpsc::channel();
        let mut writer = LevelIo::spawn(move |metadata| {
            writes.send(metadata).unwrap();
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "fixture"))
        })
        .unwrap();
        let metadata = snapshot(41);
        writer.offer(metadata).unwrap();
        for still_pending in [true, false] {
            assert_eq!(written.recv_timeout(Duration::from_secs(2)).unwrap(), metadata);
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if let Err(failure) = writer.poll() {
                    assert_eq!(failure.kind(), io::ErrorKind::PermissionDenied);
                    break;
                }
                assert!(std::time::Instant::now() < deadline);
                thread::yield_now();
            }
            assert_eq!(writer.has_pending_write(), still_pending);
        }
        writer.poll().unwrap();
        writer.join().unwrap();
        assert_eq!(written.try_recv().unwrap_err(), mpsc::TryRecvError::Disconnected);
    }

    #[test]
    fn reports_write_failure_without_discarding_final_write() {
        let (writes, written) = mpsc::channel();
        let mut writer = LevelIo::spawn(move |metadata| {
            if metadata.age == 1 {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "fixture"))
            } else {
                writes.send(metadata.age).unwrap();
                Ok(())
            }
        })
        .unwrap();
        writer.offer(snapshot(1)).unwrap();
        let error = writer.finish(snapshot(2)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(written.into_iter().collect::<Vec<_>>(), vec![2]);
    }
}
