//! Durable opaque pending-marker storage, not a transaction codec or lock.
//!
//! The caller must exclusively own and serialize access to the trusted directory
//! and all pending operations (including recovery). Keep its ancestor directories
//! stable too: portable pathname checks do not protect against a hostile process
//! swapping files between system calls. Mutations need filesystem hard links and
//! directory fsync. Non-Unix writes fail closed; on Unix unsupported filesystem
//! operations remain errors. No fallback replaces an existing marker.
//! An I/O error after publication/removal is ambiguous: reopen and recover under
//! the same ownership lease, never overwrite a pending marker or assume absence.

use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use sha2::{Digest, Sha256};

pub const MAX_PENDING_BYTES: usize = 19 * 1024 * 1024;
pub(super) const MARKER: &str = "morecore-chest-transfer.pending";
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn path_in_owned_dir(dir: &Path) -> io::Result<PathBuf> {
    if dir.as_os_str().is_empty() {
        return Err(invalid("empty journal directory"));
    }
    let absolute = if dir.is_absolute() {
        dir.to_owned()
    } else {
        std::env::current_dir()?.join(dir)
    };
    let mut verified = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => return Err(invalid("journal directory uses parent traversal")),
            Component::CurDir => continue,
            Component::Prefix(_) | Component::RootDir => verified.push(component.as_os_str()),
            Component::Normal(name) => {
                verified.push(name);
                if !fs::symlink_metadata(&verified)?.file_type().is_dir() {
                    return Err(invalid("journal directory is not a real directory"));
                }
            }
        }
    }
    Ok(verified)
}

fn marker_metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(meta)),
        Ok(_) => Err(invalid("pending journal marker is not a regular file")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn open_directory_for_sync(dir: &Path) -> io::Result<File> {
    #[cfg(unix)]
    {
        let handle = File::open(dir)?;
        // Detect unsupported directory fsync before publishing or removing.
        handle.sync_all()?;
        Ok(handle)
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "durable pending journal mutations require directory fsync",
        ))
    }
}

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        // This name was created exclusively by this call. Ignore remnants
        // after a failed cleanup: read/clear never interpret temporary files.
        let _ = fs::remove_file(&self.0);
    }
}

fn prepare_temp(dir: &Path) -> io::Result<(Temp, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    for _ in 0..64 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".{MARKER}.{}.{}.tmp", std::process::id(), sequence));
        match options.open(&path) {
            Ok(file) => return Ok((Temp(path), file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not reserve a unique pending journal temporary file",
    ))
}

/// Persist opaque nonempty bytes and publish a new pending marker, never replacing one.
pub fn prepare_pending(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    prepare_pending_with_fence(dir, bytes, File::sync_all)
}

fn prepare_pending_with_fence(
    dir: &Path,
    bytes: &[u8],
    fence: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > MAX_PENDING_BYTES {
        return Err(invalid("invalid pending journal length"));
    }
    let dir = path_in_owned_dir(dir)?;
    let path = dir.join(MARKER);
    if marker_metadata(&path)?.is_some() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "pending journal already exists",
        ));
    }
    let directory = open_directory_for_sync(&dir)?;
    let (temp, mut file) = prepare_temp(&dir)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::hard_link(&temp.0, &path)?;
    drop(temp);
    fence(&directory)?;
    // Preparation authorizes later participation only for the published file.
    // Do not clean up an unfamiliar marker after an ambiguous publication.
    if !marker_still_matches(&path, &file, bytes)? {
        return Err(invalid("pending journal changed before prepare confirmation"));
    }
    Ok(())
}

fn open_marker(path: &Path) -> io::Result<Option<(File, Vec<u8>)>> {
    open_marker_after_precheck(path, || Ok(()))
}

