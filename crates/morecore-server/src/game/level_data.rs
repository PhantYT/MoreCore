//! Bounded gzip/NBT codec for Java Edition's `level.dat`.
//!
//! The named root and unrelated tags are kept, including world generation settings,
//! datapack configuration and version metadata. This is not a data fixer or a
//! world generator: neither opening nor writing a snapshot upgrades its version.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

use libdeflater::{CompressionLvl, Compressor, DecompressionError, Decompressor};
use morecore_nbt::{Compound, List, NbtError, ReadLimits, Tag, read_named_with_duplicates, write_named};
use morecore_types::{BlockPos, GameMode, Identifier, ProtocolVersion};

/// Vanilla 1.21.11's world version (from its bundled version.json).
pub const DATA_VERSION_1_21_11: i32 = ProtocolVersion::V1_21_11.data_version();
/// Vanilla 1.21.4's world version; its level spawn still uses separate coordinates.
pub const DATA_VERSION_1_21_4: i32 = ProtocolVersion::V1_21_4.data_version();
/// Vanilla 1.16.5's world version; its level spawn uses separate coordinates.
pub const DATA_VERSION_1_16_5: i32 = ProtocolVersion::V1_16_5.data_version();

const MAX_COMPRESSED: usize = 8 * 1024 * 1024;
const MAX_NBT: usize = 32 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum LevelDataError {
    #[error("level.dat contains no Data compound")]
    MissingData,
    #[error("invalid level.dat gzip stream")]
    InvalidGzip,
    #[error("unexpected bytes after the level.dat gzip member")]
    TrailingGzip,
    #[error("could not compress level.dat")]
    Compression,
    #[error("compressed level.dat exceeds {MAX_COMPRESSED} bytes")]
    CompressedLimit,
    #[error("uncompressed level.dat exceeds {MAX_NBT} bytes")]
    DecompressedLimit,
    #[error("unexpected bytes after the level.dat NBT root")]
    TrailingNbt,
    #[error("level.dat contains duplicate NBT keys")]
    DuplicateNbtKeys,
    #[error("invalid level.dat field {0}")]
    Field(&'static str),
    #[error("cannot write spawn in an unrecognized level.dat format: DataVersion {0:?}")]
    UnsupportedSpawnVersion(Option<i32>),
    #[error("legacy level.dat cannot store the spawn dimension or pitch")]
    UnrepresentableLegacySpawn,
    #[error("invalid level.dat NBT: {0}")]
    Nbt(#[from] NbtError),
    #[error("level.dat replacement is visible, but directory durability was not confirmed: {0}")]
    VisibleUnconfirmed(#[source] io::Error),
    #[error("level.dat I/O: {0}")]
    Io(#[from] io::Error),
}

/// World spawn in the 1.21.11 representation. Legacy yaw maps from SpawnAngle.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelSpawn {
    pub dimension: Identifier,
    pub position: BlockPos,
    pub yaw: f32,
    pub pitch: f32,
}

fn decompress_level_gzip(bytes: &[u8], exact: bool) -> Result<Vec<u8>, LevelDataError> {
    if bytes.len() > MAX_COMPRESSED {
        return Err(LevelDataError::CompressedLimit);
    }
    let mut inflater = Decompressor::new();
    let mut decoded = vec![0; (bytes.len() * 2).clamp(4096, MAX_NBT)];
    let size = loop {
        // A complete first member still decompresses after removing a suffix byte.
        // Probe before the full decode, which preserves the final output buffer.
        if exact
            && !bytes.is_empty()
            && inflater
                .gzip_decompress(&bytes[..bytes.len() - 1], &mut decoded)
                .is_ok()
        {
            return Err(LevelDataError::TrailingGzip);
        }
        match inflater.gzip_decompress(bytes, &mut decoded) {
            Ok(size) => break size,
            Err(DecompressionError::BadData) => return Err(LevelDataError::InvalidGzip),
            Err(DecompressionError::InsufficientSpace) if decoded.len() < MAX_NBT => {
                decoded.resize((decoded.len() * 2).min(MAX_NBT), 0);
            }
            Err(DecompressionError::InsufficientSpace) => return Err(LevelDataError::DecompressedLimit),
        }
    };
    decoded.truncate(size);
    Ok(decoded)
}

/// A named level document may be absent, but an existing entry must be a regular file.
fn regular_level_file(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "level.dat is not a regular file",
        ));
    }
    Ok(metadata)
}

/// Lossless for known and unknown tags which can be represented by the NBT library.
/// The writer uses standard gzip with one member; it does not preserve compression bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct LevelData {
    name: String,
    root: Compound,
}

impl LevelData {
    pub fn from_root(name: String, root: Compound) -> Result<Self, LevelDataError> {
        root.get_compound("Data").ok_or(LevelDataError::MissingData)?;
        Ok(Self { name, root })
    }

    /// Reads the requested regular file. Rejects linked entries; no upgrade or backup fallback.
    pub fn read(path: &Path) -> Result<Self, LevelDataError> {
        Self::decode_gzip(&Self::read_gzip_bytes(path)?)
    }

    pub(super) fn read_gzip_bytes(path: &Path) -> Result<Vec<u8>, LevelDataError> {
        Self::read_gzip_bytes_from(path, Self::read_gzip_handle)
    }

