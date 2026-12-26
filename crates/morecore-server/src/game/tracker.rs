//! Player visibility and movement: who sees whom, and the spawn, move, rotation, metadata and
//! animation packets for them. Each packet is encoded once per version for all viewers.

use std::sync::Arc;

use crate::net::outbound::PlayerConn;

use morecore_protocol::codec::angle_byte;
use morecore_protocol::packets::play::{
    CollectItem, EntityAnimation, EquipmentSlot, ItemEntityAppearance, ItemStack, MoveEntity, RemoveEntities,
    RotateHead, SetEntityData, SetEquipment, SpawnEntity, SpawnKind, TeleportEntity,
};
use morecore_types::{ChunkPos, GameMode, ProtocolVersion};
use rustc_hash::{FxHashMap, FxHashSet};

use super::broadcast::Frames;
use super::ground_item::{FallCell, FallStep, GroundItem};
use super::player::{Player, RawMovementKey, SentPosition, quantize};
use super::region::Region;
use super::{PlayerId, Shared};

/// Vanilla tracking range for players is 32 chunks, limited by the viewer's view distance.
const PLAYER_RANGE_CHUNKS: i32 = 32;
/// Check ordinary within-chunk movement at the same cadence as before.
const VISIBILITY_INTERVAL: u64 = 10;

pub(super) fn tick(g: &mut Region, ctx: &Shared<'_>) {
    let full = std::mem::take(&mut g.visibility_dirty);
    if full || ctx.tick % VISIBILITY_INTERVAL == 0 {
        update_visibility(g, full);
    }
    broadcast_movement(g, ctx);
    broadcast_metadata(g, ctx);
    broadcast_animations(g, ctx);
    broadcast_equipment(g, ctx);
}

fn reserve_ground_view(
    item: &mut GroundItem,
    appearance: ItemEntityAppearance,
    viewer: PlayerId,
    version: ProtocolVersion,
) -> Option<(SpawnEntity, SetEntityData)> {
    // Do not publish packets unless removal can be tracked for this exact viewer.
    if item.has_viewer(viewer) {
        return None;
    }
    let packets = appearance.packets(version).ok()?;
    item.add_viewer(viewer).then_some(packets)
}

struct ItemStackUpdates {
    appearance: ItemEntityAppearance,
    bodies: [Option<Arc<[u8]>>; ProtocolVersion::COUNT],
}

impl ItemStackUpdates {
    fn new(appearance: ItemEntityAppearance) -> Self {
        Self {
            appearance,
            bodies: Default::default(),
        }
    }

    fn send(&mut self, conn: &mut PlayerConn) {
        let version = conn.version();
        let body = &mut self.bodies[version.index()];
        let body = if let Some(body) = body {
            body
        } else {
            let Ok(packet) = self.appearance.stack_metadata(version) else {
                return;
            };
            let encoded = match morecore_protocol::packets::encode(&packet, version) {
                Ok(encoded) => encoded,
                Err(error) => {
                    tracing::debug!("not sending set_entity_data to {version}: {error}");
                    return;
                }
            };
            body.insert(Arc::from(encoded))
        };
        conn.send_shared_body(body);
    }
}

/// A linear coalescing pass bounded by the existing regional item limit.
fn merge_static_drops(items: &mut [GroundItem], now: u64) -> FxHashSet<i32> {
    use std::collections::hash_map::Entry;

    let mut candidates = FxHashMap::default();
    let mut changed = FxHashSet::default();
    for index in 0..items.len() {
        let Some(key) = items[index].static_merge_key(now) else {
            continue;
        };
        match candidates.entry(key) {
            Entry::Vacant(entry) => {
                entry.insert(index);
            }
            Entry::Occupied(mut entry) => {
                let survivor = *entry.get();
                let (before, live) = items.split_at_mut(index);
                let dst: &mut GroundItem = &mut before[survivor];
                if dst.merge_static_from(&mut live[0], now) {
                    changed.insert(dst.entity_id);
                    if live[0].stack().is_none() {
                        continue;
                    }
                    // Donor still exists: publish its remainder and make it
                    // the next candidate instead of the now-full survivor.
                    changed.insert(live[0].entity_id);
                }
                // Update the same bucket instead of looking up the key again.
                *entry.get_mut() = index;
            }
        }
    }
    changed
}

fn ground_item_fall_cell(state: morecore_data::BlockState) -> FallCell {
    if !state.is_valid() {
        return FallCell::Unknown;
    }
    if state.is_air() {
        return FallCell::Air;
    }
    let info = morecore_world::state::StateInfo::of(state.0);
    if info.has_fluid() {
        return FallCell::Fluid;
    }
    if state.block().name.ends_with("_trapdoor") {
        return match (state.get("half"), state.get("open"), state.get("waterlogged")) {
            (Some("bottom"), Some("false"), Some("false")) => FallCell::ClosedLowerTrapdoor,
            (_, _, Some("true")) => FallCell::Fluid,
            _ => FallCell::Unknown,
        };
    }
    if state.block().name == "snow" {
        return match state.get("layers").and_then(|layers| layers.parse::<u8>().ok()) {
            Some(1) => FallCell::Air,
            Some(layers @ 2..=8) => FallCell::SnowLayerHeight(layers - 1),
            _ => FallCell::Unknown,
        };
    }
    if matches!(state.block().name, "campfire" | "soul_campfire") {
        return match (state.get("lit"), state.get("waterlogged")) {
            (Some("false"), Some("false")) => FallCell::ExtinguishedCampfire,
            (_, Some("true")) => FallCell::Fluid,
            _ => FallCell::Unknown,
        };
    }
    if state.block().name == "soul_sand" {
        return FallCell::SoulSand;
    }
    if super::fall::soil_landing_top(state.block().name, state.get("moisture")).is_some() {
        return FallCell::FifteenSixteenths;
    }
    if morecore_data::block_has_tag(state.block_id(), "beds")
        && matches!(state.get("part"), Some("head" | "foot"))
    {
        return FallCell::Bed;
    }
    if morecore_data::block_has_tag(state.block_id(), "wool_carpets") {
        return FallCell::WoolCarpet;
    }
    if morecore_data::block_has_tag(state.block_id(), "slabs") {
        return match (state.get("type"), state.get("waterlogged")) {
            (Some("bottom"), Some("false")) => FallCell::LowerSlab,
            (Some("top" | "double"), Some("false")) => FallCell::FullSolid,
            (_, Some("true")) => FallCell::Fluid,
            _ => FallCell::Unknown,
        };
    }
    if info.blocks_motion() && info.light_filter() == 15 && state.block().name != "magma_block" {
        FallCell::FullSolid
    } else {
        FallCell::Unknown
    }
}

/// Ground items are visible only after a same-region viewer received their chunk.
pub(super) fn tick_ground_items(region: &mut Region, ctx: &Shared<'_>) {
    let merged = if ctx.config.experimental_static_item_merging
        && region.ground_items.len() > 1
        && ctx.tick % 5 == 0
    {
        merge_static_drops(&mut region.ground_items, ctx.tick)
    } else {
        FxHashSet::default()
    };
    let has_delivered_view =
        !region.ground_items.is_empty() && region.players.iter().any(|player| !player.view.sent.is_empty());
    let mut index = 0;
    while index < region.ground_items.len() {
        let item = &mut region.ground_items[index];
        if item.stack().is_none() || item.expired(ctx.tick) {
            region.remove_ground_item(index);
            continue;
        }
        if ctx.config.experimental_cactus_item_contact
            && let Some(cell) = super::ground_item::cactus_contact_cell(item.pos)
            && region
                .chunks
                .loaded_terrain_block(cell)
                .is_some_and(|state| state.block().name == "cactus")
        {
            // No inventory or pickup event: proven contact retires the
            // actual entity exactly once before any pickup can commit.
            region.remove_ground_item(index);
            continue;
        }
        let previous_fall = item.fall_snapshot();
        let fall = item.step_fall(|pos| {
            // A void placeholder may be sent to a client, but its air is not
            // confirmed terrain and must not advance or retire a falling drop.
            let Some(state) = region.chunks.loaded_terrain_block(pos) else {
                return FallCell::Unknown;
            };
            // The opt-in ordinary plate is collision-empty. The item must
            // rest on the real floor beneath it before pressing the plate.
            if ctx.config.experimental_pressure_plates && super::block::plate_state::is_plate(state) {
                return FallCell::Air;
            }
            ground_item_fall_cell(state)
        });
        if fall == FallStep::ReachedWorldBottom {
            region.remove_ground_item(index);
            continue;
        }
        let Some(appearance) = item.appearance() else {
            region.remove_ground_item(index);
            continue;
        };
        let movement = (previous_fall != item.fall_snapshot()).then_some(TeleportEntity {
            entity_id: item.entity_id,
            pos: item.pos,
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: fall == FallStep::Rested,
        });
        // A region with no delivered chunks cannot discover a new recipient.
        // Old recipients still need removal; item physics and plates run regardless.
        if has_delivered_view || item.has_any_viewers() {
            let mut moves = movement.as_ref().map(|packet| Frames::new(packet, ctx.encoder));
            let chunk = item.chunk();
            let mut merge_updates = merged
                .contains(&item.entity_id)
                .then(|| ItemStackUpdates::new(appearance));
            for p in &mut region.players {
                let visible = !p.removed
                    && !p.conn.is_closed()
                    && p.awaiting_teleport.is_none()
                    && !p.dimension_switch_pending
                    && p.view.sent.contains(&chunk)
                    && (p.version != ProtocolVersion::V1_16_5 || (0.0..256.0).contains(&item.pos[1]));
                if visible {
                    if item.has_viewer(p.id) {
                        if let Some(updates) = &mut merge_updates {
                            updates.send(&mut p.conn);
                        }
                        if let Some(frame) = moves.as_mut().and_then(|packets| packets.get(p.version)) {
                            p.conn.send_frame(frame);
                        }
                    } else if let Some((spawn, metadata)) =
                        reserve_ground_view(item, appearance, p.id, p.version)
                    {
                        p.conn.send(&spawn);
                        p.conn.send(&metadata);
                    }
                } else if item.remove_viewer(p.id) {
                    forget_ground_item(p, item.entity_id);
                }
            }
        }

        let mut collected_any = false;
        if item.can_scan_pickups(ctx.tick) {
            for index in 0..region.players.len() {
                let Some(stack) = item.stack() else { break };
                let p = &mut region.players[index];
                if p.game_mode == GameMode::Spectator
                    || p.conn.is_closed()
                    || !p.vitals.is_alive()
                    // A visual fallback may be seen by old clients, but must
                    // not turn a modern-only stack into an uneditable slot.
                    || morecore_data::remap::item_substituted(p.version, stack.item)
                    || !item.has_viewer(p.id)
                    || !super::pickup_range::touches(p.pos, p.sneaking, item.pos)
                {
                    continue;
                }
                let remaining = p.inventory.insert_plain_pickup(stack);
                let accepted = stack.count - remaining.map_or(0, |stack| stack.count);
                if accepted <= 0 {
                    continue;
                }
                // Each collector can spend only the current remainder. Debit
                // immediately before moving to the next player.
                let removed = item.take(ctx.tick, accepted);
                debug_assert_eq!(removed.map(|stack| stack.count), Some(accepted));
                collected_any = true;

                let packet = CollectItem {
                    item_entity_id: item.entity_id,
                    collector_entity_id: p.entity_id,
                    count: accepted,
                };
                let mut frames = Frames::new(&packet, ctx.encoder);
                let (before, collector_and_after) = region.players.split_at_mut(index);
                let (collector, after) = collector_and_after.split_first_mut().expect("existing collector");
                if let Some(frame) = frames.get(collector.version) {
                    collector.conn.send_frame(frame);
                }
                for viewer in before.iter_mut().chain(after) {
                    if item.has_viewer(viewer.id) && collector.viewers.contains(&viewer.id) {
                        if let Some(frame) = frames.get(viewer.version) {
                            viewer.conn.send_frame(frame);
                        }
                    }
                }
            }
        }
        // Interim remainders between same-tick collectors are not observable.
        if collected_any {
            let Some(remainder) = item.appearance() else {
                region.remove_ground_item(index);
                continue;
            };
            let mut pickup_updates = ItemStackUpdates::new(remainder);
            for p in &mut region.players {
                if item.has_viewer(p.id) {
                    pickup_updates.send(&mut p.conn);
                }
            }
        }
        index += 1;
    }
    region.press_stationary_item_plates(ctx);
}

