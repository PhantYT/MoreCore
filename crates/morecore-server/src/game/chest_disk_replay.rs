//! Offline-only adapter from a validated pending chest journal to durable participant storage.
//!
//! This library function does not acquire a world lock or run on startup. The caller must own
//! an exclusive lease over the trusted world root, journal, dimension and shared playerdata;
//! no game, other tool, or runtime writer may access them during recovery. Digest equality is
//! not authorization to replay an untrusted marker. The marker must have been prepared locally
//! from a validated, item-conserving transfer; a journal carries before digests, not the full
//! before images needed to independently authorize arbitrary recovered payloads.

use std::{io, path::PathBuf};

use morecore_world::chunk_nbt::ChunkNbt;

use super::chest_journal_file::{clear_pending, pending_digest, read_pending, sync_pending};
use super::chest_journal_record::{JournalError, JournalRecord};
use super::chest_recovery::{ParticipantRevision, RevisionDigest};
use super::chest_replay::{
    ChestReplayBackend, ObservedRevisions, Participant, ReplayError, ReplayOutcome, replay_recovery,
};
use super::playerdata::{
    self, PlayerData, read_persisted_inventory_image, replace_persisted_inventory_image,
};
use super::world_disk::{WorldDisk, WorldDiskError};

#[derive(Debug, thiserror::Error)]
pub enum OfflineReplayError {
    #[error("I/O error accessing the pending chest journal: {0}")]
    JournalIo(#[from] io::Error),
    #[error("no pending chest journal at the selected world root")]
    MissingMarker,
    #[error("the pending chest journal no longer matches the expected marker")]
    ChangedMarker,
    #[error("invalid pending chest journal: {0}")]
    InvalidJournal(#[from] JournalError),
    #[error("the pending chest journal targets another dimension")]
    WrongDimension,
    #[error("the journal's post-images are not supported for these participants")]
    InvalidImage,
    #[error("chest participant error: {0}")]
    Chest(#[from] WorldDiskError),
    #[error("player participant error: {0}")]
    Player(#[from] playerdata::Error),
}

struct DiskReplay<'a> {
    world: &'a mut WorldDisk,
    playerdata_dir: PathBuf,
    record: JournalRecord,
    expected_marker: RevisionDigest,
    default_biome: u16,
}

impl ChestReplayBackend for DiskReplay<'_> {
    type Error = OfflineReplayError;

    fn observe(&mut self) -> Result<ObservedRevisions, Self::Error> {
        let dim = self.world.dimension();
        let chest = self.world.read_retained_chest_image(
            self.record.pos,
            dim.min_y(),
            dim.height(),
            self.default_biome,
        )?;
        let player = read_persisted_inventory_image(&self.playerdata_dir, self.record.player_uuid)?;
        Ok(ObservedRevisions {
            chest: pending_digest(&chest),
            player: pending_digest(&player),
        })
    }

    fn write_and_sync(
        &mut self,
        participant: Participant,
        revision: ParticipantRevision,
    ) -> Result<(), Self::Error> {
        match participant {
            Participant::Chest => {
                let dim = self.world.dimension();
                self.world.replace_retained_chest_image(
                    self.record.pos,
                    dim.min_y(),
                    dim.height(),
                    self.default_biome,
                    revision.before,
                    self.record.chunk_nbt(),
                )?;
            }
            Participant::Player => {
                replace_persisted_inventory_image(
                    &self.playerdata_dir,
                    self.record.player_uuid,
                    revision.before,
                    self.record.player_nbt(),
                )?;
            }
        }
        Ok(())
    }

    fn clear_completed_marker(&mut self) -> Result<(), Self::Error> {
        if clear_pending(self.world.root(), self.expected_marker)? {
            Ok(())
        } else {
            Err(OfflineReplayError::ChangedMarker)
        }
    }
}

/// Continue the exact pending journal under the caller's offline exclusive world lease.
///
/// Compare the expected marker digest, decode the journal, and validate both candidate
/// document identities and supported layouts before calling any participant read or write.
/// Existing disk helpers separately reject out-of-scope changes relative to the exact before
/// images. A malformed record, conflict, or I/O error is never reported as completion. In
/// particular, failure syncing after a rename or marker removal is an error (the caller must
/// reopen under the same lease to resolve the uncertain disk state).
pub fn replay_pending_chest_transfer(
    world: &mut WorldDisk,
    expected_marker: RevisionDigest,
    default_biome: u16,
) -> Result<ReplayOutcome, ReplayError<OfflineReplayError>> {
    let parse = || -> Result<JournalRecord, OfflineReplayError> {
        let bytes = read_pending(world.root())?.ok_or(OfflineReplayError::MissingMarker)?;
        if pending_digest(&bytes) != expected_marker {
            return Err(OfflineReplayError::ChangedMarker);
        }
        let record = JournalRecord::decode(&bytes)?;
        let dim = world.dimension();
        if record.dimension != dim {
            return Err(OfflineReplayError::WrongDimension);
        }
        let chest = ChunkNbt::decode_in_dimension(
            record.chunk_nbt(),
            record.pos.chunk(),
            dim.min_y(),
            dim.height(),
            default_biome,
            dim,
        )
        .map_err(WorldDiskError::from)?;
        let player = PlayerData::decode(record.player_nbt())?;
        if chest.retained_plain_chest(record.pos).is_none()
            || player.uuid() != record.player_uuid
            || player.dimension != dim.key()
            || !player.inventory_supported()
        {
            return Err(OfflineReplayError::InvalidImage);
        }
        // A prior prepare may have published the marker and then failed its directory
        // sync. Prove the exact marker durable before writing either participant.
        if !sync_pending(world.root(), expected_marker)? {
            return Err(OfflineReplayError::ChangedMarker);
        }
        Ok(record)
    };
    let record = parse().map_err(ReplayError::Backend)?;
    let chest = ParticipantRevision {
        before: record.chunk_before,
        after: record.chunk_after,
    };
    let player = ParticipantRevision {
        before: record.player_before,
        after: record.player_after,
    };
    let playerdata_dir = world.root().join("playerdata");
    replay_recovery(
        &mut DiskReplay {
            world,
            playerdata_dir,
            record,
            expected_marker,
            default_biome,
        },
        chest,
        player,
    )
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, path::Path};

    use morecore_data::{BlockState, biome_by_name, item_by_name};
    use morecore_nbt::{List, ReadLimits, read_named, write_named};
    use morecore_protocol::packets::play::ItemStack;
    use morecore_types::{BlockPos, Dimension, GameMode};
    use morecore_world::{
        Chunk,
        anvil::{Compression, RegionFile, RegionPos},
        chest_nbt::write_plain_chest,
    };

    use super::*;
    use crate::game::{
        chest_journal_file::prepare_pending,
        chest_prepare::{TransferSource, prepare_transfer},
    };

    const POS: BlockPos = BlockPos::new(1, 0, 1);
    const SECOND: BlockPos = BlockPos::new(3, 0, 1);
    const UUID: u128 = 123;

    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
                "morecore-chest-disk-replay-{:016x}",
                rand::random::<u64>()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stone(n: i32) -> Option<ItemStack> {
        Some(ItemStack::new(item_by_name("stone").unwrap(), n))
    }

    struct Fixture {
        dir: Directory,
        biome: u16,
        before_chest: Vec<u8>,
        before_player: Vec<u8>,
        record: JournalRecord,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = Directory::new();
            let world = WorldDisk::open(&dir.0).unwrap();
            let biome = biome_by_name("plains").unwrap();
            let mut chunk = Chunk::new(POS.chunk(), -64, 384, biome);
            let block = BlockState::parse("chest[facing=north,type=single]").unwrap();
            chunk.set_block(POS.x, POS.y, POS.z, block).unwrap();
            chunk.set_block(SECOND.x, SECOND.y, SECOND.z, block).unwrap();
            let mut chest_slots = [None; 27];
            chest_slots[2] = stone(62);
            let mut inventory = [None; 36];
            inventory[35] = stone(7);

            let raw = ChunkNbt::from_chunk(chunk).encode().unwrap();
            let (name, mut terrain) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
            terrain.insert(
                "block_entities",
                List::Compound(vec![
                    write_plain_chest(POS, &chest_slots).unwrap(),
                    write_plain_chest(SECOND, &[None; 27]).unwrap(),
                ]),
            );
            let mut before_chest = Vec::new();
            write_named(&mut before_chest, &name, &terrain).unwrap();
            let region_dir = world.root().join("region");
            fs::create_dir(&region_dir).unwrap();
            let region = RegionPos::from_chunk(POS.chunk());
            RegionFile::open_or_create(region_dir.join(region.file_name()), region)
                .unwrap()
                .write_chunk(POS.chunk(), Compression::Uncompressed, 10, &before_chest)
                .unwrap();

            let mut player = PlayerData::new(
                UUID,
                [1.5, 0.0, 1.5],
                [0.0, 0.0],
                GameMode::Survival,
                "minecraft:overworld",
            );
            player.inventory.set(44, stone(7));
            player.save(&world.root().join("playerdata")).unwrap();
            let before_player =
                read_persisted_inventory_image(&world.root().join("playerdata"), UUID).unwrap();

            let transfer = prepare_transfer(&inventory, &chest_slots, TransferSource::Player(35)).unwrap();
            let mut chest = ChunkNbt::decode(&before_chest, POS.chunk(), -64, 384, biome).unwrap();
            assert!(chest.replace_retained_plain_chest(POS, &transfer.chest_before, &transfer.chest_after));
            let mut player = PlayerData::decode(&before_player).unwrap();
            assert!(player.replace_plain_main_inventory(&transfer.player_before, &transfer.player_after));
            let record = JournalRecord::new(
                Dimension::Overworld,
                POS,
                UUID,
                pending_digest(&before_chest),
                pending_digest(&before_player),
                chest.encode().unwrap(),
                player.encode().unwrap(),
            )
            .unwrap();
            Self {
                dir,
                biome,
                before_chest,
                before_player,
                record,
            }
        }

        fn root(&self) -> &Path {
            &self.dir.0
        }

        fn world(&self) -> WorldDisk {
            WorldDisk::open(self.root()).unwrap()
        }

        fn publish(&self, bytes: &[u8]) -> RevisionDigest {
            prepare_pending(self.root(), bytes).unwrap();
            pending_digest(bytes)
        }

        fn raw_chest(&self, world: &mut WorldDisk) -> Vec<u8> {
            world
                .read_retained_chest_image(POS, -64, 384, self.biome)
                .unwrap()
        }

        fn raw_player(&self) -> Vec<u8> {
            read_persisted_inventory_image(&self.root().join("playerdata"), UUID).unwrap()
        }

        fn assert_before(&self, world: &mut WorldDisk) {
            assert_eq!(self.raw_chest(world), self.before_chest);
            assert_eq!(self.raw_player(), self.before_player);
        }
    }

