//! Read-only preflight of an offline Java Edition world. No file writes, locks or imports.

use std::{
    fmt::{self, Write as _},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

use morecore_server::game::level_data::{
    DATA_VERSION_1_16_5, DATA_VERSION_1_21_4, DATA_VERSION_1_21_11, LevelData,
};

const MAX_LEVEL_BYTES: u64 = 8 * 1024 * 1024;
const SECTOR: u64 = 4096;
const MAX_REGIONS_PER_DIMENSION: usize = 512;
const MAX_ENTRIES_PER_DIMENSION: usize = 4096;

const DIMENSIONS: [(&str, &str); 3] = [
    ("minecraft:overworld", ""),
    ("minecraft:the_nether", "DIM-1"),
    ("minecraft:the_end", "DIM1"),
];

pub fn inspect(root: &Path) -> Result<String, String> {
    let root = checked_root(root).map_err(|error| format!("{root:?}: {error}"))?;
    let level_path = root.join("level.dat");
    let level = open_file(&level_path).and_then(|file| {
        if file.metadata()?.len() > MAX_LEVEL_BYTES {
            return Err(invalid("compressed level.dat is larger than 8 MiB"));
        }
        let mut bytes = Vec::new();
        file.take(MAX_LEVEL_BYTES + 1).read_to_end(&mut bytes)?;
        LevelData::decode_gzip(&bytes).map_err(|error| invalid(error.to_string()))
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
                "Blocker: non-flat, custom or unrecognized generation is not reproduced by MoreCore."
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

    for (name, subdir) in DIMENSIONS {
        let dir = root.join(subdir);
        let region_dir = dir.join("region");
        let regions = match checked_directory(&dir) {
            Ok(true) => scan_regions(&region_dir),
            Ok(false) => Ok(None),
            Err(error) => Err(error),
        }
        .map_err(|error| format!("{region_dir:?}: {error}"))?;
        match regions {
            Some(stats) => writeln!(&mut report, "{name} ({region_dir:?}): {stats}"),
            None => writeln!(&mut report, "{name} ({region_dir:?}): directory missing"),
        }
        .unwrap();
    }

    let custom = root.join("dimensions");
    if checked_directory(&custom).map_err(|error| format!("{custom:?}: {error}"))? {
        writeln!(
            &mut report,
            "Blocker: custom dimension directory exists; not traversed."
        )
        .unwrap();
    }
    writeln!(&mut report, "Limits: counts are header records only; no chunk payloads, external chunk files, entities, POI, player data or datapacks were validated.").unwrap();
    writeln!(&mut report, "Run against a stopped world or an offline copy. This command does not import, convert, repair or start the world.").unwrap();
    Ok(report)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Check every source path component before use, including symlinks in the supplied root path.
fn checked_root(path: &Path) -> io::Result<PathBuf> {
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

fn checked_directory(path: &Path) -> io::Result<bool> {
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

fn regular_file(meta: &Metadata) -> io::Result<()> {
    if link_like(meta) {
        return Err(invalid("symbolic links are not allowed"));
    }
    if !meta.is_file() {
        return Err(invalid("expected a regular file"));
    }
    Ok(())
}

fn open_file(path: &Path) -> io::Result<File> {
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

#[derive(Default, Debug)]
struct RegionStats {
    files: usize,
    records: usize,
    truncated: bool,
}

impl fmt::Display for RegionStats {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "region headers: {}; chunk records: {}",
            self.files, self.records
        )?;
        if self.truncated {
            write!(
                out,
                " (partial: limit of {MAX_REGIONS_PER_DIMENSION} regions or {MAX_ENTRIES_PER_DIMENSION} entries)"
            )?;
        }
        Ok(())
    }
}

fn region_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some(coords) = name.strip_prefix("r.").and_then(|n| n.strip_suffix(".mca")) else {
        return false;
    };
    let Some((x, z)) = coords.split_once('.') else {
        return false;
    };
    x.parse::<i32>().is_ok() && z.parse::<i32>().is_ok()
}

fn scan_regions(path: &Path) -> io::Result<Option<RegionStats>> {
    if !checked_directory(path)? {
        return Ok(None);
    }
    let mut stats = RegionStats::default();
    for (i, entry) in fs::read_dir(path)?.enumerate() {
        if i >= MAX_ENTRIES_PER_DIMENSION {
            stats.truncated = true;
            break;
        }
        let path = entry?.path();
        if !region_name(&path) {
            continue;
        }
        if stats.files >= MAX_REGIONS_PER_DIMENSION {
            stats.truncated = true;
            break;
        }
        stats.records += count_records(&path).map_err(|error| invalid(format!("{path:?}: {error}")))?;
        stats.files += 1;
    }
    Ok(Some(stats))
}

fn count_records(path: &Path) -> io::Result<usize> {
    let mut file = open_file(path)?;
    let size = file.metadata()?.len();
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
    Ok(allocations.len())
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
