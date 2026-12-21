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

/// Why an already copied draft header failed its value checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AbiHeaderError {
    HeaderUnavailable,
    ReservedNonZero,
    MajorMismatch,
    DeclaredSizeOutOfBounds,
    RequiredPrefixUnavailable,
}

/// Host-owned requirements for one draft operation, not a plugin declaration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AbiOperationRequirements {
    pub minimum_minor: u32,
    pub required_prefix_bytes: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AbiOperationError {
    Header(AbiHeaderError),
    RequiredMinorUnavailable,
}

impl AbiHeader {
    /// Check a host-held native ABI snapshot. The byte count comes from the
    /// actual Rust slice, never from a second caller-supplied length.
    ///
    /// Reads only the 16-byte header. This is native-endian, not a wire or
    /// file parser, and gives no permission to obtain a foreign slice or act
    /// on the snapshot's payload. No alignment of the byte slice is required.
    pub fn check_snapshot(
        snapshot: &[u8],
        host_major: u32,
        host_minor: u32,
        operation: AbiOperationRequirements,
    ) -> Result<u32, AbiOperationError> {
        let Some((header, _)) = snapshot.split_first_chunk::<16>() else {
            return Err(AbiOperationError::Header(AbiHeaderError::HeaderUnavailable));
        };
        let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = *header;
        Self {
            abi_major: u32::from_ne_bytes([a, b, c, d]),
            abi_minor: u32::from_ne_bytes([e, f, g, h]),
            struct_size: u32::from_ne_bytes([i, j, k, l]),
            reserved: u32::from_ne_bytes([m, n, o, p]),
        }
        .check_operation(snapshot.len() as u64, host_major, host_minor, operation)
    }

    /// Check support for an operation using copied values only. A sufficiently
    /// large record cannot substitute for a mutually supported minor revision.
    pub fn check_operation(
        self,
        available_bytes: u64,
        host_major: u32,
        host_minor: u32,
        operation: AbiOperationRequirements,
    ) -> Result<u32, AbiOperationError> {
        let common_minor = self
            .check_values(
                available_bytes,
                host_major,
                host_minor,
                operation.required_prefix_bytes,
            )
            .map_err(AbiOperationError::Header)?;
        if common_minor < operation.minimum_minor {
            return Err(AbiOperationError::RequiredMinorUnavailable);
        }
        Ok(common_minor)
    }

