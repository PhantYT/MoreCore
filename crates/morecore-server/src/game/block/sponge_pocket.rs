//! A small sealed source-water pocket can be absorbed atomically on dry sponge placement.

use std::collections::VecDeque;

use morecore_data::BlockState;
use morecore_types::{BlockPos, Dimension, Direction};
use rustc_hash::FxHashSet;

use super::concrete_contact::free_source;

const MAX_SOURCES: usize = 8;
const MAX_DEPTH: u8 = 6;

/// Only the six faces of known, connected free still water are traversed.
/// In an open/oversized pocket or at unknown terrain, change nothing.
pub fn absorb(
    center: BlockPos,
    mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Vec<BlockPos>> {
    let mut visit = VecDeque::from([(center, 0)]);
    let mut seen = FxHashSet::from_iter([center]);
    let mut sources = Vec::new();
    while let Some((pos, depth)) = visit.pop_front() {
        for direction in Direction::ALL {
            let neighbor = pos.relative(direction);
            if neighbor.chunk() != center.chunk() {
                return None;
            }
            if !seen.insert(neighbor) {
                continue;
            }
            let state = loaded(neighbor).filter(|s| s.is_valid())?;
            if !free_source(state) {
                continue;
            }
            if sources.len() == MAX_SOURCES || depth == MAX_DEPTH {
                return None;
            }
            sources.push(neighbor);
            visit.push_back((neighbor, depth + 1));
        }
    }
    (!sources.is_empty()).then_some(sources)
}

/// A placed wet sponge dries immediately in this server's only
/// ultrawarm dimension. No fluid or placement cascade is implied.
pub fn dry_after_placement(state: BlockState, dimension: Dimension) -> Option<BlockState> {
    (dimension == Dimension::Nether && state.is_valid() && state.block().name == "wet_sponge")
        .then(|| BlockState::default_of("sponge"))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_source_pocket_rejects_flow_unknown_chunk_and_oversize() {
        let start = BlockPos::new(8, 40, 8);
        let east = start.relative(Direction::East);
        let east2 = east.relative(Direction::East);
        let beyond = east2.relative(Direction::East);
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let wet = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        assert_eq!(
            absorb(start, |p| Some(if p == east || p == east2 { water } else { wet })),
            Some(vec![east, east2])
        );
        assert_eq!(
            absorb(start, |p| Some(if p == east || p == beyond {
                water
            } else {
                flowing
            })),
            Some(vec![east])
        );
        assert_eq!(
            absorb(start, |p| if p == east2 {
                None
            } else if p == east {
                Some(water)
            } else {
                Some(wet)
            }),
            None
        );
        assert!(absorb(BlockPos::new(15, 40, 8), |_| Some(water)).is_none());
        assert_eq!(absorb(start, |_| Some(water)), None);
        assert_eq!(absorb(start, |_| Some(BlockState::AIR)), None);
    }
    #[test]
    fn wet_sponge_only_dries_on_nether_placement() {
        let wet = BlockState::default_of("wet_sponge").unwrap();
        let dry = BlockState::default_of("sponge");
        assert_eq!(dry_after_placement(wet, Dimension::Nether), dry);
        assert_eq!(dry_after_placement(wet, Dimension::Overworld), None);
        assert_eq!(dry_after_placement(wet, Dimension::End), None);
        assert_eq!(dry_after_placement(dry.unwrap(), Dimension::Nether), None);
        assert_eq!(dry_after_placement(BlockState(u16::MAX), Dimension::Nether), None);
    }
}
