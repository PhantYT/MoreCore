//! Fertilization and one natural growth attempt on ordinary crops. No RNG,
//! inventory, schedule or world access: callers sample and commit.

use morecore_data::BlockState;

const MAX_AGE: usize = 7;
const AGES: [&str; MAX_AGE + 1] = ["0", "1", "2", "3", "4", "5", "6", "7"];

fn crop_age(state: BlockState) -> Option<usize> {
    if !state.is_valid() || !matches!(state.block().name, "wheat" | "carrots" | "potatoes") {
        return None;
    }
    let current = state.get("age")?;
    AGES.iter().position(|&age| age == current)
}

/// Only a supported immature crop can consume bone meal in this subset.
pub(in crate::game) fn can_fertilize(state: BlockState) -> bool {
    crop_age(state).is_some_and(|age| age < MAX_AGE)
}

/// Apply a caller-sampled inclusive 2..5 age increase, clamping to 7.
/// Mature, malformed and unsupported states must not consume a meal.
pub(in crate::game) fn fertilize(state: BlockState, increase: u8) -> Option<BlockState> {
    if !(2..=5).contains(&increase) {
        return None;
    }
    let age = crop_age(state)?;
    if age == MAX_AGE {
        return None;
    }
    state.with("age", AGES[(age + usize::from(increase)).min(MAX_AGE)])
}

/// Apply one caller-sampled natural growth attempt. The caller supplies known
/// combined light and a uniform integer in 0..chance_denominator; only 0 wins.
/// The probability and cadence are deliberate approximations, not a claim
/// about vanilla's soil/hydration-dependent random-tick model.
pub(in crate::game) fn grow_naturally(
    state: BlockState,
    below: BlockState,
    light: Option<u8>,
    roll: u32,
    chance_denominator: u32,
) -> Option<BlockState> {
    if chance_denominator == 0
        || roll != 0
        || !matches!(light, Some(9..=15))
        || !below.is_valid()
        || below.block().name != "farmland"
    {
        return None;
    }
    let age = crop_age(state)?;
    state.with("age", AGES.get(age + 1)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn exact_rolls_advance_all_ordinary_crops_and_clamp_at_seven() {
        for name in ["wheat", "carrots", "potatoes"] {
            let crop = block(name);
            for (age, &value) in AGES.iter().enumerate() {
                let state = crop.with("age", value).unwrap();
                assert_eq!(can_fertilize(state), age < MAX_AGE);
                for increase in 2u8..=5 {
                    let result = fertilize(state, increase);
                    let expected_age = (age + usize::from(increase)).min(MAX_AGE);
                    let expected = (age < MAX_AGE).then(|| crop.with("age", AGES[expected_age]).unwrap());
                    assert_eq!(result, expected, "{name} age {age}, roll {increase}");
                }
            }
        }
    }

    #[test]
    fn invalid_rolls_mature_and_unsupported_states_decline() {
        for increase in [0, 1, 6, u8::MAX] {
            assert_eq!(fertilize(block("wheat"), increase), None);
        }
        for state in [
            block("beetroots"),
            block("nether_wart"),
            block("dandelion"),
            block("wheat[age=7]"),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert!(!can_fertilize(state));
            assert_eq!(fertilize(state, 5), None);
        }
    }

    #[test]
    fn natural_success_advances_exactly_one_with_farmland_and_known_bright_light() {
        for name in ["wheat", "carrots", "potatoes"] {
            let crop = block(name);
            for (age, &before) in AGES.iter().enumerate() {
                let state = crop.with("age", before).unwrap();
                for soil in ["farmland[moisture=0]", "farmland[moisture=7]"] {
                    for light in 9..=15 {
                        let after = AGES.get(age + 1).map(|&v| crop.with("age", v).unwrap());
                        assert_eq!(grow_naturally(state, block(soil), Some(light), 0, 4), after);
                    }
                }
            }
        }
        let wheat = block("wheat");
        assert_eq!(
            grow_naturally(wheat, block("farmland"), Some(9), 0, 1),
            wheat.with("age", "1")
        );
    }

    #[test]
    fn natural_attempt_rejects_bad_light_soil_crop_and_draw() {
        let age0 = block("carrots");
        let soil = block("farmland");
        for light in [None, Some(0), Some(8), Some(16), Some(u8::MAX)] {
            assert_eq!(grow_naturally(age0, soil, light, 0, 4), None);
        }
        for dirt in [
            BlockState::AIR,
            block("grass_block"),
            block("dirt"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(grow_naturally(age0, dirt, Some(15), 0, 4), None);
        }
        for state in [
            block("beetroots"),
            block("nether_wart"),
            block("poppy"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(grow_naturally(state, soil, Some(15), 0, 4), None);
        }
        for (roll, denominator) in [(0, 0), (1, 4), (3, 4), (4, 4), (u32::MAX, 4)] {
            assert_eq!(grow_naturally(age0, soil, Some(15), roll, denominator), None);
        }
    }
}
