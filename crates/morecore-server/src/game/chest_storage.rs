//! Ordinary, component-free stacks in a single chest. The caller must attest
//! provenance before insertion: ItemStack does not represent every component.

use morecore_data::{AIR_ITEM, ITEMS};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

pub(super) const CHEST_SLOTS: usize = 27;
pub(super) const MAX_REGION_CHESTS: usize = 64;

/// Resolve an already validated chest view's canonical left/right order to
/// exactly one backing store. Window backpack slots never address storage.
pub(super) fn hotbar_swap_cell(
    pos: BlockPos,
    pair: Option<[BlockPos; 2]>,
    slot: usize,
) -> Option<(BlockPos, usize)> {
    match pair {
        Some(halves) if halves[0] != halves[1] && halves.contains(&pos) => {
            Some((*halves.get(slot / CHEST_SLOTS)?, slot % CHEST_SLOTS))
        }
        None if slot < CHEST_SLOTS => Some((pos, slot)),
        _ => None,
    }
}

type Slots = [Option<ItemStack>; CHEST_SLOTS];

#[derive(Default, Clone, Debug)]
pub(super) struct ChestStorage {
    slots: Slots,
}

fn plain_max(stack: ItemStack) -> Option<i32> {
    let count = i32::from(ITEMS.get(usize::from(stack.item))?.max_stack);
    (stack.item != AIR_ITEM && stack.damage == 0 && (1..=count).contains(&stack.count)).then_some(count)
}

impl ChestStorage {
    pub(super) fn slots(&self) -> &Slots {
        &self.slots
    }

