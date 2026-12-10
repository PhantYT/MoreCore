//! Prepare a whole-stack shift transfer without changing game state or touching disk.

use morecore_data::{AIR_ITEM, ITEMS};
use morecore_protocol::packets::play::ItemStack;

const PLAYER_SLOTS: usize = 36;
const CHEST_SLOTS: usize = 27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferSource {
    /// Index 0..35 into the player's main inventory followed by the hotbar (window 0 slots 9..44).
    Player(usize),
    /// Index 0..26 in one ordinary chest.
    Chest(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedTransfer {
    pub player_before: [Option<ItemStack>; PLAYER_SLOTS],
    pub player_after: [Option<ItemStack>; PLAYER_SLOTS],
    pub chest_before: [Option<ItemStack>; CHEST_SLOTS],
    pub chest_after: [Option<ItemStack>; CHEST_SLOTS],
}

fn limit(stack: ItemStack) -> Option<i32> {
    let info = ITEMS.get(usize::from(stack.item))?;
    let max = i32::from(info.max_stack);
    (stack.item != AIR_ITEM && stack.damage == 0 && (1..=max).contains(&stack.count)).then_some(max)
}

fn move_stack(source: &mut Option<ItemStack>, destination: &mut [Option<ItemStack>]) -> Option<()> {
    let original = (*source)?;
    let max = limit(original)?;
    let mut remaining = original.count;

    for stack in destination
        .iter_mut()
        .flatten()
        .filter(|stack| stack.item == original.item)
    {
        let added = (max - stack.count).min(remaining);
        stack.count += added;
        remaining -= added;
        if remaining == 0 {
            break;
        }
    }
    // A validated source is at most one stack; after merges only one free slot can be needed.
    if let Some(slot) = destination
        .iter_mut()
        .find(|slot| remaining != 0 && slot.is_none())
    {
        *slot = Some(ItemStack::new(original.item, remaining));
        remaining = 0;
    }
    if remaining == original.count {
        return None;
    }
    *source = (remaining != 0).then(|| ItemStack::new(original.item, remaining));
    Some(())
}

/// Prepare a validated transfer, first merging into matching stacks, then using
/// one empty slot. Each pass visits indices in ascending order. Any remaining
/// count stays in the source slot. Neither input is modified.
///
/// The caller independently attests that all occupied slots are plain. ItemStack
/// alone cannot identify components stripped upstream. In particular, do not pass
/// a filtered snapshot that represents an occupied but uncertified slot as empty.
pub fn prepare_transfer(
    player: &[Option<ItemStack>; PLAYER_SLOTS],
    chest: &[Option<ItemStack>; CHEST_SLOTS],
    from: TransferSource,
) -> Option<PreparedTransfer> {
    if player
        .iter()
        .chain(chest)
        .flatten()
        .any(|&stack| limit(stack).is_none())
    {
        return None;
    }
    let mut prepared = PreparedTransfer {
        player_before: *player,
        player_after: *player,
        chest_before: *chest,
        chest_after: *chest,
    };
    match from {
        TransferSource::Player(slot) => {
            move_stack(prepared.player_after.get_mut(slot)?, &mut prepared.chest_after)?
        }
        TransferSource::Chest(slot) => {
            move_stack(prepared.chest_after.get_mut(slot)?, &mut prepared.player_after)?
        }
    }
    Some(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::item_by_name;

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn assert_conserved(prepared: &PreparedTransfer) {
        let counts = |player: &[Option<ItemStack>], chest: &[Option<ItemStack>]| {
            let mut counts = std::collections::BTreeMap::<u16, i32>::new();
            for stack in player.iter().chain(chest).flatten() {
                *counts.entry(stack.item).or_default() += stack.count;
            }
            counts
        };
        assert_eq!(
            counts(&prepared.player_before, &prepared.chest_before),
            counts(&prepared.player_after, &prepared.chest_after)
        );
    }

    #[test]
    fn deposit_merges_before_earlier_empty_slot_in_stable_order() {
        let mut player = [None; PLAYER_SLOTS];
        player[0] = Some(item("oak_planks", 4));
        player[35] = Some(item("stone", 12));
        let mut chest = [None; CHEST_SLOTS];
        chest[4] = Some(item("stone", 60));
        chest[6] = Some(item("stone", 63));
        chest[7] = Some(item("dirt", 3));
        let prepared = prepare_transfer(&player, &chest, TransferSource::Player(35)).unwrap();
        assert_eq!(prepared.player_before, player);
        assert_eq!(prepared.chest_before, chest);

        let mut expected_player = player;
        expected_player[35] = None;
        let mut expected_chest = chest;
        expected_chest[0] = Some(item("stone", 7));
        expected_chest[4] = Some(item("stone", 64));
        expected_chest[6] = Some(item("stone", 64));
        assert_eq!(prepared.player_after, expected_player);
        assert_eq!(prepared.chest_after, expected_chest);
        assert_conserved(&prepared);
        assert_eq!(player[35], Some(item("stone", 12)));
        assert_eq!(chest[0], None);
    }

    #[test]
    fn partial_withdrawal_respects_smaller_max_and_full_destination_failure() {
        let mut player = [Some(item("stone", 64)); PLAYER_SLOTS];
        player[10] = Some(item("ender_pearl", 14));
        player[30] = Some(item("ender_pearl", 15));
        let mut chest = [None; CHEST_SLOTS];
        chest[26] = Some(item("ender_pearl", 12));
        let prepared = prepare_transfer(&player, &chest, TransferSource::Chest(26)).unwrap();
        let mut expected_player = player;
        expected_player[10] = Some(item("ender_pearl", 16));
        expected_player[30] = Some(item("ender_pearl", 16));
        let mut expected_chest = chest;
        expected_chest[26] = Some(item("ender_pearl", 9));
        assert_eq!(prepared.player_after, expected_player);
        assert_eq!(prepared.chest_after, expected_chest);
        assert_conserved(&prepared);
        assert_eq!(
            prepare_transfer(&expected_player, &expected_chest, TransferSource::Chest(26)),
            None
        );
        assert_eq!(chest[26], Some(item("ender_pearl", 12)));
    }

    #[test]
    fn partial_deposit_and_empty_slot_withdrawal_conserve_both_sides() {
        let mut player = [None; PLAYER_SLOTS];
        player[1] = Some(item("stone", 12));
        let mut chest = [Some(item("oak_planks", 64)); CHEST_SLOTS];
        chest[26] = Some(item("stone", 61));
        let deposit = prepare_transfer(&player, &chest, TransferSource::Player(1)).unwrap();
        assert_eq!(deposit.player_after[1], Some(item("stone", 9)));
        assert_eq!(deposit.chest_after[26], Some(item("stone", 64)));
        assert_conserved(&deposit);
        let withdraw = prepare_transfer(
            &deposit.player_after,
            &deposit.chest_after,
            TransferSource::Chest(26),
        )
        .unwrap();
        assert_eq!(withdraw.player_after[1], Some(item("stone", 64)));
        assert_eq!(withdraw.player_after[0], Some(item("stone", 9)));
        assert_eq!(withdraw.chest_after[26], None);
        assert_conserved(&withdraw);
    }

    #[test]
    fn rejects_empty_invalid_slots_and_noncanonical_occupied_stacks() {
        let mut player = [None; PLAYER_SLOTS];
        let mut chest = [None; CHEST_SLOTS];
        assert_eq!(prepare_transfer(&player, &chest, TransferSource::Player(0)), None);
        assert_eq!(prepare_transfer(&player, &chest, TransferSource::Chest(0)), None);
        player[0] = Some(item("stone", 1));
        chest[0] = Some(item("dirt", 5));
        assert_eq!(
            prepare_transfer(&player, &chest, TransferSource::Player(36)),
            None
        );
        assert_eq!(prepare_transfer(&player, &chest, TransferSource::Chest(27)), None);
        assert_eq!(
            prepare_transfer(&player, &chest, TransferSource::Player(usize::MAX)),
            None
        );

        for invalid in [
            ItemStack::new(AIR_ITEM, 1),
            ItemStack::new(u16::MAX, 1),
            item("wooden_sword", 1).with_damage(1),
            item("stone", 0),
            item("stone", -1),
            item("stone", 65),
            item("ender_pearl", 17),
        ] {
            player[35] = Some(invalid);
            assert_eq!(prepare_transfer(&player, &chest, TransferSource::Chest(0)), None);
            assert_eq!(
                prepare_transfer(&player, &chest, TransferSource::Player(35)),
                None
            );
        }
    }
}
