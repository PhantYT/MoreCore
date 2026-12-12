//! Narrow respawn fallback without terrain generation or spawn changes.

use morecore_types::BlockPos;

/// A loaded blocker in the body, or loaded air in the support cell, proves
/// that the configured landing needs a fallback. Unknown is not air.
pub(super) fn known_bad_landing(pos: BlockPos, mut air: impl FnMut(BlockPos) -> Option<bool>) -> bool {
    let [Some(feet), Some(head)] = [pos, pos.offset(0, 1, 0)].map(&mut air) else {
        return false;
    };
    !feet || !head || air(pos.offset(0, -1, 0)) == Some(true)
}

/// At most eight same-height candidates, cardinals before diagonals. The
/// caller accepts only an already-loaded, independently validated landing.
pub(super) fn adjacent_landing(center: BlockPos, mut safe: impl FnMut(BlockPos) -> bool) -> Option<BlockPos> {
    [
        (-1, 0),
        (1, 0),
        (0, -1),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ]
    .into_iter()
    .map(|(x, z)| center.offset(x, 0, z))
    .find(|&pos| safe(pos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loaded_missing_floor_requests_fallback_but_unknown_is_not_air() {
        let pos = BlockPos::new(-16, 5, 2);
        let sample = |support, feet, head| {
            known_bad_landing(pos, |at| match at.y - pos.y {
                -1 => support,
                0 => feet,
                1 => head,
                _ => panic!("read outside the three-cell landing"),
            })
        };
        assert!(!sample(Some(false), Some(true), Some(true)));
        assert!(sample(Some(true), Some(true), Some(true)));
        assert!(!sample(None, Some(true), Some(true)));
        assert!(sample(None, Some(false), Some(true)));
        assert!(sample(Some(false), Some(true), Some(false)));
        assert!(!sample(Some(true), Some(true), None));
    }

    #[test]
    fn fallback_tests_only_eight_same_height_neighbors_and_stops_at_first_proven_landing() {
        let center = BlockPos::new(-16, 5, 2);
        let east = center.offset(1, 0, 0);
        let mut probes = Vec::new();
        assert_eq!(
            adjacent_landing(center, |pos| {
                probes.push(pos);
                pos == east
            }),
            Some(east)
        );
        assert_eq!(probes, [center.offset(-1, 0, 0), east]);
        probes.clear();
        assert_eq!(
            adjacent_landing(center, |pos| {
                probes.push(pos);
                false
            }),
            None
        );
        assert_eq!(probes.len(), 8);
        assert!(probes.iter().all(|pos| pos.y == center.y && *pos != center));
    }
}
