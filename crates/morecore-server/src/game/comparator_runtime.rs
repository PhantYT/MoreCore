//! Loaded-zone, bounded comparator updates. Analog output is session-only;
//! surrounding circuits are deliberately not scanned on startup or chunk load.

use morecore_data::BlockState;
use morecore_types::{BlockPos, ChunkPos, Direction};

use super::block::{chest_pair, comparator_state as comparator};
use super::chest_storage::CHEST_SLOTS;
use super::comparator_power::{ComparatorOutputs, ComparatorTicks, sample_inputs};
use super::{Region, Shared};
use crate::config::ServerConfig;

const HORIZONTAL: [Direction; 4] = [
    Direction::North,
    Direction::East,
    Direction::South,
    Direction::West,
];

#[derive(Default)]
pub(super) struct ComparatorRuntime {
    ticks: ComparatorTicks,
    outputs: ComparatorOutputs,
    recheck: bool,
}

impl ComparatorRuntime {
    pub fn split_off(&mut self, mut moving: impl FnMut(BlockPos) -> bool) -> Self {
        self.recheck = true;
        Self {
            ticks: self.ticks.split_off(&mut moving),
            outputs: self.outputs.split_off(moving),
            recheck: true,
        }
    }

    pub fn absorb(&mut self, other: Self) {
        self.ticks.absorb(other.ticks);
        self.outputs.absorb(other.outputs);
        self.recheck = true;
    }

    pub fn unload(&mut self, gone: &[ChunkPos]) {
        if gone.is_empty() {
            return;
        }
        let gone: rustc_hash::FxHashSet<_> = gone.iter().copied().collect();
        self.ticks.discard_where(|pos| gone.contains(&pos.chunk()));
        self.outputs.discard_where(|pos| gone.contains(&pos.chunk()));
        self.recheck = true;
    }

    pub fn invalidate(&mut self, pos: BlockPos, old: BlockState, new: BlockState) {
        if comparator::input_direction(old).is_some()
            && comparator::input_direction(old) != comparator::input_direction(new)
        {
            self.ticks.cancel(pos);
            self.outputs.remove(pos);
        }
    }
}

impl Region {
    fn loaded_comparator_block(&self, pos: BlockPos) -> Option<BlockState> {
        self.may_use(pos.chunk()).then(|| self.chunks.block(pos))?
    }

    /// The analog source emits only at its aligned output; no synthetic level
    /// is inferred from a loaded comparator's powered bit.
    pub(super) fn comparator_strength_at(
        &self,
        pos: BlockPos,
        state: BlockState,
        toward: Direction,
    ) -> Option<u8> {
        (comparator::output_direction(state) == Some(toward)
            && self.loaded_comparator_block(pos) == Some(state))
        .then(|| self.comparators.outputs.get(pos, state))
        .flatten()
    }

    fn sample_comparator_chest(&self, config: &ServerConfig, pos: BlockPos, state: BlockState) -> Option<u8> {
        if config.persistent_world || !config.experimental_chests || !config.experimental_chest_transfer {
            return None;
        }
        let mut slots = [None; CHEST_SLOTS * 2];
        let count = if state.get("type") == Some("single") {
            if let Some(storage) = self.chests.get(&pos) {
                slots[..CHEST_SLOTS].copy_from_slice(storage.slots());
            }
            CHEST_SLOTS
        } else {
            if !config.experimental_double_chests {
                return None;
            }
            let partner_pos = pos.relative(chest_pair::adjacent_half(state)?);
            let partner = self.loaded_comparator_block(partner_pos)?;
            let pair = chest_pair::verify_pair(pos, state, partner_pos, partner)?;
            for (p, side) in pair.into_iter().zip(slots.chunks_exact_mut(CHEST_SLOTS)) {
                if let Some(storage) = self.chests.get(&p) {
                    side.copy_from_slice(storage.slots());
                }
            }
            CHEST_SLOTS * 2
        };
        comparator::chest_signal(&slots[..count])
    }

    fn comparator_target(&self, config: &ServerConfig, pos: BlockPos, state: BlockState) -> Option<u8> {
        let inputs = sample_inputs(
            state,
            |side| {
                let source = self
                    .loaded_comparator_block(pos.relative(side))
                    .filter(|source| source.is_valid())?;
                let name = source.block().name;
                Some(
                    if (name == "redstone_wire" && !config.experimental_flat_wire)
                        || (name == "repeater" && !config.experimental_repeaters)
                    {
                        BlockState::AIR
                    } else {
                        source
                    },
                )
            },
            |side, source| self.comparator_strength_at(pos.relative(side), source, side.opposite()),
            |side, source| self.sample_comparator_chest(config, pos.relative(side), source),
        )?;
        Some(comparator::output(
            comparator::mode(state)?,
            inputs.rear,
            inputs.left,
            inputs.right,
        ))
    }

