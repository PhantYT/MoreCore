//! Same-chunk contact with a known, free source; no fluid ticks or flow.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

pub const CONTACT_FACES: [Direction; 5] = [
    Direction::Up,
    Direction::North,
    Direction::South,
    Direction::East,
    Direction::West,
];

pub fn free_source(state: BlockState) -> bool {
    state.block().name == "water" && state.get("level") == Some("0")
}

pub fn harden(
    pos: BlockPos,
    powder: BlockState,
    replaced: Option<BlockState>,
    loaded: impl Fn(BlockPos) -> Option<BlockState>,
) -> Option<BlockState> {
    let name = powder.block().name.strip_suffix("_powder")?;
    if !name.ends_with("_concrete") {
        return None;
    }
    (replaced.is_some_and(free_source)
        || CONTACT_FACES.into_iter().any(|side| {
            let neighbor = pos.relative(side);
            neighbor.chunk() == pos.chunk() && loaded(neighbor).is_some_and(free_source)
        }))
    .then(|| BlockState::default_of(name))
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concrete_contact_requires_exact_free_source_and_keeps_color() {
        let p = BlockPos::new(0, 4, 5);
        let red = BlockState::default_of("red_concrete_powder").unwrap();
        let solid = BlockState::default_of("red_concrete");
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        assert_eq!(harden(p, red, Some(water), |_| None), solid);
        assert_eq!(
            harden(p, red, None, |q| (q == p.relative(Direction::Up))
                .then_some(water)),
            solid
        );
        assert_eq!(
            harden(p, red, None, |q| (q == p.relative(Direction::Down))
                .then_some(water)),
            None
        );
        assert_eq!(
            harden(p, red, None, |q| (q == p.relative(Direction::West))
                .then_some(water)),
            None
        );
        assert_eq!(harden(p, red, Some(flowing), |_| Some(wet)), None);
        assert_eq!(harden(p, red, Some(wet), |_| Some(flowing)), None);
        assert_eq!(harden(p, red, None, |_| None), None);
    }
}