    #[test]
    fn crash_after_chest_reopens_and_finishes_only_the_player() {
        let f = Fixture::new();
        let marker = f.record.encode().unwrap();
        let expected = f.publish(&marker);
        {
            let mut world = f.world();
            world
                .replace_retained_chest_image(
                    POS,
                    -64,
                    384,
                    f.biome,
                    f.record.chunk_before,
                    f.record.chunk_nbt(),
                )
                .unwrap();
            assert_eq!(f.raw_chest(&mut world), f.record.chunk_nbt());
            assert_eq!(f.raw_player(), f.before_player);
        }
        let mut world = f.world();
        assert_eq!(
            replay_pending_chest_transfer(&mut world, expected, f.biome).unwrap(),
            ReplayOutcome { synced_writes: 1 },
        );
        assert_eq!(f.raw_chest(&mut world), f.record.chunk_nbt());
        assert_eq!(f.raw_player(), f.record.player_nbt());
        assert_eq!(read_pending(world.root()).unwrap(), None);
        let document = ChunkNbt::decode(f.record.chunk_nbt(), POS.chunk(), -64, 384, f.biome).unwrap();
        assert_eq!(document.retained_plain_chest(SECOND), Some([None; 27]));
        assert!(matches!(
            replay_pending_chest_transfer(&mut world, expected, f.biome),
            Err(ReplayError::Backend(OfflineReplayError::MissingMarker))
        ));
    }

