//! Play state packets used by the core game loop. Every packet is encoded for all supported
//! versions; where a version lacks a packet the closest equivalent is used (noted per packet).

use morecore_data::packets::{PlayC2S, PlayS2C};
use morecore_data::{SYNCED_REGISTRIES, legacy_dimension_codec, legacy_dimension_type};
use morecore_text::Text;
use morecore_types::{BlockPos, Direction, GameMode, Identifier, ProtocolVersion};

use super::{
    ClientInformation, Clientbound, CustomPayloadC2S, KeepAliveC2S, PongC2S, Property, Serverbound,
    write_text,
};
use crate::codec::{MAX_STRING, Reader, Write, write_lp_vec3, write_velocity_i16};
use crate::error::{DecodeError, EncodeError};

use ProtocolVersion::{V1_16_5, V1_21_11};

/// Writes NBT stored as a compound body (from `morecore-data`) with the root naming of `version`.
fn write_stored_nbt(out: &mut Vec<u8>, body: &[u8], version: ProtocolVersion) {
    out.write_u8(10);
    if !version.uses_nameless_network_nbt() {
        out.write_u16(0);
    }
    out.write_bytes(body);
}

/// Network id of an entry in a synced registry of `version` (entries are in network order).
pub fn synced_registry_id(version: ProtocolVersion, registry: &str, key: &str) -> Option<i32> {
    let reg = SYNCED_REGISTRIES[version.index()]
        .iter()
        .find(|r| r.id == registry)?;
    reg.entries.iter().position(|e| e.key == key).map(|i| i as i32)
}

// ------------------------------------------------------------------------------------------------
// Clientbound
// ------------------------------------------------------------------------------------------------

/// A packet whose body was encoded elsewhere (chunk data, light, tags, commands).
#[derive(Clone, Copy, Debug)]
pub struct RawPlay<'a> {
    pub kind: PlayS2C,
    pub body: &'a [u8],
}

impl Clientbound for RawPlay<'_> {
    const NAME: &'static str = "raw";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        self.kind.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_bytes(self.body);
        Ok(())
    }
}

/// Brigadier suggestions. Start and length are UTF-16 indices in the client's input.
#[derive(Clone, Debug)]
pub struct CommandSuggestions {
    pub transaction_id: i32,
    pub start: i32,
    pub length: i32,
    pub matches: Vec<String>,
}

impl Clientbound for CommandSuggestions {
    const NAME: &'static str = "tab_complete";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::TabComplete.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.transaction_id);
        out.write_varint(self.start);
        out.write_varint(self.length);
        out.write_varint(self.matches.len() as i32);
        for item in &self.matches {
            out.write_string(item);
            out.write_bool(false); // No tooltip, independent of the version's Text encoding.
        }
        Ok(())
    }
}

/// Join Game ("login" in the play state).
#[derive(Clone, Debug)]
pub struct JoinGame<'a> {
    pub entity_id: i32,
    pub hardcore: bool,
    pub game_mode: GameMode,
    pub previous_game_mode: Option<GameMode>,
    pub world_names: &'a [&'a str],
    /// Dimension type key, e.g. `minecraft:overworld`.
    pub dimension_type: &'a str,
    /// World (dimension) key, e.g. `minecraft:overworld`.
    pub world_name: &'a str,
    pub hashed_seed: i64,
    pub max_players: i32,
    pub view_distance: i32,
    pub simulation_distance: i32,
    pub reduced_debug_info: bool,
    pub enable_respawn_screen: bool,
    pub do_limited_crafting: bool,
    pub is_debug: bool,
    pub is_flat: bool,
    pub death_location: Option<(&'a str, BlockPos)>,
    pub portal_cooldown: i32,
    pub sea_level: i32,
    pub enforces_secure_chat: bool,
}

fn prev_mode(m: Option<GameMode>) -> u8 {
    m.map(GameMode::id).unwrap_or(0xFF)
}

impl Clientbound for JoinGame<'_> {
    const NAME: &'static str = "login";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Login.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i32(self.entity_id);
        out.write_bool(self.hardcore);
        if v == V1_16_5 {
            out.write_u8(self.game_mode.id());
            out.write_u8(prev_mode(self.previous_game_mode));
        }
        out.write_varint(self.world_names.len() as i32);
        for w in self.world_names {
            out.write_string_checked(w, MAX_STRING)?;
        }
        if v == V1_16_5 {
            write_stored_nbt(out, legacy_dimension_codec(), v);
            let dim = legacy_dimension_type(self.dimension_type)
                .ok_or(EncodeError::Unrepresentable("dimension type", v.name()))?;
            write_stored_nbt(out, dim, v);
            out.write_string_checked(self.world_name, MAX_STRING)?;
            out.write_i64(self.hashed_seed);
            out.write_varint(self.max_players);
            out.write_varint(self.view_distance);
            out.write_bool(self.reduced_debug_info);
            out.write_bool(self.enable_respawn_screen);
            out.write_bool(self.is_debug);
            out.write_bool(self.is_flat);
            return Ok(());
        }
        out.write_varint(self.max_players);
        out.write_varint(self.view_distance);
        out.write_varint(self.simulation_distance);
        out.write_bool(self.reduced_debug_info);
        out.write_bool(self.enable_respawn_screen);
        out.write_bool(self.do_limited_crafting);
        let dim = synced_registry_id(v, "minecraft:dimension_type", self.dimension_type)
            .ok_or(EncodeError::Unrepresentable("dimension type", v.name()))?;
        out.write_varint(dim);
        out.write_string_checked(self.world_name, MAX_STRING)?;
        out.write_i64(self.hashed_seed);
        out.write_u8(self.game_mode.id());
        out.write_u8(prev_mode(self.previous_game_mode));
        out.write_bool(self.is_debug);
        out.write_bool(self.is_flat);
        out.write_bool(self.death_location.is_some());
        if let Some((dim, pos)) = self.death_location {
            out.write_string_checked(dim, MAX_STRING)?;
            out.write_position(pos);
        }
        out.write_varint(self.portal_cooldown);
        out.write_varint(self.sea_level);
        out.write_bool(self.enforces_secure_chat);
        Ok(())
    }
}

/// Switch the player's world (or reconstruct the player after respawning).
#[derive(Clone, Debug)]
pub struct Respawn<'a> {
    /// Dimension type registry key, distinct from the world key.
    pub dimension_type: &'a str,
    pub world_name: &'a str,
    pub game_mode: GameMode,
    pub previous_game_mode: Option<GameMode>,
    pub hashed_seed: i64,
    pub is_debug: bool,
    pub is_flat: bool,
    pub death_location: Option<(&'a str, BlockPos)>,
    pub portal_cooldown: i32,
    pub sea_level: i32,
    /// Modern keep flags; in 1.16.5 any nonzero value becomes the copy-data boolean.
    pub keep_data: u8,
}

impl Respawn<'_> {
    pub const KEEP_ATTRIBUTE_MODIFIERS: u8 = 0x01;
    pub const KEEP_ENTITY_DATA: u8 = 0x02;
    pub const KEEP_ALL: u8 = Self::KEEP_ATTRIBUTE_MODIFIERS | Self::KEEP_ENTITY_DATA;
}

impl Clientbound for Respawn<'_> {
    const NAME: &'static str = "respawn";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Respawn.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            let dim = legacy_dimension_type(self.dimension_type)
                .ok_or(EncodeError::Unrepresentable("dimension type", v.name()))?;
            write_stored_nbt(out, dim, v);
        } else {
            let dim = synced_registry_id(v, "minecraft:dimension_type", self.dimension_type)
                .ok_or(EncodeError::Unrepresentable("dimension type", v.name()))?;
            out.write_varint(dim);
        }
        out.write_string_checked(self.world_name, MAX_STRING)?;
        out.write_i64(self.hashed_seed);
        out.write_u8(self.game_mode.id());
        out.write_u8(prev_mode(self.previous_game_mode));
        out.write_bool(self.is_debug);
        out.write_bool(self.is_flat);
        if v == V1_16_5 {
            out.write_bool(self.keep_data != 0);
        } else {
            out.write_bool(self.death_location.is_some());
            if let Some((dim, pos)) = self.death_location {
                out.write_string_checked(dim, MAX_STRING)?;
                out.write_position(pos);
            }
            out.write_varint(self.portal_cooldown);
            out.write_varint(self.sea_level);
            out.write_u8(self.keep_data);
        }
        Ok(())
    }
}

/// Player Abilities. Flags: 1 invulnerable, 2 flying, 4 may fly, 8 instant build.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerAbilities {
    pub flags: u8,
    pub flying_speed: f32,
    pub walking_speed: f32,
}

impl Clientbound for PlayerAbilities {
    const NAME: &'static str = "player_abilities";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Abilities.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_u8(self.flags);
        out.write_f32(self.flying_speed);
        out.write_f32(self.walking_speed);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeDifficulty {
    /// 0 peaceful, 1 easy, 2 normal, 3 hard.
    pub difficulty: u8,
    pub locked: bool,
}

impl Clientbound for ChangeDifficulty {
    const NAME: &'static str = "change_difficulty";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Difficulty.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v >= V1_21_11 {
            out.write_varint(self.difficulty as i32);
        } else {
            out.write_u8(self.difficulty);
        }
        out.write_bool(self.locked);
        Ok(())
    }
}

/// Selected hotbar slot (0–8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetHeldItem {
    pub slot: u8,
}

impl Clientbound for SetHeldItem {
    const NAME: &'static str = "set_held_slot";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::HeldItemSlot.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_u8(self.slot);
        } else {
            out.write_varint(self.slot as i32);
        }
        Ok(())
    }
}

