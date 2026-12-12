//! Bounded observer-driven lamp holds, retained through both committed edges.
//! Integration must own and retain the whole lamp neighborhood through release.
use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::BlockPos;

use super::pulse_budget::{PulseBudget, PulseTicket};

const OFF_DELAY: u64 = 4;
const CAPACITY: usize = 64;
type Key = (i32, i32, i32);

fn key(pos: BlockPos) -> Key {
    (pos.x, pos.y, pos.z)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::game) enum Power {
    On,
    Off,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::game) enum Decision {
    Hold,
    Release,
    /// Revalidate and commit via the ordinary block transaction. Only then
    /// should the owner finish this lease and release its section reference.
    WriteOff {
        expected: BlockState,
        replacement: BlockState,
    },
}

struct Lease<P> {
    lit: BlockState,
    off_due: Option<u64>,
    pin: P,
    ticket: PulseTicket,
}

pub(in crate::game) struct Retired<P>(P, PulseTicket);

impl<P> Retired<P> {
    pub(in crate::game) fn new(pin: P, ticket: PulseTicket) -> Self {
        Self(pin, ticket)
    }

    pub(in crate::game) fn release(self, finish: impl FnOnce(P) -> Result<(), P>) -> Result<(), Self> {
        finish(self.0).map_err(|pin| Self(pin, self.1))
    }
}

pub(in crate::game) struct Holds<P>(BTreeMap<Key, Lease<P>>);

impl<P> Default for Holds<P> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

impl<P> Holds<P> {
    pub(in crate::game) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(in crate::game) fn contains(&self, pos: BlockPos) -> bool {
        self.0.contains_key(&key(pos))
    }

    pub(in crate::game) fn positions(&self) -> Vec<BlockPos> {
        self.0.keys().map(|&(x, y, z)| BlockPos::new(x, y, z)).collect()
    }

    pub(in crate::game) fn absorb(&mut self, other: Self) {
        for (key, lease) in other.0 {
            let previous = self.0.insert(key, lease);
            debug_assert!(previous.is_none(), "region lamp ownership is disjoint");
        }
    }

    pub(in crate::game) fn split_off(&mut self, take: impl Fn(BlockPos) -> bool) -> Self {
        let keys: Vec<_> = self
            .0
            .keys()
            .copied()
            .filter(|&(x, y, z)| take(BlockPos::new(x, y, z)))
            .collect();
        Self(
            keys.into_iter()
                .map(|key| (key, self.0.remove(&key).expect("key from holds")))
                .collect(),
        )
    }
    /// Reserve a distinct lease before an observer-driven light write or timer handoff.
    /// Caller must already own all lamp neighbors inside one pinned chunk and
    /// have exact loaded snapshots proving actual directional observer power.
    /// If that write fails, invalidate this provisional lease immediately.
    pub(in crate::game) fn reserve(
        &mut self,
        budget: &PulseBudget,
        pos: BlockPos,
        lamp: BlockState,
        now: u64,
        pin: impl FnOnce() -> Option<P>,
    ) -> Option<BlockState> {
        if self.0.len() >= CAPACITY
            || self.0.contains_key(&key(pos))
            || !lamp.is_valid()
            || lamp.block().name != "redstone_lamp"
            || !matches!(lamp.get("lit"), Some("true" | "false"))
        {
            return None;
        }
        // Under ordinary clock progression, enough time remains to process
        // both observer edges and the lamp delayed fall. Clock overflow never
        // starts new holds, and an existing unpowered hold can always retire.
        now.checked_add(OFF_DELAY)?;
        let lit = lamp.with("lit", "true")?;
        let ticket = budget.acquire()?;
        let pin = pin()?;
        self.0.insert(
            key(pos),
            Lease {
                lit,
                off_due: None,
                pin,
                ticket,
            },
        );
        Some(lit)
    }

    /// Call on every external accepted mutation of a leased lamp (including an
    /// away-and-back replacement) and after committed off. Idempotent so the
    /// owner can release its matching ref exactly once.
    pub(in crate::game) fn invalidate(&mut self, pos: BlockPos) -> Option<Retired<P>> {
        self.0
            .remove(&key(pos))
            .map(|lease| Retired(lease.pin, lease.ticket))
    }

