//! Wire primitives: a borrowing [`Reader`] for client data and the [`Write`] extension for `Vec<u8>`.

use std::borrow::Cow;

use morecore_nbt::{Compound, ReadLimits, Tag};
use morecore_types::{BlockPos, ProtocolVersion};

use crate::error::{DecodeError, EncodeError};

/// Maximum string length (UTF-16 units) the protocol allows by default.
pub const MAX_STRING: usize = 32767;

/// Cursor over a packet body. All reads are bounds-checked and return [`DecodeError`] on bad input.
#[derive(Clone, Copy, Debug)]
pub struct Reader<'a> {
    buf: &'a [u8],
}

macro_rules! read_num {
    ($($name:ident: $ty:ty),* $(,)?) => {$(
        #[inline]
        pub fn $name(&mut self) -> Result<$ty, DecodeError> {
            const N: usize = std::mem::size_of::<$ty>();
            let bytes = self.bytes(N)?;
            let mut arr = [0u8; N];
            arr.copy_from_slice(bytes);
            Ok(<$ty>::from_be_bytes(arr))
        }
    )*};
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    pub fn remaining(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Fails if unread bytes remain (vanilla rejects oversized packets the same way).
    pub fn finish(&self) -> Result<(), DecodeError> {
        if self.buf.is_empty() {
            Ok(())
        } else {
            Err(DecodeError::TrailingBytes(self.buf.len()))
        }
    }

    /// Takes all remaining bytes.
    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.buf)
    }

    #[inline]
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if self.buf.len() < n {
            return Err(DecodeError::Eof);
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }

    read_num!(u8: u8, i8: i8, u16: u16, i16: i16, i32: i32, u32: u32, i64: i64, u64: u64, f32: f32, f64: f64, u128: u128);

    /// Any non-zero byte is `true`, like vanilla.
    pub fn bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.u8()? != 0)
    }

    pub fn uuid(&mut self) -> Result<u128, DecodeError> {
        self.u128()
    }

    #[inline]
    pub fn varint(&mut self) -> Result<i32, DecodeError> {
        let mut value: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            value |= ((b & 0x7F) as u32) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value as i32);
            }
        }
        Err(DecodeError::VarIntTooLong)
    }

    pub fn varlong(&mut self) -> Result<i64, DecodeError> {
        let mut value: u64 = 0;
        for i in 0..10 {
            let b = self.u8()?;
            value |= ((b & 0x7F) as u64) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(value as i64);
            }
        }
        Err(DecodeError::VarLongTooLong)
    }

    /// A VarInt length/count: non-negative and at most `max`.
    pub fn len_prefix(&mut self, max: usize) -> Result<usize, DecodeError> {
        let len = self.varint()?;
        if len < 0 {
            return Err(DecodeError::NegativeLength(len));
        }
        let len = len as usize;
        if len > max {
            return Err(DecodeError::TooLong { len, max });
        }
        Ok(len)
    }

    /// A VarInt-prefixed UTF-8 string of at most `max_chars` UTF-16 units. Invalid UTF-8 is replaced
    /// with U+FFFD like vanilla.
    pub fn string(&mut self, max_chars: usize) -> Result<Cow<'a, str>, DecodeError> {
        let len = self.len_prefix(max_chars.saturating_mul(3))?;
        let bytes = self.bytes(len)?;
        let s = String::from_utf8_lossy(bytes);
        // Byte length bounds the UTF-16 length; count only when it could exceed the limit.
        if len > max_chars {
            let units: usize = s.chars().map(char::len_utf16).sum();
            if units > max_chars {
                return Err(DecodeError::TooLong {
                    len: units,
                    max: max_chars,
                });
            }
        }
        Ok(s)
    }

    /// A VarInt-prefixed byte array of at most `max` bytes.
    pub fn byte_array(&mut self, max: usize) -> Result<&'a [u8], DecodeError> {
        let len = self.len_prefix(max)?;
        self.bytes(len)
    }

    pub fn position(&mut self) -> Result<BlockPos, DecodeError> {
        Ok(BlockPos::unpack(self.i64()?))
    }

    pub fn option<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T, DecodeError>,
    ) -> Result<Option<T>, DecodeError> {
        if self.bool()? { f(self).map(Some) } else { Ok(None) }
    }

    /// Network NBT (`None` for TAG_End). Root naming depends on the version.
    pub fn nbt(&mut self, version: ProtocolVersion) -> Result<Option<Compound>, DecodeError> {
        let mut input = self.buf;
        let res = morecore_nbt::read_network(
            &mut input,
            version.uses_nameless_network_nbt(),
            ReadLimits::default(),
        );
        self.buf = input;
        Ok(res?)
    }

    /// Any network NBT tag (1.20.3+ text components and similar).
    pub fn nbt_tag(&mut self) -> Result<Option<Tag>, DecodeError> {
        let mut input = self.buf;
        let res = morecore_nbt::read_network_tag(&mut input, ReadLimits::default());
        self.buf = input;
        Ok(res?)
    }
}

