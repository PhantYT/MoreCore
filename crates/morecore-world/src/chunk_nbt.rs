//! Named-NBT payloads for full Java 1.21.11 chunks. File sectors and compression belong to Anvil.
//!
//! The original NBT is retained as a template. Editing a chunk recomputes heightmaps and invalidates
//! vanilla's cached light. Local edits may leave supported retained block and source-fluid ticks
//! untouched; their cells and face neighbors remain protected. Other records block all terrain
//! rewrites. Older DataVersions require a separate converter.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    sync::Arc,
};

use morecore_data::{BIOMES, BlockState, biome_by_name, block::block_by_name};
#[cfg(test)]
use morecore_nbt::read_named;
use morecore_nbt::{Compound, List, NbtError, ReadLimits, Tag, read_named_with_duplicates, write_named};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::{BlockPos, ChunkPos, Dimension};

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
            Self::UnsafeEdit(key) => {
                write!(f, "cannot edit a chunk with unsupported {key} records")
            }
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
    if let Some(states) = read_section_blocks(tag)? {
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
    if let Some(cells) = read_section_biomes(tag)? {
        result.fill_biome(cells[0]);
        for (i, biome) in cells.iter().copied().enumerate().filter(|&(_, b)| b != cells[0]) {
            let i = i as u32;
            result.set_biome(i & 3, i >> 4, (i >> 2) & 3, biome);
        }
    }
    result.compact();
    Ok(result)
}

fn read_section_blocks(tag: &Compound) -> Result<Option<Vec<u16>>> {
    let Some(state_tag) = tag.get("block_states") else {
        return Ok(None);
    };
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
    decode_palette(state_tag, &palette, SECTION_BLOCKS, 4, "block_states.data").map(Some)
}

fn read_section_biomes(tag: &Compound) -> Result<Option<Vec<u16>>> {
    let Some(biome_tag) = tag.get("biomes") else {
        return Ok(None);
    };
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
    decode_palette(biome_tag, &palette, SECTION_BIOMES, 1, "biomes.data").map(Some)
}

/// Screen the bounded biome data using the same decoder as a loaded full chunk.
/// This does not decode block palettes or determine overall import eligibility.
pub fn validate_chunk_biome_data(document: &Compound, min_y: i32, height: u32) -> Result<()> {
    validate_chunk_section_data(document, min_y, height, |section| {
        read_section_biomes(section).map(drop)
    })
}

/// Report which of the eight generated Nether sections explicitly contain
/// a valid biome palette. Unlike full chunk decoding, missing data stays
/// missing; this does not change import or fallback behavior.
pub fn explicit_nether_biome_sections(document: &Compound) -> Result<[bool; 8]> {
    let dimension = Dimension::Nether;
    let (bottom, top) = section_bounds(dimension.min_y(), dimension.height())?;
    let mut present = [false; 8];
    for entry in checked_section_entries(document, bottom, top)? {
        let y = section_y(entry)?;
        if let Some(slot) = usize::try_from(y - bottom)
            .ok()
            .and_then(|index| present.get_mut(index))
        {
            *slot = read_section_biomes(entry)?.is_some();
        }
    }
    Ok(present)
}

/// Screen block palettes one bounded section at a time without constructing a chunk.
pub fn validate_chunk_block_data(document: &Compound, min_y: i32, height: u32) -> Result<()> {
    validate_chunk_section_data(document, min_y, height, |section| {
        read_section_blocks(section).map(drop)
    })
}

/// Check the section layout using the same bounds as the full chunk reader.
pub fn validate_chunk_section_layout(document: &Compound, min_y: i32, height: u32) -> Result<()> {
    let (bottom, top) = section_bounds(min_y, height)?;
    checked_section_entries(document, bottom, top).map(|_| ())
}

fn checked_section_entries(document: &Compound, bottom: i32, top: i32) -> Result<&[Compound]> {
    let entries = section_entries(document).map_err(ChunkNbtError::Invalid)?;
    if entries.len() > (top - bottom + 2) as usize {
        return Err(ChunkNbtError::Invalid("sections"));
    }
    let mut occupied = [false; 256];
    for entry in entries {
        let y = section_y(entry)?;
        if y < bottom - 1 || y > top || std::mem::replace(&mut occupied[(y + 128) as usize], true) {
            return Err(ChunkNbtError::Invalid("duplicate or out-of-range section Y"));
        }
        if !(bottom..top).contains(&y)
            && (entry.get("block_states").is_some() || entry.get("biomes").is_some())
        {
            return Err(ChunkNbtError::Invalid("data-bearing section outside dimension"));
        }
    }
    Ok(entries)
}

fn validate_chunk_section_data(
    document: &Compound,
    min_y: i32,
    height: u32,
    validate: impl Fn(&Compound) -> Result<()>,
) -> Result<()> {
    let (bottom, top) = section_bounds(min_y, height)?;
    for entry in checked_section_entries(document, bottom, top)? {
        if (bottom..top).contains(&section_y(entry)?) {
            validate(entry)?;
        }
    }
    Ok(())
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

fn has_opaque_block_palette_metadata(section: &Compound) -> bool {
    section
        .get_compound("block_states")
        .and_then(|entry| entry.get("palette"))
        .is_some_and(|tag| {
            matches!(tag, Tag::List(List::Compound(palette)) if palette.iter().any(|entry| {
                entry.iter().any(|(key, _)| !matches!(key, "Name" | "Properties"))
            }))
        })
}

// SerializableChunkData writes one Short-list per section, including empty
// placeholder lists. Pending Java shape/fluid work can invalidate a terrain
// edit when vanilla later processes the chunk; do not treat it as bookkeeping.
fn active_or_malformed_post_processing(document: &Compound) -> bool {
    match document.get("PostProcessing") {
        None | Some(Tag::List(List::End)) => false,
        Some(Tag::List(List::List(sections))) => {
            sections.len() > 256
                || sections.iter().any(|section| {
                    !matches!(section, List::End)
                        && !matches!(section, List::Short(offsets) if offsets.is_empty())
                })
        }
        Some(_) => true,
    }
}

// Vanilla applies this work when loading converted terrain. Its shape fixes
// and deferred neighbor ticks can invalidate subsequent terrain mutations.
fn active_or_malformed_upgrade_data(document: &Compound) -> bool {
    match document.get("UpgradeData") {
        None => false,
        Some(Tag::Compound(upgrade)) => upgrade.iter().any(|(key, value)| match (key, value) {
            ("Sides", Tag::Byte(0)) => false,
            ("Indices", Tag::Compound(indices)) => !indices.is_empty(),
            ("neighbor_block_ticks" | "neighbor_fluid_ticks", Tag::List(List::End)) => false,
            ("neighbor_block_ticks" | "neighbor_fluid_ticks", Tag::List(List::Compound(ticks))) => {
                !ticks.is_empty()
            }
            _ => true,
        }),
        Some(_) => true,
    }
}

fn known_terrain_edit_blocker(
    document: &Compound,
    sections: &[Compound],
    scoped_block_ticks: bool,
    scoped_fluid_ticks: bool,
) -> Option<&'static str> {
    ["block_entities", "entities", "block_ticks", "fluid_ticks"]
        .into_iter()
        .find(|key| {
            if (scoped_block_ticks && *key == "block_ticks") || (scoped_fluid_ticks && *key == "fluid_ticks")
            {
                return false;
            }
            document
                .get(key)
                .is_some_and(|tag| !matches!(tag, Tag::List(items) if items.is_empty()))
        })
        .or_else(|| active_or_malformed_post_processing(document).then_some("PostProcessing"))
        .or_else(|| active_or_malformed_upgrade_data(document).then_some("UpgradeData"))
        .or_else(|| {
            document
                .get("below_zero_retrogen")
                .is_some()
                .then_some("below_zero_retrogen")
        })
        .or_else(|| match document.get("Heightmaps") {
            None => None,
            Some(Tag::Compound(maps)) => HeightmapKind::ALL.into_iter().find_map(|kind| {
                maps.get(kind.key())
                    .is_some_and(|tag| !matches!(tag, Tag::LongArray(_)))
                    .then_some(kind.key())
            }),
            Some(_) => Some("Heightmaps"),
        })
        .or_else(|| {
            document
                .get("isLightOn")
                .is_some_and(|tag| !matches!(tag, Tag::Byte(_)))
                .then_some("isLightOn")
        })
        .or_else(|| {
            ["SkyLight", "BlockLight"].into_iter().find(|key| {
                sections.iter().any(|section| {
                    section
                        .get(key)
                        .is_some_and(|tag| !matches!(tag, Tag::ByteArray(_)))
                })
            })
        })
        .or_else(|| {
            sections
                .iter()
                .any(has_opaque_block_palette_metadata)
                .then_some("block palette metadata")
        })
}

fn section_entries(document: &Compound) -> std::result::Result<&[Compound], &'static str> {
    match document.get("sections") {
        Some(Tag::List(List::Compound(entries))) => Ok(entries),
        Some(Tag::List(entries)) if entries.is_empty() => Ok(&[]),
        _ => Err("sections"),
    }
}

