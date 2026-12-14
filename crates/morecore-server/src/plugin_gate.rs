//! Pure bookkeeping for the future non-Folia plugin coordinator.
//!
//! The caller owns this state on its coordinator. It does not park threads,
//! own game state or call Java. IDs are stable coordinator-assigned actors.
use std::collections::VecDeque;

const MAX_PENDING: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Actor(pub u32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Admission {
    Acquired,
    Queued,
    QueueFull,
    ReentryLimit,
    GenerationLimit,
}

#[derive(Default)]
pub struct PluginGate {
    owner: Option<(Actor, u32)>,
    generation: u64,
    pending: VecDeque<Actor>,
}

impl PluginGate {
    /// Acquire directly, reenter as the current owner, or enqueue once.
    /// After final release, only the head can acquire. The coordinator must
    /// retry the head or cancel its request; no ownership transfers implicitly.
    pub fn enter(&mut self, actor: Actor) -> Admission {
        if let Some((owner, depth)) = self.owner.as_mut() {
            if *owner == actor {
                let Some(next) = depth.checked_add(1) else {
                    return Admission::ReentryLimit;
                };
                *depth = next;
                return Admission::Acquired;
            }
        } else if self.pending.front().is_none_or(|head| *head == actor) {
            let Some(generation) = self.generation.checked_add(1) else {
                return Admission::GenerationLimit;
            };
            self.generation = generation;
            if !self.pending.is_empty() {
                self.pending.pop_front();
            }
            self.owner = Some((actor, 1));
            return Admission::Acquired;
        }
        if self.pending.contains(&actor) {
            Admission::Queued
        } else if self.pending.len() == MAX_PENDING {
            Admission::QueueFull
        } else {
            self.pending.push_back(actor);
            Admission::Queued
        }
    }

    /// Release one level. A non-owner cannot advance or reset the queue.
    pub fn leave(&mut self, actor: Actor) -> bool {
        let Some((owner, depth)) = self.owner.as_mut() else {
            return false;
        };
        if *owner != actor {
            return false;
        }
        *depth -= 1;
        if *depth == 0 {
            self.owner = None;
        }
        true
    }

    /// Cancel only an explicitly queued request, never active ownership.
    pub fn cancel(&mut self, actor: Actor) -> bool {
        let Some(i) = self.pending.iter().position(|&id| id == actor) else {
            return false;
        };
        self.pending.remove(i);
        true
    }

    pub fn owner(&self) -> Option<Actor> {
        self.owner.map(|(actor, _)| actor)
    }

    /// Reentry keeps its original generation; final leave invalidates it.
    pub fn generation_for(&self, actor: Actor) -> Option<u64> {
        (self.owner() == Some(actor)).then_some(self.generation)
    }

    /// The next eligible actor if the gate is idle.
    pub fn ready(&self) -> Option<Actor> {
        if self.owner.is_some() {
            None
        } else {
            self.pending.front().copied()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Actor, Admission::*, MAX_PENDING, PluginGate};

    #[test]
    fn reentry_releases_only_at_final_depth_and_fifo_cannot_be_bypassed() {
        let mut gate = PluginGate::default();
        let [a, b, c] = [Actor(1), Actor(2), Actor(3)];
        assert_eq!(gate.enter(a), Acquired);
        assert_eq!(gate.enter(b), Queued);
        assert_eq!(gate.enter(a), Acquired);
        assert_eq!(gate.enter(c), Queued);
        assert!(!gate.leave(b));
        assert!(gate.leave(a));
        assert_eq!(gate.owner(), Some(a));
        assert_eq!(gate.ready(), None);
        assert!(gate.leave(a));
        assert_eq!(gate.ready(), Some(b));
        assert_eq!(gate.enter(c), Queued);
        assert_eq!(gate.enter(b), Acquired);
        assert!(gate.leave(b));
        assert_eq!(gate.enter(c), Acquired);
    }

    #[test]
    fn cancellation_and_bounded_queue_do_not_reorder_remaining_actors() {
        let mut gate = PluginGate::default();
        assert_eq!(gate.enter(Actor(0)), Acquired);
        for id in 1..=MAX_PENDING as u32 {
            assert_eq!(gate.enter(Actor(id)), Queued);
        }
        assert_eq!(gate.enter(Actor(1)), Queued);
        assert_eq!(gate.enter(Actor(500)), QueueFull);
        assert!(!gate.cancel(Actor(0)));
        assert!(gate.cancel(Actor(1)));
        assert!(gate.leave(Actor(0)));
        assert_eq!(gate.ready(), Some(Actor(2)));
        assert_eq!(gate.enter(Actor(500)), Queued);
        assert_eq!(gate.enter(Actor(2)), Acquired);
    }

    #[test]
    fn reentry_limit_keeps_the_current_owner_and_waiting_order() {
        let mut gate = PluginGate::default();
        assert_eq!(gate.enter(Actor(1)), Acquired);
        assert_eq!(gate.enter(Actor(2)), Queued);
        gate.owner = Some((Actor(1), u32::MAX));
        assert_eq!(gate.enter(Actor(1)), ReentryLimit);
        assert_eq!(gate.owner, Some((Actor(1), u32::MAX)));
        assert_eq!(gate.pending.front(), Some(&Actor(2)));
    }
}
