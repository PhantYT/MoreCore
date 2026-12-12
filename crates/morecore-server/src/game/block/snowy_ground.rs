//! The ordinary snow layer/full snow state on grass-like soil.

use morecore_data::BlockState;

pub fn updated(floor: BlockState, cover: Option<BlockState>) -> Option<BlockState> {
    if !floor.is_valid() || !matches!(floor.block().name, "grass_block" | "mycelium" | "podzol") {
        return None;
    }
    let cover = cover.filter(|cover| cover.is_valid())?;
    let value = match cover.block().name {
        "snow" | "snow_block" => "true",
        // Not a cross-version claim for post-1.16 powder-snow behavior.
        "powder_snow" => return None,
        _ => "false",
    };
    (floor.get("snowy") != Some(value))
        .then(|| floor.with("snowy", value))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognized_snow_toggles_exact_ground_property_and_unknown_is_preserved() {
        let block = |name| BlockState::parse(name).unwrap();
        for name in ["grass_block", "podzol", "mycelium"] {
            let dry = block(name).with("snowy", "false").unwrap();
            let snowy = dry.with("snowy", "true").unwrap();
            for cover in [
                block("snow[layers=1]"),
                block("snow[layers=8]"),
                block("snow_block"),
            ] {
                assert_eq!(updated(dry, Some(cover)), Some(snowy));
                assert_eq!(updated(snowy, Some(cover)), None);
            }
            assert_eq!(updated(snowy, Some(BlockState::AIR)), Some(dry));
            assert_eq!(updated(snowy, Some(block("stone"))), Some(dry));
            for cover in [None, Some(BlockState(u16::MAX)), Some(block("powder_snow"))] {
                assert_eq!(updated(snowy, cover), None);
            }
            assert_eq!(updated(block("dirt"), Some(block("snow_block"))), None);
        }
    }
}
