use morecore_nbt::NbtError;

/// Errors while decoding data sent by a client. Never panics: every error leads to a disconnect.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("unexpected end of packet")]
    Eof,
    #[error("VarInt is too long")]
    VarIntTooLong,
    #[error("VarLong is too long")]
    VarLongTooLong,
    #[error("negative length {0}")]
    NegativeLength(i32),
    #[error("length {len} exceeds the limit of {max}")]
    TooLong { len: usize, max: usize },
    #[error("invalid value for {0}")]
    InvalidValue(&'static str),
    #[error("unknown packet id {id:#04x} in state {state}")]
    UnknownPacket { state: &'static str, id: i32 },
    #[error("NBT: {0}")]
    Nbt(#[from] NbtError),
    #[error("{0} trailing bytes after packet")]
    TrailingBytes(usize),
    #[error("badly compressed packet: {0}")]
    BadCompression(&'static str),
    #[error("frame of {0} bytes is larger than the protocol limit")]
    FrameTooLarge(usize),
}

/// Errors while encoding packets (data the server cannot represent on the wire).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum EncodeError {
    #[error("packet {0} does not exist in protocol version {1}")]
    UnsupportedPacket(&'static str, &'static str),
    #[error("string of {0} UTF-16 units exceeds the limit of {1}")]
    StringTooLong(usize, usize),
    #[error("NBT: {0}")]
    Nbt(#[from] NbtError),
    #[error("{0} is not representable in protocol version {1}")]
    Unrepresentable(&'static str, &'static str),
}
