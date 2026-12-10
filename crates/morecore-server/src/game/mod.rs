//! The game thread: owns worlds and players, processes their packets in ticks of 50 ms, and sends
//! the results to the connections. Network tasks talk to it only through [`GameEvent`] messages and
//! the players' outbound queues (TZ §6.7).

pub mod block;
pub mod broadcast;
pub mod commands;
mod interact;
pub mod inventory;
mod join;
pub mod ops;
pub mod player;
mod tracker;
pub mod view;
pub mod world;

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use morecore_protocol::frame::FrameEncoder;
use morecore_protocol::packets::ClientInformation;
use morecore_protocol::packets::play::{
    ChunkBatchFinished, ChunkBatchStart, ForgetChunk, MovePlayer, PlayDisconnect, PlayPacket,
    PlayerCommandAction, PlayerInfoEntry, PlayerInfoRemove, PlayerInfoUpdate, SetCenterChunk,
    SyncPlayerPosition, SystemChat, UpdateTime, input, player_info,
};
use morecore_protocol::packets::{Clientbound, encode};
use morecore_text::{NamedColor, Text};
use morecore_types::ProtocolVersion;
use rustc_hash::FxHashMap;
use tokio::sync::watch;

use self::broadcast::Frames;
use self::ops::Ops;
use self::player::Player;
use self::view::ChunkView;
use self::world::World;
use crate::config::ServerConfig;
use crate::net::NetShared;
use crate::net::outbound::PlayerConn;
use crate::net::status::StatusInfo;
use crate::profile::GameProfile;

/// Connection-scoped player id (assigned by the network layer, never reused).
pub type PlayerId = u64;

/// A player who finished login (and configuration) and enters the game.
pub struct JoinRequest {
    pub id: PlayerId,
    pub profile: GameProfile,
    pub version: ProtocolVersion,
    pub address: IpAddr,
    pub conn: PlayerConn,
    pub info: ClientInformation,
    pub brand: Option<String>,
}

/// Messages to the game thread.
pub enum GameEvent {
    Join(Box<JoinRequest>),
    Packet(PlayerId, PlayPacket),
    /// The connection ended (reason for the log).
    Left(PlayerId, String),
    /// A console command line.
    Console(String),
    Shutdown,
}

const TICK: Duration = Duration::from_millis(50);
/// 1.16.5 clients get chunks only while their outbound queue is below this.
const LEGACY_QUEUE_LIMIT: usize = 512 * 1024;
/// A teleport the client has not confirmed is sent again after this many ticks.
const TELEPORT_RESEND_TICKS: u64 = 20;

/// Tick time statistics for `/tps`.
pub struct TickStats {
    /// Durations of the last 1200 ticks (one minute) in microseconds.
    mspt: Vec<u32>,
    next: usize,
    started: Instant,
    ticks: u64,
}

impl TickStats {
    fn new() -> Self {
        Self {
            mspt: Vec::with_capacity(1200),
            next: 0,
            started: Instant::now(),
            ticks: 0,
        }
    }

    fn record(&mut self, d: Duration) {
        let us = d.as_micros().min(u128::from(u32::MAX)) as u32;
        if self.mspt.len() < 1200 {
            self.mspt.push(us);
        } else {
            self.mspt[self.next] = us;
        }
        self.next = (self.next + 1) % 1200;
        self.ticks += 1;
    }

    /// (average, maximum) milliseconds per tick over the last minute.
    pub fn mspt(&self) -> (f64, f64) {
        if self.mspt.is_empty() {
            return (0.0, 0.0);
        }
        let sum: u64 = self.mspt.iter().map(|&u| u64::from(u)).sum();
        let max = self.mspt.iter().copied().max().unwrap_or(0);
        (
            sum as f64 / self.mspt.len() as f64 / 1000.0,
            f64::from(max) / 1000.0,
        )
    }

    /// Ticks per second since start, at most 20.
    pub fn tps(&self) -> f64 {
        let secs = self.started.elapsed().as_secs_f64();
        if secs < 1.0 {
            20.0
        } else {
            (self.ticks as f64 / secs).min(20.0)
        }
    }
}

pub struct Game {
    pub config: Arc<ServerConfig>,
    net: Arc<NetShared>,
    events: crossbeam_channel::Receiver<GameEvent>,
    shutdown: watch::Sender<bool>,
    pub encoder: FrameEncoder,
    pub world: World,
    pub players: Vec<Player>,
    index: FxHashMap<PlayerId, usize>,
    pub tick: u64,
    next_entity_id: i32,
    pub ops: Ops,
    pub stats: TickStats,
    pub stopping: bool,
    visibility_dirty: bool,
    status_dirty: bool,
}

