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
    active: Option<(i32, u8)>,
}

/// One callback's borrowed lease. The host owns it and lends only a reference.
pub struct HostLease<'a> {
    scope: &'a mut HostScope,
    owner: i32,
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
    pub fn with_lease<R>(&mut self, owner: i32, call: impl FnOnce(&mut HostLease<'_>) -> R) -> Option<R> {
        let generation = self.begin(owner)?;
        let mut lease = HostLease {
            scope: self,
            owner,
            generation,
        };
        Some(call(&mut lease))
    }

    pub fn begin(&mut self, owner: i32) -> Option<i64> {
        if owner <= 0 || self.active.is_some() {
            return None;
        }
        self.generation = next_generation(&NEWEST_GENERATION)?;
        self.active = Some((owner, 2));
        Some(self.generation)
    }

    pub fn consume(&mut self, owner: i32, generation: i64) -> bool {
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

    pub fn end(&mut self, owner: i32, generation: i64) -> bool {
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
