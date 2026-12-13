//! Static offline JDK layout check. No launcher, library or plugin code is executed.

use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const USAGE: &str = "Usage: morecore bridge-doctor <java-home>";
const MAX_RELEASE: u64 = 65_536;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Os {
    Linux,
    Mac,
    Windows,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arch {
    X64,
    Arm64,
}

fn os(s: &str) -> Option<Os> {
    match s {
        "linux" | "Linux" => Some(Os::Linux),
        "macos" | "Darwin" | "Mac OS X" => Some(Os::Mac),
        "windows" | "Windows" => Some(Os::Windows),
        _ => None,
    }
}

fn arch(s: &str) -> Option<Arch> {
    match s {
        "x86_64" | "amd64" => Some(Arch::X64),
        "aarch64" | "arm64" => Some(Arch::Arm64),
        _ => None,
    }
}

fn release(text: &str, host: Os, cpu: Arch) -> Result<&str, &'static str> {
    let keys = ["JAVA_VERSION", "OS_NAME", "OS_ARCH", "MODULES"];
    let mut fields = [None; 4];
    for line in text.lines() {
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let Some(i) = keys.iter().position(|k| *k == key.trim()) else {
            continue;
        };
        if key != keys[i] || fields[i].is_some() {
            return Err("ambiguous JDK release metadata");
        }
        let field = raw
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .ok_or("invalid release field")?;
        if field
            .bytes()
            .any(|b| !(0x20..=0x7e).contains(&b) || matches!(b, b'"' | b'\\'))
        {
            return Err("invalid release field");
        }
        fields[i] = Some(field);
    }
    let [Some(version), Some(system), Some(machine), Some(modules)] = fields else {
        return Err("incomplete JDK release metadata");
    };
    let mut parts = version.split('.');
    if parts.next() != Some("25")
        || parts.clone().count() > 3
        || parts.any(|p| {
            p.is_empty()
                || p.len() > 5
                || p.len() > 1 && p.starts_with('0')
                || !p.bytes().all(|b| b.is_ascii_digit())
        })
    {
        return Err("expected a JDK 25 release, not an EA or another major version");
    }
    if os(system) != Some(host) || arch(machine) != Some(cpu) {
        return Err("JDK OS or architecture does not match this build");
    }
    if !["java.base", "jdk.compiler"]
        .iter()
        .all(|name| modules.split_ascii_whitespace().any(|m| m == *name))
    {
        return Err("release metadata does not declare a full JDK");
    }
    Ok(version)
}

fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

fn ordinary(path: &Path) -> Result<Metadata, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "required JDK file missing or unreadable")?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("expected a nonempty ordinary JDK file, not a symlink");
    }
    Ok(meta)
}

fn open(path: &Path) -> Result<File, &'static str> {
    ordinary(path)?;
    let file = File::open(path).map_err(|_| "cannot open required JDK file")?;
    if !file.metadata().is_ok_and(|m| m.is_file() && m.len() != 0) {
        return Err("opened JDK file is not ordinary");
    }
    Ok(file)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeKind {
    Library,
    Launcher,
}

fn launcher(path: &Path, host: Os, cpu: Arch) -> Result<(), &'static str> {
    let meta = ordinary(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err("required JDK launcher is not executable");
        }
    }
    #[cfg(not(unix))]
    let _ = meta;
    native_header(open(path)?, host, cpu, NativeKind::Launcher)
}

const FAT_MAGIC: [u8; 4] = [0xca, 0xfe, 0xba, 0xbe];
const FAT_MAGIC_64: [u8; 4] = [0xca, 0xfe, 0xba, 0xbf];
const MAX_FAT_SLICES: u32 = 16;

fn mach_cpu(cpu: Arch) -> u32 {
    match cpu {
        Arch::X64 => 0x0100_0007,
        Arch::Arm64 => 0x0100_000c,
    }
}

fn thin_mach_image(header: &[u8; 64], cpu: Arch, subtype: Option<u32>, kind: NativeKind) -> bool {
    let le32 = |i| u32::from_le_bytes(header[i..i + 4].try_into().expect("fixed Mach-O fields"));
    header.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        && le32(4) == mach_cpu(cpu)
        && subtype.is_none_or(|value| le32(8) == value)
        && le32(12)
            == match kind {
                NativeKind::Library => 6,  // MH_DYLIB
                NativeKind::Launcher => 2, // MH_EXECUTE
            }
}

