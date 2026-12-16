//! Synchronous retained-chest job for an exclusive background disk worker.
//!
//! The caller owns the world/marker/playerdata lease and must fence other writes
//! to these participants. A queued job is not an applied transaction. Nothing in
//! this module integrates with the server tick or updates live inventory.

use std::io;

use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

use super::{
    chest_disk_prepare::{OfflinePrepareError, prepare_disk_chest_transfer_checked},
    chest_disk_replay::{OfflineReplayError, replay_pending_chest_transfer},
    chest_journal_file::read_pending,
    chest_prepare::{TransferSource, prepare_transfer},
    chest_replay::{ReplayError, ReplayOutcome},
    world_disk::{PreparedChestAdoption, StoredChunk, WorldDisk, WorldDiskError},
};

pub struct FencedChestRequest {
    pub pos: BlockPos,
    pub uuid: u128,
    pub source: TransferSource,
    pub default_biome: u16,
    /// Window 0 slots 9..44, in order.
    pub expected_player: [Option<ItemStack>; 36],
    pub expected_chest: [Option<ItemStack>; 27],
}

#[derive(Debug)]
pub enum FencedChestOutcome {
    /// Both exact post-images and marker removal have been synced.
    Applied(ReplayOutcome),
    /// Validation rejected the request before publication, and no marker is present.
    RejectedNoJournal(OfflinePrepareError),
    /// Suspend conflicting writes; reopen and inspect under the same ownership policy.
    /// Even an absent marker does not conclusively resolve an ambiguous sync failure.
    NeedsRecovery(FencedChestRecoveryReason),
}

#[derive(Debug)]
pub enum FencedChestRecoveryReason {
    ExistingJournal,
    Inspect(io::Error),
    Prepare(OfflinePrepareError),
    Replay(ReplayError<OfflineReplayError>),
}

fn no_pending(world: &WorldDisk) -> Result<(), FencedChestRecoveryReason> {
    match read_pending(world.root()) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(FencedChestRecoveryReason::ExistingJournal),
        Err(error) => Err(FencedChestRecoveryReason::Inspect(error)),
    }
}

pub fn run_fenced_chest_job(world: &mut WorldDisk, request: FencedChestRequest) -> FencedChestOutcome {
    use FencedChestOutcome::{Applied, NeedsRecovery, RejectedNoJournal};

    if let Err(reason) = no_pending(world) {
        return NeedsRecovery(reason);
    }
    let marker = match prepare_disk_chest_transfer_checked(
        world,
        request.pos,
        request.uuid,
        request.source,
        request.default_biome,
        &request.expected_player,
        &request.expected_chest,
    ) {
        Ok(marker) => marker,
        // Classification hinges on the publication boundary, not on whether the
        // marker currently happens to be visible after a failed sync.
        Err(error @ OfflinePrepareError::Marker(_)) => {
            return NeedsRecovery(FencedChestRecoveryReason::Prepare(error));
        }
        Err(
            error @ (OfflinePrepareError::Chest(_)
            | OfflinePrepareError::Player(_)
            | OfflinePrepareError::UnsupportedImage
            | OfflinePrepareError::WrongDimension
            | OfflinePrepareError::NoTransfer
            | OfflinePrepareError::StaleSnapshots { .. }
            | OfflinePrepareError::Journal(_)),
        ) => match no_pending(world) {
            Ok(()) => return RejectedNoJournal(error),
            Err(reason) => return NeedsRecovery(reason),
        },
    };

    match replay_pending_chest_transfer(world, marker, request.default_biome) {
        Ok(outcome) => Applied(outcome),
        Err(error) => NeedsRecovery(FencedChestRecoveryReason::Replay(error)),
    }
}

/// A held live checkpoint cloned from the current holder, retaining its NBT template identity.
pub struct LiveChestWork {
    pub request: FencedChestRequest,
    pub checkpoint: StoredChunk,
}

/// Worker-built reconciliation proof. The runtime still has to verify its ticket and both
/// fenced live participants before updating any player, chunk, or viewers.
pub struct LiveChestReceipt {
    pub pos: BlockPos,
    pub uuid: u128,
    pub player_before: [Option<ItemStack>; 36],
    pub player_after: [Option<ItemStack>; 36],
    pub chest_after: [Option<ItemStack>; 27],
    pub adoption: PreparedChestAdoption,
}

pub enum LiveChestOutcome {
    Applied(Box<LiveChestReceipt>),
    RejectedNoJournal(LiveChestRejection),
    NeedsRecovery(LiveChestRecoveryReason),
}

#[derive(Debug)]
pub enum LiveChestRejection {
    NoTransfer,
    CheckpointMismatch,
    CheckpointRead(WorldDiskError),
    Fenced(OfflinePrepareError),
}

#[derive(Debug)]
pub enum LiveChestRecoveryReason {
    Fenced(FencedChestRecoveryReason),
    /// The transaction completed on disk; do not retry based on a missing receipt.
    CommittedReload(WorldDiskError),
    /// The transaction completed on disk but no safe adoption proof could be produced.
    CommittedWithoutProof,
}

