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
    pub toughness: u8,
    pub max_damage: u16,
}

pub(super) fn sword(stack: ItemStack) -> Option<Sword> {
    let (damage, max_damage) = match ITEMS.get(usize::from(stack.item))?.name {
        // These swords add 3, 4 or 5 points to the player’s base 1 point.
        "wooden_sword" => (4.0, 59),
        "stone_sword" => (5.0, 131),
        "iron_sword" => (6.0, 250),
        _ => return None,
    };
    (stack.count == 1 && stack.damage < max_damage).then_some(Sword { damage, max_damage })
}

pub(super) fn armor(stack: ItemStack) -> Option<Armor> {
    let (slot, points, toughness, max_damage) = match ITEMS.get(usize::from(stack.item))?.name {
        "leather_helmet" => (EquipmentSlot::Head, 1, 0, 55),
        "leather_chestplate" => (EquipmentSlot::Chest, 3, 0, 80),
        "leather_leggings" => (EquipmentSlot::Legs, 2, 0, 75),
        "leather_boots" => (EquipmentSlot::Feet, 1, 0, 65),
        "chainmail_helmet" => (EquipmentSlot::Head, 2, 0, 165),
        "chainmail_chestplate" => (EquipmentSlot::Chest, 5, 0, 240),
        "chainmail_leggings" => (EquipmentSlot::Legs, 4, 0, 225),
        "chainmail_boots" => (EquipmentSlot::Feet, 1, 0, 195),
        "iron_helmet" => (EquipmentSlot::Head, 2, 0, 165),
        "iron_chestplate" => (EquipmentSlot::Chest, 6, 0, 240),
        "iron_leggings" => (EquipmentSlot::Legs, 5, 0, 225),
        "iron_boots" => (EquipmentSlot::Feet, 2, 0, 195),
        "diamond_helmet" => (EquipmentSlot::Head, 3, 2, 363),
        "diamond_chestplate" => (EquipmentSlot::Chest, 8, 2, 528),
        "diamond_leggings" => (EquipmentSlot::Legs, 6, 2, 495),
        "diamond_boots" => (EquipmentSlot::Feet, 3, 2, 429),
        _ => return None,
    };
    (stack.count == 1 && stack.damage < max_damage).then_some(Armor {
        slot,
        points,
        toughness,
        max_damage,
    })
}

/// The caller has already attested a sword. Only the wooden sword fits
/// the existing six-point raw damage and single armor-wear contract.
pub(super) fn wooden_sword_critical(stack: ItemStack) -> Option<f32> {
    let name = ITEMS.get(usize::from(stack.item))?.name;
    if name != "wooden_sword" {
        return None;
    }
    Some(sword(stack)?.damage * 1.5)
}

