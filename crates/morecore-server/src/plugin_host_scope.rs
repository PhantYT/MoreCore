//! Bounded host-call lease for a future bridge. No JNI, I/O, or game dispatch.
pub struct HostScope {
    generation: i64,
    active: Option<(i32, u8)>,
}

impl HostScope {
    pub const fn new() -> Self {
        Self {
            generation: 1_i64 << 32,
            active: None,
        }
    }

    pub fn begin(&mut self, owner: i32) -> Option<i64> {
        if owner <= 0 || self.active.is_some() {
            return None;
        }
        self.generation = self.generation.checked_add(1)?;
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
        let generation = left.begin(3).unwrap();
        assert!(!right.consume(3, generation));
        assert!(left.consume(3, generation));
        assert!(left.end(3, generation));
        right.generation = i64::MAX;
        assert_eq!(right.begin(10), None);
        assert!(!right.consume(10, i64::MAX));
    }
}
