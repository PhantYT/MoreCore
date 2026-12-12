//! Blocking disk primitives for an explicitly opened world directory (M2).
//!
//! This is an opt-in storage boundary, not the live world's loader. The caller must put this
//! object on an I/O worker and serialize access to one world; another process (including a
//! running vanilla server) must not be writing this world at the same time. Missing records
//! return `None`; corrupt or unsupported records are errors and are never treated as new terrain.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use libdeflater::{CompressionLvl, Compressor, DecompressionError, Decompressor};
use morecore_data::BlockState;
use morecore_protocol::packets::play::ItemStack;
use morecore_types::{BlockPos, ChunkPos, Dimension};
use morecore_world::{
    Chunk,
    anvil::{ChunkPayload, Compression, MAX_INLINE_BYTES, RegionFile, RegionPos},
    chunk_nbt::{ChunkNbt, ChunkNbtError, RetainedChestAdoption},
};
use sha2::{Digest, Sha256};

pub use morecore_world::chunk_nbt::terrain_edit_blocker;

use super::{
    level_data::{LevelData, LevelDataError},
    playerdata::{Error as PlayerDataError, PlayerData},
};

const MAX_COMPRESSED: usize = 8 * 1024 * 1024;
const MAX_INFLATED: usize = 32 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum WorldDiskError {
    #[error("world storage I/O: {0}")]
    Io(#[from] io::Error),
    #[error("level data: {0}")]
    Level(#[from] LevelDataError),
    #[error("player data: {0}")]
    Player(#[from] PlayerDataError),
    #[error("chunk data: {0}")]
    Chunk(#[from] ChunkNbtError),
    #[error("unsupported Anvil compression {0:?}")]
    UnsupportedCompression(Compression),
    #[error("corrupt {0:?} chunk stream")]
    CorruptCompression(Compression),
    #[error("could not compress the chunk")]
    CompressionFailed,
    #[error("compressed chunk exceeds {MAX_COMPRESSED} bytes")]
    CompressedLimit,
    #[error("inflated chunk exceeds its configured byte limit")]
    InflatedLimit,
    #[error("chunk {0:?} needs an external .mcc sidecar; writing external chunks is not supported")]
    ExternalWrite(ChunkPos),
    #[error("chunk {0:?} changed on disk; reload it instead of overwriting")]
    StaleChunk(ChunkPos),
    #[error("no supported retained inline single chest at {0:?}")]
    MissingRetainedChest(BlockPos),
    #[error("post-image is not an exact chest-only update at {0:?}")]
    InvalidRetainedChestImage(BlockPos),
    #[error("chunk belongs to {actual:?}, not the opened dimension {expected:?}")]
    WrongDimension { actual: Dimension, expected: Dimension },
}

/// Retains the NBT document and the revision from which edits were made. Generated chunks have no
/// revision and can only be saved into an empty slot.
#[derive(Clone, Debug)]
pub struct StoredChunk {
    document: ChunkNbt,
    revision: Option<RecordRevision>,
}

/// Proof that the exact durable checkpoint has a validated chest-only successor.
pub struct PreparedChestAdoption {
    pos: BlockPos,
    nbt: RetainedChestAdoption,
    before: RecordRevision,
    after: RecordRevision,
}

impl PreparedChestAdoption {
    pub fn pos(&self) -> BlockPos {
        self.pos
    }
}

impl StoredChunk {
    pub fn new(chunk: Chunk) -> Self {
        Self {
            document: ChunkNbt::from_chunk(chunk),
            revision: None,
        }
    }

    pub fn chunk(&self) -> &Chunk {
        self.document.chunk()
    }

    pub(super) fn has_disk_revision(&self) -> bool {
        self.revision.is_some()
    }

    pub(super) fn retained_plain_chest(&self, pos: BlockPos) -> Option<super::chest_view::ChestSnapshot> {
        self.document.retained_plain_chest(pos)
    }

    pub(super) fn end_gateway_exit(&self, source: BlockPos) -> Option<BlockPos> {
        self.document.end_gateway_exit(source)
    }

    pub(super) fn permits_terrain_edit(&self) -> bool {
        !self.revision.is_some_and(|revision| revision.external) && self.document.permits_terrain_edit()
    }

    pub(super) fn can_edit_block(&self, pos: BlockPos) -> bool {
        !self.revision.is_some_and(|revision| revision.external) && self.document.can_edit_block(pos)
    }

    pub(super) fn blocks_neighbor_edits(&self, pos: BlockPos) -> bool {
        self.document.blocks_neighbor_edits(pos)
    }

    pub(super) fn edit_block(&mut self, pos: BlockPos, state: BlockState) -> Option<BlockState> {
        if self.revision.is_some_and(|revision| revision.external) {
            return None;
        }
        self.document.edit_block(pos, state, true)
    }

    /// Shares current terrain with encoders/savers without a deep copy.
    pub(super) fn apply_light_snapshot(&mut self, chunk: Arc<Chunk>) {
        self.document.apply_light_snapshot(chunk);
    }

    pub fn snapshot(&self) -> Arc<Chunk> {
        self.document.snapshot()
    }

    /// Transfers the disk revision from a successfully saved snapshot of this chunk, without
    /// replacing any live edits made after that snapshot was captured.
    pub fn adopt_saved_revision(&mut self, saved: &Self) {
        assert_eq!(
            self.chunk().pos(),
            saved.chunk().pos(),
            "saved revision is from a different chunk"
        );
        self.revision = Some(
            saved
                .revision
                .expect("save must complete before adopting its revision"),
        );
    }

    /// Reconcile a durably replayed chest-only edit without replacing any live terrain or light.
    ///
    /// The caller provides the fenced before checkpoint and exact reloaded after record from
    /// the same world, under its exclusive lease. This performs bounded, full NBT comparisons
    /// and has no filesystem effects. An unsuccessful adoption changes neither live field.
    pub fn adopt_retained_chest_after(
        &mut self,
        checkpoint: &Self,
        saved: &Self,
        pos: BlockPos,
        expected: &[Option<ItemStack>; 27],
        updated: &[Option<ItemStack>; 27],
    ) -> bool {
        let (Some(live_revision), Some(before_revision), Some(after_revision)) =
            (self.revision, checkpoint.revision, saved.revision)
        else {
            return false;
        };
        let live = self.chunk();
        if live_revision != before_revision
            || after_revision == before_revision
            || live_revision.external
            || after_revision.external
            || expected == updated
            || live.pos() != pos.chunk()
            || [checkpoint.chunk(), saved.chunk()].into_iter().any(|chunk| {
                chunk.pos() != live.pos()
                    || chunk.dimension() != live.dimension()
                    || chunk.min_y() != live.min_y()
                    || chunk.height() != live.height()
            })
        {
            return false;
        }

        // A no-op replacement checks retained support, exact slots and clean terrain without
        // changing any data. In particular, a dirty but coincidentally byte-equal encoding
        // cannot serve as a before or after checkpoint.
        if !checkpoint
            .document
            .clone()
            .replace_retained_plain_chest(pos, expected, expected)
            || !saved
                .document
                .clone()
                .replace_retained_plain_chest(pos, updated, updated)
        {
            return false;
        }
        let mut candidate = self.document.clone();
        let same_bytes = |left: &ChunkNbt, right: &ChunkNbt| matches!((left.encode(), right.encode()), (Ok(a), Ok(b)) if a == b);
        if !candidate.replace_retained_plain_chest(pos, expected, updated)
            || !same_bytes(&self.document, &checkpoint.document)
            || !same_bytes(&candidate, &saved.document)
        {
            return false;
        }

        self.document = candidate;
        self.revision = Some(after_revision);
        true
    }

    /// Only a retained clean inline record can be captured for a live chest fence.
    pub fn retained_checkpoint_available(&self) -> bool {
        self.revision.is_some_and(|revision| !revision.external) && self.document.is_clean_retained_template()
    }

    /// Background preflight against a fresh inline disk load. Require the exact clean
    /// checkpoint and retained target slots; an unrelated NBT change is a mismatch too.
    pub(super) fn matches_retained_chest_checkpoint(
        &self,
        durable: &Self,
        pos: BlockPos,
        expected: &[Option<ItemStack>; 27],
    ) -> bool {
        let checkpoint = self.chunk();
        let other = durable.chunk();
        self.revision
            .is_some_and(|revision| !revision.external && durable.revision == Some(revision))
            && checkpoint.pos() == pos.chunk()
            && other.pos() == checkpoint.pos()
            && other.dimension() == checkpoint.dimension()
            && other.min_y() == checkpoint.min_y()
            && other.height() == checkpoint.height()
            && self
                .document
                .clone()
                .replace_retained_plain_chest(pos, expected, expected)
            && durable
                .document
                .clone()
                .replace_retained_plain_chest(pos, expected, expected)
            && matches!((self.document.encode(), durable.document.encode()), (Ok(a), Ok(b)) if a == b)
    }

    /// Prepare a cheap adoption from the fenced checkpoint and exact reloaded durable record.
    /// Run this on the worker: it encodes and compares both clean after-images.
    pub fn prepare_retained_chest_adoption(
        checkpoint: &Self,
        saved: &Self,
        pos: BlockPos,
        expected: &[Option<ItemStack>; 27],
        updated: &[Option<ItemStack>; 27],
    ) -> Option<PreparedChestAdoption> {
        let (before, after) = (checkpoint.revision?, saved.revision?);
        if before == after || before.external || after.external {
            return None;
        }
        let nbt =
            checkpoint
                .document
                .prepare_retained_chest_adoption(&saved.document, pos, expected, updated)?;
        Some(PreparedChestAdoption {
            pos,
            nbt,
            before,
            after,
        })
    }

    /// Apply in constant time without I/O, encoding, or deep cloning. The caller should
    /// return the borrowed token to the worker for disposal if freeing retained NBT is costly.
    pub fn apply_retained_chest_adoption(&mut self, adoption: &PreparedChestAdoption) -> bool {
        if self.revision != Some(adoption.before)
            || !self.document.apply_retained_chest_adoption(&adoption.nbt)
        {
            return false;
        }
        self.revision = Some(adoption.after);
        true
    }

    pub fn chunk_mut(&mut self) -> &mut Chunk {
        self.document.chunk_mut()
    }

    /// Discards the preservation template and disk revision. Use this only for read-only
    /// consumers; callers that want to save changes must keep the `StoredChunk`.
    pub fn into_chunk(self) -> Chunk {
        self.document.into_chunk()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RecordRevision {
    compression: Compression,
    timestamp: u32,
    payload_digest: [u8; 32],
    external: bool,
}

impl RecordRevision {
    fn new(compression: Compression, timestamp: u32, payload: &[u8], external: bool) -> Self {
        Self {
            compression,
            timestamp,
            payload_digest: Sha256::digest(payload).into(),
            external,
        }
    }
}

/// One vanilla dimension's terrain region directory and the world's shared level/player metadata.
/// Entities, POI, locking and automatic migration are not wired into this boundary.
pub struct WorldDisk {
    root: PathBuf,
    dimension: Dimension,
}

impl WorldDisk {
    /// Creates an empty root directory if needed. Does not read or change existing world files.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WorldDiskError> {
        Self::open_in_dimension(root, Dimension::Overworld)
    }

    pub fn open_in_dimension(root: impl AsRef<Path>, dimension: Dimension) -> Result<Self, WorldDiskError> {
        fs::create_dir_all(root.as_ref())?;
        let world = Self {
            root: root.as_ref().canonicalize()?,
            dimension,
        };
        world.region_dir(false)?;
        Ok(world)
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }

    /// Reject symlinks/non-directories in the dimension tree. Missing paths remain missing on
    /// reads; writes create each fixed component only after validating its parent.
    fn region_dir(&self, create: bool) -> Result<PathBuf, WorldDiskError> {
        let mut path = self.root.clone();
        let dirs: &[&str] = match self.dimension {
            Dimension::Overworld => &["region"],
            Dimension::Nether => &["DIM-1", "region"],
            Dimension::End => &["DIM1", "region"],
        };
        for part in dirs {
            path.push(part);
            require_region_directory(&path, create)?;
        }
        Ok(path)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn load_level(&self) -> Result<Option<LevelData>, WorldDiskError> {
        match LevelData::read(&self.root.join("level.dat")) {
            Ok(level) => Ok(Some(level)),
            Err(LevelDataError::Io(err)) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// Update a retained level document; refuse to overwrite corrupt existing metadata.
    pub fn save_level(&self, level: &LevelData) -> Result<(), WorldDiskError> {
        self.load_level()?;
        level.write_atomic(&self.root.join("level.dat"))?;
        Ok(())
    }

    pub fn load_player(&self, uuid: u128) -> Result<Option<PlayerData>, WorldDiskError> {
        Ok(PlayerData::load(&self.root.join("playerdata"), uuid)?)
    }

    /// Update an existing retained player document, or save a new one if it did not exist.
    pub fn save_player(&self, player: &PlayerData) -> Result<(), WorldDiskError> {
        self.load_player(player.uuid())?;
        player.save(&self.root.join("playerdata"))?;
        Ok(())
    }

    pub fn load_chunk(
        &mut self,
        pos: ChunkPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
    ) -> Result<Option<StoredChunk>, WorldDiskError> {
        let Some((raw, revision)) = self.read_chunk_image(pos, true)? else {
            return Ok(None);
        };
        let document =
            ChunkNbt::decode_in_dimension(&raw, pos, min_y, height, default_biome, self.dimension)?;
        Ok(Some(StoredChunk {
            document,
            revision: Some(revision),
        }))
    }

    fn read_chunk_image(
        &self,
        pos: ChunkPos,
        allow_external: bool,
    ) -> Result<Option<(Vec<u8>, RecordRevision)>, WorldDiskError> {
        let region_dir = self.region_dir(false)?;
        let region_pos = RegionPos::from_chunk(pos);
        let path = region_dir.join(region_pos.file_name());
        if !region_file_exists(&path)? {
            return Ok(None);
        }
        let mut region = RegionFile::open(path, region_pos)?;
        let Some(record) = region.read_chunk(pos)? else {
            return Ok(None);
        };
        let (encoded, external) = match record.payload {
            ChunkPayload::Inline(data) => (data, false),
            ChunkPayload::External { file_name } if allow_external => {
                (read_sidecar(&region_dir.join(file_name))?, true)
            }
            ChunkPayload::External { .. } => return Err(WorldDiskError::ExternalWrite(pos)),
        };
        let revision = RecordRevision::new(record.compression, record.timestamp, &encoded, external);
        let limit = if allow_external {
            MAX_INFLATED
        } else {
            super::chest_journal_record::MAX_CHUNK_NBT_LEN
        };
        let raw = inflate_with_limit(record.compression, encoded, limit)?;
        Ok(Some((raw, revision)))
    }

    fn read_retained_chest_document(
        &self,
        pos: BlockPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
    ) -> Result<(Vec<u8>, StoredChunk, super::chest_view::ChestSnapshot), WorldDiskError> {
        let (raw, revision) = self
            .read_chunk_image(pos.chunk(), false)?
            .ok_or(WorldDiskError::MissingRetainedChest(pos))?;
        let document =
            ChunkNbt::decode_in_dimension(&raw, pos.chunk(), min_y, height, default_biome, self.dimension)?;
        let slots = document
            .retained_plain_chest(pos)
            .ok_or(WorldDiskError::MissingRetainedChest(pos))?;
        Ok((
            raw,
            StoredChunk {
                document,
                revision: Some(revision),
            },
            slots,
        ))
    }

    /// Read the exact, decompressed on-disk bytes for an existing inline full
    /// chunk with one supported retained single chest at `pos`. Do not re-encode
    /// the document: its journal revision is the hash of these original bytes.
    ///
    /// Confirm the observation durably. A failed earlier header sync can leave
    /// the new revision visible only in cache, so seeing it in a read is not
    /// enough for recovery to skip the write and retire the journal.
    pub fn read_retained_chest_image(
        &mut self,
        pos: BlockPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
    ) -> Result<Vec<u8>, WorldDiskError> {
        let (raw, _, _) = self.read_retained_chest_document(pos, min_y, height, default_biome)?;
        let chunk = pos.chunk();
        let region_dir = self.region_dir(false)?;
        let path = region_dir.join(RegionPos::from_chunk(chunk).file_name());
        if !region_file_exists(&path)? {
            return Err(WorldDiskError::StaleChunk(chunk));
        }
        // The caller has exclusive writer ownership of this world. No entry
        // is created or renamed; a file sync confirms its existing publication.
        fs::OpenOptions::new().write(true).open(path)?.sync_all()?;
        Ok(raw)
    }

    /// Replace the raw image only through a proven canonical update of the one
    /// retained chest. Hash the current on-disk raw bytes, decode the proposed
    /// image, reconstruct the allowed edit on the current document and compare all
    /// bytes before using the existing compressed revision and COW write guard.
    ///
    /// The existing region file is updated in place: the Anvil writer syncs both
    /// the new sectors and the header, without a directory rename/create. Propagate
    /// any failure (including sync) so recovery can re-read the on-disk revision.
    pub fn replace_retained_chest_image(
        &mut self,
        pos: BlockPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
        expected_digest: [u8; 32],
        image: &[u8],
    ) -> Result<(), WorldDiskError> {
        if image.is_empty() || image.len() > super::chest_journal_record::MAX_CHUNK_NBT_LEN {
            return Err(WorldDiskError::InvalidRetainedChestImage(pos));
        }
        let (raw, mut current, expected_slots) =
            self.read_retained_chest_document(pos, min_y, height, default_biome)?;
        if <[u8; 32]>::from(Sha256::digest(&raw)) != expected_digest {
            return Err(WorldDiskError::StaleChunk(pos.chunk()));
        }
        // The general NBT decoder normalizes some noncanonical strings. Such an
        // image may be inspected but must not be rewritten by a chest transaction.
        if current.document.encode()? != raw {
            return Err(WorldDiskError::InvalidRetainedChestImage(pos));
        }
        drop(raw);
        let proposed =
            ChunkNbt::decode_in_dimension(image, pos.chunk(), min_y, height, default_biome, self.dimension)?;
        let updated_slots = proposed
            .retained_plain_chest(pos)
            .ok_or(WorldDiskError::InvalidRetainedChestImage(pos))?;
        if expected_slots == updated_slots
            || !current
                .document
                .replace_retained_plain_chest(pos, &expected_slots, &updated_slots)
            || current.document.encode()? != image
        {
            return Err(WorldDiskError::InvalidRetainedChestImage(pos));
        }
        self.save_chunk(&mut current)
    }

    pub fn save_chunk(&mut self, stored: &mut StoredChunk) -> Result<(), WorldDiskError> {
        let actual = stored.chunk().dimension();
        if actual != self.dimension {
            return Err(WorldDiskError::WrongDimension {
                actual,
                expected: self.dimension,
            });
        }
        let pos = stored.chunk().pos();
        let region_pos = RegionPos::from_chunk(pos);
        let region_dir = self.region_dir(false)?;
        let path = region_dir.join(region_pos.file_name());
        // Encode first, so an invalid new chunk cannot leave an empty .mca behind.
        if stored.revision.is_some_and(|revision| revision.external) {
            return Err(WorldDiskError::ExternalWrite(pos));
        }
        let encoded = deflate(pos, &stored.document.encode()?)?;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| u32::try_from(time.as_secs()).unwrap_or(u32::MAX));
        let existing_region = region_file_exists(&path)?;
        if !existing_region && stored.revision.is_some() {
            return Err(WorldDiskError::StaleChunk(pos));
        }
        self.region_dir(true)?;
        let mut region = RegionFile::open_or_create(&path, region_pos)?;
        let on_disk = match region.read_chunk(pos)? {
            Some(record) => match record.payload {
                ChunkPayload::Inline(data) => Some(RecordRevision::new(
                    record.compression,
                    record.timestamp,
                    &data,
                    false,
                )),
                ChunkPayload::External { .. } => return Err(WorldDiskError::ExternalWrite(pos)),
            },
            None => None,
        };
        if stored.revision != on_disk {
            return Err(WorldDiskError::StaleChunk(pos));
        }
        region.write_chunk(pos, Compression::Zlib, timestamp, &encoded)?;
        stored.revision = Some(RecordRevision::new(Compression::Zlib, timestamp, &encoded, false));
        // sync_data on the region does not persist its new directory entry. Flush the
        // directory chain bottom-up, including the world's root for a new DIM folder.
        // On failure the Anvil publication has already happened, so report uncertainty
        // without dropping the new revision or retrying as if the old record remained.
        #[cfg(unix)]
        if !existing_region {
            for dir in new_region_parent_dirs(&path, &self.root) {
                if let Err(error) = File::open(dir).and_then(|directory| directory.sync_all()) {
                    tracing::warn!(path = %dir.display(), %error, "new Anvil region directory could not be flushed");
                }
            }
        }
        Ok(())
    }
}

#[cfg(unix)]
fn new_region_parent_dirs<'a>(path: &'a Path, root: &'a Path) -> impl Iterator<Item = &'a Path> {
    path.ancestors()
        .skip(1)
        .take_while(move |dir| dir.starts_with(root))
}

fn require_region_directory(path: &Path, create: bool) -> Result<(), WorldDiskError> {
    match path.symlink_metadata() {
        Err(err) if err.kind() == io::ErrorKind::NotFound && create => match fs::create_dir(path) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => return validate_region_directory(result?),
    }
    validate_region_directory(path.symlink_metadata()?)
}

fn validate_region_directory(metadata: fs::Metadata) -> Result<(), WorldDiskError> {
    if metadata.is_dir() {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, "region path is not a real directory").into())
    }
}

fn region_file_exists(path: &Path) -> Result<bool, WorldDiskError> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() >= 8192 => Ok(true),
        Ok(_) => {
            Err(io::Error::new(io::ErrorKind::InvalidData, "invalid Anvil file or missing header").into())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn read_sidecar(path: &Path) -> Result<Vec<u8>, WorldDiskError> {
    if !path.symlink_metadata()?.file_type().is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Anvil sidecar is not a regular file").into());
    }
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_COMPRESSED as u64 {
        return Err(WorldDiskError::CompressedLimit);
    }
    let mut bytes = Vec::new();
    file.take(MAX_COMPRESSED as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_COMPRESSED {
        return Err(WorldDiskError::CompressedLimit);
    }
    Ok(bytes)
}

pub(super) fn inflate(format: Compression, encoded: Vec<u8>) -> Result<Vec<u8>, WorldDiskError> {
    inflate_with_limit(format, encoded, MAX_INFLATED)
}

fn inflate_with_limit(
    format: Compression,
    encoded: Vec<u8>,
    limit: usize,
) -> Result<Vec<u8>, WorldDiskError> {
    if encoded.len() > MAX_COMPRESSED {
        return Err(WorldDiskError::CompressedLimit);
    }
    let decode = match format {
        Compression::Zlib => Decompressor::zlib_decompress,
        Compression::Gzip => Decompressor::gzip_decompress,
        Compression::Uncompressed => {
            return if encoded.len() <= limit {
                Ok(encoded)
            } else {
                Err(WorldDiskError::InflatedLimit)
            };
        }
        other => return Err(WorldDiskError::UnsupportedCompression(other)),
    };
    let mut decompressor = Decompressor::new();
    let mut bytes = vec![0; (encoded.len() * 2).clamp(4096, limit)];
    loop {
        match decode(&mut decompressor, &encoded, &mut bytes) {
            Ok(size) => {
                bytes.truncate(size);
                return Ok(bytes);
            }
            Err(DecompressionError::BadData) => return Err(WorldDiskError::CorruptCompression(format)),
            Err(DecompressionError::InsufficientSpace) if bytes.len() < limit => {
                bytes.resize((bytes.len() * 2).min(limit), 0);
            }
            Err(DecompressionError::InsufficientSpace) => return Err(WorldDiskError::InflatedLimit),
        }
    }
}

pub(super) fn deflate(pos: ChunkPos, raw: &[u8]) -> Result<Vec<u8>, WorldDiskError> {
    if raw.len() > MAX_INFLATED {
        return Err(WorldDiskError::InflatedLimit);
    }
    let mut compressor = Compressor::new(CompressionLvl::default());
    let bound = compressor.zlib_compress_bound(raw.len());
    let mut bytes = vec![0; bound.min(MAX_INLINE_BYTES)];
    let size = compressor.zlib_compress(raw, &mut bytes).map_err(|_| {
        if bound > MAX_INLINE_BYTES {
            WorldDiskError::ExternalWrite(pos)
        } else {
            WorldDiskError::CompressionFailed
        }
    })?;
    bytes.truncate(size);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use std::io::{Seek, SeekFrom, Write};

    use morecore_data::{BlockState, biome_by_name};
    use morecore_nbt::Compound;
    use morecore_types::GameMode;

    use super::*;
    use crate::game::level_data::DATA_VERSION_1_21_11;

    const MIN_Y: i32 = -64;
    const HEIGHT: u32 = 384;
    const POS: ChunkPos = ChunkPos { x: -33, z: 7 };

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("morecore-worlddisk-{:016x}", rand::random::<u64>()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn open(&self) -> WorldDisk {
            WorldDisk::open(&self.0).unwrap()
        }

        fn region(&self, pos: ChunkPos) -> (RegionPos, PathBuf) {
            let dir = self.0.join("region");
            fs::create_dir_all(&dir).unwrap();
            let region = RegionPos::from_chunk(pos);
            (region, dir.join(region.file_name()))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn biome() -> u16 {
        biome_by_name("plains").unwrap()
    }

    fn stone() -> BlockState {
        BlockState::default_of("stone").unwrap()
    }

    fn fresh() -> StoredChunk {
        StoredChunk::new(Chunk::new(POS, MIN_Y, HEIGHT, biome()))
    }

    fn load(disk: &mut WorldDisk) -> Result<Option<StoredChunk>, WorldDiskError> {
        disk.load_chunk(POS, MIN_Y, HEIGHT, biome())
    }

    #[cfg(unix)]
    #[test]
    fn hard_linked_region_is_readable_but_refuses_edits_to_either_name() {
        let f = Fixture::new();
        let other = Fixture::new();
        let mut disk = f.open();
        disk.save_chunk(&mut fresh()).unwrap();
        let (_, path) = f.region(POS);
        let copy = other.0.join("saved-copy.mca");
        let before = fs::read(&path).unwrap();
        fs::hard_link(&path, &copy).unwrap();

        let mut update = load(&mut disk).unwrap().unwrap();
        let at = BlockPos {
            x: POS.x * 16,
            y: 0,
            z: POS.z * 16,
        };
        update.edit_block(at, stone()).unwrap();
        assert!(matches!(
            disk.save_chunk(&mut update),
            Err(WorldDiskError::Io(error)) if error.kind() == io::ErrorKind::InvalidData
        ));
        assert_eq!(fs::read(&copy).unwrap(), before);
        assert_eq!(fs::read(&path).unwrap(), before);

        // A separate copy is writable again and the same retained revision can commit.
        fs::remove_file(&copy).unwrap();
        fs::write(&copy, &before).unwrap();
        disk.save_chunk(&mut update).unwrap();
        assert_ne!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read(&copy).unwrap(), before);
        assert_eq!(
            load(&mut disk)
                .unwrap()
                .unwrap()
                .chunk()
                .block(at.x & 15, at.y, at.z & 15),
            stone()
        );
    }

    #[test]
    fn dimension_paths_keep_same_coordinates_isolated_and_decode_their_sky() {
        let f = Fixture::new();
        let mut overworld = f.open();
        let mut nether = WorldDisk::open_in_dimension(&f.0, Dimension::Nether).unwrap();
        let mut end = WorldDisk::open_in_dimension(&f.0, Dimension::End).unwrap();
        assert!(
            nether
                .load_chunk(
                    POS,
                    Dimension::Nether.min_y(),
                    Dimension::Nether.height(),
                    biome()
                )
                .unwrap()
                .is_none()
        );
        assert!(!f.0.join("DIM-1").exists());
        assert!(matches!(
            nether.save_chunk(&mut fresh()),
            Err(WorldDiskError::WrongDimension {
                actual: Dimension::Overworld,
                expected: Dimension::Nether
            })
        ));
        assert!(!f.0.join("DIM-1").exists());
        let positions = [0, 1, 2];
        for (disk, x) in [&mut overworld, &mut nether, &mut end].into_iter().zip(positions) {
            let dimension = disk.dimension();
            let min = dimension.min_y();
            let height = dimension.height();
            let mut chunk = Chunk::new_in_dimension(POS, min, height, biome(), dimension);
            chunk.set_block(x, 0, 0, stone());
            disk.save_chunk(&mut StoredChunk::new(chunk)).unwrap();
            let loaded = disk.load_chunk(POS, min, height, biome()).unwrap().unwrap();
            assert_eq!(loaded.chunk().dimension(), dimension);
            assert_eq!(
                loaded.chunk().sky_light_at(7, 42, 7),
                if dimension.has_skylight() { 15 } else { 0 }
            );
            for other in positions {
                assert_eq!(
                    loaded.chunk().block(other, 0, 0),
                    if x == other { stone() } else { BlockState::AIR }
                );
            }
        }
        let name = RegionPos::from_chunk(POS).file_name();
        for path in ["region", "DIM-1/region", "DIM1/region"] {
            assert!(f.0.join(path).join(&name).is_file());
        }
    }

    #[test]
    fn exact_end_gateway_metadata_survives_anvil_disk_roundtrip() {
        use morecore_nbt::{List, ReadLimits, Tag, read_named, write_named};

        let fixture = Fixture::new();
        let dim = Dimension::End;
        let mut disk = WorldDisk::open_in_dimension(&fixture.0, dim).unwrap();
        let mut initial = Chunk::new_in_dimension(POS, dim.min_y(), dim.height(), biome(), dim);
        initial.set_block(1, 64, 2, BlockState::parse("end_gateway").unwrap());
        let source = BlockPos::new(POS.x * 16 + 1, 64, POS.z * 16 + 2);
        let target = BlockPos::new(1234, 75, -750);
        let bytes = ChunkNbt::from_chunk(initial).encode().unwrap();
        let (name, mut root) = read_named(&mut bytes.as_slice(), ReadLimits::default()).unwrap();
        root.insert(
            "block_entities",
            List::Compound(vec![
                Compound::new()
                    .with("id", "minecraft:end_gateway")
                    .with("x", source.x)
                    .with("y", source.y)
                    .with("z", source.z)
                    .with("ExactTeleport", 1_i8)
                    .with("exit_portal", Tag::IntArray(vec![target.x, target.y, target.z]))
                    .with("Age", 420_i64),
            ]),
        );
        let mut original = Vec::new();
        write_named(&mut original, &name, &root).unwrap();
        let document =
            ChunkNbt::decode_in_dimension(&original, POS, dim.min_y(), dim.height(), biome(), dim).unwrap();
        let mut stored = StoredChunk {
            document,
            revision: None,
        };
        disk.save_chunk(&mut stored).unwrap();
        drop(disk);
        let loaded = WorldDisk::open_in_dimension(&fixture.0, dim)
            .unwrap()
            .load_chunk(POS, dim.min_y(), dim.height(), biome())
            .unwrap()
            .unwrap();
        assert_eq!(loaded.end_gateway_exit(source), Some(target));
        assert_eq!(loaded.document.encode().unwrap(), original);

        // Imported block-entity metadata remains accessible while any mixed write must fail
        // before touching the first writable block or preparing an Anvil save.
        use crate::game::{
            Shared,
            region::Region,
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        assert!(!loaded.permits_terrain_edit());
        let next = ChunkPos::new(POS.x + 1, POS.z);
        let mut regions = Regionizer::<Region>::new(false);
        let owner = regions.create();
        let region = regions.get_mut(owner).unwrap();
        for p in [POS, next] {
            region.sections.add_ref(SectionPos::of(p));
        }
        let world = WorldInfo::flat(dim, Default::default());
        assert!(region.chunks.load(next, 0, &world));
        assert!(region.chunks.insert_stored(loaded, 0));
        regions.resolve(0);
        let owner = regions.owner_of(SectionPos::of(POS)).unwrap();
        let region = regions.get_mut(owner).unwrap();
        let writable = BlockPos::new(next.x * 16, 75, next.z * 16);
        assert!(region.chunks.is_writable(next));
        assert!(!region.chunks.is_writable(POS));
        assert!(region.chunks.frames(POS).is_some());
        assert_eq!(region.chunks.set_block(source, BlockState::AIR), None);
        fs::write(fixture.0.join("eula.txt"), "eula=true\n").unwrap();
        fs::write(
            fixture.0.join("morecore.toml"),
            "[world]\ndimension='end'\npersistent=true\n",
        )
        .unwrap();
        let config = crate::config::ServerConfig::load(&fixture.0).unwrap();
        let ctx = Shared {
            config: &config,
            world: &world,
            tick: 0,
            encoder: crate::net::play_encoder(&config),
            has_ops: false,
            ground_drop_id: None,
        };
        assert!(!region.change_blocks(&ctx, &[(writable, stone()), (source, BlockState::AIR)], None));
        assert_eq!(region.chunks.block(writable), Some(BlockState::AIR));
        assert_eq!(region.chunks.block(source), BlockState::parse("end_gateway"));
        assert!(region.chunks.prepare_saves(8).is_empty());
        assert!(region.change_blocks(&ctx, &[(writable, stone())], None));
        assert_eq!(region.chunks.prepare_saves(8).len(), 1);
    }

    #[test]
    fn scoped_block_ticks_protect_neighboring_chunks_and_keep_atomic_batches_clean() {
        use crate::game::{
            Shared,
            region::Region,
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_nbt::{List, ReadLimits, read_named, write_named};

        let fixture = Fixture::new();
        let mut disk = fixture.open();
        let mut initial = fresh();
        let leaves = BlockState::parse("oak_leaves").unwrap();
        initial.chunk_mut().set_block(15, 75, 4, leaves);
        let source = BlockPos::new(POS.x * 16 + 15, 75, POS.z * 16 + 4);
        let neighbor = source.relative(morecore_types::Direction::East);
        let safe = BlockPos::new(source.x - 3, source.y, source.z);
        let bytes = initial.document.encode().unwrap();
        let (name, mut root) = read_named(&mut bytes.as_slice(), ReadLimits::default()).unwrap();
        let ticks = List::Compound(vec![
            Compound::new()
                .with("i", "minecraft:oak_leaves")
                .with("x", source.x)
                .with("y", source.y)
                .with("z", source.z)
                .with("t", 4_i32)
                .with("p", 0_i32),
        ]);
        root.insert("block_ticks", ticks);
        let mut raw = Vec::new();
        write_named(&mut raw, &name, &root).unwrap();
        let mut stored = StoredChunk {
            document: ChunkNbt::decode(&raw, POS, MIN_Y, HEIGHT, biome()).unwrap(),
            revision: None,
        };
        disk.save_chunk(&mut stored).unwrap();
        let loaded = load(&mut disk).unwrap().unwrap();
        assert!(!loaded.permits_terrain_edit());
        assert!(loaded.can_edit_block(safe));
        assert!(!loaded.can_edit_block(source));
        assert!(loaded.blocks_neighbor_edits(neighbor));

        let mut regions = Regionizer::<Region>::new(false);
        let owner = regions.create();
        let region = regions.get_mut(owner).unwrap();
        for p in [POS, neighbor.chunk()] {
            region.sections.add_ref(SectionPos::of(p));
        }
        let world = WorldInfo::flat_overworld(Default::default());
        assert!(region.chunks.load(neighbor.chunk(), 0, &world));
        assert!(region.chunks.insert_stored(loaded, 0));
        regions.resolve(0);
        let owner = regions.owner_of(SectionPos::of(POS)).unwrap();
        let region = regions.get_mut(owner).unwrap();
        assert_eq!(region.chunks.set_block(source, BlockState::AIR), None);
        assert_eq!(region.chunks.set_block(neighbor, stone()), None);
        assert!(region.chunks.can_edit_block(safe, true));
        assert!(!region.chunks.can_edit_block(neighbor, true));
        let unknown_edge = BlockPos::new(source.x - 15, source.y, source.z);
        let west = ChunkPos::new(POS.x - 1, POS.z);
        assert!(region.chunks.can_edit_block(unknown_edge, false));
        assert!(!region.chunks.can_edit_block(unknown_edge, true));
        assert!(region.chunks.insert_placeholder(west, 0, &world));
        assert!(region.chunks.can_edit_block(unknown_edge, true));
        fs::write(fixture.0.join("eula.txt"), "eula=true\n").unwrap();
        fs::write(fixture.0.join("morecore.toml"), "[world]\npersistent=true\n").unwrap();
        let config = crate::config::ServerConfig::load(&fixture.0).unwrap();
        let ctx = Shared {
            config: &config,
            world: &world,
            tick: 0,
            encoder: crate::net::play_encoder(&config),
            has_ops: false,
            ground_drop_id: None,
        };
        assert!(!region.change_blocks(&ctx, &[(safe, stone()), (neighbor, stone())], None));
        assert_eq!(region.chunks.block(safe), Some(BlockState::AIR));
        assert!(region.chunks.prepare_saves(8).is_empty());
        assert!(region.change_blocks(&ctx, &[(safe, stone())], None));
        let mut save = region.chunks.prepare_saves(8).pop().unwrap();
        disk.save_chunk(&mut save.stored).unwrap();
        let reread = load(&mut disk).unwrap().unwrap();
        assert_eq!(reread.chunk().block(safe.x & 15, safe.y, safe.z & 15), stone());
        let serialized = reread.document.encode().unwrap();
        let (_, new_root) = read_named(&mut serialized.as_slice(), ReadLimits::default()).unwrap();
        assert_eq!(new_root.get("block_ticks"), root.get("block_ticks"));
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_dimension_and_region_directories() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let other = Fixture::new();
        let mut disk = WorldDisk::open_in_dimension(&f.0, Dimension::Nether).unwrap();
        let dir = f.0.join("DIM-1");
        symlink(&other.0, &dir).unwrap();
        assert!(matches!(
            disk.load_chunk(POS, 0, 256, biome()),
            Err(WorldDiskError::Io(err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        assert!(WorldDisk::open_in_dimension(&f.0, Dimension::Nether).is_err());
        fs::remove_file(&dir).unwrap();
        fs::create_dir(&dir).unwrap();
        symlink(&other.0, dir.join("region")).unwrap();
        let nether = Chunk::new_in_dimension(POS, 0, 256, biome(), Dimension::Nether);
        assert!(matches!(
            disk.save_chunk(&mut StoredChunk::new(nether)),
            Err(WorldDiskError::Io(err)) if err.kind() == io::ErrorKind::InvalidData
        ));
        assert_eq!(fs::read_dir(&other.0).unwrap().count(), 0);
    }

    #[test]
    fn snapshots_share_terrain_until_edit_and_adopt_the_saved_revision() {
        let f = Fixture::new();
        let mut disk = f.open();
        let mut live = fresh();
        let before = live.snapshot();
        let mut pending = live.clone();
        assert!(Arc::ptr_eq(&before, &live.snapshot()));
        assert!(Arc::ptr_eq(&before, &pending.snapshot()));

        live.chunk_mut().set_block(0, -63, 1, stone());
        assert!(!Arc::ptr_eq(&before, &live.snapshot()));
        assert_eq!(before.block(0, -63, 1), BlockState::AIR);
        assert_eq!(pending.chunk().block(0, -63, 1), BlockState::AIR);
        assert_eq!(live.chunk().block(0, -63, 1), stone());

        disk.save_chunk(&mut pending).unwrap();
        live.adopt_saved_revision(&pending);
        assert_eq!(live.chunk().block(0, -63, 1), stone());
        disk.save_chunk(&mut live).unwrap();
        assert_eq!(
            load(&mut disk).unwrap().unwrap().chunk().block(0, -63, 1),
            stone()
        );
    }

    #[test]
    fn retained_chest_save_refuses_stale_inventory_and_preserves_every_other_record() {
        use morecore_nbt::{List, ReadLimits, Tag, read_named, write_named};
        use morecore_world::LightLayer;
        use morecore_world::chest_nbt::{CHEST_SLOTS, write_plain_chest};

        let f = Fixture::new();
        let mut disk = f.open();
        let (_, region_path) = f.region(POS);
        let chest = BlockState::parse("chest[facing=west,type=single]").unwrap();
        let first = BlockPos::new(POS.x * 16 + 2, 70, POS.z * 16 + 3);
        let second = BlockPos::new(POS.x * 16 + 10, 70, POS.z * 16 + 3);
        let marker = BlockPos::new(POS.x * 16 + 1, 69, POS.z * 16 + 4);
        let mut chunk = Chunk::new(POS, MIN_Y, HEIGHT, biome());
        chunk.set_block(first.x, first.y, first.z, chest);
        chunk.set_block(second.x, second.y, second.z, chest);
        chunk.set_block(marker.x, marker.y, marker.z, stone());

        let item = |name, count| ItemStack::new(morecore_data::item_by_name(name).unwrap(), count);
        let mut initial = [None; CHEST_SLOTS];
        initial[0] = Some(item("stone", 5));
        let mut other = [None; CHEST_SLOTS];
        other[26] = Some(item("oak_planks", 7));
        let second_record = write_plain_chest(second, &other).unwrap();
        let bytes = ChunkNbt::from_chunk(chunk).encode().unwrap();
        let (name, mut terrain) = read_named(&mut bytes.as_slice(), ReadLimits::default()).unwrap();
        terrain.insert(
            "block_entities",
            List::Compound(vec![
                write_plain_chest(first, &initial).unwrap(),
                second_record.clone(),
            ]),
        );
        let mut original = Vec::new();
        write_named(&mut original, &name, &terrain).unwrap();
        terrain.remove("block_entities");
        let document = ChunkNbt::decode(&original, POS, MIN_Y, HEIGHT, biome()).unwrap();
        disk.save_chunk(&mut StoredChunk {
            document,
            revision: None,
        })
        .unwrap();

        let read_original = disk
            .read_retained_chest_image(first, MIN_Y, HEIGHT, biome())
            .unwrap();
        assert_eq!(read_original, original);
        assert!(matches!(
            disk.read_retained_chest_image(marker, MIN_Y, HEIGHT, biome()),
            Err(WorldDiskError::MissingRetainedChest(p)) if p == marker
        ));
        let expected_digest = <[u8; 32]>::from(Sha256::digest(&read_original));

        // Separate loads model two pending candidates without concurrent region-file writers.
        let mut verified = load(&mut disk).unwrap().unwrap();
        let checkpoint = verified.clone();
        let mut other_handle = f.open();
        let mut stale = load(&mut other_handle).unwrap().unwrap();
        assert_eq!(verified.retained_plain_chest(first), Some(initial));
        assert_eq!(stale.retained_plain_chest(first), Some(initial));

        let mut selected = initial;
        selected[0] = None;
        selected[26] = Some(item("ender_pearl", 16));
        let mut divergent = initial;
        divergent[3] = Some(item("cobblestone", 40));
        assert!(
            verified
                .document
                .replace_retained_plain_chest(first, &initial, &selected)
        );
        assert!(
            stale
                .document
                .replace_retained_plain_chest(first, &initial, &divergent)
        );

        let after = verified.document.encode().unwrap();
        let (after_name, mut extra) = read_named(&mut after.as_slice(), ReadLimits::default()).unwrap();
        extra.insert("UnrelatedRecord", 12_i32);
        let mut unrelated = Vec::new();
        write_named(&mut unrelated, &after_name, &extra).unwrap();
        let before_file = fs::read(&region_path).unwrap();
        assert!(matches!(
            disk.replace_retained_chest_image(first, MIN_Y, HEIGHT, biome(), expected_digest, &unrelated),
            Err(WorldDiskError::InvalidRetainedChestImage(p)) if p == first
        ));
        assert!(matches!(
            disk.replace_retained_chest_image(first, MIN_Y, HEIGHT, biome(), [0; 32], &after),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert!(matches!(
            disk.replace_retained_chest_image(first, MIN_Y, HEIGHT, biome(), expected_digest, &original),
            Err(WorldDiskError::InvalidRetainedChestImage(p)) if p == first
        ));
        assert_eq!(fs::read(&region_path).unwrap(), before_file);

        disk.replace_retained_chest_image(first, MIN_Y, HEIGHT, biome(), expected_digest, &after)
            .unwrap();
        let expected_file = fs::read(&region_path).unwrap();
        assert!(matches!(
            disk.replace_retained_chest_image(
                first,
                MIN_Y,
                HEIGHT,
                biome(),
                expected_digest,
                &stale.document.encode().unwrap(),
            ),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert!(matches!(
            other_handle.save_chunk(&mut stale),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(fs::read(&region_path).unwrap(), expected_file);

        let reopened = load(&mut f.open()).unwrap().unwrap();
        assert_eq!(
            f.open()
                .read_retained_chest_image(first, MIN_Y, HEIGHT, biome())
                .unwrap(),
            after
        );
        let mut live = checkpoint.clone();
        let mut relit = (*live.snapshot()).clone();
        relit.replace_block_light(vec![LightLayer::Uniform(3); relit.block_light().len()]);
        let live_light = Arc::new(relit);
        live.apply_light_snapshot(live_light.clone());

        let mut stale_checkpoint = checkpoint.clone();
        stale_checkpoint.revision = reopened.revision;
        let mut divergent_after = reopened.clone();
        assert!(
            divergent_after
                .document
                .replace_retained_plain_chest(second, &other, &[None; CHEST_SLOTS],)
        );
        assert!(!live.adopt_retained_chest_after(&stale_checkpoint, &reopened, first, &initial, &selected));
        assert!(!live.adopt_retained_chest_after(&checkpoint, &reopened, first, &divergent, &selected));
        assert!(!live.adopt_retained_chest_after(&checkpoint, &divergent_after, first, &initial, &selected));
        assert!(!live.adopt_retained_chest_after(&checkpoint, &checkpoint, first, &initial, &selected));
        assert_eq!(live.revision, checkpoint.revision);
        assert_eq!(live.document.encode().unwrap(), original);
        assert!(Arc::ptr_eq(&live_light, &live.snapshot()));

        let prepare = |before: &StoredChunk, after: &StoredChunk, slots: &[Option<ItemStack>; 27]| {
            StoredChunk::prepare_retained_chest_adoption(before, after, first, &initial, slots)
        };
        assert!(prepare(&checkpoint, &divergent_after, &selected).is_none());
        assert!(prepare(&checkpoint, &reopened, &initial).is_none());
        assert!(prepare(&checkpoint, &reopened, &divergent).is_none());
        assert!(prepare(&checkpoint, &checkpoint, &selected).is_none());
        let token = prepare(&checkpoint, &reopened, &selected).unwrap();
        let mut disk_equal_but_different = StoredChunk {
            document: ChunkNbt::decode(&original, POS, MIN_Y, HEIGHT, biome()).unwrap(),
            revision: checkpoint.revision,
        };
        assert_eq!(disk_equal_but_different.document.encode().unwrap(), original);
        assert!(!disk_equal_but_different.apply_retained_chest_adoption(&token));
        let mut dirty = checkpoint.clone();
        let _ = dirty.chunk_mut();
        assert!(!dirty.apply_retained_chest_adoption(&token));
        let mut wrong_revision = checkpoint.clone();
        wrong_revision.revision = reopened.revision;
        assert!(!wrong_revision.apply_retained_chest_adoption(&token));
        let mut cheap_live = live.clone();
        assert!(cheap_live.apply_retained_chest_adoption(&token));
        assert_eq!(cheap_live.revision, reopened.revision);
        assert_eq!(cheap_live.document.encode().unwrap(), after);
        assert!(Arc::ptr_eq(&live_light, &cheap_live.snapshot()));
        assert!(!cheap_live.apply_retained_chest_adoption(&token));

        assert!(live.adopt_retained_chest_after(&checkpoint, &reopened, first, &initial, &selected));
        assert_eq!(live.revision, reopened.revision);
        assert_eq!(live.document.encode().unwrap(), after);
        assert!(Arc::ptr_eq(&live_light, &live.snapshot()));
        assert_eq!(live.chunk().block_light_at(first.x, first.y, first.z), 3);
        assert!(!live.adopt_retained_chest_after(&checkpoint, &reopened, first, &initial, &selected));
        assert_eq!(fs::read(&region_path).unwrap(), expected_file);

        assert_eq!(reopened.retained_plain_chest(first), Some(selected));
        assert_eq!(reopened.retained_plain_chest(second), Some(other));
        assert_eq!(reopened.chunk().block(first.x, first.y, first.z), chest);
        assert_eq!(reopened.chunk().block(second.x, second.y, second.z), chest);
        assert_eq!(reopened.chunk().block(marker.x, marker.y, marker.z), stone());
        let bytes = reopened.document.encode().unwrap();
        let (saved_name, mut saved) = read_named(&mut bytes.as_slice(), ReadLimits::default()).unwrap();
        assert_eq!(saved_name, name);
        assert_eq!(
            saved.remove("block_entities"),
            Some(Tag::List(List::Compound(vec![
                write_plain_chest(first, &selected).unwrap(),
                second_record,
            ])))
        );
        assert_eq!(
            saved, terrain,
            "inventory-only save must not re-encode terrain fields"
        );
    }

    #[test]
    fn retained_chest_reads_original_raw_bytes_and_will_not_rewrite_noncanonical_nbt() {
        use morecore_nbt::{List, ReadLimits, read_named, write_named};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::chest_nbt::{CHEST_SLOTS, write_plain_chest};

        let f = Fixture::new();
        let mut disk = f.open();
        let (region, path) = f.region(POS);
        let chest = BlockState::default_of("chest").unwrap();
        let pos = BlockPos::new(POS.x * 16 + 4, 70, POS.z * 16 + 5);
        let mut terrain = Chunk::new(POS, MIN_Y, HEIGHT, biome());
        terrain.set_block(pos.x, pos.y, pos.z, chest);
        let initial = [None; CHEST_SLOTS];
        let serialized = ChunkNbt::from_chunk(terrain).encode().unwrap();
        let (_, mut template) = read_named(&mut serialized.as_slice(), ReadLimits::default()).unwrap();
        template.insert(
            "block_entities",
            List::Compound(vec![write_plain_chest(pos, &initial).unwrap()]),
        );
        let mut raw = Vec::new();
        write_named(&mut raw, "A", &template).unwrap();
        // Modified UTF-8 decodes C1 81 as 'A', but normally re-encodes it as ASCII.
        assert_eq!(&raw[1..4], &[0, 1, b'A']);
        raw.splice(1..4, [0, 2, 0xc1, 0x81]);
        RegionFile::open_or_create(&path, region)
            .unwrap()
            .write_chunk(POS, Compression::Uncompressed, 0, &raw)
            .unwrap();

        let observed = disk
            .read_retained_chest_image(pos, MIN_Y, HEIGHT, biome())
            .unwrap();
        assert_eq!(observed, raw);
        let mut normalized = load(&mut disk).unwrap().unwrap();
        assert_ne!(normalized.document.encode().unwrap(), raw);
        let mut next = initial;
        next[0] = Some(ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1));
        assert!(
            normalized
                .document
                .replace_retained_plain_chest(pos, &initial, &next)
        );
        let before_file = fs::read(&path).unwrap();
        assert!(matches!(
            disk.replace_retained_chest_image(
                pos, MIN_Y, HEIGHT, biome(), Sha256::digest(&raw).into(), &normalized.document.encode().unwrap(),
            ),
            Err(WorldDiskError::InvalidRetainedChestImage(p)) if p == pos
        ));
        assert_eq!(fs::read(&path).unwrap(), before_file);
    }

    #[cfg(unix)]
    #[test]
    fn new_region_flush_chain_covers_dimension_and_stops_at_world_root() {
        let root = Path::new("/var/test/world");
        for (relative, parents) in [
            ("region/r.-1.0.mca", vec!["region", ""]),
            ("DIM-1/region/r.-1.0.mca", vec!["DIM-1/region", "DIM-1", ""]),
            ("DIM1/region/r.-1.0.mca", vec!["DIM1/region", "DIM1", ""]),
        ] {
            let path = root.join(relative);
            assert_eq!(
                new_region_parent_dirs(&path, root)
                    .map(|dir| dir.strip_prefix(root).unwrap())
                    .collect::<Vec<_>>(),
                parents.into_iter().map(Path::new).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn reopens_negative_region_and_refuses_to_overwrite_stale_document() {
        let f = Fixture::new();
        let mut disk = f.open();
        assert!(load(&mut disk).unwrap().is_none());
        let mut fresh = fresh();
        fresh.chunk_mut().set_block(0, -63, 1, stone());
        disk.save_chunk(&mut fresh).unwrap();
        let mut disk = f.open();
        let mut stale = load(&mut disk).unwrap().unwrap();
        assert_eq!(stale.chunk().block(0, -63, 1), stone());
        assert_eq!(stale.chunk().pos(), POS);

        fresh.chunk_mut().set_block(0, -63, 1, BlockState::AIR);
        disk.save_chunk(&mut fresh).unwrap();
        assert!(matches!(
            disk.save_chunk(&mut stale),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(
            load(&mut disk).unwrap().unwrap().chunk().block(0, -63, 1),
            BlockState::AIR
        );
    }

    #[test]
    fn corrupt_and_unsupported_existing_records_are_not_missing() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        fs::write(&path, []).unwrap();
        let mut disk = f.open();
        assert!(
            matches!(load(&mut disk), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
        );
        assert!(
            matches!(disk.save_chunk(&mut fresh()), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);

        let mut region = RegionFile::open_or_create(&path, region).unwrap();
        region.write_chunk(POS, Compression::Zlib, 0, &[0, 1, 2]).unwrap();
        assert!(matches!(
            load(&mut disk),
            Err(WorldDiskError::CorruptCompression(Compression::Zlib))
        ));
        assert!(matches!(
            disk.save_chunk(&mut fresh()),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        region.write_chunk(POS, Compression::Lz4, 0, &[0, 1, 2]).unwrap();
        assert!(matches!(
            load(&mut disk),
            Err(WorldDiskError::UnsupportedCompression(Compression::Lz4))
        ));
        region
            .write_chunk(POS, Compression::Uncompressed, 0, &[0, 1, 2])
            .unwrap();
        assert!(matches!(load(&mut disk), Err(WorldDiskError::Chunk(_))));
    }

    #[test]
    fn reads_external_gzip_sidecar_but_will_not_replace_its_location() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut handle = RegionFile::open_or_create(&path, region).unwrap();
        handle.write_chunk(POS, Compression::Gzip, 123, &[]).unwrap();
        drop(handle);

        let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(8192 + 4)).unwrap();
        file.write_all(&[0x80 | Compression::Gzip as u8]).unwrap();
        file.sync_all().unwrap();
        drop(file);

        let mut disk = f.open();
        let pos = BlockPos::new(POS.x * 16, 70, POS.z * 16);
        // Durable chest reads must refuse external records without reading a sidecar.
        assert!(matches!(
            disk.read_retained_chest_image(pos, MIN_Y, HEIGHT, biome()),
            Err(WorldDiskError::ExternalWrite(POS))
        ));
        assert!(matches!(load(&mut disk), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::NotFound));
        let raw = fresh().document.encode().unwrap();
        let mut compressor = Compressor::new(CompressionLvl::default());
        let mut encoded = vec![0; compressor.gzip_compress_bound(raw.len())];
        let size = compressor.gzip_compress(&raw, &mut encoded).unwrap();
        let sidecar = path.with_file_name(format!("c.{}.{}.mcc", POS.x, POS.z));
        fs::write(&sidecar, &encoded[..size]).unwrap();
        let mut stored = load(&mut disk).unwrap().unwrap();
        assert_eq!(stored.chunk().pos(), POS);
        assert!(!stored.permits_terrain_edit());
        assert!(matches!(
            disk.save_chunk(&mut stored),
            Err(WorldDiskError::ExternalWrite(POS))
        ));
        assert_eq!(fs::read(sidecar).unwrap(), &encoded[..size]);
    }

    #[test]
    fn zlib_expansion_is_bounded() {
        let raw = vec![0; MAX_INFLATED + 1];
        let mut compressor = Compressor::new(CompressionLvl::default());
        let mut encoded = vec![0; compressor.zlib_compress_bound(raw.len())];
        let size = compressor.zlib_compress(&raw, &mut encoded).unwrap();
        encoded.truncate(size);
        assert!(matches!(
            inflate(Compression::Zlib, encoded),
            Err(WorldDiskError::InflatedLimit)
        ));
    }

    #[test]
    fn level_and_player_helpers_distinguish_missing_and_corrupt_files() {
        let f = Fixture::new();
        let disk = f.open();
        let uuid = 0x1100_2077_ca5f_4180_bc70_3f1e_7000_0001;
        assert!(disk.load_level().unwrap().is_none());
        assert!(disk.load_player(uuid).unwrap().is_none());

        let data = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("Time", 123i64);
        let level = LevelData::from_root(String::new(), Compound::new().with("Data", data)).unwrap();
        let player = PlayerData::new(
            uuid,
            [1.0, 64.0, -2.0],
            [1.0, -2.0],
            GameMode::Creative,
            "minecraft:overworld",
        );
        disk.save_level(&level).unwrap();
        disk.save_player(&player).unwrap();
        assert_eq!(disk.load_level().unwrap().unwrap(), level);
        assert_eq!(disk.load_player(uuid).unwrap().unwrap().position, player.position);
        fs::write(disk.root().join("level.dat"), b"bad data").unwrap();
        assert!(matches!(
            disk.save_level(&level),
            Err(WorldDiskError::Level(LevelDataError::InvalidGzip))
        ));
        assert_eq!(fs::read(disk.root().join("level.dat")).unwrap(), b"bad data");
    }
}
