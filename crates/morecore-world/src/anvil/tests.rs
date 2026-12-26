use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir();
        loop {
            let time = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = root.join(format!("morecore-anvil-{}-{id}-{time}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test directory: {e}"),
            }
        }
    }

    fn file(&self, pos: RegionPos) -> PathBuf {
        self.0.join(pos.file_name())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const A: ChunkPos = ChunkPos::new(-1, -32);
const B: ChunkPos = ChunkPos::new(-32, -1);
const REGION: RegionPos = RegionPos::from_chunk(A);

#[test]
fn negative_coordinates_and_occupied_slots_follow_vanilla() {
    assert_eq!(REGION, RegionPos { x: -1, z: -1 });
    assert_eq!(REGION.file_name(), "r.-1.-1.mca");
    assert_eq!(REGION.slot(A).unwrap(), 31);
    assert_eq!(REGION.slot(B).unwrap(), 992);
    assert_eq!(
        RegionPos::from_chunk(ChunkPos::new(-33, 32)),
        RegionPos { x: -2, z: 1 }
    );
    assert_eq!(
        REGION.slot(ChunkPos::new(0, -32)).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn anvil_checked_read_handle_rewinds_before_loading_header() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 42, b"saved payload")
        .unwrap();
    drop(writer);
    let before = std::fs::read(&path).unwrap();

    let mut checked = File::open(&path).unwrap();
    let mut first_word = [0; 4];
    checked.read_exact(&mut first_word).unwrap();
    assert_eq!(checked.stream_position().unwrap(), 4);
    let mut reader = RegionFile::from_read_handle(checked, REGION).unwrap();
    assert_eq!(
        reader.next_occupied_slot(0).unwrap(),
        Some(REGION.slot(A).unwrap())
    );
    let record = reader.read_chunk(A).unwrap().unwrap();
    assert_eq!(record.payload, ChunkPayload::Inline(b"saved payload".to_vec()));
    assert_eq!(record.timestamp, 42);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn anvil_publication_refuses_changed_header_after_sync() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut region = RegionFile::open_or_create(&path, REGION).unwrap();
    region
        .write_chunk(B, Compression::Uncompressed, 17, b"neighbor")
        .unwrap();
    let error = region
        .write_chunk_with_fences(
            A,
            Compression::Uncompressed,
            42,
            b"new",
            || Ok(()),
            || {
                let mut file = std::fs::OpenOptions::new().write(true).open(&path)?;
                file.seek(SeekFrom::Start((SECTOR + REGION.slot(A)? * 4) as u64))?;
                file.write_all(&43_u32.to_be_bytes())?;
                file.sync_data()
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("header changed"));
    assert!(
        region
            .read_chunk(B)
            .unwrap_err()
            .to_string()
            .contains("publication failed")
    );
    let mut reopened = RegionFile::open(&path, REGION).unwrap();
    assert_eq!(reopened.read_chunk(A).unwrap().unwrap().timestamp, 43);
    assert_eq!(
        reopened.read_chunk(B).unwrap().unwrap().payload,
        ChunkPayload::Inline(b"neighbor".to_vec())
    );
}

#[test]
fn stale_empty_anvil_slot_is_not_reported_absent_after_publication() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    std::fs::write(&path, []).unwrap();
    let mut stale = RegionFile::open(&path, REGION).unwrap();
    assert!(stale.read_chunk(A).unwrap().is_none());

    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(B, Compression::Uncompressed, 1, b"other B")
        .unwrap();
    // Initializing or writing a different slot does not occupy A.
    assert!(stale.read_chunk(A).unwrap().is_none());
    writer
        .write_chunk(A, Compression::Uncompressed, 2, b"new A")
        .unwrap();
    let before = std::fs::read(&path).unwrap();

    let error = stale.read_chunk(A).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("location changed after opening"));
    let fresh = RegionFile::open(&path, REGION)
        .unwrap()
        .read_chunk(A)
        .unwrap()
        .unwrap();
    assert_eq!(fresh.timestamp, 2);
    assert_eq!(fresh.payload, ChunkPayload::Inline(b"new A".to_vec()));
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn stale_anvil_reader_refuses_returned_extent_with_new_timestamp() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    let slot = REGION.slot(A).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 1, b"old A")
        .unwrap();
    let mut stale = RegionFile::open(&path, REGION).unwrap();
    let original_extent = stale.slots[slot].packed();

    writer
        .write_chunk(A, Compression::Uncompressed, 2, b"middle A")
        .unwrap();
    assert_ne!(writer.slots[slot].packed(), original_extent);
    writer
        .write_chunk(A, Compression::Uncompressed, 3, b"latest A")
        .unwrap();
    assert_eq!(writer.slots[slot].packed(), original_extent);
    let before = std::fs::read(&path).unwrap();

    let error = stale.read_chunk(A).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("timestamp changed after opening"));
    let fresh = RegionFile::open(&path, REGION)
        .unwrap()
        .read_chunk(A)
        .unwrap()
        .unwrap();
    assert_eq!(fresh.timestamp, 3);
    assert_eq!(fresh.payload, ChunkPayload::Inline(b"latest A".to_vec()));
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn anvil_read_refuses_slot_recycled_after_initial_observation() {
    let tmp = Temp::new();
    let path = tmp.file(REGION);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 1, b"old A")
        .unwrap();
    let mut reader = RegionFile::open(&path, REGION).unwrap();

    let error = reader
        .read_chunk_with_fence(A, || {
            writer.write_chunk(A, Compression::Uncompressed, 2, b"new A")?;
            writer.write_chunk(B, Compression::Uncompressed, 3, b"new B")
        })
        .unwrap_err();
    assert!(error.to_string().contains("location changed after opening"));
    let mut reopened = RegionFile::open(&path, REGION).unwrap();
    for (pos, expected) in [(A, b"new A"), (B, b"new B")] {
        assert_eq!(
            reopened.read_chunk(pos).unwrap().unwrap().payload,
            ChunkPayload::Inline(expected.to_vec())
        );
    }
}

