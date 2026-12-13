//! Authoritative timing for narrow dry, grounded, stationary mining subsets.
//!
//! Only the per-player attempt lives here. The runtime validates game mode, standing support,
//! any fluid or unsupported modifiers, reach, visible face, world ownership, and terrain
//! protection before calling these methods (and cancels on intervening invalid changes).
//! The pickaxe path only plans tool wear and loot; it does not activate runtime mining or
//! mutate inventory, spawn drops, grant XP, or execute scheduled blocks.

pub mod loot;
pub mod tool;

use morecore_data::{BlockState, block_has_tag, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::{BlockPos, ProtocolVersion};

const MAX_BREAK_TICKS: u64 = 600;
const FINISH_GRACE_TICKS: u64 = 40;

/// A trusted current sample from the runtime, never an unchecked client packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MiningSample {
    pub target: BlockPos,
    pub state: BlockState,
    pub position: [f64; 3],
    pub hand: Option<ItemStack>,
    pub on_ground: bool,
}

impl MiningSample {
    fn eligible(self) -> bool {
        self.on_ground && self.hand.is_none() && self.position.iter().all(|c| c.is_finite())
    }
}

/// A narrow collision sample for ordinary dry lower stone slabs.
pub(super) fn dry_stone_slab_floor(state: BlockState, height_in_block: f64) -> bool {
    (height_in_block - super::fall::DRY_LOWER_STONE_SLAB_HEIGHT).abs() <= 0.001
        && state.is_valid()
        && state.block().name == "stone_slab"
        && state.get("type") == Some("bottom")
        && state.get("waterlogged") == Some("false")
}

/// Ordinary glass is hand-breakable but yields no loot without Silk Touch.
pub(super) fn plain_glass(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "glass"
}

/// Common blocks with the same hardness in all three supported data tables, needing a pickaxe
/// to harvest and yielding no items or experience when broken by hand. This deliberately does
/// not infer no-drop behavior from the pickaxe tag alone (e.g. amethyst rules differ).
///
/// Mojang's material overview: https://www.minecraft.net/en-us/article/taking-inventory-pickaxe
fn empty_hand_break_ticks(state: BlockState) -> Option<u64> {
    if !state.is_valid() {
        return None;
    }
    let block = state.block();
    if plain_glass(state) && block.diggable() {
        // Grounded dry hand speed 1, hardness 0.3, normal divisor 30.
        // Multiply as float before rounding: 0.3_f32 * 30 is exactly nine.
        return Some((block.hardness * 30.0).ceil() as u64);
    }
    let known = matches!(
        block.name,
        "stone"
            | "cobblestone"
            | "granite"
            | "diorite"
            | "andesite"
            | "coal_ore"
            | "iron_ore"
            | "gold_ore"
            | "diamond_ore"
            | "emerald_ore"
            | "lapis_ore"
    );
    if !known || !block.diggable() || !block_has_tag(state.block_id(), "mineable/pickaxe") {
        return None;
    }
    // Grounded dry hand has base speed 1; without the required tool, one tick's progress
    // is 1/(100 * hardness). Require the complete elapsed budget, never a partial STOP.
    let ticks = (f64::from(block.hardness) * 100.0).ceil();
    (1.0..=MAX_BREAK_TICKS as f64)
        .contains(&ticks)
        .then_some(ticks as u64)
}

/// Ripe full fruit blocks need no correct tool and both have hardness 1.
pub(super) fn ripe_fruit(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "melon" | "pumpkin")
}

/// Unenchanted empty-hand vanilla loot, without explosion decay.
pub(super) fn ripe_fruit_drop(state: BlockState, melon_count: i32) -> Option<ItemStack> {
    if !ripe_fruit(state) {
        return None;
    }
    let (name, count) = if state.block().name == "pumpkin" {
        ("pumpkin", 1)
    } else {
        (
            "melon_slice",
            (3..=7).contains(&melon_count).then_some(melon_count)?,
        )
    };
    Some(ItemStack::new(item_by_name(name)?, count))
}

pub(super) fn sea_lantern(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "sea_lantern"
}

/// Unenchanted vanilla loot without explosion decay. An unsupported count
/// cannot manufacture a different stack or drop the lantern itself.
pub(super) fn sea_lantern_drop(state: BlockState, count: i32) -> Option<ItemStack> {
    if !sea_lantern(state) || !(2..=3).contains(&count) {
        return None;
    }
    Some(ItemStack::new(item_by_name("prismarine_crystals")?, count))
}

pub(super) fn ordinary_clay(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "clay"
}

pub(super) fn clay_drop(state: BlockState) -> Option<ItemStack> {
    if !ordinary_clay(state) {
        return None;
    }
    Some(ItemStack::new(item_by_name("clay_ball")?, 4))
}

pub(super) fn ordinary_shroomlight(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "shroomlight"
}

pub(super) fn shroomlight_drop(state: BlockState) -> Option<ItemStack> {
    if !ordinary_shroomlight(state) {
        return None;
    }
    Some(ItemStack::new(item_by_name("shroomlight")?, 1))
}

pub(super) fn ordinary_sponge(state: BlockState) -> bool {
    state.is_valid() && matches!(state.block().name, "sponge" | "wet_sponge")
}

