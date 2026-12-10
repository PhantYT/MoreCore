//! Per-player deadlines for budgeted periodic checkpoints. No sweep over the player list.

use std::collections::BTreeSet;

use super::PlayerId;

pub(super) const CHECKS_PER_TICK: usize = 8;

#[derive(Default)]
pub(super) struct Autosave {
    pending: BTreeSet<(u64, PlayerId)>,
}

impl Autosave {
    pub fn schedule(&mut self, at: u64, id: PlayerId) {
        self.pending.insert((at, id));
    }

    pub fn cancel(&mut self, at: u64, id: PlayerId) {
        self.pending.remove(&(at, id));
    }

    pub fn take_due(&mut self, now: u64) -> Option<PlayerId> {
        if self.pending.first().is_some_and(|&(at, _)| at <= now) {
            self.pending.pop_first().map(|(_, id)| id)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_earliest_first_and_can_cancel_a_single_session() {
        let mut saves = Autosave::default();
        for (at, id) in [(25, 3), (10, 2), (25, 1), (12, 4)] {
            saves.schedule(at, id);
        }
        saves.cancel(12, 4);
        assert_eq!(saves.take_due(9), None);
        assert_eq!(saves.take_due(24), Some(2));
        assert_eq!(saves.take_due(24), None);
        assert_eq!(saves.take_due(25), Some(1));
        assert_eq!(saves.take_due(25), Some(3));
        assert_eq!(saves.take_due(25), None);
    }
}
