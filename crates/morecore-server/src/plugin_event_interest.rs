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
    /// Exact handler signatures supported by the offline J0 interest adapter.
    /// Class identity, listener eligibility, and dispatch thread are not inferred here.
    fn from_java_handler_descriptor(descriptor: &str) -> Option<Self> {
        match descriptor {
            "(Lorg/bukkit/event/player/PlayerJoinEvent;)V" => Some(Self::Join),
            "(Lorg/bukkit/event/player/PlayerQuitEvent;)V" => Some(Self::Quit),
            "(Lorg/bukkit/event/player/AsyncPlayerChatEvent;)V" => Some(Self::Chat),
            "(Lorg/bukkit/event/block/BlockPlaceEvent;)V" => Some(Self::BlockPlace),
            _ => None,
        }
    }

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

    /// Rebuild the interest snapshot from enabled, validated Java handler signatures.
    /// Unsupported signatures never arm an event. This adapter does not register listeners.
    pub fn publish_java_listener_descriptors<'a>(&self, enabled: impl IntoIterator<Item = &'a str>) {
        let mask = enabled
            .into_iter()
            .filter_map(EventKind::from_java_handler_descriptor)
            .fold(0, |mask, event| mask | event.bit());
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
    fn java_handler_descriptors_replace_and_revoke_exact_interest() {
        let interest = EventInterest::default();
        for (sample, expected) in [
            ("(Lorg/bukkit/event/player/PlayerJoinEvent;)V", Join),
            ("(Lorg/bukkit/event/player/PlayerQuitEvent;)V", Quit),
            ("(Lorg/bukkit/event/player/AsyncPlayerChatEvent;)V", Chat),
            ("(Lorg/bukkit/event/block/BlockPlaceEvent;)V", BlockPlace),
        ] {
            interest.publish_java_listener_descriptors([
                "(Lorg/bukkit/event/Event;)V",
                "(Lorg/bukkit/event/player/PlayerChatEvent;)V",
                "(Lio/papermc/paper/event/player/AsyncChatEvent;)V",
                "(Lfixture/BlockPlaceEvent;)V",
                "(Lorg/bukkit/event/block/BlockPlaceEvent;)Z",
                "([Lorg/bukkit/event/block/BlockPlaceEvent;)V",
                "(Lorg/bukkit/event/player/PlayerJoinEvent;I)V",
                sample,
                sample,
            ]);
            for event in [Join, Quit, Chat, BlockPlace] {
                assert_eq!(
                    interest.if_interested(event, || event),
                    (event == expected).then_some(expected),
                );
            }
        }
        interest.publish_java_listener_descriptors([]);
        assert_eq!(
            interest.if_interested(BlockPlace, || panic!("revoked")),
            None::<()>
        );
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
