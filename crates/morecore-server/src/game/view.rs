//! Which chunks a player has, and the order and pace of sending more.
//!
//! * 1.21.x: chunk batches. The client reports how many chunks per tick it can take; the server
//!   keeps a quota and a limit of unacknowledged batches (one until the first answer, then ten).
//! * 1.16.5: no feedback from the client; a fixed number per tick while the connection's outbound
//!   queue is small, so a slow client is never flooded.

use morecore_types::ChunkPos;
use rustc_hash::FxHashSet;

fn view_axis_square(delta: i32) -> i64 {
    let edge = i64::from((delta.abs() - 2).max(0));
    edge * edge
}

/// Whether `pos` is inside a view of `radius` chunks around `center`, like vanilla 1.20.2+: the
/// client renders the circle `(|dx|-1)² + (|dz|-1)² < r²`; the server also sends the ring of chunks
/// around it (offset 2 instead of 1), because the outermost rendered chunks need their neighbours.
pub fn in_view(center: ChunkPos, radius: i32, pos: ChunkPos) -> bool {
    view_axis_square(pos.x - center.x) + view_axis_square(pos.z - center.z)
        < i64::from(radius) * i64::from(radius)
}

/// Visit exactly the rounded view footprint. As |x| grows, the admitted
/// half-row never grows, so the boundary walk only shrinks O(radius) times.
fn visit_view_rows(center: ChunkPos, radius: i32, mut visit: impl FnMut(ChunkPos)) {
    if radius <= 0 {
        return;
    }
    let radius_square = i64::from(radius).pow(2);
    let mut z_edge = radius + 1;
    for x in 0..=radius + 1 {
        let budget = radius_square - view_axis_square(x);
        while view_axis_square(z_edge) >= budget {
            z_edge -= 1;
        }
        for z in -z_edge..=z_edge {
            visit(ChunkPos::new(center.x + x, center.z + z));
            if x != 0 {
                visit(ChunkPos::new(center.x - x, center.z + z));
            }
        }
    }
}

/// Unacknowledged batches allowed before the client answered the first one.
const INITIAL_MAX_UNACKED: u32 = 1;
const MAX_UNACKED: u32 = 10;
/// Chunks per tick before the client says how many it can take.
const INITIAL_CHUNKS_PER_TICK: f32 = 9.0;

pub struct ChunkView {
    pub center: ChunkPos,
    pub radius: i32,
    /// Chunks queued to the client (it has them or will receive them).
    pub sent: FxHashSet<ChunkPos>,
    /// Chunks to send, farthest first (`pop` gives the nearest).
    pending: Vec<ChunkPos>,
    desired_per_tick: f32,
    batch_quota: f32,
    unacked: u32,
    max_unacked: u32,
}

/// Changes to apply after moving the view.
pub struct ViewChange {
    pub forget: Vec<ChunkPos>,
}

impl ChunkView {
    pub fn new(center: ChunkPos, radius: i32) -> Self {
        let mut v = Self {
            center,
            radius,
            sent: FxHashSet::default(),
            pending: Vec::new(),
            desired_per_tick: INITIAL_CHUNKS_PER_TICK,
            batch_quota: 0.0,
            unacked: 0,
            max_unacked: INITIAL_MAX_UNACKED,
        };
        v.refill();
        v
    }

    fn refill(&mut self) {
        let (c, r) = (self.center, self.radius);
        self.pending.clear();
        visit_view_rows(c, r, |pos| {
            if !self.sent.contains(&pos) {
                self.pending.push(pos);
            }
        });
        // Nearest last; ties broken by position so the order is deterministic.
        self.pending.sort_unstable_by_key(|p| {
            let (dx, dz) = (i64::from(p.x - c.x), i64::from(p.z - c.z));
            (
                std::cmp::Reverse(dx * dx + dz * dz),
                std::cmp::Reverse((p.x, p.z)),
            )
        });
    }

    /// Moves the view; returns the chunks the client must forget.
    pub fn update(&mut self, center: ChunkPos, radius: i32) -> ViewChange {
        if center == self.center && radius == self.radius {
            return ViewChange { forget: Vec::new() };
        }
        self.center = center;
        self.radius = radius;
        let mut forget = Vec::new();
        self.sent.retain(|p| {
            let keep = in_view(center, radius, *p);
            if !keep {
                forget.push(*p);
            }
            keep
        });
        forget.sort_unstable();
        self.refill();
        ViewChange { forget }
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Outstanding chunk entries and sent batch acknowledgements, respectively.
    pub(super) fn queue_depth(&self) -> (usize, u32) {
        (self.pending.len(), self.unacked)
    }

    /// Read-ahead in exactly the order chunks will be sent, without committing any to the client.
    pub(super) fn next_pending(&self, n: usize) -> impl Iterator<Item = ChunkPos> + '_ {
        self.pending.iter().rev().take(n).copied()
    }

