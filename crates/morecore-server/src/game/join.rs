//! The packets a player gets on entering the play state, per version.

use morecore_data::TAGS_PACKET_BODY;
use morecore_data::packets::PlayS2C;
use morecore_protocol::packets::play::{
    ChangeDifficulty, EntityEvent, GameEvent, InitializeWorldBorder, JoinGame, PlayCustomPayload,
    PlayerAbilities, RawPlay, Respawn, ServerData, SetCenterChunk, SetContainerContent,
    SetDefaultSpawnPosition, SetEntityData, SetExperience, SetHeldItem, SyncPlayerPosition, UpdateTime,
    game_event,
};
use morecore_types::{Dimension, ProtocolVersion};

use super::inventory::SLOTS;
use super::player::Player;
use super::{Game, commands, world::WorldInfo};
use crate::net::configuration::brand_payload;

/// Entity event that sets the client's operator level (24 + level).
pub fn op_level_event(entity_id: i32, level: u8) -> EntityEvent {
    EntityEvent {
        entity_id,
        event: 24 + level.min(4) as i8,
    }
}

pub(super) fn send_join(g: &Game, dimension: Dimension, p: &mut Player) {
    let v = p.version;
    let c = &g.config;
    let world = g.world_for(dimension);
    let world_names = g.world_names();
    p.conn.send(&JoinGame {
        entity_id: p.entity_id,
        hardcore: c.hardcore,
        game_mode: p.game_mode,
        previous_game_mode: None,
        world_names: &world_names,
        dimension_type: world.dimension.key(),
        world_name: world.name,
        hashed_seed: 0,
        max_players: c.max_players.min(i32::MAX as u32) as i32,
        view_distance: i32::from(c.view_distance),
        simulation_distance: i32::from(c.simulation_distance),
        reduced_debug_info: false,
        enable_respawn_screen: true,
        do_limited_crafting: false,
        is_debug: false,
        is_flat: true,
        death_location: None,
        portal_cooldown: 0,
        sea_level: world.dimension.sea_level(),
        enforces_secure_chat: false,
    });
    if v == ProtocolVersion::V1_16_5 {
        // 1.21.x got the brand during configuration.
        let brand = brand_payload();
        p.conn.send(&PlayCustomPayload {
            channel: "minecraft:brand",
            data: &brand,
        });
    }
    p.conn.send(&ChangeDifficulty {
        difficulty: g.difficulty,
        locked: false,
    });
    p.conn.send(&PlayerAbilities {
        flags: p.ability_flags(),
        flying_speed: 0.05,
        walking_speed: 0.1,
    });
    p.conn.send(&SetHeldItem {
        slot: p.inventory.selected(),
    });
    if v == ProtocolVersion::V1_16_5 {
        // 1.21.x got tags during configuration; 1.16.5 needs them for climbing, fluids and more.
        p.conn.send(&RawPlay {
            kind: PlayS2C::Tags,
            body: TAGS_PACKET_BODY[v.index()],
        });
    }
    p.conn.send(&op_level_event(p.entity_id, p.op_level));
    p.conn.send(&commands::tree_for(p.op_level));

    p.next_teleport_id = 1;
    p.awaiting_teleport = Some((1, g.tick));
    p.conn.send(&SyncPlayerPosition {
        teleport_id: 1,
        pos: p.pos,
        velocity: [0.0; 3],
        yaw: p.yaw,
        pitch: p.pitch,
        relative: 0,
    });
    if v.has_configuration_state() {
        let status = &g.net.status_static;
        p.conn.send(&ServerData {
            motd: status.motd.clone(),
            icon: status.favicon.as_ref().map(|f| f.png.clone()),
        });
    }
    let center = p.chunk();
    p.conn.send(&SetCenterChunk {
        x: center.x,
        z: center.z,
    });
    // World border, time and spawn point, like vanilla's level info.
    p.conn.send(&g.border_for(dimension));
    p.conn.send(&UpdateTime {
        world_age: world.age,
        time_of_day: world.day_time,
        ticking: g.advance_day_time,
    });
    p.conn.send(&SetDefaultSpawnPosition {
        dimension: world.name,
        pos: world.spawn,
        yaw: world.spawn_rotation[0],
        pitch: world.spawn_rotation[1],
    });
    if v.has_configuration_state() {
        // The loading screen waits for this and the chunk at the player's position.
        p.conn.send(&GameEvent {
            event: game_event::LEVEL_CHUNKS_LOAD_START,
            value: 0.0,
        });
    }
    let slots: [_; SLOTS] = std::array::from_fn(|slot| p.inventory.get(slot));
    p.conn.send(&SetContainerContent {
        window_id: 0,
        state_id: 1,
        slots: &slots,
        carried: None,
    });
    // The client draws its own skin layers from its entity's metadata, so it gets it too.
    p.conn.send(&SetEntityData {
        entity_id: p.entity_id,
        entries: p.metadata(v),
    });
    p.send_vitals();
    p.conn.send(&SetExperience {
        progress: 0.0,
        level: 0,
        total: 0,
    });
}

/// Respawn is also the wire operation for switching worlds. Re-send the world-specific settings
/// and the current inventory, rather than issuing a new login or changing the tab list.
pub(super) fn send_dimension_change(
    world: &WorldInfo,
    player: &mut Player,
    ticking: bool,
    border: InitializeWorldBorder,
) {
    player.conn.send(&Respawn {
        dimension_type: world.dimension.key(),
        world_name: world.name,
        hashed_seed: 0,
        game_mode: player.game_mode,
        previous_game_mode: Some(player.game_mode),
        is_debug: false,
        is_flat: true,
        death_location: None,
        portal_cooldown: 0,
        sea_level: world.dimension.sea_level(),
        keep_data: Respawn::KEEP_ALL,
    });
    let chunk = player.chunk();
    player.conn.send(&SetCenterChunk {
        x: chunk.x,
        z: chunk.z,
    });
    player.conn.send(&SyncPlayerPosition {
        teleport_id: player.next_teleport_id,
        pos: player.pos,
        velocity: [0.0; 3],
        yaw: player.yaw,
        pitch: player.pitch,
        relative: 0,
    });
    player.conn.send(&border);
    player.conn.send(&UpdateTime {
        world_age: world.age,
        time_of_day: world.day_time,
        ticking,
    });
    player.conn.send(&SetDefaultSpawnPosition {
        dimension: world.name,
        pos: world.spawn,
        yaw: world.spawn_rotation[0],
        pitch: world.spawn_rotation[1],
    });
    if player.version.has_configuration_state() {
        player.conn.send(&GameEvent {
            event: game_event::LEVEL_CHUNKS_LOAD_START,
            value: 0.0,
        });
    }
    player.conn.send(&PlayerAbilities {
        flags: player.ability_flags(),
        flying_speed: 0.05,
        walking_speed: 0.1,
    });
    let slots: [_; SLOTS] = std::array::from_fn(|slot| player.inventory.get(slot));
    player.conn.send(&SetContainerContent {
        window_id: 0,
        state_id: player.inventory.state_id(),
        slots: &slots,
        carried: player.inventory.cursor(),
    });
    player.conn.send(&SetHeldItem {
        slot: player.inventory.selected(),
    });
}
