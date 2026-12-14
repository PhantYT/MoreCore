//! Narrow, read-only validator for modern Java world-border SavedData.
use libdeflater::Decompressor;
use morecore_nbt::{ReadLimits, Tag, read_named_with_duplicates};

pub const MAX_BORDER_FILE: usize = 4096;
const MAX_BORDER_NBT: usize = 4096;
const WORLD_EDGE: f64 = 29_999_984.0;
const MAX_SIZE: f64 = 2.0 * WORLD_EDGE;

#[derive(Debug, PartialEq)]
pub struct VanillaBorder {
    pub center_x: f64,
    pub center_z: f64,
    pub size: f64,
    pub moving: bool,
}

/// Inspect one canonical 1.21.11 `data/world_border.dat`. No runtime rules are changed.
pub fn decode_vanilla_border(input: &[u8]) -> Result<VanillaBorder, &'static str> {
    if input.len() < 18 || input.len() > MAX_BORDER_FILE || !input.starts_with(&[0x1f, 0x8b, 8]) {
        return Err("invalid or oversized world-border gzip");
    }
    let mut buffer = [0; MAX_BORDER_NBT];
    let mut inflater = Decompressor::new();
    if inflater
        .gzip_decompress(&input[..input.len() - 1], &mut buffer)
        .is_ok()
    {
        return Err("world-border gzip has trailing bytes");
    }
    let size = inflater
        .gzip_decompress(input, &mut buffer)
        .map_err(|_| "invalid or oversized world-border gzip")?;
    let mut bytes = &buffer[..size];
    let (name, root, duplicates) = read_named_with_duplicates(
        &mut bytes,
        ReadLimits {
            max_depth: 8,
            max_bytes: MAX_BORDER_NBT,
        },
    )
    .map_err(|_| "invalid world-border NBT")?;
    if !bytes.is_empty()
        || duplicates
        || !name.is_empty()
        || root.len() != 2
        || root.get("DataVersion") != Some(&Tag::Int(super::level_data::DATA_VERSION_1_21_11))
    {
        return Err("world-border NBT is not canonical Java 1.21.11 SavedData");
    }
    let data = root.get_compound("data").ok_or("missing world-border data")?;
    if data.len() != 9 {
        return Err("unsupported world-border fields");
    }
    let bounded = |name, min, max| match data.get(name) {
        Some(Tag::Double(value)) if (min..=max).contains(value) => Ok(*value),
        _ => Err("invalid world-border numeric field"),
    };
    let center_x = bounded("center_x", -WORLD_EDGE, WORLD_EDGE)?;
    let center_z = bounded("center_z", -WORLD_EDGE, WORLD_EDGE)?;
    let size = bounded("size", 1.0, MAX_SIZE)?;
    bounded("safe_zone", 0.0, MAX_SIZE)?;
    bounded("damage_per_block", 0.0, f64::MAX)?;
    for key in ["warning_blocks", "warning_time"] {
        if !matches!(data.get(key), Some(Tag::Int(value)) if *value >= 0) {
            return Err("invalid world-border warning");
        }
    }
    let moving = match data.get("lerp_time") {
        Some(Tag::Long(time)) if *time >= 0 => *time != 0,
        _ => return Err("invalid world-border transition time"),
    };
    bounded("lerp_target", if moving { 1.0 } else { 0.0 }, MAX_SIZE)?;
    Ok(VanillaBorder {
        center_x,
        center_z,
        size,
        moving,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use libdeflater::{CompressionLvl, Compressor};
    use morecore_nbt::{Compound, write_named};

    fn data() -> Compound {
        Compound::new()
            .with("center_x", 0.0f64)
            .with("center_z", 0.0f64)
            .with("size", MAX_SIZE)
            .with("safe_zone", 5.0f64)
            .with("damage_per_block", 0.2f64)
            .with("warning_blocks", 5i32)
            .with("warning_time", 300i32)
            .with("lerp_time", 0i64)
            .with("lerp_target", MAX_SIZE)
    }
    fn gzip(data: Compound) -> Vec<u8> {
        let root = Compound::new().with("DataVersion", 4671i32).with("data", data);
        let mut raw = Vec::new();
        write_named(&mut raw, "", &root).unwrap();
        let mut codec = Compressor::new(CompressionLvl::default());
        let mut output = vec![0; codec.gzip_compress_bound(raw.len())];
        let size = codec.gzip_compress(&raw, &mut output).unwrap();
        output.truncate(size);
        output
    }
    #[test]
    fn border_accepts_bounded_static_and_moving_native_records_only() {
        assert!(!decode_vanilla_border(&gzip(data())).unwrap().moving);
        assert!(
            decode_vanilla_border(&gzip(data().with("lerp_time", 35i64)))
                .unwrap()
                .moving
        );
        for bad in [
            data().with("size", f64::NAN),
            data().with("center_x", WORLD_EDGE + 1.0),
            data().with("warning_blocks", -1i32),
            data().with("lerp_time", -1i64),
            data().with("lerp_time", 1i64).with("lerp_target", 0.0f64),
            data().with("unexpected", 1i32),
        ] {
            assert!(decode_vanilla_border(&gzip(bad)).is_err());
        }
        let mut trailing = gzip(data());
        trailing.push(0);
        assert!(decode_vanilla_border(&trailing).is_err());
    }
}