pub(super) fn sponge_drop(state: BlockState) -> Option<ItemStack> {
    if !ordinary_sponge(state) {
        return None;
    }
    Some(ItemStack::new(item_by_name(state.block().name)?, 1))
}

pub(super) fn ordinary_glowstone(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "glowstone"
}

pub(super) fn glowstone_drop(state: BlockState, count: i32) -> Option<ItemStack> {
    if !ordinary_glowstone(state) || !(2..=4).contains(&count) {
        return None;
    }
    Some(ItemStack::new(item_by_name("glowstone_dust")?, count))
}

pub(super) fn plain_harvest_drops(config: &crate::config::ServerConfig, state: BlockState) -> bool {
    (config.experimental_ripe_fruit_harvest && ripe_fruit(state))
        || (config.experimental_sea_lantern_harvest && sea_lantern(state))
        || (config.experimental_clay_harvest && ordinary_clay(state))
        || (config.experimental_shroomlight_harvest && ordinary_shroomlight(state))
        || (config.experimental_sponge_harvest && ordinary_sponge(state))
        || (config.experimental_glowstone_harvest && ordinary_glowstone(state))
}

#[derive(Clone, Copy, Debug)]
struct Attempt<S> {
    anchor: S,
    started: u64,
    required: u64,
}

impl<S: PartialEq> Attempt<S> {
    fn elapsed(&self, tick: u64, sample: S) -> Option<u64> {
        if self.anchor != sample {
            return None;
        }
        let elapsed = tick.checked_sub(self.started)?;
        (elapsed <= self.required + FINISH_GRACE_TICKS).then_some(elapsed)
    }
}

/// A player owns at most one attempt. Repeated starts replace, rather than accumulate, progress.
#[derive(Default, Debug)]
pub(super) struct MiningState {
    active: Option<Attempt<MiningSample>>,
}

impl MiningState {
    pub fn start(&mut self, tick: u64, sample: MiningSample) -> bool {
        self.start_with_budget(tick, sample, empty_hand_break_ticks(sample.state))
    }

    pub(super) fn start_ripe_fruit(&mut self, tick: u64, sample: MiningSample) -> bool {
        // Dry grounded hand speed = 1; no correct-tool requirement means
        // progress 1/(30 * hardness). Require all 30 authoritatively elapsed ticks.
        self.start_with_budget(tick, sample, ripe_fruit(sample.state).then_some(30))
    }

    pub(super) fn start_sea_lantern(&mut self, tick: u64, sample: MiningSample) -> bool {
        // Java's ordinary 0.3 hardness and no correct-tool requirement give
        // nine dry grounded empty-hand ticks at 1/(30 * hardness).
        self.start_with_budget(tick, sample, sea_lantern(sample.state).then_some(9))
    }

    pub(super) fn start_clay(&mut self, tick: u64, sample: MiningSample) -> bool {
        // Clay hardness is 0.6 with no correct-tool requirement: 18 hand ticks.
        self.start_with_budget(tick, sample, ordinary_clay(sample.state).then_some(18))
    }

    pub(super) fn start_shroomlight(&mut self, tick: u64, sample: MiningSample) -> bool {
        // Hardness 1, no harvest-tool requirement: 30 ticks with a dry grounded empty hand.
        self.start_with_budget(tick, sample, ordinary_shroomlight(sample.state).then_some(30))
    }

    pub(super) fn start_sponge(&mut self, tick: u64, sample: MiningSample) -> bool {
        // Both normal forms have 0.6 hardness and no correct-tool requirement.
        self.start_with_budget(tick, sample, ordinary_sponge(sample.state).then_some(18))
    }

    pub(super) fn start_glowstone(&mut self, tick: u64, sample: MiningSample) -> bool {
        self.start_with_budget(tick, sample, ordinary_glowstone(sample.state).then_some(9))
    }

    fn start_with_budget(&mut self, tick: u64, sample: MiningSample, budget: Option<u64>) -> bool {
        self.active = if sample.eligible() {
            budget.map(|required| Attempt {
                anchor: sample,
                started: tick,
                required,
            })
        } else {
            None
        };
        self.active.is_some()
    }

    pub fn target(&self) -> Option<BlockPos> {
        self.active.map(|attempt| attempt.anchor.target)
    }

    /// Abort a matching target, without treating an unrelated stale abort as progress.
    pub fn abort(&mut self, target: BlockPos) -> bool {
        if self.target() != Some(target) {
            return false;
        }
        self.cancel();
        true
    }

    pub fn cancel(&mut self) {
        self.active = None;
    }

    /// Called while holding the attempt; any changed sample or expired window invalidates it.
    pub fn validate(&mut self, tick: u64, sample: MiningSample) -> bool {
        if self
            .active
            .is_some_and(|attempt| attempt.elapsed(tick, sample).is_some())
        {
            return true;
        }
        self.cancel();
        false
    }

    /// A stop consumes the attempt whether valid or not. A premature STOP can't be replayed later.
    pub fn finish(&mut self, tick: u64, sample: MiningSample) -> bool {
        self.active
            .take()
            .and_then(|attempt| {
                attempt
                    .elapsed(tick, sample)
                    .map(|elapsed| elapsed >= attempt.required)
            })
            .unwrap_or(false)
    }
}

