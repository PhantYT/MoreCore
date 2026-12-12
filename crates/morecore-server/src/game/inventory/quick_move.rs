//! Pure bounded shift-click planning for window 0's ordinary slots.
//!
//! The inventory owns provenance and decides which opposite-side slots are eligible. Here
//! an attested slot is either a valid ordinary plain stack or genuinely empty. Everything
//! else is opaque and can neither merge nor be overwritten.

use morecore_data::{AIR_ITEM, ITEMS};
use morecore_protocol::packets::play::ItemStack;

use super::{HOTBAR_START, MAIN_START, OFFHAND};

type Slot = (usize, Option<ItemStack>, bool);
type Plan = (Vec<(usize, ItemStack)>, Option<ItemStack>);

fn plain_max(stack: ItemStack) -> Option<i32> {
    let max = i32::from(ITEMS.get(usize::from(stack.item))?.max_stack);
    (stack.item != AIR_ITEM && stack.damage == 0 && (1..=max).contains(&stack.count)).then_some(max)
}

/// Return the only destination changes, in order, and the exact stack left in the source.
/// Destination order is supplied by the caller; matching attested stacks merge before the
/// first eligible empty slot. The cap must agree with the canonical source item's maximum.
/// Empty, malformed, contradictory or no-op plans return `None` with no slot changes.
pub(super) fn plan(source: ItemStack, destinations: &[Slot], max: i32) -> Option<Plan> {
    plan_slots(source, destinations, max, false)
}

/// Crafting inputs can move into both ordinary bands, leaving any remainder.
pub(super) fn plan_craft_input(source: ItemStack, destinations: &[Slot], max: i32) -> Option<Plan> {
    plan_slots(source, destinations, max, true)
}

/// Crafting outputs use all ordinary slots; refuse even a valid partial plan.
pub(super) fn plan_craft_result(
    source: ItemStack,
    destinations: &[Slot],
    max: i32,
) -> Option<Vec<(usize, ItemStack)>> {
    let (edits, remaining) = plan_slots(source, destinations, max, true)?;
    remaining.is_none().then_some(edits)
}

fn plan_slots(source: ItemStack, destinations: &[Slot], max: i32, both_bands: bool) -> Option<Plan> {
    let limit = if both_bands { OFFHAND } else { HOTBAR_START } - MAIN_START;
    if plain_max(source)? != max || destinations.len() > limit {
        return None;
    }
    let destination_hotbar = destinations.first()?.0 >= HOTBAR_START;
    let mut seen: u64 = 0;
    for &(slot, stack, attested) in destinations {
        if !(MAIN_START..OFFHAND).contains(&slot)
            || (!both_bands && (slot >= HOTBAR_START) != destination_hotbar)
        {
            return None;
        }
        let bit = 1u64 << slot;
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
        if attested && stack.is_some_and(|stack| plain_max(stack).is_none()) {
            return None;
        }
    }

    let mut remaining = source.count;
    let mut edits = Vec::new();
    for &(slot, stack, attested) in destinations {
        let Some(stack) = stack.filter(|s| attested && s.item == source.item && s.count < max) else {
            continue;
        };
        let moved = remaining.min(max - stack.count);
        edits.push((slot, ItemStack::new(source.item, stack.count + moved)));
        remaining -= moved;
        if remaining == 0 {
            return Some((edits, None));
        }
    }
    if let Some(&(slot, _, _)) = destinations
        .iter()
        .find(|(_, stack, attested)| *attested && stack.is_none())
    {
        // Source itself was canonical and fits a complete stack, so one empty slot suffices.
        edits.push((slot, ItemStack::new(source.item, remaining)));
        return Some((edits, None));
    }
    if edits.is_empty() {
        return None;
    }
    Some((edits, Some(ItemStack::new(source.item, remaining))))
}

#[cfg(test)]
mod tests {
    use morecore_data::item_by_name;

    use super::*;

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn stone(count: i32) -> ItemStack {
        item("stone", count)
    }

    #[test]
    fn merge_uses_attested_slots_before_the_first_attested_empty() {
        let slots = [
            (12, None, false),
            (11, None, true),
            (9, Some(stone(60)), true),
            (14, Some(stone(63)), false), // Opaque matching ID: never merge.
            (15, Some(item("dirt", 63)), true),
            (16, Some(stone(62)), true),
            (10, None, true),
        ];
        let before = slots;
        assert_eq!(
            plan(stone(10), &slots, 64),
            Some((vec![(9, stone(64)), (16, stone(64)), (11, stone(4))], None))
        );
        assert_eq!(slots, before);
    }

    #[test]
    fn partial_move_preserves_exact_remainder_and_full_or_opaque_is_noop() {
        let slots = [
            (44, Some(stone(63)), true),
            (43, Some(stone(62)), true),
            (42, None, false),
        ];
        assert_eq!(
            plan(stone(9), &slots, 64),
            Some((vec![(44, stone(64)), (43, stone(64))], Some(stone(6))))
        );
        assert_eq!(
            plan(stone(3), &slots, 64),
            Some((vec![(44, stone(64)), (43, stone(64))], None))
        );
        assert_eq!(
            plan(stone(3), &[(43, Some(stone(64)), true), (42, None, false)], 64),
            None
        );
        assert_eq!(plan(stone(3), &[], 64), None);
    }

    #[test]
    fn canonical_small_caps_and_malformed_inputs_are_fail_closed() {
        let pearls = |count| item("ender_pearl", count);
        assert_eq!(
            plan(pearls(4), &[(36, Some(pearls(15)), true), (37, None, true)], 16),
            Some((vec![(36, pearls(16)), (37, pearls(3))], None))
        );
        let known_empty = [(36, None, true)];
        for bad in [
            stone(0),
            stone(i32::MIN),
            stone(65),
            stone(1).with_damage(1),
            ItemStack::new(AIR_ITEM, 1),
            ItemStack::new(u16::MAX, 1),
        ] {
            assert_eq!(plan(bad, &known_empty, 64), None);
        }
        assert_eq!(plan(pearls(1), &known_empty, 64), None);
        assert_eq!(plan(stone(1), &known_empty, i32::MAX), None);
        for bad in [
            stone(0),
            stone(65),
            stone(1).with_damage(1),
            ItemStack::new(u16::MAX, 1),
        ] {
            let slots = [(36, Some(bad), true), (37, None, true)];
            assert_eq!(plan(stone(1), &slots, 64), None);
            let opaque = [(36, Some(bad), false), (37, None, true)];
            assert_eq!(plan(stone(1), &opaque, 64), Some((vec![(37, stone(1))], None)));
        }
    }

    #[test]
    fn duplicate_mixed_and_nonordinary_destination_slots_are_refused() {
        for slots in [
            [(9, None, true), (9, Some(stone(63)), true)],
            [(8, None, false), (9, None, true)],
            [(44, None, true), (45, None, true)],
            [(9, None, true), (44, None, true)],
            [(usize::MAX, None, true), (44, None, true)],
        ] {
            assert_eq!(plan(stone(1), &slots, 64), None);
        }
        assert_eq!(plan(stone(1), &[(9, None, true); 28], 64), None);
    }
}
