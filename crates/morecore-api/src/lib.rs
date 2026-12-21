//! Unstable value types for the proposed native plugin ABI.
//!
//! This pre-release crate does not expose a plugin entry point, function table,
//! loader, or facilities for reading foreign memory.

#![forbid(unsafe_code)]

use core::mem::{align_of, offset_of, size_of};

/// Proposed header prefix in native byte order, not a wire or file format.
///
/// This type does not establish that an external record is valid or grant
/// permission to read beyond its header. In particular, fields are values,
/// not a validation receipt for a foreign buffer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AbiHeader {
    /// Incompatible revision of the ABI.
    pub abi_major: u32,
    /// Revision of the compatible prefix.
    pub abi_minor: u32,
    /// Declared size of the complete record, including the header, in bytes.
    pub struct_size: u32,
    /// Reserved; producers must set this to zero.
    pub reserved: u32,
}

const _: () = {
    assert!(size_of::<AbiHeader>() == 16);
    assert!(align_of::<AbiHeader>() == 4);
    assert!(offset_of!(AbiHeader, abi_major) == 0);
    assert!(offset_of!(AbiHeader, abi_minor) == 4);
    assert!(offset_of!(AbiHeader, struct_size) == 8);
    assert!(offset_of!(AbiHeader, reserved) == 12);
};
