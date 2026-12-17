//! Per-region button, lamp, repeater, torch and pressure plate timers. This queue owns deadlines only; the region owns section
//! references and verifies the expected current state before applying a release.

use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::BlockPos;
use rustc_hash::FxHashMap;

const ADMISSION_CAP: usize = 128;
const LAMP_OFF_TICKS: u64 = 4;
const TORCH_TICKS: u64 = 2;
const PLATE_TICKS: u64 = 20;
pub(super) const WEIGHTED_PLATE_TICKS: u64 = 10;
type OrderKey = (u64, i32, i32, i32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReleaseKind {
    Button,
    Lamp,
    Repeater,
    Torch,
    Plate,
    WeightedPlate,
    Composter,
    DirtPathCover,
    SoulBubble,
    CoralDry,
    ScaffoldGrounded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ButtonRelease {
    pub kind: ReleaseKind,
    pub pos: BlockPos,
    pub expected: BlockState,
    pub released: BlockState,
    pub due: u64,
}

impl ButtonRelease {
    fn key(self) -> OrderKey {
        (self.due, self.pos.x, self.pos.y, self.pos.z)
    }
}

#[derive(Default)]
pub(super) struct ButtonQueue {
    ordered: BTreeMap<OrderKey, ButtonRelease>,
    by_position: FxHashMap<BlockPos, OrderKey>,
}

impl ButtonQueue {
    pub(super) fn can_schedule(&self, pos: BlockPos) -> bool {
        self.ordered.len() < ADMISSION_CAP && !self.by_position.contains_key(&pos)
    }

    /// Rejects repeats (including a different proposed deadline at the same position).
    pub(super) fn schedule(&mut self, entry: ButtonRelease) -> bool {
        if !self.can_schedule(entry.pos) {
            return false;
        }
        self.insert(entry);
        true
    }

    /// Schedule the delayed switch-off of a currently lit lamp. The caller owns
    /// exact-state validation and cancels this event when power returns.
    pub(super) fn schedule_lamp_off(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        released: BlockState,
        now: u64,
    ) -> bool {
        let Some(due) = now.checked_add(LAMP_OFF_TICKS) else {
            return false;
        };
        self.schedule(ButtonRelease {
            kind: ReleaseKind::Lamp,
            pos,
            expected,
            released,
            due,
        })
    }

    /// Repeater settings 1–4 correspond to 2/4/6/8 game ticks.
    /// The caller checks live directional input again when the event becomes due.
    pub(super) fn schedule_repeater(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        replacement: BlockState,
        now: u64,
        delay: u64,
    ) -> bool {
        if !matches!(delay, 2 | 4 | 6 | 8) {
            return false;
        }
        let Some(due) = now.checked_add(delay) else {
            return false;
        };
        self.schedule(ButtonRelease {
            kind: ReleaseKind::Repeater,
            pos,
            expected,
            released: replacement,
            due,
        })
    }

    /// Queue the exact delayed inversion for a torch. The runtime validates input
    /// and the expected state again at execution; duplicate timers are not extended.
    pub(super) fn schedule_torch(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        replacement: BlockState,
        now: u64,
    ) -> bool {
        let Some(due) = now.checked_add(TORCH_TICKS) else {
            return false;
        };
        self.schedule(ButtonRelease {
            kind: ReleaseKind::Torch,
            pos,
            expected,
            released: replacement,
            due,
        })
    }

    /// Queue the next occupant check of a pressed plate. At the deadline the
    /// runtime can release it or keep it pressed and schedule a new check.
    pub(super) fn schedule_plate_release(
        &mut self,
        pos: BlockPos,
        expected: BlockState,
        replacement: BlockState,
        now: u64,
    ) -> bool {
        let Some(due) = now.checked_add(PLATE_TICKS) else {
            return false;
        };
        self.schedule(ButtonRelease {
            kind: ReleaseKind::Plate,
            pos,
            expected,
            released: replacement,
            due,
        })
    }

    /// Reinstall an already-admitted weighted plate after taking its due
    /// record. A region merge can exceed the new-admission limit, but must
    /// not strand this ongoing source.
    pub(super) fn requeue_weighted_plate(&mut self, entry: ButtonRelease) -> bool {
        if entry.kind != ReleaseKind::WeightedPlate || self.by_position.contains_key(&entry.pos) {
            return false;
        }
        self.insert(entry);
        true
    }

    /// Check existing work without moving its deadline or removing it.
    pub(super) fn peek(&self, pos: BlockPos) -> Option<ButtonRelease> {
        self.ordered.get(self.by_position.get(&pos)?).copied()
    }

    /// Rebind one repeater timer in-place after a legitimate delay-only edit.
    /// No slot/ref is released; this also works when a merge filled the queue.
    pub(super) fn rebind_repeater_delay(&mut self, pos: BlockPos, old: BlockState, new: BlockState) -> bool {
        let Some(key) = self.by_position.get(&pos) else {
            return false;
        };
        let Some(entry) = self.ordered.get_mut(key) else {
            return false;
        };
        if entry.kind != ReleaseKind::Repeater || entry.expected != old {
            return false;
        }
        let Some(released) = super::block::repeater_state::rebind_delay(old, entry.released, new) else {
            return false;
        };
        entry.expected = new;
        entry.released = released;
        true
    }

    fn insert(&mut self, entry: ButtonRelease) {
        let key = entry.key();
        self.by_position.insert(entry.pos, key);
        self.ordered.insert(key, entry);
    }

    pub(super) fn cancel(&mut self, pos: BlockPos) -> bool {
        let Some(key) = self.by_position.remove(&pos) else {
            return false;
        };
        self.ordered.remove(&key);
        true
    }

    /// Due time then x/y/z order, independent of insertion, merge and split order.
    /// No allocation and just a tree minimum lookup if no timer is due.
    pub(super) fn take_due(&mut self, now: u64) -> Vec<ButtonRelease> {
        self.take_due_matching(now, None::<fn(&ButtonRelease) -> bool>)
    }

    /// Take only eligible due entries, ordered as usual. Skipped entries
    /// retain their original deadline, ownership and coordinate reservation.
    pub(super) fn take_due_matching(
        &mut self,
        now: u64,
        filter: Option<impl FnMut(&ButtonRelease) -> bool>,
    ) -> Vec<ButtonRelease> {
        if let Some(mut eligible) = filter {
            if self.ordered.first_key_value().is_none_or(|(key, _)| key.0 > now) {
                return Vec::new();
            }
            let due: Vec<_> = self
                .ordered
                .range(..=(now, i32::MAX, i32::MAX, i32::MAX))
                .map(|(_, entry)| entry)
                .filter(|entry| eligible(entry))
                .copied()
                .collect();
            for entry in &due {
                // This copy came from the ordered tree; its full key is already
                // known, so avoid recovering it through the position index.
                self.ordered.remove(&entry.key());
                self.by_position.remove(&entry.pos);
            }
            return due;
        }
        let mut due = Vec::new();
        while self
            .ordered
            .first_key_value()
            .is_some_and(|(key, _)| key.0 <= now)
        {
            let Some((_, entry)) = self.ordered.pop_first() else {
                break;
            };
            self.by_position.remove(&entry.pos);
            due.push(entry);
        }
        due
    }

    /// The normal caller merges disjoint region ownership. If presented with a
    /// duplicate coordinate anyway, retain the receiving queue's original deadline.
    /// Merging does not drop existing work at the per-region new-admission limit.
    pub(super) fn absorb(&mut self, other: Self) {
        for entry in other.ordered.into_values() {
            if !self.by_position.contains_key(&entry.pos) {
                self.insert(entry);
            }
        }
    }

    pub(super) fn split_off(&mut self, mut predicate: impl FnMut(BlockPos) -> bool) -> Self {
        let moving: Vec<_> = self
            .ordered
            .values()
            .copied()
            .filter(|entry| predicate(entry.pos))
            .collect();
        let mut other = Self::default();
        for entry in moving {
            self.cancel(entry.pos);
            other.insert(entry);
        }
        other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(x: i32, y: i32, z: i32, due: u64) -> ButtonRelease {
        let released = BlockState::default_of("oak_button").unwrap();
        ButtonRelease {
            kind: ReleaseKind::Button,
            pos: BlockPos::new(x, y, z),
            expected: released.with("powered", "true").unwrap(),
            released,
            due,
        }
    }

    #[test]
    fn weighted_plate_existing_event_requeues_when_region_merge_is_over_capacity() {
        let pos = BlockPos::new(-1, 4, 0);
        let zero = BlockState::default_of("light_weighted_pressure_plate").unwrap();
        let weighted = ButtonRelease {
            kind: ReleaseKind::WeightedPlate,
            pos,
            expected: zero.with("power", "1").unwrap(),
            released: zero,
            due: 10,
        };
        let mut region = ButtonQueue::default();
        assert!(region.schedule(weighted));
        let mut other = ButtonQueue::default();
        let off = BlockState::default_of("redstone_lamp").unwrap();
        let on = off.with("lit", "true").unwrap();
        for x in 0..ADMISSION_CAP as i32 {
            assert!(other.schedule_lamp_off(BlockPos::new(x, 4, 0), on, off, 20));
        }
        region.absorb(other);
        assert_eq!(region.take_due(10), vec![weighted]);
        assert!(
            !region.can_schedule(pos),
            "merge is still at the new-admission limit"
        );
        let next = ButtonRelease { due: 20, ..weighted };
        assert!(region.requeue_weighted_plate(next));
        assert_eq!(region.peek(pos), Some(next));
        assert!(!region.requeue_weighted_plate(next));
    }

    #[test]
    fn delay_click_rebinds_exact_repeater_timer_without_moving_deadline_or_slot() {
        let pos = BlockPos::new(0, 4, 0);
        let old = BlockState::parse("repeater[delay=3,powered=false,locked=false]").unwrap();
        let on = old.with("powered", "true").unwrap();
        let new = old.with("delay", "4").unwrap();
        let mut queue = ButtonQueue::default();
        assert!(queue.schedule_repeater(pos, old, on, 10, 6));
        for x in 1..ADMISSION_CAP as i32 {
            assert!(queue.schedule_repeater(BlockPos::new(x, 4, 0), old, on, 0, 6));
        }
        assert!(!queue.rebind_repeater_delay(pos, old, new.with("locked", "true").unwrap()));
        assert!(queue.rebind_repeater_delay(pos, old, new));
        assert_eq!(
            queue.peek(pos),
            Some(ButtonRelease {
                kind: ReleaseKind::Repeater,
                pos,
                expected: new,
                released: new.with("powered", "true").unwrap(),
                due: 16,
            })
        );
        assert!(!queue.can_schedule(BlockPos::new(-1, 4, 0)));
        assert!(queue.take_due(15).iter().all(|entry| entry.pos != pos));
        assert_eq!(queue.take_due(16).len(), 1);
    }

    #[test]
    fn filtered_drain_visits_only_due_entries_and_preserves_reservations() {
        let early = release(4, 0, 0, 2);
        let skipped = release(-1, 0, 0, 3);
        let accepted = release(1, 0, 0, 3);
        let later = release(0, 0, 0, 4);
        let mut queue = ButtonQueue::default();
        for entry in [later, accepted, skipped, early] {
            assert!(queue.schedule(entry));
        }
        let mut seen = Vec::new();
        assert!(
            queue
                .take_due_matching(
                    1,
                    Some(|e: &ButtonRelease| {
                        seen.push(*e);
                        true
                    })
                )
                .is_empty()
        );
        assert!(seen.is_empty());
        assert_eq!(
            queue.take_due_matching(
                3,
                Some(|e: &ButtonRelease| {
                    seen.push(*e);
                    *e != skipped
                })
            ),
            vec![early, accepted]
        );
        assert_eq!(seen, vec![early, skipped, accepted]);
        assert!(queue.can_schedule(early.pos));
        assert!(queue.can_schedule(accepted.pos));
        assert_eq!(queue.peek(skipped.pos), Some(skipped));
        assert_eq!(queue.peek(later.pos), Some(later));
        assert_eq!(queue.take_due(4), vec![skipped, later]);
    }

    #[test]
    fn exact_deadline_and_coordinate_order() {
        let mut queue = ButtonQueue::default();
        let a = release(-1, 0, 0, 10);
        let b = release(4, 8, 1, 10);
        let c = release(4, 8, 2, 10);
        let d = release(9, 0, 0, 11);
        for entry in [d, c, b, a] {
            assert!(queue.schedule(entry));
        }
        assert!(queue.take_due(9).is_empty());
        assert_eq!(queue.take_due(10), vec![a, b, c]);
        assert!(queue.take_due(10).is_empty());
        assert_eq!(queue.take_due(11), vec![d]);
    }

    #[test]
    fn repeat_does_not_extend_but_cancel_and_repress_replaces_timer() {
        let mut queue = ButtonQueue::default();
        let first = release(0, 0, 0, 20);
        let repeat = release(0, 0, 0, 30);
        assert!(queue.schedule(first));
        assert!(!queue.schedule(repeat));
        assert_eq!(queue.take_due(20), vec![first]);
        assert!(queue.schedule(first));
        assert!(queue.cancel(first.pos));
        assert!(!queue.cancel(first.pos));
        assert!(queue.schedule(repeat));
        assert!(queue.take_due(20).is_empty());
        assert_eq!(queue.take_due(30), vec![repeat]);
    }

    #[test]
    fn lamps_wait_exactly_four_ticks_mix_with_buttons_and_never_extend() {
        let released = BlockState::default_of("redstone_lamp").unwrap();
        let expected = released.with("lit", "true").unwrap();
        let pos = BlockPos::new(-1, 0, 0);
        let mut queue = ButtonQueue::default();
        assert!(!queue.schedule_lamp_off(pos, expected, released, u64::MAX - 3));
        assert!(queue.schedule_lamp_off(pos, expected, released, 10));
        assert!(!queue.schedule_lamp_off(pos, expected, released, 12));
        let button = release(1, 0, 0, 14);
        assert!(queue.schedule(button));
        assert!(queue.take_due(13).is_empty());
        let lamp = ButtonRelease {
            kind: ReleaseKind::Lamp,
            pos,
            expected,
            released,
            due: 14,
        };
        let mut split = queue.split_off(|entry| entry == pos);
        assert!(split.take_due(13).is_empty());
        queue.absorb(split);
        assert_eq!(queue.take_due(14), vec![lamp, button]);
        assert!(queue.schedule_lamp_off(pos, expected, released, 15));
        assert!(queue.cancel(pos));
        assert!(queue.take_due(19).is_empty());
    }

    #[test]
    fn deferred_lamps_do_not_head_block_other_due_timers_or_lose_their_slot() {
        let mut queue = ButtonQueue::default();
        let lamp = ButtonRelease {
            kind: ReleaseKind::Lamp,
            ..release(-5, 0, 0, 8)
        };
        let other_lamp = ButtonRelease {
            kind: ReleaseKind::Lamp,
            ..release(5, 0, 0, 8)
        };
        let button = release(0, 0, 0, 8);
        let later = release(4, 0, 0, 9);
        for entry in [button, later, other_lamp, lamp] {
            assert!(queue.schedule(entry));
        }
        assert_eq!(
            queue.take_due_matching(8, Some(|e: &ButtonRelease| e.kind != ReleaseKind::Lamp)),
            vec![button]
        );
        assert_eq!(queue.peek(lamp.pos), Some(lamp));
        assert!(!queue.schedule(ButtonRelease { due: 10, ..lamp }));
        // An independent power refresh can cancel a retained lamp before
        // the later phase. It must not be reinserted by that phase.
        assert!(queue.cancel(other_lamp.pos));
        assert_eq!(
            queue.take_due_matching(8, Some(|e: &ButtonRelease| e.kind == ReleaseKind::Lamp)),
            vec![lamp]
        );
        assert_eq!(queue.take_due(8), vec![]);
        assert_eq!(queue.take_due(9), vec![later]);
    }

    #[test]
    fn repeaters_preserve_exact_states_kind_and_delays_in_mixed_queues() {
        let expected = BlockState::parse("repeater[powered=false,delay=3]").unwrap();
        let replacement = expected.with("powered", "true").unwrap();
        let lamp_off = BlockState::default_of("redstone_lamp").unwrap();
        let lamp_on = lamp_off.with("lit", "true").unwrap();
        let mut queue = ButtonQueue::default();
        for delay in [0, 1, 3, 5, 7, 9] {
            assert!(!queue.schedule_repeater(BlockPos::new(0, 0, 0), expected, replacement, 10, delay));
        }
        let mut timers = Vec::new();
        for delay in [2, 4, 6, 8] {
            let pos = BlockPos::new(-(delay as i32), 0, 0);
            let timer = ButtonRelease {
                kind: ReleaseKind::Repeater,
                pos,
                expected,
                released: replacement,
                due: 10 + delay,
            };
            assert!(!queue.schedule_repeater(pos, expected, replacement, u64::MAX - delay + 1, delay));
            assert!(queue.schedule_repeater(pos, expected, replacement, 10, delay));
            assert!(!queue.schedule_repeater(pos, expected, replacement, 11, delay));
            assert_eq!(queue.peek(pos), Some(timer));
            timers.push(timer);
        }
        let button = release(5, 0, 0, 12);
        assert!(queue.schedule(button));
        assert!(queue.schedule_lamp_off(BlockPos::new(1, 0, 0), lamp_on, lamp_off, 10));
        let moved = queue.split_off(|pos| pos.x < 0);
        queue.absorb(moved);
        assert!(queue.take_due(11).is_empty());
        assert_eq!(queue.take_due(12), vec![timers[0], button]);
        assert_eq!(queue.peek(timers[0].pos), None);
        let at_four = queue.take_due(14);
        assert_eq!(at_four.len(), 2);
        assert_eq!(at_four[0], timers[1]);
        assert_eq!(at_four[1].kind, ReleaseKind::Lamp);
        assert_eq!(queue.take_due(16), vec![timers[2]]);
        assert_eq!(queue.take_due(18), vec![timers[3]]);
    }

    #[test]
    fn torch_delay_is_exact_with_mixed_events_cancel_rearm_and_overflow() {
        let expected = BlockState::parse("redstone_wall_torch[facing=west,lit=true]").unwrap();
        let replacement = expected.with("lit", "false").unwrap();
        let pos = BlockPos::new(-1, 0, 0);
        let mut queue = ButtonQueue::default();
        assert!(!queue.schedule_torch(pos, expected, replacement, u64::MAX - 1));
        assert!(queue.schedule_torch(pos, expected, replacement, 10));
        assert!(!queue.schedule_torch(pos, expected, replacement, 11));
        assert_eq!(queue.peek(pos).unwrap().due, 12);
        assert!(queue.cancel(pos));
        assert!(queue.schedule_torch(pos, expected, replacement, 11));
        let button = release(1, 0, 0, 13);
        assert!(queue.schedule(button));
        assert!(queue.take_due(12).is_empty());
        assert_eq!(
            queue.take_due(13),
            vec![
                ButtonRelease {
                    kind: ReleaseKind::Torch,
                    pos,
                    expected,
                    released: replacement,
                    due: 13,
                },
                button,
            ],
        );
        assert!(queue.schedule_torch(pos, replacement, expected, u64::MAX - 2));
        assert!(queue.take_due(u64::MAX - 1).is_empty());
        assert_eq!(queue.take_due(u64::MAX)[0].released, expected);
    }

    #[test]
    fn plate_due_is_exact_and_cancellation_rearms_without_duplicates() {
        let expected = BlockState::parse("stone_pressure_plate[powered=true]").unwrap();
        let replacement = expected.with("powered", "false").unwrap();
        let pos = BlockPos::new(1, 0, 0);
        let mut queue = ButtonQueue::default();
        assert!(!queue.schedule_plate_release(pos, expected, replacement, u64::MAX - 19));
        assert!(queue.schedule_plate_release(pos, expected, replacement, 10));
        assert!(!queue.schedule_plate_release(pos, expected, replacement, 13));
        assert_eq!(queue.peek(pos).unwrap().due, 30);
        assert!(queue.cancel(pos));
        assert!(!queue.cancel(pos));
        assert!(queue.schedule_plate_release(pos, expected, replacement, 13));
        let button = release(0, 0, 0, 33);
        assert!(queue.schedule(button));
        assert!(queue.take_due(32).is_empty());
        assert_eq!(
            queue.take_due(33),
            vec![
                button,
                ButtonRelease {
                    kind: ReleaseKind::Plate,
                    pos,
                    expected,
                    released: replacement,
                    due: 33,
                },
            ],
        );
        assert_eq!(queue.peek(pos), None);
        assert!(queue.schedule_plate_release(pos, expected, replacement, u64::MAX - 20));
        assert!(queue.take_due(u64::MAX - 1).is_empty());
        assert_eq!(queue.take_due(u64::MAX)[0].released, replacement);
    }

    #[test]
    fn merge_above_cap_preserves_all_disjoint_deadlines_and_split_unblocks_admission() {
        let mut left = ButtonQueue::default();
        let mut right = ButtonQueue::default();
        for x in 0..ADMISSION_CAP as i32 {
            assert!(left.schedule(release(x, 0, 0, 2)));
        }
        let negative = release(-1, 0, 0, 1);
        assert!(right.schedule(negative));
        assert!(right.schedule(release(0, 0, 0, 10)));
        assert!(!left.can_schedule(negative.pos));
        assert!(!left.schedule_repeater(negative.pos, negative.expected, negative.released, 5, 2));
        left.absorb(right);
        let mut detached = left.split_off(|pos| pos.x <= 0);
        assert_eq!(detached.take_due(1), vec![negative]);
        assert_eq!(detached.take_due(2), vec![release(0, 0, 0, 2)]);
        assert!(detached.take_due(u64::MAX).is_empty());
        assert!(left.schedule(negative));
        assert_eq!(left.take_due(1), vec![negative]);
        assert_eq!(
            left.take_due(2),
            (1..ADMISSION_CAP as i32)
                .map(|x| release(x, 0, 0, 2))
                .collect::<Vec<_>>()
        );
    }
}
