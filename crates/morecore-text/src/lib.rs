//! Text components ("chat components") and their wire formats.
//!
//! One model ([`Text`]) is written in the format each protocol version expects:
//!
//! * 1.16.5: JSON, `clickEvent`/`hoverEvent` with `value`/`contents`.
//! * 1.21.4: NBT on the wire (JSON in the status response), camelCase events.
//! * 1.21.11: NBT/JSON with `click_event`/`hover_event` and inline event fields (1.21.5 format).
//!
//! Parsing accepts every supported format, plus legacy `§` strings ([`legacy`]).

mod json;
pub mod legacy;
mod nbt;
mod tree;

use std::fmt;

use morecore_nbt::Compound;

pub use json::JsonTextError;
pub use nbt::NbtTextError;

/// Maximum nesting depth accepted when parsing text from JSON or NBT.
pub const MAX_DEPTH: usize = 128;

/// A text component: content, style and child components (`extra`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub content: Content,
    pub style: Style,
    pub extra: Vec<Text>,
}

/// What a component displays.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Literal(String),
    Translatable {
        key: String,
        fallback: Option<String>,
        args: Vec<Text>,
    },
    Keybind(String),
    Score {
        name: String,
        objective: String,
    },
    Selector {
        pattern: String,
        separator: Option<Box<Text>>,
    },
}

impl Default for Content {
    fn default() -> Self {
        Content::Literal(String::new())
    }
}

/// Style of a component. `None` means "inherit from the parent".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub color: Option<Color>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underlined: Option<bool>,
    pub strikethrough: Option<bool>,
    pub obfuscated: Option<bool>,
    pub font: Option<String>,
    pub insertion: Option<String>,
    /// ARGB text shadow color (1.21.4+; ignored for older clients).
    pub shadow_color: Option<u32>,
    pub click: Option<ClickEvent>,
    pub hover: Option<Box<HoverEvent>>,
}

impl Style {
    pub fn is_empty(&self) -> bool {
        *self == Style::default()
    }
}

/// The sixteen named chat colors, in legacy code order (`§0`…`§f`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NamedColor {
    Black,
    DarkBlue,
    DarkGreen,
    DarkAqua,
    DarkRed,
    DarkPurple,
    Gold,
    Gray,
    DarkGray,
    Blue,
    Green,
    Aqua,
    Red,
    LightPurple,
    Yellow,
    White,
}

impl NamedColor {
    pub const ALL: [NamedColor; 16] = [
        Self::Black,
        Self::DarkBlue,
        Self::DarkGreen,
        Self::DarkAqua,
        Self::DarkRed,
        Self::DarkPurple,
        Self::Gold,
        Self::Gray,
        Self::DarkGray,
        Self::Blue,
        Self::Green,
        Self::Aqua,
        Self::Red,
        Self::LightPurple,
        Self::Yellow,
        Self::White,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Black => "black",
            Self::DarkBlue => "dark_blue",
            Self::DarkGreen => "dark_green",
            Self::DarkAqua => "dark_aqua",
            Self::DarkRed => "dark_red",
            Self::DarkPurple => "dark_purple",
            Self::Gold => "gold",
            Self::Gray => "gray",
            Self::DarkGray => "dark_gray",
            Self::Blue => "blue",
            Self::Green => "green",
            Self::Aqua => "aqua",
            Self::Red => "red",
            Self::LightPurple => "light_purple",
            Self::Yellow => "yellow",
            Self::White => "white",
        }
    }

    pub const fn rgb(self) -> u32 {
        match self {
            Self::Black => 0x000000,
            Self::DarkBlue => 0x0000AA,
            Self::DarkGreen => 0x00AA00,
            Self::DarkAqua => 0x00AAAA,
            Self::DarkRed => 0xAA0000,
            Self::DarkPurple => 0xAA00AA,
            Self::Gold => 0xFFAA00,
            Self::Gray => 0xAAAAAA,
            Self::DarkGray => 0x555555,
            Self::Blue => 0x5555FF,
            Self::Green => 0x55FF55,
            Self::Aqua => 0x55FFFF,
            Self::Red => 0xFF5555,
            Self::LightPurple => 0xFF55FF,
            Self::Yellow => 0xFFFF55,
            Self::White => 0xFFFFFF,
        }
    }

    /// Legacy code character (`0`…`9`, `a`…`f`).
    pub const fn code(self) -> char {
        b"0123456789abcdef"[self as usize] as char
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    pub fn from_code(c: char) -> Option<Self> {
        let i = c.to_digit(16)? as usize;
        Some(Self::ALL[i])
    }
}

/// A text color: named, or 24-bit RGB (1.16+).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    Named(NamedColor),
    Rgb(u32),
}

impl Color {
    /// Parses `red` or `#ff5555`.
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(hex) = s.strip_prefix('#') {
            if hex.len() != 6 {
                return None;
            }
            return u32::from_str_radix(hex, 16).ok().map(Color::Rgb);
        }
        NamedColor::from_name(s).map(Color::Named)
    }

    pub fn rgb(self) -> u32 {
        match self {
            Color::Named(n) => n.rgb(),
            Color::Rgb(v) => v & 0xFF_FFFF,
        }
    }

    /// The closest named color (for legacy output).
    pub fn nearest_named(self) -> NamedColor {
        match self {
            Color::Named(n) => n,
            Color::Rgb(v) => {
                let (r, g, b) = ((v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF);
                *NamedColor::ALL
                    .iter()
                    .min_by_key(|c| {
                        let c = c.rgb();
                        let d = |a: u32, b: u32| (a as i32 - b as i32).pow(2) as u32;
                        d(r, (c >> 16) & 0xFF) + d(g, (c >> 8) & 0xFF) + d(b, c & 0xFF)
                    })
                    .unwrap()
            }
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Color::Named(n) => f.write_str(n.name()),
            Color::Rgb(v) => write!(f, "#{:06X}", v & 0xFF_FFFF),
        }
    }
}

