//! Reference state machine for bounded observer-driven lamp holds.
//! Integration must own and retain the whole lamp neighborhood through release.
use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::BlockPos;

const OFF_DELAY: u64 = 4;
const CAPACITY: usize = 64;
type Key = (i32, i32, i32);

fn key(pos: BlockPos) -> Key {
    (pos.x, pos.y, pos.z)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Power {
    On,
    Off,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Decision {
    Hold,
    Release,
    /// Revalidate and commit via the ordinary block transaction. Only then
    /// should the owner finish this lease and release its section reference.
    WriteOff {
        expected: BlockState,
        replacement: BlockState,
    },
}

#[derive(Clone, Copy)]
struct Lease {
    lit: BlockState,
    off_due: Option<u64>,
}

#[derive(Default)]
pub(super) struct Holds(BTreeMap<Key, Lease>);

impl Holds {
    /// Reserve a distinct lease before any observer-driven unlit→lit write.
    /// Caller must already own all lamp neighbors inside one pinned chunk and
    /// have exact loaded snapshots proving actual directional observer power.
    /// If that write fails, invalidate this provisional lease immediately.
    pub(super) fn reserve(&mut self, pos: BlockPos, unlit: BlockState, now: u64) -> Option<BlockState> {
        if self.0.len() >= CAPACITY
            || self.0.contains_key(&key(pos))
            || !unlit.is_valid()
            || unlit.block().name != "redstone_lamp"
            || unlit.get("lit") != Some("false")
        {
            return None;
        }
        // Under ordinary clock progression, enough time remains to process
        // both observer edges and the lamp delayed fall. Clock overflow never
        // starts new holds, and an existing unpowered hold can always retire.
        now.checked_add(OFF_DELAY)?;
        let lit = unlit.with("lit", "true")?;
        self.0.insert(key(pos), Lease { lit, off_due: None });
        Some(lit)
    }

    /// Call on every external accepted mutation of a leased lamp (including an
    /// away-and-back replacement) and after committed off. Idempotent so the
    /// owner can release its matching ref exactly once.
    pub(super) fn invalidate(&mut self, pos: BlockPos) -> bool {
        self.0.remove(&key(pos)).is_some()
    }

    /// Unsupported/unowned reads never prove unpowered. The original slot is
    /// kept even if temporary certainty drops; resume only from a new known
    /// negative rather than treating an interval of missing samples as off.
    pub(super) fn sample(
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
        for x in 0..CAPACITY as i32 {
            assert!(holds.reserve(BlockPos::new(x, 0, 0), unlit(), 0).is_some());
        }
        let existing = BlockPos::new(0, 0, 0);
        let fresh = BlockPos::new(CAPACITY as i32, 0, 0);
        assert!(holds.reserve(fresh, unlit(), 0).is_none());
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
        assert!(holds.reserve(fresh, unlit(), 15).is_none());
        assert!(holds.invalidate(existing));
        assert!(!holds.invalidate(existing));
        assert!(holds.reserve(fresh, unlit(), 15).is_some());
    }

    #[test]
    fn unknown_and_repower_restart_delay_and_replacement_does_not_get_overwritten() {
        let mut holds = Holds::default();
        let p = BlockPos::new(4, 10, 4);
        let lit = holds.reserve(p, unlit(), 0).unwrap();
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
        assert!(holds.invalidate(p));
        assert_eq!(holds.sample(p, 30, Some(lit), Power::Off), Decision::Hold);
        assert!(holds.reserve(p, unlit(), u64::MAX).is_none());
    }
}