    /// Check copied values against an independently known byte count and return the common minor.
    ///
    /// The caller supplies the minimum prefix required for its operation, including the header.
    /// This does not read a buffer, validate a pointer or authorize reading any foreign memory.
    pub fn check_values(
        self,
        available_bytes: u64,
        host_major: u32,
        host_minor: u32,
        required_prefix_bytes: u32,
    ) -> Result<u32, AbiHeaderError> {
        const HEADER_BYTES: u32 = size_of::<AbiHeader>() as u32;
        if available_bytes < u64::from(HEADER_BYTES) {
            return Err(AbiHeaderError::HeaderUnavailable);
        }
        if self.reserved != 0 {
            return Err(AbiHeaderError::ReservedNonZero);
        }
        if self.abi_major != host_major {
            return Err(AbiHeaderError::MajorMismatch);
        }
        if self.struct_size < HEADER_BYTES || u64::from(self.struct_size) > available_bytes {
            return Err(AbiHeaderError::DeclaredSizeOutOfBounds);
        }
        if self.struct_size < required_prefix_bytes {
            return Err(AbiHeaderError::RequiredPrefixUnavailable);
        }
        Ok(self.abi_minor.min(host_minor))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_snapshot_checks_actual_length_and_native_layout() {
        let op = AbiOperationRequirements {
            minimum_minor: 2,
            required_prefix_bytes: 20,
        };
        let mut bytes = [0xff; 25];
        let snapshot = &mut bytes[1..];
        for (field, value) in snapshot.chunks_exact_mut(4).zip([1u32, 3, 24, 0]) {
            field.copy_from_slice(&value.to_ne_bytes());
        }
        let check = |snapshot: &[u8]| AbiHeader::check_snapshot(snapshot, 1, 2, op);
        assert_eq!(check(snapshot), Ok(2));
        for len in 0..16 {
            assert_eq!(
                check(&snapshot[..len]),
                Err(AbiOperationError::Header(AbiHeaderError::HeaderUnavailable))
            );
        }
        for len in 16..24 {
            assert_eq!(
                check(&snapshot[..len]),
                Err(AbiOperationError::Header(AbiHeaderError::DeclaredSizeOutOfBounds))
            );
        }
        snapshot[12..16].copy_from_slice(&1u32.to_ne_bytes());
        assert_eq!(
            check(snapshot),
            Err(AbiOperationError::Header(AbiHeaderError::ReservedNonZero))
        );
    }

    #[test]
    fn copied_operation_requires_both_the_common_minor_and_prefix() {
        let header = AbiHeader {
            abi_major: 1,
            abi_minor: 3,
            struct_size: 24,
            reserved: 0,
        };
        let op = AbiOperationRequirements {
            minimum_minor: 2,
            required_prefix_bytes: 20,
        };
        assert_eq!(header.check_operation(24, 1, 2, op), Ok(2));
        assert_eq!(
            header.check_operation(24, 1, 1, op),
            Err(AbiOperationError::RequiredMinorUnavailable)
        );
        assert_eq!(
            AbiHeader {
                abi_minor: 1,
                ..header
            }
            .check_operation(24, 1, 3, op),
            Err(AbiOperationError::RequiredMinorUnavailable)
        );
        assert_eq!(
            AbiHeader {
                struct_size: 19,
                ..header
            }
            .check_operation(24, 1, 3, op),
            Err(AbiOperationError::Header(
                AbiHeaderError::RequiredPrefixUnavailable
            ))
        );
        assert_eq!(
            header.check_operation(23, 1, 3, op),
            Err(AbiOperationError::Header(AbiHeaderError::DeclaredSizeOutOfBounds))
        );
    }

    #[test]
    fn copied_header_checks_bounds_and_negotiates_common_minor() {
        let header = AbiHeader {
            abi_major: 1,
            abi_minor: 3,
            struct_size: 24,
            reserved: 0,
        };
        let check = |h: AbiHeader| h.check_values(24, 1, 2, 20);
        assert_eq!(check(header), Ok(2));
        assert_eq!(
            check(AbiHeader {
                abi_minor: 1,
                ..header
            }),
            Ok(1)
        );
        assert_eq!(
            header.check_values(15, 1, 2, 20),
            Err(AbiHeaderError::HeaderUnavailable)
        );
        assert_eq!(
            header.check_values(23, 1, 2, 20),
            Err(AbiHeaderError::DeclaredSizeOutOfBounds)
        );
        assert_eq!(
            header.check_values(24, 2, 2, 20),
            Err(AbiHeaderError::MajorMismatch)
        );
        assert_eq!(
            check(AbiHeader {
                reserved: 1,
                ..header
            }),
            Err(AbiHeaderError::ReservedNonZero)
        );
        assert_eq!(
            check(AbiHeader {
                struct_size: 15,
                ..header
            }),
            Err(AbiHeaderError::DeclaredSizeOutOfBounds)
        );
        assert_eq!(
            check(AbiHeader {
                struct_size: 19,
                ..header
            }),
            Err(AbiHeaderError::RequiredPrefixUnavailable)
        );
        assert_eq!(
            check(AbiHeader {
                struct_size: 20,
                ..header
            }),
            Ok(2)
        );
        assert_eq!(
            AbiHeader {
                struct_size: 16,
                ..header
            }
            .check_values(16, 1, 2, 16),
            Ok(2)
        );
    }
}