    /// Collect nearby loaded comparators and let the delayed tick resample.
    /// Two horizontal hops also reach a comparator watching the other half of
    /// a double chest. Neither scheduling nor sampling materializes chunks.
    pub(super) fn refresh_comparators(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        if !ctx.config.experimental_comparators || changed.is_empty() || changed.len() > 32 {
            return;
        }
        let mut candidates = Vec::new();
        for &(pos, _) in changed {
            candidates.push(pos);
            for direction in HORIZONTAL {
                let neighbor = pos.relative(direction);
                candidates.push(neighbor);
                if ctx.config.experimental_double_chests {
                    candidates.extend(HORIZONTAL.map(|side| neighbor.relative(side)));
                }
            }
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            if let Some(state) = self.loaded_comparator_block(pos) {
                self.comparators.ticks.schedule(ctx.tick, pos, state);
            }
        }
    }

    pub(super) fn tick_comparators(&mut self, ctx: &Shared<'_>) {
        if std::mem::take(&mut self.comparators.recheck) {
            for pos in self.comparators.outputs.positions() {
                if let Some(state) = self.loaded_comparator_block(pos) {
                    self.comparators.ticks.schedule(ctx.tick, pos, state);
                }
            }
        }
        for job in self.comparators.ticks.take_due(ctx.tick, 64) {
            let Some(state) = self
                .loaded_comparator_block(job.pos)
                .filter(|state| job.matches(*state))
            else {
                self.comparators.outputs.remove(job.pos);
                continue;
            };
            let old = self.comparators.outputs.get(job.pos, state);
            let Some(target) = self.comparator_target(ctx.config, job.pos, state) else {
                // Incomplete samples are not a zero signal. Retire our last
                // known analog strength without overwriting the block state.
                if old.is_some() {
                    self.comparators.outputs.remove(job.pos);
                    self.refresh_direct_lamps(ctx, &[(job.pos, state)]);
                    self.refresh_comparators(ctx, &[(job.pos, state)]);
                }
                continue;
            };
            let powered = target > 0;
            if old == Some(target) && comparator::powered(state) == Some(powered) {
                continue;
            }
            let Some(new_state) = comparator::set_powered(state, powered) else {
                continue;
            };
            if !self.comparators.outputs.set(job.pos, state, target) {
                continue;
            }
            if new_state != state {
                if !self.change_blocks(ctx, &[(job.pos, new_state)], None) {
                    self.comparators.outputs.remove(job.pos);
                    if let Some(old) = old {
                        self.comparators.outputs.set(job.pos, state, old);
                    }
                }
            } else {
                self.refresh_direct_lamps(ctx, &[(job.pos, state)]);
                self.refresh_comparators(ctx, &[(job.pos, state)]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> BlockState {
        BlockState::parse("comparator[facing=north]").unwrap()
    }

    #[test]
    fn split_merge_and_unload_move_work_with_its_actual_chunk() {
        let mut left = ComparatorRuntime::default();
        let a = BlockPos::new(0, 80, 0);
        let b = BlockPos::new(16, 80, 0);
        let state = state();
        assert!(left.ticks.schedule(1, a, state));
        assert!(left.ticks.schedule(2, b, state));
        assert!(left.outputs.set(a, state, 6));
        assert!(left.outputs.set(b, state, 13));
        let mut right = left.split_off(|pos| pos.chunk() == b.chunk());
        assert_eq!(left.outputs.get(a, state), Some(6));
        assert_eq!(left.outputs.get(b, state), None);
        assert_eq!(right.outputs.get(b, state), Some(13));
        assert_eq!(right.outputs.get(a, state), None);
        assert_eq!(left.ticks.take_due(3, 5)[0].pos, a);
        assert!(right.ticks.take_due(3, 5).is_empty());
        left.absorb(right);
        assert_eq!(left.outputs.get(b, state), Some(13));
        assert_eq!(left.ticks.take_due(4, 5)[0].pos, b);
        assert!(left.ticks.schedule(5, b, state));
        left.unload(&[b.chunk()]);
        assert_eq!(left.outputs.get(a, state), Some(6));
        assert_eq!(left.outputs.get(b, state), None);
        assert!(left.ticks.take_due(100, 5).is_empty());
        assert!(left.recheck);
    }

    #[test]
    fn same_facing_mode_preserves_output_but_replacement_clears_work() {
        let mut runtime = ComparatorRuntime::default();
        let pos = BlockPos::new(5, 80, 4);
        let state = state();
        let changed = comparator::cycle_mode(state).unwrap();
        assert!(runtime.outputs.set(pos, state, 10));
        assert!(runtime.ticks.schedule(1, pos, state));
        runtime.invalidate(pos, state, changed);
        assert_eq!(runtime.outputs.get(pos, changed), Some(10));
        runtime.invalidate(pos, changed, BlockState::AIR);
        assert_eq!(runtime.outputs.get(pos, state), None);
        assert!(runtime.ticks.take_due(100, 5).is_empty());
    }
}
