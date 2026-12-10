//! Offline, byte-preserving staging of a deliberately narrow vanilla player profile subset.

use std::{
    collections::BTreeMap,
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path},
};

use morecore_server::{
    game::{
        level_data::{DATA_VERSION_1_21_11, LevelData},
        playerdata::{Error, PlayerData},
    },
    profile::uuid_string,
};

use crate::world_inspect::{
    MAX_LEVEL_BYTES, MAX_PLAYER_DIR_ENTRIES, MAX_PLAYER_FILE_BYTES, MAX_PLAYER_NBT_BYTES, MAX_PLAYER_RECORDS,
    MAX_PLAYER_TOTAL_INPUT, MAX_PLAYER_TOTAL_NBT, checked_directory, checked_root, open_file,
    player_filename_uuid, regular_file,
};

const MARKER: &str = "PLAYER_STAGING_COMPLETE.txt";

#[derive(Default)]
struct Plan {
    records: Vec<(String, Vec<u8>)>,
    ignored: usize,
    bytes: u64,
    rejected: BTreeMap<&'static str, usize>,
}

impl Plan {
    fn reject(&mut self, reason: &'static str) {
        *self.rejected.entry(reason).or_default() += 1;
    }

    fn summary(&self) -> String {
        format!(
            "Eligible profiles: {}; compressed bytes: {}; non-profile files ignored: {}",
            self.records.len(),
            self.bytes,
            self.ignored,
        )
    }

    fn preflight(source: &Path) -> Result<Self, String> {
        let level = open_file(&source.join("level.dat"))
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take(MAX_LEVEL_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_LEVEL_BYTES {
                    return Err(io::Error::other("size exceeds limit"));
                }
                Ok(bytes)
            })
            .map_err(|_| "Cannot read bounded, regular source level.dat.")?;
        let level = LevelData::decode_gzip(&level).map_err(|_| "Invalid source level.dat.")?;
        if level.data_version() != Some(DATA_VERSION_1_21_11) {
            return Err("Source level.dat must use canonical Java 1.21.11 DataVersion 4671.".into());
        }
        let dir = source.join("playerdata");
        if !checked_directory(&dir).map_err(|_| "Source playerdata/ is unsafe or unreadable.")? {
            return Err("Source playerdata/ is absent.".into());
        }
        let mut candidates = Vec::new();
        let mut plan = Self::default();
        for (index, entry) in fs::read_dir(&dir)
            .map_err(|_| "Cannot read source playerdata/.")?
            .enumerate()
        {
            if index >= MAX_PLAYER_DIR_ENTRIES {
                return Err("Source playerdata/ exceeds 4096 entries; no partial staging.".into());
            }
            let Ok(entry) = entry else {
                plan.reject("unreadable directory entry");
                continue;
            };
            let path = entry.path();
            if fs::symlink_metadata(&path)
                .and_then(|meta| regular_file(&meta))
                .is_err()
            {
                plan.reject("nonregular or unreadable file");
                continue;
            }
            if !path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("dat"))
            {
                plan.ignored += 1;
                continue;
            }
            let Some(uuid) = player_filename_uuid(&path) else {
                plan.reject("invalid profile filename");
                continue;
            };
            let filename = format!("{}.dat", uuid_string(uuid));
            if path.file_name().and_then(|name| name.to_str()) != Some(filename.as_str()) {
                plan.reject("noncanonical profile filename");
                continue;
            }
            candidates.push((path, filename, uuid));
        }
        if candidates.len() > MAX_PLAYER_RECORDS {
            return Err("Source playerdata/ exceeds 512 current profiles; no partial staging.".into());
        }
        let mut remaining_input = MAX_PLAYER_TOTAL_INPUT;
        let mut remaining_nbt = MAX_PLAYER_TOTAL_NBT;
        for (path, filename, uuid) in candidates {
            match read_plain(&path, uuid, &mut remaining_input, &mut remaining_nbt) {
                Ok(bytes) => {
                    plan.bytes += bytes.len() as u64;
                    plan.records.push((filename, bytes));
                }
                Err(reason) => plan.reject(reason),
            }
        }
        Ok(plan)
    }
}

