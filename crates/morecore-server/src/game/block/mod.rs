//! Block behaviour for building (M1): which block an item places and in which state, blocks made
//! of several parts, and blocks that take a right click instead of a placement.
//!
//! This is the first part of the vanilla block logic, written from observed game behaviour. What is
//! not here yet (TZ §9.7, M3/M4): neighbour shape updates (fence and wall connections, stair
//! corners, double chests, redstone), the exact survival rules of every block (they need collision
//! shapes), block interactions (doors opening, containers), sounds.

pub(super) mod beetroot_harvest;
pub(super) mod bell_ring;
pub(super) mod bucket_slab;
pub(super) mod campfire_signal;
pub(super) mod carrot_harvest;
pub(super) mod chest_pair;
pub(super) mod chorus_flower;
pub(super) mod comparator_state;
pub(super) mod composter;
pub(super) mod concrete_contact;
pub(super) mod coral_decay;
pub(super) mod crop_grow;
pub(super) mod crop_soil;
pub(super) mod dirt_path_cover;
pub(super) mod door_use;
pub(super) mod dragon_egg;
pub(super) mod end_frame;
pub(super) mod farmland_moisture;
pub(super) mod farmland_till;
pub(super) mod fence_connections;
pub(super) mod flower_pot;
pub(super) mod fungus_harvest;
pub(super) mod lamp_power;
pub(super) mod lava_contact;
pub(super) mod lily_pad;
pub(super) mod nether_frame;
pub(super) mod nether_roots_harvest;
pub(super) mod nether_vine_tip;
pub(super) mod nether_wart_harvest;
pub(super) mod pane_connections;
pub(super) mod piston_stroke;
mod place;
pub(in crate::game) use place::{cactus_supported, sugar_cane_supported};
pub(super) mod place_sound;
pub(super) mod plain_rails;
pub(super) mod plate_state;
pub(super) mod potato_harvest;
pub(super) mod redstone_ore_touch;
pub(super) mod repeater_state;
pub(super) mod scaffolding_pillar;
pub(super) mod seagrass_support;
pub(super) mod small_flower_harvest;
pub(super) mod snowy_ground;
pub(super) mod soul_bubble;
pub(super) mod soul_fire;
pub(super) mod sponge_pocket;
pub(super) mod stair_connections;
pub(super) mod stem_harvest;
pub(super) mod sugar_cane_harvest;
pub(super) mod toggle_use;
pub(super) mod torch_harvest;
pub(super) mod torch_state;
pub(super) mod wall_connections;
pub(super) mod wheat_harvest;
pub(super) mod wire_state;

pub use place::{PlaceContext, Placement, place};
pub(super) use place::{
    banner_uses_stone_support, cactus_loses_substrate, cake_uses_known_floor, closed_snow_column_uses_floor,
    diode_uses_stone_floor, double_wall_bell_after_support_loss, dry_amethyst_uses_face,
    dry_capped_vine_after_side_loss, dry_floor_candle_uses_support, dry_ladder_uses_face,
    dry_lantern_uses_support, dry_sea_pickle_uses_support, dry_standing_sign_uses_support,
    dry_vine_after_ceiling_loss, dry_vine_after_support_loss, dry_wall_sign_uses_face, dust_uses_known_floor,
    flowering_cactus_loses_stone_clearance, hanging_root_support, inactive_switch_uses_face,
    isolated_cactus_loses_stone_clearance, isolated_rail_uses_floor, isolated_snow_uses_floor,
    isolated_stalactite_uses_ceiling, isolated_stalagmite_uses_floor, isolated_tripwire_hook_uses_face,
    isolated_wall_hanging_sign_loses_support, known_closed_snow_floor, known_full_attachment_face,
    known_wet_ladder_support, known_wet_sign_slab_floor, low_pale_carpet_uses_floor,
    moss_carpet_uses_support, multiface_after_support_loss, pale_moss_bone_meal,
    pale_moss_column_below_break, pale_moss_low_sides, pale_moss_pair_after_wall_loss,
    pale_moss_tip_after_break, pale_moss_topper_pair, place_with_crop_soil, plain_pale_carpet_uses_floor,
    powered_button_uses_known_face, powered_lever_uses_stone_face, pressure_plate_uses_support,
    sea_pickle_after_wet_support_loss, single_wall_bell_after_support_gain, single_wall_bell_uses_support,
    spore_blossom_uses_ceiling, standing_torch_uses_support, vertical_bell_uses_support,
    wall_hanging_sign_end, wall_torch_uses_face, wet_amethyst_after_full_face_loss,
    wet_floor_candle_after_support_loss, wet_ladder_after_support_loss, wet_lantern_after_support_loss,
    wet_rail_after_floor_loss, wet_sign_after_stone_loss, wet_stalagmite_after_floor_loss,
    wet_wall_hanging_sign_after_stone_loss, wool_carpet_uses_support,
};

use std::sync::LazyLock;