pub(super) fn forget_ground_item(p: &mut Player, id: i32) {
    p.conn.send(&RemoveEntities { ids: vec![id] });
}

fn range_chunks(viewer: &Player) -> i32 {
    (viewer.view.radius - 1).clamp(1, PLAYER_RANGE_CHUNKS)
}

fn eligible_visible_target(viewer: &Player, target: &Player) -> bool {
    !target.removed && viewer.id != target.id && viewer.view.sent.contains(&target.chunk())
}

fn should_see(viewer: &Player, target: &Player) -> bool {
    if viewer.removed || !eligible_visible_target(viewer, target) {
        return false;
    }
    let r = f64::from(range_chunks(viewer) * 16);
    within_visibility_radius(viewer, target, r * r)
}

fn within_visibility_radius(viewer: &Player, target: &Player, radius_squared: f64) -> bool {
    let (dx, dz) = (viewer.pos[0] - target.pos[0], viewer.pos[2] - target.pos[2]);
    dx * dx + dz * dz <= radius_squared
}

fn canonical_player_type() -> Option<u16> {
    morecore_data::entity_type_by_name("player")
}

fn unquantize(q: [i64; 3]) -> [f64; 3] {
    q.map(|c| c as f64 / 4096.0)
}

fn angle_degrees(b: u8) -> f32 {
    f32::from(b) * 360.0 / 256.0
}

fn raw_movement_now(p: &Player) -> RawMovementKey {
    RawMovementKey {
        pos: p.pos.map(f64::to_bits),
        angles: [p.yaw.to_bits(), p.pitch.to_bits()],
        on_ground: p.on_ground,
    }
}

fn tracked_movement_sample(p: &mut Player) -> Option<SentPosition> {
    if p.viewers.is_empty() {
        return None;
    }
    let raw = raw_movement_now(p);
    if p.movement_raw == Some(raw) {
        return None;
    }
    p.movement_raw = Some(raw);
    Some(sent_now(p))
}

fn sent_now(p: &Player) -> SentPosition {
    let yaw = angle_byte(p.yaw);
    SentPosition {
        pos: quantize(p.pos),
        yaw,
        pitch: angle_byte(p.pitch),
        head: yaw,
        on_ground: p.on_ground,
    }
}

/// Packets that show `target` to a viewer of version `v`. They use the position last sent to the
/// other viewers, so the relative moves that follow apply to every viewer alike.
fn spawn_packets(target: &Player, v: ProtocolVersion) -> Option<(SpawnEntity, SetEntityData, RotateHead)> {
    let ty = morecore_data::remap::entity_type(v, canonical_player_type()?)?;
    let s = target.sent;
    let spawn = SpawnEntity {
        entity_id: target.entity_id,
        uuid: target.profile.uuid,
        entity_type: i32::from(ty),
        kind: SpawnKind::Player,
        pos: unquantize(s.pos),
        pitch: angle_degrees(s.pitch),
        yaw: angle_degrees(s.yaw),
        head_yaw: angle_degrees(s.head),
        data: 0,
        velocity: [0.0; 3],
    };
    let meta = SetEntityData {
        entity_id: target.entity_id,
        entries: target.metadata(v),
    };
    let head = RotateHead {
        entity_id: target.entity_id,
        head_yaw: angle_degrees(s.head),
    };
    Some((spawn, meta, head))
}

/// SpawnEntity carries no ground flag. Seed it without changing the new
/// viewer's relative-movement base, using the same snapshot as the spawn.
fn spawn_ground_baseline(target: &Player) -> Option<MoveEntity> {
    target.sent.on_ground.then_some(MoveEntity {
        entity_id: target.entity_id,
        delta: None,
        rotation: None,
        on_ground: true,
    })
}

type VisibilityChange = (usize, usize, bool);

struct ChunkPlayers {
    first: usize,
    rest: Vec<usize>,
}

impl ChunkPlayers {
    fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(self.first).chain(self.rest.iter().copied())
    }
}

struct OccupiedChunks {
    by_position: FxHashMap<ChunkPos, ChunkPlayers>,
    largest: usize,
    live_players: usize,
    spans_more_than_two_chunks: bool,
}

impl OccupiedChunks {
    fn new(players: &[Player]) -> Self {
        use std::collections::hash_map::Entry;

        let mut by_position = FxHashMap::<ChunkPos, ChunkPlayers>::default();
        let mut largest = 0;
        let mut live_players = 0;
        let (mut min_x, mut max_x, mut min_z, mut max_z) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for (i, player) in players.iter().enumerate().filter(|(_, p)| !p.removed) {
            let pos = player.chunk();
            let bucket_size = match by_position.entry(pos) {
                Entry::Vacant(entry) => {
                    min_x = min_x.min(pos.x);
                    max_x = max_x.max(pos.x);
                    min_z = min_z.min(pos.z);
                    max_z = max_z.max(pos.z);
                    entry.insert(ChunkPlayers {
                        first: i,
                        rest: Vec::new(),
                    });
                    1
                }
                Entry::Occupied(mut entry) => {
                    let bucket = entry.get_mut();
                    bucket.rest.push(i);
                    1 + bucket.rest.len()
                }
            };
            live_players += 1;
            largest = largest.max(bucket_size);
        }
        Self {
            by_position,
            largest,
            live_players,
            spans_more_than_two_chunks: live_players != 0
                && (min_x.abs_diff(max_x) > 2 || min_z.abs_diff(max_z) > 2),
        }
    }

    fn is_sparse(&self, players: usize) -> bool {
        // When removal dominates, skip scanning all removed pairs even in a tight crowd.
        // The indexed pass still revisits previously visible edges for cleanup.
        if self.live_players <= players / 2 {
            return true;
        }
        // A shared spawn chunk, or a tight crowd straddling a chunk boundary, is
        // unlikely to benefit from visiting both occupied chunks and prior viewers.
        if self.largest > self.live_players / 2 {
            return false;
        }
        self.spans_more_than_two_chunks
    }

    fn candidates(&self, viewer: &Player, r: i32, mut visit: impl FnMut(usize)) {
        let center = viewer.chunk();
        let in_range =
            |pos: ChunkPos| center.x.abs_diff(pos.x) <= r as u32 && center.z.abs_diff(pos.z) <= r as u32;
        let mut visit_chunk = |pos: ChunkPos| {
            if let Some(targets) = self.by_position.get(&pos) {
                targets.indices().for_each(&mut visit);
            }
        };
        let square = ((2 * r + 1) * (2 * r + 1)) as usize;
        let sent = &viewer.view.sent;
        // At most a square of plausible chunks. Iterate whichever existing set or square
        // is smallest, and let the exact block-distance check reject the corners.
        if sent.len() <= square && sent.len() <= self.by_position.len() {
            for &pos in sent.iter().filter(|&&pos| in_range(pos)) {
                visit_chunk(pos);
            }
        } else if self.by_position.len() <= square {
            for (&pos, targets) in &self.by_position {
                if in_range(pos) && sent.contains(&pos) {
                    targets.indices().for_each(&mut visit);
                }
            }
        } else {
            for x in center.x.saturating_sub(r)..=center.x.saturating_add(r) {
                for z in center.z.saturating_sub(r)..=center.z.saturating_add(r) {
                    let pos = ChunkPos::new(x, z);
                    if sent.contains(&pos) {
                        visit_chunk(pos);
                    }
                }
            }
        }
    }

    fn changes(&self, g: &Region) -> Vec<VisibilityChange> {
        let mut changes = Vec::new();
        // Viewers with no delivered chunks cannot add any edges; stale ones are
        // still retired by append_stale_visibility after the addition pass.
        for (v, viewer) in g
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.removed && !p.view.sent.is_empty())
        {
            let r = range_chunks(viewer);
            let block_radius = f64::from(r * 16);
            let radius_squared = block_radius * block_radius;
            self.candidates(viewer, r, |t| {
                // Candidates are live targets in already sent chunks. Removals still
                // use should_see below, since old edges need not be candidates.
                let target = &g.players[t];
                if viewer.id != target.id
                    && !target.viewers.contains(&viewer.id)
                    && within_visibility_radius(viewer, target, radius_squared)
                {
                    changes.push((v, t, true));
                }
            });
        }
        append_stale_visibility(g, &mut changes);
        changes
    }
}

