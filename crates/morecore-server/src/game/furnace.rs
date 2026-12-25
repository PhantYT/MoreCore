//! An opt-in volatile furnace session. The first 200-tick cook pays for one
//! trusted fuel atomically; remaining heat burns in the same open window.
//! Only opt-in normal close can retain paid heat. No player items are retained.

use morecore_data::{ITEMS, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::BlockPos;

use super::workbench::Backpack;

const COOK_TICKS: i16 = 200;
const COAL_TICKS: i16 = 1600;
const COAL_BLOCK_TICKS: i16 = 16_000;
const LAVA_BUCKET_TICKS: i16 = 20_000;
const DRIED_KELP_BLOCK_TICKS: i16 = 4_000;
const WOOD_FUEL_TICKS: i16 = 300;
const FIRST_BACKPACK: usize = 3;
pub(super) const SLOTS: usize = FIRST_BACKPACK + 36;
const RECIPES: &[(&str, &str)] = &[
    ("beef", "cooked_beef"),
    ("cobblestone", "stone"),
    ("stone", "smooth_stone"),
    ("sandstone", "smooth_sandstone"),
    ("red_sandstone", "smooth_red_sandstone"),
    ("basalt", "smooth_basalt"),
    ("cobbled_deepslate", "deepslate"),
    ("polished_blackstone_bricks", "cracked_polished_blackstone_bricks"),
    ("stone_bricks", "cracked_stone_bricks"),
    ("nether_bricks", "cracked_nether_bricks"),
    ("deepslate_bricks", "cracked_deepslate_bricks"),
    ("deepslate_tiles", "cracked_deepslate_tiles"),
    ("quartz_block", "smooth_quartz"),
    ("iron_ore", "iron_ingot"),
    ("deepslate_iron_ore", "iron_ingot"),
    ("raw_iron", "iron_ingot"),
    ("gold_ore", "gold_ingot"),
    ("deepslate_gold_ore", "gold_ingot"),
    ("nether_gold_ore", "gold_ingot"),
    ("raw_gold", "gold_ingot"),
    ("copper_ore", "copper_ingot"),
    ("deepslate_copper_ore", "copper_ingot"),
    ("raw_copper", "copper_ingot"),
    ("coal_ore", "coal"),
    ("deepslate_coal_ore", "coal"),
    ("lapis_ore", "lapis_lazuli"),
    ("deepslate_lapis_ore", "lapis_lazuli"),
    ("redstone_ore", "redstone"),
    ("deepslate_redstone_ore", "redstone"),
    ("emerald_ore", "emerald"),
    ("deepslate_emerald_ore", "emerald"),
    ("diamond_ore", "diamond"),
    ("deepslate_diamond_ore", "diamond"),
    ("nether_quartz_ore", "quartz"),
    ("resin_clump", "resin_brick"),
    ("ancient_debris", "netherite_scrap"),
    ("sand", "glass"),
    ("red_sand", "glass"),
    ("clay_ball", "brick"),
    ("clay", "terracotta"),
    ("white_terracotta", "white_glazed_terracotta"),
    ("orange_terracotta", "orange_glazed_terracotta"),
    ("magenta_terracotta", "magenta_glazed_terracotta"),
    ("light_blue_terracotta", "light_blue_glazed_terracotta"),
    ("yellow_terracotta", "yellow_glazed_terracotta"),
    ("lime_terracotta", "lime_glazed_terracotta"),
    ("pink_terracotta", "pink_glazed_terracotta"),
    ("gray_terracotta", "gray_glazed_terracotta"),
    ("light_gray_terracotta", "light_gray_glazed_terracotta"),
    ("cyan_terracotta", "cyan_glazed_terracotta"),
    ("purple_terracotta", "purple_glazed_terracotta"),
    ("blue_terracotta", "blue_glazed_terracotta"),
    ("brown_terracotta", "brown_glazed_terracotta"),
    ("green_terracotta", "green_glazed_terracotta"),
    ("red_terracotta", "red_glazed_terracotta"),
    ("black_terracotta", "black_glazed_terracotta"),
    ("potato", "baked_potato"),
    ("porkchop", "cooked_porkchop"),
    ("chicken", "cooked_chicken"),
    ("mutton", "cooked_mutton"),
    ("rabbit", "cooked_rabbit"),
    ("cod", "cooked_cod"),
    ("salmon", "cooked_salmon"),
    ("kelp", "dried_kelp"),
    ("wet_sponge", "sponge"),
    ("cactus", "green_dye"),
    ("sea_pickle", "lime_dye"),
    ("chorus_fruit", "popped_chorus_fruit"),
    ("netherrack", "nether_brick"),
    ("iron_pickaxe", "iron_nugget"),
    ("iron_shovel", "iron_nugget"),
    ("iron_axe", "iron_nugget"),
    ("iron_hoe", "iron_nugget"),
    ("iron_sword", "iron_nugget"),
    ("iron_spear", "iron_nugget"),
    ("iron_helmet", "iron_nugget"),
    ("iron_chestplate", "iron_nugget"),
    ("iron_leggings", "iron_nugget"),
    ("iron_boots", "iron_nugget"),
    ("iron_horse_armor", "iron_nugget"),
    ("chainmail_helmet", "iron_nugget"),
    ("chainmail_chestplate", "iron_nugget"),
    ("chainmail_leggings", "iron_nugget"),
    ("chainmail_boots", "iron_nugget"),
    ("iron_nautilus_armor", "iron_nugget"),
    ("golden_pickaxe", "gold_nugget"),
    ("golden_shovel", "gold_nugget"),
    ("golden_axe", "gold_nugget"),
    ("golden_hoe", "gold_nugget"),
    ("golden_sword", "gold_nugget"),
    ("golden_spear", "gold_nugget"),
    ("golden_helmet", "gold_nugget"),
    ("golden_chestplate", "gold_nugget"),
    ("golden_leggings", "gold_nugget"),
    ("golden_boots", "gold_nugget"),
    ("golden_horse_armor", "gold_nugget"),
    ("golden_nautilus_armor", "gold_nugget"),
    ("copper_pickaxe", "copper_nugget"),
    ("copper_shovel", "copper_nugget"),
    ("copper_axe", "copper_nugget"),
    ("copper_hoe", "copper_nugget"),
    ("copper_sword", "copper_nugget"),
    ("copper_spear", "copper_nugget"),
    ("copper_helmet", "copper_nugget"),
    ("copper_chestplate", "copper_nugget"),
    ("copper_leggings", "copper_nugget"),
    ("copper_boots", "copper_nugget"),
    ("copper_horse_armor", "copper_nugget"),
    ("copper_nautilus_armor", "copper_nugget"),
];

fn is_burnable_overworld_log(name: &str) -> bool {
    // Includes raw and stripped log/wood, but not bamboo blocks or Nether stems.
    let log = name.strip_prefix("stripped_").unwrap_or(name);
    let wood = log.strip_suffix("_log").or_else(|| log.strip_suffix("_wood"));
    matches!(
        wood,
        Some(
            "oak"
                | "spruce"
                | "birch"
                | "jungle"
                | "acacia"
                | "dark_oak"
                | "mangrove"
                | "cherry"
                | "pale_oak"
        )
    )
}

fn recipe_output(item: u16) -> Option<u16> {
    let name = ITEMS.get(usize::from(item))?.name;
    if is_burnable_overworld_log(name) {
        return item_by_name("charcoal");
    }
    let (_, output) = RECIPES.iter().find(|&&(input, _)| input == name)?;
    item_by_name(output)
}

fn fuel_ticks(item: u16) -> Option<i16> {
    match ITEMS.get(usize::from(item))?.name {
        "coal" | "charcoal" => Some(COAL_TICKS),
        "coal_block" => Some(COAL_BLOCK_TICKS),
        "lava_bucket" => Some(LAVA_BUCKET_TICKS),
        "dried_kelp_block" => Some(DRIED_KELP_BLOCK_TICKS),
        "crafting_table" | "bamboo_block" | "stripped_bamboo_block" => Some(WOOD_FUEL_TICKS),
        "oak_planks" | "spruce_planks" | "birch_planks" | "jungle_planks" | "acacia_planks"
        | "dark_oak_planks" | "mangrove_planks" | "cherry_planks" | "pale_oak_planks" | "bamboo_planks" => {
            Some(WOOD_FUEL_TICKS)
        }
        name if is_burnable_overworld_log(name) => Some(WOOD_FUEL_TICKS),
        _ => None,
    }
}

fn ingredient_for(slot: usize, item: u16) -> bool {
    match slot {
        0 => recipe_output(item).is_some(),
        1 => fuel_ticks(item).is_some(),
        _ => false,
    }
}

fn debit_one(backpack: &mut Backpack, slot: usize) -> Option<u16> {
    let stack = backpack[slot].filter(|stack| stack.count > 0)?;
    backpack[slot] = (stack.count > 1).then_some(ItemStack::new(stack.item, stack.count - 1));
    Some(stack.item)
}

pub(super) struct CookedResult {
    pub backpack: Backpack,
    home: usize,
    heat_after: i16,
    fuel_duration: i16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Heat {
    FreshFuel(i16),
    Paid,
}

#[derive(Clone, Copy)]
struct CookedBacking {
    home: usize,
    on_cursor: bool,
}

#[derive(Clone, Copy)]
pub(super) struct CoolingHeat {
    expires: u64,
    duration: i16,
}

/// Volatile, position-scoped escrow of paid heat only. It never keeps recipe
/// progress, an item reservation, fuel items, or player/window state.
#[derive(Default)]
pub(super) struct FurnaceHeatCache(Vec<(BlockPos, CoolingHeat)>);

const RETAINED_HEAT_PER_CHUNK: usize = 4;

impl FurnaceHeatCache {
    pub(super) fn take(&mut self, pos: BlockPos) -> Option<CoolingHeat> {
        let index = self.0.iter().position(|&(saved, _)| saved == pos)?;
        Some(self.0.remove(index).1)
    }

    pub(super) fn store(&mut self, pos: BlockPos, heat: CoolingHeat, now: u64) {
        self.0
            .retain(|&(saved, previous)| saved != pos && previous.expires > now);
        if heat.expires <= now {
            return;
        }
        if self.0.len() == RETAINED_HEAT_PER_CHUNK {
            self.0.remove(0);
        }
        self.0.push((pos, heat));
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

pub(super) struct FurnaceDropEdit {
    pub(super) backpack: Backpack,
    projection: DropProjection,
}

enum DropProjection {
    Output,
    Unchanged,
    Cursor(Option<(usize, i32)>),
    Ingredient { target: usize, count: i32 },
}

pub(super) struct Furnace {
    pub window_id: u8,
    pub pos: BlockPos,
    pub terrain_stamp: Option<super::world::TerrainStamp>,
    pub state_id: i32,
    pub legacy_rejection: Option<i16>,
    pub backpack: Backpack,
    pub(super) shift_whole_input: bool,
    sources: [Option<usize>; 2],
    input_count: i32,
    cursor: Option<(usize, i32)>,
    timing: Option<(u64, Heat)>,
    last_tick: Option<u64>,
    paid_heat: i16,
    fuel_duration: i16,
    output: Option<CookedBacking>,
    pub last_properties: Option<[i16; 4]>,
}

impl Furnace {
    pub(super) fn new(window_id: u8, pos: BlockPos, backpack: Backpack) -> Self {
        Self {
            window_id,
            pos,
            terrain_stamp: None,
            state_id: 0,
            legacy_rejection: None,
            backpack,
            shift_whole_input: false,
            sources: [None; 2],
            input_count: 0,
            cursor: None,
            timing: None,
            last_tick: None,
            paid_heat: 0,
            fuel_duration: COAL_TICKS,
            output: None,
            last_properties: None,
        }
    }

    pub(super) fn cooling_heat(&self, tick: u64) -> Option<CoolingHeat> {
        let expires = self.last_tick?.checked_add(u64::try_from(self.paid_heat).ok()?)?;
        (expires > tick).then_some(CoolingHeat {
            expires,
            duration: self.fuel_duration,
        })
    }

    pub(super) fn restore_heat(&mut self, saved: CoolingHeat, tick: u64) {
        let remaining = saved.expires.saturating_sub(tick);
        if let Ok(remaining) = i16::try_from(remaining) {
            if remaining > 0 && remaining <= saved.duration {
                self.paid_heat = remaining;
                self.fuel_duration = saved.duration;
                // The opening tick has already been charged by the absolute deadline.
                self.last_tick = Some(tick);
            }
        }
    }

    /// Rebase an idle window, or an active paid cook whose exact source
    /// stacks did not change. Unpaid fuel, cursor/output escrow and a pending
    /// legacy rejection still require a full close/reconciliation.
    pub(super) fn refresh_unreserved_backpack(&mut self, backpack: Backpack) -> bool {
        let idle = self.sources.iter().all(Option::is_none) && self.timing.is_none();
        let same_paid_sources = self.paid_heat > 0
            && matches!(self.timing, Some((_, Heat::Paid)))
            && self
                .sources
                .iter()
                .flatten()
                .all(|&source| self.backpack[source] == backpack[source]);
        if self.cursor.is_some()
            || self.output.is_some()
            || self.legacy_rejection.is_some()
            || !(idle || same_paid_sources)
        {
            return false;
        }
        self.backpack = backpack;
        true
    }

    fn source_visible(&self, source: usize) -> Option<ItemStack> {
        let stack = self.backpack[source]?;
        let lifted = self
            .cursor
            .map_or(0, |(slot, count)| if slot == source { count } else { 0 });
        let staged = if self.sources[0] == Some(source) {
            self.input_count
        } else {
            0
        } + i32::from(self.sources[1] == Some(source));
        let output = i32::from(self.output.is_some_and(|output| output.home == source));
        let visible = stack.count - staged - lifted - output;
        (visible > 0).then_some(ItemStack::new(stack.item, visible))
    }

    pub(super) fn contents(&self) -> ([Option<ItemStack>; SLOTS], Option<ItemStack>) {
        let mut slots = [None; SLOTS];
        for (target, (slot, &source)) in slots[..2].iter_mut().zip(&self.sources).enumerate() {
            let count = if target == 0 { self.input_count } else { 1 };
            *slot = source
                .and_then(|source| self.backpack[source].map(|stack| ItemStack::new(stack.item, count)));
        }
        let backed_result = self.output.and_then(|output| {
            self.backpack[output.home].map(|stack| (output.on_cursor, ItemStack::new(stack.item, 1)))
        });
        slots[2] = backed_result.and_then(|(on_cursor, stack)| (!on_cursor).then_some(stack));
        for (source, slot) in slots[FIRST_BACKPACK..].iter_mut().enumerate() {
            *slot = self.source_visible(source);
        }
        let cursor = backed_result
            .and_then(|(on_cursor, stack)| on_cursor.then_some(stack))
            .or_else(|| {
                self.cursor.and_then(|(source, count)| {
                    self.backpack[source].map(|stack| ItemStack::new(stack.item, count))
                })
            });
        (slots, cursor)
    }

    pub(super) fn click(&mut self, slot: i16, mode: i32, button: i8) -> bool {
        let input = (self.sources[0], self.input_count);
        let fuel = self.sources[1];
        if !self.click_projected(slot, mode, button) {
            return false;
        }
        // Paid heat belongs to the furnace clock, not the next staged
        // fuel item. Replacing the input or an unpaid fuel source still
        // discards the old cook attempt.
        // An opt-in projected split/rejoin or Shift top-up can change the
        // quantity while the very same attested input keeps cooking. A held
        // ingredient still prevents the ordinary cook plan from committing.
        let same_staged_input = self.shift_whole_input
            && ((mode == 0 && slot == 0) || mode == 1)
            && input.0.is_some()
            && input.0 == self.sources[0]
            && self.input_count > 0;
        if (!same_staged_input && input != (self.sources[0], self.input_count))
            || (fuel != self.sources[1] && !matches!(self.timing, Some((_, Heat::Paid))))
        {
            self.timing = None;
        }
        true
    }

    fn click_projected(&mut self, slot: i16, mode: i32, button: i8) -> bool {
        if mode == 2 {
            return self.stage_hotbar(slot, button);
        }
        if !matches!(button, 0 | 1) {
            return false;
        }
        if let Some(output) = self.output.as_mut() {
            if slot != 2 || output.on_cursor {
                return false;
            }
            // Shift immediately reveals the completed backing in its real slot.
            // Either pickup button instead shows it exclusively on the cursor.
            return match mode {
                0 => {
                    output.on_cursor = true;
                    true
                }
                1 => {
                    self.output = None;
                    true
                }
                _ => false,
            };
        }
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        if mode == 1 {
            return self.shift_stage(slot);
        }
        if mode != 0 {
            return false;
        }
        match slot {
            0 | 1 => {
                if let Some((source, count)) = self.cursor {
                    let allowed_origin = match self.sources[slot] {
                        None => true,
                        Some(home) => slot == 0 && home == source,
                    };
                    if !allowed_origin
                        || self.backpack[source].is_none_or(|stack| !ingredient_for(slot, stack.item))
                    {
                        return false;
                    }
                    let moved = if slot == 0 && button == 0 { count } else { 1 };
                    if slot == 0 {
                        self.input_count += moved;
                    }
                    self.sources[slot] = Some(source);
                    self.cursor = (count > moved).then_some((source, count - moved));
                } else {
                    let Some(source) = self.sources[slot] else {
                        return false;
                    };
                    let moved = if slot == 0 {
                        if button == 0 {
                            self.input_count
                        } else {
                            self.input_count - self.input_count / 2
                        }
                    } else {
                        1
                    };
                    if slot == 0 {
                        self.input_count -= moved;
                    }
                    if slot == 1 || self.input_count == 0 {
                        self.sources[slot] = None;
                    }
                    self.cursor = Some((source, moved));
                }
            }
            FIRST_BACKPACK..=38 => {
                let source = slot - FIRST_BACKPACK;
                if let Some((home, count)) = self.cursor {
                    if home != source {
                        return false;
                    }
                    // Return a single projected unit on right click, the whole cursor on left.
                    self.cursor = (button == 1 && count > 1).then_some((home, count - 1));
                } else {
                    let Some(stack) = self.source_visible(source) else {
                        return false;
                    };
                    if recipe_output(stack.item).is_none() && fuel_ticks(stack.item).is_none() {
                        return false;
                    }
                    let lifted = if button == 0 {
                        stack.count
                    } else {
                        stack.count - stack.count / 2
                    };
                    self.cursor = Some((source, lifted));
                }
            }
            _ => return false,
        }
        true
    }

    /// Number keys stage from a canonical hotbar slot or return the ingredient
    /// to its own now-empty hotbar source. No occupied-to-occupied swaps.
    fn stage_hotbar(&mut self, slot: i16, button: i8) -> bool {
        let (Ok(target), Ok(key)) = (usize::try_from(slot), usize::try_from(button)) else {
            return false;
        };
        if target >= self.sources.len() || key >= 9 || self.cursor.is_some() || self.output.is_some() {
            return false;
        }
        let source = 27 + key;
        if let Some(home) = self.sources[target] {
            if home != source || self.source_visible(source).is_some() {
                return false;
            }
            self.sources[target] = None;
            if target == 0 {
                self.input_count = 0;
            }
            return true;
        }
        let Some(stack) = self.source_visible(source) else {
            return false;
        };
        if !ingredient_for(target, stack.item) {
            return false;
        }
        self.sources[target] = Some(source);
        if target == 0 {
            self.input_count = stack.count;
        }
        true
    }

    /// Stage one backed unit (or the entire ordinary input stack when enabled)
    /// by its authoritative classification, or return it to its exact origin.
    /// Whole-stack Shift can top up the same input origin only. Fuel still
    /// stages one at a time; a busy ingredient cursor excludes Shift.
    fn shift_stage(&mut self, slot: usize) -> bool {
        if self.cursor.is_some() {
            return false;
        }
        match slot {
            0 | 1 => {
                if slot == 0 {
                    self.input_count = 0;
                }
                self.sources[slot].take().is_some()
            }
            FIRST_BACKPACK..=38 => {
                let source = slot - FIRST_BACKPACK;
                let Some(stack) = self.source_visible(source) else {
                    return false;
                };
                let Some(target) = (0..self.sources.len()).find(|&target| ingredient_for(target, stack.item))
                else {
                    return false;
                };
                if let Some(home) = self.sources[target] {
                    if target != 0 || !self.shift_whole_input || home != source {
                        return false;
                    }
                    self.input_count += stack.count;
                    return true;
                }
                self.sources[target] = Some(source);
                if target == 0 {
                    self.input_count = if self.shift_whole_input { stack.count } else { 1 };
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn output_on_cursor(&self) -> bool {
        self.output.is_some_and(|output| output.on_cursor)
    }

    /// The reserved result is already part of the authoritative backpack.
    /// Moving it to an ordinary slot uses one exact compare-and-write plan.
    pub(super) fn place_output_plan(&self, slot: i16) -> Option<Backpack> {
        let target = usize::try_from(slot).ok()?.checked_sub(FIRST_BACKPACK)?;
        self.move_output_plan(target, true)
    }

    /// Relocate only the committed backing of this output, never cook on click.
    pub(super) fn hotbar_output_plan(&self, button: i8) -> Option<Backpack> {
        let key = usize::try_from(button).ok().filter(|key| *key < 9)?;
        self.move_output_plan(27 + key, false)
    }

    fn move_output_plan(&self, target: usize, from_cursor: bool) -> Option<Backpack> {
        let out = self.output.filter(|output| output.on_cursor == from_cursor)?;
        let mut next = self.backpack;
        let home = next[out.home]?;
        if target != out.home {
            if self.sources.contains(&Some(target)) {
                return None;
            }
            let limit = i32::from(ITEMS.get(usize::from(home.item))?.max_stack);
            let count = match next.get(target)? {
                None => 1,
                Some(stack) if stack.item == home.item && stack.count < limit => stack.count + 1,
                Some(_) => return None,
            };
            debit_one(&mut next, out.home)?;
            next[target] = Some(ItemStack::new(home.item, count));
        }
        Some(next)
    }

    /// One already-cooked item, in its exact projected location. No more
    /// fuel or input is consumed; a co-resident backpack stack stays backed.
    pub(super) fn drop_output_plan(&self, from_cursor: bool) -> Option<(ItemStack, Backpack)> {
        let out = self.output.filter(|output| output.on_cursor == from_cursor)?;
        let mut next = self.backpack;
        let item = debit_one(&mut next, out.home)?;
        Some((ItemStack::new(item, 1), next))
    }

    pub(super) fn is_drop_click(mode: i32, slot: i16, button: i8) -> bool {
        matches!((mode, slot, button), (4, 0..=38, 0 | 1) | (0, -999, 0 | 1))
    }

    /// Describe a debit without altering the projection. The release geometry
    /// and exact authoritative backpack are checked by the packet handler.
    pub(super) fn drop_click_plan(
        &self,
        mode: i32,
        slot: i16,
        button: i8,
    ) -> Option<(ItemStack, FurnaceDropEdit)> {
        if !Self::is_drop_click(mode, slot, button) {
            return None;
        }
        if mode == 0
            && let Some((home, held)) = self.cursor
        {
            let source = self.backpack[home]?;
            let staged = if self.sources[0] == Some(home) {
                self.input_count
            } else {
                0
            } + i32::from(self.sources[1] == Some(home));
            if !(1..=source.count - staged).contains(&held) {
                return None;
            }
            let count = if button == 0 { held } else { 1 };
            let mut backpack = self.backpack;
            backpack[home] =
                (source.count > count).then_some(ItemStack::new(source.item, source.count - count));
            return Some((
                ItemStack::new(source.item, count),
                FurnaceDropEdit {
                    backpack,
                    projection: DropProjection::Cursor((count < held).then_some((home, held - count))),
                },
            ));
        }
        if mode == 0 || slot == 2 {
            let (stack, backpack) = self.drop_output_plan(mode == 0)?;
            return Some((
                stack,
                FurnaceDropEdit {
                    backpack,
                    projection: DropProjection::Output,
                },
            ));
        }
        if slot >= FIRST_BACKPACK as i16 {
            if self.cursor.is_some() || self.output_on_cursor() {
                return None;
            }
            let index = usize::try_from(slot).ok()?.checked_sub(FIRST_BACKPACK)?;
            let source = self.backpack[index]?;
            let visible = self.source_visible(index)?;
            let count = if button == 1 { visible.count } else { 1 };
            let mut backpack = self.backpack;
            backpack[index] =
                (source.count > count).then_some(ItemStack::new(source.item, source.count - count));
            return Some((
                ItemStack::new(source.item, count),
                FurnaceDropEdit {
                    backpack,
                    projection: DropProjection::Unchanged,
                },
            ));
        }
        if self.cursor.is_some() || self.output.is_some() {
            return None;
        }
        let target = usize::try_from(slot).ok()?;
        let source = self.sources[target]?;
        let stack = self.backpack[source]?;
        let count = if target == 0 && button == 1 {
            self.input_count
        } else {
            1
        };
        if !(1..=stack.count).contains(&count) {
            return None;
        }
        let mut backpack = self.backpack;
        backpack[source] = (stack.count > count).then_some(ItemStack::new(stack.item, stack.count - count));
        Some((
            ItemStack::new(stack.item, count),
            FurnaceDropEdit {
                backpack,
                projection: DropProjection::Ingredient { target, count },
            },
        ))
    }

    pub(super) fn adopt_drop_click(&mut self, edit: FurnaceDropEdit) {
        self.backpack = edit.backpack;
        let (target, count) = match edit.projection {
            DropProjection::Ingredient { target, count } => (target, count),
            DropProjection::Output => {
                self.output = None;
                return;
            }
            DropProjection::Cursor(remaining) => {
                self.cursor = remaining;
                return;
            }
            DropProjection::Unchanged => return,
        };
        if target == 0 {
            self.input_count -= count;
            if self.input_count == 0 {
                self.sources[0] = None;
                self.timing = None;
            }
        } else {
            self.sources[1] = None;
            if !matches!(self.timing, Some((_, Heat::Paid))) {
                self.timing = None;
            }
        }
    }

    pub(super) fn adopt_output_placement(&mut self, backpack: Backpack) {
        self.backpack = backpack;
        self.output = None;
    }

    fn plan(&self, heat: Heat) -> Option<CookedResult> {
        if self.cursor.is_some() || self.output.is_some() {
            return None;
        }
        let mut backpack = self.backpack;
        let output = recipe_output(debit_one(&mut backpack, self.sources[0]?)?)?;
        let (heat_after, fuel_duration) = match heat {
            Heat::FreshFuel(duration) => {
                let fuel_home = self.sources[1]?;
                let fuel = backpack[fuel_home]?;
                if fuel_ticks(fuel.item) != Some(duration) {
                    return None;
                }
                if fuel.item == item_by_name("lava_bucket")? {
                    // This fuel occupies its original backpack slot with the
                    // empty container; a result needs distinct capacity.
                    if fuel != ItemStack::new(fuel.item, 1) {
                        return None;
                    }
                    backpack[fuel_home] = Some(ItemStack::new(item_by_name("bucket")?, 1));
                } else {
                    debit_one(&mut backpack, fuel_home)?;
                }
                (duration - COOK_TICKS, duration)
            }
            Heat::Paid => (self.paid_heat, self.fuel_duration),
        };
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
        Some(CookedResult {
            backpack,
            home,
            heat_after,
            fuel_duration,
        })
    }

    /// Revalidated window and inventory. Paid heat burns once per consecutive
    /// active window tick, even during idle; newly staged fuel is not purchased
    /// until a full first cook and its exact inventory change can commit.
    pub(super) fn tick(&mut self, tick: u64) -> Option<CookedResult> {
        if let Some(last) = self.last_tick {
            if tick == last {
                return None;
            }
            if tick.checked_sub(last) != Some(1) {
                self.paid_heat = 0;
                self.fuel_duration = COAL_TICKS;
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
            0 => {
                let fuel = self.backpack[self.sources[1]?]?;
                let duration = fuel_ticks(fuel.item).filter(|ticks| *ticks >= COOK_TICKS)?;
                Heat::FreshFuel(duration)
            }
            _ => return None, // Keep burning the paid remainder; never buy fuel early.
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
        let (lit, duration) = match self.timing {
            Some((_, Heat::FreshFuel(duration))) => (duration - elapsed, duration),
            _ => (self.paid_heat, self.fuel_duration),
        };
        [lit, duration, elapsed, COOK_TICKS]
    }

    pub(super) fn adopt(&mut self, plan: CookedResult) {
        self.backpack = plan.backpack;
        self.output = Some(CookedBacking {
            home: plan.home,
            on_cursor: false,
        });
        self.paid_heat = plan.heat_after;
        self.fuel_duration = plan.fuel_duration;
        self.input_count -= 1;
        if self.input_count == 0 {
            self.sources[0] = None;
        }
        self.sources[1] = None;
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
    fn idle_paid_furnace_rebases_without_refreshing_heat_and_refuses_reserved_slots() {
        let mut original = [None; 36];
        original[27] = Some(item("beef", 2));
        let mut next = original;
        next[28] = Some(item("stone", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), original);
        f.paid_heat = 400;
        assert!(f.tick(10).is_none());
        assert_eq!(f.properties(10)[0], 399);
        assert!(f.refresh_unreserved_backpack(next));
        assert_eq!(f.properties(10)[0], 399);
        assert_eq!(f.contents().0[31], next[28]);
        assert!(f.tick(11).is_none());
        assert_eq!(f.properties(11)[0], 398);
        assert!(f.click(30, 0, 0));
        assert!(!f.refresh_unreserved_backpack(original));
        assert!(f.click(0, 0, 1));
        assert!(f.click(30, 0, 0));
        assert!(!f.refresh_unreserved_backpack(original));
        assert_eq!(f.backpack, next);
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
    }

    #[test]
    fn unrelated_pickup_during_paid_furnace_cook_keeps_exact_progress_and_reservations() {
        let mut backpack: Backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        assert!(f.tick(10).is_none());
        let mut unrelated = backpack;
        unrelated[29] = Some(item("stone", 1));
        assert!(!f.refresh_unreserved_backpack(unrelated)); // Fuel is not paid.
        for tick in 11..210 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(210).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 1, 0));
        for tick in 211..=260 {
            assert!(f.tick(tick).is_none());
        }
        let props = f.properties(260);
        assert_eq!(props[2], 49);
        let mut updated = f.backpack;
        updated[29] = Some(item("stone", 1));
        let mut conflicting = updated;
        conflicting[27] = Some(item("beef", 2));
        assert!(!f.refresh_unreserved_backpack(conflicting));
        assert!(f.refresh_unreserved_backpack(updated));
        assert_eq!(f.properties(260), props);
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert_eq!(f.contents().0[32], Some(item("stone", 1)));
        for tick in 261..411 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(411).unwrap();
        f.adopt(second);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("stone", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
        assert!(f.tick(411).is_none());
    }

    #[test]
    fn paid_furnace_clock_ignores_staging_or_returning_unspent_fuel() {
        let mut backpack: Backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 10..210 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(210).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 1, 0));
        for tick in 211..=260 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(260)[2], 49);
        assert!(f.click(31, 1, 0)); // Stage the spare coal.
        assert_eq!(f.properties(260)[2], 49);
        assert_eq!(f.contents().0[1], Some(item("coal", 1)));
        assert!(f.click(1, 1, 0)); // Return it to its backed home.
        assert_eq!(f.properties(260)[2], 49);
        assert_eq!(f.contents().0[31], Some(item("coal", 1)));
        for tick in 261..411 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(411).unwrap();
        f.adopt(second);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
        assert!(f.tick(411).is_none());
    }

    #[test]
    fn unrelated_furnace_cursor_preserves_progress_but_blocks_commit_until_returned() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 10..=110 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(110)[2], 100);
        assert!(f.click(31, 0, 0)); // Lift the spare coal, not the staged fuel.
        assert_eq!(f.contents().1, Some(item("coal", 1)));
        assert_eq!(f.properties(110)[2], 100);
        for tick in 111..=210 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(210)[2], 200);
        assert_eq!(f.backpack, backpack);
        assert_eq!(f.contents().0[2], None);
        assert!(f.click(31, 0, 0));
        assert_eq!(f.contents().1, None);
        let done = f.tick(211).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert!(f.tick(211).is_none());
    }

    #[test]
    fn shift_moves_whole_input_when_enabled_but_never_overwrites_or_stacks_fuel() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 4));
        backpack[29] = Some(item("cod", 2));
        for full in [false, true] {
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            f.shift_whole_input = full;
            assert!(f.click(30, 1, 0));
            assert_eq!(f.contents().0[0], Some(item("beef", if full { 3 } else { 1 })));
            assert!(!f.click(32, 1, 0));
            assert!(f.click(31, 1, 0));
            assert_eq!(f.contents().0[1], Some(item("coal", 1)));
            assert_eq!(f.contents().0[31], Some(item("coal", 3)));
            assert_eq!(f.backpack, backpack);
            assert!(f.click(0, 1, 0));
            assert_eq!(f.contents().0[30], Some(item("beef", 3)));
            assert_eq!(f.backpack, backpack);
        }
    }

    #[test]
    fn shift_tops_up_only_the_same_backed_furnace_input() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("beef", 4));
        for full in [false, true] {
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            f.shift_whole_input = full;
            assert!(f.click(30, 0, 1));
            assert!(f.click(0, 0, 1));
            assert!(f.click(30, 0, 0));
            assert_eq!(f.contents().0[0], Some(item("beef", 1)));
            assert!(!f.click(31, 1, 0));
            assert_eq!(f.click(30, 1, 0), full);
            assert_eq!(f.contents().0[0], Some(item("beef", if full { 3 } else { 1 })));
            assert_eq!(f.contents().0[30], (!full).then(|| item("beef", 2)));
            assert_eq!(f.contents().0[31], Some(item("beef", 4)));
            assert_eq!(f.backpack, backpack);
            assert!(f.click(0, 1, 0));
            assert_eq!(f.contents().0[30], Some(item("beef", 3)));
        }
    }

    #[test]
    fn exact_furnace_shift_top_up_keeps_clock_and_only_pays_one_input() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        f.shift_whole_input = true;
        assert!(f.click(30, 0, 1));
        assert!(f.click(0, 0, 1));
        assert!(f.click(30, 0, 0));
        assert!(f.click(31, 1, 0));
        for tick in 10..110 {
            assert!(f.tick(tick).is_none());
        }
        let timing = f.timing;
        assert!(timing.is_some());
        assert_eq!(f.properties(109)[2], 99);
        assert!(f.click(30, 1, 0));
        assert!(f.timing == timing);
        assert_eq!(f.backpack, backpack);
        for tick in 110..210 {
            assert!(f.tick(tick).is_none());
        }
        let plan = f.tick(210).unwrap();
        f.adopt(plan);
        assert_eq!(f.backpack[27], Some(item("beef", 2)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.contents().0[0], Some(item("beef", 2)));
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn exact_furnace_input_split_keeps_clock_but_blocks_payment_until_return() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        f.shift_whole_input = true;
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 10..110 {
            assert!(f.tick(tick).is_none());
        }
        let timing = f.timing;
        assert!(f.click(0, 0, 1));
        assert!(f.timing == timing);
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert_eq!(f.contents().1, Some(item("beef", 2)));
        for tick in 110..211 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.backpack, backpack);
        assert!(f.click(30, 0, 0));
        let done = f.tick(211).unwrap();
        f.adopt(done);
        assert_eq!(f.backpack[27], Some(item("beef", 2)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.contents().0[0], None);
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn exact_chicken_mutton_and_rabbit_pay_only_one_input_and_fuel_after_full_ticks() {
        for (raw, cooked) in [
            ("chicken", "cooked_chicken"),
            ("mutton", "cooked_mutton"),
            ("rabbit", "cooked_rabbit"),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            let done = f.tick(210).unwrap();
            f.adopt(done);
            assert!(f.tick(211).is_none());
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(recipe_output(item(cooked, 1).item), None);
        }
    }

    #[test]
    fn exact_fish_recipes_require_full_ticks_and_preserve_a_second_raw_fish() {
        for (raw, cooked) in [("cod", "cooked_cod"), ("salmon", "cooked_salmon")] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            let done = f.tick(210).unwrap();
            f.adopt(done);
            assert!(f.tick(211).is_none());
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(recipe_output(item(cooked, 1).item), None);
        }
    }

    #[test]
    fn kelp_dries_at_exact_tick_and_spends_one_input_and_one_fuel() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("kelp", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 10..210 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(210).unwrap();
        f.adopt(done);
        assert!(f.tick(211).is_none());
        assert_eq!(f.contents().0[2], Some(item("dried_kelp", 1)));
        assert_eq!(f.backpack[27], Some(item("kelp", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(recipe_output(item("dried_kelp", 1).item), None);
        assert_eq!(recipe_output(item("seagrass", 1).item), None);
    }

    #[test]
    fn dried_kelp_block_pays_exact_long_heat_without_consuming_spare_coal() {
        assert_eq!(fuel_ticks(item("dried_kelp", 1).item), None);
        assert_eq!(fuel_ticks(item("kelp", 1).item), None);
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("dried_kelp_block", 1));
        backpack[29] = Some(item("coal", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(200), [3_800, 4_000, 0, 200]);
        assert_eq!(f.backpack[28], None);
        assert_eq!(f.backpack[29], Some(item("coal", 1)));
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(401), [3_599, 4_000, 0, 200]);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], None);
        assert_eq!(f.backpack[29], Some(item("coal", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
    }

    #[test]
    fn coal_block_pays_exact_long_heat_without_consuming_spare_coal() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal_block", 1));
        backpack[29] = Some(item("coal", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(200), [15_800, 16_000, 0, 200]);
        assert_eq!(f.backpack[28], None);
        assert_eq!(f.backpack[29], Some(item("coal", 1)));
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(401), [15_599, 16_000, 0, 200]);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], None);
        assert_eq!(f.backpack[29], Some(item("coal", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
    }

    #[test]
    fn smelted_stone_can_be_refired_without_charging_the_spare_coal() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("cobblestone", 2));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item("stone", 1)));
        assert!(f.click(2, 1, 0));
        assert!(f.click(38, 1, 0));
        assert_eq!(f.contents().0[1], None);
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item("smooth_stone", 1)));
        assert_eq!(f.backpack[27], Some(item("cobblestone", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[35], Some(item("smooth_stone", 1)));
        assert_eq!(recipe_output(item("smooth_stone", 1).item), None);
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
    fn cursor_output_has_one_canonical_backing_until_placed_or_window_discarded() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[35] = Some(item("cooked_beef", 4));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert!(f.click(2, 0, 1));
        assert!(f.output_on_cursor());
        assert_eq!(f.contents().0[2], None);
        assert_eq!(f.contents().0[38], Some(item("cooked_beef", 4)));
        assert_eq!(f.contents().1, Some(item("cooked_beef", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 5)));
        assert!(!f.click(2, 1, 0));
        for blocked in [-999, 0, 1, 2, 30, 39] {
            assert!(f.place_output_plan(blocked).is_none());
        }
        let moved = f.place_output_plan(32).unwrap();
        f.adopt_output_placement(moved);
        assert_eq!(f.contents().1, None);
        assert_eq!(f.backpack[29], Some(item("cooked_beef", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 4)));
        assert!(f.place_output_plan(32).is_none());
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
    fn exact_iron_ore_variants_each_smelt_one_ingot_on_paid_heat() {
        for name in ["iron_ore", "deepslate_iron_ore", "raw_iron"] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item("beef", 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(name, 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            stage(&mut f);
            for tick in 0..200 {
                assert!(f.tick(tick).is_none());
            }
            let cooked_beef = f.tick(200).unwrap();
            f.adopt(cooked_beef);
            assert!(f.click(2, 1, 0));
            assert!(f.click(32, 1, 0));
            for tick in 201..401 {
                assert!(f.tick(tick).is_none());
            }
            let ingot = f.tick(401).unwrap();
            f.adopt(ingot);
            assert_eq!(f.contents().0[2], Some(item("iron_ingot", 1)));
            assert!(f.click(2, 1, 0));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.backpack[29], Some(item(name, 1)));
            assert_eq!(f.backpack[34], Some(item("iron_ingot", 1)));
            assert!(f.tick(402).is_none());
        }
        for wrong in ["raw_iron_block", "iron_block", "iron_ingot"] {
            assert_eq!(recipe_output(item(wrong, 1).item), None);
        }
    }

    #[test]
    fn exact_gold_ore_recipes_produce_one_ingot_after_paid_heat() {
        for input in ["gold_ore", "deepslate_gold_ore", "nether_gold_ore", "raw_gold"] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item("beef", 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(input, 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            stage(&mut f);
            for tick in 0..200 {
                assert!(f.tick(tick).is_none());
            }
            let first = f.tick(200).unwrap();
            f.adopt(first);
            assert!(f.click(2, 1, 0));
            assert!(f.click(32, 1, 0));
            for tick in 201..401 {
                assert!(f.tick(tick).is_none());
            }
            let second = f.tick(401).unwrap();
            f.adopt(second);
            assert_eq!(f.contents().0[2], Some(item("gold_ingot", 1)));
            assert!(f.click(2, 1, 0));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.backpack[29], Some(item(input, 1)));
            assert_eq!(f.backpack[34], Some(item("gold_ingot", 1)));
            assert!(f.tick(402).is_none());
        }
        for wrong in ["raw_gold_block", "gold_block", "gold_nugget", "gold_ingot"] {
            assert_eq!(recipe_output(item(wrong, 1).item), None);
        }
    }

    #[test]
    fn exact_firing_recipes_keep_each_glazed_color_and_paid_heat() {
        for color in [
            "white",
            "orange",
            "magenta",
            "light_blue",
            "yellow",
            "lime",
            "pink",
            "gray",
            "light_gray",
            "cyan",
            "purple",
            "blue",
            "brown",
            "green",
            "red",
            "black",
        ] {
            let input = format!("{color}_terracotta");
            let output = format!("{color}_glazed_terracotta");
            assert_eq!(recipe_output(item(&input, 1).item), Some(item(&output, 1).item));
            assert_eq!(recipe_output(item(&output, 1).item), None);
        }
        assert_eq!(
            recipe_output(item("clay", 1).item),
            Some(item("terracotta", 1).item)
        );
        assert_eq!(recipe_output(item("terracotta", 1).item), None);
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("red_terracotta", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(f.click(32, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(401).unwrap();
        f.adopt(second);
        assert_eq!(f.contents().0[2], Some(item("red_glazed_terracotta", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("red_terracotta", 1)));
        assert_eq!(f.backpack[34], Some(item("red_glazed_terracotta", 1)));
        assert!(f.tick(402).is_none());
    }

    #[test]
    fn exact_copper_ore_variants_each_smelt_one_ingot_on_paid_heat() {
        for name in ["copper_ore", "deepslate_copper_ore", "raw_copper"] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item("beef", 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(name, 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            stage(&mut f);
            for tick in 0..200 {
                assert!(f.tick(tick).is_none());
            }
            let cooked_beef = f.tick(200).unwrap();
            f.adopt(cooked_beef);
            assert!(f.click(2, 1, 0));
            assert!(f.click(32, 1, 0));
            for tick in 201..401 {
                assert!(f.tick(tick).is_none());
            }
            let ingot = f.tick(401).unwrap();
            f.adopt(ingot);
            assert_eq!(f.contents().0[2], Some(item("copper_ingot", 1)));
            assert!(f.click(2, 1, 0));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.backpack[29], Some(item(name, 1)));
            assert_eq!(f.backpack[34], Some(item("copper_ingot", 1)));
            assert!(f.tick(402).is_none());
        }
        for wrong in ["raw_copper_block", "copper_block", "copper_ingot"] {
            assert_eq!(recipe_output(item(wrong, 1).item), None);
        }
    }

    #[test]
    fn exact_quartz_block_smelts_one_smooth_quartz_in_existing_paid_heat() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("quartz_block", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(f.click(32, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(401).unwrap();
        f.adopt(second);
        assert_eq!(f.contents().0[2], Some(item("smooth_quartz", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("quartz_block", 1)));
        assert_eq!(f.backpack[34], Some(item("smooth_quartz", 1)));
        assert!(f.tick(402).is_none());
        for wrong in ["quartz", "quartz_bricks", "quartz_pillar", "smooth_quartz"] {
            assert_eq!(recipe_output(item(wrong, 1).item), None);
        }
    }

    #[test]
    fn exact_netherrack_smelts_one_nether_brick_in_existing_paid_heat() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("netherrack", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(f.click(32, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(401).unwrap();
        f.adopt(second);
        assert_eq!(f.contents().0[2], Some(item("nether_brick", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("netherrack", 1)));
        assert_eq!(f.backpack[34], Some(item("nether_brick", 1)));
        assert!(f.tick(402).is_none());
    }

    #[test]
    fn exact_cactus_smelts_one_green_dye_in_existing_paid_heat() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("cactus", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(f.click(32, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(401).unwrap();
        f.adopt(second);
        assert_eq!(f.contents().0[2], Some(item("green_dye", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("cactus", 1)));
        assert_eq!(f.backpack[34], Some(item("green_dye", 1)));
        assert!(f.tick(402).is_none());
    }

    #[test]
    fn exact_wet_sponge_drains_one_input_in_existing_prepayed_heat() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("wet_sponge", 1));
        backpack[30] = Some(item("sponge", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert!(f.click(2, 1, 0));
        assert!(!f.click(33, 1, 0), "already-dry sponge is not furnace input");
        assert!(f.click(32, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(401).unwrap();
        f.adopt(second);
        assert_eq!(f.contents().0[2], Some(item("sponge", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], None);
        assert_eq!(f.backpack[30], Some(item("sponge", 2)));
        assert!(f.tick(402).is_none());
    }

    #[test]
    fn paid_heat_switches_recipes_and_rejects_nonrecipe_without_spending_coal() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("cobblestone", 2));
        backpack[30] = Some(item("dirt", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let first = f.tick(200).unwrap();
        f.adopt(first);
        assert!(f.click(2, 0, 0));
        assert_eq!(f.contents().1, Some(item("cooked_beef", 1)));
        let moved = f.place_output_plan(34).unwrap();
        f.adopt_output_placement(moved);

        assert!(!f.click(33, 0, 0));
        assert!(f.click(32, 0, 0));
        assert!(!f.click(1, 0, 1));
        assert!(f.click(0, 0, 1));
        assert!(f.click(32, 0, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let second = f.tick(401).unwrap();
        f.adopt(second);
        assert_eq!(f.contents().0[2], Some(item("stone", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.contents().0[38], Some(item("stone", 1)));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("cobblestone", 1)));
        assert_eq!(f.backpack[30], Some(item("dirt", 1)));
        assert_eq!(f.backpack[31], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn left_click_stages_whole_input_and_each_committed_portion_debits_only_one() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("beef", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 0, 0));
        assert!(f.click(0, 0, 0));
        assert_eq!(f.contents().0[0], Some(item("beef", 3)));
        assert!(f.click(0, 0, 1));
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert_eq!(f.contents().1, Some(item("beef", 2)));
        assert!(f.click(0, 0, 0));
        assert!(f.click(32, 0, 0));
        assert!(!f.click(0, 0, 0));
        assert!(f.click(32, 0, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[0], Some(item("beef", 2)));
        assert_eq!(f.backpack[27], Some(item("beef", 2)));
        assert!(f.click(2, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("beef", 2)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
        // If the view closes with some raw food staged and a result still in the
        // window, both already have their exact authoritative inventory backing.
        let reopened = Furnace::new(2, f.pos, f.backpack);
        assert_eq!(reopened.contents().0[0], None);
        assert_eq!(reopened.contents().0[2], None);
        assert_eq!(reopened.contents().0[30], Some(item("beef", 1)));
        assert_eq!(reopened.contents().0[38], Some(item("cooked_beef", 2)));
    }

    #[test]
    fn right_click_projects_rounded_half_and_returns_one_only_to_its_source() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 5));
        backpack[28] = Some(item("coal", 4));
        backpack[29] = Some(item("beef", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 0, 1));
        assert_eq!(f.contents().1, Some(item("beef", 3)));
        assert_eq!(f.contents().0[30], Some(item("beef", 2)));
        assert!(!f.click(32, 0, 1));
        assert!(f.click(30, 0, 1));
        assert_eq!(f.contents().1, Some(item("beef", 2)));
        assert_eq!(f.contents().0[30], Some(item("beef", 3)));
        assert!(f.click(0, 0, 0));
        assert!(f.click(0, 0, 1));
        assert_eq!(f.contents().1, Some(item("beef", 1)));
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert!(f.click(30, 0, 1));
        assert_eq!(f.contents().1, None);
        assert_eq!(f.contents().0[30], Some(item("beef", 4)));
        assert_eq!(f.backpack, backpack);
    }

    #[test]
    fn exact_mineral_ore_smelt_pays_one_fuel_and_produces_one_item() {
        for (raw, cooked) in [
            ("coal_ore", "coal"),
            ("deepslate_coal_ore", "coal"),
            ("lapis_ore", "lapis_lazuli"),
            ("deepslate_lapis_ore", "lapis_lazuli"),
            ("redstone_ore", "redstone"),
            ("deepslate_redstone_ore", "redstone"),
            ("emerald_ore", "emerald"),
            ("deepslate_emerald_ore", "emerald"),
            ("diamond_ore", "diamond"),
            ("deepslate_diamond_ore", "diamond"),
            ("nether_quartz_ore", "quartz"),
            ("ancient_debris", "netherite_scrap"),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(cooked, 1));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            // Coal output is also valid fuel; only the other outputs must refuse a shift into the furnace.
            if cooked != "coal" {
                assert!(!f.click(32, 1, 0));
            }
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let cooked_plan = f.tick(210).unwrap();
            f.adopt(cooked_plan);
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.backpack[29], Some(item(cooked, 2)));
            assert_eq!(f.contents().0[32], Some(item(cooked, 1)));
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
        }
        for non_recipe in ["diamond_block", "raw_gold_block", "gilded_blackstone"] {
            assert_eq!(recipe_output(item_by_name(non_recipe).unwrap()), None);
        }
    }

    #[test]
    fn exact_chorus_and_sea_pickle_smelt_to_crafting_materials() {
        for (raw, cooked) in [
            ("chorus_fruit", "popped_chorus_fruit"),
            ("sea_pickle", "lime_dye"),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(cooked, 1));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(!f.click(32, 1, 0));
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let cooked_plan = f.tick(210).unwrap();
            f.adopt(cooked_plan);
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
        }
        assert_eq!(recipe_output(item_by_name("chorus_flower").unwrap()), None);
    }

    #[test]
    fn exact_resin_clump_cooks_to_one_brick_without_spending_spares_early() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("resin_clump", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("resin_brick", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(!f.click(32, 1, 0));
        stage(&mut f);
        for tick in 10..210 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.backpack, backpack);
        let cooked_plan = f.tick(210).unwrap();
        f.adopt(cooked_plan);
        assert_eq!(f.backpack[27], Some(item("resin_clump", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("resin_brick", 2)));
        assert_eq!(f.contents().0[2], Some(item("resin_brick", 1)));
        for wrong in ["resin_block", "resin_brick", "resin_bricks"] {
            assert_eq!(recipe_output(item(wrong, 1).item), None);
        }
    }

    #[test]
    fn exact_equipment_recycling_consumes_one_plain_item_for_one_nugget() {
        for (raw, recycled) in [
            ("iron_pickaxe", "iron_nugget"),
            ("iron_shovel", "iron_nugget"),
            ("iron_axe", "iron_nugget"),
            ("iron_hoe", "iron_nugget"),
            ("iron_sword", "iron_nugget"),
            ("iron_spear", "iron_nugget"),
            ("iron_helmet", "iron_nugget"),
            ("iron_chestplate", "iron_nugget"),
            ("iron_leggings", "iron_nugget"),
            ("iron_boots", "iron_nugget"),
            ("iron_horse_armor", "iron_nugget"),
            ("chainmail_helmet", "iron_nugget"),
            ("chainmail_chestplate", "iron_nugget"),
            ("chainmail_leggings", "iron_nugget"),
            ("chainmail_boots", "iron_nugget"),
            ("iron_nautilus_armor", "iron_nugget"),
            ("golden_pickaxe", "gold_nugget"),
            ("golden_shovel", "gold_nugget"),
            ("golden_axe", "gold_nugget"),
            ("golden_hoe", "gold_nugget"),
            ("golden_sword", "gold_nugget"),
            ("golden_spear", "gold_nugget"),
            ("golden_helmet", "gold_nugget"),
            ("golden_chestplate", "gold_nugget"),
            ("golden_leggings", "gold_nugget"),
            ("golden_boots", "gold_nugget"),
            ("golden_horse_armor", "gold_nugget"),
            ("golden_nautilus_armor", "gold_nugget"),
            ("copper_pickaxe", "copper_nugget"),
            ("copper_shovel", "copper_nugget"),
            ("copper_axe", "copper_nugget"),
            ("copper_hoe", "copper_nugget"),
            ("copper_sword", "copper_nugget"),
            ("copper_spear", "copper_nugget"),
            ("copper_helmet", "copper_nugget"),
            ("copper_chestplate", "copper_nugget"),
            ("copper_leggings", "copper_nugget"),
            ("copper_boots", "copper_nugget"),
            ("copper_horse_armor", "copper_nugget"),
            ("copper_nautilus_armor", "copper_nugget"),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 1));
            backpack[28] = Some(item("coal", 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(f.click(30, 1, 0), "cannot stage {raw}");
            assert!(f.click(31, 1, 0));
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let plan = f.tick(210).unwrap();
            f.adopt(plan);
            assert_eq!(f.backpack[27], None);
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.contents().0[2], Some(item(recycled, 1)));
            assert!(f.click(2, 1, 0));
            assert_eq!(f.contents().0[2], None);
            assert_eq!(
                f.backpack
                    .iter()
                    .flatten()
                    .filter(|stack| **stack == item(recycled, 1))
                    .count(),
                1
            );
            assert!(!f.click(2, 1, 0));
        }
        for wrong in [
            "stone_pickaxe",
            "diamond_sword",
            "leather_boots",
            "turtle_helmet",
            "netherite_axe",
            "shield",
            "iron_nugget",
            "gold_nugget",
        ] {
            assert_eq!(recipe_output(item(wrong, 1).item), None);
            let mut backpack = [None; 36];
            backpack[27] = Some(item(wrong, 1));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(!f.click(30, 1, 0));
            assert_eq!(f.contents().0[0], None);
            assert_eq!(f.backpack, backpack);
        }
    }

    #[test]
    fn exact_smooth_masonry_smelt_leaves_input_and_consumes_one_fuel() {
        for (raw, cooked) in [
            ("sandstone", "smooth_sandstone"),
            ("red_sandstone", "smooth_red_sandstone"),
            ("basalt", "smooth_basalt"),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(cooked, 1));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(!f.click(32, 1, 0));
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let cooked_plan = f.tick(210).unwrap();
            f.adopt(cooked_plan);
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
        }
        assert_eq!(recipe_output(item_by_name("polished_basalt").unwrap()), None);
    }

    #[test]
    fn exact_cracked_masonry_smelt_uses_one_block_and_one_initial_fuel() {
        for (raw, cooked) in [
            ("stone_bricks", "cracked_stone_bricks"),
            ("nether_bricks", "cracked_nether_bricks"),
            ("deepslate_bricks", "cracked_deepslate_bricks"),
            ("deepslate_tiles", "cracked_deepslate_tiles"),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(cooked, 1));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(!f.click(32, 1, 0));
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let done = f.tick(210).unwrap();
            f.adopt(done);
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
            assert_eq!(f.paid_heat, 1400);
        }
    }

    #[test]
    fn exact_blackstone_and_cobbled_deepslate_finish_after_one_paid_cycle() {
        for (raw, cooked, rejected) in [
            ("cobbled_deepslate", "deepslate", "polished_deepslate"),
            (
                "polished_blackstone_bricks",
                "cracked_polished_blackstone_bricks",
                "polished_blackstone",
            ),
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(raw, 2));
            backpack[28] = Some(item("coal", 2));
            backpack[29] = Some(item(cooked, 1));
            backpack[30] = Some(item(rejected, 1));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(!f.click(32, 1, 0));
            assert!(!f.click(33, 1, 0));
            stage(&mut f);
            for tick in 10..210 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let cooked_result = f.tick(210).unwrap();
            f.adopt(cooked_result);
            assert_eq!(f.backpack[27], Some(item(raw, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
            assert_eq!(f.backpack[29], Some(item(cooked, 2)));
            assert_eq!(f.contents().0[32], Some(item(cooked, 1)));
            assert_eq!(f.backpack[30], Some(item(rejected, 1)));
            assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
            assert_eq!(f.paid_heat, 1400);
        }
    }

    #[test]
    fn exact_furnace_ingredient_cursor_release_retains_staged_input_and_clock() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        assert!(f.tick(10).is_none());
        let timing = f.timing;
        assert!(f.click(30, 0, 0));
        let (one, edit) = f.drop_click_plan(0, -999, 1).unwrap();
        assert_eq!(one, item("beef", 1));
        f.adopt_drop_click(edit);
        assert_eq!(f.contents().1, Some(item("beef", 1)));
        assert!(f.timing == timing);
        let (last, edit) = f.drop_click_plan(0, -999, 0).unwrap();
        assert_eq!(last, item("beef", 1));
        f.adopt_drop_click(edit);
        assert_eq!(f.contents().1, None);
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert_eq!(f.contents().0[1], Some(item("coal", 1)));
        assert!(f.drop_click_plan(0, -999, 0).is_none());
        for tick in 11..210 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(210).unwrap();
        f.adopt(done);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn exact_furnace_backpack_throw_keeps_input_fuel_and_active_clock() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        assert!(f.tick(10).is_none());
        let timing = f.timing;
        let (beef, edit) = f.drop_click_plan(4, 30, 1).unwrap();
        assert_eq!(beef, item("beef", 2));
        f.adopt_drop_click(edit);
        assert!(f.timing == timing);
        assert!(f.drop_click_plan(4, 30, 0).is_none());
        let (coal, edit) = f.drop_click_plan(4, 31, 0).unwrap();
        assert_eq!(coal, item("coal", 1));
        f.adopt_drop_click(edit);
        assert!(f.timing == timing);
        assert!(f.drop_click_plan(4, 31, 0).is_none());
        for tick in 11..210 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(210).unwrap();
        f.adopt(done);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], None);
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn exact_furnace_staged_throw_debits_only_requested_input_or_fuel() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 3));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        f.shift_whole_input = true;
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        assert!(f.tick(10).is_none());
        let timing = f.timing;
        let (one, edit) = f.drop_click_plan(4, 0, 0).unwrap();
        assert_eq!(one, item("beef", 1));
        assert_eq!(f.backpack, backpack);
        f.adopt_drop_click(edit);
        assert!(f.timing == timing);
        assert_eq!(f.input_count, 2);
        let (rest, edit) = f.drop_click_plan(4, 0, 1).unwrap();
        assert_eq!(rest, item("beef", 2));
        f.adopt_drop_click(edit);
        assert!(f.timing.is_none());
        assert_eq!(f.backpack[27], None);
        let (fuel, edit) = f.drop_click_plan(4, 1, 1).unwrap();
        assert_eq!(fuel, item("coal", 1));
        f.adopt_drop_click(edit);
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert!(f.drop_click_plan(4, 1, 1).is_none());
    }

    #[test]
    fn exact_furnace_output_drop_preserves_other_backed_units_and_heat() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[35] = Some(item("cooked_beef", 3));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        stage(&mut f);
        for tick in 10..210 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(210).unwrap();
        f.adopt(done);
        assert!(f.drop_output_plan(true).is_none());
        assert!(f.click(2, 0, 1));
        assert!(f.drop_output_plan(false).is_none());
        let (one, next) = f.drop_output_plan(true).unwrap();
        assert_eq!(one, item("cooked_beef", 1));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 4)));
        f.adopt_output_placement(next);
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 3)));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.paid_heat, 1400);
        assert!(f.drop_output_plan(true).is_none());
    }

    #[test]
    fn result_key_relocates_exact_backing_only_to_compatible_hotbar() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("cooked_beef", 64));
        backpack[30] = Some(item("cooked_beef", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 0, 0));
        assert!(f.click(0, 0, 0));
        assert!(f.click(31, 1, 0));
        assert!(f.hotbar_output_plan(3).is_none());
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
        for key in [0, 1, 2, 9, 40] {
            assert!(f.hotbar_output_plan(key).is_none());
        }
        let remap = f.hotbar_output_plan(8).unwrap();
        f.adopt_output_placement(remap);
        assert!(f.hotbar_output_plan(8).is_none());
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        let remap = f.hotbar_output_plan(3).unwrap();
        f.adopt_output_placement(remap);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("cooked_beef", 64)));
        assert_eq!(f.backpack[30], Some(item("cooked_beef", 3)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn numbered_furnace_return_cancels_progress_and_only_reveals_its_exact_home() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(0, 2, 0));
        assert!(f.click(1, 2, 1));
        for tick in 0..50 {
            assert!(f.tick(tick).is_none());
        }
        assert!(f.properties(49)[2] > 0);
        assert!(!f.click(0, 2, 8));
        assert!(f.click(0, 2, 0));
        assert_eq!(f.properties(49)[2], 0);
        assert_eq!(f.contents().0[0], None);
        assert_eq!(f.contents().0[30], Some(item("beef", 2)));
        assert!(f.click(1, 2, 1));
        assert_eq!(f.contents().0[1], None);
        assert_eq!(f.contents().0[31], Some(item("coal", 1)));
        assert_eq!(f.backpack, backpack);
    }

    #[test]
    fn number_keys_stage_exact_hotbar_sources_without_swapping_or_forging_items() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("dirt", 1));
        backpack[35] = Some(item("beef", 3));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 0, 0));
        assert!(!f.click(1, 2, 1));
        assert!(f.click(30, 0, 0));
        assert!(!f.click(0, 2, 40));
        assert!(!f.click(0, 2, 9));
        assert!(!f.click(0, 2, 1));
        assert!(!f.click(1, 2, 2));
        assert!(!f.click(2, 2, 0));
        assert!(f.click(0, 2, 8));
        assert_eq!(f.contents().0[0], Some(item("beef", 3)));
        assert!(f.click(0, 1, 0));
        assert_eq!(f.contents().0[38], Some(item("beef", 3)));
        assert!(f.click(0, 2, 0));
        assert!(f.click(1, 2, 1));
        assert!(!f.click(0, 2, 8));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[0], Some(item("beef", 1)));
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
        assert!(!f.click(2, 2, 0));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("dirt", 1)));
        assert_eq!(f.backpack[34], Some(item("cooked_beef", 1)));
        assert_eq!(f.backpack[35], Some(item("beef", 3)));
    }

    #[test]
    fn retained_heat_keeps_distinct_positions_and_bounds_ready_records() {
        let pos = |x| BlockPos::new(x, 3, 5);
        let heat = |expires| CoolingHeat {
            expires,
            duration: 1600,
        };
        let mut cache = FurnaceHeatCache::default();
        for x in 0..4 {
            cache.store(pos(x), heat(200 + x as u64), 100);
        }
        assert!(cache.take(pos(6)).is_none());
        assert_eq!(cache.take(pos(2)).unwrap().expires, 202);
        assert!(
            cache.take(pos(2)).is_none(),
            "taking paid heat must consume the record"
        );
        cache.store(pos(1), heat(250), 105);
        cache.store(pos(4), heat(300), 106);
        cache.store(pos(5), heat(310), 107);
        assert_eq!(cache.0.len(), RETAINED_HEAT_PER_CHUNK);
        cache.store(pos(6), heat(320), 108);
        assert!(
            cache.take(pos(0)).is_none(),
            "a fifth valid close evicts the oldest"
        );
        assert_eq!(
            cache.take(pos(1)).unwrap().expires,
            250,
            "a close replaces, not duplicates"
        );
        cache.store(pos(7), heat(330), 301);
        assert!(
            cache.take(pos(4)).is_none(),
            "expired entries are pruned on insertion"
        );
        assert_eq!(cache.take(pos(5)).unwrap().expires, 310);
        cache.clear();
        assert!(cache.take(pos(6)).is_none());
        assert!(cache.take(pos(7)).is_none());
    }

    #[test]
    fn cooling_heat_uses_absolute_deadline_and_retains_no_backpack_projection() {
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), [None; 36]);
        f.restore_heat(
            CoolingHeat {
                expires: 200,
                duration: 300,
            },
            100,
        );
        assert!(f.tick(100).is_none());
        assert_eq!(f.properties(100), [100, 300, 0, 200]);
        assert!(f.tick(101).is_none());
        assert_eq!(f.properties(101), [99, 300, 0, 200]);
        let saved = f.cooling_heat(110).unwrap();
        let mut reopened = Furnace::new(2, f.pos, [None; 36]);
        reopened.restore_heat(saved, 150);
        assert_eq!(reopened.properties(150), [50, 300, 0, 200]);
        assert!(reopened.contents().0.iter().all(Option::is_none));
        assert_eq!(reopened.contents().1, None);
        let mut expired = Furnace::new(3, f.pos, [None; 36]);
        expired.restore_heat(saved, 200);
        assert_eq!(expired.properties(200)[0], 0);
        assert!(expired.cooling_heat(200).is_none());
    }

    #[test]
    fn exact_charcoal_uses_all_burnable_log_shapes_but_no_other_wood_items() {
        for wood in [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
        ] {
            for form in [
                format!("{wood}_log"),
                format!("{wood}_wood"),
                format!("stripped_{wood}_log"),
                format!("stripped_{wood}_wood"),
            ] {
                let mut backpack = [None; 36];
                backpack[27] = Some(item(&form, 2));
                backpack[28] = Some(item("coal", 2));
                let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
                // Logs can now also be fuel; stage both origins explicitly.
                assert!(f.click(30, 0, 0));
                assert!(f.click(0, 0, 1));
                assert!(f.click(30, 0, 0));
                assert!(f.click(31, 0, 0));
                assert!(f.click(1, 0, 1));
                assert!(f.click(31, 0, 0));
                for tick in 10..210 {
                    assert!(f.tick(tick).is_none());
                }
                let done = f.tick(210).unwrap();
                f.adopt(done);
                assert_eq!(f.backpack[27], Some(item(&form, 1)));
                assert_eq!(f.backpack[28], Some(item("coal", 1)));
                assert_eq!(f.contents().0[2], Some(item("charcoal", 1)));
            }
        }
        for unrelated in [
            "crimson_stem",
            "stripped_warped_hyphae",
            "bamboo_block",
            "oak_planks",
        ] {
            assert_eq!(recipe_output(item_by_name(unrelated).unwrap()), None);
        }
    }

    #[test]
    fn exact_classic_overworld_logs_make_one_charcoal_not_nether_stems_or_planks() {
        for name in [
            "oak_log",
            "spruce_log",
            "birch_log",
            "jungle_log",
            "acacia_log",
            "dark_oak_log",
        ] {
            let mut backpack = [None; 36];
            backpack[27] = Some(item(name, 2));
            backpack[28] = Some(item("coal", 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            // Logs can now also be fuel; stage both origins explicitly.
            assert!(f.click(30, 0, 0));
            assert!(f.click(0, 0, 1));
            assert!(f.click(30, 0, 0));
            assert!(f.click(31, 0, 0));
            assert!(f.click(1, 0, 1));
            assert!(f.click(31, 0, 0));
            for tick in 0..200 {
                assert!(f.tick(tick).is_none());
            }
            let done = f.tick(200).unwrap();
            f.adopt(done);
            assert_eq!(f.contents().0[2], Some(item("charcoal", 1)));
            assert_eq!(f.backpack[27], Some(item(name, 1)));
            assert_eq!(f.backpack[28], Some(item("coal", 1)));
        }
        for name in ["crimson_stem", "warped_stem", "oak_planks", "spruce_planks"] {
            assert_eq!(recipe_output(item(name, 1).item), None);
        }
    }

    #[test]
    fn smelted_charcoal_remains_canonical_fuel_after_close_and_reopen() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("oak_log", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("beef", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item("charcoal", 1)));
        assert!(f.click(2, 0, 0));
        assert_eq!(f.contents().1, Some(item("charcoal", 1)));
        assert_eq!(f.contents().0[38], None);

        let mut f = Furnace::new(2, f.pos, f.backpack);
        assert_eq!(f.properties(201)[0], 0);
        assert_eq!(f.contents().1, None);
        assert_eq!(f.contents().0[38], Some(item("charcoal", 1)));
        assert!(f.click(32, 1, 0));
        assert!(f.click(38, 1, 0));
        assert_eq!(f.contents().0[1], Some(item("charcoal", 1)));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(401), [1400, 1600, 0, 200]);
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
        assert_eq!(f.backpack[27], Some(item("oak_log", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("beef", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn stacked_food_recipes_yield_one_cooked_item_per_paid_cook() {
        for (raw, cooked) in [("potato", "baked_potato"), ("porkchop", "cooked_porkchop")] {
            stacked_food(raw, cooked);
        }
    }

    fn stacked_food(raw: &str, cooked: &str) {
        let mut backpack = [None; 36];
        backpack[27] = Some(item(raw, 3));
        backpack[28] = Some(item("coal", 2));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 0, 0));
        assert!(f.click(0, 0, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[0], Some(item(raw, 2)));
        assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
        assert!(f.click(2, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[0], Some(item(raw, 1)));
        assert_eq!(f.contents().0[2], Some(item(cooked, 1)));
        assert_eq!(f.backpack[27], Some(item(raw, 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[35], Some(item(cooked, 2)));
    }

    #[test]
    fn overworld_log_and_wood_fuels_consume_one_and_leave_100_paid_ticks() {
        for family in [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
        ] {
            for prefix in ["", "stripped_"] {
                for suffix in ["log", "wood"] {
                    let name = format!("{prefix}{family}_{suffix}");
                    let mut backpack = [None; 36];
                    backpack[27] = Some(item("beef", 2));
                    backpack[28] = Some(item(&name, 2));
                    let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
                    stage(&mut f);
                    for tick in 10..210 {
                        assert!(f.tick(tick).is_none());
                    }
                    assert_eq!(f.backpack, backpack);
                    let done = f.tick(210).unwrap();
                    f.adopt(done);
                    assert_eq!(f.properties(210), [100, 300, 0, 200]);
                    assert_eq!(f.backpack[27], Some(item("beef", 1)));
                    assert_eq!(f.backpack[28], Some(item(&name, 1)));
                    assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
                }
            }
        }
        for name in ["crimson_stem", "stripped_warped_hyphae", "bamboo"] {
            assert_eq!(fuel_ticks(item(name, 1).item), None);
        }
    }

    #[test]
    fn overworld_planks_pay_300_ticks_but_nether_planks_do_not_burn() {
        for name in [
            "oak_planks",
            "spruce_planks",
            "birch_planks",
            "jungle_planks",
            "acacia_planks",
            "dark_oak_planks",
            "mangrove_planks",
            "cherry_planks",
            "pale_oak_planks",
            "bamboo_planks",
        ] {
            let plank = item(name, 1);
            let mut backpack = [None; 36];
            backpack[27] = Some(item("beef", 1));
            backpack[28] = Some(item(name, 2));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert_eq!(fuel_ticks(plank.item), Some(300));
            assert!(f.click(30, 1, 0));
            assert!(f.click(31, 1, 0));
            for tick in 0..200 {
                assert!(f.tick(tick).is_none());
            }
            let done = f.tick(200).unwrap();
            f.adopt(done);
            assert_eq!(f.properties(200), [100, 300, 0, 200]);
            assert_eq!(f.backpack[28], Some(plank));
            assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
        }
        for name in ["crimson_planks", "warped_planks", "dirt"] {
            let fuel = item(name, 1);
            let mut backpack = [None; 36];
            backpack[28] = Some(fuel);
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert_eq!(fuel_ticks(fuel.item), None);
            assert!(!f.click(31, 1, 0));
            assert_eq!(f.backpack[28], Some(fuel));
        }
    }

    #[test]
    fn lava_fuel_returns_one_empty_bucket_only_when_first_output_can_commit() {
        let beef = item("beef", 2);
        let lava = item("lava_bucket", 1);
        let empty = item("bucket", 1);
        let mut pack = [Some(item("stone", 64)); 36];
        pack[27] = Some(beef);
        pack[28] = Some(lava);
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), pack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        assert_eq!(f.properties(0)[0], 0);
        for tick in 0..=200 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.backpack, pack);
        assert_eq!(f.properties(200)[0], 0);

        f.backpack[35] = None;
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        assert_eq!(f.backpack[28], Some(lava));
        f.adopt(done);
        assert_eq!(f.properties(401), [19_800, 20_000, 0, 200]);
        assert_eq!(f.backpack[28], Some(empty));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));

        let mut malformed = pack;
        malformed[28] = Some(item("lava_bucket", 2));
        malformed[35] = None;
        let mut f = Furnace::new(2, BlockPos::new(0, 0, 0), malformed);
        f.sources = [Some(27), Some(28)];
        assert!(f.plan(Heat::FreshFuel(LAVA_BUCKET_TICKS)).is_none());
        assert_eq!(f.backpack, malformed);
        assert_eq!(fuel_ticks(empty.item), None);
    }

    #[test]
    fn crafting_table_fuel_pays_once_and_does_not_finish_a_second_cook() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("crafting_table", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.backpack, backpack);
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(200), [100, 300, 0, 200]);
        assert_eq!(f.backpack[28], None);
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        for tick in 201..450 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn both_bamboo_blocks_pay_for_exact_heat_but_cannot_be_smelted() {
        for name in ["bamboo_block", "stripped_bamboo_block"] {
            let fuel = item(name, 1);
            let mut backpack = [None; 36];
            backpack[27] = Some(item("beef", 2));
            backpack[28] = Some(fuel);
            backpack[29] = Some(item("bamboo", 4));
            let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
            assert_eq!(fuel_ticks(fuel.item), Some(300));
            assert_eq!(recipe_output(fuel.item), None);
            assert!(!f.click(32, 1, 0));
            assert!(f.click(30, 1, 0));
            assert!(f.click(31, 1, 0));
            for tick in 0..200 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.backpack, backpack);
            let done = f.tick(200).unwrap();
            f.adopt(done);
            assert_eq!(f.properties(200), [100, 300, 0, 200]);
            assert_eq!(f.backpack[28], None);
            assert_eq!(f.contents().0[2], Some(item("cooked_beef", 1)));
            assert!(f.click(2, 1, 0));
            assert!(f.click(30, 1, 0));
            for tick in 201..450 {
                assert!(f.tick(tick).is_none());
            }
            assert_eq!(f.properties(449), [0, 300, 0, 200]);
            assert_eq!(f.backpack[27], Some(item("beef", 1)));
            assert_eq!(f.backpack[29], Some(item("bamboo", 4)));
            assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
            assert_eq!(f.contents().0[2], None);
        }
    }

    #[test]
    fn oak_plank_pays_for_one_portion_and_short_heat_runs_out() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("oak_planks", 2));
        backpack[29] = Some(item("dirt", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(!f.click(32, 1, 0));
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(199), [101, 300, 199, 200]);
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(200), [100, 300, 0, 200]);
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 1, 0));
        for tick in 201..=501 {
            assert!(f.tick(tick).is_none());
        }
        assert_eq!(f.properties(300), [0, 300, 0, 200]);
        assert_eq!(f.contents().0[2], None);
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("oak_planks", 1)));
        assert_eq!(f.backpack[29], Some(item("dirt", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn sand_uses_paid_heat_to_make_one_glass_without_spending_another_fuel() {
        second_ingredient_uses_paid_heat("sand", "glass");
    }

    #[test]
    fn red_sand_uses_paid_heat_to_make_one_glass_without_spending_another_fuel() {
        second_ingredient_uses_paid_heat("red_sand", "glass");
    }

    #[test]
    fn one_clay_ball_fires_one_brick_using_existing_paid_heat() {
        second_ingredient_uses_paid_heat("clay_ball", "brick");
        assert_eq!(
            recipe_output(item("clay", 1).item),
            Some(item("terracotta", 1).item)
        );
        assert_eq!(recipe_output(item("brick", 1).item), None);
    }

    fn second_ingredient_uses_paid_heat(ingredient: &str, result: &str) {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item(ingredient, 2));
        backpack[30] = Some(item("dirt", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert!(f.click(2, 1, 0));
        assert!(!f.click(33, 1, 0));
        assert!(f.click(32, 1, 0));
        assert_eq!(f.contents().0[0], Some(item(ingredient, 1)));
        assert_eq!(f.contents().0[1], None);
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item(result, 1)));
        assert!(f.click(2, 1, 0));
        assert!(!f.click(2, 1, 0));
        assert_eq!(f.backpack[27], Some(item("beef", 1)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item(ingredient, 1)));
        assert_eq!(f.backpack[30], Some(item("dirt", 1)));
        assert_eq!(f.backpack[34], Some(item(result, 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 1)));
    }

    #[test]
    fn charcoal_pays_once_and_its_heat_cooks_a_second_portion_without_separate_coal() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("charcoal", 2));
        backpack[29] = Some(item("coal", 1));
        backpack[30] = Some(item("dirt", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(!f.click(33, 1, 0));
        assert!(f.click(30, 1, 0));
        assert!(f.click(31, 1, 0));
        assert!(!f.click(32, 1, 0));
        assert_eq!(f.contents().0[1], Some(item("charcoal", 1)));
        for tick in 0..200 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(200).unwrap();
        f.adopt(done);
        assert_eq!(f.properties(200), [1400, 1600, 0, 200]);
        assert!(f.click(2, 1, 0));
        assert!(f.click(30, 1, 0));
        for tick in 201..401 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(401).unwrap();
        f.adopt(done);
        assert_eq!(f.backpack[27], None);
        assert_eq!(f.backpack[28], Some(item("charcoal", 1)));
        assert_eq!(f.backpack[29], Some(item("coal", 1)));
        assert_eq!(f.backpack[30], Some(item("dirt", 1)));
        assert_eq!(f.backpack[35], Some(item("cooked_beef", 2)));
    }

    #[test]
    fn shift_routes_only_one_backed_unit_and_can_unstage_or_reset_cooking() {
        let mut backpack = [None; 36];
        backpack[27] = Some(item("beef", 2));
        backpack[28] = Some(item("coal", 2));
        backpack[29] = Some(item("cobblestone", 2));
        backpack[30] = Some(item("dirt", 1));
        let mut f = Furnace::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(f.click(30, 0, 0));
        assert!(!f.click(31, 1, 0));
        assert!(f.click(30, 0, 0));
        assert!(!f.click(33, 1, 0));
        assert!(f.click(32, 1, 0));
        assert!(f.click(31, 1, 1));
        assert!(!f.click(30, 1, 0));
        assert!(!f.click(31, 1, 0));
        assert_eq!(f.contents().0[0], Some(item("cobblestone", 1)));
        assert_eq!(f.contents().0[1], Some(item("coal", 1)));
        assert_eq!(f.contents().0[32], Some(item("cobblestone", 1)));
        assert_eq!(f.contents().1, None);
        for tick in 0..50 {
            assert!(f.tick(tick).is_none());
        }
        assert!(f.click(1, 1, 0));
        assert_eq!(f.contents().0[31], Some(item("coal", 2)));
        assert!(f.tick(50).is_none());
        assert_eq!(f.properties(50), [0, 1600, 0, 200]);
        assert!(f.click(31, 1, 0));
        assert_eq!(f.backpack, backpack);
        for tick in 51..251 {
            assert!(f.tick(tick).is_none());
        }
        let done = f.tick(251).unwrap();
        f.adopt(done);
        assert_eq!(f.contents().0[2], Some(item("stone", 1)));
        assert!(f.click(2, 1, 0));
        assert_eq!(f.backpack[27], Some(item("beef", 2)));
        assert_eq!(f.backpack[28], Some(item("coal", 1)));
        assert_eq!(f.backpack[29], Some(item("cobblestone", 1)));
        assert_eq!(f.backpack[30], Some(item("dirt", 1)));
        assert_eq!(f.backpack[35], Some(item("stone", 1)));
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
