//! Anvil .mca sector container (Java Edition 1.21.11).
//!
//! A region covers 32×32 chunk columns. The first sector is the location table, the second is
//! the timestamp table. A location packs its 24-bit sector index and 8-bit sector count. The
//! record is a big-endian length (including its 1-byte compression marker), then the payload.
//! See Mojang's `RegionFile` and `RegionFileVersion`. This module does not interpret chunk NBT.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use morecore_types::ChunkPos;

const WIDTH: i32 = 32;
const SLOTS: usize = WIDTH as usize * WIDTH as usize;
const SECTOR: usize = 4096;
const HEADER: usize = SECTOR * 2;
const RECORD_HEADER: usize = 5;
const MAX_OFFSET: u32 = 0xff_ffff;
const MAX_SECTORS: u32 = u8::MAX as u32;
const EXTERNAL: u8 = 0x80;

/// The maximum encoded payload length for an inline record. Larger chunks use .mcc sidecars.
pub const MAX_INLINE_BYTES: usize = MAX_SECTORS as usize * SECTOR - RECORD_HEADER;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegionPos {
    pub x: i32,
    pub z: i32,
}

impl RegionPos {
    pub const fn from_chunk(chunk: ChunkPos) -> Self {
        Self {
            x: chunk.x.div_euclid(WIDTH),
            z: chunk.z.div_euclid(WIDTH),
        }
    }

    pub fn file_name(self) -> String {
        format!("r.{}.{}.mca", self.x, self.z)
    }

    fn slot(self, chunk: ChunkPos) -> io::Result<usize> {
        if Self::from_chunk(chunk) != self {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "chunk belongs to another region",
            ));
        }
        let x = chunk.x.rem_euclid(WIDTH) as usize;
        let z = chunk.z.rem_euclid(WIDTH) as usize;
        Ok(x + z * WIDTH as usize)
    }
}

/// Compression identifiers, not compression implementations. `Custom` carries a vendor
/// compression identifier before the vendor-specific stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Compression {
    Gzip = 1,
    Zlib = 2,
    Uncompressed = 3,
    Lz4 = 4,
    Custom = 127,
}

