//! Handshaking state.

use morecore_types::ProtocolVersion;

use super::Serverbound;
use crate::codec::{MAX_STRING, Reader};
use crate::error::DecodeError;

/// Requested next state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Status,
    Login,
    /// Transfer from another server (1.20.5+), handled like login.
    Transfer,
}

/// First packet of every connection. Decoded the same way for any protocol number, so unsupported
/// clients can still receive a status response or a readable disconnect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Handshake {
    pub protocol: i32,
    /// Server address as typed by the player. With BungeeCord legacy forwarding it also carries
    /// `\0`-separated player data, so it may be longer than the vanilla 255 limit.
    pub address: String,
    pub port: u16,
    pub intent: Intent,
}

impl Handshake {
    /// Decodes without a version (the version is what this packet announces).
    pub fn decode(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let protocol = r.varint()?;
        let address = r.string(MAX_STRING)?.into_owned();
        let port = r.u16()?;
        let intent = match r.varint()? {
            1 => Intent::Status,
            2 => Intent::Login,
            3 => Intent::Transfer,
            _ => return Err(DecodeError::InvalidValue("handshake next state")),
        };
        Ok(Self {
            protocol,
            address,
            port,
            intent,
        })
    }
}

impl Serverbound for Handshake {
    const NAME: &'static str = "intention";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Self::decode(r)
    }
}
