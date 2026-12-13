//! Pure horizontal comparator inputs, mode and ordinary chest fullness.
//! Runtime power propagation, retained comparator output and timing are separate.

#![allow(dead_code, reason = "pure comparator rules precede runtime propagation")]

use morecore_data::{AIR_ITEM, BlockState, ITEMS};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::Direction;

const MAX_POWER: u8 = 15;
const SINGLE_CHEST_SLOTS: usize = 27;
const DOUBLE_CHEST_SLOTS: usize = 54;
const STACK_UNITS: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) enum ComparatorMode {
    Compare,
    Subtract,
}

fn comparator(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "comparator"
}

/// The facing property points to the main input, as for an ordinary repeater.
pub(in crate::game) fn input_direction(state: BlockState) -> Option<Direction> {
    if !comparator(state) {
        return None;
    }
    let facing = state.get("facing")?;
    [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ]
    .into_iter()
    .find(|direction| direction.name() == facing)
}

pub(in crate::game) fn output_direction(state: BlockState) -> Option<Direction> {
    input_direction(state).map(Direction::opposite)
}

pub(in crate::game) fn mode(state: BlockState) -> Option<ComparatorMode> {
    if !comparator(state) {
        return None;
    }
    match state.get("mode")? {
        "compare" => Some(ComparatorMode::Compare),
        "subtract" => Some(ComparatorMode::Subtract),
        _ => None,
    }
}

pub(in crate::game) fn set_mode(state: BlockState, next: ComparatorMode) -> Option<BlockState> {
    if !comparator(state) {
        return None;
    }
    let value = match next {
        ComparatorMode::Compare => "compare",
        ComparatorMode::Subtract => "subtract",
    };
    state.with("mode", value)
}

pub(in crate::game) fn cycle_mode(state: BlockState) -> Option<BlockState> {
    let next = match mode(state)? {
        ComparatorMode::Compare => ComparatorMode::Subtract,
        ComparatorMode::Subtract => ComparatorMode::Compare,
    };
    set_mode(state, next)
}

