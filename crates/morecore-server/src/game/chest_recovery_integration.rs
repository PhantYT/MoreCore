use morecore_data::{BlockState, biome_by_name, item_by_name};
use morecore_nbt::{List, ReadLimits, read_named, write_named};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::{BlockPos, ChunkPos, GameMode};
use morecore_world::{Chunk, chest_nbt::write_plain_chest, chunk_nbt::ChunkNbt};
use sha2::{Digest, Sha256};

use super::chest_prepare::{TransferSource, prepare_transfer};
use super::chest_recovery::{ParticipantRevision, RecoveryDecision, classify_recovery};
use super::playerdata::PlayerData;

#[test]
fn detached_transfer_roundtrips_both_native_documents_at_every_recovery_cut() {
    let pos = BlockPos::new(1, 0, 1);
    let column = ChunkPos::new(0, 0);
    let biome = biome_by_name("plains").unwrap();
    let mut terrain = Chunk::new(column, -64, 384, biome);
    let chest = BlockState::parse("chest[facing=north,type=single]").unwrap();
    terrain.set_block(pos.x, pos.y, pos.z, chest).unwrap();
    let stone = |count| Some(ItemStack::new(item_by_name("stone").unwrap(), count));
    let mut chest_slots = [None; 27];
    chest_slots[2] = stone(62);
    let mut player_slots = [None; 36];
    player_slots[35] = stone(7);

    let terrain_bytes = ChunkNbt::from_chunk(terrain).encode().unwrap();
    let (name, mut terrain) = read_named(&mut terrain_bytes.as_slice(), ReadLimits::trusted()).unwrap();
    terrain.insert(
        "block_entities",
        List::Compound(vec![write_plain_chest(pos, &chest_slots).unwrap()]),
    );
    let mut original_chest = Vec::new();
    write_named(&mut original_chest, &name, &terrain).unwrap();
    let mut original_player = PlayerData::new(
        123,
        [1.5, 0.0, 0.5],
        [0.0, 0.0],
        GameMode::Survival,
        "minecraft:overworld",
    );
    original_player.inventory.set(44, stone(7));
    let original_player = original_player.encode().unwrap();
    let mut player = PlayerData::decode(&original_player).unwrap();
    let mut chest = ChunkNbt::decode(&original_chest, column, -64, 384, biome).unwrap();

    let plan = prepare_transfer(&player_slots, &chest_slots, TransferSource::Player(35)).unwrap();
    assert!(player.replace_plain_main_inventory(&plan.player_before, &plan.player_after));
    assert!(chest.replace_retained_plain_chest(pos, &plan.chest_before, &plan.chest_after));
    let updated_player = player.encode().unwrap();
    let updated_chest = chest.encode().unwrap();
    let saved_player = PlayerData::decode(&updated_player).unwrap();
    let saved_chest = ChunkNbt::decode(&updated_chest, column, -64, 384, biome).unwrap();
    let saved_slots = (9..45).map(|i| saved_player.inventory.get(i)).collect::<Vec<_>>();
    assert_eq!(saved_slots.as_slice(), plan.player_after.as_slice());
    assert_eq!(saved_chest.retained_plain_chest(pos), Some(plan.chest_after));
    assert_eq!(plan.chest_after[0], stone(5));
    assert_eq!(plan.chest_after[2], stone(64));

    let digest = |bytes: &[u8]| Sha256::digest(bytes).into();
    let chest = ParticipantRevision {
        before: digest(&original_chest),
        after: digest(&updated_chest),
    };
    let player = ParticipantRevision {
        before: digest(&original_player),
        after: digest(&updated_player),
    };
    for (c, p, expected) in [
        (chest.before, player.before, RecoveryDecision::ApplyBoth),
        (chest.after, player.before, RecoveryDecision::ApplyPlayer),
        (chest.before, player.after, RecoveryDecision::ApplyChest),
        (chest.after, player.after, RecoveryDecision::AlreadyApplied),
        ([0; 32], player.before, RecoveryDecision::Conflict),
    ] {
        assert_eq!(classify_recovery(chest, player, &c, &p), expected);
    }
}