fn fat_mach_image(
    file: &mut (impl Read + Seek),
    outer_header: &[u8; 64],
    cpu: Arch,
    kind: NativeKind,
) -> Result<(), &'static str> {
    let bad = "invalid or ambiguous universal Mach-O JDK image";
    // The canonical fat header/records are big-endian even for little-endian dylib slices.
    let wide = outer_header.starts_with(&FAT_MAGIC_64);
    let count = u32::from_be_bytes(outer_header[4..8].try_into().expect("fixed count"));
    if !(1..=MAX_FAT_SLICES).contains(&count) {
        return Err(bad);
    }
    let record_len = if wide { 32 } else { 20 };
    let table_end = 8 + u64::from(count) * record_len as u64;
    let length = file.seek(SeekFrom::End(0)).map_err(|_| bad)?;
    if table_end > length {
        return Err(bad);
    }
    file.seek(SeekFrom::Start(8)).map_err(|_| bad)?;
    let mut ranges = Vec::with_capacity(count as usize);
    let mut selected = None;
    for _ in 0..count {
        let mut record = [0_u8; 32];
        file.read_exact(&mut record[..record_len]).map_err(|_| bad)?;
        let be32 = |i| u32::from_be_bytes(record[i..i + 4].try_into().expect("fixed fat fields"));
        let be64 = |i| u64::from_be_bytes(record[i..i + 8].try_into().expect("fixed fat fields"));
        let (start, size, exponent) = if wide {
            if be32(28) != 0 {
                return Err(bad);
            }
            (be64(8), be64(16), be32(24))
        } else {
            (u64::from(be32(8)), u64::from(be32(12)), be32(16))
        };
        let end = start.checked_add(size).ok_or(bad)?;
        let alignment = 1_u64.checked_shl(exponent).ok_or(bad)?;
        if size == 0 || start < table_end || end > length || start & (alignment - 1) != 0 {
            return Err(bad);
        }
        ranges.push((start, end));
        if be32(0) == mach_cpu(cpu) {
            if selected.is_some() || size < 64 {
                return Err(bad);
            }
            selected = Some((start, be32(4)));
        }
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(bad);
    }
    let (offset, subtype) = selected.ok_or("universal Mach-O has no matching JDK slice")?;
    file.seek(SeekFrom::Start(offset)).map_err(|_| bad)?;
    let mut header = [0; 64];
    file.read_exact(&mut header).map_err(|_| bad)?;
    if !thin_mach_image(&header, cpu, Some(subtype), kind) {
        return Err(bad);
    }
    Ok(())
}

fn check_elf_launcher(file: &mut (impl Read + Seek), header: &[u8; 64]) -> Result<(), &'static str> {
    let bad = "Linux JDK launcher needs a bounded ELF interpreter program header";
    let ph_offset = u64::from_le_bytes(header[32..40].try_into().expect("fixed ELF offset"));
    let ph_size = u16::from_le_bytes(header[54..56].try_into().expect("fixed ELF record length"));
    let ph_count = u16::from_le_bytes(header[56..58].try_into().expect("fixed ELF record count"));
    if !(64..=16_384).contains(&ph_offset) || ph_size != 56 || !(1..=128).contains(&ph_count) {
        return Err(bad);
    }
    let file_size = file.seek(SeekFrom::End(0)).map_err(|_| bad)?;
    if ph_offset + u64::from(ph_size) * u64::from(ph_count) > file_size {
        return Err(bad);
    }
    file.seek(SeekFrom::Start(ph_offset)).map_err(|_| bad)?;
    let mut interpreter = false;
    for _ in 0..ph_count {
        let mut ph = [0; 56];
        file.read_exact(&mut ph).map_err(|_| bad)?;
        if u32::from_le_bytes(ph[..4].try_into().expect("fixed ELF type")) != 3 {
            continue;
        }
        let start = u64::from_le_bytes(ph[8..16].try_into().expect("fixed ELF interpreter offset"));
        let size = u64::from_le_bytes(ph[32..40].try_into().expect("fixed ELF interpreter size"));
        if interpreter
            || start < 64
            || !(2..=4096).contains(&size)
            || start.checked_add(size).is_none_or(|end| end > file_size)
        {
            return Err(bad);
        }
        interpreter = true;
    }
    if !interpreter {
        return Err(bad);
    }
    Ok(())
}

