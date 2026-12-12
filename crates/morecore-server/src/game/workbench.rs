//! A bounded 3×3 recipe window in volatile worlds. The cursor and cells are a
//! projection of attested cobblestone stacks until a whole craft commits.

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

pub(super) struct WorkbenchEdit {
    pub backpack: Backpack,
    output_home: Option<usize>,
}

pub(super) struct Workbench {
    pub window_id: u8,
    pub pos: BlockPos,
    pub state_id: i32,
    pub legacy_rejection: Option<i16>,
    pub backpack: Backpack,
    /// One source slot for every staged unit. No real item is moved yet.
    grid: [Option<usize>; GRID],
    /// Units lifted from one real slot; unused units return only to that slot.
    cursor: Option<(usize, i32)>,
    /// A crafted cursor item already exists in this authoritative slot. It is
    /// shown only on the cursor until placed; closing simply reveals its home.
    output_home: Option<usize>,
}

impl Workbench {
    pub(super) fn new(window_id: u8, pos: BlockPos, backpack: Backpack) -> Self {
        Self {
            window_id,
            pos,
            state_id: 0,
            legacy_rejection: None,
            backpack,
            grid: [None; GRID],
            cursor: None,
            output_home: None,
        }
    }

    fn result(&self) -> Option<ItemStack> {
        let mask = self.grid.iter().enumerate().fold(0, |mask, (cell, source)| {
            mask | (u16::from(source.is_some()) << cell)
        });
        if mask != FURNACE_RING {
            return None;
        }
        Some(ItemStack::new(item_by_name("furnace")?, 1))
    }

    fn source_visible(&self, source: usize) -> Option<ItemStack> {
        let stack = self.backpack[source]?;
        let lifted = self
            .cursor
            .map_or(0, |(slot, count)| if slot == source { count } else { 0 });
        let staged = self.grid.iter().filter(|&&slot| slot == Some(source)).count() as i32;
        let hidden_output = i32::from(self.output_home == Some(source));
        let visible = stack.count - lifted - staged - hidden_output;
        (visible > 0).then_some(ItemStack::new(stack.item, visible))
    }

    fn visible_backpack(&self) -> Backpack {
        std::array::from_fn(|source| self.source_visible(source))
    }

    pub(super) fn contents(&self) -> ([Option<ItemStack>; WORKBENCH_SLOTS], Option<ItemStack>) {
        let mut slots = [None; WORKBENCH_SLOTS];
        slots[0] = self.result();
        slots[FIRST_BACKPACK..].copy_from_slice(&self.visible_backpack());
        for (slot, &source) in slots[1..FIRST_BACKPACK].iter_mut().zip(&self.grid) {
            *slot =
                source.and_then(|source| self.backpack[source].map(|stack| ItemStack::new(stack.item, 1)));
        }
        let cursor = self
            .cursor
            .or_else(|| self.output_home.map(|source| (source, 1)))
            .and_then(|(source, count)| self.backpack[source].map(|stack| ItemStack::new(stack.item, count)));
        (slots, cursor)
    }

    /// Left click a source stack, or its home to put the cursor down. Right
    /// click one into a free cell. Left-click a staged cell onto an empty
    /// cursor to take it back, preserving the original source for that unit.
    pub(super) fn pickup(&mut self, slot: i16, button: i8) -> bool {
        if self.output_home.is_some() {
            return false;
        }
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        match (slot, button) {
            (1..=GRID, 0) if self.cursor.is_none() => {
                let Some(source) = self.grid[slot - 1].take() else {
                    return false;
                };
                self.cursor = Some((source, 1));
            }
            (1..=GRID, 1) if self.grid[slot - 1].is_none() => {
                let Some((source, count)) = self.cursor else {
                    return false;
                };
                self.grid[slot - 1] = Some(source);
                self.cursor = (count > 1).then_some((source, count - 1));
            }
            (FIRST_BACKPACK..=45, 0) => {
                let source = slot - FIRST_BACKPACK;
                if let Some((home, _)) = self.cursor {
                    if home != source {
                        return false;
                    }
                    self.cursor = None;
                } else {
                    let Some(stack) = self.source_visible(source) else {
                        return false;
                    };
                    if item_by_name("cobblestone") != Some(stack.item) {
                        return false;
                    }
                    self.cursor = Some((source, stack.count));
                }
            }
            _ => return false,
        }
        true
    }