use morecore_data::block::block_by_name;
use morecore_data::{BLOCKS, BlockState, ITEMS, block_has_tag};
use morecore_types::{BlockPos, Direction};

/// Read access to blocks for block logic.
pub trait BlockGetter {
    /// The block at `pos`; air outside the world.
    fn block(&mut self, pos: BlockPos) -> BlockState;
    /// An authoritative, already resident block, without loading terrain.
    fn loaded_block(&self, _pos: BlockPos) -> Option<BlockState> {
        None
    }
}

impl BlockGetter for rustc_hash::FxHashMap<BlockPos, BlockState> {
    fn block(&mut self, pos: BlockPos) -> BlockState {
        self.get(&pos).copied().unwrap_or(BlockState::AIR)
    }
    fn loaded_block(&self, pos: BlockPos) -> Option<BlockState> {
        Some(self.get(&pos).copied().unwrap_or(BlockState::AIR))
    }
}

/// What an item places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemBlock {
    /// One block id.
    Block(u16),
    /// A block standing on the floor, or its wall variant (torches, signs, banners, heads, coral
    /// fans, hanging signs).
    StandingOrWall { standing: u16, wall: u16 },
}

/// Items that place a block of another name.
const ITEM_ALIASES: &[(&str, &str)] = &[
    ("redstone", "redstone_wire"),
    ("string", "tripwire"),
    ("wheat_seeds", "wheat"),
    ("beetroot_seeds", "beetroots"),
    ("carrot", "carrots"),
    ("potato", "potatoes"),
    ("melon_seeds", "melon_stem"),
    ("pumpkin_seeds", "pumpkin_stem"),
    ("cocoa_beans", "cocoa"),
    ("sweet_berries", "sweet_berry_bush"),
    ("glow_berries", "cave_vines"),
    ("torchflower_seeds", "torchflower_crop"),
    ("pitcher_pod", "pitcher_crop"),
    ("bamboo", "bamboo_sapling"),
];

/// Items that are placed by other means than clicking a block face (on water, as an entity).
const NOT_PLACED_ON_BLOCKS: &[&str] = &["lily_pad", "frogspawn"];

fn item_block_by_name(name: &str) -> Option<ItemBlock> {
    if NOT_PLACED_ON_BLOCKS.contains(&name) {
        return None;
    }
    let block_name = ITEM_ALIASES
        .iter()
        .find(|(item, _)| *item == name)
        .map_or(name, |(_, block)| *block);
    let block = block_by_name(block_name)?;
    if BlockState(BLOCKS[usize::from(block)].default_state).is_air() {
        return None;
    }
    let wall_name = match name.strip_suffix("_hanging_sign") {
        Some(wood) => format!("{wood}_wall_hanging_sign"),
        None => match name.rsplit_once('_') {
            Some((head, last)) => format!("{head}_wall_{last}"),
            None => format!("wall_{name}"),
        },
    };
    Some(match block_by_name(&wall_name) {
        Some(wall) => ItemBlock::StandingOrWall {
            standing: block,
            wall,
        },
        None => ItemBlock::Block(block),
    })
}

static ITEM_BLOCKS: LazyLock<Box<[Option<ItemBlock>]>> =
    LazyLock::new(|| ITEMS.iter().map(|item| item_block_by_name(item.name)).collect());

/// The block a canonical item places, if any.
pub fn item_block(item: u16) -> Option<ItemBlock> {
    ITEM_BLOCKS.get(usize::from(item)).copied().flatten()
}

/// The item that picks `state` (middle click): the block's item, or the item that places it.
pub fn pick_item(state: BlockState) -> Option<u16> {
    static PICK: LazyLock<Box<[Option<u16>]>> = LazyLock::new(|| {
        let mut by_block: Vec<Option<u16>> = vec![None; BLOCKS.len()];
        for (item, places) in ITEM_BLOCKS.iter().enumerate() {
            let item = item as u16;
            match places {
                Some(ItemBlock::Block(b)) => {
                    by_block[usize::from(*b)].get_or_insert(item);
                }
                Some(ItemBlock::StandingOrWall { standing, wall }) => {
                    by_block[usize::from(*standing)].get_or_insert(item);
                    by_block[usize::from(*wall)].get_or_insert(item);
                }
                None => {}
            }
        }
        // Blocks that are a later stage of another item's block.
        for (block, item) in [
            ("bamboo", "bamboo"),
            ("cave_vines_plant", "glow_berries"),
            ("kelp_plant", "kelp"),
            ("twisting_vines_plant", "twisting_vines"),
            ("weeping_vines_plant", "weeping_vines"),
            ("attached_melon_stem", "melon_seeds"),
            ("attached_pumpkin_stem", "pumpkin_seeds"),
            ("tall_seagrass", "seagrass"),
            ("big_dripleaf_stem", "big_dripleaf"),
        ] {
            if let (Some(b), Some(i)) = (block_by_name(block), morecore_data::item_by_name(item)) {
                by_block[usize::from(b)].get_or_insert(i);
            }
        }
        // Potted plants pick the plant.
        for (b, info) in BLOCKS.iter().enumerate() {
            if let Some(plant) = info.name.strip_prefix("potted_") {
                if let Some(i) = morecore_data::item_by_name(plant) {
                    by_block[b].get_or_insert(i);
                }
            }
        }
        by_block.into_boxed_slice()
    });
    PICK.get(usize::from(state.block_id())).copied().flatten()
}

