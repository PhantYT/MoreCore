//! Adapt playerdata to live player state without any filesystem work.
//!
//! The persistent NBT envelope stays with the player. A save patches the state modeled by the
//! game while retaining original fields that MoreCore does not understand yet.

use morecore_types::Dimension;

use super::{
    inventory::{Inventory, SLOTS},
    player::Player,
    playerdata::{self, PlayerData},
};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("saved player UUID does not match the joining player")]
    WrongPlayer,
    #[error("saved player is in an unavailable dimension ({0})")]
    WrongDimension(String),
    #[error("saved player has items with unsupported components or slots")]
    UnsupportedInventory,
    #[error("cannot safely save a player with items in transient crafting slots")]
    NonEmptyCraftingSlots,
    #[error("saved health or food state is incomplete or unsupported")]
    UnsupportedVitals,
    #[error("live position or rotation cannot be saved")]
    InvalidLivePose,
}

fn validate_live_pose(player: &Player, dimension: &str) -> Result<(), Error> {
    playerdata::validate(&player.pos, &[player.yaw, player.pitch], dimension)
        .map_err(|_| Error::InvalidLivePose)
}

// These are serialized as NBT doubles/floats. Equality must preserve the
// exact saved pose, including the sign bit of coordinates or angles at zero.
fn same_checkpoint_pose(
    saved_position: [f64; 3],
    position: [f64; 3],
    saved_rotation: [f32; 2],
    rotation: [f32; 2],
) -> bool {
    saved_position.map(f64::to_bits) == position.map(f64::to_bits)
        && saved_rotation.map(f32::to_bits) == rotation.map(f32::to_bits)
}

#[derive(Clone, Debug)]
pub struct PersistentPlayer {
    data: PlayerData,
    checkpoint_dirty: bool,
}

impl PersistentPlayer {
    /// Accept a decoded, on-disk player record only when it can be restored without loss.
    ///
    /// An unavailable dimension is an error instead of sending the player to the overworld and
    /// risking overwriting their real saved location. Unsupported saves must not be overwritten.
    pub fn from_loaded(data: PlayerData, uuid: u128, dimension: &str) -> Result<Self, Error> {
        Self::verify(&data, uuid, dimension)?;
        Ok(Self {
            data,
            checkpoint_dirty: false,
        })
    }

    /// Build a new envelope for a player known to have no existing disk record.
    pub fn from_live(player: &Player, dimension: &str) -> Result<Self, Error> {
        player_has_no_crafting_items(player)?;
        validate_live_pose(player, dimension)?;
        let data = PlayerData::new(
            player.profile.uuid,
            player.pos,
            [player.yaw, player.pitch],
            player.game_mode,
            dimension,
        );
        Self::from_loaded(data, player.profile.uuid, dimension).map(|mut state| {
            // The caller should only use this for a fresh player. Keeping their persistent slots
            // also makes the envelope usable when persistence is enabled after initialization.
            state.checkpoint_dirty = true;
            state.data.inventory = copy_inventory(&player.inventory);
            state
        })
    }

    /// Apply to a just-constructed player before calculating their initial view, section claim,
    /// entity tracker baseline, or join packets. Runtime-only metadata is left unchanged.
    pub fn restore(&self, player: &mut Player) -> Result<(), Error> {
        if self.data.uuid() != player.profile.uuid {
            return Err(Error::WrongPlayer);
        }
        let vitals = if player.persist_vitals {
            self.data.saved_vitals().map_err(|_| Error::UnsupportedVitals)?
        } else {
            None
        };
        player.pos = self.data.position;
        [player.yaw, player.pitch] = self.data.rotation;
        player.game_mode = self.data.game_mode;
        player.inventory = copy_inventory(&self.data.inventory);
        if let Some(vitals) = vitals {
            player.vitals = vitals;
        }
        Ok(())
    }