impl Game {
    pub fn new(
        config: Arc<ServerConfig>,
        net: Arc<NetShared>,
        events: crossbeam_channel::Receiver<GameEvent>,
        shutdown: watch::Sender<bool>,
        ops: Ops,
    ) -> Self {
        let world = World::flat_overworld(config.flat.clone());
        Self {
            encoder: crate::net::play_encoder(&config),
            config,
            net,
            events,
            shutdown,
            world,
            players: Vec::new(),
            index: FxHashMap::default(),
            tick: 0,
            next_entity_id: 1,
            ops,
            stats: TickStats::new(),
            stopping: false,
            visibility_dirty: false,
            status_dirty: true,
        }
    }

    /// Runs ticks until the server stops.
    pub fn run(mut self) {
        let mut next = Instant::now();
        while !self.stopping {
            let start = Instant::now();
            self.tick_once();
            self.stats.record(start.elapsed());
            next += TICK;
            let now = Instant::now();
            if next > now {
                std::thread::sleep(next - now);
            } else if now - next > Duration::from_secs(2) {
                let behind = now - next;
                tracing::warn!(
                    "Can't keep up! Is the server overloaded? Running {}ms or {} ticks behind",
                    behind.as_millis(),
                    behind.as_millis() / TICK.as_millis()
                );
                next = now;
            }
        }
        self.stop();
    }

    pub fn player_index(&self, id: PlayerId) -> Option<usize> {
        self.index.get(&id).copied()
    }

    pub fn find_player(&self, name: &str) -> Option<usize> {
        self.players
            .iter()
            .position(|p| p.profile.name.eq_ignore_ascii_case(name))
    }

    fn tick_once(&mut self) {
        self.tick += 1;
        while let Ok(ev) = self.events.try_recv() {
            match ev {
                GameEvent::Join(req) => self.join(*req),
                GameEvent::Packet(id, p) => {
                    if let Some(i) = self.player_index(id) {
                        self.handle_packet(i, p);
                    }
                }
                GameEvent::Left(id, reason) => self.remove_player(id, &reason, None),
                GameEvent::Console(line) => commands::run(self, commands::Source::Console, &line),
                GameEvent::Shutdown => self.stopping = true,
            }
        }
        if self.stopping {
            return;
        }

        self.world.age += 1;
        self.world.day_time += 1;
        if self.tick % 20 == 0 {
            let packet = UpdateTime {
                world_age: self.world.age,
                time_of_day: self.world.day_time,
                ticking: true,
            };
            self.broadcast(&packet);
        }

        self.resend_teleports();
        self.send_chunks();
        tracker::tick(self);

        if self.tick % 600 == 0 {
            self.broadcast_latency();
        }
        if self.tick % 200 == 0 {
            self.world.unload_unused(self.tick);
        }
        self.send_player_updates();
        self.kick_overloaded();
        if self.status_dirty {
            self.publish_status();
        }
        for p in &mut self.players {
            p.conn.flush();
        }
    }

    fn join(&mut self, req: JoinRequest) {
        if let Some(i) = self
            .players
            .iter()
            .position(|p| p.profile.uuid == req.profile.uuid)
        {
            let old = self.players[i].id;
            let reason = Text::translatable("multiplayer.disconnect.duplicate_login", Vec::new());
            self.remove_player(old, "logged in from another location", Some(reason));
        }
        let entity_id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        let spawn = self.world.spawn;
        let pos = [
            f64::from(spawn.x) + 0.5,
            f64::from(spawn.y),
            f64::from(spawn.z) + 0.5,
        ];
        let op_level = self.ops.level(req.profile.uuid);
        let mut player = Player {
            id: req.id,
            entity_id,
            profile: req.profile,
            version: req.version,
            conn: req.conn,
            address: req.address,
            info: req.info,
            brand: req.brand,
            game_mode: self.config.game_mode,
            op_level,
            pos,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: true,
            sneaking: false,
            sprinting: false,
            awaiting_teleport: None,
            next_teleport_id: 0,
            view: ChunkView::new(morecore_types::ChunkPos::from_block_coords(pos[0], pos[2]), 2),
            viewers: Default::default(),
            sent: Default::default(),
            metadata_dirty: false,
            swings: Vec::new(),
            inventory: Default::default(),
            equipment_sent: Default::default(),
            block_ack: None,
            joined_tick: self.tick,
            removed: false,
        };
        let radius = player.view_radius(self.config.view_distance);
        player.view = ChunkView::new(player.chunk(), radius);
        player.sent.pos = player::quantize(player.pos);

        join::send_join(self, &mut player);

        // Tab list: everyone learns about the new player, the new player about everyone.
        let new_entry = info_entry(&player);
        let others: Vec<PlayerInfoEntry> = self.players.iter().map(info_entry).collect();
        let actions = player_info::ADD_PLAYER
            | player_info::UPDATE_GAME_MODE
            | player_info::UPDATE_LISTED
            | player_info::UPDATE_LATENCY;
        self.broadcast(&PlayerInfoUpdate {
            actions,
            entries: vec![new_entry.clone()],
        });
        let mut all = others;
        all.push(new_entry);
        player.conn.send(&PlayerInfoUpdate {
            actions,
            entries: all,
        });

        let name = player.profile.name.clone();
        self.index.insert(player.id, self.players.len());
        self.players.push(player);
        let msg = Text::translatable("multiplayer.player.joined", vec![Text::literal(name.clone())])
            .color(NamedColor::Yellow);
        self.broadcast(&SystemChat {
            content: msg,
            overlay: false,
        });
        tracing::info!("{name} joined the game");
        self.visibility_dirty = true;
        self.status_dirty = true;
    }