/// Number of bytes `v` takes as a VarInt.
pub const fn varint_len(v: i32) -> usize {
    let v = v as u32;
    if v < 1 << 7 {
        1
    } else if v < 1 << 14 {
        2
    } else if v < 1 << 21 {
        3
    } else if v < 1 << 28 {
        4
    } else {
        5
    }
}

/// Encoding helpers for `Vec<u8>`.
pub trait Write {
    fn write_u8(&mut self, v: u8);
    fn write_bytes(&mut self, v: &[u8]);

    fn write_i8(&mut self, v: i8) {
        self.write_u8(v as u8);
    }
    fn write_bool(&mut self, v: bool) {
        self.write_u8(v as u8);
    }
    fn write_u16(&mut self, v: u16) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_i16(&mut self, v: i16) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_i32(&mut self, v: i32) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_i64(&mut self, v: i64) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_u64(&mut self, v: u64) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_f32(&mut self, v: f32) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_f64(&mut self, v: f64) {
        self.write_bytes(&v.to_be_bytes());
    }
    fn write_uuid(&mut self, v: u128) {
        self.write_bytes(&v.to_be_bytes());
    }

    #[inline]
    fn write_varint(&mut self, v: i32) {
        let mut v = v as u32;
        if v < 0x80 {
            self.write_u8(v as u8);
            return;
        }
        let mut buf = [0u8; 5];
        let mut n = 0;
        loop {
            if v < 0x80 {
                buf[n] = v as u8;
                n += 1;
                break;
            }
            buf[n] = (v as u8 & 0x7F) | 0x80;
            v >>= 7;
            n += 1;
        }
        self.write_bytes(&buf[..n]);
    }

    fn write_varlong(&mut self, v: i64) {
        let mut v = v as u64;
        loop {
            if v < 0x80 {
                self.write_u8(v as u8);
                return;
            }
            self.write_u8((v as u8 & 0x7F) | 0x80);
            v >>= 7;
        }
    }

    /// Writes a VarInt-prefixed string. Callers guarantee the protocol limit for the field; use
    /// [`Write::write_string_checked`] for data that may exceed it.
    fn write_string(&mut self, s: &str) {
        self.write_varint(s.len() as i32);
        self.write_bytes(s.as_bytes());
    }

    fn write_string_checked(&mut self, s: &str, max_chars: usize) -> Result<(), EncodeError> {
        if s.len() > max_chars {
            let units: usize = s.chars().map(char::len_utf16).sum();
            if units > max_chars {
                return Err(EncodeError::StringTooLong(units, max_chars));
            }
        }
        self.write_string(s);
        Ok(())
    }

    fn write_byte_array(&mut self, v: &[u8]) {
        self.write_varint(v.len() as i32);
        self.write_bytes(v);
    }

    fn write_position(&mut self, p: BlockPos) {
        self.write_i64(p.pack());
    }

    /// Rotation in degrees as a 1/256 turn byte.
    fn write_angle(&mut self, degrees: f32) {
        self.write_u8(angle_byte(degrees));
    }

    /// VarInt-length-prefixed `long` array bitset.
    fn write_bitset(&mut self, words: &[u64]) {
        self.write_varint(words.len() as i32);
        for w in words {
            self.write_u64(*w);
        }
    }

