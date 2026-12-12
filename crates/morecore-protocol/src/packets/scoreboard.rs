//! Native scoreboard wire packets for bounded, explicitly named objectives.
//! No server scoreboard, scoreboard command, memberships, or unsolicited traffic.

use morecore_data::packets::PlayS2C;
use morecore_nbt::Compound;
use morecore_text::{Color, Text};
use morecore_types::ProtocolVersion;

use super::{Clientbound, write_text};
use crate::codec::Write;
use crate::error::EncodeError;

use ProtocolVersion::V1_16_5;

const MAX_OBJECTIVE: usize = 16;
const MAX_HOLDER: usize = 40;
const MAX_TITLE_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScoreRender {
    Integer,
    Hearts,
}

/// Native objective display slots. Team sidebars are chosen by the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScoreSlot {
    List = 0,
    Sidebar = 1,
    BelowName = 2,
    TeamBlack = 3,
    TeamDarkBlue = 4,
    TeamDarkGreen = 5,
    TeamDarkAqua = 6,
    TeamDarkRed = 7,
    TeamDarkPurple = 8,
    TeamGold = 9,
    TeamGray = 10,
    TeamDarkGray = 11,
    TeamBlue = 12,
    TeamGreen = 13,
    TeamAqua = 14,
    TeamRed = 15,
    TeamLightPurple = 16,
    TeamYellow = 17,
    TeamWhite = 18,
}

