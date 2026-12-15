//! Deterministic foundation for ordinary falling blocks. This module owns only
//! capped deadlines and read-only flight/landing plans. It does not move blocks, start
//! entities, load terrain, or expose a live gameplay mode.

use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::BlockPos;

const DELAY_TICKS: u64 = 2;
pub const MAX_PENDING: usize = 128;
pub const MAX_DUE_PER_TICK: usize = 4;
type CellKey = (i32, i32, i32);
type Deadline = (u64, CellKey);

fn key(pos: BlockPos) -> CellKey {
    (pos.x, pos.y, pos.z)
}

/// Only the first ordinary gravity block families are in scope. Sand-like
/// decorative blocks, anvils and concrete powder are not eligible.
pub fn is_ordinary_gravity(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "sand" | "red_sand" | "gravel")
}

/// The registry's sixteen colored concrete powder states; never concrete.
pub fn is_concrete_powder(state: BlockState) -> bool {
    state.is_valid() && state.block().name.ends_with("_concrete_powder")
}

fn supported_material(state: BlockState) -> bool {
    is_ordinary_gravity(state) || is_concrete_powder(state)
}

fn ordinary_flight_cell(material: BlockState, state: BlockState, water_sources: bool) -> bool {
    state.is_valid()
        && (state.is_air()
            || (water_sources
                && is_ordinary_gravity(material)
                && state.block().name == "water"
                && state.get("level") == Some("0")))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GravityIntent {
    pub source: BlockPos,
    pub expected: BlockState,
    pub due: u64,
}

/// Exact read set for a possible future block→entity transition. A caller
/// must still validate ownership, entities, capacity, and commit atomically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GravityStart {
    pub source: BlockPos,
    pub source_state: BlockState,
    pub below: BlockPos,
    pub below_state: BlockState,
}

impl GravityIntent {
    /// Re-read both known cells at execution time. Only empty air is safe in
    /// this foundation: do not infer free space from fluids, replaceables,
    /// partial blocks, unknown chunks or failed entity-occupancy checks.
    pub fn revalidate(
        self,
        min_y: i32,
        max_y: i32,
        loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
        known_entity_clear: impl FnMut(BlockPos) -> bool,
    ) -> Option<GravityStart> {
        self.revalidate_with_water_sources(min_y, max_y, false, loaded_state, known_entity_clear)
    }

    pub fn revalidate_with_water_sources(
        self,
        min_y: i32,
        max_y: i32,
        water_sources: bool,
        mut loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
        mut known_entity_clear: impl FnMut(BlockPos) -> bool,
    ) -> Option<GravityStart> {
        if !(min_y..=max_y).contains(&self.source.y)
            || self.source.y <= min_y
            || !supported_material(self.expected)
            || loaded_state(self.source) != Some(self.expected)
            || !known_entity_clear(self.source)
        {
            return None;
        }
        let below = BlockPos::new(self.source.x, self.source.y.checked_sub(1)?, self.source.z);
        let below_state = loaded_state(below)?;
        if !ordinary_flight_cell(self.expected, below_state, water_sources) || !known_entity_clear(below) {
            return None;
        }
        Some(GravityStart {
            source: self.source,
            source_state: self.expected,
            below,
            below_state,
        })
    }
}

const FALL_ACCELERATION: f64 = 0.04;
const FALL_DRAG: f64 = 0.98;
// Vanilla EntityType.FALLING_BLOCK has height 0.98F.
const FALL_HEIGHT: f64 = 0.98_f32 as f64;

fn exact_full_support(state: BlockState) -> bool {
    // A verified dry double stone slab is a full cube. Half slabs and
    // explicitly waterlogged states remain outside the landing contract.
    if state.block().name == "stone_slab" {
        return state.get("type") == Some("double") && state.get("waterlogged") == Some("false");
    }
    // Collision metadata is only a non-empty shape indication. Scope the
    // remaining planner cases to proven full cubes, not partial shapes.
    matches!(
        state.block().name,
        "stone"
            | "cobblestone"
            | "dirt"
            | "grass_block"
            | "bedrock"
            | "sand"
            | "red_sand"
            | "gravel"
            | "bricks"
            | "glass"
            | "obsidian"
            | "oak_planks"
            | "stone_bricks"
            | "netherrack"
            | "end_stone"
    )
}

