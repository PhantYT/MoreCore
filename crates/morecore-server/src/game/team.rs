//! Volatile, explicit team definitions and cosmetic wire membership only.

use std::collections::{BTreeMap, BTreeSet};

use morecore_protocol::packets::team::{NameTagVisibility, TeamCollision, TeamColor, TeamParameters};
use morecore_text::Text;

pub(super) const COLORS: &[(&str, TeamColor)] = &[
    ("black", TeamColor::Black),
    ("dark_blue", TeamColor::DarkBlue),
    ("dark_green", TeamColor::DarkGreen),
    ("dark_aqua", TeamColor::DarkAqua),
    ("dark_red", TeamColor::DarkRed),
    ("dark_purple", TeamColor::DarkPurple),
    ("gold", TeamColor::Gold),
    ("gray", TeamColor::Gray),
    ("dark_gray", TeamColor::DarkGray),
    ("blue", TeamColor::Blue),
    ("green", TeamColor::Green),
    ("aqua", TeamColor::Aqua),
    ("red", TeamColor::Red),
    ("light_purple", TeamColor::LightPurple),
    ("yellow", TeamColor::Yellow),
    ("white", TeamColor::White),
];

pub(super) const NAMETAG_VISIBILITY: [(&str, NameTagVisibility); 4] = [
    ("always", NameTagVisibility::Always),
    ("never", NameTagVisibility::Never),
    ("hideForOtherTeams", NameTagVisibility::HideForOtherTeams),
    ("hideForOwnTeam", NameTagVisibility::HideForOwnTeam),
];

pub(super) const COLLISION_RULES: [(&str, TeamCollision); 4] = [
    ("always", TeamCollision::Always),
    ("never", TeamCollision::Never),
    ("pushOtherTeams", TeamCollision::PushOtherTeams),
    ("pushOwnTeam", TeamCollision::PushOwnTeam),
];

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Appearance {
    title: Text,
    prefix: Text,
    suffix: Text,
    color: TeamColor,
    visibility: NameTagVisibility,
    collision: TeamCollision,
    see_friendly_invisible: bool,
    friendly_fire: bool,
}

pub(super) enum Cosmetic {
    Title(Box<Text>),
    Prefix(Box<Text>),
    Suffix(Box<Text>),
    Color(TeamColor),
    Visibility(NameTagVisibility),
    Collision(TeamCollision),
    SeeFriendlyInvisible(bool),
    FriendlyFire(bool),
}

impl Appearance {
    fn new(title: Text) -> Self {
        Self {
            title,
            prefix: Text::literal(""),
            suffix: Text::literal(""),
            color: TeamColor::White,
            visibility: NameTagVisibility::Always,
            collision: TeamCollision::Always,
            see_friendly_invisible: false,
            friendly_fire: true,
        }
    }
    fn parameters(&self) -> TeamParameters<'_> {
        TeamParameters {
            display: &self.title,
            prefix: &self.prefix,
            suffix: &self.suffix,
            friendly_fire: self.friendly_fire,
            see_friendly_invisible: self.see_friendly_invisible,
            visibility: self.visibility,
            collision: self.collision,
            color: self.color,
        }
    }
    fn change(&mut self, cosmetic: Cosmetic) -> bool {
        match cosmetic {
            Cosmetic::Title(next) if self.title != *next => self.title = *next,
            Cosmetic::Prefix(next) if self.prefix != *next => self.prefix = *next,
            Cosmetic::Suffix(next) if self.suffix != *next => self.suffix = *next,
            Cosmetic::Color(next) if self.color != next => self.color = next,
            Cosmetic::Visibility(next) if self.visibility != next => self.visibility = next,
            Cosmetic::Collision(next) if self.collision != next => self.collision = next,
            Cosmetic::FriendlyFire(next) if self.friendly_fire != next => self.friendly_fire = next,
            Cosmetic::SeeFriendlyInvisible(next) if self.see_friendly_invisible != next => {
                self.see_friendly_invisible = next;
            }
            _ => return false,
        }
        true
    }
}

const MAX_TEAMS: usize = 32;
const MAX_MEMBERS: usize = 64;

#[derive(Default)]
pub(super) struct Teams {
    teams: BTreeMap<String, Team>,
    ownership: BTreeMap<String, String>,
}

