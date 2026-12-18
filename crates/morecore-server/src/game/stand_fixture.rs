//! One stationary, owner-visible test stand. No collision, equipment, interaction or persistence.

use morecore_protocol::packets::play::{MetaValue, SetEntityData, SpawnEntity, SpawnKind, entity_data};
use morecore_types::{BlockPos, ProtocolVersion};

use super::PlayerId;

const RANGE_SQUARED: f64 = 32.0 * 32.0;
const TIME_TO_LIVE: u64 = 2_400;

pub(super) struct Stand {
    pub id: i32,
    pub owner: PlayerId,
    pub feet: BlockPos,
    pub visible: bool,
    pub arms: bool,
    pub base_plate: bool,
    sent_flags: u8,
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
            arms: false,
            base_plate: true,
            sent_flags: 0,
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

    /// On re-tracking the client has a fresh entity with the default flags.
    pub fn flags_update(&mut self, version: ProtocolVersion, fresh_spawn: bool) -> Option<SetEntityData> {
        if fresh_spawn {
            self.sent_flags = 0;
        }
        let flags = (u8::from(self.arms) << 2) | (u8::from(!self.base_plate) << 3);
        if self.sent_flags == flags {
            return None;
        }
        self.sent_flags = flags;
        Some(SetEntityData {
            entity_id: self.id,
            entries: vec![(entity_data::armor_stand_flags(version), MetaValue::Byte(flags))],
        })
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
    fn armor_stand_arms_wire_flags_only_on_change_and_retracking() {
        for (version, packet_id, index) in [
            (ProtocolVersion::V1_16_5, 0x44, 14),
            (ProtocolVersion::V1_21_4, 0x5d, 15),
            (ProtocolVersion::V1_21_11, 0x61, 15),
        ] {
            let mut stand = Stand::new(73, 1, BlockPos::new(0, 4, 0), 30, 0);
            assert!(stand.flags_update(version, true).is_none());
            stand.arms = true;
            for fresh in [false, true] {
                let state = stand.flags_update(version, fresh).unwrap();
                assert_eq!(state.id(version), Some(packet_id));
                let mut wire = Vec::new();
                state.encode_body(&mut wire, version).unwrap();
                assert_eq!(wire, [73, index, 0, 4, 0xff]);
                assert!(stand.flags_update(version, false).is_none());
            }
            stand.arms = false;
            let state = stand.flags_update(version, false).unwrap();
            let mut wire = Vec::new();
            state.encode_body(&mut wire, version).unwrap();
            assert_eq!(wire, [73, index, 0, 0, 0xff]);
            assert!(stand.flags_update(version, true).is_none());
        }
    }

    #[test]
    fn armor_stand_base_plate_is_independent_and_survives_retracking() {
        for version in [
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            ProtocolVersion::V1_21_11,
        ] {
            let mut stand = Stand::new(73, 1, BlockPos::new(0, 4, 0), 30, 0);
            let flags = |stand: &mut Stand, fresh| {
                let packet = stand.flags_update(version, fresh)?;
                let mut wire = Vec::new();
                packet.encode_body(&mut wire, version).unwrap();
                wire.get(3).copied()
            };
            assert_eq!(flags(&mut stand, true), None);
            stand.base_plate = false;
            assert_eq!(flags(&mut stand, false), Some(8));
            stand.arms = true;
            assert_eq!(flags(&mut stand, false), Some(12));
            assert_eq!(flags(&mut stand, true), Some(12));
            assert_eq!(flags(&mut stand, false), None);
            stand.arms = false;
            assert_eq!(flags(&mut stand, false), Some(8));
            stand.base_plate = true;
            assert_eq!(flags(&mut stand, false), Some(0));
            assert_eq!(flags(&mut stand, true), None);
        }
    }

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
