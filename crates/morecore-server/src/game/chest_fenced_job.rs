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
    chest_prepare::TransferSource,
    chest_replay::{ReplayError, ReplayOutcome},
    world_disk::WorldDisk,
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
}
