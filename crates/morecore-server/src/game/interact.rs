//! Player actions on blocks and items: breaking and placing blocks, the held slot, the creative
//! inventory, swapping hands and picking blocks.
//!
//! Breaking is creative-only until mining speeds, tools and drops come (M3): a survival player's
//! digging is answered with the block's real state, so the client puts it back.

use morecore_data::BlockState;
use morecore_protocol::packets::play::{
    BlockDestroyEffect, BlockUpdate, Hand, ItemStack, LegacyDiggingAck, PlayerActionKind, SetHeldItem,
    SystemChat,
};
use morecore_text::{NamedColor, Text};
use morecore_types::{BlockPos, Dimension, Direction, GameMode, ProtocolVersion};

use super::block::{self, BlockGetter, PlaceContext};
use super::broadcast::Frames;
use super::inventory;
use super::player::Player;
use super::region::Region;
use super::{PlayerId, Shared};

/// Blocks a player may reach: the block interaction range (4.5, creative 5) plus the server's
/// tolerance of one block, measured from the eyes to the nearest point of the block.
const SURVIVAL_REACH: f64 = 5.5;
const CREATIVE_REACH: f64 = 6.0;
/// Others see block break particles up to this distance.
const EFFECT_RANGE: f64 = 64.0;
/// The world border's half size (vanilla's maximum).
const BORDER: i32 = 29_999_984;
/// Player bounding box.
const PLAYER_WIDTH: f64 = 0.6;
const PLAYER_HEIGHT: f64 = 1.8;
const SNEAKING_HEIGHT: f64 = 1.5;

/// Eye height of a swimming, crawling or gliding player.
const LOW_EYE_HEIGHT: f64 = 0.4;

fn eye_height(p: &Player) -> f64 {
    if p.sneaking { 1.27 } else { 1.62 }
}

fn can_reach(p: &Player, pos: BlockPos) -> bool {
    let reach = if p.game_mode == GameMode::Creative {
        CREATIVE_REACH
    } else {
        SURVIVAL_REACH
    };
    // The server does not track swimming and crawling poses yet, so a block reachable from
    // their lower eyes is accepted too.
    [eye_height(p), LOW_EYE_HEIGHT]
        .into_iter()
        .any(|h| within_reach([p.pos[0], p.pos[1] + h, p.pos[2]], pos, reach))
}

/// Whether the nearest point of the block at `pos` is closer than `reach` to `eye`.
fn within_reach(eye: [f64; 3], pos: BlockPos, reach: f64) -> bool {
    let min = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    let d2: f64 = (0..3)
        .map(|k| (eye[k] - eye[k].clamp(min[k], min[k] + 1.0)).powi(2))
        .sum();
    d2 < reach * reach
}

/// Whether the player's box overlaps the block cube at `pos`.
fn overlaps(p: &Player, pos: BlockPos) -> bool {
    let h = if p.sneaking {
        SNEAKING_HEIGHT
    } else {
        PLAYER_HEIGHT
    };
    let half = PLAYER_WIDTH / 2.0;
    let lo = [p.pos[0] - half, p.pos[1], p.pos[2] - half];
    let hi = [p.pos[0] + half, p.pos[1] + h, p.pos[2] + half];
    let b = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    (0..3).all(|k| lo[k] < b[k] + 1.0 && hi[k] > b[k])
}

/// Items that cannot break blocks in creative mode (weapons, the debug stick).
fn cannot_break_in_creative(item: Option<ItemStack>) -> bool {
    let Some(item) = item else { return false };
    let name = morecore_data::ITEMS[usize::from(item.item)].name;
    name.ends_with("_sword") || name.ends_with("_spear") || matches!(name, "trident" | "mace" | "debug_stick")
}

impl Region {
    /// The y range a player builds in: the world's, cut to what 1.16.5 clients can show.
    fn build_limits(&self, ctx: &Shared<'_>, p: &Player) -> (i32, i32) {
        let (min, max) = (ctx.world.min_y(), ctx.world.max_y());
        if p.version == ProtocolVersion::V1_16_5 {
            (min.max(0), max.min(255))
        } else {
            (min, max)
        }
    }

    /// Spawn protection and the world border (vanilla's `mayInteract`). Read-only support may
    /// still be clicked to place a block at a different, writable point.
    fn may_interact_at(&self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        if !self.may_use(pos.chunk())
            || pos.x.unsigned_abs() >= BORDER as u32
            || pos.z.unsigned_abs() >= BORDER as u32
        {
            return false;
        }
        let radius = ctx.config.spawn_protection;
        if radius <= 0 || !ctx.has_ops || self.players[i].op_level > 0 {
            return true;
        }
        let spawn = ctx.world.spawn;
        (pos.x - spawn.x).abs().max((pos.z - spawn.z).abs()) > radius
    }

