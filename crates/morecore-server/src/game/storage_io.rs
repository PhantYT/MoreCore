//! Single-owner disk worker for the first M2 persistence pipeline. Game and region threads submit
//! bounded work with no filesystem I/O; owned snapshots and read results return through a mailbox.
//! Do not enable the pipeline for live worlds until the game applies all resulting records safely.

use std::{io, path::PathBuf, sync::Arc, thread::JoinHandle};

use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError};
use morecore_types::{ChunkPos, Dimension};
use morecore_world::FlatGenerator;

use super::{
    chest_fenced_job::{
        FencedChestOutcome, FencedChestRequest, LiveChestOutcome, LiveChestWork, run_fenced_chest_job,
        run_live_fenced_chest_job,
    },
    level_data::LevelData,
    playerdata::PlayerData,
    world_disk::{StoredChunk, WorldDisk, WorldDiskError},
};

pub enum DiskWork {
    LoadChunk {
        pos: ChunkPos,
        dimension: Dimension,
        default_biome: u16,
    },
    /// Read and validate exact terrain without returning a snapshot to publish.
    #[allow(dead_code)] // The pregen-only login coordinator is not wired yet.
    ProbeSavedTerrain {
        pos: ChunkPos,
        dimension: Dimension,
        default_biome: u16,
    },
    SaveChunk(Box<StoredChunk>),
    PregenChunk {
        pos: ChunkPos,
        generator: Arc<FlatGenerator>,
    },
    LoadLevel,
    SaveLevel(Box<LevelData>),
    LoadPlayer(u128),
    SavePlayer(Box<PlayerData>),
    /// The caller must own the exclusive world/journal/playerdata lease and
    /// fence all other participant writes, including autosaves, before queueing.
    /// Worker serialization alone does not establish those conditions.
    TransferChest(Box<FencedChestRequest>),
    /// Same exclusive lease and fence as TransferChest, with a retained checkpoint for
    /// building a live adoption proof. This has a separate typed ticket callback.
    TransferChestLive(Box<LiveChestWork>),
}

pub enum DiskReply {
    Chunk {
        pos: ChunkPos,
        chunk: Option<Box<StoredChunk>>,
    },
    #[allow(dead_code)] // Consumed by the future login coordinator.
    SavedTerrain {
        pos: ChunkPos,
        dimension: Dimension,
        present: bool,
    },
    /// The updated disk revision is part of the returned snapshot.
    ChunkSaved(Box<StoredChunk>),
    Pregen {
        created: bool,
    },
    Level(Option<Box<LevelData>>),
    PlayerLoaded {
        uuid: u128,
        player: Option<Box<PlayerData>>,
    },
    PlayerSaved {
        uuid: u128,
    },
    /// A completed job can require recovery; only Applied is a committed transfer.
    ChestTransfer(FencedChestOutcome),
    ChestTransferLive(LiveChestOutcome),
    Saved,
}

pub type Ticket = u64;

pub struct Completion {
    pub ticket: Ticket,
    pub result: Result<DiskReply, DiskFailure>,
}

pub struct DiskFailure {
    pub error: WorldDiskError,
    /// Keeps the submitted snapshot available for a policy decision or retry after an IO error.
    pub work: DiskWork,
}

type Job = (Ticket, DiskWork);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SubmitFailure {
    Busy,
    Closed,
}

pub struct Rejected {
    pub why: SubmitFailure,
    pub work: DiskWork,
}

pub struct StorageIo {
    tx: Option<Sender<Job>>,
    done: Receiver<Completion>,
    join: Option<JoinHandle<()>>,
    next: Ticket,
    pending: usize,
    capacity: usize,
}

/// Retains a new, private fixture root while its worker is alive. This type
/// has no constructor accepting an input path. Never exposed in a server profile.
#[cfg(test)]
pub(super) struct NativeNetherFixtureRoot {
    root: PathBuf,
}

#[cfg(test)]
impl NativeNetherFixtureRoot {
    pub(super) const TARGET: ChunkPos = ChunkPos::new(-1, -16);

    pub(super) fn path(&self) -> &std::path::Path {
        &self.root
    }
}

#[cfg(test)]
impl Drop for NativeNetherFixtureRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl StorageIo {
    /// Start and open the save root. This startup handshake can block; call before the tick loop.
    pub fn start(root: PathBuf, capacity: usize) -> io::Result<Self> {
        Self::start_in_dimension(root, capacity, Dimension::Overworld)
    }

    pub fn start_in_dimension(root: PathBuf, capacity: usize, dimension: Dimension) -> io::Result<Self> {
        Self::start_with(capacity, move || WorldDisk::open_in_dimension(root, dimension))
    }

    pub(super) fn start_disk(world: WorldDisk, capacity: usize) -> io::Result<Self> {
        Self::start_with(capacity, move || {
            world.verify_ready()?;
            Ok(world)
        })
    }

    fn start_with(
        capacity: usize,
        open_world: impl FnOnce() -> Result<WorldDisk, WorldDiskError> + Send + 'static,
    ) -> io::Result<Self> {
        Self::start_worker(capacity, open_world, perform)
    }

    /// The socket-facing game can use the regular LoadChunk request from a
    /// private fixture, without exposing a production runtime setting.
    #[cfg(test)]
    pub(super) fn start_native_nether_fixture(
        capacity: usize,
    ) -> io::Result<(Self, Arc<NativeNetherFixtureRoot>)> {
        let root = std::env::temp_dir().join(format!(
            "morecore-native-nether-lane-{:032x}",
            rand::random::<u128>()
        ));
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder.create(&root)?;
        let owner = Arc::new(NativeNetherFixtureRoot { root });
        let disk = WorldDisk::open_existing_root(owner.path().to_owned(), Dimension::Nether)
            .map_err(io::Error::other)?;
        let worker_owner = Arc::clone(&owner);
        let mut attempted = false;
        let worker = Self::start_worker(
            capacity,
            move || {
                disk.verify_ready()?;
                Ok(disk)
            },
            move |disk, work| {
                // Capture the owned directory until the actual worker closes it.
                let _owner = &worker_owner;
                perform_native_nether_fixture(disk, work, &mut attempted)
            },
        )?;
        Ok((worker, owner))
    }

