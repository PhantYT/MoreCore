//! A narrow identifier map for vanilla placement audio. Do not infer sounds from
//! collision shape, transparency or a catch-all material classification.

use morecore_data::BlockState;

/// Returns a known sound event only for explicit ordinary families supported
/// on all three protocols. The caller owns playback parameters and recipient
/// selection, and must call only after a successful authoritative placement.
#[allow(dead_code, reason = "placement audio not yet wired to live gameplay")]
pub(in crate::game) fn place_sound(state: BlockState) -> Option<&'static str> {
    if !state.is_valid() {
        return None;
    }
    Some(match state.block().name {
        "oak_planks" | "spruce_planks" | "birch_planks" | "jungle_planks" | "acacia_planks"
        | "dark_oak_planks" | "oak_log" | "spruce_log" | "birch_log" | "jungle_log" | "acacia_log"
        | "dark_oak_log" => "minecraft:block.wood.place",
        "stone" | "cobblestone" | "granite" | "diorite" | "andesite" | "polished_granite"
        | "polished_diorite" | "polished_andesite" => "minecraft:block.stone.place",
        "glass" | "glass_pane" => "minecraft:block.glass.place",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_basic_materials_and_unsupported_or_invalid_states() {
        for (block, sound) in [
            ("oak_log[axis=z]", "wood"),
            ("jungle_planks", "wood"),
            ("dark_oak_planks", "wood"),
            ("stone", "stone"),
            ("polished_andesite", "stone"),
            ("glass", "glass"),
            ("glass_pane[west=true,waterlogged=true]", "glass"),
        ] {
            assert_eq!(
                place_sound(BlockState::parse(block).unwrap()),
                Some(format!("minecraft:block.{sound}.place").as_str())
            );
        }
        for block in [
            "dirt",
            "oak_button",
            "cherry_log",
            "deepslate",
            "tinted_glass",
            "iron_bars",
        ] {
            assert_eq!(place_sound(BlockState::default_of(block).unwrap()), None);
        }
        assert_eq!(place_sound(BlockState(u16::MAX)), None);
    }
}
