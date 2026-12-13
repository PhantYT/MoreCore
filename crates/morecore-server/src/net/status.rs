//! Server list: status JSON (modern ping) and the pre-1.7 legacy ping (`0xFE`).

use std::{fs::File, io::Read, path::Path};

use morecore_protocol::packets::status::MAX_STATUS_JSON_UNITS;
use morecore_text::Text;
use morecore_types::ProtocolVersion;

use crate::profile::uuid_string;

/// Version name shown by clients of other versions (VER-3).
pub fn version_name() -> String {
    let names: Vec<_> = ProtocolVersion::ALL.iter().map(|v| v.name()).collect();
    format!("MoreCore {}", names.join("/"))
}

/// What the status response shows; published by the game thread.
#[derive(Clone, Debug, Default)]
pub struct StatusInfo {
    pub online: u32,
    /// Up to 12 players: (name, uuid).
    pub sample: Vec<(String, u128)>,
}

impl StatusInfo {
    pub(crate) fn from_players<'a>(
        online: u32,
        players: impl Iterator<Item = (&'a str, u128, bool)>,
    ) -> Self {
        let sample = players
            .filter(|&(_, _, allow_listing)| allow_listing)
            .take(12)
            .map(|(name, uuid, _)| (name.to_owned(), uuid))
            .collect();
        Self { online, sample }
    }
}

/// Static parts of the status response.
#[derive(Clone, Debug)]
pub struct StatusStatic {
    pub motd: Text,
    pub max_players: u32,
    pub hide_online_players: bool,
    pub favicon: Option<Favicon>,
}

fn json_string(s: &str) -> String {
    serde_json::Value::String(s.to_owned()).to_string()
}

const STATUS_SUFFIX: &str = ",\"enforcesSecureChat\":false}";

fn status_fits(json_without_suffix: &str) -> bool {
    let budget = MAX_STATUS_JSON_UNITS - STATUS_SUFFIX.len();
    json_without_suffix.len() <= budget || json_without_suffix.encode_utf16().count() <= budget
}

/// Status response JSON for a client announcing `protocol`.
pub fn status_json(protocol: i32, st: &StatusStatic, info: &StatusInfo) -> String {
    let version = ProtocolVersion::from_protocol(protocol);
    let shown_protocol = version.map_or(ProtocolVersion::LATEST.protocol(), |v| v.protocol());
    // Unknown clients get the oldest JSON text format, which every version understands.
    let text_version = version.unwrap_or(ProtocolVersion::V1_16_5);
    let mut out = String::with_capacity(256);
    out.push_str("{\"version\":{\"name\":");
    out.push_str(&json_string(&version_name()));
    out.push_str(",\"protocol\":");
    out.push_str(&shown_protocol.to_string());
    out.push_str("},\"players\":{\"max\":");
    out.push_str(&st.max_players.to_string());
    out.push_str(",\"online\":");
    out.push_str(&info.online.to_string());
    if !st.hide_online_players && !info.sample.is_empty() {
        out.push_str(",\"sample\":[");
        for (i, (name, uuid)) in info.sample.iter().take(12).enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            out.push_str(&json_string(name));
            out.push_str(",\"id\":\"");
            out.push_str(&uuid_string(*uuid));
            out.push_str("\"}");
        }
        out.push(']');
    }
    out.push_str("},\"description\":");
    let description = out.len();
    out.push_str(&st.motd.to_json(text_version));
    if !status_fits(&out) {
        // Keep the text readable even if an administrator supplied an oversized
        // formatted MOTD. Cut on character boundaries before encoding JSON.
        out.truncate(description);
        let mut shortened: String = st.motd.to_plain().chars().take(1024).collect();
        shortened.push('…');
        out.push_str(&Text::literal(shortened).to_json(text_version));
    }
    if let Some(icon) = st.favicon.as_ref().map(|f| &f.data_url) {
        let without_icon = out.len();
        out.push_str(",\"favicon\":");
        out.push_str(&json_string(icon));
        if !status_fits(&out) {
            out.truncate(without_icon);
        }
    }
    out.push_str(STATUS_SUFFIX);
    out
}

/// Legacy ping kinds by what the client sent after `0xFE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyPing {
    /// Beta 1.8 – 1.3: just `0xFE`.
    Beta,
    /// 1.4 – 1.6: `0xFE 0x01` (1.6 adds a plugin message).
    V1_4,
}