/// Trusted ordinary tool fingerprint. Only construct from a server-owned, unmodified inventory
/// slot: the plain stack does not prove authenticity. Generation must change on replacement,
/// component/provenance invalidation, or switching away and back to the slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickaxeIdentity {
    slot: u8,
    generation: u64,
    stack: ItemStack,
}

impl PickaxeIdentity {
    pub fn from_trusted_slot(slot: u8, generation: u64, stack: ItemStack) -> Option<Self> {
        (slot < 9 && generation != 0 && tool::is_supported_pickaxe(stack)).then_some(Self {
            slot,
            generation,
            stack,
        })
    }

    pub fn slot(self) -> u8 {
        self.slot
    }

    pub fn generation(self) -> u64 {
        self.generation
    }

    pub fn stack(self) -> ItemStack {
        self.stack
    }
}

/// A checked sample supplied by the opt-in runtime. When eligibility or inventory trust is
/// uncertain, the caller passes `None` instead of fabricating a trusted sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickaxeMiningSample {
    pub target: BlockPos,
    pub state: BlockState,
    pub position: [f64; 3],
    pub tool: PickaxeIdentity,
    pub on_ground: bool,
}

/// A successful plan, not a committed break. The caller must revalidate/commit the expected
/// block and tool identity before exposing loot. `tool_after == None` means the tool broke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickaxeMiningOutcome {
    pub target: BlockPos,
    pub state: BlockState,
    pub tool: PickaxeIdentity,
    pub tool_after: Option<ItemStack>,
    pub drop: ItemStack,
}

impl PickaxeMiningOutcome {
    /// Ordinary iron ore stayed a block in 1.16.5. Newer clients share the raw
    /// iron item. A legacy client cannot commit a break of a substituted
    /// deepslate iron or copper ore state.
    pub(super) fn ground_drop_for_version(
        self,
        version: ProtocolVersion,
        bonus: impl FnOnce(i32) -> i32,
    ) -> Option<ItemStack> {
        if version == ProtocolVersion::V1_16_5 {
            match self.state.block().name {
                "iron_ore" => return Some(ItemStack::new(item_by_name("iron_ore")?, 1)),
                "deepslate_iron_ore" | "copper_ore" | "deepslate_copper_ore" => return None,
                _ => {}
            }
        }
        Some(self.ground_drop(bonus))
    }

    /// Sample a bounded uniform bonus only once, on commit. Fixed loot does
    /// not request entropy, and neither authorization nor the base drop uses it.
    pub(super) fn ground_drop(self, bonus: impl FnOnce(i32) -> i32) -> ItemStack {
        let max_bonus = match self.state.block().name {
            "redstone_ore" => 1,
            "lapis_ore" => 5,
            "nether_gold_ore" => 4,
            "copper_ore" | "deepslate_copper_ore" => 3,
            _ => return self.drop,
        };
        ItemStack::new(
            self.drop.item,
            self.drop.count + bonus(max_bonus).clamp(0, max_bonus),
        )
    }
}

/// Separate opt-in state so the existing empty-hand path never harvests tools by accident.
/// As for empty hands, a start replaces any attempt and a stop consumes it even on failure.
#[derive(Default, Debug)]
pub struct PickaxeMiningState {
    active: Option<Attempt<PickaxeMiningSample>>,
}

impl PickaxeMiningState {
    pub fn start(&mut self, tick: u64, sample: Option<PickaxeMiningSample>) -> bool {
        self.active = sample
            .filter(|s| s.on_ground && s.position.iter().all(|coordinate| coordinate.is_finite()))
            .and_then(|anchor| {
                let required = tool::pickaxe_break_ticks(anchor.state, anchor.tool.stack())?;
                Some(Attempt {
                    anchor,
                    started: tick,
                    required,
                })
            });
        self.active.is_some()
    }

    pub fn target(&self) -> Option<BlockPos> {
        self.active.map(|attempt| attempt.anchor.target)
    }

    pub fn abort(&mut self, target: BlockPos) -> bool {
        if self.target() != Some(target) {
            return false;
        }
        self.cancel();
        true
    }

    pub fn cancel(&mut self) {
        self.active = None;
    }

    pub fn validate(&mut self, tick: u64, sample: Option<PickaxeMiningSample>) -> bool {
        if self
            .active
            .zip(sample)
            .is_some_and(|(attempt, sample)| attempt.elapsed(tick, sample).is_some())
        {
            return true;
        }
        self.cancel();
        false
    }

