//! Shape check for an End frame ring. Reads and changes are kept separate so the caller can
//! validate every block before inserting the last eye and publishing the portal.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

const SIDES: [Direction; 4] = [
    Direction::North,
    Direction::South,
    Direction::West,
    Direction::East,
];

fn offset(pos: BlockPos, x: i32, z: i32) -> Option<BlockPos> {
    Some(BlockPos::new(pos.x.checked_add(x)?, pos.y, pos.z.checked_add(z)?))
}

/// Offset normal to a side and parallel to it, both on the same Y plane.
fn at_side(pos: BlockPos, side: Direction, normal: i32, tangent: i32) -> Option<BlockPos> {
    let [x, _, z] = side.normal();
    offset(pos, x * normal + z * tangent, z * normal + x * tangent)
}

enum Ring {
    Complete,
    Incomplete,
    Unavailable,
}

fn ring_status(
    center: BlockPos,
    clicked: BlockPos,
    filled: BlockState,
    read: &mut impl FnMut(BlockPos) -> Option<BlockState>,
) -> Ring {
    let mut unavailable = false;
    for side in SIDES {
        for tangent in -1..=1 {
            let frame = at_side(center, side, 2, tangent);
            match frame.and_then(|pos| if pos == clicked { Some(filled) } else { read(pos) }) {
                Some(s)
                    if s.block().name == "end_portal_frame"
                        && s.get("facing") == Some(side.opposite().name())
                        && s.get("eye") == Some("true") => {}
                Some(_) => return Ring::Incomplete,
                None => unavailable = true,
            }
        }
    }
    if unavailable {
        Ring::Unavailable
    } else {
        Ring::Complete
    }
}

/// The normal insertion is one change even when no valid ring exists. If it completes a ring,
/// require every interior cell to be readable and writable before returning any changes.
pub(in super::super) fn insert_eye(
    clicked: BlockPos,
    state: BlockState,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
    mut may_change: impl FnMut(BlockPos) -> bool,
) -> Option<Vec<(BlockPos, BlockState)>> {
    if state.block().name != "end_portal_frame" || state.get("eye") != Some("false") || !may_change(clicked) {
        return None;
    }
    let facing = SIDES
        .into_iter()
        .find(|f| state.get("facing") == Some(f.name()))?;
    let filled = state.with("eye", "true")?;
    let mut changes = vec![(clicked, filled)];
    let mut unavailable = false;
    for tangent in -1..=1 {
        let Some(center) = at_side(clicked, facing, 2, tangent) else {
            continue;
        };
        match ring_status(center, clicked, filled, &mut read) {
            Ring::Complete => {}
            Ring::Incomplete => continue,
            Ring::Unavailable => {
                unavailable = true;
                continue;
            }
        }
        let portal = BlockState::parse("end_portal").expect("canonical End portal state");
        for z in -1..=1 {
            for x in -1..=1 {
                let pos = offset(center, x, z)?;
                if !may_change(pos) || read(pos).is_none() {
                    return None;
                }
                changes.push((pos, portal));
            }
        }
        return Some(changes);
    }
    // A plausible ring over an unavailable seam must remain retryable after loading the chunk.
    (!unavailable).then_some(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustc_hash::FxHashMap;

    fn frame(facing: Direction, eye: bool) -> BlockState {
        BlockState::parse(&format!("end_portal_frame[eye={eye},facing={}]", facing.name())).unwrap()
    }

    fn ring(center: BlockPos) -> FxHashMap<BlockPos, BlockState> {
        SIDES
            .into_iter()
            .flat_map(|side| {
                (-1..=1).map(move |t| (at_side(center, side, 2, t).unwrap(), frame(side.opposite(), true)))
            })
            .collect()
    }

    #[test]
    fn placed_frames_face_the_player_and_start_empty() {
        use super::super::{ItemBlock, PlaceContext, place};
        let clicked = BlockPos::new(0, 0, 0);
        let mut world = FxHashMap::from_iter([(clicked, BlockState::parse("stone").unwrap())]);
        let frame_block = frame(Direction::North, false).block_id();
        for (yaw, inward) in [
            (0., Direction::North),
            (90., Direction::East),
            (180., Direction::South),
            (270., Direction::West),
        ] {
            let placement = place(
                &mut world,
                ItemBlock::Block(frame_block),
                &PlaceContext {
                    clicked,
                    face: Direction::Up,
                    cursor: [0.5, 1., 0.5],
                    yaw,
                    pitch: 0.,
                    sneaking: false,
                    min_y: 0,
                    max_y: 255,
                },
            )
            .unwrap();
            assert_eq!(
                placement.parts,
                [(clicked.relative(Direction::Up), frame(inward, false))]
            );
        }
    }

    #[test]
    fn every_one_of_twelve_inward_frames_can_be_the_last_eye() {
        let center = BlockPos::new(-16, 80, 15);
        let ring = ring(center);
        assert_eq!(ring.len(), 12);
        let portal = BlockState::parse("end_portal").unwrap();
        for (&clicked, &state) in &ring {
            let changes = insert_eye(
                clicked,
                state.with("eye", "false").unwrap(),
                |p| Some(ring.get(&p).copied().unwrap_or(BlockState::AIR)),
                |_| true,
            )
            .unwrap();
            assert_eq!(changes.len(), 10);
            assert_eq!(changes[0], (clicked, state));
            for x in -1..=1 {
                for z in -1..=1 {
                    assert!(changes.contains(&(offset(center, x, z).unwrap(), portal)));
                }
            }
        }
    }

    #[test]
    fn wrong_facings_missing_frames_and_protection_do_not_create_partial_portals() {
        let center = BlockPos::new(0, 4, 0);
        let clicked = at_side(center, Direction::North, 2, -1).unwrap();
        let state = frame(Direction::South, false);
        let ring = ring(center);
        let read = |p| Some(ring.get(&p).copied().unwrap_or(BlockState::AIR));
        assert!(insert_eye(clicked, state, read, |p| p != center).is_none());
        assert!(insert_eye(clicked, state, read, |p| p != clicked).is_none());
        assert!(
            insert_eye(
                clicked,
                state,
                |p| if p == center { None } else { read(p) },
                |_| true
            )
            .is_none()
        );
        assert!(insert_eye(clicked, frame(Direction::South, true), read, |_| true).is_none());
        let unknown_frame = at_side(center, Direction::South, 2, 0).unwrap();
        assert!(
            insert_eye(
                clicked,
                state,
                |p| if p == unknown_frame { None } else { read(p) },
                |_| true
            )
            .is_none()
        );
        // Every other frame is required and must face inward.
        for (&member, &block) in ring.iter().filter(|(pos, _)| **pos != clicked) {
            for wrong in [
                Some(BlockState::AIR),
                Some(block.with("eye", "false").unwrap()),
                block.with(
                    "facing",
                    SIDES
                        .into_iter()
                        .find(|&side| Some(side.name()) != block.get("facing"))
                        .unwrap()
                        .name(),
                ),
            ] {
                let changes = insert_eye(
                    clicked,
                    state,
                    |p| {
                        if p == member { wrong } else { read(p) }
                    },
                    |_| true,
                )
                .unwrap();
                assert_eq!(changes, [(clicked, frame(Direction::South, true))]);
            }
        }
        assert_eq!(
            insert_eye(clicked, frame(Direction::North, false), read, |_| true)
                .unwrap()
                .len(),
            1
        );
    }
}
