//! Bounded global dummy objectives. Inactive objectives are never announced.

use std::collections::BTreeMap;

use morecore_protocol::error::EncodeError;
use morecore_protocol::packets::Clientbound;
use morecore_protocol::packets::scoreboard::{
    ObjectiveAction, ScoreDisplay, ScoreObjective, ScoreRender, ScoreSlot,
};
use morecore_text::Text;
use morecore_types::ProtocolVersion;

const MAX_OBJECTIVES: usize = 32;
const MAX_NAME_UNITS: usize = 16;
const SLOTS: [ScoreSlot; 3] = [ScoreSlot::List, ScoreSlot::Sidebar, ScoreSlot::BelowName];

#[derive(Default)]
pub(super) struct Scoreboard {
    objectives: BTreeMap<String, Text>,
    slots: [Option<String>; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Error {
    InvalidName,
    Exists,
    TooManyObjectives,
    NotFound,
}

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Track {
        name: String,
        title: Box<Text>,
    },
    Display {
        slot: ScoreSlot,
        objective: Option<String>,
    },
    Untrack {
        name: String,
    },
}

pub(super) struct Wire<'a>(pub(super) &'a Event);

impl Clientbound for Wire<'_> {
    const NAME: &'static str = "scoreboard event";

    fn id(&self, version: ProtocolVersion) -> Option<i32> {
        match self.0 {
            Event::Track { name, title } => ScoreObjective {
                name,
                action: ObjectiveAction::Add {
                    title,
                    render: ScoreRender::Integer,
                },
            }
            .id(version),
            Event::Display { slot, objective } => ScoreDisplay {
                slot: *slot,
                objective: objective.as_deref(),
            }
            .id(version),
            Event::Untrack { name } => ScoreObjective {
                name,
                action: ObjectiveAction::Remove,
            }
            .id(version),
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, version: ProtocolVersion) -> Result<(), EncodeError> {
        match self.0 {
            Event::Track { name, title } => ScoreObjective {
                name,
                action: ObjectiveAction::Add {
                    title,
                    render: ScoreRender::Integer,
                },
            }
            .encode_body(out, version),
            Event::Display { slot, objective } => ScoreDisplay {
                slot: *slot,
                objective: objective.as_deref(),
            }
            .encode_body(out, version),
            Event::Untrack { name } => ScoreObjective {
                name,
                action: ObjectiveAction::Remove,
            }
            .encode_body(out, version),
        }
    }
}