#[test]
fn stale_anvil_reader_refuses_recycled_sectors_from_another_slot() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 1, b"original A")
        .unwrap();
    let mut stale = RegionFile::open(&path, REGION).unwrap();
    let original_sector = stale.slots[REGION.slot(A).unwrap()].sector;

    writer
        .write_chunk(A, Compression::Uncompressed, 2, b"updated A")
        .unwrap();
    writer
        .write_chunk(B, Compression::Uncompressed, 3, b"other B")
        .unwrap();
    assert_eq!(writer.slots[REGION.slot(B).unwrap()].sector, original_sector);
    let before = std::fs::read(&path).unwrap();

    let error = stale.read_chunk(A).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("location changed after opening"));
    let mut fresh = RegionFile::open(&path, REGION).unwrap();
    assert_eq!(
        fresh.read_chunk(A).unwrap().unwrap().payload,
        ChunkPayload::Inline(b"updated A".to_vec())
    );
    assert_eq!(
        fresh.read_chunk(B).unwrap().unwrap().payload,
        ChunkPayload::Inline(b"other B".to_vec())
    );
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn stale_anvil_writer_refuses_to_overwrite_another_slots_sectors() {
    let temp = Temp::new();
    let path = temp.file(REGION);
    let mut first = RegionFile::open_or_create(&path, REGION).unwrap();
    let mut stale = RegionFile::open_for_update(&path, REGION).unwrap();
    first
        .write_chunk(A, Compression::Uncompressed, 5, b"first slot")
        .unwrap();
    let saved = std::fs::read(&path).unwrap();
    let error = stale
        .write_chunk(B, Compression::Uncompressed, 6, b"second slot")
        .unwrap_err();
    assert!(error.to_string().contains("header changed after opening"));
    assert_eq!(std::fs::read(&path).unwrap(), saved);
    let mut reopened = RegionFile::open_for_update(&path, REGION).unwrap();
    assert!(reopened.read_chunk(B).unwrap().is_none());
    reopened
        .write_chunk(B, Compression::Uncompressed, 6, b"second slot")
        .unwrap();
    // The successful writer refreshed its cached header and is still usable.
    reopened
        .write_chunk(B, Compression::Uncompressed, 7, b"updated second slot")
        .unwrap();
    let mut read = RegionFile::open(&path, REGION).unwrap();
    let a = read.read_chunk(A).unwrap().unwrap();
    let b = read.read_chunk(B).unwrap().unwrap();
    assert_eq!(a.payload, ChunkPayload::Inline(b"first slot".to_vec()));
    assert_eq!(a.timestamp, 5);
    assert_eq!(b.payload, ChunkPayload::Inline(b"updated second slot".to_vec()));
    assert_eq!(b.timestamp, 7);
}

