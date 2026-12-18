//! Bounded host-call lease for a future bridge. No JNI, I/O, or game dispatch.
use std::sync::atomic::{AtomicI64, Ordering};

// Generations identify one callback attempt across this process, even
// when separate coordinators are active. They are not credentials.
static NEWEST_GENERATION: AtomicI64 = AtomicI64::new(1_i64 << 32);

fn next_generation(sequence: &AtomicI64) -> Option<i64> {
    let mut previous = sequence.load(Ordering::Relaxed);
    loop {
        let next = previous.checked_add(1)?;
        match sequence.compare_exchange_weak(previous, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Some(next),
            Err(actual) => previous = actual,
        }
    }
}

pub struct HostScope {
    generation: i64,
    active: Option<(u32, u8)>,
}

/// One callback's borrowed lease. The host owns it and lends only a reference.
pub struct HostLease<'a> {
    scope: &'a mut HostScope,
    owner: u32,
    generation: i64,
}

impl HostLease<'_> {
    pub fn generation(&self) -> i64 {
        self.generation
    }

    pub fn consume(&mut self) -> bool {
        self.scope.consume(self.owner, self.generation)
    }
}

impl Drop for HostLease<'_> {
    fn drop(&mut self) {
        let _ = self.scope.end(self.owner, self.generation);
    }
}

impl HostScope {
    pub const fn new() -> Self {
        Self {
            generation: 0,
            active: None,
        }
    }

    /// Close the lease on all callback exits, including an unwinding panic.
    pub fn with_lease<R>(&mut self, owner: u32, call: impl FnOnce(&mut HostLease<'_>) -> R) -> Option<R> {
        let generation = self.begin(owner)?;
        let mut lease = HostLease {
            scope: self,
            owner,
            generation,
        };
        Some(call(&mut lease))
    }

    pub fn begin(&mut self, owner: u32) -> Option<i64> {
        if self.active.is_some() {
            return None;
        }
        self.generation = next_generation(&NEWEST_GENERATION)?;
        self.active = Some((owner, 2));
        Some(self.generation)
    }

    pub fn consume(&mut self, owner: u32, generation: i64) -> bool {
        if generation != self.generation {
            return false;
        }
        self.active.as_mut().is_some_and(|(active_owner, budget)| {
            if *active_owner != owner || *budget == 0 {
                return false;
            }
            *budget -= 1;
            true
        })
    }

    pub fn end(&mut self, owner: u32, generation: i64) -> bool {
        if generation != self.generation
            || !self.active.is_some_and(|(active_owner, _)| active_owner == owner)
        {
            return false;
        }
        self.active = None;
        true
    }
}

impl Default for HostScope {
    fn default() -> Self {
        Self::new()
    }
}

/// Bounded host-owned service registrations for a future ServicesManager
/// adapter. Tokens represent already validated Java class and provider identity,
/// not names, Java objects, or permission to call into a JVM.
pub mod services {
    use super::{NEWEST_GENERATION, next_generation};
    use std::{collections::BTreeMap, num::NonZeroU64};

    const MAX_OWNERS: usize = 64;
    const MAX_SERVICES: usize = 256;

    #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
    pub enum Priority {
        Lowest,
        Low,
        Normal,
        High,
        Highest,
    }

    /// The bridge owns this value for one enabled plugin generation.
    #[derive(Debug, Eq, PartialEq)]
    pub struct Owner {
        slot: NonZeroU64,
        generation: i64,
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct Registration {
        generation: i64,
        serial: i64,
        service_type: NonZeroU64,
        provider: NonZeroU64,
        priority: Priority,
    }

    impl Registration {
        pub fn provider(self) -> NonZeroU64 {
            self.provider
        }
    }

    #[derive(Default)]
    pub struct Registry {
        owners: BTreeMap<NonZeroU64, i64>,
        entries: Vec<Registration>,
    }

    impl Registry {
        pub fn admit_owner(&mut self, slot: NonZeroU64) -> Option<Owner> {
            if self.owners.len() >= MAX_OWNERS || self.owners.contains_key(&slot) {
                return None;
            }
            let generation = next_generation(&NEWEST_GENERATION)?;
            self.owners.insert(slot, generation);
            Some(Owner { slot, generation })
        }

        fn admits(&self, owner: &Owner) -> bool {
            self.owners.get(&owner.slot) == Some(&owner.generation)
        }

        pub fn register(
            &mut self,
            owner: &Owner,
            service_type: NonZeroU64,
            provider: NonZeroU64,
            priority: Priority,
        ) -> Option<Registration> {
            if !self.admits(owner)
                || self.entries.len() >= MAX_SERVICES
                || self.entries.iter().any(|entry| {
                    entry.generation == owner.generation
                        && entry.service_type == service_type
                        && entry.provider == provider
                })
            {
                return None;
            }
            let registration = Registration {
                generation: owner.generation,
                serial: next_generation(&NEWEST_GENERATION)?,
                service_type,
                provider,
                priority,
            };
            self.entries.push(registration);
            Some(registration)
        }