impl ScoreSlot {
    pub const NAMED: [(Self, &'static str); 19] = [
        (Self::List, "list"),
        (Self::Sidebar, "sidebar"),
        (Self::BelowName, "below_name"),
        (Self::TeamBlack, "sidebar.team.black"),
        (Self::TeamDarkBlue, "sidebar.team.dark_blue"),
        (Self::TeamDarkGreen, "sidebar.team.dark_green"),
        (Self::TeamDarkAqua, "sidebar.team.dark_aqua"),
        (Self::TeamDarkRed, "sidebar.team.dark_red"),
        (Self::TeamDarkPurple, "sidebar.team.dark_purple"),
        (Self::TeamGold, "sidebar.team.gold"),
        (Self::TeamGray, "sidebar.team.gray"),
        (Self::TeamDarkGray, "sidebar.team.dark_gray"),
        (Self::TeamBlue, "sidebar.team.blue"),
        (Self::TeamGreen, "sidebar.team.green"),
        (Self::TeamAqua, "sidebar.team.aqua"),
        (Self::TeamRed, "sidebar.team.red"),
        (Self::TeamLightPurple, "sidebar.team.light_purple"),
        (Self::TeamYellow, "sidebar.team.yellow"),
        (Self::TeamWhite, "sidebar.team.white"),
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        if name == "belowName" {
            return Some(Self::BelowName);
        }
        Self::NAMED
            .iter()
            .find_map(|&(slot, key)| (name == key).then_some(slot))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObjectiveAction<'a> {
    Add { title: &'a Text, render: ScoreRender },
    Remove,
    Update { title: &'a Text, render: ScoreRender },
}

/// Bounded, noninteractive style of a numeric score. There is no component
/// content, event, or selector inside a styled number wire payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScoreNumberStyle {
    pub color: Option<Color>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underlined: Option<bool>,
    pub strikethrough: Option<bool>,
    pub obfuscated: Option<bool>,
}

impl ScoreNumberStyle {
    fn nbt(self) -> Compound {
        let mut style = Compound::new();
        if let Some(color) = self.color {
            style.insert("color", color.to_string());
        }
        for (field, flag) in [
            ("bold", self.bold),
            ("italic", self.italic),
            ("underlined", self.underlined),
            ("strikethrough", self.strikethrough),
            ("obfuscated", self.obfuscated),
        ] {
            if let Some(flag) = flag {
                style.insert(field, i8::from(flag));
            }
        }
        style
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScoreNumberFormat<'a> {
    Blank,
    Styled(ScoreNumberStyle),
    Fixed(&'a Text),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScoreObjective<'a> {
    pub name: &'a str,
    pub action: ObjectiveAction<'a>,
    pub number_format: Option<ScoreNumberFormat<'a>>,
}

fn check_name(s: &str, max: usize, field: &'static str, v: ProtocolVersion) -> Result<(), EncodeError> {
    if s.is_empty() || s.encode_utf16().count() > max || s.chars().any(char::is_control) {
        return Err(EncodeError::Unrepresentable(field, v.name()));
    }
    Ok(())
}

fn number_format_payload(
    format: Option<ScoreNumberFormat<'_>>,
    v: ProtocolVersion,
) -> Result<Vec<u8>, EncodeError> {
    let mut bytes = Vec::new();
    match format {
        Some(ScoreNumberFormat::Styled(style)) => bytes.write_nbt(&style.nbt(), v)?,
        Some(ScoreNumberFormat::Fixed(text)) => {
            write_text(&mut bytes, text, v)?;
            if bytes.len() > MAX_TITLE_BYTES {
                return Err(EncodeError::Unrepresentable(
                    "scoreboard fixed number text length",
                    v.name(),
                ));
            }
        }
        _ => {}
    }
    Ok(bytes)
}

fn write_number_format(out: &mut Vec<u8>, format: Option<ScoreNumberFormat<'_>>, payload: &[u8]) {
    out.write_bool(format.is_some());
    match format {
        None => {}
        Some(ScoreNumberFormat::Blank) => out.write_varint(0),
        Some(ScoreNumberFormat::Styled(_)) => {
            out.write_varint(1);
            out.write_bytes(payload);
        }
        Some(ScoreNumberFormat::Fixed(_)) => {
            out.write_varint(2);
            out.write_bytes(payload);
        }
    }
}

impl Clientbound for ScoreObjective<'_> {
    const NAME: &'static str = "scoreboard_objective";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::ScoreboardObjective.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        check_name(self.name, MAX_OBJECTIVE, "scoreboard objective name", v)?;
        let (action, render, title) = match self.action {
            ObjectiveAction::Add { title, render } => (0, Some(render), Some(title)),
            ObjectiveAction::Remove => (1, None, None),
            ObjectiveAction::Update { title, render } => (2, Some(render), Some(title)),
        };
        let mut title_bytes = Vec::new();
        if let Some(title) = title {
            write_text(&mut title_bytes, title, v)?;
            if title_bytes.len() > MAX_TITLE_BYTES {
                return Err(EncodeError::Unrepresentable(
                    "scoreboard objective title length",
                    v.name(),
                ));
            }
        }
        let format_payload = if v != V1_16_5 && render.is_some() {
            number_format_payload(self.number_format, v)?
        } else {
            Vec::new()
        };
        out.write_string_checked(self.name, MAX_OBJECTIVE)?;
        out.write_u8(action);
        if let Some(render) = render {
            out.write_bytes(&title_bytes);
            out.write_varint(render as i32);
            if v != V1_16_5 {
                write_number_format(out, self.number_format, &format_payload);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScoreDisplay<'a> {
    pub slot: ScoreSlot,
    /// None explicitly clears this slot: clients expect an empty objective string.
    pub objective: Option<&'a str>,
}

impl Clientbound for ScoreDisplay<'_> {
    const NAME: &'static str = "scoreboard_display_objective";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::ScoreboardDisplayObjective.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        if let Some(name) = self.objective {
            check_name(name, MAX_OBJECTIVE, "scoreboard objective name", v)?;
        }
        if v == V1_16_5 {
            out.write_u8(self.slot as u8);
        } else {
            out.write_varint(self.slot as i32);
        }
        out.write_string_checked(self.objective.unwrap_or(""), MAX_OBJECTIVE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SetScore<'a> {
    pub holder: &'a str,
    pub objective: &'a str,
    pub value: i32,
    pub display_name: Option<&'a Text>,
    pub number_format: Option<ScoreNumberFormat<'a>>,
}

impl Clientbound for SetScore<'_> {
    const NAME: &'static str = "scoreboard_score";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        PlayS2C::ScoreboardScore.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        check_name(self.holder, MAX_HOLDER, "scoreboard holder", v)?;
        check_name(self.objective, MAX_OBJECTIVE, "scoreboard objective name", v)?;
        let format_payload = if v != V1_16_5 {
            number_format_payload(self.number_format, v)?
        } else {
            Vec::new()
        };
        let mut display_bytes = Vec::new();
        if v != V1_16_5 {
            if let Some(display_name) = self.display_name {
                write_text(&mut display_bytes, display_name, v)?;
                if display_bytes.len() > MAX_TITLE_BYTES {
                    return Err(EncodeError::Unrepresentable(
                        "scoreboard row display name length",
                        v.name(),
                    ));
                }
            }
        }
        out.write_string_checked(self.holder, MAX_HOLDER)?;
        if v == V1_16_5 {
            out.write_varint(0); // create/change score
        }
        out.write_string_checked(self.objective, MAX_OBJECTIVE)?;
        out.write_varint(self.value);
        if v != V1_16_5 {
            out.write_bool(self.display_name.is_some());
            out.write_bytes(&display_bytes);
            write_number_format(out, self.number_format, &format_payload);
        }
        Ok(())
    }
}

/// Reset one named score, never all objectives for a holder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetScore<'a> {
    pub holder: &'a str,
    pub objective: &'a str,
}

impl Clientbound for ResetScore<'_> {
    const NAME: &'static str = "reset_score";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        if v == V1_16_5 {
            PlayS2C::ScoreboardScore.id(v)
        } else {
            PlayS2C::ResetScore.id(v)
        }
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        check_name(self.holder, MAX_HOLDER, "scoreboard holder", v)?;
        check_name(self.objective, MAX_OBJECTIVE, "scoreboard objective name", v)?;
        out.write_string_checked(self.holder, MAX_HOLDER)?;
        if v == V1_16_5 {
            out.write_varint(1); // remove; no value follows
        } else {
            out.write_bool(true); // the explicit objective name is present
        }
        out.write_string_checked(self.objective, MAX_OBJECTIVE)
    }
}

