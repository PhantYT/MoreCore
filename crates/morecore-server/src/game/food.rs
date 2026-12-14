//! A small subset of ordinary foods verified against vanilla 1.21.11 item reports.
//! Inventory provenance, allowed game modes and hunger are checked by the caller;
//! this timer never mutates inventory or hunger.

use morecore_data::{ITEMS, item_by_name};
use morecore_protocol::packets::play::{Hand, ItemStack};

use super::inventory::{Inventory, PlainDropPlan};

const DEFAULT_EAT_TICKS: u64 = 32;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Food {
    pub nutrition: u8,
    /// Absolute saturation added, not the pre-1.21 modifier.
    pub saturation: f32,
    pub remainder: Option<ItemStack>,
    pub always_edible: bool,
    use_ticks: u64,
}

pub(super) fn is_honey_bottle(stack: ItemStack) -> bool {
    ITEMS
        .get(usize::from(stack.item))
        .is_some_and(|item| item.name == "honey_bottle")
}

pub(super) fn is_chorus_fruit(stack: ItemStack) -> bool {
    ITEMS
        .get(usize::from(stack.item))
        .is_some_and(|item| item.name == "chorus_fruit")
}

pub(super) fn food(stack: ItemStack) -> Option<Food> {
    let item = ITEMS.get(usize::from(stack.item))?;
    if stack.damage != 0 || !(1..=i32::from(item.max_stack)).contains(&stack.count) {
        return None;
    }
    let (nutrition, saturation) = match item.name {
        "apple" | "chorus_fruit" => (4, 2.4),
        "bread" => (5, 6.0),
        "carrot" => (3, 3.600_000_1),
        "cooked_beef" => (8, 12.8),
        "beef" | "porkchop" | "rabbit" => (3, 1.800_000_1),
        "mutton" => (2, 1.2),
        "baked_potato" => (5, 6.0),
        "cooked_porkchop" => (8, 12.8),
        "beetroot" => (1, 1.2),
        "potato" | "dried_kelp" => (1, 0.6),
        "pumpkin_pie" => (8, 4.8),
        "cooked_chicken" => (6, 7.200_000_3),
        "cooked_rabbit" => (5, 6.0),
        "cod" | "salmon" => (2, 0.4),
        "tropical_fish" => (1, 0.2),
        "cooked_mutton" => (6, 9.6),
        "cooked_cod" => (5, 6.0),
        "cooked_salmon" => (6, 9.6),
        "cookie" | "sweet_berries" | "glow_berries" => (2, 0.4),
        "melon_slice" => (2, 1.2),
        "mushroom_stew" | "beetroot_soup" if item.max_stack == 1 => (6, 7.200_000_3),
        "rabbit_stew" if item.max_stack == 1 => (10, 12.0),
        "golden_carrot" => (6, 14.400_001),
        "honey_bottle" => (6, 1.2),
        _ => return None,
    };
    Some(Food {
        nutrition,
        saturation,
        always_edible: matches!(item.name, "honey_bottle" | "chorus_fruit"),
        use_ticks: match item.name {
            "dried_kelp" => 16,
            "honey_bottle" => 40,
            _ => DEFAULT_EAT_TICKS,
        },
        remainder: match item.name {
            "mushroom_stew" | "rabbit_stew" | "beetroot_soup" => {
                Some(ItemStack::new(item_by_name("bowl")?, 1))
            }
            "honey_bottle" => Some(ItemStack::new(item_by_name("glass_bottle")?, 1)),
            _ => None,
        },
    })
}

/// Main-hand terrain use can take priority over an ordinary held food from
/// either slot, but this branch never spends an item. Two occupied hands,
/// opaque items and always-edible special uses keep their prior routing.
pub(super) fn cake_hands_admitted(inventory: &Inventory) -> bool {
    let food_hand = match (inventory.main_hand(), inventory.off_hand()) {
        (None, None) => return true,
        (Some(_), None) => Hand::Main,
        (None, Some(_)) => Hand::Off,
        (Some(_), Some(_)) => return false,
    };
    inventory
        .plan_plain_food(food_hand)
        .and_then(|plan| food(plan.stack()))
        .is_some_and(|food| !food.always_edible)
}