    /// Network NBT compound with the root naming of `version`.
    fn write_nbt(&mut self, c: &Compound, version: ProtocolVersion) -> Result<(), EncodeError>;
}

impl Write for Vec<u8> {
    #[inline]
    fn write_u8(&mut self, v: u8) {
        self.push(v);
    }

    #[inline]
    fn write_bytes(&mut self, v: &[u8]) {
        self.extend_from_slice(v);
    }

    fn write_nbt(&mut self, c: &Compound, version: ProtocolVersion) -> Result<(), EncodeError> {
        morecore_nbt::write_network(self, c, version.uses_nameless_network_nbt())?;
        Ok(())
    }
}

/// Writes a velocity as `LpVec3` (1.21.9+): one zero byte for (near) zero, else three 15-bit
/// components scaled by a shared integer magnitude in 6 bytes, plus a VarInt for scales above 3.
pub fn write_lp_vec3(out: &mut Vec<u8>, v: [f64; 3]) {
    const MAX_Q: f64 = 32766.0;
    const ABS_MIN: f64 = 3.051944088384301e-5;
    const ABS_MAX: f64 = 1.7179869183e10;
    let s = |x: f64| {
        if x.is_nan() {
            0.0
        } else {
            x.clamp(-ABS_MAX, ABS_MAX)
        }
    };
    let (x, y, z) = (s(v[0]), s(v[1]), s(v[2]));
    let max = x.abs().max(y.abs()).max(z.abs());
    if max < ABS_MIN {
        out.write_u8(0);
        return;
    }
    let scale = max.ceil() as u64;
    let continuation = scale > 3;
    let markers = if continuation { (scale & 3) | 4 } else { scale };
    let pack = |c: f64| ((c / scale as f64 * 0.5 + 0.5) * MAX_Q).round() as u64 & 0x7FFF;
    let packed = markers | (pack(x) << 3) | (pack(y) << 18) | (pack(z) << 33);
    out.write_u8(packed as u8);
    out.write_u8((packed >> 8) as u8);
    out.write_u32((packed >> 16) as u32);
    if continuation {
        out.write_varint((scale >> 2) as i32);
    }
}

/// Velocity in blocks/tick as the legacy `i16 × 3` form (1/8000 block per tick, clamped to ±3.9).
pub fn write_velocity_i16(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        let c = if c.is_nan() { 0.0 } else { c.clamp(-3.9, 3.9) };
        out.write_i16((c * 8000.0) as i16);
    }
}

/// Degrees → protocol angle byte (wraps like vanilla `Mth.floor(deg * 256 / 360)`).
pub fn angle_byte(degrees: f32) -> u8 {
    (degrees * 256.0 / 360.0).floor() as i32 as u8
}

