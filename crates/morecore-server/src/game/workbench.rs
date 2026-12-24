//! A bounded 3×3 recipe window in volatile worlds. The cursor and cells are a
//! projection of attested ingredient stacks until a whole craft commits.

use morecore_data::{ITEMS, block::block_by_name, block_has_tag, item_by_name};
use morecore_protocol::packets::play::ItemStack;
use morecore_types::{BlockPos, ProtocolVersion};

const GRID: usize = 9;
const FIRST_BACKPACK: usize = GRID + 1;
const BACKPACK: usize = 36;
const MAX_SHIFT_CRAFTS: i32 = 64;
const CELLS: u16 = (1 << GRID) - 1;
const HOLLOW_RING: u16 = CELLS ^ (1 << 4);
const DYE_COLORS: [(&str, &str, &str, &str, &str); 16] = [
    (
        "white_dye",
        "white_stained_glass",
        "white_stained_glass_pane",
        "white_terracotta",
        "white_concrete_powder",
    ),
    (
        "orange_dye",
        "orange_stained_glass",
        "orange_stained_glass_pane",
        "orange_terracotta",
        "orange_concrete_powder",
    ),
    (
        "magenta_dye",
        "magenta_stained_glass",
        "magenta_stained_glass_pane",
        "magenta_terracotta",
        "magenta_concrete_powder",
    ),
    (
        "light_blue_dye",
        "light_blue_stained_glass",
        "light_blue_stained_glass_pane",
        "light_blue_terracotta",
        "light_blue_concrete_powder",
    ),
    (
        "yellow_dye",
        "yellow_stained_glass",
        "yellow_stained_glass_pane",
        "yellow_terracotta",
        "yellow_concrete_powder",
    ),
    (
        "lime_dye",
        "lime_stained_glass",
        "lime_stained_glass_pane",
        "lime_terracotta",
        "lime_concrete_powder",
    ),
    (
        "pink_dye",
        "pink_stained_glass",
        "pink_stained_glass_pane",
        "pink_terracotta",
        "pink_concrete_powder",
    ),
    (
        "gray_dye",
        "gray_stained_glass",
        "gray_stained_glass_pane",
        "gray_terracotta",
        "gray_concrete_powder",
    ),
    (
        "light_gray_dye",
        "light_gray_stained_glass",
        "light_gray_stained_glass_pane",
        "light_gray_terracotta",
        "light_gray_concrete_powder",
    ),
    (
        "cyan_dye",
        "cyan_stained_glass",
        "cyan_stained_glass_pane",
        "cyan_terracotta",
        "cyan_concrete_powder",
    ),
    (
        "purple_dye",
        "purple_stained_glass",
        "purple_stained_glass_pane",
        "purple_terracotta",
        "purple_concrete_powder",
    ),
    (
        "blue_dye",
        "blue_stained_glass",
        "blue_stained_glass_pane",
        "blue_terracotta",
        "blue_concrete_powder",
    ),
    (
        "brown_dye",
        "brown_stained_glass",
        "brown_stained_glass_pane",
        "brown_terracotta",
        "brown_concrete_powder",
    ),
    (
        "green_dye",
        "green_stained_glass",
        "green_stained_glass_pane",
        "green_terracotta",
        "green_concrete_powder",
    ),
    (
        "red_dye",
        "red_stained_glass",
        "red_stained_glass_pane",
        "red_terracotta",
        "red_concrete_powder",
    ),
    (
        "black_dye",
        "black_stained_glass",
        "black_stained_glass_pane",
        "black_terracotta",
        "black_concrete_powder",
    ),
];

const SQUARE_TOP_LEFT: u16 = 0b011_011;
const SQUARE_TOP_RIGHT: u16 = SQUARE_TOP_LEFT << 1;
const SQUARE_BOTTOM_LEFT: u16 = SQUARE_TOP_LEFT << 3;
const SQUARE_BOTTOM_RIGHT: u16 = SQUARE_TOP_LEFT << 4;
const STAIRS_LEFT: u16 = 0b111_011_001;
const STAIRS_RIGHT: u16 = 0b111_110_100;
const FISHING_ROD_RIGHT: u16 = 0b101_110_100;
const FISHING_ROD_LEFT: u16 = 0b101_011_001;
const MINECART_TOP: u16 = 0b000_111_101;
const MINECART_BOTTOM: u16 = MINECART_TOP << 3;
const CAULDRON_U: u16 = CELLS ^ ((1 << 1) | (1 << 4));
const HOPPER_V: u16 = CAULDRON_U ^ ((1 << 4) | (1 << 6) | (1 << 8));
const LADDER_H: u16 = CELLS ^ ((1 << 1) | (1 << 7));
const BUCKET_UPPER: u16 = (1 << 0) | (1 << 2) | (1 << 4);
const BUCKET_LOWER: u16 = BUCKET_UPPER << 3;
const BOW_RIGHT: u16 = 0b110_101_110;
const BOW_LEFT: u16 = 0b011_101_011;
const HELMET_TOP: u16 = 0b101_111;
const HELMET_BOTTOM: u16 = HELMET_TOP << 3;
const CHESTPLATE_MASK: u16 = 0b111_111_101;
const LEGGINGS_MASK: u16 = 0b101_101_111;
const BOOTS_TOP: u16 = 0b101_101;
const BOOTS_BOTTOM: u16 = BOOTS_TOP << 3;
const SHIELD_OR_CROSSBOW_FRAME: u16 = 0b010_111_111;
const TRIPWIRE_COLUMN: u16 = (1 << 0) | (1 << 3) | (1 << 6);
const TRIPWIRE_MIDDLE: u16 = TRIPWIRE_COLUMN << 1;
const TRIPWIRE_RIGHT: u16 = TRIPWIRE_COLUMN << 2;
const GRINDSTONE_TOP: u16 = 0b101_111;
const GRINDSTONE_BOTTOM: u16 = GRINDSTONE_TOP << 3;
const ROW_TOP: u16 = 0b111;
const ROW_MIDDLE: u16 = ROW_TOP << 3;
const ROW_BOTTOM: u16 = ROW_TOP << 6;
const IRON_BARS_UPPER: u16 = (1 << 6) - 1;
const IRON_BARS_LOWER: u16 = IRON_BARS_UPPER << 3;
const DOOR_LEFT: u16 = 0b011_011_011;
const DOOR_RIGHT: u16 = DOOR_LEFT << 1;
const SIGN_SHAPE: u16 = IRON_BARS_UPPER | (1 << 7);
const BOAT_TOP: u16 = 0b111_101;
const BOAT_BOTTOM: u16 = BOAT_TOP << 3;
const BREWING_TOP: u16 = 0b111_010;
const BREWING_BOTTOM: u16 = BREWING_TOP << 3;
const REPEATER: [Ingredient; 6] = [
    Ingredient::RedstoneTorch,
    Ingredient::Redstone,
    Ingredient::RedstoneTorch,
    Ingredient::Stone,
    Ingredient::Stone,
    Ingredient::Stone,
];
const CAMPFIRE_MASK: u16 = CELLS ^ ((1 << 0) | (1 << 2));
const CLOCK_OR_COMPASS_CROSS: u16 = (1 << 1) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 7);
const COPPER_GRATE_SHAPE: u16 = CLOCK_OR_COMPASS_CROSS ^ (1 << 4);
pub(super) const WORKBENCH_SLOTS: usize = FIRST_BACKPACK + BACKPACK;
pub(super) type Backpack = [Option<ItemStack>; BACKPACK];

/// Exact outputs for two vertically paired masonry slabs.
const WOOL_CARPETS: [(&str, &str); 16] = [
    ("white_wool", "white_carpet"),
    ("orange_wool", "orange_carpet"),
    ("magenta_wool", "magenta_carpet"),
    ("light_blue_wool", "light_blue_carpet"),
    ("yellow_wool", "yellow_carpet"),
    ("lime_wool", "lime_carpet"),
    ("pink_wool", "pink_carpet"),
    ("gray_wool", "gray_carpet"),
    ("light_gray_wool", "light_gray_carpet"),
    ("cyan_wool", "cyan_carpet"),
    ("purple_wool", "purple_carpet"),
    ("blue_wool", "blue_carpet"),
    ("brown_wool", "brown_carpet"),
    ("green_wool", "green_carpet"),
    ("red_wool", "red_carpet"),
    ("black_wool", "black_carpet"),
];

/// Exact Java 1.21.11 shapeless single-cell dye recipes in this branch.
pub(super) fn primary_dye(input: &str) -> Option<(&'static str, i32)> {
    match input {
        "ink_sac" | "wither_rose" => Some(("black_dye", 1)),
        "lapis_lazuli" | "cornflower" => Some(("blue_dye", 1)),
        "dandelion" => Some(("yellow_dye", 1)),
        "sunflower" => Some(("yellow_dye", 2)),
        "orange_tulip" => Some(("orange_dye", 1)),
        "lily_of_the_valley" => Some(("white_dye", 1)),
        "cocoa_beans" => Some(("brown_dye", 1)),
        "pitcher_plant" => Some(("cyan_dye", 2)),
        "closed_eyeblossom" => Some(("gray_dye", 1)),
        "blue_orchid" => Some(("light_blue_dye", 1)),
        "azure_bluet" | "oxeye_daisy" | "white_tulip" => Some(("light_gray_dye", 1)),
        "allium" => Some(("magenta_dye", 1)),
        "lilac" => Some(("magenta_dye", 2)),
        "open_eyeblossom" | "torchflower" => Some(("orange_dye", 1)),
        "cactus_flower" | "pink_petals" | "pink_tulip" => Some(("pink_dye", 1)),
        "peony" => Some(("pink_dye", 2)),
        "poppy" | "red_tulip" => Some(("red_dye", 1)),
        "rose_bush" => Some(("red_dye", 2)),
        "wildflowers" => Some(("yellow_dye", 1)),
        _ => None,
    }
}

/// The exact Java 1.21.11 shapeless entries with two dye ingredients.
const DYE_BLENDS: [(&str, &str, &str); 9] = [
    ("black_dye", "white_dye", "gray_dye"),
    ("blue_dye", "green_dye", "cyan_dye"),
    ("blue_dye", "red_dye", "purple_dye"),
    ("blue_dye", "white_dye", "light_blue_dye"),
    ("gray_dye", "white_dye", "light_gray_dye"),
    ("green_dye", "white_dye", "lime_dye"),
    ("pink_dye", "purple_dye", "magenta_dye"),
    ("red_dye", "white_dye", "pink_dye"),
    ("red_dye", "yellow_dye", "orange_dye"),
];

/// Preserve exact multiplicity: an occupied crafting cell is one ingredient.
pub(super) fn dye_blend<'a>(inputs: impl IntoIterator<Item = &'a str>) -> Option<(&'static str, i32)> {
    let mut dyes = [""; 4];
    let mut len = 0;
    for input in inputs {
        *dyes.get_mut(len)? = input;
        len += 1;
    }
    let dyes = &mut dyes[..len];
    dyes.sort_unstable();
    match dyes {
        [a, b] => DYE_BLENDS
            .iter()
            .find_map(|&(first, second, result)| ((*a, *b) == (first, second)).then_some((result, 2))),
        ["black_dye", "white_dye", "white_dye"] => Some(("light_gray_dye", 3)),
        ["blue_dye", "pink_dye", "red_dye"] => Some(("magenta_dye", 3)),
        ["blue_dye", "red_dye", "red_dye", "white_dye"] => Some(("magenta_dye", 4)),
        _ => None,
    }
}

pub(super) fn wool_carpet(wool: &str) -> Option<&'static str> {
    WOOL_CARPETS
        .iter()
        .find_map(|&(input, output)| (input == wool).then_some(output))
}

pub(super) fn chiseled_masonry(slab: &str) -> Option<&'static str> {
    Some(match slab {
        "quartz_slab" => "chiseled_quartz_block",
        "stone_brick_slab" => "chiseled_stone_bricks",
        "sandstone_slab" => "chiseled_sandstone",
        "red_sandstone_slab" => "chiseled_red_sandstone",
        "tuff_slab" => "chiseled_tuff",
        "tuff_brick_slab" => "chiseled_tuff_bricks",
        "polished_blackstone_slab" => "chiseled_polished_blackstone",
        _ => return None,
    })
}

pub(super) fn tuff_square(block: &str) -> Option<&'static str> {
    Some(match block {
        "tuff" => "polished_tuff",
        "polished_tuff" => "tuff_bricks",
        _ => return None,
    })
}

pub(super) fn blackstone_square(block: &str) -> Option<&'static str> {
    Some(match block {
        "blackstone" => "polished_blackstone",
        "polished_blackstone" => "polished_blackstone_bricks",
        _ => return None,
    })
}

/// Exact button and pressure-plate IDs for the six shared plank species.
pub(super) fn wooden_controls(plank: &str) -> Option<(&'static str, &'static str)> {
    Some(match plank {
        "oak_planks" => ("oak_button", "oak_pressure_plate"),
        "spruce_planks" => ("spruce_button", "spruce_pressure_plate"),
        "birch_planks" => ("birch_button", "birch_pressure_plate"),
        "jungle_planks" => ("jungle_button", "jungle_pressure_plate"),
        "acacia_planks" => ("acacia_button", "acacia_pressure_plate"),
        "dark_oak_planks" => ("dark_oak_button", "dark_oak_pressure_plate"),
        _ => return None,
    })
}

/// Exact full-block matching, not the storage unpack or stonecutter recipe.
pub(super) fn cut_copper_result(name: &str) -> Option<&'static str> {
    Some(full_copper_forms(name)?[0])
}

fn full_copper_forms(name: &str) -> Option<[&'static str; 3]> {
    Some(match name {
        "copper_block" => ["cut_copper", "copper_bulb", "copper_grate"],
        "exposed_copper" => [
            "exposed_cut_copper",
            "exposed_copper_bulb",
            "exposed_copper_grate",
        ],
        "weathered_copper" => [
            "weathered_cut_copper",
            "weathered_copper_bulb",
            "weathered_copper_grate",
        ],
        "oxidized_copper" => [
            "oxidized_cut_copper",
            "oxidized_copper_bulb",
            "oxidized_copper_grate",
        ],
        "waxed_copper_block" => ["waxed_cut_copper", "waxed_copper_bulb", "waxed_copper_grate"],
        "waxed_exposed_copper" => [
            "waxed_exposed_cut_copper",
            "waxed_exposed_copper_bulb",
            "waxed_exposed_copper_grate",
        ],
        "waxed_weathered_copper" => [
            "waxed_weathered_cut_copper",
            "waxed_weathered_copper_bulb",
            "waxed_weathered_copper_grate",
        ],
        "waxed_oxidized_copper" => [
            "waxed_oxidized_cut_copper",
            "waxed_oxidized_copper_bulb",
            "waxed_oxidized_copper_grate",
        ],
        _ => return None,
    })
}

fn cut_copper_shapes(name: &str) -> Option<(&'static str, &'static str)> {
    Some(match name {
        "cut_copper" => ("cut_copper_slab", "cut_copper_stairs"),
        "exposed_cut_copper" => ("exposed_cut_copper_slab", "exposed_cut_copper_stairs"),
        "weathered_cut_copper" => ("weathered_cut_copper_slab", "weathered_cut_copper_stairs"),
        "oxidized_cut_copper" => ("oxidized_cut_copper_slab", "oxidized_cut_copper_stairs"),
        "waxed_cut_copper" => ("waxed_cut_copper_slab", "waxed_cut_copper_stairs"),
        "waxed_exposed_cut_copper" => ("waxed_exposed_cut_copper_slab", "waxed_exposed_cut_copper_stairs"),
        "waxed_weathered_cut_copper" => (
            "waxed_weathered_cut_copper_slab",
            "waxed_weathered_cut_copper_stairs",
        ),
        "waxed_oxidized_cut_copper" => (
            "waxed_oxidized_cut_copper_slab",
            "waxed_oxidized_cut_copper_stairs",
        ),
        _ => return None,
    })
}