/// World spawn point (compass target, respawn fallback).
#[derive(Clone, Debug, PartialEq)]
pub struct SetDefaultSpawnPosition<'a> {
    pub dimension: &'a str,
    pub pos: BlockPos,
    pub yaw: f32,
    pub pitch: f32,
}

impl Clientbound for SetDefaultSpawnPosition<'_> {
    const NAME: &'static str = "set_default_spawn_position";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::SpawnPosition.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        match v {
            V1_16_5 => out.write_position(self.pos),
            ProtocolVersion::V1_21_4 => {
                out.write_position(self.pos);
                out.write_f32(self.yaw);
            }
            V1_21_11 => {
                out.write_string_checked(self.dimension, MAX_STRING)?;
                out.write_position(self.pos);
                out.write_f32(self.yaw);
                out.write_f32(self.pitch);
            }
        }
        Ok(())
    }
}

/// Relative-movement flags for [`SyncPlayerPosition`] (same bits in every version for the first five).
pub mod relative {
    pub const X: u32 = 1;
    pub const Y: u32 = 2;
    pub const Z: u32 = 4;
    pub const YAW: u32 = 8;
    pub const PITCH: u32 = 16;
    pub const DELTA_X: u32 = 32;
    pub const DELTA_Y: u32 = 64;
    pub const DELTA_Z: u32 = 128;
    pub const ROTATE_DELTA: u32 = 256;
}

/// Synchronize Player Position (server teleport); the client answers with Confirm Teleportation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncPlayerPosition {
    pub teleport_id: i32,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub relative: u32,
}

impl Clientbound for SyncPlayerPosition {
    const NAME: &'static str = "player_position";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Position.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            for c in self.pos {
                out.write_f64(c);
            }
            out.write_f32(self.yaw);
            out.write_f32(self.pitch);
            out.write_u8((self.relative & 0x1F) as u8);
            out.write_varint(self.teleport_id);
        } else {
            out.write_varint(self.teleport_id);
            for c in self.pos.iter().chain(&self.velocity) {
                out.write_f64(*c);
            }
            out.write_f32(self.yaw);
            out.write_f32(self.pitch);
            out.write_u32(self.relative);
        }
        Ok(())
    }
}

/// Sets only the local camera orientation, with no movement or teleport acknowledgement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetPlayerRotation {
    pub yaw: f32,
    pub pitch: f32,
}

impl Clientbound for SetPlayerRotation {
    const NAME: &'static str = "player_rotation";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::PlayerRotation.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            return Err(EncodeError::Unrepresentable("player rotation packet", v.name()));
        }
        if !self.yaw.is_finite() || !self.pitch.is_finite() {
            return Err(EncodeError::Unrepresentable("player rotation angles", v.name()));
        }
        out.write_f32(self.yaw);
        if v == V1_21_11 {
            out.write_bool(false); // absolute yaw
        }
        out.write_f32(self.pitch);
        if v == V1_21_11 {
            out.write_bool(false); // absolute pitch
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum LookAnchor {
    Feet = 0,
    Eyes = 1,
}

/// Camera-only look at an entity. Clients without that entity use the anchored fallback point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookAtEntity {
    pub from: LookAnchor,
    pub target_id: i32,
    pub target: LookAnchor,
    pub fallback_pos: [f64; 3],
}

impl Clientbound for LookAtEntity {
    const NAME: &'static str = "face_player";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            None
        } else {
            PlayS2C::FacePlayer.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 || !self.fallback_pos.iter().all(|coordinate| coordinate.is_finite()) {
            return Err(EncodeError::Unrepresentable("look-at entity", v.name()));
        }
        out.write_varint(self.from as i32);
        for coord in self.fallback_pos {
            out.write_f64(coord);
        }
        out.write_bool(true);
        out.write_varint(self.target_id);
        out.write_varint(self.target as i32);
        Ok(())
    }
}

macro_rules! varint_packet {
    ($(#[$meta:meta])* $name:ident, $wire:literal, $variant:ident, $field:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name {
            pub $field: i32,
        }

        impl Clientbound for $name {
            const NAME: &'static str = $wire;

            fn id(&self, v: ProtocolVersion) -> Option<i32> {
                PlayS2C::$variant.id(v)
            }

            fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
                out.write_varint(self.$field);
                Ok(())
            }
        }
    };
}

varint_packet!(
    /// Server view distance in chunks.
    SetViewDistance,
    "set_chunk_cache_radius",
    UpdateViewDistance,
    distance
);
varint_packet!(
    /// Simulation distance; not sent to 1.16.5 (no such packet).
    SetSimulationDistance,
    "set_simulation_distance",
    SimulationDistance,
    distance
);
varint_packet!(
    /// Chunk batch end with the number of chunks sent (1.20.2+).
    ChunkBatchFinished,
    "chunk_batch_finished",
    ChunkBatchFinished,
    size
);

/// Center of the client's chunk cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetCenterChunk {
    pub x: i32,
    pub z: i32,
}

impl Clientbound for SetCenterChunk {
    const NAME: &'static str = "set_chunk_cache_center";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::UpdateViewPosition.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.x);
        out.write_varint(self.z);
        Ok(())
    }
}

/// Chunk batch start (1.20.2+).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ChunkBatchStart;

impl Clientbound for ChunkBatchStart {
    const NAME: &'static str = "chunk_batch_start";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::ChunkBatchStart.id(v)
    }

    fn encode_body(&self, _: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        Ok(())
    }
}

/// Game event ids.
pub mod game_event {
    pub const NO_RESPAWN_BLOCK: u8 = 0;
    pub const START_RAINING: u8 = 1;
    pub const STOP_RAINING: u8 = 2;
    pub const CHANGE_GAME_MODE: u8 = 3;
    pub const WIN_GAME: u8 = 4;
    pub const RAIN_LEVEL: u8 = 7;
    pub const THUNDER_LEVEL: u8 = 8;
    pub const IMMEDIATE_RESPAWN: u8 = 11;
    /// 1.20.3+: the client waits for chunks around the player before closing the loading screen.
    pub const LEVEL_CHUNKS_LOAD_START: u8 = 13;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GameEvent {
    pub event: u8,
    pub value: f32,
}

impl Clientbound for GameEvent {
    const NAME: &'static str = "game_event";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::GameStateChange.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if self.event == game_event::LEVEL_CHUNKS_LOAD_START && v == V1_16_5 {
            return Err(EncodeError::Unrepresentable("game event 13", v.name()));
        }
        out.write_u8(self.event);
        out.write_f32(self.value);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeepAliveS2C {
    pub id: i64,
}

impl Clientbound for KeepAliveS2C {
    const NAME: &'static str = "keep_alive";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::KeepAlive.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i64(self.id);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayDisconnect {
    pub reason: Text,
}

impl Clientbound for PlayDisconnect {
    const NAME: &'static str = "disconnect";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::KickDisconnect.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_text(out, &self.reason, v)
    }
}

/// Player list (tab) actions.
pub mod player_info {
    pub const ADD_PLAYER: u8 = 0x01;
    pub const INITIALIZE_CHAT: u8 = 0x02;
    pub const UPDATE_GAME_MODE: u8 = 0x04;
    pub const UPDATE_LISTED: u8 = 0x08;
    pub const UPDATE_LATENCY: u8 = 0x10;
    pub const UPDATE_DISPLAY_NAME: u8 = 0x20;
    pub const UPDATE_LIST_ORDER: u8 = 0x40;
    pub const UPDATE_HAT: u8 = 0x80;
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerInfoEntry {
    pub uuid: u128,
    pub name: String,
    pub properties: Vec<Property>,
    pub game_mode: GameMode,
    pub listed: bool,
    pub latency: i32,
    pub display_name: Option<Text>,
    pub list_order: i32,
    pub show_hat: bool,
}

/// Player Info Update. 1.16.5 has one action per packet: `ADD_PLAYER` (which also carries game
/// mode, latency and display name) or exactly one of the update actions; other combinations are
/// rejected for 1.16.5 and must be sent as separate packets.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerInfoUpdate {
    pub actions: u8,
    pub entries: Vec<PlayerInfoEntry>,
}

impl PlayerInfoUpdate {
    fn legacy_action(&self) -> Option<i32> {
        use player_info::*;
        let a = self.actions & !(INITIALIZE_CHAT | UPDATE_LISTED | UPDATE_LIST_ORDER | UPDATE_HAT);
        if a & ADD_PLAYER != 0 {
            return Some(0);
        }
        match a {
            UPDATE_GAME_MODE => Some(1),
            UPDATE_LATENCY => Some(2),
            UPDATE_DISPLAY_NAME => Some(3),
            _ => None,
        }
    }
}

