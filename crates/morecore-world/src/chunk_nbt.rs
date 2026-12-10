//! Named-NBT payloads for full Java 1.21.11 chunks. File sectors and compression belong to Anvil.
//!
//! The original NBT is retained as a template. Editing a chunk recomputes heightmaps and invalidates
//! vanilla's cached light; block-entity and scheduled-tick chunks cannot be rewritten after editing
//! until the game can keep those records in sync. Older DataVersions require a separate converter.

use std::{collections::BTreeMap, fmt, sync::Arc};

use morecore_data::{BIOMES, BlockState, biome_by_name};
use morecore_nbt::{Compound, List, NbtError, ReadLimits, Tag, read_named, write_named};
use morecore_types::{ChunkPos, Dimension};

use super::{Chunk, HeightmapKind};
use crate::{
    palette::{longs_for, pack_with},
    section::{SECTION_BIOMES, SECTION_BLOCKS, Section},
};

pub const DATA_VERSION: i32 = 4671;
const MAX_NBT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug)]
pub enum ChunkNbtError {
    Nbt(NbtError),
    Invalid(&'static str),
    UnsupportedVersion(i32),
    UnknownBlockOrProperty(String),
    UnknownBiome(String),
    UnsafeEdit(&'static str),
}

impl fmt::Display for ChunkNbtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nbt(e) => write!(f, "chunk NBT: {e}"),
            Self::Invalid(key) => write!(f, "invalid chunk NBT field: {key}"),
            Self::UnsupportedVersion(v) => write!(f, "chunk DataVersion {v} is not {DATA_VERSION}"),
            Self::UnknownBlockOrProperty(name) => write!(f, "unknown block or property: {name}"),
            Self::UnknownBiome(name) => write!(f, "unknown biome: {name}"),
            Self::UnsafeEdit(key) => write!(f, "cannot edit a chunk with unsupported {key} records"),
        }
    }
}

impl std::error::Error for ChunkNbtError {}
impl From<NbtError> for ChunkNbtError {
    fn from(value: NbtError) -> Self {
        Self::Nbt(value)
    }
}

type Result<T> = std::result::Result<T, ChunkNbtError>;

fn section_bounds(min_y: i32, height: u32) -> Result<(i32, i32)> {
    if min_y % 16 != 0 || height == 0 || height % 16 != 0 || height > 4096 {
        return Err(ChunkNbtError::Invalid("dimension height"));
    }
    let bottom = min_y / 16;
    let top = bottom + height as i32 / 16; // exclusive
    if bottom < i32::from(i8::MIN) || top > i32::from(i8::MAX) + 1 {
        return Err(ChunkNbtError::Invalid("section Y range"));
    }
    Ok((bottom, top))
}

fn int(root: &Compound, key: &'static str) -> Result<i32> {
    match root.get(key) {
        Some(Tag::Int(n)) => Ok(*n),
        _ => Err(ChunkNbtError::Invalid(key)),
    }
}

fn section_y(section: &Compound) -> Result<i32> {
    match section.get("Y") {
        Some(Tag::Byte(n)) => Ok(i32::from(*n)),
        _ => Err(ChunkNbtError::Invalid("sections.Y")),
    }
}

fn bits(entries: usize, minimum: u32) -> u32 {
    (usize::BITS - (entries - 1).leading_zeros()).max(minimum)
}

fn decode_palette(
    entry: &Compound,
    palette: &[u16],
    count: usize,
    minimum: u32,
    data_key: &'static str,
) -> Result<Vec<u16>> {
    if palette.is_empty() || palette.len() > count {
        return Err(ChunkNbtError::Invalid(data_key));
    }
    let data = match entry.get("data") {
        None if palette.len() == 1 => return Ok(vec![palette[0]; count]),
        Some(Tag::LongArray(data)) => data,
        _ => return Err(ChunkNbtError::Invalid(data_key)),
    };
    let width = bits(palette.len(), minimum);
    let per_long = 64 / width as usize;
    let mask = (1_u64 << width) - 1;
    if data.len() != longs_for(count, width) {
        return Err(ChunkNbtError::Invalid(data_key));
    }
    (0..count)
        .map(|i| {
            let code = (data[i / per_long] as u64 >> ((i % per_long) as u32 * width)) & mask;
            palette
                .get(code as usize)
                .copied()
                .ok_or(ChunkNbtError::Invalid(data_key))
        })
        .collect()
}

