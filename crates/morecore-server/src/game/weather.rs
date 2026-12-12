//! Optional client atmosphere for a volatile Overworld; no gameplay or disk state.
use super::player::Player;
use morecore_protocol::packets::play::{GameEvent, game_event};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Kind {
    #[default]
    Clear,
    Rain,
    Thunder,
}

pub(super) const NAMES: &[&str] = &["clear", "rain", "thunder"];
pub(super) const DEFAULT_TICKS: u32 = 300 * 20;
pub(super) const MAX_TICKS: u32 = 3600 * 20;

impl Kind {
    pub(super) fn parse(text: &str) -> Option<Self> {
        match text {
            "clear" => Some(Self::Clear),
            "rain" => Some(Self::Rain),
            "thunder" => Some(Self::Thunder),
            _ => None,
        }
    }

    pub(super) fn events(self) -> [GameEvent; 3] {
        let wet = self != Self::Clear;
        [
            GameEvent {
                event: if wet {
                    game_event::START_RAINING
                } else {
                    game_event::STOP_RAINING
                },
                value: 0.0,
            },
            GameEvent {
                event: game_event::RAIN_LEVEL,
                value: if wet { 1.0 } else { 0.0 },
            },
            GameEvent {
                event: game_event::THUNDER_LEVEL,
                value: if self == Self::Thunder { 1.0 } else { 0.0 },
            },
        ]
    }

    pub(super) fn send(self, player: &mut Player) {
        for event in self.events() {
            player.conn.send(&event);
        }
    }
}

/// A live deadline while the weather cycle runs, remaining ticks while paused.
enum Cycle {
    Active(Option<u64>),
    Paused(Option<u64>),
}

pub(super) struct State {
    current: Kind,
    cycle: Cycle,
}

impl Default for State {
    fn default() -> Self {
        Self {
            current: Kind::Clear,
            cycle: Cycle::Active(None),
        }
    }
}

impl State {
    pub(super) fn current(&self) -> Kind {
        self.current
    }

    pub(super) fn advancing(&self) -> bool {
        matches!(self.cycle, Cycle::Active(_))
    }

    pub(super) fn set_advancing(&mut self, advancing: bool, now: u64) {
        match (advancing, &self.cycle) {
            (false, Cycle::Active(deadline)) => {
                self.cycle = Cycle::Paused(deadline.map(|tick| tick.saturating_sub(now)));
            }
            (true, Cycle::Paused(remaining)) => {
                self.cycle = Cycle::Active(remaining.map(|ticks| now.saturating_add(ticks)));
            }
            _ => {}
        }
    }

    pub(super) fn set(&mut self, kind: Kind, now: u64, ticks: u32) -> bool {
        let changed = self.current != kind;
        self.current = kind;
        let duration = (kind != Kind::Clear).then_some(u64::from(ticks));
        self.cycle = if self.advancing() {
            Cycle::Active(duration.map(|ticks| now.saturating_add(ticks)))
        } else {
            Cycle::Paused(duration)
        };
        changed
    }

    pub(super) fn expire(&mut self, now: u64) -> bool {
        matches!(self.cycle, Cycle::Active(Some(deadline)) if now >= deadline)
            && self.set(Kind::Clear, now, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_weather_renews_without_an_update_and_expires_once() {
        let mut state = State::default();
        assert!(!state.expire(100));
        assert!(state.set(Kind::Rain, 100, 20));
        assert!(!state.set(Kind::Rain, 115, 40));
        assert!(!state.expire(120));
        assert!(!state.expire(154));
        assert!(state.expire(155));
        assert_eq!(state.current(), Kind::Clear);
        assert!(!state.expire(156));
    }

    #[test]
    fn short_expiration_uses_ticks_not_seconds() {
        let mut state = State::default();
        assert!(state.set(Kind::Thunder, 100, 3));
        assert!(!state.expire(102));
        assert!(state.expire(103));
        assert!(!state.expire(104));
        assert!(state.set(Kind::Rain, u64::MAX - 1, 3));
        assert!(state.expire(u64::MAX));
    }

    #[test]
    fn paused_weather_resumes_remaining_ticks_and_honors_manual_changes() {
        let mut state = State::default();
        assert!(state.advancing());
        assert!(state.set(Kind::Rain, 100, 20));
        state.set_advancing(false, 105);
        state.set_advancing(false, 999);
        assert!(!state.advancing());
        assert!(!state.expire(1000));
        assert_eq!(state.current(), Kind::Rain);
        state.set_advancing(true, 1000);
        state.set_advancing(true, 1003);
        assert!(state.advancing());
        assert!(!state.expire(1014));
        assert!(state.expire(1015));

        state.set_advancing(false, 1020);
        assert!(state.set(Kind::Thunder, 1021, 7));
        assert!(!state.expire(1050));
        assert!(state.set(Kind::Clear, 1051, 0));
        assert!(!state.expire(1100));
        assert!(state.set(Kind::Rain, 1101, 4));
        state.set_advancing(true, 1200);
        assert!(!state.expire(1203));
        assert!(state.expire(1204));
        assert!(!state.expire(1205));
    }

    #[test]
    fn start_or_stop_is_followed_by_explicit_legacy_compatible_levels() {
        for (kind, ids, values) in [
            (Kind::Clear, [2, 7, 8], [0.0, 0.0, 0.0]),
            (Kind::Rain, [1, 7, 8], [0.0, 1.0, 0.0]),
            (Kind::Thunder, [1, 7, 8], [0.0, 1.0, 1.0]),
        ] {
            assert_eq!(kind.events().map(|event| event.event), ids);
            assert_eq!(kind.events().map(|event| event.value), values);
        }
    }
}
