//! One bone meal use on a narrow set of ordinary crops. No RNG, inventory,
//! scheduled growth or world access in the rule: callers sample and commit.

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
}
