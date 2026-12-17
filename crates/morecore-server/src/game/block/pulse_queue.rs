//! Observer debts local to one region. One global ticket and one owner pin
//! stay attached from admission until exact terminal state.
use std::collections::{HashMap, hash_map::Entry};

use morecore_data::BlockState;
use morecore_types::BlockPos;

use super::{
    observer_state::{Plan, Pulse},
    pulse_budget::{PulseBudget, PulseTicket},
};

struct Scheduled<P> {
    pulse: Pulse,
    pin: P,
    _ticket: PulseTicket,
}

/// Transfer to the real owner if explicit pin release rejects this holder.
pub(in crate::game) struct Retired<P>(Scheduled<P>);

impl<P> Retired<P> {
    pub(in crate::game) fn release(self, release_pin: impl FnOnce(P) -> Result<(), P>) -> Result<(), Self> {
        let Scheduled { pulse, pin, _ticket } = self.0;
        release_pin(pin).map_err(|pin| Self(Scheduled { pulse, pin, _ticket }))
    }
}

pub(in crate::game) struct PulseQueue<P>(HashMap<BlockPos, Scheduled<P>>);

impl<P> Default for PulseQueue<P> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<P> PulseQueue<P> {
    pub(in crate::game) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Do not source external effects from an unaudited powered terrain state.
    pub(in crate::game) fn owes_fall(&self, pos: BlockPos, state: BlockState) -> bool {
        self.0
            .get(&pos)
            .is_some_and(|record| record.pulse.owes_fall(state))
    }

    /// Never calls the pin provider for a duplicate or when the global budget
    /// is exhausted. A failed pin acquisition refunds the provisional ticket.
    pub(in crate::game) fn arm(
        &mut self,
        budget: &PulseBudget,
        pos: BlockPos,
        pulse: Pulse,
        pin: impl FnOnce() -> Option<P>,
    ) -> bool {
        let Entry::Vacant(slot) = self.0.entry(pos) else {
            return false;
        };
        let Some(ticket) = budget.acquire() else {
            return false;
        };
        let Some(pin) = pin() else {
            return false;
        };
        slot.insert(Scheduled {
            pulse,
            pin,
            _ticket: ticket,
        });
        true
    }

    /// The caller orders all owed falls before fresh admission, then uses
    /// this bounded snapshot; enumeration does not move or unlock debts.
    pub(in crate::game) fn due(&self, now: u64) -> Vec<BlockPos> {
        let mut due: Vec<_> = self
            .0
            .iter()
            .filter(|&(_, record)| record.pulse.due <= now)
            .map(|(&pos, record)| (record.pulse.due, pos))
            .collect();
        due.sort_unstable_by_key(|&(deadline, p)| (deadline, p.x, p.y, p.z));
        due.into_iter().map(|(_, pos)| pos).collect()
    }

    /// The adapter must supply an authoritative loaded state and witness
    /// exact committed replacement. On stale authoritative state or exact
    /// terminal write, return its pin to the region for explicit release.
    pub(in crate::game) fn advance(
        &mut self,
        pos: BlockPos,
        now: u64,
        loaded: Option<BlockState>,
        commit: impl FnOnce(BlockState, BlockState) -> bool,
    ) -> Option<Retired<P>> {
        let Entry::Occupied(mut record) = self.0.entry(pos) else {
            return None;
        };
        match record.get().pulse.plan(now, loaded) {
            Plan::Wait => None,
            Plan::Cancel => Some(Retired(record.remove())),
            Plan::Commit { state, then } => {
                if !commit(loaded.expect("commit plan requires loaded state"), state) {
                    return None;
                }
                if let Some(next) = then {
                    record.get_mut().pulse = next;
                    None
                } else {
                    Some(Retired(record.remove()))
                }
            }
        }
    }

    /// Invoke only on actual accepted external mutation, including an
    /// intervening replacement that later puts the same state back.
    pub(in crate::game) fn invalidate(
        &mut self,
        pos: BlockPos,
        old: BlockState,
        new: BlockState,
    ) -> Option<Retired<P>> {
        (old != new).then(|| self.0.remove(&pos)).flatten().map(Retired)
    }

    pub(in crate::game) fn split_off(&mut self, take: impl Fn(BlockPos) -> bool) -> Self {
        // The game-wide observer budget is 64. Keep those keys on the stack,
        // but handle larger queues without relying on that caller invariant.
        let mut inline = [BlockPos::new(0, 0, 0); 64];
        let mut used = 0;
        let mut overflow = Vec::new();
        for pos in self.0.keys().copied().filter(|&pos| take(pos)) {
            if let Some(slot) = inline.get_mut(used) {
                *slot = pos;
                used += 1;
            } else {
                overflow.push(pos);
            }
        }
        Self(
            inline[..used]
                .iter()
                .copied()
                .chain(overflow)
                .map(|pos| (pos, self.0.remove(&pos).expect("position from same queue")))
                .collect(),
        )
    }

