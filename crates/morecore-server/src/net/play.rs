//! Play state I/O: a reader task decodes packets for the game, a writer task frames, encrypts and
//! writes what the game queued. Keep-alive and latency live here, so a slow tick never causes a
//! false timeout (MT-18).

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use morecore_protocol::Reader;
use morecore_protocol::frame::{FrameDecoder, FrameEncoder, StreamCipher};
use morecore_protocol::packets::encode;
use morecore_protocol::packets::play::{KeepAliveS2C, PlayDisconnect, PlayPacket};
use morecore_text::Text;
use morecore_types::ProtocolVersion;
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

use super::outbound::{ConnState, Outbound};
use crate::game::{
    GameEvent, PlayerId,
    command_timing::{Budget, QueuedPacket},
};

const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
/// A keep-alive unanswered this long ends the connection.
const KEEPALIVE_TIMEOUT_MS: i64 = 30_000;
/// The writer writes early once this much is buffered.
const WRITE_THRESHOLD: usize = 64 * 1024;

/// Token bucket for client packets (NET-7): `rate` per second with a burst of two seconds.
struct RateLimit {
    tokens: f64,
    rate: f64,
    last: Instant,
}

impl RateLimit {
    fn new(per_second: u32) -> Option<Self> {
        (per_second > 0).then(|| Self {
            tokens: f64::from(per_second) * 2.0,
            rate: f64::from(per_second),
            last: Instant::now(),
        })
    }

    fn allow(&mut self) -> bool {
        let now = Instant::now();
        let refill = now.duration_since(self.last).as_secs_f64() * self.rate;
        self.last = now;
        self.tokens = (self.tokens + refill).min(self.rate * 2.0);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

/// How the reader ended.
pub struct ReadEnd {
    pub reason: String,
    /// A disconnect packet was queued; the writer closes the connection after sending it.
    pub kicked: bool,
}

fn ended(reason: impl Into<String>, kicked: bool) -> ReadEnd {
    ReadEnd {
        reason: reason.into(),
        kicked,
    }
}

// These are currently informational only. In particular modern AFK clients send
// ClientTickEnd continuously; the region does not consume any of these markers.
fn play_housekeeping(packet: &PlayPacket) -> bool {
    matches!(
        packet,
        PlayPacket::Pong(_) | PlayPacket::PlayerLoaded | PlayPacket::ClientTickEnd
    )
}

/// Reads and decodes play packets until the connection ends.
#[allow(clippy::too_many_arguments)]
pub(super) async fn read_loop(
    mut rd: OwnedReadHalf,
    mut decoder: FrameDecoder,
    version: ProtocolVersion,
    id: PlayerId,
    game: &crossbeam_channel::Sender<GameEvent>,
    state: &ConnState,
    tx: &mpsc::UnboundedSender<Outbound>,
    packet_limit: u32,
    command_timing: Option<&Budget>,
    passive_target: &AtomicI32,
) -> ReadEnd {
    let mut limit = RateLimit::new(packet_limit);
    let mut tab_limit = RateLimit::new(20).expect("positive tab refill");
    let kick = |reason: Text| {
        if let Ok(p) = encode(&PlayDisconnect { reason }, version) {
            // Charged like every queued message: the writer releases what it writes.
            let charge = p.len();
            state.charge(charge);
            if tx.send(Outbound::Disconnect(p)).is_err() {
                state.release(charge);
            }
        }
    };
    loop {
        loop {
            let packet = match decoder.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => break,
                Err(e) => {
                    kick(Text::literal("Invalid packet"));
                    return ended(format!("bad frame: {e}"), true);
                }
            };
            if limit.as_mut().is_some_and(|l| !l.allow()) {
                kick(Text::literal("Kicked for exceeding packet rate limit"));
                return ended("packet rate limit exceeded", true);
            }
            let mut r = Reader::new(&packet);
            let decoded = r
                .varint()
                .and_then(|pid| PlayPacket::decode(version, pid, &mut r));
            match decoded {
                Ok(PlayPacket::KeepAlive(k)) => state.answer_keepalive(k.id),
                Ok(PlayPacket::Other(_)) => {}
                Ok(ref p) if play_housekeeping(p) => {}
                Ok(PlayPacket::InteractEntity { target })
                    if passive_target.load(Ordering::Acquire) != target => {}
                Ok(PlayPacket::TabComplete { .. }) if !tab_limit.allow() => {}
                Ok(p) => {
                    let p = if let Some(budget) = command_timing {
                        budget.wrap(p)
                    } else {
                        QueuedPacket::Ordinary(p)
                    };
                    if game.send(GameEvent::Packet(id, p)).is_err() {
                        return ended("server stopping", false);
                    }
                }
                Err(e) => {
                    kick(Text::literal("Invalid packet"));
                    return ended(format!("bad packet: {e}"), true);
                }
            }
        }
        tokio::select! {
            read = rd.read_buf(decoder.read_buf(8192)) => match read {
                Ok(0) => return ended("disconnected", false),
                Ok(n) => decoder.commit(n),
                Err(e) => return ended(format!("read error: {e}"), false),
            },
            () = state.reader_closed() => return ended("connection closed", false),
        }
    }
}

enum After {
    Continue,
    Write,
    Close,
}

/// A slow socket write must not postpone an already-requested connection close.
/// A partially written frame is never resumed: the caller drops the connection.
async fn write_while_open(
    wr: &mut (impl AsyncWrite + Unpin),
    bytes: &[u8],
    state: &ConnState,
) -> std::io::Result<()> {
    tokio::select! {
        biased;
        () = state.writer_closed() => Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "connection closed while writing",
        )),
        written = wr.write_all(bytes) => written,
    }
}