    fn start_worker(
        capacity: usize,
        open_world: impl FnOnce() -> Result<WorldDisk, WorldDiskError> + Send + 'static,
        mut execute: impl FnMut(&mut WorldDisk, DiskWork) -> Result<DiskReply, DiskFailure> + Send + 'static,
    ) -> io::Result<Self> {
        if capacity == 0 || capacity > 4096 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid world IO capacity",
            ));
        }
        let (tx, rx) = crossbeam_channel::bounded::<Job>(capacity);
        // submit() bounds the number outstanding, including completed but unconsumed results.
        // Unbounded here avoids a shutdown deadlock between completing writes and joining.
        let (events, done) = crossbeam_channel::unbounded();
        let (open, ready) = crossbeam_channel::bounded(1);
        let join = std::thread::Builder::new()
            .name("morecore-world-io".into())
            .spawn(move || match open_world() {
                Ok(mut world) => {
                    if open.send(Ok(())).is_err() {
                        return;
                    }
                    while let Ok((ticket, work)) = rx.recv() {
                        let result = execute(&mut world, work);
                        if events.send(Completion { ticket, result }).is_err() {
                            break;
                        }
                    }
                }
                Err(error) => {
                    let _ = open.send(Err(io::Error::other(error)));
                }
            })?;
        match ready.recv() {
            Ok(Ok(())) => Ok(Self {
                tx: Some(tx),
                done,
                join: Some(join),
                next: 0,
                pending: 0,
                capacity,
            }),
            Ok(Err(error)) => {
                let _ = join.join();
                Err(error)
            }
            Err(_) => {
                let _ = join.join();
                Err(io::Error::other("world IO startup did not complete"))
            }
        }
    }

    /// Queue a job without blocking. An error retains ownership of the original request.
    pub fn submit(&mut self, work: DiskWork) -> Result<Ticket, Rejected> {
        let Some(tx) = &self.tx else {
            return Err(Rejected {
                why: SubmitFailure::Closed,
                work,
            });
        };
        if self.pending == self.capacity {
            return Err(Rejected {
                why: SubmitFailure::Busy,
                work,
            });
        }
        let ticket = self.next;
        match tx.try_send((ticket, work)) {
            Ok(()) => {
                self.pending += 1;
                self.next = self.next.wrapping_add(1);
                Ok(ticket)
            }
            Err(TrySendError::Full((_, work))) => Err(Rejected {
                why: SubmitFailure::Busy,
                work,
            }),
            Err(TrySendError::Disconnected((_, work))) => Err(Rejected {
                why: SubmitFailure::Closed,
                work,
            }),
        }
    }

    pub fn poll(&mut self) -> Result<Completion, TryRecvError> {
        let done = self.done.try_recv()?;
        self.pending -= 1;
        Ok(done)
    }

    /// Block for progress when draining the server on shutdown, never during a game tick.
    pub(super) fn wait(&mut self) -> io::Result<Completion> {
        if self.pending == 0 {
            return Err(io::Error::other("no pending world IO"));
        }
        let done = self.done.recv().map_err(io::Error::other)?;
        self.pending -= 1;
        Ok(done)
    }

    /// Flush accepted jobs at shutdown (not from a normal tick). The caller can inspect each error.
    pub fn finish(mut self) -> io::Result<Vec<Completion>> {
        self.close()?;
        let completions: Vec<_> = self.done.try_iter().collect();
        if completions.len() != self.pending {
            return Err(io::Error::other(format!(
                "world IO completion count mismatch: expected {}, received {}",
                self.pending,
                completions.len()
            )));
        }
        // A single worker acknowledges jobs in channel order. Checking only
        // the count lets a duplicate acknowledgement mask another missing write.
        let first = self.next.wrapping_sub(self.pending as Ticket);
        for (offset, completion) in completions.iter().enumerate() {
            let expected = first.wrapping_add(offset as Ticket);
            if completion.ticket != expected {
                return Err(io::Error::other(format!(
                    "world IO completion order mismatch: expected ticket {expected}, received {}",
                    completion.ticket
                )));
            }
        }
        Ok(completions)
    }

    /// Stop accepting work without waiting for accepted disk operations.
    #[allow(dead_code, reason = "only used by the inactive native generation coordinator")]
    pub(super) fn begin_close(&mut self) {
        self.tx.take();
    }

    /// The caller can safely join this single worker after it has exited.
    #[allow(dead_code, reason = "only used by the inactive native generation coordinator")]
    pub(super) fn worker_exited(&self) -> bool {
        self.join.as_ref().is_none_or(|worker| worker.is_finished())
    }

    fn close(&mut self) -> io::Result<()> {
        self.tx.take();
        if let Some(join) = self.join.take() {
            join.join()
                .map_err(|_| io::Error::other("world IO worker panicked"))?;
        }
        Ok(())
    }
}

impl Drop for StorageIo {
    fn drop(&mut self) {
        if let Err(e) = self.close() {
            tracing::error!("{e}");
        }
    }
}

/// The one supported scratch target only activates after ordinary storage
/// reports an exact absence. Corruption, wrong geometry, neighboring holes,
/// read-only saved-terrain probes and present records retain normal semantics.
#[cfg(test)]
fn perform_native_nether_fixture(
    disk: &mut WorldDisk,
    work: DiskWork,
    attempted: &mut bool,
) -> Result<DiskReply, DiskFailure> {
    let DiskWork::LoadChunk {
        pos,
        dimension,
        default_biome,
    } = work
    else {
        return perform(disk, work);
    };
    let request = || DiskWork::LoadChunk {
        pos,
        dimension,
        default_biome,
    };
    let ordinary = perform(disk, request());
    if pos != NativeNetherFixtureRoot::TARGET
        || dimension != Dimension::Nether
        || !matches!(&ordinary, Ok(DiskReply::Chunk { pos: got, chunk: None }) if *got == pos)
    {
        return ordinary;
    }
    let failure = |error| DiskFailure {
        error,
        work: request(),
    };
    let rejected = |message| failure(WorldDiskError::Io(io::Error::other(message)));
    if std::mem::replace(attempted, true) {
        return Err(rejected("fixture native generation already attempted"));
    }
    let center = crate::offline_nether_batch::stage_selected_nether_stages_preview(0, pos, 2)
        .map_err(|error| failure(WorldDiskError::Io(io::Error::other(format!("{error:?}")))))?
        .center;
    if center.pos() != pos || center.dimension() != dimension {
        return Err(rejected("fixture generation returned the wrong chunk"));
    }
    let mut stored = StoredChunk::new(center);
    disk.save_chunk(&mut stored).map_err(failure)?;
    // A view gets the exact persisted terrain, not a pre-save mutable
    // snapshot or lighting layers that would disappear after restart.
    let saved = perform(disk, request())?;
    if !matches!(&saved, DiskReply::Chunk { pos: got, chunk: Some(chunk) }
        if *got == pos && chunk.chunk().pos() == pos && chunk.has_disk_revision())
    {
        return Err(rejected(
            "fixture native save did not produce an exact durable record",
        ));
    }
    Ok(saved)
}

