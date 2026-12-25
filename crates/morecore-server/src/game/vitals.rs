//! Bounded vitals, validated living checkpoints and session-only slow natural regeneration.

use morecore_data::BlockState;

const MAX_HEALTH: f32 = 20.0;
const MIN_HEALTH: f32 = 1.0;
const MAX_FOOD: i32 = 20;
const DEFAULT_SATURATION: f32 = 5.0;
const EXHAUSTION_STEP: f32 = 4.0;
const MAX_EXHAUSTION: f32 = 40.0;
const REGEN_MIN_FOOD: i32 = 18;
const REGEN_INTERVAL_TICKS: u64 = 80;
const PEACEFUL_HEAL_INTERVAL_TICKS: u64 = 20;
const PEACEFUL_FOOD_INTERVAL_TICKS: u64 = 10;
const REGEN_SATURATED_INTERVAL_TICKS: u64 = 10;
const REGEN_EXHAUSTION: f32 = 6.0;
const STARVATION_INTERVAL_TICKS: u64 = 80;
const VOID_DEPTH: f64 = 64.0;
const VOID_HURT_INTERVAL_TICKS: u64 = 10;
pub(super) const VOID_DAMAGE: f32 = 4.0;

pub(super) const CAMPFIRE_CONTACT_HEIGHT: f64 = 7.0 / 16.0;
const HOT_FLOOR_INTERVAL_TICKS: u64 = 10;
const HOT_FLOOR_SAMPLE_TICKS: u64 = 25;
/// Exact ordinary collision top of unwaterlogged, lit campfires.
pub(super) fn campfire_contact_damage(
    name: &str,
    lit: Option<&str>,
    waterlogged: Option<&str>,
) -> Option<f32> {
    if lit != Some("true") || waterlogged != Some("false") {
        return None;
    }
    match name {
        "campfire" => Some(1.0),
        "soul_campfire" => Some(2.0),
        _ => None,
    }
}

const WATER_SAMPLE_TICKS: u64 = 25;
const MAX_AIR: i16 = 300;
const AIR_RESTORE: i16 = 4;
const DROWNING_AIR: i16 = -20;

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
    /// Volatile countdown only; it is deliberately not stored in player data.
    starvation: Option<(u64, u64)>,
    /// Runtime-only, never reconstructed from a saved location or an old teleport.
    hot_floor_sample: Option<u64>,
    last_hot_floor_damage: Option<u64>,
    water_position_sample: Option<u64>,
    drowning: Option<Drowning>,
    last_void_hurt: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Drowning {
    air: i16,
    observed: u64,
}

pub(super) enum AirMedium {
    Submerged,
    Dry,
    Uncertain,
}

/// Java charges (0.01 * rounded centimetres) * 0.01 for movement
/// with immersed eyes. Limit the experiment to movements of at most 2 blocks.
pub(super) fn submerged_movement_cost(delta: [f64; 3]) -> Option<f32> {
    water_movement_cost(delta, true)
}

/// When feet are immersed but one's eyes are dry, Java charges horizontal
/// distance only. Retain the same bounded three-axis admission.
pub(super) fn wading_movement_cost(delta: [f64; 3]) -> Option<f32> {
    water_movement_cost(delta, false)
}

/// Admit only the same water column or one shared cardinal face.
pub(super) fn water_columns_adjacent(from: [i32; 2], to: [i32; 2]) -> bool {
    matches!(
        (from[0].abs_diff(to[0]), from[1].abs_diff(to[1])),
        (0, 0) | (1, 0) | (0, 1)
    )
}

/// A partial-floor sprint sample must start at the same established height;
/// stepping into it from air or an arbitrary height isn't grounded travel.
pub(super) fn same_grounded_slab_height(previous: f64, current: f64, was_on_ground: bool) -> bool {
    was_on_ground && (previous - current).abs() < 0.001
}

/// Check both ends of a same-cell or cardinal underwater segment. The
/// region owner bounds the vertical interval and already owns/sent the chunk.
pub(super) fn source_water_span(
    from: [i32; 2],
    to: [i32; 2],
    low_y: i32,
    high_y: i32,
    mut source: impl FnMut(i32, i32, i32) -> bool,
) -> bool {
    low_y <= high_y
        && high_y.abs_diff(low_y) <= 4
        && water_columns_adjacent(from, to)
        && (low_y..=high_y).all(|y| source(from[0], y, from[1]) && (from == to || source(to[0], y, to[1])))
}

/// Dry grounded sprint exhaustion uses Java's rounded horizontal
/// centimetres. Keep the existing conservative per-tick cost ceiling.
pub(super) fn sprint_movement_cost(horizontal: f64) -> Option<f32> {
    if !horizontal.is_finite() || !(0.0..=10.0).contains(&horizontal) {
        return None;
    }
    let cm = (horizontal as f32 * 100.0).round();
    (cm > 0.0).then_some((0.1 * cm * 0.01).min(0.2))
}

fn water_movement_cost(delta: [f64; 3], include_vertical: bool) -> Option<f32> {
    let [x, y, z] = delta;
    let horizontal = x * x + z * z;
    let squared = x * x + y * y + z * z;
    if !squared.is_finite() || !(0.0..=4.0).contains(&squared) {
        return None;
    }
    let distance = if include_vertical { squared } else { horizontal };
    let cm = (distance.sqrt() as f32 * 100.0).round();
    (cm > 0.0).then_some((0.01 * cm) * 0.01)
}

/// A known free-water cap continues the same fluid, even when it flows.
pub(super) fn water_continues_above(above: Option<BlockState>) -> Option<bool> {
    let above = above.filter(|state| state.is_valid())?;
    match above.block().name {
        "water" => Some(true),
        "air" | "cave_air" | "void_air" => Some(false),
        _ => None,
    }
}

/// Classify eyes inside an exact source-water block (and above source-water feet).
/// Java uses a full unit under more water and 8/9 of a block for an exposed source.
/// An unknown cap preserves only the existing low, conservative submerged region.
pub(super) fn source_air_medium(fraction: f64, water_above: Option<bool>) -> AirMedium {
    match water_above {
        Some(true) => AirMedium::Submerged,
        Some(false) if fraction < f64::from(8.0_f32 / 9.0) => AirMedium::Submerged,
        Some(false) => AirMedium::Dry,
        None if fraction <= 0.8 => AirMedium::Submerged,
        None => AirMedium::Uncertain,
    }
}

/// Result of a lethal-capable damage attempt, computed from wire-visible health.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VitalDamage {
    Unchanged,
    Hurt,
    Died,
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
            starvation: None,
            hot_floor_sample: None,
            last_hot_floor_damage: None,
            water_position_sample: None,
            drowning: None,
            last_void_hurt: None,
        }
    }
}