fn jvm_header(file: impl Read + Seek, host: Os, cpu: Arch) -> Result<(), &'static str> {
    native_header(file, host, cpu, NativeKind::Library)
}

fn native_header(
    mut file: impl Read + Seek,
    host: Os,
    cpu: Arch,
    kind: NativeKind,
) -> Result<(), &'static str> {
    fn le16(h: &[u8], i: usize) -> u16 {
        u16::from_le_bytes([h[i], h[i + 1]])
    }
    fn le32(h: &[u8], i: usize) -> u32 {
        u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]])
    }
    let mut h = [0; 64];
    file.read_exact(&mut h)
        .map_err(|_| "truncated native JDK image header")?;
    let valid = match host {
        Os::Linux => {
            let image_type = le16(&h, 16);
            let valid = h.starts_with(b"\x7fELF\x02\x01")
                && (image_type == 3 || (kind == NativeKind::Launcher && image_type == 2))
                && le16(&h, 18)
                    == match cpu {
                        Arch::X64 => 62,
                        Arch::Arm64 => 183,
                    };
            if valid && kind == NativeKind::Launcher {
                check_elf_launcher(&mut file, &h)?;
            }
            valid
        }
        Os::Mac => {
            if h.starts_with(&FAT_MAGIC) || h.starts_with(&FAT_MAGIC_64) {
                return fat_mach_image(&mut file, &h, cpu, kind);
            }
            thin_mach_image(&h, cpu, None, kind)
        }
        Os::Windows => {
            let off = le32(&h, 60);
            if !h.starts_with(b"MZ") || !(64..=16_384).contains(&off) {
                return Err("invalid PE JDK image header");
            }
            file.seek(SeekFrom::Start(u64::from(off)))
                .map_err(|_| "invalid PE JDK image offset")?;
            let mut pe = [0; 26];
            file.read_exact(&mut pe)
                .map_err(|_| "truncated PE JDK image header")?;
            let flags = le16(&pe, 22);
            let image_kind = match kind {
                NativeKind::Library => flags & 0x2000 != 0,
                NativeKind::Launcher => flags & 0x2002 == 0x0002,
            };
            pe.starts_with(b"PE\0\0")
                && le16(&pe, 20) >= 2
                && image_kind
                && le16(&pe, 24) == 0x20b
                && le16(&pe, 4)
                    == match cpu {
                        Arch::X64 => 0x8664,
                        Arch::Arm64 => 0xaa64,
                    }
        }
    };
    if !valid {
        return Err("expected a matching native ELF, PE or Mach-O JDK image");
    }
    Ok(())
}

/// Inspect only the native-endian v1 JIMAGE header and declared index size.
fn modules_header(mut image: impl Read + Seek) -> Result<(), &'static str> {
    const HEADER_BYTES: usize = 7 * 4;
    let mut header = [0; HEADER_BYTES];
    image
        .read_exact(&mut header)
        .map_err(|_| "truncated JDK modules header")?;
    // The currently supported JDK architectures are both little-endian.
    let [magic, version, flags, resources, table, locations, strings] = std::array::from_fn(|i| {
        u32::from_le_bytes(
            header[i * 4..(i + 1) * 4]
                .try_into()
                .expect("fixed JIMAGE header"),
        )
    });
    if magic != 0xcafe_dada || version != 0x0001_0000 || flags != 0 {
        return Err("expected native JIMAGE 1.0 modules header");
    }
    // Redirect and offset tables each contain one 32-bit value per slot.
    // OpenJDK represents the total index size as a signed Java int.
    let index = HEADER_BYTES as u64 + 8 * u64::from(table) + u64::from(locations) + u64::from(strings);
    let len = image
        .seek(SeekFrom::End(0))
        .map_err(|_| "cannot determine JDK modules size")?;
    if resources == 0
        || resources > table
        || locations == 0
        || strings == 0
        || index > i32::MAX as u64
        || index >= len
    {
        return Err("JDK modules index is invalid or truncated");
    }
    Ok(())
}

