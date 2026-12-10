//! Bounded session vitals. No death, starvation, natural regeneration, effects, or persistence.

const MAX_HEALTH: f32 = 20.0;
const MIN_HEALTH: f32 = 1.0;
const MAX_FOOD: i32 = 20;
const DEFAULT_SATURATION: f32 = 5.0;
const EXHAUSTION_STEP: f32 = 4.0;
const MAX_EXHAUSTION: f32 = 40.0;

/// The fields of the health packet. Exhaustion is deliberately not part of this snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct VitalsSnapshot {
    pub health: f32,
    pub food: i32,
    pub saturation: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Vitals {
    wire: VitalsSnapshot,
    exhaustion: f32,
}

impl Default for Vitals {
    fn default() -> Self {
        Self {
            wire: VitalsSnapshot {
                health: MAX_HEALTH,
                food: MAX_FOOD,
                saturation: DEFAULT_SATURATION,
            },
            exhaustion: 0.0,
        }
    }
}

impl Vitals {
    pub fn snapshot(self) -> VitalsSnapshot {
        self.wire
    }

    /// Apply damage without entering a death state. Returns whether the health packet changed.
    pub fn hurt_nonlethal(&mut self, amount: f32) -> bool {
        if !valid_amount(amount) {
            return false;
        }
        let previous = self.wire.health;
        self.wire.health = (previous - amount.min(MAX_HEALTH)).max(MIN_HEALTH);
        self.wire.health != previous
    }

    /// Restore up to full health. Returns whether the health packet changed.
    pub fn heal(&mut self, amount: f32) -> bool {
        if !valid_amount(amount) {
            return false;
        }
        let previous = self.wire.health;
        self.wire.health = (previous + amount.min(MAX_HEALTH)).min(MAX_HEALTH);
        self.wire.health != previous
    }

    /// Apply one saturation/food deduction per complete four points of exhaustion. In this
    /// small session model complete steps are applied immediately, not spread across food ticks.
    /// Subthreshold accumulation changes no wire field and must not emit a health packet.
    pub fn exhaust(&mut self, amount: f32) -> bool {
        if !valid_amount(amount) {
            return false;
        }
        let previous = self.wire;
        self.exhaustion = (self.exhaustion + amount.min(MAX_EXHAUSTION)).min(MAX_EXHAUSTION);
        // MAX_EXHAUSTION / EXHAUSTION_STEP bounds this loop to ten iterations.
        while self.exhaustion >= EXHAUSTION_STEP {
            self.exhaustion -= EXHAUSTION_STEP;
            if self.wire.saturation > 0.0 {
                self.wire.saturation = (self.wire.saturation - 1.0).max(0.0);
            } else if self.wire.food > 0 {
                self.wire.food -= 1;
            }
        }
        self.wire != previous
    }
}

fn valid_amount(amount: f32) -> bool {
    amount.is_finite() && amount > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_packet_values_and_independent_copy() {
        let vitals = Vitals::default();
        assert_eq!(
            vitals.snapshot(),
            VitalsSnapshot {
                health: 20.0,
                food: 20,
                saturation: 5.0,
            }
        );
        let mut copy = vitals;
        assert!(copy.hurt_nonlethal(0.25));
        assert_eq!(copy.snapshot().health, 19.75);
        assert_eq!(vitals.snapshot().health, 20.0);
    }

    #[test]
    fn damage_and_healing_report_only_real_changes_and_respect_health_caps() {
        let mut vitals = Vitals::default();
        assert!(!vitals.heal(1.0));
        assert!(vitals.hurt_nonlethal(3.25));
        assert_eq!(vitals.snapshot().health, 16.75);
        assert!(vitals.hurt_nonlethal(f32::MAX));
        assert_eq!(vitals.snapshot().health, 1.0);
        assert!(!vitals.hurt_nonlethal(1.0));
        assert!(vitals.heal(0.5));
        assert_eq!(vitals.snapshot().health, 1.5);
        assert!(vitals.heal(f32::MAX));
        assert_eq!(vitals.snapshot().health, 20.0);
        assert!(!vitals.hurt_nonlethal(f32::MIN_POSITIVE));
        assert!(!vitals.heal(1.0));
        assert_eq!(vitals.snapshot().food, 20);
        assert_eq!(vitals.snapshot().saturation, 5.0);
    }

    #[test]
    fn fractional_exhaustion_accumulates_without_spurious_changes() {
        let mut vitals = Vitals::default();
        let initial = vitals.snapshot();
        assert!(!vitals.exhaust(1.25));
        assert!(!vitals.exhaust(2.5));
        assert_eq!(vitals.snapshot(), initial);
        assert_eq!(vitals.exhaustion, 3.75);
        assert!(vitals.exhaust(0.25));
        assert_eq!(vitals.snapshot().saturation, 4.0);
        assert_eq!(vitals.snapshot().food, 20);

        assert!(vitals.exhaust(16.125));
        assert_eq!(vitals.snapshot().saturation, 0.0);
        assert_eq!(vitals.snapshot().food, 20);
        assert_eq!(vitals.exhaustion, 0.125);
        assert!(vitals.exhaust(3.875));
        assert_eq!(vitals.snapshot().food, 19);
        assert_eq!(vitals.snapshot().health, 20.0);
    }

    #[test]
    fn extreme_finite_exhaustion_is_capped_and_food_does_not_go_negative() {
        let mut vitals = Vitals::default();
        assert!(vitals.exhaust(f32::MAX));
        assert_eq!(vitals.snapshot().saturation, 0.0);
        assert_eq!(vitals.snapshot().food, 15);
        assert!(vitals.exhaust(40.0));
        assert_eq!(vitals.snapshot().food, 5);
        assert!(vitals.exhaust(40.0));
        assert_eq!(vitals.snapshot().food, 0);
        assert_eq!(vitals.snapshot().health, 20.0);
        assert!(!vitals.exhaust(40.0));
        assert_eq!(vitals.exhaustion, 0.0);
    }

    #[test]
    fn invalid_amounts_leave_visible_and_hidden_state_unchanged() {
        let mut vitals = Vitals::default();
        assert!(!vitals.exhaust(3.75));
        let unchanged = vitals;
        for bad in [0.0, -0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!vitals.hurt_nonlethal(bad));
            assert!(!vitals.heal(bad));
            assert!(!vitals.exhaust(bad));
            assert_eq!(vitals, unchanged, "bad amount: {bad}");
        }
        assert!(vitals.exhaust(0.25));
        assert_eq!(vitals.snapshot().saturation, 4.0);
    }
}