/// Defense with ordinary armor toughness but no enchanted/effect modifiers. The narrow
/// combat caller should pass only raw fist or supported sword damage; reject input
/// outside that bounded domain rather than making it effective.
pub(super) fn reduce_damage(damage: f32, armor: u8, toughness: u8) -> Option<f32> {
    if !damage.is_finite() || !(0.0 < damage && damage <= 6.0) || armor > 20 || toughness > 8 {
        return None;
    }
    let armor = f32::from(armor);
    let divisor = 2.0 + f32::from(toughness) / 4.0;
    let effective = (armor - damage / divisor).clamp(armor * 0.2, 20.0);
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
    fn exact_stone_sword_plain_damage_durability_and_iron_chest_mitigation() {
        let worn = item("stone_sword", 1, 130);
        assert_eq!(
            sword(worn),
            Some(Sword {
                damage: 5.0,
                max_damage: 131
            })
        );
        assert_eq!(sword(item("stone_sword", 1, 131)), None);
        assert_eq!(sword(item("stone_sword", 2, 0)), None);
        assert_eq!(wooden_sword_critical(worn), None);
        let chest = armor(item("iron_chestplate", 1, 0)).unwrap();
        assert!((reduce_damage(5.0, chest.points, chest.toughness).unwrap() - 4.3).abs() < 0.00001);
    }

    #[test]
    fn exact_iron_and_diamond_armor_descriptors_and_singleton_wear_guard() {
        use EquipmentSlot::*;
        for (name, slot, points, toughness, max_damage) in [
            ("iron_helmet", Head, 2, 0, 165),
            ("iron_chestplate", Chest, 6, 0, 240),
            ("iron_leggings", Legs, 5, 0, 225),
            ("iron_boots", Feet, 2, 0, 195),
            ("diamond_helmet", Head, 3, 2, 363),
            ("diamond_chestplate", Chest, 8, 2, 528),
            ("diamond_leggings", Legs, 6, 2, 495),
            ("diamond_boots", Feet, 3, 2, 429),
        ] {
            let expected = Some(Armor {
                slot,
                points,
                toughness,
                max_damage,
            });
            assert_eq!(armor(item(name, 1, 0)), expected);
            assert_eq!(armor(item(name, 1, max_damage - 1)), expected);
            assert_eq!(armor(item(name, 1, max_damage)), None);
            assert_eq!(armor(item(name, 0, 0)), None);
            assert_eq!(armor(item(name, 2, 0)), None);
        }
        assert_eq!(armor(item("netherite_helmet", 1, 0)), None);
        assert_eq!(armor(item("iron_sword", 1, 0)), None);
        assert_eq!(armor(ItemStack::new(u16::MAX, 1)), None);
    }

    #[test]
    fn exact_chainmail_armor_has_twelve_points_no_toughness_and_independent_wear_caps() {
        use EquipmentSlot::*;
        let mut points = 0;
        for (name, slot, expected_points, max_damage) in [
            ("chainmail_helmet", Head, 2, 165),
            ("chainmail_chestplate", Chest, 5, 240),
            ("chainmail_leggings", Legs, 4, 225),
            ("chainmail_boots", Feet, 1, 195),
        ] {
            let last = armor(item(name, 1, max_damage - 1)).unwrap();
            assert_eq!(
                last,
                Armor {
                    slot,
                    points: expected_points,
                    toughness: 0,
                    max_damage
                }
            );
            assert_eq!(armor(item(name, 1, max_damage)), None);
            assert_eq!(armor(item(name, 2, 0)), None);
            points += last.points;
        }
        assert_eq!(points, 12);
        assert!((reduce_damage(6.0, points, 0).unwrap() - 3.84).abs() < 0.00001);
    }

    #[test]
    fn exact_leather_armor_has_seven_points_no_toughness_and_independent_wear_caps() {
        use EquipmentSlot::*;
        let mut points = 0;
        for (name, slot, expected_points, max_damage) in [
            ("leather_helmet", Head, 1, 55),
            ("leather_chestplate", Chest, 3, 80),
            ("leather_leggings", Legs, 2, 75),
            ("leather_boots", Feet, 1, 65),
        ] {
            let last = armor(item(name, 1, max_damage - 1)).unwrap();
            assert_eq!(
                last,
                Armor {
                    slot,
                    points: expected_points,
                    toughness: 0,
                    max_damage
                }
            );
            assert_eq!(armor(item(name, 1, max_damage)), None);
            assert_eq!(armor(item(name, 2, 0)), None);
            points += last.points;
        }
        assert_eq!(points, 7);
        assert!((reduce_damage(6.0, points, 0).unwrap() - 5.04).abs() < 0.00001);
    }

    #[test]
    fn only_a_valid_wooden_sword_fits_the_current_critical_damage_and_wear_budget() {
        assert_eq!(wooden_sword_critical(item("wooden_sword", 1, 0)), Some(6.0));
        assert_eq!(wooden_sword_critical(item("wooden_sword", 1, 58)), Some(6.0));
        assert_eq!(wooden_sword_critical(item("wooden_sword", 1, 59)), None);
        assert_eq!(wooden_sword_critical(item("wooden_sword", 2, 0)), None);
        assert_eq!(wooden_sword_critical(item("iron_sword", 1, 0)), None);
        assert!((reduce_damage(6.0, 6, 0).unwrap() - 5.28).abs() < 1e-6);
    }

    #[test]
    fn defense_matches_fixed_cases_and_rejects_out_of_domain_input() {
        for (raw, points, toughness, expected) in [
            (6.0, 6, 0, 5.28),
            (1.0, 15, 0, 0.42),
            (6.0, 0, 0, 6.0),
            (6.0, 2, 0, 5.904),
            (6.0, 8, 2, 4.656),
            (6.0, 10, 2, 4.176),
            (6.0, 20, 8, 1.56),
        ] {
            assert!((reduce_damage(raw, points, toughness).unwrap() - expected).abs() < 1e-6);
        }
        for (raw, points, toughness) in [
            (0.0, 0, 0),
            (-1.0, 20, 0),
            (6.01, 0, 0),
            (1.0, 21, 0),
            (1.0, 20, 9),
            (f32::NAN, 1, 0),
            (f32::INFINITY, 0, 0),
        ] {
            assert_eq!(reduce_damage(raw, points, toughness), None);
        }
    }
}
