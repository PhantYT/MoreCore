//! Shared admission for observer rise/fall debt; both edges own one ticket.
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const LIMIT: usize = 64;

/// Clone only the admission handle across regions and dimensions of one Game.
#[derive(Clone, Default)]
pub(in crate::game) struct PulseBudget(Arc<AtomicUsize>);

/// The region moves this with its pulse and chunk pin; it cannot clone it.
pub(in crate::game) struct PulseTicket(PulseBudget);

impl PulseBudget {
    pub(in crate::game) fn acquire(&self) -> Option<PulseTicket> {
        let mut count = self.0.load(Ordering::Relaxed);
        while count < LIMIT {
            match self
                .0
                .compare_exchange_weak(count, count + 1, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Some(PulseTicket(self.clone())),
                Err(actual) => count = actual,
            }
        }
        None
    }
}

impl Drop for PulseTicket {
    fn drop(&mut self) {
        let before = self.0.0.fetch_sub(1, Ordering::Relaxed);
        debug_assert!(before > 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_admission_caps_across_regions_and_keeps_moved_debt() {
        let budget = PulseBudget::default();
        let mut regions = std::thread::scope(|scope| {
            (0..8)
                .map(|_| {
                    let budget = budget.clone();
                    scope.spawn(move || (0..64).filter_map(|_| budget.acquire()).collect::<Vec<_>>())
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|join| join.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(regions.iter().map(Vec::len).sum::<usize>(), LIMIT);
        assert!(budget.acquire().is_none());
        let index = regions.iter().position(|v| !v.is_empty()).unwrap();
        let debt = regions[index].pop().unwrap();
        // Moving an admitted observer to another owner cannot free its slot.
        regions[(index + 1) % 8].push(debt);
        assert!(budget.acquire().is_none());
        drop(regions[(index + 1) % 8].pop().unwrap());
        let replacement = budget.acquire().unwrap();
        assert!(budget.acquire().is_none());
        drop(regions);
        drop(replacement);
        assert_eq!(budget.0.load(Ordering::Relaxed), 0);
    }
}