fn append_stale_visibility(g: &Region, changes: &mut Vec<VisibilityChange>) {
    // Previously visible targets can leave any candidate set (teleport, removed player,
    // forgotten chunk). Resolve their old viewers even if they are now far apart.
    for (t, target) in g.players.iter().enumerate() {
        for &viewer in &target.viewers {
            if let Some(v) = g.player_index(viewer) {
                if v != t && !should_see(&g.players[v], target) {
                    changes.push((v, t, false));
                }
            }
        }
    }
    // Keep the exact old full pass's viewer/target ordering on the wire.
    changes.sort_unstable_by_key(|&(v, t, _)| (v, t));
}

fn dense_visibility_changes(g: &Region) -> Vec<VisibilityChange> {
    let mut changes = Vec::new();
    for (v, viewer) in g.players.iter().enumerate() {
        let can_see = !viewer.removed && !viewer.view.sent.is_empty();
        let r = f64::from(range_chunks(viewer) * 16);
        let radius_squared = r * r;
        for (t, target) in g.players.iter().enumerate().filter(|(t, _)| *t != v) {
            // Even a viewer that cannot add an edge may have old edges to remove.
            let show = can_see
                && eligible_visible_target(viewer, target)
                && within_visibility_radius(viewer, target, radius_squared);
            if show != target.viewers.contains(&viewer.id) {
                changes.push((v, t, show));
            }
        }
    }
    changes
}

fn few_viewer_visibility_changes(g: &Region, mut visit: impl FnMut()) -> Vec<VisibilityChange> {
    let mut changes = Vec::new();
    for (v, viewer) in g.players.iter().enumerate() {
        if viewer.removed || viewer.view.sent.is_empty() {
            continue;
        }
        let r = f64::from(range_chunks(viewer) * 16);
        let radius_squared = r * r;
        for (t, target) in g.players.iter().enumerate().filter(|(t, _)| *t != v) {
            visit();
            if eligible_visible_target(viewer, target)
                && within_visibility_radius(viewer, target, radius_squared)
                && !target.viewers.contains(&viewer.id)
            {
                changes.push((v, t, true));
            }
        }
    }
    append_stale_visibility(g, &mut changes);
    changes
}

fn incremental_visibility_changes(g: &Region) -> Vec<VisibilityChange> {
    let mut changes = Vec::new();
    let mut record = |v, t, viewer: &Player, target: &Player, show| {
        if show != target.viewers.contains(&viewer.id) {
            changes.push((v, t, show));
        }
    };
    // A stationary pair's distance and sent chunks did not change.
    for (v, viewer) in g.players.iter().enumerate().filter(|(_, p)| p.visibility_moved) {
        let can_see = !viewer.removed && !viewer.view.sent.is_empty();
        let r = f64::from(range_chunks(viewer) * 16);
        let radius_squared = r * r;
        for (t, target) in g.players.iter().enumerate().filter(|(t, _)| *t != v) {
            let show = can_see
                && eligible_visible_target(viewer, target)
                && within_visibility_radius(viewer, target, radius_squared);
            record(v, t, viewer, target, show);
            if !target.visibility_moved {
                record(t, v, target, viewer, should_see(target, viewer));
            }
        }
    }
    changes
}

fn full_visibility_changes(g: &Region) -> Vec<VisibilityChange> {
    // Joins, chunk delivery, teleports and topology changes may affect any pair.
    // For small or crowded fixtures, the simple scan avoids hashing every nearby pair twice.
    let n = g.players.len();
    if n < 32 {
        return dense_visibility_changes(g);
    }
    if g.players.iter().all(|p| p.removed || p.view.sent.is_empty()) {
        // With no delivered chunks for live viewers, there can only be stale
        // edges. Don't allocate an occupied-chunk index or scan every pair.
        let mut changes = Vec::new();
        append_stale_visibility(g, &mut changes);
        return changes;
    }
    let chunks = OccupiedChunks::new(&g.players);
    if chunks.is_sparse(n) {
        chunks.changes(g)
    } else if g
        .players
        .iter()
        .filter(|player| !player.removed && !player.view.sent.is_empty())
        .nth(n / 4)
        .is_none()
    {
        // The live targets may occupy one crowded chunk, but only viewers
        // with delivered terrain can create edges. Retire old edges directly.
        few_viewer_visibility_changes(g, || {})
    } else {
        dense_visibility_changes(g)
    }
}

fn update_visibility(g: &mut Region, full: bool) {
    let changes = if full {
        full_visibility_changes(g)
    } else {
        incremental_visibility_changes(g)
    };
    for p in &mut g.players {
        p.visibility_moved = false;
    }
    if changes.is_empty() {
        return;
    }
    // Only actual first-viewer additions need a baseline for unseen players.
    // A target that loses its last old viewer during this same ordered pass
    // must keep its old baseline for any later addition and ordinary deltas.
    let mut vacated = FxHashSet::default();
    for (v, t, show) in changes {
        let viewer_id: PlayerId = g.players[v].id;
        if show {
            let version = g.players[v].version;
            let target = &mut g.players[t];
            if target.viewers.is_empty() && !vacated.contains(&t) {
                target.sent = sent_now(target);
                target.movement_raw = Some(raw_movement_now(target));
                target.equipment_sent = target.equipment();
            }
            let Some((spawn, meta, head)) = spawn_packets(target, version) else {
                continue;
            };
            let ground = spawn_ground_baseline(target);
            let equipment = full_equipment(&g.players[t]);
            let conn = &mut g.players[v].conn;
            conn.send(&spawn);
            if let Some(packet) = ground {
                conn.send(&packet);
            }
            conn.send(&meta);
            conn.send(&head);
            if let Some(e) = equipment {
                conn.send(&e);
            }
            g.players[t].viewers.insert(viewer_id);
        } else {
            let id = g.players[t].entity_id;
            g.players[v].conn.send(&RemoveEntities { ids: vec![id] });
            g.players[t].viewers.remove(&viewer_id);
            if g.players[t].viewers.is_empty() {
                vacated.insert(t);
            }
        }
    }
}

fn viewer_indices(g: &Region, t: usize) -> Vec<usize> {
    let mut indices = Vec::new();
    refill_viewer_indices(g, t, &mut indices);
    indices
}

fn refill_viewer_indices(g: &Region, t: usize, indices: &mut Vec<usize>) {
    indices.clear();
    indices.extend(g.players[t].viewers.iter().filter_map(|id| g.player_index(*id)));
}

pub(super) fn broadcast_hurt(region: &mut Region, ctx: &Shared<'_>, victim: usize, yaw: f32) {
    use morecore_protocol::packets::play::{EntityEvent, HurtAnimation};

    let entity_id = region.players[victim].entity_id;
    let hit = HurtAnimation { entity_id, yaw };
    let legacy_hit = EntityEvent { entity_id, event: 2 };
    let mut modern = Frames::new(&hit, ctx.encoder);
    let mut legacy = Frames::new(&legacy_hit, ctx.encoder);
    let mut viewers = viewer_indices(region, victim);
    viewers.push(victim);
    for viewer in viewers {
        let p = &mut region.players[viewer];
        if p.removed {
            continue;
        }
        let frame = if p.version == ProtocolVersion::V1_16_5 {
            legacy.get(p.version)
        } else {
            modern.get(p.version)
        };
        if let Some(frame) = frame {
            p.conn.send_frame(frame);
        }
    }
}

pub(super) fn broadcast_environmental_hurt(
    region: &mut Region,
    ctx: &Shared<'_>,
    victim: usize,
    source: &'static str,
) {
    use morecore_protocol::packets::play::{EntityEvent, EnvironmentalDamageEvent};

    let entity_id = region.players[victim].entity_id;
    let event = EnvironmentalDamageEvent { entity_id, source };
    let legacy_event = EntityEvent { entity_id, event: 2 };
    let mut modern = Frames::new(&event, ctx.encoder);
    let mut legacy = Frames::new(&legacy_event, ctx.encoder);
    let mut viewers = viewer_indices(region, victim);
    viewers.push(victim);
    for viewer in viewers {
        let player = &mut region.players[viewer];
        if player.removed || player.conn.is_closed() {
            continue;
        }
        let frame = if player.version == ProtocolVersion::V1_16_5 {
            legacy.get(player.version)
        } else {
            modern.get(player.version)
        };
        if let Some(frame) = frame {
            player.conn.send_frame(frame);
        }
    }
}

/// The local actor already receives the finish-use entity event. This sound
/// reaches only nearby observers who track the actor, after the commit.
pub(super) fn broadcast_food_completion(
    region: &mut Region,
    ctx: &Shared<'_>,
    actor: usize,
    drank_honey: bool,
) {
    use morecore_protocol::packets::play::{CommandSound, SoundCategory};

    let p = &region.players[actor];
    let pos = p.pos;
    let chunk = p.chunk();
    let sound = morecore_types::Identifier::parse(if drank_honey {
        "minecraft:item.honey_bottle.drink"
    } else {
        "minecraft:entity.generic.eat"
    })
    .expect("static food sound identifier");
    let event = CommandSound {
        category: SoundCategory::Player,
        sound: &sound,
        pos,
        volume: 1.0,
        pitch: 1.0,
        seed: (ctx.tick.rotate_left(21) ^ p.id.rotate_left(9)) as i64,
    };
    let mut frames = Frames::new(&event, ctx.encoder);
    for viewer in viewer_indices(region, actor) {
        let p = &mut region.players[viewer];
        if viewer == actor || p.removed || p.conn.is_closed() || !p.view.sent.contains(&chunk) {
            continue;
        }
        let distance_squared: f64 = p.pos.into_iter().zip(pos).map(|(a, b)| (a - b).powi(2)).sum();
        if distance_squared < 16.0 * 16.0 {
            if let Some(frame) = frames.get(p.version) {
                p.conn.send_frame(frame);
            }
        }
    }
}

fn send_to_viewers<P: morecore_protocol::packets::Clientbound>(
    g: &mut Region,
    ctx: &Shared<'_>,
    viewers: &[usize],
    packet: &P,
) {
    let mut frames = Frames::new(packet, ctx.encoder);
    for &vi in viewers {
        let p = &mut g.players[vi];
        if let Some(f) = frames.get(p.version) {
            p.conn.send_frame(f);
        }
    }
}

