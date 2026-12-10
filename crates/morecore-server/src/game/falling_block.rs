//! Dedicated ordinary falling entities. Scheduling is internal/test-only.
//! Only the coordinator may admit; subsequent steps are region-owned.

use morecore_data::BlockState;
use morecore_protocol::packets::play::{FallingBlockAppearance, RemoveEntities, TeleportEntity};
use morecore_types::{BlockPos, ChunkPos, ProtocolVersion};
use morecore_world::gravity::{GravityFlight, GravityIntent, GravityStep};
use rustc_hash::FxHashSet;

use super::broadcast::Frames;
use super::player::Player;
use super::region::Region;
use super::regions::SectionPos;
use super::{PlayerId, Shared};

pub(super) const FLIGHTS_PER_SERVER: usize = 128;
const ADMIT_PER_REGION: usize = 32;

pub(super) struct FallingBlock {
    id: i32,
    uuid: u128,
    column: ChunkPos,
    state: BlockState,
    flight: GravityFlight,
    viewers: FxHashSet<PlayerId>,
}

impl FallingBlock {
    pub(super) fn chunk(&self) -> ChunkPos {
        self.column
    }

    fn appearance(&self) -> FallingBlockAppearance {
        FallingBlockAppearance {
            entity_id: self.id,
            uuid: self.uuid,
            pos: self.flight.position(),
            velocity: [0.0, self.flight.velocity_y(), 0.0],
            state: self.state.0,
        }
    }

    pub(super) fn forget_viewer(&mut self, player: &mut Player) {
        if self.viewers.remove(&player.id) {
            player.conn.send(&RemoveEntities { ids: vec![self.id] });
        }
    }

    fn track(&mut self, ctx: &Shared<'_>, players: &mut [Player], moved: bool) {
        let appearance = self.appearance();
        let movement = moved.then_some(TeleportEntity {
            entity_id: self.id,
            pos: appearance.pos,
            velocity: appearance.velocity,
            yaw: 0.0,
            pitch: 0.0,
            on_ground: false,
        });
        let mut moves = movement.as_ref().map(|packet| Frames::new(packet, ctx.encoder));
        for p in players {
            let visible = !p.removed
                && !p.conn.is_closed()
                && p.awaiting_teleport.is_none()
                && !p.dimension_switch_pending
                && p.view.sent.contains(&self.column)
                && (p.version != ProtocolVersion::V1_16_5 || (0.0..256.0).contains(&appearance.pos[1]));
            if !visible {
                self.forget_viewer(p);
            } else if self.viewers.contains(&p.id) {
                if let Some(frame) = moves.as_mut().and_then(|packets| packets.get(p.version)) {
                    p.conn.send_frame(frame);
                }
            } else if let Ok(spawn) = appearance.packet(p.version) {
                // Reserve exact removal bookkeeping before sending a spawn.
                if self.viewers.try_reserve(1).is_ok() {
                    self.viewers.insert(p.id);
                    p.conn.send(&spawn);
                }
            }
        }
    }
}

fn cell_clear(at: BlockPos, players: &[Player], mut other_flights: impl Iterator<Item = [f64; 3]>) -> bool {
    fn overlaps(at: BlockPos, [x, y, z]: [f64; 3], radius: f64, height: f64) -> bool {
        let [cx, cy, cz] = [f64::from(at.x), f64::from(at.y), f64::from(at.z)];
        x + radius > cx
            && x - radius < cx + 1.0
            && z + radius > cz
            && z - radius < cz + 1.0
            && y + height > cy
            && y < cy + 1.0
    }

    // Standing bounds are conservative for sneaking and other smaller poses.
    !players
        .iter()
        .any(|p| !p.removed && overlaps(at, p.pos, 0.3, 1.8))
        && !other_flights.any(|pos| overlaps(at, pos, f64::from(0.98_f32) * 0.5, f64::from(0.98_f32)))
}

/// A neighboring region must not be able to move a player across a block
/// edge while this owner decides clearance. Claim adjacent chunks at edge
/// columns (including the diagonal), otherwise defer until ownership resolves.
fn clearance_owned(region: &Region, pos: BlockPos) -> bool {
    let edge = |coord: i32| match coord.rem_euclid(16) {
        0 => -1,
        15 => 1,
        _ => 0,
    };
    [0, edge(pos.x)].into_iter().all(|dx| {
        [0, edge(pos.z)]
            .into_iter()
            .all(|dz| region.may_use(BlockPos::new(pos.x + dx, pos.y, pos.z + dz).chunk()))
    })
}