    /// Unsupported/unowned reads never prove unpowered. The original slot is
    /// kept even if temporary certainty drops; resume only from a new known
    /// negative rather than treating an interval of missing samples as off.
    pub(in crate::game) fn sample(
        &mut self,
        pos: BlockPos,
        now: u64,
        loaded: Option<BlockState>,
        power: Power,
    ) -> Decision {
        let Some(lease) = self.0.get_mut(&key(pos)) else {
            return Decision::Hold;
        };
        match loaded {
            Some(state) if state != lease.lit => return Decision::Release,
            None => {
                lease.off_due = None;
                return Decision::Hold;
            }
            Some(_) => (),
        }
        match power {
            Power::On | Power::Unknown => {
                lease.off_due = None;
                Decision::Hold
            }
            Power::Off => {
                // Saturate only for an existing lease at the absolute last
                // clock step: allowing verified off is safer than stranding.
                let due = *lease.off_due.get_or_insert(now.saturating_add(OFF_DELAY));
                if now < due {
                    return Decision::Hold;
                }
                let replacement = lease.lit.with("lit", "false").expect("validated lamp");
                Decision::WriteOff {
                    expected: lease.lit,
                    replacement,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unlit() -> BlockState {
        BlockState::parse("redstone_lamp[lit=false]").unwrap()
    }

    #[test]
    fn full_capacity_refuses_new_lamps_but_retains_existing_exact_off() {
        let mut holds = Holds::default();
        let budget = PulseBudget::default();
        for x in 0..CAPACITY as i32 {
            assert!(
                holds
                    .reserve(&budget, BlockPos::new(x, 0, 0), unlit(), 0, || Some(()))
                    .is_some()
            );
        }
        let existing = BlockPos::new(0, 0, 0);
        let fresh = BlockPos::new(CAPACITY as i32, 0, 0);
        assert!(holds.reserve(&budget, fresh, unlit(), 0, || Some(())).is_none());
        let lit = unlit().with("lit", "true").unwrap();
        assert_eq!(holds.sample(existing, 10, Some(lit), Power::Off), Decision::Hold);
        assert_eq!(holds.sample(existing, 13, Some(lit), Power::Off), Decision::Hold);
        let write = Decision::WriteOff {
            expected: lit,
            replacement: unlit(),
        };
        assert_eq!(holds.sample(existing, 14, Some(lit), Power::Off), write);
        // An unsuccessful write cannot drop the off obligation.
        assert_eq!(holds.sample(existing, 15, Some(lit), Power::Off), write);
        assert!(holds.reserve(&budget, fresh, unlit(), 15, || Some(())).is_none());
        assert!(holds.invalidate(existing).unwrap().release(Ok).is_ok());
        assert!(holds.invalidate(existing).is_none());
        assert!(holds.reserve(&budget, fresh, unlit(), 15, || Some(())).is_some());
    }

    #[test]
    fn split_merge_and_failed_retirement_keep_the_single_world_ticket() {
        let budget = PulseBudget::default();
        let tile = BlockPos::new(17, 4, 18);
        let mut old = Holds::default();
        assert!(old.reserve(&budget, tile, unlit(), 0, || None::<u8>).is_none());
        let lit = old.reserve(&budget, tile, unlit(), 0, || Some(7)).unwrap();
        assert_eq!(old.sample(tile, 4, Some(lit), Power::Off), Decision::Hold);
        let moved = old.split_off(|pos| pos == tile);
        assert!(old.is_empty() && moved.contains(tile));
        old.absorb(moved);
        assert_eq!(old.sample(tile, 7, Some(lit), Power::Off), Decision::Hold);
        assert!(matches!(
            old.sample(tile, 8, Some(lit), Power::Off),
            Decision::WriteOff { .. }
        ));
        let retired = old.invalidate(tile).unwrap().release(Err).unwrap_err();
        assert!(old.is_empty());
        let used: Vec<_> = (0..64).filter_map(|_| budget.acquire()).collect();
        assert_eq!(used.len(), 63);
        assert!(
            retired
                .release(|pin| if pin == 7 { Ok(()) } else { Err(pin) })
                .is_ok()
        );
        assert!(budget.acquire().is_some());
    }

    #[test]
    fn unknown_and_repower_restart_delay_and_replacement_does_not_get_overwritten() {
        let mut holds = Holds::default();
        let budget = PulseBudget::default();
        let p = BlockPos::new(4, 10, 4);
        let lit = holds.reserve(&budget, p, unlit(), 0, || Some(())).unwrap();
        assert_eq!(holds.sample(p, 1, Some(lit), Power::Off), Decision::Hold);
        assert_eq!(holds.sample(p, 5, None, Power::Off), Decision::Hold);
        assert_eq!(holds.sample(p, 20, Some(lit), Power::Unknown), Decision::Hold);
        assert_eq!(holds.sample(p, 21, Some(lit), Power::Off), Decision::Hold);
        assert_eq!(holds.sample(p, 24, Some(lit), Power::On), Decision::Hold);
        assert_eq!(holds.sample(p, 25, Some(lit), Power::Off), Decision::Hold);
        assert_eq!(holds.sample(p, 28, Some(lit), Power::Off), Decision::Hold);
        assert_eq!(
            holds.sample(p, 29, Some(BlockState::AIR), Power::Off),
            Decision::Release
        );
        assert!(holds.invalidate(p).unwrap().release(Ok).is_ok());
        assert_eq!(holds.sample(p, 30, Some(lit), Power::Off), Decision::Hold);
        assert!(
            holds
                .reserve(&budget, p, unlit(), u64::MAX, || Some(()))
                .is_none()
        );
    }
}