    fn read_gzip_bytes_from(
        path: &Path,
        read: impl FnOnce(&File) -> Result<Vec<u8>, LevelDataError>,
    ) -> Result<Vec<u8>, LevelDataError> {
        if regular_level_file(path)?.len() > MAX_COMPRESSED as u64 {
            return Err(LevelDataError::CompressedLimit);
        }
        let file = super::persistent_level::open_ordinary_source_read_handle(path)?;
        let bytes = read(&file)?;
        let named = regular_level_file(path).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::new(io::ErrorKind::InvalidData, "level.dat vanished while reading")
            } else {
                error
            }
        })?;
        let held = file.metadata()?;
        #[cfg(unix)]
        let same_identity = {
            use std::os::unix::fs::MetadataExt;
            (held.dev(), held.ino()) == (named.dev(), named.ino())
        };
        #[cfg(not(unix))]
        let same_identity = true;
        if !same_identity || held.len() != named.len() || held.modified()? != named.modified()? {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "level.dat changed while reading").into());
        }
        Ok(bytes)
    }

    /// Read bounded gzip bytes from offset zero of a source handle checked by the caller.
    /// This advances the cursor; the caller must serialize use of the handle.
    pub(super) fn read_gzip_handle(file: &File) -> Result<Vec<u8>, LevelDataError> {
        Self::read_gzip_handle_with(file, |mut file, len| {
            file.seek(SeekFrom::Start(0))?;
            let mut bytes = Vec::new();
            file.take(len + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        })
    }

    fn read_gzip_handle_with(
        file: &File,
        read: impl FnOnce(&File, u64) -> io::Result<Vec<u8>>,
    ) -> Result<Vec<u8>, LevelDataError> {
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "level.dat is not a regular file").into());
        }
        let len = metadata.len();
        if len > MAX_COMPRESSED as u64 {
            return Err(LevelDataError::CompressedLimit);
        }
        let bytes = read(file, len)?;
        if bytes.len() > MAX_COMPRESSED {
            return Err(LevelDataError::CompressedLimit);
        }
        let after = file.metadata()?;
        if bytes.len() as u64 != len || after.len() != len || after.modified()? != metadata.modified()? {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "level.dat changed while reading").into());
        }
        Ok(bytes)
    }

    pub fn decode_gzip(bytes: &[u8]) -> Result<Self, LevelDataError> {
        Self::decode_gzip_mode(bytes, false)
    }

    /// The offline source contract is an exact single gzip member.
    pub fn decode_gzip_single_member(bytes: &[u8]) -> Result<Self, LevelDataError> {
        Self::decode_gzip_mode(bytes, true)
    }

    fn decode_gzip_mode(bytes: &[u8], exact: bool) -> Result<Self, LevelDataError> {
        let decoded = decompress_level_gzip(bytes, exact)?;
        let mut nbt = decoded.as_slice();
        let (name, root, duplicates) = read_named_with_duplicates(
            &mut nbt,
            ReadLimits {
                max_depth: 512,
                max_bytes: MAX_NBT,
            },
        )?;
        if !nbt.is_empty() {
            return Err(LevelDataError::TrailingNbt);
        }
        // Decoding into a Compound would otherwise silently keep only the last
        // value. Imports and checkpoints must not rewrite this ambiguous document.
        if duplicates {
            return Err(LevelDataError::DuplicateNbtKeys);
        }
        Self::from_root(name, root)
    }

    pub fn encode_gzip(&self) -> Result<Vec<u8>, LevelDataError> {
        let mut nbt = Vec::new();
        write_named(&mut nbt, &self.name, &self.root)?;
        if nbt.len() > MAX_NBT {
            return Err(LevelDataError::DecompressedLimit);
        }

        let mut deflater = Compressor::new(CompressionLvl::default());
        let bound = deflater.gzip_compress_bound(nbt.len());
        let mut bytes = vec![0; bound.min(MAX_COMPRESSED)];
        let size = deflater.gzip_compress(&nbt, &mut bytes).map_err(|_| {
            if bound > MAX_COMPRESSED {
                LevelDataError::CompressedLimit
            } else {
                LevelDataError::Compression
            }
        })?;
        bytes.truncate(size);
        Ok(bytes)
    }

    /// Replace a regular file only after the new gzip stream has been fully written and synced.
    /// The caller serializes access to the world directory. This is storage-worker I/O.
    pub fn write_atomic(&self, path: &Path) -> Result<(), LevelDataError> {
        self.write_atomic_with_directory_fence(path, |dir| {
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

    fn write_atomic_with_directory_fence(
        &self,
        path: &Path,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), LevelDataError> {
        let synced = self.replace_synced_file_held(path)?;
        if let Some(parent) = path.parent() {
            let dir = if parent.as_os_str().is_empty() {
                Path::new(".")
            } else {
                parent
            };
            fence(dir).map_err(LevelDataError::VisibleUnconfirmed)?;
        }
        let visible =
            Self::read(path).map_err(|error| LevelDataError::VisibleUnconfirmed(io::Error::other(error)))?;
        if !self.same_nbt(&visible) {
            return Err(LevelDataError::VisibleUnconfirmed(io::Error::other(
                "level.dat changed before atomic replacement confirmation",
            )));
        }
        #[cfg(unix)]
        if let Some(synced) = synced {
            use std::os::unix::fs::MetadataExt;
            let held = synced.metadata().map_err(LevelDataError::VisibleUnconfirmed)?;
            let named = regular_level_file(path).map_err(LevelDataError::VisibleUnconfirmed)?;
            if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
                return Err(LevelDataError::VisibleUnconfirmed(io::Error::other(
                    "level.dat was replaced before atomic replacement confirmation",
                )));
            }
        }
        #[cfg(not(unix))]
        let _ = synced;
        Ok(())
    }

    // Managed checkpoints separate replacement from the directory durability acknowledgment.
    pub(super) fn replace_synced_file(&self, path: &Path) -> Result<(), LevelDataError> {
        self.replace_synced_file_held(path).map(drop)
    }

    fn replace_synced_file_held(&self, path: &Path) -> Result<Option<File>, LevelDataError> {
        match regular_level_file(path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        let bytes = self.encode_gzip()?;
        let temp = path.with_extension(format!("morecore-{:016x}.tmp", rand::random::<u64>()));
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut writer = options.open(&temp)?;
        let result = (|| {
            writer.write_all(&bytes)?;
            writer.sync_all()
        })();
        #[cfg(not(unix))]
        drop(writer);
        if let Err(error) = result.and_then(|()| fs::rename(&temp, path)) {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        #[cfg(unix)]
        let held = Some(writer);
        #[cfg(not(unix))]
        let held = None;
        Ok(held)
    }

    /// Compare retained NBT exactly, including floating-point bit patterns and compound order.
    /// This ignores gzip envelope details, not any value carried by the saved document.
    pub(super) fn same_nbt(&self, other: &Self) -> bool {
        self.name == other.name && same_compound(&self.root, &other.root)
    }

    pub fn root_name(&self) -> &str {
        &self.name
    }

    pub fn root(&self) -> &Compound {
        &self.root
    }

    pub fn data(&self) -> &Compound {
        self.root
            .get_compound("Data")
            .expect("checked on construction, root not publicly mutable")
    }

    fn data_mut(&mut self) -> &mut Compound {
        match self.root.get_mut("Data") {
            Some(Tag::Compound(data)) => data,
            _ => unreachable!("checked on construction, root not publicly mutable"),
        }
    }

    pub(super) fn set_forced_chunk_metadata(&mut self, key: &str, value: Option<Tag>) {
        let Some(Tag::Compound(marker)) = self.data_mut().get_mut("MoreCoreManaged") else {
            unreachable!("forced chunk metadata requires a managed level");
        };
        if let Some(value) = value {
            marker.insert(key, value);
        } else {
            marker.remove(key);
        }
    }

    /// Keep a narrowly typed whitelist for vanilla round-trips, not runtime simulation.
    /// Permissions, gamerules, hardcore, and other dimensions' state are deliberately excluded.
    pub(super) fn copy_native_environment_from(&mut self, source: &LevelData) {
        for name in [
            "Difficulty",
            "DifficultyLocked",
            "clearWeatherTime",
            "rainTime",
            "raining",
            "thunderTime",
            "thundering",
        ] {
            let Some(tag) = source.data().get(name) else {
                continue;
            };
            let valid = match (name, tag) {
                ("Difficulty", Tag::Byte(value)) => (0..=3).contains(value),
                ("DifficultyLocked" | "raining" | "thundering", Tag::Byte(value)) => (0..=1).contains(value),
                ("clearWeatherTime" | "rainTime" | "thunderTime", Tag::Int(value)) => *value >= 0,
                _ => false,
            };
            if valid {
                self.data_mut().insert(name, tag.clone());
            }
        }
    }

    /// Canonical vanilla difficulty and optional UI lock from this snapshot.
    pub(super) fn native_difficulty(&self) -> Option<(u8, bool)> {
        let Tag::Byte(difficulty @ 0..=3) = self.data().get("Difficulty")? else {
            return None;
        };
        let locked = match self.data().get("DifficultyLocked") {
            Some(Tag::Byte(1)) => true,
            Some(Tag::Byte(0)) | None => false,
            _ => return None,
        };
        Some((*difficulty as u8, locked))
    }

    /// Read only the canonical signed long used by Java's WorldGenSettings codec.
    pub(super) fn generation_seed(&self) -> Option<i64> {
        match self.data().get_compound("WorldGenSettings")?.get("seed")? {
            Tag::Long(seed) => Some(*seed),
            _ => None,
        }
    }

    /// Keep a validated source seed without adopting source dimensions or generator flags.
    pub(super) fn set_imported_generation_seed(&mut self, seed: i64) -> Result<(), LevelDataError> {
        let Some(Tag::Compound(settings)) = self.data_mut().get_mut("WorldGenSettings") else {
            return Err(LevelDataError::Field("WorldGenSettings"));
        };
        settings.insert("seed", seed);
        Ok(())
    }

    pub fn data_version(&self) -> Option<i32> {
        int(self.data(), "DataVersion")
    }

    pub fn time(&self) -> Option<i64> {
        integer(self.data(), "Time")
    }

    /// Use Time when the separate day clock is absent. A present non-integral
    /// value is not a missing value: managed metadata must stop rather than
    /// silently normalizing it on the next checkpoint.
    pub fn day_time(&self) -> Option<i64> {
        if self.data().get("DayTime").is_some() {
            integer(self.data(), "DayTime")
        } else {
            self.time()
        }
    }

    pub fn game_mode(&self) -> Option<GameMode> {
        GameMode::from_id(int(self.data(), "GameType")?)
    }

    pub fn level_name(&self) -> Option<&str> {
        self.data().get_str("LevelName")
    }

    pub fn set_time(&mut self, time: i64, day_time: i64) {
        let data = self.data_mut();
        data.insert("Time", time);
        data.insert("DayTime", day_time);
    }

    /// Reuse validated source clocks, including an omitted DayTime (inherits Time in Java).
    pub(super) fn copy_imported_clocks(&mut self, source: &Self) -> Result<(), LevelDataError> {
        if source.time().is_none_or(|age| age < 0) || source.day_time().is_none() {
            return Err(LevelDataError::Field("imported world clocks"));
        }
        let time = source
            .data()
            .get("Time")
            .ok_or(LevelDataError::Field("Time"))?
            .clone();
        let day = source.data().get("DayTime").cloned();
        let data = self.data_mut();
        data.insert("Time", time);
        if let Some(day) = day {
            data.insert("DayTime", day);
        } else {
            data.remove("DayTime");
        }
        Ok(())
    }

    /// Update either managed clock without rewriting an untouched tag. A missing
    /// day clock can keep inheriting age while the requested values agree.
    pub(super) fn set_checkpoint_clocks(&mut self, time: i64, day_time: i64) {
        if self.time() != Some(time) {
            self.data_mut().insert("Time", time);
        }
        if self.day_time() != Some(day_time) {
            self.data_mut().insert("DayTime", day_time);
        }
    }

    pub fn set_game_mode(&mut self, mode: GameMode) {
        self.data_mut().insert("GameType", i32::from(mode.id()));
    }

    pub fn set_level_name(&mut self, name: String) {
        self.data_mut().insert("LevelName", name);
    }

    /// Decode both the modern spawn compound and the prior Java Edition fields.
    pub fn spawn(&self) -> Option<LevelSpawn> {
        let data = self.data();
        // The formats are versioned, not interchangeable fallback fields.
        // Old tags carried forward as unrelated metadata cannot replace a missing
        // modern respawn record; equally, old saves still use their legacy tags.
        if self.data_version() == Some(DATA_VERSION_1_21_11) {
            let spawn = data.get_compound("spawn")?;
            let dim = Identifier::parse(spawn.get_str("dimension")?).ok()?;
            let coords = match spawn.get("pos")? {
                Tag::IntArray(coords) | Tag::List(List::Int(coords)) => coords,
                _ => return None,
            };
            let &[x, y, z] = coords.as_slice() else {
                return None;
            };
            LevelSpawn {
                position: BlockPos::new(x, y, z),
                dimension: dim,
                yaw: angle(spawn, "yaw")?,
                pitch: angle(spawn, "pitch")?,
            }
            .validated()
        } else if matches!(
            self.data_version(),
            Some(DATA_VERSION_1_21_4 | DATA_VERSION_1_16_5)
        ) {
            // Vanilla saves may omit the legacy angle. Do not silently turn a
            // present but malformed value into zero during a managed import.
            let yaw = if data.get("SpawnAngle").is_some() {
                angle(data, "SpawnAngle")?
            } else {
                0.0
            };
            LevelSpawn {
                position: BlockPos::new(int(data, "SpawnX")?, int(data, "SpawnY")?, int(data, "SpawnZ")?),
                dimension: Identifier::vanilla("overworld"),
                yaw,
                pitch: 0.0,
            }
            .validated()
        } else {
            None
        }
    }

    /// Move an existing managed 1.21.11 spawn without re-encoding its
    /// validated dimension, rotation, or retained metadata.
    pub(super) fn set_checkpoint_spawn_position(&mut self, pos: BlockPos) -> Result<(), LevelDataError> {
        if self.data_version() != Some(DATA_VERSION_1_21_11) {
            return Err(LevelDataError::UnsupportedSpawnVersion(self.data_version()));
        }
        self.spawn().ok_or(LevelDataError::Field("spawn"))?;
        let Some(Tag::Compound(spawn)) = self.data_mut().get_mut("spawn") else {
            return Err(LevelDataError::Field("spawn"));
        };
        let Some(Tag::IntArray(coords) | Tag::List(List::Int(coords))) = spawn.get_mut("pos") else {
            return Err(LevelDataError::Field("spawn position"));
        };
        coords.copy_from_slice(&[pos.x, pos.y, pos.z]);
        Ok(())
    }

    /// Reuse only the supported fields of a validated current Overworld spawn.
    /// Keep vanilla's position representation and exact rotation tags when relocating it.
    pub(super) fn copy_imported_overworld_spawn(
        &mut self,
        source: &Self,
        position: BlockPos,
    ) -> Result<(), LevelDataError> {
        if self.data_version() != Some(DATA_VERSION_1_21_11)
            || source.data_version() != Some(DATA_VERSION_1_21_11)
            || source
                .spawn()
                .is_none_or(|spawn| spawn.dimension.as_str() != "minecraft:overworld")
        {
            return Err(LevelDataError::Field("imported Overworld spawn"));
        }
        let raw = source
            .data()
            .get_compound("spawn")
            .ok_or(LevelDataError::Field("spawn"))?;
        let mut stored = Compound::new();
        for field in ["dimension", "pos", "yaw", "pitch"] {
            stored.insert(
                field,
                raw.get(field).ok_or(LevelDataError::Field("spawn"))?.clone(),
            );
        }
        self.data_mut().insert("spawn", stored);
        self.set_checkpoint_spawn_position(position)
    }

    /// Replace only spawn fields; keep other data and the source version.
    /// Old versions cannot represent dimension-specific or pitched world spawn.
    pub fn set_spawn(&mut self, spawn: LevelSpawn) -> Result<(), LevelDataError> {
        let spawn = spawn
            .validated()
            .ok_or(LevelDataError::Field("spawn angle or dimension"))?;
        let BlockPos { x, y, z } = spawn.position;
        match self.data_version() {
            Some(DATA_VERSION_1_21_11) => {
                let data = self.data_mut();
                let mut stored = data.get_compound("spawn").cloned().unwrap_or_default();
                stored.insert("dimension", spawn.dimension.as_str());
                stored.insert("pos", Tag::IntArray(vec![x, y, z]));
                stored.insert("yaw", spawn.yaw);
                stored.insert("pitch", spawn.pitch);
                data.insert("spawn", stored);
                Ok(())
            }
            Some(DATA_VERSION_1_21_4 | DATA_VERSION_1_16_5) => {
                if spawn.dimension.as_str() != "minecraft:overworld" || spawn.pitch != 0.0 {
                    return Err(LevelDataError::UnrepresentableLegacySpawn);
                }
                let data = self.data_mut();
                data.insert("SpawnX", x);
                data.insert("SpawnY", y);
                data.insert("SpawnZ", z);
                data.insert("SpawnAngle", spawn.yaw);
                Ok(())
            }
            version => Err(LevelDataError::UnsupportedSpawnVersion(version)),
        }
    }
}

impl LevelSpawn {
    fn validated(self) -> Option<Self> {
        (!self.dimension.path().is_empty()
            && (-180.0..=180.0).contains(&self.yaw)
            && (-90.0..=90.0).contains(&self.pitch))
        .then_some(self)
    }
}

fn same_compound(left: &Compound, right: &Compound) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|((key, value), (other_key, other_value))| key == other_key && same_tag(value, other_value))
}

fn same_tag(left: &Tag, right: &Tag) -> bool {
    match (left, right) {
        (Tag::Float(a), Tag::Float(b)) => a.to_bits() == b.to_bits(),
        (Tag::Double(a), Tag::Double(b)) => a.to_bits() == b.to_bits(),
        (Tag::List(a), Tag::List(b)) => same_list(a, b),
        (Tag::Compound(a), Tag::Compound(b)) => same_compound(a, b),
        _ => left == right,
    }
}

fn same_elements<T>(left: &[T], right: &[T], equal: impl Fn(&T, &T) -> bool) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(a, b)| equal(a, b))
}