impl Clientbound for PlayerInfoUpdate {
    const NAME: &'static str = "player_info_update";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::PlayerInfo.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        use player_info::*;
        if v == V1_16_5 {
            let action = self
                .legacy_action()
                .ok_or(EncodeError::Unrepresentable("player info actions", v.name()))?;
            out.write_varint(action);
            out.write_varint(self.entries.len() as i32);
            for e in &self.entries {
                out.write_uuid(e.uuid);
                if action == 0 {
                    out.write_string_checked(&e.name, 16)?;
                    Property::write_all(&e.properties, out)?;
                }
                if action == 0 || action == 1 {
                    out.write_varint(i32::from(e.game_mode.id()));
                }
                if action == 0 || action == 2 {
                    out.write_varint(e.latency);
                }
                if action == 0 || action == 3 {
                    out.write_bool(e.display_name.is_some());
                    if let Some(d) = &e.display_name {
                        write_text(out, d, v)?;
                    }
                }
            }
            return Ok(());
        }
        out.write_u8(self.actions);
        out.write_varint(self.entries.len() as i32);
        for e in &self.entries {
            out.write_uuid(e.uuid);
            if self.actions & ADD_PLAYER != 0 {
                out.write_string_checked(&e.name, 16)?;
                Property::write_all(&e.properties, out)?;
            }
            if self.actions & INITIALIZE_CHAT != 0 {
                // No chat session: the server does not relay signed chat.
                out.write_bool(false);
            }
            if self.actions & UPDATE_GAME_MODE != 0 {
                out.write_varint(i32::from(e.game_mode.id()));
            }
            if self.actions & UPDATE_LISTED != 0 {
                out.write_bool(e.listed);
            }
            if self.actions & UPDATE_LATENCY != 0 {
                out.write_varint(e.latency);
            }
            if self.actions & UPDATE_DISPLAY_NAME != 0 {
                out.write_bool(e.display_name.is_some());
                if let Some(d) = &e.display_name {
                    write_text(out, d, v)?;
                }
            }
            if self.actions & UPDATE_LIST_ORDER != 0 {
                out.write_varint(e.list_order);
            }
            if self.actions & UPDATE_HAT != 0 {
                out.write_bool(e.show_hat);
            }
        }
        Ok(())
    }
}

/// Player Info Remove (1.19.3+); for 1.16.5 the `remove_player` action of Player Info.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerInfoRemove {
    pub uuids: Vec<u128>,
}

impl Clientbound for PlayerInfoRemove {
    const NAME: &'static str = "player_info_remove";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::PlayerInfo.id(v)
        } else {
            PlayS2C::PlayerRemove.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_varint(4);
        }
        out.write_varint(self.uuids.len() as i32);
        for u in &self.uuids {
            out.write_uuid(*u);
        }
        Ok(())
    }
}

/// System chat message or action bar text (for 1.16.5: Chat Message with position 1 or 2).
#[derive(Clone, Debug, PartialEq)]
pub struct SystemChat {
    pub content: Text,
    pub overlay: bool,
}

impl Clientbound for SystemChat {
    const NAME: &'static str = "system_chat";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::Chat.id(v)
        } else {
            PlayS2C::SystemChat.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_text(out, &self.content, v)?;
        if v == V1_16_5 {
            out.write_u8(if self.overlay { 2 } else { 1 });
            out.write_uuid(0);
        } else {
            out.write_bool(self.overlay);
        }
        Ok(())
    }
}

/// Native title-command action bar packet. Legacy clients multiplex it into Title.
#[derive(Clone, Debug, PartialEq)]
pub struct ActionBar {
    pub content: Text,
}

impl Clientbound for ActionBar {
    const NAME: &'static str = "action_bar";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::Title.id(v)
        } else {
            PlayS2C::ActionBar.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_varint(2);
        }
        write_text(out, &self.content, v)
    }
}

/// Native title-command packets other than ActionBar. Legacy Title multiplexes these actions.
#[derive(Clone, Debug, PartialEq)]
pub enum TitleDisplay {
    Title(Text),
    Subtitle(Text),
    Times { fade_in: i32, stay: i32, fade_out: i32 },
    Clear { reset: bool },
}

impl Clientbound for TitleDisplay {
    const NAME: &'static str = "title_display";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            return PlayS2C::Title.id(v);
        }
        let packet = match self {
            Self::Title(_) => PlayS2C::SetTitleText,
            Self::Subtitle(_) => PlayS2C::SetTitleSubtitle,
            Self::Times { .. } => PlayS2C::SetTitleTime,
            Self::Clear { .. } => PlayS2C::ClearTitles,
        };
        packet.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_varint(match self {
                Self::Title(_) => 0,
                Self::Subtitle(_) => 1,
                Self::Times { .. } => 3,
                Self::Clear { reset: false } => 4,
                Self::Clear { reset: true } => 5,
            });
        }
        match self {
            Self::Title(t) | Self::Subtitle(t) => write_text(out, t, v)?,
            Self::Times {
                fade_in,
                stay,
                fade_out,
            } => {
                for ticks in [fade_in, stay, fade_out] {
                    out.write_i32(*ticks);
                }
            }
            Self::Clear { reset } if v != V1_16_5 => out.write_bool(*reset),
            Self::Clear { .. } => {}
        }
        Ok(())
    }
}

/// Notify the dead player; legacy clients receive the death action of Combat Event.
#[derive(Clone, Debug, PartialEq)]
pub struct CombatDeath {
    pub player_id: i32,
    pub message: Text,
}

impl Clientbound for CombatDeath {
    const NAME: &'static str = "death_combat_event";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::CombatEvent.id(v)
        } else {
            PlayS2C::DeathCombatEvent.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_varint(2);
        }
        out.write_varint(self.player_id);
        if v == V1_16_5 {
            out.write_i32(-1); // No killing entity.
        }
        write_text(out, &self.message, v)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TabListHeaderFooter {
    pub header: Text,
    pub footer: Text,
}

impl Clientbound for TabListHeaderFooter {
    const NAME: &'static str = "tab_list";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::PlayerlistHeader.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_text(out, &self.header, v)?;
        write_text(out, &self.footer, v)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateTime {
    pub world_age: i64,
    pub time_of_day: i64,
    /// Whether the client advances the day time between updates.
    pub ticking: bool,
}

impl Clientbound for UpdateTime {
    const NAME: &'static str = "set_time";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::UpdateTime.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i64(self.world_age);
        if v == V1_16_5 {
            // Negative day time stops the client's day cycle.
            let t = if self.ticking {
                self.time_of_day
            } else if self.time_of_day == 0 {
                -1
            } else {
                -self.time_of_day.abs()
            };
            out.write_i64(t);
        } else {
            out.write_i64(self.time_of_day);
            out.write_bool(self.ticking);
        }
        Ok(())
    }
}

/// How an entity type is spawned on 1.16.5, which had separate packets per kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnKind {
    Player,
    Living,
    Object,
}

/// Spawn Entity (players included). `entity_type` is the id for the target version: callers
/// remap canonical ids with `morecore_data::remap::entity_type` and skip unrepresentable types.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnEntity {
    pub entity_id: i32,
    pub uuid: u128,
    pub entity_type: i32,
    pub kind: SpawnKind,
    pub pos: [f64; 3],
    pub pitch: f32,
    pub yaw: f32,
    pub head_yaw: f32,
    pub data: i32,
    pub velocity: [f64; 3],
}

impl Clientbound for SpawnEntity {
    const NAME: &'static str = "add_entity";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        match (v, self.kind) {
            (V1_16_5, SpawnKind::Player) => PlayS2C::NamedEntitySpawn.id(v),
            (V1_16_5, SpawnKind::Living) => PlayS2C::SpawnEntityLiving.id(v),
            _ => PlayS2C::SpawnEntity.id(v),
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        out.write_uuid(self.uuid);
        if v == V1_16_5 {
            match self.kind {
                SpawnKind::Player => {
                    for c in self.pos {
                        out.write_f64(c);
                    }
                    out.write_angle(self.yaw);
                    out.write_angle(self.pitch);
                }
                SpawnKind::Living => {
                    out.write_varint(self.entity_type);
                    for c in self.pos {
                        out.write_f64(c);
                    }
                    out.write_angle(self.yaw);
                    out.write_angle(self.pitch);
                    out.write_angle(self.head_yaw);
                    write_velocity_i16(out, self.velocity);
                }
                SpawnKind::Object => {
                    out.write_varint(self.entity_type);
                    for c in self.pos {
                        out.write_f64(c);
                    }
                    out.write_angle(self.pitch);
                    out.write_angle(self.yaw);
                    out.write_i32(self.data);
                    write_velocity_i16(out, self.velocity);
                }
            }
            return Ok(());
        }
        out.write_varint(self.entity_type);
        for c in self.pos {
            out.write_f64(c);
        }
        if v >= V1_21_11 {
            write_lp_vec3(out, self.velocity);
        }
        out.write_angle(self.pitch);
        out.write_angle(self.yaw);
        out.write_angle(self.head_yaw);
        out.write_varint(self.data);
        if v < V1_21_11 {
            write_velocity_i16(out, self.velocity);
        }
        Ok(())
    }
}

/// Spawn appearance of a falling block, independent of server-side entity
/// creation or tracking. The object data is the target client's block-state id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FallingBlockAppearance {
    pub entity_id: i32,
    pub uuid: u128,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    pub state: u16,
}

impl FallingBlockAppearance {
    pub fn packet(self, v: ProtocolVersion) -> Result<SpawnEntity, EncodeError> {
        if self.entity_id <= 0
            || self.uuid == 0
            || self
                .pos
                .iter()
                .chain(&self.velocity)
                .any(|value| !value.is_finite())
        {
            return Err(EncodeError::Unrepresentable(
                "falling block identity or coordinates",
                v.name(),
            ));
        }
        let block = morecore_data::BlockState(self.state);
        if !block.is_valid() || block.is_air() {
            return Err(EncodeError::Unrepresentable("falling block state", v.name()));
        }
        let entity_type = morecore_data::registry::id(v, "entity_type", "falling_block").ok_or(
            EncodeError::Unrepresentable("falling block entity type", v.name()),
        )?;
        let data = i32::from(morecore_data::remap::block_state(v, self.state));
        if data == 0 {
            return Err(EncodeError::Unrepresentable("falling block state", v.name()));
        }
        Ok(SpawnEntity {
            entity_id: self.entity_id,
            uuid: self.uuid,
            entity_type,
            kind: SpawnKind::Object,
            pos: self.pos,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data,
            velocity: self.velocity,
        })
    }
}

