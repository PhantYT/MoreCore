//! `morecore.toml`: settings beyond `server.properties`.

use serde::Deserialize;

/// Written when the file does not exist.
pub const DEFAULT_FILE: &str = r#"# MoreCore settings. Vanilla settings live in server.properties.

[network]
# zlib level for compressed packets: 1 = least CPU ... 9 = least traffic.
compression-level = 4
# A client whose unsent data exceeds this is disconnected ("too slow").
max-outbound-queue-mb = 32
# Packets per second a client may send before it is kicked (0 = no limit).
packet-limit-per-second = 500
# Minimum time between logins from one IP address in milliseconds (0 = off). Not applied behind a
# proxy, where every player comes from the proxy's address.
connection-throttle-ms = 4000
# Require HAProxy PROXY v1/v2 before Minecraft framing (not Velocity forwarding).
# Keep disabled unless bridges on this listener send the preamble.
proxy-protocol = false
proxy-protocol-trusted-ips = []

[proxy]
# none | velocity | bungeecord
#   velocity   - Velocity "modern" forwarding (recommended). Set player-info-forwarding-mode = "modern"
#                in velocity.toml and put the same secret here or in velocity-secret-file.
#   bungeecord - BungeeCord/Waterfall legacy forwarding (ip_forward: true). Use BungeeGuard tokens,
#                otherwise anyone who can reach this port can log in as any player.
mode = "none"
velocity-secret = ""
velocity-secret-file = "forwarding.secret"
bungeeguard-tokens = []

[threading]
# regions | single (the latter keeps all players and chunks together).
mode = "regions"
# 0 = choose a pool size based on available CPUs.
tick-threads = 0

[bridge]
# Disabled until the live Java bridge is available. The offline checks do not need it.
enabled = false

[chunks]
# Chunks sent per tick to a 1.16.5 client (1.21.x clients pace the server themselves).
legacy-sends-per-tick = 16