/// One ordinary block in flight; this value retains the block through every
/// deferred step. Construction alone does not remove its source from terrain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GravityFlight {
    origin: BlockPos,
    state: BlockState,
    feet: f64,
    velocity_y: f64,
}

/// Pure result. Committing movement/landing is a separate caller operation:
/// revalidate reads and entity clearance under the same ownership as the write.
#[derive(Clone, Debug, PartialEq)]
pub enum GravityStep {
    /// Keep the previous flight unchanged. No discard or drop is implied.
    Deferred,
    Move {
        next: GravityFlight,
        /// Descending order, one entry per swept cell.
        reads: Vec<(BlockPos, BlockState)>,
    },
    Land {
        target: BlockPos,
        state: BlockState,
        /// Includes exact destination and support reads.
        reads: Vec<(BlockPos, BlockState)>,
    },
}

impl GravityFlight {
    pub fn from_start(start: GravityStart) -> Option<Self> {
        Self::from_start_with_water_sources(start, false)
    }

    pub fn from_start_with_water_sources(start: GravityStart, water_sources: bool) -> Option<Self> {
        if !supported_material(start.source_state)
            || start.source.y.checked_sub(1)? != start.below.y
            || start.below.x != start.source.x
            || start.below.z != start.source.z
            || !ordinary_flight_cell(start.source_state, start.below_state, water_sources)
        {
            return None;
        }
        Some(Self {
            origin: start.source,
            state: start.source_state,
            feet: f64::from(start.source.y),
            velocity_y: 0.0,
        })
    }

    pub fn position(self) -> [f64; 3] {
        [
            f64::from(self.origin.x) + 0.5,
            self.feet,
            f64::from(self.origin.z) + 0.5,
        ]
    }

    pub fn origin(self) -> BlockPos {
        self.origin
    }

    pub fn velocity_y(self) -> f64 {
        self.velocity_y
    }

    /// Plan one unobstructed vertical Java 1.21.11 step: add gravity, sweep,
    /// then damp velocity. Loaded readers must return None for unowned cells;
    /// clearance must account for players/entities, not just block states.
    /// Outside supported terrain (including fluids/partial shapes), defer
    /// rather than overwrite, discard, damage entities, or fabricate drops.
    pub fn step(
        self,
        min_y: i32,
        max_y: i32,
        loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
        known_entity_clear: impl FnMut(BlockPos) -> bool,
    ) -> GravityStep {
        self.step_with_water_sources(min_y, max_y, false, loaded_state, known_entity_clear)
    }

    /// The bounded extension permits only free, exact water sources under
    /// already-active ordinary sand/gravel. No flowing or waterlogged state.
    pub fn step_with_water_sources(
        self,
        min_y: i32,
        max_y: i32,
        water_sources: bool,
        mut loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
        mut known_entity_clear: impl FnMut(BlockPos) -> bool,
    ) -> GravityStep {
        let traversable = |state| ordinary_flight_cell(self.state, state, water_sources);
        let moving_y = self.velocity_y - FALL_ACCELERATION;
        let next_feet = self.feet + moving_y;
        let mut y = (self.feet + FALL_HEIGHT).ceil() as i64 - 1;
        let bottom = next_feet.floor() as i64;
        let mut reads = Vec::new();
        // Private construction and drag bound speed to 2 blocks/tick. i64
        // indices avoid saturating at i32 limits before the height check.
        while y >= bottom {
            if y < i64::from(min_y) || y > i64::from(max_y) {
                return GravityStep::Deferred;
            }
            let pos = BlockPos::new(self.origin.x, y as i32, self.origin.z);
            let Some(state) = loaded_state(pos).filter(|s| s.is_valid()) else {
                return GravityStep::Deferred;
            };
            reads.push((pos, state));
            if traversable(state) {
                if !known_entity_clear(pos) {
                    return GravityStep::Deferred;
                }
            } else {
                let top = y as f64 + 1.0;
                // Complete floor collision only if its top was crossed from
                // above. Everything else is an unsupported or stale sweep.
                if !exact_full_support(state) || top > self.feet || top <= next_feet {
                    return GravityStep::Deferred;
                }
                let Some(&(target, target_state)) = reads.get(reads.len().saturating_sub(2)) else {
                    return GravityStep::Deferred;
                };
                if i64::from(target.y) != y + 1 || !traversable(target_state) {
                    return GravityStep::Deferred;
                }
                return GravityStep::Land {
                    target,
                    state: self.state,
                    reads,
                };
            }
            y -= 1;
        }
        GravityStep::Move {
            next: Self {
                feet: next_feet,
                velocity_y: moving_y * FALL_DRAG,
                ..self
            },
            reads,
        }
    }
}

