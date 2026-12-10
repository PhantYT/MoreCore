//! Narrow vanilla-style melee equipment for Minecraft. Identifiers, slot attributes
//! and durability come from the vanilla 1.21.11 generated item report. This module
//! cannot attest provenance: callers must separately require server-issued plain gear.

use morecore_data::ITEMS;
use morecore_protocol::packets::play::{EquipmentSlot, ItemStack};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sword {
    pub damage: f32,
    pub max_damage: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Armor {
    pub slot: EquipmentSlot,
    pub points: u8,
    pub max_damage: u16,
}

pub(super) fn sword(stack: ItemStack) -> Option<Sword> {
    let (damage, max_damage) = match ITEMS.get(usize::from(stack.item))?.name {
        // The sword adds 3 or 5 points to the player’s base 1 point.
        "wooden_sword" => (4.0, 59),
        "iron_sword" => (6.0, 250),
        _ => return None,
    };
    (stack.count == 1 && stack.damage < max_damage).then_some(Sword { damage, max_damage })
}

pub(super) fn armor(stack: ItemStack) -> Option<Armor> {
    let (slot, points, max_damage) = match ITEMS.get(usize::from(stack.item))?.name {
        "iron_helmet" => (EquipmentSlot::Head, 2, 165),
        "iron_chestplate" => (EquipmentSlot::Chest, 6, 240),
        "iron_leggings" => (EquipmentSlot::Legs, 5, 225),
        "iron_boots" => (EquipmentSlot::Feet, 2, 195),
        _ => return None,
    };
    (stack.count == 1 && stack.damage < max_damage).then_some(Armor {
        slot,
        points,
        max_damage,
    })
}

/// Defense with zero armor toughness and no enchanted/effect modifiers. The narrow
/// combat caller should pass only raw fist or supported sword damage; reject input
/// outside that bounded domain rather than making it effective.
pub(super) fn reduce_damage(damage: f32, armor: u8) -> Option<f32> {
    if !damage.is_finite() || !(0.0 < damage && damage <= 6.0) || armor > 20 {
        return None;
    }
    let armor = f32::from(armor);
    let effective = (armor - damage / 2.0).clamp(armor * 0.2, 20.0);
    Some(damage * (1.0 - effective / 25.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::item_by_name;

    fn item(name: &str, count: i32, damage: u16) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count).with_damage(damage)
    }

    #[test]
    fn exact_sword_descriptors_and_singleton_wear_guard() {
        for (name, damage, max_damage) in [("wooden_sword", 4.0, 59), ("iron_sword", 6.0, 250)] {
            let expected = Some(Sword { damage, max_damage });
            assert_eq!(sword(item(name, 1, 0)), expected);
            assert_eq!(sword(item(name, 1, max_damage - 1)), expected);
            assert_eq!(sword(item(name, 1, max_damage)), None);
            assert_eq!(sword(item(name, 0, 0)), None);
            assert_eq!(sword(item(name, 2, 0)), None);
        }
        assert_eq!(sword(item("diamond_sword", 1, 0)), None);
        assert_eq!(sword(ItemStack::new(u16::MAX, 1)), None);
    }

    #[test]
    fn exact_iron_armor_descriptors_and_singleton_wear_guard() {
        use EquipmentSlot::*;
        for (name, slot, points, max_damage) in [
            ("iron_helmet", Head, 2, 165),
            ("iron_chestplate", Chest, 6, 240),
            ("iron_leggings", Legs, 5, 225),
            ("iron_boots", Feet, 2, 195),
        ] {
            let expected = Some(Armor {
                slot,
                points,
                max_damage,
            });
            assert_eq!(armor(item(name, 1, 0)), expected);
            assert_eq!(armor(item(name, 1, max_damage - 1)), expected);
            assert_eq!(armor(item(name, 1, max_damage)), None);
            assert_eq!(armor(item(name, 0, 0)), None);
            assert_eq!(armor(item(name, 2, 0)), None);
        }
        assert_eq!(armor(item("diamond_helmet", 1, 0)), None);
        assert_eq!(armor(item("iron_sword", 1, 0)), None);
        assert_eq!(armor(ItemStack::new(u16::MAX, 1)), None);
    }

    #[test]
    fn defense_matches_fixed_cases_and_rejects_out_of_domain_input() {
        for (raw, points, expected) in [(6.0, 6, 5.28), (1.0, 15, 0.42), (6.0, 0, 6.0), (6.0, 2, 5.904)] {
            assert!((reduce_damage(raw, points).unwrap() - expected).abs() < 1e-6);
        }
        for (raw, points) in [
            (0.0, 0),
            (-1.0, 20),
            (6.01, 0),
            (1.0, 21),
            (f32::NAN, 1),
            (f32::INFINITY, 0),
        ] {
            assert_eq!(reduce_damage(raw, points), None);
        }
    }
}
