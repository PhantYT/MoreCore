//! Known dry full coral blocks and floor fans share a bounded vanilla tick delay.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub const DELAY: std::ops::Range<u64> = 60..100;

pub fn dry_replacement(
    pos: BlockPos,
    coral: BlockState,
    full_blocks: bool,
    floor_fans: bool,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !coral.is_valid() {
        return None;
    }
    let dead = match coral.block().name {
        "tube_coral_block" if full_blocks => "dead_tube_coral_block",
        "brain_coral_block" if full_blocks => "dead_brain_coral_block",
        "bubble_coral_block" if full_blocks => "dead_bubble_coral_block",
        "fire_coral_block" if full_blocks => "dead_fire_coral_block",
        "horn_coral_block" if full_blocks => "dead_horn_coral_block",
        "tube_coral_fan" if floor_fans => "dead_tube_coral_fan",
        "brain_coral_fan" if floor_fans => "dead_brain_coral_fan",
        "bubble_coral_fan" if floor_fans => "dead_bubble_coral_fan",
        "fire_coral_fan" if floor_fans => "dead_fire_coral_fan",
        "horn_coral_fan" if floor_fans => "dead_horn_coral_fan",
        _ => return None,
    };
    let fan = dead.ends_with("_fan");
    if fan && coral.get("waterlogged") != Some("false") {
        return None;
    }
    for side in Direction::ALL {
        let p = pos.relative(side);
        if p.chunk() != pos.chunk() {
            return None;
        }
        let state = loaded(p).filter(|s| s.is_valid())?;
        if (fan && side == Direction::Down && state.block().name != "stone")
            || state.block().name == "water"
            || super::holds_water(state)
        {
            return None;
        }
    }
    let dead = BlockState::default_of(dead)?;
    if fan {
        dead.with("waterlogged", "false")
    } else {
        Some(dead)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dry_floor_fan_requires_its_option_exact_floor_and_no_contained_water() {
        let p = BlockPos::new(4, 10, 4);
        let wet = BlockState::parse("tube_coral_fan[waterlogged=true]").unwrap();
        let dry = wet.with("waterlogged", "false").unwrap();
        let dead = BlockState::parse("dead_tube_coral_fan[waterlogged=false]");
        let state = |sample| {
            if p.relative(Direction::Down) == sample {
                BlockState::default_of("stone")
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(dry_replacement(p, dry, false, true, state), dead);
        assert_eq!(dry_replacement(p, dry, true, false, state), None);
        assert_eq!(dry_replacement(p, wet, false, true, state), None);
        assert_eq!(
            dry_replacement(p, dry, false, true, |_| Some(BlockState::AIR)),
            None
        );
        assert_eq!(
            dry_replacement(
                p,
                BlockState::default_of("tube_coral_wall_fan").unwrap(),
                false,
                true,
                state
            ),
            None
        );
    }

    #[test]
    fn only_a_known_dry_same_chunk_neighborhood_kills_a_full_coral() {
        let p = BlockPos::new(4, 10, 4);
        for family in ["brain", "fire", "tube", "bubble", "horn"] {
            let coral = BlockState::default_of(&format!("{family}_coral_block")).unwrap();
            let dead = BlockState::default_of(&format!("dead_{family}_coral_block"));
            assert_eq!(
                dry_replacement(p, coral, true, false, |_| Some(BlockState::AIR)),
                dead
            );
            let below = p.relative(Direction::Down);
            for s in ["water[level=3]", "sea_pickle[pickles=2,waterlogged=true]"] {
                let wet = BlockState::parse(s);
                assert!(wet.is_some());
                assert_eq!(
                    dry_replacement(p, coral, true, false, |pos| if pos == below {
                        wet
                    } else {
                        Some(BlockState::AIR)
                    }),
                    None
                );
            }
            assert_eq!(dry_replacement(p, coral, true, false, |_| None), None);
            assert_eq!(
                dry_replacement(BlockPos::new(0, 10, 1), coral, true, false, |_| Some(
                    BlockState::AIR
                )),
                None
            );
        }
    }
}
