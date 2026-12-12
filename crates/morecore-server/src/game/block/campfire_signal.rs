//! A dry campfire signals only over a known direct hay bale.

use morecore_data::BlockState;

pub fn is_dry_campfire(state: BlockState) -> bool {
    state.is_valid()
        && matches!(state.block().name, "campfire" | "soul_campfire")
        && state.get("waterlogged") == Some("false")
}

pub fn update(state: BlockState, floor: Option<BlockState>) -> Option<BlockState> {
    if !is_dry_campfire(state) {
        return None;
    }
    let floor = floor.filter(|s| s.is_valid())?;
    let signal = if floor.block().name == "hay_block" {
        "true"
    } else {
        "false"
    };
    (state.get("signal_fire") != Some(signal))
        .then(|| state.with("signal_fire", signal))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_hay_sets_only_signal_and_unknown_or_wet_keeps_original_state() {
        let hay = BlockState::parse("hay_block[axis=x]");
        let vertical_hay = BlockState::parse("hay_block[axis=y]");
        for name in ["campfire", "soul_campfire"] {
            let base = BlockState::parse(&format!(
                "{name}[facing=west,lit=false,signal_fire=false,waterlogged=false]"
            ))
            .unwrap();
            let signaled = base.with("signal_fire", "true");
            assert_eq!(update(base, hay), signaled);
            assert_eq!(update(base, vertical_hay), signaled);
            assert_eq!(update(signaled.unwrap(), Some(BlockState::AIR)), Some(base));
            assert_eq!(update(signaled.unwrap(), None), None);
            assert_eq!(update(base.with("waterlogged", "true").unwrap(), hay), None);
            assert_eq!(update(signaled.unwrap(), Some(BlockState(u16::MAX))), None);
        }
        assert_eq!(update(BlockState::AIR, hay), None);
    }
}
