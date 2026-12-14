//! Fast, read-only listener interest hint for future bridge event points.
//! The dispatcher must still revalidate ownership and registrations.
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventKind {
    Join,
    Quit,
    Chat,
    BlockPlace,
}

impl EventKind {
    fn bit(self) -> u8 {
        match self {
            Self::Join => 1,
            Self::Quit => 2,
            Self::Chat => 4,
            Self::BlockPlace => 8,
        }
    }
}

#[derive(Default)]
pub struct EventInterest(AtomicU8);

impl EventInterest {
    /// Replace the entire snapshot. The future coordinator must publish only
    /// after enabled registrations are installed, at an agreed tick barrier.
    pub fn publish(&self, events: &[EventKind]) {
        let mask = events.iter().fold(0, |mask, event| mask | event.bit());
        self.0.store(mask, Ordering::Release);
    }

    /// No lock, allocation, or JVM call. A true hint is not authorization.
    pub fn might_dispatch(&self, event: EventKind) -> bool {
        self.0.load(Ordering::Acquire) & event.bit() != 0
    }

    /// The callback is lazy: an empty or unrelated snapshot never invokes it.
    /// The closure still owns dispatch admission and is never retained.
    pub fn if_interested<T>(&self, event: EventKind, dispatch: impl FnOnce() -> T) -> Option<T> {
        self.might_dispatch(event).then(dispatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EventKind::*;

    #[test]
    fn unrelated_or_revoked_masks_do_not_enter_dispatch() {
        let mask = EventInterest::default();
        assert_eq!(mask.if_interested::<u8>(Chat, || panic!("empty interest")), None);
        mask.publish(&[Join, Chat, Chat]);
        assert_eq!(mask.if_interested(Chat, || 23), Some(23));
        assert_eq!(
            mask.if_interested::<u8>(Quit, || panic!("unrelated interest")),
            None
        );
        mask.publish(&[BlockPlace]);
        assert!(!mask.might_dispatch(Join));
        assert!(!mask.might_dispatch(Chat));
        assert!(mask.might_dispatch(BlockPlace));
        mask.publish(&[]);
        assert!(!mask.might_dispatch(BlockPlace));
    }

    #[test]
    fn another_worker_observes_replacement_and_revocation_at_barriers() {
        use std::{sync::Barrier, thread};

        let interest = EventInterest::default();
        let phase = Barrier::new(2);
        // Capture owned observations first so an assertion cannot strand a peer.
        let (installed, removed) = thread::scope(|scope| {
            let other = scope.spawn(|| {
                phase.wait();
                let first = interest.might_dispatch(Chat);
                phase.wait();
                phase.wait();
                (first, interest.might_dispatch(Chat))
            });
            interest.publish(&[Chat]);
            phase.wait();
            phase.wait();
            interest.publish(&[]);
            phase.wait();
            other.join().unwrap()
        });
        assert!(installed);
        assert!(!removed);
    }
}
