//! Player visibility and movement: who sees whom, and the spawn, move, rotation, metadata and
//! animation packets for them. Each packet is encoded once per version for all viewers.

use morecore_protocol::codec::angle_byte;
use morecore_protocol::packets::play::{
    EntityAnimation, EquipmentSlot, ItemEntityAppearance, MoveEntity, RemoveEntities, RotateHead,
    SetEntityData, SetEquipment, SpawnEntity, SpawnKind, TeleportEntity,
};
use morecore_types::{GameMode, ProtocolVersion};

use super::broadcast::Frames;
use super::ground_item::{FallCell, FallStep, GroundItem};
use super::player::{Player, SentPosition, quantize};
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

/// Ground items are visible only after a same-region viewer received their chunk.
pub(super) fn tick_ground_items(region: &mut Region, ctx: &Shared<'_>) {
    const PICKUP_RADIUS_SQUARED: f64 = 1.25 * 1.25;
    let mut index = 0;
    while index < region.ground_items.len() {
        let item = &mut region.ground_items[index];
        if item.stack().is_none() || item.expired(ctx.tick) {
            region.remove_ground_item(index);
            continue;
        }
        let old_pos = item.pos;
        let fall = item.step_fall(|pos| {
            let Some(state) = region.chunks.block(pos) else {
                return FallCell::Unknown;
            };
            if state.is_air() {
                return FallCell::Air;
            }
            let info = morecore_world::state::StateInfo::of(state.0);
            if info.has_fluid() {
                FallCell::Fluid
            } else if info.blocks_motion() && info.light_filter() == 15 && state.block().name != "magma_block"
            {
                FallCell::FullSolid
            } else {
                FallCell::Unknown
            }
        });
        if fall == FallStep::ReachedWorldBottom {
            region.remove_ground_item(index);
            continue;
        }
        let Some(appearance) = item.appearance() else {
            region.remove_ground_item(index);
            continue;
        };
        let movement = (old_pos != item.pos).then_some(TeleportEntity {
            entity_id: item.entity_id,
            pos: item.pos,
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: fall == FallStep::Rested,
        });
        let mut moves = movement.as_ref().map(|packet| Frames::new(packet, ctx.encoder));
        let chunk = item.chunk();
        for p in &mut region.players {
            let visible = !p.removed
                && !p.conn.is_closed()
                && p.awaiting_teleport.is_none()
                && !p.dimension_switch_pending
                && p.view.sent.contains(&chunk)
                && (p.version != ProtocolVersion::V1_16_5 || (0.0..256.0).contains(&item.pos[1]));
            if visible {
                if item.has_viewer(p.id) {
                    if let Some(frame) = moves.as_mut().and_then(|packets| packets.get(p.version)) {
                        p.conn.send_frame(frame);
                    }
                } else if let Some((spawn, metadata)) = reserve_ground_view(item, appearance, p.id, p.version)
                {
                    p.conn.send(&spawn);
                    p.conn.send(&metadata);
                }
            } else if item.remove_viewer(p.id) {
                forget_ground_item(p, item.entity_id);
            }
        }

        let mut changed = false;
        if item.ready_for_pickup(ctx.tick) {
            for p in &mut region.players {
                if p.game_mode == GameMode::Spectator
                    || p.conn.is_closed()
                    || !p.vitals.is_alive()
                    || !item.has_viewer(p.id)
                {
                    continue;
                }
                let distance2: f64 = p.pos.iter().zip(item.pos).map(|(a, b)| (a - b).powi(2)).sum();
                if distance2 > PICKUP_RADIUS_SQUARED {
                    continue;
                }
                let remaining = p.inventory.insert_plain(appearance.stack);
                let accepted = appearance.stack.count - remaining.map_or(0, |stack| stack.count);
                if accepted > 0 {
                    // Ready, unexpired and single-owned here; checked inventory insertion is
                    // followed immediately by deducting exactly that count once.
                    let removed = item.take(ctx.tick, accepted);
                    debug_assert_eq!(removed.map(|stack| stack.count), Some(accepted));
                    changed = true;
                    break;
                }
            }
        }
        if changed {
            let Some(remainder) = item.appearance() else {
                region.remove_ground_item(index);
                continue;
            };
            for p in &mut region.players {
                if item.has_viewer(p.id) {
                    if let Ok(metadata) = remainder.stack_metadata(p.version) {
                        p.conn.send(&metadata);
                    }
                }
            }
        }
        index += 1;
    }
}

pub(super) fn forget_ground_item(p: &mut Player, id: i32) {
    p.conn.send(&RemoveEntities { ids: vec![id] });
}

fn range_blocks(viewer: &Player) -> f64 {
    let chunks = (viewer.view.radius - 1).clamp(1, PLAYER_RANGE_CHUNKS);
    f64::from(chunks * 16)
}