fn read_plain(path: &Path, uuid: u128, input: &mut u64, nbt: &mut usize) -> Result<Vec<u8>, &'static str> {
    let file = open_file(path).map_err(|_| "nonregular or unreadable file")?;
    let size = file
        .metadata()
        .map_err(|_| "nonregular or unreadable file")?
        .len();
    if size > MAX_PLAYER_FILE_BYTES {
        return Err("oversized compressed profile");
    }
    // Reserve an extra byte within the total budget to detect a growing input file.
    if size >= *input {
        return Err("aggregate compressed limit");
    }
    let mut bytes = Vec::new();
    let result = file.take(size + 1).read_to_end(&mut bytes);
    *input -= bytes.len() as u64;
    if result.is_err() || bytes.len() as u64 != size {
        return Err("unreadable or changed profile");
    }
    if bytes.len() < 18 || !bytes.starts_with(&[0x1f, 0x8b, 8]) {
        return Err("malformed gzip or NBT");
    }
    let declared_size = u32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap()) as usize;
    if declared_size > MAX_PLAYER_NBT_BYTES {
        return Err("oversized decoded profile");
    }
    if declared_size > *nbt {
        return Err("aggregate decoded limit");
    }
    *nbt -= declared_size;
    // The gzip API accepts the first complete member even if input follows it.
    // Requiring the final byte rules out suffix data and concatenated members.
    let mut scratch = vec![0; declared_size];
    if libdeflater::Decompressor::new()
        .gzip_decompress(&bytes[..bytes.len() - 1], &mut scratch)
        .is_ok()
    {
        return Err("trailing or concatenated gzip data");
    }
    drop(scratch);
    let data = match PlayerData::decode_gzip(&bytes) {
        Ok(data) => data,
        Err(Error::UnsupportedVersion(_)) => return Err("unsupported profile version"),
        Err(_) => return Err("malformed gzip, NBT or inventory slots"),
    };
    if data.uuid() != uuid {
        return Err("filename UUID mismatch");
    }
    let flags = data.inspection_flags();
    if flags.duplicate_keys {
        return Err("duplicate NBT keys");
    }
    if data.dimension != "minecraft:overworld" {
        return Err("non-Overworld profile");
    }
    if flags.invalid_opt_in_vitals {
        return Err("invalid saved vitals");
    }
    if data.retained_plain_main_inventory().is_none() {
        return Err("no strict component-free inventory proof");
    }
    Ok(bytes)
}

fn outside_live_world(path: &Path, source: &Path) -> bool {
    if path.starts_with(source) {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Directory identity also catches case-folded or mounted aliases.
        let Ok(source_meta) = fs::metadata(source) else {
            return false;
        };
        for ancestor in path.ancestors() {
            let Ok(meta) = fs::metadata(ancestor) else {
                return false;
            };
            if (source_meta.dev(), source_meta.ino()) == (meta.dev(), meta.ino()) {
                return false;
            }
        }
    }
    #[cfg(windows)]
    if path
        .ancestors()
        .any(|ancestor| ancestor.to_string_lossy().to_lowercase() == source.to_string_lossy().to_lowercase())
    {
        return false;
    }
    for ancestor in path.ancestors() {
        for marker in ["level.dat", "session.lock", "server.properties", "morecore.toml"] {
            match fs::symlink_metadata(ancestor.join(marker)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return false,
            }
        }
        if ancestor
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("playerdata"))
        {
            return false;
        }
    }
    true
}

fn new_directory(path: &Path) -> io::Result<()> {
    let dir = DirBuilder::new();
    #[cfg(unix)]
    let dir = {
        use std::os::unix::fs::DirBuilderExt;
        let mut dir = dir;
        dir.mode(0o700);
        dir
    };
    dir.create(path)
}

fn new_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(unix)]
fn flush_dir(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn flush_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}

