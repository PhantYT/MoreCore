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
        }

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
}
