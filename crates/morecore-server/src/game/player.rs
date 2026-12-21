//! A player's game state, owned by the game thread.

use super::regions::SectionRect;
use std::collections::VecDeque;
use std::net::IpAddr;
use std::time::Instant;

use morecore_protocol::packets::ClientInformation;
use morecore_protocol::packets::play::{EquipmentSlot, Hand, ItemStack, MetaValue, Pose, entity_data};
use morecore_text::Text;
use morecore_types::{ChunkPos, Direction, GameMode, ProtocolVersion};
use rustc_hash::FxHashSet;

use super::PlayerId;
use super::inventory::Inventory;
use super::view::ChunkView;
use crate::net::outbound::PlayerConn;
use crate::profile::GameProfile;

/// Position and rotation as last sent to viewers (entity movement is relative to it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SentPosition {
    /// Position in 1/4096 blocks.
    pub pos: [i64; 3],
    pub yaw: u8,
    pub pitch: u8,
    pub head: u8,
    pub on_ground: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct RawMovementKey {
    pub(super) pos: [u64; 3],
    pub(super) angles: [u32; 2],
    pub(super) on_ground: bool,
}

pub fn quantize(pos: [f64; 3]) -> [i64; 3] {
    pos.map(|c| (c * 4096.0).round() as i64)
}

/// Ordered four-packet-per-tick swing budget, kept inline to avoid queue allocation.
#[derive(Default)]
pub(super) struct PendingSwings {
    hands: [bool; 4],
    len: u8,
}

impl PendingSwings {
    pub(super) fn push(&mut self, offhand: bool) {
        if let Some(slot) = self.hands.get_mut(usize::from(self.len)) {
            *slot = offhand;
            self.len += 1;
        }
    }

    pub(super) fn clear(&mut self) {
        self.len = 0;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(super) fn into_hands(self) -> impl Iterator<Item = bool> {
        self.hands.into_iter().take(usize::from(self.len))
    }
}

pub struct Player {
    pub(super) claim: SectionRect,
    pub(super) tags: super::player_tags::PlayerTags,
    pub(super) personal_spawn: Option<(morecore_types::BlockPos, [f32; 2])>,
    pub(super) inbox: VecDeque<super::command_timing::QueuedPacket>,
    pub id: PlayerId,
    pub entity_id: i32,
    pub profile: GameProfile,
    pub version: ProtocolVersion,
    pub conn: PlayerConn,
    pub address: IpAddr,
    pub info: ClientInformation,
    pub brand: Option<String>,
    pub game_mode: GameMode,
    pub op_level: u8,

    pub pos: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub on_ground: bool,
    pub sneaking: bool,
    pub sprinting: bool,

    /// Teleport waiting for the client's confirmation: (id, tick sent). Movement is ignored until
    /// it is confirmed, like vanilla.
    pub awaiting_teleport: Option<(i32, u64)>,
    pub next_teleport_id: i32,
    pub(super) dimension_switch_pending: bool,
    pub(super) portal_timer: super::portal::PortalTimer,
    pub(super) mining: super::mining::MiningState,
    pub(super) pickaxe_mining: super::mining::PickaxeMiningState,
    pub(super) mining_face: Option<Direction>,
    pub(super) vitals: super::vitals::Vitals,
    pub(super) last_air_sent: i16,
    pub(super) persist_vitals: bool,
    pub(super) last_melee_attempt: Option<u64>,
    pub(super) last_attack: Option<u64>,
    pub(super) last_melee_hurt: Option<u64>,
    pub(super) fall: super::fall::FallTracker,
    pub(super) eating: super::food::EatState,
    pub(super) regen: super::vitals::NaturalRegen,
    pub(super) last_sprint_cost: Option<u64>,

