//! Offline direct dependency admission for the observed Java 1.21.11 generation steps.
//! This does not infer a chunk's status, synthesize dependencies, or schedule a step.

use morecore_types::ChunkPos;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum GenerationStage {
    Empty,
    StructureStarts,
    StructureReferences,
    Biomes,
    Noise,
    Surface,
    Carvers,
    Features,
    InitializeLight,
    Light,
    Spawn,
    Full,
}

impl GenerationStage {
    const ALL: [Self; 12] = [
        Self::Empty,
        Self::StructureStarts,
        Self::StructureReferences,
        Self::Biomes,
        Self::Noise,
        Self::Surface,
        Self::Carvers,
        Self::Features,
        Self::InitializeLight,
        Self::Light,
        Self::Spawn,
        Self::Full,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.name() == name)
    }

    /// Stored resource locations may omit the default namespace.
    /// This does not broaden the exact names accepted by generation plans.
    pub fn from_stored_name(name: &str) -> Option<Self> {
        let local = name.strip_prefix("minecraft:").unwrap_or(name);
        Self::ALL
            .into_iter()
            .find(|status| status.name().strip_prefix("minecraft:") == Some(local))
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Empty => "minecraft:empty",
            Self::StructureStarts => "minecraft:structure_starts",
            Self::StructureReferences => "minecraft:structure_references",
            Self::Biomes => "minecraft:biomes",
            Self::Noise => "minecraft:noise",
            Self::Surface => "minecraft:surface",
            Self::Carvers => "minecraft:carvers",
            Self::Features => "minecraft:features",
            Self::InitializeLight => "minecraft:initialize_light",
            Self::Light => "minecraft:light",
            Self::Spawn => "minecraft:spawn",
            Self::Full => "minecraft:full",
        }
    }

    /// Minimum stage for each concentric Chebyshev ring, starting at the center.
    pub const fn direct(self) -> &'static [Self] {
        use GenerationStage::*;
        match self {
            Empty => &[],
            StructureStarts => &[Empty],
            StructureReferences => &[StructureStarts; 9],
            Biomes => &[
                StructureReferences,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
            ],
            Noise => &[
                Biomes,
                Biomes,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
            ],
            Surface => &[
                Noise,
                Biomes,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
            ],
            Carvers => &[
                Surface,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
            ],
            Features => &[
                Carvers,
                Carvers,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
                StructureStarts,
            ],
            InitializeLight => &[Features],
            Light => &[InitializeLight, InitializeLight],
            Spawn => &[Light, Biomes],
            Full => &[Spawn],
        }
    }

    /// Accumulated minima, folded from every earlier step's direct
    /// requirements. Combining two Chebyshev rings of radii d and r reaches
    /// every radius from |d-r| through d+r.
    pub fn accumulated(self) -> Vec<Self> {
        fn merge(out: &mut Vec<GenerationStage>, ring: usize, stage: GenerationStage) {
            if out.len() <= ring {
                out.resize(ring + 1, GenerationStage::Empty);
            }
            out[ring] = out[ring].max(stage);
        }

        let mut earlier = Vec::<Vec<Self>>::new();
        for target in Self::ALL.into_iter().take(self as usize + 1) {
            let mut required = Vec::new();
            for (outer, &direct) in target.direct().iter().enumerate() {
                merge(&mut required, outer, direct);
                for (inner, &dependency) in earlier[direct as usize].iter().enumerate() {
                    for ring in outer.abs_diff(inner)..=outer + inner {
                        merge(&mut required, ring, dependency);
                    }
                }
            }
            earlier.push(required);
        }
        earlier.pop().expect("requested generation stage was evaluated")
    }

    pub const fn block_write_radius(self) -> Option<u8> {
        match self {
            Self::Noise | Self::Surface | Self::Carvers => Some(0),
            Self::Features => Some(1),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GenerationDependencyError {
    CoordinateOverflow,
    Unsatisfied {
        pos: ChunkPos,
        required: GenerationStage,
        actual: Option<GenerationStage>,
    },
}

pub type DirectDependencyError = GenerationDependencyError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GenerationWriteError {
    StageCannotWriteBlocks,
    OutsideWriteRadius { pos: ChunkPos, radius: u8 },
}

/// Validate staged block-write destinations in input order against the Java
/// stage's footprint. This is separate from checking the surrounding read
/// dependencies: a chunk visible to a stage may still not be writable.
pub fn check_block_write_destinations(
    stage: GenerationStage,
    center: ChunkPos,
    destinations: impl IntoIterator<Item = ChunkPos>,
) -> Result<(), GenerationWriteError> {
    let radius = stage.block_write_radius();
    for pos in destinations {
        let radius = radius.ok_or(GenerationWriteError::StageCannotWriteBlocks)?;
        if center.x.abs_diff(pos.x).max(center.z.abs_diff(pos.z)) > u32::from(radius) {
            return Err(GenerationWriteError::OutsideWriteRadius { pos, radius });
        }
    }
    Ok(())
}

pub fn check_direct_dependencies(
    target: GenerationStage,
    center: ChunkPos,
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), DirectDependencyError> {
    check_observed_rings(target.direct(), center, observed)
}

/// Check the full accumulated footprint from explicit observations, without
/// inferring earlier stages or planning/executing writes to fill holes.
pub fn check_accumulated_dependencies(
    target: GenerationStage,
    center: ChunkPos,
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), GenerationDependencyError> {
    check_observed_rings(&target.accumulated(), center, observed)
}

fn check_observed_rings(
    dependencies: &[GenerationStage],
    center: ChunkPos,
    mut observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), GenerationDependencyError> {
    if dependencies.is_empty() {
        return Ok(());
    }
    let extent = (dependencies.len() - 1) as i32;
    if [center.x, center.z]
        .into_iter()
        .any(|coord| coord.checked_add(extent).is_none() || coord.checked_sub(extent).is_none())
    {
        return Err(DirectDependencyError::CoordinateOverflow);
    }
    for (radius, &required) in dependencies.iter().enumerate() {
        let radius = radius as i32;
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x.abs().max(z.abs()) != radius {
                    continue;
                }
                let pos = ChunkPos::new(center.x + x, center.z + z);
                let actual = observed(pos);
                if actual.is_none_or(|status| status < required) {
                    return Err(DirectDependencyError::Unsatisfied {
                        pos,
                        required,
                        actual,
                    });
                }
            }
        }
    }
    Ok(())
}

/// A caller-produced block change whose old state was captured during planning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OwnedGenerationBlockWrite {
    pub at: [i32; 3],
    pub expected: morecore_data::BlockState,
    pub next: morecore_data::BlockState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedGenerationApplyError {
    Limits,
    Footprint(GenerationWriteError),
    Dependencies(GenerationDependencyError),
    DuplicateChunk(ChunkPos),
    WrongChunkGeometry(ChunkPos),
    MissingChunk(ChunkPos),
    InvalidWrite([i32; 3]),
    StaleBlock([i32; 3]),
}

