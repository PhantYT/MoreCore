//! Narrow respawn fallback without terrain generation or spawn changes.

use morecore_types::BlockPos;

/// A loaded blocker in the body, or a separately recognized bad floor,
/// proves that the configured landing needs a fallback. Unknown is not air.
pub(super) fn known_bad_landing(
    pos: BlockPos,
    mut body_clear: impl FnMut(BlockPos) -> Option<bool>,
    bad_floor: impl FnOnce(BlockPos) -> Option<bool>,
) -> bool {
    let [Some(feet), Some(head)] = [pos, pos.offset(0, 1, 0)].map(&mut body_clear) else {
        return false;
    };
    !feet || !head || bad_floor(pos.offset(0, -1, 0)) == Some(true)
}

/// Exact changed support that cannot be trusted at the public spawn. Other
/// unsupported materials remain unknown to the fallback rather than silently moved.
pub(super) fn known_bad_floor(is_air: bool, name: &str) -> bool {
    is_air || matches!(name, "magma_block" | "water" | "lava")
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
            known_bad_landing(
                pos,
                |at| match at.y - pos.y {
                    0 => feet,
                    1 => head,
                    _ => panic!("read outside the two body cells"),
                },
                |at| {
                    assert_eq!(at, pos.offset(0, -1, 0));
                    support
                },
            )
        };
        assert!(!sample(Some(false), Some(true), Some(true)));
        assert!(sample(Some(true), Some(true), Some(true)));
        assert!(!sample(None, Some(true), Some(true)));
        assert!(sample(None, Some(false), Some(true)));
        assert!(sample(Some(false), Some(true), Some(false)));
        assert!(!sample(Some(true), Some(true), None));
    }

    #[test]
    fn loaded_magma_floor_is_bad_even_with_clear_feet_and_head() {
        let pos = BlockPos::new(0, 4, 0);
        let sample = |name| known_bad_landing(pos, |_| Some(true), |_| Some(known_bad_floor(false, name)));
        assert!(sample("magma_block"));
        assert!(!sample("stone"));
        assert!(!sample("furnace"));
        assert!(!known_bad_landing(pos, |_| None, |_| Some(true)));
    }

    #[test]
    fn loaded_water_or_lava_below_clear_spawn_requests_safe_neighbor() {
        let spawn = BlockPos::new(1, 4, 1);
        let west = spawn.offset(-1, 0, 0);
        let east = spawn.offset(1, 0, 0);
        for liquid in ["water", "lava"] {
            let bad = known_bad_landing(
                spawn,
                |_| Some(true),
                |support| {
                    assert_eq!(support, spawn.offset(0, -1, 0));
                    Some(known_bad_floor(false, liquid))
                },
            );
            assert!(bad, "free {liquid} cannot support a respawning player");
            let mut scanned = Vec::new();
            assert_eq!(
                adjacent_landing(spawn, |candidate| {
                    scanned.push(candidate);
                    candidate == east
                }),
                Some(east)
            );
            assert_eq!(scanned, vec![west, east]);
            assert!(!known_bad_landing(spawn, |_| Some(true), |_| None));
        }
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