fn read_state(entry: &Compound) -> Result<u16> {
    let name = entry
        .get_str("Name")
        .ok_or(ChunkNbtError::Invalid("block_states.palette.Name"))?;
    let mut state =
        BlockState::default_of(name).ok_or_else(|| ChunkNbtError::UnknownBlockOrProperty(name.to_owned()))?;
    if let Some(properties) = entry.get("Properties") {
        let properties = properties
            .as_compound()
            .ok_or(ChunkNbtError::Invalid("block_states.palette.Properties"))?;
        for (key, value) in properties.iter() {
            let value = value
                .as_str()
                .ok_or(ChunkNbtError::Invalid("block_states.palette.Properties"))?;
            state = state
                .with(key, value)
                .ok_or_else(|| ChunkNbtError::UnknownBlockOrProperty(format!("{name}[{key}={value}]")))?;
        }
    }
    Ok(state.0)
}

fn read_section(tag: &Compound, default_biome: u16) -> Result<Section> {
    let mut result = Section::filled(BlockState::AIR.0, default_biome);
    if let Some(state_tag) = tag.get("block_states") {
        let state_tag = state_tag
            .as_compound()
            .ok_or(ChunkNbtError::Invalid("block_states"))?;
        let Some(Tag::List(List::Compound(entries))) = state_tag.get("palette") else {
            return Err(ChunkNbtError::Invalid("block_states.palette"));
        };
        if entries.len() > SECTION_BLOCKS {
            return Err(ChunkNbtError::Invalid("block_states.palette"));
        }
        let palette = entries.iter().map(read_state).collect::<Result<Vec<_>>>()?;
        let states = decode_palette(state_tag, &palette, SECTION_BLOCKS, 4, "block_states.data")?;
        result.fill(states[0]);
        for (i, state) in states
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, s)| s != states[0])
        {
            let i = i as u32;
            result.set_block(i & 15, i >> 8, (i >> 4) & 15, state);
        }
    }
    if let Some(biome_tag) = tag.get("biomes") {
        let biome_tag = biome_tag.as_compound().ok_or(ChunkNbtError::Invalid("biomes"))?;
        let Some(Tag::List(List::String(entries))) = biome_tag.get("palette") else {
            return Err(ChunkNbtError::Invalid("biomes.palette"));
        };
        if entries.len() > SECTION_BIOMES {
            return Err(ChunkNbtError::Invalid("biomes.palette"));
        }
        let palette = entries
            .iter()
            .map(|name| biome_by_name(name).ok_or_else(|| ChunkNbtError::UnknownBiome(name.clone())))
            .collect::<Result<Vec<_>>>()?;
        let cells = decode_palette(biome_tag, &palette, SECTION_BIOMES, 1, "biomes.data")?;
        result.fill_biome(cells[0]);
        for (i, biome) in cells.iter().copied().enumerate().filter(|&(_, b)| b != cells[0]) {
            let i = i as u32;
            result.set_biome(i & 3, i >> 4, (i >> 2) & 3, biome);
        }
    }
    result.compact();
    Ok(result)
}

fn write_state(state: u16) -> Result<Compound> {
    let state = BlockState(state);
    if !state.is_valid() {
        return Err(ChunkNbtError::Invalid("block state ID"));
    }
    let block = state.block();
    let mut props = Compound::new();
    for prop in block.props() {
        let value = state
            .get(prop.name)
            .ok_or(ChunkNbtError::Invalid("block state property"))?;
        props.insert(prop.name, value);
    }
    let mut out = Compound::new().with("Name", format!("minecraft:{}", block.name));
    if !props.is_empty() {
        out.insert("Properties", props);
    }
    Ok(out)
}

fn pack_palette(values: impl IntoIterator<Item = u16>, minimum: u32) -> (Vec<u16>, Vec<i64>) {
    let mut lookup = BTreeMap::new();
    let mut palette = Vec::new();
    let indices: Vec<_> = values
        .into_iter()
        .map(|v| {
            *lookup.entry(v).or_insert_with(|| {
                let i = palette.len() as u64;
                palette.push(v);
                i
            })
        })
        .collect();
    let mut longs = Vec::new();
    if palette.len() > 1 {
        pack_with(bits(palette.len(), minimum), indices.into_iter(), |word| {
            longs.push(word as i64)
        });
    }
    (palette, longs)
}

