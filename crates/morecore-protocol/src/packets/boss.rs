//! Native clientbound Boss Event codec. No live boss bar state or command hooks.

use morecore_data::packets::PlayS2C;
use morecore_text::Text;
use morecore_types::ProtocolVersion;

use super::{Clientbound, write_text};
use crate::codec::Write;
use crate::error::EncodeError;

/// A project-side bound for a single encoded title, including the text wire headers.
const MAX_TITLE_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BossColor {
    Pink,
    Blue,
    Red,
    Green,
    Yellow,
    Purple,
    White,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum BossOverlay {
    Progress,
    Notched6,
    Notched10,
    Notched12,
    Notched20,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BossFlags {
    pub darken_sky: bool,
    pub play_dragon_music: bool,
    pub create_world_fog: bool,
}

impl BossFlags {
    fn bits(self) -> u8 {
        u8::from(self.darken_sky)
            | (u8::from(self.play_dragon_music) << 1)
            | (u8::from(self.create_world_fog) << 2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BossOperation<'a> {
    Add {
        title: &'a Text,
        progress: f32,
        color: BossColor,
        overlay: BossOverlay,
        flags: BossFlags,
    },
    Remove,
    UpdateProgress(f32),
    UpdateTitle(&'a Text),
    UpdateStyle {
        color: BossColor,
        overlay: BossOverlay,
    },
    UpdateFlags(BossFlags),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BossEvent<'a> {
    pub uuid: u128,
    pub operation: BossOperation<'a>,
}

impl Clientbound for BossEvent<'_> {
    const NAME: &'static str = "boss_bar";

    fn id(&self, version: ProtocolVersion) -> Option<i32> {
        PlayS2C::BossBar.id(version)
    }

    fn encode_body(&self, out: &mut Vec<u8>, version: ProtocolVersion) -> Result<(), EncodeError> {
        use BossOperation::*;

        let (action, text, progress) = match self.operation {
            Add { title, progress, .. } => (0, Some(title), Some(progress)),
            Remove => (1, None, None),
            UpdateProgress(progress) => (2, None, Some(progress)),
            UpdateTitle(title) => (3, Some(title), None),
            UpdateStyle { .. } => (4, None, None),
            UpdateFlags(_) => (5, None, None),
        };
        if progress.is_some_and(|p| !(0.0..=1.0).contains(&p)) {
            return Err(EncodeError::Unrepresentable("boss bar progress", version.name()));
        }
        let mut title_bytes = Vec::new();
        if let Some(text) = text {
            write_text(&mut title_bytes, text, version)?;
            if title_bytes.len() > MAX_TITLE_BYTES {
                return Err(EncodeError::Unrepresentable(
                    "boss bar title length",
                    version.name(),
                ));
            }
        }

        out.write_uuid(self.uuid);
        out.write_varint(action);
        out.write_bytes(&title_bytes);
        if let Some(progress) = progress {
            out.write_f32(progress);
        }
        if let Add { color, overlay, .. } | UpdateStyle { color, overlay } = self.operation {
            out.write_varint(color as i32);
            out.write_varint(overlay as i32);
        }
        if let Add { flags, .. } | UpdateFlags(flags) = self.operation {
            out.write_u8(flags.bits());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use morecore_nbt::{ReadLimits, Tag, read_network_tag};

    use super::*;
    use crate::codec::Reader;
    use crate::packets::encode;
    use ProtocolVersion::{V1_16_5, V1_21_4, V1_21_11};

    const VERSIONS: [(ProtocolVersion, i32); 3] = [(V1_16_5, 0x0c), (V1_21_4, 0x0a), (V1_21_11, 0x09)];
    const UUID: u128 = 0x0112_2334_4556_4778_899a_abbc_cdde_eff0;

    fn read_title(r: &mut Reader<'_>, v: ProtocolVersion, expected: &str) {
        if v == V1_16_5 {
            let raw = r.string(262_144).unwrap();
            assert!(
                raw == format!(r#""{expected}""#) || raw == format!(r#"{{"text":"{expected}"}}"#),
                "unexpected JSON text: {raw}"
            );
        } else {
            let mut raw = r.rest();
            let tag = read_network_tag(&mut raw, ReadLimits::default())
                .unwrap()
                .unwrap();
            match tag {
                Tag::String(s) => assert_eq!(s, expected),
                Tag::Compound(c) => assert_eq!(c.get("text"), Some(&Tag::String(expected.into()))),
                other => panic!("expected literal title, got {other:?}"),
            }
            *r = Reader::new(raw);
        }
    }

    #[test]
    fn boss_event_add_remove_update_title_and_progress_decode_on_all_versions() {
        let title = Text::literal("Wave 一");
        let rename = Text::literal("Boss renamed");
        let flags = BossFlags {
            darken_sky: true,
            create_world_fog: true,
            ..BossFlags::default()
        };
        for (v, id) in VERSIONS {
            let p = BossEvent {
                uuid: UUID,
                operation: BossOperation::Add {
                    title: &title,
                    progress: 0.75,
                    color: BossColor::Blue,
                    overlay: BossOverlay::Notched12,
                    flags,
                },
            };
            let encoded = encode(&p, v).unwrap();
            let mut r = Reader::new(&encoded);
            assert_eq!(r.varint(), Ok(id));
            assert_eq!(r.uuid(), Ok(UUID));
            assert_eq!(r.varint(), Ok(0));
            read_title(&mut r, v, "Wave 一");
            assert_eq!(r.f32(), Ok(0.75));
            assert_eq!(r.varint(), Ok(1));
            assert_eq!(r.varint(), Ok(3));
            assert_eq!(r.u8(), Ok(5));
            r.finish().unwrap();

            for (operation, opcode) in [
                (BossOperation::Remove, 1),
                (BossOperation::UpdateProgress(1.0), 2),
                (BossOperation::UpdateTitle(&rename), 3),
                (
                    BossOperation::UpdateStyle {
                        color: BossColor::White,
                        overlay: BossOverlay::Notched20,
                    },
                    4,
                ),
                (
                    BossOperation::UpdateFlags(BossFlags {
                        play_dragon_music: true,
                        ..BossFlags::default()
                    }),
                    5,
                ),
            ] {
                let wire = encode(
                    &BossEvent {
                        uuid: UUID,
                        operation,
                    },
                    v,
                )
                .unwrap();
                let mut r = Reader::new(&wire);
                assert_eq!(r.varint(), Ok(id));
                assert_eq!(r.uuid(), Ok(UUID));
                assert_eq!(r.varint(), Ok(opcode));
                match opcode {
                    1 => {}
                    2 => assert_eq!(r.f32(), Ok(1.0)),
                    3 => read_title(&mut r, v, "Boss renamed"),
                    4 => {
                        assert_eq!(r.varint(), Ok(6));
                        assert_eq!(r.varint(), Ok(4));
                    }
                    5 => assert_eq!(r.u8(), Ok(2)),
                    _ => unreachable!(),
                }
                r.finish().unwrap();
            }
        }
    }

    #[test]
    fn boss_event_rejects_nonfinite_progress_and_oversize_title() {
        let long = Text::literal("x".repeat(MAX_TITLE_BYTES + 1));
        for (v, _) in VERSIONS {
            for progress in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.01, 1.01] {
                let p = BossEvent {
                    uuid: UUID,
                    operation: BossOperation::UpdateProgress(progress),
                };
                let mut dest = vec![1, 2];
                assert_eq!(
                    p.encode_body(&mut dest, v),
                    Err(EncodeError::Unrepresentable("boss bar progress", v.name()))
                );
                assert_eq!(dest, [1, 2]);
            }
            let p = BossEvent {
                uuid: UUID,
                operation: BossOperation::UpdateTitle(&long),
            };
            assert!(matches!(
                encode(&p, v),
                Err(EncodeError::Unrepresentable("boss bar title length", _))
            ));
        }
    }
}