/// Apply an explicit, bounded block plan to caller-owned terrain, after checking
/// the native direct read and write footprints separately. Validation occurs
/// before changes, and touched chunks are replaced only after every edit succeeds.
/// Observed stages are caller-provided, not inferred or promoted. Resulting
/// terrain/heightmaps are updated; light remains deferred, with no live publication.
pub fn apply_owned_generation_block_plan(
    target: GenerationStage,
    center: ChunkPos,
    dimension: morecore_types::Dimension,
    scratch: &mut [crate::Chunk],
    writes: &[OwnedGenerationBlockWrite],
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), OwnedGenerationApplyError> {
    use OwnedGenerationApplyError::*;
    use std::collections::{BTreeMap, BTreeSet};

    if scratch.len() > 9 || writes.len() > 4096 {
        return Err(Limits);
    }
    let radius = target
        .block_write_radius()
        .ok_or(Footprint(GenerationWriteError::StageCannotWriteBlocks))?;
    check_direct_dependencies(target, center, observed).map_err(Dependencies)?;
    let positions = |[x, _, z]: [i32; 3]| ChunkPos::new(x.div_euclid(16), z.div_euclid(16));
    check_block_write_destinations(target, center, writes.iter().map(|edit| positions(edit.at)))
        .map_err(Footprint)?;

    let mut slots = BTreeMap::new();
    for (slot, chunk) in scratch.iter().enumerate() {
        let pos = chunk.pos();
        if chunk.dimension() != dimension
            || chunk.min_y() != dimension.min_y()
            || chunk.height() != dimension.height()
            || center.x.abs_diff(pos.x).max(center.z.abs_diff(pos.z)) > u32::from(radius)
        {
            return Err(WrongChunkGeometry(pos));
        }
        if slots.insert((pos.x, pos.z), slot).is_some() {
            return Err(DuplicateChunk(pos));
        }
    }

    let mut seen = BTreeSet::new();
    let mut plan = Vec::with_capacity(writes.len());
    for edit in writes {
        let [x, y, z] = edit.at;
        let pos = positions(edit.at);
        let slot = *slots.get(&(pos.x, pos.z)).ok_or(MissingChunk(pos))?;
        let chunk = &scratch[slot];
        if y < chunk.min_y()
            || y >= chunk.min_y() + chunk.height() as i32
            || usize::from(edit.expected.0) >= morecore_data::STATE_COUNT
            || usize::from(edit.next.0) >= morecore_data::STATE_COUNT
            || !seen.insert(edit.at)
        {
            return Err(InvalidWrite(edit.at));
        }
        if chunk.block(x, y, z) != edit.expected {
            return Err(StaleBlock(edit.at));
        }
        plan.push((slot, edit));
    }

    let mut staged: [Option<crate::Chunk>; 9] = std::array::from_fn(|_| None);
    for (slot, edit) in plan {
        let [x, y, z] = edit.at;
        let chunk = staged[slot].get_or_insert_with(|| scratch[slot].clone());
        if chunk.set_block_deferred_light(x, y, z, edit.next) != Some(edit.expected) {
            return Err(StaleBlock(edit.at));
        }
    }
    for (chunk, proposed) in scratch.iter_mut().zip(staged) {
        if let Some(proposed) = proposed {
            *chunk = proposed;
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DryPlainsSurfaceError {
    WrongChunk,
    CoordinateOverflow,
    UnsupportedColumn { x: i32, z: i32 },
    Apply(OwnedGenerationApplyError),
}

/// A deliberately bounded Overworld surface slice for owned noise terrain.
/// Handles dry, exposed plains stone with a fixed three-block dirt cap only.
/// Wet, obstructed, shallow or other-biome columns refuse the entire chunk;
/// variable native depth, slope rules, real noise and lighting remain separate.
pub fn stage_owned_dry_plains_surface(
    chunk: &mut crate::Chunk,
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), DryPlainsSurfaceError> {
    use DryPlainsSurfaceError::*;
    use morecore_data::{BlockState, biome_by_name};
    use morecore_types::Dimension;

    let dim = Dimension::Overworld;
    let center = chunk.pos();
    if chunk.dimension() != dim || chunk.min_y() != dim.min_y() || chunk.height() != dim.height() {
        return Err(WrongChunk);
    }
    let base = |axis: i32| {
        let start = axis.checked_mul(16)?;
        start.checked_add(15)?;
        Some(start)
    };
    let x0 = base(center.x).ok_or(CoordinateOverflow)?;
    let z0 = base(center.z).ok_or(CoordinateOverflow)?;
    let stone = BlockState::default_of("stone").ok_or(WrongChunk)?;
    let grass = BlockState::default_of("grass_block").ok_or(WrongChunk)?;
    let dirt = BlockState::default_of("dirt").ok_or(WrongChunk)?;
    let plains = biome_by_name("plains").ok_or(WrongChunk)?;
    let top = dim.min_y() + dim.height() as i32 - 1;
    let mut edits = Vec::with_capacity(16 * 16 * 4);
    for dz in 0..16 {
        for dx in 0..16 {
            let (x, z) = (x0 + dx, z0 + dz);
            let error = UnsupportedColumn { x, z };
            let y = (64..=top)
                .rev()
                .find(|&y| chunk.block(x, y, z) != BlockState::AIR)
                .ok_or(error)?;
            if y == top || chunk.biome(x, y, z) != plains {
                return Err(error);
            }
            for depth in 0..4 {
                if chunk.block(x, y - depth, z) != stone {
                    return Err(error);
                }
                edits.push(OwnedGenerationBlockWrite {
                    at: [x, y - depth, z],
                    expected: stone,
                    next: if depth == 0 { grass } else { dirt },
                });
            }
        }
    }
    apply_owned_generation_block_plan(
        GenerationStage::Surface,
        center,
        dim,
        std::slice::from_mut(chunk),
        &edits,
        observed,
    )
    .map_err(Apply)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShallowOceanFillError {
    WrongChunk,
    CoordinateOverflow,
    UnsupportedColumn { x: i32, z: i32 },
    Apply(OwnedGenerationApplyError),
}

/// Install static source water over an exposed stone shelf in an owned ocean
/// chunk. Only 1..=16 cells below the explicit default sea level, contiguous
/// with open air and all in the ordinary ocean biome, are supported.
/// This is a conservative Noise-stage fill, not aquifer, coastline, climate,
/// underwater surface or fluid propagation parity.
pub fn stage_owned_shallow_ocean_fill(
    chunk: &mut crate::Chunk,
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), ShallowOceanFillError> {
    use ShallowOceanFillError::*;
    use morecore_data::{BlockState, biome_by_name};
    use morecore_types::Dimension;

    const SEA_LEVEL: i32 = 63;
    const MAX_DEPTH: i32 = 16;
    let dim = Dimension::Overworld;
    let center = chunk.pos();
    if chunk.dimension() != dim || chunk.min_y() != dim.min_y() || chunk.height() != dim.height() {
        return Err(WrongChunk);
    }
    let base = |axis: i32| {
        let start = axis.checked_mul(16)?;
        start.checked_add(15)?;
        Some(start)
    };
    let x0 = base(center.x).ok_or(CoordinateOverflow)?;
    let z0 = base(center.z).ok_or(CoordinateOverflow)?;
    let stone = BlockState::default_of("stone").ok_or(WrongChunk)?;
    let water = BlockState::parse("water[level=0]").ok_or(WrongChunk)?;
    let ocean = biome_by_name("ocean").ok_or(WrongChunk)?;
    let top = dim.min_y() + dim.height() as i32 - 1;
    let mut edits = Vec::new();
    for dz in 0..16 {
        for dx in 0..16 {
            let (x, z) = (x0 + dx, z0 + dz);
            let error = UnsupportedColumn { x, z };
            let floor = ((SEA_LEVEL - MAX_DEPTH - 1)..=top)
                .rev()
                .find(|&y| chunk.block(x, y, z) != BlockState::AIR)
                .ok_or(error)?;
            if floor >= SEA_LEVEL - 1 || chunk.block(x, floor, z) != stone {
                return Err(error);
            }
            for y in (floor + 1)..SEA_LEVEL {
                if chunk.biome(x, y, z) != ocean {
                    return Err(error);
                }
                edits.push(OwnedGenerationBlockWrite {
                    at: [x, y, z],
                    expected: BlockState::AIR,
                    next: water,
                });
            }
        }
    }
    apply_owned_generation_block_plan(
        GenerationStage::Noise,
        center,
        dim,
        std::slice::from_mut(chunk),
        &edits,
        observed,
    )
    .map_err(Apply)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedCoastError {
    WrongChunk,
    CoordinateOverflow,
    UnsupportedColumn { x: i32, z: i32 },
    Apply(GenerationStage, OwnedGenerationApplyError),
}

/// Join a restricted ocean Noise finish and dry-plains Surface finish on one
/// owned Overworld chunk. Classify a column by the actual terrain and its
/// supplied biomes, never by a guessed shoreline. Both explicit observation
/// sets are checked and the caller's chunk is replaced only after both passes.
/// This does not compute noise, aquifers, biome boundaries, native surface
/// depth, light, or a generation status promotion.
pub fn stage_owned_plains_ocean_coast(
    chunk: &mut crate::Chunk,
    observe_noise: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_surface: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), OwnedCoastError> {
    use OwnedCoastError::*;
    use morecore_data::{BlockState, biome_by_name};
    use morecore_types::Dimension;

    const SEA: i32 = 63;
    let dim = Dimension::Overworld;
    let center = chunk.pos();
    if chunk.dimension() != dim || chunk.min_y() != dim.min_y() || chunk.height() != dim.height() {
        return Err(WrongChunk);
    }
    let base = |axis: i32| {
        let start = axis.checked_mul(16)?;
        start.checked_add(15)?;
        Some(start)
    };
    let x0 = base(center.x).ok_or(CoordinateOverflow)?;
    let z0 = base(center.z).ok_or(CoordinateOverflow)?;
    let stone = BlockState::default_of("stone").ok_or(WrongChunk)?;
    let grass = BlockState::default_of("grass_block").ok_or(WrongChunk)?;
    let dirt = BlockState::default_of("dirt").ok_or(WrongChunk)?;
    let water = BlockState::parse("water[level=0]").ok_or(WrongChunk)?;
    let plains = biome_by_name("plains").ok_or(WrongChunk)?;
    let ocean = biome_by_name("ocean").ok_or(WrongChunk)?;
    let top = dim.min_y() + dim.height() as i32 - 1;
    let mut surface = Vec::new();
    let mut noise = Vec::new();
    for dz in 0..16 {
        for dx in 0..16 {
            let (x, z) = (x0 + dx, z0 + dz);
            let error = UnsupportedColumn { x, z };
            let y = ((SEA - 17)..=top)
                .rev()
                .find(|&y| chunk.block(x, y, z) != BlockState::AIR)
                .ok_or(error)?;
            if chunk.block(x, y, z) != stone {
                return Err(error);
            }
            if (SEA + 1..top).contains(&y) && chunk.biome(x, y, z) == plains {
                for depth in 0..4 {
                    if chunk.block(x, y - depth, z) != stone {
                        return Err(error);
                    }
                    surface.push(OwnedGenerationBlockWrite {
                        at: [x, y - depth, z],
                        expected: stone,
                        next: if depth == 0 { grass } else { dirt },
                    });
                }
            } else if y < SEA - 1 {
                for wy in (y + 1)..SEA {
                    if chunk.biome(x, wy, z) != ocean {
                        return Err(error);
                    }
                    noise.push(OwnedGenerationBlockWrite {
                        at: [x, wy, z],
                        expected: BlockState::AIR,
                        next: water,
                    });
                }
            } else {
                return Err(error);
            }
        }
    }

    let mut scratch = [chunk.clone()];
    let stage = GenerationStage::Noise;
    apply_owned_generation_block_plan(stage, center, dim, &mut scratch, &noise, observe_noise)
        .map_err(|error| Apply(stage, error))?;
    let stage = GenerationStage::Surface;
    apply_owned_generation_block_plan(stage, center, dim, &mut scratch, &surface, observe_surface)
        .map_err(|error| Apply(stage, error))?;
    let [resolved] = scratch;
    *chunk = resolved;
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedOverworldLightError {
    Dependencies(GenerationDependencyError),
    InvalidSlot(ChunkPos),
}

/// Recompute both light channels for one owned Overworld center from all
/// nine terrain snapshots. Require the native direct Light-stage observations
/// and exact geometry first. Only the center receives updated light;
/// stage/status publication and live world writes are not part of this hook.
pub fn relight_owned_overworld_center(
    center: ChunkPos,
    chunks: &mut [crate::Chunk; 9],
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), OwnedOverworldLightError> {
    let mut resolved = chunks[4].clone();
    finish_overworld_light(center, &mut resolved, chunks, observed)?;
    chunks[4] = resolved;
    Ok(())
}

fn finish_overworld_light(
    center: ChunkPos,
    target: &mut crate::Chunk,
    donors: &[crate::Chunk; 9],
    observed: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), OwnedOverworldLightError> {
    use OwnedOverworldLightError::*;
    use morecore_types::Dimension;

    check_direct_dependencies(GenerationStage::Light, center, observed).map_err(Dependencies)?;
    let dim = Dimension::Overworld;
    let sources: [&crate::Chunk; 9] =
        std::array::from_fn(|slot| if slot == 4 { &*target } else { &donors[slot] });
    for (index, chunk) in sources.iter().enumerate() {
        let expected = ChunkPos::new(
            center.x + (index as i32 % 3 - 1),
            center.z + (index as i32 / 3 - 1),
        );
        if chunk.pos() != expected
            || chunk.dimension() != dim
            || chunk.min_y() != dim.min_y()
            || chunk.height() != dim.height()
        {
            return Err(InvalidSlot(expected));
        }
    }
    let sky = crate::sky_light::calculate_from_chunks(target, sources.map(Some));
    let block = crate::block_light::calculate_from_chunks(target, sources.map(Some));
    target.replace_sky_light(sky);
    target.replace_block_light(block);
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedLitCoastError {
    Terrain(OwnedCoastError),
    Light(OwnedOverworldLightError),
}

/// Finish the supported mixed coast and both light channels in one detached
/// center. Neighbors are borrowed, not cloned or edited. The original snapshots
/// remain intact if any terrain or light admission fails. No live status or
/// native coast generation is implied.
pub fn prepare_owned_lit_overworld_coast(
    center: ChunkPos,
    snapshots: &[crate::Chunk; 9],
    observe_noise: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_surface: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_light: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<crate::Chunk, OwnedLitCoastError> {
    let mut resolved = snapshots[4].clone();
    if resolved.pos() != center {
        return Err(OwnedLitCoastError::Light(OwnedOverworldLightError::InvalidSlot(
            center,
        )));
    }
    stage_owned_plains_ocean_coast(&mut resolved, observe_noise, observe_surface)
        .map_err(OwnedLitCoastError::Terrain)?;
    finish_overworld_light(center, &mut resolved, snapshots, observe_light)
        .map_err(OwnedLitCoastError::Light)?;
    Ok(resolved)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedCoastRecordError {
    CoordinateOverflow,
    NoncanonicalTerrain(ChunkPos),
    Generate(OwnedLitCoastError),
}

/// Consume an in-memory batch of canonical terrain-only NBT records in
/// row-major order. Re-encoding from scratch must match every record exactly,
/// so entity, tick, light and other retained fields cannot be silently ignored.
/// The NBT storage status is not a trusted generation observation; the caller
/// still supplies independent stage observations. No region files are opened.
pub fn prepare_owned_lit_overworld_coast_records(
    center: ChunkPos,
    records: [&[u8]; 9],
    observe_noise: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_surface: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_light: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<crate::Chunk, OwnedCoastRecordError> {
    use crate::chunk_nbt::ChunkNbt;
    use OwnedCoastRecordError::*;
    use morecore_types::Dimension;

    const MAX_TERRAIN_RECORD: usize = 1024 * 1024;
    let dim = Dimension::Overworld;
    let biome = morecore_data::biome_by_name("plains").ok_or(NoncanonicalTerrain(center))?;
    let mut terrain = Vec::with_capacity(9);
    for (slot, bytes) in records.into_iter().enumerate() {
        let dx = slot as i32 % 3 - 1;
        let dz = slot as i32 / 3 - 1;
        let pos = ChunkPos::new(
            center.x.checked_add(dx).ok_or(CoordinateOverflow)?,
            center.z.checked_add(dz).ok_or(CoordinateOverflow)?,
        );
        let invalid = NoncanonicalTerrain(pos);
        if bytes.len() > MAX_TERRAIN_RECORD {
            return Err(invalid);
        }
        let record = ChunkNbt::decode_in_dimension(bytes, pos, dim.min_y(), dim.height(), biome, dim)
            .map_err(|_| invalid)?;
        // Drop the retained template, not just its dirty flags.
        let chunk = record.into_chunk();
        if ChunkNbt::from_chunk(chunk.clone())
            .encode()
            .map_err(|_| invalid)?
            != bytes
        {
            return Err(invalid);
        }
        terrain.push(chunk);
    }
    let snapshots: [crate::Chunk; 9] = terrain.try_into().map_err(|_| NoncanonicalTerrain(center))?;
    prepare_owned_lit_overworld_coast(center, &snapshots, observe_noise, observe_surface, observe_light)
        .map_err(Generate)
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OwnedCoastPacketError {
    Prepare(OwnedCoastRecordError),
    FrameLimit,
}

/// Detached Overworld coast terrain and its ready-to-frame packet bodies for
/// one protocol. No network session or world registration is acquired.
pub struct OwnedCoastPacketPreview {
    pub terrain: crate::Chunk,
    pub version: morecore_types::ProtocolVersion,
    pub packets: Vec<(morecore_data::packets::PlayS2C, Vec<u8>)>,
}

/// Bridge validated/relit owned terrain to the regular client chunk codec.
/// Nothing is returned if preparation or the packet body size check fails.
pub fn prepare_owned_overworld_coast_packet_preview(
    center: ChunkPos,
    records: [&[u8]; 9],
    version: morecore_types::ProtocolVersion,
    observe_noise: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_surface: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_light: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<OwnedCoastPacketPreview, OwnedCoastPacketError> {
    let terrain = prepare_owned_lit_overworld_coast_records(
        center,
        records,
        observe_noise,
        observe_surface,
        observe_light,
    )
    .map_err(OwnedCoastPacketError::Prepare)?;
    let packets = crate::net::chunk_packets(&terrain, version);
    if packets
        .iter()
        .any(|(_, body)| body.len().saturating_add(5) > morecore_protocol::frame::MAX_FRAME)
    {
        return Err(OwnedCoastPacketError::FrameLimit);
    }
    Ok(OwnedCoastPacketPreview {
        terrain,
        version,
        packets,
    })
}

#[derive(Debug)]
pub enum OwnedCoastExportError {
    Prepare(OwnedCoastRecordError),
    Path,
    Encode(crate::chunk_nbt::ChunkNbtError),
    InlineLimit,
    Io(std::io::Error),
}

/// Finish a bounded owned coast and export only its center as a new ordinary
/// Anvil record in an exclusively controlled scratch/import directory.
/// No existing region is opened. Re-encoding deliberately drops generated
/// lighting, so the receiving world must relight. This creates no level metadata
/// or player files; an I/O failure can leave an incomplete *new* scratch file.
pub fn export_owned_overworld_coast_region(
    destination: &std::path::Path,
    center: ChunkPos,
    records: [&[u8]; 9],
    observe_noise: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_surface: impl FnMut(ChunkPos) -> Option<GenerationStage>,
    observe_light: impl FnMut(ChunkPos) -> Option<GenerationStage>,
) -> Result<(), OwnedCoastExportError> {
    use crate::{
        anvil::{Compression, MAX_INLINE_BYTES, RegionFile, RegionPos},
        chunk_nbt::ChunkNbt,
    };
    use OwnedCoastExportError::*;

    let pos = RegionPos::from_chunk(center);
    if !destination.is_absolute() || destination.file_name() != Some(std::ffi::OsStr::new(&pos.file_name())) {
        return Err(Path);
    }
    let terrain = prepare_owned_lit_overworld_coast_records(
        center,
        records,
        observe_noise,
        observe_surface,
        observe_light,
    )
    .map_err(Prepare)?;
    let encoded = ChunkNbt::from_chunk(terrain).encode().map_err(Encode)?;
    if encoded.len() > MAX_INLINE_BYTES {
        return Err(InlineLimit);
    }
    let mut region = RegionFile::create_new(destination, pos).map_err(Io)?;
    region
        .write_chunk(center, Compression::Uncompressed, 0, &encoded)
        .map_err(Io)
}

#[derive(Debug)]
pub enum OwnedCoastIntakeError {
    Path,
    RegionShape,
    NoncanonicalTerrain,
    Io(std::io::Error),
}

/// Read an exported single-record region into detached Overworld terrain.
/// Filename, slot count, inline encoding, timestamp and canonical contents
/// are checked. Relighting and destination admission are explicitly deferred;
/// nothing is inserted into a world and no Anvil file is opened for writing.
pub fn read_owned_overworld_coast_region(
    path: &std::path::Path,
    expected: ChunkPos,
) -> Result<crate::Chunk, OwnedCoastIntakeError> {
    use crate::{
        anvil::{ChunkPayload, Compression, RegionFile, RegionPos},
        chunk_nbt::ChunkNbt,
    };
    use OwnedCoastIntakeError::*;
    use morecore_types::Dimension;

    let pos = RegionPos::from_chunk(expected);
    if !path.is_absolute() || path.file_name() != Some(std::ffi::OsStr::new(&pos.file_name())) {
        return Err(Path);
    }
    let metadata = path.symlink_metadata().map_err(Io)?;
    if !metadata.is_file() || metadata.len() > (2 + 255) * 4096 {
        return Err(RegionShape);
    }
    let file = std::fs::File::open(path).map_err(Io)?;
    let opened = file.metadata().map_err(Io)?;
    if !opened.is_file() || opened.len() != metadata.len() {
        return Err(RegionShape);
    }
    let mut region = RegionFile::from_read_handle(file, pos).map_err(Io)?;
    #[cfg(unix)]
    region.require_current_path(path).map_err(Io)?;
    let first = region.next_occupied_slot(0).map_err(Io)?.ok_or(RegionShape)?;
    if region.next_occupied_slot(first + 1).map_err(Io)?.is_some() {
        return Err(RegionShape);
    }
    let record = region.read_chunk(expected).map_err(Io)?.ok_or(RegionShape)?;
    let ChunkPayload::Inline(bytes) = record.payload else {
        return Err(RegionShape);
    };
    if record.compression != Compression::Uncompressed || record.timestamp != 0 {
        return Err(RegionShape);
    }
    let dim = Dimension::Overworld;
    let plains = morecore_data::biome_by_name("plains").ok_or(NoncanonicalTerrain)?;
    let chunk = ChunkNbt::decode_in_dimension(&bytes, expected, dim.min_y(), dim.height(), plains, dim)
        .map_err(|_| NoncanonicalTerrain)?
        .into_chunk();
    if ChunkNbt::from_chunk(chunk.clone())
        .encode()
        .map_err(|_| NoncanonicalTerrain)?
        != bytes
    {
        return Err(NoncanonicalTerrain);
    }
    #[cfg(unix)]
    region.require_current_path(path).map_err(Io)?;
    Ok(chunk)
}

#[cfg(test)]
mod tests {
    #[test]
    fn stored_generation_status_accepts_only_known_default_namespace_stages() {
        for stage in GenerationStage::ALL {
            let local = stage.name().strip_prefix("minecraft:").unwrap();
            assert_eq!(GenerationStage::from_stored_name(stage.name()), Some(stage));
            assert_eq!(GenerationStage::from_stored_name(local), Some(stage));
            assert_eq!(GenerationStage::from_name(local), None);
        }
        for unknown in [
            "",
            "minecraft:",
            "other:noise",
            "minecraft:other:noise",
            "NOISE",
            "unknown",
        ] {
            assert_eq!(GenerationStage::from_stored_name(unknown), None);
        }
    }

    use super::*;
    use GenerationStage::*;

    #[test]
    fn overworld_owned_generation_plan_checks_native_footprints_and_late_stale_write() {
        use morecore_data::BlockState;
        use morecore_types::Dimension;

        let dim = Dimension::Overworld;
        let center = ChunkPos::new(-1, -1);
        let east = ChunkPos::new(0, -1);
        let mut scratch =
            [center, east].map(|pos| crate::Chunk::new_in_dimension(pos, dim.min_y(), dim.height(), 0, dim));
        let stone = BlockState::default_of("stone").unwrap();
        let edits = [[-1, 0, -1], [0, 0, -1]].map(|at| OwnedGenerationBlockWrite {
            at,
            expected: BlockState::AIR,
            next: stone,
        });
        let observed = |_| Some(Carvers);
        assert!(matches!(
            apply_owned_generation_block_plan(Carvers, center, dim, &mut scratch, &edits, observed),
            Err(OwnedGenerationApplyError::Footprint(GenerationWriteError::OutsideWriteRadius { pos, radius: 0 }))
                if pos == east
        ));
        let mut stale = edits;
        stale[1].expected = stone;
        assert_eq!(
            apply_owned_generation_block_plan(Features, center, dim, &mut scratch, &stale, observed),
            Err(OwnedGenerationApplyError::StaleBlock(edits[1].at))
        );
        assert_eq!(scratch[0].block(-1, 0, -1), BlockState::AIR);
        assert!(matches!(
            apply_owned_generation_block_plan(Features, center, dim, &mut scratch, &edits,
                |pos| (pos != east).then_some(Carvers)),
            Err(OwnedGenerationApplyError::Dependencies(GenerationDependencyError::Unsatisfied { pos, .. }))
                if pos == east
        ));
        apply_owned_generation_block_plan(Features, center, dim, &mut scratch, &edits, observed).unwrap();
        assert_eq!(scratch[0].block(-1, 0, -1), stone);
        assert_eq!(scratch[1].block(0, 0, -1), stone);
    }

    #[test]
    fn dry_plains_surface_places_cap_and_preserves_owned_chunk_on_unsupported_column() {
        use morecore_data::{BlockState, biome_by_name};

        let dim = morecore_types::Dimension::Overworld;
        let pos = ChunkPos::new(-1, -1);
        let mut chunk = crate::Chunk::new_in_dimension(
            pos,
            dim.min_y(),
            dim.height(),
            biome_by_name("plains").unwrap(),
            dim,
        );
        let stone = BlockState::default_of("stone").unwrap();
        let water = BlockState::default_of("water").unwrap();
        let grass = BlockState::default_of("grass_block").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        for z in -16..0 {
            for x in -16..0 {
                for y in 67..=71 {
                    chunk.set_block_deferred_light(x, y, z, stone).unwrap();
                }
            }
        }
        let observed = |_| Some(Noise);
        chunk.set_block_deferred_light(-1, 72, -1, water).unwrap();
        assert_eq!(
            stage_owned_dry_plains_surface(&mut chunk, observed),
            Err(DryPlainsSurfaceError::UnsupportedColumn { x: -1, z: -1 })
        );
        assert_eq!(chunk.block(-16, 71, -16), stone);
        chunk
            .set_block_deferred_light(-1, 72, -1, BlockState::AIR)
            .unwrap();
        stage_owned_dry_plains_surface(&mut chunk, observed).unwrap();
        for z in -16..0 {
            for x in -16..0 {
                assert_eq!(chunk.block(x, 71, z), grass);
                for y in 68..=70 {
                    assert_eq!(chunk.block(x, y, z), dirt);
                }
                assert_eq!(chunk.block(x, 67, z), stone);
                assert_eq!(chunk.block(x, 72, z), BlockState::AIR);
            }
        }
    }

    #[test]
    fn shallow_ocean_water_fill_respects_sea_level_and_keeps_cavities_dry() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::Dimension;

        let dim = Dimension::Overworld;
        let mut chunk = crate::Chunk::new_in_dimension(
            ChunkPos::new(-1, -1),
            dim.min_y(),
            dim.height(),
            biome_by_name("ocean").unwrap(),
            dim,
        );
        let stone = BlockState::default_of("stone").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        for z in -16..0 {
            for x in -16..0 {
                chunk.set_block_deferred_light(x, 59, z, stone).unwrap();
            }
        }
        let observed = |_| Some(Biomes);
        chunk.set_biome(-1, 60, -1, biome_by_name("plains").unwrap());
        assert_eq!(
            stage_owned_shallow_ocean_fill(&mut chunk, observed),
            Err(ShallowOceanFillError::UnsupportedColumn { x: -4, z: -4 })
        );
        assert_eq!(chunk.block(-16, 60, -16), BlockState::AIR);
        chunk.set_biome(-1, 60, -1, biome_by_name("ocean").unwrap());
        stage_owned_shallow_ocean_fill(&mut chunk, observed).unwrap();
        for z in -16..0 {
            for x in -16..0 {
                assert_eq!(chunk.block(x, 58, z), BlockState::AIR);
                assert_eq!(chunk.block(x, 59, z), stone);
                for y in 60..=62 {
                    assert_eq!(chunk.block(x, y, z), water);
                }
                assert_eq!(chunk.block(x, 63, z), BlockState::AIR);
            }
        }
    }

    #[test]
    fn owned_coast_runs_both_passes_or_keeps_original_chunk() {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::Dimension;

        let dim = Dimension::Overworld;
        let pos = ChunkPos::new(-1, -1);
        let plains = biome_by_name("plains").unwrap();
        let ocean = biome_by_name("ocean").unwrap();
        let mut chunk = crate::Chunk::new_in_dimension(pos, dim.min_y(), dim.height(), plains, dim);
        let stone = BlockState::default_of("stone").unwrap();
        for z in -16..0 {
            for x in -16..0 {
                if x < -8 {
                    for y in 67..=71 {
                        chunk.set_block_deferred_light(x, y, z, stone).unwrap();
                    }
                } else {
                    chunk.set_block_deferred_light(x, 59, z, stone).unwrap();
                    chunk.set_biome(x, 60, z, ocean);
                }
            }
        }
        let noise = |_| Some(Biomes);
        assert!(matches!(
            stage_owned_plains_ocean_coast(&mut chunk, noise, |_| Some(Biomes)),
            Err(OwnedCoastError::Apply(
                Surface,
                OwnedGenerationApplyError::Dependencies(_)
            ))
        ));
        assert_eq!(chunk.block(-16, 71, -16), stone);
        assert_eq!(chunk.block(-8, 62, -16), BlockState::AIR);
        stage_owned_plains_ocean_coast(&mut chunk, noise, |_| Some(Noise)).unwrap();
        let grass = BlockState::default_of("grass_block").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let water = BlockState::parse("water[level=0]").unwrap();
        for z in -16..0 {
            assert_eq!(chunk.block(-9, 71, z), grass);
            assert_eq!(chunk.block(-9, 68, z), dirt);
            assert_eq!(chunk.block(-9, 67, z), stone);
            assert_eq!(chunk.block(-8, 59, z), stone);
            assert_eq!(chunk.block(-8, 62, z), water);
            assert_eq!(chunk.block(-8, 63, z), BlockState::AIR);
        }
    }

    #[test]
    fn owned_overworld_light_checks_all_slots_and_commits_both_channels_only_at_center() {
        use morecore_data::BlockState;
        use morecore_types::Dimension;

        let center = ChunkPos::new(-1, -1);
        let dim = Dimension::Overworld;
        let mut chunks = std::array::from_fn(|i| {
            let pos = ChunkPos::new(center.x + i as i32 % 3 - 1, center.z + i as i32 / 3 - 1);
            crate::Chunk::new_in_dimension(pos, dim.min_y(), dim.height(), 0, dim)
        });
        let stone = BlockState::default_of("stone").unwrap();
        let glowstone = BlockState::default_of("glowstone").unwrap();
        chunks[4].set_block_deferred_light(-8, 64, -8, stone).unwrap();
        chunks[5].set_block_deferred_light(0, 64, -8, glowstone).unwrap();
        let last = chunks[8].pos();
        let mut wrong_slot = chunks.clone();
        wrong_slot.swap(7, 8);
        assert!(matches!(
            relight_owned_overworld_center(center, &mut wrong_slot, |_| Some(InitializeLight)),
            Err(OwnedOverworldLightError::InvalidSlot(pos)) if pos == chunks[7].pos()
        ));
        assert!(matches!(
            relight_owned_overworld_center(center, &mut chunks, |pos| (pos != last)
                .then_some(InitializeLight)),
            Err(OwnedOverworldLightError::Dependencies(_))
        ));
        assert_eq!(chunks[4].sky_light_at(-8, 63, -8), 15);
        assert_eq!(chunks[4].block_light_at(-1, 64, -8), 0);
        let untouched = chunks[5].block_light().to_vec();
        relight_owned_overworld_center(center, &mut chunks, |_| Some(InitializeLight)).unwrap();
        assert_eq!(chunks[4].sky_light_at(-8, 63, -8), 14);
        assert_eq!(chunks[4].block_light_at(-1, 64, -8), 14);
        assert_eq!(chunks[5].block_light(), untouched);
    }

    fn coast_snapshots() -> (ChunkPos, [crate::Chunk; 9]) {
        use morecore_data::{BlockState, biome_by_name};
        use morecore_types::Dimension;

        let dim = Dimension::Overworld;
        let pos = ChunkPos::new(-1, -1);
        let plains = biome_by_name("plains").unwrap();
        let ocean = biome_by_name("ocean").unwrap();
        let mut chunks = std::array::from_fn(|i| {
            let at = ChunkPos::new(pos.x + i as i32 % 3 - 1, pos.z + i as i32 / 3 - 1);
            crate::Chunk::new_in_dimension(at, dim.min_y(), dim.height(), plains, dim)
        });
        let stone = BlockState::default_of("stone").unwrap();
        for z in -16..0 {
            for x in -16..0 {
                if x < -8 {
                    for y in 67..=71 {
                        chunks[4].set_block_deferred_light(x, y, z, stone).unwrap();
                    }
                } else {
                    chunks[4].set_block_deferred_light(x, 59, z, stone).unwrap();
                    chunks[4].set_biome(x, 60, z, ocean);
                }
            }
        }
        let source = BlockState::default_of("glowstone").unwrap();
        chunks[5].set_block_deferred_light(0, 64, -8, source).unwrap();
        (pos, chunks)
    }

    #[test]
    fn owned_lit_coast_returns_new_terrain_and_light_without_changing_originals() {
        use morecore_data::BlockState;

        let (pos, chunks) = coast_snapshots();
        let stone = BlockState::default_of("stone").unwrap();
        assert!(matches!(
            prepare_owned_lit_overworld_coast(pos, &chunks, |_| Some(Biomes), |_| Some(Noise), |_| None),
            Err(OwnedLitCoastError::Light(OwnedOverworldLightError::Dependencies(
                _
            )))
        ));
        let outcome = prepare_owned_lit_overworld_coast(
            pos,
            &chunks,
            |_| Some(Biomes),
            |_| Some(Noise),
            |_| Some(InitializeLight),
        )
        .unwrap();
        assert_eq!(
            outcome.block(-9, 71, -8),
            BlockState::default_of("grass_block").unwrap()
        );
        assert_eq!(
            outcome.block(-8, 62, -8),
            BlockState::parse("water[level=0]").unwrap()
        );
        assert_eq!(outcome.block_light_at(-1, 64, -8), 14);
        assert!(outcome.sky_light_at(-16, 68, -8) < 15);
        assert_eq!(chunks[4].block(-9, 71, -8), stone);
        assert_eq!(chunks[4].block(-8, 62, -8), BlockState::AIR);
        assert_eq!(chunks[4].block_light_at(-1, 64, -8), 0);
    }

    #[test]
    fn owned_coast_records_admit_only_canonical_terrain_before_generation() {
        use crate::chunk_nbt::ChunkNbt;
        use morecore_data::BlockState;
        use morecore_nbt::{ReadLimits, read_named, write_named};

        let (pos, chunks) = coast_snapshots();
        let last = chunks[8].pos();
        let mut records = chunks.map(|chunk| ChunkNbt::from_chunk(chunk).encode().unwrap());
        let generate = |records: &[Vec<u8>; 9]| {
            prepare_owned_lit_overworld_coast_records(
                pos,
                std::array::from_fn(|i| records[i].as_slice()),
                |_| Some(Biomes),
                |_| Some(Noise),
                |_| Some(InitializeLight),
            )
        };
        let outcome = generate(&records).unwrap();
        assert_eq!(
            outcome.block(-9, 71, -8),
            BlockState::default_of("grass_block").unwrap()
        );
        assert_eq!(
            outcome.block(-8, 62, -8),
            BlockState::parse("water[level=0]").unwrap()
        );
        assert_eq!(outcome.block_light_at(-1, 64, -8), 14);
        let mut raw = records[8].as_slice();
        let (name, mut terrain) = read_named(&mut raw, ReadLimits::default()).unwrap();
        terrain.insert("InhabitedTime", 1_i64);
        records[8].clear();
        write_named(&mut records[8], &name, &terrain).unwrap();
        assert!(matches!(
            generate(&records),
            Err(OwnedCoastRecordError::NoncanonicalTerrain(rejected)) if rejected == last
        ));
    }

    #[test]
    fn owned_coast_packet_preview_carries_both_light_channels_for_all_versions() {
        use crate::chunk_nbt::ChunkNbt;
        use morecore_data::packets::PlayS2C;
        use morecore_protocol::Reader;
        use morecore_types::ProtocolVersion;

        let (pos, scratch) = coast_snapshots();
        let records = scratch.map(|chunk| ChunkNbt::from_chunk(chunk).encode().unwrap());
        for version in ProtocolVersion::ALL {
            let preview = prepare_owned_overworld_coast_packet_preview(
                pos,
                std::array::from_fn(|i| records[i].as_slice()),
                version,
                |_| Some(Biomes),
                |_| Some(Noise),
                |_| Some(InitializeLight),
            )
            .unwrap();
            assert_eq!(preview.version, version);
            assert_eq!(preview.terrain.block_light_at(-1, 64, -8), 14);
            let (_, expected_update) = crate::net::light_update(&preview.terrain, version);
            let (kind, body) = preview.packets.last().unwrap();
            assert_eq!(*kind, PlayS2C::MapChunk);
            let mut chunk = Reader::new(body);
            assert_eq!((chunk.i32().unwrap(), chunk.i32().unwrap()), (pos.x, pos.z));
            let mut update = Reader::new(&expected_update);
            assert_eq!(
                (update.varint().unwrap(), update.varint().unwrap()),
                (pos.x, pos.z)
            );
            if version == ProtocolVersion::V1_16_5 {
                assert_eq!(preview.packets.len(), 2);
                assert_eq!(preview.packets[0].0, PlayS2C::UpdateLight);
                assert_eq!(preview.packets[0].1, expected_update);
                assert!(update.bool().unwrap());
                assert_ne!(update.varint().unwrap(), 0); // sky mask
                assert_ne!(update.varint().unwrap(), 0); // block mask
            } else {
                assert_eq!(preview.packets.len(), 1);
                // The runtime Update Light body and combined MapChunk must
                // contain the same complete light payload after their headers.
                // Both negative fixture coordinates occupy five VarInt bytes.
                assert!(body.ends_with(&expected_update[10..]));
                assert_eq!(update.varint().unwrap(), 1); // sky mask longs
                assert_ne!(update.u64().unwrap(), 0);
                assert_eq!(update.varint().unwrap(), 1); // block mask longs
                assert_ne!(update.u64().unwrap(), 0);
            }
        }
    }

    #[test]
    fn owned_coast_exports_one_new_region_and_never_opens_existing_file() {
        use crate::{
            anvil::{ChunkPayload, Compression, RegionFile, RegionPos},
            chunk_nbt::ChunkNbt,
        };
        use morecore_data::BlockState;

        let (pos, snapshots) = coast_snapshots();
        let records = snapshots.map(|chunk| ChunkNbt::from_chunk(chunk).encode().unwrap());
        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let scratch =
            std::env::temp_dir().join(format!("morecore-owned-coast-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&scratch).unwrap();
        let scratch = Scratch(scratch.canonicalize().unwrap());
        let region_pos = RegionPos::from_chunk(pos);
        let path = scratch.0.join(region_pos.file_name());
        let export = || {
            export_owned_overworld_coast_region(
                &path,
                pos,
                std::array::from_fn(|i| records[i].as_slice()),
                |_| Some(Biomes),
                |_| Some(Noise),
                |_| Some(InitializeLight),
            )
        };
        std::fs::write(&path, []).unwrap();
        assert!(matches!(export(), Err(OwnedCoastExportError::Io(error))
            if error.kind() == std::io::ErrorKind::AlreadyExists));
        assert_eq!(std::fs::metadata(&path).unwrap().len(), 0);
        std::fs::remove_file(&path).unwrap();
        export().unwrap();
        let mut region = RegionFile::open(&path, region_pos).unwrap();
        let record = region.read_chunk(pos).unwrap().unwrap();
        assert_eq!(record.compression, Compression::Uncompressed);
        let ChunkPayload::Inline(bytes) = record.payload else {
            panic!("expected terrain inline");
        };
        let dim = morecore_types::Dimension::Overworld;
        let plains = morecore_data::biome_by_name("plains").unwrap();
        let imported = ChunkNbt::decode(&bytes, pos, dim.min_y(), dim.height(), plains).unwrap();
        assert_eq!(
            imported.chunk().block(-9, 71, -8),
            BlockState::default_of("grass_block").unwrap()
        );
        assert_eq!(
            imported.chunk().block(-8, 62, -8),
            BlockState::parse("water[level=0]").unwrap()
        );
        let original = std::fs::read(&path).unwrap();
        assert!(matches!(export(), Err(OwnedCoastExportError::Io(error))
            if error.kind() == std::io::ErrorKind::AlreadyExists));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let recovered = read_owned_overworld_coast_region(&path, pos).unwrap();
        assert_eq!(
            recovered.block(-9, 71, -8),
            BlockState::default_of("grass_block").unwrap()
        );
        assert_eq!(
            recovered.block(-8, 62, -8),
            BlockState::parse("water[level=0]").unwrap()
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn owned_coast_region_intake_rejects_extra_slots_without_touching_region() {
        use crate::{
            anvil::{Compression, RegionFile, RegionPos},
            chunk_nbt::ChunkNbt,
        };

        struct Scratch(std::path::PathBuf);
        impl Drop for Scratch {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let scratch =
            std::env::temp_dir().join(format!("morecore-intake-coast-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&scratch).unwrap();
        let scratch = Scratch(scratch.canonicalize().unwrap());
        let (center, chunks) = coast_snapshots();
        let region_pos = RegionPos::from_chunk(center);
        let path = scratch.0.join(region_pos.file_name());
        let mut region = RegionFile::create_new(&path, region_pos).unwrap();
        for slot in [4, 3] {
            let donor = chunks[slot].clone();
            let pos = donor.pos();
            let bytes = ChunkNbt::from_chunk(donor).encode().unwrap();
            region
                .write_chunk(pos, Compression::Uncompressed, 0, &bytes)
                .unwrap();
        }
        drop(region);
        let original = std::fs::read(&path).unwrap();
        assert!(matches!(
            read_owned_overworld_coast_region(&path, center),
            Err(OwnedCoastIntakeError::RegionShape)
        ));
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[test]
    fn native_stage_read_footprint_never_grants_block_writes() {
        let native = include_str!("../../../tools/datagen/chunk-status-dependencies-1.21.11.txt");
        let center = ChunkPos::new(-8, -9);
        let diagonal = ChunkPos::new(-9, -10);
        let read_only = ChunkPos::new(-8, -11);
        for line in native.lines() {
            let mut fields = line.split(' ');
            let stage = GenerationStage::from_name(fields.next().unwrap()).unwrap();
            let radius = fields.next().unwrap().parse::<i8>().unwrap();
            for x in -2_i32..=2 {
                for z in -2_i32..=2 {
                    let pos = ChunkPos::new(center.x + x, center.z + z);
                    let expected = if radius < 0 {
                        Err(GenerationWriteError::StageCannotWriteBlocks)
                    } else if x.abs().max(z.abs()) > i32::from(radius) {
                        Err(GenerationWriteError::OutsideWriteRadius {
                            pos,
                            radius: radius as u8,
                        })
                    } else {
                        Ok(())
                    };
                    assert_eq!(check_block_write_destinations(stage, center, [pos]), expected);
                }
            }
        }
        check_direct_dependencies(Features, center, |_| Some(Carvers)).unwrap();
        assert_eq!(
            check_block_write_destinations(Features, center, [center, diagonal, read_only]),
            Err(GenerationWriteError::OutsideWriteRadius {
                pos: read_only,
                radius: 1
            }),
        );
        let far = ChunkPos::new(i32::MAX, i32::MIN);
        assert_eq!(
            check_block_write_destinations(Features, center, [far, read_only]),
            Err(GenerationWriteError::OutsideWriteRadius { pos: far, radius: 1 }),
        );
    }

    #[test]
    fn accumulated_generation_dependencies_match_java_and_refuse_missing_outer_starts() {
        let native = include_str!("../../../tools/datagen/chunk-status-dependencies-1.21.11.txt");
        for (status, line) in GenerationStage::ALL.into_iter().zip(native.lines()) {
            let observed = line
                .split(' ')
                .nth(3)
                .unwrap()
                .strip_prefix("accumulated=")
                .unwrap();
            let stages = observed
                .split(',')
                .filter(|name| !name.is_empty())
                .map(|name| GenerationStage::from_name(name).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(status.accumulated(), stages, "{status:?}");
        }
        assert_eq!(native.lines().count(), GenerationStage::ALL.len());
        let center = ChunkPos::new(-8, -9);
        let edge = ChunkPos::new(center.x + 11, center.z + 11);
        let observe = |pos| (pos != edge).then_some(Full);
        assert!(check_direct_dependencies(Full, center, observe).is_ok());
        assert_eq!(
            check_accumulated_dependencies(Full, center, observe),
            Err(GenerationDependencyError::Unsatisfied {
                pos: edge,
                required: StructureStarts,
                actual: None
            })
        );
        let mut visited = 0;
        check_accumulated_dependencies(Full, center, |_| {
            visited += 1;
            Some(Full)
        })
        .unwrap();
        assert_eq!(visited, 23 * 23);
    }

    #[test]
    fn native_generation_direct_dependencies_match_java_radii() {
        let native = include_str!("../../../tools/datagen/chunk-status-dependencies-1.21.11.txt");
        let mut lines = native.lines();
        for status in GenerationStage::ALL {
            let line = lines.next().unwrap();
            let mut fields = line.split(' ');
            assert_eq!(fields.next(), Some(status.name()));
            assert_eq!(
                fields.next().unwrap().parse::<i8>().unwrap(),
                status.block_write_radius().map_or(-1, |radius| radius as i8)
            );
            let direct = fields.next().unwrap().strip_prefix("direct=").unwrap();
            let stages = direct
                .split(',')
                .filter(|name| !name.is_empty())
                .map(|name| GenerationStage::from_name(name).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(stages, status.direct());
            assert!(fields.next().unwrap().starts_with("accumulated="));
            assert!(fields.next().is_none());
        }
        assert!(lines.next().is_none());
        let center = ChunkPos::new(-1, 4);
        let ring_eight = ChunkPos::new(7, 12);
        let mut visited = 0;
        check_direct_dependencies(Features, center, |pos| {
            visited += 1;
            let radius = (pos.x - center.x).abs().max((pos.z - center.z).abs());
            Some(if radius <= 1 { Carvers } else { StructureStarts })
        })
        .unwrap();
        assert_eq!(visited, 17 * 17);
        assert_eq!(
            check_direct_dependencies(Features, center, |pos| {
                if pos == ring_eight { None } else { Some(Full) }
            }),
            Err(DirectDependencyError::Unsatisfied {
                pos: ring_eight,
                required: StructureStarts,
                actual: None
            })
        );
        assert_eq!(
            check_direct_dependencies(Light, center, |pos| Some(if pos == center {
                Light
            } else {
                Features
            })),
            Err(DirectDependencyError::Unsatisfied {
                pos: ChunkPos::new(-2, 3),
                required: InitializeLight,
                actual: Some(Features),
            })
        );
        assert_eq!(
            check_direct_dependencies(StructureStarts, center, |_| None),
            Err(DirectDependencyError::Unsatisfied {
                pos: center,
                required: Empty,
                actual: None
            })
        );
        assert!(check_direct_dependencies(StructureStarts, center, |_| Some(Empty)).is_ok());
        assert_eq!(
            check_direct_dependencies(Features, ChunkPos::new(i32::MAX, 0), |_| panic!(
                "precheck overflow"
            )),
            Err(DirectDependencyError::CoordinateOverflow)
        );
    }
}
