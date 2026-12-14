//! Chunk and light packet bodies for each protocol version.
//!
//! * 1.16.5: Update Light (18 sections, `trust edges`), then Chunk Data with a section bitmask, NBT
//!   heightmaps, a 1024-entry biome array and only non-empty sections of the 0–255 range.
//! * 1.21.4: Chunk Data and Update Light: NBT heightmaps, every section with block states and biomes,
//!   data arrays with a length prefix, light data with bit sets.
//! * 1.21.11 (1.21.5+): heightmaps as an `id → long array` list, data arrays without a length prefix.
//!
//! Block states and biomes are remapped from canonical ids to the version's ids on the fly.

use morecore_data::packets::PlayS2C;
use morecore_data::{SYNCED_REGISTRIES, VERSION_STATE_COUNT, remap};
use morecore_protocol::codec::{Write, write_prefixed};
use morecore_types::ProtocolVersion;

use crate::chunk::{Chunk, HeightmapKind};
use crate::light::LightLayer;
use crate::palette::{PalettedContainer, View, longs_for, pack_with, packed_get};
use crate::section::Section;

/// Height of the world as 1.16.5 clients see it (sections 0–15).
const LEGACY_SECTIONS: i32 = 16;

static DARK: LightLayer = LightLayer::Uniform(0);
static BRIGHT: LightLayer = LightLayer::Uniform(15);

/// Bits needed to store ids below `count`.
pub fn ceil_log2(count: u32) -> u32 {
    u32::BITS - (count.max(2) - 1).leading_zeros()
}

/// Wire format of one kind of paletted container in one version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContainerFormat {
    /// Narrowest indirect palette (narrower widths are read as this one by clients).
    pub min_bits: u32,
    /// Widest indirect palette; wider data uses global ids.
    pub max_bits: u32,
    /// Width of global (registry) ids.
    pub global_bits: u32,
    /// Single-value palettes exist (1.18+).
    pub single: bool,
    /// Data arrays carry a VarInt length (before 1.21.5).
    pub length_prefix: bool,
}

impl ContainerFormat {
    pub fn blocks(v: ProtocolVersion) -> Self {
        Self {
            min_bits: 4,
            max_bits: 8,
            global_bits: ceil_log2(VERSION_STATE_COUNT[v.index()]),
            single: v.chunk_packet_has_light(),
            length_prefix: v.paletted_length_prefix(),
        }
    }

    /// Biome containers (1.18+ only).
    pub fn biomes(v: ProtocolVersion) -> Self {
        Self {
            min_bits: 1,
            max_bits: 3,
            global_bits: ceil_log2(biome_count(v)),
            single: true,
            length_prefix: v.paletted_length_prefix(),
        }
    }
}

/// Number of biomes the client of `v` knows (size of the synced biome registry).
fn biome_count(v: ProtocolVersion) -> u32 {
    SYNCED_REGISTRIES[v.index()]
        .iter()
        .find(|r| r.id == "minecraft:worldgen/biome")
        .map_or(morecore_data::BIOMES.len(), |r| r.entries.len()) as u32
}

fn write_longs(out: &mut Vec<u8>, data: &[u64], length_prefix: bool) {
    if length_prefix {
        out.write_varint(data.len() as i32);
    }
    out.reserve(data.len() * 8);
    for &l in data {
        out.extend_from_slice(&l.to_be_bytes());
    }
}

fn write_packed(
    out: &mut Vec<u8>,
    entries: usize,
    bits: u32,
    values: impl Iterator<Item = u64>,
    prefix: bool,
) {
    let longs = longs_for(entries, bits);
    if prefix {
        out.write_varint(longs as i32);
    }
    out.reserve(longs * 8);
    pack_with(bits, values, |l| out.extend_from_slice(&l.to_be_bytes()));
}

