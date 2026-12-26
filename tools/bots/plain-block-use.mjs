// Exercise opt-in manual block use with real protocol clients on private loopback fixtures.
// Run: MC_PLAIN_BLOCK_USE_BINARY=/path/to/morecore node tools/bots/plain-block-use.mjs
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
import { Vec3 } from 'vec3'
import prismarineItem from 'prismarine-item'
import { versions } from './local-client.mjs'

const concreteWetCandleFixture = process.env.MC_PLAIN_CONCRETE_WET_CANDLE === '1'
const concreteWetAmethystFixture = process.env.MC_PLAIN_CONCRETE_WET_AMETHYST === '1'
const concreteWetLanternFixture = concreteWetAmethystFixture || process.env.MC_PLAIN_CONCRETE_WET_LANTERN === '1'
const concreteOakSlabUnderside = process.env.MC_PLAIN_CONCRETE_OAK_SLAB_UNDERSIDE === '1'
const concreteSlabUnderside = concreteOakSlabUnderside || process.env.MC_PLAIN_CONCRETE_SLAB_UNDERSIDE === '1'
const concreteWetSlabFixture = concreteSlabUnderside || process.env.MC_PLAIN_CONCRETE_WET_SLAB === '1'
const concreteFixture = process.env.MC_PLAIN_CONCRETE_WATER === '1'
const concreteFalling = process.env.MC_PLAIN_CONCRETE_FALLING === '1'
const concreteFlowing = concreteFalling || process.env.MC_PLAIN_CONCRETE_FLOWING === '1'
const concreteWaterLevel = concreteFalling ? 8 : concreteFlowing ? 3 : 0
const basaltFixture = process.env.MC_PLAIN_LAVA_BASALT === '1'
const lavaWetSlabFixture = process.env.MC_PLAIN_LAVA_WET_SLAB === '1'
const lavaFixture = process.env.MC_PLAIN_LAVA_WATER === '1'
const lavaCobble = process.env.MC_PLAIN_LAVA_COBBLE === '1'
const lavaFlowing = lavaCobble || process.env.MC_PLAIN_LAVA_FLOWING === '1'
const tallSeagrassFloorFixture = process.env.MC_PLAIN_TALL_SEAGRASS_FLOOR === '1'
const seagrassFertilizeFixture = process.env.MC_PLAIN_SEAGRASS_FERTILIZE === '1'
const seagrassSandFixture = process.env.MC_PLAIN_SEAGRASS_SAND_SUPPORT === '1'
const seagrassFixture = process.env.MC_PLAIN_SEAGRASS_SUPPORT === '1' || seagrassSandFixture || seagrassFertilizeFixture
const seaPickleBucketFixture = process.env.MC_PLAIN_SEA_PICKLE_BUCKET === '1'
const seaPickleSandFixture = process.env.MC_PLAIN_WET_SEA_PICKLE_SAND_SUPPORT === '1'
const seaPickleWetFixture = seaPickleSandFixture || process.env.MC_PLAIN_WET_SEA_PICKLE_SUPPORT === '1'
const bucketLanternFixture = process.env.MC_PLAIN_LANTERN_WATER_BUCKET === '1'
const bucketGrateFixture = process.env.MC_PLAIN_GRATE_WATER_BUCKET === '1'
const bucketChainFixture = process.env.MC_PLAIN_CHAIN_WATER_BUCKET === '1'
const wetCopperLanternFixture = process.env.MC_PLAIN_WET_COPPER_LANTERN_SUPPORT === '1'
const wetLanternFixture = wetCopperLanternFixture || process.env.MC_PLAIN_WET_LANTERN_SUPPORT === '1'
const wetWallSignFixture = process.env.MC_PLAIN_WET_WALL_SIGN_SUPPORT === '1'
const wetWallHangingSignFixture = process.env.MC_PLAIN_WET_WALL_HANGING_SIGN_SUPPORT === '1'
const wetCeilingHangingSignFixture = process.env.MC_PLAIN_WET_CEILING_HANGING_SIGN === '1'
const wetStandingSignSlab = process.env.MC_PLAIN_WET_STANDING_SIGN_SLAB === '1'
const wetStandingSignFixture = wetStandingSignSlab || wetCeilingHangingSignFixture || wetWallHangingSignFixture || wetWallSignFixture || process.env.MC_PLAIN_WET_STANDING_SIGN_SUPPORT === '1'
const wetLadderSlab = process.env.MC_PLAIN_WET_LADDER_DOUBLE_SLAB === '1'
const wetLadderAndesite = process.env.MC_PLAIN_WET_LADDER_ANDESITE === '1'
const wetLadderFixture = wetLadderAndesite || wetLadderSlab || process.env.MC_PLAIN_WET_LADDER_SUPPORT === '1'
const wetAmethystSlab = process.env.MC_PLAIN_WET_AMETHYST_SLAB_SUPPORT === '1'
const wetAmethystBoundary = process.env.MC_PLAIN_WET_AMETHYST_BOUNDARY === '1'
const wetAmethystFixture = wetAmethystBoundary || wetAmethystSlab || process.env.MC_PLAIN_WET_AMETHYST_SUPPORT === '1'
const scaffoldSlabPillarFixture = process.env.MC_PLAIN_SCAFFOLDING_SLAB_PILLAR === '1'
const scaffoldPillarFixture = scaffoldSlabPillarFixture || process.env.MC_PLAIN_SCAFFOLDING_STONE_PILLAR === '1'
const scaffoldArmRiseFixture = process.env.MC_PLAIN_SCAFFOLDING_ARM_RISE === '1'
const scaffoldCantileverFixture = scaffoldArmRiseFixture || process.env.MC_PLAIN_SCAFFOLDING_STONE_CANTILEVER === '1'
const scaffoldGroundingFixture = process.env.MC_PLAIN_SCAFFOLDING_GROUNDING === '1'
const coralFloorSupportLoss = process.env.MC_PLAIN_FLOOR_CORAL_SUPPORT_LOSS === '1'
const coralPlantFixture = process.env.MC_PLAIN_DRY_CORAL_PLANT_DECAY === '1'
const coralTopSlabFixture = process.env.MC_PLAIN_DRY_CORAL_TOP_SLAB === '1'
const coralFanFixture = coralTopSlabFixture || process.env.MC_PLAIN_DRY_CORAL_FAN_DECAY === '1'
const coralWallSupportLoss = process.env.MC_PLAIN_WALL_CORAL_SUPPORT_LOSS === '1'
const coralWallSlabFixture = coralWallSupportLoss || process.env.MC_PLAIN_DRY_WALL_CORAL_SLAB === '1'
const coralWallFanFixture = coralWallSlabFixture || process.env.MC_PLAIN_DRY_WALL_CORAL_FAN_DECAY === '1'
const coralDecayFixture = process.env.MC_PLAIN_DRY_CORAL_DECAY === '1' || coralFanFixture || coralWallFanFixture || coralPlantFixture || coralFloorSupportLoss
const farmlandWaterFixture = process.env.MC_PLAIN_FARMLAND_WATER_EDITS === '1'
const bambooFixture = process.env.MC_PLAIN_BAMBOO_SAPLING === '1'
const mushroomFloorFixture = process.env.MC_PLAIN_MUSHROOM_SPECIAL_FLOOR === '1'
const deadBushSoilFixture = process.env.MC_PLAIN_DEAD_BUSH_SOIL === '1'
const extractPotFixture = process.env.MC_PLAIN_SURVIVAL_FLOWER_POT_EXTRACT === '1'
const survivalPotFixture = process.env.MC_PLAIN_SURVIVAL_FLOWER_POT === '1'
const azaleaPotFixture = process.env.MC_PLAIN_AZALEA_POTS === '1'
const modernPotFixture = process.env.MC_PLAIN_MODERN_FLOWER_POTS === '1'
const expandedPotFixture = process.env.MC_PLAIN_EXPANDED_FLOWER_POTS === '1'
const classicBloomPotFixture = process.env.MC_PLAIN_CLASSIC_BLOOM_POTS === '1'
const foliagePotFixture = process.env.MC_PLAIN_FOLIAGE_FLOWER_POTS === '1'
const flowerPotFixture = process.env.MC_PLAIN_FLOWER_POTS === '1'
const firstPlantsCompostFixture = process.env.MC_PLAIN_COMPOSTER_FIRST_PLANTS === '1'
const firstCompostFixture = firstPlantsCompostFixture || process.env.MC_PLAIN_COMPOSTER_FIRST_SEEDS === '1'
const blockCompostExtractFixture = process.env.MC_PLAIN_COMPOSTER_BLOCK_EXTRACT === '1'
const heldCompostExtractFixture = blockCompostExtractFixture || process.env.MC_PLAIN_COMPOSTER_HELD_EXTRACT === '1'
const composterFixture = heldCompostExtractFixture || firstCompostFixture || process.env.MC_PLAIN_COMPOSTERS === '1'
const survivalSpongeFixture = process.env.MC_PLAIN_SURVIVAL_SPONGE_POCKET === '1'
const spongePaneName = process.env.MC_PLAIN_SPONGE_PANE
const spongeCopperBars = /^(waxed_)?((exposed|weathered|oxidized)_)?copper_bars$/.test(spongePaneName)
const spongeStainedPaneFixture = spongePaneName === 'red_stained_glass_pane'
const spongePaneFixture = spongeStainedPaneFixture || spongeCopperBars || ['glass_pane', 'iron_bars'].includes(spongePaneName)
const spongeCopperChain = process.env.MC_PLAIN_SPONGE_COPPER_CHAIN === '1'
const spongeChainFixture = spongeCopperChain || process.env.MC_PLAIN_SPONGE_CHAIN === '1'
const spongeStairsFixture = process.env.MC_PLAIN_SPONGE_STAIRS === '1'
const spongeGrateFixture = process.env.MC_PLAIN_SPONGE_COPPER_GRATE === '1'
const spongeLichenFixture = process.env.MC_PLAIN_SPONGE_LICHEN === '1'
const spongeCoralFloorFixture = process.env.MC_PLAIN_SPONGE_FLOOR_CORAL === '1'
const spongeCoralWallFixture = process.env.MC_PLAIN_SPONGE_WALL_CORAL === '1'
const spongeDripstoneFixture = process.env.MC_PLAIN_SPONGE_DRIPSTONE === '1'
const spongeHangingRootsFixture = process.env.MC_PLAIN_SPONGE_HANGING_ROOTS === '1'
const spongeAmethystFixture = process.env.MC_PLAIN_SPONGE_AMETHYST === '1'
const spongeLadderFixture = process.env.MC_PLAIN_SPONGE_LADDER === '1'
const spongeRailFixture = process.env.MC_PLAIN_SPONGE_RAIL === '1'
const spongeCandleFixture = process.env.MC_PLAIN_SPONGE_CANDLE === '1'
const spongeHangingLanternFixture = process.env.MC_PLAIN_SPONGE_HANGING_LANTERN === '1'
const spongeLanternFixture = spongeHangingLanternFixture || process.env.MC_PLAIN_SPONGE_FLOOR_LANTERN === '1'
const spongePickleFixture = process.env.MC_PLAIN_SPONGE_SEA_PICKLE === '1'
const spongeSlabFixture = process.env.MC_PLAIN_SPONGE_WET_SLAB === '1'
const spongePlantFixture = process.env.MC_PLAIN_SPONGE_SEAGRASS === '1'
const spongeFixture = spongeGrateFixture || spongeHangingRootsFixture || spongeCoralFloorFixture || spongeCoralWallFixture || spongePaneFixture || spongeChainFixture || spongeStairsFixture || spongeLichenFixture || spongeDripstoneFixture || spongeAmethystFixture || spongeLadderFixture || spongeRailFixture || spongeCandleFixture || spongeLanternFixture || spongePickleFixture || survivalSpongeFixture || spongePlantFixture || spongeSlabFixture || process.env.MC_PLAIN_SPONGE_POCKETS === '1'
const lilyFixture = process.env.MC_PLAIN_LILY_PADS === '1'
const lilyFrostFixture = process.env.MC_PLAIN_LILY_PADS_FROSTED_ICE === '1'
const lilyIceFixture = lilyFrostFixture || process.env.MC_PLAIN_LILY_PADS_ICE === '1'
const oakSlabBucketFixture = process.env.MC_PLAIN_WATER_BUCKET_OAK_SLAB === '1'
const stoneSlabBucketFixture = process.env.MC_PLAIN_WATER_BUCKET_SLAB === '1' || oakSlabBucketFixture
const oakSlabDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_OAK_SLAB === '1'
const slabDrainReachFixture = process.env.MC_PLAIN_EMPTY_BUCKET_SLAB_REACH === '1'
const slabDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_SLAB === '1' || oakSlabDrainFixture || slabDrainReachFixture
const drainSlabName = oakSlabDrainFixture ? 'oak_slab' : 'stone_slab'
const lilyFlowing = process.env.MC_PLAIN_LILY_FLOWING === '1'
const tallFlowerFertilizer = process.env.MC_PLAIN_TALL_FLOWER_FERTILIZER === '1'
const tallGrassSoilFixture = process.env.MC_PLAIN_TALL_GRASS_SOIL === '1'
const tallFlowerSoilFixture = tallGrassSoilFixture || process.env.MC_PLAIN_TALL_FLOWER_SOIL === '1'
const survivalSpongeDrying = process.env.MC_PLAIN_SURVIVAL_NETHER_SPONGE_DRYING === '1'
const spongeDryingFixture = survivalSpongeDrying || process.env.MC_PLAIN_NETHER_SPONGE_DRYING === '1'
const spongeDryingOverworld = process.env.MC_PLAIN_SPONGE_OVERWORLD === '1'
const chorusFlowerFixture = process.env.MC_PLAIN_CHORUS_FLOWER === '1'
const powderSnowyGroundFixture = process.env.MC_PLAIN_POWDER_SNOWY_GROUND === '1'
const snowyGroundFixture = powderSnowyGroundFixture || process.env.MC_PLAIN_SNOWY_GROUND === '1'
const terracottaSoilCoverFixture = process.env.MC_PLAIN_SOIL_TERRACOTTA_COVER === '1'
const quartzSoilCoverFixture = process.env.MC_PLAIN_SOIL_QUARTZ_COVER === '1'
const cobblestoneSoilCoverFixture = process.env.MC_PLAIN_SOIL_COBBLESTONE_COVER === '1'
const dirtSoilCoverFixture = process.env.MC_PLAIN_SOIL_DIRT_COVER === '1'
const allPlankSoilCoverFixture = process.env.MC_PLAIN_SOIL_ALL_PLANK_COVERS === '1'
const plankSoilCoverFixture = allPlankSoilCoverFixture || process.env.MC_PLAIN_SOIL_PLANK_COVER === '1'
const gravitySoilCoverFixture = process.env.MC_PLAIN_SOIL_GRAVITY_COVER === '1'
const doubleSlabSoilCoverFixture = process.env.MC_PLAIN_SOIL_DOUBLE_SLAB_COVER === '1'
const pathCoverFixture = process.env.MC_PLAIN_DIRT_PATH_COVER === '1'
const farmlandCoverFixture = process.env.MC_PLAIN_FARMLAND_STONE_COVER === '1'
if ((doubleSlabSoilCoverFixture || gravitySoilCoverFixture) && pathCoverFixture === farmlandCoverFixture) {
  throw new Error('Select exactly one of MC_PLAIN_DIRT_PATH_COVER and MC_PLAIN_FARMLAND_STONE_COVER')
}
const campfireHayFixture = process.env.MC_PLAIN_CAMPFIRE_HAY_SIGNAL === '1'
const wetCampfireHayFixture = process.env.MC_PLAIN_WET_CAMPFIRE_HAY_SIGNAL === '1'
const campfireDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_CAMPFIRE === '1'
const campfireWetFixture = campfireDrainFixture || wetCampfireHayFixture || process.env.MC_PLAIN_WET_CAMPFIRE_PLACEMENT === '1'
const campfireFlowing = process.env.MC_PLAIN_CAMPFIRE_FLOWING === '1'
const doorLeverFixture = process.env.MC_PLAIN_DOOR_LEVER
const doorRepeaterFixture = process.env.MC_PLAIN_DOOR_REPEATER
const doorButtonFixture = process.env.MC_PLAIN_DOOR_BUTTON
const ironDoorPowerFixture = doorRepeaterFixture === 'iron' || doorButtonFixture === 'iron' || doorLeverFixture === 'iron' || process.env.MC_PLAIN_IRON_DOOR_POWER === '1'
const woodenDoorPowerFixture = doorRepeaterFixture === 'wood' || doorButtonFixture === 'wood' || doorLeverFixture === 'wood' || process.env.MC_PLAIN_WOOD_DOOR_POWER === '1'
const copperDoorFloorFixture = process.env.MC_PLAIN_COPPER_DOOR_FLOOR_LOSS === '1'
const doorSlabFloorFixture = process.env.MC_PLAIN_DOOR_SLAB_FLOOR_LOSS === '1'
const doorFloorFixture = doorSlabFloorFixture || copperDoorFloorFixture || process.env.MC_PLAIN_DOOR_FLOOR_LOSS === '1'
const flatRailFixture = process.env.MC_PLAIN_FLAT_ORDINARY_RAILS === '1'
const vineSupportFixture = process.env.MC_PLAIN_VINE_SUPPORT_LOSS === '1'
const netherVineExtendFixture = process.env.MC_PLAIN_NETHER_VINE_EXTENSION === '1'
const netherVineReformFixture = process.env.MC_PLAIN_NETHER_VINE_TIP_REFORM === '1'
const netherVineTripleFixture = process.env.MC_PLAIN_NETHER_VINE_TRIPLE === '1'
const netherVineBoundedFixture = process.env.MC_PLAIN_NETHER_VINE_BOUNDED_CHAIN === '1'
const netherVineChainFixture = netherVineBoundedFixture || netherVineTripleFixture || process.env.MC_PLAIN_NETHER_VINE_SHORT_CHAIN === '1'
const netherVineBasaltFixture = process.env.MC_PLAIN_NETHER_VINE_BASALT_SUPPORT === '1'
const netherVineTipFixture = netherVineBasaltFixture || process.env.MC_PLAIN_NETHER_VINE_TIP_SUPPORT === '1' || netherVineExtendFixture
const vineCappedSideFixture = process.env.MC_PLAIN_VINE_CAPPED_SIDE === '1'
const vineCeilingFixture = process.env.MC_PLAIN_VINE_CEILING_LOSS === '1' || vineCappedSideFixture
const magmaBubbleFixture = process.env.MC_PLAIN_MAGMA_BUBBLE === '1'
const bubbleLateCapFixture = process.env.MC_PLAIN_BUBBLE_LATE_CAP === '1'
const soulBubbleFixture = bubbleLateCapFixture || process.env.MC_PLAIN_SOUL_BUBBLE === '1' || magmaBubbleFixture
const bubbleSupport = magmaBubbleFixture ? 'magma_block' : 'soul_sand'
const bubbleCounterSupport = magmaBubbleFixture ? 'soul_sand' : 'magma_block'
const bubbleDirection = magmaBubbleFixture ? 'downward' : 'upward'
const soulBubbleFlowing = process.env.MC_PLAIN_SOUL_BUBBLE_FLOWING === '1'
const poweredWallBellFixture = process.env.MC_PLAIN_POWERED_WALL_BELL === '1'
const poweredCeilingBellFixture = process.env.MC_PLAIN_POWERED_CEILING_BELL === '1'
const poweredFloorBellSwitchFixture = process.env.MC_PLAIN_POWERED_FLOOR_BELL_SWITCH === '1'
const poweredFloorBellFixture = poweredFloorBellSwitchFixture || process.env.MC_PLAIN_POWERED_FLOOR_BELL === '1'
const floorBellFixture = process.env.MC_PLAIN_FLOOR_BELL_RING === '1'
const ceilingChainBellFixture = process.env.MC_PLAIN_CEILING_CHAIN_BELL_RING === '1'
const ceilingSlabBellFixture = process.env.MC_PLAIN_CEILING_SLAB_BELL_RING === '1'
const ceilingBellFixture = ceilingSlabBellFixture || ceilingChainBellFixture || process.env.MC_PLAIN_CEILING_BELL_RING === '1'
const bellAnimationFixture = process.env.MC_PLAIN_BELL_ANIMATION === '1'
const wallBellSlabFixture = process.env.MC_PLAIN_WALL_SLAB_BELL_RING === '1'
const wallBellFixture = wallBellSlabFixture || bellAnimationFixture || process.env.MC_PLAIN_WALL_BELL_RING === '1'
const dragonEggFixture = process.env.MC_PLAIN_DRAGON_EGG_TELEPORT === '1'
const soulFireChargeFixture = process.env.MC_PLAIN_SOUL_FIRE_CHARGE === '1'
const soulFireFixture = soulFireChargeFixture || process.env.MC_PLAIN_SOUL_FIRE_IGNITION === '1'
const soulFireSideFixture = process.env.MC_PLAIN_SOUL_FIRE_SIDE === '1'
const setblockTorchGlass = process.env.MC_PLAIN_SETBLOCK_WALL_TORCH_GLASS === '1'
const setblockTorchFixture = setblockTorchGlass || process.env.MC_PLAIN_SETBLOCK_WALL_TORCH === '1'
const redstoneOreSurvivalTouchFixture = process.env.MC_PLAIN_SURVIVAL_ORE_TOUCH === '1'
const redstoneOreTouchFixture = redstoneOreSurvivalTouchFixture || process.env.MC_PLAIN_REDSTONE_ORE_TOUCH === '1'
const redstoneOreStepFixture = process.env.MC_PLAIN_REDSTONE_ORE_STEP === '1'
const pistonPushFixture = process.env.MC_PLAIN_PISTON_SINGLE_PUSH === '1'
const verticalPistonFixture = process.env.MC_PLAIN_VERTICAL_EMPTY_PISTON === '1'
const stickyEmptyPistonFixture = process.env.MC_PLAIN_STICKY_EMPTY_PISTON === '1'
const pistonTorchFixture = process.env.MC_PLAIN_PISTON_SIDE_TORCH === '1'
const pistonRepeaterFixture = process.env.MC_PLAIN_PISTON_SIDE_REPEATER === '1'
const pistonWeightedPlateFixture = process.env.MC_PLAIN_PISTON_SIDE_WEIGHTED_PLATE === '1'
const pistonPlateFixture = process.env.MC_PLAIN_PISTON_SIDE_PLATE === '1'
const pistonLeverFixture = process.env.MC_PLAIN_PISTON_SIDE_LEVER === '1'
const pistonWoodButtonFixture = process.env.MC_PLAIN_PISTON_SIDE_WOOD_BUTTON === '1'
const pistonButtonFixture = process.env.MC_PLAIN_PISTON_SIDE_BUTTON === '1' || pistonWoodButtonFixture
const emptyPistonFixture = pistonTorchFixture || pistonRepeaterFixture || pistonWeightedPlateFixture || pistonPlateFixture || verticalPistonFixture || stickyEmptyPistonFixture || pistonLeverFixture || pistonButtonFixture || process.env.MC_PLAIN_EMPTY_PISTON === '1'
const wetIronTrapdoorFixture = process.env.MC_PLAIN_WET_IRON_TRAPDOOR_POWER === '1'
const trapdoorLeverFixture = process.env.MC_PLAIN_IRON_TRAPDOOR_LEVER === '1'
const trapdoorPowerFixture = trapdoorLeverFixture || process.env.MC_PLAIN_IRON_TRAPDOOR_POWER === '1'
const copperTrapdoorFixture = process.env.MC_PLAIN_COPPER_TRAPDOOR_POWER === '1'
const woodTrapdoorRepeaterFixture = process.env.MC_PLAIN_WOOD_TRAPDOOR_REPEATER === '1'
const woodTrapdoorButtonFixture = process.env.MC_PLAIN_WOOD_TRAPDOOR_BUTTON === '1'
const woodTrapdoorFixture = woodTrapdoorRepeaterFixture || woodTrapdoorButtonFixture || copperTrapdoorFixture || process.env.MC_PLAIN_WOOD_TRAPDOOR_POWER === '1'
const gateTorchFixture = process.env.MC_PLAIN_GATE_TORCH === '1'
const gateRepeaterFixture = process.env.MC_PLAIN_GATE_REPEATER === '1'
const diodeSlabFloorFixture = process.env.MC_PLAIN_DIODE_SLAB_FLOOR === '1'
const diodeFloorFixture = diodeSlabFloorFixture || process.env.MC_PLAIN_DIODE_STONE_FLOOR === '1'
const gateLeverFixture = process.env.MC_PLAIN_FENCE_GATE_LEVER === '1'
const gateButtonFixture = process.env.MC_PLAIN_FENCE_GATE_BUTTON === '1'
const gatePowerFixture = gateTorchFixture || gateButtonFixture || gateLeverFixture || gateRepeaterFixture || process.env.MC_PLAIN_FENCE_GATE_POWER === '1'
const hopperLeverFixture = process.env.MC_PLAIN_HOPPER_SIDE_LEVER === '1'
const hopperButtonFixture = process.env.MC_PLAIN_HOPPER_SIDE_BUTTON === '1'
const hopperLockFixture = hopperButtonFixture || hopperLeverFixture || process.env.MC_PLAIN_HOPPER_DIRECT_LOCK === '1'
const railLineSwitchFixture = process.env.MC_PLAIN_RAIL_LINE_SWITCHES === '1'
const railPowerPairFixture = railLineSwitchFixture || process.env.MC_PLAIN_DIRECT_RAIL_PAIR === '1'
const railPowerTripleFixture = process.env.MC_PLAIN_DIRECT_RAIL_TRIPLE === '1'
const railButtonFixture = process.env.MC_PLAIN_POWERED_RAIL_BUTTON === '1'
const railLeverFixture = process.env.MC_PLAIN_POWERED_RAIL_LEVER === '1'
const railPowerFixture = railButtonFixture || railLeverFixture || railPowerPairFixture || railPowerTripleFixture || process.env.MC_PLAIN_DIRECT_POWERED_RAILS === '1'
const poweredLeverSupportFixture = process.env.MC_PLAIN_POWERED_LEVER_SUPPORT === '1'
const poweredButtonSlabFixture = process.env.MC_PLAIN_POWERED_BUTTON_SLAB_SUPPORT === '1'
const spruceButtonSupportFixture = process.env.MC_PLAIN_POWERED_SPRUCE_BUTTON_SUPPORT === '1'
const poweredButtonSupportFixture = spruceButtonSupportFixture || poweredButtonSlabFixture || process.env.MC_PLAIN_POWERED_BUTTON_SUPPORT === '1'
const noteRepeaterFixture = process.env.MC_PLAIN_NOTE_REPEATER === '1'
const noteTorchFixture = process.env.MC_PLAIN_NOTE_TORCH === '1'
const noteAttackFixture = process.env.MC_PLAIN_NOTE_ATTACK_PREVIEW === '1'
const noteSwitchFixture = process.env.MC_PLAIN_NOTE_SWITCH_POWER === '1'
const notePowerFixture = noteSwitchFixture || process.env.MC_PLAIN_NOTE_POWER === '1'
const furnitureNoteFixture = process.env.MC_PLAIN_NOTE_WOODEN_FURNITURE === '1'
const familyNoteFixture = process.env.MC_PLAIN_NOTE_BASE_FAMILIES === '1'
const logNoteFixture = process.env.MC_PLAIN_NOTE_LOG_BASES === '1'
const stoneNoteFixture = process.env.MC_PLAIN_NOTE_STONE_BASES === '1'
const glassNoteFixture = process.env.MC_PLAIN_NOTE_GLASS_BASES === '1'
const sedimentNoteFixture = process.env.MC_PLAIN_NOTE_SEDIMENT_BASES === '1'
const noteAirBaseFixture = process.env.MC_PLAIN_NOTE_BASE_AIR === '1'
const extendedNoteFixture = noteAirBaseFixture || process.env.MC_PLAIN_NOTE_EXTENDED_BASES === '1' || familyNoteFixture || furnitureNoteFixture || sedimentNoteFixture || glassNoteFixture || stoneNoteFixture || logNoteFixture
const campfireBucketFixture = process.env.MC_PLAIN_CAMPFIRE_WATER_BUCKET === '1'
const campfireFixture = campfireBucketFixture || process.env.MC_PLAIN_CAMPFIRE_TOOLS === '1'
const pathFixture = process.env.MC_PLAIN_SHOVEL_PATH === '1'
const carveFixture = process.env.MC_PLAIN_CARVE_PUMPKIN === '1'
const stripFixture = process.env.MC_PLAIN_STRIP_PILLARS === '1'
const wetCopperTrapdoorFixture = process.env.MC_PLAIN_COPPER_TRAPDOOR_WAX === '1'
const liveBulbWaxFixture = process.env.MC_PLAIN_COPPER_BULB_WAX === '1'
const copperBarsWaxFixture = process.env.MC_PLAIN_COPPER_BARS_WAX === '1'
const copperLanternWaxFixture = process.env.MC_PLAIN_COPPER_LANTERN_WAX === '1'
const copperChainWaxFixture = process.env.MC_PLAIN_COPPER_CHAIN_WAX === '1'
const wetCopperDecorationFixture = copperLanternWaxFixture || copperChainWaxFixture
const copperFixture = copperBarsWaxFixture || liveBulbWaxFixture || wetCopperTrapdoorFixture || process.env.MC_PLAIN_COPPER_USE === '1'
const doorSoundFixture = process.env.MC_PLAIN_WOOD_DOOR_SOUND === '1'
const woodFixture = process.env.MC_PLAIN_WOOD_USE === '1'
const multipartCollision = process.env.MC_PLAIN_MULTIPART_COLLISION === '1'
const cakeOffhandFixture = process.env.MC_PLAIN_CAKE_OFFHAND_FOOD === '1'
const cakeHeldFixture = cakeOffhandFixture || process.env.MC_PLAIN_CAKE_HELD_FOOD === '1'
const railBucketFixture = process.env.MC_PLAIN_RAIL_BUCKET === '1'
const wetDetectorRailFloorFixture = process.env.MC_PLAIN_WET_DETECTOR_RAIL_FLOOR === '1'
const wetRailFloorFixture = wetDetectorRailFloorFixture || process.env.MC_PLAIN_WET_RAIL_FLOOR === '1'
const signDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_STANDING_SIGN === '1'
const pickleDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_SEA_PICKLE === '1'
const lanternDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_LANTERN === '1'
const candleDrainFixture = process.env.MC_PLAIN_EMPTY_BUCKET_CANDLE === '1'
const seededContainedDrain = signDrainFixture || lanternDrainFixture || pickleDrainFixture
const wetCandleFloorFixture = process.env.MC_PLAIN_WET_CANDLE_FLOOR === '1'
const survivalCandleSnuff = process.env.MC_PLAIN_SURVIVAL_CANDLE_SNUFF === '1'
const candleBucketFixture = survivalCandleSnuff || wetCandleFloorFixture || process.env.MC_PLAIN_CANDLE_WATER_BUCKET === '1'
const cakeFixture = cakeHeldFixture || process.env.MC_PLAIN_CAKE_USE === '1'
const daylightLampFixture = process.env.MC_PLAIN_DAYLIGHT_DETECTOR_LAMPS === '1'
const periodicDaylightFixture = daylightLampFixture || process.env.MC_PLAIN_DAYLIGHT_DETECTOR_PERIODIC === '1'
const daylightDetectorFixture = periodicDaylightFixture || process.env.MC_PLAIN_DAYLIGHT_DETECTOR_USE === '1'
const root = await mkdtemp(join(tmpdir(), 'mc-local-plain-block-use-'))
const binary = process.env.MC_PLAIN_BLOCK_USE_BINARY
  ? resolve(process.env.MC_PLAIN_BLOCK_USE_BINARY)
  : resolve(dirname(fileURLToPath(import.meta.url)), '../../target/debug/morecore')
const servers = []
const clients = new Set()
const profiles = versions.flatMap((version, index) => [
  { version, index, name: `UseActor${index}`, level: 3 },
  { version, index, name: `UseViewer${index}`, level: 3 }
])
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

async function launch (label, experimental) {
  const cwd = join(root, label)
  await mkdir(cwd)
  await writeFile(join(cwd, 'eula.txt'), 'eula=true\n')
  await writeFile(join(cwd, 'server.properties'), [
    'online-mode=false', 'server-ip=127.0.0.1', 'server-port=0', 'view-distance=2',
    'gamemode=creative', 'spawn-protection=0', ''
  ].join('\n'))
  await writeFile(join(cwd, 'ops.json'), JSON.stringify(profiles.map(({ name, level }) => ({
    name, uuid: uuid(name), level, bypassesPlayerLimit: false
  }))))
  if (experimental || daylightDetectorFixture || candleDrainFixture || seededContainedDrain || poweredFloorBellSwitchFixture || concreteWetCandleFixture || wetRailFloorFixture || copperBarsWaxFixture || powderSnowyGroundFixture || tallSeagrassFloorFixture || lilyFrostFixture || noteSwitchFixture || wetCandleFloorFixture || liveBulbWaxFixture || railPowerFixture || diodeFloorFixture || hopperLockFixture || basaltFixture || slabDrainFixture || poweredLeverSupportFixture || poweredButtonSupportFixture || tallFlowerFertilizer || extractPotFixture || survivalPotFixture || concreteFixture || concreteWetLanternFixture || concreteWetSlabFixture || lavaFixture || lavaWetSlabFixture || seagrassFixture || seaPickleWetFixture || wetCopperDecorationFixture || wetLanternFixture || wetStandingSignFixture || wetLadderFixture || wetAmethystFixture || wetCopperTrapdoorFixture || wetIronTrapdoorFixture || coralDecayFixture || farmlandWaterFixture || spongeFixture || lilyFixture || spongeDryingFixture || pathCoverFixture || farmlandCoverFixture || campfireWetFixture || ironDoorPowerFixture || woodenDoorPowerFixture || vineSupportFixture || netherVineReformFixture || netherVineChainFixture || vineCeilingFixture || soulBubbleFixture || cakeFixture || notePowerFixture || trapdoorPowerFixture || woodTrapdoorFixture || gatePowerFixture || scaffoldCantileverFixture || scaffoldGroundingFixture || noteTorchFixture || noteRepeaterFixture || emptyPistonFixture || pistonPushFixture) {
    await writeFile(join(cwd, 'morecore.toml'), '[world]\n' +
      ((wetRailFloorFixture || seededContainedDrain) ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:stone,minecraft:water"\n' : '') +
      ((floorBellFixture || poweredFloorBellFixture) && experimental ? 'experimental-floor-bell-ring = true\n' : '') +
      ((ceilingBellFixture || poweredCeilingBellFixture) && experimental ? 'experimental-ceiling-bell-ring = true\n' : '') +
      ((wallBellFixture || poweredWallBellFixture) && experimental ? 'experimental-wall-bell-ring = true\n' : '') +
      (doorFloorFixture && experimental ? 'experimental-door-floor-loss = true\n' : '') +
      (flatRailFixture && experimental ? 'experimental-flat-plain-rails = true\n' : '') +
      (dragonEggFixture && experimental ? 'experimental-dragon-egg-teleport = true\n' : '') +
      ((soulFireFixture || soulFireSideFixture) && experimental ? 'experimental-soul-fire-ignition = true\n' : '') +
      (setblockTorchFixture && experimental ? 'experimental-setblock-wall-torch-loss = true\n' : '') +
      (redstoneOreTouchFixture && experimental ? 'experimental-redstone-ore-touch = true\n' : '') +
      (redstoneOreStepFixture && experimental ? 'experimental-redstone-ore-step = true\n' : '') +
      (soulBubbleFixture ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=${soulBubbleFlowing ? 3 : 0}]"\n` : '') +
      (soulBubbleFixture && experimental ? `experimental-single-${magmaBubbleFixture ? 'magma' : 'soul'}-bubble = true\n` : '') +
      (copperBarsWaxFixture || vineSupportFixture || vineCeilingFixture || ((diodeFloorFixture || railPowerFixture || wetAmethystFixture || wetCandleFloorFixture || wetRailFloorFixture || coralFloorSupportLoss || coralWallSupportLoss) && experimental) ? 'experimental-neighbor-connections = true\n' : '') +
      (vineSupportFixture && experimental ? 'experimental-vine-support-loss = true\n' : '') +
      (netherVineTipFixture && experimental ? `experimental-nether-vine-${netherVineExtendFixture ? 'extension' : 'tip-support'} = true\n` : '') +
      (netherVineBoundedFixture ? 'flat-layers = "minecraft:bedrock,minecraft:netherrack,7*minecraft:twisting_vines_plant,minecraft:twisting_vines,minecraft:air,minecraft:weeping_vines,8*minecraft:weeping_vines_plant,minecraft:netherrack"\n' : netherVineTripleFixture ? 'flat-layers = "minecraft:bedrock,minecraft:netherrack,2*minecraft:twisting_vines_plant,minecraft:twisting_vines,minecraft:air,minecraft:weeping_vines,2*minecraft:weeping_vines_plant,minecraft:netherrack"\n' : netherVineReformFixture || netherVineChainFixture ? 'flat-layers = "minecraft:bedrock,minecraft:netherrack,minecraft:twisting_vines_plant,minecraft:twisting_vines,minecraft:air,minecraft:weeping_vines,minecraft:weeping_vines_plant,minecraft:netherrack"\n' : '') +
      (netherVineReformFixture && experimental ? 'experimental-nether-vine-tip-reform = true\n' : '') +
      (netherVineChainFixture && experimental ? 'experimental-nether-vine-short-chain = true\n' : '') +
      (vineCeilingFixture && experimental ? 'experimental-vine-ceiling-loss = true\n' : '') +
      (ironDoorPowerFixture && experimental ? 'experimental-direct-iron-doors = true\n' : '') +
      (woodenDoorPowerFixture && experimental ? 'experimental-direct-wooden-doors = true\n' : '') +
      (campfireWetFixture ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=${campfireFlowing ? 3 : 0}]"\n` : '') +
      ((campfireWetFixture && experimental) || wetCampfireHayFixture || campfireDrainFixture ? 'experimental-wet-campfire-placement = true\n' : '') +
      ((campfireHayFixture || wetCampfireHayFixture) && experimental ? 'experimental-campfire-hay-signal = true\n' : '') +
      (pathCoverFixture && experimental ? 'experimental-dirt-path-cover = true\n' : '') +
      (farmlandCoverFixture ? 'experimental-farmland-tilling = true\n' : '') +
      (farmlandCoverFixture && experimental ? 'experimental-farmland-stone-cover = true\n' : '') +
      (snowyGroundFixture && experimental ? 'experimental-snowy-ground = true\n' : '') +
      (powderSnowyGroundFixture ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:powder_snow"\n' : '') +
      (chorusFlowerFixture && experimental ? 'experimental-chorus-flower-support = true\n' : '') +
      (spongeDryingFixture ? `dimension = "${spongeDryingOverworld ? 'overworld' : 'nether'}"\nflat-base-y = 0\nflat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block"\n` : '') +
      (survivalSpongeDrying ? 'experimental-survival-sponge-pockets = true\nexperimental-sponge-source-pockets = true\nexperimental-ground-items = true\nexperimental-plain-inventory = true\n' : '') +
      (spongeDryingFixture && experimental ? 'experimental-nether-sponge-drying = true\n' : '') +
      (tallFlowerFertilizer ? 'experimental-tall-flower-soil = true\nexperimental-crop-fertilization = true\nexperimental-ground-items = true\n' : '') +
      (tallFlowerFertilizer && experimental ? 'experimental-tall-flower-fertilization = true\n' : '') +
      (tallFlowerSoilFixture && experimental ? 'experimental-tall-flower-soil = true\n' : '') +
      (lilyFixture ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=${lilyFlowing ? 3 : 0}]"\n` : '') +
      ((lilyFixture || lilyIceFixture) && experimental ? 'experimental-lily-pad-surface = true\n' : '') +
      (lilyFrostFixture ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:frosted_ice[age=2]"\n' : '') +
      (lilyIceFixture && experimental ? 'experimental-lily-pad-ice = true\n' : '') +
      (stoneSlabBucketFixture && experimental ? 'experimental-water-bucket-slab = true\n' : '') +
      (slabDrainFixture ? `flat-layers = "minecraft:bedrock,minecraft:dirt,minecraft:stone,minecraft:${drainSlabName}[waterlogged=true]"\n` : '') +
      ((slabDrainFixture || campfireDrainFixture || candleDrainFixture || seededContainedDrain || railBucketFixture) && experimental ? 'experimental-empty-bucket-slab = true\n' : '') +
      (spongeFixture ? `flat-layers = "minecraft:bedrock,${(spongePickleFixture || spongeLanternFixture || spongeCandleFixture || spongeRailFixture || spongeDripstoneFixture || spongeCoralFloorFixture) ? 'minecraft:dirt,minecraft:stone' : '2*minecraft:dirt'},minecraft:water[level=0]"\n` : '') +
      ((spongeFixture && experimental) || survivalSpongeFixture ? 'experimental-sponge-source-pockets = true\n' : '') +
      (survivalSpongeFixture ? 'experimental-ground-items = true\nexperimental-plain-inventory = true\nexperimental-plain-crafting = true\n' : '') +
      (survivalSpongeFixture && experimental ? 'experimental-survival-sponge-pockets = true\n' : '') +
      (composterFixture && experimental ? 'experimental-plain-composters = true\nexperimental-ground-items = true\n' : '') +
      (((flowerPotFixture || modernPotFixture || azaleaPotFixture || expandedPotFixture || foliagePotFixture || classicBloomPotFixture) && experimental) || survivalPotFixture || extractPotFixture ? 'experimental-plain-flower-pots = true\n' : '') +
      (survivalPotFixture ? 'experimental-crop-soil = true\nexperimental-small-flower-harvest = true\nexperimental-ground-items = true\n' : '') +
      ((((survivalPotFixture || azaleaPotFixture) && experimental) || extractPotFixture) ? 'experimental-survival-flower-pot-insert = true\n' : '') +
      ((extractPotFixture || azaleaPotFixture) && experimental ? 'experimental-survival-flower-pot-extract = true\n' : '') +
      (bambooFixture && experimental ? 'experimental-bamboo-sapling-support = true\n' : '') +
      (mushroomFloorFixture && experimental ? 'experimental-mushroom-special-floor = true\n' : '') +
      (deadBushSoilFixture && experimental ? 'experimental-dead-bush-soil = true\n' : '') +
      (farmlandWaterFixture ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=0]"\nexperimental-farmland-tilling = true\n' : '') +
      (farmlandWaterFixture && experimental ? 'experimental-farmland-water-edits = true\n' : '') +
      (seagrassFixture || seaPickleWetFixture || wetCopperDecorationFixture || wetLanternFixture || wetStandingSignFixture || wetLadderFixture || wetAmethystFixture || wetCopperTrapdoorFixture || wetIronTrapdoorFixture || woodTrapdoorFixture || coralDecayFixture ? `flat-layers = "minecraft:bedrock,minecraft:dirt,minecraft:${seagrassSandFixture ? 'sand' : 'dirt'},${seagrassFertilizeFixture ? '2*' : ''}minecraft:water[level=0]"\n` : '') +
      (tallSeagrassFloorFixture ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:tall_seagrass[half=lower],minecraft:tall_seagrass[half=upper]"\n' : '') +
      (tallSeagrassFloorFixture && experimental ? 'experimental-seagrass-support = true\n' : '') +
      (seagrassFertilizeFixture ? 'experimental-seagrass-support = true\n' : '') +
      (seagrassFertilizeFixture && experimental ? 'experimental-crop-fertilization = true\n' : '') +
      (seagrassFixture && !seagrassFertilizeFixture && experimental ? 'experimental-seagrass-support = true\n' : '') +
      (seaPickleWetFixture && experimental ? 'experimental-wet-sea-pickle-support = true\n' : '') +
      (wetLanternFixture && experimental ? 'experimental-wet-lantern-support = true\n' : '') +
      (wetStandingSignFixture && experimental ? 'experimental-wet-standing-sign-support = true\n' : '') +
      (wetIronTrapdoorFixture && experimental ? 'experimental-direct-wet-iron-trapdoors = true\n' : '') +
      (wetLadderFixture && experimental ? 'experimental-wet-ladder-support = true\n' : '') +
      ((scaffoldPillarFixture && experimental) || scaffoldCantileverFixture || scaffoldGroundingFixture ? 'experimental-scaffolding-stone-pillar = true\n' : '') +
      ((scaffoldCantileverFixture && experimental) || scaffoldGroundingFixture ? 'experimental-scaffolding-stone-cantilever = true\n' : '') +
      (scaffoldGroundingFixture && experimental ? 'experimental-scaffolding-grounding = true\n' : '') +
      (coralDecayFixture && !coralFloorSupportLoss && !coralWallSupportLoss && experimental ? `experimental-dry-${coralWallFanFixture ? 'wall-' : ''}coral${coralPlantFixture ? '-plant' : coralFanFixture || coralWallFanFixture ? '-fan' : ''}-decay = true\n` : '') +
      (basaltFixture ? 'flat-layers = "minecraft:bedrock,minecraft:dirt,minecraft:soul_soil,minecraft:lava[level=3]"\n' : '') +
      (basaltFixture && experimental ? 'experimental-lava-basalt-contact = true\n' : '') +
      (lavaFixture ? `flat-layers = "minecraft:bedrock,minecraft:dirt,minecraft:lava[level=${lavaFlowing ? 3 : 0}],minecraft:water[level=0]"\n` : '') +
      (lavaWetSlabFixture ? 'flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:lava[level=0]"\nexperimental-water-bucket-slab = true\n' : '') +
      ((lavaFixture || lavaWetSlabFixture) && experimental ? 'experimental-lava-water-contact = true\n' : '') +
      (lavaFixture && experimental && lavaCobble ? 'experimental-flowing-lava-water-contact = true\n' : '') +
      ((concreteWetSlabFixture || (railBucketFixture && experimental)) ? 'experimental-water-bucket-slab = true\n' : '') +
      ((concreteFixture || concreteWetLanternFixture) ? `flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:water[level=${concreteWaterLevel}]"\n` : '') +
      ((concreteFixture || concreteWetLanternFixture || concreteWetSlabFixture || concreteWetCandleFixture) && experimental ? 'experimental-concrete-water-contact = true\n' : '') +
      (experimental || daylightDetectorFixture || candleDrainFixture || seededContainedDrain || poweredFloorBellSwitchFixture || concreteWetCandleFixture || railButtonFixture || railLeverFixture || railLineSwitchFixture || trapdoorLeverFixture || noteSwitchFixture || wetCandleFloorFixture || hopperLeverFixture || hopperButtonFixture || diodeFloorFixture || poweredLeverSupportFixture || poweredButtonSupportFixture || wetIronTrapdoorFixture || woodTrapdoorFixture || gatePowerFixture || pathCoverFixture || ironDoorPowerFixture || woodenDoorPowerFixture || soulBubbleFixture || noteTorchFixture || noteRepeaterFixture || emptyPistonFixture || pistonPushFixture ? 'experimental-block-use = true\n' : '') +
      ((daylightLampFixture || ((poweredFloorBellFixture || poweredCeilingBellFixture || poweredWallBellFixture) && experimental) || liveBulbWaxFixture || railPowerFixture || diodeFloorFixture || hopperLockFixture || wetIronTrapdoorFixture || (notePowerFixture && (experimental || !noteSwitchFixture)) || (trapdoorPowerFixture && (experimental || !trapdoorLeverFixture)) || woodTrapdoorFixture || gatePowerFixture || ironDoorPowerFixture || woodenDoorPowerFixture || noteTorchFixture || noteRepeaterFixture || emptyPistonFixture || pistonPushFixture) ? 'experimental-direct-redstone = true\n' : '') +
      (gatePowerFixture && experimental ? 'experimental-direct-fence-gates = true\n' : '') +
      (hopperLockFixture && experimental ? 'experimental-direct-hopper-lock = true\n' : '') +
      (railPowerFixture && experimental ? 'experimental-direct-powered-rails = true\n' : '') +
      (poweredLeverSupportFixture && experimental ? 'experimental-powered-lever-support = true\n' : '') +
      (poweredButtonSupportFixture && experimental ? 'experimental-powered-button-support = true\n' : '') +
      (woodTrapdoorFixture && experimental ? 'experimental-direct-wooden-trapdoors = true\n' : '') +
      (gateTorchFixture || pistonTorchFixture || noteTorchFixture || noteRepeaterFixture || gateRepeaterFixture || diodeFloorFixture || pistonRepeaterFixture || woodTrapdoorRepeaterFixture || doorRepeaterFixture ? 'experimental-flat-wire = true\n' : '') +
      ((gateTorchFixture || pistonTorchFixture || (noteTorchFixture && experimental)) ? 'experimental-redstone-torches = true\n' : '') +
      ((noteRepeaterFixture && experimental) || gateRepeaterFixture || diodeFloorFixture || pistonRepeaterFixture || woodTrapdoorRepeaterFixture || doorRepeaterFixture ? 'experimental-repeaters = true\n' : '') +
      (diodeFloorFixture ? 'experimental-comparators = true\n' : '') +
      ((pistonPlateFixture || pistonWeightedPlateFixture) ? 'experimental-pressure-plates = true\n' : '') +
      (pistonWeightedPlateFixture ? 'experimental-weighted-plates = true\n' : '') +
      ((emptyPistonFixture && experimental) || pistonPushFixture || verticalPistonFixture ? 'experimental-empty-pistons = true\n' : '') +
      (verticalPistonFixture && experimental ? 'experimental-vertical-empty-pistons = true\n' : '') +
      (pistonPushFixture && experimental ? 'experimental-piston-single-push = true\n' : '') +
      (cakeHeldFixture ? 'experimental-ground-items = true\n' : '') +
      (daylightDetectorFixture && (experimental || daylightLampFixture) ? 'experimental-daylight-detector-use = true\n' : '') +
      (periodicDaylightFixture && (experimental || daylightLampFixture) ? 'experimental-daylight-detector-periodic = true\n' : '') +
      (daylightLampFixture && experimental ? 'experimental-daylight-detector-lamps = true\n' : '') +
      (cakeFixture ? 'experimental-vitals = true\nexperimental-food = true\n' : ''))
  }
  const proc = spawn(binary, [], {
    cwd, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, RUST_LOG: 'info', NO_COLOR: '1' }
  })
  const server = { proc, lines: [], ready: false, port: undefined, done: false, error: undefined }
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
  return state?.error ?? server.error ?? (server.done ? new Error('Block-use fixture unexpectedly stopped') : undefined)
}

function enter (server, profile) {
  const { name, version } = profile
  const state = { name, version, legacy: version === '1.16.5', positions: 0, messages: [], fence: 0, sequence: 0 }
  const bot = state.bot = mineflayer.createBot({
    host: '127.0.0.1', port: server.port, version, username: name, auth: 'offline',
    logErrors: false, hideErrors: true, physicsEnabled: false
  })
  clients.add(bot)
  bot.once('end', reason => {
    clients.delete(bot)
    state.error ??= new Error(`${name} ${reason ?? 'disconnected'}`)
  })
  bot.on('error', error => { state.error = error })
  bot.on('kicked', reason => { state.error = new Error(`Kicked ${name}: ${JSON.stringify(reason)}`) })
  if (spongeDryingFixture) bot._client.once('login', p => {
    state.joinDimension = p.worldState?.name ?? p.worldName
  })
  bot._client.on('position', p => {
    state.positions++
    state.position = [p.x, p.y, p.z]
  })
  bot.on('messagestr', text => state.messages.push(text))
  return state
}

function positionPacket (state, at, onGround) {
  const [x, y, z] = at
  state.bot.entity.position.set(x, y, z)
  state.bot.entity.onGround = onGround
  const flags = state.legacy ? { onGround } : { flags: { onGround, hasHorizontalCollision: false } }
  state.bot._client.write('position', { x, y, z, ...flags })
}

const equal = (a, b) => a?.length === b.length && b.every((value, i) => value === a[i])

async function check (server, actor, viewer, enabled) {
  const x = (wetAmethystBoundary ? 1.5 : 5.5) + Number(actor.name.at(-1)) * 160
  const netherDrying = spongeDryingFixture && !spongeDryingOverworld
  const floorY = netherDrying ? 64 : netherVineBoundedFixture ? 10 : (wetRailFloorFixture || seededContainedDrain || netherVineTripleFixture) ? 5 : 4
  const anchor = [x, floorY, 5.5]
  const wait = (ready, message) => until(ready, actor.version + ': ' + message,
    () => problem(server, actor) ?? problem(server, viewer))
  const sendFence = async (state = actor) => {
    const marker = `mcblockuse_${state.name}_${++state.fence}`
    state.bot.chat('/me ' + marker)
    await wait(() => state.messages.some(m => m.includes(marker)), 'server never processed packet fence')
    await sleep(120)
  }
  const teleport = async (state, at) => {
    await wait(() => state.bot.entity && state.positions, 'client did not join')
    const previous = state.positions
    state.bot.chat('/tp ' + at.join(' '))
    await wait(() => state.positions > previous && equal(state.position, at), state.name + ': missing fixture teleport')
    const [x, y, z] = at
    await wait(() => state.bot.blockAt(new Vec3(Math.floor(x), y - (powderSnowyGroundFixture ? 2 : 1), Math.floor(z)))?.name === (powderSnowyGroundFixture ? 'dirt' : netherDrying ? 'netherrack' : (basaltFixture || lavaWetSlabFixture) ? 'lava' : slabDrainFixture ? drainSlabName : lilyFrostFixture ? 'frosted_ice'  : (wetRailFloorFixture || seededContainedDrain) ? 'water': tallSeagrassFloorFixture ? 'tall_seagrass' : (netherVineReformFixture || netherVineChainFixture) ? 'twisting_vines' : concreteFixture || concreteWetLanternFixture || lavaFixture || seagrassFixture || seaPickleWetFixture || wetCopperDecorationFixture || wetLanternFixture || wetStandingSignFixture || wetLadderFixture || wetAmethystFixture || wetCopperTrapdoorFixture || wetIronTrapdoorFixture || woodTrapdoorFixture || coralDecayFixture || farmlandWaterFixture || spongeFixture || lilyFixture || campfireWetFixture || soulBubbleFixture ? 'water' : 'grass_block'),
      state.name + ': flat terrain not loaded')
    positionPacket(state, at, true)
    await sendFence(state)
  }
  await Promise.all([teleport(actor, anchor), teleport(viewer, [x + 3, floorY, 9.5])])
  const at = (dx, dz) => new Vec3(Math.floor(x) + dx, floorY, 5 + dz)
  const door = at(0, 2)
  const doorTop = door.offset(0, 1, 0)
  const trapdoor = at(2, 0)
  const lever = at(0, -2)
  const iron = at(-2, 0)
  const ironTop = iron.offset(0, 1, 0)
  const Item = prismarineItem(actor.bot.registry)
  const states = [actor, viewer]
  const select = slotId => actor.bot._client.write('held_item_slot', { slotId })
  const use = (location, direction, cursor = [0.5, 0.5, 0.5]) => actor.bot._client.write('block_place', {
    hand: 0, location, direction, cursorX: cursor[0], cursorY: cursor[1], cursorZ: cursor[2],
    insideBlock: false, worldBorderHit: false, sequence: ++actor.sequence
  })
  const block = (state, position) => state.bot.blockAt(position)
  const property = (state, position, key) => {
    const v = block(state, position)?.getProperties()?.[key]
    return v === undefined ? undefined : String(v)
  }
  const both = predicate => states.every(predicate)
  const place = async (name, hotbar, position, upper = null) => {
    const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 36 + hotbar, item: Item.toNotch(item) })
    select(hotbar)
    use(position.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => both(state => block(state, position)?.name === name &&
      (!upper || (block(state, upper)?.name === name &&
        property(state, position, 'half') === 'lower' && property(state, upper, 'half') === 'upper'))),
    name + ' placement was not replicated to both clients')
  }
  if (daylightDetectorFixture) {
    const sensor = at(0, 2)
    const cap = sensor.offset(0, 2, 0)
    const lamp = sensor.offset(1, 0, 0)
    const clock = []
    const asLong = value => Array.isArray(value)
      ? Number(BigInt.asIntN(64, (BigInt(value[0]) << 32n) | BigInt(value[1] >>> 0)))
      : Number(value)
    actor.bot._client.on('update_time', packet => {
      const raw = asLong(packet.time)
      clock.push({ age: asLong(packet.age), phase: Math.abs(raw), advancing: actor.legacy ? raw >= 0 : packet.tickDayTime })
    })
    const rule = actor.version === '1.21.11' ? 'minecraft:advance_time' : 'doDaylightCycle'
    actor.bot.chat(`/gamerule ${rule} false`)
    await wait(() => actor.messages.some(m => m.includes('Time advancement: false')), 'clock did not freeze')
    actor.bot.chat('/time set noon')
    await wait(() => clock.some(sample => sample.phase === 6000 && sample.advancing === false),
      'missing authoritative frozen noon time packet')

    await place('daylight_detector', 0, sensor)
    await place('redstone_lamp', 1, lamp)
    const lampUnchanged = () => both(state => block(state, lamp)?.name === 'redstone_lamp' &&
      property(state, lamp, 'lit') === 'false')
    if (daylightLampFixture) {
      assert.equal(sensor.x >> 4, lamp.x >> 4)
      assert.equal(sensor.z >> 4, lamp.z >> 4)
      const sensorPower = value => both(state => property(state, sensor, 'power') === String(value))
      const lampLit = () => both(state => property(state, lamp, 'lit') === 'true')
      const timeline = new Map(states.map(state => [state, []]))
      for (const state of states) {
        state.bot.on('blockUpdate', (_prev, next) => {
          if (!next) return
          if (next.position.equals(sensor) && next.name === 'daylight_detector') {
            timeline.get(state).push('source:' + next.getProperties().power)
          } else if (next.position.equals(lamp) && next.name === 'redstone_lamp') {
            timeline.get(state).push('lamp:' + next.getProperties().lit)
          }
        })
      }
      const setPhase = async (label, phase, power) => {
        const firstClock = clock.length
        actor.bot.chat('/time set ' + label)
        await wait(() => clock.slice(firstClock).some(sample => sample.phase === phase && !sample.advancing),
          'missing frozen ' + label + ' clock sample')
        await wait(() => sensorPower(power), 'detector did not publish ' + label + ' power')
      }
      const waitTwoPeriods = async () => {
        const start = clock.at(-1)?.age
        assert.ok(Number.isSafeInteger(start))
        await wait(() => clock.at(-1)?.age >= start + 40, 'missing two authoritative world-age periods')
      }
      await wait(() => sensorPower(15), 'clear-sky tracked detector did not publish noon power')
      if (enabled) await wait(lampLit, 'daylight did not light adjacent lamp')
      else assert.ok(lampUnchanged(), 'daylight lamp option leaked into the default lane')
      for (const events of timeline.values()) events.length = 0

      await setPhase('midnight', 18000, 0)
      if (enabled) {
        await wait(lampUnchanged, 'daylight-only lamp did not release')
        for (const events of timeline.values()) {
          assert.deepEqual(events.filter(e => e === 'source:0' || e === 'lamp:false'),
            ['source:0', 'lamp:false'], 'fall packet must follow the detector zero packet exactly once')
        }
      } else {
        await waitTwoPeriods()
        for (const events of timeline.values()) assert.ok(!events.includes('lamp:true'), 'default lane powered lamp')
      }

      // An ordinary source works with either setting and keeps the receiver
      // lit through a subsequent independently observed daylight fall.
      const ordinary = lamp.offset(1, 0, 0)
      await place('redstone_block', 2, ordinary)
      await wait(lampLit, 'ordinary redstone did not light the lamp')
      await setPhase('noon', 6000, 15)
      for (const events of timeline.values()) events.length = 0
      await setPhase('midnight', 18000, 0)
      await waitTwoPeriods()
      assert.ok(lampLit(), 'ordinary power did not hold after daylight zero')
      for (const events of timeline.values()) assert.ok(!events.includes('lamp:false'), 'ordinary source allowed a spurious off packet')
      actor.bot._client.write('block_dig', { status: 0, location: ordinary, face: 2, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, ordinary)?.name === 'air'), 'ordinary source did not remove')
      await wait(lampUnchanged, 'lamp did not release after ordinary source removed')
      console.log(`PASS ${actor.version}: daylight lamp wire ${enabled ? 'opt-in' : 'default-off'} and ordinary overlap.`)
      return
    }
    await actor.bot.creative.setInventorySlot(44, new Item(actor.bot.registry.itemsByName.paper.id, 2))
    select(8)
    await wait(() => actor.bot.inventory.slots[44]?.count === 2, 'missing controlled paper hand')
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival')
    await sendFence()
    const exact = (inverted, power) => both(state =>
      block(state, sensor)?.name === 'daylight_detector' &&
      property(state, sensor, 'inverted') === String(inverted) &&
      property(state, sensor, 'power') === String(power)
    )
    const tap = (hand = 0, sequence = ++actor.sequence) => actor.bot._client.write('block_place', {
      hand, location: sensor, direction: 2, cursorX: 0.5, cursorY: 0.25, cursorZ: 0,
      insideBlock: false, worldBorderHit: false, sequence
    })
    if (periodicDaylightFixture && enabled) {
      // The confirmed placement enrolled the loaded holder without a click.
      await wait(() => exact(false, 15), 'confirmed placement did not sample the periodic noon phase')
      tap()
      await wait(() => exact(true, 0), 'manual inversion did not retain the periodic registration')
      actor.bot.chat('/time set midnight')
      await wait(() => clock.some(sample => sample.phase === 18000 && sample.advancing === false),
        'missing frozen midnight control')
      await wait(() => exact(true, 11), 'periodic midnight phase did not update existing inverted mode')
      actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} glass`)
      await wait(() => both(state => block(state, cap)?.name === 'glass'), 'missing transparent roof')
      const when = clock.at(-1).age
      assert.ok(Number.isSafeInteger(when))
      actor.bot.chat('/time set noon')
      await wait(() => clock.at(-1)?.phase === 6000 && clock.at(-1).age >= when + 40,
        'expected two world-age periods with the roof present')
      assert.ok(exact(true, 11), 'covered registered detector changed under the roof')
      actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} air`)
      await wait(() => exact(true, 0), 'removing the roof did not resume periodic sampling')
      // The plain-block command deliberately refuses replacing a non-default
      // inverted detector; use the ordinary creative break path.
      actor.bot.chat('/gamemode creative')
      await wait(() => actor.bot.game.gameMode === 'creative', 'could not enter Creative to remove sensor')
      actor.bot._client.write('block_dig', { status: 0, location: sensor, face: 2, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, sensor)?.name === 'air'), 'detector did not remove')
      const removed = clock.at(-1).age
      actor.bot.chat('/time set midnight')
      await wait(() => clock.at(-1)?.phase === 18000 && clock.at(-1).age >= removed + 40,
        'expected two world-age periods after detector removal')
      assert.ok(both(state => block(state, sensor)?.name === 'air'), 'stale work restored a removed detector')
      assert.ok(lampUnchanged(), 'periodic sampling must not power adjacent lamps')
      assert.equal(actor.bot.inventory.slots[44]?.count, 2)
      console.log(`PASS ${actor.version}: confirmed detector updates by world age; roof pauses and removal discards.`)
      return
    }
    assert.ok(exact(false, 0), 'placement must not sample daylight')
    tap(1)
    await sendFence()
    assert.ok(exact(false, 0), 'off-hand tap must not sample or toggle')
    const sequence = ++actor.sequence
    tap(0, sequence)
    if (!enabled) {
      await sendFence()
      assert.ok(exact(false, 0), 'ordinary block-use opt-in alone enabled the detector')
      assert.equal(actor.bot.inventory.slots[44]?.count, 2)
      console.log(`PASS ${actor.version}: daylight detector remains off without its dedicated opt-in.`)
      return
    }
    await wait(() => exact(true, 0), 'noon inversion was not replicated with exact power zero')
    if (!actor.legacy) {
      tap(0, sequence)
      await sendFence()
      assert.ok(exact(true, 0), 'a duplicate modern sequence toggled the exact detector')
    }
    tap()
    await wait(() => exact(false, 15), 'clear noon normal mode did not sample exact power 15')
    actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} glass`)
    await wait(() => both(state => block(state, cap)?.name === 'glass'), 'missing transparent roof')
    tap()
    await sendFence()
    assert.ok(exact(false, 15), 'even the transparent roof must refuse the strict open-sky click')
    actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} air`)
    await wait(() => both(state => block(state, cap)?.name === 'air'), 'roof did not disappear')
    tap()
    await wait(() => exact(true, 0), 'opening the roof did not restore the immediate exact sample')
    assert.equal(actor.bot.inventory.slots[44]?.count, 2, 'click spent or rewrote held paper')
    assert.ok(clock.at(-1)?.phase === 6000 && clock.at(-1)?.advancing === false)
    assert.ok(lampUnchanged(), 'click-only sample must not publish lamp power')

    // These profiles run in isolation from one another's global clock
    // mutations. Before the new click, the old sampled state is unchanged.
    actor.bot.chat('/time set midnight')
    await wait(() => clock.some(sample => sample.phase === 18000 && sample.advancing === false),
      'missing authoritative frozen midnight time packet')
    await sendFence()
    assert.ok(exact(true, 0), 'clock change must not periodically refresh the old detector sample')
    tap()
    await wait(() => exact(false, 0), 'midnight normal mode did not sample exact zero')
    tap()
    await wait(() => exact(true, 11), 'midnight inversion did not sample exact strength 11')
    assert.ok(lampUnchanged(), 'midnight sample must not power an adjacent lamp')
    assert.equal(actor.bot.inventory.slots[44]?.count, 2)

    console.log(`PASS ${actor.version}: main-hand open-sky detector sampled frozen noon/midnight; roof/offhand/replay refused, lamp and hand intact.`)
    return
  }
  if (multipartCollision) {
    // Genuine second client occupies only the upper door cube. The lower
    // floor is clear, and Survival placement may not consume the held item
    // until every solid half can be committed.
    await actor.bot.creative.setInventorySlot(36, new Item(actor.bot.registry.itemsByName.oak_door.id, 2))
    select(0)
    await sendFence()
    assert.equal(actor.bot.inventory.slots[36]?.count, 2, 'two fixture doors not staged')
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'actor did not switch to Survival')
    positionPacket(viewer, [doorTop.x + 0.5, doorTop.y, doorTop.z + 0.5], false)
    await sendFence(viewer)
    const doorFloor = door.offset(0, -1, 0)
    const clickDoor = () => use(doorFloor, 1, [0.5, 1, 0.5])
    const corrections = []
    actor.bot._client.on('block_change', packet => {
      if (packet.location.x === doorTop.x && packet.location.y === doorTop.y &&
          packet.location.z === doorTop.z) corrections.push(packet)
    })
    clickDoor()
    await sendFence()
    assert.ok(both(state => block(state, door)?.name === 'air' && block(state, doorTop)?.name === 'air'),
      'upper-half collision allowed partial placement or a complete door inside the viewer')
    assert.equal(actor.bot.inventory.slots[36]?.count, 2, 'blocked placement spent a door')
    assert.ok(corrections.length > 0, 'server did not correct predicted upper half')
    positionPacket(viewer, [x + 3, floorY, 9.5], true)
    await sendFence(viewer)
    const placeAfterClear = async position => {
      use(position.offset(0, -1, 0), 1, [0.5, 1, 0.5])
      await wait(() => both(state => block(state, position)?.name === 'oak_door' &&
        block(state, position.offset(0, 1, 0))?.name === 'oak_door' &&
        property(state, position.offset(0, 1, 0), 'half') === 'upper'),
      'clear placement must commit both halves')
    }
    await placeAfterClear(door)
    await placeAfterClear(at(1, 2))
    // Raw packets do not run the client's local placement prediction; the
    // authoritative third attempt proves that the two commits used both items.
    const emptyHandTarget = at(-1, 2)
    use(emptyHandTarget.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await sendFence()
    assert.ok(both(state => block(state, emptyHandTarget)?.name === 'air' &&
      block(state, emptyHandTarget.offset(0, 1, 0))?.name === 'air'),
    'third placement was possible with an exhausted door stack')
    console.log(`PASS ${actor.version}: an occupied upper door cell vetoes both halves and debit, then the ordinary Survival placement succeeds.`)
    return
  }
  if (tallFlowerFertilizer) {
    const flower = at(0, 2)
    const upper = flower.offset(0, 1, 0)
    const intact = () => both(state => block(state, flower)?.name === 'sunflower' &&
      block(state, upper)?.name === 'sunflower' &&
      property(state, flower, 'half') === 'lower' && property(state, upper, 'half') === 'upper')
    const drops = []
    const stacks = new Map()
    actor.bot._client.on('spawn_entity', p => {
      if (p.type === actor.bot.registry.entitiesByName.item.id) drops.push(p)
    })
    actor.bot._client.on('entity_metadata', packet => {
      const item = packet.metadata.find(entry => entry.key === (actor.legacy ? 7 : 8))?.value
      if (item?.itemId !== undefined) stacks.set(packet.entityId, item)
    })
    const inventory = name => actor.bot.inventory.items().filter(item => item.name === name)
      .reduce((n, item) => n + item.count, 0)
    await place('sunflower', 0, flower, upper)
    actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(null) })
    actor.bot._client.write('set_creative_slot', { slot: 44,
      item: Item.toNotch(new Item(actor.bot.registry.itemsByName.bone_meal.id, 1)) })
    select(8)
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival')
    const useFace = (target, sequence = ++actor.sequence) => actor.bot._client.write('block_place', {
      hand: 0, location: target, direction: 2, cursorX: 0.5, cursorY: 0.5, cursorZ: 0,
      insideBlock: false, worldBorderHit: false, sequence
    })
    useFace(flower)
    await sendFence()
    assert.ok(intact() && drops.length === 0 && inventory('bone_meal') === 1,
      'unattested fertilizer changed plant or inventory')
    select(0)
    actor.bot.chat('/morecore test-item bone_meal 2')
    const source = () => drops.find(p => p.x === x + 2 && p.z === 5.5)
    await wait(source, 'attested bone meal was not spawned')
    positionPacket(actor, [x + 2, floorY, 5.5], true)
    await wait(() => actor.bot.inventory.slots[36]?.name === 'bone_meal' &&
      actor.bot.inventory.slots[36]?.count === 2, 'could not pick up two attested bone meal')
    positionPacket(actor, anchor, true)
    await sendFence()
    useFace(upper)
    await sendFence()
    assert.ok(intact() && inventory('bone_meal') === 3 && inventory('sunflower') === 0,
      'upper half is outside the bounded Survival use')
    const expectedDrop = () => drops.find(p => p.x === flower.x + 0.5 && p.z === flower.z + 0.5 &&
      stacks.get(p.entityId)?.itemId === actor.bot.registry.itemsByName.sunflower.id)
    useFace(flower)
    if (!enabled) {
      await sendFence()
      assert.ok(intact() && inventory('bone_meal') === 3 && !expectedDrop(),
        'tall-flower fertilizer did not default off')
      console.log(`PASS ${actor.version}: tall-flower fertilization is disabled without its own opt-in.`)
      return
    }
    await wait(() => expectedDrop() && actor.bot.inventory.slots[36]?.count === 1,
      'trusted lower sunflower did not make one new flower for one bone meal')
    assert.ok(intact())
    const drop = expectedDrop()
    assert.equal(stacks.get(drop.entityId).itemCount, 1)
    if (!actor.legacy) {
      useFace(flower, actor.sequence)
      await sendFence()
      assert.equal(actor.bot.inventory.slots[36]?.count, 1, 'stale use consumed bone meal')
    }
    positionPacket(actor, [flower.x + 0.5, floorY, flower.z + 0.5], true)
    await wait(() => inventory('sunflower') === 1, 'copied flower did not enter inventory')
    await sendFence()
    assert.equal(inventory('sunflower'), 1)
    assert.ok(intact(), 'fertilization altered the original two tall-flower halves')
    console.log(`PASS ${actor.version}: tall sunflower remains intact and one trusted bone meal yields one exact new flower.`)
    return
  }
  if (redstoneOreStepFixture) {
    const positions = [at(0, 2), at(2, 0)]
    const oreNames = ['redstone_ore']
    if (actor.bot.registry.itemsByName.deepslate_redstone_ore) oreNames.push('deepslate_redstone_ore')
    const sneak = value => {
      if (actor.legacy) {
        actor.bot._client.write('entity_action', {
          entityId: actor.bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
      } else {
        actor.bot._client.write('player_input', { inputs: { shift: value } })
      }
    }
    for (const [index, name] of oreNames.entries()) {
      const ore = positions[index]
      const contact = [ore.x + 0.5, ore.y + 1, ore.z + 0.5]
      const lit = value => both(state => block(state, ore)?.name === name &&
        property(state, ore, 'lit') === String(value))
      await place(name, index, ore)
      assert.ok(lit(false))
      positionPacket(actor, contact, false)
      await sendFence()
      assert.ok(lit(false), 'airborne position lit ore')
      positionPacket(actor, anchor, true)
      sneak(true)
      positionPacket(actor, contact, true)
      await sendFence()
      assert.ok(lit(false), 'sneaking step lit ore')
      positionPacket(actor, anchor, true)
      sneak(false)
      positionPacket(actor, [ore.x + 0.1, contact[1], contact[2]], true)
      await sendFence()
      assert.ok(lit(false), 'unproven off-centre contact lit ore')
      positionPacket(actor, contact, true)
      if (enabled) await wait(() => lit(true), `grounded non-sneaking movement did not light ${name}`)
      await sendFence()
      assert.ok(lit(enabled), 'ore step option or exact family state was not honoured')
      positionPacket(actor, anchor, true)
      await sendFence()
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'actual grounded centre steps light ore; flight, sneaking and off-centre controls stay unlit' : 'ore steps remain disabled'}.`)
    return
  }
  if (redstoneOreTouchFixture) {
    const floor = at(0, 2)
    const ore = floor.offset(0, 1, 0)
    const blockerBase = floor.offset(0, 0, -1)
    const blocker = blockerBase.offset(0, 1, 0)
    const oreNames = ['redstone_ore']
    if (actor.bot.registry.itemsByName.deepslate_redstone_ore) oreNames.push('deepslate_redstone_ore')
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'ore fixture block did not break')
    }
    const click = () => use(ore, 2, [0.5, 0.5, 0])
    const breakEvents = []
    viewer.bot._client.on('world_event', event => {
      const { location, effectId } = event
      if (effectId === 2001 && location.x === ore.x && location.y === ore.y && location.z === ore.z) {
        breakEvents.push(event)
      }
    })
    await place('stone', 0, floor)
    await place('stone', 1, blockerBase)
    for (const name of oreNames) {
      const before = breakEvents.length
      await place(name, 2, ore)
      const lit = value => have(ore, name) && both(state => property(state, ore, 'lit') === String(value))
      assert.ok(lit(false), 'ordinary ore placement should begin unlit')
      await place('stone', 1, blocker)
      select(4)
      click()
      await sendFence()
      assert.ok(lit(false), 'obstructed empty-hand touch lit ore')
      await mine(blocker)
      actor.bot._client.write('set_creative_slot', {
        slot: 39, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.stick.id, 1))
      })
      select(3)
      click()
      await sendFence()
      assert.ok(lit(false), 'occupied hand mutated the restricted touch fixture')
      if (redstoneOreSurvivalTouchFixture) {
        actor.bot.chat('/gamemode survival')
        await wait(() => actor.bot.game.gameMode === 'survival', 'ore touch actor did not enter Survival')
        click()
        await sendFence()
        assert.ok(lit(false), 'occupied Survival hand lit the ore')
        console.log(`CONTROL ${actor.version}: actual dark ${name} with clear reach and empty-hand Survival click next.`)
      }
      select(4)
      click()
      if (enabled) await wait(() => lit(true), `visible empty-hand touch did not light ${name}`)
      click()
      await sendFence()
      assert.ok(lit(enabled), 'repeated touch was not idempotent or ignored default off')
      assert.equal(breakEvents.length, before, 'a light-only touch emitted block-break feedback')
      if (redstoneOreSurvivalTouchFixture) {
        actor.bot.chat('/gamemode creative')
        await wait(() => actor.bot.game.gameMode === 'creative', 'ore touch actor did not return to Creative')
      }
      await mine(ore)
      await wait(() => breakEvents.length === before + 1, 'real ore mining did not emit exactly one break effect')
    }
    console.log(`PASS ${actor.version}: ore touch ${enabled ? 'lights without break feedback' : 'remains disabled'}; actual mining still emits one break effect.`)
    return
  }
  if (setblockTorchFixture) {
    const support = at(0, 2)
    const west = support.offset(-1, 0, 0)
    const east = support.offset(1, 0, 0)
    const separateSupport = at(0, -2)
    const separateTorch = separateSupport.offset(1, 0, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const attach = async (itemName, expected, base, face, pos) => {
      const item = new Item(actor.bot.registry.itemsByName[itemName].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(item) })
      select(1)
      use(base, face, [face === 5 ? 1 : 0, 0.5, 0.5])
      await wait(() => have(pos, expected) && both(state => property(state, pos, 'facing') ===
        (face === 5 ? 'east' : 'west')), 'native side torch placement was not replicated')
    }
    const replace = async (blockName) => {
      actor.bot.chat(`/setblock ${support.x} ${support.y} ${support.z} ${blockName}`)
      await wait(() => have(support, blockName), 'plain command backing was not changed')
      await sendFence()
    }
    await place('stone', 0, support)
    await place('stone', 0, separateSupport)
    await attach('torch', 'wall_torch', support, 4, west)
    await attach('soul_torch', 'soul_wall_torch', support, 5, east)
    await attach('torch', 'wall_torch', separateSupport, 5, separateTorch)
    await replace('dirt')
    assert.ok(have(west, 'wall_torch') && have(east, 'soul_wall_torch'), 'solid backing replacement removed torches')
    await replace(setblockTorchGlass ? 'glass' : 'air')
    await wait(() => have(west, enabled ? 'air' : 'wall_torch') &&
      have(east, enabled ? 'air' : 'soul_wall_torch'), 'plain backing removal did not detach both exact torches')
    assert.ok(have(separateTorch, 'wall_torch'), 'ordinary torch on another backing was incorrectly removed')
    if (setblockTorchGlass) {
      console.log(`PASS ${actor.version}: glass replacement honors side torch option ${enabled}.`)
      return
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'plain command detaches exact side torches from erased dirt only' : 'dirt-backed torches remain with command update disabled'}.`)
    return
  }
  if (soulFireSideFixture) {
    const floor = at(0, 2)
    const ordinary = at(0, -2)
    const fire = floor.offset(0, 1, 0)
    const normalFire = ordinary.offset(0, 1, 0)
    const west = pos => pos.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'side soul-fire fixture block did not break')
    }
    const holder = async p => {
      await place('stone', 0, west(p))
      await place('stone', 0, west(p.offset(0, 1, 0)))
    }
    await place('soul_soil', 0, floor)
    await place('stone', 0, ordinary)
    await holder(floor)
    await holder(ordinary)
    await place('stone', 0, fire)
    const tool = new Item(actor.bot.registry.itemsByName.flint_and_steel.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(tool) })
    select(1)
    use(west(fire), 5, [1, 0.5, 0.5])
    use(west(normalFire), 5, [1, 0.5, 0.5])
    await sendFence()
    assert.ok(have(fire, 'stone') && have(normalFire, 'air'), 'side use overwrote valid occupied or non-soul target')
    await mine(fire)
    use(west(fire), 5, [1, 0.5, 0.5])
    await wait(() => have(fire, enabled ? 'soul_fire' : 'air'), 'side click on backing did not ignite open air above soul soil')
    await sendFence()
    assert.ok(have(west(fire), 'stone') && have(floor, 'soul_soil') && have(normalFire, 'air'))
    await mine(floor)
    await wait(() => have(fire, 'air'), 'side-ignited fire did not follow its actual soul floor')
    console.log(`PASS ${actor.version}: ${enabled ? 'stone side click ignites only neighboring air over soul soil' : 'soul-fire side ignition remains disabled'}.`)
    return
  }
  if (soulFireFixture) {
    const sand = at(0, 2)
    const soil = at(0, -2)
    const normal = at(2, 0)
    const cap = sand.offset(0, 1, 0)
    const soilFire = soil.offset(0, 1, 0)
    const posMatches = (pos, name) => both(state => block(state, pos)?.name === name)
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => posMatches(pos, 'air'), 'soul-fire fixture block did not break')
    }
    await place('soul_sand', 0, sand)
    await place('soul_soil', 0, soil)
    await place('stone', 0, normal)
    await place('stone', 0, cap)
    const tool = new Item(actor.bot.registry.itemsByName.flint_and_steel.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(tool) })
    if (soulFireChargeFixture) {
      const charge = new Item(actor.bot.registry.itemsByName.fire_charge.id, 3)
      actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(charge) })
      select(2)
      use(sand, 1, [0.5, 1, 0.5])
      use(normal, 1, [0.5, 1, 0.5])
      await sendFence()
      assert.ok(posMatches(cap, 'stone') && posMatches(normal.offset(0, 1, 0), 'air'),
        'charge overwrote occupied cell or ignited ordinary stone')
    }
    select(1)
    use(sand, 1, [0.5, 1, 0.5])
    use(soil, 5, [1, 0.5, 0.5])
    use(normal, 1, [0.5, 1, 0.5])
    await sendFence()
    assert.ok(posMatches(cap, 'stone') && posMatches(soil.offset(1, 0, 0), 'air') &&
      posMatches(soilFire, 'air') && posMatches(normal.offset(0, 1, 0), 'air'),
    'occupied, side-face or ordinary substrate control produced an edit')
    await mine(cap)
    use(sand, 1, [0.5, 1, 0.5])
    if (soulFireChargeFixture) {
      await wait(() => posMatches(cap, enabled ? 'soul_fire' : 'air'), 'normal flint ignition control failed')
      select(2)
    }
    use(soil, 1, [0.5, 1, 0.5])
    await sendFence()
    if (soulFireChargeFixture) console.log(`CONTROL ${actor.version}: actual fire-charge stack used on exposed soul soil after flint/sand control.`)
    await wait(() => [cap, soilFire].every(pos => posMatches(pos, enabled ? 'soul_fire' : 'air')),
      soulFireChargeFixture ? 'fire charge did not ignite the exact exposed soul-soil top face' :
        'exact soul-sand and soul-soil top faces did not ignite')
    await mine(sand)
    await wait(() => posMatches(cap, 'air'), 'soul fire remained after its exact floor was removed')
    assert.ok(posMatches(soilFire, enabled ? 'soul_fire' : 'air'), 'fire on another base changed')
    console.log(`PASS ${actor.version}: ${enabled ? 'soul sand and soil ignite one upward cell; direct floor loss extinguishes only that cell' : 'soul-fire ignition remains disabled'}.`)
    return
  }
  if (dragonEggFixture) {
    const source = at(0, 2)
    const onlyLanding = source.offset(0, 0, -1)
    const ring = [-1, 0, 1].flatMap(dx => [-1, 0, 1]
      .filter(dz => dx !== 0 || dz !== 0).map(dz => source.offset(dx, 0, dz)))
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const oneEgg = () => states.every(state => [source, ...ring]
      .filter(pos => block(state, pos)?.name === 'dragon_egg').length === 1)
    await place('dragon_egg', 0, source)
    for (const pos of ring) {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} stone`)
      await wait(() => have(pos, 'stone'), 'egg fixture ring was not built')
    }
    const click = () => use(source, 2, [0.5, 0.5, 0])
    select(4)
    click()
    await sendFence()
    assert.ok(have(source, 'dragon_egg') && oneEgg(), 'no free landing must preserve exactly one egg')
    actor.bot._client.write('block_dig', { status: 0, location: onlyLanding, face: 1, sequence: ++actor.sequence })
    await wait(() => have(onlyLanding, 'air'), 'the sole known landing did not clear')
    const held = new Item(actor.bot.registry.itemsByName.stick.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(held) })
    select(1)
    click()
    await sendFence()
    assert.ok(have(source, 'dragon_egg') && have(onlyLanding, 'air') && oneEgg(),
      'occupied-hand control moved the egg')
    select(4)
    click()
    await sendFence()
    await wait(() => oneEgg() && have(source, enabled ? 'air' : 'dragon_egg') &&
      have(onlyLanding, enabled ? 'dragon_egg' : 'air'), 'egg did not move exactly once to the sole known landing')
    assert.ok(ring.filter(pos => !pos.equals(onlyLanding)).every(pos => have(pos, 'stone')),
      'egg teleport overwrote an occupied candidate')
    console.log(`PASS ${actor.version}: ${enabled ? 'known landing moves one exact egg with no losses or duplicates' : 'egg teleport remains disabled'}.`)
    return
  }
  if (wallBellFixture) {
    const single = at(0, 2).offset(0, 1, 0)
    const double = at(0, -2).offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const events = states.map(() => [])
    const actions = states.map(() => [])
    for (const [index, state] of states.entries()) {
      state.bot._client.on('block_action', event => {
        if ([single, double].some(pos => pos.equals(event.location))) actions[index].push(event)
      })
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') events[index].push(event)
        })
      }
    }
    const rings = n => events.every(received => received.length === n)
    const swings = n => actions.every(received => received.length === n)
    const write = async (pos, blockName) => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} ${blockName}`)
      await wait(() => have(pos, blockName), 'wall bell support edit failed')
    }
    const westOf = pos => pos.offset(-1, 0, 0)
    const east = double.offset(1, 0, 0)
    if (wallBellSlabFixture) {
      const wall = westOf(single)
      await place('stone', 0, wall.offset(0, -1, 0))
      await place('stone_slab', 0, wall)
      use(wall, 1, [0.5, 0.5, 0.5])
      await wait(() => prop(wall, 'type', 'double'), 'missing exact full wall slab')
    } else {
      await write(westOf(single), 'stone')
    }
    await write(westOf(double), 'stone')
    await write(east, 'stone')
    const attach = async (pos, mode) => {
      actor.bot._client.write('set_creative_slot', {
        slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.bell.id, 1))
      })
      select(1)
      use(westOf(pos), 5, [1, 0.5, 0.5])
      await wait(() => have(pos, 'bell') && prop(pos, 'attachment', mode) && prop(pos, 'facing', 'west'),
        'actual side bell placement was not replicated')
    }
    await attach(single, 'single_wall')
    await attach(double, 'double_wall')
    select(4)
    use(single, 2, [0.5, 0.95, 0])
    use(single, 5, [1, 0.5, 0.5])
    await write(east, 'air')
    use(double, 3, [0.5, 0.5, 1])
    await sendFence()
    assert.ok(rings(0) && swings(0), 'high, axial or missing-support wall bell rang')
    await write(east, 'stone')
    for (const [index, pos] of [single, double].entries()) {
      const face = index === 0 ? 2 : 3
      use(pos, face, [0.5, 0.5, index === 0 ? 0 : 1])
      use(pos, face, [0.5, 0.5, index === 0 ? 0 : 1])
      if (wallBellSlabFixture && index === 0) console.log(`CONTROL ${actor.version}: genuine perpendicular strike on bell attached to exact double slab.`)
      if (enabled) {
        await wait(() => rings(index + 1), 'valid non-axial low wall strike did not emit exactly one native sound')
        if (bellAnimationFixture) {
          console.log(`CONTROL ${actor.version}: genuine wall bell strike emitted one native sound.`)
          await wait(() => swings(index + 1), 'successful ring did not emit one native bell swing per client')
          for (const [listener, received] of actions.entries()) {
            const event = received[index]
            assert.ok(pos.equals(event.location), 'bell action location did not match the strike')
            assert.equal(event.byte1, 1)
            assert.equal(event.byte2, face)
            assert.equal(event.blockId, states[listener].bot.registry.blocksByName.bell.id)
          }
        }
        for (const heard of events) {
          const e = heard[index]
          assert.equal(e.x, (pos.x + 0.5) * 8)
          assert.equal(e.y, (pos.y + 0.5) * 8)
          assert.equal(e.z, (pos.z + 0.5) * 8)
          assert.equal(e.volume, 2)
          assert.equal(e.pitch, 1)
        }
      }
      await sendFence()
      await sleep(150)
      assert.ok(prop(pos, 'powered', false) && rings(enabled ? index + 1 : 0), 'wall strike duplicated sound or changed power')
      if (bellAnimationFixture) assert.ok(swings(enabled ? index + 1 : 0), 'wall strike duplicated animation')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'supported single- and double-wall bells ring only on proper low perpendicular use' : 'wall bell interaction remains disabled'}.`)
    return
  }
  if (ceilingBellFixture) {
    const bell = at(0, 2).offset(0, 1, 0)
    const ceiling = bell.offset(0, 1, 0)
    const blocker = bell.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const events = states.map(() => [])
    for (const [index, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') events[index].push(event)
        })
      }
    }
    const rings = n => events.every(received => received.length === n)
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'ceiling bell fixture support did not clear')
    }
    const chain = actor.bot.registry.itemsByName.iron_chain ? 'iron_chain' : 'chain'
    const installStone = async pos => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} stone`)
      await wait(() => have(pos, 'stone'), 'ceiling bell fixture bracket stone was not placed')
    }
    const attachChain = async (direction, anchor, axis) => {
      const item = new Item(actor.bot.registry.itemsByName[chain].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(item) })
      select(2)
      use(anchor, direction, [direction === 5 ? 1 : 0.5, direction === 0 ? 0 : 0.5, 0.5])
      await wait(() => have(ceiling, chain) && prop(ceiling, 'axis', axis), `actual chain (${axis}) was not placed`)
    }
    const slabBracket = ceiling.offset(1, 0, 0)
    const attachSlab = async half => {
      const item = new Item(actor.bot.registry.itemsByName.stone_slab.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(item) })
      select(2)
      use(slabBracket, 4, [0, half === 'bottom' ? 0.125 : 0.875, 0.5])
      await wait(() => have(ceiling, 'stone_slab') && prop(ceiling, 'type', half),
        `actual mounting slab (${half}) was not placed`)
    }
    if (ceilingChainBellFixture) {
      const bracket = ceiling.offset(0, 1, 0)
      await installStone(bracket)
      await attachChain(0, bracket, 'y')
    } else if (ceilingSlabBellFixture) {
      await installStone(slabBracket)
      await attachSlab('bottom')
    } else await installStone(ceiling)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    actor.bot._client.write('set_creative_slot', {
      slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.bell.id, 1))
    })
    select(1)
    use(ceiling, 0, [0.5, 0, 0.5])
    await wait(() => have(bell, 'bell') && prop(bell, 'attachment', 'ceiling') && prop(bell, 'facing', 'south'),
      'actual ceiling bell placement was not replicated')
    await place('stone', 0, blocker.offset(0, -1, 0))
    await place('stone', 0, blocker)
    positionPacket(actor, [bell.x - 1.5, floorY, bell.z + 0.5], true)
    select(4)
    use(bell, 4, [0, 0.5, 0.5])
    await sendFence()
    assert.ok(rings(0), 'blocked ceiling bell rang')
    await mine(blocker)
    use(bell, 4, [0, 0.95, 0.5])
    use(bell, 0, [0.5, 0, 0.5])
    await sendFence()
    assert.ok(rings(0), 'high or vertical strike rang ceiling bell')
    use(bell, 4, [0, 0.5, 0.5])
    use(bell, 4, [0, 0.5, 0.5])
    if (ceilingChainBellFixture) {
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual ceiling bell beneath vertical ${chain}; low hit sent after blocked/high/vertical negatives.`)
    }
    if (ceilingSlabBellFixture) {
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual ceiling bell beneath bottom slab; actual low hit after occluded/high/vertical negatives.`)
    }
    if (enabled) await wait(() => rings(1), 'valid off-axis low ceiling strike did not emit exactly one native sound')
    await sendFence()
    assert.ok(rings(enabled ? 1 : 0) && prop(bell, 'powered', false), 'ceiling ring changed power or duplicated sound')
    if (enabled) {
      for (const [event] of events) {
        assert.equal(event.x, (bell.x + 0.5) * 8)
        assert.equal(event.y, (bell.y + 0.5) * 8)
        assert.equal(event.z, (bell.z + 0.5) * 8)
        assert.equal(event.volume, 2)
        assert.equal(event.pitch, 1)
      }
    }
    await mine(ceiling)
    use(bell, 4, [0, 0.5, 0.5])
    await sendFence()
    assert.ok(rings(enabled ? 1 : 0), 'unsupported ceiling bell rang')
    if (ceilingChainBellFixture) {
      const bracket = ceiling.offset(-1, 0, 0)
      await installStone(bracket)
      await attachChain(5, bracket, 'x')
      select(4)
      use(bell, 4, [0, 0.5, 0.5])
      await sendFence()
      assert.ok(rings(enabled ? 1 : 0), 'horizontal chain made an invalid mounted ceiling bell ring')
    }
    if (ceilingSlabBellFixture) {
      await attachSlab('top')
      select(4)
      use(bell, 4, [0, 0.5, 0.5])
      await sendFence()
      assert.ok(rings(enabled ? 1 : 0), 'wrong slab half let an unsupported ceiling bell ring')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'visible perpendicular low ceiling bell strike sounds once; invalid and unsupported controls silent' : 'ceiling bell interaction remains disabled'}.`)
    return
  }
  if (poweredFloorBellFixture || poweredCeilingBellFixture || poweredWallBellFixture) {
    const floor = at(-2, 2)
    const bell = floor.offset(0, 1, 0)
    const north = bell.offset(0, 0, -1)
    const west = bell.offset(-1, 0, 0)
    const diagonal = north.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const powered = value => both(state => property(state, bell, 'powered') === String(value))
    const events = states.map(() => [])
    const actions = states.map(() => [])
    for (const [i, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') events[i].push(event)
        })
      }
      state.bot._client.on('block_action', event => {
        if (bell.equals(event.location)) actions[i].push(event)
      })
    }
    const rings = n => events.every(received => received.length === n) && actions.every(received => received.length === n)
    const breakAt = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'real adjacent source did not break')
    }
    for (const op of [floor, north.offset(0, -1, 0), west.offset(0, -1, 0), diagonal.offset(0, -1, 0)]) {
      await place('stone', 0, op)
    }
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    const mount = poweredWallBellFixture ? 'single_wall' : poweredCeilingBellFixture ? 'ceiling' : 'floor'
    if (poweredCeilingBellFixture) {
      const ceiling = bell.offset(0, 1, 0)
      actor.bot.chat(`/setblock ${ceiling.x} ${ceiling.y} ${ceiling.z} stone`)
      await wait(() => have(ceiling, 'stone'), 'verified stone ceiling fixture missing')
      actor.bot._client.write('set_creative_slot', { slot: 37,
        item: Item.toNotch(new Item(actor.bot.registry.itemsByName.bell.id, 1)) })
      select(1)
      use(ceiling, 0, [0.5, 0, 0.5])
      await wait(() => have(bell, 'bell'), 'real bell below the ceiling did not mount')
    } else if (poweredWallBellFixture) {
      const wall = bell.offset(0, 0, 1)
      await place('stone', 0, wall.offset(0, -1, 0))
      await place('stone', 0, wall)
      actor.bot._client.write('set_creative_slot', { slot: 37,
        item: Item.toNotch(new Item(actor.bot.registry.itemsByName.bell.id, 1)) })
      select(1)
      use(wall, 2, [0.5, 0.5, 0])
      await wait(() => have(bell, 'bell'), 'real bell on the south wall did not mount')
    } else await place('bell', 1, bell)
    assert.ok(powered(false) && both(state => property(state, bell, 'attachment') === mount &&
      property(state, bell, 'facing') === 'south'), `actual unpowered south-facing ${mount} bell missing`)
    if (poweredFloorBellSwitchFixture) {
      await place('oak_button', 2, north)
      await place('lever', 3, west)
      const active = (p, value) => both(state => property(state, p, 'powered') === String(value))
      assert.ok(active(north, false) && active(west, false) && powered(false) && rings(0),
        'native button and lever must start unpowered')
      const toggle = p => { select(4); use(p, 1, [0.5, 1, 0.5]) }
      toggle(north)
      await wait(() => active(north, true), 'actual attached floor button did not press')
      console.log(`CONTROL ${actor.version}: actual adjacent oak button pressed beside the floor bell (flag ${enabled}).`)
      await wait(() => powered(enabled) && rings(enabled ? 1 : 0), 'timed button did not deliver the expected floor bell edge')
      await wait(() => active(north, false) && powered(false), 'timer failed to release floor bell')
      assert.ok(rings(enabled ? 1 : 0), 'timer release rang again')
      toggle(west)
      await wait(() => active(west, true) && powered(enabled) && rings(enabled ? 2 : 0), 'lever rising edge did not ring')
      toggle(north)
      await wait(() => active(north, true), 'second button press did not begin')
      toggle(west)
      await wait(() => active(west, false) && active(north, true) && powered(enabled),
        'lever-to-button handoff interrupted the bell latch')
      assert.ok(rings(enabled ? 2 : 0), 'handoff rang without a new rising edge')
      await wait(() => active(north, false) && powered(false), 'final button release retained power')
      await sendFence()
      assert.ok(rings(enabled ? 2 : 0), 'falling edge produced an extra bell packet')
      for (const events of actions) assert.ok(events.every(event => event.byte1 === 1 && event.byte2 === 3),
        'switch-powered bell did not swing in its own facing')
      console.log(`PASS ${actor.version}: actual button/timer and lever handoff honor bell opt-in (flag ${enabled}).`)
      return
    }
    await place('redstone_block', 2, diagonal)
    await sendFence()
    assert.ok(powered(false) && rings(0), 'diagonal source affected floor bell')
    await place('redstone_block', 2, north)
    console.log(`CONTROL ${actor.version}: actual redstone block placed north beside a south-facing ${mount} bell (flag ${enabled}).`)
    await sendFence()
    await wait(() => powered(enabled) && rings(enabled ? 1 : 0), 'direct source did not reconcile power and ring on the rise')
    await place('redstone_block', 2, west)
    await breakAt(north)
    await sendFence()
    assert.ok(powered(enabled) && rings(enabled ? 1 : 0), 'overlapping source changed the latch or rang again')
    await breakAt(west)
    await sendFence()
    assert.ok(powered(false) && rings(enabled ? 1 : 0), 'falling edge rang or retained power')
    await place('redstone_block', 2, north)
    await sendFence()
    await wait(() => powered(enabled) && rings(enabled ? 2 : 0), 'new rising edge did not ring exactly once')
    for (const [i, group] of actions.entries()) for (const event of group) {
      assert.equal(event.byte1, 1)
      assert.equal(event.byte2, 3, 'redstone swing must face south, not toward the power source')
      assert.equal(event.blockId, states[i].bot.registry.blocksByName.bell.id)
    }
    console.log(`PASS ${actor.version}: actual direct rising edges emit one sound/swing with the bell facing (flag ${enabled}).`)
    return
  }
  if (floorBellFixture) {
    const floor = at(0, 2)
    const bell = floor.offset(0, 1, 0)
    const nearFloor = floor.offset(0, 0, -1)
    const blocker = nearFloor.offset(0, 1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const heard = states.map(() => [])
    for (const [index, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.bell.use') heard[index].push(event)
        })
      }
    }
    const rings = n => heard.every(events => events.length === n)
    const clear = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'fixture cover did not break')
    }
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('stone', 0, floor)
    await place('bell', 1, bell)
    await place('stone', 2, nearFloor)
    await place('stone', 2, blocker)
    assert.ok(prop(bell, 'attachment', 'floor') && prop(bell, 'facing', 'south'))
    select(4)
    use(bell, 2, [0.5, 0.5, 0])
    await sendFence()
    assert.ok(rings(0), 'blocked low bell strike leaked a sound')
    await clear(blocker)
    use(bell, 2, [0.5, 0.9, 0])
    use(bell, 4, [0, 0.5, 0.5])
    use(bell, 1, [0.5, 1, 0.5])
    await sendFence()
    assert.ok(rings(0), 'high, off-axis or vertical strike rang a floor bell')
    use(bell, 2, [0.5, 0.5, 0])
    use(bell, 2, [0.5, 0.5, 0])
    if (enabled) {
      await wait(() => rings(1), 'valid low swing-axis strike did not emit exactly one native bell sound')
      for (const [event] of heard) {
        assert.equal(event.x, (bell.x + 0.5) * 8)
        assert.equal(event.y, (bell.y + 0.5) * 8)
        assert.equal(event.z, (bell.z + 0.5) * 8)
        assert.equal(event.volume, 2)
        assert.equal(event.pitch, 1)
      }
    }
    await sendFence()
    assert.ok(rings(enabled ? 1 : 0) && have(bell, 'bell') && prop(bell, 'powered', false),
      'ring changed block state or sent duplicate/default sound')
    await clear(floor)
    use(bell, 2, [0.5, 0.5, 0])
    await sendFence()
    assert.ok(rings(enabled ? 1 : 0), 'unsupported floor bell rang')
    console.log(`PASS ${actor.version}: ${enabled ? 'low visible floor bell strike sounds once; invalid and blocked strikes are silent' : 'floor bell interaction remains disabled'}.`)
    return
  }
  if (soulBubbleFixture) {
    const source = at(0, 2).offset(0, -1, 0)
    const covered = at(0, -2).offset(0, -1, 0)
    const lateral = source.offset(1, 0, 0)
    const opposite = source.offset(-1, 0, 0)
    const cap = covered.offset(0, 1, 0)
    const base = pos => pos.offset(0, -1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const water = pos => have(pos, 'water') && prop(pos, 'level', soulBubbleFlowing ? 3 : 0)
    const clear = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'fixture support did not clear')
    }
    await clear(base(source))
    await clear(base(covered))
    actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} stone`)
    await wait(() => have(cap, 'stone'), 'covered-source fixture did not establish its cap')
    if (magmaBubbleFixture) {
      await clear(base(opposite))
      await place(bubbleCounterSupport, 2, base(opposite))
    }
    await place(bubbleSupport, 0, base(covered))
    await place(bubbleSupport, 1, base(source))
    await sleep(120)
    assert.ok(water(source) && water(covered), 'bubble column started before its scheduled tick')
    const lateCap = source.offset(0, 1, 0)
    const applyLateCap = async () => {
      actor.bot.chat(`/setblock ${lateCap.x} ${lateCap.y} ${lateCap.z} stone`)
      await wait(() => have(lateCap, 'stone'), 'actual late stone cap was not installed')
    }
    if (enabled && !soulBubbleFlowing) {
      await wait(() => have(source, 'bubble_column') && prop(source, 'drag', magmaBubbleFixture),
        `isolated free source did not become a ${bubbleDirection} bubble column`)
      assert.ok(water(covered) && water(lateral) && (!magmaBubbleFixture || water(opposite)) && have(source.offset(0, 1, 0), 'air'))
      if (bubbleLateCapFixture) {
        await applyLateCap()
        assert.ok(have(source, 'bubble_column'), 'cap did not coexist with the already-created bubble')
      }
      await clear(base(source))
      await wait(() => water(source), `direct ${bubbleSupport} removal did not restore exact source water`)
    } else {
      await sleep(1100)
      assert.ok(water(source) && water(covered) && water(lateral) && (!magmaBubbleFixture || water(opposite)),
        'disabled or flowing source entered the single-cell bubble path')
      if (bubbleLateCapFixture) {
        await applyLateCap()
        await clear(base(source))
      }
    }
    if (bubbleLateCapFixture) {
      assert.ok(have(lateCap, 'stone') && water(source) && water(covered) && water(lateral),
        'late cap, blocked creation control, or neighboring source changed')
      console.log(`PASS ${actor.version}: late stone cap does not strand a ${bubbleDirection} bubble after support loss (flag ${enabled}).`)
    }
    console.log(`PASS ${actor.version}: ${enabled && !soulBubbleFlowing ? `known one-cell ${bubbleDirection} bubble after delay; direct support loss restores source` : 'bubble guard leaves water unchanged'}.`)
    return
  }
  if (netherVineBoundedFixture) {
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const cases = [
      { tip: at(0, 2).offset(0, -1, 0), name: 'twisting_vines', dy: -1, length: 8, falls: enabled },
      { tip: at(0, -2).offset(0, 1, 0), name: 'weeping_vines', dy: 1, length: 9, falls: false },
      { tip: at(2, 0).offset(0, -1, 0), name: 'twisting_vines', dy: -1, length: 8, falls: false, covered: true }
    ]
    for (const { tip, name, dy, length, falls, covered } of cases) {
      const chain = Array.from({ length }, (_, i) => tip.offset(0, i * dy, 0))
      const names = [name, ...Array(length - 1).fill(name + '_plant')]
      const root = tip.offset(0, length * dy, 0)
      const end = tip.offset(0, -dy, 0)
      assert.ok(have(root, 'netherrack') && have(end, 'air') && chain.every((pos, i) => have(pos, names[i])), 'bounded vine fixture did not load exactly')
      if (covered) {
        actor.bot.chat(`/setblock ${end.x} ${end.y} ${end.z} stone`)
        await wait(() => have(end, 'stone'), 'covered end was not replicated')
      }
      const before = states.map(state => chain.map(pos => block(state, pos)?.stateId))
      const eye = [root.x + 1.5, root.y, root.z + 0.5]
      const previous = actor.positions
      actor.bot.chat('/tp ' + eye.join(' '))
      await wait(() => actor.positions > previous && equal(actor.position, eye), 'missing bounded vine dig teleport')
      positionPacket(actor, eye, true)
      await sendFence()
      actor.bot._client.write('block_dig', { status: 0, location: root, face: 1, sequence: ++actor.sequence })
      await wait(() => have(root, 'air'), 'bounded vine root did not break')
      await sendFence()
      await sendFence(viewer)
      if (falls) {
        assert.ok(chain.every(pos => have(pos, 'air')), 'exact eight-cell chain did not detach')
      } else {
        assert.deepEqual(states.map(state => chain.map(pos => block(state, pos)?.stateId)), before,
          'an intact bounded vine control changed')
      }
      assert.ok(have(end, covered ? 'stone' : 'air'), 'beyond-tip block changed')
    }
    console.log(`PASS ${actor.version}: bounded vine root loss profile=${enabled ? 'opt-in' : 'default-off'}; exact 8-cell, intact 9-cell and covered control.`)
    return
  }
  if (netherVineChainFixture) {
    const length = netherVineTripleFixture ? 3 : 2
    const twist = at(0, 2).offset(0, -1, 0)
    const weep = at(0, -2).offset(0, 1, 0)
    const beyondBlocked = at(2, 0)
    const controlTip = beyondBlocked.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'seeded native vine root did not break')
    }
    actor.bot.chat(`/setblock ${beyondBlocked.x} ${beyondBlocked.y} ${beyondBlocked.z} stone`)
    await wait(() => have(beyondBlocked, 'stone'), 'beyond-tip control block was not placed')
    await mine(controlTip.offset(0, -length, 0))
    await sendFence()
    assert.ok(have(controlTip.offset(0, -1, 0), 'twisting_vines_plant') && have(controlTip, 'twisting_vines'),
      'explicitly unproven bounded neighborhood partially detached')
    const cases = [
      { tip: twist, name: 'twisting_vines', dy: -1 },
      { tip: weep, name: 'weeping_vines', dy: 1 }
    ]
    for (const [index, { tip, name, dy }] of cases.entries()) {
      const bodies = Array.from({ length: length - 1 }, (_, i) => tip.offset(0, (i + 1) * dy, 0))
      const root = tip.offset(0, length * dy, 0)
      assert.ok(have(tip, name) && bodies.every(body => have(body, `${name}_plant`)) && have(root, 'netherrack'),
        'canonical short vine states were not replicated')
      await mine(root)
      await wait(() => have(tip, enabled ? 'air' : name) &&
        bodies.every(body => have(body, enabled ? 'air' : `${name}_plant`)),
      'direct native root break did not remove the whole exact vine')
      if (index === 0) assert.ok(have(weep, 'weeping_vines'), 'other vertical vine was affected')
    }
    console.log(`PASS ${actor.version}: ${enabled ? `both complete ${length}-cell vertical chains fall with root; covered guard stays untouched` : 'short-chain vine updates remain disabled'}.`)
    return
  }
  if (netherVineReformFixture) {
    const twist = at(0, 2).offset(0, -1, 0)
    const weep = at(0, -2).offset(0, 1, 0)
    const noRoot = at(2, 0).offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'seeded native vine fixture did not break')
    }
    await mine(noRoot.offset(0, -2, 0))
    await mine(noRoot)
    await sendFence()
    assert.ok(have(noRoot.offset(0, -1, 0), 'twisting_vines_plant'),
      'no-root control incorrectly reformed a disconnected stem')
    for (const [pos, grow, stem] of [
      [twist, 'twisting_vines', twist.offset(0, -1, 0)],
      [weep, 'weeping_vines', weep.offset(0, 1, 0)]
    ]) {
      assert.ok(have(pos, grow) && have(stem, `${grow}_plant`), 'canonical rooted head/body fixture was not replicated')
      await mine(pos)
      await wait(() => have(stem, enabled ? grow : `${grow}_plant`), 'direct native tip break did not reform its rooted body')
      if (enabled) assert.ok(both(state => {
        const age = Number(property(state, stem, 'age'))
        return Number.isInteger(age) && 0 <= age && age < 25
      }), 'reformed canonical tip age was outside the supported range')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'rooted upward/downward vines reform their tips; disconnected control remains body' : 'vine tip reformation remains disabled'}.`)
    return
  }
  if (netherVineTipFixture) {
    const weep = at(0, 2).offset(0, 2, 0)
    const twist = at(0, -2)
    const ordinary = at(2, 0)
    const cases = [
      { base: weep, tip: weep.offset(0, -1, 0), floor: netherVineBasaltFixture ? 'basalt' : 'netherrack', name: 'weeping_vines', face: 0 },
      { base: twist, tip: twist.offset(0, 1, 0), floor: netherVineBasaltFixture ? 'polished_basalt' : 'warped_nylium', name: 'twisting_vines', face: 1 },
      { base: ordinary, tip: ordinary.offset(0, 1, 0), floor: 'stone', name: 'twisting_vines', face: 1 }
    ]
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    for (const candidate of cases) {
      const { base, tip, floor, face, name } = candidate
      if (face === 0) {
        const topTemporary = base.offset(0, -1, 0)
        const lowerTemporary = base.offset(0, -2, 0)
        await place('stone', 0, lowerTemporary)
        await place('stone', 0, topTemporary)
        await place(floor, 0, base)
        for (const temporary of [topTemporary, lowerTemporary]) {
          actor.bot._client.write('block_dig', { status: 0, location: temporary, face: 1, sequence: ++actor.sequence })
          await wait(() => have(temporary, 'air'), 'temporary scaffolding under weeping vine remained')
        }
      } else {
        await place(floor, 0, base)
      }
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(item) })
      select(1)
      use(base, face, [0.5, face, 0.5])
      await wait(() => have(tip, name), 'isolated Nether vine tip was not placed')
    }
    if (netherVineExtendFixture) {
      for (const { base, tip, floor, name, face } of cases) {
        const newTip = tip.offset(0, face === 1 ? 1 : -1, 0)
        const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
        actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(item) })
        select(1)
        use(tip, face, [0.5, face, 0.5])
        await wait(() => have(newTip, name), 'second native Nether vine tip was not placed')
        await wait(() => have(tip, enabled && floor !== 'stone' ? `${name}_plant` : name),
          'previous rooted tip did not become its exact stem body')
        assert.ok(have(base, floor) && both(state => property(state, newTip, 'age') !== undefined),
          'extension changed substrate or did not retain the new tip state')
      }
      console.log(`PASS ${actor.version}: ${enabled ? 'rooted growth-direction placement moves the tip and keeps the initial cell as the right body' : 'Nether vine manual stem updates remain disabled'}.`)
      return
    }
    for (const [index, { base, tip, floor, name }] of cases.entries()) {
      actor.bot._client.write('block_dig', { status: 0, location: base, face: 1, sequence: ++actor.sequence })
      await wait(() => have(base, 'air'), 'Nether vine support was not removed')
      if (netherVineBasaltFixture) console.log(`CONTROL ${actor.version}: actual ${floor} support removed from native ${name} (flag ${enabled}).`)
      const expected = enabled && floor !== 'stone' ? 'air' : name
      await wait(() => have(tip, expected), `direct ${floor} support removal did not update ${name} within scope`)
      assert.ok(cases.slice(index + 1).every(other => have(other.tip, other.name)),
        'one vertical support change affected a separate vine')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'isolated weeping/twisting tips lose their known Nether supports; unrelated cells are unchanged' : 'Nether vine tip support updates remain disabled'}.`)
    return
  }
  if (vineCeilingFixture) {
    const hanging = at(0, 2)
    const mixed = at(0, -2)
    const hangingCeiling = hanging.offset(0, 1, 0)
    const mixedCeiling = mixed.offset(0, 1, 0)
    const temporaryFloor = hanging.offset(-1, 0, 0)
    const lateral = mixed.offset(-1, 0, 0)
    const placeCeiling = async pos => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} stone`)
      await wait(() => have(pos, 'stone'), 'stone ceiling did not appear')
    }
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'fixture stone ceiling did not break')
    }
    const attach = (support, face, cursor) => {
      const item = new Item(actor.bot.registry.itemsByName.vine.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(item) })
      select(2)
      use(support, face, cursor)
    }
    await placeCeiling(hangingCeiling)
    await placeCeiling(mixedCeiling)
    await place('stone', 0, lateral)
    attach(hangingCeiling, 0, [0.5, 0, 0.5])
    await wait(() => have(hanging, 'vine') && prop(hanging, 'up', true), 'up-only vine was not established')
    attach(lateral, 5, [1, 0.5, 0.5])
    attach(mixedCeiling, 0, [0.5, 0, 0.5])
    await wait(() => have(mixed, 'vine') && prop(mixed, 'up', true) && prop(mixed, 'west', true),
      'two-face vine fixture did not establish')
    await place('stone', 1, temporaryFloor)
    await mine(temporaryFloor)
    await sendFence()
    assert.ok(prop(hanging, 'up', true), 'an unrelated side cleared the top face')
    if (vineCappedSideFixture) {
      await mine(lateral)
      await wait(() => have(mixed, 'vine') && prop(mixed, 'up', true) && prop(mixed, 'west', !enabled),
        'side removal did not preserve the known ceiling as the only vine attachment')
      assert.ok(prop(hanging, 'up', true), 'the separate ceiling vine was incorrectly changed')
      await mine(mixedCeiling)
      await wait(() => have(mixed, enabled ? 'air' : 'vine'), 'only remaining ceiling support did not detach the vine')
      console.log(`PASS ${actor.version}: ${enabled ? 'capped vine peels only the broken side, then vanishes when its ceiling goes' : 'capped vine edits remain disabled'}.`)
      return
    }
    await mine(hangingCeiling)
    await wait(() => have(hanging, enabled ? 'air' : 'vine'), 'sole ceiling face did not detach')
    assert.ok(prop(mixed, 'up', true) && prop(mixed, 'west', true), 'unrelated two-face vine changed')
    await mine(mixedCeiling)
    await wait(() => have(mixed, 'vine') && prop(mixed, 'up', !enabled) && prop(mixed, 'west', true),
      'ceiling loss incorrectly changed the stone-backed side face')
    console.log(`PASS ${actor.version}: ${enabled ? 'sole ceiling vine detaches, known side face survives loss of ceiling' : 'vine ceiling updates remain disabled'}.`)
    return
  }
  if (vineSupportFixture) {
    const vine = at(0, 2)
    const covered = at(0, -2)
    const west = vine.offset(-1, 0, 0)
    const east = vine.offset(1, 0, 0)
    const belowBacking = covered.offset(-1, 0, 0)
    const upperBacking = belowBacking.offset(0, 1, 0)
    const crown = covered.offset(0, 1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const clear = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'fixture stone backing did not clear')
    }
    const attach = (support, face) => {
      const item = new Item(actor.bot.registry.itemsByName.vine.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(item) })
      select(2)
      use(support, face, [face === 5 ? 1 : 0, 0.5, 0.5])
    }
    await place('stone', 0, west)
    await place('stone', 1, east)
    attach(west, 5)
    await wait(() => have(vine, 'vine') && prop(vine, 'west', true), 'western vine face was not established')
    attach(east, 4)
    await wait(() => prop(vine, 'west', true) && prop(vine, 'east', true), 'both vine faces were not established')
    await clear(west)
    await wait(() => prop(vine, 'east', true) && prop(vine, 'west', !enabled),
      'breaking one backing did not leave exactly the other vine face')
    await clear(east)
    await wait(() => have(vine, enabled ? 'air' : 'vine'), 'last known backing did not remove the isolated vine')
    await place('stone', 0, belowBacking)
    await place('stone', 1, upperBacking)
    attach(belowBacking, 5)
    attach(upperBacking, 5)
    await wait(() => [covered, crown].every(p => have(p, 'vine') && prop(p, 'west', true)),
      'overhead vine fixture not established')
    await clear(belowBacking)
    await sendFence()
    assert.ok([covered, crown].every(p => have(p, 'vine') && prop(p, 'west', true)),
      'vine with proved overhead support was incorrectly peeled')
    console.log(`PASS ${actor.version}: ${enabled ? 'known vine face peels independently, last face disappears, overhead control survives' : 'vine support edits remain disabled'}.`)
    return
  }
  const checkDoorRepeater = async (target, sideX, stable, manualClose = null) => {
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    const look = yaw => actor.bot._client.write('look', { yaw, pitch: 0, ...ground })
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, pos)?.name === 'air'), 'repeater fixture source not removed')
    }
    const wrongInput = target.offset(0, 0, -1)
    await place('stone', 1, wrongInput.offset(0, -1, 0))
    look(0)
    await place('repeater', 2, target)
    await place('redstone_block', 3, wrongInput)
    await wait(() => prop(target, 'facing', 'north') && prop(target, 'powered', true),
      'perpendicular repeater not powered')
    await sendFence()
    assert.ok(stable(false, false), 'perpendicular repeater opened either door half')
    await clear(wrongInput)
    await wait(() => prop(target, 'powered', false), 'perpendicular repeater did not release')
    await clear(target)

    look(sideX > 0 ? 90 : 270)
    await place('repeater', 2, target)
    assert.ok(prop(target, 'facing', sideX > 0 ? 'east' : 'west'))
    for (const delay of [2, 3, 4]) {
      select(4)
      use(target, 1, [0.5, 1, 0.5])
      await wait(() => prop(target, 'delay', delay), 'aimed repeater delay was not set')
    }
    const input = target.offset(sideX, 0, 0)
    await place('stone', 1, input.offset(0, -1, 0))
    await place('lever', 3, input)
    const flip = () => { select(4); use(input, 1, [0.5, 1, 0.5]) }
    for (const count of [1, 2]) {
      flip()
      await wait(() => prop(input, 'powered', true), 'actual upper lever did not activate')
      assert.ok(prop(target, 'powered', false) && stable(false, false), 'door reacted before delayed output')
      await wait(() => prop(target, 'powered', true), 'aimed repeater did not commit delayed rise')
      console.log(`CONTROL ${actor.version}: actual delayed aimed output near paired ${doorRepeaterFixture} door (flag ${enabled}, edge ${count}).`)
      await wait(() => stable(enabled, enabled), 'aimed repeater did not open both exact opted-in door halves')
      if (enabled && count === 1 && manualClose) {
        manualClose()
        await wait(() => stable(false, true), 'manual close did not survive steady aimed input')
      }
      flip()
      await wait(() => prop(target, 'powered', false) && stable(false, false), 'delayed falling edge did not clear both door halves')
    }
  }
  if (woodenDoorPowerFixture) {
    const low = at(0, 1)
    const high = low.offset(0, 1, 0)
    const first = high.offset(1, 0, 0)
    const redundant = low.offset(-1, 0, 0)
    const remote = at(0, 3)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (open, powered) => [low, high].every(pos => have(pos, 'oak_door') &&
      prop(pos, 'open', open) && prop(pos, 'powered', powered))
    const remove = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'native door source did not break')
      await sendFence()
    }
    const toggle = () => {
      select(4)
      use(low, 2, [0.5, 0.5, 0])
    }
    await place('oak_door', 0, low, high)
    toggle()
    await wait(() => exact(true, false), 'manual operation did not open both unpowered wooden halves')
    await place('stone', 1, first.offset(0, -1, 0))
    await sendFence()
    assert.ok(exact(true, false), 'stone edit closed a manually opened wooden door without power edge')
    toggle()
    await wait(() => exact(false, false), 'wooden door did not manually close before power test')
    const geometry = [low, high].map(pos => [property(actor, pos, 'facing'), property(actor, pos, 'hinge')])
    await place('redstone_block', 1, remote)
    await sendFence()
    assert.ok(exact(false, false), 'nonadjacent redstone incorrectly opened the wooden door')
    await place('redstone_block', 1, first)
    await wait(() => exact(enabled, enabled), 'adjacent upper redstone did not change both exact wooden halves')
    await place('redstone_block', 1, redundant)
    await remove(first)
    assert.ok(exact(enabled, enabled), 'redundant lower source did not hold both wooden halves')
    await remove(redundant)
    await wait(() => exact(false, false), 'last direct source loss did not close the wooden door')
    if (doorRepeaterFixture === 'wood') await checkDoorRepeater(first, 1, exact, toggle)
    if (doorButtonFixture === 'wood') {
      await place('stone_button', 2, first)
      assert.ok(prop(first, 'face', 'floor') && prop(first, 'powered', false))
      for (const count of [1, 2]) {
        select(4)
        use(first, 1, [0.5, 1, 0.5])
        await wait(() => prop(first, 'powered', true), 'actual upper stone button did not press')
        console.log(`CONTROL ${actor.version}: actual adjacent upper button pressed beside paired oak door (flag ${enabled}, edge ${count}).`)
        await wait(() => exact(enabled, enabled), 'upper button did not open both exact wooden halves')
        if (enabled && count === 1) {
          toggle()
          await wait(() => exact(false, true), 'manual override did not close the still-powered pair')
        }
        await wait(() => prop(first, 'powered', false) && exact(false, false), 'button expiry did not clear both wooden halves')
      }
    }
    if (doorLeverFixture === 'wood') {
      await place('lever', 1, first)
      const switchLever = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
      assert.ok(prop(first, 'face', 'floor') && prop(first, 'powered', false))
      switchLever()
      await wait(() => prop(first, 'powered', true), 'actual upper floor lever did not switch on')
      console.log(`CONTROL ${actor.version}: actual lever powered beside upper oak-door half after existing source controls.`)
      await wait(() => exact(enabled, enabled), 'adjacent upper lever did not open both exact wooden halves')
      if (enabled) {
        toggle()
        await wait(() => exact(false, true), 'manual override could not close powered wooden door')
      }
      switchLever()
      await wait(() => prop(first, 'powered', false) && exact(false, false),
        'upper lever release did not clear both wooden halves')
    }
    assert.ok([low, high].every((pos, i) => prop(pos, 'facing', geometry[i][0]) && prop(pos, 'hinge', geometry[i][1])),
      'direct edges incorrectly changed door facing/hinge')
    console.log(`PASS ${actor.version}: ${enabled ? 'paired wooden door follows direct power edges while manual open is preserved between edges' : 'direct wooden door power remains disabled'}.`)
    return
  }
  if (ironDoorPowerFixture) {
    const base = at(0, 2)
    const top = base.offset(0, 1, 0)
    const lowSource = base.offset(1, 0, 0)
    const highSource = top.offset(-1, 0, 0)
    const diagonal = lowSource.offset(0, 0, 1)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const pair = open => have(base, 'iron_door') && have(top, 'iron_door') &&
      prop(base, 'half', 'lower') && prop(top, 'half', 'upper') &&
      [base, top].every(p => prop(p, 'powered', open) && prop(p, 'open', open))
    const clear = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'fixture source did not clear')
    }
    await place('iron_door', 0, base, top)
    const facing = property(actor, base, 'facing')
    const hinge = property(actor, base, 'hinge')
    await place('redstone_block', 1, diagonal)
    await sendFence()
    assert.ok(pair(false), 'diagonal source powered an iron door')
    await place('stone', 2, highSource.offset(0, -1, 0))
    await place('redstone_block', 3, highSource)
    await wait(() => pair(enabled), 'source by upper half did not set both exact iron-door halves')
    await place('redstone_block', 3, lowSource)
    await clear(highSource)
    await sendFence()
    assert.ok(pair(enabled), 'remaining lower source failed to hold the door')
    await clear(lowSource)
    await wait(() => pair(false), 'last direct source removal failed to close both halves')
    if (doorRepeaterFixture === 'iron') await checkDoorRepeater(highSource, -1, (open, powered) => open === powered && pair(open))
    if (doorButtonFixture === 'iron') {
      await place('stone_button', 2, highSource)
      assert.ok(prop(highSource, 'face', 'floor') && prop(highSource, 'powered', false))
      for (const count of [1, 2]) {
        select(4)
        use(highSource, 1, [0.5, 1, 0.5])
        await wait(() => prop(highSource, 'powered', true), 'actual upper stone button did not press')
        console.log(`CONTROL ${actor.version}: actual adjacent upper button pressed beside paired iron door (flag ${enabled}, edge ${count}).`)
        await wait(() => pair(enabled), 'upper button did not open both exact iron halves')
        await wait(() => prop(highSource, 'powered', false) && pair(false), 'button expiry did not clear both iron halves')
      }
    }
    if (doorLeverFixture === 'iron') {
      await place('lever', 1, lowSource)
      const switchLever = () => { select(4); use(lowSource, 1, [0.5, 1, 0.5]) }
      assert.ok(prop(lowSource, 'face', 'floor') && prop(lowSource, 'powered', false))
      switchLever()
      await wait(() => prop(lowSource, 'powered', true), 'actual lower floor lever did not switch on')
      console.log(`CONTROL ${actor.version}: actual lever powered beside lower iron-door half after existing source controls.`)
      await wait(() => pair(enabled), 'adjacent lower lever did not open both exact iron halves')
      switchLever()
      await wait(() => prop(lowSource, 'powered', false) && pair(false),
        'lower lever release did not clear both iron halves')
    }
    actor.bot._client.write('set_creative_slot', { slot: 40, item: Item.toNotch(null) })
    select(4)
    use(base, 2, [0.5, 0.5, 0])
    await sendFence()
    assert.ok(pair(false) && [base, top].every(pos => prop(pos, 'facing', facing) && prop(pos, 'hinge', hinge)),
      'iron door hand bypass or pair orientation changed')
    assert.ok(have(diagonal, 'redstone_block'))
    console.log(`PASS ${actor.version}: ${enabled ? 'either iron-door half responds to direct source and both close after the last source' : 'iron-door power disabled separately'}.`)
    return
  }
  if (campfireWetFixture) {
    const ordinary = at(0, 2).offset(0, -1, 0)
    const soul = at(0, -2).offset(0, -1, 0)
    const dry = at(2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 90, pitch: 0, ...ground })
    for (const pos of [ordinary, soul]) {
      assert.ok(have(pos, 'water') && prop(pos, 'level', campfireFlowing ? 3 : 0))
    }
    if (wetCampfireHayFixture) {
      const each = (name, pos, signal) => have(pos, name) && prop(pos, 'signal_fire', signal) &&
        prop(pos, 'facing', 'west') && prop(pos, 'waterlogged', true) && prop(pos, 'lit', false)
      const breakBlock = async pos => {
        select(4)
        actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
        await wait(() => have(pos, 'air'), 'could not directly break support for fixture')
      }
      const ordinaryBase = ordinary.offset(0, -1, 0)
      const soulBase = soul.offset(0, -1, 0)
      const side = ordinary.offset(1, 0, 0)
      await place('hay_block', 0, dry.offset(0, -1, 0))
      await place('campfire', 1, dry)
      await wait(() => prop(dry, 'signal_fire', enabled) && prop(dry, 'lit', true) &&
        prop(dry, 'waterlogged', false), 'dry hay control did not match signal flag')
      await place('campfire', 2, ordinary)
      assert.ok(each('campfire', ordinary, false), 'ordinary campfire did not start wet and unlit')
      await place('hay_block', 0, side)
      await sendFence()
      assert.ok(each('campfire', ordinary, false), 'side hay altered waterlogged campfire signal')
      await breakBlock(ordinaryBase)
      await place('hay_block', 0, ordinaryBase)
      await sendFence()
      console.log(`CONTROL ${actor.version}: direct hay placed under an actual wet unlit campfire; dry hay control matched flag.`)
      await wait(() => each('campfire', ordinary, enabled), 'hay gain did not update only signal on wet ordinary campfire')
      await breakBlock(ordinaryBase)
      await wait(() => each('campfire', ordinary, false), 'hay loss did not clear only signal on wet ordinary campfire')
      await breakBlock(soulBase)
      await place('hay_block', 0, soulBase)
      await place('soul_campfire', 3, soul)
      await wait(() => each('soul_campfire', soul, enabled), 'placement over hay did not set signal on wet soul campfire')
      await breakBlock(soulBase)
      await wait(() => each('soul_campfire', soul, false), 'hay loss did not clear only signal on wet soul campfire')
      assert.ok(have(side, 'hay_block') && prop(dry, 'signal_fire', enabled), 'independent hay signal altered')
      console.log(`PASS ${actor.version}: existing/placed wet campfires preserve their water, flame and facing as direct hay updates signal (flag ${enabled}).`)
      return
    }
    await place('stone', 0, dry.offset(0, -1, 0))
    await place('campfire', 1, dry)
    await actor.bot.creative.setInventorySlot(38, new Item(actor.bot.registry.itemsByName.campfire.id, 1))
    actor.bot.setQuickBarSlot(2)
    await wait(() => actor.bot.heldItem?.name === 'campfire', 'Survival wet placement stack missing')
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'Survival mode did not arrive')
    use(ordinary.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => have(ordinary, 'campfire'), 'Survival wet campfire placement was not replicated')
    actor.bot.chat('/gamemode creative')
    await wait(() => actor.bot.game.gameMode === 'creative', 'Creative mode did not return')
    await place('soul_campfire', 3, soul)
    const cold = (enabled || campfireDrainFixture) && !campfireFlowing
    await wait(() => [ordinary, soul].every(pos =>
      prop(pos, 'waterlogged', !campfireFlowing) && prop(pos, 'lit', !cold)),
      'free-source campfire placement did not publish the exact wet/flame state')
    console.log(`PASS ${actor.version}: Survival campfire placement follows its source-water setting (flag ${enabled}).`)
    assert.ok([ordinary, soul, dry].every(pos => prop(pos, 'facing', 'west') && prop(pos, 'signal_fire', false)))
    assert.ok(prop(dry, 'lit', true) && prop(dry, 'waterlogged', false))
    if (campfireDrainFixture) {
      const bucket = new Item(actor.bot.registry.itemsByName.bucket.id, 1)
      actor.bot.inventory.updateSlot(40, bucket)
      actor.bot._client.write('set_creative_slot', { slot: 40, item: Item.toNotch(bucket) })
      select(4)
      const filled = () => actor.bot.inventory.slots.slice(5, 46)
        .reduce((n, item) => n + (item?.name === 'water_bucket' ? item.count : 0), 0)
      for (const [pos, name] of [[ordinary, 'campfire'], [soul, 'soul_campfire']]) {
        const eyeColumn = [pos.x + 0.5, 6, pos.z + 0.5]
        const before = actor.positions
        actor.bot.chat('/tp ' + eyeColumn.join(' '))
        await wait(() => actor.positions > before && equal(actor.position, eyeColumn), 'campfire eye-column teleport failed')
        positionPacket(actor, eyeColumn, false)
        const look = pitch => actor.bot._client.write('look', { yaw: 0, pitch, ...ground })
        const trigger = () => actor.bot._client.write('use_item', {
          hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 }
        })
        const seenFilled = filled()
        look(0)
        trigger()
        await sendFence()
        assert.ok(prop(pos, 'waterlogged', true) && filled() === seenFilled, 'horizontal bucket drained campfire')
        console.log(`CONTROL ${actor.version}: actual wet unlit ${name} stays wet with horizontal bucket.`)
        look(90)
        trigger()
        await sendFence()
        assert.ok(have(pos, name) && prop(pos, 'waterlogged', !enabled) && prop(pos, 'lit', false) &&
          prop(pos, 'signal_fire', false) && prop(pos, 'facing', 'west') &&
          filled() === Number(enabled) && actor.bot.inventory.slots[40]?.name === 'bucket',
        `real downward empty bucket failed exact ${name} transition (flag ${enabled})`)
      }
      console.log(`PASS ${actor.version}: contained campfire drain preserves the block, extinguished state, and bucket counts (flag ${enabled}).`)
      return
    }
    if (cold) {
      const flint = new Item(actor.bot.registry.itemsByName.flint_and_steel.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 40, item: Item.toNotch(flint) })
      select(4)
      use(ordinary, 1, [0.5, 1, 0.5])
      await sendFence()
      assert.ok(prop(ordinary, 'lit', false) && prop(ordinary, 'waterlogged', true))
      actor.bot._client.write('block_dig', { status: 0, location: ordinary, face: 1, sequence: ++actor.sequence })
      await wait(() => have(ordinary, 'water') && prop(ordinary, 'level', 0),
        'removing wet campfire failed to conserve its free source')
      assert.ok(have(soul, 'soul_campfire') && prop(soul, 'lit', false))
    }
    console.log(`PASS ${actor.version}: ${cold ? 'exact source places unlit campfires, preserves orientation, rejects relight and leaves original water on break' : 'disabled/flowing water leaves original flame behavior'}.`)
    return
  }
  if (campfireHayFixture) {
    const hay = at(0, 2)
    const stone = at(2, 0)
    const aside = stone.offset(1, 0, 0)
    const ordinary = hay.offset(0, 1, 0)
    const soul = stone.offset(0, 1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const clear = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'could not clear the campfire support')
    }
    await place('hay_block', 0, hay)
    await place('stone', 1, stone)
    await place('hay_block', 2, aside)
    await place('soul_campfire', 4, soul)
    await actor.bot.creative.setInventorySlot(39, new Item(actor.bot.registry.itemsByName.campfire.id, 1))
    actor.bot.setQuickBarSlot(3)
    await wait(() => actor.bot.heldItem?.name === 'campfire', 'Survival placement stack missing')
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'Survival mode did not arrive')
    use(hay, 1, [0.5, 1, 0.5])
    await wait(() => have(ordinary, 'campfire'), 'ordinary Survival campfire placement was not replicated')
    await wait(() => prop(ordinary, 'signal_fire', enabled), 'Survival campfire over hay did not publish signal state')
    console.log(`PASS ${actor.version}: Survival campfire placement follows its hay setting (flag ${enabled}).`)
    actor.bot.chat('/gamemode creative')
    await wait(() => actor.bot.game.gameMode === 'creative', 'Creative mode did not return')
    const facing = property(actor, ordinary, 'facing')
    await wait(() => prop(ordinary, 'signal_fire', enabled), 'campfire over hay did not publish signal state')
    assert.ok(prop(ordinary, 'lit', true) && prop(ordinary, 'waterlogged', false))
    assert.ok(prop(soul, 'signal_fire', false), 'lateral hay incorrectly changed soul campfire smoke')
    if (enabled) {
      const shovel = new Item(actor.bot.registry.itemsByName.wooden_shovel.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 41, item: Item.toNotch(shovel) })
      select(5)
      use(ordinary, 2, [0.5, 0.5, 0])
      await wait(() => prop(ordinary, 'lit', false), 'fixture did not extinguish the ordinary campfire')
    }
    await clear(hay)
    await wait(() => prop(ordinary, 'signal_fire', false), 'direct hay removal did not clear smoke state')
    await place('hay_block', 0, hay)
    await wait(() => prop(ordinary, 'signal_fire', enabled), 'direct hay replacement did not restore smoke state')
    assert.ok(have(ordinary, 'campfire') && prop(ordinary, 'facing', facing) && prop(ordinary, 'lit', !enabled))
    assert.ok(have(soul, 'soul_campfire') && prop(soul, 'signal_fire', false) && prop(soul, 'lit', true))
    console.log(`PASS ${actor.version}: ${enabled ? 'dry signal smoke follows direct hay, not nearby hay, without changing flame or direction' : 'campfire hay signal remains disabled'}.`)
    return
  }
  const checkDoubleSlabSoilCover = async (position, soilIsUnchanged, label) => {
    const soil = position.offset(0, -1, 0)
    const exactSlab = type => both(state => block(state, position)?.name === 'stone_slab' &&
      property(state, position, 'type') === type && property(state, position, 'waterlogged') === 'false')
    await place('stone_slab', 4, position)
    await wait(() => exactSlab('bottom'), 'first placement did not publish an exact dry bottom slab')
    await sendFence()
    assert.ok(soilIsUnchanged(soil), 'single slab incorrectly converted ' + label)
    use(position, 1)
    await wait(() => exactSlab('double'), 'second placement did not publish an exact dry double slab')
    await sendFence()
    await wait(() => enabled ? both(state => block(state, soil)?.name === 'dirt') : soilIsUnchanged(soil),
      'double slab did not respect the ' + label + ' cover setting')
    assert.ok(exactSlab('double'), 'soil update modified its slab cover')
    console.log(`PASS ${actor.version}: dry double slab ${label} conversion (flag ${enabled}); single slab preserved soil.`)
  }
  if (farmlandCoverFixture) {
    const covered = at(0, 2)
    const gated = at(0, -2)
    const beside = at(-2, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const farmland = pos => have(pos, 'farmland') && both(state => property(state, pos, 'moisture') === '0')
    const hoe = new Item(actor.bot.registry.itemsByName.wooden_hoe.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(hoe) })
    select(2)
    for (const pos of [covered, gated, beside]) {
      use(pos.offset(0, -1, 0), 1, [0.5, 1, 0.5])
      await wait(() => farmland(pos.offset(0, -1, 0)), 'hoe did not establish exact dry farmland')
    }
    await place('oak_fence_gate', 0, gated)
    const lateral = beside.offset(0, -1, 1)
    actor.bot._client.write('block_dig', { status: 0, location: lateral, face: 1, sequence: ++actor.sequence })
    await wait(() => have(lateral, 'air'), 'same-height lateral fixture block did not clear')
    await place('stone', 1, lateral)
    await place('stone', 1, covered)
    const under = p => p.offset(0, -1, 0)
    await wait(() => enabled ? have(under(covered), 'dirt') : farmland(under(covered)),
      'direct stone cover did not replace the exact farmland')
    await sendFence()
    assert.ok(have(covered, 'stone') && farmland(under(gated)) && farmland(under(beside)) &&
      have(gated, 'oak_fence_gate'),
    'lateral stone or gate incorrectly converted farmland')
    if (doubleSlabSoilCoverFixture) {
      actor.bot._client.write('block_dig', { status: 0, location: gated, face: 1, sequence: ++actor.sequence })
      await wait(() => have(gated, 'air'), 'farmland gate did not clear for the slab')
      await checkDoubleSlabSoilCover(gated, farmland, 'farmland')
    }
    if (gravitySoilCoverFixture || dirtSoilCoverFixture || plankSoilCoverFixture || terracottaSoilCoverFixture || cobblestoneSoilCoverFixture || quartzSoilCoverFixture) {
      const cap = gravitySoilCoverFixture ? 'sand' : quartzSoilCoverFixture ? 'quartz_block' : cobblestoneSoilCoverFixture ? 'cobblestone' : terracottaSoilCoverFixture ? 'purple_terracotta' : allPlankSoilCoverFixture
        ? (actor.legacy ? 'crimson_planks' : 'bamboo_planks') : plankSoilCoverFixture ? 'oak_planks' : 'dirt'
      actor.bot._client.write('block_dig', { status: 0, location: gated, face: 1, sequence: ++actor.sequence })
      await wait(() => have(gated, 'air'), 'farmland gate did not clear')
      await place(cap, 1, gated)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual ${cap} now above prepared dry farmland after normal stone/gate checks.`)
      await wait(() => enabled ? have(under(gated), 'dirt') : farmland(under(gated)),
        'selected direct cover did not replace the exact farmland')
      assert.ok(have(gated, cap), 'soil conversion incorrectly changed its direct cover')
      if (gravitySoilCoverFixture) console.log(`PASS ${actor.version}: direct sand farmland cover (flag ${enabled}).`)
      if (cobblestoneSoilCoverFixture) console.log(`PASS ${actor.version}: direct cobblestone farmland cover (flag ${enabled}).`)
      if (quartzSoilCoverFixture) console.log(`PASS ${actor.version}: direct quartz farmland cover (flag ${enabled}).`)
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'stone directly above converts farmland; gate and same-level side control remain' : 'farmland cover remains disabled'}.`)
    return
  }
  if (pathCoverFixture) {
    const target = at(0, 2).offset(0, -1, 0)
    const gate = at(2, 0).offset(0, -1, 0)
    const lateral = at(-2, 0).offset(0, -1, 0)
    const above = p => p.offset(0, 1, 0)
    const path = actor.legacy ? 'grass_path' : 'dirt_path'
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const shovel = new Item(actor.bot.registry.itemsByName.wooden_shovel.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(shovel) })
    select(1)
    for (const pos of [target, gate, lateral]) {
      use(pos, 1, [0.5, 1, 0.5])
      await wait(() => have(pos, path), 'could not prepare exact path control')
    }
    await place(quartzSoilCoverFixture ? 'quartz_slab' : 'oak_fence_gate', 2, above(gate))
    await place('stone', 3, above(lateral).offset(0, 0, -1))
    await place('stone', 3, above(target))
    if (enabled) {
      await wait(() => have(target, 'dirt'), 'confirmed top stone did not schedule path-to-dirt conversion')
    } else {
      await sendFence()
      assert.ok(have(target, path), 'ordinary block-use alone unexpectedly converted path')
    }
    assert.ok(have(gate, path) && have(lateral, path), 'fence gate / lateral stone changed unrelated path')
    actor.bot._client.write('block_dig', { status: 0, location: above(target), face: 1, sequence: ++actor.sequence })
    await wait(() => have(above(target), 'air'), 'cover removal did not clear exact top stone')
    assert.ok(have(target, enabled ? 'dirt' : path), 'cover removal rewrote a completed or disabled path state')
    if (doubleSlabSoilCoverFixture) {
      const position = above(gate)
      actor.bot._client.write('block_dig', { status: 0, location: position, face: 1, sequence: ++actor.sequence })
      await wait(() => have(position, 'air'), 'path gate did not clear for the slab')
      await checkDoubleSlabSoilCover(position, soil => have(soil, path), 'path')
    }
    if (gravitySoilCoverFixture || dirtSoilCoverFixture || plankSoilCoverFixture || terracottaSoilCoverFixture || cobblestoneSoilCoverFixture || quartzSoilCoverFixture) {
      const cap = gravitySoilCoverFixture ? 'gravel' : quartzSoilCoverFixture ? 'quartz_block' : cobblestoneSoilCoverFixture ? 'cobblestone' : terracottaSoilCoverFixture ? 'purple_terracotta' : allPlankSoilCoverFixture
        ? (actor.legacy ? 'crimson_planks' : 'bamboo_planks') : plankSoilCoverFixture ? 'oak_planks' : 'dirt'
      actor.bot._client.write('block_dig', { status: 0, location: above(gate), face: 1, sequence: ++actor.sequence })
      await wait(() => have(above(gate), 'air'), 'path gate did not clear')
      await place(cap, 3, above(gate))
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual ${cap} now above prepared path after normal stone/gate checks.`)
      await wait(() => have(gate, enabled ? 'dirt' : path), 'selected direct cover did not replace the exact path')
      assert.ok(have(above(gate), cap), 'soil conversion incorrectly changed its direct cover')
      if (gravitySoilCoverFixture) console.log(`PASS ${actor.version}: direct gravel path cover (flag ${enabled}).`)
      if (cobblestoneSoilCoverFixture) console.log(`PASS ${actor.version}: direct cobblestone path cover (flag ${enabled}).`)
      if (quartzSoilCoverFixture) console.log(`PASS ${actor.version}: direct quartz path cover (flag ${enabled}).`)
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'top stone one-tick path conversion, with fence gate and lateral controls' : 'path cover timer disabled independently of block-use'}.`)
    return
  }
  if (powderSnowyGroundFixture) {
    const soil = at(0, 2).offset(0, -2, 0)
    const cover = soil.offset(0, 1, 0)
    const control = at(-2, 0).offset(0, -2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const snowy = (pos, value) => both(state => property(state, pos, 'snowy') === String(value))
    assert.ok(have(soil, 'dirt') && have(control, 'dirt'))
    // The operator only clears the old floor; the new podzol is a normal
    // Creative placement under the unchanged, attested powder-snow cover.
    actor.bot.chat(`/setblock ${soil.x} ${soil.y} ${soil.z} air`)
    await wait(() => have(soil, 'air'), 'old soil did not clear beneath the test cover')
    await place('podzol', 0, soil)
    if (!actor.bot.registry.blocksByName.powder_snow) {
      assert.ok(have(control, 'dirt') && have(cover, 'cobweb'))
      console.log(`PASS ${actor.version}: pre-powder client preserved the powder-snow fallback and unrelated dirt through real floor placement.`)
      return
    }
    assert.ok(have(cover, 'powder_snow'), 'native powder-snow cover changed before the support check')
    console.log(`CONTROL ${actor.version}: actually placed podzol below preserved powder snow.`)
    await wait(() => snowy(soil, enabled), 'fresh podzol did not bind to its actual powder snow cover')
    actor.bot._client.write('block_dig', { status: 0, location: cover, face: 1, sequence: ++actor.sequence })
    await wait(() => have(cover, 'air') && snowy(soil, false), 'powder snow loss did not clear the exact ground state')
    assert.ok(have(control, 'dirt') && have(control.offset(0, 1, 0), 'powder_snow'), 'unrelated powder-covered cell changed')
    console.log(`PASS ${actor.version}: ${enabled ? 'powder snow binds and clears the edited ground only' : 'powder-snow ground update remains disabled'}.`)
    return
  }
  if (snowyGroundFixture) {
    const grass = at(0, 2).offset(0, -1, 0)
    const podzol = at(2, 0)
    const mycelium = at(-2, 0)
    const dirt = at(0, -2)
    const above = p => p.offset(0, 1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const snowy = (pos, value) => both(state => property(state, pos, 'snowy') === String(value))
    const clear = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'snow-cover break did not clear the block')
    }
    await place('podzol', 0, podzol)
    await place('mycelium', 1, mycelium)
    await place('dirt', 2, dirt)
    assert.ok([grass, podzol, mycelium].every(pos => snowy(pos, false)))
    await place('snow', 0, above(grass))
    await place('snow_block', 1, above(podzol))
    await place('snow', 2, above(mycelium))
    await place('snow_block', 3, above(dirt))
    if (enabled) {
      await wait(() => [grass, podzol, mycelium].every(pos => snowy(pos, true)),
        'known snow layers/full cubes did not mark all three ground states snowy')
    } else {
      await sendFence()
      assert.ok([grass, podzol, mycelium].every(pos => snowy(pos, false)),
        'default off unexpectedly rewrote snowy ground states')
    }
    await clear(above(podzol))
    await wait(() => snowy(podzol, false), 'removing full snow did not clear its exact soil side')
    assert.ok(have(dirt, 'dirt') && snowy(grass, enabled) && snowy(mycelium, enabled))
    await clear(above(grass))
    await wait(() => snowy(grass, false), 'removing snow layer did not clear the matching grass state')
    assert.ok(snowy(mycelium, enabled) && have(above(mycelium), 'snow'))
    console.log(`PASS ${actor.version}: ${enabled ? 'known snowy grass, podzol and mycelium update locally on cover edits' : 'snowy ground updates disabled'}.`)
    return
  }
  if (chorusFlowerFixture) {
    const soil = at(0, 2)
    const stone = at(0, -2)
    const side = at(2, 0)
    const east = side.offset(1, 0, 0)
    const west = side.offset(-1, 0, 0)
    const floor = side.offset(0, -1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const dig = pos => actor.bot._client.write('block_dig', {
      status: 0, location: pos, face: 1, sequence: ++actor.sequence
    })
    await place('end_stone', 0, soil)
    await place('stone', 1, stone)
    await place('chorus_flower', 2, soil.offset(0, 1, 0))
    use(stone, 1, [0.5, 1, 0.5])
    if (enabled) {
      await sendFence()
      assert.ok(have(stone.offset(0, 1, 0), 'air'), 'ordinary stone accepted chorus flower')
    } else {
      await wait(() => have(stone.offset(0, 1, 0), 'chorus_flower'), 'default legacy chorus floor changed')
    }
    await place('chorus_plant', 1, east)
    await place('chorus_plant', 1, west)
    dig(floor)
    await wait(() => have(floor, 'air'), 'side chorus fixture floor did not open')
    select(2)
    if (enabled) {
      use(east, 4, [0, 0.5, 0.5])
      await sendFence()
      assert.ok(have(side, 'air'), 'two side stems incorrectly supported a floating flower')
    }
    dig(west)
    await wait(() => have(west, 'air'), 'second stem did not break')
    use(east, 4, [0, 0.5, 0.5])
    await wait(() => have(side, 'chorus_flower'), 'single adjoining stem over air did not support known flower')
    assert.ok(both(state => property(state, side, 'age') === '0'))
    dig(east)
    await wait(() => have(east, 'air'), 'remaining stem did not break')
    if (enabled) {
      await wait(() => have(side, 'air'), 'breaking sole stem did not clear its exact flower')
    } else {
      await sendFence()
      assert.ok(have(side, 'chorus_flower'), 'default off unexpectedly ran chorus support cleanup')
    }
    assert.ok(have(soil, 'end_stone') && have(soil.offset(0, 1, 0), 'chorus_flower'),
      'unrelated End-stone flower changed')
    console.log(`PASS ${actor.version}: ${enabled ? 'chorus flower needs known End stone or one lone side stem' : 'legacy chorus behavior unchanged'}.`)
    return
  }
  if (spongeDryingFixture) {
    const expectedDimension = spongeDryingOverworld ? 'minecraft:overworld' : 'minecraft:the_nether'
    for (const state of states) assert.equal(state.joinDimension, expectedDimension)
    const wet = at(0, 2)
    const existingDry = at(2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    if (survivalSpongeDrying) {
      const fixtureFloor = new Vec3(Math.floor(x) + 2, floorY - 1, Math.floor(anchor[2]))
      await wait(() => have(fixtureFloor, netherDrying ? 'netherrack' : 'grass_block'), 'fixture pickup floor is not known')
      await actor.bot.creative.setInventorySlot(44, new Item(actor.bot.registry.itemsByName.wet_sponge.id, 1))
      actor.bot.setQuickBarSlot(8)
      await wait(() => actor.bot.heldItem?.name === 'wet_sponge', 'opaque wet-sponge control missing')
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'Survival mode did not arrive')
      const click = sequence => actor.bot._client.write('block_place', {
        direction: 1, hand: 0, location: wet.offset(0, -1, 0), cursorX: 0.5, cursorY: 1, cursorZ: 0.5,
        insideBlock: false, worldBorderHit: false, sequence
      })
      const shouldDry = enabled && !spongeDryingOverworld
      if (shouldDry) {
        click(++actor.sequence)
        await sendFence()
        assert.ok(have(wet, 'air'), 'opaque Creative item entered trusted drying')
        assert.equal(actor.bot.inventory.slots[44]?.count, 1)
      }
      const spawned = []
      const removed = []
      actor.bot._client.on('spawn_entity', packet => {
        if (packet.type === actor.bot.registry.entitiesByName.item.id) spawned.push(packet)
      })
      actor.bot._client.on('entity_destroy', packet => removed.push(...packet.entityIds))
      actor.bot.chat('/morecore test-item wet_sponge 2')
      const exact = () => spawned.find(p =>
        p.x === fixtureFloor.x + 0.5 && p.y === floorY + 0.125 && p.z === fixtureFloor.z + 0.5)
      await wait(exact, 'trusted wet sponge fixture did not appear')
      positionPacket(actor, [fixtureFloor.x + 0.5, floorY, fixtureFloor.z + 0.5], true)
      const slot = () => actor.bot.inventory.slots.findIndex((item, index) =>
        index >= 36 && index < 45 && item?.name === 'wet_sponge' && item.count === 2)
      await wait(() => slot() >= 0 && removed.includes(exact().entityId), 'did not physically acquire validated wet sponges')
      const held = slot()
      actor.bot.setQuickBarSlot(held - 36)
      positionPacket(actor, anchor, true)
      await sendFence()
      const seq = ++actor.sequence
      click(seq)
      await wait(() => have(wet, shouldDry ? 'sponge' : 'wet_sponge') &&
        actor.bot.inventory.slots[held]?.count === 1,
      'authenticated wet-sponge placement did not atomically debit one and produce the expected type')
      click(seq)
      await sendFence()
      assert.equal(actor.bot.inventory.slots[held]?.count, 1)
      assert.ok(have(wet, shouldDry ? 'sponge' : 'wet_sponge') && have(wet.offset(0, 1, 0), 'air'))
      console.log(`PASS ${actor.version}: Survival ${expectedDimension} wet sponge activation (${shouldDry}), one trusted debit, no replay loss.`)
      return
    }
    const stack = new Item(actor.bot.registry.itemsByName.wet_sponge.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(stack) })
    select(1)
    use(wet.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    const expectedBlock = enabled && !spongeDryingOverworld ? 'sponge' : 'wet_sponge'
    await wait(() => have(wet, expectedBlock), `wet sponge placement in ${expectedDimension} did not yield ${expectedBlock}`)
    await place('sponge', 2, existingDry)
    await sendFence()
    assert.ok(have(wet, expectedBlock) && have(existingDry, 'sponge'))
    assert.ok(have(wet.offset(0, 1, 0), 'air') && have(wet.offset(0, -1, 0), netherDrying ? 'netherrack' : 'grass_block'),
      'dimension-specific reaction changed neighboring terrain')
    console.log(`PASS ${actor.version}: ${expectedDimension} ${enabled ? 'opt-in' : 'default-off'} places ${expectedBlock} without changing neighboring state.`)
    return
  }
  if (tallFlowerSoilFixture) {
    const primary = at(0, 2)
    const control = at(0, -2)
    const [mainPlant, otherPlant, badSoilPlant, blockedPlant] = tallGrassSoilFixture
      ? ['tall_grass', 'large_fern', 'large_fern', 'tall_grass']
      : ['sunflower', 'rose_bush', 'lilac', 'peony']
    const stone = at(2, 0)
    const blocked = at(-2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const top = pos => pos.offset(0, 1, 0)
    const pair = (pos, name) => have(pos, name) && have(top(pos), name) &&
      both(state => property(state, pos, 'half') === 'lower' && property(state, top(pos), 'half') === 'upper')
    const plant = (name, slot, floor) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
      use(floor, 1, [0.5, 1, 0.5])
    }
    await place(mainPlant, 0, primary, top(primary))
    await place(otherPlant, 1, control, top(control))
    await place('stone', 2, stone)
    plant(badSoilPlant, 3, stone)
    if (enabled) {
      await sendFence()
      console.log(`CONTROL ${actor.version}: planted native ${mainPlant} and ${otherPlant} pairs, then tested ${badSoilPlant} on stone.`)
      assert.ok(have(top(stone), 'air') && have(top(top(stone)), 'air'), 'stone accepted a paired tall flower')
    } else {
      await wait(() => pair(top(stone), badSoilPlant), 'default legacy tall-flower placement changed')
    }
    const obstruction = top(blocked)
    actor.bot.chat(`/setblock ${obstruction.x} ${obstruction.y} ${obstruction.z} stone`)
    await wait(() => have(obstruction, 'stone'), 'missing upper obstruction')
    plant(blockedPlant, 4, blocked.offset(0, -1, 0))
    await sendFence()
    assert.ok(have(blocked, 'air') && have(obstruction, 'stone'), 'blocked upper half left a lower fragment')
    const floor = primary.offset(0, -1, 0)
    actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
    await wait(() => have(floor, 'air'), 'tall-flower ground did not break')
    if (enabled) {
      await wait(() => have(primary, 'air') && have(top(primary), 'air'),
        'direct soil removal did not clear the exact tall-flower pair')
    } else {
      await sendFence()
      assert.ok(pair(primary, mainPlant), 'default legacy tall flower support removal unexpectedly ran')
    }
    assert.ok(pair(control, otherPlant), 'unrelated intact flower pair changed')
    console.log(`PASS ${actor.version}: ${enabled ? 'tall flowers validate both cells and remove only the matching pair on direct soil loss' : 'legacy tall-flower behavior unchanged'}.`)
    return
  }
  if (extendedNoteFixture) {
    const base = at(0, 2)
    const note = base.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const events = states.map(() => [])
    for (const [index, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          const sound = event.soundName ?? event.sound?.data?.soundName
          if (typeof sound === 'string' && sound.startsWith('minecraft:block.note_block.')) {
            events[index].push({ sound, event })
          }
        })
      }
    }
    const furniture = [
      ['bookshelf', 'bass'], ['blue_wool', 'guitar'], ['jukebox', 'bass']
    ]
    if (actor.bot.registry.itemsByName.chiseled_bookshelf) furniture.push(['chiseled_bookshelf', 'bass'])
    const pairs = logNoteFixture ? [
      ['oak_log', 'bass'], ['stripped_spruce_log', 'bass'],
      ['birch_wood', 'bass'], ['stripped_jungle_wood', 'bass'], ['gravel', 'snare']
    ] : stoneNoteFixture ? [
      ['cobblestone', 'basedrum'], ['granite', 'basedrum'], ['diorite', 'basedrum'],
      ['andesite', 'basedrum'], ['netherrack', 'basedrum'], ['gravel', 'snare']
    ] : glassNoteFixture ? [
      ['glass', 'hat'], ['red_stained_glass', 'hat'], ['glass_pane', 'hat'],
      ['blue_stained_glass_pane', 'hat'], ['packed_ice', 'chime']
    ] : sedimentNoteFixture ? [
      ['sand', 'snare'], ['red_sand', 'snare'], ['gravel', 'snare'], ['stone', 'basedrum']
    ] : furnitureNoteFixture ? furniture : familyNoteFixture ? [
      ['spruce_planks', 'bass'], ['blue_wool', 'guitar'], ['crimson_planks', 'bass'],
      ['red_wool', 'guitar'], ['black_wool', 'guitar'], ['dark_oak_planks', 'bass']
    ] : [
      ['iron_block', 'iron_xylophone'], ['soul_sand', 'cow_bell'], ['pumpkin', 'didgeridoo'],
      ['emerald_block', 'bit'], ['hay_block', 'banjo'], ['glowstone', 'pling']
    ]
    await place('stone', 0, base)
    await place('note_block', 1, note)
    if (noteAirBaseFixture) {
      await wait(() => prop(note, 'instrument', enabled ? 'basedrum' : 'harp'),
        'actual stone base did not select the drum for this profile')
      const tune = () => { select(4); use(note, 1, [0.5, 1, 0.5]) }
      tune()
      if (enabled) {
        await wait(() => prop(note, 'note', 1) &&
          events.every(heard => heard[0]?.sound === 'minecraft:block.note_block.basedrum'),
        'stone-backed note did not play its drum')
      }
      actor.bot._client.write('block_dig', { status: 0, location: base, face: 1, sequence: ++actor.sequence })
      await wait(() => have(base, 'air') && prop(note, 'instrument', 'harp') &&
        prop(note, 'note', Number(enabled)) && prop(note, 'powered', false),
      'actual instrument base removal did not silently restore the harp')
      await sendFence()
      assert.ok(events.every(heard => heard.length === Number(enabled)), 'base removal played an extra note')
      tune()
      if (enabled) {
        await wait(() => prop(note, 'note', 2) &&
          events.every(heard => heard[1]?.sound === 'minecraft:block.note_block.harp'),
        'unsupported air-backed note did not switch its actual sound to harp')
      }
      await sendFence()
      assert.ok(prop(note, 'note', enabled ? 2 : 0) &&
        events.every(heard => heard.length === (enabled ? 2 : 0)), 'unexpected tuning or audio count')
      console.log(`PASS ${actor.version}: note base removal restores the harp without resetting pitch (flag ${enabled}).`)
      return
    }
    for (const [index, [material, instrument]] of pairs.entries()) {
      const current = enabled ? index : 0
      actor.bot._client.write('block_dig', { status: 0, location: base, face: 1, sequence: ++actor.sequence })
      await wait(() => have(base, 'air'), 'previous exact note substrate did not break')
      await place(material, 0, base)
      if (glassNoteFixture) console.log(`CONTROL ${actor.version}: note-glass mode=${enabled ? 'enabled' : 'default-off'}; actual ${material} placed.`)
      if (sedimentNoteFixture) console.log(`CONTROL ${actor.version}: note-sediment mode=${enabled ? 'enabled' : 'default-off'}; actual ${material} placed.`)
      if (furnitureNoteFixture && index === 0) console.log(`CONTROL ${actor.version}: actual bookshelf placed beneath an existing native note block.`)
      await wait(() => prop(note, 'instrument', enabled ? instrument : 'harp'),
        `material ${material} did not silently bind ${instrument}`)
      await sendFence()
      assert.ok(prop(note, 'note', current) && prop(note, 'powered', false) &&
        events.every(heard => heard.length === current), 'base replacement played audio or changed note/power')
      select(4)
      use(note, 1, [0.5, 1, 0.5])
      if (enabled) {
        const name = `minecraft:block.note_block.${instrument}`
        await wait(() => prop(note, 'note', current + 1) &&
          events.every(heard => heard[current]?.sound === name && heard.length === current + 1),
          `native ${instrument} sound or pitch step did not appear on both clients`)
        for (const heard of events) {
          const { event } = heard[current]
          assert.equal(event.x, (note.x + 0.5) * 8)
          assert.equal(event.y, (note.y + 0.5) * 8)
          assert.equal(event.z, (note.z + 0.5) * 8)
          assert.equal(event.soundCategory, actor.legacy ? 2 : 'record')
          assert.equal(event.volume, 3)
          assert.equal(event.pitch, Math.fround(2 ** ((current + 1 - 12) / 12)))
        }
      }
      await sendFence()
      assert.ok(prop(note, 'note', current + Number(enabled)) &&
        events.every(heard => heard.length === current + Number(enabled)),
        'disabled or duplicate sound or wrong note after direct use')
    }
    if (familyNoteFixture) {
      actor.bot._client.write('block_dig', { status: 0, location: base, face: 1, sequence: ++actor.sequence })
      await wait(() => have(base, 'air'), 'last known note substrate did not break')
      await place('red_concrete', 0, base)
      await sendFence()
      assert.ok(prop(note, 'instrument', 'harp') &&
        prop(note, 'note', enabled ? pairs.length : 0) &&
        events.every(heard => heard.length === (enabled ? pairs.length : 0)),
      'red concrete acted as wool, or caused unexpected sound or pitch reset')
    }
    if (logNoteFixture) {
      console.log(`PASS ${actor.version}: note-log mode=${enabled ? 'enabled' : 'default-off'}; exact dry log and wood bass packets.`)
    }
    if (stoneNoteFixture) {
      console.log(`PASS ${actor.version}: note-stone mode=${enabled ? 'enabled' : 'default-off'}; real blocks and exact basedrum packets.`)
    }
    if (glassNoteFixture) {
      console.log(`PASS ${actor.version}: note-glass mode=${enabled ? 'enabled' : 'default-off'}; real blocks and exact hat packets.`)
    }
    if (sedimentNoteFixture) {
      console.log(`PASS ${actor.version}: note-sediment mode=${enabled ? 'enabled' : 'default-off'}; real substrate and packet checks.`)
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'exact known bases rebind silently and play at the preserved pitch' : 'extended note bases remain disabled'}.`)
    return
  }
  if (slabDrainFixture) {
    const slab = at(0, 2).offset(0, -1, 0)
    const second = at(0, -2).offset(0, -1, 0)
    const cover = slab.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (pos, wet) => have(pos, drainSlabName) && prop(pos, 'type', 'bottom') && prop(pos, 'waterlogged', wet)
    assert.ok(exact(slab, true) && exact(second, true), `waterlogged fallback ${drainSlabName} did not load exactly`)
    actor.bot.chat(`/setblock ${cover.x} ${cover.y} ${cover.z} stone`)
    await wait(() => have(cover, 'stone'), 'bucket drain obstruction fixture did not appear')
    const bucket = new Item(actor.bot.registry.itemsByName.bucket.id, 1)
    // Modern Creative clients insert their own stack locally; the server
    // deliberately only echoes the creative-slot request on legacy.
    actor.bot.inventory.updateSlot(38, bucket)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(bucket) })
    select(2)
    const filled = () => actor.bot.inventory.slots.slice(5, 46)
      .reduce((n, item) => n + (item?.name === 'water_bucket' ? item.count : 0), 0)
    const empty = () => actor.bot.inventory.slots[38]?.name === 'bucket' && actor.bot.inventory.slots[38]?.count === 1
    const flags = actor.legacy ? { onGround: false } :
      { flags: { onGround: false, hasHorizontalCollision: false } }
    const look = pitch => actor.bot._client.write('look', { yaw: 0, pitch, ...flags })
    const trigger = () => actor.bot._client.write('use_item', {
      hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 }
    })
    const moveHigh = async (support, y = 6) => {
      const sky = [support.x + 0.5, y, support.z + 0.5]
      const before = actor.positions
      actor.bot.chat('/tp ' + sky.join(' '))
      await wait(() => actor.positions > before && equal(actor.position, sky), 'missing slab extraction eye-column teleport')
      positionPacket(actor, sky, false)
    }
    await moveHigh(slab)
    look(90)
    trigger()
    await sendFence()
    assert.ok(exact(slab, true) && filled() === 0, 'bucket drained slab through a solid obstruction')
    actor.bot._client.write('block_dig', { status: 0, location: cover, face: 1, sequence: ++actor.sequence })
    await wait(() => have(cover, 'air'), 'solid cover did not break')
    look(0)
    trigger()
    await sendFence()
    assert.ok(exact(slab, true) && filled() === 0, 'horizontal look drained a slab')
    if (slabDrainReachFixture) {
      // The first eye is beyond 5 blocks from water. The second is within
      // water reach, but beyond 5 blocks from the lower slab's outline.
      await moveHigh(slab, slab.y + 4.4)
      look(90)
      trigger()
      await sendFence()
      assert.ok(exact(slab, true) && filled() === 0, 'bucket drained slab beyond the water surface reach')
      await moveHigh(slab, slab.y + 4.1)
    }
    let authoritativeEmptySync = 0
    actor.bot._client.on('set_slot', packet => {
      if (packet.slot === 38) authoritativeEmptySync++
    })
    look(90)
    trigger()
    console.log(`CONTROL ${actor.version}: actual vertical empty bucket use on exact wet ${drainSlabName} after cover and horizontal controls.`)
    await wait(() => exact(slab, !enabled) && filled() === Number(enabled) && empty() &&
      (!enabled || authoritativeEmptySync > 0),
      'real downward empty bucket did not drain one slab and retain the correct Creative inventory')
    trigger()
    await sendFence()
    assert.ok(exact(slab, !enabled) && filled() === Number(enabled), 'repeat on one slab created an extra filled bucket')
    if (slabDrainReachFixture) {
      console.log(`PASS ${actor.version}: lower-slab water-surface reach ${enabled ? 'drains only inside five blocks' : 'remains disabled'}.`)
    }
    await moveHigh(second)
    look(90)
    trigger()
    await wait(() => exact(second, !enabled) && filled() === Number(enabled) && empty(),
      'second distinct slab extraction created an extra filled bucket or lost the empty one')
    console.log(`PASS ${actor.version}: ${enabled ? `actual downward use drains exact ${drainSlabName} and retains one each of empty/full buckets` : `${drainSlabName} bucket extraction remains disabled`}.`)
    return
  }
  if (stoneSlabBucketFixture) {
    const slab = oakSlabBucketFixture ? 'oak_slab' : 'stone_slab'
    const bottom = at(0, 2)
    const top = at(0, -2)
    const double = at(2, 0)
    const back = top.offset(-1, 0, 0)
    const cover = bottom.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (pos, shape, wet) => have(pos, slab) && prop(pos, 'type', shape) && prop(pos, 'waterlogged', wet)
    await place('stone', 0, back)
    await place(slab, 1, bottom)
    await place(slab, 1, double)
    use(double, 1, [0.5, 0.5, 0.5])
    await wait(() => exact(double, 'double', false), 'native double-slab control did not merge')
    use(back, 5, [1, 0.85, 0.5])
    await wait(() => exact(top, 'top', false), 'native upper slab control was not placed')
    await place('stone', 0, cover)
    actor.bot._client.write('set_creative_slot', {
      slot: 38, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.water_bucket.id, 1))
    })
    select(2)
    const flags = actor.legacy ? { onGround: false } :
      { flags: { onGround: false, hasHorizontalCollision: false } }
    const look = pitch => actor.bot._client.write('look', { yaw: 0, pitch, ...flags })
    const trigger = () => actor.bot._client.write('use_item', {
      hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 }
    })
    const moveHigh = async support => {
      const sky = [support.x + 0.5, 7, support.z + 0.5]
      const before = actor.positions
      actor.bot.chat('/tp ' + sky.join(' '))
      await wait(() => actor.positions > before && equal(actor.position, sky), 'missing slab eye-column teleport')
      positionPacket(actor, sky, false)
    }
    await moveHigh(double)
    look(90)
    trigger()
    await sendFence()
    assert.ok(exact(double, 'double', false), 'double slab accepted water')
    await moveHigh(bottom)
    look(90)
    trigger()
    await sendFence()
    assert.ok(have(cover, 'stone') && exact(bottom, 'bottom', false), 'bucket hit went through a solid obstruction')
    actor.bot._client.write('block_dig', { status: 0, location: cover, face: 1, sequence: ++actor.sequence })
    await wait(() => have(cover, 'air'), 'solid cover did not break')
    look(0)
    trigger()
    await sendFence()
    assert.ok(exact(bottom, 'bottom', false), 'horizontal rotation waterlogged slab')
    look(90)
    trigger()
    console.log(`CONTROL ${actor.version}: actual vertical water bucket use on ${slab} after solid cover, double, and horizontal controls.`)
    await wait(() => exact(bottom, 'bottom', enabled), 'real downward water bucket did not fill the bottom slab')
    trigger()
    await sendFence()
    assert.ok(exact(bottom, 'bottom', enabled) && have(cover, 'air'), 'repeat bucket use changed slab or created free water')
    await moveHigh(top)
    look(90)
    trigger()
    await wait(() => exact(top, 'top', enabled), 'real downward water bucket did not fill the top slab')
    console.log(`PASS ${actor.version}: ${enabled ? 'actual downward bucket fills both single slab shapes; cover/double/horizontal controls unchanged' : `${slab} bucket behavior remains disabled`}.`)
    return
  }
  if (lilyIceFixture) {
    const ice = at(0, 2).offset(0, lilyFrostFixture ? -1 : 0, 0)
    const packed = at(0, -2)
    const above = p => p.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const name = lilyFrostFixture ? 'frosted_ice' : 'ice'
    if (lilyFrostFixture) {
      await wait(() => have(ice, name) && both(state => property(state, ice, 'age') === '2'),
        'actual frosted ice terrain at exact age two did not load')
    } else await place('ice', 0, ice)
    await place('packed_ice', 0, packed)
    actor.bot._client.write('set_creative_slot', {
      slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.lily_pad.id, 1))
    })
    select(1)
    const flags = actor.legacy ? { onGround: false } :
      { flags: { onGround: false, hasHorizontalCollision: false } }
    const look = pitch => actor.bot._client.write('look', { yaw: 0, pitch, ...flags })
    const trigger = () => actor.bot._client.write('use_item', {
      hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 }
    })
    const moveHigh = async support => {
      const sky = [support.x + 0.5, 7, support.z + 0.5]
      const before = actor.positions
      actor.bot.chat('/tp ' + sky.join(' '))
      await wait(() => actor.positions > before && equal(actor.position, sky), 'missing ice eye-column teleport')
      positionPacket(actor, sky, false)
    }
    await moveHigh(packed)
    look(90)
    trigger()
    await sendFence()
    assert.ok(have(above(packed), 'air') && have(packed, 'packed_ice'), 'packed ice incorrectly accepted a lily pad')
    await moveHigh(ice)
    look(0)
    trigger()
    await sendFence()
    assert.ok(have(above(ice), 'air'), 'horizontal look incorrectly placed lily pad')
    look(90)
    trigger()
    if (lilyFrostFixture) console.log(`CONTROL ${actor.version}: actual vertical lily-pad use on verified age-two frosted ice.`)
    await wait(() => have(above(ice), enabled ? 'lily_pad' : 'air') && have(ice, name),
      'downward real use did not place lily pad on the exact ice surface')
    await teleport(actor, anchor)
    actor.bot._client.write('block_dig', { status: 0, location: ice, face: 1, sequence: ++actor.sequence })
    await wait(() => have(ice, 'air') && have(above(ice), 'air'), 'lily pad or ice remained after its direct Creative break')
    console.log(`PASS ${actor.version}: ${enabled ? 'ordinary ice supports downward lily placement and direct breakup; packed ice does not' : 'ordinary-ice lily mode remains disabled'}.`)
    return
  }
  if (lilyFixture) {
    const target = at(0, 2)
    const support = target.offset(0, -1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const exactWater = () => have(support, 'water') && both(state => property(state, support, 'level') === (lilyFlowing ? '3' : '0'))
    const item = new Item(actor.bot.registry.itemsByName.lily_pad.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(item) })
    select(1)
    const ground = actor.legacy ? { onGround: false } :
      { flags: { onGround: false, hasHorizontalCollision: false } }
    const look = pitch => actor.bot._client.write('look', { yaw: 0, pitch, ...ground })
    const trigger = () => actor.bot._client.write('use_item', {
      hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 }
    })
    const sky = [target.x + 0.5, 6, target.z + 0.5]
    const before = actor.positions
    actor.bot.chat('/tp ' + sky.join(' '))
    await wait(() => actor.positions > before && equal(actor.position, sky), 'missing eye-column teleport')
    positionPacket(actor, sky, false)
    look(0)
    trigger()
    await sendFence()
    assert.ok(have(target, 'air') && exactWater(), 'lily pad accepted a horizontal server look')
    const blocker = target.offset(0, 1, 0)
    actor.bot.chat(`/setblock ${blocker.x} ${blocker.y} ${blocker.z} stone`)
    await wait(() => have(blocker, 'stone'), 'eye-column obstruction fixture failed')
    look(90)
    trigger()
    await sendFence()
    assert.ok(have(target, 'air') && exactWater(), 'lily pad ray passed through a solid block')
    actor.bot._client.write('block_dig', { status: 0, location: blocker, face: 1, sequence: ++actor.sequence })
    await wait(() => have(blocker, 'air'), 'eye-column obstruction did not clear')
    trigger()
    if (enabled && !lilyFlowing) {
      await wait(() => have(target, 'lily_pad') && exactWater(), 'real downward Use Item did not place lily pad above the free source')
      const previous = actor.positions
      actor.bot.chat('/tp ' + anchor.join(' '))
      await wait(() => actor.positions > previous && equal(actor.position, anchor), 'missing support-edit teleport')
      positionPacket(actor, anchor, true)
      await place('stone', 2, support)
      await wait(() => have(target, 'air'), 'direct source replacement did not detach its local lily pad')
    } else {
      await sendFence()
      assert.ok(have(target, 'air') && exactWater(), 'disabled or flowing-water lily placement succeeded')
    }
    console.log(`PASS ${actor.version}: ${enabled && !lilyFlowing ? 'source-only lily pad placement and direct support loss' : 'lily pad guard leaves water unchanged'}.`)
    return
  }
  if (spongeFixture) {
    const center = at(0, 2).offset(0, -1, 0)
    const source = center.offset(1, 0, 0)
    const open = at(0, -2).offset(0, -1, 0)
    const outside = center.offset(3, 0, 0)
    const overflow = open.offset(1, 0, 0)
    const ring = [center.offset(-1, 0, 0), center.offset(0, 0, -1), center.offset(0, 0, 1),
      source.offset(0, 0, -1), source.offset(0, 0, 1), source.offset(1, 0, 0)]
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const isSource = pos => have(pos, 'water') && both(state => property(state, pos, 'level') === '0')
    for (const pos of ring) await place('stone', 0, pos)
    assert.ok(isSource(source) && isSource(outside) && isSource(overflow))
    const slab = wet => have(source, 'stone_slab') && both(state =>
      property(state, source, 'type') === 'bottom' &&
      property(state, source, 'waterlogged') === String(wet))
    const pickles = wet => have(source, 'sea_pickle') && both(state =>
      property(state, source, 'pickles') === '4' && property(state, source, 'waterlogged') === String(wet))
    const lampName = actor.bot.registry.itemsByName.waxed_oxidized_copper_lantern
      ? 'waxed_oxidized_copper_lantern' : actor.legacy ? 'lantern' : 'soul_lantern'
    const mountedLamp = wet => have(source, lampName) && both(state =>
      property(state, source, 'hanging') === String(spongeHangingLanternFixture) && property(state, source, 'waterlogged') === String(wet))
    const paneFaces = ['north', 'east', 'south', 'west']
    const hasPane = spongePaneFixture && Boolean(actor.bot.registry.itemsByName[spongePaneName])
    if (spongeStainedPaneFixture) {
      assert.ok(hasPane, 'the pinned protocol must support real red stained glass panes')
    }
    let paneConnections
    const mountedPane = wet => have(source, spongePaneName) && both(state =>
      paneFaces.every((side, i) => property(state, source, side) === paneConnections[i]) &&
      property(state, source, 'waterlogged') === String(wet))
    if (hasPane) {
      await place(spongePaneName, 0, source)
      paneConnections = paneFaces.map(side => property(actor, source, side))
      assert.ok(paneConnections.every(v => ['true', 'false'].includes(v)) && mountedPane(true),
        'actual held pane/barrier did not contain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet ${spongePaneName} holds the enclosed water (flag ${enabled}).`)
    }
    if (spongeCopperBars && !hasPane) {
      assert.notEqual(actor.version, '1.21.11', 'expected actual copper bars in the latest fixture version')
      console.log(`CONTROL ${actor.version}: copper bars unavailable; testing the free source instead.`)
    }
    const chainRegistry = actor.bot.registry.itemsByName
    const copperChainName = 'waxed_weathered_copper_chain'
    if (spongeCopperChain && actor.version === '1.21.11') assert.ok(chainRegistry[copperChainName])
    const chainName = spongeCopperChain && chainRegistry[copperChainName] ? copperChainName :
      chainRegistry.iron_chain ? 'iron_chain' : 'chain'
    const mountedChain = wet => have(source, chainName) && both(state =>
      property(state, source, 'axis') === 'y' && property(state, source, 'waterlogged') === String(wet))
    if (spongeChainFixture) {
      await place(chainName, 0, source)
      assert.ok(mountedChain(true), 'actual held chain did not contain the exact source')
      console.log(`CONTROL ${actor.version}: actual vertical wet ${chainName} holds the enclosed water (flag ${enabled}).`)
    }
    const grateName = 'waxed_weathered_copper_grate'
    const hasWetGrate = spongeGrateFixture && !actor.legacy
    const mountedGrate = wet => have(source, grateName) && both(state =>
      property(state, source, 'waterlogged') === String(wet))
    if (hasWetGrate) {
      await place(grateName, 0, source)
      assert.ok(mountedGrate(true), 'actual copper grate did not hold the exact source')
      console.log(`CONTROL ${actor.version}: actual wet ${grateName} holds the enclosed water (flag ${enabled}).`)
    }
    let stairFacing
    const mountedStairs = wet => have(source, 'stone_stairs') && both(state =>
      property(state, source, 'half') === 'bottom' && property(state, source, 'shape') === 'straight' &&
      property(state, source, 'facing') === stairFacing && property(state, source, 'waterlogged') === String(wet))
    if (spongeStairsFixture) {
      await place('stone_stairs', 0, source)
      stairFacing = property(actor, source, 'facing')
      assert.ok(['north', 'east', 'south', 'west'].includes(stairFacing) && mountedStairs(true),
        'actual held stone stairs did not contain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet straight stone stair holds the enclosed water (flag ${enabled}).`)
    }
    const hasWetLichen = spongeLichenFixture && !actor.legacy
    const mountedLichen = wet => have(source, 'glow_lichen') && both(state =>
      property(state, source, 'north') === 'true' && property(state, source, 'south') === 'true' &&
      property(state, source, 'waterlogged') === String(wet))
    if (hasWetLichen) {
      const item = new Item(actor.bot.registry.itemsByName.glow_lichen.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
      select(0)
      use(source.offset(0, 0, 1), 2)
      await wait(() => have(source, 'glow_lichen'), 'first wet lichen face did not attach')
      use(source.offset(0, 0, -1), 3)
      await wait(() => mountedLichen(true), 'actual two wet lichen faces did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet two-face lichen holds the enclosed water (flag ${enabled}).`)
    }
    const floorCoralName = actor.legacy ? 'dead_fire_coral_fan' : 'brain_coral'
    const mountedFloorCoral = wet => have(source, floorCoralName) && both(state =>
      property(state, source, 'waterlogged') === String(wet))
    if (spongeCoralFloorFixture) {
      await place(floorCoralName, 0, source)
      assert.ok(mountedFloorCoral(true), 'actual floor coral did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet ${floorCoralName} mounted on a stone floor (flag ${enabled}).`)
    }
    const mountedWallCoral = wet => have(source, 'brain_coral_wall_fan') && both(state =>
      property(state, source, 'facing') === 'north' && property(state, source, 'waterlogged') === String(wet))
    if (spongeCoralWallFixture) {
      const item = new Item(actor.bot.registry.itemsByName.brain_coral_fan.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
      select(0)
      use(source.offset(0, 0, 1), 2)
      await wait(() => mountedWallCoral(true), 'actual north-facing wet coral fan did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet wall coral fan mounted on a stone ring (flag ${enabled}).`)
    }
    const hasWetRoots = spongeHangingRootsFixture && !actor.legacy
    const mountedRoots = wet => have(source, 'hanging_roots') && both(state =>
      property(state, source, 'waterlogged') === String(wet))
    const rootsCap = source.offset(0, 1, 0)
    if (hasWetRoots) {
      actor.bot.chat(`/setblock ${rootsCap.x} ${rootsCap.y} ${rootsCap.z} stone`)
      await wait(() => have(rootsCap, 'stone'), 'stone ceiling for hanging roots did not replicate')
      const roots = new Item(actor.bot.registry.itemsByName.hanging_roots.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(roots) })
      select(0)
      use(rootsCap, 0, [0.5, 0, 0.5])
      await wait(() => mountedRoots(true), 'actual hanging roots did not contain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet hanging roots hold the enclosed source (flag ${enabled}).`)
    }
    const hasWetDripstone = spongeDripstoneFixture && !actor.legacy
    const mountedDripstone = wet => have(source, 'pointed_dripstone') && both(state =>
      property(state, source, 'vertical_direction') === 'up' && property(state, source, 'thickness') === 'tip' &&
      property(state, source, 'waterlogged') === String(wet))
    if (hasWetDripstone) {
      await place('pointed_dripstone', 0, source)
      assert.ok(mountedDripstone(true), 'actual upright wet dripstone did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet isolated dripstone tip holds the enclosed water (flag ${enabled}).`)
    }
    const hasWetAmethyst = spongeAmethystFixture && !actor.legacy
    const mountedAmethyst = wet => have(source, 'amethyst_cluster') && both(state =>
      property(state, source, 'facing') === 'north' && property(state, source, 'waterlogged') === String(wet))
    if (hasWetAmethyst) {
      const item = new Item(actor.bot.registry.itemsByName.amethyst_cluster.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
      select(0)
      use(source.offset(0, 0, 1), 2)
      await wait(() => mountedAmethyst(true), 'actual north-facing wet cluster did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet cluster mounted on the stone ring (flag ${enabled}).`)
    }
    const mountedLadder = wet => have(source, 'ladder') && both(state =>
      property(state, source, 'facing') === 'north' && property(state, source, 'waterlogged') === String(wet))
    if (spongeLadderFixture) {
      const item = new Item(actor.bot.registry.itemsByName.ladder.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
      select(0)
      use(source.offset(0, 0, 1), 2)
      await wait(() => mountedLadder(true), 'actual north-facing wet ladder did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet ladder mounted on the stone ring (flag ${enabled}).`)
    }
    const hasWetRails = spongeRailFixture && !actor.legacy
    let trackShape
    const track = wet => have(source, 'rail') && both(state =>
      property(state, source, 'shape') === trackShape && property(state, source, 'waterlogged') === String(wet))
    if (hasWetRails) {
      await place('rail', 0, source)
      trackShape = property(actor, source, 'shape')
      assert.ok(['north_south', 'east_west'].includes(trackShape) && track(true),
        'actual held rail did not contain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet straight rail holds the sole enclosed water (flag ${enabled}).`)
    }
    const hasCandles = spongeCandleFixture && Boolean(actor.bot.registry.itemsByName.red_candle)
    const candleStack = wet => have(source, 'red_candle') && both(state =>
      property(state, source, 'candles') === '2' && property(state, source, 'lit') === 'false' &&
      property(state, source, 'waterlogged') === String(wet))
    if (spongeCandleFixture) {
      if (hasCandles) {
        await place('red_candle', 0, source)
        use(source, 1)
        await wait(() => candleStack(true), 'actual two wet red candles did not preserve the enclosed source')
        console.log(`CONTROL ${actor.version}: actual wet red candle stack holds the sole enclosed water (flag ${enabled}).`)
      } else {
        assert.equal(actor.version, '1.16.5')
        console.log('CONTROL 1.16.5: candles unavailable; checking actual free source instead.')
      }
    }
    if (spongeLanternFixture) {
      if (spongeHangingLanternFixture) {
        const cap = source.offset(0, 1, 0)
        actor.bot.chat(`/setblock ${cap.x} ${cap.y} ${cap.z} stone`)
        await wait(() => have(cap, 'stone'), 'stone ceiling was not replicated')
        const item = new Item(actor.bot.registry.itemsByName[lampName].id, 1)
        actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(item) })
        select(0)
        use(cap, 0, [0.5, 0, 0.5])
      } else {
        await place(lampName, 0, source)
      }
      await wait(() => mountedLamp(true), 'actual mounted lantern did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet ${spongeHangingLanternFixture ? 'hanging' : 'standing'} ${lampName} holds the sole enclosed water (flag ${enabled}).`)
    }
    if (spongePickleFixture) {
      await place('sea_pickle', 0, source)
      for (let count = 2; count <= 4; count++) {
        use(source, 1)
        await wait(() => both(state => property(state, source, 'pickles') === String(count)),
          'actual sea pickle item did not stack in the sealed source')
      }
      assert.ok(pickles(true), 'actual four pickles did not retain the exact source')
      console.log(`CONTROL ${actor.version}: actual wet four-pickle stack holds the sole enclosed water (flag ${enabled}).`)
    }
    if (spongeSlabFixture) {
      await place('stone_slab', 0, source)
      assert.ok(slab(true), 'actual held stone slab did not start waterlogged')
      console.log(`CONTROL ${actor.version}: actual bottom slab contains the sole water in the bounded pocket.`)
    }
    if (spongePlantFixture) {
      await place('seagrass', 0, source)
      console.log(`CONTROL ${actor.version}: actual short seagrass replaced the sole source in a bounded stone pocket.`)
    }
    if (survivalSpongeFixture) {
      const fixtureFloor = new Vec3(Math.floor(x) + 2, floorY - 1, Math.floor(anchor[2]))
      await place('stone', 0, fixtureFloor)
      await actor.bot.creative.setInventorySlot(44, new Item(actor.bot.registry.itemsByName.sponge.id, 1))
      actor.bot.setQuickBarSlot(8)
      await wait(() => actor.bot.heldItem?.name === 'sponge', 'opaque Creative control item missing')
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'Survival sponge fixture mode missing')
      await sendFence()
      const clickCenter = () => use(center.offset(0, -1, 0), 1, [0.5, 1, 0.5])
      if (enabled) {
        clickCenter()
        await sendFence()
        assert.ok(isSource(source) && isSource(center), 'opaque sponge changed the bounded pocket')
        assert.equal(actor.bot.inventory.slots[44]?.count, 1, 'opaque refusal debited the hand')
      }
      const spawned = []
      const removed = []
      actor.bot._client.on('spawn_entity', packet => {
        if (packet.type === actor.bot.registry.entitiesByName.item.id) spawned.push(packet)
      })
      actor.bot._client.on('entity_destroy', packet => removed.push(...packet.entityIds))
      actor.bot.chat('/morecore test-item sponge 2')
      const exact = () => spawned.find(p => p.x === fixtureFloor.x + 0.5 && p.y === floorY + 0.125 && p.z === fixtureFloor.z + 0.5)
      await wait(exact, 'trusted sponge fixture was not spawned above the real dry floor')
      positionPacket(actor, [fixtureFloor.x + 0.5, floorY, fixtureFloor.z + 0.5], true)
      const slot = () => actor.bot.inventory.slots.findIndex((item, index) =>
        index >= 36 && index < 45 && item?.name === 'sponge' && item.count === 2)
      await wait(() => slot() >= 0 && removed.includes(exact().entityId), 'did not physically acquire the authentic sponge pair')
      const held = slot()
      actor.bot.setQuickBarSlot(held - 36)
      positionPacket(actor, anchor, true)
      await sendFence()
      clickCenter()
      await wait(() => have(center, enabled ? 'wet_sponge' : 'sponge') &&
        (enabled ? have(source, 'air') : isSource(source)) &&
        actor.bot.inventory.slots[held]?.count === 1,
      'authenticated placement did not atomically debit one and produce the expected pocket')
      // Reusing the same floor face cannot absorb again, even if it carries an item prediction.
      clickCenter()
      await sendFence()
      assert.equal(actor.bot.inventory.slots[held]?.count, 1)
      assert.ok(isSource(outside) && isSource(overflow))
      assert.ok(ring.every(pos => have(pos, 'stone')), 'Survival absorption mutated ring terrain')
      console.log(`PASS ${actor.version}: actual backed sponge debits one, absorption ${enabled ? 'stays inside the sealed pocket' : 'remains opt-in'}.`)
      return
    }
    const sponge = new Item(actor.bot.registry.itemsByName.sponge.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(sponge) })
    select(1)
    use(center.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    if (enabled) {
      await wait(() => have(center, 'wet_sponge') && (spongeSlabFixture ? slab(false) : spongePickleFixture ? pickles(false) : spongeLanternFixture ? mountedLamp(false) : hasWetRails ? track(false) : hasWetAmethyst ? mountedAmethyst(false) : hasWetRoots ? mountedRoots(false) : hasWetDripstone ? mountedDripstone(false) : hasWetLichen ? mountedLichen(false) : hasWetGrate ? mountedGrate(false) : spongeStairsFixture ? mountedStairs(false) : spongeChainFixture ? mountedChain(false) : hasPane ? mountedPane(false) : spongeLadderFixture ? mountedLadder(false) : spongeCoralWallFixture ? mountedWallCoral(false) : spongeCoralFloorFixture ? mountedFloorCoral(false) : hasCandles ? candleStack(false) : have(source, 'air')),
        'bounded pocket did not absorb its exact water cells atomically')
    } else {
      await wait(() => have(center, 'sponge'), 'default off did not leave the sponge dry')
      assert.ok(spongeSlabFixture ? slab(true) : spongePickleFixture ? pickles(true) : spongeLanternFixture ? mountedLamp(true) : hasWetRails ? track(true) : hasWetAmethyst ? mountedAmethyst(true) : hasWetRoots ? mountedRoots(true) : hasWetDripstone ? mountedDripstone(true) : hasWetLichen ? mountedLichen(true) : hasWetGrate ? mountedGrate(true) : spongeStairsFixture ? mountedStairs(true) : spongeChainFixture ? mountedChain(true) : hasPane ? mountedPane(true) : spongeLadderFixture ? mountedLadder(true) : spongeCoralWallFixture ? mountedWallCoral(true) : spongeCoralFloorFixture ? mountedFloorCoral(true) : hasCandles ? candleStack(true) : spongePlantFixture ? have(source, 'seagrass') : isSource(source), 'default off drained neighboring source')
    }
    await place('sponge', 1, open)
    await sendFence()
    assert.ok(isSource(outside) && isSource(overflow), 'absorption crossed the stone ring or partially drained oversize terrain')
    assert.ok(ring.every(pos => have(pos, 'stone')), 'absorption mutated ring terrain')
    if (hasWetRoots) assert.ok(have(rootsCap, 'stone'), 'absorption mutated the hanging roots ceiling')
    if (spongeStainedPaneFixture) {
      assert.ok(mountedPane(!enabled), 'red pane color, connections or water state changed after the open-pocket control')
      console.log(`PASS ${actor.version}: red stained pane sealed sponge pocket (opt-in ${enabled}).`)
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'sealed source pocket absorbed; oversized pocket unchanged' : 'bounded sponge absorption remains disabled'}.`)
    return
  }
  if (composterFixture) {
    const pot = at(0, 2)
    const stale = at(2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const level = (pos, n) => have(pos, 'composter') && both(state => property(state, pos, 'level') === String(n))
    const clicks = pos => use(pos, 1, [0.5, 1, 0.5])
    const hold = (name, slot, count = 1) => {
      const item = name ? new Item(actor.bot.registry.itemsByName[name].id, count) : null
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    const rewards = new Map(states.map(state => [state, { items: [], metadata: [] }]))
    for (const state of states) {
      const seen = rewards.get(state)
      state.bot._client.on('spawn_entity', packet => {
        if (packet.type === state.bot.registry.entitiesByName.item.id && packet.x === pot.x + 0.5 && packet.z === pot.z + 0.5) {
          seen.items.push(packet)
        }
      })
      state.bot._client.on('entity_metadata', packet => seen.metadata.push(packet))
    }
    const boneMeal = state => {
      const seen = rewards.get(state)
      if (seen.items.length !== 1) return false
      const [{ entityId }] = seen.items
      const key = state.legacy ? 7 : 8
      const stack = seen.metadata.find(p => p.entityId === entityId &&
        p.metadata?.some(m => m.key === key && m.value?.itemCount === 1))?.metadata.find(m => m.key === key)?.value
      return state.bot.registry.items[stack?.itemId]?.name === 'bone_meal'
    }
    if (firstCompostFixture) {
      await place('composter', 0, stale)
      hold('pumpkin_pie', 1)
      clicks(stale)
      await sendFence()
      await wait(() => level(stale, enabled ? 1 : 0), 'ordinary pie control did not match composter setting')
      actor.bot._client.write('block_dig', { status: 0, location: stale, face: 1, sequence: ++actor.sequence })
      await wait(() => have(stale, 'air'), 'ordinary pie control composter did not break')
      const firstSeeds = ['wheat_seeds', 'beetroot_seeds', 'melon_seeds', 'pumpkin_seeds']
      const plantInputs = ['hanging_roots', 'spore_blossom']
      if (firstPlantsCompostFixture) {
        for (const plant of plantInputs) {
          if (!actor.bot.registry.itemsByName[plant]) {
            assert.ok(actor.legacy, `${plant} unexpectedly missing on modern client`)
            continue
          }
          firstSeeds.push(plant)
        }
      }
      for (const [i, seeds] of firstSeeds.entries()) {
        await place('composter', 0, pot)
        assert.ok(level(pot, 0), 'first-layer scenario was not an empty composter')
        hold('stick', 1)
        clicks(pot)
        await sendFence()
        assert.ok(level(pot, 0), 'non-compostable stick filled empty composter')
        hold(seeds, 1, 2)
        clicks(pot)
        await sendFence()
        if (i === 0 || plantInputs.includes(seeds)) {
          console.log(`CONTROL ${actor.version}: actual Creative ${seeds} use on empty composter; pie control matched flag.`)
        }
        await wait(() => level(pot, enabled ? 1 : 0), `${seeds} did not fill exactly the first composter layer`)
        if (enabled) assert.ok(have(pot.offset(0, 1, 0), 'air'), 'first-layer use placed an unexpected crop')
        clicks(pot)
        await sendFence()
        assert.ok(level(pot, enabled ? 1 : 0), 'unsupported random second layer was added')
        if (enabled) assert.ok(have(pot.offset(0, 1, 0), 'air'),
          'recognized second-layer seed leaked into ordinary crop placement above the composter')
        if (i < firstSeeds.length - 1) {
          actor.bot._client.write('block_dig', { status: 0, location: pot, face: 1, sequence: ++actor.sequence })
          await wait(() => have(pot, 'air'), 'composter did not break for the next exact seed')
        }
      }
      console.log(`PASS ${actor.version}: recognized ingredients obey the guaranteed first layer only (flag ${enabled}).`)
      if (!enabled) return
      hold('pumpkin_pie', 1, 6)
    } else {
      await place('composter', 0, pot)
      hold('pumpkin_pie', 1, 7)
      clicks(pot)
      if (!enabled) {
        await sendFence()
        assert.ok(level(pot, 0), 'default off unexpectedly filled composter')
        console.log(`PASS ${actor.version}: composter filling and maturation disabled by default.`)
        return
      }
      await wait(() => level(pot, 1), 'first guaranteed composter input did not advance one level')
    }
    for (let n = 2; n <= 7; ++n) {
      clicks(pot)
      await wait(() => level(pot, n), `guaranteed input did not publish composter level ${n}`)
    }
    hold(null, 2)
    clicks(pot)
    await sleep(120)
    assert.ok(level(pot, 7) && states.every(state => rewards.get(state).items.length === 0), 'maturation or extraction was immediate')
    await wait(() => level(pot, 8), 'maturation did not publish level 8')
    if (heldCompostExtractFixture) {
      const held = blockCompostExtractFixture ? 'stone' : 'pumpkin_pie'
      hold(held, 1, 7)
      await sendFence()
      assert.ok(level(pot, 8) && states.every(state => rewards.get(state).items.length === 0))
      console.log(`CONTROL ${actor.version}: actual level-eight composter, ${held} held, no existing reward.`)
    }
    clicks(pot)
    if (heldCompostExtractFixture) {
      await sendFence()
      assert.ok(level(pot, 0), 'ready composter did not reset with an item held')
      assert.ok(have(pot.offset(0, 1, 0), 'air'),
        'ready composter let an unrelated held block be placed instead of extracting')
      if (blockCompostExtractFixture) {
        console.log(`PASS ${actor.version}: ready composter takes precedence over unrelated stone placement.`)
      }
    }
    await wait(() => level(pot, 0) && states.every(boneMeal),
      'ready composter did not reset and award bone meal')
    hold(null, 3)
    clicks(pot)
    clicks(pot)
    await sendFence()
    assert.ok(states.every(boneMeal), 'extra composter reward or wrong count')

    await place('composter', 0, stale)
    hold('cake', 1)
    for (let n = 1; n <= 7; ++n) {
      clicks(stale)
      await wait(() => level(stale, n), 'cake control did not fill composter')
    }
    actor.bot._client.write('block_dig', { status: 0, location: stale, face: 1, sequence: ++actor.sequence })
    await wait(() => have(stale, 'air'), 'pending composter could not be broken')
    await place('composter', 0, stale)
    await sleep(1100)
    assert.ok(level(stale, 0), 'stale maturation changed a replacement composter')
    console.log(`PASS ${actor.version}: guaranteed composter inputs mature after a delay, award one bone meal, and cancel stale work.`)
    return
  }
  if (extractPotFixture) {
    const pot = at(0, 2)
    const covered = at(2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const useTop = pos => use(pos, 1, [0.5, 1, 0.5])
    const set = (slot, item) => actor.bot._client.write('set_creative_slot', {
      slot: 36 + slot, item: Item.toNotch(item ? new Item(actor.bot.registry.itemsByName[item].id, 1) : null)
    })
    for (const pos of [pot, covered]) {
      await place('flower_pot', 0, pos)
      set(1, 'dandelion')
      select(1)
      useTop(pos)
      await wait(() => have(pos, 'potted_dandelion'), 'creative setup did not pot the flower')
    }
    await place('stone', 2, covered.offset(0, 1, 0))
    for (const slot of [0, 1, 2]) set(slot, null)
    select(0)
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival')
    const count = () => actor.bot.inventory.items().filter(item => item.name === 'dandelion')
      .reduce((sum, item) => sum + item.count, 0)
    useTop(covered)
    await sendFence()
    assert.ok(have(covered, 'potted_dandelion'), 'blocked pot lost its flower through cover')
    assert.equal(count(), 0)
    useTop(pot)
    if (!enabled) {
      await sendFence()
      assert.ok(have(pot, 'potted_dandelion'), 'insertion-only flag unexpectedly permitted extraction')
      assert.equal(count(), 0)
      console.log(`PASS ${actor.version}: Survival extraction independently defaults off.`)
      return
    }
    await wait(() => have(pot, 'flower_pot') && count() === 1,
      'empty-hand Survival extraction did not reclaim exactly one flower')
    select(1) // empty while the recovered item occupies the first free hotbar slot
    useTop(pot)
    await sendFence()
    assert.ok(have(pot, 'flower_pot'), 'empty pot replay changed terrain')
    assert.equal(count(), 1, 'empty pot replay created a flower')
    const extracted = actor.bot.inventory.items().find(item => item.name === 'dandelion')
    assert.equal(extracted.slot, 36)
    select(0)
    useTop(pot)
    await wait(() => have(pot, 'potted_dandelion') && count() === 0,
      'recovered plant did not retain the trusted provenance needed to replant')
    assert.ok(have(covered, 'potted_dandelion'))
    console.log(`PASS ${actor.version}: exact bounded Survival extract/reinsert, no replay duplication or through-cover action.`)
    return
  }
  if (survivalPotFixture) {
    const pot = at(0, 2)
    const second = at(2, 0)
    const source = at(0, -2)
    const another = at(0, -3)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const useTop = pos => use(pos, 1, [0.5, 1, 0.5])
    const set = (slot, item) => actor.bot._client.write('set_creative_slot', {
      slot: 36 + slot, item: Item.toNotch(item ? new Item(actor.bot.registry.itemsByName[item].id, 1) : null)
    })
    await place('flower_pot', 0, pot)
    await place('flower_pot', 0, second)
    await place('dandelion', 0, source)
    await place('dandelion', 0, another)
    set(0, null)
    set(8, 'poppy')
    select(8)
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival')
    const count = () => actor.bot.inventory.items().filter(item => item.name === 'dandelion')
      .reduce((sum, item) => sum + item.count, 0)
    for (const [i, plant] of [source, another].entries()) {
      // After the first pickup select a different empty hotbar slot for the
      // second harvest, then stack both genuine drops in the same inventory.
      select(1)
      actor.bot._client.write('block_dig', { status: 0, location: plant, face: 1, sequence: ++actor.sequence })
      await wait(() => have(plant, 'air'), 'live Survival flower harvest never committed')
      positionPacket(actor, [plant.x + 0.5, plant.y, plant.z + 0.5], true)
      await wait(() => count() === i + 1, 'did not pick up a genuinely harvested flower')
      positionPacket(actor, anchor, true)
      await sendFence()
    }
    const flowers = actor.bot.inventory.items().find(item => item.name === 'dandelion')
    assert.ok(flowers && flowers.slot >= 36 && flowers.slot < 45 && flowers.count === 2)
    select(flowers.slot - 36)
    useTop(pot)
    if (!enabled) {
      await sendFence()
      assert.ok(have(pot, 'flower_pot'), 'creative-only flag enabled Survival potting')
      console.log(`PASS ${actor.version}: Survival planting stays off without its own flag.`)
      return
    }
    await wait(() => have(pot, 'potted_dandelion') && count() === 1,
      'server-attested dandelion did not enter the pot at a cost of exactly one')
    useTop(pot)
    await sendFence()
    assert.equal(count(), 1, 'occupied pot replay consumed another flower')
    assert.ok(have(pot, 'potted_dandelion') && have(pot.offset(0, 1, 0), 'air'))
    select(8)
    useTop(second)
    await sendFence()
    assert.ok(have(second, 'flower_pot') && have(second.offset(0, 1, 0), 'air'),
      'untrusted flower changed pot or placed above it')
    assert.equal(actor.bot.inventory.slots[44]?.name, 'poppy')
    select(flowers.slot - 36)
    useTop(second)
    await wait(() => have(second, 'potted_dandelion') && count() === 0,
      'second independent pot did not spend the remaining exact flower')
    useTop(second)
    await sendFence()
    assert.ok(have(second, 'potted_dandelion'), 'empty hand extracted an out-of-scope Survival flower')
    console.log(`PASS ${actor.version}: trusted Survival flowers fill exact empty pots, spend once, and refuse occupied/untrusted inputs.`)
    return
  }
  if (modernPotFixture || azaleaPotFixture || expandedPotFixture || foliagePotFixture || classicBloomPotFixture) {
    const pot = at(0, 2)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const click = () => use(pot, 1, [0.5, 1, 0.5])
    const hold = (name, slot, count = 1) => {
      const item = name ? new Item(actor.bot.registry.itemsByName[name].id, count) : null
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    await place('flower_pot', 0, pot)
    const plants = modernPotFixture
      ? (actor.legacy ? ['fern'] : ['cherry_sapling', 'mangrove_propagule', 'pale_oak_sapling', 'torchflower', 'open_eyeblossom', 'closed_eyeblossom'])
      : azaleaPotFixture
      ? (actor.bot.registry.itemsByName.azalea ? ['azalea', 'flowering_azalea'] : ['fern'])
      : classicBloomPotFixture
      ? ['blue_orchid', 'allium', 'azure_bluet', 'red_tulip', 'orange_tulip', 'white_tulip', 'pink_tulip', 'oxeye_daisy', 'cornflower', 'lily_of_the_valley', 'wither_rose', 'dead_bush']
      : foliagePotFixture
      ? ['crimson_fungus', 'warped_fungus', 'crimson_roots', 'warped_roots', 'bamboo', 'fern']
      : ['cactus', 'oak_sapling', 'spruce_sapling', 'birch_sapling', 'jungle_sapling', 'acacia_sapling', 'dark_oak_sapling']
    const potName = plant => `potted_${plant}${plant.endsWith('azalea') ? '_bush' : ''}`
    hold(plants[0], 1, 2)
    click()
    if (modernPotFixture || classicBloomPotFixture || azaleaPotFixture) console.log(`CONTROL ${actor.version}: actual ${plants[0]} item used over empty flower pot.`)
    if (!enabled) {
      await sendFence()
      assert.ok(have(pot, 'flower_pot'), 'default off unexpectedly filled the pot')
      console.log(`PASS ${actor.version}: expanded pot interaction stays disabled by default.`)
      return
    }
    const updates = []
    actor.bot._client.on('set_slot', packet => {
      if ((packet.windowId === 0 || packet.windowId === -2) && packet.slot === 39) {
        const stack = Item.fromNotch(packet.item)
        if (stack) updates.push({ name: stack.name, count: stack.count })
      }
    })
    for (const plant of plants) {
      if (plant !== plants[0]) {
        hold(plant, 1, 2)
        click()
      }
      await wait(() => have(pot, potName(plant)), `exact Creative flower pot did not accept ${plant}`)
      hold('poppy', 2)
      click()
      await sendFence()
      assert.ok(have(pot, potName(plant)) && have(pot.offset(0, 1, 0), 'air'),
        'occupied pot accepted a second plant or placed it above')
      const previous = updates.length
      hold(null, 3)
      click()
      await wait(() => have(pot, 'flower_pot') && updates.length > previous,
        `exact Creative flower pot did not return ${plant}`)
      hold(null, 4)
      click()
      await sendFence()
      assert.deepEqual(updates.slice(previous), [{ name: plant, count: 1 }],
        'filled pot returned a wrong or duplicate item')
    }
    hold('cocoa_beans', 1)
    click()
    await sendFence()
    assert.ok(have(pot, 'flower_pot'), 'non-pottable cocoa beans replaced the empty pot')
    if (azaleaPotFixture) {
      const replant = plants.at(-1)
      hold(replant, 1)
      click()
      await wait(() => have(pot, potName(replant)), 'could not seed exact shrub for Survival roundtrip')
      for (let slot = 0; slot <= 4; slot++) {
        hold(null, slot)
        // Modern Creative clients predict direct slot edits; the server does
        // not echo accepted set_creative_slot packets on those versions.
        if (!actor.legacy) actor.bot._setSlot(36 + slot, null)
      }
      select(0)
      await sendFence()
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not enter Survival for shrub roundtrip')
      const count = () => actor.bot.inventory.items().filter(item => item.name === replant)
        .reduce((n, item) => n + item.count, 0)
      await sendFence()
      assert.equal(count(), 0, 'Creative fixture inventory was not empty at Survival handoff')
      click()
      await wait(() => count() === 1 && have(pot, 'flower_pot'), 'Survival extraction did not reclaim exactly one shrub')
      const shrub = actor.bot.inventory.items().find(item => item.name === replant)
      assert.ok(shrub && shrub.slot >= 36 && shrub.slot < 45)
      select(shrub.slot - 36)
      click()
      await wait(() => count() === 0 && have(pot, potName(replant)), 'Survival replanting did not spend the attested shrub')
    }
    console.log(`PASS ${actor.version}: ${plants.join(", ")} each round-trip one exact plant per removal.`)
    return
  }
  if (flowerPotFixture) {
    const pot = at(0, 2)
    const second = at(2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const clicks = position => use(position, 1, [0.5, 1, 0.5])
    const hold = (name, slot, count = 1) => {
      const item = name ? new Item(actor.bot.registry.itemsByName[name].id, count) : null
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    await place('flower_pot', 0, pot)
    hold('dandelion', 1, 2)
    clicks(pot)
    if (!enabled) {
      await sendFence()
      assert.ok(have(pot, 'flower_pot'), 'default off unexpectedly filled flower pot')
      console.log(`PASS ${actor.version}: flower pot interaction stays disabled by default.`)
      return
    }
    await wait(() => have(pot, 'potted_dandelion'), 'dandelion did not enter the exact flower pot')
    hold('poppy', 2)
    clicks(pot)
    await sendFence()
    assert.ok(have(pot, 'potted_dandelion') && have(pot.offset(0, 1, 0), 'air'),
      'different flower overwrote an occupied pot or placed above it')
    const updates = []
    actor.bot._client.on('set_slot', packet => {
      if ((packet.windowId === 0 || packet.windowId === -2) && [39, 40].includes(packet.slot)) {
        const stack = Item.fromNotch(packet.item)
        if (stack) updates.push({ slot: packet.slot, name: stack.name, count: stack.count })
      }
    })
    hold(null, 3)
    clicks(pot)
    await wait(() => have(pot, 'flower_pot') && updates.some(u => u.slot === 39 && u.name === 'dandelion' && u.count === 1),
      'empty hand did not receive exactly one dandelion and the empty pot')
    hold(null, 4)
    clicks(pot)
    clicks(pot)
    await sendFence()
    assert.deepEqual(updates, [{ slot: 39, name: 'dandelion', count: 1 }], 'flower pot yielded a duplicated or unrelated item')
    await place('flower_pot', 0, second)
    await place('stone', 1, second.offset(0, 1, 0))
    hold('red_mushroom', 2)
    clicks(second)
    await sendFence()
    assert.ok(have(second, 'flower_pot'), 'blocked pot accepted a through-cover click')
    actor.bot._client.write('block_dig', { status: 0, location: second.offset(0, 1, 0), face: 1, sequence: ++actor.sequence })
    await wait(() => have(second.offset(0, 1, 0), 'air'), 'pot-cover fixture did not clear')
    clicks(second)
    await wait(() => have(second, 'potted_red_mushroom'), 'clear pot did not accept matching mushroom')
    console.log(`PASS ${actor.version}: filled and emptied exact flower pot once; occupied and obstructed controls unchanged.`)
    return
  }
  if (deadBushSoilFixture) {
    const sand = at(0, 2)
    const clay = at(0, -2)
    const stone = at(2, 0)
    const above = p => p.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const bush = new Item(actor.bot.registry.itemsByName.dead_bush.id, 1)
    const plant = floor => {
      actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(bush) })
      select(1)
      use(floor, 1, [0.5, 1, 0.5])
    }
    await place('red_sand', 0, sand)
    await place('orange_terracotta', 0, clay)
    await place('stone', 0, stone)
    for (const p of [sand, clay]) {
      plant(p)
      await wait(() => have(above(p), 'dead_bush'), 'dead bush was not accepted on known substrate')
    }
    plant(stone)
    await sendFence()
    await wait(() => have(above(stone), enabled ? 'air' : 'dead_bush'), 'known stone did not exercise the scoped placement rule')
    for (const [index, floor] of [sand, clay].entries()) {
      actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
      await wait(() => have(floor, 'air'), 'known dead-bush floor did not break')
      await wait(() => have(above(floor), enabled ? 'air' : 'dead_bush'), 'dead bush did not follow its exact known floor')
      if (index === 0) assert.ok(have(above(clay), 'dead_bush'), 'unrelated terracotta bush was removed')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'red sand and terracotta accept and release dead bush; stone refuses' : 'dead-bush soil updates remain disabled'}.`)
    return
  }
  if (mushroomFloorFixture) {
    const fixtures = [
      { floor: at(0, 2), substrate: 'podzol', mushroom: 'red_mushroom', special: true },
      { floor: at(2, 0), substrate: 'mycelium', mushroom: 'brown_mushroom', special: true },
      { floor: at(0, -2), substrate: 'stone', mushroom: 'brown_mushroom', special: false }
    ]
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    for (const fixture of fixtures) {
      fixture.plant = fixture.floor.offset(0, 1, 0)
      await place(fixture.substrate, 0, fixture.floor)
      await place(fixture.mushroom, 1, fixture.plant)
    }
    for (const [index, fixture] of fixtures.entries()) {
      actor.bot._client.write('block_dig', { status: 0, location: fixture.floor, face: 1, sequence: ++actor.sequence })
      await wait(() => have(fixture.floor, 'air'), 'mushroom fixture substrate did not break')
      await sendFence()
      const expected = enabled && fixture.special ? 'air' : fixture.mushroom
      await wait(() => have(fixture.plant, expected), `direct break of ${fixture.substrate} did not preserve its scoped mushroom rule`)
      assert.ok(fixtures.slice(index + 1).every(other => have(other.plant, other.mushroom)),
        'direct support loss caused unrelated mushroom updates')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'direct special substrate loss removes only its mushroom; ordinary soil is unchanged by the experiment' : 'mushroom special floor remains disabled'}.`)
    return
  }
  if (bambooFixture) {
    const grass = at(0, 2).offset(0, -1, 0)
    const sand = at(2, 0)
    const stone = at(0, -2)
    const grassTop = grass.offset(0, 1, 0)
    const sandTop = sand.offset(0, 1, 0)
    const stoneTop = stone.offset(0, 1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    await place('sand', 0, sand)
    await place('stone', 1, stone)
    const held = new Item(actor.bot.registry.itemsByName.bamboo.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(held) })
    select(2)
    for (const [soil, target] of [[grass, grassTop], [sand, sandTop]]) {
      use(soil, 1, [0.5, 1, 0.5])
      await wait(() => have(target, 'bamboo_sapling'), 'tagged grass/sand did not yield bamboo sapling')
    }
    use(stone, 1, [0.5, 1, 0.5])
    if (enabled) {
      await sendFence()
      assert.ok(have(stoneTop, 'air'), 'opted-in bamboo incorrectly accepted stone')
    } else {
      await wait(() => have(stoneTop, 'bamboo_sapling'), 'default legacy bamboo placement changed')
    }
    actor.bot._client.write('block_dig', { status: 0, location: grass, face: 1, sequence: ++actor.sequence })
    await wait(() => have(grass, 'air'), 'fixture grass support did not break')
    if (enabled) {
      await wait(() => have(grassTop, 'air'), 'isolated bamboo sapling did not leave with its direct floor')
    } else {
      await sendFence()
      assert.ok(have(grassTop, 'bamboo_sapling'), 'default legacy bamboo detachment unexpectedly ran')
    }
    assert.ok(have(sand, 'sand') && have(sandTop, 'bamboo_sapling'), 'neighboring supported bamboo changed')
    console.log(`PASS ${actor.version}: ${enabled ? 'bamboo sapling uses tagged grass and sand, rejects stone and detaches only on direct loss' : 'legacy bamboo behavior preserved by default'}.`)
    return
  }
  if (farmlandWaterFixture) {
    const wet = at(0, 2).offset(0, -1, 0)
    const below = wet.offset(-1, -1, 0)
    const edge = wet.offset(4, 0, 0)
    const outside = wet.offset(5, 0, 0)
    const above = wet.offset(0, 1, 1)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const moisture = (pos, n) => have(pos, 'farmland') && prop(pos, 'moisture', n)
    const dig = pos => actor.bot._client.write('block_dig', {
      status: 0, location: pos, face: 1, sequence: ++actor.sequence
    })
    await place('oak_slab', 0, wet)
    assert.ok(prop(wet, 'waterlogged', true), 'expected contained source fixture')
    await place('stone', 0, below.offset(0, 1, 0))
    dig(below.offset(0, 1, 0))
    await wait(() => have(below.offset(0, 1, 0), 'air'), 'below-farmland fixture could not exclude initial water')
    for (const pos of [edge, outside, above.offset(0, -1, 0), above]) await place('dirt', 1, pos)
    const hoe = new Item(actor.bot.registry.itemsByName.wooden_hoe.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(hoe) })
    select(2)
    for (const pos of [below, edge, outside, above]) {
      use(pos, 1, [0.5, 1, 0.5])
      await wait(() => moisture(pos, 0), 'tilling did not yield an exact dry farmland control')
    }
    await sendFence()
    assert.ok([below, edge, outside, above].every(pos => moisture(pos, 0)), 'terrain hydrated without a new free water edit')
    dig(wet)
    await wait(() => have(wet, 'water') && prop(wet, 'level', 0), 'breaking wet slab did not commit free water')
    if (enabled) {
      await wait(() => moisture(below, 7) && moisture(edge, 7), 'new source did not saturate below/same-level farmland at covered distances')
    } else {
      await sendFence()
      assert.ok(moisture(below, 0) && moisture(edge, 0), 'default-off hydration changed farmland')
    }
    assert.ok(moisture(outside, 0) && moisture(above, 0), 'radius-five or above-water farmland was incorrectly hydrated')
    console.log(`PASS ${actor.version}: ${enabled ? 'new source hydrates same-level radius four and next floor only' : 'water-edit hydration disabled'}.`)
    return
  }
  if (coralFloorSupportLoss) {
    const dry = at(0, 2)
    const wet = at(0, -2).offset(0, -1, 0)
    const under = p => p.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'known support excavation did not replicate')
    }
    await place('stone', 0, under(dry))
    await clear(under(wet))
    await place('stone', 0, under(wet))
    await place('dead_horn_coral', 1, dry)
    await place('tube_coral_fan', 2, wet)
    assert.ok(prop(dry, 'waterlogged', false) && prop(wet, 'waterlogged', true))
    await clear(under(dry))
    await clear(under(wet))
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual known floors broken below dry plant and wet floor fan (flag ${enabled}).`)
    await wait(() => enabled
      ? have(dry, 'air') && have(wet, 'water') && prop(wet, 'level', 0)
      : have(dry, 'dead_horn_coral') && have(wet, 'tube_coral_fan') && prop(wet, 'waterlogged', true),
    'broken floors did not give each exact coral state')
    console.log(`PASS ${actor.version}: known floor loss removes dry coral and restores one wet source (flag ${enabled}).`)
    return
  }
  if (coralWallFanFixture) {
    const dry = at(0, 2).offset(0, 1, 0)
    const wet = at(0, -2).offset(0, -1, 0)
    const floorFan = at(2, 0)
    const back = p => p.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    if (coralWallSlabFixture) {
      const wall = back(dry)
      await place('stone', 0, wall.offset(0, -2, 0))
      await place('stone', 0, wall.offset(0, -1, 0))
      await place('stone_slab', 0, wall)
      use(wall, 1, [0.5, 1, 0.5])
      await wait(() => have(wall, 'stone_slab') && prop(wall, 'type', 'double') &&
        prop(wall, 'waterlogged', false), 'actual dry double stone slab backing not placed')
    } else {
      actor.bot.chat(`/setblock ${back(dry).x} ${back(dry).y} ${back(dry).z} stone`)
      await wait(() => have(back(dry), 'stone'), 'dry wall fan fixture backing was not placed')
    }
    await place('stone', 0, back(wet))
    await place('stone', 0, floorFan.offset(0, -1, 0))
    await place('tube_coral_fan', 1, floorFan)
    const attach = async (target, family, waterlogged) => {
      actor.bot._client.write('set_creative_slot', {
        slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName[`${family}_coral_fan`].id, 1))
      })
      select(1)
      use(back(target), 5, [1, 0.5, 0.5])
      await wait(() => have(target, `${family}_coral_wall_fan`) &&
        prop(target, 'waterlogged', waterlogged) && prop(target, 'facing', 'east'),
      'actual wall fan facing and water were not replicated')
    }
    await attach(wet, 'brain', true)
    await attach(dry, 'fire', false)
    if (coralWallSupportLoss) {
      // The floor fixture also acts as a control that wall-only support loss stays local.
      for (const fan of [dry, wet]) {
        const pos = back(fan)
        select(4)
        actor.bot._client.write('block_dig', { status: 0, location: pos, face: 5, sequence: ++actor.sequence })
        await wait(() => have(pos, 'air'), 'known wall backing excavation did not replicate')
      }
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual double slab and stone walls broken behind east-facing dry and wet fans (flag ${enabled}).`)
      await wait(() => enabled
        ? have(dry, 'air') && have(wet, 'water') && prop(wet, 'level', 0)
        : have(dry, 'fire_coral_wall_fan') && prop(dry, 'waterlogged', false) &&
          have(wet, 'brain_coral_wall_fan') && prop(wet, 'waterlogged', true),
      'broken walls did not give each exact coral wall fan state')
      assert.ok(have(floorFan, 'tube_coral_fan'), 'unrelated floor fan changed')
      console.log(`PASS ${actor.version}: known wall loss removes dry fan and restores one wet source (flag ${enabled}).`)
      return
    }
    if (coralWallSlabFixture) console.log(`CONTROL ${actor.version}: actual east-facing wall fan mounted on a dry double stone slab (flag ${enabled}).`)
    await sleep(900)
    assert.ok(have(dry, 'fire_coral_wall_fan'), 'wall fan decayed too early')
    if (enabled) {
      await wait(() => have(dry, 'dead_fire_coral_wall_fan') && prop(dry, 'facing', 'east') &&
        prop(dry, 'waterlogged', false), 'dry coral wall fan did not keep its exact facing and state on decay')
    }
    await sleep(4600)
    assert.ok(have(wet, 'brain_coral_wall_fan') && prop(wet, 'waterlogged', true) &&
      have(floorFan, 'tube_coral_fan') && have(dry, enabled ? 'dead_fire_coral_wall_fan' : 'fire_coral_wall_fan'),
    'wet wall fan or dry floor fan changed outside scope')
    console.log(`PASS ${actor.version}: ${enabled ? 'dry wall fan decays with exact facing while wet and floor controls stay live' : 'wall fan decay remains off'}.`)
    return
  }
  if (coralDecayFixture) {
    const dry = at(0, 2).offset(0, Number(coralTopSlabFixture), 0)
    const wet = at(0, -2).offset(0, -1, 0)
    const replaced = at(-2, 0)
    const fullControl = at(2, 0)
    const mounted = coralFanFixture || coralPlantFixture
    const suffix = coralPlantFixture ? '' : coralFanFixture ? '_fan' : '_block'
    const dryName = `tube_coral${suffix}`
    const wetName = `brain_coral${suffix}`
    const replacedName = `horn_coral${suffix}`
    const under = p => p.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    if (coralTopSlabFixture) {
      const floor = under(dry)
      const scaffold = floor.offset(1, 0, 0)
      await place('stone', 0, under(scaffold))
      await place('stone', 0, scaffold)
      const slab = new Item(actor.bot.registry.itemsByName.stone_slab.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36, item: Item.toNotch(slab) })
      select(0)
      use(scaffold, 4, [0, 0.75, 0.5])
      await wait(() => have(floor, 'stone_slab') && both(state =>
        property(state, floor, 'type') === 'top' && property(state, floor, 'waterlogged') === 'false'),
      'actual top-mounted dry stone slab not replicated')
    } else {
      await place('stone', 0, under(dry))
    }
    await place('stone', 0, under(replaced))
    if (mounted) {
      await place('stone', 0, under(fullControl))
      await place('brain_coral_block', 1, fullControl)
    }
    await place(wetName, 1, wet)
    await place(replacedName, 1, replaced)
    await place(dryName, 1, dry)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    if (mounted) assert.ok(prop(wet, 'waterlogged', true) &&
      prop(dry, 'waterlogged', false), 'actual wet/dry mounted coral states were not established')
    actor.bot._client.write('block_dig', { status: 0, location: replaced, face: 1, sequence: ++actor.sequence })
    await wait(() => have(replaced, 'air'), 'scheduled coral fixture replacement did not break')
    await place('stone', 0, replaced)
    if (coralPlantFixture || coralTopSlabFixture) console.log(`CONTROL ${actor.version}: actual dry coral on exact floor and a separate waterlogged control established (flag ${enabled}).`)
    await sleep(900)
    assert.ok(have(dry, dryName), 'dry coral changed before the scheduled window')
    if (enabled) {
      await wait(() => have(dry, `dead_${dryName}`) && (!mounted || prop(dry, 'waterlogged', false)), 'known dry coral did not mature to its exact dead variant')
    }
    await sleep(4600)
    assert.ok(have(wet, wetName) && have(replaced, 'stone') &&
      (!mounted || have(fullControl, 'brain_coral_block')) &&
      have(dry, enabled ? `dead_${dryName}` : dryName),
    'wet coral, replaced coral, or default-off control changed')
    console.log(`PASS ${actor.version}: ${enabled ? 'dry coral dies after delay; wet contact and replaced timers stay correct' : 'dry-coral timer remains disabled'}.`)
    return
  }
  if (scaffoldGroundingFixture) {
    const stone = at(0, 2)
    const anchor = stone.offset(0, 1, 0)
    const arm = anchor.offset(1, 0, 0)
    const other = anchor.offset(-1, 0, 0)
    const lateral = arm.offset(0, 0, 1)
    const below = p => p.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (pos, dist, bottom) => have(pos, 'scaffolding') &&
      prop(pos, 'distance', dist) && prop(pos, 'bottom', bottom) && prop(pos, 'waterlogged', false)
    await place('stone', 0, stone)
    await place('scaffolding', 1, anchor)
    await wait(() => exact(anchor, 0, false), 'grounding fixture anchor did not acquire exact known support')
    const sneak = value => {
      if (actor.legacy) {
        actor.bot._client.write('entity_action', {
          entityId: actor.bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
      } else {
        actor.bot._client.write('player_input', { inputs: { shift: value } })
      }
    }
    sneak(true)
    use(anchor, 5, [1, 0.5, 0.5])
    use(anchor, 4, [0, 0.5, 0.5])
    await wait(() => have(arm, 'scaffolding') && have(other, 'scaffolding'), 'native side placement did not create both controls')
    sneak(false)
    const starting = [arm, other].map(pos => [
      Number(property(actor, pos, 'distance')), property(actor, pos, 'bottom') === 'true'
    ])
    assert.ok(starting.every(([n, bottom]) => (n === 1 && bottom) || (n === 7 && !bottom)),
      'expected known brace or pre-cantilever baseline state')
    await place('stone', 0, below(lateral))
    await place('stone', 0, lateral)
    await sendFence()
    assert.ok(exact(arm, ...starting[0]) && exact(other, ...starting[1]),
      'a sideways stone edit incorrectly grounded scaffolding')
    await place('stone', 0, below(arm))
    await wait(() => enabled ? exact(arm, 0, false) : exact(arm, ...starting[0]),
      'new exact stone directly below the scaffold did not ground and clear the brace')
    await sendFence()
    assert.ok(exact(other, ...starting[1]) && exact(anchor, 0, false), 'grounding changed a separate unsupported cell')
    console.log(`PASS ${actor.version}: ${enabled ? 'new stone floor grounds present dry scaffolding without affecting neighbors' : 'scaffold grounding remains disabled'}.`)
    return
  }
  if (scaffoldCantileverFixture) {
    const stone = at(0, 2)
    const dirt = at(0, -2)
    const anchor = stone.offset(0, 1, 0)
    const unprovedAnchor = dirt.offset(0, 1, 0)
    const arm = anchor.offset(1, 0, 0)
    const unprovedArm = unprovedAnchor.offset(1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (pos, dist, bottom) => have(pos, 'scaffolding') &&
      prop(pos, 'distance', dist) && prop(pos, 'bottom', bottom) && prop(pos, 'waterlogged', false)
    await place('stone', 0, stone)
    await place('dirt', 0, dirt)
    await place('scaffolding', 1, anchor)
    await place('scaffolding', 1, unprovedAnchor)
    await wait(() => exact(anchor, 0, false) && exact(unprovedAnchor, 7, false),
      'known stone-pillar prerequisite or unmodeled root control was not established')
    const sneak = value => {
      if (actor.legacy) {
        actor.bot._client.write('entity_action', {
          entityId: actor.bot.entity.id, actionId: value ? 'start_sneaking' : 'stop_sneaking', jumpBoost: 0
        })
      } else {
        actor.bot._client.write('player_input', { inputs: { shift: value } })
      }
    }
    const add = pos => {
      actor.bot._client.write('set_creative_slot', {
        slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.scaffolding.id, 1))
      })
      select(1)
      use(pos, 5, [1, 0.5, 0.5])
    }
    sneak(true)
    add(unprovedAnchor)
    await wait(() => exact(unprovedArm, 7, false), 'unproved root acquired a supported cantilever state')
    add(anchor)
    await wait(() => exact(arm, enabled ? 1 : 7, enabled), 'crouched side placement did not produce the exact one-step brace')
    sneak(false)
    assert.ok(exact(anchor, 0, false) && have(stone, 'stone') &&
      have(arm.offset(0, -1, 0), 'air') && have(arm.offset(1, 0, 0), 'air'),
      'one-step placement changed anchor, root, air below or next cell')
    if (scaffoldArmRiseFixture) {
      const unprovedRise = unprovedArm.offset(0, 1, 0)
      const rise = arm.offset(0, 1, 0)
      await place('scaffolding', 1, unprovedRise)
      assert.ok(exact(unprovedRise, 7, false), 'unproved root spread vertical support')
      await place('scaffolding', 1, rise)
      console.log(`CONTROL ${actor.version}: actual vertical placement above ${enabled ? 'a distance-one braced arm' : 'an unbraced control'}.`)
      await wait(() => exact(rise, enabled ? 1 : 7, false),
        'vertical step did not inherit exact distance one without a bottom brace')
      assert.ok(exact(arm, enabled ? 1 : 7, enabled) && exact(anchor, 0, false),
        'vertical step overwrote the underlying arm or anchor')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'crouched side scaffold uses exact distance one and a bottom brace' : 'scaffold cantilever remains disabled'}.`)
    return
  }
  if (scaffoldPillarFixture) {
    const stone = at(0, 2)
    const dirt = at(0, -2)
    const scaffold = stone.offset(0, 1, 0)
    const upper = scaffold.offset(0, 1, 0)
    const uncertified = dirt.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const scoped = (pos, distance) => have(pos, 'scaffolding') &&
      prop(pos, 'distance', distance) && prop(pos, 'bottom', false) && prop(pos, 'waterlogged', false)
    const baseName = scaffoldSlabPillarFixture ? 'stone_slab' : 'stone'
    const decoyName = scaffoldSlabPillarFixture ? 'stone_slab' : 'dirt'
    await place(baseName, 0, stone)
    if (scaffoldSlabPillarFixture) {
      use(stone, 1, [0.5, 0.5, 0.5])
      await wait(() => prop(stone, 'type', 'double'), 'actual scaffold base did not merge into double slab')
    }
    await place(decoyName, 0, dirt)
    if (scaffoldSlabPillarFixture) assert.ok(prop(dirt, 'type', 'bottom'), 'negative scaffold bottom slab was not exact')
    await place('scaffolding', 1, scaffold)
    await place('scaffolding', 1, upper)
    await place('scaffolding', 1, uncertified)
    await sendFence()
    assert.ok(scoped(uncertified, 7), 'uncertified base unexpectedly acquired modeled stone support')
    if (scaffoldSlabPillarFixture) console.log(`CONTROL ${actor.version}: actual double slab beneath two placed scaffolds, bottom slab negative.`)
    await wait(() => scoped(scaffold, enabled ? 0 : 7) && scoped(upper, enabled ? 0 : 7),
      'known stone and grounded vertical scaffold did not receive exact distance-zero state')
    assert.ok(have(stone, baseName) && have(dirt, decoyName) && have(upper.offset(0, 1, 0), 'air'),
      'vertical placement changed the wrong block or extended more than one cell')
    console.log(`PASS ${actor.version}: ${enabled ? 'dry grounded scaffold and its vertical neighbor are exact distance zero' : 'scaffold pillar state remains disabled'}.`)
    return
  }
  if (wetAmethystFixture) {
    const wall = at(wetAmethystBoundary ? -1 : 0, 2).offset(0, -1, 0)
    const floor = at(0, -2).offset(0, -1, 0)
    const ceiling = at(-2, 0).offset(0, -1, 0)
    const west = wall.offset(-1, 0, 0)
    if (wetAmethystBoundary) assert.notEqual(wall.x >> 4, west.x >> 4, 'test requires different chunks')
    const opposite = wall.offset(1, 0, 0)
    const below = floor.offset(0, -1, 0)
    const above = ceiling.offset(0, 1, 0)
    const has = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => has(pos, 'air'), 'actual amethyst support was not broken')
    }
    const standalone = [['small_amethyst_bud', wall, west, 5, 'east'],
      ['medium_amethyst_bud', floor, below, 1, 'up'], ['amethyst_cluster', ceiling, above, 0, 'down']]
    if (actor.legacy) {
      assert.ok(standalone.every(([name]) => !actor.bot.registry.itemsByName[name]),
        'legacy must not expose later amethyst items')
      await place('stone', 0, west)
      await mine(west)
      assert.ok(has(wall, 'water') && prop(wall, 'level', 0), 'ordinary stone edit changed neighboring water')
      console.log('PASS 1.16.5: modern amethyst absent and source-water control preserved.')
      return
    }
    if (wetAmethystSlab) {
      await place('stone_slab', 0, west)
      assert.ok(prop(west, 'type', 'bottom'), 'initial known western slab did not have lower geometry')
      select(0)
      use(west, 1, [0.5, 1, 0.5])
      await wait(() => prop(west, 'type', 'double') && prop(west, 'waterlogged', false),
        'native slab did not combine into a dry full face')
    } else {
      await place('stone', 0, west)
    }
    await place('stone', 0, opposite)
    await mine(below)
    await place('stone', 0, below)
    actor.bot.chat(`/setblock ${above.x} ${above.y} ${above.z} stone`)
    await wait(() => has(above, 'stone'), 'ceiling backing did not come into view')
    const unchanged = ([name, pos, , , facing]) => has(pos, name) &&
      prop(pos, 'waterlogged', true) && prop(pos, 'facing', facing)
    for (const [name, pos, support, face, facing] of standalone) {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 37, item: Item.toNotch(item) })
      select(1)
      use(support, face, [face === 5 ? 1 : 0.5, face === 0 ? 0 : face === 1 ? 1 : 0.5, 0.5])
      await wait(() => unchanged([name, pos, support, face, facing]), 'actual wet oriented amethyst was not placed: ' + name)
    }
    await mine(opposite)
    await sendFence()
    assert.ok(standalone.every(unchanged), 'unrelated opposite stone affected submerged amethyst')
    for (const [i, fixture] of standalone.entries()) {
      const [, pos, support] = fixture
      await mine(support)
      await sendFence()
      if (i === 0) console.log(`CONTROL ${actor.version}: all three real wet orientations placed; exact ${wetAmethystSlab ? 'double slab' : 'stone'} wall support removed after opposite control.`)
      await wait(() => enabled ? has(pos, 'water') && prop(pos, 'level', 0) : unchanged(fixture),
        'wet amethyst did not release its source at the exact known backing')
      assert.ok(standalone.slice(i + 1).every(unchanged), 'exact backing break affected an unrelated crystal')
    }
    console.log(`PASS ${actor.version}: exact wet wall/floor/ceiling amethyst known support loss (flag ${enabled}).`)
    return
  }
  if (wetLadderFixture) {
    const wet = at(0, 2).offset(0, -1, 0)
    const dry = at(0, -2)
    const west = pos => pos.offset(-1, 0, 0)
    const east = wet.offset(1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'ladder support fixture did not break')
    }
    const attach = async (target, waterlogged) => {
      actor.bot._client.write('set_creative_slot', {
        slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.ladder.id, 1))
      })
      select(1)
      use(west(target), 5, [1, 0.5, 0.5])
      await wait(() => have(target, 'ladder') && prop(target, 'facing', 'east') &&
        prop(target, 'waterlogged', waterlogged), 'native ladder facing/water state was not replicated')
    }
    if (wetLadderSlab) {
      const wall = west(wet)
      await place('stone_slab', 0, wall)
      use(wall, 1, [0.5, 1, 0.5])
      await wait(() => have(wall, 'stone_slab') && prop(wall, 'type', 'double') &&
        prop(wall, 'waterlogged', false), 'actual dry double slab backing did not form')
    } else {
      await place(wetLadderAndesite ? 'polished_andesite' : 'stone', 0, west(wet))
    }
    await place('stone', 0, east)
    await attach(wet, true)
    actor.bot.chat(`/setblock ${west(dry).x} ${west(dry).y} ${west(dry).z} stone`)
    await wait(() => have(west(dry), 'stone'), 'dry ladder backing did not appear')
    await attach(dry, false)
    await mine(west(dry))
    assert.ok(have(dry, 'ladder') && prop(dry, 'waterlogged', false), 'wet experiment changed the dry input')
    await mine(east)
    await sendFence()
    assert.ok(have(wet, 'ladder') && prop(wet, 'waterlogged', true) &&
      prop(wet, 'facing', 'east'), 'opposite adjacent stone incorrectly released wet ladder')
    await mine(west(wet))
    console.log(`CONTROL ${actor.version}: actual ${wetLadderSlab ? 'double slab' : wetLadderAndesite ? 'polished andesite' : 'stone'} backing broken after opposite-face and dry-ladder controls (flag ${enabled}).`)
    await wait(() => enabled ? have(wet, 'water') && prop(wet, 'level', 0) :
      have(wet, 'ladder') && prop(wet, 'waterlogged', true) && prop(wet, 'facing', 'east'),
      'waterlogged ladder did not restore its source after the exact backing broke')
    console.log(`PASS ${actor.version}: ${enabled ? 'wet east-facing ladder restores source only on western backing break' : 'wet ladder support changes remain disabled'}.`)
    return
  }
  if (wetWallSignFixture) {
    const wet = at(0, 2).offset(0, -1, 0)
    const dry = at(0, -2)
    const west = pos => pos.offset(-1, 0, 0)
    const opposite = wet.offset(1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'wall sign supporting stone did not break')
    }
    const attach = async (target, waterlogged) => {
      actor.bot._client.write('set_creative_slot', {
        slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.oak_sign.id, 1))
      })
      select(1)
      use(west(target), 5, [1, 0.5, 0.5])
      await wait(() => have(target, 'oak_wall_sign') && prop(target, 'facing', 'east') &&
        prop(target, 'waterlogged', waterlogged), 'actual wall sign facing/water state was not replicated')
    }
    await place('stone', 0, west(wet))
    await place('stone', 0, opposite)
    await attach(wet, true)
    actor.bot.chat(`/setblock ${west(dry).x} ${west(dry).y} ${west(dry).z} stone`)
    await wait(() => have(west(dry), 'stone'), 'dry wall sign backing did not appear')
    await attach(dry, false)
    await mine(west(dry))
    assert.ok(have(dry, 'oak_wall_sign') && prop(dry, 'waterlogged', false), 'wet experiment changed the dry input')
    await mine(opposite)
    await sendFence()
    assert.ok(have(wet, 'oak_wall_sign') && prop(wet, 'waterlogged', true) &&
      prop(wet, 'facing', 'east'), 'opposite adjacent stone incorrectly released wet wall sign')
    await mine(west(wet))
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual east-facing waterlogged sign and exact western stone broken, opposite stone was inert.`)
    await wait(() => enabled ? have(wet, 'water') && prop(wet, 'level', 0) : have(wet, 'oak_wall_sign'),
      'waterlogged wall sign did not restore its source after the exact backing broke')
    console.log(`PASS ${actor.version}: exact wet wall sign Stone backing loss (flag ${enabled}).`)
    return
  }
  if (wetCeilingHangingSignFixture) {
    if (actor.legacy) {
      console.log(`SKIP ${actor.version}: ceiling hanging signs do not exist on 1.16.5.`)
      return
    }
    const wet = at(0, 2).offset(0, -1, 0)
    const dry = at(0, -2)
    const roof = pos => pos.offset(0, 1, 0)
    const lateral = wet.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mounted = (pos, wet) => have(pos, 'oak_hanging_sign') && prop(pos, 'waterlogged', wet)
    const breakStone = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 0, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'ceiling sign fixture stone did not break')
      await sendFence()
    }
    const attach = async (target, waterlogged) => {
      actor.bot._client.write('set_creative_slot', { slot: 37,
        item: Item.toNotch(new Item(actor.bot.registry.itemsByName.oak_hanging_sign.id, 1)) })
      select(1)
      use(roof(target), 0, [0.5, 0, 0.5])
      await wait(() => mounted(target, waterlogged), 'actual ceiling hanging sign did not replicate')
    }
    const dryRoof = roof(dry)
    // Seed only support blocks; both signs are placed through the client.
    for (const support of [roof(wet), dryRoof]) {
      actor.bot.chat(`/setblock ${support.x} ${support.y} ${support.z} stone`)
      await wait(() => have(support, 'stone'), 'stone support did not appear')
    }
    await place('stone', 0, lateral)
    await attach(wet, true)
    await attach(dry, false)
    const rotation = property(actor, wet, 'rotation')
    const attached = property(actor, wet, 'attached')
    const wetUnchanged = () => mounted(wet, true) && prop(wet, 'rotation', rotation) &&
      prop(wet, 'attached', attached)
    await breakStone(dryRoof)
    assert.ok(mounted(dry, false), 'wet experiment changed the dry input')
    await breakStone(lateral)
    assert.ok(wetUnchanged(), 'side stone incorrectly released wet ceiling hanging sign')
    await breakStone(roof(wet))
    await wait(() => enabled ? have(wet, 'water') && prop(wet, 'level', 0) : wetUnchanged(),
      'wet ceiling hanging sign did not reflect the configured ceiling support behavior')
    console.log(`PASS ${actor.version}: exact wet ceiling hanging sign stone loss (flag ${enabled}).`)
    return
  }
  if (wetWallHangingSignFixture && !actor.legacy) {
    const sign = at(0, 2).offset(0, -1, 0)
    const west = sign.offset(-1, 0, 0)
    const east = sign.offset(1, 0, 0)
    const side = sign.offset(0, 0, 1)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mounted = () => have(sign, 'oak_wall_hanging_sign') &&
      prop(sign, 'facing', 'north') && prop(sign, 'waterlogged', true)
    const breakStone = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'actual hanging sign backing did not break')
    }
    for (const pos of [west, east, side]) await place('stone', 0, pos)
    actor.bot._client.write('look', { yaw: 0, pitch: 0, flags: { onGround: true, hasHorizontalCollision: false } })
    actor.bot._client.write('set_creative_slot', { slot: 37,
      item: Item.toNotch(new Item(actor.bot.registry.itemsByName.oak_hanging_sign.id, 1)) })
    select(1)
    use(west, 5, [1, 0.5, 0.5])
    await wait(mounted, 'actual waterlogged wall hanging sign did not place between stone ends')
    await breakStone(side)
    await sendFence()
    assert.ok(mounted(), 'off-axis edit removed the wet sign')
    await breakStone(west)
    await sendFence()
    assert.ok(mounted() && have(east, 'stone'), 'removing one of two ends removed the wet sign')
    await breakStone(east)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual wet wall hanging sign stayed attached with one stone end, then its last end was broken.`)
    await wait(() => enabled ? have(sign, 'water') && prop(sign, 'level', 0) : mounted(),
      'wet hanging sign did not return its exact source after loss of the last stone end')
    console.log(`PASS ${actor.version}: only the last exact stone end affects a wet wall hanging sign (flag ${enabled}).`)
    return
  }
  if (wetStandingSignFixture) {
    const wet = at(0, 2).offset(0, -1, 0)
    const floor = wet.offset(0, -1, 0)
    const beside = wet.offset(-1, 0, 0)
    const dry = at(0, -2)
    const dryFloor = dry.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'standing sign fixture support did not break')
    }
    await mine(floor)
    if (wetStandingSignSlab) {
      await place('stone_slab', 0, floor)
      use(floor, 1, [0.5, 1, 0.5])
      await wait(() => have(floor, 'stone_slab') && prop(floor, 'type', 'double') &&
        prop(floor, 'waterlogged', false), 'actual dry double slab floor did not form')
    } else {
      await place('stone', 0, floor)
    }
    await place('stone', 0, beside)
    await place('oak_sign', 1, wet)
    await wait(() => have(wet, 'oak_sign') && prop(wet, 'waterlogged', true),
      'actual placed wet standing sign did not replicate')
    const rotation = property(actor, wet, 'rotation')
    await place('stone', 0, dryFloor)
    await place('oak_sign', 1, dry)
    await wait(() => have(dry, 'oak_sign') && prop(dry, 'waterlogged', false),
      'actual placed dry standing sign did not replicate')
    await mine(dryFloor)
    assert.ok(have(dry, 'oak_sign') && prop(dry, 'waterlogged', false), 'wet experiment changed the dry input')
    await mine(beside)
    await sendFence()
    assert.ok(have(wet, 'oak_sign') && prop(wet, 'waterlogged', true) && prop(wet, 'rotation', rotation),
      'unrelated lateral break changed the exact standing sign')
    await mine(floor)
    console.log(`CONTROL ${actor.version}: actual ${wetStandingSignSlab ? 'double slab' : 'stone'} floor broken after dry/lateral controls (flag ${enabled}).`)
    await wait(() => enabled ? have(wet, 'water') && prop(wet, 'level', 0) :
      have(wet, 'oak_sign') && prop(wet, 'waterlogged', true) && prop(wet, 'rotation', rotation),
      'waterlogged standing sign did not restore its source after the exact floor broke')
    console.log(`PASS ${actor.version}: ${enabled ? 'wet sign restores its exact source after stone floor loss' : 'wet standing sign support remains disabled'}.`)
    return
  }
  if (bucketGrateFixture) {
    if (actor.legacy) {
      assert.ok(!actor.bot.registry.itemsByName.copper_grate)
      console.log(`PASS ${actor.version}: copper grate bucket fixture unsupported by this protocol.`)
      return
    }
    const cells = [[at(2, 0), 'copper_grate'], [at(0, 2), 'waxed_weathered_copper_grate']]
    const control = at(-2, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const exact = wet => cells.every(([pos, name]) => have(pos, name) &&
      both(state => property(state, pos, 'waterlogged') === String(wet)))
    for (const [pos, name] of cells) await place(name, 0, pos)
    await place('stone', 0, control)
    await wait(() => exact(false), 'creative fixture grates were not initially dry')
    const water = new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)
    actor.bot.inventory.updateSlot(42, water)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(water) })
    select(6)
    for (let attempt = 0; attempt < 2; attempt++) {
      for (const [pos] of cells) use(pos, 1, [0.5, 1, 0.5])
      await sendFence()
      await wait(() => exact(enabled), 'water bucket changed the grate finish or missed the flag')
      assert.ok(have(control, 'stone') && cells.every(([pos]) => have(pos.offset(0, 1, 0), 'air')) &&
        actor.bot.inventory.slots[42]?.name === 'water_bucket', 'grate emitted free water or consumed Creative bucket')
    }
    const empty = new Item(actor.bot.registry.itemsByName.bucket.id, 1)
    actor.bot.inventory.updateSlot(42, empty)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(empty) })
    for (let attempt = 0; attempt < 2; attempt++) {
      for (const [pos] of cells) use(pos, 1, [0.5, 1, 0.5])
      use(control, 1, [0.5, 1, 0.5])
      await sendFence()
      await wait(() => exact(false), 'empty bucket changed the grate finish or did not drain it')
      assert.ok(have(control, 'stone') && cells.every(([pos]) => have(pos.offset(0, 1, 0), 'air')) &&
        actor.bot.inventory.slots[42]?.name === 'bucket', 'grate drain changed the control or retained Creative bucket')
    }
    console.log(`PASS ${actor.version}: grate bucket round-trip preserves both finishes and held buckets (flag ${enabled}).`)
    return
  }
  if (bucketChainFixture) {
    const vertical = at(2, 0)
    const horizontal = at(0, 2)
    const backing = horizontal.offset(0, 0, 1)
    const empty = [vertical.offset(0, 1, 0), horizontal.offset(0, 1, 0)]
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const registry = actor.bot.registry.itemsByName
    const verticalName = registry.iron_chain ? 'iron_chain' : 'chain'
    const horizontalName = registry.waxed_weathered_copper_chain ? 'waxed_weathered_copper_chain' : verticalName
    if (actor.version === '1.21.11') assert.equal(horizontalName, 'waxed_weathered_copper_chain')
    const exact = wet => have(vertical, verticalName) && prop(vertical, 'axis', 'y') &&
      prop(vertical, 'waterlogged', wet) && have(horizontal, horizontalName) &&
      prop(horizontal, 'axis', 'z') && prop(horizontal, 'waterlogged', wet)
    await place(verticalName, 0, vertical)
    await place('stone', 1, backing)
    const chain = new Item(registry[horizontalName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(chain) })
    select(2)
    use(backing, 2, [0.5, 0.5, 0])
    await wait(() => exact(false), 'actual chains did not replicate with exact dry axes')
    const water = new Item(registry.water_bucket.id, 1)
    actor.bot.inventory.updateSlot(42, water)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(water) })
    select(6)
    for (let attempt = 0; attempt < 2; attempt++) {
      for (const pos of [vertical, horizontal]) use(pos, 1, [0.5, 1, 0.5])
      await sendFence()
      await wait(() => exact(enabled), 'water bucket changed the chain finish or axis, or missed the flag')
      assert.ok(have(backing, 'stone') && empty.every(pos => have(pos, 'air')) &&
        actor.bot.inventory.slots[42]?.name === 'water_bucket',
      'chain use changed the backing, emitted free water, or consumed Creative bucket')
    }
    console.log(`PASS ${actor.version}: actual bucket use on vertical ${verticalName} and horizontal ${horizontalName} (flag ${enabled}).`)
    return
  }
  if (bucketLanternFixture) {
    const standing = at(2, 0)
    const hanging = at(0, 2)
    const ceiling = hanging.offset(0, 1, 0)
    const control = at(0, -2)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const ceilingName = actor.bot.registry.itemsByName.waxed_oxidized_copper_lantern
      ? 'waxed_oxidized_copper_lantern' : 'soul_lantern'
    const exact = wet => have(standing, 'lantern') && prop(standing, 'hanging', false) &&
      prop(standing, 'waterlogged', wet) && have(hanging, ceilingName) &&
      prop(hanging, 'hanging', true) && prop(hanging, 'waterlogged', wet)
    await place('cauldron', 0, control)
    await place('lantern', 1, standing)
    actor.bot.chat(`/setblock ${ceiling.x} ${ceiling.y} ${ceiling.z} stone`)
    await wait(() => have(ceiling, 'stone'), 'actual hanging lantern support did not place')
    const ceilingItem = new Item(actor.bot.registry.itemsByName[ceilingName].id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(ceilingItem) })
    select(2)
    use(ceiling, 0, [0.5, 0, 0.5])
    await wait(() => exact(false), 'native lanterns did not replicate with exact dry mounts')
    const water = new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)
    actor.bot.inventory.updateSlot(42, water)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(water) })
    const fill = (pos, face, cursor) => { select(6); use(pos, face, cursor) }
    fill(control, 1, [0.5, 1, 0.5])
    await wait(() => have(control, enabled && !actor.legacy ? 'water_cauldron' : 'cauldron') &&
      (enabled ? prop(control, 'level', 3) : !actor.legacy || prop(control, 'level', 0)),
    'ordinary bucket/cauldron control did not match block-use setting')
    fill(standing, 1, [0.5, 1, 0.5])
    fill(hanging, 2, [0.5, 0.5, 0])
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual bucket used on dry standing lantern and hanging ${ceilingName} after cauldron control.`)
    await wait(() => exact(enabled), 'water bucket did not preserve both exact mounts while waterlogging')
    fill(standing, 1, [0.5, 1, 0.5])
    fill(hanging, 2, [0.5, 0.5, 0])
    await sendFence()
    assert.ok(exact(enabled) && have(ceiling, 'stone') &&
      have(standing.offset(0, 1, 0), 'air') && actor.bot.inventory.slots[42]?.name === 'water_bucket',
    'repeat use changed the support, emitted free water, or consumed Creative bucket')
    const empty = new Item(actor.bot.registry.itemsByName.bucket.id, 1)
    actor.bot.inventory.updateSlot(42, empty)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(empty) })
    for (let attempt = 0; attempt < 2; attempt++) {
      fill(standing, 1, [0.5, 1, 0.5])
      fill(hanging, 2, [0.5, 0.5, 0])
      await sendFence()
      await wait(() => exact(false), 'empty bucket did not drain lanterns while preserving both mounts')
      assert.ok(have(ceiling, 'stone') && have(standing.offset(0, 1, 0), 'air') &&
        actor.bot.inventory.slots[42]?.name === 'bucket', 'drain changed support, emitted water, or consumed Creative bucket')
    }
    console.log(`PASS ${actor.version}: lantern bucket round-trip preserves mounts, support and held buckets (flag ${enabled}).`)
    return
  }
  if (wetLanternFixture) {
    const copper = wetCopperLanternFixture && Boolean(actor.bot.registry.itemsByName.waxed_oxidized_copper_lantern)
    const floorName = copper ? 'copper_lantern' : 'lantern'
    const ceilName = copper ? 'waxed_oxidized_copper_lantern' : 'soul_lantern'
    const standing = at(0, 2).offset(0, -1, 0)
    const hanging = at(0, -2).offset(0, -1, 0)
    const dry = at(2, 0)
    const ground = standing.offset(0, -1, 0)
    const ceil = hanging.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'lantern support fixture did not break')
    }
    await mine(ground)
    await place('stone', 0, ground)
    await place(floorName, 1, standing)
    await wait(() => prop(standing, 'waterlogged', true) && prop(standing, 'hanging', false),
      'real standing wet lantern did not appear')
    actor.bot.chat(`/setblock ${ceil.x} ${ceil.y} ${ceil.z} stone`)
    await wait(() => have(ceil, 'stone'), 'wet lantern stone ceiling did not appear')
    actor.bot._client.write('set_creative_slot', {
      slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName[ceilName].id, 1))
    })
    select(1)
    use(ceil, 0, [0.5, 0, 0.5])
    await wait(() => have(hanging, ceilName) && prop(hanging, 'waterlogged', true) &&
      prop(hanging, 'hanging', true), 'real hanging wet soul lantern did not appear')
    await place('stone', 0, dry.offset(0, -1, 0))
    await place('lantern', 1, dry)
    await mine(dry.offset(0, -1, 0))
    assert.ok(have(dry, 'lantern') && prop(dry, 'waterlogged', false), 'wet experiment changed the dry input')
    if (copper) console.log(`CONTROL ${actor.version}: placed both wet copper lanterns natively in their exact orientations.`)
    await mine(ground)
    await wait(() => enabled ? have(standing, 'water') && prop(standing, 'level', 0) : have(standing, floorName),
      'standing waterlogged lantern did not restore one exact water source')
    assert.ok(have(hanging, ceilName) && prop(hanging, 'hanging', true), 'standing support edit also touched hanging lantern')
    await mine(ceil)
    await wait(() => enabled ? have(hanging, 'water') && prop(hanging, 'level', 0) : have(hanging, ceilName),
      'hanging waterlogged lantern did not restore one exact water source')
    console.log(`PASS ${actor.version}: ${enabled ? 'standing and hanging wet lanterns restore source only when their actual mounting block breaks' : 'wet lantern support changes remain disabled'}.`)
    return
  }
  if (seaPickleBucketFixture) {
    const target = at(0, 2)
    const control = at(-2, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (pos, count, wet) => have(pos, 'sea_pickle') && prop(pos, 'pickles', count) && prop(pos, 'waterlogged', wet)
    await place('sea_pickle', 0, control)
    await place('sea_pickle', 0, target)
    use(target, 1)
    await wait(() => exact(target, 2, false) && exact(control, 1, false), 'actual dry pickle stack and control did not form')
    const bucket = new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(bucket) })
    select(2)
    use(target, 1)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual water bucket used on two dry sea pickles after normal stacked placement.`)
    await wait(() => exact(target, 2, enabled), 'native bucket did not fill exactly the existing sea-pickle stack')
    use(target, 1)
    await sendFence()
    assert.ok(exact(target, 2, enabled) && exact(control, 1, false) && have(target.offset(0, 1, 0), 'air'),
      'repeated bucket changed stack count, adjacent pickle or free water')
    actor.bot._client.write('block_dig', { status: 0, location: target, face: 1, sequence: ++actor.sequence })
    await wait(() => enabled ? have(target, 'water') && prop(target, 'level', 0) : have(target, 'air'),
      'pickle removal did not preserve the exact contained source or dry air')
    console.log(`PASS ${actor.version}: direct Creative bucket fills exact sea-pickle stack only when opted in (${enabled}).`)
    return
  }
  if (seaPickleWetFixture) {
    const wet = at(0, 2).offset(0, -1, 0)
    const control = at(-2, 0).offset(0, -1, 0)
    const dry = at(0, -2)
    const stoneBelow = pos => pos.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'sea-pickle floor fixture did not break')
    }
    const addPickle = pos => {
      const item = new Item(actor.bot.registry.itemsByName.sea_pickle.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(item) })
      select(2)
      use(pos, 1, [0.5, 1, 0.5])
    }
    for (const pos of [wet, control]) {
      const material = seaPickleSandFixture && pos.equals(wet) ? 'red_sand' : 'stone'
      await mine(stoneBelow(pos))
      await place(material, 0, stoneBelow(pos))
      await wait(() => have(pos, 'water') && prop(pos, 'level', 0), 'overlying true source was not preserved')
      await place('sea_pickle', 1, pos)
      await wait(() => prop(pos, 'waterlogged', true) && prop(pos, 'pickles', 1), 'sea pickle was not genuinely waterlogged')
    }
    addPickle(wet)
    await wait(() => prop(wet, 'waterlogged', true) && prop(wet, 'pickles', 2), 'wet pickle pair was not established')
    await place('stone', 0, stoneBelow(dry))
    await place('sea_pickle', 1, dry)
    assert.ok(prop(dry, 'waterlogged', false), 'dry comparison pickle was waterlogged')
    await mine(stoneBelow(dry))
    assert.ok(have(dry, 'sea_pickle') && prop(dry, 'waterlogged', false),
      'wet-only support rule changed the dry path')
    await mine(stoneBelow(wet))
    if (seaPickleSandFixture) console.log(`CONTROL ${actor.version}: actual red sand broken below exact two wet sea pickles (flag ${enabled}).`)
    await wait(() => enabled ? have(wet, 'water') && prop(wet, 'level', 0) :
      have(wet, 'sea_pickle') && prop(wet, 'waterlogged', true) && prop(wet, 'pickles', 2),
    'wet pickle support removal did not restore exact source water')
    assert.ok(have(control, 'sea_pickle') && prop(control, 'waterlogged', true) && prop(control, 'pickles', 1),
      'wet support update touched its separately supported neighbor')
    console.log(`PASS ${actor.version}: ${enabled ? 'waterlogged pickle pair restores source on exact floor break; dry and separate wet pickles unchanged' : 'wet sea pickle support updates remain disabled'}.`)
    return
  }
  if (tallSeagrassFloorFixture) {
    const lower = at(0, 2).offset(0, -1, 0)
    const upper = lower.offset(0, 1, 0)
    const floor = lower.offset(0, -1, 0)
    const flank = lower.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, k, v) => both(state => property(state, pos, k) === String(v))
    const exact = (pos, half) => have(pos, 'tall_seagrass') && prop(pos, 'half', half)
    const source = pos => have(pos, 'water') && prop(pos, 'level', 0)
    assert.ok(exact(lower, 'lower') && exact(upper, 'upper') && have(floor, 'dirt') &&
      exact(flank, 'lower') && exact(flank.offset(0, 1, 0), 'upper'), 'exact two tall seagrass pairs required')
    actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
    await wait(() => have(floor, 'air'), 'actual soil beneath tall seagrass did not break')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual soil broken beneath an exact tall seagrass pair (flag ${enabled}).`)
    await wait(() => enabled ? source(lower) && source(upper) : exact(lower, 'lower') && exact(upper, 'upper'),
      'exact rooted tall seagrass did not release its two sources')
    assert.ok(exact(flank, 'lower') && exact(flank.offset(0, 1, 0), 'upper'), 'neighboring intact grass changed')
    console.log(`PASS ${actor.version}: only confirmed tall seagrass pair follows the floor edit (flag ${enabled}).`)
    // Directly breaking either half removes a complete pair and restores
    // both actual sources, independently of the floor-update feature.
    for (const [direct, hitUpper] of [[at(0, -2).offset(0, -1, 0), false], [flank, true]]) {
      const top = direct.offset(0, 1, 0)
      const support = direct.offset(0, -1, 0)
      assert.ok(exact(direct, 'lower') && exact(top, 'upper') && have(support, 'dirt'),
        'direct-half control must begin as an intact rooted pair')
      actor.bot._client.write('block_dig', {
        status: 0, location: hitUpper ? top : direct, face: 1, sequence: ++actor.sequence
      })
      await wait(() => source(direct) && source(top), 'breaking one half did not restore both exact sources')
      await sendFence()
      assert.ok(have(support, 'dirt') && source(direct) && source(top),
        'direct half break changed support or restored sources did not persist')
    }
    console.log(`PASS ${actor.version}: directly breaking either tall seagrass half restores both sources (flag ${enabled}).`)
    return
  }
  if (seagrassFertilizeFixture) {
    const short = at(0, 2).offset(0, -1, 0)
    const covered = at(0, -2).offset(0, -1, 0)
    const above = p => p.offset(0, 1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const source = p => have(p, 'water') && prop(p, 'level', 0)
    assert.ok([short, covered].every(p => source(p) && source(above(p))), 'two exact free-water layers needed')
    const wall = covered.offset(1, 0, 0)
    await place('stone', 0, wall)
    await place('stone', 0, above(wall))
    use(above(wall), 4, [0, 0.5, 0.5])
    await wait(() => have(above(covered), 'stone'), 'actual solid cover did not replace upper water')
    await place('seagrass', 1, covered)
    await place('seagrass', 1, short)
    const fertilizer = new Item(actor.bot.registry.itemsByName.bone_meal.id, 3)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(fertilizer) })
    select(2)
    use(covered, 3, [0.5, 0.5, 1])
    use(short, 1, [0.5, 1, 0.5])
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual bone meal used on native short seagrass under exact upper free source.`)
    await wait(() => enabled
      ? have(short, 'tall_seagrass') && prop(short, 'half', 'lower') &&
          have(above(short), 'tall_seagrass') && prop(above(short), 'half', 'upper')
      : have(short, 'seagrass') && source(above(short)),
    'seagrass fertilization did not publish exactly both halves with the correct opt-in')
    assert.ok(have(covered, 'seagrass') && have(above(covered), 'stone'), 'blocked upper cell or covered short plant changed')
    console.log(`PASS ${actor.version}: exact two-cell Creative seagrass fertilization (flag ${enabled}).`)
    return
  }
  if (seagrassFixture) {
    const plant = at(0, 2).offset(0, -1, 0)
    const magma = at(0, -2).offset(0, -2, 0)
    const bare = at(-2, 0).offset(0, -2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const source = pos => have(pos, 'water') && both(state => property(state, pos, 'level') === '0')
    const hold = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    const dig = pos => actor.bot._client.write('block_dig', {
      status: 0, location: pos, face: 1, sequence: ++actor.sequence
    })
    if (seagrassSandFixture) {
      const floor = plant.offset(0, -1, 0)
      await wait(() => have(floor, 'sand') && source(plant), 'exact sandy floor and overlying free source did not load')
      hold('seagrass', 0)
      use(floor, 1, [0.5, 1, 0.5])
      console.log(`CONTROL ${actor.version}: actual seagrass item used on sand under a verified free source.`)
      await wait(() => have(plant, 'seagrass'), 'real seagrass plant did not replace exact free source over sand')
    } else {
      await place('seagrass', 0, plant)
    }
    dig(plant.offset(0, -1, 0))
    await wait(() => have(plant.offset(0, -1, 0), 'air'), 'seagrass floor did not break')
    if (enabled) {
      await wait(() => source(plant), 'known seagrass floor loss did not restore its level-0 water')
    } else {
      await sendFence()
      assert.ok(have(plant, 'seagrass'), 'default off unexpectedly ran seagrass support updates')
    }
    dig(magma)
    dig(bare)
    await wait(() => have(magma, 'air') && have(bare, 'air'), 'fixture did not expose empty floors')
    await place('magma_block', 1, magma)
    hold('seagrass', 2)
    use(magma, 1, [0.5, 1, 0.5])
    use(bare.offset(0, 1, 0), 1, [0.5, 1, 0.5])
    if (enabled) {
      await sendFence()
      assert.ok(source(magma.offset(0, 1, 0)) && source(bare.offset(0, 1, 0)),
        'unsupported/magma floor consumed source or planted seagrass')
    } else {
      await wait(() => have(magma.offset(0, 1, 0), 'seagrass'), 'default-off magma behavior changed')
      assert.ok(source(bare.offset(0, 1, 0)), 'unsupported floor should stay unchanged')
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'seagrass restores exact source after known floor loss and rejects magma' : 'seagrass support parity remains disabled'}.`)
    return
  }
  if (basaltFixture) {
    const target = at(0, 3).offset(0, -1, 0)
    const ice = target.offset(1, 0, 0)
    const separate = at(-3, 0).offset(0, -1, 0)
    const packed = separate.offset(0, 0, -1)
    const waiting = at(2, 0).offset(0, -1, 0)
    const secondIce = waiting.offset(1, 0, 0)
    const missingSoil = waiting.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, val) => both(state => property(state, pos, key) === String(val))
    const flowing = pos => have(pos, 'lava') && prop(pos, 'level', 3)
    const exactBasalt = pos => have(pos, 'basalt') && prop(pos, 'axis', 'y')
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'did not remove the soil proof cell')
    }
    await wait(() => [target, separate, waiting].every(flowing), 'known flowing lava fixture did not load')
    await place('packed_ice', 0, packed)
    await mine(missingSoil)
    await place('blue_ice', 0, secondIce)
    await sendFence()
    assert.ok(flowing(separate) && flowing(waiting) && flowing(target),
      'packed ice or blue ice without soul soil cooled an out-of-scope flow')
    await place('blue_ice', 0, ice)
    console.log(`CONTROL ${actor.version}: direct blue-ice placement beside known horizontal lava committed.`)
    if (enabled) {
      await wait(() => exactBasalt(target), 'blue ice beside exact flow over soul soil did not produce vertical basalt')
    } else {
      await sendFence()
      assert.ok(flowing(target), 'default-off direct ice placement cooled lava')
    }
    await place('soul_soil', 0, missingSoil)
    if (enabled) {
      await wait(() => exactBasalt(waiting), 'restoring soil directly below known flow did not produce vertical basalt')
    } else {
      await sendFence()
      assert.ok(flowing(waiting), 'default-off soil placement cooled lava')
    }
    assert.ok(have(ice, 'blue_ice') && have(secondIce, 'blue_ice') && flowing(separate),
      'bounded contact changed its catalyst or independent flow')
    console.log(`PASS ${actor.version}: basalt contact follows exact blue ice and soil edits (opt-in ${enabled}).`)
    return
  }
  if (lavaWetSlabFixture) {
    const slab = at(0, 2).offset(0, -1, 0)
    const source = slab.offset(1, 0, 0)
    const diagonal = slab.offset(1, 0, 1)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const lava = pos => have(pos, 'lava') && prop(pos, 'level', 0)
    assert.ok(lava(slab) && lava(source) && lava(diagonal), 'exact lava terrain did not load')
    await place('stone_slab', 0, slab)
    assert.ok(prop(slab, 'type', 'bottom') && prop(slab, 'waterlogged', false) && lava(source),
      'real dry slab interrupted the source control')
    const sky = [slab.x + 0.5, 6, slab.z + 0.5]
    const before = actor.positions
    actor.bot.chat('/tp ' + sky.join(' '))
    await wait(() => actor.positions > before && equal(actor.position, sky), 'missing lava fixture teleport')
    positionPacket(actor, sky, false)
    const flags = actor.legacy ? { onGround: false } :
      { flags: { onGround: false, hasHorizontalCollision: false } }
    const bucket = new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(bucket) })
    select(2)
    actor.bot._client.write('look', { yaw: 0, pitch: 90, ...flags })
    actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 } })
    await wait(() => have(slab, 'stone_slab') && prop(slab, 'waterlogged', true), 'actual downward bucket did not waterlog exact slab')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual bucket just filled exact stone slab beside a genuine lava source.`)
    await wait(() => enabled ? have(source, 'obsidian') : lava(source),
      'new lateral contained water did not cool the exact lava source')
    assert.ok(lava(diagonal) && have(slab, 'stone_slab') && prop(slab, 'waterlogged', true) &&
      prop(slab, 'type', 'bottom'), 'contained-water edit consumed slab or activated unrelated diagonal lava')
    console.log(`PASS ${actor.version}: contained lateral source cools only adjacent lava, preserving slab and diagonal (opt-in ${enabled}).`)
    return
  }
  if (concreteWetCandleFixture) {
    const candle = at(-2, 2)
    const red = candle.offset(1, 0, 0)
    const white = candle.offset(0, 1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    await place('red_concrete_powder', 2, red)
    if (actor.legacy) {
      assert.equal(actor.bot.registry.itemsByName.red_candle, undefined)
      console.log('PASS 1.16.5: native powder control; colored candles unavailable.')
      return
    }
    await place('stone', 0, candle.offset(0, 0, -1))
    await place('stone', 0, candle.offset(0, 1, -1))
    await place('red_candle', 1, candle)
    use(candle, 1)
    await wait(() => prop(candle, 'candles', 2) && prop(candle, 'waterlogged', false), 'real stacked dry candles did not form')
    actor.bot._client.write('set_creative_slot', { slot: 39,
      item: Item.toNotch(new Item(actor.bot.registry.itemsByName.white_concrete_powder.id, 1)) })
    select(3)
    use(candle.offset(0, 1, -1), 3)
    await wait(() => have(white, 'white_concrete_powder'), 'overhead white powder control missing')
    assert.ok(have(red, 'red_concrete_powder'), 'dry candles reacted with their neighbor')
    actor.bot._client.write('set_creative_slot', { slot: 40,
      item: Item.toNotch(new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)) })
    await teleport(actor, [candle.x + 0.5, candle.y, candle.z + 2.5])
    select(4)
    use(candle, 3)
    const exactCandles = () => have(candle, 'red_candle') && prop(candle, 'candles', 2) &&
      prop(candle, 'waterlogged', true) && prop(candle, 'lit', false)
    await wait(exactCandles, 'actual bucket did not waterlog the two candles')
    console.log(`CONTROL ${actor.version}: actual bucket wetted two red candles beside dry red and overhead white powder (flag ${enabled}).`)
    await sendFence()
    await wait(() => have(red, enabled ? 'red_concrete' : 'red_concrete_powder'),
      'water contained in exact candles did not wake the horizontal powder')
    assert.ok(exactCandles() && have(white, 'white_concrete_powder'), 'one-sided contact changed the candles or overhead white powder')
    console.log(`PASS ${actor.version}: wet candle contact honors opt-in without consuming the source (flag ${enabled}).`)
    return
  }
  if (lavaFixture) {
    const wet = at(0, 1).offset(0, -1, 0)
    const source = wet.offset(0, -1, 0)
    const side = wet.offset(1, 0, 0)
    const untouched = source.offset(0, 0, 1)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const hold = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    await wait(() => have(source, 'lava') && prop(source, 'level', lavaFlowing ? 3 : 0) &&
      have(wet, 'water') && prop(wet, 'level', 0), 'lava and water did not load at exact fixture levels')
    hold('stone', 0)
    use(side, 1, [0.5, 1, 0.5])
    await wait(() => have(side, 'stone'), 'could not place a side support without editing lava')
    hold('oak_slab', 1)
    use(side, 4, [0, 0.5, 0.5])
    await wait(() => have(wet, 'oak_slab') && prop(wet, 'waterlogged', true), 'expected a contained water source')
    await sendFence()
    assert.ok(have(source, 'lava'), 'contained water cooled lava')
    actor.bot._client.write('block_dig', { status: 0, location: wet, face: 1, sequence: ++actor.sequence })
    await wait(() => have(wet, 'water') && prop(wet, 'level', 0), 'breaking wet slab did not publish free source')
    if (enabled && !lavaFlowing) {
      await wait(() => have(source, 'obsidian'), 'committed free source above did not cool lava source')
    } else if (enabled && lavaCobble) {
      await wait(() => have(source, 'cobblestone'), 'committed source above did not cool admitted horizontal lava flow')
    } else {
      await sendFence()
      assert.ok(have(source, 'lava') && prop(source, 'level', lavaFlowing ? 3 : 0),
        'disabled or flowing-lava fixture unexpectedly transformed')
    }
    assert.ok(have(untouched, 'lava'), 'unrelated generated contact was activated')
    console.log(`PASS ${actor.version}: ${enabled ? 'opt-in' : 'default-off'} direct lava/water contact (${lavaCobble ? 'horizontal flow to cobblestone' : lavaFlowing ? 'flowing lava negative' : 'source, contained, untouched controls'}).`)
    return
  }
  if (concreteSlabUnderside) {
    const slabName = concreteOakSlabUnderside ? 'oak_slab' : 'stone_slab'
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const hold = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    const cells = [['top', at(0, 2), 'red'], ['bottom', at(-2, 0), 'blue']]
    for (const [half, powder, color] of cells) {
      const slab = powder.offset(0, 1, 0)
      const pillar = powder.offset(1, 0, 0)
      const adjacent = pillar.offset(0, 1, 0)
      await place('stone', 0, pillar)
      await place('stone', 0, adjacent)
      hold(slabName, 1)
      use(adjacent, 4, [0, half === 'top' ? 0.875 : 0.25, 0.5])
      await wait(() => have(slab, slabName) && prop(slab, 'type', half) &&
        prop(slab, 'waterlogged', false), 'actual dry overhang did not form')
      await place(`${color}_concrete_powder`, 2, powder)
    }
    const verify = async ([half, powder, color]) => {
      const slab = powder.offset(0, 1, 0)
      const sky = [slab.x + 0.5, 6.5, slab.z + 0.5]
      const before = actor.positions
      actor.bot.chat('/tp ' + sky.join(' '))
      await wait(() => actor.positions > before && equal(actor.position, sky), 'missing overhang bucket teleport')
      positionPacket(actor, sky, false)
      const flags = actor.legacy ? { onGround: false } :
        { flags: { onGround: false, hasHorizontalCollision: false } }
      hold('water_bucket', 3)
      actor.bot._client.write('look', { yaw: 0, pitch: 90, ...flags })
      actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 } })
      await wait(() => have(slab, slabName) && prop(slab, 'type', half) &&
        prop(slab, 'waterlogged', true), 'actual bucket did not wet exact overhang')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual wet ${half} ${slabName} directly above ${color} powder.`)
      await wait(() => have(powder, enabled && half === 'top' ? `${color}_concrete` : `${color}_concrete_powder`),
        'vertical powder hardening did not respect the exposed underside of the exact slab')
      assert.ok(prop(slab, 'waterlogged', true) && prop(slab, 'type', half), 'contact changed the slab or drained its water')
    }
    await verify(cells[1])
    await verify(cells[0])
    console.log(`PASS ${actor.version}: vertical contained water is exposed under only the top ${slabName} (flag ${enabled}).`)
    return
  }
  if (concreteWetLanternFixture) {
    const fixture = at(-1, 2).offset(0, -1, 0)
    const red = fixture.offset(1, 0, 0)
    const above = fixture.offset(0, 1, 0)
    const seal = [red.offset(1, 0, 0), red.offset(0, 0, 1), red.offset(0, 0, -1)]
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const wetBud = concreteWetAmethystFixture && !actor.legacy
    const source = wetBud ? 'amethyst_cluster' : actor.bot.registry.itemsByName.waxed_oxidized_copper_lantern
      ? 'waxed_oxidized_copper_lantern' : 'lantern'
    if (concreteWetAmethystFixture && actor.legacy) {
      assert.equal(actor.bot.registry.itemsByName.amethyst_cluster, undefined)
    }
    for (const cell of [red, ...seal]) await place('stone', 0, cell)
    await place(source, 1, fixture)
    const sourceIntact = () => have(fixture, source) && prop(fixture, 'waterlogged', true) &&
      (wetBud ? prop(fixture, 'facing', 'up') : prop(fixture, 'hanging', false))
    await wait(sourceIntact, 'actual source-bearing block did not retain the free source in the sealed test pocket')
    select(4)
    actor.bot._client.write('block_dig', { status: 0, location: red, face: 1, sequence: ++actor.sequence })
    await wait(() => have(red, 'air') && seal.every(cell => have(cell, 'stone')),
      'isolated target was not dry and free of all other lateral sources')
    await place('white_concrete_powder', 2, above)
    const powder = new Item(actor.bot.registry.itemsByName.red_concrete_powder.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 39, item: Item.toNotch(powder) })
    select(3)
    use(red.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => have(red, 'red_concrete_powder') || have(red, 'red_concrete'),
      'physical red powder result did not reach both clients')
    console.log(`CONTROL ${actor.version}: genuine red powder placed in the dry pocket beside wet ${source}, with every other side sealed.`)
    await wait(() => have(red, enabled ? 'red_concrete' : 'red_concrete_powder'),
      'only the lateral contained water should react with the exact red powder')
    assert.ok(have(above, 'white_concrete_powder') && sourceIntact(), 'water from below hardened white powder or consumed the contained source')
    console.log(`PASS ${actor.version}: ${enabled ? 'lateral contained water hardens powder without wetting the block above' : 'contained contact remains disabled'}.`)
    return
  }
  if (concreteWetSlabFixture) {
    const slab = at(0, 2)
    const red = slab.offset(1, 0, 0)
    const blue = slab.offset(-1, 0, 0)
    const diagonal = slab.offset(1, 0, 1)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const hold = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    await place('stone_slab', 0, slab)
    await place('red_concrete_powder', 1, red)
    await place('white_concrete_powder', 1, diagonal)
    assert.ok(prop(slab, 'type', 'bottom') && prop(slab, 'waterlogged', false), 'dry real stone slab setup failed')
    const sky = [slab.x + 0.5, 6, slab.z + 0.5]
    const before = actor.positions
    actor.bot.chat('/tp ' + sky.join(' '))
    await wait(() => actor.positions > before && equal(actor.position, sky), 'missing wet slab fixture teleport')
    positionPacket(actor, sky, false)
    const flags = actor.legacy ? { onGround: false } :
      { flags: { onGround: false, hasHorizontalCollision: false } }
    hold('water_bucket', 2)
    actor.bot._client.write('look', { yaw: 0, pitch: 90, ...flags })
    actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: 90 } })
    await wait(() => have(slab, 'stone_slab') && prop(slab, 'waterlogged', true), 'real bucket did not wet exact slab')
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual bucket just waterlogged a dry stone slab beside existing red powder.`)
    await wait(() => have(red, enabled ? 'red_concrete' : 'red_concrete_powder'),
      'new lateral contained water did not harden existing exact red powder')
    hold('blue_concrete_powder', 3)
    use(blue.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    await wait(() => have(blue, enabled ? 'blue_concrete' : 'blue_concrete_powder'),
      'fresh exact blue powder placement did not react to existing contained water')
    assert.ok(have(diagonal, 'white_concrete_powder') && prop(slab, 'type', 'bottom') &&
      prop(slab, 'waterlogged', true), 'diagonal powder or exact water source changed')
    console.log(`PASS ${actor.version}: only lateral contact hardens on either edit order and retains the wet slab (opt-in ${enabled}).`)
    return
  }
  if (concreteFixture) {
    const red = at(0, 2).offset(0, -1, 0)
    const wet = red.offset(-1, 0, 0)
    const blue = at(0, -2).offset(0, -1, 0)
    const white = at(2, 0)
    const support = white.offset(1, 0, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const set = async (pos, name) => {
      actor.bot.chat(`/setblock ${pos.x} ${pos.y} ${pos.z} ${name}`)
      await wait(() => have(pos, name), `fixture could not set ${name}`)
    }
    const hold = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    const dig = pos => actor.bot._client.write('block_dig', {
      status: 0, location: pos, face: 1, sequence: ++actor.sequence
    })
    for (const pos of [red, red.offset(1, 0, 0), red.offset(0, 0, 1), red.offset(0, 0, -1)]) {
      await place('stone', 0, pos)
    }
    // A real source can be contained by placing the slab, then freed by
    // breaking it. In the flowing fixture, leave the original free water.
    if (!concreteFlowing) {
      await place('oak_slab', 0, wet)
      assert.ok(prop(wet, 'waterlogged', true), 'expected contained source fixture')
    }
    dig(red)
    await wait(() => have(red, 'air'), 'could not expose isolated powder placement cell')
    if (concreteFlowing) {
      hold('red_concrete_powder', 1)
      use(red.offset(0, -1, 0), 1, [0.5, 1, 0.5])
      await sendFence()
      console.log(`CONTROL ${actor.version}: genuine powder placement alongside exact free water at level ${concreteWaterLevel}.`)
      await wait(() => have(red, enabled ? 'red_concrete' : 'red_concrete_powder'),
        'lateral free flow did not match opt-in powder hardening')
    } else {
      await place('red_concrete_powder', 1, red)
    }
    if (!concreteFlowing) {
      dig(wet)
      await wait(() => have(wet, 'water') && prop(wet, 'level', 0), 'breaking wet slab did not publish free source')
      if (enabled) {
        await wait(() => have(red, 'red_concrete'), 'committed adjacent source did not harden existing red powder')
      } else {
        await sendFence()
        assert.ok(have(red, 'red_concrete_powder'), 'default off neighbor contact hardened red powder')
      }
    } else {
      assert.ok(have(wet, 'water') && prop(wet, 'level', concreteWaterLevel), 'expected flowing fixture')
    }
    hold('blue_concrete_powder', 2)
    use(blue.offset(0, -1, 0), 1, [0.5, 1, 0.5])
    const blueName = enabled ? 'blue_concrete' : 'blue_concrete_powder'
    await wait(() => have(blue, blueName), 'direct replacement of free source produced wrong blue state')
    await set(support, 'stone')
    hold('white_concrete_powder', 3)
    use(support, 4, [0, 0.5, 0.5])
    await wait(() => have(white, 'white_concrete_powder'), 'liquid only below unexpectedly hardened white powder')
    assert.ok(have(white.offset(0, -1, 0), 'water'))
    console.log(`PASS ${actor.version}: ${enabled ? 'opt-in' : 'default-off'} concrete water contact (${concreteFlowing ? 'free flow and below control' : 'free source and contained/below controls'}).`)
    return
  }
  if (pistonPushFixture) {
    const piston = at(0, 3)
    const head = piston.offset(0, 0, -1)
    const destination = head.offset(0, 0, -1)
    const source = piston.offset(1, 0, 0)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const state = (extended, wall, cargo) => have(piston, 'piston') &&
      prop(piston, 'extended', extended) && have(head, wall) && have(destination, cargo)
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'edit did not clear expected position')
    }
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('piston', 0, piston)
    await place('stone', 1, head)
    await place('dirt', 1, destination)
    await place('redstone_block', 2, source)
    await sendFence()
    assert.ok(state(false, 'stone', 'dirt'), 'occupied destination moved or duplicated stone')
    await clear(source)
    await clear(destination)

    positionPacket(viewer, [destination.x + 0.5, destination.y, destination.z + 0.5], true)
    await sendFence(viewer)
    await place('redstone_block', 2, source)
    await sendFence()
    assert.ok(state(false, 'stone', 'air'), 'piston moved stone into player')
    positionPacket(viewer, [x + 3, 4, 9.5], true)
    if (!enabled) {
      await sendFence(viewer)
      assert.ok(state(false, 'stone', 'air'), 'empty-stroke flag alone moved stone')
      console.log(`PASS ${actor.version}: empty-stroke flag alone cannot move stone.`)
      await clear(source)
      return
    }
    await wait(() => state(true, 'piston_head', 'stone'), 'single push did not conserve stone and show a head')
    assert.ok(prop(head, 'type', 'normal') && have(source, 'redstone_block'))
    await clear(source)
    await wait(() => state(false, 'air', 'stone'), 'retraction erased or pulled the moved stone')
    console.log(`PASS ${actor.version}: opted-in piston moves one stone once, rejects occupied targets, and retracts without pulling.`)
    return
  }
  if (verticalPistonFixture) {
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, val) => both(state => property(state, pos, key) === String(val))
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    const dig = pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
    }
    const clear = async pos => { dig(pos); await wait(() => have(pos, 'air'), 'vertical piston control edit did not clear') }
    for (const [direction, sign, pitch, piston, source] of [
      ['up', 1, 90, at(0, 2), at(1, 2)],
      ['down', -1, -90, at(0, -2).offset(0, 1, 0), at(1, -2).offset(0, 1, 0)]
    ]) {
      const head = piston.offset(0, sign, 0)
      const resting = () => have(piston, 'piston') && prop(piston, 'extended', false) &&
        prop(piston, 'facing', direction)
      const extended = () => have(piston, 'piston') && prop(piston, 'extended', true) &&
        prop(piston, 'facing', direction) && have(head, 'piston_head') &&
        prop(head, 'facing', direction) && prop(head, 'type', 'normal')
      if (sign < 0) {
        await place('stone', 1, head)
        await place('stone', 1, source.offset(0, -1, 0))
      }
      actor.bot._client.write('look', { yaw: 0, pitch, ...ground })
      await place('piston', 0, piston)
      assert.ok(resting(), 'expected an exact upward/downward piston placement')
      if (sign > 0) await place('stone', 1, head)
      await place('redstone_block', 1, source)
      await sendFence()
      assert.ok(resting() && have(head, 'stone'), 'vertical stroke moved a blocked head')
      console.log(`CONTROL ${actor.version}: direct side power reached an exact ${direction} piston with its stone cover intact.`)
      dig(head)
      if (enabled) {
        await wait(extended, `clear vertical ${direction} piston did not publish an expected head`)
        dig(head)
        dig(piston)
        await sendFence()
        assert.ok(extended(), 'ordinary edits split an active vertical base/head pair')
      } else {
        await wait(() => have(head, 'air'), 'blocked-head control did not remove the stone')
        await sendFence()
        assert.ok(resting() && have(head, 'air'), 'vertical piston extended without its own opt-in')
      }
      await clear(source)
      await wait(() => resting() && have(head, 'air'), 'vertical piston did not retract the exact head after source loss')
    }
    console.log(`PASS ${actor.version}: exact empty vertical strokes keep both heads/base reservations (opt-in ${enabled}).`)
    return
  }
  if (emptyPistonFixture) {
    const piston = at(0, stickyEmptyPistonFixture ? 3 : 2)
    const head = piston.offset(0, 0, -1)
    const pull = head.offset(0, 0, -1)
    const pistonName = stickyEmptyPistonFixture ? 'sticky_piston' : 'piston'
    const side = piston.offset(1, 0, 0)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const dig = pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
    }
    const clear = async pos => { dig(pos); await wait(() => have(pos, 'air'), 'edit did not clear block') }
    const extended = () => have(piston, pistonName) && prop(piston, 'extended', true) &&
      have(head, 'piston_head') && prop(head, 'facing', 'north') && prop(head, 'type', stickyEmptyPistonFixture ? 'sticky' : 'normal')
    const resting = () => have(piston, pistonName) && prop(piston, 'extended', false)
    const trySideLever = async () => {
      await place('lever', 1, side)
      assert.ok(prop(side, 'face', 'floor') && prop(side, 'powered', false) && resting() && have(head, 'air'),
        'side lever must start off beside a real resting piston')
      const toggle = () => { select(4); use(side, 1, [0.5, 1, 0.5]) }
      toggle()
      await wait(() => prop(side, 'powered', true), 'actual attached lever did not switch on')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent floor lever powered, front unobstructed before click.`)
      await wait(() => enabled ? extended() : resting() && have(head, 'air'),
        'adjacent side lever did not power the protected empty stroke')
      toggle()
      await wait(() => prop(side, 'powered', false) && resting() && have(head, 'air'),
        'releasing the side lever did not retract the exact piston head')
      if (enabled) {
        toggle()
        await wait(() => prop(side, 'powered', true) && extended(), 'second lever stroke failed')
        await clear(side)
        await wait(() => resting() && have(head, 'air'), 'breaking powered lever left stale piston head')
      }
      console.log(`PASS ${actor.version}: direct side lever routes to piston only with stroke opt-in (${enabled}).`)
    }
    const trySideButton = async () => {
      const name = pistonWoodButtonFixture ? (actor.legacy ? 'spruce_button' : 'cherry_button') : 'stone_button'
      await place(name, 1, side)
      assert.ok(prop(side, 'face', 'floor') && prop(side, 'powered', false) && resting() && have(head, 'air'),
        `${name} must start released beside a real resting piston`)
      select(4)
      use(side, 1, [0.5, 1, 0.5])
      await wait(() => prop(side, 'powered', true), `actual attached ${name} never pressed`)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent ${name} pressed, exact empty front and resting setup.`)
      await wait(() => enabled ? extended() : resting() && have(head, 'air'),
        `adjacent pressed ${name} did not supply the exact opted-in stroke`)
      await wait(() => prop(side, 'powered', false) && resting() && have(head, 'air'),
        'button pulse expiry did not retract the exact piston head')
    }
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place(pistonName, 0, piston)
    assert.ok(resting() && prop(piston, 'facing', 'north'), 'wrong piston fixture facing')
    if (pistonTorchFixture) {
      await place('torch', 3, side)
      await sendFence()
      assert.ok(resting() && have(head, 'air'), 'ordinary torch unexpectedly drove the piston')
      await clear(side)
      await place('redstone_torch', 3, side)
      assert.ok(prop(side, 'lit', true), 'adjacent redstone torch was not visibly lit')
      await sendFence()
      await wait(() => enabled ? extended() : resting() && have(head, 'air'),
        'lit redstone torch did not produce the expected experimental stroke')
      await clear(side)
      await wait(() => resting() && have(head, 'air'), 'removing torch left a stale piston head')
      console.log(`PASS ${actor.version}: direct redstone torch output strokes and retracts only when opted in (flag ${enabled}).`)
      return
    }
    if (pistonRepeaterFixture) {
      // The first powered repeater is perpendicular; its direct source is diagonal to the piston.
      const wrongInput = side.offset(0, 0, -1)
      await place('repeater', 2, side)
      assert.ok(prop(side, 'facing', 'north') && prop(side, 'powered', false))
      await place('redstone_block', 1, wrongInput)
      await wait(() => prop(side, 'powered', true), 'wrong-facing physical repeater did not power')
      await sendFence()
      assert.ok(resting() && have(head, 'air'), 'perpendicular repeater wrongly drove piston')
      await clear(wrongInput)
      await wait(() => prop(side, 'powered', false), 'wrong-facing repeater did not release')
      await clear(side)

      actor.bot._client.write('look', { yaw: 90, pitch: 0, ...ground })
      await place('repeater', 2, side)
      assert.ok(prop(side, 'facing', 'east') && prop(side, 'powered', false))
      for (const delay of [2, 3, 4]) {
        select(4)
        use(side, 1, [0.5, 1, 0.5])
        await wait(() => prop(side, 'delay', delay), 'aimed repeater delay was not set')
      }
      const input = side.offset(1, 0, 0)
      await place('lever', 3, input)
      const toggle = () => { select(4); use(input, 1, [0.5, 1, 0.5]) }
      const transitions = states.map(() => [])
      for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_prev, next) => {
        if (next?.position.equals(piston) && next.name === 'piston') {
          transitions[i].push(String(next.getProperties().extended))
        }
      })
      for (const count of [1, 2]) {
        toggle()
        await wait(() => prop(input, 'powered', true), 'actual lever did not activate')
        assert.ok(prop(side, 'powered', false) && resting() && have(head, 'air'),
          'piston stroked before the committed repeater output')
        await wait(() => prop(side, 'powered', true), 'aimed repeater did not commit delayed rise')
        console.log(`CONTROL ${actor.version}: actual delayed aimed output near free piston head (flag ${enabled}, edge ${count}).`)
        await wait(() => enabled ? extended() : resting() && have(head, 'air'),
          'aimed delayed repeater did not cause protected empty stroke')
        toggle()
        await wait(() => prop(side, 'powered', false) && resting() && have(head, 'air'),
          'committed repeater fall did not retract the whole piston pair')
      }
      await sendFence()
      for (const changes of transitions) assert.deepEqual(changes, enabled ? ['true', 'false', 'true', 'false'] : [])
      console.log(`PASS ${actor.version}: delayed repeater edges drive only the aimed protected stroke (flag ${enabled}).`)
      return
    }
    if (pistonWeightedPlateFixture) {
      await place('light_weighted_pressure_plate', 1, side)
      assert.ok(prop(side, 'power', 0) && resting() && have(head, 'air'))
      const plateCenter = [side.x + 0.5, side.y, side.z + 0.5]
      const strokes = states.map(() => [])
      for (const [i, state] of states.entries()) state.bot.on('blockUpdate', (_prev, next) => {
        if (next?.position.equals(piston) && next.name === 'piston') {
          strokes[i].push(String(next.getProperties().extended))
        }
      })
      positionPacket(viewer, plateCenter, true)
      await wait(() => prop(side, 'power', 1), 'first real player did not supply weighted strength 1')
      console.log(`CONTROL ${actor.version}: actual adjacent weighted plate reached 1 with a free head (flag ${enabled}).`)
      await wait(() => enabled ? extended() : resting() && have(head, 'air'),
        'strength 1 did not supply the exact opted-in stroke')
      positionPacket(actor, plateCenter, true)
      await wait(() => prop(side, 'power', 2), 'second real player did not supply weighted strength 2')
      assert.ok(enabled ? extended() : resting())
      positionPacket(actor, anchor, true)
      await wait(() => prop(side, 'power', 1), 'leaving one player did not restore weighted strength 1')
      assert.ok(enabled ? extended() : resting())
      positionPacket(viewer, [x + 3, 4, 9.5], true)
      await wait(() => prop(side, 'power', 0) && resting() && have(head, 'air'),
        'final release did not retract the whole piston pair')
      await sendFence()
      for (const transitions of strokes) assert.deepEqual(transitions, enabled ? ['true', 'false'] : [])
      console.log(`PASS ${actor.version}: real weighted plate 1→2→1→0 drives one protected stroke (flag ${enabled}).`)
      return
    }
    if (pistonPlateFixture) {
      await place('stone_pressure_plate', 1, side)
      assert.ok(prop(side, 'powered', false) && resting() && have(head, 'air'))
      for (const count of [1, 2]) {
        positionPacket(viewer, [side.x + 0.5, side.y, side.z + 0.5], true)
        await wait(() => prop(side, 'powered', true), 'actual player did not press adjacent stone plate')
        console.log(`CONTROL ${actor.version}: actual adjacent stone plate pressed; free piston head (flag ${enabled}, edge ${count}).`)
        await wait(() => enabled ? extended() : resting() && have(head, 'air'),
          'adjacent pressure plate did not supply the exact opted-in stroke')
        positionPacket(viewer, [x + 3, 4, 9.5], true)
        await wait(() => prop(side, 'powered', false) && resting() && have(head, 'air'),
          'scheduled plate release did not retract the whole piston pair')
      }
      console.log(`PASS ${actor.version}: real side plate drives only the scheduled protected empty stroke (flag ${enabled}).`)
      return
    }
    await place('redstone_block', 1, head)
    await sendFence()
    assert.ok(resting() && have(head, 'redstone_block'), 'front source incorrectly extended or moved')
    await clear(head)
    await place('stone', 1, head)
    await place('redstone_block', 1, side)
    await sendFence()
    assert.ok(resting() && have(head, 'stone'), 'obstructed piston changed a full block')
    await clear(side)
    await clear(head)
    if (stickyEmptyPistonFixture) {
      await place('stone', 1, pull)
      await place('redstone_block', 1, side)
      await sendFence()
      assert.ok(resting() && have(head, 'air') && have(pull, 'stone'),
        'sticky empty subset operated with a nonempty pull cell')
      await clear(side)
      await clear(pull)
    }

    positionPacket(viewer, [head.x + 0.5, head.y, head.z + 0.5], true)
    await sendFence(viewer)
    await place('redstone_block', 1, side)
    await sendFence()
    assert.ok(resting() && have(head, 'air'), 'piston extended into player')
    positionPacket(viewer, [x + 3, 4, 9.5], true)
    if (!enabled) {
      await sendFence(viewer)
      assert.ok(resting() && have(head, 'air'), 'default off piston extended')
      if (pistonLeverFixture || pistonButtonFixture) {
        await clear(side)
        if (pistonLeverFixture) await trySideLever()
        if (pistonButtonFixture) await trySideButton()
      }
      console.log(`PASS ${actor.version}: empty stroke remains disabled.`)
      return
    }
    if (stickyEmptyPistonFixture) console.log(`CONTROL ${actor.version}: actual sticky base, known empty head/pull cells and an adjacent redstone source.`)
    await wait(extended, 'clear powered piston did not publish an expected head')
    if (stickyEmptyPistonFixture) {
      actor.bot._client.write('set_creative_slot', { slot: 38,
        item: Item.toNotch(new Item(actor.bot.registry.itemsByName.stone.id, 1)) })
      select(2)
      use(pull.offset(0, -1, 0), 1, [0.5, 1, 0.5])
      await sendFence()
      assert.ok(extended() && have(pull, 'air'), 'extended sticky stroke lost its empty pull reservation')
    }
    dig(head)
    dig(piston)
    await sendFence()
    assert.ok(extended(), 'ordinary edits split an active base/head pair')
    await clear(side)
    await wait(() => resting() && have(head, 'air'), 'piston did not retract the exact head on source loss')
    if (pistonLeverFixture) await trySideLever()
    if (pistonButtonFixture) await trySideButton()
    console.log(`PASS ${actor.version}: empty piston stroke extends and retracts as a protected pair; blocked front unchanged.`)
    return
  }
  if (noteRepeaterFixture) {
    const note = at(0, 2)
    const aimed = note.offset(-1, 0, 0)
    const aimedSource = aimed.offset(-1, 0, 0)
    const wrong = note.offset(1, 0, 0)
    const wrongSource = wrong.offset(0, 0, -1)
    const bypass = note.offset(0, 0, -1)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    await place('note_block', 0, note)
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('repeater', 2, wrong)
    actor.bot._client.write('look', { yaw: -90, pitch: 0, ...ground })
    await place('repeater', 2, aimed)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    assert.ok(prop(aimed, 'facing', 'west') && prop(wrong, 'facing', 'north'), 'wrong repeater direction')
    const heard = states.map(() => [])
    for (const [index, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.harp') {
            heard[index].push(event)
          }
        })
      }
    }
    const exact = (powered, count) => prop(note, 'powered', powered) && prop(note, 'note', 0) &&
      heard.every(events => events.length === count)
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, pos)?.name === 'air'), 'source removal missing')
    }
    await place('redstone_block', 3, wrongSource)
    await wait(() => prop(wrong, 'powered', enabled), 'off-axis control is not in expected state')
    await sendFence()
    assert.ok(exact(false, 0), 'off-axis repeater played a note')
    await place('redstone_block', 3, aimedSource)
    await wait(() => prop(aimed, 'powered', enabled), 'aimed repeater did not power')
    await sendFence()
    assert.ok(exact(enabled, enabled ? 1 : 0), 'scheduled aimed repeater did not play exactly one note')
    await place('redstone_block', 3, bypass)
    await clear(aimedSource)
    await wait(() => prop(aimed, 'powered', false), 'aimed repeater did not release')
    await sendFence()
    assert.ok(exact(true, 1), 'direct bypass did not hold note latch without duplicate sound')
    await clear(bypass)
    await sendFence()
    assert.ok(exact(false, 1), 'final source loss did not clear the note silently')
    await place('redstone_block', 3, aimedSource)
    await wait(() => prop(aimed, 'powered', enabled), 'fresh repeater edge did not power')
    await sendFence()
    assert.ok(exact(enabled, enabled ? 2 : 1), 'fresh repeater edge did not retrigger note')
    assert.ok(heard.every(events => events.every(event => event.pitch === Math.fround(0.5))))
    console.log(`PASS ${actor.version}: only aimed scheduled repeater edges play note; direct bypass preserves latch (flag ${enabled}).`)
    return
  }
  if (noteTorchFixture) {
    const support = at(0, 2)
    const torch = support.offset(0, 1, 0)
    const noteBase = support.offset(1, 0, 0)
    const note = noteBase.offset(0, 1, 0)
    const control = support.offset(0, 0, -1)
    await place('stone', 0, support)
    await place('dirt', 0, noteBase)
    const mountedLever = new Item(actor.bot.registry.itemsByName.lever.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 38, item: Item.toNotch(mountedLever) })
    select(2)
    use(support, 2, [0.5, 0.5, 0])
    await wait(() => both(state => block(state, control)?.name === 'lever' &&
      property(state, control, 'facing') === 'north' && property(state, control, 'face') === 'wall'),
    'lever did not attach to torch support')
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const toggle = async value => {
      select(4)
      use(control, 1)
      await wait(() => prop(control, 'powered', value), 'lever did not toggle')
      await wait(() => prop(torch, 'lit', !enabled || !value), 'scheduled torch state did not follow mount')
      await sendFence()
    }
    select(4)
    use(control, 1)
    await wait(() => prop(control, 'powered', true), 'lever did not power first')
    await place('redstone_torch', 0, torch)
    await wait(() => prop(torch, 'lit', !enabled), 'initial mounted torch state wrong')
    await place('note_block', 0, note)
    const heard = states.map(() => [])
    for (const [index, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.harp') {
            heard[index].push(event)
          }
        })
      }
    }
    const exact = (powered, count) => prop(note, 'powered', powered) && prop(note, 'note', 0) &&
      heard.every(events => events.length === count)
    assert.ok(exact(false, 0), 'note powered before torch rose or despite flag')
    for (let n = 1; n <= 2; n++) {
      await toggle(false)
      assert.ok(exact(enabled, enabled ? n : 0), 'scheduled torch rise did not play exactly one unchanged note')
      await toggle(true)
      assert.ok(exact(false, enabled ? n : 0), 'torch falling edge played/replayed or failed to reset note')
    }
    for (const events of heard) {
      if (enabled) assert.ok(events.every(event => event.pitch === Math.fround(0.5)))
    }
    console.log(`PASS ${actor.version}: mounted torch drives two scheduled note rises and no falling sounds (flag ${enabled}).`)
    return
  }
  if (poweredLeverSupportFixture) {
    const lever = at(0, 2)
    const actual = lever.offset(-1, 0, 0)
    const opposite = lever.offset(1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'active lever proof backing was not removed')
    }
    await place('stone', 0, actual)
    await place('stone', 0, opposite)
    actor.bot._client.write('set_creative_slot', {
      slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.lever.id, 1))
    })
    select(1)
    use(actual, 5, [1, 0.5, 0.5])
    await wait(() => have(lever, 'lever') && prop(lever, 'face', 'wall') &&
      prop(lever, 'facing', 'east') && prop(lever, 'powered', false), 'real eastern wall-lever mount did not replicate')
    select(4)
    use(lever, 2, [0.5, 0.5, 0])
    await wait(() => prop(lever, 'powered', true), 'real lever did not switch on')
    await mine(opposite)
    assert.ok(have(lever, 'lever') && prop(lever, 'powered', true), 'opposite stone removed the powered lever')
    await mine(actual)
    await wait(() => enabled ? have(lever, 'air') : have(lever, 'lever'),
      'exact mount break did not remove the authoritative powered lever')
    await sendFence()
    assert.ok(enabled ? have(lever, 'air') : prop(lever, 'powered', true),
      'known support edit did not leave the authoritative expected lever state')
    console.log(`PASS ${actor.version}: ${enabled ? 'exact mount break removes an active lever' : 'active lever support patch remains disabled'}.`)
    return
  }
  if (poweredButtonSupportFixture) {
    const buttonName = spruceButtonSupportFixture ? 'spruce_button' : 'oak_button'
    const mount = at(0, 2)
    const button = poweredButtonSlabFixture ? mount.offset(0, 1, 0) : mount
    const actual = poweredButtonSlabFixture ? mount : button.offset(-1, 0, 0)
    const opposite = button.offset(1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const mine = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'active button proof backing was not removed')
    }
    if (poweredButtonSlabFixture) {
      const back = actual.offset(-1, 0, 0)
      await place('stone', 0, back)
      await place('stone_slab', 1, at(2, 0))
      use(back, 5, [1, 0.85, 0.5])
      await wait(() => have(actual, 'stone_slab') && prop(actual, 'type', 'top') &&
        prop(actual, 'waterlogged', false), 'real upper stone slab did not replicate')
      await mine(back)
      await place('stone', 0, opposite.offset(0, -1, 0))
    } else {
      await place('stone', 0, actual)
    }
    await place('stone', 0, opposite)
    actor.bot._client.write('set_creative_slot', {
      slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName[buttonName].id, 1))
    })
    select(1)
    if (poweredButtonSlabFixture) use(actual, 1, [0.5, 1, 0.5])
    else use(actual, 5, [1, 0.5, 0.5])
    await wait(() => have(button, buttonName) &&
      prop(button, 'face', poweredButtonSlabFixture ? 'floor' : 'wall') &&
      (poweredButtonSlabFixture || prop(button, 'facing', 'east')) &&
      prop(button, 'powered', false), 'real mounted button did not replicate')
    select(4)
    use(button, 2, [0.5, 0.5, 0])
    await wait(() => prop(button, 'powered', true), 'real button press did not enter the timed state')
    await mine(opposite)
    assert.ok(have(button, buttonName) && prop(button, 'powered', true), 'opposite stone removed the still-pressed button')
    if (poweredButtonSlabFixture) console.log(`CONTROL ${actor.version}: real button pressed before exact upper slab removal.`)
    await mine(actual)
    await wait(() => enabled ? have(button, 'air') : have(button, buttonName),
      'exact mount break did not remove the authoritative still-pressed button')
    if (enabled) {
      if (poweredButtonSlabFixture) await place('stone', 0, actual)
      await place('stone', 0, button)
      await sleep(1750)
      assert.ok(have(button, 'stone'), 'old timed release replayed into the later stone')
    } else {
      await wait(() => prop(button, 'powered', false), 'default-off button did not retain its regular release')
    }
    if (spruceButtonSupportFixture) console.log(`PASS ${actor.version}: pressed spruce button exact backing (opt-in ${enabled}).`)
    console.log(`PASS ${actor.version}: ${enabled ? 'actual mount break removes pressed button and leaves the replacement after original deadline' : 'active button support patch remains disabled'}.`)
    return
  }
  if (flatRailFixture) {
    const first = at(0, 3).offset(0, 1, 0)
    const center = first.offset(1, 0, 0)
    const tip = center.offset(0, 0, -1)
    const fourth = first.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const shape = (pos, value) => have(pos, 'rail') &&
      both(state => property(state, pos, 'shape') === value)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    const rail = async pos => {
      actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
      await place('rail', 1, pos)
    }
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'ordinary rail was not removed')
    }
    for (const pos of [first, center, tip, fourth]) {
      await place('stone', 0, pos.offset(0, -1, 0))
    }
    await rail(first)
    assert.ok(shape(first, 'north_south'), 'lone rail did not use player orientation')
    await rail(center)
    console.log(`CONTROL ${actor.version}: two real adjacent dry rails placed with forward yaw.`)
    await sendFence()
    const pair = enabled ? 'east_west' : 'north_south'
    await wait(() => shape(first, pair) && shape(center, pair),
      'same-height adjacent rails did not align both ends')
    await rail(tip)
    await sendFence()
    await wait(() => shape(first, pair) && shape(center, enabled ? 'north_west' : pair) && shape(tip, 'north_south'),
      'isolated L did not acquire its exact corner and reciprocal ends')
    await rail(fourth)
    await sendFence()
    assert.ok(shape(fourth, 'north_south') && shape(center, enabled ? 'north_west' : pair),
      'an oversized rail group was partly reshaped')
    await mine(fourth)
    await mine(tip)
    await sendFence()
    assert.ok(shape(first, pair) && shape(center, enabled ? 'north_west' : pair),
      'removal unexpectedly reconciled survivors outside the placement-only option')
    console.log(`PASS ${actor.version}: bounded rail placement pair/corner, isolated yaw and oversized-group controls (opt-in ${enabled}).`)
    return
  }
  if (doorFloorFixture) {
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const fixtures = [
      { name: copperDoorFloorFixture && !actor.legacy ? 'waxed_exposed_copper_door' : 'oak_door', support: at(0, 2) },
      { name: 'iron_door', support: at(2, 0) }
    ].map(({ name, support }) => ({
      name, support, lower: support.offset(0, 1, 0), upper: support.offset(0, 2, 0)
    }))
    const intact = ({ name, lower, upper }) => have(lower, name) && have(upper, name) &&
      both(state => property(state, lower, 'half') === 'lower' && property(state, upper, 'half') === 'upper')
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'expected real support edit did not commit')
    }
    for (const { name, support, lower, upper } of fixtures) {
      if (doorSlabFloorFixture) {
        await place('stone_slab', 0, support)
        use(support, 1, [0.5, 0.5, 0.5])
        await wait(() => both(state => property(state, support, 'type') === 'double' &&
          property(state, support, 'waterlogged') === 'false'), 'actual door floor did not merge into dry double slab')
      } else {
        await place('stone', 0, support)
      }
      await place(name, 1, lower, upper)
    }
    const flank = fixtures[0].support.offset(-1, 0, 0)
    if (!diodeSlabFloorFixture) await place('stone', 0, flank)
    await mine(flank)
    assert.ok(fixtures.every(intact), 'unrelated side block removed a door')
    for (const [i, fixture] of fixtures.entries()) {
      await mine(fixture.support)
      console.log(`CONTROL ${actor.version}: direct ${doorSlabFloorFixture ? "double stone slab" : "stone"} floor below an exact ${fixture.name} broke.`)
      await sendFence()
      if (enabled) {
        await wait(() => have(fixture.lower, 'air') && have(fixture.upper, 'air'),
          `exact floor loss left part of ${fixture.name}`)
      } else {
        assert.ok(intact(fixture), 'door lost its floor without opt-in')
      }
      assert.ok(fixtures.slice(i + 1).every(intact), 'floor loss removed an independent door')
    }
    console.log(`PASS ${actor.version}: only the exact broken stone floor affects both door halves (opt-in ${enabled}).`)
    return
  }
  if (railPowerFixture) {
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, val) => both(state => property(state, pos, key) === String(val))
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'powered-rail edit did not commit')
    }
    if (railPowerPairFixture || railPowerTripleFixture) {
      const length = railPowerTripleFixture ? 3 : 2
      for (const [name, floor] of [['powered_rail', at(-2, 1)], ['activator_rail', at(2, 1)]]) {
        const first = floor.offset(0, 1, 0)
        const rails = Array.from({ length }, (_, i) => first.offset(0, 0, i))
        const source = first.offset(0, 0, -1)
        const diagonal = source.offset(0, 0, -1).offset(1, 0, 1)
        for (const pos of [...rails, source, diagonal]) await place('stone', 0, pos.offset(0, -1, 0))
        actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
        for (const rail of rails) await place(name, 0, rail)
        const exact = powered => rails.every(pos =>
          have(pos, name) && prop(pos, 'shape', 'north_south') && prop(pos, 'powered', powered))
        await place('redstone_block', 1, diagonal)
        await sendFence()
        assert.ok(exact(false), 'diagonal-only source powered a rail line')
        await place('redstone_block', 1, source)
        await sendFence()
        console.log(`CONTROL ${actor.version}: actual adjacent source touches one end of ${length} aligned dry ${name} tracks.`)
        await wait(() => exact(enabled), 'aligned rails did not share one adjacent source')
        await mine(source)
        await wait(() => exact(false), 'the line retained power after last actual source loss')
        assert.ok(have(diagonal, 'redstone_block'), 'unrelated diagonal control source changed')
        if (railLineSwitchFixture) {
          for (const switchName of ['lever', 'oak_button']) {
            await place(switchName, 1, source)
            assert.ok(have(source, switchName) && prop(source, 'face', 'floor') &&
              prop(source, 'powered', false) && exact(false), 'floor switch did not start inactive')
            const click = () => { select(4); use(source, 1, [0.5, 1, 0.5]) }
            click()
            await wait(() => prop(source, 'powered', true) && exact(enabled),
              `${switchName} did not share the selected state across both ${name} tracks`, 1000)
            if (switchName === 'lever') click()
            await wait(() => prop(source, 'powered', false) && exact(false),
              `${switchName} release did not clear both ${name} tracks`)
            console.log(`PASS ${actor.version}: ${switchName} press/release on both ${name} tracks (opt-in ${enabled}).`)
            await mine(source)
          }
        }
        if (railPowerTripleFixture) {
          const fourth = first.offset(0, 0, length)
          await place('stone', 0, fourth.offset(0, -1, 0))
          await place(name, 0, fourth)
          await place('redstone_block', 1, source)
          await sendFence()
          assert.ok(exact(false) && have(fourth, name) &&
            prop(fourth, 'shape', 'north_south') && prop(fourth, 'powered', false),
          'four rails exceeded the admitted direct-power bound')
        }
      }
      console.log(`PASS ${actor.version}: ${length} same-kind rails share one direct source without latching (opt-in ${enabled}).`)
      return
    }
    for (const [name, floor] of [['powered_rail', at(-2, 3)], ['activator_rail', at(2, 2)]]) {
      const rail = floor.offset(0, 1, 0)
      const first = rail.offset(0, 0, -1)
      const second = rail.offset(1, 0, 0)
      const diagonal = second.offset(0, 0, 1)
      for (const supporting of [floor, first.offset(0, -1, 0), second.offset(0, -1, 0), diagonal.offset(0, -1, 0)]) {
        await place('stone', 0, supporting)
      }
      actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
      await place(name, 0, rail)
      const exact = on => have(rail, name) && prop(rail, 'shape', 'north_south') && prop(rail, 'powered', on)
      assert.ok(exact(false), 'real flat powered/activator rail did not replicate')
      await place('redstone_block', 1, diagonal)
      await sendFence()
      assert.ok(exact(false), 'nonadjacent redstone incorrectly powered the rail')
      await place('redstone_block', 1, first)
      console.log(`CONTROL ${actor.version}: direct redstone beside a real dry ${name} committed.`)
      await sendFence()
      await wait(() => exact(enabled), 'known adjacent redstone did not power the isolated dry rail')
      await place('redstone_block', 1, second)
      await mine(first)
      await sendFence()
      assert.ok(exact(enabled), 'one redundant source break changed rail geometry or power')
      await mine(second)
      await wait(() => exact(false), 'last direct source loss did not unpower the rail')
      if (railButtonFixture) {
        await place('oak_button', 1, first)
        assert.ok(prop(first, 'face', 'floor') && prop(first, 'powered', false) && exact(false))
        const tap = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
        tap()
        await wait(() => prop(first, 'powered', true), 'actual attached button did not press')
        console.log(`CONTROL ${actor.version}: actual adjacent floor button commits powered beside dry ${name}.`)
        await wait(() => prop(first, 'powered', true) && exact(enabled), 'timed button did not power exact isolated rail', 1000)
        await wait(() => prop(first, 'powered', false) && exact(false), 'ordinary button timer did not release its rail')
        await mine(first)
      }
      if (railLeverFixture) {
        await place('lever', 1, first)
        assert.ok(prop(first, 'face', 'floor') && prop(first, 'powered', false) && exact(false))
        const toggle = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
        toggle()
        await wait(() => prop(first, 'powered', true), 'actual attached lever did not switch on')
        console.log(`CONTROL ${actor.version}: real powered floor lever beside a dry ${name} after ordinary source checks.`)
        await wait(() => exact(enabled), 'adjacent pressed lever did not power the dry rail')
        toggle()
        await wait(() => prop(first, 'powered', false) && exact(false),
          'actual adjacent lever release did not clear the rail state')
        await mine(first)
      }
      await place('redstone_block', 1, first)
      await wait(() => exact(enabled), 'rail did not return to selected powered state')
      await mine(floor)
      await sendFence()
      if (enabled) assert.ok(have(rail, 'air'), 'powered rail floated after its exact floor was removed')
      else assert.ok(exact(false), 'default-off rail support behavior changed')
      assert.ok(have(first, 'redstone_block') && have(diagonal, 'redstone_block'))
    }
    console.log(`PASS ${actor.version}: both isolated powered rail families preserve shape, obey direct power and release (opt-in ${enabled}).`)
    return
  }
  if (hopperLockFixture) {
    const hopper = at(0, 3)
    const back = hopper.offset(-1, 0, 0)
    const source = hopper.offset(1, 0, 0)
    const other = hopper.offset(0, 0, 1)
    const diagonal = source.offset(0, 0, 1)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const exact = active => have(hopper, 'hopper') && both(state =>
      property(state, hopper, 'facing') === 'west' && property(state, hopper, 'enabled') === String(active))
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'the selected source was not broken')
    }
    await place('stone', 0, back)
    actor.bot._client.write('set_creative_slot', {
      slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.hopper.id, 1))
    })
    select(1)
    use(back, 5, [1, 0.5, 0.5])
    await wait(() => exact(true), 'actual west-facing hopper did not replicate')
    if (hopperLeverFixture) {
      const lever = source
      const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
      await place('lever', 0, lever)
      assert.ok(prop(lever, 'face', 'floor') && prop(lever, 'powered', false) && exact(true),
        'native unpowered floor lever and active hopper are required')
      const toggle = () => { select(4); use(lever, 1, [0.5, 1, 0.5]) }
      toggle()
      await wait(() => prop(lever, 'powered', true), 'actual adjacent floor lever did not switch on')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent powered floor lever beside a west-facing hopper.`)
      await wait(() => exact(!enabled), 'known adjacent powered lever did not lock actual hopper')
      await place('redstone_block', 0, other)
      toggle()
      await wait(() => prop(lever, 'powered', false) && exact(!enabled),
        'redundant direct block failed to hold the hopper while lever switched off')
      await mine(other)
      await wait(() => exact(true), 'last direct block removal did not unlock the hopper after lever switched off')
      toggle()
      await wait(() => prop(lever, 'powered', true) && exact(!enabled), 'lever did not relock hopper')
      await mine(lever)
      await wait(() => exact(true), 'breaking the powered lever left stale hopper lock')
      console.log(`PASS ${actor.version}: exact hopper side lever and redundant input handling (opt-in ${enabled}).`)
    }
    if (hopperButtonFixture) {
      const item = actor.legacy ? 'spruce_button' : 'cherry_button'
      const pressed = value => have(source, item) && both(state =>
        property(state, source, 'face') === 'floor' && property(state, source, 'powered') === String(value))
      await place(item, 0, source)
      assert.ok(pressed(false) && exact(true), 'native floor button must start released beside enabled hopper')
      select(4)
      use(source, 1, [0.5, 1, 0.5])
      await wait(() => pressed(true), 'actual attached hopper-side button never pressed')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent ${item} pressed beside a west-facing hopper.`)
      await wait(() => exact(!enabled), 'known pressed adjacent button did not lock actual hopper')
      await wait(() => pressed(false) && exact(true), 'button pulse expiry did not unlock hopper')
      await mine(source)
    }
    await place('redstone_block', 0, diagonal)
    await sendFence()
    assert.ok(exact(true), 'diagonal source locked the hopper')
    await place('redstone_block', 0, source)
    console.log(`CONTROL ${actor.version}: direct redstone source adjacent to actual west-facing hopper committed.`)
    await sendFence()
    await wait(() => exact(!enabled), 'known direct redstone did not lock the actual hopper')
    await place('redstone_block', 0, other)
    await mine(source)
    await sendFence()
    assert.ok(exact(!enabled), 'removing one of two sources changed hopper direction or lock')
    await mine(other)
    await wait(() => exact(true), 'losing the final direct input did not unlock the hopper')
    assert.ok(have(diagonal, 'redstone_block'), 'fixture removed the independent diagonal source')
    console.log(`PASS ${actor.version}: exact hopper direction, redundant lock inputs and final release (opt-in ${enabled}).`)
    return
  }
  if (diodeFloorFixture) {
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, val) => both(state => property(state, pos, key) === String(val))
    const circuits = [
      ['repeater', at(-2, 3)],
      ['comparator', at(2, 2)]
    ].map(([name, floor]) => {
      const diode = floor.offset(0, 1, 0)
      return { name, floor, diode, source: diode.offset(0, 0, -1), dust: diode.offset(0, 0, 1) }
    })
    const powered = ({ name, diode, dust }) => have(diode, name) &&
      prop(diode, 'facing', 'north') && prop(diode, 'powered', true) &&
      have(dust, 'redstone_wire') && prop(dust, 'power', 15)
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'diode floor fixture edit did not commit')
    }
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    for (const circuit of circuits) {
      const { name, floor, diode, source, dust } = circuit
      if (diodeSlabFloorFixture) {
        const sideAnchor = floor.offset(1, 0, 0)
        await place('stone', 0, sideAnchor)
        actor.bot._client.write('set_creative_slot', { slot: 38,
          item: Item.toNotch(new Item(actor.bot.registry.itemsByName.stone_slab.id, 1)) })
        select(2)
        use(sideAnchor, 4, [0, 0.875, 0.5])
        await wait(() => have(floor, 'stone_slab') && prop(floor, 'type', 'top') &&
          prop(floor, 'waterlogged', false), 'actual dry top stone slab was not placed')
      } else {
        await place('stone', 0, floor)
      }
      for (const support of [source.offset(0, -1, 0), dust.offset(0, -1, 0)]) {
        await place('stone', 0, support)
      }
      actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
      await place(name, 0, diode)
      actor.bot._client.write('set_creative_slot', {
        slot: 37, item: Item.toNotch(new Item(actor.bot.registry.itemsByName.redstone.id, 1))
      })
      select(1)
      use(dust.offset(0, -1, 0), 1, [0.5, 1, 0.5])
      await wait(() => have(dust, 'redstone_wire'), 'real front dust did not replicate')
      await place('redstone_block', 0, source)
      await wait(() => powered(circuit), `real powered ${name} circuit did not supply front dust`)
    }
    const flank = circuits[0].floor.offset(1, 0, 0)
    await place('stone', 0, flank)
    await mine(flank)
    await sendFence()
    assert.ok(circuits.every(powered), 'side edit interrupted a powered diode')
    for (const [index, circuit] of circuits.entries()) {
      await mine(circuit.floor)
      console.log(`CONTROL ${actor.version}: actual ${diodeSlabFloorFixture ? 'dry top slab' : 'stone floor'} below a powered ${circuit.name} broke.`)
      await sendFence()
      if (enabled) {
        await wait(() => have(circuit.diode, 'air') && prop(circuit.dust, 'power', 0),
          `exact floor loss left a powered ${circuit.name} or stale dust power`)
      } else {
        assert.ok(powered(circuit), 'diode support update was enabled by default')
      }
      assert.ok(have(circuit.source, 'redstone_block') && circuits.slice(index + 1).every(powered),
        'unrelated source or diode circuit was removed')
    }
    console.log(`PASS ${actor.version}: known powered diodes and wire retire only after their exact floor edit (opt-in ${enabled}).`)
    return
  }
  if (gateRepeaterFixture) {
    const gate = at(0, 3)
    const aimed = gate.offset(0, 0, -1)
    const sideways = gate.offset(1, 0, 0)
    const source = aimed.offset(0, 0, -1)
    const sideSource = sideways.offset(0, 0, -1)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, val) => both(state => property(state, pos, key) === String(val))
    const exact = (open, powered) => have(gate, 'oak_fence_gate') && prop(gate, 'open', open) && prop(gate, 'powered', powered)
    const mine = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'repeater input edit did not commit')
    }
    const toggle = () => {
      select(4)
      use(gate, 2, [0.5, 0.5, 0])
    }
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 0, pitch: 0, ...ground })
    await place('oak_fence_gate', 0, gate)
    const mount = [property(actor, gate, 'facing'), property(actor, gate, 'in_wall')]
    await place('repeater', 1, aimed)
    await place('repeater', 1, sideways)
    assert.ok(prop(aimed, 'facing', 'north') && prop(sideways, 'facing', 'north') && exact(false, false),
      'known gate and repeaters did not establish the intended orientations')
    await place('redstone_block', 0, sideSource)
    await wait(() => prop(sideways, 'powered', true), 'real sideways repeater did not power')
    await sendFence()
    assert.ok(exact(false, false), 'sideways output powered the gate')
    await place('redstone_block', 0, source)
    await wait(() => prop(aimed, 'powered', true), 'real aimed repeater did not power')
    console.log(`CONTROL ${actor.version}: actual aimed repeater committed its delayed rising output.`)
    await wait(() => exact(enabled, enabled), 'aimed repeater output did not open and power the gate')
    toggle()
    await wait(() => exact(!enabled, enabled), 'manual toggle did not keep the existing repeater input')
    await mine(sideSource)
    await wait(() => prop(sideways, 'powered', false), 'sideways repeater did not finish releasing')
    await sendFence()
    assert.ok(exact(!enabled, enabled), 'unchanged aimed output reset manually chosen gate state')
    toggle()
    await wait(() => exact(enabled, enabled), 'gate did not reopen manually before the falling edge')
    await mine(source)
    await wait(() => prop(aimed, 'powered', false) && exact(false, false),
      'aimed repeater falling edge did not close the gate')
    assert.ok(prop(gate, 'facing', mount[0]) && prop(gate, 'in_wall', mount[1]),
      'repeater signal changed unrelated gate geometry')
    console.log(`PASS ${actor.version}: exact delayed repeater edges, sideways rejection and manual gate controls (opt-in ${enabled}).`)
    return
  }
  if (gatePowerFixture) {
    const gate = at(0, 1)
    const first = at(0, 2)
    const redundant = at(-1, 1)
    const remote = at(0, 3)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (open, powered) => have(gate, 'oak_fence_gate') && prop(gate, 'open', open) && prop(gate, 'powered', powered)
    const remove = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'native gate source fixture block did not break')
      await sendFence()
    }
    const toggle = () => {
      select(4)
      use(gate, 2, [0.5, 0.5, 0])
    }
    await place('oak_fence_gate', 0, gate)
    toggle()
    await wait(() => exact(true, false), 'manual open failed in unpowered gate control')
    await place('stone', 1, first)
    await sendFence()
    assert.ok(exact(true, false), 'unchanged zero power reset manual opening')
    await remove(first)
    toggle()
    await wait(() => exact(false, false), 'manual close failed before rising edge')
    const facing = property(actor, gate, 'facing')
    const inWall = property(actor, gate, 'in_wall')
    await place('redstone_block', 1, remote)
    await sendFence()
    assert.ok(exact(false, false), 'nonadjacent redstone incorrectly opened the gate')
    await place('redstone_block', 1, first)
    await wait(() => exact(enabled, enabled), 'adjacent redstone did not change both gate flags')
    await place('redstone_block', 1, redundant)
    await remove(first)
    assert.ok(exact(enabled, enabled), 'one redundant source break changed the gate state')
    await remove(redundant)
    await wait(() => exact(false, false), 'last direct source loss did not close the gate')
    assert.ok(prop(gate, 'facing', facing) && prop(gate, 'in_wall', inWall),
      'input edge incorrectly changed gate orientation/wall geometry')
    if (gateTorchFixture) {
      await remove(remote)
      await place('torch', 1, first)
      await sendFence()
      assert.ok(exact(false, false), 'an ordinary torch incorrectly powered the gate')
      await remove(first)
      await place('redstone_torch', 1, first)
      await sendFence()
      assert.ok(prop(first, 'lit', true) && exact(enabled, enabled),
        'lit direct redstone torch did not produce the expected gate edge')
      if (enabled) {
        toggle()
        await wait(() => exact(false, true), 'powered gate could not be shut by hand')
      }
      await place('redstone_torch', 1, redundant)
      await remove(first)
      assert.ok(prop(redundant, 'lit', true) && exact(false, enabled),
        'another adjacent torch lost manual gate state')
      await remove(redundant)
      await wait(() => exact(false, false), 'last torch did not clear the gate latch')
      assert.ok(prop(gate, 'facing', facing) && prop(gate, 'in_wall', inWall))
      console.log(`PASS ${actor.version}: direct torch gate edges preserve manual state between edges (flag ${enabled}).`)
      return
    }
    if (gateLeverFixture) {
      await place('lever', 1, first)
      const switchLever = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
      assert.ok(prop(first, 'powered', false) && exact(false, false))
      switchLever()
      await wait(() => prop(first, 'powered', true), 'actual attached lever did not switch on')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent lever is powered next to gate after ordinary source and manual controls.`)
      await wait(() => exact(enabled, enabled), 'adjacent lever did not open and power the gate')
      if (enabled) {
        toggle()
        await wait(() => exact(false, true), 'manual override could not close a powered gate')
      }
      await place('redstone_block', 1, redundant)
      await sendFence()
      assert.ok(exact(false, enabled), 'redundant input discarded exact manual gate position')
      switchLever()
      await wait(() => prop(first, 'powered', false), 'actual adjacent lever did not release')
      assert.ok(exact(false, enabled), 'losing lever alone changed gate despite redundant source')
      await remove(redundant)
      await wait(() => exact(false, false), 'last input loss did not clear exact gate latch')
      switchLever()
      await wait(() => prop(first, 'powered', true) && exact(enabled, enabled), 'fresh lever edge failed')
      switchLever()
      await wait(() => prop(first, 'powered', false) && exact(false, false), 'ordinary lever release did not close the gate')
      assert.ok(prop(gate, 'facing', facing) && prop(gate, 'in_wall', inWall), 'lever changed geometry')
    }
    if (gateButtonFixture) {
      await place('stone_button', 1, first)
      await place('oak_button', 1, redundant)
      for (const pos of [first, redundant]) {
        assert.ok(prop(pos, 'powered', false) && exact(false, false))
        select(4)
        use(pos, 1, [0.5, 1, 0.5])
        await wait(() => prop(pos, 'powered', true), 'actual attached gate button did not switch on')
        console.log(`CONTROL ${actor.version}: actual adjacent ${block(actor, pos).name} pressed after manual and redstone-block controls.`)
        await wait(() => exact(enabled, enabled), 'adjacent pressed button did not open and power the gate')
        await wait(() => prop(pos, 'powered', false) && exact(false, false),
          'natural adjacent button release did not close the gate and clear its latch')
        assert.ok(prop(gate, 'facing', facing) && prop(gate, 'in_wall', inWall), 'button changed gate geometry')
      }
    }
    console.log(`PASS ${actor.version}: ${enabled ? 'direct rising/falling gate edges preserve manual no-edge and redundant-source behavior' : 'direct gate power remains disabled'}.`)
    return
  }
  if (woodTrapdoorFixture) {
    const copper = copperTrapdoorFixture && actor.version !== '1.16.5'
    const dryBlock = copper ? 'copper_trapdoor' : 'oak_trapdoor'
    const wetBlock = copper ? 'waxed_oxidized_copper_trapdoor' : 'oak_trapdoor'
    const dry = at(0, 1)
    const wet = at(0, -2).offset(0, -1, 0)
    const first = at(0, 2)
    const redundant = at(-1, 1)
    const wetInput = wet.offset(-1, 0, 0)
    const wetRedundant = wet.offset(1, 0, 0)
    const remote = at(0, 3)
    const below = p => p.offset(0, -1, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const exact = (p, open, powered, waterlogged) => have(p, p === dry ? dryBlock : wetBlock) &&
      prop(p, 'open', open) && prop(p, 'powered', powered) && prop(p, 'waterlogged', waterlogged)
    const remove = async pos => {
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => have(pos, 'air'), 'native trapdoor source fixture did not break')
      await sendFence()
    }
    const toggle = () => {
      select(4)
      use(dry, 2, [0.5, 0.5, 0])
    }
    const toggleWet = () => {
      select(4)
      use(wet, 1, [0.5, 1, 0.5])
    }
    await place('stone', 0, below(dry))
    await place(dryBlock, 1, dry)
    await place(wetBlock, 1, wet)
    assert.ok(exact(dry, false, false, false) && exact(wet, false, false, true), 'real dry/wet trapdoors were not established')
    if (woodTrapdoorRepeaterFixture) {
      const ground = actor.legacy ? { onGround: true } :
        { flags: { onGround: true, hasHorizontalCollision: false } }
      const look = yaw => actor.bot._client.write('look', { yaw, pitch: 0, ...ground })
      const geometry = [property(actor, wet, 'facing'), property(actor, wet, 'half')]
      const wrongInput = wetInput.offset(0, 0, -1)
      look(0)
      await place('repeater', 2, wetInput)
      await place('redstone_block', 3, wrongInput)
      await wait(() => prop(wetInput, 'facing', 'north') && prop(wetInput, 'powered', true),
        'perpendicular repeater was not actually powered')
      await sendFence()
      assert.ok(exact(wet, false, false, true), 'wrong-facing repeater opened wet trapdoor')
      await remove(wrongInput)
      await wait(() => prop(wetInput, 'powered', false), 'perpendicular repeater did not release')
      await remove(wetInput)
      look(270)
      await place('repeater', 2, wetInput)
      assert.ok(prop(wetInput, 'facing', 'west') && prop(wetInput, 'powered', false))
      for (const delay of [2, 3, 4]) {
        select(4)
        use(wetInput, 1, [0.5, 1, 0.5])
        await wait(() => prop(wetInput, 'delay', delay), 'aimed repeater delay was not set')
      }
      const input = wetInput.offset(-1, 0, 0)
      await place('lever', 3, input)
      const switchLever = () => { select(4); use(input, 1, [0.5, 1, 0.5]) }
      for (const count of [1, 2]) {
        switchLever()
        await wait(() => prop(input, 'powered', true), 'real lever did not activate')
        assert.ok(prop(wetInput, 'powered', false) && exact(wet, false, false, true))
        await wait(() => prop(wetInput, 'powered', true), 'aimed repeater did not commit delayed rise')
        console.log(`CONTROL ${actor.version}: actual delayed aimed output near wet trapdoor (flag ${enabled}, edge ${count}).`)
        await wait(() => exact(wet, enabled, enabled, true) && exact(dry, false, false, false),
          'aimed repeater did not open only its opted-in wet trapdoor')
        if (enabled && count === 1) {
          toggleWet()
          await wait(() => exact(wet, false, true, true), 'manual close did not survive steady input')
        }
        switchLever()
        await wait(() => prop(wetInput, 'powered', false) && exact(wet, false, false, true),
          'delayed falling edge did not clear exact open/powered states')
      }
      assert.ok(prop(wet, 'facing', geometry[0]) && prop(wet, 'half', geometry[1]) &&
        exact(dry, false, false, false), 'repeater changed hinge geometry or dry control')
      console.log(`PASS ${actor.version}: delayed repeater drives exact wet trapdoor edges (flag ${enabled}).`)
      return
    }
    if (woodTrapdoorButtonFixture) {
      // The button is next to the wet target but not the dry control.
      await place('stone_button', 2, wetInput)
      const geometry = [property(actor, wet, 'facing'), property(actor, wet, 'half')]
      assert.ok(prop(wetInput, 'face', 'floor') && prop(wetInput, 'powered', false))
      for (const count of [1, 2]) {
        select(4)
        use(wetInput, 1, [0.5, 1, 0.5])
        await wait(() => prop(wetInput, 'powered', true), 'actual attached stone button did not start its finite pulse')
        console.log(`CONTROL ${actor.version}: actual adjacent stone button pressed next to wet trapdoor (flag ${enabled}, edge ${count}).`)
        await wait(() => exact(wet, enabled, enabled, true) && exact(dry, false, false, false),
          'adjacent pressed button did not open only its opted-in wet trapdoor')
        if (enabled && count === 1) {
          toggleWet()
          await wait(() => exact(wet, false, true, true), 'manual close did not survive an unchanged live button input')
        }
        await wait(() => prop(wetInput, 'powered', false) && exact(wet, false, false, true),
          'button expiry did not clear exact powered/open flags')
      }
      assert.ok(prop(wet, 'facing', geometry[0]) && prop(wet, 'half', geometry[1]) &&
        exact(dry, false, false, false), 'button edge changed hinge geometry or dry control')
      console.log(`PASS ${actor.version}: finite button edges affect only adjacent wet trapdoor (flag ${enabled}).`)
      return
    }
    toggle()
    await wait(() => exact(dry, true, false, false), 'manual open failed in unpowered trapdoor control')
    for (const pos of [first, redundant, remote]) await place('stone', 0, below(pos))
    await place('stone', 1, first)
    await sendFence()
    assert.ok(exact(dry, true, false, false), 'unchanged zero power reset the manual trapdoor')
    await remove(first)
    toggle()
    await wait(() => exact(dry, false, false, false), 'manual close failed before rising edge')
    const geometry = [property(actor, dry, 'facing'), property(actor, dry, 'half')]
    const wetGeometry = [property(actor, wet, 'facing'), property(actor, wet, 'half')]
    await place('redstone_block', 1, wetInput)
    console.log(`CONTROL ${actor.version}: direct source committed beside an actual waterlogged ${wetBlock}.`)
    await sendFence()
    await wait(() => exact(wet, enabled, enabled, true),
      `known direct source did not set both wet ${wetBlock} flags`)
    toggleWet()
    await wait(() => exact(wet, !enabled, enabled, true), 'waterlogged trapdoor manual use failed')
    await place('redstone_block', 1, wetRedundant)
    await remove(wetInput)
    assert.ok(exact(wet, !enabled, enabled, true), 'redundant input discarded manual waterlogged trapdoor state')
    toggleWet()
    await wait(() => exact(wet, enabled, enabled, true), 'manual wet trapdoor toggle before falling edge failed')
    await remove(wetRedundant)
    await wait(() => exact(wet, false, false, true), 'last direct source loss did not close the wet trapdoor')
    assert.ok(prop(wet, 'facing', wetGeometry[0]) && prop(wet, 'half', wetGeometry[1]),
      'wet power edge changed hinge geometry')
    await place('redstone_block', 1, remote)
    await sendFence()
    assert.ok(exact(dry, false, false, false) && exact(wet, false, false, true),
      'nonadjacent redstone input incorrectly changed trapdoor')
    await place('redstone_block', 1, first)
    await wait(() => exact(dry, enabled, enabled, false), 'direct redstone did not change both dry trapdoor flags')
    await place('redstone_block', 1, redundant)
    await remove(first)
    assert.ok(exact(dry, enabled, enabled, false), 'one redundant source break changed dry trapdoor')
    await remove(redundant)
    await wait(() => exact(dry, false, false, false), 'last direct source loss did not close the dry trapdoor')
    assert.ok(prop(dry, 'facing', geometry[0]) && prop(dry, 'half', geometry[1]) &&
      exact(wet, false, false, true), 'input edge changed the hinge geometry or wet control')
    select(4)
    actor.bot._client.write('block_dig', { status: 0, location: wet, face: 1, sequence: ++actor.sequence })
    await wait(() => have(wet, 'water') && prop(wet, 'level', 0), 'breaking the wet trapdoor did not release its source')
    console.log(`PASS ${actor.version}: ${dryBlock} and ${wetBlock}; ${enabled ? 'actual power edges preserve manual state between edges and contained water' : 'direct power remains disabled'}.`)
    return
  }
  if (wetIronTrapdoorFixture) {
    const iron = at(0, 1).offset(0, -1, 0)
    const first = iron.offset(0, 0, 1)
    const second = iron.offset(-1, 0, 0)
    const remote = iron.offset(0, 0, 2)
    await place('iron_trapdoor', 0, iron)
    assert.ok(both(state => property(state, iron, 'waterlogged') === 'true'), 'actual iron trapdoor placement was not waterlogged')
    const mount = Object.entries(block(actor, iron).getProperties())
      .filter(([key]) => key !== 'open' && key !== 'powered')
    const exact = powered => both(state => block(state, iron)?.name === 'iron_trapdoor' &&
      property(state, iron, 'open') === String(powered) &&
      property(state, iron, 'powered') === String(powered) &&
      mount.every(([key, value]) => property(state, iron, key) === String(value)))
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, pos)?.name === 'air'), 'source removal missing')
      await sendFence()
    }
    select(4)
    use(iron, 1)
    await sendFence()
    assert.ok(exact(false), 'iron trapdoor opened by hand')
    await place('redstone_block', 0, remote)
    await sendFence()
    assert.ok(exact(false), 'non-adjacent source opened iron trapdoor')
    await place('redstone_block', 0, first)
    await sendFence()
    assert.ok(exact(enabled), 'adjacent source did not set both wet iron trapdoor flags')
    await place('redstone_block', 0, second)
    await clear(first)
    assert.ok(exact(enabled), 'removal of redundant source changed trapdoor')
    await clear(second)
    assert.ok(exact(false), 'last direct source removal did not close iron trapdoor')
    console.log(`PASS ${actor.version}: direct wet iron trapdoor power (flag ${enabled}), placement and manual-use controls.`)
    return
  }
  if (trapdoorPowerFixture) {
    const iron = at(0, 1)
    const first = at(0, 2)
    const second = at(-1, 1)
    const remote = at(0, 3)
    await place('iron_trapdoor', 0, iron)
    const mount = Object.entries(block(actor, iron).getProperties())
      .filter(([key]) => key !== 'open' && key !== 'powered')
    const exact = powered => both(state => block(state, iron)?.name === 'iron_trapdoor' &&
      property(state, iron, 'open') === String(powered) &&
      property(state, iron, 'powered') === String(powered) &&
      mount.every(([key, value]) => property(state, iron, key) === String(value)))
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, pos)?.name === 'air'), 'source removal missing')
      await sendFence()
    }
    select(4)
    use(iron, 1)
    await sendFence()
    assert.ok(exact(false), 'iron trapdoor opened by hand')
    await place('redstone_block', 0, remote)
    await sendFence()
    assert.ok(exact(false), 'non-adjacent source opened iron trapdoor')
    await place('redstone_block', 0, first)
    await sendFence()
    assert.ok(exact(enabled), 'adjacent source did not set open and powered together')
    await place('redstone_block', 0, second)
    await clear(first)
    assert.ok(exact(enabled), 'removal of redundant source changed trapdoor')
    await clear(second)
    assert.ok(exact(false), 'last direct source removal did not close iron trapdoor')
    if (trapdoorLeverFixture) {
      const lever = second
      const switched = value => both(state => block(state, lever)?.name === 'lever' &&
        property(state, lever, 'powered') === String(value))
      await place('lever', 0, lever)
      assert.ok(switched(false) && exact(false), 'actual adjacent unpowered lever did not establish')
      const toggle = () => { select(4); use(lever, 1, [0.5, 1, 0.5]) }
      toggle()
      await wait(() => switched(true), 'actual trapdoor-side lever did not power')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent lever activated beside a closed dry iron trapdoor.`)
      await wait(() => exact(enabled), 'adjacent lever did not open and power iron trapdoor together')
      toggle()
      await wait(() => switched(false) && exact(false), 'last lever edge did not close the trapdoor')
      toggle()
      await wait(() => switched(true) && exact(enabled), 'adjacent lever did not relock its exact mount')
      await clear(lever)
      await wait(() => exact(false), 'breaking powered lever left stale trapdoor state')
    }
    console.log(`PASS ${actor.version}: direct iron trapdoor power (flag ${enabled}), placement and manual-use controls.`)
    return
  }
  if (noteAttackFixture) {
    const open = at(0, 2)
    const covered = at(-2, 0)
    const occluded = at(2, 0)
    const blocker = occluded.offset(-1, 0, 0)
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    for (const pos of [open, covered, occluded]) await place('note_block', 0, pos)
    await place('stone', 1, blocker)
    const cover = covered.offset(0, 1, 0)
    actor.bot.chat(`/setblock ${cover.x} ${cover.y} ${cover.z} stone`)
    await wait(() => have(cover, 'stone'), 'actual solid cover did not appear')
    const events = states.map(() => [])
    for (const [i, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.harp') events[i].push(event)
        })
      }
    }
    const count = n => events.every(received => received.length === n)
    select(4)
    use(open, 2, [0.5, 0.5, 0])
    await sendFence()
    assert.ok(prop(open, 'note', enabled ? '1' : '0') && count(enabled ? 1 : 0),
      'ordinary right-click tune control did not match block-use flag')
    for (const received of events) received.length = 0
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'note actor did not enter Survival')
    const dig = (pos, face, status) => actor.bot._client.write('block_dig', {
      status, location: pos, face, sequence: ++actor.sequence
    })
    dig(covered, 5, 0)
    dig(occluded, 4, 0)
    dig(open, 2, 1)
    dig(open, 2, 2)
    await sendFence()
    assert.ok(count(0) && have(blocker, 'stone'), 'covered, occluded, abort or completion emitted a preview')
    dig(open, 2, 0)
    dig(open, 2, 0)
    dig(open, 2, 1)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual Survival starts and aborts a visible note hit after normal tune and negatives.`)
    await wait(() => count(enabled ? 1 : 0), 'visible note strike failed to play exact one native pitch')
    assert.ok(have(open, 'note_block') && prop(open, 'note', enabled ? '1' : '0') && prop(open, 'powered', false),
      'note preview modified the block')
    if (enabled) assert.ok(events.every(([sound]) =>
      sound.pitch === Math.fround(2 ** (-11 / 12)) && sound.x === (open.x + 0.5) * 8 &&
      sound.y === (open.y + 0.5) * 8 && sound.z === (open.z + 0.5) * 8), 'wrong pitch or position for preview')
    console.log(`PASS ${actor.version}: a Survival attack previews the unchanged note once, with mute and replay controls (flag ${enabled}).`)
    return
  }
  if (notePowerFixture) {
    const open = at(0, 1)
    const covered = at(2, 0)
    const cover = covered.offset(0, 1, 0)
    const first = at(0, 2)
    const second = at(-1, 1)
    const coveredSource = at(3, 0)
    await place('note_block', 0, open)
    await place('note_block', 0, covered)
    actor.bot.chat(`/setblock ${cover.x} ${cover.y} ${cover.z} stone`)
    await wait(() => both(state => block(state, cover)?.name === 'stone'), 'covered note fixture did not receive cover')
    const heard = states.map(() => [])
    for (const [index, state] of states.entries()) {
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.harp') {
            heard[index].push(event)
          }
        })
      }
    }
    const exact = (pos, powered) => both(state => property(state, pos, 'powered') === String(powered) &&
      property(state, pos, 'note') === '0')
    const clear = async pos => {
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, pos)?.name === 'air'), 'source removal missing')
      await sendFence()
    }
    const number = n => heard.every(events => events.length === (enabled ? n : 0))
    await place('redstone_block', 0, first)
    await wait(() => exact(open, enabled) && number(1), 'first direct source did not power and play exactly once')
    for (const events of heard) {
      if (enabled) assert.equal(events[0].pitch, Math.fround(0.5))
    }
    await place('redstone_block', 0, second)
    await place('redstone_block', 0, coveredSource)
    await wait(() => exact(covered, enabled), 'covered note should still set powered state')
    await clear(first)
    assert.ok(exact(open, enabled) && number(1), 'adding or removing a redundant source replayed a note')
    await clear(second)
    await wait(() => exact(open, false), 'last direct source removal did not clear powered state')
    assert.ok(number(1), 'falling edge played a note')
    await place('redstone_block', 0, first)
    await wait(() => exact(open, enabled) && number(2), 'fresh rising edge did not play exactly once')
    if (noteSwitchFixture) {
      await clear(first)
      await wait(() => exact(open, false), 'fresh block input did not release before switch test')
      const pressed = value => both(state => property(state, first, 'powered') === String(value))
      const click = () => { select(4); use(first, 1, [0.5, 1, 0.5]) }
      const button = actor.legacy ? 'spruce_button' : 'cherry_button'
      await place(button, 0, first)
      click()
      await wait(() => pressed(true), 'actual attached note-side button never pressed')
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual adjacent ${button} pressed against an exposed resting note block.`)
      await wait(() => exact(open, enabled) && number(3), 'direct button did not play exactly one unchanged note on rising')
      await wait(() => pressed(false) && exact(open, false), 'expired button did not clear powered note')
      assert.ok(number(3), 'button falling edge replayed the note')
      await clear(first)
      await place('lever', 0, first)
      click()
      await wait(() => pressed(true) && exact(open, enabled) && number(4), 'adjacent lever did not play on its rising edge')
      click()
      await wait(() => pressed(false) && exact(open, false), 'lever off did not clear powered note')
      assert.ok(number(4), 'lever falling edge replayed the note')
    }
    console.log(`PASS ${actor.version}: direct-note gate, rising edges, fixed pitch and cover silence (flag ${enabled}).`)
    return
  }
  if (campfireFixture) {
    const ordinary = at(0, 1)
    const soul = at(1, 0)
    await place('campfire', 0, ordinary)
    await place('soul_campfire', 0, soul)
    for (const [slot, name] of [[5, 'wooden_shovel'], [6, 'flint_and_steel'], [7, 'fire_charge']]) {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    }
    for (const [pos, name, relightSlot] of [[ordinary, 'campfire', 6], [soul, 'soul_campfire', 7]]) {
      const geometry = Object.entries(block(actor, pos).getProperties()).filter(([k]) => k !== 'lit')
      const exact = lit => both(state => block(state, pos)?.name === name &&
        property(state, pos, 'lit') === String(lit) &&
        geometry.every(([k, v]) => property(state, pos, k) === String(v)))
      assert.ok(exact(true), 'campfire did not start lit')
      const click = slot => { select(slot); use(pos, 1, [0.5, 1, 0.5]) }
      click(5)
      await sendFence()
      await wait(() => exact(!enabled), 'shovel did not extinguish ' + name)
      click(5)
      await sendFence()
      assert.ok(exact(!enabled), 'repeated shovel changed cold campfire')
      click(relightSlot)
      await sendFence()
      await wait(() => exact(true), 'ignition item did not relight ' + name)
    }
    if (campfireBucketFixture) {
      const bucket = new Item(actor.bot.registry.itemsByName.water_bucket.id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 44, item: Item.toNotch(bucket) })
      const key = (pos, k, v) => both(state => property(state, pos, k) === String(v))
      const have = (pos, name) => both(state => block(state, pos)?.name === name)
      const fill = pos => { select(8); use(pos, 1, [0.5, 1, 0.5]) }
      for (const [pos, name, relightSlot] of [[ordinary, 'campfire', 6], [soul, 'soul_campfire', 7]]) {
        const facing = property(actor, pos, 'facing')
        const signal = property(actor, pos, 'signal_fire')
        const exact = wet => have(pos, name) && key(pos, 'lit', !wet) && key(pos, 'waterlogged', wet) &&
          key(pos, 'facing', facing) && key(pos, 'signal_fire', signal)
        assert.ok(exact(false), 'actual initial dry/lit campfire does not match')
        fill(pos)
        await sendFence()
        if (pos === ordinary) console.log(`CONTROL ${actor.version}: actual water bucket click on lit dry campfire after normal shovel/ignition control.`)
        await wait(() => exact(enabled), 'water bucket did not waterlog and extinguish ' + name)
        fill(pos)
        select(relightSlot)
        use(pos, 1, [0.5, 1, 0.5])
        await sendFence()
        assert.ok(exact(enabled), 'repeat bucket or ignition changed the exact contained campfire')
        actor.bot._client.write('block_dig', { status: 0, location: pos, face: 1, sequence: ++actor.sequence })
        await wait(() => enabled ? have(pos, 'water') && key(pos, 'level', 0) : have(pos, 'air'),
          'breaking the campfire did not recover exact contained source/air')
      }
      console.log(`PASS ${actor.version}: normal and soul campfires contain source only with block-use enabled (${enabled}).`)
    }
    console.log(`PASS ${actor.version}: shovel and both ignition items change only normal/soul campfire flame (flag ${enabled}).`)
    return
  }
  if (pathFixture) {
    const grass = at(0, 1)
    const dirt = at(1, 0)
    const covered = at(0, -2)
    await place('grass_block', 0, grass)
    await place('coarse_dirt', 0, dirt)
    await place('grass_block', 0, covered)
    const cover = covered.offset(0, 1, 0)
    await place('glass', 0, cover)
    const shovel = new Item(actor.bot.registry.itemsByName.wooden_shovel.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(shovel) })
    select(6)
    const path = actor.legacy ? 'grass_path' : 'dirt_path'
    const exact = (pos, name) => both(state => block(state, pos)?.name === name)
    for (const [pos, old] of [[grass, 'grass_block'], [dirt, 'coarse_dirt']]) {
      use(pos, 1, [0.5, 1, 0.5])
      await sendFence()
      await wait(() => exact(pos, enabled ? path : old), 'shovel did not flatten exposed ' + old)
      use(pos, 1, [0.5, 1, 0.5])
      await sendFence()
      assert.ok(exact(pos, enabled ? path : old), 'repeated shovel use changed the path')
    }
    use(covered, 3, [0.5, 0.5, 1])
    await sendFence()
    assert.ok(exact(covered, 'grass_block') && exact(cover, 'glass'), 'shovel changed covered dirt')
    console.log(`PASS ${actor.version}: shovel flattens exposed grass/coarse dirt, not glass-covered grass (flag ${enabled}).`)
    return
  }
  if (carveFixture) {
    const side = at(0, 2)
    const top = at(2, 0)
    await place('pumpkin', 0, side)
    await place('pumpkin', 0, top)
    const shears = new Item(actor.bot.registry.itemsByName.shears.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(shears) })
    select(6)
    const ground = actor.legacy ? { onGround: true } :
      { flags: { onGround: true, hasHorizontalCollision: false } }
    actor.bot._client.write('look', { yaw: 90, pitch: 0, ...ground })
    for (const [pos, face, cursor, facing] of [
      [side, 2, [0.5, 0.5, 0], 'north'],
      [top, 1, [0.5, 1, 0.5], 'east']
    ]) {
      const expected = () => both(state => block(state, pos)?.name ===
        (enabled ? 'carved_pumpkin' : 'pumpkin') && (!enabled || property(state, pos, 'facing') === facing))
      use(pos, face, cursor)
      await sendFence()
      await wait(expected, 'unexpected carved pumpkin orientation or feature gate')
      use(pos, face, cursor)
      await sendFence()
      assert.ok(expected(), 'repeat shears click changed a carved pumpkin')
    }
    console.log(`PASS ${actor.version}: shears orient side/top pumpkin toward correct face (flag ${enabled}).`)
    return
  }
  if (stripFixture) {
    const target = at(0, 1)
    const second = at(1, 0)
    await place('oak_log', 0, target)
    await place('warped_stem', 0, second)
    const axe = new Item(actor.bot.registry.itemsByName.wooden_axe.id, 1)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(axe) })
    select(6)
    for (const [pos, name] of [[target, 'oak_log'], [second, 'warped_stem']]) {
      const expected = enabled ? 'stripped_' + name : name
      use(pos, 1, [0.5, 1, 0.5])
      await sendFence()
      const exact = () => both(state => block(state, pos)?.name === expected &&
        property(state, pos, 'axis') === 'y')
      await wait(exact, 'axe did not preserve the pillar axis and strip gate for ' + name)
      use(pos, 1, [0.5, 1, 0.5])
      await sendFence()
      assert.ok(exact(), 'repeated axe use changed the pillar')
    }
    console.log(`PASS ${actor.version}: Creative axe preserves log/stem axis and respects flag ${enabled}.`)
    return
  }
  if (wetCopperDecorationFixture) {
    const target = at(0, 2).offset(0, -1, 0)
    const control = at(-2, 0).offset(0, -1, 0)
    const registry = actor.bot.registry.itemsByName
    const family = copperChainWaxFixture ? 'chain' : 'lantern'
    const fullyOxidized = `oxidized_copper_${family}`
    const hasCopper = Boolean(registry[fullyOxidized])
    const ironChain = registry.iron_chain ? 'iron_chain' : 'chain'
    const ordinary = copperChainWaxFixture ? ironChain : 'lantern'
    const controlName = copperChainWaxFixture ? ironChain : 'soul_lantern'
    const [key, value] = copperChainWaxFixture ? ['axis', 'y'] : ['hanging', 'false']
    if (!hasCopper) assert.notEqual(actor.version, '1.21.11')
    const exact = (pos, name) => both(state => block(state, pos)?.name === name &&
      property(state, pos, key) === value && property(state, pos, 'waterlogged') === 'true')
    const startingName = hasCopper ? fullyOxidized : ordinary
    for (const pos of [target, control]) {
      const floor = pos.offset(0, -1, 0)
      actor.bot.chat(`/setblock ${floor.x} ${floor.y} ${floor.z} stone`)
      await wait(() => both(state => block(state, floor)?.name === 'stone'), 'stone beneath the wet copper fixture is missing')
    }
    await place(startingName, 0, target)
    await place(controlName, 1, control)
    await wait(() => exact(target, startingName) && exact(control, controlName),
      'actual placed decorations did not retain the free sources')
    for (const [slot, name] of [[5, 'honeycomb'], [6, 'wooden_axe']]) {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    }
    const click = async (pos, slot) => {
      select(slot)
      use(pos, 1, [0.5, 0.4, 0.5])
      await sendFence()
    }
    const expect = async name => wait(() => exact(target, enabled && hasCopper ? name : startingName),
      'unexpected copper finish, orientation or water state')
    await click(control, 5)
    await click(control, 6)
    await click(target, 5)
    await expect(`waxed_${fullyOxidized}`)
    await click(target, 5)
    await expect(`waxed_${fullyOxidized}`)
    for (const name of [fullyOxidized, `weathered_copper_${family}`, `exposed_copper_${family}`, `copper_${family}`]) {
      await click(target, 6)
      await expect(name)
    }
    await click(target, 6)
    await expect(`copper_${family}`)
    assert.ok(exact(control, controlName), 'copper tools modified the non-copper control')
    console.log(`PASS ${actor.version}: ${hasCopper ? `actual wet copper ${family} finish transitions` : `ordinary ${family} controls`} (flag ${enabled}).`)
    return
  }
  if (copperBarsWaxFixture && actor.bot.registry.itemsByName.oxidized_copper_bars) {
    const target = at(0, 2)
    const east = target.offset(1, 0, 0)
    const north = target.offset(0, 0, -1)
    const control = at(-2, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const exact = name => have(target, name) && both(state =>
      Object.entries({ east: true, north: true, south: false, west: false, waterlogged: false })
        .every(([key, value]) => property(state, target, key) === String(value)))
    const equip = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    }
    const click = (pos, slot) => { select(slot); use(pos, 1, [0.5, 1, 0.5]) }
    await place('stone', 0, east)
    await place('iron_bars', 1, north)
    await place('iron_bars', 2, control)
    await place('oxidized_copper_bars', 3, target)
    await wait(() => exact('oxidized_copper_bars'), 'native copper bars did not join the two real neighbors')
    equip('honeycomb', 5)
    equip('wooden_axe', 6)
    click(control, 5)
    click(target, 5)
    await sendFence()
    console.log(`CONTROL ${actor.version}: actual honeycomb used on native bars already connected north and east.`)
    await wait(() => exact(enabled ? 'waxed_oxidized_copper_bars' : 'oxidized_copper_bars'),
      'copper bars did not wax with both connections retained')
    for (const name of ['oxidized_copper_bars', 'weathered_copper_bars', 'exposed_copper_bars', 'copper_bars']) {
      click(target, 6)
      await wait(() => exact(enabled ? name : 'oxidized_copper_bars'),
        `copper bars did not scrape exactly to ${name} with both connections retained`)
      await sendFence()
    }
    click(target, 6)
    await sendFence()
    assert.ok(exact(enabled ? 'copper_bars' : 'oxidized_copper_bars') && have(control, 'iron_bars') &&
      have(north, 'iron_bars') && have(east, 'stone'), 'copper transition changed a terminal or unrelated block')
    console.log(`PASS ${actor.version}: ${enabled ? 'copper bars wax/scrape without losing connections' : 'copper bars wax/scrape remains disabled'}.`)
    return
  }
  if (copperFixture) {
    const target = at(0, 1)
    if (wetCopperTrapdoorFixture) await place('stone', 0, target.offset(0, -1, 0))
    if (actor.legacy) {
      await place('stone', 0, target)
    } else {
      await place('oxidized_cut_copper_stairs', 0, target)
    }
    for (const [slot, name] of [[5, 'honeycomb'], [6, 'wooden_axe']]) {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
    }
    const before = block(actor, target)
    const shape = before.getProperties()
    const exact = name => both(state => block(state, target)?.name === name &&
      Object.entries(shape).every(([key, value]) => property(state, target, key) === String(value)))
    const click = slot => {
      select(slot)
      use(target, 1, [0.5, 1, 0.5])
    }
    const testWetTrapdoor = async () => {
      if (!wetCopperTrapdoorFixture) return
      if (actor.legacy) {
        assert.ok(!actor.bot.registry.itemsByName.oxidized_copper_trapdoor, 'modern copper trapdoor leaked into legacy')
        return
      }
      const trap = at(-2, -2).offset(0, -1, 0)
      const initial = 'oxidized_copper_trapdoor'
      await place(initial, 0, trap)
      const prop = (k, v) => both(state => property(state, trap, k) === String(v))
      const face = property(actor, trap, 'facing')
      const half = property(actor, trap, 'half')
      assert.ok(prop('waterlogged', true) && prop('open', false) && prop('powered', false),
        'actual copper trapdoor did not start as a closed contained source')
      const clickTrap = slot => { select(slot); use(trap, 1, [0.5, 1, 0.5]) }
      const exactTrapdoor = (expected, open = enabled) => both(state => block(state, trap)?.name === expected) &&
        prop('waterlogged', true) && prop('open', open) && prop('powered', false) &&
        prop('facing', face) && prop('half', half)
      clickTrap(4)
      await sendFence()
      await wait(() => exactTrapdoor(initial), 'ordinary empty-hand copper control did not match block-use flag')
      clickTrap(5)
      await sendFence()
      console.log(`CONTROL ${actor.version}: honeycomb used on native waterlogged trapdoor with exact observed manual position.`)
      const waxed = 'waxed_oxidized_copper_trapdoor'
      await wait(() => exactTrapdoor(enabled ? waxed : initial), 'wax did not change finish while preserving the exact wet copper trapdoor')
      clickTrap(5)
      await sendFence()
      // An already waxed trapdoor has no finish action; ordinary use still closes it.
      await wait(() => exactTrapdoor(enabled ? waxed : initial, false), 'repeat wax did not retain finish and follow ordinary use')
      clickTrap(6)
      await wait(() => exactTrapdoor(initial, false), 'axe did not remove only wax from wet copper trapdoor')
      clickTrap(6)
      await wait(() => exactTrapdoor(enabled ? 'weathered_copper_trapdoor' : initial, false), 'axe did not scrape one exact wet copper stage')
      console.log(`PASS ${actor.version}: wet copper trapdoor finish swaps preserve facing, half, open, powered and water state (flag ${enabled}).`)
    }
    const testLiveBulb = async () => {
      if (!liveBulbWaxFixture) return
      if (actor.legacy) {
        assert.ok(!actor.bot.registry.itemsByName.oxidized_copper_bulb, 'modern bulb leaked into legacy')
        return
      }
      const bulb = at(0, -2)
      const source = bulb.offset(-1, 0, 0)
      const name = 'oxidized_copper_bulb'
      const waxed = 'waxed_oxidized_copper_bulb'
      const exactBulb = (kind, lit, latched) => both(state => block(state, bulb)?.name === kind &&
        property(state, bulb, 'lit') === String(lit) && property(state, bulb, 'powered') === String(latched))
      const useBulb = slot => { select(slot); use(bulb, 1, [0.5, 1, 0.5]) }
      await place(name, 0, bulb)
      await place('redstone_block', 1, source)
      await wait(() => exactBulb(name, enabled, enabled), 'real adjacent power did not establish exact bulb latch')
      useBulb(5)
      await sendFence()
      console.log(`CONTROL ${actor.version}: actual honeycomb used on native bulb with observed light/latch ${enabled}.`)
      await wait(() => exactBulb(enabled ? waxed : name, enabled, enabled),
        'wax did not change bulb finish while preserving its exact light and live power latch')
      select(4)
      actor.bot._client.write('block_dig', { status: 0, location: source, face: 1, sequence: ++actor.sequence })
      await wait(() => both(state => block(state, source)?.name === 'air') && exactBulb(enabled ? waxed : name, enabled, false),
        'power loss did not leave the waxed bulb light stored')
      useBulb(6)
      await wait(() => exactBulb(name, enabled, false), 'axe charged or cleared a bulb while removing wax')
      useBulb(6)
      await wait(() => exactBulb(enabled ? 'weathered_copper_bulb' : name, enabled, false),
        'scraping a bulb failed to preserve stored light and cleared latch')
      const finalName = enabled ? 'weathered_copper_bulb' : name
      await place('redstone_block', 1, source)
      await wait(() => exactBulb(finalName, false, enabled), 'fresh post-scrape power edge did not toggle light exactly once')
      console.log(`PASS ${actor.version}: wax/scrape preserve stored light and live power through exact bulb finish transitions (flag ${enabled}).`)
    }
    click(5)
    if (!enabled || actor.legacy) {
      await sendFence()
      assert.ok(exact(before.name), 'wax must not change unsupported or default-off fixture')
      click(6)
      await sendFence()
      assert.ok(exact(before.name), 'scrape must not change unsupported or default-off fixture')
      await testWetTrapdoor()
      await testLiveBulb()
      console.log(`PASS ${actor.version}: wax/scrape remain inactive on unsupported or default-off fixture.`)
      return
    }
    await wait(() => exact('waxed_oxidized_cut_copper_stairs'), 'wax did not preserve the full stair geometry')
    for (const name of ['oxidized_cut_copper_stairs', 'weathered_cut_copper_stairs',
      'exposed_cut_copper_stairs', 'cut_copper_stairs']) {
      click(6)
      await wait(() => exact(name), `axe did not remove exactly one layer: ${name}`)
    }
    click(6)
    await sendFence()
    assert.ok(exact('cut_copper_stairs'), 'fresh copper must not change on scrape')
    click(5)
    await wait(() => exact('waxed_cut_copper_stairs'), 'Creative must retain the original honeycomb')
    await testWetTrapdoor()
    await testLiveBulb()
    console.log(`PASS ${actor.version}: honeycomb waxes, then axe unwaxes and scrapes one stage at a time; original stair geometry retained.`)
    return
  }
  if (woodFixture) {
    const fixtures = [
      { name: 'crimson_door', pos: at(-2, 1), twoParts: true },
      { name: 'warped_trapdoor', pos: at(0, 1) },
      { name: 'crimson_fence_gate', pos: at(2, 1) },
      { name: 'iron_trapdoor', pos: at(2, -1), remainsClosed: true }
    ]
    if (!actor.legacy) {
      fixtures.push(
        { name: 'pale_oak_door', pos: at(-2, -1), twoParts: true },
        { name: 'cherry_trapdoor', pos: at(-1, -2) },
        { name: 'mangrove_fence_gate', pos: at(1, -2) }
      )
    }
    for (const [index, fixture] of fixtures.entries()) {
      if (fixture.twoParts) fixture.upper = fixture.pos.offset(0, 1, 0)
      await place(fixture.name, index, fixture.pos, fixture.upper)
    }
    select(8)
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'wood fixture did not enter Survival')
    await sendFence()
    for (const { name, pos, upper, remainsClosed } of fixtures) {
      const open = expected => both(state =>
        property(state, pos, 'open') === String(expected) &&
        (!upper || property(state, upper, 'open') === String(expected)))
      assert.ok(open(false), `${name} must start closed`)
      use(upper ?? pos, 1, [0.5, 1, 0.5])
      if (enabled && !remainsClosed) {
        await wait(() => open(true), `${name} did not open for actor and observer`)
        use(pos, 1, [0.5, 1, 0.5])
        await wait(() => open(false), `${name} did not close for actor and observer`)
      } else {
        await sendFence()
        assert.ok(open(false), `${name} should not open`)
      }
    }
    console.log(`PASS ${actor.version}: new wood doors, trapdoors and gates honor opt-in; manual iron still refused (block-use flag ${enabled}).`)
    return
  }
  if (railBucketFixture) {
    const cells = [[at(0, 2), 'north_south', 0], [at(-2, 1), 'east_west', 90]]
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const equip = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot.inventory.updateSlot(36 + slot, item)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    const filled = () => actor.bot.inventory.slots.slice(5, 46)
      .reduce((n, item) => n + (item?.name === 'water_bucket' ? item.count : 0), 0)
    const lift = async pos => {
      const above = [pos.x + 0.5, 6, pos.z + 0.5]
      const before = actor.positions
      actor.bot.chat('/tp ' + above.join(' '))
      await wait(() => actor.positions > before && equal(actor.position, above), 'bucket eye-column teleport failed')
      positionPacket(actor, above, false)
      await sendFence()
    }
    const ground = onGround => actor.legacy ? { onGround } :
      { flags: { onGround, hasHorizontalCollision: false } }
    const trigger = pitch => {
      actor.bot._client.write('look', { yaw: 0, pitch, ...ground(false) })
      actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: pitch } })
    }
    const exact = (pos, shape, wet) => have(pos, 'rail') && prop(pos, 'shape', shape) &&
      (actor.legacy || prop(pos, 'waterlogged', wet)) && have(pos.offset(0, 1, 0), 'air')
    for (const [pos, shape, yaw] of cells) {
      const floor = pos.offset(0, -1, 0)
      actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
      await wait(() => have(floor, 'air'), 'grass did not clear for exact rail support')
      await place('stone', 0, floor)
      actor.bot._client.write('look', { yaw, pitch: 0, ...ground(true) })
      await place('rail', 5, pos)
      assert.ok(exact(pos, shape, false), 'actual independent dry ordinary rail shape missing')
    }
    const wet = enabled && !actor.legacy
    equip('water_bucket', 6)
    for (const [pos, shape] of cells) {
      await lift(pos)
      trigger(0)
      await sendFence()
      assert.ok(exact(pos, shape, false), 'horizontal fill changed the rail')
      console.log(`CONTROL ${actor.version}: actual dry ordinary ${shape} rail survives horizontal bucket (flag ${enabled}).`)
      trigger(90)
      await sendFence()
      assert.ok(exact(pos, shape, wet) && filled() === 1,
        'vertical water bucket did not preserve the shape and apply exact contained water')
    }
    actor.bot.inventory.updateSlot(42, null)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(null) })
    equip('bucket', 4)
    for (const [pos, shape] of cells) {
      await lift(pos)
      trigger(90)
      await sendFence()
      assert.ok(exact(pos, shape, false) && filled() === Number(wet) && actor.bot.inventory.slots[40]?.name === 'bucket',
        'vertical empty bucket did not drain without altering the rail or duplicating buckets')
    }
    console.log(`PASS ${actor.version}: native straight rails honor bucket roundtrip and exact shape (flag ${enabled}).`)
    return
  }
  if (candleDrainFixture || seededContainedDrain) {
    const lantern = actor.bot.registry.itemsByName.waxed_oxidized_copper_lantern
      ? 'waxed_oxidized_copper_lantern' : 'soul_lantern'
    const wetFirst = at(0, 2).offset(0, -1, 0)
    const wetSecond = at(-2, 1).offset(0, -1, 0)
    const fixtures = signDrainFixture ? [['oak_sign', wetFirst, 8], ['spruce_sign', wetSecond, 12]]
      : pickleDrainFixture ? [['sea_pickle', wetFirst, 4], ['sea_pickle', wetSecond, 1]]
        : lanternDrainFixture ? [['lantern', wetFirst, 1], [lantern, wetSecond, 1]]
          : [['red_candle', at(0, 2), 2], ['candle', at(-2, 1), 1]]
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const detail = (pos, expected) => signDrainFixture ? prop(pos, 'rotation', expected)
      : pickleDrainFixture ? prop(pos, 'pickles', expected)
        : lanternDrainFixture ? prop(pos, 'hanging', false)
          : prop(pos, 'candles', expected) && prop(pos, 'lit', false)
    const equip = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot.inventory.updateSlot(36 + slot, item)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    const filled = () => actor.bot.inventory.slots.slice(5, 46)
      .reduce((n, item) => n + (item?.name === 'water_bucket' ? item.count : 0), 0)
    const lift = async pos => {
      const above = [pos.x + 0.5, 6, pos.z + 0.5]
      const before = actor.positions
      actor.bot.chat('/tp ' + above.join(' '))
      await wait(() => actor.positions > before && equal(actor.position, above), 'bucket eye-column teleport failed')
      positionPacket(actor, above, false)
      await sendFence()
    }
    const dryStone = at(0, -2)
    if (!seededContainedDrain) await place('stone', 0, dryStone)
    equip('bucket', 4)
    if (actor.legacy && !seededContainedDrain) {
      await lift(dryStone)
      actor.bot._client.write('look', { yaw: 0, pitch: 90, onGround: false })
      actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence })
      await sendFence()
      assert.ok(have(dryStone, 'stone') && filled() === 0 && !actor.bot.registry.itemsByName.candle,
        'legacy dry stone bucket control changed')
      console.log('PASS 1.16.5: actual empty bucket left dry stone unchanged; no candle item.')
      return
    }
    for (const [name, pos, stack] of fixtures) {
      const floor = pos.offset(0, -1, 0)
      if (seededContainedDrain) {
        assert.ok(have(pos, 'water') && prop(pos, 'level', 0) && have(floor, 'stone'),
          'exact seeded source and stone support must be visible')
        if (signDrainFixture) {
          const ground = actor.legacy ? { onGround: true } :
            { flags: { onGround: true, hasHorizontalCollision: false } }
          actor.bot._client.write('look', { yaw: (stack - 8) * 22.5, pitch: 0, ...ground })
        }
        await place(name, 5, pos)
        if (pickleDrainFixture) for (let count = 2; count <= stack; count++) {
          use(pos, 1)
          await wait(() => detail(pos, count), 'actual wet sea-pickle stack did not grow')
        }
      } else {
        actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
        await wait(() => have(floor, 'air'), 'fixture grass was not removed')
        await place('stone', 0, floor)
        await place(name, 5, pos)
        if (stack === 2) use(pos, 1)
        await wait(() => detail(pos, stack), 'actual contained-water fixture did not form')
        equip('water_bucket', 6)
        use(pos, 1)
      }
      await wait(() => prop(pos, 'waterlogged', true) && detail(pos, stack),
        'actual fixture did not retain water')
    }
    actor.bot.inventory.updateSlot(42, null)
    actor.bot._client.write('set_creative_slot', { slot: 42, item: Item.toNotch(null) })
    select(4)
    assert.equal(filled(), 0)
    for (const [name, pos, count] of fixtures) {
      await lift(pos)
      const ground = actor.legacy ? { onGround: false } :
        { flags: { onGround: false, hasHorizontalCollision: false } }
      const trigger = pitch => {
        actor.bot._client.write('look', { yaw: 0, pitch, ...ground })
        actor.bot._client.write('use_item', { hand: 0, sequence: ++actor.sequence, rotation: { x: 0, y: pitch } })
      }
      const seen = filled()
      trigger(0)
      await sendFence()
      assert.ok(prop(pos, 'waterlogged', true) && filled() === seen, 'horizontal empty bucket drained the target')
      console.log(`CONTROL ${actor.version}: native wet ${name} (fixture detail ${count}) survives a horizontal bucket (flag ${enabled}).`)
      trigger(90)
      await sendFence()
      assert.ok(have(pos, name) && prop(pos, 'waterlogged', !enabled) && detail(pos, count) && filled() === Number(enabled) &&
        actor.bot.inventory.slots[40]?.name === 'bucket',
      'vertical empty bucket did not preserve the exact block state and bucket count')
    }
    console.log(`PASS ${actor.version}: real vertical bucket honors contained-water drain opt-in and does not duplicate water (flag ${enabled}).`)
    return
  }
  if (wetRailFloorFixture) {
    const target = at(-2, 2).offset(0, -1, 0)
    const floor = target.offset(0, -1, 0)
    const have = (pos, name) => both(state => block(state, pos)?.name === name)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    assert.ok(have(target, 'water') && prop(target, 'level', 0) && have(floor, 'stone'),
      'exact seeded source and its stone floor must be visible')
    if (actor.legacy) {
      console.log('PASS 1.16.5: exact seeded source and stone unchanged; rails cannot waterlog on this protocol.')
      return
    }
    const rail = wetDetectorRailFloorFixture ? 'detector_rail' : 'rail'
    await place(rail, 1, target)
    const shape = property(actor, target, 'shape')
    const mounted = () => have(target, rail) && prop(target, 'waterlogged', true) &&
      prop(target, 'shape', shape) && (!wetDetectorRailFloorFixture || prop(target, 'powered', false))
    await wait(mounted, 'actual rail was not waterlogged, flat and inactive')
    assert.ok(['east_west', 'north_south'].includes(shape), 'fixture rail must be flat and straight')
    actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
    await wait(() => have(floor, 'air'), 'known stone support did not break')
    console.log(`CONTROL ${actor.version}: actual waterlogged ${rail} placed and stone floor broken (flag ${enabled}).`)
    await sendFence()
    await wait(() => enabled
      ? have(target, 'water') && prop(target, 'level', 0)
      : mounted(),
    'rail floor loss did not restore the expected cell state')
    console.log(`PASS ${actor.version}: removing the stone beneath isolated rail follows opt-in (${enabled}).`)
    return
  }
  if (candleBucketFixture) {
    const useEnabled = enabled || wetCandleFloorFixture
    const cauldron = at(0, -2)
    const cake = at(-1, 0)
    const pots = [['red_candle', at(0, 2), 2], ['candle', at(2, 0), 1]]
    const have = (pos, b) => both(state => block(state, pos)?.name === b)
    const prop = (pos, key, value) => both(state => property(state, pos, key) === String(value))
    const equip = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    await place('cauldron', 0, cauldron)
    equip('water_bucket', 6)
    use(cauldron, 1, [0.5, 1, 0.5])
    await sendFence()
    const cauldronName = actor.legacy || !useEnabled ? 'cauldron' : 'water_cauldron'
    await wait(() => have(cauldron, cauldronName) &&
      (useEnabled ? prop(cauldron, 'level', 3) : !actor.legacy || prop(cauldron, 'level', 0)),
    'ordinary bucket/cauldron control did not match block-use setting')
    if (actor.legacy) {
      assert.ok(!actor.bot.registry.itemsByName.candle, 'later candle is not a legacy item')
      console.log(`PASS 1.16.5: actual legacy water bucket and cauldron unchanged (flag ${useEnabled}).`)
      return
    }
    await place('cake', 0, cake)
    equip('red_candle', 5)
    use(cake, 1)
    await wait(() => have(cake, useEnabled ? 'red_candle_cake' : 'cake'), 'cake control did not match block-use flag')
    select(6)
    use(cake, 1, [0.5, 0.8, 0.5])
    await sendFence()
    assert.ok(have(cake, useEnabled ? 'red_candle_cake' : 'cake') && have(cake.offset(0, 1, 0), 'air'),
      'water bucket edited the decorative cake control')
    equip('flint_and_steel', 7)
    for (const [name, pos, stack] of pots) {
      const exact = (wet, lit) => have(pos, name) && prop(pos, 'candles', stack) &&
        prop(pos, 'waterlogged', wet) && prop(pos, 'lit', lit)
      if (wetCandleFloorFixture) {
        const floor = pos.offset(0, -1, 0)
        actor.bot._client.write('block_dig', { status: 0, location: floor, face: 1, sequence: ++actor.sequence })
        await wait(() => have(floor, 'air'), 'grass did not clear for exact stone support')
        await place('stone', 0, floor)
      }
      await place(name, 5, pos)
      if (stack === 2) use(pos, 1)
      await wait(() => exact(false, false), 'actual dry candle stack did not form')
      select(7)
      use(pos, 1)
      await wait(() => exact(false, useEnabled), 'flint control did not match expected candle lit state')
      if (survivalCandleSnuff) {
        actor.bot.chat('/gamemode survival')
        await wait(() => actor.bot.game.gameMode === 'survival', 'candle snuffer did not enter Survival')
        use(pos, 1)
        await sendFence()
        assert.ok(exact(false, useEnabled), 'held Survival ignition tool changed the established control')
        select(8)
        use(pos, 1, [0.5, 0.6, 0.5])
        await sendFence()
        await wait(() => exact(false, false), 'empty Survival hands did not snuff the exact dry stack')
        actor.bot.chat('/gamemode creative')
        await wait(() => actor.bot.game.gameMode === 'creative', 'candle snuffer did not return to Creative')
        select(7)
        use(pos, 1)
        await wait(() => exact(false, useEnabled), 'could not restore the creative ignition control')
        console.log(`PASS ${actor.version}: Survival empty-hand snuff preserves candle count and dry state (flag ${useEnabled}).`)
      }
      select(6)
      use(pos, 1)
      await sendFence()
      if (stack === 2) console.log(`CONTROL ${actor.version}: actual water bucket on native stacked red candles after flint/cauldron controls.`)
      await wait(() => exact(useEnabled, false), 'water bucket did not waterlog and extinguish the exact candle stack')
      use(pos, 1)
      select(7)
      use(pos, 1)
      await sendFence()
      assert.ok(exact(useEnabled, false), 'repeated bucket or ignition changed the exact wet candle stack')
      const remove = wetCandleFloorFixture ? pos.offset(0, -1, 0) : pos
      actor.bot._client.write('block_dig', { status: 0, location: remove, face: 1, sequence: ++actor.sequence })
      if (wetCandleFloorFixture) {
        await wait(() => have(remove, 'air'), 'actual centered stone floor did not break')
        console.log(`CONTROL ${actor.version}: actual stone floor broke below the exact wet ${name} (flag ${enabled}).`)
        await sendFence()
        await wait(() => enabled ? have(pos, 'water') && prop(pos, 'level', 0) : exact(true, false),
          'wet candle did not restore its exact source on direct floor removal')
      } else {
        await wait(() => enabled ? have(pos, 'water') && prop(pos, 'level', 0) : have(pos, 'air'),
          'candle removal did not preserve exactly the contained source or dry air')
      }
    }
    console.log(`PASS ${actor.version}: direct bucket contains water in ordinary candles and preserves color/count (flag ${enabled}).`)
    return
  }
  if (cakeFixture) {
    const cake = at(-1, 1)
    await place('cake', 0, cake)
    const equip = (name, slot) => {
      const item = new Item(actor.bot.registry.itemsByName[name].id, 1)
      actor.bot._client.write('set_creative_slot', { slot: 36 + slot, item: Item.toNotch(item) })
      select(slot)
    }
    if (actor.bot.registry.itemsByName.candle) {
      for (const [pos, item] of [[at(-1, 2), 'candle'], [at(1, 1), 'red_candle']]) {
        await place('cake', 0, pos)
        equip(item, 5)
        use(pos, 1)
        if (enabled) {
          const lit = expected => both(state => block(state, pos)?.name === item + '_cake' &&
            String(property(state, pos, 'lit')) === String(expected))
          await wait(() => lit(false), 'whole cake did not take the exact unlit candle')
          equip('flint_and_steel', 6)
          use(pos, 1, [0.5, 0.8, 0.5])
          await wait(() => lit(true), 'flint and steel did not light the cake candle')
          select(4)
          use(pos, 1, [0.5, 0.5, 0.5])
          await sendFence()
          assert.ok(lit(true), 'low hit on the cake should not extinguish its candle')
          use(pos, 1, [0.5, 0.8, 0.5])
          await wait(() => lit(false), 'empty hand did not extinguish the upper cake candle')
        } else {
          await sendFence()
          assert.ok(both(state => block(state, pos)?.name === 'cake'), 'disabled opt-in unexpectedly transformed a cake')
        }
      }
    }
    if (actor.bot.registry.itemsByName.candle) {
      const floorCandle = at(1, -1)
      await place('red_candle', 5, floorCandle)
      use(floorCandle, 1)
      const lit = expected => both(state => block(state, floorCandle)?.name === 'red_candle' &&
        String(property(state, floorCandle, 'lit')) === String(expected) &&
        String(property(state, floorCandle, 'candles')) === '2')
      await wait(() => lit(false), 'dry candle stack fixture did not form')
      equip('flint_and_steel', 6)
      use(floorCandle, 1)
      if (enabled) {
        await wait(() => lit(true), 'ordinary candle stack failed to light')
        select(4)
        use(floorCandle, 1, [0.5, 0.5, 0.5])
        await wait(() => lit(false), 'ordinary candle stack did not extinguish')
      } else {
        await sendFence()
        assert.ok(lit(false), 'disabled experiment lit an ordinary candle')
      }
    }
    select(4)
    const vitals = []
    actor.bot._client.on('update_health', packet => vitals.push([packet.food, packet.foodSaturation]))
    const observed = (food, saturation) => vitals.at(-1)?.[0] === food &&
      Math.abs(vitals.at(-1)?.[1] - saturation) < 0.00001
    const hasBites = bites => both(state => property(state, cake, 'bites') === String(bites))
    const bite = (direction = 1, hand = 0, sequence = ++actor.sequence) => actor.bot._client.write('block_place', {
      hand, location: cake, direction, cursorX: 0.5, cursorY: 0.5, cursorZ: 0.5,
      insideBlock: false, worldBorderHit: false, sequence
    })
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'cake eater did not enter Survival')
    await sendFence()
    bite()
    await sendFence()
    assert.ok(hasBites(0), 'full player should not consume cake')
    for (const [amount, food] of [[20, 20], [20, 15], [20, 10], [16, 6]]) {
      actor.bot.chat('/morecore test-vitals exhaust ' + amount)
      await wait(() => observed(food, 0), 'failed to prepare hungry cake eater')
    }
    const first = vitals.length
    bite(0)
    bite(1, 1)
    await sendFence()
    assert.ok(hasBites(0) && vitals.length === first, 'unreachable face or offhand should not eat cake')
    if (cakeHeldFixture) {
      const dropped = []
      const removed = new Set()
      let completed = 0
      actor.bot._client.on('spawn_entity', packet => {
        if (packet.type === actor.bot.registry.entitiesByName.item.id) dropped.push(packet)
      })
      actor.bot._client.on('entity_destroy', packet => {
        for (const id of packet.entityIds) removed.add(id)
      })
      actor.bot._client.on('entity_status', packet => {
        if (packet.entityId === actor.bot.entity.id && (packet.entityStatus ?? packet.event) === 9) completed++
      })
      actor.bot.chat('/morecore test-item apple 2')
      const exact = () => dropped.find(p => p.x === x + 2 && p.y === floorY + 0.125 && p.z === 5.5)
      await wait(exact, 'trusted local apple fixture did not spawn')
      positionPacket(actor, [x + 2, floorY, 5.5], true)
      const slot = () => actor.bot.inventory.slots.findIndex((stack, index) =>
        index >= 36 && index < 45 && stack?.name === 'apple' && stack.count === 2)
      await wait(() => slot() >= 0 && removed.has(exact().entityId), 'did not collect two trusted apples')
      await teleport(actor, anchor)
      select(slot() - 36)
      await sendFence()
      const expectedSlot = cakeOffhandFixture ? 45 : slot()
      const exactApples = () => actor.bot.inventory.slots[expectedSlot]?.name === 'apple' &&
        actor.bot.inventory.slots[expectedSlot].count === 2
      if (cakeOffhandFixture) {
        actor.bot._client.write('block_dig', {
          status: 6, location: cake, face: 0, sequence: ++actor.sequence
        })
        await wait(() => exactApples() && slot() < 0, 'did not stage two trusted apples in the offhand')
        const beforeOffhandClick = vitals.length
        bite(1, 1)
        await sendFence()
        assert.ok(hasBites(0) && vitals.length === beforeOffhandClick,
          'offhand block packet bypassed the main-hand cake transaction')
      }
      const before = vitals.length
      if (enabled) actor.bot._client.write('use_item', {
        hand: Number(cakeOffhandFixture), sequence: ++actor.sequence, rotation: { x: 0, y: 0 }
      })
      bite()
      if (enabled) {
        await wait(() => hasBites(1) && observed(8, 0.4), 'cake did not take priority over a held ordinary food')
      }
      await sleep(1750)
      await sendFence()
      assert.equal(vitals.length, before + Number(enabled), 'held food also changed hunger')
      assert.equal(completed, 0, 'cake sent a second timed-use completion')
      assert.ok(hasBites(enabled ? 1 : 0), 'cake bite count disagrees with opt-in')
      assert.ok(exactApples(), 'held apples were not preserved in the same slot')
      console.log(`PASS ${actor.version}: cake with ordinary held food ${enabled ? 'takes one slice and cancels pending food without debit' : 'remains disabled'}.`)
      return
    }
    if (!enabled) {
      bite()
      await sendFence()
      assert.ok(hasBites(0) && vitals.length === first, 'food flag alone should not enable cake use')
      console.log(`PASS ${actor.version}: cake stays unchanged when the block-use flag is disabled.`)
      return
    }
    for (let count = 1; count <= 7; count++) {
      const sequence = ++actor.sequence
      bite(1, 0, sequence)
      await wait(() => observed(6 + count * 2, count * 0.4) &&
        (count === 7 ? both(state => block(state, cake)?.name === 'air') : hasBites(count)),
      'cake bite did not change hunger and the block exactly once')
      if (!actor.legacy && count === 1) {
        bite(1, 0, sequence)
        await sendFence()
        assert.ok(hasBites(1) && vitals.length === first + 1, 'modern replay consumed a second slice')
      }
    }
    bite()
    await sendFence()
    assert.equal(vitals.length, first + 7, 'extra click after last slice must not change vitals')
    assert.ok(both(state => block(state, cake)?.name === 'air'))
    if (actor.bot.registry.itemsByName.red_candle) {
      // Separate this setup from the exact seven-slice vitals packet assertions.
      actor.bot.chat('/gamemode creative')
      await wait(() => actor.bot.game.gameMode === 'creative', 'could not replace first cake')
      await place('cake', 0, cake)
      select(4)
      actor.bot.chat('/gamemode survival')
      await wait(() => actor.bot.game.gameMode === 'survival', 'could not test partial cake')
      actor.bot.chat('/morecore test-vitals exhaust 20')
      await wait(() => observed(18, 0), 'could not prepare hunger for partial cake')
      bite()
      await wait(() => hasBites(1), 'partial cake fixture did not take one bite')
      actor.bot.chat('/gamemode creative')
      await wait(() => actor.bot.game.gameMode === 'creative', 'could not test decoration of bitten cake')
      equip('red_candle', 5)
      use(cake, 1)
      await sendFence()
      assert.ok(hasBites(1) && both(state => block(state, cake.offset(0, 1, 0))?.name === 'air'),
        'a partially eaten cake should not take a candle')
    }
    console.log(`PASS ${actor.version}: placed cake has exactly seven atomic slices, each restoring 2 hunger and 0.4 saturation; supported whole cakes take the correct candle.`)
    return
  }
  await place('oak_door', 0, door, doorTop)
  if (doorSoundFixture) {
    const heard = states.map(state => {
      const events = []
      for (const packet of ['named_sound_effect', 'sound_effect']) {
        state.bot._client.on(packet, event => {
          const name = event.soundName ?? event.sound?.data?.soundName
          if (name?.startsWith('minecraft:block.wooden_door.')) events.push({ name, event })
        })
      }
      return events
    })
    const open = value => both(state => [door, doorTop]
      .every(pos => property(state, pos, 'open') === String(value)))
    select(4)
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'door sound fixture did not enter Survival')
    await sendFence()
    assert.ok(open(false))
    use(doorTop, 1, [0.5, 1, 0.5])
    if (enabled) {
      await wait(() => open(true) && heard[1].length >= 1, 'opening both halves did not sound for observer')
      use(door, 1, [0.5, 1, 0.5])
      await wait(() => open(false) && heard[1].length >= 2, 'closing both halves did not sound for observer')
    }
    await sendFence()
    assert.ok(open(false), 'default-off door silently changed state')
    assert.deepEqual(heard[0], [], 'actor must not receive duplicate predicted audio')
    assert.deepEqual(heard[1].map(({ name }) => name), enabled
      ? ['minecraft:block.wooden_door.open', 'minecraft:block.wooden_door.close']
      : [])
    if (enabled) {
      for (const [index, pos] of [doorTop, door].entries()) {
        const { event } = heard[1][index]
        assert.equal(event.x, pos.x * 8 + 4)
        assert.equal(event.y, pos.y * 8 + 4)
        assert.equal(event.z, pos.z * 8 + 4)
      }
    }
    console.log(`PASS ${actor.version}: wooden door observer audio ${enabled ? 'plays once per committed action' : 'remains disabled'}.`)
    return
  }
  await place('oak_trapdoor', 1, trapdoor)
  await place('lever', 2, lever)
  await place('iron_door', 3, iron, ironTop)
  const copperDoor = at(2, 2)
  const copperTop = copperDoor.offset(0, 1, 0)
  const copperTrap = at(2, -2)
  const copperSupported = Boolean(actor.bot.registry.itemsByName.exposed_copper_door)
  if (copperSupported) {
    await place('exposed_copper_door', 5, copperDoor, copperTop)
    await place('waxed_oxidized_copper_trapdoor', 6, copperTrap)
  } else {
    assert.equal(actor.version, '1.16.5', 'expected copper door items in supported modern version')
  }
  const openNote = at(-2, 2)
  const coveredNote = at(-2, -2)
  await place('note_block', 7, openNote)
  await place('note_block', 7, coveredNote)
  const cover = coveredNote.offset(0, 1, 0)
  actor.bot.chat(`/setblock ${cover.x} ${cover.y} ${cover.z} stone`)
  await wait(() => both(state => block(state, cover)?.name === 'stone'), 'note cover did not replicate')
  const drumBase = at(3, 1)
  const drumNote = drumBase.offset(0, 1, 0)
  await place('stone', 8, drumBase)
  await place('note_block', 7, drumNote)
  const additionalNotes = [
    { base: at(-3, 0), material: 'oak_planks', instrument: 'bass' },
    { base: at(3, -1), material: 'sand', instrument: 'snare' }
  ]
  for (const note of additionalNotes) {
    note.position = note.base.offset(0, 1, 0)
    await place(note.material, 8, note.base)
    await place('note_block', 7, note.position)
  }
  const extraNotes = process.env.MC_PLAIN_NOTE_BASES === '1' ? [
    ['gold_block', 'bell'], ['clay', 'flute'], ['packed_ice', 'chime'],
    ['bone_block', 'xylophone'], ['white_wool', 'guitar']
  ] : []
  const specialSounds = Object.fromEntries(['bass', 'snare', 'hat', ...extraNotes.map(([, instrument]) => instrument)]
    .map(instrument => [instrument, states.map(() => [])]))
  for (const [index, state] of states.entries()) {
    for (const packet of ['named_sound_effect', 'sound_effect']) {
      state.bot._client.on(packet, event => {
        const name = event.soundName ?? event.sound?.data?.soundName
        const base = 'minecraft:block.note_block.'
        if (typeof name !== 'string' || !name.startsWith(base)) return
        specialSounds[name.slice(base.length)]?.[index].push(event)
      })
    }
  }
  const drum = states.map(state => {
    const notes = []
    for (const packet of ['named_sound_effect', 'sound_effect']) {
      state.bot._client.on(packet, event => {
        if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.basedrum') {
          notes.push(event)
        }
      })
    }
    return notes
  })
  const harp = states.map(state => {
    const notes = []
    for (const packet of ['named_sound_effect', 'sound_effect']) {
      state.bot._client.on(packet, event => {
        if ((event.soundName ?? event.sound?.data?.soundName) === 'minecraft:block.note_block.harp') {
          notes.push(event)
        }
      })
    }
    return notes
  })
  select(4)
  actor.bot.chat('/gamemode survival')
  await wait(() => actor.bot.game.gameMode === 'survival', 'missing survival mode after creative fixture setup')
  await sendFence()
  const checkDoor = (lower, upper, expected) => both(state =>
    property(state, lower, 'open') === String(expected) &&
    property(state, upper, 'open') === String(expected))
  const checkSingle = (position, key, expected) => both(state => property(state, position, key) === String(expected))
  assert.ok(checkDoor(door, doorTop, false))
  assert.ok(checkDoor(iron, ironTop, false))
  assert.ok(checkSingle(trapdoor, 'open', false))
  assert.ok(checkSingle(lever, 'powered', false))

  assert.ok(checkSingle(openNote, 'note', 0) && checkSingle(coveredNote, 'note', 0))
  use(openNote, 1)
  use(coveredNote, 2)
  if (enabled) {
    await wait(() => checkSingle(openNote, 'note', 1) && checkSingle(coveredNote, 'note', 1) &&
      harp.every(notes => notes.length >= 1), 'harp tune did not replicate note and sound')
  }
  await sendFence(actor)
  await sendFence(viewer)
  assert.ok(checkSingle(openNote, 'note', enabled ? 1 : 0))
  assert.ok(checkSingle(coveredNote, 'note', enabled ? 1 : 0))
  for (const notes of harp) {
    assert.equal(notes.length, enabled ? 1 : 0, 'covered or disabled harp produced audio')
    if (enabled) {
      const [heard] = notes
      assert.equal(heard.soundCategory, actor.legacy ? 2 : 'record')
      assert.equal(heard.volume, 3)
      assert.equal(heard.pitch, Math.fround(2 ** (-11 / 12)))
    }
  }
  assert.ok(checkSingle(drumNote, 'instrument', enabled ? 'basedrum' : 'harp'))
  assert.ok(checkSingle(drumNote, 'note', 0))
  use(drumNote, 1)
  if (enabled) {
    await wait(() => checkSingle(drumNote, 'note', 1) && drum.every(notes => notes.length >= 1),
      'stone drum did not tune or play')
  }
  await sendFence(actor)
  await sendFence(viewer)
  assert.ok(checkSingle(drumNote, 'note', enabled ? 1 : 0))
  for (const notes of drum) {
    assert.equal(notes.length, enabled ? 1 : 0)
    if (enabled) {
      assert.equal(notes[0].soundCategory, actor.legacy ? 2 : 'record')
      assert.equal(notes[0].volume, 3)
      assert.equal(notes[0].pitch, Math.fround(2 ** (-11 / 12)))
    }
  }
  for (const notes of harp) assert.equal(notes.length, enabled ? 1 : 0, 'stone drum played harp')
  if (enabled) console.log(`PASS ${actor.version}: stone base selects and plays exact basedrum, not harp.`)
  if (enabled) console.log(`PASS ${actor.version}: harp tuning and exact record sound; blocked cover only suppresses audio.`)

  const baseCoordinates = [drumBase.x, drumBase.y, drumBase.z].join(' ')
  for (const [material, instrument] of [['dirt', 'harp'], ['stone', 'basedrum']]) {
    actor.bot.chat(`/setblock ${baseCoordinates} ${material}`)
    await wait(() => both(state => block(state, drumBase)?.name === material) &&
      checkSingle(drumNote, 'instrument', enabled ? instrument : 'harp'),
    'note did not follow edited base instrument')
    await sendFence(actor)
    await sendFence(viewer)
    assert.ok(checkSingle(drumNote, 'note', enabled ? 1 : 0), 'base edit changed the tuned note')
    assert.ok(harp.every(notes => notes.length === (enabled ? 1 : 0)) &&
      drum.every(notes => notes.length === (enabled ? 1 : 0)), 'base edit unexpectedly played a sound')
  }
  if (enabled) console.log(`PASS ${actor.version}: note instrument follows stone/dirt base edits silently.`)

  actor.bot.chat(`/setblock ${baseCoordinates} glass`)
  await wait(() => both(state => block(state, drumBase)?.name === 'glass') &&
    checkSingle(drumNote, 'instrument', enabled ? 'hat' : 'harp'),
  'glass base edit did not silently select hat')
  await sendFence(actor)
  assert.ok(specialSounds.hat.every(events => events.length === 0))
  for (const { position, instrument, before } of [
    ...additionalNotes.map(note => ({ ...note, before: 0 })),
    { position: drumNote, instrument: 'hat', before: enabled ? 1 : 0 }
  ]) {
    assert.ok(checkSingle(position, 'instrument', enabled ? instrument : 'harp'))
    assert.ok(checkSingle(position, 'note', before))
    use(position, 1)
    if (enabled) {
      await wait(() => checkSingle(position, 'note', before + 1) &&
        specialSounds[instrument].every(events => events.length === 1), instrument + ' tune did not play exactly once')
    }
    await sendFence(actor)
    await sendFence(viewer)
    assert.ok(checkSingle(position, 'note', before + Number(enabled)))
    for (const events of specialSounds[instrument]) {
      assert.equal(events.length, Number(enabled))
      if (enabled) {
        assert.equal(events[0].soundCategory, actor.legacy ? 2 : 'record')
        assert.equal(events[0].volume, 3)
        assert.equal(events[0].pitch, Math.fround(2 ** ((before + 1 - 12) / 12)))
      }
    }
  }
  console.log(`PASS ${actor.version}: plank bass, sand snare and glass hat use exact state and sound (block-use flag ${enabled}).`)

  let before = enabled ? 2 : 0
  if (extraNotes.length) {
    actor.bot.chat('/gamemode creative')
    await wait(() => actor.bot.game.gameMode === 'creative', 'missing Creative mode for note bases')
    await sendFence(actor)
  }
  for (const [material, instrument] of extraNotes) {
    select(4)
    actor.bot._client.write('block_dig', { status: 0, location: drumBase, face: 4, sequence: ++actor.sequence })
    await wait(() => both(state => block(state, drumBase)?.name === 'air'), 'old note base was not removed')
    await place(material, 8, drumBase)
    select(4)
    await wait(() => checkSingle(drumNote, 'instrument', enabled ? instrument : 'harp'),
    `${material} did not silently bind ${instrument}`)
    await sendFence(actor)
    await sendFence(viewer)
    assert.ok(checkSingle(drumNote, 'note', before), 'rebinding discarded the pitch')
    assert.ok(specialSounds[instrument].every(events => events.length === 0), 'rebinding produced sound')
    use(drumNote, 1)
    if (enabled) {
      before++
      await wait(() => checkSingle(drumNote, 'note', before) &&
        specialSounds[instrument].every(events => events.length === 1), `${instrument} did not play`)
    }
    await sendFence(actor)
    await sendFence(viewer)
    assert.ok(checkSingle(drumNote, 'note', before))
    for (const events of specialSounds[instrument]) {
      assert.equal(events.length, Number(enabled))
      if (enabled) assert.equal(events[0].pitch, Math.fround(2 ** ((before - 12) / 12)))
    }
  }
  if (extraNotes.length) {
    actor.bot.chat('/gamemode survival')
    await wait(() => actor.bot.game.gameMode === 'survival', 'missing Survival mode after note bases')
    await sendFence(actor)
    console.log(`PASS ${actor.version}: five new note bases preserve pitch on silent edits and play only when enabled (${enabled}).`)
  }

  if (!enabled) {
    use(doorTop, 2, [0.5, 0.5, 0])
    use(trapdoor, 4, [0, 0.5, 0.5])
    use(lever, 3, [0.5, 0.5, 1])
    await sendFence()
    assert.ok(checkDoor(door, doorTop, false), 'default unexpectedly opens oak door')
    assert.ok(checkSingle(trapdoor, 'open', false), 'default unexpectedly opens trapdoor')
    assert.ok(checkSingle(lever, 'powered', false), 'default unexpectedly toggles lever')
    if (copperSupported) {
      use(copperTop, 2)
      use(copperTrap, 4)
      await sendFence()
      assert.ok(checkDoor(copperDoor, copperTop, false))
      assert.ok(checkSingle(copperTrap, 'open', false))
    }
    console.log(`PASS ${actor.version}: ordinary block interaction stays disabled by default.`)
    return
  }

  use(doorTop, 2, [0.5, 0.5, 0])
  await wait(() => checkDoor(door, doorTop, true), 'opening upper half did not set both halves open')
  use(door, 2, [0.5, 0.5, 0])
  await wait(() => checkDoor(door, doorTop, false), 'closing lower half did not set both halves closed')
  for (const expected of [true, false]) {
    use(trapdoor, 4, [0, 0.5, 0.5])
    await wait(() => checkSingle(trapdoor, 'open', expected), 'wrong trapdoor open state')
    use(lever, 3, [0.5, 0.5, 1])
    await wait(() => checkSingle(lever, 'powered', expected), 'wrong lever powered state')
  }
  if (copperSupported) {
    for (const [part, expected] of [[copperTop, true], [copperDoor, false]]) {
      use(part, 2)
      await wait(() => checkDoor(copperDoor, copperTop, expected), 'copper door did not toggle both halves')
      use(copperTrap, 4)
      await wait(() => checkSingle(copperTrap, 'open', expected), 'waxed copper trapdoor did not toggle')
    }
    console.log(`PASS ${actor.version}: copper door and waxed trapdoor toggle by hand.`)
  }
  use(ironTop, 5, [1, 0.5, 0.5])
  use(iron, 5, [1, 0.5, 0.5])
  await sendFence()
  assert.ok(checkDoor(iron, ironTop, false), 'iron door must not open from ordinary use')
  console.log(`PASS ${actor.version}: both door halves follow one click, trapdoor/lever toggle both ways, iron door refused, all replicated to observer.`)
}

try {
  for (const experimental of [false, true]) {
    const server = await launch(experimental ? 'opt-in' : 'default-off', experimental)
    const runProfile = (_, i) => check(server,
      enter(server, profiles[2 * i]), enter(server, profiles[2 * i + 1]), experimental)
    if (daylightDetectorFixture || railLineSwitchFixture || spruceButtonSupportFixture) {
      for (const [i, version] of versions.entries()) await runProfile(version, i)
    } else {
      await Promise.all(versions.map(runProfile))
    }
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