#[cfg(test)]
mod tests {
    use morecore_nbt::{ReadLimits, Tag, read_network_tag};

    use super::*;
    use crate::{codec::Reader, packets::encode};
    use ProtocolVersion::{V1_21_4, V1_21_11};

    const LAYOUTS: [(ProtocolVersion, [i32; 4]); 3] = [
        (V1_16_5, [0x4a, 0x43, 0x4d, 0x4d]),
        (V1_21_4, [0x64, 0x5c, 0x68, 0x49]),
        (V1_21_11, [0x68, 0x60, 0x6c, 0x4d]),
    ];

    fn title(r: &mut Reader<'_>, v: ProtocolVersion) {
        if v == V1_16_5 {
            let raw = r.string(262_144).unwrap();
            assert!(raw == r#""Round 一""# || raw == r#"{"text":"Round 一"}"#);
        } else {
            let mut raw = r.rest();
            let tag = read_network_tag(&mut raw, ReadLimits::default())
                .unwrap()
                .unwrap();
            match tag {
                Tag::String(s) => assert_eq!(s, "Round 一"),
                Tag::Compound(c) => assert_eq!(c.get("text"), Some(&Tag::String("Round 一".into()))),
                other => panic!("expected literal scoreboard title, got {other:?}"),
            }
            *r = Reader::new(raw);
        }
    }

    #[test]
    fn fixed_number_format_uses_native_component_and_falls_back_on_legacy() {
        let displayed = Text::literal("Round 一");
        for (v, [objective_id, ..]) in LAYOUTS {
            let wire = encode(
                &ScoreObjective {
                    name: "round",
                    action: ObjectiveAction::Update {
                        title: &displayed,
                        render: ScoreRender::Integer,
                    },
                    number_format: Some(ScoreNumberFormat::Fixed(&displayed)),
                },
                v,
            )
            .unwrap();
            let mut r = Reader::new(&wire);
            assert_eq!(r.varint(), Ok(objective_id));
            assert_eq!(r.string(16).unwrap(), "round");
            assert_eq!(r.u8(), Ok(2));
            title(&mut r, v);
            assert_eq!(r.varint(), Ok(0));
            if v != V1_16_5 {
                assert_eq!(r.u8(), Ok(1));
                assert_eq!(r.varint(), Ok(2));
                title(&mut r, v);
            }
            r.finish().unwrap();
        }
    }

    #[test]
    fn score_row_formats_only_modern_clients() {
        let fixed = Text::literal("Round 一");
        let styled = ScoreNumberStyle {
            color: Some(Color::Rgb(0x12_34_AB)),
            bold: Some(true),
            italic: Some(false),
            ..Default::default()
        };
        for (number_format, kind) in [
            (ScoreNumberFormat::Blank, 0),
            (ScoreNumberFormat::Styled(styled), 1),
            (ScoreNumberFormat::Fixed(&fixed), 2),
        ] {
            for (v, [_, _, score_id, _]) in LAYOUTS {
                let frame = encode(
                    &SetScore {
                        holder: "row",
                        objective: "round",
                        value: -7,
                        display_name: Some(&fixed),
                        number_format: Some(number_format),
                    },
                    v,
                )
                .unwrap();
                let mut r = Reader::new(&frame);
                assert_eq!(r.varint(), Ok(score_id));
                assert_eq!(r.string(40).unwrap(), "row");
                if v == V1_16_5 {
                    assert_eq!(r.varint(), Ok(0));
                }
                assert_eq!(r.string(16).unwrap(), "round");
                assert_eq!(r.varint(), Ok(-7));
                if v != V1_16_5 {
                    assert_eq!(r.u8(), Ok(1));
                    title(&mut r, v);
                    assert_eq!(r.u8(), Ok(1));
                    assert_eq!(r.varint(), Ok(kind));
                    if kind == 1 {
                        use morecore_nbt::Tag;
                        let wire = r.nbt(v).unwrap().unwrap();
                        let mut expected = Compound::new();
                        expected.insert("color", Tag::String("#1234AB".into()));
                        expected.insert("bold", Tag::Byte(1));
                        expected.insert("italic", Tag::Byte(0));
                        assert_eq!(wire, expected);
                    } else if kind == 2 {
                        title(&mut r, v);
                    }
                }
                r.finish().unwrap();
            }
        }
    }

    #[test]
    fn scoreboard_objective_and_display_native_layouts() {
        let displayed = Text::literal("Round 一");
        for (v, [objective_id, display_id, _, _]) in LAYOUTS {
            for (action, n) in [
                (
                    ObjectiveAction::Add {
                        title: &displayed,
                        render: ScoreRender::Integer,
                    },
                    0,
                ),
                (ObjectiveAction::Remove, 1),
                (
                    ObjectiveAction::Update {
                        title: &displayed,
                        render: ScoreRender::Hearts,
                    },
                    2,
                ),
            ] {
                let wire = encode(
                    &ScoreObjective {
                        name: "round",
                        action,
                        number_format: (n == 2).then_some(ScoreNumberFormat::Blank),
                    },
                    v,
                )
                .unwrap();
                let mut r = Reader::new(&wire);
                assert_eq!(r.varint(), Ok(objective_id));
                assert_eq!(r.string(16).unwrap(), "round");
                assert_eq!(r.u8(), Ok(n));
                if n != 1 {
                    title(&mut r, v);
                    assert_eq!(r.varint(), Ok(i32::from(n == 2)));
                    if v != V1_16_5 {
                        assert_eq!(r.u8(), Ok(u8::from(n == 2)));
                        if n == 2 {
                            assert_eq!(r.varint(), Ok(0));
                        }
                    }
                }
                r.finish().unwrap();
            }
            for (slot, n, objective) in [
                (ScoreSlot::List, 0, Some("round")),
                (ScoreSlot::Sidebar, 1, Some("round")),
                (ScoreSlot::BelowName, 2, None),
            ] {
                let wire = encode(&ScoreDisplay { slot, objective }, v).unwrap();
                let mut r = Reader::new(&wire);
                assert_eq!(r.varint(), Ok(display_id));
                if v == V1_16_5 {
                    assert_eq!(r.u8(), Ok(n));
                } else {
                    assert_eq!(r.varint(), Ok(i32::from(n)));
                }
                assert_eq!(r.string(16).unwrap(), objective.unwrap_or(""));
                r.finish().unwrap();
            }
        }
    }

    #[test]
    fn native_team_display_slot_ids_and_aliases() {
        for (i, (slot, name)) in ScoreSlot::NAMED.into_iter().enumerate() {
            assert_eq!(ScoreSlot::from_name(name), Some(slot));
            for (v, [_, display_id, _, _]) in LAYOUTS {
                let wire = encode(
                    &ScoreDisplay {
                        slot,
                        objective: Some("team"),
                    },
                    v,
                )
                .unwrap();
                let mut r = Reader::new(&wire);
                assert_eq!(r.varint(), Ok(display_id));
                if v == V1_16_5 {
                    assert_eq!(r.u8(), Ok(i as u8));
                } else {
                    assert_eq!(r.varint(), Ok(i as i32));
                }
                assert_eq!(r.string(16).unwrap(), "team");
                r.finish().unwrap();
            }
        }
        assert_eq!(ScoreSlot::from_name("belowName"), Some(ScoreSlot::BelowName));
        assert_eq!(ScoreSlot::from_name("sidebar.team.invalid"), None);
    }

    #[test]
    fn scoreboard_signed_score_and_explicit_objective_reset() {
        for (v, [_, _, score_id, reset_id]) in LAYOUTS {
            let score = SetScore {
                holder: "synthetic",
                objective: "round",
                value: -37,
                display_name: None,
                number_format: None,
            };
            let wire = encode(&score, v).unwrap();
            let mut r = Reader::new(&wire);
            assert_eq!(r.varint(), Ok(score_id));
            assert_eq!(r.string(40).unwrap(), "synthetic");
            if v == V1_16_5 {
                assert_eq!(r.varint(), Ok(0));
            }
            assert_eq!(r.string(16).unwrap(), "round");
            assert_eq!(r.varint(), Ok(-37));
            if v != V1_16_5 {
                assert_eq!(r.bytes(2).unwrap(), &[0, 0]);
            }
            r.finish().unwrap();

            let reset = ResetScore {
                holder: "synthetic",
                objective: "round",
            };
            let wire = encode(&reset, v).unwrap();
            let mut r = Reader::new(&wire);
            assert_eq!(r.varint(), Ok(reset_id));
            assert_eq!(r.string(40).unwrap(), "synthetic");
            if v == V1_16_5 {
                assert_eq!(r.varint(), Ok(1));
            } else {
                assert_eq!(r.u8(), Ok(1)); // explicit objective present
            }
            assert_eq!(r.string(16).unwrap(), "round");
            r.finish().unwrap();
        }
    }

    #[test]
    fn scoreboard_bounds_refuse_empty_or_oversize_ids_before_emitting_body() {
        let long = "😀".repeat(9);
        let holder = "x".repeat(41);
        for (v, _) in LAYOUTS {
            for id in ["", "bad\nname", &long] {
                let reset = ResetScore {
                    holder: "synthetic",
                    objective: id,
                };
                let mut out = vec![0x71];
                assert_eq!(
                    reset.encode_body(&mut out, v),
                    Err(EncodeError::Unrepresentable(
                        "scoreboard objective name",
                        v.name()
                    ))
                );
                assert_eq!(out, [0x71]);
            }
            let score = SetScore {
                holder: &holder,
                objective: "round",
                value: 0,
                display_name: None,
                number_format: None,
            };
            assert_eq!(
                encode(&score, v),
                Err(EncodeError::Unrepresentable("scoreboard holder", v.name()))
            );
            assert!(
                encode(
                    &ScoreDisplay {
                        slot: ScoreSlot::Sidebar,
                        objective: Some("")
                    },
                    v
                )
                .is_err()
            );
        }
    }
}
