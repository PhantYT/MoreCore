//! Login state: identity (direct online/offline, Velocity, BungeeCord), encryption, compression.

use std::net::IpAddr;
use std::time::Duration;

use morecore_protocol::Reader;
use morecore_protocol::crypto::server_hash;
use morecore_protocol::packets::handshake::Handshake;
use morecore_protocol::packets::login::{
    EncryptionRequest, EncryptionResponse, LoginDisconnect, LoginPacket, LoginPluginRequest, LoginSuccess,
    SetCompression,
};
use morecore_text::Text;
use morecore_types::ProtocolVersion;

use super::NetShared;
use super::conn::{Conn, ConnError};
use crate::auth::mojang::MojangError;
use crate::auth::{bungee, velocity};
use crate::config::ProxyMode;
use crate::profile::{GameProfile, is_valid_name};

/// Time a client has for each login step.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

/// A logged-in player, ready for configuration (1.21.x) or play (1.16.5).
pub struct LoggedIn {
    pub profile: GameProfile,
    /// The player's real address (forwarded by a proxy if there is one).
    pub address: IpAddr,
}

/// A login that ends with a message to the player.
pub struct Rejected(pub Box<Text>);

impl Rejected {
    pub fn new(reason: Text) -> Self {
        Self(Box::new(reason))
    }
}

impl From<ConnError> for Rejected {
    fn from(e: ConnError) -> Self {
        Rejected::new(Text::literal(e.to_string()))
    }
}

fn reject(key: &str) -> Rejected {
    Rejected::new(Text::translatable(key, Vec::new()))
}

async fn next_login_packet(conn: &mut Conn, v: ProtocolVersion) -> Result<LoginPacket, ConnError> {
    let packet = conn.read_packet(STEP_TIMEOUT).await?;
    let mut r = Reader::new(&packet);
    let id = r.varint()?;
    Ok(LoginPacket::decode(v, id, &mut r)?)
}

/// Runs the login state up to Login Success (and Login Acknowledged for 1.21.x). On rejection the
/// caller sends the returned message as a login disconnect.
pub async fn login(
    conn: &mut Conn,
    handshake: &Handshake,
    v: ProtocolVersion,
    shared: &NetShared,
) -> Result<LoggedIn, Rejected> {
    let config = &shared.config;
    // BungeeCord data arrives in the handshake, before Login Start.
    if config.proxy == ProxyMode::None {
        if let Some(reason) = shared.access.ip_denial(conn.addr.ip()) {
            return Err(Rejected::new(reason));
        }
    }
    let bungee = match &config.proxy {
        ProxyMode::BungeeCord { tokens } => {
            let mut forwarded = bungee::parse(&handshake.address).map_err(|e| {
                tracing::warn!("{}: {e}", conn.addr);
                Rejected::new(Text::literal(
                    "If you wish to use IP forwarding, please enable it in your BungeeCord config as well!",
                ))
            })?;
            bungee::check_guard(&mut forwarded.properties, tokens).map_err(|e| {
                tracing::warn!("{} rejected: {e}", conn.addr);
                Rejected::new(Text::literal(
                    "Unable to authenticate - no data was forwarded by the proxy.",
                ))
            })?;
            Some(forwarded)
        }
        _ => None,
    };

    let start = match next_login_packet(conn, v).await? {
        LoginPacket::Start(s) => s,
        _ => return Err(Rejected::new(Text::literal("Expected Login Start"))),
    };
    if !is_valid_name(&start.name) {
        return Err(reject("multiplayer.disconnect.invalid_player_data"));
    }

    let (profile, address) = match &config.proxy {
        ProxyMode::Velocity { secret } => velocity_login(conn, v, secret).await?,
        ProxyMode::BungeeCord { .. } => {
            let Some(f) = bungee else {
                return Err(Rejected::new(Text::literal("No forwarded data")));
            };
            (
                GameProfile {
                    uuid: f.uuid,
                    name: start.name.clone(),
                    properties: f.properties,
                },
                f.address,
            )
        }
        ProxyMode::None if config.online_mode => online_login(conn, v, &start.name, shared).await?,
        ProxyMode::None => (GameProfile::offline(&start.name), conn.addr.ip()),
    };

    let is_op = config.whitelist_enabled && shared.operators.load().contains(&profile.uuid);
    if let Some(reason) = shared
        .access
        .player_denial(profile.uuid, address, config.whitelist_enabled, is_op)
    {
        return Err(Rejected::new(reason));
    }

    let online = shared.status.load().online;
    if config.max_players > 0 && online >= config.max_players {
        return Err(reject("multiplayer.disconnect.server_full"));
    }

    if let Some(threshold) = config.compression_threshold {
        conn.send(
            &SetCompression {
                threshold: threshold as i32,
            },
            v,
        )
        .await?;
        conn.enable_compression(threshold);
    }
    let success = LoginSuccess {
        uuid: profile.uuid,
        name: profile.name.clone(),
        properties: profile.properties.clone(),
    };
    conn.send(&success, v).await?;

    if v.has_configuration_state() {
        loop {
            match next_login_packet(conn, v).await? {
                LoginPacket::Acknowledged => break,
                LoginPacket::Cookie(_) | LoginPacket::PluginResponse(_) => {}
                _ => return Err(Rejected::new(Text::literal("Expected Login Acknowledged"))),
            }
        }
    }
    Ok(LoggedIn { profile, address })
}

