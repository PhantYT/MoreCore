//! Bounded global dummy and trigger objectives. Inactive objectives are never announced.

use std::collections::{BTreeMap, BTreeSet};

use morecore_protocol::error::EncodeError;
use morecore_protocol::packets::Clientbound;
use morecore_protocol::packets::scoreboard::{
    ObjectiveAction, ResetScore, ScoreDisplay, ScoreNumberFormat, ScoreNumberStyle, ScoreObjective,
    ScoreRender, ScoreSlot, SetScore,
};
use morecore_text::Text;
use morecore_types::ProtocolVersion;

const MAX_OBJECTIVES: usize = 32;
const MAX_NAME_UNITS: usize = 16;
const MAX_HOLDERS: usize = 64;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum NumberFormat {
    #[default]
    Default,
    Blank,
    Styled(ScoreNumberStyle),
    Fixed(Box<Text>),
}

impl NumberFormat {
    fn wire(&self) -> Option<ScoreNumberFormat<'_>> {
        match self {
            Self::Default => None,
            Self::Blank => Some(ScoreNumberFormat::Blank),
            Self::Styled(style) => Some(ScoreNumberFormat::Styled(*style)),
            Self::Fixed(text) => Some(ScoreNumberFormat::Fixed(text)),
        }
    }
}

struct Objective {
    title: Text,
    trigger: bool,
    enabled: BTreeSet<String>,
    render: ScoreRender,
    number_format: NumberFormat,
    scores: BTreeMap<String, i32>,
    row_formats: BTreeMap<String, NumberFormat>,
    row_names: BTreeMap<String, Text>,
}