#[test]
fn anvil_discards_truncated_staged_payload_before_publishing_slot() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 5, b"original A")
        .unwrap();
    let original = std::fs::read(&path).unwrap();
    let error = writer
        .write_chunk_with_staging_fence(A, Compression::Uncompressed, 6, b"staged A", || {
            std::fs::OpenOptions::new()
                .write(true)
                .open(&path)?
                .set_len(original.len() as u64)
        })
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("staged Anvil record was truncated"));
    assert_eq!(std::fs::read(&path).unwrap(), original);
    let mut reopened = RegionFile::open(&path, REGION).unwrap();
    let a = reopened.read_chunk(A).unwrap().unwrap();
    assert_eq!(a.timestamp, 5);
    assert_eq!(a.payload, ChunkPayload::Inline(b"original A".to_vec()));
}

#[test]
fn anvil_discards_changed_same_length_stage_and_reopens_old_record() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 5, b"original A")
        .unwrap();
    let image = std::fs::read(&path).unwrap();
    let error = writer
        .write_chunk_with_staging_fence(A, Compression::Uncompressed, 6, b"staged!!!", || {
            let mut file = OpenOptions::new().write(true).open(&path)?;
            file.seek(SeekFrom::Start((image.len() + RECORD_HEADER) as u64))?;
            file.write_all(b"changed!!")?;
            file.sync_data()
        })
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("staged Anvil record payload changed"));
    assert_eq!(&std::fs::read(&path).unwrap()[..image.len()], &image);
    let mut reopened = RegionFile::open(&path, REGION).unwrap();
    let a = reopened.read_chunk(A).unwrap().unwrap();
    assert_eq!(a.timestamp, 5);
    assert_eq!(a.payload, ChunkPayload::Inline(b"original A".to_vec()));
}

#[test]
fn anvil_update_and_confirmation_refuse_truncated_neighbor_with_same_header() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let mut existing = RegionFile::open_or_create(&path, REGION).unwrap();
    existing
        .write_chunk(A, Compression::Uncompressed, 5, b"preserve this slot")
        .unwrap();
    let mut reopened = RegionFile::open_for_update(&path, REGION).unwrap();
    let intact = std::fs::read(&path).unwrap();

    // Remove the published payload without changing either header sector.
    OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(HEADER as u64)
        .unwrap();
    let truncated = std::fs::read(&path).unwrap();
    assert_eq!(truncated, intact[..HEADER]);
    for handle in [&mut existing, &mut reopened] {
        let confirm = handle.confirm_current_data().unwrap_err();
        assert_eq!(confirm.kind(), io::ErrorKind::InvalidData);
        assert!(confirm.to_string().contains("file shrank after opening"));
        let write = handle
            .write_chunk(B, Compression::Uncompressed, 6, b"new slot")
            .unwrap_err();
        assert_eq!(write.kind(), io::ErrorKind::InvalidData);
        assert!(write.to_string().contains("file shrank after opening"));
        assert_eq!(std::fs::read(&path).unwrap(), truncated);
    }
    assert!(RegionFile::open(&path, REGION).is_err());
}

#[test]
fn save_reopen_and_reuse_previous_extents_without_touching_neighbors() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    let mut r = RegionFile::open_or_create(&file, REGION).unwrap();
    assert_eq!(r.read_chunk(A).unwrap(), None);
    let first = vec![0x11; 5000];
    r.write_chunk(A, Compression::Zlib, 0x0102_0304, &first).unwrap();
    r.write_chunk(B, Compression::Uncompressed, 42, b"other").unwrap();
    let rlen = std::fs::metadata(&file).unwrap().len();
    // Alternate copy-on-write updates across available and just-freed disk extents.
    r.write_chunk(A, Compression::Lz4, 17, b"update one").unwrap();
    r.write_chunk(A, Compression::Gzip, 18, b"update two").unwrap();
    assert_eq!(std::fs::metadata(&file).unwrap().len(), rlen + SECTOR as u64);
    drop(r);
    let mut r = RegionFile::open(file, REGION).unwrap();
    assert_eq!(
        r.read_chunk(A).unwrap(),
        Some(ChunkRecord {
            compression: Compression::Gzip,
            timestamp: 18,
            payload: ChunkPayload::Inline(b"update two".to_vec())
        })
    );
    assert_eq!(
        r.read_chunk(B).unwrap(),
        Some(ChunkRecord {
            compression: Compression::Uncompressed,
            timestamp: 42,
            payload: ChunkPayload::Inline(b"other".to_vec())
        })
    );
    assert_eq!(
        r.write_chunk(A, Compression::Gzip, 19, b"no").unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
}

