//! An opt-in volatile furnace transaction. The first recipe charges one beef and
//! one coal after 200 active ticks in its open, unchanged, reachable window.
//! There is no shared block inventory, remaining fuel, or offline processing.

use morecore_data::{ITEMS, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

use super::workbench::Backpack;

const COOK_TICKS: i16 = 200;
const FIRST_BACKPACK: usize = 3;
pub(super) const SLOTS: usize = FIRST_BACKPACK + 36;
const INGREDIENTS: [&str; 2] = ["beef", "coal"];

pub(super) struct CookedBeef {
    pub backpack: Backpack,
    home: usize,
}

pub(super) struct Furnace {
    pub window_id: u8,
    pub pos: BlockPos,
    pub state_id: i32,
    pub legacy_rejection: Option<i16>,
    pub backpack: Backpack,
    sources: [Option<usize>; 2],
    cursor: Option<(usize, i32)>,
    timing: Option<(u64, u64)>,
    output_home: Option<usize>,
    pub last_properties: Option<[i16; 4]>,
}

impl Furnace {
    pub(super) fn new(window_id: u8, pos: BlockPos, backpack: Backpack) -> Self {
        Self {
            window_id,
            pos,
            state_id: 0,
            legacy_rejection: None,
            backpack,
            sources: [None; 2],
            cursor: None,
            timing: None,
            output_home: None,
            last_properties: None,
        }
    }

    fn source_visible(&self, source: usize) -> Option<ItemStack> {
        let stack = self.backpack[source]?;
        let lifted = self
            .cursor
            .map_or(0, |(slot, count)| if slot == source { count } else { 0 });
        let staged = self
            .sources
            .iter()
            .flatten()
            .filter(|&&slot| slot == source)
            .count() as i32;
        let output = i32::from(self.output_home == Some(source));
        let visible = stack.count - staged - lifted - output;
        (visible > 0).then_some(ItemStack::new(stack.item, visible))
    }

    pub(super) fn contents(&self) -> ([Option<ItemStack>; SLOTS], Option<ItemStack>) {
        let mut slots = [None; SLOTS];
        for (slot, &source) in slots[..2].iter_mut().zip(&self.sources) {
            *slot =
                source.and_then(|source| self.backpack[source].map(|stack| ItemStack::new(stack.item, 1)));
        }
        slots[2] = self
            .output_home
            .and_then(|home| self.backpack[home].map(|stack| ItemStack::new(stack.item, 1)));
        for (source, slot) in slots[FIRST_BACKPACK..].iter_mut().enumerate() {
            *slot = self.source_visible(source);
        }
        let cursor = self
            .cursor
            .and_then(|(source, count)| self.backpack[source].map(|stack| ItemStack::new(stack.item, count)));
        (slots, cursor)
    }

    pub(super) fn click(&mut self, slot: i16, mode: i32, button: i8) -> bool {
        if !matches!(button, 0 | 1) {
            return false;
        }
        if self.output_home.is_some() {
            // The result was paid for and placed in its real home by the cook;
            // Shift merely reveals it in the backpack, without a second write.
            return mode == 1 && slot == 2 && self.output_home.take().is_some();
        }
        if mode != 0 {
            return false;
        }
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        match slot {
            0 | 1 => {
                if let Some((source, count)) = self.cursor {
                    if self.sources[slot].is_some()
                        || self.backpack[source]
                            .is_none_or(|stack| item_by_name(INGREDIENTS[slot]) != Some(stack.item))
                    {
                        return false;
                    }
                    self.sources[slot] = Some(source);
                    self.cursor = (count > 1).then_some((source, count - 1));
                } else {
                    let Some(source) = self.sources[slot].take() else {
                        return false;
                    };
                    self.cursor = Some((source, 1));
                }
            }
            FIRST_BACKPACK..=38 if button == 0 => {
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
                    if !INGREDIENTS
                        .iter()
                        .any(|name| item_by_name(name) == Some(stack.item))
                    {
                        return false;
                    }
                    self.cursor = Some((source, stack.count));
                }
            }
            _ => return false,
        }
        self.timing = None;
        true
    }

    fn plan(&self) -> Option<CookedBeef> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let mut backpack = self.backpack;
        for (source, ingredient) in self.sources.into_iter().zip(INGREDIENTS) {
            let source = source?;
            let stack = backpack[source]?;
            if stack.item != item_by_name(ingredient)? {
                return None;
            }
            backpack[source] = (stack.count > 1).then_some(ItemStack::new(stack.item, stack.count - 1));
        }
        let output = item_by_name("cooked_beef")?;
        let limit = i32::from(ITEMS.get(usize::from(output))?.max_stack);
        if limit < 1 {
            return None;
        }
        let home = backpack
            .iter()
            .rposition(|slot| slot.is_some_and(|stack| stack.item == output && stack.count < limit))
            .or_else(|| backpack.iter().rposition(Option::is_none))?;
        let count = backpack[home].map_or(1, |stack| stack.count + 1);
        backpack[home] = Some(ItemStack::new(output, count));
        Some(CookedBeef { backpack, home })
    }

    /// The region has already revalidated the still-open block and authority.
    /// No inventory changes are possible until the full cook finishes.
    pub(super) fn tick(&mut self, tick: u64) -> Option<CookedBeef> {
        if let Some((started, observed)) = self.timing {
            if tick == observed {
                return None;
            }
            if tick.checked_sub(observed) == Some(1) {
                self.timing = Some((started, tick));
                if tick - started >= COOK_TICKS as u64 {
                    return self.plan();
                }
                return None;
            }
            self.timing = None;
        }
        self.plan()?;
        self.timing = Some((tick, tick));
        None
    }

    pub(super) fn properties(&self, tick: u64) -> [i16; 4] {
        let elapsed = self
            .timing
            .map(|(start, observed)| observed.min(tick).saturating_sub(start).min(COOK_TICKS as u64) as i16);
        // Lit time and cook time share the bounded session timing. A real
        // reusable coal burn buffer is not part of this first implementation.
        [
            elapsed.map_or(0, |n| COOK_TICKS - n),
            COOK_TICKS,
            elapsed.unwrap_or(0),
            COOK_TICKS,
        ]
    }

    pub(super) fn adopt(&mut self, plan: CookedBeef) {
        self.backpack = plan.backpack;
        self.output_home = Some(plan.home);
        self.sources = [None; 2];
        self.cursor = None;
        self.timing = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(ty: &str, count: i32) -> ItemStack {
        ItemStack::new(item_by_name(ty).unwrap(), count)
    }

    fn stage(f: &mut Furnace) {
        assert!(f.click(30, 0, 0));
        assert!(!f.click(1, 0, 1));
        assert!(f.click(0, 0, 1));
        assert!(f.click(30, 0, 0));
        assert!(f.click(31, 0, 0));
        assert!(f.click(1, 0, 1));
        assert!(f.click(31, 0, 0));
    }

    #[test]
    fn actual_ticks_and_once_only_authoritative_commit_with_reserved_output() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 10..=110 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(110), [100, 200, 100, 200]);
        for tick in 111..210 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.backpack, backpack);
        let done = f.tick(210).unwrap();
        f.adopt(done);
        assert!(f.tick(211).is_none());
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
        assert_eq!(f.contents().0[38], None);
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
        assert!(f.click(2, 1, 0));
        assert!(!f.click(2, 1, 0));
        assert_eq!(f.contents().0[38], Some(item("cooked_beef", 1)));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
    }

    #[test]
    fn removing_an_ingredient_resets_time_and_full_backpack_does_not_start() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        assert!(f.tick(0).is_none());
        assert!(f.click(0, 0, 0));
        assert!(f.click(0, 0, 1));
        assert!(f.tick(199).is_none());
        for tick in 200..210 {
            assert!(f.tick(tick).is_none());
        }
        // A missing active tick cannot be replayed as free progress.
        assert!(f.tick(211).is_none());
        assert_eq!(f.properties(211), [200, 200, 0, 200]);
        for tick in 212..411 {
            assert!(f.tick(tick).is_none());
        }
        assert!(f.tick(411).is_some());
        assert_eq!(f.backpack, backpack);

        let full = backpack.map(|slot| slot.or(Some(item("stone", 64))));
        let mut f = Furnace::new(2, BlockPos::new(0, 0, 0), full);
        stage(&mut f);
        assert!(f.tick(0).is_none());
        assert!(f.tick(300).is_none());
        assert_eq!(f.properties(300), [0, 200, 0, 200]);
        assert_eq!(f.backpack, full);
    }
}
