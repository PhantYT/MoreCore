//! `server.properties`: Java properties format, vanilla keys and defaults.
//!
//! Unknown keys are kept and written back, so files shared with other servers stay intact.

use std::collections::HashMap;
use std::fmt::Write as _;

/// Vanilla keys in vanilla order with their defaults (1.21.11), plus MoreCore's chat choice:
/// `enforce-secure-profile` defaults to `false` because chat is relayed as system messages and the
/// flag would only make modern clients warn about unverifiable chat.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("accepts-transfers", "false"),
    ("allow-flight", "false"),
    ("difficulty", "easy"),
    ("enable-status", "true"),
    ("enforce-secure-profile", "false"),
    ("enforce-whitelist", "false"),
    ("gamemode", "survival"),
    ("generate-structures", "true"),
    ("hardcore", "false"),
    ("hide-online-players", "false"),
    ("level-name", "world"),
    ("level-seed", ""),
    ("level-type", "minecraft:normal"),
    ("log-ips", "true"),
    ("max-players", "20"),
    ("max-world-size", "29999984"),
    ("motd", "A MoreCore Server"),
    ("network-compression-threshold", "256"),
    ("online-mode", "true"),
    ("op-permission-level", "4"),
    ("pause-when-empty-seconds", "60"),
    ("player-idle-timeout", "0"),
    ("prevent-proxy-connections", "false"),
    ("pvp", "true"),
    ("rate-limit", "0"),
    ("server-ip", ""),
    ("server-port", "25565"),
    ("simulation-distance", "10"),
    ("spawn-protection", "16"),
    ("view-distance", "10"),
    ("white-list", "false"),
];

/// Parsed properties in file order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Properties {
    entries: Vec<(String, String)>,
    index: HashMap<String, usize>,
}

impl Properties {
    /// Read modern UTF-8 without changing it, with Java's legacy
    /// ISO-8859-1 byte mapping as the fallback for older properties files.
    pub(crate) fn parse_bytes(bytes: &[u8]) -> Self {
        match std::str::from_utf8(bytes) {
            // Editors may add a UTF-8 signature; it is not part of the first key.
            Ok(text) => Self::parse(text.strip_prefix('\u{feff}').unwrap_or(text)),
            Err(_) => {
                let latin1: String = bytes.iter().copied().map(char::from).collect();
                Self::parse(&latin1)
            }
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut p = Self::default();
        let mut logical = String::new();
        // Java Properties accepts CR, LF and CRLF as one physical line ending.
        // Normalize only if needed; in particular CRLF cannot create an empty
        // physical line when resolving a trailing-backslash continuation.
        let normalized;
        let text = if text.contains('\r') {
            normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            normalized.as_str()
        } else {
            text
        };
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let trimmed = line.trim_start_matches(is_properties_space);
            if logical.is_empty()
                && (trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!'))
            {
                continue;
            }
            logical.push_str(trimmed);
            // An odd number of trailing backslashes continues the line.
            let trailing = logical.chars().rev().take_while(|&c| c == '\\').count();
            if trailing % 2 == 1 {
                logical.pop();
                if lines.clone().next().is_some() {
                    continue;
                }
            }
            let (k, v) = split_entry(&logical);
            p.set(&unescape(&k), &unescape(&v));
            logical.clear();
        }
        p
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.index.get(key).map(|&i| self.entries[i].1.as_str())
    }

    pub fn set(&mut self, key: &str, value: &str) {
        match self.index.get(key) {
            Some(&i) => self.entries[i].1 = value.to_owned(),
            None => {
                self.index.insert(key.to_owned(), self.entries.len());
                self.entries.push((key.to_owned(), value.to_owned()));
            }
        }
    }

    /// Adds missing vanilla keys with their defaults; returns whether anything was added.
    pub fn fill_defaults(&mut self) -> bool {
        let mut added = false;
        for (k, v) in DEFAULTS {
            if self.get(k).is_none() {
                self.set(k, v);
                added = true;
            }
        }
        added
    }

    /// File text: a header, then the keys sorted like vanilla writes them.
    pub fn to_file_string(&self) -> String {
        let mut out = String::from("#Minecraft server properties\n#Written by MoreCore\n");
        let mut sorted: Vec<&(String, String)> = self.entries.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in sorted {
            let _ = writeln!(out, "{}={}", escape(k, true), escape(v, false));
        }
        out
    }

    pub fn string(&self, key: &str) -> String {
        self.get(key).unwrap_or_else(|| default_of(key)).to_owned()
    }

    pub fn bool(&self, key: &str) -> bool {
        match self.get(key).map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("true") => true,
            Some(v) if v.eq_ignore_ascii_case("false") => false,
            _ => default_of(key) == "true",
        }
    }

    /// Integer value; unparsable values fall back to the default (as vanilla does).
    pub fn int(&self, key: &str) -> i64 {
        self.get(key)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or_else(|| default_of(key).parse().unwrap_or(0))
    }
}

fn default_of(key: &str) -> &'static str {
    DEFAULTS.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| v)
}

// Java properties syntax treats only space, tab and form feed as whitespace.
fn is_properties_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\u{c}')
}