impl Compression {
    fn from_marker(marker: u8) -> io::Result<Self> {
        match marker & !EXTERNAL {
            1 => Ok(Self::Gzip),
            2 => Ok(Self::Zlib),
            3 => Ok(Self::Uncompressed),
            4 => Ok(Self::Lz4),
            127 => Ok(Self::Custom),
            _ => Err(invalid("unknown Anvil compression marker")),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ChunkPayload {
    /// Still encoded according to `ChunkRecord::compression`.
    Inline(Vec<u8>),
    /// The encoded stream lives next to the region file; opening it is a separate operation.
    External { file_name: String },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ChunkRecord {
    pub compression: Compression,
    /// Unix time in seconds, as represented in the Anvil header.
    pub timestamp: u32,
    pub payload: ChunkPayload,
}

#[derive(Clone, Copy, Debug, Default)]
struct Location {
    sector: u32,
    count: u32,
    timestamp: u32,
}

impl Location {
    fn range(self) -> std::ops::Range<u32> {
        self.sector..self.sector + self.count
    }

    fn offset(self) -> u64 {
        u64::from(self.sector) * SECTOR as u64
    }

    fn packed(self) -> u32 {
        (self.sector << 8) | self.count
    }
}

/// A region file handle for a single owner. Do not write to the same file concurrently from
/// another process or handle. It covers only the .mca container, not neighboring files.
pub struct RegionFile {
    file: File,
    pos: RegionPos,
    slots: Box<[Location; SLOTS]>,
    write_header: Option<Box<[u8; HEADER]>>,
    write_len_floor: u64,
    publication_failed: bool,
}

#[cfg(unix)]
fn require_unshared_file(file: &File) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let metadata = file.metadata()?;
    if metadata.is_file() && metadata.nlink() == 1 {
        Ok(())
    } else {
        Err(invalid("Anvil write requires an unshared regular file"))
    }
}

#[cfg(windows)]
fn require_unshared_file(file: &File) -> io::Result<()> {
    if file.metadata()?.is_file() && winapi_util::file::information(file)?.number_of_links() == 1 {
        Ok(())
    } else {
        Err(invalid("Anvil write requires an unshared regular file"))
    }
}

#[cfg(not(any(unix, windows)))]
fn require_unshared_file(_file: &File) -> io::Result<()> {
    Ok(())
}

enum OpenMode {
    Read,
    Update,
    Create,
}

impl RegionFile {
    /// Read an existing region without modifying it.
    pub fn open(path: impl AsRef<Path>, pos: RegionPos) -> io::Result<Self> {
        Self::from_read_handle(File::open(path)?, pos)
    }

    /// Parse a region from offset zero through a file handle already opened and checked by the caller.
    pub fn from_read_handle(file: File, pos: RegionPos) -> io::Result<Self> {
        Self::load(file, pos, OpenMode::Read)
    }

    /// Open a writable existing region without creating or initializing it.
    /// This lets callers compare the current slots against their expected revision
    /// on the same handle they will use for a later write.
    pub fn open_for_update(path: impl AsRef<Path>, pos: RegionPos) -> io::Result<Self> {
        let path = path.as_ref();
        require_ordinary_region_path(path)?;
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        require_unshared_file(&file)?;
        Self::load(file, pos, OpenMode::Update)
    }

    /// Open a writable region or initialize its empty header. The parent directory must exist.
    /// Existing paths must be ordinary files; on Unix and Windows they cannot have other hard links.
    /// Callers must exclusively control the region directory and keep it stable.
    pub fn open_or_create(path: impl AsRef<Path>, pos: RegionPos) -> io::Result<Self> {
        let path = path.as_ref();
        let mut options = OpenOptions::new();
        options.read(true).write(true);
        let file = match require_ordinary_region_path(path) {
            Ok(()) => options.open(path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // A competing entry must not be opened as an existing file after this check.
                options.create_new(true).open(path)?
            }
            Err(error) => return Err(error),
        };
        require_unshared_file(&file)?;
        Self::load(file, pos, OpenMode::Create)
    }

    /// Exclusively create a new region; never open a pre-existing path even
    /// if it is an empty ordinary file. The caller must own the parent directory.
    pub fn create_new(path: impl AsRef<Path>, pos: RegionPos) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(path)?;
        require_unshared_file(&file)?;
        Self::load(file, pos, OpenMode::Create)
    }

    fn load(mut file: File, pos: RegionPos, mode: OpenMode) -> io::Result<Self> {
        let mut header = [0; HEADER];
        let mut len = file.metadata()?.len();
        if len == 0 {
            if matches!(mode, OpenMode::Create) {
                file.write_all(&header)?;
                file.sync_data()?;
                len = HEADER as u64;
            }
        } else {
            if len < HEADER as u64 {
                return Err(invalid("truncated Anvil header"));
            }
            file.seek(SeekFrom::Start(0))?;
            file.read_exact(&mut header)?;
        }
        let sectors = len.div_ceil(SECTOR as u64);
        let mut slots = Box::new([Location::default(); SLOTS]);
        for (i, location) in slots.iter_mut().enumerate() {
            let at = i * 4;
            let packed = u32::from_be_bytes(header[at..at + 4].try_into().expect("fixed location entry"));
            let timestamp = u32::from_be_bytes(
                header[SECTOR + at..SECTOR + at + 4]
                    .try_into()
                    .expect("fixed timestamp entry"),
            );
            if packed == 0 {
                continue;
            }
            let sector = packed >> 8;
            let count = packed & 0xff;
            if sector < 2 || count == 0 || u64::from(sector + count) > sectors {
                return Err(invalid("Anvil location references invalid sectors"));
            }
            *location = Location {
                sector,
                count,
                timestamp,
            };
        }
        let ranges = used_ranges(slots.as_ref());
        if ranges.windows(2).any(|p| p[0].end > p[1].start) {
            return Err(invalid("overlapping Anvil sector locations"));
        }
        Ok(Self {
            file,
            pos,
            slots,
            write_header: (!matches!(mode, OpenMode::Read)).then(|| Box::new(header)),
            write_len_floor: len,
            publication_failed: false,
        })
    }

    /// Check that a path still names this open region, not a detached or replaced file.
    /// This is a point-in-time comparison, not a concurrent writer lock.
    #[cfg(unix)]
    pub fn require_current_path(&self, path: &Path) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let held = self.file.metadata()?;
        let current = path.symlink_metadata()?;
        if !current.is_file() || held.dev() != current.dev() || held.ino() != current.ino() {
            return Err(invalid("Anvil path no longer names the open region"));
        }
        Ok(())
    }

    /// Find a populated location-table slot at or after `first` (0..1024, X varies fastest).
    /// The table was validated on open; payload contents still require `read_chunk`.
    pub fn next_occupied_slot(&self, first: usize) -> io::Result<Option<usize>> {
        self.check_handle()?;
        Ok(self.slots.get(first..).and_then(|remaining| {
            remaining
                .iter()
                .position(|location| location.count != 0)
                .map(|offset| first + offset)
        }))
    }

    /// Read the encoded bytes, or the .mcc sidecar reference for an external chunk. Validates
    /// the size against both the allocation and the actual file length before allocating memory.
    pub fn read_chunk(&mut self, pos: ChunkPos) -> io::Result<Option<ChunkRecord>> {
        self.read_chunk_with_fence(pos, || Ok(()))
    }

    fn read_chunk_with_fence(
        &mut self,
        pos: ChunkPos,
        after_slot_check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Option<ChunkRecord>> {
        self.check_handle()?;
        let slot = self.pos.slot(pos)?;
        let location = self.slots[slot];
        if location.count == 0 {
            let len = self.file.metadata()?.len();
            if len == 0 && self.write_len_floor == 0 {
                // A zero-byte region opened in read mode is an empty placeholder.
                return Ok(None);
            }
            if len < HEADER as u64 {
                return Err(invalid("truncated Anvil header"));
            }
        }

        // A completed update can move this slot and recycle its old sectors
        // for another chunk. Validate the pointer before interpreting its bytes.
        // This is a point-in-time check, not a concurrent writer lock.
        self.require_current_read_slot(slot, location)?;
        if location.count == 0 {
            return Ok(None);
        }
        after_slot_check()?;

        let (compression, data_len, external) = self.read_record_header(location)?;
        let payload = if external {
            ChunkPayload::External {
                file_name: format!("c.{}.{}.mcc", pos.x, pos.z),
            }
        } else {
            let mut data = vec![0; data_len];
            self.file.read_exact(&mut data)?;
            ChunkPayload::Inline(data)
        };
        // A writer may publish and recycle the old extent during the read.
        // Bracket the payload with slot checks, without claiming a writer lock.
        self.require_current_read_slot(slot, location)?;
        Ok(Some(ChunkRecord {
            compression,
            timestamp: location.timestamp,
            payload,
        }))
    }

    fn require_current_read_slot(&mut self, slot: usize, location: Location) -> io::Result<()> {
        self.file.seek(SeekFrom::Start((slot * 4) as u64))?;
        let mut packed = [0; 4];
        self.file.read_exact(&mut packed)?;
        if u32::from_be_bytes(packed) != location.packed() {
            return Err(invalid(
                "Anvil chunk location changed after opening; reopen before reading",
            ));
        }

        if location.count == 0 {
            return Ok(());
        }

        // The same slot can move back to the same packed extent after two
        // writes. Do not mix the newer payload with the cached older timestamp.
        self.file.seek(SeekFrom::Start((SECTOR + slot * 4) as u64))?;
        let mut timestamp = [0; 4];
        self.file.read_exact(&mut timestamp)?;
        if u32::from_be_bytes(timestamp) != location.timestamp {
            return Err(invalid(
                "Anvil chunk timestamp changed after opening; reopen before reading",
            ));
        }

        Ok(())
    }

    /// Reads the record header and positions the file at the start of the encoded payload.
    fn read_record_header(&mut self, location: Location) -> io::Result<(Compression, usize, bool)> {
        let offset = location.offset();
        let actual = self.file.metadata()?.len().saturating_sub(offset);
        if actual < RECORD_HEADER as u64 {
            return Err(invalid("truncated Anvil chunk record header"));
        }
        self.file.seek(SeekFrom::Start(offset))?;
        let mut header = [0; RECORD_HEADER];
        self.file.read_exact(&mut header)?;
        let length = u32::from_be_bytes(header[..4].try_into().expect("fixed record length"));
        let allocated = u64::from(location.count) * SECTOR as u64;
        if length == 0 || u64::from(length) + 4 > allocated.min(actual) {
            return Err(invalid(
                "Anvil chunk record length exceeds its sector allocation or file",
            ));
        }
        let marker = header[4];
        let compression = Compression::from_marker(marker)?;
        let data_len = length as usize - 1;
        let external = marker & EXTERNAL != 0;
        if external && data_len != 0 {
            return Err(invalid("Anvil external chunk has an unexpected inline payload"));
        }
        Ok((compression, data_len, external))
    }

    /// Save a pre-encoded inline payload without replacing an external sidecar reference.
    /// Allocate a distinct extent and flush it before making
    /// the location visible. After publication the previous extent becomes reusable. The file
    /// is not compacted; interrupted writes can leave free sectors. An I/O error while updating
    /// the header invalidates this handle; reopen to validate the on-disk header before retrying.
    pub fn write_chunk(
        &mut self,
        pos: ChunkPos,
        compression: Compression,
        timestamp: u32,
        encoded: &[u8],
    ) -> io::Result<()> {
        self.write_chunk_with_staging_fence(pos, compression, timestamp, encoded, || Ok(()))
    }

    fn write_chunk_with_staging_fence(
        &mut self,
        pos: ChunkPos,
        compression: Compression,
        timestamp: u32,
        encoded: &[u8],
        after_payload_sync: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.write_chunk_with_fences(
            pos,
            compression,
            timestamp,
            encoded,
            after_payload_sync,
            || Ok(()),
        )
    }

    fn write_chunk_with_fences(
        &mut self,
        pos: ChunkPos,
        compression: Compression,
        timestamp: u32,
        encoded: &[u8],
        after_payload_sync: impl FnOnce() -> io::Result<()>,
        after_header_sync: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        self.check_handle()?;
        if self.write_header.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Anvil region is read-only",
            ));
        }
        // Also check during a long-lived write handle: a hard-linked snapshot
        // made after opening must not follow later in-place Anvil publication.
        require_unshared_file(&self.file)?;
        let slot = self.pos.slot(pos)?;
        if encoded.len() > MAX_INLINE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Anvil payload needs an external .mcc sidecar",
            ));
        }

        // Do not allocate from a table that an earlier, already-completed write
        // changed after this handle opened. This is not a concurrent writer lock.
        self.require_current_write_header()?;
        let current = self.slots[slot];
        if current.count != 0 {
            // Match the read path's structural checks without allocating the old payload.
            // Neither corrupt records nor external sidecars may be silently overwritten.
            if self.read_record_header(current)?.2 {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "cannot replace an Anvil external .mcc record with an inline record",
                ));
            }
        }

        let bytes = encoded.len() + RECORD_HEADER;
        let count = bytes.div_ceil(SECTOR) as u32;
        let sector = allocate(self.slots.as_ref(), count)?;
        let location = Location {
            sector,
            count,
            timestamp,
        };

        self.file.seek(SeekFrom::Start(location.offset()))?;
        self.file.write_all(&((encoded.len() + 1) as u32).to_be_bytes())?;
        self.file.write_all(&[compression as u8])?;
        self.file.write_all(encoded)?;
        let padding = count as usize * SECTOR - bytes;
        self.file.write_all(&[0; SECTOR][..padding])?;
        self.file.sync_data()?;
        after_payload_sync()?;
        // Never point a slot at a staged record that disappeared before
        // publication, or publish using a header that changed during staging.
        self.require_current_write_header()?;
        let staged_end = location.offset() + u64::from(count) * SECTOR as u64;
        if self.file.metadata()?.len() < staged_end {
            return Err(invalid("staged Anvil record was truncated before publication"));
        }

        // An intact extent is not proof that its staged bytes survived. Read
        // back the record on this same handle before publishing the pointer.
        if self.read_record_header(location)? != (compression, encoded.len(), false) {
            return Err(invalid("staged Anvil record header changed before publication"));
        }
        let mut observed = [0; SECTOR];
        for expected in encoded.chunks(observed.len()) {
            self.file.read_exact(&mut observed[..expected.len()])?;
            if observed[..expected.len()] != *expected {
                return Err(invalid("staged Anvil record payload changed before publication"));
            }
        }

        // A backup may have been linked after staging started. Its authoritative
        // slot must still point at the old record, not the staged payload.
        require_unshared_file(&self.file)?;
        self.publication_failed = true;
        self.file.seek(SeekFrom::Start((SECTOR + slot * 4) as u64))?;
        self.file.write_all(&timestamp.to_be_bytes())?;
        self.file.seek(SeekFrom::Start((slot * 4) as u64))?;
        self.file.write_all(&location.packed().to_be_bytes())?;
        self.file.sync_data()?;
        self.slots[slot] = location;
        let header = self.write_header.as_mut().expect("checked writable handle");
        let at = slot * 4;
        header[at..at + 4].copy_from_slice(&location.packed().to_be_bytes());
        header[SECTOR + at..SECTOR + at + 4].copy_from_slice(&timestamp.to_be_bytes());
        self.write_len_floor = self
            .write_len_floor
            .max(location.offset() + u64::from(count) * SECTOR as u64);
        // A successful flush is not proof that the published table still
        // matches this transaction. A mismatch keeps this handle poisoned.
        after_header_sync()?;
        self.require_current_write_header()?;
        self.publication_failed = false;
        Ok(())
    }

    /// Confirm an already visible inline record on the same update handle,
    /// without rewriting its compressed payload, location or timestamp.
    pub fn confirm_current_data(&mut self) -> io::Result<()> {
        self.check_handle()?;
        if self.write_header.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Anvil region is read-only",
            ));
        }
        self.require_current_write_header()?;
        self.file.sync_data()
    }

    fn require_current_write_header(&mut self) -> io::Result<()> {
        let expected = self.write_header.as_ref().expect("checked writable handle");
        let mut observed = [0; HEADER];
        let len = self.file.metadata()?.len();
        if len != 0 {
            self.file.seek(SeekFrom::Start(0))?;
            self.file.read_exact(&mut observed)?;
        }
        if **expected != observed {
            return Err(invalid(
                "Anvil header changed after opening; reopen before writing",
            ));
        }
        // A truncation can leave the entire header intact while removing a
        // neighbor's sectors. Do not silently fill that missing span with zeros.
        if len < self.write_len_floor {
            return Err(invalid("Anvil file shrank after opening; reopen before writing"));
        }
        Ok(())
    }

    fn check_handle(&self) -> io::Result<()> {
        if self.publication_failed {
            Err(io::Error::other(
                "Anvil header publication failed; reopen the region",
            ))
        } else {
            Ok(())
        }
    }
}

fn used_ranges(slots: &[Location; SLOTS]) -> Vec<std::ops::Range<u32>> {
    let mut ranges: Vec<_> = slots
        .iter()
        .filter(|loc| loc.count > 0)
        .map(|loc| loc.range())
        .collect();
    ranges.sort_unstable_by_key(|r| r.start);
    ranges
}

fn allocate(slots: &[Location; SLOTS], count: u32) -> io::Result<u32> {
    let mut candidate = 2;
    for range in used_ranges(slots) {
        if candidate + count <= range.start {
            break;
        }
        candidate = range.end;
    }
    if candidate > MAX_OFFSET {
        return Err(io::Error::other(
            "Anvil region has exhausted representable sector offsets",
        ));
    }
    Ok(candidate)
}

fn require_ordinary_region_path(path: &Path) -> io::Result<()> {
    let metadata = path.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(invalid("writable Anvil path is a reparse point"));
        }
    }
    if !metadata.is_file() {
        return Err(invalid("writable Anvil path is not a regular file"));
    }
    Ok(())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests;
