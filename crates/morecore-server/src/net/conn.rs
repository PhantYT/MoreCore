//! A connection before the play state: one task reads and writes in turn (handshake, status,
//! login, configuration). Afterwards it is split into reader and writer tasks ([`super::play`]).

use std::net::SocketAddr;
use std::time::Duration;

use morecore_protocol::frame::{FrameDecoder, FrameEncoder, StreamCipher};
use morecore_protocol::packets::{Clientbound, encode_into};
use morecore_protocol::{DecodeError, EncodeError};
use morecore_types::ProtocolVersion;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Why a connection ended before reaching the game.
#[derive(Debug, thiserror::Error)]
pub enum ConnError {
    #[error("connection closed")]
    Closed,
    #[error("timed out")]
    Timeout,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("bad packet: {0}")]
    Decode(#[from] DecodeError),
    #[error("cannot encode packet: {0}")]
    Encode(#[from] EncodeError),
    #[error("{0}")]
    Protocol(String),
}

pub struct Conn {
    pub stream: TcpStream,
    pub addr: SocketAddr,
    pub decoder: FrameDecoder,
    pub encoder: FrameEncoder,
    pub cipher: Option<StreamCipher>,
    out: Vec<u8>,
}

impl Conn {
    pub fn new(stream: TcpStream, addr: SocketAddr, compression_level: i32) -> Self {
        Self {
            stream,
            addr,
            decoder: FrameDecoder::new(),
            encoder: FrameEncoder::new(None, compression_level),
            cipher: None,
            out: Vec::with_capacity(1024),
        }
    }

    /// Next packet (VarInt id + body), waiting at most `timeout`.
    pub async fn read_packet(&mut self, timeout: Duration) -> Result<Vec<u8>, ConnError> {
        tokio::time::timeout(timeout, self.read_packet_inner())
            .await
            .map_err(|_| ConnError::Timeout)?
    }

    async fn read_packet_inner(&mut self) -> Result<Vec<u8>, ConnError> {
        loop {
            if let Some(p) = self.decoder.next_packet()? {
                return Ok(p);
            }
            let n = self.stream.read_buf(self.decoder.read_buf(4096)).await?;
            if n == 0 {
                return Err(ConnError::Closed);
            }
            self.decoder.commit(n);
        }
    }

    /// Queues a packet; [`Conn::flush`] writes everything queued.
    pub fn queue<P: Clientbound>(&mut self, packet: &P, version: ProtocolVersion) -> Result<(), ConnError> {
        let mut buf = Vec::with_capacity(64);
        encode_into(packet, version, &mut buf)?;
        self.queue_raw(&buf);
        Ok(())
    }

    /// Queues an encoded packet (VarInt id + body).
    pub fn queue_raw(&mut self, packet: &[u8]) {
        let start = self.out.len();
        self.encoder.frame(packet, &mut self.out);
        if let Some(c) = &mut self.cipher {
            c.apply(&mut self.out[start..]);
        }
    }

    /// Queues complete frames built with the same compression settings (shared caches).
    pub fn queue_frames(&mut self, frames: &[u8]) {
        let start = self.out.len();
        self.out.extend_from_slice(frames);
        if let Some(c) = &mut self.cipher {
            c.apply(&mut self.out[start..]);
        }
    }

    pub async fn flush(&mut self) -> Result<(), ConnError> {
        if !self.out.is_empty() {
            self.stream.write_all(&self.out).await?;
            self.out.clear();
        }
        Ok(())
    }

    pub async fn send<P: Clientbound>(
        &mut self,
        packet: &P,
        version: ProtocolVersion,
    ) -> Result<(), ConnError> {
        self.queue(packet, version)?;
        self.flush().await
    }

    /// Turns on encryption in both directions (after the key exchange).
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        self.decoder.enable_encryption(secret);
        self.cipher = Some(StreamCipher::encryptor(secret));
    }

    /// Turns on compression in both directions (after Set Compression was queued).
    pub fn enable_compression(&mut self, threshold: usize) {
        self.decoder.enable_compression(threshold);
        self.encoder.set_threshold(Some(threshold));
    }

    /// Splits the connection for the play state; everything queued must have been flushed.
    pub fn into_parts(self) -> (TcpStream, FrameDecoder, FrameEncoder, Option<StreamCipher>) {
        debug_assert!(self.out.is_empty(), "unflushed data");
        (self.stream, self.decoder, self.encoder, self.cipher)
    }

    /// Sends a final packet and closes the socket, ignoring errors (the client may be gone).
    pub async fn close_with<P: Clientbound>(mut self, packet: &P, version: ProtocolVersion) {
        if self.queue(packet, version).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                let _ = self.flush().await;
                let _ = self.stream.shutdown().await;
            })
            .await;
        }
    }
}