    pub view: ChunkView,
    /// Players that currently see this player.
    pub viewers: FxHashSet<PlayerId>,
    pub sent: SentPosition,
    /// Exact inputs to the last movement sample for the current wire baseline.
    pub(super) movement_raw: Option<RawMovementKey>,
    /// Metadata changed since it was last sent.
    pub metadata_dirty: bool,
    /// Arm swings to show this tick (true = off hand).
    pub(super) swings: PendingSwings,
    pub inventory: Inventory,
    pub(super) experience: super::experience::Experience,
    /// Rejected 1.16.5 window-0 action awaiting the client's acceptance of resynchronization.
    pub(super) rejected_inventory_action: Option<i16>,
    pub(super) open_chest: Option<super::chest_view::ChestView>,
    pub(super) open_workbench: Option<Box<super::workbench::Workbench>>,
    pub(super) open_furnace: Option<Box<super::furnace::Furnace>>,
    pub(super) last_chest_window: u8,
    /// Held and worn items as last sent to viewers, in [`EquipmentSlot::ALL`] order.
    pub equipment_sent: [Option<ItemStack>; 6],
    /// Highest block change sequence to acknowledge at the end of the tick (1.19+ clients).
    pub block_ack: Option<i32>,
    /// Last accepted modern instant crop harvest for replay rejection.
    pub(super) last_snowball_sequence: Option<i32>,
    pub(super) last_crop_harvest_sequence: Option<i32>,
    /// Last accepted modern cake bite, not persisted across sessions.
    pub(super) last_cake_bite_sequence: Option<i32>,
    pub(super) last_daylight_use_sequence: Option<i32>,
    pub(super) last_floor_bell_ring: Option<u64>,
    pub(super) last_note_attack: Option<u64>,
    pub(super) last_cauldron_use: Option<(u64, i32)>,
    pub(super) last_beetroot_fertilize_sequence: Option<i32>,
    pub joined_tick: u64,
    pub(super) last_activity: Instant,
    /// Horizontal movement since the last visibility pass (including within a chunk).
    pub(super) visibility_moved: bool,
    /// Set once the player is removed; later events for it are ignored.
    pub removed: bool,
}

impl Player {
    pub(super) fn close_workbench(&mut self, notify: bool) -> bool {
        let Some(view) = self.open_workbench.take() else {
            return false;
        };
        if notify {
            self.conn.send(&morecore_protocol::packets::play::CloseContainer {
                window_id: view.window_id,
            });
        }
        true
    }

    pub(super) fn close_furnace(&mut self, notify: bool) -> bool {
        let Some(view) = self.open_furnace.take() else {
            return false;
        };
        if notify {
            self.conn.send(&morecore_protocol::packets::play::CloseContainer {
                window_id: view.window_id,
            });
        }
        true
    }

    pub(super) fn close_projected_menu(&mut self, notify: bool) -> bool {
        let workbench = self.close_workbench(notify);
        self.close_furnace(notify) || workbench
    }

    pub(super) fn close_chest(&mut self, notify: bool) {
        if let Some(view) = self.open_chest.take() {
            if notify {
                self.conn.send(&morecore_protocol::packets::play::CloseContainer {
                    window_id: view.window_id,
                });
            }
        }
    }

    pub(super) fn sprint_permitted(&self) -> bool {
        !matches!(self.game_mode, GameMode::Survival | GameMode::Adventure)
            || self
                .vitals
                .sprint_allowed(self.sneaking, self.eating.hand().is_some())
    }

    pub(super) fn clear_disallowed_sprint(&mut self) {
        if self.sprinting && !self.sprint_permitted() {
            self.sprinting = false;
            self.metadata_dirty = true;
        }
    }

    pub(super) fn send_vitals(&mut self) {
        use morecore_protocol::packets::play::SetHealth;
        self.clear_disallowed_sprint();
        let stats = self.vitals.snapshot();
        self.conn.send(&SetHealth {
            health: stats.health,
            food: stats.food,
            saturation: stats.saturation,
        });
    }

    pub(super) fn apply_hurt(&mut self, amount: f32, lethal: bool, message: &'static str) -> bool {
        self.apply_hurt_with_exhaustion(amount, lethal, message, None)
    }

