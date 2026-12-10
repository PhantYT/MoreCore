//! Bounded, deterministic level-wire signal propagation. World lookup stays in the caller.

pub(super) const MAX_NODES: usize = 128;
const MAX_POWER: u8 = 15;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct WireNode {
    pub neighbours: [Option<usize>; 4],
    pub direct: bool,
}

fn validate(nodes: &[WireNode]) -> Option<()> {
    if nodes.len() > MAX_NODES {
        return None;
    }
    for (i, node) in nodes.iter().enumerate() {
        for (port, &target) in node.neighbours.iter().enumerate() {
            if let Some(j) = target {
                if i == j
                    || node.neighbours[..port].contains(&target)
                    || !nodes.get(j)?.neighbours.contains(&Some(i))
                {
                    return None;
                }
            }
        }
    }

    Some(())
}

/// Signal is 15 at each directly powered wire, then falls by one per edge. An unreached
/// wire is zero. Validate first; edges are undirected and may not repeat or point to self.
///
/// All seeds start at distance zero in a FIFO, so each first visit is via a shortest
/// path and already has the maximum signal. Each positive node is enqueued once;
/// zero-power nodes need not propagate. Time O(nodes + edges), queue capped at 128.
pub(super) fn solve(nodes: &[WireNode]) -> Option<Vec<u8>> {
    validate(nodes)?;
    let mut power = vec![0; nodes.len()];
    let mut queue = [0; MAX_NODES];
    let mut head = 0;
    let mut tail = 0;
    for (i, node) in nodes.iter().enumerate() {
        if node.direct {
            power[i] = MAX_POWER;
            queue[tail] = i;
            tail += 1;
        }
    }
    while head < tail {
        let i = queue[head];
        head += 1;
        let next = power[i] - 1; // Only positive entries are enqueued.
        if next == 0 {
            continue;
        }
        for j in nodes[i].neighbours.into_iter().flatten() {
            if power[j] == 0 {
                power[j] = next;
                queue[tail] = j;
                tail += 1;
            }
        }
    }
    Some(power)
}