struct Attempt {
    plan: PlainDropPlan,
    food: Food,
    started: u64,
    observed: u64,
}

#[derive(Default)]
pub(super) struct EatState {
    attempt: Option<Attempt>,
}

impl EatState {
    pub(super) fn hand(&self) -> Option<Hand> {
        self.attempt.as_ref().map(|attempt| attempt.plan.hand())
    }

    pub(super) fn cancel(&mut self) {
        self.attempt = None;
    }

    /// The plan must remove precisely one item from an attested held stack. Repeated
    /// start packets for the same held token do not extend the consumption time.
    pub(super) fn start(&mut self, plan: PlainDropPlan, tick: u64) -> bool {
        // A second use request from the other hand must not steal an
        // in-progress use or restart its deadline. Release and normal token
        // invalidation still clear the active attempt.
        if self.hand().is_some_and(|active| active != plan.hand()) {
            return false;
        }
        let stack = plan.stack();
        let Some(food) = food(stack).filter(|_| stack.count == 1) else {
            self.cancel();
            return false;
        };
        if let Some(attempt) = &mut self.attempt {
            if tick < attempt.observed {
                self.cancel();
                return false;
            }
            if attempt.plan == plan {
                attempt.observed = tick;
                return true;
            }
        }
        self.attempt = Some(Attempt {
            plan,
            food,
            started: tick,
            observed: tick,
        });
        true
    }

    /// Sample the authoritative current plan (or None if use became invalid). Emits a
    /// due attempt only once. The caller must commit the same token before applying food.
    pub(super) fn observe(
        &mut self,
        current: Option<PlainDropPlan>,
        tick: u64,
    ) -> Option<(PlainDropPlan, Food)> {
        let mut attempt = self.attempt.take()?;
        if current != Some(attempt.plan) || tick < attempt.observed {
            return None;
        }
        if tick - attempt.started >= attempt.food.use_ticks {
            return Some((attempt.plan, attempt.food));
        }
        attempt.observed = tick;
        self.attempt = Some(attempt);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::item_by_name;

    fn stack(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn apple_inventory() -> Inventory {
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(stack("apple", 3)), None);
        inventory
    }

    #[test]
    fn chorus_fruit_is_thirty_two_ticks_always_edible_and_has_no_remainder() {
        let food = food(stack("chorus_fruit", 1)).unwrap();
        assert_eq!((food.nutrition, food.saturation, food.use_ticks), (4, 2.4, 32));
        assert!(food.always_edible);
        assert!(food.remainder.is_none());
    }

    #[test]
    fn honey_bottle_uses_forty_ticks_and_returns_glass() {
        let bottle = stack("honey_bottle", 1);
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(bottle), None);
        let plan = inventory.plan_plain_food(Hand::Main).unwrap();
        let mut state = EatState::default();
        assert!(state.start(plan, 100));
        assert!(state.observe(Some(plan), 139).is_none());
        let (ready, food) = state.observe(Some(plan), 140).unwrap();
        assert!(food.always_edible);
        assert_eq!(food.nutrition, 6);
        assert_eq!(food.saturation, 1.2);
        assert_eq!(food.remainder, Some(stack("glass_bottle", 1)));
        assert!(inventory.commit_plain_consumption(ready, food.remainder));
        assert!(!inventory.commit_plain_consumption(ready, food.remainder));
        assert_eq!(inventory.main_hand(), food.remainder);
    }

    #[test]
    fn supported_vanilla_values_only() {
        for (name, nutrition, saturation) in [
            ("apple", 4, 2.4),
            ("bread", 5, 6.0),
            ("carrot", 3, 3.600_000_1),
            ("cooked_beef", 8, 12.8),
            ("baked_potato", 5, 6.0),
            ("cooked_porkchop", 8, 12.8),
            ("beetroot", 1, 1.2),
            ("potato", 1, 0.6),
            ("pumpkin_pie", 8, 4.8),
            ("cooked_chicken", 6, 7.200_000_3),
            ("cooked_mutton", 6, 9.6),
            ("cooked_cod", 5, 6.0),
            ("cooked_salmon", 6, 9.6),
            ("cookie", 2, 0.4),
            ("sweet_berries", 2, 0.4),
            ("melon_slice", 2, 1.2),
            ("golden_carrot", 6, 14.400_001),
        ] {
            assert_eq!(
                food(stack(name, 64)),
                Some(Food {
                    nutrition,
                    saturation,
                    use_ticks: DEFAULT_EAT_TICKS,
                    always_edible: false,
                    remainder: None,
                })
            );
        }
        for item in [
            stack("golden_apple", 1),
            stack("glistering_melon_slice", 1),
            stack("melon", 1),
            stack("poisonous_potato", 1),
            stack("chicken", 1),
            stack("pufferfish", 1),
            stack("apple", 65),
            stack("apple", 0),
            stack("apple", 1).with_damage(1),
            ItemStack::new(u16::MAX, 1),
        ] {
            assert_eq!(food(item), None);
        }
    }

