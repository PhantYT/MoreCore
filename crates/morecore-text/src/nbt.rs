//! NBT writer and parser (1.20.3+ wire format).

use morecore_nbt::{Compound, List, Tag};
use serde_json::{Map, Number, Value};

use crate::json::{self, JsonTextError};
use crate::tree::Node;
use crate::{MAX_DEPTH, Text};

#[derive(Debug, thiserror::Error)]
pub enum NbtTextError {
    #[error("invalid text component: {0}")]
    Invalid(#[from] JsonTextError),
    #[error("text component nesting is deeper than {MAX_DEPTH}")]
    TooDeep,
}

pub(crate) fn write(node: Node) -> Tag {
    match node {
        Node::Str(s) => Tag::String(s),
        Node::Bool(b) => Tag::Byte(b as i8),
        Node::Int(i) => Tag::Int(i),
        Node::IntArray(v) => Tag::IntArray(v),
        Node::List(items) => {
            // Components in lists are always maps (see tree.rs), so the list is homogeneous.
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match write(item) {
                    Tag::Compound(c) => out.push(c),
                    Tag::String(s) => out.push(Compound::new().with("text", s)),
                    other => out.push(Compound::new().with("", other)),
                }
            }
            Tag::List(if out.is_empty() {
                List::End
            } else {
                List::Compound(out)
            })
        }
        Node::Map(entries) => {
            let mut c = Compound::with_capacity(entries.len());
            for (k, v) in entries {
                c.insert(k, write(v));
            }
            Tag::Compound(c)
        }
        Node::Nbt(c) => Tag::Compound(c),
    }
}

/// Parses by converting to JSON values first: client-sent components are rare, and this keeps one
/// set of format rules.
pub(crate) fn parse(tag: &Tag, depth: usize) -> Result<Text, NbtTextError> {
    let v = to_json(tag, depth)?;
    Ok(json::from_value(&v, 0)?)
}

fn num(n: impl Into<Number>) -> Value {
    Value::Number(n.into())
}

fn float(v: f64) -> Value {
    Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null)
}

fn to_json(tag: &Tag, depth: usize) -> Result<Value, NbtTextError> {
    if depth > MAX_DEPTH {
        return Err(NbtTextError::TooDeep);
    }
    Ok(match tag {
        Tag::Byte(v) => num(*v),
        Tag::Short(v) => num(*v),
        Tag::Int(v) => num(*v),
        Tag::Long(v) => num(*v),
        Tag::Float(v) => float(*v as f64),
        Tag::Double(v) => float(*v),
        Tag::String(s) => Value::String(s.clone()),
        Tag::ByteArray(v) => Value::Array(v.iter().map(|x| num(*x)).collect()),
        Tag::IntArray(v) => Value::Array(v.iter().map(|x| num(*x)).collect()),
        Tag::LongArray(v) => Value::Array(v.iter().map(|x| num(*x)).collect()),
        Tag::Compound(c) => {
            let mut m = Map::new();
            for (k, v) in c.iter() {
                m.insert(k.to_owned(), to_json(v, depth + 1)?);
            }
            Value::Object(m)
        }
        Tag::List(l) => Value::Array(list_to_json(l, depth + 1)?),
    })
}

fn list_to_json(l: &List, depth: usize) -> Result<Vec<Value>, NbtTextError> {
    Ok(match l {
        List::End => Vec::new(),
        List::Byte(v) => v.iter().map(|x| num(*x)).collect(),
        List::Short(v) => v.iter().map(|x| num(*x)).collect(),
        List::Int(v) => v.iter().map(|x| num(*x)).collect(),
        List::Long(v) => v.iter().map(|x| num(*x)).collect(),
        List::Float(v) => v.iter().map(|x| float(*x as f64)).collect(),
        List::Double(v) => v.iter().map(|x| float(*x)).collect(),
        List::String(v) => v.iter().map(|x| Value::String(x.clone())).collect(),
        List::ByteArray(v) => v
            .iter()
            .map(|a| Value::Array(a.iter().map(|x| num(*x)).collect()))
            .collect(),
        List::IntArray(v) => v
            .iter()
            .map(|a| Value::Array(a.iter().map(|x| num(*x)).collect()))
            .collect(),
        List::LongArray(v) => v
            .iter()
            .map(|a| Value::Array(a.iter().map(|x| num(*x)).collect()))
            .collect(),
        List::List(v) => {
            let mut out = Vec::with_capacity(v.len());
            for x in v {
                out.push(Value::Array(list_to_json(x, depth + 1)?));
            }
            out
        }
        List::Compound(v) => {
            let mut out = Vec::with_capacity(v.len());
            for c in v {
                out.push(to_json(&Tag::Compound(c.clone()), depth + 1)?);
            }
            out
        }
    })
}
