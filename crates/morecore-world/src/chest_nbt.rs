//! Strict codec for one ordinary 1.21.11 chest block-entity record.
//! It does not choose which chunks or block entities may be edited.

use std::{error::Error, fmt};

use morecore_data::{AIR_ITEM, ITEMS, item_by_name};
use morecore_nbt::{Compound, List, Tag};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

pub const CHEST_SLOTS: usize = 27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChestNbtError {
    InvalidField(&'static str),
    WrongPosition,
    UnsupportedRecord,
    UnsupportedStack,
    DuplicateSlot(u8),
}

impl fmt::Display for ChestNbtError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidField(field) => write!(out, "invalid chest NBT field: {field}"),
            Self::WrongPosition => write!(out, "chest NBT position does not match the block"),
            Self::UnsupportedRecord => write!(out, "unsupported chest NBT fields"),
            Self::UnsupportedStack => write!(out, "unsupported chest NBT item stack"),
            Self::DuplicateSlot(slot) => write!(out, "duplicate chest NBT slot: {slot}"),
        }
    }
}

impl Error for ChestNbtError {}

fn int(record: &Compound, name: &'static str) -> Result<i32, ChestNbtError> {
    match record.get(name) {
        Some(Tag::Int(value)) => Ok(*value),
        _ => Err(ChestNbtError::InvalidField(name)),
    }
}

fn plain_item_name(stack: ItemStack) -> Result<&'static str, ChestNbtError> {
    let info = ITEMS
        .get(usize::from(stack.item))
        .ok_or(ChestNbtError::UnsupportedStack)?;
    if stack.item == AIR_ITEM || stack.damage != 0 || !(1..=i32::from(info.max_stack)).contains(&stack.count)
    {
        return Err(ChestNbtError::UnsupportedStack);
    }
    Ok(info.name)
}

/// Decode a compact vanilla chest record at the exact position. Named, locked,
/// packed and loot-table containers and all item component overrides are refused.
/// Missing Items or an empty Compound/End list represent a known empty chest.
/// Vanilla 1.21.11 also writes an empty outer components compound; item entries
/// may not have their own components field, even when empty.
///
/// The input is an already parsed Compound: raw duplicate tag names cannot be
/// recovered here. Duplicate entries targeting the same slot are always rejected.
pub fn read_plain_chest(
    record: &Compound,
    expected: BlockPos,
) -> Result<[Option<ItemStack>; CHEST_SLOTS], ChestNbtError> {
    if record.get_str("id") != Some("minecraft:chest") {
        return Err(ChestNbtError::InvalidField("id"));
    }
    let position = BlockPos::new(int(record, "x")?, int(record, "y")?, int(record, "z")?);
    if position != expected {
        return Err(ChestNbtError::WrongPosition);
    }
    if !matches!(record.get("keepPacked"), None | Some(Tag::Byte(0))) {
        return Err(ChestNbtError::InvalidField("keepPacked"));
    }
    match record.get("components") {
        None => (),
        Some(Tag::Compound(components)) if components.is_empty() => (),
        _ => return Err(ChestNbtError::UnsupportedRecord),
    }
    if record.len() > 7
        || record.iter().any(|(key, _)| {
            !matches!(
                key,
                "id" | "x" | "y" | "z" | "keepPacked" | "Items" | "components"
            )
        })
    {
        return Err(ChestNbtError::UnsupportedRecord);
    }
    let mut slots = [None; CHEST_SLOTS];
    let entries = match record.get("Items") {
        None | Some(Tag::List(List::End)) => return Ok(slots),
        Some(Tag::List(List::Compound(entries))) if entries.len() <= CHEST_SLOTS => entries,
        _ => return Err(ChestNbtError::InvalidField("Items")),
    };
    for entry in entries {
        if entry.len() != 3 {
            return Err(ChestNbtError::UnsupportedStack);
        }
        let slot = match entry.get("Slot") {
            Some(Tag::Byte(slot)) if (0..CHEST_SLOTS as i8).contains(slot) => *slot as usize,
            _ => return Err(ChestNbtError::InvalidField("Slot")),
        };
        if slots[slot].is_some() {
            return Err(ChestNbtError::DuplicateSlot(slot as u8));
        }
        let name = entry
            .get_str("id")
            .ok_or(ChestNbtError::InvalidField("item.id"))?;
        if !name.starts_with("minecraft:") {
            return Err(ChestNbtError::UnsupportedStack);
        }
        let item = item_by_name(name).ok_or(ChestNbtError::UnsupportedStack)?;
        let count = int(entry, "count")?;
        let stack = ItemStack::new(item, count);
        plain_item_name(stack)?;
        slots[slot] = Some(stack);
    }
    Ok(slots)
}

