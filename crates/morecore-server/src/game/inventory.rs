//! The player's inventory, in the slot numbers of its window (window 0): 0 crafting result,
//! 1–4 crafting grid, 5–8 armour (head to feet), 9–35 main inventory, 36–44 hotbar, 45 off hand.

mod craft_2x2;
mod quick_move;

use std::sync::atomic::{AtomicU64, Ordering};

use morecore_data::{AIR_ITEM, ITEMS};
use morecore_protocol::packets::play::{EquipmentSlot, Hand, ItemStack};

use super::combat_gear::{armor, sword};
use super::mining::{PickaxeIdentity, tool::pickaxe_max_damage};

pub const SLOTS: usize = 46;
pub const HOTBAR_START: usize = 36;
pub const OFFHAND: usize = 45;
const MAIN_START: usize = 9;
const CRAFT_RESULT: usize = 0;
const CRAFT_START: usize = 1;
const CRAFT_END: usize = 5;
const CRAFT_INPUT_MASK: u64 = ((1 << CRAFT_END) - 1) & !((1 << CRAFT_START) - 1);
const HEAD: usize = 5;
const ARMOR_SLOTS: [EquipmentSlot; 4] = [
    EquipmentSlot::Head,
    EquipmentSlot::Chest,
    EquipmentSlot::Legs,
    EquipmentSlot::Feet,
];

// A stale token never becomes valid by restoring visible slot contents or by replacing
// an Inventory. Refuse further authority in the (unreachable in practice) exhaustion case.
static NEXT_SELECTED_GENERATION: AtomicU64 = AtomicU64::new(1);

fn next_selected_generation() -> u64 {
    let mut current = NEXT_SELECTED_GENERATION.load(Ordering::Relaxed);
    while let Some(next) = current.checked_add(1) {
        match NEXT_SELECTED_GENERATION.compare_exchange_weak(
            current,
            next,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => return current,
            Err(actual) => current = actual,
        }
    }
    0
}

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

impl SlotChanges {
    pub(super) fn only_backpack(&self) -> bool {
        !self.slots.is_empty()
            && self
                .slots
                .iter()
                .all(|&(slot, _)| (MAIN_START as i16..OFFHAND as i16).contains(&slot))
    }
}

/// A preview of the selected known-plain drop, not authorization to spawn an item
/// until committed. Identity and held counts are private and cannot be changed by callers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PlainDropPlan {
    stack: ItemStack,
    held: ItemStack,
    slot: usize,
    generation: u64,
}

impl PlainDropPlan {
    pub(super) fn stack(self) -> ItemStack {
        self.stack
    }