    pub fn finish(&mut self, tick: u64, sample: Option<PickaxeMiningSample>) -> Option<PickaxeMiningOutcome> {
        let attempt = self.active.take()?;
        let sample = sample?;
        if attempt.elapsed(tick, sample)? < attempt.required {
            return None;
        }
        let stack = sample.tool.stack();
        let max_damage = tool::pickaxe_max_damage(stack)?;
        let damage = stack.damage.checked_add(1)?;
        let tool_after = (damage < max_damage).then_some(ItemStack { damage, ..stack });
        let drop = loot::resolve(sample.state, Some(stack), true)?;
        Some(PickaxeMiningOutcome {
            target: sample.target,
            state: sample.state,
            tool: sample.tool,
            tool_after,
            drop,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::item_by_name;

    #[test]
    fn exact_dry_stone_slab_support_checks_shape_water_and_half_height() {
        let slab = |state| BlockState::parse(state).unwrap();
        let lower = slab("stone_slab[type=bottom,waterlogged=false]");
        assert!(dry_stone_slab_floor(lower, 0.5));
        assert!(!dry_stone_slab_floor(lower, 0.499 - 0.001));
        assert!(!dry_stone_slab_floor(lower, 0.51));
        assert!(!dry_stone_slab_floor(lower, f64::NAN));
        for other in [
            "stone_slab[type=top,waterlogged=false]",
            "stone_slab[type=bottom,waterlogged=true]",
            "smooth_stone_slab[type=bottom,waterlogged=false]",
            "stone",
        ] {
            assert!(!dry_stone_slab_floor(slab(other), 0.5), "{other}");
        }
    }

    #[test]
    fn ordinary_glass_uses_nine_dry_hand_ticks_without_enabling_panes_or_stained_glass() {
        let mut sample = sample();
        sample.state = BlockState::parse("glass").unwrap();
        assert_eq!(empty_hand_break_ticks(sample.state), Some(9));
        let mut mining = MiningState::default();
        assert!(mining.start(100, sample));
        assert!(!mining.finish(108, sample));
        assert!(!mining.finish(109, sample));
        assert!(mining.start(200, sample));
        assert!(mining.finish(209, sample));
        assert!(!mining.finish(209, sample));
        for other in ["glass_pane", "white_stained_glass", "white_stained_glass_pane"] {
            assert!(empty_hand_break_ticks(BlockState::parse(other).unwrap()).is_none());
        }
    }

    #[test]
    fn exact_glowstone_needs_nine_ticks_and_pays_only_two_to_four_dust() {
        let block = |name| BlockState::default_of(name).unwrap();
        let glow = MiningSample {
            state: block("glowstone"),
            ..sample()
        };
        let lantern = MiningSample {
            state: block("sea_lantern"),
            ..glow
        };
        let mut mining = MiningState::default();
        assert!(mining.start_glowstone(10, glow));
        assert!(!mining.finish(18, glow));
        assert!(mining.start_glowstone(20, glow));
        assert!(!mining.finish(29, lantern));
        assert!(mining.start_glowstone(30, glow));
        assert!(mining.finish(39, glow));
        assert!(!mining.finish(39, glow));
        for count in 2..=4 {
            assert_eq!(
                glowstone_drop(glow.state, count),
                Some(ItemStack::new(item_by_name("glowstone_dust").unwrap(), count))
            );
        }
        assert_eq!(glowstone_drop(glow.state, 1), None);
        assert_eq!(glowstone_drop(glow.state, 5), None);
        assert_eq!(glowstone_drop(lantern.state, 2), None);
    }

    #[test]
    fn exact_dry_or_wet_sponge_preserves_its_item_and_needs_the_entire_hand_budget() {
        let block = |name| BlockState::default_of(name).unwrap();
        assert_eq!(sponge_drop(block("clay")), None);
        for (name, other) in [("sponge", "wet_sponge"), ("wet_sponge", "sponge")] {
            let this = MiningSample {
                state: block(name),
                ..sample()
            };
            let replaced = MiningSample {
                state: block(other),
                ..this
            };
            assert_eq!(
                sponge_drop(this.state),
                Some(ItemStack::new(item_by_name(name).unwrap(), 1))
            );
            let mut mining = MiningState::default();
            assert!(mining.start_sponge(10, this));
            assert!(!mining.finish(27, this));
            assert!(mining.start_sponge(30, this));
            assert!(!mining.finish(48, replaced));
            assert!(mining.start_sponge(50, this));
            assert!(mining.finish(68, this));
            assert!(!mining.finish(69, this));
        }
    }

    #[test]
    fn exact_shroomlight_requires_thirty_hand_ticks_and_drops_one_block() {
        let light = BlockState::default_of("shroomlight").unwrap();
        let other = BlockState::default_of("sea_lantern").unwrap();
        assert_eq!(shroomlight_drop(other), None);
        assert_eq!(
            shroomlight_drop(light),
            Some(ItemStack::new(item_by_name("shroomlight").unwrap(), 1))
        );
        let sample = MiningSample {
            state: light,
            ..sample()
        };
        let wrong = MiningSample {
            state: other,
            ..sample
        };
        let mut mining = MiningState::default();
        assert!(!mining.start_shroomlight(0, wrong));
        assert!(mining.start_shroomlight(10, sample));
        assert!(!mining.finish(39, sample));
        assert!(mining.start_shroomlight(50, sample));
        assert!(mining.finish(80, sample));
        mining.cancel();
        assert!(!mining.finish(81, sample));
    }

    #[test]
    fn exact_clay_hand_harvest_waits_eighteen_ticks_and_drops_four_balls() {
        let clay = BlockState::default_of("clay").unwrap();
        let other = BlockState::default_of("terracotta").unwrap();
        assert_eq!(
            clay_drop(clay),
            Some(ItemStack::new(item_by_name("clay_ball").unwrap(), 4))
        );
        assert_eq!(clay_drop(other), None);
        let sample = MiningSample {
            target: BlockPos::new(1, 4, 1),
            state: clay,
            position: [1.5, 4.0, 0.5],
            hand: None,
            on_ground: true,
        };
        let mut mining = MiningState::default();
        assert!(mining.start_clay(10, sample));
        assert!(!mining.finish(27, sample));
        assert!(!mining.finish(28, sample));
        assert!(mining.start_clay(30, sample));
        assert!(mining.finish(48, sample));
        assert!(!mining.finish(49, sample));
        assert!(!mining.start_clay(
            50,
            MiningSample {
                state: other,
                ..sample
            }
        ));
    }

    #[test]
    fn timed_sea_lantern_uses_only_two_or_three_prismarine_crystals() {
        let lamp = BlockState::default_of("sea_lantern").unwrap();
        let crystal = item_by_name("prismarine_crystals").unwrap();
        for count in [2, 3] {
            assert_eq!(
                sea_lantern_drop(lamp, count),
                Some(ItemStack::new(crystal, count))
            );
        }
        assert_eq!(sea_lantern_drop(lamp, 1), None);
        assert_eq!(sea_lantern_drop(lamp, 4), None);
        assert_eq!(sea_lantern_drop(BlockState::AIR, 2), None);
        let sample = MiningSample {
            state: lamp,
            ..sample()
        };
        let mut mining = MiningState::default();
        assert!(!mining.start(100, sample));
        assert!(mining.start_sea_lantern(100, sample));
        assert!(!mining.finish(108, sample));
        assert!(mining.start_sea_lantern(200, sample));
        assert!(mining.finish(209, sample));
        assert!(!mining.finish(210, sample));
    }

    #[test]
    fn timed_ripe_fruit_uses_exact_loot_without_a_tool() {
        let melon = BlockState::default_of("melon").unwrap();
        let pumpkin = BlockState::default_of("pumpkin").unwrap();
        for count in 3..=7 {
            assert_eq!(
                ripe_fruit_drop(melon, count),
                Some(ItemStack::new(item_by_name("melon_slice").unwrap(), count))
            );
            assert_eq!(
                ripe_fruit_drop(pumpkin, count),
                Some(ItemStack::new(item_by_name("pumpkin").unwrap(), 1))
            );
        }
        assert_eq!(ripe_fruit_drop(melon, 2), None);
        assert_eq!(ripe_fruit_drop(melon, 8), None);
        assert_eq!(ripe_fruit_drop(BlockState::AIR, 3), None);
        let fruit = MiningSample {
            state: melon,
            ..sample()
        };
        let mut mining = MiningState::default();
        assert!(!mining.start(100, fruit));
        assert!(mining.start_ripe_fruit(100, fruit));
        assert!(!mining.finish(129, fruit));
        assert!(!mining.finish(130, fruit));
        assert!(mining.start_ripe_fruit(150, fruit));
        assert!(mining.finish(180, fruit));
        assert!(!mining.finish(181, fruit));
    }

    fn sample() -> MiningSample {
        MiningSample {
            target: BlockPos::new(-1, 64, 2),
            state: BlockState::default_of("stone").unwrap(),
            position: [-0.5, 65.0, -0.5],
            hand: None,
            on_ground: true,
        }
    }

    fn pickaxe(name: &str, damage: u16) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), 1).with_damage(damage)
    }

