//! Typed packets. Each clientbound packet knows its id and layout per version ([`Clientbound`]);
//! each serverbound packet decodes from any supported version ([`Serverbound`]).
//!
//! Layout references: `python3 -I tools/protodump.py <state> <toClient|toServer> <packet>`.

pub mod boss;
pub mod commands;
pub mod config;
pub mod handshake;
pub mod login;
pub mod play;
pub mod scoreboard;
pub mod status;
pub mod team;
#[cfg(test)]
mod tests;

use morecore_types::ProtocolVersion;

use crate::codec::{MAX_STRING, Reader, Write};
use crate::error::{DecodeError, EncodeError};

/// A packet the server sends.
pub trait Clientbound {
    /// Name for error messages.
    const NAME: &'static str;

    /// Packet id in `version`, or `None` if `version` has no such packet.
    fn id(&self, version: ProtocolVersion) -> Option<i32>;

    /// Writes the body (without the id).
    fn encode_body(&self, out: &mut Vec<u8>, version: ProtocolVersion) -> Result<(), EncodeError>;
}

/// A packet the server receives.
pub trait Serverbound: Sized {
    const NAME: &'static str;

    /// Decodes the body (after the id).
    fn decode_body(r: &mut Reader<'_>, version: ProtocolVersion) -> Result<Self, DecodeError>;
}

/// Encodes `packet` for `version` as VarInt id + body.
pub fn encode<P: Clientbound>(packet: &P, version: ProtocolVersion) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(64);
    encode_into(packet, version, &mut out)?;
    Ok(out)
}

/// Like [`encode`], appending to `out`.
pub fn encode_into<P: Clientbound>(
    packet: &P,
    version: ProtocolVersion,
    out: &mut Vec<u8>,
) -> Result<(), EncodeError> {
    let id = packet
        .id(version)
        .ok_or(EncodeError::UnsupportedPacket(P::NAME, version.name()))?;
    out.write_varint(id);
    packet.encode_body(out, version)
}

/// Decodes a serverbound packet body and checks that nothing is left over.
pub fn decode<P: Serverbound>(body: &[u8], version: ProtocolVersion) -> Result<P, DecodeError> {
    let mut r = Reader::new(body);
    let p = P::decode_body(&mut r, version)?;
    r.finish()?;
    Ok(p)
}

/// A game profile property (e.g. `textures`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    pub name: String,
    pub value: String,
    pub signature: Option<String>,
}

impl Property {
    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        out.write_string_checked(&self.name, 64)?;
        out.write_string_checked(&self.value, MAX_STRING)?;
        out.write_bool(self.signature.is_some());
        if let Some(s) = &self.signature {
            out.write_string_checked(s, 1024)?;
        }
        Ok(())
    }

    pub(crate) fn write_all(props: &[Property], out: &mut Vec<u8>) -> Result<(), EncodeError> {
        out.write_varint(props.len() as i32);
        for p in props {
            p.write(out)?;
        }
        Ok(())
    }

    pub fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            name: r.string(64)?.into_owned(),
            value: r.string(MAX_STRING)?.into_owned(),
            signature: r.option(|r| r.string(1024).map(|s| s.into_owned()))?,
        })
    }

    /// A VarInt-counted property list (at most [`MAX_PROPERTIES`], the vanilla limit).
    pub fn read_all(r: &mut Reader<'_>) -> Result<Vec<Self>, DecodeError> {
        let n = r.len_prefix(MAX_PROPERTIES)?;
        (0..n).map(|_| Self::read(r)).collect()
    }
}

/// Largest number of profile properties vanilla clients accept.
pub const MAX_PROPERTIES: usize = 16;

/// A data pack the client and server may both know (configuration phase, 1.20.5+).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownPack {
    pub namespace: String,
    pub id: String,
    pub version: String,
}

impl KnownPack {
    /// The vanilla `minecraft:core` pack of `version`.
    pub fn core(version: ProtocolVersion) -> Self {
        Self {
            namespace: "minecraft".into(),
            id: "core".into(),
            version: version.name().into(),
        }
    }
}

/// Client settings (configuration and play state; 1.16.5 sends only the first six fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientInformation {
    pub locale: String,
    pub view_distance: i8,
    /// 0 enabled, 1 commands only, 2 hidden.
    pub chat_mode: i32,
    pub chat_colors: bool,
    pub skin_parts: u8,
    /// 0 left, 1 right.
    pub main_hand: i32,
    pub text_filtering: bool,
    pub allow_server_listing: bool,
    /// 0 all, 1 decreased, 2 minimal.
    pub particle_status: i32,
}

impl Serverbound for ClientInformation {
    const NAME: &'static str = "client_information";

    fn decode_body(r: &mut Reader<'_>, version: ProtocolVersion) -> Result<Self, DecodeError> {
        let mut c = Self {
            locale: r.string(16)?.into_owned(),
            view_distance: r.i8()?,
            chat_mode: r.varint()?,
            chat_colors: r.bool()?,
            skin_parts: r.u8()?,
            main_hand: r.varint()?,
            text_filtering: false,
            allow_server_listing: true,
            particle_status: 0,
        };
        if version > ProtocolVersion::V1_16_5 {
            c.text_filtering = r.bool()?;
            c.allow_server_listing = r.bool()?;
            c.particle_status = r.varint()?;
        }
        Ok(c)
    }
}

/// Plugin channel message from the client (any state that has one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomPayloadC2S {
    pub channel: String,
    pub data: Vec<u8>,
}

/// Largest plugin message body a client may send (vanilla limit).
pub const MAX_C2S_PAYLOAD: usize = 32767;

impl Serverbound for CustomPayloadC2S {
    const NAME: &'static str = "custom_payload";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        let channel = r.string(MAX_STRING)?.into_owned();
        let data = r.rest();
        if data.len() > MAX_C2S_PAYLOAD {
            return Err(DecodeError::TooLong {
                len: data.len(),
                max: MAX_C2S_PAYLOAD,
            });
        }
        Ok(Self {
            channel,
            data: data.to_vec(),
        })
    }
}

/// Keep-alive response (configuration and play).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeepAliveC2S {
    pub id: i64,
}

impl Serverbound for KeepAliveC2S {
    const NAME: &'static str = "keep_alive";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Self { id: r.i64()? })
    }
}

/// Response to a ping packet (configuration and play, 1.17+).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PongC2S {
    pub id: i32,
}

impl Serverbound for PongC2S {
    const NAME: &'static str = "pong";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Self { id: r.i32()? })
    }
}

/// A packet with an empty body (acknowledgements and markers).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Empty;

impl Serverbound for Empty {
    const NAME: &'static str = "empty";

    fn decode_body(_: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Empty)
    }
}

/// Text component in the wire format of `version`: JSON string (1.16.5) or NBT (1.20.3+).
pub(crate) fn write_text(
    out: &mut Vec<u8>,
    text: &morecore_text::Text,
    version: ProtocolVersion,
) -> Result<(), EncodeError> {
    if version.uses_nbt_text() {
        morecore_nbt::write_network_tag(out, &text.to_nbt(version))?;
    } else {
        out.write_string_checked(&text.to_json(version), 262_144)?;
    }
    Ok(())
}

/// Text that is always JSON (status response, login disconnect).
pub(crate) fn write_json_text(
    out: &mut Vec<u8>,
    text: &morecore_text::Text,
    version: ProtocolVersion,
) -> Result<(), EncodeError> {
    out.write_string_checked(&text.to_json(version), 262_144)
}
