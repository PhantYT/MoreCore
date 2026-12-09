//! Player identities.

use md5::{Digest, Md5};
use morecore_protocol::packets::Property;
use serde::Deserialize;

/// A player's identity: UUID, name and profile properties (skin `textures`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameProfile {
    pub uuid: u128,
    pub name: String,
    pub properties: Vec<Property>,
}

impl GameProfile {
    /// Profile of an unauthenticated player (offline mode).
    pub fn offline(name: &str) -> Self {
        Self {
            uuid: offline_uuid(name),
            name: name.to_owned(),
            properties: Vec::new(),
        }
    }
}

/// A profile property as JSON (session server answers, BungeeCord forwarding).
#[derive(Deserialize)]
pub(crate) struct JsonProperty {
    name: String,
    value: String,
    #[serde(default)]
    signature: Option<String>,
}

impl From<JsonProperty> for Property {
    fn from(p: JsonProperty) -> Self {
        Property {
            name: p.name,
            value: p.value,
            signature: p.signature,
        }
    }
}

/// Vanilla offline UUID: name-based version 3 UUID of `OfflinePlayer:<name>` (MD5 of the bytes,
/// no namespace, like Java's `UUID.nameUUIDFromBytes`).
pub fn offline_uuid(name: &str) -> u128 {
    let mut digest: [u8; 16] = Md5::digest(format!("OfflinePlayer:{name}").as_bytes()).into();
    digest[6] = (digest[6] & 0x0F) | 0x30;
    digest[8] = (digest[8] & 0x3F) | 0x80;
    u128::from_be_bytes(digest)
}

/// Vanilla name check: at most 16 characters, none of them control characters, spaces or non-ASCII.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 16 && name.chars().all(|c| c > ' ' && c < '\u{7f}')
}

/// UUID in the hyphenated form, e.g. for logs and JSON.
pub fn uuid_string(uuid: u128) -> String {
    let h = format!("{uuid:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Parses a UUID with or without hyphens.
pub fn parse_uuid(s: &str) -> Option<u128> {
    let hex: String = s.chars().filter(|&c| c != '-').collect();
    if hex.len() != 32 {
        return None;
    }
    u128::from_str_radix(&hex, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuids_match_vanilla() {
        // Notch: the well-known offline UUID; jeb_: computed independently (Python hashlib).
        assert_eq!(
            uuid_string(offline_uuid("Notch")),
            "b50ad385-829d-3141-a216-7e7d7539ba7f"
        );
        assert_eq!(
            uuid_string(offline_uuid("jeb_")),
            "a762f560-4fce-3236-812a-b80efff0b62b"
        );
    }

    #[test]
    fn names() {
        assert!(is_valid_name("Steve_123"));
        assert!(!is_valid_name(""));
        assert!(!is_valid_name("has space"));
        assert!(!is_valid_name("ThisNameIsTooLong"));
        assert!(!is_valid_name("Стив"));
    }

    #[test]
    fn uuid_text() {
        let u = parse_uuid("069a79f4-44e9-4726-a5be-fca90e38aaf5").unwrap();
        assert_eq!(parse_uuid("069a79f444e94726a5befca90e38aaf5"), Some(u));
        assert_eq!(uuid_string(u), "069a79f4-44e9-4726-a5be-fca90e38aaf5");
        assert_eq!(parse_uuid("nope"), None);
    }
}