    fn pickaxe_sample(tool: PickaxeIdentity) -> PickaxeMiningSample {
        let s = sample();
        PickaxeMiningSample {
            target: s.target,
            state: s.state,
            position: s.position,
            tool,
            on_ground: s.on_ground,
        }
    }

    #[test]
    fn exact_copper_mining_samples_one_bounded_drop_on_modern_clients_only() {
        let copper = item_by_name("raw_copper").unwrap();
        for (ore, budget) in [("copper_ore", 23), ("deepslate_copper_ore", 34)] {
            let state = BlockState::default_of(ore).unwrap();
            let stone = PickaxeIdentity::from_trusted_slot(8, 41, pickaxe("stone_pickaxe", 0)).unwrap();
            let gold = PickaxeIdentity::from_trusted_slot(8, 42, pickaxe("golden_pickaxe", 0)).unwrap();
            let sample = PickaxeMiningSample {
                state,
                ..pickaxe_sample(stone)
            };
            let mut mining = PickaxeMiningState::default();
            assert!(!mining.start(10, Some(PickaxeMiningSample { tool: gold, ..sample })));
            assert!(mining.start(20, Some(sample)));
            assert_eq!(mining.finish(20 + budget - 1, Some(sample)), None);
            assert!(mining.start(100, Some(sample)));
            let plan = mining.finish(100 + budget, Some(sample)).unwrap();
            assert_eq!(plan.tool_after, Some(stone.stack().with_damage(1)));
            assert_eq!(plan.drop, ItemStack::new(copper, 2));
            assert_eq!(
                plan.ground_drop_for_version(ProtocolVersion::V1_16_5, |_| unreachable!()),
                None
            );
            for version in [ProtocolVersion::V1_21_4, ProtocolVersion::V1_21_11] {
                for (value, count) in [(-1, 2), (0, 2), (1, 3), (2, 4), (3, 5), (9, 5)] {
                    let called = std::cell::Cell::new(0);
                    assert_eq!(
                        plan.ground_drop_for_version(version, |max| {
                            assert_eq!(max, 3);
                            called.set(called.get() + 1);
                            value
                        }),
                        Some(ItemStack::new(copper, count))
                    );
                    assert_eq!(called.get(), 1);
                }
            }
            assert_eq!(mining.finish(100 + budget + 1, Some(sample)), None);
        }
    }

