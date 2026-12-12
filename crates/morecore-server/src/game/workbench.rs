//! A bounded 3×3 recipe window in volatile worlds. The cursor and cells are a
//! projection of a single attested cobblestone stack until a whole craft commits.

use morecore_data::item_by_name;
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

const GRID: usize = 9;
const FIRST_BACKPACK: usize = GRID + 1;
const BACKPACK: usize = 36;
const CELLS: u16 = (1 << GRID) - 1;
const FURNACE_RING: u16 = CELLS ^ (1 << 4);
pub(super) const WORKBENCH_SLOTS: usize = FIRST_BACKPACK + BACKPACK;
pub(super) type Backpack = [Option<ItemStack>; BACKPACK];

pub(super) struct Workbench {
    pub window_id: u8,
    pub pos: BlockPos,
    pub state_id: i32,
    pub legacy_rejection: Option<i16>,
    pub backpack: Backpack,
    source: Option<usize>,
    grid: u16,
    held: i32,
}

impl Workbench {
    pub(super) fn new(window_id: u8, pos: BlockPos, backpack: Backpack) -> Self {
        Self {
            window_id,
            pos,
            state_id: 0,
            legacy_rejection: None,
            backpack,
            source: None,
            grid: 0,
            held: 0,
        }
    }

    fn result(&self) -> Option<ItemStack> {
        if self.grid != FURNACE_RING {
            return None;
        }
        Some(ItemStack::new(item_by_name("furnace")?, 1))
    }

    fn source_visible(&self, source: usize) -> Option<ItemStack> {
        let stack = self.backpack[source]?;
        let visible = stack.count - self.held - self.grid.count_ones() as i32;
        (visible > 0).then_some(ItemStack::new(stack.item, visible))
    }

    pub(super) fn contents(&self) -> ([Option<ItemStack>; WORKBENCH_SLOTS], Option<ItemStack>) {
        let mut slots = [None; WORKBENCH_SLOTS];
        slots[0] = self.result();
        slots[FIRST_BACKPACK..].copy_from_slice(&self.backpack);
        let cursor = self.source.and_then(|source| {
            slots[FIRST_BACKPACK + source] = self.source_visible(source);
            let item = self.backpack[source]?.item;
            for (index, slot) in slots[1..FIRST_BACKPACK].iter_mut().enumerate() {
                if self.grid & (1 << index) != 0 {
                    *slot = Some(ItemStack::new(item, 1));
                }
            }
            (self.held > 0).then_some(ItemStack::new(item, self.held))
        });
        (slots, cursor)
    }

    /// Left click the single source stack or its reserved home; right-click one
    /// into a free cell. Left-click a staged cell onto an empty cursor to undo.
    pub(super) fn pickup(&mut self, slot: i16, button: i8) -> bool {
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        match (slot, button) {
            (1..=GRID, 0) if self.held == 0 && self.grid & (1 << (slot - 1)) != 0 => {
                self.grid &= !(1 << (slot - 1));
                self.held = 1;
            }
            (1..=GRID, 1) if self.held > 0 && self.grid & (1 << (slot - 1)) == 0 => {
                self.grid |= 1 << (slot - 1);
                self.held -= 1;
            }
            (FIRST_BACKPACK..=45, 0) => {
                let source = slot - FIRST_BACKPACK;
                if self.source.is_some_and(|active| active != source) {
                    return false;
                }
                if self.held > 0 {
                    self.held = 0;
                    if self.grid == 0 {
                        self.source = None;
                    }
                } else {
                    let Some(stack) = self.source_visible(source) else {
                        return false;
                    };
                    if item_by_name("cobblestone") != Some(stack.item) {
                        return false;
                    }
                    self.source = Some(source);
                    self.held = stack.count;
                }
            }
            _ => return false,
        }
        true
    }

    /// The caller compares the exact original authoritative backpack before
    /// adopting this plan. No-space and partial recipes never consume anything.
    pub(super) fn craft_plan(&self) -> Option<Backpack> {
        if self.held != 0 {
            return None;
        }
        let source = self.source?;
        let result = self.result()?;
        let mut next = self.backpack;
        next[source] = self.source_visible(source);
        if let Some(slot) = next
            .iter_mut()
            .rev()
            .find(|slot| slot.is_some_and(|stack| stack.item == result.item && stack.count < 64))
        {
            slot.as_mut()?.count += 1;
        } else {
            *next.iter_mut().rev().find(|slot| slot.is_none())? = Some(result);
        }
        Some(next)
    }

    pub(super) fn adopt(&mut self, next: Backpack) {
        self.backpack = next;
        self.source = None;
        self.grid = 0;
        self.held = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(name).unwrap(), count)
    }

    fn ring(bench: &mut Workbench) {
        assert!(bench.pickup(37, 0));
        for slot in [1, 2, 3, 4, 6, 7, 8, 9] {
            assert!(bench.pickup(slot, 1));
        }
    }

    #[test]
    fn furnace_preview_and_commit_are_exact_and_discarding_projection_is_lossless() {
        let cobble = item("cobblestone", 9);
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(cobble);
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        ring(&mut bench);
        let (slots, cursor) = bench.contents();
        assert_eq!(slots[0], Some(item("furnace", 1)));
        assert_eq!(cursor, Some(item("cobblestone", 1)));
        assert_eq!(bench.backpack[27], Some(cobble));
        assert!(bench.craft_plan().is_none());

        assert!(bench.pickup(5, 1));
        assert!(bench.craft_plan().is_none());
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(37, 0));
        let next = bench.craft_plan().unwrap();
        assert_eq!(next[27], Some(item("cobblestone", 1)));
        assert_eq!(next[35], Some(item("furnace", 1)));
        bench.adopt(next);
        assert!(bench.craft_plan().is_none());
        assert_eq!(bench.contents().0[0], None);
    }

    #[test]
    fn full_nonmergeable_backpack_cannot_spend_even_a_complete_recipe() {
        let mut backpack = [Some(item("stone", 64)); BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        let mut bench = Workbench::new(2, BlockPos::new(0, 0, 0), backpack);
        ring(&mut bench);
        assert!(bench.pickup(37, 0));
        assert!(bench.craft_plan().is_none());
        assert_eq!(bench.backpack, backpack);
        assert_eq!(bench.contents().0[0], Some(item("furnace", 1)));
    }
}
