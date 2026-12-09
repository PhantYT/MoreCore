//! Conversion from prismarine-nbt "typed JSON" (`{"type": "int", "value": 1}`), the format used by the
//! normalized data files in `data/`.

use serde_json::Value;

use crate::{Compound, List, Tag};

#[derive(Debug, thiserror::Error)]
#[error("invalid typed NBT JSON: {0}")]
pub struct JsonError(String);

fn err<T>(msg: impl Into<String>) -> Result<T, JsonError> {
    Err(JsonError(msg.into()))
}

/// Converts `{"type": ..., "value": ...}` into a tag.
pub fn from_prismarine_json(v: &Value) -> Result<Tag, JsonError> {
    let ty = v
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| JsonError("missing type".into()))?;
    let value = v.get("value").ok_or_else(|| JsonError("missing value".into()))?;
    value_of(ty, value)
}

fn as_i64(v: &Value) -> Result<i64, JsonError> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .ok_or_else(|| JsonError(format!("not an integer: {n}"))),
        // prismarine encodes longs as [high, low] 32-bit halves
        Value::Array(a) if a.len() == 2 => {
            let hi = as_i64(&a[0])?;
            let lo = as_i64(&a[1])?;
            Ok(((hi as i32 as i64) << 32) | (lo as i32 as u32 as i64))
        }
        _ => err(format!("expected integer, got {v}")),
    }
}

fn as_f64(v: &Value) -> Result<f64, JsonError> {
    v.as_f64()
        .ok_or_else(|| JsonError(format!("expected number, got {v}")))
}

fn as_array(v: &Value) -> Result<&Vec<Value>, JsonError> {
    v.as_array()
        .ok_or_else(|| JsonError(format!("expected array, got {v}")))
}

fn compound_of(v: &Value) -> Result<Compound, JsonError> {
    let map = v
        .as_object()
        .ok_or_else(|| JsonError("compound value must be an object".into()))?;
    let mut c = Compound::with_capacity(map.len());
    for (k, child) in map {
        c.insert(k.clone(), from_prismarine_json(child)?);
    }
    Ok(c)
}

fn value_of(ty: &str, v: &Value) -> Result<Tag, JsonError> {
    Ok(match ty {
        "byte" => Tag::Byte(as_i64(v)? as i8),
        "short" => Tag::Short(as_i64(v)? as i16),
        "int" => Tag::Int(as_i64(v)? as i32),
        "long" => Tag::Long(as_i64(v)?),
        "float" => Tag::Float(as_f64(v)? as f32),
        "double" => Tag::Double(as_f64(v)?),
        "string" => Tag::String(
            v.as_str()
                .ok_or_else(|| JsonError("string expected".into()))?
                .to_owned(),
        ),
        "byteArray" => Tag::ByteArray(
            as_array(v)?
                .iter()
                .map(|x| as_i64(x).map(|n| n as i8))
                .collect::<Result<_, _>>()?,
        ),
        "intArray" => Tag::IntArray(
            as_array(v)?
                .iter()
                .map(|x| as_i64(x).map(|n| n as i32))
                .collect::<Result<_, _>>()?,
        ),
        "longArray" => Tag::LongArray(as_array(v)?.iter().map(as_i64).collect::<Result<_, _>>()?),
        "compound" => Tag::Compound(compound_of(v)?),
        "list" => Tag::List(list_of(v)?),
        other => return err(format!("unknown tag type {other}")),
    })
}

/// `v` is the list payload: `{"type": element_type, "value": [...]}`.
fn list_of(v: &Value) -> Result<List, JsonError> {
    let ty = v
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| JsonError("list without type".into()))?;
    let items = as_array(
        v.get("value")
            .ok_or_else(|| JsonError("list without value".into()))?,
    )?;
    Ok(match ty {
        "end" => {
            if !items.is_empty() {
                return err("non-empty end list");
            }
            List::End
        }
        "byte" => List::Byte(
            items
                .iter()
                .map(|x| as_i64(x).map(|n| n as i8))
                .collect::<Result<_, _>>()?,
        ),
        "short" => List::Short(
            items
                .iter()
                .map(|x| as_i64(x).map(|n| n as i16))
                .collect::<Result<_, _>>()?,
        ),
        "int" => List::Int(
            items
                .iter()
                .map(|x| as_i64(x).map(|n| n as i32))
                .collect::<Result<_, _>>()?,
        ),
        "long" => List::Long(items.iter().map(as_i64).collect::<Result<_, _>>()?),
        "float" => List::Float(
            items
                .iter()
                .map(|x| as_f64(x).map(|n| n as f32))
                .collect::<Result<_, _>>()?,
        ),
        "double" => List::Double(items.iter().map(as_f64).collect::<Result<_, _>>()?),
        "string" => List::String(
            items
                .iter()
                .map(|x| {
                    x.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| JsonError("string expected".into()))
                })
                .collect::<Result<_, _>>()?,
        ),
        "compound" => List::Compound(items.iter().map(compound_of).collect::<Result<_, _>>()?),
        "list" => List::List(items.iter().map(list_of).collect::<Result<_, _>>()?),
        "byteArray" => List::ByteArray(
            items
                .iter()
                .map(|a| as_array(a)?.iter().map(|x| as_i64(x).map(|n| n as i8)).collect())
                .collect::<Result<_, _>>()?,
        ),
        "intArray" => List::IntArray(
            items
                .iter()
                .map(|a| as_array(a)?.iter().map(|x| as_i64(x).map(|n| n as i32)).collect())
                .collect::<Result<_, _>>()?,
        ),
        "longArray" => List::LongArray(
            items
                .iter()
                .map(|a| as_array(a)?.iter().map(as_i64).collect())
                .collect::<Result<_, _>>()?,
        ),
        other => return err(format!("unknown list element type {other}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_typed_json() {
        let v: Value = serde_json::from_str(
            r#"{"type":"compound","value":{
                "a":{"type":"byte","value":1},
                "seed":{"type":"long","value":[-557667584,-362184671]},
                "l":{"type":"list","value":{"type":"compound","value":[{"x":{"type":"int","value":5}}]}},
                "ll":{"type":"list","value":{"type":"list","value":[{"type":"string","value":["q"]}]}},
                "e":{"type":"list","value":{"type":"end","value":[]}}
            }}"#,
        )
        .unwrap();
        let tag = from_prismarine_json(&v).unwrap();
        let c = tag.as_compound().unwrap();
        assert_eq!(c.get("a"), Some(&Tag::Byte(1)));
        assert_eq!(
            c.get_i64("seed"),
            Some(((-557667584i64) << 32) | (-362184671i32 as u32 as i64))
        );
        assert_eq!(
            c.get("l"),
            Some(&Tag::List(List::Compound(vec![Compound::new().with("x", 5i32)])))
        );
        assert_eq!(
            c.get("ll"),
            Some(&Tag::List(List::List(vec![List::String(vec!["q".into()])])))
        );
        assert_eq!(c.get("e"), Some(&Tag::List(List::End)));
    }
}