fn perform(world: &mut WorldDisk, work: DiskWork) -> Result<DiskReply, DiskFailure> {
    match work {
        DiskWork::LoadChunk {
            pos,
            dimension,
            default_biome,
        } => {
            let result = if dimension == world.dimension() {
                world.load_chunk(pos, dimension.min_y(), dimension.height(), default_biome)
            } else {
                Err(WorldDiskError::WrongDimension {
                    actual: dimension,
                    expected: world.dimension(),
                })
            };
            result
                .map(|r| DiskReply::Chunk {
                    pos,
                    chunk: r.map(Box::new),
                })
                .map_err(|error| DiskFailure {
                    error,
                    work: DiskWork::LoadChunk {
                        pos,
                        dimension,
                        default_biome,
                    },
                })
        }
        DiskWork::ProbeSavedTerrain {
            pos,
            dimension,
            default_biome,
        } => {
            let result = if world.dimension() == dimension {
                world
                    .load_chunk(pos, dimension.min_y(), dimension.height(), default_biome)
                    .map(|chunk| DiskReply::SavedTerrain {
                        pos,
                        dimension,
                        present: chunk.is_some(),
                    })
            } else {
                Err(WorldDiskError::WrongDimension {
                    actual: dimension,
                    expected: world.dimension(),
                })
            };
            result.map_err(|error| DiskFailure {
                error,
                work: DiskWork::ProbeSavedTerrain {
                    pos,
                    dimension,
                    default_biome,
                },
            })
        }
        DiskWork::SaveChunk(mut chunk) => match world.save_chunk(&mut chunk) {
            Ok(()) => Ok(DiskReply::ChunkSaved(chunk)),
            Err(error) => Err(DiskFailure {
                error,
                work: DiskWork::SaveChunk(chunk),
            }),
        },
        DiskWork::PregenChunk { pos, generator } => pregen_chunk(world, pos, &generator)
            .map(|created| DiskReply::Pregen { created })
            .map_err(|error| DiskFailure {
                error,
                work: DiskWork::PregenChunk { pos, generator },
            }),
        DiskWork::LoadLevel => world
            .load_level()
            .map(|r| DiskReply::Level(r.map(Box::new)))
            .map_err(|error| DiskFailure {
                error,
                work: DiskWork::LoadLevel,
            }),
        DiskWork::SaveLevel(level) => world
            .save_level(&level)
            .map(|()| DiskReply::Saved)
            .map_err(|error| DiskFailure {
                error,
                work: DiskWork::SaveLevel(level),
            }),
        DiskWork::LoadPlayer(uuid) => world
            .load_player(uuid)
            .map(|r| DiskReply::PlayerLoaded {
                uuid,
                player: r.map(Box::new),
            })
            .map_err(|error| DiskFailure {
                error,
                work: DiskWork::LoadPlayer(uuid),
            }),
        DiskWork::SavePlayer(player) => world
            .save_player(&player)
            .map(|()| DiskReply::PlayerSaved { uuid: player.uuid() })
            .map_err(|error| DiskFailure {
                error,
                work: DiskWork::SavePlayer(player),
            }),
        DiskWork::TransferChestLive(work) => Ok(DiskReply::ChestTransferLive(run_live_fenced_chest_job(
            world, *work,
        ))),
        DiskWork::TransferChest(request) => {
            // Complete the queue ticket for every domain outcome, keeping
            // NeedsRecovery distinct from both ordinary errors and applied writes.
            Ok(DiskReply::ChestTransfer(run_fenced_chest_job(world, *request)))
        }
    }
}

