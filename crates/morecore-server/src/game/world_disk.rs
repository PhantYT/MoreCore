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
use morecore_types::{BlockPos, ChunkPos, Dimension};
use morecore_world::{
    Chunk,
    anvil::{ChunkPayload, Compression, MAX_INLINE_BYTES, RegionFile, RegionPos},
    chunk_nbt::{ChunkNbt, ChunkNbtError},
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
    #[error("inflated chunk exceeds {MAX_INFLATED} bytes")]
    InflatedLimit,
    #[error("chunk {0:?} needs an external .mcc sidecar; writing external chunks is not supported")]
    ExternalWrite(ChunkPos),
    #[error("chunk {0:?} changed on disk; reload it instead of overwriting")]
    StaleChunk(ChunkPos),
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
            ChunkPayload::External { file_name } => (read_sidecar(&region_dir.join(file_name))?, true),
        };
        let revision = RecordRevision::new(record.compression, record.timestamp, &encoded, external);
        let raw = inflate(record.compression, encoded)?;
        let document =
            ChunkNbt::decode_in_dimension(&raw, pos, min_y, height, default_biome, self.dimension)?;
        Ok(Some(StoredChunk {
            document,
            revision: Some(revision),
        }))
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
        if !region_file_exists(&path)? && stored.revision.is_some() {
            return Err(WorldDiskError::StaleChunk(pos));
        }
        self.region_dir(true)?;
        let mut region = RegionFile::open_or_create(path, region_pos)?;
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
        Ok(())
    }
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
    if encoded.len() > MAX_COMPRESSED {
        return Err(WorldDiskError::CompressedLimit);
    }
    let decode = match format {
        Compression::Zlib => Decompressor::zlib_decompress,
        Compression::Gzip => Decompressor::gzip_decompress,
        Compression::Uncompressed => return Ok(encoded),
        other => return Err(WorldDiskError::UnsupportedCompression(other)),
    };
    let mut decompressor = Decompressor::new();
    let mut bytes = vec![0; (encoded.len() * 2).clamp(4096, MAX_INFLATED)];
    loop {
        match decode(&mut decompressor, &encoded, &mut bytes) {
            Ok(size) => {
                bytes.truncate(size);
                return Ok(bytes);
            }
            Err(DecompressionError::BadData) => return Err(WorldDiskError::CorruptCompression(format)),
            Err(DecompressionError::InsufficientSpace) if bytes.len() < MAX_INFLATED => {
                bytes.resize((bytes.len() * 2).min(MAX_INFLATED), 0);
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
        use morecore_protocol::packets::play::ItemStack;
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

        // Separate loads model two pending candidates without concurrent region-file writers.
        let mut verified = load(&mut disk).unwrap().unwrap();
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

        disk.save_chunk(&mut verified).unwrap();
        let expected_file = fs::read(&region_path).unwrap();
        assert!(matches!(
            other_handle.save_chunk(&mut stale),
            Err(WorldDiskError::StaleChunk(POS))
        ));
        assert_eq!(fs::read(&region_path).unwrap(), expected_file);

        let reopened = load(&mut f.open()).unwrap().unwrap();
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