    /// The caller compares the exact original authoritative backpack before
    /// adopting this plan. No-space and partial recipes never consume anything.
    pub(super) fn craft_plan(&self, to_cursor: bool) -> Option<WorkbenchEdit> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let result = self.result()?;
        let mut next = self.visible_backpack();
        let home = next
            .iter()
            .rposition(|slot| slot.is_some_and(|stack| stack.item == result.item && stack.count < 64))
            .or_else(|| next.iter().rposition(Option::is_none))?;
        let count = next[home].map_or(0, |stack| stack.count) + 1;
        next[home] = Some(ItemStack::new(result.item, count));
        Some(WorkbenchEdit {
            backpack: next,
            output_home: to_cursor.then_some(home),
        })
    }

    pub(super) fn has_output_cursor(&self) -> bool {
        self.output_home.is_some()
    }

    /// Make the projected result visible in its reserved home, an empty ordinary
    /// slot, or a stack with space for one more matching block.
    pub(super) fn place_output_plan(&self, slot: i16) -> Option<WorkbenchEdit> {
        let home = self.output_home?;
        let target = usize::try_from(slot).ok()?.checked_sub(FIRST_BACKPACK)?;
        let mut next = self.backpack;
        let placed = next[home]?;
        if target != home {
            let count = match next.get(target)? {
                None => 1,
                Some(stack) if stack.item == placed.item && stack.count < 64 => stack.count + 1,
                Some(_) => return None,
            };
            next[home] = self.source_visible(home);
            next[target] = Some(ItemStack::new(placed.item, count));
        }
        Some(WorkbenchEdit {
            backpack: next,
            output_home: None,
        })
    }

    pub(super) fn adopt(&mut self, edit: WorkbenchEdit) {
        self.backpack = edit.backpack;
        self.output_home = edit.output_home;
        self.grid = [None; GRID];
        self.cursor = None;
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
        assert!(bench.craft_plan(false).is_none());

        assert!(bench.pickup(5, 1));
        assert!(bench.craft_plan(false).is_none());
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(37, 0));
        let next = bench.craft_plan(false).unwrap();
        assert_eq!(next.backpack[27], Some(item("cobblestone", 1)));
        assert_eq!(next.backpack[35], Some(item("furnace", 1)));
        bench.adopt(next);
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.contents().0[0], None);
    }

    #[test]
    fn multiple_source_slots_debit_only_their_own_staged_cells() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 3));
        backpack[28] = Some(item("cobblestone", 6));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in [1, 2, 3] {
            assert!(bench.pickup(slot, 1));
        }
        assert!(bench.pickup(38, 0));
        for slot in [4, 6, 7, 8, 9] {
            assert!(bench.pickup(slot, 1));
        }
        assert!(!bench.pickup(37, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(1, 0));
        assert!(!bench.pickup(38, 0));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 1)));
        assert!(bench.craft_plan(false).is_none());
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 1));
        assert_eq!(bench.backpack, backpack);
        let next = bench.craft_plan(false).unwrap();
        assert_eq!(next.backpack[27], None);
        assert_eq!(next.backpack[28], Some(item("cobblestone", 1)));
        assert_eq!(next.backpack[35], Some(item("furnace", 1)));
    }

    #[test]
    fn crafted_cursor_is_backed_once_and_moves_only_to_matching_or_empty_slot() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[35] = Some(item("furnace", 60));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        ring(&mut bench);
        assert!(bench.pickup(37, 0));
        let edit = bench.craft_plan(true).unwrap();
        bench.adopt(edit);
        assert_eq!(bench.backpack[35], Some(item("furnace", 61)));
        assert_eq!(bench.contents().0[45], Some(item("furnace", 60)));
        assert_eq!(bench.contents().1, Some(item("furnace", 1)));
        assert!(!bench.pickup(37, 0));
        assert!(bench.craft_plan(true).is_none());
        for excluded in [0, 1, 37, 46, -999] {
            assert!(bench.place_output_plan(excluded).is_none());
        }
        let edit = bench.place_output_plan(38).unwrap();
        bench.adopt(edit);
        assert_eq!(bench.backpack[35], Some(item("furnace", 60)));
        assert_eq!(bench.backpack[28], Some(item("furnace", 1)));
        assert_eq!(bench.contents().1, None);
        assert!(bench.place_output_plan(38).is_none());
    }

    #[test]
    fn full_nonmergeable_backpack_cannot_spend_even_a_complete_recipe() {
        let mut backpack = [Some(item("stone", 64)); BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        let mut bench = Workbench::new(2, BlockPos::new(0, 0, 0), backpack);
        ring(&mut bench);
        assert!(bench.pickup(37, 0));
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.backpack, backpack);
        assert_eq!(bench.contents().0[0], Some(item("furnace", 1)));
    }
}
