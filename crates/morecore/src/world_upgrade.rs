//! Prepare an independent legacy vanilla world copy for Mojang's official data fixer.

use std::{
    ffi::OsStr,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::SystemTime,
};

use morecore_server::game::level_data::{DATA_VERSION_1_16_5, DATA_VERSION_1_21_4, LevelData};

const MAX_LEVEL: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 32;
const MAX_BYTES: u64 = 64 * 1024 * 1024 * 1024;

#[derive(Default)]
struct Plan {
    root_revision: Option<DirectoryRevision>,
    entries: Vec<(PathBuf, Entry)>,
    visited: usize,
    files: usize,
    bytes: u64,
}

#[derive(PartialEq, Eq)]
enum Entry {
    Directory(DirectoryRevision),
    File(Revision),
}

#[derive(PartialEq, Eq)]
struct DirectoryRevision {
    #[cfg(unix)]
    device_and_inode: (u64, u64),
}

impl DirectoryRevision {
    fn new(meta: &Metadata) -> io::Result<Self> {
        plain_directory(meta)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        Ok(Self {
            #[cfg(unix)]
            device_and_inode: (meta.dev(), meta.ino()),
        })
    }

    fn verify(&self, path: &Path) -> io::Result<()> {
        if *self == Self::new(&path.symlink_metadata()?)? {
            Ok(())
        } else {
            Err(invalid("source directory changed; use an offline snapshot"))
        }
    }
}

#[derive(PartialEq, Eq)]
struct Revision {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl Revision {
    fn new(meta: &Metadata) -> io::Result<Self> {
        plain_file(meta)?;
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        Ok(Self {
            size: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            identity: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
        })
    }