/// Writes a paletted container: bits, palette, data.
pub fn write_container<const N: usize>(
    out: &mut Vec<u8>,
    c: &PalettedContainer<N>,
    map: impl Fn(u16) -> u16,
    f: ContainerFormat,
) {
    match c.view() {
        View::Single(v) if f.single => {
            out.write_u8(0);
            out.write_varint(i32::from(map(v)));
            if f.length_prefix {
                out.write_varint(0);
            }
        }
        View::Single(v) => {
            // No single-value palette: the narrowest indirect one with every index 0.
            out.write_u8(f.min_bits as u8);
            out.write_varint(1);
            out.write_varint(i32::from(map(v)));
            let longs = longs_for(N, f.min_bits);
            if f.length_prefix {
                out.write_varint(longs as i32);
            }
            out.resize(out.len() + longs * 8, 0);
        }
        View::Packed { bits, palette, data } => {
            let wire = bits.max(f.min_bits);
            if wire <= f.max_bits {
                out.write_u8(wire as u8);
                out.write_varint(palette.len() as i32);
                for &p in palette {
                    out.write_varint(i32::from(map(p)));
                }
                if wire == bits {
                    write_longs(out, data, f.length_prefix);
                } else {
                    write_packed(
                        out,
                        N,
                        wire,
                        (0..N).map(|i| packed_get(data, bits, i)),
                        f.length_prefix,
                    );
                }
            } else {
                out.write_u8(f.global_bits as u8);
                let values = (0..N).map(|i| u64::from(map(palette[packed_get(data, bits, i) as usize])));
                write_packed(out, N, f.global_bits, values, f.length_prefix);
            }
        }
        View::Direct(values) => {
            out.write_u8(f.global_bits as u8);
            let values = values.iter().map(|&v| u64::from(map(v)));
            write_packed(out, N, f.global_bits, values, f.length_prefix);
        }
    }
}

fn write_section(out: &mut Vec<u8>, s: &Section, v: ProtocolVersion, blocks: ContainerFormat) {
    out.write_i16(s.non_air() as i16);
    write_container(out, s.blocks(), |st| remap::block_state(v, st), blocks);
    if v.chunk_packet_has_light() {
        write_container(
            out,
            s.biomes(),
            |b| remap::biome(v, b),
            ContainerFormat::biomes(v),
        );
    }
}

/// Heightmap values packed for the client (`legacy`: 1.16.5 view, y 0–255).
fn heightmap_longs(chunk: &Chunk, kind: HeightmapKind, legacy: bool) -> Vec<u64> {
    let raw = chunk.heightmap(kind);
    let height = if legacy {
        LEGACY_SECTIONS as u32 * 16
    } else {
        chunk.height()
    };
    let bits = ceil_log2(height + 1);
    let mut longs = Vec::with_capacity(longs_for(256, bits));
    let values = raw.iter().map(|&h| {
        if legacy {
            // First free world y above the column's top block, clipped to the visible range.
            (chunk.min_y() + i32::from(h)).clamp(0, height as i32) as u64
        } else {
            u64::from(h)
        }
    });
    pack_with(bits, values, |l| longs.push(l));
    longs
}

fn write_heightmaps(out: &mut Vec<u8>, chunk: &Chunk, v: ProtocolVersion) {
    let legacy = !v.chunk_packet_has_light();
    let kinds: &[HeightmapKind] = if legacy {
        &[HeightmapKind::MotionBlocking, HeightmapKind::WorldSurface]
    } else {
        &[
            HeightmapKind::WorldSurface,
            HeightmapKind::MotionBlocking,
            HeightmapKind::MotionBlockingNoLeaves,
        ]
    };
    if v.heightmaps_as_nbt() {
        out.write_u8(10);
        if !v.uses_nameless_network_nbt() {
            out.write_u16(0);
        }
        for &kind in kinds {
            let longs = heightmap_longs(chunk, kind, legacy);
            out.write_u8(12);
            out.write_u16(kind.key().len() as u16);
            out.write_bytes(kind.key().as_bytes());
            out.write_i32(longs.len() as i32);
            for l in longs {
                out.write_i64(l as i64);
            }
        }
        out.write_u8(0);
    } else {
        out.write_varint(kinds.len() as i32);
        for &kind in kinds {
            out.write_varint(kind.network_id());
            let longs = heightmap_longs(chunk, kind, legacy);
            out.write_varint(longs.len() as i32);
            for l in longs {
                out.write_i64(l as i64);
            }
        }
    }
}