impl Vitals {
    /// One pulse for a live player strictly below the dimension's void boundary.
    /// The caller validates game mode and transition state independently.
    pub(super) fn void_hurt_due(&mut self, now: u64, y: f64, min_y: i32) -> bool {
        if !self.is_alive()
            || !y.is_finite()
            || y >= f64::from(min_y) - VOID_DEPTH
            || self.last_void_hurt.is_some_and(|last| {
                now.checked_sub(last)
                    .is_none_or(|age| age < VOID_HURT_INTERVAL_TICKS)
            })
        {
            return false;
        }
        self.last_void_hurt = Some(now);
        true
    }

    /// Restore a living checkpoint exactly, without processing pending exhaustion.
    /// A malformed record is not a request to clamp values or respawn a player.
    pub fn from_saved(health: f32, food: i32, saturation: f32, exhaustion: f32) -> Option<Self> {
        if !valid_amount(health)
            || health > MAX_HEALTH
            || !(0..=MAX_FOOD).contains(&food)
            || !(0.0..=food as f32).contains(&saturation)
            || !(0.0..=MAX_EXHAUSTION).contains(&exhaustion)
        {
            return None;
        }
        Some(Self {
            wire: VitalsSnapshot {
                health,
                food,
                saturation,
            },
            exhaustion,
            starvation: None,
            hot_floor_sample: None,
            last_hot_floor_damage: None,
            water_position_sample: None,
            drowning: None,
            last_void_hurt: None,
        })
    }

    /// The pending value stored separately from wire-visible health and food.
    pub fn saved_exhaustion(&self) -> f32 {
        self.exhaustion
    }

    pub fn snapshot(self) -> VitalsSnapshot {
        self.wire
    }

    pub fn is_alive(&self) -> bool {
        self.wire.health > 0.0
    }

    /// High-effort manoeuvres require strictly more than six food points.
    pub(super) fn has_food_to_sprint(&self) -> bool {
        self.is_alive() && self.wire.food > 6
    }

    pub(super) fn sprint_allowed(&self, sneaking: bool, eating: bool) -> bool {
        !sneaking && !eating && self.has_food_to_sprint()
    }

    pub fn can_eat(&self) -> bool {
        self.is_alive() && self.wire.food < MAX_FOOD
    }

    /// Feed an eligible player. Saturation is the direct additive increment, not a
    /// food modifier. Cap it against the resulting food level, with no overflow or loss.
    /// Full-food, invalid and nonpositive inputs have no effect.
    pub fn feed(&mut self, nutrition: i32, saturation: f32) -> bool {
        if !self.can_eat() || nutrition <= 0 || !valid_amount(saturation) {
            return false;
        }
        self.apply_nutrition(nutrition, saturation)
    }

    /// Honey is allowed at full food, including when saturation is already at cap.
    /// The caller still consumes the exact source even if the visible stats do not change.
    pub(super) fn feed_always_edible(&mut self, nutrition: i32, saturation: f32) -> bool {
        if !self.is_alive() || nutrition <= 0 || !valid_amount(saturation) {
            return false;
        }
        self.apply_nutrition(nutrition, saturation);
        true
    }

    fn apply_nutrition(&mut self, nutrition: i32, saturation: f32) -> bool {
        let previous = self.wire;
        self.wire.food = (self.wire.food + nutrition.min(MAX_FOOD)).min(MAX_FOOD);
        self.reset_starvation();
        let limit = self.wire.food as f32;
        self.wire.saturation = (self.wire.saturation + saturation.min(limit)).min(limit);
        self.wire != previous
    }

    pub fn reset_starvation(&mut self) {
        self.starvation = None;
    }

    /// Check the zero-food timer. The caller applies exactly one point of damage
    /// using the existing death/transmission path. Peaceful suppresses starvation
    /// in this subset, including when a fixture creates an otherwise unusual zero-food state.
    pub fn starvation_due(&mut self, now: u64, difficulty: u8, can_die: bool) -> bool {
        if self.wire.food != 0 || !self.is_alive() || !(1..=3).contains(&difficulty) {
            self.reset_starvation();
            return false;
        }
        let (since, last) = self.starvation.unwrap_or((now, now));
        let since = if now < last { now } else { since };
        if now - since < STARVATION_INTERVAL_TICKS {
            self.starvation = Some((since, now));
            return false;
        }
        // At most one step even after a jump, and no debt at a difficulty's floor.
        self.starvation = Some((now, now));
        match difficulty {
            1 => self.wire.health > 10.0,
            2 => self.wire.health > 1.0,
            3 => can_die || self.wire.health > 1.0,
            _ => false,
        }
    }

    pub(super) fn set_hot_floor_sample(&mut self, sample: Option<u64>) {
        self.hot_floor_sample = sample;
    }

    pub(super) fn has_recent_hot_floor_sample(&self, now: u64) -> bool {
        self.hot_floor_sample
            .and_then(|then| now.checked_sub(then))
            .is_some_and(|age| age <= HOT_FLOOR_SAMPLE_TICKS)
    }

    /// Attempts on stationary hot blocks share one per-player cadence. Walking off
    /// does not reset the last applied opportunity or permit a rapid return to bypass it.
    pub(super) fn hot_floor_due(&mut self, now: u64) -> bool {
        if !self.is_alive()
            || !self.has_recent_hot_floor_sample(now)
            || self.last_hot_floor_damage.is_some_and(|then| {
                now.checked_sub(then)
                    .is_none_or(|age| age < HOT_FLOOR_INTERVAL_TICKS)
            })
        {
            return false;
        }
        self.last_hot_floor_damage = Some(now);
        true
    }

    pub(super) fn air_supply(&self) -> i16 {
        self.drowning.map_or(MAX_AIR, |state| state.air)
    }

    /// The HUD is sampled in normal play; empty/full transitions are immediate.
    pub(super) fn air_supply_update(&self, last: i16, tick: u64) -> Option<i16> {
        let air = self.air_supply();
        (last != air && (air == 0 || air == MAX_AIR || tick % 5 == 0)).then_some(air)
    }

    pub(super) fn sample_water_position(&mut self, now: Option<u64>) {
        self.water_position_sample = now;
        if now.is_none() {
            self.drowning = None;
        }
    }

    pub(super) fn has_recent_water_position(&self, now: u64) -> bool {
        self.water_position_sample
            .and_then(|then| now.checked_sub(then))
            .is_some_and(|age| age <= WATER_SAMPLE_TICKS)
    }