/// Wire appearance of an item entity. Does not create, track or collect an entity on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemEntityAppearance {
    pub entity_id: i32,
    pub uuid: u128,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    pub stack: ItemStack,
}

impl ItemEntityAppearance {
    /// Build the spawn and initial metadata in send order. Use the existing entity removal
    /// packet when the entity is no longer visible.
    pub fn packets(self, v: ProtocolVersion) -> Result<(SpawnEntity, SetEntityData), EncodeError> {
        if self
            .pos
            .iter()
            .chain(&self.velocity)
            .any(|value| !value.is_finite())
        {
            return Err(EncodeError::Unrepresentable("item entity coordinates", v.name()));
        }
        let entity_type = morecore_data::registry::id(v, "entity_type", "item")
            .ok_or(EncodeError::Unrepresentable("item entity type", v.name()))?;
        Ok((
            SpawnEntity {
                entity_id: self.entity_id,
                uuid: self.uuid,
                entity_type,
                kind: SpawnKind::Object,
                pos: self.pos,
                pitch: 0.0,
                yaw: 0.0,
                head_yaw: 0.0,
                data: 0,
                velocity: self.velocity,
            },
            self.stack_metadata(v)?,
        ))
    }

    /// The same metadata after a stack size change; position is not part of this packet.
    pub fn stack_metadata(self, v: ProtocolVersion) -> Result<SetEntityData, EncodeError> {
        validate_metadata_item(&self.stack, v)?;
        Ok(SetEntityData {
            entity_id: self.entity_id,
            entries: vec![(entity_data::item_stack(v), MetaValue::ItemStack(Some(self.stack)))],
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoveEntities {
    pub ids: Vec<i32>,
}

impl Clientbound for RemoveEntities {
    const NAME: &'static str = "remove_entities";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::EntityDestroy.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.ids.len() as i32);
        for id in &self.ids {
            out.write_varint(*id);
        }
        Ok(())
    }
}

/// Notify a viewer of an already committed item pickup. No inventory or
/// entity lifecycle changes are performed by this packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CollectItem {
    pub item_entity_id: i32,
    pub collector_entity_id: i32,
    pub count: i32,
}

impl Clientbound for CollectItem {
    const NAME: &'static str = "collect";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Collect.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.item_entity_id);
        out.write_varint(self.collector_entity_id);
        out.write_varint(self.count);
        Ok(())
    }
}

/// Relative entity movement; deltas are in 1/4096 block (`(new * 4096) - (old * 4096)`), so moves
/// longer than 8 blocks must use [`TeleportEntity`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveEntity {
    pub entity_id: i32,
    pub delta: Option<[i16; 3]>,
    pub rotation: Option<(f32, f32)>,
    pub on_ground: bool,
}

impl Clientbound for MoveEntity {
    const NAME: &'static str = "move_entity";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        match (self.delta.is_some(), self.rotation.is_some()) {
            (true, false) => PlayS2C::RelEntityMove.id(v),
            (true, true) => PlayS2C::EntityMoveLook.id(v),
            (false, true) => PlayS2C::EntityLook.id(v),
            // Nothing changed: a zero move keeps the on-ground flag in sync.
            (false, false) => PlayS2C::RelEntityMove.id(v),
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        if self.delta.is_some() || self.rotation.is_none() {
            for d in self.delta.unwrap_or([0; 3]) {
                out.write_i16(d);
            }
        }
        if let Some((yaw, pitch)) = self.rotation {
            out.write_angle(yaw);
            out.write_angle(pitch);
        }
        out.write_bool(self.on_ground);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotateHead {
    pub entity_id: i32,
    pub head_yaw: f32,
}

impl Clientbound for RotateHead {
    const NAME: &'static str = "rotate_head";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::EntityHeadRotation.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        out.write_angle(self.head_yaw);
        Ok(())
    }
}

/// Absolute entity position (1.16.5: Entity Teleport; 1.21.2+: Entity Position Sync).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeleportEntity {
    pub entity_id: i32,
    pub pos: [f64; 3],
    pub velocity: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
}

impl Clientbound for TeleportEntity {
    const NAME: &'static str = "entity_position_sync";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::EntityTeleport.id(v)
        } else {
            PlayS2C::SyncEntityPosition.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        for c in self.pos {
            out.write_f64(c);
        }
        if v == V1_16_5 {
            out.write_angle(self.yaw);
            out.write_angle(self.pitch);
        } else {
            for c in self.velocity {
                out.write_f64(c);
            }
            out.write_f32(self.yaw);
            out.write_f32(self.pitch);
        }
        out.write_bool(self.on_ground);
        Ok(())
    }
}

/// Entity animation: 0 swing main arm, 2 wake up, 3 swing offhand, 4 critical, 5 magic critical.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityAnimation {
    pub entity_id: i32,
    pub animation: u8,
}

impl Clientbound for EntityAnimation {
    const NAME: &'static str = "animate";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Animation.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        out.write_u8(self.animation);
        Ok(())
    }
}

/// Unload a chunk column on the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForgetChunk {
    pub x: i32,
    pub z: i32,
}

impl Clientbound for ForgetChunk {
    const NAME: &'static str = "forget_level_chunk";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::UnloadChunk.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_i32(self.x);
            out.write_i32(self.z);
        } else {
            out.write_i32(self.z);
            out.write_i32(self.x);
        }
        Ok(())
    }
}

/// Single block change; `state` is the canonical state id (remapped per version here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockUpdate {
    pub pos: BlockPos,
    pub state: u16,
}

impl Clientbound for BlockUpdate {
    const NAME: &'static str = "block_update";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::BlockChange.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_position(self.pos);
        out.write_varint(morecore_data::remap::block_state(v, self.state) as i32);
        Ok(())
    }
}

/// Native bell block action. Its registry value is a block id, not a state id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BellRingAnimation {
    pub pos: BlockPos,
    pub face: Direction,
}

impl Clientbound for BellRingAnimation {
    const NAME: &'static str = "bell_ring_animation";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::BlockAction.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if !self.face.is_horizontal() {
            return Err(EncodeError::Unrepresentable("vertical bell strike", v.name()));
        }
        let bell = morecore_data::registry::id(v, "block", "bell")
            .ok_or(EncodeError::Unrepresentable("bell registry entry", v.name()))?;
        out.write_position(self.pos);
        out.write_u8(1); // Bell action: ring/swing.
        out.write_u8(self.face.id() as u8);
        out.write_varint(bell);
        Ok(())
    }
}

/// Block Changed Ack (1.19+): the client's block predictions up to `sequence` are settled; block
/// updates the server sent for them before this packet now apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockChangedAck {
    pub sequence: i32,
}

impl Clientbound for BlockChangedAck {
    const NAME: &'static str = "block_changed_ack";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            None
        } else {
            PlayS2C::AcknowledgePlayerDigging.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.sequence);
        Ok(())
    }
}

/// 1.16.5 Acknowledge Player Digging: the result of one digging action and the block's state now
/// (canonical id, remapped here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyDiggingAck {
    pub pos: BlockPos,
    pub state: u16,
    pub action: PlayerActionKind,
    pub successful: bool,
}

impl Clientbound for LegacyDiggingAck {
    const NAME: &'static str = "acknowledge_player_digging";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::AcknowledgePlayerDigging.id(v)
        } else {
            None
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_position(self.pos);
        out.write_varint(i32::from(morecore_data::remap::block_state(v, self.state)));
        out.write_varint(self.action.wire());
        out.write_bool(self.successful);
        Ok(())
    }
}

/// Level event 2001: block break particles and sound of `state` (canonical state id) at `pos`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockDestroyEffect {
    pub pos: BlockPos,
    pub state: u16,
}

impl BlockDestroyEffect {
    const EVENT: i32 = 2001;
}

impl Clientbound for BlockDestroyEffect {
    const NAME: &'static str = "level_event";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::WorldEvent.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i32(Self::EVENT);
        out.write_position(self.pos);
        out.write_i32(i32::from(morecore_data::remap::block_state(v, self.state)));
        out.write_bool(false);
        Ok(())
    }
}

/// Only particles whose options have no extra wire fields in any supported version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlainParticleKind {
    Crit,
    Flame,
    HappyVillager,
    Heart,
    Note,
    Smoke,
}

impl PlainParticleKind {
    pub const ALL: [Self; 6] = [
        Self::Crit,
        Self::Flame,
        Self::HappyVillager,
        Self::Heart,
        Self::Note,
        Self::Smoke,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Crit => "crit",
            Self::Flame => "flame",
            Self::HappyVillager => "happy_villager",
            Self::Heart => "heart",
            Self::Note => "note",
            Self::Smoke => "smoke",
        }
    }
}

/// Bounded plain particles with optional long-distance delivery and no type-specific payload.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlainParticle {
    pub kind: PlainParticleKind,
    pub long_distance: bool,
    pub pos: [f64; 3],
    pub delta: [f32; 3],
    pub speed: f32,
    pub count: i32,
}

impl PlainParticle {
    pub const MAX_DELTA: f32 = 4.0;
    pub const MAX_SPEED: i32 = 2;
    pub const MAX_COUNT: i32 = 32;
}

