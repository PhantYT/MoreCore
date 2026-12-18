//! Offline references from already known valid Nether complex starts, not starts generation.

use morecore_types::ChunkPos;

use crate::worldgen_structure_candidates::NetherComplexStructure;

const RADIUS: i32 = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetherComplexStartBounds {
    kind: NetherComplexStructure,
    min_x: i32,
    min_z: i32,
    max_x: i32,
    max_z: i32,
}

impl NetherComplexStartBounds {
    /// Final horizontal bounds from a known valid start, including any terrain adjustment.
    pub fn new(kind: NetherComplexStructure, min_x: i32, min_z: i32, max_x: i32, max_z: i32) -> Option<Self> {
        (min_x <= max_x && min_z <= max_z).then_some(Self {
            kind,
            min_x,
            min_z,
            max_x,
            max_z,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetherComplexReferences {
    pub fortress: Vec<i64>,
    pub bastion: Vec<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReferenceAdmissionError {
    CoordinateOverflow,
    MissingStartsObservation(ChunkPos),
    SelectedStartUnavailable(ChunkPos),
}

/// A selection made by the starts stage, independent of reference collection.
/// Fortress bounds may be derived from its native piece plan; unsupported
/// Bastion geometry must be provided as finalized bounds by the caller.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectedNetherComplexStart {
    Fortress,
    ObservedBastion(NetherComplexStartBounds),
}

/// Generate the bounds of already selected Fortress starts when they are
/// encountered in the native reference window. Does not select a winner or
/// use a biome gate as evidence that a Bastion was actually generated.
/// A malformed selection rejects the entire reference result.
pub fn collect_selected_nether_complex_references(
    seed: i64,
    target: ChunkPos,
    mut observe: impl FnMut(ChunkPos) -> Option<Option<SelectedNetherComplexStart>>,
) -> Result<NetherComplexReferences, ReferenceAdmissionError> {
    use crate::worldgen_structure_candidates::nether_fortress_height_plan;
    let mut invalid = None;
    let references = collect_nether_complex_references(target, |source| {
        let Some(selection) = observe(source)? else {
            return Some(None);
        };
        let bounds = match selection {
            SelectedNetherComplexStart::Fortress => {
                nether_fortress_height_plan(seed, source).and_then(|plan| {
                    NetherComplexStartBounds::new(
                        NetherComplexStructure::Fortress,
                        plan.min[0],
                        plan.min[2],
                        plan.max[0],
                        plan.max[2],
                    )
                })
            }
            SelectedNetherComplexStart::ObservedBastion(bounds) => {
                (bounds.kind == NetherComplexStructure::BastionRemnant).then_some(bounds)
            }
        };
        if bounds.is_none() {
            invalid = Some(source);
        }
        bounds.map(Some)
    });
    if let Some(source) = invalid {
        return Err(ReferenceAdmissionError::SelectedStartUnavailable(source));
    }
    references
}

pub fn signed_reference_key(pos: ChunkPos) -> i64 {
    (u64::from(pos.x as u32) | (u64::from(pos.z as u32) << 32)) as i64
}

/// The callback is a read-only observation of the completed starts stage.
/// None is missing input (not a known empty chunk); Some(None) is a
/// completed observation with no valid start from this structure set.
/// No returned reference is published if any of the 289 observations is absent.
pub fn collect_nether_complex_references(
    target: ChunkPos,
    mut observe: impl FnMut(ChunkPos) -> Option<Option<NetherComplexStartBounds>>,
) -> Result<NetherComplexReferences, ReferenceAdmissionError> {
    let overflow = ReferenceAdmissionError::CoordinateOverflow;
    let x_range =
        target.x.checked_sub(RADIUS).ok_or(overflow)?..=target.x.checked_add(RADIUS).ok_or(overflow)?;
    let z_range =
        target.z.checked_sub(RADIUS).ok_or(overflow)?..=target.z.checked_add(RADIUS).ok_or(overflow)?;
    let x0 = target.x.checked_mul(16).ok_or(overflow)?;
    let z0 = target.z.checked_mul(16).ok_or(overflow)?;
    let x1 = x0.checked_add(15).ok_or(overflow)?;
    let z1 = z0.checked_add(15).ok_or(overflow)?;
    let mut result = NetherComplexReferences::default();
    for x in x_range {
        for z in z_range.clone() {
            let from = ChunkPos::new(x, z);
            let Some(start) = observe(from).ok_or(ReferenceAdmissionError::MissingStartsObservation(from))?
            else {
                continue;
            };
            if start.max_x >= x0 && start.min_x <= x1 && start.max_z >= z0 && start.min_z <= z1 {
                let keys = match start.kind {
                    NetherComplexStructure::Fortress => &mut result.fortress,
                    NetherComplexStructure::BastionRemnant => &mut result.bastion,
                };
                keys.push(signed_reference_key(from));
            }
        }
    }
    result.fortress.sort_unstable();
    result.bastion.sort_unstable();
    Ok(result)
}

/// Collect references for an owned 3×3 tile of target chunks, in row-major
/// order (X varies fastest). The union of their starts neighborhoods is read
/// once, X outer and Z inner, so all nine results share the same 361 observed
/// sources. Validation or any missing source rejects the entire result.
pub fn collect_nether_complex_reference_tile(
    center: ChunkPos,
    mut observe: impl FnMut(ChunkPos) -> Option<Option<NetherComplexStartBounds>>,
) -> Result<[NetherComplexReferences; 9], ReferenceAdmissionError> {
    const REACH: i32 = RADIUS + 1;
    const WIDTH: usize = (2 * REACH + 1) as usize;
    let overflow = ReferenceAdmissionError::CoordinateOverflow;
    let left = center.x.checked_sub(REACH).ok_or(overflow)?;
    let right = center.x.checked_add(REACH).ok_or(overflow)?;
    let top = center.z.checked_sub(REACH).ok_or(overflow)?;
    let bottom = center.z.checked_add(REACH).ok_or(overflow)?;
    for coordinate in [center.x, center.z] {
        coordinate
            .checked_sub(1)
            .and_then(|v| v.checked_mul(16))
            .ok_or(overflow)?;
        coordinate
            .checked_add(1)
            .and_then(|v| v.checked_mul(16))
            .and_then(|v| v.checked_add(15))
            .ok_or(overflow)?;
    }
    let mut starts = Vec::with_capacity(WIDTH * WIDTH);
    for x in left..=right {
        for z in top..=bottom {
            let from = ChunkPos::new(x, z);
            starts.push(observe(from).ok_or(ReferenceAdmissionError::MissingStartsObservation(from))?);
        }
    }
    let mut results = std::array::from_fn(|_| NetherComplexReferences::default());
    for (i, result) in results.iter_mut().enumerate() {
        let target = ChunkPos::new(center.x + (i % 3) as i32 - 1, center.z + (i / 3) as i32 - 1);
        *result = collect_nether_complex_references(target, |from| {
            let index = (from.x - left) as usize * WIDTH + (from.z - top) as usize;
            starts.get(index).copied()
        })?;
    }
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_fortress_references_observe_full_radius_and_inclusive_overlap() {
        let native = include_str!("../../../tools/datagen/nether-structure-references-1.21.11.txt");
        let mut lines = native.lines();
        let mut origin = lines.next().unwrap().split(' ');
        assert_eq!(origin.next(), Some("source"));
        let [sx, sz, min_x, min_z, max_x, max_z, key]: [i64; 7] = origin
            .map(|w| w.parse().unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let source = ChunkPos::new(sx as i32, sz as i32);
        let bounds = NetherComplexStartBounds::new(
            NetherComplexStructure::Fortress,
            min_x as i32,
            min_z as i32,
            max_x as i32,
            max_z as i32,
        )
        .unwrap();
        assert_eq!(signed_reference_key(source), key);
        for line in lines {
            let fields = line.split(' ').collect::<Vec<_>>();
            assert_eq!(fields.len(), 5);
            let target = ChunkPos::new(fields[0].parse().unwrap(), fields[1].parse().unwrap());
            let mut reads = Vec::new();
            let refs = collect_nether_complex_references(target, |pos| {
                reads.push(pos);
                Some((pos == source).then_some(bounds))
            })
            .unwrap();
            assert_eq!(reads.len(), fields[2].parse::<usize>().unwrap());
            assert_eq!(reads.first(), Some(&ChunkPos::new(target.x - 8, target.z - 8)));
            assert_eq!(reads.last(), Some(&ChunkPos::new(target.x + 8, target.z + 8)));
            assert_eq!(reads.contains(&source), fields[3] == "read");
            if fields[4] == "none" {
                assert!(refs.fortress.is_empty());
            } else {
                assert_eq!(refs.fortress, [fields[4].parse::<i64>().unwrap()]);
            }
            assert!(refs.bastion.is_empty());
            let selected = collect_selected_nether_complex_references(0, target, |pos| {
                Some((pos == source).then_some(SelectedNetherComplexStart::Fortress))
            })
            .unwrap();
            assert_eq!(selected, refs);
        }

        let observed_bastion = NetherComplexStartBounds {
            kind: NetherComplexStructure::BastionRemnant,
            ..bounds
        };
        let bastion = collect_selected_nether_complex_references(0, source, |pos| {
            Some((pos == source).then_some(SelectedNetherComplexStart::ObservedBastion(observed_bastion)))
        })
        .unwrap();
        assert_eq!(bastion.bastion, [key]);
        assert!(bastion.fortress.is_empty());
        let wrong_start = ChunkPos::new(source.x + 1, source.z);
        assert_eq!(
            collect_selected_nether_complex_references(0, source, |pos| {
                Some((pos == wrong_start).then_some(SelectedNetherComplexStart::Fortress))
            }),
            Err(ReferenceAdmissionError::SelectedStartUnavailable(wrong_start))
        );
        assert_eq!(
            collect_selected_nether_complex_references(0, source, |pos| {
                Some((pos == source).then_some(SelectedNetherComplexStart::ObservedBastion(bounds)))
            }),
            Err(ReferenceAdmissionError::SelectedStartUnavailable(source))
        );
        let missing = ChunkPos::new(source.x + 8, source.z + 8);
        assert_eq!(
            collect_nether_complex_references(source, |pos| {
                if pos == missing {
                    None
                } else {
                    Some((pos == source).then_some(bounds))
                }
            }),
            Err(ReferenceAdmissionError::MissingStartsObservation(missing))
        );
        assert_eq!(
            collect_nether_complex_references(ChunkPos::new(i32::MAX, 0), |_| panic!("precheck overflow")),
            Err(ReferenceAdmissionError::CoordinateOverflow)
        );
    }

    #[test]
    fn native_reference_tile_reuses_union_and_preserves_every_target() {
        let witness = include_str!("../../../tools/datagen/nether-structure-references-1.21.11.txt");
        let fields = witness
            .lines()
            .next()
            .unwrap()
            .split_ascii_whitespace()
            .skip(1)
            .map(|word| word.parse::<i64>().unwrap())
            .collect::<Vec<_>>();
        let source = ChunkPos::new(fields[0] as i32, fields[1] as i32);
        let bounds = NetherComplexStartBounds::new(
            NetherComplexStructure::Fortress,
            fields[2] as i32,
            fields[3] as i32,
            fields[4] as i32,
            fields[5] as i32,
        )
        .unwrap();
        for row in witness.lines().skip(1) {
            let fields: Vec<_> = row.split_ascii_whitespace().collect();
            let center = ChunkPos::new(fields[0].parse().unwrap(), fields[1].parse().unwrap());
            let mut visits = Vec::new();
            let tile = collect_nether_complex_reference_tile(center, |pos| {
                visits.push(pos);
                Some((pos == source).then_some(bounds))
            })
            .unwrap();
            let expected_visits: Vec<_> = (center.x - 9..=center.x + 9)
                .flat_map(|x| (center.z - 9..=center.z + 9).map(move |z| ChunkPos::new(x, z)))
                .collect();
            assert_eq!(visits.len(), 361);
            assert_eq!(visits, expected_visits);
            let native_keys: Vec<i64> = fields[4].parse().ok().into_iter().collect();
            assert_eq!(tile[4].fortress, native_keys);
            for (i, refs) in tile.into_iter().enumerate() {
                let target = ChunkPos::new(center.x + (i % 3) as i32 - 1, center.z + (i / 3) as i32 - 1);
                let independent =
                    collect_nether_complex_references(target, |pos| Some((pos == source).then_some(bounds)))
                        .unwrap();
                assert_eq!(refs, independent);
            }
        }
        let missing = ChunkPos::new(source.x + 9, source.z + 9);
        let result = collect_nether_complex_reference_tile(source, |pos| (pos != missing).then_some(None));
        assert_eq!(
            result,
            Err(ReferenceAdmissionError::MissingStartsObservation(missing))
        );
        let edge = ChunkPos::new(i32::MAX.div_euclid(16), 0);
        let result = collect_nether_complex_reference_tile(edge, |_| panic!("precheck overflow"));
        assert_eq!(result, Err(ReferenceAdmissionError::CoordinateOverflow));
    }
}