/// Splits `key=value`, `key:value` or `key value` at the first unescaped separator.
fn split_entry(line: &str) -> (String, String) {
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '=' | ':' => {
                return (
                    line[..i].to_owned(),
                    line[i + 1..].trim_start_matches(is_properties_space).to_owned(),
                );
            }
            c if is_properties_space(c) => {
                let rest = line[i..].trim_start_matches(is_properties_space);
                let rest = rest
                    .strip_prefix(['=', ':'])
                    .map_or(rest, |value| value.trim_start_matches(is_properties_space));
                return (line[..i].to_owned(), rest.to_owned());
            }
            _ => {}
        }
    }
    (line.to_owned(), String::new())
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('f') => out.push('\u{c}'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                let value = u32::from_str_radix(&hex, 16).ok();
                if let Some(high @ 0xD800..=0xDBFF) = value {
                    // Java properties encode supplementary characters as two
                    // adjacent UTF-16 escapes. Do not swallow unrelated input.
                    let mut tail = chars.clone();
                    if tail.next() == Some('\\') && tail.next() == Some('u') {
                        let escaped: String = tail.by_ref().take(4).collect();
                        if escaped.len() == 4
                            && let Ok(low @ 0xDC00..=0xDFFF) = u32::from_str_radix(&escaped, 16)
                        {
                            let scalar = 0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00);
                            out.push(char::from_u32(scalar).expect("paired UTF-16 surrogates"));
                            chars = tail;
                            continue;
                        }
                    }
                }
                match value.and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => out.push_str(&hex),
                }
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

fn escape(s: &str, key: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{c}' => out.push_str("\\f"),
            '=' | ':' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            ' ' if key || i == 0 => out.push_str("\\ "),
            c if (c as u32) < 0x20 || (c as u32) > 0x7E => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn properties_bytes_ignore_only_leading_utf8_signature() {
        let properties =
            Properties::parse_bytes("\u{feff}server-port=25567\nmotd=inside\u{feff}text\n".as_bytes());
        assert_eq!(properties.int("server-port"), 25567);
        assert_eq!(properties.get("motd"), Some("inside\u{feff}text"));
        assert_eq!(properties.get("\u{feff}server-port"), None);
    }

    #[test]
    fn properties_bytes_prefer_utf8_and_fall_back_to_java_latin1() {
        let expected = "Café";
        let modern = Properties::parse_bytes("motd=Café\n".as_bytes());
        let legacy = Properties::parse_bytes(b"motd=Caf\xe9\n");
        assert_eq!(modern, legacy);
        assert_eq!(legacy.get("motd"), Some(expected));
        assert_eq!(Properties::parse(&legacy.to_file_string()), modern);
    }

    #[test]
    fn java_properties_only_consumes_ascii_format_whitespace() {
        let config = Properties::parse(
            "\t\u{c}motd \t= \u{c}\u{a0}hello\\\n\t\u{2003}world\n\u{a0}custom\u{2003}key: \u{85}value\n",
        );
        assert_eq!(config.get("motd"), Some("\u{a0}hello\u{2003}world"));
        assert_eq!(config.get("\u{a0}custom\u{2003}key"), Some("\u{85}value"));
        assert_eq!(Properties::parse(&config.to_file_string()), config);
    }

    #[test]
    fn java_properties_accepts_lone_cr_with_continuations() {
        let config =
            Properties::parse("server-port=25567\rmotd=first\\\r  second\r\neula=true\nwhite-list=false\r");
        assert_eq!(config.int("server-port"), 25567);
        assert_eq!(config.get("motd"), Some("firstsecond"));
        assert_eq!(config.get("eula"), Some("true"));
        assert_eq!(config.get("white-list"), Some("false"));
    }

    #[test]
    fn supplementary_unicode_survives_properties_bootstrap_and_reopen() {
        let mut properties = Properties::parse(r"motd=\uD83C\uDF84 \uD83D\uDE00");
        assert_eq!(properties.get("motd"), Some("🎄 😀"));
        properties.set("world🌍", "строка 😀");
        assert!(properties.fill_defaults());
        let serialized = properties.to_file_string();
        assert!(serialized.contains(r"motd=\uD83C\uDF84 \uD83D\uDE00"));
        let reopened = Properties::parse(&serialized);
        assert_eq!(reopened.get("motd"), Some("🎄 😀"));
        assert_eq!(reopened.get("world🌍"), Some("строка 😀"));
        assert_eq!(unescape(r"\uD83C\u0041"), "D83CA");
    }

    #[test]
    fn parses_vanilla_files() {
        let text = "#Minecraft server properties\n#Mon Dec 08\nlevel-type=minecraft\\:normal\nmotd=Hello \\u00A7aWorld\nserver-port = 25566\nempty=\n  spaced value\n";
        let p = Properties::parse(text);
        assert_eq!(p.get("level-type"), Some("minecraft:normal"));
        assert_eq!(p.get("motd"), Some("Hello §aWorld"));
        assert_eq!(p.int("server-port"), 25566);
        assert_eq!(p.get("empty"), Some(""));
        assert_eq!(p.get("spaced"), Some("value"));
        assert_eq!(p.int("max-players"), 20);
        assert!(p.bool("online-mode"));
    }

    #[test]
    fn round_trips_through_the_file_format() {
        let mut p = Properties::default();
        p.set("motd", "Привет: мир = #1");
        p.set("custom-plugin-key", "x");
        assert!(p.fill_defaults());
        assert!(!p.fill_defaults());
        let back = Properties::parse(&p.to_file_string());
        assert_eq!(back.get("motd"), Some("Привет: мир = #1"));
        assert_eq!(back.get("custom-plugin-key"), Some("x"));
        assert_eq!(back.get("level-type"), Some("minecraft:normal"));
    }

    #[test]
    fn continuation_lines() {
        let p = Properties::parse("motd=a\\\n    b\n");
        assert_eq!(p.get("motd"), Some("ab"));
    }
}
