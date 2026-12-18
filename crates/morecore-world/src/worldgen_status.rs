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

#[cfg(test)]
mod tests {
    use super::*;
    use GenerationStage::*;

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
