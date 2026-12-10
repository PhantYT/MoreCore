//! Authoritative timing for the narrow dry, grounded, stationary empty-hand mining subset.
//!
//! Only the per-player attempt lives here. The runtime validates game mode, standing support,
//! any fluid or unsupported modifiers, reach, visible face, world ownership, and terrain
//! protection before calling these methods (and cancels on intervening invalid changes).
//! There is no tool damage, item drop, XP, animation, or scheduled-block execution here.

pub mod loot;
pub mod tool;

use morecore_data::{BlockState, block_has_tag};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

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

#[derive(Clone, Copy, Debug)]
struct Attempt {
    anchor: MiningSample,
    started: u64,
    required: u64,
}

impl Attempt {
    fn elapsed(self, tick: u64, sample: MiningSample) -> Option<u64> {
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
    active: Option<Attempt>,
}

impl MiningState {
    pub fn start(&mut self, tick: u64, sample: MiningSample) -> bool {
        self.active = if sample.eligible() {
            empty_hand_break_ticks(sample.state).map(|required| Attempt {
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

#[cfg(test)]
mod tests {
    use super::*;
    use morecore_data::item_by_name;

    fn sample() -> MiningSample {
        MiningSample {
            target: BlockPos::new(-1, 64, 2),
            state: BlockState::default_of("stone").unwrap(),
            position: [-0.5, 65.0, -0.5],
            hand: None,
            on_ground: true,
        }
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
