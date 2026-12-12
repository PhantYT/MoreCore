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

fn launcher(path: &Path) -> Result<(), &'static str> {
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
    Ok(())
}

fn jvm_header(mut file: impl Read + Seek, host: Os, cpu: Arch) -> Result<(), &'static str> {
    fn le16(h: &[u8], i: usize) -> u16 {
        u16::from_le_bytes([h[i], h[i + 1]])
    }
    fn le32(h: &[u8], i: usize) -> u32 {
        u32::from_le_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]])
    }
    let mut h = [0; 64];
    file.read_exact(&mut h)
        .map_err(|_| "truncated JVM library header")?;
    let valid = match host {
        Os::Linux => {
            h.starts_with(b"\x7fELF\x02\x01")
                && le16(&h, 16) == 3
                && le16(&h, 18)
                    == match cpu {
                        Arch::X64 => 62,
                        Arch::Arm64 => 183,
                    }
        }
        Os::Mac => {
            h.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
                && le32(&h, 12) == 6
                && le32(&h, 4)
                    == match cpu {
                        Arch::X64 => 0x0100_0007,
                        Arch::Arm64 => 0x0100_000c,
                    }
        }
        Os::Windows => {
            let off = le32(&h, 60);
            if !h.starts_with(b"MZ") || !(64..=16_384).contains(&off) {
                return Err("invalid PE JVM library header");
            }
            file.seek(SeekFrom::Start(u64::from(off)))
                .map_err(|_| "invalid PE JVM library offset")?;
            let mut pe = [0; 26];
            file.read_exact(&mut pe)
                .map_err(|_| "truncated PE JVM library header")?;
            pe.starts_with(b"PE\0\0")
                && le16(&pe, 20) >= 2
                && le16(&pe, 22) & 0x2000 != 0
                && le16(&pe, 24) == 0x20b
                && le16(&pe, 4)
                    == match cpu {
                        Arch::X64 => 0x8664,
                        Arch::Arm64 => 0xaa64,
                    }
        }
    };
    if !valid {
        return Err("expected a native matching ELF, PE or thin Mach-O JVM library");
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
    launcher(&bin.join(java))?;
    launcher(&bin.join(javac))?;
    open(&lib.join("modules"))?;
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