    #[test]
    fn iron_ore_uses_legacy_block_or_modern_raw_drop_after_exact_stone_tier_timing() {
        for (ore, budget, legacy_drop) in [
            ("iron_ore", 23, Some("iron_ore")),
            ("deepslate_iron_ore", 34, None),
        ] {
            let state = BlockState::default_of(ore).unwrap();
            let stone = PickaxeIdentity::from_trusted_slot(8, 41, pickaxe("stone_pickaxe", 0)).unwrap();
            let gold = PickaxeIdentity::from_trusted_slot(8, 42, pickaxe("golden_pickaxe", 0)).unwrap();
            let mut mining = PickaxeMiningState::default();
            let sample = PickaxeMiningSample {
                state,
                ..pickaxe_sample(stone)
            };
            assert!(!mining.start(10, Some(PickaxeMiningSample { tool: gold, ..sample })));
            assert!(mining.start(20, Some(sample)));
            assert_eq!(mining.finish(20 + budget - 1, Some(sample)), None);
            assert!(mining.start(100, Some(sample)));
            let plan = mining.finish(100 + budget, Some(sample)).unwrap();
            assert_eq!(plan.tool_after, Some(stone.stack().with_damage(1)));
            let expect = legacy_drop.map(|name| ItemStack::new(item_by_name(name).unwrap(), 1));
            assert_eq!(
                plan.ground_drop_for_version(ProtocolVersion::V1_16_5, |_| unreachable!()),
                expect
            );
            for version in [ProtocolVersion::V1_21_4, ProtocolVersion::V1_21_11] {
                assert_eq!(
                    plan.ground_drop_for_version(version, |_| unreachable!()),
                    Some(ItemStack::new(item_by_name("raw_iron").unwrap(), 1))
                );
            }
            assert_eq!(mining.finish(100 + budget + 1, Some(sample)), None);
        }
    }

    #[test]
    fn pickaxe_completion_plans_only_one_drop_and_one_step_of_wear() {
        let stack = pickaxe("wooden_pickaxe", 12);
        let id = PickaxeIdentity::from_trusted_slot(8, 41, stack).unwrap();
        assert_eq!((id.slot(), id.generation(), id.stack()), (8, 41, stack));
        let s = pickaxe_sample(id);
        let mut mining = PickaxeMiningState::default();
        assert!(!mining.start(0, None));
        assert!(mining.start(10, Some(s)));
        assert_eq!(mining.target(), Some(s.target));
        assert!(mining.validate(32, Some(s)));
        assert_eq!(mining.finish(32, Some(s)), None);
        assert_eq!(mining.finish(33, Some(s)), None); // Early STOP consumed the attempt.
        assert!(mining.start(100, Some(s)));
        let plan = mining.finish(123, Some(s)).unwrap();
        assert_eq!((plan.target, plan.state, plan.tool), (s.target, s.state, id));
        assert_eq!(plan.tool_after, Some(stack.with_damage(13)));
        assert_eq!(plan.drop, ItemStack::new(item_by_name("cobblestone").unwrap(), 1));
        assert_eq!(id.stack().damage, 12); // Plan only, no mutation.
        assert_eq!(mining.finish(124, Some(s)), None);
    }

    #[test]
    fn changed_pickaxe_identity_and_untrusted_state_cancel_without_an_outcome() {
        let stock = pickaxe("stone_pickaxe", 5);
        let id = PickaxeIdentity::from_trusted_slot(1, 42, stock).unwrap();
        let s = pickaxe_sample(id);
        let mut mining = PickaxeMiningState::default();
        for changed in [
            PickaxeIdentity::from_trusted_slot(2, 42, stock).unwrap(),
            PickaxeIdentity::from_trusted_slot(1, 43, stock).unwrap(),
            PickaxeIdentity::from_trusted_slot(1, 42, stock.with_damage(6)).unwrap(),
            PickaxeIdentity::from_trusted_slot(1, 42, pickaxe("iron_pickaxe", 5)).unwrap(),
        ] {
            let other = PickaxeMiningSample { tool: changed, ..s };
            assert!(mining.start(0, Some(s)));
            assert!(!mining.validate(12, Some(other)));
            assert_eq!(mining.finish(12, Some(s)), None);
            assert!(mining.start(0, Some(s)));
            assert_eq!(mining.finish(12, Some(other)), None);
        }
        for other in [
            None,
            Some(PickaxeMiningSample {
                state: BlockState::default_of("diorite").unwrap(),
                ..s
            }),
            Some(PickaxeMiningSample {
                target: s.target.offset(0, 0, 1),
                ..s
            }),
            Some(PickaxeMiningSample {
                position: [1.0, s.position[1], s.position[2]],
                ..s
            }),
            Some(PickaxeMiningSample {
                on_ground: false,
                ..s
            }),
        ] {
            assert!(mining.start(0, Some(s)));
            assert_eq!(mining.finish(12, other), None);
        }

        assert!(mining.start(0, Some(s)));
        assert!(!mining.abort(s.target.offset(0, 0, 1)));
        assert!(mining.abort(s.target));
        assert_eq!(mining.finish(12, Some(s)), None);
        assert!(mining.start(0, Some(s)));
        assert!(!mining.validate(53, Some(s))); // 12 + 40 grace, then expired.
    }