        /// Higher priority wins. A tie keeps the earliest registration.
        pub fn preferred(&self, service_type: NonZeroU64) -> Option<Registration> {
            self.entries
                .iter()
                .rev()
                .filter(|entry| entry.service_type == service_type)
                .max_by_key(|entry| entry.priority)
                .copied()
        }

        /// A host holding a cached result can reject it after unregister/retire.
        pub fn is_current(&self, registration: Registration) -> bool {
            self.entries.contains(&registration)
        }

        pub fn unregister(&mut self, owner: &Owner, registration: Registration) -> bool {
            if owner.generation != registration.generation || !self.admits(owner) {
                return false;
            }
            let Some(index) = self.entries.iter().position(|entry| *entry == registration) else {
                return false;
            };
            self.entries.remove(index);
            true
        }

        /// Call before running plugin teardown so lookups cannot invoke old providers.
        pub fn retire(&mut self, owner: &Owner) -> bool {
            if !self.admits(owner) {
                return false;
            }
            self.owners.remove(&owner.slot);
            self.entries.retain(|entry| entry.generation != owner.generation);
            true
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn id(value: u64) -> NonZeroU64 {
            NonZeroU64::new(value).unwrap()
        }

        #[test]
        fn service_resolution_preserves_priority_and_revokes_retired_owner() {
            let mut registry = Registry::default();
            let first = registry.admit_owner(id(1)).unwrap();
            let second = registry.admit_owner(id(2)).unwrap();
            assert!(registry.admit_owner(id(1)).is_none());
            let economy = id(20);
            let foreign_class = id(21);
            let fallback = registry
                .register(&second, economy, id(100), Priority::Normal)
                .unwrap();
            let selected = registry
                .register(&first, economy, id(101), Priority::High)
                .unwrap();
            let tie = registry
                .register(&second, economy, id(102), Priority::High)
                .unwrap();
            assert!(
                registry
                    .register(&first, economy, id(101), Priority::Highest)
                    .is_none()
            );
            assert_eq!(registry.preferred(economy), Some(selected));
            assert_eq!(registry.preferred(foreign_class), None);
            assert!(!registry.unregister(&second, selected));
            assert!(registry.retire(&first));
            assert!(!registry.is_current(selected));
            assert_eq!(registry.preferred(economy), Some(tie));
            assert!(registry.unregister(&second, tie));
            assert_eq!(registry.preferred(economy), Some(fallback));
            let same_provider = registry
                .register(&second, economy, id(102), Priority::High)
                .unwrap();
            assert_ne!(same_provider, tie);
            assert!(!registry.is_current(tie));
            assert!(!registry.unregister(&second, tie));
            assert!(registry.unregister(&second, same_provider));
            let replacement = registry.admit_owner(id(1)).unwrap();
            let incoming = registry
                .register(&replacement, economy, id(101), Priority::High)
                .unwrap();
            assert_ne!(selected, incoming);
            assert!(!registry.retire(&first));
            assert!(!registry.is_current(selected));
            assert_eq!(registry.preferred(economy).unwrap().provider(), id(101));
            assert!(
                Registry::default()
                    .register(&replacement, economy, id(101), Priority::High)
                    .is_none()
            );
        }

        #[test]
        fn service_registry_bounds_release_capacity() {
            let mut registry = Registry::default();
            let mut owners = Vec::new();
            for index in 1..=MAX_OWNERS as u64 {
                owners.push(registry.admit_owner(id(index)).unwrap());
            }
            assert!(registry.admit_owner(id(999)).is_none());
            for index in 1..=MAX_SERVICES as u64 {
                assert!(
                    registry
                        .register(&owners[0], id(1), id(index), Priority::Low)
                        .is_some()
                );
            }
            assert!(
                registry
                    .register(&owners[1], id(1), id(999), Priority::Low)
                    .is_none()
            );
            assert!(registry.retire(&owners[0]));
            assert!(registry.admit_owner(id(999)).is_some());
            assert!(
                registry
                    .register(&owners[1], id(1), id(999), Priority::Low)
                    .is_some()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_scope_rejects_generation_overflow_and_keeps_instance_state_independent() {
        let mut left = HostScope::new();
        let mut right = HostScope::new();
        let (generation, other) = std::thread::scope(|scope| {
            let first = scope.spawn(|| left.begin(3).unwrap());
            let second = scope.spawn(|| right.begin(3).unwrap());
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_ne!(generation, other);
        assert!(!right.consume(3, generation));
        assert!(!left.end(3, other));
        assert!(left.consume(3, generation));
        assert!(left.end(3, generation));
        assert!(right.consume(3, other));
        assert!(right.end(3, other));

        let local = AtomicI64::new(i64::MAX - 1);
        assert_eq!(next_generation(&local), Some(i64::MAX));
        assert_eq!(next_generation(&local), None);
        assert_eq!(next_generation(&local), None);
    }
}
