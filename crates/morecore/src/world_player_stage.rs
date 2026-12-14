//! Offline, byte-preserving staging of a deliberately narrow vanilla player profile subset.

use std::{
    collections::BTreeMap,
    fs::{self, DirBuilder, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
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
const MARKER_DRAFT: &str = ".morecore-player-stage-complete.tmp";
const MARKER_PREFIX: &str = "Standalone offline copies only. ";
const MARKER_SUFFIX: &str = ". No live import, profile activation or identity transfer was performed. Verify authentication, destination and game state separately before any future import.\n";
const MAX_MARKER_BYTES: u64 = 1024;

#[derive(Default)]
struct Plan {
    level_bytes: Vec<u8>,
    records: Vec<(String, Vec<u8>)>,
    ignored: usize,
    bytes: u64,
    rejected: BTreeMap<&'static str, usize>,
}

impl Plan {
    fn reject(&mut self, reason: &'static str) {
        *self.rejected.entry(reason).or_default() += 1;
    }

    fn summary_prefix(&self) -> String {
        format!(
            "Eligible profiles: {}; compressed bytes: {}; non-profile files ignored: ",
            self.records.len(),
            self.bytes,
        )
    }

    fn summary(&self) -> String {
        format!("{}{}", self.summary_prefix(), self.ignored)
    }

    fn preflight(source: &Path) -> Result<Self, String> {
        let level_bytes = open_file(&source.join("level.dat"))
            .and_then(|file| {
                let mut bytes = Vec::new();
                file.take(MAX_LEVEL_BYTES + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_LEVEL_BYTES {
                    return Err(io::Error::other("size exceeds limit"));
                }
                Ok(bytes)
            })
            .map_err(|_| "Cannot read bounded, regular source level.dat.")?;
        let level =
            LevelData::decode_gzip_single_member(&level_bytes).map_err(|_| "Invalid source level.dat.")?;
        if level.data_version() != Some(DATA_VERSION_1_21_11) {
            return Err("Source level.dat must use canonical Java 1.21.11 DataVersion 4671.".into());
        }
        let dir = source.join("playerdata");
        if !checked_directory(&dir).map_err(|_| "Source playerdata/ is unsafe or unreadable.")? {
            return Err("Source playerdata/ is absent.".into());
        }
        let mut candidates = Vec::new();
        let mut plan = Self {
            level_bytes,
            ..Self::default()
        };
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
            if !has_profile_extension(&path) {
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

    /// Check that the bounded, byte-preserving staging plan still matches the stopped source.
    fn verify_source(&self, source: &Path) -> io::Result<()> {
        let changed = || io::Error::other("source profile set or bytes changed");
        compare_source_file(&source.join("level.dat"), &self.level_bytes)?;
        self.verify_profile_set(&source.join("playerdata"), false)
            .map_err(|_| changed())
    }

    fn verify_profile_set(&self, dir: &Path, exact: bool) -> io::Result<()> {
        let changed = || io::Error::other("profile set or bytes differ");
        if !checked_directory(dir)? {
            return Err(changed());
        }
        let mut expected = self
            .records
            .iter()
            .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
            .collect::<BTreeMap<_, _>>();
        for (index, entry) in fs::read_dir(dir)?.enumerate() {
            if index >= MAX_PLAYER_DIR_ENTRIES {
                return Err(changed());
            }
            let entry = entry?;
            let path = entry.path();
            regular_file(&fs::symlink_metadata(&path)?)?;
            if has_profile_extension(&path) {
                let name = entry.file_name();
                let bytes = name
                    .to_str()
                    .and_then(|name| expected.remove(name))
                    .ok_or_else(changed)?;
                compare_source_file(&path, bytes)?;
            } else if exact {
                return Err(changed());
            }
        }
        if !expected.is_empty() {
            return Err(changed());
        }
        Ok(())
    }
}

fn has_profile_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dat"))
}

fn compare_source_file(path: &Path, expected: &[u8]) -> io::Result<()> {
    let changed = || io::Error::other("source file bytes changed");
    let mut file = open_file(path)?;
    if file.metadata()?.len() != expected.len() as u64 {
        return Err(changed());
    }
    let mut scratch = [0; 4096];
    for bytes in expected.chunks(scratch.len()) {
        let read = &mut scratch[..bytes.len()];
        file.read_exact(read)?;
        if read != bytes {
            return Err(changed());
        }
    }
    if file.read(&mut scratch[..1])? != 0 {
        return Err(changed());
    }
    Ok(())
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
    let data = match PlayerData::decode_gzip_single_member(&bytes) {
        Ok(data) => data,
        Err(Error::TrailingGzip) => return Err("trailing or concatenated gzip data"),
        Err(Error::UnsupportedVersion(_)) => return Err("unsupported profile version"),
        Err(_) => return Err("malformed gzip, NBT or inventory slots"),
    };
    if data.uuid() != uuid {
        return Err("filename UUID mismatch");
    }
    if let Some(reason) = data.offline_staging_blocker() {
        return Err(reason);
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

/// A complete marker is first synced under a private draft name, then
/// linked into place without replacing any existing path.
fn publish_completion_marker_with(
    dest: &Path,
    bytes: &[u8],
    install: impl FnOnce(&Path, &Path) -> io::Result<()>,
    sync: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let draft = dest.join(MARKER_DRAFT);
    let marker = dest.join(MARKER);
    new_file(&draft, bytes)?;
    let mut installed = false;
    let result = (|| {
        install(&draft, &marker)?;
        installed = true;
        fs::remove_file(&draft)?;
        sync(dest)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&draft);
        if installed {
            let _ = fs::remove_file(marker);
            let _ = flush_dir(dest);
        }
    }
    result
}

fn checked_stage_paths(source: &Path, destination: &Path) -> Result<(PathBuf, PathBuf), String> {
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
    Ok((source, dest))
}

pub fn stage(source: &Path, destination: &Path, write: bool) -> Result<String, String> {
    let (source, dest) = checked_stage_paths(source, destination)?;
    match fs::symlink_metadata(&dest) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return Err("Staging destination exists or cannot be verified.".into()),
    }
    let plan = eligible_plan(&source)?;
    let summary = plan.summary();
    if !write {
        return Ok(format!(
            "Dry run. {summary}. No files written. Use --write to stage exact copies to a new directory.\n"
        ));
    }
    new_directory(&dest)
        .map_err(|_| "Could not exclusively create new staging directory. No profiles written.")?;
    let parent = dest.parent().expect("checked staging path has a parent");
    publish_stage(&source, &dest, parent, &plan, &summary)?;
    Ok(format!(
        "Staged exact copies. {summary}. No profile was imported, changed or activated.\n"
    ))
}

fn eligible_plan(source: &Path) -> Result<Plan, String> {
    let plan = Plan::preflight(source)?;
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
    Ok(plan)
}

fn verify_marker(path: &Path, plan: &Plan) -> io::Result<()> {
    let invalid = || io::Error::other("invalid staging completion marker");
    let mut text = String::new();
    open_file(path)?
        .take(MAX_MARKER_BYTES + 1)
        .read_to_string(&mut text)?;
    if text.len() as u64 > MAX_MARKER_BYTES {
        return Err(invalid());
    }
    let prefix = format!("{MARKER_PREFIX}{}", plan.summary_prefix());
    let ignored = text
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix(MARKER_SUFFIX))
        .ok_or_else(invalid)?;
    let count = ignored.parse::<usize>().map_err(|_| invalid())?;
    if count > MAX_PLAYER_DIR_ENTRIES || ignored != count.to_string() {
        return Err(invalid());
    }
    Ok(())
}

fn verify_staged_layout(stage: &Path, plan: &Plan) -> io::Result<()> {
    let invalid = || io::Error::other("not an exact standalone staging directory");
    if !checked_directory(stage)? {
        return Err(invalid());
    }
    let mut marker = false;
    let mut profiles = false;
    for entry in fs::read_dir(stage)? {
        let entry = entry?;
        match entry.file_name().to_str() {
            Some(MARKER) if !marker => {
                verify_marker(&entry.path(), plan)?;
                marker = true;
            }
            Some("playerdata") if !profiles => {
                plan.verify_profile_set(&entry.path(), true)?;
                profiles = true;
            }
            _ => return Err(invalid()),
        }
    }
    if !marker || !profiles {
        return Err(invalid());
    }
    Ok(())
}

/// Compare a completed standalone stage against the selected stopped source; never activate profiles.
pub fn verify(source: &Path, existing_stage: &Path) -> Result<String, String> {
    let (source, stage) = checked_stage_paths(source, existing_stage)?;
    let plan = eligible_plan(&source)?;
    verify_staged_layout(&stage, &plan).map_err(
        |_| "Stage does not have the expected completion marker and exact profile files. No files written.",
    )?;
    plan.verify_source(&source)
        .map_err(|_| "Source profile files or level.dat changed while verifying. No files written.")?;
    Ok(format!(
        "Verified exact standalone copies. {}. No files written and no profiles imported.\n",
        plan.summary()
    ))
}

const INCOMPLETE: &str = "Could not finish standalone staging. Treat the new directory as incomplete; do not use it as a world. The source was not modified.";

fn publish_stage(
    source: &Path,
    dest: &Path,
    parent: &Path,
    plan: &Plan,
    summary: &str,
) -> Result<(), &'static str> {
    let playerdata = dest.join("playerdata");
    (|| {
        new_directory(&playerdata)?;
        for (filename, bytes) in &plan.records {
            new_file(&playerdata.join(filename), bytes)?;
        }
        flush_dir(&playerdata)?;
        flush_dir(dest)?;
        flush_dir(parent)
    })()
    .map_err(|_: io::Error| INCOMPLETE)?;
    plan.verify_source(source).map_err(|_| {
        "Source profile files or level.dat no longer match preflight. No completion marker was written; use a stopped source and a new staging directory."
    })?;
    publish_completion_marker_with(
        dest,
        format!("{MARKER_PREFIX}{summary}{MARKER_SUFFIX}").as_bytes(),
        |draft, marker| fs::hard_link(draft, marker),
        flush_dir,
    )
    .map_err(|_| INCOMPLETE)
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
    fn read_only_stage_verification_matches_exact_membership_and_compressed_bytes() {
        let temp = Temp::new();
        let source = source(&temp.0);
        let bytes = player(84, "minecraft:overworld", vec![item()]);
        let original = save(&source, 84, &bytes);
        let dest = temp.0.join("stage");
        stage(&source, &dest, true).unwrap();
        let marker = dest.join(MARKER);
        let marker_bytes = fs::read(&marker).unwrap();
        let copy = dest.join("playerdata").join(original.file_name().unwrap());

        // Stage provenance concerns current profile bytes, not separately ignored backup files.
        fs::write(original.with_extension("dat_old"), b"new ignored backup").unwrap();
        let report = verify(&source, &dest).unwrap();
        assert!(report.contains("Verified exact standalone copies. Eligible profiles: 1"));
        assert!(!report.contains(&uuid_string(84)));
        assert_eq!(fs::read(&marker).unwrap(), marker_bytes);
        assert_eq!(fs::read(&original).unwrap(), bytes);

        let different = |path: &Path| {
            let error = verify(&source, path).unwrap_err();
            assert!(error.contains("No files written"), "{error}");
            assert!(!error.contains(&uuid_string(84)), "{error}");
        };
        let mut changed = bytes.clone();
        let end = changed.len() - 1;
        changed[end] ^= 1;
        fs::write(&copy, &changed).unwrap();
        different(&dest);
        assert_eq!(fs::read(&copy).unwrap(), changed);
        fs::write(&copy, &bytes).unwrap();

        let extra = dest.join("playerdata/extra.dat_old");
        fs::write(&extra, b"not part of stage").unwrap();
        different(&dest);
        assert!(extra.exists());
        fs::remove_file(extra).unwrap();
        fs::remove_file(&copy).unwrap();
        different(&dest);
        fs::write(&copy, &bytes).unwrap();

        fs::write(&marker, b"not a completion marker").unwrap();
        different(&dest);
        assert_eq!(fs::read(&marker).unwrap(), b"not a completion marker");
        fs::remove_file(&marker).unwrap();
        different(&dest);
        assert!(!marker.exists());
        fs::write(&marker, &marker_bytes).unwrap();

        let unready = dest.join(MARKER_DRAFT);
        fs::write(&unready, b"unpublished draft").unwrap();
        different(&dest);
        assert!(unready.exists());
        fs::remove_file(unready).unwrap();
        verify(&source, &dest).unwrap();
        assert_eq!(fs::read(&copy).unwrap(), bytes);
        assert_eq!(fs::read(marker).unwrap(), marker_bytes);
    }

    #[test]
    fn staging_completion_marker_is_full_on_install_and_does_not_replace_existing_files() {
        let temp = Temp::new();
        let marker = temp.0.join(MARKER);
        let draft = temp.0.join(MARKER_DRAFT);
        let bytes = b"full owned test marker\n";

        let error = publish_completion_marker_with(
            &temp.0,
            bytes,
            |from, to| {
                assert_eq!(fs::read(from).unwrap(), bytes);
                assert!(!to.exists());
                Err(io::Error::other("installation refused by test"))
            },
            |_| panic!("no directory sync expected before install succeeds"),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "installation refused by test");
        assert!(!marker.exists() && !draft.exists());

        fs::write(&marker, b"existing complete file").unwrap();
        assert!(
            publish_completion_marker_with(&temp.0, bytes, |a, b| fs::hard_link(a, b), flush_dir).is_err()
        );
        assert_eq!(fs::read(&marker).unwrap(), b"existing complete file");
        assert!(!draft.exists());
        fs::remove_file(&marker).unwrap();

        fs::write(&draft, b"draft from another attempt").unwrap();
        assert!(
            publish_completion_marker_with(&temp.0, bytes, |_, _| panic!("draft already exists"), flush_dir)
                .is_err()
        );
        assert_eq!(fs::read(&draft).unwrap(), b"draft from another attempt");
        assert!(!marker.exists());
        fs::remove_file(&draft).unwrap();

        assert!(
            publish_completion_marker_with(
                &temp.0,
                bytes,
                |a, b| fs::hard_link(a, b),
                |dir| {
                    assert_eq!(fs::read(dir.join(MARKER)).unwrap(), bytes);
                    assert!(!dir.join(MARKER_DRAFT).exists());
                    Err(io::Error::other("directory sync failed"))
                },
            )
            .is_err()
        );
        assert!(!marker.exists() && !draft.exists());

        publish_completion_marker_with(&temp.0, bytes, |a, b| fs::hard_link(a, b), flush_dir).unwrap();
        assert_eq!(fs::read(&marker).unwrap(), bytes);
        assert!(!draft.exists());
    }

    #[test]
    fn changed_profile_source_stays_unmarked_and_copies_remain_quarantined() {
        let temp = Temp::new();
        let source = source(&temp.0);
        let before = player(84, "minecraft:overworld", vec![item()]);
        let path = save(&source, 84, &before);
        let filename = path.file_name().unwrap();
        let plan = Plan::preflight(&source).unwrap();
        assert_eq!(plan.records.len(), 1);
        assert!(plan.rejected.is_empty());
        let level_path = source.join("level.dat");
        let original_level = fs::read(&level_path).unwrap();
        let check = |label: &str| {
            let dest = temp.0.join(label);
            new_directory(&dest).unwrap();
            let error = publish_stage(&source, &dest, &temp.0, &plan, &plan.summary()).unwrap_err();
            assert!(error.contains("no longer match preflight"));
            assert!(!error.contains(&uuid_string(84)));
            assert!(!dest.join(MARKER).exists());
            assert_eq!(fs::read(dest.join("playerdata").join(filename)).unwrap(), before);
        };

        // A same-size edit must be caught by bytes, not just file length or metadata.
        let mut changed = before.clone();
        let end = changed.len() - 1;
        changed[end] ^= 1;
        fs::write(&path, &changed).unwrap();
        check("changed-profile");
        assert_eq!(fs::read(&path).unwrap(), changed);
        fs::write(&path, &before).unwrap();

        let added = save(&source, 85, &player(85, "minecraft:overworld", vec![item()]));
        check("added-profile");
        assert!(added.exists());
        fs::remove_file(added).unwrap();
        fs::remove_file(&path).unwrap();
        check("removed-profile");
        assert!(!path.exists());
        fs::write(&path, &before).unwrap();

        fs::write(&level_path, b"changed level metadata").unwrap();
        check("changed-level");
        assert_eq!(fs::read(&level_path).unwrap(), b"changed level metadata");
        fs::write(&level_path, &original_level).unwrap();

        let stable = temp.0.join("unchanged");
        new_directory(&stable).unwrap();
        publish_stage(&source, &stable, &temp.0, &plan, &plan.summary()).unwrap();
        assert!(stable.join(MARKER).exists());
        assert_eq!(fs::read(path).unwrap(), before);
        assert_eq!(fs::read(level_path).unwrap(), original_level);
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