    #[test]
    fn crash_after_player_reopens_and_finishes_only_the_chest() {
        let f = Fixture::new();
        let marker = f.record.encode().unwrap();
        let expected = f.publish(&marker);
        replace_persisted_inventory_image(
            &f.root().join("playerdata"),
            UUID,
            f.record.player_before,
            f.record.player_nbt(),
        )
        .unwrap();
        let mut world = f.world();
        assert_eq!(f.raw_chest(&mut world), f.before_chest);
        assert_eq!(f.raw_player(), f.record.player_nbt());
        assert_eq!(
            replay_pending_chest_transfer(&mut world, expected, f.biome).unwrap(),
            ReplayOutcome { synced_writes: 1 },
        );
        assert_eq!(f.raw_chest(&mut world), f.record.chunk_nbt());
        assert_eq!(f.raw_player(), f.record.player_nbt());
        assert_eq!(read_pending(world.root()).unwrap(), None);
    }

    #[test]
    fn unrelated_player_change_is_a_conflict_and_keeps_marker_and_both_files() {
        let f = Fixture::new();
        let marker = f.record.encode().unwrap();
        let expected = f.publish(&marker);
        let mut world = f.world();
        let mut player = world.load_player(UUID).unwrap().unwrap();
        player.rotation[0] = 45.0;
        world.save_player(&player).unwrap();
        let external_player = f.raw_player();
        assert_ne!(external_player, f.before_player);
        assert!(matches!(
            replay_pending_chest_transfer(&mut world, expected, f.biome),
            Err(ReplayError::Conflict)
        ));
        assert_eq!(f.raw_player(), external_player);
        assert_eq!(f.raw_chest(&mut world), f.before_chest);
        assert_eq!(
            read_pending(world.root()).unwrap().as_deref(),
            Some(marker.as_slice())
        );
    }

