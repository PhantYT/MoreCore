//! Runtime for exact End gateway links in imported terrain. Neither detection nor landing checks
//! request a chunk, search outer islands, or create missing blocks.

use morecore_data::BlockState;
use morecore_types::BlockPos;
use morecore_world::state::StateInfo;

const BORDER: i32 = 29_999_984;
const COOLDOWN_TICKS: u64 = 40;

/// Sample only loaded cells actually overlapped by the standing/crouched body,
/// starting at the center column. A body can touch an adjacent chunk.
fn contact_cells([x, y, z]: [f64; 3], sneaking: bool) -> impl Iterator<Item = BlockPos> {
    let in_bounds = x.is_finite()
        && y.is_finite()
        && z.is_finite()
        && x.abs() < f64::from(BORDER)
        && z.abs() < f64::from(BORDER)
        && (0.0..256.0).contains(&y);
    let columns = move |v| {
        super::portal::touched_columns(v)
            .into_iter()
            .flatten()
            .filter(|&cell| cell.unsigned_abs() < BORDER as u32)
    };
    let feet = y.floor() as i32;
    let height = if sneaking { 1.5 } else { 1.8 };
    // Top just touching a cell boundary does not overlap that cell.
    let top_exclusive = (y + height).ceil().min(256.0) as i32;
    in_bounds
        .then_some(x)
        .into_iter()
        .flat_map(columns)
        .flat_map(move |bx| {
            columns(z).flat_map(move |bz| (feet..top_exclusive).map(move |py| BlockPos::new(bx, py, bz)))
        })
}

