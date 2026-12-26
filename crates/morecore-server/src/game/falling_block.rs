//! Dedicated ordinary falling entities. Scheduling is internal/test-only.
//! Only the coordinator may admit; subsequent steps are region-owned.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::{FallingBlockAppearance, ItemStack, RemoveEntities, TeleportEntity};
use morecore_types::{BlockPos, ChunkPos, GameMode, ProtocolVersion};
use morecore_world::gravity::{GravityFlight, GravityIntent, GravityStep, is_concrete_powder};
use rustc_hash::FxHashSet;

use super::block::{
    concrete_contact::{CONTACT_FACES, free_source, harden},
    holds_water,
};
use super::broadcast::Frames;
use super::ground_item::GroundItem;
use super::player::Player;
use super::region::{GROUND_ITEM_ADMISSION, Region};
use super::regions::SectionPos;
use super::{PlayerId, Shared};

pub(super) const FLIGHTS_PER_SERVER: usize = 128;
const BLOCKED_RECOVERY_TICKS: u64 = 80;

pub(super) struct FallingBlock {
    id: i32,
    uuid: u128,
    column: ChunkPos,
    state: BlockState,
    item_id: u16,
    flight: GravityFlight,
    blocked_since: Option<u64>,
    viewers: FxHashSet<PlayerId>,
}

impl FallingBlock {
    pub(super) fn origin(&self) -> BlockPos {
        self.flight.origin()
    }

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