    /// Opt-in restore for a participant that can freshly prove all retained
    /// ordinary items. If any stack is unsupported, restore through the legacy
    /// path and leave all main-inventory provenance unattested.
    pub fn restore_with_plain_inventory(&self, player: &mut Player) -> Result<(), Error> {
        self.restore(player)?;
        if let Some(ordinary) = self.data.retained_plain_main_inventory() {
            let original = &player.inventory;
            let mut trusted = Inventory::default();
            trusted.select(original.selected());
            if trusted.apply_prepared_chest_inventory(&[None; 36], &ordinary) {
                for slot in (5..9).chain(45..SLOTS) {
                    trusted.set_known(slot, original.get(slot));
                }
                // Restore runs before sending the full initial window; avoid a
                // redundant delta for these same stacks on the first tick.
                let _ = trusted.take_changes();
                player.inventory = trusted;
            }
        }
        Ok(())
    }

    /// Capture a snapshot for an I/O worker without mutating the envelope kept by the live player.
    pub fn snapshot(&self, player: &Player, dimension: &str) -> Result<PlayerData, Error> {
        self.clone().into_snapshot(player, dimension)
    }

    /// Capture changed persistent state for the I/O worker. A newly joined player without a file
    /// starts dirty, so it gets its first save even when it stays still. The original NBT template
    /// is shared; comparing and capturing both do work bounded by the player's inventory size.
    ///
    /// The caller must mark the checkpoint dirty again if it cannot be queued or written.
    pub fn checkpoint(&mut self, player: &Player, dimension: &str) -> Result<Option<PlayerData>, Error> {
        Self::verify(&self.data, player.profile.uuid, dimension)?;
        player_has_no_crafting_items(player)?;
        validate_live_pose(player, dimension)?;
        if !self.checkpoint_dirty
            && same_checkpoint_pose(
                self.data.position,
                player.pos,
                self.data.rotation,
                [player.yaw, player.pitch],
            )
            && self.data.game_mode == player.game_mode
            && self.data.inventory.selected() == player.inventory.selected()
            && (!player.persist_vitals
                || self.data.saved_vitals().map_err(|_| Error::UnsupportedVitals)? == Some(player.vitals))
            && (5..SLOTS).all(|slot| self.data.inventory.get(slot) == player.inventory.get(slot))
        {
            return Ok(None);
        }
        self.update(player);
        self.checkpoint_dirty = false;
        Ok(Some(self.data.clone()))
    }

    /// Re-key the persisted envelope for a committed live world transition.
    ///
    /// Call only after all transition validations succeed, immediately before committing the
    /// live destination and position. The next checkpoint or disconnect captures those live
    /// values and inventory; an error leaves the envelope and dirty marker untouched.
    pub fn change_dimension(
        &mut self,
        player: &Player,
        current: Dimension,
        destination: Dimension,
    ) -> Result<(), Error> {
        Self::verify(&self.data, player.profile.uuid, current.key())?;
        player_has_no_crafting_items(player)?;
        if destination != current {
            self.data.dimension = destination.key().to_owned();
            self.mark_checkpoint_dirty();
        }
        Ok(())
    }

    /// Require the next autosave to try again, even if the player remained unchanged.
    pub fn mark_checkpoint_dirty(&mut self) {
        self.checkpoint_dirty = true;
    }

    /// Transfer the envelope instead of cloning it on disconnect.
    pub fn into_snapshot(mut self, player: &Player, dimension: &str) -> Result<PlayerData, Error> {
        Self::verify(&self.data, player.profile.uuid, dimension)?;
        player_has_no_crafting_items(player)?;
        validate_live_pose(player, dimension)?;
        self.update(player);
        Ok(self.data)
    }

    fn update(&mut self, player: &Player) {
        self.data.position = player.pos;
        self.data.rotation = [player.yaw, player.pitch];
        self.data.game_mode = player.game_mode;
        self.data.inventory = copy_inventory(&player.inventory);
        if player.persist_vitals {
            self.data.set_saved_vitals(player.vitals);
        }
    }