/// Light layer for section `sy` (block y = `sy * 16`); outside the chunk: dark below, `above` above.
fn layer_at<'a>(layers: &'a [LightLayer], chunk: &Chunk, sy: i32, above: &'a LightLayer) -> &'a LightLayer {
    let index = sy - (chunk.min_y() >> 4) + 1;
    match usize::try_from(index) {
        Ok(i) if i < layers.len() => &layers[i],
        Ok(_) => above,
        Err(_) => &DARK,
    }
}

/// Java `BitSet.toLongArray()` form: VarInt count, longs, trailing zero longs dropped.
fn write_bitset(out: &mut Vec<u8>, bits: &[bool]) {
    let mut longs = vec![0u64; bits.len().div_ceil(64)];
    for (i, &b) in bits.iter().enumerate() {
        if b {
            longs[i / 64] |= 1 << (i % 64);
        }
    }
    while longs.last() == Some(&0) {
        longs.pop();
    }
    out.write_varint(longs.len() as i32);
    for l in longs {
        out.write_i64(l as i64);
    }
}

/// Light data of 1.18+ packets (all sections of the chunk plus one below and one above).
fn write_light_data(out: &mut Vec<u8>, chunk: &Chunk, version: ProtocolVersion) {
    let sky = if chunk.has_skylight_for(version) {
        chunk.sky_light()
    } else {
        &[]
    };
    let block = chunk.block_light();
    let sky_dark: Vec<bool> = sky.iter().map(LightLayer::is_dark).collect();
    let block_dark: Vec<bool> = block.iter().map(LightLayer::is_dark).collect();
    let lit = |dark: &[bool]| dark.iter().map(|d| !d).collect::<Vec<bool>>();
    write_bitset(out, &lit(&sky_dark));
    write_bitset(out, &lit(&block_dark));
    write_bitset(out, &sky_dark);
    write_bitset(out, &block_dark);
    for (layers, dark) in [(sky, &sky_dark), (block, &block_dark)] {
        out.write_varint(dark.iter().filter(|d| !**d).count() as i32);
        for (l, d) in layers.iter().zip(dark) {
            if !d {
                out.write_varint(crate::light::LAYER_BYTES as i32);
                l.write_bytes(out);
            }
        }
    }
}

/// 1.16.5 Update Light body (sections −1…16).
fn write_legacy_light(out: &mut Vec<u8>, chunk: &Chunk) {
    let pos = chunk.pos();
    out.write_varint(pos.x);
    out.write_varint(pos.z);
    out.write_bool(true); // trust edges
    let sky: Vec<&LightLayer> = if chunk.has_skylight_for(ProtocolVersion::V1_16_5) {
        (-1..=LEGACY_SECTIONS)
            .map(|sy| layer_at(chunk.sky_light(), chunk, sy, &BRIGHT))
            .collect()
    } else {
        Vec::new()
    };
    let block: Vec<&LightLayer> = (-1..=LEGACY_SECTIONS)
        .map(|sy| layer_at(chunk.block_light(), chunk, sy, &DARK))
        .collect();
    let masks = |layers: &[&LightLayer]| {
        let (mut lit, mut dark) = (0i32, 0i32);
        for (i, l) in layers.iter().enumerate() {
            if l.is_dark() {
                dark |= 1 << i;
            } else {
                lit |= 1 << i;
            }
        }
        (lit, dark)
    };
    let (sky_lit, sky_dark) = masks(&sky);
    let (block_lit, block_dark) = masks(&block);
    out.write_varint(sky_lit);
    out.write_varint(block_lit);
    out.write_varint(sky_dark);
    out.write_varint(block_dark);
    for (layers, lit) in [(&sky, sky_lit), (&block, block_lit)] {
        for (i, l) in layers.iter().enumerate() {
            if lit & (1 << i) != 0 {
                out.write_varint(crate::light::LAYER_BYTES as i32);
                l.write_bytes(out);
            }
        }
    }
}