impl Clientbound for PlainParticle {
    const NAME: &'static str = "world_particles";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::WorldParticles.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        let kind = morecore_data::registry::id(v, "particle_type", self.kind.name())
            .ok_or(EncodeError::Unrepresentable("plain particle type", v.name()))?;
        if !self.pos.iter().all(|coordinate| coordinate.is_finite()) {
            return Err(EncodeError::Unrepresentable("plain particle position", v.name()));
        }
        if !self
            .delta
            .iter()
            .all(|v| (-Self::MAX_DELTA..=Self::MAX_DELTA).contains(v))
            || !(0.0..=Self::MAX_SPEED as f32).contains(&self.speed)
            || !(0..=Self::MAX_COUNT).contains(&self.count)
        {
            return Err(EncodeError::Unrepresentable("plain particle options", v.name()));
        }
        if v == V1_16_5 {
            out.write_i32(kind);
        }
        out.write_bool(self.long_distance); // long distance / override limiter
        if v != V1_16_5 {
            out.write_bool(false); // always show
        }
        for coord in self.pos {
            out.write_f64(coord);
        }
        for offset in self.delta {
            out.write_f32(offset);
        }
        out.write_f32(self.speed);
        out.write_i32(self.count); // 0 is the native single directional particle
        if v != V1_16_5 {
            out.write_varint(kind);
        }
        Ok(())
    }
}

/// Stops selected native sound channels. Categories are intentionally common to all versions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SoundCategory {
    Master,
    Music,
    Record,
    Weather,
    Block,
    Hostile,
    Neutral,
    Player,
    Ambient,
    Voice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StopSound<'a> {
    pub category: Option<SoundCategory>,
    pub sound: Option<&'a Identifier>,
}

impl Clientbound for StopSound<'_> {
    const NAME: &'static str = "stop_sound";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::StopSound.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_u8(u8::from(self.category.is_some()) | (u8::from(self.sound.is_some()) << 1));
        if let Some(category) = self.category {
            out.write_varint(category as i32);
        }
        if let Some(sound) = self.sound {
            out.write_string_checked(sound.as_str(), MAX_STRING)?;
        }
        Ok(())
    }
}

/// A positional command sound with the vanilla variable-range holder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CommandSound<'a> {
    pub category: SoundCategory,
    pub sound: &'a Identifier,
    pub pos: [f64; 3],
    pub volume: f32,
    pub pitch: f32,
    pub seed: i64,
}

impl Clientbound for CommandSound<'_> {
    const NAME: &'static str = "sound_effect";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::NamedSoundEffect.id(v)
        } else {
            PlayS2C::SoundEffect.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        let coords = self.pos.map(|component| component * 8.0);
        if !coords
            .iter()
            .all(|coordinate| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(coordinate))
        {
            return Err(EncodeError::Unrepresentable("command sound coordinate", v.name()));
        }
        if v != V1_16_5 {
            out.write_varint(0); // inline holder
        }
        out.write_string_checked(self.sound.as_str(), MAX_STRING)?;
        if v != V1_16_5 {
            out.write_bool(false); // variable audible range
        }
        out.write_varint(self.category as i32);
        for coord in coords {
            out.write_i32(coord as i32);
        }
        out.write_f32(self.volume);
        out.write_f32(self.pitch);
        if v != V1_16_5 {
            out.write_i64(self.seed);
        }
        Ok(())
    }
}

/// A named sound in the blocks category, centered on a block coordinate.
/// Modern inline holders avoid relying on registry ID remapping; legacy clients
/// receive the equivalent named sound effect without a seed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockSound<'a> {
    pub sound: &'a str,
    pub pos: BlockPos,
    pub volume: f32,
    pub pitch: f32,
    pub seed: i64,
}

impl Clientbound for BlockSound<'_> {
    const NAME: &'static str = "sound_effect";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::NamedSoundEffect.id(v)
        } else {
            PlayS2C::SoundEffect.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if !Identifier::parse(self.sound).is_ok_and(|id| id.as_str() == self.sound && !id.path().is_empty()) {
            return Err(EncodeError::Unrepresentable("block sound identifier", v.name()));
        }
        if !self.volume.is_finite() || self.volume < 0.0 || !self.pitch.is_finite() || self.pitch < 0.0 {
            return Err(EncodeError::Unrepresentable(
                "block sound volume or pitch",
                v.name(),
            ));
        }
        let coordinate = |value: i32| {
            value
                .checked_mul(8)
                .and_then(|value| value.checked_add(4))
                .ok_or(EncodeError::Unrepresentable("block sound coordinate", v.name()))
        };
        let [x, y, z] = [
            coordinate(self.pos.x)?,
            coordinate(self.pos.y)?,
            coordinate(self.pos.z)?,
        ];

        if v != V1_16_5 {
            out.write_varint(0); // inline holder
        }
        out.write_string_checked(self.sound, MAX_STRING)?;
        if v != V1_16_5 {
            out.write_bool(false); // no fixed audible range
        }
        out.write_varint(4); // BLOCKS
        out.write_i32(x);
        out.write_i32(y);
        out.write_i32(z);
        out.write_f32(self.volume);
        out.write_f32(self.pitch);
        if v != V1_16_5 {
            out.write_i64(self.seed);
        }
        Ok(())
    }
}

/// Open a standard 27-slot chest screen in a server-managed window.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenChestScreen {
    pub window_id: u8,
    pub title: Text,
}

impl Clientbound for OpenChestScreen {
    const NAME: &'static str = "open_window";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::OpenWindow.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_menu_screen(out, v, self.window_id, &self.title, "generic_9x3")
    }
}

/// Open a standard 54-slot double-chest screen in a server-managed window.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenDoubleChestScreen {
    pub window_id: u8,
    pub title: Text,
}

impl Clientbound for OpenDoubleChestScreen {
    const NAME: &'static str = "open_window";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::OpenWindow.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_menu_screen(out, v, self.window_id, &self.title, "generic_9x6")
    }
}

/// Open the real crafting menu: output, nine cells, 36 player slots.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenCraftingScreen {
    pub window_id: u8,
    pub title: Text,
}

impl Clientbound for OpenCraftingScreen {
    const NAME: &'static str = "open_window";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::OpenWindow.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_menu_screen(out, v, self.window_id, &self.title, "crafting")
    }
}

/// Open the real furnace menu: input, fuel, result, and 36 ordinary slots.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenFurnaceScreen {
    pub window_id: u8,
    pub title: Text,
}

impl Clientbound for OpenFurnaceScreen {
    const NAME: &'static str = "open_window";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::OpenWindow.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_menu_screen(out, v, self.window_id, &self.title, "furnace")
    }
}

/// A live menu property: burn time and progress are signed 16-bit integers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetContainerProperty {
    pub window_id: u8,
    pub property: i16,
    pub value: i16,
}

impl Clientbound for SetContainerProperty {
    const NAME: &'static str = "craft_progress_bar";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::CraftProgressBar.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_u8(self.window_id);
        } else {
            out.write_varint(i32::from(self.window_id));
        }
        out.write_i16(self.property);
        out.write_i16(self.value);
        Ok(())
    }
}

fn write_menu_screen(
    out: &mut Vec<u8>,
    v: ProtocolVersion,
    window_id: u8,
    title: &Text,
    menu: &'static str,
) -> Result<(), EncodeError> {
    if !(1..=127).contains(&window_id) {
        return Err(EncodeError::Unrepresentable("menu window id", v.name()));
    }
    let menu =
        morecore_data::registry::id(v, "menu", menu).ok_or(EncodeError::Unrepresentable(menu, v.name()))?;
    out.write_varint(i32::from(window_id));
    out.write_varint(menu);
    write_text(out, title, v)
}

/// Server-authoritative container close (the ID is an unsigned byte on legacy clients).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CloseContainer {
    pub window_id: u8,
}

impl Clientbound for CloseContainer {
    const NAME: &'static str = "close_window";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::CloseWindow.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_u8(self.window_id);
        } else {
            out.write_varint(i32::from(self.window_id));
        }
        Ok(())
    }
}

/// Set Container Slot: one slot of a window (window 0 is the player's inventory).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetContainerSlot {
    pub window_id: i8,
    pub state_id: i32,
    pub slot: i16,
    pub item: Option<ItemStack>,
}

impl Clientbound for SetContainerSlot {
    const NAME: &'static str = "container_set_slot";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::SetSlot.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_i8(self.window_id);
        } else {
            out.write_varint(i32::from(self.window_id));
            out.write_varint(self.state_id);
        }
        out.write_i16(self.slot);
        ItemStack::write_optional(self.item.as_ref(), out, v)?;
        Ok(())
    }
}

/// Equipment slot ids of Set Equipment (the same in all supported versions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EquipmentSlot {
    MainHand = 0,
    OffHand = 1,
    Feet = 2,
    Legs = 3,
    Chest = 4,
    Head = 5,
}

impl EquipmentSlot {
    pub const ALL: [EquipmentSlot; 6] = [
        Self::MainHand,
        Self::OffHand,
        Self::Feet,
        Self::Legs,
        Self::Chest,
        Self::Head,
    ];
}

/// Set Equipment: what an entity holds and wears. Must not be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetEquipment {
    pub entity_id: i32,
    pub items: Vec<(EquipmentSlot, Option<ItemStack>)>,
}

impl Clientbound for SetEquipment {
    const NAME: &'static str = "set_equipment";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if self.items.is_empty() {
            None
        } else {
            PlayS2C::EntityEquipment.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        for (i, (slot, item)) in self.items.iter().enumerate() {
            let more = if i + 1 < self.items.len() { 0x80 } else { 0 };
            out.write_u8(*slot as u8 | more);
            ItemStack::write_optional(item.as_ref(), out, v)?;
        }
        Ok(())
    }
}

/// Plugin message in the play state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayCustomPayload<'a> {
    pub channel: &'a str,
    pub data: &'a [u8],
}

impl Clientbound for PlayCustomPayload<'_> {
    const NAME: &'static str = "custom_payload";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::CustomPayload.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_string_checked(self.channel, MAX_STRING)?;
        out.write_bytes(self.data);
        Ok(())
    }
}

/// Entity event (status byte), e.g. 24–28 set the player's operator level 0–4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntityEvent {
    pub entity_id: i32,
    pub event: i8,
}