fn same_list(left: &List, right: &List) -> bool {
    match (left, right) {
        (List::Float(a), List::Float(b)) => same_elements(a, b, |a, b| a.to_bits() == b.to_bits()),
        (List::Double(a), List::Double(b)) => same_elements(a, b, |a, b| a.to_bits() == b.to_bits()),
        (List::List(a), List::List(b)) => same_elements(a, b, same_list),
        (List::Compound(a), List::Compound(b)) => same_elements(a, b, same_compound),
        _ => left == right,
    }
}

fn integer(data: &Compound, name: &str) -> Option<i64> {
    Some(match data.get(name)? {
        Tag::Byte(n) => i64::from(*n),
        Tag::Short(n) => i64::from(*n),
        Tag::Int(n) => i64::from(*n),
        Tag::Long(n) => *n,
        _ => return None,
    })
}

fn int(data: &Compound, name: &str) -> Option<i32> {
    integer(data, name)?.try_into().ok()
}

fn angle(data: &Compound, name: &str) -> Option<f32> {
    let n = data.get(name)?.as_f64()? as f32;
    n.is_finite().then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_level_gzip_requires_exactly_one_member_without_changing_live_decode() {
        let level = LevelData::from_root(
            "Owned world".into(),
            Compound::new().with("Data", Compound::new().with("Time", 37i64)),
        )
        .unwrap();
        let gzip = level.encode_gzip().unwrap();
        assert_eq!(
            LevelData::decode_gzip_single_member(&gzip).unwrap().time(),
            Some(37)
        );
        let with_suffix = [gzip.as_slice(), b"extra"].concat();
        let two_members = [gzip.as_slice(), gzip.as_slice()].concat();
        for additional in [with_suffix, two_members] {
            assert!(matches!(
                LevelData::decode_gzip_single_member(&additional),
                Err(LevelDataError::TrailingGzip)
            ));
            assert_eq!(LevelData::decode_gzip(&additional).unwrap().time(), Some(37));
        }
        assert!(LevelData::decode_gzip_single_member(&gzip[..gzip.len() - 1]).is_err());

        let large = LevelData::from_root(
            "Owned world".into(),
            Compound::new().with("Data", Compound::new().with("LevelName", "x".repeat(32_000))),
        )
        .unwrap();
        let compressed = large.encode_gzip().unwrap();
        assert!(compressed.len() < 4096);
        assert!(
            LevelData::decode_gzip_single_member(&compressed)
                .unwrap()
                .same_nbt(&large)
        );
        let with_extra = [compressed.as_slice(), b"x"].concat();
        assert!(matches!(
            LevelData::decode_gzip_single_member(&with_extra),
            Err(LevelDataError::TrailingGzip)
        ));
    }

    fn modern() -> LevelData {
        let spawn = Compound::new()
            .with("dimension", "minecraft:the_nether")
            .with("pos", Tag::List(List::Int(vec![-20, 64, -137])))
            .with("yaw", 45.0f32)
            .with("pitch", -15.0f32)
            .with("CustomSpawn", 91i32);
        let data = Compound::new()
            .with(
                "Version",
                Compound::new()
                    .with("Id", DATA_VERSION_1_21_11)
                    .with("Name", "1.21.11"),
            )
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("WorldGenSettings", Compound::new().with("seed", 758_129i64))
            .with("LevelName", "Мир 🌍")
            .with("Time", 456i64)
            .with("GameType", 0i32)
            .with("spawn", spawn);
        LevelData::from_root(
            String::new(),
            Compound::new()
                .with("Data", data)
                .with("UnknownRoot", Tag::IntArray(vec![3, -17])),
        )
        .unwrap()
    }

    #[test]
    fn modern_updates_roundtrip_and_preserve_unrelated_values() {
        let before = modern();
        let mut level = LevelData::decode_gzip(&before.encode_gzip().unwrap()).unwrap();
        assert_eq!(level, before);
        assert_eq!(level.day_time(), Some(456));
        assert_eq!(level.level_name(), Some("Мир 🌍"));
        let mut spawn = level.spawn().unwrap();
        assert_eq!(spawn.position, BlockPos::new(-20, 64, -137));
        assert_eq!(spawn.dimension.as_str(), "minecraft:the_nether");
        spawn.position = BlockPos::new(-8, -14, 123);
        level.set_spawn(spawn.clone()).unwrap();
        level.set_time(25_003, 5);
        level.set_game_mode(GameMode::Creative);
        let level = LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap();
        assert_eq!(level.time(), Some(25_003));
        assert_eq!(level.day_time(), Some(5));
        assert_eq!(level.game_mode(), Some(GameMode::Creative));
        assert_eq!(level.spawn(), Some(spawn));
        assert_eq!(level.data_version(), Some(DATA_VERSION_1_21_11));
        assert_eq!(level.root().get("UnknownRoot"), before.root().get("UnknownRoot"));
        assert_eq!(level.data().get("Version"), before.data().get("Version"));
        assert_eq!(
            level.data().get("WorldGenSettings"),
            before.data().get("WorldGenSettings")
        );
        assert_eq!(
            level.data().get_compound("spawn").unwrap().get_i64("CustomSpawn"),
            Some(91)
        );
    }

    #[test]
    #[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
    fn vanilla_level_dat_reopens_changed_spawn_and_preserved_metadata() {
        let dir = std::env::temp_dir().join(format!("morecore-vanilla-level-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("level.dat");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/LevelDatInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let run = |operation: &str| {
            let output = std::process::Command::new(&java)
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(&path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "vanilla {operation} failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        };
        run("write");
        let mut world = LevelData::read(&path).unwrap();
        assert_eq!(world.level_name(), Some("Мир 🌍"));
        assert_eq!(world.data_version(), Some(DATA_VERSION_1_21_11));
        assert_eq!(world.time(), Some(456));
        assert_eq!(world.day_time(), Some(321));
        let initial = world.spawn().unwrap();
        assert_eq!(initial.dimension.as_str(), "minecraft:the_nether");
        assert_eq!(initial.position, BlockPos::new(-20, 64, -137));
        assert_eq!((initial.yaw, initial.pitch), (45.0, -15.0));

        world
            .set_spawn(LevelSpawn {
                position: BlockPos::new(-244, 73, 127),
                dimension: Identifier::vanilla("the_end"),
                yaw: 87.5,
                pitch: 20.25,
            })
            .unwrap();
        world.set_time(25_003, 5);
        world.set_game_mode(GameMode::Creative);
        world.write_atomic(&path).unwrap();
        run("verify");

        let source = LevelData::from_root(
            String::new(),
            Compound::new().with(
                "Data",
                Compound::new()
                    .with("DataVersion", DATA_VERSION_1_21_11)
                    .with("Time", 12_345i32)
                    .with(
                        "spawn",
                        Compound::new()
                            .with("dimension", "minecraft:overworld")
                            .with("pos", Tag::List(List::Int(vec![0, 64, 0])))
                            .with("yaw", 27.125f64)
                            .with("pitch", -0.0f32)
                            .with("SourceOnly", 91i32),
                    ),
            ),
        )
        .unwrap();
        let mut imported = modern();
        imported
            .copy_imported_overworld_spawn(&source, BlockPos::new(-8, 63, 24))
            .unwrap();
        imported.copy_imported_clocks(&source).unwrap();
        imported.write_atomic(&path).unwrap();
        assert_eq!(source.spawn().unwrap().position, BlockPos::new(0, 64, 0));
        let reopened = LevelData::read(&path).unwrap();
        assert_eq!(reopened.spawn().unwrap().pitch.to_bits(), (-0.0f32).to_bits());
        run("verify-imported-overworld-spawn");
    }

    #[test]
    fn import_keeps_clock_tag_types_and_inheritance_without_mutating_sources() {
        let mut source = modern();
        source.data_mut().insert("Time", 42i32);
        source.data_mut().insert("DayTime", -7i16);
        let mut output = modern();
        output.copy_imported_clocks(&source).unwrap();
        assert_eq!(output.data().get("Time"), Some(&Tag::Int(42)));
        assert_eq!(output.data().get("DayTime"), Some(&Tag::Short(-7)));
        source.data_mut().remove("DayTime");
        output.copy_imported_clocks(&source).unwrap();
        output.set_checkpoint_clocks(42, 42);
        assert!(output.data().get("DayTime").is_none());
        assert_eq!(output.day_time(), Some(42));
        let before = output.clone();
        source.data_mut().insert("DayTime", "invalid");
        assert!(output.copy_imported_clocks(&source).is_err());
        assert!(output.same_nbt(&before));
    }

    #[test]
    fn legacy_stays_legacy_and_reports_unrepresentable_spawn() {
        let data = Compound::new()
            .with("DataVersion", DATA_VERSION_1_16_5)
            .with("SpawnX", 123i32)
            .with("SpawnY", 69i32)
            .with("SpawnZ", -475i32);
        let mut level =
            LevelData::from_root(String::from("legacy"), Compound::new().with("Data", data)).unwrap();
        let mut spawn = level.spawn().unwrap();
        assert_eq!(spawn.yaw, 0.0);
        spawn.position.x = -73;
        spawn.yaw = 123.0;
        level.set_spawn(spawn.clone()).unwrap();
        assert_eq!(level.spawn(), Some(spawn.clone()));
        assert!(level.data().get("spawn").is_none());
        assert_eq!(level.data_version(), Some(DATA_VERSION_1_16_5));
        spawn.pitch = 2.0;
        assert!(matches!(
            level.set_spawn(spawn),
            Err(LevelDataError::UnrepresentableLegacySpawn)
        ));
        assert_eq!(
            LevelData::decode_gzip(&level.encode_gzip().unwrap())
                .unwrap()
                .root_name(),
            "legacy"
        );
    }

    #[test]
    fn legacy_spawn_distinguishes_an_omitted_angle_from_a_malformed_one() {
        let coords = Compound::new()
            .with("DataVersion", DATA_VERSION_1_16_5)
            .with("SpawnX", -24i32)
            .with("SpawnY", 70i32)
            .with("SpawnZ", 31i32);
        let fixture = |data: Compound| {
            let level = LevelData::from_root("Legacy".into(), Compound::new().with("Data", data)).unwrap();
            LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap()
        };
        assert_eq!(fixture(coords.clone()).spawn().unwrap().yaw, 0.0);
        let retained = fixture(coords.clone().with("SpawnAngle", -0.0f32));
        assert_eq!(retained.spawn().unwrap().yaw.to_bits(), (-0.0f32).to_bits());
        for malformed in [
            Tag::String("45".into()),
            Tag::Float(f32::NAN),
            Tag::Double(f64::INFINITY),
        ] {
            let document = fixture(coords.clone().with("SpawnAngle", malformed));
            assert!(document.spawn().is_none());
        }
    }

    #[test]
    fn versioned_spawn_does_not_consult_the_other_formats_fields() {
        let coords = Compound::new()
            .with("SpawnX", -24i32)
            .with("SpawnY", 70i32)
            .with("SpawnZ", 31i32);
        let fixture = |data: Compound| {
            let level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
            LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap()
        };
        let modern_spawn = modern().data().get_compound("spawn").unwrap().clone();
        assert!(
            fixture(coords.clone().with("DataVersion", DATA_VERSION_1_21_11))
                .spawn()
                .is_none()
        );
        for version in [DATA_VERSION_1_16_5, DATA_VERSION_1_21_4] {
            let old = fixture(
                coords
                    .clone()
                    .with("DataVersion", version)
                    .with("spawn", modern_spawn.clone()),
            );
            assert_eq!(old.spawn().unwrap().position, BlockPos::new(-24, 70, 31));
            let new_only = fixture(
                Compound::new()
                    .with("DataVersion", version)
                    .with("spawn", modern_spawn.clone()),
            );
            assert!(new_only.spawn().is_none());
        }
        let current = fixture(
            coords
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("spawn", modern_spawn),
        );
        assert_eq!(current.spawn().unwrap().position, BlockPos::new(-20, 64, -137));
    }

    #[test]
    fn managed_spawn_move_preserves_exact_rotation_and_position_shape() {
        let spawn = Compound::new()
            .with("dimension", "minecraft:overworld")
            .with("pos", Tag::List(List::Int(vec![0, 4, 0])))
            .with("yaw", 45.125f64)
            .with("pitch", -0.0f32)
            .with("CustomSpawn", 91i32);
        let data = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("spawn", spawn.clone());
        let mut level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
        let position = BlockPos::new(-8, 63, 24);
        level.set_checkpoint_spawn_position(position).unwrap();
        let reopened = LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap();
        assert_eq!(reopened.spawn().unwrap().position, position);
        assert_eq!(reopened.spawn().unwrap().pitch.to_bits(), (-0.0f32).to_bits());
        let actual = reopened.data().get_compound("spawn").unwrap();
        assert_eq!(actual, &spawn.with("pos", Tag::List(List::Int(vec![-8, 63, 24]))));
        assert!(matches!(actual.get("yaw"), Some(Tag::Double(n)) if n.to_bits() == 45.125f64.to_bits()));
    }

    #[test]
    fn omitted_day_clock_uses_age_but_present_malformed_clock_is_refused() {
        let age = 9_000_000_000i64;
        let fixture = |clock: Option<Tag>| {
            let mut data = Compound::new()
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("Time", age);
            if let Some(clock) = clock {
                data.insert("DayTime", clock);
            }
            let level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
            LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap()
        };
        assert_eq!(fixture(None).day_time(), Some(age));
        assert_eq!(fixture(Some(Tag::Long(-17))).day_time(), Some(-17));
        for malformed in [Tag::String("42".into()), Tag::Double(42.0)] {
            let level = fixture(Some(malformed.clone()));
            assert_eq!(level.time(), Some(age));
            assert_eq!(level.day_time(), None);
            assert_eq!(level.data().get("DayTime"), Some(&malformed));
        }
    }

    #[test]
    fn managed_clock_updates_preserve_untouched_encodings_and_inheritance() {
        let fixture = |explicit: bool| {
            let mut data = Compound::new().with("Time", 6_000i32);
            if explicit {
                data.insert("DayTime", 127i16);
            }
            LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap()
        };
        let roundtrip = |level: LevelData| LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap();

        let mut explicit = fixture(true);
        explicit.set_checkpoint_clocks(6_001, 127);
        let explicit = roundtrip(explicit);
        assert_eq!(explicit.data().get("Time"), Some(&Tag::Long(6_001)));
        assert_eq!(explicit.data().get("DayTime"), Some(&Tag::Short(127)));

        let mut explicit = fixture(true);
        explicit.set_checkpoint_clocks(6_000, 128);
        let explicit = roundtrip(explicit);
        assert_eq!(explicit.data().get("Time"), Some(&Tag::Int(6_000)));
        assert_eq!(explicit.data().get("DayTime"), Some(&Tag::Long(128)));

        let mut inherited = fixture(false);
        inherited.set_checkpoint_clocks(6_001, 6_001);
        let mut inherited = roundtrip(inherited);
        assert!(inherited.data().get("DayTime").is_none());
        assert_eq!(inherited.day_time(), Some(6_001));
        inherited.set_checkpoint_clocks(6_002, 6_001);
        assert_eq!(
            roundtrip(inherited).data().get("DayTime"),
            Some(&Tag::Long(6_001))
        );
    }

    #[test]
    fn bad_gzip_and_trailing_nbt_are_rejected() {
        let mut bytes = modern().encode_gzip().unwrap();
        bytes.truncate(bytes.len() - 3);
        assert!(matches!(
            LevelData::decode_gzip(&bytes),
            Err(LevelDataError::InvalidGzip)
        ));
        let mut raw = Vec::new();
        write_named(&mut raw, "", modern().root()).unwrap();
        raw.push(42);
        let mut deflater = Compressor::new(CompressionLvl::default());
        let mut bytes = vec![0; deflater.gzip_compress_bound(raw.len())];
        let size = deflater.gzip_compress(&raw, &mut bytes).unwrap();
        assert!(matches!(
            LevelData::decode_gzip(&bytes[..size]),
            Err(LevelDataError::TrailingNbt)
        ));
    }

    #[test]
    fn exact_level_nbt_compares_nested_float_bits_after_roundtrip() {
        let fixture = |float, double| {
            let entries = List::Compound(vec![
                Compound::new()
                    .with("float", float)
                    .with("nested", List::List(vec![List::Double(vec![double])])),
            ]);
            LevelData::from_root(
                "owned".into(),
                Compound::new().with("Data", Compound::new().with("Fixture", entries)),
            )
            .unwrap()
        };
        let nan = f32::from_bits(0x7fc0_0001);
        let original = fixture(nan, 0.0);
        let decoded = LevelData::decode_gzip(&original.encode_gzip().unwrap()).unwrap();
        assert!(original.same_nbt(&decoded));
        assert!(!original.same_nbt(&fixture(nan, -0.0)));
        assert!(!original.same_nbt(&fixture(f32::from_bits(0x7fc0_0002), 0.0)));
        assert!(!fixture(0.0, 0.0).same_nbt(&fixture(-0.0, 0.0)));
    }

    #[test]
    fn level_decode_refuses_duplicate_retained_fields() {
        let mut nbt = Vec::new();
        write_named(
            &mut nbt,
            "",
            &Compound::new().with("Data", Compound::new()).with("Fixture", 3i8),
        )
        .unwrap();
        let duplicate = b"\x01\x00\x07Fixture\x07";
        nbt.splice(nbt.len() - 1..nbt.len() - 1, duplicate.iter().copied());
        let mut deflater = Compressor::new(CompressionLvl::default());
        let mut gzip = vec![0; deflater.gzip_compress_bound(nbt.len())];
        let size = deflater.gzip_compress(&nbt, &mut gzip).unwrap();
        assert!(matches!(
            LevelData::decode_gzip(&gzip[..size]),
            Err(LevelDataError::DuplicateNbtKeys)
        ));
    }

    #[test]
    fn gzip_expansion_is_bounded() {
        let raw = vec![0; MAX_NBT + 1];
        let mut deflater = Compressor::new(CompressionLvl::default());
        let mut bytes = vec![0; deflater.gzip_compress_bound(raw.len())];
        let size = deflater.gzip_compress(&raw, &mut bytes).unwrap();
        assert!(matches!(
            LevelData::decode_gzip(&bytes[..size]),
            Err(LevelDataError::DecompressedLimit)
        ));
        assert!(matches!(
            LevelData::decode_gzip(&vec![0; MAX_COMPRESSED + 1]),
            Err(LevelDataError::CompressedLimit)
        ));
    }

    #[test]
    fn checked_level_handle_reads_complete_gzip_after_prior_cursor_use() {
        let dir =
            std::env::temp_dir().join(format!("morecore-leveldat-cursor-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("level.dat");
        modern().write_atomic(&path).unwrap();
        let original = fs::read(&path).unwrap();
        let mut file = File::open(&path).unwrap();
        let mut header = [0; 2];
        file.read_exact(&mut header).unwrap();
        assert_eq!(header, [0x1f, 0x8b]);
        for _ in 0..2 {
            let bytes = LevelData::read_gzip_handle(&file).unwrap();
            assert_eq!(bytes, original);
            LevelData::decode_gzip(&bytes).unwrap();
        }
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn named_level_read_refuses_completed_replacement_after_payload_read() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-leveldat-replacement-read-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("level.dat");
        let original = modern();
        original.write_atomic(&path).unwrap();
        let mut next = original.clone();
        next.set_checkpoint_clocks(123, 456);
        let result = LevelData::read_gzip_bytes_from(&path, |held| {
            let bytes = LevelData::read_gzip_handle(held)?;
            assert!(LevelData::decode_gzip(&bytes)?.same_nbt(&original));
            next.write_atomic(&path)?;
            Ok(bytes)
        });
        assert!(matches!(
            result,
            Err(LevelDataError::Io(error)) if error.to_string() == "level.dat changed while reading"
        ));
        assert!(LevelData::read(&path).unwrap().same_nbt(&next));
    }

    #[test]
    fn held_level_gzip_refuses_file_growth_after_complete_read() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-leveldat-size-read-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("level.dat");
        modern().write_atomic(&path).unwrap();
        let original = fs::read(&path).unwrap();
        let input = File::open(&path).unwrap();
        let mut editor = OpenOptions::new().append(true).open(&path).unwrap();
        let result = LevelData::read_gzip_handle_with(&input, |mut file, len| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            assert_eq!(len, original.len() as u64);
            assert_eq!(bytes, original);
            editor.write_all(b"later")?;
            editor.sync_all()?;
            Ok(bytes)
        });
        assert!(matches!(
            result,
            Err(LevelDataError::Io(error))
                if error.kind() == io::ErrorKind::InvalidData
                    && error.to_string() == "level.dat changed while reading"
        ));
        assert_eq!(fs::read(&path).unwrap(), [original.as_slice(), b"later"].concat());
        drop(editor);
        OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(original.len() as u64)
            .unwrap();
        assert_eq!(LevelData::read_gzip_handle(&input).unwrap(), original);
    }

    #[test]
    fn level_paths_must_be_regular_before_read_or_atomic_replacement() {
        let dir = std::env::temp_dir().join(format!("morecore-leveldat-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("level.dat");
        let level = modern();
        let invalid = |e| matches!(e, LevelDataError::Io(e) if e.kind() == io::ErrorKind::InvalidData);

        fs::create_dir(&path).unwrap();
        assert!(invalid(LevelData::read(&path).unwrap_err()));
        assert!(invalid(level.write_atomic(&path).unwrap_err()));
        assert!(path.is_dir());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir(&path).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let missing = dir.join("missing.dat");
            symlink(&missing, &path).unwrap();
            assert!(invalid(LevelData::read(&path).unwrap_err()));
            assert!(invalid(level.write_atomic(&path).unwrap_err()));
            assert_eq!(fs::read_link(&path).unwrap(), missing);
            assert!(!missing.exists());
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
            fs::remove_file(&path).unwrap();
        }

        level.write_atomic(&path).unwrap();
        assert_eq!(LevelData::read(&path).unwrap(), level);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn level_atomic_replace_reports_visible_unconfirmed_directory_failure() {
        let dir = std::env::temp_dir().join(format!("morecore-leveldat-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("level.dat");
        let before = LevelData::from_root(
            String::new(),
            Compound::new().with("Data", Compound::new().with("Time", 123i64)),
        )
        .unwrap();
        before.write_atomic(&path).unwrap();
        let level = modern();
        let error = level
            .write_atomic_with_directory_fence(&path, |parent| {
                assert_eq!(parent, dir);
                assert_eq!(LevelData::read(&path).unwrap(), level);
                Err(io::Error::other("fixture directory fence failure"))
            })
            .unwrap_err();
        assert!(matches!(
            error,
            LevelDataError::VisibleUnconfirmed(error)
                if error.to_string() == "fixture directory fence failure"
        ));
        assert_eq!(LevelData::read(&path).unwrap(), level);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn direct_level_atomic_replace_refuses_foreign_snapshot_after_fence() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-leveldat-replace-fence-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("level.dat");
        let before = modern();
        before.write_atomic(&path).unwrap();
        let mut pending = before.clone();
        pending.set_level_name("Pending snapshot".into());
        let mut foreign = before;
        foreign.set_level_name("Foreign snapshot".into());
        let mut preserved = None;
        let result = pending.write_atomic_with_directory_fence(&path, |parent| {
            assert_eq!(parent, dir);
            assert!(pending.same_nbt(&LevelData::read(&path).unwrap()));
            foreign.write_atomic(&path).unwrap();
            preserved = Some(fs::read(&path)?);
            Ok(())
        });
        assert!(matches!(
            result,
            Err(LevelDataError::VisibleUnconfirmed(error))
                if error.to_string() == "level.dat changed before atomic replacement confirmation"
        ));
        assert_eq!(fs::read(&path).unwrap(), preserved.unwrap());
        assert!(foreign.same_nbt(&LevelData::read(&path).unwrap()));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn direct_level_atomic_replace_refuses_byte_identical_replacement_after_fence() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-leveldat-identical-fence-{:016x}",
            rand::random::<u64>()
        ));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let path = dir.join("level.dat");
        let level = modern();
        let result = level.write_atomic_with_directory_fence(&path, |_| {
            let bytes = fs::read(&path)?;
            let other = dir.join("other.dat");
            fs::write(&other, &bytes)?;
            fs::rename(&other, &path)?;
            assert_eq!(fs::read(&path)?, bytes);
            Ok(())
        });
        assert!(matches!(
            result,
            Err(LevelDataError::VisibleUnconfirmed(error))
                if error.to_string() == "level.dat was replaced before atomic replacement confirmation"
        ));
        assert!(level.same_nbt(&LevelData::read(&path).unwrap()));
        level.write_atomic(&path).unwrap();
    }

    #[test]
    fn atomic_replace_preserves_previously_saved_file_on_encoding_failure() {
        let dir = std::env::temp_dir().join(format!("morecore-leveldat-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("level.dat");
        let mut level = modern();
        level.write_atomic(&path).unwrap();
        assert_eq!(LevelData::read(&path).unwrap(), level);
        level.set_level_name("Second".into());
        level.write_atomic(&path).unwrap();
        assert_eq!(LevelData::read(&path).unwrap(), level);
        let mut too_big = level.clone();
        too_big.set_level_name("x".repeat(66_000));
        assert!(matches!(
            too_big.write_atomic(&path),
            Err(LevelDataError::Nbt(NbtError::StringTooLong))
        ));
        assert_eq!(LevelData::read(&path).unwrap(), level);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