fn broadcast_movement(g: &mut Region, ctx: &Shared<'_>) {
    let mut viewers = Vec::new();
    for t in 0..g.players.len() {
        let p = &mut g.players[t];
        let Some(next) = tracked_movement_sample(p) else {
            continue;
        };
        let q = next.pos;
        let (yaw, pitch) = (next.yaw, next.pitch);
        let moved = q != p.sent.pos;
        let rotated = (yaw, pitch) != (p.sent.yaw, p.sent.pitch);
        let ground = next.on_ground != p.sent.on_ground;
        let head = yaw != p.sent.head;
        if !moved && !rotated && !ground && !head {
            continue;
        }
        let delta = [q[0] - p.sent.pos[0], q[1] - p.sent.pos[1], q[2] - p.sent.pos[2]];
        let small = delta.iter().all(|d| (-32768..=32767).contains(d));
        let entity_id = p.entity_id;
        let on_ground = p.on_ground;
        let (yaw_deg, pitch_deg) = (angle_degrees(yaw), angle_degrees(pitch));
        refill_viewer_indices(g, t, &mut viewers);
        if moved || rotated || ground {
            if small {
                let packet = MoveEntity {
                    entity_id,
                    delta: moved.then(|| delta.map(|d| d as i16)),
                    rotation: rotated.then_some((yaw_deg, pitch_deg)),
                    on_ground,
                };
                send_to_viewers(g, ctx, &viewers, &packet);
            } else {
                // The quantized position, so every client's base for later relative moves is exact.
                let pos = unquantize(q);
                let packet = TeleportEntity {
                    entity_id,
                    pos,
                    velocity: [0.0; 3],
                    yaw: yaw_deg,
                    pitch: pitch_deg,
                    on_ground,
                };
                send_to_viewers(g, ctx, &viewers, &packet);
            }
        }
        if head {
            send_to_viewers(
                g,
                ctx,
                &viewers,
                &RotateHead {
                    entity_id,
                    head_yaw: yaw_deg,
                },
            );
        }
        g.players[t].sent = next;
    }
}

fn broadcast_metadata(g: &mut Region, ctx: &Shared<'_>) {
    let mut viewers = Vec::new();
    for t in 0..g.players.len() {
        if !g.players[t].metadata_dirty {
            continue;
        }
        g.players[t].metadata_dirty = false;
        // The player gets its own metadata too: the client draws its skin layers from it.
        refill_viewer_indices(g, t, &mut viewers);
        viewers.push(t);
        // Entries differ between versions (indices), so build per version.
        let mut cache: [Option<std::sync::Arc<[u8]>>; ProtocolVersion::COUNT] = Default::default();
        for &vi in &viewers {
            let v = g.players[vi].version;
            if cache[v.index()].is_none() {
                let target = &g.players[t];
                let packet = SetEntityData {
                    entity_id: target.entity_id,
                    entries: target.metadata(v),
                };
                if let Ok(body) = morecore_protocol::packets::encode(&packet, v) {
                    cache[v.index()] = Some(std::sync::Arc::from(ctx.encoder.frame_to_vec(&body)));
                }
            }
            if let Some(f) = &cache[v.index()] {
                g.players[vi].conn.send_frame(f);
            }
        }
    }
}

/// Everything the target holds and wears (as viewers know it), for a new viewer.
fn full_equipment(target: &Player) -> Option<SetEquipment> {
    let items: Vec<_> = EquipmentSlot::ALL
        .into_iter()
        .zip(target.equipment_sent)
        .filter(|(_, item)| item.is_some())
        .collect();
    (!items.is_empty()).then_some(SetEquipment {
        entity_id: target.entity_id,
        items,
    })
}

type EquipmentSnapshot = [Option<ItemStack>; 6];

fn tracked_equipment_change(p: &mut Player) -> Option<(EquipmentSnapshot, EquipmentSnapshot)> {
    // When the next viewer starts tracking, update_visibility seeds a fresh
    // full snapshot before spawning; nobody uses an unseen player's old values.
    if p.viewers.is_empty() {
        return None;
    }
    let before = p.equipment_sent;
    let now = p.equipment();
    if now == before {
        return None;
    }
    p.equipment_sent = now;
    Some((before, now))
}

/// Held and worn items that changed since the last tick, to every viewer.
fn broadcast_equipment(g: &mut Region, ctx: &Shared<'_>) {
    let mut viewers = Vec::new();
    for t in 0..g.players.len() {
        let Some((before, now)) = tracked_equipment_change(&mut g.players[t]) else {
            continue;
        };
        let items = EquipmentSlot::ALL
            .into_iter()
            .zip(now)
            .zip(before)
            .filter(|((_, new), old)| new != old)
            .map(|(entry, _)| entry)
            .collect();
        let packet = SetEquipment {
            entity_id: g.players[t].entity_id,
            items,
        };
        refill_viewer_indices(g, t, &mut viewers);
        send_to_viewers(g, ctx, &viewers, &packet);
    }
}

