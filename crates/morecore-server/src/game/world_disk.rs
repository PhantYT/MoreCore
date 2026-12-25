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
    persistent_level::terrain_import_chunk_in_bounds,
    playerdata::{Error as PlayerDataError, PlayerData},
};

/// Maximum encoded chunk size accepted by disk reads, including external sidecars.
pub const MAX_COMPRESSED: usize = 8 * 1024 * 1024;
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
    #[error("unexpected bytes after the {0:?} Anvil chunk stream")]
    TrailingCompression(Compression),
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
    #[error("chunk {0:?} is outside the playable Anvil coordinate range")]
    OutsidePlayableTerrain(ChunkPos),
    #[error("no supported retained inline single chest at {0:?}")]
    MissingRetainedChest(BlockPos),
    #[error("post-image is not an exact chest-only update at {0:?}")]
    InvalidRetainedChestImage(BlockPos),
    #[error("chunk belongs to {actual:?}, not the opened dimension {expected:?}")]
    WrongDimension { actual: Dimension, expected: Dimension },
    #[error("chunk geometry ({min_y}, {height}) is not the native Anvil envelope for {dimension:?}")]
    WrongGeometry {
        dimension: Dimension,
        min_y: i32,
        height: u32,
    },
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

    #[cfg(test)]
    pub(super) fn from_fixture_document(document: ChunkNbt) -> Self {
        Self {
            document,
            revision: None,
        }
    }

    #[cfg(test)]
    pub(super) fn fixture_document(&self) -> &ChunkNbt {
        &self.document
    }

    pub fn chunk(&self) -> &Chunk {
        self.document.chunk()
    }

    #[cfg(test)]
    pub(super) fn disk_revision(&self) -> Option<RecordRevision> {
        self.revision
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
pub(super) struct RecordRevision {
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

/// The exact compressed Anvil record plus its original decompressed NBT
/// digest. This is a read-only observation, never replay/admission evidence.
#[cfg(all(test, target_os = "linux"))]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct HeldChestRevision {
    record: RecordRevision,
    pub(super) nbt: [u8; 32],
}

/// Read an already pinned MCA entry without reopening its pathname, following
/// an external sidecar, re-encoding original NBT, or performing any sync.
#[cfg(all(test, target_os = "linux"))]
pub(super) fn observe_chest_handle(
    file: File,
    dimension: Dimension,
    pos: BlockPos,
    default_biome: u16,
) -> Result<HeldChestRevision, WorldDiskError> {
    read_chest_handle_image(file, dimension, pos, default_biome).map(|(revision, _)| revision)
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn read_chest_handle_image(
    file: File,
    dimension: Dimension,
    pos: BlockPos,
    default_biome: u16,
) -> Result<(HeldChestRevision, Vec<u8>), WorldDiskError> {
    let chunk = pos.chunk();
    let mut region = RegionFile::from_read_handle(file, RegionPos::from_chunk(chunk))?;
    let record = region
        .read_chunk(chunk)?
        .ok_or(WorldDiskError::MissingRetainedChest(pos))?;
    let ChunkPayload::Inline(encoded) = record.payload else {
        return Err(WorldDiskError::ExternalWrite(chunk));
    };
    let revision = RecordRevision::new(record.compression, record.timestamp, &encoded, false);
    let raw = inflate_with_limit(
        record.compression,
        encoded,
        super::chest_journal_record::MAX_CHUNK_NBT_LEN,
    )?;
    let document = ChunkNbt::decode_in_dimension(
        &raw,
        chunk,
        dimension.min_y(),
        dimension.height(),
        default_biome,
        dimension,
    )?;
    if document.retained_plain_chest(pos).is_none() {
        return Err(WorldDiskError::MissingRetainedChest(pos));
    }
    Ok((
        HeldChestRevision {
            record: revision,
            nbt: Sha256::digest(&raw).into(),
        },
        raw,
    ))
}

/// A private checkpoint preflight observation, not a transaction permit.
#[allow(dead_code)]
struct CheckpointPairObservation {
    root: PathBuf,
    dimension: Dimension,
    pos: ChunkPos,
    uuid: u128,
    terrain: RecordRevision,
    player: [u8; 32],
}

/// Shared by the two prospective checkpoint writers. Only participants using
/// this exact gate are excluded; it cannot fence live or external writers.
#[allow(dead_code)]
#[derive(Default)]
struct CheckpointPairGate(std::sync::atomic::AtomicU8);

#[allow(dead_code)]
#[derive(Clone, Copy)]
enum CheckpointWriter {
    Terrain,
    Player,
}

#[derive(Clone, Copy)]
enum CheckpointClaim {
    Terrain = 1,
    Player = 2,
    Pair = 4,
}

struct CheckpointPermit<'a> {
    gate: &'a CheckpointPairGate,
    claim: CheckpointClaim,
}

impl Drop for CheckpointPermit<'_> {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering;
        self.gate.0.fetch_and(!(self.claim as u8), Ordering::Release);
    }
}

#[allow(dead_code)]
struct CheckpointPairLease<'a> {
    _permit: CheckpointPermit<'a>,
    observation: CheckpointPairObservation,
}

#[allow(dead_code)]
impl CheckpointPairLease<'_> {
    fn still_current(&self, disk: &WorldDisk, default_biome: u16) -> Result<bool, WorldDiskError> {
        disk.checkpoint_pair_still_current(&self.observation, default_biome)
    }
}

#[allow(dead_code)]
impl CheckpointPairGate {
    fn try_claim(&self, claim: CheckpointClaim) -> Option<CheckpointPermit<'_>> {
        use std::sync::atomic::Ordering;
        let mask = claim as u8;
        let conflicts = match claim {
            CheckpointClaim::Pair => u8::MAX,
            _ => mask | CheckpointClaim::Pair as u8,
        };
        let mut current = self.0.load(Ordering::Acquire);
        loop {
            if current & conflicts != 0 {
                return None;
            }
            match self
                .0
                .compare_exchange_weak(current, current | mask, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Some(CheckpointPermit { gate: self, claim }),
                Err(observed) => current = observed,
            }
        }
    }

    fn try_writer(&self, writer: CheckpointWriter) -> Option<CheckpointPermit<'_>> {
        self.try_claim(match writer {
            CheckpointWriter::Terrain => CheckpointClaim::Terrain,
            CheckpointWriter::Player => CheckpointClaim::Player,
        })
    }

    /// Take both logical writer slots before reading either disk record.
    /// Drop (including cancellation, refusal, or error) releases both slots.
    fn try_pair(
        &self,
        disk: &WorldDisk,
        pos: ChunkPos,
        uuid: u128,
        default_biome: u16,
    ) -> Result<Option<CheckpointPairLease<'_>>, WorldDiskError> {
        let Some(permit) = self.try_claim(CheckpointClaim::Pair) else {
            return Ok(None);
        };
        Ok(disk
            .observe_checkpoint_pair(pos, uuid, default_biome)?
            .map(|observation| CheckpointPairLease {
                _permit: permit,
                observation,
            }))
    }
}

#[cfg(unix)]
fn unix_root_identity(meta: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt as _;
    (meta.dev(), meta.ino())
}

/// One vanilla dimension's terrain region directory and the world's shared level/player metadata.
/// Entities, POI, locking and automatic migration are not wired into this boundary.
pub struct WorldDisk {
    root: PathBuf,
    // Keep the opened directory alive so a new root cannot recycle its inode.
    #[cfg(unix)]
    root_handle: File,
    #[cfg(unix)]
    root_identity: (u64, u64),
    dimension: Dimension,
}