    #[test]
    fn wrong_marker_dimension_or_malformed_record_never_rewrites() {
        let f = Fixture::new();
        let marker = b"not a valid journal";
        let expected = f.publish(marker);
        let mut world = f.world();
        assert!(matches!(
            replay_pending_chest_transfer(&mut world, [0; 32], f.biome),
            Err(ReplayError::Backend(OfflineReplayError::ChangedMarker))
        ));
        assert!(matches!(
            replay_pending_chest_transfer(&mut world, expected, f.biome),
            Err(ReplayError::Backend(OfflineReplayError::InvalidJournal(_)))
        ));
        assert_eq!(
            read_pending(world.root()).unwrap().as_deref(),
            Some(marker.as_slice())
        );
        f.assert_before(&mut world);

        let other = Fixture::new();
        let marker = other.record.encode().unwrap();
        let expected = other.publish(&marker);
        let mut nether = WorldDisk::open_in_dimension(other.root(), Dimension::Nether).unwrap();
        assert!(matches!(
            replay_pending_chest_transfer(&mut nether, expected, other.biome),
            Err(ReplayError::Backend(OfflineReplayError::WrongDimension))
        ));
        assert_eq!(
            read_pending(nether.root()).unwrap().as_deref(),
            Some(marker.as_slice())
        );
        other.assert_before(&mut other.world());
    }