/// Screen canonical Java 1.21.11 chunk metadata for unrestricted terrain edit blockers.
/// Local block edits may still be possible if this reports retained block or fluid ticks.
/// `Err` means the metadata could not be screened;
/// `Ok(None)` says nothing about terrain validity, chunk status, or importability.
pub fn terrain_edit_blocker(document: &Compound) -> std::result::Result<Option<&'static str>, &'static str> {
    if !matches!(document.get("DataVersion"), Some(Tag::Int(DATA_VERSION))) {
        return Err("DataVersion");
    }
    let sections = section_entries(document)?;
    if sections.len() > 258 {
        return Err("sections");
    }
    let mut occupied = [false; 256];
    for section in sections {
        let y = section_y(section).map_err(|_| "sections.Y")?;
        if std::mem::replace(&mut occupied[(y + 128) as usize], true) {
            return Err("duplicate sections.Y");
        }
        if let Some(states) = section.get("block_states") {
            let states = states.as_compound().ok_or("block_states")?;
            let Some(Tag::List(List::Compound(palette))) = states.get("palette") else {
                return Err("block_states.palette");
            };
            if palette.is_empty() || palette.len() > SECTION_BLOCKS {
                return Err("block_states.palette");
            }
            for state in palette {
                if state.get_str("Name").is_none() {
                    return Err("block_states.palette.Name");
                }
                if let Some(properties) = state.get("Properties") {
                    let properties = properties
                        .as_compound()
                        .ok_or("block_states.palette.Properties")?;
                    if properties.iter().any(|(_, value)| value.as_str().is_none()) {
                        return Err("block_states.palette.Properties");
                    }
                }
            }
        }
    }
    Ok(known_terrain_edit_blocker(document, sections, false, false))
}

fn write_section(tag: &mut Compound, section: &Section) -> Result<()> {
    let blocks = section.blocks();
    // Keep an unchanged section's exact Java state palette. Repacking is
    // necessary only if the cells changed or no stored palette exists.
    let unchanged = read_section_blocks(tag)?.is_some_and(|original| {
        original
            .into_iter()
            .enumerate()
            .all(|(i, value)| blocks.get(i) == value)
    });
    if !unchanged {
        let (states, state_data) = blocks.single().map_or_else(
            || pack_palette((0..SECTION_BLOCKS).map(|i| blocks.get(i)), 4),
            |state| (vec![state], Vec::new()),
        );
        let states = states.into_iter().map(write_state).collect::<Result<Vec<_>>>()?;
        update_palette(tag, "block_states", List::Compound(states), state_data);
    }
    let cells = section.biomes();
    // A block checkpoint does not need to rebuild an unchanged Java biome
    // palette. Keep its exact ordering, unused entries and packed padding.
    if read_section_biomes(tag)?.is_some_and(|original| {
        original
            .into_iter()
            .enumerate()
            .all(|(i, value)| cells.get(i) == value)
    }) {
        return Ok(());
    }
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
    update_palette(tag, "biomes", List::String(biomes), biome_data);
    Ok(())
}

type GatewayExits = BTreeMap<(i32, i32, i32), Option<BlockPos>>;

fn gateway_exits_from_retained(
    chunk: &Chunk,
    document: &Compound,
    retained_duplicate_keys: bool,
) -> Option<Arc<GatewayExits>> {
    if retained_duplicate_keys {
        return None;
    }
    exact_gateway_exits(chunk, document)
}

/// Index trusted links once as the retained document is loaded. A live block check at lookup
/// still prevents an obsolete entity from being used after in-memory terrain changes.
fn exact_gateway_exits(chunk: &Chunk, document: &Compound) -> Option<Arc<GatewayExits>> {
    const BORDER: u32 = 29_999_984;
    if chunk.dimension() != Dimension::End {
        return None;
    }
    let Tag::List(List::Compound(records)) = document.get("block_entities")? else {
        return None;
    };
    if records.len() > chunk.height() as usize * 16 * 16 {
        return None;
    }
    let mut exits = GatewayExits::new();
    let min_y = chunk.min_y();
    let top = min_y + chunk.height() as i32;
    for record in records {
        let (Some(Tag::Int(x)), Some(Tag::Int(y)), Some(Tag::Int(z))) =
            (record.get("x"), record.get("y"), record.get("z"))
        else {
            continue;
        };
        let source = BlockPos::new(*x, *y, *z);
        if source.chunk() != chunk.pos()
            || source.x.unsigned_abs() >= BORDER
            || source.z.unsigned_abs() >= BORDER
            || chunk.block(source.x & 15, source.y, source.z & 15).block().name != "end_gateway"
        {
            continue;
        }
        let exit = || {
            if record.get_str("id") != Some("minecraft:end_gateway")
                || record.get("ExactTeleport") != Some(&Tag::Byte(1))
            {
                return None;
            }
            // Native Java 1.21.11 stores an exact link as three integers in exit_portal.
            let Tag::IntArray(coords) = record.get("exit_portal")? else {
                return None;
            };
            let &[x, y, z] = coords.as_slice() else {
                return None;
            };
            let target = BlockPos::new(x, y, z);
            (target != source
                && x.unsigned_abs() < BORDER
                && z.unsigned_abs() < BORDER
                && y > min_y
                && y < top - 1)
                .then_some(target)
        };
        // Any second record with the exact source position makes that link ambiguous.
        exits
            .entry((*x, *y, *z))
            .and_modify(|previous| *previous = None)
            .or_insert_with(exit);
    }
    (!exits.is_empty()).then(|| Arc::new(exits))
}

const MAX_RETAINED_TICKS: usize = 4096;

#[derive(Clone, Copy)]
enum TickKind {
    Block,
    Fluid,
}

impl TickKind {
    fn key(self) -> &'static str {
        match self {
            Self::Block => "block_ticks",
            Self::Fluid => "fluid_ticks",
        }
    }

    fn matches(self, name: &str, state: BlockState) -> bool {
        let Some(block_id) = name.strip_prefix("minecraft:").and_then(block_by_name) else {
            return false;
        };
        if state.block_id() != block_id {
            return false;
        }
        match self {
            Self::Block => true,
            // Only exact standing lava/water blocks. A waterlogged block, flowing identifier,
            // nonzero level, or stale tick is outside the first supported vanilla subset.
            Self::Fluid => {
                matches!(name, "minecraft:lava" | "minecraft:water") && state.get("level") == Some("0")
            }
        }
    }
}

#[derive(Clone, Debug)]
enum RetainedTicks {
    Empty,
    Scoped(Arc<BTreeSet<[i32; 3]>>),
    Unscoped,
}

impl RetainedTicks {
    fn from_canonical_document(document: &Compound, chunk: &Chunk, kind: TickKind) -> Self {
        let Some(tag) = document.get(kind.key()) else {
            return Self::Empty;
        };
        // Match the existing guard: any empty list is harmless, independent of list element type.
        if matches!(tag, Tag::List(items) if items.is_empty()) {
            return Self::Empty;
        }
        let Tag::List(List::Compound(records)) = tag else {
            return Self::Unscoped;
        };
        if records.len() > MAX_RETAINED_TICKS {
            return Self::Unscoped;
        }
        const BORDER: u32 = 29_999_984;
        let mut positions = BTreeSet::new();
        for record in records {
            if record.len() != 6 {
                return Self::Unscoped;
            }
            let (Ok(x), Ok(y), Ok(z), Ok(priority), Ok(_signed_delay), Some(name)) = (
                int(record, "x"),
                int(record, "y"),
                int(record, "z"),
                int(record, "p"),
                int(record, "t"),
                record.get_str("i"),
            ) else {
                return Self::Unscoped;
            };
            let pos = BlockPos::new(x, y, z);
            if pos.chunk() != chunk.pos()
                || chunk.section_at(y).is_none()
                || x.unsigned_abs() >= BORDER
                || z.unsigned_abs() >= BORDER
                || !(-3..=3).contains(&priority)
                || !kind.matches(name, chunk.block(x, y, z))
            {
                return Self::Unscoped;
            }
            // Stale records are legitimate vanilla data but outside this first editable subset.
            // Keep every original entry; only the internal protection coordinates are deduplicated.
            positions.insert([x, y, z]);
        }
        Self::Scoped(Arc::new(positions))
    }

