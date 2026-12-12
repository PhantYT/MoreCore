//! Network layer on Tokio (`net-*` threads): accepting connections, status, login, the 1.21
//! configuration state, and the play-state reader and writer tasks of every player.

pub mod access;
pub mod configuration;
pub mod conn;
pub mod login;
pub mod outbound;
pub mod play;
mod proxy_protocol;
pub mod status;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use morecore_protocol::Reader;
use morecore_protocol::crypto::ServerKey;
use morecore_protocol::frame::FrameEncoder;
use morecore_protocol::packets::ClientInformation;
use morecore_protocol::packets::handshake::{Handshake, Intent};
use morecore_protocol::packets::status::{PongResponse, StatusPacket, StatusResponse};
use morecore_text::Text;
use morecore_types::ProtocolVersion;
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

use self::configuration::ConfigFrames;
use self::conn::{Conn, ConnError};
use self::outbound::{ConnState, PlayerConn};
use self::status::{StatusInfo, StatusStatic};
use crate::auth::mojang::{SESSION_SERVER, SessionServer};
use crate::config::{ProxyMode, ServerConfig};
use crate::game::{GameEvent, JoinRequest, PlayerId};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Everything connection tasks share.
pub struct NetShared {
    pub(crate) access: access::AccessControl,
    pub config: Arc<ServerConfig>,
    /// RSA key for online mode without a proxy.
    pub key: Option<ServerKey>,
    pub sessions: Option<SessionServer>,
    pub game: crossbeam_channel::Sender<GameEvent>,
    pub(crate) command_timing: Option<crate::game::command_timing::Budget>,
    /// Player count and sample, published by the game.
    pub status: ArcSwap<StatusInfo>,
    pub status_static: StatusStatic,
    config_frames: ConfigFrames,
    passive_target: AtomicI32,
    next_player: AtomicU64,
    throttle: Mutex<HashMap<IpAddr, Instant>>,
}

impl NetShared {
    pub fn new(
        config: Arc<ServerConfig>,
        game: crossbeam_channel::Sender<GameEvent>,
        status_static: StatusStatic,
        access: access::AccessControl,
    ) -> Result<Self, String> {
        let direct_online = config.online_mode && config.proxy == ProxyMode::None;
        let key = if direct_online {
            Some(ServerKey::generate().map_err(|e| format!("cannot generate the server key: {e}"))?)
        } else {
            None
        };
        let sessions = if direct_online {
            Some(SessionServer::new(SESSION_SERVER).map_err(|e| e.to_string())?)
        } else {
            None
        };
        Ok(Self {
            access,
            config,
            key,
            sessions,
            game,
            command_timing: (std::env::var("MORECORE_TIMING_SELF_TP").as_deref() == Ok("1"))
                .then(Default::default),
            status: ArcSwap::from_pointee(StatusInfo::default()),
            status_static,
            config_frames: ConfigFrames::default(),
            passive_target: AtomicI32::new(0),
            next_player: AtomicU64::new(1),
            throttle: Mutex::new(HashMap::new()),
        })
    }

    /// Avoid queueing unsupported entity interactions when the one fixture is absent.
    pub(crate) fn set_passive_target(&self, id: Option<i32>) {
        self.passive_target.store(id.unwrap_or(0), Ordering::Release);
    }

    pub(crate) fn access_denial(&self, uuid: u128, address: IpAddr, apply_whitelist: bool) -> Option<Text> {
        self.access.player_denial(uuid, address, apply_whitelist)
    }

    /// Whether `ip` logged in too recently (connection throttle). Like CraftBukkit, connections from
    /// this machine (a local proxy, tests) are never throttled.
    fn throttled(&self, ip: IpAddr) -> bool {
        let Some(window) = self.config.connection_throttle else {
            return false;
        };
        let Some(ip) = throttle_ip(ip) else {
            return false;
        };
        let Ok(mut map) = self.throttle.lock() else {
            return false;
        };
        // Capture the time in the same order as updates to the shared map.
        record_throttle(&mut map, ip, Instant::now(), window)
    }
}