impl Clientbound for EntityEvent {
    const NAME: &'static str = "entity_event";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::EntityStatus.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i32(self.entity_id);
        out.write_i8(self.event);
        Ok(())
    }
}

/// Modern environmental damage notification with no causing entity or location.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvironmentalDamageEvent {
    pub entity_id: i32,
    pub source: &'static str,
}

impl Clientbound for EnvironmentalDamageEvent {
    const NAME: &'static str = "damage_event";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::DamageEvent.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        let kind = synced_registry_id(v, "minecraft:damage_type", self.source).ok_or(
            EncodeError::Unrepresentable("environmental damage source", v.name()),
        )?;
        out.write_varint(self.entity_id);
        out.write_varint(kind);
        out.write_varint(0); // No causing entity (wire ids are offset by one).
        out.write_varint(0); // No directly damaging entity.
        out.write_bool(false);
        Ok(())
    }
}

/// Modern hurt feedback. Legacy servers use Entity Event 2 instead.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HurtAnimation {
    pub entity_id: i32,
    pub yaw: f32,
}

impl Clientbound for HurtAnimation {
    const NAME: &'static str = "hurt_animation";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::HurtAnimation.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            return Err(EncodeError::UnsupportedPacket(Self::NAME, v.name()));
        }
        if !self.yaw.is_finite() {
            return Err(EncodeError::Unrepresentable(
                "non-finite hurt animation yaw",
                v.name(),
            ));
        }
        out.write_varint(self.entity_id);
        out.write_f32(self.yaw);
        Ok(())
    }
}

/// Set Health: the player's health, food and saturation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetHealth {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
}

impl Clientbound for SetHealth {
    const NAME: &'static str = "set_health";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::UpdateHealth.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_f32(self.health);
        out.write_varint(self.food);
        out.write_f32(self.saturation);
        Ok(())
    }
}

/// Set Experience: progress through the current level (0..1), level and total points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetExperience {
    pub progress: f32,
    pub level: i32,
    pub total: i32,
}

impl Clientbound for SetExperience {
    const NAME: &'static str = "set_experience";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Experience.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_f32(self.progress);
        out.write_varint(self.level);
        out.write_varint(self.total);
        Ok(())
    }
}

/// Complete contents of an open container (window 0 is the player's inventory).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetContainerContent<'a> {
    pub window_id: u8,
    pub state_id: i32,
    pub slots: &'a [Option<ItemStack>],
    /// The stack currently held by the cursor (sent only on modern clients).
    pub carried: Option<ItemStack>,
}

impl Clientbound for SetContainerContent<'_> {
    const NAME: &'static str = "container_set_content";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::WindowItems.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_u8(self.window_id);
            out.write_i16(self.slots.len() as i16);
        } else {
            out.write_varint(i32::from(self.window_id));
            out.write_varint(self.state_id);
            out.write_varint(self.slots.len() as i32);
        }
        for item in self.slots {
            ItemStack::write_optional(item.as_ref(), out, v)?;
        }
        if v != V1_16_5 {
            ItemStack::write_optional(self.carried.as_ref(), out, v)?;
        }
        Ok(())
    }
}

/// Initialize World Border (1.16.5: World Border with action 3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InitializeWorldBorder {
    pub center_x: f64,
    pub center_z: f64,
    pub old_diameter: f64,
    pub new_diameter: f64,
    /// Milliseconds the change from the old to the new diameter takes.
    pub lerp_ms: i64,
    pub absolute_max_size: i32,
    pub warning_blocks: i32,
    pub warning_time: i32,
}

impl InitializeWorldBorder {
    /// The vanilla default border around 0, 0.
    pub const DEFAULT: Self = Self {
        center_x: 0.0,
        center_z: 0.0,
        old_diameter: 59_999_968.0,
        new_diameter: 59_999_968.0,
        lerp_ms: 0,
        absolute_max_size: 29_999_984,
        warning_blocks: 5,
        warning_time: 15,
    };
}

impl Clientbound for InitializeWorldBorder {
    const NAME: &'static str = "initialize_border";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::WorldBorder.id(v)
        } else {
            PlayS2C::InitializeWorldBorder.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v == V1_16_5 {
            out.write_varint(3); // initialize
        }
        out.write_f64(self.center_x);
        out.write_f64(self.center_z);
        out.write_f64(self.old_diameter);
        out.write_f64(self.new_diameter);
        out.write_varlong(self.lerp_ms);
        out.write_varint(self.absolute_max_size);
        // 1.16.5 has the two warning fields the other way round.
        if v == V1_16_5 {
            out.write_varint(self.warning_time);
            out.write_varint(self.warning_blocks);
        } else {
            out.write_varint(self.warning_blocks);
            out.write_varint(self.warning_time);
        }
        Ok(())
    }
}

/// Update only a border warning field, without resetting geometry or interpolation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldBorderWarning {
    Distance(i32),
    Time(i32),
}

impl Clientbound for WorldBorderWarning {
    const NAME: &'static str = "border_warning";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::WorldBorder.id(v)
        } else {
            match self {
                Self::Distance(_) => PlayS2C::WorldBorderWarningReach.id(v),
                Self::Time(_) => PlayS2C::WorldBorderWarningDelay.id(v),
            }
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        let (legacy_action, value) = match *self {
            Self::Distance(blocks) => (5, blocks),
            Self::Time(seconds) => (4, seconds),
        };
        if v == V1_16_5 {
            out.write_varint(legacy_action);
        }
        out.write_varint(value);
        Ok(())
    }
}

/// Server Data (1.19+): the MOTD (and icon) the client shows in its server list entry.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerData {
    pub motd: Text,
    /// PNG bytes of the server icon.
    pub icon: Option<Vec<u8>>,
}

impl Clientbound for ServerData {
    const NAME: &'static str = "server_data";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            None
        } else {
            PlayS2C::ServerData.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_text(out, &self.motd, v)?;
        out.write_bool(self.icon.is_some());
        if let Some(icon) = &self.icon {
            out.write_byte_array(icon);
        }
        Ok(())
    }
}

/// Entity poses; the first values have the same ordinal in every supported version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pose {
    Standing,
    FallFlying,
    Sleeping,
    Swimming,
    SpinAttack,
    Crouching,
}

/// An entity metadata value; its serializer id comes from the `entity_data_serializer` registry of
/// the target version.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MetaValue {
    Byte(u8),
    Int(i32),
    Float(f32),
    Boolean(bool),
    Pose(Pose),
    ItemStack(Option<ItemStack>),
}

fn validate_metadata_item(stack: &ItemStack, v: ProtocolVersion) -> Result<(), EncodeError> {
    let valid = stack.item != morecore_data::AIR_ITEM
        && morecore_data::ITEMS
            .get(usize::from(stack.item))
            .is_some_and(|item| (1..=i32::from(item.max_stack)).contains(&stack.count));
    if !valid {
        return Err(EncodeError::Unrepresentable(
            "entity metadata item stack",
            v.name(),
        ));
    }
    Ok(())
}

impl MetaValue {
    fn serializer(self) -> &'static str {
        match self {
            Self::Byte(_) => "byte",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Boolean(_) => "boolean",
            Self::Pose(_) => "pose",
            Self::ItemStack(_) => "item_stack",
        }
    }
}

/// Metadata indices that differ between versions (from vanilla's entity data definitions).
pub mod entity_data {
    use morecore_types::ProtocolVersion;

    /// Shared flags byte: 0x02 crouching, 0x08 sprinting, 0x10 swimming, 0x20 invisible,
    /// 0x40 glowing, 0x80 fall flying.
    pub const SHARED_FLAGS: u8 = 0;
    /// Base entity air supply, an Int serializer in all supported versions.
    pub const AIR_SUPPLY: u8 = 1;
    pub const POSE: u8 = 6;
    pub const FLAG_CROUCHING: u8 = 0x02;
    pub const FLAG_SPRINTING: u8 = 0x08;
    pub const FLAG_GLOWING: u8 = 0x40;

    pub const FLAG_USING_ITEM: u8 = 0x01;
    pub const FLAG_ACTIVE_OFFHAND: u8 = 0x02;

    /// Living entity flags follow the base entity fields (1.17 added frozen ticks).
    pub fn living_flags(v: ProtocolVersion) -> u8 {
        match v {
            ProtocolVersion::V1_16_5 => 7,
            ProtocolVersion::V1_21_4 | ProtocolVersion::V1_21_11 => 8,
        }
    }

    /// Item entity's stack index follows the shared entity fields. 1.17 added frozen ticks.
    pub fn item_stack(v: ProtocolVersion) -> u8 {
        match v {
            ProtocolVersion::V1_16_5 => 7,
            ProtocolVersion::V1_21_4 | ProtocolVersion::V1_21_11 => 8,
        }
    }

    /// Armor-stand-specific flags follow the living entity fields.
    pub fn armor_stand_flags(v: ProtocolVersion) -> u8 {
        match v {
            ProtocolVersion::V1_16_5 => 14,
            ProtocolVersion::V1_21_4 | ProtocolVersion::V1_21_11 => 15,
        }
    }

    /// Player skin layers byte (cape, jacket, sleeves, trousers, hat).
    pub fn player_skin_parts(v: ProtocolVersion) -> u8 {
        match v {
            ProtocolVersion::V1_16_5 => 16,
            ProtocolVersion::V1_21_4 => 17,
            // 1.21.9 moved main hand and skin parts into the avatar entity class.
            ProtocolVersion::V1_21_11 => 16,
        }
    }
}

