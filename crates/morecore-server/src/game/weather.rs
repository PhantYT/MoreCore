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

#[derive(Default)]
pub(super) struct State {
    current: Kind,
    expires_at: Option<u64>,
}

impl State {
    pub(super) fn current(&self) -> Kind {
        self.current
    }

    pub(super) fn set(&mut self, kind: Kind, now: u64, ticks: u32) -> bool {
        let changed = self.current != kind;
        self.current = kind;
        self.expires_at = (kind != Kind::Clear).then(|| now.saturating_add(u64::from(ticks)));
        changed
    }

    pub(super) fn expire(&mut self, now: u64) -> bool {
        self.expires_at.is_some_and(|deadline| now >= deadline) && self.set(Kind::Clear, now, 0)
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
