//! Minecraft: Java Edition protocol for 1.16.5 (754), 1.21.4 (769) and 1.21.11 (774).
//!
//! * [`codec`] — wire primitives (VarInt, strings, positions, NBT) with bounds-checked decoding.
//! * [`frame`] — framing, compression and AES-CFB8 encryption.
//! * [`crypto`] — RSA key exchange and the session server hash.
//! * [`packets`] — typed packets; each knows its id and layout for every supported version.

pub mod codec;
pub mod crypto;
pub mod error;
pub mod frame;
pub mod packets;

pub use codec::{MAX_STRING, Reader, Write};
pub use error::{DecodeError, EncodeError};