pub(in crate::game) fn powered(state: BlockState) -> Option<bool> {
    if !comparator(state) {
        return None;
    }
    match state.get("powered")? {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

/// Set only the visual powered bit. Analog output itself is not a block property.
pub(in crate::game) fn set_powered(state: BlockState, power: bool) -> Option<BlockState> {
    if !comparator(state) {
        return None;
    }
    state.with("powered", if power { "true" } else { "false" })
}

/// Compare uses the full rear input when it is at least the stronger side.
/// Subtract removes that strongest side, not both sides combined.
pub(in crate::game) fn output(mode: ComparatorMode, rear: u8, left: u8, right: u8) -> u8 {
    let rear = rear.min(MAX_POWER);
    let side = left.max(right).min(MAX_POWER);
    match mode {
        ComparatorMode::Compare if rear >= side => rear,
        ComparatorMode::Compare => 0,
        ComparatorMode::Subtract => rear.saturating_sub(side),
    }
}

/// The direct rear comparator signal of a plain or candle-decorated cake.
pub(in crate::game) fn cake_signal(state: BlockState) -> Option<u8> {
    if !state.is_valid() {
        return None;
    }
    match state.block().name {
        "cake" => {
            let bites: u8 = state.get("bites")?.parse().ok()?;
            (bites <= 6).then(|| (7 - bites) * 2)
        }
        name if name == "candle_cake" || name.ends_with("_candle_cake") => {
            matches!(state.get("lit"), Some("true" | "false")).then_some(14)
        }
        _ => None,
    }
}

/// A comparator reading a bulb measures stored light, not current input power.
pub(in crate::game) fn copper_bulb_signal(state: BlockState) -> Option<u8> {
    if !super::toggle_use::is_copper_bulb(state) {
        return None;
    }
    match state.get("lit")? {
        "true" => Some(15),
        "false" => Some(0),
        _ => None,
    }
}

/// Reading honey needs only the block's exact canonical level, not its bees.
pub(in crate::game) fn honey_signal(state: BlockState) -> Option<u8> {
    if !state.is_valid() || !matches!(state.block().name, "bee_nest" | "beehive") {
        return None;
    }
    let level: u8 = state.get("honey_level")?.parse().ok()?;
    (level <= 5).then_some(level)
}

/// A composter emits its exact current level, including the mature
/// level eight. This is a read of ordinary block state, not inventory.
pub(in crate::game) fn composter_signal(state: BlockState) -> Option<u8> {
    if !state.is_valid() || state.block().name != "composter" {
        return None;
    }
    let level: u8 = state.get("level")?.parse().ok()?;
    (level <= 8).then_some(level)
}

/// Direct analog strength of a contained cauldron, never a free fluid block.
pub(in crate::game) fn cauldron_signal(state: BlockState) -> Option<u8> {
    if !state.is_valid() {
        return None;
    }
    match state.block().name {
        "cauldron" => Some(0),
        "lava_cauldron" => Some(3),
        "water_cauldron" | "powder_snow_cauldron" => {
            let level = state.get("level")?.parse().ok()?;
            (1..=3).contains(&level).then_some(level)
        }
        _ => None,
    }
}

/// Direct rear interpolation of a respawn anchor's charge states (Java: floor(15 × n / 4)).
pub(in crate::game) fn respawn_anchor_signal(state: BlockState) -> Option<u8> {
    if !state.is_valid() || state.block().name != "respawn_anchor" {
        return None;
    }
    let charge: u8 = state.get("charges")?.parse().ok()?;
    (charge <= 4).then(|| MAX_POWER * charge / 4)
}

/// An End portal frame reads its own eye, not a complete or open ring.
pub(in crate::game) fn end_portal_frame_signal(state: BlockState) -> Option<u8> {
    if !state.is_valid() || state.block().name != "end_portal_frame" {
        return None;
    }
    match state.get("eye")? {
        "true" => Some(MAX_POWER),
        "false" => Some(0),
        _ => None,
    }
}

/// Signal from a plain, ordinary chest: zero when empty, otherwise one plus
/// floor(14 × mean fraction filled). Both ordinary single and double sizes are
/// supported. Canonical item caps are 1, 16 or 64, so each occupied fraction is
/// measured in exact sixty-fourths; no rounding drift at a strength boundary.
///
/// The caller attests components: ItemStack cannot preserve unmodeled ones.
pub(in crate::game) fn chest_signal(slots: &[Option<ItemStack>]) -> Option<u8> {
    if !matches!(slots.len(), SINGLE_CHEST_SLOTS | DOUBLE_CHEST_SLOTS) {
        return None;
    }
    let mut filled = 0u32;
    for stack in slots.iter().flatten() {
        let max = u32::from(ITEMS.get(usize::from(stack.item))?.max_stack);
        if stack.item == AIR_ITEM || stack.damage != 0 || !matches!(max, 1 | 16 | 64) {
            return None;
        }
        let count = u32::try_from(stack.count).ok()?;
        if !(1..=max).contains(&count) {
            return None;
        }
        filled += count * (STACK_UNITS / max);
    }
    if filled == 0 {
        return Some(0);
    }
    Some((1 + 14 * filled / (slots.len() as u32 * STACK_UNITS)) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ComparatorMode::{Compare, Subtract};
    use Direction::{East, North, South, West};

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(morecore_data::item_by_name(name).unwrap(), count)
    }

    #[test]
    fn creative_anchor_has_four_charge_steps_and_exact_floored_strength() {
        let mut state = BlockState::default_of("respawn_anchor").unwrap();
        for strength in [0, 3, 7, 11, 15] {
            assert_eq!(respawn_anchor_signal(state), Some(strength));
            state = crate::game::block::toggle_use::charge_respawn_anchor(state).unwrap();
        }
        assert_eq!(state.get("charges"), Some("4"));
        assert_eq!(respawn_anchor_signal(BlockState::AIR), None);
        assert!(crate::game::block::toggle_use::charge_respawn_anchor(BlockState::AIR).is_none());
    }

    #[test]
    fn copper_bulb_analog_output_ignores_its_input_latch() {
        for powered in ["false", "true"] {
            for lit in ["false", "true"] {
                let state = BlockState::from_properties(
                    "waxed_oxidized_copper_bulb",
                    [("powered", powered), ("lit", lit)],
                )
                .unwrap();
                assert_eq!(
                    copper_bulb_signal(state),
                    Some(if lit == "true" { 15 } else { 0 })
                );
            }
        }
        assert_eq!(
            copper_bulb_signal(BlockState::default_of("redstone_lamp").unwrap()),
            None
        );
    }

    #[test]
    fn cauldron_analog_outputs_contained_levels_only() {
        for (name, expected) in [
            ("cauldron", Some(0)),
            ("lava_cauldron", Some(3)),
            ("water", None),
            ("water_cauldron[level=1]", Some(1)),
            ("water_cauldron[level=2]", Some(2)),
            ("water_cauldron[level=3]", Some(3)),
            ("powder_snow_cauldron[level=1]", Some(1)),
            ("powder_snow_cauldron[level=2]", Some(2)),
            ("powder_snow_cauldron[level=3]", Some(3)),
        ] {
            assert_eq!(cauldron_signal(BlockState::parse(name).unwrap()), expected);
        }
        assert_eq!(cauldron_signal(BlockState(u16::MAX)), None);
    }

    #[test]
    fn plain_cake_signal_is_twice_the_number_of_remaining_slices() {
        for bites in 0..=6 {
            let cake = BlockState::from_properties("cake", [("bites", bites.to_string().as_str())]).unwrap();
            assert_eq!(cake_signal(cake), Some((7 - bites) * 2));
        }
        assert_eq!(cake_signal(BlockState::AIR), None);
        assert_eq!(cake_signal(BlockState(u16::MAX)), None);
        for name in ["candle_cake[lit=false]", "red_candle_cake[lit=true]"] {
            assert_eq!(cake_signal(BlockState::parse(name).unwrap()), Some(14));
        }
        assert_eq!(cake_signal(BlockState::default_of("candle").unwrap()), None);
    }

    #[test]
    fn state_transitions_preserve_facing_and_the_other_property() {
        for (facing, outward) in [(North, South), (East, West), (South, North), (West, East)] {
            let state = BlockState::from_properties(
                "comparator",
                [
                    ("facing", facing.name()),
                    ("mode", "compare"),
                    ("powered", "false"),
                ],
            )
            .unwrap();
            assert_eq!(input_direction(state), Some(facing));
            assert_eq!(output_direction(state), Some(outward));
            assert_eq!(mode(state), Some(Compare));
            assert_eq!(powered(state), Some(false));
            let subtract = cycle_mode(state).unwrap();
            assert_eq!(subtract, state.with("mode", "subtract").unwrap());
            assert_eq!(mode(subtract), Some(Subtract));
            assert_eq!(cycle_mode(subtract), Some(state));
            let on = set_powered(subtract, true).unwrap();
            assert_eq!(powered(on), Some(true));
            assert_eq!(on, subtract.with("powered", "true").unwrap());
            assert_eq!(set_powered(on, false), Some(subtract));
            assert_eq!(set_mode(on, Compare), on.with("mode", "compare"));
        }
        for state in [BlockState::default_of("repeater").unwrap(), BlockState(u16::MAX)] {
            assert_eq!(input_direction(state), None);
            assert_eq!(output_direction(state), None);
            assert_eq!(mode(state), None);
            assert_eq!(cycle_mode(state), None);
            assert_eq!(set_mode(state, Compare), None);
            assert_eq!(powered(state), None);
            assert_eq!(set_powered(state, true), None);
        }
    }

    #[test]
    fn analog_modes_use_only_the_strongest_clamped_side() {
        for rear in 0u8..=15 {
            for left in 0u8..=15 {
                for right in 0u8..=15 {
                    let strongest = left.max(right);
                    assert_eq!(
                        output(Compare, rear, left, right),
                        if rear >= strongest { rear } else { 0 }
                    );
                    assert_eq!(
                        output(Subtract, rear, left, right),
                        rear.saturating_sub(strongest)
                    );
                }
            }
        }
        assert_eq!(output(Compare, 255, 255, 253), 15);
        assert_eq!(output(Subtract, 255, 0, 7), 8);
        assert_eq!(output(Subtract, 14, 255, 0), 0);
    }

    #[test]
    fn chest_calculates_exact_normalized_count_boundaries() {
        let mut single = [None; SINGLE_CHEST_SLOTS];
        assert_eq!(chest_signal(&single), Some(0));
        single[0] = Some(item("stone", 1));
        assert_eq!(chest_signal(&single), Some(1));
        single[0] = Some(item("stone", 64));
        single[1] = Some(item("stone", 59));
        assert_eq!(chest_signal(&single), Some(1)); // 123 * 14 < 27 * 64
        single[1] = Some(item("stone", 60));
        assert_eq!(chest_signal(&single), Some(2)); // 124 * 14 >= 27 * 64

        single[0] = Some(item("wooden_sword", 1));
        single[1] = Some(item("ender_pearl", 15));
        assert_eq!(chest_signal(&single), Some(2)); // Same 124 units from max 1 and 16.
        single.fill(Some(item("ender_pearl", 16)));
        single[0] = Some(item("stone", 63));
        assert_eq!(chest_signal(&single), Some(14));
        single[0] = Some(item("wooden_sword", 1));
        assert_eq!(chest_signal(&single), Some(15));

        let mut double = [None; DOUBLE_CHEST_SLOTS];
        double[..SINGLE_CHEST_SLOTS].copy_from_slice(&single);
        assert_eq!(chest_signal(&double), Some(8));
        double[SINGLE_CHEST_SLOTS..].copy_from_slice(&single);
        assert_eq!(chest_signal(&double), Some(15));
    }

    #[test]
    fn chest_declines_unknown_or_noncanonical_plain_stacks_and_wrong_lengths() {
        assert_eq!(chest_signal(&[]), None);
        assert_eq!(chest_signal(&[None; 28]), None);
        let mut chest = [None; SINGLE_CHEST_SLOTS];
        for invalid in [
            ItemStack::new(AIR_ITEM, 1),
            ItemStack::new(u16::MAX, 1),
            item("stone", 0),
            item("stone", -1),
            item("stone", 65),
            item("ender_pearl", 17),
            item("wooden_sword", 1).with_damage(1),
        ] {
            chest[26] = Some(invalid);
            assert_eq!(chest_signal(&chest), None);
        }
    }
    #[test]
    fn exact_honey_level_is_a_small_analog_source() {
        for name in ["beehive", "bee_nest"] {
            for level in 0..=5 {
                let state = BlockState::parse(&format!("{name}[facing=east,honey_level={level}]")).unwrap();
                assert_eq!(honey_signal(state), Some(level));
            }
        }
        assert_eq!(honey_signal(BlockState::default_of("honey_block").unwrap()), None);
        assert_eq!(honey_signal(BlockState(u16::MAX)), None);
    }

    #[test]
    fn composter_signal_keeps_each_level_through_maturation() {
        for level in 0..=8 {
            let state = BlockState::parse(&format!("composter[level={level}]")).unwrap();
            assert_eq!(composter_signal(state), Some(level));
        }
        assert_eq!(composter_signal(BlockState::AIR), None);
        assert_eq!(composter_signal(BlockState(u16::MAX)), None);
    }
}