    /// Apply damage-source exhaustion and health as one authoritative update.
    /// No state is committed if the hit was not accepted at the current health floor.
    pub(super) fn apply_hurt_with_exhaustion(
        &mut self,
        amount: f32,
        lethal: bool,
        message: &'static str,
        exhaustion: Option<f32>,
    ) -> bool {
        use super::vitals::VitalDamage;
        use morecore_protocol::packets::play::CombatDeath;

        let mut after = self.vitals;
        if let Some(exhaustion) = exhaustion {
            after.exhaust(exhaustion);
        }
        let result = if lethal {
            after.hurt_lethal(amount)
        } else if after.hurt_nonlethal(amount) {
            VitalDamage::Hurt
        } else {
            VitalDamage::Unchanged
        };
        if result == VitalDamage::Unchanged {
            return false;
        }
        self.vitals = after;
        self.send_vitals();
        if result == VitalDamage::Died {
            // Menus belong to the living interaction, not the death screen.
            // Their transient projections must not survive until respawn. The
            // canonical inventory (including already paid output) stays intact.
            let had_chest = self.open_chest.is_some();
            self.close_chest(true);
            let projected_closed = self.close_projected_menu(true);
            let personal_settled = self.inventory.settle_personal_crafting_on_death();
            if had_chest || projected_closed || personal_settled {
                super::region::Region::send_plain_inventory_snapshot(self);
            }
            self.cancel_mining();
            self.cancel_eating();
            self.regen.reset();
            self.fall.reset();
            self.sprinting = false;
            self.swings.clear();
            self.conn.send(&CombatDeath {
                player_id: self.entity_id,
                message: morecore_text::Text::literal(message),
            });
        }
        true
    }

    pub(super) fn cancel_eating(&mut self) {
        if self.eating.hand().is_some() {
            self.eating.cancel();
            self.metadata_dirty = true;
        }
    }

    pub(super) fn cancel_mining(&mut self) {
        self.mining.cancel();
        self.pickaxe_mining.cancel();
        self.mining_face = None;
    }

    pub fn chunk(&self) -> ChunkPos {
        ChunkPos::from_block_coords(self.pos[0], self.pos[2])
    }

    pub fn name(&self) -> &str {
        &self.profile.name
    }

    pub fn display_name(&self) -> Text {
        Text::literal(self.profile.name.clone())
    }

    /// View distance for this player: the client's wish, at least 2, at most the server's.
    pub fn view_radius(&self, server: u8) -> i32 {
        i32::from(self.info.view_distance).clamp(2, i32::from(server))
    }

    pub fn shared_flags(&self) -> u8 {
        let mut f = 0;
        if self.sneaking {
            f |= entity_data::FLAG_CROUCHING;
        }
        if self.sprinting {
            f |= entity_data::FLAG_SPRINTING;
        }
        f
    }

    pub fn pose(&self) -> Pose {
        if self.sneaking {
            Pose::Crouching
        } else {
            Pose::Standing
        }
    }

    /// Metadata entries other players need for this player in `v`.
    pub fn metadata(&self, v: ProtocolVersion) -> Vec<(u8, MetaValue)> {
        vec![
            (entity_data::SHARED_FLAGS, MetaValue::Byte(self.shared_flags())),
            (entity_data::POSE, MetaValue::Pose(self.pose())),
            (
                entity_data::living_flags(v),
                MetaValue::Byte(match self.eating.hand() {
                    Some(Hand::Main) => entity_data::FLAG_USING_ITEM,
                    Some(Hand::Off) => entity_data::FLAG_USING_ITEM | entity_data::FLAG_ACTIVE_OFFHAND,
                    None => 0,
                }),
            ),
            (
                entity_data::player_skin_parts(v),
                MetaValue::Byte(self.info.skin_parts & 0x7F),
            ),
        ]
    }

    pub(super) fn sync_own_air_supply(&mut self, tick: u64) {
        use morecore_protocol::packets::play::SetEntityData;

        let Some(air) = self.vitals.air_supply_update(self.last_air_sent, tick) else {
            return;
        };
        self.last_air_sent = air;
        self.conn.send(&SetEntityData {
            entity_id: self.entity_id,
            entries: vec![(entity_data::AIR_SUPPLY, MetaValue::Int(i32::from(air)))],
        });
    }

    /// Held and worn items, in [`EquipmentSlot::ALL`] order.
    pub fn equipment(&self) -> [Option<ItemStack>; 6] {
        EquipmentSlot::ALL.map(|slot| self.inventory.equipment(slot))
    }

    /// Player Abilities flags for the game mode.
    pub fn ability_flags(&self) -> u8 {
        match self.game_mode {
            // invulnerable | may fly | instant build
            GameMode::Creative => 0x01 | 0x04 | 0x08,
            // invulnerable | flying | may fly
            GameMode::Spectator => 0x01 | 0x02 | 0x04,
            GameMode::Survival | GameMode::Adventure => 0,
        }
    }
}