    /// Removes a player; with `kick` the client gets that message first.
    pub fn remove_player(&mut self, id: PlayerId, reason: &str, kick: Option<Text>) {
        let Some(i) = self.index.remove(&id) else { return };
        let mut p = self.players.swap_remove(i);
        if let Some(moved) = self.players.get(i) {
            self.index.insert(moved.id, i);
        }
        p.removed = true;
        if let Some(text) = kick {
            if let Ok(packet) = encode(&PlayDisconnect { reason: text }, p.version) {
                p.conn.disconnect_with(packet);
            }
        }
        let remove = morecore_protocol::packets::play::RemoveEntities {
            ids: vec![p.entity_id],
        };
        for viewer in &p.viewers {
            if let Some(&vi) = self.index.get(viewer) {
                self.players[vi].conn.send(&remove);
            }
        }
        for other in &mut self.players {
            other.viewers.remove(&p.id);
        }
        self.broadcast(&PlayerInfoRemove {
            uuids: vec![p.profile.uuid],
        });
        for pos in p.view.sent.drain() {
            self.world.remove_viewer(pos, self.tick);
        }
        let msg = Text::translatable(
            "multiplayer.player.left",
            vec![Text::literal(p.profile.name.clone())],
        )
        .color(NamedColor::Yellow);
        self.broadcast(&SystemChat {
            content: msg,
            overlay: false,
        });
        tracing::info!("{} left the game ({reason})", p.profile.name);
        self.status_dirty = true;
    }

    pub fn kick(&mut self, i: usize, reason: Text) {
        let id = self.players[i].id;
        let plain = reason.to_plain();
        self.remove_player(id, &format!("kicked: {plain}"), Some(reason));
    }

    /// Sends a packet to every player, encoding it once per version.
    pub fn broadcast<P: Clientbound>(&mut self, packet: &P) {
        let mut frames = Frames::new(packet, self.encoder);
        for p in &mut self.players {
            if let Some(f) = frames.get(p.version) {
                p.conn.send_frame(f);
            }
        }
    }

    pub fn broadcast_message(&mut self, text: Text) {
        tracing::info!("{}", text.to_plain());
        self.broadcast(&SystemChat {
            content: text,
            overlay: false,
        });
    }

    fn publish_status(&mut self) {
        self.status_dirty = false;
        let sample = self
            .players
            .iter()
            .take(12)
            .map(|p| (p.profile.name.clone(), p.profile.uuid))
            .collect();
        self.net.status.store(Arc::new(StatusInfo {
            online: self.players.len() as u32,
            sample,
        }));
    }

    fn broadcast_latency(&mut self) {
        if self.players.is_empty() {
            return;
        }
        let entries = self.players.iter().map(info_entry).collect();
        self.broadcast(&PlayerInfoUpdate {
            actions: player_info::UPDATE_LATENCY,
            entries,
        });
    }

    fn kick_overloaded(&mut self) {
        while let Some(i) = self.players.iter().position(|p| p.conn.overloaded()) {
            tracing::warn!(
                "{} is not reading fast enough ({} bytes queued)",
                self.players[i].name(),
                self.players[i].conn.queued()
            );
            self.kick(i, Text::translatable("disconnect.timeout", Vec::new()));
        }
    }