    fn verify(&self, meta: &Metadata) -> io::Result<()> {
        if *self == Self::new(meta)? {
            Ok(())
        } else {
            Err(invalid("file changed after preflight; use an offline snapshot"))
        }
    }
}

/// Make an exclusive server-ready staging directory without modifying the source or upgrading it.
pub fn prepare(source: &Path, dest: &Path) -> Result<String, String> {
    prepare_with_mode(source, dest, true)
}

/// Plan the same legacy copy without creating or reserving its destination.
pub fn check(source: &Path, dest: &Path) -> Result<String, String> {
    prepare_with_mode(source, dest, false)
}

fn prepare_with_mode(source: &Path, dest: &Path, write: bool) -> Result<String, String> {
    let source = checked_directory(source).map_err(|error| format!("{source:?}: {error}"))?;
    let absolute_dest = std::path::absolute(dest).map_err(|error| format!("{dest:?}: {error}"))?;
    let dest_name = absolute_dest
        .file_name()
        .ok_or("destination must name a new directory")?;
    let parent = absolute_dest
        .parent()
        .ok_or("destination must have an existing parent")?;
    let parent = checked_directory(parent).map_err(|error| format!("{parent:?}: {error}"))?;
    let dest = parent.join(dest_name);
    if destination_inside_source(&source, &parent)
        .map_err(|error| format!("cannot verify destination boundaries: {error}"))?
    {
        return Err("destination must be outside the source world".into());
    }
    match fs::symlink_metadata(&dest) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("{dest:?}: {error}")),
        Ok(_) => return Err(format!("destination already exists: {dest:?}")),
    }

    let level_bytes =
        read_level(&source.join("level.dat")).map_err(|error| format!("source level.dat: {error}"))?;
    let level = LevelData::decode_gzip_single_member(&level_bytes)
        .map_err(|error| format!("source level.dat: {error}"))?;
    let edition = match level.data_version() {
        Some(DATA_VERSION_1_16_5) => "1.16.5",
        Some(DATA_VERSION_1_21_4) => "1.21.4",
        version => {
            return Err(format!(
                "source DataVersion {version:?} is not a supported legacy version (expected Java 1.16.5 or 1.21.4)"
            ));
        }
    };

    let mut plan = Plan::default();
    plan.visit(&source, Path::new(""), 0)
        .map_err(|error| format!("source preflight: {error}"))?;

    let world = dest.join("world");
    if !write {
        return Ok(format!(
            concat!(
                "Dry run: Java {} world, {} files ({} bytes) would be copied to {:?}. ",
                "Only the root session.lock would be omitted if present. No files or directories were created.\n",
                "This checks paths, metadata and copy limits, not free disk space or file contents other than level.dat. ",
                "Run again without --dry-run to copy the stopped source.\n",
            ),
            edition, plan.files, plan.bytes, world
        ));
    }
    fs::create_dir(&dest).map_err(|error| format!("cannot create destination {dest:?}: {error}"))?;
    let copy_result = (|| {
        plan.verify_root(&source)?;
        fs::create_dir(&world)?;
        for (rel, entry) in &plan.entries {
            let from = source.join(rel);
            let to = world.join(rel);
            let result = match entry {
                Entry::Directory(revision) => revision.verify(&from).and_then(|()| fs::create_dir(&to)),
                Entry::File(revision) => copy_file(&from, &to, revision),
            };
            result.map_err(|error| invalid(format!("{rel:?}: {error}")))?;
        }
        // Confirm that the metadata governing this copy did not change after version validation.
        if read_level(&world.join("level.dat"))? != level_bytes {
            return Err(invalid(
                "source level.dat changed after preflight; use an offline snapshot",
            ));
        }
        // File contents are already synced. On Unix, also publish their directory
        // entries bottom-up before reporting that the staging world is ready.
        #[cfg(unix)]
        plan.sync_destination(&world, &dest, &parent, |path| File::open(path)?.sync_all())?;
        plan.verify_source(&source)?;
        Ok::<(), io::Error>(())
    })();
    copy_result.map_err(|error| {
        format!(
            "incomplete copy at {dest:?}: {error}. Do not start a server there; the source was not modified."
        )
    })?;

    Ok(format!(
        concat!(
            "Copied Java {} world to {:?} ({} files, {} bytes). Only the root session.lock ",
            "was omitted if present. No server was started and no EULA was accepted.\n",
            "Place the official Minecraft Java Edition 1.21.11 server JAR as server.jar in {:?}. ",
            "Review Mojang's EULA manually and proceed only if you accept it. ",
            "Run from that directory in an isolated local environment:\n",
            "java -jar server.jar --forceUpgrade --nogui\n",
            "This upgrades the COPY in world/. Once the upgrade finishes, stop the official server ",
            "cleanly and run morecore world-inspect --deep against the copy before any import.\n",
        ),
        edition, world, plan.files, plan.bytes, dest
    ))
}

