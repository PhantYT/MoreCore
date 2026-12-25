//! Detached motion kernel for a bounded, local Minecraft snowball fixture.
//! No world mutation, entity admission, player effects, or persistence.

use morecore_types::BlockPos;

const LIFETIME: u8 = 20;
const GRAVITY: f64 = 0.03;
const DRAG: f64 = 0.99;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SnowballFlight {
    pos: [f64; 3],
    velocity: [f64; 3],
    remaining: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FlightStep {
    Advance(SnowballFlight),
    Retire,
}

impl SnowballFlight {
    pub(super) fn new(pos: [f64; 3], direction: [f64; 3]) -> Option<Self> {
        cell(pos)?;
        let magnitude = direction.iter().map(|d| d * d).sum::<f64>();
        if !magnitude.is_finite() || !(0.999..=1.001).contains(&magnitude) {
            return None;
        }
        Some(Self {
            pos,
            velocity: direction.map(|d| d * 1.5),
            remaining: LIFETIME,
        })
    }

    pub(super) fn position(self) -> [f64; 3] {
        self.pos
    }

    /// The caller resolves only owned, loaded, in-bound cells. Unknown or
    /// solid cells retire the flight in place. Check the enclosing voxel box
    /// with a closed segment test, keeping edge/corner contacts conservative.
    /// At most 27 cells; this is not vanilla collision-shape parity.
    pub(super) fn step(self, mut air: impl FnMut(BlockPos) -> Option<bool>) -> FlightStep {
        if self.remaining == 0 {
            return FlightStep::Retire;
        }
        let next = std::array::from_fn(|axis| self.pos[axis] + self.velocity[axis]);
        let (Some(a), Some(b)) = (cell(self.pos), cell(next)) else {
            return FlightStep::Retire;
        };
        let mut low: [i32; 3] = std::array::from_fn(|axis| a[axis].min(b[axis]));
        let high: [i32; 3] = std::array::from_fn(|axis| a[axis].max(b[axis]));
        for axis in 0..3 {
            // At an integral lower bound the closed segment also touches the
            // preceding voxel's upper face. floor() alone omits that voxel.
            if self.pos[axis].min(next[axis]) == f64::from(low[axis]) {
                let Some(previous) = low[axis].checked_sub(1) else {
                    return FlightStep::Retire;
                };
                low[axis] = previous;
            }
            if low[axis].abs_diff(high[axis]) > 2 {
                return FlightStep::Retire;
            }
        }
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    if segment_touches_cell(self.pos, next, [x, y, z])
                        && air(BlockPos::new(x, y, z)) != Some(true)
                    {
                        return FlightStep::Retire;
                    }
                }
            }
        }
        let mut velocity = self.velocity.map(|v| v * DRAG);
        velocity[1] -= GRAVITY;
        FlightStep::Advance(Self {
            pos: next,
            velocity,
            remaining: self.remaining - 1,
        })
    }
}

/// Clip the segment's normalized time interval against each closed voxel
/// slab. The tiny coordinate padding only resolves roundoff at shared faces.
fn segment_touches_cell(from: [f64; 3], to: [f64; 3], cell: [i32; 3]) -> bool {
    let (mut enter, mut exit) = (0.0_f64, 1.0_f64);
    for axis in 0..3 {
        let start = from[axis];
        let delta = to[axis] - start;
        let low = f64::from(cell[axis]);
        let high = low + 1.0;
        let padding = (1.0 + low.abs()) * f64::EPSILON * 4.0;
        if delta == 0.0 {
            if start < low - padding || start > high + padding {
                return false;
            }
        } else {
            let a = (low - padding - start) / delta;
            let b = (high + padding - start) / delta;
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return false;
            }
        }
    }
    true
}

