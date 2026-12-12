//! The authoritative lit state for an empty-hand touch on ordinary redstone ore.

use morecore_data::BlockState;
use morecore_types::{BlockPos, GameMode};

pub fn can_touch(mode: GameMode, alive: bool, hands_empty: bool) -> bool {
    matches!(mode, GameMode::Creative | GameMode::Survival) && alive && hands_empty
}

pub fn lit(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || !matches!(state.block().name, "redstone_ore" | "deepslate_redstone_ore") {
        return None;
    }
    state.with("lit", "true")
}

/// Only direct centre contact at a full block surface. The two cells
/// above that surface must additionally be checked in known terrain.
pub fn standing_cell(at: [f64; 3]) -> Option<BlockPos> {
    let [x, y, z] = at;
    if !at.into_iter().all(f64::is_finite)
        || (y - y.round()).abs() >= 0.001
        || !(0.3..=0.7).contains(&(x - x.floor()))
        || !(0.3..=0.7).contains(&(z - z.floor()))
    {
        return None;
    }
    Some(BlockPos::new(
        x.floor() as i32,
        y.round() as i32,
        z.floor() as i32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_living_empty_handed_creative_or_survival_players_can_touch_ore() {
        for mode in [
            GameMode::Creative,
            GameMode::Survival,
            GameMode::Adventure,
            GameMode::Spectator,
        ] {
            for alive in [false, true] {
                for empty in [false, true] {
                    assert_eq!(
                        can_touch(mode, alive, empty),
                        (mode == GameMode::Creative || mode == GameMode::Survival) && alive && empty
                    );
                }
            }
        }
    }

    #[test]
    fn step_selects_only_full_height_centred_footprint() {
        assert_eq!(standing_cell([-1.5, 65.0, 0.5]), Some(BlockPos::new(-2, 65, 0)));
        assert_eq!(standing_cell([0.1, 65.0, 0.5]), None);
        assert_eq!(standing_cell([0.5, 64.5, 0.5]), None);
        assert_eq!(standing_cell([0.5, f64::NAN, 0.5]), None);
    }

    #[test]
    fn touch_preserves_ore_family_and_returns_exact_lit_state() {
        for ore in ["redstone_ore", "deepslate_redstone_ore"] {
            let dark = BlockState::parse(&format!("{ore}[lit=false]")).unwrap();
            let bright = BlockState::parse(&format!("{ore}[lit=true]")).unwrap();
            assert_eq!(lit(dark), Some(bright));
            assert_eq!(lit(bright), Some(bright));
        }
        assert_eq!(lit(BlockState::default_of("redstone_block").unwrap()), None);
        assert_eq!(lit(BlockState::AIR), None);
        assert_eq!(lit(BlockState(u16::MAX)), None);
    }
}