struct Writer {
    buf: Vec<u8>,
    charged: usize,
    encoder: FrameEncoder,
    version: ProtocolVersion,
}

impl Writer {
    fn append(&mut self, msg: Outbound) -> After {
        self.charged += msg.charge();
        match msg {
            Outbound::Packet(p) => self.encoder.frame(&p, &mut self.buf),
            Outbound::SharedPacket(p) => self.encoder.frame(&p, &mut self.buf),
            Outbound::InlineRemoveEntity(p) => self.encoder.frame(p.as_bytes(), &mut self.buf),
            Outbound::Frame(f) => self.buf.extend_from_slice(&f),
            Outbound::Chunk(c) => self.buf.extend_from_slice(c.frames(self.version, self.encoder)),
            Outbound::Flush => return After::Write,
            Outbound::Disconnect(p) => {
                self.encoder.frame(&p, &mut self.buf);
                return After::Close;
            }
        }
        if self.buf.len() >= WRITE_THRESHOLD {
            After::Write
        } else {
            After::Continue
        }
    }

    async fn write(
        &mut self,
        wr: &mut OwnedWriteHalf,
        cipher: &mut Option<StreamCipher>,
        state: &ConnState,
    ) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            if let Some(c) = cipher {
                c.apply(&mut self.buf);
            }
            write_while_open(wr, &self.buf, state).await?;
            self.buf.clear();
            // Keep a moderate buffer, release the rest after a burst of chunks.
            if self.buf.capacity() > 4 * WRITE_THRESHOLD {
                self.buf.shrink_to(WRITE_THRESHOLD);
            }
        }
        state.release(std::mem::take(&mut self.charged));
        Ok(())
    }
}

/// Writes what the game queues; sends keep-alives. Ends when the game drops the connection, on a
/// disconnect, on a write error or when the reader closes the connection.
pub async fn write_loop(
    mut wr: OwnedWriteHalf,
    mut rx: mpsc::UnboundedReceiver<Outbound>,
    encoder: FrameEncoder,
    mut cipher: Option<StreamCipher>,
    version: ProtocolVersion,
    state: Arc<ConnState>,
) {
    let mut w = Writer {
        buf: Vec::with_capacity(16 * 1024),
        charged: 0,
        encoder,
        version,
    };
    let mut keepalive = tokio::time::interval_at(
        tokio::time::Instant::now() + KEEPALIVE_INTERVAL,
        KEEPALIVE_INTERVAL,
    );
    keepalive.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let result: std::io::Result<()> = async {
        loop {
            tokio::select! {
                msg = rx.recv() => {
                    let Some(msg) = msg else {
                        w.write(&mut wr, &mut cipher, &state).await?;
                        return Ok(());
                    };
                    let mut after = w.append(msg);
                    while matches!(after, After::Continue) {
                        match rx.try_recv() {
                            Ok(m) => after = w.append(m),
                            Err(_) => break,
                        }
                    }
                    match after {
                        After::Continue => {}
                        After::Write => w.write(&mut wr, &mut cipher, &state).await?,
                        After::Close => {
                            w.write(&mut wr, &mut cipher, &state).await?;
                            let _ = wr.shutdown().await;
                            return Ok(());
                        }
                    }
                }
                _ = keepalive.tick() => {
                    // The writer's own messages are charged like the game's, because `write`
                    // releases everything it appended.
                    if state.keepalive_pending_ms().is_some_and(|ms| ms >= KEEPALIVE_TIMEOUT_MS) {
                        if let Ok(p) = encode(&PlayDisconnect { reason: Text::translatable("disconnect.timeout", Vec::new()) }, version) {
                            state.charge(p.len());
                            w.append(Outbound::Disconnect(p));
                        }
                        w.write(&mut wr, &mut cipher, &state).await?;
                        let _ = wr.shutdown().await;
                        return Ok(());
                    }
                    if let Some(p) = state.begin_keepalive().and_then(|id| encode(&KeepAliveS2C { id }, version).ok()) {
                        state.charge(p.len());
                        w.append(Outbound::Packet(p));
                        w.write(&mut wr, &mut cipher, &state).await?;
                    }
                }
                () = state.writer_closed() => return Ok(()),
            }
        }
    }
    .await;
    if let Err(e) = result {
        tracing::debug!("write error: {e}");
    }
    // Messages still queued were charged; nothing reads them any more.
    rx.close();
    while let Ok(m) = rx.try_recv() {
        state.release(m.charge());
    }
    state.release(w.charged);
    state.close();
}