    fn protects(&self, pos: BlockPos) -> bool {
        match self {
            Self::Empty => false,
            Self::Unscoped => true,
            Self::Scoped(positions) => [
                [0, 0, 0],
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ]
            .into_iter()
            .any(|[dx, dy, dz]| {
                if let (Some(x), Some(y), Some(z)) = (
                    pos.x.checked_add(dx),
                    pos.y.checked_add(dy),
                    pos.z.checked_add(dz),
                ) {
                    positions.contains(&[x, y, z])
                } else {
                    false
                }
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerrainDirty {
    Clean,
    Tracked,
    Unrestricted,
}

#[derive(Clone, Debug)]
pub struct ChunkNbt {
    chunk: Arc<Chunk>,
    original: Arc<Compound>,
    gateway_exits: Option<Arc<GatewayExits>>,
    retained_duplicate_keys: bool,
    terrain_edit_blocker: Option<&'static str>,
    retained_block_ticks: RetainedTicks,
    retained_fluid_ticks: RetainedTicks,
    name: String,
    dirty: TerrainDirty,
}

/// Opaque proof of an exact chest-only transition from one retained NBT template.
pub struct RetainedChestAdoption {
    before: Arc<Compound>,
    after: Arc<Compound>,
    pos: ChunkPos,
    dimension: Dimension,
    min_y: i32,
    height: u32,
}

impl ChunkNbt {
    pub fn from_chunk(chunk: Chunk) -> Self {
        Self {
            chunk: Arc::new(chunk),
            original: Arc::new(Compound::new()),
            gateway_exits: None,
            retained_duplicate_keys: false,
            terrain_edit_blocker: None,
            retained_block_ticks: RetainedTicks::Empty,
            retained_fluid_ticks: RetainedTicks::Empty,
            name: String::new(),
            dirty: TerrainDirty::Tracked,
        }
    }

    pub fn chunk(&self) -> &Chunk {
        &self.chunk
    }

    /// Whether the current terrain still has its unique retained disk template.
    pub fn is_clean_retained_template(&self) -> bool {
        self.dirty == TerrainDirty::Clean && !self.retained_duplicate_keys
    }

    /// Whether the whole document allows unrestricted terrain rewrites.
    /// Use `can_edit_block` for coordinate-scoped edits in chunks with retained ticks.
    #[inline]
    pub fn permits_terrain_edit(&self) -> bool {
        self.terrain_edit_blocker.is_none()
            && matches!(self.retained_block_ticks, RetainedTicks::Empty)
            && matches!(self.retained_fluid_ticks, RetainedTicks::Empty)
    }

    /// Whether retained scheduled ticks block an edit at this world position. Callers may check a
    /// loaded adjacent holder when an edit crosses its face-neighbor radius.
    #[inline]
    pub fn blocks_neighbor_edits(&self, pos: BlockPos) -> bool {
        self.retained_block_ticks.protects(pos) || self.retained_fluid_ticks.protects(pos)
    }

    /// Check that a world position belongs to this holder and is safe to mutate.
    #[inline]
    pub fn can_edit_block(&self, pos: BlockPos) -> bool {
        self.terrain_edit_blocker.is_none()
            && (self.dirty != TerrainDirty::Unrestricted || self.permits_terrain_edit())
            && pos.chunk() == self.chunk.pos()
            && self.chunk.section_at(pos.y).is_some()
            && !self.blocks_neighbor_edits(pos)
    }

    /// Mutate only a checked cell. No-op edits preserve the original document unchanged.
    pub fn edit_block(
        &mut self,
        pos: BlockPos,
        state: BlockState,
        deferred_light: bool,
    ) -> Option<BlockState> {
        if !self.can_edit_block(pos) || !state.is_valid() {
            return None;
        }
        let old = self.chunk.block(pos.x, pos.y, pos.z);
        if old == state {
            return Some(old);
        }
        let chunk = Arc::make_mut(&mut self.chunk);
        let previous = if deferred_light {
            chunk.set_block_deferred_light(pos.x, pos.y, pos.z, state)
        } else {
            chunk.set_block(pos.x, pos.y, pos.z, state)
        }?;
        if self.dirty == TerrainDirty::Clean {
            self.dirty = TerrainDirty::Tracked;
        }
        Some(previous)
    }

    /// Looks up a retained, exact vanilla 1.21.11 End gateway link without modifying its NBT.
    /// The caller still has to verify that the loaded destination is safe to stand in.
    pub fn end_gateway_exit(&self, source: BlockPos) -> Option<BlockPos> {
        let target = (*self
            .gateway_exits
            .as_ref()?
            .get(&(source.x, source.y, source.z))?)?;
        let chunk = self.chunk();
        (chunk.block(source.x & 15, source.y, source.z & 15).block().name == "end_gateway").then_some(target)
    }

    /// Reads one exact, retained vanilla 1.21.11 single chest. This view does not
    /// authorize edits to the chest, its chunk, or any other retained records.
    pub fn retained_plain_chest(&self, pos: BlockPos) -> Option<[Option<ItemStack>; 27]> {
        self.retained_chest_at(pos).map(|(_, slots)| slots)
    }

    fn retained_chest_at(&self, pos: BlockPos) -> Option<(usize, [Option<ItemStack>; 27])> {
        const BORDER: u32 = 29_999_984;
        let chunk = self.chunk();
        let in_chunk = |p: BlockPos| {
            p.chunk() == chunk.pos()
                && p.x.unsigned_abs() < BORDER
                && p.z.unsigned_abs() < BORDER
                && chunk.section_at(p.y).is_some()
        };
        if self.retained_duplicate_keys || !in_chunk(pos) {
            return None;
        }
        let state = chunk.block(pos.x, pos.y, pos.z);
        if !state.is_valid() || state.block().name != "chest" || state.get("type") != Some("single") {
            return None;
        }
        let Tag::List(List::Compound(records)) = self.original.get("block_entities")? else {
            return None;
        };
        if records.len() > chunk.height() as usize * 16 * 16 {
            return None;
        }
        let mut positions = BTreeSet::new();
        let mut selected = None;
        for (index, record) in records.iter().enumerate() {
            let (Some(Tag::Int(x)), Some(Tag::Int(y)), Some(Tag::Int(z))) =
                (record.get("x"), record.get("y"), record.get("z"))
            else {
                return None;
            };
            let record_pos = BlockPos::new(*x, *y, *z);
            if !in_chunk(record_pos)
                || record.get_str("id").is_none_or(str::is_empty)
                || !positions.insert((*x, *y, *z))
            {
                return None;
            }
            if record_pos == pos {
                selected = Some((index, record));
            }
        }
        let (index, record) = selected?;
        crate::chest_nbt::read_plain_chest(record, pos)
            .ok()
            .map(|slots| (index, slots))
    }

    /// Replace only the Items of one retained vanilla single chest on clean terrain.
    /// The expected contents must exactly match. Returns true on a successful replacement
    /// or exact no-op; false leaves the retained document unchanged.
    pub fn replace_retained_plain_chest(
        &mut self,
        pos: BlockPos,
        expected: &[Option<ItemStack>; 27],
        updated: &[Option<ItemStack>; 27],
    ) -> bool {
        if self.dirty != TerrainDirty::Clean {
            return false;
        }
        let Some((index, current)) = self.retained_chest_at(pos) else {
            return false;
        };
        if &current != expected {
            return false;
        }
        if updated == expected {
            return true;
        }
        let Ok(mut canonical) = crate::chest_nbt::write_plain_chest(pos, updated) else {
            return false;
        };
        let Some(items) = canonical.remove("Items") else {
            return false;
        };
        let original = Arc::make_mut(&mut self.original);
        let Some(Tag::List(List::Compound(records))) = original.get_mut("block_entities") else {
            return false;
        };
        let Some(record) = records.get_mut(index) else {
            return false;
        };
        record.insert("Items", items);
        true
    }

    /// Reconstruct and compare the exact clean after-image on a background worker.
    pub fn prepare_retained_chest_adoption(
        &self,
        saved: &Self,
        pos: BlockPos,
        expected: &[Option<ItemStack>; 27],
        updated: &[Option<ItemStack>; 27],
    ) -> Option<RetainedChestAdoption> {
        let chunk = self.chunk();
        let other = saved.chunk();
        if self.dirty != TerrainDirty::Clean
            || saved.dirty != TerrainDirty::Clean
            || chunk.pos() != pos.chunk()
            || other.pos() != chunk.pos()
            || other.dimension() != chunk.dimension()
            || other.min_y() != chunk.min_y()
            || other.height() != chunk.height()
            || expected == updated
            || saved.retained_plain_chest(pos).as_ref() != Some(updated)
        {
            return None;
        }
        let mut candidate = self.clone();
        if !candidate.replace_retained_plain_chest(pos, expected, updated)
            || candidate.encode().ok()? != saved.encode().ok()?
        {
            return None;
        }
        Some(RetainedChestAdoption {
            before: self.original.clone(),
            after: saved.original.clone(),
            pos: chunk.pos(),
            dimension: chunk.dimension(),
            min_y: chunk.min_y(),
            height: chunk.height(),
        })
    }

    /// Apply a worker-validated proof only to the same clean template, keeping live lighting.
    /// The caller can retire the proof on the worker to avoid freeing the old NBT on tick.
    pub fn apply_retained_chest_adoption(&mut self, adoption: &RetainedChestAdoption) -> bool {
        let chunk = self.chunk();
        if self.dirty != TerrainDirty::Clean
            || !Arc::ptr_eq(&self.original, &adoption.before)
            || chunk.pos() != adoption.pos
            || chunk.dimension() != adoption.dimension
            || chunk.min_y() != adoption.min_y
            || chunk.height() != adoption.height
        {
            return false;
        }
        self.original = adoption.after.clone();
        true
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
        self.dirty = TerrainDirty::Unrestricted;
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
        let (name, original, retained_duplicate_keys) = read_named_with_duplicates(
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
        let entries = checked_section_entries(&original, bottom, top)?;
        let mut chunk = Chunk::new_in_dimension(expected_pos, min_y, height, default_biome, dimension);
        for entry in entries {
            let y = section_y(entry)?;
            if (bottom..top).contains(&y) {
                chunk.sections[(y - bottom) as usize] = read_section(entry, default_biome)?;
            }
        }
        chunk.recalculate_heightmaps();
        // Runtime light uses the core's current approximations, not foreign cached light.
        chunk.recalculate_light();
        // The compound view has already collapsed duplicate keys. Keep the
        // terrain readable but never use such a view to authorize a gateway trip.
        let gateway_exits = gateway_exits_from_retained(&chunk, &original, retained_duplicate_keys);
        let retained_block_ticks = RetainedTicks::from_canonical_document(&original, &chunk, TickKind::Block);
        let retained_fluid_ticks = RetainedTicks::from_canonical_document(&original, &chunk, TickKind::Fluid);
        let terrain_edit_blocker = if retained_duplicate_keys {
            // The NBT view uses last-wins values. Rewriting that view would lose
            // the earlier entries, even if an edit is unrelated to those keys.
            Some("duplicate NBT key")
        } else {
            known_terrain_edit_blocker(
                &original,
                entries,
                matches!(retained_block_ticks, RetainedTicks::Scoped(_)),
                matches!(retained_fluid_ticks, RetainedTicks::Scoped(_)),
            )
        };
        Ok(Self {
            chunk: Arc::new(chunk),
            original: Arc::new(original),
            gateway_exits,
            retained_duplicate_keys,
            terrain_edit_blocker,
            retained_block_ticks,
            retained_fluid_ticks,
            name,
            dirty: TerrainDirty::Clean,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        // Even a clean re-encode would collapse duplicate keys in the retained
        // template. Leave the original Anvil record untouched instead.
        if self.retained_duplicate_keys {
            return Err(ChunkNbtError::UnsafeEdit("duplicate NBT key"));
        }
        let mut bytes = Vec::new();
        if self.dirty != TerrainDirty::Clean {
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
        if let Some(key) = self.terrain_edit_blocker {
            return Err(ChunkNbtError::UnsafeEdit(key));
        }
        if self.dirty == TerrainDirty::Unrestricted && !self.permits_terrain_edit() {
            let kind = if matches!(self.retained_block_ticks, RetainedTicks::Empty) {
                TickKind::Fluid
            } else {
                TickKind::Block
            };
            return Err(ChunkNbtError::UnsafeEdit(kind.key()));
        }
        let mut root = self.original.as_ref().clone();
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
    fn retained_chest_is_exact_read_only_and_preserves_opaque_neighbors() {
        use morecore_protocol::packets::play::ItemStack;

        let pos = BlockPos::new(-527, 60, 502);
        let mut chunk = flat();
        let chest = BlockState::parse("chest[facing=west,type=single]").unwrap();
        chunk.set_block(pos.x, pos.y, pos.z, chest);
        let base = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap());
        let mut slots = [None; 27];
        slots[26] = Some(ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 9));
        let record = crate::chest_nbt::write_plain_chest(pos, &slots).unwrap();
        let opaque = Compound::new()
            .with("id", "example:unknown_entity")
            .with("x", pos.x + 1)
            .with("y", pos.y)
            .with("z", pos.z)
            .with("FutureRecord", Tag::LongArray(vec![10, 30]));
        let fixture = |entities: List| {
            let bytes = serialized(&base.clone().with("block_entities", entities));
            let doc = decode(&bytes).unwrap();
            assert_eq!(doc.encode().unwrap(), bytes);
            doc
        };
        let mut doc = fixture(List::Compound(vec![record.clone(), opaque.clone()]));
        assert_eq!(doc.retained_plain_chest(pos), Some(slots));
        assert_eq!(
            doc.retained_plain_chest(BlockPos::new(pos.x + 16, pos.y, pos.z)),
            None
        );
        assert!(doc.edit_block(pos, BlockState::AIR, false).is_none());
        assert!(!doc.permits_terrain_edit());
        assert!(!doc.can_edit_block(pos));
        doc.chunk_mut()
            .set_block(pos.x, pos.y, pos.z, chest.with("type", "left").unwrap());
        assert_eq!(doc.retained_plain_chest(pos), None);
        assert!(matches!(
            doc.encode(),
            Err(ChunkNbtError::UnsafeEdit("block_entities"))
        ));

        let rejected = [
            List::Compound(vec![record.clone().with("id", "minecraft:trapped_chest")]),
            List::Compound(vec![record.clone().with("x", pos.x + 16)]),
            List::Compound(vec![record.clone().with("x", i64::from(pos.x))]),
            List::Compound(vec![
                record
                    .clone()
                    .with("LootTable", "minecraft:chests/simple_dungeon"),
            ]),
            List::Compound(vec![record.clone(), record.clone()]),
            List::Compound(vec![record.clone(), opaque.clone().with("y", 1_i8)]),
            List::Compound(vec![record, opaque.clone(), opaque]),
            List::Int(vec![42]),
            List::End,
        ];
        for list in rejected {
            assert_eq!(fixture(list).retained_plain_chest(pos), None);
        }
    }

    #[test]
    fn retained_chest_replacement_preserves_everything_but_one_items_list() {
        let pos = BlockPos::new(-527, 60, 502);
        let mut chunk = flat();
        let state = BlockState::parse("chest[facing=west,type=single]").unwrap();
        chunk.set_block(pos.x, pos.y, pos.z, state);
        let mut expected = [None; 27];
        let stone = morecore_data::item_by_name("stone").unwrap();
        expected[26] = Some(ItemStack::new(stone, 9));
        let mut updated = expected;
        updated[26] = Some(ItemStack::new(stone, 7));
        let neighboring = Compound::new()
            .with("id", "example:unknown_entity")
            .with("x", pos.x + 1)
            .with("y", pos.y)
            .with("z", pos.z)
            .with("FutureRecord", Tag::LongArray(vec![10, 30]));
        let original_record = crate::chest_nbt::write_plain_chest(pos, &expected).unwrap();
        let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap())
            .with("SomeFutureChunkField", "unchanged")
            .with(
                "block_entities",
                List::Compound(vec![neighboring.clone(), original_record.clone()]),
            );
        let bytes = serialized(&root);
        let mut doc = decode(&bytes).unwrap();
        let copy = doc.clone();
        let old_terrain = doc.snapshot();
        assert!(!doc.replace_retained_plain_chest(pos, &updated, &expected));
        let mut invalid = updated;
        invalid[0] = Some(ItemStack::new(stone, 65));
        assert!(!doc.replace_retained_plain_chest(pos, &expected, &invalid));
        assert!(doc.replace_retained_plain_chest(pos, &expected, &expected));
        assert_eq!(doc.encode().unwrap(), bytes);
        assert!(Arc::ptr_eq(&doc.original, &copy.original));

        assert!(doc.replace_retained_plain_chest(pos, &expected, &updated));
        assert!(Arc::ptr_eq(&doc.chunk, &old_terrain));
        assert_eq!(copy.encode().unwrap(), bytes);
        let encoded = doc.encode().unwrap();
        let new_items = crate::chest_nbt::write_plain_chest(pos, &updated)
            .unwrap()
            .remove("Items")
            .unwrap();
        let expected_root = root.with(
            "block_entities",
            List::Compound(vec![neighboring, original_record.with("Items", new_items)]),
        );
        assert_eq!(parsed(&encoded), expected_root);
        let mut reloaded = decode(&encoded).unwrap();
        assert_eq!(reloaded.retained_plain_chest(pos), Some(updated));
        assert_eq!(reloaded.chunk().block(pos.x, pos.y, pos.z), state);
        assert!(!reloaded.permits_terrain_edit());
        assert!(!reloaded.can_edit_block(pos));
        reloaded.chunk_mut();
        assert!(!reloaded.replace_retained_plain_chest(pos, &updated, &updated));
    }

    #[test]
    fn duplicate_opaque_keys_leave_terrain_readable_but_prevent_edit_and_reencode() {
        let pos = BlockPos::new(-527, 60, 502);
        let mut chunk = flat();
        let state = BlockState::parse("stone").unwrap();
        chunk.set_block(pos.x, pos.y, pos.z, state);
        let mut raw = ChunkNbt::from_chunk(chunk).encode().unwrap();
        // Insert two benign test tags before TAG_End. Compound::insert cannot
        // create repeated keys because that would replace the earlier value.
        assert_eq!(raw.pop(), Some(0));
        raw.extend_from_slice(b"\x03\x00\x04Test\x00\x00\x00\x01\x03\x00\x04Test\x00\x00\x00\x02\x00");
        let mut doc = decode(&raw).unwrap();
        assert_eq!(doc.chunk().block(pos.x, pos.y, pos.z), state);
        assert!(!doc.permits_terrain_edit());
        assert!(!doc.can_edit_block(pos));
        assert_eq!(doc.edit_block(pos, BlockState::AIR, false), None);
        assert!(matches!(
            doc.encode(),
            Err(ChunkNbtError::UnsafeEdit("duplicate NBT key"))
        ));
    }

    #[test]
    fn retained_chest_rejects_duplicate_raw_item_compound_keys() {
        use morecore_protocol::packets::play::ItemStack;

        let pos = BlockPos::new(-527, 60, 502);
        let mut chunk = flat();
        let chest = BlockState::parse("chest[facing=west,type=single]").unwrap();
        chunk.set_block(pos.x, pos.y, pos.z, chest);
        let mut slots = [None; 27];
        slots[26] = Some(ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 9));
        let record = crate::chest_nbt::write_plain_chest(pos, &slots).unwrap();
        let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap())
            .with("block_entities", List::Compound(vec![record]));
        let clean = serialized(&root);
        assert_eq!(decode(&clean).unwrap().retained_plain_chest(pos), Some(slots));

        // Insert an additional raw Int count immediately before the existing one.
        // Compound::insert would instead replace, so construct the wire fixture here.
        let original = b"\x03\x00\x05count\x00\x00\x00\x09";
        let duplicate = b"\x03\x00\x05count\x00\x00\x00\x01";
        let at = clean
            .windows(original.len())
            .position(|bytes| bytes == original)
            .unwrap();
        let mut malformed = clean;
        malformed.splice(at..at, duplicate.iter().copied());
        assert_eq!(parsed(&malformed), root);
        let retained = decode(&malformed).unwrap();
        assert_eq!(retained.chunk().block(pos.x, pos.y, pos.z), chest);
        assert_eq!(retained.retained_plain_chest(pos), None);
        assert!(!retained.permits_terrain_edit());
    }

    #[test]
    fn explicit_nether_biomes_distinguish_missing_and_upper_sections() {
        let palette = || {
            Compound::new().with(
                "palette",
                Tag::List(List::String(vec!["minecraft:nether_wastes".into()])),
            )
        };
        let section = |y: i8| Compound::new().with("Y", Tag::Byte(y));
        let with_palette = |y| section(y).with("biomes", palette());
        let root = |sections| Compound::new().with("sections", Tag::List(List::Compound(sections)));
        let mut complete: Vec<_> = (0..8).rev().map(with_palette).collect();
        complete.push(section(8).with("biomes", Tag::Byte(1)));
        assert_eq!(
            explicit_nether_biome_sections(&root(complete.clone())).unwrap(),
            [true; 8]
        );

        complete[4] = section(3);
        let mut expected = [true; 8];
        expected[3] = false;
        assert_eq!(
            explicit_nether_biome_sections(&root(complete.clone())).unwrap(),
            expected
        );

        complete.remove(4);
        assert_eq!(
            explicit_nether_biome_sections(&root(complete.clone())).unwrap(),
            expected
        );
        complete.push(section(3).with("biomes", Tag::Byte(1)));
        assert!(explicit_nether_biome_sections(&root(complete)).is_err());

        let outside = root(vec![with_palette(16)]);
        assert!(explicit_nether_biome_sections(&outside).is_err());
    }

    #[test]
    fn exact_end_gateway_uses_only_valid_retained_nbt_for_its_live_cell() {
        let dimension = Dimension::End;
        let source = BlockPos::new(-527, 60, 502);
        let target = BlockPos::new(1_200, 80, -1_000);
        let biome = biome_by_name("the_end").unwrap();
        let mut chunk = Chunk::new_in_dimension(
            source.chunk(),
            dimension.min_y(),
            dimension.height(),
            biome,
            dimension,
        );
        chunk.set_block(
            source.x & 15,
            source.y,
            source.z & 15,
            BlockState::parse("end_gateway").unwrap(),
        );
        let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap());
        let valid = Compound::new()
            .with("id", "minecraft:end_gateway")
            .with("x", source.x)
            .with("y", source.y)
            .with("z", source.z)
            .with("ExactTeleport", 1_i8)
            .with("exit_portal", Tag::IntArray(vec![target.x, target.y, target.z]))
            .with("unrelated_future_field", "unmodified");
        let fixture = |records: Vec<Compound>| {
            let bytes = serialized(&root.clone().with("block_entities", List::Compound(records)));
            let doc = ChunkNbt::decode_in_dimension(
                &bytes,
                source.chunk(),
                dimension.min_y(),
                dimension.height(),
                biome,
                dimension,
            )
            .unwrap();
            assert_eq!(doc.encode().unwrap(), bytes);
            doc
        };
        let mut doc = fixture(vec![valid.clone()]);
        assert_eq!(doc.end_gateway_exit(source), Some(target));
        assert_eq!(
            doc.end_gateway_exit(source.relative(morecore_types::Direction::East)),
            None
        );
        doc.chunk_mut()
            .set_block(source.x & 15, source.y, source.z & 15, BlockState::AIR);
        assert_eq!(doc.end_gateway_exit(source), None);
        assert!(matches!(
            doc.encode(),
            Err(ChunkNbtError::UnsafeEdit("block_entities"))
        ));

        let invalid = [
            valid.clone().with("id", "minecraft:end_portal"),
            valid.clone().with("x", source.x + 16),
            valid.clone().with("y", i64::from(source.y)),
            valid.clone().with("ExactTeleport", 0_i8),
            valid.clone().with("ExactTeleport", 2_i8),
            valid.clone().with("ExactTeleport", 1_i32),
            valid
                .clone()
                .with("exit_portal", List::Int(vec![target.x, target.y, target.z])),
            valid
                .clone()
                .with("exit_portal", Tag::IntArray(vec![target.x, target.y])),
            valid
                .clone()
                .with("exit_portal", Tag::IntArray(vec![i32::MIN, 80, 0])),
            valid.clone().with("exit_portal", Tag::IntArray(vec![0, 0, 0])),
            valid.clone().with("exit_portal", Tag::IntArray(vec![0, 255, 0])),
            valid
                .clone()
                .with("exit_portal", Tag::IntArray(vec![source.x, source.y, source.z])),
        ];
        for entry in invalid {
            assert_eq!(fixture(vec![entry]).end_gateway_exit(source), None);
        }
        assert_eq!(fixture(vec![valid.clone(), valid]).end_gateway_exit(source), None);
    }

    #[test]
    fn ambiguous_retained_end_gateway_stays_readable_but_has_no_travel_link() {
        let dimension = Dimension::End;
        let source = BlockPos::new(-527, 60, 502);
        let target = BlockPos::new(1_200, 80, -1_000);
        let biome = biome_by_name("the_end").unwrap();
        let mut chunk = Chunk::new_in_dimension(
            source.chunk(),
            dimension.min_y(),
            dimension.height(),
            biome,
            dimension,
        );
        let gateway = BlockState::parse("end_gateway").unwrap();
        chunk.set_block(source.x & 15, source.y, source.z & 15, gateway);
        let record = |destination: BlockPos| {
            Compound::new()
                .with("id", "minecraft:end_gateway")
                .with("x", source.x)
                .with("y", source.y)
                .with("z", source.z)
                .with("ExactTeleport", 1_i8)
                .with(
                    "exit_portal",
                    Tag::IntArray(vec![destination.x, destination.y, destination.z]),
                )
        };
        let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap())
            .with("block_entities", List::Compound(vec![record(source)]));
        let other = Compound::new().with("block_entities", List::Compound(vec![record(target)]));
        let mut raw = serialized(&root);
        assert_eq!(raw.pop(), Some(0));
        let mut fragment = Vec::new();
        write_named(&mut fragment, "", &other).unwrap();
        raw.extend_from_slice(&fragment[3..]); // append the named entry and root terminator.

        let doc = ChunkNbt::decode_in_dimension(
            &raw,
            source.chunk(),
            dimension.min_y(),
            dimension.height(),
            biome,
            dimension,
        )
        .unwrap();
        assert_eq!(doc.chunk().block(source.x & 15, source.y, source.z & 15), gateway);
        assert_eq!(doc.end_gateway_exit(source), None);
        assert!(matches!(
            doc.encode(),
            Err(ChunkNbtError::UnsafeEdit("duplicate NBT key"))
        ));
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
                        .with("SkyLight", Tag::ByteArray(vec![0; 2048]))
                        .with("BlockLight", Tag::ByteArray(vec![0; 2048])),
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
        assert!(sections[0].get("BlockLight").is_none());
    }

    #[test]
    fn retained_heightmaps_never_replace_an_opaque_container_on_edit() {
        let source = parsed(&ChunkNbt::from_chunk(flat()).encode().unwrap());
        let pos = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        let opaque = Tag::LongArray(vec![i64::MIN + 7, 42]);
        let root = source.clone().with("Heightmaps", opaque.clone());
        let original = serialized(&root);
        let mut guarded = decode(&original).unwrap();
        assert_eq!(terrain_edit_blocker(&root), Ok(Some("Heightmaps")));
        assert!(!guarded.can_edit_block(pos));
        assert_eq!(guarded.edit_block(pos, stone, true), None);
        assert_eq!(guarded.encode().unwrap(), original);
        guarded.chunk_mut().set_block(pos.x, pos.y, pos.z, stone).unwrap();
        assert!(matches!(
            guarded.encode(),
            Err(ChunkNbtError::UnsafeEdit("Heightmaps"))
        ));

        let maps = source
            .get_compound("Heightmaps")
            .unwrap()
            .clone()
            .with("foreign_map", opaque.clone());
        let root = source.with("Heightmaps", maps);
        assert_eq!(terrain_edit_blocker(&root), Ok(None));
        let mut allowed = decode(&serialized(&root)).unwrap();
        assert!(allowed.edit_block(pos, stone, true).is_some());
        let changed = allowed.encode().unwrap();
        let rewritten = parsed(&changed);
        let maps = rewritten.get_compound("Heightmaps").unwrap();
        assert_eq!(maps.get("foreign_map"), Some(&opaque));
        assert_eq!(
            decode(&changed).unwrap().chunk().block(pos.x, pos.y, pos.z),
            stone
        );
    }

    #[test]
    fn recognized_heightmap_members_never_overwrite_an_opaque_value() {
        let source = parsed(&ChunkNbt::from_chunk(flat()).encode().unwrap());
        let pos = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        for kind in HeightmapKind::ALL {
            let mut maps = source.get_compound("Heightmaps").unwrap().clone();
            maps.insert(kind.key(), Compound::new().with("opaque", i64::MAX));
            let root = source.clone().with("Heightmaps", maps);
            let original = serialized(&root);
            let mut guarded = decode(&original).unwrap();
            assert_eq!(terrain_edit_blocker(&root), Ok(Some(kind.key())));
            assert_eq!(guarded.edit_block(pos, stone, true), None);
            assert_eq!(guarded.encode().unwrap(), original);
            guarded.chunk_mut().set_block(pos.x, pos.y, pos.z, stone).unwrap();
            assert!(matches!(guarded.encode(), Err(ChunkNbtError::UnsafeEdit(key)) if key == kind.key()));
        }

        // Heightmaps are cached. Missing or stale but correctly typed vanilla
        // maps may be rebuilt, and opaque unmodeled names remain untouched.
        let mut maps = Compound::new();
        maps.insert(HeightmapKind::ALL[0].key(), Tag::LongArray(Vec::new()));
        maps.insert("foreign_map", 17_i64);
        let root = source.with("Heightmaps", maps);
        assert_eq!(terrain_edit_blocker(&root), Ok(None));
        let mut allowed = decode(&serialized(&root)).unwrap();
        assert!(allowed.edit_block(pos, stone, true).is_some());
        let edited = parsed(&allowed.encode().unwrap());
        let maps = edited.get_compound("Heightmaps").unwrap();
        assert_eq!(maps.get_i64("foreign_map"), Some(17));
        for kind in HeightmapKind::ALL {
            assert!(matches!(maps.get(kind.key()), Some(Tag::LongArray(words)) if words.len() == 37));
        }
    }

    #[test]
    fn block_checkpoint_preserves_exact_unmodified_biome_palette() {
        let pos = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        let cherry = biome_by_name("cherry_grove").unwrap();
        let stored = Compound::new()
            .with(
                "palette",
                List::String(vec![
                    "minecraft:desert".into(),
                    "minecraft:plains".into(),
                    "minecraft:forest".into(),
                ]),
            )
            // All cells are plains (index 1); desert and forest are legal but unused.
            .with(
                "data",
                Tag::LongArray(vec![0x5555_5555_5555_5555, 0x5555_5555_5555_5555]),
            )
            .with("foreign", i64::MAX);
        let root = header().with(
            "sections",
            List::Compound(vec![
                Compound::new().with("Y", 5_i8).with("biomes", stored.clone()),
            ]),
        );
        let original = serialized(&root);
        let mut document = decode(&original).unwrap();
        assert_eq!(document.encode().unwrap(), original);
        assert!(document.edit_block(pos, stone, true).is_some());
        let edited = document.encode().unwrap();
        let edited_biomes = |bytes: &[u8]| {
            let root = parsed(bytes);
            section_entries(&root)
                .unwrap()
                .iter()
                .find(|section| section_y(section).unwrap() == 5)
                .unwrap()
                .get_compound("biomes")
                .unwrap()
                .clone()
        };
        assert_eq!(edited_biomes(&edited), stored);
        let mut reopened = decode(&edited).unwrap();
        assert_eq!(reopened.chunk().block(pos.x, pos.y, pos.z), stone);
        reopened.chunk_mut().set_biome(pos.x, pos.y, pos.z, cherry);
        let changed = reopened.encode().unwrap();
        assert_ne!(edited_biomes(&changed), stored);
        assert_eq!(edited_biomes(&changed).get_i64("foreign"), Some(i64::MAX));
        assert_eq!(
            decode(&changed).unwrap().chunk().biome(pos.x, pos.y, pos.z),
            cherry
        );
    }

    #[test]
    fn block_checkpoint_preserves_exact_unmodified_block_palette() {
        let pos = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        let stored = Compound::new()
            .with(
                "palette",
                List::Compound(
                    ["minecraft:stone", "minecraft:air", "minecraft:dirt"]
                        .into_iter()
                        .map(|name| Compound::new().with("Name", name))
                        .collect(),
                ),
            )
            // Every cell selects air at index 1; stone and dirt are unused.
            .with(
                "data",
                Tag::LongArray(vec![0x1111_1111_1111_1111; SECTION_BLOCKS / 16]),
            )
            .with("foreign", i64::MAX);
        let root = header().with(
            "sections",
            List::Compound(
                [5_i8, 6_i8]
                    .into_iter()
                    .map(|y| Compound::new().with("Y", y).with("block_states", stored.clone()))
                    .collect(),
            ),
        );
        let original = serialized(&root);
        let mut document = decode(&original).unwrap();
        assert_eq!(document.encode().unwrap(), original);
        assert!(document.edit_block(pos, stone, true).is_some());
        let edited = document.encode().unwrap();
        let output = parsed(&edited);
        let entries = section_entries(&output).unwrap();
        let palette = |y| {
            entries
                .iter()
                .find(|entry| section_y(entry).unwrap() == y)
                .unwrap()
                .get_compound("block_states")
                .unwrap()
        };
        assert_eq!(palette(6), &stored);
        assert_ne!(palette(5), &stored);
        assert_eq!(palette(5).get_i64("foreign"), Some(i64::MAX));
        let reopened = decode(&edited).unwrap();
        assert_eq!(reopened.chunk().block(pos.x, pos.y, pos.z), stone);
        assert_eq!(reopened.chunk().block(pos.x, 96, pos.z), BlockState::AIR);
    }

    #[test]
    fn terrain_checkpoint_never_discards_opaque_light_fields() {
        let pos = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        let opaque = Compound::new().with("value", i64::MAX);
        let flag = header()
            .with("sections", List::End)
            .with("isLightOn", opaque.clone());
        let section = |y: i8, field| {
            header().with(
                "sections",
                List::Compound(vec![Compound::new().with("Y", y).with(field, opaque.clone())]),
            )
        };
        for (root, field) in [
            (flag, "isLightOn"),
            (section(20, "SkyLight"), "SkyLight"),
            (section(5, "BlockLight"), "BlockLight"),
        ] {
            let bytes = serialized(&root);
            let mut document = decode(&bytes).unwrap();
            assert_eq!(terrain_edit_blocker(&root), Ok(Some(field)));
            assert_eq!(document.edit_block(pos, stone, true), None);
            assert_eq!(document.encode().unwrap(), bytes);
            document
                .chunk_mut()
                .set_block(pos.x, pos.y, pos.z, stone)
                .unwrap();
            assert!(matches!(document.encode(), Err(ChunkNbtError::UnsafeEdit(key)) if key == field));
        }
    }

    #[test]
    fn lightweight_palette_checks_require_the_same_layout_as_full_terrain() {
        let section = |y| Compound::new().with("Y", y);
        let document = |entries| header().with("sections", List::Compound(entries));
        for root in [
            document(vec![section(0_i8), section(0_i8)]),
            document(vec![section(21_i8)]),
            document(vec![section(20_i8).with("biomes", Compound::new())]),
        ] {
            assert!(validate_chunk_section_layout(&root, -64, 384).is_err());
            assert!(validate_chunk_block_data(&root, -64, 384).is_err());
            assert!(validate_chunk_biome_data(&root, -64, 384).is_err());
        }
        let root = document(vec![section(-5_i8), section(0_i8), section(20_i8)]);
        assert!(validate_chunk_block_data(&root, -64, 384).is_ok());
        assert!(validate_chunk_biome_data(&root, -64, 384).is_ok());
    }

    #[test]
    fn empty_typed_section_lists_keep_exact_bytes_and_allow_a_real_edit() {
        let pos = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        for list in [
            List::End,
            List::Int(vec![]),
            List::String(vec![]),
            List::Compound(vec![]),
        ] {
            let root = header().with("sections", list.clone());
            assert!(validate_chunk_section_layout(&root, -64, 384).is_ok());
            assert_eq!(terrain_edit_blocker(&root), Ok(None));
            let original = serialized(&root);
            assert_eq!(parsed(&original).get("sections"), Some(&Tag::List(list)));
            let mut document = decode(&original).unwrap();
            assert_eq!(document.encode().unwrap(), original);
            assert!(document.edit_block(pos, stone, true).is_some());
            let reopened = decode(&document.encode().unwrap()).unwrap();
            assert_eq!(reopened.chunk().block(pos.x, pos.y, pos.z), stone);
        }

        let malformed = header().with("sections", List::Int(vec![0]));
        assert!(validate_chunk_section_layout(&malformed, -64, 384).is_err());
        assert_eq!(terrain_edit_blocker(&malformed), Err("sections"));
        assert!(decode(&serialized(&malformed)).is_err());
    }

    fn block_tick_fixture() -> (Compound, Compound, BlockPos) {
        let mut chunk = flat();
        let pos = BlockPos::new(-33 * 16, 68, 31 * 16);
        let leaves = BlockState::parse("oak_leaves[distance=3,persistent=true]").unwrap();
        chunk.set_block(pos.x, pos.y, pos.z, leaves).unwrap();
        let source = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap());
        let tick = Compound::new()
            .with("i", "minecraft:oak_leaves")
            .with("p", -3_i32)
            .with("t", -18_i32)
            .with("x", pos.x)
            .with("y", pos.y)
            .with("z", pos.z);
        (source, tick, pos)
    }

    #[test]
    fn scoped_block_ticks_protect_only_the_cell_and_face_neighbors_and_round_trip() {
        let (source, tick, pos) = block_tick_fixture();
        let ticks = List::Compound(vec![tick.clone(), tick.with("t", 2_i32)]);
        let bytes = serialized(&source.with("block_ticks", ticks.clone()));
        let mut scoped = decode(&bytes).unwrap();
        assert!(!scoped.permits_terrain_edit());
        let stone = BlockState::default_of("stone").unwrap();
        for [dx, dy, dz] in [
            [0, 0, 0],
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ] {
            let neighbor = pos.offset(dx, dy, dz);
            assert!(scoped.blocks_neighbor_edits(neighbor));
            assert!(!scoped.can_edit_block(neighbor));
            assert_eq!(scoped.edit_block(neighbor, stone, true), None);
        }
        let diagonal = pos.offset(1, 0, 1);
        assert!(scoped.can_edit_block(diagonal));
        assert_eq!(
            scoped.edit_block(diagonal, BlockState::AIR, true),
            Some(BlockState::AIR)
        );
        assert_eq!(scoped.encode().unwrap(), bytes);
        assert_eq!(scoped.edit_block(diagonal, stone, false), Some(BlockState::AIR));
        let changed = scoped.encode().unwrap();
        assert_eq!(parsed(&changed).get("block_ticks"), Some(&Tag::List(ticks)));
        let restored = decode(&changed).unwrap();
        assert_eq!(restored.chunk().block(diagonal.x, diagonal.y, diagonal.z), stone);
        assert!(restored.can_edit_block(diagonal));
        assert!(!restored.can_edit_block(pos));
        scoped.chunk_mut().set_block(pos.x, pos.y, pos.z, stone);
        assert!(matches!(
            scoped.encode(),
            Err(ChunkNbtError::UnsafeEdit("block_ticks"))
        ));
    }

    #[test]
    fn stale_malformed_and_other_tick_records_remain_entirely_read_only() {
        let (source, tick, pos) = block_tick_fixture();
        let valid = List::Compound(vec![tick.clone()]);
        let bad_records = [
            List::Compound(vec![tick.clone().with("i", "minecraft:stone")]), // legitimate stale tick, unsupported
            List::Compound(vec![tick.clone().with("i", "minecraft:unknown_block")]),
            List::Compound(vec![tick.clone().with("p", 4_i32)]),
            List::Compound(vec![tick.clone().with("t", -18_i8)]),
            List::Compound(vec![tick.clone().with("x", pos.x - 1)]),
            List::Compound(vec![tick.clone().with("y", -65_i32)]),
            List::Compound(vec![tick.clone().with("foreign", 1_i32)]),
            List::Compound(vec![tick; MAX_RETAINED_TICKS + 1]),
        ];
        for id in bad_records
            .into_iter()
            .map(|list| source.clone().with("block_ticks", list))
            .chain(
                ["fluid_ticks", "block_entities", "entities"]
                    .into_iter()
                    .map(|key| {
                        source
                            .clone()
                            .with("block_ticks", valid.clone())
                            .with(key, valid.clone())
                    }),
            )
        {
            let bytes = serialized(&id);
            let mut document = decode(&bytes).unwrap();
            let remote = pos.offset(5, 0, 5);
            assert!(!document.can_edit_block(remote));
            assert_eq!(document.edit_block(remote, BlockState::AIR, true), None);
            assert_eq!(document.encode().unwrap(), bytes);
        }
    }

    #[test]
    fn retained_source_fluid_ticks_round_trip_and_protect_face_neighbors() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let lava = BlockState::parse("lava[level=0]").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let mut chunk = flat();
        let base = BlockPos::new(-33 * 16, 68, 31 * 16);
        let other = base.offset(5, 0, 5);
        let scheduled = [(base, water, "minecraft:water"), (other, lava, "minecraft:lava")];
        let mut records = Vec::new();
        for (pos, state, id) in scheduled {
            chunk.set_block(pos.x, pos.y, pos.z, state).unwrap();
            records.push(
                Compound::new()
                    .with("i", id)
                    .with("p", 0_i32)
                    .with("t", -18_i32)
                    .with("x", pos.x)
                    .with("y", pos.y)
                    .with("z", pos.z),
            );
        }
        let ticks = List::Compound(records);
        let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap()).with("fluid_ticks", ticks.clone());
        let bytes = serialized(&root);
        let mut scoped = decode(&bytes).unwrap();
        assert!(!scoped.permits_terrain_edit());
        assert_eq!(terrain_edit_blocker(&root), Ok(Some("fluid_ticks")));
        for (pos, _, _) in scheduled {
            for [dx, dy, dz] in [
                [0, 0, 0],
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ] {
                let at = pos.offset(dx, dy, dz);
                assert!(scoped.blocks_neighbor_edits(at));
                assert!(!scoped.can_edit_block(at));
                assert_eq!(scoped.edit_block(at, stone, true), None);
            }
        }
        assert_eq!(scoped.encode().unwrap(), bytes);
        let diagonal = base.offset(1, 0, 1);
        assert!(scoped.can_edit_block(diagonal));
        assert_eq!(scoped.edit_block(diagonal, stone, true), Some(BlockState::AIR));
        let changed = scoped.encode().unwrap();
        assert_eq!(parsed(&changed).get("fluid_ticks"), Some(&Tag::List(ticks)));
        let reopened = decode(&changed).unwrap();
        assert_eq!(reopened.chunk().block(diagonal.x, diagonal.y, diagonal.z), stone);
        assert!(!reopened.can_edit_block(base));
        assert!(reopened.can_edit_block(diagonal));

        scoped.chunk_mut().set_block(base.x, base.y, base.z, stone);
        assert!(matches!(
            scoped.encode(),
            Err(ChunkNbtError::UnsafeEdit("fluid_ticks"))
        ));
    }

