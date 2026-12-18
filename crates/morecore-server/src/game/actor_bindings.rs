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

pub(super) trait OwnedActor {
    fn wire_id(&self) -> i32;
    fn owner_session(&self) -> u64;
}

/// A taken actor keeps its binding and capacity until it is restored or
/// retired. The game loop may release the collection borrow to publish
/// movement, without exposing its slot for premature reuse.
pub(super) struct ActorSlots<T, const N: usize> {
    bindings: ActorBindings<N>,
    values: [Option<T>; N],
}

impl<T, const N: usize> Default for ActorSlots<T, N> {
    fn default() -> Self {
        Self {
            bindings: ActorBindings::default(),
            values: std::array::from_fn(|_| None),
        }
    }
}

impl<T: OwnedActor, const N: usize> ActorSlots<T, N> {
    pub fn admit(&mut self, actor: T) -> bool {
        let Some(idx) = self.bindings.slots.iter().position(Option::is_none) else {
            return false;
        };
        if !self.bindings.admit(actor.wire_id(), actor.owner_session()) {
            return false;
        }
        self.values[idx] = Some(actor);
        true
    }

    pub fn first(&self) -> Option<&T> {
        self.values.iter().flatten().next()
    }

    pub fn first_mut(&mut self) -> Option<&mut T> {
        self.values.iter_mut().flatten().next()
    }

    pub fn take_first(&mut self) -> Option<T> {
        self.values.iter_mut().find(|value| value.is_some())?.take()
    }

    pub fn get_mut(&mut self, wire_id: i32) -> Option<&mut T> {
        let idx = self
            .bindings
            .slots
            .iter()
            .position(|binding| binding.is_some_and(|binding| binding.wire_id.get() == wire_id))?;
        let actor = self.values[idx].as_mut()?;
        self.bindings
            .matches(wire_id, actor.owner_session())
            .then_some(actor)
    }

    pub fn restore(&mut self, actor: T) -> Result<(), T> {
        let Some(idx) = self.bindings.slots.iter().position(|binding| {
            binding.is_some_and(|binding| {
                binding.wire_id.get() == actor.wire_id() && binding.owner_session == actor.owner_session()
            })
        }) else {
            return Err(actor);
        };
        if self.values[idx].is_some() {
            return Err(actor);
        }
        self.values[idx] = Some(actor);
        Ok(())
    }

    pub fn retire_taken(&mut self, actor: &T) -> bool {
        let Some(idx) = self
            .bindings
            .slots
            .iter()
            .position(|binding| binding.is_some_and(|binding| binding.wire_id.get() == actor.wire_id()))
        else {
            return false;
        };
        self.values[idx].is_none() && self.bindings.retire(actor.wire_id(), actor.owner_session())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq, Eq)]
    struct MockActor(i32, u64, u8);

    impl OwnedActor for MockActor {
        fn wire_id(&self) -> i32 {
            self.0
        }
        fn owner_session(&self) -> u64 {
            self.1
        }
    }

    #[test]
    fn leased_actor_slot_hides_old_input_and_restores_only_exact_owner() {
        let mut slots = ActorSlots::<MockActor, 1>::default();
        assert!(slots.admit(MockActor(100, 7, 0)));
        slots.get_mut(100).unwrap().2 = 4;
        let actor = slots.take_first().unwrap();
        assert!(slots.get_mut(100).is_none());
        assert!(!slots.admit(MockActor(101, 9, 0)));
        assert_eq!(slots.restore(MockActor(100, 9, 0)), Err(MockActor(100, 9, 0)));
        assert!(!slots.retire_taken(&MockActor(100, 9, 0)));
        slots.restore(actor).unwrap();
        assert_eq!(slots.first(), Some(&MockActor(100, 7, 4)));
        slots.first_mut().unwrap().2 = 8;
        let retired = slots.take_first().unwrap();
        assert!(slots.retire_taken(&retired));
        assert!(slots.admit(MockActor(101, 9, 0)));
        assert!(slots.restore(retired).is_err());
        assert_eq!(slots.first(), Some(&MockActor(101, 9, 0)));
    }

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