    fn verify(data: &PlayerData, uuid: u128, dimension: &str) -> Result<(), Error> {
        if data.uuid() != uuid {
            return Err(Error::WrongPlayer);
        }
        if data.dimension != dimension {
            return Err(Error::WrongDimension(data.dimension.clone()));
        }
        if !data.inventory_supported() {
            return Err(Error::UnsupportedInventory);
        }
        Ok(())
    }
}

fn player_has_no_crafting_items(player: &Player) -> Result<(), Error> {
    if player.persist_vitals && !player.vitals.is_alive() {
        return Err(Error::UnsupportedVitals);
    }
    if (0..5).any(|slot| player.inventory.get(slot).is_some()) {
        Err(Error::NonEmptyCraftingSlots)
    } else {
        Ok(())
    }
}

fn copy_inventory(inv: &Inventory) -> Inventory {
    let mut copy = Inventory::default();
    for slot in 5..SLOTS {
        copy.set_known(slot, inv.get(slot));
    }
    copy.select(inv.selected());
    copy
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, net::Ipv4Addr, sync::Arc, time::Instant};

    use morecore_data::item_by_name;
    use morecore_nbt::{Compound, List, ReadLimits, Tag, read_named, write_named};
    use morecore_protocol::packets::{ClientInformation, play::ItemStack};
    use morecore_types::{ChunkPos, GameMode, ProtocolVersion};
    use tokio::sync::mpsc;

    use super::*;
    use crate::{
        game::{region::claim_of, view::ChunkView},
        net::outbound::{ConnState, PlayerConn},
        profile::GameProfile,
    };

    const OVERWORLD: &str = "minecraft:overworld";

    fn player(name: &str) -> Player {
        let (tx, _) = mpsc::unbounded_channel();
        let version = ProtocolVersion::CANONICAL;
        let pos = [0.5, 65.0, 0.5];
        let center = ChunkPos::from_block_coords(pos[0], pos[2]);
        Player {
            id: 1,
            entity_id: 1,
            profile: GameProfile::offline(name),
            version,
            conn: PlayerConn::new(tx, Arc::new(ConnState::new()), version, 1 << 20),
            address: Ipv4Addr::LOCALHOST.into(),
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
            game_mode: GameMode::Survival,
            op_level: 0,
            pos,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
            sneaking: false,
            sprinting: false,
            awaiting_teleport: None,
            next_teleport_id: 0,
            dimension_switch_pending: false,
            portal_timer: Default::default(),
            mining: Default::default(),
            pickaxe_mining: Default::default(),
            mining_face: None,
            vitals: Default::default(),
            last_air_sent: 300,
            persist_vitals: false,
            last_melee_attempt: None,
            last_attack: None,
            last_melee_hurt: None,
            fall: Default::default(),
            eating: Default::default(),
            regen: Default::default(),
            last_sprint_cost: None,
            view: ChunkView::new(center, 2),
            viewers: Default::default(),
            sent: Default::default(),
            movement_raw: None,
            metadata_dirty: false,
            swings: Default::default(),
            inventory: Inventory::default(),
            experience: Default::default(),
            rejected_inventory_action: None,
            open_chest: None,
            open_workbench: None,
            open_furnace: None,
            last_chest_window: 0,
            equipment_sent: Default::default(),
            block_ack: None,
            last_crop_harvest_sequence: None,
            last_snowball_sequence: None,
            last_cake_bite_sequence: None,
            last_daylight_use_sequence: None,
            last_floor_bell_ring: None,
            last_note_attack: None,
            last_cauldron_use: None,
            last_beetroot_fertilize_sequence: None,
            joined_tick: 0,
            last_activity: Instant::now(),
            visibility_moved: false,
            tags: Default::default(),
            personal_spawn: None,
            claim: claim_of(center, 2),
            inbox: VecDeque::new(),
            removed: false,
        }
    }

    fn compound(data: &PlayerData) -> Compound {
        read_named(&mut data.encode().unwrap().as_slice(), ReadLimits::default())
            .unwrap()
            .1
    }

    fn with_tag(data: &PlayerData, name: &str, tag: impl Into<Tag>) -> PlayerData {
        let mut root = compound(data);
        root.insert(name, tag);
        let mut bytes = Vec::new();
        write_named(&mut bytes, "", &root).unwrap();
        PlayerData::decode(&bytes).unwrap()
    }

    #[test]
    fn stat_only_checkpoint_persists_fractional_exhaustion_and_opt_out_leaves_it_intact() {
        let mut p = player("Vitals");
        p.persist_vitals = true;
        let mut record = PersistentPlayer::from_live(&p, "minecraft:overworld").unwrap();
        assert!(record.checkpoint(&p, "minecraft:overworld").unwrap().is_some());
        assert!(!p.vitals.exhaust(0.5)); // Changes no field visible on the wire.
        let saved = record.checkpoint(&p, "minecraft:overworld").unwrap().unwrap();
        assert_eq!(saved.saved_vitals().unwrap().unwrap().saved_exhaustion(), 0.5);
        assert!(record.checkpoint(&p, "minecraft:overworld").unwrap().is_none());

        let recovered = PersistentPlayer::from_loaded(saved, p.profile.uuid, "minecraft:overworld").unwrap();
        p.vitals = Default::default();
        p.persist_vitals = false;
        recovered.restore(&mut p).unwrap();
        assert_eq!(p.vitals.saved_exhaustion(), 0.0);
        let bypass = recovered.snapshot(&p, "minecraft:overworld").unwrap();
        assert_eq!(bypass.saved_vitals().unwrap().unwrap().saved_exhaustion(), 0.5);
        p.persist_vitals = true;
        recovered.restore(&mut p).unwrap();
        assert_eq!(p.vitals.saved_exhaustion(), 0.5);
    }

    fn stone(n: i32) -> ItemStack {
        ItemStack::new(item_by_name("stone").unwrap(), n)
    }

    #[test]
    fn only_explicit_safe_retained_restore_attests_ordinary_slots() {
        let mut p = player("PlainFixture");
        let uuid = p.profile.uuid;
        let mut generated = PlayerData::new(uuid, p.pos, [0.0; 2], GameMode::Survival, OVERWORLD);
        generated.inventory.select(3);
        generated.inventory.set(39, Some(stone(12)));
        generated.inventory.set(9, Some(stone(4)));
        generated
            .inventory
            .set(5, Some(ItemStack::new(item_by_name("iron_helmet").unwrap(), 1)));
        assert!(generated.retained_plain_main_inventory().is_none());
        let data = PlayerData::decode(&generated.encode().unwrap()).unwrap();
        let snapshot = data.retained_plain_main_inventory().unwrap();
        assert_eq!(snapshot[0], Some(stone(4)));
        assert_eq!(snapshot[30], Some(stone(12)));
        let record = PersistentPlayer::from_loaded(data, uuid, OVERWORLD).unwrap();
        record.restore(&mut p).unwrap();
        assert!(p.inventory.prepared_chest_snapshot().is_none());
        record.restore_with_plain_inventory(&mut p).unwrap();
        assert_eq!(p.inventory.prepared_chest_snapshot(), Some(snapshot));
        assert_eq!(p.inventory.main_hand(), Some(stone(12)));
        assert_eq!(p.inventory.selected(), 3);
        assert_eq!(p.inventory.get(5), generated.inventory.get(5));
        assert!(p.inventory.take_changes().is_none());
        assert!(p.inventory.plan_plain_drop(false).is_some());

        for name in ["wooden_pickaxe", "iron_sword", "diamond_helmet"] {
            generated
                .inventory
                .set(9, Some(ItemStack::new(item_by_name(name).unwrap(), 1)));
            let unsupported = PlayerData::decode(&generated.encode().unwrap()).unwrap();
            assert!(unsupported.retained_plain_main_inventory().is_none());
            let record = PersistentPlayer::from_loaded(unsupported, uuid, OVERWORLD).unwrap();
            record.restore_with_plain_inventory(&mut p).unwrap();
            assert_eq!(p.inventory.get(9), generated.inventory.get(9));
            assert!(p.inventory.prepared_chest_snapshot().is_none());
            assert!(p.inventory.plan_plain_drop(false).is_none());
        }
    }

    #[test]
    fn offline_player_restores_and_saves_without_losing_vanilla_fields() {
        let mut p = player("PlayerFixture");
        let uuid = p.profile.uuid;
        let ender = List::Compound(vec![
            Compound::new()
                .with("Slot", 0i8)
                .with("id", "minecraft:diamond")
                .with("count", 1i32),
        ]);
        let data = PlayerData::new(
            uuid,
            [-16.5, 83.0, 9.25],
            [61.0, -13.0],
            GameMode::Creative,
            OVERWORLD,
        );
        let mut data = with_tag(&data, "EnderItems", ender.clone());
        data.inventory.select(3);
        data.inventory.set(39, Some(stone(12)));
        let record = PersistentPlayer::from_loaded(data, uuid, OVERWORLD).unwrap();
        record.restore(&mut p).unwrap();
        assert_eq!(p.pos, [-16.5, 83.0, 9.25]);
        assert_eq!([p.yaw, p.pitch], [61.0, -13.0]);
        assert_eq!(p.game_mode, GameMode::Creative);
        assert_eq!(p.inventory.selected(), 3);
        assert_eq!(p.inventory.main_hand(), Some(stone(12)));
        assert!(p.inventory.take_changes().is_none());

        p.pos[2] += 4.0;
        p.inventory.set(39, Some(stone(24)));
        let saved = record.snapshot(&p, OVERWORLD).unwrap();
        let decoded = PlayerData::decode_gzip(&saved.encode_gzip().unwrap()).unwrap();
        assert_eq!(decoded.position, [-16.5, 83.0, 13.25]);
        assert_eq!(decoded.inventory.main_hand(), Some(stone(24)));
        assert_eq!(compound(&decoded).get("EnderItems"), Some(&Tag::List(ender)));
        assert_eq!(record.data.inventory.main_hand(), Some(stone(12)));
    }

    #[test]
    fn loaded_afk_checkpoints_skip_and_edits_keep_independent_envelopes() {
        let mut p = player("Checkpoint");
        let uuid = p.profile.uuid;
        let clean = PersistentPlayer::from_live(&p, OVERWORLD).unwrap().data;
        let marker = List::Byte(vec![5; 64 * 1024]);
        let loaded = with_tag(&clean, "UnknownUnchanged", marker.clone());
        let mut state = PersistentPlayer::from_loaded(loaded, uuid, OVERWORLD).unwrap();
        state.restore(&mut p).unwrap();
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());

        // Runtime-only network flags are not persistent changes.
        p.sprinting = true;
        p.inventory.set(40, Some(stone(2)));
        p.inventory.set(40, None);
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());

        p.inventory.select(4);
        let first = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        p.inventory.set(40, Some(stone(12)));
        let second = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        p.pos[2] += 4.0;
        p.yaw += 7.0;
        p.game_mode = GameMode::Creative;
        let third = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());

        let first = PlayerData::decode_gzip(&first.encode_gzip().unwrap()).unwrap();
        assert_eq!(first.inventory.selected(), 4);
        assert_eq!(first.inventory.main_hand(), None);
        assert_eq!(second.inventory.main_hand(), Some(stone(12)));
        assert_ne!(third.position, first.position);
        assert_ne!(third.rotation, first.rotation);
        assert_ne!(third.game_mode, first.game_mode);
        assert_eq!(
            compound(&first).get("UnknownUnchanged"),
            Some(&Tag::List(marker.clone()))
        );
        assert_eq!(compound(&third).get("UnknownUnchanged"), Some(&Tag::List(marker)));
    }

    #[test]
    fn unsavable_live_pose_does_not_replace_checkpoint_baseline() {
        let mut p = player("InvalidPose");
        let mut state = PersistentPlayer::from_live(&p, OVERWORLD).unwrap();
        let original = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        let yaw = p.yaw;
        p.yaw = f32::NAN;
        assert!(matches!(
            state.checkpoint(&p, OVERWORLD),
            Err(Error::InvalidLivePose)
        ));
        assert!(matches!(
            state.snapshot(&p, OVERWORLD),
            Err(Error::InvalidLivePose)
        ));
        assert!(matches!(
            PersistentPlayer::from_live(&p, OVERWORLD),
            Err(Error::InvalidLivePose)
        ));
        p.yaw = yaw;
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());
        p.pos[2] += 1.0;
        let next = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        let reopened = PlayerData::decode_gzip(&next.encode_gzip().unwrap()).unwrap();
        assert_eq!(reopened.position, p.pos);
        assert_ne!(reopened.position, original.position);
    }

    #[test]
    fn checkpoint_pose_retains_signed_zero_bit_changes() {
        let mut p = player("ZeroPose");
        p.pos[0] = 0.0;
        p.yaw = 0.0;
        let mut state = PersistentPlayer::from_live(&p, OVERWORLD).unwrap();
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_some());
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());

        // Position and rotation change independently; neither may rely on the other
        // or a dirty inventory to capture the changed sign bit.
        p.pos[0] = -0.0;
        let changed_position = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        let data = PlayerData::decode_gzip(&changed_position.encode_gzip().unwrap()).unwrap();
        assert_eq!(data.position[0].to_bits(), (-0.0f64).to_bits());
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());
        p.yaw = -0.0;
        let changed_rotation = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        let data = PlayerData::decode_gzip(&changed_rotation.encode_gzip().unwrap()).unwrap();
        assert_eq!(data.rotation[0].to_bits(), (-0.0f32).to_bits());
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());
    }

    #[test]
    fn fresh_checkpoint_and_failed_enqueues_remain_dirty_until_retried() {
        let mut p = player("RetryCheckpoint");
        let mut state = PersistentPlayer::from_live(&p, OVERWORLD).unwrap();
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_some());
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());
        state.mark_checkpoint_dirty();
        p.inventory.set_known(1, Some(stone(1)));
        assert!(matches!(
            state.checkpoint(&p, OVERWORLD),
            Err(Error::NonEmptyCraftingSlots)
        ));
        p.inventory.set_known(1, None);
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_some());
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());
    }

    #[test]
    fn dimension_change_forces_checkpoint_even_if_position_and_items_did_not_change() {
        let mut p = player("RealmChange");
        p.inventory.select(3);
        p.inventory.set(39, Some(stone(12)));
        let mut state = PersistentPlayer::from_live(&p, OVERWORLD).unwrap();
        let initial = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        let unknown = List::Byte(vec![5; 32]);
        let loaded = with_tag(&initial, "UnknownUnchanged", unknown.clone());
        let mut state = PersistentPlayer::from_loaded(loaded, p.profile.uuid, OVERWORLD).unwrap();
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());

        state
            .change_dimension(&p, Dimension::Overworld, Dimension::Nether)
            .unwrap();
        assert!(matches!(
            state.snapshot(&p, OVERWORLD),
            Err(Error::WrongDimension(_))
        ));
        let next = state.checkpoint(&p, Dimension::Nether.key()).unwrap().unwrap();
        let next = PlayerData::decode_gzip(&next.encode_gzip().unwrap()).unwrap();
        assert_eq!(next.dimension, Dimension::Nether.key());
        assert_eq!(next.position, p.pos);
        assert_eq!(next.inventory.selected(), 3);
        assert_eq!(next.inventory.main_hand(), Some(stone(12)));
        assert_eq!(compound(&next).get("UnknownUnchanged"), Some(&Tag::List(unknown)));
        assert!(state.checkpoint(&p, Dimension::Nether.key()).unwrap().is_none());

        // Disconnect immediately after a subsequent switch saves the new destination as well.
        state
            .change_dimension(&p, Dimension::Nether, Dimension::End)
            .unwrap();
        p.pos = [3.0, 62.0, -7.0];
        let saved = state.into_snapshot(&p, Dimension::End.key()).unwrap();
        assert_eq!(saved.dimension, Dimension::End.key());
        assert_eq!(saved.position, [3.0, 62.0, -7.0]);
        assert_eq!(saved.inventory.main_hand(), Some(stone(12)));
    }

    #[test]
    fn rejected_dimension_changes_leave_a_clean_envelope_unchanged() {
        let mut p = player("RealmGuard");
        let mut state = PersistentPlayer::from_live(&p, OVERWORLD).unwrap();
        let before = state.checkpoint(&p, OVERWORLD).unwrap().unwrap();
        assert!(matches!(
            state.change_dimension(&p, Dimension::Nether, Dimension::End),
            Err(Error::WrongDimension(_))
        ));
        assert_eq!(
            state.change_dimension(&player("OtherRealmGuard"), Dimension::Overworld, Dimension::End),
            Err(Error::WrongPlayer)
        );
        p.inventory.set_known(1, Some(stone(1)));
        assert_eq!(
            state.change_dimension(&p, Dimension::Overworld, Dimension::End),
            Err(Error::NonEmptyCraftingSlots)
        );
        p.inventory.set_known(1, None);
        assert_eq!(
            state.snapshot(&p, OVERWORLD).unwrap().encode().unwrap(),
            before.encode().unwrap()
        );
        assert!(state.checkpoint(&p, OVERWORLD).unwrap().is_none());
    }

    #[test]
    fn refuses_unsupported_player_before_applying_any_state() {
        let mut p = player("PlayerFixture");
        let other_uuid = player("SomeoneElse").profile.uuid;
        let realm = PlayerData::new(
            p.profile.uuid,
            p.pos,
            [0.0; 2],
            p.game_mode,
            "minecraft:the_nether",
        );
        assert!(matches!(
            PersistentPlayer::from_loaded(realm, p.profile.uuid, OVERWORLD),
            Err(Error::WrongDimension(_))
        ));
        let fresh = PersistentPlayer::from_live(&p, OVERWORLD).unwrap();
        assert!(matches!(
            PersistentPlayer::from_loaded(fresh.data.clone(), other_uuid, OVERWORLD),
            Err(Error::WrongPlayer)
        ));
        let mut different_player = player("SomeoneElse");
        assert_eq!(fresh.restore(&mut different_player), Err(Error::WrongPlayer));

        let stack = Compound::new()
            .with("Slot", 0i8)
            .with("id", "minecraft:stone")
            .with("count", 1i32)
            .with(
                "components",
                Compound::new().with("minecraft:custom_data", Compound::new().with("test", 1i32)),
            );
        let opaque = with_tag(&fresh.data, "Inventory", List::Compound(vec![stack]));
        assert!(matches!(
            PersistentPlayer::from_loaded(opaque, p.profile.uuid, OVERWORLD),
            Err(Error::UnsupportedInventory)
        ));
        p.inventory.set_known(1, Some(stone(1)));
        assert!(matches!(
            fresh.into_snapshot(&p, OVERWORLD),
            Err(Error::NonEmptyCraftingSlots)
        ));
    }
}