impl Region {
    /// Apply a small cap to cross-thread notifications in this dormant mode.
    /// Full budgets leave blocks untouched rather than evict deadlines or presume gravity.
    pub(super) fn notify_gravity_changes(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        const EVENTS_PER_REGION_TICK: u8 = 32;
        let (tick, used) = &mut self.gravity_notification_budget;
        if *tick != ctx.tick {
            (*tick, *used) = (ctx.tick, 0);
        }
        let count = usize::from(EVENTS_PER_REGION_TICK - *used).min(changes.len());
        *used += count as u8;
        self.tasks.extend(changes.iter().take(count).map(|&(pos, _)| {
            super::region::GlobalTask::GravityChanged {
                dimension: ctx.world.dimension,
                pos,
                tick: ctx.tick,
            }
        }));
    }

    /// The caller reserves a unique protocol ID on the coordinator before
    /// entering. If validation or capacity fails, the source is unchanged.
    pub(super) fn admit_falling_block(
        &mut self,
        ctx: &Shared<'_>,
        intent: GravityIntent,
        id: i32,
        uuid: u128,
    ) -> bool {
        let source = intent.source;
        let column = source.chunk();
        if ctx.config.persistent_world
            || ctx.config.pregen_only
            || source.x.unsigned_abs() >= 29_999_984
            || source.z.unsigned_abs() >= 29_999_984
            || intent.due > ctx.tick
            || id <= 0
            || uuid == 0
            || self.falling_blocks.len() >= ADMIT_PER_REGION
            || !clearance_owned(self, source)
            || !self.can_change_block(source, ctx)
        {
            return false;
        }
        let Some(start) = intent.revalidate(
            ctx.world.min_y(),
            ctx.world.max_y(),
            |pos| self.chunks.loaded_terrain_block(pos),
            |pos| {
                cell_clear(
                    pos,
                    &self.players,
                    self.falling_blocks.iter().map(|e| e.flight.position()),
                )
            },
        ) else {
            return false;
        };
        let Some(flight) = GravityFlight::from_start(start) else {
            return false;
        };
        let entity = FallingBlock {
            id,
            uuid,
            column,
            state: start.source_state,
            flight,
            viewers: FxHashSet::default(),
        };
        if self.falling_blocks.try_reserve(1).is_err() {
            return false;
        }
        // No interleaving under this exclusive region borrow. Push cannot allocate
        // after reserve; all potentially refusing checks precede source removal.
        if !self.change_blocks(ctx, &[(source, BlockState::AIR)], None) {
            return false;
        }
        self.sections.add_ref(SectionPos::of(column));
        self.chunks.add_viewer(column); // Retain already-loaded terrain for this flight.
        self.falling_blocks.push(entity);
        true
    }