/// Recognizes a legacy ping from the first bytes of a connection. A modern handshake can also start
/// with `0xFE 0x01` (a 254-byte frame), but then the next byte is the packet id `0x00`, not the
/// `0xFA` plugin message a 1.6 client sends.
pub fn detect_legacy(first: &[u8]) -> Option<LegacyPing> {
    match first {
        [0xFE] => Some(LegacyPing::Beta),
        [0xFE, 0x01] | [0xFE, 0x01, 0xFA, ..] => Some(LegacyPing::V1_4),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LegacyRoute {
    Modern,
    Ignore,
    Reply(LegacyPing),
}

/// Apply the same status setting without consuming non-legacy handshakes.
pub(super) fn legacy_route(first: &[u8], enable_status: bool) -> LegacyRoute {
    match detect_legacy(first) {
        None => LegacyRoute::Modern,
        Some(_) if !enable_status => LegacyRoute::Ignore,
        Some(kind) => LegacyRoute::Reply(kind),
    }
}

fn truncate_utf16(text: &str, mut room: usize) -> &str {
    for (at, ch) in text.char_indices() {
        let units = ch.len_utf16();
        if units > room {
            return &text[..at];
        }
        room -= units;
    }
    text
}

/// Kick packet (`0xFF`, UTF-16BE string) answering a legacy ping.
pub fn legacy_response(kind: LegacyPing, st: &StatusStatic, info: &StatusInfo) -> Vec<u8> {
    let motd = morecore_text::legacy::to_legacy(&st.motd, false);
    let (prefix, motd, suffix) = match kind {
        LegacyPing::Beta => (
            String::new(),
            morecore_text::legacy::strip(&motd).replace('§', ""),
            format!("§{}§{}", info.online, st.max_players),
        ),
        LegacyPing::V1_4 => (
            format!("§1\u{0}127\0{}\0", ProtocolVersion::LATEST.name()),
            motd.replace('\0', " "),
            format!("\0{}\0{}", info.online, st.max_players),
        ),
    };
    // Reserve room for the fields following the MOTD. Do not truncate a
    // supplementary Unicode character or leave a standalone format prefix.
    let budget = usize::from(u16::MAX) - prefix.encode_utf16().count() - suffix.encode_utf16().count();
    let motd = truncate_utf16(&motd, budget).trim_end_matches('§');
    let units: Vec<u16> = prefix
        .encode_utf16()
        .chain(motd.encode_utf16())
        .chain(suffix.encode_utf16())
        .collect();
    let mut out = Vec::with_capacity(3 + units.len() * 2);
    out.push(0xFF);
    out.extend_from_slice(&(units.len() as u16).to_be_bytes());
    for u in units {
        out.extend_from_slice(&u.to_be_bytes());
    }
    out
}

/// The server icon: PNG bytes (Server Data packet) and the data URL for status answers.
#[derive(Clone, Debug)]
pub struct Favicon {
    pub png: Vec<u8>,
    /// `data:image/png;base64,…`
    pub data_url: String,
}

// A standard 64x64 8-bit RGBA image contains about 16 KiB of pixel rows.
// Leave room for its envelope without allowing the base64 icon alone to exhaust
// older clients' status JSON string budget.
const MAX_FAVICON_BYTES: usize = 20 * 1024;

fn valid_png_chunk_crc(chunk: &[u8]) -> bool {
    let Some((body, expected)) = chunk.get(4..).and_then(|bytes| bytes.split_last_chunk::<4>()) else {
        return false;
    };
    libdeflater::crc32(body) == u32::from_be_bytes(*expected)
}

fn valid_png_scanlines(parameters: &[u8], compressed: &[u8]) -> bool {
    let [depth, colour, 0, 0, interlace] = parameters else {
        return false;
    };
    let channels = match (*colour, *depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return false,
    };
    // Adam7 uses seven independently filtered passes; non-interlaced has one.
    let passes: &[(usize, usize, usize, usize)] = match interlace {
        0 => &[(0, 0, 1, 1)],
        1 => &[
            (0, 0, 8, 8),
            (4, 0, 8, 8),
            (0, 4, 4, 8),
            (2, 0, 4, 4),
            (0, 2, 2, 4),
            (1, 0, 2, 2),
            (0, 1, 1, 2),
        ],
        _ => return false,
    };
    let mut layout = passes.iter().map(|&(x, y, dx, dy)| {
        let row = ((64 - x).div_ceil(dx) * channels * usize::from(*depth)).div_ceil(8) + 1;
        (row, (64 - y).div_ceil(dy))
    });
    let expected = layout.clone().map(|(row, rows)| row * rows).sum();
    let mut raw = vec![0; expected];
    if libdeflater::Decompressor::new().zlib_decompress(compressed, &mut raw) != Ok(expected) {
        return false;
    }
    let mut bytes = raw.as_slice();
    layout.all(|(row, rows)| {
        let (pass, next) = bytes.split_at(row * rows);
        bytes = next;
        pass.chunks_exact(row).all(|line| line[0] <= 4)
    })
}

fn has_favicon_envelope(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x40\x00\x00\x00\x40") {
        return false;
    }
    let Some(mut chunks) = bytes.get(33..) else {
        return false;
    };
    if !valid_png_chunk_crc(&bytes[8..33]) {
        return false;
    }
    let mut image_data = Vec::new();
    while let Some(header) = chunks.get(..8) {
        let length = u32::from_be_bytes(header[..4].try_into().expect("checked chunk header"));
        let kind = &header[4..];
        // 8 header bytes, the bounded chunk payload, then the 4-byte CRC.
        let Some((chunk, next)) = (length as usize)
            .checked_add(12)
            .and_then(|end| chunks.split_at_checked(end))
        else {
            return false;
        };
        if !valid_png_chunk_crc(chunk) {
            return false;
        }
        match kind {
            b"IHDR" => return false,
            b"IDAT" => image_data.extend_from_slice(&chunk[8..chunk.len() - 4]),
            b"IEND" => {
                return length == 0 && next.is_empty() && valid_png_scanlines(&bytes[24..29], &image_data);
            }
            _ => {}
        }
        chunks = next;
    }
    false
}

/// Loads a small `server-icon.png` with a 64×64 PNG envelope.
/// This checks framing, CRCs and bounded scanline encoding, not rendered pixels.
pub fn load_favicon(dir: &Path) -> Option<Favicon> {
    let path = dir.join("server-icon.png");
    let metadata = path.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_FAVICON_BYTES as u64 {
        tracing::warn!(
            "{} must be a regular PNG file under 20 KiB; ignoring it",
            path.display()
        );
        return None;
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .ok()?
        .take(MAX_FAVICON_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_FAVICON_BYTES || !has_favicon_envelope(&bytes) {
        tracing::warn!(
            "{} must be a 64x64 PNG image under 20 KiB; ignoring it",
            path.display()
        );
        return None;
    }
    let data_url = format!("data:image/png;base64,{}", base64(&bytes));
    Some(Favicon { png: bytes, data_url })
}

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> StatusStatic {
        StatusStatic {
            motd: morecore_text::legacy::parse("§aHello"),
            max_players: 20,
            hide_online_players: false,
            favicon: None,
        }
    }

    #[test]
    fn status_answers_with_client_protocol() {
        let info = StatusInfo {
            online: 1,
            sample: vec![("Steve".into(), 1)],
        };
        for v in ProtocolVersion::ALL {
            let json: serde_json::Value =
                serde_json::from_str(&status_json(v.protocol(), &st(), &info)).unwrap();
            assert_eq!(json["version"]["protocol"], v.protocol());
            assert_eq!(
                json["players"]["sample"][0]["id"],
                "00000000-0000-0000-0000-000000000001"
            );
        }
        let json: serde_json::Value = serde_json::from_str(&status_json(47, &st(), &info)).unwrap();
        assert_eq!(json["version"]["protocol"], 774);
        assert_eq!(json["version"]["name"], "MoreCore 1.16.5/1.21.4/1.21.11");
        let mut hidden = st();
        hidden.hide_online_players = true;
        let json: serde_json::Value = serde_json::from_str(&status_json(754, &hidden, &info)).unwrap();
        assert!(json["players"].get("sample").is_none());
    }

    #[test]
    fn status_sample_respects_opt_out_without_changing_online_count() {
        let profiles: Vec<_> = (0..15).map(|id| (format!("Player{id}"), id, id != 3)).collect();
        let info = StatusInfo::from_players(
            profiles.len() as u32,
            profiles
                .iter()
                .map(|(name, id, listed)| (name.as_str(), *id, *listed)),
        );
        assert_eq!(info.online, 15);
        assert_eq!(info.sample.len(), 12);
        assert!(!info.sample.iter().any(|(name, _)| name == "Player3"));
        assert_eq!(info.sample.last().unwrap().0, "Player12");
        let json = status_json(774, &st(), &info);
        assert!(!json.contains("Player3"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["players"]["online"],
            15
        );
    }

    #[test]
    fn status_keeps_description_and_drops_an_icon_that_exceeds_the_wire_budget() {
        let mut server = st();
        let info = StatusInfo {
            online: 1,
            sample: vec![("Steve".into(), 1)],
        };
        server.favicon = Some(Favicon {
            png: Vec::new(),
            data_url: format!("data:image/png;base64,{}", "A".repeat(26_000)),
        });
        let fits_alone = "🎄".repeat(4_000);
        server.motd = Text::literal(fits_alone.clone());
        for v in ProtocolVersion::ALL {
            let response = status_json(v.protocol(), &server, &info);
            assert!(response.encode_utf16().count() <= MAX_STATUS_JSON_UNITS);
            let json: serde_json::Value = serde_json::from_str(&response).unwrap();
            assert!(json.get("favicon").is_none());
            assert_eq!(
                Text::from_json(&json["description"].to_string())
                    .unwrap()
                    .to_plain(),
                fits_alone
            );
            assert_eq!(json["players"]["sample"][0]["name"], "Steve");

            let mut large = server.clone();
            large.motd = Text::literal("🎄".repeat(20_000));
            let response = status_json(v.protocol(), &large, &info);
            assert!(response.encode_utf16().count() <= MAX_STATUS_JSON_UNITS);
            let json: serde_json::Value = serde_json::from_str(&response).unwrap();
            assert_eq!(
                Text::from_json(&json["description"].to_string())
                    .unwrap()
                    .to_plain(),
                format!("{}…", "🎄".repeat(1_024))
            );
            assert_eq!(json["players"]["online"], 1);
        }
    }

    #[test]
    fn disabled_status_ignores_legacy_requests_without_discarding_modern_handshakes() {
        for (request, protocol) in [
            (&[0xFE][..], LegacyPing::Beta),
            (&[0xFE, 0x01][..], LegacyPing::V1_4),
            (&[0xFE, 0x01, 0xFA][..], LegacyPing::V1_4),
        ] {
            assert_eq!(legacy_route(request, false), LegacyRoute::Ignore);
            assert_eq!(legacy_route(request, true), LegacyRoute::Reply(protocol));
        }
        // A 254-byte modern handshake frame shares the FE 01 length prefix.
        assert_eq!(legacy_route(&[0xFE, 0x01, 0x00], false), LegacyRoute::Modern);
        assert_eq!(legacy_route(&[0x12, 0x00], false), LegacyRoute::Modern);
    }

    #[test]
    fn legacy_ping() {
        assert_eq!(detect_legacy(&[0xFE]), Some(LegacyPing::Beta));
        assert_eq!(detect_legacy(&[0xFE, 0x01, 0xFA, 0, 11]), Some(LegacyPing::V1_4));
        assert_eq!(detect_legacy(&[0xFE, 0x01, 0x00, 0xF2]), None);
        assert_eq!(detect_legacy(&[0x10, 0x00]), None);
        let info = StatusInfo {
            online: 3,
            sample: vec![],
        };
        let r = legacy_response(LegacyPing::V1_4, &st(), &info);
        assert_eq!(r[0], 0xFF);
        let units: Vec<u16> = r[3..]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        let text = String::from_utf16(&units).unwrap();
        assert_eq!(text, "§1\u{0}127\u{0}1.21.11\u{0}§aHello\u{0}3\u{0}20");
        assert_eq!(usize::from(u16::from_be_bytes([r[1], r[2]])), units.len());
    }

    #[test]
    fn legacy_status_truncates_motd_without_splitting_unicode_or_losing_player_counts() {
        let mut server = st();
        server.motd = Text::literal("🎄".repeat(34_000));
        let info = StatusInfo {
            online: 9,
            sample: Vec::new(),
        };
        for kind in [LegacyPing::Beta, LegacyPing::V1_4] {
            let frame = legacy_response(kind, &server, &info);
            let declared = usize::from(u16::from_be_bytes([frame[1], frame[2]]));
            assert_eq!(frame[0], 0xFF);
            assert_eq!(declared * 2, frame.len() - 3);
            assert!(declared >= usize::from(u16::MAX) - 1);
            let units: Vec<_> = frame[3..]
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            let text = String::from_utf16(&units).unwrap();
            let motd = match kind {
                LegacyPing::Beta => text.strip_suffix("§9§20").unwrap(),
                LegacyPing::V1_4 => text
                    .strip_prefix("§1\u{0}127\u{0}1.21.11\u{0}")
                    .unwrap()
                    .strip_suffix("\u{0}9\u{0}20")
                    .unwrap(),
            };
            assert!(motd.chars().all(|ch| ch == '🎄'));
        }
    }

    #[test]
    fn favicon_keeps_status_available_with_missing_corrupt_or_oversized_icon() {
        let dir = std::env::temp_dir().join(format!("morecore-favicon-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("server-icon.png");
        assert!(load_favicon(&dir).is_none());
        // Valid 64×64 RGBA PNG of a solid orange tile, with all CRCs and zlib data.
        let hex = concat!(
            "89504e470d0a1a0a0000000d4948445200000040000000400806000000",
            "aa6971de000000634944415478daedd0411100000803a0c5b7f5cce1c98302a4937e1601",
            "020408102040800001020408102040800001020408102040800001020408102040800001",
            "0204081020408000010204081020408000010204081020408000010204081020e0be0584",
            "a4625921601c690000000049454e44ae426082",
        );
        let png = hex
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>();
        let mut status = st();
        std::fs::write(&path, &png).unwrap();
        status.favicon = load_favicon(&dir);
        assert_eq!(status.favicon.as_ref().unwrap().png, png);
        for version in ProtocolVersion::ALL {
            let json: serde_json::Value =
                serde_json::from_str(&status_json(version.protocol(), &status, &StatusInfo::default()))
                    .unwrap();
            assert_eq!(json["favicon"], format!("data:image/png;base64,{}", base64(&png)));
        }

        for bytes in [&png[..25], &png[..png.len() - 1]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(load_favicon(&dir).is_none());
        }
        // Preserve the full framing but corrupt IHDR CRC, IDAT payload, or IEND CRC.
        for at in [32, 41, png.len() - 1] {
            let mut corrupted = png.clone();
            corrupted[at] ^= 1;
            std::fs::write(&path, corrupted).unwrap();
            status.favicon = load_favicon(&dir);
            assert!(status.favicon.is_none(), "accepted corrupt image byte {at}");
            let json: serde_json::Value =
                serde_json::from_str(&status_json(774, &status, &StatusInfo::default())).unwrap();
            assert!(json.get("favicon").is_none());
        }
        let mut oversized = png;
        oversized.resize(MAX_FAVICON_BYTES + 1, 0);
        std::fs::write(&path, oversized).unwrap();
        status.favicon = load_favicon(&dir);
        let json: serde_json::Value =
            serde_json::from_str(&status_json(754, &status, &StatusInfo::default())).unwrap();
        assert!(json.get("favicon").is_none());
        assert_eq!(json["version"]["protocol"], 754);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn favicon_checks_noninterlaced_and_adam7_scanlines_with_bounded_inflate() {
        let compress = |raw: &[u8]| {
            let mut deflater = libdeflater::Compressor::new(libdeflater::CompressionLvl::default());
            let mut bytes = vec![0; deflater.zlib_compress_bound(raw.len())];
            let size = deflater.zlib_compress(raw, &mut bytes).unwrap();
            bytes.truncate(size);
            bytes
        };
        // One-bit grayscale: 64 rows of 8 bytes plus one filter apiece.
        let mut plain = vec![0; 576];
        assert!(valid_png_scanlines(&[1, 0, 0, 0, 0], &compress(&plain)));
        assert!(!valid_png_scanlines(&[1, 6, 0, 0, 0], &compress(&plain)));
        plain[9] = 5;
        assert!(!valid_png_scanlines(&[1, 0, 0, 0, 0], &compress(&plain)));
        // Adam7 pads each pass's rows to bytes independently (632 here).
        let mut adam7 = vec![0; 632];
        assert!(valid_png_scanlines(&[1, 0, 0, 0, 1], &compress(&adam7)));
        adam7.push(0);
        assert!(!valid_png_scanlines(&[1, 0, 0, 0, 1], &compress(&adam7)));
        assert!(!valid_png_scanlines(&[8, 6, 0, 0, 0], b"not zlib"));
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
