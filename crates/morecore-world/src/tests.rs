//! Chunk packets decoded the way each client version reads them, compared with the source chunk.

use morecore_data::{BIOMES, BlockState, STATE_COUNT, remap};
use morecore_protocol::codec::Reader;
use morecore_types::{ChunkPos, ProtocolVersion};

use crate::chunk::{Chunk, HeightmapKind};
use crate::net::{ContainerFormat, ceil_log2, chunk_packets, light_update};
use crate::palette::{longs_for, packed_get};
use crate::{FlatGenerator, FlatSettings};

use ProtocolVersion::{V1_16_5, V1_21_4, V1_21_11};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Blocks,
    Biomes,
}

/// Reads a paletted container with the client's rules for interpreting the bits byte.
fn read_container(r: &mut Reader<'_>, n: usize, kind: Kind, v: ProtocolVersion) -> Vec<u16> {
    let f = match kind {
        Kind::Blocks => ContainerFormat::blocks(v),
        Kind::Biomes => ContainerFormat::biomes(v),
    };
    let bits = u32::from(r.u8().unwrap());
    if bits == 0 && f.single {
        let value = r.varint().unwrap() as u16;
        if f.length_prefix {
            assert_eq!(r.varint().unwrap(), 0);
        }
        return vec![value; n];
    }
    let (storage, indirect) = match kind {
        Kind::Blocks if bits <= 4 => (4, true),
        Kind::Blocks if bits <= 8 => (bits, true),
        Kind::Biomes if bits <= 3 => (bits, true),
        _ => (f.global_bits, false),
    };
    let palette: Option<Vec<u16>> = indirect.then(|| {
        (0..r.varint().unwrap())
            .map(|_| r.varint().unwrap() as u16)
            .collect()
    });
    let longs = longs_for(n, storage);
    if f.length_prefix {
        assert_eq!(r.varint().unwrap() as usize, longs, "data array length");
    }
    let data: Vec<u64> = (0..longs).map(|_| r.i64().unwrap() as u64).collect();
    (0..n)
        .map(|i| {
            let idx = packed_get(&data, storage, i);
            palette.as_ref().map_or(idx as u16, |p| p[idx as usize])
        })
        .collect()
}

/// A chunk with every container representation: single values, small and wide palettes, raw values.
fn sample_chunk() -> Chunk {
    let mut c = FlatGenerator::new(FlatSettings::default(), -64, 384).generate(ChunkPos::new(-3, 5));
    // y 16..31: three states (1–2 bit palette).
    for i in 0..4096 {
        let (x, y, z) = (i & 15, 16 + ((i >> 8) & 15), (i >> 4) & 15);
        let name = ["stone", "dirt", "oak_planks"][i as usize % 3];
        c.set_block(x, y, z, BlockState::default_of(name).unwrap());
    }
    // y 32..47: 20 states (5 bits).
    for i in 0..4096 {
        let (x, y, z) = (i & 15, 32 + ((i >> 8) & 15), (i >> 4) & 15);
        let first = BlockState::default_of("oak_stairs").unwrap().0;
        c.set_block(x, y, z, BlockState(first + (i as u16 % 20)));
    }
    // y -48..-33: 300 states (raw values, below 1.16.5's range).
    for i in 0..4096 {
        let (x, y, z) = (i & 15, -48 + ((i >> 8) & 15), (i >> 4) & 15);
        c.set_block(x, y, z, BlockState(1 + (i as u16 * 7) % 300));
    }
    // y 250..255: a few blocks near the 1.16.5 top; y 300: above it.
    c.set_block(1, 255, 1, BlockState::default_of("glass").unwrap());
    c.set_block(2, 300, 2, BlockState::default_of("stone").unwrap());
    // Biomes: two in one section, ten in another (global ids for every client).
    for qx in 0..4 {
        c.set_biome(qx * 4, 0, 0, morecore_data::biome_by_name("desert").unwrap());
    }
    for (i, b) in BIOMES.iter().take(10).enumerate() {
        c.set_biome(
            (i as i32 % 4) * 4,
            64 + (i as i32 / 4) * 4,
            0,
            morecore_data::biome_by_name(b).unwrap(),
        );
    }
    c.recalculate_light();
    c
}

