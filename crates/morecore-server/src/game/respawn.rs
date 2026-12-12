//! Narrow respawn fallback without terrain generation or spawn changes.

use morecore_types::BlockPos;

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
