//! A small guaranteed-input composter: no random inputs, hoppers or drops.

use morecore_data::BlockState;

pub const MATURATION_TICKS: u64 = 20;
const LEVELS: [&str; 9] = ["0", "1", "2", "3", "4", "5", "6", "7", "8"];

#[derive(Debug, PartialEq, Eq)]
pub enum Use {
    Fill {
        replacement: BlockState,
        maturation: Option<BlockState>,
    },
    Extract {
        replacement: BlockState,
    },
    Unchanged,
}

pub fn ready(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "composter" && state.get("level") == Some("8")
}

pub fn plan(state: BlockState, item: Option<&str>) -> Option<Use> {
    if !state.is_valid() || state.block().name != "composter" {
        return None;
    }
    let level = state.get("level")?;
    let old = LEVELS.iter().position(|&n| n == level)?;
    if item.is_none() {
        return Some(if old == 8 {
            Use::Extract {
                replacement: state.with("level", "0")?,
            }
        } else {
            Use::Unchanged
        });
    }
    if !matches!(item, Some("cake" | "pumpkin_pie")) {
        return None;
    }
    if old >= 7 {
        return Some(Use::Unchanged);
    }
    let next = old + 1;
    Some(Use::Fill {
        replacement: state.with("level", LEVELS[next])?,
        maturation: (next == 7).then(|| state.with("level", "8")).flatten(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guaranteed_fill_schedules_only_final_layer_and_pays_one_ready_extraction() {
        let empty = BlockState::default_of("composter").unwrap();
        for (i, &level) in LEVELS.iter().enumerate() {
            let state = empty.with("level", level).unwrap();
            assert_eq!(plan(state, Some("wheat_seeds")), None);
            if i < 7 {
                let replacement = empty.with("level", LEVELS[i + 1]).unwrap();
                let maturation = (i == 6).then(|| empty.with("level", "8").unwrap());
                for input in ["cake", "pumpkin_pie"] {
                    assert_eq!(
                        plan(state, Some(input)),
                        Some(Use::Fill {
                            replacement,
                            maturation
                        })
                    );
                }
            } else {
                assert_eq!(plan(state, Some("cake")), Some(Use::Unchanged));
            }
            if i == 8 {
                assert_eq!(plan(state, None), Some(Use::Extract { replacement: empty }));
            } else {
                assert_eq!(plan(state, None), Some(Use::Unchanged));
            }
        }
        assert_eq!(plan(BlockState::AIR, Some("cake")), None);
        assert_eq!(plan(BlockState(u16::MAX), None), None);
    }
}