/// 1.16.5 Chunk Data body (full chunk, sections 0–15).
fn write_legacy_chunk(out: &mut Vec<u8>, chunk: &Chunk) {
    let v = ProtocolVersion::V1_16_5;
    let pos = chunk.pos();
    out.write_i32(pos.x);
    out.write_i32(pos.z);
    out.write_bool(true); // full chunk
    let sections: Vec<Option<&Section>> = (0..LEGACY_SECTIONS).map(|sy| chunk.section_at(sy * 16)).collect();
    let mask = sections
        .iter()
        .enumerate()
        .filter(|(_, s)| s.is_some_and(|s| !s.is_empty()))
        .fold(0i32, |m, (i, _)| m | (1 << i));
    out.write_varint(mask);
    write_heightmaps(out, chunk, v);
    out.write_varint(1024);
    for qy in 0..64 {
        for qz in 0..4 {
            for qx in 0..4 {
                let b = chunk.biome(qx * 4, qy * 4, qz * 4);
                out.write_varint(i32::from(remap::biome(v, b)));
            }
        }
    }
    let format = ContainerFormat::blocks(v);
    write_prefixed(out, |data| {
        for (i, s) in sections.iter().enumerate() {
            if let (true, Some(s)) = (mask & (1 << i) != 0, s) {
                write_section(data, s, v, format);
            }
        }
    });
    out.write_varint(0); // block entities
}

/// 1.18+ Chunk Data and Update Light body.
fn write_modern_chunk(out: &mut Vec<u8>, chunk: &Chunk, v: ProtocolVersion) {
    let pos = chunk.pos();
    out.write_i32(pos.x);
    out.write_i32(pos.z);
    write_heightmaps(out, chunk, v);
    let format = ContainerFormat::blocks(v);
    write_prefixed(out, |data| {
        for s in chunk.sections() {
            write_section(data, s, v, format);
        }
    });
    out.write_varint(0); // block entities
    write_light_data(out, chunk, v);
}

/// Packets that send `chunk` to a client of version `v`, in sending order.
pub fn chunk_packets(chunk: &Chunk, v: ProtocolVersion) -> Vec<(PlayS2C, Vec<u8>)> {
    if v.chunk_packet_has_light() {
        let mut body = Vec::with_capacity(16 * 1024);
        write_modern_chunk(&mut body, chunk, v);
        vec![(PlayS2C::MapChunk, body)]
    } else {
        let mut light = Vec::with_capacity(8 * 1024);
        write_legacy_light(&mut light, chunk);
        let mut body = Vec::with_capacity(16 * 1024);
        write_legacy_chunk(&mut body, chunk);
        // Light first, as vanilla 1.16.5 does: the client applies it when the chunk arrives.
        vec![(PlayS2C::UpdateLight, light), (PlayS2C::MapChunk, body)]
    }
}

