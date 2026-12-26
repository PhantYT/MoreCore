//! Player actions on blocks and items: breaking and placing blocks, the held slot, the creative
//! inventory, swapping hands and picking blocks.
//!
//! Creative breaking is always supported. Experimental M3 survival mining is deliberately
//! limited to stationary, empty-hand, no-loot actions against a narrow vanilla block set.

use morecore_data::BlockState;
use morecore_protocol::packets::play::{
    BlockDestroyEffect, BlockSound, BlockUpdate, Hand, ItemStack, LegacyDiggingAck, PlayerActionKind,
    SetHeldItem, SystemChat,
};
use morecore_text::{NamedColor, Text};
use morecore_types::{BlockPos, Dimension, Direction, GameMode, ProtocolVersion};

use super::block::{self, BlockGetter, PlaceContext};
use super::broadcast::Frames;
use super::chest_view::{ChestView, PreparedRetainedShift};
use super::inventory;
use super::mining::{MiningSample, PickaxeMiningSample};
use super::player::Player;
use super::region::Region;
use super::{PlayerId, Shared};

/// Blocks a player may reach: the block interaction range (4.5, creative 5) plus the server's
/// tolerance of one block, measured from the eyes to the nearest point of the block.
const SURVIVAL_REACH: f64 = 5.5;
const CREATIVE_REACH: f64 = 6.0;
/// Others see block break particles up to this distance.
const EFFECT_RANGE: f64 = 64.0;
/// The world border's half size (vanilla's maximum).
pub(super) const BORDER: i32 = 29_999_984;
/// Player bounding box.
const PLAYER_WIDTH: f64 = 0.6;
const PLAYER_HEIGHT: f64 = 1.8;
const SNEAKING_HEIGHT: f64 = 1.5;

/// Eye height of a swimming, crawling or gliding player.
const LOW_EYE_HEIGHT: f64 = 0.4;

pub(super) fn eye_height(p: &Player) -> f64 {
    if p.sneaking { 1.27 } else { 1.62 }
}

fn can_reach(p: &Player, pos: BlockPos) -> bool {
    let reach = if p.game_mode == GameMode::Creative {
        CREATIVE_REACH
    } else {
        SURVIVAL_REACH
    };
    // The server does not track swimming and crawling poses yet, so a block reachable from
    // their lower eyes is accepted too.
    [eye_height(p), LOW_EYE_HEIGHT]
        .into_iter()
        .any(|h| within_reach([p.pos[0], p.pos[1] + h, p.pos[2]], pos, reach))
}

/// Whether the nearest point of the block at `pos` is closer than `reach` to `eye`.
fn within_reach(eye: [f64; 3], pos: BlockPos, reach: f64) -> bool {
    let min = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    let d2: f64 = (0..3)
        .map(|k| (eye[k] - eye[k].clamp(min[k], min[k] + 1.0)).powi(2))
        .sum();
    d2 < reach * reach
}

fn horizontal_facing(yaw: f32) -> Direction {
    [
        Direction::South,
        Direction::West,
        Direction::North,
        Direction::East,
    ][((f64::from(yaw) / 90.0 + 0.5).floor() as i64).rem_euclid(4) as usize]
}

/// Conservative point-to-face visibility for the stationary mining subset. At most a small
/// number of loaded voxels towards a reachable face are checked, and any non-air occludes.
fn clear_mining_ray(
    eye: [f64; 3],
    pos: BlockPos,
    face: Direction,
    mut clear: impl FnMut(BlockPos) -> bool,
) -> bool {
    if !within_reach(eye, pos, SURVIVAL_REACH) {
        return false;
    }
    let normal = face.normal().map(f64::from);
    let center = [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5);
    let point: [f64; 3] = std::array::from_fn(|i| center[i] + normal[i] * 0.500_001);
    if (0..3).map(|i| (eye[i] - point[i]) * normal[i]).sum::<f64>() <= 0.0 {
        return false;
    }
    let mut cell = eye.map(|v| v.floor() as i32);
    let end = point.map(|v| v.floor() as i32);
    let delta: [f64; 3] = std::array::from_fn(|i| point[i] - eye[i]);
    let step = delta.map(|d| if d > 0.0 { 1 } else { -1 });
    for _ in 0..24 {
        if !clear(BlockPos::new(cell[0], cell[1], cell[2])) {
            return false;
        }
        if cell == end {
            return true;
        }
        let axis = (0..3)
            .filter(|&i| cell[i] != end[i] && delta[i] != 0.0)
            .min_by(|&a, &b| {
                let t = |i: usize| (f64::from(cell[i] + i32::from(step[i] > 0)) - eye[i]) / delta[i];
                t(a).total_cmp(&t(b))
            });
        let Some(axis) = axis else { return false };
        cell[axis] += step[axis];
    }
    false
}

#[cfg(test)]
mod cocoa_harvest_tests {
    use super::*;

    #[test]
    fn cocoa_uses_the_specific_facing_side_as_its_support() {
        for side in Direction::ALL.into_iter().filter(|d| d.is_horizontal()) {
            let state = BlockState::parse(&format!("cocoa[age=2,facing={}]", side.name())).unwrap();
            for support_side in Direction::ALL {
                assert_eq!(
                    cocoa_attached_to(state, support_side),
                    support_side == side.opposite()
                );
                assert!(!cocoa_attached_to(BlockState::AIR, support_side));
            }
        }
    }

    #[test]
    fn sea_pickle_harvest_drops_its_count_in_one_stack_and_retains_source() {
        let crop = ManualHarvest::SeaPickle;
        for count in 1..=4 {
            for wet in [false, true] {
                let state =
                    BlockState::parse(&format!("sea_pickle[pickles={count},waterlogged={wet}]")).unwrap();
                assert_eq!(crop.required_ground_ids(state), 1);
                let stack = ItemStack::new(morecore_data::item_by_name("sea_pickle").unwrap(), count);
                assert_eq!(crop.drops(state, [0; 3], 99), Some([Some(stack), None]));
                assert_eq!(
                    block::remains_of(state),
                    if wet {
                        BlockState::parse("water[level=0]").unwrap()
                    } else {
                        BlockState::AIR
                    }
                );
            }
        }
        assert_eq!(crop.drops(BlockState::AIR, [0; 3], 99), None);
    }

    #[test]
    fn tall_flower_harvest_requires_exact_known_lower_and_upper_species() {
        for name in ["sunflower", "lilac", "rose_bush", "peony"] {
            let lower = BlockState::parse(&format!("{name}[half=lower]")).unwrap();
            let upper = BlockState::parse(&format!("{name}[half=upper]")).unwrap();
            let grass = BlockState::parse("tall_grass[half=upper]").unwrap();
            let drop = ItemStack::new(morecore_data::item_by_name(name).unwrap(), 1);
            assert!(matching_tall_flower_upper(lower, upper));
            assert!(!matching_tall_flower_upper(lower, lower));
            assert!(!matching_tall_flower_upper(lower, grass));
            assert!(!matching_tall_flower_upper(lower, BlockState::AIR));
            assert!(!matching_tall_flower_upper(upper, lower));
            assert_eq!(ManualHarvest::TallFlower.required_ground_ids(lower), 1);
            assert_eq!(
                ManualHarvest::TallFlower.drops(lower, [0; 3], 99),
                Some([Some(drop), None])
            );
            assert_eq!(ManualHarvest::TallFlower.drops(upper, [0; 3], 99), None);
        }
    }

    #[test]
    fn cocoa_manual_harvest_has_one_exact_stack_and_one_reserved_entity() {
        let crop = ManualHarvest::Cocoa;
        let bean = morecore_data::item_by_name("cocoa_beans").unwrap();
        for (age, count) in [(0, 1), (1, 1), (2, 3)] {
            let state = BlockState::parse(&format!("cocoa[age={age},facing=east]")).unwrap();
            assert_eq!(crop.required_ground_ids(state), 1);
            assert_eq!(
                crop.drops(state, [6; 3], 0),
                Some([Some(ItemStack::new(bean, count)), None])
            );
        }
        assert_eq!(crop.drops(BlockState::AIR, [0; 3], 99), None);
    }
}

#[derive(Clone, Copy)]
pub(super) enum ManualHarvest {
    Wheat,
    Carrot,
    Beetroot,
    Potato,
    NetherWart,
    Cocoa,
    Stem,
    SugarCane,
    Torch,
    SmallFlower,
    Fungus,
    NetherRoots,
    SeaPickle,
    TallFlower,
}

impl ManualHarvest {
    pub(super) fn any_enabled(config: &crate::config::ServerConfig) -> bool {
        config.experimental_wheat_harvest
            || config.experimental_carrot_harvest
            || config.experimental_beetroot_harvest
            || config.experimental_potato_harvest
            || config.experimental_nether_wart_harvest
            || config.experimental_cocoa_harvest
            || config.experimental_stem_harvest
            || config.experimental_sugar_cane_harvest
            || config.experimental_torch_harvest
            || config.experimental_small_flower_harvest
            || config.experimental_fungus_harvest
            || config.experimental_nether_roots_harvest
            || config.experimental_sea_pickle_harvest
            || config.experimental_tall_flower_harvest
    }

    pub(super) fn enabled(config: &crate::config::ServerConfig, state: BlockState) -> Option<Self> {
        if config.experimental_wheat_harvest && block::wheat_harvest::is_wheat(state) {
            Some(Self::Wheat)
        } else if config.experimental_carrot_harvest && block::carrot_harvest::is_carrot(state) {
            Some(Self::Carrot)
        } else if config.experimental_beetroot_harvest && block::beetroot_harvest::is_beetroot(state) {
            Some(Self::Beetroot)
        } else if config.experimental_potato_harvest && block::potato_harvest::is_potato(state) {
            Some(Self::Potato)
        } else if config.experimental_nether_wart_harvest && block::nether_wart_harvest::is_wart(state) {
            Some(Self::NetherWart)
        } else if config.experimental_cocoa_harvest && is_cocoa(state) {
            Some(Self::Cocoa)
        } else if config.experimental_stem_harvest && block::stem_harvest::is_stem(state) {
            Some(Self::Stem)
        } else if config.experimental_sugar_cane_harvest && block::sugar_cane_harvest::is_cane(state) {
            Some(Self::SugarCane)
        } else if config.experimental_torch_harvest && block::torch_harvest::is_plain_torch(state) {
            Some(Self::Torch)
        } else if config.experimental_small_flower_harvest && block::small_flower_harvest::is_flower(state) {
            Some(Self::SmallFlower)
        } else if config.experimental_fungus_harvest && block::fungus_harvest::is_fungus(state) {
            Some(Self::Fungus)
        } else if config.experimental_nether_roots_harvest && block::nether_roots_harvest::is_roots(state) {
            Some(Self::NetherRoots)
        } else if config.experimental_sea_pickle_harvest && is_sea_pickle(state) {
            Some(Self::SeaPickle)
        } else if config.experimental_tall_flower_harvest && tall_flower_drop(state).is_some() {
            Some(Self::TallFlower)
        } else {
            None
        }
    }

    fn is_mature(self, state: BlockState) -> bool {
        let age = match self {
            Self::Wheat | Self::Carrot | Self::Potato => "7",
            Self::Beetroot | Self::NetherWart => "3",
            Self::Cocoa => "2",
            Self::SugarCane
            | Self::Torch
            | Self::SmallFlower
            | Self::Fungus
            | Self::NetherRoots
            | Self::SeaPickle
            | Self::TallFlower => {
                return false;
            }
            Self::Stem => "7",
        };
        state.get("age") == Some(age)
    }

    pub(super) fn required_ground_ids(self, state: BlockState) -> usize {
        match self {
            // Mature potatoes reserve the optional poison entity before the roll.
            Self::Wheat | Self::Beetroot | Self::Potato => 1 + usize::from(self.is_mature(state)),
            Self::Carrot
            | Self::NetherWart
            | Self::Cocoa
            | Self::Stem
            | Self::SugarCane
            | Self::Torch
            | Self::SmallFlower
            | Self::Fungus
            | Self::NetherRoots
            | Self::SeaPickle
            | Self::TallFlower => 1,
        }
    }

    fn drops(self, state: BlockState, rolls: [u8; 3], poison_roll: u8) -> Option<[Option<ItemStack>; 2]> {
        match self {
            Self::Wheat => {
                let loot = block::wheat_harvest::drops(state, rolls)?;
                Some([loot.wheat, Some(loot.seeds)])
            }
            Self::Carrot => Some([Some(block::carrot_harvest::drops(state, rolls)?), None]),
            Self::Beetroot => block::beetroot_harvest::drops(state, rolls),
            Self::Potato => block::potato_harvest::drops(state, rolls, poison_roll),
            Self::NetherWart => Some([Some(block::nether_wart_harvest::drops(state, rolls[0])?), None]),
            Self::Cocoa => Some([Some(cocoa_drops(state)?), None]),
            Self::Stem => Some([block::stem_harvest::drops(state, rolls)?, None]),
            Self::SugarCane => Some([Some(block::sugar_cane_harvest::drop(state)?), None]),
            Self::Torch => Some([Some(block::torch_harvest::drop(state)?), None]),
            Self::SmallFlower => Some([Some(block::small_flower_harvest::drop(state)?), None]),
            Self::Fungus => Some([Some(block::fungus_harvest::drop(state)?), None]),
            Self::NetherRoots => Some([Some(block::nether_roots_harvest::drop(state)?), None]),
            Self::SeaPickle => Some([Some(sea_pickle_drops(state)?), None]),
            Self::TallFlower => Some([Some(tall_flower_drop(state)?), None]),
        }
    }
}

fn is_sea_pickle(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "sea_pickle"
}

fn sea_pickle_drops(state: BlockState) -> Option<ItemStack> {
    if !is_sea_pickle(state) {
        return None;
    }
    let count = state
        .get("pickles")?
        .parse()
        .ok()
        .filter(|n| (1..=4).contains(n))?;
    Some(ItemStack::new(morecore_data::item_by_name("sea_pickle")?, count))
}

pub(super) fn tall_flower_drop(lower: BlockState) -> Option<ItemStack> {
    if !lower.is_valid() || lower.get("half") != Some("lower") {
        return None;
    }
    let flower = lower.block().name;
    if !matches!(flower, "sunflower" | "lilac" | "rose_bush" | "peony") {
        return None;
    }
    Some(ItemStack::new(morecore_data::item_by_name(flower)?, 1))
}

fn matching_tall_flower_upper(lower: BlockState, upper: BlockState) -> bool {
    tall_flower_drop(lower).is_some()
        && upper.is_valid()
        && upper.block_id() == lower.block_id()
        && upper.get("half") == Some("upper")
}

fn is_cocoa(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "cocoa"
}

fn cocoa_attached_to(state: BlockState, side_of_support: Direction) -> bool {
    side_of_support.is_horizontal()
        && is_cocoa(state)
        && state.get("facing") == Some(side_of_support.opposite().name())
}

/// Vanilla Java manual cocoa harvest, excluding explosion decay.
fn cocoa_drops(state: BlockState) -> Option<ItemStack> {
    if !is_cocoa(state) {
        return None;
    }
    let count = match state.get("age")? {
        "0" | "1" => 1,
        "2" => 3,
        _ => return None,
    };
    Some(ItemStack::new(morecore_data::item_by_name("cocoa_beans")?, count))
}

fn is_bone_meal(stack: ItemStack) -> bool {
    morecore_data::ITEMS
        .get(usize::from(stack.item))
        .is_some_and(|item| item.name == "bone_meal")
}

fn is_hoe(stack: ItemStack) -> bool {
    block::farmland_till::hoe_max_damage(ItemStack::new(stack.item, 1)).is_some()
}

fn usable_creative_hoe(stack: ItemStack) -> bool {
    block::farmland_till::hoe_max_damage(stack).is_some_and(|max| stack.damage < max)
}

/// Survival growth requires an attested ordinary selected stack; a visible
/// client-provided ItemStack is not sufficient proof of its components.
pub(super) fn survival_fertilizer(
    inventory: &inventory::Inventory,
    hand: Hand,
) -> Option<inventory::PlainDropPlan> {
    if hand != Hand::Main {
        return None;
    }
    inventory
        .plan_plain_drop(false)
        .filter(|plan| is_bone_meal(plan.stack()))
}

#[derive(Clone, Copy)]
enum ManualPlant {
    Wheat,
    Carrot,
    Beetroot,
    Potato,
    NetherWart,
    Cocoa,
    MelonStem,
    PumpkinStem,
    SweetBerry,
    SugarCane,
    Cactus,
}

impl ManualPlant {
    fn enabled(config: &crate::config::ServerConfig, stack: ItemStack) -> Option<Self> {
        if config.experimental_survival_wheat_planting && Self::Wheat.matches(stack) {
            Some(Self::Wheat)
        } else if config.experimental_survival_carrot_planting && Self::Carrot.matches(stack) {
            Some(Self::Carrot)
        } else if config.experimental_survival_beetroot_planting && Self::Beetroot.matches(stack) {
            Some(Self::Beetroot)
        } else if config.experimental_survival_potato_planting && Self::Potato.matches(stack) {
            Some(Self::Potato)
        } else if config.experimental_survival_nether_wart_planting && Self::NetherWart.matches(stack) {
            Some(Self::NetherWart)
        } else if config.experimental_survival_cocoa_planting && Self::Cocoa.matches(stack) {
            Some(Self::Cocoa)
        } else if config.experimental_survival_berry_planting && Self::SweetBerry.matches(stack) {
            Some(Self::SweetBerry)
        } else if config.experimental_survival_cane_planting && Self::SugarCane.matches(stack) {
            Some(Self::SugarCane)
        } else if config.experimental_survival_cactus_planting && Self::Cactus.matches(stack) {
            Some(Self::Cactus)
        } else if config.experimental_survival_stem_planting {
            [Self::MelonStem, Self::PumpkinStem]
                .into_iter()
                .find(|plant| plant.matches(stack))
        } else {
            None
        }
    }

    fn item_name(self) -> &'static str {
        match self {
            Self::Wheat => "wheat_seeds",
            Self::Carrot => "carrot",
            Self::Beetroot => "beetroot_seeds",
            Self::Potato => "potato",
            Self::NetherWart => "nether_wart",
            Self::Cocoa => "cocoa_beans",
            Self::MelonStem => "melon_seeds",
            Self::PumpkinStem => "pumpkin_seeds",
            Self::SweetBerry => "sweet_berries",
            Self::SugarCane => "sugar_cane",
            Self::Cactus => "cactus",
        }
    }

    fn matches(self, stack: ItemStack) -> bool {
        morecore_data::ITEMS
            .get(usize::from(stack.item))
            .is_some_and(|item| item.name == self.item_name())
    }

    fn consume_plan(self, inventory: &inventory::Inventory, hand: Hand) -> Option<inventory::PlainDropPlan> {
        if hand == Hand::Off && inventory.main_hand().is_some() {
            return None;
        }
        inventory
            .plan_plain_hand_unit(hand)
            .filter(|plan| self.matches(plan.stack()))
    }

    fn state(
        self,
        soil: Option<BlockState>,
        above: Option<BlockState>,
        face: Direction,
    ) -> Option<BlockState> {
        let soil = soil?;
        let above = above?;
        if !soil.is_valid() || !above.is_valid() || !above.is_air() {
            return None;
        }
        if matches!(self, Self::Cocoa) {
            if !face.is_horizontal() || !morecore_data::block_has_tag(soil.block_id(), "jungle_logs") {
                return None;
            }
            return BlockState::default_of("cocoa")?
                .with("age", "0")?
                .with("facing", face.opposite().name());
        }
        if face != Direction::Up {
            return None;
        }
        let crop = BlockState::parse(match self {
            Self::Wheat => "wheat[age=0]",
            Self::Carrot => "carrots[age=0]",
            Self::Beetroot => "beetroots[age=0]",
            Self::Potato => "potatoes[age=0]",
            Self::NetherWart => "nether_wart[age=0]",
            Self::Cocoa => return None,
            Self::MelonStem => "melon_stem[age=0]",
            Self::PumpkinStem => "pumpkin_stem[age=0]",
            Self::SweetBerry => "sweet_berry_bush[age=0]",
            Self::SugarCane => "sugar_cane[age=0]",
            Self::Cactus => "cactus[age=0]",
        })?;
        if matches!(self, Self::SugarCane | Self::Cactus) {
            // Caller verifies the exact loaded lateral clearance and required substrate.
            return Some(crop);
        }
        if matches!(self, Self::MelonStem | Self::PumpkinStem) {
            return (soil.block().name == "farmland").then_some(crop);
        }
        (block::crop_soil::supports(crop, soil) == Some(true)).then_some(crop)
    }
}

fn plan_sponge_hand(
    inventory: &inventory::Inventory,
    hand: Hand,
    name: &str,
) -> Option<inventory::PlainDropPlan> {
    let sponge = morecore_data::item_by_name(name)?;
    inventory
        .plan_plain_hand_unit(hand)
        .filter(|plan| plan.stack().item == sponge)
}

/// Whether the player's box overlaps the block cube at `pos`.
pub(super) fn overlaps(p: &Player, pos: BlockPos) -> bool {
    let h = if p.sneaking {
        SNEAKING_HEIGHT
    } else {
        PLAYER_HEIGHT
    };
    let half = PLAYER_WIDTH / 2.0;
    let lo = [p.pos[0] - half, p.pos[1], p.pos[2] - half];
    let hi = [p.pos[0] + half, p.pos[1] + h, p.pos[2] + half];
    let b = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    (0..3).all(|k| lo[k] < b[k] + 1.0 && hi[k] > b[k])
}

/// Every collision-bearing cell of one atomic placement must be clear,
/// not just the first (e.g. the upper door or the head of a bed).
fn placement_overlaps(parts: &[(BlockPos, BlockState)], mut occupied: impl FnMut(BlockPos) -> bool) -> bool {
    parts
        .iter()
        .any(|&(pos, state)| state.block().has_collision() && occupied(pos))
}

/// Items that cannot break blocks in creative mode (weapons, the debug stick).
fn cannot_break_in_creative(item: Option<ItemStack>) -> bool {
    let Some(item) = item else { return false };
    let name = morecore_data::ITEMS[usize::from(item.item)].name;
    name.ends_with("_sword") || name.ends_with("_spear") || matches!(name, "trident" | "mace" | "debug_stick")
}

fn exact_retained_shift_view(view: &ChestView, prepared: &PreparedRetainedShift) -> bool {
    view.pos == prepared.request.pos
        && view.window_id == prepared.window_id
        && view.state_id == prepared.state_id
        && view.pair.is_none()
        && view.rejected_legacy_action.is_none()
        && view.retained.as_deref() == Some(&prepared.request.expected_chest)
}

impl Region {
    /// The y range a player builds in: the world's, cut to what 1.16.5 clients can show.
    fn build_limits(&self, ctx: &Shared<'_>, p: &Player) -> (i32, i32) {
        let (min, max) = (ctx.world.min_y(), ctx.world.max_y());
        if p.version == ProtocolVersion::V1_16_5 {
            (min.max(0), max.min(255))
        } else {
            (min, max)
        }
    }

    /// Spawn protection and the world border (vanilla's `mayInteract`). Read-only support may
    /// still be clicked to place a block at a different, writable point.
    fn may_interact_at(&self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        if !self.may_use(pos.chunk())
            || pos.x.unsigned_abs() >= BORDER as u32
            || pos.z.unsigned_abs() >= BORDER as u32
        {
            return false;
        }
        let radius = ctx.config.spawn_protection;
        if radius <= 0 || !ctx.has_ops || self.players[i].op_level > 0 {
            return true;
        }
        let spawn = ctx.world.spawn;
        (pos.x - spawn.x).abs().max((pos.z - spawn.z).abs()) > radius
    }

    fn may_build_at(&self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        self.may_interact_at(ctx, i, pos) && self.can_change_block(pos, ctx)
    }

    pub(super) fn ack_block_changes(&mut self, i: usize, sequence: i32) {
        let p = &mut self.players[i];
        if p.version != ProtocolVersion::V1_16_5 {
            p.block_ack = Some(p.block_ack.map_or(sequence, |s| s.max(sequence)));
        }
    }

    /// The player's view of a block is put back to the server's.
    fn resend_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) {
        if let Some(state) = self.block(pos, ctx) {
            self.players[i].conn.send(&BlockUpdate { pos, state: state.0 });
        } else if !ctx.config.persistent_world {
            self.players[i].conn.send(&BlockUpdate {
                pos,
                state: BlockState::AIR.0,
            });
        }
    }

    pub(super) fn handle_player_action(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        action: PlayerActionKind,
        pos: BlockPos,
        face: Direction,
        sequence: i32,
    ) {
        if self.players[i].inventory.cursor().is_some()
            && matches!(
                action,
                PlayerActionKind::DropItem
                    | PlayerActionKind::DropAllItems
                    | PlayerActionKind::SwapItemWithOffhand
            )
        {
            Self::send_plain_inventory_snapshot(&mut self.players[i]);
            return;
        }
        match action {
            PlayerActionKind::StartDestroyBlock
            | PlayerActionKind::AbortDestroyBlock
            | PlayerActionKind::StopDestroyBlock => {
                self.block_break_action(ctx, i, action, (pos, face, sequence));
                self.ack_block_changes(i, sequence);
            }
            PlayerActionKind::DropItem | PlayerActionKind::DropAllItems => {
                let all = action == PlayerActionKind::DropAllItems;
                if self.players[i].game_mode != GameMode::Spectator {
                    self.players[i].cancel_mining();
                    if ctx.config.experimental_ground_drops {
                        if !self.try_plain_drop(ctx, i, all) {
                            let p = &mut self.players[i];
                            p.inventory.sync_slot(p.inventory.selected_slot());
                        }
                    } else {
                        // Historical slot-only behavior outside the opt-in experiment.
                        self.players[i].inventory.drop_selected(all);
                    }
                }
            }
            PlayerActionKind::SwapItemWithOffhand => {
                let p = &mut self.players[i];
                p.cancel_mining();
                if p.game_mode != GameMode::Spectator {
                    p.inventory.swap_hands();
                }
            }
            PlayerActionKind::ReleaseUseItem => self.players[i].cancel_eating(),
            PlayerActionKind::Other(_) => {}
        }
    }

    /// Q releases one proven plain item; Ctrl+Q releases the entire stack. An obstructed
    /// release, unloaded destination, or exhausted entity budget does not remove inventory.
    fn try_plain_drop(&mut self, ctx: &Shared<'_>, i: usize, all: bool) -> bool {
        let Some(plan) = self.players[i].inventory.plan_plain_drop(all) else {
            return false;
        };
        let Some(entity) = self.plain_drop_entity(ctx, i, plan.stack()) else {
            return false;
        };
        if !self.players[i].inventory.commit_plain_drop(plan) {
            return false;
        }
        self.add_ground_item(entity);
        true
    }

    fn plain_drop_entity(
        &self,
        ctx: &Shared<'_>,
        i: usize,
        stack: ItemStack,
    ) -> Option<super::ground_item::GroundItem> {
        let p = &self.players[i];
        if p.removed
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || self.drop_slot_count() >= super::region::GROUND_ITEM_ADMISSION
        {
            return None;
        }
        let id = ctx.ground_drop_id.and_then(|ids| ids.at(0))?;
        let yaw = f64::from(p.yaw).to_radians();
        let delta = [-yaw.sin() * 1.75, yaw.cos() * 1.75];
        let y = p.pos[1] + 0.875;
        let pos_at = |fraction: f64| [p.pos[0] + delta[0] * fraction, y, p.pos[2] + delta[1] * fraction];
        // Only a short clear line through loaded air. Sampling the body of this small item
        // prevents diagonal releases across an obstructed corner.
        let has_room = |at: [f64; 3]| {
            [-0.125, 0.125].into_iter().all(|dx| {
                [-0.125, 0.125].into_iter().all(|dz| {
                    [0.0, 0.25].into_iter().all(|dy| {
                        let block = BlockPos::new(
                            (at[0] + dx).floor() as i32,
                            (at[1] + dy).floor() as i32,
                            (at[2] + dz).floor() as i32,
                        );
                        p.view.sent.contains(&block.chunk())
                            && self.may_use(block.chunk())
                            && self.chunks.block(block).is_some_and(BlockState::is_air)
                    })
                })
            })
        };
        if !(0..=14).all(|step| has_room(pos_at(f64::from(step) / 14.0))) {
            return None;
        }
        let mut entity = super::ground_item::GroundItem::new(
            id,
            rand::random::<u128>().max(1),
            pos_at(1.0),
            stack,
            ctx.tick,
            ctx.world.min_y(),
            ctx.world.max_y(),
        )?;
        entity.set_player_throw_delay();
        entity.enable_fall();
        Some(entity)
    }

    fn try_plain_cursor_drop(&mut self, ctx: &Shared<'_>, i: usize, all: bool) -> bool {
        let Some(stack) = self.players[i].inventory.plain_cursor_drop(all) else {
            return false;
        };
        let Some(entity) = self.plain_drop_entity(ctx, i, stack) else {
            return false;
        };
        if !self.players[i].inventory.commit_plain_cursor_drop(all, stack) {
            return false;
        }
        self.add_ground_item(entity);
        true
    }

    fn block_break_action(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        action: PlayerActionKind,
        hit: (BlockPos, Direction, i32),
    ) {
        let (pos, face, _) = hit;
        if action == PlayerActionKind::StartDestroyBlock && ctx.config.experimental_block_use {
            self.try_preview_note_attack(ctx, i, pos, face);
        }
        let p = &self.players[i];
        let legacy = p.version == ProtocolVersion::V1_16_5;
        let (min_y, max_y) = self.build_limits(ctx, p);
        let mode = p.game_mode;
        let harvest = if mode == GameMode::Survival
            && action == PlayerActionKind::StartDestroyBlock
            && ManualHarvest::any_enabled(ctx.config)
        {
            self.chunks
                .loaded_terrain_block(pos)
                .and_then(|state| ManualHarvest::enabled(ctx.config, state).map(|crop| (crop, state)))
        } else {
            None
        };
        let reachable = can_reach(p, pos) && (min_y..=max_y).contains(&pos.y);
        let ok = if !reachable
            || p.inventory.cursor().is_some()
            || (ctx.config.persistent_world && !self.chunks.is_loaded(pos.chunk()))
        {
            self.players[i].cancel_mining();
            false
        } else if mode == GameMode::Creative {
            self.players[i].cancel_mining();
            action != PlayerActionKind::StartDestroyBlock
                || (self.may_build_at(ctx, i, pos) && self.destroy_block(ctx, i, pos))
        } else if let Some(harvest) = harvest {
            self.players[i].cancel_mining();
            self.try_crop_harvest(ctx, i, hit, harvest)
        } else if mode == GameMode::Survival && ctx.config.experimental_survival_mining {
            self.survival_break_action(ctx, i, action, pos, face)
        } else {
            self.players[i].cancel_mining();
            false
        };
        if !ok {
            // An untrusted rejection must not load or generate terrain just to send a correction.
            if let Some(state) = self.chunks.block(pos) {
                self.players[i].conn.send(&BlockUpdate { pos, state: state.0 });
            }
        }
        if legacy {
            // 1.16.5 still needs a negative acknowledgement for disallowed or unavailable digs.
            let state = self.chunks.block(pos).unwrap_or(BlockState::AIR);
            self.players[i].conn.send(&LegacyDiggingAck {
                pos,
                state: state.0,
                action,
                successful: ok,
            });
        }
    }

    fn try_crop_harvest(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hit: (BlockPos, Direction, i32),
        harvest: (ManualHarvest, BlockState),
    ) -> bool {
        let (pos, face, sequence) = hit;
        let (crop, state) = harvest;
        let p = &self.players[player];
        let legacy = p.version == ProtocolVersion::V1_16_5;
        let actor = p.id;
        if p.game_mode != GameMode::Survival
            || !p.vitals.is_alive()
            || p.inventory.main_hand().is_some()
            || (!legacy
                && (sequence < 0 || p.last_crop_harvest_sequence.is_some_and(|last| sequence <= last)))
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let cane_column =
            matches!(crop, ManualHarvest::SugarCane) && ctx.config.experimental_sugar_cane_column_harvest;
        if matches!(crop, ManualHarvest::SugarCane)
            && !cane_column
            && !block::sugar_cane_harvest::is_exposed_tip(
                self.chunks.loaded_terrain_block(pos.relative(Direction::Up)),
            )
        {
            // Breaking a lower segment needs a separate neighbor/drop transaction.
            return false;
        }
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return false;
        }
        if cane_column {
            return self.try_harvest_cane_column(ctx, player, pos, sequence);
        }
        let tall_partner = if matches!(crop, ManualHarvest::TallFlower) {
            let upper = pos.relative(Direction::Up);
            if !self.may_build_at(ctx, player, upper) {
                return false;
            }
            let Some(other) = self.chunks.loaded_terrain_block(upper) else {
                return false;
            };
            if !matching_tall_flower_upper(state, other) {
                return false;
            }
            Some((upper, block::remains_of(other)))
        } else {
            None
        };
        let Some(ids) = ctx.ground_drop_id else {
            return false;
        };
        use rand::Rng;
        let (rolls, poison_roll) = if matches!(crop, ManualHarvest::Stem) {
            let mut rng = rand::thread_rng();
            (std::array::from_fn(|_| rng.gen_range(0..15)), 99)
        } else if crop.is_mature(state) && !matches!(crop, ManualHarvest::Cocoa) {
            let mut rng = rand::thread_rng();
            let rolls = if matches!(crop, ManualHarvest::NetherWart) {
                [rng.gen_range(0..3), 0, 0]
            } else {
                std::array::from_fn(|_| rng.gen_range(0..7))
            };
            let poison_roll = if matches!(crop, ManualHarvest::Potato) {
                rng.gen_range(0..100)
            } else {
                99
            };
            (rolls, poison_roll)
        } else {
            ([0; 3], 99)
        };
        let Some(loot) = crop.drops(state, rolls, poison_roll) else {
            return false;
        };
        let count = loot.iter().flatten().count();
        if self.drop_slot_count() + count > super::region::GROUND_ITEM_ADMISSION
            || (count > 0 && ids.at(count - 1).is_none())
            || self.ground_items.try_reserve(count).is_err()
        {
            return false;
        }
        let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
        let mut staged = [None, None];
        for (index, stack) in loot.into_iter().flatten().enumerate() {
            let Some(id) = ids.at(index) else {
                return false;
            };
            let Some(item) = super::ground_item::GroundItem::new(
                id,
                rand::random::<u128>().max(1),
                [x + 0.375 + 0.25 * index as f64, y + 0.125, z + 0.5],
                stack,
                ctx.tick,
                ctx.world.min_y(),
                ctx.world.max_y(),
            ) else {
                return false;
            };
            staged[index] = Some(item);
        }

        // A waterlogged cluster leaves its source behind; other manual crops
        // preserve their existing removal behavior.
        let replacement = if matches!(crop, ManualHarvest::SeaPickle) {
            block::remains_of(state)
        } else {
            BlockState::AIR
        };
        let changes = [(pos, replacement), tall_partner.unwrap_or((pos, replacement))];
        let changes = &changes[..1 + usize::from(tall_partner.is_some())];
        // Complete same-species tall pairs are admitted before either cell is edited.
        if !self.can_change_blocks_raw(ctx, changes) {
            return false;
        }
        let mut previous = [BlockState::AIR; 2];
        for (index, &(cell, replacement)) in changes.iter().enumerate() {
            let Some(old) = self.set_block(cell, replacement, ctx) else {
                debug_assert_eq!(index, 0, "prevalidated loaded flower partner disappeared");
                return false;
            };
            previous[index] = old;
        }
        debug_assert_eq!(previous[0], state);
        // The region is exclusively owned throughout: no observer or next packet
        // can see the removal until all prevalidated drops have been committed.
        for item in staged.into_iter().flatten() {
            self.add_ground_item(item);
        }
        if !legacy {
            self.players[player].last_crop_harvest_sequence = Some(sequence);
        }
        for (&(cell, replacement), old) in changes.iter().zip(previous) {
            self.publish_block_change(ctx, cell, old, replacement, Some(actor));
        }
        self.notify_block_changes(ctx, changes);
        // The harvested block, not the amount of produce or number of spawned
        // stacks, accounts for one playerDestroy exhaustion increment.
        if ctx.config.experimental_vitals
            && matches!(
                crop,
                ManualHarvest::Wheat
                    | ManualHarvest::Carrot
                    | ManualHarvest::Beetroot
                    | ManualHarvest::Potato
            )
        {
            let player = &mut self.players[player];
            if player.vitals.exhaust_for_mined_block() {
                player.send_vitals();
            }
        }
        true
    }

    fn try_harvest_cane_column(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        sequence: i32,
    ) -> bool {
        use block::sugar_cane_harvest as cane;

        let (min_y, max_y) = self.build_limits(ctx, &self.players[player]);
        let Some((cells, len)) = cane::exposed_column(pos, |cell| {
            ((min_y..=max_y).contains(&cell.y) && self.may_use(cell.chunk()))
                .then(|| self.chunks.loaded_terrain_block(cell))
                .flatten()
        }) else {
            return false;
        };
        let Some(ids) = ctx.ground_drop_id else {
            return false;
        };
        if ids.at(len - 1).is_none()
            || self.drop_slot_count() + len > super::region::GROUND_ITEM_ADMISSION
            || self.ground_items.try_reserve(len).is_err()
        {
            return false;
        }
        let mut planned = [(pos, BlockState::AIR); cane::MAX_COLUMN_HARVEST];
        let mut staged = std::array::from_fn::<_, { cane::MAX_COLUMN_HARVEST }, _>(|_| None);
        for (index, &cell) in cells[..len].iter().enumerate() {
            if !self.may_build_at(ctx, player, cell) {
                return false;
            }
            let Some(state) = self.chunks.loaded_terrain_block(cell) else {
                return false;
            };
            let Some(drop) = cane::drop(state) else {
                return false;
            };
            let Some(id) = ids.at(index) else {
                return false;
            };
            let Some(mut item) = super::ground_item::GroundItem::new(
                id,
                rand::random::<u128>().max(1),
                [
                    f64::from(cell.x) + 0.375,
                    f64::from(cell.y) + 0.125,
                    f64::from(cell.z) + 0.5,
                ],
                drop,
                ctx.tick,
                ctx.world.min_y(),
                ctx.world.max_y(),
            ) else {
                return false;
            };
            item.enable_fall();
            staged[index] = Some(item);
            planned[index].0 = cell;
        }
        let p = &self.players[player];
        let (actor, legacy) = (p.id, p.version == ProtocolVersion::V1_16_5);
        // All cells, blocks, and complete loot batch are admitted before the first write.
        let changes = &planned[..len];
        if !self.change_blocks_raw(ctx, changes, Some(actor)) {
            return false;
        }
        for item in staged.into_iter().flatten() {
            self.add_ground_item(item);
        }
        if !legacy {
            self.players[player].last_crop_harvest_sequence = Some(sequence);
        }
        self.notify_block_changes(ctx, changes);
        // Only the directly harvested block is playerDestroy. Cascading
        // upper segments yield loot but do not charge extra exhaustion.
        let player = &mut self.players[player];
        if ctx.config.experimental_vitals && player.vitals.exhaust_for_mined_block() {
            player.send_vitals();
        }
        true
    }

    fn survival_sample(
        &self,
        ctx: &Shared<'_>,
        i: usize,
        pos: BlockPos,
        face: Direction,
    ) -> Option<MiningSample> {
        let p = &self.players[i];
        if p.game_mode != GameMode::Survival
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || p.sprinting
            || !p.on_ground
            || !p.view.sent.contains(&pos.chunk())
            || !self.may_build_at(ctx, i, pos)
        {
            return None;
        }
        let [x, y, z] = p.pos;
        let block = |pos| self.chunks.block(pos);
        let air = |pos| block(pos).is_some_and(BlockState::is_air);
        // A grounded flag alone is not support. Check the collision top and
        // real clearance from already loaded terrain before starting a timer.
        let column = |feet_y: i32| BlockPos::new(x.floor() as i32, feet_y, z.floor() as i32);
        let supported = if (y - y.round()).abs() <= 0.001 {
            let feet = column(y.round() as i32);
            let floor = block(feet.relative(Direction::Down))?;
            let info = morecore_world::state::StateInfo::of(floor.0);
            info.blocks_motion()
                && info.light_filter() == 15
                && !info.has_fluid()
                && floor.block().name != "magma_block"
                && air(feet)
                && air(feet.relative(Direction::Up))
        } else {
            let feet = column(y.floor() as i32);
            super::mining::dry_stone_slab_floor(block(feet)?, y - y.floor())
                && air(feet.relative(Direction::Up))
                && air(feet.offset(0, 2, 0))
        };
        if !supported || !clear_mining_ray([x, y + eye_height(p), z], pos, face, air) {
            return None;
        }
        Some(MiningSample {
            target: pos,
            state: block(pos)?,
            position: p.pos,
            hand: p.inventory.main_hand(),
            on_ground: p.on_ground,
        })
    }

    fn survival_break_action(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        action: PlayerActionKind,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        if action == PlayerActionKind::AbortDestroyBlock {
            let p = &mut self.players[i];
            let matching = p.mining.abort(pos) || p.pickaxe_mining.abort(pos);
            self.players[i].cancel_mining();
            if matching {
                self.resend_block(ctx, i, pos);
            }
            return matching;
        }
        let Some(sample) = self.survival_sample(ctx, i, pos, face) else {
            self.players[i].cancel_mining();
            return false;
        };
        let p = &mut self.players[i];
        let tool_sample = if ctx.config.experimental_pickaxe_mining {
            p.inventory.selected_pickaxe().map(|tool| PickaxeMiningSample {
                target: sample.target,
                state: sample.state,
                position: sample.position,
                tool,
                on_ground: sample.on_ground,
            })
        } else {
            None
        };
        if action == PlayerActionKind::StartDestroyBlock {
            p.cancel_mining();
            let started = if tool_sample.is_some() {
                p.pickaxe_mining.start(ctx.tick, tool_sample)
            } else if ctx.config.experimental_ripe_fruit_harvest && super::mining::ripe_fruit(sample.state) {
                p.mining.start_ripe_fruit(ctx.tick, sample)
            } else if ctx.config.experimental_sea_lantern_harvest && super::mining::sea_lantern(sample.state)
            {
                p.mining.start_sea_lantern(ctx.tick, sample)
            } else if ctx.config.experimental_clay_harvest && super::mining::ordinary_clay(sample.state) {
                p.mining.start_clay(ctx.tick, sample)
            } else if ctx.config.experimental_shroomlight_harvest
                && super::mining::ordinary_shroomlight(sample.state)
            {
                p.mining.start_shroomlight(ctx.tick, sample)
            } else if ctx.config.experimental_sponge_harvest && super::mining::ordinary_sponge(sample.state) {
                p.mining.start_sponge(ctx.tick, sample)
            } else if ctx.config.experimental_glowstone_harvest
                && super::mining::ordinary_glowstone(sample.state)
            {
                p.mining.start_glowstone(ctx.tick, sample)
            } else {
                p.mining.start(ctx.tick, sample)
            };
            p.mining_face = started.then_some(face);
            return started;
        }
        let same_face = p.mining_face == Some(face);
        let finished = same_face && p.mining.finish(ctx.tick, sample);
        let tool_finished = same_face
            .then(|| p.pickaxe_mining.finish(ctx.tick, tool_sample))
            .flatten();
        p.cancel_mining();
        let actor = p.id;
        if let Some(plan) = tool_finished {
            use rand::Rng;

            let Some(id) = ctx.ground_drop_id.and_then(|ids| ids.at(0)) else {
                return false;
            };
            if self.drop_slot_count() >= super::region::GROUND_ITEM_ADMISSION || !self.may_use(pos.chunk()) {
                return false;
            }
            // This static experiment cannot simulate falling items. Do not remove unsupported
            // rock or charge durability if there is no dry, solid block to hold the drop.
            let Some(floor) = self.chunks.block(pos.relative(Direction::Down)) else {
                return false;
            };
            let info = morecore_world::state::StateInfo::of(floor.0);
            if !info.blocks_motion()
                || info.light_filter() != 15
                || info.has_fluid()
                || floor.block().name == "magma_block"
                || self.chunks.block(pos) != Some(plan.state)
                || self.players[i].inventory.selected_pickaxe() != Some(plan.tool)
            {
                return false;
            }
            let drop_pos = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.125,
                f64::from(pos.z) + 0.5,
            ];
            let Some(drop) = plan.ground_drop_for_version(self.players[i].version, |max| {
                rand::thread_rng().gen_range(0..=max)
            }) else {
                return false;
            };
            let Some(entity) = super::ground_item::GroundItem::new(
                id,
                rand::random::<u128>().max(1),
                drop_pos,
                drop,
                ctx.tick,
                ctx.world.min_y(),
                ctx.world.max_y(),
            ) else {
                return false;
            };
            if !self.change_blocks(ctx, &[(plan.target, BlockState::AIR)], Some(actor)) {
                return false;
            }
            // Nothing between preflight and commit can mutate this inventory: the region
            // owns it throughout and change_blocks only changes terrain/tracking.
            let worn = self.players[i].inventory.wear_selected_pickaxe(plan.tool);
            debug_assert!(worn);
            debug_assert_eq!(self.players[i].inventory.main_hand(), plan.tool_after);
            self.add_ground_item(entity);
            let player = &mut self.players[i];
            if ctx.config.experimental_vitals && player.vitals.exhaust_for_mined_block() {
                player.send_vitals();
            }
            return true;
        }
        if !finished {
            return false;
        }
        let loot = if super::mining::plain_harvest_drops(ctx.config, sample.state) {
            let Some(entity) = self.plain_harvest_entity(ctx, pos, sample.state) else {
                return false;
            };
            Some(entity)
        } else {
            None
        };
        if !self.change_blocks(ctx, &[(pos, BlockState::AIR)], Some(actor)) {
            return false;
        }
        let ordinary_harvest = loot.is_some() || super::mining::plain_glass(sample.state);
        if let Some(loot) = loot {
            self.add_ground_item(loot);
        }
        // Correct-tool eligibility does not guarantee an item drop: ordinary
        // glass makes no loot, but still invokes playerDestroy and its cost.
        if ordinary_harvest && ctx.config.experimental_vitals {
            let player = &mut self.players[i];
            if player.vitals.exhaust_for_mined_block() {
                player.send_vitals();
            }
        }
        true
    }

    fn plain_harvest_entity(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<super::ground_item::GroundItem> {
        use rand::Rng;

        let id = ctx.ground_drop_id.and_then(|ids| ids.at(0))?;
        if self.drop_slot_count() >= super::region::GROUND_ITEM_ADMISSION || !self.may_use(pos.chunk()) {
            return None;
        }
        let floor = self.chunks.loaded_terrain_block(pos.relative(Direction::Down))?;
        let info = morecore_world::state::StateInfo::of(floor.0);
        if !info.blocks_motion()
            || info.light_filter() != 15
            || info.has_fluid()
            || floor.block().name == "magma_block"
        {
            return None;
        }
        let mut rng = rand::thread_rng();
        let drop = if super::mining::sea_lantern(state) {
            super::mining::sea_lantern_drop(state, rng.gen_range(2..=3))
        } else if super::mining::ordinary_clay(state) {
            super::mining::clay_drop(state)
        } else if super::mining::ordinary_shroomlight(state) {
            super::mining::shroomlight_drop(state)
        } else if super::mining::ordinary_sponge(state) {
            super::mining::sponge_drop(state)
        } else if super::mining::ordinary_glowstone(state) {
            super::mining::glowstone_drop(state, rng.gen_range(2..=4))
        } else {
            super::mining::ripe_fruit_drop(state, rng.gen_range(3..=7))
        }?;
        super::ground_item::GroundItem::new(
            id,
            rand::random::<u128>().max(1),
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.125,
                f64::from(pos.z) + 0.5,
            ],
            drop,
            ctx.tick,
            ctx.world.min_y(),
            ctx.world.max_y(),
        )
    }

    pub(super) fn validate_survival_mining(&mut self, ctx: &Shared<'_>) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let tool_target = p.pickaxe_mining.target();
            let Some(pos) = tool_target.or_else(|| p.mining.target()) else {
                continue;
            };
            let sample = p
                .mining_face
                .and_then(|face| self.survival_sample(ctx, i, pos, face));
            let valid = if tool_target.is_some() {
                let tool_sample = sample.and_then(|sample| {
                    let tool = p.inventory.selected_pickaxe()?;
                    Some(PickaxeMiningSample {
                        target: sample.target,
                        state: sample.state,
                        position: sample.position,
                        tool,
                        on_ground: sample.on_ground,
                    })
                });
                self.players[i].pickaxe_mining.validate(ctx.tick, tool_sample)
            } else {
                sample.is_some_and(|sample| self.players[i].mining.validate(ctx.tick, sample))
            };
            if !valid {
                self.players[i].cancel_mining();
                self.resend_block(ctx, i, pos);
            }
        }
    }

    /// A creative player breaks a block (and the other half of doors, beds, tall plants).
    fn destroy_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        let state = self.block(pos, ctx).unwrap_or(BlockState::AIR);
        let p = &self.players[i];
        if cannot_break_in_creative(p.inventory.main_hand()) {
            return false;
        }
        if block::is_admin_block(state) && p.op_level < 2 {
            self.resend_block(ctx, i, pos);
            return false;
        }
        if state.is_air() {
            return true;
        }
        let mut changes = vec![(pos, block::remains_of(state))];
        let mut blocks = self.blocks(ctx);
        if let Some(other) = block::other_part(&mut blocks, pos, state) {
            changes.push((other, block::remains_of(blocks.block(other))));
        }
        if blocks.missing {
            self.resend_block(ctx, i, pos);
            return false;
        }
        if ctx.config.multiworld
            && ctx.world.dimension != Dimension::End
            && matches!(state.block().name, "obsidian" | "nether_portal")
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            let Some(interior) = block::nether_frame::collapse(pos, state, |test| {
                if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&test.y) {
                    return Some(BlockState::AIR);
                }
                if !self.may_use(test.chunk()) {
                    return None;
                }
                self.chunks.block(test)
            }) else {
                self.resend_block(ctx, i, pos);
                return false;
            };
            for test in interior {
                if !(min_y..=max_y).contains(&test.y) || !self.may_build_at(ctx, i, test) {
                    self.resend_block(ctx, i, pos);
                    return false;
                }
                changes.push((test, BlockState::AIR));
            }
        }
        if ctx.config.experimental_seagrass_support {
            let limits = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(1).filter(|y| (limits.0..=limits.1).contains(y)) {
                let upper = BlockPos::new(pos.x, y, pos.z);
                if self.may_use(pos.chunk())
                    && self.may_build_at(ctx, i, upper)
                    && !changes.iter().any(|&(p, _)| p == upper)
                    && let Some(water) = block::seagrass_support::after_floor_break(
                        self.chunks.loaded_terrain_block(upper),
                        self.chunks.loaded_terrain_block(pos),
                        changes[0].1,
                    )
                {
                    changes.push((upper, water));
                } else if self.may_use(pos.chunk())
                    && let Some(lower) = self
                        .chunks
                        .loaded_terrain_block(upper)
                        .filter(|s| s.block().name == "tall_seagrass")
                    && let Some(above_y) = y.checked_add(1).filter(|y| (limits.0..=limits.1).contains(y))
                {
                    let top = BlockPos::new(pos.x, above_y, pos.z);
                    if [upper, top].into_iter().all(|target| {
                        self.may_build_at(ctx, i, target)
                            && !changes.iter().any(|&(located, _)| located == target)
                    }) && let Some(water) = block::seagrass_support::tall_after_floor_break(
                        lower,
                        self.chunks.loaded_terrain_block(top),
                        self.chunks.loaded_terrain_block(pos),
                        changes[0].1,
                    ) {
                        changes.extend([(upper, water), (top, water)]);
                    }
                }
            }
        }
        if ctx.config.experimental_bamboo_sapling_support && self.may_use(pos.chunk()) {
            let limits = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(1).filter(|y| (limits.0..=limits.1).contains(y)) {
                let upper = BlockPos::new(pos.x, y, pos.z);
                let top = upper.relative(Direction::Up);
                let crown = if top.y > ctx.world.max_y() {
                    Some(BlockState::AIR)
                } else {
                    self.chunks.loaded_terrain_block(top)
                };
                if self.may_build_at(ctx, i, upper)
                    && !changes.iter().any(|&(p, _)| p == upper)
                    && block::crop_soil::bamboo_sapling_loses_floor(
                        self.chunks.loaded_terrain_block(upper),
                        crown,
                        self.chunks.loaded_terrain_block(pos),
                        changes[0].1,
                    )
                {
                    changes.push((upper, BlockState::AIR));
                } else if [upper, top]
                    .into_iter()
                    .all(|cell| self.may_build_at(ctx, i, cell) && !changes.iter().any(|&(p, _)| p == cell))
                {
                    let above_top = top.relative(Direction::Up);
                    let canopy = if above_top.y > ctx.world.max_y() {
                        Some(BlockState::AIR)
                    } else {
                        self.chunks.loaded_terrain_block(above_top)
                    };
                    if block::crop_soil::first_bamboo_stalk_loses_floor(
                        self.chunks.loaded_terrain_block(upper),
                        crown,
                        canopy,
                        self.chunks.loaded_terrain_block(pos),
                        changes[0].1,
                    ) {
                        changes.extend([(upper, BlockState::AIR), (top, BlockState::AIR)]);
                    }
                }
            }
        }
        if ctx.config.experimental_mushroom_special_floor
            && changes[0].1.is_air()
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(1).filter(|y| (min_y..=max_y).contains(y)) {
                let above = BlockPos::new(pos.x, y, pos.z);
                if self.may_build_at(ctx, i, above)
                    && !changes.iter().any(|&(p, _)| p == above)
                    && block::crop_soil::mushroom_loses_special_floor(
                        self.chunks.loaded_terrain_block(above),
                        self.chunks.loaded_terrain_block(pos),
                        changes[0].1,
                    )
                {
                    changes.push((above, BlockState::AIR));
                }
            }
        }
        if ctx.config.experimental_soul_fire_ignition
            && changes[0].1.is_air()
            && block::soul_fire::supports(state)
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(1).filter(|y| (min_y..=max_y).contains(y)) {
                let above = BlockPos::new(pos.x, y, pos.z);
                if self.may_build_at(ctx, i, above)
                    && !changes.iter().any(|&(p, _)| p == above)
                    && self
                        .chunks
                        .loaded_terrain_block(above)
                        .is_some_and(|s| s.block().name == "soul_fire")
                {
                    changes.push((above, BlockState::AIR));
                }
            }
        }
        if ctx.config.experimental_nether_vine_tip_reform
            && changes[0].1.is_air()
            && self.may_use(pos.chunk())
        {
            use rand::Rng;
            let out = match state.block().name {
                "twisting_vines" => Some(Direction::Up),
                "weeping_vines" => Some(Direction::Down),
                _ => None,
            };
            if let Some(out) = out {
                let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
                let body = pos.relative(out.opposite());
                let root = body.relative(out.opposite());
                if (min_y..=max_y).contains(&body.y)
                    && (min_y..=max_y).contains(&root.y)
                    && self.may_build_at(ctx, i, body)
                    && !changes.iter().any(|&(p, _)| p == body)
                    && let Some(tip) = block::nether_vine_tip::reform_tip(
                        state,
                        self.chunks.loaded_terrain_block(body),
                        self.chunks.loaded_terrain_block(root),
                        out,
                        rand::thread_rng().gen_range(0..25),
                    )
                {
                    changes.push((body, tip));
                }
            }
        }
        if ctx.config.experimental_nether_vine_short_chain
            && changes[0].1.is_air()
            && block::nether_vine_tip::known_substrate(state)
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            for out in [Direction::Up, Direction::Down] {
                let [_, dy, _] = out.normal();
                let cell = |offset| {
                    let y = pos.y.checked_add(offset * dy)?;
                    (min_y..=max_y)
                        .contains(&y)
                        .then_some(BlockPos::new(pos.x, y, pos.z))
                };
                let Some(len) = block::nether_vine_tip::short_chain_len(state, out, |offset| {
                    self.chunks.loaded_terrain_block(cell(offset)?)
                }) else {
                    continue;
                };
                let cells = (1..=len).filter_map(cell);
                if cells.clone().count() == len as usize
                    && cells.clone().all(|cell| {
                        self.may_build_at(ctx, i, cell) && !changes.iter().any(|&(p, _)| p == cell)
                    })
                {
                    changes.extend(cells.map(|cell| (cell, BlockState::AIR)));
                }
            }
        }
        if ctx.config.experimental_nether_vine_tip_support
            && changes[0].1.is_air()
            && block::nether_vine_tip::known_substrate(state)
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            for dir in [Direction::Up, Direction::Down] {
                let [_, dy, _] = dir.normal();
                let Some(end) = pos.y.checked_add(2 * dy).filter(|y| (min_y..=max_y).contains(y)) else {
                    continue;
                };
                let tip = BlockPos::new(pos.x, end - dy, pos.z);
                let beyond = BlockPos::new(pos.x, end, pos.z);
                if self.may_build_at(ctx, i, tip)
                    && !changes.iter().any(|&(p, _)| p == tip)
                    && block::nether_vine_tip::falls(
                        state,
                        self.chunks.loaded_terrain_block(tip),
                        self.chunks.loaded_terrain_block(beyond),
                        dir,
                    )
                {
                    changes.push((tip, BlockState::AIR));
                }
            }
        }
        if ctx.config.experimental_dead_bush_soil
            && changes[0].1.is_air()
            && block::crop_soil::dead_bush_known_soil(state) == Some(true)
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(1).filter(|y| (min_y..=max_y).contains(y)) {
                let above = BlockPos::new(pos.x, y, pos.z);
                if self.may_build_at(ctx, i, above)
                    && !changes.iter().any(|&(p, _)| p == above)
                    && self
                        .chunks
                        .loaded_terrain_block(above)
                        .is_some_and(|p| p.block().name == "dead_bush")
                {
                    changes.push((above, BlockState::AIR));
                }
            }
        }
        if changes[0].1.is_air()
            && ((ctx.config.experimental_powered_button_support
                && matches!(state.block().name, "stone" | "stone_slab"))
                || (ctx.config.experimental_powered_lever_support && state.block().name == "stone"))
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            for face in Direction::ALL {
                let mount = pos.relative(face);
                if mount.chunk() == pos.chunk()
                    && (min_y..=max_y).contains(&mount.y)
                    && self.may_build_at(ctx, i, mount)
                    && !changes.iter().any(|&(p, _)| p == mount)
                    && self.chunks.loaded_terrain_block(mount).is_some_and(|switch| {
                        (ctx.config.experimental_powered_button_support
                            && block::powered_button_uses_known_face(switch, state, face))
                            || (ctx.config.experimental_powered_lever_support
                                && block::powered_lever_uses_stone_face(switch, state, face))
                    })
                {
                    changes.push((mount, BlockState::AIR));
                }
            }
        }
        if ctx.config.experimental_wet_ladder_support
            && changes[0].1.is_air()
            && block::known_wet_ladder_support(state)
            && self.may_use(pos.chunk())
        {
            for face in [
                Direction::North,
                Direction::South,
                Direction::West,
                Direction::East,
            ] {
                let mount = pos.relative(face);
                if mount.chunk() == pos.chunk()
                    && self.may_build_at(ctx, i, mount)
                    && !changes.iter().any(|&(p, _)| p == mount)
                    && let Some(water) = self
                        .chunks
                        .loaded_terrain_block(mount)
                        .and_then(|ladder| block::wet_ladder_after_support_loss(ladder, state, face))
                {
                    changes.push((mount, water));
                }
            }
        }
        if ctx.config.experimental_wet_standing_sign_support
            && changes[0].1.is_air()
            && (state.block().name == "stone" || block::known_wet_sign_slab_floor(state))
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            for face in [
                Direction::Up,
                Direction::Down,
                Direction::North,
                Direction::South,
                Direction::East,
                Direction::West,
            ] {
                let mount = pos.relative(face);
                if (min_y..=max_y).contains(&mount.y)
                    && mount.chunk() == pos.chunk()
                    && self.may_build_at(ctx, i, mount)
                    && !changes.iter().any(|&(p, _)| p == mount)
                    && let Some(water) = self.chunks.loaded_terrain_block(mount).and_then(|sign| {
                        block::wet_sign_after_stone_loss(sign, state, face).or_else(|| {
                            block::wet_wall_hanging_sign_after_stone_loss(
                                sign,
                                state,
                                || {
                                    let opposite = mount.relative(face);
                                    if opposite.chunk() != pos.chunk() {
                                        return None;
                                    }
                                    self.chunks.loaded_terrain_block(opposite)
                                },
                                face,
                            )
                        })
                    })
                {
                    changes.push((mount, water));
                }
            }
        }
        if ctx.config.experimental_wet_lantern_support && changes[0].1.is_air() && self.may_use(pos.chunk()) {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            for face in [Direction::Up, Direction::Down] {
                let [_, dy, _] = face.normal();
                let Some(y) = pos.y.checked_add(dy).filter(|y| (min_y..=max_y).contains(y)) else {
                    continue;
                };
                let mount = BlockPos::new(pos.x, y, pos.z);
                if self.may_build_at(ctx, i, mount)
                    && !changes.iter().any(|&(p, _)| p == mount)
                    && let Some(water) = self
                        .chunks
                        .loaded_terrain_block(mount)
                        .and_then(|lantern| block::wet_lantern_after_support_loss(lantern, state, face))
                {
                    changes.push((mount, water));
                }
            }
        }
        if ctx.config.experimental_wet_sea_pickle_support
            && changes[0].1.is_air()
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(1).filter(|y| (min_y..=max_y).contains(y)) {
                let top = BlockPos::new(pos.x, y, pos.z);
                if self.may_build_at(ctx, i, top)
                    && !changes.iter().any(|&(p, _)| p == top)
                    && let Some(water) = self
                        .chunks
                        .loaded_terrain_block(top)
                        .and_then(|pickle| block::sea_pickle_after_wet_support_loss(pickle, state))
                {
                    changes.push((top, water));
                }
            }
        }
        if ctx.config.experimental_door_floor_loss
            && changes[0].1.is_air()
            && block::door_use::known_door_floor(state)
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(y) = pos.y.checked_add(2).filter(|y| (min_y..=max_y).contains(y)) {
                let lower = BlockPos::new(pos.x, y - 1, pos.z);
                let upper = BlockPos::new(pos.x, y, pos.z);
                if block::door_use::door_loses_known_floor(
                    state,
                    self.chunks.loaded_terrain_block(lower),
                    self.chunks.loaded_terrain_block(upper),
                ) && [lower, upper].into_iter().all(|target| {
                    self.may_build_at(ctx, i, target)
                        && !changes.iter().any(|&(located, _)| located == target)
                }) {
                    changes.extend([(lower, BlockState::AIR), (upper, BlockState::AIR)]);
                }
            }
        }
        if ctx.config.experimental_tall_flower_soil && changes[0].1.is_air() && self.may_use(pos.chunk()) {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(top_y) = pos.y.checked_add(2).filter(|y| (min_y..=max_y).contains(y)) {
                let lower = BlockPos::new(pos.x, top_y - 1, pos.z);
                let upper = BlockPos::new(pos.x, top_y, pos.z);
                if self
                    .chunks
                    .loaded_terrain_block(pos)
                    .is_some_and(block::crop_soil::tall_flower_floor)
                    && block::crop_soil::matching_tall_land_plant_pair(
                        self.chunks.loaded_terrain_block(lower),
                        self.chunks.loaded_terrain_block(upper),
                    )
                    && [lower, upper].into_iter().all(|target| {
                        self.may_build_at(ctx, i, target)
                            && !changes.iter().any(|&(located, _)| located == target)
                    })
                {
                    changes.extend([(lower, BlockState::AIR), (upper, BlockState::AIR)]);
                }
            }
        }
        if ctx.config.experimental_chorus_flower_support && changes[0].1.is_air() {
            self.append_chorus_flower_support_loss(ctx, i, pos, &mut changes);
        }
        if (ctx.config.experimental_single_soul_bubble || ctx.config.experimental_single_magma_bubble)
            && changes[0].1.is_air()
            && self.may_use(pos.chunk())
        {
            let (min_y, max_y) = self.build_limits(ctx, &self.players[i]);
            if let Some(top_y) = pos.y.checked_add(2).filter(|y| (min_y..=max_y).contains(y)) {
                let bubble = BlockPos::new(pos.x, top_y - 1, pos.z);
                let top = BlockPos::new(pos.x, top_y, pos.z);
                if self.may_build_at(ctx, i, bubble)
                    && !changes.iter().any(|&(p, _)| p == bubble)
                    && let Some(source) = block::soul_bubble::restore_source(
                        Self::single_bubbles(ctx),
                        self.chunks.loaded_terrain_block(pos),
                        self.chunks.loaded_terrain_block(bubble),
                        self.chunks.loaded_terrain_block(top),
                    )
                {
                    changes.push((bubble, source));
                }
            }
        }
        if ctx.config.experimental_lily_pad_ice
            && block::lily_pad::accepted_surface(state, true)
            && !block::lily_pad::accepted_surface(state, false)
        {
            self.append_creative_pad_support_loss(ctx, i, &mut changes);
        }
        self.append_creative_attachment_updates(ctx, i, &mut changes);
        self.append_creative_crop_removals(ctx, i, &mut changes, false);
        let actor = self.players[i].id;
        if !self.change_blocks(ctx, &changes, Some(actor)) {
            for &(test, _) in &changes {
                self.resend_block(ctx, i, test);
            }
            return false;
        }
        true
    }

    fn append_chorus_flower_support_loss(
        &self,
        ctx: &Shared<'_>,
        player: usize,
        edited: BlockPos,
        changes: &mut Vec<(BlockPos, BlockState)>,
    ) {
        use block::chorus_flower::{SIDES, flower, known_support, supported};

        if !self.may_use(edited.chunk())
            || !self
                .chunks
                .loaded_terrain_block(edited)
                .is_some_and(known_support)
        {
            return;
        }
        let loaded = |p: BlockPos| {
            (p.chunk() == edited.chunk() && (ctx.world.min_y()..=ctx.world.max_y()).contains(&p.y))
                .then(|| self.chunks.loaded_terrain_block(p))
                .flatten()
        };
        for face in std::iter::once(Direction::Up).chain(SIDES) {
            let at = edited.relative(face);
            if loaded(at).is_some_and(flower)
                && self.may_build_at(ctx, player, at)
                && !changes.iter().any(|&(p, _)| p == at)
                && supported(at, loaded) == Some(true)
                && supported(at, |p| {
                    if p == edited {
                        Some(BlockState::AIR)
                    } else {
                        loaded(p)
                    }
                }) == Some(false)
            {
                changes.push((at, BlockState::AIR));
            }
        }
    }

    /// One-hop adjustment of known attachments on direct support breaks in Creative.
    fn append_creative_attachment_updates(
        &self,
        ctx: &Shared<'_>,
        player: usize,
        changes: &mut Vec<(BlockPos, BlockState)>,
    ) {
        const MAX_DIRECT_EDITS: usize = 32;
        let original_len = changes.len();
        if !ctx.config.experimental_neighbor_connections
            || self.players[player].game_mode != GameMode::Creative
            || original_len > MAX_DIRECT_EDITS
        {
            return;
        }
        let (min_y, max_y) = self.build_limits(ctx, &self.players[player]);
        for i in 0..original_len {
            let (support, after) = changes[i];
            if !after.is_air() || !self.may_use(support.chunk()) {
                continue;
            }
            let Some(before) = self.chunks.loaded_terrain_block(support) else {
                continue;
            };
            if ctx.config.experimental_vine_ceiling_loss
                && original_len == 1
                && let Some(y) = support.y.checked_sub(1).filter(|y| *y >= min_y)
            {
                let hanging = BlockPos::new(support.x, y, support.z);
                if self.may_build_at(ctx, player, hanging)
                    && let Some(vine) = self.chunks.loaded_terrain_block(hanging)
                    && let Some(next) = block::dry_vine_after_ceiling_loss(vine, before, |side| {
                        let backing = hanging.relative(side);
                        (backing.chunk() == hanging.chunk())
                            .then(|| self.chunks.loaded_terrain_block(backing))
                            .flatten()
                    })
                {
                    changes.push((hanging, next));
                }
            }
            // The entirely known two-cell case is small enough to retire
            // together; no recursive check or assumption about a longer stack.
            if block::known_closed_snow_floor(before)
                && let Some(lower_y) = support.y.checked_add(1)
                && let Some(upper_y) = support.y.checked_add(2).filter(|&y| y <= max_y)
            {
                let lower = BlockPos::new(support.x, lower_y, support.z);
                let upper = BlockPos::new(support.x, upper_y, support.z);
                if let (Some(a), Some(b)) = (
                    self.chunks.loaded_terrain_block(lower),
                    self.chunks.loaded_terrain_block(upper),
                ) && a.block().name == "snow"
                    && b.block().name == "snow"
                {
                    let cap = support.y.checked_add(3).and_then(|y| {
                        if y > max_y {
                            Some(BlockState::AIR)
                        } else {
                            self.chunks
                                .loaded_terrain_block(BlockPos::new(support.x, y, support.z))
                        }
                    });
                    if block::closed_snow_column_uses_floor(before, a, b, cap)
                        && [lower, upper].into_iter().all(|cell| {
                            self.may_build_at(ctx, player, cell)
                                && !changes.iter().any(|&(changed, _)| changed == cell)
                        })
                    {
                        changes.extend([(lower, BlockState::AIR), (upper, BlockState::AIR)]);
                    }
                }
            }
            // Pale moss updates only complete short strands of known cells.
            if let Some(y) = support.y.checked_add(1).filter(|y| *y <= max_y) {
                let pos = BlockPos::new(support.x, y, support.z);
                if let Some(upper) = self.chunks.loaded_terrain_block(pos) {
                    if let Some(tip) = block::pale_moss_tip_after_break(upper, before) {
                        if !changes.iter().any(|&(p, _)| p == pos) && self.may_build_at(ctx, player, pos) {
                            changes.push((pos, tip));
                        }
                    }
                }
            }
            if let Some(len) = block::pale_moss_column_below_break(before, |depth| {
                let y = support.y.checked_sub(depth)?;
                if y < min_y {
                    return Some(BlockState::AIR);
                }
                let pos = BlockPos::new(support.x, y, support.z);
                if changes.iter().any(|&(p, _)| p == pos) || !self.may_build_at(ctx, player, pos) {
                    return None;
                }
                self.chunks.loaded_terrain_block(pos)
            }) {
                changes.extend((1..=len as i32).map(|d| {
                    (
                        BlockPos::new(support.x, support.y - d, support.z),
                        BlockState::AIR,
                    )
                }));
            }
            // Merge multiple backing removals into the same staged face state,
            // without altering a primary edit or reading unavailable terrain.
            for face in Direction::ALL {
                let [dx, dy, dz] = face.normal();
                let (Some(x), Some(y), Some(z)) = (
                    support.x.checked_add(dx),
                    support.y.checked_add(dy).filter(|y| (min_y..=max_y).contains(y)),
                    support.z.checked_add(dz),
                ) else {
                    continue;
                };
                let pos = BlockPos::new(x, y, z);
                if !block::known_full_attachment_face(before, face)
                    || !self.may_use(pos.chunk())
                    || !self.may_build_at(ctx, player, pos)
                {
                    continue;
                }
                let pending = changes.iter().position(|&(changed, _)| changed == pos);
                if pending.is_some_and(|j| j < original_len) {
                    continue;
                }
                let attachment = pending
                    .map(|j| changes[j].1)
                    .or_else(|| self.chunks.loaded_terrain_block(pos));
                if let Some(next) =
                    attachment.and_then(|state| block::multiface_after_support_loss(state, before, face))
                {
                    if let Some(j) = pending {
                        changes[j].1 = next;
                    } else {
                        changes.push((pos, next));
                    }
                }
            }
            for (dy, face) in [(1, Direction::Up), (-1, Direction::Down)] {
                let Some(y) = support.y.checked_add(dy).filter(|y| (min_y..=max_y).contains(y)) else {
                    continue;
                };
                let pos = BlockPos::new(support.x, y, support.z);
                if let Some(attachment) = self.chunks.loaded_terrain_block(pos) {
                    let dripstone_cap = || {
                        let above_y = pos.y.checked_add(1)?;
                        if above_y > max_y {
                            return Some(BlockState::AIR);
                        }
                        let above = BlockPos::new(pos.x, above_y, pos.z);
                        changes[..original_len]
                            .iter()
                            .find(|&&(changed, _)| changed == above)
                            .map(|&(_, state)| state)
                            .or_else(|| self.chunks.loaded_terrain_block(above))
                    };
                    let rail_neighbor = |side: Direction, dy: i32| {
                        let [dx, _, dz] = side.normal();
                        let y = pos.y.checked_add(dy)?;
                        // Outside build height no rail can exist. In-bounds unknown or unowned
                        // terrain is not evidence that the track is isolated.
                        if !(min_y..=max_y).contains(&y) {
                            return Some(BlockState::AIR);
                        }
                        let neighbor = BlockPos::new(pos.x.checked_add(dx)?, y, pos.z.checked_add(dz)?);
                        if !self.may_use(neighbor.chunk()) {
                            return None;
                        }
                        self.chunks.loaded_terrain_block(neighbor)
                    };
                    let topper = pos.relative(Direction::Up);
                    if face == Direction::Up
                        && before.is_valid()
                        && !before.is_air()
                        && attachment.is_valid()
                        && attachment.block().name == "pale_moss_carpet"
                        && dripstone_cap().is_some_and(|top| block::pale_moss_topper_pair(attachment, top))
                        && !changes.iter().any(|&(p, _)| p == pos || p == topper)
                        && self.may_build_at(ctx, player, pos)
                        && self.may_build_at(ctx, player, topper)
                    {
                        changes.extend([(pos, BlockState::AIR), (topper, BlockState::AIR)]);
                        continue;
                    }
                    if (block::dry_lantern_uses_support(attachment, before, face)
                        || block::dry_floor_candle_uses_support(attachment, before, face)
                        || block::standing_torch_uses_support(attachment, before, face)
                        || (ctx.config.experimental_redstone_torches
                            && block::torch_state::loses_stone_backing(attachment, before, face))
                        || block::dry_standing_sign_uses_support(attachment, before, face)
                        || block::wool_carpet_uses_support(attachment, before, face)
                        || block::moss_carpet_uses_support(attachment, before, face)
                        || block::plain_pale_carpet_uses_floor(attachment, before, face)
                        || block::low_pale_carpet_uses_floor(attachment, before, face, dripstone_cap)
                        || (face == Direction::Up && block::pale_moss_topper_pair(before, attachment))
                        || block::vertical_bell_uses_support(attachment, before, face)
                        || block::cake_uses_known_floor(attachment, before, face)
                        || block::diode_uses_stone_floor(attachment, before, face)
                        || block::dust_uses_known_floor(attachment, before, face)
                        || block::banner_uses_stone_support(attachment, before, face)
                        || block::dry_sea_pickle_uses_support(attachment, before, face)
                        || block::spore_blossom_uses_ceiling(attachment, before, face)
                        || block::isolated_stalagmite_uses_floor(attachment, before, face, dripstone_cap)
                        || block::isolated_stalactite_uses_ceiling(attachment, before, face, || {
                            let below_y = pos.y.checked_sub(1)?;
                            if below_y < min_y {
                                return Some(BlockState::AIR);
                            }
                            let below = BlockPos::new(pos.x, below_y, pos.z);
                            changes[..original_len]
                                .iter()
                                .find(|&&(changed, _)| changed == below)
                                .map(|&(_, state)| state)
                                .or_else(|| self.chunks.loaded_terrain_block(below))
                        })
                        || block::isolated_snow_uses_floor(attachment, before, face, || {
                            let above_y = pos.y.checked_add(1)?;
                            if above_y > max_y {
                                return Some(BlockState::AIR);
                            }
                            let above = BlockPos::new(pos.x, above_y, pos.z);
                            changes[..original_len]
                                .iter()
                                .find(|&&(changed, _)| changed == above)
                                .map(|&(_, state)| state)
                                .or_else(|| self.chunks.loaded_terrain_block(above))
                        })
                        || block::isolated_rail_uses_floor(
                            attachment,
                            before,
                            face,
                            ctx.config.experimental_direct_powered_rails,
                            rail_neighbor,
                        )
                        || block::pressure_plate_uses_support(attachment, before, face)
                        || ((block::inactive_switch_uses_face(attachment, face)
                            || block::dry_amethyst_uses_face(attachment, face))
                            && block::known_full_attachment_face(before, face)))
                        && !changes.iter().any(|&(changed, _)| changed == pos)
                        && self.may_build_at(ctx, player, pos)
                    {
                        changes.push((pos, BlockState::AIR));
                    } else if let Some(replacement) =
                        block::wet_amethyst_after_full_face_loss(attachment, before, face)
                            .or_else(|| block::wet_floor_candle_after_support_loss(attachment, before, face))
                            .or_else(|| {
                                block::coral_decay::floor_coral_after_support_loss(attachment, before, face)
                            })
                            .or_else(|| {
                                block::wet_stalagmite_after_floor_loss(
                                    attachment,
                                    before,
                                    face,
                                    dripstone_cap,
                                )
                            })
                            .or_else(|| {
                                block::wet_rail_after_floor_loss(attachment, before, face, rail_neighbor)
                            })
                        && !changes.iter().any(|&(changed, _)| changed == pos)
                        && self.may_build_at(ctx, player, pos)
                    {
                        changes.push((pos, replacement));
                    }
                }
            }
            for face in [
                Direction::North,
                Direction::South,
                Direction::East,
                Direction::West,
            ] {
                let full_backing = block::known_full_attachment_face(before, face);
                if !full_backing && !block::wall_hanging_sign_end(before, face) {
                    continue;
                }
                let [dx, _, dz] = face.normal();
                let (Some(x), Some(z)) = (support.x.checked_add(dx), support.z.checked_add(dz)) else {
                    continue;
                };
                let pos = BlockPos::new(x, support.y, z);
                if !self.may_use(pos.chunk()) || changes.iter().any(|&(changed, _)| changed == pos) {
                    continue;
                }
                let Some(attachment) = self.chunks.loaded_terrain_block(pos) else {
                    continue;
                };
                let replacement = if block::wall_hanging_sign_end(attachment, face) {
                    let other = x.checked_add(dx).zip(z.checked_add(dz)).and_then(|(x, z)| {
                        let backing = BlockPos::new(x, pos.y, z);
                        if !self.may_use(backing.chunk()) {
                            return None;
                        }
                        changes[..original_len]
                            .iter()
                            .find(|&&(changed, _)| changed == backing)
                            .map(|&(_, state)| state)
                            .or_else(|| self.chunks.loaded_terrain_block(backing))
                    });
                    other
                        .filter(|&state| {
                            block::isolated_wall_hanging_sign_loses_support(attachment, before, state, face)
                        })
                        .map(|_| BlockState::AIR)
                } else if !full_backing {
                    None
                } else if let Some(water) = block::wet_amethyst_after_full_face_loss(attachment, before, face)
                {
                    Some(water)
                } else if let Some(replacement) =
                    block::coral_decay::wall_coral_after_support_loss(attachment, before, face)
                {
                    Some(replacement)
                } else if block::wall_torch_uses_face(attachment, face)
                    || (ctx.config.experimental_redstone_torches
                        && block::torch_state::loses_stone_backing(attachment, before, face))
                    || block::dry_ladder_uses_face(attachment, face)
                    || block::banner_uses_stone_support(attachment, before, face)
                    || block::dry_wall_sign_uses_face(attachment, face)
                    || block::isolated_tripwire_hook_uses_face(attachment, face)
                    || block::dry_amethyst_uses_face(attachment, face)
                    || block::single_wall_bell_uses_support(attachment, before, face)
                    || block::inactive_switch_uses_face(attachment, face)
                {
                    Some(BlockState::AIR)
                } else if (ctx.config.experimental_vine_support_loss
                    || ctx.config.experimental_vine_ceiling_loss)
                    && attachment.block().name == "vine"
                    && pos.chunk() == support.chunk()
                {
                    if ctx.config.experimental_vine_ceiling_loss
                        && original_len == 1
                        && attachment.get("up") == Some("true")
                    {
                        let ceiling =
                            pos.y.checked_add(1).filter(|&y| y <= max_y).and_then(|y| {
                                self.chunks.loaded_terrain_block(BlockPos::new(pos.x, y, pos.z))
                            });
                        block::dry_capped_vine_after_side_loss(attachment, before, ceiling, face)
                    } else if ctx.config.experimental_vine_support_loss {
                        block::dry_vine_after_support_loss(
                            attachment,
                            before,
                            self.chunks.loaded_terrain_block(pos.relative(Direction::Up)),
                            face,
                        )
                    } else {
                        None
                    }
                } else if attachment.block().name == "bell"
                    && attachment.get("attachment") == Some("double_wall")
                {
                    let remaining = x.checked_add(dx).zip(z.checked_add(dz)).and_then(|(x, z)| {
                        let backing = BlockPos::new(x, pos.y, z);
                        if !self.may_use(backing.chunk())
                            || changes[..original_len]
                                .iter()
                                .any(|&(changed, _)| changed == backing)
                        {
                            return None;
                        }
                        self.chunks.loaded_terrain_block(backing)
                    });
                    remaining.and_then(|backing| {
                        block::double_wall_bell_after_support_loss(attachment, before, backing, face)
                    })
                } else {
                    None
                };
                if let Some(state) = replacement.filter(|_| self.may_build_at(ctx, player, pos)) {
                    changes.push((pos, state));
                }
            }
        }
    }

    /// One-hop, same-transaction bell adjustment on known full-side placement.
    fn append_creative_wall_bell_support_gain(
        &self,
        ctx: &Shared<'_>,
        player: usize,
        changes: &mut Vec<(BlockPos, BlockState)>,
    ) {
        if !ctx.config.experimental_neighbor_connections
            || self.players[player].game_mode != GameMode::Creative
            || changes.len() != 1
        {
            return;
        }
        let (support, after) = changes[0];
        if !matches!(after.block().name, "stone" | "stone_slab") || !self.may_use(support.chunk()) {
            return;
        }
        for face in [
            Direction::North,
            Direction::South,
            Direction::East,
            Direction::West,
        ] {
            if !block::known_full_attachment_face(after, face) {
                continue;
            }
            let pos = support.relative(face);
            if !self.may_use(pos.chunk()) || !self.may_build_at(ctx, player, pos) {
                continue;
            }
            let Some(bell) = self.chunks.loaded_terrain_block(pos) else {
                continue;
            };
            if bell.block().name != "bell"
                || bell.get("attachment") != Some("single_wall")
                || bell.get("facing") != Some(face.name())
            {
                continue;
            }
            let backing = pos.relative(face);
            if !self.may_use(backing.chunk()) {
                continue;
            }
            let Some(existing) = self.chunks.loaded_terrain_block(backing) else {
                continue;
            };
            if let Some(adjusted) = block::single_wall_bell_after_support_gain(bell, after, existing, face) {
                changes.push((pos, adjusted));
            }
        }
    }

    /// One-hop only, for authoritative creative edits to loaded, supported
    /// plants. No survival item loss, growth, drops or generated neighbor loads.
    fn append_creative_crop_removals(
        &self,
        ctx: &Shared<'_>,
        player: usize,
        changes: &mut Vec<(BlockPos, BlockState)>,
        sponge_drain: bool,
    ) {
        const MAX_DIRECT_EDITS: usize = 32;
        let original_len = changes.len();
        if !ctx.config.experimental_crop_soil
            || self.players[player].game_mode != GameMode::Creative
            || original_len > MAX_DIRECT_EDITS
        {
            return;
        }
        let (min_y, max_y) = self.build_limits(ctx, &self.players[player]);
        for i in 0..original_len {
            let (support, after) = changes[i];
            if !self.may_use(support.chunk()) {
                continue;
            }
            let Some(before) = self.chunks.block(support).filter(|old| *old != after) else {
                continue;
            };
            if let Some(y) = support.y.checked_add(1).filter(|y| (min_y..=max_y).contains(y)) {
                let above = BlockPos::new(support.x, y, support.z);
                if let Some(plant) = self.chunks.loaded_terrain_block(above) {
                    let lost_soil = block::crop_soil::supports(plant, before) == Some(true)
                        && block::crop_soil::supports(plant, after) == Some(false);
                    let bloom = above.relative(Direction::Up);
                    let flowering = plant.is_valid()
                        && plant.block().name == "cactus"
                        && self.chunks.loaded_terrain_block(bloom).is_some_and(|flower| {
                            block::crop_soil::flowering_cactus_loses_sand(plant, flower, before, after)
                        });
                    if flowering {
                        if [above, bloom].into_iter().all(|cell| {
                            (min_y..=max_y).contains(&cell.y)
                                && !changes.iter().any(|&(pos, _)| pos == cell)
                                && self.may_build_at(ctx, player, cell)
                        }) {
                            changes.extend([(above, BlockState::AIR), (bloom, BlockState::AIR)]);
                        }
                    } else if (lost_soil
                        || block::cactus_loses_substrate(plant, before, after)
                        || block::crop_soil::cactus_flower_loses_cactus(plant, before, after))
                        && !changes.iter().any(|&(pos, _)| pos == above)
                        && self.may_build_at(ctx, player, above)
                    {
                        changes.push((above, BlockState::AIR));
                    }
                }
            }
            if before.is_air()
                && matches!(after.block().name, "stone" | "stone_slab")
                && (min_y..=max_y).contains(&support.y)
            {
                for outward in [
                    Direction::North,
                    Direction::South,
                    Direction::East,
                    Direction::West,
                ] {
                    let neighbor = support.relative(outward);
                    if neighbor.chunk() != support.chunk()
                        || changes.iter().any(|&(located, _)| located == neighbor)
                        || !self.may_build_at(ctx, player, neighbor)
                    {
                        continue;
                    }
                    let Some(cactus) = self.chunks.loaded_terrain_block(neighbor) else {
                        continue;
                    };
                    let bloom = neighbor.relative(Direction::Up);
                    let below = self
                        .chunks
                        .loaded_terrain_block(neighbor.relative(Direction::Down));
                    let above = self.chunks.loaded_terrain_block(bloom);
                    let face = outward.opposite();
                    if block::isolated_cactus_loses_stone_clearance(cactus, below, above, after, face) {
                        changes.push((neighbor, BlockState::AIR));
                    } else if block::flowering_cactus_loses_stone_clearance(cactus, below, above, after, face)
                        && (min_y..=max_y).contains(&bloom.y)
                        && !changes.iter().any(|&(located, _)| located == bloom)
                        && self.may_build_at(ctx, player, bloom)
                    {
                        changes.extend([(neighbor, BlockState::AIR), (bloom, BlockState::AIR)]);
                    }
                }
            }
            if block::sugar_cane_harvest::loses_lateral_wet_source(before, after)
                || (sponge_drain && block::sugar_cane_harvest::loses_sponge_lateral_wet_source(before, after))
            {
                use block::sugar_cane_harvest::{exposed_column, soil_known_dry};
                for side in [
                    Direction::North,
                    Direction::South,
                    Direction::East,
                    Direction::West,
                ] {
                    let read = |pos: BlockPos| {
                        (pos.chunk() == support.chunk())
                            .then(|| {
                                changes[..original_len]
                                    .iter()
                                    .find(|&&(changed, _)| changed == pos)
                                    .map(|&(_, state)| state)
                                    .or_else(|| self.chunks.loaded_terrain_block(pos))
                            })
                            .flatten()
                    };
                    let soil = support.relative(side);
                    let root = soil.relative(Direction::Up);
                    let Some((column, len)) = exposed_column(root, read) else {
                        continue;
                    };
                    if !soil_known_dry(
                        read(soil),
                        [
                            Direction::North,
                            Direction::South,
                            Direction::East,
                            Direction::West,
                        ]
                        .map(|out| read(soil.relative(out))),
                    ) {
                        continue;
                    }
                    let affected = &column[..len];
                    if affected.iter().all(|&pos| {
                        (min_y..=max_y).contains(&pos.y)
                            && self.may_build_at(ctx, player, pos)
                            && !changes.iter().any(|&(changed, _)| changed == pos)
                    }) {
                        changes.extend(affected.iter().map(|&pos| (pos, BlockState::AIR)));
                    }
                }
            }
            // The bounded exposed-column helper validates the complete edit first.
            // A tall or covered column is left untouched, not partly removed.
            if after.is_air()
                && before.is_valid()
                && (block::sugar_cane_harvest::is_cane(before)
                    || ["sand", "dirt"]
                        .iter()
                        .any(|tag| morecore_data::block_has_tag(before.block_id(), tag)))
            {
                let root = support.relative(Direction::Up);
                let read = |pos: BlockPos| self.chunks.loaded_terrain_block(pos);
                if let Some((column, len)) = block::sugar_cane_harvest::exposed_column(root, read) {
                    let positions = &column[..len];
                    if positions.iter().all(|pos| {
                        (min_y..=max_y).contains(&pos.y)
                            && !changes.iter().any(|&(changed, _)| changed == *pos)
                            && self.may_build_at(ctx, player, *pos)
                    }) {
                        changes.extend(positions.iter().map(|pos| (*pos, BlockState::AIR)));
                    }
                }
            }
            let jungle_support = |state: BlockState| {
                state.is_valid() && morecore_data::block_has_tag(state.block_id(), "jungle_logs")
            };
            if jungle_support(before) && !jungle_support(after) {
                for side in Direction::ALL.into_iter().filter(|d| d.is_horizontal()) {
                    let [dx, _, dz] = side.normal();
                    let (Some(x), Some(z)) = (support.x.checked_add(dx), support.z.checked_add(dz)) else {
                        continue;
                    };
                    let pos = BlockPos::new(x, support.y, z);
                    if !self.may_use(pos.chunk()) || !(min_y..=max_y).contains(&pos.y) {
                        continue;
                    }
                    if let Some(plant) = self.chunks.loaded_terrain_block(pos) {
                        if cocoa_attached_to(plant, side)
                            && !changes.iter().any(|&(changed, _)| changed == pos)
                            && self.may_build_at(ctx, player, pos)
                        {
                            changes.push((pos, block::remains_of(plant)));
                        }
                    }
                }
            }
            if block::hanging_root_support(before) && !block::hanging_root_support(after) {
                if let Some(y) = support.y.checked_sub(1).filter(|y| (min_y..=max_y).contains(y)) {
                    let below = BlockPos::new(support.x, y, support.z);
                    if let Some(plant) = self.chunks.loaded_terrain_block(below) {
                        if plant.is_valid()
                            && plant.block().name == "hanging_roots"
                            && !changes.iter().any(|&(pos, _)| pos == below)
                            && self.may_build_at(ctx, player, below)
                        {
                            changes.push((below, block::remains_of(plant)));
                        }
                    }
                }
            }
        }
    }

    /// Sets blocks and shows the changes to everyone who has the chunks; with `broken_by`, others
    /// also see the old blocks break. A read-only or unavailable part rejects the whole operation.
    pub(super) fn change_blocks(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
        broken_by: Option<PlayerId>,
    ) -> bool {
        self.change_blocks_with_unpaired_chest(ctx, changes, broken_by, None)
    }

    fn change_blocks_with_unpaired_chest(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
        broken_by: Option<PlayerId>,
        unpaired_chest: Option<BlockPos>,
    ) -> bool {
        let allow_flowing = ctx.config.experimental_flowing_lava_water_contact;
        let lava_contact = ctx.config.experimental_lava_water_contact;
        let farmland_contact = ctx.config.experimental_farmland_water_edits;
        let basalt_contact = ctx.config.experimental_lava_basalt_contact;
        let contact_edits = if (lava_contact || farmland_contact || basalt_contact) && changes.len() <= 32 {
            changes
                .iter()
                .copied()
                .filter(|&(pos, new)| {
                    ((farmland_contact && block::concrete_contact::free_source(new))
                        || (lava_contact
                            && (block::lava_contact::free_contact_water(new)
                                || block::concrete_contact::contact_source(new)
                                || block::lava_contact::product(new, allow_flowing).is_some()))
                        || (basalt_contact
                            && (matches!(new.block().name, "blue_ice" | "soul_soil")
                                || block::lava_contact::horizontal_lava(new))))
                        && self.may_use(pos.chunk())
                        && self
                            .chunks
                            .loaded_terrain_block(pos)
                            .is_some_and(|old| old != new)
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let track_edits = if ctx.config.experimental_flat_plain_rails && changes.len() <= 8 {
            changes
                .iter()
                .copied()
                .filter(|&(pos, new)| {
                    self.may_use(pos.chunk())
                        && block::plain_rails::plain_track(new)
                        && self
                            .chunks
                            .loaded_terrain_block(pos)
                            .is_some_and(|old| old.block().name != "rail")
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if !self.change_blocks_raw(ctx, changes, broken_by) {
            return false;
        }
        if !contact_edits.is_empty() {
            if lava_contact {
                self.cool_contact_lava(ctx, &contact_edits);
            }
            if farmland_contact {
                self.hydrate_contact_farmland(ctx, &contact_edits);
            }
            if basalt_contact {
                self.form_contact_basalt(ctx, &contact_edits);
            }
        }
        if !track_edits.is_empty() {
            self.reconcile_plain_rails(ctx, &track_edits);
        }
        self.notify_block_changes_with_unpaired_chest(ctx, changes, unpaired_chest);
        true
    }

    fn reconcile_plain_rails(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        use block::plain_rails::reconcile;
        let loaded = |pos: BlockPos| {
            self.may_use(pos.chunk())
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
        };
        let mut next = Vec::new();
        for &(pos, new) in changes {
            if loaded(pos) != Some(new) {
                continue;
            }
            if let Some(edits) = reconcile(pos, loaded) {
                next.extend(edits);
            }
        }
        next.sort_unstable_by_key(|&(pos, _)| (pos.x, pos.y, pos.z));
        next.dedup();
        if !next.is_empty() {
            self.change_blocks_raw(ctx, &next, None);
        }
    }

    /// Reconcile only the immediate loaded cells touched by a real source edit.
    fn cool_contact_lava(&mut self, ctx: &Shared<'_>, edits: &[(BlockPos, BlockState)]) {
        use block::concrete_contact::{CONTACT_FACES, contact_source};
        use block::lava_contact::{contact, contact_water, free_contact_water};

        let allow_flowing = ctx.config.experimental_flowing_lava_water_contact;
        let loaded = |pos: BlockPos| {
            self.may_use(pos.chunk())
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
        };
        let mut cooled = Vec::new();
        for &(pos, new) in edits {
            if loaded(pos) != Some(new) {
                continue;
            }
            if free_contact_water(new) || contact_source(new) {
                for side in CONTACT_FACES {
                    if !contact_water(new, side) {
                        continue;
                    }
                    let lava = pos.relative(side.opposite());
                    if lava.chunk() == pos.chunk()
                        && let Some(old) = loaded(lava)
                        && let Some(product) = contact(lava, old, loaded, allow_flowing)
                    {
                        cooled.push((lava, product));
                    }
                }
            } else if let Some(product) = contact(pos, new, loaded, allow_flowing) {
                cooled.push((pos, product));
            }
        }
        cooled.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        cooled.dedup();
        if !cooled.is_empty() {
            // Publish ordinary block updates, without re-entering the
            // source edit hook or admitting fluid/neighbor propagation.
            self.change_blocks_raw(ctx, &cooled, None);
        }
    }

    /// Reconcile one known basalt contact without simulating fluid spread.
    fn form_contact_basalt(&mut self, ctx: &Shared<'_>, edits: &[(BlockPos, BlockState)]) {
        use block::lava_contact::{basalt_contact, horizontal_lava};

        let loaded = |pos: BlockPos| {
            self.may_use(pos.chunk())
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
        };
        let mut cooled = Vec::new();
        for &(pos, new) in edits {
            if loaded(pos) != Some(new) {
                continue;
            }
            let mut add = |lava: BlockPos| {
                if lava.chunk() == pos.chunk()
                    && let Some(old) = loaded(lava)
                    && let Some(product) = basalt_contact(lava, old, loaded)
                {
                    cooled.push((lava, product));
                }
            };
            match new.block().name {
                "blue_ice" => {
                    for side in [
                        Direction::North,
                        Direction::South,
                        Direction::East,
                        Direction::West,
                    ] {
                        add(pos.relative(side));
                    }
                }
                "soul_soil" => add(pos.relative(Direction::Up)),
                _ if horizontal_lava(new) => add(pos),
                _ => {}
            }
        }
        cooled.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        cooled.dedup();
        if !cooled.is_empty() {
            self.change_blocks_raw(ctx, &cooled, None);
        }
    }

    /// One immediate hydration pass for known newly freed water. This
    /// does not enable periodic moisture checks, drying, or water spread.
    fn hydrate_contact_farmland(&mut self, ctx: &Shared<'_>, edits: &[(BlockPos, BlockState)]) {
        use block::concrete_contact::free_source;
        use block::farmland_moisture::{contact_sources, moisture_state, source_farmland};

        let loaded = |pos: BlockPos| {
            ((ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y) && self.may_use(pos.chunk()))
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
        };
        let sources = contact_sources(
            edits
                .iter()
                .copied()
                .filter_map(|(pos, new)| (free_source(new) && loaded(pos) == Some(new)).then_some(pos)),
        );
        let mut hydrated = sources
            .flat_map(source_farmland)
            .filter_map(|pos| moisture_state(loaded(pos)?, Some(true)).map(|new| (pos, new)))
            .collect::<Vec<_>>();
        hydrated.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        hydrated.dedup();
        // Keep writes on the normal exact-loaded block update path. If
        // any target became reserved in the primary commit, the batch
        // is refused as a whole; no phantom water work remains queued.
        if !hydrated.is_empty() {
            self.change_blocks_raw(ctx, &hydrated, None);
        }
    }

    /// Supported note instruments follow authoritative base edits, without
    /// playing a note or loading/generating a chunk. This is one hop only.
    fn refresh_plain_note_bases(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        const MAX_BASE_EDITS: usize = 64;
        if changes.len() > MAX_BASE_EDITS {
            return;
        }
        let mut adjustments = Vec::new();
        for &(base, _) in changes {
            let Some(y) = base.y.checked_add(1).filter(|&y| y <= ctx.world.max_y()) else {
                continue;
            };
            let pos = BlockPos::new(base.x, y, base.z);
            if !self.may_use(base.chunk()) || adjustments.iter().any(|&(p, _)| p == pos) {
                continue;
            }
            let (Some(state), Some(support)) = (
                self.chunks.loaded_terrain_block(pos),
                self.chunks.loaded_terrain_block(base),
            ) else {
                continue;
            };
            if let Some(new) = block::toggle_use::learn_plain_note_base(state, support) {
                if new != state {
                    adjustments.push((pos, new));
                }
            }
        }
        if !adjustments.is_empty() {
            self.change_blocks_raw(ctx, &adjustments, None);
        }
    }

    /// Fruit/root block edits reconcile only adjacent attached stems which
    /// actually face that changed fruit or stand on that changed farmland.
    fn repair_attached_stems(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        const MAX_STEM_NEIGHBOR_EDITS: usize = 64;
        if changes.len() > MAX_STEM_NEIGHBOR_EDITS {
            return;
        }
        let read = |pos: BlockPos| {
            if (ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y) && self.may_use(pos.chunk()) {
                self.chunks.loaded_terrain_block(pos)
            } else {
                None
            }
        };
        let mut repairs = Vec::new();
        for &(edited, _) in changes {
            for side in [
                Direction::Up,
                Direction::North,
                Direction::South,
                Direction::East,
                Direction::West,
            ] {
                let pos = edited.relative(side);
                let Some(stem) = read(pos) else { continue };
                let Some(facing) = block::crop_grow::attached_stem_facing(stem) else {
                    continue;
                };
                if side != Direction::Up && facing != side.opposite() {
                    continue;
                }
                if let Some(new) = block::crop_grow::repair_attached_stem(
                    stem,
                    read(pos.relative(Direction::Down)),
                    read(pos.relative(facing)),
                ) {
                    if !repairs.iter().any(|&(p, _)| p == pos) {
                        repairs.push((pos, new));
                    }
                }
            }
        }
        if !repairs.is_empty() {
            self.change_blocks_raw(ctx, &repairs, None);
        }
    }

    fn refresh_direct_hopper_at(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        let mut neighbors = Direction::ALL.map(|side| {
            let neighbor = pos.relative(side);
            if neighbor.chunk() != pos.chunk() {
                return None;
            }
            if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&neighbor.y) {
                return Some(BlockState::AIR);
            }
            self.chunks.loaded_terrain_block(neighbor)
        });
        let observers = self.admit_direct_observer_inputs(ctx, pos, &mut neighbors);
        let analog = self.direct_comparator_power(ctx, pos, neighbors);
        if let Some(replacement) = block::toggle_use::direct_hopper_lock(
            state,
            neighbors,
            block::toggle_use::HopperPowerSources {
                observers,
                ordinary_plates: ctx.config.experimental_pressure_plates,
                weighted_plates: ctx.config.experimental_weighted_plates,
                torches: ctx.config.experimental_redstone_torches,
                repeaters: ctx.config.experimental_repeaters,
            },
            analog,
        ) {
            self.change_blocks_raw(ctx, &[(pos, replacement)], None);
        }
    }

    fn refresh_direct_gate_at(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        let mut neighbors = Direction::ALL.map(|side| {
            let neighbor = pos.relative(side);
            if neighbor.chunk() != pos.chunk() {
                None
            } else if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&neighbor.y) {
                Some(BlockState::AIR)
            } else {
                self.chunks.loaded_terrain_block(neighbor)
            }
        });
        let observers = self.admit_direct_observer_inputs(ctx, pos, &mut neighbors);
        let analog = self.direct_comparator_power(ctx, pos, neighbors);
        if let Some(replacement) = block::toggle_use::direct_fence_gate_power(
            state,
            neighbors,
            ctx.config.experimental_repeaters,
            observers,
            ctx.config.experimental_redstone_torches,
            analog,
        ) {
            self.change_blocks_raw(ctx, &[(pos, replacement)], None);
        }
    }

    fn refresh_direct_hand_trapdoor_at(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        let neighbors = Direction::ALL.map(|side| {
            let neighbor = pos.relative(side);
            if neighbor.chunk() != pos.chunk() {
                None
            } else if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&neighbor.y) {
                Some(BlockState::AIR)
            } else {
                self.chunks.loaded_terrain_block(neighbor)
            }
        });
        if let Some(replacement) = block::toggle_use::direct_hand_openable_trapdoor_power(
            state,
            neighbors,
            ctx.config.experimental_repeaters,
            self.direct_comparator_power(ctx, pos, neighbors),
        ) {
            self.change_blocks_raw(ctx, &[(pos, replacement)], None);
        }
    }

    fn direct_comparator_power(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        neighbors: [Option<BlockState>; 6],
    ) -> Option<bool> {
        let mut analog = Some(false);
        if ctx.config.experimental_comparators {
            for (side, source) in Direction::ALL.into_iter().zip(neighbors) {
                let Some(source) = source else { continue };
                let toward = side.opposite();
                if block::comparator_state::output_direction(source) != Some(toward) {
                    continue;
                }
                let from = pos.relative(side);
                if from.chunk() != pos.chunk() {
                    analog = None;
                    continue;
                }
                match self.comparator_strength_at(from, source, toward) {
                    Some(level) if level > 0 => {
                        analog = Some(true);
                        break;
                    }
                    Some(_) => (),
                    None => analog = None,
                }
            }
        }
        analog
    }

    fn refresh_direct_bulb_at(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
        mut neighbors: [Option<BlockState>; 6],
    ) -> Option<BlockState> {
        let allow_observers = self.admit_direct_observer_inputs(ctx, pos, &mut neighbors);
        let replacement = block::toggle_use::direct_copper_bulb_power(
            state,
            neighbors,
            block::toggle_use::BulbPowerSources {
                repeaters: ctx.config.experimental_repeaters,
                ordinary_plates: ctx.config.experimental_pressure_plates,
                weighted_plates: ctx.config.experimental_weighted_plates,
                torches: ctx.config.experimental_redstone_torches,
                observers: allow_observers,
                comparator: self.direct_comparator_power(ctx, pos, neighbors),
            },
        )?;
        self.change_blocks_raw(ctx, &[(pos, replacement)], None)
            .then_some(replacement)
    }

    fn direct_bell_enabled(ctx: &Shared<'_>, state: BlockState) -> bool {
        state.block().name == "bell"
            && match state.get("attachment") {
                Some("floor") => ctx.config.experimental_floor_bell_ring,
                Some("ceiling") => ctx.config.experimental_ceiling_bell_ring,
                Some("single_wall" | "double_wall") => ctx.config.experimental_wall_bell_ring,
                _ => false,
            }
    }

    fn refresh_direct_mounted_bell(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        let mut adjacent = Direction::ALL.map(|side| {
            let at = pos.relative(side);
            if at.chunk() != pos.chunk() {
                None
            } else if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) {
                Some(BlockState::AIR)
            } else {
                self.chunks.loaded_terrain_block(at)
            }
        });
        let observers = self.admit_direct_observer_inputs(ctx, pos, &mut adjacent);
        let sources = block::bell_ring::BellPowerSources {
            observers,
            repeaters: ctx.config.experimental_repeaters,
            torches: ctx.config.experimental_redstone_torches,
            ordinary_plates: ctx.config.experimental_pressure_plates,
            weighted_plates: ctx.config.experimental_weighted_plates,
            comparator: self.direct_comparator_power(ctx, pos, adjacent),
        };
        if let Some((replacement, strike)) = block::bell_ring::direct_mounted_power(state, adjacent, sources)
            && self.change_blocks_raw(ctx, &[(pos, replacement)], None)
            && let Some(face) = strike
        {
            self.send_bell_ring(ctx, pos, face);
        }
    }

    fn refresh_direct_block_power(
        &mut self,
        ctx: &Shared<'_>,
        changed: &[(BlockPos, BlockState)],
    ) -> Vec<(BlockPos, BlockState)> {
        const MAX_DIRECT_POWER_EDITS: usize = 64;
        if changed.len() > MAX_DIRECT_POWER_EDITS {
            return Vec::new();
        }
        let mut bulbs = Vec::new();
        let mut candidates = Vec::with_capacity(changed.len() * 7);
        for &(pos, _) in changed {
            candidates.push(pos);
            candidates.extend(Direction::ALL.map(|side| pos.relative(side)));
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            let read = |at: BlockPos| {
                if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) {
                    return Some(BlockState::AIR);
                }
                self.may_use(at.chunk())
                    .then(|| self.chunks.loaded_terrain_block(at))
                    .flatten()
            };
            let Some(state) = read(pos).filter(|s| s.is_valid()) else {
                continue;
            };
            if Self::direct_bell_enabled(ctx, state) {
                self.refresh_direct_mounted_bell(ctx, pos, state);
                continue;
            }
            if Self::direct_door_enabled(ctx, state) {
                self.refresh_direct_door_at(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_direct_wooden_trapdoors
                && block::toggle_use::hand_openable_trapdoor(state)
            {
                self.refresh_direct_hand_trapdoor_at(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_direct_powered_rails
                && matches!(state.block().name, "powered_rail" | "activator_rail")
            {
                let neighbors = Direction::ALL.map(|side| {
                    let neighbor = pos.relative(side);
                    (neighbor.chunk() == pos.chunk())
                        .then(|| read(neighbor))
                        .flatten()
                });
                if let Some(replacement) = block::toggle_use::direct_powered_rail(state, neighbors) {
                    self.change_blocks_raw(ctx, &[(pos, replacement)], None);
                } else if let Some(edits) = block::plain_rails::powered_line(pos, state, read)
                    && !edits.is_empty()
                {
                    self.change_blocks_raw(ctx, &edits, None);
                }
                continue;
            }
            if ctx.config.experimental_direct_hopper_lock && state.block().name == "hopper" {
                self.refresh_direct_hopper_at(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_direct_fence_gates
                && morecore_data::block_has_tag(state.block_id(), "fence_gates")
            {
                self.refresh_direct_gate_at(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_direct_wet_iron_trapdoors
                && state.block().name == "iron_trapdoor"
                && state.get("waterlogged") == Some("true")
                && changed.iter().any(|(edited, _)| {
                    edited.chunk() == pos.chunk()
                        && (*edited == pos
                            || Direction::ALL
                                .into_iter()
                                .any(|side| pos.relative(side) == *edited))
                })
            {
                let neighbors = Direction::ALL.map(|side| {
                    let neighbor = pos.relative(side);
                    (neighbor.chunk() == pos.chunk())
                        .then(|| read(neighbor))
                        .flatten()
                });
                if let Some(replacement) = block::toggle_use::direct_wet_iron_trapdoor_power(state, neighbors)
                {
                    self.change_blocks_raw(ctx, &[(pos, replacement)], None);
                }
                continue;
            }
            let bulb = block::toggle_use::is_copper_bulb(state);
            if !bulb && !matches!(state.block().name, "note_block" | "iron_trapdoor") {
                continue;
            }
            let neighbors = Direction::ALL.map(|side| read(pos.relative(side)));
            if bulb {
                if let Some(replacement) = self.refresh_direct_bulb_at(ctx, pos, state, neighbors) {
                    bulbs.push((pos, replacement));
                }
                continue;
            }
            if state.block().name == "iron_trapdoor" {
                if let Some(replacement) = block::toggle_use::direct_iron_trapdoor_power(state, neighbors) {
                    self.change_blocks_raw(ctx, &[(pos, replacement)], None);
                }
                continue;
            }
            self.refresh_direct_note_at(ctx, pos, state, neighbors);
        }
        bulbs
    }

    fn direct_door_enabled(ctx: &Shared<'_>, state: BlockState) -> bool {
        (ctx.config.experimental_direct_iron_doors && state.block().name == "iron_door")
            || (ctx.config.experimental_direct_wooden_doors
                && morecore_data::block_has_tag(state.block_id(), "wooden_doors"))
    }

    fn refresh_direct_door_at(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        let read = |at: BlockPos| {
            if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) {
                Some(BlockState::AIR)
            } else {
                self.chunks.loaded_terrain_block(at)
            }
        };
        let sample = |at, comparator, toward| {
            if ctx.config.experimental_comparators {
                self.comparator_strength_at(at, comparator, toward)
            } else {
                Some(0)
            }
        };
        let sources = block::door_use::DoorPowerSources {
            repeaters: ctx.config.experimental_repeaters,
            torches: ctx.config.experimental_redstone_torches,
            ordinary_plates: ctx.config.experimental_pressure_plates,
            weighted_plates: ctx.config.experimental_weighted_plates,
        };
        let edit = if state.block().name == "iron_door" {
            block::door_use::iron_door_direct_power(pos, state, sources, sample, read)
        } else {
            block::door_use::wooden_door_direct_power(pos, state, sources, sample, read)
        };
        if let Some(edits) = edit {
            self.commit_direct_door_pair(ctx, edits);
        }
    }

    fn commit_direct_door_pair(&mut self, ctx: &Shared<'_>, edits: [(BlockPos, BlockState); 2]) {
        if !self.can_change_blocks_raw(ctx, &edits) {
            return;
        }
        let [(lower, base), (upper, top)] = edits;
        let Some(old_base) = self.set_block(lower, base, ctx) else {
            return;
        };
        let Some(old_top) = self.set_block(upper, top, ctx) else {
            // Both cells are in the same preflighted holder under the
            // same owner; even unexpected refusal must not publish half.
            let restored = self.set_block(lower, old_base, ctx);
            debug_assert_eq!(restored, Some(base));
            return;
        };
        self.publish_block_change(ctx, lower, old_base, base, None);
        self.publish_block_change(ctx, upper, old_top, top, None);
    }

    /// Only a live, owned release slot may present observer output to a receiver.
    fn admit_direct_observer_inputs(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        neighbors: &mut [Option<BlockState>; 6],
    ) -> bool {
        let allow_observers = ctx.config.experimental_observer_pulses
            && ctx.world.dimension == morecore_types::Dimension::Overworld
            && block::observer_state::interior_receiver(pos);
        if allow_observers {
            for (side, neighbor) in Direction::ALL.into_iter().zip(neighbors) {
                if neighbor.is_some_and(|source| {
                    block::observer_state::output(source).is_some()
                        && !self.observers.owes_fall(pos.relative(side), source)
                }) {
                    *neighbor = Some(BlockState::AIR);
                }
            }
        }
        allow_observers
    }

    fn refresh_direct_note_at(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
        mut neighbors: [Option<BlockState>; 6],
    ) {
        let allow_observers = self.admit_direct_observer_inputs(ctx, pos, &mut neighbors);
        let Some((replacement, rising)) = block::toggle_use::direct_note_power(
            state,
            neighbors,
            block::toggle_use::NotePowerSources {
                torches: ctx.config.experimental_redstone_torches,
                observers: allow_observers,
                repeaters: ctx.config.experimental_repeaters,
            },
        ) else {
            return;
        };
        if self.change_blocks_raw(ctx, &[(pos, replacement)], None) && rising {
            if let Some((pitch, sound)) = block::toggle_use::plain_note_playback(replacement) {
                self.play_plain_note(ctx, pos, pitch, sound);
            }
        }
    }

    pub(super) fn notify_block_changes(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        self.notify_block_changes_with_unpaired_chest(ctx, changes, None);
    }

    fn notify_block_changes_with_unpaired_chest(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
        unpaired_chest: Option<BlockPos>,
    ) {
        let pressed = if ctx.config.experimental_pressure_plates {
            self.press_plates_over_support_edits(ctx, changes)
        } else {
            Vec::new()
        };
        self.notify_ordinary_block_changes(ctx, changes, unpaired_chest);
        if !pressed.is_empty() {
            // Keep each downstream batch within its existing admission limit.
            self.notify_ordinary_block_changes(ctx, &pressed, None);
        }
    }

    fn refresh_concrete_contact(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        use block::concrete_contact::{CONTACT_FACES, harden, powder_contact_face, powder_water_source};

        if changes.len() > 32 {
            return;
        }
        let loaded = |pos: BlockPos| {
            self.may_use(pos.chunk())
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
        };
        let mut hardened = Vec::new();
        for &(edited, new) in changes {
            // Only contact created by this edit: no sweeping dormant terrain.
            if loaded(edited) != Some(new) {
                continue;
            }
            if powder_water_source(new) {
                for side in CONTACT_FACES {
                    if !powder_contact_face(new, side) {
                        continue;
                    }
                    let pos = edited.relative(side.opposite());
                    if pos.chunk() == edited.chunk()
                        && let Some(powder) = loaded(pos)
                        && let Some(concrete) = harden(pos, powder, None, loaded)
                    {
                        hardened.push((pos, concrete));
                    }
                }
            } else if let Some(concrete) = harden(edited, new, None, loaded) {
                hardened.push((edited, concrete));
            }
        }
        hardened.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        hardened.dedup();
        if !hardened.is_empty() {
            self.change_blocks_raw(ctx, &hardened, None);
        }
    }

    pub(super) fn dry_coral_replacement(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<BlockState> {
        block::coral_decay::dry_replacement(
            pos,
            state,
            ctx.config.experimental_dry_coral_decay,
            ctx.config.experimental_dry_coral_fan_decay,
            ctx.config.experimental_dry_wall_coral_fan_decay,
            ctx.config.experimental_dry_coral_plant_decay,
            |p| self.chunks.loaded_terrain_block(p),
        )
    }

    fn refresh_dry_coral(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        use super::button_queue::{ButtonRelease, ReleaseKind};
        use rand::Rng;

        if changed.len() > 32 {
            return;
        }
        let mut positions = Vec::new();
        for &(pos, current) in changed {
            if self.may_use(pos.chunk()) && self.chunks.loaded_terrain_block(pos) == Some(current) {
                positions.push(pos);
                positions.extend(
                    Direction::ALL
                        .into_iter()
                        .map(|side| pos.relative(side))
                        .filter(|near| near.chunk() == pos.chunk()),
                );
            }
        }
        positions.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        positions.dedup();
        let mut rng = rand::thread_rng();
        for pos in positions {
            if !(ctx.world.min_y() + 1..ctx.world.max_y()).contains(&pos.y) {
                continue;
            }
            let plan = self.chunks.loaded_terrain_block(pos).and_then(|current| {
                self.dry_coral_replacement(ctx, pos, current)
                    .map(|dead| (current, dead))
            });
            if self.buttons.peek(pos).is_some_and(|entry| {
                entry.kind == ReleaseKind::CoralDry && plan != Some((entry.expected, entry.released))
            }) {
                self.cancel_button(pos);
            }
            if let Some((expected, released)) = plan
                && self.buttons.peek(pos).is_none()
                && let Some(due) = ctx.tick.checked_add(rng.gen_range(block::coral_decay::DELAY))
            {
                self.schedule_button(ButtonRelease {
                    pos,
                    expected,
                    released,
                    due,
                    kind: ReleaseKind::CoralDry,
                });
            }
        }
    }

    pub(super) fn grounded_scaffold(&self, pos: BlockPos, state: BlockState) -> Option<BlockState> {
        block::scaffolding_pillar::grounded(
            state,
            self.chunks.loaded_terrain_block(pos.relative(Direction::Down)),
        )
    }

    fn refresh_scaffold_grounding(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        use super::button_queue::{ButtonRelease, ReleaseKind};

        if changed.len() > 32 {
            return;
        }
        let Some(due) = ctx.tick.checked_add(block::scaffolding_pillar::GROUNDING_TICKS) else {
            return;
        };
        for &(stone, after) in changed {
            if after.block().name != "stone"
                || !self.may_use(stone.chunk())
                || self.chunks.loaded_terrain_block(stone) != Some(after)
            {
                continue;
            }
            let Some(y) = stone.y.checked_add(1).filter(|&y| y <= ctx.world.max_y()) else {
                continue;
            };
            let pos = BlockPos::new(stone.x, y, stone.z);
            if let Some(expected) = self.chunks.loaded_terrain_block(pos)
                && let Some(released) = self.grounded_scaffold(pos, expected)
                && self.buttons.peek(pos).is_none()
            {
                self.schedule_button(ButtonRelease {
                    pos,
                    expected,
                    released,
                    due,
                    kind: ReleaseKind::ScaffoldGrounded,
                });
            }
        }
    }

    fn notify_ordinary_block_changes(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
        unpaired_chest: Option<BlockPos>,
    ) {
        if ctx.config.experimental_concrete_water_contact {
            self.refresh_concrete_contact(ctx, changes);
        }
        if ctx.config.experimental_dry_coral_decay
            || ctx.config.experimental_dry_coral_fan_decay
            || ctx.config.experimental_dry_wall_coral_fan_decay
            || ctx.config.experimental_dry_coral_plant_decay
        {
            self.refresh_dry_coral(ctx, changes);
        }
        if ctx.config.experimental_empty_pistons {
            self.refresh_empty_pistons(ctx, changes);
        }
        if ctx.config.experimental_scaffolding_grounding {
            self.refresh_scaffold_grounding(ctx, changes);
        }
        if ctx.config.experimental_stem_fruit {
            self.repair_attached_stems(ctx, changes);
        }
        if ctx.config.experimental_block_use {
            self.refresh_plain_note_bases(ctx, changes);
        }
        let bulb_changes = if ctx.config.experimental_direct_redstone {
            self.refresh_direct_block_power(ctx, changes)
        } else {
            Vec::new()
        };
        if ctx.config.gravity_integration && !ctx.config.persistent_world && !ctx.config.pregen_only {
            self.notify_gravity_changes(ctx, changes);
        }
        if ctx.config.experimental_double_chests {
            self.refresh_chest_pairs(ctx, changes, unpaired_chest);
        }
        if ctx.config.experimental_campfire_hay_signal {
            self.refresh_campfire_hay_signal(ctx, changes);
        }
        if ctx.config.experimental_single_soul_bubble || ctx.config.experimental_single_magma_bubble {
            self.refresh_single_bubble(ctx, changes);
        }
        if ctx.config.experimental_dirt_path_cover || ctx.config.experimental_farmland_stone_cover {
            self.refresh_soil_cover(ctx, changes);
        }
        if ctx.config.experimental_snowy_ground {
            self.refresh_snowy_ground(ctx, changes);
        }
        if ctx.config.experimental_neighbor_connections {
            self.refresh_neighbor_connections(ctx, changes);
        }
        let wire_changes = if ctx.config.experimental_flat_wire {
            self.refresh_flat_wire(ctx, changes)
        } else {
            Vec::new()
        };
        if ctx.config.experimental_redstone_torches {
            self.refresh_torches(ctx, changes);
        }
        if ctx.config.experimental_repeaters {
            self.refresh_repeaters(ctx, changes);
            for batch in wire_changes.chunks(32) {
                self.refresh_repeaters(ctx, batch);
            }
        }
        if ctx.config.experimental_comparators {
            self.refresh_comparators(ctx, changes);
            for batch in bulb_changes.chunks(32) {
                self.refresh_comparators(ctx, batch);
            }
            for batch in wire_changes.chunks(32) {
                self.refresh_comparators(ctx, batch);
            }
        }
        if ctx.config.experimental_direct_redstone {
            self.refresh_direct_lamps(ctx, changes);
            for batch in wire_changes.chunks(32) {
                self.refresh_direct_lamps(ctx, batch);
            }
        }
    }

    pub(super) fn lamp_action_at(
        &self,
        config: &crate::config::ServerConfig,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<block::lamp_power::LampAction> {
        let neighbors = Direction::ALL.map(|face| {
            let neighbor = pos.relative(face);
            self.may_use(neighbor.chunk())
                .then(|| self.chunks.block(neighbor))
                .flatten()
        });
        self.lamp_action_from_neighbors(config, pos, state, neighbors)
    }

    fn lamp_action_from_neighbors(
        &self,
        config: &crate::config::ServerConfig,
        pos: BlockPos,
        state: BlockState,
        neighbors: [Option<BlockState>; 6],
    ) -> Option<block::lamp_power::LampAction> {
        let allow_wire = config.experimental_flat_wire;
        let allow_repeaters = config.experimental_repeaters;
        let allow_torches = config.experimental_redstone_torches;
        let mut unknown_comparator = false;
        if state.block().name == "redstone_lamp"
            && Direction::ALL.into_iter().zip(neighbors).any(|(face, neighbor)| {
                neighbor.is_some_and(|source| {
                    let toward = face.opposite();
                    if config.experimental_comparators
                        && block::comparator_state::output_direction(source) == Some(toward)
                    {
                        match self.comparator_strength_at(pos.relative(face), source, toward) {
                            Some(strength) if strength > 0 => return true,
                            Some(_) => (),
                            None => unknown_comparator = true,
                        }
                    }
                    (allow_torches && block::torch_state::emits_towards(source, toward))
                        || (config.experimental_pressure_plates
                            && block::plate_state::powered(source) == Some(true))
                        || (config.experimental_weighted_plates
                            && block::plate_state::weighted_power(source).is_some_and(|level| level > 0))
                        || (face.is_horizontal()
                            && ((allow_wire && block::wire_state::wire_power(source).is_some_and(|p| p > 0))
                                || (allow_repeaters && Self::repeater_emits(source, toward))))
                })
            })
        {
            return state
                .with("lit", "true")
                .map(block::lamp_power::LampAction::Powered);
        }
        let action = block::lamp_power::lamp_power(state, neighbors);
        if unknown_comparator && matches!(action, Some(block::lamp_power::LampAction::Unpowered(_))) {
            Some(block::lamp_power::LampAction::Unknown)
        } else {
            action
        }
    }

    pub(super) fn observe_sampled_daylight_lamp(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
    ) -> Option<block::lamp_power::DaylightLampObservation> {
        self.observe_daylight_lamp_inner(ctx, pos, true)
    }

    fn observe_daylight_lamp_inner(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        respect_observer_lease: bool,
    ) -> Option<block::lamp_power::DaylightLampObservation> {
        use super::block::{lamp_power, toggle_use::is_daylight_detector};
        if !ctx.config.experimental_direct_redstone
            || !ctx.config.experimental_daylight_detector_periodic
            || ctx.world.dimension != morecore_types::Dimension::Overworld
            || !self.may_use(pos.chunk())
            || !(ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y)
        {
            return None;
        }
        let lamp = self.chunks.loaded_terrain_block(pos)?;
        if !lamp.is_valid() || lamp.block().name != "redstone_lamp" {
            return None;
        }
        let (holder, true) = self.chunks.daylight_holder(pos.chunk())? else {
            return None;
        };
        let neighbors = Direction::ALL.map(|face| {
            let from = pos.relative(face);
            (self.may_use(from.chunk()) && (ctx.world.min_y()..=ctx.world.max_y()).contains(&from.y))
                .then(|| self.chunks.loaded_terrain_block(from))
                .flatten()
        });
        let detector_inputs = Direction::ALL
            .into_iter()
            .zip(neighbors)
            .filter_map(|(face, state)| {
                let state = state.filter(|&s| is_daylight_detector(s))?;
                let from = pos.relative(face);
                if ctx.config.experimental_daylight_detector_lamps
                    && (face == Direction::Down || from.chunk() != pos.chunk())
                {
                    return None;
                }
                // Face is lamp → source. Lamp above the detector (Down here)
                // closes its column and falls outside the five known routes.
                let certified = face != Direction::Down
                    && from.chunk() == pos.chunk()
                    && self.chunks.daylight_holder(from.chunk()) == Some((holder, true))
                    && self.sampled_daylight_is_current(ctx, from, state);
                Some(
                    certified
                        .then(|| state.get("power").and_then(|power| power.parse::<u8>().ok()))
                        .flatten(),
                )
            });
        let mut ordinary = self.lamp_action_from_neighbors(ctx.config, pos, lamp, neighbors);
        if matches!(ordinary, Some(lamp_power::LampAction::Unpowered(_)))
            && ctx.config.experimental_observer_lamps
            && respect_observer_lease
            && (self.observer_lamps.contains(pos) || self.observer_powers_receiver(pos))
        {
            // Held/pending observer transitions have their own ownership;
            // this adapter must not classify their active lane as known zero.
            ordinary = Some(lamp_power::LampAction::Unknown);
        }
        lamp_power::observe_daylight_lamp(ordinary, detector_inputs)
    }

    pub(super) fn lamp_action_with_daylight(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
        respect_observer_lease: bool,
    ) -> Option<block::lamp_power::LampAction> {
        use block::lamp_power::{DaylightLampObservation, LampAction};
        if ctx.config.experimental_daylight_detector_lamps
            && let Some(observation) = if respect_observer_lease {
                self.observe_sampled_daylight_lamp(ctx, pos)
            } else {
                self.observe_daylight_lamp_inner(ctx, pos, false)
            }
        {
            return match observation {
                DaylightLampObservation::Powered => state.with("lit", "true").map(LampAction::Powered),
                DaylightLampObservation::KnownZero => state.with("lit", "false").map(LampAction::Unpowered),
                DaylightLampObservation::Unknown => Some(LampAction::Unknown),
            };
        }
        self.lamp_action_at(ctx.config, pos, state)
    }

    pub(super) fn refresh_direct_lamps(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        use block::lamp_power::LampAction;
        if changed.is_empty() || changed.len() > 32 {
            return;
        }
        let mut candidates = Vec::with_capacity(changed.len() * 7);
        for &(pos, _) in changed {
            candidates.push(pos);
            candidates.extend(
                Direction::ALL
                    .into_iter()
                    .map(|direction| pos.relative(direction)),
            );
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.block(pos) else {
                continue;
            };
            if state.block().name != "redstone_lamp" {
                continue;
            }
            if self.observer_lamps.contains(pos) || self.try_hold_observer_lamp(ctx, pos, state) {
                continue;
            }
            match self.lamp_action_with_daylight(ctx, pos, state, true) {
                Some(LampAction::Powered(on)) => {
                    // A returning source cancels the existing off timer even though
                    // the still-lit lamp need not be written again.
                    self.cancel_button(pos);
                    if on != state {
                        self.change_blocks_raw(ctx, &[(pos, on)], None);
                    }
                }
                Some(LampAction::Unpowered(off)) if off != state => {
                    self.schedule_lamp_off(pos, state, off, ctx.tick);
                }
                _ => {}
            }
        }
    }

    fn observer_powers_receiver(&self, pos: BlockPos) -> bool {
        Direction::ALL.into_iter().any(|side| {
            let from = pos.relative(side);
            self.chunks.loaded_terrain_block(from).is_some_and(|source| {
                block::observer_state::output(source) == Some(side.opposite())
                    && self.observers.owes_fall(from, source)
            })
        })
    }

    /// The observer and all inputs must share one existing owned, retained
    /// chunk. Never promise a future off that would need loading terrain.
    fn try_hold_observer_lamp(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) -> bool {
        use block::lamp_power::LampAction;
        if !ctx.config.experimental_observer_lamps
            || ctx.world.dimension != morecore_types::Dimension::Overworld
            || !state.is_valid()
            || state.block().name != "redstone_lamp"
            || !block::observer_state::interior_receiver(pos)
            || !self.may_use(pos.chunk())
            || pos.y <= ctx.world.min_y()
            || pos.y >= ctx.world.max_y()
            || self.chunks.loaded_terrain_block(pos) != Some(state)
            || !Direction::ALL.into_iter().all(|side| {
                self.chunks
                    .loaded_terrain_block(pos.relative(side))
                    .is_some_and(BlockState::is_valid)
            })
            || !self.observer_powers_receiver(pos)
            || !matches!(
                self.lamp_action_at(ctx.config, pos, state),
                Some(LampAction::Unpowered(_))
            )
        {
            return false;
        }
        let old_timer = self.buttons.peek(pos);
        let already_lit = state.get("lit") == Some("true");
        if old_timer.is_some_and(|timer| {
            !already_lit
                || timer.kind != super::button_queue::ReleaseKind::Lamp
                || timer.expected != state
                || Some(timer.released) != state.with("lit", "false")
                || timer.due <= ctx.tick
        }) {
            return false;
        }
        let Some(lit) =
            self.observer_lamps
                .reserve(&ctx.world.observer_lamp_budget, pos, state, ctx.tick, || {
                    self.chunks.pin_simulation(pos.chunk())
                })
        else {
            return false;
        };
        // A lit lamp may be held by the ordinary off timer. Only move that
        // obligation after the observer pin and budget ticket are admitted.
        if already_lit {
            if old_timer.is_some() {
                self.cancel_button(pos);
            }
            return true;
        }
        if !self.can_change_blocks_raw(ctx, &[(pos, lit)]) || self.set_block(pos, lit, ctx) != Some(state) {
            self.retire_observer_lamp(pos);
            return false;
        }
        self.publish_pulsed_block(ctx, pos, lit);
        true
    }

    fn retire_observer_lamp(&mut self, pos: BlockPos) {
        if let Some(retired) = self.observer_lamps.invalidate(pos) {
            self.release_block_hold_pin(pos, retired);
        }
    }

    fn release_block_hold_pin(
        &mut self,
        pos: BlockPos,
        retired: block::lamp_lease::Retired<super::world::SimulationPin>,
    ) {
        if let Err(debt) = retired.release(|pin| self.chunks.release_simulation(pin)) {
            self.block_hold_retirements.push((pos, debt));
        }
    }

    pub(super) fn tick_observer_lamps(&mut self, ctx: &Shared<'_>, daylight_phase: bool) {
        use block::{
            lamp_lease::{Decision, Power},
            lamp_power::LampAction,
        };
        for (pos, retired) in std::mem::take(&mut self.block_hold_retirements) {
            self.release_block_hold_pin(pos, retired);
        }
        for pos in self.observer_lamps.positions() {
            let daylight_route = ctx.config.experimental_daylight_detector_lamps
                && ctx.world.dimension == morecore_types::Dimension::Overworld
                && self
                    .chunks
                    .daylight_holder(pos.chunk())
                    .is_some_and(|(_, sent)| sent)
                && Direction::ALL.into_iter().any(|side| {
                    let source = pos.relative(side);
                    side != Direction::Down
                        && source.chunk() == pos.chunk()
                        && self
                            .chunks
                            .loaded_terrain_block(source)
                            .is_some_and(block::toggle_use::is_daylight_detector)
                });
            if daylight_route != daylight_phase {
                continue;
            }
            if !self.may_use(pos.chunk()) {
                self.observer_lamps.sample(pos, ctx.tick, None, Power::Unknown);
                continue;
            }
            let state = self.chunks.loaded_terrain_block(pos);
            let power = if self.observer_powers_receiver(pos) {
                Power::On
            } else {
                match state.and_then(|lamp| self.lamp_action_with_daylight(ctx, pos, lamp, false)) {
                    Some(LampAction::Powered(_)) => Power::On,
                    Some(LampAction::Unpowered(_)) => Power::Off,
                    _ => Power::Unknown,
                }
            };
            match self.observer_lamps.sample(pos, ctx.tick, state, power) {
                Decision::Hold => (),
                Decision::Release => self.retire_observer_lamp(pos),
                Decision::WriteOff {
                    expected,
                    replacement,
                } => {
                    if self.can_change_blocks_raw(ctx, &[(pos, replacement)])
                        && self.set_block(pos, replacement, ctx) == Some(expected)
                    {
                        self.publish_pulsed_block(ctx, pos, replacement);
                        self.retire_observer_lamp(pos);
                    }
                }
            }
        }
    }

    fn refresh_empty_pistons(&mut self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) {
        if changes.len() > 32 {
            return;
        }
        let mut candidates = Vec::with_capacity(changes.len() * 7);
        for &(pos, _) in changes {
            candidates.push(pos);
            candidates.extend(Direction::ALL.map(|side| pos.relative(side)));
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            self.try_arm_empty_piston(ctx, pos, false);
        }
    }

    fn piston_power(
        &self,
        ctx: &Shared<'_>,
        pair: block::piston_stroke::Pair,
        extension: block::piston_stroke::Extension,
    ) -> Option<bool> {
        let read = |pos| self.chunks.loaded_terrain_block(pos);
        let direct = pair.power(
            ctx.config.experimental_pressure_plates,
            ctx.config.experimental_weighted_plates,
            ctx.config.experimental_repeaters,
            ctx.config.experimental_redstone_torches,
            read,
        );
        if direct == Some(true) {
            return direct;
        }
        let allow_observers = matches!(extension, block::piston_stroke::Extension::Empty)
            && ctx.config.experimental_direct_redstone
            && ctx.config.experimental_observer_pulses
            && ctx.world.dimension == morecore_types::Dimension::Overworld
            && block::observer_state::interior_receiver(pair.base);
        if !allow_observers && !ctx.config.experimental_comparators {
            return direct;
        }
        let mut adjacent = Direction::ALL.map(|side| {
            if side == pair.facing {
                Some(BlockState::AIR)
            } else {
                read(pair.base.relative(side))
            }
        });
        if allow_observers
            && self.admit_direct_observer_inputs(ctx, pair.base, &mut adjacent)
            && pair.observer_pulse(adjacent)
        {
            return Some(true);
        }
        if ctx.config.experimental_comparators {
            block::piston_stroke::combine_sampled_power(
                direct,
                self.direct_comparator_power(ctx, pair.base, adjacent),
            )
        } else {
            direct
        }
    }

    fn try_arm_empty_piston(&mut self, ctx: &Shared<'_>, pos: BlockPos, observer_only: bool) {
        use block::piston_stroke::Pair;
        if !self.may_use(pos.chunk()) || self.pistons.contains(pos) {
            return;
        }
        let Some(state) = self.chunks.loaded_terrain_block(pos) else {
            return;
        };
        let Some(pair) = Pair::new(
            pos,
            state,
            ctx.world.min_y(),
            ctx.world.max_y(),
            ctx.config.experimental_vertical_empty_pistons,
        ) else {
            return;
        };
        let read = |p| self.chunks.loaded_terrain_block(p);
        let Some(front) = read(pair.head) else { return };
        let Some(extension) = pair.plan_extension(front, ctx.config.experimental_piston_single_push, read)
        else {
            return;
        };
        if (observer_only && !matches!(extension, block::piston_stroke::Extension::Empty))
            || self.piston_power(ctx, pair, extension) != Some(true)
        {
            return;
        }
        let _ = self
            .pistons
            .arm(&ctx.world.piston_budget, pair, extension, ctx.tick, || {
                self.chunks.pin_simulation(pos.chunk())
            });
    }

    fn retire_piston(&mut self, stroke: block::piston_stroke::Stroke<super::world::SimulationPin>) {
        use block::lamp_lease::Retired;
        self.release_block_hold_pin(stroke.pair.base, Retired::new(stroke.pin, stroke.ticket));
    }

    /// Commit all loaded-cell edits in the region before publishing any of them.
    /// No outside operation can see a half stroke or the same stone twice.
    fn commit_piston_edits(&mut self, ctx: &Shared<'_>, edits: &[(BlockPos, BlockState)]) -> bool {
        if !(2..=3).contains(&edits.len())
            || !edits
                .iter()
                .all(|&(at, _)| self.chunks.loaded_terrain_block(at).is_some())
            || !self.can_change_blocks_raw(ctx, edits)
        {
            return false;
        }
        let mut previous = [BlockState::AIR; 3];
        for (i, &(at, next)) in edits.iter().enumerate() {
            let Some(old) = self.set_block(at, next, ctx) else {
                for (j, &(restore, _)) in edits[..i].iter().enumerate().rev() {
                    let reverted = self.set_block(restore, previous[j], ctx);
                    debug_assert!(reverted.is_some(), "preflighted owned piston edit must roll back");
                }
                return false;
            };
            previous[i] = old;
        }
        for (&(at, next), old) in edits.iter().zip(previous) {
            self.publish_block_change(ctx, at, old, next, None);
        }
        true
    }

    pub(super) fn tick_empty_pistons(&mut self, ctx: &Shared<'_>, passive_present: bool) {
        use block::piston_stroke::Phase;
        for pos in self.pistons.active_positions() {
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let Some(mut stroke) = self.pistons.take(pos) else {
                continue;
            };
            let pair = stroke.pair;
            let read = |p| self.chunks.loaded_terrain_block(p);
            let (Some(base), Some(head)) = (read(pos), read(pair.head)) else {
                self.pistons.put(stroke);
                continue;
            };
            match stroke.phase {
                Phase::Pending(due) => {
                    let Some(edits) = stroke.extension.edits(pair, base, head, read) else {
                        self.retire_piston(stroke);
                        continue;
                    };
                    if self.piston_power(ctx, pair, stroke.extension) != Some(true) {
                        self.retire_piston(stroke);
                        continue;
                    }
                    let destination = stroke.extension.destination();
                    if ctx.tick >= due
                        && ctx.tick < u64::MAX
                        && !(destination.is_some() && passive_present)
                        && !self.players.iter().any(|p| {
                            !p.removed
                                && p.game_mode != GameMode::Spectator
                                && (overlaps(p, pair.head) || destination.is_some_and(|at| overlaps(p, at)))
                        })
                        && !self
                            .ground_items
                            .iter()
                            .any(|item| item.chunk() == pair.head.chunk())
                        && !self
                            .falling_blocks
                            .iter()
                            .any(|block| block.chunk() == pair.head.chunk())
                        && self.commit_piston_edits(ctx, edits.as_slice())
                    {
                        stroke.phase = Phase::Extended { due: None };
                    }
                }
                Phase::Extended { due } => {
                    let Some(edits) = pair.retract(base, head) else {
                        // This position is protected from ordinary writes. If an
                        // authoritative mismatch still occurs, never erase its replacement.
                        self.retire_piston(stroke);
                        continue;
                    };
                    if self.piston_power(ctx, pair, stroke.extension) != Some(false) {
                        stroke.phase = Phase::Extended { due: None };
                    } else {
                        let deadline = due.unwrap_or_else(|| ctx.tick.saturating_add(1));
                        if ctx.tick >= deadline && self.commit_piston_edits(ctx, &edits) {
                            self.retire_piston(stroke);
                            continue;
                        }
                        stroke.phase = Phase::Extended { due: Some(deadline) };
                    }
                }
            }
            self.pistons.put(stroke);
        }
    }

    fn repeater_emits(source: BlockState, toward: Direction) -> bool {
        block::repeater_state::output_direction(source) == Some(toward)
            && source.get("powered") == Some("true")
    }

    fn repeater_input(
        &self,
        config: &crate::config::ServerConfig,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<bool> {
        let input = block::repeater_state::input_direction(state)?;
        let behind = pos.relative(input);
        if !self.may_use(behind.chunk()) {
            return None;
        }
        let source = self.chunks.block(behind)?;
        if !source.is_valid() {
            return None;
        }
        if config.experimental_comparators
            && block::comparator_state::output_direction(source) == Some(input.opposite())
        {
            // The neighboring block's visual powered bit is not authoritative.
            // If its analog value was retired or not sampled yet, hold the
            // existing repeater output rather than inventing a falling edge.
            return self
                .comparator_strength_at(behind, source, input.opposite())
                .map(|strength| strength > 0);
        }
        let observer_power = config.experimental_observer_pulses
            && !config.persistent_world
            && behind.chunk() == pos.chunk()
            && block::observer_state::interior_receiver(pos)
            && block::repeater_state::powered_observer_input(
                state,
                source,
                self.observers.owes_fall(behind, source),
            );
        Some(
            observer_power
                || block::wire_state::direct_source(source)
                || block::wire_state::wire_power(source).is_some_and(|p| p > 0)
                || Self::repeater_emits(source, input.opposite())
                || (config.experimental_redstone_torches
                    && block::torch_state::emits_towards(source, input.opposite()))
                || (config.experimental_pressure_plates && block::plate_state::powered(source) == Some(true)),
        )
    }

    fn repeater_lock_at(
        &self,
        config: &crate::config::ServerConfig,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<bool> {
        block::repeater_state::side_lock(
            state,
            |side| {
                let neighbor = pos.relative(side);
                if !self.may_use(neighbor.chunk()) {
                    return None;
                }
                let state = self.chunks.block(neighbor)?;
                if state.is_valid() && state.block().name == "comparator" && !config.experimental_comparators
                {
                    Some(BlockState::AIR)
                } else {
                    Some(state)
                }
            },
            |side, source| self.comparator_strength_at(pos.relative(side), source, side.opposite()),
        )
    }

    fn repeater_due_at(
        &self,
        config: &crate::config::ServerConfig,
        pos: BlockPos,
        state: BlockState,
        scheduled: BlockState,
    ) -> Option<(BlockState, bool)> {
        // The scheduled power write may have become invalid even if the cached
        // lock flag is unchanged (for example after losing a border chunk).
        if self.repeater_lock_at(config, pos, state) != Some(false) {
            return None;
        }
        let rear = self.repeater_input(config, pos, state)?;
        Some((
            block::repeater_state::mature_transition(state, scheduled, rear)?,
            rear,
        ))
    }

    pub(super) fn apply_repeater_due(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        expected: BlockState,
        scheduled: BlockState,
    ) {
        let Some((next, rear)) = self.repeater_due_at(ctx.config, pos, expected, scheduled) else {
            return;
        };
        let forced_fall = (!rear && next.get("powered") == Some("true"))
            .then(|| block::repeater_state::transition(next, false))
            .flatten();
        if let Some((_, delay)) = forced_fall {
            // Reserve capacity before the latched short-pulse rise. If the
            // queue cannot guarantee the off edge, emit no pulse instead of
            // leaving an unsupported permanently powered output.
            if !self.buttons.can_schedule(pos) || ctx.tick.checked_add(delay).is_none() {
                return;
            }
        }
        let changes = [(pos, next)];
        if !self.change_blocks_raw(ctx, &changes, None) {
            return;
        }
        if let Some((released, delay)) = forced_fall {
            self.schedule_repeater(pos, next, released, ctx.tick, delay);
        }
        self.notify_block_changes(ctx, &changes);
    }

    fn refresh_repeaters(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        const SIDES: [Direction; 4] = [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ];
        if changed.is_empty() || changed.len() > 32 {
            return;
        }
        let mut candidates: Vec<_> = changed
            .iter()
            .flat_map(|&(pos, _)| std::iter::once(pos).chain(SIDES.into_iter().map(move |d| pos.relative(d))))
            .collect();
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        self.refresh_repeater_positions(ctx, candidates);
    }

    fn refresh_repeater_positions(
        &mut self,
        ctx: &Shared<'_>,
        candidates: impl IntoIterator<Item = BlockPos>,
    ) {
        for pos in candidates {
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.block(pos) else {
                continue;
            };
            if state.block().name != "repeater" {
                continue;
            }
            let Some(locked) = self.repeater_lock_at(ctx.config, pos, state) else {
                continue;
            };
            let Some(adjusted) = block::repeater_state::set_locked(state, locked) else {
                continue;
            };
            if adjusted != state && !self.change_blocks_raw(ctx, &[(pos, adjusted)], None) {
                continue;
            }
            let existing = self
                .buttons
                .peek(pos)
                .filter(|entry| entry.kind == super::button_queue::ReleaseKind::Repeater);
            if locked {
                if existing.is_some() {
                    self.cancel_button(pos);
                }
                continue;
            }
            // An admitted delayed rise survives a short input pulse; a queued
            // fall tests the rear only at maturity. Neither is extended by a
            // rear change, but a lock or exact-state mutation clears the event.
            if existing.is_some_and(|entry| entry.expected == adjusted) {
                continue;
            }
            if existing.is_some() {
                self.cancel_button(pos);
            }
            if let Some((replacement, delay)) = self
                .repeater_input(ctx.config, pos, adjusted)
                .and_then(|input| block::repeater_state::transition(adjusted, input))
            {
                self.schedule_repeater(pos, adjusted, replacement, ctx.tick, delay);
            }
        }
    }

    fn torch_support_power(
        &self,
        config: &crate::config::ServerConfig,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<bool> {
        let support = pos.relative(block::torch_state::support_direction(state)?);
        if !self.may_use(support.chunk()) {
            return None;
        }
        let block = self.chunks.block(support)?;
        let info = morecore_world::state::StateInfo::of(block.0);
        if !info.blocks_motion() || info.light_filter() != 15 || info.has_fluid() {
            return None;
        }
        let mut known = true;
        for side in Direction::ALL {
            let neighbor = support.relative(side);
            let observed = self
                .may_use(neighbor.chunk())
                .then(|| self.chunks.block(neighbor))
                .flatten();
            match observed {
                Some(control) if control.is_valid() => {
                    let toward = side.opposite();
                    if block::torch_state::powers_mount(control, toward)
                        || (config.experimental_pressure_plates
                            && block::plate_state::powers_mount(control, toward))
                        || (config.experimental_repeaters
                            && block::repeater_state::powers_toward(control, toward))
                    {
                        return Some(true);
                    }
                }
                _ => known = false,
            }
        }
        known.then_some(false)
    }

    pub(super) fn torch_target_at(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<(BlockState, u64)> {
        block::torch_state::transition(state, self.torch_support_power(ctx.config, pos, state)?)
    }

    fn refresh_torches(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        if changed.is_empty() || changed.len() > 32 {
            return;
        }
        // Controls and repeaters affect a torch through its mounting block.
        let mut candidates = Vec::new();
        for &(pos, _) in changed {
            candidates.push(pos);
            for side in Direction::ALL {
                let one = pos.relative(side);
                candidates.push(one);
                candidates.extend(
                    Direction::ALL
                        .into_iter()
                        .map(|direction| one.relative(direction)),
                );
            }
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.block(pos) else {
                continue;
            };
            if block::torch_state::support_direction(state).is_none() {
                continue;
            }
            let Some(powered) = self.torch_support_power(ctx.config, pos, state) else {
                continue;
            };
            let existing = self.buttons.peek(pos);
            if let Some((replacement, _)) = block::torch_state::transition(state, powered) {
                if existing.is_some_and(|e| e.expected == state && e.released == replacement) {
                    continue;
                }
                self.cancel_button(pos);
                self.schedule_torch(pos, state, replacement, ctx.tick);
            } else if existing.is_some_and(|e| e.kind == super::button_queue::ReleaseKind::Torch) {
                self.cancel_button(pos);
            }
        }
    }

    /// Re-evaluate the ordinary bounded dust graph for a committed comparator
    /// output, including analog-only changes with no powered-bit mutation.
    /// No synchronous comparator tick is run from here.
    pub(super) fn refresh_comparator_dust_outputs(
        &mut self,
        ctx: &Shared<'_>,
        changed: &[(BlockPos, BlockState)],
    ) {
        for batch in changed.chunks(32) {
            let mut bulbs = Vec::new();
            for &(origin, comparator) in batch {
                let Some(side) = block::comparator_state::output_direction(comparator) else {
                    continue;
                };
                let pos = origin.relative(side);
                if pos.chunk() != origin.chunk() || !self.may_use(pos.chunk()) {
                    continue;
                }
                let Some(state) = self.chunks.loaded_terrain_block(pos).filter(|s| s.is_valid()) else {
                    continue;
                };
                if ctx.config.experimental_direct_hopper_lock && state.block().name == "hopper" {
                    self.refresh_direct_hopper_at(ctx, pos, state);
                } else if ctx.config.experimental_direct_fence_gates
                    && morecore_data::block_has_tag(state.block_id(), "fence_gates")
                {
                    self.refresh_direct_gate_at(ctx, pos, state);
                } else if ctx.config.experimental_empty_pistons
                    && matches!(state.block().name, "piston" | "sticky_piston")
                {
                    self.try_arm_empty_piston(ctx, pos, false);
                } else if ctx.config.experimental_direct_wooden_trapdoors
                    && block::toggle_use::hand_openable_trapdoor(state)
                {
                    self.refresh_direct_hand_trapdoor_at(ctx, pos, state);
                } else if Self::direct_door_enabled(ctx, state) {
                    self.refresh_direct_door_at(ctx, pos, state);
                } else if Self::direct_bell_enabled(ctx, state) {
                    self.refresh_direct_mounted_bell(ctx, pos, state);
                } else if block::toggle_use::is_copper_bulb(state) {
                    let neighbors = Direction::ALL.map(|direction| {
                        let at = pos.relative(direction);
                        if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) {
                            Some(BlockState::AIR)
                        } else {
                            self.may_use(at.chunk())
                                .then(|| self.chunks.loaded_terrain_block(at))
                                .flatten()
                        }
                    });
                    if let Some(replacement) = self.refresh_direct_bulb_at(ctx, pos, state, neighbors) {
                        bulbs.push((pos, replacement));
                    }
                }
            }
            // A bulb feeding another comparator schedules its next output;
            // it does not recursively run a comparator update in this phase.
            self.refresh_comparators(ctx, &bulbs);
            let wire = if ctx.config.experimental_flat_wire {
                self.refresh_flat_wire(ctx, batch)
            } else {
                Vec::new()
            };
            if ctx.config.experimental_repeaters {
                self.refresh_repeaters(ctx, batch);
            }
            self.refresh_direct_lamps(ctx, batch);
            self.refresh_comparators(ctx, batch);
            for touched in wire.chunks(32) {
                if ctx.config.experimental_repeaters {
                    self.refresh_repeaters(ctx, touched);
                }
                self.refresh_comparators(ctx, touched);
                self.refresh_direct_lamps(ctx, touched);
            }
        }
    }

    fn refresh_flat_wire(
        &mut self,
        ctx: &Shared<'_>,
        changed: &[(BlockPos, BlockState)],
    ) -> Vec<(BlockPos, BlockState)> {
        use rustc_hash::FxHashSet;

        if changed.is_empty() || changed.len() > 32 {
            return Vec::new();
        }
        const SIDES: [Direction; 4] = [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ];
        let mut seeds: Vec<_> = changed
            .iter()
            .flat_map(|&(pos, _)| std::iter::once(pos).chain(SIDES.into_iter().map(move |d| pos.relative(d))))
            .collect();
        if ctx.config.experimental_sloped_wire {
            // A vertical change can remove an edge and separate both
            // components. Seed both floors, including diagonal wire ends.
            for &(pos, _) in changed {
                for vertical in [Direction::Up, Direction::Down] {
                    let neighbor = pos.relative(vertical);
                    seeds.push(neighbor);
                    seeds.extend(SIDES.into_iter().map(|side| neighbor.relative(side)));
                }
            }
        }
        seeds.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        seeds.dedup();

        let mut visited = FxHashSet::default();
        let mut budget = 256usize;
        let mut all_changes = Vec::new();
        for seed in seeds {
            if budget == 0 {
                break;
            }
            if visited.contains(&seed)
                || !self.may_use(seed.chunk())
                || !self.chunks.block(seed).is_some_and(block::wire_state::is_wire)
            {
                continue;
            }
            if let Some(edits) = self.solve_flat_wire(ctx, seed, &mut visited, &mut budget) {
                if !edits.is_empty() && self.change_blocks_raw(ctx, &edits, None) {
                    all_changes.extend(edits);
                }
            }
        }
        all_changes
    }

    fn solve_flat_wire(
        &self,
        ctx: &Shared<'_>,
        seed: BlockPos,
        visited: &mut rustc_hash::FxHashSet<BlockPos>,
        budget: &mut usize,
    ) -> Option<Vec<(BlockPos, BlockState)>> {
        let config = ctx.config;
        let allow_repeaters = config.experimental_repeaters;
        let allow_torches = config.experimental_redstone_torches;
        let allow_plates = config.experimental_pressure_plates;
        let allow_comparators = config.experimental_comparators;
        let allow_weighted = config.experimental_weighted_plates;
        let analog = allow_comparators || allow_weighted;
        let weighted_terminal = allow_weighted
            .then(|| BlockState::default_of("redstone_block"))
            .flatten();
        use super::wire_signal::{MAX_NODES, WireNode, solve, solve_with_direct_levels};
        use block::wire_state::{
            WireArm, apply_up_arms, direct_source, is_wire, shape_wire, shape_wire_with_comparators,
            shape_wire_with_devices, vertical_wire_route,
        };
        use rustc_hash::FxHashMap;
        const SIDES: [Direction; 4] = [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ];

        let mut positions = vec![seed];
        let mut indices = FxHashMap::default();
        indices.insert(seed, 0usize);
        visited.insert(seed);
        let mut old = Vec::new();
        let mut adjacencies = Vec::new();
        let mut up_arms = Vec::new();
        let mut nodes = Vec::new();
        let mut direct_levels = Vec::new();
        let mut i = 0;
        while i < positions.len() {
            *budget = budget.checked_sub(1)?;
            let pos = positions[i];
            old.push(self.chunks.block(pos)?);
            let mut neighbors = [BlockState::AIR; 4];
            let mut sources = [BlockState::AIR; 4];
            let mut edges = [None; 4];
            let mut routed = [None; 4];
            let mut upward = [false; 4];
            let mut direct_level = 0;
            for (k, side) in SIDES.into_iter().enumerate() {
                let other = pos.relative(side);
                if !self.may_use(other.chunk()) {
                    return None;
                }
                let state = self.chunks.block(other)?;
                if !state.is_valid() {
                    return None;
                }
                sources[k] = state;
                if let Some(level) = allow_weighted
                    .then(|| block::plate_state::weighted_power(state))
                    .flatten()
                {
                    // Weighted plates are side terminals for shape, but seed
                    // only their actual strength rather than a binary 15.
                    direct_level = direct_level.max(level);
                    neighbors[k] = weighted_terminal.unwrap_or(state);
                } else {
                    neighbors[k] = state;
                }
                if allow_comparators
                    && block::comparator_state::output_direction(state) == Some(side.opposite())
                {
                    // Unknown is not a level. Leave this component unchanged
                    // instead of fabricating either zero or full strength.
                    let strength = self.comparator_strength_at(other, state, side.opposite())?;
                    direct_level = direct_level.max(strength);
                }
                let adjacent_wire = if is_wire(state) {
                    Some(other)
                } else if config.experimental_sloped_wire {
                    vertical_wire_route(pos, side, |sample| {
                        if !(ctx.world.min_y()..=ctx.world.max_y()).contains(&sample.y) {
                            return Some(BlockState::AIR);
                        }
                        self.may_use(sample.chunk()).then(|| self.chunks.block(sample))?
                    })?
                    .map(|route| {
                        upward[k] = route.arm == WireArm::Up;
                        routed[k] = Some(route.pos);
                        route.pos
                    })
                } else {
                    None
                };
                if let Some(other) = adjacent_wire {
                    let index = if let Some(&known) = indices.get(&other) {
                        known
                    } else {
                        if positions.len() >= MAX_NODES {
                            return None;
                        }
                        let next = positions.len();
                        positions.push(other);
                        visited.insert(other);
                        indices.insert(other, next);
                        next
                    };
                    edges[k] = Some(index);
                }
            }
            nodes.push(WireNode {
                neighbours: edges,
                direct: SIDES.into_iter().zip(sources).any(|(side, source)| {
                    direct_source(source)
                        || (allow_repeaters && Self::repeater_emits(source, side.opposite()))
                        || (allow_torches && block::torch_state::emits_towards(source, side.opposite()))
                        || (allow_plates && block::plate_state::powered(source) == Some(true))
                }),
            });
            if analog {
                direct_levels.push(direct_level);
            }
            if config.experimental_sloped_wire {
                for (target, link) in neighbors.iter_mut().zip(routed) {
                    if let Some(link) = link {
                        // Only the shape sees vertical wires as connecting
                        // arms; direct emitters are still sampled at y.
                        *target = self.chunks.block(link)?;
                    }
                }
                up_arms.push(upward);
            }
            adjacencies.push(neighbors);
            i += 1;
        }
        let values = if analog {
            solve_with_direct_levels(&nodes, &direct_levels)?
        } else {
            solve(&nodes)?
        };
        let mut edits = Vec::new();
        for (i, &pos) in positions.iter().enumerate() {
            let state = if allow_comparators {
                shape_wire_with_comparators(
                    old[i],
                    adjacencies[i],
                    values[i],
                    allow_repeaters,
                    allow_torches,
                    allow_plates,
                    true,
                )
            } else if allow_repeaters || allow_torches || allow_plates {
                shape_wire_with_devices(
                    old[i],
                    adjacencies[i],
                    values[i],
                    allow_repeaters,
                    allow_torches,
                    allow_plates,
                )
            } else {
                shape_wire(old[i], adjacencies[i], values[i])
            }?;
            let state = if config.experimental_sloped_wire {
                apply_up_arms(state, up_arms[i])?
            } else {
                state
            };
            if state != old[i] {
                edits.push((pos, state));
            }
        }
        Some(edits)
    }

    fn refresh_campfire_hay_signal(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        const MAX_DIRECT_EDITS: usize = 32;
        if changed.len() > MAX_DIRECT_EDITS {
            return;
        }
        let mut edits = Vec::new();
        for &(floor, current) in changed {
            if !self.may_use(floor.chunk()) || self.chunks.loaded_terrain_block(floor) != Some(current) {
                continue;
            }
            let Some(y) = floor.y.checked_add(1).filter(|&y| y <= ctx.world.max_y()) else {
                continue;
            };
            let pos = BlockPos::new(floor.x, y, floor.z);
            if let Some(state) = self.chunks.loaded_terrain_block(pos)
                && let Some(next) = block::campfire_signal::update(state, Some(current))
            {
                edits.push((pos, next));
            }
        }
        edits.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        edits.dedup();
        if !edits.is_empty() {
            self.change_blocks_raw(ctx, &edits, None);
        }
    }

    pub(super) fn single_bubbles(ctx: &Shared<'_>) -> block::soul_bubble::Enabled {
        block::soul_bubble::Enabled {
            soul: ctx.config.experimental_single_soul_bubble,
            magma: ctx.config.experimental_single_magma_bubble,
        }
    }

    fn refresh_single_bubble(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        use super::button_queue::{ButtonRelease, ReleaseKind};
        use block::soul_bubble::{BUBBLE_DELAY_TICKS, create};

        if changed.len() > 32 {
            return;
        }
        let Some(due) = ctx.tick.checked_add(BUBBLE_DELAY_TICKS) else {
            return;
        };
        let mut candidates = Vec::new();
        for &(pos, current) in changed {
            if self.may_use(pos.chunk()) && self.chunks.loaded_terrain_block(pos) == Some(current) {
                candidates.extend([pos, pos.relative(Direction::Up), pos.relative(Direction::Down)]);
            }
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            if !(ctx.world.min_y() + 1..ctx.world.max_y()).contains(&pos.y) {
                continue;
            }
            let source = self.chunks.loaded_terrain_block(pos);
            let support = self.chunks.loaded_terrain_block(pos.relative(Direction::Down));
            let top = self.chunks.loaded_terrain_block(pos.relative(Direction::Up));
            let plan = source.zip(create(Self::single_bubbles(ctx), support, source, top));
            if self.buttons.peek(pos).is_some_and(|entry| {
                entry.kind == ReleaseKind::SoulBubble && plan != Some((entry.expected, entry.released))
            }) {
                self.cancel_button(pos);
            }
            if let Some((expected, released)) = plan {
                if self.buttons.peek(pos).is_none() {
                    self.schedule_button(ButtonRelease {
                        pos,
                        expected,
                        released,
                        due,
                        kind: ReleaseKind::SoulBubble,
                    });
                }
            }
        }
    }

    pub(super) fn covered_soil_replacement(
        &self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        state: BlockState,
    ) -> Option<BlockState> {
        let cover = self.chunks.loaded_terrain_block(pos.relative(Direction::Up));
        if ctx.config.experimental_dirt_path_cover
            && let Some(dirt) = block::dirt_path_cover::replacement(Some(state), cover)
        {
            return Some(dirt);
        }
        if ctx.config.experimental_farmland_stone_cover
            && let Some(dirt) = block::dirt_path_cover::farmland_replacement(state, cover)
            && self.players.len() <= 32
            && !self
                .players
                .iter()
                .any(|p| !p.removed && p.game_mode != GameMode::Spectator && overlaps(p, pos))
        {
            return Some(dirt);
        }
        None
    }

    fn refresh_soil_cover(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        use super::button_queue::{ButtonRelease, ReleaseKind};
        use block::dirt_path_cover::CONVERSION_TICKS;

        if changed.len() > 32 {
            return;
        }
        let Some(due) = ctx.tick.checked_add(CONVERSION_TICKS) else {
            return;
        };
        let mut candidates = Vec::new();
        for &(pos, current) in changed {
            if self.may_use(pos.chunk()) && self.chunks.loaded_terrain_block(pos) == Some(current) {
                candidates.extend([pos, pos.relative(Direction::Down)]);
            }
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            let plan = self.chunks.loaded_terrain_block(pos).and_then(|state| {
                self.covered_soil_replacement(ctx, pos, state)
                    .map(|dirt| (state, dirt))
            });
            let pending = self.buttons.peek(pos);
            if let Some((expected, released)) = plan {
                if pending.is_none() {
                    self.schedule_button(ButtonRelease {
                        pos,
                        expected,
                        released,
                        due,
                        kind: ReleaseKind::DirtPathCover,
                    });
                }
            } else if pending.is_some_and(|entry| entry.kind == ReleaseKind::DirtPathCover) {
                self.cancel_button(pos);
            }
        }
    }

    fn refresh_snowy_ground(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        if changed.len() > 32 {
            return;
        }
        let loaded = |p: BlockPos| {
            (self.may_use(p.chunk()) && (ctx.world.min_y()..=ctx.world.max_y()).contains(&p.y))
                .then(|| self.chunks.loaded_terrain_block(p))
                .flatten()
        };
        let mut edits = Vec::new();
        for &(pos, current) in changed {
            if loaded(pos) != Some(current) {
                continue;
            }
            // Direct replacement of the soil or of its cover, no fanout.
            for floor in [pos, pos.relative(Direction::Down)] {
                if let Some(state) = loaded(floor)
                    && let Some(snowy) =
                        block::snowy_ground::updated(state, loaded(floor.relative(Direction::Up)))
                {
                    edits.push((floor, snowy));
                }
            }
        }
        edits.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        edits.dedup();
        if !edits.is_empty() {
            self.change_blocks_raw(ctx, &edits, None);
        }
    }

    fn refresh_neighbor_connections(&mut self, ctx: &Shared<'_>, changed: &[(BlockPos, BlockState)]) {
        const SIDES: [Direction; 4] = [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ];
        // Current placement/break operations are small. Bulk effects are not simulated here.
        if changed.is_empty() || changed.len() > 32 {
            return;
        }
        let mut candidates = Vec::with_capacity(changed.len() * 6);
        for &(pos, _) in changed {
            candidates.push(pos);
            candidates.extend(SIDES.into_iter().map(|side| pos.relative(side)));
            candidates.push(pos.relative(Direction::Down)); // A wall reacts to its cap.
        }
        candidates.sort_unstable_by_key(|pos| (pos.x, pos.y, pos.z));
        candidates.dedup();
        for pos in candidates {
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let resolved = if ctx.config.experimental_pane_slab_faces {
                self.chunks.loaded_terrain_block(pos)
            } else {
                self.chunks.block(pos)
            };
            let Some(state) = resolved else {
                continue;
            };
            let name = state.block().name;
            if name == "pale_moss_carpet" {
                let read = |at: BlockPos| {
                    (at.chunk() == pos.chunk() && (ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y))
                        .then(|| self.chunks.loaded_terrain_block(at))
                        .flatten()
                };
                let lower = if state.get("bottom") == Some("true") {
                    pos
                } else {
                    pos.relative(Direction::Down)
                };
                let upper = lower.relative(Direction::Up);
                let lower_ring = SIDES.map(|direction| lower.relative(direction));
                let upper_ring = SIDES.map(|direction| upper.relative(direction));
                let pair_edit = || {
                    if !changed.iter().any(|(at, next)| {
                        next.is_air() && (lower_ring.contains(at) || upper_ring.contains(at))
                    }) {
                        return None;
                    }
                    block::pale_moss_pair_after_wall_loss(
                        read(lower)?,
                        read(upper)?,
                        read(lower.relative(Direction::Down)),
                        lower_ring.map(read),
                        upper_ring.map(read),
                    )
                };
                if let Some((new_base, new_top)) = pair_edit() {
                    self.change_blocks_raw(ctx, &[(lower, new_base), (upper, new_top)], None);
                    continue;
                }
                if let Some(new) = block::pale_moss_low_sides(
                    state,
                    read(pos.relative(Direction::Down)),
                    read(pos.relative(Direction::Up)),
                    SIDES.map(|direction| read(pos.relative(direction))),
                ) {
                    self.change_blocks_raw(ctx, &[(pos, new)], None);
                }
                continue;
            }
            let is_fence = name.ends_with("_fence");
            let is_pane = block::pane_connections::is_pane_or_bars(state);
            let is_stair = name.ends_with("_stairs");
            let is_wall = name.ends_with("_wall");
            let is_gate = name.ends_with("_fence_gate");
            if !is_fence && !is_pane && !is_stair && !is_wall && !is_gate {
                continue;
            }
            let neighbors = SIDES.map(|direction| {
                let other = pos.relative(direction);
                self.may_use(other.chunk())
                    .then(|| {
                        if is_pane && ctx.config.experimental_pane_slab_faces {
                            self.chunks.loaded_terrain_block(other)
                        } else {
                            self.chunks.block(other)
                        }
                    })
                    .flatten()
            });
            let planned = if is_fence {
                block::fence_connections::connected_fence(state, neighbors)
            } else if is_pane {
                block::pane_connections::connected_pane(
                    state,
                    neighbors,
                    ctx.config.experimental_pane_slab_faces,
                )
            } else if is_stair {
                block::stair_connections::connected_stair(state, neighbors)
            } else if is_gate {
                block::wall_connections::connected_gate(state, neighbors)
            } else {
                block::wall_connections::connected_wall(
                    state,
                    neighbors,
                    self.chunks.block(pos.relative(Direction::Up)),
                )
            };
            if let Some(new) = planned.filter(|s| *s != state) {
                // These shapes use neighbor kinds, facings and caps, not reciprocal
                // arm bits. Do not recurse or fabricate states in unloaded chunks.
                self.change_blocks_raw(ctx, &[(pos, new)], None);
            }
        }
    }

    pub(super) fn change_blocks_raw(
        &mut self,
        ctx: &Shared<'_>,
        changes: &[(BlockPos, BlockState)],
        broken_by: Option<PlayerId>,
    ) -> bool {
        if !self.can_change_blocks_raw(ctx, changes) {
            return false;
        }
        for &(pos, new) in changes {
            let old = match self.set_block(pos, new, ctx) {
                Some(old) if old != new => old,
                _ => continue,
            };
            self.publish_block_change(ctx, pos, old, new, broken_by);
        }
        true
    }

    fn can_change_blocks_raw(&self, ctx: &Shared<'_>, changes: &[(BlockPos, BlockState)]) -> bool {
        !changes.iter().any(|(pos, new)| {
            let old = self.chunks.block(*pos);
            let protected_pair = ctx.config.experimental_double_chests
                && old
                    .and_then(block::chest_pair::adjacent_half)
                    .is_some_and(|side| {
                        let partner = pos.relative(side);
                        !self.may_use(partner.chunk())
                            || self.chunks.block(partner).is_none()
                            || self.chests.contains_key(&partner)
                    });
            !self.can_change_block(*pos, ctx)
                || ((self.chests.contains_key(pos) || protected_pair) && old != Some(*new))
        })
    }

    fn observe_committed_cell(
        &mut self,
        ctx: &Shared<'_>,
        changed: BlockPos,
        old: BlockState,
        new: BlockState,
    ) {
        use super::block::observer_state::Pulse;

        if let Some(retired) = self.observers.invalidate(changed, old, new) {
            self.release_observer_pin(changed, retired);
        }
        for side in Direction::ALL {
            let observer = changed.relative(side);
            // The committed front edit is already authoritative in this
            // region. A pulse only revalidates the observer itself: its holder
            // is pinned and carries the debt if ownership subsequently splits.
            // Never open terrain or deliver to a different region here.
            if !self.may_use(observer.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.loaded_terrain_block(observer) else {
                continue;
            };
            let Some(pulse) = Pulse::on_front_change(observer, state, changed, old, new, ctx.tick) else {
                continue;
            };
            self.observers
                .arm(&ctx.world.observer_budget, observer, pulse, || {
                    self.chunks.pin_simulation(observer.chunk())
                });
        }
    }

    fn release_observer_pin(
        &mut self,
        pos: BlockPos,
        retired: super::block::pulse_queue::Retired<super::world::SimulationPin>,
    ) {
        if let Err(debt) = retired.release(|pin| self.chunks.release_simulation(pin)) {
            self.observer_retirements.push((pos, debt));
        }
    }

    pub(super) fn tick_observer_pulses(&mut self, ctx: &Shared<'_>) {
        for (pos, retired) in std::mem::take(&mut self.observer_retirements) {
            self.release_observer_pin(pos, retired);
        }
        use super::block::observer_state::{Pulse, facing};
        let mut observers = std::mem::take(&mut self.observers);
        let mut rises = Vec::new();
        let mut receivers = Vec::new();
        for pos in observers.due(ctx.tick) {
            let loaded = self
                .may_use(pos.chunk())
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten();
            if let Some(retired) = observers.advance(pos, ctx.tick, loaded, |expected, state| {
                if self.chunks.loaded_terrain_block(pos) != Some(expected)
                    || self.set_block(pos, state, ctx) != Some(expected)
                {
                    return false;
                }
                // Do not feed the edge through normal edit discovery: it
                // would invalidate the source's pending off transition.
                self.publish_pulsed_block(ctx, pos, state);
                if ctx.config.experimental_direct_redstone {
                    if let Some(direction) = facing(state) {
                        let rear = pos.relative(direction.opposite());
                        if block::observer_state::interior_receiver(rear) {
                            receivers.push((rear, pos));
                        }
                    }
                }
                if state.get("powered") == Some("true") {
                    rises.push((pos, expected, state));
                }
                true
            }) {
                self.release_observer_pin(pos, retired);
            }
        }
        self.observers = observers;
        // The entire receiver neighborhood is in the observer chunk retained by
        // its active pulse. Process both committed edges after restoring the
        // queue, before this region can unload or transfer any chunk.
        receivers.sort_unstable_by_key(|(pos, _)| (pos.x, pos.y, pos.z));
        let mut bulbs = Vec::new();
        for same in receivers.chunk_by(|a, b| a.0 == b.0) {
            let pos = same[0].0;
            if !self.may_use(pos.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.loaded_terrain_block(pos).filter(|s| s.is_valid()) else {
                continue;
            };
            if Self::direct_bell_enabled(ctx, state) {
                self.refresh_direct_mounted_bell(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_direct_hopper_lock && state.block().name == "hopper" {
                self.refresh_direct_hopper_at(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_direct_fence_gates
                && morecore_data::block_has_tag(state.block_id(), "fence_gates")
            {
                self.refresh_direct_gate_at(ctx, pos, state);
                continue;
            }
            if ctx.config.experimental_empty_pistons && state.block().name == "piston" {
                self.try_arm_empty_piston(ctx, pos, true);
                continue;
            }
            if ctx.config.experimental_comparators
                && let Some(input) = block::comparator_state::input_direction(state)
            {
                let input = pos.relative(input);
                if same.iter().any(|&(_, source)| source == input) {
                    self.schedule_direct_observer_comparator(ctx.tick, pos, state);
                }
                continue;
            }
            if ctx.config.experimental_repeaters
                && let Some(input) = block::repeater_state::input_direction(state)
            {
                let input = pos.relative(input);
                if same.iter().any(|&(_, source)| source == input) {
                    self.refresh_repeater_positions(ctx, [pos]);
                }
                continue;
            }
            if state.block().name == "redstone_lamp" {
                self.try_hold_observer_lamp(ctx, pos, state);
                continue;
            }
            let bulb = block::toggle_use::is_copper_bulb(state);
            if !bulb && state.block().name != "note_block" {
                continue;
            }
            let neighbors = Direction::ALL.map(|side| {
                let at = pos.relative(side);
                if (ctx.world.min_y()..=ctx.world.max_y()).contains(&at.y) {
                    self.chunks.loaded_terrain_block(at)
                } else {
                    Some(BlockState::AIR)
                }
            });
            if bulb {
                if let Some(replacement) = self.refresh_direct_bulb_at(ctx, pos, state, neighbors) {
                    bulbs.push((pos, replacement));
                }
            } else {
                self.refresh_direct_note_at(ctx, pos, state, neighbors);
            }
        }
        for batch in bulbs.chunks(32) {
            self.refresh_comparators(ctx, batch);
        }
        // Straight, same-facing chains are acyclic. Only the leading edge
        // arms one new pulse, after the current due batch; no generic power
        // propagation or terrain loads. The usual admission cap and pin apply.
        for (pos, old, new) in rises {
            let Some(direction) = facing(new) else {
                continue;
            };
            let rear = pos.relative(direction.opposite());
            if !self.may_use(rear.chunk()) {
                continue;
            }
            let Some(state) = self.chunks.loaded_terrain_block(rear) else {
                continue;
            };
            if facing(state) != Some(direction) {
                continue;
            }
            if let Some(pulse) = Pulse::on_front_change(rear, state, pos, old, new, ctx.tick) {
                self.observers.arm(&ctx.world.observer_budget, rear, pulse, || {
                    self.chunks.pin_simulation(rear.chunk())
                });
            }
        }
    }

    fn publish_pulsed_block(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) {
        let chunk = pos.chunk();
        let update = BlockUpdate { pos, state: state.0 };
        let mut frames = Frames::new(&update, ctx.encoder);
        for p in &mut self.players {
            if p.removed
                || !p.view.sent.contains(&chunk)
                || (p.version == ProtocolVersion::V1_16_5 && !(0..256).contains(&pos.y))
            {
                continue;
            }
            if let Some(frame) = frames.get(p.version) {
                p.conn.send_frame(frame);
            }
        }
    }

    fn publish_block_change(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        old: BlockState,
        new: BlockState,
        broken_by: Option<PlayerId>,
    ) {
        self.cancel_button(pos);
        if let Some(stroke) = self.pistons.take(pos) {
            self.retire_piston(stroke);
        }
        self.publish_block_change_after_timer(ctx, pos, old, new, broken_by);
    }

    fn publish_block_change_after_timer(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        old: BlockState,
        new: BlockState,
        broken_by: Option<PlayerId>,
    ) {
        self.retire_observer_lamp(pos);
        let chunk = pos.chunk();
        let center = [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y) + 0.5,
            f64::from(pos.z) + 0.5,
        ];
        let update = BlockUpdate { pos, state: new.0 };
        let effect = BlockDestroyEffect { pos, state: old.0 };
        let mut updates = Frames::new(&update, ctx.encoder);
        let mut effects = Frames::new(&effect, ctx.encoder);
        for p in &mut self.players {
            if p.mining.target() == Some(pos) || p.pickaxe_mining.target() == Some(pos) {
                p.cancel_mining();
            }
            if !p.view.sent.contains(&chunk) {
                continue;
            }
            if p.version == ProtocolVersion::V1_16_5 && !(0..256).contains(&pos.y) {
                continue;
            }
            if let Some(f) = updates.get(p.version) {
                p.conn.send_frame(f);
            }
            let near =
                (0..3).map(|k| (p.pos[k] - center[k]).powi(2)).sum::<f64>() < EFFECT_RANGE * EFFECT_RANGE;
            if broken_by.is_some_and(|id| id != p.id) && near {
                if let Some(f) = effects.get(p.version) {
                    p.conn.send_frame(f);
                }
            }
        }
        if ctx.config.experimental_observer_pulses
            && !ctx.config.persistent_world
            && ctx.world.dimension == morecore_types::Dimension::Overworld
            && old != new
        {
            self.observe_committed_cell(ctx, pos, old, new);
        }
    }

    fn broadcast_placement_sound(
        &mut self,
        ctx: &Shared<'_>,
        actor: PlayerId,
        pos: BlockPos,
        state: BlockState,
    ) {
        let Some(sound) = block::place_sound::place_sound(state) else {
            return;
        };
        self.broadcast_predicted_block_sound(ctx, actor, pos, sound, 0.8);
    }

    fn broadcast_predicted_block_sound(
        &mut self,
        ctx: &Shared<'_>,
        actor: PlayerId,
        pos: BlockPos,
        sound: &str,
        pitch: f32,
    ) {
        // At unit volume vanilla's ordinary block sound travels 16 blocks.
        const RADIUS_SQUARED: f64 = 16.0 * 16.0;
        let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
        let chunk = pos.chunk();
        let event = BlockSound {
            sound,
            pos,
            volume: 1.0,
            pitch,
            // A stable per-action variation input for modern clients.
            seed: pos.pack() ^ ctx.tick.rotate_left(21) as i64 ^ actor.rotate_left(9) as i64,
        };
        let mut frames = Frames::new(&event, ctx.encoder);
        for observer in &mut self.players {
            if observer.id == actor
                || observer.removed
                || !observer.view.sent.contains(&chunk)
                || (observer.version == ProtocolVersion::V1_16_5 && !(0..256).contains(&pos.y))
            {
                continue;
            }
            let distance_squared: f64 = observer
                .pos
                .into_iter()
                .zip(center)
                .map(|(x, target)| (x - target).powi(2))
                .sum();
            if distance_squared >= RADIUS_SQUARED {
                continue;
            }
            if let Some(frame) = frames.get(observer.version) {
                observer.conn.send_frame(frame);
            }
        }
    }

    fn chest_layout(&self, p: &Player, pos: BlockPos, allow_double: bool) -> Option<Option<[BlockPos; 2]>> {
        use block::chest_pair::{adjacent_half, clear_lid, verify_pair};
        if p.removed
            || !p.vitals.is_alive()
            || p.game_mode == GameMode::Spectator
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || !p.view.sent.contains(&pos.chunk())
            || !self.may_use(pos.chunk())
            || !can_reach(p, pos)
            || !self
                .chunks
                .block(pos.relative(Direction::Up))
                .is_some_and(clear_lid)
        {
            return None;
        }
        let state = self.chunks.block(pos)?;
        if state.block().name != "chest" {
            return None;
        }
        if state.get("type") == Some("single") {
            return Some(None);
        }
        if !allow_double {
            return None;
        }
        let other_pos = pos.relative(adjacent_half(state)?);
        if !self.may_use(other_pos.chunk())
            || !p.view.sent.contains(&other_pos.chunk())
            || !self
                .chunks
                .block(other_pos.relative(Direction::Up))
                .is_some_and(clear_lid)
        {
            return None;
        }
        verify_pair(pos, state, other_pos, self.chunks.block(other_pos)?).map(Some)
    }

    fn chest_accessible(&self, p: &Player, view: &super::chest_view::ChestView) -> bool {
        self.chest_layout(p, view.pos, view.pair.is_some()) == Some(view.pair)
    }

    fn refresh_chest_pairs(
        &mut self,
        ctx: &Shared<'_>,
        changed: &[(BlockPos, BlockState)],
        unpaired_chest: Option<BlockPos>,
    ) {
        use block::chest_pair::{adjacent_half, pair, reset_single, verify_pair};
        const SIDES: [Direction; 4] = [
            Direction::North,
            Direction::East,
            Direction::South,
            Direction::West,
        ];
        if changed.len() > 32 {
            return;
        }
        for &(pos, _) in changed {
            // Repair a known missing half after a successful edit (never when unloaded).
            for side in SIDES {
                let other = pos.relative(side);
                if !self.may_use(other.chunk()) || self.chests.contains_key(&other) {
                    continue;
                }
                let Some(state) = self.chunks.block(other) else {
                    continue;
                };
                if adjacent_half(state) != Some(side.opposite()) {
                    continue;
                }
                let Some(candidate) = self.chunks.block(pos) else {
                    continue;
                };
                if verify_pair(other, state, pos, candidate).is_none() {
                    if let Some(single) = reset_single(state) {
                        self.change_blocks_raw(ctx, &[(other, single)], None);
                    }
                }
            }

            // Sneaking placement against a vertical face leaves this chest
            // single; still execute orphan repair and every unrelated update.
            if unpaired_chest == Some(pos) {
                continue;
            }

            // Only join an actually changed single chest, and never guess between two neighbors.
            let Some(state) = self.chunks.block(pos) else {
                continue;
            };
            if state.block().name != "chest"
                || state.get("type") != Some("single")
                || self.chests.contains_key(&pos)
            {
                continue;
            }
            let mut candidates = SIDES.into_iter().filter_map(|side| {
                let other = pos.relative(side);
                if !self.may_use(other.chunk()) || self.chests.contains_key(&other) {
                    return None;
                }
                pair(pos, state, other, self.chunks.block(other)?)
            });
            let one = candidates.next();
            if let Some(edits) = one.filter(|_| candidates.next().is_none()) {
                self.change_blocks_raw(ctx, &edits, None);
            }
        }
    }

    fn projected_menu_accessible(&self, p: &Player, pos: BlockPos, name: &str) -> bool {
        !p.removed
            && p.vitals.is_alive()
            && matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
            && p.awaiting_teleport.is_none()
            && !p.dimension_switch_pending
            && can_reach(p, pos)
            && self.may_use(pos.chunk())
            && p.view.sent.contains(&pos.chunk())
            && self
                .chunks
                .loaded_terrain_block(pos)
                .is_some_and(|block| block.block().name == name)
    }

    fn try_open_workbench(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        use super::{chest_view::next_window_id, workbench::Workbench};
        use morecore_protocol::packets::play::OpenCraftingScreen;
        let p = &self.players[i];
        if !self.projected_menu_accessible(p, pos, "crafting_table")
            || !self.may_interact_at(ctx, i, pos)
            || p.rejected_inventory_action.is_some()
        {
            return false;
        }
        let Some(backpack) = p.inventory.workbench_backpack() else {
            return false;
        };
        if backpack
            .iter()
            .flatten()
            .any(|stack| morecore_data::remap::item_substituted(p.version, stack.item))
        {
            return false;
        }
        let p = &mut self.players[i];
        p.close_chest(true);
        p.cancel_mining();
        p.cancel_eating();
        let _ = p.inventory.take_changes();
        let window_id = next_window_id(p.last_chest_window);
        p.last_chest_window = window_id;
        p.open_workbench = Some(Box::new(Workbench::for_version(
            window_id, pos, backpack, p.version,
        )));
        p.conn.send(&OpenCraftingScreen {
            window_id,
            title: Text::translatable("container.crafting", Vec::new()),
        });
        Self::send_workbench_snapshot(p);
        true
    }

    pub(super) fn validate_workbenches(&mut self) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            if let Some(view) = &p.open_workbench {
                if !self.projected_menu_accessible(p, view.pos, "crafting_table")
                    || p.inventory.workbench_backpack().as_ref() != Some(&view.backpack)
                {
                    let p = &mut self.players[i];
                    p.close_workbench(true);
                    Self::send_plain_inventory_snapshot(p);
                }
            }
        }
    }

    fn send_workbench_snapshot(p: &mut Player) {
        use morecore_protocol::packets::play::{SetContainerContent, SetContainerSlot};
        let Some(view) = p.open_workbench.as_mut() else {
            return;
        };
        view.state_id = (view.state_id + 1) & 0x7fff;
        let window_id = view.window_id;
        let state_id = view.state_id;
        let (slots, carried) = view.contents();
        p.conn.send(&SetContainerContent {
            window_id,
            state_id,
            slots: &slots,
            carried,
        });
        if p.version == ProtocolVersion::V1_16_5 {
            p.conn.send(&SetContainerSlot {
                window_id: -1,
                state_id,
                slot: -1,
                item: carried,
            });
        }
    }

    pub(super) fn handle_workbench_click(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        click: morecore_protocol::packets::play::ContainerClick,
    ) {
        use morecore_protocol::packets::play::ContainerAck;
        let p = &self.players[i];
        let Some(view) = p.open_workbench.as_ref() else {
            return;
        };
        if click.window != i32::from(view.window_id) {
            return;
        }
        if !self.projected_menu_accessible(p, view.pos, "crafting_table")
            || p.inventory.workbench_backpack().as_ref() != Some(&view.backpack)
        {
            let p = &mut self.players[i];
            p.close_workbench(true);
            Self::send_plain_inventory_snapshot(p);
            return;
        }
        let wire_ok = if p.version == ProtocolVersion::V1_16_5 {
            click.action.is_some() && click.state_id.is_none()
        } else {
            click.action.is_none() && click.state_id == Some(view.state_id)
        };
        let outside = click.mode == 0 && click.slot == -999 && matches!(click.button, 0 | 1);
        let throw_result = (click.mode, click.slot, click.button) == (4, 0, 0);
        let throw_grid = click.mode == 4 && (1..=9).contains(&click.slot) && matches!(click.button, 0 | 1);
        let throw_backpack =
            click.mode == 4 && (10..=45).contains(&click.slot) && matches!(click.button, 0 | 1);
        let ground_action = outside || throw_result || throw_grid || throw_backpack;
        let prepared = if ground_action
            && wire_ok
            && view.legacy_rejection.is_none()
            && ctx.config.experimental_ground_drops
        {
            let plan = if throw_result {
                view.throw_result_plan()
            } else if throw_grid {
                view.throw_grid_plan(click.slot, click.button == 1)
            } else if throw_backpack {
                view.throw_backpack_plan(click.slot, click.button == 1)
            } else {
                view.drop_cursor_plan(click.button == 0)
            };
            plan.and_then(|(stack, edit)| self.plain_drop_entity(ctx, i, stack).map(|entity| (entity, edit)))
        } else {
            None
        };
        let mut spawned = None;
        let p = &mut self.players[i];
        let Some(view) = p.open_workbench.as_mut() else {
            return;
        };
        let accepted = wire_ok
            && view.legacy_rejection.is_none()
            && if ground_action {
                prepared.is_some_and(|(entity, edit)| {
                    if !p
                        .inventory
                        .apply_workbench_backpack(&view.backpack, &edit.backpack)
                    {
                        return false;
                    }
                    view.adopt(edit);
                    let _ = p.inventory.take_changes();
                    spawned = Some(entity);
                    true
                })
            } else if click.mode == 0 && click.slot != 0 && !view.has_output_cursor() {
                matches!(click.button, 0 | 1) && view.pickup(click.slot, click.button)
            } else if click.mode == 1 && click.slot != 0 {
                matches!(click.button, 0 | 1)
                    && if click.slot <= 9 {
                        view.shift_return_grid(click.slot)
                    } else {
                        view.shift_stage_grid(click.slot)
                    }
            } else if click.mode == 2 && click.slot != 0 {
                view.hotbar_grid(click.slot, click.button)
            } else {
                let edit = match (click.mode, click.button, click.slot) {
                    (0 | 1, 0 | 1, 0) => view.craft_plan(click.mode == 0),
                    (2, 0..=8, 0) => view.craft_into_hotbar(click.button),
                    (0, 0 | 1, slot) => view.place_output_plan(slot, click.button == 1),
                    _ => None,
                };
                edit.is_some_and(|edit| {
                    let numbered_shovel = ctx.config.experimental_survival_path_flatten
                        && p.game_mode == GameMode::Survival
                        && matches!((click.mode, click.button, click.slot), (2, 0..=8, 0))
                        && view.contents().0[0].is_some_and(|result| {
                            morecore_data::item_by_name("wooden_shovel") == Some(result.item)
                        });
                    let committed = if numbered_shovel {
                        p.inventory
                            .apply_numbered_shovel_craft(&view.backpack, &edit, click.button as usize)
                    } else {
                        p.inventory
                            .apply_workbench_backpack(&view.backpack, &edit.backpack)
                    };
                    if committed {
                        view.adopt(edit);
                        let _ = p.inventory.take_changes();
                        true
                    } else {
                        false
                    }
                })
            };
        if let Some(action) = click.action {
            if !accepted && view.legacy_rejection.is_none() {
                view.legacy_rejection = Some(action);
            }
            p.conn.send(&ContainerAck {
                window: view.window_id as i8,
                action,
                accepted,
            });
        }
        Self::send_workbench_snapshot(p);
        if let Some(entity) = spawned {
            self.add_ground_item(entity);
        }
    }

    fn try_open_furnace(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        use super::{chest_view::next_window_id, furnace::Furnace};
        use morecore_protocol::packets::play::OpenFurnaceScreen;

        let p = &self.players[i];
        if !self.projected_menu_accessible(p, pos, "furnace")
            || !self.may_interact_at(ctx, i, pos)
            || p.rejected_inventory_action.is_some()
            || self
                .players
                .iter()
                .any(|other| other.open_furnace.as_ref().is_some_and(|view| view.pos == pos))
        {
            return false;
        }
        let Some(backpack) = p.inventory.workbench_backpack() else {
            return false;
        };
        if backpack
            .iter()
            .flatten()
            .any(|stack| morecore_data::remap::item_substituted(p.version, stack.item))
        {
            return false;
        }
        let stamp = if ctx.config.experimental_furnace_retain_heat {
            self.chunks.light_status(pos.chunk()).map(|status| status.stamp)
        } else {
            None
        };
        let saved_heat = stamp.and_then(|_| self.chunks.take_furnace_heat(pos));
        let p = &mut self.players[i];
        p.close_chest(true);
        p.cancel_mining();
        p.cancel_eating();
        let _ = p.inventory.take_changes();
        let window_id = next_window_id(p.last_chest_window);
        p.last_chest_window = window_id;
        let mut view = Furnace::new(window_id, pos, backpack);
        view.shift_whole_input = ctx.config.experimental_furnace_shift_stack;
        view.terrain_stamp = stamp;
        if let Some(saved) = saved_heat {
            view.restore_heat(saved, ctx.tick);
        }
        p.open_furnace = Some(Box::new(view));
        p.conn.send(&OpenFurnaceScreen {
            window_id,
            title: Text::translatable("container.furnace", Vec::new()),
        });
        Self::send_furnace_snapshot(p);
        Self::send_furnace_progress(p, ctx.tick);
        true
    }

    fn send_furnace_snapshot(p: &mut Player) {
        use morecore_protocol::packets::play::{SetContainerContent, SetContainerSlot};
        let Some(view) = p.open_furnace.as_mut() else {
            return;
        };
        view.state_id = (view.state_id + 1) & 0x7fff;
        let (slots, carried) = view.contents();
        p.conn.send(&SetContainerContent {
            window_id: view.window_id,
            state_id: view.state_id,
            slots: &slots,
            carried,
        });
        if p.version == ProtocolVersion::V1_16_5 {
            p.conn.send(&SetContainerSlot {
                window_id: -1,
                state_id: view.state_id,
                slot: -1,
                item: carried,
            });
        }
    }

    fn send_furnace_progress(p: &mut Player, tick: u64) {
        use morecore_protocol::packets::play::SetContainerProperty;
        let Some(view) = p.open_furnace.as_mut() else {
            return;
        };
        let properties = view.properties(tick);
        let last = view.last_properties;
        if properties[2] % 5 != 0
            || last == Some(properties)
            || (properties[2] == 0
                && properties[0] > 0
                && properties[0] % 5 != 0
                && last.is_some_and(|old| old[0] > 0 && old[2] == 0))
        {
            return;
        }
        for (index, value) in properties.into_iter().enumerate() {
            if view.last_properties.is_none_or(|old| old[index] != value) {
                p.conn.send(&SetContainerProperty {
                    window_id: view.window_id,
                    property: index as i16,
                    value,
                });
            }
        }
        view.last_properties = Some(properties);
    }

    fn furnace_projection_current(&self, player: &Player, view: &super::furnace::Furnace) -> bool {
        self.projected_menu_accessible(player, view.pos, "furnace")
            && self.chunks.furnace_stamp_is_current(view.pos, view.terrain_stamp)
            && player.inventory.workbench_backpack().as_ref() == Some(&view.backpack)
    }

    pub(super) fn tick_furnaces(&mut self, tick: u64) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let Some(view) = p.open_furnace.as_ref() else {
                continue;
            };
            if !self.furnace_projection_current(p, view) {
                let p = &mut self.players[i];
                p.close_furnace(true);
                Self::send_plain_inventory_snapshot(p);
                continue;
            }
            let p = &mut self.players[i];
            let Some(view) = p.open_furnace.as_mut() else {
                continue;
            };
            if let Some(done) = view.tick(tick) {
                if !p
                    .inventory
                    .apply_workbench_backpack(&view.backpack, &done.backpack)
                {
                    p.close_furnace(true);
                    Self::send_plain_inventory_snapshot(p);
                    continue;
                }
                view.adopt(done);
                let _ = p.inventory.take_changes();
                Self::send_furnace_snapshot(p);
            }
            Self::send_furnace_progress(p, tick);
        }
    }

    pub(super) fn handle_furnace_click(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        click: morecore_protocol::packets::play::ContainerClick,
    ) {
        use morecore_protocol::packets::play::ContainerAck;
        let p = &self.players[i];
        let Some(view) = p.open_furnace.as_ref() else {
            return;
        };
        if click.window != i32::from(view.window_id) {
            return;
        }
        if !self.furnace_projection_current(p, view) {
            let p = &mut self.players[i];
            p.close_furnace(true);
            Self::send_plain_inventory_snapshot(p);
            return;
        }
        let wire_ok = if p.version == ProtocolVersion::V1_16_5 {
            click.action.is_some() && click.state_id.is_none()
        } else {
            click.action.is_none() && click.state_id == Some(view.state_id)
        };
        let drop = super::furnace::Furnace::is_drop_click(click.mode, click.slot, click.button);
        let prepared =
            if drop && wire_ok && view.legacy_rejection.is_none() && ctx.config.experimental_ground_drops {
                view.drop_click_plan(click.mode, click.slot, click.button)
                    .and_then(|(stack, edit)| {
                        self.plain_drop_entity(ctx, i, stack).map(|entity| (entity, edit))
                    })
            } else {
                None
            };
        let mut spawned = None;
        let p = &mut self.players[i];
        let Some(view) = p.open_furnace.as_mut() else {
            return;
        };
        let accepted = wire_ok && view.legacy_rejection.is_none() && {
            if drop {
                prepared.is_some_and(|(entity, edit)| {
                    if !p
                        .inventory
                        .apply_workbench_backpack(&view.backpack, &edit.backpack)
                    {
                        return false;
                    }
                    view.adopt_drop_click(edit);
                    let _ = p.inventory.take_changes();
                    spawned = Some(entity);
                    true
                })
            } else {
                let edit = match (click.mode, click.slot) {
                    (2, 2) => Some(view.hotbar_output_plan(click.button)),
                    (0, _) if view.output_on_cursor() && matches!(click.button, 0 | 1) => {
                        Some(view.place_output_plan(click.slot))
                    }
                    _ => None,
                };
                if let Some(edit) = edit {
                    edit.is_some_and(|backpack| {
                        if p.inventory.apply_workbench_backpack(&view.backpack, &backpack) {
                            view.adopt_output_placement(backpack);
                            let _ = p.inventory.take_changes();
                            true
                        } else {
                            false
                        }
                    })
                } else {
                    view.click(click.slot, click.mode, click.button)
                }
            }
        };
        if let Some(action) = click.action {
            if !accepted && view.legacy_rejection.is_none() {
                view.legacy_rejection = Some(action);
            }
            p.conn.send(&ContainerAck {
                window: view.window_id as i8,
                action,
                accepted,
            });
        }
        Self::send_furnace_snapshot(p);
        if let Some(entity) = spawned {
            self.add_ground_item(entity);
        }
    }

    fn try_open_chest(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        use super::chest_view::{ChestView, next_window_id};
        use morecore_protocol::packets::play::{OpenChestScreen, OpenDoubleChestScreen};
        let p = &self.players[i];
        let Some(pair) = self.chest_layout(p, pos, ctx.config.experimental_double_chests) else {
            return false;
        };
        if !self.may_interact_at(ctx, i, pos)
            || pair.is_some_and(|halves| halves.into_iter().any(|part| !self.may_interact_at(ctx, i, part)))
        {
            return false;
        }
        let retained = if ctx.config.experimental_retained_chest_view {
            let Some(contents) = self.chunks.retained_plain_chest(pos) else {
                return false;
            };
            // Do not display stand-ins as though they were actual contents to older clients.
            if contents
                .iter()
                .flatten()
                .any(|stack| morecore_data::remap::item_substituted(p.version, stack.item))
            {
                return false;
            }
            Some(Box::new(contents))
        } else {
            None
        };
        let p = &mut self.players[i];
        let window_id = next_window_id(p.last_chest_window);
        let Some(mut view) = ChestView::new(window_id, pos) else {
            return false;
        };
        view.pair = pair;
        view.retained = retained;
        p.close_chest(true);
        p.cancel_eating();
        p.last_chest_window = window_id;
        p.open_chest = Some(view);
        if pair.is_some() {
            p.conn.send(&OpenDoubleChestScreen {
                window_id,
                title: Text::translatable("container.chestDouble", Vec::new()),
            });
        } else {
            p.conn.send(&OpenChestScreen {
                window_id,
                title: Text::translatable("container.chest", Vec::new()),
            });
        }
        Self::send_chest_snapshot(p, &self.chests);
        true
    }

    pub(super) fn validate_chest_views(&mut self) {
        for i in 0..self.players.len() {
            let p = &self.players[i];
            if let Some(view) = &p.open_chest {
                if !self.chest_accessible(p, view) {
                    let p = &mut self.players[i];
                    p.close_chest(true);
                    Self::send_plain_inventory_snapshot(p);
                }
            }
        }
    }

    /// Verify the request without changing the window, inventory,
    /// acknowledgement state, or any disk/terrain state.
    pub(super) fn prepare_retained_shift_request(
        &self,
        ctx: &Shared<'_>,
        i: usize,
        click: &morecore_protocol::packets::play::ContainerClick,
    ) -> Option<PreparedRetainedShift> {
        use super::chest_fenced_job::FencedChestRequest;
        use super::chest_prepare::prepare_transfer;
        use morecore_data::remap::item_substituted;

        let p = self.players.get(i)?;
        let view = p.open_chest.as_ref()?;
        let source = view.retained_shift_source(p.version, click)?;
        if !ctx.config.experimental_retained_chest_transfer
            || p.conn.is_closed()
            || !matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
            || p.inventory.has_unsent_changes()
            || !self.chest_accessible(p, view)
            || !self.may_interact_at(ctx, i, view.pos)
        {
            return None;
        }
        let expected_player = p.inventory.prepared_chest_snapshot()?;
        let expected_chest = self.chunks.retained_plain_chest(view.pos)?;
        if view.retained.as_deref() != Some(&expected_chest) {
            return None;
        }
        let prepared = prepare_transfer(&expected_player, &expected_chest, source)?;
        // A durable job must not produce an item that live adoption cannot
        // attest, or that cannot be represented exactly to its requester.
        if prepared
            .player_after
            .iter()
            .flatten()
            .any(|&item| inventory::Inventory::window_stack_limit(item).is_none())
            || expected_player
                .iter()
                .chain(&expected_chest)
                .chain(&prepared.player_after)
                .chain(&prepared.chest_after)
                .flatten()
                .any(|stack| item_substituted(p.version, stack.item))
        {
            return None;
        }
        Some(PreparedRetainedShift {
            request: FencedChestRequest {
                pos: view.pos,
                uuid: p.profile.uuid,
                source,
                default_biome: ctx.world.default_biome(),
                expected_player,
                expected_chest,
            },
            window_id: view.window_id,
            state_id: view.state_id,
            legacy_action: click.action,
        })
    }

    /// Reconcile the exact original requester window. On success the caller
    /// has already adopted both durable images; it publishes refreshed
    /// viewer snapshots after this legacy acknowledgement.
    pub(super) fn finish_retained_chest_shift(
        &mut self,
        i: usize,
        prepared: &PreparedRetainedShift,
        accepted: bool,
    ) -> bool {
        use morecore_protocol::packets::play::ContainerAck;

        let Some(p) = self.players.get_mut(i) else {
            return false;
        };
        if p.removed
            || p.conn.is_closed()
            || !p.vitals.is_alive()
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || p.profile.uuid != prepared.request.uuid
            || (p.version == ProtocolVersion::V1_16_5) != prepared.legacy_action.is_some()
        {
            return false;
        }
        let Some(view) = p.open_chest.as_mut() else {
            return false;
        };
        if !exact_retained_shift_view(view, prepared) {
            return false;
        }
        if let Some(action) = prepared.legacy_action {
            if accepted || view.note_legacy_rejection(action) {
                p.conn.send(&ContainerAck {
                    window: view.window_id as i8,
                    action,
                    accepted,
                });
            }
        }
        if !accepted {
            Self::send_chest_snapshot(p, &self.chests);
        }
        true
    }

    /// Reconcile late deferred input without accepting its transaction against
    /// a refreshed legacy window. Never close an unrelated or volatile window.
    pub(super) fn close_stale_retained_shift(&mut self, i: usize, window: i32) {
        let Some(p) = self.players.get_mut(i) else {
            return;
        };
        if p.open_chest.as_ref().is_some_and(|view| {
            i32::from(view.window_id) == window && view.retained.is_some() && view.pair.is_none()
        }) {
            p.close_chest(true);
            Self::send_plain_inventory_snapshot(p);
        }
    }

    /// After adopting the durable holder, publish its validated new snapshot to
    /// only the exact old matching local viewers. Close stale or unrepresentable
    /// windows rather than silently showing a substituted item or older image.
    pub(super) fn refresh_retained_chest_views(
        &mut self,
        ctx: &Shared<'_>,
        pos: BlockPos,
        before: &super::chest_view::ChestSnapshot,
        after: &super::chest_view::ChestSnapshot,
    ) {
        let adopted = self.chunks.retained_plain_chest(pos).as_ref() == Some(after);
        for i in 0..self.players.len() {
            let p = &self.players[i];
            let Some(view) = p.open_chest.as_ref() else {
                continue;
            };
            if view.pos != pos || view.retained.is_none() {
                continue;
            }
            let valid = adopted
                && view.pair.is_none()
                && view.rejected_legacy_action.is_none()
                && view.retained.as_deref() == Some(before)
                && self.chest_accessible(p, view)
                && self.may_interact_at(ctx, i, pos)
                && after
                    .iter()
                    .flatten()
                    .all(|stack| !morecore_data::remap::item_substituted(p.version, stack.item));
            let p = &mut self.players[i];
            if valid {
                if let Some(snapshot) = p.open_chest.as_mut().and_then(|view| view.retained.as_mut()) {
                    **snapshot = *after;
                }
                Self::send_chest_snapshot_inner(p, &self.chests, false);
            } else {
                p.close_chest(true);
                Self::send_plain_inventory_snapshot(p);
            }
        }
    }

    fn send_chest_snapshot(
        p: &mut Player,
        stores: &rustc_hash::FxHashMap<BlockPos, super::chest_storage::ChestStorage>,
    ) {
        Self::send_chest_snapshot_inner(p, stores, true);
    }

    fn send_chest_snapshot_inner(
        p: &mut Player,
        stores: &rustc_hash::FxHashMap<BlockPos, super::chest_storage::ChestStorage>,
        consume_inventory_delta: bool,
    ) {
        use super::chest_storage::CHEST_SLOTS;
        use morecore_protocol::packets::play::{SetContainerContent, SetContainerSlot};
        let Some(view) = p.open_chest.as_mut() else {
            return;
        };
        let window_id = view.window_id;
        let state_id = view.advance_state();
        if consume_inventory_delta {
            let _ = p.inventory.take_changes();
        }
        let mut slots = [None; CHEST_SLOTS * 2 + 36];
        let player_slots = super::chest_view::view_slots(&p.inventory);
        let size = if let Some(halves) = view.pair {
            for (i, pos) in halves.into_iter().enumerate() {
                if let Some(storage) = stores.get(&pos) {
                    slots[i * CHEST_SLOTS..(i + 1) * CHEST_SLOTS].copy_from_slice(storage.slots());
                }
            }
            CHEST_SLOTS * 2
        } else {
            if let Some(retained) = &view.retained {
                slots[..CHEST_SLOTS].copy_from_slice(retained.as_ref());
            } else if let Some(storage) = stores.get(&view.pos) {
                slots[..CHEST_SLOTS].copy_from_slice(storage.slots());
            }
            CHEST_SLOTS
        };
        slots[size..size + 36].copy_from_slice(&player_slots[CHEST_SLOTS..]);
        p.conn.send(&SetContainerContent {
            window_id,
            state_id,
            slots: &slots[..size + 36],
            carried: None,
        });
        if p.version == ProtocolVersion::V1_16_5 {
            p.conn.send(&SetContainerSlot {
                window_id: -1,
                state_id,
                slot: -1,
                item: None,
            });
        }
    }

    pub(super) fn handle_chest_click(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        click: morecore_protocol::packets::play::ContainerClick,
    ) {
        use morecore_protocol::packets::play::ContainerAck;
        let p = &self.players[i];
        let Some(view) = &p.open_chest else { return };
        let (window_id, pos, state_id, pair) = (view.window_id, view.pos, view.state_id, view.pair);
        if click.window != i32::from(window_id) {
            return;
        }
        if !self.chest_accessible(p, view) {
            self.players[i].close_chest(true);
            return;
        }
        let pending = view.rejected_legacy_action.is_some();
        let editable = view.retained.is_none();
        let unsent = self.players[i].inventory.take_changes().is_some();
        let accepted = ctx.config.experimental_chest_transfer
            && editable
            && !pending
            && !unsent
            && matches!(
                self.players[i].game_mode,
                GameMode::Survival | GameMode::Adventure
            )
            && usize::try_from(click.slot)
                .ok()
                .is_some_and(|slot| match click.mode {
                    1 if matches!(click.button, 0 | 1) && click.state_id.is_none_or(|id| id == state_id) => {
                        self.transfer_chest_stack(i, pos, pair, slot)
                    }
                    2 if matches!(click.button, 0..=8 | 40) => {
                        let wire_ok = if self.players[i].version == ProtocolVersion::V1_16_5 {
                            click.action.is_some() && click.state_id.is_none()
                        } else {
                            click.action.is_none() && click.state_id == Some(state_id)
                        };
                        wire_ok
                            && if click.button == 40 {
                                self.swap_plain_chest_offhand(i, pos, pair, slot)
                            } else {
                                self.swap_plain_chest_hotbar(i, pos, pair, slot, click.button as usize)
                            }
                    }
                    _ => false,
                });

        let p = &mut self.players[i];
        if let Some(action) = click.action {
            if let Some(view) = p.open_chest.as_mut() {
                if accepted || view.note_legacy_rejection(action) {
                    p.conn.send(&ContainerAck {
                        window: window_id as i8,
                        action,
                        accepted,
                    });
                }
            }
        }
        if !accepted {
            Self::send_chest_snapshot(p, &self.chests);
            return;
        }

        // The carried grid omits the offhand. Refresh window zero after the
        // commit, then send the normal authoritative chest view to each player.
        if click.mode == 2 && click.button == 40 {
            Self::send_plain_inventory_snapshot(p);
        }

        if ctx.config.experimental_comparators {
            // Volatile chest stores have not placed/removed a block; notify the
            // comparator inputs through both exact cells only after a transfer.
            let halves = pair.map_or([Some(pos), None], |parts| parts.map(Some));
            for chest_pos in halves.into_iter().flatten() {
                if let Some(state) = self.chunks.block(chest_pos) {
                    self.refresh_comparators(ctx, &[(chest_pos, state)]);
                }
            }
        }

        // All valid viewers of the same region-owned slots get their own window ID and state.
        let viewers: Vec<_> = self
            .players
            .iter()
            .enumerate()
            .filter_map(|(j, p)| {
                p.open_chest
                    .as_ref()
                    .is_some_and(|v| {
                        let same = if pair.is_some() {
                            v.pair == pair
                        } else {
                            v.pair.is_none() && v.pos == pos
                        };
                        same && self.chest_accessible(p, v)
                    })
                    .then_some(j)
            })
            .collect();
        for j in viewers {
            Self::send_chest_snapshot(&mut self.players[j], &self.chests);
        }
    }

    fn swap_plain_chest_hotbar(
        &mut self,
        i: usize,
        pos: BlockPos,
        pair: Option<[BlockPos; 2]>,
        slot: usize,
        hotbar: usize,
    ) -> bool {
        use super::chest_storage::{MAX_REGION_CHESTS, hotbar_swap_cell};
        if hotbar >= 9 {
            return false;
        }
        let Some((pos, slot)) = hotbar_swap_cell(pos, pair, slot) else {
            return false;
        };
        let player = &mut self.players[i];
        let Some(before) = player.inventory.prepared_chest_snapshot() else {
            return false;
        };
        let hotbar_slot = 27 + hotbar;
        let old_storage = self.chests.get(&pos);
        if old_storage.is_none() && self.chests.len() >= MAX_REGION_CHESTS {
            return false;
        }
        let Some((updated_chest, from_chest)) = old_storage
            .cloned()
            .unwrap_or_default()
            .plan_hotbar_swap(slot, before[hotbar_slot])
        else {
            return false;
        };
        if [from_chest, before[hotbar_slot]]
            .into_iter()
            .flatten()
            .any(|stack| morecore_data::remap::item_substituted(player.version, stack.item))
        {
            return false;
        }
        let mut updated_inventory = before;
        updated_inventory[hotbar_slot] = from_chest;
        if !player
            .inventory
            .apply_prepared_chest_inventory(&before, &updated_inventory)
        {
            return false;
        }
        self.commit_chest_storage(pos, updated_chest);
        true
    }

    fn swap_plain_chest_offhand(
        &mut self,
        i: usize,
        pos: BlockPos,
        pair: Option<[BlockPos; 2]>,
        slot: usize,
    ) -> bool {
        use super::chest_storage::{MAX_REGION_CHESTS, hotbar_swap_cell};
        let Some((pos, slot)) = hotbar_swap_cell(pos, pair, slot) else {
            return false;
        };
        let player = &mut self.players[i];
        let Some(offhand) = player.inventory.plain_chest_offhand() else {
            return false;
        };
        let old_storage = self.chests.get(&pos);
        if old_storage.is_none() && self.chests.len() >= MAX_REGION_CHESTS {
            return false;
        }
        let Some((updated_chest, from_chest)) = old_storage
            .cloned()
            .unwrap_or_default()
            .plan_hotbar_swap(slot, offhand)
        else {
            return false;
        };
        if [from_chest, offhand]
            .into_iter()
            .flatten()
            .any(|stack| morecore_data::remap::item_substituted(player.version, stack.item))
            || !player.inventory.apply_plain_chest_offhand(offhand, from_chest)
        {
            return false;
        }
        self.commit_chest_storage(pos, updated_chest);
        true
    }

    fn transfer_chest_stack(
        &mut self,
        i: usize,
        pos: BlockPos,
        pair: Option<[BlockPos; 2]>,
        slot: usize,
    ) -> bool {
        use super::chest_storage::{CHEST_SLOTS, MAX_REGION_CHESTS};
        let chest_slots = if pair.is_some() {
            CHEST_SLOTS * 2
        } else {
            CHEST_SLOTS
        };
        if slot >= chest_slots + 36 || self.players[i].inventory.cursor().is_some() {
            return false;
        }
        if slot < chest_slots {
            let at = pair.map_or(pos, |halves| halves[slot / CHEST_SLOTS]);
            let index = slot % CHEST_SLOTS;
            let Some(mut plan) = self.chests.get(&at).cloned() else {
                return false;
            };
            let Some(stack) = plan.get(index) else {
                return false;
            };
            let player = &mut self.players[i];
            if morecore_data::remap::item_substituted(player.version, stack.item) {
                return false;
            }
            let Some(receipt) = player.inventory.plan_plain_chest_receipt(stack) else {
                return false;
            };
            if !plan.replace_remainder(index, stack, receipt.remainder)
                || !player.inventory.apply_plain_chest_receipt(&receipt)
            {
                return false;
            }
            self.commit_chest_storage(at, plan);
            return true;
        }

        let inventory_slot = slot - chest_slots + 9;
        let Some(stack) = self.players[i].inventory.plain_chest_source(inventory_slot) else {
            return false;
        };
        let sides = pair.map_or([Some(pos), None], |p| p.map(Some));
        let mut remaining = Some(stack);
        let mut plans = Vec::new();
        let mut new_records = 0;
        for side in sides.into_iter().flatten() {
            let Some(to_store) = remaining else { break };
            let old = self.chests.get(&side);
            let mut plan = old.cloned().unwrap_or_default();
            remaining = plan.insert_plain(to_store);
            if remaining != Some(to_store) {
                new_records += usize::from(old.is_none());
                plans.push((side, plan));
            }
        }
        if plans.is_empty()
            || (new_records > 0 && self.chests.len().saturating_add(new_records) > MAX_REGION_CHESTS)
            || !self.players[i]
                .inventory
                .debit_plain_chest_source(inventory_slot, stack, remaining)
        {
            return false;
        }
        for (side, plan) in plans {
            self.commit_chest_storage(side, plan);
        }
        true
    }

    fn try_preview_note_attack(&mut self, ctx: &Shared<'_>, player: usize, pos: BlockPos, face: Direction) {
        let p = &self.players[player];
        if p.game_mode != GameMode::Survival
            || !p.vitals.is_alive()
            || p.open_furnace.is_some()
            || p.open_workbench.is_some()
            || p.last_note_attack
                .is_some_and(|last| ctx.tick.saturating_sub(last) < 4)
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return;
        }
        let Some((pitch, sound)) = self.chunks.loaded_terrain_block(pos).and_then(|state| {
            if state.block().name != "note_block" {
                return None;
            }
            let ceiling = pos.y.checked_add(1).filter(|&y| y <= ctx.world.max_y())?;
            block::toggle_use::preview_plain_note(
                state,
                self.chunks
                    .loaded_terrain_block(BlockPos::new(pos.x, ceiling, pos.z)),
            )
        }) else {
            return;
        };
        let [x, y, z] = p.pos;
        if clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            self.players[player].last_note_attack = Some(ctx.tick);
            self.play_plain_note(ctx, pos, pitch, sound);
        }
    }

    fn try_tune_plain_note(&mut self, ctx: &Shared<'_>, pos: BlockPos, state: BlockState) -> bool {
        let Some(below) = self.chunks.loaded_terrain_block(pos.relative(Direction::Down)) else {
            return false;
        };
        let Some((tuned, pitch, sound)) = block::toggle_use::tune_plain_note(state, below) else {
            return false;
        };
        if !self.change_blocks(ctx, &[(pos, tuned)], None) {
            return false;
        }
        self.play_plain_note(ctx, pos, pitch, sound);
        true
    }

    fn play_plain_note(&mut self, ctx: &Shared<'_>, pos: BlockPos, pitch: f32, sound: &str) {
        use morecore_protocol::packets::play::{CommandSound, SoundCategory};
        if !self
            .chunks
            .loaded_terrain_block(pos.relative(Direction::Up))
            .is_some_and(|s| s.is_valid() && s.is_air())
        {
            return;
        }
        let name = morecore_types::Identifier::parse(sound).expect("static sound identifier");
        let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
        let event = CommandSound {
            category: SoundCategory::Record,
            sound: &name,
            pos: center,
            volume: 3.0,
            pitch,
            seed: pos.pack() ^ ctx.tick.rotate_left(21) as i64,
        };
        let mut frames = Frames::new(&event, ctx.encoder);
        for listener in &mut self.players {
            if listener.removed
                || !listener.view.sent.contains(&pos.chunk())
                || (listener.version == ProtocolVersion::V1_16_5 && !(0..256).contains(&pos.y))
            {
                continue;
            }
            let distance_squared: f64 = listener
                .pos
                .into_iter()
                .zip(center)
                .map(|(coordinate, target)| (coordinate - target).powi(2))
                .sum();
            if distance_squared < 48.0 * 48.0 {
                if let Some(frame) = frames.get(listener.version) {
                    listener.conn.send_frame(frame);
                }
            }
        }
    }

    fn try_use_plain_candle(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
        cursor_y: f32,
    ) -> bool {
        use block::toggle_use::CandleUse;
        let p = &self.players[player];
        if !p.vitals.is_alive() || !self.vetted_terrain_item_target(ctx, player, pos) {
            return false;
        }
        let action = match p.inventory.main_hand() {
            None => {
                let Some(action) = block::toggle_use::empty_hand_candle_use(
                    p.game_mode,
                    p.inventory.off_hand().is_none(),
                    cursor_y,
                ) else {
                    return false;
                };
                action
            }
            Some(held)
                if p.game_mode == GameMode::Creative
                    && held.count == 1
                    && morecore_data::ITEMS
                        .get(usize::from(held.item))
                        .is_some_and(|item| item.name == "flint_and_steel") =>
            {
                CandleUse::Ignite
            }
            _ => return false,
        };
        let Some(next) = self
            .chunks
            .loaded_terrain_block(pos)
            .and_then(|state| block::toggle_use::use_candle(state, action))
        else {
            return false;
        };
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return false;
        }
        self.change_blocks(ctx, &[(pos, next)], None)
    }

    pub(super) fn try_drain_plain_contained_water(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
    ) -> bool {
        let p = &self.players[player];
        if hand != Hand::Main
            || p.game_mode != GameMode::Creative
            || p.sneaking
            || p.inventory.off_hand().is_some()
            || p.open_furnace.is_some()
            || p.open_workbench.is_some()
            || p.inventory.cursor().is_some()
            || !p.inventory.main_hand().is_some_and(|held| {
                held.count == 1
                    && held.damage == 0
                    && morecore_data::ITEMS
                        .get(usize::from(held.item))
                        .is_some_and(|item| item.name == "bucket")
            })
        {
            return false;
        }
        let eye = [p.pos[0], p.pos[1] + eye_height(p), p.pos[2]];
        let Some((pos, dry)) = block::bucket_slab::aimed_wet_block(
            eye,
            p.pitch,
            ctx.config.experimental_wet_campfire_placement,
            |pos| {
                ((ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y)
                    && self.may_use(pos.chunk())
                    && p.view.sent.contains(&pos.chunk()))
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
            },
        ) else {
            return true;
        };
        if dry.block().name == "rail" && p.version == ProtocolVersion::V1_16_5 {
            // This client has no waterlogged rail state.
            return true;
        }
        let Some(water_bucket) = morecore_data::item_by_name("water_bucket") else {
            return true;
        };
        if !self.vetted_terrain_item_target(ctx, player, pos) {
            return true;
        }
        let mut changes = vec![(pos, dry)];
        if dry.block().name == "stone_slab" {
            self.append_creative_crop_removals(ctx, player, &mut changes, false);
        }
        if self.change_blocks(ctx, &changes, None) {
            let inventory = &mut self.players[player].inventory;
            inventory.sync_slot(inventory.hand_slot(hand));
            // Creative use retains the empty bucket. It only acquires one
            // filled bucket if none is already present and ordinary slots allow it.
            if !(5..=inventory::OFFHAND).any(|slot| {
                inventory
                    .get(slot)
                    .is_some_and(|stack| stack.item == water_bucket)
            }) {
                inventory.insert_plain_exact(ItemStack::new(water_bucket, 1));
            }
        }
        true
    }

    pub(super) fn try_fill_plain_contained_water(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
    ) -> bool {
        let p = &self.players[player];
        if hand != Hand::Main
            || p.game_mode != GameMode::Creative
            || p.sneaking
            || p.inventory.off_hand().is_some()
            || p.open_furnace.is_some()
            || p.open_workbench.is_some()
            || p.inventory.cursor().is_some()
            || !p.inventory.main_hand().is_some_and(|held| {
                held.count == 1
                    && held.damage == 0
                    && morecore_data::ITEMS
                        .get(usize::from(held.item))
                        .is_some_and(|item| item.name == "water_bucket")
            })
        {
            return false;
        }
        let eye = [p.pos[0], p.pos[1] + eye_height(p), p.pos[2]];
        let Some((pos, wet)) = block::bucket_slab::aimed_dry_block(eye, p.pitch, |pos| {
            ((ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y)
                && self.may_use(pos.chunk())
                && p.view.sent.contains(&pos.chunk()))
            .then(|| self.chunks.loaded_terrain_block(pos))
            .flatten()
        }) else {
            return true;
        };
        if wet.block().name == "rail" && p.version == ProtocolVersion::V1_16_5 {
            return true;
        }
        if self.vetted_terrain_item_target(ctx, player, pos) {
            self.change_blocks(ctx, &[(pos, wet)], None);
        }
        true
    }

    pub(super) fn try_place_plain_lily_pad(&mut self, ctx: &Shared<'_>, player: usize, hand: Hand) -> bool {
        let p = &self.players[player];
        if hand != Hand::Main
            || p.game_mode != GameMode::Creative
            || p.sneaking
            || p.open_furnace.is_some()
            || p.open_workbench.is_some()
            || p.inventory.off_hand().is_some()
        {
            return false;
        }
        let Some(stack) = p.inventory.main_hand() else {
            return false;
        };
        let Some(item) = morecore_data::ITEMS.get(usize::from(stack.item)) else {
            return false;
        };
        if item.name != "lily_pad"
            || stack.damage != 0
            || !(1..=i32::from(item.max_stack)).contains(&stack.count)
        {
            return false;
        }
        let eye = [p.pos[0], p.pos[1] + eye_height(p), p.pos[2]];
        let Some(target) = block::lily_pad::aimed_air_above_source(
            eye,
            p.yaw,
            p.pitch,
            ctx.config.experimental_lily_pad_ice,
            |pos| {
                ((ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y)
                    && self.may_use(pos.chunk())
                    && p.view.sent.contains(&pos.chunk()))
                .then(|| self.chunks.loaded_terrain_block(pos))
                .flatten()
            },
        ) else {
            return true;
        };
        let below = target.relative(Direction::Down);
        if !self.vetted_terrain_item_target(ctx, player, target)
            || !self.vetted_terrain_item_target(ctx, player, below)
            || self
                .players
                .iter()
                .any(|other| other.game_mode != GameMode::Spectator && overlaps(other, target))
        {
            return true;
        }
        if let Some(pad) = BlockState::default_of("lily_pad") {
            self.change_blocks(ctx, &[(target, pad)], None);
        }
        true
    }

    fn append_creative_pad_support_loss(
        &self,
        ctx: &Shared<'_>,
        player: usize,
        changes: &mut Vec<(BlockPos, BlockState)>,
    ) {
        let accepted = |s| block::lily_pad::accepted_surface(s, ctx.config.experimental_lily_pad_ice);
        let original = changes.len();
        if original > 16 {
            return;
        }
        for i in 0..original {
            let (support, after) = changes[i];
            if accepted(after)
                || !self.may_use(support.chunk())
                || !self.chunks.loaded_terrain_block(support).is_some_and(accepted)
            {
                continue;
            }
            let target = support.relative(Direction::Up);
            if self.may_build_at(ctx, player, target)
                && !changes.iter().any(|&(pos, _)| pos == target)
                && self
                    .chunks
                    .loaded_terrain_block(target)
                    .is_some_and(|s| s.block().name == "lily_pad")
            {
                changes.push((target, BlockState::AIR));
            }
        }
    }

    fn try_touch_redstone_ore(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        let p = &self.players[player];
        if !block::redstone_ore_touch::can_touch(
            p.game_mode,
            p.vitals.is_alive(),
            p.inventory.main_hand().is_none() && p.inventory.off_hand().is_none(),
        ) || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let Some(current) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let Some(lit) = block::redstone_ore_touch::lit(current) else {
            return false;
        };
        let [x, y, z] = p.pos;
        if lit != current
            && clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                self.may_use(sample.chunk())
                    && self
                        .chunks
                        .loaded_terrain_block(sample)
                        .is_some_and(BlockState::is_air)
            })
        {
            // The ore remains in place. Do not send block-break particles or
            // sound to observers when only the lit property changes.
            self.change_blocks(ctx, &[(pos, lit)], None);
        }
        true
    }

    fn try_teleport_dragon_egg(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        use rand::seq::SliceRandom;
        let p = &self.players[player];
        if p.game_mode != GameMode::Creative
            || p.inventory.main_hand().is_some()
            || p.inventory.off_hand().is_some()
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let Some(egg) = self
            .chunks
            .loaded_terrain_block(pos)
            .filter(|s| s.is_valid() && s.block().name == "dragon_egg")
        else {
            return false;
        };
        let [x, y, z] = p.pos;
        if self.players.len() > 32
            || !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                self.may_use(sample.chunk())
                    && self
                        .chunks
                        .loaded_terrain_block(sample)
                        .is_some_and(BlockState::is_air)
            })
        {
            return true;
        }
        let mut offsets = block::dragon_egg::OFFSETS;
        offsets.shuffle(&mut rand::thread_rng());
        let target = offsets.into_iter().find_map(|offset| {
            let at = block::dragon_egg::candidate(pos, offset, |p| self.chunks.loaded_terrain_block(p))?;
            (self.may_build_at(ctx, player, at)
                && self.chunks.can_edit_block(at, ctx.config.pregen_only)
                && !self.players.iter().any(|other| {
                    !other.removed && other.game_mode != GameMode::Spectator && overlaps(other, at)
                }))
            .then_some(at)
        });
        if let Some(target) = target {
            self.change_blocks(ctx, &[(pos, BlockState::AIR), (target, egg)], None);
        }
        true
    }

    fn try_ring_mounted_bell(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
        hit_y: f32,
    ) -> bool {
        let p = &self.players[player];
        if p.game_mode != GameMode::Creative
            || p.inventory.main_hand().is_some()
            || p.inventory.off_hand().is_some()
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let Some(state) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let valid = match state.get("attachment") {
            Some("floor") if ctx.config.experimental_floor_bell_ring => block::bell_ring::strike(
                state,
                self.chunks.loaded_terrain_block(pos.relative(Direction::Down)),
                face,
                hit_y,
            ),
            Some("ceiling") if ctx.config.experimental_ceiling_bell_ring => block::bell_ring::strike_ceiling(
                state,
                pos.y
                    .checked_add(1)
                    .filter(|&y| y <= ctx.world.max_y())
                    .and_then(|y| self.chunks.loaded_terrain_block(BlockPos::new(pos.x, y, pos.z))),
                face,
                hit_y,
            ),
            Some("single_wall" | "double_wall") if ctx.config.experimental_wall_bell_ring => {
                block::bell_ring::strike_wall(state, face, hit_y, |side| {
                    let support = pos.relative(side);
                    (support.chunk() == pos.chunk())
                        .then(|| self.chunks.loaded_terrain_block(support))
                        .flatten()
                })
            }
            _ => false,
        };
        if !valid {
            return false;
        }
        if p.last_floor_bell_ring
            .is_some_and(|last| ctx.tick.saturating_sub(last) < 4)
        {
            return true;
        }
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return true;
        }
        self.players[player].last_floor_bell_ring = Some(ctx.tick);
        self.send_bell_ring(ctx, pos, face);
        true
    }

    fn send_bell_ring(&mut self, ctx: &Shared<'_>, pos: BlockPos, face: Direction) {
        use morecore_protocol::packets::play::{BellRingAnimation, CommandSound, SoundCategory};

        let name =
            morecore_types::Identifier::parse("minecraft:block.bell.use").expect("static sound identifier");
        let center = [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5);
        let event = CommandSound {
            category: SoundCategory::Block,
            sound: &name,
            pos: center,
            volume: 2.0,
            pitch: 1.0,
            seed: pos.pack() ^ ctx.tick.rotate_left(21) as i64,
        };
        let mut frames = Frames::new(&event, ctx.encoder);
        let swing = BellRingAnimation { pos, face };
        let mut swing_frames = Frames::new(&swing, ctx.encoder);
        for listener in &mut self.players {
            if listener.removed
                || !listener.view.sent.contains(&pos.chunk())
                || (listener.version == ProtocolVersion::V1_16_5 && !(0..256).contains(&pos.y))
            {
                continue;
            }
            let distance_squared: f64 = listener
                .pos
                .into_iter()
                .zip(center)
                .map(|(coordinate, target)| (coordinate - target).powi(2))
                .sum();
            if distance_squared < 32.0 * 32.0 {
                if let Some(frame) = frames.get(listener.version) {
                    listener.conn.send_frame(frame);
                }
                if let Some(frame) = swing_frames.get(listener.version) {
                    listener.conn.send_frame(frame);
                }
            }
        }
    }

    fn try_use_plain_composter(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        use super::button_queue::{ButtonRelease, ReleaseKind};
        use block::composter::{MATURATION_TICKS, Use};

        let p = &self.players[player];
        if p.game_mode != GameMode::Creative
            || !self.vetted_terrain_item_target(ctx, player, pos)
            || p.inventory.off_hand().is_some()
        {
            return false;
        }
        let Some(held) = block::composter::held_name(p.inventory.main_hand()) else {
            return false;
        };
        let Some(old) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let Some(plan) = block::composter::plan(old, held) else {
            return false;
        };
        let (replacement, entry, reward) = match plan {
            Use::Fill {
                replacement,
                maturation,
            } => {
                let entry = if let Some(released) = maturation {
                    let Some(due) = ctx.tick.checked_add(MATURATION_TICKS) else {
                        return true;
                    };
                    if !self.buttons.can_schedule(pos) {
                        return true;
                    }
                    Some(ButtonRelease {
                        kind: ReleaseKind::Composter,
                        pos,
                        expected: replacement,
                        released,
                        due,
                    })
                } else {
                    None
                };
                (replacement, entry, None)
            }
            Use::Extract { replacement } => {
                let Some(bone_meal) = morecore_data::item_by_name("bone_meal") else {
                    return true;
                };
                let Some(id) = ctx.ground_drop_id.and_then(|ids| ids.at(0)) else {
                    return true;
                };
                if self.drop_slot_count() >= super::region::GROUND_ITEM_ADMISSION
                    || self.ground_items.try_reserve(1).is_err()
                {
                    return true;
                }
                let Some(above) = pos.y.checked_add(1).filter(|&y| y <= ctx.world.max_y()) else {
                    return true;
                };
                if !self
                    .chunks
                    .loaded_terrain_block(BlockPos::new(pos.x, above, pos.z))
                    .is_some_and(BlockState::is_air)
                {
                    return true;
                }
                let Some(item) = super::ground_item::GroundItem::new(
                    id,
                    rand::random::<u128>().max(1),
                    [
                        f64::from(pos.x) + 0.5,
                        f64::from(above) + 0.125,
                        f64::from(pos.z) + 0.5,
                    ],
                    ItemStack::new(bone_meal, 1),
                    ctx.tick,
                    ctx.world.min_y(),
                    ctx.world.max_y(),
                ) else {
                    return true;
                };
                (replacement, None, Some(item))
            }
            Use::Unchanged => return true,
        };
        let [x, y, z] = p.pos;
        let change = [(pos, replacement)];
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) || !self.can_change_blocks_raw(ctx, &change)
            || self.set_block(pos, replacement, ctx) != Some(old)
        {
            self.resend_block(ctx, player, pos);
            return true;
        }
        if let Some(reward) = reward {
            self.add_ground_item(reward);
        }
        self.publish_block_change(ctx, pos, old, replacement, None);
        if let Some(entry) = entry {
            let scheduled = self.schedule_button(entry);
            debug_assert!(scheduled); // The same owner reserved this key before the edit.
        }
        self.notify_block_changes(ctx, &change);
        true
    }

    fn try_use_plain_flower_pot(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        use block::flower_pot::PotUse;

        let p = &self.players[player];
        let survival = p.game_mode == GameMode::Survival;
        let survival_enabled = if p.inventory.main_hand().is_none() {
            ctx.config.experimental_survival_flower_pot_extract
        } else {
            ctx.config.experimental_survival_flower_pot_insert
        };
        if (!survival && p.game_mode != GameMode::Creative)
            || (survival && (!survival_enabled || !p.vitals.is_alive()))
            || !self.vetted_terrain_item_target(ctx, player, pos)
            || p.inventory.off_hand().is_some()
        {
            return false;
        }
        let held = match p.inventory.main_hand() {
            None => None,
            Some(stack) => {
                let Some(item) = morecore_data::ITEMS.get(usize::from(stack.item)) else {
                    return false;
                };
                if stack.damage != 0 || !(1..=i32::from(item.max_stack)).contains(&stack.count) {
                    return false;
                }
                Some(item.name)
            }
        };
        let Some(old) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let modern = p.version != ProtocolVersion::V1_16_5;
        let Some(plan) = block::flower_pot::plan(old, held, modern) else {
            return false;
        };
        let PotUse::Edit { replacement, reward } = plan else {
            return true;
        };
        let [x, y, z] = p.pos;
        let slot = p.inventory.hand_slot(Hand::Main);
        // Insertion has an attested one-item payment. An empty main hand
        // on extraction proves ordinary inventory capacity for one known item.
        let payment = if survival && reward.is_none() {
            let Some(payment) = p.inventory.plan_plain_drop(false) else {
                self.players[player].inventory.sync_slot(slot);
                self.resend_block(ctx, player, pos);
                return true;
            };
            Some(payment)
        } else {
            None
        };
        let change = [(pos, replacement)];
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) || !self.can_change_blocks_raw(ctx, &change)
            || self.set_block(pos, replacement, ctx) != Some(old)
        {
            self.resend_block(ctx, player, pos);
            return true;
        }
        if let Some(payment) = payment {
            // The same regional owner just validated the exact selected stack.
            let committed = self.players[player].inventory.commit_plain_drop(payment);
            debug_assert!(committed, "preflighted flower remains selected through pot edit");
        }
        // A live cursor (the sole slot reservation) was refused above. On
        // Survival extraction the authoritative plant state is consumed and
        // the one ordinary item may merge; no item entity fallback is needed.
        if let Some(item) = reward {
            let item = ItemStack::new(item, 1);
            let inventory = &mut self.players[player].inventory;
            if survival {
                let restored = inventory.insert_plain_exact(item);
                debug_assert!(
                    restored,
                    "preflighted empty hotbar slot fits one extracted flower"
                );
            } else {
                inventory.set(slot, Some(item));
            }
        }
        self.publish_block_change(ctx, pos, old, replacement, None);
        self.notify_block_changes(ctx, &change);
        true
    }

    /// Recognized Creative cake/candle clicks are consumed, even when a
    /// bitten cake or blocked face refuses direct decoration.
    fn try_decorate_plain_cake(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        let p = &self.players[player];
        if p.game_mode != GameMode::Creative || !self.vetted_terrain_item_target(ctx, player, pos) {
            return false;
        }
        let Some(held) = p.inventory.main_hand() else {
            return false;
        };
        let Some(item) = morecore_data::ITEMS.get(usize::from(held.item)) else {
            return false;
        };
        if held.damage != 0 || !(1..=i32::from(item.max_stack)).contains(&held.count) {
            return false;
        }
        let Some(decorated) = block::toggle_use::candle_cake_variant(item.name) else {
            return false;
        };
        let Some(cake) = self
            .chunks
            .loaded_terrain_block(pos)
            .filter(|s| s.is_valid() && s.block().name == "cake")
        else {
            return false;
        };
        let [x, y, z] = p.pos;
        let visible = clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        });
        if !block::toggle_use::can_decorate_cake(cake)
            || !visible
            || !self.change_blocks(ctx, &[(pos, decorated)], None)
        {
            self.resend_block(ctx, player, pos);
        }
        true
    }

    fn try_bite_plain_cake(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
        sequence: i32,
    ) -> bool {
        let p = &self.players[player];
        let legacy = p.version == ProtocolVersion::V1_16_5;
        if p.game_mode != GameMode::Survival
            || !p.vitals.can_eat()
            || !super::food::cake_hands_admitted(&p.inventory)
            || (!legacy && (sequence < 0 || p.last_cake_bite_sequence.is_some_and(|last| sequence <= last)))
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let Some(next) = self
            .chunks
            .loaded_terrain_block(pos)
            .and_then(block::toggle_use::bite_plain_cake)
        else {
            return false;
        };
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return false;
        }
        let mut after = p.vitals;
        // Vanilla cake's food modifier is 0.1: 2 × 2 × 0.1 = 0.4 added saturation.
        if !after.feed(2, 0.4) || !self.change_blocks(ctx, &[(pos, next)], None) {
            return false;
        }
        let p = &mut self.players[player];
        if !legacy {
            p.last_cake_bite_sequence = Some(sequence);
        }
        p.cancel_eating();
        p.vitals = after;
        p.send_vitals();
        true
    }

    /// Exact singleton bucket exchange with a supported cauldron; no item or fluid spawn.
    fn try_exchange_cauldron(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
        (pos, face): (BlockPos, Direction),
        sequence: i32,
    ) -> bool {
        use super::inventory::CauldronBucketUse;
        let p = &self.players[player];
        if p.game_mode != GameMode::Survival
            || !p.vitals.is_alive()
            || p.open_furnace.is_some()
            || p.open_workbench.is_some()
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let Some(state) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let is_water = ctx.config.experimental_survival_cauldron_water
            && matches!(state.block().name, "cauldron" | "water_cauldron");
        let is_lava = ctx.config.experimental_survival_cauldron_lava_draw
            && p.version != ProtocolVersion::V1_16_5
            && state.block().name == "lava_cauldron";
        let can_refill_lava = ctx.config.experimental_survival_cauldron_lava_refill
            && p.version != ProtocolVersion::V1_16_5
            && state.block().name == "cauldron";
        let powder_snow = ctx.config.experimental_survival_cauldron_powder_snow
            && p.version != ProtocolVersion::V1_16_5
            && matches!(state.block().name, "cauldron" | "powder_snow_cauldron");
        if !is_water && !is_lava && !can_refill_lava && !powder_snow {
            return false;
        }
        // An offhand click is only admitted when the main hand would have
        // offered no competing item action.
        if hand == Hand::Off && p.inventory.main_hand().is_some() {
            return false;
        }
        let Some(held) = p.inventory.get(p.inventory.hand_slot(hand)) else {
            return false;
        };
        let Some(info) = morecore_data::ITEMS.get(usize::from(held.item)) else {
            return false;
        };
        let action = match info.name {
            "bucket" if is_lava => CauldronBucketUse::DrawLava,
            "bucket" if powder_snow && state.block().name == "powder_snow_cauldron" => {
                CauldronBucketUse::DrawPowderSnow
            }
            "powder_snow_bucket" if powder_snow => CauldronBucketUse::RefillPowderSnow,
            "bucket" if is_water => CauldronBucketUse::Draw,
            "lava_bucket" if can_refill_lava => CauldronBucketUse::RefillLava,
            "water_bucket" if is_water && ctx.config.experimental_survival_cauldron_refill => {
                CauldronBucketUse::Refill
            }
            _ => return false,
        };
        // Modern interaction IDs must strictly ascend. Legacy has no sequence:
        // leave eight ticks between successful exchanges to suppress a queued double-use.
        let fresh = if p.version == ProtocolVersion::V1_16_5 {
            p.last_cauldron_use
                .is_none_or(|(last, _)| ctx.tick.saturating_sub(last) >= 8)
        } else {
            sequence >= 0 && p.last_cauldron_use.is_none_or(|(_, last)| sequence > last)
        };
        let [x, y, z] = p.pos;
        let reachable = clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        });
        let plan = p.inventory.plan_cauldron_bucket(hand, action);
        let after = match action {
            CauldronBucketUse::Draw => block::toggle_use::bucket_cauldron(state, false),
            CauldronBucketUse::DrawLava => block::toggle_use::bucket_cauldron(state, true),
            CauldronBucketUse::DrawPowderSnow => block::toggle_use::bucket_cauldron(state, true),
            CauldronBucketUse::RefillPowderSnow => {
                block::toggle_use::fill_survival_powder_snow_cauldron(state)
            }
            CauldronBucketUse::RefillLava => block::toggle_use::fill_survival_lava_cauldron(state),
            CauldronBucketUse::Refill => block::toggle_use::fill_survival_water_cauldron(state),
        }
        .filter(|&after| fresh && reachable && self.can_change_blocks_raw(ctx, &[(pos, after)]));
        if let Some((plan, after)) = plan.zip(after) {
            if let Some(old) = self.set_block(pos, after, ctx) {
                // Both preflights are unchanged on this region owner until this point.
                let p = &mut self.players[player];
                let committed = p.inventory.exchange_cauldron_bucket(plan, action);
                p.last_cauldron_use = Some((ctx.tick, sequence));
                debug_assert!(
                    committed,
                    "preflighted singleton bucket stays in its hand during block edit"
                );
                self.publish_block_change(ctx, pos, old, after, None);
                self.notify_block_changes(ctx, &[(pos, after)]);
                return true;
            }
        }
        let inventory = &mut self.players[player].inventory;
        inventory.sync_slot(inventory.hand_slot(hand));
        self.resend_block(ctx, player, pos);
        true
    }

    fn try_use_creative_target_item(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        let p = &self.players[player];
        if p.game_mode != GameMode::Creative || !self.vetted_terrain_item_target(ctx, player, pos) {
            return false;
        }
        let Some(held) = p
            .inventory
            .main_hand()
            .filter(|item| item.count == 1 && item.damage == 0)
        else {
            return false;
        };
        let Some(item) = morecore_data::ITEMS.get(usize::from(held.item)) else {
            return false;
        };
        let Some(before) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let after = match item.name {
            "water_bucket" => block::toggle_use::fill_water_cauldron(before)
                .or_else(|| block::toggle_use::bucket_waterlog_campfire(before))
                .or_else(|| block::toggle_use::bucket_waterlog_candle(before))
                .or_else(|| block::toggle_use::bucket_waterlog_sea_pickle(before))
                .or_else(|| block::toggle_use::bucket_waterlog_lantern(before))
                .or_else(|| block::toggle_use::bucket_waterlog_chain(before))
                .or_else(|| block::toggle_use::bucket_waterlog_copper_grate(before)),
            "lava_bucket" if p.version != ProtocolVersion::V1_16_5 => {
                block::toggle_use::fill_lava_cauldron(before)
            }
            "powder_snow_bucket" if p.version != ProtocolVersion::V1_16_5 => {
                block::toggle_use::fill_powder_snow_cauldron(before)
            }
            "bucket" => block::toggle_use::bucket_cauldron(before, p.version != ProtocolVersion::V1_16_5)
                .or_else(|| block::toggle_use::bucket_drain_lantern(before))
                .or_else(|| block::toggle_use::bucket_drain_copper_grate(before)),
            "glass_bottle" => block::toggle_use::bottle_water_cauldron(before),
            "wooden_shovel" | "stone_shovel" | "iron_shovel" | "golden_shovel" | "diamond_shovel"
            | "netherite_shovel" | "copper_shovel" => block::toggle_use::toggle_campfire(before, false)
                .or_else(|| {
                    let above = pos
                        .y
                        .checked_add(1)
                        .filter(|y| *y <= ctx.world.max_y())
                        .and_then(|y| self.chunks.loaded_terrain_block(BlockPos::new(pos.x, y, pos.z)))?;
                    block::toggle_use::flatten_dirt_path(before, above, face)
                }),
            "flint_and_steel" | "fire_charge" => block::toggle_use::toggle_campfire(before, true),
            "glowstone" => block::toggle_use::charge_respawn_anchor(before),
            "shears" => block::toggle_use::carve_plain_pumpkin(before, face, horizontal_facing(p.yaw)),
            _ => None,
        };
        let Some(after) = after else {
            return false;
        };
        if before == after {
            return true;
        }
        let [x, y, z] = p.pos;
        let visible = clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        });
        if !visible || !self.change_blocks(ctx, &[(pos, after)], None) {
            self.resend_block(ctx, player, pos);
        }
        true
    }

    fn try_ignite_soul_fire(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        let p = &self.players[player];
        if p.game_mode != GameMode::Creative
            || !self.vetted_terrain_item_target(ctx, player, pos)
            || !p.inventory.main_hand().is_some_and(|held| {
                morecore_data::ITEMS
                    .get(usize::from(held.item))
                    .is_some_and(|i| block::soul_fire::is_igniter(i.name, held.count, held.damage))
            })
        {
            return false;
        }
        let Some((floor, target)) = block::soul_fire::cells(pos, face) else {
            return false;
        };
        let (min_y, max_y) = self.build_limits(ctx, p);
        if !(min_y..=max_y).contains(&floor.y)
            || !(min_y..=max_y).contains(&target.y)
            || (face.is_horizontal()
                && !self
                    .chunks
                    .loaded_terrain_block(pos)
                    .is_some_and(|s| s.is_valid() && s.block().name == "stone"))
        {
            return false;
        }
        let Some(support) = self.chunks.loaded_terrain_block(floor) else {
            return false;
        };
        if !block::soul_fire::supports(support) {
            return false;
        }
        if !self.may_build_at(ctx, player, target) {
            return true;
        }
        let Some(fire) = block::soul_fire::ignition(support, self.chunks.loaded_terrain_block(target)) else {
            return true;
        };
        let [x, y, z] = p.pos;
        if clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            self.change_blocks(ctx, &[(target, fire)], None);
        }
        true
    }

    fn try_use_creative_wood_or_copper(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        use block::toggle_use::CopperUse;
        let p = &self.players[player];
        if p.game_mode != GameMode::Creative || !self.vetted_terrain_item_target(ctx, player, pos) {
            return false;
        }
        let Some(held) = p.inventory.main_hand() else {
            return false;
        };
        let Some(item) = morecore_data::ITEMS.get(usize::from(held.item)) else {
            return false;
        };
        let action = match item.name {
            "honeycomb" if held.damage == 0 && (1..=i32::from(item.max_stack)).contains(&held.count) => {
                CopperUse::Wax
            }
            "wooden_axe" | "stone_axe" | "iron_axe" | "golden_axe" | "diamond_axe" | "netherite_axe"
            | "copper_axe"
                if held.count == 1 =>
            {
                CopperUse::Scrape
            }
            _ => return false,
        };
        let Some(next) = self.chunks.loaded_terrain_block(pos).and_then(|state| {
            let stripped = match action {
                CopperUse::Scrape => block::toggle_use::strip_pillar(state),
                CopperUse::Wax => None,
            };
            stripped.or_else(|| {
                (p.version != ProtocolVersion::V1_16_5)
                    .then(|| block::toggle_use::use_copper(state, action))
                    .flatten()
            })
        }) else {
            return false;
        };
        let [x, y, z] = p.pos;
        let visible = clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        });
        if !visible || !self.change_blocks(ctx, &[(pos, next)], None) {
            self.resend_block(ctx, player, pos);
        }
        true
    }

    /// Handle a known visible detector without loading terrain or changing a hand.
    /// A recognized but refused main-hand click only corrects client prediction.
    fn try_sample_daylight_detector(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
        sequence: i32,
    ) -> bool {
        let p = &self.players[player];
        if !self.may_use(pos.chunk()) || !p.view.sent.contains(&pos.chunk()) {
            return false;
        }
        let Some(old) = self
            .chunks
            .loaded_terrain_block(pos)
            .filter(|&state| block::toggle_use::is_daylight_detector(state))
        else {
            return false;
        };
        let modern = p.version != ProtocolVersion::V1_16_5;
        let [x, y, z] = p.pos;
        let admitted = ctx.world.dimension == Dimension::Overworld
            && matches!(p.game_mode, GameMode::Survival | GameMode::Creative)
            && p.vitals.is_alive()
            && (!modern
                || (sequence >= 0 && p.last_daylight_use_sequence.is_none_or(|last| sequence > last)))
            && self.vetted_terrain_item_target(ctx, player, pos)
            && self.chunks.loaded_surface_open_sky(pos)
            && clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                self.may_use(sample.chunk())
                    && self
                        .chunks
                        .loaded_terrain_block(sample)
                        .is_some_and(BlockState::is_air)
            });
        if admitted
            && let Some(next) = block::toggle_use::sample_daylight_detector_click(old, ctx.world.day_time)
            && self.change_blocks(ctx, &[(pos, next)], None)
        {
            if modern {
                self.players[player].last_daylight_use_sequence = Some(sequence);
            }
            self.watch_daylight_detector(ctx, pos);
            self.certify_daylight_sample(ctx, pos, next);
            if ctx.config.experimental_daylight_detector_lamps {
                self.refresh_direct_lamps(ctx, &[(pos, next)]);
            }
            return true;
        }
        self.players[player].conn.send(&BlockUpdate { pos, state: old.0 });
        true
    }

    fn try_toggle_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) -> bool {
        let p = &self.players[i];
        let (min, max) = self.build_limits(ctx, p);
        let allowed = |target: BlockPos| {
            (min..=max).contains(&target.y)
                && p.view.sent.contains(&target.chunk())
                && self.may_build_at(ctx, i, target)
        };
        if !allowed(pos) {
            return false;
        }
        let Some(state) = self.chunks.block(pos) else {
            return false;
        };
        if state.is_valid() && state.block().name == "note_block" {
            if p.inventory.main_hand().is_some() || p.inventory.off_hand().is_some() {
                return false;
            }
            return self.try_tune_plain_note(ctx, pos, state);
        }
        if let Some(edits) = block::door_use::toggle_door(pos, state, |s| self.chunks.block(s)) {
            let actor = p.id;
            if !edits.iter().all(|(pos, _)| allowed(*pos)) || !self.change_blocks(ctx, &edits, None) {
                return false;
            }
            if let Some(sound) = block::door_use::plain_door_sound(edits[0].1) {
                self.broadcast_predicted_block_sound(ctx, actor, pos, sound, 0.95);
            }
            return true;
        }
        if ctx.config.experimental_repeaters {
            if let Some(toggled) = block::repeater_state::cycle_delay(state) {
                let edit = [(pos, toggled)];
                if !self.can_change_blocks_raw(ctx, &edit) || self.set_block(pos, toggled, ctx) != Some(state)
                {
                    return false;
                }
                if !self.buttons.rebind_repeater_delay(pos, state, toggled) {
                    self.cancel_button(pos);
                }
                self.publish_block_change_after_timer(ctx, pos, state, toggled, None);
                self.notify_block_changes(ctx, &edit);
                return true;
            }
        }
        if ctx.config.experimental_comparators {
            if let Some(toggled) = block::comparator_state::cycle_mode(state) {
                return self.change_blocks(ctx, &[(pos, toggled)], None);
            }
        }
        if let Some(toggled) = block::toggle_use::toggle_single(state) {
            let actor = p.id;
            if !self.change_blocks(ctx, &[(pos, toggled)], None) {
                return false;
            }
            if let Some(sound) = block::toggle_use::plain_wooden_trapdoor_sound(toggled) {
                self.broadcast_predicted_block_sound(ctx, actor, pos, sound, 0.95);
            }
            return true;
        }
        let facing = horizontal_facing(p.yaw);
        if let Some(toggled) = block::toggle_use::toggle_gate(state, facing) {
            return self.change_blocks(ctx, &[(pos, toggled)], None);
        }
        use block::toggle_use::ButtonPress;
        match block::toggle_use::press_button(state) {
            Some(ButtonPress::AlreadyPowered) => true,
            Some(ButtonPress::New {
                pressed,
                released,
                delay,
            }) => {
                let Some(due) = ctx.tick.checked_add(delay) else {
                    return false;
                };
                if !self.buttons.can_schedule(pos) || !self.change_blocks(ctx, &[(pos, pressed)], None) {
                    return false;
                }
                let scheduled = self.schedule_button(super::button_queue::ButtonRelease {
                    pos,
                    expected: pressed,
                    released,
                    due,
                    kind: super::button_queue::ReleaseKind::Button,
                });
                debug_assert!(scheduled);
                true
            }
            None => false,
        }
    }

    pub(super) fn handle_use_item_on(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        hand: Hand,
        hit: (BlockPos, Direction, [f32; 3]),
        sequence: i32,
    ) {
        let (pos, face, cursor) = hit;
        self.ack_block_changes(i, sequence);
        let p = &self.players[i];
        if p.open_workbench.is_some() || p.open_furnace.is_some() {
            return;
        }
        if !can_reach(p, pos) {
            return;
        }
        // The hit point must be on (or right next to) the clicked block.
        if cursor
            .iter()
            .any(|&c| !c.is_finite() || (f64::from(c) - 0.5).abs() >= 1.000_000_1)
        {
            tracing::warn!(
                "Rejecting a block click from {}: the hit point is off the block",
                p.name()
            );
            return;
        }
        let (_, max_y) = self.build_limits(ctx, p);
        let may_use_block = p.game_mode != GameMode::Spectator
            && p.awaiting_teleport.is_none()
            && !p.dimension_switch_pending
            && p.inventory.cursor().is_none()
            && (!p.sneaking || (p.inventory.main_hand().is_none() && p.inventory.off_hand().is_none()));
        if may_use_block && ctx.config.experimental_furnace && self.try_open_furnace(ctx, i, pos) {
            return;
        }
        if may_use_block && ctx.config.experimental_workbench && self.try_open_workbench(ctx, i, pos) {
            return;
        }
        if may_use_block
            && (ctx.config.experimental_chests || ctx.config.experimental_retained_chest_view)
            && self.try_open_chest(ctx, i, pos)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_sweet_berry_harvest
            && hand == Hand::Main
            && self.try_pick_sweet_berries(ctx, i, pos, face, sequence)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_redstone_ore_touch
            && hand == Hand::Main
            && self.try_touch_redstone_ore(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_soul_fire_ignition
            && hand == Hand::Main
            && self.try_ignite_soul_fire(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_dragon_egg_teleport
            && hand == Hand::Main
            && self.try_teleport_dragon_egg(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && (ctx.config.experimental_floor_bell_ring
                || ctx.config.experimental_ceiling_bell_ring
                || ctx.config.experimental_wall_bell_ring)
            && hand == Hand::Main
            && self.try_ring_mounted_bell(ctx, i, pos, face, cursor[1])
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_plain_composters
            && hand == Hand::Main
            && self.try_use_plain_composter(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_plain_flower_pots
            && hand == Hand::Main
            && self.try_use_plain_flower_pot(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && (ctx.config.experimental_survival_cauldron_water
                || ctx.config.experimental_survival_cauldron_powder_snow
                || ctx.config.experimental_survival_cauldron_lava_draw
                || ctx.config.experimental_survival_cauldron_lava_refill)
            && self.try_exchange_cauldron(ctx, i, hand, (pos, face), sequence)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_block_use
            && hand == Hand::Main
            && (self.try_use_plain_candle(ctx, i, pos, face, cursor[1])
                || self.try_decorate_plain_cake(ctx, i, pos, face))
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_block_use
            && ctx.config.experimental_food
            && hand == Hand::Main
            && self.try_bite_plain_cake(ctx, i, pos, face, sequence)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_block_use
            && hand == Hand::Main
            && self.try_use_creative_target_item(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_block_use
            && hand == Hand::Main
            && self.try_use_creative_wood_or_copper(ctx, i, pos, face)
        {
            return;
        }
        if may_use_block
            && ctx.config.experimental_daylight_detector_use
            && hand == Hand::Main
            && self.try_sample_daylight_detector(ctx, i, pos, face, sequence)
        {
            return;
        }
        if may_use_block && ctx.config.experimental_block_use && self.try_toggle_block(ctx, i, pos) {
            let p = &mut self.players[i];
            let slot = p.inventory.hand_slot(hand);
            if p.game_mode == GameMode::Survival && p.inventory.get(slot).is_some() {
                p.inventory.sync_slot(slot);
            }
            return;
        }
        let p = &self.players[i];
        let slot = p.inventory.hand_slot(hand);
        let held = p.inventory.get(slot);
        if may_use_block
            && ctx.config.experimental_survival_path_flatten
            && hand == Hand::Main
            && p.game_mode == GameMode::Survival
            && self
                .chunks
                .loaded_terrain_block(pos)
                .is_some_and(block::toggle_use::dirt_path_source)
            && p.inventory
                .main_hand()
                .is_some_and(|item| morecore_data::item_by_name("wooden_shovel") == Some(item.item))
        {
            if !self.try_flatten_survival_path(ctx, i, pos, face) {
                let slot = self.players[i].inventory.hand_slot(hand);
                self.players[i].inventory.sync_slot(slot);
                if self.may_use(pos.chunk())
                    && self.players[i].view.sent.contains(&pos.chunk())
                    && let Some(state) = self.chunks.loaded_terrain_block(pos)
                {
                    self.players[i].conn.send(&BlockUpdate { pos, state: state.0 });
                }
            }
            return;
        }
        let plant = (p.game_mode == GameMode::Survival)
            .then(|| held.and_then(|stack| ManualPlant::enabled(ctx.config, stack)))
            .flatten();
        if let Some(plant) = plant {
            if !self.try_plant_crop(ctx, i, hand, (pos, face, sequence), plant) {
                self.players[i].inventory.sync_slot(slot);
                // Reject client prediction without loading or inventing terrain.
                for cell in [pos, pos.relative(face)] {
                    if !self.may_use(cell.chunk()) || !self.players[i].view.sent.contains(&cell.chunk()) {
                        continue;
                    }
                    if let Some(state) = self.chunks.loaded_terrain_block(cell) {
                        self.players[i].conn.send(&BlockUpdate {
                            pos: cell,
                            state: state.0,
                        });
                    }
                }
            }
            return;
        }
        let fertilize = ctx.config.experimental_crop_fertilization && held.is_some_and(is_bone_meal);
        let till = ctx.config.experimental_farmland_tilling && held.is_some_and(is_hoe);
        if fertilize || till {
            let changed = if fertilize {
                if ctx.config.experimental_tall_flower_fertilization
                    && let Some(lower) = self
                        .chunks
                        .loaded_terrain_block(pos)
                        .filter(|&state| tall_flower_drop(state).is_some())
                {
                    self.try_fertilize_tall_flower(ctx, i, hand, (pos, face, sequence), lower)
                } else {
                    self.try_fertilize_crop(ctx, i, hand, (pos, face, sequence))
                }
            } else {
                self.try_till_farmland(ctx, i, hand, pos, face)
            };
            if !changed {
                if self.players[i].game_mode == GameMode::Survival {
                    self.players[i].inventory.sync_slot(slot);
                }
                // Restore a loaded target after a rejected prediction without
                // generating chunks or fabricating an air update.
                let loaded = self.may_use(pos.chunk()) && self.players[i].view.sent.contains(&pos.chunk());
                if let Some(state) = loaded.then(|| self.chunks.block(pos)).flatten() {
                    self.players[i].conn.send(&BlockUpdate { pos, state: state.0 });
                }
            }
            return;
        }
        let mut placed = false;
        if pos.y > max_y {
            self.build_too_high(i, max_y);
        } else if p.awaiting_teleport.is_none()
            && p.inventory.cursor().is_none()
            && self.may_interact_at(ctx, i, pos)
        {
            placed = self.use_item_on_block(ctx, i, hand, pos, face, cursor);
            let p = &self.players[i];
            let holds_block = p
                .inventory
                .get(p.inventory.hand_slot(hand))
                .and_then(|s| block::item_block(s.item))
                .is_some();
            if !placed && face == Direction::Up && pos.y >= max_y && holds_block {
                self.build_too_high(i, max_y);
            }
        }
        if !placed {
            let p = &mut self.players[i];
            let slot = p.inventory.hand_slot(hand);
            let may_predict = p.inventory.get(slot).is_some_and(|item| {
                block::item_block(item.item).is_some()
                    || morecore_data::ITEMS
                        .get(usize::from(item.item))
                        .is_some_and(|info| info.name == "ender_eye")
            });
            if p.game_mode == GameMode::Survival && may_predict {
                p.inventory.sync_slot(slot);
            }
        }
        // Whatever happened, the client gets both blocks as the server has them.
        self.resend_block(ctx, i, pos);
        self.resend_block(ctx, i, pos.relative(face));
    }

    fn try_pick_sweet_berries(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
        sequence: i32,
    ) -> bool {
        let p = &self.players[player];
        let legacy = p.version == ProtocolVersion::V1_16_5;
        if p.game_mode != GameMode::Survival
            || !p.vitals.is_alive()
            || p.inventory.main_hand().is_some()
            || p.inventory.off_hand().is_some()
            || (!legacy
                && (sequence < 0 || p.last_crop_harvest_sequence.is_some_and(|last| sequence <= last)))
            || !self.vetted_terrain_item_target(ctx, player, pos)
        {
            return false;
        }
        let Some(state) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        if !block::crop_grow::can_pick_sweet_berries(state) {
            return false;
        }
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return false;
        }
        let Some(id) = ctx.ground_drop_id.and_then(|ids| ids.at(0)) else {
            return false;
        };
        if self.drop_slot_count() >= super::region::GROUND_ITEM_ADMISSION
            || self.ground_items.try_reserve(1).is_err()
        {
            return false;
        }
        use rand::Rng;
        let mut rng = rand::thread_rng();
        let Some((new, count)) = block::crop_grow::pick_sweet_berries(state, rng.gen_range(0..2)) else {
            return false;
        };
        let Some(berries) = morecore_data::item_by_name("sweet_berries") else {
            return false;
        };
        let stack = ItemStack::new(berries, count);
        let point = [
            f64::from(pos.x) + 0.375,
            f64::from(pos.y) + 0.125,
            f64::from(pos.z) + 0.5,
        ];
        let Some(item) = super::ground_item::GroundItem::new(
            id,
            rand::random::<u128>().max(1),
            point,
            stack,
            ctx.tick,
            ctx.world.min_y(),
            ctx.world.max_y(),
        ) else {
            return false;
        };
        let change = [(pos, new)];
        if !self.can_change_blocks_raw(ctx, &change) {
            return false;
        }
        let Some(old) = self.set_block(pos, new, ctx) else {
            return false;
        };
        debug_assert_eq!(old, state);
        self.add_ground_item(item);
        if !legacy {
            self.players[player].last_crop_harvest_sequence = Some(sequence);
        }
        self.publish_block_change(ctx, pos, old, new, None);
        self.notify_block_changes(ctx, &change);
        true
    }

    fn vetted_terrain_item_target(&self, ctx: &Shared<'_>, player: usize, pos: BlockPos) -> bool {
        let p = &self.players[player];
        let (min_y, max_y) = self.build_limits(ctx, p);
        !p.removed
            && p.awaiting_teleport.is_none()
            && !p.dimension_switch_pending
            && p.open_chest.is_none()
            && p.inventory.cursor().is_none()
            && (min_y..=max_y).contains(&pos.y)
            && p.view.sent.contains(&pos.chunk())
            && can_reach(p, pos)
            && self.may_build_at(ctx, player, pos)
    }

    fn try_plant_crop(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
        hit: (BlockPos, Direction, i32),
        plant: ManualPlant,
    ) -> bool {
        let (soil, face, sequence) = hit;
        let p = &self.players[player];
        let cocoa = matches!(plant, ManualPlant::Cocoa);
        let sequence_guard = matches!(
            plant,
            ManualPlant::SweetBerry | ManualPlant::SugarCane | ManualPlant::Cactus
        ) && p.version != ProtocolVersion::V1_16_5;
        let target = soil.relative(if cocoa { face } else { Direction::Up });
        let (min_y, max_y) = self.build_limits(ctx, p);
        if p.game_mode != GameMode::Survival
            || !p.vitals.is_alive()
            || (sequence_guard
                && (sequence < 0 || p.last_crop_harvest_sequence.is_some_and(|last| sequence <= last)))
            || !self.vetted_terrain_item_target(ctx, player, soil)
            || (cocoa
                && (!face.is_horizontal()
                    || !self.may_use(target.chunk())
                    || !p.view.sent.contains(&target.chunk())))
            || !(min_y..=max_y).contains(&target.y)
            || !self.may_build_at(ctx, player, target)
        {
            return false;
        }
        let Some(plan) = plant.consume_plan(&p.inventory, hand) else {
            return false;
        };
        let Some(crop) = plant.state(
            self.chunks.loaded_terrain_block(soil),
            self.chunks.loaded_terrain_block(target),
            face,
        ) else {
            return false;
        };
        if matches!(plant, ManualPlant::SugarCane) && !block::sugar_cane_supported(&self.blocks(ctx), target)
        {
            return false;
        }
        if matches!(plant, ManualPlant::Cactus)
            && (!block::cactus_supported(&self.blocks(ctx), target)
                || self.players.iter().any(|other| {
                    !other.removed && other.game_mode != GameMode::Spectator && overlaps(other, target)
                }))
        {
            return false;
        }
        let change = [(target, crop)];
        if !self.can_change_blocks_raw(ctx, &change) {
            return false;
        }
        let Some(old) = self.set_block(target, crop, ctx).filter(|old| *old != crop) else {
            return false;
        };
        // This synchronous write cannot change either held slot. Publish only
        // after committing the exact authoritative inventory plan.
        if !self.players[player].inventory.commit_plain_hand_unit(plan) {
            let restored = self.set_block(target, old, ctx);
            debug_assert_eq!(restored, Some(crop));
            return false;
        }
        if sequence_guard {
            self.players[player].last_crop_harvest_sequence = Some(sequence);
        }
        self.publish_block_change(ctx, target, old, crop, None);
        if ctx.config.experimental_placement_sound {
            self.broadcast_placement_sound(ctx, self.players[player].id, target, crop);
        }
        self.notify_block_changes(ctx, &change);
        true
    }

    fn try_flatten_survival_path(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        let p = &self.players[player];
        if !self.vetted_terrain_item_target(ctx, player, pos)
            || p.open_workbench.is_some()
            || !p.vitals.is_alive()
            || pos.y >= ctx.world.max_y()
        {
            return false;
        }
        let Some(plan) = p.inventory.plan_shovel_wear() else {
            return false;
        };
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && p.view.sent.contains(&sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return false;
        }
        let Some((state, above)) = self
            .chunks
            .loaded_terrain_block(pos)
            .zip(self.chunks.loaded_terrain_block(pos.relative(Direction::Up)))
        else {
            return false;
        };
        let Some(new) = block::toggle_use::flatten_dirt_path(state, above, face) else {
            return false;
        };
        let change = [(pos, new)];
        if !self.can_change_blocks_raw(ctx, &change) {
            return false;
        }
        let Some(old) = self.set_block(pos, new, ctx).filter(|old| *old != new) else {
            return false;
        };
        // Same region owner; the terrain setter cannot mutate the actor inventory.
        let committed = self.players[player].inventory.commit_shovel_wear(plan);
        debug_assert!(committed);
        self.publish_block_change(ctx, pos, old, new, None);
        self.notify_block_changes(ctx, &change);
        true
    }

    fn try_till_farmland(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
        pos: BlockPos,
        face: Direction,
    ) -> bool {
        let p = &self.players[player];
        if !self.vetted_terrain_item_target(ctx, player, pos) || pos.y >= ctx.world.max_y() {
            return false;
        }
        let wear = match p.game_mode {
            GameMode::Creative
                if p.inventory
                    .get(p.inventory.hand_slot(hand))
                    .is_some_and(usable_creative_hoe) =>
            {
                None
            }
            GameMode::Survival
                if ctx.config.experimental_survival_farmland_tilling && p.vitals.is_alive() =>
            {
                let [x, y, z] = p.pos;
                if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                    self.may_use(sample.chunk())
                        && p.view.sent.contains(&sample.chunk())
                        && self
                            .chunks
                            .loaded_terrain_block(sample)
                            .is_some_and(BlockState::is_air)
                }) {
                    return false;
                }
                let Some(plan) = p.inventory.plan_hoe_wear(hand) else {
                    return false;
                };
                Some(plan)
            }
            _ => return false,
        };
        let Some(state) = self.chunks.loaded_terrain_block(pos) else {
            return false;
        };
        let above = self.chunks.loaded_terrain_block(pos.relative(Direction::Up));
        let Some(new) = block::farmland_till::till(state, above, face) else {
            return false;
        };
        // A planned wear token must not be used for a rejected block write.
        // Set terrain and commit its matching tool wear before publishing
        // either the changed block or its downstream notifications.
        let change = [(pos, new)];
        if !self.can_change_blocks_raw(ctx, &change) {
            return false;
        }
        let Some(old) = self.set_block(pos, new, ctx).filter(|old| *old != new) else {
            return false;
        };
        if let Some(plan) = wear {
            // The owned terrain setter cannot mutate the actor's inventory.
            let committed = self.players[player].inventory.commit_hoe_wear(plan);
            debug_assert!(committed);
        }
        self.publish_block_change(ctx, pos, old, new, None);
        self.notify_block_changes(ctx, &change);
        true
    }

    /// One trusted bone meal yields exactly one ordinary copy from an intact
    /// lower tall-flower half. No terrain edit or duplicate entity on rejection.
    fn try_fertilize_tall_flower(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
        hit: (BlockPos, Direction, i32),
        lower: BlockState,
    ) -> bool {
        let (pos, face, sequence) = hit;
        let p = &self.players[player];
        let legacy = p.version == ProtocolVersion::V1_16_5;
        if hand != Hand::Main
            || p.game_mode != GameMode::Survival
            || !p.vitals.is_alive()
            || (!legacy
                && (sequence < 0 || p.last_crop_harvest_sequence.is_some_and(|last| sequence <= last)))
            || !self.vetted_terrain_item_target(ctx, player, pos)
            || !self
                .chunks
                .loaded_terrain_block(pos.relative(Direction::Up))
                .is_some_and(|upper| matching_tall_flower_upper(lower, upper))
            || !self
                .chunks
                .loaded_terrain_block(pos.relative(Direction::Down))
                .is_some_and(block::crop_soil::tall_flower_floor)
            || self.drop_slot_count() >= super::region::GROUND_ITEM_ADMISSION
        {
            return false;
        }
        let [x, y, z] = p.pos;
        if !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
            self.may_use(sample.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(sample)
                    .is_some_and(BlockState::is_air)
        }) {
            return false;
        }
        let Some(payment) = survival_fertilizer(&p.inventory, hand) else {
            return false;
        };
        let Some(stack) = tall_flower_drop(lower) else {
            return false;
        };
        let Some(id) = ctx.ground_drop_id.and_then(|ids| ids.at(0)) else {
            return false;
        };
        let [x, y, z] = [pos.x, pos.y, pos.z].map(f64::from);
        let Some(drop) = super::ground_item::GroundItem::new(
            id,
            rand::random::<u128>().max(1),
            [x + 0.5, y + 0.125, z + 0.5],
            stack,
            ctx.tick,
            ctx.world.min_y(),
            ctx.world.max_y(),
        ) else {
            return false;
        };
        if self.ground_items.try_reserve(1).is_err() {
            return false;
        }
        let p = &mut self.players[player];
        if !p.inventory.commit_plain_drop(payment) {
            return false;
        }
        if !legacy {
            p.last_crop_harvest_sequence = Some(sequence);
        }
        self.add_ground_item(drop);
        true
    }

    fn try_fertilize_crop(
        &mut self,
        ctx: &Shared<'_>,
        player: usize,
        hand: Hand,
        hit: (BlockPos, Direction, i32),
    ) -> bool {
        let (pos, face, sequence) = hit;
        if !self.vetted_terrain_item_target(ctx, player, pos) {
            return false;
        }
        let p = &self.players[player];
        let Some(stack) = p.inventory.get(p.inventory.hand_slot(hand)) else {
            return false;
        };
        if !is_bone_meal(stack)
            || stack.damage != 0
            || !(1..=i32::from(morecore_data::ITEMS[usize::from(stack.item)].max_stack))
                .contains(&stack.count)
        {
            return false;
        }
        if ctx.config.experimental_neighbor_connections
            && p.game_mode == GameMode::Creative
            && p.version != ProtocolVersion::V1_16_5
            && hand == Hand::Main
            && let Some(base) = self
                .chunks
                .loaded_terrain_block(pos)
                .filter(|s| s.is_valid() && s.block().name == "pale_moss_carpet")
        {
            let upper = pos.relative(Direction::Up);
            let read = |cell: BlockPos| {
                (cell.chunk() == pos.chunk() && (ctx.world.min_y()..=ctx.world.max_y()).contains(&cell.y))
                    .then(|| self.chunks.loaded_terrain_block(cell))
                    .flatten()
            };
            let horizontal = [
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ];
            let Some((lower, top)) = block::pale_moss_bone_meal(
                base,
                read(pos.relative(Direction::Down)),
                read(upper),
                horizontal.map(|side| read(pos.relative(side))),
                horizontal.map(|side| read(upper.relative(side))),
            ) else {
                return false;
            };
            let [x, y, z] = p.pos;
            return self.vetted_terrain_item_target(ctx, player, upper)
                && clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                    self.may_use(sample.chunk())
                        && self
                            .chunks
                            .loaded_terrain_block(sample)
                            .is_some_and(BlockState::is_air)
                })
                && self.change_blocks(ctx, &[(pos, lower), (upper, top)], None);
        }
        if ctx.config.experimental_seagrass_support
            && p.game_mode == GameMode::Creative
            && hand == Hand::Main
            && let Some(short) = self
                .chunks
                .loaded_terrain_block(pos)
                .filter(|s| s.block().name == "seagrass")
        {
            let Some(y) = pos.y.checked_add(1).filter(|&y| y <= ctx.world.max_y()) else {
                return false;
            };
            let upper = BlockPos::new(pos.x, y, pos.z);
            let floor = pos.relative(Direction::Down);
            let [x, y, z] = p.pos;
            if !self.vetted_terrain_item_target(ctx, player, upper)
                || !clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                    self.may_use(sample.chunk())
                        && self.chunks.loaded_terrain_block(sample).is_some_and(|s| {
                            s.is_valid() && (s.is_air() || block::concrete_contact::free_source(s))
                        })
                })
            {
                return false;
            }
            return block::seagrass_support::fertilize(
                short,
                self.chunks.loaded_terrain_block(upper),
                self.chunks.loaded_terrain_block(floor),
            )
            .is_some_and(|(bottom, top)| self.change_blocks(ctx, &[(pos, bottom), (upper, top)], None));
        }
        if p.game_mode == GameMode::Creative
            && hand == Hand::Main
            && let Some(plant) = self
                .chunks
                .loaded_terrain_block(pos)
                .filter(|&s| block::crop_grow::is_two_cell_bone_meal_plant(s))
        {
            let Some(y) = pos.y.checked_add(1).filter(|&y| y <= ctx.world.max_y()) else {
                return false;
            };
            let above = BlockPos::new(pos.x, y, pos.z);
            let floor = pos.relative(Direction::Down);
            let Some((base, top)) = block::crop_grow::two_cell_bone_meal(
                plant,
                self.chunks.loaded_terrain_block(floor),
                self.chunks.loaded_terrain_block(above),
            ) else {
                return false;
            };
            let [x, y, z] = p.pos;
            return self.vetted_terrain_item_target(ctx, player, above)
                && clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                    self.may_use(sample.chunk())
                        && self
                            .chunks
                            .loaded_terrain_block(sample)
                            .is_some_and(BlockState::is_air)
                })
                && self.change_blocks(ctx, &[(pos, base), (above, top)], None);
        }
        if p.game_mode == GameMode::Creative
            && p.version != ProtocolVersion::V1_16_5
            && hand == Hand::Main
            && let Some(rooted) = self
                .chunks
                .loaded_terrain_block(pos)
                .filter(|s| s.is_valid() && s.block().name == "rooted_dirt")
        {
            let Some(y) = pos.y.checked_sub(1).filter(|&y| y >= ctx.world.min_y()) else {
                return false;
            };
            let below = BlockPos::new(pos.x, y, pos.z);
            let Some(hanging) =
                block::crop_grow::rooted_dirt_bone_meal(rooted, self.chunks.loaded_terrain_block(below))
            else {
                return false;
            };
            let [x, y, z] = p.pos;
            return self.vetted_terrain_item_target(ctx, player, below)
                && clear_mining_ray([x, y + eye_height(p), z], pos, face, |sample| {
                    self.may_use(sample.chunk())
                        && self
                            .chunks
                            .loaded_terrain_block(sample)
                            .is_some_and(BlockState::is_air)
                })
                && self.change_blocks(ctx, &[(below, hanging)], None);
        }
        let consume = match p.game_mode {
            GameMode::Creative => None,
            GameMode::Survival => {
                let Some(plan) = survival_fertilizer(&p.inventory, hand) else {
                    return false;
                };
                Some(plan)
            }
            _ => return false,
        };
        let Some(state) = self
            .chunks
            .block(pos)
            .filter(|&state| block::crop_grow::can_fertilize(state))
        else {
            return false;
        };
        let beetroot = state.block().name == "beetroots";
        let sweet_berry = state.block().name == "sweet_berry_bush";
        let track_replay = (beetroot || sweet_berry) && p.version != ProtocolVersion::V1_16_5;
        let last_sequence = if beetroot {
            p.last_beetroot_fertilize_sequence
        } else {
            // Modern block predictions use the same increasing sequence for
            // berry picking, fertilizer and the other manual harvest packets.
            p.last_crop_harvest_sequence
        };
        if ((beetroot || sweet_berry) && !p.vitals.is_alive())
            || (track_replay && (sequence < 0 || last_sequence.is_some_and(|last| sequence <= last)))
        {
            return false;
        }
        let supported = if state.block().name == "cocoa" {
            let Some(facing) = Direction::ALL
                .into_iter()
                .find(|facing| facing.is_horizontal() && state.get("facing") == Some(facing.name()))
            else {
                return false;
            };
            let support = pos.relative(facing);
            self.may_use(support.chunk())
                && self.chunks.loaded_terrain_block(support).is_some_and(|log| {
                    log.is_valid() && morecore_data::block_has_tag(log.block_id(), "jungle_logs")
                })
        } else if sweet_berry {
            self.chunks
                .loaded_terrain_block(pos.relative(Direction::Down))
                .is_some_and(|soil| block::crop_soil::supports(state, soil) == Some(true))
        } else {
            self.chunks
                .block(pos.relative(Direction::Down))
                .is_some_and(|soil| block::crop_soil::supports(state, soil) == Some(true))
        };
        if !supported {
            return false;
        }
        use rand::Rng;
        let increase = rand::thread_rng().gen_range(2..=5);
        let Some(grown) = block::crop_grow::fertilize(state, increase) else {
            return false;
        };
        let change = [(pos, grown)];
        if !self.can_change_blocks_raw(ctx, &change) {
            return false;
        }
        let old = if grown == state {
            None // Vanilla accepts an immature beetroot use even when the roll adds zero.
        } else {
            let Some(old) = self.set_block(pos, grown, ctx) else {
                return false;
            };
            debug_assert_eq!(old, state);
            Some(old)
        };
        if let Some(plan) = consume {
            if !self.players[player].inventory.commit_plain_drop(plan) {
                if let Some(old) = old {
                    let restored = self.set_block(pos, old, ctx);
                    debug_assert_eq!(restored, Some(grown));
                }
                return false;
            }
        }
        if track_replay {
            if beetroot {
                self.players[player].last_beetroot_fertilize_sequence = Some(sequence);
            } else {
                self.players[player].last_crop_harvest_sequence = Some(sequence);
            }
        }
        if let Some(old) = old {
            self.publish_block_change(ctx, pos, old, grown, None);
            self.notify_block_changes(ctx, &change);
        }
        true
    }

    fn build_too_high(&mut self, i: usize, max_y: i32) {
        // 1.16.5 states the build height (256), later versions the highest block (319).
        let limit = if self.players[i].version == ProtocolVersion::V1_16_5 {
            max_y + 1
        } else {
            max_y
        };
        let text = Text::translatable("build.tooHigh", vec![Text::literal(limit.to_string())])
            .color(NamedColor::Red);
        self.players[i].conn.send(&SystemChat {
            content: text,
            overlay: true,
        });
    }

    /// A click on a block with the item in `hand`; returns whether a block was placed.
    fn use_item_on_block(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        hand: Hand,
        pos: BlockPos,
        face: Direction,
        cursor: [f32; 3],
    ) -> bool {
        if ctx.config.persistent_world && !self.chunks.is_loaded(pos.chunk()) {
            return false;
        }
        let clicked = self.block(pos, ctx).unwrap_or(BlockState::AIR);
        let p = &self.players[i];
        if p.game_mode == GameMode::Spectator {
            return false;
        }
        let inv = &p.inventory;
        let has_items = inv.main_hand().is_some() || inv.off_hand().is_some();
        if p.game_mode == GameMode::Adventure {
            return false;
        }
        let Some(stack) = inv.get(inv.hand_slot(hand)) else {
            return false;
        };
        let Some(info) = morecore_data::ITEMS.get(usize::from(stack.item)) else {
            return false;
        };
        let item_name = info.name;
        let extend_hanging_sign =
            item_name.ends_with("_hanging_sign") && block::wall_hanging_sign_end(clicked, face);
        if hand == Hand::Main
            && !(p.sneaking && has_items)
            && block::takes_click(clicked)
            && !extend_hanging_sign
        {
            // Editable sign faces and other blocks still consume the click.
            return false;
        }
        if item_name == "ender_eye" {
            let creative = p.game_mode == GameMode::Creative;
            let slot = inv.hand_slot(hand);
            let (min_y, max_y) = self.build_limits(ctx, p);
            let changes = (ctx.config.multiworld && ctx.world.dimension == Dimension::Overworld)
                .then(|| {
                    block::end_frame::insert_eye(
                        pos,
                        clicked,
                        |test| {
                            if !(min_y..=max_y).contains(&test.y) || !self.may_use(test.chunk()) {
                                return None;
                            }
                            self.chunks.block(test)
                        },
                        |test| {
                            (min_y..=max_y).contains(&test.y)
                                && self.may_build_at(ctx, i, test)
                                && self.chunks.is_loaded(test.chunk())
                        },
                    )
                })
                .flatten();
            let Some(changes) = changes else {
                return false;
            };
            if !self.change_blocks(ctx, &changes, None) {
                return false;
            }
            if !creative {
                self.players[i]
                    .inventory
                    .set(slot, Some(ItemStack::new(stack.item, stack.count - 1)));
            }
            return true;
        }
        if block::nether_frame::portal_igniter(
            item_name,
            p.game_mode == GameMode::Creative,
            stack.count,
            stack.damage,
        ) {
            if !ctx.config.multiworld
                || ctx.world.dimension == Dimension::End
                || clicked.block().name != "obsidian"
            {
                return false;
            }
            let (min_y, max_y) = self.build_limits(ctx, p);
            let Some(changes) = block::nether_frame::ignition(pos.relative(face), |test| {
                if !(min_y..=max_y).contains(&test.y)
                    || !self.may_build_at(ctx, i, test)
                    || !self.chunks.is_loaded(test.chunk())
                {
                    return None;
                }
                self.chunks.block(test)
            }) else {
                return false;
            };
            // Item durability/components are not implemented; do not consume the whole tool.
            return self.change_blocks(ctx, &changes, None);
        }
        let Some(item_block) = block::item_block(stack.item) else {
            return false;
        };
        let (min_y, max_y) = self.build_limits(ctx, p);
        let placement_ctx = PlaceContext {
            clicked: pos,
            face,
            cursor,
            yaw: p.yaw,
            pitch: p.pitch,
            sneaking: p.sneaking,
            min_y,
            max_y,
        };
        let creative = p.game_mode == GameMode::Creative;
        let admin = creative && p.op_level >= 2;
        let mut blocks = self.blocks(ctx);
        let placement = if creative && ctx.config.experimental_crop_soil {
            block::place_with_crop_soil(&mut blocks, item_block, &placement_ctx)
        } else {
            block::place(&mut blocks, item_block, &placement_ctx)
        };
        let Some(mut placement) = placement else {
            return false;
        };
        if blocks.missing
            || placement
                .parts
                .iter()
                .any(|(pos, _)| !self.may_build_at(ctx, i, *pos))
        {
            for &(part, _) in &placement.parts {
                self.resend_block(ctx, i, part);
            }
            return false;
        }
        if ctx.config.experimental_block_use && placement.parts[0].1.block().name == "note_block" {
            let below = placement.parts[0].0.relative(Direction::Down);
            if let Some(base) = self.chunks.loaded_terrain_block(below) {
                if let Some(instrument) = block::toggle_use::plain_note_instrument(base) {
                    if let Some(adjusted) = placement.parts[0].1.with("instrument", instrument) {
                        placement.parts[0].1 = adjusted;
                    }
                }
            }
        }
        if ctx.config.experimental_concrete_water_contact {
            let (pos, state) = placement.parts[0];
            let loaded = |p: BlockPos| {
                self.may_use(p.chunk())
                    .then(|| self.chunks.loaded_terrain_block(p))
                    .flatten()
            };
            if let Some(concrete) = block::concrete_contact::harden(pos, state, loaded(pos), loaded) {
                placement.parts[0].1 = concrete;
            }
        }
        if creative
            && ctx.config.experimental_scaffolding_stone_pillar
            && face == Direction::Up
            && placement.parts[0].1.block().name == "scaffolding"
        {
            let (target, placed) = placement.parts[0];
            let base = target.relative(Direction::Down);
            if self.may_use(base.chunk()) {
                let below = self.chunks.loaded_terrain_block(base);
                let stable = block::scaffolding_pillar::stable(placed, below, || {
                    self.chunks.loaded_terrain_block(base.relative(Direction::Down))
                });
                let braced = || {
                    if !ctx.config.experimental_scaffolding_stone_cantilever || base != pos {
                        return None;
                    }
                    block::scaffolding_pillar::above_braced_arm(placed, below, |side| {
                        let anchor = base.relative(side);
                        if anchor.chunk() != base.chunk() {
                            return None;
                        }
                        Some((
                            self.chunks.loaded_terrain_block(anchor)?,
                            self.chunks
                                .loaded_terrain_block(anchor.relative(Direction::Down))?,
                        ))
                    })
                };
                if let Some(supported) = stable.or_else(braced) {
                    placement.parts[0].1 = supported;
                }
            }
        }
        if creative
            && ctx.config.experimental_scaffolding_stone_cantilever
            && placement_ctx.sneaking
            && face.is_horizontal()
            && placement.parts[0].1.block().name == "scaffolding"
        {
            let (target, placed) = placement.parts[0];
            if target == pos.relative(face)
                && target.chunk() == pos.chunk()
                && self.may_use(pos.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(target)
                    .is_some_and(BlockState::is_air)
                && let Some(braced) = block::scaffolding_pillar::cantilever(
                    placed,
                    self.chunks.loaded_terrain_block(pos),
                    self.chunks.loaded_terrain_block(pos.relative(Direction::Down)),
                    self.chunks.loaded_terrain_block(target.relative(Direction::Down)),
                )
            {
                placement.parts[0].1 = braced;
            }
        }
        if creative
            && ctx.config.experimental_seagrass_support
            && placement.parts[0].1.block().name == "seagrass"
        {
            let (pos, _) = placement.parts[0];
            let below = pos.relative(Direction::Down);
            if !self.may_use(pos.chunk())
                || !block::seagrass_support::can_place(
                    self.chunks.loaded_terrain_block(pos),
                    self.chunks.loaded_terrain_block(below),
                )
            {
                return false;
            }
        }
        if creative
            && ctx.config.experimental_bamboo_sapling_support
            && placement.parts[0].1.block().name == "bamboo_sapling"
        {
            let (pos, _) = placement.parts[0];
            let below = pos.relative(Direction::Down);
            if !self.may_use(pos.chunk())
                || !self
                    .chunks
                    .loaded_terrain_block(pos)
                    .is_some_and(BlockState::is_air)
                || !self
                    .chunks
                    .loaded_terrain_block(below)
                    .is_some_and(block::crop_soil::bamboo_sapling_floor)
            {
                return false;
            }
        }
        if creative
            && ctx.config.experimental_dead_bush_soil
            && placement.parts[0].1.block().name == "dead_bush"
        {
            let bottom = placement.parts[0].0.relative(Direction::Down);
            if self.may_use(bottom.chunk())
                && self
                    .chunks
                    .loaded_terrain_block(bottom)
                    .and_then(block::crop_soil::dead_bush_known_soil)
                    == Some(false)
            {
                return false;
            }
        }
        if creative
            && ctx.config.experimental_tall_flower_soil
            && block::crop_soil::is_lower_tall_land_plant(placement.parts[0].1)
        {
            let (lower, _) = placement.parts[0];
            let floor = lower.relative(Direction::Down);
            if !self.may_use(lower.chunk())
                || !self
                    .chunks
                    .loaded_terrain_block(floor)
                    .is_some_and(block::crop_soil::tall_flower_floor)
                || !placement.parts.iter().all(|&(pos, _)| {
                    self.chunks
                        .loaded_terrain_block(pos)
                        .is_some_and(BlockState::is_air)
                })
            {
                return false;
            }
        }
        if creative
            && ctx.config.experimental_chorus_flower_support
            && block::chorus_flower::flower(placement.parts[0].1)
        {
            let (at, _) = placement.parts[0];
            let loaded = |p: BlockPos| {
                (p.chunk() == at.chunk()
                    && self.may_use(p.chunk())
                    && (ctx.world.min_y()..=ctx.world.max_y()).contains(&p.y))
                .then(|| self.chunks.loaded_terrain_block(p))
                .flatten()
            };
            if !loaded(at).is_some_and(BlockState::is_air)
                || block::chorus_flower::supported(at, loaded) != Some(true)
            {
                return false;
            }
        }
        if ctx.config.experimental_wet_campfire_placement {
            let (at, state) = placement.parts[0];
            if state.get("waterlogged") == Some("true")
                && self.may_use(at.chunk())
                && let Some(cold) = block::toggle_use::extinguish_placed_source_campfire(
                    state,
                    self.chunks.loaded_terrain_block(at),
                )
            {
                placement.parts[0].1 = cold;
            }
        }
        if ctx.config.experimental_campfire_hay_signal {
            let (at, state) = placement.parts[0];
            if matches!(state.block().name, "campfire" | "soul_campfire")
                && self.may_use(at.chunk())
                && let Some(signaled) = block::campfire_signal::update(
                    state,
                    self.chunks.loaded_terrain_block(at.relative(Direction::Down)),
                )
            {
                placement.parts[0].1 = signaled;
            }
        }
        let (main_pos, main_state) = placement.parts[0];
        if block::is_admin_block(main_state) && !admin {
            return false;
        }
        if placement_overlaps(&placement.parts, |pos| {
            self.players
                .iter()
                .any(|o| o.game_mode != GameMode::Spectator && overlaps(o, pos))
        }) {
            // The caller already corrects the clicked and target cells.
            // A client may also have predicted the other half.
            for &(part, _) in placement.parts.iter().skip(1) {
                if part != pos && part != pos.relative(face) {
                    self.resend_block(ctx, i, part);
                }
            }
            return false;
        }
        let old_state = ctx
            .config
            .experimental_placement_sound
            .then(|| self.chunks.block(main_pos))
            .flatten();
        let dry_result = if ctx.config.experimental_nether_sponge_drying
            && self.may_use(main_pos.chunk())
            && self.chunks.loaded_terrain_block(main_pos).is_some()
        {
            block::sponge_pocket::dry_after_placement(main_state, ctx.world.dimension)
        } else {
            None
        };
        let dry_sponge = main_state.block().name == "sponge";
        let survival_drying =
            !creative && ctx.config.experimental_survival_sponge_pockets && dry_result.is_some();
        let survival_sponge = if !creative
            && ctx.config.experimental_survival_sponge_pockets
            && (dry_sponge || survival_drying)
        {
            let player = &self.players[i];
            if player.game_mode != GameMode::Survival || !player.vitals.is_alive() {
                return false;
            }
            let name = if survival_drying { "wet_sponge" } else { "sponge" };
            let Some(plan) = plan_sponge_hand(&player.inventory, hand, name) else {
                return false;
            };
            Some(plan)
        } else {
            None
        };
        if (creative || survival_drying)
            && let Some(dry) = dry_result
        {
            // Publish only the final dry state; an originally wet item must
            // not also invoke the separate source-pocket planner.
            placement.parts[0].1 = dry;
        }
        let mut sponge_drain = false;
        if dry_sponge
            && ((creative && ctx.config.experimental_sponge_source_pockets) || survival_sponge.is_some())
        {
            let pocket = block::sponge_pocket::absorb(main_pos, |pos| {
                ((ctx.world.min_y()..=ctx.world.max_y()).contains(&pos.y) && self.may_use(pos.chunk()))
                    .then(|| self.chunks.loaded_terrain_block(pos))
                    .flatten()
            });
            if let Some((wet, pocket)) = BlockState::default_of("wet_sponge").zip(pocket)
                && pocket.iter().all(|&(pos, _)| self.may_build_at(ctx, i, pos))
            {
                placement.parts[0].1 = wet;
                placement.parts.extend(pocket);
                sponge_drain = creative;
            }
        }
        if creative && ctx.config.experimental_lily_pad_surface {
            self.append_creative_pad_support_loss(ctx, i, &mut placement.parts);
        }
        if creative
            && ctx.config.experimental_nether_vine_extension
            && placement.parts.len() == 1
            && matches!(face, Direction::Up | Direction::Down)
        {
            let (new, tip) = placement.parts[0];
            let stem = pos.relative(face);
            if new == stem
                && matches!(tip.block().name, "twisting_vines" | "weeping_vines")
                && self.may_use(stem.chunk())
                && self.may_build_at(ctx, i, pos)
                && let Some(old) = self.chunks.loaded_terrain_block(pos)
                && let Some(body) = block::nether_vine_tip::extension(
                    old,
                    tip,
                    self.chunks.loaded_terrain_block(new),
                    self.chunks.loaded_terrain_block(pos.relative(face.opposite())),
                    face,
                )
            {
                placement.parts.push((pos, body));
            }
        }
        self.append_creative_wall_bell_support_gain(ctx, i, &mut placement.parts);
        self.append_creative_crop_removals(ctx, i, &mut placement.parts, sponge_drain);
        let unpaired_chest = (ctx.config.experimental_double_chests
            && main_state.block().name == "chest"
            && placement_ctx.sneaking
            && matches!(face, Direction::Up | Direction::Down))
        .then_some(main_pos);
        if !self.change_blocks_with_unpaired_chest(ctx, &placement.parts, None, unpaired_chest) {
            return false;
        }
        if ctx.config.experimental_daylight_detector_periodic
            && self.players[i].view.sent.contains(&main_pos.chunk())
        {
            self.watch_daylight_detector(ctx, main_pos);
        }
        if let Some(new) = old_state.and_then(|old| self.chunks.block(main_pos).filter(|&new| old != new)) {
            self.broadcast_placement_sound(ctx, self.players[i].id, main_pos, new);
        }
        if let Some(plan) = survival_sponge {
            // Terrain publication cannot edit this actor's held slots. The
            // preflight token remains exclusive between preparation and debit.
            let committed = self.players[i].inventory.commit_plain_hand_unit(plan);
            debug_assert!(committed);
        } else if !creative {
            self.players[i].inventory.consume(hand);
        }
        true
    }

    pub(super) fn handle_set_creative_slot(&mut self, i: usize, slot: i16, item: Option<ItemStack>) {
        let p = &mut self.players[i];
        if p.game_mode != GameMode::Creative {
            return;
        }
        let legacy = p.version == ProtocolVersion::V1_16_5;
        let valid_item = item.is_none_or(|s| {
            // 1.16.5 allowed any stack up to 64; later versions the item's own maximum.
            let max = if legacy {
                64
            } else {
                morecore_data::ITEMS
                    .get(usize::from(s.item))
                    .map_or(0, |info| i32::from(info.max_stack))
            };
            s.count <= max
        });
        // Slot -1 drops the item: item entities come with M3.
        if (1..inventory::SLOTS as i16).contains(&slot) && valid_item {
            if legacy {
                // 1.16.5 servers send the slot back, and 1.16.5 clients rely on it.
                p.inventory.set(slot as usize, item);
            } else {
                p.inventory.set_known(slot as usize, item);
            }
        }
    }

    pub(super) fn handle_set_held_item(&mut self, i: usize, slot: i16) {
        let p = &mut self.players[i];
        match u8::try_from(slot) {
            Ok(s) if s < 9 => {
                if p.inventory.selected() != s {
                    p.cancel_mining();
                }
                p.inventory.select(s);
            }
            _ => tracing::warn!("{} tried to select an invalid hotbar slot {slot}", p.name()),
        }
    }

    /// Middle click on a block (1.21.4+; older clients pick in creative themselves).
    pub(super) fn handle_pick_block(&mut self, ctx: &Shared<'_>, i: usize, pos: BlockPos) {
        let p = &self.players[i];
        if !can_reach(p, pos) || !self.chunks.is_loaded(pos.chunk()) {
            return;
        }
        let state = self.block(pos, ctx).unwrap_or(BlockState::AIR);
        let Some(item) = block::pick_item(state) else {
            return;
        };
        let p = &mut self.players[i];
        let creative = p.game_mode == GameMode::Creative;
        p.cancel_mining();
        p.inventory.pick(item, creative);
        let slot = p.inventory.selected();
        p.conn.send(&SetHeldItem { slot });
    }

    /// 1.16.5 Pick Item: a main inventory slot (inventory numbering) moves into the hotbar.
    pub(super) fn handle_pick_slot(&mut self, i: usize, slot: i32) {
        let Some(window) = usize::try_from(slot).ok().and_then(inventory::window_slot) else {
            return;
        };
        let p = &mut self.players[i];
        p.cancel_mining();
        p.inventory.pick_slot(window);
        let selected = p.inventory.selected();
        p.conn.send(&SetHeldItem { slot: selected });
    }

    pub(super) fn handle_melee_attack(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        entity_id: i32,
        teams: Option<&super::team::Teams>,
    ) {
        use super::combat_gear;
        use super::melee::{clear_hit, cooldown_ready};
        use morecore_protocol::packets::play::EquipmentSlot;

        let attacker = &mut self.players[i];
        let relevant_mode = |mode| matches!(mode, GameMode::Survival | GameMode::Adventure);
        if attacker.removed
            || !attacker.vitals.is_alive()
            || !relevant_mode(attacker.game_mode)
            || attacker.awaiting_teleport.is_some()
            || attacker.dimension_switch_pending
            || attacker.inventory.cursor().is_some()
            || attacker.entity_id == entity_id
            || attacker.last_melee_attempt == Some(ctx.tick)
            || !cooldown_ready(attacker.last_attack, ctx.tick)
        {
            return;
        }
        // Ignore more than one candidate per tick, including invalid targets.
        attacker.last_melee_attempt = Some(ctx.tick);
        let attacker = &self.players[i];
        // Ordinary attested stacks still permit a base hit. Opaque held
        // items and unmodeled equipment never fall back to base damage.
        let bare_hand = attacker.inventory.main_hand().is_none();
        let base_hit = bare_hand
            || (attacker.eating.hand().is_none() && attacker.inventory.melee_main_hand_is_passive());
        let (sword, pickaxe, raw_damage) = if base_hit {
            (None, None, 1.0)
        } else if ctx.config.experimental_combat_gear {
            if let Some(stack) = attacker.inventory.combat_sword() {
                let Some(spec) = combat_gear::sword(stack) else {
                    return;
                };
                (Some(stack), None, spec.damage)
            } else if let Some(tool) = attacker.inventory.selected_pickaxe().filter(|tool| {
                ctx.config.experimental_pickaxe_mining
                    && morecore_data::ITEMS
                        .get(usize::from(tool.stack().item))
                        .is_some_and(|item| item.name == "wooden_pickaxe")
            }) {
                // Wood contributes one point in addition to the player's base hit.
                (None, Some(tool), 2.0)
            } else {
                return;
            }
        } else {
            return;
        };
        let id = attacker.id;
        let [x, y, z] = attacker.pos;
        let eyes = [x, y + eye_height(attacker), z];
        let (yaw, pitch) = (attacker.yaw, attacker.pitch);
        let target_view = &attacker.view.sent;
        let Some(j) = self.players.iter().position(|p| p.entity_id == entity_id) else {
            return;
        };
        let target = &self.players[j];
        if target.removed
            || target.conn.is_closed()
            || !target.vitals.is_alive()
            || !relevant_mode(target.game_mode)
            || target.awaiting_teleport.is_some()
            || target.dimension_switch_pending
            || !target_view.contains(&target.chunk())
            || !target.viewers.contains(&id)
            || !cooldown_ready(target.last_melee_hurt, ctx.tick)
            || !target.inventory.melee_target_offhand_is_passive()
            || teams.is_some_and(|teams| teams.blocks_friendly_hit(attacker.name(), target.name()))
        {
            return;
        }
        let armor = if ctx.config.experimental_combat_gear {
            let Some(armor) = target.inventory.combat_armor() else {
                return;
            };
            armor
        } else {
            if [
                EquipmentSlot::Head,
                EquipmentSlot::Chest,
                EquipmentSlot::Legs,
                EquipmentSlot::Feet,
            ]
            .into_iter()
            .any(|slot| target.inventory.equipment(slot).is_some())
            {
                return;
            }
            [None; 4]
        };
        let Some((points, toughness)) =
            armor
                .into_iter()
                .flatten()
                .try_fold((0u8, 0u8), |(points, toughness), stack| {
                    let piece = combat_gear::armor(stack)?;
                    Some((
                        points.checked_add(piece.points)?,
                        toughness.checked_add(piece.toughness)?,
                    ))
                })
        else {
            return;
        };
        // The narrow experimental hit uses its existing attack cooldown.
        // Never infer a critical solely from the client saying "not grounded".
        let descending = ctx.config.experimental_vitals
            && !attacker.on_ground
            && !attacker.sprinting
            && attacker.fall.recent_descent(attacker.pos[1], ctx.tick);
        let hit_damage = if descending && bare_hand {
            raw_damage * 1.5
        } else if descending {
            sword
                .and_then(combat_gear::wooden_sword_critical)
                .unwrap_or(raw_damage)
        } else {
            raw_damage
        };
        let Some(damage) = combat_gear::reduce_damage(hit_damage, points, toughness) else {
            return;
        };
        let clear = clear_hit(eyes, yaw, pitch, target.pos, target.sneaking, |pos| {
            target_view.contains(&pos.chunk())
                && self.may_use(pos.chunk())
                && self.chunks.block(pos).is_some_and(BlockState::is_air)
        });
        if !clear {
            return;
        }
        let target = &mut self.players[j];
        // java minecraft:player_attack damage type: 0.1 victim food
        // exhaustion, independently of the already-charged attacker action.
        if !target.apply_hurt_with_exhaustion(
            damage,
            ctx.config.experimental_death,
            "You were hit by another player.",
            ctx.config.experimental_vitals.then_some(0.1),
        ) {
            return;
        }
        target.last_melee_hurt = Some(ctx.tick);
        if armor.iter().any(Option::is_some) {
            let worn = target.inventory.wear_combat_armor(armor);
            debug_assert!(worn);
        }
        let [tx, _, tz] = target.pos;
        let hit_angle = ((tz - z).atan2(tx - x).to_degrees() as f32 - target.yaw - 90.0).rem_euclid(360.0);
        if let Some(sword) = sword {
            let worn = self.players[i].inventory.wear_combat_sword(sword);
            debug_assert!(worn);
        }
        if let Some(tool) = pickaxe {
            let attacker = &mut self.players[i];
            let worn = attacker.inventory.wear_pickaxe_for_hit(tool);
            debug_assert!(worn);
            attacker.cancel_mining();
        }
        let attacker = &mut self.players[i];
        attacker.last_attack = Some(ctx.tick);
        // Only a landed hit costs hunger: all blocked/ignored attempts returned above.
        if ctx.config.experimental_vitals && attacker.vitals.exhaust_for_melee() {
            attacker.send_vitals();
        }
        super::tracker::broadcast_hurt(self, ctx, j, hit_angle);
    }

    pub(super) fn start_food(&mut self, ctx: &Shared<'_>, i: usize, hand: Hand) {
        let p = &mut self.players[i];
        if p.removed
            || p.awaiting_teleport.is_some()
            || p.dimension_switch_pending
            || !matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
            || p.open_chest.is_some()
            || p.open_workbench.is_some()
            || p.open_furnace.is_some()
            || p.inventory.cursor().is_some()
            || !p.vitals.is_alive()
        {
            return;
        }
        let previous = p.eating.hand();
        if let Some(plan) = p.inventory.plan_plain_food(hand).filter(|plan| {
            (ctx.config.experimental_chorus_fruit || !super::food::is_chorus_fruit(plan.stack()))
                && (p.vitals.can_eat()
                    || super::food::food(plan.stack()).is_some_and(|food| food.always_edible))
        }) {
            if p.eating.start(plan, ctx.tick) {
                p.cancel_mining();
                if ctx.config.experimental_vitals {
                    p.clear_disallowed_sprint();
                }
            }
        }
        p.metadata_dirty |= previous != p.eating.hand();
    }

    pub(super) fn tick_food(&mut self, ctx: &Shared<'_>, difficulty: u8) {
        use morecore_protocol::packets::play::EntityEvent;
        let mut completed = Vec::new();
        for (index, p) in self.players.iter_mut().enumerate() {
            if p.removed
                || p.awaiting_teleport.is_some()
                || p.dimension_switch_pending
                || !matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
            {
                p.cancel_eating();
                p.regen.reset();
                continue;
            }
            let previous = p.eating.hand();
            let candidate = previous
                .filter(|_| {
                    p.inventory.cursor().is_none()
                        && p.open_chest.is_none()
                        && p.open_workbench.is_none()
                        && p.open_furnace.is_none()
                        && p.vitals.is_alive()
                })
                .and_then(|hand| p.inventory.plan_plain_food(hand))
                .filter(|plan| {
                    super::food::food(plan.stack())
                        .is_some_and(|food| food.always_edible || p.vitals.can_eat())
                });
            let mut changed = false;
            if let Some((plan, food)) = p.eating.observe(candidate, ctx.tick) {
                // Compute stats first; neither hunger nor item count changes if the
                // authoritative inventory token is invalid at commit.
                let mut after = p.vitals;
                let accepted = if food.always_edible {
                    after.feed_always_edible(i32::from(food.nutrition), food.saturation)
                } else {
                    after.feed(i32::from(food.nutrition), food.saturation)
                };
                if accepted && p.inventory.commit_plain_consumption(plan, food.remainder) {
                    // An always-edible item can complete at full saturation.
                    // Publish the real consumption, but not a duplicate vitals packet.
                    changed = p.vitals.snapshot() != after.snapshot();
                    p.vitals = after;
                    p.conn.send(&EntityEvent {
                        entity_id: p.entity_id,
                        event: 9,
                    });
                    completed.push((
                        index,
                        super::food::is_honey_bottle(plan.stack()),
                        super::food::is_chorus_fruit(plan.stack()),
                    ));
                }
            }
            p.metadata_dirty |= previous != p.eating.hand();
            changed |= if difficulty == 0 {
                let changed = p.regen.tick_peaceful(ctx.tick, &mut p.vitals);
                let saturation = ctx.config.experimental_peaceful_saturation
                    && p.regen.tick_peaceful_saturation(ctx.tick, &mut p.vitals);
                changed || saturation
            } else {
                p.regen
                    .tick(ctx.tick, &mut p.vitals, ctx.config.experimental_saturated_regen)
            };
            if changed {
                p.send_vitals();
            }
        }
        for (index, drank_honey, chorus_fruit) in completed {
            super::tracker::broadcast_food_completion(self, ctx, index, drank_honey);
            if chorus_fruit {
                self.try_chorus_teleport(ctx, index);
            }
        }
    }

    // Only same-height, dry, centred destinations in already-sent terrain.
    // Vanilla searches vertically too; this bounded subset never generates,
    // moves worlds or lands on ambiguous geometry.
    fn try_chorus_teleport(&mut self, ctx: &Shared<'_>, index: usize) {
        use rand::Rng;

        let p = &self.players[index];
        let [x, y, z] = p.pos;
        let y_floor = y.floor();
        if (y - y_floor).abs() > 0.001 {
            return;
        }
        let mut rng = rand::thread_rng();
        for _ in 0..16 {
            let at = BlockPos::new(
                (x + rng.gen_range(-8.0..8.0)).floor() as i32,
                y_floor as i32,
                (z + rng.gen_range(-8.0..8.0)).floor() as i32,
            );
            let nx = f64::from(at.x) + 0.5;
            let nz = f64::from(at.z) + 0.5;
            if at.x.abs() >= BORDER
                || at.z.abs() >= BORDER
                || (nx - x).abs() >= 8.0
                || (nz - z).abs() >= 8.0
                || (nx - x).hypot(nz - z) < 0.6
                || !p.view.sent.contains(&at.chunk())
                || !self.may_use(at.chunk())
            {
                continue;
            }
            if !self
                .chunks
                .loaded_terrain_block(at.relative(Direction::Down))
                .is_some_and(|block| {
                    matches!(
                        block.block().name,
                        "stone" | "dirt" | "grass_block" | "cobblestone" | "bedrock" | "end_stone"
                    )
                })
                || [at, at.relative(Direction::Up)].into_iter().any(|cell| {
                    !self
                        .chunks
                        .loaded_terrain_block(cell)
                        .is_some_and(BlockState::is_air)
                })
                || self.players.iter().enumerate().any(|(other, q)| {
                    other != index
                        && !q.removed
                        && q.game_mode != GameMode::Spectator
                        && (nx - q.pos[0]).abs() < 0.6
                        && (y_floor - q.pos[1]).abs() < 1.8
                        && (nz - q.pos[2]).abs() < 0.6
                })
            {
                continue;
            }
            self.teleport(ctx, index, [nx, y_floor, nz], p.yaw, p.pitch);
            return;
        }
    }

    pub(super) fn tick_starvation(&mut self, ctx: &Shared<'_>, difficulty: u8) {
        let can_die = ctx.config.experimental_death;
        let mut hurt = Vec::new();
        for (index, p) in self.players.iter_mut().enumerate() {
            if p.removed
                || p.awaiting_teleport.is_some()
                || p.dimension_switch_pending
                || !matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
            {
                p.vitals.reset_starvation();
                continue;
            }
            // Easy/Normal threshold checks cannot make this one-point hit lethal.
            // Hard only gets lethal damage when the existing death flow is enabled.
            if p.vitals.starvation_due(ctx.tick, difficulty, can_die)
                && p.apply_hurt(1.0, difficulty != 3 || can_die, "You starved to death.")
            {
                hurt.push(index);
            }
        }
        for index in hurt {
            super::tracker::broadcast_environmental_hurt(self, ctx, index, "minecraft:starve");
        }
    }

    fn try_plain_craft_result_throw(&mut self, ctx: &Shared<'_>, i: usize) -> bool {
        let Some(stack) = self.players[i].inventory.plain_craft_result_throw() else {
            return false;
        };
        let Some(entity) = self.plain_drop_entity(ctx, i, stack) else {
            return false;
        };
        if !self.players[i].inventory.commit_plain_craft_result_throw(stack) {
            return false;
        }
        self.add_ground_item(entity);
        true
    }

    fn try_plain_window_throw(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        slot: i16,
        all: bool,
        crafting: bool,
    ) -> bool {
        let Some(stack) = self.players[i].inventory.plain_window_throw(slot, all, crafting) else {
            return false;
        };
        let Some(entity) = self.plain_drop_entity(ctx, i, stack) else {
            return false;
        };
        if !self.players[i]
            .inventory
            .commit_plain_window_throw(slot, all, crafting, stack)
        {
            return false;
        }
        self.add_ground_item(entity);
        true
    }

    pub(super) fn handle_plain_inventory_click(
        &mut self,
        ctx: &Shared<'_>,
        i: usize,
        click: morecore_protocol::packets::play::ContainerClick,
        crafting: bool,
    ) {
        use morecore_protocol::packets::play::ContainerAck;

        if click.window != 0 {
            return;
        }
        let p = &mut self.players[i];
        if p.rejected_inventory_action.is_some() {
            p.inventory.cancel_plain_drag();
            Self::send_plain_inventory_snapshot(p);
            return;
        }
        // Never consult client-predicted slot/cursor values. If an authoritative edit
        // has not yet been published this tick, its old state ID is already stale.
        if click.state_id.is_some() {
            let _ = p.inventory.take_changes();
        }
        let eligible = !p.removed
            && p.vitals.is_alive()
            && p.awaiting_teleport.is_none()
            && !p.dimension_switch_pending
            && matches!(p.game_mode, GameMode::Survival | GameMode::Adventure)
            && click.state_id.is_none_or(|id| id == p.inventory.state_id());
        if !eligible || click.mode != 5 {
            p.inventory.cancel_plain_drag();
        }
        let outside = click.slot == -999 && click.mode == 0 && matches!(click.button, 0 | 1);
        let throwing = click.mode == 4 && matches!(click.button, 0 | 1);
        let accepted = eligible
            && if outside {
                ctx.config.experimental_ground_drops && self.try_plain_cursor_drop(ctx, i, click.button == 0)
            } else if throwing {
                ctx.config.experimental_ground_drops
                    && if click.slot == 0 {
                        crafting && click.button == 0 && self.try_plain_craft_result_throw(ctx, i)
                    } else {
                        self.try_plain_window_throw(ctx, i, click.slot, click.button == 1, crafting)
                    }
            } else {
                let p = &mut self.players[i];
                match (click.mode, click.button) {
                    (0, 0 | 1) if crafting && (0..5).contains(&click.slot) => {
                        p.inventory.click_plain_crafting(click.slot, click.button == 0)
                    }
                    (0, 0) => p.inventory.click_plain_left(click.slot),
                    (0, 1) => p.inventory.click_plain_right(click.slot),
                    (1, 0 | 1) if crafting && click.slot == 0 => p.inventory.shift_crafting_result(),
                    (1, 0 | 1) if crafting && (1..5).contains(&click.slot) => {
                        p.inventory.shift_crafting_input(click.slot)
                    }
                    (1, 0 | 1) => p.inventory.click_plain_shift(click.slot),
                    (2, 0..=8 | 40) if crafting && click.slot == 0 => {
                        p.inventory.take_crafting_output_into(click.button)
                    }
                    (2, 0..=8 | 40) if crafting && (1..5).contains(&click.slot) => {
                        p.inventory.click_plain_crafting_swap(click.slot, click.button)
                    }
                    (2, 0..=8) => p.inventory.click_plain_hotbar_swap(click.slot, click.button),
                    (2, 40) => p.inventory.click_plain_offhand_swap(click.slot),
                    (5, _) => {
                        let wire_ok = if p.version == ProtocolVersion::V1_16_5 {
                            click.action.is_some() && click.state_id.is_none()
                        } else {
                            click.action.is_none() && click.state_id.is_some()
                        };
                        if !wire_ok {
                            p.inventory.cancel_plain_drag();
                        }
                        wire_ok && p.inventory.click_plain_drag(click.slot, click.button)
                    }
                    (6, 0 | 1) => p.inventory.click_plain_collect(click.slot, click.button),
                    _ => false,
                }
            };
        let p = &mut self.players[i];
        if accepted {
            p.cancel_mining();
        }
        if let Some(action) = click.action {
            if !accepted {
                p.rejected_inventory_action = Some(action);
            }
            p.conn.send(&ContainerAck {
                window: 0,
                action,
                accepted,
            });
        }
        Self::send_plain_inventory_snapshot(p);
    }

    pub(super) fn handle_plain_inventory_close(&mut self, i: usize, crafting: bool) {
        let p = &mut self.players[i];
        if crafting {
            p.inventory.close_plain_crafting();
        } else {
            p.inventory.close_plain_cursor();
        }
        p.rejected_inventory_action = None;
        Self::send_plain_inventory_snapshot(p);
    }

    pub(super) fn send_plain_inventory_snapshot(p: &mut super::player::Player) {
        use morecore_protocol::packets::play::{SetContainerContent, SetContainerSlot};
        // The full snapshot subsumes every pending incremental slot update.
        let _ = p.inventory.take_changes();
        let state_id = p.inventory.state_id();
        let carried = p.inventory.cursor();
        let slots: [_; super::inventory::SLOTS] = std::array::from_fn(|slot| p.inventory.get(slot));
        p.conn.send(&SetContainerContent {
            window_id: 0,
            state_id,
            slots: &slots,
            carried,
        });
        if p.version == ProtocolVersion::V1_16_5 {
            p.conn.send(&SetContainerSlot {
                window_id: -1,
                state_id,
                slot: -1,
                item: carried,
            });
        }
    }

    /// Block change acknowledgements and inventory slots for the end of the tick (after the
    /// block updates they settle).
    pub(super) fn send_player_updates(&mut self) {
        for p in &mut self.players {
            if let Some(sequence) = p.block_ack.take() {
                p.conn
                    .send(&morecore_protocol::packets::play::BlockChangedAck { sequence });
            }
            if let Some(changes) = p.inventory.take_changes() {
                if changes.only_backpack()
                    && let Some(view) = &mut p.open_workbench
                    && let Some(backpack) = p.inventory.workbench_backpack()
                    && view.refresh_unreserved_backpack(backpack)
                {
                    Self::send_workbench_snapshot(p);
                    continue;
                }
                if changes.only_backpack()
                    && let Some(view) = &mut p.open_furnace
                    && let Some(backpack) = p.inventory.workbench_backpack()
                    && view.refresh_unreserved_backpack(backpack)
                {
                    Self::send_furnace_snapshot(p);
                    continue;
                }
                if p.close_projected_menu(true) {
                    Self::send_plain_inventory_snapshot(p);
                    continue;
                }
                if p.open_chest.is_some() {
                    Self::send_chest_snapshot(p, &self.chests);
                    continue;
                }
                for (slot, item) in changes.slots {
                    p.conn.send(&morecore_protocol::packets::play::SetContainerSlot {
                        window_id: 0,
                        state_id: changes.state_id,
                        slot,
                        item,
                    });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_hoes_recognize_exact_canonical_tiers_and_never_admit_broken_stacks() {
        for (name, max) in [
            ("wooden_hoe", 59),
            ("golden_hoe", 32),
            ("stone_hoe", 131),
            ("copper_hoe", 190),
            ("iron_hoe", 250),
            ("diamond_hoe", 1561),
            ("netherite_hoe", 2031),
        ] {
            let id = morecore_data::item_by_name(name).unwrap();
            let stack = ItemStack::new(id, 1);
            assert_eq!(block::farmland_till::hoe_max_damage(stack), Some(max));
            assert!(usable_creative_hoe(stack.with_damage(max - 1)));
            assert!(!usable_creative_hoe(stack.with_damage(max)));
            assert!(!usable_creative_hoe(ItemStack::new(id, 2)));
        }
        let shovel = ItemStack::new(morecore_data::item_by_name("wooden_shovel").unwrap(), 1);
        assert!(!is_hoe(shovel));
        assert!(!usable_creative_hoe(ItemStack::new(u16::MAX, 1)));
    }

    #[test]
    fn crop_planting_requires_its_known_substrate_air_and_top_face() {
        let state = |name| BlockState::parse(name);
        let air = Some(BlockState::AIR);
        for (plant, crop) in [
            (ManualPlant::Wheat, "wheat[age=0]"),
            (ManualPlant::Carrot, "carrots[age=0]"),
            (ManualPlant::Beetroot, "beetroots[age=0]"),
            (ManualPlant::Potato, "potatoes[age=0]"),
            (ManualPlant::NetherWart, "nether_wart[age=0]"),
            (ManualPlant::MelonStem, "melon_stem[age=0]"),
            (ManualPlant::PumpkinStem, "pumpkin_stem[age=0]"),
        ] {
            for soil in ["farmland[moisture=0]", "farmland[moisture=7]", "soul_sand"] {
                let allowed = (soil == "soul_sand") == matches!(plant, ManualPlant::NetherWart);
                assert_eq!(
                    plant.state(state(soil), air, Direction::Up),
                    if allowed { state(crop) } else { None },
                );
                for above in [None, state("water"), state(crop), Some(BlockState(u16::MAX))] {
                    assert!(plant.state(state(soil), above, Direction::Up).is_none());
                }
                for face in Direction::ALL.into_iter().filter(|face| *face != Direction::Up) {
                    assert!(plant.state(state(soil), air, face).is_none());
                }
            }
            for soil in [
                None,
                state("soul_soil"),
                state("dirt"),
                state("grass_block"),
                Some(BlockState(u16::MAX)),
            ] {
                assert!(plant.state(soil, air, Direction::Up).is_none());
            }
        }
    }

    #[test]
    fn cocoa_planting_requires_a_clear_side_of_known_jungle_wood() {
        let parse = |s| BlockState::parse(s).unwrap();
        let air = Some(BlockState::AIR);
        for name in [
            "jungle_log",
            "jungle_wood",
            "stripped_jungle_log",
            "stripped_jungle_wood",
        ] {
            let below = Some(parse(name));
            for face in Direction::ALL {
                let state = ManualPlant::Cocoa.state(below, air, face);
                assert_eq!(state.is_some(), face.is_horizontal(), "{name} {face:?}");
                if let Some(state) = state {
                    assert_eq!(state.get("age"), Some("0"));
                    assert_eq!(state.get("facing"), Some(face.opposite().name()));
                }
            }
        }
        let east = Direction::East;
        for support in [None, Some(parse("oak_log")), Some(BlockState(u16::MAX))] {
            assert!(ManualPlant::Cocoa.state(support, air, east).is_none());
        }
        let jungle = Some(parse("jungle_log"));
        for target in [
            None,
            Some(parse("water")),
            Some(parse("cocoa[age=0,facing=west]")),
        ] {
            assert!(ManualPlant::Cocoa.state(jungle, target, east).is_none());
        }
    }

    #[test]
    fn berry_planting_requires_known_fresh_dirt_or_farmland_top() {
        let plant = ManualPlant::SweetBerry;
        let air = Some(BlockState::AIR);
        let bush = BlockState::parse("sweet_berry_bush[age=0]");
        for name in ["grass_block", "coarse_dirt", "podzol", "farmland", "mud"] {
            let soil = BlockState::default_of(name);
            assert_eq!(plant.state(soil, air, Direction::Up), bush);
            assert_eq!(plant.state(soil, air, Direction::North), None);
            assert_eq!(
                plant.state(
                    soil,
                    Some(BlockState::default_of("water").unwrap()),
                    Direction::Up
                ),
                None
            );
            assert_eq!(plant.state(soil, None, Direction::Up), None);
        }
        for name in ["stone", "sand", "soul_sand", "air"] {
            assert_eq!(
                plant.state(BlockState::default_of(name), air, Direction::Up),
                None
            );
        }
        assert_eq!(plant.state(None, air, Direction::Up), None);
    }

    #[test]
    fn crop_planting_consumes_only_a_current_trusted_selected_unit() {
        let named = |name| ItemStack::new(morecore_data::item_by_name(name).unwrap(), 2);
        for plant in [
            ManualPlant::Wheat,
            ManualPlant::Carrot,
            ManualPlant::Beetroot,
            ManualPlant::Potato,
            ManualPlant::NetherWart,
            ManualPlant::Cocoa,
            ManualPlant::MelonStem,
            ManualPlant::PumpkinStem,
            ManualPlant::SweetBerry,
            ManualPlant::SugarCane,
            ManualPlant::Cactus,
        ] {
            let seed = named(plant.item_name());
            let mut inventory = inventory::Inventory::default();
            let slot = inventory.hand_slot(Hand::Main);
            inventory.set_known(slot, Some(seed));
            assert!(plant.consume_plan(&inventory, Hand::Main).is_none());
            inventory.set(slot, None);
            let other = match plant {
                ManualPlant::Wheat => ManualPlant::Carrot,
                ManualPlant::Carrot => ManualPlant::Beetroot,
                ManualPlant::Beetroot => ManualPlant::Potato,
                ManualPlant::Potato => ManualPlant::NetherWart,
                ManualPlant::NetherWart => ManualPlant::Cocoa,
                ManualPlant::Cocoa
                | ManualPlant::MelonStem
                | ManualPlant::PumpkinStem
                | ManualPlant::SweetBerry
                | ManualPlant::SugarCane
                | ManualPlant::Cactus => ManualPlant::Wheat,
            };
            assert!(inventory.insert_plain(named(other.item_name())).is_none());
            assert!(plant.consume_plan(&inventory, Hand::Main).is_none());
            inventory.set(slot, None);
            assert!(inventory.insert_plain(seed).is_none());
            assert!(plant.consume_plan(&inventory, Hand::Off).is_none());
            let plan = plant.consume_plan(&inventory, Hand::Main).unwrap();
            assert_eq!(plan.stack().count, 1);
            assert!(inventory.commit_plain_drop(plan));
            assert!(!inventory.commit_plain_drop(plan));
            assert_eq!(inventory.main_hand().unwrap().count, 1);
            let last = plant.consume_plan(&inventory, Hand::Main).unwrap();
            assert!(inventory.commit_plain_drop(last));
            assert!(inventory.main_hand().is_none());
        }
    }

    #[test]
    fn exact_offhand_planting_requires_empty_main_and_never_reuses_a_seed_token() {
        let mut inventory = inventory::Inventory::default();
        let seed = ItemStack::new(morecore_data::item_by_name("wheat_seeds").unwrap(), 2);
        let stone = ItemStack::new(morecore_data::item_by_name("stone").unwrap(), 1);
        inventory.set(inventory::OFFHAND, Some(seed));
        assert!(ManualPlant::Wheat.consume_plan(&inventory, Hand::Off).is_none());
        inventory.set(inventory::OFFHAND, None);
        assert!(inventory.insert_plain(seed).is_none());
        inventory.swap_hands();
        assert!(inventory.main_hand().is_none());
        assert!(ManualPlant::Wheat.consume_plan(&inventory, Hand::Main).is_none());
        assert!(ManualPlant::Potato.consume_plan(&inventory, Hand::Off).is_none());
        let plan = ManualPlant::Wheat.consume_plan(&inventory, Hand::Off).unwrap();
        assert_eq!(plan.stack().count, 1);
        assert!(!inventory.commit_plain_drop(plan));
        inventory.set(inventory::HOTBAR_START, Some(stone));
        assert!(ManualPlant::Wheat.consume_plan(&inventory, Hand::Off).is_none());
        inventory.select(1);
        let plan = ManualPlant::Wheat.consume_plan(&inventory, Hand::Off).unwrap();
        assert!(inventory.commit_plain_hand_unit(plan));
        assert!(!inventory.commit_plain_hand_unit(plan));
        assert_eq!(inventory.off_hand().unwrap().count, 1);
        assert_eq!(inventory.get(inventory::HOTBAR_START), Some(stone));
        assert!(inventory.main_hand().is_none());
    }

    #[test]
    fn crop_planting_never_accepts_trusted_poisonous_potatoes() {
        let poisoned = ItemStack::new(morecore_data::item_by_name("poisonous_potato").unwrap(), 1);
        let mut inventory = inventory::Inventory::default();
        assert!(inventory.insert_plain(poisoned).is_none());
        assert_eq!(inventory.main_hand(), Some(poisoned));
        assert!(ManualPlant::Potato.consume_plan(&inventory, Hand::Main).is_none());
        assert_eq!(inventory.main_hand(), Some(poisoned));
    }

    #[test]
    fn fertilizer_consumption_requires_a_current_authoritative_main_hand_unit() {
        let bone = ItemStack::new(morecore_data::item_by_name("bone_meal").unwrap(), 2);
        let mut inventory = inventory::Inventory::default();
        let slot = inventory.hand_slot(Hand::Main);
        inventory.set_known(slot, Some(bone));
        assert!(survival_fertilizer(&inventory, Hand::Main).is_none());
        inventory.set(slot, None);
        assert!(inventory.insert_plain(bone).is_none());
        assert_eq!(inventory.main_hand(), Some(bone));
        assert!(survival_fertilizer(&inventory, Hand::Off).is_none());
        let first = survival_fertilizer(&inventory, Hand::Main).unwrap();
        assert_eq!(first.stack().count, 1);
        assert_eq!(inventory.main_hand(), Some(bone));
        assert!(inventory.commit_plain_drop(first));
        assert!(!inventory.commit_plain_drop(first));
        let last = survival_fertilizer(&inventory, Hand::Main).unwrap();
        assert!(inventory.commit_plain_drop(last));
        assert!(inventory.main_hand().is_none());
    }

    #[test]
    fn sloped_wire_opt_in_resolves_both_floors_after_support_and_cap_changes() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut props = Properties::default();
        props.fill_defaults();
        let lower = BlockPos::new(8, 4, 8);
        let side = lower.relative(Direction::East);
        let upper = side.relative(Direction::Up);
        let cap = lower.relative(Direction::Up);
        let source_low = lower.relative(Direction::West);
        let source_high = upper.relative(Direction::East);
        let parse = |text| BlockState::parse(text).unwrap();
        let wire = parse("redstone_wire");
        let stone = parse("stone");
        let redstone = parse("redstone_block");
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        for sloped in [false, true] {
            let mut core = CoreFile::default();
            core.world.experimental_block_use = true;
            core.world.experimental_direct_redstone = true;
            core.world.experimental_flat_wire = true;
            core.world.experimental_sloped_wire = sloped;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert!(config.experimental_flat_wire);
            assert_eq!(config.experimental_sloped_wire, sloped);
            let tick = |tick| Shared {
                config: &config,
                world: &world,
                tick,
                encoder: FrameEncoder::new(None, 4),
                has_ops: false,
                ground_drop_id: None,
            };
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(lower.chunk()));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            let block = |region: &Region, pos| region.chunks.block(pos).unwrap();
            let power = |region: &Region, pos| block::wire_state::wire_power(block(region, pos)).unwrap();
            assert!(region.change_blocks(&tick(1), &[(lower, wire), (side, stone), (upper, wire)], None));
            assert!(region.change_blocks(&tick(2), &[(source_low, redstone)], None));
            assert_eq!(power(region, lower), 15);
            assert_eq!(power(region, upper), if sloped { 14 } else { 0 });
            assert_eq!(block(region, lower).get("east") == Some("up"), sloped);
            assert!(region.change_blocks(&tick(3), &[(cap, stone)], None));
            assert_eq!(power(region, upper), 0);
            assert_ne!(block(region, lower).get("east"), Some("up"));
            assert!(region.change_blocks(&tick(4), &[(cap, BlockState::AIR)], None));
            assert_eq!(power(region, upper), if sloped { 14 } else { 0 });
            assert!(region.change_blocks(&tick(5), &[(side, BlockState::AIR)], None));
            assert_eq!(power(region, upper), 0);
            assert!(region.change_blocks(
                &tick(6),
                &[
                    (side, stone),
                    (source_low, BlockState::AIR),
                    (source_high, redstone)
                ],
                None
            ));
            assert_eq!(power(region, upper), 15);
            assert_eq!(power(region, lower), if sloped { 14 } else { 0 });
        }
    }

    #[test]
    fn exact_survival_sponge_debits_only_one_authenticated_dry_item() {
        let dry = morecore_data::item_by_name("sponge").unwrap();
        let wet = morecore_data::item_by_name("wet_sponge").unwrap();
        let mut inventory = inventory::Inventory::default();
        inventory.set(36, Some(ItemStack::new(dry, 2)));
        assert!(super::plan_sponge_hand(&inventory, Hand::Main, "sponge").is_none());
        inventory.set(36, None);
        assert!(inventory.insert_plain(ItemStack::new(wet, 1)).is_none());
        assert!(super::plan_sponge_hand(&inventory, Hand::Main, "sponge").is_none());
        assert!(inventory.insert_plain(ItemStack::new(dry, 2)).is_none());
        inventory.select(1);
        let plan = super::plan_sponge_hand(&inventory, Hand::Main, "sponge").unwrap();
        assert_eq!(plan.stack(), ItemStack::new(dry, 1));
        assert!(inventory.commit_plain_hand_unit(plan));
        assert!(!inventory.commit_plain_hand_unit(plan));
        assert_eq!(inventory.main_hand(), Some(ItemStack::new(dry, 1)));
    }

    #[test]
    fn wet_sponge_placement_requires_exact_trusted_item_and_debits_one() {
        use super::inventory::{HOTBAR_START, Inventory};
        use morecore_protocol::packets::play::ItemStack;
        let wet = ItemStack::new(morecore_data::item_by_name("wet_sponge").unwrap(), 2);
        let mut inventory = Inventory::default();
        inventory.set(HOTBAR_START, Some(wet));
        assert!(super::plan_sponge_hand(&inventory, Hand::Main, "wet_sponge").is_none());
        inventory.set(HOTBAR_START, None);
        assert!(inventory.insert_plain(wet).is_none());
        assert!(super::plan_sponge_hand(&inventory, Hand::Main, "sponge").is_none());
        let plan = super::plan_sponge_hand(&inventory, Hand::Main, "wet_sponge").unwrap();
        assert_eq!(plan.stack().count, 1);
        assert!(inventory.commit_plain_hand_unit(plan));
        assert_eq!(inventory.main_hand(), Some(ItemStack { count: 1, ..wet }));
        assert!(!inventory.commit_plain_hand_unit(plan));
    }

    #[test]
    fn exact_cactus_planting_needs_attested_item_upward_face_and_empty_target() {
        let cactus = morecore_data::item_by_name("cactus").unwrap();
        let sand = BlockState::default_of("sand").unwrap();
        let plant = ManualPlant::Cactus;
        let mut inventory = inventory::Inventory::default();
        inventory.set(36, Some(ItemStack::new(cactus, 2)));
        assert!(plant.consume_plan(&inventory, Hand::Main).is_none());
        inventory.set(36, None);
        assert!(inventory.insert_plain(ItemStack::new(cactus, 2)).is_none());
        assert_eq!(
            plant.consume_plan(&inventory, Hand::Main).unwrap().stack(),
            ItemStack::new(cactus, 1)
        );
        assert_eq!(
            plant.state(Some(sand), Some(BlockState::AIR), Direction::Up),
            BlockState::parse("cactus[age=0]")
        );
        assert_eq!(plant.state(Some(sand), Some(sand), Direction::Up), None);
        assert_eq!(
            plant.state(Some(sand), Some(BlockState::AIR), Direction::North),
            None
        );
    }

    #[test]
    fn exact_sugar_cane_planting_source_needs_attested_hand_and_empty_target() {
        let cane = ItemStack::new(morecore_data::item_by_name("sugar_cane").unwrap(), 2);
        let mut inventory = inventory::Inventory::default();
        inventory.set(36, Some(cane));
        let plant = ManualPlant::SugarCane;
        assert!(plant.consume_plan(&inventory, Hand::Main).is_none());
        inventory.set(36, None);
        assert!(inventory.insert_plain(cane).is_none());
        assert_eq!(
            plant.consume_plan(&inventory, Hand::Main).unwrap().stack().count,
            1
        );
        let sand = BlockState::default_of("sand").unwrap();
        assert_eq!(
            plant.state(Some(sand), Some(BlockState::AIR), Direction::Up),
            BlockState::parse("sugar_cane[age=0]")
        );
        assert_eq!(plant.state(Some(sand), Some(sand), Direction::Up), None);
        assert_eq!(
            plant.state(Some(sand), Some(BlockState::AIR), Direction::East),
            None
        );
    }

    #[test]
    fn multipart_placement_checks_every_solid_part_but_not_noncolliding_parts() {
        let lower = BlockPos::new(1, 4, 3);
        let upper = BlockPos::new(1, 5, 3);
        let door = BlockState::default_of("oak_door").unwrap();
        let top = door.with("half", "upper").unwrap();
        let parts = [(lower, door), (upper, top)];
        assert!(super::placement_overlaps(&parts, |pos| pos == upper));
        assert!(super::placement_overlaps(&parts, |pos| pos == lower));
        assert!(!super::placement_overlaps(&parts, |_| false));
        assert!(!super::placement_overlaps(&[(upper, BlockState::AIR)], |_| {
            panic!("a noncolliding cell must not query players")
        }));
    }

    #[test]
    fn observer_lamp_keeps_exact_release_debt_through_repower_and_replacement() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut core = CoreFile::default();
        core.world.persistent = false;
        core.world.experimental_block_use = true;
        core.world.experimental_direct_redstone = true;
        core.world.experimental_observer_pulses = true;
        core.world.experimental_observer_lamps = true;
        let mut properties = Properties::default();
        properties.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &properties, &core).unwrap();
        assert!(config.experimental_observer_lamps);
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let source = BlockPos::new(8, 4, 8);
        let lamp = source.relative(Direction::West);
        let front = source.relative(Direction::East);
        let backup = lamp.relative(Direction::South);
        let off = BlockState::parse("redstone_lamp[lit=false]").unwrap();
        let on = off.with("lit", "true");
        let observer = BlockState::parse("observer[facing=east,powered=false]").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let redstone = BlockState::default_of("redstone_block").unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(source.chunk()));
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();
        let run = |region: &mut Region, n| {
            region.tick_observer_pulses(&tick(n));
            region.tick_observer_lamps(&tick(n), false);
        };

        assert_eq!(
            region.set_block(source, observer, &tick(0)),
            Some(BlockState::AIR)
        );
        assert_eq!(region.set_block(lamp, off, &tick(0)), Some(BlockState::AIR));
        assert!(region.change_blocks(&tick(0), &[(front, stone)], None));
        run(region, 1);
        assert_eq!(region.chunks.block(lamp), Some(off));
        run(region, 2);
        assert_eq!(region.chunks.block(lamp), on);
        assert!(region.observer_lamps.contains(lamp));
        run(region, 4);
        run(region, 7);
        assert_eq!(region.chunks.block(lamp), on);
        assert!(region.change_blocks(&tick(7), &[(backup, redstone)], None));
        run(region, 8);
        assert_eq!(region.chunks.block(lamp), on);
        assert!(region.change_blocks(&tick(9), &[(backup, BlockState::AIR)], None));
        run(region, 9);
        run(region, 12);
        assert_eq!(region.chunks.block(lamp), on);
        run(region, 13);
        assert_eq!(region.chunks.block(lamp), Some(off));
        assert!(region.observer_lamps.is_empty());

        assert!(region.change_blocks(&tick(14), &[(front, BlockState::AIR)], None));
        run(region, 16);
        assert_eq!(region.chunks.block(lamp), on);
        assert!(region.change_blocks(&tick(17), &[(lamp, stone)], None));
        assert!(region.observer_lamps.is_empty());
        run(region, 18);
        run(region, 23);
        assert_eq!(region.chunks.block(lamp), Some(stone));
        assert!(region.block_hold_retirements.is_empty());

        // An ordinary source puts the lamp on its normal off timer. An
        // observer rise before that timer expires takes over without a write.
        assert!(region.change_blocks(&tick(24), &[(lamp, off), (backup, redstone)], None));
        assert_eq!(region.chunks.block(lamp), on);
        assert!(region.change_blocks(&tick(26), &[(backup, BlockState::AIR), (front, stone)], None));
        assert_eq!(region.buttons.peek(lamp).unwrap().due, 30);
        run(region, 28);
        assert!(region.observer_lamps.contains(lamp));
        assert!(region.buttons.peek(lamp).is_none());
        run(region, 30);
        run(region, 33);
        assert_eq!(region.chunks.block(lamp), on);
        run(region, 34);
        assert_eq!(region.chunks.block(lamp), Some(off));
        assert!(region.observer_lamps.is_empty());

        // No ticket means no cancellation of the already-admitted normal fall.
        let occupied: Vec<_> = (0..64)
            .filter_map(|_| world.observer_lamp_budget.acquire())
            .collect();
        assert_eq!(occupied.len(), 64);
        assert!(region.change_blocks(&tick(35), &[(backup, redstone)], None));
        assert!(region.change_blocks(
            &tick(36),
            &[(backup, BlockState::AIR), (front, BlockState::AIR)],
            None
        ));
        let ordinary = region.buttons.peek(lamp).expect("pending ordinary off");
        run(region, 38);
        assert!(!region.observer_lamps.contains(lamp));
        assert_eq!(region.buttons.peek(lamp), Some(ordinary));
        run(region, 40);
        drop(occupied);
        let tickets: Vec<_> = (0..64)
            .filter_map(|_| world.observer_lamp_budget.acquire())
            .collect();
        assert_eq!(tickets.len(), 64, "runtime must return every lamp ticket");
        let pins: Vec<_> = (0..64)
            .filter_map(|_| region.chunks.pin_simulation(lamp.chunk()))
            .collect();
        assert_eq!(pins.len(), 64, "runtime must return every chunk pin");
        for pin in pins {
            assert!(region.chunks.release_simulation(pin).is_ok());
        }
    }

    #[test]
    fn breaking_a_powered_observer_clears_its_note_without_a_stale_edge() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut core = CoreFile::default();
        core.world.persistent = false;
        core.world.experimental_block_use = true;
        core.world.experimental_direct_redstone = true;
        core.world.experimental_observer_pulses = true;
        let mut properties = Properties::default();
        properties.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &properties, &core).unwrap();
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let source = BlockPos::new(8, 4, 8);
        let rear = source.relative(Direction::West);
        let front = source.relative(Direction::East);
        let observer = BlockState::parse("observer[facing=east,powered=false]").unwrap();
        let note = BlockState::default_of("note_block").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(source.chunk()));
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();

        assert_eq!(
            region.set_block(source, observer, &tick(0)),
            Some(BlockState::AIR)
        );
        assert_eq!(region.set_block(rear, note, &tick(0)), Some(BlockState::AIR));
        assert!(region.change_blocks(&tick(0), &[(front, stone)], None));
        region.tick_observer_pulses(&tick(2));
        let powered = note.with("powered", "true");
        assert_eq!(region.chunks.block(rear), powered);
        assert!(region.change_blocks(&tick(3), &[(source, BlockState::AIR), (source, observer)], None));
        assert_eq!(region.chunks.block(rear), Some(note));
        region.tick_observer_pulses(&tick(4));
        assert_eq!(region.chunks.block(rear), Some(note));
        assert!(region.observers.is_empty());
    }

    #[test]
    fn replacing_rear_observer_cancels_stale_chain_without_leaking_pins() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut core = CoreFile::default();
        core.world.persistent = false;
        core.world.experimental_observer_pulses = true;
        let mut properties = Properties::default();
        properties.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &properties, &core).unwrap();
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let rear = BlockPos::new(15, 4, 8);
        let source = rear.relative(Direction::East);
        let front = source.relative(Direction::East);
        let off = BlockState::parse("observer[facing=east,powered=false]").unwrap();
        let on = off.with("powered", "true").unwrap();
        let stone = BlockState::parse("stone").unwrap();
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        let section = SectionPos::of(source.chunk());
        assert_eq!(section, SectionPos::of(rear.chunk()));
        assert_ne!(source.chunk(), rear.chunk());
        regions.get_mut(id).unwrap().sections.add_ref(section);
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();
        let free_budget = || {
            (0..64)
                .filter_map(|_| world.observer_budget.acquire())
                .collect::<Vec<_>>()
                .len()
        };
        let free_pins = |region: &mut Region, pos: BlockPos| {
            let pins: Vec<_> = (0..64)
                .filter_map(|_| region.chunks.pin_simulation(pos.chunk()))
                .collect();
            let free = pins.len();
            for pin in pins {
                assert!(region.chunks.release_simulation(pin).is_ok());
            }
            free
        };

        assert_eq!(region.set_block(source, off, &tick(0)), Some(BlockState::AIR));
        assert_eq!(region.set_block(rear, off, &tick(0)), Some(BlockState::AIR));
        assert!(region.change_blocks_raw(&tick(0), &[(front, stone)], None));
        region.tick_observer_pulses(&tick(2));
        assert_eq!(region.chunks.block(source), Some(on));
        assert_eq!(region.chunks.block(rear), Some(off));
        assert_eq!(free_budget(), 62);
        assert_eq!((free_pins(region, source), free_pins(region, rear)), (63, 63));

        assert!(region.change_blocks_raw(&tick(3), &[(rear, BlockState::AIR), (rear, off)], None));
        assert_eq!(free_budget(), 63);
        assert_eq!((free_pins(region, source), free_pins(region, rear)), (63, 64));
        for n in [4, 8] {
            region.tick_observer_pulses(&tick(n));
            assert_eq!(region.chunks.block(source), Some(off));
            assert_eq!(region.chunks.block(rear), Some(off));
        }
        assert_eq!(free_budget(), 64);
        assert_eq!((free_pins(region, source), free_pins(region, rear)), (64, 64));

        assert!(region.change_blocks_raw(&tick(9), &[(front, BlockState::AIR)], None));
        for (n, src, dst) in [(11, on, off), (13, off, on), (15, off, off)] {
            region.tick_observer_pulses(&tick(n));
            assert_eq!(region.chunks.block(source), Some(src));
            assert_eq!(region.chunks.block(rear), Some(dst));
        }
        assert_eq!(free_budget(), 64);
        assert_eq!((free_pins(region, source), free_pins(region, rear)), (64, 64));
    }

    #[test]
    fn short_repeater_pulse_keeps_the_rise_and_gets_a_delayed_fall_in_the_region_tick() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        core.world.experimental_direct_redstone = true;
        core.world.experimental_flat_wire = true;
        core.world.experimental_repeaters = true;
        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(config.experimental_repeaters);
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let pos = BlockPos::new(8, 4, 8);
        let back = pos.relative(Direction::North);
        let parse = |text| BlockState::parse(text).unwrap();
        let off = parse("repeater[facing=north,delay=3,locked=false,powered=false]");
        let on = off.with("powered", "true").unwrap();
        let redstone = parse("redstone_block");
        let mut regions = Regionizer::<Region>::new(false);
        let id = regions.create();
        regions
            .get_mut(id)
            .unwrap()
            .sections
            .add_ref(SectionPos::of(pos.chunk()));
        regions.resolve(0);
        let region = regions.get_mut(id).unwrap();
        region.set_block(pos, off, &tick(0)).unwrap();
        assert!(region.change_blocks(&tick(0), &[(back, redstone)], None));
        assert_eq!(region.buttons.peek(pos).unwrap().due, 6);
        assert!(region.change_blocks(&tick(1), &[(back, BlockState::AIR)], None));
        assert_eq!(region.buttons.peek(pos).unwrap().due, 6);
        region.tick(&tick(5), 2, None, None);
        assert_eq!(region.chunks.block(pos), Some(off));
        region.tick(&tick(6), 2, None, None);
        assert_eq!(region.chunks.block(pos), Some(on));
        assert_eq!(region.buttons.peek(pos).unwrap().due, 12);
        region.tick(&tick(11), 2, None, None);
        assert_eq!(region.chunks.block(pos), Some(on));
        region.tick(&tick(12), 2, None, None);
        assert_eq!(region.chunks.block(pos), Some(off));
        assert!(region.buttons.peek(pos).is_none());
    }

    #[test]
    fn side_lock_cancels_pending_power_and_unlock_restarts_delay_for_both_polarities() {
        use crate::config::{ServerConfig, core::CoreFile, properties::Properties};
        use crate::game::{
            regions::{Regionizer, SectionPos},
            world::WorldInfo,
        };
        use morecore_protocol::frame::FrameEncoder;
        use morecore_world::FlatSettings;
        use std::path::Path;

        let mut core = CoreFile::default();
        core.world.experimental_block_use = true;
        core.world.experimental_direct_redstone = true;
        core.world.experimental_flat_wire = true;
        core.world.experimental_repeaters = true;
        let mut props = Properties::default();
        props.fill_defaults();
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(config.experimental_repeaters);
        let world = WorldInfo::flat_overworld(FlatSettings::default());
        let tick = |tick| Shared {
            config: &config,
            world: &world,
            tick,
            encoder: FrameEncoder::new(None, 4),
            has_ops: false,
            ground_drop_id: None,
        };
        let pos = BlockPos::new(8, 4, 8);
        let side = pos.relative(Direction::East);
        let back = pos.relative(Direction::North);
        let parse = |text| BlockState::parse(text).unwrap();
        let lock = parse("repeater[facing=east,powered=true]");
        let parallel = parse("repeater[facing=north,powered=true]");
        let redstone = parse("redstone_block");
        for old in [false, true] {
            let mut regions = Regionizer::<Region>::new(false);
            let id = regions.create();
            regions
                .get_mut(id)
                .unwrap()
                .sections
                .add_ref(SectionPos::of(pos.chunk()));
            regions.resolve(0);
            let region = regions.get_mut(id).unwrap();
            let start = parse("repeater[facing=north,delay=3,locked=false]")
                .with("powered", if old { "true" } else { "false" })
                .unwrap();
            let rear = if old { BlockState::AIR } else { redstone };
            region.set_block(pos, start, &tick(0)).unwrap();
            region.set_block(side, redstone, &tick(0)).unwrap();
            region.set_block(back, rear, &tick(0)).unwrap();
            region.refresh_repeaters(&tick(1), &[(pos, start)]);
            assert_eq!(region.buttons.peek(pos).unwrap().due, 7);
            region.set_block(side, parallel, &tick(2)).unwrap();
            region.refresh_repeaters(&tick(2), &[(side, parallel)]);
            assert_eq!(region.buttons.peek(pos).unwrap().due, 7);
            region.set_block(side, lock, &tick(3)).unwrap();
            // The deadline gate also rejects new live lock inputs independently
            // of pending notifications and the cached lock property.
            assert_eq!(
                region.repeater_due_at(&config, pos, start, region.buttons.peek(pos).unwrap().released),
                None
            );
            region.refresh_repeaters(&tick(3), &[(side, lock)]);
            assert_eq!(region.chunks.block(pos), start.with("locked", "true"));
            assert!(region.buttons.peek(pos).is_none());
            region.set_block(side, BlockState::AIR, &tick(9)).unwrap();
            region.refresh_repeaters(&tick(9), &[(side, BlockState::AIR)]);
            assert_eq!(region.chunks.block(pos), Some(start));
            let next = region.buttons.peek(pos).unwrap();
            assert_eq!(next.due, 15);
            assert_eq!(
                next.released.get("powered"),
                Some(if old { "false" } else { "true" })
            );
        }
    }

    #[test]
    fn retained_shift_reconciliation_matches_only_the_original_view() {
        use crate::game::{chest_fenced_job::FencedChestRequest, chest_prepare::TransferSource};
        let pos = BlockPos::new(1, 4, 2);
        let mut view = ChestView::new(7, pos).unwrap();
        let empty = [None; 27];
        view.retained = Some(Box::new(empty));
        let prepared = PreparedRetainedShift {
            request: FencedChestRequest {
                pos,
                uuid: 1,
                source: TransferSource::Chest(0),
                default_biome: 0,
                expected_player: [None; 36],
                expected_chest: empty,
            },
            window_id: 7,
            state_id: 1,
            legacy_action: Some(12),
        };
        assert!(exact_retained_shift_view(&view, &prepared));
        view.advance_state();
        assert!(!exact_retained_shift_view(&view, &prepared));
        view.state_id = 1;
        view.window_id = 6;
        assert!(!exact_retained_shift_view(&view, &prepared));
        view.window_id = 7;
        view.pos = pos.relative(Direction::East);
        assert!(!exact_retained_shift_view(&view, &prepared));
        view.pos = pos;
        view.note_legacy_rejection(4);
        assert!(!exact_retained_shift_view(&view, &prepared));
        assert!(view.acknowledge_legacy(7, 4));
        view.retained.as_mut().unwrap()[0] = Some(ItemStack::new(1, 1));
        assert!(!exact_retained_shift_view(&view, &prepared));
        view.retained = None;
        assert!(!exact_retained_shift_view(&view, &prepared));
    }

    #[test]
    fn mining_ray_requires_exposed_face_and_clear_loaded_cells() {
        let eyes = [0.5, 5.62, 0.5];
        let target = BlockPos::new(0, 5, 3);
        assert!(clear_mining_ray(eyes, target, Direction::North, |_| true));
        assert!(!clear_mining_ray(eyes, target, Direction::South, |_| true));
        assert!(!clear_mining_ray(eyes, target, Direction::North, |p| p.z != 1));
        assert!(!clear_mining_ray(
            eyes,
            BlockPos::new(0, 5, 9),
            Direction::North,
            |_| true
        ));
        assert!(clear_mining_ray(
            eyes,
            BlockPos::new(0, 4, -2),
            Direction::South,
            |_| true
        ));
    }

    #[test]
    fn reach_is_measured_to_the_block_box() {
        let eye = [0.5, 1.62, 0.5];
        assert!(within_reach(eye, BlockPos::new(0, 0, 0), 4.5));
        // Five blocks away along x: the near face is at 5.0 - 0.5 = 4.5.
        assert!(within_reach(eye, BlockPos::new(5, 1, 0), 4.6));
        assert!(!within_reach(eye, BlockPos::new(5, 1, 0), 4.5));
        // Diagonal: the nearest corner counts, not the centre.
        assert!(within_reach(eye, BlockPos::new(4, 4, 4), CREATIVE_REACH));
        assert!(!within_reach(eye, BlockPos::new(7, 1, 0), SURVIVAL_REACH));
    }

    #[test]
    fn weapons_cannot_break_in_creative() {
        let item = morecore_data::item_by_name("diamond_sword").unwrap();
        assert!(cannot_break_in_creative(Some(ItemStack::new(item, 1))));
        let item = morecore_data::item_by_name("stone").unwrap();
        assert!(!cannot_break_in_creative(Some(ItemStack::new(item, 1))));
        assert!(!cannot_break_in_creative(None));
    }
}