/// Run only under the caller's exclusive world lease and participant fence. The queue's ticket
/// does not prove a live participant is still present or safe to update. This function does
/// not release the runtime fence, publish inventory, or retry a transfer.
pub fn run_live_fenced_chest_job(world: &mut WorldDisk, work: LiveChestWork) -> LiveChestOutcome {
    use LiveChestOutcome::{Applied, NeedsRecovery, RejectedNoJournal};
    let LiveChestWork { request, checkpoint } = work;
    if let Err(reason) = no_pending(world) {
        return NeedsRecovery(LiveChestRecoveryReason::Fenced(reason));
    }
    let Some(plan) = prepare_transfer(&request.expected_player, &request.expected_chest, request.source)
    else {
        return RejectedNoJournal(LiveChestRejection::NoTransfer);
    };
    let (pos, uuid, biome) = (request.pos, request.uuid, request.default_biome);
    let dimension = world.dimension();
    let load =
        |world: &mut WorldDisk| world.load_chunk(pos.chunk(), dimension.min_y(), dimension.height(), biome);
    match load(world) {
        Ok(Some(durable))
            if checkpoint.matches_retained_chest_checkpoint(&durable, pos, &plan.chest_before) => {}
        Ok(_) => return RejectedNoJournal(LiveChestRejection::CheckpointMismatch),
        Err(error) => return RejectedNoJournal(LiveChestRejection::CheckpointRead(error)),
    }

    match run_fenced_chest_job(world, request) {
        FencedChestOutcome::Applied(_) => {}
        FencedChestOutcome::RejectedNoJournal(error) => {
            return RejectedNoJournal(LiveChestRejection::Fenced(error));
        }
        FencedChestOutcome::NeedsRecovery(error) => {
            return NeedsRecovery(LiveChestRecoveryReason::Fenced(error));
        }
    }

    let saved = match load(world) {
        Ok(Some(saved)) => saved,
        Ok(None) => return NeedsRecovery(LiveChestRecoveryReason::CommittedWithoutProof),
        Err(error) => return NeedsRecovery(LiveChestRecoveryReason::CommittedReload(error)),
    };
    let Some(adoption) = StoredChunk::prepare_retained_chest_adoption(
        &checkpoint,
        &saved,
        pos,
        &plan.chest_before,
        &plan.chest_after,
    ) else {
        return NeedsRecovery(LiveChestRecoveryReason::CommittedWithoutProof);
    };
    Applied(Box::new(LiveChestReceipt {
        pos,
        uuid,
        player_before: plan.player_before,
        player_after: plan.player_after,
        chest_after: plan.chest_after,
        adoption,
    }))
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, path::PathBuf};

    use morecore_data::{BlockState, biome_by_name, item_by_name};
    use morecore_nbt::{List, ReadLimits, read_named, write_named};
    use morecore_types::{Dimension, GameMode};
    use morecore_world::{
        Chunk,
        anvil::{Compression, RegionFile, RegionPos},
        chest_nbt::write_plain_chest,
        chunk_nbt::ChunkNbt,
    };

    use super::*;
    use crate::game::{
        chest_journal_file::prepare_pending,
        playerdata::{PlayerData, read_persisted_inventory_image},
    };

    const POS: BlockPos = BlockPos::new(1, 0, 1);
    const UUID: u128 = 42;

    struct Directory(PathBuf);
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stone(n: i32) -> Option<ItemStack> {
        Some(ItemStack::new(item_by_name("stone").unwrap(), n))
    }

    fn fixture() -> (Directory, WorldDisk, FencedChestRequest) {
        let dir = Directory(std::env::temp_dir().canonicalize().unwrap().join(format!(
            "morecore-fenced-chest-job-{:016x}",
            rand::random::<u64>()
        )));
        fs::create_dir(&dir.0).unwrap();
        let world = WorldDisk::open(&dir.0).unwrap();
        let dim = Dimension::Overworld;
        let biome = biome_by_name("plains").unwrap();
        let mut chunk = Chunk::new(POS.chunk(), dim.min_y(), dim.height(), biome);
        chunk
            .set_block(
                POS.x,
                POS.y,
                POS.z,
                BlockState::parse("chest[facing=north,type=single]").unwrap(),
            )
            .unwrap();
        let mut expected_chest = [None; 27];
        expected_chest[2] = stone(62);
        let chunk = ChunkNbt::from_chunk(chunk).encode().unwrap();
        let (name, mut terrain) = read_named(&mut chunk.as_slice(), ReadLimits::trusted()).unwrap();
        terrain.insert(
            "block_entities",
            List::Compound(vec![write_plain_chest(POS, &expected_chest).unwrap()]),
        );
        let mut raw = Vec::new();
        write_named(&mut raw, &name, &terrain).unwrap();
        let region = RegionPos::from_chunk(POS.chunk());
        fs::create_dir(dir.0.join("region")).unwrap();
        RegionFile::open_or_create(dir.0.join("region").join(region.file_name()), region)
            .unwrap()
            .write_chunk(POS.chunk(), Compression::Uncompressed, 10, &raw)
            .unwrap();

        let mut player = PlayerData::new(UUID, [1.5, 0.0, 1.5], [0.0, 0.0], GameMode::Survival, dim.key());
        player.inventory.set(44, stone(7));
        player.save(&dir.0.join("playerdata")).unwrap();
        let expected_player = std::array::from_fn(|i| player.inventory.get(i + 9));
        (
            dir,
            world,
            FencedChestRequest {
                pos: POS,
                uuid: UUID,
                source: TransferSource::Player(35),
                default_biome: biome,
                expected_player,
                expected_chest,
            },
        )
    }

    fn observed(world: &mut WorldDisk, biome: u16) -> (Vec<u8>, Vec<u8>) {
        let dim = world.dimension();
        (
            world
                .read_retained_chest_image(POS, dim.min_y(), dim.height(), biome)
                .unwrap(),
            read_persisted_inventory_image(&world.root().join("playerdata"), UUID).unwrap(),
        )
    }

    #[test]
    fn commits_both_exact_post_images_and_removes_marker() {
        let (_dir, mut world, request) = fixture();
        let biome = request.default_biome;
        assert!(matches!(
            run_fenced_chest_job(&mut world, request),
            FencedChestOutcome::Applied(_)
        ));
        assert!(read_pending(world.root()).unwrap().is_none());
        let (chest, player) = observed(&mut world, biome);
        let dim = world.dimension();
        let chest = ChunkNbt::decode_in_dimension(&chest, POS.chunk(), dim.min_y(), dim.height(), biome, dim)
            .unwrap();
        let mut expected = [None; 27];
        expected[0] = stone(5);
        expected[2] = stone(64);
        assert_eq!(chest.retained_plain_chest(POS), Some(expected));
        let player = PlayerData::decode(&player).unwrap();
        assert!((9..=44).all(|slot| player.inventory.get(slot).is_none()));
    }

    #[test]
    fn stale_request_is_clean_and_keeps_participants_exact() {
        let (_dir, mut world, mut request) = fixture();
        let biome = request.default_biome;
        let before = observed(&mut world, biome);
        request.expected_chest[2] = stone(60);
        assert!(matches!(
            run_fenced_chest_job(&mut world, request),
            FencedChestOutcome::RejectedNoJournal(OfflinePrepareError::StaleSnapshots {
                chest: true,
                player: false
            })
        ));
        assert_eq!(observed(&mut world, biome), before);
        assert!(read_pending(world.root()).unwrap().is_none());
    }

    #[test]
    fn existing_corrupt_journal_needs_recovery_and_stays_untouched() {
        let (_dir, mut world, request) = fixture();
        let biome = request.default_biome;
        let before = observed(&mut world, biome);
        prepare_pending(world.root(), b"not a journal").unwrap();
        assert!(matches!(
            run_fenced_chest_job(&mut world, request),
            FencedChestOutcome::NeedsRecovery(FencedChestRecoveryReason::ExistingJournal)
        ));
        assert_eq!(observed(&mut world, biome), before);
        assert_eq!(
            read_pending(world.root()).unwrap().as_deref(),
            Some(&b"not a journal"[..])
        );
    }
    #[test]
    fn live_worker_receipt_can_only_reconcile_the_fenced_checkpoint() {
        use crate::game::storage_io::{DiskReply, DiskWork, StorageIo};

        let (dir, mut world, request) = fixture();
        let dim = world.dimension();
        let biome = request.default_biome;
        let checkpoint = world
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let independent = world
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let mut live = checkpoint.clone();
        let terrain = live.snapshot();
        drop(world);

        let mut io = StorageIo::start(dir.0.clone(), 1).unwrap();
        let ticket = io
            .submit(DiskWork::TransferChestLive(Box::new(LiveChestWork {
                request,
                checkpoint,
            })))
            .map_err(|error| error.why)
            .unwrap();
        let mut results = io.finish().unwrap();
        assert_eq!(results.len(), 1);
        let done = results.pop().unwrap();
        assert_eq!(done.ticket, ticket);
        let Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt))) = done.result else {
            panic!("expected a verified live receipt");
        };
        assert_eq!(
            (receipt.pos, receipt.uuid, receipt.adoption.pos()),
            (POS, UUID, POS)
        );
        assert_eq!(receipt.player_before[35], stone(7));
        assert!(receipt.player_after.iter().all(Option::is_none));
        assert_eq!(receipt.chest_after[0], stone(5));
        assert_eq!(receipt.chest_after[2], stone(64));
        assert!(
            !independent
                .clone()
                .apply_retained_chest_adoption(&receipt.adoption)
        );
        assert!(live.apply_retained_chest_adoption(&receipt.adoption));
        assert!(std::sync::Arc::ptr_eq(&terrain, &live.snapshot()));
        assert_eq!(live.retained_plain_chest(POS), Some(receipt.chest_after));
        assert!(read_pending(&dir.0).unwrap().is_none());
    }

    #[test]
    fn actual_guard_separates_committed_stale_and_recovery_receipts_from_an_ordinary_save() {
        use std::time::{Duration, Instant};

        use morecore_types::ChunkPos;

        use crate::game::{
            persistent_chunks::PersistentChunks, player_io::PlayerIo, region::Region, regions::Regionizer,
            storage_io::DiskReply, world::WorldInfo,
        };

        #[derive(Clone, Copy)]
        enum Case {
            Accepted,
            Stale,
            Recovery,
        }

        for case in [Case::Accepted, Case::Stale, Case::Recovery] {
            let (dir, mut world, request) = fixture();
            let dim = world.dimension();
            let biome = request.default_biome;
            let info = WorldInfo::flat_overworld(Default::default());
            assert_eq!(dim, info.dimension);
            let mut regions = Regionizer::<Region>::new(false);
            let mut terrain = PersistentChunks::start(&dir.0, dim, false).unwrap();
            let mut player = PlayerIo::start(&dir.0).unwrap();
            let unrelated = UUID + 1;
            let unrelated_pos = [32.5, 65.0, -0.5];
            player.queue_save(PlayerData::new(
                unrelated,
                unrelated_pos,
                [0.0; 2],
                GameMode::Survival,
                dim.key(),
            ));

            let checkpoint = world
                .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
                .unwrap()
                .unwrap();
            let mut retained = checkpoint.clone();
            let mut player_cache = request.expected_player;
            // Keep the submitted request unchanged; physically advance one of
            // its two snapshots before the worker gets the retained request.
            if let Case::Stale = case {
                let mut newer = world.load_player(UUID).unwrap().unwrap();
                newer.inventory.set(44, stone(6));
                world.save_player(&newer).unwrap();
            }
            let prior_marker = b"existing corrupt marker";
            if let Case::Recovery = case {
                prepare_pending(world.root(), prior_marker).unwrap();
            }
            let before = observed(&mut world, biome);
            let terrain_path = dir
                .0
                .join("region")
                .join(RegionPos::from_chunk(POS.chunk()).file_name());
            let profile_path = dir
                .0
                .join("playerdata")
                .join(format!("{}.dat", crate::profile::uuid_string(UUID)));
            let physical_before = (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap());
            drop(world);

            let ticket = terrain
                .try_submit_live_chest_transfer(Box::new(LiveChestWork { checkpoint, request }))
                .map_err(|error| error.why)
                .unwrap();
            let next_chunk = ChunkPos::new(1, 0);
            assert!(!terrain.preload_portal(next_chunk, &info).unwrap());
            assert!(!terrain.acknowledge_chest_adoption(ticket, true));
            let deadline = Instant::now() + Duration::from_secs(3);
            while !terrain.is_drained() {
                terrain.poll_completions(&mut regions, &info, 1).unwrap();
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(
                !terrain.acknowledge_chest_adoption(ticket, true),
                "unread completion"
            );
            assert!(!terrain.preload_portal(next_chunk, &info).unwrap());
            let completion = terrain.take_chest_completion().unwrap();
            assert_eq!(completion.ticket, ticket);
            assert!(terrain.take_chest_completion().is_none());
            let mut world = WorldDisk::open(&dir.0).unwrap();
            match (case, completion.result) {
                (Case::Accepted, Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt)))) => {
                    let after = observed(&mut world, biome);
                    assert_ne!(after.0, before.0);
                    assert_ne!(after.1, before.1);
                    assert!(read_pending(world.root()).unwrap().is_none());
                    assert!(!terrain.preload_portal(next_chunk, &info).unwrap());
                    assert!(!terrain.acknowledge_chest_adoption(ticket + 1, true));
                    assert_eq!(player_cache, receipt.player_before);
                    assert!(retained.apply_retained_chest_adoption(&receipt.adoption));
                    player_cache = receipt.player_after;
                    assert!(player_cache.iter().all(Option::is_none));
                    assert_eq!(retained.retained_plain_chest(POS), Some(receipt.chest_after));
                    assert!(terrain.acknowledge_chest_adoption(ticket, true));
                    assert!(!terrain.acknowledge_chest_adoption(ticket, true));
                    assert!(terrain.preload_portal(next_chunk, &info).unwrap());
                    terrain.finish(&mut regions, &info, 2).unwrap();
                }
                (
                    Case::Stale,
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::RejectedNoJournal(
                        LiveChestRejection::Fenced(OfflinePrepareError::StaleSnapshots {
                            chest: false,
                            player: true,
                        }),
                    ))),
                ) => {
                    assert_eq!(observed(&mut world, biome), before);
                    assert_eq!(
                        (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap()),
                        physical_before
                    );
                    assert!(read_pending(world.root()).unwrap().is_none());
                    assert!(!terrain.acknowledge_chest_adoption(ticket, true));
                    assert!(terrain.preload_portal(next_chunk, &info).unwrap());
                    terrain.finish(&mut regions, &info, 2).unwrap();
                }
                (
                    Case::Recovery,
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::NeedsRecovery(
                        LiveChestRecoveryReason::Fenced(FencedChestRecoveryReason::ExistingJournal),
                    ))),
                ) => {
                    assert_eq!(observed(&mut world, biome), before);
                    assert_eq!(
                        (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap()),
                        physical_before
                    );
                    assert_eq!(
                        read_pending(world.root()).unwrap().as_deref(),
                        Some(prior_marker.as_slice())
                    );
                    assert!(!terrain.acknowledge_chest_adoption(ticket, true));
                    assert!(!terrain.preload_portal(next_chunk, &info).unwrap());
                    assert!(
                        terrain
                            .finish(&mut regions, &info, 2)
                            .unwrap_err()
                            .to_string()
                            .contains("requires recovery")
                    );
                }
                _ => panic!("worker completion did not match the owned test case"),
            }

            // No guard or completion path has drained the unrelated save. Its
            // original coordinator still writes it when independently advanced.
            assert!(player.has_pending_writes());
            assert!(world.load_player(unrelated).unwrap().is_none());
            player.finish().unwrap();
            assert_eq!(
                world.load_player(unrelated).unwrap().unwrap().position,
                unrelated_pos
            );
        }
    }

    #[test]
    fn exact_fresh_checkpoint_survives_stale_terrain_and_unrelated_region_is_byte_stable() {
        use std::time::{Duration, Instant};

        use morecore_types::ChunkPos;

        use crate::game::{
            persistent_chunks::PersistentChunks,
            player_io::PlayerIo,
            region::Region,
            regions::Regionizer,
            storage_io::{Completion, DiskReply},
            world::WorldInfo,
        };

        fn receive(
            terrain: &mut PersistentChunks,
            regions: &mut Regionizer<Region>,
            info: &WorldInfo,
        ) -> Completion {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                terrain.poll_completions(regions, info, 1).unwrap();
                if let Some(done) = terrain.take_chest_completion() {
                    return done;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
        }

        let (dir, mut world, request) = fixture();
        let dim = world.dimension();
        let biome = request.default_biome;
        let info = WorldInfo::flat_overworld(Default::default());
        let mut regions = Regionizer::<Region>::new(false);
        let mut terrain = PersistentChunks::start(&dir.0, dim, false).unwrap();
        let mut player = PlayerIo::start(&dir.0).unwrap();
        let old = world
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();

        // Simulate a different physical Anvil revision in the owned
        // fixture without bypassing restrictions on editing retained chests.
        // Payload remains exact; the header timestamp alone invalidates CAS.
        let region = RegionPos::from_chunk(POS.chunk());
        let path = dir.0.join("region").join(region.file_name());
        let mut file = RegionFile::open_or_create(path, region).unwrap();
        let record = file.read_chunk(POS.chunk()).unwrap().unwrap();
        let morecore_world::anvil::ChunkPayload::Inline(data) = record.payload else {
            panic!("owned fixture must have an inline record");
        };
        file.write_chunk(POS.chunk(), record.compression, record.timestamp + 1, &data)
            .unwrap();
        drop(file);
        let other_pos = ChunkPos::new(-33, 0);
        let other_region = RegionPos::from_chunk(other_pos);
        assert_ne!(other_region, RegionPos::from_chunk(POS.chunk()));
        let mut other = StoredChunk::new(Chunk::new(other_pos, dim.min_y(), dim.height(), biome));
        world.save_chunk(&mut other).unwrap();

        // Let the real ordinary player worker durably advance non-inventory
        // fields before retry. Chest receipts must not silently roll them back.
        let mut ordinary = world.load_player(UUID).unwrap().unwrap();
        ordinary.rotation[0] = 45.0;
        player.queue_save(ordinary);
        let deadline = Instant::now() + Duration::from_secs(3);
        while player.has_pending_writes() {
            assert!(player.advance().unwrap().is_empty());
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let profile_path = dir
            .0
            .join("playerdata")
            .join(format!("{}.dat", crate::profile::uuid_string(UUID)));
        let terrain_path = dir
            .0
            .join("region")
            .join(RegionPos::from_chunk(POS.chunk()).file_name());
        let sentinel_path = dir.0.join("region").join(other_region.file_name());
        let sentinel = fs::read(&sentinel_path).unwrap();
        let before = (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap());
        let retry = FencedChestRequest {
            pos: request.pos,
            uuid: request.uuid,
            source: request.source,
            default_biome: request.default_biome,
            expected_player: request.expected_player,
            expected_chest: request.expected_chest,
        };
        let mut stale_cache = old.clone();
        let rejected = terrain
            .try_submit_live_chest_transfer(Box::new(LiveChestWork {
                request,
                checkpoint: old,
            }))
            .map_err(|error| error.why)
            .unwrap();
        let done = receive(&mut terrain, &mut regions, &info);
        assert_eq!(done.ticket, rejected);
        assert!(matches!(
            done.result,
            Ok(DiskReply::ChestTransferLive(LiveChestOutcome::RejectedNoJournal(
                LiveChestRejection::CheckpointMismatch,
            )))
        ));
        assert!(!terrain.acknowledge_chest_adoption(rejected, true));
        assert_eq!(
            (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap()),
            before
        );
        assert_eq!(fs::read(&sentinel_path).unwrap(), sentinel);
        assert!(read_pending(world.root()).unwrap().is_none());

        // Re-load the actual retained revision and retain its exact in-memory
        // provenance. Equal bytes loaded separately do not authorize adoption.
        let mut reloaded = WorldDisk::open(&dir.0).unwrap();
        let checkpoint = reloaded
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let mut fresh_cache = checkpoint.clone();
        let mut independent = reloaded
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let fresh_terrain = fresh_cache.snapshot();
        let mut player_cache = reloaded.load_player(UUID).unwrap().unwrap();
        let accepted = terrain
            .try_submit_live_chest_transfer(Box::new(LiveChestWork {
                request: retry,
                checkpoint,
            }))
            .map_err(|error| error.why)
            .unwrap();
        assert_ne!(accepted, rejected);
        let done = receive(&mut terrain, &mut regions, &info);
        assert_eq!(done.ticket, accepted);
        let Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt))) = done.result else {
            panic!("expected successful retry from a fresh retained checkpoint");
        };
        assert!(!stale_cache.apply_retained_chest_adoption(&receipt.adoption));
        assert!(!independent.apply_retained_chest_adoption(&receipt.adoption));
        assert!(!terrain.acknowledge_chest_adoption(rejected, true));
        assert!(fresh_cache.apply_retained_chest_adoption(&receipt.adoption));
        assert!(std::sync::Arc::ptr_eq(&fresh_terrain, &fresh_cache.snapshot()));
        assert!(!fresh_cache.apply_retained_chest_adoption(&receipt.adoption));
        // Compare before adopting the inventory; use the existing complete
        // player object so the ordinary update does not get replaced.
        assert_eq!(
            std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9)),
            receipt.player_before
        );
        for (i, &slot) in receipt.player_after.iter().enumerate() {
            player_cache.inventory.set(i + 9, slot);
        }
        assert_eq!(player_cache.rotation[0], 45.0);
        assert_eq!(reloaded.load_player(UUID).unwrap().unwrap().rotation[0], 45.0);
        assert_eq!(
            std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9)),
            receipt.player_after
        );
        assert_eq!(fresh_cache.retained_plain_chest(POS), Some(receipt.chest_after));
        assert!(terrain.acknowledge_chest_adoption(accepted, true));
        assert!(!terrain.acknowledge_chest_adoption(accepted, true));
        assert!(terrain.take_chest_completion().is_none());
        assert_eq!(fs::read(&sentinel_path).unwrap(), sentinel);
        assert!(read_pending(world.root()).unwrap().is_none());
        terrain.finish(&mut regions, &info, 2).unwrap();
        player.finish().unwrap();
    }

    #[test]
    fn actual_partial_adoption_quarantines_queued_overlapping_player_checkpoint() {
        use std::time::{Duration, Instant};

        use morecore_types::ChunkPos;

        use crate::game::{
            chest_fence::{CacheLane, ChestFence, FencePhase, FenceTarget, WriteOutcome},
            persistent_chunks::PersistentChunks,
            player_io::PlayerIo,
            region::Region,
            regions::Regionizer,
            storage_io::DiskReply,
            world::WorldInfo,
        };

        let (dir, mut world, request) = fixture();
        let dim = world.dimension();
        let biome = request.default_biome;
        let checkpoint = world
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let mut terrain_cache = checkpoint.clone();
        let mut stale_logout = world.load_player(UUID).unwrap().unwrap();
        let mut player_cache = world.load_player(UUID).unwrap().unwrap();
        assert_eq!(stale_logout.inventory.get(44), stone(7));
        stale_logout.rotation[0] = 90.0;
        let before = observed(&mut world, biome);
        let info = WorldInfo::flat_overworld(Default::default());
        let mut regions = Regionizer::<Region>::new(false);
        let mut terrain = PersistentChunks::start(&dir.0, dim, false).unwrap();
        let mut player = PlayerIo::start(&dir.0).unwrap();
        let unrelated = UUID + 1;
        let position = [36.5, 65.0, 0.0];
        player.queue_save(PlayerData::new(
            unrelated,
            position,
            [0.0; 2],
            GameMode::Survival,
            dim.key(),
        ));
        assert!(player.advance().unwrap().is_empty()); // Ordinary but independent worker job is admitted.
        assert!(player.has_pending_writes());

        let target = FenceTarget {
            player: request.uuid,
            chest: request.pos,
        };
        let mut lifecycle = ChestFence::default();
        let reservation = lifecycle.begin(target).unwrap();
        let (player_drained, terrain_drained) =
            (player.participant_is_drained(target.player), terrain.is_drained());
        assert!(lifecycle.may_submit(&reservation, player_drained, terrain_drained));
        assert!(!lifecycle.ordinary_admission_open());
        let ticket = terrain
            .try_submit_live_chest_transfer(Box::new(LiveChestWork { request, checkpoint }))
            .map_err(|error| error.why)
            .unwrap();
        let accepted = lifecycle
            .accepted(&reservation, player_drained, terrain_drained, ticket)
            .unwrap();
        assert_eq!(lifecycle.phase(), FencePhase::InFlight);
        assert!(!lifecycle.adopt(&accepted, CacheLane::Terrain, true));
        // Queue, but deliberately do not advance, an overlapping checkpoint.
        // The actors have no shared live fence yet: this owned test is the
        // caller responsible for not admitting or flushing this work.
        player.queue_save(stale_logout);
        assert!(player.has_pending_writes());
        assert!(!player.participant_is_drained(UUID));

        let deadline = Instant::now() + Duration::from_secs(3);
        let done = loop {
            terrain.poll_completions(&mut regions, &info, 1).unwrap();
            if let Some(done) = terrain.take_chest_completion() {
                break done;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(done.ticket, ticket);
        let Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt))) = done.result else {
            panic!("expected successful owned disk transfer");
        };
        assert_eq!((receipt.uuid, receipt.pos), (target.player, target.chest));
        assert_eq!(receipt.adoption.pos(), target.chest);
        assert!(!lifecycle.complete(&accepted, done.ticket + 1, WriteOutcome::Applied));
        assert!(lifecycle.complete(&accepted, done.ticket, WriteOutcome::Applied));
        assert_eq!(lifecycle.phase(), FencePhase::Adopting);
        assert!(!lifecycle.ordinary_admission_open());
        let terrain_adopted = terrain_cache.apply_retained_chest_adoption(&receipt.adoption);
        assert!(terrain_adopted);
        assert!(lifecycle.adopt(&accepted, CacheLane::Terrain, terrain_adopted));
        assert!(!lifecycle.adopt(&accepted, CacheLane::Terrain, terrain_adopted));
        assert!(!lifecycle.ordinary_admission_open());
        assert_eq!(terrain_cache.retained_plain_chest(POS), Some(receipt.chest_after));
        let next = ChunkPos::new(1, 0);
        assert!(!terrain.preload_portal(next, &info).unwrap());

        // The second cache has diverged; an exact snapshot check now fails.
        // Reporting false after only the first adoption cannot release the gate.
        player_cache.inventory.set(44, stone(6));
        let cache_before = std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9));
        let player_match = cache_before == receipt.player_before;
        assert!(!player_match);
        assert!(lifecycle.adopt(&accepted, CacheLane::Player, player_match));
        assert_eq!(lifecycle.phase(), FencePhase::Poisoned);
        assert!(!lifecycle.ordinary_admission_open());
        assert!(!lifecycle.adopt(&accepted, CacheLane::Player, true));
        assert!(!terrain.acknowledge_chest_adoption(ticket + 1, false));
        assert!(terrain.acknowledge_chest_adoption(ticket, false));
        assert!(!terrain.acknowledge_chest_adoption(ticket, true));
        assert!(!terrain.preload_portal(next, &info).unwrap());
        assert!(
            terrain
                .poll_completions(&mut regions, &info, 2)
                .unwrap_err()
                .to_string()
                .contains("requires recovery")
        );

        let mut reopened = WorldDisk::open(&dir.0).unwrap();
        let committed = observed(&mut reopened, biome);
        assert_ne!(committed.0, before.0);
        assert_ne!(committed.1, before.1);
        let terrain_path = dir
            .0
            .join("region")
            .join(RegionPos::from_chunk(POS.chunk()).file_name());
        let profile_path = dir
            .0
            .join("playerdata")
            .join(format!("{}.dat", crate::profile::uuid_string(UUID)));
        let physical = (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap());
        assert!(!player.participant_is_drained(UUID));
        assert!(
            terrain
                .finish(&mut regions, &info, 2)
                .unwrap_err()
                .to_string()
                .contains("requires recovery")
        );
        // Emergency finish observes submitted replies without admitting the
        // stale logout. It still preserves the independent accepted job.
        player.finish_admitted().unwrap();
        assert_eq!(
            reopened.load_player(unrelated).unwrap().unwrap().position,
            position
        );
        let protected = reopened.load_player(UUID).unwrap().unwrap();
        assert_eq!(protected.rotation[0], 0.0);
        assert_eq!(
            std::array::from_fn::<_, 36, _>(|i| protected.inventory.get(i + 9)),
            receipt.player_after
        );
        assert_eq!(
            (fs::read(&terrain_path).unwrap(), fs::read(&profile_path).unwrap()),
            physical
        );
        assert_eq!(observed(&mut reopened, biome), committed);
        assert_eq!(
            std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9)),
            cache_before
        );
        // Existing disk transaction succeeded and removed its marker. This
        // test proves in-process quarantine, not a startup recovery marker.
        assert!(read_pending(reopened.root()).unwrap().is_none());
    }

    #[test]
    fn exact_adoption_releases_ordinary_terrain_and_rebased_overlapping_player_save() {
        use std::time::{Duration, Instant};

        use crate::game::{
            chest_fence::{CacheLane, ChestFence, FencePhase, FenceTarget, WriteOutcome},
            persistent_chunks::PersistentChunks,
            player_io::PlayerIo,
            region::Region,
            regions::{Regionizer, SectionPos},
            storage_io::DiskReply,
            world::WorldInfo,
        };

        let (dir, mut world, request) = fixture();
        let dim = world.dimension();
        let biome = request.default_biome;
        let checkpoint = world
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let mut terrain_cache = checkpoint.clone();
        let mut queued_logout = world.load_player(UUID).unwrap().unwrap();
        let mut player_cache = world.load_player(UUID).unwrap().unwrap();
        assert_eq!(queued_logout.inventory.get(44), stone(7));
        queued_logout.rotation[0] = 90.0;
        let info = WorldInfo::flat_overworld(Default::default());
        let mut regions = Regionizer::<Region>::new(false);
        let mut terrain = PersistentChunks::start(&dir.0, dim, false).unwrap();
        let mut player = PlayerIo::start(&dir.0).unwrap();
        let target = FenceTarget {
            player: request.uuid,
            chest: request.pos,
        };
        let mut lifecycle = ChestFence::default();
        let reservation = lifecycle.begin(target).unwrap();
        let (player_drained, terrain_drained) =
            (player.participant_is_drained(target.player), terrain.is_drained());
        assert!(lifecycle.may_submit(&reservation, player_drained, terrain_drained));
        assert!(!lifecycle.ordinary_admission_open());
        let ticket = terrain
            .try_submit_live_chest_transfer(Box::new(LiveChestWork { request, checkpoint }))
            .map_err(|error| error.why)
            .unwrap();
        let accepted = lifecycle
            .accepted(&reservation, player_drained, terrain_drained, ticket)
            .unwrap();
        assert_eq!(lifecycle.phase(), FencePhase::InFlight);
        assert!(!lifecycle.adopt(&accepted, CacheLane::Terrain, true));

        // A retained chest chunk is not an ordinary terrain-edit target.
        // Test actual queue admission using an independent generated chunk.
        // The same-UUID player save remains a real overlapping request.
        let edit = BlockPos::new(32 * 16, 100, 0);
        let wanted = BlockState::parse("stone").unwrap();
        player.queue_save(queued_logout);
        assert!(player.has_pending_writes());
        assert!(!player.participant_is_drained(UUID));
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(edit.chunk()));
        regions.resolve(1);

        let deadline = Instant::now() + Duration::from_secs(3);
        let done = loop {
            terrain.poll_completions(&mut regions, &info, 1).unwrap();
            if let Some(done) = terrain.take_chest_completion() {
                break done;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        };
        assert_eq!(done.ticket, ticket);
        let Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt))) = done.result else {
            panic!("expected successful owned disk transfer");
        };
        assert!(!terrain.acknowledge_chest_adoption(ticket + 1, true));
        assert_eq!((receipt.uuid, receipt.pos), (target.player, target.chest));
        assert_eq!(receipt.adoption.pos(), target.chest);
        assert!(!lifecycle.complete(&accepted, done.ticket + 1, WriteOutcome::Applied));
        assert!(lifecycle.complete(&accepted, done.ticket, WriteOutcome::Applied));
        assert_eq!(lifecycle.phase(), FencePhase::Adopting);
        assert!(!lifecycle.ordinary_admission_open());
        let terrain_adopted = terrain_cache.apply_retained_chest_adoption(&receipt.adoption);
        assert!(terrain_adopted);
        assert!(lifecycle.adopt(&accepted, CacheLane::Terrain, terrain_adopted));
        assert!(!lifecycle.adopt(&accepted, CacheLane::Terrain, terrain_adopted));
        assert!(!lifecycle.ordinary_admission_open());
        assert_eq!(terrain_cache.retained_plain_chest(POS), Some(receipt.chest_after));
        let id = regions.owner_of(SectionPos::of(edit.chunk())).unwrap();
        let chunks = &mut regions.get_mut(id).unwrap().chunks;
        assert!(chunks.load(edit.chunk(), 1, &info));
        assert_eq!(chunks.set_block(edit, wanted), Some(BlockState::AIR));

        // The actual ordinary terrain queue sees the independent dirty chunk but
        // cannot submit it while the player cache is still unacknowledged.
        let terrain_path = dir
            .0
            .join("region")
            .join(RegionPos::from_chunk(POS.chunk()).file_name());
        let player_path = dir
            .0
            .join("playerdata")
            .join(format!("{}.dat", crate::profile::uuid_string(UUID)));
        let committed = (fs::read(&terrain_path).unwrap(), fs::read(&player_path).unwrap());
        let ordinary_path = dir
            .0
            .join("region")
            .join(RegionPos::from_chunk(edit.chunk()).file_name());
        assert_ne!(ordinary_path, terrain_path);
        for tick in 2..5 {
            terrain.before_tick(&mut regions, &info, biome, tick).unwrap();
            assert!(terrain.is_drained());
            assert!(!lifecycle.ordinary_admission_open());
            assert!(player.has_pending_writes());
            assert!(!ordinary_path.exists());
            assert_eq!(
                (fs::read(&terrain_path).unwrap(), fs::read(&player_path).unwrap()),
                committed
            );
        }
        let current = std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9));
        assert_eq!(current, receipt.player_before);
        for (i, &slot) in receipt.player_after.iter().enumerate() {
            player_cache.inventory.set(i + 9, slot);
        }
        // Rebase the queued ordinary logout (still not admitted) onto the
        // adopted inventory; preserve its pending non-inventory change.
        player_cache.rotation[0] = 90.0;
        let adopted_inventory = std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9));
        player.queue_save(player_cache);
        assert!(!lifecycle.ordinary_admission_open());
        assert!(lifecycle.adopt(
            &accepted,
            CacheLane::Player,
            adopted_inventory == receipt.player_after
        ));
        assert!(lifecycle.ordinary_admission_open());
        assert_eq!(lifecycle.phase(), FencePhase::Idle);
        assert!(terrain.acknowledge_chest_adoption(ticket, lifecycle.ordinary_admission_open()));
        assert!(!terrain.acknowledge_chest_adoption(ticket, true));
        terrain.before_tick(&mut regions, &info, biome, 5).unwrap();
        assert!(!terrain.is_drained(), "ordinary terrain edit is now admitted");
        terrain.finish(&mut regions, &info, 6).unwrap();
        player.finish().unwrap();

        let mut reopened = WorldDisk::open(&dir.0).unwrap();
        let exact = reopened
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        let ordinary = reopened
            .load_chunk(edit.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        assert_eq!(
            ordinary
                .chunk()
                .block(edit.x.rem_euclid(16), edit.y, edit.z.rem_euclid(16)),
            wanted
        );
        assert_eq!(fs::read(&terrain_path).unwrap(), committed.0);
        assert_eq!(exact.retained_plain_chest(POS), Some(receipt.chest_after));
        let player = reopened.load_player(UUID).unwrap().unwrap();
        assert_eq!(player.rotation[0], 90.0);
        assert_eq!(
            std::array::from_fn::<_, 36, _>(|i| player.inventory.get(i + 9)),
            receipt.player_after
        );
        assert!(read_pending(reopened.root()).unwrap().is_none());
    }

    #[test]
    fn exclusively_borrowed_worker_binds_actual_outcome_without_caller_classification() {
        use std::{
            io,
            time::{Duration, Instant},
        };

        use crate::game::{
            chest_fence::{AcceptedWrite, CacheLane, ChestFence, FencePhase, FenceTarget, WriteOutcome},
            chest_prepare::PreparedTransfer,
            persistent_chunks::PersistentChunks,
            player_io::PlayerIo,
            region::Region,
            regions::Regionizer,
            storage_io::{DiskReply, Ticket},
            world::WorldInfo,
        };

        // Worker tickets are queue-local. The only completion feeding this
        // private adapter comes from the same exclusive terrain borrow that
        // admitted the job; no arbitrary Completion parameter is exposed.
        struct LiveLane<'a> {
            terrain: &'a mut PersistentChunks,
            fence: ChestFence,
            accepted: AcceptedWrite,
            ticket: Ticket,
            target: FenceTarget,
            expected: PreparedTransfer,
        }

        impl LiveLane<'_> {
            fn submit<'a>(
                terrain: &'a mut PersistentChunks,
                player: &PlayerIo,
                work: Box<LiveChestWork>,
            ) -> LiveLane<'a> {
                let request = &work.request;
                let target = FenceTarget {
                    player: request.uuid,
                    chest: request.pos,
                };
                let expected =
                    prepare_transfer(&request.expected_player, &request.expected_chest, request.source)
                        .unwrap();
                let mut fence = ChestFence::default();
                let id = fence.begin(target).unwrap();
                let (player_drained, terrain_drained) =
                    (player.participant_is_drained(target.player), terrain.is_drained());
                assert!(fence.may_submit(&id, player_drained, terrain_drained));
                let ticket = terrain
                    .try_submit_live_chest_transfer(work)
                    .map_err(|error| error.why)
                    .unwrap();
                let accepted = fence
                    .accepted(&id, player_drained, terrain_drained, ticket)
                    .unwrap();
                LiveLane {
                    terrain,
                    fence,
                    accepted,
                    ticket,
                    target,
                    expected,
                }
            }

            fn matches(&self, receipt: &LiveChestReceipt) -> bool {
                receipt.uuid == self.target.player
                    && receipt.pos == self.target.chest
                    && receipt.adoption.pos() == self.target.chest
                    && receipt.player_before == self.expected.player_before
                    && receipt.player_after == self.expected.player_after
                    && receipt.chest_after == self.expected.chest_after
            }

            fn receive(
                &mut self,
                regions: &mut Regionizer<Region>,
                info: &WorldInfo,
            ) -> io::Result<Option<Box<LiveChestReceipt>>> {
                self.terrain.poll_completions(regions, info, 1)?;
                let Some(done) = self.terrain.take_chest_completion() else {
                    return Ok(None);
                };
                if done.ticket != self.ticket {
                    // There is no authority to release the accepted write.
                    return Err(io::Error::other("unexpected live write ticket"));
                }
                let (outcome, receipt) = match done.result {
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::Applied(receipt)))
                        if self.matches(&receipt) =>
                    {
                        (WriteOutcome::Applied, Some(receipt))
                    }
                    Ok(DiskReply::ChestTransferLive(LiveChestOutcome::RejectedNoJournal(_))) => {
                        (WriteOutcome::NotStarted, None)
                    }
                    _ => (WriteOutcome::Uncertain, None),
                };
                if !self.fence.complete(&self.accepted, done.ticket, outcome) {
                    return Err(io::Error::other("unexpected live write phase"));
                }
                Ok(receipt)
            }
        }

        for case in 0..3 {
            let (dir, mut world, mut request) = fixture();
            let dim = world.dimension();
            let biome = request.default_biome;
            let info = WorldInfo::flat_overworld(Default::default());
            let mut regions = Regionizer::<Region>::new(false);
            let mut terrain = PersistentChunks::start(&dir.0, dim, false).unwrap();
            let player = PlayerIo::start(&dir.0).unwrap();
            let checkpoint = world
                .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
                .unwrap()
                .unwrap();
            let mut live_cache = checkpoint.clone();
            let mut player_cache = world.load_player(UUID).unwrap().unwrap();
            if case == 1 {
                // Both snapshots are valid planner inputs, but the live player
                // slots on disk do not match this request.
                request.expected_player[35] = stone(6);
            }
            if case == 2 {
                prepare_pending(world.root(), b"indeterminate prior transaction").unwrap();
            }
            let before = observed(&mut world, biome);
            let mut lane = LiveLane::submit(
                &mut terrain,
                &player,
                Box::new(LiveChestWork { request, checkpoint }),
            );
            assert_eq!(lane.fence.phase(), FencePhase::InFlight);
            assert!(!lane.fence.ordinary_admission_open());
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut receipt = None;
            while lane.fence.phase() == FencePhase::InFlight {
                receipt = lane.receive(&mut regions, &info).unwrap();
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            match case {
                0 => {
                    let mut receipt = receipt.unwrap();
                    assert_eq!(lane.fence.phase(), FencePhase::Adopting);
                    assert!(!lane.fence.ordinary_admission_open());
                    // These checks exercise the exact same predicate used at
                    // the private mailbox boundary, using the real receipt.
                    receipt.uuid += 1;
                    assert!(!lane.matches(&receipt));
                    receipt.uuid -= 1;
                    let original = receipt.player_after;
                    receipt.player_after[0] = stone(3);
                    assert!(!lane.matches(&receipt));
                    receipt.player_after = original;
                    assert!(lane.matches(&receipt));
                    let terrain_adopted = live_cache.apply_retained_chest_adoption(&receipt.adoption);
                    assert!(terrain_adopted);
                    assert!(
                        lane.fence
                            .adopt(&lane.accepted, CacheLane::Terrain, terrain_adopted)
                    );
                    assert!(!lane.fence.ordinary_admission_open());
                    assert_eq!(
                        std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9)),
                        receipt.player_before
                    );
                    for (i, &slot) in receipt.player_after.iter().enumerate() {
                        player_cache.inventory.set(i + 9, slot);
                    }
                    let adopted = std::array::from_fn::<_, 36, _>(|i| player_cache.inventory.get(i + 9));
                    assert!(lane.fence.adopt(
                        &lane.accepted,
                        CacheLane::Player,
                        adopted == receipt.player_after
                    ));
                    assert!(lane.fence.ordinary_admission_open());
                    assert!(lane.terrain.acknowledge_chest_adoption(lane.ticket, true));
                    assert!(read_pending(world.root()).unwrap().is_none());
                }
                1 => {
                    assert!(receipt.is_none());
                    assert_eq!(lane.fence.phase(), FencePhase::Idle);
                    assert_eq!(observed(&mut world, biome), before);
                    assert!(read_pending(world.root()).unwrap().is_none());
                    assert!(!lane.terrain.acknowledge_chest_adoption(lane.ticket, true));
                }
                _ => {
                    assert!(receipt.is_none());
                    assert_eq!(lane.fence.phase(), FencePhase::Poisoned);
                    assert!(!lane.fence.ordinary_admission_open());
                    assert_eq!(observed(&mut world, biome), before);
                    assert!(read_pending(world.root()).unwrap().is_some());
                    assert!(!lane.terrain.acknowledge_chest_adoption(lane.ticket, true));
                }
            }
            let recovery = case == 2;
            assert_eq!(terrain.finish(&mut regions, &info, 2).is_err(), recovery);
            player.finish().unwrap();
        }
    }

    #[test]
    fn invalid_live_checkpoint_is_rejected_before_publication() {
        let (_dir, mut world, request) = fixture();
        let dim = world.dimension();
        let biome = request.default_biome;
        let mut checkpoint = world
            .load_chunk(POS.chunk(), dim.min_y(), dim.height(), biome)
            .unwrap()
            .unwrap();
        // Keep the correct revision and occupied chest contents, but mark terrain dirty.
        let _ = checkpoint.chunk_mut();
        let before = observed(&mut world, biome);
        assert!(matches!(
            run_live_fenced_chest_job(&mut world, LiveChestWork { request, checkpoint }),
            LiveChestOutcome::RejectedNoJournal(LiveChestRejection::CheckpointMismatch)
        ));
        assert_eq!(observed(&mut world, biome), before);
        assert!(read_pending(world.root()).unwrap().is_none());
    }
}