fn should_see(viewer: &Player, target: &Player) -> bool {
    if viewer.removed
        || target.removed
        || viewer.id == target.id
        || !viewer.view.sent.contains(&target.chunk())
    {
        return false;
    }
    let (dx, dz) = (viewer.pos[0] - target.pos[0], viewer.pos[2] - target.pos[2]);
    let r = range_blocks(viewer);
    dx * dx + dz * dz <= r * r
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

fn update_visibility(g: &mut Region, full: bool) {
    let n = g.players.len();
    let mut changes = Vec::new();
    let mut check = |v: usize, t: usize| {
        let (viewer, target) = (&g.players[v], &g.players[t]);
        let should = should_see(viewer, target);
        if should != target.viewers.contains(&viewer.id) {
            changes.push((v, t, should));
        }
    };
    if full {
        // Joins, chunk delivery, teleports and topology changes may affect any pair.
        for v in 0..n {
            for t in (0..n).filter(|&t| t != v) {
                check(v, t);
            }
        }
    } else {
        // A stationary pair's distance and sent chunks did not change.
        for v in (0..n).filter(|&v| g.players[v].visibility_moved) {
            for t in (0..n).filter(|&t| t != v) {
                check(v, t);
                if !g.players[t].visibility_moved {
                    check(t, v);
                }
            }
        }
    }
    for p in &mut g.players {
        p.visibility_moved = false;
    }
    if changes.is_empty() {
        return;
    }
    // A player nobody sees has no movement sent; start new viewers from where it is now.
    for p in &mut g.players {
        if p.viewers.is_empty() {
            p.sent = sent_now(p);
            p.equipment_sent = p.equipment();
        }
    }
    for (v, t, show) in changes {
        let viewer_id: PlayerId = g.players[v].id;
        if show {
            let version = g.players[v].version;
            let Some((spawn, meta, head)) = spawn_packets(&g.players[t], version) else {
                continue;
            };
            let equipment = full_equipment(&g.players[t]);
            let conn = &mut g.players[v].conn;
            conn.send(&spawn);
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
        }
    }
}

fn viewer_indices(g: &Region, t: usize) -> Vec<usize> {
    g.players[t]
        .viewers
        .iter()
        .filter_map(|id| g.player_index(*id))
        .collect()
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
    for t in 0..g.players.len() {
        let p = &g.players[t];
        if p.viewers.is_empty() {
            continue;
        }
        let q = quantize(p.pos);
        let (yaw, pitch) = (angle_byte(p.yaw), angle_byte(p.pitch));
        let moved = q != p.sent.pos;
        let rotated = (yaw, pitch) != (p.sent.yaw, p.sent.pitch);
        let ground = p.on_ground != p.sent.on_ground;
        let head = yaw != p.sent.head;
        if !moved && !rotated && !ground && !head {
            continue;
        }
        let delta = [q[0] - p.sent.pos[0], q[1] - p.sent.pos[1], q[2] - p.sent.pos[2]];
        let small = delta.iter().all(|d| (-32768..=32767).contains(d));
        let entity_id = p.entity_id;
        let on_ground = p.on_ground;
        let (yaw_deg, pitch_deg) = (angle_degrees(yaw), angle_degrees(pitch));
        let viewers = viewer_indices(g, t);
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
        g.players[t].sent = SentPosition {
            pos: q,
            yaw,
            pitch,
            head: yaw,
            on_ground,
        };
    }
}

fn broadcast_metadata(g: &mut Region, ctx: &Shared<'_>) {
    for t in 0..g.players.len() {
        if !g.players[t].metadata_dirty {
            continue;
        }
        g.players[t].metadata_dirty = false;
        // The player gets its own metadata too: the client draws its skin layers from it.
        let mut viewers = viewer_indices(g, t);
        viewers.push(t);
        // Entries differ between versions (indices), so build per version.
        let mut cache: [Option<std::sync::Arc<[u8]>>; ProtocolVersion::COUNT] = Default::default();
        for vi in viewers {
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

/// Held and worn items that changed since the last tick, to every viewer.
fn broadcast_equipment(g: &mut Region, ctx: &Shared<'_>) {
    for t in 0..g.players.len() {
        let now = g.players[t].equipment();
        let before = g.players[t].equipment_sent;
        if now == before {
            continue;
        }
        g.players[t].equipment_sent = now;
        if g.players[t].viewers.is_empty() {
            continue;
        }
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
        let viewers = viewer_indices(g, t);
        send_to_viewers(g, ctx, &viewers, &packet);
    }
}

fn broadcast_animations(g: &mut Region, ctx: &Shared<'_>) {
    for t in 0..g.players.len() {
        if g.players[t].swings.is_empty() {
            continue;
        }
        let swings = std::mem::take(&mut g.players[t].swings);
        let entity_id = g.players[t].entity_id;
        let viewers = viewer_indices(g, t);
        for offhand in swings {
            let animation = if offhand { 3 } else { 0 };
            send_to_viewers(g, ctx, &viewers, &EntityAnimation { entity_id, animation });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
