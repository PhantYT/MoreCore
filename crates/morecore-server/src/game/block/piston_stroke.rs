//! Bounded ownership of ordinary strokes and proved empty horizontal sticky strokes. An independently opted-in
//! exact stone move neither pushes a chain nor supports sticky pull, moving
//! block entities, or quasi-connectivity.

use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

use super::pulse_budget::{PulseBudget, PulseTicket};
use super::toggle_use::{ButtonPress, press_button};

#[derive(Clone, Copy)]
pub(in crate::game) struct Pair {
    pub base: BlockPos,
    pub head: BlockPos,
    pub facing: Direction,
    pub rest: BlockState,
    pub extended: BlockState,
    pub head_state: BlockState,
}

/// Positive evidence from either exact input keeps the stroke live.
pub(in crate::game) fn combine_sampled_power(direct: Option<bool>, analog: Option<bool>) -> Option<bool> {
    match (direct, analog) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

impl Pair {
    pub(in crate::game) fn new(
        base: BlockPos,
        rest: BlockState,
        min_y: i32,
        max_y: i32,
        allow_vertical: bool,
    ) -> Option<Self> {
        if !rest.is_valid()
            || !matches!(rest.block().name, "piston" | "sticky_piston")
            || rest.get("extended") != Some("false")
            || base.y <= min_y
            || base.y >= max_y
            || !super::observer_state::interior_receiver(base)
        {
            return None;
        }
        let facing = Direction::ALL.into_iter().find(|side| {
            (side.is_horizontal() || (allow_vertical && rest.block().name == "piston"))
                && rest.get("facing") == Some(side.name())
        })?;
        let head = base.relative(facing);
        let kind = if rest.block().name == "sticky_piston" {
            "sticky"
        } else {
            "normal"
        };
        let head_state = BlockState::from_properties(
            "piston_head",
            [("facing", facing.name()), ("short", "false"), ("type", kind)],
        )?;
        Some(Self {
            base,
            head,
            facing,
            rest,
            extended: rest.with("extended", "true")?,
            head_state,
        })
    }

    /// The front face never supplies power. Unknown is not proof of no input.
    pub(in crate::game) fn power(
        self,
        ordinary_plates: bool,
        weighted_plates: bool,
        repeaters: bool,
        torches: bool,
        mut read: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> Option<bool> {
        let mut known = true;
        for side in Direction::ALL {
            if side == self.facing {
                continue;
            }
            match read(self.base.relative(side)).filter(|state| state.is_valid()) {
                Some(state)
                    if state.block().name == "redstone_block"
                        || (state.block().name == "lever" && state.get("powered") == Some("true"))
                        || press_button(state) == Some(ButtonPress::AlreadyPowered)
                        || (ordinary_plates && super::plate_state::powered(state) == Some(true))
                        || (weighted_plates
                            && super::plate_state::weighted_power(state).is_some_and(|power| power > 0))
                        || (repeaters && super::repeater_state::powers_toward(state, side.opposite()))
                        || (torches && super::torch_state::emits_towards(state, side.opposite())) =>
                {
                    return Some(true);
                }
                Some(_) => (),
                None => known = false,
            }
        }
        known.then_some(false)
    }

    /// The caller attests the live observer hold; this samples only its
    /// directed output and never admits power from the front of the piston.
    pub(in crate::game) fn observer_pulse(self, neighbors: [Option<BlockState>; 6]) -> bool {
        Direction::ALL.into_iter().zip(neighbors).any(|(side, source)| {
            side != self.facing && source.and_then(super::observer_state::output) == Some(side.opposite())
        })
    }

    pub(in crate::game) fn extend(
        self,
        base: BlockState,
        front: BlockState,
    ) -> Option<[(BlockPos, BlockState); 2]> {
        (base == self.rest && front == BlockState::AIR)
            .then_some([(self.base, self.extended), (self.head, self.head_state)])
    }

    pub(in crate::game) fn plan_extension(
        self,
        front: BlockState,
        allow_stone: bool,
        mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> Option<Extension> {
        if self.rest.block().name == "sticky_piston" {
            let pull_clearance = self.head.relative(self.facing);
            return (front == BlockState::AIR
                && pull_clearance.chunk() == self.base.chunk()
                && loaded(pull_clearance) == Some(BlockState::AIR))
            .then_some(Extension::EmptySticky { pull_clearance });
        }
        if front == BlockState::AIR {
            return Some(Extension::Empty);
        }
        let stone = BlockState::default_of("stone")?;
        if !self.facing.is_horizontal() || !allow_stone || front != stone {
            return None;
        }
        let destination = self.head.relative(self.facing);
        if destination.chunk() != self.base.chunk() || loaded(destination) != Some(BlockState::AIR) {
            return None;
        }
        Some(Extension::Stone { destination, stone })
    }

    pub(in crate::game) fn retract(
        self,
        base: BlockState,
        front: BlockState,
    ) -> Option<[(BlockPos, BlockState); 2]> {
        (base == self.extended && front == self.head_state)
            .then_some([(self.head, BlockState::AIR), (self.base, self.rest)])
    }
}

#[derive(Clone, Copy)]
pub(in crate::game) enum Extension {
    Empty,
    EmptySticky {
        pull_clearance: BlockPos,
    },
    Stone {
        destination: BlockPos,
        stone: BlockState,
    },
}

pub(in crate::game) enum ExtensionEdits {
    Empty([(BlockPos, BlockState); 2]),
    Stone([(BlockPos, BlockState); 3]),
}

impl ExtensionEdits {
    pub(in crate::game) fn as_slice(&self) -> &[(BlockPos, BlockState)] {
        match self {
            Self::Empty(edits) => edits,
            Self::Stone(edits) => edits,
        }
    }
}

impl Extension {
    pub(in crate::game) fn edits(
        self,
        pair: Pair,
        base: BlockState,
        front: BlockState,
        mut loaded: impl FnMut(BlockPos) -> Option<BlockState>,
    ) -> Option<ExtensionEdits> {
        match self {
            Self::Empty => pair.extend(base, front).map(ExtensionEdits::Empty),
            Self::EmptySticky { pull_clearance } => {
                if loaded(pull_clearance) != Some(BlockState::AIR) {
                    return None;
                }
                pair.extend(base, front).map(ExtensionEdits::Empty)
            }
            Self::Stone { destination, stone } => {
                if base != pair.rest || front != stone || loaded(destination) != Some(BlockState::AIR) {
                    return None;
                }
                Some(ExtensionEdits::Stone([
                    (pair.base, pair.extended),
                    (pair.head, pair.head_state),
                    (destination, stone),
                ]))
            }
        }
    }

    pub(in crate::game) fn destination(self) -> Option<BlockPos> {
        match self {
            Self::Empty => None,
            Self::EmptySticky { pull_clearance } => Some(pull_clearance),
            Self::Stone { destination, .. } => Some(destination),
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::game) enum Phase {
    Pending(u64),
    Extended { due: Option<u64> },
}

pub(in crate::game) struct Stroke<P> {
    pub pair: Pair,
    pub phase: Phase,
    pub extension: Extension,
    pub pin: P,
    pub ticket: PulseTicket,
}

pub(in crate::game) struct Strokes<P>(BTreeMap<(i32, i32, i32), Stroke<P>>);

impl<P> Default for Strokes<P> {
    fn default() -> Self {
        Self(BTreeMap::new())
    }
}

fn key(p: BlockPos) -> (i32, i32, i32) {
    (p.x, p.y, p.z)
}

impl<P> Strokes<P> {
    pub(in crate::game) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(in crate::game) fn contains(&self, pos: BlockPos) -> bool {
        self.0.contains_key(&key(pos))
    }

    pub(in crate::game) fn protects(&self, pos: BlockPos) -> bool {
        let protected = |at| {
            self.0.get(&key(at)).is_some_and(|s| {
                matches!(s.phase, Phase::Extended { .. })
                    && (s.pair.base == pos
                        || s.pair.head == pos
                        || matches!(s.extension, Extension::EmptySticky { pull_clearance } if pull_clearance == pos))
            })
        };
        protected(pos)
            || Direction::ALL.into_iter().any(|side| {
                let one = pos.relative(side);
                protected(one) || (side.is_horizontal() && protected(one.relative(side)))
            })
    }

    pub(in crate::game) fn arm(
        &mut self,
        budget: &PulseBudget,
        pair: Pair,
        extension: Extension,
        tick: u64,
        pin: impl FnOnce() -> Option<P>,
    ) -> Option<()> {
        if self.contains(pair.base) {
            return None;
        }
        let due = tick.checked_add(1)?;
        let ticket = budget.acquire()?;
        let pin = pin()?;
        self.put(Stroke {
            pair,
            phase: Phase::Pending(due),
            extension,
            pin,
            ticket,
        });
        Some(())
    }

    pub(in crate::game) fn put(&mut self, stroke: Stroke<P>) {
        let previous = self.0.insert(key(stroke.pair.base), stroke);
        debug_assert!(previous.is_none(), "region owns each stroke exactly once");
    }

    pub(in crate::game) fn take(&mut self, pos: BlockPos) -> Option<Stroke<P>> {
        self.0.remove(&key(pos))
    }

    pub(in crate::game) fn active_positions(&self) -> Vec<BlockPos> {
        self.0.values().map(|stroke| stroke.pair.base).collect()
    }

    pub(in crate::game) fn absorb(&mut self, other: Self) {
        for stroke in other.0.into_values() {
            self.put(stroke);
        }
    }

    pub(in crate::game) fn split_off(&mut self, take: impl Fn(BlockPos) -> bool) -> Self {
        let positions: Vec<_> = self.active_positions().into_iter().filter(|&p| take(p)).collect();
        Self(
            positions
                .into_iter()
                .map(|p| (key(p), self.take(p).expect("known stroke")))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piston_torch_power_requires_lit_output_off_the_mount_and_front() {
        let p = BlockPos::new(8, 70, 8);
        let state = BlockState::parse("piston[facing=north,extended=false]").unwrap();
        let pair = Pair::new(p, state, -64, 319, false).unwrap();
        for (src, face, expected) in [
            ("redstone_torch[lit=true]", Direction::East, true),
            ("redstone_torch[lit=false]", Direction::East, false),
            (
                "redstone_wall_torch[facing=east,lit=true]",
                Direction::East,
                false,
            ),
            ("redstone_wall_torch[facing=west,lit=true]", Direction::East, true),
            ("redstone_torch[lit=true]", Direction::North, false),
            ("torch", Direction::East, false),
        ] {
            let read = |at| {
                Some(if at == p.relative(face) {
                    BlockState::parse(src).unwrap()
                } else {
                    BlockState::AIR
                })
            };
            assert_eq!(
                pair.power(false, false, false, true, read),
                Some(expected),
                "{src}"
            );
            assert_eq!(pair.power(false, false, false, false, read), Some(false), "{src}");
        }
    }

    #[test]
    fn exact_piston_sample_preserves_positive_handoff_and_unknown_analog() {
        let cases = [
            (Some(false), Some(false), Some(false)),
            (Some(false), Some(true), Some(true)),
            (Some(false), None, None),
            (Some(true), None, Some(true)),
            (None, Some(true), Some(true)),
            (None, Some(false), None),
            (None, None, None),
        ];
        for (direct, comparator, expected) in cases {
            assert_eq!(combine_sampled_power(direct, comparator), expected);
        }
    }

    #[test]
    fn exact_piston_observer_pulse_requires_directed_output_and_never_uses_front() {
        let base = BlockPos::new(8, 64, 8);
        let pair = Pair::new(
            base,
            BlockState::parse("piston[facing=north,extended=false]").unwrap(),
            0,
            255,
            false,
        )
        .unwrap();
        for side in Direction::ALL {
            for output in Direction::ALL {
                let active = BlockState::parse(&format!(
                    "observer[facing={},powered=true]",
                    output.opposite().name()
                ))
                .unwrap();
                for powered in [false, true] {
                    let mut neighbors = [None; 6];
                    neighbors[side.id() as usize] =
                        active.with("powered", if powered { "true" } else { "false" });
                    assert_eq!(
                        pair.observer_pulse(neighbors),
                        powered && side != pair.facing && output == side.opposite()
                    );
                }
            }
        }
    }

    #[test]
    fn exact_delayed_repeater_output_powers_only_a_nonfront_piston_cell() {
        let p = BlockPos::new(8, 40, 8);
        let parse = |s| BlockState::parse(s).unwrap();
        let base = parse("piston[facing=north,extended=false]");
        let pair = Pair::new(p, base, 0, 255, false).unwrap();
        let aimed = parse("repeater[facing=east,delay=4,powered=true]");
        let src = |side: Direction, state| {
            move |pos| {
                Some(if pos == p.relative(side) {
                    state
                } else {
                    BlockState::AIR
                })
            }
        };
        assert_eq!(
            pair.power(false, false, false, false, src(Direction::East, aimed)),
            Some(false)
        );
        assert_eq!(
            pair.power(false, false, true, false, src(Direction::East, aimed)),
            Some(true)
        );
        assert_eq!(
            pair.power(
                false,
                false,
                true,
                false,
                src(Direction::East, aimed.with("facing", "north").unwrap())
            ),
            Some(false)
        );
        assert_eq!(
            pair.power(
                false,
                false,
                true,
                false,
                src(Direction::East, aimed.with("powered", "false").unwrap())
            ),
            Some(false)
        );
        assert_eq!(
            pair.power(
                false,
                false,
                true,
                false,
                src(Direction::North, aimed.with("facing", "north").unwrap())
            ),
            Some(false)
        );
    }

    #[test]
    fn exact_weighted_side_plate_supplies_nonzero_piston_input_without_binary_cross_gate() {
        let p = BlockPos::new(8, 40, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let base = parse("piston[facing=north,extended=false]");
        let pair = Pair::new(p, base, 0, 255, false).unwrap();
        for name in ["light_weighted_pressure_plate", "heavy_weighted_pressure_plate"] {
            for power in [0, 1, 2, 15] {
                let state = parse(&format!("{name}[power={power}]"));
                let at = |side: Direction| {
                    move |pos| {
                        Some(if pos == p.relative(side) {
                            state
                        } else {
                            BlockState::AIR
                        })
                    }
                };
                assert_eq!(
                    pair.power(false, true, false, false, at(Direction::East)),
                    Some(power != 0)
                );
                assert_eq!(
                    pair.power(true, false, false, false, at(Direction::East)),
                    Some(false)
                );
                assert_eq!(
                    pair.power(false, true, false, false, at(Direction::North)),
                    Some(false)
                );
            }
        }
        let ordinary = parse("stone_pressure_plate[powered=true]");
        assert_eq!(
            pair.power(false, true, false, false, |pos| Some(
                if pos == p.relative(Direction::East) {
                    ordinary
                } else {
                    BlockState::AIR
                }
            )),
            Some(false)
        );
    }

    #[test]
    fn exact_pressed_side_plate_is_an_opt_in_piston_input() {
        let p = BlockPos::new(8, 40, 8);
        let parse = |s| BlockState::parse(s).unwrap();
        let base = parse("piston[facing=north,extended=false]");
        let pair = Pair::new(p, base, 0, 255, false).unwrap();
        let pressed = parse("stone_pressure_plate[powered=true]");
        let released = pressed.with("powered", "false").unwrap();
        let read = |side: Direction, state| {
            move |at| {
                Some(if at == p.relative(side) {
                    state
                } else {
                    BlockState::AIR
                })
            }
        };
        assert_eq!(
            pair.power(false, false, false, false, read(Direction::East, pressed)),
            Some(false)
        );
        assert_eq!(
            pair.power(true, false, false, false, read(Direction::East, pressed)),
            Some(true)
        );
        assert_eq!(
            pair.power(true, false, false, false, read(Direction::North, pressed)),
            Some(false)
        );
        assert_eq!(
            pair.power(true, false, false, false, read(Direction::East, released)),
            Some(false)
        );
        assert_eq!(
            pair.power(
                true,
                false,
                false,
                false,
                read(Direction::East, parse("light_weighted_pressure_plate[power=3]"))
            ),
            Some(false)
        );
        assert_eq!(
            pair.power(true, false, false, false, |at| (at
                == p.relative(Direction::East))
            .then_some(released)),
            None
        );
    }

    #[test]
    fn exact_two_state_stroke_never_overwrites_a_block() {
        let p = BlockPos::new(8, 4, 8);
        let body = BlockState::parse("piston[facing=east,extended=false]").unwrap();
        let pair = Pair::new(p, body, -64, 319, false).unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(pair.head, p.relative(Direction::East));
        assert_eq!(pair.extend(body, stone), None);
        assert!(pair.extend(body, BlockState::AIR).is_some());
        assert_eq!(pair.retract(pair.extended, stone), None);
        assert_eq!(
            pair.retract(pair.extended, pair.head_state),
            Some([(pair.head, BlockState::AIR), (pair.base, body)])
        );
        assert!(Pair::new(BlockPos::new(-16, 4, 8), body, -64, 319, false).is_none());
        assert!(Pair::new(p, body.with("facing", "up").unwrap(), -64, 319, false).is_none());
        assert!(Pair::new(p, body, 4, 319, false).is_none());
    }

    #[test]
    fn sticky_stroke_requires_and_revalidates_its_owned_empty_pull_cell() {
        let p = BlockPos::new(8, 4, 8);
        let body = BlockState::parse("sticky_piston[facing=east,extended=false]").unwrap();
        let pair = Pair::new(p, body, -64, 319, false).unwrap();
        let clearance = pair.head.relative(Direction::East);
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(pair.head_state.get("type"), Some("sticky"));
        assert!(Pair::new(p, body.with("facing", "up").unwrap(), -64, 319, true).is_none());
        assert!(pair.plan_extension(BlockState::AIR, true, |_| None).is_none());
        assert!(
            pair.plan_extension(stone, true, |_| Some(BlockState::AIR))
                .is_none()
        );
        assert!(
            pair.plan_extension(BlockState::AIR, true, |_| Some(stone))
                .is_none()
        );
        let extension = pair
            .plan_extension(BlockState::AIR, false, |pos| {
                (pos == clearance).then_some(BlockState::AIR)
            })
            .unwrap();
        assert_eq!(extension.destination(), Some(clearance));
        assert!(
            extension
                .edits(pair, body, BlockState::AIR, |_| Some(stone))
                .is_none()
        );
        assert!(
            extension
                .edits(pair, body, BlockState::AIR, |_| Some(BlockState::AIR))
                .is_some()
        );
        assert!(pair.retract(pair.extended, pair.head_state).is_some());
        let mut strokes = Strokes::default();
        let budget = PulseBudget::default();
        strokes.arm(&budget, pair, extension, 0, || Some(())).unwrap();
        let mut stroke = strokes.take(p).unwrap();
        stroke.phase = Phase::Extended { due: None };
        strokes.put(stroke);
        assert!(strokes.protects(clearance));
        assert!(!strokes.protects(clearance.relative(Direction::East)));
    }

    #[test]
    fn vertical_empty_stroke_needs_its_opt_in_and_protects_the_head() {
        let p = BlockPos::new(8, 4, 8);
        let stone = BlockState::default_of("stone").unwrap();
        for face in [Direction::Up, Direction::Down] {
            let body = BlockState::parse(&format!("piston[facing={},extended=false]", face.name())).unwrap();
            assert!(Pair::new(p, body, -64, 319, false).is_none());
            let pair = Pair::new(p, body, -64, 319, true).unwrap();
            assert_eq!(pair.head, p.relative(face));
            assert_eq!(pair.head_state.get("facing"), Some(face.name()));
            assert!(
                pair.plan_extension(stone, true, |_| Some(BlockState::AIR))
                    .is_none()
            );
            assert!(pair.extend(pair.rest, BlockState::AIR).is_some());
            assert!(pair.retract(pair.extended, pair.head_state).is_some());
            let budget = PulseBudget::default();
            let mut strokes = Strokes::default();
            strokes
                .arm(&budget, pair, Extension::Empty, 0, || Some(()))
                .unwrap();
            assert!(!strokes.protects(pair.head));
            let mut stroke = strokes.take(pair.base).unwrap();
            stroke.phase = Phase::Extended { due: None };
            strokes.put(stroke);
            assert!(strokes.protects(pair.base) && strokes.protects(pair.head));
            assert!(!strokes.protects(pair.head.relative(face)));
        }
    }

    #[test]
    fn exact_single_stone_plan_refuses_chain_and_cross_chunk_and_keeps_cargo_on_retraction() {
        let p = BlockPos::new(8, 4, 8);
        let body = BlockState::parse("piston[facing=east,extended=false]").unwrap();
        let pair = Pair::new(p, body, -64, 319, false).unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let chest = BlockState::default_of("chest").unwrap();
        let far = p.relative(Direction::East).relative(Direction::East);
        let clear = |at| (at == far).then_some(BlockState::AIR);
        assert!(pair.plan_extension(stone, false, clear).is_none());
        assert!(pair.plan_extension(chest, true, clear).is_none());
        assert!(pair.plan_extension(stone, true, |_| Some(stone)).is_none());
        assert!(pair.plan_extension(stone, true, |_| None).is_none());
        let seam = Pair::new(BlockPos::new(-2, 4, 8), body, -64, 319, false).unwrap();
        assert!(seam.plan_extension(stone, true, |_| unreachable!()).is_none());
        let plan = pair.plan_extension(stone, true, clear).unwrap();
        assert_eq!(plan.destination(), Some(far));
        assert!(plan.edits(pair, body, chest, clear).is_none());
        assert!(plan.edits(pair, body, stone, |_| Some(chest)).is_none());
        let empty = pair
            .plan_extension(BlockState::AIR, true, |_| unreachable!())
            .unwrap();
        assert!(
            empty.edits(pair, body, stone, clear).is_none(),
            "pending empty cannot upgrade to push"
        );
        let edits = plan.edits(pair, body, stone, clear).unwrap();
        assert_eq!(
            edits.as_slice(),
            &[(p, pair.extended), (pair.head, pair.head_state), (far, stone)]
        );
        assert!(
            pair.retract(pair.extended, pair.head_state)
                .unwrap()
                .iter()
                .all(|(at, _)| *at != far)
        );
    }

    #[test]
    fn held_pair_protection_and_ticket_follow_region_ownership() {
        let p = BlockPos::new(8, 4, 8);
        let body = BlockState::parse("piston[facing=east,extended=false]").unwrap();
        let pair = Pair::new(p, body, -64, 319, false).unwrap();
        let budget = PulseBudget::default();
        let mut region = Strokes::default();
        assert_eq!(
            region.arm(&budget, pair, Extension::Empty, 20, || Some(7)),
            Some(())
        );
        assert_eq!(
            region.arm(&budget, pair, Extension::Empty, 21, || unreachable!()),
            None
        );
        let mut stroke = region.take(p).unwrap();
        assert!(matches!(stroke.phase, Phase::Pending(21)));
        assert_eq!(stroke.pin, 7);
        stroke.phase = Phase::Extended { due: None };
        region.put(stroke);
        assert!(region.protects(p) && region.protects(pair.head));
        assert!(!region.protects(p.relative(Direction::West)));
        let split = region.split_off(|base| base == p);
        assert!(region.is_empty() && split.protects(pair.head));
        region.absorb(split);
        let admission: Vec<_> = (0..64).filter_map(|_| budget.acquire()).collect();
        assert_eq!(admission.len(), 63);
        drop(region.take(p).unwrap());
        assert!(budget.acquire().is_some());
        assert!(region.is_empty());
    }

    #[test]
    fn powered_lever_is_an_exact_direct_source_but_not_from_the_front() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let pair = Pair::new(p, parse("piston[facing=east,extended=false]"), -64, 319, false).unwrap();
        for face in ["floor", "wall", "ceiling"] {
            for active in [false, true] {
                let lever = parse(&format!("lever[face={face},facing=north,powered={active}]"));
                for side in Direction::ALL {
                    assert_eq!(
                        pair.power(false, false, false, false, |at| Some(if at == p.relative(side) {
                            lever
                        } else {
                            BlockState::AIR
                        })),
                        Some(active && side != Direction::East)
                    );
                }
            }
        }
        let source = p.relative(Direction::Up);
        let unpowered = parse("lever[powered=false]");
        assert_eq!(
            pair.power(false, false, false, false, |at| (at == source)
                .then_some(unpowered)),
            None
        );
        let power = unpowered.with("powered", "true").unwrap();
        assert_eq!(
            pair.power(false, false, false, false, |at| (at == source).then_some(power)),
            Some(true)
        );
    }

    #[test]
    fn exact_pressed_buttons_power_non_front_faces_until_release() {
        let p = BlockPos::new(8, 4, 8);
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let pair = Pair::new(p, parse("piston[facing=east,extended=false]"), -64, 319, false).unwrap();
        for name in [
            "stone_button",
            "spruce_button",
            "cherry_button",
            "polished_blackstone_button",
        ] {
            for active in [false, true] {
                let button = parse(&format!("{name}[face=floor,powered={active}]"));
                for side in Direction::ALL {
                    assert_eq!(
                        pair.power(false, false, false, false, |at| Some(if at == p.relative(side) {
                            button
                        } else {
                            BlockState::AIR
                        })),
                        Some(active && side != Direction::East)
                    );
                }
            }
        }
        let button = parse("stone_button[powered=true]");
        assert_eq!(
            pair.power(false, false, false, false, |at| (at
                == p.relative(Direction::West))
            .then_some(button)),
            Some(true)
        );
        let unrelated = parse("tripwire_hook[powered=true]");
        assert_eq!(
            pair.power(false, false, false, false, |at| Some(
                if at == p.relative(Direction::West) {
                    unrelated
                } else {
                    BlockState::AIR
                }
            )),
            Some(false)
        );
    }

    #[test]
    fn front_power_is_ignored_and_unknown_is_not_a_fall() {
        let p = BlockPos::new(8, 4, 8);
        let body = BlockState::parse("piston[facing=east,extended=false]").unwrap();
        let pair = Pair::new(p, body, -64, 319, false).unwrap();
        let redstone = BlockState::default_of("redstone_block").unwrap();
        assert_eq!(
            pair.power(false, false, false, false, |at| Some(if at == pair.head {
                redstone
            } else {
                BlockState::AIR
            })),
            Some(false)
        );
        assert_eq!(
            pair.power(false, false, false, false, |at| (at == p.relative(Direction::Up))
                .then_some(redstone)),
            Some(true)
        );
        assert_eq!(pair.power(false, false, false, false, |_| None), None);
    }
}
