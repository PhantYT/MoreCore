//! Velocity modern forwarding (`velocity:player_info`).
//!
//! After Login Start the server sends a Login Plugin Request on [`CHANNEL`] whose data is one byte:
//! the highest forwarding version it understands. The proxy answers with an HMAC-SHA256 signature
//! (32 bytes, keyed with the shared secret) over the payload: forwarding version, client address,
//! UUID, name, profile properties and, for versions 2 and 3, the 1.19 chat key (ignored here).

use std::net::IpAddr;

use hmac::{Hmac, Mac};
use morecore_protocol::codec::Reader;
use morecore_protocol::packets::Property;
use sha2::Sha256;

use crate::profile::{GameProfile, is_valid_name};

pub const CHANNEL: &str = "velocity:player_info";
/// `MODERN_LAZY_SESSION`: the newest version; Velocity answers with the best one for the client.
pub const MAX_VERSION: u8 = 4;

/// Player data forwarded by the proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forwarded {
    pub version: i32,
    pub address: IpAddr,
    pub profile: GameProfile,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum VelocityError {
    #[error("the proxy did not answer the forwarding request (is player-info-forwarding-mode = \"modern\"?)")]
    NoAnswer,
    #[error("forwarding data has an invalid signature (velocity secret mismatch)")]
    BadSignature,
    #[error("unsupported forwarding version {0}")]
    UnsupportedVersion(i32),
    #[error("malformed forwarding data: {0}")]
    Malformed(&'static str),
}

/// Data of the Login Plugin Request.
pub fn request_data() -> Vec<u8> {
    vec![MAX_VERSION]
}

/// Checks the signature and decodes the forwarded player.
pub fn verify(secret: &[u8], data: Option<&[u8]>) -> Result<Forwarded, VelocityError> {
    let data = data.ok_or(VelocityError::NoAnswer)?;
    if data.len() < 32 {
        return Err(VelocityError::Malformed("shorter than the signature"));
    }
    let (signature, payload) = data.split_at(32);
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).map_err(|_| VelocityError::BadSignature)?;
    mac.update(payload);
    // Constant-time comparison.
    mac.verify_slice(signature)
        .map_err(|_| VelocityError::BadSignature)?;

    let malformed = |_| VelocityError::Malformed("truncated payload");
    let mut r = Reader::new(payload);
    let version = r.varint().map_err(malformed)?;
    if !(1..=i32::from(MAX_VERSION)).contains(&version) {
        return Err(VelocityError::UnsupportedVersion(version));
    }
    let address = r.string(255).map_err(malformed)?;
    let address: IpAddr = address
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .map_err(|_| VelocityError::Malformed("client address"))?;
    let uuid = r.uuid().map_err(malformed)?;
    let name = r.string(16).map_err(malformed)?.into_owned();
    if !is_valid_name(&name) {
        return Err(VelocityError::Malformed("player name"));
    }
    let properties = Property::read_all(&mut r).map_err(malformed)?;
    // Versions 2 and 3 append the 1.19.x chat signing key: covered by the signature, unused here.
    Ok(Forwarded {
        version,
        address,
        profile: GameProfile {
            uuid,
            name,
            properties,
        },
    })
}

#[cfg(test)]
pub(crate) fn sign(secret: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).unwrap();
    mac.update(payload);
    let mut out = mac.finalize().into_bytes().to_vec();
    out.extend_from_slice(payload);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_protocol::codec::Write;

    fn payload(version: i32, name: &str) -> Vec<u8> {
        let mut p = Vec::new();
        p.write_varint(version);
        p.write_string("203.0.113.7");
        p.write_uuid(0x1234);
        p.write_string(name);
        p.write_varint(1);
        p.write_string("textures");
        p.write_string("dGV4dHVyZXM=");
        p.write_bool(true);
        p.write_string("c2lnbmF0dXJl");
        p
    }

    #[test]
    fn accepts_signed_data() {
        let data = sign(b"secret", &payload(4, "Steve"));
        let f = verify(b"secret", Some(&data)).unwrap();
        assert_eq!(f.version, 4);
        assert_eq!(f.address, "203.0.113.7".parse::<IpAddr>().unwrap());
        assert_eq!(f.profile.uuid, 0x1234);
        assert_eq!(f.profile.name, "Steve");
        assert_eq!(f.profile.properties.len(), 1);
        assert_eq!(f.profile.properties[0].signature.as_deref(), Some("c2lnbmF0dXJl"));
    }

    #[test]
    fn rejects_forgery_and_garbage() {
        let data = sign(b"secret", &payload(1, "Steve"));
        assert_eq!(verify(b"other", Some(&data)), Err(VelocityError::BadSignature));
        let mut tampered = data.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert_eq!(
            verify(b"secret", Some(&tampered)),
            Err(VelocityError::BadSignature)
        );
        assert_eq!(verify(b"secret", None), Err(VelocityError::NoAnswer));
        assert!(verify(b"secret", Some(&[0; 10])).is_err());
        let v9 = sign(b"secret", &payload(9, "Steve"));
        assert_eq!(
            verify(b"secret", Some(&v9)),
            Err(VelocityError::UnsupportedVersion(9))
        );
        let bad_name = sign(b"secret", &payload(1, "bad name"));
        assert!(verify(b"secret", Some(&bad_name)).is_err());
    }
}
