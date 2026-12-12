//! One stationary, owner-visible test stand. No collision, equipment, interaction or persistence.

use morecore_protocol::packets::play::{SpawnEntity, SpawnKind};
use morecore_types::{BlockPos, ProtocolVersion};

use super::PlayerId;

const RANGE_SQUARED: f64 = 32.0 * 32.0;
const TIME_TO_LIVE: u64 = 2_400;

pub(super) struct Stand {
    pub id: i32,
    pub owner: PlayerId,
    pub feet: BlockPos,
    pub visible: bool,
    uuid: u128,
    yaw: f32,
    end_tick: u64,
    entity_type: u16,
}

impl Stand {
    pub fn new(id: i32, owner: PlayerId, feet: BlockPos, start: u64, entity_type: u16) -> Self {
        Self {
            id,
            owner,
            feet,
            visible: false,
            uuid: rand::random::<u128>().max(1),
            yaw: 90.0,
            end_tick: start.saturating_add(TIME_TO_LIVE),
            entity_type,
        }
    }

    pub fn expired(&self, tick: u64) -> bool {
        tick >= self.end_tick
    }

    fn pos(&self) -> [f64; 3] {
        [
            f64::from(self.feet.x) + 0.5,
            f64::from(self.feet.y),
            f64::from(self.feet.z) + 0.5,
        ]
    }

    pub fn nearby(&self, viewer: [f64; 3]) -> bool {
        self.pos()
            .into_iter()
            .zip(viewer)
            .map(|(a, b)| (a - b).powi(2))
            .sum::<f64>()
            <= RANGE_SQUARED
    }

    pub fn spawn(&self, version: ProtocolVersion) -> Option<SpawnEntity> {
        let entity_type = i32::from(morecore_data::remap::entity_type(version, self.entity_type)?);
        Some(SpawnEntity {
            entity_id: self.id,
            uuid: self.uuid,
            entity_type,
            kind: SpawnKind::Living,
            pos: self.pos(),
            pitch: 0.0,
            yaw: self.yaw,
            head_yaw: self.yaw,
            data: 0,
            velocity: [0.0; 3],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_protocol::packets::Clientbound;

    #[test]
    fn armor_stand_has_canonical_stationary_spawn_layout_and_fixed_lifetime() {
        let mut stand = Stand::new(
            73,
            1,
            BlockPos::new(-1, 4, 2),
            30,
            morecore_data::entity_type_by_name("armor_stand").unwrap(),
        );
        stand.uuid = 0x1234_5678_9abc_4def_8123_4567_89ab_cdef;
        assert_eq!(stand.owner, 1);
        assert!(!stand.visible);
        assert!(stand.nearby([-0.5 + 32.0, 4.0, 2.5]));
        assert!(!stand.nearby([-0.5 + 32.01, 4.0, 2.5]));
        assert!(!stand.nearby([f64::NAN, 4.0, 2.5]));
        assert!(!stand.expired(2429));
        assert!(stand.expired(2430));
        for (version, packet_id, entity_type, raw) in [
            (
                ProtocolVersion::V1_16_5,
                0x02,
                1,
                "49123456789abc4def8123456789abcdef01bfe000000000000040100000000000004004000000000000400040000000000000",
            ),
            (
                ProtocolVersion::V1_21_4,
                0x01,
                5,
                "49123456789abc4def8123456789abcdef05bfe00000000000004010000000000000400400000000000000404000000000000000",
            ),
            (
                ProtocolVersion::V1_21_11,
                0x01,
                5,
                "49123456789abc4def8123456789abcdef05bfe0000000000000401000000000000040040000000000000000404000",
            ),
        ] {
            let spawn = stand.spawn(version).unwrap();
            assert_eq!(spawn.id(version), Some(packet_id));
            assert_eq!(spawn.entity_type, entity_type);
            let mut body = Vec::new();
            spawn.encode_body(&mut body, version).unwrap();
            let expected: Vec<_> = (0..raw.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&raw[i..i + 2], 16).unwrap())
                .collect();
            assert_eq!(body, expected, "{version:?}");
        }
    }
}
