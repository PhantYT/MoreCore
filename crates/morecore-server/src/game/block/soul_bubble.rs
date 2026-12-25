//! One known bubble cell, without a column propagator or player force.

use morecore_data::BlockState;

use super::concrete_contact::free_source;

pub const BUBBLE_DELAY_TICKS: u64 = 20;

#[derive(Clone, Copy)]
pub struct Enabled {
    pub soul: bool,
    pub magma: bool,
}

impl Enabled {
    fn drag(self, support: Option<BlockState>) -> Option<&'static str> {
        let support = support.filter(|s| s.is_valid())?;
        match support.block().name {
            "soul_sand" if self.soul => Some("false"),
            "magma_block" if self.magma => Some("true"),
            _ => None,
        }
    }
}

fn open(top: Option<BlockState>) -> bool {
    top.is_some_and(|s| s.is_valid() && s.is_air())
}

pub fn create(
    enabled: Enabled,
    support: Option<BlockState>,
    source: Option<BlockState>,
    top: Option<BlockState>,
) -> Option<BlockState> {
    let drag = enabled.drag(support)?;
    if !source.is_some_and(|s| s.is_valid() && free_source(s)) || !open(top) {
        return None;
    }
    BlockState::default_of("bubble_column")?.with("drag", drag)
}

pub fn restore_source(
    enabled: Enabled,
    old_support: Option<BlockState>,
    bubble: Option<BlockState>,
    top: Option<BlockState>,
) -> Option<BlockState> {
    let drag = enabled.drag(old_support)?;
    if !bubble
        .is_some_and(|s| s.is_valid() && s.block().name == "bubble_column" && s.get("drag") == Some(drag))
        // A stone cap placed after creation cannot contain another
        // source or bubble cell. It must not strand the existing column.
        || !(open(top) || top.is_some_and(|s| s.is_valid() && s.block().name == "stone"))
    {
        return None;
    }
    BlockState::default_of("water").filter(|&s| free_source(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn breaking_support_retires_existing_bubble_under_a_late_stone_cap() {
        let water = BlockState::parse("water[level=0]");
        let cap = BlockState::default_of("stone");
        for (root, drag, enabled) in [
            (
                "soul_sand",
                "false",
                Enabled {
                    soul: true,
                    magma: false,
                },
            ),
            (
                "magma_block",
                "true",
                Enabled {
                    soul: false,
                    magma: true,
                },
            ),
        ] {
            let root = BlockState::default_of(root);
            let bubble = BlockState::parse(&format!("bubble_column[drag={drag}]"));
            assert_eq!(create(enabled, root, water, cap), None);
            assert_eq!(restore_source(enabled, root, bubble, cap), water);
            for above in [None, Some(BlockState(u16::MAX)), water, bubble] {
                assert_eq!(restore_source(enabled, root, bubble, above), None);
            }
        }
    }

    #[test]
    fn one_free_source_uses_the_enabled_support_and_exact_drag_state() {
        let water = BlockState::parse("water[level=0]");
        let flowing = BlockState::parse("water[level=3]");
        let soul = BlockState::default_of("soul_sand");
        let magma = BlockState::default_of("magma_block");
        let bubble = BlockState::parse("bubble_column[drag=false]");
        let descending = BlockState::parse("bubble_column[drag=true]");
        let air = Some(BlockState::AIR);
        let up = Enabled {
            soul: true,
            magma: false,
        };
        let down = Enabled {
            soul: false,
            magma: true,
        };
        let off = Enabled {
            soul: false,
            magma: false,
        };
        assert_eq!(create(up, soul, water, air), bubble);
        assert_eq!(create(down, magma, water, air), descending);
        assert_eq!(create(down, soul, water, air), None);
        assert_eq!(create(down, magma, flowing, air), None);
        assert_eq!(create(down, magma, water, None), None);
        assert_eq!(create(off, magma, water, air), None);
        assert_eq!(restore_source(down, magma, descending, air), water);
        assert_eq!(restore_source(down, magma, bubble, air), None);
        assert_eq!(restore_source(up, magma, descending, air), None);
        assert_eq!(restore_source(up, soul, bubble, air), water);
        for triple in [
            (magma, water, air),
            (soul, flowing, air),
            (soul, water, water),
            (soul, water, None),
            (None, water, air),
        ] {
            assert_eq!(create(up, triple.0, triple.1, triple.2), None);
        }
        assert_eq!(restore_source(up, soul, descending, air), None);
        assert_eq!(restore_source(up, soul, bubble, bubble), None);
        assert_eq!(restore_source(up, None, bubble, air), None);
    }
}