    pub(super) fn tick_falling_blocks(&mut self, ctx: &Shared<'_>) {
        if ctx.config.persistent_world || ctx.config.pregen_only {
            return;
        }
        let mut index = 0;
        while index < self.falling_blocks.len() {
            let entity = &self.falling_blocks[index];
            let column = entity.column;
            let [x, y, z] = entity.flight.position().map(|value| value.floor() as i32);
            let plan = if clearance_owned(self, BlockPos::new(x, y, z)) {
                entity.flight.step(
                    ctx.world.min_y(),
                    ctx.world.max_y(),
                    |pos| self.chunks.loaded_terrain_block(pos),
                    |pos| {
                        cell_clear(
                            pos,
                            &self.players,
                            self.falling_blocks
                                .iter()
                                .enumerate()
                                .filter(|(i, e)| *i != index && e.column == column)
                                .map(|(_, e)| e.flight.position()),
                        )
                    },
                )
            } else {
                GravityStep::Deferred
            };
            let mut moved = false;
            match plan {
                GravityStep::Land { target, state, .. } => {
                    // Same exclusive owner/loaded read set; a refused terrain
                    // write may never consume the flight.
                    if self.change_blocks(ctx, &[(target, state)], None) {
                        let entity = self.falling_blocks.swap_remove(index);
                        self.sections.remove_ref(SectionPos::of(column));
                        self.chunks.remove_viewer(column, ctx.tick);
                        for id in entity.viewers {
                            if let Some(i) = self.player_index(id) {
                                self.players[i]
                                    .conn
                                    .send(&RemoveEntities { ids: vec![entity.id] });
                            }
                        }
                        continue;
                    }
                }
                GravityStep::Move { next, .. } => {
                    self.falling_blocks[index].flight = next;
                    moved = true;
                }
                GravityStep::Deferred => {}
            }
            self.falling_blocks[index].track(ctx, &mut self.players, moved);
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
    use crate::game::{
        regions::{RegionData, Regionizer},
        world::WorldInfo,
    };
    use morecore_protocol::frame::FrameEncoder;
    use morecore_world::FlatSettings;
    use std::path::Path;

    #[test]
    fn falling_entity_admission_is_atomic_and_unsupported_terrain_does_not_consume_it() {
        let core = CoreFile::default();
        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let source = BlockPos::new(8, 67, 8);
        let floor = BlockPos::new(8, 64, 8);
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(source.chunk()));
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();
        let sand = BlockState::parse("sand").unwrap();
        let stone = BlockState::parse("stone").unwrap();
        let slab = BlockState::parse("stone_slab").unwrap();
        let intent = GravityIntent {
            source,
            expected: sand,
            due: 2,
        };
        assert!(!region.admit_falling_block(&tick(2), intent, 1, 200));
        for y in 65..=68 {
            region
                .set_block(BlockPos::new(8, y, 8), BlockState::AIR, &tick(1))
                .unwrap();
        }
        region.set_block(source, sand, &tick(1)).unwrap();
        region.set_block(floor, slab, &tick(1)).unwrap();
        assert!(!region.admit_falling_block(&tick(1), intent, 1, 200));
        assert!(!region.admit_falling_block(&tick(2), intent, 0, 200));
        assert_eq!(region.chunks.block(source), Some(sand));
        assert!(region.admit_falling_block(&tick(2), intent, 1, 200));
        assert!(!region.admit_falling_block(&tick(2), intent, 2, 201));
        assert!(region.chunks.block(source).unwrap().is_air());
        for t in 3..30 {
            region.tick_falling_blocks(&tick(t));
        }
        assert_eq!(region.falling_blocks.len(), 1);
        assert_eq!(region.chunks.block(floor), Some(slab));
        let position = region.falling_blocks[0].flight.position();
        region.tick_falling_blocks(&tick(30));
        assert_eq!(region.falling_blocks[0].flight.position(), position);
        region.set_block(floor, stone, &tick(31)).unwrap();
        for t in 31..40 {
            region.tick_falling_blocks(&tick(t));
        }
        assert!(region.falling_blocks.is_empty());
        assert_eq!(region.chunks.block(BlockPos::new(8, 65, 8)), Some(sand));
        assert_eq!(region.chunks.block(floor), Some(stone));
        assert!(region.chunks.block(source).unwrap().is_air());
    }

    #[test]
    fn falling_entities_keep_ids_motion_and_viewers_through_section_migration() {
        let make = |id, x| {
            let state = BlockState::parse("red_sand").unwrap();
            let source = BlockPos::new(x, 68, 0);
            let start = morecore_world::gravity::GravityStart {
                source,
                source_state: state,
                below: BlockPos::new(x, 67, 0),
                below_state: BlockState::AIR,
            };
            let flight = GravityFlight::from_start(start).unwrap();
            let GravityStep::Move { next, .. } = flight.step(-64, 319, |_| Some(BlockState::AIR), |_| true)
            else {
                panic!("ordinary unobstructed falling block should move")
            };
            FallingBlock {
                id,
                uuid: id as u128 + 100,
                column: source.chunk(),
                state,
                flight: next,
                viewers: [101, 105].into_iter().collect(),
            }
        };
        let mut region = Region::default();
        region.falling_blocks.extend([make(1, 2), make(2, 256)]);
        let moved = region.split_off(
            &[SectionPos::of(ChunkPos::new(16, 0))].into_iter().collect(),
            None,
        );
        assert_eq!(
            region.falling_blocks.iter().map(|e| e.id).collect::<Vec<_>>(),
            [1]
        );
        assert_eq!(moved.falling_blocks.iter().map(|e| e.id).collect::<Vec<_>>(), [2]);
        region.absorb(moved);
        for (i, entity) in region.falling_blocks.iter().enumerate() {
            assert_eq!(entity.id, i as i32 + 1);
            assert_eq!(entity.uuid, i as u128 + 101);
            assert_eq!(entity.flight.velocity_y(), -0.0392);
            assert_eq!(entity.viewers, [101, 105].into_iter().collect());
        }
    }
}
