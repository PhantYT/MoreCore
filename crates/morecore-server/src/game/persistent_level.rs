//! Startup/shutdown metadata for explicitly opted-in, MoreCore-created flat test worlds.
//!
//! The managed directory is fixed under the server instance. It is not a vanilla import path:
//! an existing directory must contain our marker and matching level.dat identity. The lock
//! coordinates other MoreCore processes only; never run vanilla against a live MoreCore world.
//! Disk operations block and must run before/after the tick loop or on a storage worker.

use std::{
    borrow::Cow,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use morecore_data::{BIOMES, BlockState};
use morecore_nbt::{Compound, List, Tag};
use morecore_types::{BlockPos, ChunkPos, Dimension, GameMode, Identifier};
use morecore_world::FlatSettings;

use super::chest_journal_file::read_pending;
use super::level_data::{DATA_VERSION_1_21_11, LevelData, LevelDataError, LevelSpawn};

pub const WORLD_DIRECTORY: &str = "morecore-world";
const OWNER_FILE: &str = ".morecore-owner-v1";
const SESSION_FILE: &str = ".morecore-session.lock";
const LEVEL_FILE: &str = "level.dat";
const META_TAG: &str = "MoreCoreManaged";
const SCHEMA: i32 = 1;
const FORCED_CHUNKS_TAG: &str = "forced_chunks_v1";
pub const MAX_FORCED_CHUNKS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum PersistentLevelError {
    #[error("multiworld marker is visible, but directory durability at {path:?} was not confirmed: {source}")]
    MultiworldUnconfirmed {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("managed world not admitted; directory durability at {path:?} was not confirmed: {source}")]
    WorldAdmissionUnconfirmed {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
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
    #[error("managed world session lock changed or disappeared; refusing to checkpoint level.dat")]
    LostSession,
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
    #[error("invalid managed forced chunk registry: {0}")]
    ForcedChunks(&'static str),
    #[error("unresolved chest transfer journal in {root:?}; startup refused, journal preserved")]
    PendingChestJournal { root: PathBuf },
    #[error("cannot safely check chest transfer journal in {root:?}; startup refused: {source}")]
    ChestJournalCheck {
        root: PathBuf,
        #[source]
        source: io::Error,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorldMetadata {
    pub age: i64,
    pub day_time: i64,
    pub spawn: BlockPos,
    pub game_mode: GameMode,
}

/// Exclusive access to an existing stopped managed dimension for offline
/// recovery. It accepts a pending journal but neither interprets nor removes
/// it. It cannot adopt a vanilla save and must never overlap a running server.
pub struct OfflineWorldLease {
    root: PathBuf,
    dimension: Dimension,
    _session: WorldSession,
}

impl OfflineWorldLease {
    pub fn acquire(root: &Path, dimension: Dimension) -> Result<Self, PersistentLevelError> {
        let root = checked_offline_root(root)?;
        let owner_path = root.join(OWNER_FILE);
        let level_path = root.join(LEVEL_FILE);
        require_file(&owner_path)?;
        require_file(&level_path)?;
        let session = WorldSession::acquire(&root)?;
        // Read and validate the metadata only while holding the same lock as
        // normal startup. Any error below releases just this session.
        require_file(&owner_path)?;
        require_file(&level_path)?;
        let uid = read_owner(&owner_path)?;
        let level = LevelData::read(&level_path)?;
        let marker = owned_marker(&level, &uid)?;
        if dimension == Dimension::Overworld
            && ["dimension", "min_y", "height"]
                .iter()
                .any(|key| marker.get(key).is_some())
        {
            return Err(PersistentLevelError::Unowned(
                "unexpected Overworld dimension fingerprint",
            ));
        }
        let terrain = dimension_terrain_root(&root, dimension);
        match marker.get("terrain") {
            None => {
                let profile = marker
                    .get_compound("flat")
                    .ok_or(PersistentLevelError::Unowned("missing managed flat profile"))?;
                let flat = offline_flat_settings(profile, dimension)?;
                validate_managed(&level, &uid, &flat, &flat_profile(&flat, dimension)?, dimension)?;
                check_optional_dir(&terrain)?;
                check_optional_dir(&terrain.join("region"))?;
            }
            Some(Tag::String(kind)) if kind == "pregen-only" => {
                validate_pregen(&level, marker, dimension)?;
                require_dir(&terrain)?;
                require_dir(&terrain.join("region"))?;
            }
            Some(_) => {
                return Err(PersistentLevelError::Unowned("unknown managed terrain mode"));
            }
        }
        check_optional_dir(&root.join("playerdata"))?;
        extract(&level, dimension)?;
        Ok(Self {
            root,
            dimension,
            _session: session,
        })
    }

    /// Recheck the acquired session immediately before offline mutations.
    pub fn verify(&self) -> Result<(), PersistentLevelError> {
        self._session.verify()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn dimension(&self) -> Dimension {
        self.dimension
    }
}

fn checked_offline_root(root: &Path) -> Result<PathBuf, PersistentLevelError> {
    if root.as_os_str().is_empty() {
        return Err(PersistentLevelError::Unowned("missing explicit world root"));
    }
    let absolute = if root.is_absolute() {
        root.to_owned()
    } else {
        std::env::current_dir()?.join(root)
    };
    let mut checked = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                return Err(PersistentLevelError::Unowned("world root uses parent traversal"));
            }
            Component::CurDir => continue,
            Component::Prefix(_) | Component::RootDir => checked.push(component.as_os_str()),
            Component::Normal(name) => {
                checked.push(name);
                require_dir(&checked)?;
            }
        }
    }
    require_dir(&checked)?;
    Ok(checked)
}

fn offline_flat_settings(
    profile: &Compound,
    dimension: Dimension,
) -> Result<FlatSettings, PersistentLevelError> {
    use morecore_world::FlatLayer;

    let invalid = PersistentLevelError::Unowned("invalid retained flat profile");
    let (Some(Tag::Int(base_y)), Some(Tag::List(List::Compound(layers))), Some(biome)) = (
        profile.get("base_y"),
        profile.get("layers"),
        profile.get_str("biome").and_then(morecore_data::biome_by_name),
    ) else {
        return Err(invalid);
    };
    if layers.is_empty() || layers.len() > dimension.height() as usize {
        return Err(invalid);
    }
    let mut parsed = Vec::with_capacity(layers.len());
    for layer in layers {
        let (Some(Tag::Int(height)), Some(block)) = (
            layer.get("height"),
            layer.get_str("block").and_then(BlockState::default_of),
        ) else {
            return Err(invalid);
        };
        if *height <= 0 {
            return Err(invalid);
        }
        parsed.push(FlatLayer {
            height: *height as u32,
            block,
        });
    }
    Ok(FlatSettings {
        layers: parsed,
        biome,
        base_y: *base_y,
    })
}

/// Held from startup until all game and disk workers have stopped.
pub struct PersistentLevel {
    root: PathBuf,
    dimension: Dimension,
    level: LevelData,
    metadata: WorldMetadata,
    directory_sync_pending: bool,
    _session: WorldSession,
}

// This private witness is Linux-only: /proc/self/fd roots safe std opens
// in the held directory without expanding the crate's no-unsafe boundary.
#[cfg(target_os = "linux")]
mod paired_root_witness {
    use super::*;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

    use crate::game::pair_checkpoint_recovery::CheckpointWorldId;

    const MARKER: &str = ".morecore-paired-owner-v1";
    const MARKER_MAGIC: &[u8; 8] = b"MCPROOT1";

    /// This registration comes from a separately trusted owner database, not
    /// the world or its marker. No registration path is implemented here.
    #[allow(dead_code)]
    struct Registration {
        directory: (u64, u64),
        world: [u8; 32],
        owner: [u8; 32],
    }

    #[allow(dead_code)]
    struct Proof<'a> {
        _level: &'a PersistentLevel,
        _directory: File,
        id: CheckpointWorldId,
    }

    fn key(meta: &fs::Metadata) -> (u64, u64) {
        (meta.dev(), meta.ino())
    }

    #[allow(dead_code)]
    fn prove<'a>(
        level: &'a PersistentLevel,
        trusted: &Registration,
    ) -> Result<Proof<'a>, PersistentLevelError> {
        let (directory, id) = prove_session_root(&level.root, &level._session, trusted)?;
        Ok(Proof {
            _level: level,
            _directory: directory,
            id,
        })
    }

    #[allow(dead_code)]
    fn prove_session_root(
        root: &Path,
        session: &WorldSession,
        trusted: &Registration,
    ) -> Result<(File, CheckpointWorldId), PersistentLevelError> {
        let reject = || PersistentLevelError::Unowned("paired checkpoint root identity mismatch");
        let id = CheckpointWorldId::from_registered_bytes(trusted.world).ok_or_else(reject)?;
        let owner = std::str::from_utf8(&trusted.owner).map_err(|_| reject())?;
        if !owner.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(reject());
        }
        session.verify()?;
        let directory = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(root)?;
        if key(&directory.metadata()?) != trusted.directory {
            return Err(reject());
        }
        let held = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
        // Refuse environments without a functioning procfd alias.
        if key(&held.metadata()?) != trusted.directory {
            return Err(reject());
        }
        let read_exact_prefix = |name, limit| -> io::Result<Vec<u8>> {
            let mut out = Vec::new();
            open_ordinary_source_read_handle(&held.join(name))?
                .take(limit)
                .read_to_end(&mut out)?;
            Ok(out)
        };
        let observed = read_exact_prefix(MARKER, 73)?;
        let mut expected = [0; 72];
        expected[..8].copy_from_slice(MARKER_MAGIC);
        expected[8..40].copy_from_slice(&trusted.world);
        expected[40..].copy_from_slice(&trusted.owner);
        if observed != expected || read_exact_prefix(OWNER_FILE, 33)? != trusted.owner {
            return Err(reject());
        }
        let on_disk = LevelData::decode_gzip(&LevelData::read_gzip_handle(
            &open_ordinary_source_read_handle(&held.join(LEVEL_FILE))?,
        )?)?;
        owned_marker(&on_disk, owner)?;
        let held_session = open_ordinary_source_read_handle(&held.join(SESSION_FILE))?;
        if key(&held_session.metadata()?) != key(&session.claimed.metadata()?) {
            return Err(PersistentLevelError::LostSession);
        }
        session.verify()?;
        let final_root = root.symlink_metadata()?;
        if !final_root.is_dir() || key(&final_root) != trusted.directory {
            return Err(reject());
        }
        Ok((directory, id))
    }

    /// Restart inspection only. The caller must bring a trusted registration
    /// and exact marker digest from outside the world; the decoded frame is
    /// not an admission or replay authority. No participant is opened.
    #[cfg(test)]
    use crate::game::chest_recovery::{ParticipantRevision, RecoveryDecision, classify_recovery};

    #[cfg(test)]
    struct RegisteredPending<'a> {
        lease: &'a OfflineWorldLease,
        _directory: File,
        marker: File,
        scope: (Dimension, BlockPos, u128),
        world: CheckpointWorldId,
        expected: [u8; 32],
        chest_revision: ParticipantRevision,
        player_revision: ParticipantRevision,
    }

    #[cfg(test)]
    fn read_registered_journal(
        marker: &File,
        scope: (Dimension, BlockPos, u128),
        expected: [u8; 32],
    ) -> Option<crate::game::chest_journal_record::JournalRecord> {
        use crate::game::{
            chest_journal_file::{MAX_PENDING_BYTES, pending_digest},
            chest_journal_record::JournalRecord,
        };
        // Open a separate cursor for the exact held inode, not the marker name.
        let cursor = File::open(held_path(marker)).ok()?;
        if !same_handle(marker, &cursor) {
            return None;
        }
        let mut raw = Vec::new();
        cursor
            .take((MAX_PENDING_BYTES + 1) as u64)
            .read_to_end(&mut raw)
            .ok()?;
        if raw.len() > MAX_PENDING_BYTES || pending_digest(&raw) != expected {
            return None;
        }
        let record = JournalRecord::decode(&raw).ok()?;
        (scope == (record.dimension, record.pos, record.player_uuid)).then_some(record)
    }

    #[cfg(test)]
    impl RegisteredPending<'_> {
        fn inspect<'a>(
            lease: &'a OfflineWorldLease,
            trusted: &Registration,
            scope: (Dimension, BlockPos, u128),
            expected: [u8; 32],
        ) -> Option<RegisteredPending<'a>> {
            use crate::game::chest_journal_file::MARKER as PENDING;
            let (directory, world) = prove_session_root(&lease.root, &lease._session, trusted).ok()?;
            let held = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
            let marker = open_ordinary_source_read_handle(&held.join(PENDING)).ok()?;
            if lease.dimension() != scope.0 {
                return None;
            }
            let record = read_registered_journal(&marker, scope, expected)?;
            let again = open_ordinary_source_read_handle(&held.join(PENDING)).ok()?;
            if key(&again.metadata().ok()?) != key(&marker.metadata().ok()?) {
                return None;
            }
            let (_, after_world) = prove_session_root(&lease.root, &lease._session, trusted).ok()?;
            if world != after_world {
                return None;
            }
            Some(RegisteredPending {
                lease,
                _directory: directory,
                marker,
                scope,
                world,
                expected,
                chest_revision: ParticipantRevision {
                    before: record.chunk_before,
                    after: record.chunk_after,
                },
                player_revision: ParticipantRevision {
                    before: record.player_before,
                    after: record.player_after,
                },
            })
        }

        fn still_exact(&self, trusted: &Registration) -> bool {
            Self::inspect(self.lease, trusted, self.scope, self.expected).is_some_and(|again| {
                self.world == again.world
                    && self
                        .marker
                        .metadata()
                        .ok()
                        .zip(again.marker.metadata().ok())
                        .is_some_and(|(before, after)| key(&before) == key(&after))
            })
        }
    }

    #[cfg(test)]
    struct ObservedPlayer {
        directory: File,
        file: File,
        digest: [u8; 32],
    }

    #[cfg(test)]
    impl RegisteredPending<'_> {
        fn observe_player(&self, trusted: &Registration) -> Option<ObservedPlayer> {
            use crate::{game::playerdata::observe_inventory_handle, profile::uuid_string};

            if !self.still_exact(trusted) {
                return None;
            }
            let held = PathBuf::from(format!("/proc/self/fd/{}", self._directory.as_raw_fd()));
            let open_player_dir = || {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                    .open(held.join("playerdata"))
            };
            let directory = open_player_dir().ok()?;
            let held_players = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()));
            let name = held_players.join(format!("{}.dat", uuid_string(self.scope.2)));
            let file = open_ordinary_source_read_handle(&name).ok()?;
            let digest = observe_inventory_handle(&file, self.scope.2, self.scope.0).ok()?;
            let again = open_ordinary_source_read_handle(&name).ok()?;
            if key(&again.metadata().ok()?) != key(&file.metadata().ok()?)
                || key(&open_player_dir().ok()?.metadata().ok()?) != key(&directory.metadata().ok()?)
                || observe_inventory_handle(&again, self.scope.2, self.scope.0).ok()? != digest
                || !self.still_exact(trusted)
            {
                return None;
            }
            Some(ObservedPlayer {
                directory,
                file,
                digest,
            })
        }
    }

    #[cfg(test)]
    impl ObservedPlayer {
        fn still_exact(&self, pending: &RegisteredPending<'_>, trusted: &Registration) -> bool {
            let same = |before: &File, after: &File| {
                before
                    .metadata()
                    .ok()
                    .zip(after.metadata().ok())
                    .is_some_and(|(a, b)| key(&a) == key(&b))
            };
            pending.observe_player(trusted).is_some_and(|again| {
                self.digest == again.digest
                    && same(&self.file, &again.file)
                    && same(&self.directory, &again.directory)
            })
        }
    }

    #[cfg(test)]
    struct ObservedTerrain {
        dimension: File,
        region: File,
        file: File,
        revision: super::super::world_disk::HeldChestRevision,
    }

    #[cfg(test)]
    fn held_path(handle: &File) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
    }

    #[cfg(test)]
    fn same_handle(before: &File, after: &File) -> bool {
        before
            .metadata()
            .ok()
            .zip(after.metadata().ok())
            .is_some_and(|(a, b)| key(&a) == key(&b))
    }

    #[cfg(test)]
    impl RegisteredPending<'_> {
        fn observe_terrain(&self, trusted: &Registration, biome: u16) -> Option<ObservedTerrain> {
            use super::super::world_disk::observe_chest_handle;
            use morecore_world::anvil::RegionPos;

            fn open_dir(path: PathBuf) -> io::Result<File> {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
                    .open(path)
            }
            if !self.still_exact(trusted) {
                return None;
            }
            let (dimension, chest, _) = self.scope;
            let open_dim = || {
                if dimension == Dimension::Overworld {
                    self._directory.try_clone()
                } else {
                    open_dir(dimension_terrain_root(&held_path(&self._directory), dimension))
                }
            };
            let dim = open_dim().ok()?;
            let open_region = || open_dir(held_path(&dim).join("region"));
            let region = open_region().ok()?;
            let path = held_path(&region).join(RegionPos::from_chunk(chest.chunk()).file_name());
            let file = open_ordinary_source_read_handle(&path).ok()?;
            let revision = observe_chest_handle(file.try_clone().ok()?, dimension, chest, biome).ok()?;
            let again = open_ordinary_source_read_handle(&path).ok()?;
            if !same_handle(&file, &again)
                || !same_handle(&region, &open_region().ok()?)
                || !same_handle(&dim, &open_dim().ok()?)
                || observe_chest_handle(again, dimension, chest, biome).ok()? != revision
                || !self.still_exact(trusted)
            {
                return None;
            }
            Some(ObservedTerrain {
                dimension: dim,
                region,
                file,
                revision,
            })
        }
    }

    #[cfg(test)]
    impl ObservedTerrain {
        fn still_exact(&self, pending: &RegisteredPending<'_>, trusted: &Registration, biome: u16) -> bool {
            pending.observe_terrain(trusted, biome).is_some_and(|again| {
                self.revision == again.revision
                    && same_handle(&self.dimension, &again.dimension)
                    && same_handle(&self.region, &again.region)
                    && same_handle(&self.file, &again.file)
            })
        }
    }

    /// Observational labels only. None of these statuses authorizes replay,
    /// confirms fsync, or fences processes that ignore the managed session.
    #[cfg(test)]
    #[derive(Debug, PartialEq, Eq)]
    enum ObservedPairStatus {
        BothBefore,
        OnlyTerrainAfter,
        OnlyPlayerAfter,
        BothAfter,
        Conflicting,
    }

    #[cfg(test)]
    struct ObservedPair<'pending, 'lease> {
        pending: &'pending RegisteredPending<'lease>,
        terrain: ObservedTerrain,
        player: ObservedPlayer,
        status: ObservedPairStatus,
    }

    #[cfg(test)]
    impl<'lease> RegisteredPending<'lease> {
        fn observe_pair(&self, trusted: &Registration, biome: u16) -> Option<ObservedPair<'_, 'lease>> {
            let terrain = self.observe_terrain(trusted, biome)?;
            let player = self.observe_player(trusted)?;
            let status = match classify_recovery(
                self.chest_revision,
                self.player_revision,
                &terrain.revision.nbt,
                &player.digest,
            ) {
                RecoveryDecision::ApplyBoth => ObservedPairStatus::BothBefore,
                RecoveryDecision::ApplyChest => ObservedPairStatus::OnlyPlayerAfter,
                RecoveryDecision::ApplyPlayer => ObservedPairStatus::OnlyTerrainAfter,
                RecoveryDecision::AlreadyApplied => ObservedPairStatus::BothAfter,
                RecoveryDecision::Conflict => ObservedPairStatus::Conflicting,
            };
            let pair = ObservedPair {
                pending: self,
                terrain,
                player,
                status,
            };
            pair.still_exact(trusted, biome).then_some(pair)
        }
    }

    #[cfg(test)]
    #[derive(Debug, PartialEq, Eq)]
    enum ObservedAllowedFields {
        ExactCandidate,
        BeforeImagesUnavailable,
        CandidateRejected,
        StaleEvidence,
    }

    #[cfg(test)]
    impl ObservedPair<'_, '_> {
        /// Check the exact held prior bytes of both participants. A version-one
        /// journal carries only before digests, so mixed/after states cannot
        /// reconstruct lost preimages or validate the candidate by this path.
        /// This verdict does not authorize or perform any write.
        fn observe_allowed_fields(
            &self,
            trusted: &Registration,
            biome: u16,
            source: crate::game::chest_prepare::TransferSource,
        ) -> ObservedAllowedFields {
            use crate::game::{
                chest_disk_prepare::allowed_fields::{TerrainBefore, validate_pair},
                chest_journal_file::pending_digest,
                playerdata::read_inventory_handle_image,
                world_disk::read_chest_handle_image,
            };

            if !self.still_exact(trusted, biome) {
                return ObservedAllowedFields::StaleEvidence;
            }
            if self.status != ObservedPairStatus::BothBefore {
                return ObservedAllowedFields::BeforeImagesUnavailable;
            }
            let exact = || {
                let pending = self.pending;
                let (dimension, pos, uuid) = pending.scope;
                let record = read_registered_journal(&pending.marker, pending.scope, pending.expected)?;
                let terrain = File::open(held_path(&self.terrain.file)).ok()?;
                if !same_handle(&terrain, &self.terrain.file) {
                    return None;
                }
                let (revision, terrain) = read_chest_handle_image(terrain, dimension, pos, biome).ok()?;
                let player = read_inventory_handle_image(&self.player.file, uuid, dimension).ok()?;
                if revision != self.terrain.revision || pending_digest(&player) != self.player.digest {
                    return None;
                }
                Some(validate_pair(&record, TerrainBefore::Inline(&terrain), &player, source, biome).is_ok())
            };
            match (exact(), self.still_exact(trusted, biome)) {
                (Some(true), true) => ObservedAllowedFields::ExactCandidate,
                (Some(false), true) => ObservedAllowedFields::CandidateRejected,
                _ => ObservedAllowedFields::StaleEvidence,
            }
        }

        fn still_exact(&self, trusted: &Registration, biome: u16) -> bool {
            self.terrain.still_exact(self.pending, trusted, biome)
                && self.player.still_exact(self.pending, trusted)
                && self.pending.still_exact(trusted)
        }
    }

    /// Ephemeral owned registry for a single detached candidate. It is an
    /// in-memory fixture witness, not a persistent recovery authority.
    #[cfg(test)]
    #[derive(Default)]
    struct EphemeralRegistry {
        grant: Option<DetachedGrant>,
    }

    #[cfg(test)]
    struct DetachedGrant {
        root: (u64, u64),
        world: CheckpointWorldId,
        owner: [u8; 32],
        scope: (Dimension, BlockPos, u128),
        digest: [u8; 32],
        source: crate::game::chest_prepare::TransferSource,
    }

    #[cfg(test)]
    impl EphemeralRegistry {
        fn register_prepared(
            &mut self,
            level: &PersistentLevel,
            trusted: &Registration,
            candidate: super::super::chest_disk_prepare::allowed_fields::DetachedCandidate,
        ) -> Option<Vec<u8>> {
            use crate::game::chest_journal_file::{MARKER as PENDING, pending_digest};

            let proof = prove(level, trusted).ok()?;
            let pending = held_path(&proof._directory).join(PENDING);
            // Existing or unreadable entries never yield a grant. Do not
            // open or reconstruct a grant from anything found on disk.
            if self.grant.is_some()
                || !matches!(pending.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                return None;
            }
            let (record, source) = candidate.parts();
            if level.dimension != record.dimension {
                return None;
            }
            let bytes = record.encode().ok()?;
            let (_, verified_world) = prove_session_root(&level.root, &level._session, trusted).ok()?;
            if verified_world != proof.id
                || !matches!(pending.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
            {
                return None;
            }
            self.grant = Some(DetachedGrant {
                root: trusted.directory,
                world: proof.id,
                owner: trusted.owner,
                scope: (record.dimension, record.pos, record.player_uuid),
                digest: pending_digest(&bytes),
                source,
            });
            Some(bytes)
        }

        fn observe(
            &self,
            lease: &OfflineWorldLease,
            trusted: &Registration,
            biome: u16,
        ) -> Option<ObservedAllowedFields> {
            let grant = self.grant.as_ref()?;
            if trusted.directory != grant.root || trusted.owner != grant.owner {
                return None;
            }
            let pending = RegisteredPending::inspect(lease, trusted, grant.scope, grant.digest)?;
            if pending.world != grant.world {
                return None;
            }
            let pair = pending.observe_pair(trusted, biome)?;
            Some(pair.observe_allowed_fields(trusted, biome, grant.source))
        }
    }

    #[cfg(test)]
    #[test]
    fn held_registered_pair_classifies_exact_read_only_restart_cutpoints() {
        use crate::{
            game::{
                chest_disk_prepare::allowed_fields::{DetachedCandidate, TerrainBefore},
                chest_journal_file::{MARKER as PENDING, pending_digest, prepare_pending},
                chest_journal_record::JournalRecord,
                chest_prepare::TransferSource,
                playerdata::PlayerData,
            },
            profile::uuid_string,
        };
        use ObservedPairStatus::*;
        use morecore_data::{BlockState, biome_by_name, item_by_name};
        use morecore_nbt::{List, ReadLimits, read_named, write_named};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::{
            Chunk,
            anvil::{Compression, RegionFile, RegionPos},
            chest_nbt::write_plain_chest,
            chunk_nbt::ChunkNbt,
        };

        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let scratch = Scratch(std::env::temp_dir().canonicalize().unwrap().join(format!(
            "morecore-pair-restart-classify-{:032x}",
            rand::random::<u128>()
        )));
        fs::create_dir(&scratch.0).unwrap();
        let open = || {
            PersistentLevel::open(
                &scratch.0,
                &FlatSettings::default(),
                "Registered pair read-only status",
                GameMode::Survival,
            )
        };
        let world = open().unwrap();
        let root = world.world_root().to_owned();
        let trusted = Registration {
            directory: key(&root.metadata().unwrap()),
            world: [23; 32],
            owner: fs::read(root.join(OWNER_FILE)).unwrap().try_into().unwrap(),
        };
        let registration = [MARKER_MAGIC.as_slice(), &trusted.world, &trusted.owner].concat();
        fs::write(root.join(MARKER), &registration).unwrap();

        let dimension = Dimension::Overworld;
        let chest = BlockPos::new(1, 0, 1);
        let uuid = 42;
        let scope = (dimension, chest, uuid);
        let biome = biome_by_name("plains").unwrap();
        let stone = item_by_name("stone").unwrap();
        let chest_image = |count| {
            let mut chunk = Chunk::new(chest.chunk(), dimension.min_y(), dimension.height(), biome);
            chunk
                .set_block(
                    1,
                    0,
                    1,
                    BlockState::parse("chest[facing=north,type=single]").unwrap(),
                )
                .unwrap();
            let raw = ChunkNbt::from_chunk(chunk).encode().unwrap();
            let (name, mut terrain) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
            let mut slots = [None; 27];
            slots[2] = Some(ItemStack::new(stone, count));
            terrain.insert(
                "block_entities",
                List::Compound(vec![write_plain_chest(chest, &slots).unwrap()]),
            );
            let mut exact = Vec::new();
            write_named(&mut exact, &name, &terrain).unwrap();
            exact
        };
        let terrains = [chest_image(7), chest_image(8), chest_image(9)];
        let player_image = |has_stone: bool, rotation: f32| {
            let mut p = PlayerData::new(
                uuid,
                [1.5, 65.0, 1.5],
                [rotation, 0.0],
                GameMode::Survival,
                dimension.key(),
            );
            p.inventory.set(44, has_stone.then(|| ItemStack::new(stone, 1)));
            (p.encode().unwrap(), p.encode_gzip().unwrap())
        };
        let players = [
            player_image(true, 0.0),
            player_image(false, 0.0),
            player_image(false, 45.0),
        ];
        let build_candidate = || {
            DetachedCandidate::build(
                scope,
                TerrainBefore::Inline(&terrains[0]),
                &players[0].0,
                TransferSource::Player(35),
                biome,
            )
            .unwrap()
        };
        let mut registry = EphemeralRegistry::default();
        let pending_entry = root.join(PENDING);
        let absent_target = scratch.0.join("absent-journal-target");

        // A dangling link looks absent to metadata that follows links. The
        // detached admission must refuse it without filling the registry,
        // creating the link target, or replacing the occupied journal slot.
        std::os::unix::fs::symlink(&absent_target, &pending_entry).unwrap();
        assert!(!pending_entry.exists());
        assert!(
            registry
                .register_prepared(&world, &trusted, build_candidate())
                .is_none()
        );
        assert_eq!(fs::read_link(&pending_entry).unwrap(), absent_target);
        assert!(!absent_target.exists());
        fs::remove_file(&pending_entry).unwrap();

        // Other occupied entry types are also left alone. Once the fixture
        // explicitly removes them, the same empty registry may admit once.
        fs::create_dir(&pending_entry).unwrap();
        assert!(
            registry
                .register_prepared(&world, &trusted, build_candidate())
                .is_none()
        );
        assert!(pending_entry.is_dir());
        assert_eq!(fs::read_dir(&pending_entry).unwrap().count(), 0);
        fs::remove_dir(&pending_entry).unwrap();
        assert!(!pending_entry.exists());
        let marker = registry
            .register_prepared(&world, &trusted, build_candidate())
            .unwrap();
        assert!(!root.join(PENDING).exists());
        assert!(
            registry
                .register_prepared(&world, &trusted, build_candidate())
                .is_none()
        );
        let decoded = JournalRecord::decode(&marker).unwrap();
        assert_eq!(decoded.chunk_nbt(), terrains[1]);
        assert_eq!(decoded.player_nbt(), players[1].0);
        prepare_pending(&root, &marker).unwrap();
        let mut empty_registry = EphemeralRegistry::default();
        assert!(
            empty_registry
                .register_prepared(&world, &trusted, build_candidate())
                .is_none()
        );
        drop(world);
        assert!(matches!(
            open(),
            Err(PersistentLevelError::PendingChestJournal { .. })
        ));
        let lease = OfflineWorldLease::acquire(&root, dimension).unwrap();
        let pending = RegisteredPending::inspect(&lease, &trusted, scope, pending_digest(&marker)).unwrap();
        assert!(pending.observe_pair(&trusted, biome).is_none());
        let region_dir = root.join("region");
        let player_dir = root.join("playerdata");
        fs::create_dir(&region_dir).unwrap();
        fs::create_dir(&player_dir).unwrap();
        let region_pos = RegionPos::from_chunk(chest.chunk());
        let mca = region_dir.join(region_pos.file_name());
        let player_path = player_dir.join(format!("{}.dat", uuid_string(uuid)));
        let before_level = fs::read(root.join(LEVEL_FILE)).unwrap();
        let before_session = fs::read(root.join(SESSION_FILE)).unwrap();

        // Deliberate fixture-only writes model interrupted cutpoints. Read
        // observers never use these writable handles or modify the files.
        let mut previous: Option<ObservedPair<'_, '_>> = None;
        for (c, p, status) in [
            (0, 0, BothBefore),
            (1, 0, OnlyTerrainAfter),
            (0, 1, OnlyPlayerAfter),
            (1, 1, BothAfter),
            (2, 1, Conflicting),
            (1, 2, Conflicting),
        ] {
            RegionFile::open_or_create(&mca, region_pos)
                .unwrap()
                .write_chunk(chest.chunk(), Compression::Uncompressed, 10, &terrains[c])
                .unwrap();
            fs::write(&player_path, &players[p].1).unwrap();
            if let Some(old) = previous.take() {
                assert!(!old.still_exact(&trusted, biome));
                assert_eq!(
                    old.observe_allowed_fields(&trusted, biome, TransferSource::Player(35)),
                    ObservedAllowedFields::StaleEvidence,
                );
            }
            let exact = (fs::read(&mca).unwrap(), fs::read(&player_path).unwrap());
            let pair = pending.observe_pair(&trusted, biome).unwrap();
            assert_eq!(pair.status, status);
            assert!(pair.still_exact(&trusted, biome));
            let exact_fields = if status == BothBefore {
                ObservedAllowedFields::ExactCandidate
            } else {
                ObservedAllowedFields::BeforeImagesUnavailable
            };
            assert_eq!(
                pair.observe_allowed_fields(&trusted, biome, TransferSource::Player(35)),
                exact_fields
            );
            assert_eq!((fs::read(&mca).unwrap(), fs::read(&player_path).unwrap()), exact);
            assert_eq!(fs::read(root.join(PENDING)).unwrap(), marker);
            if status == BothBefore {
                assert_eq!(
                    registry.observe(&lease, &trusted, biome),
                    Some(ObservedAllowedFields::ExactCandidate)
                );
                // Preserve the actual participant file inode but replace its
                // containing directory. The old pair must not silently adopt it.
                let displaced_players = root.join("displaced-playerdata");
                let old_player_key = key(&player_path.metadata().unwrap());
                fs::rename(&player_dir, &displaced_players).unwrap();
                fs::create_dir(&player_dir).unwrap();
                fs::rename(
                    displaced_players.join(player_path.file_name().unwrap()),
                    &player_path,
                )
                .unwrap();
                assert_eq!(key(&player_path.metadata().unwrap()), old_player_key);
                assert!(!pair.still_exact(&trusted, biome));
                assert_eq!(
                    pair.observe_allowed_fields(&trusted, biome, TransferSource::Player(35)),
                    ObservedAllowedFields::StaleEvidence,
                );
                let fresh = pending.observe_pair(&trusted, biome).unwrap();
                assert_eq!(fresh.status, BothBefore);
                assert_eq!(
                    fresh.observe_allowed_fields(&trusted, biome, TransferSource::Player(35)),
                    ObservedAllowedFields::ExactCandidate,
                );
                assert_eq!((fs::read(&mca).unwrap(), fs::read(&player_path).unwrap()), exact);
                assert_eq!(fs::read(root.join(PENDING)).unwrap(), marker);
                assert_eq!(fs::read_dir(&displaced_players).unwrap().count(), 0);
                assert!(empty_registry.observe(&lease, &trusted, biome).is_none());
                let mut foreign = Registration {
                    world: [24; 32],
                    ..trusted
                };
                assert!(registry.observe(&lease, &foreign, biome).is_none());
                // Copied on-disk files, including owner and marker, can be
                // inspected using explicitly fabricated fixture trust for the
                // copy, but cannot adopt the original in-memory grant.
                let copy_server = scratch.0.join("copied-instance");
                fs::create_dir(&copy_server).unwrap();
                let copy = PersistentLevel::open(
                    &copy_server,
                    &FlatSettings::default(),
                    "Copied fixture",
                    GameMode::Survival,
                )
                .unwrap();
                let copied_root = copy.world_root().to_owned();
                drop(copy);
                for name in [OWNER_FILE, LEVEL_FILE, MARKER, PENDING] {
                    fs::copy(root.join(name), copied_root.join(name)).unwrap();
                }
                let copied_region = copied_root.join("region");
                let copied_playerdata = copied_root.join("playerdata");
                fs::create_dir(&copied_region).unwrap();
                fs::create_dir(&copied_playerdata).unwrap();
                fs::copy(&mca, copied_region.join(mca.file_name().unwrap())).unwrap();
                fs::copy(
                    &player_path,
                    copied_playerdata.join(player_path.file_name().unwrap()),
                )
                .unwrap();
                foreign.world = trusted.world;
                foreign.directory = key(&copied_root.metadata().unwrap());
                let copied_lease = OfflineWorldLease::acquire(&copied_root, dimension).unwrap();
                let copied_pending =
                    RegisteredPending::inspect(&copied_lease, &foreign, scope, pending_digest(&marker))
                        .unwrap();
                assert_eq!(
                    copied_pending
                        .observe_pair(&foreign, biome)
                        .unwrap()
                        .observe_allowed_fields(&foreign, biome, TransferSource::Player(35)),
                    ObservedAllowedFields::ExactCandidate,
                );
                assert!(registry.observe(&copied_lease, &foreign, biome).is_none());
            }
            assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), before_level);
            assert_eq!(fs::read(root.join(SESSION_FILE)).unwrap(), before_session);
            previous = Some(pair);
        }
        let exact_profile = fs::read(&player_path).unwrap();
        let next_profile = player_dir.join("fixture-next.dat");
        fs::write(&next_profile, &exact_profile).unwrap();
        fs::rename(&next_profile, &player_path).unwrap();
        assert!(!previous.take().unwrap().still_exact(&trusted, biome));
        assert_eq!(pending.observe_pair(&trusted, biome).unwrap().status, Conflicting);
        assert_eq!(fs::read(&player_path).unwrap(), exact_profile);

        // An identical region image in a different file cannot inherit a
        // witness for the old region handle. A fresh observation can still
        // classify the same data, and neither operation may update the disk.
        let old_pair = pending.observe_pair(&trusted, biome).unwrap();
        let exact_region = fs::read(&mca).unwrap();
        let next_region = region_dir.join("fixture-next.mca");
        fs::write(&next_region, &exact_region).unwrap();
        fs::rename(&next_region, &mca).unwrap();
        assert!(!old_pair.still_exact(&trusted, biome));
        assert_eq!(
            old_pair.observe_allowed_fields(&trusted, biome, TransferSource::Player(35)),
            ObservedAllowedFields::StaleEvidence,
        );
        let current = pending.observe_pair(&trusted, biome).unwrap();
        assert_eq!(current.status, Conflicting);
        assert!(current.still_exact(&trusted, biome));
        assert_eq!(fs::read(&mca).unwrap(), exact_region);
        assert_eq!(fs::read(&player_path).unwrap(), exact_profile);
        assert_eq!(fs::read(root.join(PENDING)).unwrap(), marker);
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), before_level);
        assert_eq!(fs::read(root.join(SESSION_FILE)).unwrap(), before_session);

        // Same durable before states, but a newly pinned, structurally valid
        // marker whose player result also changes rotation. Status may still
        // report BothBefore; pair-wide allowed fields must refuse that marker.
        let bad = JournalRecord::new(
            dimension,
            chest,
            uuid,
            pending_digest(&terrains[0]),
            pending_digest(&players[0].0),
            terrains[1].clone(),
            players[2].0.clone(),
        )
        .unwrap()
        .encode()
        .unwrap();
        fs::remove_file(root.join(PENDING)).unwrap();
        prepare_pending(&root, &bad).unwrap();
        RegionFile::open_for_update(&mca, region_pos)
            .unwrap()
            .write_chunk(chest.chunk(), Compression::Uncompressed, 10, &terrains[0])
            .unwrap();
        fs::write(&player_path, &players[0].1).unwrap();
        let bad_pending = RegisteredPending::inspect(&lease, &trusted, scope, pending_digest(&bad)).unwrap();
        let pair = bad_pending.observe_pair(&trusted, biome).unwrap();
        assert_eq!(pair.status, BothBefore);
        let before = (fs::read(&mca).unwrap(), fs::read(&player_path).unwrap());
        assert_eq!(
            pair.observe_allowed_fields(&trusted, biome, TransferSource::Player(35)),
            ObservedAllowedFields::CandidateRejected,
        );
        assert_eq!((fs::read(mca).unwrap(), fs::read(player_path).unwrap()), before);
        assert_eq!(fs::read(root.join(PENDING)).unwrap(), bad);
        assert!(registry.observe(&lease, &trusted, biome).is_none());
        assert!(
            EphemeralRegistry::default()
                .observe(&lease, &trusted, biome)
                .is_none()
        );
    }

    #[cfg(test)]
    #[test]
    fn held_registered_terrain_never_cross_resolves_dimension_region_or_slot() {
        use crate::game::{
            chest_journal_file::{MARKER as PENDING, pending_digest, prepare_pending},
            chest_journal_record::JournalRecord,
        };
        use morecore_data::{BlockState, biome_by_name, item_by_name};
        use morecore_nbt::{List, ReadLimits, read_named, write_named};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::{
            Chunk,
            anvil::{Compression, RegionFile, RegionPos},
            chest_nbt::write_plain_chest,
            chunk_nbt::ChunkNbt,
        };

        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let scratch = Scratch(std::env::temp_dir().canonicalize().unwrap().join(format!(
            "morecore-pair-dimension-isolation-{:032x}",
            rand::random::<u128>()
        )));
        fs::create_dir(&scratch.0).unwrap();
        let open = |dimension| {
            PersistentLevel::open_in_dimension(
                &scratch.0,
                &FlatSettings::default(),
                "Registered dimension routing",
                GameMode::Survival,
                dimension,
            )
        };
        let cases = [
            (
                Dimension::Overworld,
                BlockPos::new(-33 * 16 + 1, -48, 16 + 3),
                "plains",
            ),
            (
                Dimension::Nether,
                BlockPos::new(-47 * 16 + 2, 42, 18 * 16 + 4),
                "nether_wastes",
            ),
            (
                Dimension::End,
                BlockPos::new(-62 * 16 + 3, 64, 27 * 16 + 5),
                "the_end",
            ),
        ];
        let stone = item_by_name("stone").unwrap();
        let mut registrations = Vec::new();
        for (i, (dim, chest, biome_name)) in cases.into_iter().enumerate() {
            let biome = biome_by_name(biome_name).unwrap();
            let world = open(dim).unwrap();
            let root = world.world_root().to_owned();
            let trusted = Registration {
                directory: key(&root.metadata().unwrap()),
                world: [31 + i as u8; 32],
                owner: fs::read(root.join(OWNER_FILE)).unwrap().try_into().unwrap(),
            };
            let root_marker = [MARKER_MAGIC.as_slice(), &trusted.world, &trusted.owner].concat();
            fs::write(root.join(MARKER), &root_marker).unwrap();
            let image = |pos: BlockPos, count| {
                let mut chunk = Chunk::new_in_dimension(pos.chunk(), dim.min_y(), dim.height(), biome, dim);
                chunk
                    .set_block(
                        pos.x.rem_euclid(16),
                        pos.y,
                        pos.z.rem_euclid(16),
                        BlockState::parse("chest[facing=north,type=single]").unwrap(),
                    )
                    .unwrap();
                let raw = ChunkNbt::from_chunk(chunk).encode().unwrap();
                let (name, mut terrain) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
                let mut slots = [None; 27];
                slots[2] = Some(ItemStack::new(stone, count));
                terrain.insert(
                    "block_entities",
                    List::Compound(vec![write_plain_chest(pos, &slots).unwrap()]),
                );
                let mut exact = Vec::new();
                write_named(&mut exact, &name, &terrain).unwrap();
                exact
            };
            let true_before = image(chest, 3 + i as i32);
            let true_after = image(chest, 6 + i as i32);
            let marker = JournalRecord::new(
                dim,
                chest,
                42,
                pending_digest(&true_before),
                [1; 32],
                true_after.clone(),
                vec![2],
            )
            .unwrap()
            .encode()
            .unwrap();
            let digest = pending_digest(&marker);
            prepare_pending(&root, &marker).unwrap();
            drop(world);
            let other = if dim == Dimension::Overworld {
                Dimension::Nether
            } else {
                Dimension::Overworld
            };
            assert!(OfflineWorldLease::acquire(&root, other).is_err());
            let lease = OfflineWorldLease::acquire(&root, dim).unwrap();
            for wrong_dimension in Dimension::ALL.into_iter().filter(|given| *given != dim) {
                assert!(
                    RegisteredPending::inspect(&lease, &trusted, (wrong_dimension, chest, 42), digest)
                        .is_none()
                );
            }
            if let Some(foreign) = registrations.last() {
                assert!(RegisteredPending::inspect(&lease, foreign, (dim, chest, 42), digest).is_none());
            }
            let pending = RegisteredPending::inspect(&lease, &trusted, (dim, chest, 42), digest).unwrap();
            let dir = dimension_terrain_root(&root, dim).join("region");
            let wrong_dir = dimension_terrain_root(&root, other).join("region");
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir_all(&wrong_dir).unwrap();
            let correct_region = RegionPos::from_chunk(chest.chunk());
            let correct_path = dir.join(correct_region.file_name());
            let wrong_path = wrong_dir.join(correct_region.file_name());
            // The incorrect dimension has a perfect candidate (same record
            // and expected digest) but must never act as a fallback.
            RegionFile::open_or_create(&wrong_path, correct_region)
                .unwrap()
                .write_chunk(chest.chunk(), Compression::Uncompressed, 10, &true_after)
                .unwrap();

            let sibling = BlockPos::new(chest.x, chest.y, chest.z + 16);
            let other_region = BlockPos::new(chest.x + 512, chest.y, chest.z);
            assert_eq!(RegionPos::from_chunk(sibling.chunk()), correct_region);
            let other_region_pos = RegionPos::from_chunk(other_region.chunk());
            assert_ne!(other_region_pos, correct_region);
            assert_eq!(
                chest.chunk().x.rem_euclid(32),
                other_region.chunk().x.rem_euclid(32)
            );
            let alias_path = dir.join(other_region_pos.file_name());
            let mut selected = RegionFile::open_or_create(&correct_path, correct_region).unwrap();
            let sibling_bytes = image(sibling, 10);
            selected
                .write_chunk(sibling.chunk(), Compression::Uncompressed, 10, &sibling_bytes)
                .unwrap();
            RegionFile::open_or_create(&alias_path, other_region_pos)
                .unwrap()
                .write_chunk(
                    other_region.chunk(),
                    Compression::Uncompressed,
                    10,
                    &image(other_region, 11),
                )
                .unwrap();
            let baseline = [&correct_path, &wrong_path, &alias_path].map(|path| fs::read(path).unwrap());
            assert!(pending.observe_terrain(&trusted, biome).is_none());
            assert_eq!(
                [&correct_path, &wrong_path, &alias_path].map(|path| fs::read(path).unwrap()),
                baseline
            );

            selected
                .write_chunk(chest.chunk(), Compression::Uncompressed, 10, &true_before)
                .unwrap();
            drop(selected);
            let exact = fs::read(&correct_path).unwrap();
            let observation = pending.observe_terrain(&trusted, biome).unwrap();
            assert_eq!(observation.revision.nbt, pending_digest(&true_before));
            assert_ne!(observation.revision.nbt, pending_digest(&true_after));
            assert!(observation.still_exact(&pending, &trusted, biome));
            assert_eq!(fs::read(&correct_path).unwrap(), exact);
            assert_eq!(fs::read(wrong_path).unwrap(), baseline[1]);
            assert_eq!(fs::read(alias_path).unwrap(), baseline[2]);
            assert_eq!(fs::read(root.join(PENDING)).unwrap(), marker);
            assert_eq!(fs::read(root.join(MARKER)).unwrap(), root_marker);
            registrations.push(trusted);
        }
    }

    #[cfg(test)]
    fn checked_terrain_fixture(
        pending: &RegisteredPending<'_>,
        trusted: &Registration,
    ) -> (ObservedTerrain, u16, PathBuf, Vec<u8>) {
        use crate::game::chest_journal_file::pending_digest;
        use morecore_data::{BlockState, biome_by_name, item_by_name};
        use morecore_nbt::{List, ReadLimits, read_named, write_named};
        use morecore_protocol::packets::play::ItemStack;
        use morecore_world::{
            Chunk,
            anvil::{Compression, RegionFile, RegionPos},
            chest_nbt::write_plain_chest,
            chunk_nbt::ChunkNbt,
        };
        use std::os::unix::fs::symlink;

        let (dim, chest, _) = pending.scope;
        let biome = biome_by_name("plains").unwrap();
        let region_dir = dimension_terrain_root(pending.lease.root(), dim).join("region");
        fs::create_dir_all(&region_dir).unwrap();
        let chunk_pos = chest.chunk();
        let region_pos = RegionPos::from_chunk(chunk_pos);
        let path = region_dir.join(region_pos.file_name());
        assert!(pending.observe_terrain(trusted, biome).is_none());
        let make_chest = |count| {
            let mut chunk = Chunk::new(chunk_pos, dim.min_y(), dim.height(), biome);
            chunk
                .set_block(
                    chest.x.rem_euclid(16),
                    chest.y,
                    chest.z.rem_euclid(16),
                    BlockState::parse("chest[facing=north,type=single]").unwrap(),
                )
                .unwrap();
            let raw = ChunkNbt::from_chunk(chunk).encode().unwrap();
            let (name, mut terrain) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
            let mut items = [None; 27];
            items[2] = Some(ItemStack::new(item_by_name("stone").unwrap(), count));
            terrain.insert(
                "block_entities",
                List::Compound(vec![write_plain_chest(chest, &items).unwrap()]),
            );
            let mut exact = Vec::new();
            write_named(&mut exact, &name, &terrain).unwrap();
            exact
        };
        let raw = make_chest(7);
        RegionFile::open_or_create(&path, region_pos)
            .unwrap()
            .write_chunk(chunk_pos, Compression::Uncompressed, 10, &raw)
            .unwrap();
        let original_file = fs::read(&path).unwrap();
        let first = pending.observe_terrain(trusted, biome).unwrap();
        assert_eq!(first.revision.nbt, pending_digest(&raw));
        assert!(first.still_exact(pending, trusted, biome));
        assert_eq!(fs::read(&path).unwrap(), original_file);

        let replacement = region_dir.join("replacement.mca");
        fs::write(&replacement, &original_file).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert!(!first.still_exact(pending, trusted, biome));
        let current = pending.observe_terrain(trusted, biome).unwrap();
        RegionFile::open_for_update(&path, region_pos)
            .unwrap()
            .write_chunk(chunk_pos, Compression::Uncompressed, 11, &make_chest(8))
            .unwrap();
        assert!(same_handle(&current.file, &File::open(&path).unwrap()));
        assert!(!current.still_exact(pending, trusted, biome));
        assert_eq!(
            pending.observe_terrain(trusted, biome).unwrap().revision.nbt,
            pending_digest(&make_chest(8))
        );

        // A syntactically valid sidecar reference is not an inline participant.
        let mut external = original_file.clone();
        let slot = (chunk_pos.x.rem_euclid(32) + 32 * chunk_pos.z.rem_euclid(32)) as usize * 4;
        let at = (u32::from_be_bytes(external[slot..slot + 4].try_into().unwrap()) >> 8) as usize * 4096;
        external[at..at + 4].copy_from_slice(&1u32.to_be_bytes());
        external[at + 4] = 0x80 | 3;
        fs::write(&path, &external).unwrap();
        assert!(pending.observe_terrain(trusted, biome).is_none());
        assert_eq!(fs::read(&path).unwrap(), external);

        let displaced = region_dir.with_file_name("retained-region");
        fs::rename(&region_dir, &displaced).unwrap();
        symlink(&displaced, &region_dir).unwrap();
        assert!(pending.observe_terrain(trusted, biome).is_none());
        fs::remove_file(&region_dir).unwrap();
        fs::rename(&displaced, &region_dir).unwrap();
        fs::remove_file(&path).unwrap();
        let linked = region_dir.join("linked.mca");
        fs::write(&linked, &original_file).unwrap();
        symlink(&linked, &path).unwrap();
        assert!(pending.observe_terrain(trusted, biome).is_none());
        fs::remove_file(&path).unwrap();
        fs::write(&path, &original_file).unwrap();
        assert_eq!(fs::read(linked).unwrap(), original_file);
        let final_observation = pending.observe_terrain(trusted, biome).unwrap();
        assert_eq!(final_observation.revision.nbt, pending_digest(&raw));
        assert_eq!(fs::read(&path).unwrap(), original_file);
        (final_observation, biome, path, original_file)
    }

    #[cfg(test)]
    #[test]
    fn registered_offline_restart_inspection_refuses_stale_journal_and_session_without_writes() {
        use crate::game::{
            chest_journal_file::{MARKER as PENDING, pending_digest, prepare_pending},
            chest_journal_record::JournalRecord,
        };

        struct Scratch(PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let scratch = Scratch(std::env::temp_dir().canonicalize().unwrap().join(format!(
            "morecore-pair-restart-inspect-{:032x}",
            rand::random::<u128>()
        )));
        fs::create_dir(&scratch.0).unwrap();
        let open = || {
            PersistentLevel::open(
                &scratch.0,
                &FlatSettings::default(),
                "Registered restart inspection",
                GameMode::Survival,
            )
        };
        let world = open().unwrap();
        let root = world.world_root().to_owned();
        let trusted = Registration {
            directory: key(&root.metadata().unwrap()),
            world: [17; 32],
            owner: fs::read(root.join(OWNER_FILE)).unwrap().try_into().unwrap(),
        };
        let registration = [MARKER_MAGIC.as_slice(), &trusted.world, &trusted.owner].concat();
        fs::write(root.join(MARKER), &registration).unwrap();
        let scope = (Dimension::Overworld, BlockPos::new(1, 0, 1), 42);
        // Structurally valid journal envelope, intentionally not a valid NBT
        // replay. Offline inspection must never use these bytes to write.
        let raw = JournalRecord::new(scope.0, scope.1, scope.2, [1; 32], [2; 32], vec![3], vec![4])
            .unwrap()
            .encode()
            .unwrap();
        let digest = pending_digest(&raw);
        prepare_pending(&root, &raw).unwrap();
        drop(world);
        assert!(matches!(
            open(),
            Err(PersistentLevelError::PendingChestJournal { .. })
        ));

        let lease = OfflineWorldLease::acquire(&root, Dimension::Overworld).unwrap();
        assert!(matches!(open(), Err(PersistentLevelError::Locked)));
        let expected = RegisteredPending::inspect(&lease, &trusted, scope, digest).unwrap();
        assert!(expected.still_exact(&trusted));
        assert!(RegisteredPending::inspect(&lease, &trusted, (scope.0, scope.1, 43), digest).is_none());
        assert!(RegisteredPending::inspect(&lease, &trusted, scope, [0; 32]).is_none());
        let before_level = fs::read(root.join(LEVEL_FILE)).unwrap();
        assert!(!root.join("playerdata").exists());
        let marker = root.join(PENDING);
        let replacement = root.join("new.pending");
        fs::write(&replacement, &raw).unwrap();
        fs::rename(&replacement, &marker).unwrap();
        assert!(!expected.still_exact(&trusted));
        let current = RegisteredPending::inspect(&lease, &trusted, scope, digest).unwrap();
        assert!(current.still_exact(&trusted));

        // Setup uses the ordinary codec; observations below never write or
        // sync their source. A valid player need not be a journal endpoint.
        use crate::{
            game::playerdata::{PlayerData, observe_inventory_handle},
            profile::uuid_string,
        };
        use std::{
            io::{Seek, SeekFrom},
            os::unix::fs::symlink,
        };
        let players = root.join("playerdata");
        let profile = players.join(format!("{}.dat", uuid_string(scope.2)));
        let mut player = PlayerData::new(
            scope.2,
            [1.5, 64.0, 1.5],
            [0.0; 2],
            GameMode::Survival,
            scope.0.key(),
        );
        let exact_profile = player.encode_gzip().unwrap();
        fs::create_dir(&players).unwrap();
        fs::write(&profile, &exact_profile).unwrap();
        let held = current.observe_player(&trusted).unwrap();
        assert_eq!(held.digest, pending_digest(&player.encode().unwrap()));
        assert!(held.still_exact(&current, &trusted));
        let mut offset = File::open(&profile).unwrap();
        offset.seek(SeekFrom::Start(7)).unwrap();
        assert_eq!(
            observe_inventory_handle(&offset, scope.2, scope.0).unwrap(),
            held.digest
        );
        assert_eq!(offset.stream_position().unwrap(), 7);

        let replacement = players.join("new.dat");
        fs::write(&replacement, &exact_profile).unwrap();
        fs::rename(&replacement, &profile).unwrap();
        assert!(!held.still_exact(&current, &trusted)); // Byte-identical inode replacement.
        let newer = current.observe_player(&trusted).unwrap();
        player.rotation[0] = 45.0;
        fs::write(&profile, player.encode_gzip().unwrap()).unwrap();
        assert!(!newer.still_exact(&current, &trusted)); // Same inode, different bytes.

        player.dimension = Dimension::Nether.key().to_owned();
        fs::write(&profile, player.encode_gzip().unwrap()).unwrap();
        assert!(current.observe_player(&trusted).is_none());
        let displaced = root.join("retained-playerdata");
        fs::rename(&players, &displaced).unwrap();
        symlink(&displaced, &players).unwrap();
        assert!(current.observe_player(&trusted).is_none());
        fs::remove_file(&players).unwrap();
        fs::rename(&displaced, &players).unwrap();
        fs::remove_file(&profile).unwrap();
        let linked = root.join("linked.dat");
        fs::write(&linked, &exact_profile).unwrap();
        symlink(&linked, &profile).unwrap();
        assert!(current.observe_player(&trusted).is_none());
        fs::remove_file(&profile).unwrap();
        fs::write(&profile, &exact_profile).unwrap();
        let present = current.observe_player(&trusted).unwrap();
        assert_eq!(fs::read(&profile).unwrap(), exact_profile);
        assert_eq!(fs::read(&linked).unwrap(), exact_profile);

        let (held_terrain, biome, mca, exact_region) = checked_terrain_fixture(&current, &trusted);

        let session = root.join(SESSION_FILE);
        let session_bytes = fs::read(&session).unwrap();
        let replacement = root.join("new.session");
        fs::write(&replacement, &session_bytes).unwrap();
        fs::rename(&replacement, &session).unwrap();
        assert!(!current.still_exact(&trusted));
        assert!(!present.still_exact(&current, &trusted));
        assert!(!held_terrain.still_exact(&current, &trusted, biome));
        assert!(RegisteredPending::inspect(&lease, &trusted, scope, digest).is_none());
        drop(lease);
        assert_eq!(fs::read(session).unwrap(), session_bytes);
        assert_eq!(fs::read(marker).unwrap(), raw);
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), before_level);
        assert_eq!(fs::read(root.join(MARKER)).unwrap(), registration);
        assert_eq!(fs::read(profile).unwrap(), exact_profile);
        assert_eq!(fs::read(mca).unwrap(), exact_region);
    }

    #[cfg(test)]
    #[derive(Debug, PartialEq, Eq)]
    enum PublicationFixtureResult {
        Unpublished,
        Published,
        VisibleUnconfirmed,
    }

    /// Synthetic fixed marker only. There are no images, journals, or startup readers.
    #[cfg(test)]
    fn publish_owned_descriptor_fixture(
        proof: &Proof<'_>,
        descriptor: &[u8],
        before_link: impl FnOnce() -> io::Result<()>,
        after_link: impl FnOnce() -> io::Result<()>,
    ) -> PublicationFixtureResult {
        use crate::game::pair_checkpoint_recovery::CheckpointDescriptor;
        if CheckpointDescriptor::decode(descriptor, proof.id).is_err() {
            return PublicationFixtureResult::Unpublished;
        }
        publish_owned_frame_fixture(proof, descriptor, "descriptor", before_link, after_link)
    }

    /// The caller validates the fixture's format before transferring bytes.
    /// No production journal marker is created.
    #[cfg(test)]
    fn publish_owned_frame_fixture(
        proof: &Proof<'_>,
        bytes: &[u8],
        kind: &'static str,
        before_link: impl FnOnce() -> io::Result<()>,
        after_link: impl FnOnce() -> io::Result<()>,
    ) -> PublicationFixtureResult {
        let verified_root = || -> bool {
            proof._level._session.verify().is_ok()
                && proof
                    ._level
                    .root
                    .symlink_metadata()
                    .ok()
                    .zip(proof._directory.metadata().ok())
                    .is_some_and(|(path, file)| path.is_dir() && key(&path) == key(&file))
        };
        if !verified_root() {
            return PublicationFixtureResult::Unpublished;
        }
        let held = PathBuf::from(format!("/proc/self/fd/{}", proof._directory.as_raw_fd()));
        let staged = held.join(format!(".morecore-pair-{kind}-fixture-stage"));
        let visible = held.join(format!(".morecore-pair-{kind}-fixture-visible"));
        if create_owned_file(&staged, bytes).is_err() {
            return PublicationFixtureResult::Unpublished;
        }
        let linked = before_link().is_ok() && verified_root() && fs::hard_link(&staged, &visible).is_ok();
        // Cleanup is stage-only. Even a failed post-link sync never removes
        // or overwrites the final entry visible to an observer.
        let cleaned = fs::remove_file(&staged).is_ok();
        if !linked {
            return PublicationFixtureResult::Unpublished;
        }
        if cleaned && after_link().is_ok() && proof._directory.sync_all().is_ok() {
            PublicationFixtureResult::Published
        } else {
            PublicationFixtureResult::VisibleUnconfirmed
        }
    }

    #[cfg(test)]
    fn descriptor_fixture_publication_boundaries(proof: &Proof<'_>, root: &Path) {
        use crate::game::pair_checkpoint_recovery::{
            CheckpointDescriptor, PairIdentity, PairImages, PlayerImage, TerrainImage,
        };
        use PublicationFixtureResult::*;

        let key = PairIdentity {
            dimension: Dimension::Overworld,
            chunk: morecore_types::ChunkPos::new(-33, 7),
            player: 12,
        };
        let images = PairImages::new(
            (TerrainImage::digest(b"before"), TerrainImage::digest(b"after")),
            (PlayerImage::digest(b"old"), PlayerImage::digest(b"new")),
        )
        .unwrap();
        let data = CheckpointDescriptor::new(proof.id, key, images).encode();
        let visible = root.join(".morecore-pair-descriptor-fixture-visible");
        let stage = root.join(".morecore-pair-descriptor-fixture-stage");
        let ok = || Ok(());
        let cut = || Err(io::Error::other("owned fixture interruption"));

        assert_eq!(
            publish_owned_descriptor_fixture(proof, &data[..40], ok, ok),
            Unpublished
        );
        assert_eq!(
            publish_owned_descriptor_fixture(proof, &data, cut, ok),
            Unpublished
        );
        assert!(!visible.exists() && !stage.exists());
        fs::write(&visible, b"foreign completed marker").unwrap();
        assert_eq!(
            publish_owned_descriptor_fixture(proof, &data, ok, ok),
            Unpublished
        );
        assert_eq!(fs::read(&visible).unwrap(), b"foreign completed marker");
        assert!(!stage.exists());
        fs::remove_file(&visible).unwrap();

        assert_eq!(
            publish_owned_descriptor_fixture(proof, &data, ok, cut),
            VisibleUnconfirmed
        );
        assert_eq!(fs::read(&visible).unwrap(), data);
        assert!(!stage.exists());
        assert_eq!(
            publish_owned_descriptor_fixture(proof, &data, ok, ok),
            Unpublished
        );
        assert_eq!(fs::read(&visible).unwrap(), data);
        fs::remove_file(&visible).unwrap();

        assert_eq!(publish_owned_descriptor_fixture(proof, &data, ok, ok), Published);
        assert_eq!(fs::read(&visible).unwrap(), data);
        assert!(!stage.exists());
    }

    #[cfg(test)]
    #[derive(Debug, PartialEq, Eq)]
    enum FixtureAdmission {
        Stop,
        ReplayTerrain,
        ReplayPlayer,
        Complete,
    }

    /// An actual held root and visible file whose data and directory entry were
    /// synced during this check. Exclusivity is supplied by the owned fixture,
    /// not by this type; it does not authorize or perform a replay.
    #[cfg(test)]
    struct ConfirmedFixtureImage<'a> {
        root: Proof<'a>,
        _file: File,
        images: crate::game::pair_checkpoint_recovery::RetainedPairAfterimages,
    }

    #[cfg(test)]
    fn confirm_fixture_image<'a>(
        level: &'a PersistentLevel,
        trusted: &Registration,
        biome: u16,
    ) -> Option<ConfirmedFixtureImage<'a>> {
        use crate::game::pair_checkpoint_recovery::RetainedPairAfterimages as Images;
        let root = prove(level, trusted).ok()?;
        let path = PathBuf::from(format!("/proc/self/fd/{}", root._directory.as_raw_fd()))
            .join(".morecore-pair-images-fixture-visible");
        let read = |file: &File| -> io::Result<Vec<u8>> {
            let mut raw = Vec::new();
            file.take((Images::MAX_FRAME_LEN + 1) as u64)
                .read_to_end(&mut raw)?;
            Ok(raw)
        };
        let file = open_ordinary_source_read_handle(&path).ok()?;
        let exact = read(&file).ok()?;
        let images = Images::decode_frame(&exact, root.id, biome).ok()?;
        file.sync_all().ok()?;
        root._directory.sync_all().ok()?;
        let reopened = open_ordinary_source_read_handle(&path).ok()?;
        if key(&file.metadata().ok()?) != key(&reopened.metadata().ok()?) || read(&reopened).ok()? != exact {
            return None;
        }
        prove(level, trusted).ok()?;
        Some(ConfirmedFixtureImage {
            root,
            _file: file,
            images,
        })
    }

    #[cfg(test)]
    fn fixture_admission(
        confirmed: Option<&ConfirmedFixtureImage<'_>>,
        identity: crate::game::pair_checkpoint_recovery::PairIdentity,
        terrain: Option<crate::game::pair_checkpoint_recovery::TerrainImage>,
        player: Option<crate::game::pair_checkpoint_recovery::PlayerImage>,
    ) -> FixtureAdmission {
        use crate::game::pair_checkpoint_recovery::PairState;
        let Some(confirmed) = confirmed else {
            return FixtureAdmission::Stop;
        };
        match confirmed
            .images
            .classify_observation(confirmed.root.id, identity, terrain, player)
        {
            PairState::TerrainOnly => FixtureAdmission::ReplayPlayer,
            PairState::PlayerOnly => FixtureAdmission::ReplayTerrain,
            PairState::After => FixtureAdmission::Complete,
            _ => FixtureAdmission::Stop,
        }
    }

    #[cfg(test)]
    fn replay_fixture_player_side(
        confirmed: &ConfirmedFixtureImage<'_>,
        disk: &super::super::world_disk::WorldDisk,
        identity: crate::game::pair_checkpoint_recovery::PairIdentity,
        biome: u16,
    ) -> Result<bool, super::super::world_disk::WorldDiskError> {
        let (_, player_after) = confirmed.images.decoded_images();
        disk.fixture_replay_player_afterimage(
            confirmed.root._level.world_root(),
            identity,
            biome,
            player_after,
            |terrain, player| {
                fixture_admission(Some(confirmed), identity, Some(terrain), Some(player))
                    == FixtureAdmission::ReplayPlayer
            },
        )
    }

    #[cfg(test)]
    fn replay_fixture_terrain_side(
        confirmed: &ConfirmedFixtureImage<'_>,
        disk: &mut super::super::world_disk::WorldDisk,
        identity: crate::game::pair_checkpoint_recovery::PairIdentity,
        biome: u16,
    ) -> Result<bool, super::super::world_disk::WorldDiskError> {
        let (terrain_after, _) = confirmed.images.decoded_images();
        disk.fixture_replay_terrain_afterimage(
            confirmed.root._level.world_root(),
            identity,
            biome,
            terrain_after,
            |terrain, player| {
                fixture_admission(Some(confirmed), identity, Some(terrain), Some(player))
                    == FixtureAdmission::ReplayTerrain
            },
        )
    }

    #[cfg(test)]
    #[derive(Debug, PartialEq, Eq)]
    enum CleanupFixtureResult {
        Refused,
        RemovedUnconfirmed,
        Removed,
    }

    /// The marker name is private to the exclusively owned fixture. Closing
    /// the pair guard is not a filesystem lock against external writers.
    #[cfg(test)]
    fn cleanup_confirmed_fixture(
        confirmed: &ConfirmedFixtureImage<'_>,
        trusted: &Registration,
        disk: &super::super::world_disk::WorldDisk,
        identity: crate::game::pair_checkpoint_recovery::PairIdentity,
        biome: u16,
        before_unlink: impl FnOnce() -> io::Result<()>,
        after_unlink: impl FnOnce() -> io::Result<()>,
    ) -> CleanupFixtureResult {
        use CleanupFixtureResult::*;
        let level = confirmed.root._level;
        disk.with_fixture_pair_observation(level.world_root(), identity, biome, |terrain, player| {
            if fixture_admission(Some(confirmed), identity, Some(terrain), Some(player))
                != FixtureAdmission::Complete
            {
                return Refused;
            }
            let Some(reopened) = confirm_fixture_image(level, trusted, biome) else {
                return Refused;
            };
            let same_file = confirmed
                ._file
                .metadata()
                .and_then(|before| reopened._file.metadata().map(|after| key(&before) == key(&after)))
                .unwrap_or(false);
            if !same_file || reopened.images.encode_frame() != confirmed.images.encode_frame() {
                return Refused;
            }
            let visible = PathBuf::from(format!("/proc/self/fd/{}", reopened.root._directory.as_raw_fd()))
                .join(".morecore-pair-images-fixture-visible");
            if before_unlink().is_err() || fs::remove_file(visible).is_err() {
                return Refused;
            }
            if after_unlink().is_err() || reopened.root._directory.sync_all().is_err() {
                return RemovedUnconfirmed;
            }
            Removed
        })
        .ok()
        .flatten()
        .unwrap_or(Refused)
    }

    #[cfg(test)]
    fn afterimage_frame_publication_boundaries(server: &Path) {
        use crate::game::{
            pair_checkpoint_recovery::{
                CheckpointDescriptor, PairIdentity, PairImages, PlayerImage, RetainedPairAfterimages,
                TerrainImage,
            },
            playerdata::PlayerData,
            world_disk::{StoredChunk, WorldDisk},
        };
        use PublicationFixtureResult::*;
        use morecore_types::ChunkPos;
        use morecore_world::{chunk::Chunk, chunk_nbt::ChunkNbt};

        let open = || {
            PersistentLevel::open(
                server,
                &FlatSettings::default(),
                "Paired images",
                GameMode::Survival,
            )
            .unwrap()
        };
        let world = open();
        let root = world.world_root().to_owned();
        let trusted = Registration {
            directory: key(&root.metadata().unwrap()),
            world: [9; 32],
            owner: fs::read(root.join(OWNER_FILE)).unwrap().try_into().unwrap(),
        };
        let marker = [MARKER_MAGIC.as_slice(), &trusted.world, &trusted.owner].concat();
        fs::write(root.join(MARKER), marker).unwrap();

        let key = PairIdentity {
            dimension: Dimension::Overworld,
            chunk: ChunkPos::new(-33, 7),
            player: 12,
        };
        let biome = morecore_data::biome_by_name("plains").unwrap();
        let terrain = ChunkNbt::from_chunk(Chunk::new(
            key.chunk,
            key.dimension.min_y(),
            key.dimension.height(),
            biome,
        ))
        .encode()
        .unwrap();
        let player = PlayerData::new(
            key.player,
            [0.0, 64.0, 0.0],
            [0.0, 0.0],
            GameMode::Survival,
            key.dimension.key(),
        )
        .encode()
        .unwrap();
        let mut before_profile = PlayerData::decode(&player).unwrap();
        before_profile.rotation[0] = 45.0;
        let before_profile_image = before_profile.encode().unwrap();
        let mut disk = WorldDisk::open(&root).unwrap();
        disk.save_player(&before_profile).unwrap();
        let mut terrain_chunk = StoredChunk::new(Chunk::new(
            key.chunk,
            key.dimension.min_y(),
            key.dimension.height(),
            biome,
        ));
        disk.save_chunk(&mut terrain_chunk).unwrap();
        drop(disk);
        let images = PairImages::new(
            (TerrainImage::digest(b"before"), TerrainImage::digest(&terrain)),
            (
                PlayerImage::digest(&before_profile_image),
                PlayerImage::digest(&player),
            ),
        )
        .unwrap();
        let owner = CheckpointWorldId::from_registered_bytes(trusted.world).unwrap();
        let descriptor = CheckpointDescriptor::new(owner, key, images);
        let frame = RetainedPairAfterimages::validate(&descriptor, &terrain, &player, biome)
            .ok()
            .unwrap()
            .encode_frame();
        let visible = root.join(".morecore-pair-images-fixture-visible");
        let stage = root.join(".morecore-pair-images-fixture-stage");
        let ok = || Ok(());
        let cut = || Err(io::Error::other("owned fixture interruption"));
        let publish = |proof: &Proof<'_>, bytes: &[u8], cut_after| {
            if RetainedPairAfterimages::decode_frame(bytes, proof.id, biome).is_err() {
                return Unpublished;
            }
            publish_owned_frame_fixture(
                proof,
                bytes,
                "images",
                ok,
                || {
                    if cut_after { cut() } else { ok() }
                },
            )
        };

        {
            let proof = prove(&world, &trusted).unwrap();
            assert_eq!(publish(&proof, &frame[..frame.len() - 1], false), Unpublished);
            assert!(!visible.exists() && !stage.exists());
            assert_eq!(publish(&proof, &frame, true), VisibleUnconfirmed);
        }
        // Real handle teardown and reopen with a newly acquired session. This
        // checks retained bytes, not whether an OS crash would persist them.
        drop(world);
        let world = open();
        let proof = prove(&world, &trusted).unwrap();
        let found = fs::read(&visible).unwrap();
        assert_eq!(found, frame);
        let decoded = RetainedPairAfterimages::decode_frame(&found, proof.id, biome)
            .ok()
            .unwrap();
        assert_eq!(decoded.decoded_images(), (terrain.as_slice(), player.as_slice()));
        let before_terrain = Some(TerrainImage::digest(b"before"));
        let before_player = Some(PlayerImage::digest(&before_profile_image));
        let after_terrain = Some(TerrainImage::digest(&terrain));
        let after_player = Some(PlayerImage::digest(&player));
        assert_eq!(
            fixture_admission(None, key, after_terrain, before_player),
            FixtureAdmission::Stop
        );
        {
            let confirmed = confirm_fixture_image(&world, &trusted, biome).unwrap();
            let admit = |terrain, player| fixture_admission(Some(&confirmed), key, terrain, player);
            assert_eq!(
                admit(after_terrain, before_player),
                FixtureAdmission::ReplayPlayer
            );
            assert_eq!(
                admit(before_terrain, after_player),
                FixtureAdmission::ReplayTerrain
            );
            assert_eq!(admit(after_terrain, after_player), FixtureAdmission::Complete);
            assert_eq!(admit(before_terrain, before_player), FixtureAdmission::Stop);
            assert_eq!(admit(None, after_player), FixtureAdmission::Stop);
            let region = root.join("region").join("r.-2.0.mca");
            let terrain_bytes = fs::read(&region).unwrap();
            let disk = WorldDisk::open(&root).unwrap();
            assert!(replay_fixture_player_side(&confirmed, &disk, key, biome).unwrap());
            assert!(!replay_fixture_player_side(&confirmed, &disk, key, biome).unwrap());
            let (_, actual) = PlayerData::load_with_image(&root.join("playerdata"), key.player)
                .unwrap()
                .unwrap();
            assert_eq!(actual, player);
            assert_eq!(fs::read(region).unwrap(), terrain_bytes);
        }

        // Simulate corrupt media in the owned fixture only. Another attempt
        // must never replace a visible but invalid image frame.
        let mut corrupt = found;
        corrupt.pop();
        fs::write(&visible, &corrupt).unwrap();
        assert!(confirm_fixture_image(&world, &trusted, biome).is_none());
        assert!(
            RetainedPairAfterimages::decode_frame(&fs::read(&visible).unwrap(), proof.id, biome).is_err()
        );
        assert_eq!(publish(&proof, &frame, false), Unpublished);
        assert_eq!(fs::read(&visible).unwrap(), corrupt);
        assert!(!stage.exists());
        fs::remove_file(&visible).unwrap();
        assert_eq!(publish(&proof, &frame, false), Published);
        assert_eq!(fs::read(&visible).unwrap(), frame);

        // Form a real terrain-before/profile-after state in this exact owned
        // root, then publish and confirm a fresh frame for these endpoints.
        let mut disk = WorldDisk::open(&root).unwrap();
        let profile_path = root
            .join("playerdata")
            .join(format!("{}.dat", crate::profile::uuid_string(key.player),));
        let profile_file = fs::read(&profile_path).unwrap();
        let mut before_chunk = disk
            .load_chunk(key.chunk, key.dimension.min_y(), key.dimension.height(), biome)
            .unwrap()
            .unwrap();
        let changed = BlockPos::new(key.chunk.x * 16, key.dimension.min_y(), key.chunk.z * 16);
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(before_chunk.edit_block(changed, stone), Some(BlockState::AIR));
        disk.save_chunk(&mut before_chunk).unwrap();
        let before_terrain = disk.fixture_inline_terrain_bytes(key.chunk).unwrap().unwrap();
        let images = PairImages::new(
            (
                TerrainImage::digest(&before_terrain),
                TerrainImage::digest(&terrain),
            ),
            (
                PlayerImage::digest(&before_profile_image),
                PlayerImage::digest(&player),
            ),
        )
        .unwrap();
        let descriptor = CheckpointDescriptor::new(proof.id, key, images);
        let terrain_frame = RetainedPairAfterimages::validate(&descriptor, &terrain, &player, biome)
            .ok()
            .unwrap()
            .encode_frame();
        fs::remove_file(&visible).unwrap();
        assert_eq!(publish(&proof, &terrain_frame, false), Published);
        let confirmed = confirm_fixture_image(&world, &trusted, biome).unwrap();
        assert_eq!(
            cleanup_confirmed_fixture(&confirmed, &trusted, &disk, key, biome, ok, ok),
            CleanupFixtureResult::Refused
        );
        assert_eq!(fs::read(&visible).unwrap(), terrain_frame);
        assert!(replay_fixture_terrain_side(&confirmed, &mut disk, key, biome).unwrap());
        drop(disk);

        let mut disk = WorldDisk::open(&root).unwrap();
        assert_eq!(
            disk.fixture_inline_terrain_bytes(key.chunk).unwrap().unwrap(),
            terrain
        );
        let reloaded = disk
            .load_chunk(key.chunk, key.dimension.min_y(), key.dimension.height(), biome)
            .unwrap()
            .unwrap();
        assert_eq!(
            reloaded.chunk().block(0, key.dimension.min_y(), 0),
            BlockState::AIR
        );
        assert!(!replay_fixture_terrain_side(&confirmed, &mut disk, key, biome).unwrap());
        assert_eq!(fs::read(&profile_path).unwrap(), profile_file);

        // A visible unlink and a durable unlink are different outcomes.
        let terrain_path = root.join("region").join("r.-2.0.mca");
        let terrain_file = fs::read(&terrain_path).unwrap();
        assert_eq!(
            cleanup_confirmed_fixture(&confirmed, &trusted, &disk, key, biome, cut, ok),
            CleanupFixtureResult::Refused
        );
        assert_eq!(fs::read(&visible).unwrap(), terrain_frame);
        assert_eq!(
            cleanup_confirmed_fixture(&confirmed, &trusted, &disk, key, biome, ok, cut),
            CleanupFixtureResult::RemovedUnconfirmed
        );
        assert!(!visible.exists());
        assert_eq!(publish(&proof, &terrain_frame, false), Published);
        // The fresh file has the same bytes but a different held identity.
        assert_eq!(
            cleanup_confirmed_fixture(&confirmed, &trusted, &disk, key, biome, ok, ok),
            CleanupFixtureResult::Refused
        );
        let fresh = confirm_fixture_image(&world, &trusted, biome).unwrap();
        assert_eq!(
            cleanup_confirmed_fixture(&fresh, &trusted, &disk, key, biome, ok, ok),
            CleanupFixtureResult::Removed
        );
        assert!(confirm_fixture_image(&world, &trusted, biome).is_none());
        assert_eq!(fs::read(&terrain_path).unwrap(), terrain_file);
        assert_eq!(fs::read(&profile_path).unwrap(), profile_file);
    }

    #[cfg(test)]
    #[test]
    fn held_registered_pair_root_refuses_copies_links_and_replacements() {
        use std::os::unix::fs::symlink;

        struct Fixture(PathBuf);
        impl Fixture {
            fn new() -> Self {
                let root =
                    std::env::temp_dir().join(format!("morecore-pair-root-{:032x}", rand::random::<u128>()));
                fs::create_dir(&root).unwrap();
                Self(root)
            }
            fn open(&self) -> Result<PersistentLevel, PersistentLevelError> {
                PersistentLevel::open(
                    &self.0,
                    &FlatSettings::default(),
                    "Paired test",
                    GameMode::Survival,
                )
            }
        }
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let f = Fixture::new();
        let frame_fixture = Fixture::new();
        afterimage_frame_publication_boundaries(&frame_fixture.0);
        let world = f.open().unwrap();
        let root = world.world_root();
        let owner: [u8; 32] = fs::read(root.join(OWNER_FILE)).unwrap().try_into().unwrap();
        let trusted = Registration {
            directory: key(&root.metadata().unwrap()),
            world: [7; 32],
            owner,
        };
        let marker = root.join(MARKER);
        assert!(prove(&world, &trusted).is_err());
        assert!(!marker.exists());
        let mark = [MARKER_MAGIC.as_slice(), &trusted.world, &trusted.owner].concat();
        let held_copy = f.0.join("owner-copy");
        fs::write(&held_copy, &mark).unwrap();
        symlink(&held_copy, &marker).unwrap();
        assert!(prove(&world, &trusted).is_err());
        fs::remove_file(&marker).unwrap();
        let mut malformed = mark.clone();
        malformed.push(0);
        fs::write(&marker, malformed).unwrap();
        assert!(prove(&world, &trusted).is_err());
        fs::write(&marker, &mark).unwrap();

        let original_level = fs::read(root.join(LEVEL_FILE)).unwrap();
        let valid = prove(&world, &trusted).unwrap();
        assert!(valid.id == CheckpointWorldId::from_registered_bytes(trusted.world).unwrap());
        descriptor_fixture_publication_boundaries(&valid, root);
        drop(valid);
        assert_eq!(fs::read(&marker).unwrap(), mark);
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), original_level);

        let other = Fixture::new();
        let copied = other.open().unwrap();
        for name in [OWNER_FILE, LEVEL_FILE, MARKER] {
            fs::copy(root.join(name), copied.world_root().join(name)).unwrap();
        }
        assert!(prove(&copied, &trusted).is_err());

        let renamed = f.0.join("old-world");
        fs::rename(root, &renamed).unwrap();
        fs::create_dir(root).unwrap();
        for name in [OWNER_FILE, LEVEL_FILE, SESSION_FILE, MARKER] {
            fs::copy(renamed.join(name), root.join(name)).unwrap();
        }
        let fake_lock = fs::read(root.join(SESSION_FILE)).unwrap();
        assert!(prove(&world, &trusted).is_err());
        drop(world);
        assert_eq!(
            fs::read(f.0.join(WORLD_DIRECTORY).join(SESSION_FILE)).unwrap(),
            fake_lock
        );
    }
}

/// The owned session lock must be held before checking the marker. Presence,
/// corruption or an unreadable marker all block workers without modifying it.
fn reject_pending_chest_journal(root: &Path) -> Result<(), PersistentLevelError> {
    match read_pending(root) {
        Ok(None) => Ok(()),
        Ok(Some(_)) => Err(PersistentLevelError::PendingChestJournal {
            root: root.to_owned(),
        }),
        Err(source) => Err(PersistentLevelError::ChestJournalCheck {
            root: root.to_owned(),
            source,
        }),
    }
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
        Self::open_flat_with_directory_fence(
            server_dir,
            flat,
            name,
            game_mode,
            dimension,
            sync_import_directory,
        )
    }

    fn open_flat_with_directory_fence(
        server_dir: &Path,
        flat: &FlatSettings,
        name: &str,
        game_mode: GameMode,
        dimension: Dimension,
        mut fence: impl FnMut(&Path) -> io::Result<()>,
    ) -> Result<Self, PersistentLevelError> {
        // Reject unrepresentable or changed worlds before a generator can run against their data.
        let profile = flat_profile(flat, dimension)?;
        if name.trim().is_empty() || name.len() > 256 {
            return Err(PersistentLevelError::Metadata(
                "world name must be nonempty and at most 256 bytes",
            ));
        }

        let root = server_dir.canonicalize()?.join(managed_directory(dimension));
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
        reject_pending_chest_journal(&root)?;
        // A failed prior startup can leave a complete but unconfirmed owner marker.
        // Confirm both entries on reopen too; never rewrite a validated existing world.
        for path in std::iter::once(root.as_path()).chain(root.parent()) {
            fence(path).map_err(|source| PersistentLevelError::WorldAdmissionUnconfirmed {
                path: path.to_owned(),
                source,
            })?;
        }
        let world = Self {
            root,
            dimension,
            level,
            metadata,
            directory_sync_pending: false,
            _session: session,
        };
        world.verify_checkpoint_path(&level_path)?;
        reject_pending_chest_journal(&world.root)?;
        Ok(world)
    }

    /// Reopen an existing managed noise import. Missing terrain cannot be generated in this mode.
    pub fn open_pregen(
        server_dir: &Path,
        _name: &str,
        _game_mode: GameMode,
    ) -> Result<Self, PersistentLevelError> {
        Self::open_pregen_in_dimension(server_dir, Dimension::Overworld)
    }

    pub fn open_pregen_in_dimension(
        server_dir: &Path,
        dimension: Dimension,
    ) -> Result<Self, PersistentLevelError> {
        let root = server_dir.canonicalize()?.join(managed_directory(dimension));
        require_dir(&root)?;
        require_file(&root.join(OWNER_FILE))?;
        let session = WorldSession::acquire(&root)?;
        let (level, metadata) = Self::read_pregen_metadata(&root, dimension)?;
        Ok(Self {
            root,
            level,
            dimension,
            metadata,
            directory_sync_pending: false,
            _session: session,
        })
    }

    fn read_pregen_metadata(
        root: &Path,
        dimension: Dimension,
    ) -> Result<(LevelData, WorldMetadata), PersistentLevelError> {
        let terrain = dimension_terrain_root(root, dimension);
        require_dir(&terrain)?;
        require_dir(&terrain.join("region"))?;
        check_optional_dir(&root.join("playerdata"))?;
        let level_path = root.join(LEVEL_FILE);
        require_file(&level_path)?;
        let level = LevelData::read(&level_path)?;
        let uid = read_owner(&root.join(OWNER_FILE))?;
        let marker = owned_marker(&level, &uid)?;
        validate_pregen(&level, marker, dimension)?;
        let metadata = extract(&level, dimension)?;
        reject_pending_chest_journal(root)?;
        Ok((level, metadata))
    }

    pub fn world_root(&self) -> &Path {
        &self.root
    }

    #[cfg(test)]
    pub(super) fn test_session_generation(&self) -> std::num::NonZeroU64 {
        self._session.generation
    }

    /// Hand off a disk rooted in the admitted session, not a path for the
    /// worker to reopen independently after checking the imported spawn.
    pub(super) fn open_terrain_disk(&self) -> Result<super::world_disk::WorldDisk, String> {
        self._session.verify().map_err(|error| error.to_string())?;
        let disk = super::world_disk::WorldDisk::open_existing_root(self.root.clone(), self.dimension)
            .map_err(|error| error.to_string())?;
        self._session.verify().map_err(|error| error.to_string())?;
        Ok(disk)
    }

    /// Fallback for absent biome palettes only, not a terrain-generation setting.
    pub(super) fn fixed_pregen_biome(&self) -> Option<u16> {
        if self.dimension != Dimension::Overworld {
            return None;
        }
        fixed_pregen_overworld_biome(self.level.data().get_compound("WorldGenSettings")?)
    }

    /// The signed seed of this world's persisted generation settings, never a config fallback.
    pub fn seed(&self) -> Option<i64> {
        self.level.generation_seed()
    }

    /// The yaw and pitch checked on open, retained in level.dat on subsequent saves.
    pub(super) fn spawn_rotation(&self) -> [f32; 2] {
        let spawn = self.level.spawn().expect("world spawn validated on open");
        [spawn.yaw, spawn.pitch]
    }

    pub(super) fn native_difficulty(&self) -> Option<(u8, bool)> {
        self.level.native_difficulty()
    }

    pub fn metadata(&self) -> WorldMetadata {
        self.metadata
    }

    /// Keep the world identity, generation settings and all other unrelated NBT fields.
    ///
    /// The caller can give the world time/spawn/settings from its latest in-memory snapshot.
    /// Must be called off the tick loop. Conflicting edits by another process are rejected.
    pub fn save(&mut self, metadata: WorldMetadata) -> Result<(), PersistentLevelError> {
        self.save_with_directory_fence(metadata, sync_import_directory)
    }

    fn save_with_directory_fence(
        &mut self,
        metadata: WorldMetadata,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), PersistentLevelError> {
        validate_metadata(metadata, self.dimension)?;
        let path = self.root.join(LEVEL_FILE);
        self.verify_checkpoint_path(&path)?;
        // A duplicate checkpoint needs no replacement. A previous rename whose
        // directory sync failed must still be confirmed before acknowledging it.
        if metadata != self.metadata {
            let next = updated_metadata(&self.level, self.metadata, metadata)?;
            next.replace_synced_file(&path)?;
            self.level = next;
            self.metadata = metadata;
            self.directory_sync_pending = true;
        }
        self.finish_directory_sync(&path, fence)
    }

    /// Read the durable owned flat Overworld registry. This is registry data
    /// only: no chunk residency is implied and no terrain is loaded here.
    pub fn forced_chunks(&self) -> Result<Vec<ChunkPos>, PersistentLevelError> {
        if self.directory_sync_pending {
            return Err(PersistentLevelError::ForcedChunks(
                "level checkpoint is not yet confirmed",
            ));
        }
        decode_forced_chunks(self.forced_chunk_marker()?)
    }

    /// Checkpoint the complete forced-position set under the existing world
    /// session. Blocking storage operation; invoke only from a level worker.
    pub fn save_forced_chunks(&mut self, positions: &[ChunkPos]) -> Result<(), PersistentLevelError> {
        self.save_forced_chunks_with_fence(positions, sync_import_directory)
    }

    fn forced_chunk_marker(&self) -> Result<&Compound, PersistentLevelError> {
        let marker = self
            .level
            .data()
            .get_compound(META_TAG)
            .expect("opened managed level");
        if self.dimension != Dimension::Overworld || marker.get("terrain").is_some() {
            return Err(PersistentLevelError::ForcedChunks(
                "requires a managed flat Overworld",
            ));
        }
        Ok(marker)
    }

    fn save_forced_chunks_with_fence(
        &mut self,
        positions: &[ChunkPos],
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), PersistentLevelError> {
        if positions.len() > MAX_FORCED_CHUNKS || positions.iter().any(|&pos| !forced_chunk_in_bounds(pos)) {
            return Err(PersistentLevelError::ForcedChunks(
                "too many chunks or coordinates outside the world",
            ));
        }
        let mut canonical = positions.to_vec();
        canonical.sort_unstable_by_key(|pos| (pos.x, pos.z));
        canonical.dedup();

        let path = self.root.join(LEVEL_FILE);
        self.verify_checkpoint_path(&path)?;
        if canonical != decode_forced_chunks(self.forced_chunk_marker()?)? {
            let mut next = self.level.clone();
            let value = (!canonical.is_empty())
                .then(|| Tag::IntArray(canonical.iter().flat_map(|pos| [pos.x, pos.z]).collect()));
            next.set_forced_chunk_metadata(FORCED_CHUNKS_TAG, value);
            next.replace_synced_file(&path)?;
            self.level = next;
            self.directory_sync_pending = true;
        }
        self.finish_directory_sync(&path, fence)
    }

    fn finish_directory_sync(
        &mut self,
        path: &Path,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), PersistentLevelError> {
        if self.directory_sync_pending {
            fence(&self.root)?;
            self.verify_checkpoint_path(path)?;
            self.directory_sync_pending = false;
        }
        Ok(())
    }

    fn verify_checkpoint_path(&self, path: &Path) -> Result<(), PersistentLevelError> {
        require_dir(&self.root)?;
        self._session.verify()?;
        let owner = self.root.join(OWNER_FILE);
        require_file(&owner)?;
        owned_marker(&self.level, &read_owner(&owner)?)?;
        require_file(path)?;
        if !LevelData::read(path)?.same_nbt(&self.level) {
            return Err(PersistentLevelError::StaleLevel);
        }
        Ok(())
    }
}

fn updated_metadata(
    level: &LevelData,
    previous: WorldMetadata,
    metadata: WorldMetadata,
) -> Result<LevelData, PersistentLevelError> {
    let mut next = level.clone();
    if metadata.spawn != previous.spawn {
        next.set_checkpoint_spawn_position(metadata.spawn)?;
    }
    if (metadata.age, metadata.day_time) != (previous.age, previous.day_time) {
        next.set_checkpoint_clocks(metadata.age, metadata.day_time);
    }
    if metadata.game_mode != previous.game_mode {
        next.set_game_mode(metadata.game_mode);
    }
    Ok(next)
}

fn managed_directory(dimension: Dimension) -> &'static str {
    match dimension {
        Dimension::Overworld => WORLD_DIRECTORY,
        Dimension::Nether => "morecore-world-nether",
        Dimension::End => "morecore-world-end",
    }
}

fn dimension_terrain_root(root: &Path, dimension: Dimension) -> PathBuf {
    match dimension {
        Dimension::Overworld => root.to_owned(),
        Dimension::Nether => root.join("DIM-1"),
        Dimension::End => root.join("DIM1"),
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
        // Vanilla knows no End history for these worlds. An empty fight with legacy scan
        // enabled matches the native unset state; do not copy source gateways or entities.
        .with(
            "DragonFight",
            Compound::new()
                .with("NeedsStateScanning", true)
                .with("DragonKilled", false)
                .with("PreviouslyKilled", false),
        )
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

fn owned_marker<'a>(level: &'a LevelData, uid: &str) -> Result<&'a Compound, PersistentLevelError> {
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
    Ok(meta)
}

fn forced_chunk_in_bounds(pos: ChunkPos) -> bool {
    terrain_import_chunk_in_bounds(i64::from(pos.x), i64::from(pos.z))
}

fn decode_forced_chunks(marker: &Compound) -> Result<Vec<ChunkPos>, PersistentLevelError> {
    let bad = || PersistentLevelError::ForcedChunks("noncanonical forced chunk metadata");
    let Some(tag) = marker.get(FORCED_CHUNKS_TAG) else {
        return Ok(Vec::new());
    };
    let Tag::IntArray(values) = tag else {
        return Err(bad());
    };
    if values.is_empty() || values.len() % 2 != 0 || values.len() > MAX_FORCED_CHUNKS * 2 {
        return Err(bad());
    }
    let mut positions = Vec::with_capacity(values.len() / 2);
    for pair in values.chunks_exact(2) {
        let pos = ChunkPos::new(pair[0], pair[1]);
        if !forced_chunk_in_bounds(pos)
            || positions
                .last()
                .is_some_and(|last: &ChunkPos| (last.x, last.z) >= (pos.x, pos.z))
        {
            return Err(bad());
        }
        positions.push(pos);
    }
    Ok(positions)
}

fn validate_managed(
    level: &LevelData,
    uid: &str,
    flat: &FlatSettings,
    profile: &Compound,
    dimension: Dimension,
) -> Result<(), PersistentLevelError> {
    let meta = owned_marker(level, uid)?;
    if meta.get("terrain").is_some() {
        return Err(PersistentLevelError::Unowned(
            "pregen-only terrain cannot be opened with flat generation",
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
    if meta.get(FORCED_CHUNKS_TAG).is_some() && dimension != Dimension::Overworld {
        return Err(PersistentLevelError::ForcedChunks(
            "requires a managed flat Overworld",
        ));
    }
    decode_forced_chunks(meta)?;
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

fn validate_pregen(
    level: &LevelData,
    marker: &Compound,
    dimension: Dimension,
) -> Result<(), PersistentLevelError> {
    if marker.get_str("terrain") != Some("pregen-only") {
        return Err(PersistentLevelError::Unowned(
            "world was not imported as pregen-only",
        ));
    }
    if marker.get(FORCED_CHUNKS_TAG).is_some() {
        return Err(PersistentLevelError::ForcedChunks(
            "not supported in pregen-only terrain",
        ));
    }
    let dimension_matches = if dimension == Dimension::Overworld {
        marker.get("dimension").is_none()
    } else {
        marker.get_str("dimension") == Some(dimension.key())
            && marker.get_i64("min_y") == Some(i64::from(dimension.min_y()))
            && marker.get_i64("height") == Some(i64::from(dimension.height()))
    };
    if !dimension_matches {
        return Err(PersistentLevelError::Unowned(
            "pregen-only world belongs to another dimension",
        ));
    }
    let worldgen = canonical_noise(level).ok_or(PersistentLevelError::Unowned(
        "invalid canonical noise generation metadata",
    ))?;
    if marker.get_str("worldgen") != Some(worldgen_hash(worldgen)?.as_str()) {
        return Err(PersistentLevelError::Unowned(
            "pregen-only world generation metadata changed",
        ));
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
    multiworld_root_with_fence(server_dir, sync_import_directory)
}

fn multiworld_root_with_fence(
    server_dir: &Path,
    mut fence: impl FnMut(&Path) -> io::Result<()>,
) -> Result<PathBuf, PersistentLevelError> {
    let parent = server_dir.canonicalize()?;
    let root = parent.join(MULTIWORLD_DIRECTORY);
    let marker = root.join(MULTIWORLD_MARKER);
    if create_root(&root)? {
        create_owned_file(&marker, MULTIWORLD_SIGNATURE)?;
    } else {
        require_dir(&root)?;
    }
    require_file(&marker)?;
    let handle = open_ordinary_source_read_handle(&marker)?;
    let revision = ImportRegionRevision::from_handle(&handle)?;
    let mut signature = Vec::new();
    (&handle)
        .take((MULTIWORLD_SIGNATURE.len() + 1) as u64)
        .read_to_end(&mut signature)?;
    if signature != MULTIWORLD_SIGNATURE {
        return Err(PersistentLevelError::Unowned("invalid multiworld marker"));
    }
    // A prior attempt may have left a valid marker after a failed fence.
    // Retry both directory syncs without recreating the marker.
    for directory in [&root, &parent] {
        fence(directory).map_err(|source| PersistentLevelError::MultiworldUnconfirmed {
            path: directory.clone(),
            source,
        })?;
    }
    if revision != ImportRegionRevision::from_handle(&handle)?
        || revision != ImportRegionRevision::capture(&marker)?
    {
        return Err(PersistentLevelError::Unowned(
            "multiworld marker changed during confirmation",
        ));
    }
    Ok(root)
}

const PREGEN_GROUP_MARKER: &str = ".morecore-pregen-group-v1";

fn pregen_group_manifest(group: &Path) -> Result<String, PersistentLevelError> {
    let mut manifest = String::from("MoreCore pregen group v1\n");
    let mut identities = std::collections::BTreeSet::new();
    for dimension in Dimension::ALL {
        let root = group.join(managed_directory(dimension));
        require_dir(&root)?;
        let marker = root.join(OWNER_FILE);
        require_file(&marker)?;
        let owner = read_owner(&marker)?;
        if !identities.insert(owner.to_ascii_lowercase()) {
            return Err(PersistentLevelError::Unowned(
                "pregen group member identities must be distinct",
            ));
        }
        manifest.push_str(&owner);
        manifest.push('\n');
    }
    Ok(manifest)
}

/// Open an already imported group, never bootstrap one. Individual worlds still require their
/// own normal session locks and metadata checks.
pub fn open_pregen_group(server_dir: &Path) -> Result<PathBuf, PersistentLevelError> {
    let group = server_dir.canonicalize()?.join(MULTIWORLD_DIRECTORY);
    require_dir(&group)?;
    let path = group.join(PREGEN_GROUP_MARKER);
    require_file(&path)?;
    let expected = pregen_group_manifest(&group)?;
    let mut actual = Vec::new();
    open_ordinary_source_read_handle(&path)?
        .take(expected.len() as u64 + 1)
        .read_to_end(&mut actual)?;
    if actual != expected.as_bytes() {
        return Err(PersistentLevelError::Unowned(
            "pregen group member identities do not match",
        ));
    }
    Ok(group)
}

fn create_root(root: &Path) -> Result<bool, io::Error> {
    #[cfg(unix)]
    let mkdir = {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let mkdir = DirBuilder::new();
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
    read_owner_with(path, |file, uid| file.take(33).read_to_string(uid).map(drop))
}

fn read_owner_with(
    path: &Path,
    read: impl FnOnce(&mut File, &mut String) -> io::Result<()>,
) -> Result<String, PersistentLevelError> {
    let mut handle = open_ordinary_source_read_handle(path)?;
    let revision = ImportRegionRevision::from_handle(&handle)?;
    let mut uid = String::new();
    read(&mut handle, &mut uid)?;
    if revision != ImportRegionRevision::from_handle(&handle)?
        || revision != ImportRegionRevision::capture(path)?
    {
        return Err(PersistentLevelError::Unowned(
            "owner marker changed while reading",
        ));
    }
    if uid.len() != 32 || !uid.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(PersistentLevelError::Unowned("invalid owner marker"));
    }
    Ok(uid)
}

fn create_owned_file(path: &Path, contents: &[u8]) -> io::Result<()> {
    create_owned_file_handle(path, contents).map(drop)
}

fn create_owned_file_handle(path: &Path, contents: &[u8]) -> io::Result<File> {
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
    Ok(f)
}

/// A configuration is the last import step. Do not expose a writable prefix
/// under its final name, or overwrite a file left by another operation.
#[cfg(test)]
fn publish_import_config(path: &Path, contents: &[u8]) -> io::Result<()> {
    publish_import_config_after_source_check(path, contents, fence_import_destination, || Ok(()))
}

fn publish_import_config_after_source_check(
    path: &Path,
    contents: &[u8],
    destination_fence: impl FnOnce(&Path) -> io::Result<()>,
    check_source: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    publish_import_file_with(
        path,
        contents,
        |dir| {
            destination_fence(dir)?;
            // Staging and destination sync can take time. Revalidate the source
            // only after those steps, immediately before installing readiness.
            check_source()
        },
        |stage, destination| fs::hard_link(stage, destination),
    )
}

// Called only after the actual ready entry became visible. Do not describe a
// failed post-publication fence as "not enabled", or remove the visible file.
fn confirm_visible_import_config(
    destination: &Path,
    fence: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    fence(destination).map_err(|error| {
        format!(
            "import configuration is visible at {}, but its durability was not confirmed: {error}; do not start it or retry at the same path",
            destination.join("morecore.toml").display(),
        )
    })
}

/// The group marker is a readiness signal too. Publish the exact manifest atomically,
/// just like the final configuration; an interrupted write must not expose a prefix.
fn publish_pregen_group_marker(group: &Path, contents: &[u8]) -> io::Result<()> {
    publish_import_file_with(
        &group.join(PREGEN_GROUP_MARKER),
        contents,
        sync_import_directory,
        |stage, destination| fs::hard_link(stage, destination),
    )?;
    sync_import_directory(group)
}

fn sync_import_directory(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let path = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        };
        File::open(path)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn fence_import_destination(dir: &Path) -> io::Result<()> {
    // Flush the complete staging directory and then the entry naming this
    // new instance. A failure at either step must not enable an import.
    sync_import_directory(dir)?;
    if let Some(parent) = dir.parent() {
        sync_import_directory(parent)?;
    }
    Ok(())
}

fn finish_imported_terrain(
    root: &Path,
    dimension: Dimension,
    mut sync: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    // Config publication is the readiness signal. A failed cleanup must never
    // present a copied world as startable while its import session lock remains.
    let require_no_session = || match root.join(SESSION_FILE).symlink_metadata() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
        Ok(_) => Err(io::Error::other("unfinished import session lock")),
    };
    require_no_session()?;
    let terrain = dimension_terrain_root(root, dimension);
    sync(&terrain.join("region"))?;
    if terrain != root {
        sync(&terrain)?;
    }
    sync(root)?;
    // A session that appeared during the final storage fence must not be
    // mistaken for a released import. This is not a new ownership lease.
    require_no_session()
}

fn publish_import_file_with(
    path: &Path,
    contents: &[u8],
    fence: impl FnOnce(&Path) -> io::Result<()>,
    install: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("import file has no parent directory"))?;
    let stage = dir.join(format!(
        ".morecore-import-file-{:032x}.tmp",
        rand::random::<u128>()
    ));
    create_owned_file(&stage, contents)?;
    let result = fence(dir).and_then(|()| install(&stage, path));
    if let Err(error) = fs::remove_file(&stage) {
        // If link creation succeeded, the complete import file is already visible.
        tracing::warn!(%error, stage = %stage.display(), "could not clean up temporary import file");
    }
    result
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
    #[cfg(test)]
    generation: std::num::NonZeroU64,
    // Preserve the claimed inode while this lease is alive, even if its name disappears.
    #[cfg(unix)]
    claimed: File,
    #[cfg(unix)]
    claimed_root: File,
}

impl WorldSession {
    fn acquire(root: &Path) -> Result<Self, PersistentLevelError> {
        Self::acquire_with_fence(root, sync_import_directory)
    }

    fn acquire_with_fence(
        root: &Path,
        fence: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<Self, PersistentLevelError> {
        #[cfg(test)]
        let generation = {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let mut id = NEXT.load(Ordering::Relaxed);
            loop {
                let next = id
                    .checked_add(1)
                    .ok_or_else(|| io::Error::other("test world session generations exhausted"))?;
                match NEXT.compare_exchange_weak(id, next, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => break,
                    Err(actual) => id = actual,
                }
            }
            std::num::NonZeroU64::new(id).expect("session generations start at one")
        };
        #[cfg(unix)]
        let claimed_root = File::open(root)?;
        let path = root.join(SESSION_FILE);
        let token = format!("{} {:032x}\n", std::process::id(), rand::random::<u128>());
        let claimed = match create_owned_file_handle(&path, token.as_bytes()) {
            Ok(claimed) => claimed,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                return Err(PersistentLevelError::Locked);
            }
            Err(error) => return Err(error.into()),
        };
        #[cfg(not(unix))]
        drop(claimed);
        let session = Self {
            path,
            token,
            #[cfg(test)]
            generation,
            #[cfg(unix)]
            claimed,
            #[cfg(unix)]
            claimed_root,
        };
        // Do not admit a writer until the lock directory entry has been fenced.
        // On failure Drop will attempt to remove only our still-owned lock.
        fence(root)?;
        session.verify()?;
        Ok(session)
    }

    fn verify(&self) -> Result<(), PersistentLevelError> {
        let lost = |_| PersistentLevelError::LostSession;
        let path = self.path.symlink_metadata().map_err(lost)?;
        if !path.is_file() || import_path_is_reparse_point(&path) {
            return Err(PersistentLevelError::LostSession);
        }
        let file = File::open(&self.path).map_err(lost)?;
        let mut current = Vec::new();
        (&file).take(128).read_to_end(&mut current).map_err(lost)?;
        if current != self.token.as_bytes() {
            return Err(PersistentLevelError::LostSession);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            let key = |m: &fs::Metadata| (m.dev(), m.ino());
            let root = self.path.parent().ok_or(PersistentLevelError::LostSession)?;
            let root_on_disk = root.symlink_metadata().map_err(lost)?;
            let held_root = self.claimed_root.metadata().map_err(lost)?;
            if !root_on_disk.is_dir() || key(&root_on_disk) != key(&held_root) {
                return Err(PersistentLevelError::LostSession);
            }
            let claimed = key(&self.claimed.metadata().map_err(lost)?);
            let final_path = self.path.symlink_metadata().map_err(lost)?;
            if key(&path) != claimed
                || key(&file.metadata().map_err(lost)?) != claimed
                || key(&final_path) != claimed
            {
                return Err(PersistentLevelError::LostSession);
            }
        }
        Ok(())
    }
}

impl Drop for WorldSession {
    fn drop(&mut self) {
        // Never unlink a different owner's lock if a human intervened while the server ran.
        if self.verify().is_ok() {
            if let Err(error) = fs::remove_file(&self.path) {
                tracing::warn!(%error, "cannot remove MoreCore's world session lock");
            } else if let Some(parent) = self.path.parent() {
                sync_dir(parent);
            }
        }
    }
}

fn fixed_builtin_biome(source: &Compound) -> Option<u16> {
    if source.len() != 2 || source.get_str("type") != Some("minecraft:fixed") {
        return None;
    }
    let biome = source.get_str("biome")?;
    if !biome.starts_with("minecraft:") {
        return None;
    }
    morecore_data::biome_by_name(biome)
}

fn fixed_pregen_overworld_biome(worldgen: &Compound) -> Option<u16> {
    let generator = worldgen
        .get_compound("dimensions")?
        .get_compound(Dimension::Overworld.key())?
        .get_compound("generator")?;
    fixed_builtin_biome(generator.get_compound("biome_source")?)
}

fn canonical_noise(level: &LevelData) -> Option<&Compound> {
    let worldgen = level.data().get_compound("WorldGenSettings")?;
    let dimensions = worldgen.get_compound("dimensions")?;
    if dimensions.len() != Dimension::ALL.len() || !matches!(worldgen.get("seed"), Some(Tag::Long(_))) {
        return None;
    }
    for (dimension, settings, biome_type, preset) in [
        (
            Dimension::Overworld,
            "minecraft:overworld",
            "minecraft:multi_noise",
            Some("minecraft:overworld"),
        ),
        (
            Dimension::Nether,
            "minecraft:nether",
            "minecraft:multi_noise",
            Some("minecraft:nether"),
        ),
        (Dimension::End, "minecraft:end", "minecraft:the_end", None),
    ] {
        let stem = dimensions.get_compound(dimension.key())?;
        let generator = stem.get_compound("generator")?;
        let biome = generator.get_compound("biome_source")?;
        let source_settings = generator.get_str("settings")?;
        let standard_biome = biome.len() == 1 + usize::from(preset.is_some())
            && biome.get_str("type") == Some(biome_type)
            && biome.get_str("preset") == preset;
        // Single Biome Surface keeps the ordinary Overworld noise settings
        // with one built-in fixed biome. No generator is instantiated.
        let preset_match = if dimension == Dimension::Overworld {
            (standard_biome
                && matches!(
                    source_settings,
                    "minecraft:overworld" | "minecraft:large_biomes" | "minecraft:amplified"
                ))
                || (source_settings == "minecraft:overworld" && fixed_builtin_biome(biome).is_some())
        } else {
            source_settings == settings && standard_biome
        };
        if stem.len() != 2
            || stem.get_str("type") != Some(dimension.key())
            || generator.len() != 3
            || generator.get_str("type") != Some("minecraft:noise")
            || !preset_match
        {
            return None;
        }
    }
    Some(worldgen)
}

fn only_vanilla_datapacks(level: &LevelData) -> bool {
    match level.data().get("DataPacks") {
        None => true,
        Some(Tag::Compound(packs)) => matches!(
            packs.get("Enabled"),
            Some(Tag::List(List::String(enabled))) if enabled.as_slice() == ["vanilla"]
        ),
        _ => false,
    }
}

fn only_vanilla_feature_flags(level: &LevelData) -> bool {
    match level.data().get("enabled_features") {
        // Java's WorldDataConfiguration codec supplies the default VANILLA set.
        None => true,
        Some(Tag::List(List::String(enabled))) => enabled.as_slice() == ["minecraft:vanilla"],
        _ => false,
    }
}

/// Reads only source level metadata. This does not check terrain, landing or destination.
pub fn check_pregen_source_level(level: &LevelData) -> Result<(), String> {
    pregen_source_level(level).map(|_| ())
}

fn pregen_source_level(level: &LevelData) -> Result<(&Compound, WorldMetadata), String> {
    if level.data_version() != Some(DATA_VERSION_1_21_11) || level.data().get(META_TAG).is_some() {
        return Err("only a vanilla Java 1.21.11 source is supported".into());
    }
    if !only_vanilla_datapacks(level) {
        return Err("enabled non-vanilla datapacks are not supported by pregen-only import".into());
    }
    if !only_vanilla_feature_flags(level) {
        return Err("non-default Minecraft feature flags are not supported by pregen-only import".into());
    }
    let worldgen = canonical_noise(level).ok_or(
        "only the three canonical vanilla dimensions and supported vanilla noise/biome presets are accepted",
    )?;
    let metadata = extract(level, Dimension::Overworld).map_err(|error| error.to_string())?;
    Ok((worldgen, metadata))
}

fn worldgen_hash(worldgen: &Compound) -> Result<String, PersistentLevelError> {
    use sha2::{Digest, Sha256};
    let mut raw = Vec::new();
    morecore_nbt::write_named(&mut raw, "", worldgen)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(format!("{:x}", Sha256::digest(&raw)))
}

fn publish_pregen_identity(
    root: &Path,
    original: &LevelData,
    worldgen: &Compound,
    metadata: WorldMetadata,
    dimension: Dimension,
) -> Result<(), PersistentLevelError> {
    let uid = format!("{:032x}", rand::random::<u128>());
    let flat = FlatSettings::default();
    let default = new_level(
        &flat,
        flat_profile(&flat, Dimension::Overworld)?,
        original
            .level_name()
            .filter(|n| !n.trim().is_empty() && n.len() <= 256)
            .unwrap_or("Imported world terrain"),
        metadata.game_mode,
        &uid,
        Dimension::Overworld,
    )?;
    let mut data = default.data().clone();
    data.insert("WorldGenSettings", worldgen.clone());
    let mut marker = Compound::new()
        .with("schema", SCHEMA)
        .with("id", uid.as_str())
        .with("terrain", "pregen-only")
        .with("worldgen", worldgen_hash(worldgen)?);
    if dimension != Dimension::Overworld {
        marker.insert("dimension", dimension.key());
        marker.insert("min_y", dimension.min_y());
        marker.insert("height", dimension.height() as i32);
    }
    data.insert(META_TAG, marker);
    let mut managed = LevelData::from_root(String::new(), Compound::new().with("Data", data))?;
    managed.copy_imported_clocks(original)?;
    managed.copy_native_environment_from(original);
    if dimension == Dimension::Overworld {
        managed.copy_imported_overworld_spawn(original, metadata.spawn)?;
    } else {
        managed.set_spawn(LevelSpawn {
            dimension: Identifier::parse(dimension.key()).expect("built-in dimension id"),
            position: metadata.spawn,
            yaw: 0.0,
            pitch: 0.0,
        })?;
    }
    managed.write_atomic(&root.join(LEVEL_FILE))?;
    create_owned_file(&root.join(OWNER_FILE), uid.as_bytes())?;
    sync_dir(root);
    Ok(())
}

/// Import stopped vanilla 1.21.11 flat Overworld terrain into a new server instance. This does
/// not import players, separate entity/POI data, other dimensions, or configuration/data packs.
/// The destination is exclusively created; a failed write leaves a quarantined partial copy
/// without an enabled server config. It is never reused on a subsequent invocation.
pub fn import_flat_overworld(source: &Path, destination: &Path) -> Result<String, String> {
    import_selected(source, destination, false, Dimension::Overworld, None, None)
}

/// Import canonical vanilla noise terrain into an isolated Overworld with no generator.
pub fn import_pregen_overworld(source: &Path, destination: &Path) -> Result<String, String> {
    import_selected(source, destination, true, Dimension::Overworld, None, None)
}

/// Import only the finished terrain of one vanilla dimension. The explicit spawn is
/// checked in the copied fully generated chunk; no portal, player or other dimension is imported.
pub fn import_pregen_dimension(
    source: &Path,
    destination: &Path,
    selected: &str,
    spawn: [i32; 3],
) -> Result<String, String> {
    let dimension = selected.parse::<Dimension>().map_err(|e| e.to_string())?;
    import_selected(
        source,
        destination,
        true,
        dimension,
        Some(BlockPos::new(spawn[0], spawn[1], spawn[2])),
        None,
    )
}

/// Import three canonical terrain dimensions into one new, standalone grouped instance.
pub fn import_pregen_group(
    source: &Path,
    destination: &Path,
    nether_spawn: [i32; 3],
    end_spawn: [i32; 3],
) -> Result<String, String> {
    import_pregen_group_at_spawns(source, destination, None, nether_spawn, end_spawn)
}

fn read_pregen_spawn_source(source: &Path) -> Result<(PathBuf, WorldMetadata, u16), String> {
    let source = checked_import_source(source)?;
    let path = source.join(LEVEL_FILE);
    let (_, level) = ImportLevelSnapshot::capture(&path)?;
    let (worldgen, metadata) = pregen_source_level(&level)?;
    Ok((
        source,
        metadata,
        fixed_pregen_overworld_biome(worldgen).unwrap_or(FlatSettings::default().biome),
    ))
}

/// Check the exact saved startup spawn of an already imported, stopped instance.
pub fn check_managed_pregen_spawn(
    server_dir: &Path,
    selected: &str,
    grouped: bool,
) -> Result<String, String> {
    check_managed_pregen_spawn_with_observation(server_dir, selected, grouped, || Ok(()))
}

fn check_managed_pregen_spawn_with_observation(
    server_dir: &Path,
    selected: &str,
    grouped: bool,
    after_terrain_read: impl FnOnce() -> Result<(), String>,
) -> Result<String, String> {
    use super::world_disk::WorldDisk;
    let dimension = selected.parse::<Dimension>().map_err(|error| error.to_string())?;
    let instance = if grouped {
        open_pregen_group(server_dir).map_err(|error| error.to_string())?
    } else {
        server_dir.canonicalize().map_err(|error| error.to_string())?
    };
    let root = instance.join(managed_directory(dimension));
    require_dir(&root).map_err(|error| error.to_string())?;
    require_file(&root.join(OWNER_FILE)).map_err(|error| error.to_string())?;
    let check_stopped = || match root.join(SESSION_FILE).symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.to_string()),
        Ok(_) => Err("Managed world has a session lock; stop it before checking its saved spawn.".into()),
    };
    check_stopped()?;
    let (level, metadata) =
        PersistentLevel::read_pregen_metadata(&root, dimension).map_err(|error| error.to_string())?;
    let biome = level
        .data()
        .get_compound("WorldGenSettings")
        .and_then(fixed_pregen_overworld_biome)
        .unwrap_or(FlatSettings::default().biome);
    let mut disk =
        WorldDisk::open_existing_root(root.clone(), dimension).map_err(|error| error.to_string())?;
    let spawn = metadata.spawn;
    let pos = spawn.chunk();
    let chunk = disk
        .load_chunk(
            pos,
            dimension.min_y(),
            dimension.height(),
            import_default_biome(dimension, biome),
        )
        .map_err(|error| format!("cannot read managed spawn chunk {pos:?}: {error}"))?
        .ok_or_else(|| format!("managed spawn chunk {pos:?} is missing for {}", dimension.key()))?;
    after_terrain_read()?;
    check_stopped()?;
    let (observed, _) =
        PersistentLevel::read_pregen_metadata(&root, dimension).map_err(|error| error.to_string())?;
    if !observed.same_nbt(&level) {
        return Err(
            "Managed level.dat changed while checking the saved spawn; retry with the world stopped.".into(),
        );
    }
    check_stopped()?;
    let landing = match validate_import_spawn(chunk.chunk(), spawn) {
        Ok(()) => "landing passed the import safety check".into(),
        Err(reason) => format!("landing would fail the import safety check: {reason}"),
    };
    Ok(format!(
        "Managed spawn {} {} {} ({}): saved terrain present; {landing}. Other chunks not checked. No files written.\n",
        spawn.x,
        spawn.y,
        spawn.z,
        dimension.key()
    ))
}

/// Reposition the managed spawn while exclusively holding its existing session.
pub fn relocate_managed_pregen_spawn(
    server_dir: &Path,
    selected: &str,
    coords: [i32; 3],
    grouped: bool,
) -> Result<String, String> {
    let dimension = selected.parse::<Dimension>().map_err(|error| error.to_string())?;
    let instance = if grouped {
        open_pregen_group(server_dir).map_err(|error| error.to_string())?
    } else {
        server_dir.canonicalize().map_err(|error| error.to_string())?
    };
    let mut level =
        PersistentLevel::open_pregen_in_dimension(&instance, dimension).map_err(|error| error.to_string())?;
    let [x, y, z] = coords;
    let spawn = BlockPos::new(x, y, z);
    let next = checked_import_spawn_metadata(level.metadata(), spawn, dimension)?;
    let biome = level
        .fixed_pregen_biome()
        .unwrap_or(FlatSettings::default().biome);
    let mut terrain = level.open_terrain_disk()?;
    let pos = spawn.chunk();
    let chunk = terrain
        .load_chunk(
            pos,
            dimension.min_y(),
            dimension.height(),
            import_default_biome(dimension, biome),
        )
        .map_err(|error| format!("cannot read requested spawn chunk {pos:?}: {error}"))?
        .ok_or_else(|| format!("requested spawn chunk {pos:?} is missing for {}", dimension.key()))?;
    validate_import_spawn(chunk.chunk(), spawn)
        .map_err(|reason| format!("unsafe managed spawn: {reason}"))?;
    if next == level.metadata() {
        return Ok(format!(
            "Managed spawn already at {x} {y} {z} ({}). No terrain or metadata changed.\n",
            dimension.key()
        ));
    }
    level.save(next).map_err(|error| error.to_string())?;
    Ok(format!(
        "Managed spawn updated to {x} {y} {z} ({}). Only level.dat changed.\n",
        dimension.key()
    ))
}

/// Check whether the saved Overworld spawn has a complete terrain record, as in implicit import.
pub fn check_pregen_saved_spawn(source: &Path) -> Result<String, String> {
    let (source, metadata, overworld_biome) = read_pregen_spawn_source(source)?;
    let spawn = metadata.spawn;
    check_source_spawn_record(&source, Dimension::Overworld, spawn, false, overworld_biome)
        .map_err(|detail| format!(
            "saved Overworld spawn {}, {}, {}: {detail}; choose another point with world-check-spawn overworld X Y Z",
            spawn.x, spawn.y, spawn.z
        ))?;
    Ok(format!(
        "Saved Overworld spawn {}, {}, {} has a fully generated chunk. Landing safety and other chunks were not checked. No files written.\n",
        spawn.x, spawn.y, spawn.z
    ))
}

/// Check one explicit landing in a stopped, supported vanilla world's source terrain.
pub fn check_pregen_spawn(source: &Path, selected: &str, spawn: [i32; 3]) -> Result<String, String> {
    let dimension = selected.parse::<Dimension>().map_err(|e| e.to_string())?;
    let (source, metadata, overworld_biome) = read_pregen_spawn_source(source)?;
    let [x, y, z] = spawn;
    let spawn = BlockPos::new(x, y, z);
    checked_import_spawn_metadata(metadata, spawn, dimension)?;
    check_source_spawn_record(&source, dimension, spawn, true, overworld_biome)?;
    Ok(format!(
        "Spawn {x}, {y}, {z} in {} passed the pregenerated landing check. No files written; other chunks were not checked.\n",
        dimension.key()
    ))
}

fn playable_import_spawn_y(dimension: Dimension) -> std::ops::RangeInclusive<i32> {
    let bottom = dimension.min_y();
    // Require room for both head and floor in the logical gameplay span.
    // The full stored span includes the Nether roof.
    bottom + 1..=bottom + dimension.logical_height() as i32 - 2
}

fn highest_import_spawn_y(dimension: Dimension, mut safe: impl FnMut(i32) -> bool) -> Option<i32> {
    playable_import_spawn_y(dimension).rev().find(|&y| safe(y))
}

/// Search one column of one pregenerated chunk for a point accepted by explicit spawn import.
pub fn find_pregen_spawn_column(source: &Path, selected: &str, x: i32, z: i32) -> Result<String, String> {
    let dimension = selected.parse::<Dimension>().map_err(|e| e.to_string())?;
    let (source, metadata, overworld_biome) = read_pregen_spawn_source(source)?;
    let base = BlockPos::new(x, dimension.min_y() + 1, z);
    checked_import_spawn_metadata(metadata, base, dimension)?;
    let (compression, encoded) = read_source_spawn_record(&source, dimension, base)?;
    let verified = decode_source_spawn_payload(
        compression,
        encoded,
        dimension,
        base,
        import_default_biome(dimension, overworld_biome),
    )?;
    let y = highest_import_spawn_y(dimension, |y| {
        validate_import_spawn(verified.chunk(), BlockPos::new(x, y, z)).is_ok()
    })
    .ok_or_else(|| format!("No supported landing in column {x}, {z} in {}", dimension.key()))?;
    Ok(format!(
        "Highest supported spawn in this column: {x} {y} {z} ({}). No files written; other columns were not checked.\n",
        dimension.key()
    ))
}

fn nearest_import_spawn(
    dimension: Dimension,
    target: BlockPos,
    safe: impl FnMut(BlockPos) -> bool,
) -> Option<BlockPos> {
    nearest_import_spawn_in_chunk(dimension, target, target.chunk(), safe)
}

fn nearest_import_spawn_in_chunk(
    dimension: Dimension,
    target: BlockPos,
    chunk: morecore_types::ChunkPos,
    mut safe: impl FnMut(BlockPos) -> bool,
) -> Option<BlockPos> {
    let edge_x = chunk.x * 16;
    let edge_z = chunk.z * 16;
    let mut best = None;
    for y in playable_import_spawn_y(dimension) {
        for z in edge_z..edge_z + 16 {
            for x in edge_x..edge_x + 16 {
                if x.unsigned_abs() >= 30_000_000 || z.unsigned_abs() >= 30_000_000 {
                    continue;
                }
                let d2 = (target.x - x).pow(2) + (target.y - y).pow(2) + (target.z - z).pow(2);
                // Deterministic tie break: lower Y, then lower Z, then lower X.
                if best.is_none_or(|(distance, _)| d2 < distance) {
                    let p = BlockPos::new(x, y, z);
                    if safe(p) {
                        best = Some((d2, p));
                    }
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Find the nearest supported landing in exactly one decoded source chunk.
pub fn find_pregen_spawn_near(source: &Path, selected: &str, coords: [i32; 3]) -> Result<String, String> {
    let dimension = selected.parse::<Dimension>().map_err(|e| e.to_string())?;
    let (source, metadata, overworld_biome) = read_pregen_spawn_source(source)?;
    let [x, y, z] = coords;
    let target = BlockPos::new(x, y, z);
    checked_import_spawn_metadata(metadata, target, dimension)?;
    let (compression, encoded) = read_source_spawn_record(&source, dimension, target)?;
    let verified = decode_source_spawn_payload(
        compression,
        encoded,
        dimension,
        target,
        import_default_biome(dimension, overworld_biome),
    )?;
    let found = nearest_import_spawn(dimension, target, |p| {
        validate_import_spawn(verified.chunk(), p).is_ok()
    })
    .ok_or_else(|| {
        format!(
            "No supported landing in the chunk containing {x} {y} {z} in {}",
            dimension.key()
        )
    })?;
    Ok(format!(
        "Nearest supported spawn in this chunk: {} {} {} ({}). No files written; adjacent chunks were not checked.\n",
        found.x,
        found.y,
        found.z,
        dimension.key()
    ))
}

/// Search a bounded 3×3 chunk neighborhood in stopped vanilla terrain.
pub fn find_pregen_spawn_nearby(source: &Path, selected: &str, coords: [i32; 3]) -> Result<String, String> {
    use morecore_types::ChunkPos;

    let dimension = selected.parse::<Dimension>().map_err(|e| e.to_string())?;
    let (source, metadata, biome) = read_pregen_spawn_source(source)?;
    let [x, y, z] = coords;
    let target = BlockPos::new(x, y, z);
    checked_import_spawn_metadata(metadata, target, dimension)?;
    let center = target.chunk();
    let mut best = None;
    let mut examined = 0;
    for dz in -1..=1 {
        for dx in -1..=1 {
            let pos = ChunkPos::new(center.x + dx, center.z + dz);
            if !terrain_import_chunk_in_bounds(i64::from(pos.x), i64::from(pos.z)) {
                continue;
            }
            let sample = BlockPos::new(pos.x * 16, y, pos.z * 16);
            let Some((compression, encoded)) = read_optional_source_spawn_record(&source, dimension, sample)?
            else {
                continue;
            };
            let Some(verified) = decode_optional_source_spawn_payload(
                compression,
                encoded,
                dimension,
                sample,
                import_default_biome(dimension, biome),
            )?
            else {
                continue;
            };
            examined += 1;
            if let Some(p) = nearest_import_spawn_in_chunk(dimension, target, pos, |p| {
                validate_import_spawn(verified.chunk(), p).is_ok()
            }) {
                let d2 = (p.x - x).pow(2) + (p.y - y).pow(2) + (p.z - z).pow(2);
                let key = (d2, p.y, p.z, p.x);
                if best.is_none_or(|(old, _)| key < old) {
                    best = Some((key, p));
                }
            }
        }
    }
    let (_, found) =
        best.ok_or_else(|| format!("No supported landing in {examined} saved chunks near {x} {y} {z}."))?;
    Ok(format!(
        "Nearest supported spawn across {examined} saved chunks: {} {} {} ({}). No files written.\n",
        found.x,
        found.y,
        found.z,
        dimension.key()
    ))
}

fn nether_diagnostic_source_seed(level: &LevelData) -> Result<i64, String> {
    if level.data_version() != Some(DATA_VERSION_1_21_11) || canonical_noise(level).is_none() {
        return Err("Expected a supported Java 1.21.11 vanilla noise world.".into());
    }
    if !only_vanilla_datapacks(level) || !only_vanilla_feature_flags(level) {
        return Err("Nether comparison requires vanilla datapacks and default feature flags.".into());
    }
    level
        .generation_seed()
        .ok_or_else(|| "Missing saved generation seed.".into())
}

/// Inspect one potential selected-stage Nether target in a stopped Java world.
pub fn inspect_pregen_nether_gap(
    source: &Path,
    x: i32,
    z: i32,
    compare_scratch: bool,
) -> Result<String, String> {
    use super::world_disk::WorldDisk;
    use morecore_types::ChunkPos;
    use morecore_world::chunk_nbt::ChunkNbt;

    let allowed = -crate::offline_nether_batch::MAX_NETHER_PREVIEW_CENTER
        ..=crate::offline_nether_batch::MAX_NETHER_PREVIEW_CENTER;
    if !allowed.contains(&x) || !allowed.contains(&z) {
        return Err("Nether gap coordinates leave no room for the neighboring window.".into());
    }
    let source = checked_import_source(source)?;
    let level_path = source.join(LEVEL_FILE);
    let (level_snapshot, level) = ImportLevelSnapshot::capture(&level_path)?;
    let seed = nether_diagnostic_source_seed(&level)?;
    let dimension = Dimension::Nether;
    let disk = WorldDisk::open_existing_root(source, dimension).map_err(|e| e.to_string())?;
    let mut observations = Vec::with_capacity(9);
    let mut read = |x, z| {
        let pos = ChunkPos::new(x, z);
        let fail = |detail| format!("Cannot verify Nether chunk {x} {z}: {detail}");
        let Some((raw, revision)) = disk
            .read_chunk_image(pos, true)
            .map_err(|e| fail(e.to_string()))?
        else {
            observations.push((pos, None));
            return Ok::<_, String>(None);
        };
        let terrain = canonical_import_record_in_dimension(&raw, pos, false, dimension)
            .map_err(fail)?
            .ok_or_else(|| fail("terrain is not fully generated".into()))?;
        let document = ChunkNbt::decode_in_dimension(
            &terrain,
            pos,
            dimension.min_y(),
            dimension.height(),
            import_default_biome(dimension, FlatSettings::default().biome),
            dimension,
        )
        .map_err(|e| fail(e.to_string()))?;
        observations.push((pos, Some(revision)));
        Ok(Some(document))
    };
    if read(x, z)?.is_some() {
        let (pos, revision) = observations[0];
        if !disk
            .matches_observed_chunk(pos, revision)
            .map_err(|error| format!("Cannot recheck Nether chunk {x} {z}: {error}"))?
        {
            return Err(format!(
                "Nether chunk {x} {z} changed during inspection; use a stopped copy."
            ));
        }
        level_snapshot.verify(&level_path)?;
        return Ok(format!(
            "Nether chunk {x} {z}: present. No generation or writes.\n"
        ));
    }
    let mut saved = 0;
    let mut faces = Vec::with_capacity(4);
    let mut inward = Vec::with_capacity(4);
    for dz in -1..=1 {
        for dx in -1..=1 {
            if (dx, dz) == (0, 0) {
                continue;
            }
            let neighbor = read(x + dx, z + dz)?;
            saved += usize::from(neighbor.is_some());
            // Only cardinal neighbors share a face; sample their inward side.
            let (side, fixed_x, fixed_z) = match (dx, dz) {
                (0, -1) => ("north", None, Some(15)),
                (-1, 0) => ("west", Some(15), None),
                (1, 0) => ("east", Some(0), None),
                (0, 1) => ("south", None, Some(0)),
                _ => continue,
            };
            let Some(neighbor) = neighbor else {
                faces.push(format!("{side}=missing"));
                continue;
            };
            let chunk = neighbor.chunk();
            let min_y = dimension.min_y();
            let max_y = min_y + dimension.height() as i32;
            let mut air = 0;
            for y in min_y..max_y {
                for horizontal in 0..16 {
                    air += usize::from(
                        chunk
                            .block(fixed_x.unwrap_or(horizontal), y, fixed_z.unwrap_or(horizontal))
                            .is_air(),
                    );
                }
            }
            faces.push(format!("{side}={air}/{} air", 16 * dimension.height()));
            if compare_scratch {
                inward.push((side, fixed_x, fixed_z, neighbor));
            }
        }
    }
    let comparison = if compare_scratch && !inward.is_empty() {
        let scratch =
            crate::offline_nether_batch::stage_selected_nether_stages_preview(seed, ChunkPos::new(x, z), 1)
                .map_err(|error| format!("Scratch preview unavailable: {error:?}"))?;
        let mut results = Vec::with_capacity(inward.len());
        let mut sections = Vec::with_capacity(inward.len());
        for (side, fixed_x, fixed_z, neighbor) in inward {
            let mismatches = nether_gap_face_mismatches(&scratch.center, neighbor.chunk(), fixed_x, fixed_z);
            let mismatch: usize = mismatches.iter().sum();
            results.push(format!("{side}={mismatch}/{}", 16 * dimension.height()));
            sections.push(format!("{side}={mismatches:?}"));
        }
        format!(
            " Scratch-to-saved adjacent air/non-air differences: {}. Selected stages only; adjacent cells need not match and these counts do not validate a seam. Differences by 16-block height section (lowest first, 256 cells each): {}.",
            results.join(", "),
            sections.join("; "),
        )
    } else if compare_scratch {
        " Scratch comparison skipped: no saved cardinal faces.".into()
    } else {
        String::new()
    };
    // A consistency check, not a save lock. The stopped-source contract still applies.
    for (pos, observed) in observations {
        if !disk
            .matches_observed_chunk(pos, observed)
            .map_err(|error| format!("Cannot recheck Nether chunk {} {}: {error}", pos.x, pos.z))?
        {
            return Err(format!(
                "Nether chunk {} {} changed during inspection; use a stopped copy.",
                pos.x, pos.z
            ));
        }
    }
    level_snapshot.verify(&level_path)?;
    Ok(format!(
        "Nether chunk {x} {z}: absent; seed {seed}; verified saved neighbors {saved}/8. Inward saved faces: {}. Coverage alone does not establish seam compatibility or vanilla parity. No writes.{comparison}\n",
        faces.join(", "),
    ))
}

/// Compare the generated-height blocks of one saved Nether center to a detached stage preview.
pub fn compare_pregen_nether_center(source: &Path, x: i32, z: i32) -> Result<String, String> {
    compare_pregen_nether_center_with_section(source, x, z, None)
}

/// Optionally list up to sixteen differing cells in one logical height section.
pub fn compare_pregen_nether_center_with_section(
    source: &Path,
    x: i32,
    z: i32,
    section: Option<u8>,
) -> Result<String, String> {
    compare_pregen_nether_center_with_options(source, x, z, section, false)
}

/// Compare saved blocks, optionally sampling one band and comparing explicit biomes.
pub fn compare_pregen_nether_center_with_options(
    source: &Path,
    x: i32,
    z: i32,
    section: Option<u8>,
    biomes: bool,
) -> Result<String, String> {
    use super::world_disk::WorldDisk;
    use morecore_types::ChunkPos;
    use morecore_world::chunk_nbt::ChunkNbt;

    let allowed = -crate::offline_nether_batch::MAX_NETHER_PREVIEW_CENTER
        ..=crate::offline_nether_batch::MAX_NETHER_PREVIEW_CENTER;
    if !allowed.contains(&x) || !allowed.contains(&z) {
        return Err("Nether center coordinates leave no room for the neighboring window.".into());
    }
    if section.is_some_and(|n| n >= 8) {
        return Err("Nether height section must be in 0..=7.".into());
    }
    const SAMPLE_LIMIT: usize = 16;
    let mut samples = Vec::new();
    let source = checked_import_source(source)?;
    let level_path = source.join(LEVEL_FILE);
    let (snapshot, level) = ImportLevelSnapshot::capture(&level_path)?;
    let seed = nether_diagnostic_source_seed(&level)?;
    let dimension = Dimension::Nether;
    let pos = ChunkPos::new(x, z);
    let disk = WorldDisk::open_existing_root(source, dimension).map_err(|error| error.to_string())?;
    let (raw, revision) = disk
        .read_chunk_image(pos, true)
        .map_err(|error| format!("Cannot read Nether center {x} {z}: {error}"))?
        .ok_or_else(|| format!("Nether center {x} {z} is absent."))?;
    let terrain = canonical_import_record_in_dimension(&raw, pos, false, dimension)?
        .ok_or_else(|| format!("Nether center {x} {z} is not fully generated."))?;
    let biome_coverage = if biomes {
        let (_, document) = morecore_nbt::read_named(
            &mut terrain.as_ref(),
            morecore_nbt::ReadLimits {
                max_depth: 64,
                max_bytes: 32 * 1024 * 1024,
            },
        )
        .map_err(|error| error.to_string())?;
        Some(
            morecore_world::chunk_nbt::explicit_nether_biome_sections(&document)
                .map_err(|error| format!("Cannot inspect Nether biome coverage: {error}"))?,
        )
    } else {
        None
    };
    let saved = ChunkNbt::decode_in_dimension(
        &terrain,
        pos,
        dimension.min_y(),
        dimension.height(),
        import_default_biome(dimension, FlatSettings::default().biome),
        dimension,
    )
    .map_err(|error| error.to_string())?;
    let scratch = crate::offline_nether_batch::stage_selected_nether_stages_preview(seed, pos, 1)
        .map_err(|error| format!("Scratch preview unavailable: {error:?}"))?;
    let mut differences = 0;
    let mut first = None;
    let mut pairs = std::collections::BTreeMap::new();
    let mut sections = [0_u32; Dimension::Nether.logical_height().div_ceil(16) as usize];
    for y in 0..dimension.logical_height() as i32 {
        for dz in 0..16 {
            for dx in 0..16 {
                let left = saved.chunk().block(dx, y, dz);
                let right = scratch.center.block(dx, y, dz);
                if left != right {
                    differences += 1;
                    sections[(y / 16) as usize] += 1;
                    *pairs.entry((left, right)).or_insert(0_u32) += 1;
                    let cell = (x * 16 + dx, y, z * 16 + dz, left, right);
                    first.get_or_insert(cell);
                    if section == Some((y / 16) as u8) && samples.len() < SAMPLE_LIMIT {
                        samples.push(cell);
                    }
                }
            }
        }
    }
    if !disk
        .matches_observed_chunk(pos, Some(revision))
        .map_err(|error| format!("Cannot recheck Nether center {x} {z}: {error}"))?
    {
        return Err(format!(
            "Nether center {x} {z} changed during inspection; use a stopped copy."
        ));
    }
    snapshot.verify(&level_path)?;
    let cells = 256 * dimension.logical_height();
    let first = first.map_or_else(String::new, |(x, y, z, saved, scratch)| {
        format!(" First difference at {x} {y} {z}: saved {saved}, scratch {scratch}.")
    });
    let mut report = format!(
        "Nether center {x} {z}: {differences}/{cells} different block states at Y=0..127.{first} Selected stages only; no vanilla parity claim. No files written.\n"
    );
    append_nether_difference_pairs(&mut report, pairs);
    if differences != 0 {
        use std::fmt::Write;
        report.push_str("Changed cells by height section:");
        for (index, count) in sections.into_iter().enumerate().filter(|&(_, count)| count != 0) {
            let from = index * 16;
            write!(report, " Y={from}..{}={count}", from + 15).unwrap();
        }
        report.push('\n');
    }
    if let Some(section) = section {
        use std::fmt::Write;
        let y = usize::from(section) * 16;
        writeln!(
            report,
            "Differing cells at Y={y}..{}: showing {} of {} (ordered Y, Z, X)",
            y + 15,
            samples.len(),
            sections[usize::from(section)]
        )
        .unwrap();
        for (x, y, z, saved, scratch) in samples {
            writeln!(report, "  {x} {y} {z}: saved {saved}, scratch {scratch}").unwrap();
        }
    }
    if let Some(coverage) = biome_coverage {
        report.push_str(&nether_biome_delta(coverage, saved.chunk(), &scratch.center)?);
    }
    Ok(report)
}

fn nether_biome_delta(
    coverage: [bool; 8],
    saved: &morecore_world::chunk::Chunk,
    scratch: &morecore_world::chunk::Chunk,
) -> Result<String, String> {
    let absent: Vec<_> = (0..8).filter(|&section| !coverage[section]).collect();
    if !absent.is_empty() {
        return Ok(format!(
            "Nether biomes unavailable: missing explicit palettes in sections {absent:?}.\n"
        ));
    }

    let pos = saved.pos();
    let mut count = 0;
    let mut first = None;
    for y in 0..32 {
        for z in 0..4 {
            for x in 0..4 {
                let name = |chunk: &morecore_world::chunk::Chunk| {
                    morecore_data::BIOMES
                        .get(usize::from(chunk.biome(x * 4, y * 4, z * 4)))
                        .copied()
                        .ok_or("Unknown canonical Nether biome ID.")
                };
                let (left, right) = (name(saved)?, name(scratch)?);
                if left != right {
                    count += 1;
                    first.get_or_insert((pos.x * 4 + x, y, pos.z * 4 + z, left, right));
                }
            }
        }
    }

    let first = first.map_or_else(String::new, |(x, y, z, left, right)| {
        format!(" First at quart {x} {y} {z}: saved minecraft:{left}, scratch minecraft:{right}.")
    });
    Ok(format!(
        "Nether biomes: {count}/512 differing quart cells.{first} Selected stages only; no vanilla parity claim.\n"
    ))
}

fn append_nether_difference_pairs(
    report: &mut String,
    pairs: std::collections::BTreeMap<(BlockState, BlockState), u32>,
) {
    use std::{cmp::Reverse, fmt::Write};
    const TOP: usize = 8;
    let mut pairs: Vec<_> = pairs.into_iter().collect();
    pairs.sort_unstable_by_key(|&(states, count)| (Reverse(count), states));
    for &((saved, scratch), count) in pairs.iter().take(TOP) {
        writeln!(report, "  {count}: saved {saved}, scratch {scratch}").unwrap();
    }
    if pairs.len() > TOP {
        let omitted: u32 = pairs[TOP..].iter().map(|(_, count)| count).sum();
        writeln!(
            report,
            "  {omitted}: other differences ({} pairs)",
            pairs.len() - TOP
        )
        .unwrap();
    }
}

const NETHER_GAP_SECTIONS: usize = morecore_types::Dimension::Nether.height() as usize / 16;

fn nether_gap_face_mismatches(
    scratch: &morecore_world::chunk::Chunk,
    neighbor: &morecore_world::chunk::Chunk,
    fixed_x: Option<i32>,
    fixed_z: Option<i32>,
) -> [usize; NETHER_GAP_SECTIONS] {
    let dimension = morecore_types::Dimension::Nether;
    let mut mismatches = [0; NETHER_GAP_SECTIONS];
    for y in dimension.min_y()..dimension.min_y() + dimension.height() as i32 {
        for h in 0..16 {
            let neighbor_air = neighbor
                .block(fixed_x.unwrap_or(h), y, fixed_z.unwrap_or(h))
                .is_air();
            let scratch_air = scratch
                .block(fixed_x.map_or(h, |x| 15 - x), y, fixed_z.map_or(h, |z| 15 - z))
                .is_air();
            mismatches[(y - dimension.min_y()) as usize / 16] += usize::from(neighbor_air != scratch_air);
        }
    }
    mismatches
}

#[cfg(test)]
#[test]
fn nether_gap_comparison_uses_opposite_inward_faces() {
    use morecore_types::ChunkPos;
    use morecore_world::chunk::Chunk;
    let dimension = morecore_types::Dimension::Nether;
    let mut scratch = Chunk::new(
        ChunkPos::new(1, 0),
        dimension.min_y(),
        dimension.height(),
        FlatSettings::default().biome,
    );
    let mut neighbor = Chunk::new(
        ChunkPos::new(0, 0),
        dimension.min_y(),
        dimension.height(),
        FlatSettings::default().biome,
    );
    let solid = BlockState::parse("minecraft:netherrack").unwrap();
    scratch.set_block(0, 60, 2, solid);
    scratch.set_block(15, 60, 4, solid);
    neighbor.set_block(15, 60, 2, solid);
    assert_eq!(
        nether_gap_face_mismatches(&scratch, &neighbor, Some(15), None),
        [0; NETHER_GAP_SECTIONS]
    );
    neighbor.set_block(15, 61, 2, solid);
    scratch.set_block(0, 64, 2, solid);
    assert!(neighbor.set_block(15, 255, 2, solid).is_some());
    let mut expected = [0; NETHER_GAP_SECTIONS];
    expected[3] = 1;
    expected[4] = 1;
    expected[15] = 1;
    assert_eq!(
        nether_gap_face_mismatches(&scratch, &neighbor, Some(15), None),
        expected
    );
}

/// Report the native terrain guard for one coordinate without importing a world.
pub fn inspect_pregen_terrain_edit(
    source: &Path,
    selected: &str,
    coords: [i32; 3],
) -> Result<String, String> {
    use super::world_disk::WorldDisk;
    use morecore_types::ChunkPos;

    let dimension = selected.parse::<Dimension>().map_err(|e| e.to_string())?;
    let (source, _, biome) = read_pregen_spawn_source(source)?;
    let [x, y, z] = coords;
    let pos = BlockPos::new(x, y, z);
    let home = pos.chunk();
    if !terrain_import_chunk_in_bounds(i64::from(home.x), i64::from(home.z))
        || !(dimension.min_y()..dimension.min_y() + dimension.height() as i32).contains(&y)
    {
        return Err("Terrain edit position is outside the native dimension envelope.".into());
    }
    let mut disk = WorldDisk::open_existing_root(source, dimension).map_err(|e| e.to_string())?;
    let mut read = |chunk| {
        disk.load_chunk(
            chunk,
            dimension.min_y(),
            dimension.height(),
            import_default_biome(dimension, biome),
        )
        .map_err(|error| error.to_string())
    };
    let classify = || format!("Terrain edit {x} {y} {z} ({}): ", dimension.key());
    let Some(chunk) = read(home)? else {
        return Ok(format!(
            "{}read-only (no saved terrain). No files written.\n",
            classify()
        ));
    };
    if !chunk.can_edit_block(pos) {
        return Ok(format!(
            "{}read-only (retained terrain guard). No files written.\n",
            classify()
        ));
    }
    let edge = |coord: i32| match coord.rem_euclid(16) {
        0 => Some(-1),
        15 => Some(1),
        _ => None,
    };
    for neighbor in [
        edge(x).map(|dx| ChunkPos::new(home.x + dx, home.z)),
        edge(z).map(|dz| ChunkPos::new(home.x, home.z + dz)),
    ]
    .into_iter()
    .flatten()
    {
        if terrain_import_chunk_in_bounds(i64::from(neighbor.x), i64::from(neighbor.z))
            && read(neighbor)?.is_some_and(|chunk| chunk.blocks_neighbor_edits(pos))
        {
            return Ok(format!(
                "{}read-only (neighbor retained tick). No files written.\n",
                classify()
            ));
        }
    }
    Ok(format!(
        "{}terrain guard allows this cell. No permissions, proposed block, full import, or writes checked.\n",
        classify()
    ))
}

fn read_source_spawn_record(
    source: &Path,
    dimension: Dimension,
    spawn: BlockPos,
) -> Result<(morecore_world::anvil::Compression, Vec<u8>), String> {
    read_optional_source_spawn_record(source, dimension, spawn)?.ok_or_else(|| {
        let chunk = spawn.chunk();
        format!(
            "spawn is not in a fully generated chunk: {}, {} in {} (no Anvil slot record)",
            chunk.x,
            chunk.z,
            dimension.key()
        )
    })
}

fn read_optional_source_spawn_record(
    source: &Path,
    dimension: Dimension,
    spawn: BlockPos,
) -> Result<Option<(morecore_world::anvil::Compression, Vec<u8>)>, String> {
    use morecore_world::anvil::{ChunkPayload, RegionFile, RegionPos};

    let chunk = spawn.chunk();
    let region_pos = RegionPos::from_chunk(chunk);
    let terrain = dimension_terrain_root(source, dimension);
    let dir = terrain.join("region");
    let path = dir.join(region_pos.file_name());
    let at_spawn = |reason: &dyn std::fmt::Display| {
        format!(
            "spawn is not in a fully generated chunk: {}, {} in {} ({}): {reason}",
            chunk.x,
            chunk.z,
            dimension.key(),
            region_pos.file_name()
        )
    };
    for folder in [&terrain, &dir] {
        match folder.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(at_spawn(&e)),
            Ok(meta) if !meta.file_type().is_dir() || import_path_is_reparse_point(&meta) => {
                return Err(at_spawn(&"not a regular terrain directory"));
            }
            Ok(_) => {}
        }
    }
    let handle = match open_ordinary_source_read_handle(&path) {
        Ok(handle) => handle,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(at_spawn(&e)),
    };
    let mut region = RegionFile::from_read_handle(handle, region_pos).map_err(|e| at_spawn(&e))?;
    let Some(record) = region.read_chunk(chunk).map_err(|e| at_spawn(&e))? else {
        return Ok(None);
    };
    let encoded = match record.payload {
        ChunkPayload::Inline(data) => data,
        ChunkPayload::External { file_name } => {
            let from = dir.join(&file_name);
            require_file(&from)
                .map_err(|e| at_spawn(&format_args!("missing or unavailable sidecar {file_name}: {e}")))?;
            let revision = ImportRegionRevision::capture(&from).map_err(|e| at_spawn(&e))?;
            if revision.len == 0 || revision.len > super::world_disk::MAX_COMPRESSED as u64 {
                return Err(at_spawn(&format_args!(
                    "invalid size of external terrain sidecar {file_name}"
                )));
            }
            read_import_sidecar(&from, &revision).map_err(|e| at_spawn(&e))?
        }
    };
    Ok(Some((record.compression, encoded)))
}

fn check_source_spawn_record(
    source: &Path,
    dimension: Dimension,
    spawn: BlockPos,
    explicit: bool,
    overworld_biome: u16,
) -> Result<(), String> {
    let (compression, encoded) = read_source_spawn_record(source, dimension, spawn)?;
    verify_source_spawn_payload(
        compression,
        encoded,
        dimension,
        spawn,
        explicit,
        import_default_biome(dimension, overworld_biome),
    )
}

/// As above, optionally validate a replacement Overworld landing before publishing the group.
pub fn import_pregen_group_at_spawns(
    source: &Path,
    destination: &Path,
    overworld_spawn: Option<[i32; 3]>,
    nether_spawn: [i32; 3],
    end_spawn: [i32; 3],
) -> Result<String, String> {
    let fmt = |e: &dyn std::fmt::Display| e.to_string();
    let (source, destination) = checked_import_paths(source, destination)?;
    let source_level = source.join(LEVEL_FILE);
    let (before, level) = ImportLevelSnapshot::capture(&source_level)?;
    let (worldgen, metadata) = pregen_source_level(&level)?;
    let overworld_biome = fixed_pregen_overworld_biome(worldgen).unwrap_or(FlatSettings::default().biome);
    let coords = |[x, y, z]: [i32; 3]| BlockPos::new(x, y, z);
    let selections = [
        (Dimension::Overworld, overworld_spawn.map(coords)),
        (Dimension::Nether, Some(coords(nether_spawn))),
        (Dimension::End, Some(coords(end_spawn))),
    ];
    // Reject invalid later inputs before creating a staging tree or copying earlier worlds.
    for (dimension, spawn) in selections {
        if let Some(spawn) = spawn {
            checked_import_spawn_metadata(metadata, spawn, dimension)?;
        }
    }

    // A bounded spawn check for each member avoids copying prior dimensions when a later
    // member has unusable terrain. Each copied member is still validated in full.
    for (dimension, spawn) in selections {
        check_source_spawn_record(
            &source,
            dimension,
            spawn.unwrap_or(metadata.spawn),
            spawn.is_some(),
            overworld_biome,
        )?;
    }

    if !create_root(&destination).map_err(|e| fmt(&e))? {
        return Err("destination already exists; choose an unused directory".into());
    }
    let staging = destination.join(".pregen-import-staging");
    let result: Result<String, String> = (|| {
        if !create_root(&staging).map_err(|e| fmt(&e))? {
            return Err("pregen group staging already exists".into());
        }
        let mut members = Vec::new();
        let mut source_terrain = Vec::new();
        let mut report = String::new();
        for (dim, spawn) in selections {
            let child = staging.join(managed_directory(dim));
            report.push_str(&import_selected(
                &source,
                &child,
                true,
                dim,
                spawn,
                Some(GroupImportMember {
                    level: &level,
                    terrain: &mut source_terrain,
                }),
            )?);
            members.push((dim, child));
        }
        let group = destination.join(MULTIWORLD_DIRECTORY);
        if !create_root(&group).map_err(|e| fmt(&e))? {
            return Err("destination group already exists".into());
        }
        relocate_pregen_members(&staging, &group, members, sync_import_directory).map_err(|e| fmt(&e))?;
        publish_verified_pregen_group(&destination, &group, &source_level, &before, &source_terrain)?;
        Ok(format!(
            "{report}Imported grouped pregen terrain into {}. Start MoreCore there after manually accepting the EULA. Players, entities and POI were not imported.\n",
            destination.display()
        ))
    })();
    let report = result.map_err(|e| {
        format!(
            "{e}; incomplete group left at {} (not enabled)",
            destination.display()
        )
    })?;
    confirm_visible_import_config(&destination, sync_import_directory)?;
    Ok(report)
}

/// Make all renamed member-directory entries durable before the group can be published.
fn relocate_pregen_members(
    staging: &Path,
    group: &Path,
    members: Vec<(Dimension, PathBuf)>,
    mut sync: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    for (dim, child) in &members {
        let name = managed_directory(*dim);
        let final_path = group.join(name);
        match final_path.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "destination member already exists",
                ));
            }
        }
        fs::rename(child.join(name), &final_path)?;
    }
    // Flush the new entries before deleting the old namespace. A sync failure must stop
    // publication, rather than producing a runnable config over a potentially partial group.
    sync(group)?;
    for (_, child) in members {
        sync(&child)?;
        fs::remove_dir(child)?;
    }
    sync(staging)?;
    fs::remove_dir(staging)
}

/// Revalidate the stopped source before making copied members recognizable as a ready group.
fn publish_verified_pregen_group(
    destination: &Path,
    group: &Path,
    source_level: &Path,
    before: &ImportLevelSnapshot,
    source_terrain: &[ImportedSourceTerrain],
) -> Result<(), String> {
    publish_verified_pregen_group_with_fence(
        destination,
        group,
        source_level,
        before,
        source_terrain,
        fence_import_destination,
    )
}

fn publish_verified_pregen_group_with_fence(
    destination: &Path,
    group: &Path,
    source_level: &Path,
    before: &ImportLevelSnapshot,
    source_terrain: &[ImportedSourceTerrain],
    fence: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<(), String> {
    let source = source_level
        .parent()
        .ok_or("source level.dat has no world directory")?;
    let recheck_source = || {
        verify_group_import_sources(source_terrain)?;
        before.verify(source_level).map_err(io::Error::other)?;
        check_terrain_import_layout(source)?;
        Ok(())
    };
    recheck_source().map_err(|error: io::Error| error.to_string())?;
    let manifest = pregen_group_manifest(group).map_err(|error| error.to_string())?;
    publish_pregen_group_marker(group, manifest.as_bytes()).map_err(|error| error.to_string())?;
    publish_import_config_after_source_check(
        &destination.join("morecore.toml"),
        b"[world]\ndimension = \"overworld\"\nmultiworld = true\npersistent = true\ngenerator = \"pregen-only\"\n",
        fence,
        recheck_source,
    )
    .map_err(|error| error.to_string())
}

/// Keep the exact bounded source gzip, not just decoded NBT equality. A save
/// rewritten or replaced while copying violates the stopped-source contract.
struct ImportLevelSnapshot {
    compressed: Vec<u8>,
    revision: ImportRegionRevision,
}

impl ImportLevelSnapshot {
    fn capture(path: &Path) -> Result<(Self, LevelData), String> {
        let captured = || {
            let revision = ImportRegionRevision::capture(path)?;
            let compressed = Self::read_verified(path, &revision)?;
            let decoded = LevelData::decode_gzip_single_member(&compressed)?;
            Ok::<_, PersistentLevelError>((Self { compressed, revision }, decoded))
        };
        captured().map_err(|e| format!("source level.dat: {e}"))
    }

    fn read_verified(path: &Path, revision: &ImportRegionRevision) -> Result<Vec<u8>, PersistentLevelError> {
        revision.verify_path(path)?;
        let input = open_ordinary_source_read_handle(path)?;
        revision.verify_handle(&input)?;
        let bytes = LevelData::read_gzip_handle(&input)?;
        revision.verify_handle(&input)?;
        revision.verify_path(path)?;
        if bytes.len() as u64 != revision.len {
            return Err(io::Error::other("level.dat size changed while reading").into());
        }
        Ok(bytes)
    }

    fn verify(&self, path: &Path) -> Result<(), String> {
        const CHANGED: &str = "source level.dat changed; stop vanilla before importing";
        let current = Self::read_verified(path, &self.revision).map_err(|_| CHANGED)?;
        if current == self.compressed {
            Ok(())
        } else {
            Err(CHANGED.into())
        }
    }
}

enum ImportMemberLevel<'a> {
    Standalone(ImportLevelSnapshot, LevelData),
    Grouped(&'a LevelData),
}

impl<'a> ImportMemberLevel<'a> {
    fn open(path: &Path, grouped: Option<&'a LevelData>) -> Result<Self, String> {
        match grouped {
            Some(level) => Ok(Self::Grouped(level)),
            None => {
                ImportLevelSnapshot::capture(path).map(|(snapshot, level)| Self::Standalone(snapshot, level))
            }
        }
    }

    fn data(&self) -> &LevelData {
        match self {
            Self::Standalone(_, level) => level,
            Self::Grouped(level) => level,
        }
    }

    fn verify_standalone(&self, path: &Path) -> Result<(), String> {
        match self {
            Self::Standalone(snapshot, _) => snapshot.verify(path),
            Self::Grouped(_) => Err("grouped member cannot publish a standalone configuration".into()),
        }
    }
}

#[derive(PartialEq, Eq)]
struct ImportRegionRevision {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity_and_change_time: (u64, u64, i64, i64),
    #[cfg(windows)]
    identity: (u64, u64),
}

impl ImportRegionRevision {
    fn capture(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        {
            Self::from_handle(&open_ordinary_source_read_handle(path)?)
        }
        #[cfg(not(windows))]
        {
            Self::from_metadata(path.symlink_metadata()?)
        }
    }

    fn from_handle(file: &File) -> io::Result<Self> {
        #[cfg(windows)]
        {
            let meta = file.metadata()?;
            if !meta.is_file() || import_path_is_reparse_point(&meta) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "source region is not a regular file",
                ));
            }
            let info = winapi_util::file::information(file)?;
            Ok(Self {
                len: meta.len(),
                modified: meta.modified()?,
                identity: (info.volume_serial_number(), info.file_index()),
            })
        }
        #[cfg(not(windows))]
        {
            Self::from_metadata(file.metadata()?)
        }
    }

    #[cfg(not(windows))]
    fn from_metadata(meta: fs::Metadata) -> io::Result<Self> {
        if !meta.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "source region is not a regular file",
            ));
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity_and_change_time: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }

    fn verify_path(&self, path: &Path) -> io::Result<()> {
        self.verify(Self::capture(path)?)
    }

    fn verify_handle(&self, file: &File) -> io::Result<()> {
        self.verify(Self::from_handle(file)?)
    }

    fn verify(&self, actual: Self) -> io::Result<()> {
        if *self == actual {
            Ok(())
        } else {
            Err(io::Error::other(
                "source region changed during import; stop the source server",
            ))
        }
    }
}

/// The final listing must come from the original ordinary region directory.
#[derive(PartialEq, Eq)]
struct ImportRegionDirectory {
    #[cfg(unix)]
    device_and_inode: (u64, u64),
    #[cfg(windows)]
    identity: (u64, u64),
}

impl ImportRegionDirectory {
    fn capture(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(path)?;
            let meta = file.metadata()?;
            if !meta.is_dir() || import_path_is_reparse_point(&meta) {
                return Err(io::Error::other(
                    "source region path is not an ordinary directory",
                ));
            }
            let info = winapi_util::file::information(&file)?;
            Ok(Self {
                identity: (info.volume_serial_number(), info.file_index()),
            })
        }
        #[cfg(not(windows))]
        {
            let meta = path.symlink_metadata()?;
            if !meta.is_dir() || import_path_is_reparse_point(&meta) {
                return Err(io::Error::other(
                    "source region path is not an ordinary directory",
                ));
            }
            #[cfg(unix)]
            use std::os::unix::fs::MetadataExt as _;
            Ok(Self {
                #[cfg(unix)]
                device_and_inode: (meta.dev(), meta.ino()),
            })
        }
    }

    fn verify(&self, path: &Path) -> io::Result<()> {
        if *self == Self::capture(path)? {
            Ok(())
        } else {
            Err(io::Error::other(
                "source region directory changed during import; stop the source server",
            ))
        }
    }
}

fn import_path_is_reparse_point(_meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        _meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

/// Recheck every previously selected source region and the directory membership
/// before publishing a completed import. The source must still be offline:
/// these observations do not make a transactional snapshot of a running world.
fn verify_import_region_set<'a>(
    dir: &Path,
    directory: &ImportRegionDirectory,
    regions: impl IntoIterator<Item = (&'a Path, &'a ImportRegionRevision)>,
) -> io::Result<()> {
    directory.verify(dir)?;
    let mut expected = regions.into_iter().collect::<std::collections::BTreeMap<_, _>>();
    let changed = || io::Error::other("source region set changed during import; stop the source server");
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let revision = expected.remove(path.as_path()).ok_or_else(changed)?;
        revision.verify_path(&path)?;
    }
    if !expected.is_empty() {
        return Err(changed());
    }
    directory.verify(dir)
}

/// Optional exact SavedData snapshot. The source must be offline.
#[derive(PartialEq, Eq)]
struct ImportBorder {
    bytes: Vec<u8>,
    revision: ImportRegionRevision,
}

/// Inspect the same bounded, exact SavedData that terrain import would accept.
pub fn inspect_terrain_import_border(
    terrain: &Path,
) -> io::Result<Option<super::world_border_data::VanillaBorder>> {
    Ok(ImportBorder::capture_with_info(terrain)?.map(|(_, info)| info))
}

impl ImportBorder {
    fn capture(terrain: &Path) -> io::Result<Option<Self>> {
        Ok(Self::capture_with_info(terrain)?.map(|(snapshot, _)| snapshot))
    }

    fn capture_with_info(
        terrain: &Path,
    ) -> io::Result<Option<(Self, super::world_border_data::VanillaBorder)>> {
        use super::world_border_data::{MAX_BORDER_FILE, decode_vanilla_border};
        let data = terrain.join("data");
        let path = data.join("world_border.dat");
        let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
        Self::require_ordinary_root(terrain)?;
        let optional_meta = |path: &Path| match path.symlink_metadata() {
            Ok(meta) => Ok(Some(meta)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        };
        let Some(dir) = optional_meta(&data)? else {
            return Ok(None);
        };
        if !dir.is_dir() || import_path_is_reparse_point(&dir) {
            return Err(invalid(
                "world border data directory is not an ordinary directory",
            ));
        }
        let Some(meta) = optional_meta(&path)? else {
            return Ok(None);
        };
        if !meta.is_file() || import_path_is_reparse_point(&meta) || meta.len() > MAX_BORDER_FILE as u64 {
            return Err(invalid("world border SavedData is not a bounded ordinary file"));
        }
        let revision = ImportRegionRevision::capture(&path)?;
        let file = open_ordinary_source_read_handle(&path)?;
        revision.verify_handle(&file)?;
        let mut bytes = Vec::new();
        (&file).take(MAX_BORDER_FILE as u64 + 1).read_to_end(&mut bytes)?;
        revision.verify_handle(&file)?;
        revision.verify_path(&path)?;
        let info = decode_vanilla_border(&bytes).map_err(invalid)?;
        Ok(Some((Self { bytes, revision }, info)))
    }

    fn require_ordinary_root(root: &Path) -> io::Result<()> {
        let meta = root.symlink_metadata()?;
        if !meta.is_dir() || import_path_is_reparse_point(&meta) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "world border dimension root is not an ordinary directory",
            ));
        }
        Ok(())
    }

    fn verify(terrain: &Path, expected: Option<&Self>) -> io::Result<()> {
        if Self::capture(terrain)?.as_ref() != expected {
            return Err(io::Error::other(
                "world border SavedData changed during import; stop the source server",
            ));
        }
        Ok(())
    }

    fn write_to(&self, terrain: &Path) -> io::Result<()> {
        Self::require_ordinary_root(terrain)?;
        let data = terrain.join("data");
        // Fresh import destination: do not reuse an existing directory (including links).
        fs::create_dir(&data)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(data.join("world_border.dat"))?;
        file.write_all(&self.bytes)?;
        file.sync_all()?;
        sync_import_directory(&data)
    }
}

struct ImportedSourceTerrain {
    dir: PathBuf,
    directory: ImportRegionDirectory,
    regions: Vec<(PathBuf, ImportRegionRevision)>,
    border: Option<ImportBorder>,
}

fn verify_group_import_sources(terrains: &[ImportedSourceTerrain]) -> io::Result<()> {
    for terrain in terrains {
        let root = terrain
            .dir
            .parent()
            .expect("region directory has a dimension root");
        ImportBorder::verify(root, terrain.border.as_ref())
            .map_err(|error| io::Error::other(format!("{}: {error}", root.display())))?;
        verify_import_region_set(
            &terrain.dir,
            &terrain.directory,
            terrain
                .regions
                .iter()
                .map(|(path, revision)| (path.as_path(), revision)),
        )
        .map_err(|error| io::Error::other(format!("{}: {error}", terrain.dir.display())))?;
    }
    Ok(())
}

fn checked_import_source(source: &Path) -> Result<PathBuf, String> {
    let fmt = |e: &dyn std::fmt::Display| e.to_string();
    // Normalize trailing slashes before inspecting each path component for symlinks.
    let requested: PathBuf = source.components().collect();
    for ancestor in requested.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        require_dir(ancestor).map_err(|e| fmt(&e))?;
    }
    requested.canonicalize().map_err(|e| fmt(&e))
}

/// Check the Java data directory reserved for custom dimensions without traversing it.
/// Returns true only for an ordinary, verified empty directory. A leftover
/// world with actual custom data must not receive a runnable terrain-only copy
/// that silently leaves that data behind. Inspect stopped sources only.
pub fn check_terrain_import_layout(source: &Path) -> io::Result<bool> {
    const ROOT: &str = "source dimensions/";
    let path = source.join("dimensions");
    let contextual = |error: io::Error| io::Error::new(error.kind(), format!("{ROOT}: {error}"));
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(contextual(error)),
    };
    if !metadata.file_type().is_dir() || import_path_is_reparse_point(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source dimensions/ is not a real directory; terrain-only import refuses links and non-directory entries",
        ));
    }
    if fs::read_dir(&path)
        .map_err(contextual)?
        .next()
        .transpose()
        .map_err(contextual)?
        .is_some()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source dimensions/ is not empty; terrain-only import cannot copy custom dimension data",
        ));
    }
    Ok(true)
}

fn checked_import_paths(source: &Path, destination: &Path) -> Result<(PathBuf, PathBuf), String> {
    let fmt = |e: &dyn std::fmt::Display| e.to_string();
    let source = checked_import_source(source)?;
    check_terrain_import_layout(&source).map_err(|error| fmt(&error))?;
    let name = destination
        .file_name()
        .ok_or("destination must name a new directory")?;
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = parent.canonicalize().map_err(|e| fmt(&e))?;
    let destination = parent.join(name);
    if destination.starts_with(&source) {
        return Err("destination must be outside the vanilla source".into());
    }
    Ok((source, destination))
}

/// World-coordinate bounds used by the terrain importer and read-only deep inspection.
pub fn terrain_import_chunk_in_bounds(x: i64, z: i64) -> bool {
    (-1_875_000..1_875_000).contains(&x) && (-1_875_000..1_875_000).contains(&z)
}

/// Region filename bounds shared by terrain import and read-only deep inspection.
pub fn terrain_import_region_in_bounds(x: i32, z: i32) -> bool {
    x.unsigned_abs() <= 58_594 && z.unsigned_abs() <= 58_594
}

/// Parse a canonical terrain sidecar name in the playable chunk range.
pub fn terrain_sidecar_position(name: &str) -> Option<morecore_types::ChunkPos> {
    let (x, z) = name.strip_prefix("c.")?.strip_suffix(".mcc")?.split_once('.')?;
    let pos = morecore_types::ChunkPos::new(x.parse().ok()?, z.parse().ok()?);
    (format!("c.{}.{}.mcc", pos.x, pos.z) == name
        && terrain_import_chunk_in_bounds(i64::from(pos.x), i64::from(pos.z)))
    .then_some(pos)
}

// Path checks earlier in preflight do not constrain a later open. Refuse a
// last-component replacement without following links or waiting on a FIFO.
pub(super) fn open_ordinary_source_read_handle(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let input = options.open(path)?;
    let metadata = input.metadata()?;
    if !metadata.is_file() || import_path_is_reparse_point(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source entry is not an ordinary file",
        ));
    }
    Ok(input)
}

fn copy_import_file(from: &Path, to: &Path, revision: &ImportRegionRevision) -> io::Result<()> {
    copy_import_file_with_fence(from, to, revision, File::sync_all)
}

fn copy_import_file_with_fence(
    from: &Path,
    to: &Path,
    revision: &ImportRegionRevision,
    fence: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<()> {
    revision.verify_path(from)?;
    let mut input = open_ordinary_source_read_handle(from)?;
    revision.verify_handle(&input)?;
    let mut output = OpenOptions::new().create_new(true).write(true).open(to)?;
    let copied = io::copy(&mut (&mut input).take(revision.len + 1), &mut output)?;
    if copied != revision.len {
        return Err(io::Error::other("source terrain file changed during import"));
    }
    // Validate that the staged name still refers to the same flushed file
    // before accepting the copy, as well as revalidating the stopped source.
    let staged = ImportRegionRevision::from_handle(&output)?;
    fence(&output)?;
    staged
        .verify_handle(&output)
        .and_then(|()| staged.verify_path(to))
        .map_err(|error| io::Error::other(format!("staged terrain changed during import: {error}")))?;
    revision.verify_handle(&input)?;
    revision.verify_path(from)
}

fn read_import_sidecar(from: &Path, revision: &ImportRegionRevision) -> io::Result<Vec<u8>> {
    revision.verify_path(from)?;
    let mut input = open_ordinary_source_read_handle(from)?;
    revision.verify_handle(&input)?;
    let mut encoded = Vec::new();
    (&mut input).take(revision.len + 1).read_to_end(&mut encoded)?;
    if encoded.len() as u64 != revision.len {
        return Err(io::Error::other("source terrain sidecar changed during import"));
    }
    revision.verify_handle(&input)?;
    revision.verify_path(from)?;
    Ok(encoded)
}

fn import_default_biome(dimension: Dimension, overworld: u16) -> u16 {
    match dimension {
        Dimension::Overworld => overworld,
        Dimension::Nether => morecore_data::biome_by_name("nether_wastes").expect("built-in biome"),
        Dimension::End => morecore_data::biome_by_name("the_end").expect("built-in biome"),
    }
}

fn decode_source_spawn_payload(
    compression: morecore_world::anvil::Compression,
    encoded: Vec<u8>,
    dimension: Dimension,
    spawn: BlockPos,
    default_biome: u16,
) -> Result<morecore_world::chunk_nbt::ChunkNbt, String> {
    decode_optional_source_spawn_payload(compression, encoded, dimension, spawn, default_biome)?
        .ok_or_else(|| "spawn is not in a fully generated chunk; pregen-only cannot generate a spawn".into())
}

fn decode_optional_source_spawn_payload(
    compression: morecore_world::anvil::Compression,
    encoded: Vec<u8>,
    dimension: Dimension,
    spawn: BlockPos,
    default_biome: u16,
) -> Result<Option<morecore_world::chunk_nbt::ChunkNbt>, String> {
    use super::world_disk::inflate_import;
    use morecore_world::chunk_nbt::ChunkNbt;

    let chunk = spawn.chunk();
    let at_spawn = |e: &dyn std::fmt::Display| {
        format!("spawn chunk {}, {} in {}: {e}", chunk.x, chunk.z, dimension.key())
    };
    let raw = inflate_import(compression, encoded).map_err(|e| at_spawn(&e))?;
    let Some(terrain) =
        canonical_import_record_in_dimension(&raw, chunk, false, dimension).map_err(|e| at_spawn(&e))?
    else {
        return Ok(None);
    };
    ChunkNbt::decode_in_dimension(
        &terrain,
        chunk,
        dimension.min_y(),
        dimension.height(),
        default_biome,
        dimension,
    )
    .map(Some)
    .map_err(|e| at_spawn(&e))
}

fn verify_source_spawn_payload(
    compression: morecore_world::anvil::Compression,
    encoded: Vec<u8>,
    dimension: Dimension,
    spawn: BlockPos,
    explicit: bool,
    default_biome: u16,
) -> Result<(), String> {
    let decoded = decode_source_spawn_payload(compression, encoded, dimension, spawn, default_biome)?;
    if explicit {
        check_requested_import_spawn(decoded.chunk(), spawn, dimension)?;
    }
    Ok(())
}

fn checked_import_spawn_metadata(
    mut metadata: WorldMetadata,
    spawn: BlockPos,
    dimension: Dimension,
) -> Result<WorldMetadata, String> {
    metadata.spawn = spawn;
    let describe = |reason: &dyn std::fmt::Display| {
        format!(
            "spawn {}, {}, {} in {}: {reason}",
            spawn.x,
            spawn.y,
            spawn.z,
            dimension.key()
        )
    };
    validate_metadata(metadata, dimension).map_err(|e| describe(&e))?;
    let span = playable_import_spawn_y(dimension);
    if !span.contains(&spawn.y) {
        return Err(describe(&format_args!(
            "spawn needs space for a floor, feet and head; allowed Y is {}..={}",
            span.start(),
            span.end()
        )));
    }
    Ok(metadata)
}

struct GroupImportMember<'a> {
    level: &'a LevelData,
    terrain: &'a mut Vec<ImportedSourceTerrain>,
}

fn import_selected(
    source: &Path,
    destination: &Path,
    pregen_only: bool,
    dimension: Dimension,
    requested_spawn: Option<BlockPos>,
    group_source: Option<GroupImportMember<'_>>,
) -> Result<String, String> {
    use morecore_types::ChunkPos;
    use morecore_world::{
        anvil::{ChunkPayload, Compression, RegionFile, RegionPos},
        chunk_nbt::ChunkNbt,
    };

    use super::world_disk::{deflate, inflate_import};

    let fmt = |e: &dyn std::fmt::Display| e.to_string();
    let (source, destination) = checked_import_paths(source, destination)?;
    let publish_standalone = group_source.is_none();
    let level_path = source.join(LEVEL_FILE);
    let source_level = ImportMemberLevel::open(&level_path, group_source.as_ref().map(|group| group.level))?;
    let original = source_level.data();
    let (flat, mut metadata, worldgen) = if pregen_only {
        let (worldgen, metadata) = pregen_source_level(original)?;
        (FlatSettings::default(), metadata, Some(worldgen))
    } else {
        let (flat, metadata) = vanilla_flat_profile(original)?;
        (flat, metadata, None)
    };
    let source_seed = original
        .generation_seed()
        .ok_or("missing canonical vanilla world seed")?;
    if let Some(spawn) = requested_spawn {
        metadata = checked_import_spawn_metadata(metadata, spawn, dimension)?;
    }
    let default_biome = import_default_biome(
        dimension,
        worldgen
            .and_then(fixed_pregen_overworld_biome)
            .unwrap_or(flat.biome),
    );
    let source_terrain = dimension_terrain_root(&source, dimension);
    require_dir(&source_terrain).map_err(|e| fmt(&e))?;
    let source_border = ImportBorder::capture(&source_terrain)
        .map_err(|e| format!("{}: {e}", source_terrain.join("data/world_border.dat").display()))?;
    let source_region_dir = source_terrain.join("region");
    let source_directory = ImportRegionDirectory::capture(&source_region_dir).map_err(|e| fmt(&e))?;
    let mut regions = Vec::new();
    let mut sidecars = std::collections::BTreeMap::new();
    let mut bytes = 0u64;
    for entry in fs::read_dir(&source_region_dir).map_err(|e| fmt(&e))? {
        let entry = entry.map_err(|e| fmt(&e))?;
        let file_name = entry.file_name();
        let file = file_name.to_str().ok_or("non-UTF-8 terrain filename")?;
        let path = entry.path();
        require_file(&path).map_err(|e| fmt(&e))?;
        let revision = ImportRegionRevision::capture(&path).map_err(|e| fmt(&e))?;
        bytes = bytes
            .checked_add(revision.len)
            .filter(|n| *n <= (8u64 << 30))
            .ok_or("terrain import exceeds 8 GiB")?;
        if let Some(pos) = pregen_only.then(|| terrain_sidecar_position(file)).flatten() {
            if revision.len == 0 || revision.len > super::world_disk::MAX_COMPRESSED as u64 {
                return Err(format!("invalid size of external terrain sidecar {file}"));
            }
            if sidecars.len() >= 4096 {
                return Err("terrain import exceeds 4,096 external sidecars".into());
            }
            if sidecars.insert(pos, (path, revision)).is_some() {
                return Err(format!("duplicate external terrain sidecar {file}"));
            }
            continue;
        }
        let parts: Vec<_> = file.split('.').collect();
        let ["r", x, z, "mca"] = parts.as_slice() else {
            return Err(format!("unsupported terrain entry {file}"));
        };
        let pos = RegionPos {
            x: x.parse().map_err(|_| format!("invalid region name: {file}"))?,
            z: z.parse().map_err(|_| format!("invalid region name: {file}"))?,
        };
        if !terrain_import_region_in_bounds(pos.x, pos.z) || pos.file_name() != file {
            return Err(format!("invalid or out-of-range region: {file}"));
        }
        regions.push((pos, path, revision));
        if regions.len() > 4096 {
            return Err("terrain import exceeds 4,096 regions".into());
        }
    }
    if regions.is_empty() {
        return Err("source contains no pregenerated terrain regions".into());
    }
    regions.sort_by_key(|(pos, _, _)| (pos.z, pos.x));
    if pregen_only && group_source.is_none() {
        // Avoid copying gigabytes when the spawn record is missing or unusable.
        // Verify actual copied data below.
        let chunk = metadata.spawn.chunk();
        let wanted = RegionPos::from_chunk(chunk);
        let missing = || {
            format!(
                "spawn is not in a fully generated chunk; chunk {}, {} in {} has no record in {}",
                chunk.x,
                chunk.z,
                dimension.key(),
                wanted.file_name()
            )
        };
        let (_, path, revision) = regions
            .iter()
            .find(|(pos, _, _)| *pos == wanted)
            .ok_or_else(missing)?;
        revision.verify_path(path).map_err(|e| fmt(&e))?;
        let region_error = |error: io::Error| format!("{}: {error}", path.display());
        let handle = open_ordinary_source_read_handle(path).map_err(region_error)?;
        revision.verify_handle(&handle).map_err(region_error)?;
        let mut region = RegionFile::from_read_handle(handle, wanted).map_err(region_error)?;
        let record = region
            .read_chunk(chunk)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .ok_or_else(missing)?;
        let at_spawn = |e: &dyn std::fmt::Display| format!("spawn chunk {}, {}: {e}", chunk.x, chunk.z);
        let encoded = match record.payload {
            ChunkPayload::Inline(encoded) => encoded,
            ChunkPayload::External { file_name } => {
                let (from, revision) = sidecars.get(&chunk).ok_or_else(|| {
                    format!(
                        "spawn chunk {}, {}: missing referenced external terrain sidecar {file_name}",
                        chunk.x, chunk.z
                    )
                })?;
                read_import_sidecar(from, revision).map_err(|e| at_spawn(&e))?
            }
        };
        verify_source_spawn_payload(
            record.compression,
            encoded,
            dimension,
            metadata.spawn,
            requested_spawn.is_some(),
            default_biome,
        )?;
        revision.verify_path(path).map_err(|e| fmt(&e))?;
    }
    if !create_root(&destination).map_err(|e| fmt(&e))? {
        return Err("destination already exists; choose an unused directory".into());
    }
    // Config is published last, after inspecting copied bytes. Keep destination quarantined on
    // error; never clean up a path somebody else could concurrently have modified.
    let result = (|| {
        let name = original
            .level_name()
            .filter(|n| !n.trim().is_empty() && n.len() <= 256)
            .unwrap_or("Imported flat terrain");
        let mut managed_flat = None;
        let mut pregen_session = None;
        let root = if pregen_only {
            let root = destination.join(managed_directory(dimension));
            if !create_root(&root).map_err(|e| fmt(&e))? {
                return Err("import world root already exists".into());
            }
            pregen_session = Some(WorldSession::acquire(&root).map_err(|e| fmt(&e))?);
            root
        } else {
            let mut managed =
                PersistentLevel::open(&destination, &flat, name, metadata.game_mode).map_err(|e| fmt(&e))?;
            managed.save(metadata).map_err(|e| fmt(&e))?;
            managed
                .level
                .copy_imported_overworld_spawn(original, metadata.spawn)
                .map_err(|e| fmt(&e))?;
            managed
                .level
                .set_imported_generation_seed(source_seed)
                .map_err(|e| fmt(&e))?;
            managed
                .level
                .copy_imported_clocks(original)
                .map_err(|e| fmt(&e))?;
            managed.level.copy_native_environment_from(original);
            managed
                .level
                .write_atomic(&managed.world_root().join(LEVEL_FILE))
                .map_err(|e| fmt(&e))?;
            let root = managed.world_root().to_owned();
            managed_flat = Some(managed);
            root
        };
        let region_dir = dimension_terrain_root(&root, dimension).join("region");
        fs::create_dir_all(&region_dir).map_err(|e| fmt(&e))?;
        if let Some(border) = &source_border {
            border
                .write_to(
                    region_dir
                        .parent()
                        .expect("region directory has a dimension root"),
                )
                .map_err(|e| fmt(&e))?;
        }
        let mut chunks = 0usize;
        let mut protochunks = 0usize;
        let mut normalized = 0usize;
        let mut have_spawn_chunk = false;
        let mut used_sidecars = std::collections::BTreeSet::new();
        for (region_pos, from, revision) in &regions {
            let region_pos = *region_pos;
            let path = region_dir.join(region_pos.file_name());
            let region_error = |e: io::Error| format!("{}: {e}", from.display());
            copy_import_file(from, &path, revision).map_err(region_error)?;
            if revision.len == 0 {
                // A canonical empty placeholder contains no slots to verify, normalize
                // or filter. Preserve it byte-for-byte; only a later edit initializes it.
                continue;
            }
            let mut region = RegionFile::open_or_create(&path, region_pos)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let mut proto_slots = Vec::new();
            let mut first = 0;
            while let Some(slot) = region
                .next_occupied_slot(first)
                .map_err(|e| format!("{}: {e}", path.display()))?
            {
                first = slot + 1;
                let x = (slot % 32) as i32;
                let z = (slot / 32) as i32;
                let pos = ChunkPos::new(region_pos.x * 32 + x, region_pos.z * 32 + z);
                let record = region
                    .read_chunk(pos)
                    .map_err(|e| format!("{}: {e}", path.display()))?
                    .ok_or("occupied Anvil slot no longer has a record")?;
                if !terrain_import_chunk_in_bounds(i64::from(pos.x), i64::from(pos.z)) {
                    return Err(format!("chunk {}, {} is outside the world border", pos.x, pos.z));
                }
                let at_chunk = |e: &dyn std::fmt::Display| format!("chunk {}, {}: {e}", pos.x, pos.z);
                let (encoded, external) = match record.payload {
                    ChunkPayload::Inline(encoded) => (encoded, false),
                    ChunkPayload::External { file_name } if pregen_only => {
                        let (from, revision) = sidecars.get(&pos).ok_or_else(|| {
                            format!("missing referenced external terrain sidecar {file_name}")
                        })?;
                        let copied = region_dir.join(file_name);
                        copy_import_file(from, &copied, revision).map_err(|e| at_chunk(&e))?;
                        used_sidecars.insert(pos);
                        let mut data = Vec::new();
                        File::open(copied)
                            .map_err(|e| at_chunk(&e))?
                            .take(revision.len + 1)
                            .read_to_end(&mut data)
                            .map_err(|e| at_chunk(&e))?;
                        if data.len() as u64 != revision.len {
                            return Err(format!(
                                "copied external terrain size differs at {}, {}",
                                pos.x, pos.z
                            ));
                        }
                        (data, true)
                    }
                    ChunkPayload::External { file_name } => {
                        return Err(format!(
                            "external terrain sidecar {file_name} requires pregen-only import"
                        ));
                    }
                };
                let raw = inflate_import(record.compression, encoded).map_err(|e| at_chunk(&e))?;
                let Some(terrain) = canonical_import_record_in_dimension(&raw, pos, !pregen_only, dimension)
                    .map_err(|e| at_chunk(&e))?
                else {
                    if external {
                        return Err(format!(
                            "external terrain chunk {}, {} is not fully generated",
                            pos.x, pos.z
                        ));
                    }
                    proto_slots.push(slot as u64);
                    continue;
                };
                let verified = ChunkNbt::decode_in_dimension(
                    &terrain,
                    pos,
                    dimension.min_y(),
                    dimension.height(),
                    default_biome,
                    dimension,
                )
                .map_err(|e| at_chunk(&e))?;
                if metadata.spawn.chunk() == pos {
                    if requested_spawn.is_some() {
                        check_requested_import_spawn(verified.chunk(), metadata.spawn, dimension)?;
                    }
                    have_spawn_chunk = true;
                }
                if let Cow::Owned(terrain) = terrain {
                    if external {
                        return Err("external terrain normalization is unsupported".into());
                    }
                    let encoded = deflate(pos, &terrain).map_err(|e| at_chunk(&e))?;
                    region
                        .write_chunk(pos, Compression::Zlib, record.timestamp, &encoded)
                        .map_err(|e| at_chunk(&e))?;
                    normalized += 1;
                }
                chunks += 1;
            }
            drop(region);
            if !proto_slots.is_empty() {
                erase_proto_slots(&path, &proto_slots).map_err(|e| format!("{}: {e}", path.display()))?;
                // Reopen to assert the filtered header is still valid for subsequent startup.
                RegionFile::open(&path, region_pos).map_err(|e| format!("{}: {e}", path.display()))?;
                protochunks += proto_slots.len();
            }
        }
        if used_sidecars.len() != sidecars.len() {
            return Err("source contains an unreferenced external terrain sidecar".into());
        }
        if chunks == 0 {
            return Err("source had no fully generated terrain chunks".into());
        }
        let config = if let Some(worldgen) = worldgen {
            if !have_spawn_chunk {
                return Err(
                    "spawn is not in a fully generated chunk; pregen-only cannot generate a spawn".into(),
                );
            }
            publish_pregen_identity(&root, original, worldgen, metadata, dimension).map_err(|e| fmt(&e))?;
            format!(
                "[world]\ndimension = \"{}\"\npersistent = true\ngenerator = \"pregen-only\"\n",
                dimension.key()
            )
        } else {
            let layers = flat
                .layers
                .iter()
                .map(|l| format!("{}*minecraft:{}", l.height, l.block.block().name))
                .collect::<Vec<_>>()
                .join(",");
            let biome = BIOMES[usize::from(flat.biome)];
            format!(
                "[world]\ndimension = \"overworld\"\npersistent = true\nflat-base-y = {}\nflat-layers = \"{}\"\nflat-biome = \"minecraft:{}\"\n",
                flat.base_y, layers, biome,
            )
        };
        drop(managed_flat);
        drop(pregen_session);
        finish_imported_terrain(&root, dimension, sync_import_directory).map_err(|e| fmt(&e))?;
        if let Some(group) = group_source {
            // No runnable configuration is published until the group verifies every member.
            group.terrain.push(ImportedSourceTerrain {
                dir: source_region_dir,
                directory: source_directory,
                border: source_border,
                regions: regions
                    .into_iter()
                    .map(|(_, path, revision)| (path, revision))
                    .chain(sidecars.into_values())
                    .collect(),
            });
            sync_dir(&destination);
            return Ok(format!(
                "{}: {chunks} finished chunks, {protochunks} known incomplete protochunks omitted.\n",
                dimension.key()
            ));
        }
        // Grouped members defer source confirmation to group publication.
        publish_import_config_after_source_check(
            &destination.join("morecore.toml"),
            config.as_bytes(),
            fence_import_destination,
            || {
                verify_import_region_set(
                    &source_region_dir,
                    &source_directory,
                    regions
                        .iter()
                        .map(|(_, path, revision)| (path.as_path(), revision))
                        .chain(
                            sidecars
                                .values()
                                .map(|(path, revision)| (path.as_path(), revision)),
                        ),
                )?;
                ImportBorder::verify(&source_terrain, source_border.as_ref())?;
                source_level
                    .verify_standalone(&level_path)
                    .map_err(io::Error::other)?;
                check_terrain_import_layout(&source)?;
                Ok(())
            },
        )
        .map_err(|e| fmt(&e))?;
        Ok(format!(
            "Imported {chunks} {} terrain chunks into {}; omitted {protochunks} known incomplete protochunks; normalized {normalized} legacy flat records from the official upgrader. Start MoreCore from that directory after manually accepting the EULA. Players, entities/POI and other dimensions were not imported.\n",
            if dimension == Dimension::Overworld {
                "Overworld"
            } else {
                dimension.key()
            },
            destination.display()
        ))
    })();
    let report = result.map_err(|e| {
        format!(
            "{e}; incomplete copy left at {} (not enabled)",
            destination.display()
        )
    })?;
    if publish_standalone {
        confirm_visible_import_config(&destination, sync_import_directory)?;
    }
    Ok(report)
}

fn seen_import_spawn_column(chunk: morecore_types::ChunkPos, min_y: i32, height: u32, p: BlockPos) -> bool {
    let relative_y = i64::from(p.y) - i64::from(min_y);
    chunk == p.chunk() && relative_y >= 1 && relative_y + 1 < i64::from(height)
}

fn check_requested_import_spawn(
    chunk: &morecore_world::Chunk,
    spawn: BlockPos,
    dimension: Dimension,
) -> Result<(), String> {
    validate_import_spawn(chunk, spawn).map_err(|detail| {
        format!(
            "spawn {}, {}, {} in {} needs a dry safe solid floor and clear feet/head: {detail}",
            spawn.x,
            spawn.y,
            spawn.z,
            dimension.key()
        )
    })
}

#[cfg(test)]
fn safe_import_spawn(chunk: &morecore_world::Chunk, p: BlockPos) -> bool {
    validate_import_spawn(chunk, p).is_ok()
}

fn validate_import_spawn(chunk: &morecore_world::Chunk, p: BlockPos) -> Result<(), String> {
    // Chunk::block returns synthetic air outside its vertical range and wraps
    // local x/z. A checked import landing needs all three real cells.
    if !seen_import_spawn_column(chunk.pos(), chunk.min_y(), chunk.height(), p) {
        return Err("floor, feet and head must all be inside the loaded chunk".into());
    }
    let state = |y| chunk.block(p.x, y, p.z).block().name;
    validate_spawn_blocks(state(p.y), state(p.y + 1), state(p.y - 1))
}

fn validate_spawn_blocks(feet: &str, head: &str, floor: &str) -> Result<(), String> {
    let air = |name| matches!(name, "air" | "cave_air" | "void_air");
    if !air(feet) {
        return Err(format!("feet are blocked by minecraft:{feet}"));
    }
    if !air(head) {
        return Err(format!("head is blocked by minecraft:{head}"));
    }
    if !stable_spawn_floor(floor) {
        return Err(format!("floor minecraft:{floor} is not a supported safe surface"));
    }
    Ok(())
}

fn stable_spawn_floor(name: &str) -> bool {
    matches!(
        name,
        "bedrock"
            | "netherrack"
            | "end_stone"
            | "obsidian"
            | "crying_obsidian"
            | "stone"
            | "granite"
            | "diorite"
            | "andesite"
            | "deepslate"
            | "tuff"
            | "calcite"
            | "sandstone"
            | "red_sandstone"
            | "cobblestone"
            | "blackstone"
            | "basalt"
            | "smooth_basalt"
            | "nether_bricks"
            | "end_stone_bricks"
            | "dirt"
            | "grass_block"
            | "coarse_dirt"
            | "rooted_dirt"
            | "podzol"
            | "mycelium"
            | "moss_block"
            | "pale_moss_block"
            | "terracotta"
            | "white_terracotta"
            | "orange_terracotta"
            | "yellow_terracotta"
            | "brown_terracotta"
            | "red_terracotta"
            | "light_gray_terracotta"
            | "crimson_nylium"
            | "warped_nylium"
            | "soul_soil"
            | "snow_block"
    )
}

/// Validate an exact 1.21.11 record in the expected slot before permitting omission or repair.
/// Only the flat importer accepts the narrow, fully materialized official DFU shape.
#[cfg(test)]
fn canonical_import_record(
    raw: &[u8],
    pos: morecore_types::ChunkPos,
    flat_import: bool,
) -> Result<Option<Cow<'_, [u8]>>, String> {
    canonical_import_record_in_dimension(raw, pos, flat_import, Dimension::Overworld)
}

fn canonical_import_record_in_dimension(
    raw: &[u8],
    pos: morecore_types::ChunkPos,
    flat_import: bool,
    dimension: Dimension,
) -> Result<Option<Cow<'_, [u8]>>, String> {
    use morecore_nbt::{ReadLimits, read_named_with_duplicates, write_named};

    let mut slice = raw;
    let (name, mut root, duplicate_keys) = read_named_with_duplicates(
        &mut slice,
        ReadLimits {
            max_depth: 64,
            max_bytes: 32 * 1024 * 1024,
        },
    )
    .map_err(|e| e.to_string())?;
    if !slice.is_empty() {
        return Err("trailing bytes in terrain NBT".into());
    }
    if duplicate_keys {
        return Err("duplicate keys in terrain NBT".into());
    }
    for (field, expected) in [
        ("DataVersion", DATA_VERSION_1_21_11),
        ("xPos", pos.x),
        ("zPos", pos.z),
    ] {
        if root.get(field) != Some(&Tag::Int(expected)) {
            return Err(format!("invalid terrain record {field}"));
        }
    }
    let bottom = dimension.min_y() / 16;
    let sections = (dimension.height() / 16) as i32;
    let valid_base = root.get("yPos") == Some(&Tag::Int(bottom));
    use morecore_world::worldgen_status::GenerationStage;
    let status_name = root.get_str("Status");
    match status_name.and_then(GenerationStage::from_stored_name) {
        Some(GenerationStage::Full) if root.get("below_zero_retrogen").is_some() => Err(
            "finished terrain contains below_zero_retrogen; complete generation in Java before import".into(),
        ),
        Some(GenerationStage::Full) if valid_base => Ok(Some(Cow::Borrowed(raw))),
        Some(GenerationStage::Full)
            if status_name == Some("minecraft:full")
                && flat_import
                && dimension == Dimension::Overworld
                && root.get("yPos").is_none() =>
        {
            normalize_legacy_flat_record(&mut root, bottom, sections)?;
            let mut bytes = Vec::new();
            write_named(&mut bytes, &name, &root).map_err(|e| e.to_string())?;
            Ok(Some(Cow::Owned(bytes)))
        }
        Some(GenerationStage::Full) => Err("invalid terrain record yPos".into()),
        Some(_) if valid_base => Ok(None),
        _ if status_name.is_some() && !valid_base => Err("invalid terrain record yPos".into()),
        _ => Err("unknown terrain chunk status".into()),
    }
}

/// The official 1.21.11 force-upgrade of 1.16.5 flat may not write a top-level yPos. It records
/// the exact new bounds in blending_data and writes every section explicitly, but the newly
/// synthesized section coordinates use NBT Int instead of Byte. Convert the types without
/// shifting positions or changing blocks. Never infer bounds for partial/ambiguous data.
fn normalize_legacy_flat_record(root: &mut Compound, bottom: i32, section_count: i32) -> Result<(), String> {
    let top = bottom + section_count;
    let expected_bounds = root.get_compound("blending_data").is_some_and(|bounds| {
        bounds.get("min_section") == Some(&Tag::Int(bottom))
            && bounds.get("max_section") == Some(&Tag::Int(top))
    });
    let bad_shape = || "missing yPos without complete official-upgrade section bounds".to_owned();
    if !expected_bounds || root.get("below_zero_retrogen").is_some() {
        return Err(bad_shape());
    }
    let Some(Tag::List(List::Compound(entries))) = root.get_mut("sections") else {
        return Err(bad_shape());
    };
    if entries.len() != section_count as usize {
        return Err(bad_shape());
    }
    let mut seen = [false; 256];
    for entry in entries {
        if entry.get_compound("block_states").is_none() || entry.get_compound("biomes").is_none() {
            return Err(bad_shape());
        }
        let y = match entry.get("Y") {
            Some(Tag::Byte(y)) => *y,
            Some(Tag::Int(y)) => i8::try_from(*y).map_err(|_| bad_shape())?,
            _ => return Err(bad_shape()),
        };
        let section = i32::from(y);
        if !(bottom..top).contains(&section)
            || std::mem::replace(&mut seen[(section - bottom) as usize], true)
        {
            return Err(bad_shape());
        }
        entry.insert("Y", y);
    }
    root.insert("yPos", bottom);
    Ok(())
}

/// Clear only the selected location and timestamp entries in the *destination* archive. The
/// abandoned sectors are free to the Anvil allocator, and valid records keep their original bytes.
fn erase_proto_slots(path: &Path, slots: &[u64]) -> io::Result<()> {
    use std::io::{Seek, SeekFrom};
    const TABLE_BYTES: u64 = 4096;
    if slots.is_empty() {
        return Ok(());
    }
    // Validate the entire selection before any write. A slot outside this range would
    // target the timestamp table or the chunk records instead of the selected header.
    if slots.windows(2).any(|pair| pair[0] >= pair[1])
        || slots.last().is_some_and(|&last| last >= TABLE_BYTES / 4)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid protochunk slot selection",
        ));
    }
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() || import_path_is_reparse_point(&metadata) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "copied Anvil archive is not an ordinary file",
        ));
    }
    let mut file = OpenOptions::new().write(true).open(path)?;
    if file.metadata()?.len() < TABLE_BYTES * 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "copied Anvil archive has a truncated header",
        ));
    }
    for &slot in slots {
        for table in [0, TABLE_BYTES] {
            file.seek(SeekFrom::Start(table + 4 * slot))?;
            file.write_all(&[0; 4])?;
        }
    }
    file.sync_all()
}

fn check_flat_source_kind(level: &LevelData) -> Result<(), String> {
    if level.data_version() != Some(DATA_VERSION_1_21_11) || level.data().get(META_TAG).is_some() {
        return Err("only a vanilla Java 1.21.11 source is supported".into());
    }
    if !only_vanilla_datapacks(level) {
        return Err("enabled non-vanilla datapacks are not supported by flat import".into());
    }
    if !only_vanilla_feature_flags(level) {
        return Err("non-default Minecraft feature flags are not supported by flat import".into());
    }
    Ok(())
}

/// Check the exact standalone flat import metadata prerequisites without touching terrain.
pub fn check_flat_source_level(level: &LevelData) -> Result<(), String> {
    vanilla_flat_profile(level).map(|_| ())
}

fn check_flat_worldgen_settings(worldgen: &Compound, settings: &Compound) -> Result<(), String> {
    if !matches!(worldgen.get("seed"), Some(Tag::Long(_))) {
        return Err("missing canonical vanilla world seed".into());
    }
    let generate_features = match worldgen.get("generate_features") {
        None | Some(Tag::Byte(1)) => true,
        Some(Tag::Byte(0)) => false,
        _ => return Err("invalid vanilla WorldGenSettings.generate_features boolean".into()),
    };
    let disabled = |key| matches!(settings.get(key), None | Some(Tag::Byte(0)));
    let no_structures = !generate_features
        || matches!(settings.get("structure_overrides"), Some(Tag::List(names)) if names.is_empty());
    if !disabled("features") || !disabled("lakes") || !no_structures {
        return Err(
            "flat import requires no features/lakes and disabled structures (globally or an explicit empty structure_overrides list)"
                .into(),
        );
    }
    Ok(())
}

fn vanilla_flat_profile(level: &LevelData) -> Result<(FlatSettings, WorldMetadata), String> {
    use morecore_world::FlatLayer;

    check_flat_source_kind(level)?;
    let worldgen = level
        .data()
        .get_compound("WorldGenSettings")
        .ok_or("missing vanilla WorldGenSettings")?;
    let settings = worldgen
        .get_compound("dimensions")
        .and_then(|s| s.get_compound(Dimension::Overworld.key()))
        .filter(|s| s.get_str("type") == Some(Dimension::Overworld.key()))
        .and_then(|s| s.get_compound("generator"))
        .filter(|s| s.get_str("type") == Some("minecraft:flat"))
        .and_then(|s| s.get_compound("settings"))
        .ok_or("only a vanilla flat Overworld is supported")?;
    check_flat_worldgen_settings(worldgen, settings)?;
    let biome_name = settings
        .get_str("biome")
        .ok_or("flat generator must name a vanilla biome")?;
    let biome = morecore_data::biome_by_name(biome_name).ok_or("unknown flat biome")?;
    let Some(Tag::List(List::Compound(layers))) = settings.get("layers") else {
        return Err("invalid vanilla flat layers".into());
    };
    let mut base_y = Dimension::Overworld.min_y();
    let mut terrain = Vec::new();
    for layer in layers {
        let name = layer.get_str("block").ok_or("missing flat layer block")?;
        let block = BlockState::parse(name).ok_or("unknown flat layer block")?;
        let height = match layer.get("height") {
            Some(Tag::Int(h)) if (1..=Dimension::Overworld.height() as i32).contains(h) => *h as u32,
            _ => return Err("invalid flat layer height".into()),
        };
        if block == BlockState::AIR && terrain.is_empty() {
            base_y = base_y
                .checked_add(height as i32)
                .ok_or("flat base height overflow")?;
        } else {
            terrain.push(FlatLayer { block, height });
        }
    }
    let flat = FlatSettings {
        layers: terrain,
        biome,
        base_y,
    };
    flat_profile(&flat, Dimension::Overworld).map_err(|e| e.to_string())?;
    let metadata = extract(level, Dimension::Overworld).map_err(|e| e.to_string())?;
    Ok((flat, metadata))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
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
    fn managed_forced_chunks_roundtrip_signed_bounds_and_noop() {
        let fixture = Fixture::new();
        let mut world = fixture.open().unwrap();
        let path = world.world_root().join(LEVEL_FILE);
        assert!(world.forced_chunks().unwrap().is_empty());
        let signed = ChunkPos::new(-2, -17);
        let edge = ChunkPos::new(-1_875_000, 1_874_999);
        world.save_forced_chunks(&[signed, signed, edge]).unwrap();
        let bytes = fs::read(&path).unwrap();
        world
            .save_forced_chunks_with_fence(&[edge, signed], |_| panic!("no-op must not sync"))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        for bad in [
            vec![ChunkPos::new(1_875_000, 0)],
            vec![signed; MAX_FORCED_CHUNKS + 1],
        ] {
            assert!(matches!(
                world.save_forced_chunks(&bad),
                Err(PersistentLevelError::ForcedChunks(_))
            ));
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        let mut metadata = world.metadata();
        metadata.age += 1;
        world.save(metadata).unwrap();
        drop(world);
        let mut reopened = fixture.open().unwrap();
        assert_eq!(reopened.metadata(), metadata);
        assert_eq!(reopened.forced_chunks().unwrap(), vec![edge, signed]);
        reopened.save_forced_chunks(&[]).unwrap();
        drop(reopened);
        let reopened = fixture.open().unwrap();
        assert_eq!(reopened.metadata(), metadata);
        assert!(reopened.forced_chunks().unwrap().is_empty());
        assert!(!reopened.world_root().join("region").exists());
    }

    #[test]
    fn managed_forced_chunks_retry_failed_fence_and_refuse_corrupt_reopen() {
        let fixture = Fixture::new();
        let mut world = fixture.open().unwrap();
        let pos = ChunkPos::new(-1, 16);
        let failed = world.save_forced_chunks_with_fence(&[pos], |_| Err(io::Error::other("sync failed")));
        assert!(matches!(failed, Err(PersistentLevelError::Io(_))));
        assert!(matches!(
            world.forced_chunks(),
            Err(PersistentLevelError::ForcedChunks(_))
        ));
        let path = world.world_root().join(LEVEL_FILE);
        let bytes = fs::read(&path).unwrap();
        world.save_forced_chunks(&[pos]).unwrap();
        assert_eq!(world.forced_chunks().unwrap(), vec![pos]);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        drop(world);
        assert_eq!(fixture.open().unwrap().forced_chunks().unwrap(), vec![pos]);
        let valid = LevelData::read(&path).unwrap();
        for bad in [
            Tag::IntArray(vec![-1, 16, -1, 16]),
            Tag::IntArray(vec![1, 0, -1, 0]),
            Tag::IntArray(vec![0]),
            Tag::IntArray(vec![1_875_000, 0]),
            Tag::IntArray(vec![0; MAX_FORCED_CHUNKS * 2 + 2]),
            Tag::String("not a position set".into()),
        ] {
            let mut invalid = valid.clone();
            invalid.set_forced_chunk_metadata(FORCED_CHUNKS_TAG, Some(bad));
            invalid.write_atomic(&path).unwrap();
            let bytes = fs::read(&path).unwrap();
            assert!(matches!(
                fixture.open(),
                Err(PersistentLevelError::ForcedChunks(_))
            ));
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
    }

    #[test]
    fn nether_biome_delta_requires_coverage_and_counts_exact_quarts() {
        let dimension = Dimension::Nether;
        let pos = morecore_types::ChunkPos::new(-1, -2);
        let id = |name| morecore_data::biome_by_name(name).unwrap();
        let scratch = morecore_world::chunk::Chunk::new_in_dimension(
            pos,
            dimension.min_y(),
            dimension.height(),
            id("nether_wastes"),
            dimension,
        );
        let mut saved = scratch.clone();
        let complete = [true; 8];
        assert!(
            nether_biome_delta(complete, &saved, &scratch)
                .unwrap()
                .starts_with("Nether biomes: 0/512")
        );
        saved.set_biome(12, 124, 4, id("crimson_forest"));
        saved.set_biome(0, 128, 0, id("crimson_forest"));
        assert!(nether_biome_delta(complete, &saved, &scratch).unwrap().starts_with(
            "Nether biomes: 1/512 differing quart cells. First at quart -1 31 -7: saved minecraft:crimson_forest, scratch minecraft:nether_wastes."
        ));
        let mut missing = complete;
        missing[7] = false;
        assert_eq!(
            nether_biome_delta(missing, &saved, &scratch).unwrap(),
            "Nether biomes unavailable: missing explicit palettes in sections [7].\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn managed_flat_startup_requires_both_directory_fences_and_retries_without_rewriting() {
        for failed_parent in [false, true] {
            let f = Fixture::new();
            let root = f.0.join(managed_directory(Dimension::Overworld));
            let fail = if failed_parent { &f.0 } else { &root };
            let mut observed = Vec::new();
            let open = |fence: &mut dyn FnMut(&Path) -> io::Result<()>| {
                PersistentLevel::open_flat_with_directory_fence(
                    &f.0,
                    &FlatSettings::default(),
                    "Test world",
                    GameMode::Creative,
                    Dimension::Overworld,
                    fence,
                )
            };
            let result = open(&mut |path| {
                assert!(root.join(SESSION_FILE).is_file());
                assert!(root.join(OWNER_FILE).is_file());
                assert!(root.join(LEVEL_FILE).is_file());
                observed.push(path.to_owned());
                if path == fail {
                    Err(io::Error::other("injected startup fence failure"))
                } else {
                    sync_import_directory(path)
                }
            });
            assert!(matches!(
                result,
                Err(PersistentLevelError::WorldAdmissionUnconfirmed { path, source })
                    if path == *fail && source.to_string() == "injected startup fence failure"
            ));
            assert_eq!(observed.first(), Some(&root));
            assert_eq!(observed.len(), if failed_parent { 2 } else { 1 });
            assert!(!root.join(SESSION_FILE).exists());
            let owner = fs::read(root.join(OWNER_FILE)).unwrap();
            let level = fs::read(root.join(LEVEL_FILE)).unwrap();

            let mut retried = Vec::new();
            let world = open(&mut |path| {
                retried.push(path.to_owned());
                sync_import_directory(path)
            })
            .unwrap();
            assert_eq!(retried, [root.clone(), f.0.clone()]);
            assert_eq!(fs::read(root.join(OWNER_FILE)).unwrap(), owner);
            assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), level);
            assert!(root.join(SESSION_FILE).is_file());
            drop(world);
            assert!(!root.join(SESSION_FILE).exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn managed_profile_worker_inherits_the_terrain_root_instead_of_reopening() {
        use super::super::{
            player_io::PlayerIo,
            storage_io::{DiskReply, DiskWork, StorageIo},
        };

        let f = Fixture::new();
        let flat = FlatSettings::default();
        let level = PersistentLevel::open(&f.0, &flat, "Owned profiles", GameMode::Survival).unwrap();
        let root = level.world_root();
        let parked = f.0.join("parked-profile-world");
        let terrain = level.open_terrain_disk().unwrap();
        let profiles = terrain.share_admitted().unwrap();
        fs::rename(root, &parked).unwrap();
        fs::create_dir(root).unwrap();
        let error = PlayerIo::start_disk(profiles).err().unwrap();
        assert!(error.to_string().contains("opened world root was replaced"));
        assert!(!root.join("playerdata").exists());
        fs::remove_dir(root).unwrap();
        fs::rename(&parked, root).unwrap();

        let mut worker = StorageIo::start_disk(terrain.share_admitted().unwrap(), 1).unwrap();
        let ticket = worker
            .submit(DiskWork::LoadPlayer(123))
            .map_err(|error| error.why)
            .unwrap();
        let reply = worker.wait().unwrap();
        assert_eq!(reply.ticket, ticket);
        assert!(matches!(
            reply.result,
            Ok(DiskReply::PlayerLoaded {
                uuid: 123,
                player: None
            })
        ));
        assert!(worker.finish().unwrap().is_empty());
        assert!(!root.join("playerdata").exists());
    }

    #[cfg(unix)]
    #[test]
    fn managed_terrain_handoff_does_not_open_another_world_after_admission() {
        use super::super::storage_io::{DiskReply, DiskWork, StorageIo};

        let f = Fixture::new();
        let world = f.open().unwrap();
        let root = world.world_root();
        let retired = f.0.join("retired");
        let disk = world.open_terrain_disk().unwrap();
        fs::rename(root, &retired).unwrap();
        assert!(world.open_terrain_disk().is_err());
        assert!(!root.exists());
        fs::create_dir(root).unwrap();

        let error = StorageIo::start_disk(disk, 1)
            .err()
            .expect("worker must not admit a different root");
        assert!(error.to_string().contains("opened world root was replaced"));
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        fs::remove_dir(root).unwrap();
        fs::rename(retired, root).unwrap();

        let mut io = StorageIo::start_disk(world.open_terrain_disk().unwrap(), 1).unwrap();
        let ticket = io.submit(DiskWork::LoadLevel).map_err(|error| error.why).unwrap();
        let reply = io.wait().unwrap();
        assert_eq!(reply.ticket, ticket);
        let Ok(DiskReply::Level(Some(level))) = reply.result else {
            panic!("owned level not returned");
        };
        assert_eq!(level.level_name(), Some("Test world"));
        assert!(io.finish().unwrap().is_empty());
    }

    #[test]
    fn import_configuration_is_hidden_until_complete_and_never_clobbers_a_destination() {
        let f = Fixture::new();
        let final_path = f.0.join("morecore.toml");
        let body = b"[world]\ndimension = \"overworld\"\npersistent = true\ngenerator = \"pregen-only\"\n";
        let result = publish_import_file_with(
            &final_path,
            body,
            fence_import_destination,
            |stage, final_name| {
                assert_eq!(stage.parent(), final_name.parent());
                assert!(
                    matches!(final_name.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound)
                );
                assert_eq!(fs::read(stage)?, body);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    assert_eq!(stage.metadata()?.permissions().mode() & 0o777, 0o600);
                }
                Err(io::Error::other("injected final link failure"))
            },
        );
        assert!(matches!(result, Err(error) if error.to_string() == "injected final link failure"));
        assert!(!final_path.exists());
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);

        let foreign = b"existing configuration belongs to another operation";
        let result = publish_import_file_with(
            &final_path,
            body,
            fence_import_destination,
            |stage, final_name| {
                assert!(!final_name.exists());
                assert_eq!(fs::read(stage)?, body);
                create_owned_file(final_name, foreign)?;
                fs::hard_link(stage, final_name)
            },
        );
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::AlreadyExists));
        assert_eq!(fs::read(&final_path).unwrap(), foreign);
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
        fs::remove_file(&final_path).unwrap();

        publish_import_config(&final_path, body).unwrap();
        assert_eq!(fs::read(&final_path).unwrap(), body);
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    }

    #[test]
    fn copied_terrain_refuses_session_recreated_during_final_sync() {
        let f = Fixture::new();
        let root = f.0.join("managed");
        fs::create_dir_all(root.join("region")).unwrap();
        let lock = root.join(SESSION_FILE);

        let error = finish_imported_terrain(&root, Dimension::Overworld, |dir| {
            if dir == root {
                create_owned_file(&lock, b"new session")?;
            }
            sync_import_directory(dir)
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "unfinished import session lock");
        assert_eq!(fs::read(&lock).unwrap(), b"new session");
        fs::remove_file(lock).unwrap();
        finish_imported_terrain(&root, Dimension::Overworld, sync_import_directory).unwrap();
    }

    #[test]
    fn copied_terrain_must_release_session_and_sync_children_before_activation() {
        let f = Fixture::new();
        let root = f.0.join("managed");
        let terrain = dimension_terrain_root(&root, Dimension::Nether);
        let region = terrain.join("region");
        std::fs::create_dir_all(&region).unwrap();
        let mut synced = Vec::new();
        let lock = root.join(SESSION_FILE);
        create_owned_file(&lock, b"still importing").unwrap();
        assert!(matches!(
            finish_imported_terrain(&root, Dimension::Nether, |_| panic!("still locked")),
            Err(error) if error.to_string() == "unfinished import session lock"
        ));
        assert_eq!(fs::read(&lock).unwrap(), b"still importing");
        fs::remove_file(lock).unwrap();

        let error = finish_imported_terrain(&root, Dimension::Nether, |dir| {
            synced.push(dir.to_owned());
            if dir == terrain {
                Err(io::Error::other("injected nested directory sync failure"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "injected nested directory sync failure");
        assert_eq!(synced, [region.clone(), terrain.clone()]);

        synced.clear();
        finish_imported_terrain(&root, Dimension::Nether, |dir| {
            synced.push(dir.to_owned());
            sync_import_directory(dir)
        })
        .unwrap();
        assert_eq!(synced, [region, terrain, root]);
    }

    #[test]
    fn standalone_import_rechecks_custom_layout_after_destination_fence() {
        let source = Fixture::new();
        let destination = Fixture::new();
        let ready = destination.0.join("morecore.toml");
        let custom = source.0.join("dimensions");
        fs::create_dir(&custom).unwrap();
        assert!(check_terrain_import_layout(&source.0).unwrap());

        let result = publish_import_config_after_source_check(
            &ready,
            b"[world]\npersistent = true\n",
            |dir| {
                assert!(!ready.exists());
                fence_import_destination(dir)?;
                fs::write(custom.join("new-dimension-data"), b"keep original")
            },
            || check_terrain_import_layout(&source.0).map(|_| ()),
        );
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidData));
        assert!(!ready.exists());
        assert_eq!(fs::read_dir(&destination.0).unwrap().count(), 0);
        assert_eq!(
            fs::read(custom.join("new-dimension-data")).unwrap(),
            b"keep original"
        );
    }

    #[test]
    fn import_configuration_post_publication_failure_reports_visible_unconfirmed() {
        let f = Fixture::new();
        let final_path = f.0.join("morecore.toml");
        let body = b"[world]\npersistent = true\n";
        publish_import_config(&final_path, body).unwrap();
        let error = confirm_visible_import_config(&f.0, |directory| {
            assert_eq!(directory, f.0);
            assert_eq!(fs::read(&final_path)?, body);
            Err(io::Error::other("injected post-publication sync failure"))
        })
        .unwrap_err();
        assert!(error.contains("configuration is visible"));
        assert!(error.contains("durability was not confirmed"));
        assert!(error.contains("injected post-publication sync failure"));
        assert!(!error.contains("not enabled"));
        assert_eq!(fs::read(&final_path).unwrap(), body);
        assert!(matches!(
            publish_import_config(&final_path, b"wrong replacement"),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists
        ));
        confirm_visible_import_config(&f.0, sync_import_directory).unwrap();
        assert_eq!(fs::read(&final_path).unwrap(), body);
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    }

    #[test]
    fn import_configuration_sync_failure_keeps_final_name_hidden_and_cleans_stage() {
        let f = Fixture::new();
        let final_path = f.0.join("morecore.toml");
        let body = b"[world]\npersistent = true\n";
        let result = publish_import_file_with(
            &final_path,
            body,
            |dir| {
                assert_eq!(dir, f.0);
                assert!(!final_path.exists());
                let files = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
                assert_eq!(files.len(), 1);
                assert_eq!(fs::read(files[0].path())?, body);
                Err(io::Error::other("injected directory sync failure"))
            },
            |_, _| panic!("the final name must not be published after a sync failure"),
        );
        assert!(matches!(result, Err(error) if error.to_string() == "injected directory sync failure"));
        assert!(!final_path.exists());
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);

        publish_import_config(&final_path, body).unwrap();
        assert_eq!(fs::read(&final_path).unwrap(), body);
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn import_configuration_does_not_follow_or_replace_destination_symlink() {
        let f = Fixture::new();
        let final_path = f.0.join("morecore.toml");
        let unrelated = f.0.join("untouched.toml");
        fs::write(&unrelated, b"old configuration").unwrap();
        std::os::unix::fs::symlink(&unrelated, &final_path).unwrap();
        assert!(
            matches!(publish_import_config(&final_path, b"new"), Err(e) if e.kind() == io::ErrorKind::AlreadyExists)
        );
        assert!(final_path.symlink_metadata().unwrap().is_symlink());
        assert_eq!(fs::read(unrelated).unwrap(), b"old configuration");
        assert_eq!(fs::read_dir(&f.0).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[cfg(unix)]
    #[test]
    fn import_terrain_handle_refuses_links_and_nonblocking_fifo_before_read() {
        use std::os::unix::fs::symlink;
        use std::time::Duration;

        let source = Fixture::new();
        let file = source.0.join("r.0.0.mca");
        let link = source.0.join("symbolic-region");
        let fifo = source.0.join("source-sidecar-fifo");
        fs::write(&file, b"owned input").unwrap();
        symlink(&file, &link).unwrap();
        assert!(open_ordinary_source_read_handle(&link).is_err());
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .unwrap()
                .success()
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            tx.send(open_ordinary_source_read_handle(&fifo).map(|_| ()))
                .unwrap();
        });
        let result = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("opening a FIFO must not wait for a writer");
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
        worker.join().unwrap();

        let revision = ImportRegionRevision::capture(&file).unwrap();
        let output = source.0.join("copy");
        copy_import_file(&file, &output, &revision).unwrap();
        assert_eq!(read_import_sidecar(&file, &revision).unwrap(), b"owned input");
        assert_eq!(fs::read(output).unwrap(), b"owned input");
        assert_eq!(fs::read(file).unwrap(), b"owned input");
    }

    #[test]
    fn import_copy_rejects_source_changed_during_destination_fence() {
        let f = Fixture::new();
        let source = f.0.join("r.0.0.mca");
        let staged = f.0.join("staged.mca");
        fs::write(&source, b"old terrain").unwrap();
        let revision = ImportRegionRevision::capture(&source).unwrap();

        let result = copy_import_file_with_fence(&source, &staged, &revision, |output| {
            assert_eq!(fs::read(&staged)?, b"old terrain");
            output.sync_all()?;
            fs::write(&source, b"new incompatible terrain")
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&source).unwrap(), b"new incompatible terrain");
        assert_eq!(fs::read(&staged).unwrap(), b"old terrain");

        let fresh = ImportRegionRevision::capture(&source).unwrap();
        let retry = f.0.join("fresh.mca");
        copy_import_file(&source, &retry, &fresh).unwrap();
        assert_eq!(fs::read(retry).unwrap(), b"new incompatible terrain");
    }

    #[cfg(unix)]
    #[test]
    fn import_copy_rejects_staged_file_replaced_after_sync() {
        let f = Fixture::new();
        let source = f.0.join("r.0.0.mca");
        let staged = f.0.join("staged.mca");
        let replacement = f.0.join("replacement.mca");
        let bytes = b"owned terrain";
        fs::write(&source, bytes).unwrap();
        let revision = ImportRegionRevision::capture(&source).unwrap();

        let error = copy_import_file_with_fence(&source, &staged, &revision, |output| {
            output.sync_all()?;
            fs::write(&replacement, bytes)?;
            File::options()
                .write(true)
                .open(&replacement)?
                .set_modified(output.metadata()?.modified()?)?;
            fs::rename(&replacement, &staged)
        })
        .unwrap_err();
        assert!(error.to_string().contains("staged terrain changed"));
        assert_eq!(fs::read(&staged).unwrap(), bytes);
        revision.verify_path(&source).unwrap();
        let retry = f.0.join("retry.mca");
        copy_import_file(&source, &retry, &revision).unwrap();
        assert_eq!(fs::read(retry).unwrap(), bytes);
    }

    #[test]
    fn import_source_region_replacement_with_same_size_is_not_the_original() {
        let f = Fixture::new();
        let path = f.0.join("r.0.0.mca");
        let replacement = f.0.join("replacement.mca");
        fs::write(&path, b"old").unwrap();
        fs::write(&replacement, b"new").unwrap();
        let input = File::open(&path).unwrap();
        let captured = ImportRegionRevision::from_handle(&input).unwrap();
        captured.verify_path(&path).unwrap();
        assert_eq!(fs::metadata(&replacement).unwrap().len(), captured.len);

        fs::rename(&replacement, &path).unwrap();
        let replacement = File::options().write(true).open(&path).unwrap();
        replacement.set_modified(captured.modified).unwrap();
        drop(replacement);
        let updated = ImportRegionRevision::capture(&path).unwrap();
        assert_eq!(updated.len, captured.len);
        assert_eq!(updated.modified, captured.modified);
        assert!(captured.verify_path(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"new");
    }

    #[cfg(unix)]
    #[test]
    fn import_activation_rejects_replaced_or_linked_region_directory() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new();
        let region = fixture.0.join("region");
        let moved = fixture.0.join("moved");
        fs::create_dir(&region).unwrap();
        let snapshot = ImportRegionDirectory::capture(&region).unwrap();
        let verify = || verify_import_region_set(&region, &snapshot, []);
        verify().unwrap();
        fs::rename(&region, &moved).unwrap();
        symlink(&moved, &region).unwrap();
        assert!(
            verify()
                .unwrap_err()
                .to_string()
                .contains("not an ordinary directory")
        );
        fs::remove_file(&region).unwrap();
        fs::create_dir(&region).unwrap();
        assert!(verify().unwrap_err().to_string().contains("directory changed"));
        fs::remove_dir(&region).unwrap();
        fs::rename(&moved, &region).unwrap();
        verify().unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn import_region_directory_replacement_cannot_reuse_the_same_member() {
        let fixture = Fixture::new();
        let region = fixture.0.join("region");
        let moved = fixture.0.join("moved");
        let member = region.join("r.0.0.mca");
        let moved_member = moved.join("r.0.0.mca");
        fs::create_dir(&region).unwrap();
        fs::write(&member, b"unchanged region bytes").unwrap();
        let snapshot = ImportRegionDirectory::capture(&region).unwrap();
        let verify = || {
            // Moving the file may change its revision metadata. Re-capture
            // deliberately, so only the retained directory identity differs.
            let revision = ImportRegionRevision::capture(&member).unwrap();
            verify_import_region_set(&region, &snapshot, [(member.as_path(), &revision)])
        };
        verify().unwrap();
        fs::rename(&region, &moved).unwrap();
        fs::create_dir(&region).unwrap();
        fs::rename(&moved_member, &member).unwrap();
        assert!(verify().unwrap_err().to_string().contains("directory changed"));
        fs::rename(&member, &moved_member).unwrap();
        fs::remove_dir(&region).unwrap();
        fs::rename(&moved, &region).unwrap();
        verify().unwrap();
        assert_eq!(fs::read(&member).unwrap(), b"unchanged region bytes");
    }

    #[test]
    fn import_activation_rechecks_copied_region_revisions_and_new_members() {
        let fixture = Fixture::new();
        let first = fixture.0.join("r.0.0.mca");
        let later = fixture.0.join("r.1.0.mca");
        fs::write(&first, b"old bytes").unwrap();
        fs::write(&later, b"second region").unwrap();
        let a = ImportRegionRevision::capture(&first).unwrap();
        let b = ImportRegionRevision::capture(&later).unwrap();
        let directory = ImportRegionDirectory::capture(&fixture.0).unwrap();
        let verify = || {
            verify_import_region_set(
                &fixture.0,
                &directory,
                [(first.as_path(), &a), (later.as_path(), &b)],
            )
        };
        verify().unwrap();

        // Simulate a change after the earlier file's copy checks have passed.
        let extra = fixture.0.join("r.2.0.mca");
        fs::write(&extra, b"new region").unwrap();
        assert!(verify().unwrap_err().to_string().contains("region set changed"));
        fs::remove_file(extra).unwrap();
        verify().unwrap();

        fs::write(&first, b"changed after it was copied").unwrap();
        assert!(
            verify()
                .unwrap_err()
                .to_string()
                .contains("source region changed")
        );
        fs::remove_file(&first).unwrap();
        assert!(verify().unwrap_err().to_string().contains("region set changed"));
    }

    #[test]
    #[ignore = "requires an owned 1.21.11 world_border.dat fixture"]
    fn import_border_preserves_owned_bytes_and_fences_group_sources() {
        let path = std::env::var_os("MC_IMPORT_BORDER_FIXTURE").unwrap();
        let bytes = fs::read(path).unwrap();
        let source = Fixture::new();
        let destination = Fixture::new();
        let earlier = source.0.join("earlier");
        let later = source.0.join("later");
        let earlier_data = earlier.join("data");
        let later_data = later.join("data");
        for root in [&earlier, &later] {
            fs::create_dir_all(root.join("region")).unwrap();
        }
        let border_path = earlier_data.join("world_border.dat");
        fs::create_dir(&earlier_data).unwrap();
        fs::write(&border_path, &bytes).unwrap();
        fs::write(earlier_data.join("unrelated.dat"), b"do not copy").unwrap();

        let captured = ImportBorder::capture(&earlier).unwrap().unwrap();
        captured.write_to(&destination.0).unwrap();
        let copied = destination.0.join("data/world_border.dat");
        assert_eq!(fs::read(&copied).unwrap(), bytes);
        assert_eq!(fs::read(&border_path).unwrap(), bytes);
        assert!(!destination.0.join("data/unrelated.dat").exists());
        assert!(captured.write_to(&destination.0).is_err());
        assert_eq!(fs::read(&copied).unwrap(), bytes);
        ImportBorder::verify(&earlier, Some(&captured)).unwrap();
        ImportBorder::verify(&later, None).unwrap();

        let group = [
            ImportedSourceTerrain {
                directory: ImportRegionDirectory::capture(&earlier.join("region")).unwrap(),
                dir: earlier.join("region"),
                regions: Vec::new(),
                border: Some(captured),
            },
            ImportedSourceTerrain {
                directory: ImportRegionDirectory::capture(&later.join("region")).unwrap(),
                dir: later.join("region"),
                regions: Vec::new(),
                border: None,
            },
        ];
        verify_group_import_sources(&group).unwrap();
        fs::create_dir(&later_data).unwrap();
        let later_border = later_data.join("world_border.dat");
        fs::write(&later_border, &bytes).unwrap();
        assert!(
            verify_group_import_sources(&group)
                .unwrap_err()
                .to_string()
                .contains("changed during import")
        );
        fs::remove_file(later_border).unwrap();
        verify_group_import_sources(&group).unwrap();
        fs::write(&border_path, b"invalid").unwrap();
        assert!(verify_group_import_sources(&group).is_err());
        assert!(ImportBorder::capture(&earlier).is_err());
        assert_eq!(fs::read(copied).unwrap(), bytes);
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_moving_world_border_survives_import_and_level_checkpoint() {
        use morecore_types::ChunkPos;
        use morecore_world::Chunk;

        use crate::game::{
            world_border_data::{VanillaBorder, decode_vanilla_border},
            world_disk::{StoredChunk, WorldDisk},
        };

        let scratch = Fixture::new();
        let source = Fixture::new();
        let target = scratch.0.join("imported");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/LevelDatInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let run_java = |operation: &str, path: &Path| {
            let out = std::process::Command::new(&java)
                .current_dir(&scratch.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(path)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };

        let flat = FlatSettings::default();
        let mut data = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "Java border fixture",
            GameMode::Creative,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap()
        .data()
        .clone();
        data.remove(META_TAG);
        let source_level = source.0.join(LEVEL_FILE);
        LevelData::from_root(String::new(), Compound::new().with("Data", data))
            .unwrap()
            .write_atomic(&source_level)
            .unwrap();
        let initial_level = fs::read(&source_level).unwrap();
        let pos = ChunkPos::new(0, 0);
        let mut chunk = Chunk::new(pos, -64, 384, flat.biome);
        chunk.set_block(1, 4, 2, BlockState::parse("stone").unwrap());
        WorldDisk::open(&source.0)
            .unwrap()
            .save_chunk(&mut StoredChunk::new(chunk))
            .unwrap();

        let rel = "data/world_border.dat";
        fs::create_dir(source.0.join("data")).unwrap();
        let source_border = source.0.join(rel);
        run_java("write-moving-world-border", &source_border);
        let exact_border = fs::read(&source_border).unwrap();
        assert_eq!(
            decode_vanilla_border(&exact_border).unwrap(),
            VanillaBorder {
                center_x: -133.25,
                center_z: 87.5,
                size: 896.5,
                moving: true,
            }
        );
        let unrelated = "data/unrelated.dat";
        fs::write(source.0.join(unrelated), b"not part of border storage").unwrap();
        let summary = import_flat_overworld(&source.0, &target).unwrap();
        assert!(summary.contains("Imported 1"), "{summary}");

        // Managed level checkpoints must not interpret or tick the preserved border.
        let copied = target.join(WORLD_DIRECTORY).join(rel);
        assert_eq!(fs::read(&copied).unwrap(), exact_border);
        {
            let mut level = PersistentLevel::open(&target, &flat, "existing", GameMode::Survival).unwrap();
            let mut changed = level.metadata();
            changed.age = 321;
            level.save(changed).unwrap();
        }
        let world = PersistentLevel::open(&target, &flat, "existing", GameMode::Survival).unwrap();
        assert_eq!(world.metadata().age, 321);
        assert_eq!(fs::read(&copied).unwrap(), exact_border);
        run_java("verify-moving-world-border", &copied);
        assert!(!world.world_root().join(unrelated).exists());
        assert_eq!(fs::read(&source_border).unwrap(), exact_border);
        assert_eq!(fs::read(&source_level).unwrap(), initial_level);
        assert!(!target.join("eula.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn import_border_refuses_source_links() {
        use std::os::unix::fs::symlink;
        let fixture = Fixture::new();
        let target = fixture.0.join("ordinary");
        let data = fixture.0.join("data");
        fs::create_dir(&target).unwrap();
        symlink(&target, &data).unwrap();
        assert!(ImportBorder::capture(&fixture.0).is_err());
        fs::remove_file(&data).unwrap();
        fs::create_dir(&data).unwrap();
        symlink(target.join("missing"), data.join("world_border.dat")).unwrap();
        assert!(ImportBorder::capture(&fixture.0).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn owner_marker_read_refuses_byte_valid_symbolic_target() {
        use std::os::unix::fs::symlink;

        let f = Fixture::new();
        let marker = f.0.join(OWNER_FILE);
        let detached = f.0.join("detached-owner");
        let valid = "abcdef1234567890abcdef1234567890";
        fs::write(&marker, valid).unwrap();
        assert_eq!(read_owner(&marker).unwrap(), valid);

        fs::rename(&marker, &detached).unwrap();
        symlink(&detached, &marker).unwrap();
        assert!(read_owner(&marker).is_err());
        assert_eq!(fs::read_link(&marker).unwrap(), detached);
        assert_eq!(fs::read_to_string(&detached).unwrap(), valid);
    }

    #[cfg(unix)]
    #[test]
    fn multiworld_confirmation_refuses_replaced_marker() {
        let f = Fixture::new();
        let root = multiworld_root(&f.0).unwrap();
        let marker = root.join(MULTIWORLD_MARKER);
        let replacement = root.join("replacement-marker");
        fs::write(&replacement, MULTIWORLD_SIGNATURE).unwrap();
        let error = multiworld_root_with_fence(&f.0, |directory| {
            if directory == f.0 {
                fs::rename(&replacement, &marker)?;
            }
            sync_import_directory(directory)
        })
        .unwrap_err();
        assert!(matches!(
            error,
            PersistentLevelError::Unowned("multiworld marker changed during confirmation")
        ));
        assert_eq!(fs::read(&marker).unwrap(), MULTIWORLD_SIGNATURE);
        assert_eq!(multiworld_root(&f.0).unwrap(), root);
    }

    #[cfg(unix)]
    #[test]
    fn owner_marker_read_refuses_byte_identical_replacement() {
        let f = Fixture::new();
        let marker = f.0.join(OWNER_FILE);
        let replacement = f.0.join("replacement-owner");
        let valid = "abcdef1234567890abcdef1234567890";
        fs::write(&marker, valid).unwrap();
        fs::write(&replacement, valid).unwrap();
        File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_modified(fs::metadata(&marker).unwrap().modified().unwrap())
            .unwrap();
        assert_eq!(read_owner(&marker).unwrap(), valid);

        let error = read_owner_with(&marker, |file, uid| {
            fs::rename(&replacement, &marker)?;
            file.take(33).read_to_string(uid).map(drop)
        })
        .unwrap_err();
        assert!(matches!(
            error,
            PersistentLevelError::Unowned("owner marker changed while reading")
        ));
        assert_eq!(fs::read_to_string(&marker).unwrap(), valid);
    }

    #[test]
    fn pregen_group_rejects_repeated_owner_even_with_a_matching_manifest() {
        let f = Fixture::new();
        let group = f.0.join(MULTIWORLD_DIRECTORY);
        let owners = [
            "abcdef1234567890abcdef1234567890",
            "1234567890abcdef1234567890abcdef",
            "fedcba0987654321fedcba0987654321",
        ];
        for (dim, owner) in Dimension::ALL.into_iter().zip(owners) {
            let member = group.join(managed_directory(dim));
            fs::create_dir_all(&member).unwrap();
            fs::write(member.join(OWNER_FILE), owner).unwrap();
        }
        let manifest = group.join(PREGEN_GROUP_MARKER);
        fs::write(&manifest, pregen_group_manifest(&group).unwrap()).unwrap();
        assert_eq!(open_pregen_group(&f.0).unwrap(), group);

        let repeated = owners[0].to_ascii_uppercase();
        let end = group.join(managed_directory(Dimension::End)).join(OWNER_FILE);
        fs::write(&end, &repeated).unwrap();
        let false_manifest = format!(
            "MoreCore pregen group v1\n{}\n{}\n{}\n",
            owners[0], owners[1], repeated
        );
        fs::write(&manifest, &false_manifest).unwrap();
        assert!(matches!(
            open_pregen_group(&f.0),
            Err(PersistentLevelError::Unowned(
                "pregen group member identities must be distinct"
            ))
        ));
        assert_eq!(fs::read_to_string(&manifest).unwrap(), false_manifest);
        assert_eq!(fs::read_to_string(&end).unwrap(), repeated);
    }

    #[test]
    fn pregen_group_marker_is_atomically_published_and_never_replaced() {
        let fixture = Fixture::new();
        let marker = fixture.0.join(PREGEN_GROUP_MARKER);
        let body = b"first member\nsecond member\nthird member\n";
        // Observe the exact publication point before intentionally failing.
        let error = publish_import_file_with(&marker, body, sync_import_directory, |stage, target| {
            assert_eq!(target, marker);
            assert_eq!(fs::read(stage)?, body);
            assert!(matches!(target.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound));
            Err(io::Error::other("fake interrupted marker publication"))
        })
        .unwrap_err();
        assert_eq!(error.to_string(), "fake interrupted marker publication");
        assert!(!marker.exists());
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);

        publish_pregen_group_marker(&fixture.0, body).unwrap();
        assert_eq!(fs::read(&marker).unwrap(), body);
        let error = publish_pregen_group_marker(&fixture.0, b"other group").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&marker).unwrap(), body);
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);
    }

    #[test]
    fn pregen_group_relocation_checks_durability_before_pruning_staging() {
        for failure in [Some(0), Some(1), Some(3), None] {
            let fixture = Fixture::new();
            let staging = fixture.0.join("staging");
            let group = fixture.0.join("group");
            fs::create_dir(&group).unwrap();
            let members: Vec<_> = [Dimension::Overworld, Dimension::Nether]
                .into_iter()
                .map(|dim| {
                    let child = staging.join(managed_directory(dim));
                    let nested = child.join(managed_directory(dim));
                    fs::create_dir_all(&nested).unwrap();
                    fs::write(nested.join("level.dat"), dim.key()).unwrap();
                    (dim, child)
                })
                .collect();
            let expected = [
                group.clone(),
                members[0].1.clone(),
                members[1].1.clone(),
                staging.clone(),
            ];
            let mut observed = Vec::new();
            let result = relocate_pregen_members(&staging, &group, members, |path| {
                observed.push(path.to_owned());
                if failure == Some(observed.len() - 1) {
                    return Err(io::Error::other("injected sync failure"));
                }
                sync_import_directory(path)
            });
            assert_eq!(observed, expected[..failure.map_or(expected.len(), |i| i + 1)]);
            assert_eq!(result.is_err(), failure.is_some());
            assert_eq!(staging.exists(), failure.is_some());
            if failure == Some(0) || failure == Some(1) {
                assert!(expected[1].is_dir() && expected[2].is_dir());
            }
            for dim in [Dimension::Overworld, Dimension::Nether] {
                assert_eq!(
                    fs::read_to_string(group.join(managed_directory(dim)).join("level.dat")).unwrap(),
                    dim.key(),
                );
            }
        }
    }

    #[test]
    fn grouped_import_rechecks_earlier_dimension_after_later_members_are_copied() {
        let fixture = Fixture::new();
        let capture = |label: &str| {
            let dir = fixture.0.join(label);
            fs::create_dir(&dir).unwrap();
            let path = dir.join("r.0.0.mca");
            fs::write(&path, label.as_bytes()).unwrap();
            ImportedSourceTerrain {
                border: None,
                directory: ImportRegionDirectory::capture(&dir).unwrap(),
                dir,
                regions: vec![(path.clone(), ImportRegionRevision::capture(&path).unwrap())],
            }
        };
        let group = [capture("overworld"), capture("nether"), capture("end")];
        verify_group_import_sources(&group).unwrap();
        fs::write(group[0].dir.join("r.1.0.mca"), b"new overworld region").unwrap();
        let error = verify_group_import_sources(&group).unwrap_err().to_string();
        assert!(error.contains("overworld") && error.contains("region set changed"));
        fs::remove_file(group[0].dir.join("r.1.0.mca")).unwrap();
        fs::write(&group[0].regions[0].0, b"first dimension was written again").unwrap();
        let error = verify_group_import_sources(&group).unwrap_err().to_string();
        assert!(error.contains("overworld") && error.contains("source region changed"));
    }

    #[cfg(unix)]
    #[test]
    fn stopped_level_snapshot_rejects_same_bytes_at_new_inode_and_refuses_links() {
        use std::os::unix::fs::symlink;
        let source = Fixture::new();
        let path = source.0.join(LEVEL_FILE);
        let original = source.0.join("original.dat");
        let flat = FlatSettings::default();
        let level = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "fixture",
            GameMode::Survival,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap();
        level.write_atomic(&path).unwrap();
        let exact = fs::read(&path).unwrap();
        let (observed, parsed) = ImportLevelSnapshot::capture(&path).unwrap();
        assert!(level.same_nbt(&parsed));
        observed.verify(&path).unwrap();
        fs::rename(&path, &original).unwrap();
        fs::write(&path, &exact).unwrap();
        assert!(
            observed
                .verify(&path)
                .unwrap_err()
                .contains("source level.dat changed")
        );
        assert_eq!(fs::read(&path).unwrap(), exact);
        fs::remove_file(&path).unwrap();
        symlink(&original, &path).unwrap();
        assert!(ImportLevelSnapshot::capture(&path).is_err());
        assert_eq!(fs::read(&original).unwrap(), exact);
    }

    #[test]
    fn grouped_import_rechecks_source_after_destination_fence() {
        let source = Fixture::new();
        let destination = Fixture::new();
        let group = destination.0.join(MULTIWORLD_DIRECTORY);
        let source_level = source.0.join(LEVEL_FILE);
        let flat = FlatSettings::default();
        new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "before",
            GameMode::Survival,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap()
        .write_atomic(&source_level)
        .unwrap();
        let (snapshot, _) = ImportLevelSnapshot::capture(&source_level).unwrap();
        for (index, dim) in Dimension::ALL.into_iter().enumerate() {
            let member = group.join(managed_directory(dim));
            fs::create_dir_all(&member).unwrap();
            fs::write(member.join(OWNER_FILE), format!("{:032x}", index + 1)).unwrap();
        }

        let ready = destination.0.join("morecore.toml");
        let custom = source.0.join("dimensions");
        let error = publish_verified_pregen_group_with_fence(
            &destination.0,
            &group,
            &source_level,
            &snapshot,
            &[],
            |dir| {
                assert!(!ready.exists());
                fence_import_destination(dir)?;
                fs::create_dir(&custom)?;
                fs::write(custom.join("new-data"), b"keep original")
            },
        )
        .unwrap_err();
        assert!(error.contains("source dimensions/ is not empty"), "{error}");
        assert!(!ready.exists());
        assert_eq!(fs::read(custom.join("new-data")).unwrap(), b"keep original");
    }

    #[test]
    fn changed_source_stops_group_publication_before_ready_marker() {
        let source = Fixture::new();
        let destination = Fixture::new();
        let group = destination.0.join(MULTIWORLD_DIRECTORY);
        fs::create_dir(&group).unwrap();
        let source_level = source.0.join(LEVEL_FILE);
        let flat = FlatSettings::default();
        let mut before = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "before",
            GameMode::Survival,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap();
        before.write_atomic(&source_level).unwrap();

        let (snapshot, _) = ImportLevelSnapshot::capture(&source_level).unwrap();

        // Disk fixtures establish that verification, not a missing member manifest, decides first.
        let copied_group_members = [Dimension::Overworld, Dimension::Nether, Dimension::End];
        for dimension in copied_group_members {
            fs::create_dir(group.join(managed_directory(dimension))).unwrap();
        }
        let terrain = source.0.join("region");
        fs::create_dir(&terrain).unwrap();
        let region = terrain.join("r.0.0.mca");
        fs::write(&region, b"saved before copy").unwrap();
        let captured = ImportedSourceTerrain {
            border: None,
            directory: ImportRegionDirectory::capture(&terrain).unwrap(),
            dir: terrain,
            regions: vec![(region.clone(), ImportRegionRevision::capture(&region).unwrap())],
        };
        let recheck = |terrain: &[ImportedSourceTerrain], original: &ImportLevelSnapshot| {
            let error =
                publish_verified_pregen_group(&destination.0, &group, &source_level, original, terrain)
                    .unwrap_err();
            assert!(!group.join(PREGEN_GROUP_MARKER).exists());
            assert!(!destination.0.join("morecore.toml").exists());
            for dimension in copied_group_members {
                assert!(group.join(managed_directory(dimension)).is_dir());
            }
            error
        };
        fs::write(&region, b"changed after the copied region was verified").unwrap();
        assert!(recheck(&[captured], &snapshot).contains("source region changed"));
        let mut recompressed = fs::read(&source_level).unwrap();
        recompressed[4] ^= 1; // gzip header mtime, same decoded world
        fs::write(&source_level, &recompressed).unwrap();
        assert!(LevelData::read(&source_level).unwrap().same_nbt(&before));
        assert!(recheck(&[], &snapshot).contains("source level.dat changed"));
        let (snapshot, _) = ImportLevelSnapshot::capture(&source_level).unwrap();
        assert!(!check_terrain_import_layout(&source.0).unwrap());
        fs::create_dir_all(source.0.join("dimensions/example/moon/region")).unwrap();
        assert!(recheck(&[], &snapshot).contains("source dimensions/ is not empty"));
        fs::remove_dir_all(source.0.join("dimensions")).unwrap();
        before.set_level_name("changed after copy".into());
        before.write_atomic(&source_level).unwrap();
        assert!(recheck(&[], &snapshot).contains("source level.dat changed"));
        assert_eq!(
            fs::read(&region).unwrap(),
            b"changed after the copied region was verified"
        );
        assert_eq!(
            LevelData::read(&source_level).unwrap().level_name(),
            Some("changed after copy")
        );
    }

    #[test]
    fn import_spawn_requires_real_floor_feet_and_head_cells_in_the_selected_chunk() {
        use morecore_types::ChunkPos;
        use morecore_world::Chunk;
        let pos = ChunkPos::new(-1, 0);
        let mut chunk = Chunk::new_in_dimension(pos, 0, 128, 0, Dimension::Nether);
        let floor = BlockState::parse("netherrack").unwrap();
        chunk.set_block(15, 125, 0, floor).unwrap();
        assert!(safe_import_spawn(&chunk, BlockPos::new(-1, 126, 0)));
        assert!(!safe_import_spawn(&chunk, BlockPos::new(15, 126, 0)));

        chunk.set_block(15, 126, 0, floor).unwrap();
        assert!(!safe_import_spawn(&chunk, BlockPos::new(-1, 127, 0)));
        assert!(!safe_import_spawn(&chunk, BlockPos::new(-1, 0, 0)));
        assert!(seen_import_spawn_column(pos, -64, 384, BlockPos::new(-1, -63, 0)));
        assert!(!seen_import_spawn_column(
            pos,
            -64,
            384,
            BlockPos::new(-1, 319, 0)
        ));
    }

    #[test]
    fn nether_spawn_override_and_search_share_playable_height() {
        let span = playable_import_spawn_y(Dimension::Nether);
        assert_eq!(span, 1..=126);
        let meta = WorldMetadata {
            age: 0,
            day_time: 0,
            spawn: BlockPos::new(0, 64, 0),
            game_mode: GameMode::Survival,
        };
        assert!(checked_import_spawn_metadata(meta, BlockPos::new(0, 126, 0), Dimension::Nether).is_ok());
        assert!(
            checked_import_spawn_metadata(meta, BlockPos::new(0, 127, 0), Dimension::Nether)
                .unwrap_err()
                .contains("allowed Y is 1..=126")
        );
        assert_eq!(highest_import_spawn_y(Dimension::Nether, |_| true), Some(126));
    }

    #[test]
    fn nearest_spawn_stays_in_chunk_with_stable_ties_and_bounds() {
        let target = BlockPos::new(-1, 80, -1);
        let y_first = BlockPos::new(-1, 79, -1);
        let z_first = BlockPos::new(-1, 80, -2);
        let x_first = BlockPos::new(-2, 80, -1);
        assert_eq!(
            nearest_import_spawn(Dimension::Overworld, target, |p| {
                [y_first, z_first, x_first, BlockPos::new(0, 80, -1)].contains(&p)
            }),
            Some(y_first)
        );
        assert_eq!(
            nearest_import_spawn(Dimension::Nether, target, |p| p.y >= 127),
            None
        );
        assert_eq!(
            nearest_import_spawn(Dimension::Overworld, BlockPos::new(-29_999_999, 80, 0), |p| p.x
                == -30_000_000),
            None
        );
    }

    #[test]
    fn nearby_spawn_reads_neighbor_anvil_and_skips_only_known_incomplete_chunks() {
        use super::super::world_disk::{StoredChunk, WorldDisk};
        use morecore_types::ChunkPos;
        use morecore_world::Chunk;
        let f = Fixture::new();
        let flat = FlatSettings::default();
        let mut data = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "Neighbor fixture",
            GameMode::Creative,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap()
        .data()
        .clone();
        data.remove(META_TAG);
        let mut worldgen = data.get_compound("WorldGenSettings").unwrap().clone();
        let mut dimensions = worldgen.get_compound("dimensions").unwrap().clone();
        dimensions.insert(
            "minecraft:overworld",
            Compound::new().with("type", "minecraft:overworld").with(
                "generator",
                Compound::new()
                    .with("type", "minecraft:noise")
                    .with("settings", "minecraft:overworld")
                    .with(
                        "biome_source",
                        Compound::new()
                            .with("type", "minecraft:multi_noise")
                            .with("preset", "minecraft:overworld"),
                    ),
            ),
        );
        worldgen.insert("dimensions", dimensions);
        data.insert("WorldGenSettings", worldgen);
        LevelData::from_root(String::new(), Compound::new().with("Data", data))
            .unwrap()
            .write_atomic(&f.0.join(LEVEL_FILE))
            .unwrap();
        let mut disk = WorldDisk::open(&f.0).unwrap();
        disk.save_chunk(&mut StoredChunk::new(Chunk::new(
            ChunkPos::new(0, 0),
            -64,
            384,
            flat.biome,
        )))
        .unwrap();
        let mut neighbor = Chunk::new(ChunkPos::new(1, 0), -64, 384, flat.biome);
        neighbor.set_block(0, 69, 0, BlockState::parse("stone").unwrap());
        disk.save_chunk(&mut StoredChunk::new(neighbor)).unwrap();
        let terrain = f.0.join("region/r.0.0.mca");
        let before = fs::read(&terrain).unwrap();
        assert!(find_pregen_spawn_near(&f.0, "overworld", [15, 70, 0]).is_err());
        let report = find_pregen_spawn_nearby(&f.0, "overworld", [15, 70, 0]).unwrap();
        assert!(report.contains("across 2 saved chunks: 16 70 0"), "{report}");
        assert_eq!(fs::read(&terrain).unwrap(), before);
        drop(disk);

        use morecore_world::anvil::{Compression, RegionFile, RegionPos};
        let center = ChunkPos::new(0, 0);
        for (status, incomplete) in [
            ("minecraft:noise", true),
            ("noise", true),
            ("other:noise", false),
            ("minecraft:unknown", false),
        ] {
            let root = Compound::new()
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("xPos", 0i32)
                .with("yPos", -4i32)
                .with("zPos", 0i32)
                .with("Status", status);
            let mut raw = Vec::new();
            morecore_nbt::write_named(&mut raw, "", &root).unwrap();
            let mut region = RegionFile::open_for_update(&terrain, RegionPos::from_chunk(center)).unwrap();
            region
                .write_chunk(center, Compression::Uncompressed, 1, &raw)
                .unwrap();
            drop(region);
            let bytes = fs::read(&terrain).unwrap();
            if incomplete {
                let report = find_pregen_spawn_nearby(&f.0, "overworld", [15, 70, 0]).unwrap();
                assert!(report.contains("across 1 saved chunks: 16 70 0"), "{report}");
                assert!(
                    find_pregen_spawn_near(&f.0, "overworld", [15, 70, 0])
                        .unwrap_err()
                        .contains("not in a fully generated chunk")
                );
            } else {
                assert!(
                    find_pregen_spawn_nearby(&f.0, "overworld", [15, 70, 0])
                        .unwrap_err()
                        .contains("unknown terrain chunk status")
                );
            }
            assert_eq!(fs::read(&terrain).unwrap(), bytes);
        }
        assert!(!f.0.join("session.lock").exists());
    }

    #[test]
    fn import_reports_which_spawn_cell_needs_changing() {
        assert!(validate_spawn_blocks("cave_air", "void_air", "stone").is_ok());
        assert_eq!(
            validate_spawn_blocks("water", "air", "stone").unwrap_err(),
            "feet are blocked by minecraft:water"
        );
        assert_eq!(
            validate_spawn_blocks("air", "moss_carpet", "stone").unwrap_err(),
            "head is blocked by minecraft:moss_carpet"
        );
        assert_eq!(
            validate_spawn_blocks("air", "air", "mud").unwrap_err(),
            "floor minecraft:mud is not a supported safe surface"
        );
    }

    #[test]
    fn imported_spawn_accepts_stable_natural_stone_but_not_hazards_or_partial_floors() {
        use morecore_types::ChunkPos;
        use morecore_world::Chunk;

        let mut chunk = Chunk::new(ChunkPos::new(0, 0), -64, 384, 0);
        let spawn = BlockPos::new(3, -18, 3);
        for floor in [
            "granite",
            "diorite",
            "andesite",
            "deepslate",
            "tuff",
            "calcite",
            "sandstone",
            "red_sandstone",
            "podzol",
            "mycelium",
            "orange_terracotta",
            "pale_moss_block",
            "crimson_nylium",
            "warped_nylium",
            "snow_block",
            "soul_soil",
        ] {
            chunk
                .set_block(3, -19, 3, BlockState::parse(floor).unwrap())
                .unwrap();
            assert!(safe_import_spawn(&chunk, spawn), "{floor}");
        }
        for floor in [
            "sand",
            "gravel",
            "magma_block",
            "sandstone_slab",
            "water",
            "soul_sand",
            "mud",
            "dirt_path",
            "farmland",
            "powder_snow",
        ] {
            chunk
                .set_block(3, -19, 3, BlockState::parse(floor).unwrap())
                .unwrap();
            assert!(!safe_import_spawn(&chunk, spawn), "{floor}");
        }
        chunk
            .set_block(3, -19, 3, BlockState::parse("deepslate").unwrap())
            .unwrap();
        chunk
            .set_block(3, -17, 3, BlockState::parse("water").unwrap())
            .unwrap();
        assert!(!safe_import_spawn(&chunk, spawn));
    }

    #[test]
    fn flat_import_validates_seed_and_generation_flags_before_preflight_success() {
        let overrides = Compound::new().with("structure_overrides", Tag::List(List::String(Vec::new())));
        let mut worldgen = Compound::new();
        assert_eq!(
            check_flat_worldgen_settings(&worldgen, &overrides).unwrap_err(),
            "missing canonical vanilla world seed"
        );
        worldgen.insert("seed", 7i32);
        assert!(check_flat_worldgen_settings(&worldgen, &overrides).is_err());
        worldgen.insert("seed", i64::MIN);
        assert!(check_flat_worldgen_settings(&worldgen, &overrides).is_ok());
        assert!(check_flat_worldgen_settings(&worldgen, &Compound::new()).is_err());
        for malformed in [Tag::Byte(2), Tag::Int(0), Tag::String("false".into())] {
            worldgen.insert("generate_features", malformed);
            assert!(
                check_flat_worldgen_settings(&worldgen, &overrides)
                    .unwrap_err()
                    .contains("generate_features boolean")
            );
        }
        worldgen.insert("generate_features", false);
        assert!(check_flat_worldgen_settings(&worldgen, &Compound::new()).is_ok());
        assert!(check_flat_worldgen_settings(&worldgen, &Compound::new().with("lakes", true)).is_err());
        worldgen.insert("generate_features", true);
        assert!(check_flat_worldgen_settings(&worldgen, &overrides).is_ok());
    }

    #[test]
    fn import_source_feature_flags_must_match_java_default() {
        let make = |flags: Option<Tag>| {
            let mut data = Compound::new().with("DataVersion", DATA_VERSION_1_21_11);
            if let Some(flags) = flags {
                data.insert("enabled_features", flags);
            }
            let level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
            LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap()
        };
        let enabled =
            |flags: &[&str]| Tag::List(List::String(flags.iter().map(|name| (*name).into()).collect()));
        assert!(only_vanilla_feature_flags(&make(None)));
        assert!(check_flat_source_kind(&make(Some(enabled(&["minecraft:vanilla"])))).is_ok());
        for flags in [
            enabled(&["minecraft:vanilla", "minecraft:trade_rebalance"]),
            enabled(&[]),
            Tag::String("minecraft:vanilla".into()),
        ] {
            let level = make(Some(flags));
            assert!(!only_vanilla_feature_flags(&level));
            assert!(
                check_flat_source_kind(&level)
                    .unwrap_err()
                    .contains("feature flags")
            );
        }
    }

    #[test]
    fn flat_source_kind_accepts_disabled_datapacks_but_not_enabled_custom_packs() {
        let make = |enabled: &[&str]| {
            let packs = Compound::new()
                .with(
                    "Enabled",
                    List::String(enabled.iter().map(|name| (*name).into()).collect()),
                )
                .with("Disabled", List::String(vec!["file/disabled".into()]));
            let data = Compound::new()
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("DataPacks", packs);
            let level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
            LevelData::decode_gzip(&level.encode_gzip().unwrap()).unwrap()
        };
        assert_eq!(check_flat_source_kind(&make(&["vanilla"])), Ok(()));
        assert!(
            check_flat_source_kind(&make(&["vanilla", "file/custom"]))
                .unwrap_err()
                .contains("datapacks")
        );
        assert!(check_flat_source_kind(&make(&[])).is_err());
    }

    #[test]
    #[ignore = "requires a trusted local Mojang-mapped 1.21.11 classpath"]
    fn java_lz4_import_edit_and_regionfile_reopen() {
        use morecore_nbt::{ReadLimits, read_named, write_named};
        use morecore_types::ChunkPos;
        use morecore_world::{
            Chunk,
            anvil::{Compression, RegionFile, RegionPos},
            chunk_nbt::ChunkNbt,
        };

        use crate::game::world_disk::WorldDisk;

        let scratch = Fixture::new();
        let source = Fixture::new();
        let target = scratch.0.join("imported");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../morecore-world/tests/fixtures/RegionFileInterop.java");
        let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
        let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
        let run_java = |operation: &str, region: &Path, pos: ChunkPos, image: &Path| {
            let out = std::process::Command::new(&java)
                .current_dir(&scratch.0)
                .arg("-XX:ActiveProcessorCount=2")
                .arg("--class-path")
                .arg(&cp)
                .arg(&fixture)
                .arg(operation)
                .arg(region)
                .arg(pos.x.to_string())
                .arg(pos.z.to_string())
                .arg(image)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "Java {operation}: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };

        let flat = FlatSettings::default();
        let mut data = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "Java LZ4 import fixture",
            GameMode::Creative,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap()
        .data()
        .clone();
        data.remove(META_TAG);
        let source_level = source.0.join(LEVEL_FILE);
        LevelData::from_root(String::new(), Compound::new().with("Data", data))
            .unwrap()
            .write_atomic(&source_level)
            .unwrap();
        let original_level = fs::read(&source_level).unwrap();

        let pos = ChunkPos::new(0, 0);
        let neighbor = ChunkPos::new(1, 0);
        let region_pos = RegionPos::from_chunk(pos);
        let rel = PathBuf::from("region").join(region_pos.file_name());
        let source_region = source.0.join(&rel);
        let imported_world = target.join(WORLD_DIRECTORY);
        let imported_region = imported_world.join(&rel);
        fs::create_dir(source_region.parent().unwrap()).unwrap();
        let neighbor_image = scratch.0.join("neighbor.nbt");
        let image = scratch.0.join("original.nbt");
        let stone = BlockState::parse("stone").unwrap();
        for (p, file, time) in [(pos, &image, 47_i64), (neighbor, &neighbor_image, 53)] {
            let mut chunk = Chunk::new(p, -64, 384, flat.biome);
            chunk.set_block(5, 3, 5, stone);
            let bytes = ChunkNbt::from_chunk(chunk).encode().unwrap();
            let (name, mut root) = read_named(&mut bytes.as_slice(), ReadLimits::trusted()).unwrap();
            root.insert("InhabitedTime", time);
            let mut nbt = Vec::new();
            write_named(&mut nbt, &name, &root).unwrap();
            fs::write(file, nbt).unwrap();
            run_java("write-lz4", &source_region, p, file);
        }
        let original = fs::read(&source_region).unwrap();
        let mut reader = RegionFile::open(&source_region, region_pos).unwrap();
        let saved_neighbor = reader.read_chunk(neighbor).unwrap().unwrap();
        assert_eq!(saved_neighbor.compression, Compression::Lz4);
        assert_eq!(
            reader.read_chunk(pos).unwrap().unwrap().compression,
            Compression::Lz4
        );
        drop(reader);

        let summary = import_flat_overworld(&source.0, &target).unwrap();
        assert!(summary.contains("Imported 2"), "{summary}");
        assert_eq!(fs::read(&imported_region).unwrap(), original);
        let mut disk = WorldDisk::open(&imported_world).unwrap();
        let mut chunk = disk.load_chunk(pos, -64, 384, flat.biome).unwrap().unwrap();
        disk.save_chunk(&mut chunk).unwrap();
        assert_eq!(fs::read(&imported_region).unwrap(), original);

        let granite = BlockState::parse("granite").unwrap();
        assert_eq!(
            chunk.edit_block(BlockPos::new(5, 4, 5), granite),
            Some(BlockState::AIR)
        );
        disk.save_chunk(&mut chunk).unwrap();
        drop(disk);
        let edited = fs::read(&imported_region).unwrap();
        let mut container = RegionFile::open(&imported_region, region_pos).unwrap();
        assert_eq!(
            container.read_chunk(pos).unwrap().unwrap().compression,
            Compression::Zlib
        );
        assert_eq!(container.read_chunk(neighbor).unwrap(), Some(saved_neighbor));
        drop(container);

        let output = scratch.0.join("java-reopened.nbt");
        run_java("unpack-nbt", &imported_region, pos, &output);
        run_java("verify-nbt", &imported_region, neighbor, &neighbor_image);
        let raw = fs::read(output).unwrap();
        let (_, document) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
        assert_eq!(document.get_i64("InhabitedTime"), Some(47));
        let decoded = ChunkNbt::decode(&raw, pos, -64, 384, flat.biome).unwrap();
        assert_eq!(decoded.chunk().block(5, 4, 5), granite);
        assert_eq!(decoded.chunk().block(6, 4, 5), BlockState::AIR);
        assert_eq!(decoded.chunk().block(5, 3, 5), stone);

        let mut reopened = WorldDisk::open(&imported_world).unwrap();
        let mut saved = reopened.load_chunk(pos, -64, 384, flat.biome).unwrap().unwrap();
        assert_eq!(saved.chunk().block(5, 4, 5), granite);
        reopened.save_chunk(&mut saved).unwrap();
        assert_eq!(fs::read(&imported_region).unwrap(), edited);
        assert_eq!(fs::read(&source_region).unwrap(), original);
        assert_eq!(fs::read(&source_level).unwrap(), original_level);
        assert!(!target.join("eula.txt").exists());
    }

    #[test]
    fn imports_valid_flat_copy_without_modifying_source_or_accepting_eula() {
        use crate::game::world_disk::{StoredChunk, WorldDisk};
        use morecore_types::ChunkPos;
        use morecore_world::Chunk;

        let server = Fixture::new();
        let source = Fixture::new();
        let flat = FlatSettings::default();
        let level = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            "Test import",
            GameMode::Creative,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap();
        let mut data = level.data().clone();
        data.remove(META_TAG);
        let mut vanilla = LevelData::from_root(String::new(), Compound::new().with("Data", data)).unwrap();
        let seed = i64::MIN + 177;
        vanilla.set_imported_generation_seed(seed).unwrap();
        vanilla.write_atomic(&source.0.join(LEVEL_FILE)).unwrap();
        let mut disk = WorldDisk::open(&source.0).unwrap();
        let mut chunk = Chunk::new(ChunkPos::new(0, 0), -64, 384, flat.biome);
        chunk.set_block(1, 4, 2, BlockState::parse("stone").unwrap());
        disk.save_chunk(&mut StoredChunk::new(chunk)).unwrap();
        let snapshot = fs::read(source.0.join("region/r.0.0.mca")).unwrap();
        let level_snapshot = fs::read(source.0.join(LEVEL_FILE)).unwrap();
        let placeholder = "region/r.-1.-1.mca";
        fs::write(source.0.join(placeholder), []).unwrap();
        let destination = server.0.join("imported");
        let custom = source.0.join("dimensions");
        let sentinel = custom.join("example/persisted/region/r.0.0.mca");
        fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        fs::write(&sentinel, b"uncopied custom terrain").unwrap();
        assert!(
            import_flat_overworld(&source.0, &destination)
                .unwrap_err()
                .contains("cannot copy custom dimension data")
        );
        assert!(!destination.exists());
        assert_eq!(fs::read(&sentinel).unwrap(), b"uncopied custom terrain");
        fs::remove_dir_all(&custom).unwrap();
        fs::create_dir(&custom).unwrap();
        assert!(check_terrain_import_layout(&source.0).unwrap());
        assert!(
            import_flat_overworld(&source.0, &destination)
                .unwrap()
                .contains("Imported 1")
        );
        assert!(!destination.join("eula.txt").exists());
        assert!(import_flat_overworld(&source.0, &destination).is_err());
        assert_eq!(fs::read(source.0.join("region/r.0.0.mca")).unwrap(), snapshot);
        assert_eq!(fs::read(source.0.join(LEVEL_FILE)).unwrap(), level_snapshot);
        assert!(fs::read(source.0.join(placeholder)).unwrap().is_empty());
        assert!(
            fs::read(destination.join("morecore-world").join(placeholder))
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::read(destination.join("morecore-world/region/r.0.0.mca")).unwrap(),
            snapshot
        );
        let mut saved = PersistentLevel::open(&destination, &flat, "existing", GameMode::Survival).unwrap();
        assert_eq!(saved.metadata().game_mode, GameMode::Creative);
        assert_eq!(saved.seed(), Some(seed));
        saved
            .save(WorldMetadata {
                day_time: 12_345,
                ..saved.metadata()
            })
            .unwrap();
        assert_eq!(
            LevelData::read(&saved.world_root().join(LEVEL_FILE))
                .unwrap()
                .generation_seed(),
            Some(seed),
        );
        assert!(import_flat_overworld(&source.0, &source.0.join("nested")).is_err());
        assert!(!source.0.join("nested").exists());

        let mut custom_data = vanilla.data().clone();
        custom_data.insert(
            "DataPacks",
            Compound::new().with(
                "Enabled",
                List::String(vec!["vanilla".into(), "file/custom".into()]),
            ),
        );
        let custom = LevelData::from_root(String::new(), Compound::new().with("Data", custom_data)).unwrap();
        let data_path = source.0.join(LEVEL_FILE);
        custom.write_atomic(&data_path).unwrap();
        let custom_snapshot = fs::read(&data_path).unwrap();
        let pack_rejected = server.0.join("pack-rejected");
        assert!(
            import_flat_overworld(&source.0, &pack_rejected)
                .unwrap_err()
                .contains("enabled non-vanilla datapacks")
        );
        assert!(!pack_rejected.exists());
        assert_eq!(fs::read(&data_path).unwrap(), custom_snapshot);
        assert_eq!(fs::read(source.0.join("region/r.0.0.mca")).unwrap(), snapshot);
        fs::write(&data_path, &level_snapshot).unwrap();

        let corrupt = b"corrupt region header";
        fs::write(source.0.join("region/r.0.0.mca"), corrupt).unwrap();
        let rejected = server.0.join("rejected");
        assert!(
            import_flat_overworld(&source.0, &rejected)
                .unwrap_err()
                .contains("incomplete copy")
        );
        assert!(!rejected.join("morecore.toml").exists());
        assert!(!rejected.join("eula.txt").exists());
        assert_eq!(fs::read(source.0.join("region/r.0.0.mca")).unwrap(), corrupt);
    }

    #[test]
    fn imported_difficulty_opt_in_preserves_valid_vanilla_difficulty_and_lock() {
        let from =
            |data: Compound| LevelData::from_root(String::new(), Compound::new().with("Data", data)).unwrap();
        let data = from(
            Compound::new()
                .with("Difficulty", 3i8)
                .with("DifficultyLocked", true),
        );
        assert_eq!(data.native_difficulty(), Some((3, true)));
        assert_eq!(
            from(Compound::new().with("Difficulty", 2i8)).native_difficulty(),
            Some((2, false))
        );
        assert_eq!(
            from(Compound::new().with("Difficulty", 3i32)).native_difficulty(),
            None
        );
        assert_eq!(
            from(
                Compound::new()
                    .with("Difficulty", 3i8)
                    .with("DifficultyLocked", 2i8)
            )
            .native_difficulty(),
            None
        );

        use crate::config::{core::CoreFile, properties::Properties};
        let f = Fixture::new();
        let config = |enabled| {
            let config = format!(
                "[world]\npersistent = true\ngenerator = \"pregen-only\"\nuse-imported-difficulty = {enabled}\n"
            );
            let core: CoreFile = toml::from_str(&config).unwrap();
            crate::config::ServerConfig::from_parts(&f.0, &Properties::default(), &core).unwrap()
        };
        assert!(!config(false).use_imported_difficulty);
        assert!(config(true).use_imported_difficulty);
    }

    #[test]
    fn native_environment_copy_is_typed_and_does_not_import_permissions_or_end_progress() {
        let f = Fixture::new();
        let mut target = f.open().unwrap().level.clone();
        let source = LevelData::from_root(
            String::new(),
            Compound::new().with(
                "Data",
                Compound::new()
                    .with("DataVersion", DATA_VERSION_1_21_11)
                    .with("Difficulty", 3i8)
                    .with("DifficultyLocked", true)
                    .with("raining", true)
                    .with("rainTime", 300i32)
                    .with("thundering", 2i8)
                    .with("thunderTime", -7i32)
                    .with("clearWeatherTime", 13i64)
                    .with("allowCommands", true)
                    .with("hardcore", true)
                    .with("Player", Compound::new().with("UUID", "not copied"))
                    .with("DragonFight", Compound::new().with("DragonKilled", true)),
            ),
        )
        .unwrap();
        target.copy_native_environment_from(&source);
        for name in ["Difficulty", "DifficultyLocked", "raining", "rainTime"] {
            assert_eq!(target.data().get(name), source.data().get(name));
        }
        for name in [
            "thundering",
            "thunderTime",
            "clearWeatherTime",
            "allowCommands",
            "hardcore",
            "Player",
        ] {
            assert!(target.data().get(name).is_none());
        }
        let end = target.data().get_compound("DragonFight").unwrap();
        assert_eq!(end.get("NeedsStateScanning"), Some(&Tag::Byte(1)));
        assert_eq!(end.get("DragonKilled"), Some(&Tag::Byte(0)));
        assert_eq!(end.get("PreviouslyKilled"), Some(&Tag::Byte(0)));
        assert!(end.get("Gateways").is_none());
    }

    #[test]
    fn nether_difference_pairs_rank_and_cap_without_losing_counts() {
        let mut pairs = std::collections::BTreeMap::new();
        for index in 1..=10 {
            pairs.insert((BlockState(index), BlockState::AIR), u32::from(index == 10) + 1);
        }
        let mut report = String::new();
        append_nether_difference_pairs(&mut report, pairs);
        let lines: Vec<_> = report.lines().collect();
        assert_eq!(lines.len(), 9);
        assert_eq!(
            lines[0],
            format!("  2: saved {}, scratch {}", BlockState(10), BlockState::AIR)
        );
        for (index, line) in (1..=7).zip(&lines[1..8]) {
            assert_eq!(
                *line,
                format!("  1: saved {}, scratch {}", BlockState(index), BlockState::AIR)
            );
        }
        assert_eq!(lines[8], "  2: other differences (2 pairs)");
    }

    #[test]
    fn pregen_noise_import_preserves_noise_metadata_and_refuses_flat_opening() {
        use crate::game::world_disk::{StoredChunk, WorldDisk};
        use morecore_types::ChunkPos;
        use morecore_world::Chunk;

        let server = Fixture::new();
        let vanilla = Fixture::new();
        let flat = FlatSettings::default();
        let name = "Test noise import";
        let level = new_level(
            &flat,
            flat_profile(&flat, Dimension::Overworld).unwrap(),
            name,
            GameMode::Creative,
            "fixture-owner",
            Dimension::Overworld,
        )
        .unwrap();
        let mut data = level.data().clone();
        data.remove(META_TAG);
        data.insert("Difficulty", 3i8);
        data.insert("DifficultyLocked", true);
        let mut source_gen = generation(
            &flat,
            &flat_profile(&flat, Dimension::Overworld).unwrap(),
            Dimension::Overworld,
        );
        source_gen.insert("seed", -42i64);
        source_gen.insert("generate_features", true);
        let mut stems = source_gen.get_compound("dimensions").unwrap().clone();
        stems.insert(
            "minecraft:overworld",
            Compound::new().with("type", "minecraft:overworld").with(
                "generator",
                Compound::new()
                    .with("type", "minecraft:noise")
                    .with("settings", "minecraft:overworld")
                    .with(
                        "biome_source",
                        Compound::new()
                            .with("type", "minecraft:multi_noise")
                            .with("preset", "minecraft:overworld"),
                    ),
            ),
        );
        source_gen.insert("dimensions", stems.clone());
        data.insert("WorldGenSettings", source_gen.clone());
        let mut original = LevelData::from_root(String::new(), Compound::new().with("Data", data)).unwrap();
        let mut source_spawn = original.spawn().unwrap();
        source_spawn.yaw = 27.0;
        source_spawn.pitch = 11.0;
        original.set_spawn(source_spawn.clone()).unwrap();
        let with_data =
            |d: Compound| LevelData::from_root(String::new(), Compound::new().with("Data", d)).unwrap();
        let pack_override = original.data().clone().with(
            "DataPacks",
            Compound::new().with(
                "Enabled",
                List::String(vec!["vanilla".into(), "file/custom".into()]),
            ),
        );
        assert!(!only_vanilla_datapacks(&with_data(pack_override.clone())));
        let extra = stems.clone().with("custom:world", Compound::new());
        let mutated = source_gen.clone().with("dimensions", extra);
        assert!(
            canonical_noise(&with_data(
                original.data().clone().with("WorldGenSettings", mutated)
            ))
            .is_none()
        );
        let mut wrong_end = stems.get_compound("minecraft:the_end").unwrap().clone();
        wrong_end.insert("type", "custom:the_end");
        stems.insert("minecraft:the_end", wrong_end);
        let mutated = source_gen.clone().with("dimensions", stems);
        assert!(
            canonical_noise(&with_data(
                original.data().clone().with("WorldGenSettings", mutated)
            ))
            .is_none()
        );
        original.write_atomic(&vanilla.0.join(LEVEL_FILE)).unwrap();
        let original_bytes = fs::read(vanilla.0.join(LEVEL_FILE)).unwrap();
        let destination = server.0.join("imported");
        assert!(PersistentLevel::open_pregen(&server.0, name, GameMode::Survival).is_err());
        assert!(!server.0.join(WORLD_DIRECTORY).exists());
        for (dim, key, floor) in [
            (Dimension::Nether, "nether", "netherrack"),
            (Dimension::End, "end", "end_stone"),
        ] {
            let biome = if dim == Dimension::Nether {
                "nether_wastes"
            } else {
                "the_end"
            };
            let mut chunk = Chunk::new_in_dimension(
                ChunkPos::new(0, 0),
                0,
                256,
                morecore_data::biome_by_name(biome).unwrap(),
                dim,
            );
            chunk.set_block(3, 69, 3, BlockState::parse(floor).unwrap());
            chunk.set_block(4, 69, 3, BlockState::parse(floor).unwrap());
            chunk.set_block(4, 71, 3, BlockState::parse(floor).unwrap());
            if dim == Dimension::Nether {
                let state = BlockState::parse(floor).unwrap();
                chunk.set_block(15, 70, 5, state);
                chunk.set_block(0, 70, 5, state);
                chunk.set_block(0, 70, 6, state);
            }
            WorldDisk::open_in_dimension(&vanilla.0, dim)
                .unwrap()
                .save_chunk(&mut StoredChunk::new(chunk))
                .unwrap();
            let bad = server.0.join(format!("bad-{key}"));
            assert!(
                import_pregen_dimension(&vanilla.0, &bad, key, [4, 70, 3])
                    .unwrap_err()
                    .contains("clear feet/head")
            );
            assert!(!bad.join("morecore.toml").exists());
            assert!(!bad.join(managed_directory(dim)).join(OWNER_FILE).exists());
            let out = server.0.join(key);
            assert!(
                import_pregen_dimension(&vanilla.0, &out, key, [3, 70, 3])
                    .unwrap()
                    .contains("Imported 1")
            );
            assert!(!out.join("eula.txt").exists());
            assert!(!out.join(WORLD_DIRECTORY).exists());
            let managed = PersistentLevel::open_pregen_in_dimension(&out, dim).unwrap();
            assert_eq!(managed.level.spawn().unwrap().dimension.as_str(), dim.key());
            assert_eq!(managed.metadata().spawn, BlockPos::new(3, 70, 3));
            assert_eq!(managed.seed(), Some(-42));
            assert!(
                dimension_terrain_root(managed.world_root(), dim)
                    .join("region/r.0.0.mca")
                    .exists()
            );
            assert_eq!(
                managed.level.data().get_compound("WorldGenSettings"),
                Some(&source_gen)
            );
        }
        let nether_region = vanilla.0.join("DIM-1/region/r.0.0.mca");
        let nether_before = fs::read(&nether_region).unwrap();
        let gap = inspect_pregen_nether_gap(&vanilla.0, 1, 0, false).unwrap();
        assert!(
            gap.contains("absent; seed -42; verified saved neighbors 1/8"),
            "{gap}"
        );
        assert!(
            inspect_pregen_nether_gap(&vanilla.0, 0, 0, false)
                .unwrap()
                .contains(": present")
        );
        {
            use morecore_world::anvil::{Compression, RegionFile, RegionPos};
            let pos = morecore_types::ChunkPos::new(0, 0);
            let root = Compound::new()
                .with("DataVersion", Tag::Int(DATA_VERSION_1_21_11))
                .with("xPos", Tag::Int(0))
                .with("yPos", Tag::Int(0))
                .with("zPos", Tag::Int(0))
                .with("Status", Tag::String("minecraft:noise".into()));
            let mut raw = Vec::new();
            morecore_nbt::write_named(&mut raw, "", &root).unwrap();
            let mut region = RegionFile::open_for_update(&nether_region, RegionPos::from_chunk(pos)).unwrap();
            region
                .write_chunk(pos, Compression::Uncompressed, 1, &raw)
                .unwrap();
            drop(region);
            let partial = fs::read(&nether_region).unwrap();
            for (x, compare_scratch) in [(0, false), (1, true)] {
                assert_eq!(
                    inspect_pregen_nether_gap(&vanilla.0, x, 0, compare_scratch).unwrap_err(),
                    "Cannot verify Nether chunk 0 0: terrain is not fully generated"
                );
            }
            assert_eq!(fs::read(&nether_region).unwrap(), partial);
            assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
            fs::write(&nether_region, &nether_before).unwrap();
        }
        let cells = 16 * Dimension::Nether.height();
        assert!(
            gap.contains(&format!(
                "north=missing, west={}/{} air, east=missing, south=missing",
                cells - 1,
                cells
            )),
            "{gap}"
        );
        let other_side = inspect_pregen_nether_gap(&vanilla.0, -1, 0, false).unwrap();
        assert!(
            other_side.contains(&format!("east={}/{} air", cells - 2, cells)),
            "{other_side}"
        );
        let compared = inspect_pregen_nether_gap(&vanilla.0, 1, 0, true).unwrap();
        let counts = compared
            .split_once("Scratch-to-saved adjacent air/non-air differences: west=")
            .unwrap_or_else(|| panic!("{compared}"))
            .1;
        let (mismatch, suffix) = counts.split_once('/').unwrap();
        assert!((1..=cells).contains(&mismatch.parse::<u32>().unwrap()));
        assert!(suffix.starts_with(&format!("{cells}. Selected stages only;")));
        assert!(compared.contains("these counts do not validate a seam"));
        let sections = compared
            .split_once("Differences by 16-block height section (lowest first, 256 cells each): west=[")
            .unwrap_or_else(|| panic!("{compared}"))
            .1
            .split_once(']')
            .unwrap()
            .0
            .split(", ")
            .map(|value| value.parse::<u32>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(sections.len(), NETHER_GAP_SECTIONS);
        assert!(sections.iter().all(|&count| count <= 256));
        assert_eq!(sections.iter().sum::<u32>(), mismatch.parse::<u32>().unwrap());
        let present = inspect_pregen_nether_gap(&vanilla.0, 0, 0, true).unwrap();
        assert!(present.contains(": present") && !present.contains("Scratch"));
        let empty = inspect_pregen_nether_gap(&vanilla.0, 2, 0, true).unwrap();
        assert!(empty.contains("Scratch comparison skipped: no saved cardinal faces."));
        assert_eq!(fs::read(&nether_region).unwrap(), nether_before);
        assert!(!vanilla.0.join("DIM-1/region/r.-1.-1.mca").exists());
        assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
        let comparison_pos = ChunkPos::new(64, 0);
        let comparison_region = vanilla.0.join("DIM-1/region/r.2.0.mca");
        assert!(
            compare_pregen_nether_center(&vanilla.0, comparison_pos.x, comparison_pos.z)
                .unwrap_err()
                .contains("is absent")
        );
        assert!(!comparison_region.exists());
        let center =
            crate::offline_nether_batch::stage_selected_nether_stages_preview(-42, comparison_pos, 1)
                .unwrap()
                .center;
        let mut nether_disk = WorldDisk::open_in_dimension(&vanilla.0, Dimension::Nether).unwrap();
        nether_disk
            .save_chunk(&mut StoredChunk::new(center.clone()))
            .unwrap();
        let same_bytes = fs::read(&comparison_region).unwrap();
        let equal = compare_pregen_nether_center(&vanilla.0, comparison_pos.x, comparison_pos.z).unwrap();
        assert!(
            equal.contains("0/32768 different") && !equal.contains("First difference"),
            "{equal}"
        );
        let equal_biomes = compare_pregen_nether_center_with_options(
            &vanilla.0,
            comparison_pos.x,
            comparison_pos.z,
            None,
            true,
        )
        .unwrap();
        assert_eq!(
            equal_biomes.strip_prefix(&equal).unwrap(),
            "Nether biomes: 0/512 differing quart cells. Selected stages only; no vanilla parity claim.\n"
        );
        assert_eq!(fs::read(&comparison_region).unwrap(), same_bytes);
        {
            // External Anvil record at local slot zero, sampled across the
            // negative offset into the adjacent region by the gap diagnostic.
            let region_dir = comparison_region.parent().unwrap();
            let sidecar = region_dir.join("c.64.0.mcc");
            let mut external_region = same_bytes.clone();
            let loc = u32::from_be_bytes(external_region[..4].try_into().unwrap());
            let offset = ((loc >> 8) * 4096) as usize;
            let size = u32::from_be_bytes(external_region[offset..offset + 4].try_into().unwrap()) as usize;
            assert_eq!(external_region[offset + 4], 2);
            let encoded = external_region[offset + 5..offset + 4 + size].to_vec();
            external_region[offset..offset + 4].copy_from_slice(&1u32.to_be_bytes());
            external_region[offset + 4] |= 0x80;
            external_region[offset + 5..offset + 4 + size].fill(0);
            fs::write(&comparison_region, &external_region).unwrap();

            let compare = || compare_pregen_nether_center_with_options(&vanilla.0, 64, 0, None, true);
            let gap = || inspect_pregen_nether_gap(&vanilla.0, 63, 0, true);
            assert!(compare().unwrap_err().contains("Cannot read Nether center 64 0"));
            assert!(gap().unwrap_err().contains("Cannot verify Nether chunk 64 0"));
            assert!(!sidecar.exists());

            fs::write(&sidecar, &encoded).unwrap();
            assert_eq!(compare().unwrap(), equal_biomes);
            let report = gap().unwrap();
            assert!(report.contains("verified saved neighbors 1/8"));
            assert!(report.contains("Scratch-to-saved adjacent air/non-air differences: east="));
            assert_eq!(fs::read(&comparison_region).unwrap(), external_region);
            assert_eq!(fs::read(&sidecar).unwrap(), encoded);
            assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
            assert!(!region_dir.join("r.1.0.mca").exists());
            fs::remove_file(sidecar).unwrap();
            fs::write(&comparison_region, &same_bytes).unwrap();
        }
        let stone = BlockState::parse("minecraft:stone").unwrap();
        // Vanilla's Nether chunk envelope is taller than its generated block
        // range. Persist edits on either side of the diagnostic's upper boundary.
        let mut tall = nether_disk
            .load_chunk(comparison_pos, 0, 256, FlatSettings::default().biome)
            .unwrap()
            .unwrap();
        assert_ne!(center.block(15, 128, 15), stone);
        tall.chunk_mut().set_block(15, 128, 15, stone);
        nether_disk.save_chunk(&mut tall).unwrap();
        let upper_only_bytes = fs::read(&comparison_region).unwrap();
        assert_ne!(upper_only_bytes, same_bytes);
        let mut tall = nether_disk
            .load_chunk(comparison_pos, 0, 256, FlatSettings::default().biome)
            .unwrap()
            .unwrap();
        assert_eq!(tall.chunk().block(15, 128, 15), stone);
        assert_eq!(
            compare_pregen_nether_center(&vanilla.0, comparison_pos.x, comparison_pos.z).unwrap(),
            equal
        );
        assert_eq!(fs::read(&comparison_region).unwrap(), upper_only_bytes);
        let previous_top = center.block(15, 127, 15);
        assert_ne!(previous_top, stone);
        tall.chunk_mut().set_block(15, 127, 15, stone);
        nether_disk.save_chunk(&mut tall).unwrap();
        let boundary_bytes = fs::read(&comparison_region).unwrap();
        let boundary = compare_pregen_nether_center(&vanilla.0, comparison_pos.x, comparison_pos.z).unwrap();
        assert_eq!(
            boundary,
            format!(
                "Nether center 64 0: 1/32768 different block states at Y=0..127. First difference at 1039 127 15: saved minecraft:stone, scratch {previous_top}. Selected stages only; no vanilla parity claim. No files written.\n  1: saved minecraft:stone, scratch {previous_top}\nChanged cells by height section: Y=112..127=1\n"
            )
        );
        assert_eq!(fs::read(&comparison_region).unwrap(), boundary_bytes);
        tall.chunk_mut().set_block(15, 127, 15, previous_top);
        nether_disk.save_chunk(&mut tall).unwrap();
        assert_ne!(center.block(2, 60, 3), stone);
        // Keep the loaded document and its write revision when replacing a saved slot.
        let mut changed = nether_disk
            .load_chunk(comparison_pos, 0, 256, FlatSettings::default().biome)
            .unwrap()
            .unwrap();
        changed.chunk_mut().set_block(2, 60, 3, stone);
        changed.chunk_mut().set_block(15, 127, 15, stone);
        nether_disk.save_chunk(&mut changed).unwrap();
        let changed_bytes = fs::read(&comparison_region).unwrap();
        let different = compare_pregen_nether_center(&vanilla.0, comparison_pos.x, comparison_pos.z).unwrap();
        assert!(different.contains("2/32768 different"), "{different}");
        assert!(
            different
                .lines()
                .any(|line| line.contains(": saved minecraft:stone, scratch "))
        );
        assert!(different.ends_with("Changed cells by height section: Y=48..63=1 Y=112..127=1\n"));
        assert_eq!(equal.lines().count(), 1);
        assert!(
            compare_pregen_nether_center_with_section(Path::new(""), 0, 0, Some(8))
                .unwrap_err()
                .contains("height section")
        );

        assert!(
            different.contains("First difference at 1026 60 3: saved minecraft:stone"),
            "{different}"
        );
        assert_eq!(fs::read(&comparison_region).unwrap(), changed_bytes);
        assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
        let mut capped = nether_disk
            .load_chunk(comparison_pos, 0, 256, FlatSettings::default().biome)
            .unwrap()
            .unwrap();
        let dirt = BlockState::parse("minecraft:dirt").unwrap();
        let mut expected =
            String::from("Differing cells at Y=112..127: showing 16 of 19 (ordered Y, Z, X)\n");
        let replacements: Vec<_> = (0..18)
            .map(|index| {
                let x = index % 16;
                let z = index / 16;
                let original = center.block(x, 112, z);
                let replacement = if original == stone { dirt } else { stone };
                if index < 16 {
                    use std::fmt::Write;
                    writeln!(
                        expected,
                        "  {} 112 {z}: saved {replacement}, scratch {original}",
                        comparison_pos.x * 16 + x
                    )
                    .unwrap();
                }
                (x, z, replacement)
            })
            .collect();
        for (x, z, replacement) in replacements.into_iter().rev() {
            capped.chunk_mut().set_block(x, 112, z, replacement);
        }
        nether_disk.save_chunk(&mut capped).unwrap();
        let capped_bytes = fs::read(&comparison_region).unwrap();
        let summary = compare_pregen_nether_center(&vanilla.0, comparison_pos.x, comparison_pos.z).unwrap();
        assert!(summary.contains("20/32768 different"));
        assert!(!summary.contains("Differing cells at"));
        let section = |n| {
            compare_pregen_nether_center_with_section(&vanilla.0, comparison_pos.x, comparison_pos.z, Some(n))
                .unwrap()
        };
        assert_eq!(section(7).strip_prefix(&summary).unwrap(), expected);
        assert_eq!(
            section(0).strip_prefix(&summary).unwrap(),
            "Differing cells at Y=0..15: showing 0 of 0 (ordered Y, Z, X)\n"
        );
        assert_eq!(fs::read(&comparison_region).unwrap(), capped_bytes);
        assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
        let original_biome = center.biome(12, 124, 4);
        let id = |name| morecore_data::biome_by_name(name).unwrap();
        let other = if original_biome == id("crimson_forest") {
            id("nether_wastes")
        } else {
            id("crimson_forest")
        };
        capped.chunk_mut().set_biome(12, 124, 4, other);
        nether_disk.save_chunk(&mut capped).unwrap();
        let biome_bytes = fs::read(&comparison_region).unwrap();
        let sampled_biomes = compare_pregen_nether_center_with_options(
            &vanilla.0,
            comparison_pos.x,
            comparison_pos.z,
            Some(7),
            true,
        )
        .unwrap();
        assert!(sampled_biomes.ends_with(&format!(
            "Nether biomes: 1/512 differing quart cells. First at quart {} 31 {}: saved minecraft:{}, scratch minecraft:{}. Selected stages only; no vanilla parity claim.\n",
            comparison_pos.x * 4 + 3, comparison_pos.z * 4 + 1,
            morecore_data::BIOMES[usize::from(other)], morecore_data::BIOMES[usize::from(original_biome)],
        )));
        assert_eq!(fs::read(&comparison_region).unwrap(), biome_bytes);
        assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);

        fs::remove_file(comparison_region).unwrap();
        let invalid_region = vanilla.0.join("DIM-1/region/r.1.0.mca");
        fs::write(&invalid_region, b"invalid").unwrap();
        assert!(
            inspect_pregen_nether_gap(&vanilla.0, 32, 0, true)
                .unwrap_err()
                .contains("Cannot verify Nether chunk 32 0")
        );
        assert!(
            compare_pregen_nether_center(&vanilla.0, 32, 0)
                .unwrap_err()
                .contains("Cannot read Nether center 32 0")
        );
        let comparison_level_path = vanilla.0.join(LEVEL_FILE);
        let non_vanilla = with_data(pack_override);
        non_vanilla.write_atomic(&comparison_level_path).unwrap();
        let non_vanilla_bytes = fs::read(&comparison_level_path).unwrap();
        for biomes in [false, true] {
            assert_eq!(
                compare_pregen_nether_center_with_options(&vanilla.0, 32, 0, None, biomes).unwrap_err(),
                "Nether comparison requires vanilla datapacks and default feature flags."
            );
        }
        for compare_scratch in [false, true] {
            assert_eq!(
                inspect_pregen_nether_gap(&vanilla.0, 32, 0, compare_scratch).unwrap_err(),
                "Nether comparison requires vanilla datapacks and default feature flags."
            );
        }
        assert_eq!(fs::read(&comparison_level_path).unwrap(), non_vanilla_bytes);
        let non_default_flags = with_data(original.data().clone().with(
            "enabled_features",
            List::String(vec!["minecraft:vanilla".into(), "minecraft:experimental".into()]),
        ));
        non_default_flags.write_atomic(&comparison_level_path).unwrap();
        assert_eq!(
            compare_pregen_nether_center(&vanilla.0, 32, 0).unwrap_err(),
            "Nether comparison requires vanilla datapacks and default feature flags."
        );
        let non_default_bytes = fs::read(&comparison_level_path).unwrap();
        assert_eq!(
            inspect_pregen_nether_gap(&vanilla.0, 32, 0, true).unwrap_err(),
            "Nether comparison requires vanilla datapacks and default feature flags."
        );
        assert_eq!(fs::read(&comparison_level_path).unwrap(), non_default_bytes);
        fs::write(&comparison_level_path, &original_bytes).unwrap();
        assert_eq!(fs::read(&invalid_region).unwrap(), b"invalid");
        assert!(
            inspect_pregen_nether_gap(&vanilla.0, 31, 0, true)
                .unwrap_err()
                .contains("Cannot verify Nether chunk 32")
        );
        assert_eq!(fs::read(&invalid_region).unwrap(), b"invalid");
        assert_eq!(fs::read(&nether_region).unwrap(), nether_before);
        assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
        fs::remove_file(invalid_region).unwrap();
        assert!(import_flat_overworld(&vanilla.0, &destination).is_err());
        let mut disk = WorldDisk::open(&vanilla.0).unwrap();
        let mut chunk = Chunk::new(ChunkPos::new(0, 0), -64, 384, flat.biome);
        let stone = BlockState::parse("stone").unwrap();
        chunk.set_block(1, 4, 2, stone);
        chunk.set_block(3, 69, 3, stone);
        chunk.set_block(4, 69, 3, stone);
        chunk.set_block(4, 71, 3, stone);
        disk.save_chunk(&mut StoredChunk::new(chunk)).unwrap();
        let source_region = vanilla.0.join("region/r.0.0.mca");
        let source_bytes = fs::read(&source_region).unwrap();
        let editable = inspect_pregen_terrain_edit(&vanilla.0, "overworld", [1, 4, 2]).unwrap();
        assert!(editable.contains("terrain guard allows this cell"), "{editable}");
        let edge = inspect_pregen_terrain_edit(&vanilla.0, "overworld", [15, 4, 2]).unwrap();
        assert!(edge.contains("terrain guard allows this cell"), "{edge}");
        let absent = inspect_pregen_terrain_edit(&vanilla.0, "overworld", [16, 4, 2]).unwrap();
        assert!(absent.contains("read-only (no saved terrain)"), "{absent}");
        assert!(inspect_pregen_terrain_edit(&vanilla.0, "overworld", [16, -65, 2]).is_err());
        assert_eq!(fs::read(&source_region).unwrap(), source_bytes);
        let override_out = server.0.join("overworld-override");
        assert!(
            import_pregen_dimension(&vanilla.0, &override_out, "overworld", [3, 70, 3])
                .unwrap()
                .contains("Imported 1")
        );
        let override_opened = PersistentLevel::open_pregen(&override_out, name, GameMode::Survival).unwrap();
        let expected = LevelSpawn {
            position: BlockPos::new(3, 70, 3),
            ..source_spawn.clone()
        };
        let expected_angles = (expected.yaw, expected.pitch);
        assert_eq!(override_opened.level.spawn(), Some(expected));
        let imported_root = override_opened.world_root().to_owned();
        assert!(relocate_managed_pregen_spawn(&override_out, "overworld", [1, 5, 2], false).is_err());
        assert!(
            check_managed_pregen_spawn(&override_out, "overworld", false)
                .unwrap_err()
                .contains("session lock")
        );
        drop(override_opened);
        let level_file = imported_root.join(LEVEL_FILE);
        let spawn_file = imported_root.join("region/r.0.0.mca");
        let before_level = fs::read(&level_file).unwrap();
        let before_terrain = fs::read(&spawn_file).unwrap();
        for rejected in [[4, 70, 3], [32, 70, 3]] {
            assert!(relocate_managed_pregen_spawn(&override_out, "overworld", rejected, false).is_err());
            assert_eq!(fs::read(&level_file).unwrap(), before_level);
            assert!(!imported_root.join(SESSION_FILE).exists());
        }
        let relocated = relocate_managed_pregen_spawn(&override_out, "overworld", [1, 5, 2], false).unwrap();
        assert!(relocated.contains("updated to 1 5 2"), "{relocated}");
        let after = LevelData::read(&level_file).unwrap();
        let relocated_spawn = after.spawn().unwrap();
        assert_eq!(relocated_spawn.position, BlockPos::new(1, 5, 2));
        assert_eq!((relocated_spawn.yaw, relocated_spawn.pitch), expected_angles);
        assert_eq!(after.generation_seed(), Some(-42));
        let unchanged = fs::read(&level_file).unwrap();
        assert!(
            relocate_managed_pregen_spawn(&override_out, "overworld", [1, 5, 2], false)
                .unwrap()
                .contains("No terrain or metadata changed")
        );
        assert_eq!(fs::read(&level_file).unwrap(), unchanged);
        assert!(relocate_managed_pregen_spawn(&override_out, "overworld", [3, 70, 3], false).is_ok());
        assert_eq!(fs::read(&spawn_file).unwrap(), before_terrain);
        assert!(!imported_root.join(SESSION_FILE).exists());
        let changed = check_managed_pregen_spawn_with_observation(&override_out, "overworld", false, || {
            relocate_managed_pregen_spawn(&override_out, "overworld", [1, 5, 2], false).map(|_| ())
        });
        assert!(changed.unwrap_err().contains("level.dat changed while checking"));
        assert!(!imported_root.join(SESSION_FILE).exists());
        assert_eq!(fs::read(&spawn_file).unwrap(), before_terrain);
        assert!(relocate_managed_pregen_spawn(&override_out, "overworld", [3, 70, 3], false).is_ok());
        let preflight = check_managed_pregen_spawn(&override_out, "overworld", false).unwrap();
        assert!(
            preflight.contains("3 70 3") && preflight.contains("landing passed"),
            "{preflight}"
        );
        assert!(!imported_root.join(SESSION_FILE).exists());
        {
            use crate::config::{core::CoreFile, properties::Properties};
            let mut config = crate::config::ServerConfig::from_parts(
                &override_out,
                &Properties::default(),
                &CoreFile::default(),
            )
            .unwrap();
            config.pregen_only = true;
            config.persistent_world = true;
            config.multiworld = false;
            config.dimension = Dimension::Overworld;
            let open_runtime = || {
                super::super::WorldRuntime::open(&config, Dimension::Overworld, Some(&override_out), false)
            };
            drop(open_runtime().unwrap());
            let mut owned_disk = WorldDisk::open(&imported_root).unwrap();
            owned_disk
                .save_chunk(&mut StoredChunk::new(Chunk::new(
                    ChunkPos::new(64, 0),
                    -64,
                    384,
                    flat.biome,
                )))
                .unwrap();
            let spawn_file = imported_root.join("region/r.0.0.mca");
            let other_file = imported_root.join("region/r.2.0.mca");
            let before = fs::read(&spawn_file).unwrap();
            let other_before = fs::read(&other_file).unwrap();
            let parked = imported_root.join("parked-spawn.mca");
            fs::rename(&spawn_file, &parked).unwrap();
            assert!(
                check_managed_pregen_spawn(&override_out, "overworld", false)
                    .unwrap_err()
                    .contains("managed spawn chunk")
            );
            assert!(!imported_root.join(SESSION_FILE).exists());
            let error = match open_runtime() {
                Ok(_) => panic!("missing pregen-only Overworld spawn accepted"),
                Err(error) => error,
            };
            assert!(
                error.contains("imported spawn chunk")
                    && error.contains("is missing for minecraft:overworld"),
                "{error}"
            );
            assert!(!spawn_file.exists());
            assert_eq!(fs::read(&other_file).unwrap(), other_before);
            fs::rename(&parked, &spawn_file).unwrap();
            drop(open_runtime().unwrap());
            assert_eq!(fs::read(&spawn_file).unwrap(), before);
            assert_eq!(fs::read(&other_file).unwrap(), other_before);
        }
        for (dir, coords, reason) in [
            ("overworld-obstructed", [4, 70, 3], "clear feet/head"),
            ("overworld-absent", [32, 70, 3], "not in a fully generated chunk"),
        ] {
            let rejected = server.0.join(dir);
            assert!(
                import_pregen_dimension(&vanilla.0, &rejected, "overworld", coords)
                    .unwrap_err()
                    .contains(reason)
            );
            assert!(!rejected.join("morecore.toml").exists());
            assert!(!rejected.join(WORLD_DIRECTORY).join(OWNER_FILE).exists());
        }
        assert_eq!(fs::read(&source_region).unwrap(), source_bytes);
        assert!(
            import_pregen_overworld(&vanilla.0, &destination)
                .unwrap()
                .contains("Imported 1")
        );
        assert!(!destination.join("eula.txt").exists());
        assert!(
            fs::read_to_string(destination.join("morecore.toml"))
                .unwrap()
                .contains("generator = \"pregen-only\"")
        );
        assert_eq!(fs::read(vanilla.0.join(LEVEL_FILE)).unwrap(), original_bytes);
        assert!(matches!(
            PersistentLevel::open(&destination, &flat, name, GameMode::Survival),
            Err(PersistentLevelError::Unowned(
                "pregen-only terrain cannot be opened with flat generation"
            ))
        ));
        let mut core: crate::config::core::CoreFile =
            toml::from_str(&fs::read_to_string(destination.join("morecore.toml")).unwrap()).unwrap();
        for (enabled, expected) in [(false, None), (true, Some((3, true)))] {
            core.world.use_imported_difficulty = enabled;
            let config = crate::config::ServerConfig::from_parts(
                &destination,
                &crate::config::properties::Properties::default(),
                &core,
            )
            .unwrap();
            let (runtime, _) =
                super::super::WorldRuntime::open(&config, Dimension::Overworld, Some(&destination), false)
                    .unwrap();
            assert_eq!(runtime.imported_difficulty, expected);
        }
        let mut opened = PersistentLevel::open_pregen(&destination, name, GameMode::Survival).unwrap();
        assert_eq!(opened.native_difficulty(), Some((3, true)));
        assert_eq!(opened.level.spawn(), Some(source_spawn));
        assert_eq!(
            opened.level.data().get_compound("WorldGenSettings"),
            Some(&source_gen)
        );
        let mut metadata = opened.metadata();
        metadata.age += 5;
        opened.save(metadata).unwrap();
        drop(opened);
        let reopened = PersistentLevel::open_pregen(&destination, name, GameMode::Survival).unwrap();
        assert_eq!(reopened.metadata(), metadata);
        assert_eq!(
            reopened.level.data().get_compound("WorldGenSettings"),
            Some(&source_gen)
        );
        for settings in ["minecraft:large_biomes", "minecraft:amplified"] {
            let mut preset_worldgen = source_gen.clone();
            let mut dims = preset_worldgen.get_compound("dimensions").unwrap().clone();
            let mut overworld = dims.get_compound("minecraft:overworld").unwrap().clone();
            let mut generator = overworld.get_compound("generator").unwrap().clone();
            generator.insert("settings", settings);
            overworld.insert("generator", generator);
            dims.insert("minecraft:overworld", overworld);
            preset_worldgen.insert("dimensions", dims);
            let variant = with_data(
                original
                    .data()
                    .clone()
                    .with("WorldGenSettings", preset_worldgen.clone()),
            );
            check_pregen_source_level(&variant).unwrap();
            let level_path = vanilla.0.join(LEVEL_FILE);
            variant.write_atomic(&level_path).unwrap();
            let bytes = fs::read(&level_path).unwrap();

            let variant_dest = server.0.join(settings.strip_prefix("minecraft:").unwrap());
            assert!(
                import_pregen_overworld(&vanilla.0, &variant_dest)
                    .unwrap()
                    .contains("Imported 1")
            );
            let managed = PersistentLevel::open_pregen(&variant_dest, name, GameMode::Survival).unwrap();
            assert_eq!(
                managed.level.data().get_compound("WorldGenSettings"),
                Some(&preset_worldgen)
            );
            assert_eq!(managed.seed(), Some(-42));
            assert_eq!(
                fs::read(managed.world_root().join("region/r.0.0.mca")).unwrap(),
                source_bytes
            );
            assert_eq!(fs::read(&source_region).unwrap(), source_bytes);
            assert_eq!(fs::read(&level_path).unwrap(), bytes);
            fs::write(&level_path, &original_bytes).unwrap();
        }
        let mut fixed = source_gen.clone();
        let mut dimensions = fixed.get_compound("dimensions").unwrap().clone();
        let mut overworld = dimensions.get_compound("minecraft:overworld").unwrap().clone();
        let mut generator = overworld.get_compound("generator").unwrap().clone();
        generator.insert(
            "biome_source",
            Compound::new()
                .with("type", "minecraft:fixed")
                .with("biome", "minecraft:desert"),
        );
        overworld.insert("generator", generator);
        dimensions.insert("minecraft:overworld", overworld);
        fixed.insert("dimensions", dimensions);
        let variant = with_data(original.data().clone().with("WorldGenSettings", fixed.clone()));
        let level_path = vanilla.0.join(LEVEL_FILE);
        variant.write_atomic(&level_path).unwrap();
        let source_level_bytes = fs::read(&level_path).unwrap();
        let variant_dest = server.0.join("fixed-desert");
        import_pregen_overworld(&vanilla.0, &variant_dest).unwrap();
        let config = crate::config::ServerConfig::from_parts(
            &variant_dest,
            &crate::config::properties::Properties::default(),
            &toml::from_str(&fs::read_to_string(variant_dest.join("morecore.toml")).unwrap()).unwrap(),
        )
        .unwrap();
        assert!(config.pregen_only);
        let (opened, _) =
            super::super::WorldRuntime::open(&config, Dimension::Overworld, Some(&variant_dest), false)
                .unwrap();
        let desert = morecore_data::biome_by_name("desert").unwrap();
        assert_eq!(opened.info.default_biome(), desert);
        drop(opened);
        let managed = PersistentLevel::open_pregen(&variant_dest, name, GameMode::Survival).unwrap();
        assert_eq!(
            managed.level.data().get_compound("WorldGenSettings"),
            Some(&fixed)
        );
        assert_eq!(
            fs::read(managed.world_root().join("region/r.0.0.mca")).unwrap(),
            source_bytes
        );
        let metadata = managed.metadata();
        let fixed_marker = managed.level.data().get(META_TAG).unwrap().clone();
        let fixed_root = managed.world_root().to_owned();
        drop(managed);
        let fixed_region = fixed_root.join("region/r.0.0.mca");
        let pos = ChunkPos::new(0, 0);
        let mut copied = WorldDisk::open(&fixed_root).unwrap();
        let terrain = copied.load_chunk(pos, -64, 384, desert).unwrap().unwrap();
        // The explicit source palette survives even though the fallback is now desert.
        assert_eq!(terrain.chunk().biome(3, 69, 3), flat.biome);
        drop(copied);

        // Prepare an older-style missing palette only in the disposable managed
        // copy. Its adjacent section retains the explicit source palette.
        {
            use crate::game::world_disk::{deflate, inflate};
            use morecore_nbt::{ReadLimits, read_named, write_named};
            use morecore_world::anvil::{ChunkPayload, Compression, RegionFile, RegionPos};
            let mut region = RegionFile::open_for_update(&fixed_region, RegionPos::from_chunk(pos)).unwrap();
            let record = region.read_chunk(pos).unwrap().unwrap();
            let ChunkPayload::Inline(encoded) = record.payload else {
                panic!("fixture requires inline terrain")
            };
            let raw = inflate(record.compression, encoded).unwrap();
            let (name, mut root) = read_named(&mut raw.as_slice(), ReadLimits::trusted()).unwrap();
            let Some(Tag::List(List::Compound(sections))) = root.get_mut("sections") else {
                panic!("fixture requires sections");
            };
            let section = sections
                .iter_mut()
                .find(|tag| tag.get("Y") == Some(&Tag::Byte(4)))
                .unwrap();
            assert!(section.remove("biomes").is_some());
            let mut legacy = Vec::new();
            write_named(&mut legacy, &name, &root).unwrap();
            region
                .write_chunk(
                    pos,
                    Compression::Zlib,
                    record.timestamp,
                    &deflate(pos, &legacy).unwrap(),
                )
                .unwrap();
        }
        let sparse = fs::read(&fixed_region).unwrap();
        let mut managed = PersistentLevel::open_pregen(&variant_dest, name, GameMode::Survival).unwrap();
        let fallback = managed.fixed_pregen_biome().unwrap();
        assert_eq!(fallback, desert);
        let mut copied = WorldDisk::open(managed.world_root()).unwrap();
        let mut terrain = copied.load_chunk(pos, -64, 384, fallback).unwrap().unwrap();
        assert_eq!(terrain.chunk().biome(3, 69, 3), desert);
        assert_eq!(terrain.chunk().biome(3, 60, 3), flat.biome);
        copied.save_chunk(&mut terrain).unwrap();
        assert_eq!(fs::read(&fixed_region).unwrap(), sparse);
        let edit = BlockPos::new(2, 70, 2);
        assert_eq!(terrain.edit_block(edit, stone), Some(BlockState::AIR));
        copied.save_chunk(&mut terrain).unwrap();
        managed
            .save(WorldMetadata {
                day_time: metadata.day_time + 1,
                ..metadata
            })
            .unwrap();
        drop(copied);
        drop(managed);

        let reopened = PersistentLevel::open_pregen(&variant_dest, name, GameMode::Survival).unwrap();
        assert_eq!(reopened.metadata().day_time, metadata.day_time + 1);
        assert_eq!(reopened.fixed_pregen_biome(), Some(desert));
        assert_eq!(
            reopened.level.data().get_compound("WorldGenSettings"),
            Some(&fixed)
        );
        assert_eq!(reopened.level.data().get(META_TAG), Some(&fixed_marker));
        let mut copied = WorldDisk::open(reopened.world_root()).unwrap();
        let terrain = copied.load_chunk(pos, -64, 384, desert).unwrap().unwrap();
        assert_eq!(terrain.chunk().biome(3, 69, 3), desert);
        assert_eq!(terrain.chunk().biome(3, 60, 3), flat.biome);
        assert_eq!(terrain.chunk().block(edit.x, edit.y, edit.z), stone);
        assert_eq!(fs::read(&level_path).unwrap(), source_level_bytes);
        assert_eq!(fs::read(&source_region).unwrap(), source_bytes);
        drop(copied);
        drop(reopened);
        fs::write(&level_path, &original_bytes).unwrap();

        let grouped = server.0.join("grouped");
        assert!(
            import_pregen_group(&vanilla.0, &grouped, [3, 70, 3], [3, 70, 3])
                .unwrap()
                .contains("Imported grouped")
        );
        assert!(!grouped.join("eula.txt").exists());
        assert!(!grouped.join(".pregen-import-staging").exists());
        let root = open_pregen_group(&grouped).unwrap();
        assert!(multiworld_root(&grouped).is_err());
        for dim in Dimension::ALL {
            let report = check_managed_pregen_spawn(&grouped, dim.key(), true).unwrap();
            assert!(
                report.contains(dim.key()) && report.contains("saved terrain present"),
                "{report}"
            );
            let member = PersistentLevel::open_pregen_in_dimension(&root, dim).unwrap();
            assert_eq!(member.level.spawn().unwrap().dimension.as_str(), dim.key());
            let member_root = member.world_root().to_owned();
            drop(member);
            let marker = member_root.join("morecore-chest-transfer.pending");
            fs::write(&marker, b"pending from earlier owner").unwrap();
            assert!(matches!(
                PersistentLevel::open_pregen_in_dimension(&root, dim),
                Err(PersistentLevelError::PendingChestJournal { root: found }) if found == member_root
            ));
            assert_eq!(fs::read(&marker).unwrap(), b"pending from earlier owner");
            assert!(!member_root.join(SESSION_FILE).exists());
            let lease = OfflineWorldLease::acquire(&member_root, dim).unwrap();
            assert_eq!(lease.dimension(), dim);
            assert!(member_root.join(SESSION_FILE).is_file());
            drop(lease);
            assert!(!member_root.join(SESSION_FILE).exists());
            fs::remove_file(marker).unwrap();
            assert!(PersistentLevel::open_pregen_in_dimension(&root, dim).is_ok());
        }
        let mislabeled = root.join(managed_directory(Dimension::End)).join(OWNER_FILE);
        fs::write(&mislabeled, "00000000000000000000000000000000").unwrap();
        assert!(open_pregen_group(&grouped).is_err());
        let partial = server.0.join("partial-grouped");
        assert!(
            import_pregen_group(&vanilla.0, &partial, [3, 70, 3], [4, 70, 3])
                .unwrap_err()
                .contains("clear feet/head")
        );
        assert!(
            !partial.exists(),
            "a blocked explicit spawn must fail before creating the destination or staging worlds"
        );
        assert!(open_pregen_group(&partial).is_err());

        // Change just the selected owned source slot to its external Anvil layout.
        // The encoded full chunk image is kept verbatim in the sidecar.
        let dim = Dimension::End;
        let region_dir = dimension_terrain_root(&vanilla.0, dim).join("region");
        let region_path = region_dir.join("r.0.0.mca");
        let sidecar = region_dir.join("c.0.0.mcc");
        let mut bytes = fs::read(&region_path).unwrap();
        let loc = u32::from_be_bytes(bytes[..4].try_into().unwrap());
        let offset = ((loc >> 8) * 4096) as usize;
        let size = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        assert_eq!(bytes[offset + 4], 2);
        let encoded = bytes[offset + 5..offset + 4 + size].to_vec();
        bytes[offset..offset + 4].copy_from_slice(&1u32.to_be_bytes());
        bytes[offset + 4] |= 0x80;
        bytes[offset + 5..offset + 4 + size].fill(0);
        fs::write(&region_path, &bytes).unwrap();

        let missing = server.0.join("missing-sidecar");
        assert!(
            import_pregen_dimension(&vanilla.0, &missing, "end", [3, 70, 3])
                .unwrap_err()
                .contains("missing referenced external terrain sidecar")
        );
        assert!(!missing.join("morecore.toml").exists());

        fs::write(&sidecar, &encoded).unwrap();
        let stray = region_dir.join("c.1.0.mcc");
        fs::write(&stray, &encoded).unwrap();
        let orphan = server.0.join("orphan-sidecar");
        assert!(
            import_pregen_dimension(&vanilla.0, &orphan, "end", [3, 70, 3])
                .unwrap_err()
                .contains("unreferenced external terrain sidecar")
        );
        assert!(!orphan.join("morecore.toml").exists());
        fs::remove_file(stray).unwrap();

        let accepted = server.0.join("external-end");
        import_pregen_dimension(&vanilla.0, &accepted, "end", [3, 70, 3]).unwrap();
        let managed = PersistentLevel::open_pregen_in_dimension(&accepted, dim).unwrap();
        let saved_dir = dimension_terrain_root(managed.world_root(), dim).join("region");
        assert_eq!(fs::read(saved_dir.join("r.0.0.mca")).unwrap(), bytes);
        assert_eq!(fs::read(saved_dir.join("c.0.0.mcc")).unwrap(), encoded);
        let mut disk = WorldDisk::open_in_dimension(managed.world_root(), dim).unwrap();
        let mut chunk = disk
            .load_chunk(
                ChunkPos::new(0, 0),
                dim.min_y(),
                dim.height(),
                morecore_data::biome_by_name("the_end").unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            chunk.chunk().block(3, 69, 3),
            BlockState::parse("end_stone").unwrap()
        );
        assert_eq!(chunk.edit_block(BlockPos::new(3, 69, 3), BlockState::AIR), None);
        assert!(disk.save_chunk(&mut chunk).is_err());
        assert_eq!(fs::read(region_path).unwrap(), bytes);
        assert_eq!(fs::read(sidecar).unwrap(), encoded);
    }

    #[test]
    fn legacy_flat_record_normalization_preserves_exact_section_positions() {
        use morecore_types::ChunkPos;

        let pos = ChunkPos::new(-6, -4);
        let mut sections: Vec<_> = (-4..20)
            .rev()
            .map(|y| {
                let tag = if y == 0 { Tag::Byte(0) } else { Tag::Int(y) };
                Compound::new()
                    .with("Y", tag)
                    .with("block_states", Compound::new())
                    .with("biomes", Compound::new())
                    .with("untouched", y * 3)
            })
            .collect();
        let upgraded = |sections: Vec<Compound>| {
            Compound::new()
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("xPos", pos.x)
                .with("zPos", pos.z)
                .with("Status", "minecraft:full")
                .with(
                    "blending_data",
                    Compound::new()
                        .with("min_section", -4_i32)
                        .with("max_section", 20_i32),
                )
                .with("sections", List::Compound(sections))
        };
        let encode = |root: &Compound| {
            let mut raw = Vec::new();
            morecore_nbt::write_named(&mut raw, "", root).unwrap();
            raw
        };
        let raw = encode(&upgraded(sections.clone()));
        let Some(Cow::Owned(normalized)) = canonical_import_record(&raw, pos, true).unwrap() else {
            panic!("official upgrade shape should be rewritten");
        };
        let (_, document) = morecore_nbt::read_named(&mut normalized.as_slice(), Default::default()).unwrap();
        assert_eq!(document.get("yPos"), Some(&Tag::Int(-4)));
        let Some(Tag::List(List::Compound(entries))) = document.get("sections") else {
            panic!("missing normalized sections");
        };
        for (entry, y) in entries.iter().zip((-4..20).rev()) {
            assert_eq!(entry.get("Y"), Some(&Tag::Byte(y as i8)));
            assert_eq!(entry.get("untouched"), Some(&Tag::Int(y * 3)));
        }
        assert!(canonical_import_record(&raw, pos, false).is_err());
        assert!(canonical_import_record(&raw, ChunkPos::new(0, 0), true).is_err());
        assert!(
            canonical_import_record(
                &encode(&upgraded(sections.clone()).with("yPos", -3_i32)),
                pos,
                true
            )
            .is_err()
        );
        assert!(
            canonical_import_record(
                &encode(&upgraded(sections.clone()).with("yPos", -4_i8)),
                pos,
                true
            )
            .is_err()
        );
        assert!(
            canonical_import_record(
                &encode(&upgraded(sections.clone()).with("below_zero_retrogen", Compound::new())),
                pos,
                true
            )
            .is_err()
        );
        let mut without_bounds = upgraded(sections.clone());
        without_bounds.remove("blending_data");
        assert!(canonical_import_record(&encode(&without_bounds), pos, true).is_err());
        let mut missing_states = sections.clone();
        missing_states[0].remove("block_states");
        assert!(canonical_import_record(&encode(&upgraded(missing_states)), pos, true).is_err());
        sections[0].insert("Y", 18_i32); // Duplicate.
        assert!(canonical_import_record(&encode(&upgraded(sections.clone())), pos, true).is_err());
        sections[0].insert("Y", 20_i32); // Outside bounds.
        assert!(canonical_import_record(&encode(&upgraded(sections.clone())), pos, true).is_err());
        sections.remove(0); // Incomplete.
        assert!(canonical_import_record(&encode(&upgraded(sections)), pos, true).is_err());
    }

    #[test]
    fn recognized_proto_record_is_removed_only_from_the_copy() {
        use morecore_types::ChunkPos;
        use morecore_world::anvil::{Compression, RegionFile, RegionPos};

        let f = Fixture::new();
        let pos = ChunkPos::new(1, 0);
        let mut root = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("xPos", pos.x)
            .with("zPos", pos.z)
            .with("yPos", -4i32)
            .with("Status", "minecraft:features");
        let encode = |root: &Compound| {
            let mut raw = Vec::new();
            morecore_nbt::write_named(&mut raw, "", root).unwrap();
            raw
        };
        let raw = encode(&root);
        assert!(matches!(canonical_import_record(&raw, pos, true), Ok(None)));
        let duplicate = [
            &raw[..raw.len() - 1],
            b"\x03\x00\x04Test\x00\x00\x00\x01\x03\x00\x04Test\x00\x00\x00\x02\x00",
        ]
        .concat();
        assert!(
            canonical_import_record(&duplicate, pos, true)
                .unwrap_err()
                .contains("duplicate keys")
        );
        assert!(canonical_import_record(&raw, ChunkPos::new(0, 0), true).is_err());
        let mut trailing = raw.clone();
        trailing.push(0);
        assert!(canonical_import_record(&trailing, pos, true).is_err());
        root.insert("Status", "unknown");
        assert!(canonical_import_record(&encode(&root), pos, true).is_err());
        root.insert("Status", "minecraft:features");
        root.insert("DataVersion", DATA_VERSION_1_21_11 - 1);
        assert!(canonical_import_record(&encode(&root), pos, true).is_err());

        let region_pos = RegionPos { x: 0, z: 0 };
        let from = f.0.join("original.mca");
        let filtered = f.0.join("copy.mca");
        let mut source = RegionFile::open_or_create(&from, region_pos).unwrap();
        source
            .write_chunk(pos, Compression::Uncompressed, 1, &raw)
            .unwrap();
        fs::copy(&from, &filtered).unwrap();
        erase_proto_slots(&filtered, &[1]).unwrap();
        let mut reopened = RegionFile::open(&filtered, region_pos).unwrap();
        assert!(reopened.read_chunk(pos).unwrap().is_none());
        assert!(source.read_chunk(pos).unwrap().is_some());
        assert!(
            RegionFile::open(&from, region_pos)
                .unwrap()
                .read_chunk(pos)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn proto_filter_checks_all_slots_before_any_write_and_only_changes_selected_headers() {
        let f = Fixture::new();
        let archive = f.0.join("copy.mca");
        let bytes = (0..12_288)
            .map(|offset| ((offset % 255) + 1) as u8)
            .collect::<Vec<_>>();
        fs::write(&archive, &bytes).unwrap();
        for bad in [&[2, 1024][..], &[2, 1], &[2, 2]] {
            let error = erase_proto_slots(&archive, bad).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(fs::read(&archive).unwrap(), bytes);
        }
        let truncated = f.0.join("truncated.mca");
        fs::write(&truncated, &bytes[..8191]).unwrap();
        assert_eq!(
            erase_proto_slots(&truncated, &[0]).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(fs::read(&truncated).unwrap(), bytes[..8191]);
        erase_proto_slots(&archive, &[0, 511, 1023]).unwrap();
        let mut expected = bytes;
        for start in [0, 2044, 4092, 4096, 6140, 8188] {
            expected[start..start + 4].fill(0);
        }
        assert_eq!(fs::read(&archive).unwrap(), expected);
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
    fn grouped_root_retries_unconfirmed_marker_durability_without_rewriting() {
        let f = Fixture::new();
        let parent = f.0.canonicalize().unwrap();
        let root = parent.join(MULTIWORLD_DIRECTORY);
        let marker = root.join(MULTIWORLD_MARKER);
        let mut paths = Vec::new();
        let error = multiworld_root_with_fence(&parent, |directory| {
            assert_eq!(fs::read(&marker)?, MULTIWORLD_SIGNATURE);
            paths.push(directory.to_owned());
            if directory == parent {
                Err(io::Error::other("fixture parent fence failure"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert!(matches!(
            error,
            PersistentLevelError::MultiworldUnconfirmed { path, source }
                if path == parent && source.to_string() == "fixture parent fence failure"
        ));
        assert_eq!(paths, [root.clone(), parent.clone()]);
        let modified = fs::metadata(&marker).unwrap().modified().unwrap();
        paths.clear();
        let recovered = multiworld_root_with_fence(&parent, |directory| {
            paths.push(directory.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(recovered, root);
        assert_eq!(paths, [root, parent]);
        assert_eq!(fs::read(&marker).unwrap(), MULTIWORLD_SIGNATURE);
        assert_eq!(fs::metadata(marker).unwrap().modified().unwrap(), modified);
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
    fn clock_checkpoint_preserves_exact_unmodified_spawn_and_mode_tags() {
        let spawn = Compound::new()
            .with("dimension", "minecraft:overworld")
            .with("pos", Tag::List(List::Int(vec![0, 4, 0])))
            .with("yaw", 45.0f64)
            .with("pitch", -0.0f32)
            .with("CustomSpawn", 91i32);
        let data = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("spawn", spawn.clone())
            .with("GameType", 1i16)
            .with("Time", 6_000i64);
        let level = LevelData::from_root("Owned".into(), Compound::new().with("Data", data)).unwrap();
        let previous = WorldMetadata {
            spawn: BlockPos::new(0, 4, 0),
            age: 6_000,
            day_time: 6_000,
            game_mode: GameMode::Creative,
        };
        let next = updated_metadata(
            &level,
            previous,
            WorldMetadata {
                age: 6_001,
                ..previous
            },
        )
        .unwrap();
        let reopened = LevelData::decode_gzip(&next.encode_gzip().unwrap()).unwrap();
        assert_eq!(reopened.time(), Some(6_001));
        assert_eq!(reopened.day_time(), Some(6_000));
        assert_eq!(reopened.data().get_compound("spawn"), Some(&spawn));
        assert_eq!(reopened.spawn().unwrap().pitch.to_bits(), (-0.0f32).to_bits());
        assert_eq!(reopened.data().get("GameType"), Some(&Tag::Short(1)));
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
    fn managed_session_reopen_retains_seed_but_not_test_generation() {
        let f = Fixture::new();
        let initial = f.open().unwrap();
        let root = initial.world_root().to_owned();
        drop(initial);

        let path = root.join(LEVEL_FILE);
        let mut data = LevelData::read(&path).unwrap();
        data.set_imported_generation_seed(42).unwrap();
        data.write_atomic(&path).unwrap();

        let first = f.open().unwrap();
        let generation = first._session.generation;
        assert_eq!(first.seed(), Some(42));
        assert!(matches!(f.open(), Err(PersistentLevelError::Locked)));
        assert_eq!(first._session.generation, generation);
        drop(first);

        let next = f.open().unwrap();
        assert_eq!(next.world_root(), root.as_path());
        assert_eq!(next.seed(), Some(42));
        assert_ne!(next._session.generation, generation);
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

    #[cfg(unix)]
    #[test]
    fn session_rejects_and_keeps_a_byte_identical_replacement_lock() {
        let f = Fixture::new();
        let lease = WorldSession::acquire(&f.0).unwrap();
        let lock = f.0.join(SESSION_FILE);
        let token = fs::read(&lock).unwrap();
        let replacement = f.0.join("replacement.lock");
        fs::write(&replacement, &token).unwrap();
        lease.verify().unwrap();
        fs::rename(&replacement, &lock).unwrap();
        assert!(matches!(lease.verify(), Err(PersistentLevelError::LostSession)));
        drop(lease);
        assert_eq!(fs::read(&lock).unwrap(), token);
    }

    #[cfg(unix)]
    #[test]
    fn checkpoint_rejects_replacement_root_even_if_original_lock_is_moved() {
        let f = Fixture::new();
        let mut world = f.open().unwrap();
        let root = world.world_root().to_owned();
        let detached = f.0.join("detached");
        fs::rename(&root, &detached).unwrap();
        fs::create_dir(&root).unwrap();
        for name in [OWNER_FILE, LEVEL_FILE] {
            fs::copy(detached.join(name), root.join(name)).unwrap();
        }
        let lock = root.join(SESSION_FILE);
        fs::rename(detached.join(SESSION_FILE), &lock).unwrap();
        let token = fs::read(&lock).unwrap();
        let before = fs::read(root.join(LEVEL_FILE)).unwrap();
        let mut changed = world.metadata();
        changed.day_time += 1;
        assert!(matches!(
            world.save(changed),
            Err(PersistentLevelError::LostSession)
        ));
        drop(world);
        assert_eq!(fs::read(lock).unwrap(), token);
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), before);
        assert_eq!(fs::read(detached.join(LEVEL_FILE)).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn offline_recovery_lease_rejects_replaced_session_without_touching_level() {
        let f = Fixture::new();
        let world = f.open().unwrap();
        let root = world.world_root().to_owned();
        drop(world);
        let lease = OfflineWorldLease::acquire(&root, Dimension::Overworld).unwrap();
        lease.verify().unwrap();
        let lock = root.join(SESSION_FILE);
        let token = fs::read(&lock).unwrap();
        let replacement = root.join("new.lock");
        fs::write(&replacement, &token).unwrap();
        fs::rename(replacement, &lock).unwrap();
        let before = fs::read(root.join(LEVEL_FILE)).unwrap();
        assert!(matches!(lease.verify(), Err(PersistentLevelError::LostSession)));
        drop(lease);
        assert_eq!(fs::read(lock).unwrap(), token);
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), before);
    }

    #[test]
    fn session_acquisition_refuses_unconfirmed_directory_fence_and_allows_retry() {
        let f = Fixture::new();
        let lock = f.0.join(SESSION_FILE);
        let result = WorldSession::acquire_with_fence(&f.0, |directory| {
            assert_eq!(directory, f.0.as_path());
            assert!(!fs::read(&lock)?.is_empty());
            assert!(matches!(
                WorldSession::acquire_with_fence(directory, |_| panic!("second owner reached fence")),
                Err(PersistentLevelError::Locked)
            ));
            Err(io::Error::other("fixture session fence failure"))
        });
        assert!(matches!(
            result,
            Err(PersistentLevelError::Io(error)) if error.to_string() == "fixture session fence failure"
        ));
        assert!(!lock.exists());
        let next = WorldSession::acquire(&f.0).unwrap();
        next.verify().unwrap();
        drop(next);
        assert!(!lock.exists());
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
    fn managed_startup_refuses_any_pending_chest_marker_and_releases_session() {
        let f = Fixture::new();
        let world = f.open().unwrap();
        let root = world.world_root().to_owned();
        drop(world);
        let original_level = fs::read(root.join(LEVEL_FILE)).unwrap();
        let original_owner = fs::read(root.join(OWNER_FILE)).unwrap();
        let marker = root.join("morecore-chest-transfer.pending");
        for raw in [b"".as_slice(), b"broken pending bytes"] {
            fs::write(&marker, raw).unwrap();
            assert!(
                matches!(f.open(), Err(PersistentLevelError::PendingChestJournal { root: found }) if found == root)
            );
            assert_eq!(fs::read(&marker).unwrap(), raw);
            assert!(!root.join(SESSION_FILE).exists());
        }
        fs::remove_file(&marker).unwrap();
        fs::create_dir(&marker).unwrap();
        assert!(matches!(
            f.open(),
            Err(PersistentLevelError::ChestJournalCheck { .. })
        ));
        assert!(marker.is_dir());
        assert!(!root.join(SESSION_FILE).exists());
        fs::remove_dir(&marker).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join(LEVEL_FILE), &marker).unwrap();
            assert!(matches!(
                f.open(),
                Err(PersistentLevelError::ChestJournalCheck { .. })
            ));
            assert!(fs::symlink_metadata(&marker).unwrap().is_symlink());
            assert!(!root.join(SESSION_FILE).exists());
            fs::remove_file(&marker).unwrap();
        }
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), original_level);
        assert_eq!(fs::read(root.join(OWNER_FILE)).unwrap(), original_owner);
        assert!(f.open().is_ok());
    }

    #[test]
    fn offline_world_lease_permits_pending_without_modifying_metadata_or_other_locks() {
        let f = Fixture::new();
        let world = f.open().unwrap();
        let root = world.world_root().to_owned();
        assert!(matches!(
            OfflineWorldLease::acquire(&root, Dimension::Overworld),
            Err(PersistentLevelError::Locked)
        ));
        assert!(world.world_root().join(SESSION_FILE).is_file());
        assert!(OfflineWorldLease::acquire(&f.0, Dimension::Overworld).is_err());
        assert!(!f.0.join(SESSION_FILE).exists());
        drop(world);

        let marker = root.join("morecore-chest-transfer.pending");
        fs::write(&marker, b"preserve for offline recovery").unwrap();
        let original_level = fs::read(root.join(LEVEL_FILE)).unwrap();
        let original_owner = fs::read(root.join(OWNER_FILE)).unwrap();
        assert!(matches!(
            f.open(),
            Err(PersistentLevelError::PendingChestJournal { .. })
        ));
        assert!(OfflineWorldLease::acquire(&root, Dimension::Nether).is_err());
        assert!(!root.join(SESSION_FILE).exists());

        let lease = OfflineWorldLease::acquire(&root, Dimension::Overworld).unwrap();
        assert_eq!(lease.root(), root);
        assert_eq!(lease.dimension(), Dimension::Overworld);
        assert!(matches!(f.open(), Err(PersistentLevelError::Locked)));
        drop(lease);
        assert!(!root.join(SESSION_FILE).exists());
        assert_eq!(fs::read(&marker).unwrap(), b"preserve for offline recovery");
        assert_eq!(fs::read(root.join(LEVEL_FILE)).unwrap(), original_level);
        assert_eq!(fs::read(root.join(OWNER_FILE)).unwrap(), original_owner);

        // A replaced/stale lock must remain until an operator verifies it.
        let lease = OfflineWorldLease::acquire(&root, Dimension::Overworld).unwrap();
        let lock = root.join(SESSION_FILE);
        fs::write(&lock, "different owner").unwrap();
        drop(lease);
        assert_eq!(fs::read(&lock).unwrap(), b"different owner");
        assert!(matches!(
            OfflineWorldLease::acquire(&root, Dimension::Overworld),
            Err(PersistentLevelError::Locked)
        ));
        fs::remove_file(lock).unwrap();
        #[cfg(unix)]
        {
            let alias = f.0.join("alias");
            std::os::unix::fs::symlink(&root, &alias).unwrap();
            assert!(OfflineWorldLease::acquire(&alias.join("."), Dimension::Overworld).is_err());
            assert!(!root.join(SESSION_FILE).exists());
        }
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

    #[cfg(unix)]
    #[test]
    fn duplicate_managed_level_checkpoints_preserve_the_verified_file() {
        use std::os::unix::fs::MetadataExt;

        let f = Fixture::new();
        let mut world = f.open().unwrap();
        let path = world.world_root().join(LEVEL_FILE);
        let mut changed = world.metadata();
        changed.day_time += 1;
        world.save(changed).unwrap();
        let before = fs::metadata(&path).unwrap();
        let bytes = fs::read(&path).unwrap();

        // Exercise the same metadata worker used by server checkpoints and shutdown.
        super::super::level_io::LevelIo::start(world)
            .unwrap()
            .finish(changed)
            .unwrap();
        let after = fs::metadata(&path).unwrap();
        assert_eq!((after.dev(), after.ino()), (before.dev(), before.ino()));
        assert_eq!(
            (after.mtime(), after.mtime_nsec()),
            (before.mtime(), before.mtime_nsec())
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert_eq!(f.open().unwrap().metadata(), changed);
    }

    #[cfg(unix)]
    #[test]
    fn managed_level_checkpoint_retries_directory_fence_without_replacing_visible_metadata() {
        use std::os::unix::fs::MetadataExt;

        let fixture = Fixture::new();
        let mut world = fixture.open().unwrap();
        let path = world.world_root().join(LEVEL_FILE);
        let mut changed = world.metadata();
        changed.day_time += 1;

        let error = world
            .save_with_directory_fence(changed, |dir| {
                assert_eq!(dir, path.parent().unwrap());
                assert_eq!(
                    extract(&LevelData::read(&path).unwrap(), Dimension::Overworld).unwrap(),
                    changed
                );
                Err(io::Error::other("fixture directory fence failure"))
            })
            .unwrap_err();
        assert!(
            matches!(error, PersistentLevelError::Io(e) if e.to_string() == "fixture directory fence failure")
        );
        let published = fs::metadata(&path).unwrap();
        assert!(world.directory_sync_pending);
        world.save(changed).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().ino(), published.ino());
        assert!(!world.directory_sync_pending);
        world
            .save_with_directory_fence(changed, |_| panic!("already confirmed"))
            .unwrap();
        assert_eq!(world.metadata(), changed);
    }

    #[test]
    fn managed_level_checkpoint_refuses_conflicting_edit_during_fence() {
        let fixture = Fixture::new();
        let mut world = fixture.open().unwrap();
        let path = world.world_root().join(LEVEL_FILE);
        let mut changed = world.metadata();
        changed.day_time += 1;
        let mut published = Vec::new();
        let mut conflicting = Vec::new();
        let result = world.save_with_directory_fence(changed, |_| {
            published = fs::read(&path)?;
            let mut external = LevelData::read(&path).unwrap();
            external.set_level_name("External edit".into());
            external.write_atomic(&path).unwrap();
            conflicting = fs::read(&path)?;
            Ok(())
        });
        assert!(matches!(result, Err(PersistentLevelError::StaleLevel)));
        assert!(world.directory_sync_pending);
        assert_eq!(fs::read(&path).unwrap(), conflicting);
        fs::write(&path, published).unwrap();
        world.save(changed).unwrap();
        assert!(!world.directory_sync_pending);
    }

    #[cfg(unix)]
    #[test]
    fn pending_managed_level_fence_refuses_conflicts_before_newer_checkpoint() {
        let fixture = Fixture::new();
        let mut world = fixture.open().unwrap();
        let path = world.world_root().join(LEVEL_FILE);
        let owner = world.world_root().join(OWNER_FILE);
        let original_owner = fs::read(&owner).unwrap();
        let mut current = world.metadata();
        current.day_time += 1;
        world
            .save_with_directory_fence(current, |_| Err(io::Error::other("fixture fence failure")))
            .unwrap_err();
        let published = fs::read(&path).unwrap();
        let mut newer = current;
        newer.day_time += 1;

        fs::write(&owner, "deadbeefdeadbeefdeadbeefdeadbeef").unwrap();
        assert!(matches!(
            world.save_with_directory_fence(newer, |_| panic!("conflicting owner reached fence")),
            Err(PersistentLevelError::Unowned(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), published);
        assert!(world.directory_sync_pending);
        fs::write(&owner, original_owner).unwrap();

        let mut external = LevelData::read(&path).unwrap();
        external.set_level_name("External edit".into());
        external.write_atomic(&path).unwrap();
        let external_bytes = fs::read(&path).unwrap();
        assert!(matches!(
            world.save_with_directory_fence(newer, |_| panic!("conflicting level reached fence")),
            Err(PersistentLevelError::StaleLevel)
        ));
        assert_eq!(fs::read(&path).unwrap(), external_bytes);
        assert!(world.directory_sync_pending);

        fs::write(&path, published).unwrap();
        world
            .save_with_directory_fence(newer, |dir| {
                assert_eq!(
                    extract(&LevelData::read(&path).unwrap(), Dimension::Overworld).unwrap(),
                    newer
                );
                sync_import_directory(dir)
            })
            .unwrap();
        assert!(!world.directory_sync_pending);
        assert_eq!(world.metadata(), newer);
    }

    #[test]
    fn checkpoint_accepts_retained_nan_but_preserves_an_external_signed_zero_edit() {
        let f = Fixture::new();
        let initial = f.open().unwrap();
        let path = initial.world_root().join(LEVEL_FILE);
        drop(initial);
        let initial = LevelData::read(&path).unwrap();
        let with_fixture = |source: &LevelData, zero: f64| {
            let mut root = source.root().clone();
            root.insert(
                "Fixture",
                Compound::new()
                    .with("nan", f32::from_bits(0x7fc0_0123))
                    .with("zero", zero),
            );
            LevelData::from_root(source.root_name().to_owned(), root).unwrap()
        };
        with_fixture(&initial, 0.0).write_atomic(&path).unwrap();
        let mut world = f.open().unwrap();
        let mut next = world.metadata();
        next.day_time += 1;
        world.save(next).unwrap();
        let saved = LevelData::read(&path).unwrap();
        assert_eq!(saved.day_time(), Some(next.day_time));
        let retained = saved.root().get_compound("Fixture").unwrap();
        let Some(Tag::Float(nan)) = retained.get("nan") else {
            panic!("missing fixture float")
        };
        assert_eq!(nan.to_bits(), 0x7fc0_0123);

        with_fixture(&saved, -0.0).write_atomic(&path).unwrap();
        let external = fs::read(&path).unwrap();
        assert!(matches!(world.save(next), Err(PersistentLevelError::StaleLevel)));
        assert_eq!(fs::read(path).unwrap(), external);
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

    #[test]
    fn checkpoints_refuse_changed_owner_and_lost_session_even_when_unchanged() {
        let companion = Fixture::new();
        let mut intact = companion.open().unwrap();
        for (marker, remove) in [
            (SESSION_FILE, true),
            (SESSION_FILE, false),
            (OWNER_FILE, true),
            (OWNER_FILE, false),
        ] {
            let f = Fixture::new();
            let mut world = f.open().unwrap();
            let root = world.world_root().to_owned();
            let marker_path = root.join(marker);
            let level_path = root.join(LEVEL_FILE);
            let before = fs::read(&level_path).unwrap();
            let hold = fs::read(&marker_path).unwrap();
            let replacement = if marker == SESSION_FILE {
                b"replacement session".to_vec()
            } else {
                let first = if hold[0] == b'a' { b'b' } else { b'a' };
                vec![first; 32]
            };
            if remove {
                fs::remove_file(&marker_path).unwrap();
            } else {
                fs::write(&marker_path, &replacement).unwrap();
            }
            let unchanged = world.metadata();
            let mut changed = unchanged;
            changed.day_time = 17_300;
            for snapshot in [unchanged, changed] {
                let err = world.save(snapshot).unwrap_err();
                match (marker, remove, err) {
                    (SESSION_FILE, _, PersistentLevelError::LostSession)
                    | (OWNER_FILE, _, PersistentLevelError::Unowned(_)) => {}
                    (_, _, error) => panic!("unexpected marker error: {error}"),
                }
            }
            drop(world);
            assert_eq!(fs::read(&level_path).unwrap(), before);
            if remove {
                assert!(!marker_path.exists());
            } else {
                assert_eq!(fs::read(&marker_path).unwrap(), replacement);
            }
            let mut positive = intact.metadata();
            positive.day_time += 1;
            intact.save(positive).unwrap();
            assert_eq!(intact.metadata(), positive);
        }
        let expected = intact.metadata();
        drop(intact);
        assert_eq!(companion.open().unwrap().metadata(), expected);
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