fn throttle_ip(ip: IpAddr) -> Option<IpAddr> {
    let canonical = ip.to_canonical();
    (!canonical.is_loopback()).then_some(canonical)
}

fn record_throttle(map: &mut HashMap<IpAddr, Instant>, ip: IpAddr, now: Instant, window: Duration) -> bool {
    if map.len() > 4096 {
        map.retain(|_, t| now.duration_since(*t) < window);
    }
    map.insert(ip, now)
        .is_some_and(|prev| now.duration_since(prev) < window)
}

async fn wait_for_listener_shutdown(shutdown: &mut watch::Receiver<bool>) {
    // An already true flag or loss of the owner both end the listener.
    // In particular, a closed watch channel must not feed a ready error forever.
    let _ = shutdown.wait_for(|requested| *requested).await;
}

/// Accepts connections until shutdown is requested or the listener owner goes away.
pub async fn listen(listener: TcpListener, shared: Arc<NetShared>, mut shutdown: watch::Receiver<bool>) {
    loop {
        tokio::select! {
            biased;
            () = wait_for_listener_shutdown(&mut shutdown) => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, addr)) => {
                    tokio::spawn(handle(stream, addr, Arc::clone(&shared)));
                }
                Err(e) => {
                    // Usually out of file descriptors: back off instead of spinning.
                    tracing::warn!("accept failed: {e}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
        }
    }
}

async fn handle(mut stream: TcpStream, peer: SocketAddr, shared: Arc<NetShared>) {
    let mut addr = peer;
    if let Some(trusted) = &shared.config.proxy_protocol {
        if !trusted.contains(&peer.ip().to_canonical()) {
            return;
        }
        match tokio::time::timeout(Duration::from_secs(3), proxy_protocol::read_header(&mut stream)).await {
            Ok(Ok(forwarded)) => addr = forwarded.unwrap_or(peer),
            _ => {
                tracing::debug!(%peer, "PROXY preamble missing, invalid, or timed out");
                return;
            }
        }
    }
    let _ = stream.set_nodelay(true);
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, legacy_ping(&stream, &shared)).await {
        Ok(Ok(true)) | Err(_) => return,
        Ok(Err(_)) => return,
        Ok(Ok(false)) => {}
    }
    let mut conn = Conn::new(stream, addr, shared.config.compression_level);
    let handshake = match read_handshake(&mut conn).await {
        Ok(h) => h,
        Err(e) => {
            tracing::debug!("{addr}: handshake failed: {e}");
            return;
        }
    };
    match handshake.intent {
        Intent::Status => {
            if let Err(e) = status(&mut conn, &handshake, &shared).await {
                tracing::debug!("{addr}: status: {e}");
            }
        }
        Intent::Login | Intent::Transfer => login_and_play(conn, handshake, shared).await,
    }
}

