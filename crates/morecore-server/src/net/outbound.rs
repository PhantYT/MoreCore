//! The game's side of a connection: [`PlayerConn`] queues [`Outbound`] messages for the
//! connection's writer task; [`ConnState`] holds the few values both sides share (atomics only).

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use morecore_data::packets::PlayS2C;
use morecore_protocol::Write;
use morecore_protocol::frame::FrameEncoder;
use morecore_protocol::packets::play::RemoveEntities;
use morecore_protocol::packets::{Clientbound, encode_into};
use morecore_types::ProtocolVersion;
use morecore_world::Chunk;
use tokio::sync::{Notify, mpsc};

/// Bytes charged to the outbound queue for a chunk before it is encoded (typical compressed size).
pub const CHUNK_CHARGE: usize = 8 * 1024;

/// A message for a connection's writer task.
pub enum Outbound {
    /// Unframed packet (VarInt id + body) for this connection's version; framed by the writer.
    Packet(Vec<u8>),
    /// Same unframed bytes shared with other connections using this protocol version.
    SharedPacket(Arc<[u8]>),
    /// One entity removal, unframed and small enough to queue without a heap allocation.
    InlineRemoveEntity(InlineRemoveEntity),
    /// Complete frame shared with other connections of the same version.
    Frame(Arc<[u8]>),
    /// Chunk column; encoded and compressed on a network thread, once per version.
    Chunk(Arc<ChunkFrames>),
    /// End of the game tick: write everything queued so far in one go.
    Flush,
    /// Write this packet (unframed), then close the connection.
    Disconnect(Vec<u8>),
}

impl Outbound {
    /// Bytes this message counts against the queue limit.
    pub fn charge(&self) -> usize {
        match self {
            Self::Packet(p) | Self::Disconnect(p) => p.len(),
            Self::SharedPacket(f) | Self::Frame(f) => f.len(),
            Self::InlineRemoveEntity(p) => p.as_bytes().len(),
            Self::Chunk(_) => CHUNK_CHARGE,
            Self::Flush => 0,
        }
    }
}

/// Exactly the unframed RemoveEntities encoding for a single entity.
#[derive(Clone, Copy)]
pub struct InlineRemoveEntity {
    // At most five bytes for each i32 VarInt, plus one byte for the count (always 1).
    bytes: [u8; 11],
    len: usize,
}

impl InlineRemoveEntity {
    fn new(version: ProtocolVersion, entity_id: i32) -> Option<Self> {
        let packet_id = PlayS2C::EntityDestroy.id(version)?;
        let mut packet = Self {
            bytes: [0; 11],
            len: 0,
        };
        packet.write_varint(packet_id);
        packet.write_varint(1);
        packet.write_varint(entity_id);
        Some(packet)
    }

    fn write_varint(&mut self, value: i32) {
        let mut value = value as u32;
        while value >= 0x80 {
            self.bytes[self.len] = (value as u8 & 0x7f) | 0x80;
            self.len += 1;
            value >>= 7;
        }
        self.bytes[self.len] = value as u8;
        self.len += 1;
    }

    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// Same packet body for several recipients. Each version is encoded lazily once; the writer
/// still frames the bytes against each recipient's own compression and encryption settings.
pub(crate) struct UnframedFanout<P> {
    packet: P,
    bytes: [Option<Arc<[u8]>>; ProtocolVersion::COUNT],
}

impl<P: Clientbound> UnframedFanout<P> {
    pub(crate) fn new(packet: P) -> Self {
        Self {
            packet,
            bytes: Default::default(),
        }
    }