fn update_palette(section_tag: &mut Compound, name: &str, palette: List, data: Vec<i64>) {
    let mut holder = section_tag.get_compound(name).cloned().unwrap_or_default();
    holder.insert("palette", palette);
    if data.is_empty() {
        holder.remove("data");
    } else {
        holder.insert("data", Tag::LongArray(data));
    }
    section_tag.insert(name, holder);
}

fn write_section(tag: &mut Compound, section: &Section) -> Result<()> {
    if tag
        .get_compound("block_states")
        .and_then(|entry| entry.get("palette"))
        .is_some_and(|tag| {
            matches!(tag, Tag::List(List::Compound(palette)) if palette.iter().any(|entry| {
                entry.iter().any(|(key, _)| !matches!(key, "Name" | "Properties"))
            }))
        })
    {
        return Err(ChunkNbtError::UnsafeEdit("block palette metadata"));
    }

    let blocks = section.blocks();
    let (states, state_data) = blocks.single().map_or_else(
        || pack_palette((0..SECTION_BLOCKS).map(|i| blocks.get(i)), 4),
        |state| (vec![state], Vec::new()),
    );
    let states = states.into_iter().map(write_state).collect::<Result<Vec<_>>>()?;
    let cells = section.biomes();
    let (biomes, biome_data) = cells.single().map_or_else(
        || pack_palette((0..SECTION_BIOMES).map(|i| cells.get(i)), 1),
        |biome| (vec![biome], Vec::new()),
    );
    let biomes = biomes
        .into_iter()
        .map(|id| {
            BIOMES
                .get(usize::from(id))
                .map(|name| format!("minecraft:{name}"))
                .ok_or(ChunkNbtError::Invalid("biome ID"))
        })
        .collect::<Result<Vec<_>>>()?;
    update_palette(tag, "block_states", List::Compound(states), state_data);
    update_palette(tag, "biomes", List::String(biomes), biome_data);
    Ok(())
}

#[derive(Clone, Debug)]
pub struct ChunkNbt {
    chunk: Arc<Chunk>,
    original: Arc<Compound>,
    name: String,
    dirty: bool,
}

impl ChunkNbt {
    pub fn from_chunk(chunk: Chunk) -> Self {
        Self {
            chunk: Arc::new(chunk),
            original: Arc::new(Compound::new()),
            name: String::new(),
            dirty: true,
        }
    }

    pub fn chunk(&self) -> &Chunk {
        &self.chunk
    }

    /// Shares the current immutable world state without copying chunk sections.
    pub fn snapshot(&self) -> Arc<Chunk> {
        Arc::clone(&self.chunk)
    }

    /// A derived-light snapshot of the same terrain. The caller must validate the terrain
    /// revision before replacing it; derived light does not change the stored Anvil document.
    pub fn apply_light_snapshot(&mut self, chunk: Arc<Chunk>) {
        assert_eq!(self.chunk.pos(), chunk.pos());
        self.chunk = chunk;
    }

    /// Taking a mutable reference marks the saved light and heightmap caches as potentially stale.
    pub fn chunk_mut(&mut self) -> &mut Chunk {
        self.dirty = true;
        Arc::make_mut(&mut self.chunk)
    }

    /// Discards the original NBT template. Callers saving imported chunks should retain it instead.
    pub fn into_chunk(self) -> Chunk {
        Arc::unwrap_or_clone(self.chunk)
    }

    /// Decode a chunk from the Overworld region directory.
    pub fn decode(
        bytes: &[u8],
        expected_pos: ChunkPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
    ) -> Result<Self> {
        Self::decode_in_dimension(
            bytes,
            expected_pos,
            min_y,
            height,
            default_biome,
            Dimension::Overworld,
        )
    }