[world]
# Optional nearby block-placement audio for a small wood/stone/glass whitelist.
experimental-placement-sound = false
# Optional main-hand daylight detector inversion with a one-shot clear-sky sample.
# Requires volatile block use and disabled experimental weather.
experimental-daylight-detector-use = false
# Sample confirmed loaded detectors at the native world-age phase (no redstone consumers).
experimental-daylight-detector-periodic = false
# Optional horizontal comparators. Requires volatile block use and direct redstone.
experimental-comparators = false
# Operator test fixtures for static server-created ground items (no drops/physics).
experimental-ground-items = false
# Optional destructive contact of ordinary dropped items fully inside known cactus.
experimental-cactus-item-contact = false
# Exact centered contact with a lit dry campfire. Requires volatile experimental vitals.
experimental-campfire-contact = false
# Merge eligible exact-position static item drops within a volatile region.
experimental-static-item-merging = false
# Optional backed Survival sponge absorption. Requires volatile bounded source pockets.
experimental-survival-sponge-pockets = false
# 3x3 workbench furnace slice. Requires volatile experimental plain inventory.
experimental-workbench = false
# Session-only native furnace: beef with coal, requires volatile plain inventory.
experimental-furnace = false
experimental-furnace-retain-heat = false
# Optional singleton bucket draw from a full water cauldron.
experimental-survival-cauldron-water = false
experimental-survival-cauldron-lava-draw = false
# Optional singleton lava bucket refill of an empty modern cauldron.
experimental-survival-cauldron-lava-refill = false
experimental-survival-cauldron-refill = false
# Optional starvation damage; requires volatile vitals, not experimental food.
experimental-starvation = false
# Faster vanilla-shaped regeneration only at full food with positive saturation.
experimental-saturated-regen = false
# Optional stationary empty-hand mining on a limited no-loot stone whitelist.
experimental-survival-mining = false
# Timed empty-hand melon/pumpkin loot; needs volatile mining and ground items.
experimental-ripe-fruit-harvest = false
# Timed empty-hand clay ball harvest; needs volatile mining and ground items.
experimental-clay-harvest = false
experimental-shroomlight-harvest = false
experimental-sponge-harvest = false
# Optional attested Survival sugar-cane planting on real wet substrate.
experimental-survival-cane-planting = false
experimental-survival-cactus-planting = false
# Consume one trusted berry when manually planting a new bush in Survival.
experimental-survival-berry-planting = false
# Sugar cane base/center harvest with at most three exposed segments.
experimental-sugar-cane-column-harvest = false
# Empty-hand sea pickle harvest; requires volatile world and ground drops.
experimental-sea-pickle-harvest = false
# Empty-hand harvest of complete tall flowers from their lower half.
experimental-tall-flower-harvest = false
# Initial dimension: overworld, nether, or end.
dimension = "overworld"
# flat generates missing terrain; pregen-only keeps missing chunks read-only in an imported persistent world or group.
generator = "flat"
# Run all three flat worlds on the same server.
multiworld = false
# Allow bounded background loading for portal exit searches in persistent multiworld mode.
portal-preload = false
# Save terrain and player data to disk. Multiworld uses morecore-multiworld.
# Standalone saves stay in morecore-world, morecore-world-nether, or morecore-world-end.
# They are not moved into the multiworld save or merged automatically.
persistent = false
# Inspect validated retained single chests in existing persistent chunks.
experimental-retained-chest-view = false
# Transactional shift-click only. Requires persistent, retained view, one dimension, and Unix.
experimental-retained-chest-transfer = false
# Interval for online player and level checkpoints in persistent mode; 0 disables periodic saves.
autosave-interval-seconds = 60
# Overworld terrain settings (also used if multiworld starts in Nether or End).
# Y of the first flat layer. Vanilla 1.18+ starts at the bottom of the world (-64); 0 keeps the
# ground inside the 0..255 range that 1.16.5 clients can see.
flat-base-y = 0
# Flat layers from the bottom up: "count*block" separated by commas.
flat-layers = "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block"
flat-biome = "minecraft:plains"
"#;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case")]
pub struct CoreFile {
    pub network: NetworkSection,
    pub threading: ThreadingSection,
    pub proxy: ProxySection,
    pub chunks: ChunksSection,
    pub world: WorldSection,
    pub bridge: BridgeSection,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case", deny_unknown_fields)]
pub struct BridgeSection {
    pub enabled: bool,
    pub java_home: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case")]
pub struct NetworkSection {
    pub compression_level: i32,
    pub max_outbound_queue_mb: u32,
    pub packet_limit_per_second: u32,
    pub connection_throttle_ms: u32,
    pub proxy_protocol: bool,
    pub proxy_protocol_trusted_ips: Vec<String>,
}

impl Default for NetworkSection {
    fn default() -> Self {
        Self {
            compression_level: 4,
            max_outbound_queue_mb: 32,
            packet_limit_per_second: 500,
            connection_throttle_ms: 4000,
            proxy_protocol: false,
            proxy_protocol_trusted_ips: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case")]
pub struct ProxySection {
    pub mode: String,
    pub velocity_secret: String,
    pub velocity_secret_file: String,
    pub bungeeguard_tokens: Vec<String>,
}

impl Default for ProxySection {
    fn default() -> Self {
        Self {
            mode: "none".into(),
            velocity_secret: String::new(),
            velocity_secret_file: "forwarding.secret".into(),
            bungeeguard_tokens: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case")]
pub struct ChunksSection {
    pub legacy_sends_per_tick: u32,
}

impl Default for ChunksSection {
    fn default() -> Self {
        Self {
            legacy_sends_per_tick: 16,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case")]
pub struct WorldSection {
    pub experimental_regional_chicken: bool,
    pub experimental_regional_chicken_step: bool,
    pub experimental_snowball_flight: bool,
    pub experimental_cow_milking: bool,
    pub experimental_chicken_egg: bool,
    pub experimental_spar_chicken_heal: bool,
    pub experimental_falling_blocks: bool,
    pub experimental_falling_concrete_powder: bool,
    pub experimental_falling_water_sources: bool,
    pub experimental_falling_powder_water_contact: bool,
    pub experimental_ground_items: bool,
    pub experimental_cactus_item_contact: bool,
    pub experimental_static_item_merging: bool,
    pub experimental_wheat_harvest: bool,
    pub experimental_carrot_harvest: bool,
    pub experimental_beetroot_harvest: bool,
    pub experimental_potato_harvest: bool,
    pub experimental_nether_wart_harvest: bool,
    pub experimental_cocoa_harvest: bool,
    pub experimental_stem_harvest: bool,
    pub experimental_sugar_cane_harvest: bool,
    pub experimental_sugar_cane_column_harvest: bool,
    pub experimental_sweet_berry_harvest: bool,
    pub experimental_torch_harvest: bool,
    pub experimental_small_flower_harvest: bool,
    pub experimental_fungus_harvest: bool,
    pub experimental_nether_roots_harvest: bool,
    pub experimental_sea_pickle_harvest: bool,
    pub experimental_tall_flower_harvest: bool,
    pub experimental_survival_wheat_planting: bool,
    pub experimental_survival_carrot_planting: bool,
    pub experimental_survival_beetroot_planting: bool,
    pub experimental_survival_potato_planting: bool,
    pub experimental_survival_nether_wart_planting: bool,
    pub experimental_survival_cocoa_planting: bool,
    pub experimental_survival_stem_planting: bool,
    pub experimental_survival_cane_planting: bool,
    pub experimental_survival_cactus_planting: bool,
    pub experimental_survival_berry_planting: bool,
    pub experimental_block_use: bool,
    pub experimental_daylight_detector_use: bool,
    pub experimental_daylight_detector_periodic: bool,
    pub experimental_daylight_detector_lamps: bool,
    pub experimental_survival_cauldron_water: bool,
    pub experimental_survival_cauldron_powder_snow: bool,
    pub experimental_survival_cauldron_lava_draw: bool,
    pub experimental_survival_cauldron_lava_refill: bool,
    pub experimental_survival_cauldron_refill: bool,
    pub experimental_plain_flower_pots: bool,
    pub experimental_static_armor_stand: bool,
    pub experimental_survival_flower_pot_insert: bool,
    pub experimental_survival_flower_pot_extract: bool,
    pub experimental_plain_composters: bool,
    pub experimental_floor_bell_ring: bool,
    pub experimental_ceiling_bell_ring: bool,
    pub experimental_wall_bell_ring: bool,
    pub experimental_dragon_egg_teleport: bool,
    pub experimental_soul_fire_ignition: bool,
    pub experimental_setblock_wall_torch_loss: bool,
    pub experimental_redstone_ore_touch: bool,
    pub experimental_redstone_ore_step: bool,
    pub experimental_placement_sound: bool,
    pub experimental_chests: bool,
    pub experimental_retained_chest_view: bool,
    pub experimental_retained_chest_transfer: bool,
    pub experimental_double_chests: bool,
    pub experimental_chest_transfer: bool,
    pub experimental_pressure_plates: bool,
    pub experimental_concrete_water_contact: bool,
    pub experimental_lava_water_contact: bool,
    pub experimental_flowing_lava_water_contact: bool,
    pub experimental_lava_basalt_contact: bool,
    pub experimental_seagrass_support: bool,
    pub experimental_sponge_source_pockets: bool,
    pub experimental_survival_sponge_pockets: bool,
    pub experimental_nether_sponge_drying: bool,
    pub experimental_lily_pad_surface: bool,
    pub experimental_lily_pad_ice: bool,
    pub experimental_weighted_plates: bool,
    pub experimental_direct_redstone: bool,
    pub experimental_direct_wet_iron_trapdoors: bool,
    pub experimental_direct_iron_doors: bool,
    pub experimental_direct_fence_gates: bool,
    pub experimental_direct_hopper_lock: bool,
    pub experimental_direct_powered_rails: bool,
    pub experimental_direct_wooden_doors: bool,
    pub experimental_door_floor_loss: bool,
    pub experimental_direct_wooden_trapdoors: bool,
    pub experimental_flat_wire: bool,
    pub experimental_sloped_wire: bool,
    pub experimental_crop_soil: bool,
    pub experimental_bamboo_sapling_support: bool,
    pub experimental_mushroom_special_floor: bool,
    pub experimental_dead_bush_soil: bool,
    pub experimental_wet_sea_pickle_support: bool,
    pub experimental_wet_lantern_support: bool,
    pub experimental_wet_ladder_support: bool,
    pub experimental_wet_standing_sign_support: bool,
    pub experimental_scaffolding_stone_pillar: bool,
    pub experimental_scaffolding_stone_cantilever: bool,
    pub experimental_scaffolding_grounding: bool,
    pub experimental_powered_button_support: bool,
    pub experimental_powered_lever_support: bool,
    pub experimental_water_bucket_slab: bool,
    pub experimental_empty_bucket_slab: bool,
    pub experimental_dry_coral_decay: bool,
    pub experimental_dry_coral_plant_decay: bool,
    pub experimental_dry_coral_fan_decay: bool,
    pub experimental_dry_wall_coral_fan_decay: bool,
    pub experimental_tall_flower_soil: bool,
    pub experimental_chorus_flower_support: bool,
    pub experimental_crop_fertilization: bool,
    pub experimental_tall_flower_fertilization: bool,
    pub experimental_natural_crop_growth: bool,
    pub experimental_stem_fruit: bool,
    pub natural_crop_growth_chance_denominator: u32,
    pub experimental_farmland_moisture: bool,
    pub experimental_farmland_water_edits: bool,
    pub experimental_farmland_tilling: bool,
    pub experimental_survival_farmland_tilling: bool,
    pub experimental_survival_path_flatten: bool,
    pub farmland_moisture_interval_ticks: u64,
    pub experimental_repeaters: bool,
    pub experimental_comparators: bool,
    pub experimental_composter_comparator: bool,
    pub experimental_observer_pulses: bool,
    pub experimental_observer_lamps: bool,
    pub experimental_empty_pistons: bool,
    pub experimental_vertical_empty_pistons: bool,
    pub experimental_piston_single_push: bool,
    pub experimental_redstone_torches: bool,
    pub experimental_neighbor_connections: bool,
    pub experimental_flat_plain_rails: bool,
    pub experimental_vine_support_loss: bool,
    pub experimental_vine_ceiling_loss: bool,
    pub experimental_nether_vine_tip_support: bool,
    pub experimental_nether_vine_extension: bool,
    pub experimental_nether_vine_tip_reform: bool,
    pub experimental_nether_vine_short_chain: bool,
    pub experimental_pane_slab_faces: bool,
    pub experimental_snowy_ground: bool,
    pub experimental_campfire_hay_signal: bool,
    pub experimental_wet_campfire_placement: bool,
    pub experimental_dirt_path_cover: bool,
    pub experimental_farmland_stone_cover: bool,
    pub experimental_single_soul_bubble: bool,
    pub experimental_single_magma_bubble: bool,
    pub experimental_ground_drops: bool,
    pub experimental_plain_inventory: bool,
    pub experimental_plain_crafting: bool,
    pub experimental_workbench: bool,
    pub experimental_furnace: bool,
    pub experimental_furnace_shift_stack: bool,
    pub experimental_furnace_retain_heat: bool,
    pub experimental_vitals: bool,
    pub experimental_campfire_contact: bool,
    pub experimental_starvation: bool,
    pub experimental_melee: bool,
    pub experimental_combat_gear: bool,
    pub experimental_persistent_vitals: bool,
    pub experimental_death: bool,
    pub experimental_weather: bool,
    /// Use validated vanilla difficulty from an imported pregenerated world.
    pub use_imported_difficulty: bool,
    pub experimental_food: bool,
    pub experimental_chorus_fruit: bool,
    pub experimental_saturated_regen: bool,
    pub experimental_peaceful_saturation: bool,
    pub experimental_pickaxe_mining: bool,
    pub experimental_survival_mining: bool,
    pub experimental_ripe_fruit_harvest: bool,
    pub experimental_sea_lantern_harvest: bool,
    pub experimental_clay_harvest: bool,
    pub experimental_shroomlight_harvest: bool,
    pub experimental_sponge_harvest: bool,
    pub experimental_glowstone_harvest: bool,
    pub dimension: String,
    pub generator: String,
    pub multiworld: bool,
    pub portal_preload: bool,
    pub persistent: bool,
    pub autosave_interval_seconds: u32,
    pub flat_base_y: i32,
    pub flat_layers: String,
    pub flat_biome: String,
}

impl Default for WorldSection {
    fn default() -> Self {
        Self {
            experimental_regional_chicken: false,
            experimental_regional_chicken_step: false,
            experimental_snowball_flight: false,
            experimental_cow_milking: false,
            experimental_chicken_egg: false,
            experimental_spar_chicken_heal: false,
            experimental_falling_blocks: false,
            experimental_falling_concrete_powder: false,
            experimental_falling_water_sources: false,
            experimental_falling_powder_water_contact: false,
            experimental_survival_mining: false,
            experimental_ripe_fruit_harvest: false,
            experimental_sea_lantern_harvest: false,
            experimental_clay_harvest: false,
            experimental_shroomlight_harvest: false,
            experimental_sponge_harvest: false,
            experimental_glowstone_harvest: false,
            experimental_ground_items: false,
            experimental_cactus_item_contact: false,
            experimental_static_item_merging: false,
            experimental_wheat_harvest: false,
            experimental_carrot_harvest: false,
            experimental_beetroot_harvest: false,
            experimental_potato_harvest: false,
            experimental_nether_wart_harvest: false,
            experimental_cocoa_harvest: false,
            experimental_stem_harvest: false,
            experimental_sugar_cane_harvest: false,
            experimental_sugar_cane_column_harvest: false,
            experimental_sweet_berry_harvest: false,
            experimental_torch_harvest: false,
            experimental_small_flower_harvest: false,
            experimental_fungus_harvest: false,
            experimental_nether_roots_harvest: false,
            experimental_sea_pickle_harvest: false,
            experimental_tall_flower_harvest: false,
            experimental_survival_wheat_planting: false,
            experimental_survival_carrot_planting: false,
            experimental_survival_beetroot_planting: false,
            experimental_survival_potato_planting: false,
            experimental_survival_nether_wart_planting: false,
            experimental_survival_cocoa_planting: false,
            experimental_survival_stem_planting: false,
            experimental_survival_cane_planting: false,
            experimental_survival_cactus_planting: false,
            experimental_survival_berry_planting: false,
            experimental_block_use: false,
            experimental_daylight_detector_use: false,
            experimental_daylight_detector_periodic: false,
            experimental_daylight_detector_lamps: false,
            experimental_survival_cauldron_water: false,
            experimental_survival_cauldron_powder_snow: false,
            experimental_survival_cauldron_lava_draw: false,
            experimental_survival_cauldron_lava_refill: false,
            experimental_survival_cauldron_refill: false,
            experimental_plain_flower_pots: false,
            experimental_static_armor_stand: false,
            experimental_survival_flower_pot_insert: false,
            experimental_survival_flower_pot_extract: false,
            experimental_plain_composters: false,
            experimental_floor_bell_ring: false,
            experimental_ceiling_bell_ring: false,
            experimental_wall_bell_ring: false,
            experimental_dragon_egg_teleport: false,
            experimental_soul_fire_ignition: false,
            experimental_setblock_wall_torch_loss: false,
            experimental_redstone_ore_touch: false,
            experimental_redstone_ore_step: false,
            experimental_placement_sound: false,
            experimental_chests: false,
            experimental_retained_chest_view: false,
            experimental_retained_chest_transfer: false,
            experimental_double_chests: false,
            experimental_chest_transfer: false,
            experimental_pressure_plates: false,
            experimental_concrete_water_contact: false,
            experimental_lava_water_contact: false,
            experimental_flowing_lava_water_contact: false,
            experimental_lava_basalt_contact: false,
            experimental_seagrass_support: false,
            experimental_sponge_source_pockets: false,
            experimental_survival_sponge_pockets: false,
            experimental_nether_sponge_drying: false,
            experimental_lily_pad_surface: false,
            experimental_lily_pad_ice: false,
            experimental_weighted_plates: false,
            experimental_direct_redstone: false,
            experimental_direct_wet_iron_trapdoors: false,
            experimental_direct_iron_doors: false,
            experimental_direct_fence_gates: false,
            experimental_direct_hopper_lock: false,
            experimental_direct_powered_rails: false,
            experimental_direct_wooden_doors: false,
            experimental_door_floor_loss: false,
            experimental_direct_wooden_trapdoors: false,
            experimental_flat_wire: false,
            experimental_sloped_wire: false,
            experimental_crop_soil: false,
            experimental_bamboo_sapling_support: false,
            experimental_mushroom_special_floor: false,
            experimental_dead_bush_soil: false,
            experimental_wet_sea_pickle_support: false,
            experimental_wet_lantern_support: false,
            experimental_wet_ladder_support: false,
            experimental_wet_standing_sign_support: false,
            experimental_scaffolding_stone_pillar: false,
            experimental_scaffolding_stone_cantilever: false,
            experimental_scaffolding_grounding: false,
            experimental_powered_button_support: false,
            experimental_powered_lever_support: false,
            experimental_water_bucket_slab: false,
            experimental_empty_bucket_slab: false,
            experimental_dry_coral_decay: false,
            experimental_dry_coral_plant_decay: false,
            experimental_dry_coral_fan_decay: false,
            experimental_dry_wall_coral_fan_decay: false,
            experimental_tall_flower_soil: false,
            experimental_chorus_flower_support: false,
            experimental_crop_fertilization: false,
            experimental_tall_flower_fertilization: false,
            experimental_natural_crop_growth: false,
            experimental_stem_fruit: false,
            natural_crop_growth_chance_denominator: 1200,
            experimental_farmland_moisture: false,
            experimental_farmland_water_edits: false,
            experimental_farmland_tilling: false,
            experimental_survival_farmland_tilling: false,
            experimental_survival_path_flatten: false,
            farmland_moisture_interval_ticks: 200,
            experimental_repeaters: false,
            experimental_comparators: false,
            experimental_composter_comparator: false,
            experimental_observer_pulses: false,
            experimental_observer_lamps: false,
            experimental_empty_pistons: false,
            experimental_vertical_empty_pistons: false,
            experimental_piston_single_push: false,
            experimental_redstone_torches: false,
            experimental_neighbor_connections: false,
            experimental_flat_plain_rails: false,
            experimental_vine_support_loss: false,
            experimental_vine_ceiling_loss: false,
            experimental_nether_vine_tip_support: false,
            experimental_nether_vine_extension: false,
            experimental_nether_vine_tip_reform: false,
            experimental_nether_vine_short_chain: false,
            experimental_pane_slab_faces: false,
            experimental_snowy_ground: false,
            experimental_campfire_hay_signal: false,
            experimental_wet_campfire_placement: false,
            experimental_dirt_path_cover: false,
            experimental_farmland_stone_cover: false,
            experimental_single_soul_bubble: false,
            experimental_single_magma_bubble: false,
            experimental_ground_drops: false,
            experimental_plain_inventory: false,
            experimental_plain_crafting: false,
            experimental_workbench: false,
            experimental_furnace: false,
            experimental_furnace_shift_stack: false,
            experimental_furnace_retain_heat: false,
            experimental_vitals: false,
            experimental_campfire_contact: false,
            experimental_starvation: false,
            experimental_melee: false,
            experimental_combat_gear: false,
            experimental_persistent_vitals: false,
            experimental_death: false,
            experimental_weather: false,
            use_imported_difficulty: false,
            experimental_food: false,
            experimental_chorus_fruit: false,
            experimental_saturated_regen: false,
            experimental_peaceful_saturation: false,
            experimental_pickaxe_mining: false,
            dimension: "overworld".into(),
            generator: "flat".into(),
            multiworld: false,
            portal_preload: false,
            persistent: false,
            autosave_interval_seconds: 60,
            flat_base_y: 0,
            flat_layers: "minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block".into(),
            flat_biome: "minecraft:plains".into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "kebab-case")]
pub struct ThreadingSection {
    pub mode: String,
    pub tick_threads: usize,
}

impl Default for ThreadingSection {
    fn default() -> Self {
        Self {
            mode: "regions".into(),
            tick_threads: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_matches_defaults() {
        let parsed: CoreFile = toml::from_str(DEFAULT_FILE).unwrap();
        assert_eq!(parsed, CoreFile::default());
    }

    #[test]
    fn partial_files_use_defaults() {
        let parsed: CoreFile = toml::from_str("[proxy]\nmode = \"velocity\"\n").unwrap();
        assert_eq!(parsed.proxy.mode, "velocity");
        assert_eq!(parsed.network.compression_level, 4);
    }
}
