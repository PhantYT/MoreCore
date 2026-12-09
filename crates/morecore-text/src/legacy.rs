//! Legacy formatting codes (`§a`, `§l`, `§x§r§r§g§g§b§b`), as used by Bukkit-style APIs and configs.

use crate::{Color, Content, NamedColor, Style, Text};

/// The section sign used by Minecraft.
pub const SECTION: char = '§';

#[derive(Clone, Default, PartialEq)]
struct Flags {
    color: Option<Color>,
    bold: bool,
    italic: bool,
    underlined: bool,
    strikethrough: bool,
    obfuscated: bool,
}

impl Flags {
    fn style(&self) -> Style {
        let on = |b: bool| b.then_some(true);
        Style {
            color: self.color,
            bold: on(self.bold),
            italic: on(self.italic),
            underlined: on(self.underlined),
            strikethrough: on(self.strikethrough),
            obfuscated: on(self.obfuscated),
            ..Default::default()
        }
    }
}

/// Parses a string with `§` codes.
pub fn parse(s: &str) -> Text {
    parse_with(s, SECTION)
}

/// Parses a string with codes introduced by `marker` (e.g. `&` in configs).
pub fn parse_with(s: &str, marker: char) -> Text {
    let mut parts: Vec<Text> = Vec::new();
    let mut flags = Flags::default();
    let mut buf = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let flush = |buf: &mut String, flags: &Flags, parts: &mut Vec<Text>| {
        if !buf.is_empty() {
            parts.push(Text {
                content: Content::Literal(std::mem::take(buf)),
                style: flags.style(),
                extra: Vec::new(),
            });
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c != marker || i + 1 >= chars.len() {
            buf.push(c);
            i += 1;
            continue;
        }
        let code = chars[i + 1].to_ascii_lowercase();
        // §x§R§R§G§G§B§B (Bungee/Spigot hex format).
        if code == 'x' && i + 14 <= chars.len() {
            let hex: Option<String> = (0..6)
                .map(|k| {
                    let (m, d) = (chars[i + 2 + k * 2], chars[i + 3 + k * 2]);
                    (m == marker && d.is_ascii_hexdigit()).then_some(d)
                })
                .collect();
            if let Some(hex) = hex {
                flush(&mut buf, &flags, &mut parts);
                flags = Flags {
                    color: u32::from_str_radix(&hex, 16).ok().map(Color::Rgb),
                    ..Default::default()
                };
                i += 14;
                continue;
            }
        }
        let mut next = flags.clone();
        match code {
            'k' => next.obfuscated = true,
            'l' => next.bold = true,
            'm' => next.strikethrough = true,
            'n' => next.underlined = true,
            'o' => next.italic = true,
            'r' => next = Flags::default(),
            c => match NamedColor::from_code(c) {
                // A color resets formatting, like the vanilla legacy renderer.
                Some(color) => {
                    next = Flags {
                        color: Some(Color::Named(color)),
                        ..Default::default()
                    }
                }
                None => {
                    // Not a code: keep the marker as text ("Tom & Jerry").
                    buf.push(marker);
                    i += 1;
                    continue;
                }
            },
        }
        if next != flags {
            flush(&mut buf, &flags, &mut parts);
            flags = next;
        }
        i += 2;
    }
    flush(&mut buf, &flags, &mut parts);
    match parts.len() {
        0 => Text::literal(""),
        1 => parts.pop().unwrap(),
        _ => Text {
            extra: parts,
            ..Default::default()
        },
    }
}

/// Serializes to a `§` string. RGB colors are written in the `§x§R§R§G§G§B§B` form when
/// `hex_colors` is true, else as the nearest named color.
pub fn to_legacy(text: &Text, hex_colors: bool) -> String {
    let mut out = String::new();
    let mut last = Flags::default();
    write(text, &Flags::default(), &mut last, hex_colors, &mut out);
    out
}

fn inherit(parent: &Flags, style: &Style) -> Flags {
    Flags {
        color: style.color.or(parent.color),
        bold: style.bold.unwrap_or(parent.bold),
        italic: style.italic.unwrap_or(parent.italic),
        underlined: style.underlined.unwrap_or(parent.underlined),
        strikethrough: style.strikethrough.unwrap_or(parent.strikethrough),
        obfuscated: style.obfuscated.unwrap_or(parent.obfuscated),
    }
}

fn write(text: &Text, parent: &Flags, last: &mut Flags, hex: bool, out: &mut String) {
    let flags = inherit(parent, &text.style);
    let content: std::borrow::Cow<'_, str> = match &text.content {
        Content::Literal(s) => s.into(),
        _ => {
            let mut t = text.clone();
            t.extra.clear();
            t.to_plain().into()
        }
    };
    if !content.is_empty() {
        if flags != *last {
            emit_codes(&flags, last, hex, out);
            *last = flags.clone();
        }
        out.push_str(&content);
    }
    for e in &text.extra {
        write(e, &flags, last, hex, out);
    }
}

fn emit_codes(flags: &Flags, last: &Flags, hex: bool, out: &mut String) {
    // Formatting can only be removed by a color code or §r, so reset when anything turns off.
    let turned_off = (last.bold && !flags.bold)
        || (last.italic && !flags.italic)
        || (last.underlined && !flags.underlined)
        || (last.strikethrough && !flags.strikethrough)
        || (last.obfuscated && !flags.obfuscated)
        || (last.color.is_some() && flags.color.is_none());
    let reset = turned_off || flags.color != last.color;
    let mut base = if reset { Flags::default() } else { last.clone() };
    if reset {
        match flags.color {
            Some(Color::Rgb(v)) if hex => {
                out.push(SECTION);
                out.push('x');
                for d in format!("{:06x}", v & 0xFF_FFFF).chars() {
                    out.push(SECTION);
                    out.push(d);
                }
            }
            Some(c) => {
                out.push(SECTION);
                out.push(c.nearest_named().code());
            }
            None => {
                out.push(SECTION);
                out.push('r');
            }
        }
        base.color = flags.color;
    }
    for (on, was, code) in [
        (flags.obfuscated, base.obfuscated, 'k'),
        (flags.bold, base.bold, 'l'),
        (flags.strikethrough, base.strikethrough, 'm'),
        (flags.underlined, base.underlined, 'n'),
        (flags.italic, base.italic, 'o'),
    ] {
        if on && !was {
            out.push(SECTION);
            out.push(code);
        }
    }
}

/// Removes all `§` codes.
pub fn strip(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == SECTION {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}