    pub(in crate::game) fn absorb(&mut self, other: Self) {
        assert!(
            other.0.keys().all(|pos| !self.0.contains_key(pos)),
            "overlapping observer ownership"
        );
        self.0.extend(other.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_types::Direction;

    fn start(pos: BlockPos, now: u64) -> (BlockState, Pulse) {
        let off = BlockState::parse("observer[facing=east,powered=false]").unwrap();
        let stone = BlockState::parse("stone").unwrap();
        let pulse = Pulse::on_front_change(
            pos,
            off,
            pos.relative(Direction::East),
            BlockState::AIR,
            stone,
            now,
        )
        .unwrap();
        (off, pulse)
    }

    #[test]
    fn exact_fall_is_owed_after_failure_and_owner_move() {
        let budget = PulseBudget::default();
        let mut a = PulseQueue::default();
        let p = BlockPos::new(-16, 5, -4);
        let (off, pulse) = start(p, 0);
        let lit = off.with("powered", "true").unwrap();
        assert!(a.arm(&budget, p, pulse, || Some(9)));
        assert!(!a.arm(&budget, p, pulse, || panic!("duplicate allocated another pin")));
        assert_eq!(a.due(1), []);
        assert_eq!(a.due(2), [p]);
        assert!(
            a.advance(p, 2, Some(off), |from, to| (from, to) == (off, lit))
                .is_none()
        );
        let mut b = a.split_off(|candidate| candidate == p);
        assert!(a.due(4).is_empty());
        assert_eq!(b.due(4), [p]);
        assert!(
            b.advance(p, 4, None, |_, _| panic!("unavailable read wrote"))
                .is_none()
        );
        assert!(
            b.advance(p, 5, Some(lit), |from, to| {
                assert_eq!((from, to), (lit, off));
                false
            })
            .is_none()
        );
        a.absorb(b);
        assert_eq!(a.due(6), [p]);
        let retired = a
            .advance(p, 6, Some(lit), |from, to| (from, to) == (lit, off))
            .unwrap();
        let retained = retired.release(Err).err().unwrap();
        assert!(
            retained
                .release(|pin| {
                    assert_eq!(pin, 9);
                    Ok(())
                })
                .is_ok()
        );
        assert!(a.due(7).is_empty());
    }

    #[test]
    fn split_moves_exact_debts_without_refunding_tickets() {
        let budget = PulseBudget::default();
        let mut original = PulseQueue::default();
        for x in -32..32 {
            let pos = BlockPos::new(x, 5, 0);
            let delay = u64::from(x.unsigned_abs() % 3);
            assert!(original.arm(&budget, pos, start(pos, delay).1, || Some(x)));
        }
        let before = original.due(4);
        let visits = std::cell::Cell::new(0);
        let moved = original.split_off(|pos| {
            visits.set(visits.get() + 1);
            pos.x < 0
        });
        assert_eq!(visits.get(), before.len());
        assert_eq!(
            original.due(4),
            before
                .iter()
                .copied()
                .filter(|pos| pos.x >= 0)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            moved.due(4),
            before.iter().copied().filter(|pos| pos.x < 0).collect::<Vec<_>>()
        );
        assert!(budget.acquire().is_none());
        original.absorb(moved);
        assert!(budget.acquire().is_none());
        assert_eq!(original.due(4), before);
    }

    #[test]
    fn external_aba_and_stale_state_do_not_write() {
        let budget = PulseBudget::default();
        let mut q = PulseQueue::default();
        let p = BlockPos::new(1, 5, 1);
        let (off, pulse) = start(p, 0);
        let lit = off.with("powered", "true").unwrap();
        assert!(q.arm(&budget, p, pulse, || Some(1)));
        assert!(q.invalidate(p, off, off).is_none());
        assert!(q.advance(p, 2, Some(off), |_, _| true).is_none());
        assert!(
            q.invalidate(p, lit, BlockState::AIR)
                .unwrap()
                .release(|_| Ok(()))
                .is_ok()
        );
        assert!(
            q.advance(p, 4, Some(lit), |_, _| panic!("ABA fell through"))
                .is_none()
        );

        assert!(q.arm(&budget, p, start(p, 5).1, || Some(2)));
        let retired = q
            .advance(p, 7, Some(BlockState::AIR), |_, _| panic!("stale state wrote"))
            .unwrap();
        assert!(
            retired
                .release(|pin| {
                    assert_eq!(pin, 2);
                    Ok(())
                })
                .is_ok()
        );
    }

    #[test]
    fn global_cap_rejects_spare_queue_without_pinning_or_dropping_existing_debts() {
        let budget = PulseBudget::default();
        let mut q = PulseQueue::default();
        for x in 0..64 {
            let p = BlockPos::new(x, 5, 1);
            let (_, pulse) = start(p, 0);
            assert!(q.arm(&budget, p, pulse, || Some(x)));
        }
        let other_pos = BlockPos::new(100, 5, 1);
        let mut other = PulseQueue::default();
        assert!(!other.arm(&budget, other_pos, start(other_pos, 0).1, || panic!("at cap")));
        let p = BlockPos::new(0, 5, 1);
        let (off, _) = start(p, 0);
        assert!(q.advance(p, 2, Some(off), |_, _| true).is_none());
        let lit = off.with("powered", "true").unwrap();
        let retired = q.advance(p, 4, Some(lit), |_, _| true).unwrap();
        assert!(!other.arm(&budget, other_pos, start(other_pos, 4).1, || panic!(
            "pin still owed"
        )));
        assert!(
            retired
                .release(|pin| {
                    assert_eq!(pin, 0);
                    Ok(())
                })
                .is_ok()
        );
        assert!(!other.arm(&budget, other_pos, start(other_pos, 4).1, || None));
        assert!(other.arm(&budget, other_pos, start(other_pos, 4).1, || Some(100)));
    }
}