async fn velocity_login(
    conn: &mut Conn,
    v: ProtocolVersion,
    secret: &[u8],
) -> Result<(GameProfile, IpAddr), Rejected> {
    let message_id = rand::random::<i32>() & i32::MAX;
    let request = LoginPluginRequest {
        message_id,
        channel: velocity::CHANNEL.into(),
        data: velocity::request_data(),
    };
    conn.send(&request, v).await?;
    loop {
        match next_login_packet(conn, v).await? {
            LoginPacket::PluginResponse(r) if r.message_id == message_id => {
                return match velocity::verify(secret, r.data.as_deref()) {
                    Ok(f) => Ok((f.profile, f.address)),
                    Err(velocity::VelocityError::NoAnswer) => Err(Rejected::new(Text::literal(
                        "This server requires you to connect with Velocity.",
                    ))),
                    Err(e) => {
                        tracing::warn!("{}: {e}", conn.addr);
                        Err(Rejected::new(Text::literal("Unable to verify player details.")))
                    }
                };
            }
            LoginPacket::PluginResponse(_) | LoginPacket::Cookie(_) => {}
            _ => return Err(Rejected::new(Text::literal("Expected the forwarding answer"))),
        }
    }
}

async fn online_login(
    conn: &mut Conn,
    v: ProtocolVersion,
    name: &str,
    shared: &NetShared,
) -> Result<(GameProfile, IpAddr), Rejected> {
    let (Some(key), Some(sessions)) = (&shared.key, &shared.sessions) else {
        return Err(Rejected::new(Text::literal("Online mode is not available")));
    };
    let verify_token: [u8; 4] = rand::random();
    let request = EncryptionRequest {
        server_id: String::new(),
        public_key: key.public_der().to_vec(),
        verify_token: verify_token.to_vec(),
        should_authenticate: true,
    };
    conn.send(&request, v).await?;
    let EncryptionResponse {
        shared_secret,
        verify_token: token,
    } = match next_login_packet(conn, v).await? {
        LoginPacket::Encryption(e) => e,
        _ => return Err(Rejected::new(Text::literal("Expected Encryption Response"))),
    };
    let bad = || Rejected::new(Text::literal("Protocol error: invalid encryption response"));
    if key.decrypt(&token).as_deref() != Some(&verify_token[..]) {
        return Err(bad());
    }
    let secret: [u8; 16] = key
        .decrypt(&shared_secret)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(bad)?;
    conn.enable_encryption(&secret);

    let hash = server_hash("", &secret, key.public_der());
    let ip = shared.config.prevent_proxy_connections.then(|| conn.addr.ip());
    match sessions.has_joined(name, &hash, ip).await {
        Ok(profile) => Ok((profile, conn.addr.ip())),
        Err(MojangError::NotAuthenticated) => Err(reject("multiplayer.disconnect.unverified_username")),
        Err(e) => {
            tracing::warn!("could not verify {name}: {e}");
            Err(reject("multiplayer.disconnect.authservers_down"))
        }
    }
}

/// Login disconnect for a rejected login (JSON text in every version).
pub fn disconnect_packet(reason: Text) -> LoginDisconnect {
    LoginDisconnect { reason }
}