impl From<NamedColor> for Color {
    fn from(c: NamedColor) -> Self {
        Color::Named(c)
    }
}

/// Action when the player clicks a component.
#[derive(Clone, Debug, PartialEq)]
pub enum ClickEvent {
    OpenUrl(String),
    /// A command without the leading `/` (it is added on the wire where needed).
    RunCommand(String),
    SuggestCommand(String),
    ChangePage(i32),
    CopyToClipboard(String),
}

/// Tooltip shown when the player hovers a component.
#[derive(Clone, Debug, PartialEq)]
pub enum HoverEvent {
    ShowText(Text),
    /// `components` uses the 1.20.5+ data component format; 1.16.5 clients only get id and count.
    ShowItem {
        id: String,
        count: i32,
        components: Option<Compound>,
    },
    ShowEntity {
        entity_type: String,
        uuid: u128,
        name: Option<Text>,
    },
}

impl Text {
    /// Plain text without style.
    pub fn literal(text: impl Into<String>) -> Self {
        Text {
            content: Content::Literal(text.into()),
            ..Default::default()
        }
    }

    /// Empty text (useful as a parent for `extra`).
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn translatable(key: impl Into<String>, args: Vec<Text>) -> Self {
        Text {
            content: Content::Translatable {
                key: key.into(),
                fallback: None,
                args,
            },
            ..Default::default()
        }
    }

    pub fn keybind(key: impl Into<String>) -> Self {
        Text {
            content: Content::Keybind(key.into()),
            ..Default::default()
        }
    }

    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.style.color = Some(color.into());
        self
    }

    pub fn bold(mut self, v: bool) -> Self {
        self.style.bold = Some(v);
        self
    }

    pub fn italic(mut self, v: bool) -> Self {
        self.style.italic = Some(v);
        self
    }

    pub fn underlined(mut self, v: bool) -> Self {
        self.style.underlined = Some(v);
        self
    }

    pub fn strikethrough(mut self, v: bool) -> Self {
        self.style.strikethrough = Some(v);
        self
    }

    pub fn obfuscated(mut self, v: bool) -> Self {
        self.style.obfuscated = Some(v);
        self
    }

    pub fn click(mut self, event: ClickEvent) -> Self {
        self.style.click = Some(event);
        self
    }

    pub fn hover(mut self, event: HoverEvent) -> Self {
        self.style.hover = Some(Box::new(event));
        self
    }

    pub fn hover_text(self, text: Text) -> Self {
        self.hover(HoverEvent::ShowText(text))
    }

    pub fn insertion(mut self, s: impl Into<String>) -> Self {
        self.style.insertion = Some(s.into());
        self
    }

    /// Appends a child component.
    pub fn append(mut self, child: impl Into<Text>) -> Self {
        self.extra.push(child.into());
        self
    }

    /// Whether this is an unstyled literal without children.
    pub fn is_plain_literal(&self) -> bool {
        matches!(self.content, Content::Literal(_)) && self.style.is_empty() && self.extra.is_empty()
    }

    /// Concatenated literal text, ignoring style (translatable components show their key or fallback).
    pub fn to_plain(&self) -> String {
        let mut out = String::new();
        self.write_plain(&mut out);
        out
    }

    fn write_plain(&self, out: &mut String) {
        match &self.content {
            Content::Literal(s) => out.push_str(s),
            Content::Translatable { key, fallback, args } => {
                out.push_str(fallback.as_deref().unwrap_or(key));
                for a in args {
                    out.push(' ');
                    a.write_plain(out);
                }
            }
            Content::Keybind(k) => out.push_str(k),
            Content::Score { name, .. } => out.push_str(name),
            Content::Selector { pattern, .. } => out.push_str(pattern),
        }
        for e in &self.extra {
            e.write_plain(out);
        }
    }

    /// JSON form for `version` (status response, 1.16.5 wire format, plugin interop).
    pub fn to_json(&self, version: morecore_types::ProtocolVersion) -> String {
        json::write(&tree::build(self, version))
    }

    /// NBT form for `version` (1.20.3+ wire format): a string tag for plain text, else a compound.
    pub fn to_nbt(&self, version: morecore_types::ProtocolVersion) -> morecore_nbt::Tag {
        nbt::write(tree::build(self, version))
    }

    /// Parses JSON in any supported format (also plain JSON strings and arrays).
    pub fn from_json(s: &str) -> Result<Text, JsonTextError> {
        json::parse(s)
    }

    /// Parses an NBT text component in any supported format.
    pub fn from_nbt(tag: &morecore_nbt::Tag) -> Result<Text, NbtTextError> {
        nbt::parse(tag, 0)
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Text::literal(s)
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Text::literal(s)
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_plain())
    }
}

#[cfg(test)]
mod tests;