    pub(crate) fn send(&mut self, receiver: &mut PlayerConn) {
        let version = receiver.version();
        let slot = &mut self.bytes[version.index()];
        let bytes = if let Some(bytes) = slot {
            Arc::clone(bytes)
        } else {
            let mut raw = Vec::with_capacity(32);
            if let Err(e) = encode_into(&self.packet, version, &mut raw) {
                tracing::debug!("not sending {} to {}: {e}", P::NAME, version);
                return;
            }
            let bytes = Arc::<[u8]>::from(raw);
            *slot = Some(Arc::clone(&bytes));
            bytes
        };
        receiver.push(Outbound::SharedPacket(bytes));
    }
}

/// Keep one independently charged removal per recipient without allocating
/// a shared body for these very small, fixed-maximum packets.
pub(crate) struct InlineRemoveFanout {
    entity_id: i32,
    packets: [Option<InlineRemoveEntity>; ProtocolVersion::COUNT],
    fallback: Option<UnframedFanout<RemoveEntities>>,
}

impl InlineRemoveFanout {
    pub(crate) fn new(entity_id: i32) -> Self {
        Self {
            entity_id,
            packets: [None; ProtocolVersion::COUNT],
            fallback: None,
        }
    }

    pub(crate) fn send(&mut self, receiver: &mut PlayerConn) {
        let version = receiver.version();
        let slot = &mut self.packets[version.index()];
        if slot.is_none() {
            *slot = InlineRemoveEntity::new(version, self.entity_id);
        }
        if let Some(packet) = *slot {
            receiver.push(Outbound::InlineRemoveEntity(packet));
        } else {
            self.fallback
                .get_or_insert_with(|| {
                    UnframedFanout::new(RemoveEntities {
                        ids: vec![self.entity_id],
                    })
                })
                .send(receiver);
        }
    }
}

/// A chunk snapshot and its frames, built at most once per protocol version.
pub struct ChunkFrames {
    chunk: Arc<Chunk>,
    frames: [OnceLock<Box<[u8]>>; ProtocolVersion::COUNT],
}

impl ChunkFrames {
    pub fn new(chunk: Arc<Chunk>) -> Self {
        Self {
            chunk,
            frames: Default::default(),
        }
    }

    pub fn chunk(&self) -> &Arc<Chunk> {
        &self.chunk
    }