/// Set Entity Metadata with the given entries (index, value).
#[derive(Clone, Debug, PartialEq)]
pub struct SetEntityData {
    pub entity_id: i32,
    pub entries: Vec<(u8, MetaValue)>,
}

impl Clientbound for SetEntityData {
    const NAME: &'static str = "set_entity_data";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::EntityMetadata.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.entity_id);
        for (index, value) in &self.entries {
            let serializer = morecore_data::registry::id(v, "entity_data_serializer", value.serializer())
                .ok_or(EncodeError::Unrepresentable("entity data serializer", v.name()))?;
            out.write_u8(*index);
            out.write_varint(serializer);
            match *value {
                MetaValue::Byte(b) => out.write_u8(b),
                MetaValue::Int(i) => out.write_varint(i),
                MetaValue::Float(f) => out.write_f32(f),
                MetaValue::Boolean(b) => out.write_bool(b),
                MetaValue::Pose(p) => out.write_varint(p as i32),
                MetaValue::ItemStack(stack) => {
                    if let Some(item) = &stack {
                        validate_metadata_item(item, v)?;
                    }
                    ItemStack::write_optional(stack.as_ref(), out, v)?;
                }
            }
        }
        out.write_u8(0xFF);
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------
// Serverbound
// ------------------------------------------------------------------------------------------------

/// Player movement (any of the four move packets).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MovePlayer {
    pub pos: Option<[f64; 3]>,
    pub rotation: Option<(f32, f32)>,
    pub on_ground: bool,
    /// 1.21.2+ only.
    pub horizontal_collision: bool,
}

impl MovePlayer {
    fn decode(
        r: &mut Reader<'_>,
        v: ProtocolVersion,
        has_pos: bool,
        has_rot: bool,
    ) -> Result<Self, DecodeError> {
        let pos = if has_pos {
            Some([r.f64()?, r.f64()?, r.f64()?])
        } else {
            None
        };
        let rotation = if has_rot { Some((r.f32()?, r.f32()?)) } else { None };
        let (on_ground, horizontal_collision) = if v == V1_16_5 {
            (r.bool()?, false)
        } else {
            let f = r.u8()?;
            (f & 1 != 0, f & 2 != 0)
        };
        Ok(Self {
            pos,
            rotation,
            on_ground,
            horizontal_collision,
        })
    }
}

/// Player Command actions, normalized across versions (1.21.6+ moved sneaking to Player Input).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerCommandAction {
    StartSneaking,
    StopSneaking,
    LeaveBed,
    StartSprinting,
    StopSprinting,
    StartRidingJump,
    StopRidingJump,
    OpenVehicleInventory,
    StartFallFlying,
}

impl PlayerCommandAction {
    fn from_wire(v: ProtocolVersion, id: i32) -> Option<Self> {
        use PlayerCommandAction::*;
        const OLD: [PlayerCommandAction; 9] = [
            StartSneaking,
            StopSneaking,
            LeaveBed,
            StartSprinting,
            StopSprinting,
            StartRidingJump,
            StopRidingJump,
            OpenVehicleInventory,
            StartFallFlying,
        ];
        let table: &[PlayerCommandAction] = if v >= V1_21_11 { &OLD[2..] } else { &OLD };
        table.get(usize::try_from(id).ok()?).copied()
    }
}

/// Movement input flags (1.21.2+): forward, backward, left, right, jump, shift, sprint.
pub mod input {
    pub const FORWARD: u8 = 1;
    pub const BACKWARD: u8 = 2;
    pub const LEFT: u8 = 4;
    pub const RIGHT: u8 = 8;
    pub const JUMP: u8 = 16;
    pub const SHIFT: u8 = 32;
    pub const SPRINT: u8 = 64;
}

/// Player Action (digging and related hand actions), by wire id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerActionKind {
    StartDestroyBlock,
    AbortDestroyBlock,
    StopDestroyBlock,
    DropAllItems,
    DropItem,
    ReleaseUseItem,
    SwapItemWithOffhand,
    /// An action this server does not handle (newer versions added some).
    Other(i32),
}

impl PlayerActionKind {
    pub fn from_wire(id: i32) -> Self {
        match id {
            0 => Self::StartDestroyBlock,
            1 => Self::AbortDestroyBlock,
            2 => Self::StopDestroyBlock,
            3 => Self::DropAllItems,
            4 => Self::DropItem,
            5 => Self::ReleaseUseItem,
            6 => Self::SwapItemWithOffhand,
            other => Self::Other(other),
        }
    }

    pub fn wire(self) -> i32 {
        match self {
            Self::StartDestroyBlock => 0,
            Self::AbortDestroyBlock => 1,
            Self::StopDestroyBlock => 2,
            Self::DropAllItems => 3,
            Self::DropItem => 4,
            Self::ReleaseUseItem => 5,
            Self::SwapItemWithOffhand => 6,
            Self::Other(id) => id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Main,
    Off,
}

impl Hand {
    fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        match r.varint()? {
            0 => Ok(Self::Main),
            1 => Ok(Self::Off),
            _ => Err(DecodeError::InvalidValue("hand")),
        }
    }
}

/// A canonical item ID and count, plus server-authored durability damage. No other components
/// (or NBT on 1.16.5) are represented. Incoming creative stacks always start with zero damage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemStack {
    pub item: u16,
    pub count: i32,
    pub damage: u16,
}

impl ItemStack {
    pub fn new(item: u16, count: i32) -> Self {
        Self {
            item,
            count,
            damage: 0,
        }
    }

    /// Set trusted damage authored by the server, not decoded from an incoming slot.
    pub fn with_damage(mut self, damage: u16) -> Self {
        self.damage = damage;
        self
    }

    /// Writes an optional stack in the slot format of `v`. The only emitted item metadata is
    /// the server's nonzero durability damage.
    pub fn write_optional(
        item: Option<&ItemStack>,
        out: &mut Vec<u8>,
        v: ProtocolVersion,
    ) -> Result<(), EncodeError> {
        let item = item.filter(|s| s.count > 0);
        let Some(s) = item else {
            if v == V1_16_5 {
                out.write_bool(false);
            } else {
                out.write_varint(0);
            }
            return Ok(());
        };
        let id = i32::from(morecore_data::remap::item(v, s.item));
        if v == V1_16_5 {
            out.write_bool(true);
            out.write_varint(id);
            out.write_i8(s.count.clamp(1, i32::from(i8::MAX)) as i8);
            if s.damage == 0 {
                out.write_u8(0); // No NBT (TAG_End).
            } else {
                let tag = morecore_nbt::Compound::new().with("Damage", i32::from(s.damage));
                out.write_nbt(&tag, v)?;
            }
        } else {
            out.write_varint(s.count);
            out.write_varint(id);
            out.write_varint(i32::from(s.damage != 0)); // Added components.
            out.write_varint(0); // Removed components.
            if s.damage != 0 {
                let id = morecore_data::registry::id(v, "data_component_type", "damage")
                    .ok_or(EncodeError::Unrepresentable("item damage component", v.name()))?;
                out.write_varint(id);
                out.write_varint(i32::from(s.damage));
            }
        }
        Ok(())
    }
}

/// Reads an item stack that is the last field of a packet (the components/NBT after the count are
/// skipped). `None` is an empty slot.
fn read_trailing_item(r: &mut Reader<'_>, v: ProtocolVersion) -> Result<Option<ItemStack>, DecodeError> {
    let (id, count) = if v == V1_16_5 {
        if !r.bool()? {
            return Ok(None);
        }
        let id = r.varint()?;
        (id, i32::from(r.i8()?))
    } else {
        let count = r.varint()?;
        if count <= 0 {
            return Ok(None);
        }
        (r.varint()?, count)
    };
    r.rest();
    if count <= 0 {
        return Ok(None);
    }
    let item = morecore_data::remap::item_from(v, id).ok_or(DecodeError::InvalidValue("item id"))?;
    // A stack of air is an empty slot, as in vanilla.
    Ok((item != morecore_data::AIR_ITEM).then_some(ItemStack::new(item, count)))
}

/// Server-authoritative inputs of an inventory click. Predicted inventory bytes
/// (client stacks, components and hashes) never enter this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerClick {
    pub window: i32,
    pub state_id: Option<i32>,
    pub slot: i16,
    pub button: i8,
    pub mode: i32,
    pub action: Option<i16>,
}

fn read_container_id(r: &mut Reader<'_>, v: ProtocolVersion) -> Result<i32, DecodeError> {
    if v == V1_16_5 {
        Ok(i32::from(r.u8()?))
    } else {
        r.varint()
    }
}

impl ContainerClick {
    fn decode(r: &mut Reader<'_>, v: ProtocolVersion) -> Result<Self, DecodeError> {
        let window = read_container_id(r, v)?;
        let legacy = v == V1_16_5;
        let state_id = if legacy { None } else { Some(r.varint()?) };
        let slot = r.i16()?;
        let button = r.i8()?;
        let action = if legacy { Some(r.i16()?) } else { None };
        let mode = if legacy { i32::from(r.i8()?) } else { r.varint()? };
        let changed = if legacy { 0 } else { r.len_prefix(128)? };
        // At minimum each change has a short index and one-byte optional/empty item;
        // every version also carries one final item. Actual predictions are opaque to
        // this server: no NBT allocation, component parsing, or client stack adoption.
        if r.remaining() < changed * 3 + 1 {
            return Err(DecodeError::Eof);
        }
        const MAX_PREDICTION_BYTES: usize = 2 * 1024 * 1024;
        if r.remaining() > MAX_PREDICTION_BYTES {
            return Err(DecodeError::TooLong {
                len: r.remaining(),
                max: MAX_PREDICTION_BYTES,
            });
        }
        r.rest();
        Ok(Self {
            window,
            state_id,
            slot,
            button,
            mode,
            action,
        })
    }
}

