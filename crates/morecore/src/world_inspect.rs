//! Read-only preflight of an offline Java Edition world. No file writes, locks or imports.

use std::{
    collections::BTreeMap,
    fmt::{self, Write as _},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
};

use libdeflater::{DecompressionError, Decompressor};
use morecore_nbt::{ReadLimits, Tag, read_named_with_duplicates};
use morecore_server::game::{
    level_data::{DATA_VERSION_1_16_5, DATA_VERSION_1_21_4, DATA_VERSION_1_21_11, LevelData},
    persistent_level::{
        check_flat_source_level, check_pregen_saved_spawn, check_pregen_source_level,
        check_terrain_import_layout, inspect_terrain_import_border,
    },
    playerdata::{Error as PlayerError, PlayerData},
    world_disk::{MAX_COMPRESSED as MAX_SIDECAR_BYTES, WorldDiskError, decode_java_lz4},
};
use morecore_server::profile::{parse_uuid, uuid_string};
use morecore_types::Dimension;

pub(crate) const MAX_LEVEL_BYTES: u64 = 8 * 1024 * 1024;
const SECTOR: u64 = 4096;
const MAX_REGIONS_PER_DIMENSION: usize = 512;
const MAX_ENTRIES_PER_DIMENSION: usize = 4096;
const MAX_DEEP_RECORDS: usize = 2048;
const MAX_DEEP_BYTES: usize = 256 * 1024 * 1024;
const MAX_DEEP_INPUT: usize = 64 * 1024 * 1024;
const MAX_CHUNK_NBT: usize = 16 * 1024 * 1024;

const DIMENSIONS: [(&str, &str); 3] = [
    ("minecraft:overworld", ""),
    ("minecraft:the_nether", "DIM-1"),
    ("minecraft:the_end", "DIM1"),
];

pub fn inspect(root: &Path) -> Result<String, String> {
    inspect_impl(root, false)
}

pub fn inspect_deep(root: &Path) -> Result<String, String> {
    inspect_impl(root, true)
}

pub(crate) const MAX_PLAYER_DIR_ENTRIES: usize = 4096;
pub(crate) const MAX_PLAYER_RECORDS: usize = 512;
pub(crate) const MAX_PLAYER_FILE_BYTES: u64 = 17 * 1024 * 1024;
pub(crate) const MAX_PLAYER_NBT_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_PLAYER_TOTAL_INPUT: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_PLAYER_TOTAL_NBT: usize = 128 * 1024 * 1024;

#[derive(Default)]
struct PlayerStats {
    candidates: usize,
    ambiguous_identities: usize,
    ambiguous_files: usize,
    noncanonical_names: usize,
    ignored: usize,
    not_sampled: usize,
    directory_truncated: bool,
    unreadable: usize,
    oversized: usize,
    malformed: usize,
    trailing_gzip: usize,
    wrong_uuid: usize,
    legacy_1165: usize,
    legacy_1214: usize,
    other_version: usize,
    decoded: usize,
    plain: usize,
    strict_staging_payload: usize,
    opaque_inventory: usize,
    custom_dimension: usize,
    duplicate_keys: usize,
    ender_items: usize,
    experience: usize,
    respawn: usize,
    abilities: usize,
    other_unmodeled: usize,
    invalid_vitals: usize,
}

impl PlayerStats {
    fn record(&mut self, data: Result<PlayerData, PlayerError>, expected_uuid: u128) {
        let data = match data {
            Ok(data) => data,
            Err(PlayerError::UnsupportedVersion(version)) => {
                match version {
                    v if v == i64::from(DATA_VERSION_1_16_5) => self.legacy_1165 += 1,
                    v if v == i64::from(DATA_VERSION_1_21_4) => self.legacy_1214 += 1,
                    _ => self.other_version += 1,
                }
                return;
            }
            Err(PlayerError::TrailingGzip) => {
                self.trailing_gzip += 1;
                return;
            }
            Err(PlayerError::TooLarge) => {
                self.oversized += 1;
                return;
            }
            Err(_) => {
                self.malformed += 1;
                return;
            }
        };
        if data.uuid() != expected_uuid {
            self.wrong_uuid += 1;
            return;
        }
        let plain_inventory = data.inventory_supported();
        let built_in_dimension = Dimension::ALL.iter().any(|dim| dim.key() == data.dimension);
        let flags = data.inspection_flags();
        self.decoded += 1;
        self.plain += usize::from(plain_inventory && built_in_dimension && !flags.duplicate_keys);
        self.strict_staging_payload += usize::from(data.offline_staging_blocker().is_none());
        self.opaque_inventory += usize::from(!plain_inventory);
        self.custom_dimension += usize::from(!built_in_dimension);
        self.duplicate_keys += usize::from(flags.duplicate_keys);
        self.ender_items += usize::from(flags.ender_items);
        self.experience += usize::from(flags.experience);
        self.respawn += usize::from(flags.respawn);
        self.abilities += usize::from(flags.abilities);
        self.other_unmodeled += usize::from(flags.other_unmodeled);
        self.invalid_vitals += usize::from(flags.invalid_opt_in_vitals);
    }
}

pub(crate) fn player_filename_uuid(path: &Path) -> Option<u128> {
    if path.extension()?.to_str()? != "dat" {
        return None;
    }
    inspected_player_name(path).map(|(uuid, _)| uuid)
}

fn inspected_player_name(path: &Path) -> Option<(u128, bool)> {
    let extension = path.extension()?.to_str()?;
    if !extension.eq_ignore_ascii_case("dat") {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    let uuid = parse_uuid(stem)?;
    let canonical = uuid_string(uuid);
    if uuid == 0 || !canonical.eq_ignore_ascii_case(stem) {
        return None;
    }
    Some((uuid, extension == "dat" && canonical == stem))
}

/// Standalone report: no world names, filenames, UUIDs, positions or NBT values.
pub fn inspect_players(root: &Path) -> Result<String, String> {
    let root = checked_root(root).map_err(|error| error.to_string())?;
    let dir = root.join("playerdata");
    if !checked_directory(&dir).map_err(|error| format!("playerdata directory: {error}"))? {
        return Ok(
            "Playerdata inspection (read only): playerdata/ is absent. No profiles imported.
"
            .into(),
        );
    }
    let mut stats = PlayerStats::default();
    let mut files = Vec::new();
    let mut identities = BTreeMap::<u128, usize>::new();
    let mut incomplete_names = false;
    for (index, entry) in fs::read_dir(&dir)
        .map_err(|error| format!("playerdata directory: {error}"))?
        .enumerate()
    {
        if index == MAX_PLAYER_DIR_ENTRIES {
            stats.directory_truncated = true;
            break;
        }
        let Ok(entry) = entry else {
            stats.unreadable += 1;
            incomplete_names = true;
            continue;
        };
        let path = entry.path();
        if let Some((uuid, canonical)) = inspected_player_name(&path) {
            *identities.entry(uuid).or_default() += 1;
            files.push((path, uuid, canonical));
        } else {
            stats.ignored += 1;
        }
    }
    stats.candidates = files.len();
    stats.ambiguous_identities = identities.values().filter(|&&count| count > 1).count();
    files.retain(|(_, uuid, canonical)| {
        if identities[uuid] > 1 {
            stats.ambiguous_files += 1;
            false
        } else if !canonical {
            stats.noncanonical_names += 1;
            false
        } else {
            true
        }
    });
    if stats.directory_truncated || incomplete_names {
        // Unseen names may alias an apparently unique UUID.
        stats.not_sampled += files.len();
        files.clear();
    }
    files.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let scannable = files.len();
    let mut remaining_input = MAX_PLAYER_TOTAL_INPUT;
    let mut remaining_nbt = MAX_PLAYER_TOTAL_NBT;
    for (index, (file, uuid, _)) in files.into_iter().enumerate() {
        if index >= MAX_PLAYER_RECORDS {
            stats.not_sampled += scannable - index;
            break;
        }
        let Ok(file) = open_file(&file) else {
            stats.unreadable += 1;
            continue;
        };
        let Ok(meta) = file.metadata() else {
            stats.unreadable += 1;
            continue;
        };
        let size = meta.len();
        if size > MAX_PLAYER_FILE_BYTES {
            stats.oversized += 1;
            continue;
        }
        if size > remaining_input || remaining_input == 0 {
            stats.not_sampled += 1;
            continue;
        }
        let mut bytes = Vec::new();
        // Limit by the global budget even if the file grows after metadata.
        let limit = (MAX_PLAYER_FILE_BYTES + 1).min(remaining_input);
        let read = file.take(limit).read_to_end(&mut bytes);
        remaining_input -= bytes.len() as u64;
        if read.is_err() {
            stats.unreadable += 1;
            continue;
        }
        if bytes.len() as u64 > MAX_PLAYER_FILE_BYTES {
            stats.oversized += 1;
            continue;
        }
        if bytes.len() as u64 == limit && limit <= MAX_PLAYER_FILE_BYTES {
            // At the budget boundary we cannot distinguish EOF from a file changed mid-scan.
            stats.not_sampled += 1;
            continue;
        }
        if bytes.len() >= 18 && bytes.starts_with(&[0x1f, 0x8b, 8]) {
            let trailer = bytes[bytes.len() - 4..].try_into().unwrap();
            let declared_size = u32::from_le_bytes(trailer) as usize;
            if declared_size > MAX_PLAYER_NBT_BYTES {
                stats.oversized += 1;
                continue;
            }
            if declared_size > remaining_nbt {
                stats.not_sampled += 1;
                continue;
            }
            remaining_nbt -= declared_size;
        }
        stats.record(PlayerData::decode_gzip_single_member(&bytes), uuid);
    }

    let mut report = String::new();
    writeln!(report, "Playerdata inspection (read only): playerdata/ present.").unwrap();
    writeln!(
        report,
        "Candidate UUID.dat files: {}; ignored other names: {}; not sampled: {}; directory capped: {}.",
        stats.candidates, stats.ignored, stats.not_sampled, stats.directory_truncated
    )
    .unwrap();
    writeln!(
        report,
        "Filename identity exclusions: {} ambiguous UUID groups ({} files); {} lone noncanonical names.",
        stats.ambiguous_identities, stats.ambiguous_files, stats.noncanonical_names
    )
    .unwrap();
    writeln!(
        report,
        "Canonical profiles decoded with matching filename UUID: {}; plain subset candidates: {}.",
        stats.decoded, stats.plain
    )
    .unwrap();
    writeln!(
        report,
        "Strict standalone-stage payload candidates among sampled profiles: {}; source level, complete set and destination not checked by this count.",
        stats.strict_staging_payload,
    ).unwrap();
    writeln!(report, "Canonical concerns (may overlap): opaque inventory/equipment {}; custom dimension {}; duplicate NBT keys {}; invalid opt-in vitals {}.", stats.opaque_inventory, stats.custom_dimension, stats.duplicate_keys, stats.invalid_vitals).unwrap();
    writeln!(
        report,
        "Unsupported versions: Java 1.16.5 {}; Java 1.21.4 {}; other {}.",
        stats.legacy_1165, stats.legacy_1214, stats.other_version
    )
    .unwrap();
    writeln!(report, "Other exclusions: invalid/corrupt {}; filename UUID mismatch {}; oversized {}; unreadable/nonregular entries {}.", stats.malformed, stats.wrong_uuid, stats.oversized, stats.unreadable).unwrap();
    writeln!(
        report,
        "Trailing or concatenated gzip exclusions: {}.",
        stats.trailing_gzip
    )
    .unwrap();
    writeln!(report, "Unmodeled field groups present (decoded profiles; may overlap): ender inventory {}; experience {}; respawn {}; abilities {}; other {}.", stats.ender_items, stats.experience, stats.respawn, stats.abilities, stats.other_unmodeled).unwrap();
    writeln!(report, "Limits: 4096 directory entries, 512 candidates, 17 MiB compressed and 16 MiB decoded per file, 64 MiB total input and 128 MiB total decoded budget.").unwrap();
    writeln!(report, "Run on a stopped world or offline copy. A plain subset candidate is not an import guarantee; destination availability, authentication and unmodeled gameplay state are not checked. No profiles imported.").unwrap();
    Ok(report)
}

fn read_bounded_level_bytes(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_LEVEL_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_LEVEL_BYTES {
        return Err(invalid("compressed level.dat is larger than 8 MiB"));
    }
    Ok(bytes)
}

fn inspect_impl(root: &Path, deep: bool) -> Result<String, String> {
    let root = checked_root(root).map_err(|error| format!("{root:?}: {error}"))?;
    let level_path = root.join("level.dat");
    let level = open_file(&level_path).and_then(|file| {
        if file.metadata()?.len() > MAX_LEVEL_BYTES {
            return Err(invalid("compressed level.dat is larger than 8 MiB"));
        }
        let bytes = read_bounded_level_bytes(file)?;
        LevelData::decode_gzip_single_member(&bytes).map_err(|error| invalid(error.to_string()))
    });
    let level = level.map_err(|error| format!("{level_path:?}: {error}"))?;

    let mut report = String::new();
    writeln!(&mut report, "World inspection (read only): {root:?}").unwrap();
    if let Some(name) = level.level_name() {
        writeln!(&mut report, "Level name: {name:?}").unwrap();
    }
    let version = level.data_version();
    match version {
        Some(DATA_VERSION_1_21_11) => {
            writeln!(&mut report, "DataVersion: 4671 (Java 1.21.11; canonical format)")
        }
        Some(DATA_VERSION_1_21_4) => writeln!(
            &mut report,
            "DataVersion: 4189 (Java 1.21.4; conversion required)"
        ),
        Some(DATA_VERSION_1_16_5) => writeln!(
            &mut report,
            "DataVersion: 2586 (Java 1.16.5; conversion required)"
        ),
        Some(other) => writeln!(
            &mut report,
            "DataVersion: {other} (unrecognized; conversion or review required)"
        ),
        None => writeln!(
            &mut report,
            "DataVersion: missing or invalid (manual review required)"
        ),
    }
    .unwrap();

    let generation = level
        .data()
        .get_compound("WorldGenSettings")
        .and_then(|settings| settings.get_compound("dimensions"));
    if let Some(generation) = generation {
        for (key, entry) in generation.iter().take(32) {
            let generator = entry
                .as_compound()
                .and_then(|entry| entry.get_compound("generator"))
                .and_then(|generator| generator.get_str("type"));
            match generator {
                Some(generator) => writeln!(&mut report, "Generator {key:?}: {generator:?}"),
                None => writeln!(&mut report, "Generator {key:?}: missing or invalid"),
            }
            .unwrap();
        }
        if generation.len() > 32 {
            writeln!(&mut report, "Generator list truncated after 32 entries.").unwrap();
        }
        if generation.iter().any(|(key, entry)| {
            !DIMENSIONS.iter().any(|(id, _)| *id == key)
                || entry
                    .as_compound()
                    .and_then(|entry| entry.get_compound("generator"))
                    .and_then(|generator| generator.get_str("type"))
                    != Some("minecraft:flat")
        }) {
            writeln!(
                &mut report,
                "Generation notice: MoreCore does not reproduce non-flat, custom or unrecognized generators; standalone flat Overworld eligibility is separate."
            )
            .unwrap();
        }
    } else {
        writeln!(
            &mut report,
            "Generator: not found in WorldGenSettings.dimensions; review required."
        )
        .unwrap();
    }

    if deep {
        match check_flat_source_level(&level) {
            Ok(()) => writeln!(
                &mut report,
                "Flat Overworld level metadata: prerequisite passed (terrain and destination not validated)."
            ),
            Err(error) => writeln!(&mut report, "Flat Overworld level metadata blocker: {error}."),
        }
        .unwrap();
    }
    let pregen_level_ready = deep
        && match check_pregen_source_level(&level) {
            Ok(()) => {
                writeln!(&mut report, "Pregen-only level metadata: prerequisite passed (terrain, spawn landing and destination not validated).").unwrap();
                true
            }
            Err(error) => {
                writeln!(&mut report, "Pregen-only level metadata blocker: {error}.").unwrap();
                false
            }
        };
    if pregen_level_ready {
        // This targeted check has its own single-record limit. Do not make it a
        // dimension-wide verdict: explicit spawn imports can use different terrain.
        match check_pregen_saved_spawn(&root) {
            Ok(detail) => write!(
                &mut report,
                "Implicit Overworld spawn prerequisite passed: {detail}"
            ),
            Err(error) => writeln!(
                &mut report,
                "Implicit Overworld spawn prerequisite blocked: {error}."
            ),
        }
        .unwrap();
    }
    let mut total_versions = BTreeMap::new();
    let mut incomplete = false;
    for (name, subdir) in DIMENSIONS {
        let dir = root.join(subdir);
        let region_dir = dir.join("region");
        let expected_y_pos = if name == "minecraft:overworld" { -4 } else { 0 };
        let regions = match checked_directory(&dir) {
            Ok(true) => {
                let border_blocker = deep && write_world_border_metadata(&mut report, name, &dir);
                if deep {
                    write_omitted_side_data(&mut report, name, &dir);
                }
                scan_regions(&region_dir, deep, expected_y_pos).map(|stats| {
                    stats.map(|mut stats| {
                        stats.border_blocker = border_blocker;
                        stats
                    })
                })
            }
            Ok(false) => Ok(None),
            Err(error) => Err(error),
        }
        .map_err(|error| format!("{region_dir:?}: {error}"))?;
        match regions {
            Some(stats) => {
                if let Some(deep) = &stats.deep {
                    incomplete |=
                        deep.examined != stats.records || deep.skipped != 0 || stats.scan_limit.is_some();
                    for (&version, &count) in &deep.versions {
                        *total_versions.entry(version).or_insert(0) += count;
                    }
                }
                writeln!(&mut report, "{name} ({region_dir:?}): {stats}").unwrap();
                if let Some(deep) = &stats.deep {
                    write_edit_estimate(&mut report, name, &stats, deep);
                    write_readiness(
                        &mut report,
                        name,
                        version,
                        pregen_level_ready,
                        &stats,
                        expected_y_pos,
                    );
                }
                Ok::<(), fmt::Error>(())
            }
            None => writeln!(&mut report, "{name} ({region_dir:?}): directory missing"),
        }
        .unwrap();
    }

    match check_terrain_import_layout(&root) {
        Ok(false) => {}
        Ok(true) => {
            writeln!(
                &mut report,
                "Terrain-only import layout: source dimensions/ is empty."
            )
            .unwrap();
        }
        Err(error) => {
            writeln!(
                &mut report,
                "Terrain-only import layout blocker: {error}. Custom payloads were not read."
            )
            .unwrap();
        }
    }
    if deep {
        let kind = match total_versions.len() {
            0 => "no readable chunk payloads",
            1 if total_versions.contains_key(&DATA_VERSION_1_21_11) => "canonical DataVersion",
            1 if total_versions
                .keys()
                .next()
                .is_some_and(|&v| v < DATA_VERSION_1_21_11) =>
            {
                "legacy DataVersion (conversion required)"
            }
            1 => "newer DataVersion (conversion or review required)",
            _ => "mixed DataVersions (conversion or review required)",
        };
        let scope = if incomplete {
            "partial sample"
        } else {
            "inspected built-in dimensions"
        };
        writeln!(
            &mut report,
            "Chunk versions ({scope}): {kind}; by DataVersion: {total_versions:?}"
        )
        .unwrap();
        if version.is_some_and(|level_version| total_versions.keys().any(|&v| v != level_version)) {
            writeln!(
                &mut report,
                "Blocker: one or more sampled chunk versions differ from level.dat."
            )
            .unwrap();
        }
        writeln!(&mut report, "Limits: at most {MAX_DEEP_RECORDS} records, 64 MiB input and 256 MiB decoded per dimension, 16 MiB decoded per payload. Validates inline and bounded external terrain gzip/zlib/raw/Java LZ4 NBT and chunk coordinates, and block/biome palettes in sampled canonical FULL records. Does not validate entity/POI payloads, player data or datapacks.").unwrap();
    } else {
        writeln!(&mut report, "Limits: counts are header records only; no chunk payloads, external chunk files, entities, POI, player data or datapacks were validated.").unwrap();
    }
    writeln!(&mut report, "Run against a stopped world or an offline copy. This command does not import, convert, repair or start the world.").unwrap();
    Ok(report)
}

/// Returns whether the importer's read-only border preflight would refuse this dimension.
fn write_world_border_metadata(report: &mut String, dimension: &str, root: &Path) -> bool {
    match inspect_terrain_import_border(root) {
        Ok(None) => false,
        Ok(Some(border)) => {
            writeln!(report,
                "{dimension} world border SavedData: center {}, {}; size {}; moving {}; retained by compatible terrain import; not applied by MoreCore.",
                border.center_x, border.center_z, border.size, border.moving,
            ).unwrap();
            false
        }
        Err(error) => {
            writeln!(
                report,
                "{dimension} world border SavedData blocks terrain import: {error}."
            )
            .unwrap();
            true
        }
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Check every source path component before use, including symlinks in the supplied root path.
pub(crate) fn checked_root(path: &Path) -> io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    let mut current = PathBuf::new();
    for component in absolute.components() {
        current.push(component.as_os_str());
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        if !checked_directory(&current)? {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "world directory is missing",
            ));
        }
    }
    Ok(current)
}

