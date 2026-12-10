//! Bounded, volatile boss bars. IDs refer only to explicitly assigned live sessions.

use std::collections::{BTreeMap, BTreeSet};

use morecore_text::Text;
use morecore_types::Identifier;

use super::PlayerId;

const MAX_BARS: usize = 32;
pub(super) const MAX_RECIPIENTS: usize = 256;
const UUID_NAMESPACE: u128 = 0x6d6f_7265_636f_4000_8000_0000_0000_0000;

#[derive(Default)]
pub(super) struct BossBars {
    bars: BTreeMap<Identifier, Bar>,
    serial: u32,
}

struct Bar {
    uuid: u128,
    title: Text,
    viewers: BTreeSet<PlayerId>,
}

pub(super) struct Changes {
    pub uuid: u128,
    pub title: Option<Text>,
    pub add: Vec<PlayerId>,
    pub remove: Vec<PlayerId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Error {
    AlreadyExists,
    TooManyBars,
    NotFound,
    TooManyViewers,
    IdSpaceExhausted,
}

impl BossBars {
    pub(super) fn create(&mut self, id: Identifier, title: Text) -> Result<(), Error> {
        if self.bars.contains_key(&id) {
            return Err(Error::AlreadyExists);
        }
        if self.bars.len() >= MAX_BARS {
            return Err(Error::TooManyBars);
        }
        self.serial = self.serial.checked_add(1).ok_or(Error::IdSpaceExhausted)?;
        self.bars.insert(
            id,
            Bar {
                uuid: UUID_NAMESPACE | u128::from(self.serial),
                title,
                viewers: BTreeSet::new(),
            },
        );
        Ok(())
    }

    pub(super) fn assign(
        &mut self,
        id: &Identifier,
        candidates: impl IntoIterator<Item = PlayerId>,
    ) -> Result<Changes, Error> {
        let bar = self.bars.get_mut(id).ok_or(Error::NotFound)?;
        let mut next = BTreeSet::new();
        for viewer in candidates {
            next.insert(viewer);
            if next.len() > MAX_RECIPIENTS {
                return Err(Error::TooManyViewers);
            }
        }
        let add: Vec<PlayerId> = next.difference(&bar.viewers).copied().collect();
        let remove = bar.viewers.difference(&next).copied().collect();
        bar.viewers = next;
        Ok(Changes {
            uuid: bar.uuid,
            title: (!add.is_empty()).then(|| bar.title.clone()),
            add,
            remove,
        })
    }

    pub(super) fn remove(&mut self, id: &Identifier) -> Result<Changes, Error> {
        let bar = self.bars.remove(id).ok_or(Error::NotFound)?;
        Ok(Changes {
            uuid: bar.uuid,
            title: None,
            add: Vec::new(),
            remove: bar.viewers.into_iter().collect(),
        })
    }

    pub(super) fn forget_viewer(&mut self, player: PlayerId) {
        for bar in self.bars.values_mut() {
            bar.viewers.remove(&player);
        }
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &Identifier> {
        self.bars.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> Identifier {
        Identifier::parse(s).unwrap()
    }

    #[test]
    fn boss_assignment_changes_only_added_removed_and_current_live_sessions() {
        let mut bars = BossBars::default();
        assert_eq!(bars.ids().count(), 0);
        let id = id("test:bar");
        bars.create(id.clone(), Text::literal("test")).unwrap();
        let a = bars.assign(&id, [30, 10, 10]).unwrap();
        assert_eq!(a.add, [10, 30]);
        assert!(a.remove.is_empty());
        assert_eq!(a.title.unwrap().to_plain(), "test");
        let b = bars.assign(&id, [30, 20]).unwrap();
        assert_eq!(b.uuid, a.uuid);
        assert_eq!(b.remove, [10]);
        assert_eq!(b.add, [20]);
        let c = bars.assign(&id, [20, 30]).unwrap();
        assert!(c.title.is_none() && c.add.is_empty() && c.remove.is_empty());
        bars.forget_viewer(30);
        assert_eq!(bars.remove(&id).unwrap().remove, [20]);
        assert_eq!(bars.ids().count(), 0);
        bars.create(id.clone(), Text::literal("new")).unwrap();
        assert_ne!(bars.assign(&id, [10]).unwrap().uuid, a.uuid);
    }

    #[test]
    fn boss_assignment_overflow_preserves_previous_viewers() {
        let mut bars = BossBars::default();
        let bar = id("test:bar");
        bars.create(bar.clone(), Text::literal("test")).unwrap();
        bars.assign(&bar, [7]).unwrap();
        assert_eq!(
            bars.assign(&bar, 0..MAX_RECIPIENTS as PlayerId + 1).err(),
            Some(Error::TooManyViewers)
        );
        assert_eq!(bars.remove(&bar).unwrap().remove, [7]);
        for n in 0..MAX_BARS {
            bars.create(id(&format!("bar{n}")), Text::literal("test"))
                .unwrap();
        }
        assert_eq!(
            bars.create(bar, Text::literal("overflow")),
            Err(Error::TooManyBars)
        );
    }
}