/// Update Light body for all sections of `chunk`.
pub fn light_update(chunk: &Chunk, v: ProtocolVersion) -> (PlayS2C, Vec<u8>) {
    let mut out = Vec::with_capacity(8 * 1024);
    if v.chunk_packet_has_light() {
        out.write_varint(chunk.pos().x);
        out.write_varint(chunk.pos().z);
        write_light_data(&mut out, chunk, v);
    } else {
        write_legacy_light(&mut out, chunk);
    }
    (PlayS2C::UpdateLight, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_protocol::Reader;
    use morecore_types::{ChunkPos, Dimension};

    #[test]
    fn no_skylight_masks_keep_block_light_in_legacy_and_modern_packets() {
        // Use a single section so the legacy encoder also has to pad out-of-range sky layers.
        for dimension in [Dimension::Nether, Dimension::End] {
            let mut chunk = Chunk::new_in_dimension(ChunkPos::new(-1, 2), 0, 16, 0, dimension);
            chunk.replace_block_light(vec![
                LightLayer::Uniform(0),
                LightLayer::Uniform(7),
                LightLayer::Uniform(0),
            ]);
            for version in [
                ProtocolVersion::V1_16_5,
                ProtocolVersion::V1_21_4,
                ProtocolVersion::V1_21_11,
            ] {
                if dimension == Dimension::End && version == ProtocolVersion::V1_21_11 {
                    continue;
                }
                let (kind, body) = light_update(&chunk, version);
                assert_eq!(kind, PlayS2C::UpdateLight);
                let mut reader = Reader::new(&body);
                assert_eq!(reader.varint().unwrap(), -1);
                assert_eq!(reader.varint().unwrap(), 2);
                if version == ProtocolVersion::V1_16_5 {
                    assert!(reader.bool().unwrap());
                    assert_eq!(reader.varint().unwrap(), 0);
                    assert_eq!(reader.varint().unwrap(), 0b10);
                    assert_eq!(reader.varint().unwrap(), 0);
                    assert_eq!(reader.varint().unwrap(), ((1 << 18) - 1) ^ 0b10);
                } else {
                    assert_eq!(reader.varint().unwrap(), 0);
                    assert_eq!(reader.varint().unwrap(), 1);
                    assert_eq!(reader.u64().unwrap(), 0b10);
                    assert_eq!(reader.varint().unwrap(), 0); // empty-sky mask is also absent
                    assert_eq!(reader.varint().unwrap(), 1);
                    assert_eq!(reader.u64().unwrap(), 0b101);
                    assert_eq!(reader.varint().unwrap(), 0); // sky arrays
                    assert_eq!(reader.varint().unwrap(), 1); // block arrays
                }
                assert_eq!(
                    reader.byte_array(crate::light::LAYER_BYTES).unwrap(),
                    [0x77; crate::light::LAYER_BYTES]
                );
                reader.finish().unwrap();
            }
        }
        let end = Chunk::new_in_dimension(ChunkPos::new(0, 0), 0, 16, 0, Dimension::End);
        assert!(end.has_skylight());
        let (_, body) = light_update(&end, ProtocolVersion::V1_21_11);
        let mut reader = Reader::new(&body);
        for varint in [0, 0, 1] {
            // chunk coords then one sky-mask long
            assert_eq!(reader.varint().unwrap(), varint);
        }
        assert_eq!(reader.u64().unwrap(), 0b111);
    }

    #[test]
    fn staged_nether_envelope_preserves_upper_biomes_on_all_wire_versions() {
        use crate::worldgen_density::SeededDryNether;
        let pos = ChunkPos::new(1, -16);
        let chunk = SeededDryNether::from_seed(-123456789012345)
            .unwrap()
            .stage_mixed_supported_surface(pos)
            .unwrap()
            .into_unlit_nether_envelope()
            .unwrap();
        let quart = |x: i32, y: i32, z: i32| chunk.biome(x * 4, y * 4, z * 4);
        let bottom = (0..16).map(|i| quart(i % 4, 0, i / 4)).collect::<Vec<_>>();
        assert!(
            bottom.iter().any(|id| *id != bottom[0]),
            "fixture must exercise a biome seam"
        );

        for version in [
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            ProtocolVersion::V1_21_11,
        ] {
            let packets = chunk_packets(&chunk, version);
            let (kind, bytes) = packets.last().unwrap();
            assert_eq!(*kind, PlayS2C::MapChunk);
            let mut reader = Reader::new(bytes);
            assert_eq!(reader.i32().unwrap(), pos.x);
            assert_eq!(reader.i32().unwrap(), pos.z);
            let legacy = matches!(version, ProtocolVersion::V1_16_5);
            let mask = if legacy {
                assert_eq!(packets.len(), 2);
                assert_eq!(packets[0].0, PlayS2C::UpdateLight);
                assert!(reader.bool().unwrap());
                let mask = reader.varint().unwrap();
                assert_eq!(mask, 0xfb); // Section y=32..47 and the upper envelope are air.
                mask
            } else {
                assert_eq!(packets.len(), 1);
                0
            };
            if version.heightmaps_as_nbt() {
                assert!(reader.nbt(version).unwrap().is_some());
            } else {
                assert_eq!(reader.varint().unwrap(), 3);
                for id in [1, 4, 5] {
                    assert_eq!(reader.varint().unwrap(), id);
                    let longs = reader.len_prefix(64).unwrap();
                    assert_eq!(longs, 37);
                    reader.bytes(longs * 8).unwrap();
                }
            }
            if legacy {
                assert_eq!(reader.varint().unwrap(), 1024);
                for y in 0..64 {
                    for z in 0..4 {
                        for x in 0..4 {
                            assert_eq!(
                                reader.varint().unwrap(),
                                i32::from(remap::biome(version, quart(x, y, z)))
                            );
                        }
                    }
                }
            }
            let mut sections = Reader::new(reader.byte_array(1024 * 1024).unwrap());
            let prefix = version.paletted_length_prefix();
            for section in 0..16 {
                if legacy && mask & (1 << section) == 0 {
                    continue;
                }
                let non_air = sections.i16().unwrap();
                assert_eq!(non_air, chunk.sections()[section as usize].non_air() as i16);
                let blocks = fixture_container(&mut sections, 4096, 8, prefix);
                if section >= 8 {
                    assert_eq!(non_air, 0);
                    assert!(
                        blocks
                            .iter()
                            .all(|v| *v == i32::from(remap::block_state(version, 0)))
                    );
                }
                if !legacy {
                    let biomes = fixture_container(&mut sections, 64, 3, prefix);
                    for (i, encoded) in biomes.iter().enumerate() {
                        let i = i as i32;
                        let exp = quart(i & 3, section * 4 + (i >> 4), (i >> 2) & 3);
                        assert_eq!(*encoded, i32::from(remap::biome(version, exp)));
                    }
                }
            }
            sections.finish().unwrap();
            assert_eq!(reader.varint().unwrap(), 0); // block entities
            if !legacy {
                for n in [0, 0, 0, 1] {
                    // sky/block masks, empty sky, one empty-block long
                    assert_eq!(reader.varint().unwrap(), n);
                }
                assert_eq!(reader.u64().unwrap(), (1 << 18) - 1);
                assert_eq!(reader.varint().unwrap(), 0); // no sky arrays
                assert_eq!(reader.varint().unwrap(), 0); // no block arrays
            }
            reader.finish().unwrap();
        }
    }

    fn fixture_container(
        reader: &mut Reader<'_>,
        count: usize,
        max_indirect_bits: u32,
        prefix: bool,
    ) -> Vec<i32> {
        let bits = u32::from(reader.u8().unwrap());
        if bits == 0 {
            let v = reader.varint().unwrap();
            if prefix {
                assert_eq!(reader.varint().unwrap(), 0);
            }
            return vec![v; count];
        }
        let palette = if bits <= max_indirect_bits {
            let len = reader.len_prefix(1 << bits).unwrap();
            (0..len).map(|_| reader.varint().unwrap()).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let per_word = 64 / bits as usize;
        let expected = count.div_ceil(per_word);
        if prefix {
            assert_eq!(reader.len_prefix(expected).unwrap(), expected);
        }
        let data: Vec<_> = (0..expected).map(|_| reader.u64().unwrap()).collect();
        let mask = (1_u64 << bits) - 1;
        (0..count)
            .map(|i| {
                let shift = (i % per_word) * bits as usize;
                let v = ((data[i / per_word] >> shift) & mask) as usize;
                if palette.is_empty() { v as i32 } else { palette[v] }
            })
            .collect()
    }
}
