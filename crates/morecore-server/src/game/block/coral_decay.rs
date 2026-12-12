//! A known dry full coral block dies after a bounded vanilla tick delay.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub const DELAY: std::ops::Range<u64> = 60..100;

pub fn dry_replacement(
    pos: BlockPos,
    coral: BlockState,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !coral.is_valid() {
        return None;
    }
    let dead = match coral.block().name {
        "tube_coral_block" => "dead_tube_coral_block",
        "brain_coral_block" => "dead_brain_coral_block",
        "bubble_coral_block" => "dead_bubble_coral_block",
        "fire_coral_block" => "dead_fire_coral_block",
        "horn_coral_block" => "dead_horn_coral_block",
        _ => return None,
    };
    for side in Direction::ALL {
        let p = pos.relative(side);
        if p.chunk() != pos.chunk() {
            return None;
        }
        let state = loaded(p).filter(|s| s.is_valid())?;
        if state.block().name == "water" || super::holds_water(state) {
            return None;
        }
    }
    BlockState::default_of(dead)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_known_dry_same_chunk_neighborhood_kills_a_full_coral() {
        let p = BlockPos::new(4, 10, 4);
        for family in ["brain", "fire", "tube", "bubble", "horn"] {
            let coral = BlockState::default_of(&format!("{family}_coral_block")).unwrap();
            let dead = BlockState::default_of(&format!("dead_{family}_coral_block"));
            assert_eq!(dry_replacement(p, coral, |_| Some(BlockState::AIR)), dead);
            let below = p.relative(Direction::Down);
            for s in ["water[level=3]", "sea_pickle[pickles=2,waterlogged=true]"] {
                let wet = BlockState::parse(s);
                assert!(wet.is_some());
                assert_eq!(
                    dry_replacement(p, coral, |pos| if pos == below {
                        wet
                    } else {
                        Some(BlockState::AIR)
                    }),
                    None
                );
            }
            assert_eq!(dry_replacement(p, coral, |_| None), None);
            assert_eq!(
                dry_replacement(BlockPos::new(0, 10, 1), coral, |_| Some(BlockState::AIR)),
                None
            );
        }
    }
}