    /// Next chunks for a 1.21.x client, or nothing while the client is behind.
    pub(super) fn next_batch_into(&mut self, out: &mut Vec<ChunkPos>, owned: impl Fn(ChunkPos) -> bool) {
        out.clear();
        if self.unacked >= self.max_unacked || self.pending.is_empty() {
            return;
        }
        // Keep the fractional credit between ticks. Cap the burst at the next
        // whole chunk so a blocked view does not accumulate a backlog of credits.
        let cap = self.desired_per_tick.ceil();
        self.batch_quota = (self.batch_quota + self.desired_per_tick).min(cap);
        if self.batch_quota < 1.0 {
            return;
        }
        let n = (self.batch_quota as usize).min(self.pending.len());
        self.take_into(out, n, owned);
        if !out.is_empty() {
            self.unacked += 1;
            self.batch_quota -= out.len() as f32;
        }
    }

    #[cfg(test)]
    fn next_batch(&mut self, owned: impl Fn(ChunkPos) -> bool) -> Vec<ChunkPos> {
        let mut out = Vec::new();
        self.next_batch_into(&mut out, owned);
        out
    }

    /// The client acknowledged a batch and asks for `chunks_per_tick`.
    pub fn batch_received(&mut self, chunks_per_tick: f32) {
        let Some(unacked) = self.unacked.checked_sub(1) else {
            // Extra acknowledgements do not unlock batches or alter the quota.
            return;
        };
        self.unacked = unacked;
        self.desired_per_tick = if chunks_per_tick.is_nan() {
            0.01
        } else {
            chunks_per_tick.clamp(0.01, 64.0)
        };
        self.batch_quota = self.batch_quota.min(self.desired_per_tick);
        self.max_unacked = MAX_UNACKED;
    }

    /// Next chunks for a 1.16.5 client: at most `max`.
    pub(super) fn next_legacy_into(
        &mut self,
        out: &mut Vec<ChunkPos>,
        max: usize,
        owned: impl Fn(ChunkPos) -> bool,
    ) {
        out.clear();
        let n = max.min(self.pending.len());
        self.take_into(out, n, owned);
    }

    #[cfg(test)]
    fn next_legacy(&mut self, max: usize, owned: impl Fn(ChunkPos) -> bool) -> Vec<ChunkPos> {
        let mut out = Vec::new();
        self.next_legacy_into(&mut out, max, owned);
        out
    }

