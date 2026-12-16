//! Owned rehearsal of a world-age lamp debt, intentionally not used by gameplay.
//! A future coordinator must supply trusted per-cell incarnations and phase order.
use std::collections::BTreeMap;

use morecore_data::BlockState;
use morecore_types::BlockPos;

const LIMIT: usize = 64;
const RELEASE_AFTER: i64 = 4;
type Key = (i32, i32, i32);

fn key(pos: BlockPos) -> Key {
    (pos.x, pos.y, pos.z)
}

// Holder identity alone cannot detect delete/re-place of the same block state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    lamp: BlockPos,
    holder: u64,
    lamp_incarnation: u64,
    expected_lit: BlockState,
    source: BlockPos,
    source_holder: u64,
    source_incarnation: u64,
    // Invalidating the clock or sky/route proof requires retiring this binding.
    route_epoch: u64,
}

#[derive(Clone, Copy)]
enum Input {
    Powered,
    KnownZero,
    Unknown,
}

// This enum describes an ordering obligation of the future owner, not a way
// to authenticate that arbitrary call sites actually satisfy the obligation.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    BeforePeriodic,
    AfterPeriodic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    // An observed positive is required for initial enrollment.
    Armed,
    Pending(i64),
    Decided,
}

struct Entry {
    binding: Binding,
    last_age: i64,
    state: State,
}

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Hold,
    Release(Binding),
}

#[derive(Default)]
struct Queue(BTreeMap<Key, Entry>);

impl Queue {
    fn enroll_powered(&mut self, stage: Stage, age: i64, binding: Binding) -> bool {
        if stage != Stage::AfterPeriodic
            || !(0..i64::MAX).contains(&age)
            || self.0.len() >= LIMIT
            || self.0.contains_key(&key(binding.lamp))
        {
            return false;
        }
        self.0.insert(
            key(binding.lamp),
            Entry {
                binding,
                last_age: age,
                state: State::Armed,
            },
        );
        true
    }

    fn observe(&mut self, stage: Stage, age: i64, binding: Binding, input: Input) -> Decision {
        if stage != Stage::AfterPeriodic || !(0..i64::MAX).contains(&age) {
            return Decision::Hold;
        }
        let Some(entry) = self.0.get_mut(&key(binding.lamp)).filter(|entry| {
            entry.binding == binding && age >= entry.last_age && entry.state != State::Decided
        }) else {
            return Decision::Hold;
        };
        entry.last_age = age;
        match (input, entry.state) {
            (Input::Powered | Input::Unknown, _) => {
                // In particular, Unknown after the expected sampling phase
                // breaks continuity. Never credit an unseen falling interval.
                entry.state = State::Armed;
                Decision::Hold
            }
            (Input::KnownZero, State::Armed) => {
                if let Some(due) = age.checked_add(RELEASE_AFTER).filter(|&due| due < i64::MAX) {
                    entry.state = State::Pending(due);
                }
                Decision::Hold
            }
            (Input::KnownZero, State::Pending(due)) if age >= due => {
                entry.state = State::Decided;
                Decision::Release(binding)
            }
            _ => Decision::Hold,
        }
    }

    fn binding_at(&self, pos: BlockPos) -> Option<Binding> {
        self.0.get(&key(pos)).map(|entry| entry.binding)
    }

    fn retire_exact(&mut self, binding: Binding) -> bool {
        let pos = key(binding.lamp);
        if self.0.get(&pos).is_some_and(|entry| entry.binding == binding) {
            self.0.remove(&pos);
            true
        } else {
            false
        }
    }
}

use super::lamp_power::DaylightLampObservation;
use crate::game::daylight_watches::lamp_cells::Stamp;

use crate::game::daylight_watches::CertifiedSourceRoute;

#[derive(Default)]
pub(in crate::game) struct OwnedLampRelease(Queue);