    pub(super) fn get(&self, slot: usize) -> Option<ItemStack> {
        self.slots.get(slot).copied().flatten()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    /// Merges into matching occupied slots first, in slot order, then uses the
    /// first empty one. Invalid or fully rejected input is returned untouched.
    pub(super) fn insert_plain(&mut self, stack: ItemStack) -> Option<ItemStack> {
        let Some(max) = plain_max(stack) else {
            return Some(stack);
        };
        let mut remaining = stack.count;
        for existing in self.slots.iter_mut().flatten() {
            if existing.item == stack.item {
                let moved = remaining.min(max - existing.count);
                existing.count += moved;
                remaining -= moved;
                if remaining == 0 {
                    return None;
                }
            }
        }
        let remainder = ItemStack::new(stack.item, remaining);
        if let Some(empty) = self.slots.iter_mut().find(|slot| slot.is_none()) {
            *empty = Some(remainder);
            None
        } else {
            Some(remainder)
        }
    }

    /// Plan an exact volatile single-slot exchange. Do not touch the live
    /// chest until the inventory transaction has accepted the other half.
    pub(super) fn plan_hotbar_swap(
        &self,
        slot: usize,
        from_hotbar: Option<ItemStack>,
    ) -> Option<(Self, Option<ItemStack>)> {
        let from_chest = *self.slots.get(slot)?;
        if from_chest == from_hotbar
            || from_hotbar.is_some_and(|stack| plain_max(stack).is_none())
            || from_chest.is_some_and(|stack| plain_max(stack).is_none())
        {
            return None;
        }
        let mut next = self.clone();
        next.slots[slot] = from_hotbar;
        Some((next, from_chest))
    }

    /// Finish an extraction only if the expected stack remains at this slot and
    /// the operation strictly removes items. Never replaces the item identifier.
    pub(super) fn replace_remainder(
        &mut self,
        slot: usize,
        expected: ItemStack,
        remainder: Option<ItemStack>,
    ) -> bool {
        let Some(slot) = self.slots.get_mut(slot) else {
            return false;
        };
        if *slot != Some(expected)
            || plain_max(expected).is_none()
            || remainder.is_some_and(|stack| {
                stack.item != expected.item || stack.count >= expected.count || plain_max(stack).is_none()
            })
        {
            return false;
        }
        *slot = remainder;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::item_by_name;

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    #[test]
    fn exact_paired_hotbar_cells_never_alias_halves_or_backpack() {
        let left = BlockPos::new(0, 4, 0);
        let right = BlockPos::new(1, 4, 0);
        let unrelated = BlockPos::new(2, 4, 0);
        let pair = Some([left, right]);
        for opened_at in [left, right] {
            assert_eq!(hotbar_swap_cell(opened_at, pair, 26), Some((left, 26)));
            assert_eq!(hotbar_swap_cell(opened_at, pair, 27), Some((right, 0)));
            assert_eq!(hotbar_swap_cell(opened_at, pair, 53), Some((right, 26)));
            assert_eq!(hotbar_swap_cell(opened_at, pair, 54), None);
        }
        assert_eq!(hotbar_swap_cell(left, None, 26), Some((left, 26)));
        assert_eq!(hotbar_swap_cell(left, None, 27), None);
        assert_eq!(hotbar_swap_cell(unrelated, pair, 0), None);
        assert_eq!(hotbar_swap_cell(left, Some([left, left]), 0), None);
    }

    #[test]
    fn exact_hotbar_exchange_is_a_nonmutating_plan() {
        let empty = ChestStorage::default();
        let stone = item("stone", 5);
        let dirt = item("dirt", 2);
        let (filled, to_hotbar) = empty.plan_hotbar_swap(26, Some(stone)).unwrap();
        assert_eq!(to_hotbar, None);
        assert!(empty.is_empty());
        assert_eq!(filled.get(26), Some(stone));
        let (swapped, to_hotbar) = filled.plan_hotbar_swap(26, Some(dirt)).unwrap();
        assert_eq!(to_hotbar, Some(stone));
        assert_eq!(swapped.get(26), Some(dirt));
        assert_eq!(filled.get(26), Some(stone));
        let (drained, to_hotbar) = swapped.plan_hotbar_swap(26, None).unwrap();
        assert_eq!(to_hotbar, Some(dirt));
        assert!(drained.is_empty());
        assert!(drained.plan_hotbar_swap(26, None).is_none());
        assert!(filled.plan_hotbar_swap(26, Some(stone)).is_none());
        assert!(filled.plan_hotbar_swap(27, Some(stone)).is_none());
        assert!(filled.plan_hotbar_swap(26, Some(item("stone", 65))).is_none());
    }

    #[test]
    fn merge_matching_stacks_before_using_first_empty_slot() {
        let mut chest = ChestStorage::default();
        assert!(chest.is_empty());
        assert_eq!(chest.insert_plain(item("dirt", 1)), None);
        assert_eq!(chest.insert_plain(item("stone", 55)), None);
        assert!(chest.replace_remainder(0, item("dirt", 1), None));
        assert_eq!(chest.insert_plain(item("stone", 15)), None);
        assert_eq!(chest.get(0), Some(item("stone", 6)));
        assert_eq!(chest.get(1), Some(item("stone", 64)));
        assert_eq!(chest.slots().len(), 27);
        assert!(!chest.is_empty());
        assert_eq!(chest.get(27), None);
    }

    #[test]
    fn full_chest_returns_exact_remainder_and_clone_is_independent() {
        let mut chest = ChestStorage::default();
        for _ in 0..26 {
            assert_eq!(chest.insert_plain(item("dirt", 64)), None);
        }
        assert_eq!(chest.insert_plain(item("stone", 60)), None);
        assert_eq!(chest.insert_plain(item("stone", 10)), Some(item("stone", 6)));
        assert_eq!(chest.get(26), Some(item("stone", 64)));
        assert_eq!(chest.insert_plain(item("granite", 10)), Some(item("granite", 10)));

        let mut copy = chest.clone();
        assert!(copy.replace_remainder(26, item("stone", 64), Some(item("stone", 6))));
        assert_eq!(copy.get(26), Some(item("stone", 6)));
        assert_eq!(chest.get(26), Some(item("stone", 64)));
    }

    #[test]
    fn malformed_inserts_and_stale_or_non_removing_updates_do_not_mutate() {
        let mut chest = ChestStorage::default();
        for stack in [
            item("stone", 0),
            item("stone", -5),
            item("stone", 65),
            item("stone", 1).with_damage(1),
            ItemStack::new(AIR_ITEM, 1),
            ItemStack::new(u16::MAX, 1),
        ] {
            assert_eq!(chest.insert_plain(stack), Some(stack));
        }
        assert!(chest.is_empty());
        let initial = item("stone", 8);
        assert_eq!(chest.insert_plain(initial), None);
        assert!(!chest.replace_remainder(1, initial, None));
        assert!(!chest.replace_remainder(27, initial, None));
        assert!(!chest.replace_remainder(0, item("stone", 9), None));
        for remainder in [
            item("stone", 8),
            item("stone", 9),
            item("stone", 0),
            item("dirt", 1),
            item("stone", 1).with_damage(1),
        ] {
            assert!(!chest.replace_remainder(0, initial, Some(remainder)));
        }
        assert_eq!(chest.get(0), Some(initial));
        assert!(chest.replace_remainder(0, initial, None));
        assert!(chest.is_empty());
    }
}