#[test]
fn wire_bytes_match_header_and_record_layout() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    let mut r = RegionFile::open_or_create(&file, REGION).unwrap();
    r.write_chunk(A, Compression::Zlib, 0x0102_0304, b"abc").unwrap();
    let bytes = std::fs::read(file).unwrap();
    let entry = REGION.slot(A).unwrap() * 4;
    assert_eq!(&bytes[entry..entry + 4], &[0, 0, 2, 1]);
    assert_eq!(&bytes[SECTOR + entry..SECTOR + entry + 4], &[1, 2, 3, 4]);
    assert_eq!(&bytes[HEADER..HEADER + 8], b"\x00\x00\x00\x04\x02abc");
    assert_eq!(bytes.len(), HEADER + SECTOR);
    assert!(bytes[HEADER + 8..].iter().all(|&b| b == 0));
}

fn fixture(path: &Path, entries: &[(ChunkPos, u32)], record: &[u8]) {
    let mut bytes = vec![0; HEADER];
    for &(pos, packed) in entries {
        let offset = REGION.slot(pos).unwrap() * 4;
        bytes[offset..offset + 4].copy_from_slice(&packed.to_be_bytes());
    }
    bytes.extend_from_slice(record);
    std::fs::write(path, bytes).unwrap();
}

#[test]
fn refuses_overlapping_out_of_bounds_and_header_sector_references() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    for locations in [
        vec![(A, 0x201), (B, 0x201)],
        vec![(A, 0x101)],
        vec![(A, 0x203)],
        vec![(A, 0x200)],
    ] {
        fixture(&file, &locations, &[0; SECTOR]);
        let error = RegionFile::open(&file, REGION).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
    std::fs::write(&file, b"not a complete header").unwrap();
    assert_eq!(
        RegionFile::open(&file, REGION).err().unwrap().kind(),
        io::ErrorKind::InvalidData
    );
}

#[cfg(unix)]
#[test]
fn writable_region_open_refuses_aliases_without_initializing_their_targets() {
    use std::os::unix::fs::symlink;
    let dir = Temp::new();
    let target = dir.0.join("target.mca");
    let region_path = dir.file(REGION);
    std::fs::write(&target, b"").unwrap();
    symlink(&target, &region_path).unwrap();
    let openers: [fn(&Path, RegionPos) -> io::Result<RegionFile>; 2] = [
        |path, pos| RegionFile::open_for_update(path, pos),
        |path, pos| RegionFile::open_or_create(path, pos),
    ];
    for open in openers {
        assert_eq!(
            open(&region_path, REGION).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(std::fs::read(&target).unwrap().is_empty());
    }
    std::fs::remove_file(&region_path).unwrap();
    let absent = dir.0.join("absent.mca");
    symlink(&absent, &region_path).unwrap();
    assert_eq!(
        RegionFile::open_or_create(&region_path, REGION)
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::InvalidData,
    );
    assert!(!absent.exists());
    std::fs::remove_file(&region_path).unwrap();
    let mut created = RegionFile::open_or_create(&region_path, REGION).unwrap();
    created
        .write_chunk(A, Compression::Uncompressed, 42, b"ordinary file")
        .unwrap();
    assert_eq!(created.read_chunk(A).unwrap().unwrap().timestamp, 42);
}

#[test]
fn replacing_a_record_refuses_malformed_headers_without_changing_archive() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    for record in [
        b"\x00\x00\x00".as_slice(),
        b"\xff\xff\xff\xff\x02",
        b"\x00\x00\x00\x03\x02X",
        b"\x00\x00\x00\x01\x05",
        b"\x00\x00\x00\x02\x82X",
        b"\x00\x00\x00\x00\x02",
    ] {
        fixture(&file, &[(A, 0x201)], record);
        let before = std::fs::read(&file).unwrap();
        let mut writer = RegionFile::open_for_update(&file, REGION).unwrap();
        assert_eq!(
            writer
                .write_chunk(A, Compression::Uncompressed, 42, b"replace")
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidData,
        );
        assert_eq!(std::fs::read(&file).unwrap(), before);
    }
    fixture(&file, &[(A, 0x201)], b"\x00\x00\x00\x02\x03X");
    let mut writer = RegionFile::open_for_update(&file, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 42, b"replace")
        .unwrap();
    let actual = RegionFile::open(&file, REGION)
        .unwrap()
        .read_chunk(A)
        .unwrap()
        .unwrap();
    assert_eq!(actual.payload, ChunkPayload::Inline(b"replace".to_vec()));
    assert_eq!(actual.timestamp, 42);
}