#[derive(Default)]
pub(super) struct Scoreboard {
    objectives: BTreeMap<String, Objective>,
    slots: [Option<String>; ScoreSlot::NAMED.len()],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Error {
    InvalidName,
    Exists,
    TooManyObjectives,
    NotFound,
    InvalidHolder,
    TooManyHolders,
    MissingScore,
    InvalidTrigger,
    TriggerNotEnabled,
    DivisionByZero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TriggerChange {
    Add(i32),
    Set(i32),
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Assign,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
    Min,
    Max,
    Swap,
}

pub(super) const OPERATIONS: [(&str, Operation); 9] = [
    ("=", Operation::Assign),
    ("+=", Operation::Add),
    ("-=", Operation::Subtract),
    ("*=", Operation::Multiply),
    ("/=", Operation::Divide),
    ("%=", Operation::Modulo),
    ("<", Operation::Min),
    (">", Operation::Max),
    ("><", Operation::Swap),
];

impl Operation {
    fn apply(self, target: i32, source: i32) -> Result<i32, Error> {
        Ok(match self {
            Self::Assign | Self::Swap => source,
            Self::Add => target.wrapping_add(source),
            Self::Subtract => target.wrapping_sub(source),
            Self::Multiply => target.wrapping_mul(source),
            Self::Min => target.min(source),
            Self::Max => target.max(source),
            Self::Divide | Self::Modulo => {
                if source == 0 {
                    return Err(Error::DivisionByZero);
                }
                // Widen first: MIN / -1 overflows i32; cast the resulting quotient with wrapping.
                let a = i64::from(target);
                let b = i64::from(source);
                let q = a / b - i64::from(a % b != 0 && (a < 0) != (b < 0));
                if matches!(self, Self::Divide) {
                    q as i32
                } else {
                    (a - q * b) as i32
                }
            }
        })
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Track {
        name: String,
        title: Box<Text>,
        render: ScoreRender,
        number_format: NumberFormat,
    },
    Update {
        name: String,
        title: Box<Text>,
        render: ScoreRender,
        number_format: NumberFormat,
    },
    Display {
        slot: ScoreSlot,
        objective: Option<String>,
    },
    Untrack {
        name: String,
    },
    Set {
        objective: String,
        holder: String,
        value: i32,
        display_name: Option<Box<Text>>,
        number_format: NumberFormat,
    },
    Reset {
        objective: String,
        holder: String,
    },
}

pub(super) struct Wire<'a>(pub(super) &'a Event);

impl Clientbound for Wire<'_> {
    const NAME: &'static str = "scoreboard event";

    fn id(&self, version: ProtocolVersion) -> Option<i32> {
        match self.0 {
            Event::Set {
                objective,
                holder,
                value,
                display_name,
                number_format,
            } => SetScore {
                objective,
                holder,
                value: *value,
                display_name: display_name.as_deref(),
                number_format: number_format.wire(),
            }
            .id(version),
            Event::Reset { objective, holder } => ResetScore { objective, holder }.id(version),
            Event::Track {
                name,
                title,
                render,
                number_format,
            }
            | Event::Update {
                name,
                title,
                render,
                number_format,
            } => ScoreObjective {
                name,
                number_format: number_format.wire(),
                action: if matches!(self.0, Event::Track { .. }) {
                    ObjectiveAction::Add {
                        title,
                        render: *render,
                    }
                } else {
                    ObjectiveAction::Update {
                        title,
                        render: *render,
                    }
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
                number_format: None,
            }
            .id(version),
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, version: ProtocolVersion) -> Result<(), EncodeError> {
        match self.0 {
            Event::Set {
                objective,
                holder,
                value,
                display_name,
                number_format,
            } => SetScore {
                objective,
                holder,
                value: *value,
                display_name: display_name.as_deref(),
                number_format: number_format.wire(),
            }
            .encode_body(out, version),
            Event::Reset { objective, holder } => ResetScore { objective, holder }.encode_body(out, version),
            Event::Track {
                name,
                title,
                render,
                number_format,
            }
            | Event::Update {
                name,
                title,
                render,
                number_format,
            } => ScoreObjective {
                name,
                number_format: number_format.wire(),
                action: if matches!(self.0, Event::Track { .. }) {
                    ObjectiveAction::Add {
                        title,
                        render: *render,
                    }
                } else {
                    ObjectiveAction::Update {
                        title,
                        render: *render,
                    }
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
                number_format: None,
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
        self.objectives.insert(
            name.to_owned(),
            Objective {
                title,
                trigger: false,
                enabled: BTreeSet::new(),
                render: ScoreRender::Integer,
                number_format: NumberFormat::Default,
                scores: BTreeMap::new(),
                row_formats: BTreeMap::new(),
                row_names: BTreeMap::new(),
            },
        );
        Ok(())
    }

    pub(super) fn create_trigger(&mut self, name: &str, title: Text) -> Result<(), Error> {
        self.create(name, title)?;
        self.objectives
            .get_mut(name)
            .expect("just created objective")
            .trigger = true;
        Ok(())
    }

    pub(super) fn enabled_triggers<'a>(&'a self, holder: &'a str) -> impl Iterator<Item = &'a str> {
        self.objectives
            .iter()
            .filter(move |(_, state)| state.enabled.contains(holder))
            .map(|(name, _)| name.as_str())
    }

    pub(super) fn enable_trigger(&mut self, objective: &str, holder: &str) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let state = self.objectives.get(objective).ok_or(Error::NotFound)?;
        if !state.trigger {
            return Err(Error::InvalidTrigger);
        }
        let events = if state.scores.contains_key(holder) {
            Vec::new()
        } else {
            // Reserve a bounded scoreboard row before unlocking it.
            self.set_score(objective, holder, 0)?
        };
        self.objectives
            .get_mut(objective)
            .expect("validated trigger objective")
            .enabled
            .insert(holder.to_owned());
        Ok(events)
    }

    pub(super) fn activate_trigger(
        &mut self,
        objective: &str,
        holder: &str,
        change: TriggerChange,
    ) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let state = self.objectives.get_mut(objective).ok_or(Error::InvalidTrigger)?;
        if !state.trigger {
            return Err(Error::InvalidTrigger);
        }
        if !state.enabled.remove(holder) {
            return Err(Error::TriggerNotEnabled);
        }
        // Every authorization is tied to an existing score, including no-op uses.
        debug_assert!(state.scores.contains_key(holder));
        match change {
            TriggerChange::Add(value) => self.add_to_score(objective, holder, value),
            TriggerChange::Set(value) => self.set_score(objective, holder, value),
        }
    }

    pub(super) fn modify(
        &mut self,
        name: &str,
        title: Option<Text>,
        render: Option<ScoreRender>,
    ) -> Result<Vec<Event>, Error> {
        let visible = self.is_displayed(name);
        let objective = self.objectives.get_mut(name).ok_or(Error::NotFound)?;
        let changed = title.as_ref().is_some_and(|title| *title != objective.title)
            || render.is_some_and(|render| render != objective.render);
        if !changed {
            return Ok(Vec::new());
        }
        if let Some(title) = title {
            objective.title = title;
        }
        if let Some(render) = render {
            objective.render = render;
        }
        Ok(visible
            .then(|| Event::Update {
                name: name.to_owned(),
                title: Box::new(objective.title.clone()),
                render: objective.render,
                number_format: objective.number_format.clone(),
            })
            .into_iter()
            .collect())
    }

    pub(super) fn set_number_format(
        &mut self,
        name: &str,
        format: NumberFormat,
    ) -> Result<Vec<Event>, Error> {
        let visible = self.is_displayed(name);
        let objective = self.objectives.get_mut(name).ok_or(Error::NotFound)?;
        if objective.number_format == format {
            return Ok(Vec::new());
        }
        objective.number_format = format;
        Ok(visible
            .then(|| Event::Update {
                name: name.to_owned(),
                title: Box::new(objective.title.clone()),
                render: objective.render,
                number_format: objective.number_format.clone(),
            })
            .into_iter()
            .collect())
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
        let starts_tracking = objective.filter(|name| !self.is_displayed(name));
        if let Some(name) = objective {
            let title = self.objectives.get(name).ok_or(Error::NotFound)?;
            if !self.is_displayed(name) {
                events.push(Event::Track {
                    name: name.to_owned(),
                    title: Box::new(title.title.clone()),
                    render: title.render,
                    number_format: title.number_format.clone(),
                });
            }
        }
        let old = std::mem::replace(&mut self.slots[slot as usize], objective.map(str::to_owned));
        events.push(Event::Display {
            slot,
            objective: objective.map(str::to_owned),
        });
        if let Some(name) = starts_tracking {
            self.append_scores(name, &mut events);
        }
        if let Some(name) = old.filter(|name| !self.is_displayed(name)) {
            events.push(Event::Untrack { name });
        }
        Ok(events)
    }

    fn checked_holder(holder: &str) -> Result<(), Error> {
        if holder.is_empty()
            || holder.encode_utf16().count() > 40
            || holder == "*"
            || holder.starts_with('@')
            || holder.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(Error::InvalidHolder);
        }
        Ok(())
    }

    pub(super) fn set_score(
        &mut self,
        objective: &str,
        holder: &str,
        value: i32,
    ) -> Result<Vec<Event>, Error> {
        self.update_score(objective, holder, |_| value)
    }

    pub(super) fn add_to_score(
        &mut self,
        objective: &str,
        holder: &str,
        delta: i32,
    ) -> Result<Vec<Event>, Error> {
        self.update_score(objective, holder, |previous| previous.wrapping_add(delta))
    }

    /// Read one exact source before mutation; only swap may also update that source.
    /// A missing target starts at zero and is created only after validation succeeds.
    pub(super) fn operate(
        &mut self,
        target_objective: &str,
        target_holder: &str,
        operation: Operation,
        source_objective: &str,
        source_holder: &str,
    ) -> Result<Vec<Event>, Error> {
        if matches!(operation, Operation::Swap) {
            return self.swap(
                (target_objective, target_holder),
                (source_objective, source_holder),
            );
        }
        let target = match self.get_score(target_objective, target_holder) {
            Ok(value) => value,
            Err(Error::MissingScore) => 0,
            Err(error) => return Err(error),
        };
        let source = self.get_score(source_objective, source_holder)?;
        let value = operation.apply(target, source)?;
        self.set_score(target_objective, target_holder, value)
    }

    fn swap(&mut self, target: (&str, &str), source: (&str, &str)) -> Result<Vec<Event>, Error> {
        Self::checked_holder(target.1)?;
        let target_scores = &self.objectives.get(target.0).ok_or(Error::NotFound)?.scores;
        let old_target = target_scores.get(target.1).copied();
        let old_source = self.get_score(source.0, source.1)?;
        if old_target.is_none() && target_scores.len() >= MAX_HOLDERS {
            return Err(Error::TooManyHolders);
        }

        // All validations are complete. Swapping the same existing score is a no-op;
        // swapping a new target with an existing zero creates only the target.
        let new_source = old_target.unwrap_or(0);
        let target_changed = old_target != Some(old_source);
        let source_changed = old_source != new_source;
        if !target_changed && !source_changed {
            return Ok(Vec::new());
        }
        for (objective, state) in &mut self.objectives {
            // Both writes use already validated distinct keys when a change is needed.
            if target_changed && objective == target.0 {
                state.scores.insert(target.1.to_owned(), old_source);
            }
            if source_changed && objective == source.0 {
                state.scores.insert(source.1.to_owned(), new_source);
            }
        }

        let mut events = Vec::new();
        for ((objective, holder), value, changed) in [
            (target, old_source, target_changed),
            (source, new_source, source_changed),
        ] {
            if changed && self.is_displayed(objective) {
                events.push(Event::Set {
                    objective: objective.to_owned(),
                    holder: holder.to_owned(),
                    value,
                    display_name: self.objectives[objective]
                        .row_names
                        .get(holder)
                        .cloned()
                        .map(Box::new),
                    number_format: self.objectives[objective]
                        .row_formats
                        .get(holder)
                        .cloned()
                        .unwrap_or_default(),
                });
            }
        }
        Ok(events)
    }

    fn update_score(
        &mut self,
        objective: &str,
        holder: &str,
        update: impl FnOnce(i32) -> i32,
    ) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let visible = self.is_displayed(objective);
        let state = self.objectives.get_mut(objective).ok_or(Error::NotFound)?;
        let scores = &mut state.scores;
        let value;
        if let Some(previous) = scores.get_mut(holder) {
            value = update(*previous);
            if *previous == value {
                return Ok(Vec::new());
            }
            *previous = value;
        } else {
            if scores.len() >= MAX_HOLDERS {
                return Err(Error::TooManyHolders);
            }
            value = update(0);
            scores.insert(holder.to_owned(), value);
        }
        Ok(visible
            .then(|| Event::Set {
                objective: objective.to_owned(),
                holder: holder.to_owned(),
                value,
                display_name: state.row_names.get(holder).cloned().map(Box::new),
                number_format: state.row_formats.get(holder).cloned().unwrap_or_default(),
            })
            .into_iter()
            .collect())
    }

    /// Optional per-row override; never creates a numerical score or changes its value.
    pub(super) fn set_row_format(
        &mut self,
        objective: &str,
        holder: &str,
        format: NumberFormat,
    ) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let visible = self.is_displayed(objective);
        let state = self.objectives.get_mut(objective).ok_or(Error::NotFound)?;
        let value = *state.scores.get(holder).ok_or(Error::MissingScore)?;
        if state.row_formats.get(holder).unwrap_or(&NumberFormat::Default) == &format {
            return Ok(Vec::new());
        }
        if format == NumberFormat::Default {
            state.row_formats.remove(holder);
        } else {
            state.row_formats.insert(holder.to_owned(), format.clone());
        }
        Ok(visible
            .then(|| Event::Set {
                objective: objective.to_owned(),
                holder: holder.to_owned(),
                value,
                display_name: state.row_names.get(holder).cloned().map(Box::new),
                number_format: format,
            })
            .into_iter()
            .collect())
    }

    /// Optional per-row display label; does not rename the holder key or change its score.
    pub(super) fn set_row_name(
        &mut self,
        objective: &str,
        holder: &str,
        display_name: Option<Text>,
    ) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let visible = self.is_displayed(objective);
        let state = self.objectives.get_mut(objective).ok_or(Error::NotFound)?;
        let value = *state.scores.get(holder).ok_or(Error::MissingScore)?;
        if state.row_names.get(holder) == display_name.as_ref() {
            return Ok(Vec::new());
        }
        if let Some(title) = &display_name {
            state.row_names.insert(holder.to_owned(), title.clone());
        } else {
            state.row_names.remove(holder);
        }
        Ok(visible
            .then(|| Event::Set {
                objective: objective.to_owned(),
                holder: holder.to_owned(),
                value,
                display_name: display_name.map(Box::new),
                number_format: state.row_formats.get(holder).cloned().unwrap_or_default(),
            })
            .into_iter()
            .collect())
    }