struct Team {
    appearance: Appearance,
    members: BTreeSet<String>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Create {
        team: String,
        appearance: Box<Appearance>,
        members: Vec<String>,
    },
    Remove {
        team: String,
    },
    Change {
        team: String,
        appearance: Box<Appearance>,
    },
    Join {
        team: String,
        member: String,
    },
    Leave {
        team: String,
        member: String,
    },
    Empty {
        team: String,
        members: Vec<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Error {
    InvalidName,
    AlreadyExists,
    TooManyTeams,
    UnknownTeam,
    TooManyMembers,
    Unassigned,
}

fn valid(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name != "*"
        && !name.starts_with('@')
        && name.encode_utf16().count() <= max
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl Teams {
    pub(super) fn create(&mut self, team: &str, title: Text) -> Result<Event, Error> {
        if !valid(team, 16) {
            return Err(Error::InvalidName);
        }
        if self.teams.contains_key(team) {
            return Err(Error::AlreadyExists);
        }
        if self.teams.len() >= MAX_TEAMS {
            return Err(Error::TooManyTeams);
        }
        let appearance = Appearance::new(title);
        let event = Event::Create {
            team: team.to_owned(),
            appearance: Box::new(appearance.clone()),
            members: Vec::new(),
        };
        self.teams.insert(
            team.to_owned(),
            Team {
                appearance,
                members: BTreeSet::new(),
            },
        );
        Ok(event)
    }
    pub(super) fn modify(&mut self, team: &str, cosmetic: Cosmetic) -> Result<Option<Event>, Error> {
        let state = self.teams.get_mut(team).ok_or(Error::UnknownTeam)?;
        if !state.appearance.change(cosmetic) {
            return Ok(None);
        }
        Ok(Some(Event::Change {
            team: team.to_owned(),
            appearance: Box::new(state.appearance.clone()),
        }))
    }

    pub(super) fn remove(&mut self, team: &str) -> Result<Event, Error> {
        let removed = self.teams.remove(team).ok_or(Error::UnknownTeam)?;
        for member in removed.members {
            self.ownership.remove(&member);
        }
        Ok(Event::Remove {
            team: team.to_owned(),
        })
    }
    pub(super) fn join(&mut self, team: &str, member: &str) -> Result<Vec<Event>, Error> {
        if !valid(member, 40) {
            return Err(Error::InvalidName);
        }
        let target = self.teams.get(team).ok_or(Error::UnknownTeam)?;
        let old = self.ownership.get(member);
        if old.is_some_and(|old| old == team) {
            return Ok(Vec::new());
        }
        if target.members.len() >= MAX_MEMBERS {
            return Err(Error::TooManyMembers);
        }
        let mut events = Vec::with_capacity(2);
        if let Some(old) = old.cloned() {
            self.teams
                .get_mut(&old)
                .expect("ownership refers to a team")
                .members
                .remove(member);
            events.push(Event::Leave {
                team: old,
                member: member.to_owned(),
            });
        }
        self.teams
            .get_mut(team)
            .expect("target remains live")
            .members
            .insert(member.to_owned());
        self.ownership.insert(member.to_owned(), team.to_owned());
        events.push(Event::Join {
            team: team.to_owned(),
            member: member.to_owned(),
        });
        Ok(events)
    }
    pub(super) fn leave(&mut self, member: &str) -> Result<Event, Error> {
        if !valid(member, 40) {
            return Err(Error::InvalidName);
        }
        let team = self.ownership.remove(member).ok_or(Error::Unassigned)?;
        self.teams
            .get_mut(&team)
            .expect("ownership refers to a team")
            .members
            .remove(member);
        Ok(Event::Leave {
            team,
            member: member.to_owned(),
        })
    }
    /// Team chat follows exact scoreboard holder membership, not display names.
    pub(super) fn chat_context(&self, member: &str) -> Option<(&str, &Text)> {
        let id = self.ownership.get(member)?;
        let state = self.teams.get(id)?;
        Some((id, &state.appearance.title))
    }

    /// The current scoreboard membership is authoritative, never a client team name.
    pub(super) fn blocks_friendly_hit(&self, attacker: &str, target: &str) -> bool {
        let Some(team) = self.ownership.get(attacker) else {
            return false;
        };
        self.ownership.get(target) == Some(team)
            && self
                .teams
                .get(team)
                .is_some_and(|team| !team.appearance.friendly_fire)
    }

    pub(super) fn members(&self, team: &str) -> Result<Vec<&str>, Error> {
        let state = self.teams.get(team).ok_or(Error::UnknownTeam)?;
        Ok(state.members.iter().map(String::as_str).collect())
    }

    pub(super) fn empty(&mut self, team: &str) -> Result<Option<Event>, Error> {
        let state = self.teams.get_mut(team).ok_or(Error::UnknownTeam)?;
        if state.members.is_empty() {
            return Ok(None);
        }
        let members: Vec<_> = std::mem::take(&mut state.members).into_iter().collect();
        for member in &members {
            self.ownership.remove(member);
        }
        Ok(Some(Event::Empty {
            team: team.to_owned(),
            members,
        }))
    }

    pub(super) fn ids(&self) -> impl Iterator<Item = &str> {
        self.teams.keys().map(String::as_str)
    }
    /// Default empty sends nothing. Only explicit assignments are included;
    /// transport disconnects neither add nor delete literal team assignments.
    pub(super) fn snapshot(&self) -> Vec<Event> {
        self.teams
            .iter()
            .map(|(team, state)| Event::Create {
                team: team.clone(),
                appearance: Box::new(state.appearance.clone()),
                members: state.members.iter().cloned().collect(),
            })
            .collect()
    }
}

pub(super) struct Wire<'a>(pub(super) &'a Event);

impl Wire<'_> {
    fn with<R>(&self, send: impl FnOnce(morecore_protocol::packets::team::TeamPacket<'_>) -> R) -> R {
        use morecore_protocol::packets::team::{TeamAction, TeamPacket};
        match self.0 {
            Event::Create {
                team,
                appearance,
                members,
            } => {
                let members: Vec<_> = members.iter().map(String::as_str).collect();
                send(TeamPacket {
                    team,
                    action: TeamAction::Create {
                        parameters: appearance.parameters(),
                        members: &members,
                    },
                })
            }
            Event::Change { team, appearance } => send(TeamPacket {
                team,
                action: TeamAction::Change(appearance.parameters()),
            }),
            Event::Remove { team } => send(TeamPacket {
                team,
                action: TeamAction::Remove,
            }),
            Event::Join { team, member } => send(TeamPacket {
                team,
                action: TeamAction::Join(&[member.as_str()]),
            }),
            Event::Leave { team, member } => send(TeamPacket {
                team,
                action: TeamAction::Leave(&[member.as_str()]),
            }),
            Event::Empty { team, members } => {
                let members: Vec<_> = members.iter().map(String::as_str).collect();
                send(TeamPacket {
                    team,
                    action: TeamAction::Leave(&members),
                })
            }
        }
    }
}

impl morecore_protocol::packets::Clientbound for Wire<'_> {
    const NAME: &'static str = "teams";
    fn id(&self, v: morecore_types::ProtocolVersion) -> Option<i32> {
        morecore_data::packets::PlayS2C::Teams.id(v)
    }
    fn encode_body(
        &self,
        out: &mut Vec<u8>,
        v: morecore_types::ProtocolVersion,
    ) -> Result<(), morecore_protocol::error::EncodeError> {
        self.with(|packet| morecore_protocol::packets::Clientbound::encode_body(&packet, out, v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_friendly_fire_follows_live_membership_and_deduplicates_metadata() {
        let mut teams = Teams::default();
        for team in ["a", "b"] {
            teams.create(team, Text::literal(team)).unwrap();
        }
        teams.join("a", "First").unwrap();
        teams.join("a", "Second").unwrap();
        assert!(!teams.blocks_friendly_hit("First", "Second"));
        let event = teams.modify("a", Cosmetic::FriendlyFire(false)).unwrap().unwrap();
        let Event::Change { appearance, .. } = event else {
            panic!("team change")
        };
        assert!(!appearance.parameters().friendly_fire);
        assert!(
            teams
                .modify("a", Cosmetic::FriendlyFire(false))
                .unwrap()
                .is_none()
        );
        assert!(teams.blocks_friendly_hit("First", "Second"));
        assert!(!teams.blocks_friendly_hit("First", "second"));
        teams.join("b", "Second").unwrap();
        assert!(!teams.blocks_friendly_hit("First", "Second"));
        teams.join("a", "Second").unwrap();
        assert!(teams.blocks_friendly_hit("Second", "First"));
        teams.modify("a", Cosmetic::FriendlyFire(true)).unwrap();
        assert!(!teams.blocks_friendly_hit("Second", "First"));
    }

    #[test]
    fn exact_team_collision_rule_deduplicates_and_is_copied_into_join_snapshot() {
        let mut teams = Teams::default();
        let create = teams.create("a", Text::literal("A")).unwrap();
        let Event::Create { appearance, .. } = create else {
            panic!("team create")
        };
        assert_eq!(appearance.parameters().collision, TeamCollision::Always);
        assert!(
            teams
                .modify("a", Cosmetic::Collision(TeamCollision::Always))
                .unwrap()
                .is_none()
        );
        for (_, collision) in COLLISION_RULES.into_iter().skip(1) {
            let change = teams
                .modify("a", Cosmetic::Collision(collision))
                .unwrap()
                .unwrap();
            let Event::Change { appearance, .. } = change else {
                panic!("team change")
            };
            assert_eq!(appearance.parameters().collision, collision);
            assert_eq!(appearance.parameters().visibility, NameTagVisibility::Always);
            assert!(
                teams
                    .modify("a", Cosmetic::Collision(collision))
                    .unwrap()
                    .is_none()
            );
        }
        let prior = teams.snapshot();
        let [
            Event::Create {
                appearance, members, ..
            },
        ] = prior.as_slice()
        else {
            panic!("team snapshot")
        };
        assert_eq!(appearance.parameters().collision, TeamCollision::PushOwnTeam);
        assert!(members.is_empty());
    }

    #[test]
    fn chat_membership_uses_exact_ids_and_follows_transfer_and_removal() {
        let mut teams = Teams::default();
        for team in ["a", "b"] {
            teams.create(team, Text::literal("Equal title")).unwrap();
        }
        teams.join("a", "SomePlayer").unwrap();
        assert_eq!(teams.chat_context("SomePlayer").map(|(id, _)| id), Some("a"));
        assert_eq!(teams.chat_context("someplayer"), None);
        teams.join("b", "SomePlayer").unwrap();
        teams
            .modify("b", Cosmetic::Title(Box::new(Text::literal("Latest title"))))
            .unwrap();
        let (id, title) = teams.chat_context("SomePlayer").unwrap();
        assert_eq!((id, title.to_plain()), ("b", "Latest title".to_owned()));
        teams.remove("b").unwrap();
        assert_eq!(teams.chat_context("SomePlayer"), None);
    }

    #[test]
    fn listing_and_empty_use_sorted_members_and_release_ownership() {
        let mut teams = Teams::default();
        for team in ["a", "b"] {
            teams.create(team, Text::literal(team)).unwrap();
        }
        for member in ["Zulu", "Alpha"] {
            teams.join("a", member).unwrap();
        }
        assert_eq!(teams.members("a").unwrap(), ["Alpha", "Zulu"]);
        assert_eq!(teams.empty("missing"), Err(Error::UnknownTeam));
        assert_eq!(teams.members("a").unwrap(), ["Alpha", "Zulu"]);
        assert_eq!(
            teams.empty("a").unwrap(),
            Some(Event::Empty {
                team: "a".into(),
                members: vec!["Alpha".into(), "Zulu".into()],
            })
        );
        assert_eq!(teams.empty("a").unwrap(), None);
        assert!(teams.members("a").unwrap().is_empty());
        assert_eq!(
            teams.join("b", "Alpha").unwrap(),
            [Event::Join {
                team: "b".into(),
                member: "Alpha".into(),
            }]
        );
    }

    #[test]
    fn exact_transfer_leave_ownership_and_stable_active_snapshot() {
        let mut teams = Teams::default();
        assert!(teams.snapshot().is_empty());
        teams.create("b", Text::literal("B")).unwrap();
        teams.create("a", Text::literal("A")).unwrap();
        assert_eq!(teams.ids().collect::<Vec<_>>(), ["a", "b"]);
        teams.join("a", "member").unwrap();
        assert!(teams.join("a", "member").unwrap().is_empty());
        assert_eq!(
            teams.join("b", "member").unwrap(),
            [
                Event::Leave {
                    team: "a".into(),
                    member: "member".into()
                },
                Event::Join {
                    team: "b".into(),
                    member: "member".into()
                },
            ]
        );
        assert_eq!(
            teams.snapshot(),
            [
                Event::Create {
                    team: "a".into(),
                    appearance: Box::new(Appearance::new(Text::literal("A"))),
                    members: vec![]
                },
                Event::Create {
                    team: "b".into(),
                    appearance: Box::new(Appearance::new(Text::literal("B"))),
                    members: vec!["member".into()]
                },
            ]
        );
        teams.remove("b").unwrap();
        assert_eq!(teams.leave("member"), Err(Error::Unassigned));
    }
    #[test]
    fn full_target_keeps_previous_member_and_rejects_selector() {
        let mut teams = Teams::default();
        for team in ["a", "b"] {
            teams.create(team, Text::literal(team)).unwrap();
        }
        teams.join("a", "member").unwrap();
        for n in 0..MAX_MEMBERS {
            teams.join("b", &format!("user{n}")).unwrap();
        }
        assert_eq!(teams.join("b", "member"), Err(Error::TooManyMembers));
        assert_eq!(teams.join("a", "@a"), Err(Error::InvalidName));
        assert_eq!(
            teams.leave("member").unwrap(),
            Event::Leave {
                team: "a".into(),
                member: "member".into()
            }
        );
    }
    #[test]
    fn visibility_updates_stay_cosmetic_and_appear_on_join() {
        let mut teams = Teams::default();
        teams.create("a", Text::literal("A")).unwrap();
        teams.join("a", "Alice").unwrap();
        assert_eq!(
            teams.modify("a", Cosmetic::Visibility(NameTagVisibility::Always)),
            Ok(None)
        );
        for (_, next) in NAMETAG_VISIBILITY.into_iter().skip(1) {
            let Some(Event::Change { appearance, .. }) =
                teams.modify("a", Cosmetic::Visibility(next)).unwrap()
            else {
                panic!("expected exactly one appearance update");
            };
            assert_eq!(appearance.parameters().visibility, next);
            assert!(appearance.parameters().friendly_fire);
            assert!(!appearance.parameters().see_friendly_invisible);
            assert_eq!(appearance.parameters().collision, TeamCollision::Always);
            assert_eq!(teams.modify("a", Cosmetic::Visibility(next)), Ok(None));
            assert!(matches!(&teams.snapshot()[0],
                Event::Create { appearance: now, members, .. } if *now == appearance && members == &["Alice"]
            ));
        }
    }

    #[test]
    fn cosmetic_change_preserves_members_and_is_deduplicated() {
        let mut teams = Teams::default();
        teams.create("a", Text::literal("original")).unwrap();
        teams.join("a", "holder").unwrap();
        assert!(
            teams
                .modify("a", Cosmetic::Prefix(Box::new(Text::literal("P"))))
                .unwrap()
                .is_some()
        );
        assert!(
            teams
                .modify("a", Cosmetic::Color(TeamColor::Blue))
                .unwrap()
                .is_some()
        );
        assert!(
            teams
                .modify("a", Cosmetic::Color(TeamColor::Blue))
                .unwrap()
                .is_none()
        );
        let update = teams
            .modify("a", Cosmetic::Title(Box::new(Text::literal("renamed"))))
            .unwrap()
            .unwrap();
        let Event::Change { appearance, .. } = update else {
            panic!("expected change");
        };
        assert_eq!(appearance.prefix, Text::literal("P"));
        assert_eq!(appearance.color, TeamColor::Blue);
        assert!(
            matches!(&teams.snapshot()[0], Event::Create{appearance:current,members,..}
            if appearance==*current && members== &["holder"])
        );
        assert!(appearance.parameters().friendly_fire);
        assert_eq!(appearance.parameters().collision, TeamCollision::Always);
    }
    #[test]
    fn friendly_invisible_team_flag_is_deduplicated_and_snapshotted() {
        let mut teams = Teams::default();
        teams.create("a", Text::literal("A")).unwrap();
        let change = |allow| Cosmetic::SeeFriendlyInvisible(allow);
        assert!(teams.modify("a", change(false)).unwrap().is_none());
        let Some(Event::Change { appearance, .. }) = teams.modify("a", change(true)).unwrap() else {
            panic!("expected change");
        };
        let parameters = appearance.parameters();
        assert!(parameters.see_friendly_invisible);
        assert!(parameters.friendly_fire);
        assert_eq!(parameters.collision, TeamCollision::Always);
        assert_eq!(parameters.visibility, NameTagVisibility::Always);
        assert!(teams.modify("a", change(true)).unwrap().is_none());
        assert!(
            matches!(&teams.snapshot()[0], Event::Create { appearance, .. } if appearance.parameters().see_friendly_invisible)
        );
        assert!(teams.modify("a", change(false)).unwrap().is_some());
        assert!(
            matches!(&teams.snapshot()[0], Event::Create { appearance, .. } if !appearance.parameters().see_friendly_invisible)
        );
    }
}