pub fn stage(source: &Path, destination: &Path, write: bool) -> Result<String, String> {
    if source
        .components()
        .chain(destination.components())
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("Source and destination must not use parent traversal.".into());
    }
    let source = checked_root(source)
        .and_then(fs::canonicalize)
        .map_err(|_| "Invalid source world directory.")?;
    let absolute = std::path::absolute(destination).map_err(|_| "Invalid staging destination.")?;
    let name = absolute
        .file_name()
        .ok_or("Destination must name a new directory.")?;
    if name.eq_ignore_ascii_case("playerdata") {
        return Err("Use a standalone staging directory, not a playerdata directory.".into());
    }
    let parent = checked_root(
        absolute
            .parent()
            .ok_or("Destination must have an existing parent.")?,
    )
    .and_then(fs::canonicalize)
    .map_err(|_| "Invalid staging destination parent.")?;
    if !outside_live_world(&parent, &source) {
        return Err("Destination must be outside source or existing world/server directories.".into());
    }
    let dest = parent.join(name);
    match fs::symlink_metadata(&dest) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return Err("Staging destination exists or cannot be verified.".into()),
    }
    let plan = Plan::preflight(&source)?;
    let summary = plan.summary();
    if !plan.rejected.is_empty() {
        let reasons = plan
            .rejected
            .iter()
            .map(|(reason, count)| format!("{reason}: {count}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!(
            "Preflight refused staging. {summary}. Exclusions: {reasons}. No files written."
        ));
    }
    if plan.records.is_empty() {
        return Err(format!(
            "Source contains no eligible current profiles. {summary}. No files written."
        ));
    }
    if !write {
        return Ok(format!(
            "Dry run. {summary}. No files written. Use --write to stage exact copies to a new directory.\n"
        ));
    }
    new_directory(&dest)
        .map_err(|_| "Could not exclusively create new staging directory. No profiles written.")?;
    let playerdata = dest.join("playerdata");
    let result = (|| {
        new_directory(&playerdata)?;
        for (filename, bytes) in plan.records {
            new_file(&playerdata.join(filename), &bytes)?;
        }
        flush_dir(&playerdata)?;
        flush_dir(&dest)?;
        flush_dir(&parent)?;
        new_file(
            &dest.join(MARKER),
            format!(
                "Standalone offline copies only. {summary}. No live import, profile activation or identity transfer was performed. Verify authentication, destination and game state separately before any future import.\n"
            ).as_bytes(),
        )?;
        flush_dir(&dest)
    })();
    result.map_err(|_: io::Error| {
        let _ = fs::remove_file(dest.join(MARKER));
        "Could not finish standalone staging. Treat the new directory as incomplete; do not use it as a world. The source was not modified."
    })?;
    Ok(format!(
        "Staged exact copies. {summary}. No profile was imported, changed or activated.\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_nbt::{Compound, List, Tag};
    use std::{
        path::PathBuf,
        sync::atomic::{AtomicU64, Ordering},
    };

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = fs::canonicalize(std::env::temp_dir()).unwrap().join(format!(
                "morecore-player-stage-{}-{}",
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

    fn source(root: &Path) -> PathBuf {
        let source = root.join("source");
        fs::create_dir(&source).unwrap();
        let data = Compound::new().with("DataVersion", DATA_VERSION_1_21_11);
        let level = LevelData::from_root(String::new(), Compound::new().with("Data", data)).unwrap();
        fs::write(source.join("level.dat"), level.encode_gzip().unwrap()).unwrap();
        fs::create_dir(source.join("playerdata")).unwrap();
        source
    }

    fn item() -> Compound {
        Compound::new()
            .with("Slot", 0i8)
            .with("id", "minecraft:diamond")
            .with("count", 1i32)
    }

    fn player(uuid: i32, dimension: &str, inventory: Vec<Compound>) -> Vec<u8> {
        let root = Compound::new()
            .with("DataVersion", DATA_VERSION_1_21_11)
            .with("UUID", Tag::IntArray(vec![0, 0, 0, uuid]))
            .with("Pos", List::Double(vec![1.0, 70.0, 3.0]))
            .with("Rotation", List::Float(vec![30.0, 10.0]))
            .with("Dimension", dimension)
            .with("Inventory", List::Compound(inventory))
            .with("EnderItems", List::Compound(Vec::new()))
            .with("UnknownRetainedField", "private");
        let mut bytes = vec![];
        morecore_nbt::write_named(&mut bytes, "PrivateFixture", &root).unwrap();
        let mut codec = libdeflater::Compressor::new(libdeflater::CompressionLvl::default());
        let mut compressed = vec![0; codec.gzip_compress_bound(bytes.len())];
        let size = codec.gzip_compress(&bytes, &mut compressed).unwrap();
        compressed.truncate(size);
        compressed
    }

    fn save(source: &Path, uuid: u128, bytes: &[u8]) -> PathBuf {
        let path = source
            .join("playerdata")
            .join(format!("{}.dat", uuid_string(uuid)));
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn dry_run_creates_nothing_and_write_stages_exact_bytes_in_new_directory() {
        let temp = Temp::new();
        let source = source(&temp.0);
        let bytes = player(84, "minecraft:overworld", vec![item()]);
        let original = save(&source, 84, &bytes);
        fs::write(original.with_extension("dat_old"), b"keep only at source").unwrap();
        let dest = temp.0.join("new");
        let dry = stage(&source, &dest, false).unwrap();
        assert!(dry.contains("Eligible profiles: 1") && !dry.contains(&uuid_string(84)) && !dest.exists());
        let written = stage(&source, &dest, true).unwrap();
        assert!(written.contains("Eligible profiles: 1") && !written.contains(&uuid_string(84)));
        assert_eq!(fs::read(&original).unwrap(), bytes);
        let copied = dest.join("playerdata").join(original.file_name().unwrap());
        assert_eq!(fs::read(&copied).unwrap(), bytes);
        assert_eq!(fs::read_dir(dest.join("playerdata")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
        assert!(dest.join(MARKER).exists());
        assert!(stage(&source, &dest, true).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&dest).unwrap().permissions().mode() & 0o077, 0);
            assert_eq!(fs::metadata(&copied).unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn rejects_all_if_one_or_more_profiles_fail_and_keeps_reasons_anonymous() {
        let temp = Temp::new();
        let source = source(&temp.0);
        let mut appended = player(8, "minecraft:overworld", vec![item()]);
        let size = appended[appended.len() - 4..].to_vec();
        appended.extend_from_slice(b"trailing metadata");
        appended.extend(size);
        let cases = [
            (1, player(1, "minecraft:overworld", vec![item()])),
            (2, player(3, "minecraft:overworld", vec![item()])),
            (4, player(4, "example:elsewhere", vec![item()])),
            (5, player(5, "minecraft:overworld", vec![item(), item()])),
            (
                6,
                player(
                    6,
                    "minecraft:overworld",
                    vec![item().with(
                        "components",
                        Compound::new().with("minecraft:custom_name", "secret"),
                    )],
                ),
            ),
            (8, appended),
        ];
        for (id, bytes) in &cases {
            save(&source, *id, bytes);
        }
        let dest = temp.0.join("rejected");
        let error = stage(&source, &dest, true).unwrap_err();
        for reason in [
            "filename UUID mismatch: 1",
            "non-Overworld profile: 1",
            "malformed gzip, NBT or inventory slots: 1",
            "no strict component-free inventory proof: 1",
            "trailing or concatenated gzip data: 1",
        ] {
            assert!(error.contains(reason), "{error}");
        }
        assert!(!error.contains(&uuid_string(2)) && !error.contains("secret") && !dest.exists());
        for (id, bytes) in &cases {
            assert_eq!(
                fs::read(
                    source
                        .join("playerdata")
                        .join(format!("{}.dat", uuid_string(*id)))
                )
                .unwrap(),
                *bytes
            );
        }
    }

    #[test]
    fn refuses_source_or_other_world_ancestors_and_symlinks() {
        let temp = Temp::new();
        let source = source(&temp.0);
        save(&source, 1, &player(1, "minecraft:overworld", vec![]));
        let other = temp.0.join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("level.dat"), b"world marker").unwrap();
        for dest in [
            source.join("inside"),
            other.join("inside"),
            temp.0.join("playerdata"),
        ] {
            assert!(stage(&source, &dest, true).is_err());
            assert!(!dest.exists());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let file = source.join("playerdata").join(format!("{}.dat", uuid_string(8)));
            symlink(temp.0.join("not-present"), &file).unwrap();
            let dest = temp.0.join("written");
            assert!(
                stage(&source, &dest, true)
                    .unwrap_err()
                    .contains("nonregular or unreadable file: 1")
            );
            assert!(!dest.exists());
        }
    }
}
