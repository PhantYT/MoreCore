//! JSON writer and lenient parser.

use std::fmt::Write as _;

use morecore_nbt::{Compound, List, Tag};
use serde_json::{Map, Value};

use crate::tree::Node;
use crate::{ClickEvent, Color, Content, HoverEvent, MAX_DEPTH, Style, Text};

#[derive(Debug, thiserror::Error)]
pub enum JsonTextError {
    #[error("invalid JSON: {0}")]
    Syntax(#[from] serde_json::Error),
    #[error("invalid text component: {0}")]
    Invalid(&'static str),
    #[error("text component nesting is deeper than {MAX_DEPTH}")]
    TooDeep,
}

// ------------------------------------------------------------------------------------------------
// Writing
// ------------------------------------------------------------------------------------------------

pub(crate) fn write(node: &Node) -> String {
    let mut out = String::with_capacity(64);
    write_node(node, &mut out);
    out
}

fn write_node(node: &Node, out: &mut String) {
    match node {
        Node::Str(s) => write_str(s, out),
        Node::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Node::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Node::IntArray(v) => {
            out.push('[');
            for (i, x) in v.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                let _ = write!(out, "{x}");
            }
            out.push(']');
        }
        Node::List(v) => {
            out.push('[');
            for (i, x) in v.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_node(x, out);
            }
            out.push(']');
        }
        Node::Map(m) => {
            out.push('{');
            for (i, (k, v)) in m.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(k, out);
                out.push(':');
                write_node(v, out);
            }
            out.push('}');
        }
        Node::Nbt(c) => write_compound(c, out),
    }
}

pub(crate) fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_f64(v: f64, out: &mut String) {
    if v.is_finite() {
        let _ = write!(out, "{v}");
    } else {
        out.push('0');
    }
}

fn write_compound(c: &Compound, out: &mut String) {
    out.push('{');
    for (i, (k, v)) in c.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_str(k, out);
        out.push(':');
        write_tag(v, out);
    }
    out.push('}');
}

fn write_seq<T>(items: &[T], out: &mut String, mut f: impl FnMut(&T, &mut String)) {
    out.push('[');
    for (i, x) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        f(x, out);
    }
    out.push(']');
}

fn write_tag(tag: &Tag, out: &mut String) {
    match tag {
        Tag::Byte(v) => {
            let _ = write!(out, "{v}");
        }
        Tag::Short(v) => {
            let _ = write!(out, "{v}");
        }
        Tag::Int(v) => {
            let _ = write!(out, "{v}");
        }
        Tag::Long(v) => {
            let _ = write!(out, "{v}");
        }
        Tag::Float(v) => write_f64(*v as f64, out),
        Tag::Double(v) => write_f64(*v, out),
        Tag::String(s) => write_str(s, out),
        Tag::ByteArray(v) => write_seq(v, out, |x, o| {
            let _ = write!(o, "{x}");
        }),
        Tag::IntArray(v) => write_seq(v, out, |x, o| {
            let _ = write!(o, "{x}");
        }),
        Tag::LongArray(v) => write_seq(v, out, |x, o| {
            let _ = write!(o, "{x}");
        }),
        Tag::Compound(c) => write_compound(c, out),
        Tag::List(l) => write_list(l, out),
    }
}

fn write_list(l: &List, out: &mut String) {
    let num = |o: &mut String, v: &dyn std::fmt::Display| {
        let _ = write!(o, "{v}");
    };
    match l {
        List::End => out.push_str("[]"),
        List::Byte(v) => write_seq(v, out, |x, o| num(o, x)),
        List::Short(v) => write_seq(v, out, |x, o| num(o, x)),
        List::Int(v) => write_seq(v, out, |x, o| num(o, x)),
        List::Long(v) => write_seq(v, out, |x, o| num(o, x)),
        List::Float(v) => write_seq(v, out, |x, o| write_f64(*x as f64, o)),
        List::Double(v) => write_seq(v, out, |x, o| write_f64(*x, o)),
        List::ByteArray(v) => write_seq(v, out, |x, o| write_seq(x, o, |y, o| num(o, y))),
        List::String(v) => write_seq(v, out, |x, o| write_str(x, o)),
        List::List(v) => write_seq(v, out, write_list),
        List::Compound(v) => write_seq(v, out, write_compound),
        List::IntArray(v) => write_seq(v, out, |x, o| write_seq(x, o, |y, o| num(o, y))),
        List::LongArray(v) => write_seq(v, out, |x, o| write_seq(x, o, |y, o| num(o, y))),
    }
}

// ------------------------------------------------------------------------------------------------
// Parsing (accepts 1.16.5, 1.20.3–1.21.4 and 1.21.5+ formats)
// ------------------------------------------------------------------------------------------------

pub(crate) fn parse(s: &str) -> Result<Text, JsonTextError> {
    let v: Value = serde_json::from_str(s)?;
    from_value(&v, 0)
}

