//! Fertilization and one natural growth attempt on ordinary crops. No RNG,
//! inventory, schedule or world access: callers sample and commit.

use morecore_data::BlockState;

const MAX_AGE: usize = 7;
const AGES: [&str; MAX_AGE + 1] = ["0", "1", "2", "3", "4", "5", "6", "7"];

fn fertilizer_age(state: BlockState) -> Option<(usize, usize)> {
    if !state.is_valid() {
        return None;
    }
    let max_age = match state.block().name {
        "wheat" | "carrots" | "potatoes" => MAX_AGE,
        "beetroots" => 3,
        _ => return None,
    };
    let current = state.get("age")?;
    let age = AGES.iter().position(|&age| age == current)?;
    (age < max_age).then_some((age, max_age))
}

/// Only a supported immature crop can consume bone meal in this subset.
pub(in crate::game) fn can_fertilize(state: BlockState) -> bool {
    fertilizer_age(state).is_some()
}

/// Apply a caller-sampled inclusive 2..5 base increase. Beetroot's
/// vanilla integer division by three maps 2 to zero and 3..5 to one.
/// Some(original) is an accepted use without a change, not a refusal.
pub(in crate::game) fn fertilize(state: BlockState, base_increase: u8) -> Option<BlockState> {
    if !(2..=5).contains(&base_increase) {
        return None;
    }
    let (age, max_age) = fertilizer_age(state)?;
    let increase = if max_age == 3 {
        base_increase / 3
    } else {
        base_increase
    };
    state.with("age", AGES[(age + usize::from(increase)).min(max_age)])
}

/// The next age and whether this crop skips a third of its random ticks.
fn natural_next(state: BlockState) -> Option<(usize, bool)> {
    if !state.is_valid() {
        return None;
    }
    let beetroot = match state.block().name {
        "wheat" | "carrots" | "potatoes" => false,
        "beetroots" => true,
        _ => return None,
    };
    let current = state.get("age")?;
    let age = AGES.iter().position(|&age| age == current)?;
    let max_age = if beetroot { 3 } else { MAX_AGE };
    (age < max_age).then_some((age + 1, beetroot))
}

pub(in crate::game) fn can_grow_naturally(state: BlockState) -> bool {
    natural_next(state).is_some()
}

/// Beetroot's vanilla random tick skips one third of attempts before the
/// shared crop rule. Two winning outcomes out of 3D give the same probability
/// as applying that extra gate independently, with one constant-time draw.
fn natural_draw_rule(beetroot: bool, base_denominator: u32) -> Option<(u32, u32)> {
    if base_denominator == 0 {
        return None;
    }
    if beetroot {
        Some((base_denominator.checked_mul(3)?, 2))
    } else {
        Some((base_denominator, 1))
    }
}

pub(in crate::game) fn natural_roll_bound(state: BlockState, base_denominator: u32) -> Option<u32> {
    let (_, beetroot) = natural_next(state)?;
    natural_draw_rule(beetroot, base_denominator).map(|(bound, _)| bound)
}

/// Apply one caller-sampled attempt on known farmland in bright light. The
/// base chance and cadence remain MoreCore's existing approximation of the
/// vanilla light/soil-sensitive random-tick model.
pub(in crate::game) fn grow_naturally(
    state: BlockState,
    below: BlockState,
    light: Option<u8>,
    roll: u32,
    chance_denominator: u32,
) -> Option<BlockState> {
    if !matches!(light, Some(9..=15)) || !below.is_valid() || below.block().name != "farmland" {
        return None;
    }
    let (next_age, beetroot) = natural_next(state)?;
    let (_, wins) = natural_draw_rule(beetroot, chance_denominator)?;
    if roll >= wins {
        return None;
    }
    state.with("age", AGES[next_age])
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
            block("beetroots[age=3]"),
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
    fn beetroot_bone_meal_accepts_one_noop_and_three_growth_rolls_at_each_immature_age() {
        for age in 0..3 {
            let state = block(&format!("beetroots[age={age}]"));
            let next = block(&format!("beetroots[age={}]", age + 1));
            assert!(can_fertilize(state));
            assert_eq!(fertilize(state, 2), Some(state));
            for roll in 3..=5 {
                assert_eq!(fertilize(state, roll), Some(next));
            }
        }
        let mature = block("beetroots[age=3]");
        assert!(!can_fertilize(mature));
        for roll in 2..=5 {
            assert_eq!(fertilize(mature, roll), None);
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
    fn beetroot_natural_growth_advances_one_to_age_three() {
        let farmland = block("farmland");
        for age in 0..=3 {
            let state = block(&format!("beetroots[age={age}]"));
            assert_eq!(can_grow_naturally(state), age < 3);
            let expected = AGES
                .get(age + 1)
                .filter(|_| age < 3)
                .and_then(|next| state.with("age", next));
            for roll in 0..=1 {
                assert_eq!(grow_naturally(state, farmland, Some(9), roll, 1), expected);
            }
            assert_eq!(grow_naturally(state, farmland, Some(15), 2, 1), None);
            assert_eq!(grow_naturally(state, block("soul_sand"), Some(15), 0, 1), None);
            assert_eq!(grow_naturally(state, farmland, Some(8), 0, 1), None);
        }
    }

    #[test]
    fn beetroot_random_ticks_keep_exactly_two_thirds_of_the_base_chance() {
        let farmland = block("farmland");
        let beet = block("beetroots[age=1]");
        let wheat = block("wheat[age=1]");
        for base in [1, 4, 17] {
            for (crop, bound, wins) in [(beet, 3 * base, 2), (wheat, base, 1)] {
                assert_eq!(natural_roll_bound(crop, base), Some(bound));
                assert_eq!(
                    (0..bound)
                        .filter(|&roll| grow_naturally(crop, farmland, Some(15), roll, base).is_some())
                        .count(),
                    wins
                );
            }
        }
        assert_eq!(natural_roll_bound(beet, 0), None);
        assert_eq!(natural_roll_bound(beet, u32::MAX), None);
        assert_eq!(natural_roll_bound(wheat, u32::MAX), Some(u32::MAX));
        assert_eq!(natural_roll_bound(block("beetroots[age=3]"), 1), None);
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
            block("beetroots[age=3]"),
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