    #[test]
    fn invalid_player_candidate_is_rejected_before_chest_write() {
        let f = Fixture::new();
        let mismatched = PlayerData::new(
            UUID + 1,
            [1.5, 0.0, 1.5],
            [0.0, 0.0],
            GameMode::Survival,
            "minecraft:overworld",
        );
        let marker = JournalRecord::new(
            Dimension::Overworld,
            POS,
            UUID,
            f.record.chunk_before,
            f.record.player_before,
            f.record.chunk_nbt().to_vec(),
            mismatched.encode().unwrap(),
        )
        .unwrap()
        .encode()
        .unwrap();
        let expected = f.publish(&marker);
        let mut world = f.world();
        assert!(matches!(
            replay_pending_chest_transfer(&mut world, expected, f.biome),
            Err(ReplayError::Backend(OfflineReplayError::InvalidImage))
        ));
        f.assert_before(&mut world);
        assert_eq!(
            read_pending(world.root()).unwrap().as_deref(),
            Some(marker.as_slice())
        );
    }
    const CRASH_TEST: &str = "game::chest_disk_replay::tests::real_process_kill_after_a_synced_participant";
    const CRASH_CHILD: &str = "MORECORE_TEST_CHEST_RECOVERY_CHILD_V1";
    const CRASH_GUARD: &str = ".chest-crash-owned";
    const CRASH_READY: &str = ".chest-crash-ready";

    fn crash_worker(token: &str) {
        use std::{io::Write, thread, time::Duration};

        let root = std::env::current_dir().unwrap().canonicalize().unwrap();
        let base = std::env::temp_dir().canonicalize().unwrap();
        assert_eq!(
            root.parent(),
            Some(base.as_path()),
            "not a disposable fixture parent"
        );
        assert!(
            root.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("morecore-chest-disk-replay-")),
            "not a disposable fixture directory"
        );
        assert_eq!(fs::read_to_string(root.join(CRASH_GUARD)).unwrap(), token);
        let (role, nonce) = token.split_once(':').unwrap();
        assert_eq!(nonce.len(), 32);
        assert!(nonce.bytes().all(|b| b.is_ascii_hexdigit()));

