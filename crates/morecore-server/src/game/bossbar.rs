//! Bounded, volatile boss bars. IDs refer only to explicitly assigned live sessions.

use std::collections::{BTreeMap, BTreeSet};

use morecore_protocol::packets::boss::{BossColor, BossOverlay};
use morecore_text::Text;
use morecore_types::Identifier;

use super::PlayerId;

pub(super) const COLORS: &[(&str, BossColor)] = &[
    ("pink", BossColor::Pink),
    ("blue", BossColor::Blue),
    ("red", BossColor::Red),
    ("green", BossColor::Green),
    ("yellow", BossColor::Yellow),
    ("purple", BossColor::Purple),
    ("white", BossColor::White),
];

pub(super) const STYLES: &[(&str, BossOverlay)] = &[
    ("progress", BossOverlay::Progress),
    ("notched_6", BossOverlay::Notched6),
    ("notched_10", BossOverlay::Notched10),
    ("notched_12", BossOverlay::Notched12),
    ("notched_20", BossOverlay::Notched20),
];

pub(super) const QUERIES: &[&str] = &["value", "max", "visible", "players"];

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
    value: u32,
    maximum: u32,
    color: BossColor,
    overlay: BossOverlay,
    visible: bool,
    viewers: BTreeSet<PlayerId>,
}

pub(super) struct Changes {
    pub uuid: u128,
    pub title: Option<Text>,
    pub progress: f32,
    pub color: BossColor,
    pub overlay: BossOverlay,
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
    InvalidValue,
}

#[derive(Debug)]
pub(super) enum Update {
    Title {
        uuid: u128,
        viewers: Vec<PlayerId>,
        title: Box<Text>,
    },
    Progress {
        uuid: u128,
        viewers: Vec<PlayerId>,
        progress: f32,
    },
    Style {
        uuid: u128,
        viewers: Vec<PlayerId>,
        color: BossColor,
        overlay: BossOverlay,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Summary {
    pub value: u32,
    pub maximum: u32,
    pub visible: bool,
    pub assigned: usize,
}

impl Bar {
    fn progress(&self) -> f32 {
        self.value.min(self.maximum) as f32 / self.maximum as f32
    }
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
                value: 0,
                maximum: 100,
                color: BossColor::White,
                overlay: BossOverlay::Progress,
                visible: true,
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
        let add = if bar.visible {
            next.difference(&bar.viewers).copied().collect()
        } else {
            Vec::new()
        };
        let remove = if bar.visible {
            bar.viewers.difference(&next).copied().collect()
        } else {
            Vec::new()
        };
        bar.viewers = next;
        Ok(Changes {
            uuid: bar.uuid,
            title: (!add.is_empty()).then(|| bar.title.clone()),
            progress: bar.progress(),
            color: bar.color,
            overlay: bar.overlay,
            add,
            remove,
        })
    }

    pub(super) fn set_title(&mut self, id: &Identifier, title: Text) -> Result<Option<Update>, Error> {
        let bar = self.bars.get_mut(id).ok_or(Error::NotFound)?;
        if bar.title == title {
            return Ok(None);
        }
        bar.title = title;
        Ok((bar.visible && !bar.viewers.is_empty()).then(|| Update::Title {
            uuid: bar.uuid,
            viewers: bar.viewers.iter().copied().collect(),
            title: Box::new(bar.title.clone()),
        }))
    }

    pub(super) fn set_progress_bound(
        &mut self,
        id: &Identifier,
        next: u32,
        update_maximum: bool,
    ) -> Result<Option<Update>, Error> {
        if next > i32::MAX as u32 || (update_maximum && next == 0) {
            return Err(Error::InvalidValue);
        }
        let bar = self.bars.get_mut(id).ok_or(Error::NotFound)?;
        let before = bar.progress();
        if update_maximum {
            bar.maximum = next;
        } else {
            bar.value = next;
        }
        let progress = bar.progress();
        Ok(
            (bar.visible && !bar.viewers.is_empty() && progress != before).then(|| Update::Progress {
                uuid: bar.uuid,
                viewers: bar.viewers.iter().copied().collect(),
                progress,
            }),
        )
    }

    pub(super) fn set_style(
        &mut self,
        id: &Identifier,
        color: Option<BossColor>,
        overlay: Option<BossOverlay>,
    ) -> Result<Option<Update>, Error> {
        let bar = self.bars.get_mut(id).ok_or(Error::NotFound)?;
        let old = (bar.color, bar.overlay);
        bar.color = color.unwrap_or(bar.color);
        bar.overlay = overlay.unwrap_or(bar.overlay);
        Ok(
            (bar.visible && !bar.viewers.is_empty() && old != (bar.color, bar.overlay)).then(|| {
                Update::Style {
                    uuid: bar.uuid,
                    viewers: bar.viewers.iter().copied().collect(),
                    color: bar.color,
                    overlay: bar.overlay,
                }
            }),
        )
    }

    pub(super) fn set_visible(&mut self, id: &Identifier, visible: bool) -> Result<Changes, Error> {
        let bar = self.bars.get_mut(id).ok_or(Error::NotFound)?;
        let mut add = Vec::new();
        let mut remove = Vec::new();
        if bar.visible != visible {
            bar.visible = visible;
            if visible {
                add.extend(bar.viewers.iter().copied());
            } else {
                remove.extend(bar.viewers.iter().copied());
            }
        }
        Ok(Changes {
            uuid: bar.uuid,
            title: (!add.is_empty()).then(|| bar.title.clone()),
            progress: bar.progress(),
            color: bar.color,
            overlay: bar.overlay,
            add,
            remove,
        })
    }

    pub(super) fn summary(&self, id: &Identifier) -> Result<Summary, Error> {
        let bar = self.bars.get(id).ok_or(Error::NotFound)?;
        Ok(Summary {
            value: bar.value,
            maximum: bar.maximum,
            visible: bar.visible,
            assigned: bar.viewers.len(),
        })
    }

    pub(super) fn viewer_ids(&self, id: &Identifier) -> Option<impl Iterator<Item = PlayerId> + '_> {
        Some(self.bars.get(id)?.viewers.iter().copied())
    }

