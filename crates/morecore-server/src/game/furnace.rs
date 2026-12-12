//! An opt-in volatile furnace session. The first 200-tick beef cook pays for
//! one coal atomically; its remaining heat burns while the same window is open.
//! Closing discards heat. There are no shared block contents or offline ticks.

use morecore_data::{ITEMS, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

use super::workbench::Backpack;

const COOK_TICKS: i16 = 200;
const COAL_TICKS: i16 = 1600;
const FIRST_BACKPACK: usize = 3;
pub(super) const SLOTS: usize = FIRST_BACKPACK + 36;
const INGREDIENTS: [&str; 2] = ["beef", "coal"];

pub(super) struct CookedBeef {
    pub backpack: Backpack,
    home: usize,
    heat_after: i16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Heat {
    FreshCoal,
    Paid,
}

pub(super) struct Furnace {
    pub window_id: u8,
    pub pos: BlockPos,
    pub state_id: i32,
    pub legacy_rejection: Option<i16>,
    pub backpack: Backpack,
    sources: [Option<usize>; 2],
    cursor: Option<(usize, i32)>,
    timing: Option<(u64, Heat)>,
    last_tick: Option<u64>,
    paid_heat: i16,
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
            last_tick: None,
            paid_heat: 0,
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

    fn plan(&self, heat: Heat) -> Option<CookedBeef> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let mut backpack = self.backpack;
        let inputs = if heat == Heat::FreshCoal { 2 } else { 1 };
        for (source, ingredient) in self.sources.into_iter().zip(INGREDIENTS).take(inputs) {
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
        let heat_after = if heat == Heat::FreshCoal {
            COAL_TICKS - COOK_TICKS
        } else {
            self.paid_heat
        };
        Some(CookedBeef {
            backpack,
            home,
            heat_after,
        })
    }

    /// Revalidated window and inventory. Paid heat burns once per consecutive
    /// active window tick, even during idle; newly staged coal is not purchased
    /// until a full first cook and its exact inventory change can commit.
    pub(super) fn tick(&mut self, tick: u64) -> Option<CookedBeef> {
        if let Some(last) = self.last_tick {
            if tick == last {
                return None;
            }
            if tick.checked_sub(last) != Some(1) {
                self.paid_heat = 0;
                self.timing = None;
            }
        }
        self.last_tick = Some(tick);
        let had_heat = self.paid_heat > 0;
        if had_heat {
            self.paid_heat -= 1;
        }
        if let Some((started, heat)) = self.timing {
            if heat == Heat::Paid && !had_heat {
                self.timing = None;
            } else {
                if tick - started >= COOK_TICKS as u64 {
                    return self.plan(heat);
                }
                return None;
            }
        }
        let heat = match self.paid_heat {
            COOK_TICKS.. => Heat::Paid,
            0 => Heat::FreshCoal,
            _ => return None, // Keep burning the paid remainder; never buy coal early.
        };
        self.plan(heat)?;
        self.timing = Some((tick, heat));
        None
    }

    pub(super) fn properties(&self, tick: u64) -> [i16; 4] {
        let elapsed = self.timing.map_or(0, |(start, _)| {
            self.last_tick
                .unwrap_or(start)
                .min(tick)
                .saturating_sub(start)
                .min(COOK_TICKS as u64) as i16
        });
        let lit = if self.timing.is_some_and(|(_, heat)| heat == Heat::FreshCoal) {
            COAL_TICKS - elapsed
        } else {
            self.paid_heat
        };
        [lit, COAL_TICKS, elapsed, COOK_TICKS]
    }

    pub(super) fn adopt(&mut self, plan: CookedBeef) {
        self.backpack = plan.backpack;
        self.output_home = Some(plan.home);
        self.paid_heat = plan.heat_after;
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
        assert_eq!(f.properties(110), [1500, 1600, 100, 200]);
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
    fn paid_heat_is_reused_and_ticks_down_even_when_output_is_waiting() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert_eq!(f.properties(200), [1400, 1600, 0, 200]);
        for tick in 201..=220 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(220), [1380, 1600, 0, 200]);
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 0, 0));
        assert!(f.click(0, 0, 1));
        for tick in 221..421 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(421).unwrap();
        f.adopt(second);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
        assert_eq!(f.properties(421), [1179, 1600, 0, 200]);

        // A new window never inherits old heat, even with the same backpack.
        let mut reopened = Furnace::new(2, BlockPos::new(0, 0, 0), f.backpack);
        assert_eq!(reopened.properties(422), [0, 1600, 0, 200]);
        assert!(reopened.tick(422).is_none());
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
        assert_eq!(f.properties(211), [1600, 1600, 0, 200]);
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
        assert_eq!(f.properties(300), [0, 1600, 0, 200]);
        assert_eq!(f.backpack, full);
    }
}
