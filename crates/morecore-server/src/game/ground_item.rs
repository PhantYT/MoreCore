//! Bounded lifetime and visibility bookkeeping for a static item drop.
//!
//! The region owns this object. Its caller checks world/region membership, sent chunks, range,
//! client representability and inventory admission before showing an item or consuming its stack.
//! There is no physics, merging or persistence here.

use morecore_data::{AIR_ITEM, ITEMS};
use morecore_protocol::packets::play::{ItemEntityAppearance, ItemStack};
use morecore_types::ChunkPos;
use rustc_hash::FxHashSet;

use super::PlayerId;

const WORLD_BORDER: f64 = 29_999_984.0;
const PICKUP_DELAY: u64 = 10;
const LIFETIME: u64 = 6_000;
const MAX_VIEWERS: usize = 1_024;

/// One region-owned item. The small stack and appearance can be copied without cloning viewers.
#[derive(Debug)]
pub(super) struct GroundItem {
    pub entity_id: i32,
    pub pos: [f64; 3],
    uuid: u128,
    stack: ItemStack,
    born: u64,
    viewers: FxHashSet<PlayerId>,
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
            viewers: FxHashSet::default(),
        })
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
                .is_some_and(|age| (PICKUP_DELAY..LIFETIME).contains(&age))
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

    #[cfg(test)]
    pub fn viewers(&self) -> impl Iterator<Item = PlayerId> + '_ {
        self.viewers.iter().copied()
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