#[test]
fn validates_lengths_and_external_markers_before_reading_payload() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    let location = [(A, 0x201)];
    for record in [
        b"\x00\x00\x00".as_slice(),
        b"\xff\xff\xff\xff\x02",
        b"\x00\x00\x00\x03\x02X",
        b"\x00\x00\x00\x01\x05",
        b"\x00\x00\x00\x02\x82X",
        b"\x00\x00\x00\x00\x02",
    ] {
        fixture(&file, &location, record);
        let mut r = RegionFile::open(&file, REGION).unwrap();
        assert_eq!(r.read_chunk(A).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
    // A briefly open vanilla region may have a short final sector, as long as the data exists.
    fixture(&file, &location, b"\x00\x00\x00\x02\x03X");
    let mut r = RegionFile::open(&file, REGION).unwrap();
    assert_eq!(
        r.read_chunk(A).unwrap().unwrap().payload,
        ChunkPayload::Inline(b"X".to_vec())
    );
    fixture(&file, &location, b"\x00\x00\x00\x01\x82");
    let mut r = RegionFile::open(&file, REGION).unwrap();
    assert_eq!(
        r.read_chunk(A).unwrap().unwrap(),
        ChunkRecord {
            compression: Compression::Zlib,
            timestamp: 0,
            payload: ChunkPayload::External {
                file_name: "c.-1.-32.mcc".to_owned()
            }
        }
    );
}

#[test]
fn inline_region_writer_keeps_external_record_and_sidecar() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    let sidecar = file.with_file_name(format!("c.{}.{}.mcc", A.x, A.z));
    fixture(&file, &[(A, 0x201)], b"\x00\x00\x00\x01\x82");
    std::fs::write(&sidecar, b"fixture sidecar bytes").unwrap();
    let original = std::fs::read(&file).unwrap();

    let mut region = RegionFile::open_for_update(&file, REGION).unwrap();
    let refused = region.write_chunk(A, Compression::Zlib, 99, b"inline");
    assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::Unsupported);
    assert_eq!(std::fs::read(&file).unwrap(), original);
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"fixture sidecar bytes");
    region
        .write_chunk(B, Compression::Uncompressed, 40, b"neighbor")
        .unwrap();
    assert!(matches!(
        region.read_chunk(A).unwrap().unwrap().payload,
        ChunkPayload::External { .. }
    ));
    assert_eq!(
        region.read_chunk(B).unwrap().unwrap().payload,
        ChunkPayload::Inline(b"neighbor".to_vec())
    );
}