    #[test]
    fn final_wear_breaks_tool_but_never_enables_unsupported_blocks_or_empty_hand_loot() {
        let near_broken = pickaxe("golden_pickaxe", 31);
        let id = PickaxeIdentity::from_trusted_slot(0, 1, near_broken).unwrap();
        assert!(PickaxeIdentity::from_trusted_slot(0, 1, near_broken.with_damage(32)).is_none());
        assert!(PickaxeIdentity::from_trusted_slot(0, 0, near_broken).is_none());
        assert!(PickaxeIdentity::from_trusted_slot(9, 1, near_broken).is_none());
        let s = pickaxe_sample(id);
        let mut mining = PickaxeMiningState::default();
        assert!(mining.start(0, Some(s)));
        let plan = mining.finish(4, Some(s)).unwrap();
        assert_eq!(plan.tool_after, None);
        assert_eq!(plan.drop, ItemStack::new(item_by_name("cobblestone").unwrap(), 1));
        let ore = BlockState::default_of("diamond_ore").unwrap();
        assert!(!mining.start(0, Some(PickaxeMiningSample { state: ore, ..s })));
        assert_eq!(mining.finish(300, None), None);
        assert_eq!(loot::resolve(s.state, None, true), None);
        assert_eq!(loot::resolve(ore, None, true), None);
        let mut hand = MiningState::default();
        let by_hand = MiningSample {
            state: ore,
            ..sample()
        };
        assert!(hand.start(0, by_hand));
        assert!(hand.finish(300, by_hand)); // Existing no-drop path remains available.
    }

    #[test]
    fn exact_nether_gold_mines_once_with_wood_and_pays_two_to_six_nuggets() {
        let ore = BlockState::default_of("nether_gold_ore").unwrap();
        let item = |name| ItemStack::new(item_by_name(name).unwrap(), 1);
        let worn = item("wooden_pickaxe");
        assert_eq!(tool::pickaxe_break_ticks(ore, worn), Some(45));
        assert_eq!(loot::resolve(ore, Some(worn), false), None);
        let sample = PickaxeMiningSample {
            state: ore,
            ..pickaxe_sample(PickaxeIdentity::from_trusted_slot(0, 1, worn).unwrap())
        };
        let mut mining = PickaxeMiningState::default();
        assert!(mining.start(10, Some(sample)));
        assert_eq!(mining.finish(54, Some(sample)), None);
        assert!(mining.start(60, Some(sample)));
        let plan = mining.finish(105, Some(sample)).unwrap();
        assert_eq!(plan.tool_after, Some(worn.with_damage(1)));
        for amount in 0..=4 {
            assert_eq!(
                plan.ground_drop(|max| {
                    assert_eq!(max, 4);
                    amount
                }),
                ItemStack::new(item_by_name("gold_nugget").unwrap(), 2 + amount)
            );
        }
        assert_eq!(mining.finish(106, Some(sample)), None);
    }

    #[test]
    fn exact_lapis_ore_requires_stone_tier_and_materializes_four_to_nine_once() {
        let ore = BlockState::default_of("lapis_ore").unwrap();
        let item = |name| ItemStack::new(item_by_name(name).unwrap(), 1);
        assert_eq!(tool::pickaxe_break_ticks(ore, item("wooden_pickaxe")), None);
        let worn = item("stone_pickaxe");
        assert_eq!(tool::pickaxe_break_ticks(ore, worn), Some(23));
        assert_eq!(loot::resolve(ore, Some(worn), false), None);
        let sample = PickaxeMiningSample {
            state: ore,
            ..pickaxe_sample(PickaxeIdentity::from_trusted_slot(0, 1, worn).unwrap())
        };
        let mut mining = PickaxeMiningState::default();
        assert!(mining.start(10, Some(sample)));
        assert_eq!(mining.finish(32, Some(sample)), None);
        assert!(mining.start(40, Some(sample)));
        let plan = mining.finish(63, Some(sample)).unwrap();
        assert_eq!(plan.tool_after, Some(worn.with_damage(1)));
        for amount in 0..=5 {
            assert_eq!(
                plan.ground_drop(|max| {
                    assert_eq!(max, 5);
                    amount
                }),
                ItemStack::new(item_by_name("lapis_lazuli").unwrap(), 4 + amount)
            );
        }
        assert_eq!(mining.finish(64, Some(sample)), None);
    }

