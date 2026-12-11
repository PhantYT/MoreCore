//! Bounded native team packet codec. No team state or commands are installed.

use std::collections::BTreeSet;

use morecore_data::packets::PlayS2C;
use morecore_text::Text;
use morecore_types::ProtocolVersion;

use super::{Clientbound, write_text};
use crate::{codec::Write, error::EncodeError};

const MAX_TEAM: usize = 16;
const MAX_MEMBER: usize = 40;
const MAX_MEMBERS: usize = 64;
const MAX_TEXT_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TeamColor {
    Black,
    DarkBlue,
    DarkGreen,
    DarkAqua,
    DarkRed,
    DarkPurple,
    Gold,
    Gray,
    DarkGray,
    Blue,
    Green,
    Aqua,
    Red,
    LightPurple,
    Yellow,
    White,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NameTagVisibility {
    Always,
    Never,
    HideForOtherTeams,
    HideForOwnTeam,
}

impl NameTagVisibility {
    fn legacy(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Never => "never",
            Self::HideForOtherTeams => "hideForOtherTeams",
            Self::HideForOwnTeam => "hideForOwnTeam",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum TeamCollision {
    Always,
    Never,
    PushOtherTeams,
    PushOwnTeam,
}

impl TeamCollision {
    fn legacy(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::Never => "never",
            Self::PushOtherTeams => "pushOtherTeams",
            Self::PushOwnTeam => "pushOwnTeam",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeamParameters<'a> {
    pub display: &'a Text,
    pub prefix: &'a Text,
    pub suffix: &'a Text,
    pub friendly_fire: bool,
    pub see_friendly_invisible: bool,
    pub visibility: NameTagVisibility,
    pub collision: TeamCollision,
    pub color: TeamColor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TeamAction<'a> {
    Create {
        parameters: TeamParameters<'a>,
        members: &'a [&'a str],
    },
    Remove,
    Change(TeamParameters<'a>),
    Join(&'a [&'a str]),
    Leave(&'a [&'a str]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeamPacket<'a> {
    pub team: &'a str,
    pub action: TeamAction<'a>,
}

fn valid_name(name: &str, max: usize) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= max
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
}

impl Clientbound for TeamPacket<'_> {
    const NAME: &'static str = "teams";

    fn id(&self, version: ProtocolVersion) -> Option<i32> {
        PlayS2C::Teams.id(version)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if !valid_name(self.team, MAX_TEAM) {
            return Err(EncodeError::Unrepresentable("team name", v.name()));
        }
        let (mode, parameters, members) = match self.action {
            TeamAction::Create { parameters, members } => (0, Some(parameters), Some(members)),
            TeamAction::Remove => (1, None, None),
            TeamAction::Change(parameters) => (2, Some(parameters), None),
            TeamAction::Join(members) => (3, None, Some(members)),
            TeamAction::Leave(members) => (4, None, Some(members)),
        };
        if let Some(members) = members {
            let mut seen = BTreeSet::new();
            if members.len() > MAX_MEMBERS
                || (mode != 0 && members.is_empty())
                || members
                    .iter()
                    .any(|name| !valid_name(name, MAX_MEMBER) || !seen.insert(*name))
            {
                return Err(EncodeError::Unrepresentable("team members", v.name()));
            }
        }
        let mut tail = Vec::new();
        if let Some(p) = parameters {
            write_text(&mut tail, p.display, v)?;
            tail.write_u8(u8::from(p.friendly_fire) | (u8::from(p.see_friendly_invisible) << 1));
            if v == ProtocolVersion::V1_21_11 {
                tail.write_varint(p.visibility as i32);
                tail.write_varint(p.collision as i32);
            } else {
                tail.write_string_checked(p.visibility.legacy(), 32)?;
                tail.write_string_checked(p.collision.legacy(), 32)?;
            }
            tail.write_varint(p.color as i32);
            write_text(&mut tail, p.prefix, v)?;
            write_text(&mut tail, p.suffix, v)?;
            if tail.len() > MAX_TEXT_BYTES {
                return Err(EncodeError::Unrepresentable("team parameters length", v.name()));
            }
        }
        if let Some(members) = members {
            tail.write_varint(members.len() as i32);
            for name in members {
                tail.write_string_checked(name, MAX_MEMBER)?;
            }
        }
        out.write_string_checked(self.team, MAX_TEAM)?;
        out.write_u8(mode);
        out.write_bytes(&tail);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use morecore_nbt::{ReadLimits, Tag, read_network_tag};

    use super::*;
    use crate::{codec::Reader, packets::encode};
    use ProtocolVersion::{V1_16_5, V1_21_4, V1_21_11};

    const LAYOUTS: [(ProtocolVersion, i32); 3] = [(V1_16_5, 0x4c), (V1_21_4, 0x67), (V1_21_11, 0x6b)];

    fn title(r: &mut Reader<'_>, v: ProtocolVersion, expected: &str) {
        if v == V1_16_5 {
            let raw = r.string(262_144).unwrap();
            assert!(raw == format!(r#""{expected}""#) || raw == format!(r#"{{"text":"{expected}"}}"#));
        } else {
            let mut raw = r.rest();
            let text = read_network_tag(&mut raw, ReadLimits::default())
                .unwrap()
                .unwrap();
            match text {
                Tag::String(text) => assert_eq!(text, expected),
                Tag::Compound(c) => assert_eq!(c.get("text"), Some(&Tag::String(expected.into()))),
                other => panic!("unexpected team title: {other:?}"),
            }
            *r = Reader::new(raw);
        }
    }

    #[test]
    fn native_team_modes_and_parameter_layouts() {
        let display = Text::literal("Round 一");
        let prefix = Text::literal("P");
        let suffix = Text::literal("S");
        let p = TeamParameters {
            display: &display,
            prefix: &prefix,
            suffix: &suffix,
            friendly_fire: true,
            see_friendly_invisible: true,
            visibility: NameTagVisibility::HideForOtherTeams,
            collision: TeamCollision::PushOwnTeam,
            color: TeamColor::Red,
        };
        for (v, id) in LAYOUTS {
            for (action, mode) in [
                (
                    TeamAction::Create {
                        parameters: p,
                        members: &["Alice", "Bob"],
                    },
                    0,
                ),
                (TeamAction::Remove, 1),
                (TeamAction::Change(p), 2),
                (TeamAction::Join(&["Alice", "Bob"]), 3),
                (TeamAction::Leave(&["Alice", "Bob"]), 4),
            ] {
                let wire = encode(&TeamPacket { team: "red", action }, v).unwrap();
                let mut r = Reader::new(&wire);
                assert_eq!(r.varint(), Ok(id));
                assert_eq!(r.string(16).unwrap(), "red");
                assert_eq!(r.u8(), Ok(mode));
                if matches!(mode, 0 | 2) {
                    title(&mut r, v, "Round 一");
                    assert_eq!(r.u8(), Ok(3));
                    if v == V1_21_11 {
                        assert_eq!(r.varint(), Ok(2));
                        assert_eq!(r.varint(), Ok(3));
                    } else {
                        assert_eq!(r.string(32).unwrap(), "hideForOtherTeams");
                        assert_eq!(r.string(32).unwrap(), "pushOwnTeam");
                    }
                    assert_eq!(r.varint(), Ok(12));
                    title(&mut r, v, "P");
                    title(&mut r, v, "S");
                }
                if matches!(mode, 0 | 3 | 4) {
                    assert_eq!(r.varint(), Ok(2));
                    assert_eq!(r.string(40).unwrap(), "Alice");
                    assert_eq!(r.string(40).unwrap(), "Bob");
                }
                r.finish().unwrap();
            }
        }
    }

    #[test]
    fn team_rejects_duplicate_empty_oversize_members_without_partial_body() {
        let many = ["x"; 65];
        let long = "x".repeat(41);
        for (v, _) in LAYOUTS {
            for members in [
                &[][..],
                &["x", "x"][..],
                &["bad name"][..],
                &[long.as_str()][..],
                &many[..],
            ] {
                let mut out = vec![0x71];
                let p = TeamPacket {
                    team: "red",
                    action: TeamAction::Join(members),
                };
                assert_eq!(
                    p.encode_body(&mut out, v),
                    Err(EncodeError::Unrepresentable("team members", v.name()))
                );
                assert_eq!(out, [0x71]);
            }
        }
    }
}
