//! BungeeCord legacy forwarding (`ip_forward: true`) and BungeeGuard.
//!
//! The proxy rewrites the handshake's server address into `host\0client-ip\0uuid[\0properties]`,
//! where the UUID has no hyphens and the properties are a JSON array of
//! `{"name", "value", "signature"}` objects. The player name still comes from Login Start.
//!
//! Anyone who can reach the server port directly can forge that data, so a backend must be
//! firewalled or check a BungeeGuard token: the proxy plugin adds a `bungeeguard-token` property
//! that has to match one of the configured tokens and is removed before the profile is used.

use std::net::IpAddr;

use morecore_protocol::packets::{MAX_PROPERTIES, Property};

use crate::profile::{JsonProperty, parse_uuid};

pub const GUARD_PROPERTY: &str = "bungeeguard-token";

/// Player data forwarded in the handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forwarded {
    /// Host name the player connected to (virtual host).
    pub host: String,
    pub address: IpAddr,
    pub uuid: u128,
    pub properties: Vec<Property>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum BungeeError {
    #[error("the handshake has no forwarded player data (is ip_forward enabled on the proxy?)")]
    NotForwarded,
    #[error("malformed forwarded data: {0}")]
    Malformed(&'static str),
    #[error("missing BungeeGuard token")]
    MissingToken,
    #[error("several BungeeGuard tokens")]
    DuplicateToken,
    #[error("invalid BungeeGuard token")]
    BadToken,
}

/// Splits the handshake address. Fails unless it carries forwarded data.
pub fn parse(address: &str) -> Result<Forwarded, BungeeError> {
    let mut parts = address.split('\0');
    let host = parts.next().unwrap_or_default();
    let (Some(ip), Some(uuid)) = (parts.next(), parts.next()) else {
        return Err(BungeeError::NotForwarded);
    };
    let properties = parts.next();
    if parts.next().is_some() {
        return Err(BungeeError::Malformed("too many fields"));
    }
    let address = ip
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse()
        .map_err(|_| BungeeError::Malformed("client address"))?;
    let uuid = parse_uuid(uuid).ok_or(BungeeError::Malformed("uuid"))?;
    let properties = match properties {
        None | Some("") => Vec::new(),
        Some(json) => {
            let list: Vec<JsonProperty> =
                serde_json::from_str(json).map_err(|_| BungeeError::Malformed("properties"))?;
            if list.len() > MAX_PROPERTIES + 1 {
                return Err(BungeeError::Malformed("too many properties"));
            }
            list.into_iter().map(Property::from).collect()
        }
    };
    Ok(Forwarded {
        host: host.to_owned(),
        address,
        uuid,
        properties,
    })
}

/// Checks the BungeeGuard token against `tokens` and removes it from `properties`. With no
/// configured tokens any token property is only removed.
pub fn check_guard(properties: &mut Vec<Property>, tokens: &[String]) -> Result<(), BungeeError> {
    let mut found = None;
    let mut count = 0;
    properties.retain(|p| {
        if p.name == GUARD_PROPERTY {
            count += 1;
            found = Some(p.value.clone());
            false
        } else {
            true
        }
    });
    if tokens.is_empty() {
        return Ok(());
    }
    match (count, found) {
        (0, _) | (_, None) => Err(BungeeError::MissingToken),
        (1, Some(token))
            if tokens
                .iter()
                .any(|t| constant_time_eq(t.as_bytes(), token.as_bytes())) =>
        {
            Ok(())
        }
        (1, Some(_)) => Err(BungeeError::BadToken),
        _ => Err(BungeeError::DuplicateToken),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "069a79f444e94726a5befca90e38aaf5";

    #[test]
    fn parses_forwarded_handshake() {
        let props = r#"[{"name":"textures","value":"dGV4","signature":"c2ln"}]"#;
        let f = parse(&format!("play.example.com\0198.51.100.4\0{UUID}\0{props}")).unwrap();
        assert_eq!(f.host, "play.example.com");
        assert_eq!(f.address, "198.51.100.4".parse::<IpAddr>().unwrap());
        assert_eq!(f.uuid, 0x069a79f444e94726a5befca90e38aaf5);
        assert_eq!(f.properties.len(), 1);
        assert_eq!(f.properties[0].signature.as_deref(), Some("c2ln"));

        let f = parse(&format!("host\0::1\0{UUID}")).unwrap();
        assert!(f.properties.is_empty());
        assert!(f.address.is_ipv6());
    }

    #[test]
    fn rejects_unforwarded_and_garbage() {
        assert_eq!(parse("localhost"), Err(BungeeError::NotForwarded));
        assert!(parse(&format!("h\0not-an-ip\0{UUID}")).is_err());
        assert!(parse("h\x001.2.3.4\0xyz").is_err());
        assert!(parse(&format!("h\01.2.3.4\0{UUID}\0[{{]")).is_err());
        assert!(parse(&format!("h\01.2.3.4\0{UUID}\0[]\0extra")).is_err());
    }

    fn token(v: &str) -> Property {
        Property {
            name: GUARD_PROPERTY.into(),
            value: v.into(),
            signature: None,
        }
    }

    #[test]
    fn bungeeguard() {
        let tokens = vec!["good".to_owned()];
        let skin = Property {
            name: "textures".into(),
            value: "x".into(),
            signature: None,
        };

        let mut props = vec![skin.clone(), token("good")];
        assert_eq!(check_guard(&mut props, &tokens), Ok(()));
        assert_eq!(props, vec![skin.clone()]);

        let mut props = vec![token("bad")];
        assert_eq!(check_guard(&mut props, &tokens), Err(BungeeError::BadToken));
        let mut props = vec![skin.clone()];
        assert_eq!(check_guard(&mut props, &tokens), Err(BungeeError::MissingToken));
        let mut props = vec![token("good"), token("good")];
        assert_eq!(check_guard(&mut props, &tokens), Err(BungeeError::DuplicateToken));

        // Without configured tokens the property is only stripped.
        let mut props = vec![token("whatever"), skin.clone()];
        assert_eq!(check_guard(&mut props, &[]), Ok(()));
        assert_eq!(props, vec![skin]);
    }
}
