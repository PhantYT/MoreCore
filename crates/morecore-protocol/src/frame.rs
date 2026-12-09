//! Packet framing: VarInt length prefix, optional zlib compression and AES-128-CFB8 encryption.
//!
//! Inbound: [`FrameDecoder`] decrypts bytes as they arrive and yields packets (id + body).
//! Outbound: [`FrameEncoder::frame`] produces a complete frame that can be shared between all
//! connections of a protocol version (broadcasts are framed and compressed once);
//! [`StreamCipher::encrypt`] is applied per connection right before writing.

use std::cell::RefCell;

use aes::Aes128;
use bytes::{Buf, BytesMut};
use cfb8::cipher::{BlockDecryptMut, BlockEncryptMut, KeyIvInit, consts::U1, inout::InOutBuf};
use libdeflater::{CompressionLvl, Compressor, Decompressor};

use crate::codec::{Reader, Write, varint_len};
use crate::error::DecodeError;

/// Largest frame (length prefix value) the protocol allows: a 3-byte VarInt.
pub const MAX_FRAME: usize = 2_097_151;
/// Largest decompressed packet a client may send (vanilla limit).
pub const MAX_DECOMPRESSED: usize = 8_388_608;

/// AES-128-CFB8 stream state for one direction of one connection (key = IV = shared secret).
pub struct StreamCipher {
    inner: CipherDir,
}

enum CipherDir {
    Enc(Box<cfb8::Encryptor<Aes128>>),
    Dec(Box<cfb8::Decryptor<Aes128>>),
}

impl StreamCipher {
    pub fn encryptor(secret: &[u8; 16]) -> Self {
        Self {
            inner: CipherDir::Enc(Box::new(cfb8::Encryptor::new(secret.into(), secret.into()))),
        }
    }

    pub fn decryptor(secret: &[u8; 16]) -> Self {
        Self {
            inner: CipherDir::Dec(Box::new(cfb8::Decryptor::new(secret.into(), secret.into()))),
        }
    }

    /// Encrypts or decrypts `data` in place, continuing the stream.
    pub fn apply(&mut self, data: &mut [u8]) {
        let (blocks, tail) = InOutBuf::from(data).into_chunks::<U1>();
        debug_assert!(tail.is_empty());
        match &mut self.inner {
            CipherDir::Enc(c) => c.encrypt_blocks_inout_mut(blocks),
            CipherDir::Dec(c) => c.decrypt_blocks_inout_mut(blocks),
        }
    }
}

thread_local! {
    // libdeflate state is large (a compressor holds hundreds of KiB of match-finder tables) and
    // carries nothing between calls, so each thread keeps one instead of each connection.
    static COMPRESSOR: RefCell<Option<(i32, Compressor)>> = const { RefCell::new(None) };
    static DECOMPRESSOR: RefCell<Option<Decompressor>> = const { RefCell::new(None) };
}

