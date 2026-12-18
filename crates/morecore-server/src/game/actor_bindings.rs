//! Bounded input bindings for locally owned mob fixtures. The existing
//! never-recycled positive wire ID acts as the generation, not a slot index.

use std::num::NonZeroI32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ActorBinding {
    wire_id: NonZeroI32,
    owner_session: u64,
}

pub(super) struct ActorBindings<const N: usize> {
    newest: i32,
    slots: [Option<ActorBinding>; N],
}

impl<const N: usize> Default for ActorBindings<N> {
    fn default() -> Self {
        Self {
            newest: 0,
            slots: [None; N],
        }
    }
}

impl<const N: usize> ActorBindings<N> {
    pub fn admit(&mut self, wire_id: i32, owner_session: u64) -> bool {
        if wire_id <= self.newest {
            return false;
        }
        let Some(id) = NonZeroI32::new(wire_id) else {
            return false;
        };
        let Some(slot) = self.slots.iter_mut().find(|slot| slot.is_none()) else {
            return false;
        };
        *slot = Some(ActorBinding {
            wire_id: id,
            owner_session,
        });
        self.newest = wire_id;
        true
    }

    pub fn matches(&self, wire_id: i32, owner_session: u64) -> bool {
        self.slots
            .iter()
            .flatten()
            .any(|entry| entry.wire_id.get() == wire_id && entry.owner_session == owner_session)
    }

    pub fn retire(&mut self, wire_id: i32, owner_session: u64) -> bool {
        let Some(slot) = self.slots.iter_mut().find(|slot| {
            slot.is_some_and(|entry| entry.wire_id.get() == wire_id && entry.owner_session == owner_session)
        }) else {
            return false;
        };
        *slot = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_actor_bindings_refuse_stale_generation_and_wrong_owner() {
        let mut table = ActorBindings::<2>::default();
        assert!(!table.admit(0, 7));
        assert!(table.admit(100, 7));
        assert!(table.admit(102, 9));
        assert!(!table.admit(103, 7));
        assert!(!table.retire(100, 9));
        assert!(table.retire(100, 7));
        assert!(!table.matches(100, 7));
        assert!(!table.admit(100, 7));
        assert!(!table.admit(101, 9));
        assert!(table.admit(103, 7));
        assert!(!table.retire(100, 7));
        assert!(table.matches(102, 9));
        assert!(table.matches(103, 7));
        assert!(!table.matches(103, 9));
        assert!(table.retire(103, 7));
        assert!(table.admit(i32::MAX, 7));
        assert!(table.retire(i32::MAX, 7));
        assert!(!table.admit(i32::MAX, 9));
    }
}