fn read_light(r: &mut Reader<'_>, layers: usize) {
    let mut masks = Vec::new();
    for _ in 0..4 {
        let n = r.varint().unwrap();
        let mut bits = 0u128;
        for i in 0..n {
            bits |= u128::from(r.i64().unwrap() as u64) << (64 * i);
        }
        assert!(bits >> layers == 0, "mask beyond the chunk");
        masks.push(bits);
    }
    assert_eq!(masks[0] & masks[2], 0, "sky section both lit and empty");
    assert_eq!(
        (masks[0] | masks[2]).count_ones() as usize,
        layers,
        "every sky section described"
    );
    for mask in [masks[0], masks[1]] {
        assert_eq!(r.varint().unwrap() as u32, mask.count_ones());
        for _ in 0..mask.count_ones() {
            assert_eq!(r.varint().unwrap(), 2048);
            r.bytes(2048).unwrap();
        }
    }
}

#[test]
fn modern_chunk_packets_decode_like_the_client() {
    let chunk = sample_chunk();
    for v in [V1_21_4, V1_21_11] {
        let packets = chunk_packets(&chunk, v);
        assert_eq!(packets.len(), 1);
        let (kind, body) = &packets[0];
        assert_eq!(*kind, morecore_data::packets::PlayS2C::MapChunk);
        let mut r = Reader::new(body);
        assert_eq!(r.i32().unwrap(), -3);
        assert_eq!(r.i32().unwrap(), 5);
        if v.heightmaps_as_nbt() {
            let nbt = r.nbt(v).unwrap().unwrap();
            let Some(morecore_nbt::Tag::LongArray(longs)) = nbt.get("MOTION_BLOCKING") else {
                panic!("no MOTION_BLOCKING");
            };
            assert_eq!(longs.len(), 37);
        } else {
            let n = r.varint().unwrap();
            assert_eq!(n, 3);
            for _ in 0..n {
                let id = r.varint().unwrap();
                assert!([1, 4, 5].contains(&id));
                assert_eq!(r.varint().unwrap(), 37);
                for _ in 0..37 {
                    r.i64().unwrap();
                }
            }
        }
        let data = r.byte_array(1 << 21).unwrap();
        let mut d = Reader::new(data);
        for (si, section) in chunk.sections().iter().enumerate() {
            assert_eq!(d.i16().unwrap() as u16, section.non_air(), "{v} section {si}");
            let states = read_container(&mut d, 4096, Kind::Blocks, v);
            for (i, &s) in states.iter().enumerate() {
                assert_eq!(
                    s,
                    remap::block_state(v, section.blocks().get(i)),
                    "{v} section {si} index {i}"
                );
            }
            let biomes = read_container(&mut d, 64, Kind::Biomes, v);
            for (i, &b) in biomes.iter().enumerate() {
                assert_eq!(
                    b,
                    remap::biome(v, section.biomes().get(i)),
                    "{v} section {si} biome {i}"
                );
            }
        }
        d.finish().unwrap();
        assert_eq!(r.varint().unwrap(), 0); // block entities
        read_light(&mut r, chunk.sections().len() + 2);
        r.finish().unwrap();
    }
}

