//! Volatile, explicit team definitions and cosmetic wire membership only.

use std::collections::{BTreeMap, BTreeSet};

use morecore_text::Text;

const MAX_TEAMS: usize = 32;
const MAX_MEMBERS: usize = 64;

#[derive(Default)]
pub(super) struct Teams {
    teams: BTreeMap<String, Team>,
    ownership: BTreeMap<String, String>,
}

struct Team {
    title: Text,
    members: BTreeSet<String>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Event {
    Create {
        team: String,
        title: Box<Text>,
        members: Vec<String>,
    },
    Remove {
        team: String,
    },
    Join {
        team: String,
        member: String,
    },
    Leave {
        team: String,
        member: String,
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
        let event = Event::Create {
            team: team.to_owned(),
            title: Box::new(title.clone()),
            members: Vec::new(),
        };
        self.teams.insert(
            team.to_owned(),
            Team {
                title,
                members: BTreeSet::new(),
            },
        );
        Ok(event)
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
                title: Box::new(state.title.clone()),
                members: state.members.iter().cloned().collect(),
            })
            .collect()
    }
}

pub(super) struct Wire<'a>(pub(super) &'a Event);

impl Wire<'_> {
    fn with<R>(&self, send: impl FnOnce(morecore_protocol::packets::team::TeamPacket<'_>) -> R) -> R {
        use morecore_protocol::packets::team::{
            NameTagVisibility, TeamAction, TeamCollision, TeamColor, TeamPacket, TeamParameters,
        };
        match self.0 {
            Event::Create { team, title, members } => {
                let plain = Text::literal("");
                let members: Vec<_> = members.iter().map(String::as_str).collect();
                send(TeamPacket {
                    team,
                    action: TeamAction::Create {
                        parameters: TeamParameters {
                            display: title,
                            prefix: &plain,
                            suffix: &plain,
                            friendly_fire: true,
                            see_friendly_invisible: false,
                            visibility: NameTagVisibility::Always,
                            collision: TeamCollision::Always,
                            color: TeamColor::White,
                        },
                        members: &members,
                    },
                })
            }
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
                    title: Box::new(Text::literal("A")),
                    members: vec![]
                },
                Event::Create {
                    team: "b".into(),
                    title: Box::new(Text::literal("B")),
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
}