    /// The framed packets that send the chunk to a client of `version`.
    pub fn frames(&self, version: ProtocolVersion, encoder: FrameEncoder) -> &[u8] {
        self.frames[version.index()].get_or_init(|| {
            let mut out = Vec::new();
            let mut packet = Vec::new();
            for (kind, body) in morecore_world::net::chunk_packets(&self.chunk, version) {
                let Some(id) = kind.id(version) else { continue };
                packet.clear();
                packet.reserve(body.len() + 3);
                packet.write_varint(id);
                packet.extend_from_slice(&body);
                encoder.frame(&packet, &mut out);
            }
            out.into_boxed_slice()
        })
    }
}

const NO_KEEPALIVE: i64 = i64::MIN;

/// Values shared between the game and a connection's reader and writer tasks.
pub struct ConnState {
    started: Instant,
    queued: AtomicUsize,
    closed: AtomicBool,
    reader_wake: Notify,
    writer_wake: Notify,
    /// Send timestamp (also wire ID) of the unanswered round, or `NO_KEEPALIVE`.
    keepalive_id: AtomicI64,
    /// Smoothed round-trip time in milliseconds.
    latency_ms: AtomicU32,
}

impl Default for ConnState {
    fn default() -> Self {
        Self::new()
    }
}

impl ConnState {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            queued: AtomicUsize::new(0),
            closed: AtomicBool::new(false),
            reader_wake: Notify::new(),
            writer_wake: Notify::new(),
            keepalive_id: AtomicI64::new(NO_KEEPALIVE),
            latency_ms: AtomicU32::new(0),
        }
    }

    fn now_ms(&self) -> i64 {
        self.started.elapsed().as_millis() as i64
    }

    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    pub(crate) fn charge(&self, bytes: usize) {
        self.queued.fetch_add(bytes, Ordering::Relaxed);
    }

    pub(crate) fn release(&self, bytes: usize) {
        // Never wrap below zero: a wrapped counter would look like a client that stopped reading.
        let mut prev = self.queued.load(Ordering::Relaxed);
        loop {
            let next = prev.saturating_sub(bytes);
            match self
                .queued
                .compare_exchange_weak(prev, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(actual) => prev = actual,
            }
        }
        debug_assert!(
            prev >= bytes,
            "released {bytes} queued bytes, only {prev} were charged"
        );
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Marks the connection closed and wakes both tasks so they stop.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
        // `notify_one` keeps a permit if the task is not waiting right now.
        self.reader_wake.notify_one();
        self.writer_wake.notify_one();
    }

    pub(crate) async fn reader_closed(&self) {
        if !self.is_closed() {
            self.reader_wake.notified().await;
        }
    }

    pub(crate) async fn writer_closed(&self) {
        if !self.is_closed() {
            self.writer_wake.notified().await;
        }
    }

    pub fn latency_ms(&self) -> u32 {
        self.latency_ms.load(Ordering::Relaxed)
    }

    /// Starts a keep-alive round; returns its id, or `None` while the previous one is unanswered.
    pub(crate) fn begin_keepalive(&self) -> Option<i64> {
        if self.keepalive_id.load(Ordering::Acquire) != NO_KEEPALIVE {
            return None;
        }
        let now = self.now_ms();
        self.keepalive_id.store(now, Ordering::Release);
        Some(now)
    }

    /// How long the current keep-alive has been unanswered.
    pub(crate) fn keepalive_pending_ms(&self) -> Option<i64> {
        let sent = self.keepalive_id.load(Ordering::Acquire);
        (sent != NO_KEEPALIVE).then(|| self.now_ms() - sent)
    }

    /// A keep-alive answer arrived; unknown ids are ignored (the timeout handles dead clients).
    pub(crate) fn answer_keepalive(&self, id: i64) {
        self.answer_keepalive_at(id, self.now_ms());
    }

    fn answer_keepalive_at(&self, id: i64, received: i64) {
        if id == NO_KEEPALIVE
            || self
                .keepalive_id
                .compare_exchange(id, NO_KEEPALIVE, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        // A writer may start the next round as soon as the comparison clears this one.
        // Measure the acknowledged timestamp rather than reading shared state again.
        let rtt = (received - id).clamp(0, 60_000) as u32;
        let old = self.latency_ms.load(Ordering::Relaxed);
        // Same smoothing as vanilla: three parts old, one part new.
        let new = if old == 0 { rtt } else { (old * 3 + rtt) / 4 };
        self.latency_ms.store(new, Ordering::Relaxed);
    }
}

/// The game's handle to a player's connection.
pub struct PlayerConn {
    tx: mpsc::UnboundedSender<Outbound>,
    state: Arc<ConnState>,
    version: ProtocolVersion,
    limit: usize,
    pending_flush: bool,
    overloaded: bool,
}

impl PlayerConn {
    pub fn new(
        tx: mpsc::UnboundedSender<Outbound>,
        state: Arc<ConnState>,
        version: ProtocolVersion,
        limit: usize,
    ) -> Self {
        Self {
            tx,
            state,
            version,
            limit,
            pending_flush: false,
            overloaded: false,
        }
    }

    pub fn version(&self) -> ProtocolVersion {
        self.version
    }

    pub fn state(&self) -> &Arc<ConnState> {
        &self.state
    }

    fn push(&mut self, msg: Outbound) {
        let charge = msg.charge();
        self.state.charge(charge);
        if self.tx.send(msg).is_err() {
            // Writer gone: the reader reports the disconnect.
            self.state.release(charge);
            return;
        }
        self.pending_flush = true;
        if self.state.queued() > self.limit {
            self.overloaded = true;
        }
    }

    /// Encodes and queues a packet. Packets the version cannot represent are skipped (callers
    /// avoid them; this keeps a logic error from killing the connection).
    pub fn send<P: Clientbound>(&mut self, packet: &P) {
        let mut buf = Vec::with_capacity(32);
        match encode_into(packet, self.version, &mut buf) {
            Ok(()) => self.push(Outbound::Packet(buf)),
            Err(e) => tracing::debug!("not sending {} to {}: {e}", P::NAME, self.version),
        }
    }

