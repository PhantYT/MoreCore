//! Bounded lifetime, visibility and optional vertical motion for an item drop.
//!
//! The region owns this object. Its caller checks world/region membership, sent chunks, range,
//! client representability and inventory admission before showing an item or consuming its stack.
//! No horizontal motion, fluid physics or persistence is modeled here.

use morecore_data::{AIR_ITEM, ITEMS};
use morecore_protocol::packets::play::{ItemEntityAppearance, ItemStack};
use morecore_types::{BlockPos, ChunkPos};
use rustc_hash::FxHashSet;

use super::PlayerId;

const WORLD_BORDER: f64 = 29_999_984.0;
const PICKUP_DELAY: u64 = 10;
const PLAYER_THROW_PICKUP_DELAY: u64 = 40;
const LIFETIME: u64 = 6_000;
const MAX_VIEWERS: usize = 1_024;

// Chosen bounded approximation for the first vertical-only slice, not a vanilla motion claim.
const FALL_ACCELERATION: f64 = 0.04;
const MAX_FALL_SPEED: f64 = 1.5;
const FLOOR_CLEARANCE: f64 = 0.125;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FallCell {
    Air,
    FullSolid,
    LowerSlab,
    ClosedLowerTrapdoor,
    ExtinguishedCampfire,
    WoolCarpet,
    SnowLayerHeight(u8),
    Bed,
    FifteenSixteenths,
    SoulSand,
    /// Unloaded/unowned chunks, unsupported collision shapes, or undecodable states.
    Unknown,
    Fluid,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FallStep {
    Static,
    Moved,
    Rested,
    Frozen,
    /// Would leave the world through its bottom; position is clamped and the caller can remove it.
    ReachedWorldBottom,
}

#[derive(Debug, Default)]
struct FallMotion {
    down_speed: f64,
    reached_bottom: bool,
    rested: bool,
}

/// One region-owned item. The small stack and appearance can be copied without cloning viewers.
#[derive(Debug)]
pub(super) struct GroundItem {
    pub entity_id: i32,
    pub pos: [f64; 3],
    uuid: u128,
    stack: ItemStack,
    born: u64,
    pickup_delay: u64,
    min_y: i32,
    max_y: i32,
    fall: Option<FallMotion>,
    viewers: FxHashSet<PlayerId>,
}

/// Conservative contact: the complete quarter-block item box lies within
/// the interior common to ordinary cactus shapes. Do not infer edge contacts.
pub(super) fn cactus_contact_cell([x, y, z]: [f64; 3]) -> Option<BlockPos> {
    let center = |axis: f64| (0.25..=0.75).contains(&(axis - axis.floor()));
    (center(x) && center(z) && (0.0..=0.625).contains(&(y - y.floor())))
        .then(|| BlockPos::new(x.floor() as i32, y.floor() as i32, z.floor() as i32))
}

impl GroundItem {
    /// Build a validated static drop within the owning world's inclusive block-Y span.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        entity_id: i32,
        uuid: u128,
        pos: [f64; 3],
        stack: ItemStack,
        now: u64,
        min_y: i32,
        max_y: i32,
    ) -> Option<Self> {
        let item = ITEMS.get(usize::from(stack.item))?;
        let [x, y, z] = pos;
        if entity_id <= 0
            || uuid == 0
            || stack.item == AIR_ITEM
            || stack.damage != 0
            || !(1..=i32::from(item.max_stack)).contains(&stack.count)
            || !pos.iter().all(|coordinate| coordinate.is_finite())
            || x.abs() >= WORLD_BORDER
            || z.abs() >= WORLD_BORDER
            || min_y > max_y
            || y < f64::from(min_y)
            || y >= f64::from(max_y) + 1.0
        {
            return None;
        }
        Some(Self {
            entity_id,
            pos,
            uuid,
            stack,
            born: now,
            pickup_delay: PICKUP_DELAY,
            min_y,
            max_y,
            fall: None,
            viewers: FxHashSet::default(),
        })
    }

    pub(super) fn stationary_plate_cell(&self, tick: u64) -> Option<BlockPos> {
        if self.fall.as_ref().is_some_and(|fall| !fall.rested) || self.stack().is_none() || self.expired(tick)
        {
            return None;
        }
        super::block::plate_state::stationary_item_contact_cell(self.pos)
    }

    /// The player throw window lasts 40 ticks from original admission, not
    /// from landing or visibility. Does not refresh the original drop age.
    pub(super) fn set_player_throw_delay(&mut self) {
        self.pickup_delay = PLAYER_THROW_PICKUP_DELAY;
    }

    /// Toggle on deterministic gravity. Repeating this does not reset a drop's speed or state.
    pub fn enable_fall(&mut self) {
        self.fall.get_or_insert_with(FallMotion::default);
    }

    pub(super) fn fall_snapshot(&self) -> ([f64; 3], bool) {
        (self.pos, self.fall.as_ref().is_some_and(|fall| fall.rested))
    }

    /// Take one vertical step in already-known world cells. The probe must never load terrain.
    /// A blocked or unrecognized sweep is atomic: leave coordinates unchanged and discard speed.
    pub fn step_fall(&mut self, mut probe: impl FnMut(BlockPos) -> FallCell) -> FallStep {
        let Some(fall) = &mut self.fall else {
            return FallStep::Static;
        };
        fall.rested = false;
        if fall.reached_bottom {
            return FallStep::ReachedWorldBottom;
        }
        let [x, old_y, z] = self.pos;
        let floor_y = f64::from(self.min_y);
        if !self.pos.iter().all(|coordinate| coordinate.is_finite())
            || x.abs() >= WORLD_BORDER
            || z.abs() >= WORLD_BORDER
            || old_y < floor_y
            || old_y >= f64::from(self.max_y) + 1.0
        {
            fall.down_speed = 0.0;
            return FallStep::Frozen;
        }

        let x = x.floor() as i32;
        let z = z.floor() as i32;
        let occupied = old_y.floor() as i32;
        let occupied_cell = probe(BlockPos::new(x, occupied, z));
        let within_partial_cell = match occupied_cell {
            FallCell::LowerSlab => old_y >= f64::from(occupied) + 0.5 + FLOOR_CLEARANCE,
            FallCell::ClosedLowerTrapdoor => old_y >= f64::from(occupied) + 3.0 / 16.0 + FLOOR_CLEARANCE,
            FallCell::ExtinguishedCampfire => old_y >= f64::from(occupied) + 7.0 / 16.0 + FLOOR_CLEARANCE,
            FallCell::WoolCarpet => old_y >= f64::from(occupied) + 1.0 / 16.0 + FLOOR_CLEARANCE,
            FallCell::SnowLayerHeight(height) => {
                old_y >= f64::from(occupied) + f64::from(height) / 8.0 + FLOOR_CLEARANCE
            }
            FallCell::Bed => old_y >= f64::from(occupied) + 9.0 / 16.0 + FLOOR_CLEARANCE,
            _ => false,
        };
        if occupied_cell != FallCell::Air && !within_partial_cell {
            fall.down_speed = 0.0;
            return FallStep::Frozen;
        }

        let speed = (fall.down_speed + FALL_ACCELERATION).min(MAX_FALL_SPEED);
        let next_y = (old_y - speed).max(floor_y);
        // Probe every cell the bottom of the drop reaches, top first. If it lands exactly
        // on a cell's top boundary, include the cell below that boundary.
        let top = (old_y - FLOOR_CLEARANCE).floor() as i32;
        let bottom = ((next_y - FLOOR_CLEARANCE).ceil() - 1.0).max(floor_y) as i32;
        for y in (bottom..=top).rev() {
            let cell = if y == occupied {
                occupied_cell
            } else {
                probe(BlockPos::new(x, y, z))
            };
            match cell {
                FallCell::Air => {}
                FallCell::FullSolid
                | FallCell::LowerSlab
                | FallCell::ClosedLowerTrapdoor
                | FallCell::ExtinguishedCampfire
                | FallCell::WoolCarpet
                | FallCell::SnowLayerHeight(_)
                | FallCell::Bed
                | FallCell::FifteenSixteenths
                | FallCell::SoulSand => {
                    let top = match cell {
                        FallCell::LowerSlab => 0.5,
                        FallCell::ClosedLowerTrapdoor => 3.0 / 16.0,
                        FallCell::ExtinguishedCampfire => 7.0 / 16.0,
                        FallCell::WoolCarpet => 1.0 / 16.0,
                        FallCell::Bed => 9.0 / 16.0,
                        FallCell::SnowLayerHeight(height) => f64::from(height) / 8.0,
                        FallCell::FifteenSixteenths => 15.0 / 16.0,
                        FallCell::SoulSand => 7.0 / 8.0,
                        _ => 1.0,
                    };
                    let resting_y = f64::from(y) + top + FLOOR_CLEARANCE;
                    if resting_y < next_y {
                        continue;
                    }
                    fall.down_speed = 0.0;
                    if resting_y > old_y {
                        // Position is already embedded in the clearance of a new obstacle.
                        // Don't tunnel into the block or teleport the item upwards.
                        return FallStep::Frozen;
                    }
                    self.pos[1] = resting_y;
                    fall.rested = true;
                    return FallStep::Rested;
                }
                FallCell::Unknown | FallCell::Fluid => {
                    fall.down_speed = 0.0;
                    return FallStep::Frozen;
                }
            }
        }

        self.pos[1] = next_y;
        if next_y == floor_y {
            fall.down_speed = 0.0;
            fall.reached_bottom = true;
            return FallStep::ReachedWorldBottom;
        }
        fall.down_speed = speed;
        FallStep::Moved
    }

    pub fn chunk(&self) -> ChunkPos {
        ChunkPos::from_block_coords(self.pos[0], self.pos[2])
    }

    pub fn stack(&self) -> Option<ItemStack> {
        (self.stack.count > 0).then_some(self.stack)
    }

    pub fn appearance(&self) -> Option<ItemEntityAppearance> {
        Some(ItemEntityAppearance {
            entity_id: self.entity_id,
            uuid: self.uuid,
            pos: self.pos,
            velocity: [0.0; 3],
            stack: self.stack()?,
        })
    }

    /// The caller also removes entries consumed by pickup (`stack() == None`).
    pub fn expired(&self, now: u64) -> bool {
        now.checked_sub(self.born).is_some_and(|age| age >= LIFETIME)
    }

    pub fn ready_for_pickup(&self, now: u64) -> bool {
        self.stack.count > 0
            && now
                .checked_sub(self.born)
                .is_some_and(|age| (self.pickup_delay..LIFETIME).contains(&age))
    }

    /// Bit-exact XYZ and canonical item identity: no near-cell, moving or
    /// still-delayed drops join a static merge pass.
    pub(super) fn static_merge_key(&self, now: u64) -> Option<([u64; 3], u16)> {
        (self.fall.is_none() && self.ready_for_pickup(now))
            .then(|| (self.pos.map(f64::to_bits), self.stack.item))
    }

    /// Transfer only what fits in the compatible survivor. The donor
    /// keeps any remainder in its own entity, with unchanged age.
    /// The survivor keeps the oldest expiry, never a new lifetime.
    pub(super) fn merge_static_from(&mut self, donor: &mut Self, now: u64) -> bool {
        let Some(key) = self.static_merge_key(now) else {
            return false;
        };
        if donor.static_merge_key(now) != Some(key) || donor.pickup_delay != self.pickup_delay {
            return false;
        }
        let max = i32::from(ITEMS[usize::from(self.stack.item)].max_stack);
        let moved = donor.stack.count.min(max - self.stack.count);
        if moved <= 0 {
            return false;
        }
        self.stack.count += moved;
        self.born = self.born.min(donor.born);
        donor.stack.count -= moved;
        true
    }

    /// Consume up to the accepted inventory amount; caller checks range and room first.
    pub fn take(&mut self, now: u64, amount: i32) -> Option<ItemStack> {
        if amount <= 0 || !self.ready_for_pickup(now) {
            return None;
        }
        let count = amount.min(self.stack.count);
        self.stack.count -= count;
        Some(ItemStack::new(self.stack.item, count))
    }

    /// Register only eligible same-region, same-world watchers. No allocation until needed.
    pub fn add_viewer(&mut self, id: PlayerId) -> bool {
        self.viewers.len() < MAX_VIEWERS && self.viewers.insert(id)
    }

    pub fn remove_viewer(&mut self, id: PlayerId) -> bool {
        self.viewers.remove(&id)
    }

    pub fn has_viewer(&self, id: PlayerId) -> bool {
        self.viewers.contains(&id)
    }

    pub(super) fn has_any_viewers(&self) -> bool {
        !self.viewers.is_empty()
    }

    /// The regional collector loop only admits established item viewers.
    pub(super) fn can_scan_pickups(&self, now: u64) -> bool {
        self.has_any_viewers() && self.ready_for_pickup(now)
    }

    #[cfg(test)]
    pub fn viewers(&self) -> impl Iterator<Item = PlayerId> + '_ {
        self.viewers.iter().copied()
    }

    pub(super) fn split_viewers(&mut self) -> &mut FxHashSet<PlayerId> {
        &mut self.viewers
    }

    pub fn drain_viewers(&mut self) -> impl Iterator<Item = PlayerId> + '_ {
        self.viewers.drain()
    }
}