fn cell(pos: [f64; 3]) -> Option<[i32; 3]> {
    let floored = pos.map(f64::floor);
    floored
        .iter()
        .all(|v| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(v))
        .then(|| floored.map(|v| v as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intermediate_solid_and_unknown_cells_retire_without_advance() {
        let flight = SnowballFlight::new([0.75, 4.5, 0.5], [1.0, 0.0, 0.0]).unwrap();
        for denied in [Some(false), None] {
            assert_eq!(
                flight.step(|p| if p.x == 1 { denied } else { Some(true) }),
                FlightStep::Retire
            );
        }
        assert_eq!(flight.position(), [0.75, 4.5, 0.5]);
    }

    #[test]
    fn diagonal_flight_ignores_off_path_voxels_but_stops_on_corner_contacts() {
        let diagonal = std::f64::consts::FRAC_1_SQRT_2;
        for (start, direction, off_path, corner) in [
            (
                [0.9, 4.5, 0.2],
                [diagonal, 0.0, diagonal],
                (0, 1),
                [0.5, 4.5, 0.5],
            ),
            (
                [-0.1, 4.5, -0.8],
                [-diagonal, 0.0, -diagonal],
                (-2, -1),
                [-0.5, 4.5, -0.5],
            ),
        ] {
            let flight = SnowballFlight::new(start, direction).unwrap();
            let read = |p: BlockPos| if (p.x, p.z) == off_path { None } else { Some(true) };
            assert!(matches!(flight.step(read), FlightStep::Advance(_)));
            let corner_flight = SnowballFlight::new(corner, direction).unwrap();
            assert_eq!(corner_flight.step(read), FlightStep::Retire);
        }
    }

    #[test]
    fn exact_lower_face_blocks_flight_without_blocking_a_clear_gap() {
        for y in [-4.0, 4.0] {
            let below = y as i32 - 1;
            let read = |p: BlockPos| Some(p.x != 1 || p.y != below);
            let touching = SnowballFlight::new([0.75, y, 0.5], [1.0, 0.0, 0.0]).unwrap();
            assert_eq!(touching.step(read), FlightStep::Retire);
            assert!(matches!(touching.step(|_| Some(true)), FlightStep::Advance(_)));

            let clear = SnowballFlight::new([0.75, y + 0.01, 0.5], [1.0, 0.0, 0.0]).unwrap();
            assert!(matches!(clear.step(read), FlightStep::Advance(_)));
        }
    }

    #[test]
    fn committed_air_steps_apply_drag_and_gravity_then_expire_without_probe() {
        let mut flight = SnowballFlight::new([0.75, 4.5, 0.5], [1.0, 0.0, 0.0]).unwrap();
        for tick in 0..LIFETIME {
            let FlightStep::Advance(next) = flight.step(|_| Some(true)) else {
                panic!("premature retirement")
            };
            if tick == 0 {
                assert_eq!(next.position(), [2.25, 4.5, 0.5]);
            } else {
                assert!(next.position()[1] < flight.position()[1]);
            }
            flight = next;
        }
        assert_eq!(flight.step(|_| panic!("expiry read terrain")), FlightStep::Retire);
    }

    #[test]
    fn invalid_origin_direction_and_boundary_are_refused() {
        assert!(SnowballFlight::new([f64::NAN, 4.5, 0.5], [1.0, 0.0, 0.0]).is_none());
        assert!(SnowballFlight::new([0.0; 3], [0.0; 3]).is_none());
        let flight = SnowballFlight::new([f64::from(i32::MAX), 4.5, 0.5], [1.0, 0.0, 0.0]).unwrap();
        assert_eq!(
            flight.step(|_| panic!("overflow read terrain")),
            FlightStep::Retire
        );
    }
}

use morecore_data::{BlockState, entity_type_by_name, item_by_name, remap};
use morecore_protocol::packets::play::{Hand, RemoveEntities, SpawnEntity, SpawnKind, TeleportEntity};
use morecore_types::{Dimension, GameMode, ProtocolVersion};

use super::{Game, PlayerId, RegionId, SectionPos};

pub(super) struct LocalSnowball {
    owner: PlayerId,
    observer: Option<PlayerId>,
    region: RegionId,
    section: SectionPos,
    id: i32,
    launch_tick: u64,
    flight: SnowballFlight,
}

fn spawn_packet(
    id: i32,
    uuid: u128,
    flight: SnowballFlight,
    version: ProtocolVersion,
) -> Option<SpawnEntity> {
    let canonical = entity_type_by_name("snowball")?;
    Some(SpawnEntity {
        entity_id: id,
        uuid,
        entity_type: i32::from(remap::entity_type(version, canonical)?),
        kind: SpawnKind::Object,
        pos: flight.position(),
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: 0,
        velocity: flight.velocity,
    })
}

impl Game {
    fn local_snowball_actor(&self, id: PlayerId, region: RegionId) -> bool {
        if !self.config.snowball_flight_enabled()
            || self.index.get(&id) != Some(&(Dimension::Overworld, region))
        {
            return false;
        }
        let p = self.player(id);
        !p.removed
            && !p.conn.is_closed()
            && p.address.to_canonical().is_loopback()
            && p.op_level >= 4
            && self.net.access.operator_level(p.profile.uuid) >= 4
            && p.awaiting_teleport.is_none()
            && !p.dimension_switch_pending
            && p.game_mode == GameMode::Survival
            && p.vitals.is_alive()
            && p.open_chest.is_none()
    }

    fn local_snowball_observer(&self, id: PlayerId, b: &LocalSnowball, flight: SnowballFlight) -> bool {
        if id == b.owner || !self.local_snowball_actor(id, b.region) {
            return false;
        }
        let p = self.player(id);
        let Some([x, y, z]) = cell(p.pos) else {
            return false;
        };
        if SectionPos::of(BlockPos::new(x, y, z).chunk()) != b.section {
            return false;
        }
        [b.flight.position(), flight.position()].into_iter().all(|pos| {
            cell(pos).is_some_and(|[x, y, z]| p.view.sent.contains(&BlockPos::new(x, y, z).chunk()))
        })
    }

    fn remove_local_snowball_from(&mut self, player: PlayerId, id: i32) {
        if self
            .index
            .get(&player)
            .is_some_and(|(dimension, _)| *dimension == Dimension::Overworld)
        {
            self.player_mut(player)
                .conn
                .send(&RemoveEntities { ids: vec![id] });
        }
    }

    fn local_snowball_air(&self, b: &LocalSnowball, pos: BlockPos) -> Option<bool> {
        let w = self.worlds[Dimension::Overworld as usize].as_ref()?;
        let r = w.regions.get(b.region)?;
        let chunk = pos.chunk();
        if SectionPos::of(chunk) != b.section
            || w.regions.owner_of(b.section) != Some(b.region)
            || !r.may_use(chunk)
            || !self.player(b.owner).view.sent.contains(&chunk)
            || !(w.info.min_y()..=w.info.max_y()).contains(&pos.y)
        {
            return None;
        }
        r.chunks.loaded_terrain_block(pos).map(BlockState::is_air)
    }

    pub(super) fn try_launch_local_snowball(&mut self, owner: PlayerId, hand: Hand, sequence: i32) -> bool {
        if hand != Hand::Main || self.snowball.is_some() || self.tick < self.snowball_ready_tick {
            return false;
        }
        let Some(&(Dimension::Overworld, region)) = self.index.get(&owner) else {
            return false;
        };
        if !self.local_snowball_actor(owner, region) || self.next_entity_id <= 0 {
            return false;
        }
        let p = self.player(owner);
        let modern = p.version != ProtocolVersion::V1_16_5;
        if modern && (sequence < 0 || p.last_snowball_sequence.is_some_and(|last| sequence <= last)) {
            return false;
        }
        let Some(plan) = p.inventory.plan_plain_hand_unit(Hand::Main) else {
            return false;
        };
        if Some(plan.stack().item) != item_by_name("snowball") {
            return false;
        }
        let yaw = f64::from(p.yaw).to_radians();
        let pitch = f64::from(p.pitch).to_radians();
        let direction = [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()];
        let [x, y, z] = p.pos;
        let origin = [x, y + super::interact::eye_height(p), z];
        let Some(flight) = SnowballFlight::new(origin, direction) else {
            return false;
        };
        let Some([x, y, z]) = cell(origin) else {
            return false;
        };
        let mut entity = LocalSnowball {
            owner,
            observer: None,
            region,
            section: SectionPos::of(BlockPos::new(x, y, z).chunk()),
            id: self.next_entity_id,
            launch_tick: self.tick,
            flight,
        };
        if !matches!(
            flight.step(|pos| self.local_snowball_air(&entity, pos)),
            FlightStep::Advance(_)
        ) {
            return false;
        }
        let uuid = rand::random::<u128>().max(1);
        let Some(packet) = spawn_packet(entity.id, uuid, flight, p.version) else {
            return false;
        };
        let observer = self.worlds[Dimension::Overworld as usize]
            .as_ref()
            .and_then(|world| world.regions.get(region))
            .and_then(|region| {
                region.players.iter().find_map(|p| {
                    self.local_snowball_observer(p.id, &entity, flight)
                        .then(|| {
                            spawn_packet(entity.id, uuid, flight, p.version).map(|packet| (p.id, packet))
                        })
                        .flatten()
                })
            });
        let p = self.player_mut(owner);
        if !p.inventory.commit_plain_hand_unit(plan) {
            return false;
        }
        if modern {
            p.last_snowball_sequence = Some(sequence);
            p.block_ack = Some(p.block_ack.map_or(sequence, |prev| prev.max(sequence)));
        }
        p.last_activity = std::time::Instant::now();
        p.conn.send(&packet);
        if let Some((id, packet)) = observer {
            self.player_mut(id).conn.send(&packet);
            entity.observer = Some(id);
        }
        self.next_entity_id = entity.id.checked_add(1).unwrap_or(0);
        self.snowball_ready_tick = self.tick.saturating_add(u64::from(LIFETIME));
        self.snowball = Some(entity);
        true
    }

    pub(super) fn advance_local_snowball(&mut self) {
        let Some(mut entity) = self.snowball.take() else {
            return;
        };
        if self.local_snowball_actor(entity.owner, entity.region) {
            if self.tick <= entity.launch_tick {
                self.snowball = Some(entity);
                return;
            }
            if let FlightStep::Advance(flight) =
                entity.flight.step(|pos| self.local_snowball_air(&entity, pos))
            {
                if let Some(id) = entity.observer {
                    if !self.local_snowball_observer(id, &entity, flight) {
                        self.remove_local_snowball_from(id, entity.id);
                        entity.observer = None;
                    }
                }
                entity.flight = flight;
                let update = TeleportEntity {
                    entity_id: entity.id,
                    pos: flight.position(),
                    velocity: flight.velocity,
                    yaw: 0.0,
                    pitch: 0.0,
                    on_ground: false,
                };
                self.player_mut(entity.owner).conn.send(&update);
                if let Some(id) = entity.observer {
                    self.player_mut(id).conn.send(&update);
                }
                self.snowball = Some(entity);
                return;
            }
        }
        self.remove_local_snowball_from(entity.owner, entity.id);
        if let Some(id) = entity.observer {
            self.remove_local_snowball_from(id, entity.id);
        }
    }
}

#[cfg(test)]
#[test]
fn snowball_packet_uses_exact_object_mapping_on_all_protocols() {
    use morecore_protocol::Reader;
    use morecore_protocol::packets::{Clientbound, encode};
    let flight = SnowballFlight::new([0.75, 4.5, 0.5], [1.0, 0.0, 0.0]).unwrap();
    for (version, ty) in [
        (ProtocolVersion::V1_16_5, 78),
        (ProtocolVersion::V1_21_4, 113),
        (ProtocolVersion::V1_21_11, 120),
    ] {
        let spawn = spawn_packet(17, 1, flight, version).unwrap();
        let bytes = encode(&spawn, version).unwrap();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.varint().unwrap(), spawn.id(version).unwrap());
        assert_eq!(r.varint().unwrap(), 17);
        assert_eq!(r.uuid().unwrap(), 1);
        assert_eq!(r.varint().unwrap(), ty);
        let moved = TeleportEntity {
            entity_id: 17,
            pos: [2.25, 4.5, 0.5],
            velocity: [0.0; 3],
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        };
        let bytes = encode(&moved, version).unwrap();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.varint().unwrap(), moved.id(version).unwrap());
        assert_eq!(r.varint().unwrap(), 17);
        let removed = RemoveEntities { ids: vec![17] };
        let bytes = encode(&removed, version).unwrap();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.varint().unwrap(), removed.id(version).unwrap());
        assert_eq!(r.varint().unwrap(), 1);
        assert_eq!(r.varint().unwrap(), 17);
    }
}