/// Whether a click with the main hand on `state` is taken by the block itself (opening a
/// container, flipping a lever, editing a sign…) instead of placing the held item. Sneaking with
/// an item in hand skips this, like vanilla.
pub fn takes_click(state: BlockState) -> bool {
    const BLOCKS_WITH_USE: &[&str] = &[
        "chest",
        "trapped_chest",
        "ender_chest",
        "barrel",
        "furnace",
        "blast_furnace",
        "smoker",
        "crafting_table",
        "crafter",
        "anvil",
        "chipped_anvil",
        "damaged_anvil",
        "grindstone",
        "stonecutter",
        "loom",
        "cartography_table",
        "smithing_table",
        "enchanting_table",
        "brewing_stand",
        "beacon",
        "hopper",
        "dispenser",
        "dropper",
        "lever",
        "repeater",
        "comparator",
        "daylight_detector",
        "note_block",
        "bell",
        "command_block",
        "chain_command_block",
        "repeating_command_block",
        "structure_block",
        "jigsaw",
        "test_block",
        "test_instance_block",
        "dragon_egg",
        "redstone_wire",
        "decorated_pot",
        "vault",
        "cake",
        "shulker_box",
    ];
    let name = state.block().name;
    BLOCKS_WITH_USE.contains(&name)
        || (name.ends_with("_door") && name != "iron_door")
        || (name.ends_with("_trapdoor") && name != "iron_trapdoor")
        || name.ends_with("_fence_gate")
        || name.ends_with("_button")
        || name.ends_with("_bed")
        || name.ends_with("_shulker_box")
        || name.ends_with("candle_cake")
        || name.ends_with("_sign")
}

/// Blocks that only admins may place or break (op level 2 and creative mode).
pub fn is_admin_block(state: BlockState) -> bool {
    matches!(
        state.block().name,
        "command_block"
            | "chain_command_block"
            | "repeating_command_block"
            | "structure_block"
            | "jigsaw"
            | "test_block"
            | "test_instance_block"
    )
}

/// Water source or a block that holds one (waterlogged, water plants).
pub fn holds_water(state: BlockState) -> bool {
    match state.block().name {
        "water" => state.get("level") == Some("0"),
        "seagrass" | "tall_seagrass" | "kelp" | "kelp_plant" | "bubble_column" => true,
        _ => state.get("waterlogged") == Some("true"),
    }
}

/// What is left when `state` is removed: its water, or air.
pub fn remains_of(state: BlockState) -> BlockState {
    if holds_water(state) {
        BlockState::default_of("water").unwrap_or(BlockState::AIR)
    } else {
        BlockState::AIR
    }
}

/// The other part of a two-part block (door, tall plant, bed) at `pos`, if it is there.
pub fn other_part(world: &mut impl BlockGetter, pos: BlockPos, state: BlockState) -> Option<BlockPos> {
    let other = match (state.get("half"), state.get("part")) {
        (Some("lower"), _) => pos.relative(Direction::Up),
        (Some("upper"), _) => pos.relative(Direction::Down),
        (_, Some(part @ ("head" | "foot"))) => {
            let facing = horizontal_by_name(state.get("facing")?)?;
            if part == "foot" {
                pos.relative(facing)
            } else {
                pos.relative(facing.opposite())
            }
        }
        _ => return None,
    };
    let found = world.block(other);
    if found.block_id() != state.block_id() {
        return None;
    }
    let matches = match state.get("half") {
        Some(half) => found.get("half").is_some_and(|h| h != half),
        None => found.get("part") != state.get("part") && found.get("facing") == state.get("facing"),
    };
    matches.then_some(other)
}

fn horizontal_by_name(name: &str) -> Option<Direction> {
    Direction::ALL
        .into_iter()
        .find(|d| d.is_horizontal() && d.name() == name)
}

/// The block's states can be replaced by a placement (air, water, grass…), per the `replaceable` tag.
fn replaceable(state: BlockState) -> bool {
    block_has_tag(state.block_id(), "replaceable")
}

/// Approximation of "has a full, sturdy face" until collision shapes are in the data (M3).
fn sturdy(state: BlockState) -> bool {
    state.block().has_collision() && !replaceable(state)
}

#[cfg(test)]
mod tests;

pub(super) mod observer_state;

pub(super) mod lamp_lease;

pub(super) mod pulse_budget;

pub(super) mod pulse_queue;

// Pure release-debt rehearsal; no live lamp consumer.
#[cfg(test)]
pub(super) mod daylight_lamp_release;
