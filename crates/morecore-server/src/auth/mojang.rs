//! Mojang session server check for online mode (`hasJoined`).
//!
//! After the encryption handshake the client has told the session server that it joins the server
//! identified by the server hash; the server asks whether that happened and receives the player's
//! authenticated profile (UUID, exact name, signed skin `textures`).

use std::net::IpAddr;
use std::time::Duration;

use serde::Deserialize;

use crate::profile::{GameProfile, JsonProperty, is_valid_name, parse_uuid};

pub const SESSION_SERVER: &str = "https://sessionserver.mojang.com/session/minecraft/hasJoined";
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum MojangError {
    #[error("the session server does not know this login (not authenticated)")]
    NotAuthenticated,
    #[error("the session server is unavailable: {0}")]
    Unavailable(String),
    #[error("the session server sent an invalid profile")]
    BadProfile,
}

#[derive(Deserialize)]
struct HasJoined {
    id: String,
    name: String,
    #[serde(default)]
    properties: Vec<JsonProperty>,
}

/// Session server client; cheap to clone (shares one connection pool).
#[derive(Clone)]
pub struct SessionServer {
    http: reqwest::Client,
    url: String,
}

impl SessionServer {
    pub fn new(url: impl Into<String>) -> Result<Self, MojangError> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .user_agent(concat!("MoreCore/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| MojangError::Unavailable(e.to_string()))?;
        Ok(Self {
            http,
            url: url.into(),
        })
    }

    /// Asks whether `name` joined with `server_hash`; `ip` is sent when
    /// `prevent-proxy-connections` is on so the session server can compare addresses.
    pub async fn has_joined(
        &self,
        name: &str,
        server_hash: &str,
        ip: Option<IpAddr>,
    ) -> Result<GameProfile, MojangError> {
        let mut query = vec![
            ("username", name.to_owned()),
            ("serverId", server_hash.to_owned()),
        ];
        if let Some(ip) = ip {
            query.push(("ip", ip.to_string()));
        }
        let response = self
            .http
            .get(&self.url)
            .query(&query)
            .send()
            .await
            .map_err(|e| MojangError::Unavailable(e.to_string()))?;
        match response.status().as_u16() {
            200 => {}
            204 => return Err(MojangError::NotAuthenticated),
            code => return Err(MojangError::Unavailable(format!("HTTP {code}"))),
        }
        let body: HasJoined = response.json().await.map_err(|_| MojangError::BadProfile)?;
        parse_profile(body)
    }
}

fn parse_profile(body: HasJoined) -> Result<GameProfile, MojangError> {
    let uuid = parse_uuid(&body.id).ok_or(MojangError::BadProfile)?;
    if !is_valid_name(&body.name) {
        return Err(MojangError::BadProfile);
    }
    Ok(GameProfile {
        uuid,
        name: body.name,
        properties: body.properties.into_iter().map(Into::into).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_session_answer() {
        let json = r#"{"id":"069a79f444e94726a5befca90e38aaf5","name":"Notch",
            "properties":[{"name":"textures","value":"e30=","signature":"c2ln"}],"profileActions":[]}"#;
        let p = parse_profile(serde_json::from_str(json).unwrap()).unwrap();
        assert_eq!(p.uuid, 0x069a79f444e94726a5befca90e38aaf5);
        assert_eq!(p.name, "Notch");
        assert_eq!(p.properties[0].name, "textures");

        let bad: HasJoined = serde_json::from_str(r#"{"id":"zz","name":"Notch"}"#).unwrap();
        assert!(parse_profile(bad).is_err());
    }
}
