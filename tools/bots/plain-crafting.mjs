// Exercise opt-in plain 2×2 crafting with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_CRAFTING_BINARY=/path/to/morecore node tools/bots/plain-crafting.mjs
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { setTimeout as sleep } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'
import mineflayer from 'mineflayer'
import prismarineItem from 'prismarine-item'
import { Vec3 } from 'vec3'
import { versions } from './local-client.mjs'

const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-crafting-'))
const binary = process.env.MC_PLAIN_CRAFTING_BINARY
  ? resolve(process.env.MC_PLAIN_CRAFTING_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const testDeathGrid = process.env.MC_PLAIN_CRAFTING_DEATH_GRID === '1'
const testInputThrow = process.env.MC_PLAIN_CRAFTING_INPUT_THROW === '1'
const testOutputThrow = process.env.MC_PLAIN_CRAFTING_OUTPUT_THROW === '1'
const testWorkbenchMulti = process.env.MC_PLAIN_WORKBENCH_MULTI === '1'
const testWorkbenchPaidSwap = process.env.MC_PLAIN_WORKBENCH_PAID_SWAP === '1'
const testWorkbenchOutput = testWorkbenchPaidSwap || process.env.MC_PLAIN_WORKBENCH_OUTPUT_CURSOR === '1'
const testWorkbenchCursorRemainder = process.env.MC_PLAIN_WORKBENCH_CURSOR_REMAINDER === '1'
const testWorkbenchPickup = process.env.MC_PLAIN_WORKBENCH_OPEN_PICKUP === '1'
const testTrappedChest = process.env.MC_PLAIN_WORKBENCH_TRAPPED_CHEST === '1'
const testWorkbenchChest = testTrappedChest || process.env.MC_PLAIN_WORKBENCH_CHEST === '1'
const testWorkbenchTripwire = process.env.MC_PLAIN_WORKBENCH_TRIPWIRE === '1'
const testWorkbenchIronUtilities = process.env.MC_PLAIN_WORKBENCH_IRON_UTILITIES === '1'
const testWorkbenchIronBars = testWorkbenchIronUtilities || process.env.MC_PLAIN_WORKBENCH_IRON_BARS === '1'
const testWorkbenchMultiDyeBlends = process.env.MC_PLAIN_WORKBENCH_MULTI_DYE_BLENDS === '1'
const testWorkbenchDyeBlends = process.env.MC_PLAIN_WORKBENCH_DYE_BLENDS === '1'
const testWorkbenchFlowerDyes = process.env.MC_PLAIN_WORKBENCH_FLOWER_DYES === '1'
const testWorkbenchNativeFlowerDyes = process.env.MC_PLAIN_WORKBENCH_NATIVE_FLOWER_DYES === '1'
const testWorkbenchPrimaryDyes = testWorkbenchNativeFlowerDyes || testWorkbenchFlowerDyes || process.env.MC_PLAIN_WORKBENCH_PRIMARY_DYES === '1'
const testWorkbenchColoredCarpet = process.env.MC_PLAIN_WORKBENCH_COLORED_CARPET === '1'
const testWorkbenchAmethyst = process.env.MC_PLAIN_WORKBENCH_AMETHYST === '1'
const testWorkbenchBambooBlock = process.env.MC_PLAIN_WORKBENCH_BAMBOO_BLOCK === '1'
const testWorkbenchMelon = process.env.MC_PLAIN_WORKBENCH_MELON === '1'
const testWorkbenchBambooStick = process.env.MC_PLAIN_WORKBENCH_BAMBOO_STICK === '1'
const testWorkbenchSoulTorch = process.env.MC_PLAIN_WORKBENCH_SOUL_TORCH === '1'
const testWorkbenchShears = process.env.MC_PLAIN_WORKBENCH_SHEARS === '1'
const testWorkbenchBuildingCompression = testWorkbenchShears || testWorkbenchSoulTorch || testWorkbenchBambooStick || testWorkbenchBambooBlock || testWorkbenchMelon || process.env.MC_PLAIN_WORKBENCH_BUILDING_COMPRESSION === '1'
const testWorkbenchPrismarine = process.env.MC_PLAIN_WORKBENCH_PRISMARINE === '1'
const testWorkbenchNetherite = process.env.MC_PLAIN_WORKBENCH_NETHERITE === '1'
const testWorkbenchMealRecipes = process.env.MC_PLAIN_WORKBENCH_MEAL_RECIPES === '1'
const testWorkbenchBowl = process.env.MC_PLAIN_WORKBENCH_BOWL_STEW === '1'
const testWorkbenchWoodenDoors = process.env.MC_PLAIN_WORKBENCH_WOODEN_DOORS === '1'
const testWorkbenchWoodenFences = process.env.MC_PLAIN_WORKBENCH_WOODEN_FENCES === '1'
const testWorkbenchWoodenSignsBoats = process.env.MC_PLAIN_WORKBENCH_WOODEN_SIGNS_BOATS === '1'
// The same oak-log start and attested material tracking serve the door fixture.
const testWorkbenchCampfire = testWorkbenchWoodenDoors || testWorkbenchWoodenFences || testWorkbenchWoodenSignsBoats ||
  process.env.MC_PLAIN_WORKBENCH_CAMPFIRE === '1'
const testWorkbenchRepeater = process.env.MC_PLAIN_WORKBENCH_REPEATER === '1'
const testWorkbenchBrewingTools = process.env.MC_PLAIN_WORKBENCH_BREWING_TOOLS === '1'
// The same glass fixture and material tracking also cover brewing tools.
const testWorkbenchGlassPane = testWorkbenchBrewingTools || process.env.MC_PLAIN_WORKBENCH_GLASS_PANE === '1'
const testWorkbenchSandstoneSlab = process.env.MC_PLAIN_WORKBENCH_SANDSTONE_SLAB === '1'
const testWorkbenchRedSandstoneSlab = process.env.MC_PLAIN_WORKBENCH_RED_SANDSTONE_SLAB === '1'
const sandstoneMasonry = process.env.MC_PLAIN_WORKBENCH_SANDSTONE_MASONRY ?? null
const testWorkbenchSandstoneMasonry = sandstoneMasonry !== null
assert.ok(!testWorkbenchSandstoneMasonry ||
  (!testWorkbenchSandstoneSlab && !testWorkbenchRedSandstoneSlab &&
    /^(red_)?sandstone_(stairs|wall)$/.test(sandstoneMasonry)),
'choose a plain sandstone or red sandstone stair or wall fixture')
const testWorkbenchBread = process.env.MC_PLAIN_WORKBENCH_BREAD === '1'
const testWorkbenchPaper = process.env.MC_PLAIN_WORKBENCH_PAPER === '1'
const testWorkbenchHay = process.env.MC_PLAIN_WORKBENCH_HAY === '1'
const testWorkbenchCutCopper = process.env.MC_PLAIN_WORKBENCH_CUT_COPPER === '1'
const testWorkbenchCopperShapes = process.env.MC_PLAIN_WORKBENCH_COPPER_SHAPES === '1'
const testWorkbenchCopperMechanisms = process.env.MC_PLAIN_WORKBENCH_COPPER_MECHANISMS === '1'
const fixtureMetalAccess = process.env.MC_PLAIN_WORKBENCH_METAL_ACCESS ?? null
const testWorkbenchIronArmor = process.env.MC_PLAIN_WORKBENCH_IRON_ARMOR === '1'
const testWorkbenchIronLights = process.env.MC_PLAIN_WORKBENCH_IRON_LIGHTS === '1'
assert.ok(fixtureMetalAccess === null || ['iron', 'copper'].includes(fixtureMetalAccess),
  'Choose iron or copper for workbench access recipes')
const fixtureStorageMetal = testWorkbenchCutCopper || testWorkbenchCopperShapes || testWorkbenchCopperMechanisms ? 'copper' : (testWorkbenchIronLights ? 'iron' : (fixtureMetalAccess ?? process.env.MC_PLAIN_WORKBENCH_METAL_STORAGE ?? null))
const fixtureStorageGems = process.env.MC_PLAIN_WORKBENCH_GEM_STORAGE ?? null
const fixtureGems = { diamond: 'diamond', emerald: 'emerald', lapis: 'lapis_lazuli' }
const fixtureStorageBulk = process.env.MC_PLAIN_WORKBENCH_BULK_STORAGE ?? null
const fixtureBulkResources = { redstone: 'redstone', bone: 'bone_meal', dried_kelp: 'dried_kelp', raw_iron: 'raw_iron', raw_gold: 'raw_gold' }
assert.ok(fixtureStorageBulk === null || Object.hasOwn(fixtureBulkResources, fixtureStorageBulk),
  'Choose redstone, bone, dried_kelp, raw_iron or raw_gold for bulk storage crafting')
assert.ok(fixtureStorageGems === null || Object.hasOwn(fixtureGems, fixtureStorageGems),
  'Choose diamond, emerald or lapis for gem storage crafting')
assert.ok(fixtureStorageMetal === null || ['iron', 'gold', 'copper', 'raw_copper'].includes(fixtureStorageMetal),
  'Choose iron, gold, copper or raw_copper for storage crafting')
// The metal variants use the same material tracking and compact/unpack fixture.
const testWorkbenchShield = process.env.MC_PLAIN_WORKBENCH_SHIELD === '1'
const testWorkbenchGlowstoneLamp = process.env.MC_PLAIN_WORKBENCH_GLOWSTONE_LAMP === '1'
const testWorkbenchRails = process.env.MC_PLAIN_WORKBENCH_RAILS === '1'
const testWorkbenchFurnaceMinecart = process.env.MC_PLAIN_WORKBENCH_FURNACE_MINECART === '1'
const testWorkbenchTntMinecart = process.env.MC_PLAIN_WORKBENCH_TNT_MINECART === '1'
const testWorkbenchStorageMinecarts = testWorkbenchTntMinecart || testWorkbenchFurnaceMinecart || process.env.MC_PLAIN_WORKBENCH_STORAGE_MINECARTS === '1'
const testWorkbenchMinecart = testWorkbenchStorageMinecarts || process.env.MC_PLAIN_WORKBENCH_MINECART === '1'
const testWorkbenchPressureControls = process.env.MC_PLAIN_WORKBENCH_PRESSURE_CONTROLS === '1'
const testWorkbenchWoodControls = process.env.MC_PLAIN_WORKBENCH_WOOD_CONTROLS === '1'
const testWorkbenchComparator = process.env.MC_PLAIN_WORKBENCH_COMPARATOR === '1'
const testWorkbenchUtilityStone = process.env.MC_PLAIN_WORKBENCH_UTILITY_STONE === '1'
const testWorkbenchDaylight = process.env.MC_PLAIN_WORKBENCH_DAYLIGHT === '1'
const testWorkbenchChiseledBookshelf = process.env.MC_PLAIN_WORKBENCH_CHISELED_BOOKSHELF === '1'
const testWorkbenchLectern = process.env.MC_PLAIN_WORKBENCH_LECTERN === '1'
const testWorkbenchEnchanting = process.env.MC_PLAIN_WORKBENCH_ENCHANTING === '1'
const testWorkbenchEndRod = process.env.MC_PLAIN_WORKBENCH_END_ROD === '1'
const testWorkbenchRespawnAnchor = process.env.MC_PLAIN_WORKBENCH_RESPAWN_ANCHOR === '1'
const testWorkbenchGlowFrame = process.env.MC_PLAIN_WORKBENCH_GLOW_FRAME === '1'
const testWorkbenchDisplays = process.env.MC_PLAIN_WORKBENCH_DISPLAYS === '1'
const testWorkbenchStations = process.env.MC_PLAIN_WORKBENCH_STATIONS === '1'
const testWorkbenchWoodShops = process.env.MC_PLAIN_WORKBENCH_WOOD_SHOPS === '1'
const testWorkbenchEnderChest = process.env.MC_PLAIN_WORKBENCH_ENDER_CHEST === '1'
const testWorkbenchBeacon = process.env.MC_PLAIN_WORKBENCH_BEACON === '1'
const testWorkbenchExploration = process.env.MC_PLAIN_WORKBENCH_EXPLORATION === '1'
const testWorkbenchHarvestBuild = process.env.MC_PLAIN_WORKBENCH_HARVEST_BUILD === '1'
const testWorkbenchClassicStairs = process.env.MC_PLAIN_WORKBENCH_CLASSIC_STAIRS === '1'
const testWorkbenchStoneBricks = process.env.MC_PLAIN_WORKBENCH_STONE_BRICKS === '1'
const testWorkbenchMossy = process.env.MC_PLAIN_WORKBENCH_MOSSY === '1'
const testWorkbenchMossyBricks = process.env.MC_PLAIN_WORKBENCH_MOSSY_BRICKS === '1'
const testWorkbenchRawBlackstone = process.env.MC_PLAIN_WORKBENCH_RAW_BLACKSTONE === '1'
const testWorkbenchBlackstoneFinishes = process.env.MC_PLAIN_WORKBENCH_BLACKSTONE_FINISHES === '1'
const testWorkbenchPolishedBlackstone = process.env.MC_PLAIN_WORKBENCH_POLISHED_BLACKSTONE === '1'
const testWorkbenchRawTuffFinishes = process.env.MC_PLAIN_WORKBENCH_RAW_TUFF_FINISHES === '1'
const testWorkbenchTuffFinishes = process.env.MC_PLAIN_WORKBENCH_TUFF_FINISHES === '1'
const testWorkbenchTuff = process.env.MC_PLAIN_WORKBENCH_TUFF === '1'
const testWorkbenchChiseled = process.env.MC_PLAIN_WORKBENCH_CHISELED === '1'
const testWorkbenchNetherMasonry = process.env.MC_PLAIN_WORKBENCH_NETHER_MASONRY === '1'
const testWorkbenchPolishedStone = process.env.MC_PLAIN_WORKBENCH_POLISHED_STONE === '1'
const testWorkbenchQuartzMasonry = process.env.MC_PLAIN_WORKBENCH_QUARTZ_MASONRY === '1'
const testWorkbenchStainedGlass = process.env.MC_PLAIN_WORKBENCH_STAINED_GLASS === '1'
const testWorkbenchDirectDye = process.env.MC_PLAIN_WORKBENCH_DIRECT_DYE === '1'
const testWorkbenchConcrete = process.env.MC_PLAIN_WORKBENCH_CONCRETE_POWDER === '1'
const testWorkbenchCoalBlock = testWorkbenchPolishedStone || testWorkbenchEndRod || testWorkbenchRespawnAnchor || testWorkbenchGlowFrame || testWorkbenchChiseledBookshelf || fixtureStorageBulk !== null || fixtureStorageGems !== null || testWorkbenchConcrete || testWorkbenchDirectDye || testWorkbenchStainedGlass || testWorkbenchQuartzMasonry || testWorkbenchNetherMasonry || testWorkbenchRawBlackstone || testWorkbenchBlackstoneFinishes || testWorkbenchPolishedBlackstone || testWorkbenchRawTuffFinishes || testWorkbenchTuffFinishes || testWorkbenchTuff || testWorkbenchChiseled || testWorkbenchMossyBricks || testWorkbenchMossy || testWorkbenchStoneBricks || testWorkbenchClassicStairs || testWorkbenchHarvestBuild || testWorkbenchExploration || testWorkbenchBeacon || testWorkbenchEnderChest || testWorkbenchWoodShops || testWorkbenchStations || testWorkbenchDisplays || testWorkbenchEnchanting || testWorkbenchLectern || testWorkbenchDaylight || testWorkbenchUtilityStone || testWorkbenchComparator || testWorkbenchWoodControls || testWorkbenchPressureControls || testWorkbenchMinecart || testWorkbenchRails || testWorkbenchGlowstoneLamp || testWorkbenchShield || testWorkbenchIronArmor || fixtureStorageMetal !== null ||
  process.env.MC_PLAIN_WORKBENCH_COAL_BLOCK === '1'
const testWorkbenchClock = process.env.MC_PLAIN_WORKBENCH_CLOCK === '1'
const testWorkbenchCompass = testWorkbenchClock || process.env.MC_PLAIN_WORKBENCH_COMPASS === '1'
const testCauldronOffhand = process.env.MC_PLAIN_SURVIVAL_CAULDRON_OFFHAND === '1'
const testCauldronTopup = process.env.MC_PLAIN_SURVIVAL_CAULDRON_TOPUP === '1'
const testCauldronRefill = testCauldronTopup || testCauldronOffhand || process.env.MC_PLAIN_SURVIVAL_CAULDRON_REFILL === '1'
const testCauldronPowder = process.env.MC_PLAIN_SURVIVAL_CAULDRON_POWDER_SNOW === '1'
const testFurnaceLavaRemainder = process.env.MC_PLAIN_FURNACE_LAVA_REMAINDER === '1'
const testCauldronLavaRefill = process.env.MC_PLAIN_SURVIVAL_CAULDRON_LAVA_REFILL === '1'
const testCauldronLava = testFurnaceLavaRemainder || testCauldronLavaRefill || process.env.MC_PLAIN_SURVIVAL_CAULDRON_LAVA_DRAW === '1'
const testCauldronWater = testCauldronPowder || testCauldronLava || testCauldronRefill || process.env.MC_PLAIN_SURVIVAL_CAULDRON_WATER === '1'
const testWorkbenchHotbarResult = process.env.MC_PLAIN_WORKBENCH_HOTBAR_RESULT === '1'
const testWorkbenchBucket = testWorkbenchHotbarResult || testCauldronWater || process.env.MC_PLAIN_WORKBENCH_BUCKET === '1'
const testWorkbenchCappedOutput = process.env.MC_PLAIN_WORKBENCH_CAPPED_OUTPUT === '1'
const testWorkbenchIngredientDrop = process.env.MC_PLAIN_WORKBENCH_INGREDIENT_DROP === '1'
const testWorkbenchBackpackThrow = process.env.MC_PLAIN_WORKBENCH_BACKPACK_THROW === '1'
const testWorkbenchGridThrow = process.env.MC_PLAIN_WORKBENCH_GRID_THROW === '1'
const testWorkbenchResultThrow = process.env.MC_PLAIN_WORKBENCH_RESULT_THROW === '1'
const testWorkbenchPaidDrop = process.env.MC_PLAIN_WORKBENCH_PAID_DROP === '1'
const testWorkbenchLadder = testWorkbenchIngredientDrop || testWorkbenchBackpackThrow || testWorkbenchGridThrow || testWorkbenchResultThrow || testWorkbenchPaidDrop || testWorkbenchCappedOutput || process.env.MC_PLAIN_WORKBENCH_LADDERS === '1'
const testWorkbenchGridStack = process.env.MC_PLAIN_WORKBENCH_GRID_STACK === '1'
const testWorkbenchShiftStack = process.env.MC_PLAIN_WORKBENCH_SHIFT_STACK === '1'
const testWorkbenchShiftRemainder = process.env.MC_PLAIN_WORKBENCH_SHIFT_REMAINDER === '1'
const testFurnaceReuse = process.env.MC_PLAIN_FURNACE_REUSE === '1'
const testFurnaceIngredientDrop = process.env.MC_PLAIN_FURNACE_INGREDIENT_DROP === '1'
const testFurnaceBackpackThrow = process.env.MC_PLAIN_FURNACE_BACKPACK_THROW === '1'
const testFurnaceIngredientThrow = process.env.MC_PLAIN_FURNACE_INGREDIENT_THROW === '1'
const testFurnaceOutputDrop = process.env.MC_PLAIN_FURNACE_OUTPUT_DROP === '1'
const testFurnaceOutput = testFurnaceIngredientDrop || testFurnaceBackpackThrow || testFurnaceIngredientThrow || testFurnaceOutputDrop || process.env.MC_PLAIN_FURNACE_OUTPUT_CURSOR === '1'
const testFurnaceNetherrack = process.env.MC_PLAIN_FURNACE_NETHERRACK === '1'
const testFurnaceCactus = process.env.MC_PLAIN_FURNACE_CACTUS === '1'
const testFurnaceSponge = process.env.MC_PLAIN_FURNACE_WET_SPONGE === '1'
const testFurnaceClay = process.env.MC_PLAIN_FURNACE_CLAY_BRICK === '1'
const testClayRepack = process.env.MC_PLAIN_CLAY_REPACK === '1'
const testQuartzBlock = process.env.MC_PLAIN_QUARTZ_BLOCK === '1'
const testQuartzFinishes = process.env.MC_PLAIN_QUARTZ_FINISHES === '1'
const testFurnaceRedSand = process.env.MC_PLAIN_FURNACE_RED_SAND === '1'
const testFurnaceGlass = testFurnaceRedSand || process.env.MC_PLAIN_FURNACE_GLASS === '1'
const testFurnaceStone = process.env.MC_PLAIN_FURNACE_STONE === '1'
const testFurnaceSmoothStone = process.env.MC_PLAIN_FURNACE_SMOOTH_STONE === '1'
const crackedMasonry = process.env.MC_PLAIN_FURNACE_CRACKED ?? null
assert.ok(crackedMasonry === null ||
  ['stone_bricks', 'nether_bricks', 'deepslate_bricks', 'deepslate_tiles'].includes(crackedMasonry),
'choose a plain brick or tile furnace source')
const smoothMasonry = process.env.MC_PLAIN_FURNACE_SMOOTH_MASONRY ?? null
assert.ok(smoothMasonry === null || ['sandstone', 'red_sandstone', 'basalt'].includes(smoothMasonry),
  'choose sandstone, red sandstone, or basalt')
assert.ok(crackedMasonry === null || smoothMasonry === null, 'choose one masonry family')
const charcoalLogVariant = process.env.MC_PLAIN_FURNACE_CHARCOAL_VARIANT ?? null
assert.ok(charcoalLogVariant === null ||
  /^(stripped_)?(oak|spruce|birch|jungle|acacia|dark_oak|mangrove|cherry|pale_oak)_(log|wood)$/.test(charcoalLogVariant),
'choose one of the burnable log or wood variants')
assert.ok(charcoalLogVariant === null || (crackedMasonry === null && smoothMasonry === null),
  'choose one fixture recipe')
const plantSmelting = process.env.MC_PLAIN_FURNACE_PLANT_RESOURCE ?? null
const plantSmelted = { chorus_fruit: 'popped_chorus_fruit', sea_pickle: 'lime_dye' }
assert.ok(plantSmelting === null || Object.hasOwn(plantSmelted, plantSmelting),
  'choose chorus_fruit or sea_pickle')
assert.ok(plantSmelting === null || (crackedMasonry === null && smoothMasonry === null && charcoalLogVariant === null),
  'choose one standalone smelting fixture')
const mineralSmelting = process.env.MC_PLAIN_FURNACE_MINERAL_ORE ?? null
const mineralSmelted = {
  coal_ore: 'coal', deepslate_coal_ore: 'coal',
  lapis_ore: 'lapis_lazuli', deepslate_lapis_ore: 'lapis_lazuli',
  redstone_ore: 'redstone', deepslate_redstone_ore: 'redstone',
  emerald_ore: 'emerald', deepslate_emerald_ore: 'emerald',
  diamond_ore: 'diamond', deepslate_diamond_ore: 'diamond',
  nether_quartz_ore: 'quartz', ancient_debris: 'netherite_scrap'
}
assert.ok(mineralSmelting === null || Object.hasOwn(mineralSmelted, mineralSmelting),
  'choose a supported mineral ore')
assert.ok(mineralSmelting === null ||
  (plantSmelting === null && crackedMasonry === null && smoothMasonry === null && charcoalLogVariant === null),
  'choose one standalone smelting fixture')
const masonryFinish = process.env.MC_PLAIN_FURNACE_MASONRY_FINISH ?? null
const masonryFinished = {
  cobbled_deepslate: 'deepslate',
  polished_blackstone_bricks: 'cracked_polished_blackstone_bricks'
}
assert.ok(masonryFinish === null || (Object.hasOwn(masonryFinished, masonryFinish) &&
  crackedMasonry === null && smoothMasonry === null && charcoalLogVariant === null &&
  plantSmelting === null && mineralSmelting === null), 'choose one standalone masonry finish')
const testFurnaceSmoothQuartz = process.env.MC_PLAIN_FURNACE_SMOOTH_QUARTZ === '1'
const testFurnaceGlazed = process.env.MC_PLAIN_FURNACE_GLAZED === '1'
const testFurnaceIron = process.env.MC_PLAIN_FURNACE_IRON === '1'
const testFurnaceGold = process.env.MC_PLAIN_FURNACE_GOLD === '1'
const testFurnaceCopper = process.env.MC_PLAIN_FURNACE_COPPER === '1'
const testFurnaceShiftStage = process.env.MC_PLAIN_FURNACE_SHIFT_STAGE === '1'
const testFurnaceOutputHotbar = process.env.MC_PLAIN_FURNACE_OUTPUT_HOTBAR === '1'
const testFurnaceHotbarReturn = process.env.MC_PLAIN_FURNACE_HOTBAR_RETURN === '1'
const testFurnaceHotbar = testFurnaceHotbarReturn || testFurnaceOutputHotbar || process.env.MC_PLAIN_FURNACE_HOTBAR === '1'
const testFurnaceStaleTerrain = process.env.MC_PLAIN_FURNACE_STALE_TERRAIN === '1'
const testFurnaceRetainNeighbors = process.env.MC_PLAIN_FURNACE_RETAIN_NEIGHBORS === '1'
const testFurnaceRetainHeat = process.env.MC_PLAIN_FURNACE_RETAIN_HEAT === '1'
const charcoalWood = process.env.MC_PLAIN_FURNACE_CHARCOAL_WOOD ??
  (testFurnaceRetainHeat || process.env.MC_PLAIN_FURNACE_CHARCOAL_RECIPE === '1' ? 'oak' : null)
assert.ok(charcoalWood === null || ['oak', 'spruce', 'birch', 'jungle', 'acacia', 'dark_oak'].includes(charcoalWood),
  'Choose a supported classic log species')
const testFurnaceCharcoalRecipe = charcoalWood !== null
const fixtureCharcoalLog = `${charcoalWood}_log`
const testFurnacePotato = process.env.MC_PLAIN_FURNACE_POTATO === '1'
const testFurnacePork = process.env.MC_PLAIN_FURNACE_PORK === '1'
const testFurnaceCod = process.env.MC_PLAIN_FURNACE_COD === '1'
const testFurnaceSalmon = process.env.MC_PLAIN_FURNACE_SALMON === '1'
const testFurnaceKelp = process.env.MC_PLAIN_FURNACE_KELP === '1'
const testFurnaceCursorClock = process.env.MC_PLAIN_FURNACE_CURSOR_CLOCK === '1'
const testFurnaceActivePickup = process.env.MC_PLAIN_FURNACE_ACTIVE_PICKUP_HEAT === '1'
const testFurnaceFuelClock = process.env.MC_PLAIN_FURNACE_PAID_FUEL_CLOCK === '1'
const testFurnacePickupHeat = process.env.MC_PLAIN_FURNACE_PICKUP_HEAT === '1'
const rawAnimal = process.env.MC_PLAIN_FURNACE_ANIMAL ?? null
const animalMeal = rawAnimal === null ? null : {
  chicken: ['cooked_chicken', 20, 7.2000003],
  mutton: ['cooked_mutton', 20, 9.6],
  rabbit: ['cooked_rabbit', 19, 6]
}[rawAnimal]
assert.ok(rawAnimal === null || Array.isArray(animalMeal), 'choose chicken, mutton or rabbit')
const testFurnaceMeal = animalMeal !== null || testFurnacePork || testFurnaceCod || testFurnaceSalmon || testFurnaceKelp
const testFurnaceInputSplitClock = process.env.MC_PLAIN_FURNACE_INPUT_SPLIT_CLOCK === '1'
const testFurnaceShiftTopUpClock = process.env.MC_PLAIN_FURNACE_SHIFT_TOP_UP_CLOCK === '1'
const testFurnaceShiftTopUp = testFurnaceShiftTopUpClock || process.env.MC_PLAIN_FURNACE_SHIFT_TOP_UP === '1'
const testFurnaceRightSplit = testFurnaceShiftTopUp || process.env.MC_PLAIN_FURNACE_RIGHT_SPLIT === '1'
const testFurnaceShiftWhole = testFurnaceInputSplitClock || testFurnaceShiftTopUp || process.env.MC_PLAIN_FURNACE_SHIFT_STACK === '1'
const testFurnaceStack = testFurnaceShiftWhole || testFurnaceMeal || testFurnaceRightSplit || testFurnacePotato || process.env.MC_PLAIN_FURNACE_STACK === '1'
const furnacePlankWood = process.env.MC_PLAIN_FURNACE_PLANKS_WOOD ??
  (process.env.MC_PLAIN_FURNACE_OAK_PLANKS === '1' ? 'oak' : null)
const modernFurnacePlank = ['mangrove', 'cherry', 'pale_oak', 'bamboo'].includes(furnacePlankWood)
assert.ok(furnacePlankWood === null || modernFurnacePlank ||
  ['oak', 'spruce', 'birch', 'jungle', 'acacia', 'dark_oak'].includes(furnacePlankWood),
'Choose a supported Overworld plank species')
const testFurnaceWoodenPlanks = furnacePlankWood !== null
const testFurnaceLogFuel = process.env.MC_PLAIN_FURNACE_OAK_LOG_FUEL === '1'
const testFurnaceTableFuel = process.env.MC_PLAIN_FURNACE_CRAFTING_TABLE_FUEL === '1'
assert.ok(Number(testFurnaceLogFuel) + Number(testFurnaceWoodenPlanks) + Number(testFurnaceTableFuel) <= 1,
  'choose one 300-tick fuel')
const fixtureLog = `${furnacePlankWood}_log`
const fixturePlanks = `${furnacePlankWood}_planks`
const fixtureWoodFuel = testFurnaceTableFuel ? 'crafting_table' : testFurnaceLogFuel ? 'oak_log' : fixturePlanks
const testFurnaceCharcoal = process.env.MC_PLAIN_FURNACE_CHARCOAL === '1'
const testFurnaceKelpBlock = process.env.MC_PLAIN_FURNACE_KELP_BLOCK === '1'
const testFurnaceCoalBlock = process.env.MC_PLAIN_FURNACE_COAL_BLOCK === '1'
const testFurnaceSolidFuelCraft = testFurnaceKelpBlock || testFurnaceCoalBlock
const testFurnace = masonryFinish !== null || mineralSmelting !== null || plantSmelting !== null || charcoalLogVariant !== null || crackedMasonry !== null || smoothMasonry !== null || testFurnaceStaleTerrain || testFurnaceRetainNeighbors || testFurnaceGold || testFurnaceGlazed || testFurnaceActivePickup || testFurnaceFuelClock || testFurnacePickupHeat || testFurnaceCursorClock || testFurnaceSolidFuelCraft || testFurnaceReuse || testFurnaceOutput || testFurnaceStone || testFurnaceGlass || testFurnaceClay || testFurnaceSponge || testFurnaceCactus || testFurnaceNetherrack || testFurnaceSmoothStone || testFurnaceSmoothQuartz || testFurnaceIron || testFurnaceCopper ||
  testFurnaceShiftStage || testFurnaceCharcoal || testFurnaceWoodenPlanks || testFurnaceLogFuel || testFurnaceTableFuel || testFurnaceStack || testFurnaceCharcoalRecipe || testFurnaceHotbar || process.env.MC_PLAIN_FURNACE === '1'
const testWorkbenchIronConversion = process.env.MC_PLAIN_WORKBENCH_IRON_CONVERSION === '1'
const testWorkbenchMetalConversion = testWorkbenchIronConversion ||
  process.env.MC_PLAIN_WORKBENCH_GOLD_CONVERSION === '1'
const testWorkbenchGoldenCarrot = process.env.MC_PLAIN_WORKBENCH_GOLDEN_CARROT === '1'
const testWorkbenchGoldenApple = process.env.MC_PLAIN_WORKBENCH_GOLDEN_APPLE === '1'
const testWorkbenchBrickShapes = process.env.MC_PLAIN_WORKBENCH_BRICK_SHAPES === '1'
const testWorkbenchMagmaBlock = process.env.MC_PLAIN_WORKBENCH_MAGMA_BLOCK === '1'
const testWorkbenchSlimeStorage = process.env.MC_PLAIN_WORKBENCH_SLIME_STORAGE === '1'
const testWorkbenchFishingRod = process.env.MC_PLAIN_WORKBENCH_FISHING_ROD === '1'
const testWorkbenchSnowLayers = process.env.MC_PLAIN_WORKBENCH_SNOW_LAYERS === '1'
const testWorkbenchHoneycombBlock = process.env.MC_PLAIN_WORKBENCH_HONEYCOMB_BLOCK === '1'
const testWorkbenchFireCharge = process.env.MC_PLAIN_WORKBENCH_FIRE_CHARGE === '1'
const resinMasonry = process.env.MC_PLAIN_WORKBENCH_RESIN_MASONRY ?? null
const ordinaryBrickMasonry = process.env.MC_PLAIN_WORKBENCH_BRICK_MASONRY ?? null
assert.ok(resinMasonry === null || ordinaryBrickMasonry === null, 'choose one brick material')
const brickMasonry = resinMasonry ?? ordinaryBrickMasonry
const brickMasonryRecipes = {
  slab: { cells: [4, 5, 6], output: 'brick_slab:6' },
  stairs: { cells: [3, 5, 6, 7, 8, 9], output: 'brick_stairs:4' },
  wall: { cells: [4, 5, 6, 7, 8, 9], output: 'brick_wall:6' }
}
assert.ok(brickMasonry === null ||
  (!testWorkbenchBrickShapes && Object.hasOwn(brickMasonryRecipes, brickMasonry)),
'choose one of the slab, stairs or wall fixtures')
const testWorkbenchBrickMasonry = brickMasonry !== null
const testWorkbenchGlisteringMelon = process.env.MC_PLAIN_WORKBENCH_GLISTERING_MELON === '1'
const testWorkbenchFermentedEye = process.env.MC_PLAIN_WORKBENCH_FERMENTED_EYE === '1'
assert.ok([testWorkbenchGoldenCarrot, testWorkbenchGoldenApple, testWorkbenchGlisteringMelon, testWorkbenchFermentedEye]
  .filter(Boolean).length <= 1, 'choose one fruit or brewing ingredient recipe')
const testWorkbenchGoldenFruit = testWorkbenchGoldenCarrot || testWorkbenchGoldenApple || testWorkbenchGlisteringMelon
const testWorkbenchRabbitStew = process.env.MC_PLAIN_WORKBENCH_RABBIT_STEW === '1'
const testWorkbenchObserver = process.env.MC_PLAIN_WORKBENCH_OBSERVER === '1'
const testWorkbenchPiston = process.env.MC_PLAIN_WORKBENCH_PISTON === '1'
const testWorkbenchDropper = process.env.MC_PLAIN_WORKBENCH_DROPPER === '1'
const testWorkbenchNoteBlock = process.env.MC_PLAIN_WORKBENCH_NOTE_BLOCK === '1'
const testWorkbenchHotbarSplit = process.env.MC_PLAIN_WORKBENCH_HOTBAR_SPLIT === '1'
const testWorkbenchHotbarGrid = testWorkbenchHotbarSplit || process.env.MC_PLAIN_WORKBENCH_HOTBAR_GRID === '1'
const testWorkbenchBackpackSplit = process.env.MC_PLAIN_WORKBENCH_BACKPACK_SPLIT === '1'
const testWorkbenchShiftReturn = process.env.MC_PLAIN_WORKBENCH_SHIFT_RETURN === '1'
const testWorkbenchShiftOrigin = process.env.MC_PLAIN_WORKBENCH_SHIFT_ORIGIN === '1'
const testWorkbenchShiftStage = testWorkbenchShiftOrigin || process.env.MC_PLAIN_WORKBENCH_SHIFT_STAGE === '1'
const testShovelPath = process.env.MC_PLAIN_SURVIVAL_SHOVEL_PATH === '1'
const testMushroomStew = process.env.MC_PLAIN_WORKBENCH_MUSHROOM_STEW === '1'
const testPumpkinPieShift = process.env.MC_PLAIN_WORKBENCH_PUMPKIN_PIE_SHIFT === '1'
const testPumpkinPie = testPumpkinPieShift || process.env.MC_PLAIN_WORKBENCH_PUMPKIN_PIE === '1'
const testStoneAxe = process.env.MC_PLAIN_WORKBENCH_STONE_AXE === '1'
const testWorkbench = testMushroomStew || testPumpkinPie || testStoneAxe || testShovelPath || testWorkbenchHay || testWorkbenchBowl || testWorkbenchCampfire || testWorkbenchCoalBlock || testWorkbenchBread || testWorkbenchPaper || testWorkbenchRedSandstoneSlab || testWorkbenchSandstoneMasonry || testWorkbenchSandstoneSlab || testWorkbenchGlassPane || testWorkbenchShiftStage || testWorkbenchShiftReturn || testWorkbenchBackpackSplit || testWorkbenchNoteBlock || testWorkbenchRepeater || testWorkbenchChest || testWorkbenchTripwire || testWorkbenchIronBars || testWorkbenchCompass || testWorkbenchBucket || testWorkbenchLadder || testWorkbenchMulti || testWorkbenchPickup || testWorkbenchCursorRemainder || testWorkbenchOutput ||
  testWorkbenchGridStack || testWorkbenchShiftRemainder || testWorkbenchShiftStack || testWorkbenchPiston || testWorkbenchObserver || testWorkbenchRabbitStew || testWorkbenchGoldenFruit || testWorkbenchFermentedEye || testWorkbenchBrickShapes || testWorkbenchBrickMasonry || testWorkbenchMagmaBlock || testWorkbenchSlimeStorage || testWorkbenchFishingRod || testWorkbenchSnowLayers || testWorkbenchMultiDyeBlends || testWorkbenchDyeBlends || testWorkbenchPrimaryDyes || testWorkbenchColoredCarpet || testWorkbenchAmethyst || testWorkbenchBuildingCompression || testWorkbenchPrismarine || testWorkbenchNetherite || testWorkbenchMealRecipes || testWorkbenchHoneycombBlock || testWorkbenchFireCharge || testWorkbenchMetalConversion || testWorkbenchDropper || testWorkbenchHotbarGrid || process.env.MC_PLAIN_WORKBENCH === '1'
const servers = []
const clients = new Set()
const profiles = versions.map((version, index) => ({ version, index, name: `PlainCraft${index}`, level: 3 }))
function uuid (name) {
  const b = createHash('md5').update(`OfflinePlayer:${name}`).digest()
  b[6] = (b[6] & 15) | 48
  b[8] = (b[8] & 63) | 128
  const h = b.toString('hex')
  return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`
}

async function until (ready, message, fail = () => undefined, timeout = 15_000) {
  const end = performance.now() + timeout
  for (;;) {
    const error = fail()
    if (error) throw error
    if (await ready()) return
    if (performance.now() > end) throw new Error(message)
    await sleep(20)
  }
}

async function launch (label, experimental, stems) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=survival', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  // Keep the crafting key absent in the control fixture, but enable the test-item source.
  await writeFile(join(cwd, 'morecore.toml'),
    '[world]\nexperimental-ground-items = true\nexperimental-plain-inventory = true\n' +
    (experimental ? 'experimental-plain-crafting = true\n' : '') +
    (testDeathGrid && experimental ? 'experimental-vitals = true\nexperimental-death = true\n' : '') +
    ((testWorkbench || testFurnaceSolidFuelCraft) && experimental ? 'experimental-workbench = true\n' : '') +
    (testShovelPath ? 'experimental-block-use = true\n' : '') +
    (label === 'path-on' ? 'experimental-survival-path-flatten = true\n' : '') +
    (testCauldronWater && experimental ? 'experimental-block-use = true\nexperimental-survival-cauldron-water = true\n' : '') +
    (label === 'powder-on' ? 'experimental-survival-cauldron-powder-snow = true\n' : '') +
    ((label === 'lava-draw-on' || label === 'lava-refill-on') ? 'experimental-survival-cauldron-lava-draw = true\n' : '') +
    (label === 'lava-refill-on' ? 'experimental-survival-cauldron-lava-refill = true\n' : '') +
    (testCauldronRefill && experimental ? 'experimental-survival-cauldron-refill = true\n' : '') +
    (testWorkbench ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:crafting_table"\n' : '') +
    (testFurnace ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:furnace"\n' : '') +
    ((testFurnace || testFurnaceLavaRemainder) && experimental ? 'experimental-furnace = true\nexperimental-vitals = true\nexperimental-food = true\n' : '') +
    (testClayRepack && experimental ? 'experimental-survival-mining = true\nexperimental-clay-harvest = true\n' : '') +
    (testFurnaceClay && experimental ? 'experimental-survival-mining = true\nexperimental-clay-harvest = true\n' : '') +
    (testFurnaceSponge && experimental ? 'experimental-survival-mining = true\nexperimental-sponge-harvest = true\n' : '') +
    ((testWorkbenchObserver || testQuartzBlock || testQuartzFinishes || testFurnaceSmoothQuartz || testFurnaceCopper) && experimental ? 'experimental-survival-mining = true\nexperimental-pickaxe-mining = true\n' : '') +
    ((testWorkbenchRabbitStew || testWorkbenchGoldenCarrot) && experimental ? 'experimental-vitals = true\nexperimental-food = true\n' : '') +
    (testWorkbenchGoldenApple && experimental ? 'experimental-vitals = true\nexperimental-food = true\n' : '') +
    (testFurnaceShiftWhole && label === 'opt-in' ? 'experimental-furnace-shift-stack = true\n' : '') +
    ((testFurnaceRetainHeat || testFurnaceRetainNeighbors || testFurnaceStaleTerrain) && experimental ? 'experimental-furnace-retain-heat = true\n' : '') +
    (testOutputThrow || testInputThrow || testWorkbenchPaidDrop || testWorkbenchResultThrow || testWorkbenchGridThrow || testWorkbenchBackpackThrow || testWorkbenchIngredientDrop || testFurnaceOutputDrop || testFurnaceIngredientThrow || testFurnaceBackpackThrow || testFurnaceIngredientDrop ? 'experimental-ground-drops = true\n' : '') +
    (stems !== undefined ? 'experimental-farmland-tilling = true\nexperimental-survival-farmland-tilling = true\n' : '') +
    (stems ? 'experimental-survival-stem-planting = true\n' : ''))
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { label, proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
  servers.push(server)
  server.closed = new Promise(resolve => {
    proc.once('close', (code, signal) => {
      server.done = true
      resolve({ code, signal })
    })
  })
  proc.once('error', error => { server.error = error })
  proc.stdin.on('error', error => { server.error ??= error })
  for (const stream of [proc.stdout, proc.stderr]) {
    createInterface({ input: stream }).on('line', line => {
      server.lines.push(line)
      if (server.lines.length > 100) server.lines.shift()
      const port = line.match(/127\.0\.0\.1:(\d+)/)
      if (/server on|Listening on/i.test(line) && port) server.port = Number(port[1])
      if (line.includes('Done (')) server.ready = true
    })
  }
  await until(() => server.port && server.ready, `${label}: fixture did not bind`, () => problem(server))
  return server
}

async function stop (server, graceful) {
  if (!server.done && !server.error) {
    if (graceful) server.proc.stdin.end('stop\n')
    else server.proc.kill()
  }
  const timer = setTimeout(() => server.proc.kill('SIGKILL'), 10_000)
  try {
    const result = await server.closed
    if (graceful) assert.deepEqual(result, { code: 0, signal: null })
  } finally {
    clearTimeout(timer)
  }
}

function problem (server, state) {
  return state?.error ?? server.error ?? (server.done ? new Error('Plain-crafting fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, drops: [], removals: [], packets: [], action: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false, respawn: !testDeathGrid
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
  })
  bot._client.on('spawn_entity', p => {
    if (p.type === bot.registry.entitiesByName.item.id) state.drops.push(p)
  })
  bot._client.on('entity_destroy', p => state.removals.push(...p.entityIds))
  if (testMushroomStew || testPumpkinPie || testStoneAxe || testShovelPath || testWorkbenchLadder || testWorkbenchOutput || testQuartzFinishes || testQuartzBlock || testInputThrow || testOutputThrow || testFurnace || testWorkbenchBucket || testWorkbenchCompass || testWorkbenchIronBars || testWorkbenchTripwire || testWorkbenchChest || testWorkbenchBowl || testWorkbenchCampfire || testWorkbenchRepeater || testWorkbenchNoteBlock || testWorkbenchBackpackSplit || testWorkbenchShiftReturn || testWorkbenchShiftStage || testWorkbenchGlassPane || testWorkbenchBread || testWorkbenchPaper || testWorkbenchRedSandstoneSlab || testWorkbenchSandstoneMasonry || testWorkbenchSandstoneSlab || testWorkbenchCoalBlock || testWorkbenchHay || testWorkbenchObserver || testWorkbenchRabbitStew || testWorkbenchGoldenFruit || testWorkbenchFermentedEye || testWorkbenchBrickShapes || testWorkbenchBrickMasonry || testWorkbenchMagmaBlock || testWorkbenchSlimeStorage || testWorkbenchFishingRod || testWorkbenchSnowLayers || testWorkbenchMultiDyeBlends || testWorkbenchDyeBlends || testWorkbenchPrimaryDyes || testWorkbenchColoredCarpet || testWorkbenchAmethyst || testWorkbenchBuildingCompression || testWorkbenchPrismarine || testWorkbenchNetherite || testWorkbenchMealRecipes || testWorkbenchHoneycombBlock || testWorkbenchFireCharge || testWorkbenchMetalConversion) {
    state.dropItems = new Map()
    bot._client.on('entity_metadata', p => {
      const item = p.metadata?.find(entry => entry.key === (state.legacy ? 7 : 8))?.value
      if (item?.itemId !== undefined) state.dropItems.set(p.entityId, item)
    })
  }
  state.slots = Array(46).fill(null)
  state.cursor = null
  for (const name of ['set_slot', 'window_items', 'transaction', 'set_cursor_item', 'open_window', 'close_window',
    'craft_progress_bar']) {
    const observe = p => {
      if (p.windowId === 0 && p.stateId !== undefined) state.stateId = p.stateId
      if (name === 'window_items' && p.windowId === 0) {
        state.slots = [...p.items]
        if (!state.legacy) state.cursor = p.carriedItem
      } else if (name === 'set_slot') {
        if (p.windowId === 0 || p.windowId === -2) state.slots[p.slot] = p.item
        if (p.windowId === -1 && p.slot === -1) {
          state.cursor = p.item
          state.latestCursor = p.item
        }
      } else if (name === 'set_cursor_item') {
        state.cursor = p.contents
      }
      state.packets.push({ name, ...p })
    }
    if (name === 'transaction') state.observeTransaction = observe
    bot._client.on(name, observe)
  }
  if (testDeathGrid) {
    bot._client.on(state.legacy ? 'combat_event' : 'death_combat_event', p => {
      if (!state.legacy || p.event === 2) state.packets.push({ name: 'fixture_death' })
    })
    bot._client.on('update_health', p => state.packets.push({ name: 'fixture_health', hp: p.health }))
  }
  return state
}

function positionPacket (state, at) {
  const [x, y, z] = at
  state.bot.entity.position.set(x, y, z)
  state.bot.entity.onGround = true
  const flags = state.legacy ? { onGround: true } : {
    flags: { onGround: true, hasHorizontalCollision: false }
  }
  state.bot._client.write('position', { x, y, z, ...flags })
}

async function teleport (server, state, at) {
  const fail = () => problem(server, state)
  const [x, y, z] = at
  await until(() => state.bot.entity && state.positions, state.name + ': initial spawn not observed', fail)
  const previous = state.positions
  state.bot.chat('/tp ' + at.join(' '))
  await until(() => state.positions > previous && at.every((n, i) => n === state.position[i]),
    state.name + ': fixture teleport not observed', fail)
  const floor = testFurnace ? 'furnace' : testWorkbench ? 'crafting_table' : 'grass_block'
  await until(() => state.bot.blockAt(new Vec3(Math.floor(x), y - 1, Math.floor(z)))?.name === floor,
    state.name + ': fixture terrain not loaded', fail)
  positionPacket(state, at)
  await sleep(130)
}

function count (item) { return item?.itemCount ?? 0 }

function click (state, slot, { mouseButton = 0, mode = 0, stateId = state.stateId, forged = false, windowId = 0 } = {}) {
  const { legacy, bot, version } = state
  const stone = bot.registry.itemsByName.stone.id
  const base = { windowId, slot, mouseButton, mode }
  const action = ++state.action
  if (legacy) {
    const item = forged ? { present: true, itemId: stone, itemCount: 63, nbtData: undefined } : { present: false }
    bot._client.write('window_click', { ...base, action, item })
  } else {
    const cursorItem = version === '1.21.4'
      ? (forged ? { itemId: stone, itemCount: 63, addedComponentCount: 0, removedComponentCount: 0, components: [], removeComponents: [] } : { itemCount: 0 })
      : (forged ? { itemId: stone, itemCount: 63, components: [], removeComponents: [] } : undefined)
    bot._client.write('window_click', {
      ...base, stateId, changedSlots: forged ? [{ location: 44, item: cursorItem }] : [], cursorItem
    })
  }
  return action
}

async function check (server, state, index, enabled, stems) {
  const x = 5.5 + index * 160
  const fail = () => problem(server, state)
  const wait = (ready, message) => until(ready, state.version + ': ' + message, fail)
  await teleport(server, state, [x, 4, 5.5])
  if (state.legacy) {
    // Mineflayer joins before installing its transaction listener. Keep only the
    // raw observer: this fixture acknowledges rejected transactions itself.
    state.bot._client.removeAllListeners('transaction')
    state.bot._client.on('transaction', state.observeTransaction)
  }
  const receive = async (item, number) => {
    state.bot.chat(`/morecore test-item ${item} ${number}`)
    await wait(() => state.drops.length === 1, 'source material not spawned')
    positionPacket(state, [x + 2, 4, 5.5])
    await wait(() => count(state.slots[36]) === number && state.removals.includes(state.drops[0].entityId),
      'could not collect server-created material')
  }
  const typeNames = new Map(Object.entries(state.bot.registry.itemsByName)
    .map(([name, item]) => [item.id, name]))
  const itemName = item => count(item) ? `${typeNames.get(item.itemId)}:${count(item)}` : null
  const liveState = () => Object.fromEntries([...state.slots.map((item, slot) => [slot, itemName(item)]),
    ['cursor', itemName(state.cursor)]].filter(([, stack]) => stack))
  const perform = async (slot, options, accepted, expected, message) => {
    const before = state.packets.length
    const action = click(state, slot, options)
    if (state.legacy) {
      const ack = () => state.packets.slice(before).find(p => p.name === 'transaction' && p.action === action)
      await wait(ack, 'missing legacy transaction ACK: ' + message)
      assert.equal(ack().accepted, accepted, message)
      if (!accepted) state.bot._client.write('transaction', { windowId: 0, action, accepted: true })
    }
    await wait(() => state.packets.slice(before).some(p => p.name === 'window_items'),
      'no authoritative inventory update: ' + message)
    await wait(() => JSON.stringify(liveState()) === JSON.stringify(expected),
      `${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(liveState())}`)
    assert.deepEqual(liveState(), expected, message)
  }

  if (testDeathGrid) {
    await receive('stone', 3)
    await perform(36, {}, true, { cursor: 'stone:3' }, 'lift exact backed stones into personal cursor')
    if (!enabled) {
      await perform(1, { mouseButton: 1 }, false, { cursor: 'stone:3' }, 'disabled crafting rejects personal grid')
      await perform(36, {}, true, { 36: 'stone:3' }, 'return unchanged default cursor')
      console.log(`PASS ${state.version}: no staged personal craft without opting in.`)
      return
    }
    await perform(1, { mouseButton: 1 }, true,
      { 0: 'stone_button:1', 1: 'stone:1', cursor: 'stone:2' }, 'stage one stone, leaving two on the cursor')
    const mark = state.packets.length
    state.bot.chat('/morecore test-vitals damage 20')
    await wait(() => state.packets.slice(mark).some(p => p.name === 'fixture_death'), 'no real death packet')
    const death = state.packets.findIndex((p, index) => index >= mark && p.name === 'fixture_death')
    assert.ok(state.packets.slice(mark, death).some(p => p.name === 'window_items' && p.windowId === 0 &&
      itemName(p.items[36]) === 'stone:3' && count(p.items[0]) === 0 && count(p.items[1]) === 0),
    'death did not return the exact personal grid and cursor into the canonical inventory before its combat packet')
    assert.deepEqual(liveState(), { 36: 'stone:3' })

    const positionBefore = state.positions
    const before = state.packets.length
    state.bot._client.write('client_command', { actionId: 'perform_respawn' })
    await wait(() => state.positions > positionBefore && state.packets.slice(before).some(p =>
      p.name === 'fixture_health' && p.hp === 20), 'living respawn did not arrive')
    assert.deepEqual(liveState(), { 36: 'stone:3' })
    assert.equal(state.drops.length, 1, 'personal restitution spawned or duplicated an item')
    console.log(`PASS ${state.version}: death returns one grid stone and two cursor stones exactly once before respawn.`)
    return
  }

  if (testWorkbench || testFurnace) {
    if (enabled && modernFurnacePlank && !state.bot.registry.itemsByName[fixturePlanks]) {
      assert.equal(state.version, '1.16.5')
      return
    }
    const stacked = testWorkbenchCursorRemainder || testWorkbenchOutput || testWorkbenchGridStack || testWorkbenchShiftRemainder || testWorkbenchShiftStack
    const initial = testWorkbenchMossy ? 17 : (testFurnaceReuse || testFurnaceOutput || testFurnaceStack) ? 3 : testFurnace ? 2 : testWorkbenchBowl && enabled ? 1 : testWorkbenchCampfire && enabled ? 4 : (testWorkbenchBread || testWorkbenchPaper) ? 7 : testWorkbenchRepeater ? 4 : testWorkbenchTripwire ? 3 : testWorkbenchIronBars ? 13 : testWorkbenchCompass ? 5 : testWorkbenchBucket ? 7 : testWorkbenchLadder ? 15 : testWorkbenchMulti ? 64 : stacked ? 17 : 9
    const input = testFurnace && enabled ? (testFurnaceSmoothStone ? 'cobblestone' : testFurnaceCharcoalRecipe ? fixtureCharcoalLog : testFurnacePotato ? 'potato' : testFurnaceKelp ? 'kelp' : testFurnaceSalmon ? 'salmon' : testFurnaceCod ? 'cod' : testFurnacePork ? 'porkchop' : (rawAnimal ?? 'beef')) : (testWorkbenchBowl || testWorkbenchCampfire) && enabled ? 'oak_log' : testWorkbenchBread && enabled ? 'wheat' : testWorkbenchPaper && enabled ? 'sugar_cane' : testWorkbenchRepeater && enabled ? 'stone' : testWorkbenchClock && enabled ? 'gold_ingot' : (testWorkbenchBucket || testWorkbenchCompass || testWorkbenchIronBars || testWorkbenchTripwire) && enabled ? 'iron_ingot' : testWorkbenchLadder && enabled ? 'stick' : 'cobblestone'
    // Other bots' fixtures can be visible at shared login spawn. Entering the
    // isolated plot starts our accounting; a respawn of the same ID is not a
    // duplicate item. Require each known ingredient's metadata AND real pickup.
    const firstArenaDrop = state.drops.length
    const furnaceFixtureIds = new Set()
    const receiveFurnaceMaterial = async (item, quantity, slot, returnToOrigin = false, delivered = quantity) => {
      if (returnToOrigin) await teleport(server, state, [x, 4, 5.5])
      const before = state.drops.length
      const expected = `${item}:${quantity}`
      state.bot.chat(`/morecore test-item ${item} ${quantity}`)
      const source = () => state.drops.slice(before).find(drop =>
        drop.x === x + 2 && drop.y === 4.125 && drop.z === 5.5 &&
        itemName(state.dropItems.get(drop.entityId)) === expected)
      await wait(source, 'local fixture with exact item metadata was not spawned: ' + expected)
      const id = source().entityId
      assert.ok(!furnaceFixtureIds.has(id), 'new ingredient reused an earlier fixture ID')
      positionPacket(state, [x + 2, 4, 5.5])
      await wait(() => itemName(state.slots[slot]) === `${item}:${delivered}` && state.removals.includes(id),
        'local fixture did not reconcile into its expected authoritative slot: ' + expected)
      furnaceFixtureIds.add(id)
    }
    const assertFurnaceGround = () => {
      const observed = state.drops.slice(firstArenaDrop)
      const unexpected = observed.filter(drop => !furnaceFixtureIds.has(drop.entityId))
      assert.deepEqual(unexpected.map(({ entityId, x, y, z }) => ({
        entityId, x, y, z, item: itemName(state.dropItems.get(entityId))
      })), [], 'unexpected ground item in isolated furnace plot')
      assert.deepEqual(new Set(observed.map(drop => drop.entityId)), furnaceFixtureIds)
    }
    const stoneAxeSources = state.legacy
      ? [['cobblestone', 3, 36, [1, 4]], ['blackstone', 2, 37, [2]], ['stick', 3, 38, [5, 7]]]
      : [['cobblestone', 2, 36, [1]], ['blackstone', 2, 37, [2]], ['stick', 3, 38, [5, 7]],
          ['cobbled_deepslate', 2, 39, [4]]]
    const pieSources = testMushroomStew
      ? [['brown_mushroom', 2, 36, 9], ['red_mushroom', 2, 37, 1], ['bowl', 2, 38, 5]]
      : testPumpkinPieShift
      ? [['pumpkin', 3, 36, 9], ['sugar', 2, 37, 1], ['egg', 4, 38, 5]]
      : [['pumpkin', 2, 36, 9], ['sugar', 2, 37, 1], ['egg', 2, 38, 5]]
    if (testMushroomStew || testPumpkinPie) {
      for (const [ingredient, amount, slot] of pieSources) {
        await receiveFurnaceMaterial(ingredient, amount, slot, slot !== 36)
      }
    } else if (testStoneAxe) {
      for (const [ingredient, amount, slot] of stoneAxeSources) {
        await receiveFurnaceMaterial(ingredient, amount, slot, slot !== 36)
      }
    } else if (testShovelPath) {
      await receiveFurnaceMaterial('oak_planks', 1, 36)
      await receiveFurnaceMaterial('stick', 2, 37, true)
    } else if (testFurnace || testWorkbenchBucket || testWorkbenchCompass || testWorkbenchIronBars || testWorkbenchTripwire || testWorkbenchChest || testWorkbenchBowl || testWorkbenchCampfire || testWorkbenchRepeater || testWorkbenchNoteBlock || testWorkbenchBackpackSplit || testWorkbenchShiftReturn || testWorkbenchShiftStage || testWorkbenchGlassPane || testWorkbenchBread || testWorkbenchPaper || testWorkbenchRedSandstoneSlab || testWorkbenchSandstoneMasonry || testWorkbenchSandstoneSlab || testWorkbenchCoalBlock || testWorkbenchHay || testWorkbenchObserver || testWorkbenchRabbitStew || testWorkbenchGoldenFruit || testWorkbenchFermentedEye || testWorkbenchBrickShapes || testWorkbenchBrickMasonry || testWorkbenchMagmaBlock || testWorkbenchSlimeStorage || testWorkbenchFishingRod || testWorkbenchSnowLayers || testWorkbenchMultiDyeBlends || testWorkbenchDyeBlends || testWorkbenchPrimaryDyes || testWorkbenchColoredCarpet || testWorkbenchAmethyst || testWorkbenchBuildingCompression || testWorkbenchPrismarine || testWorkbenchNetherite || testWorkbenchMealRecipes || testWorkbenchHoneycombBlock || testWorkbenchFireCharge || testWorkbenchMetalConversion) await receiveFurnaceMaterial(input, initial, 36)
    else await receive(input, initial)
    const table = { x: Math.floor(x + 2), y: 3, z: 5 }
    const interact = (location = table) => state.bot._client.write('block_place', {
      hand: 0, location, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++state.action
    })
    const since = (first, name, windowId) => state.packets.slice(first)
      .find(p => p.name === name && (windowId === undefined || p.windowId === windowId))
    if (!enabled) {
      const first = state.packets.length
      interact()
      await teleport(server, state, [x + 2, 4, 5.5])
      assert.equal(since(first, 'open_window'), undefined, 'menu opt-in must default to off')
      assert.equal(itemName(state.slots[36]), `cobblestone:${initial}`)
      if (testFurnace || testWorkbenchBucket || testWorkbenchCompass || testWorkbenchIronBars || testWorkbenchTripwire || testWorkbenchChest || testWorkbenchBowl || testWorkbenchCampfire || testWorkbenchRepeater || testWorkbenchNoteBlock || testWorkbenchBackpackSplit || testWorkbenchShiftReturn || testWorkbenchShiftStage || testWorkbenchGlassPane || testWorkbenchBread || testWorkbenchPaper || testWorkbenchRedSandstoneSlab || testWorkbenchSandstoneMasonry || testWorkbenchSandstoneSlab || testWorkbenchCoalBlock || testWorkbenchHay || testWorkbenchObserver || testWorkbenchRabbitStew || testWorkbenchGoldenFruit || testWorkbenchFermentedEye || testWorkbenchBrickShapes || testWorkbenchBrickMasonry || testWorkbenchMagmaBlock || testWorkbenchSlimeStorage || testWorkbenchFishingRod || testWorkbenchSnowLayers || testWorkbenchMultiDyeBlends || testWorkbenchDyeBlends || testWorkbenchPrimaryDyes || testWorkbenchColoredCarpet || testWorkbenchAmethyst || testWorkbenchBuildingCompression || testWorkbenchPrismarine || testWorkbenchNetherite || testWorkbenchMealRecipes || testWorkbenchHoneycombBlock || testWorkbenchFireCharge || testWorkbenchMetalConversion) assertFurnaceGround()
      if (testWorkbenchSoulTorch) {
        console.log(`PASS ${state.version}: soul-torch mode=default-off; workbench stays closed.`)
      }
      if (testWorkbenchShield) {
        console.log(`PASS ${state.version}: shield-craft mode=default-off; workbench stays closed.`)
      }
      if (testWorkbenchIronArmor) {
        console.log(`PASS ${state.version}: iron-armor mode=default-off; workbench stays closed.`)
      }
      console.log(`PASS ${state.version}: no ${testFurnace ? 'furnace' : 'crafting-table'} screen without explicit opt-in.`)
      return
    }
    const open = async (position = table, furnace = testFurnace) => {
      const first = state.packets.length
      interact(position)
      const opened = () => since(first, 'open_window')
      await wait(opened, 'right-click did not open the native menu')
      const { windowId, inventoryType } = opened()
      assert.equal(inventoryType, (state.legacy ? 11 : 12) + (furnace ? 2 : 0))
      const snapshot = () => since(first, 'window_items', windowId)
      await wait(() => snapshot() && state.bot.currentWindow?.id === windowId,
        'native client did not receive menu contents')
      assert.equal(state.bot.currentWindow.type, furnace ? 'minecraft:furnace' : 'minecraft:crafting')
      assert.equal(state.bot.currentWindow.slots.length, furnace ? 39 : 46)
      return snapshot()
    }
    const action = async (window, slot, mode, mouseButton, accepted = true, stateId = window.stateId) => {
      const first = state.packets.length
      const actionId = click(state, slot, { windowId: window.windowId, mode, mouseButton, stateId, forged: true })
      if (state.legacy) {
        const ack = () => state.packets.slice(first).find(p => p.name === 'transaction' &&
          p.windowId === window.windowId && p.action === actionId)
        await wait(ack, 'legacy crafting transaction acknowledgement missing')
        assert.equal(ack().accepted, accepted)
        if (!accepted) state.bot._client.write('transaction', {
          windowId: window.windowId, action: actionId, accepted: true
        })
      }
      const updated = () => since(first, 'window_items', window.windowId)
      await wait(updated, 'authoritative crafting transaction snapshot missing')
      return updated()
    }
    const verifyCursor = async (snapshot, expected) => {
      if (state.legacy) {
        await wait(() => itemName(state.latestCursor) === expected, 'legacy cursor disagreed')
      } else {
        assert.equal(itemName(snapshot.carriedItem), expected)
      }
    }
    const close = async window => {
      const first = state.packets.length
      state.bot._client.write('close_window', { windowId: window.windowId })
      await wait(() => since(first, 'window_items', 0), 'closing did not reconcile real inventory')
    }
    if (testMushroomStew || testPumpkinPie) {
      let live = await open()
      for (const [ingredient, amount, slot, cell] of pieSources) {
        const source = slot + 1
        assert.equal(itemName(live.items[source]), `${ingredient}:${amount}`)
        assert.equal(itemName(live.items[0]), null, 'unfinished pie gave a result')
        live = await action(live, source, 0, 0)
        live = await action(live, cell, 0, testPumpkinPieShift ? 0 : 1)
        if (!testPumpkinPieShift) live = await action(live, source, 0, 0)
      }
      const meal = testMushroomStew ? 'mushroom_stew' : 'pumpkin_pie'
      assert.equal(itemName(live.items[0]), `${meal}:1`)
      if (testPumpkinPieShift) {
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        assert.equal(itemName(live.items[9]), 'pumpkin:1')
        assert.equal(itemName(live.items[1]), null)
        assert.equal(itemName(live.items[5]), 'egg:2')
        assert.equal(itemName(live.items[45]), 'pumpkin_pie:2')
        await verifyCursor(live, null)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'pumpkin:1', 38: 'egg:2', 44: 'pumpkin_pie:2' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: shift-crafting pie stops at the limiting ingredient and returns exact surplus.`)
        return
      }
      live = await action(live, 0, 2, 8)
      assert.equal(itemName(live.items[45]), `${meal}:1`)
      assert.ok([0, 1, 5, 9].every(slot => itemName(live.items[slot]) === null))
      await close(live)
      assert.deepEqual(liveState(), Object.fromEntries([...pieSources.map(([name, amount, slot]) =>
        [slot, `${name}:${amount - 1}`]), [44, `${meal}:1`]]))
      assertFurnaceGround()
      console.log(testMushroomStew
        ? `PASS ${state.version}: mushroom stew consumes one exact item of each color and bowl.`
        : `PASS ${state.version}: shapeless pumpkin pie consumes one exact item of each kind.`)
      return
    } else if (testStoneAxe) {
      let live = await open()
      for (const [ingredient, amount, slot, cells] of stoneAxeSources) {
        const source = slot + 1
        assert.equal(itemName(live.items[source]), `${ingredient}:${amount}`)
        live = await action(live, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        live = await action(live, source, 0, 0)
      }
      assert.equal(itemName(live.items[0]), null, 'shifted lower stick cannot craft an axe')
      assert.equal(itemName(live.items[7]), 'stick:1')
      live = await action(live, 7, 0, 0)
      live = await action(live, 8, 0, 0)
      assert.equal(itemName(live.items[0]), 'stone_axe:1')
      live = await action(live, 0, 2, 8)
      assert.equal(itemName(live.items[45]), 'stone_axe:1')
      assert.ok([0, 1, 2, 4, 5, 8].every(slot => itemName(live.items[slot]) === null))
      await close(live)
      assert.deepEqual(liveState(), Object.fromEntries([...stoneAxeSources.map(([name, amount, slot, cells]) =>
        [slot, `${name}:${amount - cells.length}`]), [44, 'stone_axe:1']]))
      assertFurnaceGround()
      console.log(`PASS ${state.version}: native mixed-stone axe, shifted handle refused and exact materials debited.`)
      return
    }
    if (testShovelPath) {
      let live = await open()
      assert.equal(itemName(live.items[37]), 'oak_planks:1')
      assert.equal(itemName(live.items[38]), 'stick:2')
      live = await action(live, 37, 0, 0)
      live = await action(live, 1, 0, 0)
      live = await action(live, 38, 0, 0)
      live = await action(live, 4, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'incomplete shovel recipe must not resolve')
      live = await action(live, 7, 0, 0)
      assert.equal(itemName(live.items[0]), 'wooden_shovel:1')
      live = await action(live, 0, 2, 2)
      assert.equal(itemName(live.items[39]), 'wooden_shovel:1')
      assert.ok([0, 1, 4, 7, 37, 38].every(slot => itemName(live.items[slot]) === null))
      await close(live)
      assert.deepEqual(liveState(), { 38: 'wooden_shovel:1' })
      const client = state.bot._client
      const damage = () => state.legacy ? state.slots[38]?.nbtData?.value?.Damage?.value ?? 0
        : state.slots[38]?.components?.find(component => component.type === 'damage')?.data ?? 0
      let fences = 0
      const fence = async () => {
        const marker = `shovel_${state.name}_${++fences}`
        let seen = false
        const observe = message => { if (message.includes(marker)) seen = true }
        state.bot.on('messagestr', observe)
        state.bot.chat('/me ' + marker)
        await wait(() => seen, 'shovel action fence was not observed')
        state.bot.removeListener('messagestr', observe)
        await sleep(120)
      }
      client.write('held_item_slot', { slotId: 2 })
      const origin = new Vec3(table.x, table.y, table.z)
      const positive = origin.offset(0, 1, -1)
      const refusal = origin.offset(0, 1, 1)
      const covered = origin.offset(-1, 1, 0)
      const cap = covered.offset(0, 1, 0)
      const name = p => state.bot.blockAt(p)?.name
      // The workbench fixture uses a full top layer of crafting tables.
      // Put exposed dirt above it without replacing the protected workstations.
      for (const { x, y, z } of [positive, refusal, covered, cap]) {
        server.proc.stdin.write(`setblock ${x} ${y} ${z} minecraft:dirt\n`)
      }
      await wait(() => name(positive) === 'dirt' && name(refusal) === 'dirt' && name(covered) === 'dirt' && name(cap) === 'dirt', 'fixture soil not placed')
      const use = (location, direction) => client.write('block_place', {
        hand: 0, location, direction, cursorX: direction === 5 ? 1 : 0.5, cursorY: direction === 5 ? 0.5 : direction === 1 ? 1 : 0, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++state.action
      })
      use(refusal, 0)
      await fence()
      assert.equal(name(refusal), 'dirt', 'bottom-face refusal changed soil')
      assert.equal(damage(), 0, 'bottom-face refusal wore the shovel')
      use(covered, 5)
      await fence()
      assert.equal(name(covered), 'dirt', 'covered soil changed')
      assert.equal(name(cap), 'dirt', 'covered-soil click changed its cap')
      assert.equal(damage(), 0, 'covered-soil refusal wore the shovel')
      use(positive, 1)
      await fence()
      const allowed = server.label === 'path-on'
      assert.equal(name(positive), allowed ? (state.legacy ? 'grass_path' : 'dirt_path') : 'dirt')
      assert.equal(damage(), allowed ? 1 : 0)
      use(positive, 1)
      await fence()
      assert.equal(damage(), allowed ? 1 : 0, 'repeat on a finished path wore the shovel')
      server.proc.stdin.write(`setblock ${cap.x} ${cap.y} ${cap.z} minecraft:air\n`)
      await wait(() => name(cap) === 'air', 'covered-soil fixture cap did not clear')
      use(covered, 5)
      await fence()
      assert.equal(name(covered), allowed ? (state.legacy ? 'grass_path' : 'dirt_path') : 'dirt')
      assert.equal(damage(), allowed ? 2 : 0, 'same face did not wear exactly once when exposed')
      assertFurnaceGround()
      console.log(`PASS ${state.version}: numbered Survival shovel recipe, exact path wear and bottom-face/repeat/cover controls (${server.label}).`)
      return
    }
    if (testFurnace) {
      if (testFurnaceSolidFuelCraft) {
        const ingredient = testFurnaceKelpBlock ? 'dried_kelp' : 'coal'
        const fuel = testFurnaceKelpBlock ? 'dried_kelp_block' : 'coal_block'
        const fuelDuration = testFurnaceKelpBlock ? 4000 : 16000
        const packed = `${fuel}:1`
        const spare = `${ingredient}:1`
        const station = new Vec3(table.x + 1, table.y, table.z)
        const mode = async value => {
          state.bot.chat('/gamemode ' + value)
          await wait(() => state.bot.game.gameMode === value, 'fixture mode change missing: ' + value)
        }
        await mode('creative')
        state.bot._client.write('block_dig', { status: 0, location: station, face: 1, sequence: ++state.action })
        await wait(() => state.bot.blockAt(station)?.name === 'air', 'adjacent workstation was not cleared')
        const Item = prismarineItem(state.bot.registry)
        const crafted = new Item(state.bot.registry.itemsByName.crafting_table.id, 1)
        state.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(crafted) })
        state.bot._client.write('held_item_slot', { slotId: 6 })
        interact(station.offset(0, -1, 0))
        await wait(() => state.bot.blockAt(station)?.name === 'crafting_table', 'adjacent native workbench missing')
        state.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(null) })
        await wait(() => itemName(state.slots[42]) === null, 'creative setup did not clear its fixture item')
        await mode('survival')
        await receiveFurnaceMaterial(ingredient, 10, 37, true)
        state.bot._client.write('held_item_slot', { slotId: 6 })
        let live = await open(station, false)
        live = await action(live, 38, 0, 0)
        for (const cell of [1, 2, 3, 4, 5, 6, 7, 8, 9]) live = await action(live, cell, 0, 1)
        live = await action(live, 38, 0, 0)
        assert.equal(itemName(live.items[0]), packed, fuel + ': exact 3×3 recipe did not produce a preview')
        live = await action(live, 0, 1, 0)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'beef:2', 37: spare, 44: packed })
        console.log(`CONTROL ${state.version}: prepared one trusted ${fuel} and kept one spare ${ingredient}.`)
        live = await open()
        live = await action(live, 30, 1, 0)
        const first = state.packets.length
        let started = performance.now()
        live = await action(live, 38, 1, 0)
        assert.equal(itemName(live.items[1]), packed, fuel + ': prepared block did not route to fuel')
        const id = live.windowId
        await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === id && p.property === 1 && p.value === fuelDuration), fuel + ': incorrect native burn duration')
        const awaitOutput = async baseline => {
          const snapshot = () => state.packets.slice(baseline).find(p => p.name === 'window_items' &&
            p.windowId === id && itemName(p.items[2]) === 'cooked_beef:1')
          await wait(snapshot, 'paid block did not produce expected cooked beef')
          assert.ok(performance.now() - started > 9000, 'fuel block accelerated cook time')
          return snapshot()
        }
        live = await awaitOutput(first)
        assert.equal(itemName(live.items[1]), null)
        assert.equal(itemName(live.items[31]), spare)
        await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === id && p.property === 0 && p.value === fuelDuration - 200), 'first result retained incorrect paid heat')
        live = await action(live, 2, 1, 0)
        const second = state.packets.length
        started = performance.now()
        live = await action(live, 30, 1, 0)
        assert.equal(itemName(live.items[1]), null)
        live = await awaitOutput(second)
        live = await action(live, 2, 1, 0)
        await close(live)
        assert.deepEqual(liveState(), { 37: spare, 44: 'cooked_beef:2' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: ${fuel} crafted in game buys ${fuelDuration} heat ticks once; two real furnace portions conserve the spare ingredient.`)
        return
      }
      if (testFurnaceTableFuel) {
        await receiveFurnaceMaterial('oak_planks', 4, 37, true)
        const inventory = { 36: 'beef:2' }
        await perform(37, {}, true, { ...inventory, cursor: 'oak_planks:4' }, 'lift backed fuel ingredients')
        for (let slot = 1; slot <= 4; slot++) {
          const expected = Object.fromEntries(Array.from({ length: slot }, (_, i) => [i + 1, 'oak_planks:1']))
          expected[36] = 'beef:2'
          if (slot < 4) expected.cursor = `oak_planks:${4 - slot}`
          else expected[0] = 'crafting_table:1'
          if (slot === 1) expected[0] = 'oak_button:1'
          if (slot === 2) expected[0] = 'oak_pressure_plate:1'
          await perform(slot, { mouseButton: 1 }, true, expected, 'stage fuel ingredient')
        }
        await perform(0, {}, true, { ...inventory, cursor: 'crafting_table:1' }, 'craft exactly one backed table')
        await perform(37, {}, true, { ...inventory, 37: 'crafting_table:1' }, 'store the fuel')
      } else if (testFurnaceLogFuel || modernFurnacePlank) {
        await receiveFurnaceMaterial(fixtureWoodFuel, 4, 37, true)
      } else if (testFurnaceWoodenPlanks) {
        await receiveFurnaceMaterial(fixtureLog, 1, 37, true)
        const beef = itemName(state.slots[36])
        await perform(37, {}, true, { 36: beef, cursor: `${fixtureLog}:1` }, 'lift trusted log')
        await perform(1, {}, true, { 0: `${fixturePlanks}:4`, 1: `${fixtureLog}:1`, 36: beef },
          'show real crafting preview')
        await perform(0, {}, true, { 36: beef, cursor: `${fixturePlanks}:4` }, 'craft ordinary planks')
        await perform(37, {}, true, { 36: beef, 37: `${fixturePlanks}:4` }, 'store crafted fuel')
      } else {
        await receiveFurnaceMaterial(testFurnaceCharcoal ? 'charcoal' : 'coal', 2, 37, true)
      }
      if (testFurnaceStaleTerrain) {
        let live = await open()
        let first = state.packets.length
        live = await action(live, 30, 1, 0)
        live = await action(live, 31, 1, 0)
        const done = () => state.packets.slice(first).find(p => p.name === 'window_items'
          && p.windowId === live.windowId && itemName(p.items[2]) === 'cooked_beef:1')
        await wait(done, 'the first cook did not establish paid heat')
        live = await action(done(), 2, 1, 0)
        first = state.packets.length
        live = await action(live, 30, 1, 0)
        const window = live.windowId
        await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar'
          && p.windowId === window && p.property === 2 && p.value >= 10),
        'second cook did not start without fueling again')

        const edit = new Vec3(table.x + 1, 4, table.z + 1)
        assert.equal(edit.x >> 4, table.x >> 4)
        assert.equal(edit.z >> 4, table.z >> 4)
        assert.equal(state.bot.blockAt(edit)?.name, 'air')
        first = state.packets.length
        state.bot.chat(`/setblock ${edit.x} ${edit.y} ${edit.z} minecraft:stone`)
        await wait(() => state.bot.blockAt(edit)?.name === 'stone' && since(first, 'close_window', window)
          && since(first, 'window_items', 0), 'real same-chunk edit did not close and reconcile the stale menu')
        assert.deepEqual(liveState(), { 36: 'beef:1', 37: 'coal:1', 44: 'cooked_beef:1' })
        first = state.packets.length
        live = await open()
        await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar'
          && p.windowId === live.windowId && p.property === 0 && p.value === 0), 'stale heat survived reopen')
        assert.equal(itemName(live.items[0]), null)
        assert.equal(itemName(live.items[1]), null)
        assert.equal(itemName(live.items[2]), null)
        await close(live)
        assertFurnaceGround()
        console.log(`PASS ${state.version}: an authoritative chunk edit fence-closes a paid furnace and does not debit its pending cook or retain stale heat.`)
        return
      }
      if (testFurnaceRetainNeighbors) {
        const a = new Vec3(table.x, table.y, table.z)
        const b = a.offset(1, 0, 0)
        const cold = a.offset(0, 0, 1)
        assert.equal(a.x >> 4, b.x >> 4)
        assert.equal(a.z >> 4, cold.z >> 4)
        const cookAndClose = async pos => {
          let live = await open(pos)
          const first = state.packets.length
          live = await action(live, 30, 1, 0)
          live = await action(live, 31, 1, 0)
          const done = () => state.packets.slice(first).find(p => p.name === 'window_items'
            && p.windowId === live.windowId && itemName(p.items[2]) === 'cooked_beef:1')
          await wait(done, 'the independent furnace did not pay for one full cook')
          live = await action(done(), 2, 1, 0)
          await close(live)
        }
        await cookAndClose(a)
        await cookAndClose(b)
        const readHeat = async pos => {
          const first = state.packets.length
          const live = await open(pos)
          const value = () => state.packets.slice(first).find(p => p.name === 'craft_progress_bar'
            && p.windowId === live.windowId && p.property === 0)
          await wait(value, 'reopened furnace heat property missing')
          assert.equal(itemName(live.items[0]), null)
          assert.equal(itemName(live.items[1]), null)
          assert.equal(itemName(live.items[2]), null)
          await close(live)
          return value().value
        }
        assert.equal(await readHeat(cold), 0, 'paid heat must never migrate to a new position')
        const older = await readHeat(a)
        const newer = await readHeat(b)
        assert.ok(older > 0 && newer > older + 50 && newer < 1400,
          `neighboring retained deadlines must be independent: ${older}, ${newer}`)
        assert.deepEqual(liveState(), { 44: 'cooked_beef:2' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: two adjacent furnaces retain independent paid heat; a third stays cold.`)
        return
      }
      const stage = async () => {
        let view = await open()
        const returnBeef = count(view.items[30]) > 1
        const returnCoal = count(view.items[31]) > 1
        view = await action(view, 30, 0, 0)
        view = await action(view, 1, 0, 1, false)
        view = await action(view, 0, 0, 1)
        if (returnBeef) view = await action(view, 30, 0, 0)
        view = await action(view, 31, 0, 0)
        view = await action(view, 1, 0, 1)
        if (returnCoal) view = await action(view, 31, 0, 0)
        await verifyCursor(view, null)
        assert.equal(itemName(view.items[0]), 'beef:1')
        assert.equal(itemName(view.items[1]), 'coal:1')
        assert.equal(itemName(view.items[2]), null)
        return view
      }
      const progressSeen = (view, atLeast) => state.packets.some(p => p.name === 'craft_progress_bar' &&
        p.windowId === view.windowId && p.property === 2 && p.value >= atLeast)
      if (testFurnaceHotbar) {
        state.bot.chat('/give @s minecraft:dirt 1')
        await wait(() => itemName(state.slots[38]) === 'dirt:1', 'wrong-fuel fixture missing')
        let live = await open()
        live = await action(live, 0, 2, 1, false)
        live = await action(live, 1, 2, 2, false)
        live = await action(live, 0, 2, 40, false)
        live = await action(live, 30, 0, 0)
        await verifyCursor(live, 'beef:2')
        live = await action(live, 1, 2, 1, false)
        await verifyCursor(live, 'beef:2')
        live = await action(live, 30, 0, 0)
        live = await action(live, 0, 2, 0)
        live = await action(live, 0, 2, 8, false)
        if (testFurnaceHotbarReturn) {
          live = await action(live, 1, 2, 1)
          const starting = state.packets.length
          const id = live.windowId
          await wait(() => state.packets.slice(starting).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 2 && p.value >= 20), 'numbered input did not start cooking')
          live = await action(live, 1, 2, 1, false)
          assert.equal(itemName(live.items[31]), 'coal:1', 'occupied fuel home must still refuse')
          const cancel = state.packets.length
          live = await action(live, 0, 2, 0)
          assert.equal(itemName(live.items[0]), null)
          assert.equal(itemName(live.items[30]), 'beef:2')
          await verifyCursor(live, null)
          await wait(() => state.packets.slice(cancel).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 2 && p.value === 0), 'numbered return did not reset progress')
          await close(live)
          assert.deepEqual(liveState(), { 36: 'beef:2', 37: 'coal:2', 38: 'dirt:1' })
          live = await open()
          live = await action(live, 0, 2, 0)
        }
        assert.equal(itemName(live.items[0]), 'beef:2')
        assert.equal(itemName(live.items[30]), null)
        assert.equal(itemName(live.items[32]), 'dirt:1')
        const id = live.windowId
        const first = state.packets.length
        const started = performance.now()
        live = await action(live, 1, 2, 1)
        assert.equal(itemName(live.items[1]), 'coal:1')
        assert.equal(itemName(live.items[31]), 'coal:1')
        await verifyCursor(live, null)
        const done = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
          p.windowId === id && itemName(p.items[2]) === 'cooked_beef:1')
        await wait(done, 'hotbar-staged furnace did not cook')
        assert.ok(performance.now() - started > 9000, 'hotbar-staged cook completed early')
        live = await action(done(), 2, 2, 1, false)
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[2]), 'cooked_beef:1')
        if (testFurnaceOutputHotbar) {
          live = await action(live, 2, 2, 40, false)
          live = await action(live, 2, 2, 3)
          await verifyCursor(live, null)
          assert.equal(itemName(live.items[2]), null)
          assert.equal(itemName(live.items[33]), 'cooked_beef:1')
          assert.equal(itemName(live.items[38]), null)
          live = await action(live, 2, 2, 3, false)
          assert.equal(itemName(live.items[33]), 'cooked_beef:1')
        }
        if (testFurnaceOutputHotbar) {
          const closing = state.packets.length
          state.bot.chat('/give @s minecraft:stone 1')
          await wait(() => since(closing, 'close_window', live.windowId) &&
            since(closing, 'window_items', 0) && itemName(state.slots[40]) === 'stone:1',
          'external edit did not cancel the next cook and reconcile authoritative inventory')
        } else {
          await close(live)
        }
        assert.equal(itemName(state.slots[36]), 'beef:1')
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[38]), 'dirt:1')
        assert.equal(itemName(state.slots[44]), testFurnaceOutputHotbar ? null : 'cooked_beef:1')
        assert.equal(itemName(state.slots[39]), testFurnaceOutputHotbar ? 'cooked_beef:1' : null)
        assertFurnaceGround()
        console.log(`PASS ${state.version}: exact hotbar keys stage matching items, unsafe swaps refuse, and one cook preserves remaining inventory; direct output hotbar=${testFurnaceOutputHotbar}.`)
        return
      }
      if (testFurnaceCharcoalRecipe) {
        await receiveFurnaceMaterial('beef', 2, 38, true)
        const waitOutput = async (window, first, item) => {
          const snapshot = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
            p.windowId === window.windowId && itemName(p.items[2]) === item)
          await wait(snapshot, 'did not receive expected ' + item)
          return snapshot()
        }
        let live = await open()
        live = await action(live, 30, 1, 0)
        assert.equal(itemName(live.items[0]), `${fixtureCharcoalLog}:1`)
        let first = state.packets.length
        let started = performance.now()
        live = await action(live, 31, 1, 0)
        live = await waitOutput(live, first, 'charcoal:1')
        assert.ok(performance.now() - started > 9000, 'charcoal produced early')
        live = await action(live, 2, 0, 0)
        await verifyCursor(live, 'charcoal:1')
        assert.equal(itemName(live.items[38]), null, 'cursor charcoal also exposed in backpack')
        await close(live)
        assert.equal(itemName(state.slots[36]), `${fixtureCharcoalLog}:1`)
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[38]), 'beef:2')
        assert.equal(itemName(state.slots[44]), 'charcoal:1')

        if (testFurnaceRetainHeat) await sleep(350)
        const reopened = state.packets.length
        live = await open()
        await verifyCursor(live, null)
        const id = live.windowId
        await wait(() => state.packets.slice(reopened).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === id && p.property === 0 &&
          (testFurnaceRetainHeat ? p.value > 1000 && p.value < 1400 : p.value === 0)),
        'reopened furnace heat did not decay to the expected budget')
        first = state.packets.length
        started = performance.now()
        live = await action(live, 32, 1, 0)
        if (!testFurnaceRetainHeat) {
          live = await action(live, 38, 1, 0)
          assert.equal(itemName(live.items[1]), 'charcoal:1')
        } else {
          assert.equal(itemName(live.items[1]), null)
          assert.equal(itemName(live.items[38]), 'charcoal:1')
        }
        assert.equal(itemName(live.items[31]), 'coal:1')
        live = await waitOutput(live, first, 'cooked_beef:1')
        assert.ok(performance.now() - started > 9000, 'charcoal-funded cook completed early')
        if (!testFurnaceRetainHeat) {
          await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 0 && p.value === 1400), 'smelted charcoal did not pay full heat')
        }
        await close(live)
        assert.equal(itemName(state.slots[36]), `${fixtureCharcoalLog}:1`)
        assert.equal(itemName(state.slots[37]), 'coal:1', 'fresh cook spent the spare coal')
        assert.equal(itemName(state.slots[38]), 'beef:1')
        if (testFurnaceRetainHeat) {
          assert.equal(itemName(state.slots[44]), 'charcoal:1')
          assert.equal(itemName(state.slots[43]), 'cooked_beef:1')
          const pos = new Vec3(table.x, table.y, table.z)
          const mode = async value => {
            state.bot.chat('/gamemode ' + value)
            await wait(() => state.bot.game.gameMode === value, 'game mode acknowledgement missing: ' + value)
          }
          // Prove mode changes alone do not destroy this saved paid heat.
          await mode('creative')
          await mode('survival')
          const beforeReplacement = state.packets.length
          live = await open()
          await wait(() => state.packets.slice(beforeReplacement).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === live.windowId && p.property === 0 && p.value > 0),
          'game mode switch unexpectedly discarded saved heat')
          await close(live)
          await mode('creative')
          assert.equal(itemName(state.slots[42]), null, 'reserved creative hotbar slot is occupied')
          state.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++state.action })
          await wait(() => state.bot.blockAt(pos)?.name === 'air', 'creative break did not remove the furnace')

          const Item = prismarineItem(state.bot.registry)
          const block = new Item(state.bot.registry.itemsByName.furnace.id, 1)
          state.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(block) })
          state.bot._client.write('held_item_slot', { slotId: 6 })
          state.bot._client.write('block_place', {
            location: pos.offset(0, -1, 0), direction: 1, hand: 0, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
            insideBlock: false, worldBorderHit: false, sequence: ++state.action
          })
          await wait(() => state.bot.blockAt(pos)?.name === 'furnace', 'creative place did not replace the exact furnace')
          state.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(null) })
          state.bot._client.write('held_item_slot', { slotId: 0 })
          await mode('survival')
          const after = state.packets.length
          live = await open()
          await wait(() => state.packets.slice(after).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === live.windowId && p.property === 0 && p.value === 0), 'replacement inherited old heat')
          assert.equal(itemName(live.items[0]), null)
          assert.equal(itemName(live.items[1]), null)
          assert.equal(itemName(live.items[36]), null, 'temporary creative slot was not cleared')
          await close(live)
          console.log(`PASS ${state.version}: paid heat cools while closed, funds a cook without fuel, and block replacement invalidates it.`)
        } else {
          assert.equal(itemName(state.slots[44]), 'cooked_beef:1')
          console.log(`PASS ${state.version}: oak log produces canonical charcoal; cursor close reconciles it once, and it fuels the next fresh window.`)
        }
        assertFurnaceGround()
        return
      }
      if (testFurnacePickupHeat || testFurnaceFuelClock || testFurnaceActivePickup) {
        let live = await open()
        live = await action(live, 30, 1, 0)
        live = await action(live, 31, 1, 0)
        const id = live.windowId
        const waitOutput = async sincePacket => {
          const result = () => state.packets.slice(sincePacket).find(p => p.name === 'window_items' &&
            p.windowId === id && itemName(p.items[2]) === 'cooked_beef:1')
          await wait(result, 'paid heat did not produce the expected native output')
          return result()
        }
        live = await waitOutput(0)
        live = await action(live, 2, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        assert.equal(itemName(live.items[1]), null)
        assert.equal(itemName(live.items[2]), null)
        assert.equal(itemName(live.items[30]), 'beef:1')
        assert.equal(itemName(live.items[31]), 'coal:1')
        if (testFurnaceActivePickup) {
          const secondCook = state.packets.length
          live = await action(live, 30, 1, 0)
          const progress = from => state.packets.slice(from).filter(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 2)
          await wait(() => progress(secondCook).some(p => p.value >= 8), 'paid second cook did not start')
          const before = state.packets.length
          const drops = state.drops.length
          state.bot.chat('/morecore test-item stone 1')
          const dropped = () => state.drops.slice(drops).find(p => p.x === x + 4 && p.y === 4.125 && p.z === 5.5)
          await wait(dropped, 'unrelated pickup did not spawn at the expected point')
          furnaceFixtureIds.add(dropped().entityId)
          positionPacket(state, [x + 4, 4, 5.5])
          await wait(() => state.removals.includes(dropped().entityId), 'ordinary stone was not collected')
          const refreshed = () => since(before, 'window_items', id)
          await wait(() => refreshed() || since(before, 'close_window', id), 'no furnace reaction to active pickup')
          assert.equal(since(before, 'close_window', id), undefined, 'unrelated pickup closed an already-paid active cook')
          live = refreshed()
          assert.equal(itemName(live.items[0]), 'beef:1')
          assert.equal(itemName(live.items[1]), null)
          assert.equal(itemName(live.items[32]), 'stone:1')
          await wait(() => progress(before).some(p => p.value > 8), 'active paid cook did not retain native progress')
          assert.ok(progress(before).every(p => p.value >= 8), 'active pickup reset native progress')
          live = await waitOutput(secondCook)
          live = await action(live, 2, 1, 0)
          await close(live)
          assert.deepEqual(liveState(), { 37: 'coal:1', 38: 'stone:1', 44: 'cooked_beef:2' })
          assertFurnaceGround()
          console.log(`PASS ${state.version}: unrelated pickup preserves paid furnace progress and both exact products.`)
          return
        }
        if (testFurnaceFuelClock) {
          const secondCook = state.packets.length
          live = await action(live, 30, 1, 0)
          const progress = from => state.packets.slice(from).filter(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 2)
          await wait(() => progress(secondCook).some(p => p.value >= 8), 'paid second cook did not start')
          const fuelMove = state.packets.length
          live = await action(live, 31, 1, 0)
          assert.equal(itemName(live.items[1]), 'coal:1')
          live = await action(live, 1, 1, 0)
          assert.equal(itemName(live.items[1]), null)
          assert.equal(itemName(live.items[31]), 'coal:1')
          await wait(() => progress(fuelMove).length > 0, 'paid cook progress did not advance after fuel edit')
          assert.ok(progress(fuelMove).every(p => p.value >= 8), 'moving spare fuel reset the already-paid cook')
          live = await waitOutput(secondCook)
          live = await action(live, 2, 1, 0)
          await close(live)
          assert.deepEqual(liveState(), { 37: 'coal:1', 44: 'cooked_beef:2' })
          assertFurnaceGround()
          console.log(`PASS ${state.version}: staged and removed spare coal while real paid progress continued; two exact results, one net coal spent.`)
          return
        }
        const before = state.packets.length
        const drops = state.drops.length
        state.bot.chat('/morecore test-item stone 1')
        const dropped = () => state.drops.slice(drops).find(p => p.x === x + 4 && p.y === 4.125 && p.z === 5.5)
        await wait(dropped, 'stone pickup fixture did not spawn at its expected point')
        const item = dropped()
        furnaceFixtureIds.add(item.entityId)
        positionPacket(state, [x + 4, 4, 5.5])
        await wait(() => state.removals.includes(item.entityId), 'ordinary stone was not collected')
        const refreshed = () => since(before, 'window_items', id)
        await wait(() => refreshed() || since(before, 'close_window', id), 'no furnace update after pickup')
        assert.equal(since(before, 'close_window', id), undefined, 'ordinary pickup closed the idle paid furnace')
        live = refreshed()
        assert.equal(itemName(live.items[32]), 'stone:1')
        const second = state.packets.length
        live = await action(live, 30, 1, 0)
        assert.equal(itemName(live.items[1]), null)
        live = await waitOutput(second)
        live = await action(live, 2, 1, 0)
        await close(live)
        assert.deepEqual(liveState(), { 37: 'coal:1', 38: 'stone:1', 44: 'cooked_beef:2' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: ordinary pickup refreshed the same idle furnace and paid heat cooked a second portion without more fuel.`)
        return
      }
      if (testFurnaceCursorClock) {
        let live = await open()
        live = await action(live, 30, 1, 0)
        live = await action(live, 31, 1, 0)
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), 'coal:1')
        assert.equal(itemName(live.items[31]), 'coal:1')
        const id = live.windowId
        const hasProgress = (after, match) => state.packets.slice(after).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === id && p.property === 2 && match(p.value))
        await wait(() => hasProgress(0, value => value >= 20), 'initial furnace clock did not advance')
        const lifted = state.packets.length
        live = await action(live, 31, 0, 0)
        await verifyCursor(live, 'coal:1')
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), 'coal:1')
        assert.equal(itemName(live.items[31]), null)
        await wait(() => hasProgress(lifted, value => value >= 21 || value === 0),
          'furnace clock did not report progress after a backpack-only click')
        assert.ok(!hasProgress(lifted, value => value === 0), 'unrelated cursor click reset the furnace clock')
        await wait(() => hasProgress(lifted, value => value === 200), 'furnace clock did not reach its ready boundary')
        assert.equal(state.packets.slice(lifted).filter(p => p.name === 'window_items' && p.windowId === id)
          .some(p => itemName(p.items[2]) !== null), false, 'result committed while cursor had a reservation')
        const restored = state.packets.length
        live = await action(live, 31, 0, 0)
        const result = () => state.packets.slice(restored).find(p => p.name === 'window_items' &&
          p.windowId === id && itemName(p.items[2]) === 'cooked_beef:1')
        await wait(result, 'ready cook did not commit when exact spare coal was returned')
        assert.ok(!hasProgress(restored, value => value > 0 && value < 200), 'ready cook restarted after cursor restitution')
        live = await action(result(), 2, 1, 0)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'beef:1', 37: 'coal:1', 44: 'cooked_beef:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: backed furnace retains exact progress across cursor-only actions without spending early.`)
        return
      }
      if (testFurnaceStack) {
        const cooked = animalMeal?.[0] ?? (testFurnacePotato ? 'baked_potato' : testFurnaceKelp ? 'dried_kelp' : testFurnaceSalmon ? 'cooked_salmon' : testFurnaceCod ? 'cooked_cod' : testFurnacePork ? 'cooked_porkchop' : 'cooked_beef')
        let live = await open()
        if (testFurnaceRightSplit) {
          live = await action(live, 30, 0, 1)
          await verifyCursor(live, `${input}:2`)
          assert.equal(itemName(live.items[30]), `${input}:1`)
          live = await action(live, 33, 0, 1, false)
          live = await action(live, 30, 0, 1)
          await verifyCursor(live, `${input}:1`)
          assert.equal(itemName(live.items[30]), `${input}:2`)
          live = await action(live, 0, 0, 1)
          await verifyCursor(live, null)
          assert.equal(itemName(live.items[0]), `${input}:1`)
        }
        if (testFurnaceInputSplitClock && server.label === 'opt-in') {
          const id = live.windowId
          live = await action(live, 30, 1, 0)
          live = await action(live, 31, 1, 0)
          const progress = (after, match) => state.packets.slice(after).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 2 && match(p.value))
          await wait(() => progress(0, value => value >= 20), 'initial furnace clock did not advance')
          const after = state.packets.length
          live = await action(live, 0, 0, 1)
          await verifyCursor(live, `${input}:2`)
          assert.equal(itemName(live.items[0]), `${input}:1`)
          await wait(() => progress(after, value => value === 200), 'split cook did not retain its clock')
          assert.ok(!progress(after, value => value < 20), 'split reset exact input progress')
          const output = start => state.packets.slice(start).find(p => p.name === 'window_items' &&
            p.windowId === id && itemName(p.items[2]) === `${cooked}:1`)
          assert.equal(output(after), undefined, 'held ingredients must block payment')
          const returned = state.packets.length
          live = await action(live, 30, 0, 0)
          await wait(() => output(returned), 'returning the exact cursor did not allow payment')
          assert.ok(!progress(returned, value => value > 0 && value < 200), 'return restarted an already complete cook')
          live = await action(output(returned), 2, 1, 0)
          await close(live)
          assert.deepEqual(liveState(), { 36: `${input}:2`, 37: 'coal:1', 44: `${cooked}:1` })
          assertFurnaceGround()
          console.log(`PASS ${state.version}: partial input split keeps progress, with payment deferred until exact cursor return.`)
          return
        }
        if (testFurnaceShiftTopUpClock && server.label === 'opt-in') {
          const id = live.windowId
          live = await action(live, 31, 1, 0)
          const progress = (after, match) => state.packets.slice(after).some(p => p.name === 'craft_progress_bar' &&
            p.windowId === id && p.property === 2 && match(p.value))
          await wait(() => progress(0, value => value >= 20), 'initial furnace clock did not advance')
          const after = state.packets.length
          live = await action(live, 30, 1, 0)
          assert.equal(itemName(live.items[0]), `${input}:3`)
          await wait(() => progress(after, value => value >= 25), 'topped-up clock did not advance')
          assert.ok(!progress(after, value => value < 20), 'exact backed top-up reset cook progress')
          const cookedSnapshot = () => state.packets.slice(after).find(p => p.name === 'window_items' &&
            p.windowId === id && itemName(p.items[0]) === `${input}:2` && itemName(p.items[2]) === `${cooked}:1`)
          await wait(cookedSnapshot, 'top-up did not produce exactly one cooked item')
          live = await action(cookedSnapshot(), 2, 1, 0)
          await close(live)
          assert.deepEqual(liveState(), { 36: `${input}:2`, 37: 'coal:1', 44: `${cooked}:1` })
          assertFurnaceGround()
          console.log(`PASS ${state.version}: Shift top-up retained active progress and paid for one cooked portion.`)
          return
        }
        if (testFurnaceShiftWhole) {
          const canTopUp = !testFurnaceShiftTopUp || server.label !== 'shift-stack-off'
          live = await action(live, 30, 1, 0, canTopUp)
          if (server.label === 'shift-stack-off') {
            assert.equal(itemName(live.items[0]), `${input}:1`)
            assert.equal(itemName(live.items[30]), `${input}:2`)
            await close(live)
            assert.equal(itemName(state.slots[36]), `${input}:3`)
            assert.equal(itemName(state.slots[37]), 'coal:2')
            assertFurnaceGround()
            console.log(`PASS ${state.version}: existing furnace Shift input stays singleton without its own flag.`)
            return
          }
          assert.equal(itemName(live.items[0]), `${input}:3`, 'Shift did not reserve the exact full input stack')
          live = await action(live, 30, 1, 0, false)
        } else {
          live = await action(live, 30, 0, 0)
          live = await action(live, 0, 0, 0)
        }
        assert.equal(itemName(live.items[0]), `${input}:3`)
        assert.equal(itemName(live.items[30]), null)
        live = await action(live, 0, 0, 1)
        await verifyCursor(live, `${input}:2`)
        assert.equal(itemName(live.items[0]), `${input}:1`)
        live = await action(live, 0, 0, 0)
        await verifyCursor(live, null)
        assert.equal(itemName(live.items[0]), `${input}:3`)

        const id = live.windowId
        const waitPortion = async (after, remaining) => {
          const snapshot = () => state.packets.slice(after).find(p => p.name === 'window_items' &&
            p.windowId === id && itemName(p.items[0]) === input + ':' + remaining &&
            itemName(p.items[2]) === `${cooked}:1`)
          await wait(snapshot, 'stack did not yield expected portion')
          return snapshot()
        }
        let first = state.packets.length
        let started = performance.now()
        live = await action(live, 31, 1, 0)
        assert.equal(itemName(live.items[1]), 'coal:1')
        live = await waitPortion(first, 2)
        assert.ok(performance.now() - started > 9000, 'first cook completed early')
        first = state.packets.length
        started = performance.now()
        live = await action(live, 2, 1, 0)
        assert.equal(itemName(live.items[0]), `${input}:2`)
        assert.equal(itemName(live.items[1]), null)
        live = await waitPortion(first, 1)
        assert.ok(performance.now() - started > 9000, 'second cook completed early')
        if (testFurnaceMeal) {
          // Cross B152 result escrow, B153 split/remerge and B154 consumption:
          // claim the second cooked piece into digit 4, not its backing digit 9.
          live = await action(live, 2, 2, 3)
          await verifyCursor(live, null)
          assert.equal(itemName(live.items[2]), null)
          assert.equal(itemName(live.items[33]), `${cooked}:1`)
          assert.equal(itemName(live.items[38]), `${cooked}:1`)
        }
        await close(live)
        assert.equal(itemName(state.slots[36]), `${input}:1`)
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[44]), `${cooked}:${testFurnaceMeal ? 1 : 2}`)
        assert.equal(itemName(state.slots[39]), testFurnaceMeal ? `${cooked}:1` : null)
        live = await open()
        assert.equal(itemName(live.items[0]), null)
        assert.equal(itemName(live.items[2]), null)
        assert.equal(itemName(live.items[30]), `${input}:1`)
        assert.equal(itemName(live.items[38]), `${cooked}:${testFurnaceMeal ? 1 : 2}`)
        assert.equal(itemName(live.items[33]), testFurnaceMeal ? `${cooked}:1` : null)
        await close(live)
        if (testFurnaceMeal) {
          const health = []
          state.bot._client.on('update_health', packet => health.push(packet))
          state.bot.chat('/morecore test-vitals exhaust 20')
          await wait(() => health.some(p => p.health === 20 && p.food === 20 && p.foodSaturation === 0),
            'could not exhaust the initial saturation')
          if (animalMeal) {
            state.bot.chat('/morecore test-vitals exhaust 20')
            await wait(() => health.some(p => p.health === 20 && p.food === 15 && p.foodSaturation === 0),
              'exact animal meal fixture did not reach 15 hunger')
          }
          state.bot.chat('/morecore test-vitals exhaust 4')
          await wait(() => health.some(p => p.health === 20 && p.food === (animalMeal ? 14 : 19) && p.foodSaturation === 0),
            'could not test genuinely hungry consumption')
          const expectedFood = animalMeal?.[1] ?? 20
          const expectedSaturation = animalMeal?.[2] ?? (testFurnaceKelp ? 0.6 : testFurnaceSalmon ? 9.6 : testFurnaceCod ? 6 : 12.8)
          state.bot._client.write('held_item_slot', { slotId: 3 })
          const eatStart = performance.now()
          const firstHealth = health.length
          state.bot._client.write('use_item', {
            hand: 0, sequence: ++state.action, rotation: { x: 0, y: 0 }
          })
          if (testFurnaceKelp) {
            await sleep(400)
            assert.equal(itemName(state.slots[39]), 'dried_kelp:1', 'dried kelp vanished before its short eating timer')
            assert.equal(health.length, firstHealth)
          }
          await wait(() => itemName(state.slots[39]) === null &&
            health.some(p => p.food === expectedFood && Math.abs(p.foodSaturation - expectedSaturation) < 0.00001),
          'furnace output was not a trusted edible ' + cooked)
          assert.ok(performance.now() - eatStart > (testFurnaceKelp ? 650 : 1350), 'cooked food resolved too early')
          await sleep(250)
          assert.deepEqual(health.slice(firstHealth).map(p => [p.health, p.food]), [[20, expectedFood]])
          assert.equal(itemName(state.slots[36]), `${input}:1`)
          assert.equal(itemName(state.slots[37]), 'coal:1')
          assert.equal(itemName(state.slots[39]), null)
          assert.equal(itemName(state.slots[44]), `${cooked}:1`)
          console.log(`PASS ${state.version}: smelted ${cooked} was eaten once, restoring vanilla hunger and saturation with exact remaining stock.`)
        }
        assertFurnaceGround()
        console.log(`PASS ${state.version}: backed stacked ${input} cooks twice from one coal without restaging, unspent input and reserved result reconcile exactly on close; right split=${testFurnaceRightSplit}.`)
        return
      }
      if (testFurnaceWoodenPlanks || testFurnaceLogFuel || testFurnaceTableFuel) {
        await receiveFurnaceMaterial('granite', 1, 38, true)
        let live = await open()
        if (testFurnaceTableFuel) assert.equal(itemName(live.items[31]), 'crafting_table:1')
        live = await action(live, 32, 1, 0, false)
        assert.equal(itemName(live.items[1]), null, 'granite became fuel')
        live = await action(live, 30, 1, 0)
        const first = state.packets.length
        const firstStarted = performance.now()
        if (testFurnaceLogFuel) {
          // A log is both an ingredient and a fuel. Target the fuel cell explicitly.
          live = await action(live, 31, 0, 0)
          live = await action(live, 1, 0, 1)
          live = await action(live, 31, 0, 0)
        } else live = await action(live, 31, 1, 0)
        assert.equal(itemName(live.items[1]), `${fixtureWoodFuel}:1`)
        const id = live.windowId
        const sinceFirst = predicate => state.packets.slice(first).find(p => p.windowId === id && predicate(p))
        const tracked = (property, value) => sinceFirst(p =>
          p.name === 'craft_progress_bar' && p.property === property && p.value === value)
        await wait(() => tracked(1, 300), 'wrong wood fuel duration')
        const done = () => sinceFirst(p => p.name === 'window_items' && itemName(p.items[2]) === 'cooked_beef:1')
        await wait(done, 'wood-fuel cook did not complete')
        assert.ok(performance.now() - firstStarted > 9000, 'wood-fuel cook completed early')
        await wait(() => tracked(0, 100), 'wood fuel should leave 100 paid heat ticks')
        live = await action(done(), 2, 1, 0)
        const second = state.packets.length
        live = await action(live, 30, 1, 0)
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), null)
        await wait(() => state.packets.slice(second).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === id && p.property === 0 && p.value === 0), 'insufficient heat did not decay to zero')
        assert.ok(!state.packets.slice(second).some(p => p.name === 'window_items' &&
          p.windowId === id && itemName(p.items[2]) !== null), 'insufficient heat cooked a second portion')
        await close(live)
        assert.equal(itemName(state.slots[36]), 'beef:1')
        assert.equal(itemName(state.slots[37]), testFurnaceTableFuel ? null : `${fixtureWoodFuel}:3`)
        assert.equal(itemName(state.slots[38]), 'granite:1')
        assert.equal(itemName(state.slots[44]), 'cooked_beef:1')
        assertFurnaceGround()
        console.log(`PASS ${state.version}: ${fixtureWoodFuel} pay 300 heat ticks, 100 decays without a second portion; wrong fuel refused and exact inventory conserved.`)
        return
      }
      if (testFurnaceCharcoal) {
        await receiveFurnaceMaterial('coal', 1, 38, true)
        state.bot.chat('/give @s minecraft:dirt 1')
        await wait(() => itemName(state.slots[39]) === 'dirt:1', 'non-fuel fixture missing')
        const waitOutput = async (window, first) => {
          const snapshot = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
            p.windowId === window.windowId && itemName(p.items[2]) === 'cooked_beef:1')
          await wait(snapshot, 'charcoal furnace did not cook one portion')
          return snapshot()
        }
        let live = await open()
        await wait(() => state.packets.some(p => p.name === 'craft_progress_bar' &&
          p.windowId === live.windowId && p.property === 1 && p.value === 1600), 'wrong Java fuel duration')
        live = await action(live, 33, 1, 0, false)
        assert.equal(itemName(live.items[1]), null, 'dirt became fuel')
        live = await action(live, 30, 1, 0)
        const first = state.packets.length
        const firstStarted = performance.now()
        live = await action(live, 31, 1, 0)
        live = await action(live, 32, 1, 0, false)
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), 'charcoal:1')
        assert.equal(itemName(live.items[31]), 'charcoal:1')
        assert.equal(itemName(live.items[32]), 'coal:1')
        await verifyCursor(live, null)
        live = await waitOutput(live, first)
        assert.ok(performance.now() - firstStarted > 9000, 'first charcoal cook completed early')
        const paidId = live.windowId
        await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === paidId && p.property === 0 && p.value === 1400), 'charcoal cook did not retain 1400 paid ticks')
        live = await action(live, 2, 1, 0)
        const second = state.packets.length
        const secondStarted = performance.now()
        live = await action(live, 30, 1, 0)
        assert.equal(itemName(live.items[1]), null, 'second portion consumed unstaged fuel')
        live = await waitOutput(live, second)
        assert.ok(performance.now() - secondStarted > 9000, 'paid charcoal cook completed early')
        await close(live)
        assert.equal(itemName(state.slots[36]), null)
        assert.equal(itemName(state.slots[37]), 'charcoal:1')
        assert.equal(itemName(state.slots[38]), 'coal:1')
        assert.equal(itemName(state.slots[39]), 'dirt:1')
        assert.equal(itemName(state.slots[44]), 'cooked_beef:2')
        assertFurnaceGround()
        console.log(`PASS ${state.version}: Shift-routed charcoal burns 1600 ticks, pays for two portions without using separate coal, arbitrary dirt refused.`)
        return
      }

      if (testFurnaceShiftStage) {
        await receiveFurnaceMaterial('cobblestone', 2, 38, true)
        state.bot.chat('/give @s minecraft:dirt 1')
        await wait(() => itemName(state.slots[39]) === 'dirt:1', 'non-recipe fixture did not reach inventory')
        let live = await open()
        live = await action(live, 33, 1, 0, false)
        live = await action(live, 30, 1, 0)
        live = await action(live, 31, 1, 1)
        live = await action(live, 32, 1, 0, false)
        live = await action(live, 31, 1, 0, false)
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), 'coal:1')
        assert.equal(itemName(live.items[30]), 'beef:1')
        assert.equal(itemName(live.items[31]), 'coal:1')
        assert.equal(itemName(live.items[32]), 'cobblestone:2')
        assert.equal(itemName(live.items[33]), 'dirt:1')
        await verifyCursor(live, null)
        await wait(() => progressSeen(live, 20), 'Shift-selected inputs did not start cooking')
        const unstage = state.packets.length
        live = await action(live, 1, 1, 0)
        assert.equal(itemName(live.items[1]), null)
        assert.equal(itemName(live.items[31]), 'coal:2')
        await wait(() => state.packets.slice(unstage).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === live.windowId && p.property === 2 && p.value === 0), 'unsetting fuel did not cancel progress')
        live = await action(live, 31, 1, 0)
        await close(live)
        assert.equal(itemName(state.slots[36]), 'beef:2')
        assert.equal(itemName(state.slots[37]), 'coal:2')
        assert.equal(itemName(state.slots[38]), 'cobblestone:2')

        live = await open()
        live = await action(live, 32, 1, 0)
        live = await action(live, 31, 1, 0)
        const started = performance.now()
        assert.equal(itemName(live.items[0]), 'cobblestone:1')
        assert.equal(itemName(live.items[1]), 'coal:1')
        await wait(() => progressSeen(live, 40), 'second oven did not advance')
        assert.ok(!state.packets.some(p => p.name === 'window_items' && p.windowId === live.windowId &&
          itemName(p.items[2]) !== null), 'Shift staging did not honor cook time')
        const done = () => state.packets.find(p => p.name === 'window_items' && p.windowId === live.windowId &&
          itemName(p.items[2]) === 'stone:1')
        await wait(done, 'Shift-staged inputs did not produce stone')
        assert.ok(performance.now() - started > 9000, '200-tick furnace returned a result too early')
        live = await action(done(), 2, 1, 0)
        live = await action(live, 2, 1, 0, false)
        await close(live)
        assert.equal(itemName(state.slots[36]), 'beef:2')
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[38]), 'cobblestone:1')
        assert.equal(itemName(state.slots[39]), 'dirt:1')
        assert.equal(itemName(state.slots[44]), 'stone:1')
        assertFurnaceGround()
        console.log(`PASS ${state.version}: Shift stages exact input/fuel, refuses occupied or wrong targets, unstaging/close restore, 200 ticks yield one stone.`)
        return
      }

      if (testFurnaceSmoothStone) {
        const awaitOutput = async (window, first, item) => {
          const snapshot = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
            p.windowId === window.windowId && itemName(p.items[2]) === item)
          await wait(snapshot, 'did not receive expected ' + item)
          return snapshot()
        }
        let live = await open()
        live = await action(live, 30, 1, 0)
        let first = state.packets.length
        let started = performance.now()
        live = await action(live, 31, 1, 0)
        live = await awaitOutput(live, first, 'stone:1')
        assert.ok(performance.now() - started > 9000, 'cobblestone completed early')
        live = await action(live, 2, 1, 0)
        assert.equal(itemName(live.items[38]), 'stone:1')
        first = state.packets.length
        started = performance.now()
        live = await action(live, 38, 1, 0)
        assert.equal(itemName(live.items[0]), 'stone:1', 'actual furnace output must be a trusted input')
        assert.equal(itemName(live.items[1]), null)
        live = await awaitOutput(live, first, 'smooth_stone:1')
        assert.ok(performance.now() - started > 9000, 'stone refiring completed early')
        live = await action(live, 2, 1, 0)
        assert.equal(itemName(live.items[38]), 'smooth_stone:1')
        live = await action(live, 38, 1, 0, false)
        assert.equal(itemName(live.items[0]), null, 'smooth stone is not a third recipe')
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:1', 37: 'coal:1', 44: 'smooth_stone:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: genuine furnace stone refires to smooth stone over the same paid coal, with exact inventory and no third recipe.`)
        return
      }

      if (testFurnaceGold || testFurnaceGlazed || testFurnaceStone || testFurnaceGlass || testFurnaceClay || testFurnaceSponge || testFurnaceCactus || testFurnaceNetherrack || testFurnaceSmoothQuartz || testFurnaceIron || testFurnaceCopper) {
        const ironIngredient = { '1.16.5': 'iron_ore', '1.21.4': 'deepslate_iron_ore', '1.21.11': 'raw_iron' }[state.version]
        const goldIngredient = { '1.16.5': 'nether_gold_ore', '1.21.4': 'deepslate_gold_ore', '1.21.11': 'raw_gold' }[state.version]
        const glazeColor = state.version === '1.21.4' ? 'blue' : 'red'
        const ingredient = testFurnaceGold ? goldIngredient : testFurnaceGlazed ? `${glazeColor}_terracotta` : testFurnaceCopper ? 'raw_copper' : testFurnaceIron ? ironIngredient : testFurnaceSmoothQuartz ? 'quartz_block' : testFurnaceNetherrack ? 'netherrack' : testFurnaceCactus ? 'cactus' : testFurnaceSponge ? 'wet_sponge' : testFurnaceClay ? 'clay_ball' : testFurnaceRedSand ? 'red_sand' : testFurnaceGlass ? 'sand' : 'cobblestone'
        const smelted = testFurnaceGold ? 'gold_ingot' : testFurnaceGlazed ? `${glazeColor}_glazed_terracotta` : testFurnaceCopper ? 'copper_ingot' : testFurnaceIron ? 'iron_ingot' : testFurnaceSmoothQuartz ? 'smooth_quartz' : testFurnaceNetherrack ? 'nether_brick' : testFurnaceCactus ? 'green_dye' : testFurnaceSponge ? 'sponge' : testFurnaceClay ? 'brick' : testFurnaceGlass ? 'glass' : 'stone'
        let remainder = testFurnaceSponge || testFurnaceSmoothQuartz ? 0 : testFurnaceClay ? 3 : 1
        if (testFurnaceClay || testFurnaceSponge || testFurnaceSmoothQuartz || testFurnaceCopper) {
          const copperOre = state.version === '1.21.4' ? 'copper_ore' : 'deepslate_copper_ore'
          const minedBlock = testFurnaceCopper ? copperOre : testFurnaceSmoothQuartz ? 'quartz_block' : testFurnaceSponge ? 'wet_sponge' : 'clay'
          let exactStack = `${ingredient}:${remainder + 1}`
          const bot = state.bot
          const mode = async mode => {
            bot.chat('/gamemode ' + mode)
            await wait(() => bot.game.gameMode === mode, 'clay fixture mode missing: ' + mode)
          }
          await teleport(server, state, [x + 2, 4, 5.5])
          const harvestBlock = new Vec3(table.x + 1, 4, table.z + 1)
          assert.equal(bot.blockAt(harvestBlock)?.name, 'air')
          const Item = prismarineItem(bot.registry)
          await mode('creative')
          await bot.creative.setInventorySlot(42, new Item(bot.registry.itemsByName[minedBlock].id, 1))
          bot._client.write('held_item_slot', { slotId: 6 })
          const sneak = value => {
            if (state.legacy) bot._client.write('entity_action', {
              entityId: bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
            })
            else bot._client.write('player_input', { inputs: { shift: value } })
          }
          // The flat fixture floor is made of furnaces: bypass its ordinary use.
          sneak(true)
          interact(harvestBlock.offset(0, -1, 0))
          await wait(() => bot.blockAt(harvestBlock)?.name === minedBlock, 'native mining fixture placement missing')
          sneak(false)
          await bot.creative.setInventorySlot(42, null)
          await mode('survival')
          await wait(() => itemName(state.slots[42]) === null, 'Creative supply not cleared')
          if (testFurnaceSmoothQuartz || testFurnaceCopper) {
            const tool = testFurnaceCopper ? 'stone_pickaxe' : 'wooden_pickaxe'
            bot.chat('/morecore test-pickaxe ' + tool)
            await wait(() => itemName(state.slots[42]) === `${tool}:1`, 'trusted mining tool missing')
          }
          await teleport(server, state, [x + 3, 4, testFurnaceSmoothQuartz || testFurnaceCopper ? 4.5 : 5.5])
          const dig = status => bot._client.write('block_dig', {
            location: harvestBlock, face: 2, status, sequence: ++state.action
          })
          const beforeHarvest = state.drops.length
          dig(0)
          await sleep(testFurnaceCopper ? 2400 : 1150)
          dig(2)
          const drop = () => state.drops.slice(beforeHarvest).find(d => {
            if (d.x !== harvestBlock.x + 0.5 || d.y !== harvestBlock.y + 0.125 || d.z !== harvestBlock.z + 0.5) return false
            const stack = itemName(state.dropItems.get(d.entityId))
            return testFurnaceCopper ? /^raw_copper:[2-5]$/.test(stack) : stack === exactStack
          })
          await wait(() => bot.blockAt(harvestBlock)?.name === 'air' && drop(), 'real mined ingredient drop missing')
          const id = drop().entityId
          if (testFurnaceCopper) {
            const stack = state.dropItems.get(id)
            exactStack = itemName(stack)
            remainder = stack.itemCount - 1
          }
          assert.ok(!furnaceFixtureIds.has(id), 'harvest reused a fixture entity ID')
          positionPacket(state, [harvestBlock.x + 0.5, 4, harvestBlock.z + 0.5])
          await wait(() => state.removals.includes(id) && itemName(state.slots[38]) === exactStack,
            'mined ingredient did not enter the authoritative backpack through pickup')
          furnaceFixtureIds.add(id)
          if (testFurnaceSmoothQuartz || testFurnaceCopper) {
            // The narrow furnace snapshot excludes trusted tools in the backpack.
            const tool = testFurnaceCopper ? 'stone_pickaxe' : 'wooden_pickaxe'
            // Keep the mined pickaxe intact in the offhand for the whole furnace job.
            const minedTool = state.slots[42]
            bot._client.write('block_dig', {
              status: 6, location: harvestBlock, face: 2, sequence: ++state.action
            })
            await wait(() => !itemName(state.slots[42]) && itemName(state.slots[45]) === `${tool}:1`,
              'mining tool did not move to the offhand before smelting')
            assert.deepEqual(state.slots[45], minedTool)
            state.smeltingFixtureTool = minedTool
          }
          await teleport(server, state, [x + 2, 4, 5.5])
        } else {
          await receiveFurnaceMaterial(ingredient, 2, 38, true)
        }
        state.bot.chat('/give @s minecraft:dirt 1')
        await wait(() => itemName(state.slots[39]) === 'dirt:1', 'non-recipe fixture did not reach backpack')
        const waitOutput = async (window, first, item) => {
          const snapshot = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
            p.windowId === window.windowId && itemName(p.items[2]) === item)
          await wait(snapshot, 'did not receive expected ' + item)
          return snapshot()
        }
        let first = state.packets.length
        let live = await stage()
        live = await waitOutput(live, first, 'cooked_beef:1')
        live = await action(live, 2, 0, 0)
        await verifyCursor(live, 'cooked_beef:1')
        live = await action(live, 34, 0, 0)
        await verifyCursor(live, null)
        assert.equal(itemName(live.items[34]), 'cooked_beef:1')

        live = await action(live, 33, 0, 0, false)
        await verifyCursor(live, null)
        assert.equal(itemName(live.items[33]), 'dirt:1')
        assert.equal(itemName(live.items[0]), null)
        first = state.packets.length
        const secondStarted = performance.now()
        live = await action(live, 32, 0, 0)
        live = await action(live, 1, 0, 1, false)
        live = await action(live, 0, 0, 1)
        if (remainder > 0) live = await action(live, 32, 0, 0)
        assert.equal(itemName(live.items[0]), `${ingredient}:1`)
        assert.equal(itemName(live.items[1]), null, 'second recipe needs no newly staged coal')
        live = await waitOutput(live, first, `${smelted}:1`)
        assert.ok(performance.now() - secondStarted > 9000, 'second 200-tick recipe completed early')
        assert.equal(itemName(live.items[31]), 'coal:1')
        live = await action(live, 2, 1, 0)
        assert.equal(itemName(live.items[38]), `${smelted}:1`)
        assert.equal(itemName(live.items[2]), null)
        live = await action(live, 2, 1, 0, false)
        await close(live)
        if (testFurnaceSmoothQuartz || testFurnaceCopper) {
          const tool = testFurnaceCopper ? 'stone_pickaxe' : 'wooden_pickaxe'
          assert.deepEqual(state.slots[45], state.smeltingFixtureTool)
          state.bot._client.write('block_dig', { status: 6, location: table, face: 1, sequence: ++state.action })
          await wait(() => !itemName(state.slots[45]) && itemName(state.slots[42]) === `${tool}:1`,
            'mining tool did not return intact after smelting')
          assert.deepEqual(state.slots[42], state.smeltingFixtureTool)
        }
        assert.equal(itemName(state.slots[36]), 'beef:1')
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[38]), remainder > 0 ? `${ingredient}:${remainder}` : null)
        assert.equal(itemName(state.slots[39]), 'dirt:1')
        assert.equal(itemName(state.slots[40]), 'cooked_beef:1')
        assert.equal(itemName(state.slots[44]), `${smelted}:1`)
        assertFurnaceGround()
        console.log(`PASS ${state.version}: beef then ${ingredient} on one coal, non-recipe dirt refused, exact cooked cursor and ${smelted} Shift output.`)
        return
      }

      if (crackedMasonry !== null || smoothMasonry !== null || charcoalLogVariant !== null ||
          plantSmelting !== null || mineralSmelting !== null || masonryFinish !== null) {
        const source = masonryFinish ?? crackedMasonry ?? smoothMasonry ?? charcoalLogVariant ?? plantSmelting ?? mineralSmelting
        const cooked = masonryFinished[source] ?? mineralSmelted[source] ?? plantSmelted[source] ??
          (charcoalLogVariant !== null ? 'charcoal' : crackedMasonry !== null ? `cracked_${source}` : `smooth_${source}`)
        if (!state.bot.registry.itemsByName[source] || !state.bot.registry.itemsByName[cooked]) {
          assert.equal(state.version, '1.16.5')
          if (mineralSmelting !== null) assert.ok(source.startsWith('deepslate_'))
          if (masonryFinish !== null) assert.equal(source, 'cobbled_deepslate')
          return
        }
        await receiveFurnaceMaterial(source, 2, 38, true)
        let live = await open()
        live = await action(live, 32, 1, 0)
        assert.equal(itemName(live.items[0]), `${source}:1`)
        const first = state.packets.length
        const started = performance.now()
        live = await action(live, 31, 1, 0)
        const output = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
          p.windowId === live.windowId && itemName(p.items[2]) === `${cooked}:1`)
        await wait(output, 'input did not finish its exact cooking cycle')
        assert.ok(performance.now() - started > 9000, 'output cooked before the 200 tick slice')
        await close(output())
        assert.deepEqual(liveState(), { 36: 'beef:2', 37: 'coal:1', 38: `${source}:1`, 44: `${cooked}:1` })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: one ${source} smelts to ${cooked} in the native furnace.`)
        return
      }

      if (testFurnaceIngredientDrop) {
        const first = state.packets.length
        let live = await stage()
        assert.equal(itemName(live.items[0]), 'beef:1')
        live = await action(live, 30, 0, 0)
        await verifyCursor(live, 'beef:2')
        const look = yaw => {
          const flags = state.legacy ? { onGround: true }
            : { flags: { onGround: true, hasHorizontalCollision: false } }
          state.bot._client.write('look', { yaw, pitch: 0, ...flags })
        }
        const before = state.drops.length
        look(0)
        live = await action(live, -999, 0, 1)
        await verifyCursor(live, 'beef:1')
        look(180)
        live = await action(live, -999, 0, 0)
        await verifyCursor(live, null)
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), 'coal:1')
        live = await action(live, -999, 0, 0, false)
        const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
        await wait(() => drops().length === 2, 'missing exact furnace input cursor throws')
        assert.deepEqual(drops().sort(), ['beef:1', 'beef:1'])
        const output = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
          p.windowId === live.windowId && itemName(p.items[2]) === 'cooked_beef:1')
        await wait(output, 'backed input and fuel did not finish their cook')
        await close(output())
        assert.deepEqual(liveState(), { 37: 'coal:1', 44: 'cooked_beef:1' })
        console.log(`PASS ${state.version}: ingredient cursor releases only its own units, preserving one staged input and fuel pair.`)
        return
      }

      if (testFurnaceBackpackThrow) {
        const first = state.packets.length
        let live = await stage()
        assert.equal(itemName(live.items[0]), 'beef:1')
        assert.equal(itemName(live.items[1]), 'coal:1')
        const look = yaw => {
          const flags = state.legacy ? { onGround: true }
            : { flags: { onGround: true, hasHorizontalCollision: false } }
          state.bot._client.write('look', { yaw, pitch: 0, ...flags })
        }
        const before = state.drops.length
        look(0)
        live = await action(live, 30, 4, 1)
        assert.equal(itemName(live.items[30]), null)
        assert.equal(itemName(live.items[0]), 'beef:1')
        live = await action(live, 30, 4, 0, false)
        look(180)
        live = await action(live, 31, 4, 0)
        assert.equal(itemName(live.items[31]), null)
        assert.equal(itemName(live.items[1]), 'coal:1')
        const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
        await wait(() => drops().length === 2, 'missing exact furnace backpack throws')
        assert.deepEqual(drops().sort(), ['beef:2', 'coal:1'])
        const output = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
          p.windowId === live.windowId && itemName(p.items[2]) === 'cooked_beef:1')
        await wait(output, 'backed input and fuel did not finish their cook')
        await close(output())
        assert.deepEqual(liveState(), { 44: 'cooked_beef:1' })
        console.log(`PASS ${state.version}: furnace backpack throws visible spare input/fuel only, leaving an exact cooking pair.`)
        return
      }

      if (testFurnaceIngredientThrow) {
        let live = await open()
        live = await action(live, 30, 0, 0)
        live = await action(live, 0, 0, 0)
        live = await action(live, 31, 1, 0)
        assert.equal(itemName(live.items[0]), 'beef:3')
        const look = yaw => {
          const flags = state.legacy ? { onGround: true }
            : { flags: { onGround: true, hasHorizontalCollision: false } }
          state.bot._client.write('look', { yaw, pitch: 0, ...flags })
        }
        const before = state.drops.length
        look(0)
        live = await action(live, 0, 4, 0)
        assert.equal(itemName(live.items[0]), 'beef:2')
        look(180)
        live = await action(live, 0, 4, 1)
        assert.equal(itemName(live.items[0]), null)
        live = await action(live, 1, 4, 1)
        assert.equal(itemName(live.items[1]), null)
        assert.equal(itemName(live.items[31]), 'coal:1')
        live = await action(live, 1, 4, 0, false)
        const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
        await wait(() => drops().length === 3, 'missing exact staged furnace throws')
        assert.deepEqual(drops().sort(), ['beef:1', 'beef:2', 'coal:1'])
        await close(live)
        assert.deepEqual(liveState(), { 37: 'coal:1' })
        console.log(`PASS ${state.version}: furnace grid Q releases one/all staged input and only its single staged fuel.`)
        return
      }

      if (testFurnaceReuse || testFurnaceOutput) {
        const awaitCook = async (window, first) => {
          const snapshot = () => state.packets.slice(first).find(p => p.name === 'window_items' &&
            p.windowId === window.windowId && itemName(p.items[2]) === 'cooked_beef:1')
          await wait(snapshot, 'paid heat did not produce the expected real portion')
          return snapshot()
        }
        const addBeefOnly = async window => {
          const needsReturn = count(window.items[30]) > 1
          window = await action(window, 30, 0, 0)
          window = await action(window, 0, 0, 1)
          if (needsReturn) window = await action(window, 30, 0, 0)
          assert.equal(itemName(window.items[0]), 'beef:1')
          assert.equal(itemName(window.items[1]), null, 'second portion must have no newly staged coal')
          return window
        }
        const first = state.packets.length
        let live = await stage()
        live = await awaitCook(live, first)
        assert.equal(itemName(live.items[31]), 'coal:1')
        const paid = () => state.packets.slice(first).filter(p => p.name === 'craft_progress_bar' &&
          p.windowId === live.windowId && p.property === 0)
        await wait(() => paid().some(p => p.value === 1400), 'first cook did not leave its paid heat')
        const idle = paid().length
        await wait(() => paid().slice(idle).some(p => p.value > 0 && p.value < 1400),
          'paid heat did not burn while the output was waiting')
        if (testFurnaceOutputDrop) {
          const look = yaw => {
            const flags = state.legacy ? { onGround: true }
              : { flags: { onGround: true, hasHorizontalCollision: false } }
            state.bot._client.write('look', { yaw, pitch: 0, ...flags })
          }
          const before = state.drops.length
          live = await action(live, -999, 0, 0, false)
          look(0)
          live = await action(live, 2, 4, 0)
          assert.equal(itemName(live.items[2]), null)
          live = await action(live, 2, 4, 0, false)
          const second = state.packets.length
          live = await addBeefOnly(live)
          live = await awaitCook(live, second)
          live = await action(live, 2, 0, 0)
          await verifyCursor(live, 'cooked_beef:1')
          live = await action(live, 2, 4, 1, false)
          look(180)
          live = await action(live, -999, 0, 1)
          await verifyCursor(live, null)
          const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
          await wait(() => drops().length === 2, 'missing both backed furnace releases')
          assert.deepEqual(drops(), ['cooked_beef:1', 'cooked_beef:1'])
          await close(live)
          assert.deepEqual(liveState(), { 36: 'beef:1', 37: 'coal:1' })
          console.log(`PASS ${state.version}: result and cursor release each spend one already-paid furnace output; fuel reused.`)
          return
        }
        if (testFurnaceOutput) {
          live = await action(live, 2, 0, 0)
          await verifyCursor(live, 'cooked_beef:1')
          assert.equal(itemName(live.items[2]), null)
          assert.equal(itemName(live.items[38]), null, 'the same cooked item appeared in two locations')
          live = await action(live, 31, 0, 0, false)
          await verifyCursor(live, 'cooked_beef:1')
          assert.equal(itemName(live.items[31]), 'coal:1')
          live = await action(live, 33, 0, 1)
          await verifyCursor(live, null)
          assert.equal(itemName(live.items[33]), 'cooked_beef:1')
          assert.equal(itemName(live.items[38]), null)
        } else {
          live = await action(live, 2, 1, 0)
        }
        const second = state.packets.length
        live = await addBeefOnly(live)
        live = await awaitCook(live, second)
        assert.equal(itemName(live.items[31]), 'coal:1')
        if (testFurnaceOutput) {
          live = await action(live, 2, 0, 1)
          await verifyCursor(live, 'cooked_beef:1')
          assert.equal(itemName(live.items[33]), 'cooked_beef:1', 'only the newly held item should be hidden')
          assert.equal(itemName(live.items[2]), null)
          live = await action(live, 2, 1, 0, false)
          await verifyCursor(live, 'cooked_beef:1')
          const closing = state.packets.length
          state.bot.chat('/give @s minecraft:stone 1')
          await wait(() => since(closing, 'close_window', live.windowId) &&
            since(closing, 'window_items', 0) && itemName(state.cursor) === null,
          'external edit did not close the projected cooked cursor')
          assert.equal(itemName(state.slots[36]), 'beef:1')
          assert.equal(itemName(state.slots[37]), 'coal:1')
          assert.equal(itemName(state.slots[38]), 'stone:1')
          assert.equal(itemName(state.slots[39]), 'cooked_beef:2')
          assert.equal(itemName(state.slots[44]), null)
          assertFurnaceGround()
          console.log(`PASS ${state.version}: native LMB/RMB pickup and placement, blocked duplicate/overwrite, external close preserves committed cooked result.`)
          return
        }
        assert.equal(itemName(live.items[38]), 'cooked_beef:1')
        await close(live)
        assert.equal(itemName(state.slots[36]), 'beef:1')
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[44]), 'cooked_beef:2')

        live = await open()
        const reopened = state.packets.length
        live = await addBeefOnly(live)
        await sleep(1200)
        assert.ok(!state.packets.slice(reopened).some(p => p.name === 'craft_progress_bar' &&
          p.windowId === live.windowId && p.property === 2 && p.value > 0),
        'a new window incorrectly inherited paid heat')
        await close(live)
        assert.equal(itemName(state.slots[36]), 'beef:1')
        assert.equal(itemName(state.slots[37]), 'coal:1')
        assert.equal(itemName(state.slots[44]), 'cooked_beef:2')
        assertFurnaceGround()
        console.log(`PASS ${state.version}: two portions spend only one coal in the same live furnace; idle heat decays and close clears it.`)
        return
      }
      let view = await stage()
      await wait(() => progressSeen(view, 20), 'furnace did not start server-side cooking')
      const first = state.packets.length
      state.bot.chat('/give @s minecraft:stone 1')
      await wait(() => since(first, 'close_window', view.windowId) && since(first, 'window_items', 0),
        'outside inventory edit did not abort and reconcile')
      assert.equal(itemName(state.slots[36]), 'beef:2')
      assert.equal(itemName(state.slots[37]), 'coal:2')
      assert.equal(itemName(state.slots[38]), 'stone:1')
      assert.equal(itemName(state.slots[44]), null)

      const cook = async () => {
        const view = await stage()
        const started = performance.now()
        await wait(() => progressSeen(view, 40), 'native cooking bar did not advance')
        assert.ok(state.packets.filter(p => p.name === 'window_items' && p.windowId === view.windowId)
          .every(p => itemName(p.items[2]) === null), 'furnace produced a result too early')
        const done = () => state.packets.find(p => p.name === 'window_items' && p.windowId === view.windowId &&
          itemName(p.items[2]) === 'cooked_beef:1')
        await wait(done, '200 consecutive ticks did not produce the real cooked beef')
        assert.ok(performance.now() - started > 9000, 'cooking finished in under nine seconds at 20 TPS')
        assert.equal(itemName(done().items[0]), null)
        assert.equal(itemName(done().items[1]), null)
        return done()
      }
      view = await cook()
      assert.equal(itemName(view.items[38]), null, 'unclaimed output was shown twice')
      await close(view)
      assert.equal(itemName(state.slots[36]), 'beef:1')
      assert.equal(itemName(state.slots[37]), 'coal:1')
      assert.equal(itemName(state.slots[44]), 'cooked_beef:1', 'unclaimed committed output lost on close')
      view = await cook()
      assert.equal(itemName(view.items[38]), 'cooked_beef:1', 'second reserved item should hide only itself')
      view = await action(view, 2, 1, 0)
      assert.equal(itemName(view.items[2]), null)
      assert.equal(itemName(view.items[38]), 'cooked_beef:2')
      view = await action(view, 2, 1, 0, false)
      await close(view)
      assert.equal(itemName(state.slots[36]), null)
      assert.equal(itemName(state.slots[37]), null)
      assert.equal(itemName(state.slots[44]), 'cooked_beef:2')
      assertFurnaceGround()
      console.log(`PASS ${state.version}: native furnace properties, 200-tick cook, exact coal/beef spending, cancellation and safe close/Shift.`)
      return
    }

    if (testWorkbenchFireCharge) {
      for (const [name, count, source] of [
        ['gunpowder', 3, 37], ['blaze_powder', 3, 38], ['coal', 2, 39], ['charcoal', 2, 40]
      ]) await receiveFurnaceMaterial(name, count, source, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      for (const [name, count, source, cell] of [
        ['gunpowder', 3, 37, 4], ['blaze_powder', 3, 38, 1], ['coal', 2, 39, 3]
      ]) {
        await personal(source, {}, { [source]: null, cursor: `${name}:${count}` }, 'lift exact charge ingredient')
        await personal(cell, { mouseButton: 1 }, { [cell]: `${name}:1`, cursor: `${name}:${count - 1}`,
          0: name === 'coal' ? 'fire_charge:3' : null }, 'stage one shapeless charge ingredient')
        await personal(source, {}, { [source]: `${name}:${count - 1}`, cursor: null }, 'return spare ingredient')
      }
      await personal(0, { mode: 1 }, { 0: null, 1: null, 3: null, 4: null, 44: 'fire_charge:3' },
        'craft three charges with coal in inventory')
      let live = await open()
      for (const [source, cell] of [[38, 9], [39, 1], [41, 5]]) {
        live = await action(live, source, 0, 0)
        live = await action(live, cell, 0, 1)
        live = await action(live, source, 0, 0)
        assert.equal(itemName(live.items[0]), source === 41 ? 'fire_charge:3' : null)
      }
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'gunpowder:1', 38: 'blaze_powder:1', 39: 'coal:1', 40: 'charcoal:1', 44: 'fire_charge:6'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: coal and charcoal each craft three fire charges with exact shapeless debits.`)
      return
    }

    if (testWorkbenchMultiDyeBlends) {
      for (const [ingredient, count, slot] of [
        ['black_dye', 2, 37], ['white_dye', 5, 38], ['blue_dye', 2, 39], ['red_dye', 3, 40]
      ]) {
        await receiveFurnaceMaterial(ingredient, count, slot, true)
      }
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(38, {}, { 38: null, cursor: 'white_dye:5' }, 'lift white dye')
      await personal(4, { mouseButton: 1 }, { 4: 'white_dye:1', cursor: 'white_dye:4' }, 'first white cell')
      await personal(3, { mouseButton: 1 }, { 3: 'white_dye:1', cursor: 'white_dye:3' }, 'second white cell')
      await personal(38, {}, { 38: 'white_dye:3', cursor: null }, 'return spare white dye')
      await personal(37, {}, { 37: null, cursor: 'black_dye:2' }, 'lift black dye')
      await personal(1, { mouseButton: 1 }, { 1: 'black_dye:1', cursor: 'black_dye:1',
        0: 'light_gray_dye:3' }, 'one black plus two white previews three light gray')
      await personal(37, {}, { 37: 'black_dye:1', cursor: null }, 'return spare black dye')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 3: null, 4: null,
        44: 'light_gray_dye:3' }, 'craft exactly three light gray dye')
      let live = await open()
      for (const [source, cell] of [[39, 3], [40, 9], [41, 5]]) {
        live = await action(live, source, 0, 0)
        live = await action(live, cell, 0, 1)
        live = await action(live, source, 0, 0)
      }
      assert.equal(itemName(live.items[0]), null, 'one red plus blue and white is not magenta')
      live = await action(live, 41, 0, 0)
      live = await action(live, 1, 0, 1)
      live = await action(live, 41, 0, 0)
      assert.equal(itemName(live.items[0]), 'magenta_dye:4')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'black_dye:1', 38: 'white_dye:2',
        39: 'blue_dye:1', 40: 'red_dye:1',
        43: 'magenta_dye:4', 44: 'light_gray_dye:3'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: 3/4-dye blends enforce repeated cells and conserve exact survival counts.`)
      return
    }

    if (testWorkbenchDyeBlends) {
      for (const [ingredient, slot] of [['blue_dye', 37], ['green_dye', 38], ['red_dye', 39]]) {
        await receiveFurnaceMaterial(ingredient, 3, slot, true)
      }
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(38, {}, { 38: null, cursor: 'green_dye:3' }, 'lift green dye')
      await personal(4, { mouseButton: 1 }, { 4: 'green_dye:1', cursor: 'green_dye:2' }, 'stage green dye')
      await personal(38, {}, { 38: 'green_dye:2', cursor: null }, 'return spare green dye')
      await personal(37, {}, { 37: null, cursor: 'blue_dye:3' }, 'lift blue dye')
      await personal(1, { mouseButton: 1 }, { 1: 'blue_dye:1', cursor: 'blue_dye:2',
        0: 'cyan_dye:2' }, 'cyan preview from diagonal inputs in reverse insertion order')
      await personal(37, {}, { 37: 'blue_dye:2', cursor: null }, 'return spare blue dye')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 4: null, 44: 'cyan_dye:2' }, 'craft exactly two cyan dye')

      let live = await action(await open(), 38, 0, 0)
      live = await action(live, 1, 0, 1)
      live = await action(live, 9, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'two identical blue dyes must not blend')
      await close(live)
      live = await action(await open(), 40, 0, 0)
      live = await action(live, 9, 0, 1)
      live = await action(live, 40, 0, 0)
      live = await action(live, 38, 0, 0)
      live = await action(live, 1, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[0]), 'purple_dye:2')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'blue_dye:1', 38: 'green_dye:2', 39: 'red_dye:2',
        43: 'purple_dye:2', 44: 'cyan_dye:2'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: cyan, purple and identical-dye negative preserve exact survival counts.`)
      return
    }

    if (testWorkbenchPrimaryDyes) {
      const fixture = testWorkbenchNativeFlowerDyes ? {
        inputs: ['blue_orchid', 'lilac', 'peony', 'rose_bush'],
        outputs: ['light_blue_dye', 'magenta_dye', 'pink_dye', 'red_dye'],
        counts: [1, 2, 2, 2],
        result: { 41: 'red_dye:2', 42: 'pink_dye:2', 43: 'magenta_dye:2', 44: 'light_blue_dye:1' },
        name: 'one orchid and three double-output tall flowers'
      } : testWorkbenchFlowerDyes ? {
        inputs: ['dandelion', 'orange_tulip', 'sunflower', 'lily_of_the_valley'],
        outputs: ['yellow_dye', 'orange_dye', 'yellow_dye', 'white_dye'],
        counts: [1, 1, 2, 1],
        result: { 42: 'white_dye:1', 43: 'orange_dye:1', 44: 'yellow_dye:3' },
        name: 'four flower dye recipes, including two units from one sunflower'
      } : {
        inputs: ['ink_sac', 'lapis_lazuli', 'wither_rose', 'cornflower'],
        outputs: ['black_dye', 'blue_dye', 'black_dye', 'blue_dye'],
        counts: [1, 1, 1, 1],
        result: { 43: 'blue_dye:2', 44: 'black_dye:2' },
        name: 'black and blue dye sources'
      }
      for (const [index, ingredient] of fixture.inputs.entries()) {
        await receiveFurnaceMaterial(ingredient, 2, 37 + index, true)
      }
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      for (const [index, cell, target] of [[0, 1, 44], [1, 4, 43]]) {
        const source = 37 + index
        const input = fixture.inputs[index]
        const output = `${fixture.outputs[index]}:${fixture.counts[index]}`
        await personal(source, {}, { [source]: null, cursor: `${input}:2` }, 'lift one native dye source')
        await personal(cell, { mouseButton: 1 }, { [cell]: `${input}:1`, cursor: `${input}:1`,
          0: output }, 'produce exact dye preview')
        await personal(source, {}, { [source]: `${input}:1`, cursor: null }, 'return spare')
        await personal(0, { mode: 1 }, { 0: null, [cell]: null, [target]: output }, 'craft dye once')
      }
      for (const [index, cell] of [[2, 2], [3, 9]]) {
        const source = 38 + index
        let live = await action(await open(), source, 0, 0)
        live = await action(live, cell, 0, 1)
        live = await action(live, source, 0, 0)
        assert.equal(itemName(live.items[0]), `${fixture.outputs[index]}:${fixture.counts[index]}`)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      const spare = Object.fromEntries(fixture.inputs.map((input, index) => [37 + index, `${input}:1`]))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', ...spare, ...fixture.result })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: ${fixture.name} preserve exact survival counts.`)
      return
    }

    if (testWorkbenchColoredCarpet) {
      await receiveFurnaceMaterial('red_wool', 3, 37, true)
      await receiveFurnaceMaterial('blue_wool', 3, 38, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'red_wool:3' }, 'lift trusted red wool')
      await personal(3, { mouseButton: 1 }, { 3: 'red_wool:1', cursor: 'red_wool:2' }, 'start personal row')
      await personal(4, { mouseButton: 1 }, { 4: 'red_wool:1', 0: 'red_carpet:3',
        cursor: 'red_wool:1' }, 'finish exact personal row')
      await personal(37, {}, { 37: 'red_wool:1', cursor: null }, 'return spare personal wool')
      await personal(0, { mode: 1 }, { 0: null, 3: null, 4: null, 44: 'red_carpet:3' }, 'craft red carpet')
      const stage = async (window, source, cells, spare = true) => {
        let snapshot = await action(window, source, 0, 0)
        for (const cell of cells) snapshot = await action(snapshot, cell, 0, 1)
        return spare ? action(snapshot, source, 0, 0) : snapshot
      }
      let live = await open()
      live = await stage(live, 38, [5], false)
      live = await stage(live, 39, [6])
      assert.equal(itemName(live.items[0]), null, 'mixed wool colors produced carpet')
      await close(live)
      live = await open()
      live = await stage(live, 39, [5, 6])
      assert.equal(itemName(live.items[0]), 'blue_carpet:3')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'red_wool:1', 38: 'blue_wool:1', 43: 'blue_carpet:3', 44: 'red_carpet:3'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: colored carpet preserves exact color, debit and survival inventory.`)
      return
    }

    if (testWorkbenchAmethyst) {
      await receiveFurnaceMaterial('amethyst_shard', 9, 37, true)
      await receiveFurnaceMaterial('glass', 2, 38, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'amethyst_shard:9' }, 'lift trusted shards')
      for (let cell = 1; cell <= 4; cell++) {
        await personal(cell, { mouseButton: 1 }, { [cell]: 'amethyst_shard:1', cursor: `amethyst_shard:${9 - cell}`,
          0: cell === 4 ? 'amethyst_block:1' : null }, 'make the exact personal square')
      }
      await personal(37, {}, { 37: 'amethyst_shard:5', cursor: null }, 'return spare personal shards')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'amethyst_block:1' },
        'craft an amethyst block in the personal grid')
      let live = await action(await open(), 38, 0, 0)
      for (const cell of [2, 4, 6, 8]) live = await action(live, cell, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[0]), null, 'shards without glass cannot create tinted glass')
      live = await action(live, 39, 0, 0)
      live = await action(live, 5, 0, 1)
      live = await action(live, 39, 0, 0)
      assert.equal(itemName(live.items[0]), 'tinted_glass:2')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'amethyst_shard:1', 38: 'glass:1', 43: 'tinted_glass:2', 44: 'amethyst_block:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: amethyst and tinted glass reconcile exact survival inventory.`)
      return
    }

    if (testWorkbenchBuildingCompression) {
      if (testWorkbenchShears) {
        await receiveFurnaceMaterial('iron_ingot', 5, 37, true)
        const stage = async (cells) => {
          let live = await action(await open(), 38, 0, 0)
          for (const cell of cells) live = await action(live, cell, 0, 1)
          return action(live, 38, 0, 0)
        }
        let live = await stage([1, 9])
        assert.equal(itemName(live.items[0]), null, 'nonadjacent diagonal must not produce shears')
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:5' })
        for (const cells of [[2, 4], [5, 9]]) {
          live = await stage(cells)
          assert.equal(itemName(live.items[0]), 'shears:1')
          live = await action(live, 0, 1, 0)
          assert.equal(itemName(live.items[0]), null)
          await close(live)
        }
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 43: 'shears:1', 44: 'shears:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: mirrored shears craft two unstacked tools, debiting four ingots.`)
        return
      }
      if (testWorkbenchSoulTorch) {
        for (const [ingredient, slot] of [['charcoal', 37], ['stick', 38], ['soul_sand', 39]]) {
          await receiveFurnaceMaterial(ingredient, 2, slot, true)
        }
        const stage = async (cells) => {
          let live = await open()
          for (const [source, cell] of [[38, cells[0]], [39, cells[1]], [40, cells[2]]]) {
            live = await action(live, source, 0, 0)
            live = await action(live, cell, 0, 1)
            live = await action(live, source, 0, 0)
          }
          return live
        }
        let live = await stage([1, 2, 3])
        assert.equal(itemName(live.items[0]), null, 'horizontal inputs must not produce a soul torch')
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'charcoal:2', 38: 'stick:2', 39: 'soul_sand:2' })
        live = await stage([2, 5, 8])
        assert.deepEqual([2, 5, 8].map(slot => itemName(live.items[slot])), ['charcoal:1', 'stick:1', 'soul_sand:1'])
        console.log(`CONTROL ${state.version}: soul-torch mode=enabled; actual vertical ingredients staged and horizontal refusal passed.`)
        assert.equal(itemName(live.items[0]), 'soul_torch:4')
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'charcoal:1', 38: 'stick:1', 39: 'soul_sand:1', 44: 'soul_torch:4' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: soul-torch mode=enabled; vertical ingredients debit exactly once and yield four torches.`)
        return
      }
      if (testWorkbenchBambooStick) {
        await receiveFurnaceMaterial('bamboo', 3, 37, true)
        let live = await action(await open(), 38, 0, 0)
        live = await action(live, 2, 0, 1)
        live = await action(live, 3, 0, 1)
        assert.equal(itemName(live.items[0]), null, 'horizontal bamboo must not yield a stick')
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'bamboo:3' })
        live = await action(await open(), 38, 0, 0)
        live = await action(live, 2, 0, 1)
        live = await action(live, 5, 0, 1)
        live = await action(live, 38, 0, 0)
        assert.equal(itemName(live.items[0]), 'stick:1')
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'bamboo:1', 44: 'stick:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: vertical bamboo crafts one stick; horizontal bamboo is retained.`)
        return
      }
      if (testWorkbenchBambooBlock) {
        await receiveFurnaceMaterial('bamboo', 10, 37, true)
        let live = await action(await open(), 38, 0, 0)
        for (const cell of [2, 4, 6, 8, 1, 3, 5, 9]) live = await action(live, cell, 0, 1)
        assert.equal(itemName(live.items[0]), null, 'eight bamboo cannot make a bamboo block')
        live = await action(live, 7, 0, 1)
        live = await action(live, 38, 0, 0)
        if (state.legacy) {
          assert.equal(itemName(live.items[0]), null, 'unsupported bamboo block must not be offered')
          await close(live)
          assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'bamboo:10' })
          console.log(`PASS ${state.version}: no bamboo block recipe and all ten bamboo retained.`)
        } else {
          assert.equal(itemName(live.items[0]), 'bamboo_block:1')
          live = await action(live, 0, 1, 0)
          assert.equal(itemName(live.items[0]), null)
          await close(live)
          assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'bamboo:1', 44: 'bamboo_block:1' })
          console.log(`PASS ${state.version}: nine bamboo craft one bamboo block; eight refuse and the spare remains.`)
        }
        assertFurnaceGround()
        return
      }
      if (testWorkbenchMelon) {
        await receiveFurnaceMaterial('melon_slice', 10, 37, true)
        let live = await action(await open(), 38, 0, 0)
        for (const cell of [2, 4, 6, 8, 1, 3, 5, 9]) live = await action(live, cell, 0, 1)
        assert.equal(itemName(live.items[0]), null, 'eight melon slices cannot make a melon')
        live = await action(live, 7, 0, 1)
        live = await action(live, 38, 0, 0)
        assert.equal(itemName(live.items[0]), 'melon:1')
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'melon_slice:1', 44: 'melon:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: nine melon slices craft one melon; eight refuse and the spare remains.`)
        return
      }
      for (const [ingredient, amount, slot] of [
        ['ice', 10, 37], ['packed_ice', 10, 38], ['nether_wart', 10, 39]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      for (const [source, output] of [[39, 'blue_ice'], [38, 'packed_ice'], [40, 'nether_wart_block']]) {
        let live = await action(await open(), source, 0, 0)
        for (const cell of [2, 4, 6, 8, 1, 3, 5, 9]) live = await action(live, cell, 0, 1)
        assert.equal(itemName(live.items[0]), null, 'eight materials cannot create a packed block')
        live = await action(live, 7, 0, 1)
        live = await action(live, source, 0, 0)
        assert.equal(itemName(live.items[0]), `${output}:1`)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'ice:1', 38: 'packed_ice:2', 39: 'nether_wart:1',
        43: 'nether_wart_block:1', 44: 'blue_ice:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: ice and wart packing reconcile exact survival inventory.`)
      return
    }

    if (testWorkbenchPrismarine) {
      for (const [ingredient, amount, slot] of [
        ['prismarine_shard', 26, 37], ['prismarine_crystals', 6, 38], ['black_dye', 2, 39]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'prismarine_shard:26' }, 'lift trusted shards')
      for (let cell = 1; cell <= 4; cell++) {
        await personal(cell, { mouseButton: 1 }, { [cell]: 'prismarine_shard:1', cursor: `prismarine_shard:${26 - cell}`,
          0: cell === 4 ? 'prismarine:1' : null }, 'make the exact personal square')
      }
      await personal(37, {}, { 37: 'prismarine_shard:22', cursor: null }, 'return spare personal shards')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'prismarine:1' },
        'craft prismarine in personal grid')
      const stage = async (window, source, cells) => {
        let snapshot = await action(window, source, 0, 0)
        for (const cell of cells) snapshot = await action(snapshot, cell, 0, 1)
        return action(snapshot, source, 0, 0)
      }
      for (const [output, shards, second, otherCells] of [
        ['prismarine_bricks', [1, 2, 3, 5, 6, 7, 8, 9], 38, [4]],
        ['dark_prismarine', [1, 2, 3, 4, 6, 7, 8, 9], 40, [5]],
        ['sea_lantern', [1, 3, 7, 9], 39, [2, 4, 5, 6, 8]]
      ]) {
        let live = await open()
        live = await stage(live, 38, shards)
        assert.equal(itemName(live.items[0]), null, 'unfinished workbench gave a result')
        live = await stage(live, second, otherCells)
        assert.equal(itemName(live.items[0]), `${output}:1`)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'prismarine_shard:1', 38: 'prismarine_crystals:1', 39: 'black_dye:1',
        41: 'sea_lantern:1', 42: 'dark_prismarine:1', 43: 'prismarine_bricks:1', 44: 'prismarine:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: all four prismarine recipes reconcile exact ingredients and output.`)
      return
    }

    if (testWorkbenchNetherite) {
      for (const [ingredient, amount, slot] of [
        ['netherite_scrap', 5, 37], ['gold_ingot', 5, 38], ['netherite_block', 2, 39]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      const stage = async (window, source, cells) => {
        let snapshot = await action(window, source, 0, 0)
        for (const cell of cells) snapshot = await action(snapshot, cell, 0, 1)
        return action(snapshot, source, 0, 0)
      }
      let live = await open()
      live = await stage(live, 38, [1, 3, 5])
      live = await stage(live, 39, [2, 4, 6, 9])
      assert.equal(itemName(live.items[0]), null, 'three scraps were accepted')
      live = await stage(live, 38, [7])
      assert.equal(itemName(live.items[0]), 'netherite_ingot:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      const scraps = { 36: 'cobblestone:9', 37: 'netherite_scrap:1', 38: 'gold_ingot:1' }
      assert.deepEqual(liveState(), { ...scraps, 39: 'netherite_block:2', 44: 'netherite_ingot:1' })
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(39, {}, { 39: null, cursor: 'netherite_block:2' }, 'lift two trusted blocks')
      await personal(4, { mouseButton: 1 }, { 4: 'netherite_block:1', 0: 'netherite_ingot:9',
        cursor: 'netherite_block:1' }, 'stage one block in the personal grid')
      await personal(39, {}, { 39: 'netherite_block:1', cursor: null }, 'return spare block')
      await personal(0, { mode: 1 }, { 0: null, 4: null, 44: 'netherite_ingot:10' }, 'unpack one block')
      live = await open()
      live = await stage(live, 45, [1, 2, 3, 4, 5, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), 'netherite_block:1')
      live = await action(live, 0, 1, 0)
      await close(live)
      assert.deepEqual(liveState(), { ...scraps, 39: 'netherite_block:2', 44: 'netherite_ingot:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: exact alloy, personal unpack and block repack preserve netherite balance.`)
      return
    }

    if (testWorkbenchMealRecipes) {
      for (const [ingredient, amount, slot] of [
        ['wheat', 3, 37], ['cocoa_beans', 2, 38], ['beetroot', 7, 39], ['bowl', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      const stage = async (window, source, cells) => {
        let snapshot = await action(window, source, 0, 0)
        for (const cell of cells) snapshot = await action(snapshot, cell, 0, 1)
        return action(snapshot, source, 0, 0)
      }
      let live = await open()
      live = await stage(live, 38, [1, 7])
      live = await stage(live, 39, [4])
      assert.equal(itemName(live.items[0]), null, 'vertical wheat and cocoa produced cookies')
      await close(live)

      live = await open()
      live = await stage(live, 38, [4, 6])
      live = await stage(live, 39, [5])
      assert.equal(itemName(live.items[0]), 'cookie:8')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'wheat:1', 38: 'cocoa_beans:1', 39: 'beetroot:7', 40: 'bowl:2', 44: 'cookie:8'
      })

      live = await open()
      live = await stage(live, 41, [5])
      live = await stage(live, 40, [9, 1, 7, 3, 4])
      assert.equal(itemName(live.items[0]), null, 'five beetroots produced soup')
      live = await stage(live, 40, [2])
      assert.equal(itemName(live.items[0]), 'beetroot_soup:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'wheat:1', 38: 'cocoa_beans:1', 39: 'beetroot:1', 40: 'bowl:1',
        43: 'beetroot_soup:1', 44: 'cookie:8'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: exact cookie and soup crafts reconcile to survival inventory with all spare ingredients.`)
      return
    }

    if (testWorkbenchHoneycombBlock) {
      await receiveFurnaceMaterial('honeycomb', 9, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'honeycomb:9' }, 'lift trusted honeycomb')
      for (let cell = 1; cell <= 4; cell++) {
        const expected = { 0: cell === 4 ? 'honeycomb_block:1' : null,
          [cell]: 'honeycomb:1', cursor: `honeycomb:${9 - cell}` }
        await personal(cell, { mouseButton: 1 }, expected, 'form the complete personal square')
      }
      await personal(37, {}, { 37: 'honeycomb:5', cursor: null }, 'return spare personal ingredients')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'honeycomb_block:1' },
        'craft the first honeycomb block in inventory')
      let live = await action(await open(), 38, 0, 0)
      for (const cell of [2, 3, 5]) live = await action(live, cell, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'three honeycombs cannot preview a honeycomb block')
      live = await action(live, 6, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[0]), 'honeycomb_block:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'honeycomb:1', 44: 'honeycomb_block:2' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: two honeycomb blocks, one per grid, cost eight honeycombs and leave one spare.`)
      return
    }

    if (testWorkbenchSnowLayers) {
      await receiveFurnaceMaterial('snowball', 16, 37, true)
      let live = await action(await open(), 38, 0, 0)
      for (const cell of [2, 3, 5, 6]) {
        for (let count = 0; count < 4; count++) live = await action(live, cell, 0, 1)
      }
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[0]), 'snow_block:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 44: 'snow_block:4' })
      const stage = async (window, cells) => {
        let view = await action(window, 45, 0, 0)
        for (const cell of cells) view = await action(view, cell, 0, 1)
        return action(view, 45, 0, 0)
      }
      live = await stage(await open(), [1, 4, 7])
      assert.equal(itemName(live.items[0]), null, 'vertical snow blocks cannot preview layers')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 44: 'snow_block:4' })
      live = await stage(await open(), [7, 8, 9])
      assert.equal(itemName(live.items[0]), 'snow:6')
      live = await action(live, 0, 2, 7)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 43: 'snow:6', 44: 'snow_block:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: sixteen snowballs craft four blocks, then three blocks make six layers with one block left.`)
      return
    }

    if (testWorkbenchFishingRod) {
      await receiveFurnaceMaterial('stick', 7, 37, true)
      await receiveFurnaceMaterial('string', 5, 38, true)
      const stage = async (window, sticks, strings) => {
        let view = await action(window, 38, 0, 0)
        for (const cell of sticks) view = await action(view, cell, 0, 1)
        view = await action(view, 38, 0, 0)
        view = await action(view, 39, 0, 0)
        for (const cell of strings) view = await action(view, cell, 0, 1)
        return action(view, 39, 0, 0)
      }
      let live = await stage(await open(), [3, 5, 7], [6, 8])
      assert.equal(itemName(live.items[0]), null, 'a displaced thread cannot preview the rod')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'stick:7', 38: 'string:5' })
      for (const [sticks, strings, hotbar] of [[[3, 5, 7], [6, 9], 8], [[1, 5, 9], [4, 7], 7]]) {
        live = await stage(await open(), sticks, strings)
        assert.equal(itemName(live.items[0]), 'fishing_rod:1')
        live = await action(live, 0, 2, hotbar)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'stick:1', 38: 'string:1', 43: 'fishing_rod:1', 44: 'fishing_rod:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: both mirrored rod crafts yield two separate rods; shifted string is rejected.`)
      return
    }

    if (testWorkbenchSlimeStorage) {
      await receiveFurnaceMaterial('slime_ball', 19, 37, true)
      let live = await action(await open(), 38, 0, 0)
      for (let cell = 1; cell <= 8; cell++) {
        live = await action(live, cell, 0, 1)
        live = await action(live, cell, 0, 1)
      }
      assert.equal(itemName(live.items[0]), null, 'eight filled cells cannot preview a storage block')
      live = await action(live, 9, 0, 1)
      live = await action(live, 9, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[0]), 'slime_block:1')
      live = await action(live, 0, 1, 0)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'slime_ball:1', 44: 'slime_block:2' })

      await perform(44, {}, true,
        { 36: 'cobblestone:9', 37: 'slime_ball:1', cursor: 'slime_block:2' }, 'lift two crafted blocks')
      await perform(4, { mouseButton: 1 }, true,
        { 0: 'slime_ball:9', 4: 'slime_block:1', 36: 'cobblestone:9', 37: 'slime_ball:1', cursor: 'slime_block:1' },
        'preview one block in the personal grid')
      await perform(44, {}, true,
        { 0: 'slime_ball:9', 4: 'slime_block:1', 36: 'cobblestone:9', 37: 'slime_ball:1', 44: 'slime_block:1' },
        'retain the second block')
      await perform(0, { mode: 1 }, true, { 36: 'cobblestone:9', 37: 'slime_ball:10', 44: 'slime_block:1' },
        'restore nine balls in personal grid without consuming the spare block')

      live = await action(await open(), 45, 0, 0)
      live = await action(live, 7, 0, 0)
      assert.equal(itemName(live.items[0]), 'slime_ball:9')
      live = await action(live, 0, 1, 0)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'slime_ball:19' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: nineteen balls make two blocks with one spare, and both grids recover every ball.`)
      return
    }

    if (testWorkbenchMagmaBlock) {
      await receiveFurnaceMaterial('blaze_powder', 9, 37, true)
      await receiveFurnaceMaterial('slime_ball', 9, 38, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'blaze_powder:9' }, 'lift trusted blaze powder')
      await personal(4, {}, { 4: 'blaze_powder:9', cursor: null }, 'stage powder in personal grid')
      await personal(38, {}, { 38: null, cursor: 'slime_ball:9' }, 'lift trusted slime balls')
      await personal(1, {}, { 0: 'magma_cream:1', 1: 'slime_ball:9', cursor: null }, 'preview genuine magma cream')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 4: null, 44: 'magma_cream:9' }, 'craft nine magma cream')
      await personal(44, {}, { 44: null, cursor: 'magma_cream:9' }, 'lift freshly crafted cream')
      for (let cell = 1; cell <= 4; cell++) {
        const expected = { [cell]: 'magma_cream:1', cursor: `magma_cream:${9 - cell}` }
        if (cell === 4) expected[0] = 'magma_block:1'
        await personal(cell, { mouseButton: 1 }, expected, 'form the complete personal square')
      }
      await personal(44, {}, { 44: 'magma_cream:5', cursor: null }, 'return spare personal ingredients')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 43: 'magma_block:1' },
        'craft the first magma block in inventory')
      let live = await action(await open(), 45, 0, 0)
      for (const cell of [5, 6, 8]) live = await action(live, cell, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'three cream cannot preview magma block')
      live = await action(live, 9, 0, 1)
      live = await action(live, 45, 0, 0)
      assert.equal(itemName(live.items[0]), 'magma_block:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 43: 'magma_block:2', 44: 'magma_cream:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: real magma cream becomes two magma blocks, one per grid, and leaves one cream.`)
      return
    }

    if (testWorkbenchBrickMasonry) {
      const prefix = resinMasonry === null ? '' : 'resin_'
      const brick = `${prefix}brick`
      const block = `${prefix}bricks`
      if (resinMasonry !== null && state.version === '1.16.5') {
        assert.equal(state.bot.registry.itemsByName[brick], undefined)
        assert.equal(state.bot.registry.itemsByName[block], undefined)
        assertFurnaceGround()
        console.log('PASS 1.16.5: resin masonry has no native ingredients or output.')
        return
      }
      await receiveFurnaceMaterial(brick, 28, 37, true)
      let live = await action(await open(), 38, 0, 0)
      for (const cell of [1, 2, 4, 5]) {
        for (let count = 0; count < 7; count++) live = await action(live, cell, 0, 1)
      }
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[0]), `${block}:1`)
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 44: `${block}:7` })

      const { cells, output: ordinaryOutput } = brickMasonryRecipes[brickMasonry]
      const output = `${prefix}${ordinaryOutput}`
      live = await action(await open(), 45, 0, 0)
      for (const cell of cells) live = await action(live, cell, 0, 1)
      live = await action(live, 45, 0, 0)
      assert.equal(itemName(live.items[0]), output)
      live = await action(live, 0, 2, 7)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 43: output, 44: `${block}:${7 - cells.length}` })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: seven crafted brick blocks supply ${output} with the exact spare blocks returned.`)
      return
    }

    if (testWorkbenchBrickShapes) {
      await receiveFurnaceMaterial('brick', 9, 37, true)
      const stage = async (window, cells) => {
        let view = await action(window, 38, 0, 0)
        for (const cell of cells) view = await action(view, cell, 0, 1)
        return action(view, 38, 0, 0)
      }
      let live = await stage(await open(), [2, 4, 6])
      assert.equal(itemName(live.items[0]), null, 'inverted pot must not preview')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'brick:9' })
      live = await stage(await open(), [4, 6, 8])
      assert.equal(itemName(live.items[0]), 'flower_pot:1')
      live = await action(live, 0, 2, 8)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'brick:6', 44: 'flower_pot:1' })
      live = await stage(await open(), [5, 6, 8, 9])
      assert.equal(itemName(live.items[0]), 'bricks:1')
      live = await action(live, 0, 2, 7)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'brick:2', 43: 'bricks:1', 44: 'flower_pot:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted V and square craft a flower pot and brick block; exactly seven bricks spent.`)
      return
    }

    if (testWorkbenchChest) {
      await receiveFurnaceMaterial('oak_log', 3, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'oak_log:3' }, 'lift three trusted logs')
      await personal(1, {}, { 0: 'oak_planks:4', 1: 'oak_log:3', cursor: null }, 'make ordinary plank preview')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'oak_planks:12' }, 'craft twelve trusted planks')
      const stage = async (view, correct) => {
        const cells = [1, 2, 3, 4, 6, 7, 8, 9]
        view = await action(view, 45, 0, 0)
        for (const cell of correct ? cells : cells.slice(0, -1)) view = await action(view, cell, 0, 1)
        view = await action(view, 45, 0, 0)
        if (!correct) {
          view = await action(view, 37, 0, 0)
          view = await action(view, 9, 0, 1)
          view = await action(view, 37, 0, 0)
        }
        return view
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'mixed cobble and plank ring must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 44: 'oak_planks:12' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'chest:1', 'ordinary hollow plank ring must preview')
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'chest:1')
      live = await action(live, 0, 0, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 43: 'chest:1', 44: 'oak_planks:4' })
      if (testTrappedChest) {
        await receiveFurnaceMaterial('iron_ingot', 2, 37, true)
        await receiveFurnaceMaterial('stick', 2, 38, true)
        live = await open()
        for (const [slot, cell] of [[38, 3], [39, 6], [45, 9]]) {
          live = await action(live, slot, 0, 0)
          live = await action(live, cell, 0, 1)
          live = await action(live, slot, 0, 0)
        }
        assert.equal(itemName(live.items[0]), 'tripwire_hook:2')
        live = await action(live, 0, 1, 0)
        await close(live)
        assert.deepEqual(liveState(), {
          36: 'cobblestone:9', 37: 'iron_ingot:1', 38: 'stick:1',
          42: 'tripwire_hook:2', 43: 'chest:1', 44: 'oak_planks:3'
        })
        await personal(43, {}, { 43: null, cursor: 'chest:1' }, 'lift the 3x3 chest')
        await personal(4, {}, { 4: 'chest:1', cursor: null }, 'place chest in diagonal cell')
        await personal(36, {}, { 36: null, cursor: 'cobblestone:9' }, 'lift wrong second material')
        await personal(1, {}, { 1: 'cobblestone:9', cursor: null }, 'mixed wrong material must not preview')
        await personal(1, {}, { 1: null, cursor: 'cobblestone:9' }, 'recover wrong material')
        await personal(36, {}, { 36: 'cobblestone:9', cursor: null }, 'restore original cobblestone stack')
        await personal(42, {}, { 42: null, cursor: 'tripwire_hook:2' }, 'lift the 3x3 hooks')
        await personal(1, {}, { 0: 'trapped_chest:1', 1: 'tripwire_hook:2', cursor: null }, 'diagonal shapeless result')
        await personal(0, { mode: 1 }, { 0: null, 1: 'tripwire_hook:1', 4: null, 43: 'trapped_chest:1' },
          'craft one trapped chest and retain spare hook')
        await perform(0, { mode: 1 }, false, liveState(), 'empty result replay must not craft')
        await personal(1, {}, { 1: null, cursor: 'tripwire_hook:1' }, 'recover spare hook')
        await personal(42, {}, { 42: 'tripwire_hook:1', cursor: null }, 'store spare hook')
        assert.deepEqual(liveState(), {
          36: 'cobblestone:9', 37: 'iron_ingot:1', 38: 'stick:1',
          42: 'tripwire_hook:1', 43: 'trapped_chest:1', 44: 'oak_planks:3'
        })
        console.log(`PASS ${state.version}: genuine crafted chest and hook make one shapeless trapped chest; wrong input and replay preserve counts.`)
      }
      assertFurnaceGround()
      console.log(`PASS ${state.version}: real 2x2 planks feed one 3x3 chest; mixed cobble, replay and cursor-close preserve every item.`)
      return
    }

    if (testWorkbenchTripwire) {
      await receiveFurnaceMaterial('oak_log', 1, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'oak_log:1' }, 'lift a received log')
      await personal(1, {}, { 0: 'oak_planks:4', 1: 'oak_log:1', cursor: null }, 'make ordinary plank preview')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'oak_planks:4' }, 'craft four trusted planks')
      await receiveFurnaceMaterial('stick', 3, 37, true)
      const stage = async (view, correct) => {
        for (const [slot, cell] of [[37, correct ? 3 : 9], [38, 6], [45, correct ? 9 : 3]]) {
          view = await action(view, slot, 0, 0)
          view = await action(view, cell, 0, 1)
          view = await action(view, cell, 0, 1)
          view = await action(view, slot, 0, 0)
        }
        return view
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'reversed vertical order must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'iron_ingot:3', 37: 'stick:3', 44: 'oak_planks:4' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'tripwire_hook:2', 'correct translated column must preview')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[44]), 'tripwire_hook:4')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'iron_ingot:1', 37: 'stick:1', 43: 'tripwire_hook:4', 44: 'oak_planks:2' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: true 3x3 tripwire hooks use crafted planks, exact ordered materials and two conserved output batches.`)
      return
    }

    if (testWorkbenchNoteBlock) {
      await receiveFurnaceMaterial('oak_log', 2, 37, true)
      await receiveFurnaceMaterial('redstone', 2, 38, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'oak_log:2' }, 'lift two logs')
      await personal(1, {}, { 0: 'oak_planks:4', 1: 'oak_log:2', cursor: null }, 'preview planks')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'oak_planks:8' }, 'make eight trusted planks')
      const stage = async (live, correct) => {
        live = await action(live, 45, 0, 0)
        for (const cell of [1, 2, 3, 4, 6, 7, 8, correct ? 9 : 5]) {
          live = await action(live, cell, 0, 1)
        }
        live = await action(live, 39, 0, 0)
        live = await action(live, correct ? 5 : 9, 0, 1)
        return action(live, 39, 0, 0)
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'corner dust must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 38: 'redstone:2', 44: 'oak_planks:8' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'note_block:1', 'correct note block must preview')
      live = await action(live, 0, 2, 4)
      assert.equal(itemName(live.items[41]), 'note_block:1')
      assert.equal(itemName(live.items[0]), null)
      await verifyCursor(live, null)
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 38: 'redstone:1', 40: 'note_block:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: eight 2×2-crafted planks surround center dust, yielding exactly one note block into the numbered hotbar slot.`)
      return
    }

    if (testWorkbenchConcrete) {
      for (const [ingredient, count, slot] of [
        ['sand', 9, 37], ['gravel', 9, 38], ['red_dye', 3, 39], ['blue_dye', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [2, 4, 8, 9])
      live = await stage(live, 39, [3, 5, 6])
      live = await stage(live, 40, [1, 7])
      assert.equal(itemName(live.items[0]), null, 'a second dye cannot replace a gravel cell')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, color, sandCells, gravelCells] of [
        [40, 'red', [2, 4, 8, 9], [3, 5, 6, 7]],
        [41, 'blue', [3, 5, 6, 7], [2, 4, 8, 9]]
      ]) {
        live = await stage(await open(), 38, sandCells)
        live = await stage(live, 39, gravelCells)
        live = await stage(live, source, [1])
        assert.equal(itemName(live.items[0]), `${color}_concrete_powder:8`)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'sand:1', 38: 'gravel:1', 39: 'red_dye:2',
        40: 'blue_dye:1', 43: 'blue_concrete_powder:8', 44: 'red_concrete_powder:8' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: powder preserves dye, ignores ingredient order, and rejects incorrect counts.`)
      return
    }

    if (testWorkbenchDirectDye) {
      for (const [ingredient, count, slot] of [
        ['glass', 7, 37], ['terracotta', 9, 38], ['red_dye', 2, 39], ['blue_dye', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [4, 5, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), 'glass_pane:16')
      await close(await action(live, 0, 1, 0))
      const ring = [1, 2, 3, 4, 6, 7, 8, 9]
      live = await stage(await open(), 45, ring.slice(0, 7))
      live = await stage(live, 39, [9])
      live = await stage(live, 40, [5])
      assert.equal(itemName(live.items[0]), null, 'terracotta cannot replace a clear pane in the ring')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, dye, output] of [[45, 40, 'red_stained_glass_pane:8'], [39, 41, 'blue_terracotta:8']]) {
        live = await stage(await open(), source, ring)
        live = await stage(live, dye, [5])
        assert.equal(itemName(live.items[0]), output)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glass:1', 38: 'terracotta:1', 39: 'red_dye:1',
        40: 'blue_dye:1', 42: 'blue_terracotta:8', 43: 'red_stained_glass_pane:8', 44: 'glass_pane:8' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: real clear panes and terracotta dye directly in separate exact rings.`)
      return
    }

    if (testWorkbenchStainedGlass) {
      for (const [ingredient, count, slot] of [
        ['glass', 17, 37], ['red_dye', 2, 38], ['blue_dye', 2, 39]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      const ring = [1, 2, 3, 4, 6, 7, 8, 9]
      for (const [dye, color] of [[39, 'red'], [40, 'blue']]) {
        let live = await stage(await open(), 38, ring)
        assert.equal(itemName(live.items[0]), null, 'the empty dye center must not preview')
        live = await stage(live, dye, [5])
        assert.equal(itemName(live.items[0]), `${color}_stained_glass:8`)
        await close(await action(live, 0, 1, 0))
      }
      let live = await stage(await open(), 45, [1, 2, 3, 4, 5])
      live = await stage(live, 44, [6])
      assert.equal(itemName(live.items[0]), null, 'stained panes must not mix colors')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, color] of [[45, 'red'], [44, 'blue']]) {
        live = await stage(await open(), source, [4, 5, 6, 7, 8, 9])
        assert.equal(itemName(live.items[0]), `${color}_stained_glass_pane:16`)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glass:1', 38: 'red_dye:1', 39: 'blue_dye:1',
        41: 'blue_stained_glass_pane:16', 42: 'red_stained_glass_pane:16', 43: 'blue_stained_glass:2', 44: 'red_stained_glass:2' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: dye fixes each glass and pane color, and a mixed-color pane is refused.`)
      return
    }

    if (testWorkbenchPolishedStone) {
      const rough = ['granite', 'diorite', 'andesite']
      for (const [i, name] of rough.entries()) await receiveFurnaceMaterial(name, 5, 37 + i, true)
      const inputRemainders = count => Object.fromEntries(rough.map((name, i) => [37 + i, `${name}:${count}`]))
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      const baseline = { 36: 'cobblestone:9', ...inputRemainders(5) }
      let live = await stage(await open(), 38, [5, 6, 8])
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'mixed shifted square must not preview')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), baseline, 'rejected square must return all ingredients')
      for (const [i, name] of rough.entries()) {
        live = await stage(await open(), 38 + i, [5, 6, 8, 9])
        assert.equal(itemName(live.items[0]), `polished_${name}:4`)
        live = await action(live, 0, 1, 0)
        await close(await action(live, 0, 1, 0, false))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', ...inputRemainders(1),
        42: 'polished_andesite:4', 43: 'polished_diorite:4', 44: 'polished_granite:4' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted workbench stone palettes craft exactly four; mixed palette and repeated output rejected.`)
      return
    }

    if (testWorkbenchQuartzMasonry) {
      await receiveFurnaceMaterial('quartz_block', 10, 37, true)
      await receiveFurnaceMaterial('smooth_quartz', 10, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [1, 2])
      live = await stage(live, 39, [3])
      assert.equal(itemName(live.items[0]), null, 'smooth and ordinary quartz must not mix')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, prefix] of [[38, 'quartz'], [39, 'smooth_quartz']]) {
        for (const [cells, product] of [[[7, 8, 9], 'slab:6'], [[3, 5, 6, 7, 8, 9], 'stairs:4']]) {
          live = await stage(await open(), source, cells)
          assert.equal(itemName(live.items[0]), `${prefix}_${product}`)
          await close(await action(live, 0, 1, 0))
        }
      }
      live = await stage(await open(), 45, [5, 8])
      assert.equal(itemName(live.items[0]), 'chiseled_quartz_block:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'quartz_block:1', 38: 'smooth_quartz:1',
        40: 'chiseled_quartz_block:1', 41: 'smooth_quartz_stairs:4', 42: 'smooth_quartz_slab:6',
        43: 'quartz_stairs:4', 44: 'quartz_slab:4' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: quartz and smooth quartz shape separately, and two crafted quartz slabs make a chiseled block.`)
      return
    }

    if (testWorkbenchNetherMasonry) {
      await receiveFurnaceMaterial('nether_bricks', 16, 37, true)
      await receiveFurnaceMaterial('red_nether_bricks', 16, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [1, 2])
      live = await stage(live, 39, [3])
      assert.equal(itemName(live.items[0]), null, 'mixed masonry finishes must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, prefix] of [[38, 'nether_brick'], [39, 'red_nether_brick']]) {
        for (const [cells, product] of [
          [[7, 8, 9], 'slab:6'], [[3, 5, 6, 7, 8, 9], 'stairs:4'], [[4, 5, 6, 7, 8, 9], 'wall:6']
        ]) {
          live = await stage(await open(), source, cells)
          assert.equal(itemName(live.items[0]), `${prefix}_${product}`)
          await close(await action(live, 0, 1, 0))
        }
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'nether_bricks:1', 38: 'red_nether_bricks:1',
        39: 'red_nether_brick_wall:6', 40: 'red_nether_brick_stairs:4', 41: 'red_nether_brick_slab:6',
        42: 'nether_brick_wall:6', 43: 'nether_brick_stairs:4', 44: 'nether_brick_slab:6' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: six Nether brick shapes preserve their finishes and leave one full block of each.`)
      return
    }

    if (testWorkbenchRawBlackstone) {
      await receiveFurnaceMaterial('blackstone', 16, 37, true)
      await receiveFurnaceMaterial('polished_blackstone', 2, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [4, 5, 6, 7, 8])
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'raw and polished blackstone cannot form one wall')
      await close(await action(live, 0, 1, 0, false))
      for (const [cells, output] of [
        [[7, 8, 9], 'blackstone_slab:6'],
        [[3, 5, 6, 7, 8, 9], 'blackstone_stairs:4'],
        [[4, 5, 6, 7, 8, 9], 'blackstone_wall:6']
      ]) {
        live = await stage(await open(), 38, cells)
        assert.equal(itemName(live.items[0]), output)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'blackstone:1', 38: 'polished_blackstone:2',
        42: 'blackstone_wall:6', 43: 'blackstone_stairs:4', 44: 'blackstone_slab:6'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: three native raw blackstone finishes and exact paid quantities.`)
      return
    }

    if (testWorkbenchBlackstoneFinishes) {
      await receiveFurnaceMaterial('polished_blackstone', 7, 37, true)
      await receiveFurnaceMaterial('polished_blackstone_bricks', 16, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [1, 4, 5, 7, 8])
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'mixed polished and brick stair inputs must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, cells, output] of [
        [38, [1, 4, 5, 7, 8, 9], 'polished_blackstone_stairs:4'],
        [39, [3, 5, 6, 7, 8, 9], 'polished_blackstone_brick_stairs:4'],
        [39, [7, 8, 9], 'polished_blackstone_brick_slab:6'],
        [39, [4, 5, 6, 7, 8, 9], 'polished_blackstone_brick_wall:6']
      ]) {
        live = await stage(await open(), source, cells)
        assert.equal(itemName(live.items[0]), output)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'polished_blackstone:1', 38: 'polished_blackstone_bricks:1',
        41: 'polished_blackstone_brick_wall:6', 42: 'polished_blackstone_brick_slab:6',
        43: 'polished_blackstone_brick_stairs:4', 44: 'polished_blackstone_stairs:4'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: four polished blackstone and brick finishes with exact debits.`)
      return
    }

    if (testWorkbenchPolishedBlackstone) {
      await receiveFurnaceMaterial('blackstone', 9, 37, true)
      await receiveFurnaceMaterial('polished_blackstone', 16, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [1, 2, 4])
      live = await stage(live, 39, [5])
      assert.equal(itemName(live.items[0]), null, 'raw and polished blackstone cannot form one square')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, cells, output] of [
        [38, [5, 6, 8, 9], 'polished_blackstone:4'],
        [39, [2, 3, 5, 6], 'polished_blackstone_bricks:4'],
        [39, [7, 8, 9], 'polished_blackstone_slab:6'],
        [39, [4, 5, 6, 7, 8, 9], 'polished_blackstone_wall:6'],
        [44, [5, 8], 'chiseled_polished_blackstone:1']
      ]) {
        live = await stage(await open(), source, cells)
        assert.equal(itemName(live.items[0]), output)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'blackstone:5', 38: 'polished_blackstone:7',
        41: 'chiseled_polished_blackstone:1', 42: 'polished_blackstone_wall:6',
        43: 'polished_blackstone_slab:4', 44: 'polished_blackstone_bricks:4'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: five exact polished blackstone masonry outputs, with mixed input refused.`)
      return
    }

    if (testWorkbenchRawTuffFinishes) {
      if (state.version === '1.16.5') {
        assert.equal(state.bot.registry.itemsByName.tuff, undefined)
        assertFurnaceGround()
        console.log('PASS 1.16.5: raw tuff has no native inventory ID.')
        return
      }
      await receiveFurnaceMaterial('tuff', 13, 37, true)
      await receiveFurnaceMaterial('polished_tuff', 2, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [3, 5, 6, 7, 8])
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'raw and polished tuff must not form one staircase')
      await close(await action(live, 0, 1, 0, false))
      for (const [cells, output] of [
        [[3, 5, 6, 7, 8, 9], 'tuff_stairs:4'],
        [[4, 5, 6, 7, 8, 9], 'tuff_wall:6']
      ]) {
        live = await stage(await open(), 38, cells)
        assert.equal(itemName(live.items[0]), output)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'tuff:1', 38: 'polished_tuff:2', 43: 'tuff_wall:6', 44: 'tuff_stairs:4'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: raw tuff stair and wall exact counts; the polished substitute is refused.`)
      return
    }

    if (testWorkbenchTuffFinishes) {
      if (state.version === '1.16.5') {
        assert.equal(state.bot.registry.itemsByName.polished_tuff, undefined)
        assert.equal(state.bot.registry.itemsByName.tuff_bricks, undefined)
        assertFurnaceGround()
        console.log('PASS 1.16.5: polished tuff and tuff bricks have no native inventory IDs.')
        return
      }
      await receiveFurnaceMaterial('polished_tuff', 16, 37, true)
      await receiveFurnaceMaterial('tuff_bricks', 13, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [1, 4, 5, 7, 8])
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'mixed polished and brick stair inputs must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, cells, output] of [
        [38, [1, 4, 5, 7, 8, 9], 'polished_tuff_stairs:4'],
        [38, [4, 5, 6, 7, 8, 9], 'polished_tuff_wall:6'],
        [38, [7, 8, 9], 'polished_tuff_slab:6'],
        [39, [3, 5, 6, 7, 8, 9], 'tuff_brick_stairs:4'],
        [39, [1, 2, 3, 4, 5, 6], 'tuff_brick_wall:6']
      ]) {
        live = await stage(await open(), source, cells)
        assert.equal(itemName(live.items[0]), output)
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null)
        await close(live)
      }
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'polished_tuff:1', 38: 'tuff_bricks:1', 40: 'tuff_brick_wall:6',
        41: 'tuff_brick_stairs:4', 42: 'polished_tuff_slab:6', 43: 'polished_tuff_wall:6', 44: 'polished_tuff_stairs:4'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: five exact polished/brick tuff finishes and no mixed staircase.`)
      return
    }

    if (testWorkbenchTuff) {
      if (state.version === '1.16.5') {
        assert.equal(state.bot.registry.itemsByName.tuff, undefined)
        assertFurnaceGround()
        console.log('PASS 1.16.5: tuff has no native inventory ID.')
        return
      }
      await receiveFurnaceMaterial('tuff', 8, 37, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [5, 6, 8, 9])
      assert.equal(itemName(live.items[0]), 'polished_tuff:4')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 38, [4, 5, 6])
      assert.equal(itemName(live.items[0]), 'tuff_slab:6')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 44, [8, 9])
      assert.equal(itemName(live.items[0]), null, 'a horizontal tuff slab pair cannot be chiseled')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 44, [5, 8])
      assert.equal(itemName(live.items[0]), 'chiseled_tuff:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'tuff:1', 42: 'chiseled_tuff:1',
        43: 'tuff_slab:4', 44: 'polished_tuff:4'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: tuff square, paid slabs and chiseled vertical pair debit exactly.`)
      return
    }

    if (testWorkbenchChiseled) {
      for (const [ingredient, slot] of [['stone_bricks', 37], ['sandstone', 38], ['red_sandstone', 39]]) {
        await receiveFurnaceMaterial(ingredient, 4, slot, true)
      }
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      for (const [source, craftedSlot, slab, output] of [
        [38, 45, 'stone_brick_slab', 'chiseled_stone_bricks'],
        [39, 43, 'sandstone_slab', 'chiseled_sandstone'],
        [40, 41, 'red_sandstone_slab', 'chiseled_red_sandstone']
      ]) {
        let live = await stage(await open(), source, [1, 2, 3])
        assert.equal(itemName(live.items[0]), `${slab}:6`)
        await close(await action(live, 0, 1, 0))
        live = await stage(await open(), craftedSlot, [8, 9])
        assert.equal(itemName(live.items[0]), null, 'a horizontal pair cannot make chiseled masonry')
        await close(await action(live, 0, 1, 0, false))
        live = await stage(await open(), craftedSlot, [5, 8])
        assert.equal(itemName(live.items[0]), `${output}:1`)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 35: 'chiseled_red_sandstone:1', 36: 'cobblestone:9', 37: 'stone_bricks:1',
        38: 'sandstone:1', 39: 'red_sandstone:1', 40: 'red_sandstone_slab:4', 41: 'chiseled_sandstone:1',
        42: 'sandstone_slab:4', 43: 'chiseled_stone_bricks:1', 44: 'stone_brick_slab:4' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: three paid slab crafts supply their exact chiseled finishes and leave four slabs each.`)
      return
    }

    if (testWorkbenchMossy || testWorkbenchMossyBricks) {
      const brick = testWorkbenchMossyBricks
      const stone = brick ? 'stone_bricks' : 'cobblestone'
      const mossy = brick ? 'mossy_stone_bricks' : 'mossy_cobblestone'
      const finish = brick ? 'mossy_stone_brick' : mossy
      if (brick) await receiveFurnaceMaterial(stone, 17, 37, true)
      await receiveFurnaceMaterial('vine', 16, brick ? 38 : 37, true)
      let live = await open()
      live = await action(live, brick ? 38 : 37, 0, 0)
      live = await action(live, 1, 0, 0)
      assert.equal(itemName(live.items[0]), null, 'a bare masonry stack must not preview')
      live = await action(live, brick ? 39 : 38, 0, 0)
      live = await action(live, 9, 0, 0)
      assert.equal(itemName(live.items[0]), `${mossy}:1`)
      await close(await action(live, 0, 1, 0))
      const remainder = brick ? { 36: 'cobblestone:9', 37: 'stone_bricks:1' } : { 36: 'cobblestone:1' }
      assert.deepEqual(liveState(), { ...remainder, 44: `${mossy}:16` })
      for (const [cells, output] of [
        [[7, 8, 9], `${finish}_slab:6`],
        [[1, 4, 5, 7, 8, 9], `${finish}_stairs:4`],
        [[4, 5, 6, 7, 8, 9], `${finish}_wall:6`]
      ]) {
        live = await action(await open(), 45, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        live = await action(live, 45, 0, 0)
        assert.equal(itemName(live.items[0]), output)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { ...remainder, 41: `${finish}_wall:6`,
        42: `${finish}_stairs:4`, 43: `${finish}_slab:6`, 44: `${mossy}:1` })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: sixteen freshly mossed blocks supply slabs, stairs and walls with one block left.`)
      return
    }

    if (testWorkbenchStoneBricks) {
      await receiveFurnaceMaterial('stone', 17, 37, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [4, 5, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), null, 'raw stone cannot craft a stone-brick wall')
      await close(await action(live, 0, 1, 0, false))
      for (let i = 0; i < 4; i++) {
        live = await stage(await open(), 38, [5, 6, 8, 9])
        assert.equal(itemName(live.items[0]), 'stone_bricks:4')
        await close(await action(live, 0, 1, 0))
      }
      for (const [cells, output] of [
        [[7, 8, 9], 'stone_brick_slab:6'],
        [[3, 5, 6, 7, 8, 9], 'stone_brick_stairs:4'],
        [[4, 5, 6, 7, 8, 9], 'stone_brick_wall:6']
      ]) {
        live = await stage(await open(), 45, cells)
        assert.equal(itemName(live.items[0]), output)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'stone:1', 41: 'stone_brick_wall:6',
        42: 'stone_brick_stairs:4', 43: 'stone_brick_slab:6', 44: 'stone_bricks:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: sixteen freshly crafted bricks supply slabs, stairs and walls with one brick left.`)
      return
    }

    if (testWorkbenchClassicStairs) {
      for (const [ingredient, slot] of [['oak_planks', 37], ['birch_planks', 38], ['stone', 39]]) {
        await receiveFurnaceMaterial(ingredient, 7, slot, true)
      }
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      const left = [1, 4, 5, 7, 8, 9]
      const right = [3, 5, 6, 7, 8, 9]
      let live = await stage(await open(), 38, left.slice(0, 5))
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'mixed wooden stair materials cannot preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [slot, cells, output] of [
        [38, left, 'oak_stairs:4'], [39, right, 'birch_stairs:4'],
        [40, left, 'stone_stairs:4'], [37, right, 'cobblestone_stairs:4']
      ]) {
        live = await stage(await open(), slot, cells)
        assert.equal(itemName(live.items[0]), output)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:3', 37: 'oak_planks:1', 38: 'birch_planks:1', 39: 'stone:1',
        41: 'cobblestone_stairs:4', 42: 'stone_stairs:4', 43: 'birch_stairs:4', 44: 'oak_stairs:4' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: mirrored stairs preserve each wood or masonry material with exact debits.`)
      return
    }

    if (testWorkbenchHarvestBuild) {
      for (const [ingredient, count, slot] of [
        ['wheat', 10, 37], ['redstone', 5, 38], ['carved_pumpkin', 2, 39], ['torch', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells, spare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return spare ? action(live, source, 0, 0) : live
      }
      let live = await stage(await open(), 38, [1, 2, 3, 4, 5, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), 'hay_block:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 39, [2, 4, 6, 8])
      live = await stage(live, 45, [5], false)
      assert.equal(itemName(live.items[0]), 'target:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 40, [9])
      live = await stage(live, 41, [6])
      assert.equal(itemName(live.items[0]), null, 'the inverted lantern must not preview')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 40, [6])
      live = await stage(live, 41, [9])
      assert.equal(itemName(live.items[0]), 'jack_o_lantern:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'wheat:1', 38: 'redstone:1', 39: 'carved_pumpkin:1',
        40: 'torch:1', 43: 'jack_o_lantern:1', 44: 'target:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: a paid hay bale becomes a target, while a lantern only crafts pumpkin-above-torch.`)
      return
    }

    if (testWorkbenchExploration) {
      for (const [ingredient, count, slot] of [
        ['iron_ingot', 5, 37], ['redstone', 2, 38], ['paper', 9, 39], ['smooth_stone', 4, 40], ['stick', 7, 41]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells, spare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return spare ? action(live, source, 0, 0) : live
      }
      let live = await stage(await open(), 38, [2, 4, 6, 8])
      live = await stage(live, 39, [5])
      assert.equal(itemName(live.items[0]), 'compass:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 40, [1, 2, 3, 4, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), null, 'paper ring alone must not preview')
      live = await stage(live, 45, [5], false)
      assert.equal(itemName(live.items[0]), 'map:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 41, [1, 2, 3])
      assert.equal(itemName(live.items[0]), 'smooth_stone_slab:6')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 42, [1, 2, 3, 5, 7, 9])
      live = await stage(live, 44, [8])
      assert.equal(itemName(live.items[0]), 'armor_stand:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 38: 'redstone:1',
        39: 'paper:1', 40: 'smooth_stone:1', 41: 'stick:1', 42: 'armor_stand:1',
        43: 'smooth_stone_slab:5', 44: 'map:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: a paid compass becomes a blank map and a paid smooth slab becomes an armor stand.`)
      return
    }

    if (testWorkbenchBeacon) {
      for (const [ingredient, count, slot] of [
        ['glass', 6, 37], ['obsidian', 4, 38], ['nether_star', 2, 39], ['diamond', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      const shell = async () => stage(await stage(await open(), 38, [1, 2, 3, 4, 6]), 39, [7, 8, 9])
      let live = await stage(await shell(), 41, [5])
      assert.equal(itemName(live.items[0]), null, 'a diamond cannot replace the Nether star')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await shell(), 40, [5])
      assert.equal(itemName(live.items[0]), 'beacon:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glass:1', 38: 'obsidian:1',
        39: 'nether_star:1', 40: 'diamond:2', 44: 'beacon:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: the exact beacon shell takes a Nether star, refuses a diamond, and consumes no spares.`)
      return
    }

    if (testWorkbenchEnderChest) {
      for (const [ingredient, count, slot] of [
        ['obsidian', 9, 37], ['blaze_rod', 2, 38], ['ender_pearl', 2, 39]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells, spare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return spare ? action(live, source, 0, 0) : live
      }
      let live = await stage(await open(), 39, [1])
      assert.equal(itemName(live.items[0]), 'blaze_powder:2')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 45, [9])
      live = await stage(live, 40, [1])
      assert.equal(itemName(live.items[0]), 'ender_eye:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 38, [1, 2, 3, 4, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), null, 'the empty Ender chest center must not preview')
      live = await stage(live, 44, [5], false)
      assert.equal(itemName(live.items[0]), 'ender_chest:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'obsidian:1', 38: 'blaze_rod:1', 39: 'ender_pearl:1',
        43: 'ender_chest:1', 44: 'blaze_powder:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: rod to powder, powder and pearl to eye, and the crafted eye becomes one Ender chest.`)
      return
    }

    if (testWorkbenchWoodShops) {
      await receiveFurnaceMaterial('oak_planks', 15, 37, true)
      await receiveFurnaceMaterial('string', 3, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      for (let i = 0; i < 2; i++) {
        const live = await stage(await open(), 38, [7, 8, 9])
        assert.equal(itemName(live.items[0]), 'oak_slab:6')
        await close(await action(live, 0, 1, 0))
      }
      let live = await stage(await open(), 38, [1, 3, 4, 6, 7, 9])
      live = await stage(live, 45, [2])
      assert.equal(itemName(live.items[0]), null, 'one slab cannot fill both barrel cells')
      live = await stage(live, 45, [8])
      assert.equal(itemName(live.items[0]), 'barrel:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 45, [1, 3, 4, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), 'composter:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 38, [8, 9])
      live = await stage(live, 39, [5, 6])
      assert.equal(itemName(live.items[0]), 'loom:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'string:1',
        41: 'loom:1', 42: 'composter:1', 43: 'barrel:1', 44: 'oak_slab:3' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: a barrel and composter consume nine crafted slabs and a loom uses four ordered cells.`)
      return
    }

    if (testWorkbenchStations) {
      for (const [ingredient, count, slot] of [
        ['oak_planks', 13, 37], ['iron_ingot', 3, 38], ['flint', 3, 39], ['paper', 3, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [4, 5, 7, 8])
      live = await stage(live, 39, [1])
      live = await stage(live, 40, [2])
      assert.equal(itemName(live.items[0]), null, 'mixed top ingredients must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, offset, output] of [
        [39, 0, 'smithing_table:1'], [40, 1, 'fletching_table:1'], [41, 0, 'cartography_table:1']
      ]) {
        live = await stage(await open(), 38, [4, 5, 7, 8].map(slot => slot + offset))
        live = await stage(live, source, [1 + offset, 2 + offset])
        assert.equal(itemName(live.items[0]), output)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'iron_ingot:1',
        39: 'flint:1', 40: 'paper:1', 42: 'cartography_table:1', 43: 'fletching_table:1', 44: 'smithing_table:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: three distinct workstation recipes and rejection of the mixed top row.`)
      return
    }

    if (testWorkbenchEndRod) {
      await receiveFurnaceMaterial('blaze_rod', 2, 37, true)
      await receiveFurnaceMaterial('popped_chorus_fruit', 2, 38, true)
      const stage = async (window, source, cell) => {
        let live = await action(window, source, 0, 0)
        live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, 6)
      live = await stage(live, 39, 3)
      assert.equal(itemName(live.items[0]), null, 'reversed ingredients must not craft')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 38, 6)
      live = await stage(live, 39, 9)
      assert.equal(itemName(live.items[0]), 'end_rod:4')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'blaze_rod:1',
        38: 'popped_chorus_fruit:1', 44: 'end_rod:4' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: four end rods require a blaze rod above popped chorus fruit, with exact inputs consumed.`)
      return
    }

    if (testWorkbenchRespawnAnchor) {
      for (const [ingredient, amount, slot] of [
        ['crying_obsidian', 7, 37], ['glowstone', 4, 38], ['obsidian', 2, 39], ['glowstone_dust', 4, 40]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      const outer = [1, 2, 3, 7, 8, 9]
      const middle = [4, 5, 6]
      let live = await stage(await open(), 38, outer.slice(0, -1))
      live = await stage(live, 40, [9])
      live = await stage(live, 39, middle)
      assert.equal(itemName(live.items[0]), null, 'ordinary obsidian cannot fill an outer slot')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 38, outer)
      live = await stage(live, 41, middle)
      assert.equal(itemName(live.items[0]), null, 'glowstone dust cannot fill the middle row')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 38, outer)
      live = await stage(live, 39, middle)
      assert.equal(itemName(live.items[0]), 'respawn_anchor:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null, 'consumed inputs cannot produce another anchor')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'crying_obsidian:1', 38: 'glowstone:1',
        39: 'obsidian:2', 40: 'glowstone_dust:4', 44: 'respawn_anchor:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: respawn anchor recipe consumes exactly six crying obsidian and three glowstone in the crafting grid.`)
      return
    }

    if (testWorkbenchGlowFrame) {
      const modern = state.version !== '1.16.5'
      for (const [ingredient, amount, slot] of [
        ['stick', 9, 37], ['leather', 2, 38], ['ink_sac', 2, 39]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      if (modern) await receiveFurnaceMaterial('glow_ink_sac', 2, 40, true)
      const stage = async (window, source, cells, spare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return spare ? action(live, source, 0, 0) : live
      }
      let live = await stage(await open(), 38, [1, 2, 3, 4, 6, 7, 8, 9])
      live = await stage(live, 39, [5])
      assert.equal(itemName(live.items[0]), 'item_frame:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 45, [9], false)
      live = await stage(live, 40, [1])
      assert.equal(itemName(live.items[0]), null, 'ordinary ink cannot substitute for glow ink')
      await close(await action(live, 0, 1, 0, false))
      if (modern) {
        live = await stage(await open(), 41, [1])
        live = await stage(live, 45, [9], false)
        assert.equal(itemName(live.items[0]), 'glow_item_frame:1')
        live = await action(live, 0, 1, 0)
        assert.equal(itemName(live.items[0]), null, 'same inputs cannot be charged twice')
        await close(live)
      } else {
        assert.equal(state.bot.registry.itemsByName.glow_ink_sac, undefined)
        assert.equal(state.bot.registry.itemsByName.glow_item_frame, undefined)
      }
      assert.deepEqual(liveState(), modern
        ? { 36: 'cobblestone:9', 37: 'stick:1', 38: 'leather:1', 39: 'ink_sac:2',
            40: 'glow_ink_sac:1', 44: 'glow_item_frame:1' }
        : { 36: 'cobblestone:9', 37: 'stick:1', 38: 'leather:1', 39: 'ink_sac:2', 44: 'item_frame:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: glow item frame exact native result and debit (or legacy absence).`)
      return
    }

    if (testWorkbenchDisplays) {
      for (const [ingredient, count, slot] of [
        ['stick', 17, 37], ['leather', 2, 38], ['white_wool', 2, 39], ['oak_planks', 9, 40], ['diamond', 2, 41]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      const ring = [1, 2, 3, 4, 6, 7, 8, 9]
      let live = await stage(await open(), 38, ring)
      live = await stage(live, 42, [5])
      assert.equal(itemName(live.items[0]), null, 'sticks and a diamond cannot substitute for a jukebox')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, center, output] of [
        [38, 39, 'item_frame:1'], [38, 40, 'painting:1'], [41, 42, 'jukebox:1']
      ]) {
        live = await stage(await open(), source, ring)
        live = await stage(live, center, [5])
        assert.equal(itemName(live.items[0]), output)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'stick:1', 38: 'leather:1', 39: 'white_wool:1',
        40: 'oak_planks:1', 41: 'diamond:1', 42: 'jukebox:1', 43: 'painting:1', 44: 'item_frame:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: frame, painting and jukebox each consume precisely their own materials.`)
      return
    }

    if (testWorkbenchEnchanting) {
      for (const [ingredient, count, slot] of [
        ['obsidian', 5, 37], ['diamond', 3, 38], ['book', 2, 39], ['iron_block', 4, 40], ['iron_ingot', 5, 41]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [5, 7, 8, 9])
      live = await stage(live, 39, [4, 6])
      assert.equal(itemName(live.items[0]), null, 'without a book the table must not preview')
      live = await stage(live, 40, [2])
      assert.equal(itemName(live.items[0]), 'enchanting_table:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 41, [1, 2, 3])
      live = await stage(live, 42, [5, 7, 8, 9])
      assert.equal(itemName(live.items[0]), 'anvil:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'obsidian:1', 38: 'diamond:1', 39: 'book:1',
        40: 'iron_block:1', 41: 'iron_ingot:1', 43: 'anvil:1', 44: 'enchanting_table:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: exact recipes create one enchanting table and one anvil with all all ingredient spares intact.`)
      return
    }

    if (testWorkbenchLectern) {
      await receiveFurnaceMaterial('oak_planks', 10, 37, true)
      await receiveFurnaceMaterial('book', 4, 38, true)
      const stage = async (window, source, cells, spare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return spare ? action(live, source, 0, 0) : live
      }
      let live = await stage(await open(), 38, [7, 8, 9])
      assert.equal(itemName(live.items[0]), 'oak_slab:6')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 38, [1, 2, 3, 7, 8, 9])
      assert.equal(itemName(live.items[0]), null, 'the empty book row must not preview')
      live = await stage(live, 39, [4, 5, 6])
      assert.equal(itemName(live.items[0]), 'bookshelf:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 45, [1, 2, 3, 8])
      live = await stage(live, 44, [5], false)
      assert.equal(itemName(live.items[0]), 'lectern:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'book:1',
        43: 'lectern:1', 44: 'oak_slab:2' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: a freshly crafted bookshelf and four of six crafted slabs produce one lectern.`)
      return
    }

    if (testWorkbenchChiseledBookshelf) {
      for (const [ingredient, amount, slot] of [
        ['oak_planks', 7, 37], ['birch_planks', 7, 38]
      ]) await receiveFurnaceMaterial(ingredient, amount, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      for (const [source, slab] of [[38, 'oak_slab'], [39, 'birch_slab']]) {
        const slabMenu = await stage(await open(), source, [4, 5, 6])
        assert.equal(itemName(slabMenu.items[0]), slab + ':6')
        await close(await action(slabMenu, 0, 1, 0))
      }
      let live = await stage(await open(), 38, [1, 2, 3])
      live = await stage(live, 39, [7, 8, 9])
      live = await stage(live, 45, [4, 6])
      assert.equal(itemName(live.items[0]), null, 'eight ingredients must not preview')
      live = await stage(live, 44, [5])
      const unsupported = state.version === '1.16.5'
      assert.equal(itemName(live.items[0]), unsupported ? null : 'chiseled_bookshelf:1')
      live = await action(live, 0, 1, 0, !unsupported)
      assert.equal(itemName(live.items[0]), null, 'no repeat craft from the original ingredients')
      await close(live)
      assert.deepEqual(liveState(), unsupported
        ? { 36: 'cobblestone:9', 37: 'oak_planks:4', 38: 'birch_planks:4', 43: 'birch_slab:6', 44: 'oak_slab:6' }
        : { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'birch_planks:1', 42: 'chiseled_bookshelf:1',
            43: 'birch_slab:5', 44: 'oak_slab:4' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: chiseled bookshelf exact native result and debit (or legacy refusal).`)
      return
    }

    if (testWorkbenchDaylight) {
      for (const [ingredient, count, slot] of [
        ['oak_planks', 4, 37], ['glass', 4, 38], ['quartz', 4, 39]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [4, 5, 6])
      assert.equal(itemName(live.items[0]), 'oak_slab:6')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 39, [1, 2, 3])
      live = await stage(live, 40, [4, 5, 6])
      assert.equal(itemName(live.items[0]), null, 'the missing slab row must not preview')
      live = await stage(live, 45, [7, 8, 9])
      assert.equal(itemName(live.items[0]), 'daylight_detector:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'glass:1', 39: 'quartz:1',
        43: 'daylight_detector:1', 44: 'oak_slab:3' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: a six-slab craft supplies one exact daylight detector and leaves three spare slabs.`)
      return
    }

    if (testWorkbenchUtilityStone) {
      for (const [ingredient, count, slot] of [
        ['stone', 7, 37], ['stick', 3, 38], ['oak_planks', 3, 39], ['iron_ingot', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [7, 8, 9])
      assert.equal(itemName(live.items[0]), 'stone_slab:6')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 39, [4, 6])
      live = await stage(live, 40, [7, 9])
      assert.equal(itemName(live.items[0]), null, 'the empty slab cell must not preview')
      live = await stage(live, 45, [5])
      assert.equal(itemName(live.items[0]), 'grindstone:1')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 38, [4, 5, 6])
      live = await stage(live, 41, [2])
      assert.equal(itemName(live.items[0]), 'stonecutter:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'stone:1', 38: 'stick:1', 39: 'oak_planks:1',
        40: 'iron_ingot:1', 42: 'stonecutter:1', 43: 'grindstone:1', 44: 'stone_slab:5' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: a crafted stone slab becomes a grindstone, alongside one exact stonecutter.`)
      return
    }

    if (testWorkbenchComparator) {
      for (const [ingredient, count, slot] of [
        ['stone', 7, 37], ['smooth_stone', 4, 38], ['redstone_torch', 4, 39], ['quartz', 2, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      for (const [source, expected] of [[38, 'stone_slab:6'], [39, 'smooth_stone_slab:6']]) {
        const live = await stage(await open(), source, [7, 8, 9])
        assert.equal(itemName(live.items[0]), expected)
        await close(await action(live, 0, 1, 0))
      }
      let live = await stage(await open(), 38, [7, 8, 9])
      live = await stage(live, 40, [2, 4, 6])
      assert.equal(itemName(live.items[0]), null, 'comparator with missing quartz must not preview')
      live = await stage(live, 41, [5])
      assert.equal(itemName(live.items[0]), 'comparator:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'stone:1', 38: 'smooth_stone:1',
        39: 'redstone_torch:1', 40: 'quartz:1', 42: 'comparator:1', 43: 'smooth_stone_slab:6', 44: 'stone_slab:6' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: distinct stone slab rows and one exact comparator, preserving all spares.`)
      return
    }

    if (testWorkbenchWoodControls) {
      await receiveFurnaceMaterial('oak_planks', 4, 37, true)
      await receiveFurnaceMaterial('birch_planks', 4, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [8])
      live = await stage(live, 39, [9])
      assert.equal(itemName(live.items[0]), null, 'mixed wooden plates must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, cells, expected] of [
        [38, [8, 9], 'oak_pressure_plate:1'],
        [39, [5, 6], 'birch_pressure_plate:1'],
        [38, [9], 'oak_button:1'],
        [39, [1], 'birch_button:1']
      ]) {
        live = await stage(await open(), source, cells)
        assert.equal(itemName(live.items[0]), expected)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'birch_planks:1',
        41: 'birch_button:1', 42: 'oak_button:1', 43: 'birch_pressure_plate:1', 44: 'oak_pressure_plate:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: adjacent planks must match species and the selected species controls each result.`)
      return
    }

    if (testWorkbenchPressureControls) {
      for (const [ingredient, count, slot] of [
        ['stone', 4, 37], ['polished_blackstone', 4, 38], ['iron_ingot', 3, 39], ['gold_ingot', 3, 40]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (slot, cells) => {
        let live = await action(await open(), slot, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, slot, 0, 0)
      }
      let live = await stage(39, [2, 5])
      assert.equal(itemName(live.items[0]), null, 'a vertical blackstone pair must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const [source, cells, expected] of [
        [38, [8, 9], 'stone_pressure_plate:1'],
        [39, [5, 6], 'polished_blackstone_pressure_plate:1'],
        [40, [4, 5], 'heavy_weighted_pressure_plate:1'],
        [41, [1, 2], 'light_weighted_pressure_plate:1'],
        [38, [9], 'stone_button:1'],
        [39, [1], 'polished_blackstone_button:1']
      ]) {
        live = await stage(source, cells)
        assert.equal(itemName(live.items[0]), expected)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 34: 'polished_blackstone_button:1', 35: 'stone_button:1',
        36: 'cobblestone:9', 37: 'stone:1', 38: 'polished_blackstone:1', 39: 'iron_ingot:1', 40: 'gold_ingot:1',
        41: 'light_weighted_pressure_plate:1', 42: 'heavy_weighted_pressure_plate:1',
        43: 'polished_blackstone_pressure_plate:1', 44: 'stone_pressure_plate:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: four horizontal plate recipes and two one-block buttons preserve one of each ingredient.`)
      return
    }

    if (testWorkbenchMinecart) {
      await receiveFurnaceMaterial('iron_ingot', 11, 37, true)
      const stage = async cells => {
        let live = await action(await open(), 38, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, 38, 0, 0)
      }
      let live = await stage([4, 5, 6, 7, 9])
      assert.equal(itemName(live.items[0]), null, 'an upside-down minecart shape must not preview')
      await close(await action(live, 0, 1, 0, false))
      for (const cells of [[1, 3, 4, 5, 6], [4, 6, 7, 8, 9]]) {
        live = await stage(cells)
        assert.equal(itemName(live.items[0]), 'minecart:1')
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 43: 'minecart:1', 44: 'minecart:1' })
      assertFurnaceGround()
      if (testWorkbenchStorageMinecarts) {
        const benchAttachment = testWorkbenchTntMinecart ? 'tnt' : 'chest'
        const benchResult = benchAttachment + '_minecart:1'
        await receiveFurnaceMaterial(benchAttachment, 2, 38, true)
        const attachment = testWorkbenchTntMinecart ? 'tnt' : testWorkbenchFurnaceMinecart ? 'furnace' : 'hopper'
        const cartResult = attachment + '_minecart:1'
        if (!testWorkbenchTntMinecart) await receiveFurnaceMaterial(attachment, 2, 39, true)
        live = await open()
        live = await action(live, 45, 0, 0)
        live = await action(live, 9, 0, 0)
        live = await action(live, 39, 0, 0)
        live = await action(live, 1, 0, 1)
        live = await action(live, 39, 0, 0)
        assert.equal(itemName(live.items[0]), benchResult)
        await close(await action(live, 0, 1, 0))
        const personal = async (slot, options, changes) => {
          const expected = { ...liveState(), ...changes }
          for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
          await perform(slot, options, true, expected, 'storage cart transaction')
        }
        await personal(43, {}, { 43: null, cursor: 'minecart:1' })
        await personal(4, {}, { 4: 'minecart:1', cursor: null })
        if (testWorkbenchTntMinecart) {
          await personal(38, {}, { 38: null, cursor: 'tnt:1' })
          await personal(1, {}, { 1: 'tnt:1', 0: cartResult, cursor: null })
          await personal(0, { mode: 1 }, { 0: null, 1: null, 4: null, 43: cartResult })
          assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 43: cartResult, 44: benchResult })
          console.log(`PASS ${state.version}: TNT minecart recipe debits one cart and one TNT in both grids.`)
        } else {
          await personal(39, {}, { 39: null, cursor: `${attachment}:2` })
          await personal(1, { mouseButton: 1 }, { 1: `${attachment}:1`, 0: cartResult, cursor: `${attachment}:1` })
          await personal(39, {}, { 39: `${attachment}:1`, cursor: null })
          await personal(0, { mode: 1 }, { 0: null, 1: null, 4: null, 43: cartResult })
          assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 38: 'chest:1', 39: `${attachment}:1`,
            43: cartResult, 44: 'chest_minecart:1' })
        }
        assertFurnaceGround()
        if (testWorkbenchFurnaceMinecart) console.log(`PASS ${state.version}: furnace minecart personal recipe consumes one cart and one furnace.`)
      }
      console.log(`PASS ${state.version}: both minecart offsets craft a nonstacking result, while the inverted shape is refused.`)
      return
    }

    if (testWorkbenchRails) {
      for (const [ingredient, count, slot] of [
        ['iron_ingot', 19, 37], ['gold_ingot', 7, 38], ['stick', 5, 39], ['redstone', 3, 40],
        ['stone_pressure_plate', 2, 41], ['redstone_torch', 2, 42]
      ]) await receiveFurnaceMaterial(ingredient, count, slot, true)
      const stage = async (window, source, cells, returnSpare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return returnSpare ? action(live, source, 0, 0) : live
      }
      const sides = [1, 3, 4, 6, 7, 9]
      let live = await stage(await open(), 38, sides)
      live = await stage(live, 40, [5])
      live = await stage(live, 41, [8])
      assert.equal(itemName(live.items[0]), null, 'iron cannot substitute for powered rail gold')
      await close(await action(live, 0, 1, 0, false))
      for (const [metal, center, topAndBottom, expected] of [
        [38, 40, [], 'rail:16'],
        [39, 40, [[41, [8]]], 'powered_rail:6'],
        [38, 42, [[41, [8]]], 'detector_rail:6'],
        [38, 43, [[40, [2, 8]]], 'activator_rail:6']
      ]) {
        live = await stage(await open(), metal, sides)
        live = await stage(live, center, [5])
        for (const [source, cells] of topAndBottom) live = await stage(live, source, cells)
        assert.equal(itemName(live.items[0]), expected)
        await close(await action(live, 0, 1, 0))
      }
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 38: 'gold_ingot:1',
        39: 'stick:1', 40: 'redstone:1', 41: 'stone_pressure_plate:1', 42: 'redstone_torch:1',
        34: 'activator_rail:6', 35: 'detector_rail:6', 43: 'powered_rail:6', 44: 'rail:16' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: four exact rail recipes accept only their own ingredients.`)
      return
    }

    if (testWorkbenchShield) {
      for (const [ingredient, amount, slot] of [['oak_planks', 4, 37], ['birch_planks', 4, 38], ['iron_ingot', 2, 39]]) {
        await receiveFurnaceMaterial(ingredient, amount, slot, true)
      }
      const stage = async ironCell => {
        let live = await open()
        for (const [source, cells] of [[38, [1, 3, 5]], [39, [4, 6, 8]], [40, [ironCell]]]) {
          live = await action(live, source, 0, 0)
          for (const cell of cells) live = await action(live, cell, 0, 1)
          live = await action(live, source, 0, 0)
        }
        return live
      }
      let live = await stage(7)
      assert.equal(itemName(live.items[0]), null, 'wrong iron slot must not produce shield')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:4', 38: 'birch_planks:4', 39: 'iron_ingot:2' })
      live = await stage(2)
      assert.deepEqual(live.items.slice(1, 10).map(itemName),
        ['oak_planks:1', 'iron_ingot:1', 'oak_planks:1', 'birch_planks:1', 'oak_planks:1', 'birch_planks:1', null, 'birch_planks:1', null])
      console.log(`CONTROL ${state.version}: shield-craft mode=enabled; actual mixed planks and top iron staged after wrong-slot refusal.`)
      assert.equal(itemName(live.items[0]), 'shield:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'oak_planks:1', 38: 'birch_planks:1', 39: 'iron_ingot:1', 44: 'shield:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shield-craft mode=enabled; exact mixed-plank shape and one iron craft one shield.`)
      return
    }

    if (testWorkbenchGlowstoneLamp) {
      await receiveFurnaceMaterial('glowstone_dust', 6, 37, true)
      await receiveFurnaceMaterial('redstone', 5, 38, true)
      let live = await action(await open(), 38, 0, 0)
      for (const cell of [5, 6, 8]) live = await action(live, cell, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'three dust cells must not preview')
      live = await action(live, 9, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[0]), 'glowstone:1')
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glowstone_dust:2', 38: 'redstone:5', 44: 'glowstone:1' })

      live = await action(await open(), 39, 0, 0)
      for (const cell of [2, 4, 6, 8]) live = await action(live, cell, 0, 1)
      live = await action(live, 39, 0, 0)
      live = await action(live, 45, 0, 0)
      live = await action(live, 1, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'wrong glowstone center must not preview')
      live = await action(live, 1, 0, 0)
      live = await action(live, 5, 0, 1)
      assert.equal(itemName(live.items[0]), 'redstone_lamp:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glowstone_dust:2', 38: 'redstone:1', 44: 'redstone_lamp:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted dust square crafts glowstone; a centered redstone cross crafts one lamp and consumes exactly four dust.`)
      return
    }

    if (testWorkbenchIronArmor) {
      await receiveFurnaceMaterial('iron_ingot', 26, 37, true)
      const stage = async cells => {
        let live = await action(await open(), 38, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, 38, 0, 0)
      }
      let live = await stage([1, 2, 3, 4, 5])
      assert.equal(itemName(live.items[0]), null, 'wrong iron shape should have no armor preview')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:26' })
      let remaining = 26
      for (const [cells, output, target] of [
        [[4, 5, 6, 7, 9], 'iron_helmet', 44],
        [[1, 3, 4, 5, 6, 7, 8, 9], 'iron_chestplate', 43],
        [[1, 2, 3, 4, 6, 7, 9], 'iron_leggings', 42],
        [[4, 6, 7, 9], 'iron_boots', 41]
      ]) {
        live = await stage(cells)
        assert.deepEqual(live.items.slice(1, 10).map(itemName),
          Array.from({ length: 9 }, (_, j) => cells.includes(j + 1) ? 'iron_ingot:1' : null))
        console.log(`CONTROL ${state.version}: iron-armor mode=enabled; actual ${output} pattern staged.`)
        assert.equal(itemName(live.items[0]), `${output}:1`)
        await close(await action(live, 0, 1, 0))
        remaining -= cells.length
        assert.equal(itemName(state.slots[37]), `iron_ingot:${remaining}`)
        assert.equal(itemName(state.slots[target]), `${output}:1`)
      }
      assertFurnaceGround()
      console.log(`PASS ${state.version}: iron-armor mode=enabled; four exact shapes debit 24 ingots and retain two.`)
      return
    }

    if (testWorkbenchIronLights) {
      await receiveFurnaceMaterial('iron_ingot', 4, 37, true)
      await receiveFurnaceMaterial('soul_torch', 2, 38, true)
      state.bot.chat('/give @s minecraft:torch 2')
      await wait(() => itemName(state.slots[39]) === 'torch:2', 'ordinary torch stock not initialized')
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'iron_ingot:4' }, 'lift four real ingots')
      await personal(1, { mouseButton: 1 }, { 0: 'iron_nugget:9', 1: 'iron_ingot:1', cursor: 'iron_ingot:3' }, 'stage one ingot')
      await personal(1, { mouseButton: 1 }, { 1: 'iron_ingot:2', cursor: 'iron_ingot:2' }, 'stage a second ingot')
      await personal(37, {}, { 37: 'iron_ingot:2', cursor: null }, 'save two unspent ingots')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'iron_nugget:18' }, 'craft exactly eighteen backed nuggets')
      const ingredients = async (window, source, cells, spare = true) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return spare ? action(live, source, 0, 0) : live
      }
      const ring = [1, 2, 3, 4, 6, 7, 8, 9]
      for (const [source, expected] of [[40, 'lantern:1'], [39, 'soul_lantern:1']]) {
        let live = await ingredients(await open(), 45, ring)
        assert.equal(itemName(live.items[0]), null, 'empty lantern center must not preview')
        live = await ingredients(live, source, [5])
        assert.equal(itemName(live.items[0]), expected)
        await close(await action(live, 0, 1, 0))
      }
      let live = await ingredients(await open(), 45, [3, 9], false)
      live = await ingredients(live, 38, [6])
      const chain = state.bot.registry.itemsByName.iron_chain ? 'iron_chain:1' : 'chain:1'
      assert.equal(itemName(live.items[0]), chain)
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'iron_ingot:1', 38: 'soul_torch:1', 39: 'torch:1',
        42: 'soul_lantern:1', 43: 'lantern:1', 44: chain })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: real iron nuggets craft ordinary and soul lanterns plus one shifted iron chain, with exact spare ingredients.`)
      return
    }

    if (fixtureMetalAccess) {
      const item = `${fixtureMetalAccess}_ingot`
      const door = `${fixtureMetalAccess}_door:3`
      const trapdoor = `${fixtureMetalAccess}_trapdoor:1`
      await receiveFurnaceMaterial(item, 11, 37, true)
      const stage = async (window, cells) => {
        let live = await action(window, 38, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, 38, 0, 0)
      }
      let live = await stage(await open(), [1, 2, 3, 4, 5, 7])
      assert.equal(itemName(live.items[0]), null, 'nonrectangular six ingots cannot craft doors')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), [2, 3, 5, 6, 8, 9])
      assert.equal(itemName(live.items[0]), door)
      await close(await action(live, 0, 1, 0))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${item}:5`, 44: door })
      const personal = async (slot, options, changes, label, accepted = true) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, accepted, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: `${item}:5` }, 'lift remaining ingots')
      for (let cell = 1; cell <= 4; cell++) {
        await personal(cell, { mouseButton: 1 }, { [cell]: `${item}:1`, cursor: `${item}:${5 - cell}`,
          0: cell === 4 ? trapdoor : cell === 1 && fixtureMetalAccess === 'iron' ? 'iron_nugget:9' : null }, 'set personal trapdoor square')
      }
      await personal(37, {}, { 37: `${item}:1`, cursor: null }, 'preserve spare ingot')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 43: trapdoor }, 'craft one metal trapdoor')
      await personal(0, { mode: 1 }, {}, 'refuse a duplicate result', false)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${item}:1`, 43: trapdoor, 44: door })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted six ${item} craft three doors; four in the personal square produce one trapdoor.`)
      return
    }

    if (testWorkbenchCopperMechanisms) {
      const prefix = state.version === '1.21.4' ? '' : 'waxed_exposed_'
      const block = prefix ? 'waxed_exposed_copper' : 'copper_block'
      const bulb = `${prefix}copper_bulb:4`
      const grate = `${prefix}copper_grate:4`
      await receiveFurnaceMaterial(block, 8, 37, true)
      await receiveFurnaceMaterial('blaze_rod', 2, 38, true)
      await receiveFurnaceMaterial('redstone', 2, 39, true)
      await receiveFurnaceMaterial('copper_ingot', 4, 40, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [2, 4, 6])
      live = await stage(live, 39, [8])
      live = await stage(live, 40, [5])
      assert.equal(itemName(live.items[0]), null, 'swapped bulb components must not preview')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 38, [2, 4, 6])
      live = await stage(live, 39, [5])
      live = await stage(live, 40, [8])
      assert.equal(itemName(live.items[0]), bulb)
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 38, [2, 4, 6, 8])
      assert.equal(itemName(live.items[0]), grate)
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 41, [3, 6, 9])
      assert.equal(itemName(live.items[0]), 'lightning_rod:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${block}:1`, 38: 'blaze_rod:1', 39: 'redstone:1',
        40: 'copper_ingot:1', 42: 'lightning_rod:1', 43: grate, 44: bulb })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: exact full-copper patterns produce bulbs, grates and a vertical lightning rod, with one of each ingredient spared.`)
      return
    }

    if (testWorkbenchCopperShapes) {
      const cut = state.version === '1.21.4' ? 'cut_copper' : 'waxed_exposed_cut_copper'
      await receiveFurnaceMaterial(cut, 10, 37, true)
      const stage = async (window, cells) => {
        let live = await action(window, 38, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, 38, 0, 0)
      }
      let live = await stage(await open(), [1, 4, 7])
      assert.equal(itemName(live.items[0]), null, 'vertical row cannot form copper slabs')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), [7, 8, 9])
      assert.equal(itemName(live.items[0]), `${cut}_slab:6`)
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), [3, 5, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), `${cut}_stairs:4`)
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${cut}:1`, 43: `${cut}_stairs:4`, 44: `${cut}_slab:6` })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted slab row and mirrored stairs keep the ${cut} finish and the exact spare.`)
      return
    }

    if (testWorkbenchCoalBlock || testWorkbenchHay) {
      const source = fixtureStorageBulk ? fixtureBulkResources[fixtureStorageBulk]
        : fixtureStorageGems ? fixtureGems[fixtureStorageGems]
        : fixtureStorageMetal === 'raw_copper' ? fixtureStorageMetal
          : fixtureStorageMetal ? `${fixtureStorageMetal}_ingot` : testWorkbenchHay ? 'wheat' : 'coal'
      const block = fixtureStorageBulk ? `${fixtureStorageBulk}_block`
        : fixtureStorageGems ? `${fixtureStorageGems}_block`
        : fixtureStorageMetal ? `${fixtureStorageMetal}_block` : testWorkbenchHay ? 'hay_block' : 'coal_block'
      const blockStack = block + ':1'
      await receiveFurnaceMaterial(source, testWorkbenchCutCopper ? 37 : 10, 37, true)
      if (testWorkbenchCutCopper) {
        let live = await open()
        live = await action(live, 38, 0, 0)
        for (let cell = 1; cell <= 9; cell++) {
          for (let each = 0; each < 4; each++) live = await action(live, cell, 0, 1)
        }
        live = await action(live, 38, 0, 0)
        assert.equal(itemName(live.items[0]), 'copper_block:1')
        await close(await action(live, 0, 1, 0))
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'copper_ingot:1', 44: 'copper_block:4' })
        const personal = async (slot, options, changes, label, accepted = true) => {
          const expected = { ...liveState(), ...changes }
          for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
          await perform(slot, options, accepted, expected, label)
        }
        await personal(44, {}, { 44: null, cursor: 'copper_block:4' }, 'lift the four actual compacted copper blocks')
        for (let slot = 1; slot <= 4; slot++) {
          const left = 4 - slot
          await personal(slot, { mouseButton: 1 }, { [slot]: 'copper_block:1', cursor: left ? `copper_block:${left}` : null,
            0: slot === 1 ? 'copper_ingot:9' : left ? null : 'cut_copper:4' }, 'build exact copper square')
        }
        await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'cut_copper:4' }, 'settle cut copper')
        await personal(0, { mode: 1 }, {}, 'refuse a duplicate result', false)
        assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'copper_ingot:1', 44: 'cut_copper:4' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: 36 trusted ingots craft four blocks, then four cut blocks with one spare ingot.`)
        return
      }
      const stage = async (window, cells) => {
        let live = await action(window, 38, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, 38, 0, 0)
      }
      const cells = [1, 2, 3, 4, 5, 6, 7, 8, 9]
      let live = await stage(await open(), cells.slice(0, -1))
      assert.equal(itemName(live.items[0]), null, 'eight ingredients do not make a compacted block')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: source + ':10' })
      live = await stage(await open(), cells)
      assert.equal(itemName(live.items[0]), blockStack)
      live = await action(live, 0, 1, 0)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: source + ':1', 44: blockStack })
      // Unpack the same real block in the personal 2×2 grid, no new supply.
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(44, {}, { 44: null, cursor: blockStack }, 'lift crafted block')
      await personal(4, {}, { 0: source + ':9', 4: blockStack, cursor: null }, 'preview nine recoverable ingredients')
      await personal(0, {}, { 0: null, 4: null, cursor: source + ':9' }, 'unpack only the one block')
      await personal(37, {}, { 37: source + ':10', cursor: null }, 'merge back with the original spare item')
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: source + ':10' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: ${source} compacts in 3×3 and safely unpacks in 2×2 with no lost or extra items.`)
      return
    }

    if (testWorkbenchBread || testWorkbenchPaper) {
      const source = testWorkbenchBread ? 'wheat' : 'sugar_cane'
      const output = testWorkbenchBread ? 'bread' : 'paper'
      const each = testWorkbenchBread ? 1 : 3
      const stage = async (window, cells, copies) => {
        let live = await action(window, 37, 0, 0)
        for (const cell of cells) {
          for (let i = 0; i < copies; i++) live = await action(live, cell, 0, 1)
        }
        return action(live, 37, 0, 0)
      }
      let live = await stage(await open(), [1, 4, 7], 1)
      assert.equal(itemName(live.items[0]), null, 'vertical placement cannot preview ' + output)
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: source + ":7" })
      live = await stage(await open(), [4, 5, 6], 2)
      assert.equal(itemName(live.items[0]), output + ":" + each, 'one horizontal row must preview its exact output count')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[45]), output + ":" + each * 2)
      await verifyCursor(live, null)
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: source + ":1", 44: output + ":" + each * 2 })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: horizontal ${source} made two whole ${output} batches; vertical shape and repeated take rejected.`)
      return
    }

    if (testWorkbenchSandstoneMasonry) {
      const stone = sandstoneMasonry.split('_').slice(0, -1).join('_')
      const stairs = sandstoneMasonry.endsWith('_stairs')
      const cells = stairs ? [3, 5, 6, 7, 8, 9] : [4, 5, 6, 7, 8, 9]
      const output = `${sandstoneMasonry}:${stairs ? 4 : 6}`
      await receiveFurnaceMaterial(stone, 7, 37, true)
      const stage = async (window, positions) => {
        let view = await action(window, 38, 0, 0)
        for (const cell of positions) view = await action(view, cell, 0, 1)
        return action(view, 38, 0, 0)
      }
      let live = await stage(await open(), cells.slice(0, -1))
      assert.equal(itemName(live.items[0]), null, 'five blocks cannot preview stairs or wall')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${stone}:7` })
      live = await stage(await open(), cells)
      assert.equal(itemName(live.items[0]), output)
      live = await action(live, 0, 2, 8)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${stone}:1`, 44: output })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: exact six ${stone} craft ${output}, leaving one block.`)
      return
    }

    if (testWorkbenchSandstoneSlab || testWorkbenchRedSandstoneSlab) {
      const sand = testWorkbenchRedSandstoneSlab ? 'red_sand' : 'sand'
      const sandstone = testWorkbenchRedSandstoneSlab ? 'red_sandstone' : 'sandstone'
      const slab = sandstone + '_slab'
      await receiveFurnaceMaterial(sand, 16, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: `${sand}:16` }, 'lift trusted sand')
      for (const cell of [1, 2, 3, 4]) {
        for (let count = 1; count <= 4; count++) {
          const left = 16 - ((cell - 1) * 4 + count)
          const changes = { [cell]: `${sand}:${count}`, cursor: left === 0 ? null : `${sand}:${left}` }
          if (cell === 4) changes[0] = `${sandstone}:1`
          await personal(cell, { mouseButton: 1 }, changes, 'exact 2x2 sandstone')
        }
      }
      await personal(0, { mode: 1 }, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: `${sandstone}:4` },
        'four actual sandstone blocks')
      const stage = async (live, cells) => {
        live = await action(live, 45, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, 45, 0, 0)
      }
      let live = await stage(await open(), [1, 5, 9])
      assert.equal(itemName(live.items[0]), null, 'diagonal sandstone cannot preview slabs')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 44: `${sandstone}:4` })
      live = await stage(await open(), [7, 8, 9])
      assert.equal(itemName(live.items[0]), `${slab}:6`, 'valid bottom horizontal row must yield six slabs')
      live = await action(live, 0, 2, 4)
      assert.equal(itemName(live.items[41]), `${slab}:6`)
      assert.equal(itemName(live.items[0]), null)
      await verifyCursor(live, null)
      live = await action(live, 0, 2, 5, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 40: `${slab}:6`, 44: `${sandstone}:1` })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: real 2×2 ${sandstone} becomes exactly six slabs, rejecting diagonal layout and replay.`)
      return
    }

    if (testWorkbenchBrewingTools) {
      state.bot.chat('/give @s minecraft:glass 4')
      await wait(() => itemName(state.slots[37]) === 'glass:4', 'authoritative glass stock not initialized')
      await receiveFurnaceMaterial('blaze_rod', 2, 38, true)
      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      let live = await stage(await open(), 38, [1, 3, 4])
      assert.equal(itemName(live.items[0]), null, 'off-center glass cannot preview bottles')
      await close(await action(live, 0, 1, 0, false))
      live = await stage(await open(), 38, [4, 6, 8])
      assert.equal(itemName(live.items[0]), 'glass_bottle:3')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 37, [7, 8, 9])
      live = await stage(live, 39, [4])
      assert.equal(itemName(live.items[0]), null, 'off-center rod cannot preview a brewing stand')
      live = await action(live, 4, 0, 0)
      live = await action(live, 5, 0, 0)
      assert.equal(itemName(live.items[0]), 'brewing_stand:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:6', 37: 'glass:1', 38: 'blaze_rod:1', 43: 'brewing_stand:1', 44: 'glass_bottle:3' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted V glass makes three bottles, the centered rod over cobblestone yields a brewing stand, and spares are conserved.`)
      return
    }

    if (testWorkbenchGlassPane) {
      state.bot.chat('/give @s minecraft:glass 7')
      await wait(() => itemName(state.slots[37]) === 'glass:7', 'ordinary glass missing from canonical inventory')
      const stage = async (live, correct) => {
        live = await action(live, 38, 0, 0)
        for (const cell of correct ? [4, 5, 6, 7, 8, 9] : [4, 5, 6, 7, 8]) {
          live = await action(live, cell, 0, 1)
        }
        live = await action(live, 38, 0, 0)
        if (!correct) {
          live = await action(live, 37, 0, 0)
          live = await action(live, 9, 0, 1)
          live = await action(live, 37, 0, 0)
        }
        return live
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'mixed cobblestone must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glass:7' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'glass_pane:16', 'proper glass rows must yield 16 panes')
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'glass_pane:16')
      live = await action(live, 43, 0, 0)
      await verifyCursor(live, null)
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'glass:1', 42: 'glass_pane:16' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: native 3×3 panes require two rows of ordinary glass, issue 16 once, and conserve incorrect inputs.`)
      return
    }

    if (testWorkbenchBowl) {
      const act = async (slot, update, message, options = {}) => {
        const expected = { ...liveState(), ...update }
        for (const [k, value] of Object.entries(expected)) if (value === null) delete expected[k]
        await perform(slot, options, true, expected, message)
      }
      await act(36, { 36: null, cursor: 'oak_log:1' }, 'lift one authentic oak log')
      await act(1, { 0: 'oak_planks:4', 1: 'oak_log:1', cursor: null }, 'set log in own 2×2 grid')
      await act(0, { 0: null, 1: null, cursor: 'oak_planks:4' }, 'craft four authentic oak planks')
      await act(36, { 36: 'oak_planks:4', cursor: null }, 'return the planks to backpack')
      const stage = async (window, correct) => {
        let live = await action(window, 37, 0, 0)
        for (const slot of [4, 6, correct ? 8 : 5]) live = await action(live, slot, 0, 1)
        return action(live, 37, 0, 0)
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'flat row must not preview a bowl')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'oak_planks:4' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'bowl:4', 'complete lower V must preview exactly four bowls')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'oak_planks:1', 44: 'bowl:4' })
      await receiveFurnaceMaterial('brown_mushroom', 1, 37, true)
      await receiveFurnaceMaterial('red_mushroom', 1, 38, true)
      await act(37, { 37: null, cursor: 'brown_mushroom:1' }, 'lift brown mushroom')
      await act(1, { 1: 'brown_mushroom:1', cursor: null }, 'stage brown mushroom')
      await act(38, { 38: null, cursor: 'red_mushroom:1' }, 'lift red mushroom')
      await act(4, { 4: 'red_mushroom:1', cursor: null }, 'stage red mushroom')
      await act(44, { 44: null, cursor: 'bowl:4' }, 'lift real crafted bowls')
      await act(3, { 0: 'mushroom_stew:1', 3: 'bowl:1', cursor: 'bowl:3' }, 'reserve one crafted bowl', { mouseButton: 1 })
      await act(44, { 44: 'bowl:3', cursor: null }, 'return three spare bowls')
      await act(0, { 0: null, 1: null, 3: null, 4: null, cursor: 'mushroom_stew:1' }, 'craft one stew using a real crafted bowl')
      await act(38, { 38: 'mushroom_stew:1', cursor: null }, 'store one stew')
      assert.deepEqual(liveState(), { 36: 'oak_planks:1', 38: 'mushroom_stew:1', 44: 'bowl:3' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: log to planks to four bowls to a real mushroom stew; no extra debits or ground entities.`)
      return
    }

    if (testWorkbenchWoodenDoors || testWorkbenchWoodenFences || testWorkbenchWoodenSignsBoats) {
      await receiveFurnaceMaterial('spruce_log', 2, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(36, {}, { 36: null, cursor: 'oak_log:4' }, 'lift four trusted logs')
      await personal(1, {}, { 0: 'oak_planks:4', 1: 'oak_log:4', cursor: null }, 'set plain oak recipe')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'oak_planks:16' }, 'make actual oak planks')
      await personal(44, {}, { 44: null, cursor: 'oak_planks:16' }, 'lift oak output')
      await personal(38, {}, { 38: 'oak_planks:16', cursor: null }, 'retain oak in a distinct source slot')
      await personal(37, {}, { 37: null, cursor: 'spruce_log:2' }, 'lift trusted spruce logs')
      await personal(1, {}, { 0: 'spruce_planks:4', 1: 'spruce_log:2', cursor: null }, 'set spruce recipe')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'spruce_planks:8' }, 'make actual spruce planks')

      const stage = async (window, source, cells) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        return action(live, source, 0, 0)
      }
      if (testWorkbenchWoodenSignsBoats) {
        await receiveFurnaceMaterial('stick', 2, 36, true)
        const signHead = [1, 2, 3, 4, 5, 6]
        let live = await stage(await open(), 39, signHead)
        live = await stage(live, 37, [7])
        assert.equal(itemName(live.items[0]), null, 'side stick cannot preview signs')
        await close(await action(live, 0, 1, 0, false))
        live = await stage(await open(), 39, signHead)
        live = await stage(live, 37, [8])
        assert.equal(itemName(live.items[0]), 'oak_sign:3')
        await close(await action(live, 0, 1, 0))
        const lowerBoat = [4, 6, 7, 8, 9]
        live = await stage(await open(), 45, lowerBoat.slice(0, -1))
        live = await stage(live, 39, [9])
        assert.equal(itemName(live.items[0]), null, 'mixed planks cannot craft a boat')
        await close(await action(live, 0, 1, 0, false))
        live = await stage(await open(), 45, lowerBoat)
        assert.equal(itemName(live.items[0]), 'spruce_boat:1')
        live = await action(live, 0, 1, 0)
        await close(await action(live, 0, 1, 0, false))
        assert.deepEqual(liveState(), { 36: 'stick:1', 38: 'oak_planks:10', 42: 'spruce_boat:1', 43: 'oak_sign:3', 44: 'spruce_planks:3' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: real single-species planks craft three signs and a shifted-row boat with exact spares.`)
        return
      }
      if (testWorkbenchWoodenFences) {
        await receiveFurnaceMaterial('stick', 7, 36, true)
        const topFencePlanks = [1, 3, 4, 6]
        let live = await stage(await open(), 39, topFencePlanks.slice(0, -1))
        live = await stage(live, 45, [6])
        live = await stage(live, 37, [2, 5])
        assert.equal(itemName(live.items[0]), null, 'mixed planks cannot form a fence')
        await close(await action(live, 0, 1, 0, false))
        assert.deepEqual(liveState(), { 36: 'stick:7', 38: 'oak_planks:16', 44: 'spruce_planks:8' })
        live = await stage(await open(), 39, topFencePlanks)
        live = await stage(live, 37, [2, 5])
        assert.equal(itemName(live.items[0]), 'oak_fence:3')
        await close(await action(live, 0, 1, 0))
        live = await stage(await open(), 45, [5, 8])
        live = await stage(live, 37, [4, 6, 7, 9])
        assert.equal(itemName(live.items[0]), 'spruce_fence_gate:1')
        live = await action(live, 0, 1, 0)
        await close(await action(live, 0, 1, 0, false))
        assert.deepEqual(liveState(), { 36: 'stick:1', 38: 'oak_planks:12', 42: 'spruce_fence_gate:1', 43: 'oak_fence:3', 44: 'spruce_planks:6' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: shifted real oak fences and spruce gate preserve the exact plank and stick remainders.`)
        return
      }
      const rightDoor = [2, 3, 5, 6, 8, 9]
      let live = await stage(await open(), 39, rightDoor.slice(0, -1))
      live = await stage(live, 45, [9])
      assert.equal(itemName(live.items[0]), null, 'mixed oak and spruce must not preview')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 38: 'oak_planks:16', 44: 'spruce_planks:8' })
      live = await stage(await open(), 39, rightDoor)
      assert.equal(itemName(live.items[0]), 'oak_door:3')
      await close(await action(live, 0, 1, 0))
      live = await stage(await open(), 45, [4, 5, 6, 7, 8, 9])
      assert.equal(itemName(live.items[0]), 'spruce_trapdoor:2')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 38: 'oak_planks:10', 42: 'spruce_trapdoor:2', 43: 'oak_door:3', 44: 'spruce_planks:2' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted single-species shapes craft three oak doors and two spruce trapdoors with exact spares.`)
      return
    }

    if (testWorkbenchCampfire) {
      if (process.env.MC_PLAIN_CAMPFIRE_MIXED_SOUL === '1') {
        await receiveFurnaceMaterial('stick', 3, 37, true)
        await receiveFurnaceMaterial('soul_soil', 1, 38, true)
        await receiveFurnaceMaterial('stripped_spruce_wood', 1, 39, true)
        await receiveFurnaceMaterial('birch_log', 1, 40, true)
        const stageMixed = async (window, correct) => {
          let live = window
          for (const [slot, cells] of [[37, [7]], [38, [2, correct ? 4 : 5, 6]], [39, [correct ? 5 : 4]], [40, [8]], [41, [9]]]) {
            live = await action(live, slot, 0, 0)
            for (const cell of cells) live = await action(live, cell, 0, 1)
            if (slot === 37) live = await action(live, slot, 0, 0)
          }
          return live
        }
        let live = await stageMixed(await open(), false)
        assert.equal(itemName(live.items[0]), null)
        await close(await action(live, 0, 1, 0, false))
        assert.deepEqual(liveState(), { 36: 'oak_log:4', 37: 'stick:3', 38: 'soul_soil:1', 39: 'stripped_spruce_wood:1', 40: 'birch_log:1' })
        live = await stageMixed(await open(), true)
        assert.equal(itemName(live.items[0]), 'soul_campfire:1')
        live = await action(live, 0, 1, 0)
        await close(await action(live, 0, 1, 0, false))
        assert.deepEqual(liveState(), { 36: 'oak_log:3', 44: 'soul_campfire:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: soul campfire consumes mixed exact logs and soul soil without surplus loss.`)
        return
      }
      await receiveFurnaceMaterial('stick', 3, 37, true)
      await receiveFurnaceMaterial('charcoal', 1, 38, true)
      const stage = async (window, correct) => {
        let live = window
        for (const [slot, cells] of [[37, [7, 8, 9]], [38, [2, correct ? 4 : 5, 6]], [39, [correct ? 5 : 4]]]) {
          live = await action(live, slot, 0, 0)
          for (const cell of cells) live = await action(live, cell, 0, 1)
          if (slot === 37) live = await action(live, slot, 0, 0)
        }
        return live
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'side fuel must not produce a campfire preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'oak_log:4', 37: 'stick:3', 38: 'charcoal:1' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'campfire:1', 'exact charcoal campfire recipe missing')
      live = await action(live, 0, 1, 0)
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'oak_log:1', 44: 'campfire:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: authentic 3×3 campfire costs three logs, three sticks, one charcoal; wrong layout and replay neutral.`)
      return
    }

    if (testWorkbenchRepeater) {
      await receiveFurnaceMaterial('redstone', 3, 37, true)
      await receiveFurnaceMaterial('stick', 2, 38, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'redstone:3' }, 'lift redstone')
      await personal(1, {}, { 1: 'redstone:3', cursor: null }, 'set redstone above stick')
      await personal(38, {}, { 38: null, cursor: 'stick:2' }, 'lift sticks')
      await personal(3, {}, { 0: 'redstone_torch:1', 3: 'stick:2', cursor: null }, 'preview redstone torch')
      await personal(0, { mode: 1 }, { 0: null, 1: 'redstone:1', 3: null, 44: 'redstone_torch:2' },
        'make exactly two ordinary torches')
      await personal(1, {}, { 1: null, cursor: 'redstone:1' }, 'recover repeater dust')
      await personal(37, {}, { 37: 'redstone:1', cursor: null }, 'store repeater dust')
      const stage = async (live, correct) => {
        for (const [slot, cells] of [[37, [7, 8, 9]], [38, [correct ? 5 : 4]], [45, correct ? [4, 6] : [5, 6]]]) {
          live = await action(live, slot, 0, 0)
          for (const cell of cells) live = await action(live, cell, 0, 1)
          if (slot === 37) live = await action(live, slot, 0, 0)
        }
        return live
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'side dust must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stone:4', 37: 'redstone:1', 44: 'redstone_torch:2' })
      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'repeater:1', 'correct repeater layout must preview')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stone:1', 44: 'repeater:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: 2×2 crafted torches make one true 3×3 repeater; wrong dust position refused and exact inputs conserved.`)
      return
    }

    if (testWorkbenchIronUtilities) {
      await receiveFurnaceMaterial('oak_log', 2, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: 'oak_log:2' }, 'lift two trusted logs')
      await personal(1, {}, { 0: 'oak_planks:4', 1: 'oak_log:2', cursor: null }, 'set plain plank recipe')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'oak_planks:8' }, 'produce eight actual planks')
      const stage = async (window, source, cells, spare) => {
        let live = await action(window, source, 0, 0)
        for (const cell of cells) live = await action(live, cell, 0, 1)
        if (spare) live = await action(live, source, 0, 0)
        return live
      }
      let live = await stage(await open(), 45, [1, 2, 3, 4, 6, 7, 8, 9], false)
      assert.equal(itemName(live.items[0]), 'chest:1', 'plain chest recipe not visible')
      await close(await action(live, 0, 1, 0))
      assert.equal(itemName(state.slots[44]), 'chest:1', 'no authoritative crafted chest')

      live = await stage(await open(), 37, [1, 3, 4, 6, 7, 9], true)
      assert.equal(itemName(live.items[0]), null, 'open cauldron bottom must not preview')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'iron_ingot:13', 44: 'chest:1' })
      live = await stage(await open(), 37, [1, 3, 4, 6, 7, 8, 9], true)
      assert.equal(itemName(live.items[0]), 'cauldron:1', 'exact U of seven ingots must preview')
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'cauldron:1')
      await close(await action(live, 10, 0, 0))
      assert.deepEqual(liveState(), { 9: 'cauldron:1', 36: 'iron_ingot:6', 44: 'chest:1' })

      live = await stage(await open(), 37, [1, 3, 4, 6, 8], true)
      assert.equal(itemName(live.items[0]), null, 'hopper requires the center chest')
      live = await stage(live, 45, [5], false)
      assert.equal(itemName(live.items[0]), 'hopper:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 9: 'cauldron:1', 36: 'iron_ingot:1', 44: 'hopper:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: seven iron craft a cauldron, five plus a real crafted chest make a hopper, and one spare is conserved.`)
      return
    }

    if (testWorkbenchIronBars) {
      const stage = async (window, cells, copies) => {
        let live = await action(window, 37, 0, 0)
        for (const cell of cells) {
          for (let i = 0; i < copies; i++) live = await action(live, cell, 0, 1)
        }
        return action(live, 37, 0, 0)
      }
      let live = await stage(await open(), [1, 2, 3, 4, 5, 7], 1)
      assert.equal(itemName(live.items[0]), null, 'nonrectangle must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.equal(itemName(state.slots[36]), 'iron_ingot:13')
      live = await stage(await open(), [4, 5, 6, 7, 8, 9], 2)
      assert.equal(itemName(live.items[0]), 'iron_bars:16', 'valid bottom rows did not preview')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[45]), 'iron_bars:32')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.equal(itemName(state.slots[36]), 'iron_ingot:1')
      assert.equal(itemName(state.slots[44]), 'iron_bars:32')
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shifted iron bars shape, exact two batches of 16, no wrong/replayed result or item loss.`)
      return
    }

    if (testWorkbenchCompass) {
      const result = testWorkbenchClock ? 'clock:1' : 'compass:1'
      await receiveFurnaceMaterial('redstone', 2, 37, true)
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [2, 4, 5, 6, 8]) live = await action(live, cell, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'metal center must not preview')
      live = await action(live, 5, 0, 0)
      live = await action(live, 37, 0, 0)
      live = await action(live, 38, 0, 0)
      live = await action(live, 5, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[0]), result)
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, result)
      assert.equal(itemName(live.items[45]), null)
      live = await action(live, 0, 0, 0, false)
      await close(live)
      assert.equal(itemName(state.slots[36]), `${input}:1`)
      assert.equal(itemName(state.slots[37]), 'redstone:1')
      assert.equal(itemName(state.slots[44]), result)
      assertFurnaceGround()
      console.log(`PASS ${state.version}: ${result} from ${input} cross and redstone center, exact cost, one reserved output after closing with cursor held.`)
      return
    }

    if (testWorkbenchBucket) {
      const stage = async (window, cells, copies) => {
        let live = await action(window, 37, 0, 0)
        for (const cell of cells) {
          for (let i = 0; i < copies; i++) live = await action(live, cell, 0, 1)
        }
        return action(live, 37, 0, 0)
      }
      let live = await stage(await open(), [1, 2, 3], 1)
      assert.equal(itemName(live.items[0]), null, 'flat row is not a bucket')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.equal(itemName(state.slots[36]), 'iron_ingot:7')
      live = await stage(await open(), [4, 6, 8], 2)
      assert.equal(itemName(live.items[0]), 'bucket:1')
      if (testWorkbenchHotbarResult) {
        live = await action(live, 0, 2, 0, false)
        live = await action(live, 0, 2, 40, false)
        assert.equal(itemName(live.items[0]), 'bucket:1')
        live = await action(live, 0, 2, 3)
        await verifyCursor(live, null)
        assert.equal(itemName(live.items[40]), 'bucket:1')
        assert.equal(itemName(live.items[0]), 'bucket:1')
        live = await action(live, 0, 2, 3, false)
        assert.equal(itemName(live.items[0]), 'bucket:1')
        live = await action(live, 0, 2, 5)
        await verifyCursor(live, null)
        assert.equal(itemName(live.items[42]), 'bucket:1')
        assert.equal(itemName(live.items[0]), null)
        live = await action(live, 0, 2, 6, false)
        await close(live)
        assert.deepEqual(liveState(), { 36: 'iron_ingot:1', 39: 'bucket:1', 41: 'bucket:1' })
        assertFurnaceGround()
        console.log(`PASS ${state.version}: two numbered workbench results debit one exact recipe each; occupied, F and replay are refused.`)
        return
      }
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[45]), 'bucket:2')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.equal(itemName(state.slots[36]), 'iron_ingot:1')
      assert.equal(itemName(state.slots[44]), 'bucket:2')
      if (testCauldronWater) {
        const mode = async value => {
          state.bot.chat('/gamemode ' + value)
          await wait(() => state.bot.game.gameMode === value, 'game mode acknowledgement missing: ' + value)
        }
        const target = new Vec3(table.x + 2, table.y, table.z)
        const block = () => state.bot.blockAt(target)
        const Item = prismarineItem(state.bot.registry)
        const creativeItem = name => {
          const item = name ? new Item(state.bot.registry.itemsByName[name].id, 1) : null
          state.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(item) })
          state.bot._client.write('held_item_slot', { slotId: 6 })
        }
        const use = (location, sequence = ++state.action, hand = 0) => state.bot._client.write('block_place', {
          direction: 1, hand, location, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
          insideBlock: false, worldBorderHit: false, sequence
        })
        await mode('creative')
        assert.equal(itemName(state.slots[42]), null)
        state.bot._client.write('block_dig', { status: 0, location: target, face: 1, sequence: ++state.action })
        await wait(() => block()?.name === 'air', 'creative setup did not clear the target')
        creativeItem('cauldron')
        use(target.offset(0, -1, 0))
        await wait(() => block()?.name === 'cauldron', 'creative setup did not place cauldron')
        const modernLava = testCauldronLava && !state.legacy
        const filled = () => modernLava ? block()?.name === 'lava_cauldron' :
          (!testCauldronPowder || block()?.name === 'powder_snow_cauldron') &&
          Number(block()?.getProperties()?.level) === 3
        creativeItem(testCauldronPowder ? 'powder_snow_bucket' : modernLava ? 'lava_bucket' : 'water_bucket')
        use(target)
        await wait(filled, 'creative setup did not fill exact cauldron')
        const station = new Vec3(table.x + 1, table.y, table.z)
        if (testFurnaceLavaRemainder && modernLava) {
          state.bot._client.write('block_dig', { status: 0, location: station, face: 1, sequence: ++state.action })
          await wait(() => state.bot.blockAt(station)?.name === 'air', 'creative setup did not clear furnace site')
          creativeItem('furnace')
          use(station.offset(0, -1, 0))
          await wait(() => state.bot.blockAt(station)?.name === 'furnace', 'creative setup did not place furnace')
        }
        creativeItem(null)
        await mode('survival')

        const packetFence = async () => {
          const previous = state.positions
          state.bot.chat('/tp ' + [x + 2, 4, 5.5].join(' '))
          await wait(() => state.positions > previous, 'follow-up fence did not run')
          positionPacket(state, [x + 2, 4, 5.5])
          await sleep(140)
        }
        // No stack-splitting side effect or fake creative fill in Survival.
        state.bot._client.write('held_item_slot', { slotId: 8 })
        use(target)
        await packetFence()
        assert.ok(filled(), 'a two-bucket stack incorrectly drained the cauldron')
        assert.equal(itemName(state.slots[44]), 'bucket:2')
        await perform(44, { mouseButton: 1 }, true,
          { 36: 'iron_ingot:1', 44: 'bucket:1', cursor: 'bucket:1' }, 'lift one real crafted bucket')
        await perform(41, {}, true,
          { 36: 'iron_ingot:1', 41: 'bucket:1', 44: 'bucket:1' }, 'store a singleton bucket')
        state.bot._client.write('held_item_slot', { slotId: 5 })
        const hand = testCauldronOffhand ? 1 : 0
        const bucketSlot = testCauldronOffhand ? 45 : 41
        if (testCauldronOffhand) {
          state.bot._client.write('block_dig', {
            status: 6, location: { x: 0, y: 0, z: 0 }, face: 0, sequence: ++state.action
          })
          await wait(() => itemName(state.slots[45]) === 'bucket:1' && itemName(state.slots[41]) === null,
            'authoritative offhand bucket was not equipped')
          state.bot._client.write('held_item_slot', { slotId: 8 })
          use(target, ++state.action, 1)
          await packetFence()
          assert.equal(Number(block()?.getProperties()?.level), 3, 'occupied main hand must not yield the offhand action')
          assert.equal(itemName(state.slots[45]), 'bucket:1')
          state.bot._client.write('held_item_slot', { slotId: 5 })
          use(target, ++state.action, 0)
          await packetFence()
          assert.equal(Number(block()?.getProperties()?.level), 3, 'empty main-hand packet used offhand bucket')
        }
        if (testCauldronPowder) {
          const expected = server.label === 'powder-on'
          assert.ok(filled())
          const draw = ++state.action
          use(target, draw, hand)
          await packetFence()
          assert.equal(block()?.name, expected ? 'cauldron' : 'powder_snow_cauldron')
          assert.equal(itemName(state.slots[bucketSlot]), expected ? 'powder_snow_bucket:1' : 'bucket:1')
          if (expected) {
            use(target, draw, hand)
            await packetFence()
            assert.equal(block()?.name, 'cauldron', 'replayed draw became a refill')
            const refill = ++state.action
            use(target, refill, hand)
            await packetFence()
            assert.ok(filled(), 'returned powder-snow bucket did not refill the cauldron')
            use(target, refill, hand)
            await packetFence()
          }
          assert.ok(filled(), 'default-off or same-sequence refill replay drained snow')
          assert.deepEqual(liveState(), { 36: 'iron_ingot:1', [bucketSlot]: 'bucket:1', 44: 'bucket:1' })
          console.log(`PASS ${state.version}: powder snow opt-in ${expected}, full snow volume and buckets conserved.`)
          return
        }
        if (modernLava) {
          const expected = server.label !== 'lava-draw-off'
          assert.ok(filled(), 'lava was not present immediately before a real crafted singleton draw')
          console.log(`CONTROL ${state.version}: real lava cauldron and a native workbench-made attested singleton bucket.`)
          use(target, ++state.action, hand)
          await packetFence()
          assert.equal(block()?.name, expected ? 'cauldron' : 'lava_cauldron',
            'exact Survival lava cauldron did not respect its own draw switch')
          assert.equal(itemName(state.slots[bucketSlot]), expected ? 'lava_bucket:1' : 'bucket:1')
          if (expected) use(target, state.action, hand)
          await packetFence()
          assert.deepEqual(liveState(), { 36: 'iron_ingot:1',
            [bucketSlot]: expected ? 'lava_bucket:1' : 'bucket:1', 44: 'bucket:1' })
          if (testFurnaceLavaRemainder && expected) {
            assert.equal(bucketSlot, 41, 'lava furnace case uses a main-hand bucket')
            await receiveFurnaceMaterial('beef', 2, 37, true)
            state.bot._client.write('held_item_slot', { slotId: 6 })
            let live = await open(station, true)
            assert.equal(itemName(live.items[35]), 'lava_bucket:1')
            live = await action(live, 31, 1, 0)
            const first = state.packets.length
            live = await action(live, 35, 1, 0)
            assert.equal(itemName(live.items[1]), 'lava_bucket:1')
            const id = live.windowId
            const output = async after => {
              const found = () => state.packets.slice(after).find(p => p.name === 'window_items' &&
                p.windowId === id && itemName(p.items[2]) === 'cooked_beef:1')
              await wait(found, 'lava fuel failed to cook on the real furnace window')
              return found()
            }
            live = await output(first)
            assert.equal(itemName(live.items[1]), null)
            assert.equal(itemName(live.items[35]), 'bucket:1')
            await wait(() => state.packets.slice(first).some(p => p.name === 'craft_progress_bar' &&
              p.windowId === id && p.property === 1 && p.value === 20000), 'incorrect lava fuel duration')
            live = await action(live, 2, 1, 0)
            const second = state.packets.length
            live = await action(live, 31, 1, 0)
            assert.equal(itemName(live.items[1]), null)
            live = await output(second)
            assert.equal(itemName(live.items[35]), 'bucket:1', 'paid heat duplicated or consumed the returned container')
            live = await action(live, 2, 1, 0)
            await close(live)
            assert.deepEqual(liveState(), { 36: 'iron_ingot:1', 41: 'bucket:1', 43: 'cooked_beef:2', 44: 'bucket:1' })
            assertFurnaceGround()
            console.log(`PASS ${state.version}: native crafted+cauldron-filled lava bucket returns once; paid heat cooks two real portions.`)
            return
          }
          if (testCauldronLavaRefill && expected) {
            const refill = server.label === 'lava-refill-on'
            const refillSeq = ++state.action
            use(target, refillSeq, hand)
            await packetFence()
            assert.equal(block()?.name, refill ? 'lava_cauldron' : 'cauldron',
              'genuine lava bucket did not respect the independent refill switch')
            assert.equal(itemName(state.slots[bucketSlot]), refill ? 'bucket:1' : 'lava_bucket:1')
            use(target, refillSeq, hand)
            await packetFence()
            assert.equal(block()?.name, refill ? 'lava_cauldron' : 'cauldron',
              'same-sequence refill replay must not draw the returned lava')
            assert.deepEqual(liveState(), { 36: 'iron_ingot:1',
              [bucketSlot]: refill ? 'bucket:1' : 'lava_bucket:1', 44: 'bucket:1' })
            console.log(`PASS ${state.version}: lava refill opt-in ${refill}, one volume and both buckets conserved.`)
          }
          console.log(`PASS ${state.version}: lava draw opt-in ${expected}, no duplicate output or bucket debit.`)
          return
        }
        use(target, ++state.action, hand)
        await wait(() => block()?.name === 'cauldron' && Number(block().getProperties()?.level ?? 0) === 0 &&
          itemName(state.slots[bucketSlot]) === 'water_bucket:1', 'trusted survival bucket did not draw exact water')
        use(target, state.action, hand)
        await packetFence()
        assert.equal(block()?.name, 'cauldron')
        assert.equal(Number(block().getProperties()?.level ?? 0), 0)
        assert.deepEqual(liveState(), { 36: 'iron_ingot:1', [bucketSlot]: 'water_bucket:1', 44: 'bucket:1' })
        if (testCauldronRefill) {
          if (testCauldronTopup) {
            // Create the partial target using ordinary native Creative clicks;
            // the genuine water bucket from the prior Survival draw stays put.
            await mode('creative')
            creativeItem('water_bucket')
            use(target)
            await wait(() => Number(block()?.getProperties()?.level) === 3, 'partial control could not seed a full cauldron')
            creativeItem('glass_bottle')
            use(target)
            await wait(() => Number(block()?.getProperties()?.level) === 2, 'Creative bottle failed to leave exact level two')
            creativeItem(null)
            await mode('survival')
            state.bot._client.write('held_item_slot', { slotId: 5 })
            await packetFence()
            assert.equal(itemName(state.slots[bucketSlot]), 'water_bucket:1')
          }
          await sleep(550)
          use(target, ++state.action, hand)
          await wait(() => Number(block()?.getProperties()?.level) === 3 &&
            itemName(state.slots[bucketSlot]) === 'bucket:1', 'trusted water bucket did not refill the cauldron')
          use(target, state.action, hand)
          await packetFence()
          assert.equal(Number(block()?.getProperties()?.level), 3, 'duplicate use reversed the refill')
          assert.deepEqual(liveState(), { 36: 'iron_ingot:1', [bucketSlot]: 'bucket:1', 44: 'bucket:1' })
          console.log(`PASS ${state.version}: one Survival ${testCauldronOffhand ? 'offhand' : 'main-hand'} draw/refill cycle conserved a single water volume; duplicate inputs did not reverse either action.`)
        } else {
          console.log(`PASS ${state.version}: real crafted singleton bucket draws full cauldron once, stacked bucket refuses.`)
        }
      }
      assertFurnaceGround()
      console.log(`PASS ${state.version}: lower V crafts two real stackable buckets; a flat row and repeated result are refused with exact iron accounting.`)
      return
    }

    if (testWorkbenchShiftOrigin) {
      // The first stack starts at nine; picking up 64 fills it and leaves
      // nine independently attested units in the second backpack slot.
      await receiveFurnaceMaterial('cobblestone', 64, 37, true, 9)
      assert.equal(itemName(state.slots[36]), 'cobblestone:64')
      let live = await open()
      live = await action(live, 37, 1, 0)
      live = await action(live, 38, 1, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:64')
      assert.equal(itemName(live.items[2]), 'cobblestone:9', 'separate origin must occupy its own cell')
      live = await action(live, 2, 1, 0)
      assert.equal(itemName(live.items[38]), 'cobblestone:9')
      live = await action(live, 38, 0, 0)
      live = await action(live, 2, 0, 1)
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[2]), 'cobblestone:1')
      live = await action(live, 38, 1, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:64')
      assert.equal(itemName(live.items[2]), 'cobblestone:9')
      assert.equal(itemName(live.items[38]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:64', 37: 'cobblestone:9' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: Same-item origins stage separately, return independently, and top up their exact cells.`)
      return
    }

    if (testWorkbenchShiftStage) {
      await receiveFurnaceMaterial('redstone', 2, 37, true)
      state.bot.chat('/give @s minecraft:dirt 1')
      await wait(() => itemName(state.slots[38]) === 'dirt:1', 'invalid grid staging fixture missing')
      let live = await open()
      live = await action(live, 39, 1, 0, false)
      assert.equal(itemName(live.items[39]), 'dirt:1')
      live = await action(live, 37, 1, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:9')
      assert.equal(itemName(live.items[37]), null)
      await verifyCursor(live, null)
      live = await action(live, 38, 1, 0)
      assert.equal(itemName(live.items[2]), 'redstone:2')
      assert.equal(itemName(live.items[38]), null)
      live = await action(live, 1, 0, 1)
      await verifyCursor(live, 'cobblestone:5')
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:4')
      assert.equal(itemName(live.items[37]), 'cobblestone:5')
      live = await action(live, 37, 1, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:9')
      assert.equal(itemName(live.items[2]), 'redstone:2')
      assert.equal(itemName(live.items[3]), null)
      assert.equal(itemName(live.items[37]), null)
      await verifyCursor(live, null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'redstone:2', 38: 'dirt:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: native workbench Shift-staging finds the next empty slot and re-merges only exact backed units.`)
      return
    }

    if (testWorkbenchShiftReturn) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 2, 3, 4, 6, 7, 8, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 9, 1, 0, false)
      await verifyCursor(live, 'cobblestone:1')
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[0]), 'furnace:1')
      live = await action(live, 9, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[9]), null)
      for (const cell of [1, 2, 3, 4, 6, 7, 8]) {
        assert.equal(itemName(live.items[cell]), 'cobblestone:1')
      }
      assert.equal(itemName(live.items[37]), 'cobblestone:2')
      await verifyCursor(live, null)
      live = await action(live, 9, 1, 0, false)
      live = await action(live, 37, 0, 0)
      live = await action(live, 9, 0, 1)
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[0]), 'furnace:1')
      live = await action(live, 0, 1, 0)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:1', 44: 'furnace:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: grid Shift-return refunds only the chosen cell, invalidates the result, and permits one exact recraft without loss.`)
      return
    }

    if (testWorkbenchBackpackSplit) {
      let live = await open()
      live = await action(live, 37, 0, 1)
      await verifyCursor(live, 'cobblestone:5')
      assert.equal(itemName(live.items[37]), 'cobblestone:4')
      live = await action(live, 1, 0, 1)
      await verifyCursor(live, 'cobblestone:4')
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      live = await action(live, 38, 0, 1, false)
      assert.equal(itemName(live.items[38]), null)
      await verifyCursor(live, 'cobblestone:4')
      live = await action(live, 37, 0, 1)
      assert.equal(itemName(live.items[37]), 'cobblestone:5')
      await verifyCursor(live, 'cobblestone:3')
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[37]), 'cobblestone:8')
      await verifyCursor(live, null)
      live = await action(live, 37, 0, 1)
      assert.equal(itemName(live.items[37]), 'cobblestone:4')
      await verifyCursor(live, 'cobblestone:4')
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: native workbench backpack right-click halves visible trusted input, returns one to exact origin, and close preserves all items.`)
      return
    }

    if (testWorkbenchHotbarSplit) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      live = await action(live, 1, 0, 1)
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      assert.equal(itemName(live.items[37]), 'cobblestone:8')
      live = await action(live, 1, 2, 1, false)
      live = await action(live, 1, 2, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:8')
      assert.equal(itemName(live.items[37]), 'cobblestone:1')
      live = await action(live, 1, 2, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      assert.equal(itemName(live.items[37]), 'cobblestone:8')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9' })
      assert.equal(state.drops.length, 1, 'swapping backed portions created a ground item')
      console.log(`PASS ${state.version}: number keys swap portions only in their exact origin; no item is spent on close.`)
      return
    }

    if (testWorkbenchHotbarGrid) {
      let live = await open()
      live = await action(live, 1, 2, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:9', 'number key must project the entire trusted stack')
      assert.equal(itemName(live.items[37]), null)
      await verifyCursor(live, null)
      live = await action(live, 1, 2, 8, false)
      live = await action(live, 1, 2, 40, false)
      assert.equal(itemName(live.items[1]), 'cobblestone:9')
      assert.equal(itemName(live.items[45]), null)
      live = await action(live, 1, 2, 0)
      assert.equal(itemName(live.items[1]), null)
      assert.equal(itemName(live.items[37]), 'cobblestone:9')
      live = await action(live, 2, 2, 0)
      assert.equal(itemName(live.items[2]), 'cobblestone:9')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9' })
      assert.equal(state.drops.length, 1, 'grid transfer spawned an extra item')
      assert.ok(state.removals.includes(state.drops[0].entityId), 'original material was not picked up')
      console.log(`PASS ${state.version}: grid number keys stage and return the exact original stack without cursor, offhand swap or close-time loss.`)
      return
    }

    if (testWorkbenchDropper) {
      await teleport(server, state, [x, 4, 5.5])
      const index = state.drops.length
      state.bot.chat('/morecore test-item redstone 2')
      await wait(() => state.drops.length === index + 1, 'trusted redstone must spawn')
      positionPacket(state, [x + 2, 4, 5.5])
      const source = () => state.slots.findIndex(stack => itemName(stack) === 'redstone:2')
      await wait(() => state.removals.includes(state.drops[index].entityId) && source() >= 9,
        'trusted redstone must be picked up')
      const redstoneSlot = source()
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 2, 3, 4, 6, 7, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 37, 0, 0)
      live = await action(live, redstoneSlot + 1, 0, 0)
      live = await action(live, 5, 0, 1)
      live = await action(live, redstoneSlot + 1, 0, 0)
      assert.equal(itemName(live.items[0]), null, 'center redstone cannot preview a dropper')
      live = await action(live, 0, 1, 0, false)
      live = await action(live, 5, 0, 0)
      live = await action(live, 8, 0, 0)
      assert.equal(itemName(live.items[0]), 'dropper:1', 'bottom-middle redstone must preview a dropper')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:2', [redstoneSlot]: 'redstone:1', 44: 'dropper:1'
      })
      assert.equal(state.drops.length, index + 1)
      console.log(`PASS ${state.version}: true 3x3 dropper requires its hollow center and bottom redstone, then consumes exactly seven cobblestone and one redstone.`)
      return
    }

    if (testWorkbenchMetalConversion) {
      const metal = testWorkbenchIronConversion ? 'iron' : 'gold'
      await receiveFurnaceMaterial(`${metal}_ingot`, 2, 37, true)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(37, {}, { 37: null, cursor: `${metal}_ingot:2` }, 'lift two trusted ingots')
      await personal(4, { mouseButton: 1 }, { 0: `${metal}_nugget:9`, 4: `${metal}_ingot:1`, cursor: `${metal}_ingot:1` },
        'preview unpacking exactly one ingot')
      await personal(37, {}, { 37: `${metal}_ingot:1`, cursor: null }, 'return spare ingot')
      await personal(0, { mode: 1 }, { 0: null, 4: null, 44: `${metal}_nugget:9` }, 'create nine actual nuggets')
      const stage = async (window, cells) => {
        let view = await action(window, 45, 0, 0)
        for (const cell of cells) view = await action(view, cell, 0, 1)
        if (cells.length < 9) view = await action(view, 45, 0, 0)
        return view
      }
      const cells = [1, 2, 3, 4, 5, 6, 7, 8, 9]
      let live = await stage(await open(), cells.slice(0, 8))
      assert.equal(itemName(live.items[0]), null, 'eight nuggets cannot make an ingot')
      await close(await action(live, 0, 1, 0, false))
      assert.equal(itemName(state.slots[44]), `${metal}_nugget:9`)
      live = await stage(await open(), cells)
      assert.equal(itemName(live.items[0]), `${metal}_ingot:1`)
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: `${metal}_ingot:2` })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: one ingot unpacked to nine and recombined exactly once; spare and invalid grids preserved.`)
      return
    }

    if (testWorkbenchFermentedEye) {
      for (const [index, item] of ['spider_eye', 'sugar', 'brown_mushroom', 'red_mushroom'].entries()) {
        await receiveFurnaceMaterial(item, 2, 37 + index, true)
      }
      const stage = async (window, inputs) => {
        let view = window
        for (const [source, cell] of inputs) {
          view = await action(view, source, 0, 0)
          view = await action(view, cell, 0, 1)
          view = await action(view, source, 0, 0)
        }
        return view
      }
      let live = await stage(await open(), [[39, 3], [38, 8], [41, 5]])
      assert.equal(itemName(live.items[0]), null, 'red mushroom may not preview a fermented eye')
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'spider_eye:2', 38: 'sugar:2', 39: 'brown_mushroom:2', 40: 'red_mushroom:2'
      })
      live = await stage(await open(), [[39, 9], [38, 3], [40, 4]])
      assert.equal(itemName(live.items[0]), 'fermented_spider_eye:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'spider_eye:1', 38: 'sugar:1', 39: 'brown_mushroom:1', 40: 'red_mushroom:2',
        44: 'fermented_spider_eye:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: shapeless fermented eye requires the brown mushroom and spends each ingredient once.`)
      return
    }

    if (testWorkbenchGoldenFruit) {
      const metal = testWorkbenchGoldenApple ? 'gold_ingot' : 'gold_nugget'
      const fruit = testWorkbenchGoldenApple ? 'apple' : testWorkbenchGlisteringMelon ? 'melon_slice' : 'carrot'
      const result = testWorkbenchGlisteringMelon ? 'glistering_melon_slice:1' : `golden_${fruit}:1`
      await receiveFurnaceMaterial(metal, 9, 37, true)
      await receiveFurnaceMaterial(fruit, 2, 38, true)
      const stage = async (window, center) => {
        let view = await action(window, 38, 0, 0)
        for (const cell of [1, 2, 3, 4, 5, 6, 7, 8, 9].filter(cell => cell !== center)) {
          view = await action(view, cell, 0, 1)
        }
        view = await action(view, 38, 0, 0)
        assert.equal(itemName(view.items[0]), null)
        view = await action(view, 39, 0, 0)
        view = await action(view, center, 0, 1)
        return action(view, 39, 0, 0)
      }
      let live = await stage(await open(), 4)
      assert.equal(itemName(live.items[0]), null, 'fruit outside the center cannot preview')
      await close(await action(live, 0, 1, 0, false))
      assert.equal(itemName(state.slots[37]), `${metal}:9`)
      assert.equal(itemName(state.slots[38]), `${fruit}:2`)
      live = await stage(await open(), 5)
      assert.equal(itemName(live.items[0]), result)
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      const cooked = { 36: 'cobblestone:9', 37: `${metal}:1`, 38: `${fruit}:1` }
      assert.deepEqual(liveState(), { ...cooked, 44: result })
      if (testWorkbenchGlisteringMelon) {
        assertFurnaceGround()
        console.log(`PASS ${state.version}: one centered melon slice and eight nuggets produce one glistering melon slice with exact leftovers.`)
        return
      }
      if (testWorkbenchGoldenApple) {
        assertFurnaceGround()
        console.log(`PASS ${state.version}: eight gold ingots and one centered apple produce one ordinary golden apple with exact leftovers.`)
        return
      }
      const health = []
      const bot = state.bot
      bot._client.on('update_health', packet => health.push(packet))
      for (const [amount, food] of [[20, 20], [20, 15], [4, 14]]) {
        const first = health.length
        bot.chat('/morecore test-vitals exhaust ' + amount)
        await wait(() => health.slice(first).some(p => p.health === 20 && p.food === food && p.foodSaturation === 0),
          'could not prepare exact appetite')
      }
      bot.setQuickBarSlot(8)
      const firstHealth = health.length
      bot._client.write('use_item', { hand: 0, sequence: ++state.action, rotation: { x: 0, y: 0 } })
      await sleep(600)
      assert.equal(itemName(state.slots[44]), 'golden_carrot:1', 'golden carrot completed too early')
      assert.equal(health.length, firstHealth)
      await wait(() => itemName(state.slots[44]) === null && health.slice(firstHealth).some(p =>
        p.health === 20 && p.food === 20 && Math.abs(p.foodSaturation - 14.400001) < 0.00001
      ), 'crafted golden carrot did not complete as a real meal')
      assert.deepEqual(liveState(), cooked)
      assertFurnaceGround()
      console.log(`PASS ${state.version}: eight nuggets craft one authentic golden carrot, which restores six food and exact saturation.`)
      return
    }

    if (testWorkbenchRabbitStew) {
      const inputs = ['bowl', 'baked_potato', 'carrot', 'cooked_rabbit', 'red_mushroom']
      for (const [i, name] of inputs.entries()) await receiveFurnaceMaterial(name, 2, 37 + i, true)
      let live = await open()
      for (const [i, cell] of [9, 2, 5, 6, 1].entries()) {
        assert.equal(itemName(live.items[0]), null, 'fewer than five exact ingredients must not preview')
        live = await action(live, 38 + i, 0, 0)
        live = await action(live, cell, 0, 1)
        live = await action(live, 38 + i, 0, 0)
      }
      assert.equal(itemName(live.items[0]), 'rabbit_stew:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(await action(live, 0, 1, 0, false))
      assert.deepEqual(liveState(), {
        36: 'cobblestone:9', 37: 'bowl:1', 38: 'baked_potato:1',
        39: 'carrot:1', 40: 'cooked_rabbit:1', 41: 'red_mushroom:1', 44: 'rabbit_stew:1'
      })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: five exact shapeless ingredients made one rabbit stew, each spare and rejected repeat preserved.`)
      return
    }

    if (testWorkbenchObserver) {
      const bot = state.bot
      const ore = new Vec3(table.x + 1, 4, table.z + 1)
      const mode = async next => {
        bot.chat('/gamemode ' + next)
        await wait(() => bot.game.gameMode === next, 'observer fixture mode missing: ' + next)
      }
      const sneak = value => {
        if (state.legacy) bot._client.write('entity_action', {
          entityId: bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
        else bot._client.write('player_input', { inputs: { shift: value } })
      }
      const Item = prismarineItem(bot.registry)
      await mode('creative')
      await bot.creative.setInventorySlot(42, new Item(bot.registry.itemsByName.nether_quartz_ore.id, 1))
      bot.setQuickBarSlot(6)
      sneak(true)
      interact(ore.offset(0, -1, 0))
      await wait(() => bot.blockAt(ore)?.name === 'nether_quartz_ore', 'actual quartz ore not placed')
      sneak(false)
      await bot.creative.setInventorySlot(42, null)
      await mode('survival')
      await wait(() => itemName(state.slots[42]) === null, 'test tool slot not restored')
      bot.chat('/morecore test-pickaxe wooden_pickaxe')
      await wait(() => itemName(state.slots[42]) === 'wooden_pickaxe:1', 'trusted wooden tool not issued')
      const mark = state.drops.length
      const dig = status => bot._client.write('block_dig', {
        status, location: ore, face: 2, sequence: ++state.action
      })
      positionPacket(state, [x + 2, 4, 5.5])
      dig(0)
      await sleep(2500)
      dig(2)
      const quartz = () => state.drops.slice(mark).find(drop =>
        drop.x === ore.x + 0.5 && drop.y === ore.y + 0.125 && drop.z === ore.z + 0.5 &&
        itemName(state.dropItems.get(drop.entityId)) === 'quartz:1')
      await wait(() => bot.blockAt(ore)?.name === 'air' && quartz(), 'mined quartz was not spawned')
      const id = quartz().entityId
      positionPacket(state, [ore.x + 0.5, 4, ore.z + 0.5])
      await wait(() => itemName(state.slots[37]) === 'quartz:1' && state.removals.includes(id),
        'mined quartz did not enter the authoritative backpack')
      furnaceFixtureIds.add(id)
      // The narrow workbench deliberately refuses trusted tools in its backpack.
      // Set the worn pickaxe aside in the actual offhand until the menu is closed.
      const minedTool = state.slots[42]
      const swapTool = () => bot._client.write('block_dig', {
        status: 6, location: ore, face: 2, sequence: ++state.action
      })
      swapTool()
      await wait(() => !itemName(state.slots[42]) && itemName(state.slots[45]) === 'wooden_pickaxe:1',
        'mining tool did not move to the offhand before crafting')
      assert.deepEqual(state.slots[45], minedTool)
      await receiveFurnaceMaterial('redstone', 3, 38, true)
      const stage = async (window, quartzCell) => {
        let view = window
        for (const [slot, cells] of [[37, [1, 2, 3, 7, 8, 9]], [39, [4, 5, 6].filter(cell => cell !== quartzCell)], [38, [quartzCell]]]) {
          view = await action(view, slot, 0, 0)
          for (const cell of cells) view = await action(view, cell, 0, 1)
          if (slot !== 38) view = await action(view, slot, 0, 0)
        }
        return view
      }
      let live = await stage(await open(), 5)
      assert.equal(itemName(live.items[0]), null, 'quartz in the center must not preview')
      await close(await action(live, 0, 1, 0, false))
      assert.equal(itemName(state.slots[37]), 'quartz:1')
      live = await stage(await open(), 4)
      assert.equal(itemName(live.items[0]), 'observer:1')
      live = await action(live, 0, 1, 0)
      await close(await action(live, 0, 1, 0, false))
      swapTool()
      await wait(() => !itemName(state.slots[45]) && itemName(state.slots[42]) === 'wooden_pickaxe:1',
        'mining tool did not return intact after crafting')
      assert.deepEqual(state.slots[42], minedTool)
      assert.deepEqual(liveState(), { 36: 'cobblestone:3', 38: 'redstone:1', 42: 'wooden_pickaxe:1', 44: 'observer:1' })
      assertFurnaceGround()
      console.log(`PASS ${state.version}: mined quartz was consumed once by the mirrored observer recipe; wrong pattern and replay were neutral.`)
      return
    }

    if (testWorkbenchPiston) {
      const receiveExtra = async (item, quantity) => {
        await teleport(server, state, [x, 4, 5.5])
        const index = state.drops.length
        state.bot.chat(`/morecore test-item ${item} ${quantity}`)
        await wait(() => state.drops.length === index + 1, 'recipe fixture did not spawn ' + item)
        positionPacket(state, [x + 2, 4, 5.5])
        const slot = () => state.slots.findIndex(stack => itemName(stack) === `${item}:${quantity}`)
        await wait(() => state.removals.includes(state.drops[index].entityId) && slot() >= 9,
          'recipe fixture did not pick up ' + item)
        return slot()
      }
      const logSlot = await receiveExtra('oak_log', 2)
      const personal = async (slot, options, changes, label) => {
        const expected = { ...liveState(), ...changes }
        for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
        await perform(slot, options, true, expected, label)
      }
      await personal(logSlot, {}, { [logSlot]: null, cursor: 'oak_log:2' }, 'lift two logs in player inventory')
      await personal(1, {}, { 0: 'oak_planks:4', 1: 'oak_log:2', cursor: null }, 'make ordinary plank preview')
      await personal(0, { mode: 1 }, { 0: null, 1: null, 44: 'oak_planks:8' }, 'craft eight trusted planks')
      const ironSlot = await receiveExtra('iron_ingot', 3)
      const redstoneSlot = await receiveExtra('redstone', 3)
      const stage = async (view, correct) => {
        const rows = [[45, [1, 2, 3]], [37, [4, 6, 7, 9]],
          [ironSlot + 1, [correct ? 5 : 8]], [redstoneSlot + 1, [correct ? 8 : 5]]]
        for (const [slot, cells] of rows) {
          view = await action(view, slot, 0, 0)
          for (const cell of cells) view = await action(view, cell, 0, 1)
          view = await action(view, slot, 0, 0)
        }
        return view
      }
      let live = await stage(await open(), false)
      assert.equal(itemName(live.items[0]), null, 'swapped iron/redstone must not preview')
      live = await action(live, 0, 1, 0, false)
      await close(live)
      assert.equal(itemName(state.slots[44]), 'oak_planks:8')
      assert.equal(itemName(state.slots[36]), 'cobblestone:9')
      assert.equal(itemName(state.slots[ironSlot]), 'iron_ingot:3')
      assert.equal(itemName(state.slots[redstoneSlot]), 'redstone:3')

      live = await stage(await open(), true)
      assert.equal(itemName(live.items[0]), 'piston:1')
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'piston:1')
      live = await action(live, 40, 0, 0)
      await verifyCursor(live, null)
      live = await stage(live, true)
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.equal(itemName(state.slots[44]), 'oak_planks:2')
      assert.equal(itemName(state.slots[36]), 'cobblestone:1')
      assert.equal(itemName(state.slots[ironSlot]), 'iron_ingot:1')
      assert.equal(itemName(state.slots[redstoneSlot]), 'redstone:1')
      assert.equal(itemName(state.slots[39]), 'piston:2')
      assert.equal(state.drops.length, 4)
      console.log(`PASS ${state.version}: 2×2 planks feed the true 3×3 piston recipe, which rejects swapped materials and debits its four sources exactly.`)
      return
    }

    if (testWorkbenchShiftRemainder) {
      const ring = [1, 2, 3, 4, 6, 7, 8, 9]
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of ring) {
        for (let n = 0; n < (cell === 1 ? 3 : 2); n++) live = await action(live, cell, 0, 1)
      }
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[0]), 'furnace:1')
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[45]), 'furnace:2')
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[1]), 'cobblestone:1', 'Shift discarded the outstanding grid reservation')
      assert.ok(live.items.slice(2, 10).every(item => !count(item)))
      assert.equal(itemName(live.items[37]), null, 'leftover was shown in two places')
      live = await action(live, 0, 1, 0, false)
      live = await action(live, 1, 1, 0)
      assert.equal(itemName(live.items[1]), null)
      assert.equal(itemName(live.items[37]), 'cobblestone:1')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:1', 44: 'furnace:2' })
      assert.equal(state.drops.length, 1)
      console.log(`PASS ${state.version}: Shift paid two complete recipes while leaving exactly one backed surplus cell.`)
      return
    }

    if (testWorkbenchShiftStack) {
      const stoneStacks = () => state.slots.slice(9, 45).filter(item => itemName(item) === 'stone:64').length
      for (let count = 1; count <= 35; count++) {
        state.bot.chat('/give @s minecraft:stone 64')
        await wait(() => stoneStacks() === count, 'could not seed exact full authoritative backpack')
      }

      const stage = async () => {
        let view = await open()
        view = await action(view, 37, 0, 0)
        for (const cell of [1, 2, 3, 4, 6, 7, 8, 9]) {
          view = await action(view, cell, 0, 1)
          view = await action(view, cell, 0, 1)
        }
        assert.equal(itemName(view.items[0]), 'furnace:1')
        return view
      }
      let live = await stage()
      live = await action(live, 5, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'extra center cell must invalidate furnace recipe')
      live = await action(live, 0, 1, 0, false)
      live = await action(live, 5, 0, 0)
      live = await action(live, 1, 0, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:3')
      live = await action(live, 0, 1, 0, false)
      assert.equal(itemName(live.items[0]), 'furnace:1', 'full backpack consumed the staged recipe')
      assert.equal(itemName(live.items[1]), 'cobblestone:3')
      await close(live)
      assert.equal(itemName(state.slots[36]), 'cobblestone:17')
      assert.equal(stoneStacks(), 35)

      state.bot.chat('/clear @s minecraft:stone 64')
      await wait(() => stoneStacks() === 34, 'could not free one authoritative output slot')
      live = await stage()
      live = await action(live, 1, 0, 0)
      live = await action(live, 0, 1, 0)
      assert.ok(live.items[0] == null || itemName(live.items[0]) === null, 'depleted recipe still previewed')
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      assert.ok(live.items.slice(2, 10).every(item => !count(item)), 'more than the paid surplus was retained')
      await close(live)
      assert.equal(itemName(state.slots[36]), 'cobblestone:1')
      assert.equal(state.slots.slice(9, 45).filter(item => itemName(item) === 'furnace:2').length, 1)
      assert.equal(stoneStacks(), 34)
      assert.equal(state.drops.length, 1)
      console.log(`PASS ${state.version}: Shift crafts two from mixed-height stacks, wrong shape and full inventory consume nothing.`)
      return
    }

    if (testWorkbenchGridStack) {
      const split = async () => {
        let view = await open()
        view = await action(view, 37, 0, 0)
        view = await action(view, 1, 0, 0)
        assert.equal(itemName(view.items[1]), 'cobblestone:17')
        await verifyCursor(view, null)
        view = await action(view, 1, 0, 1)
        assert.equal(itemName(view.items[1]), 'cobblestone:8')
        await verifyCursor(view, 'cobblestone:9')
        return view
      }
      let live = await split()
      live = await action(live, 2, 0, 0)
      assert.equal(itemName(live.items[2]), 'cobblestone:9')
      await close(live)
      assert.equal(itemName(state.slots[36]), 'cobblestone:17', 'closing spent the staged stacks')
      live = await split()
      for (const cell of [2, 3, 4, 6, 7, 8, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 1, 0, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:10')
      assert.equal(itemName(live.items[0]), 'furnace:1')
      live = await action(live, 0, 1, 0)
      assert.ok(live.items[0] == null || itemName(live.items[0]) === null, 'depleted recipe still previewed')
      assert.equal(itemName(live.items[1]), 'cobblestone:9')
      assert.ok(live.items.slice(2, 10).every(item => !count(item)), 'more than the paid surplus was retained')
      await close(live)
      assert.equal(itemName(state.slots[36]), 'cobblestone:9', 'whole staged stacks were spent instead of one per cell')
      assert.equal(itemName(state.slots[44]), 'furnace:1')
      assert.equal(state.drops.length, 1, 'staged surplus became a ground item')
      console.log(`PASS ${state.version}: grid whole placement, rounded-up split, same-source merge, abort restores 17; craft debits eight and returns nine.`)
      return
    }

    if (testWorkbenchIngredientDrop) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 3, 4, 5, 6, 7, 9]) live = await action(live, cell, 0, 1)
      await verifyCursor(live, 'stick:8')
      const look = yaw => {
        const flags = state.legacy ? { onGround: true }
          : { flags: { onGround: true, hasHorizontalCollision: false } }
        state.bot._client.write('look', { yaw, pitch: 0, ...flags })
      }
      const before = state.drops.length
      look(0)
      live = await action(live, -999, 0, 1)
      await verifyCursor(live, 'stick:7')
      look(180)
      live = await action(live, -999, 0, 0)
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[0]), 'ladder:3')
      live = await action(live, -999, 0, 0, false)
      const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
      await wait(() => drops().length === 2, 'missing exact ingredient cursor throws')
      assert.deepEqual(drops().sort(), ['stick:1', 'stick:7'])
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stick:7' })
      console.log(`PASS ${state.version}: ingredient cursor drops one/all without dropping reserved grid items.`)
      return
    }

    if (testWorkbenchBackpackThrow) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 3, 4, 5, 6, 7, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 37, 4, 1, false)
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[37]), 'stick:8')
      const look = yaw => {
        const flags = state.legacy ? { onGround: true }
          : { flags: { onGround: true, hasHorizontalCollision: false } }
        state.bot._client.write('look', { yaw, pitch: 0, ...flags })
      }
      const before = state.drops.length
      look(0)
      live = await action(live, 37, 4, 0)
      assert.equal(itemName(live.items[37]), 'stick:7')
      look(180)
      live = await action(live, 37, 4, 1)
      assert.equal(itemName(live.items[37]), null)
      assert.equal(itemName(live.items[0]), 'ladder:3')
      live = await action(live, 37, 4, 1, false)
      const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
      await wait(() => drops().length === 2, 'missing exact workbench backpack throws')
      assert.deepEqual(drops().sort(), ['stick:1', 'stick:7'])
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stick:7' })
      console.log(`PASS ${state.version}: backpack Q throws visible units only; staged recipe retains all seven backed sticks.`)
      return
    }

    if (testWorkbenchGridThrow) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 3, 4, 5, 6, 7, 9]) {
        live = await action(live, cell, 0, 1)
        live = await action(live, cell, 0, 1)
      }
      live = await action(live, 1, 4, 0, false)
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[0]), 'ladder:3')
      const look = yaw => {
        const flags = state.legacy ? { onGround: true }
          : { flags: { onGround: true, hasHorizontalCollision: false } }
        state.bot._client.write('look', { yaw, pitch: 0, ...flags })
      }
      const before = state.drops.length
      look(0)
      live = await action(live, 1, 4, 0)
      assert.equal(itemName(live.items[1]), 'stick:1')
      assert.equal(itemName(live.items[3]), 'stick:2')
      look(180)
      live = await action(live, 3, 4, 1)
      assert.equal(itemName(live.items[3]), null)
      assert.equal(itemName(live.items[0]), null)
      live = await action(live, 3, 4, 1, false)
      await verifyCursor(live, null)
      const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
      await wait(() => drops().length === 2, 'missing exact workbench ingredient throws')
      assert.deepEqual(drops().sort(), ['stick:1', 'stick:2'])
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stick:12' })
      console.log(`PASS ${state.version}: grid Q and Ctrl+Q debit only the targeted backed ingredient cell.`)
      return
    }

    if (testWorkbenchResultThrow) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 3, 4, 5, 6, 7, 9]) {
        live = await action(live, cell, 0, 1)
        live = await action(live, cell, 0, 1)
      }
      live = await action(live, 0, 4, 0, false)
      live = await action(live, 37, 0, 0)
      live = await action(live, 0, 4, 1, false)
      assert.equal(itemName(live.items[0]), 'ladder:3')
      const flags = state.legacy ? { onGround: true }
        : { flags: { onGround: true, hasHorizontalCollision: false } }
      state.bot._client.write('look', { yaw: 0, pitch: 0, ...flags })
      const before = state.drops.length
      live = await action(live, 0, 4, 0)
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[0]), 'ladder:3')
      assert.equal(itemName(live.items[1]), 'stick:1')
      const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
      await wait(() => drops().length === 1, 'missing exact workbench result throw')
      assert.deepEqual(drops(), ['ladder:3'])
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stick:8' })
      console.log(`PASS ${state.version}: Q throws exactly one 3×3 recipe and retains the next staged batch.`)
      return
    }

    if (testWorkbenchPaidDrop) {
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 3, 4, 5, 6, 7, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 37, 0, 0)
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'ladder:3')
      const look = yaw => {
        const flags = state.legacy ? { onGround: true }
          : { flags: { onGround: true, hasHorizontalCollision: false } }
        state.bot._client.write('look', { yaw, pitch: 0, ...flags })
      }
      const before = state.drops.length
      look(0)
      live = await action(live, -999, 0, 1)
      await verifyCursor(live, 'ladder:2')
      look(180)
      live = await action(live, -999, 0, 0)
      await verifyCursor(live, null)
      live = await action(live, -999, 0, 0, false)
      const drops = () => state.drops.slice(before).map(drop => itemName(state.dropItems.get(drop.entityId))).filter(Boolean)
      await wait(() => drops().length === 2, 'missing distinct paid cursor drop entities')
      assert.deepEqual(drops().sort(), ['ladder:1', 'ladder:2'])
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stick:8' })
      console.log(`PASS ${state.version}: backed workbench cursor throws one then the remainder with no repeat recipe debit.`)
      return
    }

    if (testWorkbenchCappedOutput) {
      await receiveFurnaceMaterial('ladder', 62, 37, true)
      assert.equal(itemName(state.slots[37]), 'ladder:62', 'trusted partial ladder stack missing')
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 3, 4, 5, 6, 7, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 37, 0, 0)
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'ladder:3')
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[38]), 'ladder:64')
      await verifyCursor(live, 'ladder:1')
      live = await action(live, 38, 0, 0, false)
      await verifyCursor(live, 'ladder:1')
      await close(live)
      assert.deepEqual(liveState(), { 36: 'stick:8', 37: 'ladder:64', 44: 'ladder:1' })
      assert.equal(state.drops.length, 2, 'partial output placement spawned a drop')
      console.log(`PASS ${state.version}: paid left-click output fills only capacity and close retains one exact remainder.`)
      return
    }

    if (testWorkbenchLadder) {
      const stage = async view => {
        view = await action(view, 37, 0, 0)
        for (const cell of [1, 3, 4, 5, 6, 7, 9]) view = await action(view, cell, 0, 1)
        assert.equal(itemName(view.items[0]), 'ladder:3')
        return view
      }
      let live = await stage(await open())
      live = await action(live, 2, 0, 1)
      assert.equal(itemName(live.items[0]), null, 'extra ingredient cannot match ladder recipe')
      live = await action(live, 37, 0, 0)
      live = await action(live, 2, 0, 0)
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[0]), 'ladder:3')
      live = await action(live, 0, 0, 1)
      await verifyCursor(live, 'ladder:3')
      assert.equal(itemName(live.items[37]), 'stick:8')
      assert.equal(itemName(live.items[45]), null)
      live = await action(live, 38, 0, 1)
      await verifyCursor(live, 'ladder:2')
      assert.equal(itemName(live.items[38]), 'ladder:1')
      live = await action(live, 38, 0, 0)
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[38]), 'ladder:3')
      live = await stage(live)
      live = await action(live, 37, 0, 0)
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      await close(live)
      assert.equal(itemName(state.slots[36]), 'stick:1')
      assert.equal(itemName(state.slots[37]), 'ladder:6')
      assert.equal(itemName(state.slots[44]), null)
      assert.equal(itemName(state.cursor), null)
      assert.equal(state.drops.length, 1, 'recipe spawned an unexpected ground item')
      console.log(`PASS ${state.version}: seven sticks in an H yield three ladders; split pickup and Shift both conserve exact counts.`)
      return
    }

    if (testWorkbenchPickup) {
      let live = await open()
      assert.equal(itemName(live.items[37]), 'cobblestone:9')
      const pickup = async (item, destination, playerX = destination) => {
        const first = state.drops.length
        state.bot.chat('/morecore test-item ' + item + ' 1')
        const drop = () => state.drops.slice(first).find(p => p.x === destination && p.y === 4.125 && p.z === 5.5)
        await wait(drop, 'exact named pickup fixture did not spawn')
        positionPacket(state, [playerX, 4, 5.5])
        await wait(() => state.removals.includes(drop().entityId), 'ordinary pickup fixture did not reconcile')
      }
      const first = state.packets.length
      await pickup('stone', x + 4)
      const refreshed = () => since(first, 'window_items', live.windowId)
      await wait(() => refreshed() || since(first, 'close_window', live.windowId),
        'did not observe the workbench pickup consequence')
      assert.equal(since(first, 'close_window', live.windowId), undefined, 'pristine workbench closed on ordinary pickup')
      live = refreshed()
      assert.equal(itemName(live.items[38]), 'stone:1')
      live = await action(live, 37, 0, 0)
      live = await action(live, 1, 0, 1)
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      const staged = state.packets.length
      await pickup('andesite', x + 6, x + 5.3)
      const stagedRefresh = () => since(staged, 'window_items', live.windowId)
      await wait(() => stagedRefresh() || since(staged, 'close_window', live.windowId),
        'staged projection did not react to unrelated pickup')
      assert.equal(since(staged, 'close_window', live.windowId), undefined, 'unrelated pickup closed an unchanged grid')
      live = stagedRefresh()
      assert.equal(itemName(live.items[1]), 'cobblestone:1')
      assert.equal(itemName(live.items[37]), 'cobblestone:8')
      assert.equal(itemName(live.items[39]), 'andesite:1')
      await verifyCursor(live, null)

      const invalidated = state.packets.length
      const expectedDropX = Math.floor(x + 5.3) + 2.5
      await pickup('cobblestone', expectedDropX, x + 6.1)
      await wait(() => since(invalidated, 'close_window', live.windowId) && since(invalidated, 'window_items', 0),
        'changing a claimed source did not close and restore the authoritative backpack')
      assert.deepEqual(liveState(), { 36: 'cobblestone:10', 37: 'stone:1', 38: 'andesite:1' })
      assert.equal(state.drops.length, 4)
      console.log(`PASS ${state.version}: unrelated pickup preserves staged ingredients; changing their backed source closes without loss.`)
      return
    }

    if (testWorkbenchCursorRemainder) {
      const ring = [1, 2, 3, 4, 6, 7, 8, 9]
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of ring) {
        live = await action(live, cell, 0, 1)
        live = await action(live, cell, 0, 1)
      }
      live = await action(live, 37, 0, 0)
      assert.equal(itemName(live.items[0]), 'furnace:1')
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'furnace:1')
      assert.equal(itemName(live.items[0]), 'furnace:1', 'first cursor pickup lost the remaining recipe')
      for (const cell of ring) assert.equal(itemName(live.items[cell]), 'cobblestone:1')
      assert.equal(itemName(live.items[37]), 'cobblestone:1')
      live = await action(live, 0, 0, 0, false)
      live = await action(live, 37, 0, 0, false)
      await verifyCursor(live, 'furnace:1')
      live = await action(live, 38, 0, 0)
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[0]), 'furnace:1', 'placing paid output lost the remaining recipe')
      assert.equal(itemName(live.items[38]), 'furnace:1')
      live = await action(live, 0, 0, 1)
      await verifyCursor(live, 'furnace:1')
      assert.equal(itemName(live.items[0]), null)
      assert.ok(ring.every(cell => itemName(live.items[cell]) === null))
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:1', 37: 'furnace:2' })
      assert.equal(itemName(state.cursor), null)
      assert.equal(state.drops.length, 1)
      console.log(`PASS ${state.version}: two backed cursor recipes retain grid counts across pickup and placement; no extra result.`)
      return
    }

    if (testWorkbenchPaidSwap) {
      await receiveFurnaceMaterial('granite', 2, 37, true)
      assert.equal(itemName(state.slots[37]), 'granite:2', 'trusted alternate stack missing')
      let live = await open()
      live = await action(live, 37, 0, 0)
      for (const cell of [1, 2, 3, 4, 6, 7, 8, 9]) live = await action(live, cell, 0, 1)
      live = await action(live, 37, 0, 0)
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'furnace:1')
      live = await action(live, 38, 0, 1, false)
      await verifyCursor(live, 'furnace:1')
      live = await action(live, 38, 0, 0)
      assert.equal(itemName(live.items[38]), 'furnace:1')
      await verifyCursor(live, 'granite:2')
      assert.equal(itemName(live.items[45]), null)
      await close(live)
      assert.deepEqual(liveState(), { 36: 'cobblestone:9', 37: 'furnace:1', 44: 'granite:2' })
      assert.equal(state.drops.length, 2, 'swapping paid output spawned a drop')
      console.log(`PASS ${state.version}: backed paid cursor swaps by left click only and preserves both stacks on close.`)
      return
    }

    if (testWorkbenchOutput) {
      const stage = async view => {
        view = await action(view, 37, 0, 0)
        for (const cell of [1, 2, 3, 4, 6, 7, 8, 9]) view = await action(view, cell, 0, 1)
        assert.equal(itemName(view.items[0]), 'furnace:1')
        return action(view, 37, 0, 0)
      }
      let live = await stage(await open())
      live = await action(live, 0, 0, 0)
      await verifyCursor(live, 'furnace:1')
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[37]), 'cobblestone:9')
      assert.ok(live.items.every(item => itemName(item) !== 'furnace:1'), 'reserved furnace was visible twice')
      live = await action(live, 37, 0, 1, false)
      await verifyCursor(live, 'furnace:1')
      assert.equal(itemName(live.items[37]), 'cobblestone:9')
      live = await action(live, 38, 0, 0)
      await verifyCursor(live, null)
      assert.equal(itemName(live.items[38]), 'furnace:1')
      assert.equal(itemName(live.items[45]), null)
      live = await stage(live)
      live = await action(live, 0, 0, 1)
      await verifyCursor(live, 'furnace:1')
      assert.equal(itemName(live.items[38]), 'furnace:1', 'merged home must still hide only the held unit')
      await close(live)
      assert.equal(itemName(state.slots[36]), 'cobblestone:1')
      assert.equal(itemName(state.slots[37]), 'furnace:2')
      assert.equal(itemName(state.slots[44]), null)
      assert.equal(itemName(state.cursor), null)
      assert.equal(state.drops.length, 1, 'reserved result was also dropped')
      console.log(`PASS ${state.version}: native left and right output pickup, one backed cursor item, placement and safe close into its matching stack.`)
      return
    }

    if (testWorkbenchMulti) {
      await teleport(server, state, [x, 4, 5.5])
      state.bot.chat('/morecore test-item cobblestone 4')
      await wait(() => state.drops.length === 2, 'second source stack was not spawned')
      positionPacket(state, [x + 2, 4, 5.5])
      await wait(() => itemName(state.slots[37]) === 'cobblestone:4' && state.removals.includes(state.drops[1].entityId),
        'second real stack did not reach a different slot')

      const stage = async () => {
        let view = await open()
        assert.equal(itemName(view.items[37]), 'cobblestone:64')
        assert.equal(itemName(view.items[38]), 'cobblestone:4')
        view = await action(view, 38, 0, 0)
        for (const cell of [1, 2, 3, 4]) view = await action(view, cell, 0, 1)
        await verifyCursor(view, null)
        view = await action(view, 37, 0, 0)
        await verifyCursor(view, 'cobblestone:64')
        for (const cell of [6, 7, 8, 9]) view = await action(view, cell, 0, 1)
        view = await action(view, 37, 0, 0)
        assert.equal(itemName(view.items[0]), 'furnace:1')
        assert.equal(itemName(view.items[37]), 'cobblestone:60')
        assert.equal(itemName(view.items[38]), null)
        return view
      }

      let live = await stage()
      const first = state.packets.length
      state.bot.chat('/morecore test-item stone 1')
      await wait(() => state.drops.length === 3, 'authoritative inventory edit fixture did not spawn')
      positionPacket(state, [x + 4, 4, 5.5])
      await wait(() => since(first, 'close_window', live.windowId) && since(first, 'window_items', 0) &&
        state.removals.includes(state.drops[2].entityId), 'ordinary pickup did not close and reconcile staged workbench')
      assert.equal(itemName(state.slots[36]), 'cobblestone:64')
      assert.equal(itemName(state.slots[37]), 'cobblestone:4')
      assert.equal(itemName(state.slots[38]), 'stone:1')
      await teleport(server, state, [x + 2, 4, 5.5])

      live = await stage()
      live = await action(live, 0, 1, 0)
      assert.equal(itemName(live.items[0]), null)
      assert.equal(itemName(live.items[37]), 'cobblestone:60')
      assert.equal(itemName(live.items[38]), null)
      assert.equal(itemName(live.items[39]), 'stone:1')
      assert.equal(itemName(live.items[45]), 'furnace:1')
      await close(live)
      assert.equal(itemName(state.slots[36]), 'cobblestone:60')
      assert.equal(itemName(state.slots[37]), null)
      assert.equal(itemName(state.slots[44]), 'furnace:1')
      assert.equal(state.drops.length, 3, 'crafting spawned extra ground entities')
      console.log(`PASS ${state.version}: two real sources debit exactly 4+4; outside inventory edit closes projection without spending either stack.`)
      return
    }

    let live = await open()
    assert.equal(itemName(live.items[37]), 'cobblestone:9')
    live = await action(live, 37, 0, 0)
    await verifyCursor(live, 'cobblestone:9')
    live = await action(live, 1, 0, 1)
    assert.equal(itemName(live.items[1]), 'cobblestone:1')
    await close(live)
    assert.equal(itemName(state.slots[36]), 'cobblestone:9', 'closing spent the staged input')
    assert.equal(state.cursor?.itemCount ?? 0, 0)

    live = await open()
    live = await action(live, 37, 0, 0)
    for (const cell of [1, 2, 3, 4, 6, 7, 8, 9]) live = await action(live, cell, 0, 1)
    assert.equal(itemName(live.items[0]), 'furnace:1')
    live = await action(live, 0, 1, 0, false)
    assert.equal(itemName(live.items[0]), 'furnace:1', 'busy cursor changed the result')
    live = await action(live, 37, 0, 0)
    const stale = live.stateId
    if (!state.legacy) live = await action(live, 0, 1, 0, false, (stale + 1) & 32767)
    live = await action(live, 0, 1, 0)
    assert.ok(live.items.slice(0, 10).every(item => !count(item)), 'committed grid did not clear')
    assert.equal(itemName(live.items[37]), 'cobblestone:1')
    assert.equal(itemName(live.items[45]), 'furnace:1')
    live = await action(live, 0, 1, 0, false)
    assert.equal(live.items.filter(item => itemName(item) === 'furnace:1').length, 1)
    const first = state.packets.length
    await teleport(server, state, [x + 35, 4, 5.5])
    await wait(() => since(first, 'close_window', live.windowId), 'teleport did not close the live table')
    assert.equal(itemName(state.slots[36]), 'cobblestone:1')
    assert.equal(itemName(state.slots[44]), 'furnace:1')
    assert.equal(state.drops.length, 1, 'workbench spawned a ghost stack')
    console.log(`PASS ${state.version}: true 3×3 screen, close rollback, exact 8 cobblestone → 1 furnace commit and teleport close.`)
    return
  }

  const cutCopperWax = process.env.MC_PLAIN_PERSONAL_CUT_COPPER_WAX === '1'
  const copperWax = cutCopperWax || process.env.MC_PLAIN_PERSONAL_COPPER_WAX === '1'
  const copperWaxLabel = cutCopperWax ? 'cut-copper-wax' : 'copper-wax'
  if (!enabled) {
    await receive('stone', 1)
    await perform(36, {}, true, { cursor: 'stone:1' }, 'plain cursor opt-in still works')
    await perform(1, { forged: true }, false, { cursor: 'stone:1' }, 'crafting slot disabled by default')
    if (copperWax) {
      console.log(`PASS ${state.version}: ${copperWaxLabel} mode=default-off; personal grid refuses input.`)
    }
    console.log(`PASS ${state.version}: no crafting grid without separate opt-in.`)
    return
  }

  // Materials come from the same experimental, server-proven ground-source path.
  const receiveMaterial = async (item, quantity, expectedTotal = quantity) => {
    await teleport(server, state, [x, 4, 5.5])
    const previousDrops = state.drops.length
    state.bot.chat(`/morecore test-item ${item} ${quantity}`)
    await wait(() => state.drops.length > previousDrops, `${item}: test ingredient did not spawn`)
    const drop = state.drops[previousDrops]
    positionPacket(state, [x + 2, 4, 5.5])
    const slot = () => Object.keys(liveState()).find(key => liveState()[key] === `${item}:${expectedTotal}`)
    await wait(() => slot() && state.removals.includes(drop.entityId), `${item}: uncollected test ingredient`)
    return Number(slot())
  }
  const act = async (slot, update, message, options = {}, accepted = true) => {
    const expected = { ...liveState(), ...update }
    for (const [key, value] of Object.entries(expected)) if (value === null) delete expected[key]
    await perform(slot, options, accepted, expected, message)
  }

  if (copperWax) {
    const source = state.legacy ? 'stone' : cutCopperWax ? 'cut_copper' : 'copper_block'
    const result = cutCopperWax ? 'waxed_cut_copper' : 'waxed_copper_block'
    const block = await receiveMaterial(source, 2)
    const honey = await receiveMaterial('honeycomb', 2)
    await act(honey, { [honey]: null, cursor: 'honeycomb:2' }, 'lift trusted honeycomb')
    await act(4, { 4: 'honeycomb:2', cursor: null }, 'stage lower-right wax')
    await act(0, {}, 'wax alone cannot craft', {}, false)
    await act(block, { [block]: null, cursor: `${source}:2` }, `lift trusted ${source}`)
    if (state.legacy) {
      assert.equal(state.bot.registry.itemsByName[result], undefined)
      await act(1, { 1: 'stone:2', cursor: null }, 'legacy substitute does not produce copper')
      await act(0, {}, 'legacy substitute has no output', {}, false)
      console.log(`PASS ${state.version}: ${copperWaxLabel} mode=enabled-legacy; stone and honeycomb remain intact.`)
      return
    }
    await act(1, { 1: `${source}:2`, cursor: null, 0: `${result}:1` }, 'preview diagonal waxed copper')
    await act(0, { 0: `${result}:1`, 1: `${source}:1`, 4: 'honeycomb:1', cursor: `${result}:1` }, 'debit one copper and one wax')
    await act(9, { 9: `${result}:1`, cursor: null }, 'store waxed copper')
    assert.deepEqual(liveState(), { 0: `${result}:1`, 1: `${source}:1`, 4: 'honeycomb:1', 9: `${result}:1` })
    console.log(`PASS ${state.version}: ${copperWaxLabel} mode=enabled-modern; one copper and one honeycomb are debited.`)
    return
  }

  const granite = process.env.MC_PLAIN_PERSONAL_GRANITE === '1'
  if (granite || process.env.MC_PLAIN_PERSONAL_ANDESITE === '1') {
    const ingredient = granite ? 'quartz' : 'cobblestone'
    const result = granite ? 'granite' : 'andesite'
    const output = `${result}:${granite ? 1 : 2}`
    const diorite = await receiveMaterial('diorite', 3)
    const source = await receiveMaterial(ingredient, 2)
    await act(diorite, { [diorite]: null, cursor: 'diorite:3' }, 'lift trusted diorite')
    await act(4, { 4: 'diorite:3', cursor: null }, 'stage lower-right diorite')
    await act(0, {}, `one cell cannot craft ${result}`, {}, false)
    await act(source, { [source]: null, cursor: `${ingredient}:2` }, `lift trusted ${ingredient}`)
    await act(1, { 1: `${ingredient}:2`, cursor: null, 0: output }, `preview diagonal ${result}`)
    await act(0, { 0: output, 1: `${ingredient}:1`, 4: 'diorite:2', cursor: output }, `take ${result} and debit one of each`)
    await act(9, { 9: output, cursor: null }, `store crafted ${result}`)
    assert.deepEqual(liveState(), { 0: output, 1: `${ingredient}:1`, 4: 'diorite:2', 9: output })
    console.log(`PASS ${state.version}: personal ${result} debits one diorite and one ${ingredient}.`)
    return
  }

  if (process.env.MC_PLAIN_PERSONAL_DIORITE === '1') {
    const cobble = await receiveMaterial('cobblestone', 3)
    const quartz = await receiveMaterial('quartz', 3)
    await act(cobble, { [cobble]: null, cursor: 'cobblestone:3' }, 'lift trusted cobblestone')
    await act(1, { 1: 'cobblestone:1', cursor: 'cobblestone:2' }, 'stage first cobblestone', { mouseButton: 1 })
    await act(2, { 2: 'cobblestone:1', cursor: 'cobblestone:1' }, 'stage second cobblestone', { mouseButton: 1 })
    await act(cobble, { [cobble]: 'cobblestone:1', cursor: null }, 'set aside spare cobblestone')
    await act(quartz, { [quartz]: null, cursor: 'quartz:3' }, 'lift trusted quartz')
    await act(3, { 3: 'quartz:1', cursor: 'quartz:2' }, 'stage first quartz', { mouseButton: 1 })
    await act(4, { 4: 'quartz:1', cursor: 'quartz:1' }, 'stage wrong striped square', { mouseButton: 1 })
    await act(quartz, { [quartz]: 'quartz:1', cursor: null }, 'set aside spare quartz')
    await act(0, {}, 'striped square cannot craft', {}, false)
    await act(2, { 2: null, cursor: 'cobblestone:1' }, 'take adjacent cobblestone')
    await act(cobble, { [cobble]: 'cobblestone:2', cursor: null }, 'return moved cobblestone')
    await act(4, { 4: null, cursor: 'quartz:1' }, 'take adjacent quartz')
    await act(2, { 2: 'quartz:1', cursor: null }, 'reposition quartz')
    await act(cobble, { [cobble]: null, cursor: 'cobblestone:2' }, 'lift remaining cobblestone')
    await act(4, { 4: 'cobblestone:1', cursor: 'cobblestone:1', 0: 'diorite:2' }, 'preview checkerboard', { mouseButton: 1 })
    await act(cobble, { [cobble]: 'cobblestone:1', cursor: null }, 'return last spare')
    await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, cursor: 'diorite:2' }, 'debit exact inputs')
    await act(9, { 9: 'diorite:2', cursor: null }, 'store crafted diorite')
    assert.deepEqual(liveState(), { [cobble]: 'cobblestone:1', [quartz]: 'quartz:1', 9: 'diorite:2' })
    console.log(`PASS ${state.version}: personal diorite requires a checkerboard and preserves both spare inputs.`)
    return
  }

  if (stems !== undefined) {
    await seedRecipes()
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, stems ? 2 : 1, 'seed sources should be the only dropped entities')
    console.log(`PASS ${state.version}: stem planting ${stems ? 'requires farmland, costs one seed and refuses an occupied stem' : 'default keeps existing placement behavior'}.`)
    return
  }

  if (testInputThrow) {
    const source = await receiveMaterial('oak_log', 3)
    await act(source, { [source]: null, cursor: 'oak_log:3' }, 'lift trusted logs')
    await act(1, { 0: 'oak_planks:4', 1: 'oak_log:3', cursor: null }, 'make repeatable recipe')
    const blocker = await receiveMaterial('stone', 1)
    await act(blocker, { [blocker]: null, cursor: 'stone:1' }, 'occupy cursor')
    const throwClick = (button, edit, label, accepted = true, stateId = state.stateId) =>
      act(1, edit, label, { mode: 4, mouseButton: button, stateId, forged: true }, accepted)
    await throwClick(0, {}, 'ingredient throw rejected with a busy cursor', false)
    await act(blocker, { [blocker]: 'stone:1', cursor: null }, 'return cursor stack')
    const before = state.stateId
    const look = yaw => {
      const flags = state.legacy ? { onGround: true }
        : { flags: { onGround: true, hasHorizontalCollision: false } }
      state.bot._client.write('look', { yaw, pitch: 0, ...flags })
    }
    look(0)
    await throwClick(0, { 1: 'oak_log:2' }, 'Q throws exactly one authentic ingredient')
    if (!state.legacy) await throwClick(0, {}, 'stale Q changes nothing', false, before)
    look(180)
    await throwClick(1, { 0: null, 1: null }, 'Ctrl+Q throws the remaining two ingredients')
    await throwClick(1, {}, 'empty ingredient cannot be thrown twice', false)
    const resultItems = () => state.drops.slice(2).map(p => state.dropItems.get(p.entityId)).filter(Boolean)
    await wait(() => resultItems().length === 2, 'missing exact ingredient ground entities')
    const logs = state.bot.registry.itemsByName.oak_log.id
    assert.deepEqual(resultItems().map(item => [item.itemId, item.itemCount]), [[logs, 1], [logs, 2]])
    assert.deepEqual(Object.values(liveState()), ['stone:1'])
    console.log(`PASS ${state.version}: Q and Ctrl+Q throw exact attested 2×2 ingredients and clear the preview only when empty.`)
    return
  }

  if (testOutputThrow) {
    const source = await receiveMaterial('oak_log', 2)
    await act(source, { [source]: null, cursor: 'oak_log:2' }, 'lift trusted logs')
    await act(1, { 0: 'oak_planks:4', 1: 'oak_log:2', cursor: null }, 'make repeatable recipe')
    const blocker = await receiveMaterial('stone', 1)
    await act(blocker, { [blocker]: null, cursor: 'stone:1' }, 'occupy cursor')
    const throwClick = (button, edit, label, accepted = true, stateId = state.stateId) =>
      act(0, edit, label, { mode: 4, mouseButton: button, stateId, forged: true }, accepted)
    await throwClick(0, {}, 'result throw rejected with a busy cursor', false)
    await act(blocker, { [blocker]: 'stone:1', cursor: null }, 'return cursor stack')
    const look = yaw => {
      const flags = state.legacy ? { onGround: true }
        : { flags: { onGround: true, hasHorizontalCollision: false } }
      state.bot._client.write('look', { yaw, pitch: 0, ...flags })
    }
    const before = state.stateId
    look(0)
    await throwClick(0, { 1: 'oak_log:1' }, 'Q crafts and throws one full recipe')
    if (!state.legacy) await throwClick(0, {}, 'stale Q changes nothing', false, before)
    await throwClick(1, {}, 'unimplemented repeat throw changes nothing', false)
    look(180)
    await throwClick(0, { 0: null, 1: null }, 'Q throws the last full result')
    await throwClick(0, {}, 'empty result cannot throw', false)
    const resultItems = () => state.drops.slice(2).map(p => state.dropItems.get(p.entityId)).filter(Boolean)
    await wait(() => resultItems().length === 2, 'missing result ground entities')
    const planks = state.bot.registry.itemsByName.oak_planks.id
    assert.deepEqual(resultItems().map(item => [item.itemId, item.itemCount]), [[planks, 4], [planks, 4]])
    assert.deepEqual(Object.values(liveState()), ['stone:1'])
    console.log(`PASS ${state.version}: Q throws one full 2×2 output without using the cursor; rejected clicks preserve inputs.`)
    return
  }

  const resultRight = process.env.MC_PLAIN_CRAFTING_OUTPUT_RIGHT === '1'
  if (resultRight || process.env.MC_PLAIN_CRAFTING_CURSOR_CHAIN === '1') {
    const click = { mouseButton: resultRight ? 1 : 0, forged: true }
    const source = await receiveMaterial('oak_log', 17)
    await act(source, { [source]: null, cursor: 'oak_log:17' }, 'lift trusted logs')
    await act(1, { 0: 'oak_planks:4', 1: 'oak_log:17', cursor: null }, 'make repeatable recipe')
    for (let taken = 1; taken <= 16; taken++) {
      const previous = state.stateId
      await act(0, { 1: `oak_log:${17 - taken}`, cursor: `oak_planks:${4 * taken}` },
        `take only craft ${taken} while retaining reserved return slot`, click)
      if (taken === 1 && !state.legacy) {
        await act(0, {}, 'stale click cannot repeat a result', { ...click, stateId: previous }, false)
      }
    }
    await act(0, {}, 'full cursor cannot take a partial recipe', click, false)
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => !state.cursor?.itemCount && !state.slots[0]?.itemCount &&
      !state.slots[1]?.itemCount && Object.values(liveState()).includes('oak_planks:64'),
    'closing did not refund cursor and unconsumed log')
    assert.deepEqual(Object.values(liveState()).sort(), ['oak_log:1', 'oak_planks:64'])
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 1, 'crafting spawned extra drops')
    console.log(`PASS ${state.version}: 16 whole ${resultRight ? 'right' : 'left'} clicks fill matching cursor to 64, refused 17th preserves the log, closing refunds both.`)
    return
  }

  if (process.env.MC_PLAIN_CRAFTING_OUTPUT_KEY === '1') {
    const log = await receiveMaterial('oak_log', 3)
    const key = log - 36
    assert.ok(key >= 0 && key <= 8)
    const result = (button, update, description, accepted = true, stateId = state.stateId) =>
      act(0, update, description, { mouseButton: button, mode: 2, forged: true, stateId }, accepted)
    await act(log, { [log]: null, cursor: 'oak_log:3' }, 'lift trusted logs')
    await act(1, { 0: 'oak_planks:4', 1: 'oak_log:3', cursor: null }, 'set up result')
    const blocker = await receiveMaterial('stone', 1)
    assert.equal(blocker, log)
    await result(key, {}, 'occupied target rejects result', false)
    await act(blocker, { [blocker]: null, cursor: 'stone:1' }, 'occupy cursor')
    await result(40, {}, 'result refuses to craft with occupied cursor', false)
    await act(9, { 9: 'stone:1', cursor: null }, 'free cursor and hotbar')
    if (!state.legacy) {
      await result(key, {}, 'stale result click rejected', false, (state.stateId + 1) & 32767)
    }
    await result(key, { [log]: 'oak_planks:4', 1: 'oak_log:2' }, 'craft once directly into hotbar')
    await result(key, {}, 'matching but occupied target may not consume more inputs', false)
    await result(40, { 45: 'oak_planks:4', 1: 'oak_log:1' }, 'craft once directly into offhand')
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => !state.cursor?.itemCount && !state.slots[0]?.itemCount &&
      !state.slots[1]?.itemCount && Object.values(liveState()).includes('oak_log:1'),
    'closing did not refund remaining ingredient')
    assert.deepEqual(Object.values(liveState()).sort(), ['oak_log:1', 'oak_planks:4', 'oak_planks:4', 'stone:1'])
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'output swaps emitted extra drops')
    console.log(`PASS ${state.version}: output number/F crafts once into empty target; refused clicks do not consume ingredients.`)
    return
  }

  if (process.env.MC_PLAIN_CRAFTING_SWAP === '1') {
    const log = await receiveMaterial('oak_log', 3)
    const key = log - 36
    assert.ok(key >= 0 && key <= 8)
    const swap = (slot, button, update, description, accepted = true, stateId = state.stateId) =>
      act(slot, update, description, { mouseButton: button, mode: 2, forged: true, stateId }, accepted)
    await swap(4, key, { [log]: null, 0: 'oak_planks:4', 4: 'oak_log:3' }, 'put logs into grid via number key')
    const stone = await receiveMaterial('stone', 5)
    await swap(0, key, {}, 'derived result cannot exchange with an occupied target', false)
    await act(stone, { [stone]: null, cursor: 'stone:5' }, 'hold cursor stack')
    await swap(4, key, {}, 'ingredient cannot swap with held cursor', false)
    await act(stone, { [stone]: 'stone:5', cursor: null }, 'return cursor stack')
    await swap(stone, 40, { [stone]: null, 45: 'stone:5' }, 'fill offhand from ordinary slot')
    if (!state.legacy) {
      await swap(4, 40, {}, 'stale ingredient swap rejected', false, (state.stateId + 1) & 32767)
    }
    await swap(4, 40, { 45: 'oak_log:3', 4: 'stone:5', 0: 'stone_button:1' },
      'swap occupied ingredient with offhand and reconcile preview')
    await swap(4, key, { [log]: 'stone:5', 0: null, 4: null }, 'remove stone ingredient to hotbar')
    await swap(1, 40, { 0: 'oak_planks:4', 1: 'oak_log:3', 45: null }, 'put offhand logs into a different grid slot')
    state.bot._client.write('close_window', { windowId: 0 })
    await wait(() => !state.cursor?.itemCount && !state.slots[0]?.itemCount &&
      !state.slots[1]?.itemCount && Object.values(liveState()).includes('oak_log:3'),
    'closing window did not return ingredient and clear preview')
    assert.deepEqual(Object.values(liveState()).sort(), ['oak_log:3', 'stone:5'])
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'swap created a ghost item drop')
    console.log(`PASS ${state.version}: grid number/F swaps reconcile recipe and occupied endpoints, refuse stale/derived/cursor actions, and return ingredients on close.`)
    return
  }

  if (process.env.MC_PLAIN_SHIFT_INGREDIENT === '1') {
    const source = await receiveMaterial('oak_log', 3)
    await act(source, { [source]: null, cursor: 'oak_log:3' }, 'take trusted logs')
    await act(4, { 0: 'oak_planks:4', 4: 'oak_log:3', cursor: null }, 'set ingredient in fourth grid slot')
    const mergeAt = await receiveMaterial('oak_log', 63)
    assert.equal(mergeAt, 36)
    const blocker = await receiveMaterial('stone', 1)
    await act(blocker, { [blocker]: null, cursor: 'stone:1' }, 'occupy cursor')
    await act(4, {}, 'ingredient quick move with occupied cursor is refused', { mode: 1, forged: true }, false)
    await act(blocker, { [blocker]: 'stone:1', cursor: null }, 'clear cursor')
    if (!state.legacy) {
      await act(4, {}, 'stale ingredient quick move is refused',
        { mode: 1, stateId: (state.stateId + 1) & 32767, forged: true }, false)
    }
    await act(4, { 0: null, 4: null, [mergeAt]: 'oak_log:64', 9: 'oak_log:2' },
      'merge one into hotbar then move two into first main empty', { mode: 1, forged: true })
    await act(4, {}, 'empty source cannot be shifted twice', { mode: 1, forged: true }, false)
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 3, 'shift ingredient spawned extra entities')
    console.log(`PASS ${state.version}: grid ingredient shifts into both inventory bands, merges before empties, and clears stale recipe preview.`)
    return
  }

  if (process.env.MC_PLAIN_SHIFT_CRAFTING === '1') {
    const source = await receiveMaterial('oak_log', 3)
    await act(source, { [source]: null, cursor: 'oak_log:3' }, 'take trusted logs')
    await act(1, { 0: 'oak_planks:4', 1: 'oak_log:3', cursor: null }, 'set up three vanilla crafts')
    const blocker = await receiveMaterial('stone', 1)
    await act(blocker, { [blocker]: null, cursor: 'stone:1' }, 'take unrelated stack')
    await act(0, {}, 'cursor occupied shift result must be refused', { mode: 1, forged: true }, false)
    await act(blocker, { [blocker]: 'stone:1', cursor: null }, 'free the cursor')
    if (!state.legacy) {
      await act(0, {}, 'stale shift result must be refused',
        { mode: 1, stateId: (state.stateId + 1) & 32767, forged: true }, false)
    }
    await act(0, { 0: null, 1: null, 44: 'oak_planks:12' }, 'shift-take all three results',
      { mode: 1, forged: true })
    await act(0, {}, 'empty result cannot be taken twice', { mode: 1, forged: true }, false)
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 2, 'shift crafting spawned extra entities')
    console.log(`PASS ${state.version}: shift-crafts exactly three results into descending inventory order without populating cursor.`)
    return
  }

  if (process.env.MC_PLAIN_REDSTONE_RECIPES === '1') {
    for (const [upper, lower, result, top, dest] of [
      ['stick', 'cobblestone', 'lever', 1, 9],
      ['redstone', 'stick', 'redstone_torch', 2, 10],
      ['slime_ball', 'piston', 'sticky_piston', 1, 11]
    ]) {
      const wrong = top === 1 ? 2 : 1
      const put = async (item, slot) => {
        const source = await receiveMaterial(item, 1)
        await act(source, { [source]: null, cursor: `${item}:1` }, `take ${item}`)
        await act(slot, { [slot]: `${item}:1`, cursor: null }, `place ${item}`)
      }
      await put(upper, top)
      await put(lower, wrong)
      await act(0, {}, `horizontal ${result} ingredients have no output`, {}, false)
      await act(wrong, { [wrong]: null, cursor: `${lower}:1` }, 'remove horizontal ingredient')
      await act(top + 2, { [top + 2]: `${lower}:1`, cursor: null, 0: `${result}:1` },
        `vertical ingredients preview one ${result}`)
      await act(0, { [top]: null, [top + 2]: null, 0: null, cursor: `${result}:1` },
        `craft one ${result} and consume both materials`, { forged: true })
      await act(dest, { [dest]: `${result}:1`, cursor: null }, `store ${result}`)
      await act(0, {}, 'empty result cannot be taken twice', {}, false)
    }
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 6, 'only trusted ingredient sources may spawn drops')
    console.log(`PASS ${state.version}: 2×2 lever, redstone torch and sticky piston take one item from each vertical slot; horizontal patterns do not craft.`)
    return
  }

  if (testClayRepack) {
    const { bot } = state
    const mode = async mode => {
      bot.chat('/gamemode ' + mode)
      await wait(() => bot.game.gameMode === mode, 'clay fixture mode missing: ' + mode)
    }
    const clay = new Vec3(Math.floor(x), 4, 6)
    const Item = prismarineItem(bot.registry)
    await mode('creative')
    bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(new Item(bot.registry.itemsByName.clay.id, 1)) })
    bot._client.write('held_item_slot', { slotId: 6 })
    bot._client.write('block_place', {
      hand: 0, location: clay.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++state.action
    })
    await wait(() => bot.blockAt(clay)?.name === 'clay', 'native clay fixture placement missing')
    bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(null) })
    await mode('survival')
    await wait(() => itemName(state.slots[42]) === null, 'empty hand not restored')
    await teleport(server, state, [x, 4, 5.5])
    const dig = status => bot._client.write('block_dig', { location: clay, face: 2, status, sequence: ++state.action })
    const dropsBefore = state.drops.length
    dig(0)
    await sleep(1150)
    dig(2)
    const drop = () => state.drops.slice(dropsBefore).find(d =>
      d.x === clay.x + 0.5 && d.y === clay.y + 0.125 && d.z === clay.z + 0.5)
    await wait(() => bot.blockAt(clay)?.name === 'air' && drop(), 'real mined clay drop missing')
    positionPacket(state, [clay.x + 0.5, 4, clay.z + 0.5])
    await wait(() => state.removals.includes(drop().entityId) && itemName(state.slots[36]) === 'clay_ball:4',
      'the four mined balls must arrive by pickup')
    await act(36, { 36: null, cursor: 'clay_ball:4' }, 'lift exactly the harvested clay')
    for (let slot = 1; slot <= 4; slot++) {
      const remaining = 4 - slot
      await act(slot, { [slot]: 'clay_ball:1', 0: remaining ? null : 'clay:1',
        cursor: remaining ? `clay_ball:${remaining}` : null }, 'build exact clay square', { mouseButton: 1 })
    }
    await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'clay:1' },
      'one 2×2 recipe settles exactly four mined clay balls', { mode: 1, forged: true })
    await act(0, {}, 'the completed clay recipe may not be replayed', { mode: 1, forged: true }, false)
    assert.deepEqual(liveState(), { 44: 'clay:1' })
    assert.deepEqual(state.drops.slice(dropsBefore).map(p => p.entityId), [drop().entityId])
    console.log(`PASS ${state.version}: mined clay balls picked up and rebuilt into exactly one clay block without duplication.`)
    return
  }

  if (testQuartzBlock || testQuartzFinishes) {
    const { bot } = state
    const base = Math.floor(x)
    const material = testQuartzFinishes ? 'quartz_block' : 'quartz'
    const sourceBlock = testQuartzFinishes ? 'quartz_block' : 'nether_quartz_ore'
    const sourceCount = testQuartzFinishes ? 7 : 5
    const ores = Array.from({ length: sourceCount }, (_, i) => new Vec3(base + i, 4, 6))
    const mode = async next => {
      bot.chat('/gamemode ' + next)
      await wait(() => bot.game.gameMode === next, 'quartz fixture mode missing: ' + next)
    }
    const stand = ore => teleport(server, state, [ore.x + 0.5, 4, 5.5])
    const Item = prismarineItem(bot.registry)
    await mode('creative')
    await bot.creative.setInventorySlot(42, new Item(bot.registry.itemsByName[sourceBlock].id, 1))
    bot.setQuickBarSlot(6)
    for (const ore of ores) {
      await stand(ore)
      bot._client.write('block_place', {
        hand: 0, location: ore.offset(0, -1, 0), direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence: ++state.action
      })
      await wait(() => bot.blockAt(ore)?.name === sourceBlock, 'quartz ore was not placed')
    }
    await bot.creative.setInventorySlot(42, null)
    await mode('survival')
    await wait(() => itemName(state.slots[42]) === null, 'Creative fixture supply remained')
    bot.chat('/morecore test-pickaxe diamond_pickaxe')
    await wait(() => itemName(state.slots[42]) === 'diamond_pickaxe:1', 'trusted tool missing')
    const mark = state.drops.length
    const collected = []
    for (const [i, ore] of ores.entries()) {
      await stand(ore)
      const dig = status => bot._client.write('block_dig', {
        status, location: ore, face: 2, sequence: ++state.action
      })
      dig(0)
      await sleep(1200)
      dig(2)
      const drop = () => state.drops.slice(mark).find(p => p.x === ore.x + 0.5 &&
        p.y === ore.y + 0.125 && p.z === ore.z + 0.5 && itemName(state.dropItems.get(p.entityId)) === `${material}:1`)
      await wait(() => bot.blockAt(ore)?.name === 'air' && drop(), 'quartz drop missing')
      const id = drop().entityId
      positionPacket(state, [ore.x + 0.5, 4, ore.z + 0.5])
      await wait(() => state.removals.includes(id) && itemName(state.slots[36]) === `${material}:${i + 1}`,
        'mined quartz was not picked up into one exact stack')
      collected.push(id)
    }
    if (testQuartzFinishes) {
      await act(36, { 36: null, cursor: 'quartz_block:7' }, 'lift seven mined quartz blocks')
      await act(1, { 1: 'quartz_block:1', cursor: 'quartz_block:6' }, 'place first block', { mouseButton: 1 })
      await act(2, { 2: 'quartz_block:1', cursor: 'quartz_block:5' }, 'horizontal pair has no output', { mouseButton: 1 })
      await act(36, { 36: 'quartz_block:5', cursor: null }, 'set unspent blocks aside')
      await act(0, {}, 'horizontal pair cannot make pillars', {}, false)
      await act(2, { 2: null, cursor: 'quartz_block:1' }, 'lift horizontal neighbor')
      await act(3, { 3: 'quartz_block:1', cursor: null, 0: 'quartz_pillar:2' }, 'vertical pair previews two pillars')
      await act(0, { 0: null, 1: null, 3: null, cursor: 'quartz_pillar:2' }, 'debit exactly two blocks for pillars')
      await act(9, { 9: 'quartz_pillar:2', cursor: null }, 'store two crafted pillars')
      await act(36, { 36: null, cursor: 'quartz_block:5' }, 'take remaining mined blocks')
      for (let slot = 1; slot <= 4; slot++) {
        await act(slot, { [slot]: 'quartz_block:1', cursor: `quartz_block:${5 - slot}`,
          0: slot === 4 ? 'quartz_bricks:4' : null }, 'stage exact quartz square', { mouseButton: 1 })
      }
      await act(36, { 36: 'quartz_block:1', cursor: null }, 'preserve spare block')
      await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'quartz_bricks:4' },
        'four blocks yield exactly four quartz bricks', { mode: 1 })
      await act(0, {}, 'finished result cannot be taken twice', { mode: 1 }, false)
      assert.deepEqual(liveState(), { 9: 'quartz_pillar:2', 36: 'quartz_block:1', 42: 'diamond_pickaxe:1', 44: 'quartz_bricks:4' })
      assert.deepEqual(state.drops.slice(mark).map(p => p.entityId), collected)
      console.log(`PASS ${state.version}: seven mined quartz blocks become two pillars and four bricks with one spare.`)
      return
    }
    await act(36, { 36: null, cursor: 'quartz:5' }, 'lift five mined quartz')
    for (let slot = 1; slot <= 4; slot++) {
      await act(slot, { [slot]: 'quartz:1', cursor: `quartz:${5 - slot}`,
        0: slot === 4 ? 'quartz_block:1' : null }, 'place exact quartz ingredient', { mouseButton: 1 })
    }
    await act(36, { 36: 'quartz:1', cursor: null }, 'return the spare mined quartz')
    await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, 44: 'quartz_block:1' },
      'craft one block from four mined quartz', { mode: 1 })
    await act(0, {}, 'empty result cannot create another quartz block', { mode: 1 }, false)
    assert.deepEqual(liveState(), { 36: 'quartz:1', 42: 'diamond_pickaxe:1', 44: 'quartz_block:1' })
    assert.deepEqual(state.drops.slice(mark).map(p => p.entityId), collected)
    console.log(`PASS ${state.version}: five mined quartz support one block craft with the spare preserved and no repeat.`)
    return
  }

  if (process.env.MC_PLAIN_NETHER_MASONRY === '1') {
    const takeIngredients = async (item, qty) => {
      const source = await receiveMaterial(item, qty)
      await act(source, { [source]: null, cursor: `${item}:${qty}` }, `take ${qty} ${item}`)
    }
    const placeIngredients = async (item, slots, preview = null) => {
      for (const [index, slot] of slots.entries()) {
        const left = slots.length - index - 1
        await act(slot, { [slot]: `${item}:1`, cursor: left ? `${item}:${left}` : null,
          0: left ? null : preview }, `place ${item} in ${slot}`, { mouseButton: left ? 1 : 0 })
      }
    }
    const collect = async (result, count, destination) => {
      await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, cursor: `${result}:1` },
        `craft exactly one ${result} and consume all ingredients`)
      await act(destination, { [destination]: `${result}:${count}`, cursor: null }, `store ${result}`)
      await act(0, {}, 'empty result cannot be taken twice', {}, false)
    }
    await takeIngredients('nether_brick', 4)
    for (const [index, slot] of [1, 2, 3].entries()) {
      await act(slot, { [slot]: 'nether_brick:1', cursor: `nether_brick:${3 - index}` },
        'incomplete square', { mouseButton: 1 })
    }
    await act(0, {}, 'three bricks do not craft', {}, false)
    await act(4, { 4: 'nether_brick:1', 0: 'nether_bricks:1', cursor: null }, 'complete square')
    await collect('nether_bricks', 1, 9)
    for (const [brickSlots, wartSlots, total] of [[[1, 4], [2, 3], 1], [[2, 3], [1, 4], 2]]) {
      await takeIngredients('nether_brick', 2)
      await placeIngredients('nether_brick', brickSlots)
      await takeIngredients('nether_wart', 2)
      await placeIngredients('nether_wart', wartSlots, 'red_nether_bricks:1')
      await collect('red_nether_bricks', total, 10)
    }
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 5, 'only trusted ingredient sources may spawn drops')
    console.log(`PASS ${state.version}: ordinary and both red Nether brick squares produce one brick block with no duplication.`)
    return
  }

  if (process.env.MC_PLAIN_COARSE_DIRT === '1') {
    const pair = async (item, first, second, result = null) => {
      const source = await receiveMaterial(item, 2)
      await act(source, { [source]: null, cursor: `${item}:2` }, `take two ${item}`)
      await act(first, { [first]: `${item}:1`, cursor: `${item}:1` }, 'place first ingredient', { mouseButton: 1 })
      await act(second, { [second]: `${item}:1`, 0: result, cursor: null }, 'place second ingredient')
    }
    await pair('dirt', 1, 2)
    await pair('gravel', 3, 4)
    await act(0, {}, 'horizontal bands have no output', {}, false)
    await act(2, { 2: null, cursor: 'dirt:1' }, 'lift non-alternating dirt')
    await act(10, { 10: 'dirt:1', cursor: null }, 'park dirt in an empty inventory slot')
    await act(4, { 4: null, cursor: 'gravel:1' }, 'lift gravel from the opposite corner')
    await act(2, { 2: 'gravel:1', cursor: null }, 'move gravel to the empty corner')
    await act(10, { 10: null, cursor: 'dirt:1' }, 'retrieve dirt')
    await act(4, { 4: 'dirt:1', 0: 'coarse_dirt:4', cursor: null }, 'alternating square previews four coarse dirt')
    for (const count of [4, 8]) {
      if (count === 8) {
        await pair('gravel', 1, 4)
        await pair('dirt', 2, 3, 'coarse_dirt:4')
      }
      await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, cursor: 'coarse_dirt:4' },
        'take exactly four coarse dirt consuming every ingredient')
      await act(9, { 9: `coarse_dirt:${count}`, cursor: null }, 'store coarse dirt')
      await act(0, {}, 'cannot repeat without new ingredients', {}, false)
    }
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 4, 'only trusted ingredient sources may spawn drops')
    console.log(`PASS ${state.version}: both checkerboards yield four coarse dirt; horizontal bands and repeated empty output are rejected.`)
    return
  }

  if (process.env.MC_PLAIN_POLISHED_STONE === '1') {
    for (const [rough, destination] of [['andesite', 9], ['diorite', 10], ['granite', 11]]) {
      const polished = `polished_${rough}`
      const source = await receiveMaterial(rough, 5)
      await act(source, { [source]: null, cursor: `${rough}:5` }, `take five ${rough}`)
      await act(1, { 1: `${rough}:1`, cursor: `${rough}:4` }, 'place first ingredient', { mouseButton: 1 })
      await act(1, { 1: `${rough}:2`, cursor: `${rough}:3` }, 'stack extra ingredient', { mouseButton: 1 })
      await act(2, { 2: `${rough}:1`, cursor: `${rough}:2` }, 'place upper right ingredient', { mouseButton: 1 })
      await act(3, { 3: `${rough}:1`, cursor: `${rough}:1` }, 'three rough stones do not preview', { mouseButton: 1 })
      await act(4, { 4: `${rough}:1`, 0: `${polished}:4`, cursor: null }, 'preview four polished blocks')
      await act(0, { 0: null, 1: `${rough}:1`, 2: null, 3: null, 4: null, cursor: `${polished}:4` },
        'take four polished blocks, consuming one of each occupied slot')
      await act(destination, { [destination]: `${polished}:4`, cursor: null }, 'store polished output')
      await act(0, {}, 'no second craft from the leftover stone', {}, false)
      await act(1, { 1: null, cursor: `${rough}:1` }, 'return leftover rough block')
      await act(destination + 3, { [destination + 3]: `${rough}:1`, cursor: null }, 'store leftover rough block')
    }
    assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 3, 'only trusted ingredient sources may spawn drops')
    console.log(`PASS ${state.version}: all three matching stone squares craft exactly four polished blocks and leave exactly one rough block from five.`)
    return
  }

  await receive('oak_log', 2)
  await perform(36, { mouseButton: 1 }, true, { 36: 'oak_log:1', cursor: 'oak_log:1' }, 'take single log')
  const oldState = state.stateId
  await perform(1, {}, true, { 0: 'oak_planks:4', 1: 'oak_log:1', 36: 'oak_log:1' }, 'first log previews four planks')
  const previewState = state.stateId
  if (!state.legacy) {
    assert.notEqual(previewState, oldState, 'ingredient placement did not advance stateId')
    await perform(0, { stateId: oldState, forged: true }, false,
      { 0: 'oak_planks:4', 1: 'oak_log:1', 36: 'oak_log:1' }, 'stale state cannot take an otherwise valid preview')
  }
  await perform(0, { mode: 1 }, false, { 0: 'oak_planks:4', 1: 'oak_log:1', 36: 'oak_log:1' },
    'shift preview take fails safely')
  await perform(0, { forged: true }, true, { 36: 'oak_log:1', cursor: 'oak_planks:4' }, 'take exactly one craft, ignore forged result')
  await perform(0, state.legacy ? {} : { stateId: previewState, forged: true }, false,
    { 36: 'oak_log:1', cursor: 'oak_planks:4' }, 'replayed take cannot duplicate the first craft')
  await perform(1, { mouseButton: 1 }, true, { 1: 'oak_planks:1', 36: 'oak_log:1', cursor: 'oak_planks:3' }, 'put one plank in grid')
  await perform(2, { mouseButton: 1 }, true, { 1: 'oak_planks:1', 2: 'oak_planks:1', 36: 'oak_log:1', cursor: 'oak_planks:2' }, 'horizontal planks have no recipe')
  await perform(37, {}, true, { 1: 'oak_planks:1', 2: 'oak_planks:1', 36: 'oak_log:1', 37: 'oak_planks:2' }, 'place spare planks')
  await perform(2, {}, true, { 1: 'oak_planks:1', 36: 'oak_log:1', 37: 'oak_planks:2', cursor: 'oak_planks:1' }, 'move horizontal ingredient')
  await perform(3, {}, true, { 0: 'stick:4', 1: 'oak_planks:1', 3: 'oak_planks:1', 36: 'oak_log:1', 37: 'oak_planks:2' }, 'vertical planks preview four sticks')
  await perform(37, {}, true, { 0: 'stick:4', 1: 'oak_planks:1', 3: 'oak_planks:1', 36: 'oak_log:1', cursor: 'oak_planks:2' }, 'occupy cursor with spare planks')
  await perform(0, {}, false, { 0: 'stick:4', 1: 'oak_planks:1', 3: 'oak_planks:1', 36: 'oak_log:1', cursor: 'oak_planks:2' }, 'occupied cursor cannot take a preview')
  await perform(37, {}, true, { 0: 'stick:4', 1: 'oak_planks:1', 3: 'oak_planks:1', 36: 'oak_log:1', 37: 'oak_planks:2' }, 'empty the cursor without altering ingredients')
  await perform(0, {}, true, { 36: 'oak_log:1', 37: 'oak_planks:2', cursor: 'stick:4' }, 'collect four sticks')
  await perform(9, {}, true, { 9: 'stick:4', 36: 'oak_log:1', 37: 'oak_planks:2' }, 'store stick output')
  await perform(36, {}, true, { 9: 'stick:4', 37: 'oak_planks:2', cursor: 'oak_log:1' }, 'take second log')
  await perform(4, {}, true, { 0: 'oak_planks:4', 4: 'oak_log:1', 9: 'stick:4', 37: 'oak_planks:2' }, 'one-log recipe also works in grid corner')
  await perform(0, {}, true, { 9: 'stick:4', 37: 'oak_planks:2', cursor: 'oak_planks:4' }, 'craft planks for table')
  for (let slot = 1; slot <= 4; slot++) {
    const expected = Object.fromEntries(Array.from({ length: slot }, (_, i) => [i + 1, 'oak_planks:1']))
    expected[9] = 'stick:4'
    expected[37] = 'oak_planks:2'
    if (slot < 4) {
      // Slots 1+3 already produce sticks only while the grid contains those two
      // and nothing else; this loop fills 1, 2, 3, 4, so no interim recipe.
      expected.cursor = `oak_planks:${4 - slot}`
    } else expected[0] = 'crafting_table:1'
    await perform(slot, { mouseButton: 1 }, true, expected, `table recipe ingredient ${slot}`)
  }
  await perform(0, {}, true, { 9: 'stick:4', 37: 'oak_planks:2', cursor: 'crafting_table:1' }, 'craft exactly one table')
  await perform(10, {}, true, { 9: 'stick:4', 10: 'crafting_table:1', 37: 'oak_planks:2' }, 'store table output')
  await perform(37, {}, true, { 9: 'stick:4', 10: 'crafting_table:1', cursor: 'oak_planks:2' }, 'prepare grid return')
  await perform(4, { mouseButton: 1 }, true, { 4: 'oak_planks:1', 9: 'stick:4', 10: 'crafting_table:1', cursor: 'oak_planks:1' }, 'leave one plank on cursor and one in grid')
  const before = state.packets.length
  state.bot._client.write('close_window', { windowId: 0 })
  const returned = () => Object.values(liveState()).filter(stack => stack === 'oak_planks:2').length === 1 ||
    Object.values(liveState()).filter(stack => stack === 'oak_planks:1').length === 2
  await wait(() => state.packets.length > before && !state.cursor?.itemCount &&
    [0, 1, 2, 3, 4].every(slot => !count(state.slots[slot])) && returned(),
  'grid/cursor were not fully returned on close')
  assert.equal(itemName(state.slots[9]), 'stick:4')
  assert.equal(itemName(state.slots[10]), 'crafting_table:1')
  assert.equal(Object.keys(liveState()).length, Object.values(liveState()).includes('oak_planks:2') ? 3 : 4)
  assert.equal(state.drops.length, 1, 'crafting close dropped an item or created a duplicate')
  const coal = await receiveMaterial('coal', 1)
  await act(9, { 9: null, cursor: 'stick:4' }, 'take existing crafted sticks')
  await act(1, { 1: 'stick:4', cursor: null }, 'put sticks above an empty lower slot')
  await act(coal, { [coal]: null, cursor: 'coal:1' }, 'take coal')
  await act(3, { 3: 'coal:1', cursor: null }, 'reject inverted torch pattern')
  await act(0, {}, 'inverted pattern produces no craft', {}, false)
  await act(1, { 1: null, cursor: 'stick:4' }, 'remove inverted sticks')
  await act(4, { 4: 'stick:4', cursor: null }, 'horizontal coal and stick do not craft')
  await act(3, { 3: null, cursor: 'coal:1' }, 'remove horizontal coal')
  await act(2, { 0: 'torch:4', 2: 'coal:1', cursor: null }, 'preview coal torch in right column')
  await act(0, { 0: null, 2: null, 4: 'stick:3', cursor: 'torch:4' }, 'coal torch consumes one fuel and one stick')
  await act(11, { 11: 'torch:4', cursor: null }, 'store coal torch result')
  await act(4, { 4: null, cursor: 'stick:3' }, 'remove remaining sticks from right column')
  await act(9, { 9: 'stick:3', cursor: null }, 'store leftover sticks')

  const charcoal = await receiveMaterial('charcoal', 1)
  await act(9, { 9: null, cursor: 'stick:3' }, 'take sticks for charcoal torch')
  await act(3, { 3: 'stick:3', cursor: null }, 'put sticks in lower left')
  await act(charcoal, { [charcoal]: null, cursor: 'charcoal:1' }, 'take charcoal')
  await act(1, { 0: 'torch:4', 1: 'charcoal:1', cursor: null }, 'preview charcoal torch in left column')
  await act(0, { 0: null, 1: null, 3: 'stick:2', cursor: 'torch:4' }, 'charcoal torch consumes one fuel and one stick')
  await act(12, { 12: 'torch:4', cursor: null }, 'store charcoal torch result')
  await act(3, { 3: null, cursor: 'stick:2' }, 'remove leftover sticks')
  await act(9, { 9: 'stick:2', cursor: null }, 'store leftover sticks before squares')

  for (const [ingredient, result, destination] of [['string', 'white_wool', 13], ['sand', 'sandstone', 14], ['red_sand', 'red_sandstone', 26], ['brick', 'bricks', 27]]) {
    const source = await receiveMaterial(ingredient, 4)
    await act(source, { [source]: null, cursor: `${ingredient}:4` }, `take ${ingredient}`)
    for (let slot = 1; slot <= 4; slot++) {
      const expected = { [slot]: `${ingredient}:1`, cursor: slot < 4 ? `${ingredient}:${4 - slot}` : null }
      if (slot === 4) expected[0] = `${result}:1`
      await act(slot, expected, `${ingredient} square ingredient ${slot}`, { mouseButton: 1 })
    }
    await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, cursor: `${result}:1` },
      `one ${result} consumes all four ingredients`)
    await act(destination, { [destination]: `${result}:1`, cursor: null }, `store ${result}`)
  }
  const stone = await receiveMaterial('stone', 3)
  await act(stone, { [stone]: null, cursor: 'stone:3' }, 'take three stone')
  await act(4, { 0: 'stone_button:1', 4: 'stone:1', cursor: 'stone:2' }, 'preview button from one stone', { mouseButton: 1 })
  await act(stone, { [stone]: 'stone:2', cursor: null }, 'set aside two stone')
  await act(0, { 0: null, 4: null, cursor: 'stone_button:1' }, 'craft exactly one stone button')
  await act(15, { 15: 'stone_button:1', cursor: null }, 'store button')
  await act(stone, { [stone]: null, cursor: 'stone:2' }, 'take remaining stone')
  await act(1, { 0: 'stone_button:1', 1: 'stone:1', cursor: 'stone:1' }, 'put one stone in top row', { mouseButton: 1 })
  await act(3, { 0: null, 3: 'stone:1', cursor: null }, 'vertical pair must not craft')
  await act(0, {}, 'reject taking vertical pair output', {}, false)
  await act(3, { 0: 'stone_button:1', 3: null, cursor: 'stone:1' }, 'move vertical ingredient')
  await act(2, { 0: 'stone_pressure_plate:1', 2: 'stone:1', cursor: null }, 'horizontal pair previews a plate')
  await act(0, { 0: null, 1: null, 2: null, cursor: 'stone_pressure_plate:1' }, 'craft exactly one stone pressure plate')
  await act(16, { 16: 'stone_pressure_plate:1', cursor: null }, 'store pressure plate')
  const cane = await receiveMaterial('sugar_cane', 1)
  await act(cane, { [cane]: null, cursor: 'sugar_cane:1' }, 'take cane')
  await act(3, { 0: 'sugar:1', 3: 'sugar_cane:1', cursor: null }, 'preview sugar')
  await act(0, { 0: null, 3: null, cursor: 'sugar:1' }, 'craft exactly one sugar')
  await act(17, { 17: 'sugar:1', cursor: null }, 'store sugar')
  const paper = await receiveMaterial('paper', 3)
  const leather = await receiveMaterial('leather', 1)
  await act(paper, { [paper]: null, cursor: 'paper:3' }, 'take three paper')
  for (const [i, slot] of [1, 2, 4].entries()) {
    await act(slot, { [slot]: 'paper:1', cursor: i === 2 ? null : `paper:${2 - i}` }, 'place paper', { mouseButton: 1 })
  }
  await act(0, {}, 'incomplete book cannot craft', {}, false)
  await act(leather, { [leather]: null, cursor: 'leather:1' }, 'take leather')
  await act(3, { 0: 'book:1', 3: 'leather:1', cursor: null }, 'finish book ingredients')
  await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, cursor: 'book:1' }, 'craft exactly one book')
  await act(18, { 18: 'book:1', cursor: null }, 'store book')
  const iron = await receiveMaterial('iron_ingot', 3)
  await act(iron, { [iron]: null, cursor: 'iron_ingot:3' }, 'take three ingots')
  await act(1, { 1: 'iron_ingot:1', cursor: 'iron_ingot:2' }, 'put one ingot top left', { mouseButton: 1 })
  await act(2, { 2: 'iron_ingot:1', cursor: 'iron_ingot:1' }, 'side-by-side ingots have no recipe', { mouseButton: 1 })
  await act(iron, { [iron]: 'iron_ingot:1', cursor: null }, 'set last ingot aside')
  await act(0, {}, 'cannot take nonexistent horizontal shears preview', {}, false)
  await act(2, { 2: null, cursor: 'iron_ingot:1' }, 'move second ingot')
  await act(4, { 4: 'iron_ingot:1', 0: 'shears:1', cursor: null }, 'diagonal ingots preview shears')
  await act(0, { 0: null, 1: null, 4: null, cursor: 'shears:1' }, 'craft exactly one new pair of shears')
  await act(19, { 19: 'shears:1', cursor: null }, 'store shears')
  const flint = await receiveMaterial('flint', 1)
  await act(iron, { [iron]: null, cursor: 'iron_ingot:1' }, 'take final ingot')
  await act(3, { 3: 'iron_ingot:1', cursor: null }, 'place iron for flint and steel')
  await act(flint, { [flint]: null, cursor: 'flint:1' }, 'take flint')
  await act(2, { 2: 'flint:1', 0: 'flint_and_steel:1', cursor: null }, 'shapeless flint and steel preview')
  await act(0, { 0: null, 2: null, 3: null, cursor: 'flint_and_steel:1' }, 'craft exactly one new flint and steel')
  await act(20, { 20: 'flint_and_steel:1', cursor: null }, 'store flint and steel')
  const pumpkin = await receiveMaterial('pumpkin', 1)
  const egg = await receiveMaterial('egg', 1)
  await act(17, { 17: null, cursor: 'sugar:1' }, 'take crafted sugar')
  await act(1, { 1: 'sugar:1', cursor: null }, 'place sugar for pie')
  await act(pumpkin, { [pumpkin]: null, cursor: 'pumpkin:1' }, 'take pumpkin')
  await act(4, { 4: 'pumpkin:1', cursor: null }, 'place pumpkin for pie')
  await act(0, {}, 'pie cannot craft without the egg', {}, false)
  await act(egg, { [egg]: null, cursor: 'egg:1' }, 'take egg')
  await act(3, { 3: 'egg:1', 0: 'pumpkin_pie:1', cursor: null }, 'shapeless pie preview')
  await act(0, { 0: null, 1: null, 3: null, 4: null, cursor: 'pumpkin_pie:1' }, 'craft exactly one pie')
  await act(21, { 21: 'pumpkin_pie:1', cursor: null }, 'store pie')
  const wool = await receiveMaterial('white_wool', 1, 2)
  await act(wool, { [wool]: null, cursor: 'white_wool:2' }, 'take crafted and collected wool')
  await act(3, { 3: 'white_wool:1', cursor: 'white_wool:1' }, 'put wool bottom left', { mouseButton: 1 })
  await act(4, { 4: 'white_wool:1', 0: 'white_carpet:3', cursor: null }, 'bottom row makes three carpets')
  await act(0, { 0: null, 3: null, 4: null, cursor: 'white_carpet:3' }, 'craft exactly three carpets')
  await act(22, { 22: 'white_carpet:3', cursor: null }, 'store white carpets')
  const snow = await receiveMaterial('snowball', 4)
  await act(snow, { [snow]: null, cursor: 'snowball:4' }, 'take four snowballs')
  for (let slot = 1; slot <= 4; slot++) {
    const expected = { [slot]: 'snowball:1', cursor: slot < 4 ? `snowball:${4 - slot}` : null }
    if (slot === 4) expected[0] = 'snow_block:1'
    await act(slot, expected, 'place snowball', { mouseButton: 1 })
  }
  await act(0, { 0: null, 1: null, 2: null, 3: null, 4: null, cursor: 'snow_block:1' }, 'craft one snow block')
  await act(23, { 23: 'snow_block:1', cursor: null }, 'store snow block')
  for (const [ingredient, amount, destination] of [['bone', 3, 24], ['bone_block', 9, 25]]) {
    const source = await receiveMaterial(ingredient, 1)
    await act(source, { [source]: null, cursor: `${ingredient}:1` }, 'take ingredient for bone meal')
    await act(2, { 2: `${ingredient}:1`, cursor: null, 0: `bone_meal:${amount}` }, 'inspect by-ingredient output')
    await act(0, { 0: null, 2: null, cursor: `bone_meal:${amount}` }, 'craft exactly the native meal quantity')
    await act(destination, { [destination]: `bone_meal:${amount}`, cursor: null }, 'store meal')
  }
  await seedRecipes()
  for (const [ingredient, gridSlot] of [['brown_mushroom', 1], ['red_mushroom', 4], ['bowl', 3]]) {
    const source = await receiveMaterial(ingredient, 1)
    await act(source, { [source]: null, cursor: `${ingredient}:1` }, 'take stew ingredient')
    const placed = { [gridSlot]: `${ingredient}:1`, cursor: null }
    if (ingredient === 'bowl') placed[0] = 'mushroom_stew:1'
    await act(gridSlot, placed, 'place stew ingredient')
  }
  await act(0, { 0: null, 1: null, 3: null, 4: null, cursor: 'mushroom_stew:1' }, 'craft exactly one stew')
  await act(30, { 30: 'mushroom_stew:1', cursor: null }, 'store mushroom stew')
  const powder = await receiveMaterial('blaze_powder', 1)
  await act(powder, { [powder]: null, cursor: 'blaze_powder:1' }, 'take blaze powder')
  await act(4, { 4: 'blaze_powder:1', cursor: null }, 'put blaze powder in bottom-right slot')
  await act(0, {}, 'blaze powder alone produces no result', {}, false)
  const slime = await receiveMaterial('slime_ball', 1)
  await act(slime, { [slime]: null, cursor: 'slime_ball:1' }, 'take slime ball')
  await act(1, { 0: 'magma_cream:1', 1: 'slime_ball:1', cursor: null }, 'preview magma cream diagonally')
  await act(0, { 0: null, 1: null, 4: null, cursor: 'magma_cream:1' }, 'craft exactly one magma cream')
  await act(31, { 31: 'magma_cream:1', cursor: null }, 'store magma cream')
  const secondCane = await receiveMaterial('sugar_cane', 1)
  await act(secondCane, { [secondCane]: null, cursor: 'sugar_cane:1' }, 'take cane for fermented eye')
  await act(2, { 0: 'sugar:1', 2: 'sugar_cane:1', cursor: null }, 'preview sugar for fermented eye')
  await act(0, { 0: null, 2: null, cursor: 'sugar:1' }, 'craft sugar for fermented eye')
  await act(4, { 4: 'sugar:1', cursor: null }, 'put sugar bottom-right')
  const eye = await receiveMaterial('spider_eye', 1)
  await act(eye, { [eye]: null, cursor: 'spider_eye:1' }, 'take spider eye')
  await act(1, { 1: 'spider_eye:1', cursor: null }, 'put eye diagonally from sugar')
  await act(0, {}, 'eye and sugar without a brown mushroom produce no result', {}, false)
  const mushroom = await receiveMaterial('brown_mushroom', 1)
  await act(mushroom, { [mushroom]: null, cursor: 'brown_mushroom:1' }, 'take brown mushroom')
  await act(2, { 0: 'fermented_spider_eye:1', 2: 'brown_mushroom:1', cursor: null }, 'preview fermented spider eye')
  await act(0, { 0: null, 1: null, 2: null, 4: null, cursor: 'fermented_spider_eye:1' }, 'craft exactly one fermented eye')
  await act(32, { 32: 'fermented_spider_eye:1', cursor: null }, 'store fermented spider eye')
  const beetroot = await receiveMaterial('beetroot', 2)
  await act(beetroot, { [beetroot]: null, cursor: 'beetroot:2' }, 'take two beetroot')
  await act(3, { 0: 'red_dye:1', 3: 'beetroot:2', cursor: null }, 'preview red dye in bottom-left')
  await act(0, { 3: 'beetroot:1', cursor: 'red_dye:1' }, 'craft one red dye and leave one beetroot')
  await act(33, { 33: 'red_dye:1', cursor: null }, 'store red dye')
  await act(3, { 0: null, 3: null, cursor: 'beetroot:1' }, 'recover remaining beetroot')
  await act(beetroot, { [beetroot]: 'beetroot:1', cursor: null }, 'store remaining beetroot')
  await act(24, { 24: null, cursor: 'bone_meal:3' }, 'take bone meal crafted from one bone')
  await act(2, { 0: 'white_dye:1', 2: 'bone_meal:3', cursor: null }, 'preview white dye in top-right')
  await act(0, { 2: 'bone_meal:2', cursor: 'white_dye:1' }, 'craft one white dye and leave two bone meal')
  await act(34, { 34: 'white_dye:1', cursor: null }, 'store white dye')
  await act(2, { 0: null, 2: null, cursor: 'bone_meal:2' }, 'recover remaining bone meal')
  await act(24, { 24: 'bone_meal:2', cursor: null }, 'store remaining meal')
  assert.equal(new Set(state.drops.map(drop => drop.entityId)).size, 30, 'material fixtures should be the only dropped entities')
  console.log(`PASS ${state.version}: planks, sticks, table, both fuels for torches, wool, sandstone, red sandstone, bricks, stone button and plate, sugar and book, shears and flint and steel, pumpkin pie, white carpet and snow block, bone meal from both inputs, melon and pumpkin seeds, mushroom stew, magma cream, fermented spider eye, red dye from beetroot and white dye from crafted bone meal; exact consumption, wrong shapes and stale/forged rejection, grid and cursor restitution.`)

  async function seedRecipes () {
    const stemPlot = offset => new Vec3(Math.floor(x) + offset, 3, 5)
    let stemSequence = 0
    const useStemPlot = location => state.bot._client.write('block_place', {
      hand: 0, location, direction: 1, cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence: ++stemSequence
    })
    if (stems !== undefined) {
      await teleport(server, state, [x, 4, 5.5])
      state.bot._client.write('held_item_slot', { slotId: 8 })
      state.bot.chat('/morecore test-hoe wooden_hoe')
      await wait(() => itemName(state.slots[44]) === 'wooden_hoe:1', 'trusted fixture hoe not issued')
      for (const offset of [-1, 1]) {
        const soil = stemPlot(offset)
        useStemPlot(soil)
        await wait(() => state.bot.blockAt(soil)?.name === 'farmland', 'stem plot did not till')
      }
    }
    for (const [ingredient, result, amount, destination] of [['melon_slice', 'melon_seeds', 1, 28],
      ['pumpkin', 'pumpkin_seeds', 4, 29]]) {
      const source = await receiveMaterial(ingredient, 1)
      await act(source, { [source]: null, cursor: `${ingredient}:1` }, 'take ingredient for seeds')
      await act(2, { 2: `${ingredient}:1`, cursor: null, 0: `${result}:${amount}` }, 'preview seeds')
      await act(0, { 0: null, 2: null, cursor: `${result}:${amount}` }, 'craft exactly the native seed quantity')
      const slot = stems === undefined ? destination : 43
      await act(slot, { [slot]: `${result}:${amount}`, cursor: null }, 'store seeds')
      if (stems !== undefined) {
        await teleport(server, state, [x, 4, 5.5])
        const client = state.bot._client
        const soil = stemPlot(destination === 28 ? -1 : 1)
        const grass = soil.offset(0, 0, 1)
        const crop = destination === 28 ? 'melon_stem' : 'pumpkin_stem'
        const fence = async label => {
          const marker = `stem_fence_${state.name}_${destination}_${label}`
          let fenced = false
          const onMessage = message => { if (message.includes(marker)) fenced = true }
          state.bot.on('messagestr', onMessage)
          state.bot.chat('/me ' + marker)
          await wait(() => fenced, 'stem packet fence was not observed')
          state.bot.removeListener('messagestr', onMessage)
        }
        client.write('held_item_slot', { slotId: slot - 36 })
        if (stems) {
          useStemPlot(grass)
          await fence('grass')
          assert.equal(state.bot.blockAt(grass.offset(0, 1, 0))?.name, 'air')
          assert.equal(count(state.slots[slot]), amount, 'wrong substrate consumed a seed')
        }
        useStemPlot(soil)
        const accepted = soil.offset(0, 1, 0)
        if (!stems) {
          // The legacy generic path relies on real client prediction for the
          // stack decrement. This raw control only observes the server's block.
          await wait(() => state.bot.blockAt(accepted)?.name === crop, 'baseline crop placement changed')
          break
        }
        await wait(() => state.bot.blockAt(accepted)?.name === crop && count(state.slots[slot]) === amount - 1,
          crop + ': seed did not plant or did not cost exactly one')
        assert.equal(Number(state.bot.blockAt(accepted).getProperties().age), 0)
        if (stems) {
          useStemPlot(soil)
          await fence('occupied')
        }
        const left = amount - 1
        assert.equal(count(state.slots[slot]), left, 'occupied planting consumed a seed')
        if (left > 0) {
          await act(slot, { [slot]: null, cursor: `${result}:${left}` }, 'remove leftover seeds')
          await act(destination, { [destination]: `${result}:${left}`, cursor: null }, 'store leftover seeds')
        }
      }
    }
  }
}

try {
  const cases = testMushroomStew
    ? [['mushroom-stew-opt-in', true]]
    : testPumpkinPie
    ? [['pumpkin-pie-opt-in', true]]
    : testStoneAxe
    ? [['stone-axe-opt-in', true]]
    : testShovelPath
    ? [['path-off', true], ['path-on', true]]
    : process.env.MC_PLAIN_STEM_PLANTING === '1'
    ? [['stem-off', true, false], ['stem-on', true, true]]
    : testFurnaceShiftWhole
      ? [['default-off', false], ['shift-stack-off', true], ['opt-in', true]]
      : testCauldronPowder
        ? [['powder-off', true], ['powder-on', true]]
        : testCauldronLava
        ? [['lava-draw-off', true], ['lava-draw-on', true],
            ...(testCauldronLavaRefill ? [['lava-refill-on', true]] : [])]
        : [['default-off', false], ['opt-in', true]]
  for (const [label, enabled, stems] of cases) {
    const server = await launch(label, enabled, stems)
    const needsModernMaterials = testWorkbenchAmethyst || testFurnaceCopper || ['copper', 'raw_copper'].includes(fixtureStorageMetal)
      || ['raw_iron', 'raw_gold'].includes(fixtureStorageBulk)
    const selected = profiles.filter(profile =>
      (!(needsModernMaterials && enabled) && !testCauldronPowder) || profile.version !== '1.16.5')
    await Promise.all(selected.map(profile => check(server, enter(server, profile), profile.index, enabled, stems)))
    await stop(server, true)
  }
} catch (error) {
  for (const server of servers) console.error(server.lines.slice(-18).join('\n'))
  throw error
} finally {
  for (const bot of clients) if (!bot._client.ended) bot.quit()
  await Promise.all(servers.filter(server => !server.done).map(server => stop(server, false)))
  await rm(root, { recursive: true, force: true })
}