impl WorldDisk {
    /// Creates an empty root directory if needed. Does not read or change existing world files.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, WorldDiskError> {
        Self::open_in_dimension(root, Dimension::Overworld)
    }

    pub fn open_in_dimension(root: impl AsRef<Path>, dimension: Dimension) -> Result<Self, WorldDiskError> {
        fs::create_dir_all(root.as_ref())?;
        Self::open_existing_root(root.as_ref().canonicalize()?, dimension)
    }

    /// The caller already validated this exact managed path. Do not follow a
    /// new final symlink or recreate a root which disappeared after admission.
    pub(super) fn open_existing_root(root: PathBuf, dimension: Dimension) -> Result<Self, WorldDiskError> {
        #[cfg(unix)]
        let root_handle = File::open(&root)?;
        #[cfg(unix)]
        let root_identity = unix_root_identity(&root_handle.metadata()?);
        let world = Self {
            root,
            #[cfg(unix)]
            root_handle,
            #[cfg(unix)]
            root_identity,
            dimension,
        };
        world.verify_ready()?;
        Ok(world)
    }

    /// Give a second local worker the already admitted root identity.
    /// Cloning the Unix handle cannot silently attach to a renamed replacement.
    pub(super) fn share_admitted(&self) -> Result<Self, WorldDiskError> {
        self.require_world_root()?;
        Ok(Self {
            root: self.root.clone(),
            #[cfg(unix)]
            root_handle: self.root_handle.try_clone()?,
            #[cfg(unix)]
            root_identity: self.root_identity,
            dimension: self.dimension,
        })
    }

    pub(super) fn verify_ready(&self) -> Result<(), WorldDiskError> {
        self.region_dir(false).map(drop)
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }

    // Refuse to traverse an ordinary replacement on Unix as well as a link.
    // This is a check before access, not a lease against concurrent renames.
    fn require_world_root(&self) -> Result<(), WorldDiskError> {
        let metadata = self.root.symlink_metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(
                    io::Error::new(io::ErrorKind::InvalidData, "world root is a reparse point").into(),
                );
            }
        }
        if !metadata.is_dir() {
            return Err(
                io::Error::new(io::ErrorKind::InvalidData, "world root is not a real directory").into(),
            );
        }
        #[cfg(unix)]
        if unix_root_identity(&metadata) != self.root_identity {
            return Err(io::Error::other("opened world root was replaced").into());
        }
        Ok(())
    }

    /// Reject symlinks/non-directories in the dimension tree. Missing paths remain missing on
    /// reads; writes create each fixed component only after validating its parent.
    fn region_dir(&self, create: bool) -> Result<PathBuf, WorldDiskError> {
        self.require_world_root()?;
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
        self.require_world_root()?;
        match LevelData::read(&self.root.join("level.dat")) {
            Ok(level) => Ok(Some(level)),
            Err(LevelDataError::Io(err)) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    /// Update retained level metadata without replacing corrupt or unchanged documents.
    /// A visible rename is not an acknowledgment until its directory is durable.
    pub fn save_level(&self, level: &LevelData) -> Result<(), WorldDiskError> {
        self.save_level_with_directory_fence(level, |dir| {
            #[cfg(unix)]
            {
                File::open(dir)?.sync_all()
            }
            #[cfg(not(unix))]
            {
                let _ = dir;
                Ok(())
            }
        })
    }

    fn save_level_with_directory_fence(
        &self,
        level: &LevelData,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), WorldDiskError> {
        if !self
            .load_level()?
            .is_some_and(|existing| existing.same_nbt(level))
        {
            level.replace_synced_file(&self.root.join("level.dat"))?;
        }
        // Also fence an exact image: an earlier sync failure may have left
        // the intended replacement visible. Confirm it without rewriting it.
        fence(&self.root)?;
        let visible = self
            .load_level()
            .map_err(|error| LevelDataError::VisibleUnconfirmed(io::Error::other(error)))?;
        if !visible.is_some_and(|current| current.same_nbt(level)) {
            return Err(LevelDataError::VisibleUnconfirmed(io::Error::other(
                "level.dat changed before worker checkpoint confirmation",
            ))
            .into());
        }
        Ok(())
    }

    pub fn load_player(&self, uuid: u128) -> Result<Option<PlayerData>, WorldDiskError> {
        self.require_world_root()?;
        Ok(PlayerData::load(&self.root.join("playerdata"), uuid)?)
    }

    /// Update an existing retained player document, or save a new one if it did not exist.
    pub fn save_player(&self, player: &PlayerData) -> Result<(), WorldDiskError> {
        self.require_world_root()?;
        player.save_if_changed(&self.root.join("playerdata"))?;
        Ok(())
    }

    /// Caller must park both disk workers externally; this observation acquires
    /// no lock and performs no publication. Recheck under the same lease.
    #[allow(dead_code)]
    fn observe_checkpoint_pair(
        &self,
        pos: ChunkPos,
        uuid: u128,
        default_biome: u16,
    ) -> Result<Option<CheckpointPairObservation>, WorldDiskError> {
        let Some((raw, terrain)) = self.read_chunk_image(pos, true)? else {
            return Ok(None);
        };
        if terrain.external {
            return Ok(None);
        }
        let terrain_doc = ChunkNbt::decode_in_dimension(
            &raw,
            pos,
            self.dimension.min_y(),
            self.dimension.height(),
            default_biome,
            self.dimension,
        )?;
        if !terrain_doc.permits_terrain_edit() {
            return Ok(None);
        }
        let Some((player, image)) = PlayerData::load_with_image(&self.root.join("playerdata"), uuid)? else {
            return Ok(None);
        };
        if player.dimension != self.dimension.key() || !player.inventory_supported() {
            return Ok(None);
        }
        Ok(Some(CheckpointPairObservation {
            root: self.root.clone(),
            dimension: self.dimension,
            pos,
            uuid,
            terrain,
            player: Sha256::digest(&image).into(),
        }))
    }

    #[allow(dead_code)]
    fn checkpoint_pair_still_current(
        &self,
        expected: &CheckpointPairObservation,
        default_biome: u16,
    ) -> Result<bool, WorldDiskError> {
        if self.root != expected.root || self.dimension != expected.dimension {
            return Ok(false);
        }
        Ok(self
            .observe_checkpoint_pair(expected.pos, expected.uuid, default_biome)?
            .is_some_and(|actual| actual.terrain == expected.terrain && actual.player == expected.player))
    }

    /// Owned fixture-only handoff. The caller must close over a confirmed
    /// frame and Root proof when it compares the observed digests.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn fixture_replay_player_afterimage(
        &self,
        root: &Path,
        key: super::pair_checkpoint_recovery::PairIdentity,
        biome: u16,
        after: &[u8],
        permits_observed_pair: impl FnOnce(
            super::pair_checkpoint_recovery::TerrainImage,
            super::pair_checkpoint_recovery::PlayerImage,
        ) -> bool,
    ) -> Result<bool, WorldDiskError> {
        use super::pair_checkpoint_recovery::{PlayerImage, TerrainImage};
        if self.root != root || self.dimension != key.dimension {
            return Ok(false);
        }
        let gate = CheckpointPairGate::default();
        let Some(lease) = gate.try_pair(self, key.chunk, key.player, biome)? else {
            return Ok(false);
        };
        let Some((terrain, revision)) = self.read_chunk_image(key.chunk, false)? else {
            return Ok(false);
        };
        let Some((_, player)) = PlayerData::load_with_image(&self.root.join("playerdata"), key.player)?
        else {
            return Ok(false);
        };
        if revision != lease.observation.terrain
            || <[u8; 32]>::from(Sha256::digest(&player)) != lease.observation.player
            || !permits_observed_pair(TerrainImage::digest(&terrain), PlayerImage::digest(&player))
            || !lease.still_current(self, biome)?
        {
            return Ok(false);
        }
        let decoded = PlayerData::decode(after)?;
        if decoded.uuid() != key.player
            || decoded.dimension != key.dimension.key()
            || decoded.encode()? != after
        {
            return Ok(false);
        }
        self.save_player(&decoded)?;
        Ok(true)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn fixture_inline_terrain_bytes(
        &self,
        pos: ChunkPos,
    ) -> Result<Option<Vec<u8>>, WorldDiskError> {
        Ok(self.read_chunk_image(pos, false)?.map(|(raw, _)| raw))
    }

    /// Test-only continuation while the selected owned-fixture pair is held.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn with_fixture_pair_observation<T>(
        &self,
        root: &Path,
        key: super::pair_checkpoint_recovery::PairIdentity,
        biome: u16,
        check: impl FnOnce(
            super::pair_checkpoint_recovery::TerrainImage,
            super::pair_checkpoint_recovery::PlayerImage,
        ) -> T,
    ) -> Result<Option<T>, WorldDiskError> {
        use super::pair_checkpoint_recovery::{PlayerImage, TerrainImage};
        if self.root != root || self.dimension != key.dimension {
            return Ok(None);
        }
        let gate = CheckpointPairGate::default();
        let Some(lease) = gate.try_pair(self, key.chunk, key.player, biome)? else {
            return Ok(None);
        };
        let Some((terrain, revision)) = self.read_chunk_image(key.chunk, false)? else {
            return Ok(None);
        };
        let Some((_, player)) = PlayerData::load_with_image(&self.root.join("playerdata"), key.player)?
        else {
            return Ok(None);
        };
        if revision != lease.observation.terrain
            || <[u8; 32]>::from(Sha256::digest(&player)) != lease.observation.player
            || !lease.still_current(self, biome)?
        {
            return Ok(None);
        }
        let outcome = check(TerrainImage::digest(&terrain), PlayerImage::digest(&player));
        drop(lease);
        Ok(Some(outcome))
    }

    /// The terrain write retains the exact observed inline slot revision.
    /// External input returns an error before preparing a replacement.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn fixture_replay_terrain_afterimage(
        &mut self,
        root: &Path,
        key: super::pair_checkpoint_recovery::PairIdentity,
        biome: u16,
        after: &[u8],
        permits_observed_pair: impl FnOnce(
            super::pair_checkpoint_recovery::TerrainImage,
            super::pair_checkpoint_recovery::PlayerImage,
        ) -> bool,
    ) -> Result<bool, WorldDiskError> {
        use super::pair_checkpoint_recovery::{PlayerImage, TerrainImage};
        if self.root != root || self.dimension != key.dimension {
            return Ok(false);
        }
        let gate = CheckpointPairGate::default();
        let Some((terrain, revision)) = self.read_chunk_image(key.chunk, false)? else {
            return Ok(false);
        };
        let Some(lease) = gate.try_pair(self, key.chunk, key.player, biome)? else {
            return Ok(false);
        };
        let Some((_, player)) = PlayerData::load_with_image(&self.root.join("playerdata"), key.player)?
        else {
            return Ok(false);
        };
        if revision != lease.observation.terrain
            || <[u8; 32]>::from(Sha256::digest(&player)) != lease.observation.player
            || !permits_observed_pair(TerrainImage::digest(&terrain), PlayerImage::digest(&player))
            || !lease.still_current(self, biome)?
        {
            return Ok(false);
        }
        let document = ChunkNbt::decode_in_dimension(
            after,
            key.chunk,
            key.dimension.min_y(),
            key.dimension.height(),
            biome,
            key.dimension,
        )?;
        if !document.permits_terrain_edit() || document.encode()? != after {
            return Ok(false);
        }
        self.save_chunk(&mut StoredChunk {
            document,
            revision: Some(revision),
        })?;
        Ok(true)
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

    /// Reobserve only the exact slot used by a read-only diagnostic.
    pub(super) fn matches_observed_chunk(
        &self,
        pos: ChunkPos,
        expected: Option<RecordRevision>,
    ) -> Result<bool, WorldDiskError> {
        Ok(self.read_chunk_image(pos, true)?.map(|(_, revision)| revision) == expected)
    }

    pub(super) fn read_chunk_image(
        &self,
        pos: ChunkPos,
        allow_external: bool,
    ) -> Result<Option<(Vec<u8>, RecordRevision)>, WorldDiskError> {
        self.read_chunk_image_with_sidecar(pos, allow_external, read_sidecar)
    }

    fn read_chunk_image_with_sidecar(
        &self,
        pos: ChunkPos,
        allow_external: bool,
        sidecar: impl FnOnce(&Path) -> Result<Vec<u8>, WorldDiskError>,
    ) -> Result<Option<(Vec<u8>, RecordRevision)>, WorldDiskError> {
        require_playable_terrain(pos)?;
        let region_dir = self.region_dir(false)?;
        let region_pos = RegionPos::from_chunk(pos);
        let path = region_dir.join(region_pos.file_name());
        if !region_file_exists(&path)? {
            return Ok(None);
        }
        let mut region = RegionFile::open(&path, region_pos)?;
        let Some(record) = region.read_chunk(pos)? else {
            return Ok(None);
        };
        let (encoded, external) = match record.payload {
            ChunkPayload::Inline(data) => (data, false),
            ChunkPayload::External { file_name } if allow_external => {
                let encoded = sidecar(&region_dir.join(&file_name))?;
                self.require_world_root()?;
                #[cfg(unix)]
                region.require_current_path(&path)?;
                let current = region.read_chunk(pos)?.ok_or(WorldDiskError::StaleChunk(pos))?;
                if current.compression != record.compression
                    || current.timestamp != record.timestamp
                    || current.payload != (ChunkPayload::External { file_name })
                {
                    return Err(WorldDiskError::StaleChunk(pos));
                }
                (encoded, true)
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
        self.read_retained_chest_image_with_fence(pos, min_y, height, default_biome, |path| {
            fs::OpenOptions::new().write(true).open(path)?.sync_all()
        })
    }

    fn read_retained_chest_image_with_fence(
        &mut self,
        pos: BlockPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<Vec<u8>, WorldDiskError> {
        let (raw, stored, _) = self.read_retained_chest_document(pos, min_y, height, default_biome)?;
        let chunk = pos.chunk();
        let region_dir = self.region_dir(false)?;
        let path = region_dir.join(RegionPos::from_chunk(chunk).file_name());
        if !region_file_exists(&path)? {
            return Err(WorldDiskError::StaleChunk(chunk));
        }
        // The caller has exclusive writer ownership of this world. No entry
        // is created or renamed; a file sync confirms its existing publication.
        fence(&path)?;
        // Do not hand recovery a pre-fence image when its named record has
        // since changed. This does not substitute for the caller's ownership.
        let Some((current, revision)) = self.read_chunk_image(chunk, false)? else {
            return Err(WorldDiskError::StaleChunk(chunk));
        };
        if stored.revision != Some(revision) || current != raw {
            return Err(WorldDiskError::StaleChunk(chunk));
        }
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
        self.save_chunk_with_parent_fence(stored, |dir| File::open(dir)?.sync_all())
    }

    fn save_chunk_with_parent_fence(
        &mut self,
        stored: &mut StoredChunk,
        sync_directory: impl FnMut(&Path) -> io::Result<()>,
    ) -> Result<(), WorldDiskError> {
        self.save_chunk_with_fences(stored, sync_directory, RegionFile::confirm_current_data)
    }

    fn save_chunk_with_fences(
        &mut self,
        stored: &mut StoredChunk,
        sync_directory: impl FnMut(&Path) -> io::Result<()>,
        confirm_current_data: impl FnOnce(&mut RegionFile) -> io::Result<()>,
    ) -> Result<(), WorldDiskError> {
        self.save_chunk_with_verification(stored, sync_directory, confirm_current_data, || Ok(()))
    }

    fn save_chunk_with_verification(
        &mut self,
        stored: &mut StoredChunk,
        sync_directory: impl FnMut(&Path) -> io::Result<()>,
        confirm_current_data: impl FnOnce(&mut RegionFile) -> io::Result<()>,
        after_write: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), WorldDiskError> {
        let chunk = stored.chunk();
        let actual = chunk.dimension();
        if actual != self.dimension {
            return Err(WorldDiskError::WrongDimension {
                actual,
                expected: self.dimension,
            });
        }
        // A 128-high Nether generation preview is not a persistable
        // chunk. Validate the full envelope before creating any directories.
        let (min_y, height) = (chunk.min_y(), chunk.height());
        if (min_y, height) != (actual.min_y(), actual.height()) {
            return Err(WorldDiskError::WrongGeometry {
                dimension: actual,
                min_y,
                height,
            });
        }
        let pos = chunk.pos();
        require_playable_terrain(pos)?;
        let region_pos = RegionPos::from_chunk(pos);
        let region_dir = self.region_dir(false)?;
        let path = region_dir.join(region_pos.file_name());
        // Encode first, so an invalid new chunk cannot leave an empty .mca behind.
        if stored.revision.is_some_and(|revision| revision.external) {
            return Err(WorldDiskError::ExternalWrite(pos));
        }
        let image = stored.document.encode()?;
        // A new chunk must also pass compression limits before it can create a file.
        let new_payload = if stored.revision.is_none() {
            Some(deflate(pos, &image)?)
        } else {
            None
        };
        let existing_region = region_file_exists(&path)?;
        let mut region = if stored.revision.is_some() {
            if !existing_region {
                return Err(WorldDiskError::StaleChunk(pos));
            }
            // A stale existing revision must never create a file or initialize a
            // zero-byte replacement before comparing slots on this handle.
            match RegionFile::open_for_update(&path, region_pos) {
                Ok(region) => region,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Err(WorldDiskError::StaleChunk(pos));
                }
                Err(error) => return Err(error.into()),
            }
        } else {
            self.region_dir(true)?;
            RegionFile::open_or_create(&path, region_pos)?
        };
        match region.read_chunk(pos)? {
            Some(record) => match record.payload {
                ChunkPayload::Inline(data) => {
                    let on_disk = RecordRevision::new(record.compression, record.timestamp, &data, false);
                    if stored.revision != Some(on_disk) {
                        return Err(WorldDiskError::StaleChunk(pos));
                    }
                    // Compare the entire NBT image after verifying the checkpoint revision.
                    // An unchanged document must not replace its original compression or
                    // timestamp, whether the record came from us or a compatible writer.
                    if inflate(record.compression, data)? == image {
                        // Visible bytes alone are not a durable save acknowledgment.
                        confirm_current_data(&mut region)?;
                        // A different publication may become visible while the
                        // file fence runs. Re-open the header instead of reading
                        // the pre-fence handle's cached location table.
                        self.require_world_root()?;
                        let mut current = RegionFile::open(&path, region_pos)?;
                        let record = current.read_chunk(pos)?.ok_or(WorldDiskError::StaleChunk(pos))?;
                        let ChunkPayload::Inline(data) = record.payload else {
                            return Err(WorldDiskError::StaleChunk(pos));
                        };
                        #[cfg(unix)]
                        region.require_current_path(&path)?;
                        if RecordRevision::new(record.compression, record.timestamp, &data, false) != on_disk
                        {
                            return Err(WorldDiskError::StaleChunk(pos));
                        }
                        return Ok(());
                    }
                }
                ChunkPayload::External { .. } => return Err(WorldDiskError::ExternalWrite(pos)),
            },
            None if stored.revision.is_some() => return Err(WorldDiskError::StaleChunk(pos)),
            None => {}
        }
        let encoded = match new_payload {
            Some(payload) => payload,
            None => deflate(pos, &image)?,
        };
        // A region's sync_data cannot persist its directory entry. Fence the
        // parent chain before publishing an absent record, including retried
        // saves after open_or_create left only a durable empty header.
        #[cfg(unix)]
        if stored.revision.is_none() {
            let mut sync_directory = sync_directory;
            for dir in new_region_parent_dirs(&path, &self.root) {
                sync_directory(dir)?;
            }
            region.require_current_path(&path)?;
        }
        #[cfg(not(unix))]
        let _ = sync_directory;
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| u32::try_from(time.as_secs()).unwrap_or(u32::MAX));
        region.write_chunk(pos, Compression::Zlib, timestamp, &encoded)?;
        after_write()?;
        self.require_world_root()?;
        let mut current = RegionFile::open(&path, region_pos)?;
        let record = current.read_chunk(pos)?.ok_or(WorldDiskError::StaleChunk(pos))?;
        #[cfg(unix)]
        region.require_current_path(&path)?;
        if record.compression != Compression::Zlib
            || record.timestamp != timestamp
            || !matches!(record.payload, ChunkPayload::Inline(data) if data == encoded)
        {
            return Err(WorldDiskError::StaleChunk(pos));
        }
        stored.revision = Some(RecordRevision::new(Compression::Zlib, timestamp, &encoded, false));
        Ok(())
    }
}

fn require_playable_terrain(pos: ChunkPos) -> Result<(), WorldDiskError> {
    if terrain_import_chunk_in_bounds(i64::from(pos.x), i64::from(pos.z)) {
        Ok(())
    } else {
        Err(WorldDiskError::OutsidePlayableTerrain(pos))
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
        // A zero-byte canonical file is an empty Anvil placeholder, just as in the
        // read-only world inspector. Nonempty partial headers still indicate damage.
        Ok(meta) if meta.is_file() && (meta.len() == 0 || meta.len() >= 8192) => Ok(true),
        Ok(_) => {
            Err(io::Error::new(io::ErrorKind::InvalidData, "invalid Anvil file or missing header").into())
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[derive(PartialEq, Eq)]
struct SidecarRevision {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity_and_change_time: (u64, u64, i64, i64),
    #[cfg(windows)]
    identity: (u64, u64),
}

impl SidecarRevision {
    fn of(file: &File) -> io::Result<Self> {
        let meta = file.metadata()?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Anvil sidecar is a reparse point",
                ));
            }
        }
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Anvil sidecar is not a regular file",
            ));
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        #[cfg(windows)]
        let info = winapi_util::file::information(file)?;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            #[cfg(windows)]
            identity: (info.volume_serial_number(), info.file_index()),
            #[cfg(unix)]
            identity_and_change_time: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }

    fn verify(&self, file: &File) -> io::Result<()> {
        if *self == Self::of(file)? {
            Ok(())
        } else {
            Err(changed_sidecar())
        }
    }
}