    /// The containing region directory identifies the dimension; chunk NBT does not carry it.
    /// Use the canonical dimension policy when rebuilding cached light rather than importing it.
    pub fn decode_in_dimension(
        bytes: &[u8],
        expected_pos: ChunkPos,
        min_y: i32,
        height: u32,
        default_biome: u16,
        dimension: Dimension,
    ) -> Result<Self> {
        let (bottom, top) = section_bounds(min_y, height)?;
        if bytes.len() > MAX_NBT_BYTES || BIOMES.get(usize::from(default_biome)).is_none() {
            return Err(ChunkNbtError::Invalid("payload size or default biome"));
        }
        let mut bytes = bytes;
        let (name, original) = read_named(
            &mut bytes,
            ReadLimits {
                max_depth: 64,
                max_bytes: MAX_NBT_BYTES,
            },
        )?;
        if !bytes.is_empty() {
            return Err(ChunkNbtError::Invalid("trailing bytes"));
        }
        let version = int(&original, "DataVersion")?;
        if version != DATA_VERSION {
            return Err(ChunkNbtError::UnsupportedVersion(version));
        }
        if int(&original, "xPos")? != expected_pos.x || int(&original, "zPos")? != expected_pos.z {
            return Err(ChunkNbtError::Invalid("chunk coordinates"));
        }
        if int(&original, "yPos")? != bottom {
            return Err(ChunkNbtError::Invalid("yPos"));
        }
        if !matches!(original.get_str("Status"), Some("minecraft:full" | "full")) {
            return Err(ChunkNbtError::Invalid("Status (only full chunks are supported)"));
        }
        let entries = match original.get("sections") {
            Some(Tag::List(List::Compound(entries))) if entries.len() <= (height / 16 + 2) as usize => {
                entries.as_slice()
            }
            Some(Tag::List(List::End)) => &[],
            _ => return Err(ChunkNbtError::Invalid("sections")),
        };
        let mut chunk = Chunk::new_in_dimension(expected_pos, min_y, height, default_biome, dimension);
        let mut occupied = BTreeMap::new();
        for entry in entries {
            let y = section_y(entry)?;
            if occupied.insert(y, ()).is_some() || y < bottom - 1 || y > top {
                return Err(ChunkNbtError::Invalid("duplicate or out-of-range section Y"));
            }
            if (bottom..top).contains(&y) {
                chunk.sections[(y - bottom) as usize] = read_section(entry, default_biome)?;
            } else if entry.get("block_states").is_some() || entry.get("biomes").is_some() {
                return Err(ChunkNbtError::Invalid("data-bearing section outside dimension"));
            }
        }
        chunk.recalculate_heightmaps();
        // Runtime light uses the core's current approximations, not foreign cached light.
        chunk.recalculate_light();
        Ok(Self {
            chunk: Arc::new(chunk),
            original: Arc::new(original),
            name,
            dirty: false,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if self.dirty {
            let root = self.updated_root()?;
            write_named(&mut bytes, &self.name, &root)?;
        } else {
            write_named(&mut bytes, &self.name, &self.original)?;
        }
        if bytes.len() > MAX_NBT_BYTES {
            return Err(ChunkNbtError::Invalid("oversized encoded payload"));
        }
        Ok(bytes)
    }

    fn updated_root(&self) -> Result<Compound> {
        let chunk = &self.chunk;
        let (bottom, top) = section_bounds(chunk.min_y(), chunk.height())?;
        let mut root = self.original.as_ref().clone();
        for key in ["block_entities", "entities", "block_ticks", "fluid_ticks"] {
            if root
                .get(key)
                .is_some_and(|tag| !matches!(tag, Tag::List(items) if items.is_empty()))
            {
                return Err(ChunkNbtError::UnsafeEdit(key));
            }
        }
        root.insert("DataVersion", DATA_VERSION);
        root.insert("xPos", chunk.pos().x);
        root.insert("zPos", chunk.pos().z);
        root.insert("yPos", bottom);
        root.insert("Status", "minecraft:full");
        for key in ["LastUpdate", "InhabitedTime"] {
            if root.get(key).is_none() {
                root.insert(key, 0_i64);
            }
        }
        root.insert("isLightOn", false);
        let mut entries = BTreeMap::new();
        if let Some(Tag::List(List::Compound(existing))) = root.remove("sections") {
            for mut section in existing {
                section.remove("SkyLight");
                section.remove("BlockLight");
                entries.insert(section_y(&section)?, section);
            }
        }
        for y in bottom..top {
            let entry = entries
                .entry(y)
                .or_insert_with(|| Compound::new().with("Y", y as i8));
            write_section(entry, &chunk.sections[(y - bottom) as usize])?;
        }
        root.insert("sections", List::Compound(entries.into_values().collect()));
        let mut maps = root.get_compound("Heightmaps").cloned().unwrap_or_default();
        let height_bits = bits(chunk.height() as usize + 1, 1);
        for kind in HeightmapKind::ALL {
            let mut data = Vec::new();
            pack_with(
                height_bits,
                chunk.heightmap(kind).iter().copied().map(u64::from),
                |word| data.push(word as i64),
            );
            maps.insert(kind.key(), Tag::LongArray(data));
        }
        root.insert("Heightmaps", maps);
        Ok(root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FlatGenerator, FlatSettings};

    fn flat() -> Chunk {
        FlatGenerator::new(FlatSettings::default(), -64, 384).generate(ChunkPos { x: -33, z: 31 })
    }

    #[test]
    fn reloaded_nether_and_end_follow_the_containing_dimension() {
        let pos = ChunkPos::new(1, -2);
        for (dimension, biome_name, effective_sky) in [
            (Dimension::Nether, "minecraft:nether_wastes", 0),
            (Dimension::End, "minecraft:the_end", 15),
        ] {
            let biome = biome_by_name(biome_name).unwrap();
            let min_y = dimension.min_y();
            let height = dimension.height();
            let chunk = Chunk::new_in_dimension(pos, min_y, height, biome, dimension);
            assert_eq!(chunk.sky_light_at(0, 100, 0), effective_sky);
            let mut document = ChunkNbt::from_chunk(chunk);
            let block = BlockState::parse("minecraft:stone").unwrap();
            document.chunk_mut().set_block(0, 20, 0, block);
            let bytes = document.encode().unwrap();
            let root = parsed(&bytes);
            let Some(Tag::List(List::Compound(sections))) = root.get("sections") else {
                panic!("expected section list");
            };
            assert!(sections.iter().all(|section| section.get("SkyLight").is_none()));

            let restored =
                ChunkNbt::decode_in_dimension(&bytes, pos, min_y, height, biome, dimension).unwrap();
            assert_eq!(restored.chunk().dimension(), dimension);
            assert_eq!(restored.chunk().sky_light_at(0, 100, 0), effective_sky);
            assert_eq!(restored.chunk().block(0, 20, 0), block);
        }
    }

    fn header() -> Compound {
        Compound::new()
            .with("DataVersion", DATA_VERSION)
            .with("Status", "minecraft:full")
            .with("xPos", -33_i32)
            .with("zPos", 31_i32)
            .with("yPos", -4_i32)
    }

    fn serialized(root: &Compound) -> Vec<u8> {
        let mut bytes = Vec::new();
        write_named(&mut bytes, "testRoot", root).unwrap();
        bytes
    }

    fn parsed(bytes: &[u8]) -> Compound {
        let mut bytes = bytes;
        read_named(&mut bytes, ReadLimits::default()).unwrap().1
    }

    fn decode(bytes: &[u8]) -> Result<ChunkNbt> {
        ChunkNbt::decode(
            bytes,
            ChunkPos { x: -33, z: 31 },
            -64,
            384,
            biome_by_name("plains").unwrap(),
        )
    }

    #[test]
    fn flat_round_trip_keeps_negative_pos_nondefault_states_biomes_and_heights() {
        let mut chunk = flat();
        let log = BlockState::parse("oak_log[axis=x]").unwrap();
        let stairs = BlockState::parse("oak_stairs[facing=west,half=top,waterlogged=true]").unwrap();
        let desert = biome_by_name("desert").unwrap();
        chunk.set_block(1, 101, 2, log);
        chunk.set_block(3, -64, 4, stairs);
        chunk.set_biome(5, 120, 6, desert);
        let packed = ChunkNbt::from_chunk(chunk.clone()).encode().unwrap();
        let restored = decode(&packed).unwrap();
        assert_eq!(restored.chunk().block(1, 101, 2), log);
        assert_eq!(restored.chunk().block(3, -64, 4), stairs);
        assert_eq!(restored.chunk().biome(5, 120, 6), desert);
        for kind in HeightmapKind::ALL {
            assert_eq!(restored.chunk().heightmap(kind), chunk.heightmap(kind));
        }
        let root = parsed(&packed);
        assert_eq!(root.get_i64("isLightOn"), Some(0));
        assert_eq!(root.get_i64("xPos"), Some(-33));
        assert_eq!(root.get_i64("zPos"), Some(31));
        let heightmaps = root.get_compound("Heightmaps").unwrap();
        for kind in HeightmapKind::ALL {
            let Some(Tag::LongArray(words)) = heightmaps.get(kind.key()) else {
                panic!("no map {kind:?}")
            };
            assert_eq!(words.len(), 37);
        }
    }

    #[test]
    fn unequal_palettes_use_unspanned_vanilla_longs() {
        // Seventeen indices require five bits, 12 entries per word, 4 padding bits.
        let (palette, longs) = pack_palette((0..SECTION_BLOCKS).map(|i| (i % 17) as u16), 4);
        assert_eq!(longs.len(), 342);
        assert_eq!(palette.len(), 17);
        let tag = Compound::new().with("data", Tag::LongArray(longs));
        let restored = decode_palette(&tag, &palette, SECTION_BLOCKS, 4, "test").unwrap();
        assert_eq!(restored[11..14], [11, 12, 13]);
        assert_eq!(restored[4095], (4095 % 17) as u16);
    }

    #[test]
    fn preserves_opaque_root_section_and_verified_light_until_edited() {
        let root = header()
            .with("foreign_root", "kept")
            .with("isLightOn", true)
            .with(
                "sections",
                List::Compound(vec![
                    Compound::new()
                        .with("Y", -4_i8)
                        .with("foreign_section", 47_i32)
                        .with("SkyLight", Tag::ByteArray(vec![0; 2048])),
                ]),
            );
        let original = serialized(&root);
        let mut data = decode(&original).unwrap();
        assert_eq!(data.encode().unwrap(), original);
        data.chunk_mut()
            .set_block(2, -64, 3, BlockState::default_of("stone").unwrap());
        let edited = parsed(&data.encode().unwrap());
        assert_eq!(edited.get_str("foreign_root"), Some("kept"));
        assert_eq!(edited.get_i64("isLightOn"), Some(0));
        let Some(Tag::List(List::Compound(sections))) = edited.get("sections") else {
            panic!("no sections")
        };
        assert_eq!(sections[0].get_i64("foreign_section"), Some(47));
        assert!(sections[0].get("SkyLight").is_none());
    }

    #[test]
    fn rejects_bad_indices_versions_positions_and_unsafe_edits() {
        let root = header().with("sections", List::End);
        let old = serialized(&root.clone().with("DataVersion", 4189_i32));
        assert!(matches!(
            decode(&old),
            Err(ChunkNbtError::UnsupportedVersion(4189))
        ));
        let misplaced = serialized(&root.clone().with("zPos", 32_i32));
        assert!(matches!(
            decode(&misplaced),
            Err(ChunkNbtError::Invalid("chunk coordinates"))
        ));
        let root = root.with(
            "block_entities",
            List::Compound(vec![Compound::new().with("id", "minecraft:chest")]),
        );
        let mut chunk = decode(&serialized(&root)).unwrap();
        assert!(chunk.encode().is_ok());
        chunk.chunk_mut();
        assert!(matches!(
            chunk.encode(),
            Err(ChunkNbtError::UnsafeEdit("block_entities"))
        ));

        let impossible = Compound::new().with("data", Tag::LongArray(vec![2; 256]));
        assert!(decode_palette(&impossible, &[0, 1], SECTION_BLOCKS, 4, "test").is_err());
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires a raw vanilla 1.21.11 chunk NBT fixture at MC_CHUNK_NBT_VANILLA_FIXTURE (chunk 0,0)"]
fn vanilla_payload_fixture() {
    let path = std::env::var("MC_CHUNK_NBT_VANILLA_FIXTURE").expect("raw chunk NBT fixture");
    let bytes = std::fs::read(path).unwrap();
    let chunk = ChunkNbt::decode(
        &bytes,
        ChunkPos { x: 0, z: 0 },
        -64,
        384,
        biome_by_name("plains").unwrap(),
    )
    .unwrap();
    assert_eq!(chunk.chunk().sections().len(), 24);
    let restored = chunk.encode().unwrap();
    assert_eq!(
        read_named(&mut bytes.as_slice(), ReadLimits::trusted()).unwrap(),
        read_named(&mut restored.as_slice(), ReadLimits::trusted()).unwrap(),
    );
    if let Some(output) = std::env::var_os("MC_CHUNK_NBT_RUST_FIXTURE") {
        let mut sample = Chunk::new(
            ChunkPos { x: 0, z: 0 },
            -64,
            384,
            biome_by_name("plains").unwrap(),
        );
        sample.set_block(1, 101, 2, BlockState::parse("oak_log[axis=x]").unwrap());
        sample.set_biome(5, 120, 6, biome_by_name("desert").unwrap());
        std::fs::write(output, ChunkNbt::from_chunk(sample).encode().unwrap()).unwrap();
    }
}