/// Answers a pre-1.7 server list ping; returns whether the connection was one.
async fn legacy_ping(stream: &TcpStream, shared: &NetShared) -> std::io::Result<bool> {
    let mut first = [0u8; 3];
    let mut n = stream.peek(&mut first).await?;
    if n == 0 || first[0] != 0xFE {
        return Ok(false);
    }
    if n < 3 {
        // Old clients send everything at once; give a split packet a moment to arrive.
        tokio::time::sleep(Duration::from_millis(50)).await;
        n = stream.peek(&mut first).await?;
    }
    let kind = match status::legacy_route(&first[..n], shared.config.enable_status) {
        status::LegacyRoute::Modern => return Ok(false),
        status::LegacyRoute::Ignore => return Ok(true),
        status::LegacyRoute::Reply(kind) => kind,
    };
    let response = status::legacy_response(kind, &shared.status_static, &shared.status.load());
    // The stream is borrowed; write through a duplicate handle is not possible, so use try_write.
    let mut written = 0;
    while written < response.len() {
        stream.writable().await?;
        match stream.try_write(&response[written..]) {
            Ok(k) => written += k,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

async fn read_handshake(conn: &mut Conn) -> Result<Handshake, ConnError> {
    let packet = conn.read_packet(HANDSHAKE_TIMEOUT).await?;
    let mut r = Reader::new(&packet);
    if r.varint()? != 0 {
        return Err(ConnError::Protocol("expected a handshake".into()));
    }
    let h = Handshake::decode(&mut r)?;
    r.finish()?;
    Ok(h)
}

async fn status(conn: &mut Conn, handshake: &Handshake, shared: &NetShared) -> Result<(), ConnError> {
    if !shared.config.enable_status {
        return Ok(());
    }
    // Status packets are the same in every version; encode with the newest table.
    let v = ProtocolVersion::LATEST;
    for _ in 0..2 {
        let packet = conn.read_packet(HANDSHAKE_TIMEOUT).await?;
        let mut r = Reader::new(&packet);
        let id = r.varint()?;
        match StatusPacket::decode(id, &mut r)? {
            StatusPacket::Request => {
                let json =
                    status::status_json(handshake.protocol, &shared.status_static, &shared.status.load());
                conn.send(&StatusResponse { json }, v).await?;
            }
            StatusPacket::Ping(p) => {
                conn.send(&PongResponse { payload: p.payload }, v).await?;
                break;
            }
        }
    }
    let _ = conn.stream.shutdown().await;
    Ok(())
}

fn default_client_information() -> ClientInformation {
    ClientInformation {
        locale: "en_us".into(),
        view_distance: 10,
        chat_mode: 0,
        chat_colors: true,
        skin_parts: 0x7F,
        main_hand: 1,
        text_filtering: false,
        allow_server_listing: true,
        particle_status: 0,
    }
}

async fn login_and_play(mut conn: Conn, handshake: Handshake, shared: Arc<NetShared>) {
    let addr = conn.addr;
    let Some(version) = ProtocolVersion::from_protocol(handshake.protocol) else {
        // VER-2: unsupported clients get a readable message (the login disconnect is JSON text with
        // packet id 0 in every version).
        let reason = Text::literal(format!(
            "Unsupported Minecraft version. This server supports {}.",
            ProtocolVersion::supported_list()
        ));
        conn.close_with(&login::disconnect_packet(reason), ProtocolVersion::LATEST)
            .await;
        return;
    };
    if handshake.intent == Intent::Transfer && !shared.config.accepts_transfers {
        let reason = Text::translatable("multiplayer.disconnect.transfers_disabled", Vec::new());
        conn.close_with(&login::disconnect_packet(reason), version).await;
        return;
    }
    if shared.throttled(addr.ip()) {
        let reason = Text::literal("Connection throttled! Please wait before reconnecting.");
        conn.close_with(&login::disconnect_packet(reason), version).await;
        return;
    }

    let logged_in = match login::login(&mut conn, &handshake, version, &shared).await {
        Ok(l) => l,
        Err(login::Rejected(reason)) => {
            tracing::info!("{addr} ({version}) was refused: {}", reason.to_plain());
            conn.close_with(&login::disconnect_packet(*reason), version).await;
            return;
        }
    };
    let name = logged_in.profile.name.clone();
    let mut info = None;
    let mut brand = None;
    if version.has_configuration_state() {
        match configuration::configure(&mut conn, version, &shared.config_frames).await {
            Ok(c) => {
                info = c.info;
                brand = c.brand;
            }
            Err(e) => {
                tracing::info!("{name} ({addr}) left during configuration: {e}");
                return;
            }
        }
    }
    tracing::info!(
        "{name} [{}] logged in from {} with {version}{}",
        crate::profile::uuid_string(logged_in.profile.uuid),
        logged_in.address,
        brand.as_deref().map(|b| format!(" ({b})")).unwrap_or_default()
    );

    let id: PlayerId = shared.next_player.fetch_add(1, Ordering::Relaxed);
    let (stream, decoder, encoder, cipher) = conn.into_parts();
    let (rd, wr) = stream.into_split();
    let (tx, rx) = mpsc::unbounded_channel();
    let state = Arc::new(ConnState::new());
    let join = JoinRequest {
        id,
        profile: logged_in.profile,
        version,
        address: logged_in.address,
        conn: PlayerConn::new(
            tx.clone(),
            Arc::clone(&state),
            version,
            shared.config.max_outbound_queue,
        ),
        info: info.unwrap_or_else(default_client_information),
        brand,
    };
    if shared.game.send(GameEvent::Join(Box::new(join))).is_err() {
        return;
    }
    tokio::spawn(play::write_loop(
        wr,
        rx,
        encoder,
        cipher,
        version,
        Arc::clone(&state),
    ));
    let end = play::read_loop(
        rd,
        decoder,
        version,
        id,
        &shared.game,
        &state,
        &tx,
        shared.config.packet_limit_per_second,
        shared.command_timing.as_ref(),
        &shared.passive_target,
    )
    .await;
    drop(tx);
    if !end.kicked {
        state.close();
    }
    let _ = shared.game.send(GameEvent::Left(id, end.reason));
}

/// Frame encoder for the play state with the server's compression settings.
pub fn play_encoder(config: &ServerConfig) -> FrameEncoder {
    FrameEncoder::new(config.compression_threshold, config.compression_level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_throttle_shares_a_bucket_for_native_and_mapped_ipv4() {
        use std::net::{Ipv4Addr, Ipv6Addr};

        let native = Ipv4Addr::new(192, 0, 2, 6);
        let mapped = native.to_ipv6_mapped();
        let other = Ipv4Addr::new(192, 0, 2, 7);
        let window = Duration::from_secs(3);
        let now = Instant::now();
        let native = throttle_ip(native.into()).unwrap();
        let mapped = throttle_ip(mapped.into()).unwrap();
        let other = throttle_ip(other.into()).unwrap();
        assert_eq!(native, mapped);
        assert!(throttle_ip(Ipv4Addr::LOCALHOST.to_ipv6_mapped().into()).is_none());
        assert!(throttle_ip(Ipv6Addr::LOCALHOST.into()).is_none());

        let mut map = HashMap::new();
        assert!(!record_throttle(&mut map, native, now, window));
        assert!(record_throttle(
            &mut map,
            mapped,
            now + Duration::from_secs(1),
            window
        ));
        assert!(!record_throttle(
            &mut map,
            other,
            now + Duration::from_secs(2),
            window
        ));
        assert!(!record_throttle(
            &mut map,
            native,
            now + Duration::from_secs(4),
            window
        ));
        assert_eq!(map.len(), 2);
    }

    #[tokio::test]
    async fn listener_shutdown_observes_current_flag_and_owner_drop() {
        let (_owner, mut stopped) = watch::channel(true);
        tokio::time::timeout(Duration::from_secs(2), wait_for_listener_shutdown(&mut stopped))
            .await
            .expect("an already requested stop should not wait for another send");

        let (owner, mut stopping) = watch::channel(false);
        let mut stop = std::pin::pin!(wait_for_listener_shutdown(&mut stopping));
        assert!(
            std::future::poll_fn(|cx| match stop.as_mut().poll(cx) {
                std::task::Poll::Ready(()) => std::task::Poll::Ready(false),
                std::task::Poll::Pending => std::task::Poll::Ready(true),
            })
            .await
        );
        owner.send(true).unwrap();
        tokio::time::timeout(Duration::from_secs(2), stop)
            .await
            .expect("wake an active listener");

        let (owner, mut orphaned) = watch::channel(false);
        drop(owner);
        tokio::time::timeout(Duration::from_secs(2), wait_for_listener_shutdown(&mut orphaned))
            .await
            .expect("a dropped owner cannot request a later stop");
    }
}