#[test]
fn legacy_chunk_packets_decode_like_the_1_16_5_client() {
    let chunk = sample_chunk();
    let packets = chunk_packets(&chunk, V1_16_5);
    assert_eq!(packets.len(), 2);
    assert_eq!(packets[0].0, morecore_data::packets::PlayS2C::UpdateLight);
    assert_eq!(packets[1].0, morecore_data::packets::PlayS2C::MapChunk);

    // Light: 18 sections (−1…16).
    let mut r = Reader::new(&packets[0].1);
    assert_eq!(r.varint().unwrap(), -3);
    assert_eq!(r.varint().unwrap(), 5);
    assert!(r.bool().unwrap());
    let (sky, block, sky_empty, _block_empty) = (
        r.varint().unwrap(),
        r.varint().unwrap(),
        r.varint().unwrap(),
        r.varint().unwrap(),
    );
    assert_eq!(sky & sky_empty, 0);
    assert_eq!((sky | sky_empty).count_ones(), 18);
    for _ in 0..(sky.count_ones() + block.count_ones()) {
        assert_eq!(r.varint().unwrap(), 2048);
        r.bytes(2048).unwrap();
    }
    r.finish().unwrap();

    let mut r = Reader::new(&packets[1].1);
    assert_eq!(r.i32().unwrap(), -3);
    assert_eq!(r.i32().unwrap(), 5);
    assert!(r.bool().unwrap());
    let mask = r.varint().unwrap();
    let expected_mask = (0..16)
        .filter(|&k| !chunk.section_at(k * 16).unwrap().is_empty())
        .fold(0, |m, k| m | (1 << k));
    assert_eq!(mask, expected_mask);
    let heightmaps = r.nbt(V1_16_5).unwrap().unwrap();
    let Some(morecore_nbt::Tag::LongArray(mb)) = heightmaps.get("MOTION_BLOCKING") else {
        panic!()
    };
    assert_eq!(mb.len(), 37);
    // Column (2, 2) has a block at y 300, above what 1.16.5 sees: clipped to 256.
    let col = 2 + 2 * 16;
    assert_eq!(
        packed_get(&mb.iter().map(|&l| l as u64).collect::<Vec<_>>(), 9, col),
        256
    );
    assert_eq!(r.varint().unwrap(), 1024);
    for qy in 0..64 {
        for qz in 0..4 {
            for qx in 0..4 {
                let expected = remap::biome(V1_16_5, chunk.biome(qx * 4, qy * 4, qz * 4));
                assert_eq!(r.varint().unwrap() as u16, expected);
            }
        }
    }
    let data = r.byte_array(1 << 21).unwrap();
    let mut d = Reader::new(data);
    for k in 0..16 {
        if mask & (1 << k) == 0 {
            continue;
        }
        let section = chunk.section_at(k * 16).unwrap();
        assert_eq!(d.i16().unwrap() as u16, section.non_air());
        let states = read_container(&mut d, 4096, Kind::Blocks, V1_16_5);
        for (i, &s) in states.iter().enumerate() {
            assert_eq!(
                s,
                remap::block_state(V1_16_5, section.blocks().get(i)),
                "section {k} index {i}"
            );
        }
    }
    d.finish().unwrap();
    assert_eq!(r.varint().unwrap(), 0);
    r.finish().unwrap();
}

#[test]
fn light_update_packets() {
    let chunk = sample_chunk();
    let (_, body) = light_update(&chunk, V1_21_11);
    let mut r = Reader::new(&body);
    r.varint().unwrap();
    r.varint().unwrap();
    read_light(&mut r, chunk.sections().len() + 2);
    r.finish().unwrap();
    let (_, legacy) = light_update(&chunk, V1_16_5);
    assert_eq!(legacy, chunk_packets(&chunk, V1_16_5)[0].1);
}

#[test]
fn global_palette_widths() {
    assert_eq!(ceil_log2(17_112), 15);
    assert_eq!(ceil_log2(27_866), 15);
    assert_eq!(ceil_log2(STATE_COUNT as u32), 15);
    assert_eq!(ceil_log2(64), 6);
    assert_eq!(ceil_log2(65), 7);
    assert_eq!(ceil_log2(1), 1);
    for v in ProtocolVersion::ALL {
        assert_eq!(ContainerFormat::blocks(v).global_bits, 15);
    }
}

#[test]
fn flat_chunk_is_small_on_the_wire() {
    let chunk = FlatGenerator::new(FlatSettings::default(), -64, 384).generate(ChunkPos::new(0, 0));
    for v in ProtocolVersion::ALL {
        let size: usize = chunk_packets(&chunk, v).iter().map(|(_, b)| b.len()).sum();
        // Mostly the uniform light arrays the clients expect for lit sections.
        assert!(size < 64 * 1024, "{v}: {size} bytes");
    }
    assert_eq!(chunk.height_at(HeightmapKind::WorldSurface, 0, 0), 4);
}
