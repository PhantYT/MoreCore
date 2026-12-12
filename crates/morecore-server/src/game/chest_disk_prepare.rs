//! Offline preparation of a locally validated, conservative chest transfer.
//!
//! The caller owns an exclusive lease over the trusted world root, dimension,
//! journal and shared playerdata. This module does not acquire a lease or apply
//! a transfer. The only possible data write is publishing a new pending marker.

use std::io;

use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;
use morecore_world::chunk_nbt::ChunkNbt;

use super::{
    chest_journal_file::{pending_digest, prepare_pending},
    chest_journal_record::{JournalError, JournalRecord, MAX_PLAYER_NBT_LEN},
    chest_prepare::{TransferSource, prepare_transfer},
    playerdata::{self, PlayerData, read_persisted_inventory_image},
    world_disk::{WorldDisk, WorldDiskError, deflate},
};

#[derive(Debug, thiserror::Error)]
pub enum OfflinePrepareError {
    #[error("chest participant error: {0}")]
    Chest(#[from] WorldDiskError),
    #[error("player participant error: {0}")]
    Player(#[from] playerdata::Error),
    #[error("unsupported or noncanonical participant image")]
    UnsupportedImage,
    #[error("playerdata belongs to another dimension")]
    WrongDimension,
    #[error("the selected transfer cannot move any items")]
    NoTransfer,
    #[error("stale plain inventory snapshot(s): player={player}, chest={chest}")]
    StaleSnapshots { player: bool, chest: bool },
    #[error("invalid prepared chest journal: {0}")]
    Journal(#[from] JournalError),
    #[error("could not durably publish a new pending chest journal: {0}")]
    Marker(#[from] io::Error),
}

/// Read and validate exact participant preimages, prepare both detached post-images
/// with the same lossless mutators used by replay, and durably publish one marker.
/// Existing pending bytes are never replaced. A publication error may be ambiguous:
/// reopen under the same lease and inspect the marker before making another attempt.
pub fn prepare_disk_chest_transfer(
    world: &mut WorldDisk,
    pos: BlockPos,
    uuid: u128,
    source: TransferSource,
    default_biome: u16,
) -> Result<[u8; 32], OfflinePrepareError> {
    prepare_disk_chest_transfer_inner(world, pos, uuid, source, default_biome, None)
}

/// Prepare a deferred request only if both its captured participant snapshots
/// still match the exact durable plain inventories. The caller must hold the
/// same exclusive lease over their writes, from read through marker publication.
pub fn prepare_disk_chest_transfer_checked(
    world: &mut WorldDisk,
    pos: BlockPos,
    uuid: u128,
    source: TransferSource,
    default_biome: u16,
    expected_player: &[Option<ItemStack>; 36],
    expected_chest: &[Option<ItemStack>; 27],
) -> Result<[u8; 32], OfflinePrepareError> {
    prepare_disk_chest_transfer_inner(
        world,
        pos,
        uuid,
        source,
        default_biome,
        Some(ExpectedSnapshots {
            player: expected_player,
            chest: expected_chest,
        }),
    )
}

struct ExpectedSnapshots<'a> {
    player: &'a [Option<ItemStack>; 36],
    chest: &'a [Option<ItemStack>; 27],
}

fn prepare_disk_chest_transfer_inner(
    world: &mut WorldDisk,
    pos: BlockPos,
    uuid: u128,
    source: TransferSource,
    default_biome: u16,
    expected: Option<ExpectedSnapshots<'_>>,
) -> Result<[u8; 32], OfflinePrepareError> {
    let dim = world.dimension();
    let raw_chest = world.read_retained_chest_image(pos, dim.min_y(), dim.height(), default_biome)?;
    let raw_player = read_persisted_inventory_image(&world.root().join("playerdata"), uuid)?;
    if raw_player.len() > MAX_PLAYER_NBT_LEN {
        return Err(OfflinePrepareError::UnsupportedImage);
    }
    let mut chest = ChunkNbt::decode_in_dimension(
        &raw_chest,
        pos.chunk(),
        dim.min_y(),
        dim.height(),
        default_biome,
        dim,
    )
    .map_err(WorldDiskError::from)?;
    let mut player = PlayerData::decode(&raw_player)?;
    if player.uuid() != uuid {
        return Err(playerdata::Error::WrongPlayer.into());
    }
    if player.dimension != dim.key() {
        return Err(OfflinePrepareError::WrongDimension);
    }
    let chest_slots = chest
        .retained_plain_chest(pos)
        .ok_or(OfflinePrepareError::UnsupportedImage)?;
    let player_slots = std::array::from_fn(|i| player.inventory.get(9 + i));

    // Do not add optional fields or normalize unrelated retained NBT. The player
    // helper already checked plain provenance and valid shape before returning raw.
    if chest.encode().map_err(WorldDiskError::from)? != raw_chest || player.encode()? != raw_player {
        return Err(OfflinePrepareError::UnsupportedImage);
    }
    if let Some(expected) = expected {
        let player = expected.player != &player_slots;
        let chest = expected.chest != &chest_slots;
        if player || chest {
            return Err(OfflinePrepareError::StaleSnapshots { player, chest });
        }
    }
    let chest_before = pending_digest(&raw_chest);
    let player_before = pending_digest(&raw_player);
    drop(raw_chest);
    drop(raw_player);

    let transfer =
        prepare_transfer(&player_slots, &chest_slots, source).ok_or(OfflinePrepareError::NoTransfer)?;
    if !chest.replace_retained_plain_chest(pos, &transfer.chest_before, &transfer.chest_after)
        || !player.replace_plain_main_inventory(&transfer.player_before, &transfer.player_after)
    {
        return Err(OfflinePrepareError::UnsupportedImage);
    }
    let chest_after = chest.encode().map_err(WorldDiskError::from)?;
    // A prepared image must fit the current inline Anvil writer. Refuse before
    // journalling rather than leave a transaction that needs an external sidecar.
    deflate(pos.chunk(), &chest_after)?;
    let player_after = player.encode()?;
    let record = JournalRecord::new(
        dim,
        pos,
        uuid,
        chest_before,
        player_before,
        chest_after,
        player_after,
    )?;
    let bytes = record.encode()?;
    prepare_pending(world.root(), &bytes)?;
    Ok(pending_digest(&bytes))
}

#[cfg(all(test, unix))]
mod tests {
    use std::{fs, path::PathBuf};

    use libdeflater::{CompressionLvl, Compressor};
    use morecore_data::{BlockState, biome_by_name, item_by_name};
    use morecore_nbt::{List, ReadLimits, read_named, write_named};
    use morecore_types::{Dimension, GameMode};
    use morecore_world::{
        Chunk,
        anvil::{Compression, RegionFile, RegionPos},
        chest_nbt::write_plain_chest,
    };

    use super::*;
    use crate::{game::chest_journal_file::read_pending, profile::uuid_string};

    const POS: BlockPos = BlockPos::new(1, 0, 1);
    const UUID: u128 = 0x1234_5678_89ab_cdef_0000_1111_2222_3333;

    struct Directory(PathBuf);

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct Fixture {
        dir: Directory,
        region: PathBuf,
        player: PathBuf,
        biome: u16,
    }

    fn item(name: &str, count: i32) -> Option<ItemStack> {
        Some(ItemStack::new(item_by_name(name).unwrap(), count))
    }

    impl Fixture {
        fn new(player_dimension: Dimension) -> Self {
            let dir = Directory(std::env::temp_dir().canonicalize().unwrap().join(format!(
                "morecore-chest-disk-prepare-{:016x}",
                rand::random::<u64>()
            )));
            fs::create_dir(&dir.0).unwrap();
            let biome = biome_by_name("plains").unwrap();
            let mut chunk = Chunk::new(POS.chunk(), -64, 384, biome);
            let block = BlockState::parse("chest[facing=north,type=single]").unwrap();
            chunk.set_block(POS.x, POS.y, POS.z, block).unwrap();
            let mut chest_slots = [None; 27];
            chest_slots[2] = item("stone", 62);
            chest_slots[26] = item("oak_planks", 3);
            let terrain = ChunkNbt::from_chunk(chunk).encode().unwrap();
            let (name, mut terrain) = read_named(&mut terrain.as_slice(), ReadLimits::trusted()).unwrap();
            terrain.insert(
                "block_entities",
                List::Compound(vec![write_plain_chest(POS, &chest_slots).unwrap()]),
            );
            let mut before_chest = Vec::new();
            write_named(&mut before_chest, &name, &terrain).unwrap();
            let region_dir = dir.0.join("region");
            fs::create_dir(&region_dir).unwrap();
            let region_pos = RegionPos::from_chunk(POS.chunk());
            let region = region_dir.join(region_pos.file_name());
            RegionFile::open_or_create(&region, region_pos)
                .unwrap()
                .write_chunk(POS.chunk(), Compression::Uncompressed, 10, &before_chest)
                .unwrap();

            let mut player = PlayerData::new(
                UUID,
                [1.5, 0.0, 1.5],
                [0.0, 0.0],
                GameMode::Survival,
                player_dimension.key(),
            );
            player.inventory.set(44, item("stone", 7));
            player.inventory.set(9, item("oak_planks", 5));
            let playerdata = dir.0.join("playerdata");
            player.save(&playerdata).unwrap();
            let player = playerdata.join(format!("{}.dat", uuid_string(UUID)));
            Self {
                dir,
                region,
                player,
                biome,
            }
        }

        fn world(&self) -> WorldDisk {
            WorldDisk::open(&self.dir.0).unwrap()
        }

        fn before(&self) -> (Vec<u8>, Vec<u8>) {
            (fs::read(&self.region).unwrap(), fs::read(&self.player).unwrap())
        }

        fn prepare(&self, source: TransferSource) -> Result<[u8; 32], OfflinePrepareError> {
            prepare_disk_chest_transfer(&mut self.world(), POS, UUID, source, self.biome)
        }
    }

    #[test]
    fn both_directions_conserve_items_and_only_publish_the_exact_marker() {
        for source in [TransferSource::Player(35), TransferSource::Chest(26)] {
            let f = Fixture::new(Dimension::Overworld);
            let before = f.before();
            let raw_chest = f
                .world()
                .read_retained_chest_image(POS, -64, 384, f.biome)
                .unwrap();
            let raw_player = read_persisted_inventory_image(&f.dir.0.join("playerdata"), UUID).unwrap();
            let initial_chest = ChunkNbt::decode(&raw_chest, POS.chunk(), -64, 384, f.biome)
                .unwrap()
                .retained_plain_chest(POS)
                .unwrap();
            let initial_player = PlayerData::decode(&raw_player).unwrap();
            let initial_slots = std::array::from_fn(|i| initial_player.inventory.get(9 + i));
            let expected = prepare_transfer(&initial_slots, &initial_chest, source).unwrap();
            let hash = f.prepare(source).unwrap();
            let marker = read_pending(&f.dir.0).unwrap().unwrap();
            assert_eq!(hash, pending_digest(&marker));
            let journal = JournalRecord::decode(&marker).unwrap();
            assert_eq!(journal.pos, POS);
            assert_eq!(journal.player_uuid, UUID);
            assert_eq!(journal.dimension, Dimension::Overworld);
            assert_eq!(journal.chunk_before, pending_digest(&raw_chest));
            assert_eq!(journal.player_before, pending_digest(&raw_player));
            assert_eq!(journal.chunk_after, pending_digest(journal.chunk_nbt()));
            assert_eq!(journal.player_after, pending_digest(journal.player_nbt()));
            let after_chest = ChunkNbt::decode(journal.chunk_nbt(), POS.chunk(), -64, 384, f.biome)
                .unwrap()
                .retained_plain_chest(POS)
                .unwrap();
            let after_player = PlayerData::decode(journal.player_nbt()).unwrap();
            let after_slots: [Option<ItemStack>; 36] =
                std::array::from_fn(|i| after_player.inventory.get(9 + i));
            assert_eq!(after_chest, expected.chest_after);
            assert_eq!(after_slots, expected.player_after);
            let counts = |a: &[Option<ItemStack>], b: &[Option<ItemStack>]| {
                let mut out = std::collections::BTreeMap::<u16, i32>::new();
                for stack in a.iter().chain(b).flatten() {
                    *out.entry(stack.item).or_default() += stack.count;
                }
                out
            };
            assert_eq!(
                counts(&initial_slots, &initial_chest),
                counts(&after_slots, &after_chest)
            );
            assert_eq!(f.before(), before);

            assert!(matches!(
                f.prepare(source), Err(OfflinePrepareError::Marker(error)) if error.kind() == io::ErrorKind::AlreadyExists
            ));
            assert_eq!(read_pending(&f.dir.0).unwrap(), Some(marker));
            assert_eq!(f.before(), before);
        }
    }

    #[test]
    fn deferred_requests_require_both_exact_durable_snapshots() {
        for (changed_player, changed_chest) in [(true, false), (false, true), (true, true)] {
            let f = Fixture::new(Dimension::Overworld);
            let dir = f.dir.0.join("playerdata");
            let mut world = f.world();
            let raw_chest = world.read_retained_chest_image(POS, -64, 384, f.biome).unwrap();
            let raw_player = read_persisted_inventory_image(&dir, UUID).unwrap();
            let mut chest = ChunkNbt::decode(&raw_chest, POS.chunk(), -64, 384, f.biome).unwrap();
            let mut player = PlayerData::decode(&raw_player).unwrap();
            let captured_chest = chest.retained_plain_chest(POS).unwrap();
            let captured_player = std::array::from_fn(|i| player.inventory.get(9 + i));
            let mut current_chest = captured_chest;
            let mut current_player = captured_player;
            // Another legitimate offline commit changes a slot unrelated to the
            // source stack before this delayed request is finally processed.
            if changed_chest {
                current_chest[26] = item("oak_planks", 4);
                assert!(chest.replace_retained_plain_chest(POS, &captured_chest, &current_chest));
                world
                    .replace_retained_chest_image(
                        POS,
                        -64,
                        384,
                        f.biome,
                        pending_digest(&raw_chest),
                        &chest.encode().unwrap(),
                    )
                    .unwrap();
            }
            if changed_player {
                current_player[0] = item("oak_planks", 6);
                assert!(player.replace_plain_main_inventory(&captured_player, &current_player));
                playerdata::replace_persisted_inventory_image(
                    &dir,
                    UUID,
                    pending_digest(&raw_player),
                    &player.encode().unwrap(),
                )
                .unwrap();
            }
            let before = f.before();
            let source = TransferSource::Player(35);
            assert!(matches!(
                prepare_disk_chest_transfer_checked(
                    &mut world, POS, UUID, source, f.biome, &captured_player, &captured_chest,
                ),
                Err(OfflinePrepareError::StaleSnapshots { player, chest })
                    if player == changed_player && chest == changed_chest
            ));
            assert!(read_pending(&f.dir.0).unwrap().is_none());
            assert_eq!(f.before(), before);

            let marker = prepare_disk_chest_transfer_checked(
                &mut world,
                POS,
                UUID,
                source,
                f.biome,
                &current_player,
                &current_chest,
            )
            .unwrap();
            let bytes = read_pending(&f.dir.0).unwrap().unwrap();
            assert_eq!(pending_digest(&bytes), marker);
            assert!(JournalRecord::decode(&bytes).is_ok());
            assert_eq!(f.before(), before);
        }
    }

    #[test]
    fn empty_source_and_mismatched_player_dimension_do_not_publish() {
        let f = Fixture::new(Dimension::Overworld);
        let before = f.before();
        for source in [
            TransferSource::Player(1),
            TransferSource::Chest(0),
            TransferSource::Player(36),
        ] {
            assert!(matches!(f.prepare(source), Err(OfflinePrepareError::NoTransfer)));
        }
        assert!(read_pending(&f.dir.0).unwrap().is_none());
        assert_eq!(f.before(), before);

        let f = Fixture::new(Dimension::Nether);
        let before = f.before();
        assert!(matches!(
            f.prepare(TransferSource::Player(35)),
            Err(OfflinePrepareError::WrongDimension)
        ));
        assert!(read_pending(&f.dir.0).unwrap().is_none());
        assert_eq!(f.before(), before);
    }

    #[test]
    fn player_filename_and_embedded_uuid_must_match() {
        let f = Fixture::new(Dimension::Overworld);
        let mut wrong = PlayerData::new(
            UUID ^ 1,
            [1.5, 0.0, 1.5],
            [0.0, 0.0],
            GameMode::Survival,
            Dimension::Overworld.key(),
        );
        wrong.inventory.set(44, item("stone", 7));
        fs::write(&f.player, wrong.encode_gzip().unwrap()).unwrap();
        let before = f.before();
        assert!(matches!(
            f.prepare(TransferSource::Player(35)),
            Err(OfflinePrepareError::Player(playerdata::Error::WrongPlayer))
        ));
        assert!(read_pending(&f.dir.0).unwrap().is_none());
        assert_eq!(f.before(), before);
    }

    #[test]
    fn omitted_optional_player_defaults_must_not_be_reintroduced() {
        let f = Fixture::new(Dimension::Overworld);
        let dir = f.dir.0.join("playerdata");
        let raw = read_persisted_inventory_image(&dir, UUID).unwrap();
        let (name, mut root) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
        root.remove("playerGameType").unwrap();
        root.remove("SelectedItemSlot").unwrap();
        let mut raw = Vec::new();
        write_named(&mut raw, &name, &root).unwrap();
        let mut gzip = Compressor::new(CompressionLvl::default());
        let mut bytes = vec![0; gzip.gzip_compress_bound(raw.len())];
        let size = gzip.gzip_compress(&raw, &mut bytes).unwrap();
        fs::write(&f.player, &bytes[..size]).unwrap();
        assert_eq!(read_persisted_inventory_image(&dir, UUID).unwrap(), raw);
        let before = f.before();
        let hash = f.prepare(TransferSource::Player(35)).unwrap();
        let marker = read_pending(&f.dir.0).unwrap().unwrap();
        assert_eq!(hash, pending_digest(&marker));
        let journal = JournalRecord::decode(&marker).unwrap();
        assert_eq!(journal.player_before, pending_digest(&raw));
        let (after_name, mut after) = read_named(&mut journal.player_nbt(), ReadLimits::trusted()).unwrap();
        assert_eq!(after_name, name);
        assert!(after.get("playerGameType").is_none());
        assert!(after.get("SelectedItemSlot").is_none());
        assert_ne!(after.remove("Inventory"), root.remove("Inventory"));
        assert_eq!(after, root);
        assert_eq!(f.before(), before);
    }
}