/// The check and optional write run without interleaving other jobs on this world's worker.
/// A fresh StoredChunk has no disk revision, so the RegionFile write path also refuses to
/// replace a slot that appeared after the absence check.
fn pregen_chunk(
    world: &mut WorldDisk,
    pos: ChunkPos,
    generator: &FlatGenerator,
) -> Result<bool, WorldDiskError> {
    let dimension = world.dimension();
    let (actual, min_y, height) = generator.dimension_geometry();
    if actual != dimension {
        return Err(WorldDiskError::WrongDimension {
            actual,
            expected: dimension,
        });
    }
    if (min_y, height) != (dimension.min_y(), dimension.height()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "pregen generator has wrong world height",
        )
        .into());
    }
    if world
        .load_chunk(
            pos,
            dimension.min_y(),
            dimension.height(),
            generator.settings().biome,
        )?
        .is_some()
    {
        return Ok(false);
    }
    world.save_chunk(&mut StoredChunk::new(generator.generate(pos)))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::world::{OVERWORLD_HEIGHT, OVERWORLD_MIN_Y};
    use std::{
        fs,
        time::{Duration, Instant},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("morecore-world-io-{:016x}", rand::random::<u64>())))
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn generator() -> Arc<FlatGenerator> {
        Arc::new(FlatGenerator::new(
            morecore_world::FlatSettings::default(),
            OVERWORLD_MIN_Y,
            OVERWORLD_HEIGHT,
        ))
    }

    fn missing_chest_request() -> FencedChestRequest {
        FencedChestRequest {
            pos: morecore_types::BlockPos::new(1, 0, 1),
            uuid: 123,
            source: crate::game::chest_prepare::TransferSource::Chest(0),
            default_biome: morecore_data::biome_by_name("plains").unwrap(),
            expected_player: [None; 36],
            expected_chest: [None; 27],
        }
    }

    #[test]
    fn native_fixture_lane_generates_exact_missing_load_then_reopens_without_generator() {
        let dim = Dimension::Nether;
        let target = NativeNetherFixtureRoot::TARGET;
        let (mut fixture, owner) = StorageIo::start_native_nether_fixture(1).unwrap();
        let biome = morecore_data::biome_by_name("nether_wastes").unwrap();
        let ask = |worker: &mut StorageIo, work| {
            let ticket = worker.submit(work).map_err(|error| error.why).unwrap();
            let reply = worker.wait().unwrap();
            assert_eq!(reply.ticket, ticket);
            reply.result
        };
        let load = |pos, dimension| DiskWork::LoadChunk {
            pos,
            dimension,
            default_biome: biome,
        };
        let other = ChunkPos::new(-2, -16);
        let path = owner.path().join("DIM-1/region/r.-1.-1.mca");
        assert!(matches!(
            ask(&mut fixture, DiskWork::ProbeSavedTerrain {
                pos: target, dimension: dim, default_biome: biome,
            }),
            Ok(DiskReply::SavedTerrain { pos, dimension: Dimension::Nether, present: false }) if pos == target
        ));
        assert!(matches!(
            ask(&mut fixture, load(other, dim)),
            Ok(DiskReply::Chunk { pos, chunk: None }) if pos == other
        ));
        assert!(matches!(
            ask(&mut fixture, load(target, Dimension::Overworld)),
            Err(DiskFailure {
                error: WorldDiskError::WrongDimension { .. },
                ..
            })
        ));
        assert!(!path.exists());

        let read_fixture = |worker: &mut StorageIo| {
            let Ok(DiskReply::Chunk {
                pos,
                chunk: Some(chunk),
            }) = ask(worker, load(target, dim))
            else {
                panic!("expected persisted native fixture chunk");
            };
            assert_eq!(pos, target);
            assert!(chunk.has_disk_revision());
            assert_eq!(chunk.chunk().block(-11, 38, -245).block().name, "magma_block");
            chunk.fixture_document().encode().unwrap()
        };
        let first = read_fixture(&mut fixture);
        let committed = fs::read(&path).unwrap();
        assert_eq!(read_fixture(&mut fixture), first);
        assert!(fixture.finish().unwrap().is_empty());

        // The reopened runtime has no source of this selection other than
        // the saved record; even its ordinary missing loads cannot generate it.
        let mut ordinary = StorageIo::start_in_dimension(owner.path().to_owned(), 1, dim).unwrap();
        assert_eq!(read_fixture(&mut ordinary), first);
        assert!(matches!(
            ask(&mut ordinary, load(other, dim)),
            Ok(DiskReply::Chunk { pos, chunk: None }) if pos == other
        ));
        assert!(ordinary.finish().unwrap().is_empty());
        assert_eq!(fs::read(path).unwrap(), committed);
    }

    #[test]
    fn fenced_transfer_has_normal_tickets_backpressure_and_drain_but_a_domain_reply() {
        use crate::game::chest_disk_prepare::OfflinePrepareError;

        let f = Fixture::new();
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        let request = missing_chest_request();
        let ticket = io
            .submit(DiskWork::TransferChest(Box::new(request)))
            .map_err(|error| error.why)
            .unwrap();
        let busy = io
            .submit(DiskWork::TransferChest(Box::new(missing_chest_request())))
            .expect_err("unconsumed transfer completion still uses capacity");
        assert_eq!(busy.why, SubmitFailure::Busy);
        let DiskWork::TransferChest(retry) = busy.work else {
            panic!("request was not returned")
        };
        assert_eq!(retry.uuid, 123);

        let complete = io.wait().unwrap();
        assert_eq!(complete.ticket, ticket);
        assert!(matches!(
            complete.result,
            Ok(DiskReply::ChestTransfer(FencedChestOutcome::RejectedNoJournal(
                OfflinePrepareError::Chest(WorldDiskError::MissingRetainedChest(_))
            )))
        ));
        assert!(
            crate::game::chest_journal_file::read_pending(&f.0.canonicalize().unwrap())
                .unwrap()
                .is_none()
        );

        let load = io
            .submit(DiskWork::LoadPlayer(retry.uuid))
            .map_err(|error| error.why)
            .unwrap();
        assert_eq!(load, ticket + 1);
        let mut drained = io.finish().unwrap();
        assert_eq!(drained.len(), 1);
        let drained = drained.pop().unwrap();
        assert_eq!(drained.ticket, load);
        assert!(matches!(
            drained.result,
            Ok(DiskReply::PlayerLoaded {
                uuid: 123,
                player: None
            })
        ));
    }

    #[test]
    fn worker_refuses_incomplete_generation_status_until_exact_full_record_exists() {
        use morecore_nbt::{ReadLimits, read_named, write_named};
        use morecore_world::{
            anvil::{Compression, RegionFile, RegionPos},
            chunk_nbt::{ChunkNbt, ChunkNbtError},
        };

        // Valid NBT, right location and version; the only admission blocker is
        // the incomplete status. Do not treat it as either missing or playable.
        let f = Fixture::new();
        let dim = Dimension::Overworld;
        let pos = ChunkPos::new(-1, -1);
        let generator = generator();
        let world = WorldDisk::open(&f.0).unwrap();
        drop(world);
        fs::create_dir_all(f.0.join("region")).unwrap();
        let region = RegionPos::from_chunk(pos);
        let path = f.0.join("region").join(region.file_name());
        let full = ChunkNbt::from_chunk(generator.generate(pos)).encode().unwrap();
        let (name, mut document) = read_named(&mut full.as_slice(), ReadLimits::default()).unwrap();
        document.insert("Status", "minecraft:noise");
        let mut partial = Vec::new();
        write_named(&mut partial, &name, &document).unwrap();
        let mut file = RegionFile::open_or_create(&path, region).unwrap();
        file.write_chunk(pos, Compression::Uncompressed, 123, &partial)
            .unwrap();
        drop(file);
        let before = fs::read(&path).unwrap();

        let probe = || DiskWork::ProbeSavedTerrain {
            pos,
            dimension: dim,
            default_biome: generator.settings().biome,
        };
        let pregen = || DiskWork::PregenChunk {
            pos,
            generator: Arc::clone(&generator),
        };
        let load = || DiskWork::LoadChunk {
            pos,
            dimension: dim,
            default_biome: generator.settings().biome,
        };
        let call = |io: &mut StorageIo, work| {
            let ticket = io.submit(work).map_err(|e| e.why).unwrap();
            let done = io.wait().unwrap();
            assert_eq!(done.ticket, ticket);
            done.result
        };
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        for work in [probe(), load(), pregen()] {
            let Err(DiskFailure {
                error:
                    WorldDiskError::Chunk(ChunkNbtError::Invalid("Status (only full chunks are supported)")),
                work: returned,
            }) = call(&mut io, work)
            else {
                panic!("partial generation must not pass the disk worker admission");
            };
            assert!(matches!(
                returned,
                DiskWork::ProbeSavedTerrain { pos: got, .. }
                    | DiskWork::LoadChunk { pos: got, .. }
                    | DiskWork::PregenChunk { pos: got, .. } if got == pos
            ));
        }
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read(&path).unwrap(), before);

        // Only this test fixture supplies a complete replacement offline.
        // The worker never promotes or overwrites the incomplete record.
        let mut file = RegionFile::open_for_update(&path, region).unwrap();
        file.write_chunk(pos, Compression::Uncompressed, 124, &full)
            .unwrap();
        drop(file);
        let complete = fs::read(&path).unwrap();
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        assert!(matches!(
            call(&mut io, probe()),
            Ok(DiskReply::SavedTerrain { pos: got, dimension, present: true })
                if got == pos && dimension == dim
        ));
        assert!(matches!(
            call(&mut io, load()),
            Ok(DiskReply::Chunk { pos: got, chunk: Some(saved) })
                if got == pos && saved.has_disk_revision()
        ));
        assert!(matches!(
            call(&mut io, pregen()),
            Ok(DiskReply::Pregen { created: false })
        ));
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read(path).unwrap(), complete);
    }

    #[test]
    fn typed_saved_terrain_probe_returns_missing_present_wrong_dimension_and_corruption() {
        let f = Fixture::new();
        let dim = Dimension::Overworld;
        let present = ChunkPos::new(-1, 0);
        let missing = ChunkPos::new(-2, 0);
        let corrupt = ChunkPos::new(0, 0);
        let generator = generator();
        let mut world = WorldDisk::open(&f.0).unwrap();
        assert!(pregen_chunk(&mut world, present, &generator).unwrap());
        drop(world);
        let path = f.0.join("region/r.-1.0.mca");
        let before = fs::read(&path).unwrap();
        let broken = f.0.join("region/r.0.0.mca");
        fs::write(&broken, b"broken header").unwrap();

        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        let submit = |io: &mut StorageIo, pos, dimension| {
            let ticket = io
                .submit(DiskWork::ProbeSavedTerrain {
                    pos,
                    dimension,
                    default_biome: generator.settings().biome,
                })
                .map_err(|e| e.why)
                .unwrap();
            let completion = io.wait().unwrap();
            assert_eq!(completion.ticket, ticket);
            completion.result
        };
        for (pos, expected) in [(present, true), (missing, false)] {
            assert!(matches!(
                submit(&mut io, pos, dim),
                Ok(DiskReply::SavedTerrain { pos: got, dimension, present })
                    if got == pos && dimension == dim && present == expected
            ));
        }
        assert!(matches!(
            submit(&mut io, present, Dimension::Nether),
            Err(DiskFailure {
                error: WorldDiskError::WrongDimension {
                    actual: Dimension::Nether,
                    expected: Dimension::Overworld,
                },
                work: DiskWork::ProbeSavedTerrain { pos, dimension: Dimension::Nether, .. },
            }) if pos == present
        ));
        assert!(matches!(
            submit(&mut io, corrupt, dim),
            Err(DiskFailure {
                error: WorldDiskError::Io(_),
                work: DiskWork::ProbeSavedTerrain { pos, dimension, .. },
            }) if pos == corrupt && dimension == dim
        ));
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read(path).unwrap(), before);
        assert_eq!(fs::read(broken).unwrap(), b"broken header");
    }

    #[cfg(unix)]
    #[test]
    fn draining_transfer_preserves_needs_recovery_and_does_not_replace_marker() {
        use crate::game::{
            chest_fenced_job::FencedChestRecoveryReason,
            chest_journal_file::{prepare_pending, read_pending},
        };
        let f = Fixture::new();
        let mut io = StorageIo::start(f.0.clone(), 2).unwrap();
        // This fixture owns the root and has not queued any other writes.
        let prior = b"existing pending bytes";
        prepare_pending(&f.0.canonicalize().unwrap(), prior).unwrap();
        let transfer = io
            .submit(DiskWork::TransferChest(Box::new(missing_chest_request())))
            .map_err(|error| error.why)
            .unwrap();
        let load = io
            .submit(DiskWork::LoadPlayer(123))
            .map_err(|error| error.why)
            .unwrap();
        let results = io.finish().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].ticket, transfer);
        assert!(matches!(
            results[0].result,
            Ok(DiskReply::ChestTransfer(FencedChestOutcome::NeedsRecovery(
                FencedChestRecoveryReason::ExistingJournal
            )))
        ));
        assert_eq!(results[1].ticket, load);
        assert!(matches!(
            results[1].result,
            Ok(DiskReply::PlayerLoaded {
                uuid: 123,
                player: None
            })
        ));
        assert_eq!(
            read_pending(&f.0.canonicalize().unwrap()).unwrap().as_deref(),
            Some(prior.as_slice())
        );
    }

    #[test]
    fn pregen_creates_only_missing_slot_and_leaves_existing_region_bytes_intact() {
        let f = Fixture::new();
        let pos = ChunkPos::new(-1, 0);
        let generator = generator();
        let submit = |io: &mut StorageIo| {
            io.submit(DiskWork::PregenChunk {
                pos,
                generator: Arc::clone(&generator),
            })
            .map_err(|e| e.why)
            .unwrap()
        };
        let mut io = StorageIo::start(f.0.clone(), 2).unwrap();
        let ticket = submit(&mut io);
        let reply = io.wait().unwrap();
        assert_eq!(reply.ticket, ticket);
        assert!(matches!(reply.result, Ok(DiskReply::Pregen { created: true })));
        assert!(io.finish().unwrap().is_empty());
        let mut world = WorldDisk::open(&f.0).unwrap();
        let mut chunk = world
            .load_chunk(pos, OVERWORLD_MIN_Y, OVERWORLD_HEIGHT, generator.settings().biome)
            .unwrap()
            .unwrap();
        assert_eq!(
            chunk.chunk().block(0, 3, 0),
            generator.generate(pos).block(0, 3, 0)
        );
        let stone = morecore_data::BlockState::parse("minecraft:stone").unwrap();
        chunk.chunk_mut().set_block(0, 3, 0, stone);
        world.save_chunk(&mut chunk).unwrap();
        let path = f.0.join("region/r.-1.0.mca");
        let before = fs::read(&path).unwrap();

        // A fresh worker sees this persisted, edited world and does not regenerate the slot.
        drop(world);
        let mut io = StorageIo::start(f.0.clone(), 2).unwrap();
        let ticket = submit(&mut io);
        let reply = io.wait().unwrap();
        assert_eq!(reply.ticket, ticket);
        assert!(matches!(reply.result, Ok(DiskReply::Pregen { created: false })));
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn native_nether_fixture_worker_saves_one_missing_slot_and_reopens_without_neighbor_write() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_world::{
            Chunk,
            anvil::{RegionFile, RegionPos},
            chunk_nbt::ChunkNbt,
        };

        // Always create a new private root before attaching its worker; no
        // runtime/world import option grants this test access to other worlds.
        let root = std::env::temp_dir().join(format!(
            "morecore-native-nether-io-{:032x}",
            rand::random::<u128>()
        ));
        fs::create_dir(&root).unwrap();
        let f = Fixture(root);
        let dim = Dimension::Nether;
        let center = ChunkPos::new(-1, -16);
        let neighbor = ChunkPos::new(-2, -16);
        let region = RegionPos::from_chunk(center);
        assert_eq!(region, RegionPos::from_chunk(neighbor));
        let path = f.0.join("DIM-1/region").join(region.file_name());
        let biome = biome_by_name("nether_wastes").unwrap();

        let mut io = StorageIo::start_in_dimension(f.0.clone(), 1, dim).unwrap();
        let work = |io: &mut StorageIo, work| {
            let ticket = io.submit(work).map_err(|error| error.why).unwrap();
            let reply = io.wait().unwrap();
            assert_eq!(reply.ticket, ticket);
            reply.result
        };
        let request = || DiskWork::LoadChunk {
            pos: center,
            dimension: dim,
            default_biome: biome,
        };
        let mut existing = Chunk::new_in_dimension(neighbor, dim.min_y(), dim.height(), biome, dim);
        let marker = BlockState::default_of("blackstone").unwrap();
        assert_eq!(existing.set_block(1, 38, 1, marker), Some(BlockState::AIR));
        assert!(matches!(
            work(&mut io, DiskWork::SaveChunk(Box::new(StoredChunk::new(existing)))),
            Ok(DiskReply::ChunkSaved(saved)) if saved.chunk().pos() == neighbor && saved.has_disk_revision()
        ));
        let read_neighbor = || {
            RegionFile::open(&path, region)
                .unwrap()
                .read_chunk(neighbor)
                .unwrap()
                .unwrap()
        };
        let previous = read_neighbor();
        assert!(matches!(
            work(&mut io, request()),
            Ok(DiskReply::Chunk { pos, chunk: None }) if pos == center
        ));

        // This is test-owned scratch, not a production generation callback.
        let generated = crate::offline_nether_batch::stage_selected_nether_stages_preview(0, center, 2)
            .unwrap()
            .center;
        let expected = ChunkNbt::from_chunk(generated.clone()).encode().unwrap();
        assert!(matches!(
            work(&mut io, DiskWork::SaveChunk(Box::new(StoredChunk::new(generated.clone())))),
            Ok(DiskReply::ChunkSaved(saved)) if saved.chunk().pos() == center && saved.has_disk_revision()
        ));
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(read_neighbor(), previous);

        let mut restarted = StorageIo::start_in_dimension(f.0.clone(), 1, dim).unwrap();
        let Ok(DiskReply::Chunk {
            pos,
            chunk: Some(loaded),
        }) = work(&mut restarted, request())
        else {
            panic!("new storage owner must load the committed slot");
        };
        assert_eq!(pos, center);
        assert!(loaded.has_disk_revision());
        assert_eq!(loaded.chunk().dimension(), dim);
        assert_eq!(loaded.fixture_document().encode().unwrap(), expected);
        let fixture_magma = BlockState::default_of("magma_block").unwrap();
        assert_eq!(loaded.chunk().block(-11, 38, -245), fixture_magma);
        // Current saves encode terrain but do not persist calculated light.
        // Lighting on a new game session must be proved separately.
        assert!(!loaded.chunk().has_skylight());

        let durable = fs::read(&path).unwrap();
        assert!(matches!(
            work(&mut restarted, DiskWork::SaveChunk(Box::new(StoredChunk::new(generated)))),
            Err(DiskFailure {
                error: WorldDiskError::StaleChunk(got),
                work: DiskWork::SaveChunk(_),
            }) if got == center
        ));
        assert!(restarted.finish().unwrap().is_empty());
        assert_eq!(fs::read(&path).unwrap(), durable);
        assert_eq!(read_neighbor(), previous);
    }

    #[test]
    fn pregen_uses_workers_dimension_and_preserves_no_sky_on_load() {
        let f = Fixture::new();
        let dimension = Dimension::Nether;
        let pos = ChunkPos::new(0, -1);
        let generator = Arc::new(FlatGenerator::new_in_dimension(
            morecore_world::FlatSettings::default(),
            dimension.min_y(),
            dimension.height(),
            dimension,
        ));
        let mut io = StorageIo::start_in_dimension(f.0.clone(), 2, dimension).unwrap();
        for created in [true, false] {
            io.submit(DiskWork::PregenChunk {
                pos,
                generator: Arc::clone(&generator),
            })
            .map_err(|e| e.why)
            .unwrap();
            assert!(
                matches!(io.wait().unwrap().result, Ok(DiskReply::Pregen { created: got }) if got == created)
            );
        }
        io.finish().unwrap();
        let world_pos = f.0.join("DIM-1/region/r.0.-1.mca");
        assert!(world_pos.is_file());
        assert!(!f.0.join("region").exists());
        let mut world = WorldDisk::open_in_dimension(&f.0, dimension).unwrap();
        let chunk = world
            .load_chunk(
                pos,
                dimension.min_y(),
                dimension.height(),
                generator.settings().biome,
            )
            .unwrap()
            .unwrap();
        assert!(!chunk.chunk().has_skylight());
        assert_eq!(chunk.chunk().sky_light_at(0, 8, 0), 0);
        assert_eq!(chunk.chunk().sections().len(), 16);
    }

    #[test]
    fn managed_terrain_load_refuses_wrong_dimension_and_uses_native_height() {
        let f = Fixture::new();
        let dim = Dimension::Nether;
        let pos = ChunkPos::new(0, -1);
        let generator = Arc::new(FlatGenerator::new_in_dimension(
            morecore_world::FlatSettings::default(),
            dim.min_y(),
            dim.height(),
            dim,
        ));
        let biome = generator.settings().biome;
        let mut io = StorageIo::start_in_dimension(f.0.clone(), 1, dim).unwrap();
        io.submit(DiskWork::PregenChunk { pos, generator })
            .map_err(|e| e.why)
            .unwrap();
        assert!(matches!(
            io.wait().unwrap().result,
            Ok(DiskReply::Pregen { created: true })
        ));
        let path = f.0.join("DIM-1/region/r.0.-1.mca");
        let before = fs::read(&path).unwrap();
        let ticket = io
            .submit(DiskWork::LoadChunk {
                pos,
                dimension: Dimension::Overworld,
                default_biome: biome,
            })
            .map_err(|e| e.why)
            .unwrap();
        let reply = io.wait().unwrap();
        assert_eq!(reply.ticket, ticket);
        assert!(matches!(reply.result, Err(DiskFailure {
            error: WorldDiskError::WrongDimension { actual: Dimension::Overworld, expected: Dimension::Nether },
            work: DiskWork::LoadChunk { pos: got, dimension: Dimension::Overworld, .. },
        }) if got == pos));
        io.submit(DiskWork::LoadChunk {
            pos,
            dimension: dim,
            default_biome: biome,
        })
        .map_err(|e| e.why)
        .unwrap();
        let Ok(DiskReply::Chunk {
            pos: got,
            chunk: Some(chunk),
        }) = io.wait().unwrap().result
        else {
            panic!("native terrain not loaded");
        };
        assert_eq!(got, pos);
        assert_eq!(
            (
                chunk.chunk().dimension(),
                chunk.chunk().min_y(),
                chunk.chunk().height()
            ),
            (dim, dim.min_y(), dim.height())
        );
        assert!(!chunk.chunk().has_skylight());
        assert_eq!(fs::read(path).unwrap(), before);
        assert!(!f.0.join("region").exists());
    }

    #[test]
    fn pregen_restore_probe_distinguishes_exact_saved_chunk_from_adjacent_and_other_dimension() {
        let f = Fixture::new();
        let uuid = 123;
        // Just west of the boundary: truncating the coordinate would probe the wrong chunk.
        let position = [-16.125, 64.0, 0.25];
        let exact = ChunkPos::new(-2, 0);
        let adjacent = ChunkPos::new(-1, 0);
        let saved = PlayerData::new(
            uuid,
            position,
            [0.0, 0.0],
            morecore_types::GameMode::Survival,
            Dimension::Overworld.key(),
        );
        let mut world = WorldDisk::open(&f.0).unwrap();
        world.save_player(&saved).unwrap();
        assert!(pregen_chunk(&mut world, adjacent, &generator()).unwrap());
        drop(world);
        let nether_generator = FlatGenerator::new_in_dimension(
            morecore_world::FlatSettings::default(),
            Dimension::Nether.min_y(),
            Dimension::Nether.height(),
            Dimension::Nether,
        );
        let mut nether = WorldDisk::open_in_dimension(&f.0, Dimension::Nether).unwrap();
        assert!(pregen_chunk(&mut nether, exact, &nether_generator).unwrap());
        drop(nether);
        let player_path =
            f.0.join(format!("playerdata/{}.dat", crate::profile::uuid_string(uuid)));
        let terrain_path = f.0.join("region/r.-1.0.mca");
        let before = fs::read(&player_path).unwrap();
        let terrain_before = fs::read(&terrain_path).unwrap();

        // Both actual reads use the existing bounded worker and return typed tickets.
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        let ticket = io.submit(DiskWork::LoadPlayer(uuid)).map_err(|e| e.why).unwrap();
        let got = io.wait().unwrap();
        assert_eq!(got.ticket, ticket);
        let Ok(DiskReply::PlayerLoaded {
            uuid: loaded,
            player: Some(record),
        }) = got.result
        else {
            panic!("saved player missing");
        };
        assert_eq!(loaded, uuid);
        assert_eq!(record.position, position);
        assert_eq!(record.dimension, Dimension::Overworld.key());
        let target = ChunkPos::from_block_coords(record.position[0], record.position[2]);
        assert_eq!(target, exact);
        let probe = |io: &mut StorageIo, pos| {
            let ticket = io
                .submit(DiskWork::LoadChunk {
                    pos,
                    dimension: Dimension::Overworld,
                    default_biome: generator().settings().biome,
                })
                .map_err(|e| e.why)
                .unwrap();
            let done = io.wait().unwrap();
            assert_eq!(done.ticket, ticket);
            let Ok(DiskReply::Chunk { chunk: record, .. }) = done.result else {
                panic!("unexpected terrain reply");
            };
            record.is_some()
        };
        assert!(probe(&mut io, adjacent));
        assert!(!probe(&mut io, target));
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read(&player_path).unwrap(), before);
        assert_eq!(fs::read(&terrain_path).unwrap(), terrain_before);

        let mut world = WorldDisk::open(&f.0).unwrap();
        assert!(pregen_chunk(&mut world, exact, &generator()).unwrap());
        drop(world);
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        assert!(probe(&mut io, target));
        assert!(io.finish().unwrap().is_empty());
        assert_eq!(fs::read(&player_path).unwrap(), before);
    }

    #[test]
    fn pregen_checks_generator_geometry_before_reporting_an_existing_slot() {
        let f = Fixture::new();
        let pos = ChunkPos::new(0, 0);
        let mut world = WorldDisk::open(&f.0).unwrap();
        assert!(pregen_chunk(&mut world, pos, &generator()).unwrap());
        let file = f.0.join("region/r.0.0.mca");
        let before = fs::read(&file).unwrap();

        let nether = FlatGenerator::new_in_dimension(
            morecore_world::FlatSettings::default(),
            0,
            256,
            Dimension::Nether,
        );
        assert!(matches!(
            pregen_chunk(&mut world, pos, &nether),
            Err(WorldDiskError::WrongDimension {
                actual: Dimension::Nether,
                expected: Dimension::Overworld
            })
        ));
        let short = FlatGenerator::new(morecore_world::FlatSettings::default(), -64, 128);
        assert!(matches!(pregen_chunk(&mut world, pos, &short),
            Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidInput));
        let unused = ChunkPos::new(64, 64);
        assert!(pregen_chunk(&mut world, unused, &short).is_err());
        assert!(!f.0.join("region/r.2.2.mca").exists());
        assert!(!pregen_chunk(&mut world, pos, &generator()).unwrap());
        assert_eq!(fs::read(file).unwrap(), before);
    }

    #[test]
    fn pregen_reports_corruption_and_returns_original_work() {
        let f = Fixture::new();
        let mut io = StorageIo::start(f.0.clone(), 2).unwrap();
        let pos = ChunkPos::new(0, 0);
        fs::create_dir(f.0.join("region")).unwrap();
        let broken = f.0.join("region/r.0.0.mca");
        fs::write(&broken, b"broken header").unwrap();
        let generator = generator();
        io.submit(DiskWork::PregenChunk {
            pos,
            generator: Arc::clone(&generator),
        })
        .map_err(|e| e.why)
        .unwrap();
        let reply = io.wait().unwrap();
        match reply.result {
            Err(DiskFailure {
                error: WorldDiskError::Io(error),
                work:
                    DiskWork::PregenChunk {
                        pos: returned_pos,
                        generator: returned_generator,
                    },
            }) => {
                assert_eq!(error.kind(), io::ErrorKind::InvalidData);
                assert_eq!(returned_pos, pos);
                assert!(Arc::ptr_eq(&returned_generator, &generator));
            }
            _ => panic!("a corrupt region is not a missing chunk"),
        }
        assert_eq!(fs::read(broken).unwrap(), b"broken header");
    }

    #[test]
    fn pregen_does_not_replace_malformed_chunk_payload_in_a_healthy_region() {
        use morecore_world::anvil::{Compression, RegionFile, RegionPos};

        let f = Fixture::new();
        let broken = ChunkPos::new(-1, -1);
        let missing = ChunkPos::new(-2, -1);
        let region = RegionPos::from_chunk(broken);
        assert_eq!(region, RegionPos::from_chunk(missing));
        let path = f.0.join("region").join(region.file_name());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Anvil framing and the sector map are valid; only the target's
        // uncompressed NBT is malformed, not the neighboring empty slot.
        let mut file = RegionFile::open_or_create(&path, region).unwrap();
        file.write_chunk(broken, Compression::Uncompressed, 123, &[0, 1, 2])
            .unwrap();
        let broken_record = file.read_chunk(broken).unwrap().unwrap();
        assert!(file.read_chunk(missing).unwrap().is_none());
        drop(file);
        let original = fs::read(&path).unwrap();

        let generator = generator();
        let submit = |io: &mut StorageIo, pos| {
            let ticket = io
                .submit(DiskWork::PregenChunk {
                    pos,
                    generator: Arc::clone(&generator),
                })
                .map_err(|error| error.why)
                .unwrap();
            let reply = io.wait().unwrap();
            assert_eq!(reply.ticket, ticket);
            reply.result
        };
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        assert!(matches!(
            submit(&mut io, broken),
            Err(DiskFailure {
                error: WorldDiskError::Chunk(_),
                work: DiskWork::PregenChunk { pos, generator: returned },
            }) if pos == broken && Arc::ptr_eq(&returned, &generator)
        ));
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(matches!(
            submit(&mut io, missing),
            Ok(DiskReply::Pregen { created: true })
        ));
        assert!(io.finish().unwrap().is_empty());

        let mut file = RegionFile::open(&path, region).unwrap();
        assert_eq!(file.read_chunk(broken).unwrap().unwrap(), broken_record);
        assert!(file.read_chunk(missing).unwrap().is_some());
        drop(file);
        let durable = fs::read(&path).unwrap();

        let mut restarted = StorageIo::start(f.0.clone(), 1).unwrap();
        assert!(matches!(
            submit(&mut restarted, missing),
            Ok(DiskReply::Pregen { created: false })
        ));
        assert!(matches!(
            submit(&mut restarted, broken),
            Err(DiskFailure {
                error: WorldDiskError::Chunk(_),
                work: DiskWork::PregenChunk { pos, .. },
            }) if pos == broken
        ));
        assert!(restarted.finish().unwrap().is_empty());
        assert_eq!(fs::read(&path).unwrap(), durable);
    }

    #[test]
    fn write_failure_returns_the_original_save_request() {
        let f = Fixture::new();
        let mut io = StorageIo::start(f.0.clone(), 2).unwrap();
        fs::write(f.0.join("playerdata"), b"not a directory").unwrap();
        let player = PlayerData::new(
            54,
            [3.0, 4.0, 5.0],
            [1.0, 2.0],
            morecore_types::GameMode::Creative,
            "minecraft:overworld",
        );
        let ticket = io
            .submit(DiskWork::SavePlayer(Box::new(player)))
            .map_err(|e| e.why)
            .unwrap();
        let replies = io.finish().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].ticket, ticket);
        match &replies[0].result {
            Err(DiskFailure {
                work: DiskWork::SavePlayer(original),
                ..
            }) => {
                assert_eq!(original.uuid(), 54);
                assert_eq!(original.position, [3.0, 4.0, 5.0]);
            }
            _ => panic!("write failure did not return the original snapshot"),
        }
    }

    #[test]
    fn shutdown_refuses_success_with_missing_world_io_completion() {
        let (tx, rx) = crossbeam_channel::bounded::<Job>(2);
        let (events, done) = crossbeam_channel::unbounded();
        let join = std::thread::spawn(move || {
            let (ticket, _) = rx.recv().unwrap();
            assert!(
                events
                    .send(Completion {
                        ticket,
                        result: Ok(DiskReply::PlayerLoaded {
                            uuid: 123,
                            player: None
                        }),
                    })
                    .is_ok()
            );
            // Clean worker exit without acknowledging the second accepted request.
            let _ = rx.recv().unwrap();
        });
        let mut io = StorageIo {
            tx: Some(tx),
            done,
            join: Some(join),
            next: 0,
            pending: 0,
            capacity: 2,
        };
        let first = io.submit(DiskWork::LoadPlayer(123)).map_err(|e| e.why).unwrap();
        let second = io.submit(DiskWork::LoadPlayer(456)).map_err(|e| e.why).unwrap();
        assert_ne!(first, second);
        let error = io
            .finish()
            .err()
            .expect("drain cannot acknowledge a missing completion");
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(error.to_string().contains("expected 2, received 1"));
    }

    #[test]
    fn shutdown_requires_exact_ticket_sequence_across_wrap() {
        for duplicate in [false, true] {
            let (tx, rx) = crossbeam_channel::bounded::<Job>(3);
            let (events, done) = crossbeam_channel::unbounded();
            let join = std::thread::spawn(move || {
                let (consumed, _) = rx.recv().unwrap();
                events
                    .send(Completion {
                        ticket: consumed,
                        result: Ok(DiskReply::Saved),
                    })
                    .unwrap();
                let (first_pending, _) = rx.recv().unwrap();
                events
                    .send(Completion {
                        ticket: first_pending,
                        result: Ok(DiskReply::Saved),
                    })
                    .unwrap();
                let (second_pending, _) = rx.recv().unwrap();
                let ticket = if duplicate { first_pending } else { second_pending };
                events
                    .send(Completion {
                        ticket,
                        result: Ok(DiskReply::Saved),
                    })
                    .unwrap();
            });
            let mut io = StorageIo {
                tx: Some(tx),
                done,
                join: Some(join),
                next: Ticket::MAX - 1,
                pending: 0,
                capacity: 3,
            };
            for uuid in [11, 12, 13] {
                let data = PlayerData::new(
                    uuid,
                    [1.0, 4.0, 0.0],
                    [0.0; 2],
                    morecore_types::GameMode::Creative,
                    "minecraft:overworld",
                );
                io.submit(DiskWork::SavePlayer(Box::new(data)))
                    .map_err(|e| e.why)
                    .unwrap();
            }
            assert_eq!(io.wait().unwrap().ticket, Ticket::MAX - 1);
            let result = io.finish();
            if duplicate {
                assert!(result.err().unwrap().to_string().contains("expected ticket 0"));
            } else {
                let tickets: Vec<_> = result.unwrap().iter().map(|reply| reply.ticket).collect();
                assert_eq!(tickets, [Ticket::MAX, 0]);
            }
        }
    }

    #[test]
    fn pending_budget_includes_completed_results_and_shutdown_drains_writes() {
        let f = Fixture::new();
        let mut io = StorageIo::start(f.0.clone(), 1).unwrap();
        let put = |io: &mut StorageIo| io.submit(DiskWork::LoadPlayer(123)).map_err(|e| e.why);
        let first = put(&mut io).unwrap();
        assert_eq!(put(&mut io), Err(SubmitFailure::Busy));
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match io.poll() {
                Ok(out) => {
                    assert_eq!(out.ticket, first);
                    assert!(matches!(
                        out.result,
                        Ok(DiskReply::PlayerLoaded {
                            uuid: 123,
                            player: None
                        })
                    ));
                    break;
                }
                Err(TryRecvError::Empty) if Instant::now() < deadline => std::thread::yield_now(),
                Err(e) => panic!("worker did not complete: {e}"),
            }
        }
        let player = PlayerData::new(
            123,
            [2.0, 4.0, 6.0],
            [45.0, 3.0],
            morecore_types::GameMode::Creative,
            "minecraft:overworld",
        );
        let ticket = io
            .submit(DiskWork::SavePlayer(Box::new(player)))
            .map_err(|e| e.why)
            .unwrap();
        let replies = io.finish().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].ticket, ticket);
        assert!(matches!(
            replies[0].result,
            Ok(DiskReply::PlayerSaved { uuid: 123 })
        ));
        assert_eq!(
            WorldDisk::open(&f.0)
                .unwrap()
                .load_player(123)
                .unwrap()
                .unwrap()
                .position,
            [2.0, 4.0, 6.0]
        );
    }
}