/// 1.16.5 confirm-transaction handshake; modern inventory uses state IDs instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerAck {
    pub window: i8,
    pub action: i16,
    pub accepted: bool,
}

impl Clientbound for ContainerAck {
    const NAME: &'static str = "transaction";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::Transaction.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if v != V1_16_5 {
            return Err(EncodeError::UnsupportedPacket(Self::NAME, v.name()));
        }
        out.write_i8(self.window);
        out.write_i16(self.action);
        out.write_bool(self.accepted);
        Ok(())
    }
}

/// Serverbound play packets the server currently acts on; the rest decode as `Other` and are
/// ignored by the caller (their bodies are skipped without parsing).
#[derive(Clone, Debug, PartialEq)]
pub enum PlayPacket {
    RequestRespawn,
    AttackEntity {
        target: i32,
    },
    /// Main-hand interaction; the client-supplied hit location is not trusted.
    InteractEntity {
        target: i32,
    },
    ConfirmTeleport {
        id: i32,
    },
    Move(MovePlayer),
    KeepAlive(KeepAliveC2S),
    Pong(PongC2S),
    /// Chat text (1.16.5 chat without a leading `/`, or 1.19+ chat message).
    Chat {
        message: String,
    },
    /// Command without the leading `/` (1.16.5 chat starting with `/`, or 1.19+ chat command).
    Command {
        command: String,
    },
    TabComplete {
        transaction_id: i32,
        text: String,
    },
    ClientInformation(ClientInformation),
    CustomPayload(CustomPayloadC2S),
    ChunkBatchReceived {
        chunks_per_tick: f32,
    },
    PlayerLoaded,
    ClientTickEnd,
    Swing {
        offhand: bool,
    },
    PlayerCommand {
        entity_id: i32,
        action: PlayerCommandAction,
        data: i32,
    },
    SetHeldItem {
        slot: i16,
    },
    PlayerInput {
        flags: u8,
    },
    /// Player Action; `sequence` is 0 for 1.16.5.
    PlayerAction {
        action: PlayerActionKind,
        pos: BlockPos,
        face: Direction,
        sequence: i32,
    },
    /// Use Item On (right click on a block face); `sequence` is 0 for 1.16.5.
    UseItemOn {
        hand: Hand,
        pos: BlockPos,
        face: Direction,
        cursor: [f32; 3],
        inside_block: bool,
        sequence: i32,
    },
    /// Use Item (right click in the air); `sequence` is 0 for 1.16.5.
    UseItem {
        hand: Hand,
        sequence: i32,
    },
    /// Set Creative Mode Slot: inventory window slot (-1 drops the item) and its new content.
    SetCreativeSlot {
        slot: i16,
        item: Option<ItemStack>,
    },
    /// Pick Item From Block (1.21.4+, middle click on a block).
    PickItemFromBlock {
        pos: BlockPos,
        include_data: bool,
    },
    /// Pick Item (1.16.5, survival middle click): move this inventory slot into the hotbar.
    PickInventorySlot {
        slot: i32,
    },
    ContainerClick(ContainerClick),
    ContainerClose {
        window: i32,
    },
    ContainerAck(ContainerAck),
    Other(PlayC2S),
}

impl PlayPacket {
    pub fn decode(v: ProtocolVersion, id: i32, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let kind = PlayC2S::from_id(v, id).ok_or(DecodeError::UnknownPacket { state: "play", id })?;
        let p = match kind {
            PlayC2S::TabComplete => Self::TabComplete {
                transaction_id: r.varint()?,
                text: r.string(2048)?.into_owned(),
            },
            PlayC2S::TeleportConfirm => Self::ConfirmTeleport { id: r.varint()? },
            PlayC2S::Position => Self::Move(MovePlayer::decode(r, v, true, false)?),
            PlayC2S::PositionLook => Self::Move(MovePlayer::decode(r, v, true, true)?),
            PlayC2S::Look => Self::Move(MovePlayer::decode(r, v, false, true)?),
            PlayC2S::Flying => Self::Move(MovePlayer::decode(r, v, false, false)?),
            PlayC2S::KeepAlive => Self::KeepAlive(KeepAliveC2S::decode_body(r, v)?),
            PlayC2S::Pong => Self::Pong(PongC2S::decode_body(r, v)?),
            PlayC2S::Chat => {
                // 1.16.5: commands are chat messages starting with '/'.
                let msg = r.string(256)?.into_owned();
                match msg.strip_prefix('/') {
                    Some(cmd) => Self::Command {
                        command: cmd.to_owned(),
                    },
                    None => Self::Chat { message: msg },
                }
            }
            PlayC2S::ChatMessage => {
                let message = r.string(256)?.into_owned();
                // Timestamp, salt, signature, acknowledgements (and checksum): not used.
                r.rest();
                Self::Chat { message }
            }
            PlayC2S::ChatCommand | PlayC2S::ChatCommandSigned => {
                let command = r.string(MAX_STRING)?.into_owned();
                r.rest();
                Self::Command { command }
            }
            PlayC2S::Settings => Self::ClientInformation(ClientInformation::decode_body(r, v)?),
            PlayC2S::CustomPayload => Self::CustomPayload(CustomPayloadC2S::decode_body(r, v)?),
            PlayC2S::ChunkBatchReceived => Self::ChunkBatchReceived {
                chunks_per_tick: r.f32()?,
            },
            PlayC2S::PlayerLoaded => Self::PlayerLoaded,
            PlayC2S::TickEnd => Self::ClientTickEnd,
            PlayC2S::ArmAnimation => Self::Swing {
                offhand: r.varint()? == 1,
            },
            PlayC2S::EntityAction => {
                let entity_id = r.varint()?;
                let action = PlayerCommandAction::from_wire(v, r.varint()?)
                    .ok_or(DecodeError::InvalidValue("player command action"))?;
                Self::PlayerCommand {
                    entity_id,
                    action,
                    data: r.varint()?,
                }
            }
            PlayC2S::HeldItemSlot => Self::SetHeldItem { slot: r.i16()? },
            PlayC2S::PlayerInput => Self::PlayerInput { flags: r.u8()? },
            PlayC2S::BlockDig => {
                let action = PlayerActionKind::from_wire(r.varint()?);
                let pos = r.position()?;
                // Like vanilla, any face byte is accepted: an unsigned byte taken modulo 6.
                let face = Direction::ALL[usize::from(r.u8()? % 6)];
                let sequence = if v == V1_16_5 { 0 } else { r.varint()? };
                Self::PlayerAction {
                    action,
                    pos,
                    face,
                    sequence,
                }
            }
            PlayC2S::BlockPlace => {
                let hand = Hand::read(r)?;
                let pos = r.position()?;
                let face = Direction::from_id(r.varint()?).ok_or(DecodeError::InvalidValue("block face"))?;
                let cursor = [r.f32()?, r.f32()?, r.f32()?];
                let inside_block = r.bool()?;
                let sequence = if v == V1_16_5 {
                    0
                } else {
                    // World border hit (1.21.2+), then the sequence.
                    r.bool()?;
                    r.varint()?
                };
                Self::UseItemOn {
                    hand,
                    pos,
                    face,
                    cursor,
                    inside_block,
                    sequence,
                }
            }
            PlayC2S::UseItem => {
                let hand = Hand::read(r)?;
                let sequence = if v == V1_16_5 {
                    0
                } else {
                    let sequence = r.varint()?;
                    // Rotation (1.21+): yaw and pitch at the time of use.
                    r.f32()?;
                    r.f32()?;
                    sequence
                };
                Self::UseItem { hand, sequence }
            }
            PlayC2S::UseEntity => {
                let target = r.varint()?;
                if target <= 0 {
                    return Err(DecodeError::InvalidValue("interaction entity id"));
                }
                let mode = r.varint()?;
                let packet = match mode {
                    0 | 2 => {
                        if mode == 2 {
                            // Ignore the claimed hit location after checking its float syntax.
                            for _ in 0..3 {
                                if !r.f32()?.is_finite() {
                                    return Err(DecodeError::InvalidValue("entity interaction location"));
                                }
                            }
                        }
                        match Hand::read(r)? {
                            Hand::Main => Self::InteractEntity { target },
                            Hand::Off => Self::Other(kind),
                        }
                    }
                    1 => Self::AttackEntity { target },
                    _ => return Err(DecodeError::InvalidValue("entity interaction action")),
                };
                r.bool()?; // Client-predicted sneaking does not grant anything.
                packet
            }
            PlayC2S::ClientCommand => match r.varint()? {
                0 => Self::RequestRespawn,
                1 => Self::Other(kind), // Statistics are not implemented.
                _ => return Err(DecodeError::InvalidValue("client command action")),
            },
            PlayC2S::WindowClick => Self::ContainerClick(ContainerClick::decode(r, v)?),
            PlayC2S::CloseWindow => Self::ContainerClose {
                window: read_container_id(r, v)?,
            },
            PlayC2S::Transaction => Self::ContainerAck(ContainerAck {
                window: r.i8()?,
                action: r.i16()?,
                accepted: r.bool()?,
            }),
            PlayC2S::SetCreativeSlot => {
                let slot = r.i16()?;
                let item = read_trailing_item(r, v)?;
                Self::SetCreativeSlot { slot, item }
            }
            PlayC2S::PickItemFromBlock => Self::PickItemFromBlock {
                pos: r.position()?,
                include_data: r.bool()?,
            },
            PlayC2S::PickItem => Self::PickInventorySlot { slot: r.varint()? },
            other => {
                r.rest();
                Self::Other(other)
            }
        };
        r.finish()?;
        Ok(p)
    }
}
