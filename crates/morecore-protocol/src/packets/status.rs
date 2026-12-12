//! Status state (server list ping).

use morecore_data::packets::{StatusC2S, StatusS2C};
use morecore_types::ProtocolVersion;

use super::{Clientbound, Serverbound};
use crate::codec::{Reader, Write};
use crate::error::{DecodeError, EncodeError};

/// Maximum length of the status response string in UTF-16 code units.
pub const MAX_STATUS_JSON_UNITS: usize = 32_767;

/// Status response JSON (built by the server: version, players, description, favicon).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusResponse {
    pub json: String,
}

impl Clientbound for StatusResponse {
    const NAME: &'static str = "status_response";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        StatusS2C::ServerInfo.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_string_checked(&self.json, MAX_STATUS_JSON_UNITS)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PongResponse {
    pub payload: i64,
}

impl Clientbound for PongResponse {
    const NAME: &'static str = "pong_response";

    fn id(&self, v: ProtocolVersion) -> Option<i32> {
        StatusS2C::Ping.id(v)
    }

    fn encode_body(&self, out: &mut Vec<u8>, _: ProtocolVersion) -> Result<(), EncodeError> {
        out.write_i64(self.payload);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PingRequest {
    pub payload: i64,
}

impl Serverbound for PingRequest {
    const NAME: &'static str = "ping_request";

    fn decode_body(r: &mut Reader<'_>, _: ProtocolVersion) -> Result<Self, DecodeError> {
        Ok(Self { payload: r.i64()? })
    }
}

/// Serverbound status packets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusPacket {
    Request,
    Ping(PingRequest),
}

impl StatusPacket {
    /// Status packet ids are the same in every version; decode with the newest table.
    pub fn decode(id: i32, r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        let v = ProtocolVersion::LATEST;
        match StatusC2S::from_id(v, id) {
            Some(StatusC2S::PingStart) => Ok(Self::Request),
            Some(StatusC2S::Ping) => Ok(Self::Ping(PingRequest::decode_body(r, v)?)),
            None => Err(DecodeError::UnknownPacket { state: "status", id }),
        }
    }
}
