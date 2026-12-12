//! A direct, known free-water contact may cool an exact lava source.

use morecore_data::BlockState;
use morecore_types::BlockPos;

use super::concrete_contact::{CONTACT_FACES, free_source};

pub fn product(lava: BlockState, allow_flowing: bool) -> Option<&'static str> {
    if lava.block().name != "lava" {
        return None;
    }
    match lava.get("level")? {
        "0" => Some("obsidian"),
        // Horizontal flow levels only. Falling flow is left unchanged.
        "1" | "2" | "3" | "4" | "5" | "6" | "7" if allow_flowing => Some("cobblestone"),
        _ => None,
    }
}

pub fn contact(
    pos: BlockPos,
    lava: BlockState,
    loaded: impl Fn(BlockPos) -> Option<BlockState>,
    allow_flowing: bool,
) -> Option<BlockState> {
    let output = product(lava, allow_flowing)?;
    if !CONTACT_FACES.into_iter().any(|side| {
        let neighbor = pos.relative(side);
        neighbor.chunk() == pos.chunk() && loaded(neighbor).is_some_and(free_source)
    }) {
        return None;
    }
    BlockState::default_of(output)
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
                contact(p, lava, |q| (q == p.relative(side)).then_some(water), false),
                obsidian
            );
        }
        // Down is not a contact face and West is in a different chunk.
        for side in [Down, West] {
            assert_eq!(
                contact(p, lava, |q| (q == p.relative(side)).then_some(water), false),
                None
            );
        }
        assert_eq!(contact(p, lava_flow, |_| Some(water), false), None);
        assert_eq!(contact(p, lava, |_| Some(water_flow), false), None);
        assert_eq!(contact(p, lava, |_| Some(wet), false), None);
        assert_eq!(contact(p, lava, |_| None, false), None);
    }
    #[test]
    fn horizontal_flow_is_separate_and_keeps_source_and_falling_behavior() {
        let p = BlockPos::new(4, 4, 5);
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let lava_flow = BlockState::parse("lava[level=3]").unwrap();
        let lava_falling = BlockState::parse("lava[level=8]").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        let water_flow = BlockState::parse("water[level=3]").unwrap();
        assert_eq!(
            contact(p, lava, |_| Some(water), true),
            BlockState::default_of("obsidian")
        );
        assert_eq!(
            contact(p, lava_flow, |_| Some(water), true),
            BlockState::default_of("cobblestone")
        );
        assert_eq!(contact(p, lava_flow, |_| Some(water), false), None);
        assert_eq!(contact(p, lava_flow, |_| Some(water_flow), true), None);
        assert_eq!(contact(p, lava_falling, |_| Some(water), true), None);
    }
}
