//! The player's inventory, in the slot numbers of its window (window 0): 0 crafting result,
//! 1–4 crafting grid, 5–8 armour (head to feet), 9–35 main inventory, 36–44 hotbar, 45 off hand.

use morecore_protocol::packets::play::{EquipmentSlot, Hand, ItemStack};

pub const SLOTS: usize = 46;
pub const HOTBAR_START: usize = 36;
pub const OFFHAND: usize = 45;
const MAIN_START: usize = 9;
const HEAD: usize = 5;

/// Inventory window slots in the order vanilla searches them: hotbar first, then the rest.
fn search_order() -> impl Iterator<Item = usize> {
    (HOTBAR_START..HOTBAR_START + 9).chain(MAIN_START..HOTBAR_START)
}

pub fn is_hotbar(slot: usize) -> bool {
    (HOTBAR_START..HOTBAR_START + 9).contains(&slot)
}

/// Window slot of a slot of vanilla's player inventory list (0–8 hotbar, 9–35 main).
pub fn window_slot(inventory_index: usize) -> Option<usize> {
    match inventory_index {
        0..=8 => Some(HOTBAR_START + inventory_index),
        9..=35 => Some(inventory_index),
        _ => None,
    }
}

/// Slots the server changed, sent to the client under one state id.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotChanges {
    pub state_id: i32,
    pub slots: Vec<(i16, Option<ItemStack>)>,
}

#[derive(Clone, Debug)]
pub struct Inventory {
    slots: [Option<ItemStack>; SLOTS],
    /// Selected hotbar slot, 0–8.
    selected: u8,
    /// Slots whose content the client does not know yet (bit per slot).
    unsent: u64,
    state_id: i32,
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            slots: [None; SLOTS],
            selected: 0,
            unsent: 0,
            // The join sends the empty inventory with state 1.
            state_id: 1,
        }
    }
}

impl Inventory {
    pub fn get(&self, slot: usize) -> Option<ItemStack> {
        self.slots.get(slot).copied().flatten()
    }

    /// Sets a slot to what the client already shows (its creative inventory, predicted use).
    pub fn set_known(&mut self, slot: usize, item: Option<ItemStack>) {
        if let Some(s) = self.slots.get_mut(slot) {
            *s = item.filter(|i| i.count > 0);
        }
    }

    /// Sets a slot and queues it for the client.
    pub fn set(&mut self, slot: usize, item: Option<ItemStack>) {
        let item = item.filter(|i| i.count > 0);
        if let Some(s) = self.slots.get_mut(slot) {
            if *s != item {
                *s = item;
                self.unsent |= 1 << slot;
            }
        }
    }

    /// Reconcile a client-predicted use even when the authoritative stack did not change.
    pub(super) fn sync_slot(&mut self, slot: usize) {
        if slot < SLOTS {
            self.unsent |= 1 << slot;
        }
    }

    pub fn selected(&self) -> u8 {
        self.selected
    }

    /// Selects a hotbar slot (0–8); others are ignored.
    pub fn select(&mut self, hotbar: u8) {
        if hotbar < 9 {
            self.selected = hotbar;
        }
    }

    pub fn selected_slot(&self) -> usize {
        HOTBAR_START + usize::from(self.selected)
    }

    pub fn hand_slot(&self, hand: Hand) -> usize {
        match hand {
            Hand::Main => self.selected_slot(),
            Hand::Off => OFFHAND,
        }
    }

    pub fn main_hand(&self) -> Option<ItemStack> {
        self.get(self.selected_slot())
    }

    pub fn off_hand(&self) -> Option<ItemStack> {
        self.get(OFFHAND)
    }

    pub fn equipment(&self, slot: EquipmentSlot) -> Option<ItemStack> {
        match slot {
            EquipmentSlot::MainHand => self.main_hand(),
            EquipmentSlot::OffHand => self.off_hand(),
            EquipmentSlot::Head => self.get(HEAD),
            EquipmentSlot::Chest => self.get(HEAD + 1),
            EquipmentSlot::Legs => self.get(HEAD + 2),
            EquipmentSlot::Feet => self.get(HEAD + 3),
        }
    }

    /// Swaps the main and off hand (the client waits for the server's slots).
    pub fn swap_hands(&mut self) {
        let (main, off) = (self.main_hand(), self.off_hand());
        let slot = self.selected_slot();
        self.set(slot, off);
        self.set(OFFHAND, main);
    }

    /// Takes one item, or the whole stack, from the selected slot (the client already did).
    pub fn drop_selected(&mut self, whole_stack: bool) -> Option<ItemStack> {
        let slot = self.selected_slot();
        let stack = self.get(slot)?;
        let taken = if whole_stack { stack.count } else { 1 };
        self.set_known(slot, Some(ItemStack::new(stack.item, stack.count - taken)));
        Some(ItemStack::new(stack.item, taken))
    }

    /// Uses up one item of a hand's stack (the client did the same).
    pub fn consume(&mut self, hand: Hand) {
        let slot = self.hand_slot(hand);
        if let Some(stack) = self.get(slot) {
            self.set_known(slot, Some(ItemStack::new(stack.item, stack.count - 1)));
        }
    }

