use crate::{Compound, List, NbtError, Tag, TagType, mutf8};

/// Limits applied while reading untrusted NBT.
#[derive(Clone, Copy, Debug)]
pub struct ReadLimits {
    /// Maximum nesting depth (vanilla: 512).
    pub max_depth: usize,
    /// Accounting budget approximating the memory the decoded value needs (vanilla network: 2 MiB).
    pub max_bytes: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_depth: 512,
            max_bytes: 2 * 1024 * 1024,
        }
    }
}

impl ReadLimits {
    /// Limits for trusted local files (region files can hold large chunks).
    pub const fn trusted() -> Self {
        Self {
            max_depth: 512,
            max_bytes: 512 * 1024 * 1024,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    used: usize,
    had_duplicate_keys: bool,
    limits: ReadLimits,
}

impl<'a> Reader<'a> {
    fn charge(&mut self, bytes: usize) -> Result<(), NbtError> {
        self.used = self.used.saturating_add(bytes);
        if self.used > self.limits.max_bytes {
            return Err(NbtError::TooLarge(self.limits.max_bytes));
        }
        Ok(())
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], NbtError> {
        let end = self.pos.checked_add(n).ok_or(NbtError::Eof)?;
        let slice = self.data.get(self.pos..end).ok_or(NbtError::Eof)?;
        self.pos = end;
        Ok(slice)
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(self.take(1)?[0])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], NbtError> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    fn len(&mut self, elem_size: usize) -> Result<usize, NbtError> {
        let n = i32::from_be_bytes(self.array()?);
        if n < 0 {
            return Err(NbtError::NegativeLength(n));
        }
        let n = n as usize;
        // Never allocate more than the remaining input could possibly describe.
        if n.saturating_mul(elem_size.max(1)) > self.remaining() {
            return Err(NbtError::Eof);
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<String, NbtError> {
        let len = u16::from_be_bytes(self.array()?) as usize;
        self.charge(36 + 2 * len)?;
        let bytes = self.take(len)?;
        mutf8::decode(bytes)
    }

    fn tag_type(&mut self) -> Result<TagType, NbtError> {
        let id = self.u8()?;
        TagType::from_id(id).ok_or(NbtError::InvalidTagType(id))
    }

    fn payload(&mut self, ty: TagType, depth: usize) -> Result<Tag, NbtError> {
        if depth > self.limits.max_depth {
            return Err(NbtError::TooDeep(self.limits.max_depth));
        }
        Ok(match ty {
            TagType::End => return Err(NbtError::InvalidTagType(0)),
            TagType::Byte => {
                self.charge(9)?;
                Tag::Byte(self.u8()? as i8)
            }
            TagType::Short => {
                self.charge(10)?;
                Tag::Short(i16::from_be_bytes(self.array()?))
            }
            TagType::Int => {
                self.charge(12)?;
                Tag::Int(i32::from_be_bytes(self.array()?))
            }
            TagType::Long => {
                self.charge(16)?;
                Tag::Long(i64::from_be_bytes(self.array()?))
            }
            TagType::Float => {
                self.charge(12)?;
                Tag::Float(f32::from_be_bytes(self.array()?))
            }
            TagType::Double => {
                self.charge(16)?;
                Tag::Double(f64::from_be_bytes(self.array()?))
            }
            TagType::ByteArray => Tag::ByteArray(self.byte_array()?),
            TagType::String => Tag::String(self.string()?),
            TagType::List => Tag::List(self.list(depth)?),
            TagType::Compound => Tag::Compound(self.compound(depth)?),
            TagType::IntArray => Tag::IntArray(self.int_array()?),
            TagType::LongArray => Tag::LongArray(self.long_array()?),
        })
    }

    fn byte_array(&mut self) -> Result<Vec<i8>, NbtError> {
        let n = self.len(1)?;
        self.charge(24 + n)?;
        Ok(self.take(n)?.iter().map(|b| *b as i8).collect())
    }

    fn int_array(&mut self) -> Result<Vec<i32>, NbtError> {
        let n = self.len(4)?;
        self.charge(24 + 4 * n)?;
        let bytes = self.take(n * 4)?;
        Ok(bytes
            .chunks_exact(4)
            .map(|c| i32::from_be_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }

    fn long_array(&mut self) -> Result<Vec<i64>, NbtError> {
        let n = self.len(8)?;
        self.charge(24 + 8 * n)?;
        let bytes = self.take(n * 8)?;
        Ok(bytes
            .chunks_exact(8)
            .map(|c| i64::from_be_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]))
            .collect())
    }

    fn compound(&mut self, depth: usize) -> Result<Compound, NbtError> {
        self.charge(48)?;
        let mut c = Compound::new();
        loop {
            let ty = self.tag_type()?;
            if ty == TagType::End {
                return Ok(c);
            }
            let key = self.string()?;
            self.charge(32)?;
            let value = self.payload(ty, depth + 1)?;
            self.had_duplicate_keys |= c.insert(key, value).is_some();
        }
    }

    fn list(&mut self, depth: usize) -> Result<List, NbtError> {
        if depth > self.limits.max_depth {
            return Err(NbtError::TooDeep(self.limits.max_depth));
        }
        self.charge(36)?;
        let ty = self.tag_type()?;
        let min_size = match ty {
            TagType::End => 0,
            TagType::Byte => 1,
            TagType::Short => 2,
            TagType::Int | TagType::Float => 4,
            TagType::Long | TagType::Double => 8,
            TagType::String => 2,
            TagType::List => 5,
            TagType::Compound => 1,
            TagType::ByteArray | TagType::IntArray | TagType::LongArray => 4,
        };
        let n = self.len(min_size)?;
        self.charge(4 * n)?;
        macro_rules! prims {
            ($variant:ident, $t:ty, $size:expr) => {{
                let bytes = self.take(n * $size)?;
                List::$variant(
                    bytes
                        .chunks_exact($size)
                        .map(|c| <$t>::from_be_bytes(c.try_into().unwrap()))
                        .collect(),
                )
            }};
        }
        Ok(match ty {
            TagType::End => {
                if n > 0 {
                    return Err(NbtError::InvalidTagType(0));
                }
                List::End
            }
            TagType::Byte => List::Byte(self.take(n)?.iter().map(|b| *b as i8).collect()),
            TagType::Short => prims!(Short, i16, 2),
            TagType::Int => prims!(Int, i32, 4),
            TagType::Long => prims!(Long, i64, 8),
            TagType::Float => prims!(Float, f32, 4),
            TagType::Double => prims!(Double, f64, 8),
            TagType::ByteArray => {
                List::ByteArray((0..n).map(|_| self.byte_array()).collect::<Result<_, _>>()?)
            }
            TagType::String => List::String((0..n).map(|_| self.string()).collect::<Result<_, _>>()?),
            TagType::List => List::List((0..n).map(|_| self.list(depth + 1)).collect::<Result<_, _>>()?),
            TagType::Compound => List::Compound(
                (0..n)
                    .map(|_| self.compound(depth + 1))
                    .collect::<Result<_, _>>()?,
            ),
            TagType::IntArray => List::IntArray((0..n).map(|_| self.int_array()).collect::<Result<_, _>>()?),
            TagType::LongArray => {
                List::LongArray((0..n).map(|_| self.long_array()).collect::<Result<_, _>>()?)
            }
        })
    }
}

/// Reads file-form NBT (root compound with a name). Advances `input` past the value.
pub fn read_named(input: &mut &[u8], limits: ReadLimits) -> Result<(String, Compound), NbtError> {
    let (name, root, _) = read_named_with_duplicates(input, limits)?;
    Ok((name, root))
}

/// Reads file-form NBT and reports whether any compound repeated a key, including
/// nested compounds and list entries. Last-wins values, read limits and input
/// advancement are identical to [`read_named`]. Callers that may rewrite retained
/// records can refuse a rewrite before losing the original duplicate values.
pub fn read_named_with_duplicates(
    input: &mut &[u8],
    limits: ReadLimits,
) -> Result<(String, Compound, bool), NbtError> {
    let mut r = Reader {
        data: input,
        pos: 0,
        used: 0,
        had_duplicate_keys: false,
        limits,
    };
    let ty = r.u8()?;
    if ty != TagType::Compound as u8 {
        return Err(NbtError::RootNotCompound(ty));
    }
    let name = r.string()?;
    let root = r.compound(0)?;
    *input = &input[r.pos..];
    Ok((name, root, r.had_duplicate_keys))
}

/// Reads network NBT. Returns `None` for an absent value (a single end tag).
/// `nameless` must be true for 1.20.2+ clients.
pub fn read_network(
    input: &mut &[u8],
    nameless: bool,
    limits: ReadLimits,
) -> Result<Option<Compound>, NbtError> {
    let mut r = Reader {
        data: input,
        pos: 0,
        used: 0,
        had_duplicate_keys: false,
        limits,
    };
    let ty = r.u8()?;
    if ty == TagType::End as u8 {
        *input = &input[r.pos..];
        return Ok(None);
    }
    if ty != TagType::Compound as u8 {
        return Err(NbtError::RootNotCompound(ty));
    }
    if !nameless {
        r.string()?;
    }
    let root = r.compound(0)?;
    *input = &input[r.pos..];
    Ok(Some(root))
}

/// Reads a nameless network tag of any type (1.20.3+ text components). `None` for an end tag.
pub fn read_network_tag(input: &mut &[u8], limits: ReadLimits) -> Result<Option<Tag>, NbtError> {
    let mut r = Reader {
        data: input,
        pos: 0,
        used: 0,
        had_duplicate_keys: false,
        limits,
    };
    let ty = r.tag_type()?;
    if ty == TagType::End {
        *input = &input[r.pos..];
        return Ok(None);
    }
    let tag = r.payload(ty, 0)?;
    *input = &input[r.pos..];
    Ok(Some(tag))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{write_named, write_network, write_network_tag};

    fn sample() -> Compound {
        Compound::new()
            .with("byte", 1i8)
            .with("short", -2i16)
            .with("int", 123456i32)
            .with("long", -9_000_000_000i64)
            .with("float", 1.5f32)
            .with("double", -2.25f64)
            .with("str", "Привет \0 мир")
            .with("bytes", Tag::ByteArray(vec![1, -1, 3]))
            .with("ints", Tag::IntArray(vec![1, 2, 3]))
            .with("longs", Tag::LongArray(vec![i64::MIN, 0, i64::MAX]))
            .with(
                "list",
                List::Compound(vec![Compound::new().with("a", 1i32), Compound::new()]),
            )
            .with("strings", List::String(vec!["x".into(), "y".into()]))
            .with("empty", List::End)
            .with("nested", List::List(vec![List::Int(vec![1, 2]), List::End]))
            .with(
                "child",
                Compound::new().with("deep", Compound::new().with("x", 1i8)),
            )
    }

    #[test]
    fn named_round_trip() {
        let mut buf = Vec::new();
        write_named(&mut buf, "root", &sample()).unwrap();
        let mut input = buf.as_slice();
        let (name, value) = read_named(&mut input, ReadLimits::default()).unwrap();
        assert_eq!(name, "root");
        assert_eq!(value, sample());
        assert!(input.is_empty());
    }

    #[test]
    fn named_duplicate_report_preserves_last_wins_and_advancement() {
        let wire = [
            10, 0, 1, b'n', // Named root.
            1, 0, 1, b'a', 3, // First a.
            1, 0, 1, b'a', 7, // Last a.
            0, 0xde, 0xad, // End and unrelated trailing bytes.
        ];
        let mut input = wire.as_slice();
        let (name, root, duplicate) = read_named_with_duplicates(&mut input, ReadLimits::default()).unwrap();
        assert_eq!(name, "n");
        assert_eq!(root.get("a"), Some(&Tag::Byte(7)));
        assert!(duplicate);
        assert_eq!(input, &[0xde, 0xad]);
        let mut compat = wire.as_slice();
        assert_eq!(
            read_named(&mut compat, ReadLimits::default()),
            Ok((name, root.clone()))
        );
        assert_eq!(compat, input);
        let mut legacy_network = wire.as_slice();
        assert_eq!(
            read_network(&mut legacy_network, false, ReadLimits::default()),
            Ok(Some(root))
        );
        assert_eq!(legacy_network, input);
    }

    #[test]
    fn duplicate_report_descends_nested_compounds_in_lists_only_per_compound() {
        let wire = [
            10, 0, 0, // Named root.
            9, 0, 1, b'l', 10, 0, 0, 0, 2, // List of two Compounds.
            10, 0, 1, b'n', // Nested child in first list entry.
            1, 0, 1, b'a', 5, 1, 0, 1, b'a', 6, 0, 0, // End nested child and first entry.
            1, 0, 1, b'a', 9, 0, // Second entry.
            0, // End root.
        ];
        let (_, root, duplicate) =
            read_named_with_duplicates(&mut wire.as_slice(), ReadLimits::default()).unwrap();
        assert!(duplicate);
        let Some(Tag::List(List::Compound(entries))) = root.get("l") else {
            panic!("missing list")
        };
        assert_eq!(
            entries[0].get_compound("n").unwrap().get("a"),
            Some(&Tag::Byte(6))
        );
        assert_eq!(entries[1].get("a"), Some(&Tag::Byte(9)));

        let mut bytes = Vec::new();
        let root = Compound::new().with(
            "l",
            List::Compound(vec![
                Compound::new().with("a", 1i8),
                Compound::new().with("a", 2i8),
            ]),
        );
        write_named(&mut bytes, "test", &root).unwrap();
        let mut ordinary = bytes.as_slice();
        assert_eq!(
            read_named_with_duplicates(&mut ordinary, ReadLimits::default()),
            Ok(("test".to_owned(), root, false))
        );
        assert!(ordinary.is_empty());
    }

    #[test]
    fn duplicate_reporting_uses_the_same_limits_and_leaves_failed_input_untouched() {
        let bytes = [10, 0, 0, 1, 0, 1, b'a', 1, 1, 0, 1, b'a', 2, 0];
        let limits = ReadLimits {
            max_depth: 512,
            max_bytes: 125,
        };
        let mut ordinary = bytes.as_slice();
        let mut checked = bytes.as_slice();
        assert_eq!(read_named(&mut ordinary, limits), Err(NbtError::TooLarge(125)));
        assert_eq!(
            read_named_with_duplicates(&mut checked, limits),
            Err(NbtError::TooLarge(125))
        );
        assert_eq!(ordinary, bytes);
        assert_eq!(checked, bytes);
    }

    #[test]
    fn network_round_trip_both_forms() {
        for nameless in [false, true] {
            let mut buf = Vec::new();
            write_network(&mut buf, &sample(), nameless).unwrap();
            buf.push(0xAB);
            let mut input = buf.as_slice();
            let value = read_network(&mut input, nameless, ReadLimits::default())
                .unwrap()
                .unwrap();
            assert_eq!(value, sample());
            assert_eq!(input, &[0xAB]);
        }
        let mut input: &[u8] = &[0];
        assert_eq!(
            read_network(&mut input, true, ReadLimits::default()).unwrap(),
            None
        );
    }

    #[test]
    fn any_tag_root() {
        let mut buf = Vec::new();
        write_network_tag(&mut buf, &Tag::String("hi".into())).unwrap();
        let mut input = buf.as_slice();
        assert_eq!(
            read_network_tag(&mut input, ReadLimits::default()).unwrap(),
            Some(Tag::String("hi".into()))
        );
    }

    #[test]
    fn rejects_malicious_input() {
        // List claiming 2^31-1 compounds with no data must not allocate or panic.
        let data = [10u8, 0, 0, 9, 0, 1, b'x', 10, 0x7F, 0xFF, 0xFF, 0xFF];
        assert!(read_network(&mut &data[..], false, ReadLimits::default()).is_err());
        // Deep nesting is rejected.
        let mut deep = vec![10u8, 0, 0];
        for _ in 0..600 {
            deep.extend_from_slice(&[10, 0, 1, b'a']);
        }
        deep.extend(std::iter::repeat_n(0u8, 601));
        assert_eq!(
            read_network(&mut &deep[..], false, ReadLimits::default()),
            Err(NbtError::TooDeep(512))
        );
        // Truncated data.
        let mut buf = Vec::new();
        write_named(&mut buf, "", &sample()).unwrap();
        for cut in 0..buf.len() {
            assert!(read_named(&mut &buf[..cut], ReadLimits::default()).is_err());
        }
    }
}
