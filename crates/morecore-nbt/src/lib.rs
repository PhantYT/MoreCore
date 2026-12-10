//! NBT (Named Binary Tag) with Java "modified UTF-8" strings.
//!
//! * [`write_named`] / [`read_named`] — file form (root tag type + name + payload).
//! * [`write_network`] / [`read_network`] — network form: since 1.20.2 the root compound has no name.
//! * `json` feature: conversion from prismarine-nbt typed JSON (used by the data build).

mod mutf8;
mod read;
mod tag;
mod write;

#[cfg(feature = "json")]
mod json;

pub use read::{ReadLimits, read_named, read_named_with_duplicates, read_network, read_network_tag};
pub use tag::{Compound, List, Tag, TagType};
pub use write::{write_compound_payload, write_named, write_network, write_network_tag};

#[cfg(feature = "json")]
pub use json::{JsonError, from_prismarine_json};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NbtError {
    #[error("unexpected end of NBT data")]
    Eof,
    #[error("invalid tag type {0}")]
    InvalidTagType(u8),
    #[error("root tag is not a compound (type {0})")]
    RootNotCompound(u8),
    #[error("NBT nesting is deeper than {0}")]
    TooDeep(usize),
    #[error("NBT is larger than the {0} byte budget")]
    TooLarge(usize),
    #[error("negative length {0}")]
    NegativeLength(i32),
    #[error("invalid modified UTF-8 string")]
    InvalidString,
    #[error("string is longer than 65535 bytes")]
    StringTooLong,
    #[error("list elements have different types")]
    MixedList,
}