    pub(super) fn remove(&mut self, id: &Identifier) -> Result<Changes, Error> {
        let bar = self.bars.remove(id).ok_or(Error::NotFound)?;
        Ok(Changes {
            uuid: bar.uuid,
            title: None,
            progress: 0.0,
            color: bar.color,
            overlay: bar.overlay,
            add: Vec::new(),
            remove: if bar.visible {
                bar.viewers.into_iter().collect()
            } else {
                Vec::new()
            },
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
    #[test]
    fn boss_hidden_updates_flow_into_add_and_visible_updates_target_current_viewers() {
        let mut bars = BossBars::default();
        let k = id("test:bar");
        bars.create(k.clone(), Text::literal("old")).unwrap();
        assert!(bars.set_title(&k, Text::literal("new")).unwrap().is_none());
        assert!(bars.set_progress_bound(&k, 50, false).unwrap().is_none());
        let add = bars.assign(&k, [20, 10]).unwrap();
        assert_eq!(add.title.unwrap().to_plain(), "new");
        assert_eq!(add.progress, 0.5);
        let renamed = bars.set_title(&k, Text::literal("again")).unwrap().unwrap();
        assert!(matches!(renamed,Update::Title{uuid,viewers,title}
            if uuid==add.uuid && viewers==[10,20] && title.to_plain()=="again"));
        assert!(bars.set_title(&k, Text::literal("again")).unwrap().is_none());
        bars.forget_viewer(20);
        for attack in [0, u32::MAX] {
            assert_eq!(
                bars.set_progress_bound(&k, attack, true).err(),
                Some(Error::InvalidValue)
            );
        }
        let progress = bars.set_progress_bound(&k, 25, true).unwrap().unwrap();
        assert!(matches!(progress,Update::Progress{uuid,viewers,progress}
            if uuid==add.uuid && viewers==[10] && progress==1.0));
        assert!(bars.set_progress_bound(&k, 1000, false).unwrap().is_none());
        assert_eq!(bars.assign(&k, [10, 20]).unwrap().progress, 1.0);
    }
    #[test]
    fn boss_hidden_assignments_are_kept_but_only_show_emits_current_add() {
        let mut bars = BossBars::default();
        let k = id("test:bar");
        bars.create(k.clone(), Text::literal("old")).unwrap();
        let initial = bars.assign(&k, [20, 10]).unwrap();
        let style = bars
            .set_style(&k, Some(BossColor::Blue), Some(BossOverlay::Notched12))
            .unwrap()
            .unwrap();
        assert!(
            matches!(style, Update::Style {uuid,viewers,color:BossColor::Blue,overlay:BossOverlay::Notched12}
            if uuid==initial.uuid && viewers==[10,20])
        );
        assert!(bars.set_style(&k, Some(BossColor::Blue), None).unwrap().is_none());
        let hide = bars.set_visible(&k, false).unwrap();
        assert_eq!(hide.remove, [10, 20]);
        assert!(bars.set_visible(&k, false).unwrap().remove.is_empty());
        assert!(bars.set_style(&k, Some(BossColor::Red), None).unwrap().is_none());
        assert!(bars.set_title(&k, Text::literal("latest")).unwrap().is_none());
        assert!(bars.set_progress_bound(&k, 25, false).unwrap().is_none());
        let invisible = bars.assign(&k, [30, 20]).unwrap();
        assert!(invisible.add.is_empty() && invisible.remove.is_empty() && invisible.title.is_none());
        bars.forget_viewer(20);
        assert_eq!(bars.viewer_ids(&k).unwrap().collect::<Vec<_>>(), [30]);
        assert_eq!(
            bars.summary(&k).unwrap(),
            Summary {
                value: 25,
                maximum: 100,
                visible: false,
                assigned: 1
            }
        );
        let show = bars.set_visible(&k, true).unwrap();
        assert_eq!(show.uuid, initial.uuid);
        assert_eq!(show.add, [30]);
        assert_eq!(show.title.unwrap().to_plain(), "latest");
        assert_eq!(show.progress, 0.25);
        assert_eq!(show.color, BossColor::Red);
        assert_eq!(show.overlay, BossOverlay::Notched12);
        assert!(bars.set_visible(&k, true).unwrap().add.is_empty());
        bars.set_visible(&k, false).unwrap();
        assert!(bars.remove(&k).unwrap().remove.is_empty());
    }
}
