use crate::{Compound, List, NbtError, Tag, TagType, mutf8};

/// Writes the file form: root type, root name, payload.
pub fn write_named(out: &mut Vec<u8>, name: &str, root: &Compound) -> Result<(), NbtError> {
    out.push(TagType::Compound as u8);
    mutf8::write_string(out, name)?;
    write_compound_payload(out, root)
}

/// Writes network NBT with a compound root. Since 1.20.2 the root has no name (`nameless`);
/// older versions write an empty root name.
pub fn write_network(out: &mut Vec<u8>, root: &Compound, nameless: bool) -> Result<(), NbtError> {
    out.push(TagType::Compound as u8);
    if !nameless {
        out.extend_from_slice(&[0, 0]);
    }
    write_compound_payload(out, root)
}

/// Writes any tag as a nameless network root (1.20.3+ text components may be e.g. a string tag).
pub fn write_network_tag(out: &mut Vec<u8>, tag: &Tag) -> Result<(), NbtError> {
    out.push(tag.tag_type() as u8);
    write_payload(out, tag)
}

/// Writes the entries of a compound followed by the end tag (no type/name header).
pub fn write_compound_payload(out: &mut Vec<u8>, c: &Compound) -> Result<(), NbtError> {
    for (key, value) in c.iter() {
        out.push(value.tag_type() as u8);
        mutf8::write_string(out, key)?;
        write_payload(out, value)?;
    }
    out.push(TagType::End as u8);
    Ok(())
}

fn len_i32(n: usize) -> Result<[u8; 4], NbtError> {
    i32::try_from(n)
        .map(i32::to_be_bytes)
        .map_err(|_| NbtError::TooLarge(i32::MAX as usize))
}

fn write_payload(out: &mut Vec<u8>, tag: &Tag) -> Result<(), NbtError> {
    match tag {
        Tag::Byte(v) => out.push(*v as u8),
        Tag::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        Tag::ByteArray(v) => write_byte_array(out, v)?,
        Tag::String(v) => mutf8::write_string(out, v)?,
        Tag::List(v) => write_list(out, v)?,
        Tag::Compound(v) => write_compound_payload(out, v)?,
        Tag::IntArray(v) => write_int_array(out, v)?,
        Tag::LongArray(v) => write_long_array(out, v)?,
    }
    Ok(())
}

fn write_byte_array(out: &mut Vec<u8>, v: &[i8]) -> Result<(), NbtError> {
    out.extend_from_slice(&len_i32(v.len())?);
    out.extend(v.iter().map(|b| *b as u8));
    Ok(())
}

fn write_int_array(out: &mut Vec<u8>, v: &[i32]) -> Result<(), NbtError> {
    out.extend_from_slice(&len_i32(v.len())?);
    out.reserve(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_be_bytes());
    }
    Ok(())
}

fn write_long_array(out: &mut Vec<u8>, v: &[i64]) -> Result<(), NbtError> {
    out.extend_from_slice(&len_i32(v.len())?);
    out.reserve(v.len() * 8);
    for x in v {
        out.extend_from_slice(&x.to_be_bytes());
    }
    Ok(())
}

fn write_list(out: &mut Vec<u8>, list: &List) -> Result<(), NbtError> {
    out.push(list.element_type() as u8);
    out.extend_from_slice(&len_i32(list.len())?);
    match list {
        List::End => {}
        List::Byte(v) => out.extend(v.iter().map(|b| *b as u8)),
        List::Short(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
        List::Int(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
        List::Long(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
        List::Float(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
        List::Double(v) => v.iter().for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
        List::ByteArray(v) => {
            for a in v {
                write_byte_array(out, a)?;
            }
        }
        List::String(v) => {
            for s in v {
                mutf8::write_string(out, s)?;
            }
        }
        List::List(v) => {
            for l in v {
                write_list(out, l)?;
            }
        }
        List::Compound(v) => {
            for c in v {
                write_compound_payload(out, c)?;
            }
        }
        List::IntArray(v) => {
            for a in v {
                write_int_array(out, a)?;
            }
        }
        List::LongArray(v) => {
            for a in v {
                write_long_array(out, a)?;
            }
        }
    }
    Ok(())
}