impl Plan {
    #[cfg(unix)]
    fn sync_destination(
        &self,
        world: &Path,
        dest: &Path,
        parent: &Path,
        mut sync: impl FnMut(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        // visit records every parent before its descendants. Reverse that list so
        // each nested directory is durable before its entry in its parent.
        for (rel, entry) in self.entries.iter().rev() {
            if matches!(entry, Entry::Directory(_)) {
                let path = world.join(rel);
                sync(&path).map_err(|error| invalid(format!("cannot sync {path:?}: {error}")))?;
            }
        }
        for path in [world, dest, parent] {
            sync(path).map_err(|error| invalid(format!("cannot sync {path:?}: {error}")))?;
        }
        Ok(())
    }

    fn verify_root(&self, root: &Path) -> io::Result<()> {
        self.root_revision
            .as_ref()
            .ok_or_else(|| invalid("missing source directory revision"))?
            .verify(root)
    }

    /// Compare membership and metadata without loading contents again. This detects
    /// observed changes, not a transactional snapshot of a running source server.
    fn verify_source(&self, root: &Path) -> io::Result<()> {
        self.verify_root(root)?;
        let mut current = Self::default();
        current.visit(root, Path::new(""), 0)?;
        let mut expected = self.entries.iter().collect::<Vec<_>>();
        let mut actual = current.entries.iter().collect::<Vec<_>>();
        expected.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        actual.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        if current.root_revision != self.root_revision || actual != expected {
            return Err(invalid(
                "source files or directory entries changed; use an offline snapshot",
            ));
        }
        Ok(())
    }

    fn visit(&mut self, root: &Path, rel: &Path, depth: usize) -> io::Result<()> {
        if depth > MAX_DEPTH {
            return Err(invalid("source exceeds directory depth 32"));
        }
        if depth == 0 {
            self.root_revision = Some(DirectoryRevision::new(&root.symlink_metadata()?)?);
        }
        for item in fs::read_dir(root.join(rel))? {
            let item = item?;
            self.visited += 1;
            if self.visited > MAX_ENTRIES {
                return Err(invalid("source exceeds 100,000 directory entries"));
            }
            let name = item.file_name();
            let child = rel.join(&name);
            let meta = fs::symlink_metadata(item.path())?;
            if rel.as_os_str().is_empty() && name == OsStr::new("session.lock") {
                plain_file(&meta).map_err(|error| invalid(format!("{child:?}: {error}")))?;
                continue;
            }
            if meta.is_dir() {
                let revision =
                    DirectoryRevision::new(&meta).map_err(|error| invalid(format!("{child:?}: {error}")))?;
                self.entries.push((child.clone(), Entry::Directory(revision)));
                self.visit(root, &child, depth + 1)?;
            } else {
                let revision =
                    Revision::new(&meta).map_err(|error| invalid(format!("{child:?}: {error}")))?;
                let size = revision.size;
                if size > MAX_BYTES - self.bytes {
                    return Err(invalid("source exceeds 64 GiB copy limit"));
                }
                self.bytes += size;
                self.files += 1;
                self.entries.push((child, Entry::File(revision)));
            }
        }
        Ok(())
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Check every source (or destination parent) component before canonicalizing.
fn checked_directory(path: &Path) -> io::Result<PathBuf> {
    let mut seen = PathBuf::new();
    for component in std::path::absolute(path)?.components() {
        seen.push(component.as_os_str());
        if !matches!(component, Component::Prefix(_)) {
            plain_directory(&fs::symlink_metadata(&seen)?)?;
        }
    }
    fs::canonicalize(seen)
}

fn destination_inside_source(source: &Path, parent: &Path) -> io::Result<bool> {
    if parent.starts_with(source) {
        return Ok(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Catch case-insensitive filesystems or directory aliases even if canonical names differ.
        let source = fs::metadata(source)?;
        for ancestor in parent.ancestors() {
            let other = fs::metadata(ancestor)?;
            if (source.dev(), source.ino()) == (other.dev(), other.ino()) {
                return Ok(true);
            }
        }
    }
    #[cfg(windows)]
    {
        let source = source.to_string_lossy().to_lowercase();
        if parent
            .ancestors()
            .any(|dir| dir.to_string_lossy().to_lowercase() == source)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn link_like(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT, including directory junctions.
        return meta.file_attributes() & 0x400 != 0;
    }
    #[cfg(not(windows))]
    false
}

fn plain_directory(meta: &Metadata) -> io::Result<()> {
    if link_like(meta) || !meta.is_dir() {
        return Err(invalid("expected a directory, not a link or other file type"));
    }
    Ok(())
}

fn plain_file(meta: &Metadata) -> io::Result<()> {
    if link_like(meta) || !meta.is_file() {
        return Err(invalid("expected a regular file, not a link or other file type"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(invalid("hard-linked files are not allowed"));
        }
    }
    Ok(())
}

fn read_file(path: &Path) -> io::Result<File> {
    plain_file(&fs::symlink_metadata(path)?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    plain_file(&file.metadata()?)?;
    Ok(file)
}

fn read_level(path: &Path) -> io::Result<Vec<u8>> {
    read_level_at_publication(path, || Ok(()))
}

fn read_level_at_publication(
    path: &Path,
    after_read: impl FnOnce() -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let mut file = read_file(path)?;
    let revision = Revision::new(&file.metadata()?)?;
    let size = revision.size;
    if size > MAX_LEVEL {
        return Err(invalid("compressed level.dat exceeds 8 MiB"));
    }
    let mut bytes = Vec::new();
    (&mut file).take(MAX_LEVEL + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != size {
        return Err(invalid(
            "level.dat changed while reading; use an offline snapshot",
        ));
    }
    after_read()?;
    revision.verify(&path.symlink_metadata()?)?;
    revision.verify(&file.metadata()?)?;
    Ok(bytes)
}

fn copy_file(from: &Path, to: &Path, revision: &Revision) -> io::Result<()> {
    let mut input = read_file(from)?;
    revision.verify(&input.metadata()?)?;
    let mut output = OpenOptions::new().write(true).create_new(true).open(to)?;
    let copied = io::copy(&mut (&mut input).take(revision.size), &mut output)?;
    if copied != revision.size || input.read(&mut [0])? != 0 {
        return Err(invalid("file changed while copying; use an offline snapshot"));
    }
    revision.verify(&input.metadata()?)?;
    revision.verify(&fs::symlink_metadata(from)?)?;
    output.sync_all()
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
                "morecore-upgrade-{}-{}",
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
        fs::create_dir_all(root).unwrap();
        let data = Compound::new().with("Data", Compound::new().with("DataVersion", version));
        let level = LevelData::from_root(String::new(), data)
            .unwrap()
            .encode_gzip()
            .unwrap();
        fs::write(root.join("level.dat"), &level).unwrap();
        level
    }

    #[cfg(unix)]
    #[test]
    fn legacy_level_read_refuses_byte_identical_path_replacement() {
        let temp = Temp::new();
        let bytes = level(&temp.0, DATA_VERSION_1_16_5);
        let path = temp.0.join("level.dat");
        let replacement = temp.0.join("replacement");
        fs::write(&replacement, &bytes).unwrap();

        let error = read_level_at_publication(&path, || fs::rename(&replacement, &path)).unwrap_err();
        assert!(error.to_string().contains("file changed after preflight"));
        assert_eq!(read_level(&path).unwrap(), bytes);
    }

    #[test]
    fn both_known_legacy_versions_are_copied_without_upgrade_or_eula() {
        for version in [DATA_VERSION_1_16_5, DATA_VERSION_1_21_4] {
            let root = Temp::new();
            let source = root.0.join("original");
            let dest = root.0.join("staging");
            let metadata = level(&source, version);
            for (file, content) in [
                ("DIM-1/region/r.-1.2.mca", b"nether data".as_slice()),
                ("DIM1/entities/r.0.0.mca", b"entity data".as_slice()),
                ("playerdata/user.dat", b"inventory".as_slice()),
                ("datapacks/demo/session.lock", b"not the root lock".as_slice()),
                ("session.lock", b"root lock remains at source".as_slice()),
            ] {
                let path = source.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            }
            fs::create_dir(source.join("empty")).unwrap();

            let report = prepare(&source, &dest).unwrap();
            assert!(report.contains("java -jar server.jar --forceUpgrade --nogui"));
            assert!(report.contains("No server was started and no EULA was accepted"));
            let copy = dest.join("world");
            assert_eq!(fs::read(source.join("level.dat")).unwrap(), metadata);
            assert_eq!(fs::read(copy.join("level.dat")).unwrap(), metadata);
            for file in [
                "DIM-1/region/r.-1.2.mca",
                "DIM1/entities/r.0.0.mca",
                "playerdata/user.dat",
                "datapacks/demo/session.lock",
            ] {
                assert_eq!(
                    fs::read(source.join(file)).unwrap(),
                    fs::read(copy.join(file)).unwrap()
                );
            }
            assert!(copy.join("empty").is_dir());
            assert!(!copy.join("session.lock").exists());
            assert_eq!(
                fs::read(source.join("session.lock")).unwrap(),
                b"root lock remains at source"
            );
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
            assert!(prepare(&source, &dest).unwrap_err().contains("already exists"));
        }
    }

    #[test]
    fn dry_run_counts_the_same_legacy_copy_without_creating_a_destination() {
        let home = Temp::new();
        let source = home.0.join("original");
        let destination = home.0.join("staging");
        let level_bytes = level(&source, DATA_VERSION_1_21_4);
        let region = source.join("region/r.0.0.mca");
        fs::create_dir(region.parent().unwrap()).unwrap();
        fs::write(&region, b"chunk").unwrap();
        let lock = source.join("session.lock");
        fs::write(&lock, b"ignore root lock").unwrap();
        let expected = level_bytes.len() + 5;
        let dry = check(&source, &destination).unwrap();
        assert!(dry.contains(&format!("Dry run: Java 1.21.4 world, 2 files ({expected} bytes)")));
        assert!(dry.contains("No files or directories were created"));
        assert!(!destination.exists());
        assert_eq!(fs::read(&region).unwrap(), b"chunk");
        assert_eq!(fs::read(&lock).unwrap(), b"ignore root lock");
        assert_eq!(fs::read(source.join("level.dat")).unwrap(), level_bytes);
        let written = prepare(&source, &destination).unwrap();
        assert!(written.contains(&format!("(2 files, {expected} bytes)")));
        assert!(
            check(&source, &destination)
                .unwrap_err()
                .contains("already exists")
        );
    }

    #[cfg(unix)]
    #[test]
    fn staging_directories_sync_children_first_and_errors_stop_publication() {
        let plan = Plan {
            entries: vec![
                (
                    "DIM-1".into(),
                    Entry::Directory(DirectoryRevision {
                        device_and_inode: (0, 0),
                    }),
                ),
                (
                    "DIM-1/region".into(),
                    Entry::Directory(DirectoryRevision {
                        device_and_inode: (0, 0),
                    }),
                ),
                (
                    "DIM-1/region/r.-1.2.mca".into(),
                    Entry::File(Revision {
                        size: 3,
                        modified: SystemTime::UNIX_EPOCH,
                        identity: (0, 0, 0, 0),
                    }),
                ),
                (
                    "empty".into(),
                    Entry::Directory(DirectoryRevision {
                        device_and_inode: (0, 0),
                    }),
                ),
            ],
            ..Plan::default()
        };
        let parent = Path::new("base");
        let dest = parent.join("staging");
        let world = dest.join("world");
        let mut synced = Vec::new();
        plan.sync_destination(&world, &dest, parent, |path| {
            synced.push(path.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            synced,
            [
                world.join("empty"),
                world.join("DIM-1/region"),
                world.join("DIM-1"),
                world.clone(),
                dest.clone(),
                parent.to_path_buf(),
            ]
        );
        let mut attempts = Vec::new();
        let err = plan
            .sync_destination(&world, &dest, parent, |path| {
                attempts.push(path.to_path_buf());
                if path == world {
                    return Err(io::Error::other("could not flush world entries"));
                }
                Ok(())
            })
            .unwrap_err();
        assert!(err.to_string().contains("could not flush world entries"));
        assert_eq!(attempts, synced[..4]);
    }

    #[test]
    fn legacy_copy_refuses_changed_revisions_and_changed_membership() {
        let root = Temp::new();
        let source = root.0.join("source");
        let nested = source.join("region");
        fs::create_dir_all(&nested).unwrap();
        let region = nested.join("r.0.0.mca");
        fs::write(&region, b"old").unwrap();
        let capture = || {
            let mut plan = Plan::default();
            plan.visit(&source, Path::new(""), 0).unwrap();
            plan
        };
        let plan = capture();
        let output = root.0.join("copy.mca");
        let revision = Revision::new(&fs::metadata(&region).unwrap()).unwrap();
        copy_file(&region, &output, &revision).unwrap();
        plan.verify_source(&source).unwrap();

        let nested_entry = nested.join("r.1.0.mca");
        fs::write(&nested_entry, b"extra").unwrap();
        assert!(plan.verify_source(&source).is_err());
        fs::remove_file(nested_entry).unwrap();
        plan.verify_source(&source).unwrap();

        fs::write(&region, b"save after copy").unwrap();
        assert!(plan.verify_source(&source).is_err());
        let stale_output = root.0.join("uncopied.mca");
        assert!(copy_file(&region, &stale_output, &revision).is_err());
        assert!(!stale_output.exists());
        assert_eq!(fs::read(&output).unwrap(), b"old");
        assert_eq!(fs::read(&region).unwrap(), b"save after copy");

        let plan = capture();
        fs::remove_file(region).unwrap();
        assert!(plan.verify_source(&source).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn legacy_copy_rejects_replaced_empty_directories_and_source_root() {
        let fixture = Temp::new();
        let source = fixture.0.join("source");
        let empty = source.join("empty");
        let displaced = fixture.0.join("displaced");
        fs::create_dir_all(&empty).unwrap();
        let mut plan = Plan::default();
        plan.visit(&source, Path::new(""), 0).unwrap();
        plan.verify_source(&source).unwrap();

        fs::rename(&empty, &displaced).unwrap();
        fs::create_dir(&empty).unwrap();
        assert!(plan.verify_source(&source).is_err());
        fs::remove_dir(&empty).unwrap();
        fs::rename(&displaced, &empty).unwrap();
        plan.verify_source(&source).unwrap();

        fs::rename(&source, &displaced).unwrap();
        fs::create_dir_all(&empty).unwrap();
        assert!(
            plan.verify_source(&source)
                .unwrap_err()
                .to_string()
                .contains("source directory changed")
        );
        fs::remove_dir_all(&source).unwrap();
        fs::rename(&displaced, &source).unwrap();
        plan.verify_source(&source).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn legacy_copy_detects_same_size_region_replacement() {
        let root = Temp::new();
        let region = root.0.join("r.0.0.mca");
        let replacement = root.0.join("replacement");
        fs::write(&region, b"old").unwrap();
        let revision = Revision::new(&fs::metadata(&region).unwrap()).unwrap();
        // Keep the new inode alive while replacing the first path.
        fs::write(&replacement, b"new").unwrap();
        fs::rename(replacement, &region).unwrap();
        let destination = root.0.join("copy.mca");
        assert!(copy_file(&region, &destination, &revision).is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read(region).unwrap(), b"new");
    }

    #[test]
    fn rejects_nested_destination_unknown_version_and_corrupt_metadata() {
        let root = Temp::new();
        let source = root.0.join("original");
        let nested = source.join("staging");
        let dest = root.0.join("staging");
        level(&source, DATA_VERSION_1_16_5);
        assert!(prepare(&source, &nested).unwrap_err().contains("outside"));
        assert!(check(&source, &nested).unwrap_err().contains("outside"));
        assert!(!nested.exists());
        level(&source, 4671);
        assert!(
            check(&source, &dest)
                .unwrap_err()
                .contains("supported legacy version")
        );
        assert!(
            prepare(&source, &dest)
                .unwrap_err()
                .contains("supported legacy version")
        );
        assert!(!dest.exists());
        fs::write(source.join("level.dat"), b"broken gzip").unwrap();
        assert!(prepare(&source, &dest).unwrap_err().contains("gzip"));
        assert!(!dest.exists());
    }

    #[cfg(unix)]
    #[test]
    fn fails_before_creating_destination_when_source_has_links_or_special_files() {
        use std::os::unix::fs::symlink;

        let root = Temp::new();
        let source = root.0.join("original");
        let dest = root.0.join("staging");
        level(&source, DATA_VERSION_1_21_4);
        let link = source.join("link");
        symlink(source.join("level.dat"), &link).unwrap();
        assert!(prepare(&source, &dest).unwrap_err().contains("not a link"));
        assert!(check(&source, &dest).unwrap_err().contains("not a link"));
        fs::remove_file(&link).unwrap();
        fs::hard_link(source.join("level.dat"), &link).unwrap();
        assert!(prepare(&source, &dest).unwrap_err().contains("hard-linked"));
        fs::remove_file(&link).unwrap();

        assert!(plain_file(&fs::symlink_metadata("/dev/null").unwrap()).is_err());
        assert!(!dest.exists());
        let alias = root.0.join("alias");
        symlink(&source, &alias).unwrap();
        assert!(prepare(&alias, &dest).unwrap_err().contains("not a link"));
        assert!(
            prepare(&source, &alias.join("nested"))
                .unwrap_err()
                .contains("not a link")
        );
        assert!(!source.join("nested").exists());
    }
}