pub(crate) fn from_value(v: &Value, depth: usize) -> Result<Text, JsonTextError> {
    if depth > MAX_DEPTH {
        return Err(JsonTextError::TooDeep);
    }
    match v {
        Value::String(s) => Ok(Text::literal(s.clone())),
        Value::Number(n) => Ok(Text::literal(n.to_string())),
        Value::Bool(b) => Ok(Text::literal(b.to_string())),
        Value::Array(a) => {
            let (first, rest) = a
                .split_first()
                .ok_or(JsonTextError::Invalid("empty component array"))?;
            let mut t = from_value(first, depth + 1)?;
            for e in rest {
                t.extra.push(from_value(e, depth + 1)?);
            }
            Ok(t)
        }
        Value::Object(o) => from_object(o, depth),
        Value::Null => Err(JsonTextError::Invalid("null component")),
    }
}

fn scalar_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn as_bool(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|x| x != 0.0),
        Value::String(s) => s.parse().ok(),
        _ => None,
    }
}

fn from_object(o: &Map<String, Value>, depth: usize) -> Result<Text, JsonTextError> {
    // Heterogeneous NBT lists wrap non-compound elements as {"": value}.
    if o.len() == 1 {
        if let Some(inner) = o.get("") {
            return from_value(inner, depth + 1);
        }
    }
    let content = if let Some(t) = o.get("text") {
        Content::Literal(scalar_string(t).ok_or(JsonTextError::Invalid("text is not a string"))?)
    } else if let Some(k) = o.get("translate") {
        let key = scalar_string(k).ok_or(JsonTextError::Invalid("translate is not a string"))?;
        let fallback = o.get("fallback").and_then(scalar_string);
        let mut args = Vec::new();
        if let Some(Value::Array(with)) = o.get("with") {
            for a in with {
                args.push(from_value(a, depth + 1)?);
            }
        }
        Content::Translatable { key, fallback, args }
    } else if let Some(k) = o.get("keybind") {
        Content::Keybind(scalar_string(k).ok_or(JsonTextError::Invalid("keybind is not a string"))?)
    } else if let Some(Value::Object(sc)) = o.get("score") {
        Content::Score {
            name: sc.get("name").and_then(scalar_string).unwrap_or_default(),
            objective: sc.get("objective").and_then(scalar_string).unwrap_or_default(),
        }
    } else if let Some(sel) = o.get("selector") {
        let separator = match o.get("separator") {
            Some(s) => Some(Box::new(from_value(s, depth + 1)?)),
            None => None,
        };
        Content::Selector {
            pattern: scalar_string(sel).ok_or(JsonTextError::Invalid("selector is not a string"))?,
            separator,
        }
    } else {
        // NBT contents and style-only objects: resolved by the server, shown as empty text.
        Content::Literal(String::new())
    };
    let mut style = Style {
        color: o.get("color").and_then(Value::as_str).and_then(Color::parse),
        bold: o.get("bold").and_then(as_bool),
        italic: o.get("italic").and_then(as_bool),
        underlined: o.get("underlined").and_then(as_bool),
        strikethrough: o.get("strikethrough").and_then(as_bool),
        obfuscated: o.get("obfuscated").and_then(as_bool),
        font: o.get("font").and_then(scalar_string),
        insertion: o.get("insertion").and_then(scalar_string),
        shadow_color: o.get("shadow_color").and_then(parse_shadow_color),
        click: None,
        hover: None,
    };
    if let Some(Value::Object(c)) = o.get("click_event").or_else(|| o.get("clickEvent")) {
        style.click = parse_click(c);
    }
    if let Some(Value::Object(h)) = o.get("hover_event").or_else(|| o.get("hoverEvent")) {
        style.hover = parse_hover(h, depth)?.map(Box::new);
    }
    let mut extra = Vec::new();
    if let Some(Value::Array(e)) = o.get("extra") {
        extra.reserve(e.len());
        for x in e {
            extra.push(from_value(x, depth + 1)?);
        }
    }
    Ok(Text {
        content,
        style,
        extra,
    })
}