/// Rewrites a VarInt-prefixed length in place is not possible; this helper writes a body into a
/// temporary buffer and appends it with a VarInt length.
pub fn write_prefixed(out: &mut Vec<u8>, f: impl FnOnce(&mut Vec<u8>)) {
    let mut tmp = Vec::new();
    f(&mut tmp);
    out.write_byte_array(&tmp);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_known_values() {
        let cases: &[(i32, &[u8])] = &[
            (0, &[0x00]),
            (1, &[0x01]),
            (127, &[0x7f]),
            (128, &[0x80, 0x01]),
            (255, &[0xff, 0x01]),
            (25565, &[0xdd, 0xc7, 0x01]),
            (2097151, &[0xff, 0xff, 0x7f]),
            (i32::MAX, &[0xff, 0xff, 0xff, 0xff, 0x07]),
            (-1, &[0xff, 0xff, 0xff, 0xff, 0x0f]),
            (i32::MIN, &[0x80, 0x80, 0x80, 0x80, 0x08]),
        ];
        for (v, bytes) in cases {
            let mut out = Vec::new();
            out.write_varint(*v);
            assert_eq!(&out[..], *bytes, "{v}");
            assert_eq!(varint_len(*v), bytes.len());
            assert_eq!(Reader::new(bytes).varint(), Ok(*v));
        }
        assert_eq!(
            Reader::new(&[0xff, 0xff, 0xff, 0xff, 0xff, 0x01]).varint(),
            Err(DecodeError::VarIntTooLong)
        );
        assert_eq!(Reader::new(&[0x80]).varint(), Err(DecodeError::Eof));
    }

    #[test]
    fn varlong_known_values() {
        let cases: &[(i64, &[u8])] = &[
            (0, &[0x00]),
            (2147483647, &[0xff, 0xff, 0xff, 0xff, 0x07]),
            (-1, &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]),
            (
                i64::MIN,
                &[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x01],
            ),
        ];
        for (v, bytes) in cases {
            let mut out = Vec::new();
            out.write_varlong(*v);
            assert_eq!(&out[..], *bytes, "{v}");
            assert_eq!(Reader::new(bytes).varlong(), Ok(*v));
        }
    }

    #[test]
    fn strings_and_limits() {
        let mut out = Vec::new();
        out.write_string("héllo");
        let mut r = Reader::new(&out);
        assert_eq!(r.string(16).unwrap(), "héllo");
        assert!(r.finish().is_ok());
        // Byte length beyond max*3 is rejected before reading.
        let mut out = Vec::new();
        out.write_string(&"a".repeat(17));
        assert!(matches!(
            Reader::new(&out).string(16),
            Err(DecodeError::TooLong { .. })
        ));
        // Negative and truncated lengths.
        assert_eq!(
            Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x0f]).string(16),
            Err(DecodeError::NegativeLength(-1))
        );
        assert_eq!(Reader::new(&[0x05, b'a']).string(16), Err(DecodeError::Eof));
        // Invalid UTF-8 is replaced, not rejected.
        assert_eq!(Reader::new(&[0x02, 0xc3, 0x28]).string(16).unwrap(), "\u{fffd}(");
        assert!(Vec::new().write_string_checked(&"x".repeat(20), 16).is_err());
    }

    #[test]
    fn positions_and_angles() {
        let p = BlockPos::new(-30_000_000 + 1, -64, 29_999_999);
        let mut out = Vec::new();
        out.write_position(p);
        assert_eq!(Reader::new(&out).position(), Ok(p));
        assert_eq!(angle_byte(90.0), 64);
        assert_eq!(angle_byte(-90.0), 192);
        assert_eq!(angle_byte(360.0), 0);
    }

    #[test]
    fn lp_vec3_layout() {
        let mut out = Vec::new();
        write_lp_vec3(&mut out, [0.0, 0.0, 0.0]);
        assert_eq!(out, [0]);
        // scale 1: markers = 1; components (0, 1, -1) → 16383, 32766, 0.
        let mut out = Vec::new();
        write_lp_vec3(&mut out, [0.0, 1.0, -1.0]);
        let packed: u64 = 1 | (16383 << 3) | (32766 << 18);
        let mut expect = vec![packed as u8, (packed >> 8) as u8];
        expect.extend_from_slice(&((packed >> 16) as u32).to_be_bytes());
        assert_eq!(out, expect);
        // scale 10 > 3: continuation flag and VarInt(10 >> 2).
        let mut out = Vec::new();
        write_lp_vec3(&mut out, [10.0, 0.0, 0.0]);
        assert_eq!(out.len(), 7);
        assert_eq!(out[0] & 7, (10 & 3) | 4);
        assert_eq!(out[6], 2);
    }

    #[test]
    fn numbers_round_trip() {
        let mut out = Vec::new();
        out.write_i16(-2);
        out.write_f32(1.5);
        out.write_f64(-0.25);
        out.write_uuid(0x0011_2233_4455_6677_8899_aabb_ccdd_eeffu128);
        out.write_bool(true);
        let mut r = Reader::new(&out);
        assert_eq!(r.i16(), Ok(-2));
        assert_eq!(r.f32(), Ok(1.5));
        assert_eq!(r.f64(), Ok(-0.25));
        assert_eq!(r.uuid(), Ok(0x0011_2233_4455_6677_8899_aabb_ccdd_eeffu128));
        assert_eq!(r.bool(), Ok(true));
        assert_eq!(r.u8(), Err(DecodeError::Eof));
    }
}