    pub(super) fn hand(self) -> Hand {
        if self.slot == OFFHAND {
            Hand::Off
        } else {
            Hand::Main
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CauldronBucketUse {
    Draw,
    DrawLava,
    RefillLava,
    DrawPowderSnow,
    RefillPowderSnow,
    Refill,
}

impl CauldronBucketUse {
    pub(super) fn item_names(self) -> (&'static str, &'static str) {
        match self {
            Self::Draw => ("bucket", "water_bucket"),
            Self::DrawLava => ("bucket", "lava_bucket"),
            Self::RefillLava => ("lava_bucket", "bucket"),
            Self::DrawPowderSnow => ("bucket", "powder_snow_bucket"),
            Self::RefillPowderSnow => ("powder_snow_bucket", "bucket"),
            Self::Refill => ("water_bucket", "bucket"),
        }
    }
}

/// Exact one-use token for a server-issued ordinary singleton hoe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HoeWearPlan {
    hand: Hand,
    slot: usize,
    stack: ItemStack,
    updated: Option<ItemStack>,
    selected: u8,
    generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ShovelWearPlan {
    slot: usize,
    generation: u64,
    stack: ItemStack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PlainCursor {
    stack: ItemStack,
    source: usize,
}

#[derive(Clone, Copy, Debug)]
struct PlainDrag {
    cursor: PlainCursor,
    right: bool,
    slots: u64,
}

pub(super) struct PlainChestReceipt {
    edits: Vec<(usize, Option<ItemStack>, ItemStack)>,
    pub(super) remainder: Option<ItemStack>,
}

#[derive(Debug)]
pub struct Inventory {
    slots: [Option<ItemStack>; SLOTS],
    /// Session-only one-stack cursor, with its temporarily reserved return slot.
    plain_cursor: Option<PlainCursor>,
    plain_drag: Option<PlainDrag>,
    /// Selected hotbar slot, 0–8.
    selected: u8,
    /// Slots known to contain only plain items (bit per slot). Generic writes and
    /// restores do not attest components, because ItemStack does not retain them.
    plain: u64,
    /// Ordinary tools explicitly issued by the server, not client or save writes.
    trusted_pickaxes: u64,
    /// Separate proof for server-issued ordinary hoes; generic writes revoke it.
    trusted_hoes: u64,
    trusted_shovels: u64,
    /// Session-only proof of an operator-issued sword or iron armor piece.
    trusted_combat: u64,
    /// Fresh process-wide identity for the selected plain stack or trusted tool, or zero.
    selected_generation: u64,
    /// Independent identity of a known-plain offhand stack.
    offhand_generation: u64,
    /// Slots whose content the client does not know yet (bit per slot).
    unsent: u64,
    state_id: i32,
}

impl Default for Inventory {
    fn default() -> Self {
        Self {
            slots: [None; SLOTS],
            plain_cursor: None,
            plain_drag: None,
            selected: 0,
            plain: 0,
            trusted_pickaxes: 0,
            trusted_hoes: 0,
            trusted_shovels: 0,
            trusted_combat: 0,
            selected_generation: 0,
            offhand_generation: 0,
            unsent: 0,
            // The join sends the empty inventory with state 1.
            state_id: 1,
        }
    }
}

impl Clone for Inventory {
    fn clone(&self) -> Self {
        let mut copy = Self {
            slots: self.slots,
            plain_cursor: self.plain_cursor,
            plain_drag: None,
            selected: self.selected,
            plain: self.plain,
            trusted_pickaxes: self.trusted_pickaxes,
            trusted_hoes: self.trusted_hoes,
            trusted_shovels: self.trusted_shovels,
            trusted_combat: self.trusted_combat,
            selected_generation: 0,
            offhand_generation: 0,
            unsent: self.unsent,
            state_id: self.state_id,
        };
        copy.refresh_selected_generation();
        copy.refresh_offhand_generation();
        copy
    }
}

impl Inventory {
    pub fn get(&self, slot: usize) -> Option<ItemStack> {
        if slot == CRAFT_RESULT {
            return self.craft_plan().map(|plan| plan.output);
        }
        self.slots.get(slot).copied().flatten()
    }

    /// Sets a slot to what the client already shows (its creative inventory, predicted use).
    pub fn set_known(&mut self, slot: usize, item: Option<ItemStack>) {
        self.cancel_plain_drag();
        if slot == CRAFT_RESULT {
            return;
        }
        if self.slot_reserved(slot) {
            self.sync_slot(slot);
            return;
        }
        let update_result = (CRAFT_START..CRAFT_END).contains(&slot) && self.plain & CRAFT_INPUT_MASK != 0;
        if let Some(s) = self.slots.get_mut(slot) {
            *s = item.filter(|i| i.count > 0);
            self.revoke_slot_provenance(slot);
            if update_result {
                self.sync_slot(CRAFT_RESULT);
            }
        }
    }

    /// Sets a slot and queues it for the client. A generic write cannot attest components
    /// and revokes an outstanding selected-slot token even if visible fields match.
    pub fn set(&mut self, slot: usize, item: Option<ItemStack>) {
        self.cancel_plain_drag();
        if slot == CRAFT_RESULT {
            return;
        }
        if self.slot_reserved(slot) {
            self.sync_slot(slot);
            return;
        }
        let item = item.filter(|i| i.count > 0);
        let update_result = (CRAFT_START..CRAFT_END).contains(&slot) && self.plain & CRAFT_INPUT_MASK != 0;
        if let Some(s) = self.slots.get_mut(slot) {
            if *s != item {
                *s = item;
                self.unsent |= 1 << slot;
            }
            self.revoke_slot_provenance(slot);
            if update_result {
                self.sync_slot(CRAFT_RESULT);
            }
        }
    }

    fn revoke_slot_provenance(&mut self, slot: usize) {
        let bit = 1 << slot;
        self.plain &= !bit;
        self.trusted_pickaxes &= !bit;
        self.trusted_hoes &= !bit;
        self.trusted_shovels &= !bit;
        self.trusted_combat &= !bit;
        if slot == self.selected_slot() {
            self.selected_generation = 0;
        } else if slot == OFFHAND {
            self.offhand_generation = 0;
        }
    }

    fn refresh_selected_generation(&mut self) {
        self.selected_generation =
            if (self.plain | self.trusted_pickaxes | self.trusted_hoes | self.trusted_shovels)
                & (1 << self.selected_slot())
                == 0
            {
                0
            } else {
                next_selected_generation()
            };
    }

    fn refresh_offhand_generation(&mut self) {
        self.offhand_generation = if (self.plain | self.trusted_hoes) & (1 << OFFHAND) == 0 {
            0
        } else {
            next_selected_generation()
        };
    }

    fn set_trusted_pickaxe(&mut self, slot: usize, stack: ItemStack) {
        debug_assert!(!self.slot_reserved(slot));
        self.set(slot, Some(stack));
        self.trusted_pickaxes |= 1 << slot;
        if slot == self.selected_slot() {
            self.refresh_selected_generation();
        }
    }

    /// Server-only issue into an empty main inventory or hotbar slot. This does not
    /// promote a client-created or restored item, nor replace/repair an existing tool.
    pub(super) fn issue_pickaxe(&mut self, slot: usize, item: u16) -> bool {
        let stack = ItemStack::new(item, 1);
        if !(MAIN_START..OFFHAND).contains(&slot)
            || self.slot_reserved(slot)
            || self.get(slot).is_some()
            || pickaxe_max_damage(stack).is_none()
        {
            return false;
        }
        self.set_trusted_pickaxe(slot, stack);
        true
    }

    /// State of the current trusted main-hand pickaxe, to anchor a mining attempt.
    pub(super) fn selected_pickaxe(&self) -> Option<PickaxeIdentity> {
        if self.trusted_pickaxes & (1 << self.selected_slot()) == 0 {
            return None;
        }
        PickaxeIdentity::from_trusted_slot(self.selected, self.selected_generation, self.main_hand()?)
    }

    /// Apply exactly one wear using the token of the accepted break. A rejected or
    /// replayed token never changes the inventory. Returns true also when the tool broke.
    pub(super) fn wear_selected_pickaxe(&mut self, expected: PickaxeIdentity) -> bool {
        self.wear_pickaxe_exact(expected, 1)
    }

    /// The caller attests a committed ordinary hit. Its tool wear is two,
    /// separate from the one-point block-mining transaction.
    pub(super) fn wear_pickaxe_for_hit(&mut self, expected: PickaxeIdentity) -> bool {
        self.wear_pickaxe_exact(expected, 2)
    }

    fn wear_pickaxe_exact(&mut self, expected: PickaxeIdentity, amount: u16) -> bool {
        if self.selected_pickaxe() != Some(expected) {
            return false;
        }
        let stack = expected.stack();
        let Some(max) = pickaxe_max_damage(stack) else {
            return false;
        };
        let damage = stack.damage.saturating_add(amount);
        let slot = self.selected_slot();
        if damage >= max {
            self.set(slot, None);
        } else {
            self.set_trusted_pickaxe(slot, stack.with_damage(damage));
        }
        true
    }

    fn set_trusted_hoe(&mut self, slot: usize, stack: ItemStack) {
        debug_assert!(!self.slot_reserved(slot));
        self.set(slot, Some(stack));
        self.trusted_hoes |= 1 << slot;
        if slot == self.selected_slot() {
            self.refresh_selected_generation();
        } else if slot == OFFHAND {
            self.refresh_offhand_generation();
        }
    }

    /// Issue only a pristine supported fixture into an empty hotbar slot.
    pub(super) fn issue_hoe(&mut self, slot: usize, item: u16) -> bool {
        let stack = ItemStack::new(item, 1);
        if !is_hotbar(slot)
            || self.slot_reserved(slot)
            || self.get(slot).is_some()
            || super::block::farmland_till::hoe_max_damage(stack).is_none()
        {
            return false;
        }
        self.set_trusted_hoe(slot, stack);
        true
    }

    pub(super) fn plan_hoe_wear(&self, hand: Hand) -> Option<HoeWearPlan> {
        let slot = self.hand_slot(hand);
        let generation = match hand {
            Hand::Main => self.selected_generation,
            Hand::Off if self.main_hand().is_none() => self.offhand_generation,
            Hand::Off => return None,
        };
        if generation == 0 || self.slot_reserved(slot) || self.trusted_hoes & (1 << slot) == 0 {
            return None;
        }
        let stack = self.get(slot)?;
        let updated = super::block::farmland_till::wear_hoe(stack, true)?;
        Some(HoeWearPlan {
            hand,
            slot,
            stack,
            updated,
            selected: self.selected,
            generation,
        })
    }

    pub(super) fn commit_hoe_wear(&mut self, expected: HoeWearPlan) -> bool {
        if self.plan_hoe_wear(expected.hand) != Some(expected) {
            return false;
        }
        let slot = expected.slot;
        if let Some(stack) = expected.updated {
            self.set_trusted_hoe(slot, stack);
        } else {
            self.set(slot, None);
        }
        true
    }

    pub(super) fn plan_shovel_wear(&self) -> Option<ShovelWearPlan> {
        let slot = self.selected_slot();
        let generation = self.selected_generation;
        if generation == 0 || self.slot_reserved(slot) || self.trusted_shovels & (1 << slot) == 0 {
            return None;
        }
        let stack = self.get(slot)?;
        let item = morecore_data::item_by_name("wooden_shovel")?;
        if stack != ItemStack::new(item, 1).with_damage(stack.damage) || stack.damage >= 59 {
            return None;
        }
        Some(ShovelWearPlan {
            slot,
            generation,
            stack,
        })
    }

    pub(super) fn commit_shovel_wear(&mut self, plan: ShovelWearPlan) -> bool {
        if self.plan_shovel_wear() != Some(plan) {
            return false;
        }
        let damage = plan.stack.damage + 1;
        if damage == 59 {
            self.set(plan.slot, None);
        } else {
            // Keep the tool outside ordinary component-free windows after wear.
            self.set(plan.slot, Some(plan.stack.with_damage(damage)));
            self.trusted_shovels |= 1 << plan.slot;
            self.refresh_selected_generation();
        }
        true
    }

    fn set_trusted_combat(&mut self, slot: usize, stack: ItemStack) {
        debug_assert!(!self.slot_reserved(slot));
        self.set(slot, Some(stack));
        self.trusted_combat |= 1 << slot;
    }

    /// Issue only supported gear and only to its empty equipment position.
    pub(super) fn issue_combat_gear(&mut self, item: u16) -> bool {
        let stack = ItemStack::new(item, 1);
        let slot = if sword(stack).is_some() {
            self.selected_slot()
        } else if let Some(piece) = armor(stack) {
            let Some(index) = ARMOR_SLOTS.iter().position(|&slot| slot == piece.slot) else {
                return false;
            };
            HEAD + index
        } else {
            return false;
        };
        if self.slot_reserved(slot) || self.get(slot).is_some() {
            return false;
        }
        self.set_trusted_combat(slot, stack);
        true
    }

    pub(super) fn combat_sword(&self) -> Option<ItemStack> {
        let slot = self.selected_slot();
        let stack = self.get(slot)?;
        (self.trusted_combat & (1 << slot) != 0 && sword(stack).is_some()).then_some(stack)
    }

    /// Unknown head equipment could include Respiration or an air-related item.
    /// Only the server-issued ordinary leather/iron/diamond helmet, or no helmet, is
    /// eligible for the bounded no-Respiration water model.
    pub(super) fn has_known_unprotected_air_supply(&self) -> bool {
        self.get(HEAD).is_none_or(|stack| {
            self.trusted_combat & (1 << HEAD) != 0
                && armor(stack).is_some_and(|piece| piece.slot == EquipmentSlot::Head)
        })
    }

    /// The bounded hit model accepts an empty hand or an attested ordinary
    /// stack, not possible shields, revival items or opaque equipment.
    pub(super) fn melee_target_offhand_is_passive(&self) -> bool {
        self.melee_passive_slot(OFFHAND)
    }

    /// The empty hand and ordinary attested stackable items use base damage.
    /// Singleton equipment and opaque Creative/imported stacks need separate rules.
    pub(super) fn melee_main_hand_is_passive(&self) -> bool {
        self.melee_passive_slot(self.selected_slot())
    }

    fn melee_passive_slot(&self, slot: usize) -> bool {
        self.get(slot).is_none_or(|stack| {
            self.plain & (1 << slot) != 0 && Self::window_stack_limit(stack).is_some_and(|max| max > 1)
        })
    }

    /// The entire armor loadout must be attested, including any occupied slot.
    /// Empty slots are valid; the array is ordered from head to feet.
    pub(super) fn combat_armor(&self) -> Option<[Option<ItemStack>; 4]> {
        let mut result = [None; 4];
        for (i, &equipment) in ARMOR_SLOTS.iter().enumerate() {
            let slot = HEAD + i;
            if let Some(stack) = self.get(slot) {
                if self.trusted_combat & (1 << slot) == 0 || armor(stack)?.slot != equipment {
                    return None;
                }
                result[i] = Some(stack);
            }
        }
        Some(result)
    }

    /// Wear a sword checked in this synchronous combat transaction, not across ticks.
    pub(super) fn wear_combat_sword(&mut self, expected: ItemStack) -> bool {
        let slot = self.selected_slot();
        if self.combat_sword() != Some(expected) || self.slot_reserved(slot) {
            return false;
        }
        let Some(gear) = sword(expected) else {
            return false;
        };
        self.wear_combat_piece(slot, expected, gear.max_damage);
        true
    }

    /// Validate every slot before applying one wear to each occupied piece.
    pub(super) fn wear_combat_armor(&mut self, expected: [Option<ItemStack>; 4]) -> bool {
        if self.combat_armor() != Some(expected) {
            return false;
        }
        let mut limits = [0; 4];
        for (i, stack) in expected.iter().copied().enumerate() {
            if let Some(stack) = stack {
                let Some(gear) = armor(stack) else {
                    return false;
                };
                limits[i] = gear.max_damage;
            }
        }
        for (i, stack) in expected.into_iter().enumerate() {
            if let Some(stack) = stack {
                self.wear_combat_piece(HEAD + i, stack, limits[i]);
            }
        }
        true
    }

    fn wear_combat_piece(&mut self, slot: usize, stack: ItemStack, max: u16) {
        let damage = stack.damage + 1; // Validated gear always has damage < max.
        if damage >= max {
            self.set(slot, None);
        } else {
            self.set_trusted_combat(slot, stack.with_damage(damage));
        }
    }

    fn contents_for_move(&self, slot: usize) -> (Option<ItemStack>, bool, bool, bool) {
        let bit = 1 << slot;
        (
            self.get(slot),
            self.plain & bit != 0,
            self.trusted_pickaxes & bit != 0,
            self.trusted_hoes & bit != 0,
        )
    }

    /// A server-authoritative move retains plain and ordinary tool provenance and wear.
    /// It does not retain slot-bound combat authority.
    fn set_moved(
        &mut self,
        slot: usize,
        (stack, plain, pickaxe, hoe): (Option<ItemStack>, bool, bool, bool),
    ) {
        if let Some(stack) = stack.filter(|_| pickaxe) {
            self.set_trusted_pickaxe(slot, stack);
        } else if let Some(stack) = stack.filter(|_| hoe) {
            self.set_trusted_hoe(slot, stack);
        } else if let Some(stack) = stack.filter(|_| plain) {
            self.set_plain(slot, stack);
        } else {
            self.set(slot, stack);
        }
    }

    fn swap_slots(&mut self, a: usize, b: usize) {
        if self.slot_reserved(a) || self.slot_reserved(b) {
            self.sync_slot(a);
            self.sync_slot(b);
            return;
        }
        let old_a = self.contents_for_move(a);
        let old_b = self.contents_for_move(b);
        self.set_moved(a, old_b);
        self.set_moved(b, old_a);
    }

    /// Count, clear an exact number of, or clear all matching attested stacks.
    /// The matching window slots are preflighted before any write, even if an
    /// earlier slot already holds enough. An ambiguous stack never lets a later
    /// exact command partially succeed.
    pub(super) fn clear_plain(&mut self, item: u16, count: Option<i32>) -> Result<i32, &'static str> {
        if self.plain_cursor.is_some()
            || count.is_some_and(|count| !(0..=64).contains(&count))
            || item == AIR_ITEM
        {
            return Err("The player inventory is temporarily unavailable.");
        }
        let mut matches = Vec::new();
        let mut total = 0;
        for slot in search_order()
            .chain(CRAFT_START..CRAFT_END)
            .chain(std::iter::once(OFFHAND))
        {
            let Some(stack) = self.get(slot).filter(|stack| stack.item == item) else {
                continue;
            };
            if self.plain & (1 << slot) == 0 || Self::window_stack_limit(stack).is_none() {
                return Err("Matching inventory stacks are not all known plain; nothing changed.");
            }
            total += stack.count;
            matches.push((slot, stack));
        }
        if count == Some(0) {
            return Ok(total);
        }
        let count = count.unwrap_or(total);
        if count == 0 || total < count {
            return Err("Not enough matching items; nothing was cleared.");
        }
        let mut remaining = count;
        for (slot, stack) in matches {
            let removed = remaining.min(stack.count);
            if removed == stack.count {
                self.set(slot, None);
            } else {
                self.set_plain(slot, ItemStack::new(item, stack.count - removed));
            }
            remaining -= removed;
            if remaining == 0 {
                break;
            }
        }
        debug_assert_eq!(remaining, 0);
        Ok(count)
    }

    /// Inserts the exact known-plain count, or leaves all slots untouched.
    pub(super) fn insert_plain_exact(&mut self, stack: ItemStack) -> bool {
        let item = stack.item;
        let max = ITEMS
            .get(usize::from(item))
            .map_or(0, |info| i32::from(info.max_stack));
        if item == AIR_ITEM || stack.damage != 0 || stack.count <= 0 || max <= 0 {
            return false;
        }
        if stack.count > self.plain_backpack_capacity(item, max) {
            return false;
        }
        // The same ordinary-slot and merge predicates are used by both passes,
        // and the caller owns this inventory exclusively between them.
        let remainder = self.insert_plain(stack);
        debug_assert!(remainder.is_none());
        remainder.is_none()
    }

    fn plain_backpack_capacity(&self, item: u16, max: i32) -> i32 {
        search_order()
            .filter(|&slot| !self.slot_reserved(slot))
            .map(|slot| {
                if self.get(slot).is_none() {
                    max
                } else {
                    self.plain_merge_space(slot, item, max)
                        .map_or(0, |(_, room)| room)
                }
            })
            .sum()
    }

    /// Chest quick-move visits the window's player range backwards (hotbar
    /// 9→1 followed by reversed main inventory), merging before empty slots.
    /// Project the exact destinations; offhand, special slots, and unknown
    /// occupied content must never be treated as available space.
    pub(super) fn plan_plain_chest_receipt(&self, stack: ItemStack) -> Option<PlainChestReceipt> {
        if self.plain_cursor.is_some() {
            return None;
        }
        let max = Self::window_stack_limit(stack)?;
        let mut remaining = stack.count;
        let mut edits = Vec::new();
        for slot in (MAIN_START..OFFHAND).rev() {
            if let Some((count, room)) = self.plain_merge_space(slot, stack.item, max) {
                let added = room.min(remaining);
                edits.push((slot, self.get(slot), ItemStack::new(stack.item, count + added)));
                remaining -= added;
                if remaining == 0 {
                    break;
                }
            }
        }
        if remaining > 0
            && let Some(slot) = (MAIN_START..OFFHAND).rev().find(|&slot| self.get(slot).is_none())
        {
            edits.push((slot, None, ItemStack::new(stack.item, remaining)));
            remaining = 0;
        }
        Some(PlainChestReceipt {
            edits,
            remainder: (remaining > 0).then(|| ItemStack::new(stack.item, remaining)),
        })
        .filter(|plan| !plan.edits.is_empty())
    }

    pub(super) fn apply_plain_chest_receipt(&mut self, plan: &PlainChestReceipt) -> bool {
        if self.plain_cursor.is_some()
            || plan.edits.iter().any(|&(slot, before, _)| {
                self.get(slot) != before
                    || before.is_some_and(|stack| {
                        self.plain_merge_space(
                            slot,
                            stack.item,
                            i32::from(ITEMS[usize::from(stack.item)].max_stack),
                        )
                        .is_none()
                    })
            })
        {
            return false;
        }
        for &(slot, _, after) in &plan.edits {
            self.set_plain(slot, after);
        }
        true
    }

    fn plain_merge_space(&self, slot: usize, item: u16, max: i32) -> Option<(i32, i32)> {
        if self.slot_reserved(slot) || self.plain & (1 << slot) == 0 {
            return None;
        }
        let stack = self
            .get(slot)
            .filter(|s| s.item == item && s.damage == 0 && s.count < max)?;
        Some((stack.count, max - stack.count))
    }

    /// Insert a stack independently known by the caller to have no custom components.
    ///
    /// First merge into the selected matching known-plain stack, then other
    /// known-plain ordinary stacks and finally empty slots in inventory order. Crafting, armour
    /// and offhand are never destinations on this generic insertion path. Generic writes (including restores) leave
    /// a stack's original components unknown, so such stacks cannot be merged here.
    ///
    /// Returns any remainder for the caller to keep, or the unchanged input if invalid or worn.
    /// No inventory slot is changed except through the authoritative dirty-slot path.
    pub fn insert_plain(&mut self, stack: ItemStack) -> Option<ItemStack> {
        self.insert_plain_in_order(stack, false)
    }

    /// Ground pickup can fill an already-matching attested offhand stack after
    /// the selected stack, before other inventory sections. It never uses an
    /// empty offhand. Non-ground sources keep their former insertion contract.
    pub(super) fn insert_plain_pickup(&mut self, stack: ItemStack) -> Option<ItemStack> {
        self.insert_plain_in_order(stack, true)
    }

    fn insert_plain_in_order(&mut self, stack: ItemStack, merge_offhand: bool) -> Option<ItemStack> {
        let item = stack.item;
        let max = ITEMS
            .get(usize::from(item))
            .map_or(0, |info| i32::from(info.max_stack));
        if item == AIR_ITEM || stack.count <= 0 || max <= 0 || stack.damage != 0 {
            return Some(stack);
        }

        let mut remaining = stack.count;
        let selected = self.selected_slot();
        let merge_order = std::iter::once(selected)
            .chain(merge_offhand.then_some(OFFHAND))
            .chain(search_order().filter(|&slot| slot != selected));
        for slot in merge_order {
            let Some((current, room)) = self.plain_merge_space(slot, item, max) else {
                continue;
            };
            let added = remaining.min(room);
            self.set_plain(slot, ItemStack::new(item, current + added));
            remaining -= added;
            if remaining == 0 {
                return None;
            }
        }
        for slot in search_order() {
            if self.slot_reserved(slot) || self.get(slot).is_some() {
                continue;
            }
            let added = remaining.min(max);
            self.set_plain(slot, ItemStack::new(item, added));
            remaining -= added;
            if remaining == 0 {
                return None;
            }
        }
        Some(ItemStack::new(item, remaining))
    }

    fn set_plain(&mut self, slot: usize, stack: ItemStack) {
        debug_assert!(!self.slot_reserved(slot));
        self.set(slot, Some(stack));
        self.plain |= 1 << slot;
        if (CRAFT_START..CRAFT_END).contains(&slot) {
            self.sync_slot(CRAFT_RESULT);
        }
        if slot == self.selected_slot() {
            self.refresh_selected_generation();
        } else if slot == OFFHAND {
            self.refresh_offhand_generation();
        }
    }

    /// Validate a plain selected-stack drop without changing the slots or pending updates.
    pub(super) fn plan_plain_drop(&self, whole_stack: bool) -> Option<PlainDropPlan> {
        self.plan_plain_hand(Hand::Main, whole_stack)
    }

    pub(super) fn plan_plain_food(&self, hand: Hand) -> Option<PlainDropPlan> {
        self.plan_plain_hand(hand, false)
    }

    /// One exact ordinary held item, for a single world edit such as planting.
    /// This does not authorize an offhand ground-drop packet.
    pub(super) fn plan_plain_hand_unit(&self, hand: Hand) -> Option<PlainDropPlan> {
        self.plan_plain_hand(hand, false)
    }

    pub(super) fn commit_plain_hand_unit(&mut self, plan: PlainDropPlan) -> bool {
        if self.plan_plain_hand_unit(plan.hand()) != Some(plan) {
            return false;
        }
        self.consume_planned_stack(plan);
        true
    }

    /// Rehearse a validated debit with the native inventory operations.
    /// Only the resulting slot is returned: a cloned inventory has its own
    /// session generations and must never be installed into a live player.
    #[allow(dead_code)] // Owned bridge rehearsal, not a game path.
    pub(super) fn rehearse_plain_hand_unit(&self, plan: PlainDropPlan) -> Option<Option<ItemStack>> {
        let hand = plan.hand();
        if self.plan_plain_hand_unit(hand) != Some(plan) {
            return None;
        }
        let mut scratch = self.clone();
        let private_plan = scratch.plan_plain_hand_unit(hand)?;
        scratch
            .commit_plain_hand_unit(private_plan)
            .then(|| scratch.get(plan.slot))
    }

    fn plan_plain_hand(&self, hand: Hand, whole_stack: bool) -> Option<PlainDropPlan> {
        let slot = self.hand_slot(hand);
        let generation = match hand {
            Hand::Main => self.selected_generation,
            Hand::Off => self.offhand_generation,
        };
        let bit = 1 << slot;
        if self.slot_reserved(slot)
            || generation == 0
            || self.plain & bit == 0
            || self.trusted_pickaxes & bit != 0
        {
            return None;
        }
        let held = self.get(slot)?;
        let max = i32::from(ITEMS.get(usize::from(held.item))?.max_stack);
        if held.item == AIR_ITEM || held.damage != 0 || !(1..=max).contains(&held.count) {
            return None;
        }
        let count = if whole_stack { held.count } else { 1 };
        Some(PlainDropPlan {
            stack: ItemStack { count, ..held },
            held,
            slot,
            generation,
        })
    }

    /// Take precisely the planned count if the exact original selection is still held.
    /// A valid commit consumes the identity, even when a partial stack remains plain.
    pub(super) fn commit_plain_drop(&mut self, plan: PlainDropPlan) -> bool {
        let whole_stack = plan.stack.count == plan.held.count;
        if plan.hand() != Hand::Main || self.plan_plain_drop(whole_stack) != Some(plan) {
            return false;
        }
        self.consume_planned_stack(plan);
        true
    }

    fn consume_planned_stack(&mut self, plan: PlainDropPlan) {
        let remaining = plan.held.count - plan.stack.count;
        let slot = plan.slot;
        if remaining == 0 {
            self.set(slot, None);
        } else {
            self.set_plain(
                slot,
                ItemStack {
                    count: remaining,
                    ..plan.held
                },
            );
        }
    }

    /// Consume one server-attested classic crop seed from the selected main hand.
    pub(super) fn plan_chicken_feed(&self) -> Option<PlainDropPlan> {
        let plan = self.plan_plain_drop(false)?;
        matches!(
            ITEMS[usize::from(plan.stack.item)].name,
            "wheat_seeds" | "beetroot_seeds" | "melon_seeds" | "pumpkin_seeds"
        )
        .then_some(plan)
    }

    pub(super) fn commit_chicken_feed(&mut self, plan: PlainDropPlan) -> bool {
        if self.plan_chicken_feed() != Some(plan) {
            return false;
        }
        self.consume_planned_stack(plan);
        true
    }

    /// Consuming a trusted non-stackable food with a remainder replaces only
    /// that exact held item. Unsupported inputs cannot insert or drop the remainder.
    pub(super) fn commit_plain_consumption(
        &mut self,
        plan: PlainDropPlan,
        remainder: Option<ItemStack>,
    ) -> bool {
        if plan.stack.count != 1 || self.plan_plain_food(plan.hand()) != Some(plan) {
            return false;
        }
        let Some(remainder) = remainder else {
            self.consume_planned_stack(plan);
            return true;
        };
        if remainder.count != 1 || Self::window_stack_limit(remainder).is_none() {
            return false;
        }
        let plain_honey_bottle = ITEMS[usize::from(plan.held.item)].name == "honey_bottle"
            && ITEMS[usize::from(remainder.item)].name == "glass_bottle";
        if plain_honey_bottle && plan.held.count > 1 {
            // Reserve the entire bottle first; refusal must leave both the selected
            // stack and every unrelated slot untouched. The held stack cannot
            // receive its differently typed glass remainder.
            let max = i32::from(ITEMS[usize::from(remainder.item)].max_stack);
            if plan.hand() == Hand::Main
                && let Some((count, _)) = self.plain_merge_space(OFFHAND, remainder.item, max)
            {
                // Vanilla prefers a compatible nonempty offhand stack before
                // searching the backpack. This never fills an empty offhand,
                // moves an opaque item, or touches the held honey token.
                self.set_plain(OFFHAND, ItemStack::new(remainder.item, count + 1));
            } else if !self.insert_plain_exact(remainder) {
                return false;
            }
            self.consume_planned_stack(plan);
            return true;
        }
        if plan.held.count != 1 || (ITEMS[usize::from(plan.held.item)].max_stack != 1 && !plain_honey_bottle)
        {
            return false;
        }
        self.set_plain(plan.slot, remainder);
        true
    }

    pub(super) fn plan_cauldron_bucket(
        &self,
        hand: Hand,
        action: CauldronBucketUse,
    ) -> Option<PlainDropPlan> {
        let plan = self.plan_plain_hand(hand, false)?;
        let (input, output) = action.item_names();
        let bucket = morecore_data::item_by_name(input)?;
        morecore_data::item_by_name(output)?;
        (plan.held == ItemStack::new(bucket, 1)).then_some(plan)
    }

    pub(super) fn exchange_cauldron_bucket(
        &mut self,
        plan: PlainDropPlan,
        action: CauldronBucketUse,
    ) -> bool {
        if self.plan_cauldron_bucket(plan.hand(), action) != Some(plan) {
            return false;
        }
        let Some(replacement) = morecore_data::item_by_name(action.item_names().1) else {
            return false;
        };
        self.set_plain(plan.slot, ItemStack::new(replacement, 1));
        true
    }

    pub(super) fn plan_cow_milking(&self) -> Option<PlainDropPlan> {
        let plan = self.plan_plain_hand(Hand::Main, false)?;
        let bucket = morecore_data::item_by_name("bucket")?;
        morecore_data::item_by_name("milk_bucket")?;
        // plan_plain_hand already bounds the attested held count and damage.
        (plan.held.item == bucket).then_some(plan)
    }

    pub(super) fn commit_cow_milking(&mut self, plan: PlainDropPlan) -> bool {
        if self.plan_cow_milking() != Some(plan) {
            return false;
        }
        let Some(milk) = morecore_data::item_by_name("milk_bucket") else {
            return false;
        };
        let milk = ItemStack::new(milk, 1);
        if plan.held.count == 1 {
            self.set_plain(plan.slot, milk);
        } else {
            // Reserve room for the exact nonstackable output before debiting one
            // empty bucket. Refuse rather than spawning a remainder on the ground.
            if !self.insert_plain_exact(milk) {
                return false;
            }
            self.consume_planned_stack(plan);
        }
        true
    }

    /// Compute an outside click's drop from the authoritative ordinary cursor.
    pub(super) fn plain_cursor_drop(&self, all: bool) -> Option<ItemStack> {
        let cursor = self.plain_cursor?;
        if !(MAIN_START..OFFHAND).contains(&cursor.source) {
            return None;
        }
        Self::window_stack_limit(cursor.stack)?;
        Some(ItemStack::new(
            cursor.stack.item,
            if all { cursor.stack.count } else { 1 },
        ))
    }

    /// Only call after a matching, bounded ground entity can be admitted.
    pub(super) fn commit_plain_cursor_drop(&mut self, all: bool, stack: ItemStack) -> bool {
        if self.plain_cursor_drop(all) != Some(stack) {
            return false;
        }
        let Some(mut cursor) = self.plain_cursor.take() else {
            return false;
        };
        // A cursor-only edit still advances the published window state, so an
        // earlier modern click cannot be repeated against the remaining stack.
        self.unsent |= 1 << cursor.source;
        cursor.stack.count -= stack.count;
        if cursor.stack.count > 0 {
            self.plain_cursor = Some(cursor);
        }
        true
    }

    pub(super) fn cursor(&self) -> Option<ItemStack> {
        self.plain_cursor.map(|cursor| cursor.stack)
    }

    fn slot_reserved(&self, slot: usize) -> bool {
        self.plain_cursor.is_some_and(|cursor| cursor.source == slot)
    }

    /// Canonical capacity for a known plain cursor item. This first window slice excludes
    /// pickaxes and never accepts damaged stacks or unsupported item IDs.
    pub(super) fn window_stack_limit(stack: ItemStack) -> Option<i32> {
        let info = ITEMS.get(usize::from(stack.item))?;
        let limit = i32::from(info.max_stack);
        (stack.item != AIR_ITEM
            && stack.damage == 0
            && (1..=limit).contains(&stack.count)
            && !info.name.ends_with("_pickaxe"))
        .then_some(limit)
    }

    fn known_window_stack(&self, slot: usize) -> Option<(ItemStack, i32)> {
        let bit = 1 << slot;
        if self.plain & bit == 0 || self.trusted_pickaxes & bit != 0 {
            return None;
        }
        let stack = self.get(slot)?;
        Some((stack, Self::window_stack_limit(stack)?))
    }

    /// Snapshot window slots 9–44 in order. An occupied but unattested or
    /// special slot is not an empty slot and rejects the whole snapshot.
    pub fn prepared_chest_snapshot(&self) -> Option<[Option<ItemStack>; 36]> {
        if self.plain_cursor.is_some() {
            return None;
        }
        let mut snapshot = [None; 36];
        for (index, slot) in (MAIN_START..OFFHAND).enumerate() {
            if self.get(slot).is_some() {
                if self.trusted_combat & (1 << slot) != 0 {
                    return None;
                }
                snapshot[index] = Some(self.known_window_stack(slot)?.0);
            }
        }
        Some(snapshot)
    }

    pub(super) fn workbench_backpack(&self) -> Option<super::workbench::Backpack> {
        if self.slots[CRAFT_START..CRAFT_END].iter().any(Option::is_some) {
            return None;
        }
        self.prepared_chest_snapshot()
    }

    pub(super) fn apply_workbench_backpack(
        &mut self,
        expected: &super::workbench::Backpack,
        updated: &super::workbench::Backpack,
    ) -> bool {
        self.workbench_backpack().as_ref() == Some(expected)
            && self.apply_prepared_chest_inventory(expected, updated)
    }

    /// Adopt an authoritative workbench result into the numbered hotbar slot.
    /// No generic ordinary-stack write grants the separate shovel custody.
    pub(super) fn apply_numbered_shovel_craft(
        &mut self,
        expected: &super::workbench::Backpack,
        edit: &super::workbench::WorkbenchEdit,
        key: usize,
    ) -> bool {
        let Some(item) = morecore_data::item_by_name("wooden_shovel") else {
            return false;
        };
        if key >= 9
            || expected[27 + key].is_some()
            || edit.backpack[27 + key] != Some(ItemStack::new(item, 1))
            || !self.apply_workbench_backpack(expected, &edit.backpack)
        {
            return false;
        }
        let slot = HOTBAR_START + key;
        self.trusted_shovels |= 1 << slot;
        if slot == self.selected_slot() {
            self.refresh_selected_generation();
        }
        true
    }

    /// Adopt a verified durable transfer result under the caller's reservation.
    /// The caller attests the new stacks are ordinary and component-free.
    /// No slot changes until both arrays are fully checked; only changed
    /// slots acquire a fresh write/provenance and get queued for the client.
    pub fn apply_prepared_chest_inventory(
        &mut self,
        expected: &[Option<ItemStack>; 36],
        updated: &[Option<ItemStack>; 36],
    ) -> bool {
        if self.prepared_chest_snapshot().as_ref() != Some(expected)
            || updated
                .iter()
                .flatten()
                .any(|&item| Self::window_stack_limit(item).is_none())
        {
            return false;
        }
        for (index, (&old, &new)) in expected.iter().zip(updated).enumerate() {
            if old == new {
                continue;
            }
            let slot = MAIN_START + index;
            match new {
                Some(item) => self.set_plain(slot, item),
                None => self.set(slot, None),
            }
        }
        true
    }

    /// Read only a definitely empty or attested ordinary offhand—not an
    /// unknown occupied slot and never while a cursor reserves an endpoint.
    pub(super) fn plain_chest_offhand(&self) -> Option<Option<ItemStack>> {
        if self.plain_cursor.is_some() {
            return None;
        }
        let Some(_) = self.get(OFFHAND) else {
            return Some(None);
        };
        let special = self.trusted_pickaxes | self.trusted_hoes | self.trusted_combat;
        if special & (1 << OFFHAND) != 0 {
            return None;
        }
        self.known_window_stack(OFFHAND).map(|(stack, _)| Some(stack))
    }

    pub(super) fn apply_plain_chest_offhand(
        &mut self,
        expected: Option<ItemStack>,
        replacement: Option<ItemStack>,
    ) -> bool {
        if self.plain_chest_offhand() != Some(expected)
            || replacement.is_some_and(|stack| Self::window_stack_limit(stack).is_none())
        {
            return false;
        }
        match replacement {
            Some(stack) => self.set_plain(OFFHAND, stack),
            None => self.set(OFFHAND, None),
        }
        true
    }

    /// Snapshot of an attested ordinary stack for an immediate same-region
    /// chest transfer. Special slots and a held inventory cursor are excluded.
    pub(super) fn plain_chest_source(&self, slot: usize) -> Option<ItemStack> {
        if !(MAIN_START..OFFHAND).contains(&slot) || self.plain_cursor.is_some() {
            return None;
        }
        self.known_window_stack(slot).map(|(stack, _)| stack)
    }

    /// Pay only the deposited portion of the current, attested source. This
    /// is synchronous and the caller commits only the already projected store.
    pub(super) fn debit_plain_chest_source(
        &mut self,
        slot: usize,
        expected: ItemStack,
        remainder: Option<ItemStack>,
    ) -> bool {
        if self.plain_chest_source(slot) != Some(expected)
            || remainder.is_some_and(|stack| {
                stack.item != expected.item
                    || stack.count >= expected.count
                    || Self::window_stack_limit(stack).is_none()
            })
        {
            return false;
        }
        match remainder {
            Some(stack) => self.set_plain(slot, stack),
            None => self.set(slot, None),
        }
        true
    }

    fn window_click_slot(slot: i16) -> Option<usize> {
        let slot = usize::try_from(slot).ok()?;
        (MAIN_START..OFFHAND).contains(&slot).then_some(slot)
    }

    fn throw_slot(slot: i16, crafting: bool) -> Option<usize> {
        Self::window_click_slot(slot).or_else(|| {
            let slot = usize::try_from(slot).ok()?;
            (slot == OFFHAND || (crafting && (CRAFT_START..CRAFT_END).contains(&slot))).then_some(slot)
        })
    }

    /// Q/Ctrl+Q while hovering an ordinary window-0 slot. The cursor must be
    /// empty; the offhand is ordinary, and crafting inputs require the separate
    /// crafting flag. Armor, derived output and special provenance stay excluded.
    pub(super) fn plain_window_throw(&self, slot: i16, all: bool, crafting: bool) -> Option<ItemStack> {
        let slot = Self::throw_slot(slot, crafting)?;
        let special = self.trusted_hoes | self.trusted_combat;
        if self.plain_cursor.is_some() || special & (1 << slot) != 0 {
            return None;
        }
        let (stack, _) = self.known_window_stack(slot)?;
        Some(ItemStack::new(stack.item, if all { stack.count } else { 1 }))
    }

    /// The caller has already made space for the matching ground entity.
    pub(super) fn commit_plain_window_throw(
        &mut self,
        slot: i16,
        all: bool,
        crafting: bool,
        drop: ItemStack,
    ) -> bool {
        if self.plain_window_throw(slot, all, crafting) != Some(drop) {
            return false;
        }
        let Some(slot) = Self::throw_slot(slot, crafting) else {
            return false;
        };
        let Some(stack) = self.get(slot) else {
            return false;
        };
        if stack.count == drop.count {
            self.set(slot, None);
        } else {
            self.set_plain(slot, ItemStack::new(stack.item, stack.count - drop.count));
        }
        true
    }

    fn same_window_count(&self, slot: usize, item: u16) -> Option<i32> {
        if self.get(slot).is_none() {
            return Some(0);
        }
        let (current, _) = self.known_window_stack(slot)?;
        (current.item == item).then_some(current.count)
    }

    /// Ingredients must all be server-attested; one opaque grid entry suppresses the preview.
    fn crafting_grid(&self) -> Option<[Option<ItemStack>; 4]> {
        let mut grid = [None; 4];
        for (index, slot) in (CRAFT_START..CRAFT_END).enumerate() {
            if self.slots[slot].is_some() {
                grid[index] = Some(self.known_window_stack(slot)?.0);
            }
        }
        Some(grid)
    }

    fn craft_plan(&self) -> Option<craft_2x2::CraftPlan> {
        if self.plain & CRAFT_INPUT_MASK == 0 {
            return None;
        }
        craft_2x2::plan(self.crafting_grid()?)
    }

    /// Session-only window 0 click. Slots 1–4 use the normal plain cursor rules. The
    /// output is derived, never a stored item. Either pickup button takes one whole
    /// recipe, never half, on an empty or matching cursor with reserved return space.
    pub(super) fn click_plain_crafting(&mut self, slot: i16, whole_stack: bool) -> bool {
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        if slot == CRAFT_RESULT {
            return self.take_crafting_result();
        }
        if !(CRAFT_START..OFFHAND).contains(&slot) {
            return false;
        }
        self.click_plain(slot, whole_stack)
    }

    fn take_crafting_result(&mut self) -> bool {
        let Some(plan) = self.craft_plan() else {
            return false;
        };
        let Some(limit) = Self::window_stack_limit(plan.output) else {
            return false;
        };
        let (source, count) = if let Some(cursor) = self.plain_cursor {
            // Craft the whole output onto an existing matching cursor only if it can
            // still be put back into the reserved ordinary slot, including its remainder.
            if cursor.stack.item != plan.output.item
                || Self::window_stack_limit(cursor.stack) != Some(limit)
                || !(MAIN_START..OFFHAND).contains(&cursor.source)
            {
                return false;
            }
            let Some(remainder) = self.same_window_count(cursor.source, plan.output.item) else {
                return false;
            };
            let count = cursor.stack.count + plan.output.count;
            if count > limit - remainder {
                return false;
            }
            (cursor.source, count)
        } else {
            // Guarantee somewhere to return the unmatched result before consuming any inputs.
            let Some(source) = search_order().find(|&slot| self.get(slot).is_none()) else {
                return false;
            };
            (source, plan.output.count)
        };

        self.apply_crafting_grid(plan.remaining);
        self.plain_cursor = Some(PlainCursor {
            stack: ItemStack::new(plan.output.item, count),
            source,
        });
        true
    }

    /// Q on the derived 2×2 result can throw one entire recipe with an empty
    /// cursor. This only plans the stack; admission is decided by the region.
    pub(super) fn plain_craft_result_throw(&self) -> Option<ItemStack> {
        if self.plain_cursor.is_some() {
            return None;
        }
        let output = self.craft_plan()?.output;
        Self::window_stack_limit(output)?;
        Some(output)
    }

    /// The caller has already made space for the matching ground entity.
    pub(super) fn commit_plain_craft_result_throw(&mut self, drop: ItemStack) -> bool {
        if self.plain_cursor.is_some() {
            return false;
        }
        let Some(plan) = self.craft_plan() else {
            return false;
        };
        if plan.output != drop || Self::window_stack_limit(plan.output).is_none() {
            return false;
        }
        self.apply_crafting_grid(plan.remaining);
        true
    }

    /// Recompute and shift-take each whole recipe, until the same result stops fitting.
    /// No partial output, item spill, or consumption on an unsuccessful iteration.
    pub(super) fn shift_crafting_result(&mut self) -> bool {
        if self.plain_cursor.is_some() {
            return false;
        }
        let mut previous_output = None;
        // A 2x2 recipe consumes at least one unit of an input stack (at most 64).
        for _ in 0..64 {
            let Some(plan) = self.craft_plan() else {
                break;
            };
            let output = plan.output;
            if previous_output.is_some_and(|item| item != output.item) {
                break;
            }
            let Some(limit) = Self::window_stack_limit(output) else {
                break;
            };
            // Vanilla InventoryMenu reverse move, across both bands, with
            // merges before empties. Opaque slots never merge.
            let destinations: Vec<_> = (MAIN_START..OFFHAND)
                .rev()
                .map(|slot| {
                    (
                        slot,
                        self.get(slot),
                        self.same_window_count(slot, output.item).is_some(),
                    )
                })
                .collect();
            let Some(edits) = quick_move::plan_craft_result(output, &destinations, limit) else {
                break;
            };
            for (slot, stack) in edits {
                self.set_plain(slot, stack);
            }
            self.apply_crafting_grid(plan.remaining);
            previous_output = Some(output.item);
        }
        previous_output.is_some()
    }

    fn apply_crafting_grid(&mut self, remaining: [Option<ItemStack>; 4]) {
        for (slot, remaining) in (CRAFT_START..CRAFT_END).zip(remaining) {
            if self.get(slot) == remaining {
                continue;
            }
            if let Some(stack) = remaining {
                self.set_plain(slot, stack);
            } else {
                self.set(slot, None);
            }
        }
    }

    /// Close/transition only after every cursor/grid stack fits into the ordinary inventory.
    /// The disposable projection may split across attested matching stacks and empty slots.
    /// If either the cursor or any ingredient cannot be returned, publish no changes.
    pub(super) fn close_plain_crafting(&mut self) -> bool {
        self.cancel_plain_drag();
        let Some(grid) = self.crafting_grid() else {
            return false;
        };
        if grid.iter().all(Option::is_none) {
            if self.plain_cursor.is_none() {
                return true;
            }
            if self
                .plain_cursor
                .is_some_and(|cursor| (MAIN_START..OFFHAND).contains(&cursor.source))
                && self.close_plain_cursor()
            {
                return true;
            }
        }

        let mut projected = self.clone();
        if let Some(cursor) = projected.plain_cursor.take() {
            if projected.insert_plain(cursor.stack).is_some() {
                return false;
            }
        }
        for (slot, item) in (CRAFT_START..CRAFT_END).zip(grid) {
            if let Some(stack) = item {
                if projected.insert_plain(stack).is_some() {
                    return false;
                }
                projected.set(slot, None);
            }
        }
        *self = projected;
        true
    }

    /// Death dismisses the personal inventory alongside external menus. Try
    /// exact restitution without dropping any kept items. A failed close
    /// preserves opaque or over-capacity inputs for the existing respawn path.
    pub(super) fn settle_personal_crafting_on_death(&mut self) -> bool {
        if self.plain_cursor.is_none() && self.slots[CRAFT_START..CRAFT_END].iter().all(Option::is_none) {
            return false;
        }
        self.close_plain_crafting()
    }

    /// Session-only, authoritative window 0 left click: take all, or place as many as
    /// fit in an empty/matching ordinary slot, or exchange it with another attested stack
    /// provided an empty ordinary slot remains reserved for cursor restitution.
    pub(super) fn click_plain_left(&mut self, slot: i16) -> bool {
        Self::window_click_slot(slot).is_some_and(|slot| self.click_plain(slot, true))
    }

    /// Session-only right click: take the larger half, or place exactly one.
    pub(super) fn click_plain_right(&mut self, slot: i16) -> bool {
        Self::window_click_slot(slot).is_some_and(|slot| self.click_plain(slot, false))
    }

    fn click_plain(&mut self, slot: usize, whole_stack: bool) -> bool {
        if let Some(cursor) = self.plain_cursor {
            let Some(limit) = Self::window_stack_limit(cursor.stack) else {
                return false;
            };
            let Some(occupied) = self.same_window_count(slot, cursor.stack.item) else {
                if !whole_stack
                    || !(MAIN_START..OFFHAND).contains(&slot)
                    || !(MAIN_START..OFFHAND).contains(&cursor.source)
                    || self.get(cursor.source).is_some()
                {
                    return false;
                }
                let Some((displaced, _)) = self.known_window_stack(slot) else {
                    return false;
                };
                // The current reserved slot stays empty and can hold this whole
                // displaced stack if the window closes before it gets placed.
                self.set_plain(slot, cursor.stack);
                self.plain_cursor = Some(PlainCursor {
                    stack: displaced,
                    source: cursor.source,
                });
                return true;
            };
            let requested = if whole_stack { cursor.stack.count } else { 1 };
            let moved = requested.min(limit - occupied);
            if moved <= 0 {
                return false;
            }
            // Only a validated cursor operation may write its reserved source. Release the
            // guard for this one authoritative write, then retain it if anything remains held.
            self.plain_cursor = None;
            self.set_plain(slot, ItemStack::new(cursor.stack.item, occupied + moved));
            let remaining = cursor.stack.count - moved;
            if remaining > 0 {
                self.plain_cursor = Some(PlainCursor {
                    stack: ItemStack::new(cursor.stack.item, remaining),
                    source: cursor.source,
                });
            }
            return true;
        }

        let Some((stack, _)) = self.known_window_stack(slot) else {
            return false;
        };
        let taken = if whole_stack {
            stack.count
        } else {
            (stack.count + 1) / 2
        };
        let remaining = stack.count - taken;
        if remaining > 0 {
            self.set_plain(slot, ItemStack::new(stack.item, remaining));
        } else {
            self.set(slot, None);
        }
        self.plain_cursor = Some(PlainCursor {
            stack: ItemStack::new(stack.item, taken),
            source: slot,
        });
        true
    }

    pub(super) fn cancel_plain_drag(&mut self) {
        self.plain_drag = None;
    }

    /// Drag in window zero: record distinct attested destinations, then place one
    /// per slot (right) or split evenly with stack caps (left).
    /// No inventory slot is debited or credited before the exact finish packet.
    pub(super) fn click_plain_drag(&mut self, slot: i16, button: i8) -> bool {
        let previous = self.plain_drag.take();
        let Some(cursor) = self.plain_cursor else {
            return false;
        };
        let Some(limit) = Self::window_stack_limit(cursor.stack) else {
            return false;
        };
        let (right, phase) = match button {
            0..=2 => (false, button),
            4..=6 => (true, button - 4),
            _ => return false,
        };
        match (slot, phase) {
            (-999, 0) => {
                self.plain_drag = Some(PlainDrag {
                    cursor,
                    right,
                    slots: 0,
                });
                true
            }
            (_, 1) => {
                let Some(mut drag) = previous.filter(|drag| drag.cursor == cursor && drag.right == right)
                else {
                    return false;
                };
                let Some(slot) = Self::window_click_slot(slot) else {
                    return false;
                };
                if self
                    .same_window_count(slot, cursor.stack.item)
                    .is_none_or(|count| count >= limit)
                {
                    return false;
                }
                drag.slots |= 1 << slot;
                if drag.slots.count_ones() > cursor.stack.count as u32 {
                    return false;
                }
                self.plain_drag = Some(drag);
                true
            }
            (-999, 2) => {
                let Some(drag) =
                    previous.filter(|drag| drag.cursor == cursor && drag.right == right && drag.slots != 0)
                else {
                    return false;
                };
                let share = if right {
                    1
                } else {
                    cursor.stack.count / drag.slots.count_ones() as i32
                };
                let Some(mut refund_occupied) = self.same_window_count(cursor.source, cursor.stack.item)
                else {
                    return false;
                };
                let mut remaining = cursor.stack.count;
                let mut edits = Vec::new();
                for slot in MAIN_START..OFFHAND {
                    if drag.slots & (1 << slot) == 0 {
                        continue;
                    }
                    let Some(count) = self.same_window_count(slot, cursor.stack.item) else {
                        return false;
                    };
                    if count >= limit {
                        return false;
                    }
                    let moved = share.min(limit - count);
                    remaining -= moved;
                    if slot == cursor.source {
                        refund_occupied += moved;
                    }
                    edits.push((slot, ItemStack::new(cursor.stack.item, count + moved)));
                }
                if remaining > limit - refund_occupied {
                    return false;
                }
                // A validated drag can write its own escrow slot: placing into it
                // debits the held stack by exactly the same amount.
                self.plain_cursor = None;
                for (slot, stack) in edits {
                    self.set_plain(slot, stack);
                }
                self.plain_cursor = (remaining != 0).then_some(PlainCursor {
                    stack: ItemStack::new(cursor.stack.item, remaining),
                    source: cursor.source,
                });
                true
            }
            _ => false,
        }
    }

    /// Window 0 double click: fill a held plain stack from attested ordinary
    /// slots. Scan partial stacks before full stacks, in the requested direction.
    pub(super) fn click_plain_collect(&mut self, slot: i16, button: i8) -> bool {
        let Some(slot) = Self::window_click_slot(slot) else {
            return false;
        };
        let Some(cursor) = self.plain_cursor else {
            return false;
        };
        // The ordinary return slot may hold a trusted same-kind remainder
        // (e.g. after right-pickup), but close must still be able to refund it.
        if self.get(slot).is_some()
            || !(MAIN_START..OFFHAND).contains(&cursor.source)
            || !matches!(button, 0 | 1)
        {
            return false;
        }
        let Some(limit) = Self::window_stack_limit(cursor.stack) else {
            return false;
        };
        let Some(mut refund_occupied) = self.same_window_count(cursor.source, cursor.stack.item) else {
            return false;
        };
        let mut held = cursor.stack.count;
        let mut edits = Vec::new();
        for include_full in [false, true] {
            for offset in 0..(OFFHAND - MAIN_START) {
                if held == limit {
                    break;
                }
                let index = if button == 0 {
                    MAIN_START + offset
                } else {
                    OFFHAND - 1 - offset
                };
                let Some((source, _)) = self.known_window_stack(index) else {
                    continue;
                };
                if source.item != cursor.stack.item || ((source.count == limit) != include_full) {
                    continue;
                }
                let moved = source.count.min(limit - held);
                let remaining = source.count - moved;
                edits.push((index, remaining));
                if index == cursor.source {
                    refund_occupied = remaining;
                }
                held += moved;
            }
        }
        if held == cursor.stack.count || held > limit - refund_occupied {
            return false;
        }
        // A completely validated collect may debit its own reserved source.
        // Release the guard only after proving the whole cursor can return.
        self.plain_cursor = None;
        for (index, remaining) in edits {
            if remaining == 0 {
                self.set(index, None);
            } else {
                self.set_plain(index, ItemStack::new(cursor.stack.item, remaining));
            }
        }
        self.plain_cursor = Some(PlainCursor {
            stack: ItemStack::new(cursor.stack.item, held),
            source: cursor.source,
        });
        true
    }

    /// Window 0 number-key swap for ordinary attested inventory/hotbar slots.
    /// Two occupied endpoints are validated before mutating either, and the
    /// authoritative write invalidates any selected-stack transaction token.
    pub(super) fn click_plain_hotbar_swap(&mut self, slot: i16, key: i8) -> bool {
        let Some(slot) = Self::window_click_slot(slot) else {
            return false;
        };
        let Ok(key) = usize::try_from(key) else {
            return false;
        };
        if key >= OFFHAND - HOTBAR_START {
            return false;
        }
        self.swap_plain_window_slots(slot, HOTBAR_START + key)
    }

    /// F over an ordinary slot, while the player inventory is open (SWAP button 40).
    pub(super) fn click_plain_offhand_swap(&mut self, slot: i16) -> bool {
        Self::window_click_slot(slot).is_some_and(|slot| self.swap_plain_window_slots(slot, OFFHAND))
    }

    /// Number key or F over the derived output takes exactly one recipe into
    /// an empty endpoint. It never writes an inventory item into the result slot.
    pub(super) fn take_crafting_output_into(&mut self, key: i8) -> bool {
        let target = match key {
            0..=8 => HOTBAR_START + key as usize,
            40 => OFFHAND,
            _ => return false,
        };
        if self.plain_cursor.is_some() || self.get(target).is_some() {
            return false;
        }
        let Some(plan) = self.craft_plan() else {
            return false;
        };
        if Self::window_stack_limit(plan.output).is_none() {
            return false;
        }
        self.set_plain(target, plan.output);
        self.apply_crafting_grid(plan.remaining);
        true
    }

    /// Number key or F over one real ingredient slot, excluding the derived result.
    pub(super) fn click_plain_crafting_swap(&mut self, slot: i16, key: i8) -> bool {
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        if !(CRAFT_START..CRAFT_END).contains(&slot) || self.crafting_grid().is_none() {
            return false;
        }
        let other = match key {
            0..=8 => HOTBAR_START + key as usize,
            40 => OFFHAND,
            _ => return false,
        };
        self.swap_plain_window_slots(slot, other)
    }

    fn swap_plain_window_slots(&mut self, slot: usize, other: usize) -> bool {
        if self.plain_cursor.is_some() {
            return false;
        }
        let endpoint = |slot: usize| {
            let item = self.get(slot);
            if item.is_none() {
                Some(None)
            } else {
                self.known_window_stack(slot).map(|(stack, _)| Some(stack))
            }
        };
        let (Some(left), Some(right)) = (endpoint(slot), endpoint(other)) else {
            return false;
        };
        // Same endpoint or byte-identical ordinary content needs no new state id.
        if slot == other || left == right {
            return true;
        }
        for (destination, item) in [(slot, right), (other, left)] {
            if let Some(stack) = item {
                self.set_plain(destination, stack);
            } else {
                self.set(destination, None);
            }
        }
        true
    }

    /// Authoritative shift click with an empty cursor. Moves towards the opposite band
    /// (main/hotbar) in ascending order, or both ordinary bands from offhand.
    /// Compute the complete edit without side effects before changing provenance.
    pub(super) fn click_plain_shift(&mut self, slot: i16) -> bool {
        if self.plain_cursor.is_some() {
            return false;
        }
        if slot == OFFHAND as i16 {
            return self.shift_plain_stack(OFFHAND, MAIN_START..OFFHAND, true);
        }
        let Some(slot) = Self::window_click_slot(slot) else {
            return false;
        };
        let range = if is_hotbar(slot) {
            MAIN_START..HOTBAR_START
        } else {
            HOTBAR_START..OFFHAND
        };
        self.shift_plain_stack(slot, range, false)
    }

    /// The 2×2 ingredient slots shift towards the entire ordinary inventory,
    /// ascending 9..45 as in the vanilla player's InventoryMenu.
    pub(super) fn shift_crafting_input(&mut self, slot: i16) -> bool {
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        if self.plain_cursor.is_some() || !(CRAFT_START..CRAFT_END).contains(&slot) {
            return false;
        }
        self.shift_plain_stack(slot, MAIN_START..OFFHAND, true)
    }

    fn shift_plain_stack(&mut self, slot: usize, range: std::ops::Range<usize>, both_bands: bool) -> bool {
        let Some((source, limit)) = self.known_window_stack(slot) else {
            return false;
        };
        let destinations: Vec<_> = range
            .map(|pos| {
                (
                    pos,
                    self.get(pos),
                    self.same_window_count(pos, source.item).is_some(),
                )
            })
            .collect();
        let plan = if both_bands {
            quick_move::plan_craft_input(source, &destinations, limit)
        } else {
            quick_move::plan(source, &destinations, limit)
        };
        let Some((changes, remaining)) = plan else {
            return false;
        };
        for (destination, stack) in changes {
            self.set_plain(destination, stack);
        }
        if let Some(stack) = remaining {
            self.set_plain(slot, stack);
        } else {
            self.set(slot, None);
        }
        true
    }

    /// Return the cursor intact to its reserved source, merging with the remainder only
    /// when the whole cursor fits. Otherwise use a free ordinary slot, or leave it held.
    /// True means no item is held on the cursor on return.
    pub(super) fn close_plain_cursor(&mut self) -> bool {
        self.cancel_plain_drag();
        let Some(cursor) = self.plain_cursor else {
            return true;
        };
        let Some(limit) = Self::window_stack_limit(cursor.stack) else {
            return false;
        };
        let destination = self
            .same_window_count(cursor.source, cursor.stack.item)
            .filter(|&count| cursor.stack.count <= limit - count)
            .map(|count| (cursor.source, count))
            .or_else(|| {
                search_order()
                    .find(|&slot| self.get(slot).is_none())
                    .map(|slot| (slot, 0))
            });
        let Some((slot, occupied)) = destination else {
            return false;
        };
        self.plain_cursor = None;
        self.set_plain(
            slot,
            ItemStack::new(cursor.stack.item, occupied + cursor.stack.count),
        );
        true
    }

    /// Last published window 0 state id; `take_changes` advances it when changes are queued.
    pub(super) fn state_id(&self) -> i32 {
        self.state_id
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
        if hotbar < 9 && hotbar != self.selected {
            self.selected = hotbar;
            self.refresh_selected_generation();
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
        self.swap_slots(self.selected_slot(), OFFHAND);
    }

    /// Takes one item, or the whole stack, from the selected slot (the client already did).
    pub fn drop_selected(&mut self, whole_stack: bool) -> Option<ItemStack> {
        let slot = self.selected_slot();
        if self.slot_reserved(slot) {
            self.sync_slot(slot);
            return None;
        }
        let stack = self.get(slot)?;
        let taken = if whole_stack { stack.count } else { 1 };
        self.set_known(
            slot,
            Some(ItemStack {
                count: stack.count - taken,
                ..stack
            }),
        );
        Some(ItemStack {
            count: taken,
            ..stack
        })
    }

    /// One accepted placement uses one item. The remaining ordinary item
    /// keeps its provenance, but any pre-placement hand identity is revoked.
    pub fn consume(&mut self, hand: Hand) {
        if let Some(plan) = self.plan_plain_hand(hand, false) {
            self.consume_planned_stack(plan);
            return;
        }
        // Keep legacy client prediction for opaque stacks; never promote them.
        let slot = self.hand_slot(hand);
        if let Some(stack) = self.get(slot) {
            self.set_known(
                slot,
                Some(ItemStack {
                    count: stack.count - 1,
                    ..stack
                }),
            );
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
            .find(|&h| {
                let slot = HOTBAR_START + usize::from(h);
                !self.slot_reserved(slot) && self.get(slot).is_none()
            })
            .unwrap_or(self.selected)
    }

    /// Middle click on a block giving `item`: select it if it is in the hotbar, bring it there
    /// from the main inventory, or, with infinite items (creative), put a new one in the hotbar.
    pub fn pick(&mut self, item: u16, infinite: bool) {
        match self.find(item) {
            Some(slot) if is_hotbar(slot) => self.select((slot - HOTBAR_START) as u8),
            Some(slot) => self.pick_slot(slot),
            None if infinite => {
                self.select(self.suitable_hotbar_slot());
                let selected = self.selected_slot();
                if self.slot_reserved(selected) {
                    self.sync_slot(selected);
                    return;
                }
                if self.get(selected).is_some() {
                    // The displaced stack moves to a free slot, if there is one.
                    if let Some(free) =
                        search_order().find(|&s| !self.slot_reserved(s) && self.get(s).is_none())
                    {
                        self.set_moved(free, self.contents_for_move(selected));
                    }
                }
                self.set(selected, Some(ItemStack::new(item, 1)));
            }
            None => {}
        }
    }

    /// Swaps a main inventory slot with a suitable hotbar slot and selects it.
    pub fn pick_slot(&mut self, slot: usize) {
        if !(MAIN_START..HOTBAR_START).contains(&slot) || self.slot_reserved(slot) {
            return;
        }
        let hotbar = self.suitable_hotbar_slot();
        if self.slot_reserved(HOTBAR_START + usize::from(hotbar)) {
            return;
        }
        self.select(hotbar);
        self.swap_slots(self.selected_slot(), slot);
    }

    pub(super) fn has_unsent_changes(&self) -> bool {
        self.unsent != 0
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

    #[test]
    fn exact_plain_chest_offhand_rejects_unknown_stale_and_reserved_state() {
        let stone = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 5);
        let dirt = ItemStack::new(morecore_data::item_by_name("dirt").unwrap(), 2);
        let mut inventory = Inventory::default();
        assert_eq!(inventory.plain_chest_offhand(), Some(None));
        assert!(inventory.apply_plain_chest_offhand(None, Some(stone)));
        assert_eq!(inventory.plain_chest_offhand(), Some(Some(stone)));
        assert!(!inventory.apply_plain_chest_offhand(None, Some(dirt)));
        assert_eq!(inventory.get(OFFHAND), Some(stone));
        inventory.set_plain(HOTBAR_START, dirt);
        assert!(inventory.click_plain_left(HOTBAR_START as i16));
        assert!(!inventory.apply_plain_chest_offhand(Some(stone), None));
        assert!(inventory.click_plain_left(HOTBAR_START as i16));
        inventory.set(OFFHAND, Some(dirt));
        assert!(inventory.plain_chest_offhand().is_none());
        assert!(!inventory.apply_plain_chest_offhand(Some(dirt), None));
        assert_eq!(inventory.get(OFFHAND), Some(dirt));
    }

    fn stack(item: u16) -> Option<ItemStack> {
        Some(ItemStack::new(item, 1))
    }

    fn named(name: &str, count: i32) -> ItemStack {
        ItemStack::new(morecore_data::item_by_name(name).unwrap(), count)
    }

    #[test]
    fn only_empty_or_server_attested_ordinary_headgear_uses_plain_breath_model() {
        let mut inventory = Inventory::default();
        assert!(inventory.has_known_unprotected_air_supply());
        let helmet = morecore_data::item_by_name("iron_helmet").unwrap();
        assert!(inventory.issue_combat_gear(helmet));
        assert!(inventory.has_known_unprotected_air_supply());
        inventory.set(HEAD, Some(ItemStack::new(helmet, 1)));
        assert!(!inventory.has_known_unprotected_air_supply());
        let turtle = morecore_data::item_by_name("turtle_helmet").unwrap();
        inventory.set(HEAD, Some(ItemStack::new(turtle, 1)));
        assert!(!inventory.has_known_unprotected_air_supply());
        inventory.set(HEAD, None);
        let diamond = morecore_data::item_by_name("diamond_helmet").unwrap();
        assert!(inventory.issue_combat_gear(diamond));
        assert!(inventory.has_known_unprotected_air_supply());
    }

    #[test]
    fn melee_main_hand_accepts_only_the_selected_attested_stackable_item_or_empty_hand() {
        let mut inventory = Inventory::default();
        assert!(inventory.melee_main_hand_is_passive());
        let ordinary = named("stone", 3);
        inventory.set(HOTBAR_START, Some(ordinary));
        assert!(!inventory.melee_main_hand_is_passive());
        inventory.set_plain(HOTBAR_START, ordinary);
        assert!(inventory.melee_main_hand_is_passive());
        inventory.set_plain(HOTBAR_START + 1, named("iron_sword", 1));
        inventory.select(1);
        assert!(!inventory.melee_main_hand_is_passive());
        inventory.select(0);
        inventory.swap_hands();
        assert!(inventory.melee_main_hand_is_passive());
        assert_eq!(inventory.off_hand(), Some(ordinary));
    }

    #[test]
    fn melee_target_offhand_accepts_only_empty_or_backed_stackable_items() {
        let mut inventory = Inventory::default();
        assert!(inventory.melee_target_offhand_is_passive());
        let ordinary = named("stone", 2);
        inventory.set(OFFHAND, Some(ordinary));
        assert!(!inventory.melee_target_offhand_is_passive());
        inventory.set_plain(OFFHAND, ordinary);
        assert!(inventory.melee_target_offhand_is_passive());
        for item in ["shield", "totem_of_undying"] {
            inventory.set_plain(OFFHAND, named(item, 1));
            assert!(!inventory.melee_target_offhand_is_passive());
        }
    }

    #[test]
    fn stacked_honey_prefers_attested_offhand_glass_and_refuses_opaque_or_full_glass() {
        let mut inventory = Inventory::default();
        let honey = named("honey_bottle", 2);
        let glass = named("glass_bottle", 1);
        let dirt = named("dirt", 64);
        let source = inventory.selected_slot();
        for slot in search_order() {
            inventory.set_plain(slot, if slot == source { honey } else { dirt });
        }
        let plan = inventory.plan_plain_food(Hand::Main).unwrap();
        inventory.set(OFFHAND, Some(glass));
        assert!(!inventory.commit_plain_consumption(plan, Some(glass)));
        inventory.set_plain(OFFHAND, named("glass_bottle", 64));
        assert!(!inventory.commit_plain_consumption(plan, Some(glass)));
        assert_eq!(inventory.main_hand(), Some(honey));
        inventory.set_plain(OFFHAND, glass);
        assert!(inventory.commit_plain_consumption(plan, Some(glass)));
        assert!(!inventory.commit_plain_consumption(plan, Some(glass)));
        assert_eq!(inventory.main_hand(), Some(named("honey_bottle", 1)));
        assert_eq!(inventory.off_hand(), Some(named("glass_bottle", 2)));
        assert!(
            search_order()
                .filter(|&slot| slot != source)
                .all(|slot| inventory.get(slot) == Some(dirt))
        );
    }

    #[test]
    fn stacked_honey_requires_room_for_the_entire_glass_remainder() {
        let mut inventory = Inventory::default();
        let honey = ItemStack::new(morecore_data::item_by_name("honey_bottle").unwrap(), 2);
        let glass = ItemStack::new(morecore_data::item_by_name("glass_bottle").unwrap(), 1);
        let dirt = ItemStack::new(morecore_data::item_by_name("dirt").unwrap(), 64);
        for slot in search_order() {
            inventory.set_plain(slot, if slot == HOTBAR_START { honey } else { dirt });
        }
        let plan = inventory.plan_plain_food(Hand::Main).unwrap();
        assert!(!inventory.commit_plain_consumption(plan, Some(glass)));
        assert_eq!(inventory.main_hand(), Some(honey));
        assert!(
            search_order()
                .filter(|&slot| slot != HOTBAR_START)
                .all(|slot| inventory.get(slot) == Some(dirt))
        );
        inventory.set(9, None);
        let plan = inventory.plan_plain_food(Hand::Main).unwrap();
        assert!(inventory.commit_plain_consumption(plan, Some(glass)));
        assert_eq!(inventory.main_hand(), Some(ItemStack { count: 1, ..honey }));
        assert_eq!(inventory.get(9), Some(glass));
        assert!(!inventory.commit_plain_consumption(plan, Some(glass)));
        let last = inventory.plan_plain_food(Hand::Main).unwrap();
        assert!(inventory.commit_plain_consumption(last, Some(glass)));
        assert_eq!(inventory.main_hand(), Some(glass));
        assert_eq!(inventory.get(9), Some(glass));
    }

    #[test]
    fn exact_cow_milking_conserves_stacked_buckets_and_refuses_stale_or_replayed_receipt() {
        let mut inventory = Inventory::default();
        let bucket = ItemStack::new(morecore_data::item_by_name("bucket").unwrap(), 1);
        let milk = ItemStack::new(morecore_data::item_by_name("milk_bucket").unwrap(), 1);
        inventory.set(HOTBAR_START, Some(bucket));
        assert!(inventory.plan_cow_milking().is_none());
        let two = ItemStack { count: 2, ..bucket };
        inventory.set_plain(HOTBAR_START, two);
        let dirt = ItemStack::new(morecore_data::item_by_name("dirt").unwrap(), 64);
        for slot in search_order().filter(|&slot| slot != HOTBAR_START) {
            inventory.set_plain(slot, dirt);
        }
        let refused = inventory.plan_cow_milking().unwrap();
        assert!(!inventory.commit_cow_milking(refused));
        assert_eq!(inventory.main_hand(), Some(two));
        assert!(
            search_order()
                .filter(|&slot| slot != HOTBAR_START)
                .all(|slot| inventory.get(slot) == Some(dirt))
        );
        inventory.set(9, None);
        let stacked = inventory.plan_cow_milking().unwrap();
        assert!(inventory.commit_cow_milking(stacked));
        assert_eq!(inventory.main_hand(), Some(bucket));
        assert_eq!(inventory.get(9), Some(milk));
        assert!(!inventory.commit_cow_milking(stacked));
        let stale = inventory.plan_cow_milking().unwrap();
        inventory.select(1);
        inventory.select(0);
        assert!(!inventory.commit_cow_milking(stale));
        assert_eq!(inventory.main_hand(), Some(bucket));
        let current = inventory.plan_cow_milking().unwrap();
        assert!(inventory.commit_cow_milking(current));
        assert_eq!(inventory.main_hand(), Some(milk));
        assert!(!inventory.commit_cow_milking(current));
    }

    #[test]
    fn exact_cauldron_lava_draw_needs_attested_single_bucket_and_cannot_replay() {
        let mut inventory = Inventory::default();
        let lava = ItemStack::new(morecore_data::item_by_name("lava_bucket").unwrap(), 1);
        let empty = ItemStack::new(morecore_data::item_by_name("bucket").unwrap(), 1);
        inventory.set(HOTBAR_START, Some(empty));
        assert!(
            inventory
                .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::DrawLava)
                .is_none()
        );
        inventory.set_plain(HOTBAR_START, ItemStack { count: 2, ..empty });
        assert!(
            inventory
                .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::DrawLava)
                .is_none()
        );
        inventory.set_plain(HOTBAR_START, empty);
        let current = inventory
            .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::DrawLava)
            .unwrap();
        assert!(inventory.exchange_cauldron_bucket(current, CauldronBucketUse::DrawLava));
        assert_eq!(inventory.main_hand(), Some(lava));
        assert!(!inventory.exchange_cauldron_bucket(current, CauldronBucketUse::DrawLava));
        let refill = inventory
            .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::RefillLava)
            .unwrap();
        assert!(!inventory.exchange_cauldron_bucket(current, CauldronBucketUse::RefillLava));
        assert!(inventory.exchange_cauldron_bucket(refill, CauldronBucketUse::RefillLava));
        assert_eq!(inventory.main_hand(), Some(empty));
        assert!(!inventory.exchange_cauldron_bucket(refill, CauldronBucketUse::RefillLava));
    }

    #[test]
    fn exact_powder_snow_bucket_exchange_preserves_provenance_and_refuses_replay() {
        let mut inventory = Inventory::default();
        let empty = ItemStack::new(morecore_data::item_by_name("bucket").unwrap(), 1);
        let powder = ItemStack::new(morecore_data::item_by_name("powder_snow_bucket").unwrap(), 1);
        let draw = CauldronBucketUse::DrawPowderSnow;
        let refill = CauldronBucketUse::RefillPowderSnow;
        inventory.set(HOTBAR_START, Some(empty));
        assert!(inventory.plan_cauldron_bucket(Hand::Main, draw).is_none());
        inventory.set_plain(HOTBAR_START, ItemStack { count: 2, ..empty });
        assert!(inventory.plan_cauldron_bucket(Hand::Main, draw).is_none());
        inventory.set_plain(HOTBAR_START, empty);
        let take = inventory.plan_cauldron_bucket(Hand::Main, draw).unwrap();
        assert!(inventory.exchange_cauldron_bucket(take, draw));
        assert_eq!(inventory.main_hand(), Some(powder));
        assert!(!inventory.exchange_cauldron_bucket(take, draw));
        let pour = inventory.plan_cauldron_bucket(Hand::Main, refill).unwrap();
        assert!(inventory.exchange_cauldron_bucket(pour, refill));
        assert_eq!(inventory.main_hand(), Some(empty));
        assert!(!inventory.exchange_cauldron_bucket(pour, refill));
    }

    #[test]
    fn exact_cauldron_bucket_exchange_refuses_untrusted_stacks_and_stale_or_replayed_tokens() {
        let mut inventory = Inventory::default();
        let bucket = ItemStack::new(morecore_data::item_by_name("bucket").unwrap(), 1);
        let water_bucket = ItemStack::new(morecore_data::item_by_name("water_bucket").unwrap(), 1);
        inventory.set(HOTBAR_START, Some(bucket));
        assert!(
            inventory
                .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::Draw)
                .is_none()
        );
        inventory.set_plain(HOTBAR_START, ItemStack { count: 2, ..bucket });
        assert!(
            inventory
                .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::Draw)
                .is_none()
        );
        inventory.set_plain(HOTBAR_START, bucket);
        let first = inventory
            .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::Draw)
            .unwrap();
        inventory.select(1);
        inventory.select(0);
        assert!(!inventory.exchange_cauldron_bucket(first, CauldronBucketUse::Draw));
        let current = inventory
            .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::Draw)
            .unwrap();
        assert!(inventory.exchange_cauldron_bucket(current, CauldronBucketUse::Draw));
        assert_eq!(inventory.get(HOTBAR_START), Some(water_bucket));
        assert!(!inventory.exchange_cauldron_bucket(current, CauldronBucketUse::Draw));
        let refill = inventory
            .plan_cauldron_bucket(Hand::Main, CauldronBucketUse::Refill)
            .unwrap();
        assert!(!inventory.exchange_cauldron_bucket(refill, CauldronBucketUse::Draw));
        assert!(inventory.exchange_cauldron_bucket(refill, CauldronBucketUse::Refill));
        assert_eq!(inventory.get(HOTBAR_START), Some(bucket));
        assert!(!inventory.exchange_cauldron_bucket(refill, CauldronBucketUse::Refill));
    }

    #[test]
    fn cauldron_offhand_uses_only_its_attestation_and_own_slot() {
        let mut inv = Inventory::default();
        let bucket = ItemStack::new(morecore_data::item_by_name("bucket").unwrap(), 1);
        let full = ItemStack::new(morecore_data::item_by_name("water_bucket").unwrap(), 1);
        inv.set(OFFHAND, Some(bucket));
        assert!(
            inv.plan_cauldron_bucket(Hand::Off, CauldronBucketUse::Draw)
                .is_none()
        );
        inv.set_plain(OFFHAND, bucket);
        assert!(
            inv.plan_cauldron_bucket(Hand::Main, CauldronBucketUse::Draw)
                .is_none()
        );
        let stale = inv
            .plan_cauldron_bucket(Hand::Off, CauldronBucketUse::Draw)
            .unwrap();
        inv.swap_hands();
        inv.swap_hands();
        assert!(!inv.exchange_cauldron_bucket(stale, CauldronBucketUse::Draw));
        let draw = inv
            .plan_cauldron_bucket(Hand::Off, CauldronBucketUse::Draw)
            .unwrap();
        inv.select(1);
        assert!(inv.exchange_cauldron_bucket(draw, CauldronBucketUse::Draw));
        assert_eq!(inv.off_hand(), Some(full));
        assert_eq!(inv.main_hand(), None);
        let refill = inv
            .plan_cauldron_bucket(Hand::Off, CauldronBucketUse::Refill)
            .unwrap();
        assert!(inv.exchange_cauldron_bucket(refill, CauldronBucketUse::Refill));
        assert_eq!(inv.off_hand(), Some(bucket));
        assert_eq!(inv.main_hand(), None);
        assert!(!inv.exchange_cauldron_bucket(refill, CauldronBucketUse::Refill));
    }

    #[test]
    fn ordinary_window_throw_keeps_cursor_and_special_slots_out_of_the_transaction() {
        let mut inv = Inventory::default();
        inv.set_plain(MAIN_START, named("stone", 5));
        inv.set_plain(CRAFT_START, named("stone", 5));
        inv.set_plain(OFFHAND, named("stone", 5));
        inv.set(MAIN_START + 1, Some(named("stone", 5)));
        for excluded in [CRAFT_START, HEAD, MAIN_START + 1] {
            assert_eq!(inv.plain_window_throw(excluded as i16, false, false), None);
        }

        let slot = MAIN_START as i16;
        assert!(inv.click_plain_right(slot));
        assert_eq!(inv.plain_window_throw(slot, false, false), None);
        assert!(inv.click_plain_left(slot));

        let _ = inv.take_changes();
        let state = inv.state_id();
        let one = inv.plain_window_throw(slot, false, false).unwrap();
        assert_eq!(one, named("stone", 1));
        assert!(!inv.commit_plain_window_throw(slot, false, false, named("dirt", 1)));
        assert!(inv.commit_plain_window_throw(slot, false, false, one));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 4)));
        assert_ne!(inv.take_changes().unwrap().state_id, state);
        assert_eq!(inv.plain_window_throw(slot, true, false), Some(named("stone", 4)));
        assert!(inv.commit_plain_window_throw(slot, true, false, named("stone", 4)));
        assert!(!inv.commit_plain_window_throw(slot, true, false, named("stone", 4)));
        assert_eq!(inv.get(MAIN_START), None);
    }

    #[test]
    fn offhand_window_throw_keeps_the_selected_stack_and_revokes_old_hand_tokens() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 5));
        inv.set_plain(OFFHAND, named("stone", 3));
        let old_hand = inv.plan_plain_hand(Hand::Off, false).unwrap();
        let slot = OFFHAND as i16;
        let one = named("stone", 1);
        assert!(inv.commit_plain_window_throw(slot, false, false, one));
        assert_ne!(inv.plan_plain_hand(Hand::Off, false), Some(old_hand));
        assert_eq!(inv.get(OFFHAND), Some(named("stone", 2)));
        assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 5)));
        assert!(inv.commit_plain_window_throw(slot, true, false, named("stone", 2)));
        assert!(inv.plan_plain_hand(Hand::Off, false).is_none());
        assert!(!inv.commit_plain_window_throw(slot, true, false, named("stone", 2)));
        inv.set(OFFHAND, Some(one));
        assert_eq!(inv.plain_window_throw(slot, false, false), None);
    }

    #[test]
    fn crafting_input_throw_only_debits_the_authoritative_ingredient_and_updates_preview() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("oak_log", 3));
        inv.set_plain(OFFHAND, named("oak_log", 3));
        let slot = CRAFT_START as i16;
        let one = named("oak_log", 1);
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert_eq!(inv.plain_window_throw(slot, false, false), None);
        assert_eq!(inv.plain_window_throw(CRAFT_RESULT as i16, false, true), None);
        assert_eq!(inv.plain_window_throw(HEAD as i16, false, true), None);
        assert_eq!(inv.plain_window_throw(slot, false, true), Some(one));
        assert!(!inv.commit_plain_window_throw(slot, false, true, named("oak_log", 2)));
        assert!(inv.commit_plain_window_throw(slot, false, true, one));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 2)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert!(inv.commit_plain_window_throw(slot, true, true, named("oak_log", 2)));
        assert_eq!(inv.get(CRAFT_RESULT), None);
        assert!(!inv.commit_plain_window_throw(slot, true, true, named("oak_log", 2)));
        assert_eq!(inv.get(OFFHAND), Some(named("oak_log", 3)));
        inv.set(CRAFT_START, Some(one));
        assert_eq!(inv.plain_window_throw(slot, false, true), None);
    }

    #[test]
    fn cursor_drop_uses_authoritative_count_and_advances_window_state() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 5));
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        inv.take_changes().unwrap();
        let initial = inv.state_id();
        let one = inv.plain_cursor_drop(false).unwrap();
        assert_eq!(one, named("stone", 1));
        assert!(!inv.commit_plain_cursor_drop(false, named("stone", 63)));
        assert_eq!(inv.cursor(), Some(named("stone", 5)));
        assert!(inv.commit_plain_cursor_drop(false, one));
        assert_eq!(inv.cursor(), Some(named("stone", 4)));
        assert_ne!(inv.take_changes().unwrap().state_id, initial);
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 4)));
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert!(inv.commit_plain_cursor_drop(true, named("stone", 4)));
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.get(HOTBAR_START), None);
        assert!(!inv.commit_plain_cursor_drop(false, one));
    }

    #[test]
    fn craft_result_throw_requires_whole_attested_result_and_empty_cursor() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 1));
        inv.set_plain(CRAFT_START, named("oak_log", 1));
        let full = named("oak_planks", 4);
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert_eq!(inv.plain_craft_result_throw(), None);
        assert!(!inv.commit_plain_craft_result_throw(full));
        assert!(inv.click_plain_left(HOTBAR_START as i16));

        assert_eq!(inv.plain_craft_result_throw(), Some(full));
        assert!(!inv.commit_plain_craft_result_throw(named("oak_planks", 1)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert!(inv.commit_plain_craft_result_throw(full));
        assert!(!inv.commit_plain_craft_result_throw(full));
        assert_eq!(inv.plain_craft_result_throw(), None);
        assert_eq!(inv.get(CRAFT_START), None);
        assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 1)));
        assert_eq!(inv.cursor(), None);
    }

    #[test]
    fn right_click_crafting_output_never_splits_its_recipe_result() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("oak_log", 3));
        inv.set_plain(HOTBAR_START, named("stone", 1));
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, false));
        assert_eq!(inv.cursor(), Some(named("stone", 1)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 3)));
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        for crafted in 1..=3 {
            assert!(inv.click_plain_crafting(CRAFT_RESULT as i16, false));
            assert_eq!(inv.cursor(), Some(named("oak_planks", 4 * crafted)));
            assert_eq!(
                inv.get(CRAFT_START),
                (crafted < 3).then(|| named("oak_log", 3 - crafted))
            );
        }
        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, false));
        assert_eq!(inv.cursor(), Some(named("oak_planks", 12)));
    }

    #[test]
    fn matching_craft_cursor_takes_only_whole_results_with_reserved_capacity() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("oak_planks", 60));
        inv.set_plain(CRAFT_START, named("oak_log", 2));
        assert!(inv.click_plain_right(HOTBAR_START as i16));
        assert_eq!(inv.cursor(), Some(named("oak_planks", 30)));
        assert!(inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert_eq!(inv.cursor(), Some(named("oak_planks", 34)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert_eq!(inv.cursor(), Some(named("oak_planks", 34)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert!(inv.close_plain_crafting());
        assert_eq!(inv.get(HOTBAR_START), Some(named("oak_planks", 64)));
        assert_eq!(inv.get(HOTBAR_START + 1), Some(named("oak_log", 1)));
    }

    #[test]
    fn matching_craft_cursor_can_chain_one_click_at_a_time_until_preview_is_empty() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("oak_log", 2));
        for count in [4, 8] {
            assert!(inv.click_plain_crafting(CRAFT_RESULT as i16, true));
            assert_eq!(inv.cursor(), Some(named("oak_planks", count)));
        }
        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert!(inv.close_plain_crafting());
        assert_eq!(inv.main_hand(), Some(named("oak_planks", 8)));
    }

    #[test]
    fn crafting_output_number_and_f_take_one_recipe_each_only_into_empty_slots() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("oak_log", 3));
        inv.set(OFFHAND, Some(named("stone", 1)));
        assert!(!inv.take_crafting_output_into(40));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 3)));
        assert!(inv.take_crafting_output_into(8));
        assert_eq!(inv.get(HOTBAR_START + 8), Some(named("oak_planks", 4)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 2)));
        assert!(!inv.take_crafting_output_into(8));
        assert!(!inv.take_crafting_output_into(9));
        inv.set(OFFHAND, None);
        assert!(inv.click_plain_left((HOTBAR_START + 8) as i16));
        assert!(!inv.take_crafting_output_into(40));
        assert!(inv.close_plain_cursor());
        assert!(inv.take_crafting_output_into(40));
        assert_eq!(inv.get(OFFHAND), Some(named("oak_planks", 4)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert!(inv.take_crafting_output_into(7));
        assert_eq!(inv.get(CRAFT_RESULT), None);
        assert!(!inv.take_crafting_output_into(6));
        assert_eq!(inv.cursor(), None);
    }

    #[test]
    fn crafting_swap_refreshes_preview_and_refunds_grid_without_using_cursor() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("oak_log", 3));
        inv.set_plain(OFFHAND, named("stone", 5));
        let old = inv.plan_plain_drop(false).unwrap();
        assert!(inv.click_plain_crafting_swap(CRAFT_START as i16, 0));
        assert_eq!(inv.main_hand(), None);
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert!(!inv.commit_plain_drop(old));
        assert!(!inv.click_plain_crafting_swap(CRAFT_RESULT as i16, 40));
        assert!(inv.click_plain_crafting_swap(CRAFT_START as i16, 40));
        assert_eq!(inv.off_hand(), Some(named("oak_log", 3)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("stone_button", 1)));
        assert_eq!(inv.cursor(), None);
        assert!(inv.close_plain_crafting());
        assert_eq!(inv.main_hand(), Some(named("stone", 5)));
        assert_eq!(inv.off_hand(), Some(named("oak_log", 3)));
        assert_eq!(inv.get(CRAFT_RESULT), None);
    }

    #[test]
    fn crafting_swap_refuses_opaque_endpoints_and_nonempty_cursor() {
        let mut inv = Inventory::default();
        inv.set(CRAFT_START, Some(named("stone", 2)));
        inv.set_plain(HOTBAR_START + 1, named("oak_log", 1));
        assert!(!inv.click_plain_crafting_swap((CRAFT_START + 1) as i16, 1));
        inv.set(CRAFT_START, None);
        inv.set(OFFHAND, Some(named("stone", 2)));
        assert!(!inv.click_plain_crafting_swap(CRAFT_START as i16, 40));
        assert!(inv.click_plain_left((HOTBAR_START + 1) as i16));
        assert!(!inv.click_plain_crafting_swap(CRAFT_START as i16, 1));
        for (slot, key) in [(0, 0), (5, 0), (-1, 0), (1, -1), (1, 39)] {
            assert!(!inv.click_plain_crafting_swap(slot, key));
        }
    }

    #[test]
    fn offhand_window_swap_moves_trusted_stacks_and_invalidates_selected_token() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 5));
        inv.set_plain(OFFHAND, named("cobblestone", 3));
        let before = inv.plan_plain_drop(false).unwrap();
        assert!(inv.click_plain_offhand_swap(HOTBAR_START as i16));
        assert_eq!(inv.get(HOTBAR_START), Some(named("cobblestone", 3)));
        assert_eq!(inv.get(OFFHAND), Some(named("stone", 5)));
        assert!(!inv.commit_plain_drop(before), "stale selected token");
        assert!(inv.click_plain_offhand_swap(MAIN_START as i16));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 5)));
        assert_eq!(inv.get(OFFHAND), None);
    }

    #[test]
    fn offhand_window_swap_refuses_opaque_endpoints_special_target_and_nonempty_cursor() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 5));
        inv.set(OFFHAND, Some(named("cobblestone", 3)));
        assert!(!inv.click_plain_offhand_swap(HOTBAR_START as i16));
        inv.set_plain(OFFHAND, named("cobblestone", 3));
        inv.set(MAIN_START, Some(named("stone", 2)));
        assert!(!inv.click_plain_offhand_swap(MAIN_START as i16));
        for slot in [-1, 0, 1, 5, 8, 45, 46] {
            assert!(!inv.click_plain_offhand_swap(slot));
        }
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert!(!inv.click_plain_offhand_swap(HOTBAR_START as i16));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 5)));
        assert_eq!(inv.get(OFFHAND), Some(named("cobblestone", 3)));
    }

    #[test]
    fn shift_ingredient_merges_across_bands_before_first_empty_and_updates_preview() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("oak_log", 63));
        inv.set_plain(CRAFT_START + 3, named("oak_log", 3));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert!(inv.shift_crafting_input((CRAFT_START + 3) as i16));
        assert_eq!(inv.get(HOTBAR_START), Some(named("oak_log", 64)));
        assert_eq!(inv.get(MAIN_START), Some(named("oak_log", 2)));
        assert_eq!(inv.get(CRAFT_START + 3), None);
        assert!(inv.get(CRAFT_RESULT).is_none());
        assert!(!inv.shift_crafting_input(CRAFT_RESULT as i16));
        assert!(!inv.shift_crafting_input(OFFHAND as i16));
    }

    #[test]
    fn shift_ingredient_keeps_remainder_and_refuses_opaque_sources() {
        let mut inv = Inventory::default();
        for slot in MAIN_START..OFFHAND {
            inv.set_plain(slot, named("stone", 64));
        }
        inv.set_plain(MAIN_START, named("oak_log", 63));
        inv.set(CRAFT_START, Some(named("oak_log", 2)));
        assert!(!inv.shift_crafting_input(CRAFT_START as i16));
        inv.set_plain(CRAFT_START, named("oak_log", 2));
        assert!(inv.shift_crafting_input(CRAFT_START as i16));
        assert_eq!(inv.get(MAIN_START), Some(named("oak_log", 64)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert!(!inv.shift_crafting_input(CRAFT_START as i16));
    }

    #[test]
    fn shift_crafting_repeats_into_reverse_empty_slot_and_never_uses_cursor() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("oak_log", 3));
        assert!(inv.shift_crafting_result());
        assert_eq!(inv.get(OFFHAND - 1), Some(named("oak_planks", 12)));
        assert_eq!(inv.get(CRAFT_START), None);
        assert!(inv.cursor().is_none());
        assert!(!inv.shift_crafting_result());
    }

    #[test]
    fn shift_crafting_only_consumes_recipes_with_whole_output_capacity() {
        let mut inv = Inventory::default();
        for slot in MAIN_START..OFFHAND {
            inv.set_plain(slot, named("stone", 64));
        }
        inv.set_plain(MAIN_START, named("oak_planks", 61));
        inv.set_plain(CRAFT_START, named("oak_log", 2));
        assert!(!inv.shift_crafting_result());
        assert_eq!(inv.get(MAIN_START), Some(named("oak_planks", 61)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 2)));
        inv.set_plain(HOTBAR_START, named("oak_planks", 62));
        assert!(inv.shift_crafting_result());
        assert_eq!(inv.get(HOTBAR_START), Some(named("oak_planks", 64)));
        assert_eq!(inv.get(MAIN_START), Some(named("oak_planks", 63)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert!(!inv.shift_crafting_result());
    }

    #[test]
    fn offhand_food_tokens_are_slot_bound_single_use_and_reject_untrusted_restores() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("apple", 2));
        inv.set_plain(OFFHAND, named("mushroom_stew", 1));
        let stew = inv.plan_plain_food(Hand::Off).unwrap();
        assert_eq!(stew.stack(), named("mushroom_stew", 1));
        assert!(!inv.commit_plain_drop(stew));
        assert!(!inv.clone().commit_plain_consumption(stew, Some(named("bowl", 1))));
        inv.swap_hands();
        inv.swap_hands();
        assert!(!inv.commit_plain_consumption(stew, Some(named("bowl", 1))));

        let stew = inv.plan_plain_food(Hand::Off).unwrap();
        let apple = inv.plan_plain_food(Hand::Main).unwrap();
        assert!(inv.commit_plain_consumption(stew, Some(named("bowl", 1))));
        assert_eq!(inv.off_hand(), Some(named("bowl", 1)));
        assert_eq!(inv.plan_plain_food(Hand::Main), Some(apple));
        assert!(!inv.commit_plain_consumption(stew, None));

        inv.set(OFFHAND, Some(named("mushroom_stew", 1)));
        assert!(inv.plan_plain_food(Hand::Off).is_none());
    }

    #[test]
    fn offhand_food_decrements_one_attested_item_in_place() {
        let mut inv = Inventory::default();
        inv.set_plain(OFFHAND, named("apple", 2));
        let apple = inv.plan_plain_food(Hand::Off).unwrap();
        assert!(inv.commit_plain_consumption(apple, None));
        assert_eq!(inv.off_hand(), Some(named("apple", 1)));
        assert!(!inv.commit_plain_consumption(apple, None));
        assert!(inv.commit_plain_consumption(inv.plan_plain_food(Hand::Off).unwrap(), None));
        assert_eq!(inv.off_hand(), None);
        assert!(inv.plan_plain_food(Hand::Off).is_none());
    }

    #[test]
    fn exact_plain_right_drag_is_atomic_and_refunds_unfinished_gestures() {
        let mut inv = Inventory::default();
        inv.set_plain(36, named("stone", 5));
        assert!(inv.click_plain_left(36));
        assert!(!inv.click_plain_drag(-999, 6));
        assert!(inv.click_plain_drag(-999, 4));
        for slot in [9, 9, 10] {
            assert!(inv.click_plain_drag(slot, 5));
        }
        assert_eq!(inv.get(9), None);
        assert_eq!(inv.cursor(), Some(named("stone", 5)));
        assert!(inv.click_plain_drag(-999, 6));
        assert_eq!(inv.get(9), Some(named("stone", 1)));
        assert_eq!(inv.get(10), Some(named("stone", 1)));
        assert_eq!(inv.cursor(), Some(named("stone", 3)));
        assert!(inv.click_plain_drag(-999, 4));
        assert!(inv.click_plain_drag(11, 5));
        inv.set(11, Some(named("dirt", 1)));
        assert!(!inv.click_plain_drag(-999, 6));
        assert_eq!(inv.get(11), Some(named("dirt", 1)));
        assert!(inv.click_plain_drag(-999, 4));
        assert!(inv.click_plain_drag(12, 5));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(12), None);
        assert_eq!(inv.get(36), Some(named("stone", 3)));
        assert!(!inv.click_plain_drag(-999, 6));
    }

    #[test]
    fn exact_plain_drag_can_return_part_into_its_split_source() {
        for (start, add, finish) in [(0, 1, 2), (4, 5, 6)] {
            let mut inv = Inventory::default();
            inv.set_plain(36, named("stone", 5));
            assert!(inv.click_plain_right(36));
            assert!(inv.click_plain_drag(-999, start));
            for slot in [36, 36, 9] {
                assert!(inv.click_plain_drag(slot, add));
            }
            assert_eq!(inv.get(36), Some(named("stone", 2)));
            assert_eq!(inv.get(9), None);
            assert!(inv.click_plain_drag(-999, finish));
            assert_eq!(inv.get(36), Some(named("stone", 3)));
            assert_eq!(inv.get(9), Some(named("stone", 1)));
            assert_eq!(inv.cursor(), Some(named("stone", 1)));
            assert!(inv.close_plain_cursor());
            assert_eq!(inv.get(36), Some(named("stone", 4)));
        }
    }

    #[test]
    fn exact_plain_left_drag_splits_with_caps_and_rejects_mixed_modes() {
        let mut inv = Inventory::default();
        inv.set_plain(36, named("stone", 7));
        inv.set_plain(9, named("stone", 63));
        assert!(inv.click_plain_left(36));
        assert!(inv.click_plain_drag(-999, 0));
        assert!(inv.click_plain_drag(9, 1));
        assert!(!inv.click_plain_drag(-999, 6));
        assert!(!inv.click_plain_drag(-999, 2));
        assert!(inv.click_plain_drag(-999, 0));
        for slot in [9, 9, 10] {
            assert!(inv.click_plain_drag(slot, 1));
        }
        assert_eq!(inv.cursor(), Some(named("stone", 7)));
        assert_eq!(inv.get(9), Some(named("stone", 63)));
        assert!(inv.click_plain_drag(-999, 2));
        assert_eq!(inv.get(9), Some(named("stone", 64)));
        assert_eq!(inv.get(10), Some(named("stone", 3)));
        assert_eq!(inv.cursor(), Some(named("stone", 3)));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(36), Some(named("stone", 3)));
    }

    #[test]
    fn exact_plain_collect_from_split_cursor_keeps_a_refundable_source() {
        let mut inv = Inventory::default();
        inv.set_plain(36, named("stone", 5));
        inv.set_plain(37, named("stone", 64));
        assert!(inv.click_plain_right(36));
        assert_eq!(inv.cursor(), Some(named("stone", 3)));
        assert!(inv.click_plain_collect(9, 0));
        assert_eq!(inv.get(36), None);
        assert_eq!(inv.get(37), Some(named("stone", 5)));
        assert_eq!(inv.cursor(), Some(named("stone", 64)));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(36), Some(named("stone", 64)));

        let mut inv = Inventory::default();
        inv.set_plain(36, named("stone", 5));
        inv.set_plain(37, named("stone", 63));
        assert!(inv.click_plain_right(36));
        assert!(!inv.click_plain_collect(9, 1));
        assert_eq!(inv.get(36), Some(named("stone", 2)));
        assert_eq!(inv.get(37), Some(named("stone", 63)));
        assert_eq!(inv.cursor(), Some(named("stone", 3)));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(36), Some(named("stone", 5)));
    }

    #[test]
    fn double_click_collects_partial_first_in_click_direction_and_refunds() {
        for button in [0, 1] {
            let mut inv = Inventory::default();
            inv.set_plain(HOTBAR_START, named("stone", 5));
            inv.set_plain(MAIN_START, named("stone", 64));
            inv.set_plain(MAIN_START + 1, named("stone", 40));
            inv.set_plain(MAIN_START + 2, named("stone", 30));
            inv.set(MAIN_START + 3, Some(named("stone", 7))); // opaque
            inv.set_plain(OFFHAND, named("stone", 9));
            assert!(inv.click_plain_left(HOTBAR_START as i16));
            assert!(!inv.click_plain_collect(MAIN_START as i16, button));
            assert!(!inv.click_plain_collect(1, button));
            assert!(!inv.click_plain_collect(HOTBAR_START as i16, 2));
            assert!(inv.click_plain_collect(HOTBAR_START as i16, button));
            let (left, right) = if button == 0 {
                (None, Some(11))
            } else {
                (Some(11), None)
            };
            assert_eq!(inv.get(MAIN_START), Some(named("stone", 64)));
            assert_eq!(inv.get(MAIN_START + 1).map(|s| s.count), left);
            assert_eq!(inv.get(MAIN_START + 2).map(|s| s.count), right);
            assert_eq!(inv.get(MAIN_START + 3), Some(named("stone", 7)));
            assert_eq!(inv.get(OFFHAND), Some(named("stone", 9)));
            assert!(!inv.click_plain_collect(HOTBAR_START as i16, button));
            assert!(inv.close_plain_cursor());
            assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 64)));
        }
    }

    #[test]
    fn double_click_refunds_to_split_origin_even_when_it_started_occupied() {
        let mut inv = Inventory::default();
        inv.set_plain(MAIN_START, named("stone", 5));
        inv.set_plain(MAIN_START + 1, named("stone", 64));
        assert!(inv.click_plain_right(MAIN_START as i16));
        assert!(inv.click_plain_collect(HOTBAR_START as i16, 0));
        assert_eq!(inv.get(MAIN_START), None);
        assert_eq!(inv.cursor(), Some(named("stone", 64)));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 64)));
        assert_eq!(inv.get(MAIN_START + 1), Some(named("stone", 5)));
    }

    #[test]
    fn exact_crafted_wooden_shovel_is_plain_but_generic_rewrite_is_not() {
        use super::super::workbench::Workbench;
        let plank = named("oak_planks", 2);
        let sticks = named("stick", 3);
        let shovel = named("wooden_shovel", 1);
        for col in 0..3 {
            let mut inv = Inventory::default();
            inv.set_plain(36, plank);
            inv.set_plain(37, sticks);
            let before = inv.workbench_backpack().unwrap();
            let mut bench = Workbench::new(1, morecore_types::BlockPos::new(0, 0, 0), before);
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(1 + col, 1));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(4 + col, 1));
            assert!(bench.pickup(38, 0));
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(inv.workbench_backpack(), Some(before));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(7 + col, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.contents().0[0], Some(shovel));
            let edit = bench.craft_plan(false).unwrap();
            assert!(inv.apply_workbench_backpack(&before, &edit.backpack));
            assert_eq!(inv.get(36), Some(named("oak_planks", 1)));
            assert_eq!(inv.get(37), Some(named("stick", 1)));
            assert_eq!(inv.known_window_stack(44), Some((shovel, 1)));
            assert!(!inv.apply_workbench_backpack(&before, &edit.backpack));
            let mut modern_creative = inv.clone();
            modern_creative.set_known(44, Some(shovel));
            assert_eq!(modern_creative.get(44), Some(shovel));
            assert!(modern_creative.known_window_stack(44).is_none());
            inv.set(44, Some(shovel));
            assert_eq!(inv.get(44), Some(shovel));
            assert!(inv.known_window_stack(44).is_none());
            assert!(inv.workbench_backpack().is_none());
        }
    }

    #[test]
    fn numbered_shovel_craft_wear_rejects_rewrites_and_breaks_exactly_once() {
        use super::super::workbench::Workbench;
        let mut inv = Inventory::default();
        inv.set_plain(36, named("oak_planks", 1));
        inv.set_plain(37, named("stick", 2));
        let before = inv.workbench_backpack().unwrap();
        let mut bench = Workbench::new(1, morecore_types::BlockPos::new(0, 0, 0), before);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(4, 1));
        assert!(bench.pickup(7, 0));
        let output = bench.craft_into_hotbar(2).unwrap();
        let shovel = named("wooden_shovel", 1);
        assert!(!inv.apply_numbered_shovel_craft(&before, &output, 1));
        assert_eq!(inv.workbench_backpack(), Some(before));
        assert!(inv.apply_numbered_shovel_craft(&before, &output, 2));
        assert!(!inv.apply_numbered_shovel_craft(&before, &output, 2));
        inv.select(2);
        let token = inv.plan_shovel_wear().unwrap();
        let mut generic = inv.clone();
        generic.set_known(38, Some(shovel));
        assert!(generic.plan_shovel_wear().is_none());
        generic.set_plain(38, shovel);
        assert!(generic.plan_shovel_wear().is_none());
        let mut moved = inv.clone();
        moved.swap_slots(38, 39);
        moved.select(3);
        assert!(moved.plan_shovel_wear().is_none());
        inv.select(3);
        inv.select(2);
        assert!(!inv.commit_shovel_wear(token));
        for damage in 0..59 {
            assert_eq!(inv.main_hand(), Some(shovel.with_damage(damage)));
            let plan = inv.plan_shovel_wear().unwrap();
            assert!(inv.commit_shovel_wear(plan));
            assert!(!inv.commit_shovel_wear(plan));
        }
        assert!(inv.main_hand().is_none());
        assert!(inv.plan_shovel_wear().is_none());
    }

    #[test]
    fn hoe_wear_requires_issued_provenance_and_an_exact_current_single_use_token() {
        let tool = named("wooden_hoe", 1);
        let mut inv = Inventory::default();
        let slot = inv.selected_slot();
        inv.set_known(slot, Some(tool));
        assert!(inv.plan_hoe_wear(Hand::Main).is_none());
        assert!(!inv.issue_hoe(slot, tool.item));
        inv.set(slot, None);
        assert!(inv.insert_plain(tool).is_none());
        assert!(inv.plan_hoe_wear(Hand::Main).is_none());
        inv.set(slot, None);
        assert!(inv.issue_hoe(slot, tool.item));
        let issued = inv.plan_hoe_wear(Hand::Main).unwrap();
        assert_eq!(inv.main_hand(), Some(tool));
        assert!(!inv.clone().commit_hoe_wear(issued));
        assert!(inv.commit_hoe_wear(issued));
        assert!(!inv.commit_hoe_wear(issued));
        assert_eq!(inv.main_hand(), Some(tool.with_damage(1)));

        let stale = inv.plan_hoe_wear(Hand::Main).unwrap();
        inv.swap_slots(slot, OFFHAND);
        assert!(inv.plan_hoe_wear(Hand::Main).is_none());
        inv.swap_slots(slot, OFFHAND);
        assert!(!inv.commit_hoe_wear(stale));
        let stale_again = inv.plan_hoe_wear(Hand::Main).unwrap();
        inv.select(1);
        inv.select(0);
        assert!(!inv.commit_hoe_wear(stale_again));
        inv.set_known(slot, Some(tool.with_damage(1)));
        assert!(inv.plan_hoe_wear(Hand::Main).is_none());
    }

    #[test]
    fn exact_offhand_hoe_wear_requires_empty_main_and_stays_in_its_slot() {
        let mut inv = Inventory::default();
        let hoe = named("wooden_hoe", 1);
        let selected = inv.selected_slot();
        inv.set(OFFHAND, Some(hoe));
        assert!(inv.plan_hoe_wear(Hand::Off).is_none());
        inv.set(OFFHAND, None);
        assert!(inv.issue_hoe(selected, hoe.item));
        let before_swap = inv.plan_hoe_wear(Hand::Main).unwrap();
        inv.swap_hands();
        assert!(!inv.commit_hoe_wear(before_swap));
        let plan = inv.plan_hoe_wear(Hand::Off).unwrap();
        inv.set(selected, Some(named("stone", 1)));
        assert!(!inv.commit_hoe_wear(plan));
        assert_eq!(inv.off_hand(), Some(hoe));
        inv.set(selected, None);
        let accepted = inv.plan_hoe_wear(Hand::Off).unwrap();
        assert!(inv.commit_hoe_wear(accepted));
        assert!(!inv.commit_hoe_wear(accepted));
        assert_eq!(inv.off_hand(), Some(hoe.with_damage(1)));
        assert!(inv.main_hand().is_none());
    }

    #[test]
    fn mature_hoe_wear_breaks_at_its_canonical_limit_and_cannot_replay() {
        let tool = named("golden_hoe", 1).with_damage(31);
        let mut inv = Inventory::default();
        inv.set_trusted_hoe(inv.selected_slot(), tool);
        let last = inv.plan_hoe_wear(Hand::Main).unwrap();
        assert!(inv.commit_hoe_wear(last));
        assert_eq!(inv.main_hand(), None);
        assert!(!inv.commit_hoe_wear(last));
        assert!(inv.plan_hoe_wear(Hand::Main).is_none());
    }

    #[test]
    fn prepared_chest_adoption_keeps_untouched_slots_selected_identity_and_sync() {
        let mut inv = Inventory::default();
        inv.set_plain(MAIN_START, named("stone", 7));
        inv.set_plain(HOTBAR_START + 8, named("granite", 2));
        inv.select(8);
        inv.set_plain(CRAFT_START, named("oak_log", 1));
        inv.set_known(HEAD, Some(named("iron_helmet", 1)));
        inv.set_known(OFFHAND, Some(named("shield", 1)));
        inv.take_changes().unwrap();
        let held = inv.plan_plain_drop(false).unwrap();
        let before = inv.prepared_chest_snapshot().unwrap();
        assert_eq!(before[0], Some(named("stone", 7)));
        assert_eq!(before[35], Some(named("granite", 2)));

        let mut after = before;
        after[0] = None;
        after[27] = Some(named("dirt", 5));
        assert!(inv.apply_prepared_chest_inventory(&before, &after));
        assert_eq!(inv.prepared_chest_snapshot(), Some(after));
        assert_eq!(inv.plan_plain_drop(false), Some(held));
        assert_eq!(inv.selected(), 8);
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert_eq!(inv.get(HEAD), Some(named("iron_helmet", 1)));
        assert_eq!(inv.get(OFFHAND), Some(named("shield", 1)));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(MAIN_START as i16, None), (HOTBAR_START as i16, after[27])]
        );
        assert!(inv.apply_prepared_chest_inventory(&after, &after));
        assert!(inv.take_changes().is_none());

        let mut changed_held = after;
        changed_held[35] = Some(named("granite", 1));
        assert!(inv.apply_prepared_chest_inventory(&after, &changed_held));
        assert_ne!(inv.plan_plain_drop(false), Some(held));
        assert_eq!(inv.take_changes().unwrap().slots, vec![(44, changed_held[35])]);
    }

    #[test]
    fn prepared_chest_adoption_refuses_unknown_special_cursor_and_malformed_without_writes() {
        let mut inv = Inventory::default();
        let ordinary = named("stone", 1);
        inv.set_known(MAIN_START, Some(ordinary));
        assert!(inv.prepared_chest_snapshot().is_none());
        assert!(!inv.apply_prepared_chest_inventory(&[None; 36], &[None; 36]));
        inv.set(MAIN_START, None);
        let pickaxe = morecore_data::item_by_name("wooden_pickaxe").unwrap();
        assert!(inv.issue_pickaxe(MAIN_START, pickaxe));
        assert!(inv.prepared_chest_snapshot().is_none());
        inv.set(MAIN_START, None);
        let sword = morecore_data::item_by_name("wooden_sword").unwrap();
        assert!(inv.issue_combat_gear(sword));
        assert!(inv.prepared_chest_snapshot().is_none());
        inv.set(HOTBAR_START, None);

        inv.set_plain(MAIN_START, ordinary);
        assert!(inv.click_plain_left(MAIN_START as i16));
        assert!(inv.prepared_chest_snapshot().is_none());
        assert!(inv.close_plain_cursor());
        inv.take_changes().unwrap();
        let before = inv.prepared_chest_snapshot().unwrap();
        let mut after = before;
        after[0] = None;
        for malformed in [
            named("stone", 65),
            ordinary.with_damage(1),
            ItemStack::new(pickaxe, 1),
            ItemStack::new(AIR_ITEM, 1),
            ItemStack::new(u16::MAX, 1),
        ] {
            after[35] = Some(malformed);
            assert!(!inv.apply_prepared_chest_inventory(&before, &after));
            assert_eq!(inv.prepared_chest_snapshot(), Some(before));
            assert!(inv.take_changes().is_none());
        }
        assert!(!inv.apply_prepared_chest_inventory(&[None; 36], &before));
        assert_eq!(inv.prepared_chest_snapshot(), Some(before));
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn plain_chest_source_accepts_only_attested_ordinary_main_and_hotbar_slots() {
        let mut inv = Inventory::default();
        let dirt = named("dirt", 3);
        inv.set_plain(9, dirt);
        inv.set_plain(44, dirt);
        // Attest these slot contents only in the fixture, to exercise the band checks.
        for slot in [1, HEAD, HEAD + 3, OFFHAND] {
            inv.set_plain(slot, dirt);
        }
        inv.set(10, Some(dirt));
        inv.set_plain(11, dirt.with_damage(1));
        inv.set_plain(12, named("wooden_pickaxe", 1));
        inv.set_plain(13, named("dirt", 65));
        inv.set_plain(14, named("dirt", 1));
        inv.set_known(14, inv.get(14)); // An identical client write revokes the proof.
        inv.take_changes().unwrap();

        assert_eq!(inv.plain_chest_source(9), Some(dirt));
        assert_eq!(inv.plain_chest_source(44), Some(dirt));
        for slot in [
            0,
            1,
            HEAD,
            HEAD + 3,
            10,
            11,
            12,
            13,
            14,
            OFFHAND,
            SLOTS,
            usize::MAX,
        ] {
            assert_eq!(inv.plain_chest_source(slot), None);
            assert!(!inv.debit_plain_chest_source(slot, dirt, None));
        }
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn exact_chest_receipt_merges_in_reverse_and_stale_plan_changes_nothing() {
        let stone = named("stone", 5);
        let mut inv = Inventory::default();
        inv.set_plain(44, named("stone", 62));
        inv.set_plain(39, named("stone", 63));
        let receipt = inv.plan_plain_chest_receipt(stone).unwrap();
        assert_eq!(
            receipt.edits,
            [
                (44, Some(named("stone", 62)), named("stone", 64)),
                (39, Some(named("stone", 63)), named("stone", 64)),
                (43, None, named("stone", 2)),
            ]
        );
        assert_eq!(receipt.remainder, None);
        inv.set(39, Some(named("stone", 63))); // same visible stack, provenance revoked
        assert!(!inv.apply_plain_chest_receipt(&receipt));
        assert_eq!(inv.get(44), Some(named("stone", 62)));
        assert_eq!(inv.get(43), None);
        let mut empty = Inventory::default();
        let receipt = empty.plan_plain_chest_receipt(stone).unwrap();
        assert!(empty.apply_plain_chest_receipt(&receipt));
        assert_eq!(empty.get(44), Some(stone));
        assert_eq!(empty.get(36), None);
        assert_eq!(empty.get(OFFHAND), None);
    }

    #[test]
    fn exact_partial_chest_receipt_projects_without_changing_provenance() {
        let mut inv = Inventory::default();
        for slot in MAIN_START..OFFHAND {
            inv.set_plain(slot, named("dirt", 64));
        }
        inv.set_plain(HOTBAR_START, named("stone", 62));
        let _ = inv.take_changes().unwrap();
        let five = named("stone", 5);
        let receipt = inv.plan_plain_chest_receipt(five).unwrap();
        assert_eq!(receipt.remainder, Some(named("stone", 3)));
        assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 62)));
        assert!(inv.take_changes().is_none());
        assert!(inv.apply_plain_chest_receipt(&receipt));
        assert_eq!(inv.get(HOTBAR_START), Some(named("stone", 64)));
        assert!(inv.plan_plain_chest_receipt(receipt.remainder.unwrap()).is_none());
        inv.set(OFFHAND, None);
        assert!(
            inv.plan_plain_chest_receipt(five).is_none(),
            "offhand is not a chest receipt slot"
        );
    }

    #[test]
    fn exact_partial_chest_debit_keeps_the_source_attested() {
        let mut inv = Inventory::default();
        let initial = named("stone", 64);
        let remaining = named("stone", 5);
        inv.insert_plain(initial);
        inv.take_changes().unwrap();
        let selected = inv.selected_slot();
        let pending_drop = inv.plan_plain_drop(false).unwrap();
        for wrong in [named("dirt", 5), named("stone", 64), named("stone", 0)] {
            assert!(!inv.debit_plain_chest_source(selected, initial, Some(wrong)));
        }
        assert!(inv.take_changes().is_none());
        assert_eq!(inv.plain_chest_source(selected), Some(initial));
        assert!(inv.debit_plain_chest_source(selected, initial, Some(remaining)));
        assert_eq!(inv.plain_chest_source(selected), Some(remaining));
        assert!(!inv.commit_plain_drop(pending_drop));
        assert!(!inv.debit_plain_chest_source(selected, initial, Some(remaining)));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            [(selected as i16, Some(remaining))]
        );
    }

    #[test]
    fn chest_take_is_exact_marks_dirty_and_clears_outstanding_selected_drop() {
        let mut inv = Inventory::default();
        let dirt = named("dirt", 3);
        inv.insert_plain(dirt);
        inv.take_changes().unwrap();
        let selected = inv.selected_slot();
        let plan = inv.plan_plain_drop(false).unwrap();
        assert!(!inv.debit_plain_chest_source(selected, named("dirt", 2), None));
        assert!(!inv.debit_plain_chest_source(selected, named("stone", 3), None));
        assert!(inv.take_changes().is_none());
        assert_eq!(inv.plain_chest_source(selected), Some(dirt));
        assert!(inv.debit_plain_chest_source(selected, dirt, None));
        assert!(!inv.debit_plain_chest_source(selected, dirt, None));
        assert!(!inv.commit_plain_drop(plan));
        assert_eq!(inv.get(selected), None);
        assert_eq!(inv.take_changes().unwrap().slots, [(selected as i16, None)]);
    }

    #[test]
    fn a_held_cursor_blocks_chest_take_from_other_attested_slots() {
        let mut inv = Inventory::default();
        let dirt = named("dirt", 3);
        inv.set_plain(9, dirt);
        inv.set_plain(10, dirt);
        assert!(inv.click_plain_left(9));
        inv.take_changes().unwrap();
        assert_eq!(inv.cursor(), Some(dirt));
        assert_eq!(inv.plain_chest_source(10), None);
        assert!(!inv.debit_plain_chest_source(10, dirt, None));
        assert_eq!(inv.get(10), Some(dirt));
        assert_eq!(inv.cursor(), Some(dirt));
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn combat_issue_is_slot_bound_and_generic_writes_or_transfers_revoke_proof() {
        let mut inv = Inventory::default();
        let sword_id = morecore_data::item_by_name("wooden_sword").unwrap();
        let helmet_id = morecore_data::item_by_name("iron_helmet").unwrap();
        let boots_id = morecore_data::item_by_name("iron_boots").unwrap();
        assert_eq!(inv.combat_armor(), Some([None; 4]));
        assert!(inv.issue_combat_gear(sword_id));
        assert!(inv.issue_combat_gear(helmet_id));
        assert!(inv.issue_combat_gear(boots_id));
        assert!(!inv.issue_combat_gear(sword_id));
        assert!(!inv.issue_combat_gear(helmet_id));
        let sword = inv.combat_sword().unwrap();
        let loadout = inv.combat_armor().unwrap();
        assert_eq!(loadout, [inv.get(5), None, None, inv.get(8)]);

        inv.set_known(HEAD, loadout[0]);
        assert_eq!(inv.combat_armor(), None);
        assert!(!inv.wear_combat_armor(loadout));
        assert_eq!(inv.get(8), loadout[3]);
        inv.swap_hands();
        inv.swap_hands();
        assert_eq!(inv.main_hand(), Some(sword));
        assert_eq!(inv.combat_sword(), None);
        assert!(!inv.wear_combat_sword(sword));
    }

    #[test]
    fn combat_wear_breaks_and_synchronizes_exact_equipment() {
        let mut inv = Inventory::default();
        let sword_id = morecore_data::item_by_name("iron_sword").unwrap();
        let chest = morecore_data::item_by_name("iron_chestplate").unwrap();
        let legs = morecore_data::item_by_name("iron_leggings").unwrap();
        assert!(inv.issue_combat_gear(sword_id));
        assert!(inv.issue_combat_gear(chest));
        assert!(inv.issue_combat_gear(legs));
        inv.take_changes().unwrap();

        let weapon = inv.combat_sword().unwrap();
        let worn = weapon.with_damage(1);
        assert!(inv.wear_combat_sword(weapon));
        assert!(!inv.wear_combat_sword(weapon));
        assert_eq!(inv.combat_sword(), Some(worn));
        assert_eq!(inv.equipment(EquipmentSlot::MainHand), Some(worn));
        assert_eq!(inv.take_changes().unwrap().slots, [(36, Some(worn))]);
        let last = weapon.with_damage(sword(weapon).unwrap().max_damage - 1);
        inv.set_trusted_combat(inv.selected_slot(), last);
        inv.take_changes().unwrap();
        assert!(inv.wear_combat_sword(last));
        assert_eq!(inv.combat_sword(), None);
        assert_eq!(inv.equipment(EquipmentSlot::MainHand), None);
        assert_eq!(inv.take_changes().unwrap().slots, [(36, None)]);

        let original = inv.combat_armor().unwrap();
        let chest = original[1].unwrap();
        let legs = original[2].unwrap();
        let almost_broken = chest.with_damage(armor(chest).unwrap().max_damage - 1);
        inv.set_trusted_combat(HEAD + 1, almost_broken);
        inv.take_changes();
        assert!(!inv.wear_combat_armor(original));
        assert!(inv.take_changes().is_none());
        let current = inv.combat_armor().unwrap();
        assert!(inv.wear_combat_armor(current));
        assert!(!inv.wear_combat_armor(current));
        assert_eq!(inv.equipment(EquipmentSlot::Chest), None);
        assert_eq!(
            inv.take_changes().unwrap().slots,
            [(6, None), (7, Some(legs.with_damage(1)))]
        );
    }

    #[test]
    fn clear_exact_plain_preflights_every_matching_stack_and_never_mutates_on_query() {
        let mut inventory = Inventory::default();
        let cobble = morecore_data::item_by_name("cobblestone").unwrap();
        let stone = morecore_data::item_by_name("stone").unwrap();
        inventory.set_plain(HOTBAR_START, ItemStack::new(cobble, 4));
        inventory.set_plain(OFFHAND, ItemStack::new(cobble, 2));
        inventory.set_plain(MAIN_START, ItemStack::new(stone, 10));
        let _ = inventory.take_changes();
        assert_eq!(inventory.clear_plain(cobble, Some(0)), Ok(6));
        assert!(inventory.take_changes().is_none());
        assert!(inventory.clear_plain(cobble, Some(7)).is_err());
        assert!(inventory.take_changes().is_none());
        inventory.set_known(OFFHAND, Some(ItemStack::new(cobble, 2)));
        assert!(inventory.clear_plain(cobble, Some(2)).is_err());
        assert_eq!(inventory.get(HOTBAR_START), Some(ItemStack::new(cobble, 4)));
        assert!(inventory.take_changes().is_none());
        inventory.set_plain(OFFHAND, ItemStack::new(cobble, 2));
        let _ = inventory.take_changes();
        assert_eq!(inventory.clear_plain(cobble, Some(5)), Ok(5));
        assert_eq!(inventory.get(HOTBAR_START), None);
        assert_eq!(inventory.get(OFFHAND), Some(ItemStack::new(cobble, 1)));
        assert_eq!(inventory.get(MAIN_START), Some(ItemStack::new(stone, 10)));
    }

    #[test]
    fn clear_all_plain_preflights_every_matching_stack_then_removes_over_one_stack() {
        let mut inventory = Inventory::default();
        let item = morecore_data::item_by_name("stone").unwrap();
        let other = morecore_data::item_by_name("stick").unwrap();
        inventory.set_plain(HOTBAR_START, ItemStack::new(item, 64));
        inventory.set_plain(MAIN_START, ItemStack::new(item, 7));
        inventory.set_plain(OFFHAND, ItemStack::new(item, 1));
        inventory.set_plain(MAIN_START + 1, ItemStack::new(other, 3));
        inventory.set_known(CRAFT_START, Some(ItemStack::new(item, 1)));
        let _ = inventory.take_changes();
        assert!(inventory.clear_plain(item, None).is_err());
        assert_eq!(inventory.get(HOTBAR_START), Some(ItemStack::new(item, 64)));
        assert_eq!(inventory.get(OFFHAND), Some(ItemStack::new(item, 1)));
        assert!(inventory.take_changes().is_none());
        inventory.set_plain(CRAFT_START, ItemStack::new(item, 1));
        let _ = inventory.take_changes();
        assert_eq!(inventory.clear_plain(item, Some(0)), Ok(73));
        assert_eq!(inventory.clear_plain(item, None), Ok(73));
        for slot in [HOTBAR_START, MAIN_START, OFFHAND, CRAFT_START] {
            assert_eq!(inventory.get(slot), None);
        }
        assert_eq!(inventory.get(MAIN_START + 1), Some(ItemStack::new(other, 3)));
        assert!(inventory.clear_plain(item, None).is_err());
    }

    #[test]
    fn chicken_feed_consumes_one_exact_attested_selected_seed_only() {
        let mut inv = Inventory::default();
        inv.set_known(HOTBAR_START, Some(named("wheat_seeds", 2)));
        assert!(inv.plan_chicken_feed().is_none());
        inv.set_plain(HOTBAR_START, named("wheat_seeds", 2));
        inv.set_plain(HOTBAR_START + 1, named("wheat_seeds", 2));
        let plan = inv.plan_chicken_feed().unwrap();
        inv.select(1);
        assert!(!inv.commit_chicken_feed(plan));
        inv.select(0);
        assert!(!inv.commit_chicken_feed(plan));
        let current = inv.plan_chicken_feed().unwrap();
        assert!(inv.commit_chicken_feed(current));
        assert_eq!(inv.main_hand(), Some(named("wheat_seeds", 1)));
        assert_eq!(inv.get(HOTBAR_START + 1), Some(named("wheat_seeds", 2)));
        assert!(!inv.commit_chicken_feed(current));
        inv.set_plain(HOTBAR_START, named("carrot", 1));
        assert!(inv.plan_chicken_feed().is_none());
    }

    #[test]
    fn chicken_feed_accepts_classic_crop_seeds_without_retargeting_debit() {
        for seed in ["beetroot_seeds", "melon_seeds", "pumpkin_seeds"] {
            let mut inv = Inventory::default();
            inv.set_plain(OFFHAND, named(seed, 2));
            assert!(inv.plan_chicken_feed().is_none());
            inv.set_known(HOTBAR_START, Some(named(seed, 2)));
            assert!(inv.plan_chicken_feed().is_none());
            inv.set_plain(HOTBAR_START, named(seed, 2));
            let stale = inv.plan_chicken_feed().unwrap();
            inv.set_plain(HOTBAR_START, named("wheat_seeds", 2));
            assert!(!inv.commit_chicken_feed(stale));
            assert_eq!(inv.main_hand(), Some(named("wheat_seeds", 2)));
            inv.set_plain(HOTBAR_START, named(seed, 2));
            let fresh = inv.plan_chicken_feed().unwrap();
            assert!(inv.commit_chicken_feed(fresh));
            assert!(!inv.commit_chicken_feed(fresh));
            assert_eq!(inv.main_hand(), Some(named(seed, 1)));
            assert_eq!(inv.get(OFFHAND), Some(named(seed, 2)));
        }
    }

    #[test]
    fn exact_plain_insert_does_not_consume_partial_capacity_or_modify_other_slots() {
        let mut inventory = Inventory::default();
        let cobble = morecore_data::item_by_name("cobblestone").unwrap();
        let stone = morecore_data::item_by_name("stone").unwrap();
        for slot in search_order() {
            inventory.set_plain(slot, ItemStack::new(stone, 64));
        }
        inventory.set_plain(HOTBAR_START, ItemStack::new(cobble, 63));
        let _ = inventory.take_changes();
        assert!(!inventory.insert_plain_exact(ItemStack::new(cobble, 2)));
        assert_eq!(inventory.get(HOTBAR_START), Some(ItemStack::new(cobble, 63)));
        assert!(inventory.take_changes().is_none());
        assert!(inventory.insert_plain_exact(ItemStack::new(cobble, 1)));
        assert_eq!(inventory.get(HOTBAR_START), Some(ItemStack::new(cobble, 64)));
        assert_eq!(
            inventory.take_changes().unwrap().slots,
            [(HOTBAR_START as i16, Some(ItemStack::new(cobble, 64)))]
        );
        inventory.set_known(HOTBAR_START, Some(ItemStack::new(cobble, 63)));
        assert!(!inventory.insert_plain_exact(ItemStack::new(cobble, 1)));
        assert_eq!(inventory.get(HOTBAR_START), Some(ItemStack::new(cobble, 63)));
    }

    #[test]
    fn plain_pickup_fills_the_selected_matching_stack_then_routes_exact_remainder() {
        let mut inventory = Inventory::default();
        inventory.set_plain(HOTBAR_START, named("stone", 4));
        inventory.set_plain(HOTBAR_START + 1, named("stone", 63));
        inventory.select(1);
        assert!(inventory.insert_plain(named("stone", 2)).is_none());
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 5)));
        assert_eq!(inventory.get(HOTBAR_START + 1), Some(named("stone", 64)));
        assert!(inventory.off_hand().is_none());

        // The selected slot gets no special trust and no empty-slot priority.
        inventory.select(3);
        inventory.set(HOTBAR_START + 3, Some(named("stone", 31)));
        assert!(inventory.insert_plain(named("stone", 1)).is_none());
        assert_eq!(inventory.get(HOTBAR_START + 3), Some(named("stone", 31)));
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 6)));
    }

    #[test]
    fn ground_pickup_merges_offhand_after_selected_only_when_backed_and_matching() {
        let mut inventory = Inventory::default();
        inventory.set_plain(HOTBAR_START, named("stone", 7));
        inventory.set_plain(HOTBAR_START + 1, named("stone", 63));
        inventory.set_plain(OFFHAND, named("stone", 4));
        inventory.select(1);
        assert!(inventory.insert_plain_pickup(named("stone", 2)).is_none());
        assert_eq!(inventory.get(HOTBAR_START + 1), Some(named("stone", 64)));
        assert_eq!(inventory.off_hand(), Some(named("stone", 5)));
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 7)));
        assert!(inventory.insert_plain(named("stone", 1)).is_none());
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 8)));
        assert_eq!(inventory.off_hand(), Some(named("stone", 5)));
        inventory.set(OFFHAND, Some(named("stone", 5)));
        assert!(inventory.insert_plain_pickup(named("stone", 1)).is_none());
        assert_eq!(inventory.off_hand(), Some(named("stone", 5)));
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 9)));
        inventory.set(OFFHAND, None);
        assert!(inventory.insert_plain_pickup(named("stone", 1)).is_none());
        assert!(inventory.off_hand().is_none());
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 10)));
    }

    #[test]
    fn plain_pickup_merges_first_and_reports_only_changed_window_slots() {
        let mut inv = Inventory::default();
        inv.select(8);
        assert_eq!(inv.insert_plain(named("stone", 63)), None);
        inv.take_changes().unwrap();

        // An unknown stack stays separate even when its visible id and count match.
        inv.set_known(37, Some(named("stone", 63)));
        assert_eq!(inv.insert_plain(named("stone", 3)), None);
        assert_eq!(inv.get(37), Some(named("stone", 63)));
        assert_eq!(inv.selected(), 8);
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(36, Some(named("stone", 64))), (38, Some(named("stone", 2)))],
        );
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn plain_pickup_keeps_the_exact_remainder_and_never_uses_special_slots() {
        let mut inv = Inventory::default();
        assert_eq!(inv.insert_plain(named("stone", 63)), None);
        inv.take_changes().unwrap();
        for slot in search_order().filter(|&s| s != 36 && s != 10) {
            inv.set_known(slot, Some(named("dirt", 64)));
        }
        for slot in [2, HEAD, OFFHAND] {
            inv.set_known(slot, Some(named("stone", 63)));
        }
        assert_eq!(inv.insert_plain(named("stone", 80)), Some(named("stone", 15)));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(10, Some(named("stone", 64))), (36, Some(named("stone", 64)))],
        );
        for special in (0..MAIN_START).chain([OFFHAND]) {
            assert_eq!(
                inv.get(special),
                [2, HEAD, OFFHAND].contains(&special).then(|| named("stone", 63)),
                "special slot {special} must not change"
            );
        }
        assert_eq!(inv.insert_plain(named("stone", 15)), Some(named("stone", 15)));
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn plain_pickup_obeys_nonstandard_maxima_and_clears_provenance_on_generic_writes() {
        let mut inv = Inventory::default();
        assert_eq!(inv.insert_plain(named("ender_pearl", 17)), None);
        assert_eq!(inv.get(36), Some(named("ender_pearl", 16)));
        assert_eq!(inv.get(37), Some(named("ender_pearl", 1)));
        assert_eq!(inv.insert_plain(named("wooden_pickaxe", 2)), None);
        assert_eq!(inv.get(38), Some(named("wooden_pickaxe", 1)));
        assert_eq!(inv.get(39), Some(named("wooden_pickaxe", 1)));
        inv.take_changes().unwrap();

        // Even a write with identical visible fields invalidates trust, without a slot packet.
        inv.set(37, Some(named("ender_pearl", 1)));
        assert!(inv.take_changes().is_none());
        assert_eq!(inv.insert_plain(named("ender_pearl", 1)), None);
        assert_eq!(inv.get(37), Some(named("ender_pearl", 1)));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(40, Some(named("ender_pearl", 1)))]
        );
    }

    #[test]
    fn plain_pickup_preserves_invalid_inputs_and_splits_large_stacks_without_overflow() {
        let mut inv = Inventory::default();
        for input in [
            named("air", 8),
            named("stone", 0),
            named("stone", -1),
            ItemStack::new(u16::MAX, 1),
        ] {
            assert_eq!(inv.insert_plain(input), Some(input));
        }
        assert!(inv.take_changes().is_none());
        assert_eq!(
            inv.insert_plain(named("stone", i32::MAX)),
            Some(named("stone", i32::MAX - 36 * 64))
        );
        assert!(search_order().all(|slot| inv.get(slot) == Some(named("stone", 64))));
        assert_eq!(inv.take_changes().unwrap().slots.len(), 36);
    }

    #[test]
    fn only_a_server_issue_into_an_empty_player_slot_can_authorize_wear() {
        let mut inv = Inventory::default();
        let plain = named("wooden_pickaxe", 1);
        assert!(!inv.issue_pickaxe(OFFHAND, plain.item));
        assert!(!inv.issue_pickaxe(8, plain.item));
        assert!(!inv.issue_pickaxe(SLOTS, plain.item));
        assert!(!inv.issue_pickaxe(HOTBAR_START, named("diamond_axe", 1).item));
        assert!(!inv.issue_pickaxe(HOTBAR_START, u16::MAX));
        assert!(inv.take_changes().is_none());

        inv.set_known(HOTBAR_START, Some(plain));
        assert!(inv.selected_pickaxe().is_none());
        assert!(!inv.issue_pickaxe(HOTBAR_START, plain.item));
        inv.set(HOTBAR_START, Some(plain.with_damage(1)));
        assert!(inv.selected_pickaxe().is_none());
        inv.set_known(HOTBAR_START, None);
        inv.take_changes();

        assert_eq!(inv.insert_plain(plain), None);
        assert!(
            inv.selected_pickaxe().is_none(),
            "item pickup does not confer mining authority"
        );
        inv.set_known(HOTBAR_START, None);
        assert!(inv.issue_pickaxe(HOTBAR_START, plain.item));
        assert_eq!(inv.selected_pickaxe().unwrap().stack(), plain);
        assert!(!inv.issue_pickaxe(HOTBAR_START, plain.item));
    }

    #[test]
    fn one_pickaxe_hit_spends_two_wear_and_cannot_replay_an_old_token() {
        let mut inventory = Inventory::default();
        let wood = morecore_data::item_by_name("wooden_pickaxe").unwrap();
        assert!(inventory.issue_pickaxe(HOTBAR_START, wood));
        let pristine = inventory.selected_pickaxe().unwrap();
        assert!(inventory.wear_pickaxe_for_hit(pristine));
        assert_eq!(inventory.main_hand().unwrap().damage, 2);
        assert!(!inventory.wear_pickaxe_for_hit(pristine));
        let worn = inventory.selected_pickaxe().unwrap();
        assert!(inventory.wear_selected_pickaxe(worn));
        assert_eq!(inventory.main_hand().unwrap().damage, 3);

        inventory.set_trusted_pickaxe(HOTBAR_START, ItemStack::new(wood, 1).with_damage(58));
        assert!(inventory.wear_pickaxe_for_hit(inventory.selected_pickaxe().unwrap()));
        assert_eq!(inventory.main_hand(), None);
    }

    #[test]
    fn stale_selection_replacement_clone_and_replay_cannot_wear_a_tool() {
        let mut inv = Inventory::default();
        let plain = named("stone_pickaxe", 1);
        assert!(inv.issue_pickaxe(HOTBAR_START, plain.item));
        inv.take_changes().unwrap();

        let first = inv.selected_pickaxe().unwrap();
        inv.select(1);
        inv.select(0);
        let after_reselect = inv.selected_pickaxe().unwrap();
        assert_ne!(first, after_reselect);
        assert!(!inv.wear_selected_pickaxe(first));
        assert!(!inv.clone().wear_selected_pickaxe(after_reselect));

        // A generic packet or restore can replace unknown components without changing the
        // visible item fields. Revocation must not depend on dirty-slot equality.
        inv.set(HOTBAR_START, Some(plain));
        assert!(inv.take_changes().is_none());
        assert!(inv.selected_pickaxe().is_none());
        assert!(!inv.wear_selected_pickaxe(after_reselect));
        inv.set_known(HOTBAR_START, None);
        assert!(inv.issue_pickaxe(HOTBAR_START, plain.item));
        assert!(!inv.wear_selected_pickaxe(after_reselect));
        inv.take_changes().unwrap();

        let live = inv.selected_pickaxe().unwrap();
        assert!(inv.wear_selected_pickaxe(live));
        assert!(!inv.wear_selected_pickaxe(live));
        let worn = Some(plain.with_damage(1));
        assert_eq!(inv.main_hand(), worn);
        assert_eq!(inv.equipment(EquipmentSlot::MainHand), worn);
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(HOTBAR_START as i16, worn)]
        );
    }

    #[test]
    fn final_accepted_wear_exhausts_tool_and_syncs_empty_slot_and_equipment() {
        let mut inv = Inventory::default();
        let plain = named("golden_pickaxe", 1);
        let max = pickaxe_max_damage(plain).unwrap();
        assert!(inv.issue_pickaxe(HOTBAR_START, plain.item));
        inv.take_changes().unwrap();
        for damage in 1..=max {
            let at_start = inv.selected_pickaxe().unwrap();
            assert!(inv.wear_selected_pickaxe(at_start));
            assert!(!inv.wear_selected_pickaxe(at_start));
            let expected = (damage < max).then(|| plain.with_damage(damage));
            assert_eq!(inv.main_hand(), expected);
            assert_eq!(inv.equipment(EquipmentSlot::MainHand), expected);
            assert_eq!(
                inv.take_changes().unwrap().slots,
                vec![(HOTBAR_START as i16, expected)]
            );
        }
        assert!(inv.selected_pickaxe().is_none());
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn server_moves_preserve_wear_but_never_allow_the_old_slot_token() {
        let mut inv = Inventory::default();
        let plain = named("wooden_pickaxe", 1);
        assert!(inv.issue_pickaxe(MAIN_START, plain.item));
        assert!(inv.selected_pickaxe().is_none());
        inv.pick_slot(MAIN_START);
        let token = inv.selected_pickaxe().unwrap();
        assert!(inv.wear_selected_pickaxe(token));

        let worn = inv.selected_pickaxe().unwrap();
        inv.swap_hands();
        assert_eq!(inv.off_hand(), Some(plain.with_damage(1)));
        assert!(inv.selected_pickaxe().is_none());
        inv.swap_hands();
        assert_eq!(inv.selected_pickaxe().unwrap().stack(), plain.with_damage(1));
        assert!(!inv.wear_selected_pickaxe(worn));

        // A creative pick in a full hotbar displaces the original item into main.
        for slot in HOTBAR_START + 1..OFFHAND {
            inv.set_known(slot, Some(named("stone", 1)));
        }
        let before_displace = inv.selected_pickaxe().unwrap();
        inv.pick(named("dirt", 1).item, true);
        assert_eq!(inv.get(MAIN_START), Some(plain.with_damage(1)));
        assert!(inv.selected_pickaxe().is_none());
        inv.pick_slot(MAIN_START);
        assert!(!inv.wear_selected_pickaxe(before_displace));
        assert!(inv.wear_selected_pickaxe(inv.selected_pickaxe().unwrap()));

        let dropped = inv.drop_selected(true).unwrap();
        assert_eq!(dropped, plain.with_damage(2));
        inv.take_changes().unwrap();
        assert_eq!(inv.insert_plain(dropped), Some(dropped));
        assert!(inv.take_changes().is_none());
        assert!(inv.selected_pickaxe().is_none());
    }

    #[test]
    fn plain_drop_preflight_is_read_only_and_commits_precise_amount_once() {
        let mut inv = Inventory::default();
        inv.set_known(OFFHAND, Some(named("stone", 27)));
        inv.set_known(HEAD, Some(named("stone", 9)));
        inv.set_known(2, Some(named("dirt", 5)));
        assert_eq!(inv.insert_plain(named("stone", 4)), None);
        inv.take_changes().unwrap();

        let single = inv.plan_plain_drop(false).unwrap();
        let same_generation_stack = inv.plan_plain_drop(true).unwrap();
        assert_eq!(single.stack(), named("stone", 1));
        assert_eq!(same_generation_stack.stack(), named("stone", 4));
        assert_eq!(inv.main_hand(), Some(named("stone", 4)));
        assert!(inv.take_changes().is_none());

        assert!(inv.commit_plain_drop(single));
        assert!(!inv.commit_plain_drop(single));
        assert!(!inv.commit_plain_drop(same_generation_stack));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(36, Some(named("stone", 3)))]
        );

        let remainder = inv.plan_plain_drop(true).unwrap();
        assert_eq!(remainder.stack(), named("stone", 3));
        assert!(inv.commit_plain_drop(remainder));
        assert!(!inv.commit_plain_drop(remainder));
        assert_eq!(inv.take_changes().unwrap().slots, vec![(36, None)]);
        assert_eq!(inv.off_hand(), Some(named("stone", 27)));
        assert_eq!(inv.get(HEAD), Some(named("stone", 9)));
        assert_eq!(inv.get(2), Some(named("dirt", 5)));
        assert!(inv.plan_plain_drop(false).is_none());
    }

    #[test]
    fn placement_consumes_one_but_preserves_the_attested_remainder_in_either_hand() {
        for hand in [Hand::Main, Hand::Off] {
            let mut inv = Inventory::default();
            let stone = named("stone", 2);
            assert!(inv.insert_plain_exact(stone));
            if hand == Hand::Off {
                inv.swap_hands();
            }
            let slot = inv.hand_slot(hand);
            let original = inv.plan_plain_hand(hand, false).unwrap();
            inv.consume(hand);
            assert_eq!(inv.get(slot), Some(named("stone", 1)));
            let current = inv.plan_plain_hand(hand, false).unwrap();
            assert_ne!(current, original);
            inv.consume(hand);
            assert!(inv.get(slot).is_none());
            assert!(inv.plan_plain_hand(hand, false).is_none());
            inv.set(slot, Some(stone));
            inv.consume(hand);
            assert_eq!(inv.get(slot), Some(named("stone", 1)));
            assert!(inv.plan_plain_hand(hand, false).is_none());
        }
    }

    #[test]
    fn plain_drop_rejects_reselected_replaced_swapped_or_foreign_slots() {
        let mut inv = Inventory::default();
        let mut other = Inventory::default();
        let visible = named("stone", 7);
        assert_eq!(inv.insert_plain(visible), None);
        assert_eq!(other.insert_plain(visible), None);
        let initial = inv.plan_plain_drop(true).unwrap();
        assert!(!other.commit_plain_drop(initial));
        assert!(!inv.clone().commit_plain_drop(initial));
        assert_eq!(other.main_hand(), Some(visible));

        inv.select(1);
        inv.select(0);
        assert!(!inv.commit_plain_drop(initial));
        let before_swap = inv.plan_plain_drop(false).unwrap();
        inv.swap_hands();
        assert!(inv.plan_plain_drop(false).is_none());
        assert_eq!(inv.off_hand(), Some(visible));
        inv.swap_hands();
        assert!(!inv.commit_plain_drop(before_swap));

        let before_generic = inv.plan_plain_drop(true).unwrap();
        inv.set_known(HOTBAR_START, Some(visible));
        assert_eq!(inv.main_hand(), Some(visible));
        assert!(!inv.commit_plain_drop(before_generic));
        assert!(inv.plan_plain_drop(true).is_none());
        inv.set_known(HOTBAR_START, None);
        assert_eq!(inv.insert_plain(visible), None);
        assert!(!inv.commit_plain_drop(before_generic));
        assert!(inv.commit_plain_drop(inv.plan_plain_drop(true).unwrap()));
    }

    #[test]
    fn plain_drop_rejects_unknown_worn_issued_and_malformed_items() {
        let mut inv = Inventory::default();
        assert!(inv.plan_plain_drop(false).is_none());
        inv.set(HOTBAR_START, Some(named("stone", 1)));
        assert!(inv.plan_plain_drop(true).is_none());
        inv.set(HOTBAR_START, None);
        let fresh = named("iron_pickaxe", 1);
        assert!(inv.issue_pickaxe(HOTBAR_START, fresh.item));
        assert!(inv.plan_plain_drop(false).is_none());
        assert!(inv.wear_selected_pickaxe(inv.selected_pickaxe().unwrap()));
        assert!(inv.plan_plain_drop(true).is_none());

        for invalid in [
            named("air", 1),
            ItemStack::new(u16::MAX, 1),
            named("stone", 65),
            named("ender_pearl", 17),
            fresh.with_damage(1),
        ] {
            // Even bad internal provenance cannot bypass canonical validation.
            inv.set_plain(HOTBAR_START, invalid);
            assert!(inv.plan_plain_drop(false).is_none(), "{invalid:?}");
        }
        inv.set(HOTBAR_START, None);
        assert_eq!(inv.insert_plain(fresh), None);
        assert!(inv.plan_plain_drop(false).is_some());
        // Shared generation is never, by itself, pickaxe trust.
        assert!(inv.selected_pickaxe().is_none());
    }

    #[test]
    fn cursor_moves_one_intact_stack_and_invalidates_old_selected_drop_plan() {
        let mut inv = Inventory::default();
        let held = named("stone", 7);
        assert!(inv.insert_plain(held).is_none());
        let published = inv.take_changes().unwrap().state_id;
        assert_eq!(inv.state_id(), published);
        let old_drop = inv.plan_plain_drop(true).unwrap();

        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert_eq!(inv.cursor(), Some(held));
        assert_eq!(inv.main_hand(), None);
        assert_eq!(inv.state_id(), published, "only publishing advances the state id");
        let taken = inv.take_changes().unwrap();
        assert_eq!(taken.state_id, published + 1);
        assert_eq!(taken.slots, vec![(HOTBAR_START as i16, None)]);
        assert!(inv.click_plain_left(MAIN_START as i16));
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.get(MAIN_START), Some(held));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(MAIN_START as i16, Some(held))]
        );

        assert!(inv.click_plain_left(MAIN_START as i16));
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert_eq!(inv.main_hand(), Some(held));
        assert!(inv.plan_plain_drop(true).is_some());
        assert!(!inv.commit_plain_drop(old_drop));
        assert!(inv.close_plain_cursor());
    }

    #[test]
    fn cursor_rejects_nonordinary_slots_unknown_items_pickaxes_and_right_click_unlike_targets() {
        let mut inv = Inventory::default();
        for bad in [i16::MIN, -1, 0, 1, 5, 8, 45, 46, i16::MAX] {
            assert!(!inv.click_plain_left(bad), "bad slot {bad}");
        }
        assert!(!inv.click_plain_left(HOTBAR_START as i16));
        inv.set_known(HOTBAR_START, Some(named("stone", 8)));
        assert!(!inv.click_plain_left(HOTBAR_START as i16));
        for (id, info) in ITEMS
            .iter()
            .enumerate()
            .filter(|(_, item)| item.name.ends_with("_pickaxe"))
        {
            inv.set_plain(HOTBAR_START, ItemStack::new(id as u16, 1));
            assert!(!inv.click_plain_left(HOTBAR_START as i16), "{}", info.name);
        }
        inv.set_known(HOTBAR_START, None);
        let worn = named("iron_pickaxe", 1).with_damage(2);
        inv.set_known(HOTBAR_START, Some(worn));
        assert!(!inv.click_plain_left(HOTBAR_START as i16));
        assert_eq!(inv.main_hand(), Some(worn));
        inv.set_plain(HOTBAR_START, named("stone", 8));
        inv.set_plain(MAIN_START, named("dirt", 16));
        inv.set_known(MAIN_START + 1, Some(named("stone", 3)));
        inv.take_changes();
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        inv.take_changes();
        assert!(!inv.click_plain_right(MAIN_START as i16));
        assert!(!inv.click_plain_left((MAIN_START + 1) as i16));
        assert!(!inv.click_plain_left(OFFHAND as i16));
        assert_eq!(inv.cursor(), Some(named("stone", 8)));
        assert!(!inv.click_plain_right((MAIN_START + 1) as i16));
        assert_eq!(inv.get(MAIN_START), Some(named("dirt", 16)));
        assert_eq!(inv.get(MAIN_START + 1), Some(named("stone", 3)));
        assert!(inv.take_changes().is_none());
    }

    #[test]
    fn unlike_left_cursor_swap_keeps_full_inventory_safe_return_slot() {
        let mut inv = Inventory::default();
        for slot in search_order() {
            inv.set_plain(slot, named("stone", 64));
        }
        let dirt = named("dirt", 16);
        let cobble = named("cobblestone", 3);
        inv.set_plain(MAIN_START, dirt);
        inv.set_plain(MAIN_START + 1, cobble);
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert!(inv.click_plain_left(MAIN_START as i16));
        assert_eq!(inv.cursor(), Some(dirt));
        assert_eq!(inv.get(HOTBAR_START), None);
        assert!(inv.click_plain_left((MAIN_START + 1) as i16));
        assert_eq!(inv.cursor(), Some(cobble));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 64)));
        assert_eq!(inv.get(MAIN_START + 1), Some(dirt));
        inv.set(HOTBAR_START, Some(named("bread", 1)));
        assert_eq!(
            inv.get(HOTBAR_START),
            None,
            "foreign write cannot steal reserved return slot"
        );
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.main_hand(), Some(cobble));
        assert_eq!(inv.cursor(), None);
        assert!(inv.plan_plain_drop(true).is_some());
    }

    #[test]
    fn unlike_swap_refuses_split_or_crafting_source_and_never_uses_special_slot() {
        let mut inv = Inventory::default();
        let stone = named("stone", 10);
        let dirt = named("dirt", 16);
        inv.set_plain(HOTBAR_START, stone);
        inv.set_plain(MAIN_START, dirt);
        inv.set_plain(CRAFT_START, dirt);
        assert!(inv.click_plain_right(HOTBAR_START as i16));
        assert!(!inv.click_plain_left(MAIN_START as i16));
        assert_eq!(inv.get(MAIN_START), Some(dirt));
        assert_eq!(inv.cursor(), Some(named("stone", 5)));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.main_hand(), Some(stone));
        assert!(inv.click_plain_crafting(CRAFT_START as i16, true));
        assert!(!inv.click_plain_left(HOTBAR_START as i16));
        assert!(inv.close_plain_crafting());
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        inv.set_plain(CRAFT_START, dirt);
        assert!(!inv.click_plain_crafting(CRAFT_START as i16, true));
        assert!(!inv.click_plain_left(OFFHAND as i16));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.main_hand(), Some(stone));
    }

    #[test]
    fn right_click_splits_odd_count_places_one_and_closes_into_reserved_partial_source() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 7));
        let old_drop = inv.plan_plain_drop(true).unwrap();
        inv.take_changes().unwrap();

        assert!(inv.click_plain_right(HOTBAR_START as i16));
        assert_eq!(inv.main_hand(), Some(named("stone", 3)));
        assert_eq!(inv.cursor(), Some(named("stone", 4)));
        assert!(!inv.commit_plain_drop(old_drop));
        assert!(inv.plan_plain_drop(false).is_none());
        assert_eq!(inv.drop_selected(false), None);
        inv.set_known(HOTBAR_START, None);
        assert_eq!(inv.main_hand(), Some(named("stone", 3)));

        assert!(inv.click_plain_right(HOTBAR_START as i16));
        assert_eq!(inv.main_hand(), Some(named("stone", 4)));
        assert_eq!(inv.cursor(), Some(named("stone", 3)));
        assert!(inv.click_plain_right(MAIN_START as i16));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 1)));
        assert!(inv.click_plain_right(MAIN_START as i16));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 2)));
        assert_eq!(inv.cursor(), Some(named("stone", 1)));

        assert!(inv.close_plain_cursor());
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.main_hand(), Some(named("stone", 5)));
        assert_eq!(inv.plan_plain_drop(true).unwrap().stack(), named("stone", 5));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![
                (MAIN_START as i16, Some(named("stone", 2))),
                (HOTBAR_START as i16, Some(named("stone", 5))),
            ]
        );
    }

    #[test]
    fn left_merge_caps_destination_and_never_discards_remainder() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("ender_pearl", 11));
        inv.set_plain(MAIN_START, named("ender_pearl", 15));
        inv.take_changes().unwrap();
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        assert!(inv.click_plain_left(MAIN_START as i16));
        assert_eq!(inv.get(MAIN_START), Some(named("ender_pearl", 16)));
        assert_eq!(inv.cursor(), Some(named("ender_pearl", 10)));
        inv.take_changes().unwrap();
        assert!(!inv.click_plain_right(MAIN_START as i16));
        assert!(!inv.click_plain_left(MAIN_START as i16));
        assert!(inv.take_changes().is_none());
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.main_hand(), Some(named("ender_pearl", 10)));
    }

    #[test]
    fn close_is_all_or_nothing_if_source_cannot_receive_entire_cursor() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 64));
        for slot in search_order().filter(|&s| s != HOTBAR_START) {
            inv.set_known(slot, Some(named("dirt", 64)));
        }
        assert!(inv.click_plain_right(HOTBAR_START as i16));
        assert_eq!(inv.main_hand(), Some(named("stone", 32)));
        assert_eq!(inv.cursor(), Some(named("stone", 32)));
        assert_eq!(inv.insert_plain(named("stone", 1)), Some(named("stone", 1)));
        inv.take_changes().unwrap();

        // Simulate an unexpected source mutation bypassing the reservation guards.
        inv.slots[HOTBAR_START] = Some(named("stone", 60));
        assert!(!inv.close_plain_cursor());
        assert_eq!(inv.main_hand(), Some(named("stone", 60)));
        assert_eq!(inv.cursor(), Some(named("stone", 32)));
        assert!(inv.take_changes().is_none());

        inv.set_known(MAIN_START, None);
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.main_hand(), Some(named("stone", 60)));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 32)));
    }

    #[test]
    fn shift_from_authenticated_offhand_merges_before_empty_and_keeps_exact_partial_remainder() {
        let mut inventory = Inventory::default();
        for slot in MAIN_START..OFFHAND {
            inventory.set(slot, Some(named("dirt", 64)));
        }
        inventory.set_plain(HOTBAR_START, named("stone", 63));
        inventory.set_plain(OFFHAND, named("stone", 5));
        assert!(inventory.click_plain_shift(OFFHAND as i16));
        assert_eq!(inventory.get(HOTBAR_START), Some(named("stone", 64)));
        assert_eq!(inventory.off_hand(), Some(named("stone", 4)));
        assert!(!inventory.click_plain_shift(OFFHAND as i16));
        inventory.set(MAIN_START, None);
        assert!(inventory.click_plain_shift(OFFHAND as i16));
        assert_eq!(inventory.get(MAIN_START), Some(named("stone", 4)));
        assert!(inventory.off_hand().is_none());
        inventory.set(OFFHAND, Some(named("stone", 5)));
        inventory.set(MAIN_START + 1, None);
        assert!(!inventory.click_plain_shift(OFFHAND as i16));
        assert_eq!(inventory.off_hand(), Some(named("stone", 5)));
        assert_eq!(inventory.get(MAIN_START + 1), None);
    }

    #[test]
    fn shift_moves_only_to_opposite_band_and_keeps_partial_source_plain() {
        let mut inv = Inventory::default();
        inv.set_plain(HOTBAR_START, named("stone", 30));
        inv.set_plain(MAIN_START, named("stone", 63));
        // Unknown matching destination doesn't get merged even though it has spare room.
        inv.set_known(MAIN_START + 1, Some(named("stone", 1)));
        for slot in MAIN_START + 2..HOTBAR_START {
            inv.set_known(slot, Some(named("dirt", 64)));
        }
        let old = inv.plan_plain_drop(true).unwrap();
        inv.take_changes().unwrap();

        assert!(inv.click_plain_shift(HOTBAR_START as i16));
        assert_eq!(inv.main_hand(), Some(named("stone", 29)));
        assert_eq!(inv.get(MAIN_START), Some(named("stone", 64)));
        assert_eq!(inv.get(MAIN_START + 1), Some(named("stone", 1)));
        assert_eq!(inv.plan_plain_drop(true).unwrap().stack(), named("stone", 29));
        assert!(!inv.commit_plain_drop(old));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![
                (MAIN_START as i16, Some(named("stone", 64))),
                (HOTBAR_START as i16, Some(named("stone", 29))),
            ]
        );
        assert!(!inv.click_plain_shift(HOTBAR_START as i16));
        assert!(inv.take_changes().is_none());

        assert!(inv.click_plain_right(HOTBAR_START as i16));
        assert!(
            !inv.click_plain_shift(MAIN_START as i16),
            "shift requires an empty cursor"
        );
        assert!(inv.close_plain_cursor());
        assert!(inv.click_plain_shift(MAIN_START as i16));
        assert_eq!(inv.get(MAIN_START), None);
        assert_eq!(inv.main_hand(), Some(named("stone", 64)));
        assert_eq!(inv.get(HOTBAR_START + 1), Some(named("stone", 29)));
        assert_eq!(inv.cursor(), None);
    }

    #[test]
    fn plain_hotbar_number_swap_preserves_counts_but_revokes_selection_tokens() {
        let mut inv = Inventory::default();
        let hotbar = HOTBAR_START;
        let ordinary = MAIN_START;
        let stone = named("stone", 5);
        let cobble = named("cobblestone", 3);
        inv.set_plain(hotbar, stone);
        inv.set_plain(ordinary, cobble);
        let before = inv.plan_plain_drop(false).unwrap();
        assert!(inv.click_plain_hotbar_swap(ordinary as i16, 0));
        assert_eq!(inv.get(ordinary), Some(stone));
        assert_eq!(inv.main_hand(), Some(cobble));
        assert!(!inv.commit_plain_drop(before), "stale selected token");
        assert_eq!(
            inv.plan_plain_drop(false).unwrap().stack(),
            named("cobblestone", 1)
        );
        assert!(inv.click_plain_hotbar_swap(hotbar as i16, 8));
        assert_eq!(inv.get(HOTBAR_START + 8), Some(cobble));
        assert_eq!(inv.main_hand(), None);
        assert!(inv.click_plain_hotbar_swap((HOTBAR_START + 8) as i16, 8));
        assert_eq!(inv.get(HOTBAR_START + 8), Some(cobble));
    }

    #[test]
    fn hotbar_swap_rejects_special_or_opaque_items_and_occupied_cursor_without_edits() {
        let mut inv = Inventory::default();
        let stone = named("stone", 5);
        inv.set_plain(MAIN_START, stone);
        inv.set(HOTBAR_START, Some(named("cobblestone", 3)));
        assert!(!inv.click_plain_hotbar_swap(MAIN_START as i16, 0));
        inv.set(HOTBAR_START, None);
        assert!(inv.issue_pickaxe(HOTBAR_START, named("diamond_pickaxe", 1).item));
        let trusted = inv.main_hand();
        assert!(!inv.click_plain_hotbar_swap(MAIN_START as i16, 0));
        assert_eq!(inv.main_hand(), trusted);
        assert_eq!(inv.get(MAIN_START), Some(stone));
        inv.set(HOTBAR_START, None);
        for (slot, key) in [
            (0, 0),
            (5, 0),
            (OFFHAND as i16, 0),
            (MAIN_START as i16, 40),
            (MAIN_START as i16, 9),
            (MAIN_START as i16, -1),
            (-999, 0),
        ] {
            assert!(!inv.click_plain_hotbar_swap(slot, key));
        }
        assert!(inv.click_plain_left(MAIN_START as i16));
        assert!(!inv.click_plain_hotbar_swap(MAIN_START as i16, 0));
        assert_eq!(inv.cursor(), Some(stone));
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.get(MAIN_START), Some(stone));
        assert_eq!(inv.main_hand(), None);
    }

    #[test]
    fn full_inventory_reserves_cursor_source_even_from_generic_writes_and_moves() {
        let mut inv = Inventory::default();
        let held = named("stone", 8);
        assert!(inv.insert_plain(held).is_none());
        for slot in search_order().filter(|&s| s != HOTBAR_START) {
            inv.set_known(slot, Some(named("dirt", 64)));
        }
        let offhand = named("apple", 3);
        inv.set_known(OFFHAND, Some(offhand));
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        inv.take_changes();

        assert_eq!(inv.insert_plain(named("stone", 4)), Some(named("stone", 4)));
        assert!(!inv.issue_pickaxe(HOTBAR_START, named("wooden_pickaxe", 1).item));
        inv.set(HOTBAR_START, Some(named("stone", 1)));
        inv.set_known(HOTBAR_START, Some(named("stone", 1)));
        inv.swap_hands();
        inv.pick_slot(MAIN_START);
        inv.pick(named("diamond", 1).item, true);

        assert_eq!(inv.cursor(), Some(held));
        assert_eq!(inv.main_hand(), None);
        assert_eq!(inv.off_hand(), Some(offhand));
        assert_eq!(inv.get(MAIN_START), Some(named("dirt", 64)));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(HOTBAR_START as i16, None), (OFFHAND as i16, Some(offhand))],
        );
        assert!(inv.close_plain_cursor());
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.main_hand(), Some(held));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(HOTBAR_START as i16, Some(held))]
        );
    }

    #[test]
    fn close_falls_back_to_free_ordinary_slot_or_retains_cursor_if_none_exists() {
        let mut inv = Inventory::default();
        let held = named("stone", 12);
        assert!(inv.insert_plain(held).is_none());
        assert!(inv.click_plain_left(HOTBAR_START as i16));
        // Emulate an invariant violation by going behind the public reservation guards.
        for slot in search_order() {
            inv.slots[slot] = Some(named("dirt", 64));
        }
        inv.take_changes().unwrap();
        assert!(!inv.close_plain_cursor());
        assert_eq!(inv.cursor(), Some(held));
        assert!(inv.take_changes().is_none());
        assert_eq!(inv.get(OFFHAND), None);

        inv.set_known(MAIN_START, None);
        assert!(inv.close_plain_cursor());
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.get(HOTBAR_START), Some(named("dirt", 64)));
        assert_eq!(inv.get(MAIN_START), Some(held));
        assert_eq!(
            inv.take_changes().unwrap().slots,
            vec![(MAIN_START as i16, Some(held))]
        );
    }

    #[test]
    fn crafting_preview_is_derived_and_taking_consumes_exactly_one_recipe() {
        let mut inv = Inventory::default();
        inv.set(CRAFT_RESULT, Some(named("diamond", 1)));
        inv.set_known(CRAFT_RESULT, Some(named("stone", 1)));
        assert_eq!(inv.get(CRAFT_RESULT), None);
        assert!(inv.take_changes().is_none());

        assert!(inv.insert_plain(named("oak_log", 2)).is_none());
        assert!(inv.click_plain_crafting(HOTBAR_START as i16, false));
        assert_eq!(inv.main_hand(), Some(named("oak_log", 1)));
        assert_eq!(inv.cursor(), Some(named("oak_log", 1)));
        assert!(inv.click_plain_crafting(CRAFT_START as i16, false));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("oak_planks", 4)));
        assert_eq!(inv.slots[CRAFT_RESULT], None);
        assert!(
            inv.take_changes()
                .unwrap()
                .slots
                .iter()
                .any(|&(slot, item)| { slot == CRAFT_RESULT as i16 && item == Some(named("oak_planks", 4)) })
        );

        assert!(!inv.click_plain_shift(CRAFT_RESULT as i16));
        assert!(!inv.click_plain_shift(CRAFT_START as i16));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_log", 1)));
        assert!(inv.take_changes().is_none());

        assert!(inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert_eq!(inv.get(CRAFT_START), None);
        assert_eq!(inv.get(CRAFT_RESULT), None);
        assert_eq!(inv.cursor(), Some(named("oak_planks", 4)));
        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert_eq!(inv.main_hand(), Some(named("oak_log", 1)));
        assert_eq!(inv.take_changes().unwrap().slots, vec![(0, None), (1, None)]);
        assert!(inv.close_plain_crafting());
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.get(HOTBAR_START + 1), Some(named("oak_planks", 4)));
    }

    #[test]
    fn crafting_requires_empty_return_slot_and_failed_close_preserves_original_transaction() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("birch_log", 2));
        for slot in search_order() {
            inv.set_known(slot, Some(named("dirt", 64)));
        }
        inv.take_changes().unwrap();
        let state = inv.state_id();

        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert_eq!(inv.get(CRAFT_START), Some(named("birch_log", 2)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("birch_planks", 4)));
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.state_id(), state);
        assert!(inv.take_changes().is_none());

        let reserved = HOTBAR_START + 1;
        inv.set_known(reserved, None);
        assert!(inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert_eq!(inv.get(CRAFT_START), Some(named("birch_log", 1)));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("birch_planks", 4)));
        assert_eq!(inv.cursor(), Some(named("birch_planks", 4)));
        assert_eq!(inv.insert_plain(named("stone", 1)), Some(named("stone", 1)));
        let dirty = inv.unsent;

        // Only the reserved slot is empty; it fits output but not both items.
        assert!(!inv.close_plain_crafting());
        assert_eq!(inv.get(reserved), None);
        assert_eq!(inv.get(CRAFT_START), Some(named("birch_log", 1)));
        assert_eq!(inv.cursor(), Some(named("birch_planks", 4)));
        assert_eq!(inv.unsent, dirty);
        assert_eq!(inv.state_id(), state);

        inv.set_known(MAIN_START, None);
        assert!(inv.close_plain_crafting());
        assert_eq!(inv.get(reserved), Some(named("birch_planks", 4)));
        assert_eq!(inv.get(MAIN_START), Some(named("birch_log", 1)));
        assert_eq!(inv.get(CRAFT_START), None);
        assert_eq!(inv.get(CRAFT_RESULT), None);
        assert_eq!(inv.cursor(), None);
    }

    #[test]
    fn death_personal_craft_restitution_is_once_only_and_preserves_no_room_state() {
        let mut inventory = Inventory::default();
        assert!(!inventory.settle_personal_crafting_on_death());
        inventory.set_plain(HOTBAR_START, named("stone", 3));
        assert!(inventory.click_plain_left(HOTBAR_START as i16));
        assert!(inventory.click_plain_crafting(CRAFT_START as i16, false));
        assert_eq!(inventory.cursor(), Some(named("stone", 2)));
        assert_eq!(inventory.get(CRAFT_START), Some(named("stone", 1)));
        assert!(inventory.settle_personal_crafting_on_death());
        assert_eq!(inventory.main_hand(), Some(named("stone", 3)));
        assert_eq!(inventory.get(CRAFT_START), None);
        assert!(inventory.cursor().is_none());
        assert!(!inventory.settle_personal_crafting_on_death());

        for slot in search_order() {
            inventory.set_plain(slot, named("dirt", 64));
        }
        inventory.set_plain(CRAFT_START, named("stone", 1));
        assert!(!inventory.settle_personal_crafting_on_death());
        assert_eq!(inventory.get(CRAFT_START), Some(named("stone", 1)));
        assert!(search_order().all(|slot| inventory.get(slot) == Some(named("dirt", 64))));
    }

    #[test]
    fn closing_crafting_returns_items_held_from_grid_and_rejects_opaque_ingredients() {
        let mut inv = Inventory::default();
        inv.set_plain(CRAFT_START, named("oak_planks", 6));
        inv.set_plain(CRAFT_START + 2, named("birch_planks", 2));
        assert_eq!(inv.get(CRAFT_RESULT), Some(named("stick", 4)));
        assert!(inv.click_plain_crafting(CRAFT_START as i16, false));
        assert_eq!(inv.cursor(), Some(named("oak_planks", 3)));
        assert_eq!(inv.get(CRAFT_START), Some(named("oak_planks", 3)));

        inv.set_known(CRAFT_START + 2, Some(named("birch_planks", 2)));
        assert_eq!(inv.get(CRAFT_RESULT), None);
        inv.take_changes().unwrap();
        assert!(!inv.click_plain_crafting(CRAFT_RESULT as i16, true));
        assert!(!inv.close_plain_crafting());
        assert_eq!(inv.get(CRAFT_START + 2), Some(named("birch_planks", 2)));
        assert_eq!(inv.cursor(), Some(named("oak_planks", 3)));
        assert!(inv.take_changes().is_none());

        inv.set_plain(CRAFT_START + 2, named("birch_planks", 2));
        assert!(inv.close_plain_crafting());
        assert_eq!(inv.get(CRAFT_START), None);
        assert_eq!(inv.get(CRAFT_START + 2), None);
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.get(HOTBAR_START), Some(named("oak_planks", 6)));
        assert_eq!(inv.get(HOTBAR_START + 1), Some(named("birch_planks", 2)));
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