/// Stone tool heads accept mixed cobblestone, blackstone and cobbled deepslate.
fn stone_tool_recipe(mask: u16, materials: &[Option<Ingredient>; GRID]) -> Option<&'static str> {
    use Ingredient::{BrewingStone, Cobble, Stick};
    let exact = |head: u16, handle: u16| {
        mask == (head | handle)
            && materials.iter().enumerate().all(|(i, part)| {
                let cell = 1 << i;
                if head & cell != 0 {
                    matches!(*part, Some(Cobble | BrewingStone))
                } else if handle & cell != 0 {
                    *part == Some(Stick)
                } else {
                    true
                }
            })
    };
    for column in 0..3 {
        if exact(0b000_000_001 << column, 0b001_001_000 << column) {
            return Some("stone_shovel");
        }
        if exact(0b000_001_001 << column, 0b001_000_000 << column) {
            return Some("stone_sword");
        }
    }
    for column in 0..2 {
        for (middle, handle) in [(0b001_000, 0b010_010_000), (0b010_000, 0b001_001_000)] {
            if exact(0b011 << column, handle << column) {
                return Some("stone_hoe");
            }
            if exact((0b011 | middle) << column, handle << column) {
                return Some("stone_axe");
            }
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ingredient {
    Cobble,
    MossyCobble,
    Granite,
    Diorite,
    Andesite,
    MossSource,
    Stick,
    Plank,
    WoodenSlab,
    Book,
    String,
    Bamboo,
    Flint,
    Feather,
    Paper,
    Compass,
    Leather,
    ItemFrame,
    GlowInkSac,
    Wool,
    Obsidian,
    CryingObsidian,
    NetherStar,
    Diamond,
    DiamondBlock,
    Emerald,
    EmeraldBlock,
    Lapis,
    LapisBlock,
    Bookshelf,
    Iron,
    Gold,
    NetheriteScrap,
    NetheriteIngot,
    NetheriteBlock,
    GoldNugget,
    IronNugget,
    IronBlock,
    GoldBlock,
    Copper,
    RawCopper,
    RawIron,
    RawGold,
    RawIronBlock,
    RawGoldBlock,
    CopperBlock,
    RawCopperBlock,
    CuttableCopper,
    CutCopper,
    Redstone,
    Quartz,
    OrdinaryQuartzMasonry,
    SmoothQuartz,
    GlowstoneDust,
    Glowstone,
    Torch,
    SoulTorch,
    SoulFireBase,
    BrewingStone,
    BlazeRod,
    PoppedChorusFruit,
    BlazePowder,
    Gunpowder,
    EnderPearl,
    EnderEye,
    RedstoneTorch,
    StonePressurePlate,
    Stone,
    SmoothStone,
    StoneSlab,
    CarvableSlab,
    TuffMasonry,
    MagmaCream,
    Honeycomb,
    Snowball,
    SnowBlock,
    Brick,
    BrickBlock,
    ResinBrick,
    ResinBricks,
    StoneBricks,
    NetherBricks,
    RedNetherBricks,
    MossyStoneBricks,
    SmoothStoneSlab,
    PolishedBlackstone,
    PolishedBlackstoneBricks,
    Glass,
    GlassPane,
    Terracotta,
    ColorDye,
    PrimaryDyeSource,
    Sand,
    Gravel,
    StainedGlass,
    Sandstone,
    RedSandstone,
    SmoothSandstone,
    SmoothRedSandstone,
    SugarCane,
    Sugar,
    Pumpkin,
    Egg,
    SpiderEye,
    MelonSlice,
    Wheat,
    CocoaBeans,
    Prismarine,
    PrismarineBricks,
    DarkPrismarine,
    PrismarineShard,
    PrismarineCrystals,
    AmethystShard,
    Ice,
    PackedIce,
    NetherWart,
    Beetroot,
    HayBale,
    CarvedPumpkin,
    Coal,
    Charcoal,
    CampfireLog,
    CoalBlock,
    DriedKelp,
    DriedKelpBlock,
    Piston,
    SlimeBall,
    SlimeBlock,
    RedstoneBlock,
    BoneMeal,
    BoneBlock,
    Chest,
    Minecart,
    Hopper,
    Furnace,
    Tnt,
    TripwireHook,
    Bowl,
    Bow,
    Carrot,
    Apple,
    BakedPotato,
    CookedRabbit,
    OrdinaryMushroom,
}

#[derive(Clone, Copy)]
enum WoodenRecipe {
    Door,
    Trapdoor,
    Fence,
    Gate,
    Sign,
    Boat,
    Slab,
    Stairs,
}

// Exact log/wood/stem families admitted by the supported recipes.
fn campfire_log(name: &str) -> bool {
    let name = name.strip_prefix("stripped_").unwrap_or(name);
    let Some((species, form)) = name.rsplit_once('_') else {
        return false;
    };
    match form {
        "log" | "wood" => matches!(
            species,
            "oak"
                | "spruce"
                | "birch"
                | "jungle"
                | "acacia"
                | "dark_oak"
                | "mangrove"
                | "cherry"
                | "pale_oak"
        ),
        "stem" | "hyphae" => matches!(species, "crimson" | "warped"),
        _ => false,
    }
}

impl Ingredient {
    fn from_item(item: u16) -> Option<Self> {
        let name = ITEMS.get(usize::from(item))?.name;
        match name {
            "cobblestone" => Some(Self::Cobble),
            "mossy_cobblestone" => Some(Self::MossyCobble),
            "vine" | "moss_block" => Some(Self::MossSource),
            "stick" => Some(Self::Stick),
            "iron_ingot" => Some(Self::Iron),
            "gold_ingot" => Some(Self::Gold),
            "netherite_scrap" => Some(Self::NetheriteScrap),
            "netherite_ingot" => Some(Self::NetheriteIngot),
            "netherite_block" => Some(Self::NetheriteBlock),
            "gold_nugget" => Some(Self::GoldNugget),
            "iron_nugget" => Some(Self::IronNugget),
            "iron_block" => Some(Self::IronBlock),
            "gold_block" => Some(Self::GoldBlock),
            "copper_ingot" => Some(Self::Copper),
            "raw_copper" => Some(Self::RawCopper),
            "raw_iron" => Some(Self::RawIron),
            "raw_gold" => Some(Self::RawGold),
            "raw_iron_block" => Some(Self::RawIronBlock),
            "raw_gold_block" => Some(Self::RawGoldBlock),
            "copper_block" => Some(Self::CopperBlock),
            "raw_copper_block" => Some(Self::RawCopperBlock),
            name if cut_copper_result(name).is_some() => Some(Self::CuttableCopper),
            name if cut_copper_shapes(name).is_some() => Some(Self::CutCopper),
            "redstone" => Some(Self::Redstone),
            "glowstone_dust" => Some(Self::GlowstoneDust),
            "glowstone" => Some(Self::Glowstone),
            "quartz" => Some(Self::Quartz),
            "quartz_block" | "quartz_pillar" | "chiseled_quartz_block" => Some(Self::OrdinaryQuartzMasonry),
            "smooth_quartz" => Some(Self::SmoothQuartz),
            "torch" => Some(Self::Torch),
            "soul_torch" => Some(Self::SoulTorch),
            "soul_sand" | "soul_soil" => Some(Self::SoulFireBase),
            "blackstone" | "cobbled_deepslate" => Some(Self::BrewingStone),
            "blaze_rod" => Some(Self::BlazeRod),
            "popped_chorus_fruit" => Some(Self::PoppedChorusFruit),
            "blaze_powder" => Some(Self::BlazePowder),
            "gunpowder" => Some(Self::Gunpowder),
            "ender_pearl" => Some(Self::EnderPearl),
            "ender_eye" => Some(Self::EnderEye),
            "stone_pressure_plate" => Some(Self::StonePressurePlate),
            "redstone_torch" => Some(Self::RedstoneTorch),
            "polished_blackstone" => Some(Self::PolishedBlackstone),
            "polished_blackstone_bricks" => Some(Self::PolishedBlackstoneBricks),
            "smooth_stone_slab" => Some(Self::SmoothStoneSlab),
            "stone_slab" => Some(Self::StoneSlab),
            name if chiseled_masonry(name).is_some() => Some(Self::CarvableSlab),
            "tuff" | "polished_tuff" | "tuff_bricks" => Some(Self::TuffMasonry),
            "magma_cream" => Some(Self::MagmaCream),
            "honeycomb" => Some(Self::Honeycomb),
            "snowball" => Some(Self::Snowball),
            "snow_block" => Some(Self::SnowBlock),
            "brick" => Some(Self::Brick),
            "bricks" => Some(Self::BrickBlock),
            "resin_brick" => Some(Self::ResinBrick),
            "resin_bricks" => Some(Self::ResinBricks),
            "stone_bricks" => Some(Self::StoneBricks),
            "nether_bricks" => Some(Self::NetherBricks),
            "red_nether_bricks" => Some(Self::RedNetherBricks),
            "mossy_stone_bricks" => Some(Self::MossyStoneBricks),
            "smooth_stone" => Some(Self::SmoothStone),
            "stone" => Some(Self::Stone),
            "granite" => Some(Self::Granite),
            "diorite" => Some(Self::Diorite),
            "andesite" => Some(Self::Andesite),
            "sand" => Some(Self::Sand),
            "gravel" => Some(Self::Gravel),
            "glass" => Some(Self::Glass),
            "glass_pane" => Some(Self::GlassPane),
            "terracotta" => Some(Self::Terracotta),
            name if name.ends_with("_dye") && DYE_COLORS.iter().any(|&(dye, _, _, _, _)| dye == name) => {
                Some(Self::ColorDye)
            }
            name if name.ends_with("_stained_glass")
                && DYE_COLORS.iter().any(|&(_, glass, _, _, _)| glass == name) =>
            {
                Some(Self::StainedGlass)
            }
            "sandstone" => Some(Self::Sandstone),
            "red_sandstone" => Some(Self::RedSandstone),
            "smooth_sandstone" => Some(Self::SmoothSandstone),
            "smooth_red_sandstone" => Some(Self::SmoothRedSandstone),
            "sugar_cane" => Some(Self::SugarCane),
            "sugar" => Some(Self::Sugar),
            "pumpkin" => Some(Self::Pumpkin),
            "egg" => Some(Self::Egg),
            "spider_eye" => Some(Self::SpiderEye),
            "melon_slice" => Some(Self::MelonSlice),
            "wheat" => Some(Self::Wheat),
            "cocoa_beans" => Some(Self::CocoaBeans),
            "prismarine" => Some(Self::Prismarine),
            "prismarine_bricks" => Some(Self::PrismarineBricks),
            "dark_prismarine" => Some(Self::DarkPrismarine),
            "prismarine_shard" => Some(Self::PrismarineShard),
            "prismarine_crystals" => Some(Self::PrismarineCrystals),
            "amethyst_shard" => Some(Self::AmethystShard),
            "ice" => Some(Self::Ice),
            "packed_ice" => Some(Self::PackedIce),
            "nether_wart" => Some(Self::NetherWart),
            "beetroot" => Some(Self::Beetroot),
            "hay_block" => Some(Self::HayBale),
            "carved_pumpkin" => Some(Self::CarvedPumpkin),
            "coal" => Some(Self::Coal),
            "charcoal" => Some(Self::Charcoal),
            name if campfire_log(name) => Some(Self::CampfireLog),
            "coal_block" => Some(Self::CoalBlock),
            "dried_kelp" => Some(Self::DriedKelp),
            "dried_kelp_block" => Some(Self::DriedKelpBlock),
            "piston" => Some(Self::Piston),
            "slime_ball" => Some(Self::SlimeBall),
            "slime_block" => Some(Self::SlimeBlock),
            "redstone_block" => Some(Self::RedstoneBlock),
            "bone_meal" => Some(Self::BoneMeal),
            "bone_block" => Some(Self::BoneBlock),
            "obsidian" => Some(Self::Obsidian),
            "crying_obsidian" => Some(Self::CryingObsidian),
            "nether_star" => Some(Self::NetherStar),
            "diamond" => Some(Self::Diamond),
            "diamond_block" => Some(Self::DiamondBlock),
            "emerald" => Some(Self::Emerald),
            "emerald_block" => Some(Self::EmeraldBlock),
            "lapis_lazuli" => Some(Self::Lapis),
            name if primary_dye(name).is_some() => Some(Self::PrimaryDyeSource),
            "lapis_block" => Some(Self::LapisBlock),
            "leather" => Some(Self::Leather),
            "item_frame" => Some(Self::ItemFrame),
            "glow_ink_sac" => Some(Self::GlowInkSac),
            "flint" => Some(Self::Flint),
            "feather" => Some(Self::Feather),
            "paper" => Some(Self::Paper),
            "compass" => Some(Self::Compass),
            "string" => Some(Self::String),
            "bamboo" => Some(Self::Bamboo),
            "book" => Some(Self::Book),
            "bookshelf" => Some(Self::Bookshelf),
            "chest" => Some(Self::Chest),
            "minecart" => Some(Self::Minecart),
            "hopper" => Some(Self::Hopper),
            "furnace" => Some(Self::Furnace),
            "tnt" => Some(Self::Tnt),
            "tripwire_hook" => Some(Self::TripwireHook),
            "bowl" => Some(Self::Bowl),
            "bow" => Some(Self::Bow),
            "carrot" => Some(Self::Carrot),
            "apple" => Some(Self::Apple),
            "baked_potato" => Some(Self::BakedPotato),
            "cooked_rabbit" => Some(Self::CookedRabbit),
            "brown_mushroom" | "red_mushroom" => Some(Self::OrdinaryMushroom),
            name if name.ends_with("_slab")
                && block_by_name(name).is_some_and(|id| block_has_tag(id, "wooden_slabs")) =>
            {
                Some(Self::WoodenSlab)
            }
            name if name.ends_with("_wool")
                && block_by_name(name).is_some_and(|id| block_has_tag(id, "wool")) =>
            {
                Some(Self::Wool)
            }
            // These canonical plank blocks share names with the matching vanilla
            // item tag. The caller has already checked the client's real item IDs.
            name if name.ends_with("_planks")
                && block_by_name(name).is_some_and(|id| block_has_tag(id, "planks")) =>
            {
                Some(Self::Plank)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct IngredientCell {
    source: usize,
    count: i32,
}

pub(super) struct WorkbenchEdit {
    pub backpack: Backpack,
    output_home: Option<(usize, i32)>,
    crafts_paid: i32,
    grid_drop: Option<(usize, i32)>,
    ingredient_cursor: Option<(usize, i32)>,
}

pub(super) struct Workbench {
    pub window_id: u8,
    pub pos: BlockPos,
    pub state_id: i32,
    pub legacy_rejection: Option<i16>,
    pub backpack: Backpack,
    version: ProtocolVersion,
    /// Each occupied cell is backed by one real slot. Different sources
    /// can coexist in different cells without merging provenance.
    grid: [Option<IngredientCell>; GRID],
    /// Units lifted from one real slot; unused units return only to that slot.
    cursor: Option<(usize, i32)>,
    /// Crafted cursor units already exist in this authoritative slot. They are
    /// shown only on the cursor until placed; closing simply reveals them.
    output_home: Option<(usize, i32)>,
}

impl Workbench {
    #[cfg(test)]
    pub(super) fn new(window_id: u8, pos: BlockPos, backpack: Backpack) -> Self {
        Self::for_version(window_id, pos, backpack, ProtocolVersion::CANONICAL)
    }

    pub(super) fn for_version(
        window_id: u8,
        pos: BlockPos,
        backpack: Backpack,
        version: ProtocolVersion,
    ) -> Self {
        Self {
            window_id,
            pos,
            state_id: 0,
            legacy_rejection: None,
            backpack,
            version,
            grid: [None; GRID],
            cursor: None,
            output_home: None,
        }
    }

    /// Rebase an already attested backpack while preserving exact grid claims.
    /// Cursor/escrow/fence state or any changed ingredient source retains the close path.
    pub(super) fn refresh_unreserved_backpack(&mut self, backpack: Backpack) -> bool {
        if self.cursor.is_some()
            || self.output_home.is_some()
            || self.legacy_rejection.is_some()
            || self
                .grid
                .iter()
                .flatten()
                .any(|cell| self.backpack[cell.source] != backpack[cell.source])
        {
            return false;
        }
        self.backpack = backpack;
        true
    }

    /// Return the exact ordinary item shared by the selected ingredient slots.
    fn exact_material(
        &self,
        materials: &[Option<Ingredient>; GRID],
        include: impl Fn(Ingredient) -> bool,
    ) -> Option<&'static str> {
        let mut ids = self
            .grid
            .iter()
            .zip(materials)
            .filter(|&(_, material)| material.is_some_and(&include))
            .map(|(cell, _)| {
                cell.and_then(|cell| self.backpack[cell.source])
                    .map(|stack| stack.item)
            });
        let item = ids.next()??;
        if !ids.all(|id| id == Some(item)) {
            return None;
        }
        Some(ITEMS.get(usize::from(item))?.name)
    }

    /// Species-specific recipes share one exact plank ID; sticks are not planks.
    fn wooden_output(
        &self,
        materials: &[Option<Ingredient>; GRID],
        recipe: WoodenRecipe,
    ) -> Option<&'static str> {
        let outputs = match self.exact_material(materials, |ingredient| ingredient == Ingredient::Plank)? {
            "oak_planks" => [
                "oak_door",
                "oak_trapdoor",
                "oak_fence",
                "oak_fence_gate",
                "oak_sign",
                "oak_boat",
                "oak_slab",
                "oak_stairs",
            ],
            "spruce_planks" => [
                "spruce_door",
                "spruce_trapdoor",
                "spruce_fence",
                "spruce_fence_gate",
                "spruce_sign",
                "spruce_boat",
                "spruce_slab",
                "spruce_stairs",
            ],
            "birch_planks" => [
                "birch_door",
                "birch_trapdoor",
                "birch_fence",
                "birch_fence_gate",
                "birch_sign",
                "birch_boat",
                "birch_slab",
                "birch_stairs",
            ],
            "jungle_planks" => [
                "jungle_door",
                "jungle_trapdoor",
                "jungle_fence",
                "jungle_fence_gate",
                "jungle_sign",
                "jungle_boat",
                "jungle_slab",
                "jungle_stairs",
            ],
            "acacia_planks" => [
                "acacia_door",
                "acacia_trapdoor",
                "acacia_fence",
                "acacia_fence_gate",
                "acacia_sign",
                "acacia_boat",
                "acacia_slab",
                "acacia_stairs",
            ],
            "dark_oak_planks" => [
                "dark_oak_door",
                "dark_oak_trapdoor",
                "dark_oak_fence",
                "dark_oak_fence_gate",
                "dark_oak_sign",
                "dark_oak_boat",
                "dark_oak_slab",
                "dark_oak_stairs",
            ],
            _ => return None,
        };
        Some(outputs[recipe as usize])
    }

    fn result(&self) -> Option<ItemStack> {
        let mask = self.grid.iter().enumerate().fold(0, |mask, (cell, source)| {
            mask | (u16::from(source.is_some()) << cell)
        });
        use Ingredient::{Cobble, Iron, Plank, Redstone, Stick};
        const PISTON: [Ingredient; GRID] = [
            Plank, Plank, Plank, Cobble, Iron, Cobble, Cobble, Redstone, Cobble,
        ];

        let materials = self.grid.map(|cell| {
            cell.and_then(|cell| self.backpack[cell.source])
                .and_then(|stack| Ingredient::from_item(stack.item))
        });
        let uniform = |ingredient| {
            self.grid
                .iter()
                .zip(&materials)
                .all(|(cell, material)| cell.is_none() || *material == Some(ingredient))
        };
        let rail_sides = |metal| {
            [0, 2, 3, 5, 6, 8]
                .into_iter()
                .all(|index| materials[index] == Some(metal))
        };
        let full_copper =
            |ingredient| matches!(ingredient, Ingredient::CopperBlock | Ingredient::CuttableCopper);
        // Brewing accepts more than one stone. Raw blackstone masonry
        // requires the literal blackstone item in every occupied cell.
        let raw_blackstone = || {
            uniform(Ingredient::BrewingStone)
                && self.exact_material(&materials, |item| item == Ingredient::BrewingStone)
                    == Some("blackstone")
        };
        let (output, count) = match mask {
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Quartz) =>
            {
                ("quartz_block", 1)
            }
            m if {
                let top = m.trailing_zeros() as usize;
                top < 6
                    && m == (0b1001 << top)
                    && uniform(Ingredient::OrdinaryQuartzMasonry)
                    && self.exact_material(&materials, |item| item == Ingredient::OrdinaryQuartzMasonry)
                        == Some("quartz_block")
            } =>
            {
                ("quartz_pillar", 2)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::OrdinaryQuartzMasonry)
                    && self.exact_material(&materials, |item| item == Ingredient::OrdinaryQuartzMasonry)
                        == Some("quartz_block") =>
            {
                ("quartz_bricks", 4)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::BrewingStone) || uniform(Ingredient::PolishedBlackstone) =>
            {
                let name = self.exact_material(&materials, |item| {
                    matches!(item, Ingredient::BrewingStone | Ingredient::PolishedBlackstone)
                })?;
                (blackstone_square(name)?, 4)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if raw_blackstone() => ("blackstone_slab", 6),
            IRON_BARS_UPPER | IRON_BARS_LOWER if raw_blackstone() => ("blackstone_wall", 6),
            STAIRS_LEFT | STAIRS_RIGHT if raw_blackstone() => ("blackstone_stairs", 4),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::PolishedBlackstone) => {
                ("polished_blackstone_slab", 6)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::PolishedBlackstone) => {
                ("polished_blackstone_wall", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::PolishedBlackstoneBricks) => {
                ("polished_blackstone_brick_slab", 6)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::PolishedBlackstoneBricks) => {
                ("polished_blackstone_brick_wall", 6)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::PolishedBlackstone) => {
                ("polished_blackstone_stairs", 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::PolishedBlackstoneBricks) => {
                ("polished_blackstone_brick_stairs", 4)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::TuffMasonry) =>
            {
                (
                    tuff_square(self.exact_material(&materials, |item| item == Ingredient::TuffMasonry)?)?,
                    4,
                )
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::TuffMasonry) => {
                let name = self.exact_material(&materials, |item| item == Ingredient::TuffMasonry)?;
                (
                    match name {
                        "tuff" => "tuff_slab",
                        "polished_tuff" => "polished_tuff_slab",
                        "tuff_bricks" => "tuff_brick_slab",
                        _ => return None,
                    },
                    6,
                )
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::CopperBlock) || uniform(Ingredient::CuttableCopper) =>
            {
                let name = self.exact_material(&materials, |ingredient| {
                    matches!(ingredient, Ingredient::CopperBlock | Ingredient::CuttableCopper)
                })?;
                (cut_copper_result(name)?, 4)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::GlowstoneDust) =>
            {
                ("glowstone", 1)
            }
            0b010_111_010
                if materials[4] == Some(Ingredient::Glowstone)
                    && [1, 3, 5, 7]
                        .into_iter()
                        .all(|index| materials[index] == Some(Redstone)) =>
            {
                ("redstone_lamp", 1)
            }
            0b101_111_101 if materials[4] == Some(Stick) && rail_sides(Iron) => ("rail", 16),
            0b111_111_101
                if materials[4] == Some(Stick)
                    && materials[7] == Some(Redstone)
                    && rail_sides(Ingredient::Gold) =>
            {
                ("powered_rail", 6)
            }
            0b111_111_101
                if materials[4] == Some(Ingredient::StonePressurePlate)
                    && materials[7] == Some(Redstone)
                    && rail_sides(Iron) =>
            {
                ("detector_rail", 6)
            }
            CELLS
                if materials[1] == Some(Stick)
                    && materials[4] == Some(Ingredient::RedstoneTorch)
                    && materials[7] == Some(Stick)
                    && rail_sides(Iron) =>
            {
                ("activator_rail", 6)
            }
            0b000_000_011 | 0b000_000_110 | 0b000_011_000 | 0b000_110_000 | 0b011_000_000 | 0b110_000_000
                if uniform(Ingredient::Wool) =>
            {
                (
                    wool_carpet(self.exact_material(&materials, |item| item == Ingredient::Wool)?)?,
                    3,
                )
            }
            0b000_000_011 | 0b000_000_110 | 0b000_011_000 | 0b000_110_000 | 0b011_000_000 | 0b110_000_000
                if uniform(Plank) =>
            {
                let name = self.exact_material(&materials, |ingredient| ingredient == Plank)?;
                (wooden_controls(name)?.1, 1)
            }
            m if m.count_ones() == 1 && uniform(Plank) => {
                let name = self.exact_material(&materials, |ingredient| ingredient == Plank)?;
                (wooden_controls(name)?.0, 1)
            }
            CELLS
                if materials[4] == Some(Ingredient::Diamond)
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Plank)) =>
            {
                ("jukebox", 1)
            }
            CELLS
                if matches!(materials[4], Some(Ingredient::Leather | Ingredient::Wool))
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Stick)) =>
            {
                (
                    if materials[4] == Some(Ingredient::Leather) {
                        "item_frame"
                    } else {
                        "painting"
                    },
                    1,
                )
            }
            CELLS
                if materials[4] == Some(Ingredient::EnderEye)
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::Obsidian)) =>
            {
                ("ender_chest", 1)
            }
            m if m.count_ones() == 3
                && materials.contains(&Some(Ingredient::Gunpowder))
                && materials.contains(&Some(Ingredient::BlazePowder))
                && materials
                    .iter()
                    .any(|item| matches!(item, Some(Ingredient::Coal | Ingredient::Charcoal))) =>
            {
                ("fire_charge", 3)
            }
            m if m.count_ones() == 7
                && materials
                    .iter()
                    .filter(|&&m| m == Some(Ingredient::Beetroot))
                    .count()
                    == 6
                && materials.contains(&Some(Ingredient::Bowl)) =>
            {
                ("beetroot_soup", 1)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top..top + 3]
                        == [Ingredient::Wheat, Ingredient::CocoaBeans, Ingredient::Wheat].map(Some)
                } =>
            {
                ("cookie", 8)
            }
            m if m.count_ones() == 2 && {
                let top = m.trailing_zeros() as usize;
                top < 6
                    && m == (0b1001 << top)
                    && materials[top] == Some(Ingredient::BlazeRod)
                    && materials[top + 3] == Some(Ingredient::PoppedChorusFruit)
            } =>
            {
                ("end_rod", 4)
            }
            m if m.count_ones() == 2 && {
                let top = m.trailing_zeros() as usize;
                top < 6
                    && m == (0b1001 << top)
                    && materials[top] == Some(Ingredient::SlimeBall)
                    && materials[top + 3] == Some(Ingredient::Piston)
            } =>
            {
                ("sticky_piston", 1)
            }
            m if m.count_ones() == 3 && {
                let top = m.trailing_zeros() as usize;
                top < 3
                    && m == (0b1001001 << top)
                    && materials[top] == Some(Ingredient::Plank)
                    && materials[top + 3] == Some(Ingredient::Stick)
                    && materials[top + 6] == Some(Ingredient::Stick)
            } =>
            {
                ("wooden_shovel", 1)
            }
            m if m.count_ones() == 3 && {
                let top = m.trailing_zeros() as usize;
                top < 3
                    && m == (0b1001001 << top)
                    && matches!(materials[top], Some(Ingredient::Coal | Ingredient::Charcoal))
                    && materials[top + 3] == Some(Ingredient::Stick)
                    && materials[top + 6] == Some(Ingredient::SoulFireBase)
            } =>
            {
                ("soul_torch", 4)
            }
            m if m.count_ones() == 2
                && materials.contains(&Some(Ingredient::Iron))
                && materials.contains(&Some(Ingredient::Flint)) =>
            {
                ("flint_and_steel", 1)
            }
            m if m.count_ones() == 1 && uniform(Ingredient::BlazeRod) => ("blaze_powder", 2),
            m if m.count_ones() == 2
                && materials.contains(&Some(Ingredient::BlazePowder))
                && materials.contains(&Some(Ingredient::EnderPearl)) =>
            {
                ("ender_eye", 1)
            }
            m if m.count_ones() == 2
                && materials.contains(&Some(Ingredient::BlazePowder))
                && materials.contains(&Some(Ingredient::SlimeBall)) =>
            {
                ("magma_cream", 1)
            }
            CELLS
                if materials[4] == Some(Ingredient::NetherStar)
                    && [0, 1, 2, 3, 5]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::Glass))
                    && materials[6..] == [Some(Ingredient::Obsidian); 3] =>
            {
                ("beacon", 1)
            }
            CELLS
                if materials[..3] == [Some(Ingredient::CryingObsidian); 3]
                    && materials[3..6] == [Some(Ingredient::Glowstone); 3]
                    && materials[6..] == [Some(Ingredient::CryingObsidian); 3] =>
            {
                ("respawn_anchor", 1)
            }
            CELLS
                if materials[4] == Some(Ingredient::Compass)
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::Paper)) =>
            {
                ("map", 1)
            }
            0b111_010_111
                if materials[7] == Some(Ingredient::SmoothStoneSlab)
                    && [0, 1, 2, 4, 6, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Stick)) =>
            {
                ("armor_stand", 1)
            }
            0b010_111_010
                if materials[4] == Some(Ingredient::HayBale)
                    && [1, 3, 5, 7]
                        .into_iter()
                        .all(|index| materials[index] == Some(Redstone)) =>
            {
                ("target", 1)
            }
            m if {
                let top = m.trailing_zeros() as usize;
                top < 6
                    && m == (0b1001 << top)
                    && materials[top] == Some(Ingredient::CarvedPumpkin)
                    && materials[top + 3] == Some(Ingredient::Torch)
            } =>
            {
                ("jack_o_lantern", 1)
            }
            m if {
                let top = m.trailing_zeros() as usize;
                top < 6 && m == (0b1001 << top) && uniform(Ingredient::CarvableSlab)
            } =>
            {
                let slab =
                    self.exact_material(&materials, |ingredient| ingredient == Ingredient::CarvableSlab)?;
                (chiseled_masonry(slab)?, 1)
            }
            CELLS
                if materials[4] == Some(Ingredient::ColorDye)
                    && matches!(
                        materials[0],
                        Some(Ingredient::Glass | Ingredient::GlassPane | Ingredient::Terracotta)
                    )
                    && [1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == materials[0]) =>
            {
                let dye = self.backpack[self.grid[4]?.source]?;
                let name = ITEMS.get(usize::from(dye.item))?.name;
                let (_, glass, pane, terracotta, _) = DYE_COLORS
                    .iter()
                    .find(|&&(candidate, _, _, _, _)| candidate == name)?;
                (
                    match materials[0]? {
                        Ingredient::Glass => *glass,
                        Ingredient::GlassPane => *pane,
                        Ingredient::Terracotta => *terracotta,
                        _ => return None,
                    },
                    8,
                )
            }
            CELLS
                if materials
                    .iter()
                    .filter(|&&kind| kind == Some(Ingredient::Sand))
                    .count()
                    == 4
                    && materials
                        .iter()
                        .filter(|&&kind| kind == Some(Ingredient::Gravel))
                        .count()
                        == 4 =>
            {
                let dye_cell = materials
                    .iter()
                    .position(|&kind| kind == Some(Ingredient::ColorDye))?;
                let dye = self.backpack[self.grid[dye_cell]?.source]?;
                let name = ITEMS.get(usize::from(dye.item))?.name;
                let (_, _, _, _, powder) = DYE_COLORS
                    .iter()
                    .find(|&&(candidate, _, _, _, _)| candidate == name)?;
                (*powder, 8)
            }
            HOLLOW_RING if uniform(Cobble) => ("furnace", 1),
            HOLLOW_RING if uniform(Plank) => ("chest", 1),
            0b000_000_011 | 0b000_000_110 | 0b000_011_000 | 0b000_110_000 | 0b011_000_000 | 0b110_000_000
                if uniform(Ingredient::Stone) =>
            {
                ("stone_pressure_plate", 1)
            }
            0b000_000_011 | 0b000_000_110 | 0b000_011_000 | 0b000_110_000 | 0b011_000_000 | 0b110_000_000
                if uniform(Ingredient::PolishedBlackstone) =>
            {
                ("polished_blackstone_pressure_plate", 1)
            }
            0b000_000_011 | 0b000_000_110 | 0b000_011_000 | 0b000_110_000 | 0b011_000_000 | 0b110_000_000
                if uniform(Ingredient::Iron) =>
            {
                ("heavy_weighted_pressure_plate", 1)
            }
            0b000_000_011 | 0b000_000_110 | 0b000_011_000 | 0b000_110_000 | 0b011_000_000 | 0b110_000_000
                if uniform(Ingredient::Gold) =>
            {
                ("light_weighted_pressure_plate", 1)
            }
            m if m.count_ones() == 1 && uniform(Ingredient::Stone) => ("stone_button", 1),
            m if m.count_ones() == 1 && uniform(Ingredient::PolishedBlackstone) => {
                ("polished_blackstone_button", 1)
            }
            // A 2×2 diagonal, at any offset and in either mirrored orientation.
            0b000_010_001 | 0b000_100_010 | 0b010_001_000 | 0b100_010_000 | 0b000_001_010 | 0b000_010_100
            | 0b001_010_000 | 0b010_100_000
                if uniform(Iron) =>
            {
                ("shears", 1)
            }
            MINECART_TOP | MINECART_BOTTOM if uniform(Iron) => ("minecart", 1),
            HOLLOW_RING
                if materials[1] == Some(Ingredient::WoodenSlab)
                    && materials[7] == Some(Ingredient::WoodenSlab)
                    && [0, 2, 3, 5, 6, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Plank)) =>
            {
                ("barrel", 1)
            }
            CAULDRON_U if uniform(Ingredient::WoodenSlab) => ("composter", 1),
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top] == Some(Ingredient::String)
                        && materials[top + 1] == Some(Ingredient::String)
                        && materials[top + 3] == Some(Plank)
                        && materials[top + 4] == Some(Plank)
                } =>
            {
                ("loom", 1)
            }
            CAULDRON_U if uniform(Iron) => ("cauldron", 1),
            0b101_101_111
                if materials[1] == Some(Ingredient::String)
                    && [0, 2, 3, 5, 6, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::Bamboo)) =>
            {
                ("scaffolding", 6)
            }
            HOPPER_V
                if materials[4] == Some(Ingredient::Chest)
                    && [0, 2, 3, 5, 7]
                        .into_iter()
                        .all(|index| materials[index] == Some(Iron)) =>
            {
                ("hopper", 1)
            }
            CELLS
                if materials[4] == Some(Redstone)
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .iter()
                        .all(|&index| materials[index] == Some(Plank)) =>
            {
                ("note_block", 1)
            }
            HOLLOW_RING | CELLS
                if materials[7] == Some(Redstone)
                    && matches!(materials[4], None | Some(Ingredient::Bow))
                    && [0, 1, 2, 3, 5, 6, 8]
                        .iter()
                        .all(|&index| materials[index] == Some(Cobble)) =>
            {
                (
                    if materials[4].is_some() {
                        "dispenser"
                    } else {
                        "dropper"
                    },
                    1,
                )
            }
            LADDER_H if uniform(Stick) => ("ladder", 3),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::CutCopper) => {
                let name =
                    self.exact_material(&materials, |ingredient| ingredient == Ingredient::CutCopper)?;
                (cut_copper_shapes(name)?.0, 6)
            }
            FISHING_ROD_RIGHT | FISHING_ROD_LEFT
                if {
                    let (sticks, strings) = if mask == FISHING_ROD_RIGHT {
                        ([2, 4, 6], [5, 8])
                    } else {
                        ([0, 4, 8], [3, 6])
                    };
                    sticks.into_iter().all(|index| materials[index] == Some(Stick))
                        && strings
                            .into_iter()
                            .all(|index| materials[index] == Some(Ingredient::String))
                } =>
            {
                ("fishing_rod", 1)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::TuffMasonry) => {
                let name = self.exact_material(&materials, |item| item == Ingredient::TuffMasonry)?;
                (
                    match name {
                        "tuff" => "tuff_stairs",
                        "polished_tuff" => "polished_tuff_stairs",
                        "tuff_bricks" => "tuff_brick_stairs",
                        _ => return None,
                    },
                    4,
                )
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::OrdinaryQuartzMasonry) => {
                // Older clients expose the alternatives as independent recipes.
                self.exact_material(&materials, |ingredient| {
                    ingredient == Ingredient::OrdinaryQuartzMasonry
                })?;
                ("quartz_stairs", 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::Prismarine) => ("prismarine_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::PrismarineBricks) => {
                ("prismarine_brick_stairs", 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::DarkPrismarine) => {
                ("dark_prismarine_stairs", 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::SmoothQuartz) => ("smooth_quartz_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Plank) => {
                (self.wooden_output(&materials, WoodenRecipe::Stairs)?, 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::MossyCobble) => ("mossy_cobblestone_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Cobble) => ("cobblestone_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::Granite) => ("granite_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::Diorite) => ("diorite_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::Andesite) => ("andesite_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::MossyStoneBricks) => {
                ("mossy_stone_brick_stairs", 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::NetherBricks) => ("nether_brick_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::RedNetherBricks) => {
                ("red_nether_brick_stairs", 4)
            }
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::Sandstone) => ("sandstone_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::RedSandstone) => ("red_sandstone_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::BrickBlock) => ("brick_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::ResinBricks) => ("resin_brick_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::StoneBricks) => ("stone_brick_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::Stone) => ("stone_stairs", 4),
            STAIRS_LEFT | STAIRS_RIGHT if uniform(Ingredient::CutCopper) => {
                let name =
                    self.exact_material(&materials, |ingredient| ingredient == Ingredient::CutCopper)?;
                (cut_copper_shapes(name)?.1, 4)
            }
            BREWING_TOP | BREWING_BOTTOM
                if {
                    let top = if mask == BREWING_TOP { 0 } else { 3 };
                    materials[top + 1] == Some(Iron)
                        && materials[top + 3..top + 6]
                            .iter()
                            .all(|&part| part == Some(Ingredient::Stone))
                } =>
            {
                ("stonecutter", 1)
            }
            GRINDSTONE_TOP | GRINDSTONE_BOTTOM
                if {
                    let top = if mask == GRINDSTONE_TOP { 0 } else { 3 };
                    materials[top..top + 3] == [Some(Stick), Some(Ingredient::StoneSlab), Some(Stick)]
                        && materials[top + 3] == Some(Plank)
                        && materials[top + 5] == Some(Plank)
                } =>
            {
                ("grindstone", 1)
            }
            CELLS
                if materials[..3] == [Some(Plank); 3]
                    && materials[3..6] == [Some(Ingredient::Book); 3]
                    && materials[6..] == [Some(Plank); 3] =>
            {
                ("bookshelf", 1)
            }
            CELLS
                if materials[..3] == [Some(Plank); 3]
                    && materials[3..6] == [Some(Ingredient::WoodenSlab); 3]
                    && materials[6..] == [Some(Plank); 3] =>
            {
                let output = item_by_name("chiseled_bookshelf")?;
                if morecore_data::remap::item_substituted(self.version, output) {
                    return None;
                }
                ("chiseled_bookshelf", 1)
            }
            0b010_010_111
                if materials[..3] == [Some(Ingredient::WoodenSlab); 3]
                    && materials[4] == Some(Ingredient::Bookshelf)
                    && materials[7] == Some(Ingredient::WoodenSlab) =>
            {
                ("lectern", 1)
            }
            0b111_010_111
                if materials[..3] == [Some(Ingredient::IronBlock); 3]
                    && materials[4] == Some(Iron)
                    && materials[6..] == [Some(Iron); 3] =>
            {
                ("anvil", 1)
            }
            0b111_111_010
                if materials[1] == Some(Ingredient::Book)
                    && materials[3..6]
                        == [
                            Some(Ingredient::Diamond),
                            Some(Ingredient::Obsidian),
                            Some(Ingredient::Diamond),
                        ]
                    && materials[6..] == [Some(Ingredient::Obsidian); 3] =>
            {
                ("enchanting_table", 1)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Plank) => {
                (self.wooden_output(&materials, WoodenRecipe::Slab)?, 6)
            }
            CELLS
                if materials[..3] == [Some(Ingredient::Glass); 3]
                    && materials[3..6] == [Some(Ingredient::Quartz); 3]
                    && materials[6..] == [Some(Ingredient::WoodenSlab); 3] =>
            {
                ("daylight_detector", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Stone) =>
            {
                ("stone_bricks", 4)
            }
            m if m.count_ones() == 2
                && materials.contains(&Some(Cobble))
                && materials.contains(&Some(Ingredient::MossSource)) =>
            {
                ("mossy_cobblestone", 1)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::TuffMasonry) => {
                let name = self.exact_material(&materials, |item| item == Ingredient::TuffMasonry)?;
                (
                    match name {
                        "tuff" => "tuff_wall",
                        "polished_tuff" => "polished_tuff_wall",
                        "tuff_bricks" => "tuff_brick_wall",
                        _ => return None,
                    },
                    6,
                )
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::MossyCobble) => {
                ("mossy_cobblestone_wall", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::MossyCobble) => {
                ("mossy_cobblestone_slab", 6)
            }
            m if m.count_ones() == 2
                && materials.contains(&Some(Ingredient::StoneBricks))
                && materials.contains(&Some(Ingredient::MossSource)) =>
            {
                ("mossy_stone_bricks", 1)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::MossyStoneBricks) => {
                ("mossy_stone_brick_wall", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::MossyStoneBricks) => {
                ("mossy_stone_brick_slab", 6)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::NetherBricks) => {
                ("nether_brick_wall", 6)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::RedNetherBricks) => {
                ("red_nether_brick_wall", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::NetherBricks) => {
                ("nether_brick_slab", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::RedNetherBricks) => {
                ("red_nether_brick_slab", 6)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::Sandstone) => ("sandstone_wall", 6),
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::RedSandstone) => {
                ("red_sandstone_wall", 6)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::BrickBlock) => ("brick_wall", 6),
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::ResinBricks) => ("resin_brick_wall", 6),
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::StoneBricks) => ("stone_brick_wall", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::OrdinaryQuartzMasonry) => {
                self.exact_material(&materials, |ingredient| {
                    ingredient == Ingredient::OrdinaryQuartzMasonry
                })?;
                ("quartz_slab", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::SmoothQuartz) => {
                ("smooth_quartz_slab", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::SnowBlock) => ("snow", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::BrickBlock) => ("brick_slab", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::ResinBricks) => ("resin_brick_slab", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::StoneBricks) => ("stone_brick_slab", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::Stone) => ("stone_slab", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::SmoothStone) => ("smooth_stone_slab", 6),
            0b111_111_010
                if materials[4] == Some(Ingredient::Quartz)
                    && [1, 3, 5]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::RedstoneTorch))
                    && materials[6..].iter().all(|&part| part == Some(Ingredient::Stone)) =>
            {
                ("comparator", 1)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::Sandstone) => ("sandstone_slab", 6),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::RedSandstone) => {
                ("red_sandstone_slab", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::SmoothSandstone) => {
                ("smooth_sandstone_slab", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::SmoothRedSandstone) => {
                ("smooth_red_sandstone_slab", 6)
            }
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::SugarCane) => ("paper", 3),
            ROW_TOP | ROW_MIDDLE | ROW_BOTTOM if uniform(Ingredient::Wheat) => ("bread", 1),
            SIGN_SHAPE
                if materials[7] == Some(Stick)
                    && materials[..6].iter().all(|&material| material == Some(Plank)) =>
            {
                (self.wooden_output(&materials, WoodenRecipe::Sign)?, 3)
            }
            BOAT_TOP | BOAT_BOTTOM if uniform(Plank) => {
                (self.wooden_output(&materials, WoodenRecipe::Boat)?, 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Granite) =>
            {
                ("polished_granite", 4)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Diorite) =>
            {
                ("polished_diorite", 4)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Andesite) =>
            {
                ("polished_andesite", 4)
            }
            DOOR_LEFT | DOOR_RIGHT if uniform(Iron) => ("iron_door", 3),
            DOOR_LEFT | DOOR_RIGHT if uniform(Ingredient::Copper) => ("copper_door", 3),
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Iron) =>
            {
                ("iron_trapdoor", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Copper) =>
            {
                ("copper_trapdoor", 1)
            }
            DOOR_LEFT | DOOR_RIGHT if !uniform(Plank) => {
                let left = if mask == DOOR_LEFT { 0 } else { 1 };
                if ![left + 3, left + 4, left + 6, left + 7]
                    .into_iter()
                    .all(|index| materials[index] == Some(Plank))
                {
                    return None;
                }
                (
                    match materials[left..left + 2] {
                        [Some(Iron), Some(Iron)] => "smithing_table",
                        [Some(Ingredient::Flint), Some(Ingredient::Flint)] => "fletching_table",
                        [Some(Ingredient::Paper), Some(Ingredient::Paper)] => "cartography_table",
                        _ => return None,
                    },
                    1,
                )
            }
            DOOR_LEFT | DOOR_RIGHT if uniform(Plank) => {
                (self.wooden_output(&materials, WoodenRecipe::Door)?, 3)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Plank) => {
                (self.wooden_output(&materials, WoodenRecipe::Trapdoor)?, 2)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top..top + 6] == [Plank, Stick, Plank, Plank, Stick, Plank].map(Some)
                } =>
            {
                (self.wooden_output(&materials, WoodenRecipe::Fence)?, 3)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top..top + 6] == [Stick, Plank, Stick, Stick, Plank, Stick].map(Some)
                } =>
            {
                (self.wooden_output(&materials, WoodenRecipe::Gate)?, 1)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Iron) => ("iron_bars", 16),
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::StainedGlass) => {
                let name =
                    self.exact_material(&materials, |ingredient| ingredient == Ingredient::StainedGlass)?;
                let (_, _, pane, _, _) = DYE_COLORS.iter().find(|&&(_, glass, _, _, _)| glass == name)?;
                (*pane, 16)
            }
            IRON_BARS_UPPER | IRON_BARS_LOWER if uniform(Ingredient::Glass) => ("glass_pane", 16),
            IRON_BARS_UPPER | IRON_BARS_LOWER
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top..top + REPEATER.len()] == REPEATER.map(Some)
                } =>
            {
                ("repeater", 1)
            }
            BREWING_TOP | BREWING_BOTTOM
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top] == Some(Ingredient::BlazeRod)
                        && materials[top + 2..top + 5]
                            .iter()
                            .all(|m| matches!(m, Some(Cobble | Ingredient::BrewingStone)))
                } =>
            {
                ("brewing_stand", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Snowball) =>
            {
                ("snow_block", 1)
            }
            BUCKET_UPPER | BUCKET_LOWER if uniform(Ingredient::Brick) => ("flower_pot", 1),
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::MagmaCream) =>
            {
                ("magma_block", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Brick) =>
            {
                ("bricks", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::AmethystShard) =>
            {
                ("amethyst_block", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::Honeycomb) =>
            {
                ("honeycomb_block", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::ResinBrick) =>
            {
                ("resin_bricks", 1)
            }
            BUCKET_UPPER | BUCKET_LOWER if uniform(Ingredient::Glass) => ("glass_bottle", 3),
            BUCKET_UPPER | BUCKET_LOWER if uniform(Iron) => ("bucket", 1),
            BUCKET_UPPER | BUCKET_LOWER if uniform(Plank) => ("bowl", 4),
            COPPER_GRATE_SHAPE if uniform(Ingredient::CopperBlock) || uniform(Ingredient::CuttableCopper) => {
                let name = self.exact_material(&materials, full_copper)?;
                (full_copper_forms(name)?[2], 4)
            }
            CLOCK_OR_COMPASS_CROSS
                if materials[4] == Some(Ingredient::Glass)
                    && [1, 3, 5, 7]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::AmethystShard)) =>
            {
                ("tinted_glass", 2)
            }
            CLOCK_OR_COMPASS_CROSS
                if materials[4] == Some(Ingredient::BlazeRod)
                    && materials[7] == Some(Redstone)
                    && [1, 3, 5]
                        .into_iter()
                        .all(|index| materials[index].is_some_and(full_copper)) =>
            {
                let name = self.exact_material(&materials, full_copper)?;
                (full_copper_forms(name)?[1], 4)
            }
            CLOCK_OR_COMPASS_CROSS if materials[4] == Some(Redstone) => {
                let metal = materials[1]?;
                if ![3, 5, 7].into_iter().all(|index| materials[index] == Some(metal)) {
                    return None;
                }
                (
                    match metal {
                        Iron => "compass",
                        Ingredient::Gold => "clock",
                        _ => return None,
                    },
                    1,
                )
            }
            BOW_RIGHT | BOW_LEFT
                if [1, if mask == BOW_RIGHT { 3 } else { 5 }, 7]
                    .into_iter()
                    .all(|cell| materials[cell] == Some(Stick))
                    && (if mask == BOW_RIGHT { [2, 5, 8] } else { [0, 3, 6] })
                        .into_iter()
                        .all(|cell| materials[cell] == Some(Ingredient::String)) =>
            {
                ("bow", 1)
            }
            HELMET_TOP | HELMET_BOTTOM if uniform(Iron) => ("iron_helmet", 1),
            CHESTPLATE_MASK if uniform(Iron) => ("iron_chestplate", 1),
            LEGGINGS_MASK if uniform(Iron) => ("iron_leggings", 1),
            BOOTS_TOP | BOOTS_BOTTOM if uniform(Iron) => ("iron_boots", 1),
            SHIELD_OR_CROSSBOW_FRAME
                if materials[1] == Some(Iron)
                    && [0, 2, 3, 4, 5, 7]
                        .into_iter()
                        .all(|cell| materials[cell] == Some(Plank)) =>
            {
                ("shield", 1)
            }
            SHIELD_OR_CROSSBOW_FRAME
                if [0, 2, 7].into_iter().all(|cell| materials[cell] == Some(Stick))
                    && [3, 5]
                        .into_iter()
                        .all(|cell| materials[cell] == Some(Ingredient::String))
                    && materials[1] == Some(Iron)
                    && materials[4] == Some(Ingredient::TripwireHook) =>
            {
                ("crossbow", 1)
            }
            TRIPWIRE_COLUMN | TRIPWIRE_MIDDLE | TRIPWIRE_RIGHT
                if {
                    let top = mask.trailing_zeros() as usize;
                    materials[top] == Some(Ingredient::Flint)
                        && materials[top + 3] == Some(Stick)
                        && materials[top + 6] == Some(Ingredient::Feather)
                } =>
            {
                ("arrow", 4)
            }
            TRIPWIRE_COLUMN | TRIPWIRE_MIDDLE | TRIPWIRE_RIGHT if uniform(Ingredient::Copper) => {
                ("lightning_rod", 1)
            }
            TRIPWIRE_COLUMN | TRIPWIRE_MIDDLE | TRIPWIRE_RIGHT
                if {
                    let top = mask.trailing_zeros() as usize;
                    [materials[top], materials[top + 3], materials[top + 6]]
                        == [
                            Some(Ingredient::IronNugget),
                            Some(Iron),
                            Some(Ingredient::IronNugget),
                        ]
                } =>
            {
                ("iron_chain", 1)
            }
            TRIPWIRE_COLUMN | TRIPWIRE_MIDDLE | TRIPWIRE_RIGHT
                if {
                    let top = mask.trailing_zeros() as usize;
                    [materials[top], materials[top + 3], materials[top + 6]]
                        == [Some(Iron), Some(Stick), Some(Plank)]
                } =>
            {
                ("tripwire_hook", 2)
            }
            m if m.count_ones() == 2 && materials.contains(&Some(Ingredient::Minecart)) => {
                if materials.contains(&Some(Ingredient::Chest)) {
                    ("chest_minecart", 1)
                } else if materials.contains(&Some(Ingredient::Hopper)) {
                    ("hopper_minecart", 1)
                } else if materials.contains(&Some(Ingredient::Furnace)) {
                    ("furnace_minecart", 1)
                } else if materials.contains(&Some(Ingredient::Tnt)) {
                    ("tnt_minecart", 1)
                } else {
                    return None;
                }
            }
            m if m.count_ones() == 2
                && materials.contains(&Some(Ingredient::Chest))
                && materials.contains(&Some(Ingredient::TripwireHook)) =>
            {
                ("trapped_chest", 1)
            }
            CELLS if materials == PISTON.map(Some) => ("piston", 1),
            CELLS
                if [0, 1, 2, 6, 7, 8]
                    .into_iter()
                    .all(|index| materials[index] == Some(Cobble))
                    && matches!(
                        [materials[3], materials[4], materials[5]],
                        [Some(Ingredient::Quartz), Some(Redstone), Some(Redstone)]
                            | [Some(Redstone), Some(Redstone), Some(Ingredient::Quartz)]
                    ) =>
            {
                ("observer", 1)
            }
            CAMPFIRE_MASK
                if [1, 3, 5].into_iter().all(|index| materials[index] == Some(Stick))
                    && matches!(
                        materials[4],
                        Some(Ingredient::Coal | Ingredient::Charcoal | Ingredient::SoulFireBase)
                    )
                    && (6..9).all(|index| materials[index] == Some(Ingredient::CampfireLog)) =>
            {
                (
                    if materials[4] == Some(Ingredient::SoulFireBase) {
                        "soul_campfire"
                    } else {
                        "campfire"
                    },
                    1,
                )
            }
            m if m.count_ones() == 5
                && [
                    Ingredient::Bowl,
                    Ingredient::Carrot,
                    Ingredient::BakedPotato,
                    Ingredient::CookedRabbit,
                    Ingredient::OrdinaryMushroom,
                ]
                .into_iter()
                .all(|ingredient| materials.contains(&Some(ingredient))) =>
            {
                ("rabbit_stew", 1)
            }
            // The OrdinaryMushroom class contains only the two literal
            // mushrooms. Require both distinct IDs, not two of one color.
            m if m.count_ones() == 3
                && materials.contains(&Some(Ingredient::Bowl))
                && materials
                    .iter()
                    .filter(|&&material| material == Some(Ingredient::OrdinaryMushroom))
                    .count()
                    == 2
                && self
                    .exact_material(&materials, |item| item == Ingredient::OrdinaryMushroom)
                    .is_none() =>
            {
                ("mushroom_stew", 1)
            }
            m if m.count_ones() == 1 && uniform(Ingredient::Pumpkin) => ("pumpkin_seeds", 4),
            m if m.count_ones() == 1 && uniform(Ingredient::MelonSlice) => ("melon_seeds", 1),
            m if m.count_ones() == 3
                && [Ingredient::Pumpkin, Ingredient::Egg, Ingredient::Sugar]
                    .into_iter()
                    .all(|ingredient| materials.contains(&Some(ingredient))) =>
            {
                ("pumpkin_pie", 1)
            }
            m if m.count_ones() == 3
                && materials.contains(&Some(Ingredient::SpiderEye))
                && materials.contains(&Some(Ingredient::Sugar))
                && self.exact_material(&materials, |ingredient| {
                    ingredient == Ingredient::OrdinaryMushroom
                }) == Some("brown_mushroom") =>
            {
                ("fermented_spider_eye", 1)
            }
            CELLS
                if matches!(materials[4], Some(Ingredient::Carrot | Ingredient::MelonSlice))
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::GoldNugget)) =>
            {
                if materials[4] == Some(Ingredient::MelonSlice) {
                    ("glistering_melon_slice", 1)
                } else {
                    ("golden_carrot", 1)
                }
            }
            CELLS
                if materials[4] == Some(Ingredient::Apple)
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::Gold)) =>
            {
                ("golden_apple", 1)
            }
            CELLS if uniform(Ingredient::GoldNugget) => ("gold_ingot", 1),
            CELLS if uniform(Ingredient::NetheriteIngot) => ("netherite_block", 1),
            CELLS if uniform(Ingredient::PrismarineShard) => ("prismarine_bricks", 1),
            CELLS if uniform(Ingredient::Ice) => ("packed_ice", 1),
            CELLS if uniform(Ingredient::PackedIce) => ("blue_ice", 1),
            m if m.count_ones() == 2
                && m == (0b1001 << m.trailing_zeros())
                && uniform(Ingredient::Bamboo) =>
            {
                ("stick", 1)
            }
            CELLS if uniform(Ingredient::Bamboo) => {
                let output = item_by_name("bamboo_block")?;
                if morecore_data::remap::item_substituted(self.version, output) {
                    return None;
                }
                ("bamboo_block", 1)
            }
            CELLS if uniform(Ingredient::MelonSlice) => ("melon", 1),
            CELLS if uniform(Ingredient::NetherWart) => ("nether_wart_block", 1),
            CELLS
                if materials[4] == Some(Ingredient::ColorDye)
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::PrismarineShard))
                    && self.backpack[self.grid[4]?.source]?.item == item_by_name("black_dye")? =>
            {
                ("dark_prismarine", 1)
            }
            CELLS
                if [0, 2, 6, 8]
                    .into_iter()
                    .all(|index| materials[index] == Some(Ingredient::PrismarineShard))
                    && [1, 3, 4, 5, 7]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::PrismarineCrystals)) =>
            {
                ("sea_lantern", 1)
            }
            SQUARE_TOP_LEFT | SQUARE_TOP_RIGHT | SQUARE_BOTTOM_LEFT | SQUARE_BOTTOM_RIGHT
                if uniform(Ingredient::PrismarineShard) =>
            {
                ("prismarine", 1)
            }
            m if m.count_ones() == 1 && uniform(Ingredient::NetheriteBlock) => ("netherite_ingot", 9),
            m if m.count_ones() == 8
                && materials
                    .iter()
                    .filter(|&&m| m == Some(Ingredient::NetheriteScrap))
                    .count()
                    == 4
                && materials.iter().filter(|&&m| m == Some(Ingredient::Gold)).count() == 4 =>
            {
                ("netherite_ingot", 1)
            }
            CELLS
                if matches!(materials[4], Some(Ingredient::Torch | Ingredient::SoulTorch))
                    && [0, 1, 2, 3, 5, 6, 7, 8]
                        .into_iter()
                        .all(|index| materials[index] == Some(Ingredient::IronNugget)) =>
            {
                (
                    if materials[4] == Some(Ingredient::Torch) {
                        "lantern"
                    } else {
                        "soul_lantern"
                    },
                    1,
                )
            }
            CELLS if uniform(Ingredient::IronNugget) => ("iron_ingot", 1),
            CELLS if uniform(Ingredient::Iron) => ("iron_block", 1),
            CELLS if uniform(Ingredient::Diamond) => ("diamond_block", 1),
            CELLS if uniform(Ingredient::Emerald) => ("emerald_block", 1),
            CELLS if uniform(Ingredient::Lapis) => ("lapis_block", 1),
            CELLS if uniform(Ingredient::Gold) => ("gold_block", 1),
            CELLS if uniform(Ingredient::Copper) => ("copper_block", 1),
            CELLS if uniform(Ingredient::RawIron) => ("raw_iron_block", 1),
            CELLS if uniform(Ingredient::RawGold) => ("raw_gold_block", 1),
            CELLS if uniform(Ingredient::RawCopper) => ("raw_copper_block", 1),
            CELLS if uniform(Ingredient::Wheat) => ("hay_block", 1),
            CELLS if uniform(Ingredient::Coal) => ("coal_block", 1),
            CELLS if uniform(Ingredient::BoneMeal) => ("bone_block", 1),
            CELLS if uniform(Redstone) => ("redstone_block", 1),
            CELLS if uniform(Ingredient::DriedKelp) => ("dried_kelp_block", 1),
            CELLS if uniform(Ingredient::SlimeBall) => ("slime_block", 1),
            m if m.count_ones() == 2
                && materials.contains(&Some(Ingredient::ItemFrame))
                && materials.contains(&Some(Ingredient::GlowInkSac)) =>
            {
                let output = item_by_name("glow_item_frame")?;
                if morecore_data::remap::item_substituted(self.version, output) {
                    return None;
                }
                ("glow_item_frame", 1)
            }
            m if m.count_ones() == 1 && uniform(Ingredient::Gold) => ("gold_nugget", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::Iron) => ("iron_nugget", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::BoneBlock) => ("bone_meal", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::RedstoneBlock) => ("redstone", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::SlimeBlock) => ("slime_ball", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::DriedKelpBlock) => ("dried_kelp", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::DiamondBlock) => ("diamond", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::EmeraldBlock) => ("emerald", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::LapisBlock) => ("lapis_lazuli", 9),
            m if (2..=4).contains(&m.count_ones()) && uniform(Ingredient::ColorDye) => {
                dye_blend(self.grid.iter().flatten().filter_map(|cell| {
                    let input = self.backpack[cell.source]?;
                    Some(ITEMS.get(usize::from(input.item))?.name)
                }))?
            }
            m if m.count_ones() == 1
                && materials.iter().any(|item| {
                    matches!(
                        item,
                        Some(Ingredient::Lapis | Ingredient::CocoaBeans | Ingredient::PrimaryDyeSource)
                    )
                }) =>
            {
                let name = self.exact_material(&materials, |item| {
                    matches!(
                        item,
                        Ingredient::Lapis | Ingredient::CocoaBeans | Ingredient::PrimaryDyeSource
                    )
                })?;
                primary_dye(name)?
            }
            m if m.count_ones() == 1 && uniform(Ingredient::IronBlock) => ("iron_ingot", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::GoldBlock) => ("gold_ingot", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::CopperBlock) => ("copper_ingot", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::RawIronBlock) => ("raw_iron", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::RawGoldBlock) => ("raw_gold", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::RawCopperBlock) => ("raw_copper", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::HayBale) => ("wheat", 9),
            m if m.count_ones() == 1 && uniform(Ingredient::CoalBlock) => ("coal", 9),
            _ => (stone_tool_recipe(mask, &materials)?, 1),
        };
        Some(ItemStack::new(item_by_name(output)?, count))
    }

    fn source_visible(&self, source: usize) -> Option<ItemStack> {
        let stack = self.backpack[source]?;
        let lifted = self
            .cursor
            .map_or(0, |(slot, count)| if slot == source { count } else { 0 });
        let staged: i32 = self
            .grid
            .iter()
            .flatten()
            .filter(|cell| cell.source == source)
            .map(|cell| cell.count)
            .sum();
        let hidden_output = self
            .output_home
            .map_or(0, |(home, count)| if source == home { count } else { 0 });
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
        for (slot, &cell) in slots[1..FIRST_BACKPACK].iter_mut().zip(&self.grid) {
            *slot = cell.and_then(|cell| {
                self.backpack[cell.source].map(|stack| ItemStack::new(stack.item, cell.count))
            });
        }
        let cursor = self
            .cursor
            .or(self.output_home)
            .and_then(|(source, count)| self.backpack[source].map(|stack| ItemStack::new(stack.item, count)));
        (slots, cursor)
    }

    /// Lift or return a trusted ingredient stack in its ordinary source slot.
    /// In the grid, left-click moves a whole stack; right-click places one or
    /// lifts half (rounding up). A cell never merges different source slots.
    pub(super) fn pickup(&mut self, slot: i16, button: i8) -> bool {
        if self.output_home.is_some() {
            return false;
        }
        let Ok(slot) = usize::try_from(slot) else {
            return false;
        };
        match (slot, button) {
            (1..=GRID, 0 | 1) => {
                let cell = &mut self.grid[slot - 1];
                if let Some((source, held)) = self.cursor {
                    if cell.is_some_and(|existing| existing.source != source) {
                        return false;
                    }
                    let Some(backing) = self.backpack[source] else {
                        return false;
                    };
                    let Some(item) = ITEMS.get(usize::from(backing.item)) else {
                        return false;
                    };
                    let count = cell.map_or(0, |existing| existing.count);
                    let moved = (if button == 1 { 1 } else { held }).min(i32::from(item.max_stack) - count);
                    if moved <= 0 {
                        return false;
                    }
                    *cell = Some(IngredientCell {
                        source,
                        count: count + moved,
                    });
                    self.cursor = (held > moved).then_some((source, held - moved));
                } else {
                    let Some(existing) = *cell else {
                        return false;
                    };
                    let moved = if button == 1 {
                        (existing.count + 1) / 2
                    } else {
                        existing.count
                    };
                    let remaining = existing.count - moved;
                    *cell = (remaining > 0).then_some(IngredientCell {
                        count: remaining,
                        ..existing
                    });
                    self.cursor = Some((existing.source, moved));
                }
            }
            (FIRST_BACKPACK..=45, 0 | 1) => {
                let source = slot - FIRST_BACKPACK;
                if let Some((home, held)) = self.cursor {
                    if home != source {
                        return false;
                    }
                    self.cursor = (button == 1 && held > 1).then_some((home, held - 1));
                } else {
                    let Some(stack) = self.source_visible(source) else {
                        return false;
                    };
                    if Ingredient::from_item(stack.item).is_none() {
                        return false;
                    }
                    let lifted = if button == 1 {
                        stack.count - stack.count / 2
                    } else {
                        stack.count
                    };
                    self.cursor = Some((source, lifted));
                }
            }
            _ => return false,
        }
        true
    }

    /// Quick-move one grid cell back into its exact original backpack source,
    /// not into an unrelated stack. The projection still owns nothing.
    pub(super) fn shift_return_grid(&mut self, slot: i16) -> bool {
        if self.cursor.is_some() || self.output_home.is_some() || !(1..=GRID as i16).contains(&slot) {
            return false;
        }
        self.grid[slot as usize - 1].take().is_some()
    }

    /// Quick-move an attested backpack stack into the grid's first matching
    /// cell, or its first empty cell. Cross-source merges are not projected.
    pub(super) fn shift_stage_grid(&mut self, slot: i16) -> bool {
        if self.cursor.is_some()
            || self.output_home.is_some()
            || !(FIRST_BACKPACK as i16..=45).contains(&slot)
        {
            return false;
        }
        let source = slot as usize - FIRST_BACKPACK;
        let Some(stack) = self.source_visible(source) else {
            return false;
        };
        if Ingredient::from_item(stack.item).is_none() {
            return false;
        }
        if let Some(cell) = self.grid.iter_mut().flatten().find(|cell| cell.source == source) {
            // Both the staged units and the visible units already belong to
            // this one canonical stack, so their sum cannot overfill a cell.
            cell.count += stack.count;
        } else if let Some(cell) = self.grid.iter_mut().find(|cell| cell.is_none()) {
            *cell = Some(IngredientCell {
                source,
                count: stack.count,
            });
        } else {
            return false;
        }
        true
    }

    /// Native number-key movement between a grid cell and its numbered
    /// origin. Two visible portions can swap only when they share that origin.
    pub(super) fn hotbar_grid(&mut self, slot: i16, key: i8) -> bool {
        if self.cursor.is_some()
            || self.output_home.is_some()
            || !(1..=GRID as i16).contains(&slot)
            || !(0..=8).contains(&key)
        {
            return false;
        }
        let source = 27 + key as usize;
        let grid = slot as usize - 1;
        let visible = self.source_visible(source);
        match (self.grid[grid], visible) {
            (None, Some(stack)) if Ingredient::from_item(stack.item).is_some() => {
                self.grid[grid] = Some(IngredientCell {
                    source,
                    count: stack.count,
                });
            }
            (Some(cell), None) if cell.source == source => self.grid[grid] = None,
            (Some(cell), Some(stack)) if cell.source == source => {
                self.grid[grid] = Some(IngredientCell {
                    source,
                    count: stack.count,
                });
            }
            _ => return false,
        }
        true
    }

    /// Pay one unit per known occupied cell, never the entire staged stack.
    /// The caller works on a disposable projection, not real inventory.
    fn consume_one(&self, backpack: &mut Backpack) -> Option<()> {
        for cell in self.grid.iter().flatten() {
            let item = backpack[cell.source]?;
            if item.item != self.backpack[cell.source]?.item {
                return None;
            }
            backpack[cell.source] = (item.count > 1).then_some(ItemStack::new(item.item, item.count - 1));
        }
        Some(())
    }

    /// Insert a whole output, merging into eligible stacks before allocating a
    /// free slot, in reverse InventoryMenu order. Never publish partial edits.
    fn append_shift_result(backpack: &mut Backpack, result: ItemStack, limit: i32) -> bool {
        let mut remaining = result.count;
        for stack in backpack.iter_mut().rev().flatten() {
            if stack.item == result.item {
                let added = remaining.min((limit - stack.count).max(0));
                stack.count += added;
                remaining -= added;
                if remaining == 0 {
                    return true;
                }
            }
        }
        if let Some(slot) = backpack.iter_mut().rev().find(|slot| slot.is_none()) {
            *slot = Some(ItemStack::new(result.item, remaining));
            return true;
        }
        false
    }

    /// The caller compares the exact original authoritative backpack before
    /// adopting this plan. No-space and partial recipes never consume anything.
    pub(super) fn craft_plan(&self, to_cursor: bool) -> Option<WorkbenchEdit> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let result = self.result()?;
        let limit = i32::from(ITEMS.get(usize::from(result.item))?.max_stack);
        if !(1..=limit).contains(&result.count) {
            return None;
        }
        if to_cursor {
            let mut next = self.backpack;
            self.consume_one(&mut next)?;
            let home = next
                .iter()
                .rposition(|slot| {
                    slot.is_some_and(|stack| stack.item == result.item && stack.count <= limit - result.count)
                })
                .or_else(|| next.iter().rposition(Option::is_none))?;
            let count = next[home].map_or(0, |stack| stack.count) + result.count;
            next[home] = Some(ItemStack::new(result.item, count));
            return Some(WorkbenchEdit {
                backpack: next,
                output_home: Some((home, result.count)),
                crafts_paid: 1,
                grid_drop: None,
                ingredient_cursor: None,
            });
        }

        // Every staged cell must have another ingredient. Take only complete
        // recipes; keep the last successful projection if the next won't fit.
        let iterations = self
            .grid
            .iter()
            .flatten()
            .map(|cell| cell.count)
            .min()?
            .min(MAX_SHIFT_CRAFTS);
        let mut next = self.backpack;
        let mut crafted = 0;
        for _ in 0..iterations {
            let mut candidate = next;
            self.consume_one(&mut candidate)?;
            if !Self::append_shift_result(&mut candidate, result, limit) {
                break;
            }
            next = candidate;
            crafted += 1;
        }
        (crafted > 0).then_some(WorkbenchEdit {
            backpack: next,
            output_home: None,
            crafts_paid: crafted,
            grid_drop: None,
            ingredient_cursor: None,
        })
    }

    /// One numbered-hotbar pickup from the derived result. This window
    /// does not project the offhand and cannot swap into an occupied endpoint.
    pub(super) fn craft_into_hotbar(&self, key: i8) -> Option<WorkbenchEdit> {
        if self.cursor.is_some() || self.output_home.is_some() || !(0..=8).contains(&key) {
            return None;
        }
        let target = 27 + usize::try_from(key).ok()?;
        if self.backpack[target].is_some() {
            return None;
        }
        let result = self.result()?;
        let limit = i32::from(ITEMS.get(usize::from(result.item))?.max_stack);
        if !(1..=limit).contains(&result.count) {
            return None;
        }
        let mut next = self.backpack;
        self.consume_one(&mut next)?;
        next[target] = Some(result);
        Some(WorkbenchEdit {
            backpack: next,
            output_home: None,
            crafts_paid: 1,
            grid_drop: None,
            ingredient_cursor: None,
        })
    }

    pub(super) fn has_output_cursor(&self) -> bool {
        self.output_home.is_some()
    }

    /// Place up to capacity with left click, or one with right click.
    /// Any still-held output stays in its authoritative home.
    pub(super) fn place_output_plan(&self, slot: i16, single: bool) -> Option<WorkbenchEdit> {
        let (home, held) = self.output_home?;
        let target = usize::try_from(slot).ok()?.checked_sub(FIRST_BACKPACK)?;
        let mut next = self.backpack;
        let home_stack = next[home]?;
        let wanted = if single { 1 } else { held };
        let mut count = wanted;
        if target != home {
            let limit = i32::from(ITEMS.get(usize::from(home_stack.item))?.max_stack);
            let added = match *next.get(target)? {
                None => count,
                Some(stack) if stack.item == home_stack.item && stack.count < limit => {
                    count = wanted.min(limit - stack.count);
                    stack.count + count
                }
                Some(stack)
                    if !single
                        && stack.item != home_stack.item
                        && held == home_stack.count
                        && !self
                            .grid
                            .iter()
                            .flatten()
                            .any(|cell| cell.source == target || cell.source == home) =>
                {
                    // A distinct occupied stack can become the cursor only
                    // when the original escrow slot needs no shared backing.
                    next.swap(home, target);
                    return Some(WorkbenchEdit {
                        backpack: next,
                        output_home: Some((home, stack.count)),
                        crafts_paid: 0,
                        grid_drop: None,
                        ingredient_cursor: None,
                    });
                }
                Some(_) => return None,
            };
            let remaining = home_stack.count - count;
            next[home] = (remaining > 0).then_some(ItemStack::new(home_stack.item, remaining));
            next[target] = Some(ItemStack::new(home_stack.item, added));
        }
        Some(WorkbenchEdit {
            backpack: next,
            output_home: (count < held).then_some((home, held - count)),
            crafts_paid: 0,
            grid_drop: None,
            ingredient_cursor: None,
        })
    }

    /// Debit only the visible ordinary backpack portion. The canonical
    /// stack may also back grid cells, whose reservations stay untouched.
    pub(super) fn throw_backpack_plan(&self, slot: i16, all: bool) -> Option<(ItemStack, WorkbenchEdit)> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let index = usize::try_from(slot).ok()?.checked_sub(FIRST_BACKPACK)?;
        let source = self.backpack.get(index).copied().flatten()?;
        let visible = self.source_visible(index)?;
        let count = if all { visible.count } else { 1 };
        let mut next = self.backpack;
        next[index] = (source.count > count).then_some(ItemStack::new(source.item, source.count - count));
        Some((
            ItemStack::new(source.item, count),
            WorkbenchEdit {
                backpack: next,
                output_home: None,
                crafts_paid: 0,
                grid_drop: None,
                ingredient_cursor: None,
            },
        ))
    }

    /// One/all units of an attested, escrow-backed ingredient. Other cells
    /// retain their reservations even when they share this same backing slot.
    pub(super) fn throw_grid_plan(&self, slot: i16, all: bool) -> Option<(ItemStack, WorkbenchEdit)> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let index = usize::try_from(slot).ok()?.checked_sub(1)?;
        let cell = self.grid.get(index).copied().flatten()?;
        let source = self.backpack[cell.source]?;
        let count = if all { cell.count } else { 1 };
        if !(1..=source.count).contains(&count) {
            return None;
        }
        let mut next = self.backpack;
        next[cell.source] =
            (source.count > count).then_some(ItemStack::new(source.item, source.count - count));
        Some((
            ItemStack::new(source.item, count),
            WorkbenchEdit {
                backpack: next,
                output_home: None,
                crafts_paid: 0,
                grid_drop: Some((index, count)),
                ingredient_cursor: None,
            },
        ))
    }

    /// One exact recipe paid directly into a ground result rather than the
    /// inventory. The caller must preflight release before adopting this plan.
    pub(super) fn throw_result_plan(&self) -> Option<(ItemStack, WorkbenchEdit)> {
        if self.cursor.is_some() || self.output_home.is_some() {
            return None;
        }
        let result = self.result()?;
        let limit = i32::from(ITEMS.get(usize::from(result.item))?.max_stack);
        if !(1..=limit).contains(&result.count) {
            return None;
        }
        let mut next = self.backpack;
        self.consume_one(&mut next)?;
        Some((
            result,
            WorkbenchEdit {
                backpack: next,
                output_home: None,
                crafts_paid: 1,
                grid_drop: None,
                ingredient_cursor: None,
            },
        ))
    }

    pub(super) fn drop_cursor_plan(&self, all: bool) -> Option<(ItemStack, WorkbenchEdit)> {
        if self.output_home.is_some() {
            return self.drop_output_plan(all);
        }
        let (home, held) = self.cursor?;
        let source = self.backpack[home]?;
        let staged = self
            .grid
            .iter()
            .flatten()
            .filter(|cell| cell.source == home)
            .map(|cell| cell.count)
            .sum::<i32>();
        if !(1..=source.count - staged).contains(&held) {
            return None;
        }
        let count = if all { held } else { 1 };
        let mut next = self.backpack;
        next[home] = (source.count > count).then_some(ItemStack::new(source.item, source.count - count));
        Some((
            ItemStack::new(source.item, count),
            WorkbenchEdit {
                backpack: next,
                output_home: None,
                crafts_paid: 0,
                grid_drop: None,
                ingredient_cursor: (count < held).then_some((home, held - count)),
            },
        ))
    }

    /// Turn only already-backed cursor units into an exact debit plan.
    /// No ingredient gets charged again and a shared home keeps its visible units.
    fn drop_output_plan(&self, all: bool) -> Option<(ItemStack, WorkbenchEdit)> {
        let (home, held) = self.output_home?;
        let source = self.backpack[home]?;
        if !(1..=source.count).contains(&held) {
            return None;
        }
        let count = if all { held } else { 1 };
        let mut next = self.backpack;
        next[home] = (source.count > count).then_some(ItemStack::new(source.item, source.count - count));
        Some((
            ItemStack::new(source.item, count),
            WorkbenchEdit {
                backpack: next,
                output_home: (count < held).then_some((home, held - count)),
                crafts_paid: 0,
                grid_drop: None,
                ingredient_cursor: None,
            },
        ))
    }

    /// Reconcile staged counts against the exact number of committed recipes.
    /// Moving an already-paid cursor result consumes zero and leaves claims alone.
    pub(super) fn adopt(&mut self, edit: WorkbenchEdit) {
        self.backpack = edit.backpack;
        self.output_home = edit.output_home;
        self.grid = self.grid.map(|cell| {
            cell.and_then(|cell| {
                (cell.count > edit.crafts_paid).then_some(IngredientCell {
                    source: cell.source,
                    count: cell.count - edit.crafts_paid,
                })
            })
        });
        if let Some((index, count)) = edit.grid_drop {
            self.grid[index] = self.grid[index].and_then(|cell| {
                (cell.count > count).then_some(IngredientCell {
                    source: cell.source,
                    count: cell.count - count,
                })
            });
        }
        self.cursor = edit.ingredient_cursor;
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
    fn shears_mirror_vanilla_recipe_and_debit_one_ingot_per_cell() {
        for first in 0_usize..9 {
            for second in first + 1..9 {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("iron_ingot", 5));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in [first, second] {
                    let slot = i16::try_from(cell + 1).unwrap();
                    assert!(bench.pickup(slot, 1));
                    assert!(bench.pickup(slot, 1));
                }
                assert!(bench.pickup(37, 0));
                let vanilla = (first / 3).abs_diff(second / 3) == 1 && (first % 3).abs_diff(second % 3) == 1;
                if vanilla {
                    assert_eq!(bench.contents().0[0], Some(item("shears", 1)));
                    let edit = bench.craft_plan(false).unwrap();
                    assert_eq!(edit.crafts_paid, 2);
                    assert_eq!(edit.backpack[27], Some(item("iron_ingot", 1)));
                    assert_eq!(
                        edit.backpack
                            .iter()
                            .filter(|s| **s == Some(item("shears", 1)))
                            .count(),
                        2
                    );
                    bench.adopt(edit);
                    assert!(bench.craft_plan(false).is_none());
                } else {
                    assert_ne!(bench.contents().0[0], Some(item("shears", 1)));
                    assert_eq!(bench.backpack, backpack);
                }
            }
        }
    }

    #[test]
    fn flint_and_steel_is_shapeless_and_debits_one_of_each() {
        for iron in 0_i16..9 {
            for flint in (0_i16..9).filter(|cell| *cell != iron) {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("iron_ingot", 3));
                backpack[28] = Some(item("flint", 3));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(iron + 1, 1));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(flint + 1, 1));
                assert!(bench.pickup(38, 0));
                assert_eq!(bench.contents().0[0], Some(item("flint_and_steel", 1)));
                let edit = bench.craft_plan(false).unwrap();
                assert_eq!(edit.crafts_paid, 1);
                assert_eq!(edit.backpack[27], Some(item("iron_ingot", 2)));
                assert_eq!(edit.backpack[28], Some(item("flint", 2)));
                bench.adopt(edit);
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn compass_requires_iron_cross_and_exact_redstone_center() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("iron_ingot", 5));
        backpack[28] = Some(item("redstone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in [2, 4, 6, 8, 5] {
            assert!(bench.pickup(slot, 1));
        }
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.backpack, backpack);
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(5, 1));
        assert!(bench.pickup(38, 0));
        assert_eq!(bench.contents().0[0], Some(item("compass", 1)));
        let plan = bench.craft_plan(true).unwrap();
        bench.adopt(plan);
        assert_eq!(bench.contents().1, Some(item("compass", 1)));
        assert_eq!(bench.backpack[27], Some(item("iron_ingot", 1)));
        assert_eq!(bench.backpack[28], Some(item("redstone", 1)));
        assert_eq!(bench.backpack[35], Some(item("compass", 1)));
        assert!(bench.craft_plan(true).is_none());
    }

    #[test]
    fn workbench_trapped_chest_uses_any_two_cells_but_never_an_extra_ingredient() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("chest", 1));
        backpack[28] = Some(item("tripwire_hook", 2));
        backpack[29] = Some(item("stick", 1));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        for (source, cell) in [(37, 9), (38, 1), (39, 3)] {
            assert!(bench.pickup(source, 0));
            assert!(bench.pickup(cell, 0));
        }
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.backpack, backpack);
        assert!(bench.pickup(3, 0));
        assert!(bench.pickup(39, 0));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], None);
        assert_eq!(plan.backpack[28], Some(item("tripwire_hook", 1)));
        assert_eq!(plan.backpack[35], Some(item("trapped_chest", 1)));
    }

    #[test]
    fn chest_ring_accepts_valid_mixed_woods_without_turning_stone_into_planks() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("oak_planks", 5));
        backpack[28] = Some(item("spruce_planks", 5));
        backpack[29] = Some(item("cobblestone", 5));
        for other_plank in [false, true] {
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, cells) in [
                (37, [1, 2, 3, 4]),
                (if other_plank { 38 } else { 39 }, [6, 7, 8, 9]),
            ] {
                assert!(bench.pickup(source, 0));
                for cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            if other_plank {
                assert_eq!(bench.contents().0[0], Some(item("chest", 1)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(
                    plan.backpack[27..30],
                    [
                        Some(item("oak_planks", 1)),
                        Some(item("spruce_planks", 1)),
                        Some(item("cobblestone", 5)),
                    ]
                );
                assert_eq!(plan.backpack[35], Some(item("chest", 1)));
                bench.adopt(plan);
            } else {
                assert_eq!(bench.backpack, backpack);
            }
            assert!(bench.craft_plan(false).is_none());
        }
    }

    #[test]
    fn tripwire_hooks_require_iron_stick_plank_in_order_in_any_column() {
        for column in 0..3 {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_ingot", 3));
            backpack[28] = Some(item("stick", 3));
            backpack[29] = Some(item("oak_planks", 4));
            for correct in [false, true] {
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                for (i, row) in (if correct { [0, 1, 2] } else { [2, 1, 0] })
                    .into_iter()
                    .enumerate()
                {
                    let source = 37 + i as i16;
                    let grid = 1 + column + 3 * row;
                    assert!(bench.pickup(source, 0));
                    assert!(bench.pickup(grid, 1));
                    assert!(bench.pickup(grid, 1));
                    assert!(bench.pickup(source, 0));
                }
                if correct {
                    assert_eq!(bench.contents().0[0], Some(item("tripwire_hook", 2)));
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(
                        plan.backpack[27..30],
                        [
                            Some(item("iron_ingot", 1)),
                            Some(item("stick", 1)),
                            Some(item("oak_planks", 2)),
                        ]
                    );
                    assert_eq!(plan.backpack[35], Some(item("tripwire_hook", 4)));
                    bench.adopt(plan);
                } else {
                    assert_eq!(bench.backpack, backpack);
                }
                assert_eq!(bench.contents().0[0], None);
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn iron_bars_require_two_complete_rows_and_debit_each_shift_batch() {
        for (cells, valid) in [
            ([1, 2, 3, 4, 5, 6], true),
            ([4, 5, 6, 7, 8, 9], true),
            ([1, 2, 3, 4, 5, 7], false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_ingot", 13));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for slot in cells {
                assert!(bench.pickup(slot, 1));
                assert!(bench.pickup(slot, 1));
            }
            assert!(bench.pickup(37, 0));
            if valid {
                assert_eq!(bench.contents().0[0], Some(item("iron_bars", 16)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item("iron_ingot", 1)));
                assert_eq!(plan.backpack[35], Some(item("iron_bars", 32)));
                bench.adopt(plan);
            } else {
                assert_eq!(bench.backpack, backpack);
            }
            assert_eq!(bench.contents().0[0], None);
            assert!(bench.craft_plan(false).is_none());
        }
    }

    #[test]
    fn numbered_hotbar_crafting_debits_one_batch_into_only_the_requested_empty_slot() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("iron_ingot", 7));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in [4, 6, 8] {
            assert!(bench.pickup(slot, 1));
            assert!(bench.pickup(slot, 1));
        }
        assert!(bench.craft_into_hotbar(3).is_none());
        assert!(bench.pickup(37, 0));
        assert!(bench.craft_into_hotbar(0).is_none());
        assert!(bench.craft_into_hotbar(40).is_none());
        assert_eq!(bench.backpack, backpack);
        let plan = bench.craft_into_hotbar(3).unwrap();
        assert_eq!(plan.backpack[27], Some(item("iron_ingot", 4)));
        assert_eq!(plan.backpack[30], Some(item("bucket", 1)));
        bench.adopt(plan);
        assert_eq!(bench.contents().1, None);
        assert_eq!(bench.contents().0[0], Some(item("bucket", 1)));
        assert!(bench.craft_into_hotbar(3).is_none());
        let next = bench.craft_into_hotbar(5).unwrap();
        bench.adopt(next);
        assert_eq!(bench.backpack[27], Some(item("iron_ingot", 1)));
        assert_eq!(bench.backpack[32], Some(item("bucket", 1)));
        assert!(bench.craft_into_hotbar(6).is_none());
    }

    #[test]
    fn bucket_accepts_both_v_offsets_and_debits_only_complete_iron_recipes() {
        for cells in [[1, 3, 5], [4, 6, 8]] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_ingot", 7));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for slot in cells {
                assert!(bench.pickup(slot, 1));
                assert!(bench.pickup(slot, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.contents().0[0], Some(item("bucket", 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("iron_ingot", 1)));
            assert_eq!(plan.backpack[35], Some(item("bucket", 2)));
            bench.adopt(plan);
            assert_eq!(bench.contents().0[0], None);
            assert!(bench.craft_plan(false).is_none());
        }
    }

    #[test]
    fn bucket_rejects_flat_rows_even_if_all_three_ingredients_are_iron() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("iron_ingot", 3));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in [1, 2, 3] {
            assert!(bench.pickup(slot, 1));
        }
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.backpack, backpack);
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
            assert!(bench.place_output_plan(excluded, false).is_none());
        }
        let edit = bench.place_output_plan(38, false).unwrap();
        bench.adopt(edit);
        assert_eq!(bench.backpack[35], Some(item("furnace", 60)));
        assert_eq!(bench.backpack[28], Some(item("furnace", 1)));
        assert_eq!(bench.contents().1, None);
        assert!(bench.place_output_plan(38, false).is_none());
    }

    #[test]
    fn paid_cursor_swaps_only_when_escrow_and_target_are_independent() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("dirt", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        ring(&mut bench);
        assert!(bench.pickup(37, 0));
        bench.adopt(bench.craft_plan(true).unwrap());
        assert_eq!(bench.contents().1, Some(item("furnace", 1)));
        assert!(bench.place_output_plan(38, true).is_none());
        let next = bench.place_output_plan(38, false).unwrap();
        assert_eq!(next.crafts_paid, 0);
        bench.adopt(next);
        assert_eq!(bench.contents().1, Some(item("dirt", 2)));
        assert_eq!(bench.contents().0[38], Some(item("furnace", 1)));
        assert_eq!(bench.contents().0[45], None);
        bench.adopt(bench.place_output_plan(45, false).unwrap());
        assert_eq!(bench.contents().1, None);
        assert_eq!(bench.backpack[35], Some(item("dirt", 2)));
        assert_eq!(bench.backpack[27], Some(item("cobblestone", 1)));
    }

    #[test]
    fn exact_ingredient_cursor_throw_leaves_grid_reservations_in_place() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("stick", 5));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 1));
        assert!(bench.pickup(2, 1));
        let (one, edit) = bench.drop_cursor_plan(false).unwrap();
        assert_eq!(one, item("stick", 1));
        bench.adopt(edit);
        assert_eq!(bench.contents().1, Some(item("stick", 2)));
        let (rest, edit) = bench.drop_cursor_plan(true).unwrap();
        assert_eq!(rest, item("stick", 2));
        bench.adopt(edit);
        assert_eq!(bench.contents().0[1], Some(item("stick", 1)));
        assert_eq!(bench.contents().0[2], Some(item("stick", 1)));
        assert_eq!(bench.contents().0[37], None);
        assert_eq!(bench.backpack[27], Some(item("stick", 2)));
        assert!(bench.drop_cursor_plan(true).is_none());
    }

    #[test]
    fn exact_backpack_throw_never_debits_reserved_grid_units() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("stick", 5));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 1, 2] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.throw_backpack_plan(37, true).is_none());
        assert!(bench.pickup(37, 0));
        let (one, edit) = bench.throw_backpack_plan(37, false).unwrap();
        assert_eq!(one, item("stick", 1));
        bench.adopt(edit);
        assert_eq!(bench.contents().0[37], Some(item("stick", 1)));
        let (last, edit) = bench.throw_backpack_plan(37, true).unwrap();
        assert_eq!(last, item("stick", 1));
        bench.adopt(edit);
        assert_eq!(bench.contents().0[1], Some(item("stick", 2)));
        assert_eq!(bench.contents().0[2], Some(item("stick", 1)));
        assert_eq!(bench.backpack[27], Some(item("stick", 3)));
        assert!(bench.throw_backpack_plan(37, false).is_none());
        assert!(bench.throw_backpack_plan(46, true).is_none());
    }

    #[test]
    fn exact_grid_throw_debits_only_the_selected_backed_cell() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("stick", 5));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 1, 2, 2] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.throw_grid_plan(1, true).is_none());
        assert!(bench.pickup(37, 0));
        let (one, edit) = bench.throw_grid_plan(1, false).unwrap();
        assert_eq!(one, item("stick", 1));
        assert_eq!(bench.backpack, backpack);
        bench.adopt(edit);
        assert_eq!(bench.contents().0[1], Some(item("stick", 1)));
        assert_eq!(bench.contents().0[2], Some(item("stick", 2)));
        let (two, edit) = bench.throw_grid_plan(2, true).unwrap();
        assert_eq!(two, item("stick", 2));
        bench.adopt(edit);
        assert_eq!(bench.contents().0[2], None);
        assert_eq!(bench.contents().0[37], Some(item("stick", 1)));
        assert_eq!(bench.backpack[27], Some(item("stick", 2)));
        assert!(bench.throw_grid_plan(2, false).is_none());
    }

    #[test]
    fn exact_workbench_result_throw_pays_one_recipe_and_keeps_staged_surplus() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("stick", 15));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 3, 4, 5, 6, 7, 9] {
            assert!(bench.pickup(cell, 1));
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.throw_result_plan().is_none());
        assert!(bench.pickup(37, 0));
        let (output, edit) = bench.throw_result_plan().unwrap();
        assert_eq!(output, item("ladder", 3));
        assert_eq!(bench.backpack, backpack);
        bench.adopt(edit);
        assert_eq!(bench.backpack[27], Some(item("stick", 8)));
        assert_eq!(bench.contents().1, None);
        assert_eq!(bench.result(), Some(item("ladder", 3)));
        let (_, edit) = bench.throw_result_plan().unwrap();
        bench.adopt(edit);
        assert_eq!(bench.backpack[27], Some(item("stick", 1)));
        assert!(bench.throw_result_plan().is_none());
    }

    #[test]
    fn paid_cursor_drop_debits_only_held_units_from_a_shared_home() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("stick", 7));
        backpack[35] = Some(item("ladder", 61));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 3, 4, 5, 6, 7, 9] {
            assert!(bench.pickup(cell, 1));
        }
        bench.adopt(bench.craft_plan(true).unwrap());
        let (one, edit) = bench.drop_output_plan(false).unwrap();
        assert_eq!(one, item("ladder", 1));
        assert_eq!(edit.crafts_paid, 0);
        bench.adopt(edit);
        assert_eq!(bench.contents().1, Some(item("ladder", 2)));
        let (rest, edit) = bench.drop_output_plan(true).unwrap();
        assert_eq!(rest, item("ladder", 2));
        bench.adopt(edit);
        assert_eq!(bench.backpack[35], Some(item("ladder", 61)));
        assert_eq!(bench.backpack[27], None);
        assert!(bench.drop_output_plan(true).is_none());
    }

    #[test]
    fn ladder_h_requires_sticks_and_reserves_all_three_even_when_placing_part() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("stick", 7));
        backpack[28] = Some(item("cobblestone", 1));
        backpack[29] = Some(item("ladder", 62));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(5, 1)); // Wrong material in the otherwise correct shape.
        assert!(bench.pickup(37, 0));
        for cell in [1, 3, 4, 6, 7, 9] {
            assert!(bench.pickup(cell, 1));
        }
        assert_eq!(bench.contents().0[0], None);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(5, 1));
        assert_eq!(bench.contents().0[0], Some(item("ladder", 3)));
        bench.adopt(bench.craft_plan(true).unwrap());
        assert_eq!(bench.backpack[35], Some(item("ladder", 3)));
        assert_eq!(bench.contents().1, Some(item("ladder", 3)));
        let partial = bench.place_output_plan(39, false).unwrap();
        assert_eq!(partial.backpack[29], Some(item("ladder", 64)));
        assert_eq!(partial.backpack[35], Some(item("ladder", 1)));
        assert_eq!(partial.output_home, Some((35, 1)));
        assert_eq!(partial.crafts_paid, 0);
        bench.adopt(bench.place_output_plan(39, true).unwrap());
        assert_eq!(bench.contents().1, Some(item("ladder", 2)));
        assert_eq!(bench.backpack[29], Some(item("ladder", 63)));
        assert_eq!(bench.backpack[35], Some(item("ladder", 2)));
        // A right click on the reserved home exposes one without moving canonical contents.
        bench.adopt(bench.place_output_plan(45, true).unwrap());
        assert_eq!(bench.contents().1, Some(item("ladder", 1)));
        assert_eq!(bench.contents().0[45], Some(item("ladder", 1)));
        bench.adopt(bench.place_output_plan(39, false).unwrap());
        assert_eq!(bench.contents().1, None);
        assert_eq!(bench.backpack[29], Some(item("ladder", 64)));
        assert_eq!(bench.backpack[35], Some(item("ladder", 1)));
    }

    #[test]
    fn whole_grid_moves_and_half_pickup_do_not_spend_staged_surplus() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 17));
        backpack[28] = Some(item("cobblestone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 0));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 17)));
        assert!(bench.pickup(1, 1));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 8)));
        assert_eq!(bench.contents().1, Some(item("cobblestone", 9)));
        for cell in [2, 3, 4, 6, 7, 8, 9] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(1, 0));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 10)));
        assert_eq!(bench.contents().1, None);
        assert!(bench.pickup(38, 0));
        assert!(!bench.pickup(1, 0));
        assert!(!bench.pickup(1, 1));
        assert!(bench.pickup(38, 0));
        assert_eq!(bench.backpack, backpack);
        let committed = bench.craft_plan(false).unwrap();
        assert_eq!(committed.backpack[27], Some(item("cobblestone", 9)));
        assert_eq!(committed.backpack[28], Some(item("cobblestone", 2)));
        assert_eq!(committed.backpack[35], Some(item("furnace", 1)));
    }

    #[test]
    fn staged_workbench_rebases_only_when_every_ingredient_source_is_unchanged() {
        let mut original = [None; BACKPACK];
        original[27] = Some(item("cobblestone", 9));
        let mut next = original;
        next[28] = Some(item("stone", 1));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), original);
        assert!(bench.refresh_unreserved_backpack(next));
        assert_eq!(bench.contents().0[38], next[28]);
        assert!(bench.pickup(37, 0));
        assert!(!bench.refresh_unreserved_backpack(original));
        assert!(bench.pickup(1, 1));
        assert!(bench.pickup(37, 0));
        assert!(bench.refresh_unreserved_backpack(original));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 1)));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 8)));
        assert_eq!(bench.contents().0[38], None);
        let mut changed_source = original;
        changed_source[27] = Some(item("cobblestone", 10));
        assert!(!bench.refresh_unreserved_backpack(changed_source));
        assert_eq!(bench.backpack, original);
        assert!(bench.shift_return_grid(1));
        bench.legacy_rejection = Some(12);
        assert!(!bench.refresh_unreserved_backpack(original));
        bench.legacy_rejection = None;
        assert!(bench.refresh_unreserved_backpack(original));
        assert_eq!(bench.contents().0[38], None);
    }

    #[test]
    fn cursor_recipe_shrinks_claims_once_and_relocating_output_keeps_the_next_recipe() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 17));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        let ring = [1, 2, 3, 4, 6, 7, 8, 9];
        assert!(bench.pickup(37, 0));
        for cell in ring {
            assert!(bench.pickup(cell, 1));
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(37, 0));

        bench.adopt(bench.craft_plan(true).unwrap());
        assert_eq!(bench.contents().1, Some(item("furnace", 1)));
        for cell in ring {
            assert_eq!(bench.contents().0[cell as usize], Some(item("cobblestone", 1)));
        }
        assert_eq!(bench.result(), Some(item("furnace", 1)));
        assert_eq!(bench.backpack[27], Some(item("cobblestone", 9)));
        assert!(bench.craft_plan(true).is_none());
        assert!(bench.place_output_plan(37, false).is_none());

        bench.adopt(bench.place_output_plan(38, false).unwrap());
        assert_eq!(bench.contents().1, None);
        assert_eq!(bench.contents().0[38], Some(item("furnace", 1)));
        assert_eq!(bench.result(), Some(item("furnace", 1)));
        bench.adopt(bench.craft_plan(true).unwrap());
        assert_eq!(bench.contents().1, Some(item("furnace", 1)));
        assert_eq!(bench.result(), None);
        assert_eq!(bench.backpack[27], Some(item("cobblestone", 1)));
        assert_eq!(bench.backpack[28], Some(item("furnace", 2)));
        assert!(bench.craft_plan(true).is_none());
    }

    #[test]
    fn shift_debits_whole_recipes_and_keeps_only_the_backed_surplus_at_the_smallest_cell_limit() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 17));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in [1, 2, 3, 4, 6, 7, 8, 9] {
            assert!(bench.pickup(slot, 1));
            assert!(bench.pickup(slot, 1));
        }
        assert!(bench.pickup(1, 0));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 3)));
        let next = bench.craft_plan(false).unwrap();
        assert_eq!(next.backpack[27], Some(item("cobblestone", 1)));
        assert_eq!(next.backpack[35], Some(item("furnace", 2)));
        assert_eq!(bench.backpack, backpack);
        bench.adopt(next);
        let (slots, cursor) = bench.contents();
        assert_eq!(cursor, None);
        assert_eq!(slots[1], Some(item("cobblestone", 1)));
        assert!(slots[2..10].iter().all(Option::is_none));
        assert_eq!(slots[37], None);
        assert_eq!(bench.result(), None);
        assert!(bench.craft_plan(false).is_none());
        assert!(bench.shift_return_grid(1));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 1)));
    }

    #[test]
    fn stacked_shift_spends_no_partial_recipe_when_the_remaining_fit_is_too_small() {
        let mut backpack = [Some(item("stone", 64)); BACKPACK];
        backpack[27] = Some(item("stick", 15));
        backpack[34] = Some(item("ladder", 62));
        backpack[35] = Some(item("ladder", 63));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in [1, 3, 4, 5, 6, 7, 9] {
            assert!(bench.pickup(slot, 1));
            assert!(bench.pickup(slot, 1));
        }
        assert!(bench.pickup(37, 0));
        assert!(bench.craft_plan(true).is_none());
        let next = bench.craft_plan(false).unwrap();
        assert_eq!(next.backpack[27], Some(item("stick", 8)));
        assert_eq!(next.backpack[34], Some(item("ladder", 64)));
        assert_eq!(next.backpack[35], Some(item("ladder", 64)));
        assert_eq!(bench.backpack, backpack);
        bench.adopt(next);
        for slot in [1, 3, 4, 5, 6, 7, 9] {
            assert_eq!(bench.contents().0[slot], Some(item("stick", 1)));
        }
        assert_eq!(bench.result(), Some(item("ladder", 3)));
        assert!(bench.craft_plan(false).is_none());
    }

    #[test]
    fn note_block_accepts_mixed_planks_but_demands_redstone_in_the_center() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("oak_planks", 5));
        backpack[28] = Some(item("spruce_planks", 3));
        backpack[29] = Some(item("redstone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        for (slot, cells) in [(37, &[1, 2, 3, 4, 5][..]), (38, &[7, 8, 9][..]), (39, &[6][..])] {
            assert!(bench.pickup(slot, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            if slot == 39 {
                assert!(bench.pickup(slot, 0));
            }
        }
        assert!(bench.result().is_none());
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(6, 0));
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(6, 0));
        assert_eq!(bench.result(), Some(item("note_block", 1)));
        let plan = bench.craft_into_hotbar(4).unwrap();
        bench.adopt(plan);
        assert_eq!(bench.backpack[27], None);
        assert_eq!(bench.backpack[28], None);
        assert_eq!(bench.backpack[29], Some(item("redstone", 1)));
        assert_eq!(bench.backpack[31], Some(item("note_block", 1)));
        assert!(bench.result().is_none());
    }

    #[test]
    fn coal_compacts_exact_nine_and_unpacks_an_exact_single_block() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("coal", 10));
        backpack[28] = Some(item("coal_block", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in 1..=8 {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(37, 0));
        assert!(bench.result().is_none());
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(9, 1));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.result(), Some(item("coal_block", 1)));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("coal", 1)));
        assert_eq!(plan.backpack[28], Some(item("coal_block", 3)));
        bench.adopt(plan);
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(5, 1));
        assert!(bench.pickup(38, 0));
        assert_eq!(bench.result(), Some(item("coal", 9)));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("coal", 10)));
        assert_eq!(plan.backpack[28], Some(item("coal_block", 2)));
    }

    #[test]
    fn exact_clock_gold_cross_is_distinct_from_compass_and_spends_only_one_recipe() {
        let staged = |alternate: bool| {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("gold_ingot", 5));
            backpack[28] = Some(item("redstone", 2));
            backpack[29] = Some(item("iron_ingot", 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for slot in [2, 4, 6] {
                assert!(bench.pickup(slot, 1));
            }
            if !alternate {
                assert!(bench.pickup(8, 1));
            }
            assert!(bench.pickup(37, 0));
            if alternate {
                assert!(bench.pickup(39, 0));
                assert!(bench.pickup(8, 1));
            }
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(5, 1));
            assert!(bench.pickup(38, 0));
            bench
        };
        assert!(staged(true).craft_plan(false).is_none());
        let mut bench = staged(false);
        assert_eq!(bench.result(), Some(item("clock", 1)));
        bench.adopt(bench.craft_plan(false).unwrap());
        assert_eq!(bench.backpack[27], Some(item("gold_ingot", 1)));
        assert_eq!(bench.backpack[28], Some(item("redstone", 1)));
        assert_eq!(bench.backpack[29], Some(item("iron_ingot", 1)));
        assert_eq!(bench.backpack[35], Some(item("clock", 1)));
        assert!(bench.craft_plan(false).is_none());
    }

    #[test]
    fn exact_snow_block_and_layer_shapes_take_only_one_batch() {
        for (cells, ingredient, expected) in [
            (&[1, 2, 4, 5][..], "snowball", Some(("snow_block", 1))),
            (&[2, 3, 5, 6][..], "snowball", Some(("snow_block", 1))),
            (&[4, 5, 7, 8][..], "snowball", Some(("snow_block", 1))),
            (&[5, 6, 8, 9][..], "snowball", Some(("snow_block", 1))),
            (&[1, 2, 3][..], "snow_block", Some(("snow", 6))),
            (&[4, 5, 6][..], "snow_block", Some(("snow", 6))),
            (&[7, 8, 9][..], "snow_block", Some(("snow", 6))),
            (&[1, 4, 7][..], "snow_block", None),
            (&[1, 2, 3][..], "snowball", None),
            (&[1, 2, 4, 5][..], "snow_block", None),
        ] {
            let count = cells.len() as i32;
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(ingredient, count + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), expected.map(|(name, count)| item(name, count)));
            let plan = bench.craft_plan(false);
            if let Some((name, count)) = expected {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item(ingredient, 1)));
                assert_eq!(plan.backpack[35], Some(item(name, count)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_fishing_rod_matches_both_mirror_images_and_debits_five_items() {
        for (sticks, strings, valid) in [
            ([3, 5, 7], [6, 9], true),
            ([1, 5, 9], [4, 7], true),
            ([3, 5, 7], [6, 8], false),
            ([3, 6, 7], [5, 9], false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("stick", 4));
            backpack[28] = Some(item("string", 3));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in sticks {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            for cell in strings {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), valid.then(|| item("fishing_rod", 1)));
            let plan = bench.craft_plan(false);
            if valid {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item("stick", 1)));
                assert_eq!(plan.backpack[28], Some(item("string", 1)));
                assert_eq!(plan.backpack[35], Some(item("fishing_rod", 1)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_slime_storage_round_trips_nine_items_in_workbench() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("slime_ball", 10));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in 1..=8 {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.result().is_none());
        assert!(bench.pickup(9, 1));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.result(), Some(item("slime_block", 1)));
        let packed = bench.craft_plan(false).unwrap();
        assert_eq!(packed.backpack[27], Some(item("slime_ball", 1)));
        assert_eq!(packed.backpack[35], Some(item("slime_block", 1)));
        for cell in 1..=9 {
            let mut restored = Workbench::new(1, BlockPos::new(0, 0, 0), packed.backpack);
            assert!(restored.pickup(45, 0));
            assert!(restored.pickup(cell, 0));
            assert_eq!(restored.result(), Some(item("slime_ball", 9)));
            let unpacked = restored.craft_plan(false).unwrap();
            assert_eq!(unpacked.backpack, backpack);
        }
    }

    #[test]
    fn exact_magma_block_workbench_accepts_all_four_square_offsets() {
        for (cells, valid) in [
            (&[1, 2, 4, 5][..], true),
            (&[2, 3, 5, 6][..], true),
            (&[4, 5, 7, 8][..], true),
            (&[5, 6, 8, 9][..], true),
            (&[1, 2, 3, 4][..], false),
            (&[1, 2, 4][..], false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("magma_cream", 5));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), valid.then(|| item("magma_block", 1)));
            let plan = bench.craft_plan(false);
            if valid {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item("magma_cream", 1)));
                assert_eq!(plan.backpack[35], Some(item("magma_block", 1)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_fire_charge_workbench_is_shapeless_and_rejects_extra_or_substitute_items() {
        for (fuel, cells, extra, valid) in [
            ("coal", [1, 5, 9], false, true),
            ("charcoal", [8, 3, 4], false, true),
            ("coal_block", [1, 5, 9], false, false),
            ("coal", [1, 5, 9], true, false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("gunpowder", 2));
            backpack[28] = Some(item("blaze_powder", 2));
            backpack[29] = Some(item(fuel, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, cell) in [37, 38, 39].into_iter().zip(cells) {
                assert!(bench.pickup(source, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(source, 0));
            }
            if extra {
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(2, 1));
            }
            assert_eq!(bench.result(), valid.then(|| item("fire_charge", 3)));
            if valid {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(
                    plan.backpack[27..30],
                    [
                        Some(item("gunpowder", 1)),
                        Some(item("blaze_powder", 1)),
                        Some(item(fuel, 1)),
                    ]
                );
                assert_eq!(plan.backpack[35], Some(item("fire_charge", 3)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_honeycomb_block_workbench_accepts_square_offsets_and_rejects_mixed_inputs() {
        for (cells, replacement, valid) in [
            (&[1, 2, 4, 5][..], None, true),
            (&[2, 3, 5, 6][..], None, true),
            (&[4, 5, 7, 8][..], None, true),
            (&[5, 6, 8, 9][..], None, true),
            (&[1, 2, 3, 4][..], None, false),
            (&[1, 2, 4][..], None, false),
            (&[1, 2, 4][..], Some((5, "snowball")), false),
            (&[1, 2, 4][..], Some((5, "honey_bottle")), false),
            (&[][..], Some((5, "honeycomb_block")), false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("honeycomb", 5));
            backpack[28] = replacement.map(|(_, name)| item(name, 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            if let Some((cell, name)) = replacement {
                let allowed = name == "snowball";
                assert_eq!(bench.pickup(38, 0), allowed);
                if allowed {
                    assert!(bench.pickup(cell, 1));
                }
            }
            assert_eq!(bench.result(), valid.then(|| item("honeycomb_block", 1)));
            let plan = bench.craft_plan(false);
            if valid {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item("honeycomb", 1)));
                assert_eq!(plan.backpack[35], Some(item("honeycomb_block", 1)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_plain_sandstone_masonry_preserves_color_and_source_remainder() {
        for (stone, other) in [("sandstone", "red_sandstone"), ("red_sandstone", "sandstone")] {
            for (cells, other_cell, expected) in [
                ([1, 4, 5, 7, 8, 9], None, Some(("stairs", 4))),
                ([3, 5, 6, 7, 8, 9], None, Some(("stairs", 4))),
                ([1, 2, 3, 4, 5, 6], None, Some(("wall", 6))),
                ([4, 5, 6, 7, 8, 9], None, Some(("wall", 6))),
                ([1, 2, 3, 4, 5, 7], None, None),
                ([1, 2, 3, 4, 5, 6], Some(6), None),
                ([3, 5, 6, 7, 8, 9], Some(9), None),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(stone, 7));
                backpack[28] = Some(item(other, 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in cells.into_iter().filter(|cell| Some(*cell) != other_cell) {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                if let Some(cell) = other_cell {
                    assert!(bench.pickup(38, 0));
                    assert!(bench.pickup(cell, 1));
                    assert!(bench.pickup(38, 0));
                }
                let output = expected.map(|(shape, count)| item(&format!("{stone}_{shape}"), count));
                assert_eq!(bench.result(), output);
                let plan = bench.craft_plan(false);
                if let Some(stack) = output {
                    let plan = plan.unwrap();
                    assert_eq!(plan.backpack[27], Some(item(stone, 1)));
                    assert_eq!(plan.backpack[28], Some(item(other, 2)));
                    assert_eq!(plan.backpack[35], Some(stack));
                } else {
                    assert!(plan.is_none());
                }
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_resin_masonry_preserves_recipe_layout_counts_and_color() {
        for (cells, ingredient, expected) in [
            (&[1, 2, 4, 5][..], "resin_brick", Some(("resin_bricks", 1))),
            (&[2, 3, 5, 6][..], "resin_brick", Some(("resin_bricks", 1))),
            (&[4, 5, 7, 8][..], "resin_brick", Some(("resin_bricks", 1))),
            (&[5, 6, 8, 9][..], "resin_brick", Some(("resin_bricks", 1))),
            (&[1, 2, 3][..], "resin_bricks", Some(("resin_brick_slab", 6))),
            (&[4, 5, 6][..], "resin_bricks", Some(("resin_brick_slab", 6))),
            (&[7, 8, 9][..], "resin_bricks", Some(("resin_brick_slab", 6))),
            (
                &[1, 4, 5, 7, 8, 9][..],
                "resin_bricks",
                Some(("resin_brick_stairs", 4)),
            ),
            (
                &[3, 5, 6, 7, 8, 9][..],
                "resin_bricks",
                Some(("resin_brick_stairs", 4)),
            ),
            (
                &[1, 2, 3, 4, 5, 6][..],
                "resin_bricks",
                Some(("resin_brick_wall", 6)),
            ),
            (
                &[4, 5, 6, 7, 8, 9][..],
                "resin_bricks",
                Some(("resin_brick_wall", 6)),
            ),
            (&[1, 2, 3][..], "resin_brick", None),
            (&[1, 2, 3, 5, 6, 8][..], "resin_bricks", None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(ingredient, cells.len() as i32 + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), expected.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(ingredient, 1)));
                assert_eq!(plan.backpack[35], Some(item(name, count)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_brick_masonry_uses_blocks_not_individual_bricks() {
        for (cells, ingredient, expected) in [
            (&[1, 2, 3][..], "bricks", Some(("brick_slab", 6))),
            (&[4, 5, 6][..], "bricks", Some(("brick_slab", 6))),
            (&[7, 8, 9][..], "bricks", Some(("brick_slab", 6))),
            (&[1, 4, 5, 7, 8, 9][..], "bricks", Some(("brick_stairs", 4))),
            (&[3, 5, 6, 7, 8, 9][..], "bricks", Some(("brick_stairs", 4))),
            (&[1, 2, 3, 4, 5, 6][..], "bricks", Some(("brick_wall", 6))),
            (&[4, 5, 6, 7, 8, 9][..], "bricks", Some(("brick_wall", 6))),
            (&[1, 2, 3][..], "brick", None),
            (&[1, 2, 3, 4, 5, 7][..], "bricks", None),
        ] {
            let count = cells.len() as i32;
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(ingredient, count + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), expected.map(|(name, count)| item(name, count)));
            let plan = bench.craft_plan(false);
            if let Some((name, count)) = expected {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item(ingredient, 1)));
                assert_eq!(plan.backpack[35], Some(item(name, count)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_brick_pot_or_block_uses_only_the_recipe_cells() {
        for (cells, expected) in [
            (&[1, 3, 5][..], Some("flower_pot")),
            (&[4, 6, 8][..], Some("flower_pot")),
            (&[1, 2, 4, 5][..], Some("bricks")),
            (&[2, 3, 5, 6][..], Some("bricks")),
            (&[4, 5, 7, 8][..], Some("bricks")),
            (&[5, 6, 8, 9][..], Some("bricks")),
            (&[2, 4, 6][..], None),
            (&[1, 2, 3][..], None),
        ] {
            let count = cells.len() as i32;
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("brick", count + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), expected.map(|name| item(name, 1)));
            let plan = bench.craft_plan(false);
            if let Some(name) = expected {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item("brick", 1)));
                assert_eq!(plan.backpack[35], Some(item(name, 1)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_bowl_v_accepts_mixed_planks_in_either_row_pair_and_preserves_a_spare() {
        for start in [0_i16, 3] {
            let make = |correct| {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("oak_planks", 3));
                backpack[28] = Some(item("birch_planks", 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(1 + start, 1));
                assert!(bench.pickup(3 + start, 1));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(if correct { 5 + start } else { 2 + start }, 1));
                bench
            };
            assert!(make(false).craft_plan(false).is_none());
            let mut bench = make(true);
            assert_eq!(bench.result(), Some(item("bowl", 4)));
            bench.adopt(bench.craft_plan(false).unwrap());
            assert_eq!(bench.backpack[27], Some(item("oak_planks", 1)));
            assert_eq!(bench.backpack[28], None);
            assert_eq!(bench.backpack[35], Some(item("bowl", 4)));
        }
    }

    #[test]
    fn exact_oak_campfire_accepts_coal_or_charcoal_but_not_swapped_materials() {
        for fuel in ["coal", "charcoal"] {
            let make = |correct| {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("oak_log", 4));
                backpack[28] = Some(item("stick", 3));
                backpack[29] = Some(item(fuel, 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in 7..=9 {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(38, 0));
                for cell in [2, if correct { 4 } else { 5 }, 6] {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(39, 0));
                assert!(bench.pickup(if correct { 5 } else { 4 }, 1));
                bench
            };
            assert!(make(false).craft_plan(false).is_none());
            let mut bench = make(true);
            assert_eq!(bench.result(), Some(item("campfire", 1)));
            bench.adopt(bench.craft_plan(false).unwrap());
            assert_eq!(bench.backpack[27], Some(item("oak_log", 1)));
            assert_eq!(bench.backpack[28], None);
            assert_eq!(bench.backpack[29], None);
            assert_eq!(bench.backpack[35], Some(item("campfire", 1)));
            assert!(bench.craft_plan(false).is_none());
        }
    }

    #[test]
    fn mixed_campfire_logs_and_soul_fuels_are_exact_and_conserved() {
        for (logs, fuel, result) in [
            (
                ["oak_log", "stripped_spruce_wood", "warped_stem"],
                "soul_sand",
                Some("soul_campfire"),
            ),
            (
                ["dark_oak_wood", "stripped_crimson_hyphae", "birch_log"],
                "soul_soil",
                Some("soul_campfire"),
            ),
            (
                ["pale_oak_log", "cherry_wood", "mangrove_log"],
                "coal",
                Some("campfire"),
            ),
            (["oak_log", "oak_planks", "warped_stem"], "soul_sand", None),
            (["oak_log", "stripped_spruce_wood", "warped_stem"], "sand", None),
        ] {
            let mut backpack = [None; BACKPACK];
            for (slot, name) in (27..30).zip(logs) {
                backpack[slot] = Some(item(name, 2));
            }
            backpack[30] = Some(item("stick", 4));
            backpack[31] = Some(item(fuel, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cell) in [(37, 7), (38, 8), (39, 9), (41, 5)] {
                assert!(bench.pickup(slot, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(slot, 0));
            }
            assert!(bench.pickup(40, 0));
            for cell in [2, 4, 6] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(40, 0));
            assert_eq!(bench.result(), result.map(|name| item(name, 1)));
            if let Some(result) = result {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27..30], logs.map(|name| Some(item(name, 1))));
                assert_eq!(plan.backpack[30], Some(item("stick", 1)));
                assert_eq!(plan.backpack[31], Some(item(fuel, 1)));
                assert_eq!(plan.backpack[35], Some(item(result, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
        for wrong in [
            "stripped_stripped_oak_log",
            "bamboo_block",
            "oak_slab",
            "oak_planks",
            "mangrove_roots",
            "crimson_log",
        ] {
            assert!(!campfire_log(wrong), "{wrong}");
        }
    }

    #[test]
    fn dried_kelp_requires_the_full_nine_and_preserves_a_tenth() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("dried_kelp", 10));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in 1..=8 {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(37, 0));
        assert!(bench.result().is_none());
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(9, 1));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.result(), Some(item("dried_kelp_block", 1)));
        bench.adopt(bench.craft_plan(false).unwrap());
        assert_eq!(bench.backpack[27], Some(item("dried_kelp", 1)));
        assert_eq!(bench.backpack[35], Some(item("dried_kelp_block", 1)));
        assert!(bench.result().is_none());
    }

    #[test]
    fn sandstone_slab_requires_one_complete_horizontal_row_of_plain_sandstone() {
        for offset in [0_i16, 3, 6] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("sandstone", 4));
            backpack[28] = Some(item("redstone", 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [1, 2] {
                assert!(bench.pickup(cell + offset, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(3 + offset, 0));
            assert!(bench.result().is_none());
            assert!(bench.shift_return_grid(3 + offset));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(3 + offset, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item("sandstone_slab", 6)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("sandstone", 1)));
            assert_eq!(plan.backpack[28], Some(item("redstone", 1)));
            assert_eq!(plan.backpack[35], Some(item("sandstone_slab", 6)));
        }
    }

    #[test]
    fn red_sandstone_slab_requires_one_complete_horizontal_row_of_exact_red_sandstone() {
        for offset in [0_i16, 3, 6] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("red_sandstone", 4));
            backpack[28] = Some(item("sandstone", 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [1, 2] {
                assert!(bench.pickup(cell + offset, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(3 + offset, 0));
            assert!(bench.result().is_none());
            assert!(bench.shift_return_grid(3 + offset));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(3 + offset, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item("red_sandstone_slab", 6)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("red_sandstone", 1)));
            assert_eq!(plan.backpack[28], Some(item("sandstone", 1)));
            assert_eq!(plan.backpack[35], Some(item("red_sandstone_slab", 6)));
        }
    }

    #[test]
    fn exact_smooth_sandstone_slabs_require_a_single_color_and_finish() {
        for (stone, opposite, rough, slab) in [
            (
                "smooth_sandstone",
                "smooth_red_sandstone",
                "sandstone",
                "smooth_sandstone_slab",
            ),
            (
                "smooth_red_sandstone",
                "smooth_sandstone",
                "red_sandstone",
                "smooth_red_sandstone_slab",
            ),
        ] {
            for offset in [0_i16, 3, 6] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(stone, 4));
                backpack[28] = Some(item(opposite, 1));
                backpack[29] = Some(item(rough, 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in [1, 2] {
                    assert!(bench.pickup(cell + offset, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.result().is_none());
                for slot in [38, 39] {
                    assert!(bench.pickup(slot, 0));
                    assert!(bench.pickup(3 + offset, 0));
                    assert!(bench.result().is_none());
                    assert!(bench.shift_return_grid(3 + offset));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(3 + offset, 1));
                assert!(bench.pickup(37, 0));
                assert_eq!(bench.result(), Some(item(slab, 6)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(stone, 1)));
                assert_eq!(plan.backpack[28], Some(item(opposite, 1)));
                assert_eq!(plan.backpack[29], Some(item(rough, 1)));
                assert_eq!(plan.backpack[35], Some(item(slab, 6)));
            }
        }
    }

    #[test]
    fn exact_nine_gold_nuggets_compact_to_one_ingot_and_back() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("gold_nugget", 10));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in 1..=8 {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.result().is_none());
        assert!(bench.pickup(9, 1));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.result(), Some(item("gold_ingot", 1)));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("gold_nugget", 1)));
        assert_eq!(plan.backpack[35], Some(item("gold_ingot", 1)));

        let mut unpack = Workbench::new(1, BlockPos::new(0, 0, 0), plan.backpack);
        assert!(unpack.pickup(45, 0));
        assert!(unpack.pickup(9, 0));
        assert_eq!(unpack.result(), Some(item("gold_nugget", 9)));
        let plan = unpack.craft_plan(false).unwrap();
        assert_eq!(
            plan.backpack
                .iter()
                .flatten()
                .map(|stack| stack.count)
                .sum::<i32>(),
            10
        );
        assert!(
            plan.backpack
                .iter()
                .flatten()
                .all(|stack| stack.item == item("gold_nugget", 1).item)
        );
    }

    #[test]
    fn stone_tool_family_accepts_mixed_heads_and_keeps_inputs_when_output_is_full() {
        for (output, head, handle) in [
            ("stone_shovel", &[3][..], &[6, 9][..]),
            ("stone_sword", &[2, 5][..], &[8][..]),
            ("stone_hoe", &[2, 3][..], &[5, 8][..]),
            ("stone_hoe", &[1, 2][..], &[5, 8][..]),
            ("stone_axe", &[1, 2, 5][..], &[4, 7][..]),
            ("stone_axe", &[2, 3, 5][..], &[6, 9][..]),
        ] {
            for (valid, full) in [(true, false), (true, true), (false, false)] {
                let stone = if valid { "cobblestone" } else { "stone" };
                let names = [stone, "blackstone", "cobbled_deepslate", "stick", "stick"];
                let mut backpack = [full.then(|| item("dirt", 64)); BACKPACK];
                let cells: Vec<_> = head
                    .iter()
                    .copied()
                    .enumerate()
                    .chain(handle.iter().copied().enumerate().map(|(i, cell)| (i + 3, cell)))
                    .collect();
                for &(i, _) in &cells {
                    backpack[27 + i] = Some(item(names[i], 2));
                }
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                for &(i, cell) in &cells {
                    let source = 37 + i as i16;
                    assert!(bench.pickup(source, 0));
                    assert!(bench.pickup(cell, 1));
                    assert!(bench.pickup(source, 0));
                }
                assert_eq!(bench.result(), valid.then(|| item(output, 1)));
                let plan = bench.craft_plan(false);
                assert_eq!(bench.backpack, backpack);
                if valid && !full {
                    let plan = plan.unwrap();
                    assert_eq!(plan.backpack[35], Some(item(output, 1)));
                    for &(i, _) in &cells {
                        assert_eq!(plan.backpack[27 + i], Some(item(names[i], 1)));
                    }
                    bench.adopt(plan);
                    assert!(bench.craft_plan(false).is_none());
                } else {
                    assert!(plan.is_none());
                }
            }
        }
    }

    #[test]
    fn exact_brewing_tools_require_glass_v_or_rod_over_three_crafting_stones() {
        for row in [0, 3] {
            for (ingredients, output, count) in [
                (
                    [("glass", 1), ("glass", 3), ("glass", 5), ("", 0)],
                    Some("glass_bottle"),
                    3,
                ),
                ([("glass", 1), ("glass", 3), ("glass", 4), ("", 0)], None, 0),
                (
                    [
                        ("blaze_rod", 2),
                        ("cobblestone", 4),
                        ("blackstone", 5),
                        ("cobbled_deepslate", 6),
                    ],
                    Some("brewing_stand"),
                    1,
                ),
                (
                    [
                        ("blaze_rod", 1),
                        ("cobblestone", 4),
                        ("blackstone", 5),
                        ("cobbled_deepslate", 6),
                    ],
                    None,
                    0,
                ),
                (
                    [
                        ("blaze_rod", 2),
                        ("cobblestone", 4),
                        ("stone", 5),
                        ("cobbled_deepslate", 6),
                    ],
                    None,
                    0,
                ),
            ] {
                let mut backpack = [None; BACKPACK];
                for (i, (name, cell)) in ingredients.iter().enumerate() {
                    if *cell != 0 {
                        backpack[27 + i] = Some(item(name, 2));
                    }
                }
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                for (i, (_, cell)) in ingredients.iter().enumerate() {
                    if *cell != 0 {
                        let source = 37 + i as i16;
                        assert!(bench.pickup(source, 0));
                        assert!(bench.pickup(cell + row, 1));
                        assert!(bench.pickup(source, 0));
                    }
                }
                assert_eq!(bench.result(), output.map(|name| item(name, count)));
                if let Some(output) = output {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item(output, count)));
                    for (i, (name, cell)) in ingredients.iter().enumerate() {
                        if *cell != 0 {
                            assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                        }
                    }
                } else {
                    assert!(bench.craft_plan(false).is_none());
                    assert_eq!(bench.backpack, backpack);
                }
            }
        }
    }

    #[test]
    fn exact_classic_signs_and_boats_require_correct_geometry_and_one_species() {
        for wood in ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"] {
            let planks = format!("{wood}_planks");
            for (cells, stick, part, count) in [
                (&[1, 2, 3, 4, 5, 6][..], Some(8), "sign", 3),
                (&[1, 3, 4, 5, 6][..], None, "boat", 1),
                (&[4, 6, 7, 8, 9][..], None, "boat", 1),
            ] {
                for mixed in [true, false] {
                    let mut backpack = [None; BACKPACK];
                    backpack[27] = Some(item(&planks, 7));
                    backpack[28] = Some(item("stick", 2));
                    backpack[29] = Some(item(
                        if wood == "oak" {
                            "spruce_planks"
                        } else {
                            "oak_planks"
                        },
                        2,
                    ));
                    let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                    assert!(bench.pickup(37, 0));
                    for &cell in &cells[..cells.len() - usize::from(mixed)] {
                        assert!(bench.pickup(cell, 1));
                    }
                    assert!(bench.pickup(37, 0));
                    if mixed {
                        assert!(bench.pickup(39, 0));
                        assert!(bench.pickup(*cells.last().unwrap(), 1));
                        assert!(bench.pickup(39, 0));
                    }
                    if let Some(slot) = stick {
                        assert!(bench.pickup(38, 0));
                        assert!(bench.pickup(slot - 1, 1));
                        assert!(bench.pickup(38, 0));
                        assert!(bench.result().is_none());
                        assert!(bench.pickup(slot - 1, 0));
                        assert!(bench.pickup(slot, 0));
                    }
                    if mixed {
                        assert!(bench.result().is_none());
                        assert!(bench.craft_plan(false).is_none());
                        assert_eq!(bench.backpack, backpack);
                    } else {
                        let output = item(&format!("{wood}_{part}"), count);
                        assert_eq!(bench.result(), Some(output));
                        let plan = bench.craft_plan(false).unwrap();
                        assert_eq!(plan.backpack[35], Some(output));
                        assert_eq!(plan.backpack[27], Some(item(&planks, 7 - cells.len() as i32)));
                        assert_eq!(
                            plan.backpack[28],
                            Some(item("stick", 2 - i32::from(stick.is_some())))
                        );
                        assert_eq!(plan.backpack[29], backpack[29]);
                    }
                }
            }
        }
    }

    #[test]
    fn exact_classic_fences_and_gates_require_one_plank_species_and_real_sticks() {
        for wood in ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"] {
            let planks = format!("{wood}_planks");
            let other = if wood == "oak" {
                "spruce_planks"
            } else {
                "oak_planks"
            };
            for row in [0, 3] {
                for (plank_cells, stick_cells, part, count) in [
                    (&[1, 3, 4, 6][..], &[2, 5][..], "fence", 3),
                    (&[2, 5][..], &[1, 3, 4, 6][..], "fence_gate", 1),
                ] {
                    for mixed in [true, false] {
                        let mut backpack = [None; BACKPACK];
                        backpack[27] = Some(item(&planks, 6));
                        backpack[28] = Some(item("stick", 6));
                        backpack[29] = Some(item(other, 2));
                        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                        assert!(bench.pickup(37, 0));
                        for &cell in &plank_cells[..plank_cells.len() - usize::from(mixed)] {
                            assert!(bench.pickup(cell + row, 1));
                        }
                        assert!(bench.pickup(37, 0));
                        if mixed {
                            assert!(bench.pickup(39, 0));
                            assert!(bench.pickup(plank_cells.last().unwrap() + row, 1));
                            assert!(bench.pickup(39, 0));
                        }
                        assert!(bench.pickup(38, 0));
                        for &cell in stick_cells {
                            assert!(bench.pickup(cell + row, 1));
                        }
                        assert!(bench.pickup(38, 0));
                        if mixed {
                            assert!(bench.result().is_none());
                            assert!(bench.craft_plan(false).is_none());
                            assert_eq!(bench.backpack, backpack);
                        } else {
                            let output = item(&format!("{wood}_{part}"), count);
                            assert_eq!(bench.result(), Some(output));
                            let plan = bench.craft_plan(false).unwrap();
                            assert_eq!(plan.backpack[35], Some(output));
                            assert_eq!(
                                plan.backpack[27],
                                Some(item(&planks, 6 - plank_cells.len() as i32))
                            );
                            assert_eq!(
                                plan.backpack[28],
                                Some(item("stick", 6 - stick_cells.len() as i32))
                            );
                            assert_eq!(plan.backpack[29], backpack[29]);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn exact_classic_wood_doors_and_trapdoors_reject_mixed_species() {
        for wood in ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"] {
            let planks = format!("{wood}_planks");
            for (cells, part, count) in [
                ([1, 2, 4, 5, 7, 8], "door", 3),
                ([2, 3, 5, 6, 8, 9], "door", 3),
                ([1, 2, 3, 4, 5, 6], "trapdoor", 2),
                ([4, 5, 6, 7, 8, 9], "trapdoor", 2),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(&planks, 7));
                backpack[28] = Some(item(
                    if wood == "oak" {
                        "spruce_planks"
                    } else {
                        "oak_planks"
                    },
                    1,
                ));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in &cells[..5] {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(cells[5], 0));
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
                assert!(bench.pickup(cells[5], 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(cells[5], 1));
                assert!(bench.pickup(37, 0));
                let result = item(&format!("{wood}_{part}"), count);
                assert_eq!(bench.result(), Some(result));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(result));
                assert_eq!(plan.backpack[27], Some(item(&planks, 1)));
                assert_eq!(plan.backpack[28], backpack[28]);
            }
        }
    }

    #[test]
    fn exact_cauldron_and_hopper_keep_distinct_shapes_and_iron_debits() {
        for (cells, chest_pos, result, remainder) in [
            (&[1, 3, 4, 6, 7, 8, 9][..], None, Some("cauldron"), 1),
            (&[1, 3, 4, 6, 8][..], Some(5), Some("hopper"), 3),
            (&[1, 3, 4, 6, 7, 9][..], None, None, 2),
            (&[1, 3, 4, 6, 8][..], Some(7), None, 3),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_ingot", 8));
            backpack[28] = Some(item("chest", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &slot in cells {
                assert!(bench.pickup(slot, 1));
            }
            assert!(bench.pickup(37, 0));
            if let Some(slot) = chest_pos {
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(slot, 1));
                assert!(bench.pickup(38, 0));
            }
            assert_eq!(bench.result(), result.map(|name| item(name, 1)));
            if let Some(result) = result {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(result, 1)));
                assert_eq!(plan.backpack[27], Some(item("iron_ingot", remainder)));
                assert_eq!(
                    plan.backpack[28],
                    Some(item("chest", if chest_pos.is_some() { 1 } else { 2 }))
                );
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_scaffolding_reserves_six_bamboo_and_only_one_top_string() {
        for (vertical, tie, tie_slot, expected) in [
            ("bamboo", "string", 2, true),
            ("stick", "string", 2, false),
            ("bamboo", "stick", 2, false),
            ("bamboo", "string", 5, false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(vertical, 8));
            backpack[28] = Some(item(tie, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for slot in [1, 3, 4, 6, 7, 9] {
                assert!(bench.pickup(slot, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(tie_slot, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.backpack, backpack);
            assert_eq!(bench.result(), expected.then(|| item("scaffolding", 6)));
            if expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item("scaffolding", 6)));
                assert_eq!(plan.backpack[27], Some(item(vertical, 2)));
                assert_eq!(plan.backpack[28], Some(item(tie, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_concrete_powder_is_shapeless_and_one_dye_fixes_color() {
        for (dye, _, _, _, powder) in DYE_COLORS {
            let parts = [
                ("sand", &[2, 4, 8, 9][..]),
                ("gravel", &[3, 5, 6, 7][..]),
                (dye, &[1][..]),
            ];
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in parts.iter().enumerate() {
                backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in parts.iter().enumerate() {
                assert!(bench.result().is_none());
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(powder, 8)));
            for (i, (name, _)) in parts.iter().enumerate() {
                assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
            }
        }
    }

    #[test]
    fn exact_direct_dye_recipes_keep_the_base_material_and_color() {
        for (dye, _, pane, terracotta, _) in DYE_COLORS {
            for (base, output) in [("glass_pane", pane), ("terracotta", terracotta)] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(base, 9));
                backpack[28] = Some(item(dye, 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in [1, 2, 3, 4, 6, 7, 8, 9] {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.result().is_none());
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(5, 1));
                assert!(bench.pickup(38, 0));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 8)));
                assert_eq!(plan.backpack[27], Some(item(base, 1)));
                assert_eq!(plan.backpack[28], Some(item(dye, 1)));
            }
        }
    }

    #[test]
    fn exact_stained_glass_blocks_and_panes_preserve_color() {
        for (dye, glass, pane, _, _) in DYE_COLORS {
            let mut first = [None; BACKPACK];
            first[27] = Some(item("glass", 9));
            first[28] = Some(item(dye, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), first);
            assert!(bench.pickup(37, 0));
            for cell in [1, 2, 3, 4, 6, 7, 8, 9] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(5, 1));
            assert!(bench.pickup(38, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(glass, 8)));
            assert_eq!(plan.backpack[27], Some(item("glass", 1)));
            assert_eq!(plan.backpack[28], Some(item(dye, 1)));
            let mut bench = Workbench::new(2, BlockPos::new(0, 0, 0), plan.backpack);
            assert!(bench.pickup(45, 0));
            for cell in [4, 5, 6, 7, 8, 9] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(45, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[34], Some(item(pane, 16)));
            assert_eq!(plan.backpack[35], Some(item(glass, 2)));
        }
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("red_stained_glass", 6));
        backpack[28] = Some(item("blue_stained_glass", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 2, 3, 4, 5] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(6, 1));
        assert!(bench.pickup(38, 0));
        assert!(bench.craft_plan(false).is_none());
    }

    #[test]
    fn exact_quartz_workbench_matches_personal_recipes_at_all_offsets() {
        for (input, shape, last_offset, output) in [
            ("quartz", &[0, 1, 3, 4][..], 4, Some(("quartz_block", 1))),
            ("quartz_block", &[0, 1, 3, 4][..], 4, Some(("quartz_bricks", 4))),
            ("quartz_block", &[0, 3][..], 5, Some(("quartz_pillar", 2))),
            ("quartz_block", &[0, 1][..], 1, None),
            ("quartz_pillar", &[0, 1, 3, 4][..], 4, None),
            ("chiseled_quartz_block", &[0, 3][..], 5, None),
            ("smooth_quartz", &[0, 3][..], 5, None),
        ] {
            for offset in 0..=last_offset {
                if shape.len() == 4 && offset == 2 {
                    continue;
                }
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(input, shape.len() as i32 + 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in shape {
                    assert!(bench.pickup(1 + cell + offset, 1));
                }
                assert!(bench.pickup(37, 0));
                let expected = output.map(|(name, count)| item(name, count));
                assert_eq!(bench.result(), expected);
                if let Some(expected) = expected {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(expected));
                    assert_eq!(plan.backpack[27], Some(item(input, 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
        for substitute in ["quartz_pillar", "smooth_quartz", "stick"] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("quartz_block", 2));
            backpack[28] = Some(item(substitute, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cell) in [(37, 1), (38, 4)] {
                assert!(bench.pickup(slot, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(slot, 0));
            }
            assert!(bench.result().is_none());
        }
    }

    #[test]
    fn exact_quartz_masonry_outputs_keep_smooth_separate() {
        for (source, prefix) in [
            ("quartz_block", "quartz"),
            ("chiseled_quartz_block", "quartz"),
            ("quartz_pillar", "quartz"),
            ("smooth_quartz", "smooth_quartz"),
        ] {
            for (cells, suffix, count) in [
                (&[7, 8, 9][..], "slab", 6),
                (&[3, 5, 6, 7, 8, 9][..], "stairs", 4),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(source, cells.len() as i32 + 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(
                    plan.backpack[35],
                    Some(item(&format!("{prefix}_{suffix}"), count))
                );
                assert_eq!(plan.backpack[27], Some(item(source, 1)));
            }
        }
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("quartz_block", 3));
        backpack[28] = Some(item("smooth_quartz", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 1));
        assert!(bench.pickup(2, 1));
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(3, 1));
        assert!(bench.pickup(38, 0));
        assert!(bench.craft_plan(false).is_none());
    }

    #[test]
    fn exact_nether_masonry_keeps_ordinary_and_red_finishes_separate() {
        for (source, prefix) in [
            ("nether_bricks", "nether_brick"),
            ("red_nether_bricks", "red_nether_brick"),
        ] {
            for (cells, suffix, count) in [
                (&[7, 8, 9][..], "slab", 6),
                (&[3, 5, 6, 7, 8, 9][..], "stairs", 4),
                (&[4, 5, 6, 7, 8, 9][..], "wall", 6),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(source, cells.len() as i32 + 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(
                    plan.backpack[35],
                    Some(item(&format!("{prefix}_{suffix}"), count))
                );
                assert_eq!(plan.backpack[27], Some(item(source, 1)));
            }
        }
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("nether_bricks", 3));
        backpack[28] = Some(item("red_nether_bricks", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 1));
        assert!(bench.pickup(2, 1));
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(3, 1));
        assert!(bench.pickup(38, 0));
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn exact_tuff_masonry_workbench_positions_and_debits() {
        let squares: &[&[i16]] = &[&[1, 2, 4, 5], &[2, 3, 5, 6], &[4, 5, 7, 8], &[5, 6, 8, 9]];
        let rows: &[&[i16]] = &[&[1, 2, 3], &[4, 5, 6], &[7, 8, 9]];
        let columns: &[&[i16]] = &[&[1, 4], &[2, 5], &[3, 6], &[4, 7], &[5, 8], &[6, 9]];
        let stage = |inputs: &[(&str, &[i16])]| {
            let mut backpack = [None; BACKPACK];
            for (i, &(source, _)) in inputs.iter().enumerate() {
                backpack[27 + i] = Some(item(source, 8));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, &(_, cells)) in inputs.iter().enumerate() {
                let slot = 37 + i as i16;
                assert!(bench.pickup(slot, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(slot, 0));
            }
            (backpack, bench)
        };
        for (source, output, count, shapes) in [
            ("tuff", "polished_tuff", 4, squares),
            ("polished_tuff", "tuff_bricks", 4, squares),
            ("tuff", "tuff_slab", 6, rows),
            ("tuff_bricks", "tuff_brick_slab", 6, rows),
            ("tuff_slab", "chiseled_tuff", 1, columns),
            ("tuff_brick_slab", "chiseled_tuff_bricks", 1, columns),
        ] {
            for &cells in shapes {
                let (backpack, bench) = stage(&[(source, cells)]);
                assert_eq!(bench.result(), Some(item(output, count)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(source, 8 - cells.len() as i32)));
                assert_eq!(plan.backpack[35], Some(item(output, count)));
                assert_eq!(bench.backpack, backpack);
            }
        }
        let negative: &[&[(&str, &[i16])]] = &[
            &[("tuff", &[1, 2, 3, 4])],
            &[("tuff", &[1, 2]), ("polished_tuff", &[4, 5])],
            &[("tuff_bricks", &[1, 4, 7])],
            &[("tuff_slab", &[1, 2])],
            &[("tuff_slab", &[1]), ("tuff_brick_slab", &[4])],
        ];
        for inputs in negative {
            let (backpack, bench) = stage(inputs);
            assert!(bench.result().is_none());
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_blackstone_workbench_shapes_counts_and_spares() {
        let squares: &[&[i16]] = &[&[1, 2, 4, 5], &[2, 3, 5, 6], &[4, 5, 7, 8], &[5, 6, 8, 9]];
        let rows: &[&[i16]] = &[&[1, 2, 3], &[4, 5, 6], &[7, 8, 9]];
        let walls: &[&[i16]] = &[&[1, 2, 3, 4, 5, 6], &[4, 5, 6, 7, 8, 9]];
        let columns: &[&[i16]] = &[&[1, 4], &[2, 5], &[3, 6], &[4, 7], &[5, 8], &[6, 9]];
        let stairs: &[&[i16]] = &[&[1, 4, 5, 7, 8, 9], &[3, 5, 6, 7, 8, 9]];
        let stage = |inputs: &[(&str, &[i16])]| {
            let mut backpack = [None; BACKPACK];
            for (i, &(source, _)) in inputs.iter().enumerate() {
                backpack[27 + i] = Some(item(source, 8));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, &(_, cells)) in inputs.iter().enumerate() {
                let slot = 37 + i as i16;
                assert!(bench.pickup(slot, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(slot, 0));
            }
            (backpack, bench)
        };
        for (source, output, count, shapes) in [
            ("blackstone", "polished_blackstone", 4, squares),
            ("blackstone", "blackstone_slab", 6, rows),
            ("blackstone", "blackstone_stairs", 4, stairs),
            ("blackstone", "blackstone_wall", 6, walls),
            ("polished_blackstone", "polished_blackstone_bricks", 4, squares),
            ("polished_blackstone", "polished_blackstone_slab", 6, rows),
            ("polished_blackstone", "polished_blackstone_wall", 6, walls),
            ("polished_blackstone", "polished_blackstone_stairs", 4, stairs),
            (
                "polished_blackstone_bricks",
                "polished_blackstone_brick_stairs",
                4,
                stairs,
            ),
            (
                "polished_blackstone_bricks",
                "polished_blackstone_brick_wall",
                6,
                walls,
            ),
            (
                "polished_blackstone_bricks",
                "polished_blackstone_brick_slab",
                6,
                rows,
            ),
            (
                "polished_blackstone_slab",
                "chiseled_polished_blackstone",
                1,
                columns,
            ),
        ] {
            for &cells in shapes {
                let (backpack, bench) = stage(&[(source, cells)]);
                assert_eq!(bench.result(), Some(item(output, count)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(source, 8 - cells.len() as i32)));
                assert_eq!(plan.backpack[35], Some(item(output, count)));
                assert_eq!(bench.backpack, backpack);
            }
        }
        let negative: &[&[(&str, &[i16])]] = &[
            &[("cobbled_deepslate", &[1, 2, 4, 5])],
            &[("cobbled_deepslate", &[1, 2, 3])],
            &[("cobbled_deepslate", &[1, 4, 5, 7, 8, 9])],
            &[("cobbled_deepslate", &[4, 5, 6, 7, 8, 9])],
            &[("blackstone", &[1, 2]), ("cobbled_deepslate", &[3])],
            &[("blackstone", &[1, 4, 5, 7, 8]), ("polished_blackstone", &[9])],
            &[
                ("blackstone", &[4, 5, 6, 7, 8]),
                ("polished_blackstone_bricks", &[9]),
            ],
            &[("blackstone", &[1, 4, 7])],
            &[("blackstone", &[1, 2, 4, 5, 7, 8])], // Same brewing category as blackstone, not the same recipe.
            &[("blackstone", &[1, 2, 4]), ("polished_blackstone", &[5])],
            &[("polished_blackstone", &[1, 4, 7])],
            &[("polished_blackstone", &[1, 2, 4, 5, 7, 8])],
            &[("polished_blackstone_slab", &[1, 2])],
            &[("polished_blackstone_slab", &[1]), ("stone_brick_slab", &[4])],
            &[("polished_blackstone_bricks", &[1, 4, 7])],
            &[("polished_blackstone_bricks", &[1, 2, 4, 5, 7, 8])],
            &[("polished_blackstone_bricks", &[1, 2, 3, 4, 5, 7])],
            &[
                ("polished_blackstone_bricks", &[4, 5, 6, 7, 8]),
                ("polished_blackstone", &[9]),
            ],
            &[
                ("polished_blackstone", &[1, 4, 5, 7, 8]),
                ("polished_blackstone_bricks", &[9]),
            ],
        ];
        for inputs in negative {
            let (backpack, bench) = stage(inputs);
            assert!(bench.result().is_none());
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_tuff_finishes_debit_only_the_homogeneous_shape() {
        let stairs: &[&[i16]] = &[&[1, 4, 5, 7, 8, 9], &[3, 5, 6, 7, 8, 9]];
        let walls: &[&[i16]] = &[&[1, 2, 3, 4, 5, 6], &[4, 5, 6, 7, 8, 9]];
        let slabs: &[&[i16]] = &[&[1, 2, 3], &[4, 5, 6], &[7, 8, 9]];
        let stage = |inputs: &[(&str, &[i16])]| {
            let mut backpack = [None; BACKPACK];
            for (i, &(source, _)) in inputs.iter().enumerate() {
                backpack[27 + i] = Some(item(source, 8));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, &(_, cells)) in inputs.iter().enumerate() {
                let slot = 37 + i as i16;
                assert!(bench.pickup(slot, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(slot, 0));
            }
            (backpack, bench)
        };
        for (source, output, count, shapes) in [
            ("tuff", "tuff_stairs", 4, stairs),
            ("tuff", "tuff_wall", 6, walls),
            ("polished_tuff", "polished_tuff_stairs", 4, stairs),
            ("tuff_bricks", "tuff_brick_stairs", 4, stairs),
            ("polished_tuff", "polished_tuff_wall", 6, walls),
            ("tuff_bricks", "tuff_brick_wall", 6, walls),
            ("polished_tuff", "polished_tuff_slab", 6, slabs),
        ] {
            for &cells in shapes {
                let (backpack, bench) = stage(&[(source, cells)]);
                assert_eq!(bench.result(), Some(item(output, count)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(source, 8 - cells.len() as i32)));
                assert_eq!(plan.backpack[35], Some(item(output, count)));
                assert_eq!(bench.backpack, backpack);
            }
        }
        let negative: &[&[(&str, &[i16])]] = &[
            &[("polished_tuff", &[1, 2, 3, 4, 5, 7])], // Stairs turned upside down.
            &[("tuff_bricks", &[1, 2, 4, 5, 7, 8])],   // Wall rotated.
            &[("polished_tuff", &[1, 4, 7])],          // Slab rotated.
            &[("polished_tuff", &[1, 4, 5, 7, 8]), ("tuff_bricks", &[9])],
            &[("tuff_bricks", &[4, 5, 6, 7, 8]), ("polished_tuff", &[9])],
            &[("polished_tuff", &[1, 2]), ("tuff", &[3])],
            &[("tuff", &[1, 4, 5, 7, 8]), ("polished_tuff", &[9])],
            &[("tuff", &[4, 5, 6, 7, 8]), ("tuff_bricks", &[9])],
            &[("tuff", &[1, 4, 5, 7, 8])],
        ];
        for inputs in negative {
            let (backpack, bench) = stage(inputs);
            assert!(bench.result().is_none());
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_chiseled_masonry_requires_vertical_matching_slabs() {
        for (lower, cells, expected) in [
            ("stone_brick_slab", [5, 8], Some("chiseled_stone_bricks")),
            ("stone_brick_slab", [1, 4], Some("chiseled_stone_bricks")),
            ("stone_brick_slab", [4, 5], None),
            ("sandstone_slab", [5, 8], None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("stone_brick_slab", 2));
            backpack[28] = Some(item(lower, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, cell) in cells.into_iter().enumerate() {
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), expected.map(|name| item(name, 1)));
            if let Some(name) = expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, 1)));
                assert_eq!(plan.backpack[27], Some(item("stone_brick_slab", 1)));
                assert_eq!(plan.backpack[28], Some(item(lower, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_mossy_brick_parts_do_not_mix_finishes() {
        for (ingredients, output) in [
            (
                [("stone_bricks", &[1][..]), ("moss_block", &[8][..])],
                Some(("mossy_stone_bricks", 1)),
            ),
            (
                [("stone_bricks", &[3][..]), ("vine", &[7][..])],
                Some(("mossy_stone_bricks", 1)),
            ),
            (
                [("mossy_stone_bricks", &[7, 8, 9][..]), ("", &[][..])],
                Some(("mossy_stone_brick_slab", 6)),
            ),
            (
                [("mossy_stone_bricks", &[3, 5, 6, 7, 8, 9][..]), ("", &[][..])],
                Some(("mossy_stone_brick_stairs", 4)),
            ),
            (
                [("mossy_stone_bricks", &[1, 2, 3, 4, 5, 6][..]), ("", &[][..])],
                Some(("mossy_stone_brick_wall", 6)),
            ),
            (
                [("mossy_stone_bricks", &[7, 9][..]), ("stone_bricks", &[8][..])],
                None,
            ),
        ] {
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in ingredients.iter().enumerate() {
                if !cells.is_empty() {
                    backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
                }
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in ingredients.iter().enumerate() {
                if cells.is_empty() {
                    continue;
                }
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, count)));
                for (i, (name, cells)) in ingredients.iter().enumerate() {
                    if !cells.is_empty() {
                        assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                    }
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_mossy_cobble_parts_and_debit() {
        for (ingredients, output) in [
            (
                [("cobblestone", &[1][..]), ("vine", &[9][..])],
                Some(("mossy_cobblestone", 1)),
            ),
            (
                [("cobblestone", &[3][..]), ("moss_block", &[7][..])],
                Some(("mossy_cobblestone", 1)),
            ),
            ([("stone", &[1][..]), ("vine", &[9][..])], None),
            (
                [("mossy_cobblestone", &[4, 5, 6][..]), ("", &[][..])],
                Some(("mossy_cobblestone_slab", 6)),
            ),
            (
                [("mossy_cobblestone", &[1, 4, 5, 7, 8, 9][..]), ("", &[][..])],
                Some(("mossy_cobblestone_stairs", 4)),
            ),
            (
                [("mossy_cobblestone", &[4, 5, 6, 7, 8, 9][..]), ("", &[][..])],
                Some(("mossy_cobblestone_wall", 6)),
            ),
        ] {
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in ingredients.iter().enumerate() {
                if !cells.is_empty() {
                    backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
                }
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in ingredients.iter().enumerate() {
                if cells.is_empty() {
                    continue;
                }
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, count)));
                for (i, (name, cells)) in ingredients.iter().enumerate() {
                    if !cells.is_empty() {
                        assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                    }
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_stone_brick_recipes_preserve_finish_and_pay_once() {
        for (input, cells, output) in [
            ("stone", &[5, 6, 8, 9][..], Some(("stone_bricks", 4))),
            ("stone_bricks", &[7, 8, 9][..], Some(("stone_brick_slab", 6))),
            (
                "stone_bricks",
                &[3, 5, 6, 7, 8, 9][..],
                Some(("stone_brick_stairs", 4)),
            ),
            (
                "stone_bricks",
                &[4, 5, 6, 7, 8, 9][..],
                Some(("stone_brick_wall", 6)),
            ),
            ("stone", &[4, 5, 6, 7, 8, 9][..], None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(input, cells.len() as i32 + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), output.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, count)));
                assert_eq!(plan.backpack[27], Some(item(input, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_prismarine_stairs_require_one_finish_in_either_mirror() {
        for (outer, final_part, result) in [
            ("prismarine", "prismarine", Some("prismarine_stairs")),
            (
                "prismarine_bricks",
                "prismarine_bricks",
                Some("prismarine_brick_stairs"),
            ),
            (
                "dark_prismarine",
                "dark_prismarine",
                Some("dark_prismarine_stairs"),
            ),
            ("prismarine", "prismarine_bricks", None),
            ("dark_prismarine", "prismarine", None),
            ("prismarine_bricks", "prismarine_shard", None),
        ] {
            for cells in [[1, 4, 5, 7, 8], [3, 5, 6, 7, 8]] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(outer, 6));
                backpack[28] = Some(item(final_part, 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.result().is_none());
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(9, 1));
                assert!(bench.pickup(38, 0));
                assert_eq!(bench.result(), result.map(|name| item(name, 4)));
                if let Some(name) = result {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item(name, 4)));
                    assert_eq!(plan.backpack[27], Some(item(outer, 1)));
                    assert_eq!(plan.backpack[28], Some(item(final_part, 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
    }

    #[test]
    fn exact_classic_stairs_keep_species_and_allow_both_mirrors() {
        for (outer, final_part, result) in [
            ("oak_planks", "oak_planks", Some("oak_stairs")),
            ("birch_planks", "birch_planks", Some("birch_stairs")),
            ("stone", "stone", Some("stone_stairs")),
            ("cobblestone", "cobblestone", Some("cobblestone_stairs")),
            ("oak_planks", "birch_planks", None),
            ("stone", "cobblestone", None),
        ] {
            for cells in [[1, 4, 5, 7, 8], [3, 5, 6, 7, 8]] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(outer, 6));
                backpack[28] = Some(item(final_part, 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.result().is_none());
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(9, 1));
                assert!(bench.pickup(38, 0));
                assert_eq!(bench.result(), result.map(|name| item(name, 4)));
                if let Some(name) = result {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item(name, 4)));
                    assert_eq!(plan.backpack[27], Some(item(outer, 1)));
                    assert_eq!(plan.backpack[28], Some(item(final_part, 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
    }

    #[test]
    fn exact_iron_armor_shapes_allow_only_native_offsets_and_debit_each_ingot() {
        for (cells, output) in [
            (&[1, 2, 3, 4, 6][..], Some("iron_helmet")),
            (&[4, 5, 6, 7, 9][..], Some("iron_helmet")),
            (&[1, 3, 4, 5, 6, 7, 8, 9][..], Some("iron_chestplate")),
            (&[1, 2, 3, 4, 6, 7, 9][..], Some("iron_leggings")),
            (&[1, 3, 4, 6][..], Some("iron_boots")),
            (&[4, 6, 7, 9][..], Some("iron_boots")),
            (&[1, 2, 3, 4, 5][..], None),
            (&[1, 2, 4, 5][..], Some("iron_trapdoor")),
        ] {
            let count = cells.len() as i32;
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_ingot", count + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                assert_eq!(plan.backpack[27], Some(item("iron_ingot", 1)));
            }
        }
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("iron_ingot", 3));
        backpack[28] = Some(item("gold_ingot", 1));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 3, 4] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(6, 1));
        assert!(bench.result().is_none());
    }

    #[test]
    fn exact_shield_accepts_mixed_planks_only_around_its_top_iron() {
        for (metal, iron_cell, extra, valid) in [
            ("iron_ingot", 2, false, true),
            ("iron_ingot", 7, false, false),
            ("gold_ingot", 2, false, false),
            ("iron_ingot", 2, true, false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("oak_planks", 4));
            backpack[28] = Some(item("birch_planks", 5));
            backpack[29] = Some(item(metal, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, slots) in [(37, &[1, 3, 5][..]), (38, &[4, 6, 8][..]), (39, &[iron_cell][..])] {
                assert!(bench.pickup(source, 0));
                for &slot in slots {
                    assert!(bench.pickup(slot, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            if extra {
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(9, 1));
                assert!(bench.pickup(38, 0));
            }
            assert_eq!(bench.result(), valid.then(|| item("shield", 1)));
            if let Some(plan) = bench.craft_plan(false) {
                assert!(valid);
                assert_eq!(plan.backpack[35], Some(item("shield", 1)));
                assert_eq!(plan.backpack[27], Some(item("oak_planks", 1)));
                assert_eq!(plan.backpack[28], Some(item("birch_planks", 2)));
                assert_eq!(plan.backpack[29], Some(item("iron_ingot", 1)));
            } else {
                assert!(!valid);
            }
        }
    }

    #[test]
    fn exact_soul_torch_vertical_recipe_accepts_both_fuels_and_bases() {
        for fuel in ["coal", "charcoal"] {
            for base in ["soul_sand", "soul_soil", "sand"] {
                for col in 1..=3 {
                    for (cells, oriented) in [
                        ([col, col + 3, col + 6], true),
                        ([col + 6, col + 3, col], false),
                        ([1, 2, 3], false),
                    ] {
                        let names = [fuel, "stick", base];
                        let mut backpack = [None; BACKPACK];
                        for (i, name) in names.into_iter().enumerate() {
                            backpack[27 + i] = Some(item(name, 2));
                        }
                        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                        for (i, cell) in cells.into_iter().enumerate() {
                            let source = 37 + i as i16;
                            assert!(bench.pickup(source, 0));
                            assert!(bench.pickup(cell, 1));
                            assert!(bench.pickup(source, 0));
                        }
                        let valid = oriented && base != "sand";
                        assert_eq!(bench.result(), valid.then(|| item("soul_torch", 4)));
                        if let Some(plan) = bench.craft_plan(false) {
                            assert!(valid);
                            assert_eq!(plan.backpack[35], Some(item("soul_torch", 4)));
                            for (i, name) in names.into_iter().enumerate() {
                                assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                            }
                        } else {
                            assert!(!valid);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn exact_harvest_build_recipes_reject_wrong_orientation_and_center() {
        for (ingredients, output) in [
            (
                [("carved_pumpkin", &[3][..]), ("torch", &[6][..])],
                Some("jack_o_lantern"),
            ),
            (
                [("carved_pumpkin", &[5][..]), ("torch", &[8][..])],
                Some("jack_o_lantern"),
            ),
            ([("carved_pumpkin", &[8][..]), ("torch", &[5][..])], None),
            ([("carved_pumpkin", &[1][..]), ("soul_torch", &[4][..])], None),
            (
                [("redstone", &[2, 4, 6, 8][..]), ("hay_block", &[5][..])],
                Some("target"),
            ),
            (
                [("redstone", &[2, 4, 6, 8][..]), ("carved_pumpkin", &[5][..])],
                None,
            ),
        ] {
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in ingredients.iter().enumerate() {
                backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in ingredients.iter().enumerate() {
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                for (i, (name, _)) in ingredients.iter().enumerate() {
                    assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_map_and_armor_stand_recipes_reject_wrong_parts() {
        for (outer, insert, cells, middle, output) in [
            ("paper", "compass", &[1, 2, 3, 4, 6, 7, 8, 9][..], 5, Some("map")),
            ("paper", "diamond", &[1, 2, 3, 4, 6, 7, 8, 9][..], 5, None),
            (
                "stick",
                "smooth_stone_slab",
                &[1, 2, 3, 5, 7, 9][..],
                8,
                Some("armor_stand"),
            ),
            ("stick", "stone_slab", &[1, 2, 3, 5, 7, 9][..], 8, None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(outer, cells.len() as i32 + 1));
            backpack[28] = Some(item(insert, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(middle, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                assert_eq!(plan.backpack[27], Some(item(outer, 1)));
                assert_eq!(plan.backpack[28], Some(item(insert, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn end_rod_recipe_requires_vertical_order_and_consumes_one_each() {
        for version in ProtocolVersion::ALL {
            for (rod, fruit, valid) in [
                (1, 4, true),
                (2, 5, true),
                (3, 6, true),
                (4, 7, true),
                (5, 8, true),
                (6, 9, true),
                (4, 1, false),
                (1, 2, false),
                (1, 7, false),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("blaze_rod", 2));
                backpack[28] = Some(item("popped_chorus_fruit", 2));
                let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                for (source, cell) in [(37, rod), (38, fruit)] {
                    assert!(bench.pickup(source, 0));
                    assert!(bench.pickup(cell, 1));
                    assert!(bench.pickup(source, 0));
                }
                assert_eq!(bench.result(), valid.then(|| item("end_rod", 4)));
                if valid {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item("end_rod", 4)));
                    assert_eq!(plan.backpack[27], Some(item("blaze_rod", 1)));
                    assert_eq!(plan.backpack[28], Some(item("popped_chorus_fruit", 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
    }

    #[test]
    fn sticky_piston_requires_adjacent_slime_above_and_debits_once() {
        for version in ProtocolVersion::ALL {
            for (rod, fruit, valid) in [
                (1, 4, true),
                (2, 5, true),
                (3, 6, true),
                (4, 7, true),
                (5, 8, true),
                (6, 9, true),
                (4, 1, false),
                (1, 2, false),
                (1, 7, false),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("slime_ball", 2));
                backpack[28] = Some(item("piston", 2));
                let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                for (source, cell) in [(37, rod), (38, fruit)] {
                    assert!(bench.pickup(source, 0));
                    assert!(bench.pickup(cell, 1));
                    assert!(bench.pickup(source, 0));
                }
                assert_eq!(bench.result(), valid.then(|| item("sticky_piston", 1)));
                if valid {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item("sticky_piston", 1)));
                    assert_eq!(plan.backpack[27], Some(item("slime_ball", 1)));
                    assert_eq!(plan.backpack[28], Some(item("piston", 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
    }

    #[test]
    fn exact_respawn_anchor_preserves_inputs_and_rejects_mixed_rows() {
        for version in ProtocolVersion::ALL {
            for (middle, edge, valid) in [
                ("glowstone", "crying_obsidian", true),
                ("glowstone_dust", "crying_obsidian", false),
                ("glowstone", "obsidian", false),
            ] {
                let parts = [
                    ("crying_obsidian", &[1, 2, 3, 7, 8][..]),
                    (middle, &[4, 5, 6][..]),
                    (edge, &[9][..]),
                ];
                let mut backpack = [None; BACKPACK];
                for (i, (name, slots)) in parts.iter().enumerate() {
                    backpack[27 + i] = Some(item(name, slots.len() as i32 + 1));
                }
                let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                for (i, (_, slots)) in parts.iter().enumerate() {
                    let source = 37 + i as i16;
                    assert!(bench.pickup(source, 0));
                    for &cell in *slots {
                        assert!(bench.pickup(cell, 1));
                    }
                    assert!(bench.pickup(source, 0));
                }
                let expected = valid.then(|| item("respawn_anchor", 1));
                assert_eq!(bench.result(), expected);
                if valid {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], expected);
                    for (i, (name, _)) in parts.iter().enumerate() {
                        assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                    }
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_beacon_recipe_places_only_one_star_in_the_center() {
        for (center, base, expected) in [
            ("nether_star", "obsidian", Some("beacon")),
            ("diamond", "obsidian", None),
            ("nether_star", "glass", None),
        ] {
            let parts = [
                ("glass", &[1, 2, 3, 4, 6][..]),
                (base, &[7, 8, 9][..]),
                (center, &[5][..]),
            ];
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in parts.iter().enumerate() {
                backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in parts.iter().enumerate() {
                assert!(bench.result().is_none());
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), expected.map(|name| item(name, 1)));
            if let Some(output) = expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                for (i, (name, _)) in parts.iter().enumerate() {
                    assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_magma_cream_workbench_matches_personal_recipe_and_debit() {
        for (second, cells, extra, valid) in [
            ("slime_ball", [1, 9], false, true),
            ("slime_ball", [8, 2], false, true),
            ("slime_ball", [5, 6], true, false),
            ("blaze_powder", [1, 9], false, false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("blaze_powder", 3));
            backpack[28] = Some(item(second, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cell) in [37, 38].into_iter().zip(cells) {
                assert!(bench.pickup(slot, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(slot, 0));
            }
            if extra {
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(3, 1));
                assert!(bench.pickup(37, 0));
            }
            assert_eq!(bench.result(), valid.then(|| item("magma_cream", 1)));
            if valid {
                let plan = bench.craft_plan(false).unwrap();
                let mut expected = backpack;
                expected[27] = Some(item("blaze_powder", 2));
                expected[28] = Some(item("slime_ball", 1));
                expected[35] = Some(item("magma_cream", 1));
                assert_eq!(plan.backpack, expected);
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_ender_provisioning_recipes() {
        for (ingredients, output) in [
            (
                [("blaze_rod", &[8][..]), ("", &[][..])],
                Some(("blaze_powder", 2)),
            ),
            (
                [("blaze_powder", &[9][..]), ("ender_pearl", &[1][..])],
                Some(("ender_eye", 1)),
            ),
            (
                [
                    ("obsidian", &[1, 2, 3, 4, 6, 7, 8, 9][..]),
                    ("ender_eye", &[5][..]),
                ],
                Some(("ender_chest", 1)),
            ),
            (
                [
                    ("obsidian", &[1, 2, 3, 4, 6, 7, 8, 9][..]),
                    ("ender_pearl", &[5][..]),
                ],
                None,
            ),
        ] {
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in ingredients.iter().enumerate() {
                if !cells.is_empty() {
                    backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
                }
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in ingredients.iter().enumerate() {
                if cells.is_empty() {
                    continue;
                }
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, count)));
                for (i, (name, cells)) in ingredients.iter().enumerate() {
                    if !cells.is_empty() {
                        assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                    }
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_wooden_workshops_accept_tagged_wood_and_reject_wrong_shapes() {
        for (ingredients, output) in [
            (
                [
                    ("oak_planks", &[1, 3, 4, 6, 7, 9][..]),
                    ("birch_slab", &[2, 8][..]),
                ],
                Some("barrel"),
            ),
            (
                [
                    ("oak_planks", &[1, 3, 4, 6, 7, 9][..]),
                    ("birch_slab", &[2, 5][..]),
                ],
                None,
            ),
            (
                [("oak_slab", &[1, 3, 4, 6, 7, 9][..]), ("birch_slab", &[8][..])],
                Some("composter"),
            ),
            (
                [("oak_slab", &[1, 3, 4, 6, 7, 9][..]), ("birch_planks", &[8][..])],
                None,
            ),
            (
                [("string", &[1, 2][..]), ("oak_planks", &[4, 5][..])],
                Some("loom"),
            ),
            (
                [("string", &[5, 6][..]), ("birch_planks", &[8, 9][..])],
                Some("loom"),
            ),
            ([("string", &[8, 9][..]), ("birch_planks", &[5, 6][..])], None),
        ] {
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in ingredients.iter().enumerate() {
                backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in ingredients.iter().enumerate() {
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                for (i, (name, _)) in ingredients.iter().enumerate() {
                    assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_workstation_recipes_support_both_columns_and_preserve_doors() {
        for left in [0, 1] {
            for (top_a, top_b, output) in [
                ("iron_ingot", "iron_ingot", Some(("smithing_table", 1))),
                ("flint", "flint", Some(("fletching_table", 1))),
                ("paper", "paper", Some(("cartography_table", 1))),
                ("oak_planks", "oak_planks", Some(("oak_door", 3))),
                ("iron_ingot", "flint", None),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item("oak_planks", 5));
                backpack[28] = Some(item(top_a, 2));
                backpack[29] = Some(item(top_b, 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                for (source, cells) in [(37, &[4, 5, 7, 8][..]), (38, &[1][..]), (39, &[2][..])] {
                    assert!(bench.pickup(source, 0));
                    for &cell in cells {
                        assert!(bench.pickup(cell + left, 1));
                    }
                    assert!(bench.pickup(source, 0));
                }
                assert_eq!(bench.result(), output.map(|(name, count)| item(name, count)));
                if let Some((name, count)) = output {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item(name, count)));
                    assert_eq!(plan.backpack[27], Some(item("oak_planks", 1)));
                    assert_eq!(plan.backpack[28], Some(item(top_a, 1)));
                    assert_eq!(plan.backpack[29], Some(item(top_b, 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                    assert_eq!(bench.backpack, backpack);
                }
            }
        }
    }

    #[test]
    fn exact_display_and_music_crafts_use_their_own_rings() {
        for (outer, center, output) in [
            ("stick", "leather", Some("item_frame")),
            ("stick", "white_wool", Some("painting")),
            ("stick", "blue_wool", Some("painting")),
            ("oak_planks", "diamond", Some("jukebox")),
            ("oak_planks", "white_wool", None),
            ("stick", "diamond", None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(outer, 9));
            backpack[28] = Some(item(center, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [1, 2, 3, 4, 6, 7, 8, 9] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(5, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                assert_eq!(plan.backpack[27], Some(item(outer, 1)));
                assert_eq!(plan.backpack[28], Some(item(center, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_anvil_and_enchanting_table_only_debit_their_own_materials() {
        for (ingredients, output) in [
            (
                [
                    ("iron_block", &[1, 2, 3][..]),
                    ("iron_ingot", &[5, 7, 8, 9][..]),
                    ("", &[][..]),
                ],
                Some("anvil"),
            ),
            (
                [
                    ("iron_ingot", &[1, 2, 3][..]),
                    ("iron_block", &[5, 7, 8, 9][..]),
                    ("", &[][..]),
                ],
                None,
            ),
            (
                [
                    ("obsidian", &[5, 7, 8, 9][..]),
                    ("diamond", &[4, 6][..]),
                    ("book", &[2][..]),
                ],
                Some("enchanting_table"),
            ),
            (
                [
                    ("obsidian", &[5, 7, 8, 9][..]),
                    ("diamond", &[2, 6][..]),
                    ("book", &[4][..]),
                ],
                None,
            ),
        ] {
            let mut backpack = [None; BACKPACK];
            for (i, (name, cells)) in ingredients.iter().enumerate() {
                if !cells.is_empty() {
                    backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
                }
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in ingredients.iter().enumerate() {
                if cells.is_empty() {
                    continue;
                }
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                for (i, (name, cells)) in ingredients.iter().enumerate() {
                    if !cells.is_empty() {
                        assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                    }
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_bookshelf_and_lectern_recipes_require_only_their_own_centers() {
        for (outer, middle, replacement, output) in [
            (
                ("oak_planks", &[1, 2, 3][..]),
                ("book", &[4, 5, 6][..]),
                ("birch_planks", &[7, 8, 9][..]),
                Some("bookshelf"),
            ),
            (
                ("oak_planks", &[1, 2, 3][..]),
                ("bookshelf", &[4, 5, 6][..]),
                ("birch_planks", &[7, 8, 9][..]),
                None,
            ),
            (
                ("oak_slab", &[1, 2, 3][..]),
                ("bookshelf", &[5][..]),
                ("birch_slab", &[8][..]),
                Some("lectern"),
            ),
            (
                ("oak_slab", &[1, 2, 3][..]),
                ("book", &[5][..]),
                ("birch_slab", &[8][..]),
                None,
            ),
        ] {
            let parts = [outer, middle, replacement];
            let mut backpack = [None; BACKPACK];
            for (i, (kind, cells)) in parts.iter().enumerate() {
                backpack[27 + i] = Some(item(kind, cells.len() as i32 + 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (i, (_, cells)) in parts.iter().enumerate() {
                let source = 37 + i as i16;
                assert!(bench.pickup(source, 0));
                for &cell in *cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), output.map(|name| item(name, 1)));
            if let Some(output) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                for (i, (name, _)) in parts.iter().enumerate() {
                    assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_glow_item_frame_is_shapeless_and_debits_only_on_supported_clients() {
        for version in ProtocolVersion::ALL {
            for (inputs, slots, correct) in [
                (["item_frame", "glow_ink_sac"], [1, 9], true),
                (["glow_ink_sac", "item_frame"], [4, 5], true),
                (["item_frame", "ink_sac"], [1, 9], false),
                (["glow_item_frame", "glow_ink_sac"], [1, 9], false),
                (["item_frame", "item_frame"], [1, 9], false),
            ] {
                let mut backpack = [None; BACKPACK];
                for (i, input) in inputs.iter().enumerate() {
                    backpack[27 + i] = Some(item(input, 2));
                }
                let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                for (i, slot) in slots.into_iter().enumerate() {
                    let source = 37 + i as i16;
                    if inputs[i] == "glow_item_frame" {
                        // An already-glowing frame is not an admitted ingredient.
                        assert!(!bench.pickup(source, 0));
                    } else {
                        assert!(bench.pickup(source, 0), "{version:?} {inputs:?}");
                        assert!(bench.pickup(slot, 1));
                        assert!(bench.pickup(source, 0));
                    }
                }
                let supported = correct && version != ProtocolVersion::V1_16_5;
                let output = supported.then(|| item("glow_item_frame", 1));
                assert_eq!(bench.result(), output);
                if supported {
                    let paid = bench.craft_plan(false).unwrap();
                    assert_eq!(paid.backpack[35], output);
                    assert_eq!(paid.backpack[27], Some(item(inputs[0], 1)));
                    assert_eq!(paid.backpack[28], Some(item(inputs[1], 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_chiseled_bookshelf_accepts_mixed_wooden_rows_and_debits_nine_items() {
        for version in ProtocolVersion::ALL {
            for (middle, cells, valid) in [
                ("oak_slab", &[4, 6][..], true),
                ("stone_slab", &[4, 6][..], false),
                ("book", &[4, 6][..], false),
                ("oak_planks", &[4, 6][..], false),
                ("oak_slab", &[4][..], false),
            ] {
                let parts = [
                    ("oak_planks", &[1, 2, 3][..]),
                    ("birch_planks", &[7, 8, 9][..]),
                    (middle, cells),
                    ("warped_slab", &[5][..]),
                ];
                let mut backpack = [None; BACKPACK];
                for (i, (name, slots)) in parts.iter().enumerate() {
                    backpack[27 + i] = Some(item(name, slots.len() as i32 + 1));
                }
                let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                for (i, (_, slots)) in parts.iter().enumerate() {
                    let source = 37 + i as i16;
                    assert!(bench.pickup(source, 0));
                    for &cell in *slots {
                        assert!(bench.pickup(cell, 1));
                    }
                    assert!(bench.pickup(source, 0));
                }
                let output =
                    (valid && version != ProtocolVersion::V1_16_5).then(|| item("chiseled_bookshelf", 1));
                assert_eq!(bench.result(), output);
                if let Some(output) = output {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(output));
                    for (i, (name, _)) in parts.iter().enumerate() {
                        assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                    }
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_wooden_slabs_and_daylight_detector_preserve_ingredient_counts() {
        for (alternate, expected) in [("oak_planks", Some("oak_slab")), ("birch_planks", None)] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("oak_planks", 3));
            backpack[28] = Some(item(alternate, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, cells) in [(37, &[4, 5][..]), (38, &[6][..])] {
                assert!(bench.pickup(source, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), expected.map(|name| item(name, 6)));
        }
        let mut backpack = [None; BACKPACK];
        let parts = [
            ("glass", &[1, 2, 3][..]),
            ("quartz", &[4, 5, 6][..]),
            ("oak_slab", &[7, 9][..]),
            ("birch_slab", &[8][..]),
        ];
        for (i, (name, cells)) in parts.iter().enumerate() {
            backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
        }
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        for (i, (_, cells)) in parts.iter().enumerate() {
            assert!(bench.result().is_none());
            let source = 37 + i as i16;
            assert!(bench.pickup(source, 0));
            for &cell in *cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(source, 0));
        }
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[35], Some(item("daylight_detector", 1)));
        for (i, (name, _)) in parts.iter().enumerate() {
            assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
        }
    }

    #[test]
    fn exact_grindstone_and_stonecutter_craft_shapes() {
        for offset in [0, 3] {
            for (ingredients, output) in [
                (
                    [
                        ("stone", &[4, 5, 6][..]),
                        ("iron_ingot", &[2][..]),
                        ("", &[][..]),
                        ("", &[][..]),
                    ],
                    Some("stonecutter"),
                ),
                (
                    [
                        ("smooth_stone", &[4, 5, 6][..]),
                        ("iron_ingot", &[2][..]),
                        ("", &[][..]),
                        ("", &[][..]),
                    ],
                    None,
                ),
                (
                    [
                        ("stick", &[1, 3][..]),
                        ("oak_planks", &[4][..]),
                        ("birch_planks", &[6][..]),
                        ("stone_slab", &[2][..]),
                    ],
                    Some("grindstone"),
                ),
                (
                    [
                        ("stick", &[1, 3][..]),
                        ("oak_planks", &[4][..]),
                        ("birch_planks", &[6][..]),
                        ("smooth_stone_slab", &[2][..]),
                    ],
                    None,
                ),
            ] {
                let mut backpack = [None; BACKPACK];
                for (i, (name, cells)) in ingredients.iter().enumerate() {
                    if !cells.is_empty() {
                        backpack[27 + i] = Some(item(name, cells.len() as i32 + 1));
                    }
                }
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                for (i, (_, cells)) in ingredients.iter().enumerate() {
                    if cells.is_empty() {
                        continue;
                    }
                    let source = 37 + i as i16;
                    assert!(bench.pickup(source, 0));
                    for &cell in *cells {
                        assert!(bench.pickup(cell + offset, 1));
                    }
                    assert!(bench.pickup(source, 0));
                }
                if let Some(output) = output {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item(output, 1)));
                    for (i, (name, cells)) in ingredients.iter().enumerate() {
                        if !cells.is_empty() {
                            assert_eq!(plan.backpack[27 + i], Some(item(name, 1)));
                        }
                    }
                } else {
                    assert!(bench.craft_plan(false).is_none());
                    assert_eq!(bench.backpack, backpack);
                }
            }
        }
    }

    #[test]
    fn exact_comparator_and_stone_slab_recipes() {
        for (stone, expected) in [("stone", "stone_slab"), ("smooth_stone", "smooth_stone_slab")] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(stone, 4));
            backpack[28] = Some(item("redstone_torch", 4));
            backpack[29] = Some(item("quartz", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [7, 8, 9] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(expected, 6)));
            assert_eq!(plan.backpack[27], Some(item(stone, 1)));
            assert!(bench.pickup(38, 0));
            for cell in [2, 4, 6] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(38, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(39, 0));
            assert!(bench.pickup(5, 1));
            assert!(bench.pickup(39, 0));
            assert_eq!(bench.result(), (stone == "stone").then(|| item("comparator", 1)));
            if stone == "stone" {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item("comparator", 1)));
                assert_eq!(plan.backpack[27], Some(item(stone, 1)));
                assert_eq!(plan.backpack[28], Some(item("redstone_torch", 1)));
                assert_eq!(plan.backpack[29], Some(item("quartz", 1)));
            }
        }
    }

    #[test]
    fn exact_wooden_control_recipes_keep_the_plank_species() {
        for (alternate, expected) in [("oak_planks", Some("oak_pressure_plate")), ("birch_planks", None)] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("oak_planks", 2));
            backpack[28] = Some(item(alternate, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(8, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item("oak_button", 1)));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), expected.map(|name| item(name, 1)));
            if let Some(name) = expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, 1)));
                assert_eq!(plan.backpack[27], Some(item("oak_planks", 1)));
                assert_eq!(plan.backpack[28], Some(item(alternate, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_masonry_and_weighted_controls() {
        for (input, output) in [
            ("stone", "stone_pressure_plate"),
            ("polished_blackstone", "polished_blackstone_pressure_plate"),
            ("iron_ingot", "heavy_weighted_pressure_plate"),
            ("gold_ingot", "light_weighted_pressure_plate"),
        ] {
            for (cells, valid) in [
                ([1, 2], true),
                ([2, 3], true),
                ([4, 5], true),
                ([5, 6], true),
                ([7, 8], true),
                ([8, 9], true),
                ([2, 5], false),
                ([1, 3], false),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(input, 3));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert_eq!(bench.result(), valid.then(|| item(output, 1)));
                if valid {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[35], Some(item(output, 1)));
                    assert_eq!(plan.backpack[27], Some(item(input, 1)));
                }
            }
        }
        for (input, output) in [
            ("stone", "stone_button"),
            ("polished_blackstone", "polished_blackstone_button"),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(input, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(output, 1)));
            assert_eq!(plan.backpack[27], Some(item(input, 1)));
        }
    }

    #[test]
    fn exact_utility_minecarts_allow_any_two_cells() {
        for (add_on, expected) in [
            ("chest", Some("chest_minecart")),
            ("hopper", Some("hopper_minecart")),
            ("furnace", Some("furnace_minecart")),
            ("tnt", Some("tnt_minecart")),
            ("trapped_chest", None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("minecart", 1));
            backpack[28] = Some(item(add_on, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(9, 0));
            if expected.is_some() {
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(1, 1));
                assert!(bench.pickup(38, 0));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], expected.map(|name| item(name, 1)));
                assert_eq!(plan.backpack[27], None);
                assert_eq!(plan.backpack[28], Some(item(add_on, 1)));
            } else {
                assert!(!bench.pickup(38, 0));
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_minecart_shape_accepts_two_offsets_without_consuming_extra_iron() {
        for (cells, output) in [
            ([1, 3, 4, 5, 6], Some("minecart")),
            ([4, 6, 7, 8, 9], Some("minecart")),
            ([4, 5, 6, 7, 9], Some("iron_helmet")),
            ([1, 2, 3, 5, 7], None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_ingot", 6));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            if let Some(output) = output {
                assert_eq!(bench.result(), Some(item(output, 1)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(output, 1)));
                assert_eq!(plan.backpack[27], Some(item("iron_ingot", 1)));
            } else {
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_rail_recipes_check_both_columns_and_center() {
        for (metal, center, top, bottom, output) in [
            ("iron_ingot", "stick", None, None, Some(("rail", 16))),
            (
                "gold_ingot",
                "stick",
                None,
                Some("redstone"),
                Some(("powered_rail", 6)),
            ),
            (
                "iron_ingot",
                "stone_pressure_plate",
                None,
                Some("redstone"),
                Some(("detector_rail", 6)),
            ),
            (
                "iron_ingot",
                "redstone_torch",
                Some("stick"),
                Some("stick"),
                Some(("activator_rail", 6)),
            ),
            ("iron_ingot", "stick", None, Some("redstone"), None),
            ("gold_ingot", "stone_pressure_plate", None, Some("redstone"), None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(metal, 7));
            backpack[28] = Some(item(center, 2));
            if let Some(name) = top {
                backpack[29] = Some(item(name, 2));
            } else if let Some(name) = bottom {
                backpack[29] = Some(item(name, 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [1, 3, 4, 6, 7, 9] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(5, 1));
            assert!(bench.pickup(38, 0));
            if top.or(bottom).is_some() {
                assert!(bench.pickup(39, 0));
                if top.is_some() {
                    assert!(bench.pickup(2, 1));
                }
                if bottom.is_some() {
                    assert!(bench.pickup(8, 1));
                }
            }
            assert_eq!(bench.result(), output.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = output {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, count)));
                assert_eq!(plan.backpack[27], Some(item(metal, 1)));
                assert_eq!(plan.backpack[28], Some(item(center, 1)));
                assert_eq!(plan.backpack[29], None);
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_glowstone_and_lamp_shapes_preserve_backpack_spares() {
        for (center, expected) in [(5, Some("redstone_lamp")), (1, None)] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("redstone", 5));
            backpack[28] = Some(item("glowstone", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [2, 4, 6, 8] {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(center, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), expected.map(|name| item(name, 1)));
            if expected.is_some() {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item("redstone_lamp", 1)));
                assert_eq!(plan.backpack[27], Some(item("redstone", 1)));
                assert_eq!(plan.backpack[28], Some(item("glowstone", 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("glowstone_dust", 6));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [5, 6, 8, 9] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(37, 0));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("glowstone_dust", 2)));
        assert_eq!(plan.backpack[35], Some(item("glowstone", 1)));
    }

    #[test]
    fn exact_iron_nugget_lighting_and_chain_recipes_keep_spares() {
        for (cells, center, result) in [
            (&[1, 2, 3, 4, 6, 7, 8, 9][..], ("torch", 5), Some("lantern")),
            (
                &[1, 2, 3, 4, 6, 7, 8, 9][..],
                ("soul_torch", 5),
                Some("soul_lantern"),
            ),
            (&[1, 3][..], ("iron_ingot", 2), None),
            (&[1, 7][..], ("iron_ingot", 4), Some("iron_chain")),
            (&[2, 8][..], ("iron_ingot", 5), Some("iron_chain")),
            (&[3, 9][..], ("iron_ingot", 6), Some("iron_chain")),
            (&[1, 3][..], ("soul_torch", 2), None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("iron_nugget", 9));
            backpack[28] = Some(item(center.0, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(center.1, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), result.map(|name| item(name, 1)));
            if let Some(result) = result {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(result, 1)));
                assert_eq!(
                    plan.backpack[27],
                    Some(item("iron_nugget", 9 - cells.len() as i32))
                );
                assert_eq!(plan.backpack[28], Some(item(center.0, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_metal_access_shapes_never_mix_iron_and_copper() {
        for (metal, other) in [("iron", "copper"), ("copper", "iron")] {
            let ingot = format!("{metal}_ingot");
            let other = format!("{other}_ingot");
            for (cells, part, amount) in [
                (&[1, 2, 4, 5, 7, 8][..], "door", 3),
                (&[2, 3, 5, 6, 8, 9][..], "door", 3),
                (&[1, 2, 4, 5][..], "trapdoor", 1),
                (&[2, 3, 5, 6][..], "trapdoor", 1),
                (&[4, 5, 7, 8][..], "trapdoor", 1),
                (&[5, 6, 8, 9][..], "trapdoor", 1),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(&ingot, 7));
                backpack[28] = Some(item(&other, 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in &cells[..cells.len() - 1] {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                let last = *cells.last().unwrap();
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(last, 0));
                assert!(bench.craft_plan(false).is_none());
                assert!(bench.pickup(last, 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(last, 1));
                assert!(bench.pickup(37, 0));
                let output = item(&format!("{metal}_{part}"), amount);
                assert_eq!(bench.result(), Some(output));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(output));
                assert_eq!(plan.backpack[27], Some(item(&ingot, 7 - cells.len() as i32)));
                assert_eq!(plan.backpack[28], backpack[28]);
            }
        }
    }

    #[test]
    fn exact_copper_mechanism_patterns_conserve_ingredients_and_finishes() {
        for (prefix, block) in [
            ("", "copper_block"),
            ("exposed_", "exposed_copper"),
            ("weathered_", "weathered_copper"),
            ("oxidized_", "oxidized_copper"),
            ("waxed_", "waxed_copper_block"),
            ("waxed_exposed_", "waxed_exposed_copper"),
            ("waxed_weathered_", "waxed_weathered_copper"),
            ("waxed_oxidized_", "waxed_oxidized_copper"),
        ] {
            for (cells, part, extra) in [
                (&[2, 4, 6, 8][..], "grate", false),
                (&[2, 4, 6][..], "bulb", true),
            ] {
                let other = if block == "copper_block" {
                    "waxed_copper_block"
                } else {
                    "copper_block"
                };
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(block, 5));
                backpack[28] = Some(item("blaze_rod", 2));
                backpack[29] = Some(item("redstone", 2));
                backpack[30] = Some(item(other, 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in &cells[..cells.len() - 1] {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                let last = *cells.last().unwrap();
                assert!(bench.pickup(40, 0));
                assert!(bench.pickup(last, 0));
                if extra {
                    for (source, cell) in [(38, 5), (39, 8)] {
                        assert!(bench.pickup(source, 0));
                        assert!(bench.pickup(cell, 1));
                        assert!(bench.pickup(source, 0));
                    }
                }
                assert!(bench.craft_plan(false).is_none());
                assert!(bench.pickup(last, 0));
                assert!(bench.pickup(40, 0));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(last, 1));
                assert!(bench.pickup(37, 0));
                let output = item(&format!("{prefix}copper_{part}"), 4);
                assert_eq!(bench.result(), Some(output));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(output));
                assert_eq!(plan.backpack[27], Some(item(block, 5 - cells.len() as i32)));
                assert_eq!(plan.backpack[28], Some(item("blaze_rod", 2 - i32::from(extra))));
                assert_eq!(plan.backpack[29], Some(item("redstone", 2 - i32::from(extra))));
            }
        }
        for cells in [[1, 4, 7], [2, 5, 8], [3, 6, 9], [1, 2, 3]] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("copper_ingot", 4));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            if cells[1] == 2 {
                assert!(bench.craft_plan(false).is_none());
            } else {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item("lightning_rod", 1)));
                assert_eq!(plan.backpack[27], Some(item("copper_ingot", 1)));
            }
        }
    }

    #[test]
    fn exact_cut_copper_slabs_and_stairs_preserve_all_finishes_and_mirroring() {
        for cut in [
            "cut_copper",
            "exposed_cut_copper",
            "weathered_cut_copper",
            "oxidized_cut_copper",
            "waxed_cut_copper",
            "waxed_exposed_cut_copper",
            "waxed_weathered_cut_copper",
            "waxed_oxidized_cut_copper",
        ] {
            for (cells, part, amount) in [
                (&[1, 2, 3][..], "slab", 6),
                (&[4, 5, 6][..], "slab", 6),
                (&[7, 8, 9][..], "slab", 6),
                (&[1, 4, 5, 7, 8, 9][..], "stairs", 4),
                (&[3, 5, 6, 7, 8, 9][..], "stairs", 4),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(cut, 7));
                let other = if cut == "cut_copper" {
                    "waxed_cut_copper"
                } else {
                    "cut_copper"
                };
                backpack[28] = Some(item(other, 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for &cell in &cells[..cells.len() - 1] {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(37, 0));
                let last = *cells.last().unwrap();
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(last, 0));
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
                assert!(bench.pickup(last, 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(last, 1));
                assert!(bench.pickup(37, 0));
                let output = item(&format!("{cut}_{part}"), amount);
                assert_eq!(bench.result(), Some(output));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(output));
                assert_eq!(plan.backpack[27], Some(item(cut, 7 - cells.len() as i32)));
                assert_eq!(plan.backpack[28], backpack[28]);
            }
        }
    }

    #[test]
    fn exact_cut_copper_workbench_squares_allow_shifts_not_mixed_finishes() {
        for (block, cut) in [
            ("copper_block", "cut_copper"),
            ("waxed_exposed_copper", "waxed_exposed_cut_copper"),
            ("oxidized_copper", "oxidized_cut_copper"),
        ] {
            for cells in [[1, 2, 4, 5], [2, 3, 5, 6], [4, 5, 7, 8], [5, 6, 8, 9]] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(block, 5));
                backpack[28] = Some(item("exposed_copper", 1));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in &cells[..3] {
                    assert!(bench.pickup(*cell, 1));
                }
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(cells[3], 0));
                assert!(bench.craft_plan(false).is_none());
                assert!(bench.pickup(cells[3], 0));
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(cells[3], 1));
                assert!(bench.pickup(37, 0));
                assert_eq!(bench.result(), Some(item(cut, 4)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(cut, 4)));
                assert_eq!(plan.backpack[27], Some(item(block, 1)));
                assert_eq!(plan.backpack[28], backpack[28]);
            }
        }
    }

    #[test]
    fn exact_copper_storage_squares_never_mix_raw_and_refined_copper() {
        for (source, block, other) in [
            ("copper_ingot", "copper_block", "raw_copper"),
            ("raw_copper", "raw_copper_block", "copper_ingot"),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(source, 10));
            backpack[28] = Some(item(other, 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in 1..=8 {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(9, 0));
            assert!(bench.craft_plan(false).is_none());
            assert!(bench.pickup(9, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item(block, 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item(source, 1)));
            assert_eq!(plan.backpack[28], Some(item(other, 1)));
            assert_eq!(plan.backpack[35], Some(item(block, 1)));

            let mut unpack = Workbench::new(1, BlockPos::new(0, 0, 0), plan.backpack);
            assert!(unpack.pickup(45, 0));
            assert!(unpack.pickup(9, 0));
            assert_eq!(unpack.result(), Some(item(source, 9)));
            let plan = unpack.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[28], Some(item(other, 1)));
            assert_eq!(
                plan.backpack
                    .iter()
                    .flatten()
                    .filter(|stack| stack.item == item(source, 1).item)
                    .map(|stack| stack.count)
                    .sum::<i32>(),
                10
            );
        }
    }

    #[test]
    fn exact_metal_storage_squares_compact_and_unpack_without_losing_spares() {
        for (ingot, block) in [("iron_ingot", "iron_block"), ("gold_ingot", "gold_block")] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(ingot, 10));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in 1..=8 {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.result().is_none());
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item(block, 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item(ingot, 1)));
            assert_eq!(plan.backpack[35], Some(item(block, 1)));

            let mut unpack = Workbench::new(1, BlockPos::new(0, 0, 0), plan.backpack);
            assert!(unpack.pickup(45, 0));
            assert!(unpack.pickup(9, 0));
            assert_eq!(unpack.result(), Some(item(ingot, 9)));
            let plan = unpack.craft_plan(false).unwrap();
            assert_eq!(
                plan.backpack
                    .iter()
                    .flatten()
                    .map(|stack| stack.count)
                    .sum::<i32>(),
                10
            );
            assert!(
                plan.backpack
                    .iter()
                    .flatten()
                    .all(|stack| stack.item == item(ingot, 1).item)
            );
        }
    }

    #[test]
    fn exact_raw_iron_and_gold_storage_reject_refined_pieces() {
        for (resource, block, refined) in [
            ("raw_iron", "raw_iron_block", "iron_ingot"),
            ("raw_gold", "raw_gold_block", "gold_ingot"),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(resource, 10));
            backpack[28] = Some(item(refined, 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in 1..=8 {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(9, 0));
            assert!(bench.craft_plan(false).is_none());
            assert!(bench.pickup(9, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(block, 1)));
            assert_eq!(plan.backpack[27], Some(item(resource, 1)));
            assert_eq!(plan.backpack[28], Some(item(refined, 1)));
            let mut bench = Workbench::new(2, BlockPos::new(0, 0, 0), plan.backpack);
            assert!(bench.pickup(45, 0));
            assert!(bench.pickup(7, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item(resource, 10)));
            assert_eq!(plan.backpack[28], Some(item(refined, 1)));
            assert_eq!(plan.backpack[35], None);
        }
    }

    #[test]
    fn exact_bulk_resource_storage_preserves_surplus_and_unpacks() {
        for (resource, block) in [
            ("bone_meal", "bone_block"),
            ("redstone", "redstone_block"),
            ("dried_kelp", "dried_kelp_block"),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(resource, 10));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in 1..=8 {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.result().is_none());
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(block, 1)));
            assert_eq!(plan.backpack[27], Some(item(resource, 1)));
            let mut bench = Workbench::new(2, BlockPos::new(0, 0, 0), plan.backpack);
            assert!(bench.pickup(45, 0));
            assert!(bench.pickup(7, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item(resource, 10)));
            assert_eq!(plan.backpack[35], None);
        }
    }

    #[test]
    fn exact_gem_storage_recipes_preserve_every_same_kind_item() {
        for (gem, block) in [
            ("diamond", "diamond_block"),
            ("emerald", "emerald_block"),
            ("lapis_lazuli", "lapis_block"),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(gem, 10));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in 1..=8 {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.result().is_none());
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[35], Some(item(block, 1)));
            assert_eq!(plan.backpack[27], Some(item(gem, 1)));
            let mut opened = Workbench::new(2, BlockPos::new(0, 0, 0), plan.backpack);
            assert!(opened.pickup(45, 0));
            assert!(opened.pickup(3, 0));
            let plan = opened.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item(gem, 10)));
            assert_eq!(plan.backpack[35], None);
        }
    }

    #[test]
    fn exact_nine_iron_nuggets_compact_to_one_ingot_and_back() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("iron_nugget", 10));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in 1..=8 {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.result().is_none());
        assert!(bench.pickup(9, 1));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.result(), Some(item("iron_ingot", 1)));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("iron_nugget", 1)));
        assert_eq!(plan.backpack[35], Some(item("iron_ingot", 1)));

        let mut unpack = Workbench::new(1, BlockPos::new(0, 0, 0), plan.backpack);
        assert!(unpack.pickup(45, 0));
        assert!(unpack.pickup(9, 0));
        assert_eq!(unpack.result(), Some(item("iron_nugget", 9)));
        let plan = unpack.craft_plan(false).unwrap();
        assert_eq!(
            plan.backpack
                .iter()
                .flatten()
                .map(|stack| stack.count)
                .sum::<i32>(),
            10
        );
        assert!(
            plan.backpack
                .iter()
                .flatten()
                .all(|stack| stack.item == item("iron_nugget", 1).item)
        );
    }

    #[test]
    fn exact_hay_bale_uses_nine_attested_wheat_and_unpacks_one_unit() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("wheat", 10));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in 1..=8 {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.result().is_none());
        assert!(bench.pickup(9, 1));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.result(), Some(item("hay_block", 1)));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("wheat", 1)));
        assert_eq!(plan.backpack[35], Some(item("hay_block", 1)));

        let mut unpack = Workbench::new(1, BlockPos::new(0, 0, 0), plan.backpack);
        assert!(unpack.pickup(45, 0));
        assert!(unpack.pickup(9, 0));
        assert_eq!(unpack.result(), Some(item("wheat", 9)));
        let plan = unpack.craft_plan(false).unwrap();
        assert_eq!(
            plan.backpack
                .iter()
                .flatten()
                .map(|stack| stack.count)
                .sum::<i32>(),
            10
        );
        assert!(
            plan.backpack
                .iter()
                .flatten()
                .all(|stack| stack.item == item("wheat", 1).item)
        );
    }

    #[test]
    fn exact_polished_stone_squares_keep_palettes_and_debit_four() {
        for version in ProtocolVersion::ALL {
            for (rough, polished, other) in [
                ("granite", "polished_granite", "diorite"),
                ("diorite", "polished_diorite", "andesite"),
                ("andesite", "polished_andesite", "granite"),
            ] {
                for name in [rough, polished, other] {
                    let canonical = item(name, 1).item;
                    assert!(!morecore_data::remap::item_substituted(version, canonical));
                    let wire = morecore_data::remap::item(version, canonical);
                    assert_eq!(
                        morecore_data::remap::item_from(version, i32::from(wire)),
                        Some(canonical)
                    );
                }
                for cells in [
                    [1, 2, 4, 5],
                    [2, 3, 5, 6],
                    [4, 5, 7, 8],
                    [5, 6, 8, 9],
                    [1, 2, 3, 4],
                ] {
                    for mixed in [false, true] {
                        let mut backpack = [None; BACKPACK];
                        backpack[27] = Some(item(rough, 5));
                        backpack[28] = Some(item(other, 2));
                        let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                        assert!(bench.pickup(37, 0));
                        for cell in &cells[..if mixed { 3 } else { 4 }] {
                            assert!(bench.pickup(*cell, 1));
                        }
                        assert!(bench.pickup(37, 0));
                        if mixed {
                            assert!(bench.pickup(38, 0));
                            assert!(bench.pickup(cells[3], 1));
                            assert!(bench.pickup(38, 0));
                        }
                        if mixed || cells == [1, 2, 3, 4] {
                            assert!(bench.result().is_none());
                            assert!(bench.craft_plan(false).is_none());
                        } else {
                            assert_eq!(bench.result(), Some(item(polished, 4)));
                            let mut expected = backpack;
                            expected[27] = Some(item(rough, 1));
                            expected[35] = Some(item(polished, 4));
                            assert_eq!(bench.craft_plan(false).unwrap().backpack, expected);
                        }
                        assert_eq!(bench.backpack, backpack);
                    }
                }
            }
        }
    }

    #[test]
    fn exact_rough_stone_stairs_keep_palette_and_debit_six() {
        for version in ProtocolVersion::ALL {
            for (rough, stairs, other) in [
                ("granite", "granite_stairs", "diorite"),
                ("diorite", "diorite_stairs", "andesite"),
                ("andesite", "andesite_stairs", "granite"),
            ] {
                let canonical = item(stairs, 1).item;
                assert!(!morecore_data::remap::item_substituted(version, canonical));
                let wire = morecore_data::remap::item(version, canonical);
                assert_eq!(
                    morecore_data::remap::item_from(version, i32::from(wire)),
                    Some(canonical)
                );
                for (cells, valid) in [
                    ([1, 4, 5, 7, 8, 9], true),
                    ([3, 5, 6, 7, 8, 9], true),
                    ([1, 2, 3, 4, 5, 7], false),
                ] {
                    for mixed in [false, true] {
                        let mut backpack = [None; BACKPACK];
                        backpack[27] = Some(item(rough, 7));
                        backpack[28] = Some(item(other, 2));
                        let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), backpack, version);
                        assert!(bench.pickup(37, 0));
                        for &cell in &cells[..if mixed { 5 } else { 6 }] {
                            assert!(bench.pickup(cell, 1));
                        }
                        assert!(bench.pickup(37, 0));
                        if mixed {
                            assert!(bench.pickup(38, 0));
                            assert!(bench.pickup(cells[5], 1));
                            assert!(bench.pickup(38, 0));
                        }
                        if valid && !mixed {
                            assert_eq!(bench.result(), Some(item(stairs, 4)));
                            let mut expected = backpack;
                            expected[27] = Some(item(rough, 1));
                            expected[35] = Some(item(stairs, 4));
                            assert_eq!(bench.craft_plan(false).unwrap().backpack, expected);
                        } else {
                            assert!(bench.result().is_none());
                            assert!(bench.craft_plan(false).is_none());
                        }
                        assert_eq!(bench.backpack, backpack);
                    }
                }
            }
        }
    }

    #[test]
    fn bread_requires_one_complete_horizontal_row_of_exact_wheat() {
        for offset in [0_i16, 3, 6] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("wheat", 4));
            backpack[28] = Some(item("sugar_cane", 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [1, 2] {
                assert!(bench.pickup(cell + offset, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(3 + offset, 0));
            assert!(bench.result().is_none());
            assert!(bench.shift_return_grid(3 + offset));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(3 + offset, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item("bread", 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("wheat", 1)));
            assert_eq!(plan.backpack[28], Some(item("sugar_cane", 1)));
            assert_eq!(plan.backpack[35], Some(item("bread", 1)));
        }
    }

    #[test]
    fn paper_requires_one_complete_horizontal_row_of_exact_sugar_cane() {
        for offset in [0_i16, 3, 6] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("sugar_cane", 4));
            backpack[28] = Some(item("stick", 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in [1, 2] {
                assert!(bench.pickup(cell + offset, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(3 + offset, 0));
            assert!(bench.result().is_none());
            assert!(bench.shift_return_grid(3 + offset));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(3 + offset, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item("paper", 3)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("sugar_cane", 1)));
            assert_eq!(plan.backpack[28], Some(item("stick", 1)));
            assert_eq!(plan.backpack[35], Some(item("paper", 3)));
        }
    }

    #[test]
    fn plain_glass_pane_requires_six_exact_glass_at_both_row_offsets() {
        for offset in [0_i16, 3] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("glass", 7));
            backpack[28] = Some(item("stone", 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in 1..=5 {
                assert!(bench.pickup(cell + offset, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(6 + offset, 0));
            assert!(bench.result().is_none());
            assert!(bench.shift_return_grid(6 + offset));
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(6 + offset, 1));
            assert!(bench.pickup(37, 0));
            assert_eq!(bench.result(), Some(item("glass_pane", 16)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("glass", 1)));
            assert_eq!(plan.backpack[28], Some(item("stone", 1)));
            assert_eq!(plan.backpack[35], Some(item("glass_pane", 16)));
        }
    }

    #[test]
    fn repeater_requires_proper_ingredients_and_accepts_both_row_offsets() {
        for offset in [0_i16, 3] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("stone", 4));
            backpack[28] = Some(item("redstone", 2));
            backpack[29] = Some(item("redstone_torch", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cells) in [(37, &[4, 5, 6][..]), (38, &[1][..]), (39, &[2, 3][..])] {
                assert!(bench.pickup(slot, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell + offset, 1));
                }
                if slot != 39 {
                    assert!(bench.pickup(slot, 0));
                }
            }
            assert!(bench.result().is_none());
            assert!(bench.pickup(1 + offset, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(2 + offset, 0));
            assert!(bench.pickup(1 + offset, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(2 + offset, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), Some(item("repeater", 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("stone", 1)));
            assert_eq!(plan.backpack[28], Some(item("redstone", 1)));
            assert_eq!(plan.backpack[29], None);
            assert_eq!(plan.backpack[35], Some(item("repeater", 1)));
        }
    }

    #[test]
    fn right_backpack_pickup_uses_visible_rounded_half_and_refunds_one_only_to_origin() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 1));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 4)));
        assert_eq!(bench.contents().1, Some(item("cobblestone", 5)));
        assert!(bench.pickup(1, 1));
        assert!(!bench.pickup(38, 1));
        assert!(bench.pickup(37, 1));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 5)));
        assert_eq!(bench.contents().1, Some(item("cobblestone", 3)));
        assert!(bench.pickup(37, 0));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 8)));
        assert!(bench.pickup(37, 1));
        assert_eq!(bench.contents().1, Some(item("cobblestone", 4)));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 1)));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 4)));
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn shift_return_only_clears_one_grid_cell_and_refunds_its_exact_backing() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("cobblestone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 1));
        assert!(bench.pickup(2, 1));
        assert!(!bench.shift_return_grid(1)); // Cursor busy.
        assert!(bench.pickup(37, 0));
        assert!(!bench.shift_return_grid(0));
        assert!(!bench.shift_return_grid(38));
        assert!(bench.shift_return_grid(1));
        assert!(!bench.shift_return_grid(1));
        assert_eq!(bench.contents().0[1], None);
        assert_eq!(bench.contents().0[2], Some(item("cobblestone", 1)));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 8)));
        assert_eq!(bench.contents().0[38], Some(item("cobblestone", 2)));
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn shift_stage_uses_first_cell_and_never_merges_provenance_across_sources() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("cobblestone", 2));
        backpack[29] = Some(item("redstone", 1));
        backpack[30] = Some(item("dirt", 1));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 1));
        assert!(bench.pickup(1, 1));
        assert!(!bench.shift_stage_grid(37));
        assert!(bench.pickup(37, 0));
        assert!(bench.shift_stage_grid(37));
        assert!(bench.shift_stage_grid(38));
        assert!(bench.shift_return_grid(2));
        assert!(bench.shift_stage_grid(39));
        assert!(!bench.shift_stage_grid(40));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 9)));
        assert_eq!(bench.contents().0[2], Some(item("redstone", 1)));
        assert_eq!(bench.contents().0[38], Some(item("cobblestone", 2)));
        assert_eq!(bench.contents().0[40], Some(item("dirt", 1)));
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn shift_stage_prefers_exact_origin_over_earlier_same_item() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 64));
        backpack[28] = Some(item("cobblestone", 9));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.shift_stage_grid(37));
        assert!(bench.shift_stage_grid(38));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 64)));
        assert_eq!(bench.contents().0[2], Some(item("cobblestone", 9)));
        assert!(bench.shift_return_grid(2));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(2, 1));
        assert!(bench.pickup(38, 0));
        assert!(bench.shift_stage_grid(38));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 64)));
        assert_eq!(bench.contents().0[2], Some(item("cobblestone", 9)));
        assert_eq!(bench.contents().0[38], None);
        assert_eq!(bench.backpack, backpack);
        assert!(bench.shift_return_grid(2));
        assert_eq!(bench.contents().0[38], Some(item("cobblestone", 9)));
    }

    #[test]
    fn shift_stage_does_not_merge_independent_origins_even_when_grid_is_full() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("cobblestone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for slot in 1..=9 {
            assert!(bench.pickup(slot, 1));
        }
        let staged = bench.contents();
        assert!(!bench.shift_stage_grid(38));
        assert_eq!(bench.contents(), staged);
        assert_eq!(bench.backpack, backpack);
        assert!(bench.shift_return_grid(9));
        assert!(bench.shift_stage_grid(38));
        assert_eq!(bench.contents().0[9], Some(item("cobblestone", 2)));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 1)));
        assert!(bench.shift_return_grid(9));
        assert_eq!(bench.contents().0[38], Some(item("cobblestone", 2)));
    }

    #[test]
    fn numbered_grid_swaps_only_portions_of_its_exact_origin() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("cobblestone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(1, 1));
        assert!(bench.pickup(37, 0));
        assert!(!bench.hotbar_grid(1, 1));
        assert!(bench.hotbar_grid(1, 0));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 8)));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 1)));
        assert!(bench.hotbar_grid(1, 0));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 1)));
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 8)));
        assert_eq!(bench.contents().0[38], Some(item("cobblestone", 2)));
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn numbered_grid_moves_reserve_exact_home_and_keep_canonical_stacks() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("redstone", 2));
        backpack[29] = Some(item("clock", 1));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.hotbar_grid(1, 0));
        assert_eq!(bench.contents().0[1], Some(item("cobblestone", 9)));
        assert_eq!(bench.contents().0[37], None);
        assert!(!bench.hotbar_grid(1, 1));
        assert!(!bench.hotbar_grid(1, 8));
        assert!(!bench.hotbar_grid(1, 40));
        assert!(!bench.hotbar_grid(2, 2));
        assert!(bench.pickup(38, 0));
        assert!(!bench.hotbar_grid(1, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.hotbar_grid(1, 0));
        assert_eq!(bench.contents().0[1], None);
        assert_eq!(bench.contents().0[37], Some(item("cobblestone", 9)));
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn exact_ranged_workbench_recipes_and_rejected_material_substitutions() {
        type RangedCase = (
            &'static str,
            &'static [(&'static str, &'static [i16])],
            Option<(&'static str, i32)>,
        );
        let cases: &[RangedCase] = &[
            (
                "right bow",
                &[("stick", &[2, 4, 8]), ("string", &[3, 6, 9])],
                Some(("bow", 1)),
            ),
            (
                "left bow",
                &[("stick", &[2, 6, 8]), ("string", &[1, 4, 7])],
                Some(("bow", 1)),
            ),
            (
                "row reversed",
                &[("stick", &[2, 4, 8]), ("string", &[1, 6, 9])],
                None,
            ),
            (
                "crossbow",
                &[
                    ("stick", &[1, 3, 8]),
                    ("string", &[4, 6]),
                    ("iron_ingot", &[2]),
                    ("tripwire_hook", &[5]),
                ],
                Some(("crossbow", 1)),
            ),
            (
                "crossbow gold",
                &[
                    ("stick", &[1, 3, 8]),
                    ("string", &[4, 6]),
                    ("gold_ingot", &[2]),
                    ("tripwire_hook", &[5]),
                ],
                None,
            ),
            (
                "left arrows",
                &[("flint", &[1]), ("stick", &[4]), ("feather", &[7])],
                Some(("arrow", 4)),
            ),
            (
                "middle arrows",
                &[("flint", &[2]), ("stick", &[5]), ("feather", &[8])],
                Some(("arrow", 4)),
            ),
            (
                "right arrows",
                &[("flint", &[3]), ("stick", &[6]), ("feather", &[9])],
                Some(("arrow", 4)),
            ),
            (
                "inverted arrows",
                &[("flint", &[9]), ("stick", &[6]), ("feather", &[3])],
                None,
            ),
        ];
        for &(name, ingredients, expected) in cases {
            let mut backpack = [None; BACKPACK];
            for (index, &(material, cells)) in ingredients.iter().enumerate() {
                backpack[27 + index] = Some(item(material, cells.len() as i32 + 1));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (index, &(_, cells)) in ingredients.iter().enumerate() {
                let source = 37 + index as i16;
                assert!(bench.pickup(source, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.backpack, backpack, "{name}");
            assert_eq!(
                bench.result(),
                expected.map(|(id, count)| item(id, count)),
                "{name}"
            );
            if let Some((id, count)) = expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(id, count)));
                for (index, &(material, _)) in ingredients.iter().enumerate() {
                    assert_eq!(plan.backpack[27 + index], Some(item(material, 1)));
                }
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn exact_dispenser_retires_only_the_reserved_plain_bow() {
        for (center, redstone_slot, expected) in [
            (Some("bow"), 8, Some("dispenser")),
            (None, 8, Some("dropper")),
            (Some("stick"), 8, None),
            (Some("bow"), 5, None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("cobblestone", 8));
            backpack[28] = Some(item("redstone", 2));
            backpack[29] = center.map(|name| item(name, 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for slot in [1, 2, 3, 4, 6, 7, 9] {
                assert!(bench.pickup(slot, 1));
            }
            assert!(bench.pickup(37, 0));
            if let Some(slot) = center.map(|_| if redstone_slot == 5 { 8 } else { 5 }) {
                assert!(bench.pickup(39, 0));
                assert!(bench.pickup(slot, 1));
            }
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(redstone_slot, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.backpack, backpack);
            assert_eq!(bench.result(), expected.map(|name| item(name, 1)));
            if let Some(name) = expected {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[35], Some(item(name, 1)));
                assert_eq!(plan.backpack[27], Some(item("cobblestone", 1)));
                assert_eq!(plan.backpack[28], Some(item("redstone", 1)));
                assert_eq!(plan.backpack[29], None);
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
        }
    }

    #[test]
    fn dropper_uses_seven_cobble_and_redstone_at_bottom_middle() {
        let mut backpack = [None; BACKPACK];
        backpack[27] = Some(item("cobblestone", 9));
        backpack[28] = Some(item("redstone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        assert!(bench.pickup(37, 0));
        for cell in [1, 2, 3, 4, 6, 7, 9] {
            assert!(bench.pickup(cell, 1));
        }
        assert!(bench.pickup(37, 0));
        assert!(bench.pickup(38, 0));
        assert!(bench.pickup(5, 1));
        assert!(bench.pickup(38, 0));
        assert!(bench.result().is_none());
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(8, 0));
        assert_eq!(bench.result(), Some(item("dropper", 1)));
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.backpack[27], Some(item("cobblestone", 2)));
        assert_eq!(plan.backpack[28], Some(item("redstone", 1)));
        assert_eq!(plan.backpack[35], Some(item("dropper", 1)));
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn exact_golden_apple_only_accepts_center_apple_and_an_ingot_ring() {
        for (metal, center, expected) in [
            ("gold_ingot", 5, true),
            ("gold_ingot", 4, false),
            ("gold_nugget", 5, false),
            ("gold_block", 5, false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(metal, 9));
            backpack[28] = Some(item("apple", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in (1..=9).filter(|&cell| cell != center) {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(center, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), expected.then(|| item("golden_apple", 1)));
            let plan = bench.craft_plan(false);
            if expected {
                let plan = plan.unwrap();
                assert_eq!(plan.backpack[27], Some(item("gold_ingot", 1)));
                assert_eq!(plan.backpack[28], Some(item("apple", 1)));
                assert_eq!(plan.backpack[35], Some(item("golden_apple", 1)));
            } else {
                assert!(plan.is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_glistering_melon_workbench_requires_centered_slice_and_nuggets() {
        for (metal, center, valid) in [
            ("gold_nugget", 5, true),
            ("gold_nugget", 4, false),
            ("gold_ingot", 5, false),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(metal, 9));
            backpack[28] = Some(item("melon_slice", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in (1..=9).filter(|&cell| cell != center) {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(center, 1));
            assert!(bench.pickup(38, 0));
            assert_eq!(bench.result(), valid.then(|| item("glistering_melon_slice", 1)));
            if valid {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item("gold_nugget", 1)));
                assert_eq!(plan.backpack[28], Some(item("melon_slice", 1)));
                assert_eq!(plan.backpack[35], Some(item("glistering_melon_slice", 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn mushroom_stew_workbench_requires_distinct_colors_and_stops_when_output_cannot_fit() {
        for (mushrooms, cells, extra, room, valid) in [
            (["brown_mushroom", "red_mushroom"], [1, 5, 9], false, true, true),
            (["red_mushroom", "brown_mushroom"], [6, 2, 8], false, false, true),
            (
                ["brown_mushroom", "brown_mushroom"],
                [1, 5, 9],
                false,
                true,
                false,
            ),
            (["red_mushroom", "red_mushroom"], [1, 5, 9], false, true, false),
            (["brown_mushroom", "red_mushroom"], [1, 5, 9], true, true, false),
        ] {
            let names = [mushrooms[0], mushrooms[1], "bowl"];
            let mut backpack = [Some(item("stone", 64)); BACKPACK];
            for (slot, name) in (27..30).zip(names) {
                backpack[slot] = Some(item(name, 3));
            }
            if room {
                backpack[35] = None;
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, cell) in [37, 38, 39].into_iter().zip(cells) {
                assert!(bench.pickup(source, 0));
                assert!(bench.pickup(cell, 0));
            }
            if extra {
                assert!(bench.pickup(40, 0));
                assert!(bench.pickup(3, 1));
                assert!(bench.pickup(40, 0));
            }
            assert_eq!(bench.result(), valid.then(|| item("mushroom_stew", 1)));
            if valid && room {
                let plan = bench.craft_plan(false).unwrap();
                // Three of each means a second craft cannot free an ingredient slot.
                // The one empty slot can hold just one nonstackable stew.
                assert_eq!(plan.backpack[27..30], names.map(|name| Some(item(name, 2))));
                assert_eq!(plan.backpack[35], Some(item("mushroom_stew", 1)));
                assert_eq!(bench.backpack, backpack);
                bench.adopt(plan);
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack[27..30], names.map(|name| Some(item(name, 2))));
            } else {
                assert!(bench.craft_plan(false).is_none());
                assert!(bench.craft_plan(true).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }
        let mut backpack = [Some(item("stone", 64)); BACKPACK];
        for (slot, name) in (27..30).zip(["brown_mushroom", "red_mushroom", "bowl"]) {
            backpack[slot] = Some(item(name, 1));
        }
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        for (source, cell) in [37, 38, 39].into_iter().zip([1, 5, 9]) {
            assert!(bench.pickup(source, 0));
            assert!(bench.pickup(cell, 0));
        }
        let plan = bench.craft_plan(false).unwrap();
        assert_eq!(plan.crafts_paid, 1);
        assert_eq!(
            plan.backpack[27..30],
            [None, None, Some(item("mushroom_stew", 1))]
        );
        assert_eq!(bench.backpack, backpack);
    }

    #[test]
    fn exact_crop_seed_recipes_are_single_cell_and_conserve_input() {
        for (input, output, count) in [("pumpkin", "pumpkin_seeds", 4), ("melon_slice", "melon_seeds", 1)] {
            for cell in 1..=9 {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(input, 3));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(37, 0));
                assert_eq!(bench.result(), Some(item(output, count)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(input, 2)));
                assert_eq!(plan.backpack[35], Some(item(output, count)));
                assert_eq!(bench.backpack, backpack);

                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(cell % 9 + 1, 1));
                assert!(bench.pickup(37, 0));
                assert!(bench.craft_plan(false).is_none());
                assert_eq!(bench.backpack, backpack);
            }
        }

        for wrong in ["carved_pumpkin", "melon"] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(wrong, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            let admitted = wrong == "carved_pumpkin";
            assert_eq!(bench.pickup(37, 0), admitted);
            assert_eq!(bench.pickup(5, 1), admitted);
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_pumpkin_pie_workbench_conserves_shapeless_inputs() {
        for (pumpkin, cells, extra, valid) in [
            ("pumpkin", [1, 5, 9], false, true),
            ("pumpkin", [6, 7, 2], false, true),
            ("pumpkin", [1, 5, 9], true, false),
            ("carved_pumpkin", [1, 5, 9], false, false),
        ] {
            let names = ["egg", "sugar", pumpkin];
            let mut backpack = [None; BACKPACK];
            for (slot, name) in (27..30).zip(names) {
                backpack[slot] = Some(item(name, 2));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, cell) in [37, 38, 39].into_iter().zip(cells) {
                assert!(bench.pickup(source, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(source, 0));
            }
            if extra {
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(3, 1));
            }
            assert_eq!(bench.result(), valid.then(|| item("pumpkin_pie", 1)));
            if valid {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27..30], names.map(|name| Some(item(name, 1))));
                assert_eq!(plan.backpack[35], Some(item("pumpkin_pie", 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_fermented_eye_workbench_is_shapeless_and_rejects_red_mushrooms() {
        for (mushroom, cells, extra, valid) in [
            ("brown_mushroom", [1, 5, 9], false, true),
            ("brown_mushroom", [6, 7, 2], false, true),
            ("brown_mushroom", [1, 5, 9], true, false),
            ("red_mushroom", [1, 5, 9], false, false),
        ] {
            let names = ["spider_eye", "sugar", mushroom];
            let mut backpack = [None; BACKPACK];
            for (slot, name) in (27..30).zip(names) {
                backpack[slot] = Some(item(name, 2));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (source, cell) in [37, 38, 39].into_iter().zip(cells) {
                assert!(bench.pickup(source, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(source, 0));
            }
            if extra {
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(3, 1));
            }
            assert_eq!(bench.result(), valid.then(|| item("fermented_spider_eye", 1)));
            if valid {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27..30], names.map(|name| Some(item(name, 1))));
                assert_eq!(plan.backpack[35], Some(item("fermented_spider_eye", 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_golden_carrot_debits_eight_nuggets_and_one_center_carrot() {
        for center in [4, 5] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("gold_nugget", 9));
            backpack[28] = Some(item("carrot", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for cell in (1..=9).filter(|&cell| cell != center) {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            assert!(bench.result().is_none());
            assert!(bench.pickup(38, 0));
            assert!(bench.pickup(center, 1));
            assert!(bench.pickup(38, 0));
            if center != 5 {
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
                continue;
            }
            assert_eq!(bench.result(), Some(item("golden_carrot", 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("gold_nugget", 1)));
            assert_eq!(plan.backpack[28], Some(item("carrot", 1)));
            assert_eq!(plan.backpack[35], Some(item("golden_carrot", 1)));
        }
    }

    #[test]
    fn exact_bamboo_stick_requires_two_vertically_adjacent_stalks() {
        for first in 0..9 {
            for second in first + 1..9 {
                let mut original = [None; BACKPACK];
                original[27] = Some(item("bamboo", 3));
                let mut bench =
                    Workbench::for_version(1, BlockPos::new(0, 0, 0), original, ProtocolVersion::V1_16_5);
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(first + 1, 1));
                assert!(bench.pickup(second + 1, 1));
                assert!(bench.pickup(37, 0));
                assert_eq!(bench.result(), (second == first + 3).then(|| item("stick", 1)));
                if second == first + 3 {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[27], Some(item("bamboo", 1)));
                    assert_eq!(plan.backpack[35], Some(item("stick", 1)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
    }

    #[test]
    fn exact_bamboo_block_requires_nine_and_supported_client() {
        for version in [
            ProtocolVersion::V1_16_5,
            ProtocolVersion::V1_21_4,
            ProtocolVersion::V1_21_11,
        ] {
            let mut original = [None; BACKPACK];
            original[27] = Some(item("bamboo", 10));
            let mut bench = Workbench::for_version(1, BlockPos::new(0, 0, 0), original, version);
            assert!(bench.pickup(37, 0));
            for cell in 1..=8 {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.result().is_none());
            assert!(bench.pickup(9, 1));
            assert!(bench.pickup(37, 0));
            if version == ProtocolVersion::V1_16_5 {
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
            } else {
                assert_eq!(bench.result(), Some(item("bamboo_block", 1)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item("bamboo", 1)));
                assert_eq!(plan.backpack[35], Some(item("bamboo_block", 1)));
            }
            assert_eq!(bench.backpack, original);
        }
    }

    #[test]
    fn exact_ice_wart_and_melon_blocks_require_nine_homogeneous_inputs() {
        for (input, output) in [
            ("ice", "packed_ice"),
            ("packed_ice", "blue_ice"),
            ("nether_wart", "nether_wart_block"),
            ("melon_slice", "melon"),
        ] {
            for mixed in [false, true] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(input, 10));
                backpack[28] = Some(item("prismarine_shard", 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                for cell in 1..=8 {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.result().is_none());
                if mixed {
                    assert!(bench.pickup(37, 0));
                    assert!(bench.pickup(38, 0));
                    assert!(bench.pickup(9, 1));
                    assert!(bench.pickup(38, 0));
                    assert!(bench.result().is_none());
                    assert!(bench.craft_plan(false).is_none());
                } else {
                    assert!(bench.pickup(9, 1));
                    assert!(bench.pickup(37, 0));
                    assert_eq!(bench.result(), Some(item(output, 1)));
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[27], Some(item(input, 1)));
                    assert_eq!(plan.backpack[28], Some(item("prismarine_shard", 2)));
                    assert_eq!(plan.backpack[35], Some(item(output, 1)));
                }
                assert_eq!(bench.backpack, backpack);
            }
            if output == "packed_ice" {
                continue;
            } // Packed ice has its own forward recipe above.
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(output, 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            if bench.pickup(37, 0) {
                assert!(bench.pickup(5, 1));
                assert!(bench.pickup(37, 0));
            }
            assert!(bench.result().is_none());
        }
    }

    #[test]
    fn exact_primary_dyes_workbench_need_one_visible_ingredient() {
        for (input, output, count) in [
            ("ink_sac", "black_dye", 1),
            ("wither_rose", "black_dye", 1),
            ("cornflower", "blue_dye", 1),
            ("lapis_lazuli", "blue_dye", 1),
            ("dandelion", "yellow_dye", 1),
            ("sunflower", "yellow_dye", 2),
            ("orange_tulip", "orange_dye", 1),
            ("lily_of_the_valley", "white_dye", 1),
            ("allium", "magenta_dye", 1),
            ("azure_bluet", "light_gray_dye", 1),
            ("blue_orchid", "light_blue_dye", 1),
            ("cactus_flower", "pink_dye", 1),
            ("closed_eyeblossom", "gray_dye", 1),
            ("cocoa_beans", "brown_dye", 1),
            ("lilac", "magenta_dye", 2),
            ("open_eyeblossom", "orange_dye", 1),
            ("oxeye_daisy", "light_gray_dye", 1),
            ("peony", "pink_dye", 2),
            ("pink_petals", "pink_dye", 1),
            ("pink_tulip", "pink_dye", 1),
            ("pitcher_plant", "cyan_dye", 2),
            ("poppy", "red_dye", 1),
            ("red_tulip", "red_dye", 1),
            ("rose_bush", "red_dye", 2),
            ("torchflower", "orange_dye", 1),
            ("white_tulip", "light_gray_dye", 1),
            ("wildflowers", "yellow_dye", 1),
        ] {
            for cell in 1..=9 {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(input, 3));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(37, 0));
                assert_eq!(bench.result(), Some(item(output, count)));
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(input, 2)));
                assert_eq!(plan.backpack[35], Some(item(output, count)));
                assert_eq!(bench.backpack, backpack);
                assert!(bench.pickup(37, 0));
                assert!(bench.pickup(cell % 9 + 1, 1));
                assert!(bench.pickup(37, 0));
                assert!(bench.result().is_none());
            }
        }
        assert!(primary_dye("glow_ink_sac").is_none());
        assert!(primary_dye("crimson_fungus").is_none());
        assert!(primary_dye("yellow_dye").is_none());
    }

    #[test]
    fn exact_two_dye_blends_are_shapeless_and_debit_one_from_each_workbench_source() {
        let open = |first, second, pos_a, pos_b| {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(first, 3));
            backpack[28] = Some(item(second, 2));
            backpack[29] = Some(item("stick", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cell) in [(37, pos_a), (38, pos_b)] {
                assert!(bench.pickup(slot, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(slot, 0));
            }
            (backpack, bench)
        };
        for (first, second, output) in DYE_BLENDS {
            for a in 1..=9 {
                for b in (1..=9).filter(|b| *b != a) {
                    let (backpack, mut bench) = open(first, second, a, b);
                    assert_eq!(bench.result(), Some(item(output, 2)));
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[27], Some(item(first, 2)));
                    assert_eq!(plan.backpack[28], Some(item(second, 1)));
                    assert_eq!(plan.backpack[29], backpack[29]);
                    assert_eq!(plan.backpack[35], Some(item(output, 2)));
                    assert_eq!(bench.backpack, backpack);
                    let extra = (1..=9).find(|&cell| cell != a && cell != b).unwrap();
                    assert!(bench.pickup(39, 0));
                    assert!(bench.pickup(extra, 1));
                    assert!(bench.pickup(39, 0));
                    assert!(bench.result().is_none());
                    assert!(bench.craft_plan(false).is_none());
                }
            }
        }
        for (first, second) in [
            ("blue_dye", "blue_dye"),
            ("white_dye", "white_dye"),
            ("blue_dye", "black_dye"),
            ("lapis_lazuli", "green_dye"),
            ("blue_dye", "bone_meal"),
        ] {
            let (backpack, bench) = open(first, second, 1, 9);
            assert!(bench.result().is_none());
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_multi_dye_blends_charge_repeated_slots_from_the_same_workbench_stack() {
        let cases: [(&[usize], &str, i32); 3] = [
            (&[0, 1, 1], "light_gray_dye", 3),
            (&[2, 3, 4], "magenta_dye", 3),
            (&[2, 4, 4, 1], "magenta_dye", 4),
        ];
        let colors = ["black_dye", "white_dye", "blue_dye", "pink_dye", "red_dye"];
        let stage = |inputs: &[usize], cells: &[i16]| {
            let mut backpack = [None; BACKPACK];
            for (i, color) in colors.iter().enumerate() {
                backpack[27 + i] = Some(item(color, 4));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (&source, &cell) in inputs.iter().zip(cells) {
                let slot = 37 + source as i16;
                assert!(bench.pickup(slot, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(slot, 0));
            }
            (backpack, bench)
        };
        for (inputs, output, count) in cases {
            for cells in [[9, 3, 5, 1], [1, 2, 3, 4], [6, 8, 1, 9]] {
                let (backpack, bench) = stage(inputs, &cells);
                assert_eq!(bench.result(), Some(item(output, count)));
                let plan = bench.craft_plan(false).unwrap();
                for (i, color) in colors.iter().enumerate() {
                    let debit = inputs.iter().filter(|&&slot| slot == i).count() as i32;
                    assert_eq!(plan.backpack[27 + i], Some(item(color, 4 - debit)));
                }
                assert_eq!(plan.backpack[35], Some(item(output, count)));
                assert_eq!(bench.backpack, backpack);
            }
        }
        for inputs in [&[0, 0, 1][..], &[2, 4, 1], &[2, 4, 1, 1], &[2, 4, 4, 1, 3]] {
            let (backpack, bench) = stage(inputs, &[9, 3, 5, 1, 4]);
            assert!(bench.result().is_none());
            assert!(bench.craft_plan(false).is_none());
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_colored_carpet_workbench_accepts_every_horizontal_offset() {
        for (wool, carpet) in WOOL_CARPETS {
            let other = if wool == "white_wool" {
                "red_wool"
            } else {
                "white_wool"
            };
            for (cells, second, exact) in [
                ([1, 2], wool, true),
                ([2, 3], wool, true),
                ([4, 5], wool, true),
                ([5, 6], wool, true),
                ([7, 8], wool, true),
                ([8, 9], wool, true),
                ([1, 4], wool, false),
                ([1, 3], wool, false),
                ([1, 2], other, false),
            ] {
                let mut backpack = [None; BACKPACK];
                backpack[27] = Some(item(wool, 2));
                backpack[28] = Some(item(second, 2));
                let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
                for (source, cell) in [37, 38].into_iter().zip(cells) {
                    assert!(bench.pickup(source, 0));
                    assert!(bench.pickup(cell, 1));
                    assert!(bench.pickup(source, 0));
                }
                assert_eq!(bench.result(), exact.then(|| item(carpet, 3)));
                if exact {
                    let plan = bench.craft_plan(false).unwrap();
                    assert_eq!(plan.backpack[27], Some(item(wool, 1)));
                    assert_eq!(plan.backpack[28], Some(item(second, 1)));
                    assert_eq!(plan.backpack[35], Some(item(carpet, 3)));
                } else {
                    assert!(bench.craft_plan(false).is_none());
                }
                assert_eq!(bench.backpack, backpack);
            }
        }
    }

    #[test]
    fn exact_amethyst_workbench_shapes_preserve_counts_and_surplus() {
        for (cells, center, result) in [
            (&[1, 2, 4, 5][..], None, Some(("amethyst_block", 1))),
            (&[5, 6, 8, 9][..], None, Some(("amethyst_block", 1))),
            (&[2, 4, 6, 8][..], Some(5), Some(("tinted_glass", 2))),
            (&[1, 3, 7, 9][..], Some(5), None),
            (&[2, 4, 6, 8][..], Some(1), None),
            (&[2, 4, 6][..], Some(5), None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("amethyst_shard", 5));
            backpack[28] = Some(item("glass", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            assert!(bench.pickup(37, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(37, 0));
            if let Some(cell) = center {
                assert!(bench.pickup(38, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(38, 0));
            }
            assert_eq!(bench.result(), result.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = result {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item("amethyst_shard", 1)));
                assert_eq!(
                    plan.backpack[28],
                    Some(item("glass", 2 - i32::from(center.is_some())))
                );
                assert_eq!(plan.backpack[35], Some(item(name, count)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_prismarine_workbench_preserves_native_shapes_and_debits() {
        let shards = "prismarine_shard";
        let crystals = "prismarine_crystals";
        let full = &[1, 2, 3, 4, 5, 6, 7, 8, 9][..];
        let ring = &[1, 2, 3, 4, 6, 7, 8, 9][..];
        let corners = &[1, 3, 7, 9][..];
        let cross = &[2, 4, 5, 6, 8][..];
        for (one, two, first, second, result) in [
            (shards, crystals, &[5, 6, 8, 9][..], &[][..], Some("prismarine")),
            (shards, crystals, &[1, 2, 3, 4][..], &[][..], None),
            (shards, crystals, full, &[][..], Some("prismarine_bricks")),
            (shards, "black_dye", ring, &[5][..], Some("dark_prismarine")),
            (shards, "white_dye", ring, &[5][..], None),
            (shards, "black_dye", &[1, 2, 3, 4, 5, 6, 7, 8][..], &[9][..], None),
            (shards, crystals, corners, cross, Some("sea_lantern")),
            (shards, crystals, cross, corners, None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(one, first.len() as i32 + 1));
            backpack[28] = Some(item(two, second.len() as i32 + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cells) in [(37, first), (38, second)] {
                assert!(bench.pickup(slot, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(slot, 0));
            }
            assert_eq!(bench.result(), result.map(|name| item(name, 1)));
            if let Some(name) = result {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(one, 1)));
                assert_eq!(plan.backpack[28], Some(item(two, 1)));
                assert_eq!(plan.backpack[35], Some(item(name, 1)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_netherite_workbench_requires_native_counts_and_preserves_surplus() {
        for (first, second, first_cells, second_cells, result) in [
            (
                "netherite_scrap",
                "gold_ingot",
                &[1, 3, 5, 7][..],
                &[2, 4, 6, 9][..],
                Some(("netherite_ingot", 1)),
            ),
            (
                "netherite_scrap",
                "gold_ingot",
                &[2, 4, 6, 8][..],
                &[1, 3, 5, 7][..],
                Some(("netherite_ingot", 1)),
            ),
            (
                "netherite_scrap",
                "gold_ingot",
                &[2, 4, 6][..],
                &[1, 3, 5, 7, 9][..],
                None,
            ),
            (
                "netherite_scrap",
                "gold_ingot",
                &[2, 4, 6, 8][..],
                &[1, 3, 5, 7, 9][..],
                None,
            ),
            (
                "netherite_ingot",
                "gold_ingot",
                &[1, 2, 3, 4, 5, 6, 7, 8, 9][..],
                &[][..],
                Some(("netherite_block", 1)),
            ),
            (
                "netherite_ingot",
                "gold_ingot",
                &[1, 2, 3, 4, 5, 6, 7, 8][..],
                &[9][..],
                None,
            ),
            (
                "netherite_block",
                "gold_ingot",
                &[9][..],
                &[][..],
                Some(("netherite_ingot", 9)),
            ),
            ("netherite_block", "gold_ingot", &[9][..], &[1][..], None),
        ] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item(first, first_cells.len() as i32 + 1));
            backpack[28] = Some(item(second, second_cells.len() as i32 + 1));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cells) in [(37, first_cells), (38, second_cells)] {
                assert!(bench.pickup(slot, 0));
                for &cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(slot, 0));
            }
            assert_eq!(bench.result(), result.map(|(name, count)| item(name, count)));
            if let Some((name, count)) = result {
                let plan = bench.craft_plan(false).unwrap();
                assert_eq!(plan.backpack[27], Some(item(first, 1)));
                assert_eq!(plan.backpack[28], Some(item(second, 1)));
                assert_eq!(plan.backpack[35], Some(item(name, count)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_cookie_and_beetroot_soup_debit_only_their_native_ingredients() {
        type Case = (&'static str, i32, &'static [(&'static str, i16)], bool);
        let cases: &[Case] = &[
            (
                "cookie",
                8,
                &[("wheat", 1), ("cocoa_beans", 2), ("wheat", 3)],
                true,
            ),
            (
                "cookie",
                8,
                &[("wheat", 4), ("cocoa_beans", 5), ("wheat", 6)],
                true,
            ),
            (
                "cookie",
                8,
                &[("wheat", 7), ("cocoa_beans", 8), ("wheat", 9)],
                true,
            ),
            (
                "cookie",
                8,
                &[("wheat", 1), ("cocoa_beans", 4), ("wheat", 7)],
                false,
            ),
            (
                "cookie",
                8,
                &[("wheat", 1), ("wheat", 2), ("cocoa_beans", 3)],
                false,
            ),
            (
                "cookie",
                8,
                &[("wheat", 1), ("cocoa_beans", 2), ("wheat", 3), ("beetroot", 5)],
                false,
            ),
            (
                "beetroot_soup",
                1,
                &[
                    ("beetroot", 9),
                    ("bowl", 6),
                    ("beetroot", 1),
                    ("beetroot", 3),
                    ("beetroot", 5),
                    ("beetroot", 2),
                    ("beetroot", 8),
                ],
                true,
            ),
            (
                "beetroot_soup",
                1,
                &[
                    ("bowl", 2),
                    ("beetroot", 1),
                    ("beetroot", 4),
                    ("beetroot", 9),
                    ("beetroot", 5),
                    ("beetroot", 7),
                    ("carrot", 6),
                ],
                false,
            ),
        ];
        for &(output, count, cells, valid) in cases {
            let mut backpack = [None; BACKPACK];
            for (index, &(name, _)) in cells.iter().enumerate() {
                backpack[27 + index] = Some(item(name, 2));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (index, &(_, cell)) in cells.iter().enumerate() {
                let source = 37 + index as i16;
                assert!(bench.pickup(source, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(source, 0));
            }
            assert_eq!(bench.result(), valid.then(|| item(output, count)));
            if valid {
                let plan = bench.craft_plan(false).unwrap();
                for (index, &(name, _)) in cells.iter().enumerate() {
                    assert_eq!(plan.backpack[27 + index], Some(item(name, 1)));
                }
                assert_eq!(plan.backpack[35], Some(item(output, count)));
            } else {
                assert!(bench.craft_plan(false).is_none());
            }
            assert_eq!(bench.backpack, backpack);
        }
    }

    #[test]
    fn exact_rabbit_stew_is_shapeless_and_preserves_every_spare() {
        for mushroom in ["brown_mushroom", "red_mushroom", "warped_fungus"] {
            let inputs = ["bowl", "baked_potato", "carrot", "cooked_rabbit", mushroom];
            let mut backpack = [None; BACKPACK];
            for (slot, name) in inputs.into_iter().enumerate() {
                backpack[27 + slot] = Some(item(name, 2));
            }
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (index, cell) in [9, 2, 5, 6, 1].into_iter().enumerate() {
                let slot = 37 + index as i16;
                assert!(bench.result().is_none());
                // A wrong item cannot even enter the bounded recognized ingredient grid.
                if mushroom == "warped_fungus" && index == 4 {
                    assert!(!bench.pickup(slot, 0));
                    continue;
                }
                assert!(bench.pickup(slot, 0));
                assert!(bench.pickup(cell, 1));
                assert!(bench.pickup(slot, 0));
            }
            if mushroom == "warped_fungus" {
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
                continue;
            }
            assert_eq!(bench.result(), Some(item("rabbit_stew", 1)));
            let plan = bench.craft_plan(false).unwrap();
            for (index, name) in inputs.into_iter().enumerate() {
                assert_eq!(plan.backpack[27 + index], Some(item(name, 1)));
            }
            assert_eq!(plan.backpack[35], Some(item("rabbit_stew", 1)));
        }
    }

    #[test]
    fn exact_observer_accepts_either_outside_quartz_but_never_center() {
        for quartz_cell in [4, 5, 6] {
            let mut backpack = [None; BACKPACK];
            backpack[27] = Some(item("cobblestone", 7));
            backpack[28] = Some(item("redstone", 3));
            backpack[29] = Some(item("quartz", 2));
            let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
            for (slot, cells) in [
                (37, vec![1, 2, 3, 7, 8, 9]),
                (38, (4..=6).filter(|&cell| cell != quartz_cell).collect()),
                (39, vec![quartz_cell]),
            ] {
                assert!(bench.pickup(slot, 0));
                for cell in cells {
                    assert!(bench.pickup(cell, 1));
                }
                assert!(bench.pickup(slot, 0));
            }
            if quartz_cell == 5 {
                assert!(bench.result().is_none());
                assert!(bench.craft_plan(false).is_none());
                continue;
            }
            assert_eq!(bench.result(), Some(item("observer", 1)));
            let plan = bench.craft_plan(false).unwrap();
            assert_eq!(plan.backpack[27], Some(item("cobblestone", 1)));
            assert_eq!(plan.backpack[28], Some(item("redstone", 1)));
            assert_eq!(plan.backpack[29], Some(item("quartz", 1)));
            assert_eq!(plan.backpack[35], Some(item("observer", 1)));
        }
    }

    #[test]
    fn piston_matches_all_four_materials_and_exact_cell_order() {
        let mut backpack = [Some(item("stone", 64)); BACKPACK];
        backpack[27] = Some(item("oak_planks", 3));
        backpack[28] = Some(item("spruce_planks", 2));
        backpack[29] = Some(item("cobblestone", 5));
        backpack[30] = Some(item("iron_ingot", 2));
        backpack[31] = Some(item("redstone", 2));
        let mut bench = Workbench::new(1, BlockPos::new(0, 0, 0), backpack);
        for (slot, cells) in [
            (37, &[1, 2][..]),
            (38, &[3][..]),
            (39, &[4, 6, 7, 9][..]),
            (40, &[8][..]),
            (41, &[5][..]),
        ] {
            assert!(bench.pickup(slot, 0));
            for &cell in cells {
                assert!(bench.pickup(cell, 1));
            }
            assert!(bench.pickup(slot, 0));
        }
        assert!(bench.result().is_none()); // Redstone and iron interchanged.
        assert!(bench.pickup(8, 0));
        assert!(bench.pickup(40, 0));
        assert!(bench.pickup(5, 0));
        assert!(bench.pickup(8, 0));
        assert!(bench.pickup(40, 0));
        assert!(bench.pickup(5, 1));
        assert!(bench.pickup(40, 0));
        assert_eq!(bench.result(), Some(item("piston", 1)));
        assert!(bench.craft_plan(true).is_none());
        assert!(bench.craft_plan(false).is_none());
        assert_eq!(bench.backpack, backpack);
        // Same exact projection may now commit after starting with a genuinely free destination.
        let mut free = backpack;
        free[35] = None;
        let mut bench2 = Workbench::new(1, BlockPos::new(0, 0, 0), free);
        bench2.grid = bench.grid;
        let next = bench2.craft_plan(false).unwrap();
        for (slot, name) in [
            (27, "oak_planks"),
            (28, "spruce_planks"),
            (29, "cobblestone"),
            (30, "iron_ingot"),
            (31, "redstone"),
        ] {
            assert_eq!(next.backpack[slot], Some(item(name, 1)));
        }
        assert_eq!(next.backpack[35], Some(item("piston", 1)));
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
