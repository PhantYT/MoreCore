//! A direct, known free-water contact may cool an exact lava source.

use morecore_data::BlockState;
use morecore_types::BlockPos;

use super::concrete_contact::{CONTACT_FACES, free_source};

pub fn lava_source(state: BlockState) -> bool {
    state.block().name == "lava" && state.get("level") == Some("0")
}

pub fn contact(
    pos: BlockPos,
    lava: BlockState,
    loaded: impl Fn(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    if !lava_source(lava)
        || !CONTACT_FACES.into_iter().any(|side| {
            let neighbor = pos.relative(side);
            neighbor.chunk() == pos.chunk() && loaded(neighbor).is_some_and(free_source)
        })
    {
        return None;
    }
    BlockState::default_of("obsidian")
}

#[cfg(test)]
mod tests {
    use morecore_types::Direction::{Down, East, Up, West};

    use super::*;

    #[test]
    fn exact_sources_only_with_known_side_or_above_water() {
        let p = BlockPos::new(0, 4, 5);
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let lava_flow = BlockState::parse("lava[level=3]").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        let water_flow = BlockState::parse("water[level=3]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        let obsidian = BlockState::default_of("obsidian");
        for side in [Up, East] {
            assert_eq!(
                contact(p, lava, |q| (q == p.relative(side)).then_some(water)),
                obsidian
            );
        }
        // Down is not a contact face and West is in a different chunk.
        for side in [Down, West] {
            assert_eq!(
                contact(p, lava, |q| (q == p.relative(side)).then_some(water)),
                None
            );
        }
        assert_eq!(contact(p, lava_flow, |_| Some(water)), None);
        assert_eq!(contact(p, lava, |_| Some(water_flow)), None);
        assert_eq!(contact(p, lava, |_| Some(wet)), None);
        assert_eq!(contact(p, lava, |_| None), None);
    }
}