fn parse_shadow_color(v: &Value) -> Option<u32> {
    match v {
        Value::Number(n) => n.as_i64().map(|x| x as u32),
        Value::Array(a) if a.len() == 4 => {
            let c: Vec<u32> = a
                .iter()
                .map(|x| (x.as_f64().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u32)
                .collect();
            // [r, g, b, a] → ARGB
            Some((c[3] << 24) | (c[0] << 16) | (c[1] << 8) | c[2])
        }
        _ => None,
    }
}

fn parse_click(c: &Map<String, Value>) -> Option<ClickEvent> {
    let action = c.get("action")?.as_str()?;
    let field = |keys: &[&str]| keys.iter().find_map(|k| c.get(*k)).and_then(scalar_string);
    Some(match action {
        "open_url" => ClickEvent::OpenUrl(field(&["url", "value"])?),
        "run_command" => {
            let cmd = field(&["command", "value"])?;
            ClickEvent::RunCommand(cmd.strip_prefix('/').map(str::to_owned).unwrap_or(cmd))
        }
        "suggest_command" => ClickEvent::SuggestCommand(field(&["command", "value"])?),
        "change_page" => ClickEvent::ChangePage(field(&["page", "value"])?.trim().parse().ok()?),
        "copy_to_clipboard" => ClickEvent::CopyToClipboard(field(&["value"])?),
        _ => return None,
    })
}

fn parse_hover(h: &Map<String, Value>, depth: usize) -> Result<Option<HoverEvent>, JsonTextError> {
    let Some(action) = h.get("action").and_then(Value::as_str) else {
        return Ok(None);
    };
    Ok(match action {
        "show_text" => match h.get("value").or_else(|| h.get("contents")) {
            Some(v) => Some(HoverEvent::ShowText(from_value(v, depth + 1)?)),
            None => None,
        },
        "show_item" => {
            let src = h.get("contents");
            match src {
                Some(Value::String(id)) => Some(HoverEvent::ShowItem {
                    id: id.clone(),
                    count: 1,
                    components: None,
                }),
                Some(Value::Object(o)) => item_from(o),
                // 1.21.5+: fields are inline.
                None if h.contains_key("id") => item_from(h),
                _ => None,
            }
        }
        "show_entity" => {
            let (o, type_key, uuid_key) = match h.get("contents") {
                Some(Value::Object(o)) => (o, "type", "id"),
                None => (h, "id", "uuid"),
                _ => return Ok(None),
            };
            let entity_type = o.get(type_key).and_then(scalar_string);
            let uuid = o.get(uuid_key).and_then(parse_uuid);
            let name = match o.get("name") {
                Some(n) => Some(from_value(n, depth + 1)?),
                None => None,
            };
            match (entity_type, uuid) {
                (Some(entity_type), Some(uuid)) => Some(HoverEvent::ShowEntity {
                    entity_type,
                    uuid,
                    name,
                }),
                _ => None,
            }
        }
        _ => None,
    })
}

fn item_from(o: &Map<String, Value>) -> Option<HoverEvent> {
    let id = o.get("id").and_then(scalar_string)?;
    let count = o
        .get("count")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .clamp(1, i32::MAX as i64) as i32;
    let components = match o.get("components") {
        Some(Value::Object(c)) => Some(json_to_compound(c)),
        _ => None,
    };
    Some(HoverEvent::ShowItem {
        id,
        count,
        components,
    })
}

/// Parses a UUID from a string (with or without hyphens) or an array of four ints.
pub(crate) fn parse_uuid(v: &Value) -> Option<u128> {
    match v {
        Value::String(s) => {
            let hex: String = s.chars().filter(|c| *c != '-').collect();
            if hex.len() != 32 {
                return None;
            }
            u128::from_str_radix(&hex, 16).ok()
        }
        Value::Array(a) if a.len() == 4 => {
            let mut out = 0u128;
            for x in a {
                out = (out << 32) | (x.as_i64()? as u32 as u128);
            }
            Some(out)
        }
        _ => None,
    }
}

/// Lenient JSON → NBT conversion for item components given in JSON.
fn json_to_compound(o: &Map<String, Value>) -> Compound {
    let mut c = Compound::with_capacity(o.len());
    for (k, v) in o {
        if let Some(t) = json_to_tag(v) {
            c.insert(k.clone(), t);
        }
    }
    c
}

fn json_to_tag(v: &Value) -> Option<Tag> {
    Some(match v {
        Value::Null => return None,
        Value::Bool(b) => Tag::Byte(*b as i8),
        Value::Number(n) => match n.as_i64() {
            Some(i) if i32::try_from(i).is_ok() => Tag::Int(i as i32),
            Some(i) => Tag::Long(i),
            None => Tag::Double(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => Tag::String(s.clone()),
        Value::Object(o) => Tag::Compound(json_to_compound(o)),
        Value::Array(a) => {
            let tags: Vec<Tag> = a.iter().filter_map(json_to_tag).collect();
            Tag::List(if tags.is_empty() {
                List::End
            } else if tags.iter().all(|t| matches!(t, Tag::Int(_))) {
                List::Int(tags.iter().filter_map(|t| t.as_i64()).map(|x| x as i32).collect())
            } else if tags.iter().all(|t| matches!(t, Tag::Compound(_))) {
                List::Compound(
                    tags.into_iter()
                        .filter_map(|t| if let Tag::Compound(c) = t { Some(c) } else { None })
                        .collect(),
                )
            } else {
                List::String(
                    tags.iter()
                        .map(|t| t.as_str().map(str::to_owned).unwrap_or_default())
                        .collect(),
                )
            })
        }
    })
}
