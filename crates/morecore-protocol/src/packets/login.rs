//! Login state.

use morecore_data::packets::{LoginC2S, LoginS2C};
use morecore_text::Text;
use morecore_types::ProtocolVersion;

use super::{Clientbound, Property, Serverbound, write_json_text};
use crate::codec::{MAX_STRING, Reader, Write};
use crate::error::{DecodeError, EncodeError};

/// Login Start: the player name (and UUID since 1.20.2; the client's own idea of it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginStart {
    pub name: String,
    pub uuid: Option<u128>,
}

impl Serverbound for LoginStart {
    const NAME: &'static str = "hello";

    fn decode_body(r: &mut Reader<'_>, version: ProtocolVersion) -> Result<Self, DecodeError> {
        let name = r.string(16)?.into_owned();
        let uuid = if version > ProtocolVersion::V1_16_5 {
            Some(r.uuid()?)
        } else {
            None
        };
        Ok(Self { name, uuid })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptionResponse {
    pub shared_secret: Vec<u8>,
    pub verify_token: Vec<u8>,
}

impl Serverbound for EncryptionResponse {
    const NAME: &'static str = "key";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Self {
            shared_secret: r.byte_array(256)?.to_vec(),
            verify_token: r.byte_array(256)?.to_vec(),
        })
    }
}

/// Answer to a [`LoginPluginRequest`]; `data` is `None` when the client did not understand it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginPluginResponse {
    pub message_id: i32,
    pub data: Option<Vec<u8>>,
}

/// Largest login plugin response (vanilla limit).
pub const MAX_LOGIN_PAYLOAD: usize = 1 << 20;

impl Serverbound for LoginPluginResponse {
    const NAME: &'static str = "custom_query_answer";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        let message_id = r.varint()?;
        let data = if r.bool()? {
            let d = r.rest();
            if d.len() > MAX_LOGIN_PAYLOAD {
                return Err(DecodeError::TooLong {
                    len: d.len(),
                    max: MAX_LOGIN_PAYLOAD,
                });
            }
            Some(d.to_vec())
        } else {
            None
        };
        Ok(Self { message_id, data })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookieResponse {
    pub key: String,
    pub payload: Option<Vec<u8>>,
}

impl Serverbound for CookieResponse {
    const NAME: &'static str = "cookie_response";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Self {
            key: r.string(MAX_STRING)?.into_owned(),
            payload: r.option(|r| r.byte_array(5120).map(<[u8]>::to_vec))?,
        })
    }
}

/// Serverbound login packets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginPacket {
    Start(LoginStart),
    Encryption(EncryptionResponse),
    PluginResponse(LoginPluginResponse),
    Acknowledged,
    Cookie(CookieResponse),
}

impl LoginPacket {
    pub fn decode(version: ProtocolVersion, id: i32, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let p = match LoginC2S::from_id(version, id) {
            Some(LoginC2S::LoginStart) => Self::Start(LoginStart::decode_body(r, version)?),
            Some(LoginC2S::EncryptionBegin) => Self::Encryption(EncryptionResponse::decode_body(r, version)?),
            Some(LoginC2S::LoginPluginResponse) => {
                Self::PluginResponse(LoginPluginResponse::decode_body(r, version)?)
            }
            Some(LoginC2S::LoginAcknowledged) => Self::Acknowledged,
            Some(LoginC2S::CookieResponse) => Self::Cookie(CookieResponse::decode_body(r, version)?),
            None => return Err(DecodeError::UnknownPacket { state: "login", id }),
        };
        r.finish()?;
        Ok(p)
    }
}

/// Disconnect during login (JSON text in every version).
#[derive(Clone, Debug, PartialEq)]
pub struct LoginDisconnect {
    pub reason: Text,
}

impl Clientbound for LoginDisconnect {
    const NAME: &'static str = "login_disconnect";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        LoginS2C::Disconnect.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        write_json_text(out, &self.reason, v)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptionRequest {
    pub server_id: String,
    pub public_key: Vec<u8>,
    pub verify_token: Vec<u8>,
    /// Whether the client should authenticate with the session server (1.20.5+).
    pub should_authenticate: bool,
}

impl Clientbound for EncryptionRequest {
    const NAME: &'static str = "hello";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        LoginS2C::EncryptionBegin.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_string_checked(&self.server_id, 20)?;
        out.write_byte_array(&self.public_key);
        out.write_byte_array(&self.verify_token);
        if v > ProtocolVersion::V1_16_5 {
            out.write_bool(self.should_authenticate);
        }
        Ok(())
    }
}

/// Login Success (Game Profile).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginSuccess {
    pub uuid: u128,
    pub name: String,
    /// Sent since 1.19; 1.16.5 clients get skins from the Player Info packet only.
    pub properties: Vec<Property>,
}

impl Clientbound for LoginSuccess {
    const NAME: &'static str = "login_finished";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        LoginS2C::Success.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, v: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_uuid(self.uuid);
        out.write_string_checked(&self.name, 16)?;
        if v > ProtocolVersion::V1_16_5 {
            Property::write_all(&self.properties, out)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetCompression {
    pub threshold: i32,
}

impl Clientbound for SetCompression {
    const NAME: &'static str = "login_compression";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        LoginS2C::Compress.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.threshold);
        Ok(())
    }
}

/// Custom query (used by Velocity modern forwarding: channel `velocity:player_info`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginPluginRequest {
    pub message_id: i32,
    pub channel: String,
    pub data: Vec<u8>,
}

impl Clientbound for LoginPluginRequest {
    const NAME: &'static str = "custom_query";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        LoginS2C::LoginPluginRequest.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_varint(self.message_id);
        out.write_string_checked(&self.channel, MAX_STRING)?;
        out.write_bytes(&self.data);
        Ok(())
    }
}