    /// Queues an already encoded packet (VarInt id + body).
    pub fn send_raw(&mut self, packet: Vec<u8>) {
        self.push(Outbound::Packet(packet));
    }

    /// Queue immutable packet bytes; the writer still applies this connection's own framing.
    pub(crate) fn send_shared_body(&mut self, body: &Arc<[u8]>) {
        self.push(Outbound::SharedPacket(Arc::clone(body)));
    }

    pub(crate) fn send_remove_entity(&mut self, entity_id: i32) {
        if let Some(packet) = InlineRemoveEntity::new(self.version, entity_id) {
            self.push(Outbound::InlineRemoveEntity(packet));
        } else {
            // Same unsupported-version behavior (including diagnostics) as the typed packet.
            self.send(&RemoveEntities { ids: vec![entity_id] });
        }
    }

    /// Queues a frame shared with other connections of this version.
    pub fn send_frame(&mut self, frame: &Arc<[u8]>) {
        self.push(Outbound::Frame(Arc::clone(frame)));
    }

    pub fn send_chunk(&mut self, chunk: &Arc<ChunkFrames>) {
        self.push(Outbound::Chunk(Arc::clone(chunk)));
    }

    /// Ends the tick for this connection (one write for everything queued this tick).
    pub fn flush(&mut self) {
        if self.pending_flush {
            self.pending_flush = false;
            let _ = self.tx.send(Outbound::Flush);
        }
    }

    /// Sends `packet` (already encoded) and closes the connection.
    pub fn disconnect_with(&mut self, packet: Vec<u8>) {
        let charge = packet.len();
        self.state.charge(charge);
        if self.tx.send(Outbound::Disconnect(packet)).is_err() {
            self.state.release(charge);
            self.state.close();
        }
    }

    /// Whether the client stopped reading and too much data is queued.
    pub fn overloaded(&self) -> bool {
        self.overloaded
    }

    pub fn queued(&self) -> usize {
        self.state.queued()
    }

    pub fn latency_ms(&self) -> u32 {
        self.state.latency_ms()
    }