impl OwnedLampRelease {
    pub(in crate::game) fn enroll_after_periodic(
        &mut self,
        age: i64,
        lamp: BlockPos,
        stamp: Stamp,
        source: CertifiedSourceRoute,
        input: Option<DaylightLampObservation>,
    ) -> bool {
        if input != Some(DaylightLampObservation::Powered) {
            return false;
        }
        let (holder, lamp_incarnation, expected_lit) = stamp.release_identity();
        let (source, source_holder, source_incarnation, route_epoch) = source.identity();
        if source_holder != holder || expected_lit.get("lit") != Some("true") {
            return false;
        }
        self.0.enroll_powered(
            Stage::AfterPeriodic,
            age,
            Binding {
                lamp,
                holder,
                lamp_incarnation,
                expected_lit,
                source,
                source_holder,
                source_incarnation,
                route_epoch,
            },
        )
    }

    /// The caller reads the lamp again from the actual owner after periodic.
    /// No replacement can satisfy the previous debt, even if its bytes match.
    pub(in crate::game) fn decide_after_periodic(
        &mut self,
        age: i64,
        lamp: BlockPos,
        actual: Option<Stamp>,
        source: Option<CertifiedSourceRoute>,
        input: Option<DaylightLampObservation>,
    ) -> bool {
        let Some(binding) = self.0.binding_at(lamp) else {
            return false;
        };
        let expected = (binding.holder, binding.lamp_incarnation, binding.expected_lit);
        if actual.map(Stamp::release_identity) != Some(expected)
            || source.map(CertifiedSourceRoute::identity)
                != Some((
                    binding.source,
                    binding.source_holder,
                    binding.source_incarnation,
                    binding.route_epoch,
                ))
        {
            // This bridge is used synchronously with a read from the owner.
            // A missing receiver is not observed zero, nor a delivery permit.
            self.0.retire_exact(binding);
            return false;
        }
        let control = match input {
            Some(DaylightLampObservation::Powered) => Input::Powered,
            Some(DaylightLampObservation::KnownZero) => Input::KnownZero,
            Some(DaylightLampObservation::Unknown) | None => Input::Unknown,
        };
        matches!(
            self.0.observe(Stage::AfterPeriodic, age, binding, control),
            Decision::Release(_)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Decision::{Hold, Release};
    use Input::{KnownZero, Powered, Unknown};
    use Stage::{AfterPeriodic as After, BeforePeriodic as Before};

    fn binding(x: i32) -> Binding {
        Binding {
            lamp: BlockPos::new(x, 4, 8),
            holder: 9,
            lamp_incarnation: 16,
            expected_lit: BlockState(123),
            source: BlockPos::new(x - 1, 4, 8),
            source_holder: 9,
            source_incarnation: 17,
            route_epoch: 2,
        }
    }

    #[test]
    fn owned_bridge_requires_exact_receiver_even_when_the_ordinary_power_observation_is_zero() {
        use crate::game::daylight_watches::lamp_cells::{Budget, Lamps};
        let pos = BlockPos::new(8, 4, 8);
        use crate::game::daylight_watches::{DaylightBudget, DaylightWatches, SampleStamp};
        let source_pos = BlockPos::new(7, 4, 8);
        let mut sources = DaylightWatches::default();
        sources.watch(source_pos, 21, &DaylightBudget::default());
        let sample = SampleStamp {
            state: BlockState::parse("daylight_detector[inverted=false,power=1]").unwrap(),
            world_age: 19,
            clock_epoch: 1,
        };
        sources.certify(source_pos, 21, sample);
        let source = sources.certified_source_route(source_pos, 21, sample).unwrap();
        let budget = Budget::default();
        let mut cells = Lamps::default();
        let mut release = OwnedLampRelease::default();
        let lamp = BlockState::parse("redstone_lamp[lit=true]").unwrap();
        let exact = cells.enroll(pos, 21, lamp, &budget).unwrap();
        let zero = Some(DaylightLampObservation::KnownZero);
        let powered = Some(DaylightLampObservation::Powered);
        assert!(!release.enroll_after_periodic(19, pos, exact, source, zero));
        assert!(release.enroll_after_periodic(19, pos, exact, source, powered));
        assert!(!release.decide_after_periodic(20, pos, Some(exact), Some(source), zero));
        cells.retire_cell(pos);
        let replacement = cells.enroll(pos, 21, lamp, &budget).unwrap();
        assert_ne!(replacement, exact);
        assert!(!release.decide_after_periodic(24, pos, Some(replacement), Some(source), zero));
        assert!(!release.decide_after_periodic(24, pos, Some(exact), Some(source), zero));
    }

    #[test]
    fn pre_periodic_boundary_cannot_schedule_clear_or_deliver_and_post_sample_is_exact() {
        let lamp = binding(8);
        let mut queue = Queue::default();
        assert!(!queue.enroll_powered(Before, 19, lamp));
        assert!(queue.enroll_powered(After, 19, lamp));
        assert_eq!(queue.observe(Before, 20, lamp, Unknown), Hold);
        assert_eq!(queue.observe(Before, 20, lamp, KnownZero), Hold);
        assert_eq!(queue.observe(After, 20, lamp, KnownZero), Hold);
        for age in 21..24 {
            assert_eq!(queue.observe(After, age, lamp, KnownZero), Hold);
        }
        assert_eq!(queue.observe(Before, 24, lamp, KnownZero), Hold);
        assert_eq!(queue.observe(After, 24, lamp, KnownZero), Release(lamp));
        assert_eq!(queue.observe(After, 24, lamp, KnownZero), Hold);
        assert_eq!(queue.observe(After, 25, lamp, Powered), Hold);
        assert_eq!(queue.observe(After, 30, lamp, KnownZero), Hold);
    }

    #[test]
    fn repower_or_post_sample_unknown_revokes_existing_due() {
        let lamp = binding(8);
        for interruption in [Powered, Unknown] {
            let mut queue = Queue::default();
            assert!(queue.enroll_powered(After, 15, lamp));
            assert_eq!(queue.observe(After, 16, lamp, KnownZero), Hold);
            assert_eq!(queue.observe(Before, 20, lamp, Unknown), Hold);
            assert_eq!(queue.observe(After, 20, lamp, interruption), Hold);
            assert_eq!(queue.observe(After, 21, lamp, KnownZero), Hold);
            assert_eq!(queue.observe(After, 24, lamp, KnownZero), Hold);
            assert_eq!(queue.observe(After, 25, lamp, KnownZero), Release(lamp));
        }
    }

    #[test]
    fn same_id_replacement_or_foreign_receipt_cannot_inherit_or_remove_debt() {
        let old = binding(8);
        let new = Binding {
            lamp_incarnation: 42,
            ..old
        };
        let mut queue = Queue::default();
        assert!(queue.enroll_powered(After, 19, old));
        queue.observe(After, 20, old, KnownZero);
        assert!(queue.retire_exact(old));
        assert!(queue.enroll_powered(After, 21, new));
        assert!(!queue.retire_exact(old));
        assert_eq!(queue.observe(After, 24, old, KnownZero), Hold);
        assert_eq!(queue.observe(After, 24, new, KnownZero), Hold);
        for wrong in [
            Binding { holder: 23, ..new },
            Binding {
                source_incarnation: 28,
                ..new
            },
            Binding {
                route_epoch: 5,
                ..new
            },
            Binding {
                expected_lit: BlockState(124),
                ..new
            },
        ] {
            assert_eq!(queue.observe(After, 28, wrong, KnownZero), Hold);
        }
        assert_eq!(
            queue.observe(After, 23, new, Powered),
            Hold,
            "regressing stale event"
        );
        assert_eq!(queue.observe(After, 28, new, KnownZero), Release(new));
    }

    #[test]
    fn capacity_and_terminal_clock_refuse_without_replacing_existing_debt() {
        let mut queue = Queue::default();
        for x in 1..=LIMIT as i32 {
            assert!(queue.enroll_powered(After, 20, binding(x)));
        }
        assert!(!queue.enroll_powered(After, 20, binding(1)));
        assert!(!queue.enroll_powered(After, 20, binding(90)));
        assert!(queue.retire_exact(binding(1)));
        let edge = binding(90);
        assert!(!queue.enroll_powered(After, -1, edge));
        assert!(queue.enroll_powered(After, i64::MAX - 4, edge));
        assert_eq!(queue.observe(After, i64::MAX - 4, edge, KnownZero), Hold);
        assert_eq!(queue.observe(After, i64::MAX, edge, KnownZero), Hold);
    }
}