    #[test]
    fn stews_and_soup_finish_once_with_a_bowl_in_the_same_hotbar_slot() {
        let bowl = stack("bowl", 1);
        for (name, nutrition, saturation) in [
            ("mushroom_stew", 6, 7.200_000_3),
            ("rabbit_stew", 10, 12.0),
            ("beetroot_soup", 6, 7.200_000_3),
        ] {
            let stew = stack(name, 1);
            assert_eq!(
                food(stew),
                Some(Food {
                    nutrition,
                    saturation,
                    use_ticks: DEFAULT_EAT_TICKS,
                    always_edible: false,
                    remainder: Some(bowl),
                })
            );
            assert_eq!(food(stack(name, 2)), None);
            let mut inventory = Inventory::default();
            assert_eq!(inventory.insert_plain(stew), None);
            let token = inventory.plan_plain_drop(false).unwrap();
            let mut eat = EatState::default();
            assert!(eat.start(token, 100));
            assert_eq!(eat.observe(Some(token), 131), None);
            let (ready, food) = eat.observe(Some(token), 132).unwrap();
            assert!(inventory.commit_plain_consumption(ready, food.remainder));
            assert_eq!(inventory.main_hand(), Some(bowl));
            assert_eq!(inventory.plan_plain_drop(false).unwrap().stack(), bowl);
            assert!(!inventory.commit_plain_consumption(ready, food.remainder));
            assert_eq!(eat.observe(Some(token), 133), None);
        }
    }

