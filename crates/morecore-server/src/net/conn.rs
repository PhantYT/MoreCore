//! A connection before the play state: one task reads and writes in turn (handshake, status,
//! login, configuration). Afterwards it is split into reader and writer tasks ([`super::play`]).

use std::net::SocketAddr;
use std::time::Duration;

use morecore_protocol::frame::{FrameDecoder, FrameEncoder, StreamCipher};
use morecore_protocol::packets::{Clientbound, encode_into};
use morecore_protocol::{DecodeError, EncodeError};
use morecore_types::ProtocolVersion;
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

const PRE_PLAY_WRITE_TIMEOUT: Duration = Duration::from_secs(30);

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

async fn flush_frames(
    stream: &mut (impl AsyncWrite + Unpin),
    out: &mut Vec<u8>,
    failed: &mut bool,
    deadline: Duration,
) -> Result<(), ConnError> {
    if *failed {
        out.clear();
        return Err(ConnError::Closed);
    }
    if out.is_empty() {
        return Ok(());
    }
    // A write can already have delivered a frame prefix when it fails. Mark
    // the stream terminal even if the caller cancels this flush entirely.
    *failed = true;
    let written = tokio::time::timeout(deadline, stream.write_all(out)).await;
    out.clear();
    written.map_err(|_| ConnError::Timeout)??;
    *failed = false;
    Ok(())
}

pub struct Conn {
    pub stream: TcpStream,
    pub addr: SocketAddr,
    pub decoder: FrameDecoder,
    pub encoder: FrameEncoder,
    pub cipher: Option<StreamCipher>,
    out: Vec<u8>,
    write_failed: bool,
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
            write_failed: false,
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
        flush_frames(
            &mut self.stream,
            &mut self.out,
            &mut self.write_failed,
            PRE_PLAY_WRITE_TIMEOUT,
        )
        .await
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
        // The login caller may try to send a rejection after a failed partial
        // write. Sending it here would attach it to the incomplete frame.
        if !self.write_failed && self.queue(packet, version).is_ok() {
            let _ = tokio::time::timeout(Duration::from_secs(2), async {
                let _ = self.flush().await;
                let _ = self.stream.shutdown().await;
            })
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preplay_flush_sends_normal_frames_and_bounds_a_stalled_peer() {
        let (mut writer, mut reader) = tokio::io::duplex(16);
        let mut frames = b"normal status".to_vec();
        let mut received = [0; 13];
        let mut failed = false;
        let (flushed, read) = tokio::join!(
            flush_frames(&mut writer, &mut frames, &mut failed, Duration::from_secs(2)),
            reader.read_exact(&mut received)
        );
        flushed.unwrap();
        read.unwrap();
        assert_eq!(&received, b"normal status");
        assert!(frames.is_empty());
        assert!(!failed);

        let (mut writer, mut reader) = tokio::io::duplex(1);
        let mut frames = b"configuration".to_vec();
        let stalled = flush_frames(&mut writer, &mut frames, &mut failed, Duration::from_millis(20)).await;
        assert!(matches!(stalled, Err(ConnError::Timeout)));
        assert!(frames.is_empty(), "a partial frame is not held for another send");
        let mut prefix = [0; 1];
        tokio::time::timeout(Duration::from_secs(2), reader.read_exact(&mut prefix))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&prefix, b"c");
    }

    #[tokio::test]
    async fn preplay_transport_error_is_terminal_but_healthy_rejection_can_flush() {
        let (mut writer, mut reader) = tokio::io::duplex(16);
        let mut frames = b"disconnect".to_vec();
        let mut failed = false;
        flush_frames(&mut writer, &mut frames, &mut failed, Duration::from_secs(2))
            .await
            .unwrap();
        assert!(!failed);
        let mut received = [0; 10];
        reader.read_exact(&mut received).await.unwrap();
        assert_eq!(&received, b"disconnect");

        drop(reader);
        frames.extend_from_slice(b"status");
        let broken = flush_frames(&mut writer, &mut frames, &mut failed, Duration::from_secs(2)).await;
        assert!(
            matches!(broken, Err(ConnError::Io(error)) if error.kind() == std::io::ErrorKind::BrokenPipe)
        );
        assert!(failed);
        assert!(frames.is_empty());
    }

    #[tokio::test]
    async fn preplay_failed_write_never_appends_a_followup_disconnect() {
        let (mut writer, mut reader) = tokio::io::duplex(1);
        let mut frames = b"configuration".to_vec();
        let mut failed = false;
        let result = flush_frames(&mut writer, &mut frames, &mut failed, Duration::from_millis(20)).await;
        assert!(matches!(result, Err(ConnError::Timeout)));
        assert!(failed);

        // Reading the prefix releases room for another byte, so this check
        // proves rejection even when the transport is writable again.
        let mut prefix = [0; 1];
        reader.read_exact(&mut prefix).await.unwrap();
        assert_eq!(&prefix, b"c");
        frames.extend_from_slice(b"disconnect");
        let later = flush_frames(&mut writer, &mut frames, &mut failed, Duration::from_secs(2)).await;
        assert!(matches!(later, Err(ConnError::Closed)));
        assert!(frames.is_empty());

        drop(writer);
        assert_eq!(reader.read(&mut prefix).await.unwrap(), 0);
    }
}