#[cfg(test)]
mod tests {
    use morecore_data::item_by_name;
    use morecore_protocol::packets::Clientbound;
    use morecore_types::ProtocolVersion;

    use super::*;

    fn gold(count: i32) -> ItemStack {
        ItemStack::new(item_by_name("gold_ingot").unwrap(), count)
    }

    fn drop_at(tick: u64) -> GroundItem {
        GroundItem::new(42, 17, [-0.5, 65.25, -16.1], gold(5), tick, -64, 319).unwrap()
    }

    #[test]
    fn only_a_proven_resting_throw_is_eligible_for_plate_contact() {
        let stack = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1);
        let mut item = GroundItem::new(1, 1, [5.5, 6.0, 7.5], stack, 0, 0, 100).unwrap();
        item.enable_fall();
        let floor = |p: BlockPos| {
            if p.y == 3 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }
        };
        let mut landed = false;
        for tick in 1..40 {
            assert_eq!(item.stationary_plate_cell(tick), None);
            if item.step_fall(floor) == FallStep::Rested {
                assert_eq!(item.stationary_plate_cell(tick), Some(BlockPos::new(5, 4, 7)));
                landed = true;
                break;
            }
        }
        assert!(landed);
        assert_eq!(item.step_fall(|_| FallCell::Unknown), FallStep::Frozen);
        assert_eq!(item.stationary_plate_cell(40), None);
        assert_eq!(item.step_fall(|_| FallCell::Air), FallStep::Moved);
        assert_eq!(item.stationary_plate_cell(41), None);
    }

    #[test]
    fn cactus_contact_admits_only_the_provable_item_box_inside_one_cell() {
        assert_eq!(
            cactus_contact_cell([-1.5, 4.125, 5.5]),
            Some(BlockPos::new(-2, 4, 5))
        );
        assert_eq!(cactus_contact_cell([-1.9, 4.125, 5.5]), None);
        assert_eq!(cactus_contact_cell([-1.5, 4.875, 5.5]), None);
        assert_eq!(cactus_contact_cell([f64::NAN, 4.125, 5.5]), None);
    }

    #[test]
    fn player_throw_delay_is_exact_from_birth_and_does_not_change_other_items() {
        let mut thrown = drop_at(100);
        let mut normal = drop_at(100);
        thrown.set_player_throw_delay();
        assert_eq!(thrown.take(110, 1), None);
        assert!(normal.take(110, 1).is_some());
        thrown.enable_fall();
        thrown.set_player_throw_delay();
        assert_eq!(thrown.take(139, 5), None);
        assert_eq!(thrown.take(140, 5), Some(gold(5)));
        let mut old = drop_at(100);
        old.set_player_throw_delay();
        assert!(old.expired(6100));
        assert_eq!(old.take(6100, 5), None);
    }

    #[test]
    fn exact_static_merge_moves_whole_stack_once_without_refreshing_expiry() {
        let mut dst = drop_at(10);
        let mut src = drop_at(0);
        src.entity_id = 43;
        assert!(!dst.merge_static_from(&mut src, 19));
        assert!(dst.merge_static_from(&mut src, 20));
        assert_eq!(dst.entity_id, 42);
        assert_eq!(dst.stack(), Some(gold(10)));
        assert_eq!(src.stack(), None);
        assert!(!dst.merge_static_from(&mut src, 20));
        assert!(dst.expired(6000));
    }

    #[test]
    fn static_merge_refuses_moving_different_full_capacity_and_nearby_items() {
        let mut dst = drop_at(0);
        dst.stack = gold(64);
        let mut src = drop_at(0);
        assert!(!dst.merge_static_from(&mut src, 10));
        assert_eq!(dst.stack(), Some(gold(64)));
        dst.stack = gold(60);
        assert_eq!(src.stack(), Some(gold(5)));
        src.pos[0] += 0.001;
        src.stack = gold(1);
        assert!(!dst.merge_static_from(&mut src, 10));
        src.pos = dst.pos;
        src.stack = ItemStack::new(item_by_name("stone").unwrap(), 1);
        assert!(!dst.merge_static_from(&mut src, 10));
        src.stack = gold(1);
        src.enable_fall();
        assert!(!dst.merge_static_from(&mut src, 10));
    }

    #[test]
    fn static_partial_merge_conserves_both_counts_and_expiries() {
        let mut dst = drop_at(10);
        let mut src = drop_at(0);
        src.entity_id = 43;
        dst.stack = gold(60);
        src.stack = gold(10);
        assert!(dst.merge_static_from(&mut src, 20));
        assert_eq!(dst.stack(), Some(gold(64)));
        assert_eq!(src.stack(), Some(gold(6)));
        assert_eq!(src.entity_id, 43);
        assert!(!dst.merge_static_from(&mut src, 20));
        assert!(!src.expired(5999));
        assert!(!dst.expired(5999));
        assert!(src.expired(6000));
        assert!(dst.expired(6000));

        let mut dst = drop_at(0);
        let mut src = drop_at(10);
        dst.stack = gold(60);
        src.stack = gold(10);
        assert!(dst.merge_static_from(&mut src, 20));
        assert!(dst.expired(6000));
        assert!(!src.expired(6000));
        assert!(src.expired(6010));
    }

    #[test]
    fn rejects_invalid_ids_coordinates_bounds_and_stacks() {
        let pos = [0.5, 65.25, -16.1];
        for (entity, uuid) in [(0, 17), (-1, 17), (42, 0)] {
            assert!(GroundItem::new(entity, uuid, pos, gold(1), 0, -64, 319).is_none());
        }
        for pos in [
            [f64::NAN, 4.25, 0.5],
            [0.5, f64::INFINITY, 0.5],
            [0.5, -64.1, 0.5],
            [0.5, 320.0, 0.5],
            [0.5, 4.25, -WORLD_BORDER],
            [WORLD_BORDER, 4.25, 0.5],
        ] {
            assert!(GroundItem::new(42, 17, pos, gold(1), 0, -64, 319).is_none());
        }
        assert!(GroundItem::new(42, 17, pos, gold(1), 0, 319, -64).is_none());
        for stack in [
            gold(0),
            gold(-1),
            gold(65),
            gold(1).with_damage(1),
            ItemStack::new(AIR_ITEM, 1),
            ItemStack::new(u16::MAX, 1),
            ItemStack::new(item_by_name("stone_pickaxe").unwrap(), 2),
        ] {
            assert!(GroundItem::new(42, 17, pos, stack, 0, -64, 319).is_none());
        }
        assert_eq!(drop_at(0).chunk(), ChunkPos::new(-1, -2));
    }

    #[test]
    fn static_items_never_probe_and_opt_in_falls_to_exact_floor_clearance() {
        let mut item = drop_at(0);
        let before = item.appearance().unwrap();
        assert_eq!(
            item.step_fall(|_| panic!("static item must not query terrain")),
            FallStep::Static
        );
        assert_eq!(item.appearance(), Some(before));
        item.enable_fall();
        let floor = |p: BlockPos| {
            assert_eq!((p.x, p.z), (-1, -17));
            if p.y <= 63 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }
        };
        let mut landed = false;
        for _ in 0..30 {
            let previous = item.pos;
            let step = item.step_fall(floor);
            assert_eq!((item.pos[0], item.pos[2]), (before.pos[0], before.pos[2]));
            assert!(item.pos[1] <= previous[1]);
            assert!(item.pos[1] >= 64.125);
            if step == FallStep::Rested {
                landed = true;
                break;
            }
            assert_eq!(step, FallStep::Moved);
        }
        assert!(landed);
        assert_eq!(item.pos[1], 64.125);
        assert_eq!(item.step_fall(floor), FallStep::Rested);
        assert_eq!(item.pos[1], 64.125);
        assert_eq!(item.step_fall(|_| FallCell::Air), FallStep::Moved); // Support removed.
        assert!(item.pos[1] < 64.125);
    }

    #[test]
    fn exact_lower_slab_does_not_snap_early_and_holds_rested_item_without_embedding() {
        let start = [-0.5, 65.125, -16.1];
        let mut item = GroundItem::new(1, 1, start, gold(3), 0, -64, 319).unwrap();
        item.enable_fall();
        let slab = |pos: BlockPos| {
            assert_eq!((pos.x, pos.z), (-1, -17));
            if pos.y == 64 {
                FallCell::LowerSlab
            } else {
                FallCell::Air
            }
        };
        assert_eq!(item.step_fall(slab), FallStep::Moved);
        assert!(item.pos[1] > 65.0);
        let mut rested = false;
        for _ in 0..15 {
            match item.step_fall(slab) {
                FallStep::Moved => assert!(item.pos[1] > 64.625),
                FallStep::Rested => {
                    rested = true;
                    break;
                }
                other => panic!("unexpected step: {other:?}"),
            }
        }
        assert!(rested);
        assert_eq!(item.pos, [-0.5, 64.625, -16.1]);
        assert_eq!(item.step_fall(slab), FallStep::Rested);
        assert_eq!(item.stack(), Some(gold(3)));
        item.pos[1] = 64.5;
        assert_eq!(item.step_fall(slab), FallStep::Frozen);
        assert_eq!(item.pos[1], 64.5);
    }

    #[test]
    fn falling_item_rests_above_farmland_and_keeps_stack_after_support_loss() {
        let start = [-0.5, 66.125, -16.1];
        let mut item = GroundItem::new(1, 1, start, gold(3), 0, -64, 319).unwrap();
        item.enable_fall();
        let soil = |pos: BlockPos| match pos.y {
            64 => FallCell::FifteenSixteenths,
            63 => FallCell::FullSolid,
            _ => FallCell::Air,
        };
        for _ in 0..16 {
            if item.step_fall(soil) == FallStep::Rested {
                break;
            }
        }
        assert_eq!(item.pos, [-0.5, 65.0625, -16.1]);
        assert_eq!(item.step_fall(soil), FallStep::Rested);
        let bare = |pos: BlockPos| {
            if pos.y == 63 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }
        };
        assert_eq!(item.step_fall(bare), FallStep::Moved);
        for _ in 0..16 {
            if item.step_fall(bare) == FallStep::Rested {
                break;
            }
        }
        assert_eq!(item.pos, [-0.5, 64.125, -16.1]);
        assert_eq!(item.stack(), Some(gold(3)));
    }

    #[test]
    fn falling_drop_rests_on_closed_lower_trapdoor_then_resumes_on_removal() {
        let mut item = GroundItem::new(1, 1, [0.5, 65.5, 0.5], gold(3), 0, -64, 319).unwrap();
        item.enable_fall();
        let probe = |pos: BlockPos, support| match pos.y {
            64 => support,
            63 => FallCell::FullSolid,
            _ => FallCell::Air,
        };
        let closed = |pos| probe(pos, FallCell::ClosedLowerTrapdoor);
        for _ in 0..20 {
            if item.step_fall(closed) == FallStep::Rested {
                break;
            }
        }
        assert_eq!(item.pos[1], 64.3125);
        assert_eq!(item.step_fall(closed), FallStep::Rested);
        assert_eq!(
            item.step_fall(|pos| probe(pos, FallCell::Unknown)),
            FallStep::Frozen
        );
        assert_eq!(item.pos[1], 64.3125);
        let bare = |pos| probe(pos, FallCell::Air);
        assert_eq!(item.step_fall(bare), FallStep::Moved);
        for _ in 0..20 {
            if item.step_fall(bare) == FallStep::Rested {
                break;
            }
        }
        assert_eq!(item.pos[1], 64.125);
        assert_eq!(item.stack(), Some(gold(3)));
    }

    #[test]
    fn falling_item_rests_on_exact_snow_collision_then_resumes_on_removal() {
        for height in 1..=7 {
            let mut item = GroundItem::new(1, 1, [0.5, 65.5, 0.5], gold(3), 0, -64, 319).unwrap();
            item.enable_fall();
            let snow = |pos: BlockPos| match pos.y {
                64 => FallCell::SnowLayerHeight(height),
                63 => FallCell::FullSolid,
                _ => FallCell::Air,
            };
            for _ in 0..20 {
                if item.step_fall(snow) == FallStep::Rested {
                    break;
                }
            }
            assert_eq!(item.pos[1], 64.125 + f64::from(height) / 8.0);
            assert_eq!(item.step_fall(snow), FallStep::Rested);
            let bare = |pos: BlockPos| match pos.y {
                63 => FallCell::FullSolid,
                _ => FallCell::Air,
            };
            assert_eq!(item.step_fall(bare), FallStep::Moved);
            for _ in 0..20 {
                if item.step_fall(bare) == FallStep::Rested {
                    break;
                }
            }
            assert_eq!(item.pos[1], 64.125);
            assert_eq!(item.stack(), Some(gold(3)));
        }
    }

    #[test]
    fn falling_item_lands_exactly_on_wool_carpet_then_resumes_after_removal() {
        let start = [-0.5, 65.125, -16.1];
        let mut item = GroundItem::new(1, 1, start, gold(3), 0, -64, 319).unwrap();
        item.enable_fall();
        let carpet = |pos: BlockPos| match pos.y {
            64 => FallCell::WoolCarpet,
            63 => FallCell::FullSolid,
            _ => FallCell::Air,
        };
        assert_eq!(item.step_fall(carpet), FallStep::Moved);
        for _ in 0..15 {
            match item.step_fall(carpet) {
                FallStep::Moved => assert!(item.pos[1] > 64.1875),
                FallStep::Rested => break,
                other => panic!("unexpected step: {other:?}"),
            }
        }
        assert_eq!(item.pos, [-0.5, 64.1875, -16.1]);
        assert_eq!(item.step_fall(carpet), FallStep::Rested);
        let bare = |pos: BlockPos| {
            if pos.y == 63 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }
        };
        assert_eq!(item.step_fall(bare), FallStep::Moved);
        assert!(item.pos[1] < 64.1875);
        assert_eq!(item.step_fall(bare), FallStep::Rested);
        assert_eq!(item.pos, [-0.5, 64.125, -16.1]);
        assert_eq!(item.stack(), Some(gold(3)));
    }

    #[test]
    fn falling_item_lands_on_bed_mattress_then_drops_when_removed() {
        let mut item = GroundItem::new(1, 1, [0.5, 65.125, -0.5], gold(3), 0, -64, 319).unwrap();
        item.enable_fall();
        let bed = |pos: BlockPos| match pos.y {
            64 => FallCell::Bed,
            63 => FallCell::FullSolid,
            _ => FallCell::Air,
        };
        for _ in 0..15 {
            match item.step_fall(bed) {
                FallStep::Moved => assert!(item.pos[1] > 64.6875),
                FallStep::Rested => break,
                other => panic!("unexpected step: {other:?}"),
            }
        }
        assert_eq!(item.pos, [0.5, 64.6875, -0.5]);
        assert_eq!(item.step_fall(bed), FallStep::Rested);

        let floor = |pos: BlockPos| {
            if pos.y == 63 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }
        };
        assert_eq!(item.step_fall(floor), FallStep::Moved);
        for _ in 0..15 {
            if item.step_fall(floor) == FallStep::Rested {
                break;
            }
        }
        assert_eq!(item.pos, [0.5, 64.125, -0.5]);
        assert_eq!(item.stack(), Some(gold(3)));
    }

    #[test]
    fn terminal_speed_sweeps_cells_and_unknown_or_fluid_freezes_without_position_change() {
        let start = [-0.5, 6.45, -16.1];
        for obstruction in [FallCell::Unknown, FallCell::Fluid] {
            let mut item = GroundItem::new(1, 1, start, gold(1), 0, -64, 319).unwrap();
            item.enable_fall();
            item.fall.as_mut().unwrap().down_speed = MAX_FALL_SPEED;
            let mut touched = Vec::new();
            assert_eq!(
                item.step_fall(|p| {
                    touched.push(p.y);
                    if p.y == 5 { obstruction } else { FallCell::Air }
                }),
                FallStep::Frozen
            );
            assert_eq!(touched, [6, 5]);
            assert_eq!(item.pos, start);
            assert_eq!(item.fall.as_ref().unwrap().down_speed, 0.0);
            assert_eq!(item.step_fall(|_| FallCell::Fluid), FallStep::Frozen);
            assert_eq!(item.pos, start);
        }

        let mut item = GroundItem::new(1, 1, start, gold(1), 0, -64, 319).unwrap();
        item.enable_fall();
        item.fall.as_mut().unwrap().down_speed = MAX_FALL_SPEED;
        item.enable_fall(); // Idempotent; still travels more than one cell this tick absent a floor.
        assert_eq!(
            item.step_fall(|p| if p.y == 5 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }),
            FallStep::Rested
        );
        assert_eq!(item.pos, [start[0], 6.125, start[2]]);
    }

    #[test]
    fn unchanged_position_distinguishes_rest_frozen_and_rest_again() {
        let start = [0.5, 5.125, 0.5];
        let mut item = GroundItem::new(1, 1, start, gold(5), 0, -64, 319).unwrap();
        item.enable_fall();
        let support = |p: BlockPos| {
            if p.y == 4 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }
        };
        assert_eq!(item.step_fall(support), FallStep::Rested);
        let before = item.fall_snapshot();
        assert_eq!(item.step_fall(support), FallStep::Rested);
        assert_eq!(item.fall_snapshot(), before);
        assert_eq!(item.step_fall(|_| FallCell::Unknown), FallStep::Frozen);
        assert_eq!(item.fall_snapshot(), (start, false));
        assert_eq!(item.step_fall(support), FallStep::Rested);
        assert_eq!(item.fall_snapshot(), (start, true));
    }

    #[test]
    fn falling_item_lands_at_exact_soul_sand_boundary_and_resumes() {
        let start = [0.5, 6.125, 0.5];
        let mut item = GroundItem::new(1, 1, start, gold(5), 0, -64, 319).unwrap();
        item.enable_fall();
        let sand = |p: BlockPos| match p.y {
            4 => FallCell::SoulSand,
            3 => FallCell::FullSolid,
            _ => FallCell::Air,
        };
        for _ in 0..20 {
            if item.step_fall(sand) == FallStep::Rested {
                break;
            }
        }
        assert_eq!(item.fall_snapshot(), ([0.5, 5.0, 0.5], true));
        assert_eq!(item.step_fall(sand), FallStep::Rested);
        assert_eq!(item.fall_snapshot(), ([0.5, 5.0, 0.5], true));
        assert_eq!(
            item.step_fall(|p| if p.y == 3 {
                FallCell::FullSolid
            } else {
                FallCell::Air
            }),
            FallStep::Moved
        );
        assert!(item.pos[1] < 5.0);
        assert_eq!(item.stack(), Some(gold(5)));
    }

    #[test]
    fn floorless_drop_stops_at_world_min_and_never_probes_outside() {
        let min_y = i32::MIN;
        let mut item = GroundItem::new(
            1,
            1,
            [0.5, f64::from(min_y) + 0.25, 0.5],
            gold(1),
            0,
            min_y,
            min_y,
        )
        .unwrap();
        item.enable_fall();
        assert_eq!(
            item.step_fall(|p| {
                assert_eq!(p.y, min_y);
                FallCell::Air
            }),
            FallStep::Moved
        );
        item.fall.as_mut().unwrap().down_speed = MAX_FALL_SPEED;
        assert_eq!(
            item.step_fall(|p| {
                assert_eq!(p.y, min_y);
                FallCell::Air
            }),
            FallStep::ReachedWorldBottom
        );
        assert_eq!(item.pos[1], f64::from(min_y));
        assert_eq!(
            item.step_fall(|_| panic!("terminal drop may no longer probe")),
            FallStep::ReachedWorldBottom
        );
    }

    #[test]
    fn same_tick_pickups_cannot_each_spend_the_original_stack() {
        let mut item = GroundItem::new(1, 1, [0.5, 64.125, 0.5], gold(3), 30, -64, 319).unwrap();
        assert_eq!(item.take(39, 1), None);
        assert_eq!(item.take(40, 1), Some(gold(1)));
        assert_eq!(item.stack(), Some(gold(2)));
        assert_eq!(item.take(40, 2), Some(gold(2)));
        assert_eq!(item.take(40, 1), None);
        assert!(item.appearance().is_none());
    }

    #[test]
    fn skipping_unwatched_pickup_search_preserves_ordered_candidates() {
        for mask in 0..16 {
            let players = [7, 2, 19, 3];
            let mut item = drop_at(25);
            for (index, id) in players.into_iter().enumerate() {
                if mask & (1 << index) != 0 {
                    assert!(item.add_viewer(id));
                }
            }
            for now in [24, 34, 35, 6024, 6025] {
                let candidates = |admit| {
                    players
                        .into_iter()
                        .filter(|&id| admit && item.has_viewer(id))
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    candidates(item.can_scan_pickups(now)),
                    candidates(item.ready_for_pickup(now))
                );
                if mask == 0 {
                    assert!(!item.can_scan_pickups(now));
                }
            }
        }
    }

    #[test]
    fn delay_expiry_and_partial_pickup_are_authoritative() {
        let mut item = drop_at(25);
        assert!(!item.ready_for_pickup(24));
        assert!(!item.ready_for_pickup(34));
        assert_eq!(item.take(34, 3), None);
        assert!(item.ready_for_pickup(35));
        assert_eq!(item.take(35, 0), None);
        assert_eq!(item.take(35, -1), None);
        assert_eq!(item.take(35, 2), Some(gold(2)));
        assert_eq!(item.stack(), Some(gold(3)));
        assert_eq!(item.appearance().unwrap().stack, gold(3));
        assert!(!item.expired(6024));
        assert!(item.ready_for_pickup(6024));
        assert!(item.expired(6025));
        assert!(!item.ready_for_pickup(6025));
        assert_eq!(item.take(6025, 1), None);
        assert_eq!(item.stack(), Some(gold(3)));
        assert_eq!(item.take(6024, i32::MAX), Some(gold(3)));
        assert_eq!(item.take(6024, 1), None);
        assert_eq!(item.appearance(), None);
    }

    #[test]
    fn tick_arithmetic_and_viewer_cap_do_not_wrap_or_clone() {
        let mut item = drop_at(u64::MAX - PICKUP_DELAY);
        assert!(!item.expired(0));
        assert!(!item.expired(u64::MAX));
        assert!(item.ready_for_pickup(u64::MAX));
        assert_eq!(item.take(u64::MAX, 1), Some(gold(1)));
        for id in 1..=MAX_VIEWERS as u64 {
            assert!(item.add_viewer(id));
        }
        assert!(item.has_viewer(1));
        assert!(!item.add_viewer(1));
        assert!(!item.add_viewer(MAX_VIEWERS as u64 + 1));
        assert_eq!(item.viewers().count(), MAX_VIEWERS);
        assert!(item.remove_viewer(1));
        assert!(!item.remove_viewer(1));
        assert!(item.add_viewer(MAX_VIEWERS as u64 + 1));
        assert_eq!(item.drain_viewers().count(), MAX_VIEWERS);
        assert_eq!(item.viewers().count(), 0);
    }

    #[test]
    fn appearance_encodes_initial_and_updated_stack_for_each_protocol() {
        let mut item = drop_at(0);
        let first = item.appearance().unwrap();
        assert_eq!(
            (first.entity_id, first.uuid, first.pos, first.velocity),
            (42, 17, item.pos, [0.0; 3])
        );
        assert_eq!(item.take(10, 4), Some(gold(4)));
        let second = item.appearance().unwrap();
        for version in ProtocolVersion::ALL {
            let (spawn, meta) = first.packets(version).unwrap();
            let update = second.stack_metadata(version).unwrap();
            let (mut bytes, mut initial, mut after) = (Vec::new(), Vec::new(), Vec::new());
            spawn.encode_body(&mut bytes, version).unwrap();
            meta.encode_body(&mut initial, version).unwrap();
            update.encode_body(&mut after, version).unwrap();
            assert!(!bytes.is_empty());
            assert_ne!(initial, after);
        }
    }
}