#[test]
fn maximum_inline_record_is_bounded_and_larger_one_never_publishes() {
    let dir = Temp::new();
    let file = dir.file(REGION);
    let mut r = RegionFile::open_or_create(&file, REGION).unwrap();
    let payload = vec![1; MAX_INLINE_BYTES + 1];
    let oversized = r
        .write_chunk(A, Compression::Uncompressed, 1, &payload)
        .unwrap_err();
    assert_eq!(oversized.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(r.read_chunk(A).unwrap(), None);
    assert_eq!(std::fs::metadata(&file).unwrap().len(), HEADER as u64);
    r.write_chunk(A, Compression::Uncompressed, 2, &payload[..MAX_INLINE_BYTES])
        .unwrap();
    assert_eq!(
        r.read_chunk(A).unwrap().unwrap().payload,
        ChunkPayload::Inline(payload[..MAX_INLINE_BYTES].to_vec())
    );
}

fn run_vanilla_region_file(operation: &str, file: &Path) {
    run_vanilla_region_file_with_args(operation, file, &[]);
}

fn run_vanilla_region_file_with_args(operation: &str, file: &Path, args: &[&std::ffi::OsStr]) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/RegionFileInterop.java");
    let cp = std::env::var_os("MORECORE_VANILLA_CP").expect("set MORECORE_VANILLA_CP");
    let java = std::env::var_os("MORECORE_JAVA").unwrap_or_else(|| "java".into());
    let out = std::process::Command::new(&java)
        .arg("--class-path")
        .arg(&cp)
        .arg(&fixture)
        .arg(operation)
        .arg(file)
        .args(args)
        .output()
        .expect("launch fixture JDK");
    assert!(
        out.status.success(),
        "vanilla {operation} failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Cross-read an actual owned 1.21.11 save, editing only a copied container.
#[test]
#[ignore = "requires a local owned r.0.0.mca and the Mojang-mapped 1.21.11 classpath"]
fn current_world_region_metadata_round_trips_vanilla() {
    use morecore_nbt::{ReadLimits, Tag, read_named_with_duplicates, write_named};
    use std::ffi::OsStr;

    let source = PathBuf::from(std::env::var_os("MC_ANVIL_CURRENT_FIXTURE").expect("owned r.0.0.mca path"));
    assert_eq!(source.file_name(), Some(OsStr::new("r.0.0.mca")));
    let metadata = source.symlink_metadata().unwrap();
    assert!(metadata.is_file() && metadata.len() <= 16 * 1024 * 1024);
    let source_bytes = std::fs::read(&source).unwrap();
    let dir = Temp::new();
    let target = ChunkPos::new(0, 0);
    let neighbor = ChunkPos::new(1, 0);
    let region_pos = RegionPos::from_chunk(target);
    let copy = dir.file(region_pos);
    std::fs::write(&copy, &source_bytes).unwrap();
    let original_nbt = dir.0.join("original.nbt");
    let edited_nbt = dir.0.join("edited.nbt");
    let java = |mode, data: &Path| {
        run_vanilla_region_file_with_args(mode, &copy, &[OsStr::new("0"), OsStr::new("0"), data.as_os_str()])
    };
    java("unpack-nbt", &original_nbt);
    let original = std::fs::read(&original_nbt).unwrap();
    let mut remaining = original.as_slice();
    let (name, mut value, duplicates) =
        read_named_with_duplicates(&mut remaining, ReadLimits::trusted()).unwrap();
    assert!(!duplicates && remaining.is_empty());
    assert_eq!(value.get("DataVersion"), Some(&Tag::Int(4671)));
    assert_eq!(value.get("xPos"), Some(&Tag::Int(0)));
    assert_eq!(value.get("zPos"), Some(&Tag::Int(0)));
    assert_eq!(value.get_str("Status"), Some("minecraft:full"));
    let inhabited = value.get_i64("InhabitedTime").expect("vanilla chunk metadata");
    value.insert("InhabitedTime", inhabited.checked_add(1).unwrap());
    let mut expected = Vec::new();
    write_named(&mut expected, &name, &value).unwrap();
    std::fs::write(&edited_nbt, &expected).unwrap();

    let mut writer = RegionFile::open_for_update(&copy, region_pos).unwrap();
    let before = writer
        .read_chunk(neighbor)
        .unwrap()
        .expect("saved adjacent chunk");
    let timestamp = writer
        .read_chunk(target)
        .unwrap()
        .expect("saved source chunk")
        .timestamp;
    writer
        .write_chunk(target, Compression::Uncompressed, timestamp, &expected)
        .unwrap();
    drop(writer);
    java("verify-nbt", &edited_nbt);

    let mut reopened = RegionFile::open(&copy, region_pos).unwrap();
    let changed = reopened.read_chunk(target).unwrap().unwrap();
    let ChunkPayload::Inline(again) = changed.payload else {
        panic!("expected inline record")
    };
    assert_eq!(changed.timestamp, timestamp);
    assert_eq!(reopened.read_chunk(neighbor).unwrap(), Some(before));
    let mut input = again.as_slice();
    let (restored_name, mut restored, duplicates) =
        read_named_with_duplicates(&mut input, ReadLimits::trusted()).unwrap();
    assert!(!duplicates && input.is_empty());
    assert_eq!(restored.get_i64("InhabitedTime"), Some(inhabited + 1));
    restored.insert("InhabitedTime", inhabited);
    let mut before = original.as_slice();
    let original_named = read_named_with_duplicates(&mut before, ReadLimits::trusted()).unwrap();
    assert_eq!((restored_name, restored, false), original_named);
    assert_eq!(std::fs::read(&source).unwrap(), source_bytes);
}

/// Optional cross-check against the official RegionFile API. Set MORECORE_VANILLA_CP to a
/// Mojang-mapped 1.21.11 JAR and runtime dependencies; use MORECORE_JAVA to override the JDK.
#[test]
#[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
fn vanilla_regionfile_reads_and_writes_our_container() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    run_vanilla_region_file("write", &path);
    // DEFLATE of the same four-byte NBT from a separate zlib implementation.
    let encoded = b"\x78\x9c\xe3\x62\x60\x60\x00\x00\x00\x2c\x00\x0b";
    let mut reader = RegionFile::open(&path, REGION).unwrap();
    let record = reader.read_chunk(A).unwrap().unwrap();
    assert_eq!(record.compression, Compression::Zlib);
    assert_eq!(record.payload, ChunkPayload::Inline(encoded.to_vec()));
    assert_eq!(reader.read_chunk(B).unwrap(), None);

    let other = dir.0.join("rust").join(REGION.file_name());
    std::fs::create_dir(other.parent().unwrap()).unwrap();
    let mut writer = RegionFile::open_or_create(&other, REGION).unwrap();
    writer.write_chunk(A, Compression::Zlib, 0, encoded).unwrap();
    drop(writer);
    run_vanilla_region_file("verify", &other);
}

/// A vanilla writer reopens a Rust-written multisector record and shrinks it in place.
#[test]
#[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
fn vanilla_rewrites_multisector_inline_record_without_touching_neighbor() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let len = 12_500u32;
    let mut payload = vec![10, 0, 0, 7, 0, 4, b'b', b'l', b'o', b'b'];
    payload.extend_from_slice(&len.to_be_bytes());
    payload.extend((0..len).map(|i| (i * 13 + 19) as u8));
    payload.push(0);
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 1, &payload)
        .unwrap();
    let neighbor = [10, 0, 0, 1, 0, 1, b'n', 37, 0];
    writer
        .write_chunk(B, Compression::Uncompressed, 2, &neighbor)
        .unwrap();
    let saved_neighbor = writer.read_chunk(B).unwrap().unwrap();
    drop(writer);

    run_vanilla_region_file("rewrite-multisector", &path);

    let mut region = RegionFile::open(&path, REGION).unwrap();
    let replacement = region.read_chunk(A).unwrap().unwrap();
    assert_eq!(replacement.compression, Compression::Uncompressed);
    assert_eq!(replacement.payload, ChunkPayload::Inline(vec![10, 0, 0, 0]));
    assert_eq!(region.read_chunk(B).unwrap(), Some(saved_neighbor));
    assert_eq!(region.read_chunk(ChunkPos::new(-2, -32)).unwrap(), None);
}