    /// Only known environments consume or slowly restore air. Missing
    /// authoritative terrain/position or discontinuous ticks discard the budget
    /// instead of replaying damage; the budget is never persisted.
    pub(super) fn drowning_due(&mut self, now: u64, medium: AirMedium) -> bool {
        if !self.is_alive() || matches!(medium, AirMedium::Uncertain) || !self.has_recent_water_position(now)
        {
            self.drowning = None;
            return false;
        }
        let submerged = matches!(medium, AirMedium::Submerged);
        if self.drowning.is_none() && !submerged {
            return false;
        }
        let timer = self.drowning.get_or_insert(Drowning {
            air: MAX_AIR,
            observed: now,
        });
        if now == timer.observed {
            return false;
        }
        if now.checked_sub(timer.observed) != Some(1) {
            self.drowning = submerged.then_some(Drowning {
                air: MAX_AIR,
                observed: now,
            });
            return false;
        }
        timer.observed = now;
        if !submerged {
            timer.air += AIR_RESTORE;
            if timer.air >= MAX_AIR {
                self.drowning = None;
            }
            return false;
        }
        timer.air -= 1;
        if timer.air == DROWNING_AIR {
            timer.air = 0;
            return true;
        }
        false
    }

    /// Apply damage without entering a death state. Returns whether the health packet changed.
    pub fn hurt_nonlethal(&mut self, amount: f32) -> bool {
        if !self.is_alive() || !valid_amount(amount) {
            return false;
        }
        let previous = self.wire.health;
        self.wire.health = (previous - amount.min(MAX_HEALTH)).max(previous.min(MIN_HEALTH));
        self.wire.health != previous
    }

    /// Apply damage down to zero, reporting death only on the living-to-dead transition.
    pub fn hurt_lethal(&mut self, amount: f32) -> VitalDamage {
        if !self.is_alive() || !valid_amount(amount) {
            return VitalDamage::Unchanged;
        }
        let previous = self.wire.health;
        self.wire.health = (previous - amount.min(MAX_HEALTH)).max(0.0);
        if !self.is_alive() {
            VitalDamage::Died
        } else if self.wire.health == previous {
            VitalDamage::Unchanged
        } else {
            VitalDamage::Hurt
        }
    }

    /// Restore up to full health. Returns whether the health packet changed.
    pub fn heal(&mut self, amount: f32) -> bool {
        if !self.is_alive() || !valid_amount(amount) {
            return false;
        }
        let previous = self.wire.health;
        self.wire.health = (previous + amount.min(MAX_HEALTH)).min(MAX_HEALTH);
        self.wire.health != previous
    }

    /// One harvested block costs 0.005 exhaustion (Java Block.playerDestroy).
    pub(super) fn exhaust_for_mined_block(&mut self) -> bool {
        self.exhaust(0.005)
    }

    /// One accepted player attack costs 0.1 exhaustion (Java 1.21.11 Player.attack).
    pub(super) fn exhaust_for_melee(&mut self) -> bool {
        self.exhaust(0.1)
    }