    fn find(&self, item: u16) -> Option<usize> {
        search_order().find(|&s| self.get(s).is_some_and(|i| i.item == item))
    }

    /// The hotbar slot for a picked item: the first empty one from the selected slot on, else
    /// the selected slot.
    fn suitable_hotbar_slot(&self) -> u8 {
        (0..9)
            .map(|i| (self.selected + i) % 9)
            .find(|&h| self.get(HOTBAR_START + usize::from(h)).is_none())
            .unwrap_or(self.selected)
    }

    /// Middle click on a block giving `item`: select it if it is in the hotbar, bring it there
    /// from the main inventory, or, with infinite items (creative), put a new one in the hotbar.
    pub fn pick(&mut self, item: u16, infinite: bool) {
        match self.find(item) {
            Some(slot) if is_hotbar(slot) => self.selected = (slot - HOTBAR_START) as u8,
            Some(slot) => self.pick_slot(slot),
            None if infinite => {
                self.selected = self.suitable_hotbar_slot();
                let selected = self.selected_slot();
                if let Some(current) = self.get(selected) {
                    // The displaced stack moves to a free slot, if there is one.
                    if let Some(free) = search_order().find(|&s| self.get(s).is_none()) {
                        self.set(free, Some(current));
                    }
                }
                self.set(selected, Some(ItemStack::new(item, 1)));
            }
            None => {}
        }
    }

    /// Swaps a main inventory slot with a suitable hotbar slot and selects it.
    pub fn pick_slot(&mut self, slot: usize) {
        if !(MAIN_START..HOTBAR_START).contains(&slot) {
            return;
        }
        self.selected = self.suitable_hotbar_slot();
        let hotbar = self.selected_slot();
        let (a, b) = (self.get(hotbar), self.get(slot));
        self.set(hotbar, b);
        self.set(slot, a);
    }

    /// Slots changed by the server since the last call, with the state id to send them with.
    pub fn take_changes(&mut self) -> Option<SlotChanges> {
        if self.unsent == 0 {
            return None;
        }
        let slots = (0..SLOTS)
            .filter(|s| self.unsent & (1 << s) != 0)
            .map(|s| (s as i16, self.get(s)))
            .collect();
        self.unsent = 0;
        self.state_id = self.state_id.wrapping_add(1) & 0x7FFF;
        Some(SlotChanges {
            state_id: self.state_id,
            slots,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(item: u16) -> Option<ItemStack> {
        Some(ItemStack::new(item, 1))
    }

    #[test]
    fn swap_and_sync() {
        let mut inv = Inventory::default();
        inv.set_known(36, stack(1));
        assert!(inv.take_changes().is_none(), "known slots are not sent back");
        inv.swap_hands();
        assert_eq!((inv.main_hand(), inv.off_hand()), (None, stack(1)));
        let changes = inv.take_changes().unwrap();
        assert_eq!(changes.state_id, 2);
        assert_eq!(changes.slots, vec![(36, None), (45, stack(1))]);
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn picking() {
        let mut inv = Inventory::default();
        inv.select(2);
        // In the hotbar: just selected.
        inv.set_known(40, stack(7));
        inv.pick(7, true);
        assert_eq!(inv.selected(), 4);
        // Not anywhere, creative: the first empty hotbar slot from the selected one.
        inv.set_known(41, stack(8));
        inv.pick(9, true);
        assert_eq!(inv.selected(), 6);
        assert_eq!(inv.main_hand(), stack(9));
        // Not anywhere, survival: nothing.
        inv.pick(10, false);
        assert_eq!(inv.selected(), 6);
        // In the main inventory: swapped into the hotbar.
        inv.set_known(20, stack(11));
        inv.pick(11, false);
        assert_eq!(inv.main_hand(), stack(11));
        assert_eq!(inv.get(20), None);
    }

    #[test]
    fn full_hotbar_pick_moves_the_selected_stack() {
        let mut inv = Inventory::default();
        for h in 0..9 {
            inv.set_known(HOTBAR_START + h, stack(100 + h as u16));
        }
        inv.select(3);
        inv.pick(5, true);
        assert_eq!(inv.selected(), 3);
        assert_eq!(inv.main_hand(), stack(5));
        assert_eq!(
            inv.get(MAIN_START),
            stack(103),
            "the old stack moved to the first free slot"
        );
    }

    #[test]
    fn drops_and_slots() {
        let mut inv = Inventory::default();
        inv.set_known(36, Some(ItemStack::new(3, 10)));
        assert_eq!(inv.drop_selected(false), Some(ItemStack::new(3, 1)));
        assert_eq!(inv.main_hand(), Some(ItemStack::new(3, 9)));
        assert_eq!(inv.drop_selected(true), Some(ItemStack::new(3, 9)));
        assert_eq!(inv.main_hand(), None);
        assert_eq!(inv.drop_selected(true), None);
        assert_eq!(window_slot(0), Some(36));
        assert_eq!(window_slot(35), Some(35));
        assert_eq!(window_slot(36), None);
        inv.set_known(46, stack(1));
        inv.set(99, stack(1));
        assert!(inv.take_changes().is_none(), "out of range slots are ignored");
    }
}