/// One bounded work list for a region or test fixture. It does not hold
/// tickets or prevent a chunk from unloading before a deadline.
#[derive(Default)]
pub struct GravityQueue {
    allow_powder: bool,
    allow_water_sources: bool,
    ordered: BTreeMap<Deadline, GravityIntent>,
    by_cell: BTreeMap<CellKey, Deadline>,
}

impl GravityQueue {
    pub fn new(allow_powder: bool) -> Self {
        Self {
            allow_powder,
            ..Self::default()
        }
    }

    pub fn with_water_sources(mut self, enabled: bool) -> Self {
        self.allow_water_sources = enabled;
        self
    }

    fn remove(&mut self, cell: CellKey) {
        if let Some(key) = self.by_cell.remove(&cell) {
            self.ordered.remove(&key);
        }
    }

    fn reconsider(
        &mut self,
        pos: BlockPos,
        now: u64,
        min_y: i32,
        max_y: i32,
        loaded_state: &mut impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> bool {
        let cell = key(pos);
        let expected = if (min_y..=max_y).contains(&pos.y) && pos.y > min_y {
            loaded_state(pos).filter(|&state| {
                is_ordinary_gravity(state) || (self.allow_powder && is_concrete_powder(state))
            })
        } else {
            None
        };
        let Some(expected) = expected else {
            self.remove(cell);
            return false;
        };
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        if !loaded_state(below)
            .is_some_and(|state| ordinary_flight_cell(expected, state, self.allow_water_sources))
        {
            self.remove(cell);
            return false;
        }
        if let Some(old) = self.by_cell.get(&cell) {
            if self.ordered[old].expected == expected {
                return false; // Duplicate does not push an existing deadline back.
            }
            self.remove(cell); // A different block at this position needs its own delay.
        }
        if self.ordered.len() >= MAX_PENDING {
            return false;
        }
        let Some(due) = now.checked_add(DELAY_TICKS) else {
            return false;
        };
        let deadline = (due, cell);
        self.by_cell.insert(cell, deadline);
        self.ordered.insert(
            deadline,
            GravityIntent {
                source: pos,
                expected,
                due,
            },
        );
        true
    }

    /// Consider placement at the changed cell and loss of support immediately
    /// above it. Only a caller's known terrain reads are used.
    pub fn note_change(
        &mut self,
        changed: BlockPos,
        now: u64,
        min_y: i32,
        max_y: i32,
        mut loaded_state: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> usize {
        let placed = self.reconsider(changed, now, min_y, max_y, &mut loaded_state);
        let above = changed.y.checked_add(1).is_some_and(|y| {
            self.reconsider(
                BlockPos::new(changed.x, y, changed.z),
                now,
                min_y,
                max_y,
                &mut loaded_state,
            )
        });
        usize::from(placed) + usize::from(above)
    }

    /// The caller invokes this once per simulation tick. Stable coordinate
    /// ordering resolves equal deadlines; remaining due work stays queued.
    pub fn take_due(&mut self, now: u64) -> [Option<GravityIntent>; MAX_DUE_PER_TICK] {
        std::array::from_fn(|_| {
            let (&(tick, cell), _) = self.ordered.first_key_value()?;
            if tick > now {
                return None;
            }
            let (_, entry) = self.ordered.pop_first()?;
            self.by_cell.remove(&cell);
            Some(entry)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    fn flight(y: i32) -> GravityFlight {
        GravityFlight::from_start(GravityStart {
            source: BlockPos::new(-3, y, 4),
            source_state: block("red_sand"),
            below: BlockPos::new(-3, y - 1, 4),
            below_state: BlockState::AIR,
        })
        .unwrap()
    }

    #[test]
    fn flight_matches_java_acceleration_before_move_then_drag() {
        let mut f = flight(8);
        for (feet, speed) in [(7.96, -0.0392), (7.8808, -0.077616), (7.763184, -0.11526368)] {
            let GravityStep::Move { next, reads } = f.step(0, 100, |_| Some(BlockState::AIR), |_| true)
            else {
                panic!("clear column must descend")
            };
            assert_eq!(next.position()[0], -2.5);
            assert_eq!(next.position()[2], 4.5);
            assert!((next.position()[1] - feet).abs() < 1e-12);
            assert!((next.velocity_y() - speed).abs() < 1e-12);
            assert!(reads.windows(2).all(|p| p[0].0.y == p[1].0.y + 1));
            f = next;
        }
    }

    #[test]
    fn flight_sweeps_at_speed_without_tunneling_and_keeps_exact_landing_read_set() {
        let f = GravityFlight {
            feet: 8.3,
            velocity_y: -1.5,
            ..flight(10)
        };
        let terrain = |p: BlockPos| Some(if p.y == 7 { block("stone") } else { BlockState::AIR });
        let GravityStep::Land { target, state, reads } = f.step(0, 100, terrain, |_| true) else {
            panic!("solid floor must stop even a multi-cell step")
        };
        assert_eq!(target, BlockPos::new(-3, 8, 4));
        assert_eq!(state, block("red_sand"));
        assert_eq!(reads.iter().map(|(p, _)| p.y).collect::<Vec<_>>(), vec![9, 8, 7]);
        assert_eq!(reads[1].1, BlockState::AIR);
        assert_eq!(reads[2].1, block("stone"));
        assert_eq!(f.step(0, 100, terrain, |p| p.y != 8), GravityStep::Deferred);
        assert_eq!(f.step(0, 100, terrain, |p| p.y != 9), GravityStep::Deferred);
    }

    #[test]
    fn exact_water_source_is_consistent_across_schedule_and_admission() {
        let source = BlockPos::new(0, 8, 0);
        let below = BlockPos::new(0, 7, 0);
        let read = |material, liquid| {
            move |pos| {
                Some(if pos == source {
                    material
                } else if pos == below {
                    liquid
                } else {
                    BlockState::AIR
                })
            }
        };
        let sand = block("sand");
        let water = block("water[level=0]");
        let terrain = read(sand, water);
        let mut off = GravityQueue::new(true);
        assert_eq!(off.note_change(source, 10, 0, 30, terrain), 0);
        let mut on = GravityQueue::new(true).with_water_sources(true);
        assert_eq!(on.note_change(source, 10, 0, 30, terrain), 1);
        assert!(on.take_due(11).into_iter().all(|due| due.is_none()));
        let intent = on.take_due(12).into_iter().flatten().next().unwrap();
        assert_eq!(intent.revalidate(0, 30, terrain, |_| true), None);
        let start = intent
            .revalidate_with_water_sources(0, 30, true, terrain, |_| true)
            .unwrap();
        assert!(GravityFlight::from_start(start).is_none());
        assert!(GravityFlight::from_start_with_water_sources(start, true).is_some());
        assert_eq!(
            intent.revalidate_with_water_sources(0, 30, true, terrain, |pos| pos != below),
            None
        );
        assert_eq!(
            intent.revalidate_with_water_sources(
                0,
                30,
                true,
                |pos| (pos != below).then(|| terrain(pos).unwrap()),
                |_| true
            ),
            None
        );
        for liquid in [
            "water[level=3]",
            "water[level=8]",
            "lava",
            "oak_slab[type=top,waterlogged=true]",
        ] {
            let replaced = read(sand, block(liquid));
            assert_eq!(on.note_change(source, 14, 0, 30, replaced), 0);
            assert_eq!(
                intent.revalidate_with_water_sources(0, 30, true, replaced, |_| true),
                None
            );
        }
        assert_eq!(
            on.note_change(source, 14, 0, 30, read(block("lime_concrete_powder"), water)),
            0
        );
    }

    #[test]
    fn ordinary_flight_lands_in_exact_water_source_only_when_opted_in() {
        let flight = GravityFlight {
            feet: 8.3,
            velocity_y: -1.5,
            ..flight(10)
        };
        let terrain = |fluid| {
            move |pos: BlockPos| {
                Some(match pos.y {
                    7 => block("stone"),
                    8 => fluid,
                    _ => BlockState::AIR,
                })
            }
        };
        let source = block("water[level=0]");
        let wet = terrain(source);
        let GravityStep::Land { target, state, reads } =
            flight.step_with_water_sources(0, 100, true, wet, |_| true)
        else {
            panic!("ordinary flight should replace one source on known floor");
        };
        assert_eq!((target, state), (BlockPos::new(-3, 8, 4), block("red_sand")));
        assert!(reads.contains(&(target, source)));
        assert_eq!(flight.step(0, 100, wet, |_| true), GravityStep::Deferred);
        assert_eq!(
            flight.step_with_water_sources(0, 100, true, wet, |p| p.y != 8),
            GravityStep::Deferred
        );
        let powder = GravityFlight {
            state: block("lime_concrete_powder"),
            ..flight
        };
        assert_eq!(
            powder.step_with_water_sources(0, 100, true, wet, |_| true),
            GravityStep::Deferred
        );
        for unknown in [
            "water[level=3]",
            "water[level=8]",
            "lava[level=0]",
            "oak_slab[type=top,waterlogged=true]",
        ] {
            assert_eq!(
                flight.step_with_water_sources(0, 100, true, terrain(block(unknown)), |_| true),
                GravityStep::Deferred,
                "{unknown}"
            );
        }
    }

    #[test]
    fn flight_lands_on_verified_full_built_blocks_independently_of_opacity() {
        let flight = GravityFlight {
            feet: 8.3,
            velocity_y: -1.5,
            ..flight(10)
        };
        for name in ["bricks", "glass", "obsidian", "oak_planks", "stone_bricks"] {
            let terrain = |p: BlockPos| Some(if p.y == 7 { block(name) } else { BlockState::AIR });
            assert!(
                matches!(
                    flight.step(0, 100, terrain, |_| true),
                    GravityStep::Land { target, state, .. }
                        if target == BlockPos::new(-3, 8, 4) && state == block("red_sand")
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn falling_blocks_land_on_both_default_alternate_dimension_floors() {
        let flight = GravityFlight {
            feet: 8.3,
            velocity_y: -1.5,
            ..flight(10)
        };
        for name in ["netherrack", "end_stone"] {
            let terrain = |p: BlockPos| Some(if p.y == 7 { block(name) } else { BlockState::AIR });
            assert!(
                matches!(
                    flight.step(0, 100, terrain, |_| true),
                    GravityStep::Land { target, state, .. }
                        if target == BlockPos::new(-3, 8, 4) && state == block("red_sand")
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn only_dry_double_stone_slabs_stop_a_flight_as_full_support() {
        let flight = GravityFlight {
            feet: 8.3,
            velocity_y: -1.5,
            ..flight(10)
        };
        let terrain = |floor| move |pos: BlockPos| Some(if pos.y == 7 { floor } else { BlockState::AIR });
        let slab = block("stone_slab");
        let double = slab
            .with("type", "double")
            .unwrap()
            .with("waterlogged", "false")
            .unwrap();
        assert!(matches!(
            flight.step(0, 100, terrain(double), |_| true),
            GravityStep::Land { target, .. } if target == BlockPos::new(-3, 8, 4)
        ));
        for support in [
            slab.with("type", "top").unwrap(),
            slab.with("type", "bottom").unwrap(),
            double.with("waterlogged", "true").unwrap(),
        ] {
            assert_eq!(
                flight.step(0, 100, terrain(support), |_| true),
                GravityStep::Deferred
            );
        }
    }

    #[test]
    fn flight_defers_unknown_nonair_or_out_of_bounds_without_losing_state() {
        let f = GravityFlight {
            feet: 8.3,
            velocity_y: -1.5,
            ..flight(10)
        };
        let available = |p: BlockPos| (p.y != 7).then_some(BlockState::AIR);
        assert_eq!(f.step(0, 100, available, |_| true), GravityStep::Deferred);
        for ambiguous in ["water", "stone_slab", "oak_fence", "short_grass", "torch"] {
            let terrain = |p: BlockPos| {
                Some(if p.y == 7 {
                    block(ambiguous)
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(
                f.step(0, 100, terrain, |_| true),
                GravityStep::Deferred,
                "{ambiguous}"
            );
        }
        assert_eq!(
            f.step(7, 100, |_| Some(BlockState::AIR), |_| true),
            GravityStep::Deferred
        );
        assert!(matches!(
            f.step(0, 100, |_| Some(BlockState::AIR), |_| true),
            GravityStep::Move { .. }
        ));
    }

    #[test]
    fn placement_and_support_loss_queue_once_with_two_tick_delay() {
        let mut queue = GravityQueue::default();
        let lower = BlockPos::new(0, 3, 0);
        let pos = BlockPos::new(0, 4, 0);
        let sand = block("sand");
        let probe = |p| {
            if p == pos {
                Some(sand)
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(queue.note_change(lower, 10, 0, 255, probe), 1);
        assert_eq!(queue.note_change(pos, 11, 0, 255, probe), 0);
        assert_eq!(queue.take_due(11), [None; MAX_DUE_PER_TICK]);
        let due = queue.take_due(12);
        assert_eq!(
            due[0],
            Some(GravityIntent {
                source: pos,
                expected: sand,
                due: 12
            })
        );
        assert!(due[1..].iter().all(Option::is_none));
        assert_eq!(queue.take_due(99), [None; MAX_DUE_PER_TICK]);
    }

    #[test]
    fn ordering_and_admission_are_bounded_and_do_not_evict_earlier_work() {
        let mut queue = GravityQueue::default();
        for index in (0..MAX_PENDING).rev() {
            let x = i32::try_from(index).unwrap();
            let pos = BlockPos::new(x, 10, 0);
            let probe = |p| {
                if p == pos {
                    Some(block("gravel"))
                } else {
                    Some(BlockState::AIR)
                }
            };
            assert_eq!(queue.note_change(pos, 100, -64, 319, probe), 1);
        }
        let extra = BlockPos::new(-1, 10, 0);
        assert_eq!(
            queue.note_change(extra, 100, -64, 319, |p| if p == extra {
                Some(block("sand"))
            } else {
                Some(BlockState::AIR)
            }),
            0
        );
        let xs: Vec<_> = (0..MAX_PENDING.div_ceil(MAX_DUE_PER_TICK))
            .flat_map(|tick| queue.take_due(102 + tick as u64).into_iter().flatten())
            .map(|entry| entry.source.x)
            .collect();
        assert_eq!(xs, (0..MAX_PENDING as i32).collect::<Vec<_>>());
        assert_eq!(queue.take_due(1_000), [None; MAX_DUE_PER_TICK]);
    }

    #[test]
    fn support_restoration_cancels_and_replacement_gets_a_new_deadline() {
        let mut queue = GravityQueue::default();
        let pos = BlockPos::new(1, 9, 1);
        let probe = |p| {
            if p == pos {
                Some(block("sand"))
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(queue.note_change(pos, 0, 0, 255, probe), 1);
        assert_eq!(
            queue.note_change(pos, 1, 0, 255, |p| if p == pos {
                Some(block("red_sand"))
            } else {
                Some(BlockState::AIR)
            }),
            1
        );
        assert_eq!(queue.take_due(2), [None; MAX_DUE_PER_TICK]);
        let below = BlockPos::new(pos.x, pos.y - 1, pos.z);
        assert_eq!(
            queue.note_change(below, 2, 0, 255, |p| if p == below {
                Some(block("stone"))
            } else {
                probe(p)
            }),
            0
        );
        assert_eq!(queue.take_due(3), [None; MAX_DUE_PER_TICK]);
        assert_eq!(queue.note_change(pos, u64::MAX, 0, 255, probe), 0);
    }

    #[test]
    fn execution_rejects_stale_unknown_fluid_occupied_and_floor_boundaries() {
        let source = BlockPos::new(-16, 1, 5);
        let below = BlockPos::new(-16, 0, 5);
        let expected = block("red_sand");
        let entry = GravityIntent {
            source,
            expected,
            due: 2,
        };
        let probe = |p| {
            if p == source {
                Some(expected)
            } else {
                Some(BlockState::AIR)
            }
        };
        assert_eq!(
            entry.revalidate(0, 255, probe, |_| true),
            Some(GravityStart {
                source,
                source_state: expected,
                below,
                below_state: BlockState::AIR,
            })
        );
        assert_eq!(entry.revalidate(1, 255, probe, |_| true), None);
        assert_eq!(entry.revalidate(0, 0, probe, |_| true), None);
        assert_eq!(entry.revalidate(0, 255, probe, |p| p != below), None);
        assert_eq!(entry.revalidate(0, 255, probe, |p| p != source), None);
        assert_eq!(entry.revalidate(0, 255, |_| None, |_| true), None);
        assert_eq!(
            entry.revalidate(0, 255, |p| if p == below { None } else { probe(p) }, |_| true),
            None
        );
        for obstacle in ["water", "lava", "stone", "stone_slab", "short_grass"] {
            let blocked = |p| {
                if p == below {
                    Some(block(obstacle))
                } else {
                    probe(p)
                }
            };
            assert_eq!(entry.revalidate(0, 255, blocked, |_| true), None, "{obstacle}");
        }
        let replaced = |p| {
            if p == source {
                Some(block("gravel"))
            } else {
                probe(p)
            }
        };
        assert_eq!(entry.revalidate(0, 255, replaced, |_| true), None);
        assert!(!is_ordinary_gravity(block("anvil")));
        assert!(!is_ordinary_gravity(block("white_concrete_powder")));
        assert!(!is_ordinary_gravity(BlockState(u16::MAX)));
    }
    #[test]
    fn powder_queue_is_separate_and_retains_exact_color() {
        let source = BlockPos::new(4, 10, 4);
        let below = BlockPos::new(4, 9, 4);
        let powder = block("pink_concrete_powder");
        let probe = |pos| {
            if pos == source {
                Some(powder)
            } else if pos == below {
                Some(BlockState::AIR)
            } else {
                None
            }
        };
        assert_eq!(GravityQueue::default().note_change(below, 2, 0, 20, probe), 0);
        let mut queue = GravityQueue::new(true);
        assert_eq!(queue.note_change(below, 2, 0, 20, probe), 1);
        let intent = queue.take_due(4)[0].unwrap();
        assert_eq!(intent.expected, powder);
        let start = intent.revalidate(0, 20, probe, |_| true).unwrap();
        assert_eq!(GravityFlight::from_start(start).unwrap().state, powder);
        assert_eq!(
            intent.revalidate(0, 20, |pos| (pos == source).then_some(powder), |_| true),
            None
        );
    }
}