fn changed_sidecar() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "external Anvil sidecar changed while reading",
    )
}

fn read_sidecar(path: &Path) -> Result<Vec<u8>, WorldDiskError> {
    read_sidecar_with(path, |file, len| {
        let mut bytes = Vec::new();
        file.take(len + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    })
}

fn read_sidecar_with(
    path: &Path,
    read: impl FnOnce(&File, u64) -> io::Result<Vec<u8>>,
) -> Result<Vec<u8>, WorldDiskError> {
    use super::persistent_level::open_ordinary_source_read_handle;

    let file = open_ordinary_source_read_handle(path)?;
    let source = SidecarRevision::of(&file)?;
    if source.len > MAX_COMPRESSED as u64 {
        return Err(WorldDiskError::CompressedLimit);
    }
    let bytes = read(&file, source.len)?;
    if bytes.len() as u64 != source.len {
        return Err(changed_sidecar().into());
    }
    source.verify(&file)?;
    source.verify(&open_ordinary_source_read_handle(path)?)?;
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
    inflate_chunk(format, encoded, limit, false)
}

/// The offline importer must validate the exact encoded record it will retain.
pub(super) fn inflate_import(format: Compression, encoded: Vec<u8>) -> Result<Vec<u8>, WorldDiskError> {
    inflate_chunk(format, encoded, MAX_INFLATED, true)
}

fn inflate_chunk(
    format: Compression,
    encoded: Vec<u8>,
    limit: usize,
    exact: bool,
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
        Compression::Lz4 => return java_lz4::decode(&encoded, limit),
        Compression::Custom => return Err(WorldDiskError::UnsupportedCompression(format)),
    };
    let mut decompressor = Decompressor::new();
    let mut bytes = vec![0; (encoded.len() * 2).max(4096).min(limit)];
    loop {
        if exact
            && !encoded.is_empty()
            && decode(&mut decompressor, &encoded[..encoded.len() - 1], &mut bytes).is_ok()
        {
            return Err(WorldDiskError::TrailingCompression(format));
        }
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

/// Decode an Anvil marker-4 record using the same bounded codec as live reads.
pub fn decode_java_lz4(encoded: &[u8], limit: usize) -> Result<Vec<u8>, WorldDiskError> {
    if encoded.len() > MAX_COMPRESSED {
        return Err(WorldDiskError::CompressedLimit);
    }
    java_lz4::decode(encoded, limit)
}

/// Java Edition's marker 4 uses the lz4-java block stream, not the LZ4 frame format.
/// The stream and block readers below inspect every declared size before allocating.
mod java_lz4 {
    use super::{Compression, WorldDiskError};

    const MAGIC: &[u8] = b"LZ4Block";
    const HEADER: usize = 21;
    const RAW: u8 = 0x10;
    const COMPRESSED: u8 = 0x20;

    pub(super) fn decode(mut input: &[u8], limit: usize) -> Result<Vec<u8>, WorldDiskError> {
        let corrupt = || WorldDiskError::CorruptCompression(Compression::Lz4);
        let mut output = Vec::new();
        loop {
            let (header, after) = input.split_at_checked(HEADER).ok_or_else(corrupt)?;
            if &header[..MAGIC.len()] != MAGIC {
                return Err(corrupt());
            }
            let method = header[8] & 0xf0;
            let ceiling = 1usize << (10 + u32::from(header[8] & 0x0f));
            let encoded = word(&header[9..]) as usize;
            let size = word(&header[13..]) as usize;
            let expected = word(&header[17..]);
            if encoded == 0 || size == 0 {
                return if encoded == 0 && size == 0 && method == RAW && expected == 0 && after.is_empty() {
                    Ok(output)
                } else {
                    Err(corrupt())
                };
            }
            if size > ceiling || !matches!(method, RAW | COMPRESSED) {
                return Err(corrupt());
            }
            if (method == RAW && encoded != size) || (method == COMPRESSED && encoded >= size) {
                return Err(corrupt());
            }
            let end = output
                .len()
                .checked_add(size)
                .filter(|&n| n <= limit)
                .ok_or(WorldDiskError::InflatedLimit)?;
            let (payload, next) = after.split_at_checked(encoded).ok_or_else(corrupt)?;
            let start = output.len();
            if end > output.capacity() {
                let capacity = end.max(output.capacity().saturating_mul(2)).min(limit);
                output.reserve_exact(capacity - start);
            }
            if method == RAW {
                output.extend_from_slice(payload);
            } else {
                decode_block(payload, &mut output, start, end).ok_or_else(corrupt)?;
            }
            if checksum(&output[start..end]) != expected {
                return Err(corrupt());
            }
            input = next;
        }
    }

    fn decode_block(mut input: &[u8], output: &mut Vec<u8>, start: usize, end: usize) -> Option<()> {
        loop {
            let (&token, rest) = input.split_first()?;
            input = rest;
            let literals = length(usize::from(token >> 4), &mut input)?;
            if literals > end - output.len() {
                return None;
            }
            let (bytes, after) = input.split_at_checked(literals)?;
            output.extend_from_slice(bytes);
            if after.is_empty() {
                return (output.len() == end).then_some(());
            }
            let (offset, rest) = after.split_at_checked(2)?;
            let distance = usize::from(u16::from_le_bytes(offset.try_into().ok()?));
            if distance == 0 || distance > output.len() - start {
                return None;
            }
            input = rest;
            let count = length(usize::from(token & 0x0f), &mut input)?.checked_add(4)?;
            if count > end - output.len() {
                return None;
            }
            let source = output.len() - distance;
            let target = output.len() + count;
            // extend_from_within handles the non-overlapping first part. The
            // expanding available source duplicates overlapping LZ4 runs too.
            while output.len() < target {
                let copy = (output.len() - source).min(target - output.len());
                output.extend_from_within(source..source + copy);
            }
        }
    }

    fn length(short: usize, input: &mut &[u8]) -> Option<usize> {
        let mut total = short;
        if short == 15 {
            loop {
                let (&n, rest) = input.split_first()?;
                *input = rest;
                total = total.checked_add(usize::from(n))?;
                if n != 255 {
                    break;
                }
            }
        }
        Some(total)
    }

    fn word(bytes: &[u8]) -> u32 {
        u32::from_le_bytes(bytes[..4].try_into().expect("four LZ4 bytes"))
    }

    // XXH32 seeded and masked exactly like lz4-java's StreamingXXHash32.asChecksum().
    pub(super) fn checksum(mut bytes: &[u8]) -> u32 {
        const SEED: u32 = 0x9747_b28c;
        const P1: u32 = 0x9e37_79b1;
        const P2: u32 = 0x85eb_ca77;
        const P3: u32 = 0xc2b2_ae3d;
        const P4: u32 = 0x27d4_eb2f;
        const P5: u32 = 0x1656_67b1;
        let len = bytes.len() as u32;
        let mut hash = if bytes.len() >= 16 {
            let mut v = [
                SEED.wrapping_add(P1).wrapping_add(P2),
                SEED.wrapping_add(P2),
                SEED,
                SEED.wrapping_sub(P1),
            ];
            while let Some((stripe, rest)) = bytes.split_at_checked(16) {
                for (i, accumulator) in v.iter_mut().enumerate() {
                    *accumulator = accumulator
                        .wrapping_add(word(&stripe[i * 4..]).wrapping_mul(P2))
                        .rotate_left(13)
                        .wrapping_mul(P1);
                }
                bytes = rest;
            }
            [1, 7, 12, 18]
                .into_iter()
                .zip(v)
                .fold(0u32, |sum, (rotate, n)| sum.wrapping_add(n.rotate_left(rotate)))
        } else {
            SEED.wrapping_add(P5)
        };
        hash = hash.wrapping_add(len);
        while let Some((lane, rest)) = bytes.split_at_checked(4) {
            hash = hash
                .wrapping_add(word(lane).wrapping_mul(P3))
                .rotate_left(17)
                .wrapping_mul(P4);
            bytes = rest;
        }
        for &byte in bytes {
            hash = hash
                .wrapping_add(u32::from(byte).wrapping_mul(P5))
                .rotate_left(11)
                .wrapping_mul(P1);
        }
        hash = (hash ^ (hash >> 15)).wrapping_mul(P2);
        hash = (hash ^ (hash >> 13)).wrapping_mul(P3);
        (hash ^ (hash >> 16)) & 0x0fff_ffff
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

    #[test]
    fn checkpoint_pair_lease_fences_both_cooperating_writers_until_drop() {
        let f = Fixture::new();
        let mut disk = f.open();
        let gate = CheckpointPairGate::default();
        assert!(gate.try_pair(&disk, POS, 12, biome()).unwrap().is_none());

        // Missing observations release immediately; normally independent writers
        // can overlap, but either of them refuses the exclusive pair claim.
        let terrain = gate.try_writer(CheckpointWriter::Terrain).unwrap();
        let player = gate.try_writer(CheckpointWriter::Player).unwrap();
        assert!(gate.try_writer(CheckpointWriter::Terrain).is_none());
        assert!(gate.try_pair(&disk, POS, 12, biome()).unwrap().is_none());
        drop(terrain);
        assert!(gate.try_pair(&disk, POS, 12, biome()).unwrap().is_none());
        drop(player);

        let mut chunk = fresh();
        disk.save_chunk(&mut chunk).unwrap();
        let mut saved = PlayerData::new(
            12,
            [0.0, 64.0, 0.0],
            [0.0, 0.0],
            GameMode::Survival,
            Dimension::Overworld.key(),
        );
        disk.save_player(&saved).unwrap();
        let pair = gate.try_pair(&disk, POS, 12, biome()).unwrap().unwrap();
        let refused = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    gate.try_writer(CheckpointWriter::Terrain).is_none()
                        && gate.try_writer(CheckpointWriter::Player).is_none()
                })
                .join()
                .unwrap()
        });
        assert!(refused);
        assert!(pair.still_current(&disk, biome()).unwrap());
        assert!(gate.try_pair(&disk, POS, 12, biome()).unwrap().is_none());
        drop(pair); // Cancel before publication.

        let player = gate.try_writer(CheckpointWriter::Player).unwrap();
        saved.rotation[0] = 45.0;
        disk.save_player(&saved).unwrap();
        drop(player);
        let pair = gate.try_pair(&disk, POS, 12, biome()).unwrap().unwrap();
        assert!(pair.still_current(&disk, biome()).unwrap());
    }

    #[test]
    fn checkpoint_pair_preflight_refuses_each_independent_stale_record() {
        let changed = BlockPos::new(POS.x * 16 + 1, MIN_Y + 2, POS.z * 16 + 1);
        for terrain_first in [true, false] {
            let f = Fixture::new();
            let mut disk = f.open();
            let (region, path) = f.region(POS);
            assert_eq!(region, RegionPos::from_chunk(POS));
            let (other, other_path) = f.region(ChunkPos::new(0, 0));
            assert_ne!(other, region);
            assert!(disk.observe_checkpoint_pair(POS, 12, biome()).unwrap().is_none());

            let mut chunk = fresh();
            disk.save_chunk(&mut chunk).unwrap();
            assert!(disk.observe_checkpoint_pair(POS, 12, biome()).unwrap().is_none());
            let mut player = PlayerData::new(
                12,
                [f64::from(changed.x), f64::from(changed.y), f64::from(changed.z)],
                [0.0, 0.0],
                GameMode::Survival,
                Dimension::Overworld.key(),
            );
            disk.save_player(&player).unwrap();
            let old = disk.observe_checkpoint_pair(POS, 12, biome()).unwrap().unwrap();
            assert!(disk.checkpoint_pair_still_current(&old, biome()).unwrap());
            assert!(
                !Fixture::new()
                    .open()
                    .checkpoint_pair_still_current(&old, biome())
                    .unwrap()
            );
            assert!(
                !WorldDisk::open_in_dimension(&f.0, Dimension::Nether)
                    .unwrap()
                    .checkpoint_pair_still_current(&old, biome())
                    .unwrap()
            );

            player.rotation[0] = 45.0;
            assert_eq!(chunk.edit_block(changed, stone()), Some(BlockState::AIR));
            if terrain_first {
                disk.save_chunk(&mut chunk).unwrap();
            } else {
                disk.save_player(&player).unwrap();
            }
            drop(disk);
            let mut disk = f.open();
            let player_path =
                f.0.join("playerdata")
                    .join(format!("{}.dat", crate::profile::uuid_string(12)));
            let physical = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
            assert!(!disk.checkpoint_pair_still_current(&old, biome()).unwrap());
            assert_eq!(
                physical,
                (fs::read(&path).unwrap(), fs::read(&player_path).unwrap())
            );
            assert!(!other_path.exists());
            if terrain_first {
                disk.save_player(&player).unwrap();
            } else {
                disk.save_chunk(&mut chunk).unwrap();
            }
            let new = disk.observe_checkpoint_pair(POS, 12, biome()).unwrap().unwrap();
            assert!(disk.checkpoint_pair_still_current(&new, biome()).unwrap());
            assert!(!disk.checkpoint_pair_still_current(&old, biome()).unwrap());
        }
    }

    #[test]
    fn paired_descriptor_classifies_decoded_records_after_each_disk_cut() {
        use super::super::pair_checkpoint_recovery::{
            CheckpointDescriptor, CheckpointWorldId, PairIdentity, PairImages, PairState, PlayerImage,
            RetainedPairAfterimages, TerrainImage,
        };

        let uuid = 12;
        let key = PairIdentity {
            dimension: Dimension::Overworld,
            chunk: POS,
            player: uuid,
        };
        let owner = CheckpointWorldId::from_registered_bytes([1; 32]).unwrap();
        let changed = BlockPos::new(POS.x * 16 + 1, MIN_Y + 2, POS.z * 16 + 1);
        let saved = PlayerData::new(
            uuid,
            [f64::from(changed.x), f64::from(changed.y), f64::from(changed.z)],
            [0.0, 0.0],
            GameMode::Survival,
            key.dimension.key(),
        );
        let mut updated = saved.clone();
        updated.rotation[0] = 45.0;
        let fixture_images = |disk: &WorldDisk| {
            let (raw, revision) = disk.read_chunk_image(POS, true).unwrap().unwrap();
            assert!(!revision.external);
            let doc =
                ChunkNbt::decode_in_dimension(&raw, POS, MIN_Y, HEIGHT, biome(), key.dimension).unwrap();
            assert!(doc.permits_terrain_edit());
            let (profile, bytes) = PlayerData::load_with_image(&disk.root.join("playerdata"), uuid)
                .unwrap()
                .unwrap();
            assert!(profile.inventory_supported());
            assert_eq!(profile.dimension, key.dimension.key());
            (TerrainImage::digest(&raw), PlayerImage::digest(&bytes))
        };

        // Produce every endpoint with the real storage codecs, before framing
        // the descriptor. Only the isolated fixture paths below are written.
        let source = Fixture::new();
        let mut disk = source.open();
        let mut chunk = fresh();
        disk.save_chunk(&mut chunk).unwrap();
        disk.save_player(&saved).unwrap();
        let before = fixture_images(&disk);
        assert_eq!(chunk.edit_block(changed, stone()), Some(BlockState::AIR));
        disk.save_chunk(&mut chunk).unwrap();
        disk.save_player(&updated).unwrap();
        let after = fixture_images(&disk);
        let pair = PairImages::new((before.0, after.0), (before.1, after.1)).unwrap();
        let frame = CheckpointDescriptor::new(owner, key, pair).encode();
        let (after_terrain, _) = disk.read_chunk_image(POS, true).unwrap().unwrap();
        let (_, after_player) = PlayerData::load_with_image(&disk.root.join("playerdata"), uuid)
            .unwrap()
            .unwrap();
        let descriptor = CheckpointDescriptor::decode(&frame, owner).ok().unwrap();
        let retained_frame =
            RetainedPairAfterimages::validate(&descriptor, &after_terrain, &after_player, biome())
                .ok()
                .unwrap()
                .encode_frame();

        for terrain_first in [true, false] {
            let fixture = Fixture::new();
            let (_, path) = fixture.region(POS);
            let player_path = fixture
                .0
                .join("playerdata")
                .join(format!("{}.dat", crate::profile::uuid_string(uuid)));
            let mut disk = fixture.open();
            let mut chunk = fresh();
            disk.save_chunk(&mut chunk).unwrap();
            disk.save_player(&saved).unwrap();
            drop(disk);

            let inspect = |state| {
                let physical = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
                let reopened = fixture.open();
                let descriptor = CheckpointDescriptor::decode(&frame, owner).ok().unwrap();
                let (terrain, player) = fixture_images(&reopened);
                assert_eq!(
                    descriptor.classify(owner, key, Some(terrain), Some(player)),
                    state
                );
                assert_eq!(
                    physical,
                    (fs::read(&path).unwrap(), fs::read(&player_path).unwrap())
                );
            };
            inspect(PairState::Before);

            let mut disk = fixture.open();
            assert_eq!(chunk.edit_block(changed, stone()), Some(BlockState::AIR));
            if terrain_first {
                disk.save_chunk(&mut chunk).unwrap();
            } else {
                disk.save_player(&updated).unwrap();
            }
            drop(disk);
            inspect(if terrain_first {
                PairState::TerrainOnly
            } else {
                PairState::PlayerOnly
            });

            let held_after_first_side = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
            let gate = CheckpointPairGate::default();
            // The disk root is canonical even when the OS temp directory is
            // an alias or uses a non-verbatim spelling. Capture once before
            // replay; do not make admission depend on re-resolving a path.
            let trusted_root = fixture.open().root().to_owned();
            // Owned fixture oracle only: the caller holds this root exclusively
            // and explicitly withholds permission at an unconfirmed cut. A
            // caller-provided bool is not a real durability witness.
            let replay = |disk: &mut WorldDisk, confirmed: bool| -> Result<bool, WorldDiskError> {
                if !confirmed || disk.root() != trusted_root.as_path() || disk.dimension != key.dimension {
                    return Ok(false);
                }
                let Some(lease) = gate.try_pair(disk, POS, uuid, biome())? else {
                    return Ok(false);
                };
                let (terrain, player) = fixture_images(disk);
                let state = descriptor.classify(owner, key, Some(terrain), Some(player));
                if !matches!(state, PairState::TerrainOnly | PairState::PlayerOnly)
                    || !lease.still_current(disk, biome())?
                {
                    return Ok(false);
                }
                let Ok(retained) = RetainedPairAfterimages::decode_frame(&retained_frame, owner, biome())
                else {
                    return Ok(false);
                };
                let (terrain_after, player_after) = retained.decoded_images();
                if state == PairState::TerrainOnly {
                    let profile = PlayerData::decode(player_after)?;
                    if profile.encode()? != player_after {
                        return Ok(false);
                    }
                    disk.save_player(&profile)?;
                } else {
                    let Some((_, revision)) = disk.read_chunk_image(POS, false)? else {
                        return Ok(false);
                    };
                    let document = ChunkNbt::decode_in_dimension(
                        terrain_after,
                        POS,
                        MIN_Y,
                        HEIGHT,
                        biome(),
                        key.dimension,
                    )?;
                    if document.encode()? != terrain_after {
                        return Ok(false);
                    }
                    disk.save_chunk(&mut StoredChunk {
                        document,
                        revision: Some(revision),
                    })?;
                }
                Ok(true)
            };

            let mut disk = fixture.open();
            let held = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
            assert!(!replay(&mut disk, false).unwrap());
            // Give an independently owned root the same exact mixed pair:
            // content equality must not bypass the fixture's root check.
            let foreign = Fixture::new();
            let (_, foreign_region) = foreign.region(POS);
            let foreign_player = foreign
                .0
                .join("playerdata")
                .join(format!("{}.dat", crate::profile::uuid_string(uuid),));
            fs::create_dir_all(foreign_region.parent().unwrap()).unwrap();
            fs::create_dir(foreign_player.parent().unwrap()).unwrap();
            fs::write(&foreign_region, &held.0).unwrap();
            fs::write(&foreign_player, &held.1).unwrap();
            let mut foreign_disk = foreign.open();
            assert!(fixture_images(&foreign_disk) == fixture_images(&disk));
            assert!(!replay(&mut foreign_disk, true).unwrap());
            assert_eq!(fs::read(&foreign_region).unwrap(), held.0);
            assert_eq!(fs::read(&foreign_player).unwrap(), held.1);
            assert_eq!(held, (fs::read(&path).unwrap(), fs::read(&player_path).unwrap()));
            assert!(replay(&mut disk, true).unwrap());
            drop(disk);
            inspect(PairState::After);
            let held = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
            if terrain_first {
                assert_eq!(fs::read(&path).unwrap(), held_after_first_side.0);
            } else {
                assert_eq!(fs::read(&player_path).unwrap(), held_after_first_side.1);
            }
            let mut disk = fixture.open();
            assert!(!replay(&mut disk, true).unwrap());
            assert_eq!(held, (fs::read(&path).unwrap(), fs::read(&player_path).unwrap()));
            let mut third = saved.clone();
            third.rotation[0] = 90.0;
            disk.save_player(&third).unwrap();
            drop(disk);
            inspect(PairState::Unrecognized);
            let mut disk = fixture.open();
            let held = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
            assert!(!replay(&mut disk, true).unwrap());
            assert_eq!(held, (fs::read(&path).unwrap(), fs::read(&player_path).unwrap()));
            // Leave an otherwise valid third terrain image and the exact
            // before-profile. The retained afterimages are still valid, but
            // replay may not repair a record outside the framed endpoints.
            disk.save_player(&saved).unwrap();
            let mut third_terrain = disk.load_chunk(POS, MIN_Y, HEIGHT, biome()).unwrap().unwrap();
            let dirt = BlockState::default_of("dirt").unwrap();
            assert_eq!(third_terrain.edit_block(changed, dirt), Some(stone()));
            disk.save_chunk(&mut third_terrain).unwrap();
            drop(disk);
            inspect(PairState::Unrecognized);
            let mut disk = fixture.open();
            let held = (fs::read(&path).unwrap(), fs::read(&player_path).unwrap());
            assert!(!replay(&mut disk, true).unwrap());
            assert_eq!(held, (fs::read(&path).unwrap(), fs::read(&player_path).unwrap()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn missing_region_slot_stays_unpublished_when_parent_fence_fails() {
        let f = Fixture::new();
        let dim = Dimension::Nether;
        let mut disk = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
        let root = disk.root().to_owned();
        let dimension_dir = root.join("DIM-1");
        let region_dir = dimension_dir.join("region");
        let path = region_dir.join(RegionPos::from_chunk(POS).file_name());
        let parents = [region_dir, dimension_dir, root];
        let b = biome_by_name("nether_wastes").unwrap();
        let make = |pos| StoredChunk::new(Chunk::new_in_dimension(pos, dim.min_y(), dim.height(), b, dim));
        let reread = |disk: &mut WorldDisk, pos| disk.load_chunk(pos, dim.min_y(), dim.height(), b).unwrap();
        let mut first = make(POS);
        assert!(
            first
                .edit_block(BlockPos::new(POS.x * 16, 8, POS.z * 16), stone())
                .is_some()
        );
        // The second failure must run even though the first open already created the filename.
        for fail in [0, 2] {
            let mut dirs = Vec::new();
            let result = disk.save_chunk_with_parent_fence(&mut first, |dir| {
                dirs.push(dir.to_owned());
                if dirs.len() - 1 == fail {
                    Err(io::Error::other("injected directory sync failure"))
                } else {
                    Ok(())
                }
            });
            assert!(
                matches!(result, Err(WorldDiskError::Io(e)) if e.to_string() == "injected directory sync failure")
            );
            assert_eq!(dirs, parents[..=fail]);
            assert!(first.revision.is_none() && reread(&mut disk, POS).is_none());
        }
        disk.save_chunk(&mut first).unwrap();
        let first_revision = first.revision;
        assert!(first_revision.is_some());
        let reopened = reread(&mut disk, POS).unwrap();
        assert_eq!(reopened.revision, first_revision);
        assert_eq!(reopened.chunk().block(0, 8, 0), stone());
        let before = fs::read(&path).unwrap();

        let next = ChunkPos { z: POS.z + 1, ..POS };
        assert_eq!(RegionPos::from_chunk(POS), RegionPos::from_chunk(next));
        let mut pending = make(next);
        assert!(
            disk.save_chunk_with_parent_fence(&mut pending, |_| Err(io::Error::other(
                "injected neighbor fence failure"
            )))
            .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(reread(&mut disk, POS).unwrap().revision, first_revision);
        assert!(pending.revision.is_none() && reread(&mut disk, next).is_none());

        // An identical committed revision bypasses the fence, without rewriting the file.
        disk.save_chunk_with_parent_fence(&mut first, |_| {
            panic!("no directory fence for an unchanged record")
        })
        .unwrap();
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[cfg(any(unix, windows))]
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
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_end_gateways_survive_neighbor_checkpoint_without_adopting_nonexact_link() {
        let f = Fixture::new();
        let dim = Dimension::End;
        let min = dim.min_y();
        let height = dim.height();
        let end_biome = biome_by_name("the_end").unwrap();
        let region = RegionPos::from_chunk(POS);
        let region_dir = f.0.join("DIM1/region");
        fs::create_dir_all(&region_dir).unwrap();
        let path = region_dir.join(region.file_name());
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/EndGatewayInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let image = f.0.join("end-terrain.nbt");
        let run_java = |operation: &str| {
            let out = std::process::Command::new(&java)
                .current_dir(&f.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(&path)
                .arg(&image)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };

        // These are the known cells in the disposable Java fixture at chunk (-33, 7).
        let exact = BlockPos::new(POS.x * 16 + 3, 64, POS.z * 16 + 5);
        let non_exact = BlockPos::new(POS.x * 16 + 11, 70, POS.z * 16 + 12);
        let exact_exit = BlockPos::new(-1337, 70, 1024);
        let gateway = BlockState::parse("end_gateway").unwrap();
        let mut terrain = Chunk::new_in_dimension(POS, min, height, end_biome, dim);
        for at in [exact, non_exact] {
            terrain.set_block(at.x, at.y, at.z, gateway).unwrap();
        }
        fs::write(&image, ChunkNbt::from_chunk(terrain).encode().unwrap()).unwrap();
        run_java("write");
        let original = fs::read(&path).unwrap();
        let record = RegionFile::open(&path, region)
            .unwrap()
            .read_chunk(POS)
            .unwrap()
            .unwrap();

        let mut disk = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
        let mut saved = disk.load_chunk(POS, min, height, end_biome).unwrap().unwrap();
        assert_eq!(saved.end_gateway_exit(exact), Some(exact_exit));
        assert_eq!(saved.end_gateway_exit(non_exact), None);
        assert_eq!(
            saved.chunk().block(non_exact.x, non_exact.y, non_exact.z),
            gateway
        );
        assert!(!saved.permits_terrain_edit());
        assert_eq!(saved.edit_block(exact, BlockState::AIR), None);
        assert_eq!(saved.edit_block(non_exact, BlockState::AIR), None);
        disk.save_chunk(&mut saved).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);

        let next = ChunkPos::new(POS.x, POS.z + 1);
        assert_eq!(RegionPos::from_chunk(next), region);
        let mut other = StoredChunk::new(Chunk::new_in_dimension(next, min, height, end_biome, dim));
        assert_eq!(
            other.edit_block(BlockPos::new(next.x * 16, 5, next.z * 16), stone()),
            Some(BlockState::AIR)
        );
        disk.save_chunk(&mut other).unwrap();
        drop(disk);

        let mut container = RegionFile::open(&path, region).unwrap();
        assert_eq!(container.read_chunk(POS).unwrap(), Some(record));
        assert!(container.read_chunk(next).unwrap().is_some());
        drop(container);
        run_java("verify");
        let mut disk = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
        let gateway_holder = disk.load_chunk(POS, min, height, end_biome).unwrap().unwrap();
        assert_eq!(gateway_holder.end_gateway_exit(exact), Some(exact_exit));
        assert_eq!(gateway_holder.end_gateway_exit(non_exact), None);
        let other = disk.load_chunk(next, min, height, end_biome).unwrap().unwrap();
        assert_eq!(other.chunk().block(0, 5, 0), stone());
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
    fn managed_disk_rejects_non_native_chunk_envelopes_before_creating_region() {
        let f = Fixture::new();
        let dim = Dimension::Nether;
        let mut disk = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
        for (min_y, height) in [
            (dim.min_y(), dim.logical_height()),
            (dim.min_y() + 16, dim.height()),
        ] {
            let mut chunk = StoredChunk::new(Chunk::new_in_dimension(POS, min_y, height, biome(), dim));
            assert!(matches!(
                disk.save_chunk(&mut chunk),
                Err(WorldDiskError::WrongGeometry { dimension, min_y: bad_y, height: bad_height })
                    if dimension == dim && (bad_y, bad_height) == (min_y, height)
            ));
            assert!(chunk.revision.is_none());
            assert!(!f.0.join("DIM-1").exists());
        }

        let mut native = Chunk::new_in_dimension(POS, dim.min_y(), dim.height(), biome(), dim);
        let y = dim.min_y() + dim.height() as i32 - 1;
        native.set_block(0, y, 0, stone());
        disk.save_chunk(&mut StoredChunk::new(native)).unwrap();
        drop(disk);
        let mut reopened = WorldDisk::open_in_dimension(&f.0, dim).unwrap();
        let saved = reopened
            .load_chunk(POS, dim.min_y(), dim.height(), biome())
            .unwrap()
            .unwrap();
        assert_eq!(saved.chunk().block(0, y, 0), stone());
        assert!(!saved.chunk().has_skylight());
    }

    #[test]
    fn managed_disk_matches_vanilla_import_bounds_without_creating_outside_regions() {
        let f = Fixture::new();
        let mut disk = f.open();
        for pos in [
            ChunkPos::new(1_875_000, 0),
            ChunkPos::new(0, -1_875_001),
            ChunkPos::new(i32::MIN, i32::MAX),
        ] {
            assert!(matches!(disk.load_chunk(pos, MIN_Y, HEIGHT, biome()),
                Err(WorldDiskError::OutsidePlayableTerrain(got)) if got == pos));
            let mut chunk = StoredChunk::new(Chunk::new(pos, MIN_Y, HEIGHT, biome()));
            assert!(matches!(disk.save_chunk(&mut chunk),
                Err(WorldDiskError::OutsidePlayableTerrain(got)) if got == pos));
            assert!(chunk.revision.is_none());
            assert!(!f.0.join("region").exists());
        }

        let edge = ChunkPos::new(-1_875_000, 1_874_999);
        let mut chunk = StoredChunk::new(Chunk::new(edge, MIN_Y, HEIGHT, biome()));
        disk.save_chunk(&mut chunk).unwrap();
        drop(disk);
        let mut disk = f.open();
        let saved = disk.load_chunk(edge, MIN_Y, HEIGHT, biome()).unwrap().unwrap();
        assert_eq!(saved.chunk().pos(), edge);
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
    fn retained_chest_durable_read_refuses_record_changed_during_fence() {
        use morecore_nbt::{List, ReadLimits, read_named, write_named};
        use morecore_world::chest_nbt::{CHEST_SLOTS, write_plain_chest};

        let f = Fixture::new();
        let mut disk = f.open();
        let (region, path) = f.region(POS);
        let pos = BlockPos::new(POS.x * 16 + 4, 70, POS.z * 16 + 5);
        let mut terrain = Chunk::new(POS, MIN_Y, HEIGHT, biome());
        terrain.set_block(pos.x, pos.y, pos.z, BlockState::default_of("chest").unwrap());
        let serialized = ChunkNbt::from_chunk(terrain).encode().unwrap();
        let (_, mut template) = read_named(&mut serialized.as_slice(), ReadLimits::default()).unwrap();
        template.insert(
            "block_entities",
            List::Compound(vec![write_plain_chest(pos, &[None; CHEST_SLOTS]).unwrap()]),
        );
        let mut original = Vec::new();
        let mut foreign = Vec::new();
        write_named(&mut original, "Original", &template).unwrap();
        write_named(&mut foreign, "Foreign", &template).unwrap();
        let mut writer = RegionFile::open_or_create(&path, region).unwrap();
        writer
            .write_chunk(POS, Compression::Uncompressed, 1, &original)
            .unwrap();
        let mut published = None;

        let result = disk.read_retained_chest_image_with_fence(pos, MIN_Y, HEIGHT, biome(), |named| {
            assert_eq!(fs::canonicalize(named)?, fs::canonicalize(&path)?);
            writer.write_chunk(POS, Compression::Uncompressed, 2, &foreign)?;
            fs::OpenOptions::new().write(true).open(named)?.sync_all()?;
            published = Some(fs::read(named)?);
            Ok(())
        });
        assert!(matches!(result, Err(WorldDiskError::StaleChunk(chunk)) if chunk == POS));
        assert_eq!(fs::read(&path).unwrap(), published.unwrap());
        assert_eq!(
            disk.read_retained_chest_image(pos, MIN_Y, HEIGHT, biome())
                .unwrap(),
            foreign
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

    #[cfg(unix)]
    #[test]
    fn new_region_save_refuses_replaced_path_after_parent_fence() {
        let f = Fixture::new();
        let (_, path) = f.region(POS);
        let detached = f.0.join("detached-region.mca");
        let mut disk = f.open();
        let mut pending = fresh();
        pending.chunk_mut().set_block(0, -63, 1, stone());
        let mut original = None;
        let result = disk.save_chunk_with_parent_fence(&mut pending, |_| {
            if original.is_none() {
                fs::rename(&path, &detached)?;
                let bytes = fs::read(&detached)?;
                fs::write(&path, &bytes)?;
                original = Some(bytes);
            }
            Ok(())
        });
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("Anvil path no longer names the open region")
        );
        let original = original.unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(&detached).unwrap(), original);
        assert!(pending.revision.is_none());

        // With a stable path a retry publishes normally on the currently named file.
        disk.save_chunk(&mut pending).unwrap();
        assert_eq!(
            load(&mut disk).unwrap().unwrap().chunk().block(0, -63, 1),
            stone()
        );
        assert_eq!(fs::read(&detached).unwrap(), original);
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
    fn java_lz4_stream_matches_official_block_library_and_rejects_bad_envelopes() {
        // Generated with at.yawk.lz4:lz4-java:1.8.1 LZ4BlockOutputStream, 64 byte blocks.
        // Two compressed blocks, one raw block, and a terminal block.
        const MIXED: &str = concat!(
            "4c5a34426c6f636b200d00000040000000e650a70b3f616263030025506361626361",
            "4c5a34426c6f636b200d000000400000006ec1ec053f626361030025506162636162",
            "4c5a34426c6f636b101d0000001d00000027413e09808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c",
            "4c5a34426c6f636b10000000000000000000000000",
        );
        let encoded = MIXED
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>();
        let plain = (0..157u8)
            .map(|i| if i < 128 { b'a' + (i % 3) } else { i })
            .collect::<Vec<_>>();
        assert_eq!(
            inflate_with_limit(Compression::Lz4, encoded.clone(), plain.len()).unwrap(),
            plain
        );
        assert!(matches!(
            inflate_with_limit(Compression::Lz4, encoded.clone(), plain.len() - 1),
            Err(WorldDiskError::InflatedLimit)
        ));
        let corrupt = |bytes| {
            assert!(matches!(
                inflate(Compression::Lz4, bytes),
                Err(WorldDiskError::CorruptCompression(Compression::Lz4))
            ))
        };
        for n in 0..encoded.len() {
            corrupt(encoded[..n].to_vec());
        }
        let mut trailing = encoded.clone();
        trailing.push(0);
        corrupt(trailing);
        for at in [8, 17, 25] {
            // method, checksum, match offset
            let mut altered = encoded.clone();
            altered[at] ^= 0x80;
            corrupt(altered);
        }
    }

    #[test]
    fn lz4_anvil_region_reopens_and_preserves_a_neighbor_when_edited() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut raw = fresh();
        raw.edit_block(BlockPos::new(POS.x * 16, -63, POS.z * 16 + 1), stone())
            .unwrap();
        let nbt = raw.document.encode().unwrap();
        assert!(!nbt.is_empty());
        // Valid raw LZ4 blocks also occur when Java cannot reduce a block's size.
        let mut encoded = Vec::new();
        for piece in nbt.chunks(1024) {
            let size = (piece.len() as u32).to_le_bytes();
            encoded.extend_from_slice(b"LZ4Block\x10");
            encoded.extend_from_slice(&size);
            encoded.extend_from_slice(&size);
            encoded.extend_from_slice(&java_lz4::checksum(piece).to_le_bytes());
            encoded.extend_from_slice(piece);
        }
        encoded.extend_from_slice(b"LZ4Block\x10");
        encoded.extend_from_slice(&[0; 12]);
        let neighbor = ChunkPos::new(POS.x - 1, POS.z);
        let mut handle = RegionFile::open_or_create(&path, region).unwrap();
        handle.write_chunk(POS, Compression::Lz4, 10, &encoded).unwrap();
        handle
            .write_chunk(neighbor, Compression::Uncompressed, 11, b"unchanged neighbor")
            .unwrap();
        let before = handle.read_chunk(neighbor).unwrap().unwrap();
        drop(handle);

        let mut disk = f.open();
        let mut loaded = load(&mut disk).unwrap().unwrap();
        assert_eq!(loaded.chunk().block(0, -63, 1), stone());
        let target = BlockPos::new(POS.x * 16, -63, POS.z * 16 + 1);
        assert_eq!(loaded.edit_block(target, BlockState::AIR), Some(stone()));
        disk.save_chunk(&mut loaded).unwrap();
        let mut handle = RegionFile::open(&path, region).unwrap();
        assert_eq!(
            handle.read_chunk(POS).unwrap().unwrap().compression,
            Compression::Zlib
        );
        assert_eq!(handle.read_chunk(neighbor).unwrap(), Some(before));
        assert_eq!(
            load(&mut disk).unwrap().unwrap().chunk().block(0, -63, 1),
            BlockState::AIR
        );
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_chest_items_survive_guarded_checkpoint_with_opaque_sibling() {
        use morecore_nbt::{List, ReadLimits, Tag, read_named};

        let f = Fixture::new();
        let (_, path) = f.region(POS);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/RegionFileInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let input = f.0.join("terrain.nbt");
        let native = |operation: &str| {
            let out = std::process::Command::new(&java)
                .current_dir(&f.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(&path)
                .arg(POS.x.to_string())
                .arg(POS.z.to_string())
                .arg(&input)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let pos = |x| BlockPos::new(POS.x * 16 + x, 70, POS.z * 16 + 3);
        let chest = BlockState::parse("chest[facing=west,type=single]").unwrap();
        let mut terrain = Chunk::new(POS, MIN_Y, HEIGHT, biome());
        for cell in [pos(2), pos(10)] {
            terrain.set_block(cell.x, cell.y, cell.z, chest).unwrap();
        }
        fs::write(&input, ChunkNbt::from_chunk(terrain).encode().unwrap()).unwrap();
        native("write-chests");

        let selected = pos(2);
        let sibling = pos(10);
        let mut disk = f.open();
        let original = disk
            .read_retained_chest_image(selected, MIN_Y, HEIGHT, biome())
            .unwrap();
        let checksum = <[u8; 32]>::from(Sha256::digest(&original));
        let mut loaded = load(&mut disk).unwrap().unwrap();
        let expected = loaded.retained_plain_chest(selected).unwrap();
        assert!(loaded.retained_plain_chest(sibling).is_none());
        let stone_id = morecore_data::item_by_name("stone").unwrap();
        assert_eq!(expected[11], Some(ItemStack::new(stone_id, 5)));
        let mut updated = expected;
        updated[11] = Some(ItemStack::new(stone_id, 3));
        assert!(
            loaded
                .document
                .replace_retained_plain_chest(selected, &expected, &updated)
        );
        let serialized = loaded.document.encode().unwrap();
        disk.replace_retained_chest_image(selected, MIN_Y, HEIGHT, biome(), checksum, &serialized)
            .unwrap();
        let after = disk
            .read_retained_chest_image(selected, MIN_Y, HEIGHT, biome())
            .unwrap();
        assert_eq!(after, serialized);
        let without_selected_items = |image: &[u8]| {
            let mut source = image;
            let (_, mut root) = read_named(&mut source, ReadLimits::trusted()).unwrap();
            let Some(Tag::List(List::Compound(chests))) = root.get_mut("block_entities") else {
                panic!("expected native chest records");
            };
            chests[0].remove("Items").unwrap();
            root
        };
        assert_eq!(without_selected_items(&original), without_selected_items(&after));
        let checkpoint = fs::read(&path).unwrap();
        assert!(matches!(
            disk.replace_retained_chest_image(selected, MIN_Y, HEIGHT, biome(), checksum, &serialized),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(fs::read(&path).unwrap(), checkpoint);
        let reopened = load(&mut disk).unwrap().unwrap();
        assert_eq!(reopened.retained_plain_chest(selected), Some(updated));
        assert!(reopened.retained_plain_chest(sibling).is_none());
        drop(disk);
        native("verify-chests");
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_saved_ticks_survive_scoped_terrain_checkpoint() {
        use morecore_nbt::{ReadLimits, read_named};

        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/RegionFileInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let image = f.0.join("terrain.nbt");
        let run_java = |operation: &str| {
            let out = std::process::Command::new(&java)
                .current_dir(&f.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(&path)
                .arg(POS.x.to_string())
                .arg(POS.z.to_string())
                .arg(&image)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };

        let at = |x, z| BlockPos::new(POS.x * 16 + x, 68, POS.z * 16 + z);
        let block = at(2, 2);
        let fluid = at(6, 6);
        let distant = at(12, 12);
        let leaves = BlockState::parse("oak_leaves[distance=3,persistent=true]").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        let mut source = fresh();
        assert_eq!(source.edit_block(block, leaves), Some(BlockState::AIR));
        assert_eq!(source.edit_block(fluid, water), Some(BlockState::AIR));
        fs::write(&image, source.document.encode().unwrap()).unwrap();
        run_java("write-scheduled-ticks");
        let original = fs::read(&path).unwrap();

        let read_ticks = || {
            let record = RegionFile::open(&path, region)
                .unwrap()
                .read_chunk(POS)
                .unwrap()
                .unwrap();
            let ChunkPayload::Inline(data) = record.payload else {
                panic!("expected an inline native chunk");
            };
            let bytes = inflate(record.compression, data).unwrap();
            let (_, root) = read_named(&mut bytes.as_slice(), ReadLimits::trusted()).unwrap();
            (
                root.get("block_ticks").unwrap().clone(),
                root.get("fluid_ticks").unwrap().clone(),
            )
        };
        let original_ticks = read_ticks();
        let mut disk = f.open();
        let mut chunk = load(&mut disk).unwrap().unwrap();
        assert!(!chunk.permits_terrain_edit());
        for pos in [block, fluid] {
            for [dx, dy, dz] in [
                [0, 0, 0],
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ] {
                let protected = pos.offset(dx, dy, dz);
                assert!(chunk.blocks_neighbor_edits(protected));
                assert_eq!(chunk.edit_block(protected, stone()), None);
            }
        }
        disk.save_chunk(&mut chunk).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert!(chunk.can_edit_block(distant));
        assert_eq!(chunk.edit_block(distant, stone()), Some(BlockState::AIR));
        disk.save_chunk(&mut chunk).unwrap();
        drop(disk);

        let edited = fs::read(&path).unwrap();
        assert_ne!(edited, original);
        assert_eq!(read_ticks(), original_ticks);
        run_java("verify-scheduled-ticks");
        let mut reopened = f.open();
        let mut restored = load(&mut reopened).unwrap().unwrap();
        assert_eq!(restored.chunk().block(distant.x, distant.y, distant.z), stone());
        assert_eq!(restored.chunk().block(block.x, block.y, block.z), leaves);
        assert_eq!(restored.chunk().block(fluid.x, fluid.y, fluid.z), water);
        assert!(!restored.can_edit_block(block));
        assert!(!restored.can_edit_block(fluid));
        reopened.save_chunk(&mut restored).unwrap();
        assert_eq!(fs::read(&path).unwrap(), edited);
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_post_processing_is_exact_and_read_only_after_neighbor_checkpoint() {
        java_deferred_work_survives_checkpoint(false);
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_upgrade_data_is_exact_and_read_only_after_neighbor_checkpoint() {
        java_deferred_work_survives_checkpoint(true);
    }

    fn java_deferred_work_survives_checkpoint(upgrade: bool) {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/PostProcessingInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let image = f.0.join("terrain.nbt");
        let run_java = |operation: &str| {
            let output = std::process::Command::new(&java)
                .current_dir(&f.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(if upgrade {
                    format!("{operation}-upgrade")
                } else {
                    operation.into()
                })
                .arg(&path)
                .arg(POS.x.to_string())
                .arg(POS.z.to_string())
                .arg(&image)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        };
        let pos = |x, z| BlockPos::new(POS.x * 16 + x, 68, POS.z * 16 + z);
        let pending = pos(2, 6);
        let other = pos(15, 15);
        let water = BlockState::parse("water[level=0]").unwrap();
        let mut source = fresh();
        assert_eq!(source.edit_block(pending, water), Some(BlockState::AIR));
        fs::write(&image, source.document.encode().unwrap()).unwrap();
        run_java("write");
        let original = fs::read(&path).unwrap();
        let original_slot = || {
            let record = RegionFile::open(&path, region)
                .unwrap()
                .read_chunk(POS)
                .unwrap()
                .unwrap();
            (record.compression, record.payload, record.timestamp)
        };
        let expected = original_slot();
        let mut disk = f.open();
        let mut chunk = load(&mut disk).unwrap().unwrap();
        assert_eq!(chunk.chunk().block(pending.x, pending.y, pending.z), water);
        assert!(!chunk.permits_terrain_edit());
        for cell in [pending, other] {
            assert!(!chunk.can_edit_block(cell));
            assert_eq!(chunk.edit_block(cell, stone()), None);
        }
        disk.save_chunk(&mut chunk).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);

        let next = ChunkPos::new(POS.x, POS.z + 1);
        assert_eq!(RegionPos::from_chunk(next), region);
        let mut neighbor = StoredChunk::new(Chunk::new(next, -64, 384, biome()));
        let new_cell = BlockPos::new(next.x * 16 + 4, 68, next.z * 16 + 4);
        assert_eq!(neighbor.edit_block(new_cell, stone()), Some(BlockState::AIR));
        disk.save_chunk(&mut neighbor).unwrap();
        let reopened = disk.load_chunk(next, -64, 384, biome()).unwrap().unwrap();
        assert_eq!(
            reopened.chunk().block(new_cell.x, new_cell.y, new_cell.z),
            stone()
        );
        assert_ne!(fs::read(&path).unwrap(), original);
        assert_eq!(original_slot(), expected);
        drop(disk);
        run_java("verify");
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_structure_references_times_and_blending_survive_terrain_checkpoint() {
        use morecore_nbt::{List, ReadLimits, Tag, read_named};

        let f = Fixture::new();
        let pos = ChunkPos::new(-33, -7);
        let (region, path) = f.region(pos);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/StructureReferenceInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let image = f.0.join("terrain.nbt");
        let run_java = |operation: &str| {
            let output = std::process::Command::new(&java)
                .current_dir(&f.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(&path)
                .arg(pos.x.to_string())
                .arg(pos.z.to_string())
                .arg(&image)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        };
        let base = BlockPos::new(pos.x * 16 + 9, 56, pos.z * 16 + 13);
        let edit = BlockPos::new(base.x, 72, base.z);
        let rotate = BlockPos::new(base.x, 71, base.z);
        let log_x = BlockState::parse("oak_log[axis=x]").unwrap();
        let log_z = BlockState::parse("oak_log[axis=z]").unwrap();
        let andesite = BlockState::default_of("polished_andesite").unwrap();
        let mut terrain = Chunk::new(pos, MIN_Y, HEIGHT, biome());
        terrain.set_block(base.x, base.y, base.z, stone()).unwrap();
        terrain.set_block(rotate.x, rotate.y, rotate.z, log_x).unwrap();
        let desert = biome_by_name("desert").unwrap();
        let cherry = biome_by_name("cherry_grove").unwrap();
        terrain.set_biome(edit.x, edit.y, edit.z, desert);
        terrain.set_biome(edit.x + 4, edit.y, edit.z, cherry);
        fs::write(&image, ChunkNbt::from_chunk(terrain).encode().unwrap()).unwrap();
        run_java("write");
        let original = fs::read(&path).unwrap();
        let retained = || {
            let record = RegionFile::open(&path, region)
                .unwrap()
                .read_chunk(pos)
                .unwrap()
                .unwrap();
            let ChunkPayload::Inline(data) = record.payload else {
                panic!("expected inline fixture");
            };
            let data = inflate(record.compression, data).unwrap();
            let (_, root) = read_named(&mut data.as_slice(), ReadLimits::trusted()).unwrap();
            let Some(Tag::List(List::Compound(sections))) = root.get("sections") else {
                panic!("Java did not write the section list");
            };
            let biomes = sections
                .iter()
                .find(|section| section.get_i64("Y") == Some(i64::from(edit.y >> 4)))
                .unwrap()
                .get_compound("biomes")
                .unwrap();
            assert!(matches!(biomes.get("data"), Some(Tag::LongArray(words)) if words.len() == 2));
            (
                biomes.clone(),
                root.get("structures").unwrap().clone(),
                root.get("InhabitedTime").unwrap().clone(),
                root.get("LastUpdate").unwrap().clone(),
                root.get("blending_data").unwrap().clone(),
            )
        };
        let expected = retained();
        assert_eq!(expected.2, Tag::Long(4_294_967_795));
        assert_eq!(expected.3, Tag::Long(8_589_934_711));
        let mut disk = f.open();
        let mut saved = disk.load_chunk(pos, MIN_Y, HEIGHT, biome()).unwrap().unwrap();
        assert!(saved.permits_terrain_edit());
        disk.save_chunk(&mut saved).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(saved.edit_block(rotate, log_z), Some(log_x));
        assert_eq!(saved.edit_block(edit, andesite), Some(BlockState::AIR));
        disk.save_chunk(&mut saved).unwrap();
        drop(disk);
        assert_ne!(fs::read(&path).unwrap(), original);
        assert_eq!(retained(), expected);
        run_java("verify");
        let mut reopened = f.open();
        let terrain = reopened.load_chunk(pos, MIN_Y, HEIGHT, biome()).unwrap().unwrap();
        assert_eq!(terrain.chunk().block(base.x, base.y, base.z), stone());
        assert_eq!(terrain.chunk().block(edit.x, edit.y, edit.z), andesite);
        assert_eq!(terrain.chunk().block(rotate.x, rotate.y, rotate.z), log_z);
        assert_eq!(terrain.chunk().biome(edit.x, edit.y, edit.z), desert);
        assert_eq!(terrain.chunk().biome(edit.x + 4, edit.y, edit.z), cherry);
        assert_eq!(terrain.chunk().biome(edit.x - 4, edit.y, edit.z), biome());
    }

    #[test]
    #[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
    fn vanilla_lz4_chunk_loads_and_reopens_as_modified_zlib() {
        vanilla_chunk_recompression("write-lz4", Compression::Lz4);
    }

    #[test]
    #[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
    fn vanilla_gzip_chunk_loads_and_reopens_as_modified_zlib() {
        vanilla_chunk_recompression("write-gzip", Compression::Gzip);
    }

    #[test]
    #[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
    fn vanilla_uncompressed_chunk_loads_and_reopens_as_modified_zlib() {
        vanilla_chunk_recompression("write-none", Compression::Uncompressed);
    }

    #[test]
    fn uncompressed_checkpoint_retains_original_sectors_until_modified() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut original = fresh();
        let target = BlockPos::new(POS.x * 16, -63, POS.z * 16 + 1);
        assert!(original.edit_block(target, stone()).is_some());
        let image = original.document.encode().unwrap();
        let neighbor = ChunkPos::new(POS.x - 1, POS.z);
        let mut handle = RegionFile::open_or_create(&path, region).unwrap();
        handle
            .write_chunk(POS, Compression::Uncompressed, 42, &image)
            .unwrap();
        handle
            .write_chunk(neighbor, Compression::Uncompressed, 17, &image)
            .unwrap();
        let neighbor_before = handle.read_chunk(neighbor).unwrap().unwrap();
        drop(handle);

        let file_before = fs::read(&path).unwrap();
        let mut disk = f.open();
        let mut current = load(&mut disk).unwrap().unwrap();
        assert_eq!(current.chunk().block(0, -63, 1), stone());
        disk.save_chunk(&mut current).unwrap();
        assert_eq!(fs::read(&path).unwrap(), file_before);

        assert_eq!(current.edit_block(target, BlockState::AIR), Some(stone()));
        disk.save_chunk(&mut current).unwrap();
        drop(disk);
        let mut reopened = f.open();
        assert_eq!(
            load(&mut reopened).unwrap().unwrap().chunk().block(0, -63, 1),
            BlockState::AIR
        );
        let mut handle = RegionFile::open(&path, region).unwrap();
        assert_eq!(
            handle.read_chunk(POS).unwrap().unwrap().compression,
            Compression::Zlib
        );
        assert_eq!(handle.read_chunk(neighbor).unwrap(), Some(neighbor_before));
    }

    fn vanilla_chunk_recompression(write: &str, old_compression: Compression) {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/RegionFileInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let image = f.0.join("expected.nbt");
        let run = |operation: &str| {
            let output = std::process::Command::new(&java)
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(&path)
                .arg(POS.x.to_string())
                .arg(POS.z.to_string())
                .arg(&image)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "vanilla {operation} failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        };
        let mut original = fresh();
        let target = BlockPos::new(POS.x * 16, -63, POS.z * 16 + 1);
        original.edit_block(target, stone()).unwrap();
        fs::write(&image, original.document.encode().unwrap()).unwrap();
        run(write);
        let mut handle = RegionFile::open(&path, region).unwrap();
        assert_eq!(
            handle.read_chunk(POS).unwrap().unwrap().compression,
            old_compression
        );
        drop(handle);

        let mut disk = f.open();
        let mut chunk = load(&mut disk).unwrap().unwrap();
        assert_eq!(chunk.chunk().block(0, -63, 1), stone());
        let before = fs::read(&path).unwrap();
        disk.save_chunk(&mut chunk).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            before,
            "unchanged save replaced Java {old_compression:?}"
        );
        assert_eq!(chunk.edit_block(target, BlockState::AIR), Some(stone()));
        disk.save_chunk(&mut chunk).unwrap();
        let mut handle = RegionFile::open(&path, region).unwrap();
        assert_eq!(
            handle.read_chunk(POS).unwrap().unwrap().compression,
            Compression::Zlib
        );
        drop(handle);
        fs::write(&image, chunk.document.encode().unwrap()).unwrap();
        run("verify-nbt");
        assert_eq!(
            load(&mut disk).unwrap().unwrap().chunk().block(0, -63, 1),
            BlockState::AIR
        );
    }

    #[test]
    fn corrupt_and_unsupported_existing_records_are_not_missing() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        fs::write(&path, [1]).unwrap();
        let mut disk = f.open();
        assert!(
            matches!(load(&mut disk), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
        );
        assert!(
            matches!(disk.save_chunk(&mut fresh()), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
        );
        assert_eq!(fs::read(&path).unwrap(), [1]);
        fs::remove_file(&path).unwrap();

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
            Err(WorldDiskError::CorruptCompression(Compression::Lz4))
        ));
        region
            .write_chunk(POS, Compression::Custom, 0, &[0, 1, 2])
            .unwrap();
        assert!(matches!(
            load(&mut disk),
            Err(WorldDiskError::UnsupportedCompression(Compression::Custom))
        ));
        region
            .write_chunk(POS, Compression::Uncompressed, 0, &[0, 1, 2])
            .unwrap();
        assert!(matches!(load(&mut disk), Err(WorldDiskError::Chunk(_))));
    }

    #[test]
    fn external_chunk_read_refuses_marker_changed_while_reading_sidecar() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut writer = RegionFile::open_or_create(&path, region).unwrap();
        writer
            .write_chunk(POS, Compression::Uncompressed, 123, &[])
            .unwrap();
        drop(writer);
        let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let marker = 8192 + 4;
        file.seek(SeekFrom::Start(marker)).unwrap();
        file.write_all(&[0x80 | Compression::Uncompressed as u8]).unwrap();
        file.sync_all().unwrap();
        let sidecar = path.with_file_name(format!("c.{}.{}.mcc", POS.x, POS.z));
        fs::write(&sidecar, b"fixture sidecar").unwrap();
        let disk = f.open();
        assert_eq!(
            disk.read_chunk_image(POS, true).unwrap().unwrap().0,
            b"fixture sidecar"
        );
        let read = disk.read_chunk_image_with_sidecar(POS, true, |path| {
            let bytes = read_sidecar(path)?;
            file.seek(SeekFrom::Start(marker))?;
            file.write_all(&[Compression::Uncompressed as u8])?;
            file.sync_all()?;
            Ok(bytes)
        });
        assert!(matches!(read, Err(WorldDiskError::StaleChunk(pos)) if pos == POS));
        assert!(disk.read_chunk_image(POS, true).unwrap().unwrap().0.is_empty());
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
        assert_eq!(fs::read(&sidecar).unwrap(), &encoded[..size]);

        // External and inline records share the region header and sector allocator.
        // A legitimate neighboring save must not alter the external entry or sidecar.
        let previous_mca = fs::read(&path).unwrap();
        let previous_external = RegionFile::open(&path, region).unwrap().read_chunk(POS).unwrap();
        let neighbor = ChunkPos::new(POS.x, POS.z + 1);
        assert_eq!(RegionPos::from_chunk(neighbor), region);
        let mut inline = StoredChunk::new(Chunk::new(neighbor, MIN_Y, HEIGHT, biome()));
        disk.save_chunk(&mut inline).unwrap();
        let edit = BlockPos::new(neighbor.x * 16, 80, neighbor.z * 16);
        assert_eq!(inline.edit_block(edit, stone()), Some(BlockState::AIR));
        disk.save_chunk(&mut inline).unwrap();
        drop(disk);

        let new_mca = fs::read(&path).unwrap();
        let slot = 4 * (POS.x.rem_euclid(32) + 32 * POS.z.rem_euclid(32)) as usize;
        assert_eq!(&new_mca[slot..slot + 4], &previous_mca[slot..slot + 4]);
        let stamp = slot + 4096;
        assert_eq!(&new_mca[stamp..stamp + 4], &previous_mca[stamp..stamp + 4]);
        assert_eq!(&new_mca[8192..12288], &previous_mca[8192..12288]);
        assert_eq!(
            RegionFile::open(&path, region).unwrap().read_chunk(POS).unwrap(),
            previous_external
        );
        assert_eq!(fs::read(&sidecar).unwrap(), &encoded[..size]);

        let mut reopened = f.open();
        let external = load(&mut reopened).unwrap().unwrap();
        assert_eq!(external.document.encode().unwrap(), raw);
        let inline = reopened
            .load_chunk(neighbor, MIN_Y, HEIGHT, biome())
            .unwrap()
            .unwrap();
        assert_eq!(inline.chunk().block(edit.x, edit.y, edit.z), stone());
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn external_sidecar_read_refuses_replaced_or_changed_input() {
        let f = Fixture::new();
        let (_, region) = f.region(POS);
        let sidecar = region.with_file_name("test.mcc");
        let replacement = region.with_file_name("test.replacement");
        fs::write(&sidecar, b"record").unwrap();
        assert_eq!(read_sidecar(&sidecar).unwrap(), b"record");
        let short = read_sidecar_with(&sidecar, |_, _| Ok(b"short".to_vec())).unwrap_err();
        assert!(matches!(short, WorldDiskError::Io(e) if e.kind() == io::ErrorKind::InvalidData));
        fs::write(&replacement, b"record").unwrap();
        let modified = fs::metadata(&sidecar).unwrap().modified().unwrap();
        File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(fs::metadata(&replacement).unwrap().modified().unwrap(), modified);
        let moved = region.with_file_name("test.original");
        let changed = read_sidecar_with(&sidecar, |file, len| {
            let mut observed = Vec::new();
            file.take(len + 1).read_to_end(&mut observed)?;
            fs::rename(&sidecar, &moved)?;
            fs::rename(&replacement, &sidecar)?;
            Ok(observed)
        })
        .unwrap_err();
        assert!(matches!(changed, WorldDiskError::Io(e) if e.to_string().contains("changed while reading")));
        assert_eq!(fs::read(&sidecar).unwrap(), b"record");

        let too_large = File::options().write(true).open(&sidecar).unwrap();
        too_large.set_len(MAX_COMPRESSED as u64 + 1).unwrap();
        assert!(matches!(
            read_sidecar_with(&sidecar, |_, _| panic!("over-limit sidecar must not be read")),
            Err(WorldDiskError::CompressedLimit)
        ));
    }

    #[test]
    fn offline_anvil_inflate_requires_full_gzip_and_zlib_streams() {
        let contents = vec![7; 65_000];
        let mut compressor = Compressor::new(CompressionLvl::default());
        for format in [Compression::Gzip, Compression::Zlib] {
            type Encode =
                fn(&mut Compressor, &[u8], &mut [u8]) -> Result<usize, libdeflater::CompressionError>;
            let (bound, encode): (_, Encode) = match format {
                Compression::Gzip => (
                    compressor.gzip_compress_bound(contents.len()),
                    Compressor::gzip_compress,
                ),
                Compression::Zlib => (
                    compressor.zlib_compress_bound(contents.len()),
                    Compressor::zlib_compress,
                ),
                _ => unreachable!(),
            };
            let mut canonical = vec![0; bound];
            let encoded_size = encode(&mut compressor, &contents, &mut canonical).unwrap();
            canonical.truncate(encoded_size);
            assert!(canonical.len() < 4096);
            assert_eq!(inflate_import(format, canonical.clone()).unwrap(), contents);
            assert!(inflate_import(format, canonical[..encoded_size - 1].to_vec()).is_err());
            assert!(matches!(
                inflate_chunk(format, canonical.clone(), 32, true),
                Err(WorldDiskError::InflatedLimit)
            ));
            for additional in [
                [canonical.as_slice(), b"extra"].concat(),
                [canonical.as_slice(), canonical.as_slice()].concat(),
            ] {
                assert!(matches!(
                    inflate_import(format, additional.clone()),
                    Err(WorldDiskError::TrailingCompression(found)) if found == format
                ));
                assert_eq!(inflate(format, additional).unwrap(), contents);
            }
        }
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
    fn stale_snapshot_does_not_initialize_replacement_empty_region() {
        let f = Fixture::new();
        let (_, path) = f.region(POS);
        let mut disk = f.open();
        disk.save_chunk(&mut fresh()).unwrap();
        let mut stale = load(&mut disk).unwrap().unwrap();
        let initial_revision = stale.revision;
        fs::write(&path, []).unwrap();
        assert!(matches!(
            disk.save_chunk(&mut stale),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(stale.revision, initial_revision);
        assert!(fs::read(&path).unwrap().is_empty());
        fs::remove_file(&path).unwrap();
        assert!(matches!(
            disk.save_chunk(&mut stale),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert!(!path.exists());
    }

    #[test]
    fn read_only_chunk_revision_recheck_rejects_a_filled_gap_and_rewritten_record() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut disk = f.open();
        assert!(disk.matches_observed_chunk(POS, None).unwrap());
        disk.save_chunk(&mut fresh()).unwrap();
        assert!(!disk.matches_observed_chunk(POS, None).unwrap());
        let revision = load(&mut disk).unwrap().unwrap().disk_revision();
        assert!(revision.is_some());
        assert!(disk.matches_observed_chunk(POS, revision).unwrap());

        let payload = deflate(POS, &fresh().document.encode().unwrap()).unwrap();
        let mut file = RegionFile::open_for_update(&path, region).unwrap();
        file.write_chunk(
            POS,
            Compression::Zlib,
            revision.unwrap().timestamp.wrapping_add(1),
            &payload,
        )
        .unwrap();
        drop(file);
        let rewritten = fs::read(&path).unwrap();
        assert!(!disk.matches_observed_chunk(POS, revision).unwrap());
        assert_eq!(fs::read(path).unwrap(), rewritten);
    }

    #[test]
    fn exact_checkpoint_does_not_rewrite_region_but_stale_matching_bytes_are_refused() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut disk = f.open();
        let payload = deflate(POS, &fresh().document.encode().unwrap()).unwrap();
        let mut file = RegionFile::open_or_create(&path, region).unwrap();
        file.write_chunk(POS, Compression::Zlib, 101, &payload).unwrap();
        drop(file);
        let mut saved = load(&mut disk).unwrap().unwrap();
        let original = fs::read(&path).unwrap();
        assert_eq!(saved.revision.unwrap().timestamp, 101);
        disk.save_chunk(&mut saved).unwrap();
        assert_eq!(saved.revision.unwrap().timestamp, 101);
        assert_eq!(fs::read(&path).unwrap(), original);

        let mut file = RegionFile::open_or_create(&path, region).unwrap();
        file.write_chunk(POS, Compression::Zlib, 102, &payload).unwrap();
        drop(file);
        let newer = fs::read(&path).unwrap();
        assert!(matches!(
            disk.save_chunk(&mut saved),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert!(matches!(
            disk.save_chunk(&mut fresh()),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(fs::read(path).unwrap(), newer);
    }

    #[test]
    fn unchanged_inline_gzip_preserves_original_record_and_changed_chunk_still_saves() {
        let f = Fixture::new();
        let (region, path) = f.region(POS);
        let mut disk = f.open();
        let image = fresh().document.encode().unwrap();
        let mut compressor = Compressor::new(CompressionLvl::default());
        let mut gzip = vec![0; compressor.gzip_compress_bound(image.len())];
        let size = compressor.gzip_compress(&image, &mut gzip).unwrap();
        gzip.truncate(size);
        let mut file = RegionFile::open_or_create(&path, region).unwrap();
        file.write_chunk(POS, Compression::Gzip, 123, &gzip).unwrap();
        let original_record = file.read_chunk(POS).unwrap().unwrap();
        drop(file);
        let original_file = fs::read(&path).unwrap();

        let mut stored = load(&mut disk).unwrap().unwrap();
        disk.save_chunk(&mut stored).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original_file);
        let mut file = RegionFile::open(&path, region).unwrap();
        assert_eq!(file.read_chunk(POS).unwrap(), Some(original_record));
        drop(file);

        let pos = BlockPos::new(POS.x * 16, -63, POS.z * 16);
        assert_eq!(stored.edit_block(pos, stone()), Some(BlockState::AIR));
        disk.save_chunk(&mut stored).unwrap();
        let mut file = RegionFile::open(&path, region).unwrap();
        assert_eq!(
            file.read_chunk(POS).unwrap().unwrap().compression,
            Compression::Zlib
        );
        assert_eq!(
            load(&mut disk).unwrap().unwrap().chunk().block(0, -63, 0),
            stone()
        );
    }

    #[test]
    fn exact_chunk_save_requires_a_fence_without_rewriting_nbt() {
        let f = Fixture::new();
        let mut disk = f.open();
        let mut initial = fresh();
        disk.save_chunk(&mut initial).unwrap();
        let (region, path) = f.region(POS);
        let before = fs::read(&path).unwrap();
        let mut stored = load(&mut disk).unwrap().unwrap();
        let revision = stored.revision;
        let err = disk.save_chunk_with_fences(
            &mut stored,
            |_| panic!("no directory publication for a matched record"),
            |_| Err(io::Error::other("injected Anvil file fence failure")),
        );
        assert!(
            matches!(err, Err(WorldDiskError::Io(e)) if e.to_string() == "injected Anvil file fence failure")
        );
        assert_eq!(stored.revision, revision);
        assert_eq!(fs::read(&path).unwrap(), before);
        disk.save_chunk(&mut stored).unwrap();
        assert_eq!(stored.revision, revision);
        assert_eq!(fs::read(&path).unwrap(), before);

        let mut file = RegionFile::open_for_update(&path, region).unwrap();
        let record = file.read_chunk(POS).unwrap().unwrap();
        let ChunkPayload::Inline(data) = record.payload else {
            panic!("expected inline test record");
        };
        // Same decoded bytes do not let an old snapshot acknowledge a newer revision.
        file.write_chunk(POS, record.compression, record.timestamp ^ 1, &data)
            .unwrap();
        drop(file);
        let newer = fs::read(&path).unwrap();
        assert!(matches!(
            disk.save_chunk_with_fences(
                &mut stored,
                |_| panic!("no directory publication for a stale snapshot"),
                |_| panic!("must validate the revision before acknowledging it"),
            ),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(fs::read(&path).unwrap(), newer);
    }

    #[test]
    fn exact_chunk_save_refuses_new_publication_seen_after_fence() {
        let f = Fixture::new();
        let mut disk = f.open();
        let mut stored = fresh();
        disk.save_chunk(&mut stored).unwrap();
        let old_revision = stored.revision;
        let (region, path) = f.region(POS);
        let mut writer = RegionFile::open_for_update(&path, region).unwrap();
        let old = writer.read_chunk(POS).unwrap().unwrap();
        let ChunkPayload::Inline(data) = old.payload else {
            panic!("expected inline test record");
        };
        let result = disk.save_chunk_with_fences(
            &mut stored,
            |_| panic!("no directory publication for a matched record"),
            |held| {
                held.confirm_current_data()?;
                writer.write_chunk(POS, old.compression, old.timestamp ^ 1, &data)
            },
        );
        assert!(matches!(result, Err(WorldDiskError::StaleChunk(POS))));
        assert_eq!(stored.revision, old_revision);
        drop(writer);
        let mut current = load(&mut disk).unwrap().unwrap();
        assert_ne!(current.revision, old_revision);
        let before = fs::read(&path).unwrap();
        disk.save_chunk(&mut current).unwrap();
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn changed_chunk_save_refuses_a_reverted_region_before_acknowledgment() {
        let f = Fixture::new();
        let mut disk = f.open();
        let mut stored = fresh();
        disk.save_chunk(&mut stored).unwrap();
        let old_revision = stored.revision;
        let (_, path) = f.region(POS);
        let before = fs::read(&path).unwrap();
        let pos = BlockPos::new(POS.x * 16, -63, POS.z * 16);
        assert_eq!(stored.edit_block(pos, stone()), Some(BlockState::AIR));
        let result = disk.save_chunk_with_verification(
            &mut stored,
            |_| panic!("no directory publication for a matched record"),
            |_| panic!("write must not use the unchanged branch"),
            || fs::write(&path, &before),
        );
        assert!(matches!(result, Err(WorldDiskError::StaleChunk(POS))));
        assert_eq!(stored.revision, old_revision);
        let mut reopened = f.open();
        assert_eq!(
            load(&mut reopened).unwrap().unwrap().chunk().block(0, -63, 0),
            BlockState::AIR
        );
        disk.save_chunk(&mut stored).unwrap();
        assert_eq!(
            load(&mut reopened).unwrap().unwrap().chunk().block(0, -63, 0),
            stone()
        );
    }

    #[test]
    fn reads_empty_region_placeholder_without_initializing_until_a_real_save() {
        let f = Fixture::new();
        let mut disk = f.open();
        let dir = disk.region_dir(true).unwrap();
        let path = dir.join(RegionPos::from_chunk(POS).file_name());
        fs::write(&path, []).unwrap();
        assert!(load(&mut disk).unwrap().is_none());
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);

        let mut stored = fresh();
        disk.save_chunk(&mut stored).unwrap();
        assert!(fs::metadata(&path).unwrap().len() > 8192);
        let mut reopened = f.open();
        assert_eq!(load(&mut reopened).unwrap().unwrap().chunk().pos(), POS);

        // A single nonzero byte is not the same as a canonical empty file.
        fs::write(&path, [1]).unwrap();
        assert!(
            matches!(load(&mut reopened), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
        );
        assert!(
            matches!(reopened.save_chunk(&mut fresh()), Err(WorldDiskError::Io(e)) if e.kind() == io::ErrorKind::InvalidData)
        );
        assert_eq!(fs::read(path).unwrap(), [1]);
    }

    #[test]
    fn unchanged_player_nbt_preserves_the_original_gzip_and_changed_data_still_saves() {
        let f = Fixture::new();
        let disk = f.open();
        let uuid = 0x1100_2077_ca5f_4180_bc70_3f1e_7000_0002;
        let mut player = PlayerData::new(
            uuid,
            [1.0, 64.0, -2.0],
            [1.0, -2.0],
            GameMode::Survival,
            "minecraft:overworld",
        );
        disk.save_player(&player).unwrap();
        let path = disk
            .root()
            .join("playerdata")
            .join(format!("{}.dat", crate::profile::uuid_string(uuid)));
        let mut original = fs::read(&path).unwrap();
        // Gzip header mtime is not part of the uncompressed NBT or its CRC.
        // Old unconditional recompression replaces this header even for identical NBT.
        let prior = u32::from_le_bytes(original[4..8].try_into().unwrap());
        original[4..8].copy_from_slice(&prior.wrapping_add(1).to_le_bytes());
        fs::write(&path, &original).unwrap();
        let reloaded = disk.load_player(uuid).unwrap().unwrap();
        assert_eq!(reloaded.encode().unwrap(), player.encode().unwrap());

        disk.save_player(&player).unwrap();
        disk.save_player(&reloaded).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        player.position[0] += 1.0;
        disk.save_player(&player).unwrap();
        assert_ne!(fs::read(&path).unwrap(), original);
        assert_eq!(disk.load_player(uuid).unwrap().unwrap().position, player.position);
        fs::write(&path, b"intentionally corrupt").unwrap();
        assert!(disk.save_player(&player).is_err());
        assert_eq!(fs::read(path).unwrap(), b"intentionally corrupt");
    }

    #[test]
    fn exact_level_disk_checkpoint_keeps_gzip_header_and_preserves_a_real_edit() {
        let f = Fixture::new();
        let disk = f.open();
        let path = disk.root().join("level.dat");
        let fixture = |zero: f64| {
            LevelData::from_root(
                "test level".into(),
                Compound::new().with(
                    "Data",
                    Compound::new()
                        .with("Time", 123i64)
                        .with("FixtureNaN", f32::from_bits(0x7fc0_0002))
                        .with("FixtureZero", zero),
                ),
            )
            .unwrap()
        };
        let unchanged = fixture(0.0);
        disk.save_level(&unchanged).unwrap();
        let mut original = fs::read(&path).unwrap();
        // Gzip's header mtime is external to the NBT document and payload CRC.
        original[4..8].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        fs::write(&path, &original).unwrap();
        disk.save_level(&unchanged).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);

        let changed = fixture(-0.0);
        disk.save_level(&changed).unwrap();
        assert_ne!(fs::read(&path).unwrap(), original);
        assert!(disk.load_level().unwrap().unwrap().same_nbt(&changed));
    }

    #[test]
    fn level_checkpoint_preserves_original_file_with_duplicate_retained_fields() {
        let f = Fixture::new();
        let disk = f.open();
        let path = disk.root().join("level.dat");
        let level = LevelData::from_root(
            String::new(),
            Compound::new()
                .with("Data", Compound::new().with("Time", 123i64))
                .with("Fixture", 3i8),
        )
        .unwrap();
        let mut nbt = Vec::new();
        morecore_nbt::write_named(&mut nbt, level.root_name(), level.root()).unwrap();
        let duplicate = b"\x01\x00\x07Fixture\x07";
        nbt.splice(nbt.len() - 1..nbt.len() - 1, duplicate.iter().copied());
        let mut deflater = Compressor::new(CompressionLvl::default());
        let mut gzip = vec![0; deflater.gzip_compress_bound(nbt.len())];
        let size = deflater.gzip_compress(&nbt, &mut gzip).unwrap();
        gzip.truncate(size);
        fs::write(&path, &gzip).unwrap();

        assert!(matches!(
            disk.save_level(&level),
            Err(WorldDiskError::Level(LevelDataError::DuplicateNbtKeys))
        ));
        assert_eq!(fs::read(path).unwrap(), gzip);
        assert_eq!(fs::read_dir(disk.root()).unwrap().count(), 1);
    }

    #[test]
    fn exact_level_save_can_retry_directory_confirmation_without_rewrite() {
        let f = Fixture::new();
        let disk = f.open();
        let data = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("Time", 123i64);
        let level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
        let path = disk.root().join("level.dat");
        assert!(matches!(
            disk.save_level_with_directory_fence(&level, |dir| {
                assert_eq!(dir, disk.root());
                assert_eq!(LevelData::read(&path).unwrap().time(), Some(123));
                Err(io::Error::other("fixture parent sync failure"))
            }),
            Err(WorldDiskError::Io(e)) if e.to_string() == "fixture parent sync failure"
        ));
        let bytes = fs::read(&path).unwrap();
        #[cfg(unix)]
        let before = {
            use std::os::unix::fs::MetadataExt;
            let file = path.metadata().unwrap();
            (file.ino(), file.mtime(), file.mtime_nsec())
        };
        let mut fenced = false;
        disk.save_level_with_directory_fence(&level, |dir| {
            assert_eq!(dir, disk.root());
            fenced = true;
            Ok(())
        })
        .unwrap();
        assert!(fenced);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let file = path.metadata().unwrap();
            assert_eq!((file.ino(), file.mtime(), file.mtime_nsec()), before);
        }
    }

    #[test]
    fn level_worker_refuses_different_snapshot_at_final_fence() {
        let level = |time| {
            LevelData::from_root(
                String::new(),
                Compound::new().with("Data", Compound::new().with("Time", time)),
            )
            .unwrap()
        };
        let requested = level(123i64);
        let other = level(456i64);
        for reuse in [false, true] {
            let f = Fixture::new();
            let disk = f.open();
            let path = disk.root().join("level.dat");
            if reuse {
                disk.save_level(&requested).unwrap();
            }
            let mut observed = None;
            let result = disk.save_level_with_directory_fence(&requested, |dir| {
                assert_eq!(dir, disk.root());
                assert!(LevelData::read(&path).unwrap().same_nbt(&requested));
                other.write_atomic(&path).unwrap();
                observed = Some(fs::read(&path).unwrap());
                Ok(())
            });
            assert!(matches!(
                result,
                Err(WorldDiskError::Level(LevelDataError::VisibleUnconfirmed(error)))
                    if error.to_string() == "level.dat changed before worker checkpoint confirmation"
            ));
            assert_eq!(fs::read(&path).unwrap(), observed.unwrap());
            assert!(disk.load_level().unwrap().unwrap().same_nbt(&other));
        }
    }

    #[cfg(unix)]
    #[test]
    fn opened_world_refuses_root_replaced_by_symlink_before_storage_access() {
        let parent = Fixture::new();
        let root = parent.0.join("original");
        let retired = parent.0.join("retired");
        let alternate = parent.0.join("alternate");
        let mut disk = WorldDisk::open(&root).unwrap();
        let mut other = WorldDisk::open(&alternate).unwrap();
        let mut chunk = fresh();
        disk.save_chunk(&mut chunk).unwrap();

        let uuid = 0x1234;
        let player = PlayerData::new(
            uuid,
            [1.0, 64.0, -2.0],
            [1.0, -2.0],
            GameMode::Creative,
            "minecraft:overworld",
        );
        let level = LevelData::from_root(
            String::new(),
            Compound::new().with("Data", Compound::new().with("Time", 123i64)),
        )
        .unwrap();
        fs::rename(&root, &retired).unwrap();
        std::os::unix::fs::symlink(&alternate, &root).unwrap();
        assert!(disk.load_level().is_err());
        assert!(disk.load_player(uuid).is_err());
        assert!(load(&mut disk).is_err());
        assert!(disk.save_level(&level).is_err());
        assert!(disk.save_player(&player).is_err());
        assert!(disk.save_chunk(&mut fresh()).is_err());
        assert_eq!(fs::read_dir(&alternate).unwrap().count(), 0);
        assert!(load(&mut other).unwrap().is_none());

        fs::remove_file(&root).unwrap();
        fs::rename(&retired, &root).unwrap();
        assert!(load(&mut disk).unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn opened_world_refuses_another_ordinary_root_but_new_owner_can_reopen_it() {
        let parent = Fixture::new();
        let root = parent.0.join("original");
        let retired = parent.0.join("retired");
        let alternate = parent.0.join("replacement");
        let mut disk = WorldDisk::open(&root).unwrap();
        let mut other = WorldDisk::open(&alternate).unwrap();
        let mut original_chunk = fresh();
        disk.save_chunk(&mut original_chunk).unwrap();
        let uuid = 0x2468;
        let player = |x| {
            PlayerData::new(
                uuid,
                [x, 64.0, -2.0],
                [1.0, -2.0],
                GameMode::Creative,
                "minecraft:overworld",
            )
        };
        let level = |time| {
            LevelData::from_root(
                String::new(),
                Compound::new().with("Data", Compound::new().with("Time", time)),
            )
            .unwrap()
        };
        disk.save_player(&player(1.0)).unwrap();
        disk.save_level(&level(123i64)).unwrap();
        other.save_player(&player(2.0)).unwrap();
        other.save_level(&level(456i64)).unwrap();
        other.save_chunk(&mut fresh()).unwrap();
        drop(other);
        fs::rename(&root, &retired).unwrap();
        fs::rename(&alternate, &root).unwrap();

        let replaced = |error: WorldDiskError| {
            assert!(matches!(error, WorldDiskError::Io(error)
                if error.to_string() == "opened world root was replaced"));
        };
        replaced(disk.load_level().unwrap_err());
        replaced(disk.load_player(uuid).unwrap_err());
        replaced(load(&mut disk).unwrap_err());
        replaced(disk.save_level(&level(789)).unwrap_err());
        replaced(disk.save_player(&player(3.0)).unwrap_err());
        replaced(disk.save_chunk(&mut original_chunk).unwrap_err());

        let reopened = WorldDisk::open(&root).unwrap();
        assert_eq!(reopened.load_level().unwrap().unwrap().time(), Some(456));
        assert_eq!(reopened.load_player(uuid).unwrap().unwrap().position[0], 2.0);
        fs::rename(&root, &alternate).unwrap();
        fs::rename(&retired, &root).unwrap();
        assert!(load(&mut disk).unwrap().is_some());
        assert_eq!(disk.load_level().unwrap().unwrap().time(), Some(123));
        assert_eq!(disk.load_player(uuid).unwrap().unwrap().position[0], 1.0);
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