/// Add exact per-node direct strengths without changing binary sources (15).
/// The caller supplies one validated 0..15 level per node, zero for no source.
/// The descending pass visits stronger paths first: a level k can only create
/// k-1, so a settled node cannot later gain strength from another lower bucket.
/// At most 14×128 level checks and at most one edge scan per positive node.
pub(super) fn solve_with_direct_levels(nodes: &[WireNode], levels: &[u8]) -> Option<Vec<u8>> {
    if levels.len() != nodes.len() || nodes.len() > MAX_NODES {
        return None;
    }
    match levels.iter().copied().max().unwrap_or(0) {
        0 => return solve(nodes),
        level if level > MAX_POWER => return None,
        _ => {}
    }
    validate(nodes)?;
    let mut power: Vec<_> = nodes
        .iter()
        .zip(levels)
        .map(|(node, &level)| if node.direct { MAX_POWER } else { level })
        .collect();
    for level in (2..=MAX_POWER).rev() {
        for (i, node) in nodes.iter().enumerate() {
            if power[i] == level {
                for j in node.neighbours.into_iter().flatten() {
                    power[j] = power[j].max(level - 1);
                }
            }
        }
    }
    Some(power)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(n: usize, edges: &[(usize, usize)], direct: &[usize]) -> Vec<WireNode> {
        let mut nodes = vec![WireNode::default(); n];
        for &(a, b) in edges {
            for (from, to) in [(a, b), (b, a)] {
                *nodes[from].neighbours.iter_mut().find(|p| p.is_none()).unwrap() = Some(to);
            }
        }
        for &seed in direct {
            nodes[seed].direct = true;
        }
        nodes
    }

    #[test]
    fn line_attenuates_to_zero_and_does_not_wrap() {
        let edges: Vec<_> = (0..20).map(|from| (from, from + 1)).collect();
        let nodes = graph(21, &edges, &[0]);
        assert_eq!(
            solve(&nodes).unwrap(),
            [
                15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0, 0, 0, 0, 0, 0
            ]
        );
    }

    #[test]
    fn nearest_source_wins_across_branches_cycles_and_disconnected_nodes() {
        let edges = [(0, 1), (1, 2), (2, 3), (3, 0), (1, 4), (4, 5), (4, 6), (7, 8)];
        let nodes = graph(9, &edges, &[0, 5]);
        assert_eq!(solve(&nodes).unwrap(), [15, 14, 13, 14, 14, 15, 13, 0, 0]);
        assert_eq!(solve(&graph(9, &edges, &[])).unwrap(), [0; 9]);

        let mut reverse_ports = nodes;
        for node in &mut reverse_ports {
            node.neighbours.reverse();
        }
        assert_eq!(solve(&reverse_ports).unwrap(), [15, 14, 13, 14, 14, 15, 13, 0, 0]);
    }

    #[test]
    fn validates_reciprocity_bounds_uniqueness_and_self_edges_even_when_unpowered() {
        let valid = graph(2, &[(0, 1)], &[]);
        for malformed in [Some(0), Some(1), Some(2), Some(usize::MAX)] {
            let mut nodes = valid.clone();
            nodes[0].neighbours[1] = malformed;
            assert_eq!(solve(&nodes), None);
        }
        let mut one_sided = valid;
        one_sided[1].neighbours = [None; 4];
        assert_eq!(solve(&one_sided), None);
    }

    #[test]
    fn exactly_the_cap_allows_all_seeds_or_full_spread_without_queue_overflow() {
        assert_eq!(solve(&[]), Some(Vec::new()));
        let mut direct = vec![
            WireNode {
                direct: true,
                ..WireNode::default()
            };
            MAX_NODES
        ];
        assert_eq!(solve(&direct).unwrap(), [15; MAX_NODES]);
        for i in (0..MAX_NODES).step_by(2) {
            direct[i].neighbours[0] = Some(i + 1);
            direct[i + 1].neighbours[0] = Some(i);
            direct[i + 1].direct = false;
        }
        let power = solve(&direct).unwrap();
        assert!(power.chunks_exact(2).all(|pair| pair == [15, 14]));
        direct.push(WireNode::default());
        assert_eq!(solve(&direct), None);
    }

    #[test]
    fn exact_analog_levels_attenuate_and_stronger_distant_source_upgrades_weak_seed() {
        let edges = [(0, 1), (1, 2), (2, 3), (3, 0), (3, 4), (5, 6)];
        let nodes = graph(7, &edges, &[5]);
        for level in 0u8..=15 {
            let from_one = level.saturating_sub(1);
            let from_two = level.saturating_sub(2);
            assert_eq!(
                solve_with_direct_levels(&nodes, &[level, 0, 0, 0, 0, 0, 3]).unwrap(),
                [level, from_one, from_two, from_one, from_two, 15, 14]
            );
            assert_eq!(
                solve_with_direct_levels(&nodes, &[level, 0, 1, 0, 0, 0, 0]).unwrap(),
                [level, from_one, from_two.max(1), from_one, from_two, 15, 14]
            );
        }
        let line = graph(4, &[(0, 1), (1, 2), (2, 3)], &[]);
        assert_eq!(
            solve_with_direct_levels(&line, &[2, 0, 0, 11]).unwrap(),
            [8, 9, 10, 11]
        );
        assert_eq!(
            solve_with_direct_levels(&line, &[13, 0, 0, 12]).unwrap(),
            [13, 12, 11, 12]
        );
    }

    #[test]
    fn analog_validation_is_strict_and_zero_levels_match_fast_binary_path() {
        let nodes = graph(3, &[(0, 1), (1, 2)], &[2]);
        assert_eq!(solve_with_direct_levels(&nodes, &[0; 3]), solve(&nodes));
        assert_eq!(solve_with_direct_levels(&nodes, &[0, 0, 16]), None);
        assert_eq!(solve_with_direct_levels(&nodes, &[0; 2]), None);
        assert_eq!(solve_with_direct_levels(&nodes, &[0; 4]), None);
        assert_eq!(solve_with_direct_levels(&[], &[]), Some(Vec::new()));
        let mut malformed = nodes;
        malformed[0].neighbours[0] = Some(2);
        assert_eq!(solve_with_direct_levels(&malformed, &[0; 3]), None);
        let oversized = vec![WireNode::default(); MAX_NODES + 1];
        assert_eq!(solve_with_direct_levels(&oversized, &[0; MAX_NODES + 1]), None);
    }
}