pub(crate) fn checked_directory(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if link_like(&meta) => Err(invalid("symbolic links are not allowed")),
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(invalid("expected a directory")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn link_like(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT also rejects directory junctions.
        return meta.file_attributes() & 0x400 != 0;
    }
    #[cfg(not(windows))]
    false
}

pub(crate) fn regular_file(meta: &Metadata) -> io::Result<()> {
    if link_like(meta) {
        return Err(invalid("symbolic links are not allowed"));
    }
    if !meta.is_file() {
        return Err(invalid("expected a regular file"));
    }
    Ok(())
}

pub(crate) fn open_file(path: &Path) -> io::Result<File> {
    regular_file(&fs::symlink_metadata(path)?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Don't follow a last-component link or block on a FIFO swapped in after metadata.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    regular_file(&file.metadata()?)?;
    Ok(file)
}

fn write_edit_estimate(report: &mut String, name: &str, region: &RegionStats, deep: &DeepStats) {
    let read_only: usize = deep.read_only.values().sum();
    let unsampled = region.records - deep.examined;
    writeln!(
        report,
        "{name} terrain edit estimate: {read_only} restricted inline records {:?}; {} inline FULL without detected blocker; {} unknown ({} unassessed payloads, {} unsupported codecs); {} external (read-only; eligible FULL records require pregen-only import); {} known inline proto not applicable; {} not sampled{}.",
        deep.read_only,
        deep.without_edit_blocker,
        deep.edit_unknown + deep.skipped - (deep.external - deep.sidecars_decoded),
        deep.edit_unknown,
        deep.skipped - (deep.external - deep.sidecars_decoded),
        deep.external,
        deep.proto - deep.external_proto,
        unsampled,
        if region.scan_limit.is_some() { " (scan truncated)" } else { "" },
    ).unwrap();
    for (reason, (x, z)) in &deep.read_only_full_examples {
        writeln!(
            report,
            "  Sampled inline FULL edit blocker ({reason}): chunk ({x}, {z})."
        )
        .unwrap();
    }
    writeln!(
        report,
        "  Estimate checks restrictions on whole-chunk editing only, not complete terrain decoding, individual block positions or import eligibility."
    )
    .unwrap();
}

fn write_readiness(
    report: &mut String,
    name: &str,
    version: Option<i32>,
    pregen_level_ready: bool,
    region: &RegionStats,
    expected_y_pos: i32,
) {
    let Some(deep) = &region.deep else { return };
    let status = if region.border_blocker {
        "world border SavedData blocked; import refuses"
    } else if deep.noncanonical_sidecars != 0 {
        "invalid external sidecar filenames; import refuses"
    } else if deep.unsupported_terrain_entries != 0 {
        "unsupported entries in terrain directory; import refuses"
    } else if deep.unreferenced_sidecars != 0 {
        "unreferenced external sidecars; import refuses"
    } else if deep.sidecars_missing != 0 {
        "missing referenced external sidecars; import refuses"
    } else if deep.sidecars_invalid != 0 {
        "unusable referenced external sidecars; import refuses"
    } else if deep.custom_compression != 0 {
        "unsupported custom Anvil compression; import refuses"
    } else if region.records == 0 && region.scan_limit.is_none() {
        "no chunk records"
    } else if version != Some(DATA_VERSION_1_21_11)
        || deep.versions.keys().any(|&v| v != DATA_VERSION_1_21_11)
    {
        // A known version mismatch is decisive even if other payloads were not sampled.
        "noncanonical DataVersion; conversion or review required"
    } else if !pregen_level_ready {
        "source level metadata blocked"
    } else if deep.duplicate_nbt != 0 {
        "ambiguous duplicate NBT keys; import refuses"
    } else if deep.full_retrogen != 0 {
        "FULL records retain below_zero_retrogen; import refuses"
    } else if deep.external_proto != 0 {
        "unfinished external chunks; import refuses"
    } else if deep.invalid_section_layout != 0 {
        "incompatible section layout; import refuses"
    } else if deep.invalid_biome_sections != 0 {
        "incompatible biome section data; import refuses"
    } else if deep.invalid_block_sections != 0 {
        "incompatible block section data; import refuses"
    } else if deep.examined != region.records || region.scan_limit.is_some() || deep.skipped != 0 {
        "partial sample; readiness unknown"
    } else if deep.noncanonical != 0 || deep.matching_geometry != deep.examined {
        "status/section-origin review required"
    } else if deep.full == 0 {
        "no canonical finished chunks"
    } else {
        "canonical finished metadata found"
    };
    writeln!(
        report,
        "{name} readiness: {status}; canonical FULL {}, known proto {}, noncanonical/unknown {}; section origin {expected_y_pos} in {} payloads; bounded check only (entities and POI not validated for import).",
        deep.full, deep.proto, deep.noncanonical, deep.matching_geometry,
    ).unwrap();
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegionScanLimit {
    DirectoryEntries(usize),
    RegionFiles(usize),
}

#[derive(Default, Debug)]
struct RegionStats {
    border_blocker: bool,
    files: usize,
    empty_placeholders: usize,
    records: usize,
    scan_limit: Option<RegionScanLimit>,
    deep: Option<DeepStats>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PayloadBudget {
    RecordCount,
    InputBytes,
    DecodedBytes,
}

impl PayloadBudget {
    fn label(self) -> &'static str {
        match self {
            Self::RecordCount => "record count",
            Self::InputBytes => "input bytes",
            Self::DecodedBytes => "decoded bytes",
        }
    }
}

#[derive(Default, Debug)]
struct DeepStats {
    examined: usize,
    skipped: usize,
    bytes: usize,
    input_bytes: usize,
    payload_budget: Option<PayloadBudget>,
    decoded_codecs: [usize; 4],
    versions: BTreeMap<i32, usize>,
    full: usize,
    proto: usize,
    external_proto: usize,
    noncanonical: usize,
    duplicate_nbt: usize,
    full_retrogen: usize,
    invalid_biome_sections: usize,
    invalid_section_layout: usize,
    invalid_block_sections: usize,
    matching_geometry: usize,
    read_only: BTreeMap<&'static str, usize>,
    read_only_full_examples: BTreeMap<&'static str, (i64, i64)>,
    without_edit_blocker: usize,
    edit_unknown: usize,
    external: usize,
    sidecars_present: usize,
    sidecars_decoded: usize,
    sidecars_missing: usize,
    sidecars_invalid: usize,
    custom_compression: usize,
    unreferenced_sidecars: usize,
    noncanonical_sidecars: usize,
    unsupported_terrain_entries: usize,
}

impl fmt::Display for RegionStats {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "region headers: {}; chunk records: {}",
            self.files, self.records
        )?;
        match self.scan_limit {
            Some(RegionScanLimit::DirectoryEntries(limit)) => {
                write!(out, " (partial: directory-entry limit {limit})")?;
            }
            Some(RegionScanLimit::RegionFiles(limit)) => {
                write!(out, " (partial: region-file limit {limit})")?;
            }
            None => {}
        }
        if let Some(deep) = &self.deep {
            write!(
                out,
                "; deep: {} valid payloads, {} skipped (external or unsupported compression), {} not sampled; DataVersions {:?}",
                deep.examined - deep.skipped,
                deep.skipped,
                self.records - deep.examined,
                deep.versions
            )?;
            let [gzip, zlib, raw, java_lz4] = deep.decoded_codecs;
            if gzip + zlib + raw + java_lz4 != 0 {
                write!(
                    out,
                    "; decoded codecs: gzip {gzip}, zlib {zlib}, raw {raw}, Java LZ4 {java_lz4}"
                )?;
            }
            if let Some(budget) = deep.payload_budget {
                write!(out, "; payload sampling stopped by {} budget", budget.label())?;
            }
            if deep.external != 0 {
                write!(
                    out,
                    "; external sidecars: {} present, {} decoded, {} missing, {} invalid/unreadable",
                    deep.sidecars_present,
                    deep.sidecars_decoded,
                    deep.sidecars_missing,
                    deep.sidecars_invalid,
                )?;
            }
            if deep.custom_compression != 0 {
                write!(
                    out,
                    "; {} records with custom Anvil compression",
                    deep.custom_compression
                )?;
            }
            if deep.duplicate_nbt != 0 {
                write!(out, "; {} payloads with duplicate NBT keys", deep.duplicate_nbt)?;
            }
            if deep.external_proto != 0 {
                write!(out, "; known unfinished external chunks: {}", deep.external_proto)?;
            }
            if deep.invalid_biome_sections != 0 {
                write!(
                    out,
                    "; FULL records with incompatible biome section data: {}",
                    deep.invalid_biome_sections
                )?;
            }
            if deep.invalid_section_layout != 0 {
                write!(
                    out,
                    "; FULL records with incompatible section layout: {}",
                    deep.invalid_section_layout
                )?;
            }
            if deep.invalid_block_sections != 0 {
                write!(
                    out,
                    "; FULL records with incompatible block section data: {}",
                    deep.invalid_block_sections
                )?;
            }
            if deep.full_retrogen != 0 {
                write!(
                    out,
                    "; FULL records with below_zero_retrogen: {}",
                    deep.full_retrogen
                )?;
            }
            if deep.noncanonical_sidecars != 0 {
                write!(
                    out,
                    "; {} invalid external sidecar filenames",
                    deep.noncanonical_sidecars
                )?;
            }
            if deep.unsupported_terrain_entries != 0 {
                write!(
                    out,
                    "; {} unsupported terrain directory entries",
                    deep.unsupported_terrain_entries
                )?;
            }
            if deep.unreferenced_sidecars != 0 {
                write!(
                    out,
                    "; {} unreferenced external sidecars",
                    deep.unreferenced_sidecars
                )?;
            }
            if self.empty_placeholders != 0 {
                write!(out, "; zero-byte placeholders: {}", self.empty_placeholders)?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct AuxiliaryRegionStats {
    headers: usize,
    occupied: usize,
    placeholders: usize,
    unreadable_headers: usize,
    invalid_names: usize,
    other: usize,
    limit: Option<RegionScanLimit>,
}

fn write_omitted_side_data(report: &mut String, dimension: &str, dimension_path: &Path) {
    for folder in ["entities", "poi"] {
        let path = dimension_path.join(folder);
        match scan_auxiliary_regions(&path, MAX_ENTRIES_PER_DIMENSION, MAX_REGIONS_PER_DIMENSION) {
            Ok(None) => {}
            Ok(Some(stats)) => {
                let note = match stats.limit {
                    Some(RegionScanLimit::DirectoryEntries(n)) => format!("; directory-entry limit {n}"),
                    Some(RegionScanLimit::RegionFiles(n)) => format!("; region-file limit {n}"),
                    None => String::new(),
                };
                writeln!(
                    report,
                    "{dimension} {folder} (omitted by terrain-only import): {} region headers, {} occupied slots, {} zero-byte placeholders, {} invalid/unreadable headers, {} invalid region names, {} other entries not inspected{note}; payloads not read.",
                    stats.headers, stats.occupied, stats.placeholders, stats.unreadable_headers,
                    stats.invalid_names, stats.other,
                ).unwrap();
            }
            Err(error) => {
                writeln!(
                    report,
                    "{dimension} {folder} (omitted by terrain-only import): header scan unavailable: {error}; payloads not read."
                ).unwrap();
            }
        }
    }
}

fn scan_auxiliary_regions(
    path: &Path,
    entry_limit: usize,
    region_limit: usize,
) -> io::Result<Option<AuxiliaryRegionStats>> {
    if !checked_directory(path)? {
        return Ok(None);
    }
    let mut stats = AuxiliaryRegionStats::default();
    let mut regions = 0;
    for (index, entry) in fs::read_dir(path)?.enumerate() {
        if index >= entry_limit {
            stats.limit = Some(RegionScanLimit::DirectoryEntries(entry_limit));
            break;
        }
        let path = entry?.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mca"))
        {
            // Includes external .mcc files; neither inline nor external payloads are opened.
            stats.other += 1;
            continue;
        }
        let Some(coords @ (x, z)) = region_coords(&path) else {
            stats.invalid_names += 1;
            continue;
        };
        let canonical = format!("r.{x}.{z}.mca");
        if path.file_name().and_then(|name| name.to_str()) != Some(canonical.as_str()) {
            stats.invalid_names += 1;
            continue;
        }
        if regions >= region_limit {
            stats.limit = Some(RegionScanLimit::RegionFiles(region_limit));
            break;
        }
        regions += 1;
        match count_records_with_placeholders(&path, coords, None, true) {
            Ok(Some(records)) => {
                stats.headers += 1;
                stats.occupied += records;
            }
            Ok(None) => stats.placeholders += 1,
            Err(_) => stats.unreadable_headers += 1,
        }
    }
    Ok(Some(stats))
}

fn region_coords(path: &Path) -> Option<(i32, i32)> {
    let name = path.file_name()?.to_str()?;
    let coords = name.strip_prefix("r.")?.strip_suffix(".mca")?;
    let (x, z) = coords.split_once('.')?;
    Some((x.parse().ok()?, z.parse().ok()?))
}

fn scan_regions(path: &Path, deep: bool, expected_y_pos: i32) -> io::Result<Option<RegionStats>> {
    scan_regions_with_limits(
        path,
        deep,
        expected_y_pos,
        MAX_ENTRIES_PER_DIMENSION,
        MAX_REGIONS_PER_DIMENSION,
    )
}

fn scan_regions_with_limits(
    path: &Path,
    deep: bool,
    expected_y_pos: i32,
    entry_limit: usize,
    region_limit: usize,
) -> io::Result<Option<RegionStats>> {
    if !checked_directory(path)? {
        return Ok(None);
    }
    let mut stats = RegionStats {
        deep: deep.then(DeepStats::default),
        ..RegionStats::default()
    };
    let mut reader = deep.then(|| DeepReader::new(expected_y_pos));
    let mut sidecar_slots: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
    for (i, entry) in fs::read_dir(path)?.enumerate() {
        if i >= entry_limit {
            stats.scan_limit = Some(RegionScanLimit::DirectoryEntries(entry_limit));
            break;
        }
        let path = entry?.path();
        let is_sidecar_name = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mcc"));
        if let (Some(deep), true) = (stats.deep.as_mut(), is_sidecar_name) {
            let sidecar = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(morecore_server::game::persistent_level::terrain_sidecar_position);
            if let Some(sidecar) = sidecar {
                let key = (sidecar.x.div_euclid(32), sidecar.z.div_euclid(32));
                let slot = (sidecar.z.rem_euclid(32) * 32 + sidecar.x.rem_euclid(32)) as usize;
                sidecar_slots.entry(key).or_default().push(slot);
            } else {
                deep.noncanonical_sidecars += 1;
            }
        }
        let parsed = region_coords(&path);
        if deep
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mca"))
        {
            let canonical = parsed.map(|(x, z)| format!("r.{x}.{z}.mca"));
            if path.file_name().and_then(|name| name.to_str()) != canonical.as_deref() || canonical.is_none()
            {
                return Err(invalid(format!("{path:?}: invalid Anvil region filename")));
            }
        }
        let Some(coords) = parsed else {
            if let (Some(deep), false) = (stats.deep.as_mut(), is_sidecar_name) {
                deep.unsupported_terrain_entries += 1;
            }
            continue;
        };
        if deep
            && !morecore_server::game::persistent_level::terrain_import_region_in_bounds(coords.0, coords.1)
        {
            return Err(invalid(format!("{path:?}: out-of-range Anvil region filename")));
        }
        if stats.files + stats.empty_placeholders >= region_limit {
            stats.scan_limit = Some(RegionScanLimit::RegionFiles(region_limit));
            break;
        }
        let deep_scan = reader.as_mut().zip(stats.deep.as_mut());
        match count_records(&path, coords, deep_scan)
            .map_err(|error| invalid(format!("{path:?}: {error}")))?
        {
            Some(records) => {
                stats.records += records;
                stats.files += 1;
            }
            None => stats.empty_placeholders += 1,
        }
    }
    if stats.scan_limit.is_none() {
        if let Some(deep) = &mut stats.deep {
            for ((x, z), slots) in sidecar_slots {
                let region = path.join(format!("r.{x}.{z}.mca"));
                deep.unreferenced_sidecars += count_unreferenced_sidecars(&region, &slots)?;
            }
        }
    }
    Ok(Some(stats))
}

/// Check slot marker ownership without reading any sidecar data. The region
/// header was already validated by the main scan, independent of payload budget.
fn count_unreferenced_sidecars(region: &Path, slots: &[usize]) -> io::Result<usize> {
    let mut file = match open_file(region) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(slots.len()),
        Err(error) => return Err(error),
    };
    if file.metadata()?.len() == 0 {
        return Ok(slots.len());
    }
    let mut locations = [0; 4096];
    file.read_exact(&mut locations)?;
    let mut unmatched = 0;
    for &slot in slots {
        let start = slot * 4;
        let number = u32::from_be_bytes(locations[start..start + 4].try_into().expect("fixed location"));
        if number == 0 {
            unmatched += 1;
            continue;
        }
        let marker_at = u64::from(number >> 8) * SECTOR + 4;
        file.seek(SeekFrom::Start(marker_at))?;
        let mut marker = [0];
        file.read_exact(&mut marker)?;
        unmatched += usize::from(marker[0] & 0x80 == 0);
    }
    Ok(unmatched)
}

enum SidecarState {
    Present,
    Missing,
    Invalid,
}

fn slot_chunk_coords((rx, rz): (i32, i32), slot: usize) -> (i64, i64) {
    (
        i64::from(rx) * 32 + (slot % 32) as i64,
        i64::from(rz) * 32 + (slot / 32) as i64,
    )
}

fn external_sidecar_path(region_path: &Path, coords: (i32, i32), slot: usize) -> Option<PathBuf> {
    let (x, z) = slot_chunk_coords(coords, slot);
    let x = i32::try_from(x).ok()?;
    let z = i32::try_from(z).ok()?;
    Some(region_path.with_file_name(format!("c.{x}.{z}.mcc")))
}

fn external_sidecar_state(path: &Path) -> SidecarState {
    match fs::symlink_metadata(path) {
        Ok(meta)
            if !link_like(&meta)
                && meta.is_file()
                && (1..=MAX_SIDECAR_BYTES as u64).contains(&meta.len()) =>
        {
            SidecarState::Present
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => SidecarState::Missing,
        _ => SidecarState::Invalid,
    }
}

fn count_records(
    path: &Path,
    coords: (i32, i32),
    deep: Option<(&mut DeepReader, &mut DeepStats)>,
) -> io::Result<Option<usize>> {
    let accept_placeholders = deep.is_some();
    count_records_with_placeholders(path, coords, deep, accept_placeholders)
}

fn count_records_with_placeholders(
    path: &Path,
    coords: (i32, i32),
    deep: Option<(&mut DeepReader, &mut DeepStats)>,
    accept_placeholders: bool,
) -> io::Result<Option<usize>> {
    let mut file = open_file(path)?;
    let size = file.metadata()?.len();
    if size == 0 && accept_placeholders {
        // Old vanilla can leave a zero-sector placeholder for a region never saved.
        // Confirm EOF after opening a regular no-follow file, never treat a partial header as empty.
        if file.read(&mut [0])? == 0 {
            return Ok(None);
        }
        return Err(invalid("Anvil placeholder changed while being inspected"));
    }
    if size < 2 * SECTOR || size % SECTOR != 0 {
        return Err(invalid(
            "invalid Anvil file size (requires a sector-aligned two-sector header)",
        ));
    }
    let mut header = [0; 8192];
    file.read_exact(&mut header)?;
    let sectors = size / SECTOR;
    let mut allocations = Vec::new();
    for (slot, bytes) in header[..4096].chunks_exact(4).enumerate() {
        let num = u32::from_be_bytes(bytes.try_into().expect("four bytes per slot"));
        if num == 0 {
            continue;
        }
        let start = u64::from(num >> 8);
        let len = u64::from(num & 255);
        if start < 2 || len == 0 || start + len > sectors {
            return Err(invalid(format!("invalid Anvil allocation in slot {slot}")));
        }
        allocations.push((start, start + len, slot));
    }
    allocations.sort_unstable();
    for pair in allocations.windows(2) {
        if pair[0].1 > pair[1].0 {
            return Err(invalid(format!(
                "overlapping Anvil allocations in slots {} and {}",
                pair[0].2, pair[1].2
            )));
        }
    }
    if let Some((reader, deep)) = deep {
        // The occupied slots are known from the header even when a payload
        // budget has been exhausted. Match the importer before any deep read.
        for &(_, _, slot) in &allocations {
            let (x, z) = slot_chunk_coords(coords, slot);
            if !morecore_server::game::persistent_level::terrain_import_chunk_in_bounds(x, z) {
                return Err(invalid(format!(
                    "chunk slot {slot} ({x}, {z}) is outside the world border"
                )));
            }
        }

        for &(start, end, slot) in &allocations {
            if deep.payload_budget.is_none() {
                deep.payload_budget = if deep.examined >= MAX_DEEP_RECORDS {
                    Some(PayloadBudget::RecordCount)
                } else if deep.bytes >= MAX_DEEP_BYTES {
                    Some(PayloadBudget::DecodedBytes)
                } else if deep.input_bytes >= MAX_DEEP_INPUT {
                    Some(PayloadBudget::InputBytes)
                } else {
                    None
                };
            }
            if deep.payload_budget.is_some() {
                break;
            }
            let remaining = (MAX_DEEP_BYTES - deep.bytes, MAX_DEEP_INPUT - deep.input_bytes);
            match reader
                .read(path, &mut file, (start, end, slot), coords, remaining)
                .map_err(|error| invalid(format!("chunk slot {slot}: {error}")))?
            {
                Payload::Valid {
                    compression,
                    version,
                    bytes,
                    input_bytes,
                    status,
                    matching_geometry,
                    duplicate_nbt,
                    full_retrogen,
                    invalid_biome_sections,
                    invalid_section_layout,
                    invalid_block_sections,
                    edit,
                    external,
                } => {
                    deep.examined += 1;
                    // Only the four supported marker IDs can produce decoded payloads.
                    deep.decoded_codecs[usize::from(compression - 1)] += 1;
                    deep.bytes += bytes;
                    deep.input_bytes += input_bytes;
                    *deep.versions.entry(version).or_insert(0) += 1;
                    match status {
                        ChunkStatus::Full => deep.full += 1,
                        ChunkStatus::Proto => {
                            deep.proto += 1;
                            deep.external_proto += usize::from(external);
                        }

                        ChunkStatus::Noncanonical => deep.noncanonical += 1,
                    }
                    deep.matching_geometry += usize::from(matching_geometry);
                    deep.duplicate_nbt += usize::from(duplicate_nbt);
                    deep.full_retrogen += usize::from(full_retrogen);
                    deep.invalid_biome_sections += usize::from(invalid_biome_sections);
                    deep.invalid_section_layout += usize::from(invalid_section_layout);
                    deep.invalid_block_sections += usize::from(invalid_block_sections);
                    if external {
                        deep.external += 1;
                        deep.sidecars_present += 1;
                        deep.sidecars_decoded += 1;
                    } else {
                        match edit {
                            EditEstimate::AllowedByMetadata => deep.without_edit_blocker += 1,
                            EditEstimate::ReadOnly(reason) => {
                                *deep.read_only.entry(reason).or_insert(0) += 1;
                                if matches!(status, ChunkStatus::Full) {
                                    let position = slot_chunk_coords(coords, slot);
                                    deep.read_only_full_examples
                                        .entry(reason)
                                        .and_modify(|previous| *previous = (*previous).min(position))
                                        .or_insert(position);
                                }
                            }
                            EditEstimate::Unknown => deep.edit_unknown += 1,
                            EditEstimate::NotApplicable => {}
                        }
                    }
                }
                Payload::Skipped {
                    sidecar,
                    custom_compression,
                } => {
                    deep.examined += 1;
                    deep.skipped += 1;
                    deep.custom_compression += usize::from(custom_compression);
                    if let Some(state) = sidecar {
                        deep.external += 1;
                        match state {
                            SidecarState::Present => deep.sidecars_present += 1,
                            SidecarState::Missing => deep.sidecars_missing += 1,
                            SidecarState::Invalid => deep.sidecars_invalid += 1,
                        }
                    }
                }
                Payload::Budget(budget) => {
                    deep.payload_budget = Some(budget);
                    break;
                }
            }
        }
    }
    Ok(Some(allocations.len()))
}

enum Payload {
    Valid {
        compression: u8,
        version: i32,
        bytes: usize,
        input_bytes: usize,
        status: ChunkStatus,
        matching_geometry: bool,
        duplicate_nbt: bool,
        full_retrogen: bool,
        invalid_biome_sections: bool,
        invalid_section_layout: bool,
        invalid_block_sections: bool,
        edit: EditEstimate,
        external: bool,
    },
    Skipped {
        sidecar: Option<SidecarState>,
        custom_compression: bool,
    },
    Budget(PayloadBudget),
}

#[derive(Clone, Copy)]
enum ChunkStatus {
    Full,
    Proto,
    Noncanonical,
}

enum EditEstimate {
    AllowedByMetadata,
    ReadOnly(&'static str),
    Unknown,
    NotApplicable,
}

struct DeepReader {
    expected_y_pos: i32,
    inflater: Decompressor,
    compressed: Vec<u8>,
    plain: Vec<u8>,
}

impl DeepReader {
    fn new(expected_y_pos: i32) -> Self {
        Self {
            expected_y_pos,
            inflater: Decompressor::new(),
            compressed: Vec::new(),
            plain: Vec::new(),
        }
    }

    fn read(
        &mut self,
        region_path: &Path,
        file: &mut File,
        (start, end, slot): (u64, u64, usize),
        (rx, rz): (i32, i32),
        (remaining, input_remaining): (usize, usize),
    ) -> io::Result<Payload> {
        file.seek(SeekFrom::Start(start * SECTOR))?;
        let mut header = [0; 5];
        file.read_exact(&mut header)?;
        let length = u32::from_be_bytes(header[..4].try_into().expect("fixed record length"));
        if length == 0 || u64::from(length) + 4 > (end - start) * SECTOR {
            return Err(invalid("Anvil record length exceeds its sector allocation"));
        }
        let marker = header[4];
        let compression = marker & 0x7f;
        if !matches!(compression, 1..=4 | 127) {
            return Err(invalid(format!("unknown Anvil compression marker {compression}")));
        }
        let external = marker & 0x80 != 0;
        let custom_compression = compression == 127;
        let (payload_len, sidecar) = if external {
            if length != 1 {
                return Err(invalid("Anvil external record contains inline payload"));
            }
            let skipped = |state| {
                Ok(Payload::Skipped {
                    sidecar: Some(state),
                    custom_compression,
                })
            };
            let Some(path) = external_sidecar_path(region_path, (rx, rz), slot) else {
                return skipped(SidecarState::Invalid);
            };
            let state = external_sidecar_state(&path);
            if custom_compression || !matches!(state, SidecarState::Present) {
                return skipped(state);
            }
            let Ok(source) = open_file(&path) else {
                return skipped(SidecarState::Invalid);
            };
            let size = source.metadata()?.len();
            if !(1..=MAX_SIDECAR_BYTES as u64).contains(&size) {
                return skipped(SidecarState::Invalid);
            }
            (size as usize, Some(source))
        } else {
            let payload_len = length as usize - 1;
            if payload_len == 0 {
                return Err(invalid("empty Anvil chunk payload"));
            }
            if custom_compression {
                return Ok(Payload::Skipped {
                    sidecar: None,
                    custom_compression,
                });
            }
            (payload_len, None)
        };
        if payload_len > input_remaining {
            return Ok(Payload::Budget(PayloadBudget::InputBytes));
        }
        if compression == 3 && payload_len > remaining {
            return Ok(Payload::Budget(PayloadBudget::DecodedBytes));
        }
        self.compressed.resize(payload_len, 0);
        if let Some(mut sidecar) = sidecar {
            sidecar.read_exact(&mut self.compressed)?;
            if sidecar.read(&mut [0])? != 0 {
                return Err(invalid("Anvil sidecar grew while being inspected"));
            }
        } else {
            file.read_exact(&mut self.compressed)?;
        }

        let lz4_plain;
        let nbt = match compression {
            1 | 2 => {
                let cap = remaining.min(MAX_CHUNK_NBT);
                self.plain.resize(self.plain.len().max(4096).min(cap), 0);
                let size = loop {
                    type Decode =
                        fn(&mut Decompressor, &[u8], &mut [u8]) -> Result<usize, DecompressionError>;
                    let decode: Decode = if compression == 1 {
                        Decompressor::gzip_decompress
                    } else {
                        Decompressor::zlib_decompress
                    };
                    if decode(
                        &mut self.inflater,
                        &self.compressed[..self.compressed.len() - 1],
                        &mut self.plain,
                    )
                    .is_ok()
                    {
                        return Err(invalid("unexpected bytes after the Anvil compressed stream"));
                    }
                    match decode(&mut self.inflater, &self.compressed, &mut self.plain) {
                        Ok(size) => break size,
                        Err(DecompressionError::BadData) => {
                            return Err(invalid("invalid Anvil compressed stream"));
                        }
                        Err(DecompressionError::InsufficientSpace) if self.plain.len() < cap => {
                            self.plain.resize((self.plain.len() * 2).min(cap), 0)
                        }
                        Err(DecompressionError::InsufficientSpace) if cap < MAX_CHUNK_NBT => {
                            return Ok(Payload::Budget(PayloadBudget::DecodedBytes));
                        }
                        Err(DecompressionError::InsufficientSpace) => {
                            return Err(invalid("decompressed Anvil payload exceeds 16 MiB"));
                        }
                    }
                };
                &self.plain[..size]
            }
            3 => self.compressed.as_slice(),
            4 => {
                let cap = remaining.min(MAX_CHUNK_NBT);
                lz4_plain = match decode_java_lz4(&self.compressed, cap) {
                    Ok(bytes) => bytes,
                    Err(WorldDiskError::InflatedLimit) if cap < MAX_CHUNK_NBT => {
                        return Ok(Payload::Budget(PayloadBudget::DecodedBytes));
                    }
                    Err(WorldDiskError::InflatedLimit) => {
                        return Err(invalid("decompressed Anvil payload exceeds 16 MiB"));
                    }
                    Err(error) => return Err(invalid(error.to_string())),
                };
                lz4_plain.as_slice()
            }
            _ => unreachable!("checked above"),
        };
        let mut input = nbt;
        let (_, root, duplicate_keys) = read_named_with_duplicates(
            &mut input,
            ReadLimits {
                max_depth: 64,
                max_bytes: MAX_CHUNK_NBT,
            },
        )
        .map_err(|error| invalid(format!("invalid chunk NBT: {error}")))?;
        if !input.is_empty() {
            return Err(invalid("unexpected bytes after chunk NBT"));
        }
        let Some(Tag::Int(version)) = root.get("DataVersion") else {
            return Err(invalid("missing or non-integer chunk DataVersion"));
        };
        if *version <= 0 {
            return Err(invalid("invalid chunk DataVersion"));
        }
        // Old saves (including 1.16.5) put coordinates in the Level compound.
        let chunk = if *version < 2844 {
            root.get_compound("Level").unwrap_or(&root)
        } else {
            &root
        };
        let (Some(Tag::Int(x)), Some(Tag::Int(z))) = (chunk.get("xPos"), chunk.get("zPos")) else {
            return Err(invalid("missing or non-integer chunk coordinates"));
        };
        let expected = slot_chunk_coords((rx, rz), slot);
        if (i64::from(*x), i64::from(*z)) != expected {
            return Err(invalid(format!(
                "chunk coordinates ({x}, {z}) do not match Anvil slot {expected:?}"
            )));
        }
        let status = if *version != DATA_VERSION_1_21_11 || duplicate_keys {
            ChunkStatus::Noncanonical
        } else {
            use morecore_world::worldgen_status::GenerationStage;
            match chunk
                .get_str("Status")
                .and_then(GenerationStage::from_stored_name)
            {
                Some(GenerationStage::Full) => ChunkStatus::Full,
                Some(_) => ChunkStatus::Proto,
                _ => ChunkStatus::Noncanonical,
            }
        };
        let matching_geometry = chunk.get("yPos") == Some(&Tag::Int(self.expected_y_pos));
        let edit = if external {
            EditEstimate::NotApplicable
        } else if duplicate_keys {
            EditEstimate::ReadOnly("duplicate NBT key")
        } else {
            match status {
                ChunkStatus::Full if matching_geometry => {
                    match morecore_server::game::world_disk::terrain_edit_blocker(chunk) {
                        Ok(Some(reason)) => EditEstimate::ReadOnly(reason),
                        Ok(None) => EditEstimate::AllowedByMetadata,
                        Err(_) => EditEstimate::Unknown,
                    }
                }
                ChunkStatus::Proto => EditEstimate::NotApplicable,
                ChunkStatus::Noncanonical | ChunkStatus::Full => EditEstimate::Unknown,
            }
        };
        // The reader only covers the three built-in dimension layouts.
        let height = if self.expected_y_pos == -4 {
            Dimension::Overworld.height()
        } else {
            Dimension::Nether.height()
        };
        let inspect_sections = matches!(status, ChunkStatus::Full) && matching_geometry;
        let min_y = self.expected_y_pos * 16;
        let invalid_section_layout = inspect_sections
            && morecore_world::chunk_nbt::validate_chunk_section_layout(chunk, min_y, height).is_err();
        let invalid_biome_sections = inspect_sections
            && !invalid_section_layout
            && morecore_world::chunk_nbt::validate_chunk_biome_data(chunk, min_y, height).is_err();
        let invalid_block_sections = inspect_sections
            && !invalid_section_layout
            && morecore_world::chunk_nbt::validate_chunk_block_data(chunk, min_y, height).is_err();
        Ok(Payload::Valid {
            compression,
            version: *version,
            bytes: nbt.len(),
            input_bytes: payload_len,
            status,
            matching_geometry,
            duplicate_nbt: duplicate_keys,
            invalid_biome_sections,
            invalid_section_layout,
            invalid_block_sections,
            full_retrogen: matches!(status, ChunkStatus::Full) && chunk.get("below_zero_retrogen").is_some(),
            edit,
            external,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use morecore_nbt::Compound;

    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = fs::canonicalize(std::env::temp_dir()).unwrap().join(format!(
                "morecore-world-inspect-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    fn level(root: &Path, version: i32) -> Vec<u8> {
        let data = Compound::new().with("DataVersion", version).with(
            "WorldGenSettings",
            Compound::new().with(
                "dimensions",
                Compound::new().with(
                    "minecraft:overworld",
                    Compound::new().with("generator", Compound::new().with("type", "minecraft:flat")),
                ),
            ),
        );
        let level = LevelData::from_root(String::new(), Compound::new().with("Data", data)).unwrap();
        let bytes = level.encode_gzip().unwrap();
        fs::write(root.join("level.dat"), &bytes).unwrap();
        bytes
    }

    #[test]
    fn auxiliary_region_counts_warn_of_side_data_without_reading_payloads() {
        let world = Temp::new();
        let level_bytes = level(&world.0, DATA_VERSION_1_21_11);
        let entities = world.0.join("entities");
        let nether_poi = world.0.join("DIM-1/poi");
        fs::create_dir(&entities).unwrap();
        fs::create_dir_all(&nether_poi).unwrap();
        fs::create_dir(world.0.join("DIM1")).unwrap();
        fs::write(world.0.join("DIM1/poi"), b"not a directory").unwrap();

        // Valid location table; payload lengths and code bytes are intentionally garbage.
        // A header-only scan must still count the records.
        let path = entities.join("r.-1.0.mca");
        let mut bytes = vec![0; 16384];
        bytes[..4].copy_from_slice(&[0, 0, 2, 1]);
        bytes[4092..4096].copy_from_slice(&[0, 0, 3, 1]);
        bytes[8192..].fill(255);
        fs::write(&path, &bytes).unwrap();
        fs::write(entities.join("r.1.0.mca"), b"invalid file size").unwrap();
        fs::write(entities.join("r.2.0.mca"), []).unwrap();
        fs::write(entities.join("r.03.0.mca"), []).unwrap();
        fs::write(entities.join("c.-1.0.mcc"), b"ignored payload").unwrap();
        let mut poi = vec![0; 12288];
        poi[4..8].copy_from_slice(&[0, 0, 2, 1]);
        fs::write(nether_poi.join("r.0.0.mca"), poi).unwrap();

        let report = inspect_deep(&world.0).unwrap();
        assert!(report.contains("minecraft:overworld entities (omitted by terrain-only import): 1 region headers, 2 occupied slots, 1 zero-byte placeholders, 1 invalid/unreadable headers, 1 invalid region names, 1 other entries not inspected; payloads not read."));
        assert!(report.contains("minecraft:the_nether poi (omitted by terrain-only import): 1 region headers, 1 occupied slots, 0 zero-byte placeholders, 0 invalid/unreadable headers, 0 invalid region names, 0 other entries not inspected; payloads not read."));
        assert!(report.contains("minecraft:the_end poi (omitted by terrain-only import): header scan unavailable: expected a directory; payloads not read."));
        assert!(!report.contains("minecraft:overworld poi (omitted"));
        assert!(
            !inspect(&world.0)
                .unwrap()
                .contains("omitted by terrain-only import")
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert_eq!(fs::read(world.0.join("level.dat")).unwrap(), level_bytes);
    }

    #[test]
    fn auxiliary_region_scan_marks_limits_only_when_entries_are_left() {
        let world = Temp::new();
        let dir = world.0.join("entities");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("r.0.0.mca"), [0; 8192]).unwrap();
        let exact = scan_auxiliary_regions(&dir, 1, 1).unwrap().unwrap();
        assert_eq!((exact.headers, exact.occupied, exact.limit), (1, 0, None));
        fs::write(dir.join("r.0.1.mca"), [0; 8192]).unwrap();
        let entry = scan_auxiliary_regions(&dir, 1, 3).unwrap().unwrap();
        assert_eq!(
            (entry.headers, entry.limit),
            (1, Some(RegionScanLimit::DirectoryEntries(1)))
        );
        let region = scan_auxiliary_regions(&dir, 3, 1).unwrap().unwrap();
        assert_eq!(
            (region.headers, region.limit),
            (1, Some(RegionScanLimit::RegionFiles(1)))
        );
    }

    fn player_fixture(uuid: u128, version: i32, dimension: &str) -> Compound {
        use morecore_nbt::List;
        Compound::new()
            .with("DataVersion", version)
            .with(
                "UUID",
                Tag::IntArray((0..4).rev().map(|word| (uuid >> (32 * word)) as i32).collect()),
            )
            .with("Pos", List::Double(vec![21.5, 64.0, -30.5]))
            .with("Rotation", List::Float(vec![48.0, -12.0]))
            .with("Dimension", dimension)
            .with("SelectedItemSlot", 0i32)
    }

    fn gzip_player(player: &Compound) -> Vec<u8> {
        let mut bytes = vec![];
        morecore_nbt::write_named(&mut bytes, "PrivatePlayerName", player).unwrap();
        let mut codec = libdeflater::Compressor::new(libdeflater::CompressionLvl::default());
        let mut compressed = vec![0; codec.gzip_compress_bound(bytes.len())];
        let size = codec.gzip_compress(&bytes, &mut compressed).unwrap();
        compressed.truncate(size);
        compressed
    }

    #[test]
    fn player_report_is_aggregate_read_only_and_distinguishes_compatibility() {
        use morecore_nbt::List;
        let world = Temp::new();
        assert!(
            inspect_players(&world.0)
                .unwrap()
                .contains("playerdata/ is absent")
        );
        let players = world.0.join("playerdata");
        fs::create_dir(&players).unwrap();
        let normal = "minecraft:overworld";
        let write = |path_uuid, player: Compound| {
            fs::write(
                players.join(format!("{}.dat", uuid_string(path_uuid))),
                gzip_player(&player),
            )
            .unwrap();
        };
        let secret = uuid_string(3547);
        let plain = player_fixture(3547, DATA_VERSION_1_21_11, normal)
            .with("EnderItems", List::Compound(Vec::new()))
            .with("XpLevel", 11i32)
            .with("respawn", Compound::new())
            .with("abilities", Compound::new())
            .with("private_extra", "do-not-print")
            .with("Health", 20f32);
        write(3547, plain);
        write(
            2,
            player_fixture(2, DATA_VERSION_1_21_11, normal).with(
                "Inventory",
                List::Compound(vec![
                    Compound::new()
                        .with("id", "minecraft:diamond")
                        .with("Slot", 0i8)
                        .with("count", 1i32)
                        .with(
                            "components",
                            Compound::new().with("minecraft:custom_data", "not-public"),
                        ),
                ]),
            ),
        );
        write(
            3,
            player_fixture(3, DATA_VERSION_1_21_11, "example:custom_dimension"),
        );
        write(4, player_fixture(13, DATA_VERSION_1_21_11, normal));
        write(5, player_fixture(5, DATA_VERSION_1_16_5, normal));
        write(6, player_fixture(6, DATA_VERSION_1_21_4, normal));
        write(7, player_fixture(7, 147, normal));
        fs::write(players.join(format!("{}.dat", uuid_string(8))), b"corrupt").unwrap();
        fs::write(players.join(format!("{}.dat_old", uuid_string(9))), b"ignored").unwrap();
        fs::write(players.join("missing-uuid.dat"), b"ignored").unwrap();
        fs::create_dir(players.join(format!("{}.dat", uuid_string(10)))).unwrap();
        let duplicate_root =
            player_fixture(11, DATA_VERSION_1_21_11, normal).with("Hotbar", List::Compound(Vec::new()));
        let mut raw = vec![];
        morecore_nbt::write_named(&mut raw, "", &duplicate_root).unwrap();
        raw.pop().unwrap(); // append a duplicate root key before the END tag.
        raw.extend([3, 0, 11]);
        raw.extend(b"DataVersion");
        raw.extend(DATA_VERSION_1_21_11.to_be_bytes());
        raw.push(0);
        let mut codec = libdeflater::Compressor::new(libdeflater::CompressionLvl::default());
        let mut compressed = vec![0; codec.gzip_compress_bound(raw.len())];
        let size = codec.gzip_compress(&raw, &mut compressed).unwrap();
        fs::write(
            players.join(format!("{}.dat", uuid_string(11))),
            &compressed[..size],
        )
        .unwrap();
        let oversize = players.join(format!("{}.dat", uuid_string(12)));
        File::create(oversize)
            .unwrap()
            .set_len(MAX_PLAYER_FILE_BYTES + 1)
            .unwrap();
        let snapshot = || {
            fs::read_dir(&players)
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    let meta = entry.metadata().unwrap();
                    (entry.file_name(), (meta.len(), meta.modified().unwrap()))
                })
                .collect::<BTreeMap<_, _>>()
        };
        let before = snapshot();
        let report = inspect_players(&world.0).unwrap();
        assert_eq!(snapshot(), before);
        assert!(
            report.contains("Candidate UUID.dat files: 11; ignored other names: 2"),
            "{report}"
        );
        assert!(
            report.contains("matching filename UUID: 4; plain subset candidates: 1"),
            "{report}"
        );
        assert!(report.contains("opaque inventory/equipment 1; custom dimension 1; duplicate NBT keys 1; invalid opt-in vitals 1"), "{report}");
        assert!(
            report.contains("Java 1.16.5 1; Java 1.21.4 1; other 1"),
            "{report}"
        );
        assert!(
            report.contains(
                "invalid/corrupt 1; filename UUID mismatch 1; oversized 1; unreadable/nonregular entries 1"
            ),
            "{report}"
        );
        assert!(
            report.contains("ender inventory 1; experience 1; respawn 1; abilities 1; other 2"),
            "{report}"
        );
        for private in [
            secret.as_str(),
            "PrivatePlayerName",
            "minecraft:diamond",
            "do-not-print",
            "custom_dimension",
            "not-public",
        ] {
            assert!(!report.contains(private), "{report}");
        }
    }

    #[test]
    fn inspected_player_aliases_are_grouped_without_changing_staging_filename_parser() {
        let lower = uuid_string(0xdead_beef);
        let canonical = format!("{lower}.dat");
        let alias = format!("{}.DAT", lower.to_ascii_uppercase());
        assert_eq!(
            inspected_player_name(Path::new(&canonical)),
            Some((0xdead_beef, true))
        );
        assert_eq!(
            inspected_player_name(Path::new(&alias)),
            Some((0xdead_beef, false))
        );
        assert_eq!(player_filename_uuid(Path::new(&alias)), None);
        assert!(inspected_player_name(Path::new("other.DAT")).is_none());
    }

    #[test]
    fn player_report_distinguishes_strict_staging_payload_from_broad_plain_count() {
        use morecore_nbt::List;

        let root = Temp::new();
        let source = root.0.join("source");
        fs::create_dir(&source).unwrap();
        let level_bytes = level(&source, DATA_VERSION_1_21_11);
        let players = source.join("playerdata");
        fs::create_dir(&players).unwrap();
        let plain_inventory = || List::Compound(Vec::new());
        let byte_fixtures = [
            (
                1,
                player_fixture(1, DATA_VERSION_1_21_11, "minecraft:overworld")
                    .with("Inventory", plain_inventory()),
            ),
            (2, player_fixture(2, DATA_VERSION_1_21_11, "minecraft:overworld")),
            (
                3,
                player_fixture(3, DATA_VERSION_1_21_11, "minecraft:the_nether")
                    .with("Inventory", plain_inventory()),
            ),
            (
                4,
                player_fixture(4, DATA_VERSION_1_21_11, "minecraft:overworld")
                    .with("Inventory", plain_inventory())
                    .with("Health", 20f32),
            ),
        ]
        .map(|(id, root)| {
            (
                players.join(format!("{}.dat", uuid_string(id))),
                gzip_player(&root),
            )
        });
        for (path, bytes) in &byte_fixtures {
            fs::write(path, bytes).unwrap();
        }
        let report = inspect_players(&source).unwrap();
        assert!(
            report.contains("matching filename UUID: 4; plain subset candidates: 4"),
            "{report}"
        );
        assert!(report.contains("Strict standalone-stage payload candidates among sampled profiles: 1; source level, complete set and destination not checked by this count."), "{report}");
        let destination = root.0.join("stage");
        let refused = crate::world_player_stage::stage(&source, &destination, false).unwrap_err();
        for reason in [
            "Eligible profiles: 1",
            "no strict component-free inventory proof: 1",
            "non-Overworld profile: 1",
            "invalid saved vitals: 1",
        ] {
            assert!(refused.contains(reason), "{refused}");
        }
        assert!(!report.contains(&uuid_string(2)) && !refused.contains(&uuid_string(2)));
        assert!(!destination.exists());
        assert_eq!(fs::read(source.join("level.dat")).unwrap(), level_bytes);
        for (path, bytes) in byte_fixtures {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    fn player_report_excludes_concatenated_gzip_without_counting_first_member() {
        let world = Temp::new();
        let players = world.0.join("playerdata");
        fs::create_dir(&players).unwrap();
        let plain = |id| gzip_player(&player_fixture(id, DATA_VERSION_1_21_11, "minecraft:overworld"));
        let valid = plain(1);
        let member = plain(2);
        let concatenated = [member.as_slice(), member.as_slice()].concat();
        let filename = |id| players.join(format!("{}.dat", uuid_string(id)));
        fs::write(filename(1), &valid).unwrap();
        fs::write(filename(2), &concatenated).unwrap();
        let report = inspect_players(&world.0).unwrap();
        assert!(report.contains("matching filename UUID: 1; plain subset candidates: 1"));
        assert!(report.contains("Trailing or concatenated gzip exclusions: 1."));
        assert!(!report.contains(&uuid_string(2)));
        assert_eq!(fs::read(filename(1)).unwrap(), valid);
        assert_eq!(fs::read(filename(2)).unwrap(), concatenated);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn player_report_excludes_every_ambiguous_path_before_decoding() {
        let world = Temp::new();
        let players = world.0.join("playerdata");
        fs::create_dir(&players).unwrap();
        let uuid = 0xdead_beef;
        let name = uuid_string(uuid);
        let canonical = players.join(format!("{name}.dat"));
        let alias = players.join(format!("{}.DAT", name.to_ascii_uppercase()));
        let plain = |id| gzip_player(&player_fixture(id, DATA_VERSION_1_21_11, "minecraft:overworld"));
        let duplicate = plain(uuid);
        fs::write(&canonical, &duplicate).unwrap();
        let mut alias_file = match OpenOptions::new().write(true).create_new(true).open(&alias) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return,
            Err(error) => panic!("alias fixture: {error}"),
        };
        use std::io::Write as _;
        alias_file.write_all(b"do not decode alias").unwrap();
        drop(alias_file);
        let noncanonical_uuid = 0xcafe_aefe;
        let noncanonical = players.join(format!("{}.DAT", uuid_string(noncanonical_uuid)));
        let single = plain(noncanonical_uuid);
        fs::write(&noncanonical, &single).unwrap();
        let control = players.join(format!("{}.dat", uuid_string(5000)));
        let unique = plain(5000);
        fs::write(&control, &unique).unwrap();
        let report = inspect_players(&world.0).unwrap();
        assert!(report.contains("1 ambiguous UUID groups (2 files); 1 lone noncanonical names."));
        assert!(report.contains("matching filename UUID: 1; plain subset candidates: 1"));
        assert!(report.contains("invalid/corrupt 0"));
        assert!(!report.contains(&name) && !report.contains(&name.to_ascii_uppercase()));
        assert_eq!(fs::read(canonical).unwrap(), duplicate);
        assert_eq!(fs::read(alias).unwrap(), b"do not decode alias");
        assert_eq!(fs::read(noncanonical).unwrap(), single);
        assert_eq!(fs::read(control).unwrap(), unique);
    }

    #[test]
    fn player_scan_caps_requested_samples_and_rejects_linked_files() {
        let world = Temp::new();
        let players = world.0.join("playerdata");
        fs::create_dir(&players).unwrap();
        for index in 1..=MAX_PLAYER_RECORDS + 1 {
            fs::write(
                players.join(format!("{}.dat", uuid_string(index as u128))),
                b"corrupt",
            )
            .unwrap();
        }
        let report = inspect_players(&world.0).unwrap();
        assert!(report.contains(
            "Candidate UUID.dat files: 513; ignored other names: 0; not sampled: 1; directory capped: false"
        ));
        assert!(report.contains("invalid/corrupt 512"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let other = Temp::new();
            let target = other.0.join("must-not-be-read.dat");
            let id = uuid_string(1);
            fs::write(&target, b"private").unwrap();
            let fixture = players.join(format!("{id}.dat"));
            fs::remove_file(&fixture).unwrap();
            symlink(&target, &fixture).unwrap();
            let report = inspect_players(&world.0).unwrap();
            assert!(report.contains("invalid/corrupt 511"));
            assert!(report.contains("unreadable/nonregular entries 1"));
            assert!(!report.contains("must-not-be-read.dat") && !report.contains(&id));
        }
    }

    #[test]
    fn world_inspection_rejects_level_input_growth_past_the_read_limit() {
        let at_limit = io::repeat(0).take(MAX_LEVEL_BYTES);
        assert_eq!(
            read_bounded_level_bytes(at_limit).unwrap().len() as u64,
            MAX_LEVEL_BYTES
        );
        let mut growing = io::repeat(0).take(MAX_LEVEL_BYTES + 2);
        let error = read_bounded_level_bytes(&mut growing).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(growing.limit(), 1);
    }

    #[test]
    fn recognized_world_headers_are_counted_without_writes() {
        let root = Temp::new();
        let original_level = level(&root.0, DATA_VERSION_1_21_11);
        let nether = root.0.join("DIM-1/region");
        fs::create_dir_all(&nether).unwrap();
        let region = nether.join("r.-1.0.mca");
        let mut bytes = vec![0; 3 * SECTOR as usize];
        bytes[4..8].copy_from_slice(&0x0201u32.to_be_bytes());
        fs::write(&region, &bytes).unwrap();
        let report = inspect(&root.0).unwrap();
        assert!(report.contains("DataVersion: 4671"));
        assert!(report.contains("Generator \"minecraft:overworld\": \"minecraft:flat\""));
        assert!(report.contains("region headers: 1; chunk records: 1"));
        assert!(report.contains("directory missing"));
        assert!(report.contains("does not import"));
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), original_level);
        assert_eq!(fs::read(region).unwrap(), bytes);
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
    }

    #[test]
    fn missing_corrupt_and_older_worlds_do_not_start_or_mutate_a_world() {
        let root = Temp::new();
        let missing = root.0.join("not-present");
        assert!(inspect(&missing).unwrap_err().contains("missing"));
        assert!(!missing.exists());
        assert!(inspect(&root.0).unwrap_err().contains("level.dat"));
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0);

        fs::write(root.0.join("level.dat"), b"broken gzip").unwrap();
        assert!(inspect(&root.0).unwrap_err().contains("gzip"));
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), b"broken gzip");

        for version in [DATA_VERSION_1_16_5, DATA_VERSION_1_21_4] {
            let bytes = level(&root.0, version);
            assert!(inspect(&root.0).unwrap().contains("conversion required"));
            assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), bytes);
        }
    }

    #[test]
    fn invalid_anvil_allocations_are_not_reported_as_chunks() {
        let root = Temp::new();
        level(&root.0, DATA_VERSION_1_21_11);
        let region_dir = root.0.join("region");
        fs::create_dir(&region_dir).unwrap();
        let region = region_dir.join("r.0.-1.mca");
        let mut bytes = vec![0; 4 * SECTOR as usize];
        bytes[..4].copy_from_slice(&0x0202u32.to_be_bytes());
        bytes[4..8].copy_from_slice(&0x0301u32.to_be_bytes());
        fs::write(&region, &bytes).unwrap();
        assert!(inspect(&root.0).unwrap_err().contains("overlapping"));
        bytes[4..8].copy_from_slice(&0x0401u32.to_be_bytes());
        fs::write(&region, &bytes).unwrap();
        assert!(inspect(&root.0).unwrap_err().contains("invalid Anvil allocation"));
        assert_eq!(fs::read(region).unwrap(), bytes);
    }

    fn chunk_nbt(version: i32, x: i32, z: i32) -> Vec<u8> {
        let coords = Compound::new().with("xPos", x).with("zPos", z);
        let root = if version == DATA_VERSION_1_16_5 {
            Compound::new().with("Level", coords)
        } else {
            coords
        }
        .with("DataVersion", version);
        let mut bytes = Vec::new();
        morecore_nbt::write_named(&mut bytes, "", &root).unwrap();
        bytes
    }

    fn set_record(region: &mut [u8], slot: usize, sector: usize, marker: u8, data: &[u8]) {
        let location = ((sector as u32) << 8) | 1;
        region[slot * 4..slot * 4 + 4].copy_from_slice(&location.to_be_bytes());
        let start = sector * SECTOR as usize;
        region[start..start + 4].copy_from_slice(&(data.len() as u32 + 1).to_be_bytes());
        region[start + 4] = marker;
        region[start + 5..start + 5 + data.len()].copy_from_slice(data);
    }

    #[test]
    fn region_scan_reports_which_limit_stopped_directory_traversal() {
        let root = Temp::new();
        let data = vec![0; 2 * SECTOR as usize];
        for name in ["r.0.0.mca", "r.1.0.mca"] {
            fs::write(root.0.join(name), &data).unwrap();
        }

        for (entry_limit, region_limit, expected, label) in [
            (
                1,
                2,
                Some(RegionScanLimit::DirectoryEntries(1)),
                "directory-entry limit 1",
            ),
            (2, 1, Some(RegionScanLimit::RegionFiles(1)), "region-file limit 1"),
            (2, 2, None, ""),
        ] {
            let stats = scan_regions_with_limits(&root.0, true, -4, entry_limit, region_limit)
                .unwrap()
                .unwrap();
            assert_eq!(stats.scan_limit, expected);
            let report = stats.to_string();
            assert_eq!(report.contains("partial:"), expected.is_some(), "{report}");
            assert!(report.contains(label), "{report}");
            assert_eq!(stats.files, if expected.is_some() { 1 } else { 2 });
        }
        assert_eq!(fs::read(root.0.join("r.0.0.mca")).unwrap(), data);
        assert_eq!(fs::read(root.0.join("r.1.0.mca")).unwrap(), data);
    }

    #[test]
    fn deep_inspection_reports_extra_terrain_entries_separately_from_sidecars() {
        let root = Temp::new();
        let hidden = root.0.join(".DS_Store");
        let archive = root.0.join("r.0.0.mca.backup");
        let directory = root.0.join("nested");
        fs::write(&hidden, b"not terrain").unwrap();
        fs::write(&archive, b"keep backup").unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(root.0.join("c.0.0.mcc"), b"orphan").unwrap();
        let shallow = scan_regions(&root.0, false, -4).unwrap().unwrap();
        assert!(!shallow.to_string().contains("unsupported"));
        let deep = scan_regions(&root.0, true, -4).unwrap().unwrap();
        let diagnostics = deep.deep.as_ref().unwrap();
        assert_eq!(diagnostics.unsupported_terrain_entries, 3);
        assert_eq!(diagnostics.unreferenced_sidecars, 1);
        assert_eq!(diagnostics.noncanonical_sidecars, 0);
        assert!(
            deep.to_string()
                .contains("3 unsupported terrain directory entries")
        );
        let mut report = String::new();
        write_readiness(
            &mut report,
            "minecraft:overworld",
            Some(DATA_VERSION_1_21_11),
            true,
            &deep,
            -4,
        );
        assert!(report.contains("unsupported entries in terrain directory; import refuses"));
        assert_eq!(fs::read(hidden).unwrap(), b"not terrain");
        assert_eq!(fs::read(archive).unwrap(), b"keep backup");
        assert!(directory.is_dir());
    }

    #[test]
    fn deep_inspection_reports_invalid_external_sidecar_names_without_opening_them() {
        let root = Temp::new();
        let bad = [
            "c.+0.0.mcc",
            "c.01.0.mcc",
            "c.-0.0.mcc",
            "c.0.1875000.mcc",
            "c.0.0.MCC",
            "bad.mcc",
        ];
        for name in bad {
            fs::write(root.0.join(name), b"preserve me").unwrap();
        }
        let canonical = root.0.join("c.-1875000.0.mcc");
        fs::write(&canonical, b"canonical edge").unwrap();
        let stats = scan_regions(&root.0, true, -4).unwrap().unwrap();
        let deep = stats.deep.as_ref().unwrap();
        assert_eq!(deep.noncanonical_sidecars, bad.len());
        assert_eq!(deep.unreferenced_sidecars, 1);
        assert!(stats.to_string().contains("6 invalid external sidecar filenames"));
        let mut report = String::new();
        write_readiness(
            &mut report,
            "minecraft:overworld",
            Some(DATA_VERSION_1_21_11),
            true,
            &stats,
            -4,
        );
        assert!(report.contains("invalid external sidecar filenames; import refuses"));
        for name in bad {
            assert_eq!(fs::read(root.0.join(name)).unwrap(), b"preserve me");
        }
        assert_eq!(fs::read(canonical).unwrap(), b"canonical edge");
    }

    #[test]
    fn deep_counts_zero_byte_vanilla_placeholders_separately_and_keeps_real_records() {
        let root = Temp::new();
        let original_level = level(&root.0, DATA_VERSION_1_21_11);
        let dir = root.0.join("region");
        fs::create_dir(&dir).unwrap();
        let empty = dir.join("r.0.-1.mca");
        fs::write(&empty, []).unwrap();
        let nonempty = dir.join("r.-1.0.mca");
        let raw = chunk_nbt(DATA_VERSION_1_21_11, -32, 0);
        let mut region = vec![0; 3 * SECTOR as usize];
        set_record(&mut region, 0, 2, 3, &raw);
        fs::write(&nonempty, &region).unwrap();

        let report = inspect_deep(&root.0).unwrap();
        assert!(report.contains("region headers: 1; chunk records: 1"));
        assert!(report.contains("DataVersions {4671: 1}"));
        assert!(report.contains("; zero-byte placeholders: 1"));
        assert!(inspect(&root.0).unwrap_err().contains("invalid Anvil file size"));
        assert_eq!(fs::read(&empty).unwrap(), Vec::<u8>::new());
        assert_eq!(fs::read(&nonempty).unwrap(), region);
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), original_level);
    }

    #[test]
    fn deep_refuses_partial_headers_bad_region_names_and_nonregular_placeholders() {
        let root = Temp::new();
        level(&root.0, DATA_VERSION_1_21_11);
        let dir = root.0.join("region");
        fs::create_dir(&dir).unwrap();
        let canonical = dir.join("r.0.0.mca");
        for size in [1, 4096, 8191] {
            fs::write(&canonical, vec![0; size]).unwrap();
            assert!(
                inspect_deep(&root.0)
                    .unwrap_err()
                    .contains("invalid Anvil file size")
            );
        }
        fs::remove_file(&canonical).unwrap();
        for bad in [
            "r.+0.0.mca",
            "r.00.0.mca",
            "r.-0.0.mca",
            "map.mca",
            "r.x.0.mca",
            "r.0.0.MCA",
        ] {
            let path = dir.join(bad);
            fs::write(&path, []).unwrap();
            assert!(
                inspect_deep(&root.0)
                    .unwrap_err()
                    .contains("invalid Anvil region filename")
            );
            fs::remove_file(path).unwrap();
        }
        fs::create_dir(&canonical).unwrap();
        assert!(inspect_deep(&root.0).unwrap_err().contains("regular file"));
        fs::remove_dir(&canonical).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let file = root.0.join("zero");
            fs::write(&file, []).unwrap();
            symlink(&file, &canonical).unwrap();
            assert!(inspect_deep(&root.0).unwrap_err().contains("symbolic links"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn external_sidecar_metadata_does_not_follow_the_target() {
        use std::os::unix::fs::symlink;

        let root = Temp::new();
        let other = root.0.join("other");
        fs::write(&other, b"not chunk data").unwrap();
        let region = root.0.join("r.-1.0.mca");
        let sidecar = root.0.join("c.-1.1.mcc"); // Region (-1, 0), slot x=31, z=1.
        assert!(matches!(
            external_sidecar_state(&external_sidecar_path(&region, (-1, 0), 63).unwrap()),
            SidecarState::Missing
        ));
        symlink(other, &sidecar).unwrap();
        assert!(matches!(
            external_sidecar_state(&external_sidecar_path(&region, (-1, 0), 63).unwrap()),
            SidecarState::Invalid
        ));
        fs::remove_file(&sidecar).unwrap();
        fs::write(&sidecar, b"metadata only").unwrap();
        assert!(matches!(
            external_sidecar_state(&external_sidecar_path(&region, (-1, 0), 63).unwrap()),
            SidecarState::Present
        ));
        fs::OpenOptions::new()
            .write(true)
            .open(&sidecar)
            .unwrap()
            .set_len(MAX_SIDECAR_BYTES as u64 + 1)
            .unwrap();
        assert!(matches!(
            external_sidecar_state(&external_sidecar_path(&region, (-1, 0), 63).unwrap()),
            SidecarState::Invalid
        ));
    }

    #[test]
    fn deep_counts_actual_versions_and_codecs_without_charging_missing_sidecars() {
        let root = Temp::new();
        let original_level = level(&root.0, DATA_VERSION_1_21_11);
        fs::create_dir(root.0.join("region")).unwrap();
        let path = root.0.join("region/r.-1.0.mca");
        let mut region = vec![0; 6 * SECTOR as usize];
        let mut codec = libdeflater::Compressor::new(libdeflater::CompressionLvl::default());
        let mut compressed = vec![0; 4096];
        let nbt = chunk_nbt(DATA_VERSION_1_21_11, -32, 0);
        let written = codec.zlib_compress(&nbt, &mut compressed).unwrap();
        set_record(&mut region, 0, 2, 2, &compressed[..written]);
        let nbt = chunk_nbt(DATA_VERSION_1_16_5, -31, 0);
        let written = codec.gzip_compress(&nbt, &mut compressed).unwrap();
        set_record(&mut region, 1, 3, 1, &compressed[..written]);
        let raw = chunk_nbt(DATA_VERSION_1_21_4, -30, 0);
        set_record(&mut region, 2, 4, 3, &raw);
        set_record(&mut region, 3, 5, 0x82, &[]);
        fs::write(&path, &region).unwrap();
        let report = inspect_deep(&root.0).unwrap();
        assert!(report.contains("mixed DataVersions"));
        assert!(report.contains("{2586: 1, 4189: 1, 4671: 1}"));
        assert!(report.contains("partial sample"));
        assert!(report.contains("1 skipped (external"));
        assert!(
            report.contains("decoded codecs: gzip 1, zlib 1, raw 1, Java LZ4 0"),
            "{report}"
        );
        assert_eq!(fs::read(path).unwrap(), region);
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), original_level);
    }

    #[test]
    fn deep_inspection_decodes_external_chunk_but_does_not_mark_it_editable() {
        let root = Temp::new();
        level(&root.0, DATA_VERSION_1_21_11);
        let terrain = root.0.join("region");
        fs::create_dir(&terrain).unwrap();
        let region_path = terrain.join("r.-1.0.mca");
        let sidecar_path = terrain.join("c.-32.0.mcc");
        let mut region = vec![0; 3 * SECTOR as usize];
        set_record(&mut region, 0, 2, 0x83, &[]);
        fs::write(&region_path, &region).unwrap();
        let mut payload = Vec::new();
        let full = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("xPos", -32i32)
            .with("zPos", 0i32)
            .with("yPos", -4i32)
            .with("Status", "minecraft:full")
            .with("sections", morecore_nbt::List::End);
        morecore_nbt::write_named(&mut payload, "", &full).unwrap();
        fs::write(&sidecar_path, &payload).unwrap();

        let report = inspect_deep(&root.0).unwrap();
        assert!(report.contains("1 valid payloads, 0 skipped"));
        assert!(report.contains("external sidecars: 1 present, 1 decoded, 0 missing"));
        assert!(
            report.contains("decoded codecs: gzip 0, zlib 0, raw 1, Java LZ4 0"),
            "{report}"
        );
        assert!(report.contains("0 inline FULL without detected blocker"));
        assert!(report.contains("1 external (read-only"));
        assert_eq!(fs::read(region_path).unwrap(), region);
        assert_eq!(fs::read(&sidecar_path).unwrap(), payload);
        fs::write(&sidecar_path, chunk_nbt(DATA_VERSION_1_21_11, -31, 0)).unwrap();
        assert!(
            inspect_deep(&root.0)
                .unwrap_err()
                .contains("do not match Anvil slot")
        );
    }

    #[test]
    fn deep_inspection_reports_sidecars_without_matching_external_slots() {
        let root = Temp::new();
        let region = root.0.join("r.-1.0.mca");
        let body = |x| {
            Compound::new()
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("xPos", x)
                .with("zPos", 0i32)
                .with("yPos", -4i32)
                .with("Status", "minecraft:full")
        };
        let encode = |x| {
            let mut raw = Vec::new();
            morecore_nbt::write_named(&mut raw, "", &body(x)).unwrap();
            raw
        };
        let mut records = vec![0; 4 * SECTOR as usize];
        set_record(&mut records, 0, 2, 0x83, &[]);
        set_record(&mut records, 1, 3, 3, &encode(-31i32));
        fs::write(&region, &records).unwrap();
        let owned = encode(-32i32);
        for (name, data) in [
            ("c.-32.0.mcc", owned.as_slice()), // matching external
            ("c.-31.0.mcc", &[7][..]),         // inline, not external
            ("c.-30.0.mcc", &[8][..]),         // unused slot
            ("c.0.0.mcc", &[9][..]),           // no matching region file
        ] {
            fs::write(root.0.join(name), data).unwrap();
        }
        let stats = scan_regions(&root.0, true, -4).unwrap().unwrap();
        let deep = stats.deep.as_ref().unwrap();
        assert_eq!((deep.sidecars_decoded, deep.unreferenced_sidecars), (1, 3));
        assert!(stats.to_string().contains("3 unreferenced external sidecars"));
        let mut report = String::new();
        write_readiness(
            &mut report,
            "minecraft:overworld",
            Some(DATA_VERSION_1_21_11),
            true,
            &stats,
            -4,
        );
        assert!(report.contains("unreferenced external sidecars; import refuses"));
        assert!(
            !scan_regions(&root.0, false, -4)
                .unwrap()
                .unwrap()
                .to_string()
                .contains("sidecar")
        );
        assert_eq!(fs::read(region).unwrap(), records);
        assert_eq!(fs::read(root.0.join("c.-32.0.mcc")).unwrap(), owned);
        assert_eq!(fs::read(root.0.join("c.-31.0.mcc")).unwrap(), [7]);
        assert_eq!(fs::read(root.0.join("c.-30.0.mcc")).unwrap(), [8]);
        assert_eq!(fs::read(root.0.join("c.0.0.mcc")).unwrap(), [9]);
    }

    #[test]
    fn deep_readiness_reports_observed_version_mismatches_before_sampling_uncertainty() {
        let cases = [
            (
                DATA_VERSION_1_21_4,
                DATA_VERSION_1_21_11,
                "noncanonical DataVersion",
            ),
            (
                DATA_VERSION_1_21_11,
                DATA_VERSION_1_16_5,
                "noncanonical DataVersion",
            ),
            (
                DATA_VERSION_1_21_11,
                DATA_VERSION_1_21_11,
                "partial sample; readiness unknown",
            ),
        ];
        for (level_version, observed_version, expected) in cases {
            let stats = RegionStats {
                records: 2,
                scan_limit: Some(RegionScanLimit::RegionFiles(MAX_REGIONS_PER_DIMENSION)),
                deep: Some(DeepStats {
                    examined: 1,
                    versions: BTreeMap::from([(observed_version, 1)]),
                    ..DeepStats::default()
                }),
                ..RegionStats::default()
            };
            let mut report = String::new();
            write_readiness(
                &mut report,
                "minecraft:overworld",
                Some(level_version),
                true,
                &stats,
                -4,
            );
            assert!(report.contains(&format!("readiness: {expected};")), "{report}");
            assert!(stats.to_string().contains("1 not sampled"));
        }
    }

    #[test]
    fn deep_readiness_keeps_confirmed_level_and_nbt_blockers_in_partial_scans() {
        for (pregen_level_ready, duplicate_nbt, full_retrogen, expected) in [
            (false, 0, 0, "source level metadata blocked"),
            (true, 1, 0, "ambiguous duplicate NBT keys; import refuses"),
            (false, 1, 0, "source level metadata blocked"),
            (true, 0, 0, "partial sample; readiness unknown"),
            (
                true,
                0,
                1,
                "FULL records retain below_zero_retrogen; import refuses",
            ),
            (false, 0, 1, "source level metadata blocked"),
        ] {
            let stats = RegionStats {
                records: 2,
                scan_limit: Some(RegionScanLimit::RegionFiles(MAX_REGIONS_PER_DIMENSION)),
                deep: Some(DeepStats {
                    examined: 1,
                    matching_geometry: 1,
                    duplicate_nbt,
                    full_retrogen,
                    versions: BTreeMap::from([(DATA_VERSION_1_21_11, 1)]),
                    ..DeepStats::default()
                }),
                ..RegionStats::default()
            };
            let mut report = String::new();
            write_readiness(
                &mut report,
                "minecraft:overworld",
                Some(DATA_VERSION_1_21_11),
                pregen_level_ready,
                &stats,
                -4,
            );
            assert!(report.contains(&format!("readiness: {expected};")), "{report}");
            let formatted = stats.to_string();
            assert!(formatted.contains("1 not sampled"), "{formatted}");
            assert_eq!(
                formatted.contains("1 payloads with duplicate NBT keys"),
                duplicate_nbt != 0
            );
            assert_eq!(
                formatted.contains("FULL records with below_zero_retrogen: 1"),
                full_retrogen != 0
            );
        }
    }

    #[test]
    fn deep_readiness_keeps_known_bad_border_in_partial_scan() {
        let stats = RegionStats {
            border_blocker: true,
            records: 2,
            scan_limit: Some(RegionScanLimit::RegionFiles(MAX_REGIONS_PER_DIMENSION)),
            deep: Some(DeepStats {
                examined: 1,
                full: 1,
                matching_geometry: 1,
                versions: BTreeMap::from([(DATA_VERSION_1_21_11, 1)]),
                ..DeepStats::default()
            }),
            ..RegionStats::default()
        };
        let mut report = String::new();
        write_readiness(
            &mut report,
            "minecraft:the_end",
            Some(DATA_VERSION_1_21_11),
            true,
            &stats,
            0,
        );
        assert!(report.contains("readiness: world border SavedData blocked; import refuses"));
        assert!(stats.to_string().contains("1 not sampled"));
    }

    #[test]
    fn edit_estimate_counts_external_proto_only_in_the_external_bucket() {
        let deep = DeepStats {
            examined: 4,
            proto: 2,
            external: 1,
            external_proto: 1,
            sidecars_decoded: 1,
            read_only: BTreeMap::from([("duplicate NBT key", 1)]),
            without_edit_blocker: 1,
            ..DeepStats::default()
        };
        let region = RegionStats {
            records: 5,
            ..RegionStats::default()
        };
        let mut report = String::new();
        write_edit_estimate(&mut report, "minecraft:overworld", &region, &deep);
        assert!(report.contains("1 restricted inline records"));
        assert!(report.contains("1 inline FULL without detected blocker"));
        assert!(report.contains("1 external (read-only; eligible FULL records require pregen-only import)"));
        assert!(report.contains("1 known inline proto not applicable; 1 not sampled"));
    }

    #[test]
    fn deep_readiness_keeps_known_external_proto_blocker_in_partial_scan() {
        let mut stats = RegionStats {
            records: 3,
            scan_limit: Some(RegionScanLimit::RegionFiles(MAX_REGIONS_PER_DIMENSION)),
            deep: Some(DeepStats {
                examined: 2,
                full: 1,
                proto: 1,
                matching_geometry: 2,
                external: 1,
                sidecars_present: 1,
                sidecars_decoded: 1,
                versions: BTreeMap::from([(DATA_VERSION_1_21_11, 2)]),
                ..DeepStats::default()
            }),
            ..RegionStats::default()
        };
        let report = |stats: &RegionStats| {
            let mut report = String::new();
            write_readiness(
                &mut report,
                "minecraft:overworld",
                Some(DATA_VERSION_1_21_11),
                true,
                stats,
                -4,
            );
            report
        };
        assert!(report(&stats).contains("readiness: partial sample; readiness unknown"));
        stats.deep.as_mut().unwrap().external_proto = 1;
        assert!(report(&stats).contains("readiness: unfinished external chunks; import refuses"));
        assert!(stats.to_string().contains("known unfinished external chunks: 1"));
        assert!(stats.to_string().contains("1 not sampled"));
        let deep = stats.deep.as_mut().unwrap();
        deep.external_proto = 0;
        deep.invalid_biome_sections = 1;
        assert!(report(&stats).contains("readiness: incompatible biome section data; import refuses"));
        assert!(
            stats
                .to_string()
                .contains("FULL records with incompatible biome section data: 1")
        );
        let deep = stats.deep.as_mut().unwrap();
        deep.invalid_biome_sections = 0;
        deep.invalid_block_sections = 1;
        assert!(report(&stats).contains("readiness: incompatible block section data; import refuses"));
        assert!(
            stats
                .to_string()
                .contains("FULL records with incompatible block section data: 1")
        );
    }

    #[test]
    fn deep_readiness_distinguishes_blocked_sidecars_from_custom_compression() {
        let root = Temp::new();
        let region = root.0.join("r.0.0.mca");
        let sidecar = root.0.join("c.0.0.mcc");
        let mut bytes = vec![0; 3 * SECTOR as usize];
        for (marker, data, expected, missing, invalid) in [
            (
                0x82,
                None,
                "missing referenced external sidecars; import refuses",
                1,
                0,
            ),
            (
                0x82,
                Some(&[][..]),
                "unusable referenced external sidecars; import refuses",
                0,
                1,
            ),
            (
                0xff,
                Some(&[42][..]),
                "unsupported custom Anvil compression; import refuses",
                0,
                0,
            ),
        ] {
            set_record(&mut bytes, 0, 2, marker, &[]);
            fs::write(&region, &bytes).unwrap();
            if let Some(data) = data {
                fs::write(&sidecar, data).unwrap();
            }
            let stats = scan_regions(&root.0, true, -4).unwrap().unwrap();
            let deep = stats.deep.as_ref().unwrap();
            assert_eq!((deep.sidecars_missing, deep.sidecars_invalid), (missing, invalid));
            assert_eq!((deep.skipped, deep.unreferenced_sidecars), (1, 0));
            assert_eq!(deep.custom_compression, usize::from(marker == 0xff));
            let mut report = String::new();
            write_readiness(
                &mut report,
                "minecraft:overworld",
                Some(DATA_VERSION_1_21_11),
                true,
                &stats,
                -4,
            );
            assert!(report.contains(&format!("readiness: {expected};")), "{report}");
            assert_eq!(fs::read(&region).unwrap(), bytes);
            if let Some(data) = data {
                assert_eq!(fs::read(&sidecar).unwrap(), data);
                fs::remove_file(&sidecar).unwrap();
            } else {
                assert!(!sidecar.exists());
            }
        }
    }

    #[test]
    fn deep_readiness_counts_inline_and_external_custom_compression_without_decoding() {
        let root = Temp::new();
        let region = root.0.join("r.0.0.mca");
        let sidecar = root.0.join("c.1.0.mcc");
        let mut bytes = vec![0; 5 * SECTOR as usize];
        set_record(&mut bytes, 0, 2, 127, &[4, 5]);
        set_record(&mut bytes, 1, 3, 0xff, &[]);
        set_record(&mut bytes, 2, 4, 3, &chunk_nbt(DATA_VERSION_1_21_11, 2, 0));
        fs::write(&region, &bytes).unwrap();
        fs::write(&sidecar, [7, 8]).unwrap();

        let stats = scan_regions(&root.0, true, -4).unwrap().unwrap();
        let deep = stats.deep.as_ref().unwrap();
        assert_eq!((deep.examined, deep.skipped, deep.custom_compression), (3, 2, 2));
        assert_eq!((deep.sidecars_present, deep.sidecars_decoded), (1, 0));
        assert!(
            stats
                .to_string()
                .contains("2 records with custom Anvil compression")
        );
        let mut report = String::new();
        write_readiness(
            &mut report,
            "minecraft:overworld",
            Some(DATA_VERSION_1_21_11),
            true,
            &stats,
            -4,
        );
        assert!(
            report.contains("unsupported custom Anvil compression; import refuses"),
            "{report}"
        );
        assert!(
            !scan_regions(&root.0, false, -4)
                .unwrap()
                .unwrap()
                .to_string()
                .contains("custom")
        );
        assert_eq!(fs::read(region).unwrap(), bytes);
        assert_eq!(fs::read(sidecar).unwrap(), [7, 8]);
    }

    #[test]
    fn deep_inspection_distinguishes_payload_budget_limits_without_charging_unsampled_records() {
        let root = Temp::new();
        let path = root.0.join("r.0.0.mca");
        let body = chunk_nbt(DATA_VERSION_1_21_11, 0, 0);
        let mut bytes = vec![0; 3 * SECTOR as usize];
        set_record(&mut bytes, 0, 2, 3, &body);
        fs::write(&path, &bytes).unwrap();

        for (examined, decoded, input, expected) in [
            (MAX_DEEP_RECORDS, 0, 0, PayloadBudget::RecordCount),
            (0, 0, MAX_DEEP_INPUT - body.len() + 1, PayloadBudget::InputBytes),
            (0, MAX_DEEP_BYTES - body.len() + 1, 0, PayloadBudget::DecodedBytes),
        ] {
            let mut reader = DeepReader::new(-4);
            let mut stats = DeepStats {
                examined,
                bytes: decoded,
                input_bytes: input,
                ..DeepStats::default()
            };
            for _ in 0..2 {
                assert_eq!(
                    count_records(&path, (0, 0), Some((&mut reader, &mut stats))).unwrap(),
                    Some(1)
                );
                assert_eq!(stats.payload_budget, Some(expected));
                assert_eq!(
                    (stats.examined, stats.bytes, stats.input_bytes),
                    (examined, decoded, input)
                );
            }
            let stats = RegionStats {
                files: 1,
                records: examined + 1,
                deep: Some(stats),
                ..RegionStats::default()
            };
            let report = stats.to_string();
            assert!(report.contains("1 not sampled"), "{report}");
            assert!(
                report.contains(&format!("sampling stopped by {} budget", expected.label())),
                "{report}"
            );
        }

        let mut exact = DeepStats {
            bytes: MAX_DEEP_BYTES - body.len(),
            input_bytes: MAX_DEEP_INPUT - body.len(),
            ..DeepStats::default()
        };
        count_records(&path, (0, 0), Some((&mut DeepReader::new(-4), &mut exact))).unwrap();
        assert_eq!(
            (
                exact.examined,
                exact.bytes,
                exact.input_bytes,
                exact.payload_budget
            ),
            (1, MAX_DEEP_BYTES, MAX_DEEP_INPUT, None)
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn deep_inspection_refuses_outside_region_names_without_occupied_slots() {
        let root = Temp::new();
        let dir = root.0.join("region");
        fs::create_dir(&dir).unwrap();
        let edge = dir.join("r.58593.-58594.mca");
        fs::write(&edge, []).unwrap();
        let stats = scan_regions(&dir, true, -4).unwrap().unwrap();
        assert_eq!(stats.empty_placeholders, 1);
        for name in ["r.58595.0.mca", "r.0.-58595.mca"] {
            let outside = dir.join(name);
            for bytes in [vec![], vec![0; 2 * SECTOR as usize]] {
                fs::write(&outside, &bytes).unwrap();
                let result = scan_regions(&dir, true, -4);
                assert!(
                    matches!(result, Err(error) if error.to_string().contains("out-of-range Anvil region filename"))
                );
                assert_eq!(fs::read(&outside).unwrap(), bytes);
            }
            fs::remove_file(outside).unwrap();
        }
    }

    #[test]
    fn deep_inspection_admits_partial_edge_regions_but_rejects_outside_slots() {
        let root = Temp::new();
        let coords = (58_593, -58_594);
        let path = root.0.join("r.58593.-58594.mca");
        let body = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("xPos", 1_874_999i32)
            .with("zPos", -1_875_000i32)
            .with("yPos", -4i32)
            .with("Status", "minecraft:full");
        let mut raw = Vec::new();
        morecore_nbt::write_named(&mut raw, "", &body).unwrap();
        let mut edge = vec![0; 3 * SECTOR as usize];
        set_record(&mut edge, 8 * 32 + 23, 2, 3, &raw);
        fs::write(&path, &edge).unwrap();
        let mut deep = DeepStats::default();
        assert_eq!(
            count_records(&path, coords, Some((&mut DeepReader::new(-4), &mut deep))).unwrap(),
            Some(1)
        );
        assert_eq!(deep.full, 1);
        for (slot, label) in [
            (8 * 32 + 24, "(1875000, -1875000)"),
            (7 * 32 + 23, "(1874999, -1875001)"),
        ] {
            let mut outside = vec![0; 3 * SECTOR as usize];
            set_record(&mut outside, slot, 2, 3, &raw);
            fs::write(&path, &outside).unwrap();
            assert_eq!(count_records(&path, coords, None).unwrap(), Some(1));
            // Exhaust the deep payload budget; the header still proves it is outside.
            let mut exhausted = DeepStats {
                examined: MAX_DEEP_RECORDS,
                ..DeepStats::default()
            };
            let error = count_records(&path, coords, Some((&mut DeepReader::new(-4), &mut exhausted)))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains(label) && error.contains("outside the world border"),
                "{error}"
            );
            assert_eq!(fs::read(&path).unwrap(), outside);
        }
    }

    #[test]
    fn ambiguous_chunk_nbt_is_not_reported_as_canonical_import_metadata() {
        let root = Temp::new();
        let path = root.0.join("r.0.0.mca");
        let body = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("xPos", 0i32)
            .with("zPos", 0i32)
            .with("yPos", -4i32)
            .with("Status", "minecraft:full");
        let mut raw = Vec::new();
        morecore_nbt::write_named(&mut raw, "", &body).unwrap();
        let mut repeated = Vec::new();
        morecore_nbt::write_named(&mut repeated, "", &Compound::new().with("xPos", 0i32)).unwrap();
        raw.pop().unwrap();
        raw.extend_from_slice(&repeated[3..]);
        let mut bytes = vec![0; 3 * SECTOR as usize];
        set_record(&mut bytes, 0, 2, 3, &raw);
        fs::write(&path, &bytes).unwrap();
        let stats = scan_regions(&root.0, true, -4).unwrap().unwrap();
        let deep = stats.deep.as_ref().unwrap();
        assert_eq!((deep.full, deep.noncanonical, deep.duplicate_nbt), (0, 1, 1));
        assert_eq!(deep.read_only.get("duplicate NBT key"), Some(&1));
        let mut report = String::new();
        write_readiness(
            &mut report,
            "minecraft:overworld",
            Some(DATA_VERSION_1_21_11),
            true,
            &stats,
            -4,
        );
        assert!(report.contains("ambiguous duplicate NBT keys; import refuses"));
        assert!(!report.contains("canonical finished metadata found"));
        assert_eq!(fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn deep_reports_dimension_specific_metadata_without_claiming_import() {
        let root = Temp::new();
        let stem = |name, settings, biome| {
            Compound::new().with("type", name).with(
                "generator",
                Compound::new()
                    .with("type", "minecraft:noise")
                    .with("settings", settings)
                    .with("biome_source", biome),
            )
        };
        let level_data = Compound::new().with("DataVersion", DATA_VERSION_1_21_11).with(
            "WorldGenSettings",
            Compound::new().with(
                "dimensions",
                Compound::new()
                    .with(
                        "minecraft:the_nether",
                        stem(
                            "minecraft:the_nether",
                            "minecraft:nether",
                            Compound::new()
                                .with("type", "minecraft:multi_noise")
                                .with("preset", "minecraft:nether"),
                        ),
                    )
                    .with(
                        "minecraft:the_end",
                        stem(
                            "minecraft:the_end",
                            "minecraft:end",
                            Compound::new().with("type", "minecraft:the_end"),
                        ),
                    ),
            ),
        );
        let level = LevelData::from_root(String::new(), Compound::new().with("Data", level_data)).unwrap();
        let level_bytes = level.encode_gzip().unwrap();
        fs::write(root.0.join("level.dat"), &level_bytes).unwrap();
        let payload = |x, y, status| {
            let mut out = Vec::new();
            morecore_nbt::write_named(
                &mut out,
                "",
                &Compound::new()
                    .with("DataVersion", DATA_VERSION_1_21_11)
                    .with("xPos", x)
                    .with("zPos", 0i32)
                    .with("yPos", y)
                    .with("Status", status)
                    .with("sections", morecore_nbt::List::End),
            )
            .unwrap();
            out
        };
        fs::create_dir_all(root.0.join("region")).unwrap();
        fs::create_dir_all(root.0.join("DIM-1/region")).unwrap();
        fs::create_dir_all(root.0.join("DIM1/region")).unwrap();
        let overworld = root.0.join("region/r.0.0.mca");
        let mut overworld_region = vec![0; 3 * SECTOR as usize];
        set_record(
            &mut overworld_region,
            0,
            2,
            3,
            &payload(0i32, -4i32, "minecraft:full"),
        );
        fs::write(&overworld, &overworld_region).unwrap();
        let nether = root.0.join("DIM-1/region/r.0.0.mca");
        let end = root.0.join("DIM1/region/r.0.0.mca");
        let mut good = vec![0; 4 * SECTOR as usize];
        set_record(&mut good, 0, 2, 3, &payload(0i32, 0i32, "minecraft:full"));
        set_record(&mut good, 1, 3, 3, &payload(1i32, 0i32, "minecraft:features"));
        fs::write(&nether, &good).unwrap();
        let mut partial = good.clone();
        set_record(&mut partial, 1, 3, 0x82, &[]);
        fs::write(&end, &partial).unwrap();
        let import_check = morecore_server::game::persistent_level::import_pregen_dimension;
        let output = Temp::new();
        let rejected = output.0.join("rejected");
        let first = inspect_deep(&root.0).unwrap();
        let noise = "only the three canonical vanilla dimensions and supported vanilla noise/biome presets are accepted";
        assert!(first.contains(&format!("Pregen-only level metadata blocker: {noise}.")));
        assert!(first.contains(
            "minecraft:the_nether readiness: source level metadata blocked; canonical FULL 1, known proto 1"
        ));
        assert!(!first.contains("canonical finished metadata found"));
        assert_eq!(
            import_check(&root.0, &rejected, "nether", [0, 70, 0]).unwrap_err(),
            noise
        );
        assert!(!rejected.exists());
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), level_bytes);

        let mut canonical = level.data().clone();
        let mut worldgen = canonical.get_compound("WorldGenSettings").unwrap().clone();
        let mut stems = worldgen.get_compound("dimensions").unwrap().clone();
        stems.insert(
            "minecraft:overworld",
            stem(
                "minecraft:overworld",
                "minecraft:overworld",
                Compound::new()
                    .with("type", "minecraft:multi_noise")
                    .with("preset", "minecraft:overworld"),
            ),
        );
        worldgen.insert("dimensions", stems);
        worldgen.insert("seed", -42i64);
        canonical.insert("WorldGenSettings", worldgen);
        canonical.insert("Time", 1i64);
        canonical.insert("DayTime", 1i64);
        canonical.insert("GameType", 0i32);
        canonical.insert(
            "spawn",
            Compound::new()
                .with("dimension", "minecraft:overworld")
                .with("pos", Tag::IntArray(vec![0, 64, 0]))
                .with("yaw", 0f32)
                .with("pitch", 0f32),
        );
        let encode = |data: Compound| {
            LevelData::from_root(String::new(), Compound::new().with("Data", data))
                .unwrap()
                .encode_gzip()
                .unwrap()
        };
        let level_bytes = encode(canonical.clone());
        fs::write(root.0.join("level.dat"), &level_bytes).unwrap();
        let report = inspect_deep(&root.0).unwrap();
        assert!(report.contains("Pregen-only level metadata: prerequisite passed"));
        assert!(report.contains("minecraft:overworld readiness: canonical finished metadata found; canonical FULL 1, known proto 0, noncanonical/unknown 0; section origin -4 in 1 payloads"));
        assert_eq!(fs::read(&overworld).unwrap(), overworld_region);
        let mut overworld_wrong_origin = overworld_region.clone();
        set_record(
            &mut overworld_wrong_origin,
            0,
            2,
            3,
            &payload(0i32, 0i32, "minecraft:full"),
        );
        fs::write(&overworld, &overworld_wrong_origin).unwrap();
        let wrong_origin = inspect_deep(&root.0).unwrap();
        assert!(
            wrong_origin.contains("minecraft:overworld readiness: status/section-origin review required")
        );
        assert_eq!(fs::read(&overworld).unwrap(), overworld_wrong_origin);
        fs::write(overworld, &overworld_region).unwrap();
        assert!(report.contains("minecraft:the_nether readiness: canonical finished metadata found; canonical FULL 1, known proto 1"));
        assert!(
            report.contains(
                "minecraft:the_end readiness: missing referenced external sidecars; import refuses"
            )
        );
        assert!(report.contains("bounded check only"));
        assert!(!inspect(&root.0).unwrap().contains("readiness:"));
        assert_eq!(fs::read(nether).unwrap(), good);
        assert_eq!(fs::read(end).unwrap(), partial);
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), level_bytes);

        let denied_bytes = encode(canonical.with(
            "DataPacks",
            Compound::new().with(
                "Enabled",
                morecore_nbt::List::String(vec!["vanilla".into(), "file/test".into()]),
            ),
        ));
        fs::write(root.0.join("level.dat"), &denied_bytes).unwrap();
        let denied = inspect_deep(&root.0).unwrap();
        let datapacks = "enabled non-vanilla datapacks are not supported by pregen-only import";
        assert!(denied.contains(&format!("Pregen-only level metadata blocker: {datapacks}.")));
        assert!(!denied.contains("canonical finished metadata found"));
        assert_eq!(
            import_check(&root.0, &rejected, "nether", [0, 70, 0]).unwrap_err(),
            datapacks
        );
        assert!(!rejected.exists());
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), denied_bytes);
    }

    #[test]
    fn edit_estimate_separates_policy_blocks_unknown_external_and_proto() {
        use morecore_nbt::List;
        let root = Temp::new();
        let original_level = level(&root.0, DATA_VERSION_1_21_11);
        fs::create_dir(root.0.join("region")).unwrap();
        let path = root.0.join("region/r.-1.0.mca");
        let mut region = vec![0; 12 * SECTOR as usize];
        let payload = |x: i32, status: &str| {
            Compound::new()
                .with("DataVersion", DATA_VERSION_1_21_11)
                .with("xPos", x - 32)
                .with("zPos", 0i32)
                .with("yPos", -4i32)
                .with("Status", status)
        };
        let mut add = |slot: usize, nbt: Compound| {
            let mut raw = Vec::new();
            morecore_nbt::write_named(&mut raw, "", &nbt).unwrap();
            let sector = match slot {
                1 => 11,
                9 => 3,
                _ => slot + 2,
            };
            set_record(&mut region, slot, sector, 3, &raw)
        };
        add(0, payload(0, "minecraft:full").with("sections", List::End));
        add(
            1,
            payload(1, "minecraft:full").with("sections", List::End).with(
                "block_entities",
                List::Compound(vec![Compound::new().with("id", "minecraft:chest")]),
            ),
        );
        add(
            2,
            payload(2, "minecraft:full").with(
                "sections",
                List::Compound(vec![Compound::new().with("Y", -4i8).with(
                    "block_states",
                    Compound::new().with(
                        "palette",
                        List::Compound(
                            vec![Compound::new().with("Name", "minecraft:stone").with("foreign", true)],
                        ),
                    ),
                )]),
            ),
        );
        add(
            9,
            payload(9, "minecraft:full").with("sections", List::End).with(
                "block_entities",
                List::Compound(vec![Compound::new().with("id", "minecraft:chest")]),
            ),
        );
        add(3, payload(3, "minecraft:full")); // Unknown sections shape.
        add(4, payload(4, "minecraft:features"));
        add(5, payload(5, "custom:unrecognized"));
        add(
            6,
            payload(6, "minecraft:full")
                .with("yPos", 0i32)
                .with("sections", List::End),
        );
        set_record(&mut region, 7, 9, 0x82, &[]);
        set_record(&mut region, 8, 10, 127, &[0]);
        fs::write(&path, &region).unwrap();
        let report = inspect_deep(&root.0).unwrap();
        assert!(
            report.contains(
                r#"3 restricted inline records {"block palette metadata": 1, "block_entities": 2}"#
            )
        );
        assert!(report.contains("Sampled inline FULL edit blocker (block_entities): chunk (-31, 0)."));
        assert!(!report.contains("Sampled inline FULL edit blocker (block_entities): chunk (-23, 0)."));
        assert!(
            report.contains("Sampled inline FULL edit blocker (block palette metadata): chunk (-30, 0).")
        );
        assert!(report.contains("1 inline FULL without detected blocker"));
        assert!(report.contains("4 unknown (3 unassessed payloads, 1 unsupported codecs)"));
        assert!(report.contains("1 external (read-only; eligible FULL records require pregen-only import)"));
        assert!(report.contains("1 known inline proto not applicable"));
        assert!(!inspect(&root.0).unwrap().contains("terrain edit estimate"));
        assert_eq!(fs::read(path).unwrap(), region);
        assert_eq!(fs::read(root.0.join("level.dat")).unwrap(), original_level);
    }

    #[test]
    fn deep_detects_wrong_coordinates_bad_compression_and_oversize_records() {
        let root = Temp::new();
        level(&root.0, DATA_VERSION_1_21_11);
        fs::create_dir(root.0.join("region")).unwrap();
        let path = root.0.join("region/r.0.0.mca");
        let mut region = vec![0; 3 * SECTOR as usize];
        let wrong_coords = chunk_nbt(DATA_VERSION_1_21_11, 0, 10);
        set_record(&mut region, 0, 2, 3, &wrong_coords);
        fs::write(&path, &region).unwrap();
        assert!(inspect(&root.0).is_ok()); // Cheap mode intentionally reads only the region header.
        assert!(
            inspect_deep(&root.0)
                .unwrap_err()
                .contains("do not match Anvil slot")
        );
        set_record(&mut region, 0, 2, 2, b"not compressed data");
        fs::write(&path, &region).unwrap();
        assert!(
            inspect_deep(&root.0)
                .unwrap_err()
                .contains("invalid Anvil compressed stream")
        );
        set_record(&mut region, 0, 2, 4, b"not a Java LZ4 stream");
        fs::write(&path, &region).unwrap();
        assert!(inspect(&root.0).is_ok());
        assert!(
            inspect_deep(&root.0)
                .unwrap_err()
                .contains("corrupt Lz4 chunk stream")
        );
        let start = 2 * SECTOR as usize;
        region[start..start + 4].copy_from_slice(&(SECTOR as u32).to_be_bytes());
        fs::write(&path, &region).unwrap();
        assert!(
            inspect_deep(&root.0)
                .unwrap_err()
                .contains("record length exceeds")
        );
        assert_eq!(fs::read(path).unwrap(), region);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symbolic_links_at_the_root_in_ancestors_and_in_region_paths() {
        use std::os::unix::fs::symlink;

        let root = Temp::new();
        let separate = Temp::new();
        level(&root.0, DATA_VERSION_1_21_11);
        symlink(&root.0, separate.0.join("alias")).unwrap();
        assert!(
            inspect(&separate.0.join("alias"))
                .unwrap_err()
                .contains("symbolic")
        );
        assert!(
            inspect(&separate.0.join("alias/../alias"))
                .unwrap_err()
                .contains("symbolic")
        );
        symlink(&separate.0, root.0.join("region")).unwrap();
        assert!(inspect(&root.0).unwrap_err().contains("symbolic"));
        fs::remove_file(root.0.join("region")).unwrap();
        fs::create_dir(root.0.join("region")).unwrap();
        symlink(separate.0.join("missing"), root.0.join("region/r.0.0.mca")).unwrap();
        assert!(inspect(&root.0).unwrap_err().contains("symbolic"));
        fs::remove_file(root.0.join("level.dat")).unwrap();
        symlink(separate.0.join("missing"), root.0.join("level.dat")).unwrap();
        assert!(inspect(&root.0).unwrap_err().contains("symbolic"));
    }
}
