//! The first passive entity: one static, short-lived chicken in the volatile Overworld.
//! Ownership is global so region changes cannot duplicate it. No movement or interaction is
//! modeled; only the lifecycle and version-aware, chunk-scoped visibility are implemented.

use morecore_protocol::packets::play::{SpawnEntity, SpawnKind};
use morecore_types::{BlockPos, ProtocolVersion};
use rustc_hash::FxHashSet;

use super::{PlayerId, player::Player};

const VIEWERS: usize = 256;
const VIEW_RADIUS_SQUARED: f64 = 32.0 * 32.0;
const TIME_TO_LIVE: u64 = 2_400;

pub(super) struct Chicken {
    pub id: i32,
    feet: BlockPos,
    pos: [f64; 3],
    uuid: u128,
    canonical: u16,
    end_tick: u64,
    viewers: FxHashSet<PlayerId>,
}

impl Chicken {
    pub fn new(id: i32, feet: BlockPos, start: u64, canonical: u16) -> Self {
        Self {
            id,
            feet,
            pos: [
                f64::from(feet.x) + 0.5,
                f64::from(feet.y),
                f64::from(feet.z) + 0.5,
            ],
            uuid: rand::random::<u128>().max(1),
            canonical,
            end_tick: start.saturating_add(TIME_TO_LIVE),
            viewers: FxHashSet::default(),
        }
    }

    pub fn expired(&self, now: u64) -> bool {
        now >= self.end_tick
    }

    pub fn forget(&mut self, player: PlayerId) -> bool {
        self.viewers.remove(&player)
    }

    pub fn leave(&mut self, player: &mut Player) {
        if self.forget(player.id) && !player.conn.is_closed() {
            player.conn.send_remove_entity(self.id);
        }
    }

    fn in_range(&self, viewer: [f64; 3]) -> bool {
        (0..3).map(|i| (viewer[i] - self.pos[i]).powi(2)).sum::<f64>() <= VIEW_RADIUS_SQUARED
    }

    fn spawn_packet(&self, version: ProtocolVersion) -> Option<SpawnEntity> {
        Some(SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid,
            entity_type: i32::from(morecore_data::remap::entity_type(version, self.canonical)?),
            kind: SpawnKind::Living,
            pos: self.pos,
            pitch: 0.0,
            yaw: 0.0,
            head_yaw: 0.0,
            data: 0,
            velocity: [0.0; 3],
        })
    }

    /// The caller passes only players currently belonging to the Overworld.
    pub fn sync(&mut self, player: &mut Player, active: bool) {
        if !active
            || player.removed
            || player.conn.is_closed()
            || player.awaiting_teleport.is_some()
            || player.dimension_switch_pending
            || !player.view.sent.contains(&self.feet.chunk())
            || !self.in_range(player.pos)
        {
            self.leave(player);
        } else {
            if self.viewers.len() >= VIEWERS || self.viewers.contains(&player.id) {
                return;
            }
            if let Some(spawn) = self.spawn_packet(player.version) {
                self.viewers.insert(player.id);
                player.conn.send(&spawn);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_fixed_chicken_has_versioned_type_range_and_bounded_lifetime() {
        let feet = BlockPos::new(-1, 4, 2);
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let chicken = Chicken::new(72, feet, 20, canonical);
        assert!(chicken.in_range([31.5, 4.0, 2.5]));
        assert!(!chicken.in_range([31.501, 4.0, 2.5]));
        assert!(!chicken.in_range([-0.5, f64::NAN, 2.5]));
        assert!(!chicken.expired(2419));
        assert!(chicken.expired(2420));
        for (version, ty) in [
            (ProtocolVersion::V1_16_5, 9),
            (ProtocolVersion::V1_21_4, 25),
            (ProtocolVersion::V1_21_11, 26),
        ] {
            let packet = chicken.spawn_packet(version).unwrap();
            assert_eq!(packet.entity_type, ty);
            assert_eq!(packet.entity_id, 72);
            assert_eq!(packet.kind, SpawnKind::Living);
            assert_eq!(packet.pos, [-0.5, 4.0, 2.5]);
        }
    }
}