#[cfg(test)]
mod tests {
    use super::super::outbound::{InlineRemoveFanout, PlayerConn};
    use super::*;
    use morecore_protocol::packets::play::RemoveEntities;

    #[test]
    fn idle_play_markers_do_not_enter_the_game_queue() {
        use morecore_protocol::packets::{KeepAliveC2S, PongC2S};

        for packet in [
            PlayPacket::ClientTickEnd,
            PlayPacket::PlayerLoaded,
            PlayPacket::Pong(PongC2S { id: 17 }),
        ] {
            assert!(play_housekeeping(&packet), "{packet:?}");
        }
        // Keep-alive is served in the network reader separately; other acknowledgments
        // and actual input must retain their normal routing.
        for packet in [
            PlayPacket::KeepAlive(KeepAliveC2S { id: 17 }),
            PlayPacket::ConfirmTeleport { id: 7 },
            PlayPacket::ChunkBatchReceived {
                chunks_per_tick: 10.0,
            },
            PlayPacket::Swing { offhand: false },
        ] {
            assert!(!play_housekeeping(&packet), "{packet:?}");
        }
    }

    #[tokio::test]
    async fn closing_connection_cancels_a_backpressured_play_write() {
        let state = ConnState::new();
        let (mut writer, mut reader) = tokio::io::duplex(16);
        let mut received = [0; 8];
        let (sent, read) = tokio::join!(
            write_while_open(&mut writer, b"ordinary", &state),
            reader.read_exact(&mut received)
        );
        sent.unwrap();
        read.unwrap();
        assert_eq!(&received, b"ordinary");

        let (mut writer, mut reader) = tokio::io::duplex(1);
        let mut prefix = [0; 1];
        // Once one byte reaches the peer, the remainder cannot fit. Keep the
        // peer open and ask for a close while the write is still waiting.
        let outcome = tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(write_while_open(&mut writer, b"blocked", &state), async {
                reader.read_exact(&mut prefix).await.unwrap();
                state.close();
            })
        })
        .await
        .expect("closure woke the saturated writer");
        assert_eq!(&prefix, b"b");
        assert_eq!(outcome.0.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
    }

    #[test]
    fn shared_unframed_bytes_pass_through_each_writers_original_framing() {
        for version in ProtocolVersion::ALL {
            let raw = encode(&RemoveEntities { ids: vec![91_773] }, version).unwrap();
            for threshold in [None, Some(0), Some(256)] {
                let writer = || Writer {
                    buf: Vec::new(),
                    charged: 0,
                    encoder: FrameEncoder::new(threshold, 4),
                    version,
                };
                let mut ordinary = writer();
                let mut shared = writer();
                assert!(matches!(
                    ordinary.append(Outbound::Packet(raw.clone())),
                    After::Continue
                ));
                assert!(matches!(
                    shared.append(Outbound::SharedPacket(Arc::from(raw.clone()))),
                    After::Continue
                ));
                assert_eq!(ordinary.buf, shared.buf, "{version}, compression {threshold:?}");
                assert_eq!(ordinary.charged, raw.len());
                assert_eq!(shared.charged, raw.len());
                assert!(matches!(ordinary.append(Outbound::Flush), After::Write));
                assert!(matches!(shared.append(Outbound::Flush), After::Write));
            }
        }
    }

    #[test]
    fn inline_entity_fanout_preserves_framing_and_compression() {
        for version in ProtocolVersion::ALL {
            let entity_id = 2_097_152;
            let bytes = encode(&RemoveEntities { ids: vec![entity_id] }, version).unwrap();
            for threshold in [None, Some(0), Some(256)] {
                let writer = || Writer {
                    buf: Vec::new(),
                    charged: 0,
                    encoder: FrameEncoder::new(threshold, 4),
                    version,
                };
                let (tx, mut rx) = mpsc::unbounded_channel();
                let mut conn = PlayerConn::new(tx, Arc::new(ConnState::new()), version, usize::MAX);
                InlineRemoveFanout::new(entity_id).send(&mut conn);
                let msg = rx.try_recv().unwrap();
                assert!(matches!(&msg, Outbound::InlineRemoveEntity(_)));
                let mut ordinary = writer();
                let mut inline = writer();
                assert!(matches!(
                    ordinary.append(Outbound::Packet(bytes.clone())),
                    After::Continue
                ));
                assert!(matches!(inline.append(msg), After::Continue));
                assert_eq!(ordinary.buf, inline.buf, "{version}, compression {threshold:?}");
                assert_eq!(ordinary.charged, inline.charged);
                assert!(matches!(ordinary.append(Outbound::Flush), After::Write));
                assert!(matches!(inline.append(Outbound::Flush), After::Write));
            }
        }
    }
}
