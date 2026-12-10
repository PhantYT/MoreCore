//! Startup/shutdown metadata for explicitly opted-in, MoreCore-created flat test worlds.
//!
//! The managed directory is fixed under the server instance. It is not a vanilla import path:
//! an existing directory must contain our marker and matching level.dat identity. The lock
//! coordinates other MoreCore processes only; never run vanilla against a live MoreCore world.
//! Disk operations block and must run before/after the tick loop or on a storage worker.

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use morecore_data::{BIOMES, BlockState};
use morecore_nbt::{Compound, List, Tag};
use morecore_types::{BlockPos, Dimension, GameMode, Identifier};
use morecore_world::FlatSettings;

use super::level_data::{DATA_VERSION_1_21_11, LevelData, LevelDataError, LevelSpawn};

pub const WORLD_DIRECTORY: &str = "morecore-world";
const OWNER_FILE: &str = ".morecore-owner-v1";
const SESSION_FILE: &str = ".morecore-session.lock";
const LEVEL_FILE: &str = "level.dat";
const META_TAG: &str = "MoreCoreManaged";
const SCHEMA: i32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum PersistentLevelError {
    #[error("managed world I/O: {0}")]
    Io(#[from] io::Error),
    #[error("managed world level.dat: {0}")]
    Level(#[from] LevelDataError),
    #[error("refusing the existing managed world directory: {0}")]
    Unowned(&'static str),
    #[error(
        "MoreCore world is locked; if the previous server crashed, remove {SESSION_FILE} only after confirming that it is stopped"
    )]
    Locked,
    #[error("unsafe flat world profile for persistent mode: {0}")]
    Flat(&'static str),
    #[error(
        "flat world configuration changed; restore the original settings or start in a new server instance"
    )]
    FlatChanged,
    #[error("managed level.dat changed on disk; refusing to overwrite it")]
    StaleLevel,
    #[error("invalid managed level metadata: {0}")]
    Metadata(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorldMetadata {
    pub age: i64,
    pub day_time: i64,
    pub spawn: BlockPos,
    pub game_mode: GameMode,
}

/// Held from startup until all game and disk workers have stopped.
pub struct PersistentLevel {
    root: PathBuf,
    dimension: Dimension,
    level: LevelData,
    metadata: WorldMetadata,
    _session: WorldSession,
}

impl PersistentLevel {
    pub fn open(
        server_dir: &Path,
        flat: &FlatSettings,
        name: &str,
        game_mode: GameMode,
    ) -> Result<Self, PersistentLevelError> {
        Self::open_in_dimension(server_dir, flat, name, game_mode, Dimension::Overworld)
    }

    pub fn open_in_dimension(
        server_dir: &Path,
        flat: &FlatSettings,
        name: &str,
        game_mode: GameMode,
        dimension: Dimension,
    ) -> Result<Self, PersistentLevelError> {
        // Reject unrepresentable or changed worlds before a generator can run against their data.
        let profile = flat_profile(flat, dimension)?;
        if name.trim().is_empty() || name.len() > 256 {
            return Err(PersistentLevelError::Metadata(
                "world name must be nonempty and at most 256 bytes",
            ));
        }

        let directory = match dimension {
            Dimension::Overworld => WORLD_DIRECTORY,
            Dimension::Nether => "morecore-world-nether",
            Dimension::End => "morecore-world-end",
        };
        let root = server_dir.canonicalize()?.join(directory);
        let fresh = create_root(&root)?;
        if !fresh {
            require_dir(&root)?;
            require_file(&root.join(OWNER_FILE))?;
        }

        let session = WorldSession::acquire(&root)?;
        let level_path = root.join(LEVEL_FILE);
        let level = if fresh {
            let uid = format!("{:032x}", rand::random::<u128>());
            let level = new_level(flat, profile, name, game_mode, &uid, dimension)?;
            level.write_atomic(&level_path)?;
            // Publish ownership last. A failed initialization never allows adopting another file.
            create_owned_file(&root.join(OWNER_FILE), uid.as_bytes())?;
            sync_dir(&root);
            if let Some(parent) = root.parent() {
                sync_dir(parent);
            }
            level
        } else {
            check_optional_dir(&root.join("playerdata"))?;
            let terrain = match dimension {
                Dimension::Overworld => root.clone(),
                Dimension::Nether => root.join("DIM-1"),
                Dimension::End => root.join("DIM1"),
            };
            check_optional_dir(&terrain)?;
            check_optional_dir(&terrain.join("region"))?;
            require_file(&level_path)?;
            let uid = read_owner(&root.join(OWNER_FILE))?;
            let level = LevelData::read(&level_path)?;
            validate_managed(&level, &uid, flat, &profile, dimension)?;
            level
        };

        let metadata = extract(&level, dimension)?;
        Ok(Self {
            root,
            dimension,
            level,
            metadata,
            _session: session,
        })
    }

    pub fn world_root(&self) -> &Path {
        &self.root
    }

    pub fn metadata(&self) -> WorldMetadata {
        self.metadata
    }

    /// Keep the world identity, generation settings and all other unrelated NBT fields.
    ///
    /// The caller can give the world time/spawn/settings from its latest in-memory snapshot.
    /// Must be called off the tick loop. Conflicting edits by another process are rejected.
    pub fn save(&mut self, metadata: WorldMetadata) -> Result<(), PersistentLevelError> {
        validate_metadata(metadata, self.dimension)?;
        let path = self.root.join(LEVEL_FILE);
        require_file(&path)?;
        if LevelData::read(&path)? != self.level {
            return Err(PersistentLevelError::StaleLevel);
        }
        let mut next = self.level.clone();
        let mut spawn = next
            .spawn()
            .ok_or(PersistentLevelError::Metadata("world spawn"))?;
        spawn.position = metadata.spawn;
        next.set_spawn(spawn)?;
        next.set_time(metadata.age, metadata.day_time);
        next.set_game_mode(metadata.game_mode);
        next.write_atomic(&path)?;
        self.level = next;
        self.metadata = metadata;
        Ok(())
    }
}

fn flat_profile(flat: &FlatSettings, dimension: Dimension) -> Result<Compound, PersistentLevelError> {
    let bad = PersistentLevelError::Flat;
    if !(dimension.min_y()..dimension.min_y() + dimension.height() as i32).contains(&flat.base_y) {
        return Err(bad("flat-base-y must fit the selected dimension"));
    }
    let Some(biome) = BIOMES.get(usize::from(flat.biome)) else {
        return Err(bad("unknown biome ID"));
    };
    if flat.layers.is_empty() || flat.layers.len() > dimension.height() as usize {
        return Err(bad("invalid layer count"));
    }
    let mut layers = Vec::new();
    let mut used = (flat.base_y - dimension.min_y()) as u32;
    for layer in &flat.layers {
        if layer.height == 0 {
            return Err(bad("layers must have a positive height"));
        }
        used = used
            .checked_add(layer.height)
            .ok_or_else(|| bad("layer height overflow"))?;
        if used > dimension.height() {
            return Err(bad("layers exceed the selected dimension height"));
        }
        if !layer.block.is_valid() {
            return Err(bad("unknown block state"));
        }
        let name = layer.block.block().name;
        if BlockState::default_of(name) != Some(layer.block) {
            return Err(bad("vanilla flat settings cannot store block state properties"));
        }
        layers.push(vanilla_layer(&format!("minecraft:{name}"), layer.height as i32));
    }
    Ok(Compound::new()
        .with("base_y", flat.base_y)
        .with("biome", format!("minecraft:{biome}"))
        .with("layers", List::Compound(layers)))
}

fn vanilla_layer(name: &str, height: i32) -> Compound {
    Compound::new().with("block", name).with("height", height)
}

fn flat_stem(flat: &FlatSettings, profile: &Compound, dimension: Dimension) -> Compound {
    let Some(Tag::List(List::Compound(base_layers))) = profile.get("layers") else {
        unreachable!("validated profile builds a list of layers");
    };
    let mut layers = Vec::with_capacity(base_layers.len() + 1);
    let offset = flat.base_y - dimension.min_y();
    if offset > 0 {
        layers.push(vanilla_layer("minecraft:air", offset));
    }
    layers.extend(base_layers.iter().cloned());
    Compound::new().with("type", dimension.key()).with(
        "generator",
        Compound::new().with("type", "minecraft:flat").with(
            "settings",
            Compound::new()
                .with("biome", profile.get_str("biome").expect("validated biome name"))
                .with("features", false)
                .with("lakes", false)
                .with("layers", List::Compound(layers))
                .with("structure_overrides", List::String(Vec::new())),
        ),
    )
}

fn generation(flat: &FlatSettings, profile: &Compound, dimension: Dimension) -> Compound {
    let overworld = if dimension == Dimension::Overworld {
        flat_stem(flat, profile, dimension)
    } else {
        let default = FlatSettings::default();
        let profile = flat_profile(&default, Dimension::Overworld).expect("default overworld flat settings");
        flat_stem(&default, &profile, Dimension::Overworld)
    };
    let noise = |dimension: &str, settings: &str, source: Compound| {
        Compound::new().with("type", dimension).with(
            "generator",
            Compound::new()
                .with("type", "minecraft:noise")
                .with("settings", settings)
                .with("biome_source", source),
        )
    };
    let nether = noise(
        "minecraft:the_nether",
        "minecraft:nether",
        Compound::new()
            .with("type", "minecraft:multi_noise")
            .with("preset", "minecraft:nether"),
    );
    let end = noise(
        "minecraft:the_end",
        "minecraft:end",
        Compound::new().with("type", "minecraft:the_end"),
    );
    let mut dimensions = Compound::new()
        .with("minecraft:overworld", overworld)
        .with("minecraft:the_nether", nether)
        .with("minecraft:the_end", end);
    if dimension != Dimension::Overworld {
        dimensions.insert(dimension.key(), flat_stem(flat, profile, dimension));
    }
    Compound::new()
        .with("seed", 0i64)
        .with("bonus_chest", false)
        .with("generate_features", false)
        .with("dimensions", dimensions)
}

fn new_level(
    flat: &FlatSettings,
    profile: Compound,
    name: &str,
    game_mode: GameMode,
    uid: &str,
    dimension: Dimension,
) -> Result<LevelData, PersistentLevelError> {
    let worldgen = generation(flat, &profile, dimension);
    let mut marker = Compound::new()
        .with("schema", SCHEMA)
        .with("id", uid)
        .with("flat", profile);
    if dimension != Dimension::Overworld {
        marker.insert("dimension", dimension.key());
        marker.insert("min_y", dimension.min_y());
        marker.insert("height", dimension.height() as i32);
    }
    let data = Compound::new()
        .with("DataVersion", DATA_VERSION_1_21_11)
        .with("version", 19133i32)
        .with(
            "Version",
            Compound::new()
                .with("Id", DATA_VERSION_1_21_11)
                .with("Name", "1.21.11")
                .with("Snapshot", false)
                .with("Series", "main"),
        )
        .with("LevelName", name)
        .with("initialized", true)
        .with("LastPlayed", unix_millis())
        .with("Difficulty", 1i8)
        .with(
            "DataPacks",
            Compound::new()
                .with("Enabled", List::String(vec!["vanilla".into()]))
                .with("Disabled", List::String(Vec::new())),
        )
        .with("WorldGenSettings", worldgen)
        .with(META_TAG, marker);
    let mut level = LevelData::from_root(String::new(), Compound::new().with("Data", data))?;
    level.set_time(0, 6000);
    level.set_game_mode(game_mode);
    level.set_spawn(LevelSpawn {
        dimension: Identifier::parse(dimension.key()).expect("built-in dimension id"),
        position: BlockPos::new(0, flat.surface_y(), 0),
        yaw: 0.0,
        pitch: 0.0,
    })?;
    Ok(level)
}

fn validate_managed(
    level: &LevelData,
    uid: &str,
    flat: &FlatSettings,
    profile: &Compound,
    dimension: Dimension,
) -> Result<(), PersistentLevelError> {
    if level.data_version() != Some(DATA_VERSION_1_21_11) {
        return Err(PersistentLevelError::Unowned("unsupported level.dat DataVersion"));
    }
    let meta = level
        .data()
        .get_compound(META_TAG)
        .ok_or(PersistentLevelError::Unowned("missing identity in level.dat"))?;
    if meta.get_i64("schema") != Some(i64::from(SCHEMA)) || meta.get_str("id") != Some(uid) {
        return Err(PersistentLevelError::Unowned(
            "owner marker does not match level.dat",
        ));
    }
    let dimension_matches = if dimension == Dimension::Overworld {
        // The original overworld marker has no geometry fields.
        meta.get("dimension").is_none() && meta.get("min_y").is_none() && meta.get("height").is_none()
    } else {
        meta.get_str("dimension") == Some(dimension.key())
            && meta.get_i64("min_y") == Some(i64::from(dimension.min_y()))
            && meta.get_i64("height") == Some(i64::from(dimension.height()))
    };
    if !dimension_matches {
        return Err(PersistentLevelError::Unowned(
            "managed dimension fingerprint mismatch",
        ));
    }
    if meta.get_compound("flat") != Some(profile) {
        return Err(PersistentLevelError::FlatChanged);
    }
    let selected = level
        .data()
        .get_compound("WorldGenSettings")
        .and_then(|settings| settings.get_compound("dimensions"))
        .and_then(|dims| dims.get_compound(dimension.key()));
    let expected = generation(flat, profile, dimension);
    if selected
        != expected
            .get_compound("dimensions")
            .and_then(|dims| dims.get_compound(dimension.key()))
    {
        return Err(PersistentLevelError::FlatChanged);
    }
    Ok(())
}

fn extract(level: &LevelData, dimension: Dimension) -> Result<WorldMetadata, PersistentLevelError> {
    let missing = PersistentLevelError::Metadata;
    let spawn = level.spawn().ok_or_else(|| missing("world spawn"))?;
    if spawn.dimension.as_str() != dimension.key() {
        return Err(missing("managed world spawn has the wrong dimension"));
    }
    let data = WorldMetadata {
        age: level.time().ok_or_else(|| missing("Time"))?,
        day_time: level.day_time().ok_or_else(|| missing("DayTime"))?,
        spawn: spawn.position,
        game_mode: level.game_mode().ok_or_else(|| missing("GameType"))?,
    };
    validate_metadata(data, dimension)?;
    Ok(data)
}

fn validate_metadata(meta: WorldMetadata, dimension: Dimension) -> Result<(), PersistentLevelError> {
    if meta.age < 0 {
        return Err(PersistentLevelError::Metadata("negative world age"));
    }
    if meta.spawn.x.unsigned_abs() >= 30_000_000
        || meta.spawn.z.unsigned_abs() >= 30_000_000
        || !(dimension.min_y()..=dimension.min_y() + dimension.height() as i32).contains(&meta.spawn.y)
    {
        return Err(PersistentLevelError::Metadata(
            "spawn outside the selected dimension bounds",
        ));
    }
    Ok(())
}

const MULTIWORLD_DIRECTORY: &str = "morecore-multiworld";
const MULTIWORLD_MARKER: &str = ".morecore-multiworld-v1";
const MULTIWORLD_SIGNATURE: &[u8] = b"MoreCore managed multiworld v1\n";

/// Isolates grouped worlds from standalone saves. An incomplete bootstrap is never adopted.
/// Each child still requires its own identity and session lock, acquired in dimension order.
pub(super) fn multiworld_root(server_dir: &Path) -> Result<PathBuf, PersistentLevelError> {
    let parent = server_dir.canonicalize()?;
    let root = parent.join(MULTIWORLD_DIRECTORY);
    let marker = root.join(MULTIWORLD_MARKER);
    if create_root(&root)? {
        create_owned_file(&marker, MULTIWORLD_SIGNATURE)?;
        sync_dir(&root);
        sync_dir(&parent);
    } else {
        require_dir(&root)?;
        require_file(&marker)?;
        let mut signature = Vec::new();
        File::open(&marker)?
            .take((MULTIWORLD_SIGNATURE.len() + 1) as u64)
            .read_to_end(&mut signature)?;
        if signature != MULTIWORLD_SIGNATURE {
            return Err(PersistentLevelError::Unowned("invalid multiworld marker"));
        }
    }
    Ok(root)
}

fn create_root(root: &Path) -> Result<bool, io::Error> {
    let mut mkdir = DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        mkdir.mode(0o700);
    }
    match mkdir.create(root) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

fn require_dir(path: &Path) -> Result<(), PersistentLevelError> {
    if !path.symlink_metadata()?.file_type().is_dir() {
        return Err(PersistentLevelError::Unowned(
            "world directory cannot be a symbolic link or file",
        ));
    }
    Ok(())
}

fn check_optional_dir(path: &Path) -> Result<(), PersistentLevelError> {
    match path.symlink_metadata() {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(_) => Err(PersistentLevelError::Unowned(
            "not a real directory under the world root",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn require_file(path: &Path) -> Result<(), PersistentLevelError> {
    match path.symlink_metadata() {
        Ok(meta) if meta.file_type().is_file() => Ok(()),
        Ok(_) => Err(PersistentLevelError::Unowned(
            "not a regular ownership or level file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            Err(PersistentLevelError::Unowned("missing ownership or level file"))
        }
        Err(error) => Err(error.into()),
    }
}

fn read_owner(path: &Path) -> Result<String, PersistentLevelError> {
    let mut uid = String::new();
    File::open(path)?.take(33).read_to_string(&mut uid)?;
    if uid.len() != 32 || !uid.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(PersistentLevelError::Unowned("invalid owner marker"));
    }
    Ok(uid)
}

fn create_owned_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut f = options.open(path)?;
    if let Err(error) = f.write_all(contents).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Err(error) = File::open(path).and_then(|dir| dir.sync_all()) {
        tracing::warn!(%error, "cannot sync managed world directory");
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn unix_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| i64::try_from(time.as_millis()).unwrap_or(i64::MAX))
}

struct WorldSession {
    path: PathBuf,
    token: String,
}

impl WorldSession {
    fn acquire(root: &Path) -> Result<Self, PersistentLevelError> {
        let path = root.join(SESSION_FILE);
        let token = format!("{} {:032x}\n", std::process::id(), rand::random::<u128>());
        match create_owned_file(&path, token.as_bytes()) {
            Ok(()) => {
                sync_dir(root);
                Ok(Self { path, token })
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(PersistentLevelError::Locked),
            Err(error) => Err(error.into()),
        }
    }
}

impl Drop for WorldSession {
    fn drop(&mut self) {
        // Never unlink a different owner's lock if a human intervened while the server ran.
        let mut current = Vec::new();
        if File::open(&self.path)
            .and_then(|file| file.take(128).read_to_end(&mut current))
            .is_ok()
            && current == self.token.as_bytes()
        {
            if let Err(error) = fs::remove_file(&self.path) {
                tracing::warn!(%error, "cannot remove MoreCore's world session lock");
            } else if let Some(parent) = self.path.parent() {
                sync_dir(parent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "morecore-persistent-level-{:016x}",
                rand::random::<u64>()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn open(&self) -> Result<PersistentLevel, PersistentLevelError> {
            PersistentLevel::open(
                &self.0,
                &FlatSettings::default(),
                "Test world",
                GameMode::Creative,
            )
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn grouped_root_keeps_standalone_saves_separate_and_reopens() {
        let f = Fixture::new();
        let standalone = f.open().unwrap();
        let root = multiworld_root(&f.0).unwrap();
        assert_eq!(root, multiworld_root(&f.0).unwrap());
        assert_eq!(
            fs::read(root.join(MULTIWORLD_MARKER)).unwrap(),
            MULTIWORLD_SIGNATURE
        );
        assert!(
            fs::read_dir(&root)
                .unwrap()
                .all(|entry| entry.unwrap().file_name() == MULTIWORLD_MARKER)
        );
        let grouped =
            PersistentLevel::open(&root, &FlatSettings::default(), "Grouped", GameMode::Creative).unwrap();
        assert_ne!(grouped.world_root(), standalone.world_root());
        assert!(grouped.world_root().starts_with(&root));
    }

    #[test]
    fn grouped_root_never_claims_an_unmarked_or_wrongly_marked_directory() {
        let f = Fixture::new();
        let root = f.0.join(MULTIWORLD_DIRECTORY);
        fs::create_dir(&root).unwrap();
        let file = root.join("keep-me");
        fs::write(&file, b"existing bytes").unwrap();
        assert!(matches!(
            multiworld_root(&f.0),
            Err(PersistentLevelError::Unowned(_))
        ));
        let marker = root.join(MULTIWORLD_MARKER);
        assert!(!marker.exists());
        fs::write(&marker, b"not ours").unwrap();
        assert!(matches!(
            multiworld_root(&f.0),
            Err(PersistentLevelError::Unowned("invalid multiworld marker"))
        ));
        assert_eq!(fs::read(&file).unwrap(), b"existing bytes");
        assert_eq!(fs::read(&marker).unwrap(), b"not ours");
    }

    #[cfg(unix)]
    #[test]
    fn grouped_root_and_marker_must_not_be_symlinks() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let outside = Fixture::new();
        let root = f.0.join(MULTIWORLD_DIRECTORY);
        symlink(&outside.0, &root).unwrap();
        assert!(matches!(
            multiworld_root(&f.0),
            Err(PersistentLevelError::Unowned(_))
        ));
        assert!(fs::read_dir(&outside.0).unwrap().next().is_none());
        fs::remove_file(&root).unwrap();
        fs::create_dir(&root).unwrap();
        let outside_marker = outside.0.join(MULTIWORLD_MARKER);
        fs::write(&outside_marker, MULTIWORLD_SIGNATURE).unwrap();
        symlink(&outside_marker, root.join(MULTIWORLD_MARKER)).unwrap();
        assert!(matches!(
            multiworld_root(&f.0),
            Err(PersistentLevelError::Unowned(_))
        ));
    }

    #[test]
    fn new_world_restarts_with_saved_time_spawn_and_game_mode() {
        let f = Fixture::new();
        let mut world = f.open().unwrap();
        assert_eq!(world.metadata().spawn, BlockPos::new(0, 4, 0));
        assert_eq!(world.metadata().day_time, 6000);
        let before = LevelData::read(&world.world_root().join(LEVEL_FILE)).unwrap();
        let genesis = before.data().get("WorldGenSettings").unwrap().clone();

        // The metadata and runtime flat generator must put the first block at the same Y.
        let layers = genesis
            .as_compound()
            .unwrap()
            .get_compound("dimensions")
            .unwrap()
            .get_compound("minecraft:overworld")
            .unwrap()
            .get_compound("generator")
            .unwrap()
            .get_compound("settings")
            .unwrap()
            .get("layers")
            .unwrap();
        let Tag::List(List::Compound(layers)) = layers else {
            panic!("missing flat layers");
        };
        assert_eq!(layers[0].get_str("block"), Some("minecraft:air"));
        assert_eq!(layers[0].get_i64("height"), Some(64));
        assert_eq!(layers[1].get_str("block"), Some("minecraft:bedrock"));

        let saved = WorldMetadata {
            age: 4571,
            day_time: 9199,
            spawn: BlockPos::new(-19, 75, 4),
            game_mode: GameMode::Adventure,
        };
        world.save(saved).unwrap();
        drop(world);
        let reopened = f.open().unwrap();
        assert_eq!(reopened.metadata(), saved);
        assert_eq!(reopened.level.data().get("WorldGenSettings"), Some(&genesis));
    }

    #[test]
    fn dimension_roots_are_independent_and_restart_with_native_spawn_identity() {
        let f = Fixture::new();
        let mut overworld = f.open().unwrap();
        let open = |dimension| {
            PersistentLevel::open_in_dimension(
                &f.0,
                &FlatSettings::default(),
                "Test world",
                GameMode::Creative,
                dimension,
            )
        };
        let mut nether = open(Dimension::Nether).unwrap();
        let mut end = open(Dimension::End).unwrap();
        for (i, world, dim, dir) in [
            (0, &mut overworld, Dimension::Overworld, "morecore-world"),
            (1, &mut nether, Dimension::Nether, "morecore-world-nether"),
            (2, &mut end, Dimension::End, "morecore-world-end"),
        ] {
            assert!(world.world_root().ends_with(dir));
            assert_eq!(world.level.spawn().unwrap().dimension.as_str(), dim.key());
            let stem = world
                .level
                .data()
                .get_compound("WorldGenSettings")
                .unwrap()
                .get_compound("dimensions")
                .unwrap()
                .get_compound(dim.key())
                .unwrap();
            assert_eq!(stem.get_str("type"), Some(dim.key()));
            let generator = stem.get_compound("generator").unwrap();
            assert_eq!(generator.get_str("type"), Some("minecraft:flat"));
            let mut metadata = world.metadata();
            metadata.age = i;
            world.save(metadata).unwrap();
            assert!(matches!(open(dim), Err(PersistentLevelError::Locked)));
        }
        drop((overworld, nether, end));
        for (i, dim) in Dimension::ALL.into_iter().enumerate() {
            assert_eq!(open(dim).unwrap().metadata().age, i as i64);
        }
    }

    #[test]
    fn refuses_unowned_or_cross_dimension_roots() {
        let f = Fixture::new();
        let open = |dimension| {
            PersistentLevel::open_in_dimension(
                &f.0,
                &FlatSettings::default(),
                "Test world",
                GameMode::Creative,
                dimension,
            )
        };
        let nether = open(Dimension::Nether).unwrap();
        let src = nether.world_root().to_owned();
        drop(nether);
        let dst = f.0.join("morecore-world-end");
        fs::rename(src, &dst).unwrap();
        assert!(matches!(
            open(Dimension::End),
            Err(PersistentLevelError::Unowned(
                "managed dimension fingerprint mismatch"
            ))
        ));
        let level = dst.join(LEVEL_FILE);
        let original = fs::read(&level).unwrap();
        fs::remove_file(dst.join(OWNER_FILE)).unwrap();
        assert!(matches!(
            open(Dimension::End),
            Err(PersistentLevelError::Unowned(_))
        ));
        assert_eq!(fs::read(&level).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_at_either_component_of_dimension_region_chain() {
        use std::os::unix::fs::symlink;
        let f = Fixture::new();
        let outside = Fixture::new();
        let open = || {
            PersistentLevel::open_in_dimension(
                &f.0,
                &FlatSettings::default(),
                "Test world",
                GameMode::Creative,
                Dimension::Nether,
            )
        };
        let nether = open().unwrap();
        let dim = nether.world_root().join("DIM-1");
        drop(nether);
        symlink(&outside.0, &dim).unwrap();
        assert!(matches!(open(), Err(PersistentLevelError::Unowned(_))));
        fs::remove_file(&dim).unwrap();
        fs::create_dir(&dim).unwrap();
        symlink(&outside.0, dim.join("region")).unwrap();
        assert!(matches!(open(), Err(PersistentLevelError::Unowned(_))));
        assert!(fs::read_dir(&outside.0).unwrap().next().is_none());
    }

    #[test]
    fn session_excludes_second_owner_and_releases_lock_on_drop() {
        let f = Fixture::new();
        let world = f.open().unwrap();
        assert!(matches!(f.open(), Err(PersistentLevelError::Locked)));
        assert!(world.world_root().join(SESSION_FILE).is_file());
        let root = world.world_root().to_owned();
        drop(world);
        assert!(!root.join(SESSION_FILE).exists());
        assert!(f.open().is_ok());
    }

    #[test]
    fn refuses_unowned_directories_and_changed_flat_configuration() {
        let f = Fixture::new();
        let root = f.0.join(WORLD_DIRECTORY);
        fs::create_dir(&root).unwrap();
        fs::write(root.join(LEVEL_FILE), b"vanilla fixture").unwrap();
        assert!(matches!(f.open(), Err(PersistentLevelError::Unowned(_))));
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), b"vanilla fixture");
        fs::remove_dir_all(&root).unwrap();
        drop(f.open().unwrap());

        let changed = FlatSettings {
            base_y: -64,
            ..FlatSettings::default()
        };
        assert!(matches!(
            PersistentLevel::open(&f.0, &changed, "test", GameMode::Survival),
            Err(PersistentLevelError::FlatChanged)
        ));
        assert!(!root.join(SESSION_FILE).exists());
        fs::write(root.join(OWNER_FILE), "deadc0dedeadc0dedeadc0dedeadc0de").unwrap();
        assert!(matches!(
            f.open(),
            Err(PersistentLevelError::Unowned(
                "owner marker does not match level.dat"
            ))
        ));
    }

    #[test]
    fn conflicting_metadata_is_not_overwritten() {
        let f = Fixture::new();
        let mut world = f.open().unwrap();
        let path = world.world_root().join(LEVEL_FILE);
        let mut external = LevelData::read(&path).unwrap();
        external.set_level_name("Someone changed the level".into());
        external.write_atomic(&path).unwrap();
        assert!(matches!(
            world.save(world.metadata()),
            Err(PersistentLevelError::StaleLevel)
        ));
        assert_eq!(
            LevelData::read(&path).unwrap().level_name(),
            Some("Someone changed the level")
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_world_or_writable_subdirectory() {
        use std::os::unix::fs::symlink;
        let server = Fixture::new();
        let outside = Fixture::new();
        let root = server.0.join(WORLD_DIRECTORY);
        symlink(&outside.0, &root).unwrap();
        assert!(matches!(server.open(), Err(PersistentLevelError::Unowned(_))));
        assert!(fs::read_dir(&outside.0).unwrap().next().is_none());
        fs::remove_file(&root).unwrap();

        drop(server.open().unwrap());
        symlink(&outside.0, root.join("region")).unwrap();
        assert!(matches!(server.open(), Err(PersistentLevelError::Unowned(_))));
        assert!(!root.join(SESSION_FILE).exists());
    }
}
