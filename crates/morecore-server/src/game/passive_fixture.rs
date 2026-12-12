//! One short-lived passive chicken in the volatile Overworld. Only manually requested,
//! validated one-block steps are modeled; ownership is global so it cannot be duplicated by
//! region changes. No autonomous movement or player interaction.

use morecore_protocol::packets::play::{RotateHead, SpawnEntity, SpawnKind, TeleportEntity};
use morecore_types::{BlockPos, ProtocolVersion};
use rustc_hash::FxHashSet;

use super::{PlayerId, player::Player};

const VIEWERS: usize = 256;
const VIEW_RADIUS_SQUARED: f64 = 32.0 * 32.0;
const TIME_TO_LIVE: u64 = 2_400;
const STEP_COOLDOWN: u64 = 10;
const MAX_STEP_DISTANCE: u32 = 8;
pub(super) const STEP_NAMES: &[&str] = &["north", "south", "west", "east"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    North,
    South,
    West,
    East,
}

impl Step {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "north" => Some(Self::North),
            "south" => Some(Self::South),
            "west" => Some(Self::West),
            "east" => Some(Self::East),
            _ => None,
        }
    }

    fn destination(self, from: BlockPos) -> BlockPos {
        let (x, z) = match self {
            Self::North => (0, -1),
            Self::South => (0, 1),
            Self::West => (-1, 0),
            Self::East => (1, 0),
        };
        BlockPos::new(from.x + x, from.y, from.z + z)
    }

    fn yaw(self) -> f32 {
        match self {
            Self::North => 180.0,
            Self::South => 0.0,
            Self::West => 90.0,
            Self::East => -90.0,
        }
    }
}

fn center(feet: BlockPos) -> [f64; 3] {
    [
        f64::from(feet.x) + 0.5,
        f64::from(feet.y),
        f64::from(feet.z) + 0.5,
    ]
}

pub(super) struct Chicken {
    pub id: i32,
    origin: BlockPos,
    feet: BlockPos,
    pos: [f64; 3],
    yaw: f32,
    next_step: u64,
    uuid: u128,
    canonical: u16,
    end_tick: u64,
    viewers: FxHashSet<PlayerId>,
}

impl Chicken {
    pub fn new(id: i32, feet: BlockPos, start: u64, canonical: u16) -> Self {
        Self {
            id,
            origin: feet,
            feet,
            pos: center(feet),
            yaw: 0.0,
            next_step: start,
            uuid: rand::random::<u128>().max(1),
            canonical,
            end_tick: start.saturating_add(TIME_TO_LIVE),
            viewers: FxHashSet::default(),
        }
    }

    pub fn expired(&self, now: u64) -> bool {
        now >= self.end_tick
    }

    /// The caller checks both floor/air columns without loading either chunk.
    pub fn plan_step(&self, step: Step, now: u64) -> Result<(BlockPos, BlockPos), &'static str> {
        if self.expired(now) {
            return Err("The passive chicken has expired.");
        }
        if now < self.next_step {
            return Err("Wait for the passive chicken's step cooldown.");
        }
        let to = step.destination(self.feet);
        if to.x.abs_diff(self.origin.x) + to.z.abs_diff(self.origin.z) > MAX_STEP_DISTANCE {
            return Err("The passive chicken cannot step farther from its spawn.");
        }
        Ok((self.feet, to))
    }

    pub fn commit_step(&mut self, to: BlockPos, step: Step, now: u64) {
        self.feet = to;
        self.pos = center(to);
        self.yaw = step.yaw();
        self.next_step = now.saturating_add(STEP_COOLDOWN);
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
            yaw: self.yaw,
            head_yaw: self.yaw,
            data: 0,
            velocity: [0.0; 3],
        })
    }

    /// The caller passes only players currently belonging to the Overworld.
    pub fn sync(&mut self, player: &mut Player, active: bool, moved: bool) {
        if !active
            || player.removed
            || player.conn.is_closed()
            || player.awaiting_teleport.is_some()
            || player.dimension_switch_pending
            || !player.view.sent.contains(&self.feet.chunk())
            || !self.in_range(player.pos)
        {
            self.leave(player);
        } else if self.viewers.contains(&player.id) {
            if moved {
                player.conn.send(&TeleportEntity {
                    entity_id: self.id,
                    pos: self.pos,
                    velocity: [0.0; 3],
                    yaw: self.yaw,
                    pitch: 0.0,
                    on_ground: true,
                });
                player.conn.send(&RotateHead {
                    entity_id: self.id,
                    head_yaw: self.yaw,
                });
            }
        } else {
            if self.viewers.len() >= VIEWERS {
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
    fn steps_respect_cooldown_anchor_and_angle_without_mutating_when_planned() {
        let feet = BlockPos::new(-1, 4, 2);
        let canonical = morecore_data::entity_type_by_name("chicken").unwrap();
        let mut chicken = Chicken::new(72, feet, 20, canonical);
        assert!(Step::parse("up").is_none());
        let (from, to) = chicken.plan_step(Step::West, 20).unwrap();
        assert_eq!((from, to), (feet, BlockPos::new(-2, 4, 2)));
        assert_eq!(chicken.pos, [-0.5, 4.0, 2.5]);
        chicken.commit_step(to, Step::West, 20);
        assert!(
            chicken
                .plan_step(Step::South, 29)
                .unwrap_err()
                .contains("cooldown")
        );
        let packet = chicken.spawn_packet(ProtocolVersion::V1_21_11).unwrap();
        assert_eq!(packet.pos, [-1.5, 4.0, 2.5]);
        assert_eq!((packet.yaw, packet.head_yaw), (90.0, 90.0));

        for i in 1..MAX_STEP_DISTANCE {
            let time = 20 + STEP_COOLDOWN * u64::from(i);
            let (_, to) = chicken.plan_step(Step::West, time).unwrap();
            chicken.commit_step(to, Step::West, time);
        }
        let time = 20 + STEP_COOLDOWN * u64::from(MAX_STEP_DISTANCE);
        assert!(
            chicken
                .plan_step(Step::South, time)
                .unwrap_err()
                .contains("farther")
        );
        assert!(chicken.plan_step(Step::East, time).is_ok());
        assert!(
            chicken
                .plan_step(Step::East, 2420)
                .unwrap_err()
                .contains("expired")
        );
    }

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