    pub(super) fn get_score(&self, objective: &str, holder: &str) -> Result<i32, Error> {
        Self::checked_holder(holder)?;
        self.objectives
            .get(objective)
            .ok_or(Error::NotFound)?
            .scores
            .get(holder)
            .copied()
            .ok_or(Error::MissingScore)
    }

    /// Distinct tracked holders, ordered by literal name. Bounded by MAX_OBJECTIVES * MAX_HOLDERS.
    pub(super) fn holders(&self) -> BTreeSet<&str> {
        self.objectives
            .values()
            .flat_map(|objective| objective.scores.keys().map(String::as_str))
            .collect()
    }

    /// The holder's existing scores, ordered by objective ID, including undisplayed objectives.
    pub(super) fn holder_scores(&self, holder: &str) -> Result<Vec<(&str, i32)>, Error> {
        Self::checked_holder(holder)?;
        Ok(self
            .objectives
            .iter()
            .filter_map(|(name, objective)| Some((name.as_str(), *objective.scores.get(holder)?)))
            .collect())
    }

    pub(super) fn reset_score(&mut self, objective: &str, holder: &str) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let visible = self.is_displayed(objective);
        let state = self.objectives.get_mut(objective).ok_or(Error::NotFound)?;
        state.scores.remove(holder).ok_or(Error::MissingScore)?;
        state.enabled.remove(holder);
        state.row_formats.remove(holder);
        state.row_names.remove(holder);
        Ok(visible
            .then(|| Event::Reset {
                objective: objective.to_owned(),
                holder: holder.to_owned(),
            })
            .into_iter()
            .collect())
    }

    /// Reset the literal holder in all objectives as one bounded, validated command.
    /// Preserve per-objective reset packets to avoid deleting unrelated client state.
    pub(super) fn reset_holder(&mut self, holder: &str) -> Result<Vec<Event>, Error> {
        Self::checked_holder(holder)?;
        let mut removed = false;
        let mut events = Vec::new();
        for (name, objective) in &mut self.objectives {
            if objective.scores.remove(holder).is_some() {
                objective.enabled.remove(holder);
                objective.row_formats.remove(holder);
                objective.row_names.remove(holder);
                removed = true;
                if self.slots.iter().flatten().any(|tracked| tracked == name) {
                    events.push(Event::Reset {
                        objective: name.clone(),
                        holder: holder.to_owned(),
                    });
                }
            }
        }
        if removed {
            Ok(events)
        } else {
            Err(Error::MissingScore)
        }
    }

    fn append_scores(&self, objective: &str, events: &mut Vec<Event>) {
        if let Some(state) = self.objectives.get(objective) {
            events.extend(state.scores.iter().map(|(holder, value)| Event::Set {
                objective: objective.to_owned(),
                holder: holder.clone(),
                value: *value,
                display_name: state.row_names.get(holder).cloned().map(Box::new),
                number_format: state.row_formats.get(holder).cloned().unwrap_or_default(),
            }));
        }
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<Vec<Event>, Error> {
        self.objectives.remove(name).ok_or(Error::NotFound)?;
        let mut events = Vec::new();
        for ((slot, _), stored) in ScoreSlot::NAMED.into_iter().zip(&mut self.slots) {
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
                    title: Box::new(title.title.clone()),
                    render: title.render,
                    number_format: title.number_format.clone(),
                });
                tracked.push(name);
            }
        }
        for ((slot, _), name) in ScoreSlot::NAMED.into_iter().zip(&self.slots) {
            if let Some(name) = name {
                events.push(Event::Display {
                    slot,
                    objective: Some(name.clone()),
                });
            }
        }
        for name in tracked {
            self.append_scores(name, &mut events);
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
            render: ScoreRender::Integer,
            number_format: NumberFormat::Default,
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
    fn color_slots_share_tracking_and_clear_in_wire_order() {
        let mut board = Scoreboard::default();
        board.create("red", Text::literal("Red")).unwrap();
        board.create("general", Text::literal("General")).unwrap();
        board.display(ScoreSlot::Sidebar, Some("general")).unwrap();
        assert_eq!(
            board.display(ScoreSlot::TeamWhite, Some("red")).unwrap(),
            [track("red", "Red"), display(ScoreSlot::TeamWhite, Some("red"))]
        );
        assert_eq!(
            board.display(ScoreSlot::TeamRed, Some("red")).unwrap(),
            [display(ScoreSlot::TeamRed, Some("red"))]
        );
        assert_eq!(
            board.snapshot(),
            [
                track("general", "General"),
                track("red", "Red"),
                display(ScoreSlot::Sidebar, Some("general")),
                display(ScoreSlot::TeamRed, Some("red")),
                display(ScoreSlot::TeamWhite, Some("red")),
            ]
        );
        assert_eq!(
            board.remove("red").unwrap(),
            [
                display(ScoreSlot::TeamRed, None),
                display(ScoreSlot::TeamWhite, None),
                untrack("red"),
            ]
        );
        assert_eq!(
            board.snapshot(),
            [
                track("general", "General"),
                display(ScoreSlot::Sidebar, Some("general"))
            ]
        );
    }

    #[test]
    fn triggers_are_exact_once_only_cleared_on_reset_and_bounded_by_score_rows() {
        let mut board = Scoreboard::default();
        board.create("dummy", Text::literal("Dummy")).unwrap();
        board.create_trigger("ready", Text::literal("Ready")).unwrap();
        let prime = |b: &mut Scoreboard| b.enable_trigger("ready", "Actor");
        let use_trigger = |b: &mut Scoreboard, change| b.activate_trigger("ready", "Actor", change);
        assert_eq!(board.enable_trigger("dummy", "Actor"), Err(Error::InvalidTrigger));
        assert_eq!(
            use_trigger(&mut board, TriggerChange::Add(1)),
            Err(Error::TriggerNotEnabled)
        );
        assert!(prime(&mut board).unwrap().is_empty());
        assert_eq!(board.enabled_triggers("Actor").collect::<Vec<_>>(), ["ready"]);
        assert_eq!(board.get_score("ready", "Actor"), Ok(0));
        assert_eq!(
            board.activate_trigger("ready", "Other", TriggerChange::Set(2)),
            Err(Error::TriggerNotEnabled)
        );
        assert!(use_trigger(&mut board, TriggerChange::Set(0)).unwrap().is_empty());
        assert_eq!(
            use_trigger(&mut board, TriggerChange::Add(1)),
            Err(Error::TriggerNotEnabled)
        );
        prime(&mut board).unwrap();
        use_trigger(&mut board, TriggerChange::Add(-2)).unwrap();
        assert_eq!(board.get_score("ready", "Actor"), Ok(-2));
        for all in [false, true] {
            prime(&mut board).unwrap();
            if all {
                board.reset_holder("Actor").unwrap();
            } else {
                board.reset_score("ready", "Actor").unwrap();
            }
            board.set_score("ready", "Actor", 5).unwrap();
            assert_eq!(
                use_trigger(&mut board, TriggerChange::Set(0)),
                Err(Error::TriggerNotEnabled)
            );
        }
        for i in 1..MAX_HOLDERS {
            board.enable_trigger("ready", &format!("Actor{i}")).unwrap();
        }
        assert_eq!(
            board.enable_trigger("ready", "Another"),
            Err(Error::TooManyHolders)
        );
        assert_eq!(board.enabled_triggers("Another").count(), 0);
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
    #[test]
    fn scoreboard_scores_are_bounded_signed_and_only_visible_events_escape() {
        let mut board = Scoreboard::default();
        for name in ["a", "b"] {
            board.create(name, Text::literal(name)).unwrap();
        }
        assert!(board.set_score("a", "z", i32::MIN).unwrap().is_empty());
        assert!(board.set_score("a", "a", -7).unwrap().is_empty());
        assert!(board.set_score("b", "z", i32::MAX).unwrap().is_empty());
        let shown = board.display(ScoreSlot::Sidebar, Some("a")).unwrap();
        assert_eq!(
            shown[2..],
            [
                Event::Set {
                    objective: "a".into(),
                    holder: "a".into(),
                    value: -7,
                    display_name: None,
                    number_format: NumberFormat::Default,
                },
                Event::Set {
                    objective: "a".into(),
                    holder: "z".into(),
                    value: i32::MIN,
                    display_name: None,
                    number_format: NumberFormat::Default,
                }
            ]
        );
        assert_eq!(board.snapshot(), shown);
        assert!(board.set_score("a", "z", i32::MIN).unwrap().is_empty());
        assert_eq!(
            board.reset_score("a", "z").unwrap(),
            [Event::Reset {
                objective: "a".into(),
                holder: "z".into()
            }]
        );
        assert_eq!(board.get_score("b", "z"), Ok(i32::MAX));
        assert_eq!(board.get_score("a", "z"), Err(Error::MissingScore));
        assert_eq!(board.set_score("a", "@a", 0), Err(Error::InvalidHolder));
        for n in 1..MAX_HOLDERS {
            board.set_score("a", &format!("h{n}"), 0).unwrap();
        }
        assert_eq!(board.set_score("a", "overflow", 0), Err(Error::TooManyHolders));
        assert_eq!(board.set_score("a", "a", 9).unwrap().len(), 1);
    }
    #[test]
    fn scoreboard_listing_is_ordered_deduplicated_and_read_only() {
        let mut board = Scoreboard::default();
        for name in ["z", "a", "empty"] {
            board.create(name, Text::literal(name)).unwrap();
        }
        board.set_score("z", "Same", i32::MIN).unwrap();
        board.set_score("a", "Same", i32::MAX).unwrap();
        board.set_score("a", "Amy", 0).unwrap();
        assert_eq!(board.holders().into_iter().collect::<Vec<_>>(), ["Amy", "Same"]);
        assert_eq!(
            board.holder_scores("Same").unwrap(),
            [("a", i32::MAX), ("z", i32::MIN)]
        );
        assert!(board.holder_scores("same").unwrap().is_empty());
        assert_eq!(board.holder_scores("@a"), Err(Error::InvalidHolder));
        assert_eq!(board.holder_scores("*"), Err(Error::InvalidHolder));
        assert!(board.snapshot().is_empty());
        board.reset_score("a", "Amy").unwrap();
        assert_eq!(board.holders().into_iter().collect::<Vec<_>>(), ["Same"]);
    }

    #[test]
    fn resetting_one_holder_across_objectives_emits_exact_visible_events() {
        let mut board = Scoreboard::default();
        for name in ["z", "a", "hidden"] {
            board.create(name, Text::literal(name)).unwrap();
            board.set_score(name, "Drop", 0).unwrap();
            board.set_score(name, "Keep", -7).unwrap();
        }
        board.display(ScoreSlot::Sidebar, Some("z")).unwrap();
        board.display(ScoreSlot::BelowName, Some("z")).unwrap();
        board.display(ScoreSlot::List, Some("a")).unwrap();
        let before = board.snapshot();
        assert_eq!(board.reset_holder("@a"), Err(Error::InvalidHolder));
        assert_eq!(board.reset_holder("miss"), Err(Error::MissingScore));
        assert_eq!(before, board.snapshot());
        assert_eq!(
            board.reset_holder("Drop").unwrap(),
            [
                Event::Reset {
                    objective: "a".into(),
                    holder: "Drop".into()
                },
                Event::Reset {
                    objective: "z".into(),
                    holder: "Drop".into()
                },
            ]
        );
        assert!(board.holder_scores("Drop").unwrap().is_empty());
        assert_eq!(
            board.holder_scores("Keep").unwrap(),
            [("a", -7), ("hidden", -7), ("z", -7)]
        );
        assert_eq!(board.reset_holder("Drop"), Err(Error::MissingScore));
        board.set_score("hidden", "HiddenOnly", 3).unwrap();
        assert!(board.reset_holder("HiddenOnly").unwrap().is_empty());
        assert!(board.holder_scores("HiddenOnly").unwrap().is_empty());
    }

    #[test]
    fn scoreboard_operations_are_exact_atomic_and_signed() {
        use Operation::*;
        let mut board = Scoreboard::default();
        for name in ["v", "hidden"] {
            board.create(name, Text::literal(name)).unwrap();
        }
        board.set_score("hidden", "rhs", -3).unwrap();
        board.set_score("hidden", "zero", 0).unwrap();
        board.display(ScoreSlot::Sidebar, Some("v")).unwrap();
        assert_eq!(
            board.operate("v", "absent", Divide, "hidden", "zero"),
            Err(Error::DivisionByZero)
        );
        assert_eq!(
            board.operate("v", "absent", Assign, "hidden", "missing"),
            Err(Error::MissingScore)
        );
        assert_eq!(
            board.operate("v", "absent", Assign, "hidden", "@a"),
            Err(Error::InvalidHolder)
        );
        assert_eq!(board.get_score("v", "absent"), Err(Error::MissingScore));
        assert_eq!(
            board.operate("v", "absent", Assign, "hidden", "rhs").unwrap(),
            [Event::Set {
                objective: "v".into(),
                holder: "absent".into(),
                value: -3,
                display_name: None,
                number_format: NumberFormat::Default,
            }]
        );
        assert!(
            board
                .operate("v", "absent", Min, "hidden", "zero")
                .unwrap()
                .is_empty()
        );
        assert_eq!(board.get_score("hidden", "rhs"), Ok(-3));
        assert_eq!(Divide.apply(7, -3), Ok(-3));
        assert_eq!(Divide.apply(-7, 3), Ok(-3));
        assert_eq!(Modulo.apply(7, -3), Ok(-2));
        assert_eq!(Modulo.apply(-7, 3), Ok(2));
        assert_eq!(Divide.apply(i32::MIN, -1), Ok(i32::MIN));
        assert_eq!(Modulo.apply(i32::MIN, -1), Ok(0));
        assert_eq!(Multiply.apply(i32::MAX, 2), Ok(-2));
        assert_eq!(Add.apply(i32::MAX, 1), Ok(i32::MIN));
        assert_eq!(Subtract.apply(i32::MIN, 1), Ok(i32::MAX));
        assert_eq!(Max.apply(-3, 0), Ok(0));
    }

    #[test]
    fn scoreboard_swap_validates_both_entries_before_writing() {
        let mut board = Scoreboard::default();
        for name in ["full", "visible", "hidden"] {
            board.create(name, Text::literal(name)).unwrap();
        }
        for i in 0..MAX_HOLDERS {
            board.set_score("full", &format!("h{i}"), i as i32).unwrap();
        }
        board.set_score("visible", "a", -10).unwrap();
        board.set_score("visible", "b", 20).unwrap();
        board.set_score("hidden", "rhs", 3).unwrap();
        board.display(ScoreSlot::Sidebar, Some("visible")).unwrap();
        board.display(ScoreSlot::BelowName, Some("visible")).unwrap();
        let before = board.snapshot();
        assert_eq!(
            board.operate("full", "new", Operation::Swap, "visible", "a"),
            Err(Error::TooManyHolders)
        );
        assert_eq!(
            board.operate("visible", "a", Operation::Swap, "hidden", "missing"),
            Err(Error::MissingScore)
        );
        assert_eq!(
            board.operate("visible", "@a", Operation::Swap, "hidden", "rhs"),
            Err(Error::InvalidHolder)
        );
        assert_eq!(board.snapshot(), before);
        assert!(
            board
                .operate("visible", "a", Operation::Swap, "visible", "a")
                .unwrap()
                .is_empty()
        );
        let set = |holder: &str, value| Event::Set {
            objective: "visible".into(),
            holder: holder.into(),
            value,
            display_name: None,
            number_format: NumberFormat::Default,
        };
        assert_eq!(
            board
                .operate("visible", "a", Operation::Swap, "visible", "b")
                .unwrap(),
            [set("a", 20), set("b", -10)]
        );
        assert_eq!(
            board
                .operate("visible", "new", Operation::Swap, "hidden", "rhs")
                .unwrap(),
            [set("new", 3)]
        );
        assert_eq!(board.get_score("hidden", "rhs"), Ok(0));
        assert_eq!(
            board
                .operate("visible", "newZero", Operation::Swap, "hidden", "rhs")
                .unwrap(),
            [set("newZero", 0)]
        );
        assert_eq!(board.get_score("hidden", "rhs"), Ok(0));
    }

    #[test]
    fn scoreboard_deltas_wrap_and_zero_creates_only_missing_scores() {
        let mut board = Scoreboard::default();
        board.create("a", Text::literal("A")).unwrap();
        assert_eq!(board.get_score("a", "holder"), Err(Error::MissingScore));
        assert!(board.add_to_score("a", "holder", 0).unwrap().is_empty());
        assert_eq!(board.get_score("a", "holder"), Ok(0));
        board.set_score("a", "holder", i32::MAX).unwrap();
        board.display(ScoreSlot::Sidebar, Some("a")).unwrap();
        assert!(board.add_to_score("a", "holder", 0).unwrap().is_empty());
        assert_eq!(
            board.add_to_score("a", "holder", 1).unwrap(),
            [Event::Set {
                objective: "a".into(),
                holder: "holder".into(),
                value: i32::MIN,
                display_name: None,
                number_format: NumberFormat::Default,
            }]
        );
        board.add_to_score("a", "holder", -1).unwrap();
        assert_eq!(board.get_score("a", "holder"), Ok(i32::MAX));
    }

    #[test]
    fn scoreboard_title_and_render_changes_are_silent_hidden_and_coherent_visible() {
        let mut board = Scoreboard::default();
        board.create("a", Text::literal("old")).unwrap();
        assert!(
            board
                .modify("a", Some(Text::literal("new")), Some(ScoreRender::Hearts))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            board.display(ScoreSlot::Sidebar, Some("a")).unwrap()[0],
            Event::Track {
                name: "a".into(),
                title: Box::new(Text::literal("new")),
                render: ScoreRender::Hearts,
                number_format: NumberFormat::Default,
            }
        );
        assert_eq!(
            board.modify("a", Some(Text::literal("again")), None).unwrap(),
            [Event::Update {
                name: "a".into(),
                title: Box::new(Text::literal("again")),
                render: ScoreRender::Hearts,
                number_format: NumberFormat::Default,
            }]
        );
        assert!(
            board
                .modify("a", Some(Text::literal("again")), Some(ScoreRender::Hearts))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            board.snapshot()[0],
            Event::Track {
                name: "a".into(),
                title: Box::new(Text::literal("again")),
                render: ScoreRender::Hearts,
                number_format: NumberFormat::Default,
            }
        );
    }
    #[test]
    fn blank_numbers_persist_in_visible_updates_and_join_without_altering_scores() {
        let mut board = Scoreboard::default();
        board.create("a", Text::literal("old")).unwrap();
        board.set_score("a", "holder", 7).unwrap();
        assert_eq!(
            board.set_number_format("missing", NumberFormat::Blank),
            Err(Error::NotFound)
        );
        assert!(
            board
                .set_number_format("a", NumberFormat::Blank)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            board.display(ScoreSlot::Sidebar, Some("a")).unwrap()[0],
            Event::Track {
                number_format: NumberFormat::Blank,
                ..
            }
        ));
        assert!(
            board
                .set_number_format("a", NumberFormat::Blank)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            board
                .modify("a", Some(Text::literal("new")), Some(ScoreRender::Hearts))
                .unwrap()[0],
            Event::Update {
                number_format: NumberFormat::Blank,
                render: ScoreRender::Hearts,
                ..
            }
        ));
        assert!(matches!(
            board.snapshot()[0],
            Event::Track {
                number_format: NumberFormat::Blank,
                ..
            }
        ));
        assert!(matches!(
            board.set_number_format("a", NumberFormat::Default).unwrap()[0],
            Event::Update {
                number_format: NumberFormat::Default,
                render: ScoreRender::Hearts,
                ..
            }
        ));
        let fixed = NumberFormat::Fixed(Box::new(Text::literal("Points")));
        assert!(matches!(board.set_number_format("a", fixed.clone()).unwrap()[0],
            Event::Update { ref number_format, render: ScoreRender::Hearts, .. } if *number_format == fixed));
        assert!(board.set_number_format("a", fixed.clone()).unwrap().is_empty());
        assert!(matches!(board.snapshot()[0],
            Event::Track { ref number_format, .. } if *number_format == fixed));
        assert_eq!(board.get_score("a", "holder"), Ok(7));
    }
    #[test]
    fn row_blank_override_tracks_exact_existing_score_across_edits_and_reset() {
        let mut board = Scoreboard::default();
        board.create("a", Text::literal("A")).unwrap();
        board.create("b", Text::literal("B")).unwrap();
        assert_eq!(
            board.set_row_format("a", "@a", NumberFormat::Blank),
            Err(Error::InvalidHolder)
        );
        assert_eq!(
            board.set_row_format("a", "row", NumberFormat::Blank),
            Err(Error::MissingScore)
        );
        board.set_score("a", "row", 7).unwrap();
        board.set_score("b", "row", 8).unwrap();
        assert!(
            board
                .set_row_format("a", "row", NumberFormat::Blank)
                .unwrap()
                .is_empty()
        );
        board.display(ScoreSlot::Sidebar, Some("a")).unwrap();
        board.display(ScoreSlot::List, Some("b")).unwrap();
        let snapshot = board.snapshot();
        assert!(snapshot.iter().any(
            |e| matches!(e, Event::Set { objective, value: 7, number_format: NumberFormat::Blank, .. } if objective == "a")
        ));
        assert!(snapshot.iter().any(
            |e| matches!(e, Event::Set { objective, value: 8, number_format: NumberFormat::Default, .. } if objective == "b")
        ));
        assert!(
            board
                .set_row_format("a", "row", NumberFormat::Blank)
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            board.add_to_score("a", "row", 1).unwrap()[0],
            Event::Set {
                value: 8,
                number_format: NumberFormat::Blank,
                ..
            }
        ));
        assert!(matches!(
            board.set_row_format("a", "row", NumberFormat::Default).unwrap()[0],
            Event::Set {
                value: 8,
                number_format: NumberFormat::Default,
                ..
            }
        ));
        board.set_row_format("a", "row", NumberFormat::Blank).unwrap();
        board.reset_holder("row").unwrap();
        assert!(matches!(
            board.set_score("a", "row", 9).unwrap()[0],
            Event::Set {
                value: 9,
                number_format: NumberFormat::Default,
                ..
            }
        ));
        board.set_row_format("a", "row", NumberFormat::Blank).unwrap();
        let fixed = NumberFormat::Fixed(Box::new(Text::literal("Points")));
        assert!(
            matches!(board.set_row_format("a", "row", fixed.clone()).unwrap()[0],
            Event::Set { value: 9, ref number_format, .. } if *number_format == fixed)
        );
        assert!(
            board
                .set_row_format("a", "row", fixed.clone())
                .unwrap()
                .is_empty()
        );
        assert!(board.snapshot().iter().any(|e| matches!(e,
            Event::Set { objective, value: 9, number_format, .. } if objective == "a" && *number_format == fixed)));
        assert_eq!(board.get_score("a", "row"), Ok(9));
        board.reset_score("a", "row").unwrap();
        assert!(matches!(
            board.set_score("a", "row", 10).unwrap()[0],
            Event::Set {
                value: 10,
                number_format: NumberFormat::Default,
                ..
            }
        ));
    }
    #[test]
    fn row_label_keeps_holder_and_formats_until_score_is_reset() {
        let mut board = Scoreboard::default();
        for objective in ["one", "two"] {
            board.create(objective, Text::literal(objective)).unwrap();
            board.set_score(objective, "holder", 7).unwrap();
        }
        let label = Text::literal("Display only");
        assert_eq!(
            board.set_row_name("one", "missing", Some(label.clone())),
            Err(Error::MissingScore)
        );
        assert!(
            board
                .set_row_name("one", "holder", Some(label.clone()))
                .unwrap()
                .is_empty()
        );
        board.display(ScoreSlot::Sidebar, Some("one")).unwrap();
        board.display(ScoreSlot::List, Some("two")).unwrap();
        assert!(
            board
                .set_row_name("one", "holder", Some(label.clone()))
                .unwrap()
                .is_empty()
        );
        assert!(
            matches!(board.set_row_format("one", "holder", NumberFormat::Blank).unwrap()[0],
            Event::Set { ref holder, value: 7, display_name: Some(ref shown), number_format: NumberFormat::Blank, .. }
            if holder == "holder" && **shown == label)
        );
        assert!(
            board
                .snapshot()
                .iter()
                .any(|e| matches!(e, Event::Set { objective, display_name: None, .. } if objective == "two"))
        );
        board.reset_score("one", "holder").unwrap();
        assert!(matches!(
            board.set_score("one", "holder", 8).unwrap()[0],
            Event::Set {
                value: 8,
                display_name: None,
                number_format: NumberFormat::Default,
                ..
            }
        ));
        board.set_row_name("one", "holder", Some(label)).unwrap();
        board.reset_holder("holder").unwrap();
        assert!(matches!(
            board.set_score("one", "holder", 9).unwrap()[0],
            Event::Set {
                value: 9,
                display_name: None,
                ..
            }
        ));
    }
}