fn broadcast_animations(g: &mut Region, ctx: &Shared<'_>) {
    let mut viewers = Vec::new();
    for t in 0..g.players.len() {
        if g.players[t].swings.is_empty() {
            continue;
        }
        let swings = std::mem::take(&mut g.players[t].swings);
        if g.players[t].viewers.is_empty() {
            continue;
        }
        let entity_id = g.players[t].entity_id;
        refill_viewer_indices(g, t, &mut viewers);
        for offhand in swings.into_hands() {
            let animation = if offhand { 3 } else { 0 };
            send_to_viewers(g, ctx, &viewers, &EntityAnimation { entity_id, animation });
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    use crate::{
        game::{inventory::Inventory, region::claim_of, view::ChunkView},
        net::outbound::{ConnState, PlayerConn},
        profile::GameProfile,
    };
    use morecore_protocol::packets::ClientInformation;
    use std::{collections::VecDeque, net::Ipv4Addr, sync::Arc, time::Instant};
    use tokio::sync::mpsc;

    pub(in crate::game) fn player(id: PlayerId, pos: [f64; 3], radius: i32) -> Player {
        let (tx, _) = mpsc::unbounded_channel();
        let version = ProtocolVersion::CANONICAL;
        let center = ChunkPos::from_block_coords(pos[0], pos[2]);
        Player {
            id,
            entity_id: id as i32,
            profile: GameProfile::offline(&format!("viewer_{id}")),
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
            view: ChunkView::new(center, radius),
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
            claim: claim_of(center, radius),
            inbox: VecDeque::new(),
            removed: false,
        }
    }

    #[test]
    fn falling_drop_freezes_in_placeholder_instead_of_falling_into_void() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            Shared,
            region::Region,
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_types::BlockPos;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &CoreFile::default()).unwrap();
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let ctx = Shared {
            config: &config,
            world: &world,
            tick: 2,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let cell = BlockPos::new(-1, 200, -1);
        let chunk = cell.chunk();
        let start = [-0.5, 200.5, -0.5];
        let stack = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 3);
        for terrain in ["missing", "placeholder", "real"] {
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(chunk));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            assert!(region.may_use(chunk));
            match terrain {
                "placeholder" => {
                    assert!(region.chunks.insert_placeholder(chunk, 0, &world));
                    assert!(region.chunks.block(cell).unwrap().is_air());
                }
                "real" => {
                    assert!(region.chunks.load(chunk, 0, &world));
                    assert!(region.chunks.loaded_terrain_block(cell).unwrap().is_air());
                }
                _ => {}
            }
            let mut item = GroundItem::new(1, 1, start, stack, 0, world.min_y(), world.max_y()).unwrap();
            item.enable_fall();
            region.ground_items.push(item);

            super::tick_ground_items(region, &ctx);

            assert_eq!(region.chunks.is_loaded(chunk), terrain != "missing");
            assert_eq!(region.ground_items.len(), 1);
            let item = &region.ground_items[0];
            assert_eq!(item.stack(), Some(stack));
            assert_eq!(
                item.fall_snapshot(),
                (
                    [
                        start[0],
                        if terrain == "real" {
                            start[1] - 0.04
                        } else {
                            start[1]
                        },
                        start[2]
                    ],
                    false
                ),
                "{terrain}",
            );
        }
    }

    #[test]
    fn falling_drops_classify_only_dry_closed_lower_trapdoor() {
        for (properties, expected) in [
            (
                "half=bottom,open=false,waterlogged=false",
                FallCell::ClosedLowerTrapdoor,
            ),
            ("half=top,open=false,waterlogged=false", FallCell::Unknown),
            ("half=bottom,open=true,waterlogged=false", FallCell::Unknown),
            ("half=bottom,open=false,waterlogged=true", FallCell::Fluid),
        ] {
            for block in ["oak_trapdoor", "iron_trapdoor"] {
                let state = morecore_data::BlockState::parse(&format!("{block}[{properties}]")).unwrap();
                assert_eq!(ground_item_fall_cell(state), expected);
            }
        }
    }

    #[test]
    fn falling_drops_use_snow_collision_not_visual_height() {
        for layers in 1..=8 {
            let state = morecore_data::BlockState::parse(&format!("snow[layers={layers}]")).unwrap();
            let expected = if layers == 1 {
                FallCell::Air
            } else {
                FallCell::SnowLayerHeight(layers - 1)
            };
            assert_eq!(ground_item_fall_cell(state), expected);
        }
        let block = morecore_data::BlockState::parse("snow_block").unwrap();
        assert_eq!(ground_item_fall_cell(block), FallCell::FullSolid);
    }

    #[test]
    fn native_nether_fixture_accepts_owned_creative_break_and_publishes_block_change() {
        use crate::{
            config::{ServerConfig, core::CoreFile, properties::Properties},
            game::{
                Shared,
                region::Region,
                regions::{Regionizer, SectionPos},
                world::WorldInfo,
                world_disk::StoredChunk,
            },
            net::outbound::Outbound,
            offline_nether_batch::stage_selected_nether_stages_preview,
        };
        use morecore_data::BlockState;
        use morecore_protocol::{
            frame::FrameEncoder,
            packets::{
                encode,
                play::{BlockUpdate, PlayerActionKind},
            },
        };
        use morecore_types::{BlockPos, Dimension, Direction};
        use morecore_world::FlatSettings;
        use std::path::Path;

        // Only this test installs a generated diagnostic snapshot in a private
        // region. No saved world or runtime generator is opened or changed.
        let center = ChunkPos::new(-1, -16);
        let fixture = stage_selected_nether_stages_preview(0, center, 2).unwrap().center;
        let floor = BlockPos::new(-12, 38, -245);
        let target = floor.relative(Direction::East);
        let feet = floor.relative(Direction::Up);
        let magma = BlockState::default_of("magma_block").unwrap();
        let at = |pos: BlockPos| fixture.block(pos.x, pos.y, pos.z);
        assert_eq!(floor.chunk(), center);
        assert_eq!(at(floor).block().name, "blackstone");
        assert!(at(feet).is_air() && at(feet.relative(Direction::Up)).is_air());
        assert_eq!(at(target), magma);

        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &CoreFile::default()).unwrap();
        assert!(!config.persistent_world && !config.pregen_only);
        let world = WorldInfo::flat(Dimension::Nether, FlatSettings::default());
        let ctx = Shared {
            config: &config,
            world: &world,
            tick: 2,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        for version in ProtocolVersion::ALL {
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(center));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            assert!(region.chunks.insert_stored(StoredChunk::new(fixture.clone()), 1));
            let original = region.chunks.light_snapshot(center).unwrap();
            drop(region.chunks.take_light_changes());
            assert!(region.may_use(center));

            let mut actor = player(
                1,
                [
                    f64::from(feet.x) + 0.5,
                    f64::from(feet.y),
                    f64::from(feet.z) + 0.5,
                ],
                2,
            );
            let (tx, mut rx) = mpsc::unbounded_channel();
            actor.conn = PlayerConn::new(tx, Arc::new(ConnState::new()), version, 1 << 20);
            actor.version = version;
            actor.view.sent.insert(center);
            region.chunks.add_viewer(center);
            actor.game_mode = GameMode::Adventure;
            region.players.push(actor);

            let start = PlayerActionKind::StartDestroyBlock;
            region.handle_player_action(&ctx, 0, start, target, Direction::Up, 3);
            assert_eq!(region.chunks.loaded_terrain_block(target), Some(magma));
            while let Ok(message) = rx.try_recv() {
                assert!(
                    !matches!(message, Outbound::Frame(_)),
                    "rejection cannot publish an edit"
                );
            }

            region.players[0].game_mode = GameMode::Creative;
            region.handle_player_action(&ctx, 0, start, target, Direction::Up, 4);
            assert!(region.chunks.loaded_terrain_block(target).unwrap().is_air());
            assert_eq!(region.chunks.loaded_terrain_block(floor), Some(at(floor)));
            assert_eq!(original.block(target.x, target.y, target.z), magma);
            assert!(
                region
                    .chunks
                    .take_light_changes()
                    .any(|(p, adjacent)| p == center && adjacent)
            );

            let mut expected = Vec::new();
            let update = BlockUpdate {
                pos: target,
                state: BlockState::AIR.0,
            };
            ctx.encoder
                .frame(&encode(&update, version).unwrap(), &mut expected);
            let mut updates = 0;
            while let Ok(message) = rx.try_recv() {
                if let Outbound::Frame(frame) = message {
                    assert_eq!(&*frame, expected.as_slice());
                    updates += 1;
                }
            }
            assert_eq!(updates, 1, "{version}");
        }
    }

    #[test]
    fn falling_items_classify_exact_dry_slab_heights_but_not_contained_water() {
        use morecore_data::BlockState;
        for slab in [
            "stone_slab",
            "oak_slab",
            "cobblestone_slab",
            "waxed_cut_copper_slab",
        ] {
            for (kind, expected) in [
                ("bottom", FallCell::LowerSlab),
                ("top", FallCell::FullSolid),
                ("double", FallCell::FullSolid),
            ] {
                let dry = BlockState::parse(&format!("{slab}[type={kind},waterlogged=false]")).unwrap();
                assert_eq!(super::ground_item_fall_cell(dry), expected);
                if kind != "double" {
                    assert_eq!(
                        super::ground_item_fall_cell(dry.with("waterlogged", "true").unwrap()),
                        FallCell::Fluid
                    );
                }
            }
        }
        assert_eq!(
            super::ground_item_fall_cell(BlockState(u16::MAX)),
            FallCell::Unknown
        );
    }

    #[test]
    fn falling_items_classify_all_eight_valid_farmland_moistures() {
        use morecore_data::BlockState;

        for moisture in 0..=7 {
            let state = BlockState::parse(&format!("farmland[moisture={moisture}]")).unwrap();
            assert_eq!(super::ground_item_fall_cell(state), FallCell::FifteenSixteenths);
        }
        assert_eq!(
            super::ground_item_fall_cell(BlockState::parse("dirt").unwrap()),
            FallCell::FullSolid
        );
    }

    #[test]
    fn falling_items_classify_dirt_path_as_fifteen_sixteenths() {
        use morecore_data::BlockState;

        for (name, expected) in [
            ("dirt_path", FallCell::FifteenSixteenths),
            ("grass_block", FallCell::FullSolid),
            ("dirt", FallCell::FullSolid),
        ] {
            assert_eq!(
                super::ground_item_fall_cell(BlockState::parse(name).unwrap()),
                expected
            );
        }
    }

    #[test]
    fn falling_items_land_on_dry_extinguished_campfires_at_exact_height() {
        use morecore_data::BlockState;
        use morecore_protocol::packets::play::ItemStack;

        for name in ["campfire", "soul_campfire"] {
            let state = |lit, wet| {
                BlockState::parse(&format!(
                    "{name}[facing=east,lit={lit},signal_fire=true,waterlogged={wet}]"
                ))
                .unwrap()
            };
            let dry = state(false, false);
            assert_eq!(
                super::ground_item_fall_cell(state(true, false)),
                FallCell::Unknown
            );
            assert_eq!(super::ground_item_fall_cell(state(false, true)), FallCell::Fluid);
            let stack = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1);
            let mut item = GroundItem::new(1, 1, [0.5, 6.125, 0.5], stack, 0, -64, 319).unwrap();
            item.enable_fall();
            let probe = |p: morecore_types::BlockPos| match p.y {
                4 => super::ground_item_fall_cell(dry),
                3 => FallCell::FullSolid,
                _ => FallCell::Air,
            };
            for _ in 0..20 {
                if item.step_fall(probe) == FallStep::Rested {
                    break;
                }
            }
            assert_eq!(item.fall_snapshot(), ([0.5, 4.5625, 0.5], true));
            assert_eq!(item.step_fall(probe), FallStep::Rested);
            assert_eq!(item.step_fall(|_| FallCell::Air), FallStep::Moved);
            assert_eq!(item.stack(), Some(stack));
        }
    }

    #[test]
    fn falling_items_classify_both_bed_halves_and_reject_non_bed_partial_blocks() {
        use morecore_data::BlockState;

        for color in ["red", "white", "black"] {
            for part in ["head", "foot"] {
                for facing in ["north", "south", "east", "west"] {
                    for occupied in [false, true] {
                        let state = BlockState::parse(&format!(
                            "{color}_bed[facing={facing},occupied={occupied},part={part}]"
                        ))
                        .unwrap();
                        assert_eq!(super::ground_item_fall_cell(state), FallCell::Bed);
                    }
                }
            }
        }
        let fence = BlockState::default_of("oak_fence");
        assert_eq!(super::ground_item_fall_cell(fence.unwrap()), FallCell::Unknown);
    }

    #[test]
    fn falling_items_classify_only_wool_carpets_as_sixteenth_block_surfaces() {
        use morecore_data::BlockState;

        for name in ["white_carpet", "red_carpet", "black_carpet"] {
            assert_eq!(
                super::ground_item_fall_cell(BlockState::parse(name).unwrap()),
                FallCell::WoolCarpet
            );
        }
        for name in ["moss_carpet", "pale_moss_carpet"] {
            assert_eq!(
                super::ground_item_fall_cell(BlockState::parse(name).unwrap()),
                FallCell::Unknown
            );
        }
    }

    #[test]
    fn inline_swing_budget_preserves_order_cap_and_clears_between_ticks() {
        let mut p = player(1, [0.0, 64.0, 0.0], 2);
        for offhand in [true, false, false, true, false, true] {
            p.swings.push(offhand);
        }
        let mut drained = std::mem::take(&mut p.swings).into_hands();
        for expected in [true, false, false, true] {
            assert_eq!(drained.next(), Some(expected));
        }
        assert_eq!(drained.next(), None);
        assert!(p.swings.is_empty());

        p.swings.push(true);
        p.swings.clear();
        p.swings.push(false);
        let mut drained = std::mem::take(&mut p.swings).into_hands();
        assert_eq!(drained.next(), Some(false));
        assert_eq!(drained.next(), None);
        assert!(p.swings.is_empty());
    }

    #[test]
    fn tracked_raw_movement_memo_reuses_only_exact_inputs_until_a_rebase() {
        let mut p = player(17, [0.5, 65.0, 0.5], 2);
        assert!(tracked_movement_sample(&mut p).is_none());
        assert!(p.movement_raw.is_none());
        p.viewers.insert(23);
        let first = tracked_movement_sample(&mut p).unwrap();
        p.sent = first;
        for _ in 0..100 {
            assert!(tracked_movement_sample(&mut p).is_none());
        }
        p.pos[0] = 0.50001;
        p.yaw = 0.1;
        let sub_wire = tracked_movement_sample(&mut p).unwrap();
        assert_eq!(sub_wire.pos, first.pos);
        assert_eq!(sub_wire.yaw, first.yaw);
        assert!(tracked_movement_sample(&mut p).is_none());

        p.on_ground = false;
        let airborne = tracked_movement_sample(&mut p).unwrap();
        assert_eq!(airborne.pos, first.pos);
        assert!(!airborne.on_ground);
        p.pos[0] = 0.5003;
        p.yaw = 1.5;
        let moved = tracked_movement_sample(&mut p).unwrap();
        assert_ne!(moved.pos, first.pos);
        assert_ne!(moved.yaw, first.yaw);
        assert!(tracked_movement_sample(&mut p).is_none());

        p.sent = Default::default();
        p.movement_raw = None;
        let resent = tracked_movement_sample(&mut p).unwrap();
        assert_eq!(resent.pos, moved.pos);
        assert_eq!(resent.yaw, moved.yaw);
    }

    #[test]
    fn new_viewer_ground_flag_uses_the_spawn_snapshot_without_a_position_delta() {
        let mut target = player(31, [3.5, 65.0, 0.5], 2);
        // Existing viewers still know the preceding airborne state.
        target.sent.on_ground = false;
        target.on_ground = true;
        assert!(super::spawn_ground_baseline(&target).is_none());
        target.sent = super::sent_now(&target);
        let packet = super::spawn_ground_baseline(&target).unwrap();
        assert_eq!(packet.entity_id, target.entity_id);
        assert!(packet.on_ground);
        assert!(packet.delta.is_none());
        assert!(packet.rotation.is_none());
    }

    #[test]
    fn refresh_seeds_only_actual_first_view_and_preserves_a_same_pass_viewer_swap() {
        let mut r = Region::default();
        let apple = ItemStack::new(morecore_data::item_by_name("apple").unwrap(), 1);
        let old = player(17, [0.5, 65.0, 0.5], 2);
        let mut next = player(23, [2.5, 65.0, 0.5], 2);
        let mut target = player(31, [3.5, 65.0, 0.5], 2);
        target.viewers.insert(old.id);
        target.sent.pos = quantize([1.5, 65.0, 0.5]);
        target.equipment_sent[EquipmentSlot::OffHand as usize] = Some(apple);
        assert!(target.inventory.insert_plain(apple).is_none());
        next.view.sent.insert(target.chunk());
        let target_pos = target.sent.pos;
        let target_equip = target.equipment_sent;
        let mut isolated = player(41, [256.5, 65.0, 0.5], 2);
        isolated.sent.pos = quantize([240.5, 65.0, 0.5]);
        let isolated_pos = isolated.sent.pos;
        assert!(isolated.inventory.insert_plain(apple).is_none());
        r.add_player(old);
        r.add_player(next);
        r.add_player(target);
        r.add_player(isolated);

        let ordered = dense_visibility_changes(&r);
        let leave = ordered.iter().position(|&entry| entry == (0, 2, false)).unwrap();
        let enter = ordered.iter().position(|&entry| entry == (1, 2, true)).unwrap();
        assert!(leave < enter);
        update_visibility(&mut r, true);
        assert_eq!(r.players[2].viewers.len(), 1);
        assert!(r.players[2].viewers.contains(&23));
        assert_eq!(r.players[2].sent.pos, target_pos);
        assert_eq!(r.players[2].equipment_sent, target_equip);
        assert!(r.players[3].viewers.is_empty());
        assert_eq!(r.players[3].sent.pos, isolated_pos);
        assert_eq!(r.players[3].equipment_sent, [None; 6]);

        r.players[3].pos = [4.5, 65.0, 0.5];
        update_visibility(&mut r, true);
        assert!(r.players[3].viewers.contains(&23));
        assert_eq!(r.players[3].sent.pos, sent_now(&r.players[3]).pos);
        assert_eq!(
            full_equipment(&r.players[3]).unwrap().items,
            [(EquipmentSlot::MainHand, Some(apple))]
        );
    }

    #[test]
    fn unseen_equipment_does_not_update_wire_baseline_until_tracking_begins() {
        let mut r = Region::default();
        let apple = ItemStack::new(morecore_data::item_by_name("apple").unwrap(), 1);
        let mut target = player(17, [0.5, 65.0, 0.5], 2);
        let chunk = target.chunk();
        assert!(target.inventory.insert_plain(apple).is_none());
        assert_eq!(target.equipment_sent, [None; 6]);
        assert!(tracked_equipment_change(&mut target).is_none());
        assert_eq!(target.equipment_sent, [None; 6]);
        r.add_player(target);

        let mut observer = player(23, [2.5, 65.0, 0.5], 2);
        observer.view.sent.insert(chunk);
        r.add_player(observer);
        update_visibility(&mut r, true);
        assert!(r.players[0].viewers.contains(&23));
        assert_eq!(
            full_equipment(&r.players[0]).unwrap().items,
            [(EquipmentSlot::MainHand, Some(apple))]
        );
        assert!(tracked_equipment_change(&mut r.players[0]).is_none());
        r.players[0].inventory.swap_hands();
        let (before, now) = tracked_equipment_change(&mut r.players[0]).unwrap();
        assert_eq!(before[EquipmentSlot::MainHand as usize], Some(apple));
        assert_eq!(now[EquipmentSlot::MainHand as usize], None);
        assert_eq!(now[EquipmentSlot::OffHand as usize], Some(apple));
        assert!(tracked_equipment_change(&mut r.players[0]).is_none());

        r.players[1].view.sent.clear();
        update_visibility(&mut r, true);
        assert!(r.players[0].viewers.is_empty());
        r.players[0].inventory.swap_hands();
        assert!(tracked_equipment_change(&mut r.players[0]).is_none());
        assert_eq!(r.players[0].equipment_sent, now);
        r.players[1].view.sent.insert(chunk);
        update_visibility(&mut r, true);
        assert_eq!(
            full_equipment(&r.players[0]).unwrap().items,
            [(EquipmentSlot::MainHand, Some(apple))]
        );
        assert!(tracked_equipment_change(&mut r.players[0]).is_none());
    }

    #[test]
    fn player_metadata_records_the_active_food_hand_and_clears_on_cancel() {
        use morecore_protocol::packets::play::{Hand, ItemStack, MetaValue, entity_data};

        let mut p = player(1, [0.5, 64.0, 0.5], 2);
        let apple = ItemStack::new(morecore_data::item_by_name("apple").unwrap(), 1);
        assert!(p.inventory.insert_plain(apple).is_none());
        let flags = |p: &Player, version, expected| {
            assert!(
                p.metadata(version)
                    .contains(&(entity_data::living_flags(version), MetaValue::Byte(expected),))
            );
        };
        for (hand, expected) in [(Hand::Main, 1), (Hand::Off, 3)] {
            if hand == Hand::Off {
                p.inventory.swap_hands();
            }
            assert!(p.eating.start(p.inventory.plan_plain_food(hand).unwrap(), 1));
            for version in ProtocolVersion::ALL {
                flags(&p, version, expected);
            }
            p.metadata_dirty = false;
            p.cancel_eating();
            assert!(p.metadata_dirty);
            for version in ProtocolVersion::ALL {
                flags(&p, version, 0);
            }
        }
        p.metadata_dirty = false;
        p.cancel_eating();
        assert!(
            !p.metadata_dirty,
            "an already idle hand need not be published again"
        );
    }

    #[test]
    fn viewer_scratch_matches_fresh_collection_without_residual_indices() {
        let mut region = Region::default();
        for i in 0..48 {
            let mut p = player((i + 1) as PlayerId, [0.0, 65.0, 0.0], 2);
            match i {
                0 => p.viewers.extend(2..=49),
                1 => p.viewers.extend([3, 5, 47, 999]),
                2 => p.viewers.extend([998, 999]),
                _ => {}
            }
            region.add_player(p);
        }
        let fresh = |t: usize| {
            region.players[t]
                .viewers
                .iter()
                .filter_map(|id| region.player_index(*id))
                .collect::<Vec<_>>()
        };
        let mut scratch = Vec::new();
        refill_viewer_indices(&region, 0, &mut scratch);
        assert_eq!(scratch, fresh(0));
        assert_eq!(scratch.len(), 47);
        let allocation = scratch.as_ptr();
        for t in [1, 2, 3, 0, 3] {
            refill_viewer_indices(&region, t, &mut scratch);
            assert_eq!(scratch, fresh(t));
            assert_eq!(scratch.as_ptr(), allocation);
            // Metadata adds the target itself after any tracked viewers.
            if t != 0 {
                scratch.push(t);
                let mut expected = fresh(t);
                expected.push(t);
                assert_eq!(scratch, expected);
                assert_eq!(scratch.as_ptr(), allocation);
            }
        }
    }

    #[test]
    fn static_merge_entry_preserves_survivors_remainders_and_changed_ids() {
        let before = |items: &mut [GroundItem], now| {
            let mut candidates = FxHashMap::default();
            let mut changed = FxHashSet::default();
            for index in 0..items.len() {
                let Some(key) = items[index].static_merge_key(now) else {
                    continue;
                };
                if let Some(&survivor) = candidates.get(&key) {
                    let (earlier, live) = items.split_at_mut(index);
                    let dst: &mut GroundItem = &mut earlier[survivor];
                    if dst.merge_static_from(&mut live[0], now) {
                        changed.insert(dst.entity_id);
                        if live[0].stack().is_none() {
                            continue;
                        }
                        changed.insert(live[0].entity_id);
                    }
                }
                candidates.insert(key, index);
            }
            changed
        };
        let stone = morecore_data::item_by_name("stone").unwrap();
        let other = morecore_data::item_by_name("dirt").unwrap();
        for mask in 0..1024 {
            let make = || {
                (0..5)
                    .map(|i| {
                        let count = [1, 32, 63, 64][(mask >> (i * 2)) & 3];
                        let x = if i == 2 && mask % 7 == 0 { 1.5 } else { 0.5 };
                        let id = if i == 1 && mask % 13 == 0 { other } else { stone };
                        let born = if i == 3 && mask % 5 == 0 {
                            98
                        } else {
                            10 * i as u64
                        };
                        GroundItem::new(
                            i + 1,
                            i as u128 + 1,
                            [x, 65.0, 0.5],
                            ItemStack::new(id, count),
                            born,
                            -64,
                            319,
                        )
                        .unwrap()
                    })
                    .collect::<Vec<_>>()
            };
            let mut expected = make();
            let mut actual = make();
            assert_eq!(merge_static_drops(&mut actual, 100), before(&mut expected, 100));
            for (a, b) in actual.iter().zip(&expected) {
                assert_eq!((a.entity_id, a.stack()), (b.entity_id, b.stack()));
                for tick in [100, 5999, 6000, 6010, 6020, 6030, 6040, 6098] {
                    assert_eq!(a.expired(tick), b.expired(tick));
                }
            }
        }
    }

    #[test]
    fn stack_updates_share_exact_unframed_bytes_and_charge_each_viewer() {
        use crate::net::outbound::Outbound;

        let appearance = ItemEntityAppearance {
            entity_id: 91,
            uuid: 92,
            pos: [0.0, 65.0, 0.0],
            velocity: [0.0; 3],
            stack: ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 17),
        };
        let mut updates = ItemStackUpdates::new(appearance);
        assert!(updates.bodies.iter().all(Option::is_none));
        for version in ProtocolVersion::ALL {
            let packet = appearance.stack_metadata(version).unwrap();
            let raw = morecore_protocol::packets::encode(&packet, version).unwrap();
            let (left_tx, mut left_rx) = mpsc::unbounded_channel();
            let (right_tx, mut right_rx) = mpsc::unbounded_channel();
            let mut left = PlayerConn::new(left_tx, Arc::new(ConnState::new()), version, raw.len());
            let mut right = PlayerConn::new(right_tx, Arc::new(ConnState::new()), version, raw.len());
            left.send_raw(vec![11]);
            updates.send(&mut left);
            updates.send(&mut right);
            left.send_raw(vec![12]);
            assert_eq!(left.queued(), raw.len() + 2);
            assert_eq!(right.queued(), raw.len());
            assert!(left.overloaded());
            assert!(!right.overloaded());
            assert!(matches!(left_rx.try_recv().unwrap(), Outbound::Packet(bytes) if bytes == [11]));
            let Outbound::SharedPacket(left_body) = left_rx.try_recv().unwrap() else {
                panic!("expected shared unframed bytes between packets");
            };
            let Outbound::SharedPacket(right_body) = right_rx.try_recv().unwrap() else {
                panic!("expected shared unframed bytes");
            };
            assert_eq!(left_body.as_ref(), raw);
            assert!(Arc::ptr_eq(&left_body, &right_body));
            assert!(matches!(left_rx.try_recv().unwrap(), Outbound::Packet(bytes) if bytes == [12]));
            assert!(right_rx.try_recv().is_err());
        }
    }

    fn assert_matches_dense(region: &Region) -> Vec<VisibilityChange> {
        let dense = dense_visibility_changes(region);
        let chunks = OccupiedChunks::new(&region.players);
        assert_eq!(chunks.changes(region), dense);
        dense
    }

    #[test]
    fn dense_chunk_with_few_ready_viewers_preserves_order_and_skips_pairs() {
        for ready in [1, 4, 8, 16] {
            let count = 64;
            let mut region = Region::default();
            for index in 0..count {
                let mut p = player(index as u64 + 1, [0.5, 65.0, 0.5], 2);
                if index < ready {
                    let chunk = p.chunk();
                    p.view.sent.insert(chunk);
                }
                region.add_player(p);
            }
            for target in region.players.iter_mut().skip(1) {
                target.viewers.insert(1);
                target.viewers.insert(count as u64);
            }
            let expected = dense_visibility_changes(&region);
            assert_eq!(expected.iter().any(|change| change.2), ready > 1);
            assert!(expected.iter().any(|change| !change.2));
            let mut visits = 0;
            assert_eq!(few_viewer_visibility_changes(&region, || visits += 1), expected);
            assert_eq!(visits, ready * (count - 1));
            assert!(visits < count * (count - 1));
            assert_eq!(full_visibility_changes(&region), expected);
        }
    }

    #[test]
    fn full_visibility_without_delivered_chunks_matches_dense_cleanup_order() {
        for layout in [0, 1, 2] {
            let mut region = Region::default();
            for i in 0..48 {
                let x = if layout == 1 { i * 32 } else { i % 8 };
                let mut p = player((i + 1) as PlayerId, [f64::from(x), 65.0, 0.0], 5);
                p.removed = layout == 2 || i % 7 == 0;
                if p.removed {
                    p.view.sent.insert(p.chunk());
                }
                // Also include a self-edge and an ID no longer in the region.
                p.viewers.extend([1, 10, 48, 999, p.id]);
                region.add_player(p);
            }
            let expected = dense_visibility_changes(&region);
            assert!(!expected.is_empty());
            assert!(expected.iter().all(|&(_, _, show)| !show));
            assert_eq!(full_visibility_changes(&region), expected);

            if layout != 2 {
                let target_chunk = region.players[2].chunk();
                region.players[3].view.sent.insert(target_chunk);
                let expected = dense_visibility_changes(&region);
                assert!(expected.iter().any(|&(_, _, show)| show));
                assert_eq!(full_visibility_changes(&region), expected);
            }
        }
    }

    #[test]
    fn inline_chunk_player_buckets_match_ordered_vectors_and_visibility() {
        let mut region = Region::default();
        for (i, x) in [0, -2, 0, 3, 0, -2, 7, 3, 10].into_iter().enumerate() {
            let mut p = player((i + 1) as PlayerId, [f64::from(x * 16), 65.0, 0.0], 8);
            p.view.sent.extend((-2..=10).map(|x| ChunkPos::new(x, 0)));
            p.removed = i == 2 || i == 6;
            p.viewers.extend([1, 3, 7]);
            region.add_player(p);
        }
        let mut expected = FxHashMap::<_, Vec<_>>::default();
        for (i, p) in region.players.iter().enumerate().filter(|(_, p)| !p.removed) {
            expected.entry(p.chunk()).or_default().push(i);
        }
        let chunks = OccupiedChunks::new(&region.players);
        assert_eq!(chunks.by_position.len(), expected.len());
        assert_eq!(chunks.largest, expected.values().map(Vec::len).max().unwrap());
        for (pos, order) in expected {
            let bucket = &chunks.by_position[&pos];
            assert!(bucket.indices().eq(order.iter().copied()));
            if order.len() == 1 {
                assert_eq!(bucket.rest.capacity(), 0, "singleton bucket must not allocate");
            }
        }
        let changes = assert_matches_dense(&region);
        assert!(changes.iter().any(|&(_, _, show)| show));
        assert!(changes.iter().any(|&(_, _, show)| !show));
    }

    #[test]
    fn visibility_bounds_match_occupied_keys_and_preserve_ordered_changes() {
        for positions in [[-2, 0, 0, 50], [-2, 0, 1, 50], [-3, -3, 0, -50]] {
            let mut region = Region::default();
            for (i, x) in positions.into_iter().enumerate() {
                let mut p = player((i + 1) as PlayerId, [f64::from(x * 16), 65.0, 0.0], 4);
                p.view.sent.extend((-3..=1).map(|x| ChunkPos::new(x, 0)));
                p.removed = i == 3;
                p.viewers.extend([1, 4]);
                region.add_player(p);
            }
            let chunks = OccupiedChunks::new(&region.players);
            let min = chunks.by_position.keys().map(|pos| pos.x).min().unwrap();
            let max = chunks.by_position.keys().map(|pos| pos.x).max().unwrap();
            assert_eq!(chunks.spans_more_than_two_chunks, min.abs_diff(max) > 2);
            assert!(!assert_matches_dense(&region).is_empty());
        }
    }

    #[test]
    fn visibility_strategy_avoids_removed_pairs_in_a_tight_crowd() {
        let mut region = Region::default();
        for i in 0..64 {
            let x = f64::from(i % 8);
            let mut p = player((i + 1) as PlayerId, [x, 65.0, 0.0], 2);
            p.view.sent.insert(p.chunk());
            p.removed = i >= 8;
            p.viewers.extend([1, 25, 1000]);
            region.add_player(p);
        }
        let chunks = OccupiedChunks::new(&region.players);
        assert_eq!(chunks.live_players, 8);
        assert_eq!(chunks.largest, 8);
        assert!(chunks.is_sparse(region.players.len()));
        assert!(!assert_matches_dense(&region).is_empty());

        for p in &mut region.players {
            p.removed = true;
        }
        let chunks = OccupiedChunks::new(&region.players);
        assert!(chunks.is_sparse(region.players.len()));
        let changes = assert_matches_dense(&region);
        assert!(!changes.is_empty());
        assert!(changes.iter().all(|&(_, _, show)| !show));
    }

    #[test]
    fn indexed_visibility_matches_full_scan_for_sparse_players_and_stale_viewers() {
        let mut region = Region::default();
        for i in 0..96 {
            let group = i / 3;
            let x = f64::from(group) * -160.0;
            let offset = [0.0, -16.0, -16.001][i as usize % 3];
            let mut p = player(
                (i * 3 + 1) as PlayerId,
                [x + offset, 65.0, -16.0],
                if i % 4 == 0 { 33 } else { 2 },
            );
            let center = p.chunk();
            p.view.sent.insert(center);
            if i % 5 != 0 {
                p.view.sent.insert(ChunkPos::new(center.x + 1, center.z));
            }
            if i % 7 == 0 {
                p.view.sent.insert(ChunkPos::new(center.x - 1, center.z));
            }
            // These deliberately stale audiences include far-away, removed and absent viewers.
            p.viewers.extend([(i * 3 + 1) as PlayerId, 1, 4, 10_000]);
            p.removed = i % 11 == 0;
            region.add_player(p);
        }
        let chunks = OccupiedChunks::new(&region.players);
        assert!(chunks.is_sparse(region.players.len()));
        let mut candidates = 0;
        for viewer in &region.players {
            chunks.candidates(viewer, range_chunks(viewer), |_| candidates += 1);
        }
        assert!(candidates <= region.players.len() * 3);
        let changes = assert_matches_dense(&region);
        assert!(changes.iter().any(|&(v, _, show)| v == 0 && !show));
        assert!(changes.iter().any(|&(_, _, show)| show));

        // One-way visibility exactly at the range boundary, and not across a diagonal.
        let mut boundary = Region::default();
        let mut visitor = player(17, [-16.0, 65.0, -16.0], 2);
        visitor
            .view
            .sent
            .extend([ChunkPos::new(0, -1), ChunkPos::new(0, 0)]);
        boundary.add_player(visitor);
        boundary.add_player(player(31, [0.0, 65.0, -16.0], 2));
        boundary.add_player(player(49, [0.0, 65.0, 0.0], 2));
        assert_eq!(assert_matches_dense(&boundary), vec![(0, 1, true)]);
    }

    #[test]
    fn incremental_visibility_hoists_outgoing_limits_without_reordering_edges() {
        let mut region = Region::default();
        for i in 0..8 {
            let mut p = player(
                (i + 1) as PlayerId,
                [f64::from(i * 8 - 24), 65.0, 0.0],
                if i % 2 == 0 { 2 } else { 6 },
            );
            if i % 3 != 0 {
                p.view.sent.extend([ChunkPos::new(-1, 0), ChunkPos::new(0, 0)]);
            }
            p.removed = i == 2 || i == 7;
            p.viewers.extend([1, 3, 5]);
            region.add_player(p);
        }
        let mut additions = 0;
        let mut removals = 0;
        for mask in 0u16..256 {
            for (i, p) in region.players.iter_mut().enumerate() {
                p.visibility_moved = mask & (1 << i) != 0;
            }
            let mut expected = Vec::new();
            let mut check = |v: usize, t: usize| {
                let (viewer, target) = (&region.players[v], &region.players[t]);
                let show = should_see(viewer, target);
                if show != target.viewers.contains(&viewer.id) {
                    expected.push((v, t, show));
                    additions += usize::from(show);
                    removals += usize::from(!show);
                }
            };
            for v in (0..8).filter(|&v| region.players[v].visibility_moved) {
                for t in (0..8).filter(|&t| t != v) {
                    check(v, t);
                    if !region.players[t].visibility_moved {
                        check(t, v);
                    }
                }
            }
            assert_eq!(
                incremental_visibility_changes(&region),
                expected,
                "mask={mask:08b}"
            );
        }
        assert!(additions > 0 && removals > 0);
    }

    #[test]
    fn dense_visibility_cached_viewer_limits_match_ordered_pair_scan() {
        for n in [7, 48] {
            let mut region = Region::default();
            for i in 0..n {
                let mut p = player(
                    (i + 1) as PlayerId,
                    [f64::from((i % 5) * 8 - 16), 65.0, f64::from(i / 5)],
                    if i % 2 == 0 { 2 } else { 6 },
                );
                if i % 3 != 0 {
                    p.view.sent.extend([ChunkPos::new(-1, 0), ChunkPos::new(0, 0)]);
                }
                p.removed = i % 5 == 4;
                p.viewers.extend([1, 2, 5]);
                region.add_player(p);
            }
            let mut expected = Vec::new();
            for (v, viewer) in region.players.iter().enumerate() {
                for (t, target) in region.players.iter().enumerate() {
                    if v != t {
                        let show = should_see(viewer, target);
                        if show != target.viewers.contains(&viewer.id) {
                            expected.push((v, t, show));
                        }
                    }
                }
            }
            assert!(expected.iter().any(|&(v, _, show)| v == 0 && !show));
            assert!(expected.iter().any(|&(v, _, show)| v == 4 && !show));
            assert!(expected.iter().any(|&(_, _, show)| show));
            assert_eq!(dense_visibility_changes(&region), expected);
        }
    }

    #[test]
    fn indexed_visibility_skips_unsent_viewers_but_still_retires_their_edges() {
        let mut region = Region::default();
        region.add_player(player(11, [1.0, 65.0, 1.0], 2));
        let mut ready = player(12, [2.0, 65.0, 2.0], 2);
        ready.view.sent.insert(ChunkPos::new(0, 0));
        ready.viewers.insert(11);
        region.add_player(ready);
        let mut waiting = player(13, [3.0, 65.0, 3.0], 2);
        waiting.viewers.insert(11);
        region.add_player(waiting);

        assert_eq!(
            assert_matches_dense(&region),
            vec![(0, 1, false), (0, 2, false), (1, 0, true), (1, 2, true)]
        );
    }

    #[test]
    fn indexed_visibility_additions_match_dense_at_exact_radius_with_old_edges() {
        let mut region = Region::default();
        let mut viewer = player(17, [-16.0, 65.0, -16.0], 2);
        viewer
            .view
            .sent
            .extend([ChunkPos::new(-1, -1), ChunkPos::new(0, -1), ChunkPos::new(0, 0)]);
        region.add_player(viewer);
        for (i, (x, z)) in [
            (0.0, -16.0),   // exact boundary, sent
            (0.125, -16.0), // same sent chunk, outside the circle
            (-16.0, -16.0), // visible range, removed
            (-16.0, -32.0), // exact boundary, unsent
            (0.0, 0.0),     // sent diagonal corner outside the circle
            (-15.0, -15.0), // already visible
        ]
        .into_iter()
        .enumerate()
        {
            let mut p = player((i + 30) as PlayerId, [x, 65.0, z], 2);
            p.removed = i == 2;
            if [1, 2, 3, 5].contains(&i) {
                p.viewers.insert(17);
            }
            region.add_player(p);
        }
        assert_eq!(
            assert_matches_dense(&region),
            vec![(0, 1, true), (0, 2, false), (0, 3, false), (0, 4, false)]
        );
    }

    #[test]
    fn indexed_visibility_matches_dense_when_every_chunk_search_strategy_is_used() {
        let mut region = Region::default();
        // 36 occupied chunks, so 2-chunk viewers with >9 sent chunks use the
        // small search square; far-view viewers alternate between sent and occupied scans.
        for x in -3..3 {
            for z in -3..3 {
                let id = (x + 3) * 6 + z + 4;
                let radius = if id % 3 == 0 { 2 } else { 33 };
                let mut p = player(
                    id as PlayerId,
                    [f64::from(16 * x), 64.0, f64::from(16 * z)],
                    radius,
                );
                if id % 3 == 1 {
                    p.view.sent.insert(ChunkPos::new(x - 1, z));
                } else {
                    p.view
                        .sent
                        .extend((-3..3).flat_map(|x| (-3..3).map(move |z| ChunkPos::new(x, z))));
                    p.view.sent.insert(ChunkPos::new(-99, -99));
                }
                region.add_player(p);
            }
        }
        assert!(!assert_matches_dense(&region).is_empty());
    }

    #[test]
    #[ignore = "local same-build microbenchmark; run with --ignored --nocapture"]
    fn sparse_visibility_same_build_benchmark() {
        use std::{hint::black_box, time::Duration};

        const PLAYERS: usize = 500;
        const GROUP_WIDTH: usize = 5;
        const RUNS: usize = 9;
        const CALLS_PER_RUN: usize = 10;
        let mut region = Region::default();
        for n in 0..PLAYERS {
            let group = n / GROUP_WIDTH;
            let x = -160.0 * group as f64 + (n % GROUP_WIDTH) as f64;
            let mut p = player((n + 1) as PlayerId, [x, 65.0, -16.0], 2);
            let center = p.chunk();
            for x in center.x - 2..=center.x + 2 {
                for z in center.z - 2..=center.z + 2 {
                    p.view.sent.insert(ChunkPos::new(x, z));
                }
            }
            // Two nearby previous viewers, a far-away previous viewer, and new viewers.
            let first = group * GROUP_WIDTH;
            for step in [1, 2] {
                p.viewers
                    .insert((first + ((n + step) % GROUP_WIDTH) + 1) as PlayerId);
            }
            p.viewers.insert(((n + GROUP_WIDTH) % PLAYERS + 1) as PlayerId);
            region.add_player(p);
        }
        let chunks = OccupiedChunks::new(&region.players);
        assert!(chunks.is_sparse(region.players.len()));
        let changes = assert_matches_dense(&region);
        assert_eq!(changes.len(), PLAYERS * 3);
        let mut candidates = 0;
        for player in &region.players {
            chunks.candidates(player, range_chunks(player), |_| candidates += 1);
        }
        let prior_edges: usize = region.players.iter().map(|p| p.viewers.len()).sum();
        assert_eq!(candidates, PLAYERS * GROUP_WIDTH);
        assert_eq!(prior_edges, PLAYERS * 3);

        let dense = || dense_visibility_changes(black_box(&region));
        let indexed = || {
            let g = black_box(&region);
            let chunks = OccupiedChunks::new(&g.players);
            assert!(chunks.is_sparse(g.players.len()));
            chunks.changes(g)
        };
        let measure = |pass: &dyn Fn() -> Vec<VisibilityChange>| {
            let start = Instant::now();
            for _ in 0..CALLS_PER_RUN {
                black_box(pass());
            }
            start.elapsed() / CALLS_PER_RUN as u32
        };
        // One warmup run per path, then alternate order to limit incidental first-run bias.
        black_box(measure(&dense));
        black_box(measure(&indexed));
        let mut dense_times = Vec::<Duration>::new();
        let mut indexed_times = Vec::<Duration>::new();
        for run in 0..RUNS {
            if run % 2 == 0 {
                dense_times.push(measure(&dense));
                indexed_times.push(measure(&indexed));
            } else {
                indexed_times.push(measure(&indexed));
                dense_times.push(measure(&dense));
            }
        }
        dense_times.sort_unstable();
        indexed_times.sort_unstable();
        println!(
            "players={PLAYERS}, buckets={}, visible_changes={}, dense_pairs={}, indexed_candidates={candidates}, prior_edges={prior_edges}, dense_median_us={:.2}, indexed_median_us={:.2}",
            chunks.by_position.len(),
            changes.len(),
            PLAYERS * (PLAYERS - 1),
            dense_times[RUNS / 2].as_secs_f64() * 1e6,
            indexed_times[RUNS / 2].as_secs_f64() * 1e6,
        );
    }

    #[test]
    fn capped_or_duplicate_ground_viewers_do_not_get_spawn_packets() {
        let stack = morecore_protocol::packets::play::ItemStack::new(
            morecore_data::item_by_name("stone").unwrap(),
            1,
        );
        let mut item = GroundItem::new(1, 2, [0.5, 65.0, 0.5], stack, 0, 0, 255).unwrap();
        let appearance = item.appearance().unwrap();
        let mut count = 0;
        for id in 1..=2000 {
            if reserve_ground_view(&mut item, appearance, id, ProtocolVersion::V1_21_11).is_some() {
                count += 1;
            }
        }
        assert!(count > 0 && count < 2000, "audience must be bounded");
        assert_eq!(item.viewers().count(), count);
        assert!(reserve_ground_view(&mut item, appearance, 1, ProtocolVersion::V1_21_11).is_none());
        assert!(item.remove_viewer(1));
        assert!(reserve_ground_view(&mut item, appearance, 2001, ProtocolVersion::V1_16_5).is_some());
    }

    #[test]
    fn player_type_exists_in_every_version() {
        let ty = canonical_player_type().unwrap();
        for v in ProtocolVersion::ALL {
            assert!(morecore_data::remap::entity_type(v, ty).is_some(), "{v}");
        }
    }

    #[test]
    fn move_packets_are_small() {
        let m = MoveEntity {
            entity_id: 5,
            delta: Some([1, 2, 3]),
            rotation: Some((10.0, 5.0)),
            on_ground: true,
        };
        for v in ProtocolVersion::ALL {
            let len = morecore_protocol::packets::encode(&m, v).unwrap().len();
            assert!(len <= 12, "{v}: {len}");
        }
    }

    #[test]
    fn angles_round_trip_exactly() {
        for b in 0..=255u8 {
            assert_eq!(angle_byte(angle_degrees(b)), b);
        }
    }

    #[test]
    fn positions_round_trip_exactly() {
        for c in [0i64, 1, -1, 4095, -4097, 123_456_789, -98_765_432_100] {
            assert_eq!(quantize(unquantize([c, c, c])), [c, c, c]);
        }
    }
}