    #[test]
    fn flowing_ambiguous_stale_or_malformed_fluid_ticks_remain_read_only() {
        let at = BlockPos::new(-33 * 16, 68, 31 * 16);
        for (block, name, delay) in [
            ("lava[level=8]", "minecraft:flowing_lava", Tag::Int(4)),
            ("lava[level=1]", "minecraft:lava", Tag::Int(4)),
            ("lava[level=0]", "minecraft:flowing_lava", Tag::Int(4)),
            ("water[level=3]", "minecraft:flowing_water", Tag::Int(4)),
            ("water[level=0]", "minecraft:lava", Tag::Int(4)),
            ("water[level=0]", "unknown:water", Tag::Int(4)),
            ("water[level=0]", "minecraft:water", Tag::Byte(4)),
            ("oak_stairs[waterlogged=true]", "minecraft:water", Tag::Int(4)),
            ("stone", "minecraft:water", Tag::Int(4)),
        ] {
            let mut chunk = flat();
            let block = BlockState::parse(block).unwrap();
            chunk.set_block(at.x, at.y, at.z, block).unwrap();
            let record = Compound::new()
                .with("i", name)
                .with("p", 0_i32)
                .with("t", delay)
                .with("x", at.x)
                .with("y", at.y)
                .with("z", at.z);
            let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap())
                .with("fluid_ticks", List::Compound(vec![record]));
            let bytes = serialized(&root);
            let mut document = decode(&bytes).unwrap();
            let remote = at.offset(8, 0, 8);
            assert!(!document.can_edit_block(remote), "{name} on {block}");
            assert!(document.blocks_neighbor_edits(at.offset(-1, 0, 0)));
            assert_eq!(document.edit_block(remote, block, false), None);
            assert_eq!(document.encode().unwrap(), bytes);
            document.chunk_mut();
            assert!(matches!(
                document.encode(),
                Err(ChunkNbtError::UnsafeEdit("fluid_ticks"))
            ));
        }
    }

    #[test]
    fn terrain_edit_guard_covers_every_unsafe_record_and_palette_metadata() {
        assert!(ChunkNbt::from_chunk(flat()).permits_terrain_edit());
        let safe = header().with("sections", List::End);
        let keys = ["block_entities", "entities", "block_ticks", "fluid_ticks"];
        let mut with_empty = safe.clone();
        for key in keys {
            with_empty.insert(key, List::Compound(Vec::new()));
            for tag in [Tag::List(List::Compound(vec![Compound::new()])), Tag::Int(0)] {
                let root = safe.clone().with(key, tag);
                let bytes = serialized(&root);
                let mut document = decode(&bytes).unwrap();
                assert!(!document.permits_terrain_edit(), "{key}");
                assert_eq!(document.encode().unwrap(), bytes);
                document.chunk_mut();
                assert!(matches!(document.encode(), Err(ChunkNbtError::UnsafeEdit(reason)) if reason == key));
            }
        }
        assert!(decode(&serialized(&with_empty)).unwrap().permits_terrain_edit());

        let root = safe.with(
            "sections",
            List::Compound(vec![Compound::new().with("Y", -4_i8).with(
                "block_states",
                Compound::new().with(
                    "palette",
                    List::Compound(vec![
                    Compound::new().with("Name", "minecraft:stone").with("foreign", 42),
                ]),
                ),
            )]),
        );
        let bytes = serialized(&root);
        let mut document = decode(&bytes).unwrap();
        assert!(!document.permits_terrain_edit());
        assert_eq!(document.encode().unwrap(), bytes);
        document.chunk_mut();
        assert!(matches!(
            document.encode(),
            Err(ChunkNbtError::UnsafeEdit("block palette metadata"))
        ));
    }

    #[test]
    fn retained_post_processing_blocks_edits_but_empty_native_placeholders_do_not() {
        let source = parsed(&ChunkNbt::from_chunk(flat()).encode().unwrap());
        let position = BlockPos::new(-33 * 16 + 5, 80, 31 * 16 + 14);
        let stone = BlockState::default_of("stone").unwrap();
        let empty = List::List(vec![List::End, List::Short(vec![]), List::End]);
        let root = source.clone().with("PostProcessing", empty.clone());
        let mut allowed = decode(&serialized(&root)).unwrap();
        assert_eq!(terrain_edit_blocker(&root), Ok(None));
        assert!(allowed.permits_terrain_edit());
        assert!(allowed.edit_block(position, stone, true).is_some());
        assert_eq!(
            parsed(&allowed.encode().unwrap()).get("PostProcessing"),
            Some(&Tag::List(empty))
        );

        for queue in [
            Tag::List(List::List(vec![List::End, List::Short(vec![0x321])])),
            Tag::List(List::List(vec![List::Int(vec![0x321])])),
            Tag::List(List::List(vec![List::Int(vec![])])),
            Tag::List(List::List(vec![List::End; 257])),
            Tag::List(List::Short(vec![0x321])),
            Tag::Int(0),
        ] {
            let root = source.clone().with("PostProcessing", queue);
            let bytes = serialized(&root);
            let mut guarded = decode(&bytes).unwrap();
            assert_eq!(terrain_edit_blocker(&root), Ok(Some("PostProcessing")));
            assert!(!guarded.can_edit_block(position));
            assert_eq!(guarded.edit_block(position, stone, true), None);
            assert_eq!(guarded.encode().unwrap(), bytes);
            guarded
                .chunk_mut()
                .set_block(position.x, position.y, position.z, stone)
                .unwrap();
            assert!(matches!(
                guarded.encode(),
                Err(ChunkNbtError::UnsafeEdit("PostProcessing"))
            ));
        }
    }

    #[test]
    fn full_retrogen_metadata_stays_readable_but_blocks_same_chunk_terrain_writes() {
        let chunk = flat();
        let pos = chunk.pos();
        let root = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap());
        let at = BlockPos::new(pos.x * 16 + 2, 72, pos.z * 16 + 3);
        let stone = BlockState::default_of("stone").unwrap();
        for retained in [
            Tag::Compound(
                Compound::new()
                    .with("target_status", "minecraft:heightmaps")
                    .with("missing_bedrock", Tag::LongArray(vec![1])),
            ),
            Tag::Compound(Compound::new()),
            Tag::Int(0),
        ] {
            let root = root.clone().with("below_zero_retrogen", retained);
            let bytes = serialized(&root);
            let mut guarded = decode(&bytes).unwrap();
            assert_eq!(terrain_edit_blocker(&root), Ok(Some("below_zero_retrogen")));
            assert_eq!(guarded.chunk().block(at.x, at.y, at.z), BlockState::AIR);
            assert_eq!(guarded.edit_block(at, stone, true), None);
            assert_eq!(guarded.encode().unwrap(), bytes);
            guarded.chunk_mut();
            assert!(matches!(
                guarded.encode(),
                Err(ChunkNbtError::UnsafeEdit("below_zero_retrogen"))
            ));
        }
    }

    #[test]
    fn upgrade_data_blocks_terrain_only_when_work_is_pending_or_unknown() {
        let chunk = flat();
        let pos = chunk.pos();
        let cell = BlockPos::new(pos.x * 16 + 2, 72, pos.z * 16 + 3);
        let state = BlockState::default_of("stone").unwrap();
        let base = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap());
        let empty = Compound::new()
            .with("Sides", 0_i8)
            .with("Indices", Compound::new())
            .with("neighbor_fluid_ticks", List::End);
        let root = base.clone().with("UpgradeData", empty);
        let mut safe = decode(&serialized(&root)).unwrap();
        assert!(safe.edit_block(cell, state, true).is_some());
        assert_eq!(
            parsed(&safe.encode().unwrap()).get("UpgradeData"),
            root.get("UpgradeData")
        );
        for upgrade in [
            Tag::Compound(Compound::new().with("Sides", 1_i8)),
            Tag::Compound(
                Compound::new().with("Indices", Compound::new().with("4", Tag::IntArray(vec![4095]))),
            ),
            Tag::Compound(
                Compound::new().with("neighbor_block_ticks", List::Compound(vec![Compound::new()])),
            ),
            Tag::Compound(Compound::new().with("Sides", 0_i32)),
            Tag::Compound(Compound::new().with("future", 0_i32)),
            Tag::Int(0),
        ] {
            let root = base.clone().with("UpgradeData", upgrade);
            let bytes = serialized(&root);
            let mut doc = decode(&bytes).unwrap();
            assert_eq!(terrain_edit_blocker(&root), Ok(Some("UpgradeData")));
            assert!(!doc.permits_terrain_edit());
            assert_eq!(doc.edit_block(cell, state, true), None);
            assert_eq!(doc.encode().unwrap(), bytes);
            doc.chunk_mut();
            assert!(matches!(
                doc.encode(),
                Err(ChunkNbtError::UnsafeEdit("UpgradeData"))
            ));
        }
    }

    #[test]
    fn ordinary_edit_keeps_structure_references_and_long_inhabited_time() {
        let chunk = flat();
        let pos = chunk.pos();
        let west = (i64::from(pos.z - 3) << 32) | i64::from((pos.x - 1) as u32);
        let east = (i64::from(pos.z + 1) << 32) | i64::from((pos.x + 2) as u32);
        let structures = Compound::new().with("starts", Compound::new()).with(
            "References",
            Compound::new().with("minecraft:stronghold", Tag::LongArray(vec![west, east])),
        );
        let inhabited = i64::from(u32::MAX) + 500;
        let source = parsed(&ChunkNbt::from_chunk(chunk).encode().unwrap())
            .with("structures", structures.clone())
            .with("InhabitedTime", inhabited);
        let bytes = serialized(&source);
        let mut document = decode(&bytes).unwrap();
        let at = BlockPos::new(pos.x * 16 + 9, 72, pos.z * 16 + 13);
        let state = BlockState::default_of("polished_andesite").unwrap();
        assert!(document.can_edit_block(at));
        assert_eq!(document.encode().unwrap(), bytes);
        assert_eq!(document.edit_block(at, state, true), Some(BlockState::AIR));
        let edited = document.encode().unwrap();
        assert_ne!(edited, bytes);
        let root = parsed(&edited);
        assert_eq!(root.get("structures"), Some(&Tag::Compound(structures)));
        assert_eq!(root.get("InhabitedTime"), Some(&Tag::Long(inhabited)));
        let reopened = decode(&edited).unwrap();
        assert_eq!(reopened.chunk().block(at.x, at.y, at.z), state);
        assert_eq!(
            reopened
                .chunk()
                .height_at(HeightmapKind::WorldSurface, at.x, at.z),
            at.y + 1
        );
    }

    #[test]
    fn lightweight_terrain_edit_screen_distinguishes_blocked_clear_and_invalid_metadata() {
        let safe = header().with("sections", List::End);
        assert_eq!(terrain_edit_blocker(&safe), Ok(None));
        let blocked = safe
            .clone()
            .with("block_ticks", List::Compound(vec![Compound::new()]));
        assert_eq!(terrain_edit_blocker(&blocked), Ok(Some("block_ticks")));
        let missing_sections = header();
        assert_eq!(terrain_edit_blocker(&missing_sections), Err("sections"));
        let wrong_sections = header().with("sections", List::Int(vec![0]));
        assert_eq!(terrain_edit_blocker(&wrong_sections), Err("sections"));
        let legacy = safe.with("DataVersion", 4189);
        assert_eq!(terrain_edit_blocker(&legacy), Err("DataVersion"));
        let bad_palette = header().with(
            "sections",
            List::Compound(vec![Compound::new().with("Y", -4_i8).with("block_states", 1)]),
        );
        assert_eq!(terrain_edit_blocker(&bad_palette), Err("block_states"));
        let bad_y = header().with("sections", List::Compound(vec![Compound::new()]));
        assert_eq!(terrain_edit_blocker(&bad_y), Err("sections.Y"));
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