pub fn inspect(home: &Path) -> Result<String, &'static str> {
    let host = os(std::env::consts::OS).ok_or("unsupported JDK layout platform")?;
    let cpu = arch(std::env::consts::ARCH).ok_or("unsupported JDK layout architecture")?;
    let bin = home.join("bin");
    let lib = home.join("lib");
    let server = if host == Os::Windows {
        bin.join("server")
    } else {
        lib.join("server")
    };
    if ![home, &bin, &lib, &server].into_iter().all(directory) {
        return Err("expected ordinary JDK layout directories, not symlinks");
    }
    let mut text = String::new();
    open(&home.join("release"))?
        .take(MAX_RELEASE + 1)
        .read_to_string(&mut text)
        .map_err(|_| "cannot read UTF-8 JDK release metadata")?;
    if text.len() as u64 > MAX_RELEASE {
        return Err("JDK release metadata exceeds limit");
    }
    let version = release(&text, host, cpu)?;
    let (java, javac, jvm) = match host {
        Os::Linux => ("java", "javac", "libjvm.so"),
        Os::Mac => ("java", "javac", "libjvm.dylib"),
        Os::Windows => ("java.exe", "javac.exe", "jvm.dll"),
    };
    launcher(&bin.join(java), host, cpu)?;
    launcher(&bin.join(javac), host, cpu)?;
    if host == Os::Linux {
        // Standard OpenJDK Linux launchers depend on the bundled libjli.so.
        // Validate the local library without resolving or loading dependencies.
        let jli = open(&lib.join("libjli.so"))
            .map_err(|_| "missing or unreadable Linux JDK launcher library libjli.so")?;
        jvm_header(jli, host, cpu).map_err(|_| "invalid Linux JDK launcher library libjli.so")?;
    }
    modules_header(open(&lib.join("modules"))?)?;
    jvm_header(open(&server.join(jvm))?, host, cpu)?;
    Ok(format!(
        "JDK {version} static layout OK ({}/{}). No JVM was launched or loaded.\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const RELEASE: &str = "JAVA_VERSION=\"25.0.5.1\"\nOS_NAME=\"Linux\"\nOS_ARCH=\"amd64\"\nMODULES=\"java.base jdk.compiler\"\n";

    #[test]
    fn release_allows_only_unique_current_host_jdk_metadata() {
        assert_eq!(release(RELEASE, Os::Linux, Arch::X64), Ok("25.0.5.1"));
        assert!(release(RELEASE, Os::Mac, Arch::X64).is_err());
        assert!(release(RELEASE, Os::Linux, Arch::Arm64).is_err());
        for malformed in [
            RELEASE.replace("25.0.5.1", "25-ea"),
            RELEASE.replace("25.0.5.1", "21.0.5"),
            RELEASE.replace("jdk.compiler", "jdk.compiler.fake"),
            format!("{RELEASE}JAVA_VERSION=\"25\"\n"),
            format!("{RELEASE} JAVA_VERSION=\"25\"\n"),
        ] {
            assert!(release(&malformed, Os::Linux, Arch::X64).is_err());
        }
    }

    fn universal_fixture(wide: bool) -> Vec<u8> {
        let record_len = if wide { 32 } else { 20 };
        let mut bytes = vec![0; 0x280];
        bytes[..4].copy_from_slice(if wide { &FAT_MAGIC_64 } else { &FAT_MAGIC });
        bytes[4..8].copy_from_slice(&2_u32.to_be_bytes());
        for (index, (cpu, subtype)) in [(Arch::X64, 3_u32), (Arch::Arm64, 0)].into_iter().enumerate() {
            let at = 8 + index * record_len;
            let offset = (index + 1) * 0x100;
            bytes[at..at + 4].copy_from_slice(&mach_cpu(cpu).to_be_bytes());
            bytes[at + 4..at + 8].copy_from_slice(&subtype.to_be_bytes());
            if wide {
                bytes[at + 8..at + 16].copy_from_slice(&(offset as u64).to_be_bytes());
                bytes[at + 16..at + 24].copy_from_slice(&128_u64.to_be_bytes());
                bytes[at + 24..at + 28].copy_from_slice(&8_u32.to_be_bytes());
            } else {
                bytes[at + 8..at + 12].copy_from_slice(&(offset as u32).to_be_bytes());
                bytes[at + 12..at + 16].copy_from_slice(&128_u32.to_be_bytes());
                bytes[at + 16..at + 20].copy_from_slice(&8_u32.to_be_bytes());
            }
            bytes[offset..offset + 4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
            bytes[offset + 4..offset + 8].copy_from_slice(&mach_cpu(cpu).to_le_bytes());
            bytes[offset + 8..offset + 12].copy_from_slice(&subtype.to_le_bytes());
            bytes[offset + 12..offset + 16].copy_from_slice(&6_u32.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn universal_mach_o_requires_a_unique_bounded_matching_dylib_slice() {
        for wide in [false, true] {
            let sample = universal_fixture(wide);
            let check = |bytes: &[u8], cpu| jvm_header(Cursor::new(bytes), Os::Mac, cpu);
            assert!(check(&sample, Arch::X64).is_ok());
            assert!(check(&sample, Arch::Arm64).is_ok());
            assert!(jvm_header(Cursor::new(&sample), Os::Linux, Arch::Arm64).is_err());
            assert!(check(&sample[..0x230], Arch::Arm64).is_err());

            let len = if wide { 32 } else { 20 };
            let second = 8 + len;
            let mut duplicate = sample.clone();
            duplicate[second..second + 4].copy_from_slice(&mach_cpu(Arch::X64).to_be_bytes());
            assert!(check(&duplicate, Arch::X64).is_err());
            assert!(check(&duplicate, Arch::Arm64).is_err());

            let mut overlap = sample.clone();
            let offset_bytes = if wide { 8 } else { 4 };
            let start = 0x100_u64.to_be_bytes();
            overlap[second + 8..second + 8 + offset_bytes].copy_from_slice(&start[8 - offset_bytes..]);
            assert!(check(&overlap, Arch::X64).is_err());

            let mut overflow = sample.clone();
            overflow[second + 8..second + 8 + offset_bytes].fill(0xff);
            assert!(check(&overflow, Arch::X64).is_err());

            let mut wrong_type = sample.clone();
            wrong_type[0x20c..0x210].copy_from_slice(&2_u32.to_le_bytes());
            assert!(check(&wrong_type, Arch::Arm64).is_err());
            assert!(check(&wrong_type, Arch::X64).is_ok());

            let mut wrong_inner = sample.clone();
            wrong_inner[0x204..0x208].copy_from_slice(&mach_cpu(Arch::X64).to_le_bytes());
            assert!(check(&wrong_inner, Arch::Arm64).is_err());
            let mut wrong_subtype = sample.clone();
            wrong_subtype[0x208..0x20c].copy_from_slice(&3_u32.to_le_bytes());
            assert!(check(&wrong_subtype, Arch::Arm64).is_err());

            let mut bad_alignment = sample.clone();
            let exponent = second + if wide { 24 } else { 16 };
            bad_alignment[exponent..exponent + 4].copy_from_slice(&63_u32.to_be_bytes());
            assert!(check(&bad_alignment, Arch::Arm64).is_err());

            let mut count = sample;
            count[4..8].copy_from_slice(&(MAX_FAT_SLICES + 1).to_be_bytes());
            assert!(check(&count, Arch::X64).is_err());
        }
    }

    #[test]
    fn modules_image_header_requires_native_version_and_bounded_index() {
        let header = [0xcafe_dada_u32, 0x0001_0000, 0, 1, 2, 4, 4];
        let image = |header: [u32; 7], length| {
            let mut out = vec![0; length];
            for (at, field) in header.into_iter().enumerate() {
                out[at * 4..at * 4 + 4].copy_from_slice(&field.to_le_bytes());
            }
            out
        };
        let valid = image(header, 53);
        assert!(modules_header(Cursor::new(&valid)).is_ok());
        assert!(modules_header(Cursor::new(&valid[..52])).is_err());
        assert!(modules_header(Cursor::new(&valid[..27])).is_err());
        for (index, replacement) in [
            (0, 0xdada_feca),
            (1, 0x0001_0001),
            (2, 1),
            (3, 0),
            (3, 3),
            (4, u32::MAX),
            (5, 0),
            (5, u32::MAX),
            (6, 0),
        ] {
            let mut wrong = header;
            wrong[index] = replacement;
            assert!(
                modules_header(Cursor::new(image(wrong, 53))).is_err(),
                "field {index}"
            );
        }
    }

    #[test]
    fn jdk_launchers_require_matched_native_executable_headers() {
        let check =
            |bytes: &[u8], host, cpu| native_header(Cursor::new(bytes), host, cpu, NativeKind::Launcher);

        let mut elf = [0; 128];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[16..18].copy_from_slice(&3_u16.to_le_bytes()); // PIE
        elf[18..20].copy_from_slice(&62_u16.to_le_bytes());
        elf[32..40].copy_from_slice(&64_u64.to_le_bytes());
        elf[54..56].copy_from_slice(&56_u16.to_le_bytes());
        elf[56..58].copy_from_slice(&1_u16.to_le_bytes());
        elf[64..68].copy_from_slice(&3_u32.to_le_bytes()); // PT_INTERP
        elf[72..80].copy_from_slice(&120_u64.to_le_bytes());
        elf[96..104].copy_from_slice(&8_u64.to_le_bytes());
        assert!(check(&elf, Os::Linux, Arch::X64).is_ok());
        assert!(check(&elf, Os::Linux, Arch::Arm64).is_err());
        assert!(check(&elf[..127], Os::Linux, Arch::X64).is_err());
        elf[64] = 1;
        assert!(check(&elf, Os::Linux, Arch::X64).is_err());

        let mut pe = [0; 90];
        pe[..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&64_u32.to_le_bytes());
        pe[64..68].copy_from_slice(b"PE\0\0");
        pe[68..70].copy_from_slice(&0xaa64_u16.to_le_bytes());
        pe[84..86].copy_from_slice(&2_u16.to_le_bytes());
        pe[86..88].copy_from_slice(&2_u16.to_le_bytes());
        pe[88..90].copy_from_slice(&0x20b_u16.to_le_bytes());
        assert!(check(&pe, Os::Windows, Arch::Arm64).is_ok());
        assert!(check(&pe, Os::Windows, Arch::X64).is_err());
        pe[86..88].copy_from_slice(&0x2002_u16.to_le_bytes());
        assert!(check(&pe, Os::Windows, Arch::Arm64).is_err());

        let mut macho = universal_fixture(true);
        assert!(check(&macho, Os::Mac, Arch::Arm64).is_err());
        macho[0x20c..0x210].copy_from_slice(&2_u32.to_le_bytes());
        assert!(check(&macho, Os::Mac, Arch::Arm64).is_ok());
        assert!(check(&macho, Os::Mac, Arch::X64).is_err());
        assert!(check(&macho[0x200..], Os::Mac, Arch::Arm64).is_ok());
        assert!(jvm_header(Cursor::new(&macho), Os::Mac, Arch::Arm64).is_err());
    }

    #[test]
    fn native_headers_must_match_format_library_type_and_architecture() {
        let mut elf = [0; 64];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[16..18].copy_from_slice(&3_u16.to_le_bytes());
        elf[18..20].copy_from_slice(&183_u16.to_le_bytes());
        assert!(jvm_header(Cursor::new(elf), Os::Linux, Arch::Arm64).is_ok());
        assert!(jvm_header(Cursor::new(elf), Os::Linux, Arch::X64).is_err());
        elf[16] = 2;
        assert!(jvm_header(Cursor::new(elf), Os::Linux, Arch::Arm64).is_err());

        let mut macho = [0; 64];
        macho[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
        macho[4..8].copy_from_slice(&0x0100_0007_u32.to_le_bytes());
        macho[12..16].copy_from_slice(&6_u32.to_le_bytes());
        assert!(jvm_header(Cursor::new(macho), Os::Mac, Arch::X64).is_ok());
        assert!(jvm_header(Cursor::new(macho), Os::Mac, Arch::Arm64).is_err());
        assert!(jvm_header(Cursor::new(&macho[..63]), Os::Mac, Arch::X64).is_err());

        let mut pe = [0; 90];
        pe[..2].copy_from_slice(b"MZ");
        pe[60..64].copy_from_slice(&64_u32.to_le_bytes());
        pe[64..68].copy_from_slice(b"PE\0\0");
        pe[68..70].copy_from_slice(&0x8664_u16.to_le_bytes());
        pe[84..86].copy_from_slice(&2_u16.to_le_bytes());
        pe[86..88].copy_from_slice(&0x2000_u16.to_le_bytes());
        pe[88..90].copy_from_slice(&0x20b_u16.to_le_bytes());
        assert!(jvm_header(Cursor::new(pe), Os::Windows, Arch::X64).is_ok());
        assert!(jvm_header(Cursor::new(pe), Os::Windows, Arch::Arm64).is_err());
        pe[87] = 0;
        assert!(jvm_header(Cursor::new(pe), Os::Windows, Arch::X64).is_err());
        pe[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(jvm_header(Cursor::new(pe), Os::Windows, Arch::X64).is_err());
    }
}