    /// Apply one saturation/food deduction per complete four points of exhaustion. In this
    /// small session model complete steps are applied immediately, not spread across food ticks.
    /// Subthreshold accumulation changes no wire field and must not emit a health packet.
    pub fn exhaust(&mut self, amount: f32) -> bool {
        if !self.is_alive() || !valid_amount(amount) {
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

/// A deterministic session timer for gated slow and saturated natural regeneration.
/// Caller observes it once per eligible gameplay tick; a clock jump never catches up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct NaturalRegen {
    eligible_since: Option<u64>,
    last_tick: Option<u64>,
    peaceful: bool,
    peaceful_food_since: Option<u64>,
    peaceful_saturation_since: Option<u64>,
}

impl NaturalRegen {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn eligible(stats: &Vitals) -> bool {
        stats.is_alive() && stats.wire.food >= REGEN_MIN_FOOD && stats.wire.health < MAX_HEALTH
    }

    /// Common peaceful healing and food refill; no food/saturation is spent on healing.
    /// An independent opt-in can also refill saturation at full food.
    pub fn tick_peaceful(&mut self, now: u64, stats: &mut Vitals) -> bool {
        if !self.peaceful || self.last_tick.is_some_and(|last| now < last) {
            self.reset();
        }
        if !stats.is_alive() {
            self.reset();
            return false;
        }
        self.peaceful = true;
        self.last_tick = Some(now);
        let mut changed = false;
        if Self::due(
            &mut self.eligible_since,
            now,
            stats.wire.health < MAX_HEALTH,
            PEACEFUL_HEAL_INTERVAL_TICKS,
        ) {
            changed = stats.heal(1.0);
        }
        if Self::due(
            &mut self.peaceful_food_since,
            now,
            stats.wire.food < MAX_FOOD,
            PEACEFUL_FOOD_INTERVAL_TICKS,
        ) {
            stats.wire.food += 1;
            stats.reset_starvation();
            changed = true;
        }
        changed
    }

    /// One point per peaceful second at full food, in the bounded 1.21.11
    /// subset. Below full food we preserve the saturation <= food invariant.
    pub(super) fn tick_peaceful_saturation(&mut self, now: u64, stats: &mut Vitals) -> bool {
        if Self::due(
            &mut self.peaceful_saturation_since,
            now,
            self.peaceful
                && stats.is_alive()
                && stats.wire.food == MAX_FOOD
                && stats.wire.saturation < MAX_FOOD as f32,
            PEACEFUL_HEAL_INTERVAL_TICKS,
        ) {
            stats.wire.saturation = (stats.wire.saturation + 1.0).min(MAX_FOOD as f32);
            true
        } else {
            false
        }
    }

    fn due(since: &mut Option<u64>, now: u64, eligible: bool, interval: u64) -> bool {
        if !eligible {
            *since = None;
            return false;
        }
        let start = *since.get_or_insert(now);
        if now.saturating_sub(start) < interval {
            return false;
        }
        *since = Some(now);
        true
    }

    /// Observe one tick; a long elapsed interval can grant at most one healing step.
    /// An ineligible observation or a backwards clock clears the old interval.
    /// Return true only if a field in the health packet changed.
    pub fn tick(&mut self, now: u64, stats: &mut Vitals, saturated_regen: bool) -> bool {
        if self.peaceful {
            self.reset();
        }
        if !Self::eligible(stats) {
            self.reset();
            return false;
        }
        if self.last_tick.is_some_and(|last| now < last) {
            self.reset();
        }
        self.last_tick = Some(now);
        let since = *self.eligible_since.get_or_insert(now);
        let fast = saturated_regen && stats.wire.food == MAX_FOOD && stats.wire.saturation > 0.0;
        let interval = if fast {
            REGEN_SATURATED_INTERVAL_TICKS
        } else {
            REGEN_INTERVAL_TICKS
        };
        if now.saturating_sub(since) < interval {
            return false;
        }

        let previous = stats.snapshot();
        if fast {
            let exhaustion = stats.wire.saturation.min(REGEN_EXHAUSTION);
            stats.heal(exhaustion / REGEN_EXHAUSTION);
            stats.exhaust(exhaustion);
        } else {
            stats.heal(1.0);
            stats.exhaust(REGEN_EXHAUSTION);
        }
        if Self::eligible(stats) {
            self.eligible_since = Some(now);
        } else {
            self.reset();
        }
        stats.snapshot() != previous
    }
}

fn valid_amount(amount: f32) -> bool {
    amount.is_finite() && amount > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn void_hurt_is_strictly_below_dimension_boundary_and_never_reticks_early() {
        let mut vitals = Vitals::default();
        assert!(!vitals.void_hurt_due(10, -128.0, -64));
        assert!(!vitals.void_hurt_due(10, f64::NEG_INFINITY, -64));
        assert!(vitals.void_hurt_due(10, -128.01, -64));
        assert!(!vitals.void_hurt_due(10, -128.01, -64));
        assert!(!vitals.void_hurt_due(19, -129.0, -64));
        assert!(!vitals.void_hurt_due(20, -128.0, -64));
        assert!(vitals.void_hurt_due(20, -65.0, 0));
        assert_eq!(vitals.hurt_lethal(20.0), VitalDamage::Died);
        assert!(!vitals.void_hurt_due(30, -65.0, 0));
    }

    #[test]
    fn slab_sprint_rejects_airborne_and_height_changes_before_charging() {
        assert!(same_grounded_slab_height(4.5, 4.5, true));
        assert!(!same_grounded_slab_height(4.5, 4.5, false));
        assert!(!same_grounded_slab_height(4.515, 4.5, true));
        assert!(!same_grounded_slab_height(f64::NAN, 4.5, true));
    }

    #[test]
    fn dry_sprint_cost_uses_whole_centimetres_and_keeps_the_existing_cap() {
        assert_eq!(sprint_movement_cost(0.0), None);
        assert_eq!(sprint_movement_cost(0.004), None);
        assert_eq!(sprint_movement_cost(0.006), sprint_movement_cost(0.014));
        assert_eq!(sprint_movement_cost(0.014), Some(0.1_f32 * 0.01));
        assert_eq!(sprint_movement_cost(0.016), Some(0.1_f32 * 2.0 * 0.01));
        assert_eq!(sprint_movement_cost(3.0), Some(0.2));
        for invalid in [f64::NAN, f64::INFINITY, -0.01, 10.01] {
            assert_eq!(sprint_movement_cost(invalid), None);
        }
    }

    #[test]
    fn wading_sample_admits_exact_cardinal_neighbors_but_not_diagonal_or_skipped_cells() {
        for to in [[-17, -16], [-16, -16], [-18, -16], [-17, -15], [-17, -17]] {
            assert!(water_columns_adjacent([-17, -16], to));
        }
        for to in [[-16, -15], [-19, -16], [-17, -13], [i32::MAX, i32::MIN]] {
            assert!(!water_columns_adjacent([-17, -16], to));
        }
    }

    #[test]
    fn wading_exhaustion_only_uses_rounded_horizontal_distance() {
        assert_eq!(
            wading_movement_cost([0.33, 0.17, 0.0]),
            Some((0.01 * 33.0) * 0.01)
        );
        assert_eq!(wading_movement_cost([0.0, 0.17, 0.0]), None);
        assert_eq!(wading_movement_cost([0.33, 2.0, 0.0]), None);
        assert_eq!(wading_movement_cost([0.33, f64::NAN, 0.0]), None);
    }

    #[test]
    fn submerged_cardinal_span_needs_source_water_in_both_columns() {
        let start = [-3, 5];
        let end = [-2, 5];
        let mut checked = Vec::new();
        assert!(source_water_span(start, end, 4, 6, |x, y, z| {
            checked.push((x, y, z));
            true
        }));
        assert_eq!(checked.len(), 6);
        for obstacle in checked {
            assert!(!source_water_span(start, end, 4, 6, |x, y, z| (x, y, z) != obstacle));
        }
        assert!(!source_water_span(start, [-2, 6], 4, 6, |_, _, _| panic!(
            "diagonal"
        )));
        assert!(!source_water_span(start, end, 4, 9, |_, _, _| panic!(
            "oversized span"
        )));
    }

    #[test]
    fn submerged_exhaustion_uses_rounded_three_axis_distance() {
        assert_eq!(submerged_movement_cost([0.0; 3]), None);
        assert_eq!(submerged_movement_cost([0.004, 0.0, 0.0]), None);
        assert_eq!(submerged_movement_cost([0.3, 0.4, 0.0]), Some(0.005));
        assert_eq!(submerged_movement_cost([0.0, 2.0, 0.0]), Some(0.02));
        assert_eq!(submerged_movement_cost([2.001, 0.0, 0.0]), None);
        assert_eq!(submerged_movement_cost([f64::NAN, 0.0, 0.0]), None);
    }

    #[test]
    fn peaceful_saturation_starts_only_at_full_food_and_caps_without_catch_up() {
        let mut stats = Vitals::from_saved(20.0, 19, 18.5, 0.0).unwrap();
        let mut regen = NaturalRegen::default();
        for tick in [100, 109] {
            assert!(!regen.tick_peaceful(tick, &mut stats));
            assert!(!regen.tick_peaceful_saturation(tick, &mut stats));
        }
        assert!(regen.tick_peaceful(110, &mut stats));
        assert!(!regen.tick_peaceful_saturation(110, &mut stats));
        assert!(!regen.tick_peaceful_saturation(129, &mut stats));
        assert!(regen.tick_peaceful_saturation(130, &mut stats));
        assert_eq!(stats.snapshot().saturation, 19.5);
        assert!(regen.tick_peaceful_saturation(1000, &mut stats));
        assert_eq!(stats.snapshot().saturation, 20.0);
        assert!(!regen.tick_peaceful_saturation(1020, &mut stats));
        assert!(stats.exhaust(4.0));
        regen.reset();
        assert!(!regen.tick_peaceful_saturation(1100, &mut stats));
    }

    #[test]
    fn harvested_block_exhaustion_uses_exact_vanilla_increment() {
        let mut v = Vitals::default();
        assert!(!v.exhaust(3.997));
        assert!(v.exhaust_for_mined_block());
        assert_eq!(v.snapshot().saturation, 4.0);
        assert!((v.saved_exhaustion() - 0.002).abs() < 0.000_001);
        assert!(!v.exhaust(3.994));
        assert!(v.exhaust_for_mined_block());
        assert_eq!(v.snapshot().saturation, 3.0);
    }

    #[test]
    fn two_direct_harvest_costs_cross_once_and_leave_the_exact_residual_exhaustion() {
        let mut vitals = Vitals::default();
        assert!(!vitals.exhaust(3.991));
        assert!(!vitals.exhaust_for_mined_block());
        assert_eq!(vitals.snapshot().saturation, 5.0);
        assert!(vitals.exhaust_for_mined_block());
        assert_eq!(vitals.snapshot().saturation, 4.0);
        assert!((vitals.saved_exhaustion() - 0.001).abs() < 0.000_001);
        assert!(!vitals.exhaust(3.995));
        assert!(vitals.exhaust(0.005));
        assert_eq!(vitals.snapshot().saturation, 3.0);
    }

    #[test]
    fn exact_source_water_eye_height_requires_known_cap_for_edge_cases() {
        let surface = f64::from(8.0_f32 / 9.0);
        assert!(matches!(
            source_air_medium(0.95, Some(true)),
            AirMedium::Submerged
        ));
        assert!(matches!(
            source_air_medium(surface - 0.001, Some(false)),
            AirMedium::Submerged
        ));
        assert!(matches!(source_air_medium(surface, Some(false)), AirMedium::Dry));
        assert!(matches!(source_air_medium(0.95, Some(false)), AirMedium::Dry));
        assert!(matches!(source_air_medium(0.95, None), AirMedium::Uncertain));
        assert!(matches!(source_air_medium(0.7, None), AirMedium::Submerged));
    }

    #[test]
    fn flowing_water_above_keeps_high_eyes_submerged_in_the_lower_source() {
        for level in [0, 3, 8, 15] {
            let cap = BlockState::parse(&format!("water[level={level}]")).unwrap();
            assert!(matches!(
                source_air_medium(0.96, water_continues_above(Some(cap))),
                AirMedium::Submerged
            ));
        }
        let classify = |above| source_air_medium(0.96, water_continues_above(above));
        assert!(matches!(classify(Some(BlockState::AIR)), AirMedium::Dry));
        assert!(matches!(
            classify(Some(BlockState(u16::MAX))),
            AirMedium::Uncertain
        ));
        assert!(matches!(classify(None), AirMedium::Uncertain));
    }

    #[test]
    fn air_display_samples_authoritative_timer_and_resets_immediately() {
        let mut vitals = Vitals::default();
        assert_eq!(vitals.air_supply_update(300, 0), None);
        for tick in 0..=5 {
            vitals.sample_water_position(Some(tick));
            assert!(!vitals.drowning_due(tick, AirMedium::Submerged));
        }
        assert_eq!(vitals.air_supply_update(300, 4), None);
        assert_eq!(vitals.air_supply_update(300, 5), Some(295));
        assert_eq!(vitals.air_supply_update(295, 5), None);
        vitals.sample_water_position(None);
        assert_eq!(vitals.air_supply_update(295, 6), Some(300));
    }

    #[test]
    fn always_edible_nutrition_can_be_accepted_without_any_wire_stat_change() {
        let mut saturated = Vitals::from_saved(20.0, 20, 20.0, 0.0).unwrap();
        let before = saturated.snapshot();
        assert!(!saturated.feed(6, 1.2));
        assert!(saturated.feed_always_edible(6, 1.2));
        assert_eq!(saturated.snapshot(), before);
        assert!(saturated.exhaust(4.0));
        assert!(saturated.feed_always_edible(6, 1.2));
        assert_eq!(saturated.snapshot(), before);
    }

    #[test]
    fn honey_can_increase_full_food_saturation_and_never_resurrect() {
        let mut v = Vitals::default();
        assert!(!v.can_eat());
        assert!(!v.feed(6, 1.2));
        assert!(v.feed_always_edible(6, 1.2));
        assert_eq!(v.wire.food, 20);
        assert_eq!(v.wire.saturation, 6.2);
        v.wire.saturation = 20.0;
        assert!(v.feed_always_edible(6, 1.2));
        assert_eq!(v.wire.saturation, 20.0);
        v.wire.health = 0.0;
        assert!(!v.feed_always_edible(6, 1.2));
    }

    #[test]
    fn drowning_waits_full_air_budget_and_never_charges_twice_per_tick() {
        let mut vitals = Vitals::default();
        for tick in 0..=340 {
            vitals.sample_water_position(Some(tick));
            assert_eq!(
                vitals.drowning_due(tick, AirMedium::Submerged),
                matches!(tick, 320 | 340)
            );
            assert!(!vitals.drowning_due(tick, AirMedium::Submerged));
        }
    }

    #[test]
    fn limited_surface_time_restores_four_air_per_tick_up_to_full() {
        let mut vitals = Vitals::default();
        for tick in 0..=320 {
            vitals.sample_water_position(Some(tick));
            assert_eq!(vitals.drowning_due(tick, AirMedium::Submerged), tick == 320);
        }
        for tick in 321..=330 {
            vitals.sample_water_position(Some(tick));
            assert!(!vitals.drowning_due(tick, AirMedium::Dry));
            assert!(!vitals.drowning_due(tick, AirMedium::Dry));
        }
        // Ten dry ticks restored 40 air: exactly 60 more submerged ticks to damage.
        for tick in 331..=390 {
            vitals.sample_water_position(Some(tick));
            assert_eq!(vitals.drowning_due(tick, AirMedium::Submerged), tick == 390);
        }
        for tick in 391..=490 {
            vitals.sample_water_position(Some(tick));
            assert!(!vitals.drowning_due(tick, AirMedium::Dry));
        }
        for tick in 491..=811 {
            vitals.sample_water_position(Some(tick));
            assert_eq!(vitals.drowning_due(tick, AirMedium::Submerged), tick == 811);
        }
    }

    #[test]
    fn stale_teleport_and_noncontiguous_water_samples_reset_drowning() {
        let mut vitals = Vitals::default();
        for tick in 0..320 {
            vitals.sample_water_position(Some(tick));
            assert!(!vitals.drowning_due(tick, AirMedium::Submerged));
        }
        for tick in 320..=344 {
            assert_eq!(
                vitals.drowning_due(tick, AirMedium::Submerged),
                matches!(tick, 320 | 340)
            );
        }
        assert!(!vitals.drowning_due(345, AirMedium::Submerged)); // Sample age is now 26.
        vitals.sample_water_position(Some(346));
        assert!(!vitals.drowning_due(346, AirMedium::Submerged));
        vitals.sample_water_position(Some(400));
        assert!(!vitals.drowning_due(400, AirMedium::Submerged));
        vitals.sample_water_position(None);
        assert!(!vitals.drowning_due(401, AirMedium::Submerged));
        for tick in 402..=720 {
            vitals.sample_water_position(Some(tick));
            assert!(!vitals.drowning_due(tick, AirMedium::Submerged));
        }
        vitals.sample_water_position(Some(721));
        assert!(!vitals.drowning_due(721, AirMedium::Uncertain));
        vitals.sample_water_position(Some(722));
        assert!(!vitals.drowning_due(722, AirMedium::Submerged));
    }

    #[test]
    fn only_lit_dry_normal_and_soul_campfires_have_exact_contact_damage() {
        let damage = |name| campfire_contact_damage(name, Some("true"), Some("false"));
        assert_eq!(damage("campfire"), Some(1.0));
        assert_eq!(damage("soul_campfire"), Some(2.0));
        assert_eq!(damage("magma_block"), None);
        for name in ["campfire", "soul_campfire"] {
            assert_eq!(campfire_contact_damage(name, Some("false"), Some("false")), None);
            assert_eq!(campfire_contact_damage(name, Some("true"), Some("true")), None);
            assert_eq!(campfire_contact_damage(name, Some("true"), None), None);
        }
    }

    #[test]
    fn hot_floor_requires_recent_grounded_sample_and_does_not_stack_on_reentry() {
        let mut vitals = Vitals::default();
        assert!(!vitals.hot_floor_due(100));
        vitals.set_hot_floor_sample(Some(100));
        assert!(vitals.hot_floor_due(100));
        assert!(!vitals.hot_floor_due(100));
        assert!(!vitals.hot_floor_due(109));
        vitals.set_hot_floor_sample(None);
        assert!(!vitals.hot_floor_due(110));
        vitals.set_hot_floor_sample(Some(108));
        assert!(!vitals.hot_floor_due(108));
        assert!(vitals.hot_floor_due(110));
        assert!(!vitals.hot_floor_due(134));
        vitals.set_hot_floor_sample(Some(134));
        assert!(vitals.hot_floor_due(134));
        let restored = Vitals::from_saved(20.0, 20, 5.0, 0.0).unwrap();
        assert!(!restored.has_recent_hot_floor_sample(134));
    }

    #[test]
    fn peaceful_independently_refills_hunger_and_heals_without_exhaustion() {
        let mut stats = Vitals::from_saved(18.5, 17, 0.0, 0.25).unwrap();
        let mut regen = NaturalRegen::default();
        assert!(!regen.tick_peaceful(5, &mut stats));
        assert!(!regen.tick_peaceful(14, &mut stats));
        assert!(regen.tick_peaceful(15, &mut stats));
        assert_eq!((stats.wire.health, stats.wire.food), (18.5, 18));
        assert!(regen.tick_peaceful(25, &mut stats));
        assert_eq!((stats.wire.health, stats.wire.food), (19.5, 19));
        assert!(regen.tick_peaceful(1000, &mut stats));
        assert_eq!((stats.wire.health, stats.wire.food), (20.0, 20));
        assert!(!regen.tick_peaceful(2000, &mut stats));
        assert_eq!((stats.wire.saturation, stats.saved_exhaustion()), (0.0, 0.25));
    }

    #[test]
    fn peaceful_timers_reset_on_mode_change_backward_tick_and_death() {
        let mut stats = Vitals::from_saved(18.0, 19, 0.0, 0.0).unwrap();
        let mut regen = NaturalRegen::default();
        assert!(!regen.tick_peaceful(90, &mut stats));
        assert!(!regen.tick_peaceful(80, &mut stats));
        assert!(!regen.tick_peaceful(89, &mut stats));
        assert!(regen.tick_peaceful(90, &mut stats));
        assert!(!regen.tick(150, &mut stats, false));
        assert!(!regen.tick_peaceful(200, &mut stats));
        assert!(!regen.tick_peaceful(219, &mut stats));
        assert!(regen.tick_peaceful(220, &mut stats));
        assert_eq!(stats.wire.health, 19.0);
        assert!(matches!(stats.hurt_lethal(20.0), VitalDamage::Died));
        assert!(!regen.tick_peaceful(500, &mut stats));
        assert_eq!(stats.wire.health, 0.0);
    }

    #[test]
    fn saturated_regeneration_uses_ten_ticks_and_fractional_vanilla_amount() {
        let mut stats = Vitals::from_saved(18.0, 20, 5.0, 0.0).unwrap();
        let mut regen = NaturalRegen::default();
        assert!(!regen.tick(50, &mut stats, true));
        assert!(!regen.tick(59, &mut stats, true));
        assert!(regen.tick(60, &mut stats, true));
        assert_eq!(stats.snapshot().health, 18.0 + 5.0 / 6.0);
        assert_eq!(stats.snapshot().saturation, 4.0);
        assert_eq!(stats.saved_exhaustion(), 1.0);
        assert!(!regen.tick(60, &mut stats, true));
        assert!(regen.tick(70, &mut stats, true));
        assert_eq!(stats.snapshot().health, (18.0 + 5.0 / 6.0) + 4.0 / 6.0);
        assert_eq!(stats.snapshot().saturation, 3.0);
        assert!(regen.tick(1000, &mut stats, true));
        assert_eq!(stats.snapshot().health, 20.0);
        assert_eq!(stats.snapshot().saturation, 2.0);
        assert!(!regen.tick(1000, &mut stats, true));

        for (food, sat) in [(19, 5.0), (20, 0.0)] {
            let mut stats = Vitals::from_saved(10.0, food, sat, 0.0).unwrap();
            let mut regen = NaturalRegen::default();
            assert!(!regen.tick(0, &mut stats, true));
            assert!(!regen.tick(10, &mut stats, true));
            assert!(!regen.tick(79, &mut stats, true));
            assert!(regen.tick(80, &mut stats, true));
            assert_eq!(stats.snapshot().health, 11.0);
        }
        let mut high = Vitals::from_saved(10.0, 20, 12.0, 0.0).unwrap();
        let mut regen = NaturalRegen::default();
        assert!(!regen.tick(0, &mut high, true));
        assert!(regen.tick(10, &mut high, true));
        assert_eq!(high.snapshot().health, 11.0, "cannot heal more than one per step");
        assert_eq!(high.saved_exhaustion(), 2.0, "exhaustion formula caps at six");
    }

    #[test]
    fn zero_food_timing_floors_and_session_resets() {
        let mut empty = Vitals::from_saved(20.0, 0, 0.0, 0.0).unwrap();
        assert!(!empty.starvation_due(10, 2, false));
        assert!(!empty.starvation_due(89, 2, false));
        assert!(empty.starvation_due(90, 2, false));
        assert!(!empty.starvation_due(90, 2, false));
        assert!(empty.starvation_due(900, 2, false));
        assert!(!empty.starvation_due(900, 2, false));
        assert!(!empty.starvation_due(890, 2, false));
        assert!(!empty.starvation_due(969, 2, false));
        assert!(empty.starvation_due(970, 2, false));
        assert!(empty.feed(1, 0.2));
        assert!(empty.exhaust(8.0));
        assert!(!empty.starvation_due(1100, 2, false));
        assert!(!empty.starvation_due(1179, 2, false));
        assert!(empty.starvation_due(1180, 2, false));
        empty.reset_starvation();
        assert!(!empty.starvation_due(1400, 2, false));
        assert!(!empty.starvation_due(1479, 2, false));
        assert!(empty.starvation_due(1480, 2, false));

        for (difficulty, health, can_die, expect) in [
            (0, 20.0, true, false),
            (1, 10.0, true, false),
            (1, 10.5, false, true),
            (2, 1.0, true, false),
            (2, 1.5, false, true),
            (3, 1.0, false, false),
            (3, 1.0, true, true),
            (4, 20.0, true, false),
        ] {
            let mut stats = Vitals::from_saved(health, 0, 0.0, 0.0).unwrap();
            assert!(!stats.starvation_due(0, difficulty, can_die));
            assert_eq!(stats.starvation_due(80, difficulty, can_die), expect);
        }
    }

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
    fn melee_exhaustion_is_fractional_and_visible_only_on_threshold_crossing() {
        let mut vitals = Vitals::default();
        let initial = vitals.snapshot();
        assert!(!vitals.exhaust(3.85));
        assert!(!vitals.exhaust_for_melee());
        assert_eq!(vitals.snapshot(), initial);
        assert!(vitals.exhaust_for_melee());
        assert_eq!(vitals.snapshot().saturation, 4.0);
        assert!((vitals.saved_exhaustion() - 0.05).abs() < 0.00001);
        assert_eq!(vitals.snapshot().food, initial.food);
        assert_eq!(vitals.snapshot().health, initial.health);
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
    fn crouch_blocks_survival_sprint_independently_of_the_food_threshold() {
        let v = Vitals::default();
        assert!(v.sprint_allowed(false, false));
        assert!(!v.sprint_allowed(true, false));
        let hungry = Vitals::from_saved(20.0, 6, 0.0, 0.0).unwrap();
        assert!(!hungry.sprint_allowed(false, false));
        assert!(!hungry.sprint_allowed(true, false));
    }

    #[test]
    fn active_food_use_disallows_sprinting_even_with_ample_hunger_budget() {
        let vitals = Vitals::default();
        assert!(vitals.sprint_allowed(false, false));
        assert!(!vitals.sprint_allowed(false, true));
        assert!(!vitals.sprint_allowed(true, true));
    }

    #[test]
    fn sprint_food_threshold_is_strict_and_dead_vitals_cannot_sprint() {
        for food in 0..=20 {
            let mut vitals = Vitals::from_saved(20.0, food, 0.0, 0.0).unwrap();
            assert_eq!(vitals.has_food_to_sprint(), food > 6);
            assert_eq!(vitals.hurt_lethal(20.0), VitalDamage::Died);
            assert!(!vitals.has_food_to_sprint());
        }
    }

    #[test]
    fn feeding_validates_values_and_caps_saturation_at_resulting_food_without_loss() {
        let mut vitals = Vitals::default();
        assert!(!vitals.can_eat());
        assert!(!vitals.feed(1, 2.0));
        assert!(vitals.exhaust(36.0));
        assert_eq!(vitals.snapshot().food, 16);
        assert!(vitals.can_eat());

        let before = vitals;
        for (food, sat) in [
            (0, 1.0),
            (-1, 1.0),
            (1, 0.0),
            (1, -0.5),
            (1, f32::NAN),
            (1, f32::INFINITY),
        ] {
            assert!(!vitals.feed(food, sat));
            assert_eq!(vitals, before);
        }
        assert!(vitals.feed(1, f32::MAX));
        assert_eq!(vitals.snapshot().food, 17);
        assert_eq!(vitals.snapshot().saturation, 17.0);
        assert!(vitals.feed(i32::MAX, 0.5));
        assert_eq!(vitals.snapshot().food, 20);
        assert_eq!(vitals.snapshot().saturation, 17.5);
        assert!(
            !vitals.feed(1, 20.0),
            "food cannot boost saturation when already full"
        );
        assert_eq!(vitals.snapshot().saturation, 17.5);
    }

    #[test]
    fn regeneration_waits_full_eligible_interval_and_spends_six_exhaustion() {
        let mut stats = Vitals::default();
        let mut regen = NaturalRegen::default();
        assert!(!regen.tick(0, &mut stats, false), "full health is never eligible");
        stats.hurt_nonlethal(4.0);
        assert!(!regen.tick(101, &mut stats, false));
        for tick in 102..181 {
            assert!(!regen.tick(tick, &mut stats, false));
        }
        assert!(regen.tick(181, &mut stats, false));
        assert_eq!(stats.snapshot().health, 17.0);
        assert_eq!(stats.snapshot().food, 20);
        assert_eq!(stats.snapshot().saturation, 4.0);
        assert_eq!(stats.exhaustion, 2.0);
        assert!(
            !regen.tick(181, &mut stats, false),
            "duplicate tick cannot heal again"
        );
        assert!(!regen.tick(260, &mut stats, false));
        assert!(regen.tick(261, &mut stats, false));
        assert_eq!(stats.snapshot().health, 18.0);
        assert_eq!(stats.snapshot().saturation, 2.0);
        assert_eq!(stats.exhaustion, 0.0);
    }

    #[test]
    fn eligibility_loss_regression_and_explicit_reset_discard_previous_progress() {
        let mut stats = Vitals::default();
        let mut regen = NaturalRegen::default();
        stats.hurt_nonlethal(3.0);
        assert!(!regen.tick(100, &mut stats, false));
        assert!(!regen.tick(179, &mut stats, false));
        stats.exhaust(32.0);
        assert_eq!(stats.snapshot().food, 17);
        assert!(!regen.tick(200, &mut stats, false));
        assert!(stats.feed(1, 0.25));
        assert!(!regen.tick(500, &mut stats, false));
        assert!(!regen.tick(570, &mut stats, false));
        assert!(!regen.tick(560, &mut stats, false)); // Passed the anchor but below the latest tick.
        assert!(!regen.tick(639, &mut stats, false));
        regen.reset();
        assert!(!regen.tick(640, &mut stats, false));
        assert!(!regen.tick(719, &mut stats, false));
        assert!(regen.tick(720, &mut stats, false));
        assert_eq!(stats.snapshot().health, 18.0);
        assert_eq!(stats.snapshot().food, 18);
        assert_eq!(stats.snapshot().saturation, 0.0);
    }

    #[test]
    fn long_gap_grants_one_heal_and_capped_result_resets_the_timer() {
        let mut stats = Vitals::default();
        let mut regen = NaturalRegen::default();
        stats.hurt_nonlethal(1.5);
        assert!(!regen.tick(10, &mut stats, false));
        assert!(regen.tick(u64::MAX - 80, &mut stats, false));
        assert_eq!(stats.snapshot().health, 19.5);
        assert!(!regen.tick(u64::MAX - 1, &mut stats, false));
        assert!(regen.tick(u64::MAX, &mut stats, false));
        assert_eq!(stats.snapshot().health, 20.0);
        stats.hurt_nonlethal(1.0);
        assert!(!regen.tick(0, &mut stats, false));
        assert!(!regen.tick(79, &mut stats, false));
        assert!(regen.tick(80, &mut stats, false));
        assert_eq!(stats.snapshot().health, 20.0);
    }

    #[test]
    fn lethal_damage_reports_death_once_and_nonlethal_never_increases_health() {
        let mut stats = Vitals::default();
        assert!(stats.is_alive());
        assert_eq!(stats.hurt_lethal(f32::MIN_POSITIVE), VitalDamage::Unchanged);
        assert_eq!(stats.hurt_lethal(19.75), VitalDamage::Hurt);
        assert_eq!(stats.snapshot().health, 0.25);
        assert!(!stats.hurt_nonlethal(5.0));
        assert_eq!(stats.snapshot().health, 0.25);
        assert_eq!(stats.hurt_lethal(0.25), VitalDamage::Died);
        assert!(!stats.is_alive());
        assert_eq!(stats.snapshot().health, 0.0);
        assert_eq!(stats.hurt_lethal(f32::MAX), VitalDamage::Unchanged);
    }

    #[test]
    fn dead_stats_are_inert_and_reset_regeneration() {
        let mut stats = Vitals::default();
        let mut regen = NaturalRegen::default();
        assert!(stats.exhaust(25.0));
        assert!(stats.can_eat());
        assert_eq!(stats.hurt_lethal(1.0), VitalDamage::Hurt);
        assert!(!regen.tick(10, &mut stats, false));
        assert_eq!(stats.hurt_lethal(f32::MAX), VitalDamage::Died);
        let dead = stats;
        assert!(!stats.can_eat());
        assert!(!stats.feed(4, 3.0));
        assert!(!stats.heal(f32::MAX));
        assert!(!stats.exhaust(4.0));
        assert!(!stats.hurt_nonlethal(1.0));
        assert!(!regen.tick(90, &mut stats, false));
        assert!(!regen.tick(1_000, &mut stats, false));
        assert_eq!(stats, dead);
        assert_eq!(regen, NaturalRegen::default());
    }

    #[test]
    fn living_checkpoint_roundtrips_exact_bits_and_hidden_pending_exhaustion() {
        let health = f32::from_bits(0x3E00_0001);
        let saturation = f32::from_bits(0x3F80_0001);
        let mut stats = Vitals::from_saved(health, 13, saturation, 40.0).unwrap();
        let snapshot = stats.snapshot();
        assert_eq!(snapshot.health.to_bits(), health.to_bits());
        assert_eq!(snapshot.food, 13);
        assert_eq!(snapshot.saturation.to_bits(), saturation.to_bits());
        assert_eq!(stats.saved_exhaustion().to_bits(), 40.0_f32.to_bits());
        assert_ne!(stats, Vitals::from_saved(health, 13, saturation, 39.0).unwrap());
        assert!(stats.exhaust(0.25));
        assert_eq!(stats.saved_exhaustion(), 0.0);

        let zero = Vitals::from_saved(20.0, 0, -0.0, -0.0).unwrap();
        assert_eq!(zero.snapshot().saturation.to_bits(), (-0.0_f32).to_bits());
        assert_eq!(zero.saved_exhaustion().to_bits(), (-0.0_f32).to_bits());
        assert_eq!(
            Vitals::from_saved(20.0, 20, 20.0, 0.0)
                .unwrap()
                .snapshot()
                .saturation,
            20.0
        );
    }

    #[test]
    fn checkpoints_reject_nonliving_or_out_of_range_fields() {
        for (h, f, s, e) in [
            (0.0, 20, 5.0, 0.0),
            (-0.0, 20, 5.0, 0.0),
            (-1.0, 20, 5.0, 0.0),
            (20.01, 20, 5.0, 0.0),
            (f32::NAN, 20, 5.0, 0.0),
            (f32::INFINITY, 20, 5.0, 0.0),
            (20.0, -1, 0.0, 0.0),
            (20.0, 21, 0.0, 0.0),
            (20.0, 3, 3.01, 0.0),
            (20.0, 20, -0.01, 0.0),
            (20.0, 20, f32::NAN, 0.0),
            (20.0, 20, f32::INFINITY, 0.0),
            (20.0, 20, 5.0, -0.01),
            (20.0, 20, 5.0, 40.01),
            (20.0, 20, 5.0, f32::NAN),
            (20.0, 20, 5.0, f32::INFINITY),
        ] {
            assert!(Vitals::from_saved(h, f, s, e).is_none());
        }
    }

    #[test]
    fn invalid_amounts_leave_visible_and_hidden_state_unchanged() {
        let mut vitals = Vitals::default();
        assert!(!vitals.exhaust(3.75));
        let unchanged = vitals;
        for bad in [0.0, -0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!vitals.hurt_nonlethal(bad));
            assert_eq!(vitals.hurt_lethal(bad), VitalDamage::Unchanged);
            assert!(!vitals.heal(bad));
            assert!(!vitals.exhaust(bad));
            assert_eq!(vitals, unchanged, "bad amount: {bad}");
        }
        assert!(vitals.exhaust(0.25));
        assert_eq!(vitals.snapshot().saturation, 4.0);
    }
}