/// Encode an ordinary chest record, with items in deterministic ascending slot
/// order. The caller must attest that its reduced ItemStacks are ordinary; the
/// type cannot distinguish custom components stripped by an upstream decoder.
pub fn write_plain_chest(
    pos: BlockPos,
    slots: &[Option<ItemStack>; CHEST_SLOTS],
) -> Result<Compound, ChestNbtError> {
    let mut entries = Vec::new();
    for (slot, &stack) in slots.iter().enumerate() {
        let Some(stack) = stack else { continue };
        let name = plain_item_name(stack)?;
        entries.push(
            Compound::with_capacity(3)
                .with("Slot", Tag::Byte(slot as i8))
                .with("id", format!("minecraft:{name}"))
                .with("count", Tag::Int(stack.count)),
        );
    }
    let items = if entries.is_empty() {
        List::End
    } else {
        List::Compound(entries)
    };
    Ok(Compound::with_capacity(7)
        .with("components", Compound::new())
        .with("id", "minecraft:chest")
        .with("x", Tag::Int(pos.x))
        .with("y", Tag::Int(pos.y))
        .with("z", Tag::Int(pos.z))
        .with("keepPacked", Tag::Byte(0))
        .with("Items", items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_nbt::{ReadLimits, read_named, write_named};

    const POS: BlockPos = BlockPos::new(-16, -24, 31);

    fn stack(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn item(slot: Tag, name: &str, count: Tag) -> Compound {
        Compound::new()
            .with("Slot", slot)
            .with("id", name)
            .with("count", count)
    }

    fn vanilla(items: Option<List>) -> Compound {
        let record = Compound::new()
            .with("id", "minecraft:chest")
            .with("x", POS.x)
            .with("z", POS.z)
            .with("y", POS.y);
        if let Some(items) = items {
            record.with("Items", items)
        } else {
            record
        }
    }

    #[test]
    fn native_empty_and_populated_shapes_roundtrip_through_named_nbt() {
        for empty in [None, Some(List::End), Some(List::Compound(Vec::new()))] {
            assert_eq!(
                read_plain_chest(&vanilla(empty), POS).unwrap(),
                [None; CHEST_SLOTS]
            );
        }
        let empty = write_plain_chest(POS, &[None; CHEST_SLOTS]).unwrap();
        assert_eq!(empty.get("Items"), Some(&Tag::List(List::End)));

        let mut slots = [None; CHEST_SLOTS];
        slots[0] = Some(stack("stone", 64));
        slots[9] = Some(stack("wooden_sword", 1));
        slots[26] = Some(stack("ender_pearl", 16));
        let input = vanilla(Some(List::Compound(vec![
            item(Tag::Byte(26), "minecraft:ender_pearl", Tag::Int(16)),
            item(Tag::Byte(0), "minecraft:stone", Tag::Int(64)),
            item(Tag::Byte(9), "minecraft:wooden_sword", Tag::Int(1)),
        ])));
        assert_eq!(read_plain_chest(&input, POS).unwrap(), slots);
        let with_native_metadata = input
            .with("keepPacked", Tag::Byte(0))
            .with("components", Compound::new());
        assert_eq!(read_plain_chest(&with_native_metadata, POS).unwrap(), slots);
        let encoded = write_plain_chest(POS, &slots).unwrap();
        assert_eq!(encoded.get("keepPacked"), Some(&Tag::Byte(0)));
        let Some(Tag::List(List::Compound(entries))) = encoded.get("Items") else {
            panic!("missing items")
        };
        assert_eq!(
            entries.iter().map(|entry| entry.get("Slot")).collect::<Vec<_>>(),
            [Some(&Tag::Byte(0)), Some(&Tag::Byte(9)), Some(&Tag::Byte(26))]
        );
        assert_eq!(encoded.get_compound("components"), Some(&Compound::new()));
        let mut bytes = Vec::new();
        write_named(&mut bytes, "", &encoded).unwrap();
        let (_, decoded) = read_named(&mut bytes.as_slice(), ReadLimits::default()).unwrap();
        assert_eq!(read_plain_chest(&decoded, POS).unwrap(), slots);
    }

    #[test]
    fn rejects_wrong_record_position_type_or_nonstandard_data() {
        let ordinary = vanilla(None);
        assert_eq!(
            read_plain_chest(&ordinary, BlockPos::new(POS.x + 1, POS.y, POS.z)),
            Err(ChestNbtError::WrongPosition)
        );
        for (key, value) in [
            ("id", Tag::from("chest")),
            ("id", Tag::from("minecraft:trapped_chest")),
            ("x", Tag::Long(i64::from(POS.x))),
            ("y", Tag::Short(POS.y as i16)),
            ("z", Tag::Double(f64::from(POS.z))),
            ("keepPacked", Tag::Byte(1)),
            ("keepPacked", Tag::Int(0)),
            ("LootTable", Tag::from("minecraft:chests/simple_dungeon")),
            ("LootTableSeed", Tag::Long(0)),
            ("CustomName", Tag::from("Chest")),
            ("Lock", Tag::from("Secret")),
            ("unrecognized", Tag::Byte(0)),
            ("components", Tag::Byte(0)),
            (
                "components",
                Compound::new().with("minecraft:custom_name", "Custom").into(),
            ),
            ("Items", Tag::List(List::Byte(Vec::new()))),
        ] {
            assert!(
                read_plain_chest(&ordinary.clone().with(key, value), POS).is_err(),
                "{key}"
            );
        }
        let mut missing_pos = ordinary;
        missing_pos.remove("z");
        assert_eq!(
            read_plain_chest(&missing_pos, POS),
            Err(ChestNbtError::InvalidField("z"))
        );
    }

    #[test]
    fn rejects_slot_aliasing_sparse_overflow_and_unknown_or_nonplain_items() {
        let ordinary = item(Tag::Byte(3), "minecraft:stone", Tag::Int(64));
        for edit in [
            ordinary.clone().with("Slot", Tag::Byte(-1)),
            ordinary.clone().with("Slot", Tag::Byte(27)),
            ordinary.clone().with("Slot", Tag::Int(3)),
            ordinary.clone().with("id", "stone"),
            ordinary.clone().with("id", "mod:stone"),
            ordinary.clone().with("id", "minecraft:air"),
            ordinary.clone().with("id", "minecraft:no_such_item"),
            ordinary.clone().with("count", Tag::Byte(64)),
            ordinary.clone().with("count", Tag::Int(0)),
            ordinary.clone().with("count", Tag::Int(-1)),
            ordinary.clone().with("count", Tag::Int(65)),
            ordinary.clone().with("count", Tag::Int(i32::MAX)),
            ordinary.clone().with("components", Compound::new()),
            ordinary.clone().with("tag", Compound::new()),
        ] {
            assert!(read_plain_chest(&vanilla(Some(List::Compound(vec![edit]))), POS).is_err());
        }
        let duplicate = vanilla(Some(List::Compound(vec![ordinary.clone(), ordinary.clone()])));
        assert_eq!(
            read_plain_chest(&duplicate, POS),
            Err(ChestNbtError::DuplicateSlot(3))
        );
        let oversized = vanilla(Some(List::Compound(vec![ordinary; CHEST_SLOTS + 1])));
        assert_eq!(
            read_plain_chest(&oversized, POS),
            Err(ChestNbtError::InvalidField("Items"))
        );
    }

    #[test]
    fn writer_refuses_wear_unknown_ids_air_and_noncanonical_counts() {
        let mut slots = [None; CHEST_SLOTS];
        for invalid in [
            stack("wooden_sword", 1).with_damage(1),
            ItemStack::new(u16::MAX, 1),
            ItemStack::new(AIR_ITEM, 1),
            stack("dirt", 0),
            stack("dirt", -1),
            stack("ender_pearl", 17),
            stack("wooden_sword", 2),
        ] {
            slots[26] = Some(invalid);
            assert_eq!(
                write_plain_chest(POS, &slots),
                Err(ChestNbtError::UnsupportedStack)
            );
        }
    }
}