/// Java writes a genuine external sidecar and later reads it alongside a Rust-written neighbor.
#[test]
#[ignore = "requires the local Mojang-mapped 1.21.11 classpath"]
fn vanilla_external_regionfile_survives_inline_neighbor_save() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    run_vanilla_region_file("write-external", &path);

    let mut region = RegionFile::open_for_update(&path, REGION).unwrap();
    let ChunkPayload::External { file_name } = region.read_chunk(A).unwrap().unwrap().payload else {
        panic!("this fixture must exceed the inline sector limit");
    };
    let sidecar = path.with_file_name(file_name);
    let original_sidecar = std::fs::read(&sidecar).unwrap();
    assert!(original_sidecar.len() > MAX_INLINE_BYTES);
    let original_region = std::fs::read(&path).unwrap();
    let nbt = [10, 0, 0, 0];
    assert_eq!(
        region
            .write_chunk(A, Compression::Uncompressed, 1, &nbt)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Unsupported
    );
    assert_eq!(std::fs::read(&path).unwrap(), original_region);
    region.write_chunk(B, Compression::Uncompressed, 2, &nbt).unwrap();
    drop(region);
    assert_eq!(std::fs::read(&sidecar).unwrap(), original_sidecar);
    run_vanilla_region_file("verify-external", &path);
}

#[cfg(any(unix, windows))]
#[test]
fn anvil_does_not_publish_to_a_backup_linked_during_staging() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let linked = dir.0.join("late-backup.mca");
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 5, b"durable original")
        .unwrap();
    let mut linked_image = Vec::new();
    let refused =
        writer.write_chunk_with_staging_fence(A, Compression::Uncompressed, 6, b"new payload", || {
            std::fs::hard_link(&path, &linked)?;
            linked_image = std::fs::read(&linked)?;
            Ok(())
        });
    let error = refused.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("unshared regular file"));
    assert_eq!(std::fs::read(&linked).unwrap(), linked_image);
    let old = RegionFile::open(&linked, REGION)
        .unwrap()
        .read_chunk(A)
        .unwrap()
        .unwrap();
    assert_eq!(old.timestamp, 5);
    assert_eq!(old.payload, ChunkPayload::Inline(b"durable original".to_vec()));

    std::fs::remove_file(&linked).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 7, b"retry")
        .unwrap();
    let new = writer.read_chunk(A).unwrap().unwrap();
    assert_eq!(new.timestamp, 7);
    assert_eq!(new.payload, ChunkPayload::Inline(b"retry".to_vec()));
}

#[cfg(any(unix, windows))]
#[test]
fn linked_file_refuses_header_initialization_and_open_handle_writes() {
    let dir = Temp::new();
    let path = dir.file(REGION);
    let linked = dir.0.join("linked.mca");
    std::fs::write(&path, []).unwrap();
    std::fs::hard_link(&path, &linked).unwrap();
    assert!(matches!(
        RegionFile::open_or_create(&path, REGION),
        Err(e) if e.kind() == io::ErrorKind::InvalidData
    ));
    assert!(std::fs::read(&linked).unwrap().is_empty());
    assert_eq!(
        RegionFile::open(&path, REGION).unwrap().read_chunk(A).unwrap(),
        None
    );

    std::fs::remove_file(&linked).unwrap();
    let mut writer = RegionFile::open_or_create(&path, REGION).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 1, b"before")
        .unwrap();
    std::fs::hard_link(&path, &linked).unwrap();
    let prior = std::fs::read(&linked).unwrap();
    assert_eq!(
        writer
            .write_chunk(A, Compression::Uncompressed, 2, b"after")
            .unwrap_err()
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(std::fs::read(&path).unwrap(), prior);
    assert_eq!(std::fs::read(&linked).unwrap(), prior);
    std::fs::remove_file(&linked).unwrap();
    writer
        .write_chunk(A, Compression::Uncompressed, 2, b"after")
        .unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), prior);
}