    pub fn is_closed(&self) -> bool {
        self.state.is_closed() || self.tx.is_closed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_protocol::packets::encode;

    #[test]
    fn inline_entity_removal_matches_typed_packet_for_all_varint_boundaries() {
        let boundaries = [
            i32::MIN,
            -16_384,
            -128,
            -1,
            0,
            1,
            127,
            128,
            16_383,
            16_384,
            2_097_151,
            2_097_152,
            268_435_455,
            268_435_456,
            i32::MAX,
        ];
        for version in ProtocolVersion::ALL {
            for entity_id in boundaries {
                let expected = encode(&RemoveEntities { ids: vec![entity_id] }, version).unwrap();
                let inline = InlineRemoveEntity::new(version, entity_id).unwrap();
                assert_eq!(inline.as_bytes(), expected, "{version}, entity {entity_id}");
                assert_eq!(Outbound::InlineRemoveEntity(inline).charge(), expected.len());
            }
        }
    }

    #[test]
    fn inline_entity_removal_uses_the_same_queue_accounting_and_flush_order() {
        for version in ProtocolVersion::ALL {
            let entity_id = 2_097_152;
            let expected = encode(&RemoveEntities { ids: vec![entity_id] }, version).unwrap();
            let (tx, mut rx) = mpsc::unbounded_channel();
            let state = Arc::new(ConnState::new());
            let mut conn = PlayerConn::new(tx, Arc::clone(&state), version, expected.len());
            conn.send_remove_entity(entity_id);
            assert_eq!(conn.queued(), expected.len());
            assert!(!conn.overloaded());
            conn.send_raw(vec![44]);
            assert_eq!(conn.queued(), expected.len() + 1);
            assert!(conn.overloaded());
            conn.flush();
            conn.flush();
            let inline = rx.try_recv().unwrap();
            assert!(matches!(&inline, Outbound::InlineRemoveEntity(p) if p.as_bytes() == expected));
            state.release(inline.charge());
            let raw = rx.try_recv().unwrap();
            assert!(matches!(&raw, Outbound::Packet(p) if p.as_slice() == [44]));
            state.release(raw.charge());
            assert!(matches!(rx.try_recv().unwrap(), Outbound::Flush));
            assert!(rx.try_recv().is_err());
            assert_eq!(conn.queued(), 0);
            drop(rx);
            conn.send_remove_entity(entity_id);
            assert_eq!(conn.queued(), 0);
        }
    }

    #[test]
    fn shared_unframed_fanout_preserves_version_bytes_order_and_queue_limits() {
        let packet = RemoveEntities { ids: vec![91_773] };
        let mut fanout = UnframedFanout::new(packet.clone());
        assert!(fanout.bytes.iter().all(Option::is_none));
        for version in ProtocolVersion::ALL {
            let raw = encode(&packet, version).unwrap();
            let (left_tx, mut left_rx) = mpsc::unbounded_channel();
            let (right_tx, mut right_rx) = mpsc::unbounded_channel();
            let left_state = Arc::new(ConnState::new());
            let right_state = Arc::new(ConnState::new());
            let mut left = PlayerConn::new(left_tx, Arc::clone(&left_state), version, raw.len());
            let mut right = PlayerConn::new(right_tx, Arc::clone(&right_state), version, raw.len());
            left.send_raw(vec![11]);
            fanout.send(&mut left);
            fanout.send(&mut right);
            left.send_raw(vec![12]);
            assert_eq!(left.queued(), raw.len() + 2);
            assert_eq!(right.queued(), raw.len());
            assert!(left.overloaded());
            assert!(!right.overloaded());
            left.flush();
            left.flush();
            right.flush();

            let before = left_rx.try_recv().unwrap();
            assert!(matches!(&before, Outbound::Packet(bytes) if bytes.as_slice() == [11]));
            left_state.release(before.charge());
            let Outbound::SharedPacket(left_body) = left_rx.try_recv().unwrap() else {
                panic!("expected unframed bytes between raw packets");
            };
            let Outbound::SharedPacket(right_body) = right_rx.try_recv().unwrap() else {
                panic!("expected shared unframed bytes");
            };
            assert_eq!(left_body.as_ref(), raw);
            assert!(Arc::ptr_eq(&left_body, &right_body));
            left_state.release(left_body.len());
            right_state.release(right_body.len());
            let after = left_rx.try_recv().unwrap();
            assert!(matches!(&after, Outbound::Packet(bytes) if bytes.as_slice() == [12]));
            left_state.release(after.charge());
            assert!(matches!(left_rx.try_recv().unwrap(), Outbound::Flush));
            assert!(matches!(right_rx.try_recv().unwrap(), Outbound::Flush));
            assert!(left_rx.try_recv().is_err());
            assert!(right_rx.try_recv().is_err());
            assert_eq!(left.queued(), 0);
            assert_eq!(right.queued(), 0);

            drop(right_rx);
            fanout.send(&mut right);
            assert!(right.is_closed());
            assert_eq!(right.queued(), 0, "send failure rolls back the byte charge");
        }
    }

    #[test]
    fn inline_removal_fanout_preserves_order_charge_overload_and_closed_receivers() {
        let versions = ProtocolVersion::ALL;
        let mut receivers = Vec::new();
        let mut clients = Vec::new();
        let mut expected = Vec::new();
        let mut limits = Vec::new();
        for version in versions {
            let (tx, rx) = mpsc::unbounded_channel();
            let state = Arc::new(ConnState::new());
            let limit = encode(&RemoveEntities { ids: vec![127] }, version).unwrap().len();
            limits.push(limit);
            clients.push(PlayerConn::new(tx, Arc::clone(&state), version, limit));
            receivers.push((rx, state));
            expected.push(Vec::new());
        }
        let targets = [(127, 0b111), (128, 0b101), (16_384, 0b110), (24, 0b001)];
        for (entity_id, audience) in targets {
            let mut fanout = InlineRemoveFanout::new(entity_id);
            for (index, client) in clients.iter_mut().enumerate() {
                if audience & (1 << index) != 0 {
                    expected[index]
                        .push(encode(&RemoveEntities { ids: vec![entity_id] }, client.version()).unwrap());
                    fanout.send(client);
                    let charge = expected[index].iter().map(Vec::len).sum::<usize>();
                    assert_eq!(client.queued(), charge);
                    assert_eq!(client.overloaded(), charge > limits[index]);
                }
            }
        }
        for ((client, (mut rx, state)), packets) in clients.iter_mut().zip(receivers).zip(expected) {
            let charge = packets.iter().map(Vec::len).sum::<usize>();
            assert_eq!(client.queued(), charge);
            client.flush();
            for expected in packets {
                let message = rx.try_recv().unwrap();
                assert!(
                    matches!(&message, Outbound::InlineRemoveEntity(packet) if packet.as_bytes() == expected)
                );
                state.release(message.charge());
            }
            assert!(matches!(rx.try_recv().unwrap(), Outbound::Flush));
            assert!(rx.try_recv().is_err());
            assert_eq!(client.queued(), 0);
            let sticky = client.overloaded();
            drop(rx);
            InlineRemoveFanout::new(32).send(client);
            assert_eq!(client.queued(), 0);
            assert_eq!(client.overloaded(), sticky);
        }
    }

    #[test]
    fn keepalive_acknowledgment_samples_the_matching_round_timestamp() {
        let state = ConnState::new();
        // Install two ordinary rounds with virtual timestamps; no sleep or real socket.
        state.keepalive_id.store(1_000, Ordering::Release);
        state.answer_keepalive_at(999, 1_080);
        assert_eq!(state.keepalive_id.load(Ordering::Acquire), 1_000);
        assert_eq!(state.latency_ms(), 0);
        state.answer_keepalive_at(1_000, 1_080);
        assert_eq!(state.latency_ms(), 80);
        assert!(state.keepalive_pending_ms().is_none());

        state.keepalive_id.store(16_000, Ordering::Release);
        state.answer_keepalive_at(1_000, 16_120);
        assert_eq!(state.latency_ms(), 80);
        state.answer_keepalive_at(16_000, 16_120);
        assert_eq!(state.latency_ms(), 90);
        state.answer_keepalive_at(NO_KEEPALIVE, 16_240);
        assert_eq!(state.latency_ms(), 90);
    }

    #[test]
    fn keepalive_rounds() {
        let s = ConnState::new();
        let id = s.begin_keepalive().unwrap();
        assert_eq!(s.begin_keepalive(), None);
        assert!(s.keepalive_pending_ms().is_some());
        s.answer_keepalive(id + 1);
        assert!(s.keepalive_pending_ms().is_some());
        s.answer_keepalive(id);
        assert_eq!(s.keepalive_pending_ms(), None);
        assert!(s.begin_keepalive().is_some());
    }

    #[test]
    fn queue_accounting_and_overload() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let state = Arc::new(ConnState::new());
        let mut conn = PlayerConn::new(tx, Arc::clone(&state), ProtocolVersion::V1_21_4, 100);
        conn.send_raw(vec![0; 60]);
        assert_eq!(conn.queued(), 60);
        assert!(!conn.overloaded());
        conn.send_raw(vec![0; 60]);
        assert!(conn.overloaded());
        conn.flush();
        conn.flush();
        let mut flushes = 0;
        while let Ok(m) = rx.try_recv() {
            state.release(m.charge());
            flushes += usize::from(matches!(m, Outbound::Flush));
        }
        assert_eq!(flushes, 1);
        assert_eq!(state.queued(), 0);
        drop(rx);
        conn.send_raw(vec![0; 10]);
        assert_eq!(state.queued(), 0);
        assert!(conn.is_closed());
    }
}