        let marker = read_pending(&root).unwrap().unwrap();
        let record = JournalRecord::decode(&marker).unwrap();
        assert_eq!(
            (record.dimension, record.pos, record.player_uuid),
            (Dimension::Overworld, POS, UUID)
        );
        assert!(sync_pending(&root, pending_digest(&marker)).unwrap());
        let mut world = WorldDisk::open(&root).unwrap();
        let biome = biome_by_name("plains").unwrap();
        let playerdata = root.join("playerdata");
        let (expected_chest, expected_player) = match role {
            "chest" => {
                world
                    .replace_retained_chest_image(
                        POS,
                        -64,
                        384,
                        biome,
                        record.chunk_before,
                        record.chunk_nbt(),
                    )
                    .unwrap();
                (record.chunk_after, record.player_before)
            }
            "player" | "both" => {
                if role == "both" {
                    world
                        .replace_retained_chest_image(
                            POS,
                            -64,
                            384,
                            biome,
                            record.chunk_before,
                            record.chunk_nbt(),
                        )
                        .unwrap();
                }
                replace_persisted_inventory_image(
                    &playerdata,
                    UUID,
                    record.player_before,
                    record.player_nbt(),
                )
                .unwrap();
                (
                    if role == "both" {
                        record.chunk_after
                    } else {
                        record.chunk_before
                    },
                    record.player_after,
                )
            }
            _ => panic!("invalid crash fixture participant"),
        };
        assert_eq!(
            pending_digest(&world.read_retained_chest_image(POS, -64, 384, biome).unwrap()),
            expected_chest
        );
        assert_eq!(
            pending_digest(&read_persisted_inventory_image(&playerdata, UUID).unwrap()),
            expected_player
        );
        assert_eq!(read_pending(&root).unwrap().as_deref(), Some(marker.as_slice()));
        let mut ready = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(CRASH_READY))
            .unwrap();
        ready.write_all(token.as_bytes()).unwrap();
        ready.sync_all().unwrap();
        drop(ready);

        // Stay alive so the parent cuts the process abruptly, never while a write
        // is still in progress. This is bounded even if the parent is interrupted.
        thread::sleep(Duration::from_secs(30));
        panic!("parent did not kill isolated recovery fixture");
    }

    struct CrashChild(std::process::Child);

    impl Drop for CrashChild {
        fn drop(&mut self) {
            if matches!(self.0.try_wait(), Ok(None)) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }

    #[test]
    fn real_process_kill_after_a_synced_participant() {
        use std::{
            os::unix::process::ExitStatusExt,
            process::{Command, Stdio},
            thread,
            time::{Duration, Instant},
        };

        if let Some(token) = std::env::var_os(CRASH_CHILD) {
            crash_worker(token.to_str().expect("invalid crash fixture token"));
            return;
        }

        for role in ["chest", "player", "both"] {
            let f = Fixture::new();
            let marker = f.record.encode().unwrap();
            let expected = f.publish(&marker);
            let token = format!("{role}:{:032x}", rand::random::<u128>());
            fs::write(f.root().join(CRASH_GUARD), &token).unwrap();
            let mut child = CrashChild(
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", CRASH_TEST])
                    .current_dir(f.root())
                    .env(CRASH_CHILD, &token)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            let end = Instant::now() + Duration::from_secs(15);
            loop {
                assert!(
                    child.0.try_wait().unwrap().is_none(),
                    "{role} child stopped before SIGKILL"
                );
                let ready = fs::read_to_string(f.root().join(CRASH_READY));
                if ready.is_ok_and(|content| content == token) {
                    break;
                }
                assert!(
                    Instant::now() < end,
                    "{role} child never reported its synced write"
                );
                thread::sleep(Duration::from_millis(10));
            }
            child.0.kill().unwrap();
            let stopped = child.0.wait().unwrap();
            assert_eq!(stopped.signal(), Some(9), "child must terminate by SIGKILL");

            let mut world = f.world();
            assert_eq!(
                read_pending(f.root()).unwrap().as_deref(),
                Some(marker.as_slice())
            );
            let (expected_chest, expected_player, synced_writes) = match role {
                "chest" => (f.record.chunk_nbt(), f.before_player.as_slice(), 1),
                "player" => (f.before_chest.as_slice(), f.record.player_nbt(), 1),
                "both" => (f.record.chunk_nbt(), f.record.player_nbt(), 0),
                _ => unreachable!(),
            };
            assert_eq!(f.raw_chest(&mut world), expected_chest);
            assert_eq!(f.raw_player(), expected_player);

            // With both writes already durable, recovery should only remove the
            // marker. Compare whole persisted files, not just decoded NBT.
            let participant_files = || {
                let playerpath = f
                    .root()
                    .join("playerdata")
                    .join(format!("{}.dat", crate::profile::uuid_string(UUID)));
                (
                    fs::read(f.root().join("region/r.0.0.mca")).unwrap(),
                    fs::read(playerpath).unwrap(),
                )
            };
            let complete_before_replay = (role == "both").then(participant_files);
            assert_eq!(
                replay_pending_chest_transfer(&mut world, expected, f.biome).unwrap(),
                ReplayOutcome { synced_writes }
            );
            if let Some(before) = complete_before_replay {
                assert_eq!(participant_files(), before);
            }

            let final_chest = f.raw_chest(&mut world);
            let final_player = f.raw_player();
            assert_eq!(final_chest, f.record.chunk_nbt());
            assert_eq!(final_player, f.record.player_nbt());
            assert_eq!(read_pending(f.root()).unwrap(), None);
            let chest = ChunkNbt::decode(&final_chest, POS.chunk(), -64, 384, f.biome).unwrap();
            let slots = chest.retained_plain_chest(POS).unwrap();
            assert_eq!(slots[0], stone(5));
            assert_eq!(slots[2], stone(64));
            assert_eq!(slots.iter().flatten().map(|stack| stack.count).sum::<i32>(), 69);
            assert_eq!(chest.retained_plain_chest(SECOND), Some([None; 27]));
            let player = PlayerData::decode(&final_player).unwrap();
            assert!((9..45).all(|slot| player.inventory.get(slot).is_none()));

            assert!(matches!(
                replay_pending_chest_transfer(&mut world, expected, f.biome),
                Err(ReplayError::Backend(OfflineReplayError::MissingMarker))
            ));
            assert_eq!(f.raw_chest(&mut world), final_chest);
            assert_eq!(f.raw_player(), final_player);
        }
    }
    mod cli_test;
}
