//! Pure state for a bounded, single-coordinator parking handshake. No game,
//! Java calls, waiting, or worker suspension occur in this module.
use std::{
    collections::{BTreeMap, btree_map::Entry},
    sync::atomic::{AtomicU64, Ordering},
};

use crate::plugin_gate::{Actor, PluginGate};

const MAX_TARGETS: usize = 64;
// Coordination instances can coexist or be replaced. A ticket only names
// one attempt for this process lifetime, not a per-instance ordinal.
static NEWEST_TICKET: AtomicU64 = AtomicU64::new(0);

fn next_ticket(sequence: &AtomicU64) -> Option<Ticket> {
    let mut previous = sequence.load(Ordering::Relaxed);
    loop {
        let next = previous.checked_add(1)?;
        match sequence.compare_exchange_weak(previous, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Some(Ticket(next)),
            Err(actual) => previous = actual,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RegionId(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Target {
    Pending,
    Parked,
    AlreadyWaiting,
}

struct Attempt {
    own_region: RegionId,
    owner: Actor,
    generation: u64,
    ticket: Ticket,
    targets: BTreeMap<RegionId, Target>,
}

#[derive(Default)]
pub struct PluginParking {
    active: Option<Attempt>,
}

impl PluginParking {
    /// An owner at the coordinator may request only a bounded set of other
    /// regions. `waiting` must be a coordinator-observed gate-wait state.
    pub fn begin(
        &mut self,
        gate: &PluginGate,
        owner: Actor,
        own_region: RegionId,
        targets: &[(RegionId, bool)],
    ) -> Option<Ticket> {
        if self.active.is_some() || gate.owner() != Some(owner) || targets.len() > MAX_TARGETS {
            return None;
        }
        let generation = gate.generation_for(owner)?;
        let mut plan = BTreeMap::new();
        for &(id, waiting) in targets {
            if id == own_region
                || plan
                    .insert(
                        id,
                        if waiting {
                            Target::AlreadyWaiting
                        } else {
                            Target::Pending
                        },
                    )
                    .is_some()
            {
                return None;
            }
        }
        let ticket = next_ticket(&NEWEST_TICKET)?;
        self.active = Some(Attempt {
            own_region,
            owner,
            generation,
            ticket,
            targets: plan,
        });
        Some(ticket)
    }

    /// Called only at a safe point by a requested region. A stale or wrong
    /// ticket cannot authorize suspension.
    pub fn acknowledge(&mut self, gate: &PluginGate, ticket: Ticket, region: RegionId) -> bool {
        let Some(attempt) = self
            .active
            .as_mut()
            .filter(|a| a.ticket == ticket && gate.generation_for(a.owner) == Some(a.generation))
        else {
            return false;
        };
        match attempt.targets.entry(region) {
            Entry::Occupied(mut entry) if *entry.get() == Target::Pending => {
                entry.insert(Target::Parked);
                true
            }
            _ => false,
        }
    }

    /// Revoke the coordinator-observed gate-wait state before the peer can
    /// execute again. Its target stays pending until an actual safe point.
    pub fn withdraw_waiting(&mut self, gate: &PluginGate, ticket: Ticket, region: RegionId) -> bool {
        let Some(attempt) = self
            .active
            .as_mut()
            .filter(|a| a.ticket == ticket && gate.generation_for(a.owner) == Some(a.generation))
        else {
            return false;
        };
        match attempt.targets.entry(region) {
            Entry::Occupied(mut entry) if *entry.get() == Target::AlreadyWaiting => {
                entry.insert(Target::Pending);
                true
            }
            _ => false,
        }
    }

    pub fn ready(&self, gate: &PluginGate, owner: Actor, ticket: Ticket) -> bool {
        gate.owner() == Some(owner)
            && self.active.as_ref().is_some_and(|a| {
                a.ticket == ticket
                    && a.owner == owner
                    && gate.generation_for(owner) == Some(a.generation)
                    && !a.targets.values().any(|s| *s == Target::Pending)
            })
    }

    /// The authorized scope is fixed at admission. A ready ticket does not
    /// imply permission to look up other regions.
    pub fn allows_region(&self, gate: &PluginGate, owner: Actor, ticket: Ticket, region: RegionId) -> bool {
        self.ready(gate, owner, ticket)
            && self
                .active
                .as_ref()
                .is_some_and(|attempt| region == attempt.own_region || attempt.targets.contains_key(&region))
    }

    /// Invalidate a ticket and return just the regions parked for this attempt.
    /// On cancellation the coordinator must resume them before releasing its gate.
    /// Gate waiters are not released by this operation.
    pub fn finish(&mut self, owner: Actor, ticket: Ticket) -> Option<Vec<RegionId>> {
        self.active
            .as_ref()
            .filter(|a| a.ticket == ticket && a.owner == owner)?;
        let attempt = self.active.take()?;
        Some(
            attempt
                .targets
                .into_iter()
                .filter_map(|(id, state)| (state == Target::Parked).then_some(id))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_gate::Admission;

    #[test]
    fn only_current_gate_owner_can_begin_and_all_targets_must_acknowledge() {
        let [a, b] = [Actor(1), Actor(2)];
        let mut gate = PluginGate::default();
        let mut parking = PluginParking::default();
        let [own, waits, free] = [RegionId(1), RegionId(2), RegionId(3)];
        assert_eq!(parking.begin(&gate, a, own, &[(free, false)]), None);
        assert_eq!(gate.enter(a), Admission::Acquired);
        assert_eq!(parking.begin(&gate, b, own, &[(free, false)]), None);
        assert_eq!(parking.begin(&gate, a, own, &[(own, false)]), None);
        assert_eq!(parking.begin(&gate, a, own, &[(free, false), (free, true)]), None);
        let id = parking
            .begin(&gate, a, own, &[(waits, true), (free, false)])
            .unwrap();
        assert!(!parking.ready(&gate, a, id));
        assert!(!parking.acknowledge(&gate, id, waits));
        assert!(parking.acknowledge(&gate, id, free));
        assert!(!parking.acknowledge(&gate, id, free));
        assert!(parking.ready(&gate, a, id));
        assert_eq!(parking.finish(b, id), None);
        assert_eq!(parking.finish(a, id), Some(vec![free]));
    }

    #[test]
    fn release_and_reacquire_by_same_actor_cannot_revalidate_old_attempt() {
        let a = Actor(1);
        let mut gate = PluginGate::default();
        let mut parking = PluginParking::default();
        assert_eq!(gate.enter(a), Admission::Acquired);
        let target = RegionId(2);
        let id = parking.begin(&gate, a, RegionId(1), &[(target, false)]).unwrap();
        assert!(parking.acknowledge(&gate, id, target));
        assert_eq!(gate.enter(a), Admission::Acquired);
        assert!(parking.ready(&gate, a, id));
        assert!(gate.leave(a));
        assert!(parking.ready(&gate, a, id));
        assert!(gate.leave(a));
        assert_eq!(gate.enter(a), Admission::Acquired);
        assert!(!parking.ready(&gate, a, id));
        assert!(!parking.acknowledge(&gate, id, target));
        assert_eq!(parking.finish(a, id), Some(vec![target]));
    }

    #[test]
    fn abort_releases_only_acknowledged_targets_and_late_acks_are_stale() {
        let a = Actor(1);
        let mut gate = PluginGate::default();
        assert_eq!(gate.enter(a), Admission::Acquired);
        let mut parking = PluginParking::default();
        let targets = [(RegionId(3), false), (RegionId(2), false)];
        let first = parking.begin(&gate, a, RegionId(1), &targets).unwrap();
        assert!(parking.acknowledge(&gate, first, RegionId(3)));
        assert_eq!(parking.finish(a, first), Some(vec![RegionId(3)]));
        let next = parking.begin(&gate, a, RegionId(1), &targets).unwrap();
        assert_ne!(first, next);
        assert!(!parking.acknowledge(&gate, first, RegionId(2)));
        assert!(!parking.ready(&gate, a, next));
    }

    #[test]
    fn separate_parking_instances_issue_distinct_tickets() {
        let owner = Actor(15);
        let [own, peer] = [RegionId(2), RegionId(3)];
        let mut first_gate = PluginGate::default();
        let mut second_gate = PluginGate::default();
        assert_eq!(first_gate.enter(owner), crate::plugin_gate::Admission::Acquired);
        assert_eq!(second_gate.enter(owner), crate::plugin_gate::Admission::Acquired);
        let mut first = PluginParking::default();
        let mut second = PluginParking::default();
        let first_ticket = first.begin(&first_gate, owner, own, &[(peer, false)]).unwrap();
        let second_ticket = second.begin(&second_gate, owner, own, &[(peer, false)]).unwrap();
        assert_ne!(first_ticket, second_ticket);
        assert!(first.acknowledge(&first_gate, first_ticket, peer));
        assert!(second.acknowledge(&second_gate, second_ticket, peer));
        assert!(first.allows_region(&first_gate, owner, first_ticket, peer));
        assert!(second.allows_region(&second_gate, owner, second_ticket, peer));
    }

    #[test]
    fn ticket_sequence_fails_closed_at_exhaustion() {
        let local = AtomicU64::new(u64::MAX - 1);
        assert_eq!(next_ticket(&local), Some(Ticket(u64::MAX)));
        assert_eq!(next_ticket(&local), None);
        assert_eq!(next_ticket(&local), None);
    }
}