    #[test]
    fn sweet_berries_finish_on_tick_32_without_remainder() {
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(stack("sweet_berries", 3)), None);
        let plan = inventory.plan_plain_drop(false).unwrap();
        let mut eating = EatState::default();
        assert!(eating.start(plan, 100));
        assert!(eating.observe(Some(plan), 131).is_none());
        let (due, berry) = eating.observe(Some(plan), 132).unwrap();
        assert_eq!(due, plan);
        assert_eq!(
            berry,
            Food {
                nutrition: 2,
                saturation: 0.4,
                use_ticks: DEFAULT_EAT_TICKS,
                always_edible: false,
                remainder: None
            }
        );
        assert!(inventory.commit_plain_consumption(due, berry.remainder));
        assert_eq!(inventory.main_hand(), Some(stack("sweet_berries", 2)));
        assert!(!inventory.commit_plain_consumption(due, berry.remainder));
        assert!(eating.observe(Some(plan), 133).is_none());
    }

    #[test]
    fn glow_berries_finish_after_32_ticks_and_consume_one_without_remainder() {
        let input = stack("glow_berries", 3);
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(input), None);
        let token = inventory.plan_plain_drop(false).unwrap();
        let mut eat = EatState::default();
        assert!(eat.start(token, 100));
        assert!(eat.start(token, 112));
        assert!(eat.observe(Some(token), 131).is_none());
        assert_eq!(inventory.main_hand(), Some(input));
        let (ready, berry) = eat.observe(Some(token), 132).unwrap();
        assert_eq!(
            berry,
            Food {
                nutrition: 2,
                saturation: 0.4,
                use_ticks: DEFAULT_EAT_TICKS,
                always_edible: false,
                remainder: None,
            }
        );
        assert!(inventory.commit_plain_consumption(ready, berry.remainder));
        assert_eq!(inventory.main_hand(), Some(stack("glow_berries", 2)));
        assert!(!inventory.commit_plain_consumption(ready, berry.remainder));
        assert!(eat.observe(Some(token), 133).is_none());
    }

    #[test]
    fn dried_kelp_finishes_once_on_tick_16_even_with_repeated_start() {
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(stack("dried_kelp", 2)), None);
        let token = inventory.plan_plain_drop(false).unwrap();
        let mut eat = EatState::default();
        assert!(eat.start(token, 100));
        assert!(eat.start(token, 108));
        assert_eq!(eat.observe(Some(token), 115), None);
        assert_eq!(inventory.main_hand(), Some(stack("dried_kelp", 2)));
        let (ready, food) = eat.observe(Some(token), 116).unwrap();
        assert_eq!((food.nutrition, food.saturation, food.remainder), (1, 0.6, None));
        assert!(inventory.commit_plain_consumption(ready, food.remainder));
        assert_eq!(inventory.main_hand(), Some(stack("dried_kelp", 1)));
        assert!(!inventory.commit_plain_consumption(ready, food.remainder));
        assert_eq!(eat.observe(Some(token), 132), None);
    }

    #[test]
    fn plain_raw_meats_take_32_ticks_and_consume_one_from_the_same_slot() {
        for (name, nutrition, saturation) in [
            ("beef", 3, 1.800_000_1),
            ("porkchop", 3, 1.800_000_1),
            ("mutton", 2, 1.2),
            ("rabbit", 3, 1.800_000_1),
        ] {
            let input = stack(name, 3);
            let mut inventory = Inventory::default();
            assert_eq!(inventory.insert_plain(input), None);
            let token = inventory.plan_plain_drop(false).unwrap();
            let mut eat = EatState::default();
            assert!(eat.start(token, 100));
            assert_eq!(eat.observe(Some(token), 131), None);
            let (due, meat) = eat.observe(Some(token), 132).unwrap();
            assert_eq!(
                (meat.nutrition, meat.saturation, meat.remainder),
                (nutrition, saturation, None)
            );
            assert!(inventory.commit_plain_consumption(due, meat.remainder));
            assert_eq!(inventory.main_hand(), Some(stack(name, 2)));
            assert!(!inventory.commit_plain_consumption(due, meat.remainder));
            assert_eq!(eat.observe(Some(token), 133), None);
        }
    }

    #[test]
    fn plain_fish_and_cooked_rabbit_finish_once_from_a_stack() {
        for (name, nutrition, saturation) in [
            ("cod", 2, 0.4),
            ("salmon", 2, 0.4),
            ("tropical_fish", 1, 0.2),
            ("cooked_rabbit", 5, 6.0),
        ] {
            let mut inventory = Inventory::default();
            assert_eq!(inventory.insert_plain(stack(name, 2)), None);
            let plan = inventory.plan_plain_drop(false).unwrap();
            let mut eat = EatState::default();
            assert!(eat.start(plan, 100));
            assert_eq!(eat.observe(Some(plan), 131), None);
            let (due, meal) = eat.observe(Some(plan), 132).unwrap();
            assert_eq!(
                (meal.nutrition, meal.saturation, meal.remainder),
                (nutrition, saturation, None)
            );
            assert!(inventory.commit_plain_consumption(due, meal.remainder));
            assert_eq!(inventory.main_hand(), Some(stack(name, 1)));
            assert!(!inventory.commit_plain_consumption(due, meal.remainder));
            assert_eq!(eat.observe(Some(plan), 133), None);
        }
    }

    #[test]
    fn golden_carrot_consumes_one_without_granting_a_remainder() {
        let mut inventory = Inventory::default();
        assert_eq!(inventory.insert_plain(stack("golden_carrot", 2)), None);
        let token = inventory.plan_plain_drop(false).unwrap();
        let mut eat = EatState::default();
        assert!(eat.start(token, 80));
        let (ready, food) = eat.observe(Some(token), 112).unwrap();
        assert_eq!(
            (food.nutrition, food.saturation, food.remainder),
            (6, 14.400_001, None)
        );
        assert!(inventory.commit_plain_consumption(ready, food.remainder));
        assert_eq!(inventory.main_hand(), Some(stack("golden_carrot", 1)));
        assert!(!inventory.commit_plain_consumption(ready, food.remainder));
    }

    #[test]
    fn exactly_32_ticks_consumed_only_once_and_duplicate_start_does_not_restart() {
        let mut inventory = apple_inventory();
        let token = inventory.plan_plain_drop(false).unwrap();
        let mut eat = EatState::default();
        assert!(eat.hand().is_none());
        assert!(eat.start(token, 100));
        assert!(eat.hand().is_some());
        assert_eq!(eat.observe(Some(token), 101), None);
        assert!(eat.start(token, 124));
        assert_eq!(eat.observe(Some(token), 131), None);
        assert_eq!(inventory.main_hand(), Some(stack("apple", 3)));
        let (due, _) = eat.observe(Some(token), 132).unwrap();
        assert_eq!(due, token);
        assert!(eat.hand().is_none());
        assert_eq!(eat.observe(Some(token), 133), None);
        assert!(inventory.commit_plain_drop(due));
        assert_eq!(inventory.main_hand(), Some(stack("apple", 2)));
    }

    #[test]
    fn cake_accepts_one_attested_ordinary_food_hand_but_not_opaque_or_special_items() {
        let mut inventory = Inventory::default();
        assert!(cake_hands_admitted(&inventory));
        inventory.set(36, Some(stack("apple", 2)));
        assert!(!cake_hands_admitted(&inventory));
        inventory.set(36, None);
        assert_eq!(inventory.insert_plain(stack("apple", 2)), None);
        assert!(cake_hands_admitted(&inventory));
        inventory.swap_hands();
        assert!(cake_hands_admitted(&inventory));
        inventory.set(36, Some(stack("apple", 1)));
        assert!(!cake_hands_admitted(&inventory));
        for name in ["honey_bottle", "chorus_fruit", "stone"] {
            let mut other = Inventory::default();
            assert_eq!(other.insert_plain(stack(name, 1)), None);
            assert!(!cake_hands_admitted(&other));
            other.swap_hands();
            assert!(!cake_hands_admitted(&other));
        }
        let mut opaque = Inventory::default();
        opaque.set(36, Some(stack("apple", 2)));
        opaque.swap_hands();
        assert!(!cake_hands_admitted(&opaque));
    }

    #[test]
    fn opposite_hand_cannot_steal_an_active_use_and_release_allows_a_fresh_one() {
        let mut inventory = apple_inventory();
        inventory.swap_hands();
        assert_eq!(inventory.insert_plain(stack("apple", 2)), None);
        let main = inventory.plan_plain_food(Hand::Main).unwrap();
        let off = inventory.plan_plain_food(Hand::Off).unwrap();
        let mut eat = EatState::default();
        assert!(eat.start(main, 100));
        assert!(!eat.start(off, 101));
        assert_eq!(eat.hand(), Some(Hand::Main));
        assert!(eat.observe(Some(main), 131).is_none());
        let (due, _) = eat.observe(Some(main), 132).unwrap();
        assert_eq!(due, main);
        assert!(inventory.commit_plain_consumption(due, None));
        assert_eq!(inventory.main_hand(), Some(stack("apple", 1)));
        assert_eq!(inventory.off_hand(), Some(stack("apple", 3)));
        assert!(eat.start(off, 133));
        assert!(!eat.start(inventory.plan_plain_food(Hand::Main).unwrap(), 134));
        eat.cancel();
        assert!(eat.start(inventory.plan_plain_food(Hand::Main).unwrap(), 134));
        assert_eq!(eat.hand(), Some(Hand::Main));
    }

    #[test]
    fn different_generation_release_missing_current_and_backwards_time_cancel() {
        let inventory = apple_inventory();
        let token = inventory.plan_plain_drop(false).unwrap();
        let other = inventory.clone().plan_plain_drop(false).unwrap();
        let mut eat = EatState::default();
        assert!(!eat.start(inventory.plan_plain_drop(true).unwrap(), 10));
        for (candidate, at) in [(Some(other), 42), (None, 42), (Some(token), 9)] {
            assert!(eat.start(token, 10));
            assert_eq!(eat.observe(candidate, at), None);
            assert_eq!(eat.observe(Some(token), 42), None);
        }
        assert!(eat.start(token, u64::MAX - 10));
        assert_eq!(eat.observe(Some(token), u64::MAX), None);
        eat.cancel();
        assert_eq!(eat.observe(Some(token), u64::MAX), None);
    }
}