    // Standing bounds are conservative for collidable players, but a
    // spectator has no collision and must not obstruct the shared world.
    !players
        .iter()
        .any(|p| !p.removed && p.game_mode != GameMode::Spectator && overlaps(at, p.pos, 0.3, 1.8))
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

/// A powder flight may use only proved dry, same-column-chunk terrain.
fn dry_neighborhood(pos: BlockPos, read: impl Fn(BlockPos) -> Option<BlockState>) -> bool {
    CONTACT_FACES.into_iter().all(|face| {
        let neighbor = pos.relative(face);
        neighbor.chunk() == pos.chunk()
            && read(neighbor).is_some_and(|state| {
                state.is_valid() && !matches!(state.block().name, "water" | "lava") && !holds_water(state)
            })
    })
}

/// A swept, entity-clear air cell may harden beside an exact known source.
fn contact_product(
    pos: BlockPos,
    powder: BlockState,
    read: impl Fn(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !CONTACT_FACES.into_iter().all(|face| {
        let neighbor = pos.relative(face);
        neighbor.chunk() == pos.chunk()
            && read(neighbor).is_some_and(|state| {
                state.is_valid()
                    && (free_source(state)
                        || (!matches!(state.block().name, "water" | "lava") && !holds_water(state)))
            })
    }) {
        return None;
    }
    harden(pos, powder, None, read)
}

// A falling powder uses its ordinary, already-authoritative sweep. A
// contact may finalize in a swept air cell, never replacing the source.
// Retain the same transactional Land path and existing reservation.
fn powder_step(
    plan: GravityStep,
    powder: BlockState,
    highest_contact_y: i32,
    allow_contact: bool,
    read: impl Fn(BlockPos) -> Option<BlockState>,
) -> GravityStep {
    let reads = match &plan {
        GravityStep::Move { reads, .. } | GravityStep::Land { reads, .. } => reads,
        GravityStep::Deferred => return plan,
    };
    if allow_contact {
        for &(pos, existing) in reads {
            if pos.y <= highest_contact_y
                && existing.is_air()
                && let Some(state) = contact_product(pos, powder, &read)
            {
                return GravityStep::Land {
                    target: pos,
                    state,
                    reads: reads.clone(),
                };
            }
            if !dry_neighborhood(pos, &read) {
                // Refuse the first unsupported contact, rather than leap
                // past it to a known source lower in the same sweep.
                return GravityStep::Deferred;
            }
        }
        plan
    } else if reads.iter().all(|&(pos, _)| dry_neighborhood(pos, &read)) {
        plan
    } else {
        GravityStep::Deferred
    }
}

impl Region {
    pub(super) fn notify_gravity_changes(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        self.notify_gravity_rechecks(ctx, changes.iter().map(|&(pos, _)| pos));
    }

    /// Cap cross-thread notifications; the coordinator re-reads only owned loaded terrain.
    /// Full budgets leave blocks untouched rather than evict deadlines or presume gravity.
    fn notify_gravity_rechecks(&mut self, ctx: &Shared<'_>, positions: impl Iterator<Item = BlockPos>) {
        const EVENTS_PER_REGION_TICK: u8 = 32;
        if ctx.config.persistent_world || ctx.config.pregen_only || !ctx.config.gravity_integration {
            return;
        }
        let (tick, used) = &mut self.gravity_notification_budget;
        if *tick != ctx.tick {
            (*tick, *used) = (ctx.tick, 0);
        }
        for pos in positions.take(usize::from(EVENTS_PER_REGION_TICK - *used)) {
            *used += 1;
            self.tasks.push(super::region::GlobalTask::GravityChanged {
                dimension: ctx.world.dimension,
                pos,
                tick: ctx.tick,
            });
        }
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
            || self.drop_slot_count() >= GROUND_ITEM_ADMISSION
            || !clearance_owned(self, source)
            || !self.can_change_block(source, ctx)
        {
            return false;
        }
        let Some(start) = intent.revalidate_with_water_sources(
            ctx.world.min_y(),
            ctx.world.max_y(),
            ctx.config.falling_water_sources,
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
        if is_concrete_powder(start.source_state) {
            let read = |pos| self.chunks.loaded_terrain_block(pos);
            let above = source.relative(morecore_types::Direction::Up);
            if !ctx.config.falling_concrete_powder
                || !dry_neighborhood(source, read)
                || !dry_neighborhood(start.below, read)
                || read(above).is_none_or(is_concrete_powder)
                || self.falling_blocks.iter().any(|e| {
                    let other = e.origin();
                    other.x == source.x && other.z == source.z
                })
            {
                return false;
            }
        }
        let Some(flight) =
            GravityFlight::from_start_with_water_sources(start, ctx.config.falling_water_sources)
        else {
            return false;
        };
        let Some(item_id) = item_by_name(start.source_state.block().name) else {
            return false;
        };
        let entity = FallingBlock {
            id,
            uuid,
            column,
            state: start.source_state,
            item_id,
            flight,
            blocked_since: None,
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
                entity.flight.step_with_water_sources(
                    ctx.world.min_y(),
                    ctx.world.max_y(),
                    ctx.config.falling_water_sources,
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
            let plan = if is_concrete_powder(entity.state) {
                powder_step(
                    plan,
                    entity.state,
                    y,
                    ctx.config.falling_powder_water_contact,
                    |p| self.chunks.loaded_terrain_block(p),
                )
            } else {
                plan
            };
            let mut moved = false;
            match plan {
                GravityStep::Land { target, state, .. } => {
                    // Temporarily release this flight's origin reservation; when
                    // support returned before movement, that origin can be the
                    // landing cell. A rejected write restores the exact entry.
                    let entity = self.falling_blocks.swap_remove(index);
                    if self.change_blocks(ctx, &[(target, state)], None) {
                        self.finish_falling_block(ctx, entity);
                        continue;
                    }
                    self.falling_blocks.push(entity);
                    let end = self.falling_blocks.len() - 1;
                    self.falling_blocks.swap(index, end);
                }
                GravityStep::Move { next, .. } => {
                    self.falling_blocks[index].flight = next;
                    self.falling_blocks[index].blocked_since = None;
                    moved = true;
                }
                GravityStep::Deferred => {}
            }
            if !moved {
                let since = *self.falling_blocks[index].blocked_since.get_or_insert(ctx.tick);
                if ctx.tick.saturating_sub(since) >= BLOCKED_RECOVERY_TICKS
                    && self.recover_falling_block(ctx, index)
                {
                    continue;
                }
            }
            self.falling_blocks[index].track(ctx, &mut self.players, moved);
            index += 1;
        }
    }

    fn finish_falling_block(&mut self, ctx: &Shared<'_>, entity: FallingBlock) {
        // A scheduled upper layer can fail while this flight still intersects
        // its source cell. A lower landing only reports a terrain change at
        // the landing cell, not at the now-clear source. Revisit the source
        // and its immediate neighbor after either landing or item recovery.
        self.notify_gravity_rechecks(ctx, std::iter::once(entity.origin()));
        self.sections.remove_ref(SectionPos::of(entity.column));
        self.chunks.remove_viewer(entity.column, ctx.tick);
        for id in entity.viewers {
            if let Some(i) = self.player_index(id) {
                self.players[i]
                    .conn
                    .send(&RemoveEntities { ids: vec![entity.id] });
            }
        }
    }

    fn recover_falling_block(&mut self, ctx: &Shared<'_>, index: usize) -> bool {
        let entity = &self.falling_blocks[index];
        let source = entity.origin();
        // Source air was reserved at admission, is pinned, and never needs
        // a terrain write. Static items may coexist with a player at source
        // and won't fall into a newly opened void. Normal pickup rules apply.
        if !self.may_use(entity.column)
            || !self
                .chunks
                .loaded_terrain_block(source)
                .is_some_and(BlockState::is_air)
        {
            return false;
        }
        let Some(drop) = GroundItem::new(
            entity.id,
            entity.uuid,
            [
                f64::from(source.x) + 0.5,
                f64::from(source.y) + 0.125,
                f64::from(source.z) + 0.5,
            ],
            ItemStack::new(entity.item_id, 1),
            ctx.tick,
            ctx.world.min_y(),
            ctx.world.max_y(),
        ) else {
            return false;
        };
        if self.ground_items.try_reserve(1).is_err() {
            return false;
        }
        let entity = self.falling_blocks.swap_remove(index);
        // Preserve the section reference through this one-for-one transition.
        // Removal is queued now; the normal item tracker spawns on its next tick.
        self.add_ground_item(drop);
        self.finish_falling_block(ctx, entity);
        true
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
    fn falling_powder_water_contact_finalizes_only_matching_clear_air() {
        let p = BlockPos::new(4, 8, 4);
        let wet = p.relative(morecore_types::Direction::East);
        let powder = BlockState::default_of("lime_concrete_powder").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let read = |q| Some(if q == wet { water } else { BlockState::AIR });
        let plan = |target, existing| GravityStep::Land {
            target,
            state: powder,
            reads: vec![(target, existing)],
        };
        assert!(matches!(
            powder_step(plan(p, BlockState::AIR), powder, p.y, true, read),
            GravityStep::Land { target, state, .. } if target == p && state.block().name == "lime_concrete"
        ));
        assert_eq!(
            powder_step(plan(p, BlockState::AIR), powder, p.y, false, read),
            GravityStep::Deferred
        );
        assert_eq!(
            powder_step(plan(p, BlockState::AIR), powder, p.y - 1, true, read),
            GravityStep::Deferred
        );
        assert_eq!(
            powder_step(plan(p, water), powder, p.y, true, read),
            GravityStep::Deferred
        );
        assert_eq!(
            contact_product(p, powder, |q| Some(if q == wet {
                flowing
            } else {
                BlockState::AIR
            })),
            None
        );
        assert_eq!(
            contact_product(p, powder, |q| (q != wet).then_some(BlockState::AIR)),
            None
        );
    }

    #[test]
    fn powder_refuses_wet_unknown_and_chunk_edge_neighborhoods() {
        let pos = BlockPos::new(4, 8, 4);
        let side = pos.relative(morecore_types::Direction::East);
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        assert!(dry_neighborhood(pos, |_| Some(BlockState::AIR)));
        for state in [
            wet,
            BlockState::parse("water[level=3]").unwrap(),
            BlockState::parse("lava[level=0]").unwrap(),
        ] {
            assert!(!dry_neighborhood(pos, |p| Some(if p == side {
                state
            } else {
                BlockState::AIR
            })));
        }
        assert!(!dry_neighborhood(pos, |p| (p != side).then_some(BlockState::AIR)));
        assert!(!dry_neighborhood(BlockPos::new(0, 8, 4), |_| Some(
            BlockState::AIR
        )));
    }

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
    fn blocked_flights_convert_exactly_once_even_when_all_local_slots_are_reserved() {
        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &CoreFile::default()).unwrap();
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
        let other = BlockPos::new(10, 67, 8);
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(source.chunk()));
        regions.resolve(0);
        let r = regions.get_mut(id).unwrap();
        let sand = BlockState::parse("sand").unwrap();
        let gravel = BlockState::parse("gravel").unwrap();
        let slab = BlockState::parse("stone_slab").unwrap();
        let stone = BlockState::parse("stone").unwrap();
        for (pos, state) in [(source, sand), (other, gravel)] {
            r.set_block(pos, state, &tick(1)).unwrap();
            r.set_block(
                pos.relative(morecore_types::Direction::Down),
                BlockState::AIR,
                &tick(1),
            )
            .unwrap();
            r.set_block(BlockPos::new(pos.x, 65, pos.z), slab, &tick(1))
                .unwrap();
        }
        let count = GROUND_ITEM_ADMISSION - 2;
        for slot in 0..count {
            let item = GroundItem::new(
                slot as i32 + 100,
                slot as u128 + 1000,
                [8.5, 68.125, 8.5],
                ItemStack::new(item_by_name("stone").unwrap(), 1),
                1,
                world.min_y(),
                world.max_y(),
            )
            .unwrap();
            r.add_ground_item(item);
        }
        for (pos, state, id) in [(source, sand, 1), (other, gravel, 2)] {
            assert!(r.admit_falling_block(
                &tick(2),
                GravityIntent {
                    source: pos,
                    expected: state,
                    due: 2
                },
                id,
                id as u128 + 20
            ));
        }
        assert_eq!(r.drop_slot_count(), GROUND_ITEM_ADMISSION);
        let third = BlockPos::new(12, 67, 8);
        assert!(r.set_block(third, sand, &tick(2)).is_some());
        assert!(
            r.set_block(BlockPos::new(12, 66, 8), BlockState::AIR, &tick(2))
                .is_some()
        );
        assert!(!r.admit_falling_block(
            &tick(3),
            GravityIntent {
                source: third,
                expected: sand,
                due: 3
            },
            3,
            23
        ));
        assert_eq!(r.chunks.block(third), Some(sand));
        assert!(!r.change_blocks(&tick(3), &[(source, stone), (third, BlockState::AIR)], None));
        assert_eq!(r.chunks.block(third), Some(sand));
        assert!(r.set_block(other, stone, &tick(3)).is_none());
        for t in 3..70 {
            r.tick_falling_blocks(&tick(t));
        }
        assert_eq!(r.falling_blocks.len(), 2);
        assert_eq!(r.chunks.viewer_count(source.chunk()), 2);
        for t in 70..300 {
            r.tick_falling_blocks(&tick(t));
        }
        assert!(r.falling_blocks.is_empty());
        assert_eq!(r.drop_slot_count(), GROUND_ITEM_ADMISSION);
        for (pos, name, id) in [(source, "sand", 1), (other, "gravel", 2)] {
            let mut matching = r.ground_items.iter_mut().filter(|item| item.entity_id == id);
            let item = matching.next().unwrap();
            assert!(matching.next().is_none());
            assert_eq!(item.pos[0], f64::from(pos.x) + 0.5);
            assert_eq!(item.stack(), Some(ItemStack::new(item_by_name(name).unwrap(), 1)));
            let original = item.stack().unwrap();
            let mut inventory = super::super::inventory::Inventory::default();
            for slot in 9..=44 {
                inventory.set_known(slot, Some(ItemStack::new(item_by_name("stone").unwrap(), 64)));
            }
            let remainder = inventory.insert_plain(original).unwrap();
            assert_eq!(remainder, original);
            assert!(item.take(300, original.count - remainder.count).is_none());
            inventory.set_known(36, None);
            assert!(inventory.insert_plain(original).is_none());
            assert_eq!(item.take(300, 1), Some(original));
            assert!(item.take(300, 1).is_none());
            assert!(r.set_block(pos, stone, &tick(300)).is_some());
        }
        assert_eq!(r.chunks.viewer_count(source.chunk()), 0);

        super::super::tracker::tick_ground_items(r, &tick(300));
        assert_eq!(r.drop_slot_count(), count);
        assert!(r.admit_falling_block(
            &tick(301),
            GravityIntent {
                source: third,
                expected: sand,
                due: 301
            },
            3,
            23,
        ));
        // If support is back before the first movement, the flight itself
        // may land in its own reserved origin; this must not become a drop.
        assert!(
            r.set_block(third.relative(morecore_types::Direction::Down), stone, &tick(301))
                .is_some()
        );
        r.tick_falling_blocks(&tick(302));
        assert!(r.falling_blocks.is_empty());
        assert_eq!(r.chunks.block(third), Some(sand));
        assert_eq!(r.drop_slot_count(), count);
        assert_eq!(r.chunks.viewer_count(source.chunk()), 0);
    }

    #[test]
    fn expired_recovery_releases_only_its_own_drop_slot() {
        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &CoreFile::default()).unwrap();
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
        let next = BlockPos::new(10, 67, 8);
        let section = SectionPos::of(source.chunk());
        regions.get_mut(id).unwrap().sections.add_ref(section);
        regions.resolve(0);
        let r = regions.get_mut(id).unwrap();
        let gravel = BlockState::parse("gravel").unwrap();
        let slab = BlockState::parse("stone_slab").unwrap();
        for pos in [source, next] {
            r.set_block(pos, gravel, &tick(1)).unwrap();
            r.set_block(
                pos.relative(morecore_types::Direction::Down),
                BlockState::AIR,
                &tick(1),
            )
            .unwrap();
            r.set_block(BlockPos::new(pos.x, pos.y - 2, pos.z), slab, &tick(1))
                .unwrap();
        }
        let first = GravityIntent {
            source,
            expected: gravel,
            due: 2,
        };
        assert!(r.admit_falling_block(&tick(2), first, 1, 200));
        let recovered_at = (3..200)
            .find(|&time| {
                r.tick_falling_blocks(&tick(time));
                r.falling_blocks.is_empty()
            })
            .expect("blocked flight must recover before the fixture bound");
        assert_eq!(r.ground_items.len(), 1);
        assert_eq!(r.ground_items[0].entity_id, 1);
        assert_eq!(
            r.ground_items[0].stack(),
            Some(ItemStack::new(item_by_name("gravel").unwrap(), 1))
        );
        assert_eq!(r.chunks.viewer_count(source.chunk()), 0);

        // These slots have a later birth than the recovery, so none may be
        // removed when the recovery's exact five-minute lifetime ends.
        for slot in 0..GROUND_ITEM_ADMISSION - 1 {
            let item = GroundItem::new(
                slot as i32 + 100,
                slot as u128 + 1000,
                [8.5, 68.125, 8.5],
                ItemStack::new(item_by_name("stone").unwrap(), 1),
                recovered_at + 1,
                world.min_y(),
                world.max_y(),
            )
            .unwrap();
            r.add_ground_item(item);
        }
        let expires_at = recovered_at + 6_000;
        super::super::tracker::tick_ground_items(r, &tick(expires_at - 1));
        assert_eq!(r.drop_slot_count(), GROUND_ITEM_ADMISSION);
        let candidate = GravityIntent {
            source: next,
            expected: gravel,
            due: expires_at - 1,
        };
        assert!(!r.admit_falling_block(&tick(expires_at - 1), candidate, 2, 201));
        assert_eq!(r.chunks.block(next), Some(gravel));

        super::super::tracker::tick_ground_items(r, &tick(expires_at));
        assert_eq!(r.drop_slot_count(), GROUND_ITEM_ADMISSION - 1);
        assert!(r.ground_items.iter().all(|item| item.entity_id >= 100));
        assert_eq!(r.chunks.block(source), Some(BlockState::AIR));
        assert_eq!(r.chunks.viewer_count(source.chunk()), 0);
        assert!(r.admit_falling_block(&tick(expires_at), candidate, 2, 201));
        assert_eq!(r.drop_slot_count(), GROUND_ITEM_ADMISSION);
        assert_eq!(r.chunks.block(next), Some(BlockState::AIR));
        assert_eq!(r.chunks.viewer_count(source.chunk()), 1);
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
                item_id: item_by_name("red_sand").unwrap(),
                flight: next,
                blocked_since: None,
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