    fn may_build_at(&self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        self.may_interact_at(ctx, i, pos) && self.can_change_block(pos, ctx)
    }

    pub(super) fn ack_block_changes(&mut self, i: usize, sequence: i32) {
        let p = &mut self.players[i];
        if p.version != ProtocolVersion::V1_16_5 {
            p.block_ack = Some(p.block_ack.map_or(sequence, |s| s.max(sequence)));
        }
    }

    /// The player's view of a block is put back to the server's.
    fn resend_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) {
        if let Some(state) = self.block(pos, ctx) {
            self.players[i].conn.send(&BlockUpdate { pos, state: state.0 });
        } else if !ctx.config.persistent_world {
            self.players[i].conn.send(&BlockUpdate {
                pos,
                state: BlockState::AIR.0,
            });
        }
    }

    pub(super) fn handle_player_action(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        action: PlayerActionKind,
        pos: BlockPos,
        sequence: i32,
    ) {
        match action {
            PlayerActionKind::StartDestroyBlock
            | PlayerActionKind::AbortDestroyBlock
            | PlayerActionKind::StopDestroyBlock => {
                self.block_break_action(ctx, i, action, pos);
                self.ack_block_changes(i, sequence);
            }
            PlayerActionKind::DropItem | PlayerActionKind::DropAllItems => {
                let p = &mut self.players[i];
                if p.game_mode != GameMode::Spectator {
                    // Item entities come with M3; the dropped item is gone.
                    p.inventory
                        .drop_selected(action == PlayerActionKind::DropAllItems);
                }
            }
            PlayerActionKind::SwapItemWithOffhand => {
                let p = &mut self.players[i];
                if p.game_mode != GameMode::Spectator {
                    p.inventory.swap_hands();
                }
            }
            PlayerActionKind::ReleaseUseItem | PlayerActionKind::Other(_) => {}
        }
    }

    fn block_break_action(&mut self, ctx: &Shared<'_>, i: usize, action: PlayerActionKind, pos: BlockPos) {
        let p = &self.players[i];
        let legacy = p.version == ProtocolVersion::V1_16_5;
        let (min_y, max_y) = self.build_limits(ctx, p);
        let creative = p.game_mode == GameMode::Creative;
        if ctx.config.persistent_world && !self.chunks.is_loaded(pos.chunk()) {
            return;
        }
        let ok = if !can_reach(p, pos) {
            false
        } else if pos.y > max_y || pos.y < min_y {
            self.resend_block(ctx, i, pos);
            false
        } else {
            match action {
                PlayerActionKind::StartDestroyBlock => {
                    if !self.may_build_at(ctx, i, pos) || !creative {
                        // Survival digging (mining speed, tools, drops) comes in M3.
                        self.resend_block(ctx, i, pos);
                        false
                    } else {
                        self.destroy_block(ctx, i, pos)
                    }
                }
                PlayerActionKind::StopDestroyBlock => {
                    if !creative {
                        self.resend_block(ctx, i, pos);
                    }
                    true
                }
                _ => true,
            }
        };
        if legacy {
            // 1.16.5 confirms every digging action with the block's state.
            let state = self.block(pos, ctx).unwrap_or(BlockState::AIR);
            self.players[i].conn.send(&LegacyDiggingAck {
                pos,
                state: state.0,
                action,
                successful: ok,
            });
        }
    }

    /// A creative player breaks a block (and the other half of doors, beds, tall plants).
    fn destroy_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        let state = self.block(pos, ctx).unwrap_or(BlockState::AIR);
        let p = &self.players[i];
        if cannot_break_in_creative(p.inventory.main_hand()) {
            return false;
        }
        if block::is_admin_block(state) && p.op_level < 2 {
            self.resend_block(ctx, i, pos);
            return false;
        }
        if state.is_air() {
            return true;
        }
        let mut changes = vec![(pos, block::remains_of(state))];
        let mut blocks = self.blocks(ctx);
        if let Some(other) = block::other_part(&mut blocks, pos, state) {
            changes.push((other, block::remains_of(blocks.block(other))));
        }
        if blocks.missing {
            self.resend_block(ctx, i, pos);
            return false;
        }
        if ctx.config.multiworld
            && ctx.world.dimension != Dimension::End
            && matches!(state.block().name, "obsidian" | "nether_portal")
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            let Some(interior) = block::nether_frame::collapse(pos, state, |test| {
                if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&test.y) {
                    return Some(BlockState::AIR);
                }
                if !self.may_use(test.chunk()) {
                    return None;
                }
                self.chunks.block(test)
            }) else {
                self.resend_block(ctx, i, pos);
                return false;
            };
            for test in interior {
                if !(min_y..=max_y).contains(&test.y) || !self.may_build_at(ctx, i, test) {
                    self.resend_block(ctx, i, pos);
                    return false;
                }
                changes.push((test, BlockState::AIR));
            }
        }
        let actor = self.players[i].id;
        if !self.change_blocks(ctx, &changes, Some(actor)) {
            for &(test, _) in &changes {
                self.resend_block(ctx, i, test);
            }
            return false;
        }
        true
    }

    /// Sets blocks and shows the changes to everyone who has the chunks; with `broken_by`, others
    /// also see the old blocks break. A read-only or unavailable part rejects the whole operation.
    pub(super) fn change_blocks(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
        broken_by: Option<PlayerId>,
    ) -> bool {
        if changes.iter().any(|(pos, _)| !self.can_change_block(*pos, ctx)) {
            return false;
        }
        for &(pos, new) in changes {
            let old = match self.set_block(pos, new, ctx) {
                Some(old) if old != new => old,
                _ => continue,
            };
            let chunk = pos.chunk();
            let center = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ];
            let update = BlockUpdate { pos, state: new.0 };
            let effect = BlockDestroyEffect { pos, state: old.0 };
            let mut updates = Frames::new(&update, ctx.encoder);
            let mut effects = Frames::new(&effect, ctx.encoder);
            for p in &mut self.players {
                if !p.view.sent.contains(&chunk) {
                    continue;
                }
                if p.version == ProtocolVersion::V1_16_5 && !(0..256).contains(&pos.y) {
                    continue;
                }
                if let Some(f) = updates.get(p.version) {
                    p.conn.send_frame(f);
                }
                let near =
                    (0..3).map(|k| (p.pos[k] - center[k]).powi(2)).sum::<f64>() < EFFECT_RANGE * EFFECT_RANGE;
                if broken_by.is_some_and(|id| id != p.id) && near {
                    if let Some(f) = effects.get(p.version) {
                        p.conn.send_frame(f);
                    }
                }
            }
        }
        true
    }

    pub(super) fn handle_use_item_on(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        hand: Hand,
        hit: (BlockPos, Direction, [f32; 3]),
        sequence: i32,
    ) {
        let (pos, face, cursor) = hit;
        self.ack_block_changes(i, sequence);
        let p = &self.players[i];
        if !can_reach(p, pos) {
            return;
        }
        // The hit point must be on (or right next to) the clicked block.
        if cursor
            .iter()
            .any(|&c| !c.is_finite() || (f64::from(c) - 0.5).abs() >= 1.000_000_1)
        {
            tracing::warn!(
                "Rejecting a block click from {}: the hit point is off the block",
                p.name()
            );
            return;
        }
        let (_, max_y) = self.build_limits(ctx, p);
        let mut placed = false;
        if pos.y > max_y {
            self.build_too_high(i, max_y);
        } else if p.awaiting_teleport.is_none() && self.may_interact_at(ctx, i, pos) {
            placed = self.use_item_on_block(ctx, i, hand, pos, face, cursor);
            let p = &self.players[i];
            let holds_block = p
                .inventory
                .get(p.inventory.hand_slot(hand))
                .and_then(|s| block::item_block(s.item))
                .is_some();
            if !placed && face == Direction::Up && pos.y >= max_y && holds_block {
                self.build_too_high(i, max_y);
            }
        }
        if !placed {
            let p = &mut self.players[i];
            let slot = p.inventory.hand_slot(hand);
            let may_predict = p.inventory.get(slot).is_some_and(|item| {
                block::item_block(item.item).is_some()
                    || morecore_data::ITEMS
                        .get(usize::from(item.item))
                        .is_some_and(|info| info.name == "ender_eye")
            });
            if p.game_mode == GameMode::Survival && may_predict {
                p.inventory.sync_slot(slot);
            }
        }
        // Whatever happened, the client gets both blocks as the server has them.
        self.resend_block(ctx, i, pos);
        self.resend_block(ctx, i, pos.relative(face));
    }

    fn build_too_high(&mut self, i: usize, max_y: i32) {
        // 1.16.5 states the build height (256), later versions the highest block (319).
        let limit = if self.players[i].version == ProtocolVersion::V1_16_5 {
            max_y + 1
        } else {
            max_y
        };
        let text = Text::translatable("build.tooHigh", vec![Text::literal(limit.to_string())])
            .color(NamedColor::Red);
        self.players[i].conn.send(&SystemChat {
            content: text,
            overlay: true,
        });
    }

    /// A click on a block with the item in `hand`; returns whether a block was placed.
    fn use_item_on_block(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        hand: Hand,
        pos: BlockPos,
        face: Direction,
        cursor: [f32; 3],
    ) -> bool {
        if ctx.config.persistent_world && !self.chunks.is_loaded(pos.chunk()) {
            return false;
        }
        let clicked = self.block(pos, ctx).unwrap_or(BlockState::AIR);
        let p = &self.players[i];
        if p.game_mode == GameMode::Spectator {
            return false;
        }
        let inv = &p.inventory;
        let has_items = inv.main_hand().is_some() || inv.off_hand().is_some();
        if hand == Hand::Main && !(p.sneaking && has_items) && block::takes_click(clicked) {
            // The block's own action (opening, flipping…) comes with block interactions (M4).
            return false;
        }
        if p.game_mode == GameMode::Adventure {
            return false;
        }
        let Some(stack) = inv.get(inv.hand_slot(hand)) else {
            return false;
        };
        let Some(info) = morecore_data::ITEMS.get(usize::from(stack.item)) else {
            return false;
        };
        let item_name = info.name;
        if item_name == "ender_eye" {
            let creative = p.game_mode == GameMode::Creative;
            let slot = inv.hand_slot(hand);
            let (min_y, max_y) = self.build_limits(ctx, p);
            let changes = (ctx.config.multiworld && ctx.world.dimension == Dimension::Overworld)
                .then(|| {
                    block::end_frame::insert_eye(
                        pos,
                        clicked,
                        |test| {
                            if !(min_y..=max_y).contains(&test.y) || !self.may_use(test.chunk()) {
                                return None;
                            }
                            self.chunks.block(test)
                        },
                        |test| {
                            (min_y..=max_y).contains(&test.y)
                                && self.may_build_at(ctx, i, test)
                                && self.chunks.is_loaded(test.chunk())
                        },
                    )
                })
                .flatten();
            let Some(changes) = changes else {
                return false;
            };
            if !self.change_blocks(ctx, &changes, None) {
                return false;
            }
            if !creative {
                self.players[i]
                    .inventory
                    .set(slot, Some(ItemStack::new(stack.item, stack.count - 1)));
            }
            return true;
        }
        if item_name == "flint_and_steel" {
            if !ctx.config.multiworld
                || ctx.world.dimension == Dimension::End
                || clicked.block().name != "obsidian"
            {
                return false;
            }
            let (min_y, max_y) = self.build_limits(ctx, p);
            let Some(changes) = block::nether_frame::ignition(pos.relative(face), |test| {
                if !(min_y..=max_y).contains(&test.y)
                    || !self.may_build_at(ctx, i, test)
                    || !self.chunks.is_loaded(test.chunk())
                {
                    return None;
                }
                self.chunks.block(test)
            }) else {
                return false;
            };
            // Item durability/components are not implemented; do not consume the whole tool.
            return self.change_blocks(ctx, &changes, None);
        }
        let Some(item_block) = block::item_block(stack.item) else {
            return false;
        };
        let (min_y, max_y) = self.build_limits(ctx, p);
        let placement_ctx = PlaceContext {
            clicked: pos,
            face,
            cursor,
            yaw: p.yaw,
            pitch: p.pitch,
            sneaking: p.sneaking,
            min_y,
            max_y,
        };
        let creative = p.game_mode == GameMode::Creative;
        let admin = creative && p.op_level >= 2;
        let mut blocks = self.blocks(ctx);
        let Some(placement) = block::place(&mut blocks, item_block, &placement_ctx) else {
            return false;
        };
        if blocks.missing
            || placement
                .parts
                .iter()
                .any(|(pos, _)| !self.may_build_at(ctx, i, *pos))
        {
            for &(part, _) in &placement.parts {
                self.resend_block(ctx, i, part);
            }
            return false;
        }
        let (main_pos, main_state) = placement.parts[0];
        if block::is_admin_block(main_state) && !admin {
            return false;
        }
        let blocked = main_state.block().has_collision()
            && self
                .players
                .iter()
                .any(|o| o.game_mode != GameMode::Spectator && overlaps(o, main_pos));
        if blocked {
            return false;
        }
        if !self.change_blocks(ctx, &placement.parts, None) {
            return false;
        }
        if !creative {
            self.players[i].inventory.consume(hand);
        }
        true
    }

    pub(super) fn handle_set_creative_slot(&mut self, i: usize, slot: i16, item: Option<ItemStack>) {
        let p = &mut self.players[i];
        if p.game_mode != GameMode::Creative {
            return;
        }
        let legacy = p.version == ProtocolVersion::V1_16_5;
        let valid_item = item.is_none_or(|s| {
            // 1.16.5 allowed any stack up to 64; later versions the item's own maximum.
            let max = if legacy {
                64
            } else {
                morecore_data::ITEMS
                    .get(usize::from(s.item))
                    .map_or(0, |info| i32::from(info.max_stack))
            };
            s.count <= max
        });
        // Slot -1 drops the item: item entities come with M3.
        if (1..inventory::SLOTS as i16).contains(&slot) && valid_item {
            if legacy {
                // 1.16.5 servers send the slot back, and 1.16.5 clients rely on it.
                p.inventory.set(slot as usize, item);
            } else {
                p.inventory.set_known(slot as usize, item);
            }
        }
    }

    pub(super) fn handle_set_held_item(&mut self, i: usize, slot: i16) {
        let p = &mut self.players[i];
        match u8::try_from(slot) {
            Ok(s) if s < 9 => p.inventory.select(s),
            _ => tracing::warn!("{} tried to select an invalid hotbar slot {slot}", p.name()),
        }
    }

    /// Middle click on a block (1.21.4+; older clients pick in creative themselves).
    pub(super) fn handle_pick_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) {
        let p = &self.players[i];
        if !can_reach(p, pos) || !self.chunks.is_loaded(pos.chunk()) {
            return;
        }
        let state = self.block(pos, ctx).unwrap_or(BlockState::AIR);
        let Some(item) = block::pick_item(state) else {
            return;
        };
        let p = &mut self.players[i];
        let creative = p.game_mode == GameMode::Creative;
        p.inventory.pick(item, creative);
        let slot = p.inventory.selected();
        p.conn.send(&SetHeldItem { slot });
    }

    /// 1.16.5 Pick Item: a main inventory slot (inventory numbering) moves into the hotbar.
    pub(super) fn handle_pick_slot(&mut self, i: usize, slot: i32) {
        let Some(window) = usize::try_from(slot).ok().and_then(inventory::window_slot) else {
            return;
        };
        let p = &mut self.players[i];
        p.inventory.pick_slot(window);
        let selected = p.inventory.selected();
        p.conn.send(&SetHeldItem { slot: selected });
    }

    /// Block change acknowledgements and inventory slots for the end of the tick (after the
    /// block updates they settle).
    pub(super) fn send_player_updates(&mut self) {
        for p in &mut self.players {
            if let Some(sequence) = p.block_ack.take() {
                p.conn
                    .send(&morecore_protocol::packets::play::BlockChangedAck { sequence });
            }
            if let Some(changes) = p.inventory.take_changes() {
                for (slot, item) in changes.slots {
                    p.conn.send(&morecore_protocol::packets::play::SetContainerSlot {
                        window_id: 0,
                        state_id: changes.state_id,
                        slot,
                        item,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_is_measured_to_the_block_box() {
        let eye = [0.5, 1.62, 0.5];
        assert!(within_reach(eye, BlockPos::new(0, 0, 0), 4.5));
        // Five blocks away along x: the near face is at 5.0 - 0.5 = 4.5.
        assert!(within_reach(eye, BlockPos::new(5, 1, 0), 4.6));
        assert!(!within_reach(eye, BlockPos::new(5, 1, 0), 4.5));
        // Diagonal: the nearest corner counts, not the centre.
        assert!(within_reach(eye, BlockPos::new(4, 4, 4), CREATIVE_REACH));
        assert!(!within_reach(eye, BlockPos::new(7, 1, 0), SURVIVAL_REACH));
    }

    #[test]
    fn weapons_cannot_break_in_creative() {
        let item = morecore_data::item_by_name("diamond_sword").unwrap();
        assert!(cannot_break_in_creative(Some(ItemStack::new(item, 1))));
        let item = morecore_data::item_by_name("stone").unwrap();
        assert!(!cannot_break_in_creative(Some(ItemStack::new(item, 1))));
        assert!(!cannot_break_in_creative(None));
    }
}