/// Splits the inbound byte stream into packets.
pub struct FrameDecoder {
    buf: BytesMut,
    cipher: Option<StreamCipher>,
    /// Compression threshold once compression is enabled.
    threshold: Option<usize>,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameDecoder {
    pub fn new() -> Self {
        Self {
            buf: BytesMut::with_capacity(4096),
            cipher: None,
            threshold: None,
        }
    }

    /// Enables decryption of all bytes queued after this call.
    pub fn enable_encryption(&mut self, secret: &[u8; 16]) {
        let mut cipher = StreamCipher::decryptor(secret);
        // Bytes already buffered arrived after the key exchange only if the client pipelined them;
        // they are still undecoded, so decrypt them now.
        cipher.apply(&mut self.buf);
        self.cipher = Some(cipher);
    }

    pub fn enable_compression(&mut self, threshold: usize) {
        self.threshold = Some(threshold);
    }

    /// Appends received bytes (decrypting them if encryption is on).
    pub fn feed(&mut self, data: &[u8]) {
        let start = self.buf.len();
        self.buf.extend_from_slice(data);
        if let Some(c) = &mut self.cipher {
            c.apply(&mut self.buf[start..]);
        }
    }

    /// Buffer to read into directly; call [`FrameDecoder::commit`] with the number of bytes read.
    pub fn read_buf(&mut self, min_capacity: usize) -> &mut BytesMut {
        self.buf.reserve(min_capacity);
        &mut self.buf
    }

    /// Decrypts bytes appended through [`FrameDecoder::read_buf`] (`count` from the end).
    pub fn commit(&mut self, count: usize) {
        if let Some(c) = &mut self.cipher {
            let len = self.buf.len();
            c.apply(&mut self.buf[len - count..]);
        }
    }

    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Next complete packet (VarInt id followed by the body), or `None` if more bytes are needed.
    pub fn next_packet(&mut self) -> Result<Option<Vec<u8>>, DecodeError> {
        let mut r = Reader::new(&self.buf);
        let len = match r.varint() {
            Ok(len) => len,
            Err(DecodeError::Eof) => {
                if self.buf.len() >= 3 {
                    // Three continuation bytes: longer than any legal frame length.
                    return Err(DecodeError::FrameTooLarge(usize::MAX));
                }
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        if len < 0 {
            return Err(DecodeError::NegativeLength(len));
        }
        let len = len as usize;
        if len > MAX_FRAME {
            return Err(DecodeError::FrameTooLarge(len));
        }
        let header = varint_len(len as i32);
        if self.buf.len() < header + len {
            return Ok(None);
        }
        self.buf.advance(header);
        let frame = self.buf.split_to(len);
        let Some(threshold) = self.threshold else {
            return Ok(Some(frame.to_vec()));
        };
        let mut r = Reader::new(&frame);
        let data_len = r.varint()?;
        if data_len < 0 {
            return Err(DecodeError::NegativeLength(data_len));
        }
        let data_len = data_len as usize;
        let compressed = r.rest();
        if data_len == 0 {
            return Ok(Some(compressed.to_vec()));
        }
        if data_len < threshold {
            return Err(DecodeError::BadCompression("size below threshold"));
        }
        if data_len > MAX_DECOMPRESSED {
            return Err(DecodeError::BadCompression("size above protocol maximum"));
        }
        let mut packet = vec![0u8; data_len];
        let res = DECOMPRESSOR.with_borrow_mut(|d| {
            d.get_or_insert_with(Decompressor::new)
                .zlib_decompress(compressed, &mut packet)
        });
        match res {
            Ok(n) if n == data_len => Ok(Some(packet)),
            Ok(_) => Err(DecodeError::BadCompression("length mismatch")),
            Err(_) => Err(DecodeError::BadCompression("invalid zlib data")),
        }
    }
}

/// Builds outbound frames. Cheap to copy: compression state is per thread, so frames built on
/// any thread can be shared by every connection of the same version and compression settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameEncoder {
    threshold: Option<usize>,
    level: i32,
}

impl FrameEncoder {
    /// `threshold`: `None` = no compression (before Set Compression or when disabled).
    /// `level`: zlib level 1–12 (libdeflate); 4–6 balances CPU and bandwidth.
    pub const fn new(threshold: Option<usize>, level: i32) -> Self {
        Self { threshold, level }
    }

    pub fn threshold(&self) -> Option<usize> {
        self.threshold
    }

    pub fn set_threshold(&mut self, threshold: Option<usize>) {
        self.threshold = threshold;
    }

    /// Frames `packet` (VarInt id + body) and appends it to `out`.
    pub fn frame(&self, packet: &[u8], out: &mut Vec<u8>) {
        match self.threshold {
            None => {
                out.reserve(packet.len() + 3);
                out.write_varint(packet.len() as i32);
                out.write_bytes(packet);
            }
            Some(t) if packet.len() < t => {
                out.reserve(packet.len() + 4);
                out.write_varint(packet.len() as i32 + 1);
                out.write_u8(0);
                out.write_bytes(packet);
            }
            Some(_) => {
                if !compress_frame(packet, self.level, out) {
                    // Cannot happen with a correct bound; an uncompressed frame is still valid.
                    out.write_varint(packet.len() as i32 + 1);
                    out.write_u8(0);
                    out.write_bytes(packet);
                }
            }
        }
    }

    /// Convenience: frame into a new buffer.
    pub fn frame_to_vec(&self, packet: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(packet.len() + 5);
        self.frame(packet, &mut out);
        out
    }
}

/// Appends a compressed frame, compressing straight into `out` (no temporary buffer): the data
/// goes after room for the longest header, then moves back once the real header length is known.
fn compress_frame(packet: &[u8], level: i32, out: &mut Vec<u8>) -> bool {
    const MAX_HEADER: usize = 3;
    let start = out.len();
    let data_len = packet.len() as i32;
    let data_len_len = varint_len(data_len);
    let body_at = start + MAX_HEADER + data_len_len;
    let written = COMPRESSOR.with_borrow_mut(|slot| {
        if slot.as_ref().is_none_or(|(l, _)| *l != level) {
            let lvl = CompressionLvl::new(level.clamp(1, 12)).unwrap_or_default();
            *slot = Some((level, Compressor::new(lvl)));
        }
        let (_, c) = slot.get_or_insert_with(|| (level, Compressor::new(CompressionLvl::default())));
        out.resize(body_at + c.zlib_compress_bound(packet.len()), 0);
        c.zlib_compress(packet, &mut out[body_at..])
    });
    let Ok(n) = written else {
        out.truncate(start);
        return false;
    };
    let frame_len = (data_len_len + n) as i32;
    let header_len = varint_len(frame_len);
    let mut header = Vec::with_capacity(MAX_HEADER + 5);
    header.write_varint(frame_len);
    header.write_varint(data_len);
    out.copy_within(body_at..body_at + n, start + header.len());
    out[start..start + header.len()].copy_from_slice(&header);
    out.truncate(start + header_len + data_len_len + n);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(len: usize) -> Vec<u8> {
        let mut p = vec![0x2a];
        p.extend((0..len).map(|i| (i % 7) as u8));
        p
    }

    #[test]
    fn uncompressed_round_trip_in_pieces() {
        let enc = FrameEncoder::new(None, 6);
        let mut wire = Vec::new();
        for n in [0, 10, 300, 70_000] {
            enc.frame(&packet(n), &mut wire);
        }
        let mut dec = FrameDecoder::new();
        let mut got = Vec::new();
        for chunk in wire.chunks(7) {
            dec.feed(chunk);
            while let Some(p) = dec.next_packet().unwrap() {
                got.push(p);
            }
        }
        assert_eq!(got, vec![packet(0), packet(10), packet(300), packet(70_000)]);
    }

    #[test]
    fn compressed_round_trip_with_encryption() {
        let secret = [7u8; 16];
        let enc = FrameEncoder::new(Some(256), 6);
        let mut wire = Vec::new();
        for n in [5, 255, 256, 100_000] {
            enc.frame(&packet(n), &mut wire);
        }
        let mut cipher = StreamCipher::encryptor(&secret);
        let (a, b) = wire.split_at_mut(13);
        cipher.apply(a);
        cipher.apply(b);
        let mut dec = FrameDecoder::new();
        dec.enable_compression(256);
        dec.enable_encryption(&secret);
        let mut got = Vec::new();
        for chunk in wire.chunks(1000) {
            dec.feed(chunk);
            while let Some(p) = dec.next_packet().unwrap() {
                got.push(p);
            }
        }
        assert_eq!(got, vec![packet(5), packet(255), packet(256), packet(100_000)]);
    }

    #[test]
    fn compressed_headers_of_every_length() {
        // Incompressible data so frame lengths need 1, 2 and 3 VarInt bytes.
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut noise = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect()
        };
        let packets = [noise(64), noise(300), noise(20_000), noise(1_000_000)];
        let enc = FrameEncoder::new(Some(32), 4);
        let mut wire = vec![0xAB];
        for p in &packets {
            enc.frame(p, &mut wire);
        }
        let mut dec = FrameDecoder::new();
        dec.enable_compression(32);
        dec.feed(&wire[1..]);
        for p in &packets {
            assert_eq!(dec.next_packet().unwrap().as_ref(), Some(p));
        }
        assert_eq!(dec.next_packet().unwrap(), None);
    }

    #[test]
    fn cipher_matches_known_cfb8_vector() {
        // NIST SP 800-38A F.3.7 CFB8-AES128.Encrypt
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f, 0x3c,
        ];
        let iv: [u8; 16] = std::array::from_fn(|i| i as u8);
        let mut data = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93, 0x17, 0x2a,
        ];
        let mut c = StreamCipher {
            inner: CipherDir::Enc(Box::new(cfb8::Encryptor::new(&key.into(), &iv.into()))),
        };
        c.apply(&mut data);
        assert_eq!(
            data,
            [
                0x3b, 0x79, 0x42, 0x4c, 0x9c, 0x0d, 0xd4, 0x36, 0xba, 0xce, 0x9e, 0x0e, 0xd4, 0x58, 0x6a,
                0x4f
            ]
        );
    }

    #[test]
    fn rejects_malicious_frames() {
        let mut dec = FrameDecoder::new();
        dec.feed(&[0xff, 0xff, 0xff, 0x7f]);
        assert!(matches!(dec.next_packet(), Err(DecodeError::FrameTooLarge(_))));
        let mut dec = FrameDecoder::new();
        dec.feed(&[0x80, 0x80, 0x80]);
        assert!(dec.next_packet().is_err());
        // Compressed frame claiming a huge size.
        let mut dec = FrameDecoder::new();
        dec.enable_compression(256);
        let mut frame = Vec::new();
        frame.write_varint(100_000_000);
        frame.extend_from_slice(&[0x78, 0x9c, 0x03, 0x00]);
        let mut wire = Vec::new();
        wire.write_byte_array(&frame);
        dec.feed(&wire);
        assert!(matches!(dec.next_packet(), Err(DecodeError::BadCompression(_))));
        // Compressed frame below the threshold.
        let mut dec = FrameDecoder::new();
        dec.enable_compression(256);
        let mut frame = Vec::new();
        frame.write_varint(10);
        frame.extend_from_slice(&[0x78, 0x9c, 0x03, 0x00]);
        let mut wire = Vec::new();
        wire.write_byte_array(&frame);
        dec.feed(&wire);
        assert!(matches!(dec.next_packet(), Err(DecodeError::BadCompression(_))));
        // Garbage zlib data.
        let mut dec = FrameDecoder::new();
        dec.enable_compression(4);
        let mut frame = Vec::new();
        frame.write_varint(10);
        frame.extend_from_slice(&[1, 2, 3, 4, 5]);
        let mut wire = Vec::new();
        wire.write_byte_array(&frame);
        dec.feed(&wire);
        assert!(matches!(dec.next_packet(), Err(DecodeError::BadCompression(_))));
    }
}
