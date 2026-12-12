//! Ordinary empty-hand seed loot for pumpkin and melon stems.

use morecore_data::{BlockState, item_by_name};
use morecore_protocol::packets::play::ItemStack;

fn species(state: BlockState) -> Option<&'static str> {
    if !state.is_valid() {
        return None;
    }
    match state.block().name {
        "melon_stem" | "attached_melon_stem" => Some("melon_seeds"),
        "pumpkin_stem" | "attached_pumpkin_stem" => Some("pumpkin_seeds"),
        _ => None,
    }
}

pub(in crate::game) fn is_stem(state: BlockState) -> bool {
    species(state).is_some()
}

/// The Java table samples Binomial(3, (age + 1)/15), without explosion decay.
/// Attached stems omit the age property and use a fixed probability 8/15.
/// The outer Option rejects invalid input; an empty inner result is valid
/// loot and the block must still be removed without spawning an entity.
pub(in crate::game) fn drops(state: BlockState, rolls: [u8; 3]) -> Option<Option<ItemStack>> {
    let seeds = item_by_name(species(state)?)?;
    let wins = match state.block().name {
        "attached_melon_stem" | "attached_pumpkin_stem" => 8,
        _ => state.get("age")?.parse::<u8>().ok().filter(|&age| age <= 7)? + 1,
    };
    if rolls.iter().any(|&roll| roll >= 15) {
        return None;
    }
    let count = rolls.into_iter().filter(|&roll| roll < wins).count() as i32;
    Some((count > 0).then(|| ItemStack::new(seeds, count)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vanilla_binomial_counts_at_all_ages_and_for_both_species() {
        for (stem, seed) in [("melon_stem", "melon_seeds"), ("pumpkin_stem", "pumpkin_seeds")] {
            let seed = item_by_name(seed).unwrap();
            for age in 0..=7 {
                let state = BlockState::parse(&format!("{stem}[age={age}]")).unwrap();
                assert!(is_stem(state));
                assert_eq!(drops(state, [age + 1; 3]), Some(None));
                for expected in 1..=3 {
                    let rolls = std::array::from_fn(|i| if i < expected { age } else { age + 1 });
                    assert_eq!(
                        drops(state, rolls),
                        Some(Some(ItemStack::new(seed, expected as i32)))
                    );
                }
                assert_eq!(drops(state, [0, 0, 15]), None);
            }
        }
        for name in ["melon", "pumpkin", "wheat"] {
            let state = BlockState::default_of(name).unwrap();
            assert!(!is_stem(state));
            assert_eq!(drops(state, [0; 3]), None);
        }
        assert_eq!(drops(BlockState(u16::MAX), [0; 3]), None);
    }

    #[test]
    fn attached_stems_use_fixed_eight_in_fifteen_for_every_facing() {
        for (stem, seed) in [
            ("attached_melon_stem", "melon_seeds"),
            ("attached_pumpkin_stem", "pumpkin_seeds"),
        ] {
            let item = item_by_name(seed).unwrap();
            for facing in ["north", "south", "west", "east"] {
                let state = BlockState::parse(&format!("{stem}[facing={facing}]")).unwrap();
                assert!(is_stem(state));
                assert_eq!(drops(state, [8, 8, 8]), Some(None));
                assert_eq!(drops(state, [7, 8, 8]), Some(Some(ItemStack::new(item, 1))));
                assert_eq!(drops(state, [7, 8, 7]), Some(Some(ItemStack::new(item, 2))));
                assert_eq!(drops(state, [7, 7, 7]), Some(Some(ItemStack::new(item, 3))));
                assert_eq!(drops(state, [15, 7, 7]), None);
            }
        }
    }
}