    #[test]
    fn exact_redstone_ore_requires_iron_tier_and_materializes_four_or_five_dust_once() {
        let ore = BlockState::parse("redstone_ore[lit=true]").unwrap();
        let item = |name| ItemStack::new(item_by_name(name).unwrap(), 1);
        let dust = item_by_name("redstone").unwrap();
        assert_eq!(tool::pickaxe_break_ticks(ore, item("stone_pickaxe")), None);
        assert_eq!(tool::pickaxe_break_ticks(ore, item("iron_pickaxe")), Some(15));
        assert_eq!(loot::resolve(ore, Some(item("iron_pickaxe")), false), None);
        let worn = item("iron_pickaxe");
        let sample = PickaxeMiningSample {
            state: ore,
            ..pickaxe_sample(PickaxeIdentity::from_trusted_slot(0, 1, worn).unwrap())
        };
        let mut mining = PickaxeMiningState::default();
        assert!(mining.start(10, Some(sample)));
        assert_eq!(mining.finish(24, Some(sample)), None);
        assert!(mining.start(30, Some(sample)));
        let plan = mining.finish(45, Some(sample)).unwrap();
        assert_eq!(plan.tool_after, Some(worn.with_damage(1)));
        assert_eq!(plan.ground_drop(|_| 0), ItemStack::new(dust, 4));
        assert_eq!(plan.ground_drop(|max| max), ItemStack::new(dust, 5));
        assert_eq!(mining.finish(46, Some(sample)), None);
        let stone = PickaxeMiningOutcome {
            state: BlockState::default_of("stone").unwrap(),
            ..plan
        };
        assert_eq!(
            stone.ground_drop(|_| panic!("fixed loot has no entropy")),
            plan.drop
        );
    }

    #[test]
    fn exact_base_tick_costs_and_unknown_blocks() {
        for (name, ticks) in [
            ("stone", Some(150)),
            ("granite", Some(150)),
            ("cobblestone", Some(200)),
            ("coal_ore", Some(300)),
            ("diamond_ore", Some(300)),
            ("bedrock", None),
            ("air", None),
            ("dirt", None),
            ("ancient_debris", None),
            ("redstone_ore", None),
            ("amethyst_cluster", None),
        ] {
            assert_eq!(
                empty_hand_break_ticks(BlockState::default_of(name).unwrap()),
                ticks,
                "{name}"
            );
        }
        assert_eq!(empty_hand_break_ticks(BlockState(u16::MAX)), None);
    }

    #[test]
    fn early_stop_consumes_attempt_and_matching_abort_has_no_carry_over() {
        let s = sample();
        let mut mining = MiningState::default();
        assert!(!mining.finish(150, s));
        assert!(mining.start(0, s));
        assert!(!mining.abort(s.target.offset(1, 0, 0)));
        assert_eq!(mining.target(), Some(s.target));
        assert!(mining.validate(149, s));
        assert!(!mining.finish(149, s));
        assert!(!mining.finish(150, s));
        assert!(mining.start(150, s));
        assert!(mining.abort(s.target));
        assert!(!mining.finish(300, s));
        assert!(mining.start(310, s));
        assert!(mining.finish(460, s));
        assert!(!mining.finish(461, s));
    }

    #[test]
    fn state_anchor_target_ground_and_hand_changes_restart_the_budget() {
        let s = sample();
        let mut mining = MiningState::default();
        for other in [
            MiningSample {
                target: s.target.offset(1, 0, 0),
                ..s
            },
            MiningSample {
                state: BlockState::default_of("cobblestone").unwrap(),
                ..s
            },
            MiningSample {
                position: [-0.49, 65.0, -0.5],
                ..s
            },
            MiningSample {
                on_ground: false,
                ..s
            },
            MiningSample {
                hand: Some(ItemStack::new(item_by_name("stone_pickaxe").unwrap(), 1)),
                ..s
            },
        ] {
            assert!(mining.start(10, s));
            assert!(!mining.validate(40, other));
            assert!(!mining.finish(160, s));
            assert!(mining.start(10, s));
            assert!(!mining.finish(160, other));
        }
        assert!(!mining.start(
            0,
            MiningSample {
                position: [f64::NAN, 1.0, 1.0],
                ..s
            }
        ));
        assert!(!mining.start(
            0,
            MiningSample {
                on_ground: false,
                ..s
            }
        ));
        assert!(!mining.start(
            0,
            MiningSample {
                hand: Some(ItemStack::new(1, 1)),
                ..s
            }
        ));
    }

    #[test]
    fn elapsed_quota_rejects_rewinds_expires_and_cannot_overflow() {
        let s = sample();
        let mut mining = MiningState::default();
        assert!(mining.start(20, s));
        assert!(!mining.finish(19, s));
        assert!(mining.start(0, s));
        assert!(mining.finish(190, s));
        assert!(mining.start(0, s));
        assert!(!mining.validate(191, s));
        assert!(!mining.finish(191, s));
        assert!(mining.start(u64::MAX - 150, s));
        assert!(mining.finish(u64::MAX, s));
        assert!(mining.start(u64::MAX, s));
        assert!(!mining.finish(149, s));
        assert!(mining.start(0, s));
        assert!(mining.start(140, s)); // repeats reset progress rather than accruing it
        assert!(!mining.finish(150, s));
    }
}