    fn take_into(&mut self, out: &mut Vec<ChunkPos>, n: usize, owned: impl Fn(ChunkPos) -> bool) {
        // Keep the unowned head pending and in its original order. Topology resolves before
        // the next tick; a batch never advertises chunks that we could not hand to the client.
        while out.len() < n && self.pending.last().copied().is_some_and(&owned) {
            let Some(pos) = self.pending.pop() else { break };
            if out.is_empty() {
                // A waiting view can hit the blocked head on every tick. Allocate only
                // after the first chunk is known to be sendable.
                out.reserve(n);
            }
            self.sent.insert(pos);
            out.push(pos);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_delivery_reuses_one_buffer_without_leaking_previous_player_entries() {
        let center = ChunkPos::new(-8, 9);
        let mut modern = ChunkView::new(center, 3);
        let mut legacy = ChunkView::new(center, 3);
        let expected = modern.next_pending(12).collect::<Vec<_>>();
        let mut out = Vec::new();
        modern.next_batch_into(&mut out, |_| true);
        assert_eq!(out.as_slice(), &expected[..9]);
        let capacity = out.capacity();
        let legacy_pending = legacy.pending.len();
        let reused = out.as_ptr();

        legacy.next_legacy_into(&mut out, 4, |_| false);
        assert!(out.is_empty());
        assert_eq!(legacy.queue_depth(), (legacy_pending, 0));
        legacy.next_legacy_into(&mut out, 4, |pos| pos != expected[2]);
        assert_eq!(out.as_slice(), &expected[..2]);
        assert_eq!(legacy.pending.last(), Some(&expected[2]));

        modern.next_batch_into(&mut out, |_| panic!("unacked batch must wait"));
        assert!(out.is_empty());
        legacy.next_legacy_into(&mut out, 3, |_| true);
        assert_eq!(out.as_slice(), &expected[2..5]);
        modern.batch_received(2.0);
        modern.next_batch_into(&mut out, |_| true);
        assert_eq!(out.as_slice(), &expected[9..11]);
        assert_eq!(out.capacity(), capacity);
        assert_eq!(out.as_ptr(), reused);
    }

    #[test]
    fn rounded_row_walk_keeps_refill_order_without_visiting_square_corners() {
        for center in [ChunkPos::new(0, 0), ChunkPos::new(-1008, 2057)] {
            for radius in 0..=32 {
                let mut view = ChunkView::new(center, radius);
                let mut visits = 0;
                visit_view_rows(center, radius, |p| {
                    visits += 1;
                    if (p.x + p.z).rem_euclid(5) == 1 {
                        assert!(view.sent.insert(p));
                    }
                });
                let mut expected = Vec::new();
                let mut old_probes = 0;
                let mut old_admitted = 0;
                for x in center.x - radius - 1..=center.x + radius + 1 {
                    for z in center.z - radius - 1..=center.z + radius + 1 {
                        old_probes += 1;
                        let p = ChunkPos::new(x, z);
                        if in_view(center, radius, p) {
                            old_admitted += 1;
                            if !view.sent.contains(&p) {
                                expected.push(p);
                            }
                        }
                    }
                }
                expected.sort_unstable_by_key(|p| {
                    let dx = i64::from(p.x - center.x);
                    let dz = i64::from(p.z - center.z);
                    (dx * dx + dz * dz, (p.x, p.z))
                });
                view.refill();
                assert!(view.next_pending(usize::MAX).eq(expected));
                assert_eq!(visits, old_admitted);
                if radius >= 4 {
                    assert!(visits < old_probes);
                }
            }
        }
    }

    #[test]
    fn view_shape() {
        let c = ChunkPos::new(0, 0);
        assert!(in_view(c, 2, ChunkPos::new(2, 2)));
        assert!(in_view(c, 2, ChunkPos::new(3, 0)));
        assert!(in_view(c, 2, ChunkPos::new(3, 3)));
        assert!(!in_view(c, 2, ChunkPos::new(4, 0)));
        assert!(!in_view(c, 2, ChunkPos::new(4, 3)));
        // A view of 10 chunks: 11 along the axes, the corners cut off.
        let n = (-12..=12).flat_map(|x| (-12..=12).map(move |z| (x, z)));
        let count = n.filter(|&(x, z)| in_view(c, 10, ChunkPos::new(x, z))).count();
        assert!(count > 21 * 21 && count < 23 * 23, "{count}");
        assert!(in_view(c, 10, ChunkPos::new(11, 0)));
        assert!(!in_view(c, 10, ChunkPos::new(12, 0)));
        assert!(!in_view(c, 10, ChunkPos::new(11, 11)));
        // Symmetric.
        for x in -5..=5 {
            for z in -5..=5 {
                assert_eq!(
                    in_view(c, 3, ChunkPos::new(x, z)),
                    in_view(c, 3, ChunkPos::new(-x, -z))
                );
            }
        }
    }

    #[test]
    fn refill_row_budget_preserves_exact_pending_order() {
        for center in [ChunkPos::new(0, 0), ChunkPos::new(-101, 57)] {
            for radius in 0..=32 {
                let mut view = ChunkView::new(center, radius);
                view.next_legacy(27, |_| true);
                view.refill();
                let mut expected = Vec::new();
                for x in center.x - radius - 1..=center.x + radius + 1 {
                    for z in center.z - radius - 1..=center.z + radius + 1 {
                        let p = ChunkPos::new(x, z);
                        let x_edge = i64::from(((x - center.x).abs() - 2).max(0));
                        let z_edge = i64::from(((z - center.z).abs() - 2).max(0));
                        if x_edge * x_edge + z_edge * z_edge < i64::from(radius).pow(2)
                            && !view.sent.contains(&p)
                        {
                            expected.push(p);
                        }
                    }
                }
                expected.sort_unstable_by_key(|p| {
                    let distance = i64::from(p.x - center.x).pow(2) + i64::from(p.z - center.z).pow(2);
                    (distance, p.x, p.z)
                });
                assert_eq!(view.next_pending(usize::MAX).collect::<Vec<_>>(), expected);
            }
        }
    }

    #[test]
    fn sends_nearest_first_and_forgets_on_move() {
        let mut v = ChunkView::new(ChunkPos::new(0, 0), 2);
        let all = v.next_legacy(1000, |_| true);
        assert_eq!(all[0], ChunkPos::new(0, 0));
        assert!(!v.has_pending());
        let change = v.update(ChunkPos::new(10, 0), 2);
        assert_eq!(change.forget.len(), all.len());
        assert!(v.has_pending());
        assert!(v.sent.is_empty());
    }

    #[test]
    fn move_retires_sent_chunks_in_sorted_order_and_keeps_overlap() {
        let mut v = ChunkView::new(ChunkPos::new(0, 0), 4);
        let sent = v.next_legacy(200, |_| true);
        let center = ChunkPos::new(3, -2);
        let mut expected = sent.clone();
        expected.retain(|&p| !in_view(center, 3, p));
        expected.sort_unstable();
        assert!(!expected.is_empty() && expected.len() < sent.len());

        assert_eq!(v.update(center, 3).forget, expected);
        for p in sent {
            assert_eq!(v.sent.contains(&p), in_view(center, 3, p));
        }
        let admitted = v.next_legacy(200, |_| true);
        assert!(admitted.iter().all(|&p| in_view(center, 3, p)));
        assert!(
            admitted
                .iter()
                .all(|p| v.sent.contains(p) && expected.binary_search(p).is_err())
        );
        assert!(v.update(center, 3).forget.is_empty());
    }

    #[test]
    fn unowned_chunks_stay_pending_without_spending_batch_quota() {
        let center = ChunkPos::new(-8, 7);
        let mut v = ChunkView::new(center, 3);
        assert!(v.next_batch(|_| false).is_empty());
        assert!(v.sent.is_empty());
        assert!(v.has_pending());
        assert_eq!(v.unacked, 0);
        let (initial, outstanding) = v.queue_depth();
        assert_eq!(outstanding, 0);
        let batch = v.next_batch(|pos| pos == center);
        assert_eq!(batch, [center]);
        assert_eq!(v.queue_depth(), (initial - 1, 1));
        assert_eq!(v.unacked, 1);
        assert_eq!(v.sent.len(), 1);
        v.batch_received(9.0);
        assert_eq!(v.queue_depth(), (initial - 1, 0));
        assert!(!v.next_batch(|_| true).is_empty());

        let mut legacy = ChunkView::new(center, 3);
        assert!(legacy.next_legacy(16, |_| false).is_empty());
        assert_eq!(legacy.next_legacy(1, |_| true), [center]);
    }

    #[test]
    fn waiting_view_does_not_allocate_or_recheck_the_head() {
        let center = ChunkPos::new(-8, 7);
        let mut view = ChunkView::new(center, 3);
        let calls = std::cell::RefCell::new(Vec::new());
        let next: Vec<_> = view.next_pending(3).collect();
        let blocked = view.next_legacy(3, |pos| {
            calls.borrow_mut().push(pos);
            false
        });
        assert_eq!(blocked.capacity(), 0);
        assert_eq!(*calls.borrow(), next[..1]);
        calls.borrow_mut().clear();
        let partially_owned = view.next_batch(|pos| {
            calls.borrow_mut().push(pos);
            pos == center
        });
        assert_eq!(partially_owned, [center]);
        assert_eq!(*calls.borrow(), next[..2]);
        assert_eq!(view.next_pending(1).next(), Some(next[1]));
        assert_eq!(view.next_legacy(0, |_| panic!("no quota")).capacity(), 0);
    }

    #[test]
    fn slow_ack_does_not_grant_extra_credit_and_unsolicited_ack_is_ignored() {
        let mut v = ChunkView::new(ChunkPos::new(0, 0), 8);
        v.batch_received(64.0);
        assert_eq!(v.next_batch(|_| true).len(), 9);
        assert!(v.next_batch(|_| true).is_empty());
        v.batch_received(0.25);
        for _ in 0..3 {
            assert!(v.next_batch(|_| true).is_empty());
            v.batch_received(64.0);
        }
        assert_eq!(v.next_batch(|_| true).len(), 1);
        v.batch_received(0.25);
        assert!(v.next_batch(|_| true).is_empty());
        assert_eq!(v.desired_per_tick, 0.25);
    }

    #[test]
    fn batching_follows_client_rate() {
        let mut v = ChunkView::new(ChunkPos::new(0, 0), 8);
        let first = v.next_batch(|_| true);
        assert_eq!(first.len(), 9);
        // Only one batch in flight before the first acknowledgement.
        assert!(v.next_batch(|_| true).is_empty());
        v.batch_received(2.5);
        assert_eq!(v.next_batch(|_| true).len(), 2);
        v.batch_received(2.5);
        assert_eq!(v.next_batch(|_| true).len(), 3);
        v.batch_received(f32::NAN);
        assert_eq!(v.desired_per_tick, 0.01);
    }
}
