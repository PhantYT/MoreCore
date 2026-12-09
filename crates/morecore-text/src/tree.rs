//! Version-specific component tree shared by the JSON and NBT writers.

use morecore_nbt::Compound;
use morecore_types::ProtocolVersion;

use crate::{ClickEvent, Content, HoverEvent, Text};

/// A JSON/NBT-neutral value.
#[derive(Debug)]
pub(crate) enum Node {
    Str(String),
    Bool(bool),
    Int(i32),
    IntArray(Vec<i32>),
    /// Always a list of components written as maps (keeps NBT lists homogeneous).
    List(Vec<Node>),
    Map(Vec<(&'static str, Node)>),
    /// Raw NBT (item data components in hover events).
    Nbt(Compound),
}

pub(crate) fn uuid_to_ints(uuid: u128) -> Vec<i32> {
    vec![
        (uuid >> 96) as i32,
        (uuid >> 64) as i32,
        (uuid >> 32) as i32,
        uuid as i32,
    ]
}

pub(crate) fn uuid_to_string(uuid: u128) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        (uuid >> 96) as u32,
        (uuid >> 80) as u16,
        (uuid >> 64) as u16,
        (uuid >> 48) as u16,
        uuid & 0xFFFF_FFFF_FFFF
    )
}

/// Builds the tree of `text` for `version`. A plain literal becomes a bare string.
pub(crate) fn build(text: &Text, version: ProtocolVersion) -> Node {
    if text.is_plain_literal() {
        if let Content::Literal(s) = &text.content {
            return Node::Str(s.clone());
        }
    }
    build_map(text, version)
}

fn build_map(text: &Text, version: ProtocolVersion) -> Node {
    let mut m: Vec<(&'static str, Node)> = Vec::with_capacity(4);
    match &text.content {
        Content::Literal(s) => m.push(("text", Node::Str(s.clone()))),
        Content::Translatable { key, fallback, args } => {
            m.push(("translate", Node::Str(key.clone())));
            // `fallback` exists since 1.19.4; older clients would ignore it anyway.
            if let (Some(fb), true) = (fallback, version > ProtocolVersion::V1_16_5) {
                m.push(("fallback", Node::Str(fb.clone())));
            }
            if !args.is_empty() {
                m.push((
                    "with",
                    Node::List(args.iter().map(|a| build_map(a, version)).collect()),
                ));
            }
        }
        Content::Keybind(k) => m.push(("keybind", Node::Str(k.clone()))),
        Content::Score { name, objective } => m.push((
            "score",
            Node::Map(vec![
                ("name", Node::Str(name.clone())),
                ("objective", Node::Str(objective.clone())),
            ]),
        )),
        Content::Selector { pattern, separator } => {
            m.push(("selector", Node::Str(pattern.clone())));
            if let Some(sep) = separator {
                m.push(("separator", build(sep, version)));
            }
        }
    }
    let s = &text.style;
    if let Some(c) = s.color {
        m.push(("color", Node::Str(c.to_string())));
    }
    for (key, v) in [
        ("bold", s.bold),
        ("italic", s.italic),
        ("underlined", s.underlined),
        ("strikethrough", s.strikethrough),
        ("obfuscated", s.obfuscated),
    ] {
        if let Some(v) = v {
            m.push((key, Node::Bool(v)));
        }
    }
    if let Some(font) = &s.font {
        m.push(("font", Node::Str(font.clone())));
    }
    if let Some(ins) = &s.insertion {
        m.push(("insertion", Node::Str(ins.clone())));
    }
    if let (Some(c), true) = (s.shadow_color, version.text_shadow_color()) {
        m.push(("shadow_color", Node::Int(c as i32)));
    }
    if let Some(click) = &s.click {
        m.push(click_node(click, version));
    }
    if let Some(hover) = &s.hover {
        m.push(hover_node(hover, version));
    }
    if !text.extra.is_empty() {
        m.push((
            "extra",
            Node::List(text.extra.iter().map(|e| build_map(e, version)).collect()),
        ));
    }
    Node::Map(m)
}

fn click_node(click: &ClickEvent, version: ProtocolVersion) -> (&'static str, Node) {
    let (action, value) = match click {
        ClickEvent::OpenUrl(u) => ("open_url", u.clone()),
        ClickEvent::RunCommand(c) => ("run_command", format!("/{}", c.strip_prefix('/').unwrap_or(c))),
        ClickEvent::SuggestCommand(c) => ("suggest_command", c.clone()),
        ClickEvent::ChangePage(p) => ("change_page", p.to_string()),
        ClickEvent::CopyToClipboard(v) => ("copy_to_clipboard", v.clone()),
    };
    if version.snake_case_text_events() {
        let field = match click {
            ClickEvent::OpenUrl(_) => ("url", Node::Str(value)),
            ClickEvent::RunCommand(_) | ClickEvent::SuggestCommand(_) => ("command", Node::Str(value)),
            ClickEvent::ChangePage(p) => ("page", Node::Int(*p)),
            ClickEvent::CopyToClipboard(_) => ("value", Node::Str(value)),
        };
        (
            "click_event",
            Node::Map(vec![("action", Node::Str(action.into())), field]),
        )
    } else {
        (
            "clickEvent",
            Node::Map(vec![
                ("action", Node::Str(action.into())),
                ("value", Node::Str(value)),
            ]),
        )
    }
}

fn hover_node(hover: &HoverEvent, version: ProtocolVersion) -> (&'static str, Node) {
    let action = match hover {
        HoverEvent::ShowText(_) => "show_text",
        HoverEvent::ShowItem { .. } => "show_item",
        HoverEvent::ShowEntity { .. } => "show_entity",
    };
    let mut fields: Vec<(&'static str, Node)> = Vec::new();
    match hover {
        HoverEvent::ShowText(t) => fields.push(("text", build(t, version))),
        HoverEvent::ShowItem {
            id,
            count,
            components,
        } => {
            fields.push(("id", Node::Str(id.clone())));
            fields.push(("count", Node::Int(*count)));
            if let (Some(c), true) = (components, version > ProtocolVersion::V1_16_5) {
                fields.push(("components", Node::Nbt(c.clone())));
            }
        }
        HoverEvent::ShowEntity {
            entity_type,
            uuid,
            name,
        } => {
            let uuid_node = if version == ProtocolVersion::V1_16_5 {
                Node::Str(uuid_to_string(*uuid))
            } else {
                Node::IntArray(uuid_to_ints(*uuid))
            };
            if version.snake_case_text_events() {
                fields.push(("id", Node::Str(entity_type.clone())));
                fields.push(("uuid", uuid_node));
            } else {
                fields.push(("type", Node::Str(entity_type.clone())));
                fields.push(("id", uuid_node));
            }
            if let Some(n) = name {
                fields.push(("name", build(n, version)));
            }
        }
    }
    let mut m = vec![("action", Node::Str(action.into()))];
    if version.snake_case_text_events() {
        // 1.21.5+: fields inline; show_text keeps its text under `value`.
        for (k, v) in fields {
            m.push((if k == "text" { "value" } else { k }, v));
        }
        ("hover_event", Node::Map(m))
    } else {
        let contents = match hover {
            HoverEvent::ShowText(_) => fields.pop().map(|(_, v)| v).unwrap_or(Node::Str(String::new())),
            _ => Node::Map(fields),
        };
        m.push(("contents", contents));
        ("hoverEvent", Node::Map(m))
    }
}
