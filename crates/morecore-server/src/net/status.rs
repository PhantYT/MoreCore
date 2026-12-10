//! Server list: status JSON (modern ping) and the pre-1.7 legacy ping (`0xFE`).

use std::path::Path;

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
    out.push_str(&st.motd.to_json(text_version));
    if let Some(icon) = st.favicon.as_ref().map(|f| &f.data_url) {
        out.push_str(",\"favicon\":");
        out.push_str(&json_string(icon));
    }
    out.push_str(",\"enforcesSecureChat\":false}");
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

/// Kick packet (`0xFF`, UTF-16BE string) answering a legacy ping.
pub fn legacy_response(kind: LegacyPing, st: &StatusStatic, info: &StatusInfo) -> Vec<u8> {
    let motd = morecore_text::legacy::to_legacy(&st.motd, false);
    let text = match kind {
        LegacyPing::Beta => {
            let motd = morecore_text::legacy::strip(&motd).replace('§', "");
            format!("{motd}§{}§{}", info.online, st.max_players)
        }
        LegacyPing::V1_4 => format!(
            "§1\0127\0{}\0{motd}\0{}\0{}",
            ProtocolVersion::LATEST.name(),
            info.online,
            st.max_players
        ),
    };
    let units: Vec<u16> = text.encode_utf16().collect();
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

/// Loads `server-icon.png` (64×64 PNG); a wrong size or format is ignored with a warning.
pub fn load_favicon(dir: &Path) -> Option<Favicon> {
    let path = dir.join("server-icon.png");
    let bytes = std::fs::read(&path).ok()?;
    let is_png = bytes.len() > 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n");
    let size = is_png.then(|| {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        (w, h)
    });
    if size != Some((64, 64)) {
        tracing::warn!("{} must be a 64x64 PNG image; ignoring it", path.display());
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
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