    fn resend_teleports(&mut self) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let due = p
                .awaiting_teleport
                .is_some_and(|(_, sent)| self.tick - sent >= TELEPORT_RESEND_TICKS);
            if due {
                let (pos, yaw, pitch) = (p.pos, p.yaw, p.pitch);
                self.teleport(i, pos, yaw, pitch);
            }
        }
    }

    /// Moves a player (server-side teleport) and waits for the client to confirm it.
    pub fn teleport(&mut self, i: usize, pos: [f64; 3], yaw: f32, pitch: f32) {
        let tick = self.tick;
        let p = &mut self.players[i];
        p.next_teleport_id = p.next_teleport_id.wrapping_add(1);
        let id = p.next_teleport_id;
        p.awaiting_teleport = Some((id, tick));
        p.pos = pos;
        p.yaw = yaw;
        p.pitch = pitch;
        p.conn.send(&SyncPlayerPosition {
            teleport_id: id,
            pos,
            velocity: [0.0; 3],
            yaw,
            pitch,
            relative: 0,
        });
        self.update_view(i);
        self.visibility_dirty = true;
    }

    /// Re-centres a player's chunk view after a move or a view distance change.
    pub fn update_view(&mut self, i: usize) {
        let tick = self.tick;
        let radius = self.players[i].view_radius(self.config.view_distance);
        let p = &mut self.players[i];
        let center = p.chunk();
        if center == p.view.center && radius == p.view.radius {
            return;
        }
        if center != p.view.center {
            p.conn.send(&SetCenterChunk {
                x: center.x,
                z: center.z,
            });
        }
        let change = p.view.update(center, radius);
        for pos in change.forget {
            p.conn.send(&ForgetChunk { x: pos.x, z: pos.z });
            self.world.remove_viewer(pos, tick);
        }
        self.visibility_dirty = true;
    }

    fn send_chunks(&mut self) {
        let tick = self.tick;
        let legacy_limit = self.config.legacy_chunk_sends_per_tick as usize;
        for p in &mut self.players {
            if !p.view.has_pending() {
                continue;
            }
            let batching = p.version.has_configuration_state();
            let positions = if batching {
                p.view.next_batch()
            } else if p.conn.queued() < LEGACY_QUEUE_LIMIT {
                p.view.next_legacy(legacy_limit)
            } else {
                Vec::new()
            };
            if positions.is_empty() {
                continue;
            }
            if batching {
                p.conn.send(&ChunkBatchStart);
            }
            for &pos in &positions {
                let frames = self.world.chunk_frames(pos, tick);
                self.world.add_viewer(pos, tick);
                p.conn.send_chunk(&frames);
            }
            if batching {
                p.conn.send(&ChunkBatchFinished {
                    size: positions.len() as i32,
                });
            }
            self.visibility_dirty = true;
        }
    }

    fn handle_packet(&mut self, i: usize, packet: PlayPacket) {
        match packet {
            PlayPacket::ConfirmTeleport { id } => {
                let p = &mut self.players[i];
                if p.awaiting_teleport.is_some_and(|(want, _)| want == id) {
                    p.awaiting_teleport = None;
                }
            }
            PlayPacket::Move(m) => self.handle_move(i, m),
            PlayPacket::Chat { message } => self.chat(i, &message),
            PlayPacket::Command { command } => commands::run(self, commands::Source::Player(i), &command),
            PlayPacket::ClientInformation(info) => {
                let p = &mut self.players[i];
                if p.info.skin_parts != info.skin_parts {
                    p.metadata_dirty = true;
                }
                let view_changed = p.info.view_distance != info.view_distance;
                p.info = info;
                if view_changed {
                    self.update_view(i);
                }
            }
            PlayPacket::CustomPayload(payload) => {
                if payload.channel == "minecraft:brand" {
                    let brand = morecore_protocol::Reader::new(&payload.data)
                        .string(64)
                        .ok()
                        .map(|s| s.into_owned());
                    self.players[i].brand = brand;
                }
            }
            PlayPacket::ChunkBatchReceived { chunks_per_tick } => {
                self.players[i].view.batch_received(chunks_per_tick);
            }
            PlayPacket::Swing { offhand } => {
                let p = &mut self.players[i];
                if p.swings.len() < 4 {
                    p.swings.push(offhand);
                }
            }
            PlayPacket::PlayerCommand { action, .. } => {
                let p = &mut self.players[i];
                let (sneak, sprint) = (p.sneaking, p.sprinting);
                match action {
                    PlayerCommandAction::StartSneaking => p.sneaking = true,
                    PlayerCommandAction::StopSneaking => p.sneaking = false,
                    PlayerCommandAction::StartSprinting => p.sprinting = true,
                    PlayerCommandAction::StopSprinting => p.sprinting = false,
                    _ => {}
                }
                if (sneak, sprint) != (p.sneaking, p.sprinting) {
                    p.metadata_dirty = true;
                }
            }
            PlayPacket::PlayerInput { flags } => {
                let p = &mut self.players[i];
                let sneaking = flags & input::SHIFT != 0;
                if sneaking != p.sneaking {
                    p.sneaking = sneaking;
                    p.metadata_dirty = true;
                }
            }
            PlayPacket::SetHeldItem { slot } => self.handle_set_held_item(i, slot),
            PlayPacket::PlayerAction {
                action,
                pos,
                face: _,
                sequence,
            } => self.handle_player_action(i, action, pos, sequence),
            PlayPacket::UseItemOn {
                hand,
                pos,
                face,
                cursor,
                inside_block: _,
                sequence,
            } => self.handle_use_item_on(i, hand, pos, face, cursor, sequence),
            PlayPacket::UseItem { hand: _, sequence } => {
                // Using items in the air (food, bows…) comes with M3; the prediction is settled.
                self.ack_block_changes(i, sequence);
            }
            PlayPacket::SetCreativeSlot { slot, item } => self.handle_set_creative_slot(i, slot, item),
            PlayPacket::PickItemFromBlock { pos, include_data: _ } => self.handle_pick_block(i, pos),
            PlayPacket::PickInventorySlot { slot } => self.handle_pick_slot(i, slot),
            PlayPacket::KeepAlive(_)
            | PlayPacket::Pong(_)
            | PlayPacket::PlayerLoaded
            | PlayPacket::ClientTickEnd
            | PlayPacket::Other(_) => {}
        }
    }

    fn handle_move(&mut self, i: usize, m: MovePlayer) {
        let p = &mut self.players[i];
        if p.awaiting_teleport.is_some() {
            return;
        }
        if let Some((yaw, pitch)) = m.rotation {
            if !yaw.is_finite() || !pitch.is_finite() {
                self.kick(
                    i,
                    Text::translatable("multiplayer.disconnect.invalid_player_movement", Vec::new()),
                );
                return;
            }
            p.yaw = yaw.rem_euclid(360.0);
            p.pitch = pitch.clamp(-90.0, 90.0);
        }
        p.on_ground = m.on_ground;
        let Some(new) = m.pos else { return };
        let valid = new.iter().all(|c| c.is_finite())
            && new[0].abs() < 3.0e7
            && new[2].abs() < 3.0e7
            && new[1].abs() < 2.0e7;
        if !valid {
            self.kick(
                i,
                Text::translatable("multiplayer.disconnect.invalid_player_movement", Vec::new()),
            );
            return;
        }
        let d2: f64 = (0..3).map(|k| (new[k] - p.pos[k]).powi(2)).sum();
        // Vanilla's "moved too quickly" threshold: 10 blocks per packet.
        if d2 > 100.0 {
            tracing::warn!("{} moved too quickly! {:.1} blocks", p.name(), d2.sqrt());
            let (pos, yaw, pitch) = (p.pos, p.yaw, p.pitch);
            self.teleport(i, pos, yaw, pitch);
            return;
        }
        let old_chunk = p.chunk();
        p.pos = new;
        if p.chunk() != old_chunk {
            self.update_view(i);
        }
    }

    fn chat(&mut self, i: usize, message: &str) {
        if message.chars().any(|c| c == '§' || c < ' ' || c == '\u{7f}') {
            self.kick(
                i,
                Text::translatable("multiplayer.disconnect.illegal_characters", Vec::new()),
            );
            return;
        }
        let message = message.trim();
        if message.is_empty() {
            return;
        }
        let name = self.players[i].display_name();
        let text = Text::translatable("chat.type.text", vec![name, Text::literal(message)]);
        self.broadcast_message(text);
    }

    pub fn send_message(&mut self, i: usize, text: Text) {
        self.players[i].conn.send(&SystemChat {
            content: text,
            overlay: false,
        });
    }

    /// Kicks everyone and stops the network listener.
    fn stop(&mut self) {
        tracing::info!("Stopping the server");
        let reason = Text::translatable("multiplayer.disconnect.server_shutdown", Vec::new());
        while let Some(p) = self.players.first() {
            let id = p.id;
            self.remove_player(id, "server stopped", Some(reason.clone()));
        }
        let _ = self.shutdown.send(true);
    }
}

fn info_entry(p: &Player) -> PlayerInfoEntry {
    PlayerInfoEntry {
        uuid: p.profile.uuid,
        name: p.profile.name.clone(),
        properties: p.profile.properties.clone(),
        game_mode: p.game_mode,
        listed: true,
        latency: p.conn.latency_ms() as i32,
        display_name: None,
        list_order: 0,
        show_hat: true,
    }
}