#[test]
fn occupied_slot_cursor_visits_only_existing_records_in_anvil_order() {
    let dir = Temp::new();
    let region_pos = RegionPos { x: -1, z: -2 };
    let path = dir.file(region_pos);
    let mut region = RegionFile::open_or_create(&path, region_pos).unwrap();
    let fixtures: [(usize, ChunkPos, &[u8]); 3] = [
        (31, ChunkPos::new(-1, -64), b"row end"),
        (32, ChunkPos::new(-32, -63), b"next row"),
        (1023, ChunkPos::new(-1, -33), b"last"),
    ];
    assert_eq!(region.next_occupied_slot(0).unwrap(), None);
    for (_, pos, bytes) in fixtures.iter().rev() {
        region
            .write_chunk(*pos, Compression::Uncompressed, 42, bytes)
            .unwrap();
    }
    drop(region);
    let before = std::fs::read(&path).unwrap();
    let mut region = RegionFile::open(&path, region_pos).unwrap();
    let mut first = 0;
    for (slot, pos, bytes) in fixtures {
        assert_eq!(region.next_occupied_slot(first).unwrap(), Some(slot));
        let record = region.read_chunk(pos).unwrap().unwrap();
        assert_eq!(record.payload, ChunkPayload::Inline(bytes.to_vec()));
        assert_eq!(record.timestamp, 42);
        first = slot + 1;
    }
    assert_eq!(region.next_occupied_slot(first).unwrap(), None);
    assert_eq!(region.next_occupied_slot(usize::MAX).unwrap(), None);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

/// Reuse the checksum-pinned owned r.0.0.mca used by the current-world interop test.
/// No Java runtime is needed here; raw archive bytes form the comparison baseline.
#[test]
#[ignore = "requires a pinned owned 1.21.11 region fixture"]
fn current_world_occupied_slot_cursor_matches_exact_saved_records() {
    let source = PathBuf::from(std::env::var_os("MC_ANVIL_CURRENT_FIXTURE").expect("owned r.0.0.mca path"));
    let source_bytes = std::fs::read(&source).unwrap();
    // This fixture is the top-left 20×20 square of an otherwise empty 32×32 table.
    assert_eq!(source_bytes.len(), 1_646_592);
    let region_pos = RegionPos { x: 0, z: 0 };
    let dir = Temp::new();
    let copy = dir.file(region_pos);
    std::fs::write(&copy, &source_bytes).unwrap();
    let mut region = RegionFile::open(&copy, region_pos).unwrap();
    let mut first = 0;
    let mut records = 0;
    for z in 0..32 {
        for x in 0..32 {
            let slot = (z * 32 + x) as usize;
            let location = u32::from_be_bytes(source_bytes[slot * 4..slot * 4 + 4].try_into().unwrap());
            assert_eq!(location != 0, x < 20 && z < 20);
            if location == 0 {
                continue;
            }
            assert_eq!(region.next_occupied_slot(first).unwrap(), Some(slot));
            let record = region.read_chunk(ChunkPos::new(x, z)).unwrap().unwrap();
            let head = (location >> 8) as usize * 4096;
            let length = u32::from_be_bytes(source_bytes[head..head + 4].try_into().unwrap()) as usize;
            let stamp = 4096 + slot * 4;
            assert_eq!(record.timestamp.to_be_bytes(), source_bytes[stamp..stamp + 4]);
            assert_eq!(source_bytes[head + 4], 2);
            assert_eq!(record.compression, Compression::Zlib);
            assert_eq!(
                &record.payload,
                &ChunkPayload::Inline(source_bytes[head + 5..head + 4 + length].to_vec())
            );
            first = slot + 1;
            records += 1;
        }
    }
    assert_eq!(records, 400);
    assert_eq!(region.next_occupied_slot(first).unwrap(), None);
    assert_eq!(std::fs::read(&copy).unwrap(), source_bytes);
    assert_eq!(std::fs::read(source).unwrap(), source_bytes);
}