fn open_marker_after_precheck(
    path: &Path,
    before_open: impl FnOnce() -> io::Result<()>,
) -> io::Result<Option<(File, Vec<u8>)>> {
    let Some(meta) = marker_metadata(path)? else {
        return Ok(None);
    };
    if meta.len() > MAX_PENDING_BYTES as u64 {
        return Err(invalid("pending journal exceeds size bound"));
    }
    before_open()?;
    // The check above must not authorize following a link inserted at open.
    let file = super::persistent_level::open_ordinary_source_read_handle(path)?;
    let opened = file.metadata()?;
    #[cfg(unix)]
    if !same_marker_revision(&meta, &opened) {
        return Err(invalid("pending journal changed before reading"));
    }
    let len = opened.len();
    if len > MAX_PENDING_BYTES as u64 {
        return Err(invalid("pending journal exceeds size bound"));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    (&file)
        .take((MAX_PENDING_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PENDING_BYTES {
        return Err(invalid("pending journal exceeds size bound"));
    }
    #[cfg(unix)]
    if !same_marker_revision(&opened, &file.metadata()?)
        || !marker_metadata(path)?.is_some_and(|visible| same_marker_revision(&opened, &visible))
    {
        return Err(invalid("pending journal changed during reading"));
    }
    Ok(Some((file, bytes)))
}

#[cfg(unix)]
fn same_marker_revision(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    (
        a.dev(),
        a.ino(),
        a.len(),
        a.mtime(),
        a.mtime_nsec(),
        a.ctime(),
        a.ctime_nsec(),
    ) == (
        b.dev(),
        b.ino(),
        b.len(),
        b.mtime(),
        b.mtime_nsec(),
        b.ctime(),
        b.ctime_nsec(),
    )
}

fn read_marker(path: &Path) -> io::Result<Option<Vec<u8>>> {
    Ok(open_marker(path)?.map(|(_, bytes)| bytes))
}

/// Read the marker without interpreting or removing it, including invalid opaque bytes.
pub fn read_pending(dir: &Path) -> io::Result<Option<Vec<u8>>> {
    read_marker(&path_in_owned_dir(dir)?.join(MARKER))
}

pub fn pending_digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Confirm that the exact validated marker is durable before participant writes.
/// A prior prepare may have published a marker but failed to sync its directory.
/// Missing or mismatched markers are left unchanged under the single-owner lease.
pub fn sync_pending(dir: &Path, expected_digest: [u8; 32]) -> io::Result<bool> {
    sync_pending_with_fence(dir, expected_digest, open_directory_for_sync)
}

fn sync_pending_with_fence(
    dir: &Path,
    expected_digest: [u8; 32],
    fence: impl FnOnce(&Path) -> io::Result<File>,
) -> io::Result<bool> {
    let dir = path_in_owned_dir(dir)?;
    let path = dir.join(MARKER);
    let Some((file, bytes)) = open_marker(&path)? else {
        return Ok(false);
    };
    if bytes.is_empty() || pending_digest(&bytes) != expected_digest {
        return Ok(false);
    }
    file.sync_all()?;
    fence(&dir)?;
    marker_still_matches(&path, &file, &bytes)
}

/// Remove a matching marker under the caller's single-owner lease. Pass only
/// a digest from a previously validated transaction, never from unrecognized
/// or corrupt data discovered at recovery. Missing/mismatch leaves it untouched.
pub fn clear_pending(dir: &Path, expected_digest: [u8; 32]) -> io::Result<bool> {
    clear_pending_with_fence(dir, expected_digest, open_directory_for_sync)
}

fn clear_pending_with_fence(
    dir: &Path,
    expected_digest: [u8; 32],
    fence: impl FnOnce(&Path) -> io::Result<File>,
) -> io::Result<bool> {
    let dir = path_in_owned_dir(dir)?;
    let path = dir.join(MARKER);
    let Some((original, bytes)) = open_marker(&path)? else {
        return Ok(false);
    };
    if bytes.is_empty() || pending_digest(&bytes) != expected_digest {
        return Ok(false);
    }
    let directory = fence(&dir)?;
    // The preflight sync may take time. Revalidate the named marker before
    // removing it; the caller must still hold the exclusive owner lease.
    if !marker_still_matches(&path, &original, &bytes)? {
        return Ok(false);
    }
    fs::remove_file(path)?;
    directory.sync_all()?;
    Ok(true)
}

fn marker_still_matches(path: &Path, original: &File, bytes: &[u8]) -> io::Result<bool> {
    let Some((current, visible)) = open_marker(path)? else {
        return Ok(false);
    };
    if visible != bytes {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let original = original.metadata()?;
        let current = current.metadata()?;
        if (original.dev(), original.ino()) != (current.dev(), current.ino()) {
            return Ok(false);
        }
    }
    #[cfg(not(unix))]
    let _ = (original, current);
    Ok(true)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct OwnedDir(PathBuf);

    impl OwnedDir {
        fn new() -> Self {
            let base = std::env::temp_dir().canonicalize().unwrap();
            let path = base.join(format!(
                "morecore-chest-journal-test-{}-{}",
                std::process::id(),
                TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for OwnedDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn exclusive_prepares_reopen_clear_exact_and_ignore_partial_temporary_file() {
        let dir = OwnedDir::new();
        let partial = dir.0.join(format!(".{MARKER}.old.partial.tmp"));
        fs::write(&partial, b"partial").unwrap();
        assert_eq!(read_pending(&dir.0).unwrap(), None);
        prepare_pending(&dir.0, b"first").unwrap();
        assert_eq!(
            prepare_pending(&dir.0, b"second").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(read_pending(&dir.0).unwrap().as_deref(), Some(&b"first"[..]));
        assert!(sync_pending(&dir.0, pending_digest(b"first")).unwrap());
        assert!(!sync_pending(&dir.0, pending_digest(b"second")).unwrap());
        assert!(!clear_pending(&dir.0, pending_digest(b"second")).unwrap());
        assert_eq!(read_pending(&dir.0).unwrap().as_deref(), Some(&b"first"[..]));
        assert!(clear_pending(&dir.0, pending_digest(b"first")).unwrap());
        assert!(!clear_pending(&dir.0, pending_digest(b"first")).unwrap());
        prepare_pending(&dir.0, b"second").unwrap();
        assert_eq!(read_pending(&dir.0).unwrap().as_deref(), Some(&b"second"[..]));
        assert_eq!(fs::read(partial).unwrap(), b"partial");
    }

    #[test]
    fn prepare_pending_refuses_detached_publication_after_final_fence() {
        let dir = OwnedDir::new();
        let marker = dir.0.join(MARKER);
        let detached = dir.0.join("detached");
        let bytes = b"prepared transaction";

        let error = prepare_pending_with_fence(&dir.0, bytes, |directory| {
            assert_eq!(fs::read(&marker)?, bytes);
            fs::rename(&marker, &detached)?;
            fs::write(&marker, bytes)?;
            directory.sync_all()
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("changed before prepare confirmation"));
        assert_eq!(fs::read(&marker).unwrap(), bytes);
        assert_eq!(fs::read(&detached).unwrap(), bytes);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);

        let retry = prepare_pending(&dir.0, b"other transaction").unwrap_err();
        assert_eq!(retry.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&marker).unwrap(), bytes);
        assert!(sync_pending(&dir.0, pending_digest(bytes)).unwrap());
    }

    #[test]
    fn sync_pending_refuses_identical_replacement_at_directory_fence() {
        let dir = OwnedDir::new();
        let marker = dir.0.join(MARKER);
        let detached = dir.0.join("detached");
        let bytes = b"validated transaction";
        let digest = pending_digest(bytes);
        prepare_pending(&dir.0, bytes).unwrap();

        let synced = sync_pending_with_fence(&dir.0, digest, |parent| {
            fs::rename(&marker, &detached)?;
            fs::write(&marker, bytes)?;
            open_directory_for_sync(parent)
        })
        .unwrap();
        assert!(!synced);
        assert_eq!(fs::read(&marker).unwrap(), bytes);
        assert_eq!(fs::read(&detached).unwrap(), bytes);
        assert!(sync_pending(&dir.0, digest).unwrap());
    }

    #[test]
    fn clear_pending_preserves_identical_replacement_at_directory_fence() {
        let dir = OwnedDir::new();
        let marker = dir.0.join(MARKER);
        let detached = dir.0.join("detached");
        let bytes = b"validated transaction";
        let digest = pending_digest(bytes);
        prepare_pending(&dir.0, bytes).unwrap();

        let cleared = clear_pending_with_fence(&dir.0, digest, |parent| {
            let directory = open_directory_for_sync(parent)?;
            fs::rename(&marker, &detached)?;
            fs::write(&marker, bytes)?;
            Ok(directory)
        })
        .unwrap();
        assert!(!cleared);
        assert_eq!(fs::read(&marker).unwrap(), bytes);
        assert_eq!(fs::read(&detached).unwrap(), bytes);
        assert!(clear_pending(&dir.0, digest).unwrap());
        assert!(!marker.exists());
        assert_eq!(fs::read(detached).unwrap(), bytes);
    }

    #[test]
    fn oversized_and_empty_markers_are_not_cleaned_by_reads() {
        let dir = OwnedDir::new();
        assert!(prepare_pending(&dir.0, b"").is_err());
        let marker = dir.0.join(MARKER);
        let file = File::create(&marker).unwrap();
        file.set_len(MAX_PENDING_BYTES as u64 + 1).unwrap();
        assert!(read_pending(&dir.0).is_err());
        assert!(clear_pending(&dir.0, pending_digest(b"")).is_err());
        assert_eq!(marker.metadata().unwrap().len(), MAX_PENDING_BYTES as u64 + 1);
        file.set_len(0).unwrap();
        assert_eq!(read_pending(&dir.0).unwrap(), Some(vec![]));
        assert!(!clear_pending(&dir.0, pending_digest(b"")).unwrap());
        assert!(marker.is_file());
    }

    #[test]
    fn pending_read_refuses_byte_identical_file_replaced_after_precheck() {
        let dir = OwnedDir::new();
        let marker = dir.0.join(MARKER);
        let detached = dir.0.join("detached");
        let bytes = b"validated transaction";
        prepare_pending(&dir.0, bytes).unwrap();

        let error = open_marker_after_precheck(&marker, || {
            fs::rename(&marker, &detached)?;
            fs::write(&marker, bytes)
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read(&detached).unwrap(), bytes);
        assert_eq!(read_pending(&dir.0).unwrap().as_deref(), Some(bytes.as_slice()));
    }

    #[test]
    fn pending_marker_refuses_link_inserted_after_precheck() {
        let dir = OwnedDir::new();
        let marker = dir.0.join(MARKER);
        let detached = dir.0.join("detached");
        let bytes = b"validated transaction";
        prepare_pending(&dir.0, bytes).unwrap();

        let result = open_marker_after_precheck(&marker, || {
            fs::rename(&marker, &detached)?;
            symlink(&detached, &marker)
        });
        assert!(result.is_err());
        assert_eq!(fs::read_link(&marker).unwrap(), detached);
        assert_eq!(fs::read(&detached).unwrap(), bytes);

        fs::remove_file(&marker).unwrap();
        fs::rename(&detached, &marker).unwrap();
        assert_eq!(read_pending(&dir.0).unwrap().as_deref(), Some(bytes.as_slice()));
    }

    #[test]
    fn directories_and_symlinks_are_never_used_as_regular_markers() {
        let dir = OwnedDir::new();
        let other = dir.0.join("other");
        fs::create_dir(&other).unwrap();
        let linked = dir.0.join("alias");
        symlink(&other, &linked).unwrap();
        assert!(read_pending(&linked.join(".")).is_err());
        assert!(prepare_pending(&linked, b"new").is_err());
        let marker = dir.0.join(MARKER);
        fs::write(other.join("target"), b"outside marker").unwrap();
        symlink(other.join("target"), &marker).unwrap();
        assert!(read_pending(&dir.0).is_err());
        assert!(prepare_pending(&dir.0, b"new").is_err());
        assert!(clear_pending(&dir.0, pending_digest(b"outside marker")).is_err());
        assert_eq!(fs::read(other.join("target")).unwrap(), b"outside marker");
        assert!(fs::symlink_metadata(&marker).unwrap().is_symlink());
        fs::remove_file(&marker).unwrap();
        fs::create_dir(&marker).unwrap();
        assert!(read_pending(&dir.0).is_err());
        assert!(clear_pending(&dir.0, pending_digest(b"new")).is_err());
        assert!(marker.is_dir());
    }
}
