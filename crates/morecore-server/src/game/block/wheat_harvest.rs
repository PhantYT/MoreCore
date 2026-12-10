//! Ordinary wheat drops for accepted manual harvesting. No world writes,
//! entity admission, Fortune, explosions, or random source in this rule.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::game) struct WheatDrops {
    pub wheat: Option<ItemStack>,
    pub seeds: ItemStack,
}

pub(in crate::game) fn is_wheat(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "wheat"
}

/// Accept caller-sampled independent integers in 0..7 (upper bound excluded).
/// Immature wheat yields one seed. Mature wheat yields one wheat and the base
/// seed plus three bonus trials with probability 4/7 each, the fraction
/// corresponding to the ordinary vanilla 1.21.11 declarative table's rounded
/// probability. Caller has already attested a manual unenchanted harvest.
pub(in crate::game) fn drops(state: BlockState, seed_rolls: [u8; 3]) -> Option<WheatDrops> {
    if !is_wheat(state) || seed_rolls.into_iter().any(|roll| roll >= 7) {
        return None;
    }
    let age = state.get("age")?.parse::<u8>().ok()?;
    let (wheat, seed_count) = match age {
        0..=6 => (None, 1),
        7 => (
            Some(ItemStack::new(item_by_name("wheat")?, 1)),
            1 + seed_rolls.into_iter().filter(|&roll| roll < 4).count() as i32,
        ),
        _ => return None,
    };
    Some(WheatDrops {
        wheat,
        seeds: ItemStack::new(item_by_name("wheat_seeds")?, seed_count),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    #[test]
    fn only_a_mature_wheat_block_gives_wheat_or_bonus_seeds() {
        let state = block("wheat");
        for age in 0..7 {
            let immature = state.with("age", &age.to_string()).unwrap();
            assert!(is_wheat(immature));
            for draws in [[0; 3], [6; 3]] {
                assert_eq!(
                    drops(immature, draws),
                    Some(WheatDrops {
                        wheat: None,
                        seeds: item("wheat_seeds", 1)
                    })
                );
            }
        }
        let mature = state.with("age", "7").unwrap();
        assert_eq!(
            drops(mature, [0, 3, 4]),
            Some(WheatDrops {
                wheat: Some(item("wheat", 1)),
                seeds: item("wheat_seeds", 3)
            })
        );
    }

    #[test]
    fn mature_draw_space_matches_three_independent_four_sevenths_trials() {
        let mature = block("wheat[age=7]");
        let mut outcomes = [0; 4];
        for a in 0..7 {
            for b in 0..7 {
                for c in 0..7 {
                    let loot = drops(mature, [a, b, c]).unwrap();
                    assert_eq!(loot.wheat, Some(item("wheat", 1)));
                    assert_eq!(loot.seeds.item, item_by_name("wheat_seeds").unwrap());
                    outcomes[usize::try_from(loot.seeds.count - 1).unwrap()] += 1;
                }
            }
        }
        assert_eq!(outcomes, [27, 108, 144, 64]);
    }

    #[test]
    fn unsupported_states_and_invalid_draws_do_not_produce_any_items() {
        for state in [
            block("carrots[age=7]"),
            block("hay_block"),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert!(!is_wheat(state));
            assert_eq!(drops(state, [0; 3]), None);
        }
        for state in [block("wheat"), block("wheat[age=7]")] {
            for bad in [[7, 0, 0], [0, 99, 0], [0, 0, u8::MAX]] {
                assert_eq!(drops(state, bad), None);
            }
        }
    }
}