impl Scoreboard {
    pub(super) fn create(&mut self, name: &str, title: Text) -> Result<(), Error> {
        if name.is_empty()
            || name.encode_utf16().count() > MAX_NAME_UNITS
            || name.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(Error::InvalidName);
        }
        if self.objectives.contains_key(name) {
            return Err(Error::Exists);
        }
        if self.objectives.len() >= MAX_OBJECTIVES {
            return Err(Error::TooManyObjectives);
        }
        self.objectives.insert(name.to_owned(), title);
        Ok(())
    }

    fn is_displayed(&self, name: &str) -> bool {
        self.slots.iter().flatten().any(|entry| entry == name)
    }

    pub(super) fn display(&mut self, slot: ScoreSlot, objective: Option<&str>) -> Result<Vec<Event>, Error> {
        let old = self.slots[slot as usize].as_deref();
        if old == objective {
            return Ok(Vec::new());
        }
        let mut events = Vec::new();
        if let Some(name) = objective {
            let title = self.objectives.get(name).ok_or(Error::NotFound)?;
            if !self.is_displayed(name) {
                events.push(Event::Track {
                    name: name.to_owned(),
                    title: Box::new(title.clone()),
                });
            }
        }
        let old = std::mem::replace(&mut self.slots[slot as usize], objective.map(str::to_owned));
        events.push(Event::Display {
            slot,
            objective: objective.map(str::to_owned),
        });
        if let Some(name) = old.filter(|name| !self.is_displayed(name)) {
            events.push(Event::Untrack { name });
        }
        Ok(events)
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<Vec<Event>, Error> {
        self.objectives.remove(name).ok_or(Error::NotFound)?;
        let mut events = Vec::new();
        for (slot, stored) in SLOTS.into_iter().zip(&mut self.slots) {
            if stored.as_deref() == Some(name) {
                *stored = None;
                events.push(Event::Display {
                    slot,
                    objective: None,
                });
            }
        }
        if !events.is_empty() {
            events.push(Event::Untrack {
                name: name.to_owned(),
            });
        }
        Ok(events)
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.objectives.keys().map(String::as_str)
    }

    /// The intended join view contains only explicitly displayed objectives.
    /// Disconnect needs no cleanup: objectives and slot selections are global;
    /// a subsequent live session gets this fresh snapshot, not connection history.
    pub(super) fn snapshot(&self) -> Vec<Event> {
        let mut events = Vec::new();
        let mut tracked = Vec::new();
        for name in self.slots.iter().flatten() {
            if tracked.contains(&name) {
                continue;
            }
            if let Some(title) = self.objectives.get(name) {
                events.push(Event::Track {
                    name: name.clone(),
                    title: Box::new(title.clone()),
                });
                tracked.push(name);
            }
        }
        for (slot, name) in SLOTS.into_iter().zip(&self.slots) {
            if let Some(name) = name {
                events.push(Event::Display {
                    slot,
                    objective: Some(name.clone()),
                });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(name: &str, title: &str) -> Event {
        Event::Track {
            name: name.to_owned(),
            title: Box::new(Text::literal(title)),
        }
    }
    fn display(slot: ScoreSlot, name: Option<&str>) -> Event {
        Event::Display {
            slot,
            objective: name.map(str::to_owned),
        }
    }
    fn untrack(name: &str) -> Event {
        Event::Untrack {
            name: name.to_owned(),
        }
    }

    #[test]
    fn scoreboard_deduplicates_visible_objectives_and_default_or_hidden_joins_are_silent() {
        let mut board = Scoreboard::default();
        assert!(board.snapshot().is_empty());
        board.create("a", Text::literal("A")).unwrap();
        board.create("hidden", Text::literal("H")).unwrap();
        assert!(board.snapshot().is_empty());
        assert_eq!(
            board.display(ScoreSlot::List, Some("a")).unwrap(),
            [track("a", "A"), display(ScoreSlot::List, Some("a"))]
        );
        assert_eq!(
            board.display(ScoreSlot::Sidebar, Some("a")).unwrap(),
            [display(ScoreSlot::Sidebar, Some("a"))]
        );
        assert!(board.display(ScoreSlot::Sidebar, Some("a")).unwrap().is_empty());
        assert_eq!(
            board.snapshot(),
            [
                track("a", "A"),
                display(ScoreSlot::List, Some("a")),
                display(ScoreSlot::Sidebar, Some("a"))
            ]
        );
        assert_eq!(
            board.display(ScoreSlot::List, None).unwrap(),
            [display(ScoreSlot::List, None)]
        );
        assert_eq!(
            board.remove("a").unwrap(),
            [display(ScoreSlot::Sidebar, None), untrack("a")]
        );
        assert!(board.remove("hidden").unwrap().is_empty());
        assert!(board.snapshot().is_empty());
    }

    #[test]
    fn scoreboard_tracks_before_replacing_a_slot_and_rejects_bad_objectives_transactionally() {
        let mut board = Scoreboard::default();
        assert_eq!(
            board.create("bad name", Text::literal("bad")),
            Err(Error::InvalidName)
        );
        board.create("a", Text::literal("A")).unwrap();
        board.create("b", Text::literal("B")).unwrap();
        assert_eq!(board.create("a", Text::literal("duplicate")), Err(Error::Exists));
        board.display(ScoreSlot::BelowName, Some("a")).unwrap();
        let snapshot = board.snapshot();
        assert_eq!(
            board.display(ScoreSlot::BelowName, Some("missing")),
            Err(Error::NotFound)
        );
        assert_eq!(board.snapshot(), snapshot);
        assert_eq!(
            board.display(ScoreSlot::BelowName, Some("b")).unwrap(),
            [
                track("b", "B"),
                display(ScoreSlot::BelowName, Some("b")),
                untrack("a")
            ]
        );
        for n in 2..MAX_OBJECTIVES {
            board.create(&format!("obj_{n}"), Text::literal("count")).unwrap();
        }
        assert_eq!(board.ids().count(), MAX_OBJECTIVES);
        assert_eq!(
            board.create("overflow", Text::literal("count")),
            Err(Error::TooManyObjectives)
        );
    }
}
