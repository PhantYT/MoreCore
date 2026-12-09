//! Java "modified UTF-8" (CESU-8 with NUL encoded as `C0 80`), used for NBT strings.

use crate::NbtError;

/// Appends `s` encoded as modified UTF-8 with its u16 length prefix.
pub(crate) fn write_string(out: &mut Vec<u8>, s: &str) -> Result<(), NbtError> {
    // Fast path: ASCII without NUL is byte-identical in UTF-8 and modified UTF-8.
    if s.bytes().all(|b| b != 0 && b < 0x80) {
        let len = u16::try_from(s.len()).map_err(|_| NbtError::StringTooLong)?;
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(s.as_bytes());
        return Ok(());
    }
    let start = out.len();
    out.extend_from_slice(&[0, 0]);
    for unit in s.encode_utf16() {
        match unit {
            0x0001..=0x007F => out.push(unit as u8),
            0x0000 | 0x0080..=0x07FF => {
                out.push(0xC0 | (unit >> 6) as u8);
                out.push(0x80 | (unit & 0x3F) as u8);
            }
            _ => {
                out.push(0xE0 | (unit >> 12) as u8);
                out.push(0x80 | ((unit >> 6) & 0x3F) as u8);
                out.push(0x80 | (unit & 0x3F) as u8);
            }
        }
    }
    let len = u16::try_from(out.len() - start - 2).map_err(|_| NbtError::StringTooLong)?;
    out[start..start + 2].copy_from_slice(&len.to_be_bytes());
    Ok(())
}

/// Decodes modified UTF-8 bytes (without the length prefix).
pub(crate) fn decode(bytes: &[u8]) -> Result<String, NbtError> {
    if bytes.iter().all(|&b| b != 0 && b < 0x80) {
        // Fast path: ASCII is valid UTF-8 as is.
        return String::from_utf8(bytes.to_vec()).map_err(|_| NbtError::InvalidString);
    }
    let mut units = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b & 0x80 == 0 {
            if b == 0 {
                return Err(NbtError::InvalidString);
            }
            units.push(b as u16);
            i += 1;
        } else if b & 0xE0 == 0xC0 {
            let b2 = *bytes.get(i + 1).ok_or(NbtError::InvalidString)?;
            if b2 & 0xC0 != 0x80 {
                return Err(NbtError::InvalidString);
            }
            units.push(((b as u16 & 0x1F) << 6) | (b2 as u16 & 0x3F));
            i += 2;
        } else if b & 0xF0 == 0xE0 {
            let b2 = *bytes.get(i + 1).ok_or(NbtError::InvalidString)?;
            let b3 = *bytes.get(i + 2).ok_or(NbtError::InvalidString)?;
            if b2 & 0xC0 != 0x80 || b3 & 0xC0 != 0x80 {
                return Err(NbtError::InvalidString);
            }
            units.push(((b as u16 & 0x0F) << 12) | ((b2 as u16 & 0x3F) << 6) | (b3 as u16 & 0x3F));
            i += 3;
        } else {
            return Err(NbtError::InvalidString);
        }
    }
    // Unpaired surrogates are replaced rather than rejected (Java strings allow them).
    Ok(char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_utf8_round_trip() {
        for s in ["", "hello", "Привет", "a\0b", "😀 emoji", "§cred"] {
            let mut out = Vec::new();
            write_string(&mut out, s).unwrap();
            let len = u16::from_be_bytes([out[0], out[1]]) as usize;
            assert_eq!(len, out.len() - 2);
            assert_eq!(decode(&out[2..]).unwrap(), s);
        }
        // NUL is encoded as C0 80 and emoji as two 3-byte surrogates.
        let mut out = Vec::new();
        write_string(&mut out, "\0").unwrap();
        assert_eq!(&out[2..], &[0xC0, 0x80]);
        let mut out = Vec::new();
        write_string(&mut out, "😀").unwrap();
        assert_eq!(out.len() - 2, 6);
    }
}