/// Outer None is an incomplete contact observation, not a confirmed exit.
pub(super) fn sample_contact(
    pos: [f64; 3],
    sneaking: bool,
    mut block: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<Option<BlockPos>> {
    let mut observed = false;
    let mut unknown = false;
    for cell in contact_cells(pos, sneaking) {
        let Some(state) = block(cell).filter(|s| s.is_valid()) else {
            unknown = true;
            continue;
        };
        observed = true;
        if state.block().name == "end_gateway" {
            return Some(Some(cell));
        }
    }
    (observed && !unknown).then_some(None)
}

#[cfg(test)]
fn contact(
    pos: [f64; 3],
    sneaking: bool,
    block: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<BlockPos> {
    sample_contact(pos, sneaking, block).flatten()
}

pub(super) fn exact_landing(
    source: BlockPos,
    target: BlockPos,
    mut block: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<[f64; 3]> {
    if source == target
        || target.x.unsigned_abs() >= BORDER as u32
        || target.z.unsigned_abs() >= BORDER as u32
        || !(1..255).contains(&target.y)
    {
        return None;
    }
    // A gateway is non-solid in either body cell. The normal arrival guard
    // uses contact() so a reciprocal link still needs exit and cooldown.
    let clear = |s: BlockState| s.is_valid() && (s.is_air() || s.block().name == "end_gateway");
    if !clear(block(target)?) || !clear(block(BlockPos::new(target.x, target.y + 1, target.z))?) {
        return None;
    }
    let floor = block(BlockPos::new(target.x, target.y - 1, target.z))?;
    let info = StateInfo::of(floor.0);
    if !info.blocks_motion()
        || info.has_fluid()
        || info.light_filter() != 15
        || floor.block().name == "magma_block"
    {
        return None;
    }
    Some([
        f64::from(target.x) + 0.5,
        f64::from(target.y),
        f64::from(target.z) + 0.5,
    ])
}

/// A player arriving inside a reciprocal gateway must leave it and wait out the cooldown
/// before it can fire again.
pub(super) struct Passage {
    unlock: u64,
    needs_exit: bool,
}

impl Passage {
    pub fn start(tick: u64) -> Self {
        Self {
            unlock: tick.saturating_add(COOLDOWN_TICKS),
            needs_exit: true,
        }
    }

    pub fn retry_after(tick: u64) -> Self {
        Self {
            unlock: tick.saturating_add(COOLDOWN_TICKS),
            needs_exit: false,
        }
    }

    pub fn allows(&mut self, touching: bool, tick: u64) -> bool {
        if !touching {
            self.needs_exit = false;
        }
        !self.needs_exit && tick >= self.unlock
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn unloaded_or_unknown_gateway_contact_cannot_unlock_a_reciprocal_arrival() {
        let position = [0.5, 65.0, 0.5];
        let gateway = BlockPos::new(0, 65, 0);
        let portal = state("end_gateway");
        let mut passage = Passage::start(0);
        for unknown in [None, Some(BlockState(u16::MAX))] {
            let contact = sample_contact(position, false, |p| {
                if p == gateway {
                    unknown
                } else {
                    Some(BlockState::AIR)
                }
            });
            assert_eq!(contact, None);
            if let Some(contact) = contact {
                passage.allows(contact.is_some(), 40);
            }
            assert!(!passage.allows(true, 41));
        }
        let clear = sample_contact(position, false, |_| Some(BlockState::AIR)).unwrap();
        assert_eq!(clear, None);
        passage.allows(clear.is_some(), 42);
        let known = sample_contact(position, false, |p| (p == gateway).then_some(portal)).unwrap();
        assert_eq!(known, Some(gateway));
        assert!(passage.allows(known.is_some(), 43));
    }

    #[test]
    fn loaded_exact_arrival_rejects_bad_records_obstacles_and_missing_chunks() {
        let a = BlockPos::new(0, 64, 0);
        let b = BlockPos::new(-128, 83, 64);
        let blocks = |p: BlockPos| {
            Some(if p.y == b.y - 1 {
                state("end_stone")
            } else {
                BlockState::AIR
            })
        };
        assert_eq!(exact_landing(a, b, blocks), Some([-127.5, 83.0, 64.5]));
        assert!(exact_landing(a, a, blocks).is_none());
        assert!(exact_landing(a, BlockPos::new(i32::MIN, 83, 64), blocks).is_none());
        assert!(exact_landing(a, b, |_| None).is_none());
        assert!(
            exact_landing(a, b, |p| if p.y == b.y + 1 {
                Some(state("stone"))
            } else {
                blocks(p)
            })
            .is_none()
        );
        assert!(
            exact_landing(a, b, |p| if p.y == b.y - 1 {
                Some(state("magma_block"))
            } else {
                blocks(p)
            })
            .is_none()
        );
        assert!(
            exact_landing(a, b, |p| if p == b {
                Some(state("end_gateway"))
            } else {
                blocks(p)
            })
            .is_some()
        );
    }

    #[test]
    fn exact_gateway_arrival_can_touch_a_non_solid_gateway_at_head_height() {
        let source = BlockPos::new(0, 64, 0);
        let target = BlockPos::new(-16, 79, 0);
        let head = BlockPos::new(-16, 80, 0);
        let floor = BlockPos::new(-16, 78, 0);
        let cells = |p| {
            if p == target {
                Some(BlockState::AIR)
            } else if p == head {
                Some(state("end_gateway"))
            } else if p == floor {
                Some(state("end_stone"))
            } else {
                None
            }
        };
        let landing = exact_landing(source, target, cells).unwrap();
        assert_eq!(landing, [-15.5, 79.0, 0.5]);
        assert_eq!(contact(landing, false, cells), Some(head));
        let mut passage = Passage::start(10);
        assert!(!passage.allows(contact(landing, false, cells).is_some(), 50));
        assert!(passage.allows(false, 51));
        assert!(passage.allows(contact(landing, false, cells).is_some(), 52));

        let obstructed = |p| if p == head { Some(state("stone")) } else { cells(p) };
        let unread = |p| if p == head { None } else { cells(p) };
        assert_eq!(exact_landing(source, target, obstructed), None);
        assert_eq!(exact_landing(source, target, unread), None);
    }

    #[test]
    fn gateway_contact_samples_upper_body_only_when_its_occupied_cells_overlap() {
        let pos = [-0.5, 64.25, 15.5];
        let upper = BlockPos::new(-1, 66, 15);
        let standing: Vec<_> = contact_cells(pos, false).collect();
        let crouched: Vec<_> = contact_cells(pos, true).collect();
        assert_eq!(
            standing,
            [BlockPos::new(-1, 64, 15), BlockPos::new(-1, 65, 15), upper]
        );
        assert_eq!(crouched, standing[..2]);
        let gateway = |p| (p == upper).then(|| state("end_gateway"));
        assert_eq!(contact(pos, false, gateway), Some(upper));
        assert_eq!(contact(pos, true, gateway), None);

        assert!(!contact_cells([-0.5, 64.5, 15.5], true).any(|p| p == upper));
        assert_eq!(
            contact_cells([-0.5, 255.8, 15.5], false).collect::<Vec<_>>(),
            [BlockPos::new(-1, 255, 15)]
        );
    }

    #[test]
    fn gateway_contact_samples_a_loaded_body_edge_across_a_chunk_border() {
        let gateway = BlockPos::new(0, 66, 15);
        let edge = [-0.25, 64.25, 15.5];
        assert_ne!(BlockPos::new(-1, 64, 15).chunk(), gateway.chunk());
        let block = |p| (p == gateway).then(|| state("end_gateway"));
        assert_eq!(contact(edge, false, block), Some(gateway));
        assert_eq!(contact(edge, true, block), None);
        assert_eq!(contact([-0.31, edge[1], edge[2]], false, block), None);
        assert_eq!(contact(edge, false, |_| None), None);
        assert_eq!(contact_cells(edge, false).count(), 6);
        assert_eq!(contact_cells([-0.25, 64.25, 15.75], false).count(), 12);
    }

    #[test]
    fn contact_is_exact_and_reciprocal_gateway_requires_exit_and_cooldown() {
        let gateway = |p: BlockPos| (p == BlockPos::new(2, 65, 1)).then(|| state("end_gateway"));
        assert_eq!(
            contact([2.4, 64.8, 1.1], false, gateway),
            Some(BlockPos::new(2, 65, 1))
        );
        assert!(contact([1.65, 64.8, 1.1], false, gateway).is_none());
        assert!(contact([f64::NAN, 64.8, 1.1], false, gateway).is_none());
        let mut passage = Passage::start(10);
        assert!(!passage.allows(true, 50));
        assert!(passage.allows(false, 50));
        assert!(passage.allows(true, 51));
        let mut passage = Passage::start(60);
        assert!(!passage.allows(false, 88));
        assert!(!passage.allows(true, 99));
        assert!(passage.allows(true, 100));
        let mut retry = Passage::retry_after(110);
        assert!(!retry.allows(true, 149));
        assert!(
            retry.allows(true, 150),
            "an unavailable exit may become usable without leaving"
        );
    }
}
