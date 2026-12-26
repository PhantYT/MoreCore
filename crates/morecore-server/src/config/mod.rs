//! Server configuration: `eula.txt`, `server.properties` and `morecore.toml` in the working
//! directory, validated into [`ServerConfig`].

pub mod core;
pub mod properties;

use std::io::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use morecore_data::BlockState;
use morecore_types::{Dimension, GameMode};
use morecore_world::{FlatLayer, FlatSettings};

use self::core::{CoreFile, DEFAULT_FILE};
use self::properties::Properties;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("you need to agree to the EULA in order to run the server: set eula=true in {0}")]
    Eula(PathBuf),
    #[error("cannot read or write {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("invalid {file}: {message}")]
    Invalid { file: &'static str, message: String },
}

/// How player identities reach the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProxyMode {
    /// Direct connections: Mojang authentication (online mode) or offline UUIDs.
    None,
    /// Velocity modern forwarding with the shared secret.
    Velocity { secret: Vec<u8> },
    /// BungeeCord legacy forwarding; with BungeeGuard tokens if any are configured.
    BungeeCord { tokens: Vec<String> },
}

/// Validated settings used by the server.
#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub bind: SocketAddr,
    pub motd: String,
    pub max_players: u32,
    pub online_mode: bool,
    pub whitelist_enabled: bool,
    pub enforce_whitelist: bool,
    pub view_distance: u8,
    pub simulation_distance: u8,
    pub game_mode: GameMode,
    pub hardcore: bool,
    /// 0 peaceful … 3 hard.
    pub difficulty: u8,
    pub compression_threshold: Option<usize>,
    pub compression_level: i32,
    pub enable_status: bool,
    pub hide_online_players: bool,
    pub enforce_secure_profile: bool,
    pub prevent_proxy_connections: bool,
    pub accepts_transfers: bool,
    pub level_type: String,
    pub player_idle_timeout_minutes: u32,
    /// Level given by `/op` (1..=4).
    pub op_permission_level: u8,
    /// Radius around the spawn point where only operators build (when the ops list is not empty).
    pub spawn_protection: i32,
    pub proxy: ProxyMode,
    /// When present, only these TCP peers can use the listener and must supply a PROXY preamble.
    pub proxy_protocol: Option<Vec<IpAddr>>,
    pub max_outbound_queue: usize,
    pub packet_limit_per_second: u32,
    /// Minimum time between logins from one address; `None` behind a proxy or when disabled.
    pub connection_throttle: Option<Duration>,
    pub legacy_chunk_sends_per_tick: u32,
    pub dimension: Dimension,
    pub multiworld: bool,
    pub portal_preload: bool,
    pub flat: FlatSettings,
    overworld_flat: Option<FlatSettings>,
    pub persistent_world: bool,
    experimental_cow_milking: bool,
    experimental_chicken_egg: bool,
    experimental_spar_chicken_heal: bool,
    /// Opt-in falling blocks, ignored in persistent worlds.
    experimental_regional_chicken: bool,
    experimental_regional_chicken_step: bool,
    experimental_snowball_flight: bool,
    pub(crate) gravity_integration: bool,
    pub(crate) falling_concrete_powder: bool,
    pub(crate) falling_water_sources: bool,
    pub(crate) falling_powder_water_contact: bool,
    pub experimental_survival_mining: bool,
    pub experimental_ripe_fruit_harvest: bool,
    pub experimental_sea_lantern_harvest: bool,
    pub experimental_clay_harvest: bool,
    pub experimental_shroomlight_harvest: bool,
    pub experimental_sponge_harvest: bool,
    pub experimental_glowstone_harvest: bool,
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
    pub use_imported_difficulty: bool,
    pub experimental_food: bool,
    pub experimental_chorus_fruit: bool,
    pub experimental_saturated_regen: bool,
    pub experimental_peaceful_saturation: bool,
    pub experimental_pickaxe_mining: bool,
    pub pregen_only: bool,
    pub autosave_interval_ticks: u64,
    pub single_region: bool,
    pub tick_threads: usize,
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> ConfigError + '_ {
    move |source| ConfigError::Io {
        path: path.to_owned(),
        source,
    }
}

/// A NotFound from the earlier read must never authorize truncating a
/// newly created file or following a dangling final-component link.
fn create_default_file(path: &Path, text: &str) -> Result<(), ConfigError> {
    create_default_file_with_directory_fence(path, text, |parent| {
        #[cfg(unix)]
        {
            std::fs::File::open(parent)?.sync_all()
        }
        #[cfg(not(unix))]
        {
            let _ = parent;
            Ok(())
        }
    })
}

fn create_default_file_with_directory_fence(
    path: &Path,
    text: &str,
    fence: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), ConfigError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_err(path))?;
    file.write_all(text.as_bytes()).map_err(io_err(path))?;
    file.sync_all().map_err(io_err(path))?;
    // The file sync does not persist the new directory entry on Unix.
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fence(parent).map_err(io_err(parent))
}

impl ServerConfig {
    pub(crate) fn snowball_flight_enabled(&self) -> bool {
        self.experimental_snowball_flight
            && self.online_mode
            && self.bind.ip().is_loopback()
            && matches!(self.proxy, ProxyMode::None)
            && self.proxy_protocol.is_none()
            && !self.persistent_world
            && !self.pregen_only
    }

    pub(crate) fn cow_milking_enabled(&self) -> bool {
        self.experimental_cow_milking
            && self.online_mode
            && self.bind.ip().is_loopback()
            && matches!(self.proxy, ProxyMode::None)
            && self.proxy_protocol.is_none()
            && !self.persistent_world
            && !self.pregen_only
    }

    pub(crate) fn chicken_egg_enabled(&self) -> bool {
        self.experimental_chicken_egg
            && self.online_mode
            && self.bind.ip().is_loopback()
            && matches!(self.proxy, ProxyMode::None)
            && self.proxy_protocol.is_none()
            && !self.persistent_world
            && !self.pregen_only
    }

    pub(crate) fn spar_chicken_heal_enabled(&self) -> bool {
        self.experimental_spar_chicken_heal
            && self.online_mode
            && self.bind.ip().is_loopback()
            && matches!(self.proxy, ProxyMode::None)
            && self.proxy_protocol.is_none()
            && !self.persistent_world
            && !self.pregen_only
    }

    pub(crate) fn regional_chicken_enabled(&self) -> bool {
        self.experimental_regional_chicken
            && self.online_mode
            && self.bind.ip().is_loopback()
            && matches!(self.proxy, ProxyMode::None)
            && self.proxy_protocol.is_none()
            && !self.persistent_world
            && !self.pregen_only
    }

    pub(crate) fn regional_chicken_step_enabled(&self) -> bool {
        self.experimental_regional_chicken_step && self.regional_chicken_enabled()
    }

    /// Loads (and creates missing) configuration files in `dir`. Like vanilla, the files are written
    /// before the EULA check, so they can be edited before the first real start.
    pub fn load(dir: &Path) -> Result<Self, ConfigError> {
        let props_path = dir.join("server.properties");
        let (mut props, create_props) = match std::fs::read(&props_path) {
            Ok(bytes) => (Properties::parse_bytes(&bytes), false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Properties::default(), true),
            Err(e) => return Err(io_err(&props_path)(e)),
        };
        let core_path = dir.join("morecore.toml");
        let (core_text, write_core) = match std::fs::read_to_string(&core_path) {
            Ok(text) => (text, false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (DEFAULT_FILE.to_owned(), true),
            Err(e) => return Err(io_err(&core_path)(e)),
        };
        let core: CoreFile = toml::from_str(&core_text).map_err(|e| ConfigError::Invalid {
            file: "morecore.toml",
            message: e.to_string(),
        })?;
        reject_unavailable_bridge(&core)?;
        // Never bootstrap files for an invalid world mode.
        parse_world(&core.world)?;
        if props.fill_defaults() {
            let text = props.to_file_string();
            if create_props {
                create_default_file(&props_path, &text)?;
            } else {
                std::fs::write(&props_path, text).map_err(io_err(&props_path))?;
            }
        }
        if write_core {
            create_default_file(&core_path, DEFAULT_FILE)?;
        }

        check_eula(dir)?;

        Self::from_parts(dir, &props, &core)
    }

    pub fn from_parts(dir: &Path, props: &Properties, core: &CoreFile) -> Result<Self, ConfigError> {
        reject_unavailable_bridge(core)?;
        let invalid = |message: String| ConfigError::Invalid {
            file: "server.properties",
            message,
        };
        let (dimension, pregen_only) = parse_world(&core.world)?;
        let overworld_flat = (core.world.multiworld && dimension != Dimension::Overworld)
            .then(|| parse_flat(&core.world))
            .transpose()?;
        let flat = if dimension == Dimension::Overworld {
            parse_flat(&core.world)?
        } else {
            dimension_preset(dimension)
        };
        let ip = props.string("server-ip");
        let ip: IpAddr = if ip.trim().is_empty() {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            ip.trim()
                .parse()
                .map_err(|_| invalid(format!("server-ip `{ip}` is not an IP address")))?
        };
        let port = u16::try_from(props.int("server-port"))
            .map_err(|_| invalid("server-port must be 0..65535".into()))?;
        let game_mode = GameMode::from_name(props.string("gamemode").trim()).unwrap_or(GameMode::Survival);
        let difficulty = match props.string("difficulty").trim() {
            "peaceful" | "0" => 0,
            "easy" | "1" => 1,
            "normal" | "2" => 2,
            "hard" | "3" => 3,
            other => return Err(invalid(format!("unknown difficulty `{other}`"))),
        };
        let threshold = props.int("network-compression-threshold");

        let proxy = match core.proxy.mode.trim().to_ascii_lowercase().as_str() {
            "none" | "" => ProxyMode::None,
            "velocity" => {
                let mut secret = core.proxy.velocity_secret.trim().to_owned();
                if secret.is_empty() && !core.proxy.velocity_secret_file.is_empty() {
                    let path = dir.join(&core.proxy.velocity_secret_file);
                    secret = std::fs::read_to_string(&path)
                        .map_err(io_err(&path))?
                        .trim()
                        .to_owned();
                }
                if secret.is_empty() {
                    return Err(ConfigError::Invalid {
                        file: "morecore.toml",
                        message: "proxy.mode = \"velocity\" needs velocity-secret or velocity-secret-file"
                            .into(),
                    });
                }
                ProxyMode::Velocity {
                    secret: secret.into_bytes(),
                }
            }
            "bungeecord" | "bungee" | "waterfall" => ProxyMode::BungeeCord {
                tokens: core
                    .proxy
                    .bungeeguard_tokens
                    .iter()
                    .filter(|t| !t.is_empty())
                    .cloned()
                    .collect(),
            },
            other => {
                return Err(ConfigError::Invalid {
                    file: "morecore.toml",
                    message: format!("unknown proxy.mode `{other}` (none, velocity, bungeecord)"),
                });
            }
        };

        let proxy_protocol = if core.network.proxy_protocol {
            let invalid = |message: String| ConfigError::Invalid {
                file: "morecore.toml",
                message,
            };
            if core.network.proxy_protocol_trusted_ips.is_empty() {
                return Err(invalid(
                    "network.proxy-protocol requires at least one trusted TCP peer IP".into(),
                ));
            }
            let ips = core
                .network
                .proxy_protocol_trusted_ips
                .iter()
                .map(|s| {
                    s.trim()
                        .parse::<IpAddr>()
                        .map(|ip| ip.to_canonical())
                        .map_err(|_| invalid(format!("invalid PROXY peer IP: {s}")))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if ips.iter().any(IpAddr::is_unspecified) {
                return Err(invalid(
                    "a PROXY peer must be a specific IP, not a wildcard".into(),
                ));
            }
            Some(ips)
        } else {
            None
        };

        let connection_throttle = (proxy == ProxyMode::None && core.network.connection_throttle_ms > 0)
            .then(|| Duration::from_millis(u64::from(core.network.connection_throttle_ms)));

        let single_region = match core.threading.mode.trim().to_ascii_lowercase().as_str() {
            "regions" => false,
            "single" => true,
            mode => {
                return Err(ConfigError::Invalid {
                    file: "morecore.toml",
                    message: format!("unknown threading.mode `{mode}` (regions or single)"),
                });
            }
        };
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let automatic = cores.saturating_sub((cores / 4).max(2)).max(1);
        let tick_threads = if core.threading.tick_threads == 0 {
            automatic
        } else {
            core.threading.tick_threads
        };
        let tick_threads = if single_region { 1 } else { tick_threads.min(256) };

        Ok(Self {
            bind: SocketAddr::new(ip, port),
            motd: props.string("motd"),
            max_players: props.int("max-players").clamp(0, i32::MAX as i64) as u32,
            online_mode: props.bool("online-mode"),
            whitelist_enabled: props.bool("white-list"),
            enforce_whitelist: props.bool("enforce-whitelist"),
            view_distance: props.int("view-distance").clamp(2, 32) as u8,
            simulation_distance: props.int("simulation-distance").clamp(2, 32) as u8,
            game_mode,
            hardcore: props.bool("hardcore"),
            difficulty,
            compression_threshold: usize::try_from(threshold).ok(),
            compression_level: core.network.compression_level.clamp(1, 12),
            enable_status: props.bool("enable-status"),
            hide_online_players: props.bool("hide-online-players"),
            enforce_secure_profile: props.bool("enforce-secure-profile"),
            prevent_proxy_connections: props.bool("prevent-proxy-connections"),
            accepts_transfers: props.bool("accepts-transfers"),
            level_type: props.string("level-type"),
            player_idle_timeout_minutes: props.int("player-idle-timeout").clamp(0, u32::MAX as i64) as u32,
            op_permission_level: props.int("op-permission-level").clamp(1, 4) as u8,
            spawn_protection: props.int("spawn-protection").clamp(0, 29_999_984) as i32,
            proxy,
            proxy_protocol,
            max_outbound_queue: core.network.max_outbound_queue_mb.max(1) as usize * 1024 * 1024,
            packet_limit_per_second: core.network.packet_limit_per_second,
            connection_throttle,
            legacy_chunk_sends_per_tick: core.chunks.legacy_sends_per_tick.clamp(1, 1024),
            dimension,
            multiworld: core.world.multiworld,
            portal_preload: core.world.portal_preload,
            flat,
            overworld_flat,
            persistent_world: core.world.persistent,
            falling_water_sources: core.world.experimental_falling_blocks
                && core.world.experimental_falling_water_sources
                && !core.world.persistent,
            falling_powder_water_contact: core.world.experimental_falling_blocks
                && core.world.experimental_falling_concrete_powder
                && core.world.experimental_falling_powder_water_contact
                && !core.world.persistent,
            experimental_regional_chicken: core.world.experimental_regional_chicken,
            experimental_snowball_flight: core.world.experimental_snowball_flight,
            experimental_cow_milking: core.world.experimental_cow_milking,
            experimental_chicken_egg: core.world.experimental_chicken_egg,
            experimental_spar_chicken_heal: core.world.experimental_spar_chicken_heal,
            experimental_regional_chicken_step: core.world.experimental_regional_chicken_step,
            gravity_integration: core.world.experimental_falling_blocks && !core.world.persistent,
            falling_concrete_powder: core.world.experimental_falling_blocks
                && core.world.experimental_falling_concrete_powder
                && !core.world.persistent,
            experimental_survival_mining: core.world.experimental_survival_mining,
            experimental_ripe_fruit_harvest: core.world.experimental_ripe_fruit_harvest
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_sea_lantern_harvest: core.world.experimental_sea_lantern_harvest
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_clay_harvest: core.world.experimental_clay_harvest
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_shroomlight_harvest: core.world.experimental_shroomlight_harvest
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_sponge_harvest: core.world.experimental_sponge_harvest
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_glowstone_harvest: core.world.experimental_glowstone_harvest
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_wheat_harvest: core.world.experimental_wheat_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_carrot_harvest: core.world.experimental_carrot_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_beetroot_harvest: core.world.experimental_beetroot_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_potato_harvest: core.world.experimental_potato_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_nether_wart_harvest: core.world.experimental_nether_wart_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_cocoa_harvest: core.world.experimental_cocoa_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_stem_harvest: core.world.experimental_stem_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_sugar_cane_harvest: core.world.experimental_sugar_cane_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_sugar_cane_column_harvest: core.world.experimental_sugar_cane_column_harvest
                && core.world.experimental_sugar_cane_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_sweet_berry_harvest: core.world.experimental_sweet_berry_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_torch_harvest: core.world.experimental_torch_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_small_flower_harvest: core.world.experimental_small_flower_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_fungus_harvest: core.world.experimental_fungus_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_nether_roots_harvest: core.world.experimental_nether_roots_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_sea_pickle_harvest: core.world.experimental_sea_pickle_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_tall_flower_harvest: core.world.experimental_tall_flower_harvest
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_survival_wheat_planting: core.world.experimental_survival_wheat_planting
                && !core.world.persistent,
            experimental_survival_carrot_planting: core.world.experimental_survival_carrot_planting
                && !core.world.persistent,
            experimental_survival_beetroot_planting: core.world.experimental_survival_beetroot_planting
                && !core.world.persistent,
            experimental_survival_potato_planting: core.world.experimental_survival_potato_planting
                && !core.world.persistent,
            experimental_survival_nether_wart_planting: core.world.experimental_survival_nether_wart_planting
                && !core.world.persistent,
            experimental_survival_cocoa_planting: core.world.experimental_survival_cocoa_planting
                && !core.world.persistent,
            experimental_survival_stem_planting: core.world.experimental_survival_stem_planting
                && !core.world.persistent,
            experimental_survival_cane_planting: core.world.experimental_survival_cane_planting
                && !core.world.persistent,
            experimental_survival_cactus_planting: core.world.experimental_survival_cactus_planting
                && !core.world.persistent,
            experimental_survival_berry_planting: core.world.experimental_survival_berry_planting
                && !core.world.persistent,
            experimental_ground_items: core.world.experimental_ground_items,
            experimental_cactus_item_contact: core.world.experimental_cactus_item_contact
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_static_item_merging: core.world.experimental_static_item_merging
                && !core.world.persistent,
            experimental_survival_cauldron_water: core.world.experimental_survival_cauldron_water
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_survival_cauldron_powder_snow: core.world.experimental_survival_cauldron_powder_snow
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_survival_cauldron_lava_draw: core.world.experimental_survival_cauldron_lava_draw
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_survival_cauldron_lava_refill: core.world.experimental_survival_cauldron_lava_refill
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_survival_cauldron_refill: core.world.experimental_survival_cauldron_refill
                && core.world.experimental_survival_cauldron_water
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_block_use: core.world.experimental_block_use && !core.world.persistent,
            experimental_daylight_detector_use: core.world.experimental_daylight_detector_use
                && core.world.experimental_block_use
                && !core.world.experimental_weather
                && !core.world.persistent
                && !pregen_only,
            experimental_daylight_detector_periodic: core.world.experimental_daylight_detector_periodic
                && core.world.experimental_daylight_detector_use
                && core.world.experimental_block_use
                && !core.world.experimental_weather
                && !core.world.persistent
                && !pregen_only,
            experimental_daylight_detector_lamps: core.world.experimental_daylight_detector_lamps
                && core.world.experimental_daylight_detector_periodic
                && core.world.experimental_daylight_detector_use
                && core.world.experimental_block_use
                && core.world.experimental_direct_redstone
                && !core.world.experimental_weather
                && !core.world.persistent
                && !pregen_only,
            experimental_plain_flower_pots: core.world.experimental_plain_flower_pots
                && !core.world.persistent,
            experimental_static_armor_stand: core.world.experimental_static_armor_stand
                && !core.world.persistent,
            experimental_survival_flower_pot_insert: core.world.experimental_survival_flower_pot_insert
                && core.world.experimental_plain_flower_pots
                && !core.world.persistent,
            experimental_survival_flower_pot_extract: core.world.experimental_survival_flower_pot_extract
                && core.world.experimental_plain_flower_pots
                && !core.world.persistent,
            experimental_redstone_ore_step: core.world.experimental_redstone_ore_step
                && !core.world.persistent,
            experimental_plain_composters: core.world.experimental_plain_composters
                && core.world.experimental_block_use
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_floor_bell_ring: core.world.experimental_floor_bell_ring && !core.world.persistent,
            experimental_redstone_ore_touch: core.world.experimental_redstone_ore_touch
                && !core.world.persistent,
            experimental_retained_chest_view: core.world.experimental_retained_chest_view
                && core.world.persistent,
            experimental_placement_sound: core.world.experimental_placement_sound,
            experimental_retained_chest_transfer: core.world.experimental_retained_chest_transfer,
            experimental_chests: core.world.experimental_chests
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_concrete_water_contact: core.world.experimental_concrete_water_contact
                && !core.world.persistent,
            experimental_lava_water_contact: core.world.experimental_lava_water_contact
                && !core.world.persistent,
            experimental_flowing_lava_water_contact: core.world.experimental_flowing_lava_water_contact
                && core.world.experimental_lava_water_contact
                && !core.world.persistent,
            experimental_lava_basalt_contact: core.world.experimental_lava_basalt_contact
                && !core.world.persistent,
            experimental_seagrass_support: core.world.experimental_seagrass_support && !core.world.persistent,
            experimental_sponge_source_pockets: core.world.experimental_sponge_source_pockets
                && !core.world.persistent,
            experimental_survival_sponge_pockets: core.world.experimental_survival_sponge_pockets
                && core.world.experimental_sponge_source_pockets
                && !core.world.persistent,
            experimental_lily_pad_surface: core.world.experimental_lily_pad_surface && !core.world.persistent,
            experimental_nether_sponge_drying: core.world.experimental_nether_sponge_drying
                && !core.world.persistent,
            experimental_weighted_plates: core.world.experimental_weighted_plates
                && core.world.experimental_pressure_plates
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_pressure_plates: core.world.experimental_pressure_plates
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_double_chests: core.world.experimental_double_chests
                && core.world.experimental_chests
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_chest_transfer: core.world.experimental_chest_transfer
                && core.world.experimental_chests
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_direct_wet_iron_trapdoors: core.world.experimental_direct_wet_iron_trapdoors
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_direct_redstone: core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_snowy_ground: core.world.experimental_snowy_ground && !core.world.persistent,
            experimental_campfire_hay_signal: core.world.experimental_campfire_hay_signal
                && !core.world.persistent,
            experimental_dirt_path_cover: core.world.experimental_dirt_path_cover
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_wet_campfire_placement: core.world.experimental_wet_campfire_placement
                && !core.world.persistent,
            experimental_vine_support_loss: core.world.experimental_vine_support_loss
                && core.world.experimental_neighbor_connections
                && !core.world.persistent,
            experimental_single_soul_bubble: core.world.experimental_single_soul_bubble
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_single_magma_bubble: core.world.experimental_single_magma_bubble
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_mushroom_special_floor: core.world.experimental_mushroom_special_floor
                && !core.world.persistent,
            experimental_setblock_wall_torch_loss: core.world.experimental_setblock_wall_torch_loss
                && !core.world.persistent,
            experimental_soul_fire_ignition: core.world.experimental_soul_fire_ignition
                && !core.world.persistent,
            experimental_dragon_egg_teleport: core.world.experimental_dragon_egg_teleport
                && !core.world.persistent,
            experimental_vine_ceiling_loss: core.world.experimental_vine_ceiling_loss
                && core.world.experimental_neighbor_connections
                && !core.world.persistent,
            experimental_nether_vine_tip_support: core.world.experimental_nether_vine_tip_support
                && !core.world.persistent,
            experimental_ceiling_bell_ring: core.world.experimental_ceiling_bell_ring
                && !core.world.persistent,
            experimental_wall_bell_ring: core.world.experimental_wall_bell_ring && !core.world.persistent,
            experimental_dead_bush_soil: core.world.experimental_dead_bush_soil && !core.world.persistent,
            experimental_wet_sea_pickle_support: core.world.experimental_wet_sea_pickle_support
                && !core.world.persistent,
            experimental_dry_coral_decay: core.world.experimental_dry_coral_decay && !core.world.persistent,
            experimental_dry_coral_plant_decay: core.world.experimental_dry_coral_plant_decay
                && !core.world.persistent,
            experimental_dry_coral_fan_decay: core.world.experimental_dry_coral_fan_decay
                && !core.world.persistent,
            experimental_dry_wall_coral_fan_decay: core.world.experimental_dry_wall_coral_fan_decay
                && !core.world.persistent,
            experimental_farmland_stone_cover: core.world.experimental_farmland_stone_cover
                && !core.world.persistent,
            experimental_wet_lantern_support: core.world.experimental_wet_lantern_support
                && !core.world.persistent,
            experimental_wet_ladder_support: core.world.experimental_wet_ladder_support
                && !core.world.persistent,
            experimental_wet_standing_sign_support: core.world.experimental_wet_standing_sign_support
                && !core.world.persistent,
            experimental_scaffolding_stone_pillar: core.world.experimental_scaffolding_stone_pillar
                && !core.world.persistent,
            experimental_lily_pad_ice: core.world.experimental_lily_pad_ice
                && core.world.experimental_lily_pad_surface
                && !core.world.persistent,
            experimental_nether_vine_extension: core.world.experimental_nether_vine_extension
                && !core.world.persistent,
            experimental_nether_vine_tip_reform: core.world.experimental_nether_vine_tip_reform
                && !core.world.persistent,
            experimental_nether_vine_short_chain: core.world.experimental_nether_vine_short_chain
                && !core.world.persistent,
            experimental_direct_powered_rails: core.world.experimental_direct_powered_rails
                && core.world.experimental_direct_redstone
                && !core.world.persistent,
            experimental_direct_hopper_lock: core.world.experimental_direct_hopper_lock
                && core.world.experimental_direct_redstone
                && !core.world.persistent,
            experimental_direct_fence_gates: core.world.experimental_direct_fence_gates
                && core.world.experimental_direct_redstone
                && !core.world.persistent,
            experimental_direct_wooden_doors: core.world.experimental_direct_wooden_doors
                && core.world.experimental_direct_redstone
                && !core.world.persistent,
            experimental_door_floor_loss: core.world.experimental_door_floor_loss && !core.world.persistent,
            experimental_direct_wooden_trapdoors: core.world.experimental_direct_wooden_trapdoors
                && core.world.experimental_direct_redstone
                && !core.world.persistent,
            experimental_scaffolding_stone_cantilever: core.world.experimental_scaffolding_stone_cantilever
                && core.world.experimental_scaffolding_stone_pillar
                && !core.world.persistent,
            experimental_scaffolding_grounding: core.world.experimental_scaffolding_grounding
                && !core.world.persistent,
            experimental_powered_button_support: core.world.experimental_powered_button_support
                && !core.world.persistent,
            experimental_powered_lever_support: core.world.experimental_powered_lever_support
                && !core.world.persistent,
            experimental_water_bucket_slab: core.world.experimental_water_bucket_slab
                && !core.world.persistent,
            experimental_empty_bucket_slab: core.world.experimental_empty_bucket_slab
                && !core.world.persistent,
            experimental_pane_slab_faces: core.world.experimental_pane_slab_faces
                && core.world.experimental_neighbor_connections
                && !core.world.persistent,
            experimental_flat_plain_rails: core.world.experimental_flat_plain_rails && !core.world.persistent,
            experimental_neighbor_connections: core.world.experimental_neighbor_connections
                && !core.world.persistent,
            // The test cursor is session-only and is not included in playerdata.
            experimental_direct_iron_doors: core.world.experimental_direct_iron_doors
                && core.world.experimental_direct_redstone
                && !core.world.persistent,
            experimental_flat_wire: core.world.experimental_flat_wire
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_sloped_wire: core.world.experimental_sloped_wire
                && core.world.experimental_flat_wire
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_crop_soil: core.world.experimental_crop_soil && !core.world.persistent,
            experimental_tall_flower_soil: core.world.experimental_tall_flower_soil && !core.world.persistent,
            experimental_chorus_flower_support: core.world.experimental_chorus_flower_support
                && !core.world.persistent,
            experimental_bamboo_sapling_support: core.world.experimental_bamboo_sapling_support
                && !core.world.persistent,
            experimental_crop_fertilization: core.world.experimental_crop_fertilization
                && !core.world.persistent,
            experimental_tall_flower_fertilization: core.world.experimental_tall_flower_fertilization
                && core.world.experimental_crop_fertilization
                && core.world.experimental_ground_items
                && !core.world.persistent,
            experimental_natural_crop_growth: core.world.experimental_natural_crop_growth
                && !core.world.persistent,
            experimental_stem_fruit: core.world.experimental_stem_fruit
                && core.world.experimental_natural_crop_growth
                && !core.world.persistent,
            natural_crop_growth_chance_denominator: core
                .world
                .natural_crop_growth_chance_denominator
                .clamp(1, 120_000),
            experimental_farmland_moisture: core.world.experimental_farmland_moisture
                && !core.world.persistent,
            experimental_farmland_water_edits: core.world.experimental_farmland_water_edits
                && !core.world.persistent,
            experimental_farmland_tilling: core.world.experimental_farmland_tilling && !core.world.persistent,
            experimental_survival_farmland_tilling: core.world.experimental_survival_farmland_tilling
                && core.world.experimental_farmland_tilling
                && !core.world.persistent,
            experimental_survival_path_flatten: core.world.experimental_survival_path_flatten
                && core.world.experimental_block_use
                && !core.world.persistent,
            farmland_moisture_interval_ticks: core.world.farmland_moisture_interval_ticks.clamp(1, 2400),
            experimental_repeaters: core.world.experimental_repeaters
                && core.world.experimental_flat_wire
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_observer_pulses: core.world.experimental_observer_pulses && !core.world.persistent,
            experimental_vertical_empty_pistons: core.world.experimental_vertical_empty_pistons
                && core.world.experimental_empty_pistons
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_piston_single_push: core.world.experimental_piston_single_push
                && core.world.experimental_empty_pistons
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_empty_pistons: core.world.experimental_empty_pistons
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_observer_lamps: core.world.experimental_observer_lamps
                && core.world.experimental_observer_pulses
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_comparators: core.world.experimental_comparators
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_composter_comparator: core.world.experimental_composter_comparator
                && !core.world.persistent,
            experimental_redstone_torches: core.world.experimental_redstone_torches
                && core.world.experimental_flat_wire
                && core.world.experimental_direct_redstone
                && core.world.experimental_block_use
                && !core.world.persistent,
            experimental_plain_inventory: core.world.experimental_plain_inventory && !core.world.persistent,
            experimental_vitals: core.world.experimental_vitals
                && (!core.world.persistent || core.world.experimental_persistent_vitals),
            experimental_campfire_contact: core.world.experimental_campfire_contact
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_starvation: core.world.experimental_starvation
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_melee: core.world.experimental_melee
                && core.world.experimental_vitals
                && !core.world.persistent
                && props.bool("pvp"),
            experimental_combat_gear: core.world.experimental_combat_gear
                && core.world.experimental_melee
                && core.world.experimental_vitals
                && !core.world.persistent
                && props.bool("pvp"),
            experimental_persistent_vitals: core.world.experimental_persistent_vitals
                && core.world.experimental_vitals
                && core.world.persistent,
            experimental_death: core.world.experimental_death
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_weather: core.world.experimental_weather && !core.world.persistent && !pregen_only,
            use_imported_difficulty: core.world.use_imported_difficulty
                && pregen_only
                && !props.bool("hardcore"),
            experimental_food: core.world.experimental_food
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_chorus_fruit: core.world.experimental_chorus_fruit
                && core.world.experimental_food
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_saturated_regen: core.world.experimental_saturated_regen
                && core.world.experimental_food
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_peaceful_saturation: core.world.experimental_peaceful_saturation
                && core.world.experimental_food
                && core.world.experimental_vitals
                && !core.world.persistent,
            experimental_plain_crafting: core.world.experimental_plain_crafting
                && core.world.experimental_plain_inventory
                && !core.world.persistent,
            experimental_workbench: core.world.experimental_workbench
                && core.world.experimental_plain_inventory
                && !core.world.persistent,
            experimental_furnace: core.world.experimental_furnace
                && core.world.experimental_plain_inventory
                && !core.world.persistent,
            experimental_furnace_shift_stack: core.world.experimental_furnace_shift_stack
                && core.world.experimental_furnace
                && core.world.experimental_plain_inventory
                && !core.world.persistent,
            experimental_furnace_retain_heat: core.world.experimental_furnace_retain_heat
                && core.world.experimental_furnace
                && core.world.experimental_plain_inventory
                && !core.world.persistent,
            // Ground entities do not survive restart yet.
            experimental_ground_drops: core.world.experimental_ground_drops
                && core.world.experimental_ground_items
                && !core.world.persistent,
            // Tool damage is not saved by the persistent item codec yet.
            experimental_pickaxe_mining: core.world.experimental_pickaxe_mining
                && core.world.experimental_survival_mining
                && core.world.experimental_ground_items
                && !core.world.persistent,
            pregen_only,
            autosave_interval_ticks: if core.world.persistent {
                u64::from(core.world.autosave_interval_seconds) * 20
            } else {
                0
            },
            single_region,
            tick_threads,
        })
    }

    /// Terrain for the initial dimension or a secondary world.
    pub fn flat_for(&self, dimension: Dimension) -> FlatSettings {
        if dimension == self.dimension {
            self.flat.clone()
        } else if dimension == Dimension::Overworld {
            self.overworld_flat.clone().unwrap_or_default()
        } else {
            dimension_preset(dimension)
        }
    }
}

fn reject_unavailable_bridge(core: &CoreFile) -> Result<(), ConfigError> {
    if core.bridge.enabled {
        return Err(ConfigError::Invalid {
            file: "morecore.toml",
            message:
                "bridge.enabled=true is not available in this build; no JVM or Java plugins were started"
                    .into(),
        });
    }
    Ok(())
}

fn check_eula(dir: &Path) -> Result<(), ConfigError> {
    let path = dir.join("eula.txt");
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let props = Properties::parse(&text);
            if props
                .get("eula")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
            {
                Ok(())
            } else {
                Err(ConfigError::Eula(path))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let text = "#By changing the setting below to TRUE you are indicating your agreement to our EULA \
                        (https://aka.ms/MinecraftEULA).\neula=false\n";
            create_default_file(&path, text)?;
            Err(ConfigError::Eula(path))
        }
        Err(e) => Err(io_err(&path)(e)),
    }
}

fn parse_world(world: &core::WorldSection) -> Result<(Dimension, bool), ConfigError> {
    let invalid = |message| ConfigError::Invalid {
        file: "morecore.toml",
        message,
    };
    if world.experimental_retained_chest_transfer
        && (!world.persistent || !world.experimental_retained_chest_view || world.multiworld || !cfg!(unix))
    {
        return Err(invalid(
            "world.experimental-retained-chest-transfer requires persistent=true, experimental-retained-chest-view=true, multiworld=false, and Unix directory fsync"
                .into(),
        ));
    }
    let dimension = world.dimension.trim().parse().map_err(|_| {
        invalid(format!(
            "unknown world.dimension `{}`; expected overworld, nether, or end",
            world.dimension
        ))
    })?;
    let pregen_only = match world.generator.trim() {
        "flat" => false,
        "pregen-only" if world.persistent && !world.portal_preload => true,
        "pregen-only" => {
            return Err(invalid(
                "world.generator = pregen-only requires persistent=true and portal-preload=false".into(),
            ));
        }
        other => {
            return Err(invalid(format!(
                "unknown world.generator `{other}`; expected flat or pregen-only"
            )));
        }
    };
    Ok((dimension, pregen_only))
}

fn dimension_preset(dimension: Dimension) -> FlatSettings {
    match dimension {
        Dimension::Overworld => FlatSettings::default(),
        Dimension::Nether => dimension_flat("nether_wastes", &[("bedrock", 1), ("netherrack", 3)]),
        Dimension::End => dimension_flat("the_end", &[("end_stone", 4)]),
    }
}

fn dimension_flat(biome: &str, layers: &[(&str, u32)]) -> FlatSettings {
    FlatSettings {
        biome: morecore_data::biome_by_name(biome).expect("built-in dimension biome"),
        layers: layers
            .iter()
            .map(|&(name, height)| FlatLayer {
                block: BlockState::parse(name).expect("built-in dimension block"),
                height,
            })
            .collect(),
        base_y: 60,
    }
}

/// Parses `minecraft:bedrock,2*minecraft:dirt,minecraft:grass_block` (vanilla layer syntax).
fn parse_flat(world: &core::WorldSection) -> Result<FlatSettings, ConfigError> {
    let invalid = |message: String| ConfigError::Invalid {
        file: "morecore.toml",
        message,
    };
    let dimension = Dimension::Overworld;
    let min_y = dimension.min_y();
    let top = min_y + dimension.height() as i32;
    if !(min_y..top).contains(&world.flat_base_y) {
        return Err(invalid(
            "world.flat-base-y must fit the Overworld build height".into(),
        ));
    }
    let mut remaining = (top - world.flat_base_y) as u32;
    let mut layers = Vec::new();
    for part in world
        .flat_layers
        .split({
            let mut in_state = false;
            move |ch| {
                match ch {
                    '[' => in_state = true,
                    ']' => in_state = false,
                    _ => {}
                }
                ch == ',' && !in_state
            }
        })
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let (count, name) = match part.split_once('*') {
            Some((n, name)) => (
                n.trim()
                    .parse::<u32>()
                    .map_err(|_| invalid(format!("bad layer `{part}`")))?,
                name,
            ),
            None => (1, part),
        };
        if count == 0 || count > remaining {
            return Err(invalid(
                "world.flat-layers must have positive heights and fit the Overworld".into(),
            ));
        }
        remaining -= count;
        let block = BlockState::parse(name.trim())
            .ok_or_else(|| invalid(format!("unknown block in layer `{part}`")))?;
        layers.push(FlatLayer { block, height: count });
    }
    if layers.is_empty() {
        return Err(invalid(
            "world.flat-layers must contain at least one layer".into(),
        ));
    }
    let biome = morecore_data::biome_by_name(world.flat_biome.trim())
        .ok_or_else(|| invalid(format!("unknown biome `{}`", world.flat_biome)))?;
    Ok(FlatSettings {
        layers,
        biome,
        base_y: world.flat_base_y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regional_chicken_requires_explicit_authenticated_loopback_volatile_profile() {
        let mut props = Properties::parse("server-ip=127.0.0.1\nonline-mode=true\n");
        props.fill_defaults();
        let base = CoreFile::default();
        let config = ServerConfig::from_parts(Path::new("."), &props, &base).unwrap();
        assert!(!config.regional_chicken_enabled());

        let enabled: CoreFile = toml::from_str("[world]\nexperimental-regional-chicken = true").unwrap();
        let config = ServerConfig::from_parts(Path::new("."), &props, &enabled).unwrap();
        assert!(config.regional_chicken_enabled());
        assert!(!config.regional_chicken_step_enabled());

        let step_only: CoreFile =
            toml::from_str("[world]\nexperimental-regional-chicken-step = true").unwrap();
        let alone = ServerConfig::from_parts(Path::new("."), &props, &step_only).unwrap();
        assert!(!alone.regional_chicken_step_enabled());
        let mut both = enabled.clone();
        both.world.experimental_regional_chicken_step = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &both).unwrap();
        assert!(config.regional_chicken_step_enabled());

        let persistent: CoreFile =
            toml::from_str("[world]\nexperimental-regional-chicken = true\npersistent = true").unwrap();
        let persistent = ServerConfig::from_parts(Path::new("."), &props, &persistent).unwrap();
        assert!(!persistent.regional_chicken_enabled());

        for refused in [
            ServerConfig {
                online_mode: false,
                ..config.clone()
            },
            ServerConfig {
                bind: "0.0.0.0:25565".parse().unwrap(),
                ..config.clone()
            },
            ServerConfig {
                proxy: ProxyMode::BungeeCord { tokens: vec![] },
                ..config.clone()
            },
            ServerConfig {
                proxy_protocol: Some(vec![]),
                ..config.clone()
            },
            ServerConfig {
                persistent_world: true,
                ..config.clone()
            },
            ServerConfig {
                pregen_only: true,
                ..config.clone()
            },
        ] {
            assert!(!refused.regional_chicken_enabled());
            assert!(!refused.regional_chicken_step_enabled());
        }
    }

    #[test]
    fn bridge_configuration_is_disabled_by_default_and_refuses_activation() {
        let baseline: CoreFile = toml::from_str(DEFAULT_FILE).unwrap();
        assert!(!baseline.bridge.enabled);
        let mut props = Properties::default();
        props.fill_defaults();
        let disabled: CoreFile =
            toml::from_str("[bridge]\nenabled = false\njava-home = '/missing/trusted-jdk'").unwrap();
        assert!(ServerConfig::from_parts(Path::new("."), &props, &disabled).is_ok());
        let enabled: CoreFile = toml::from_str("[bridge]\nenabled = true").unwrap();
        let error = ServerConfig::from_parts(Path::new("."), &props, &enabled)
            .err()
            .unwrap();
        assert!(
            matches!(error, ConfigError::Invalid { file: "morecore.toml", message } if message.contains("no JVM"))
        );
        assert!(toml::from_str::<CoreFile>("[bridge]\nenabeld = true").is_err());
    }

    #[test]
    fn defaults_validate() {
        let mut props = Properties::default();
        props.fill_defaults();
        let core = CoreFile::default();
        let c = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert_eq!(c.bind.port(), 25565);
        assert_eq!(c.view_distance, 10);
        assert_eq!(c.difficulty, 1);
        assert_eq!(c.compression_threshold, Some(256));
        assert_eq!(c.proxy, ProxyMode::None);
        assert_eq!(c.dimension, Dimension::Overworld);
        assert!(!c.multiworld);
        assert!(!c.portal_preload);
        assert!(!c.pregen_only);
        assert_eq!(c.flat, FlatSettings::default());
        assert!(!c.enforce_secure_profile);
    }

    #[test]
    fn alternate_dimensions_have_distinct_builtin_flat_terrain() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.flat_base_y = -64;
        core.world.flat_layers = "unknown_overworld_block".into();
        for (name, dimension, biome, surface) in [
            (
                "minecraft:the_nether",
                Dimension::Nether,
                "nether_wastes",
                "netherrack",
            ),
            ("end", Dimension::End, "the_end", "end_stone"),
        ] {
            core.world.dimension = name.into();
            let c = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(c.dimension, dimension);
            assert!(!c.persistent_world);
            assert_eq!(c.flat.biome, morecore_data::biome_by_name(biome).unwrap());
            assert_eq!(c.flat.base_y, 60);
            assert_eq!(c.flat.layers.iter().map(|l| l.height).sum::<u32>(), 4);
            assert_eq!(
                c.flat.layers.last().unwrap().block,
                BlockState::parse(surface).unwrap()
            );
        }
    }

    #[test]
    fn volatile_flat_layers_keep_multi_property_state_together() {
        let properties = Properties::default();
        let config: CoreFile = toml::from_str(
            "[world]\nflat-layers = 'bedrock,2*stone_slab[type=top,waterlogged=false],grass_block'\n",
        )
        .unwrap();
        let config = ServerConfig::from_parts(Path::new("."), &properties, &config).unwrap();
        let chunk = morecore_world::FlatGenerator::new(config.flat_for(Dimension::Overworld), -64, 384)
            .generate(morecore_types::ChunkPos::new(0, 0));
        let slab = BlockState::parse("stone_slab[type=top,waterlogged=false]").unwrap();
        assert_eq!(chunk.block(0, 0, 0), BlockState::parse("bedrock").unwrap());
        assert_eq!(chunk.block(0, 1, 0), slab);
        assert_eq!(chunk.block(0, 2, 0), slab);
        assert_eq!(chunk.block(0, 3, 0), BlockState::parse("grass_block").unwrap());

        let mut bad = CoreFile::default();
        for layers in [
            "bedrock,stone_slab[type=top,waterlogged=false,grass_block",
            "bedrock,stone_slab[type=[top],waterlogged=false],grass_block",
        ] {
            bad.world.flat_layers = layers.into();
            assert!(ServerConfig::from_parts(Path::new("."), &properties, &bad).is_err());
        }
    }

    #[test]
    fn volatile_flat_settings_reject_layers_that_cannot_fit_build_height() {
        let properties = Properties::default();
        for (base, layers) in [
            (-65, "stone"),
            (320, "stone"),
            (319, "stone,stone"),
            (0, "0*stone"),
            (0, "385*stone"),
            (0, ""),
        ] {
            let mut config = CoreFile::default();
            config.world.flat_base_y = base;
            config.world.flat_layers = layers.into();
            let error = ServerConfig::from_parts(Path::new("."), &properties, &config).unwrap_err();
            assert!(
                error.to_string().contains("world.flat-"),
                "{base} {layers}: {error}"
            );
        }

        // Exactly fills the complete build span; unlike an overflowing
        // profile, this retains every configured layer in generated terrain.
        let mut config = CoreFile::default();
        config.world.flat_base_y = -64;
        config.world.flat_layers = "383*stone,grass_block".into();
        let config = ServerConfig::from_parts(Path::new("."), &properties, &config).unwrap();
        let chunk = morecore_world::FlatGenerator::new(config.flat_for(Dimension::Overworld), -64, 384)
            .generate(morecore_types::ChunkPos::new(0, 0));
        assert_eq!(chunk.block(0, -64, 0), BlockState::parse("stone").unwrap());
        assert_eq!(chunk.block(0, 319, 0), BlockState::parse("grass_block").unwrap());
    }

    #[test]
    fn multiworld_preserves_custom_overworld_when_starting_elsewhere() {
        let mut props = Properties::default();
        props.fill_defaults();
        let core: CoreFile = toml::from_str(
            "[world]\ndimension = 'nether'\nmultiworld = true\nflat-base-y = 32\nflat-layers = '2*stone'\nflat-biome = 'desert'\n",
        ).unwrap();
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(config.multiworld);
        assert_eq!(config.dimension, Dimension::Nether);
        assert_eq!(config.flat_for(Dimension::Nether), config.flat);
        let overworld = config.flat_for(Dimension::Overworld);
        assert_eq!(overworld.base_y, 32);
        assert_eq!(overworld.biome, morecore_data::biome_by_name("desert").unwrap());
        assert_eq!(overworld.layers.len(), 1);
        assert_eq!(overworld.layers[0].block, BlockState::parse("stone").unwrap());
        assert_eq!(overworld.layers[0].height, 2);
        let end = config.flat_for(Dimension::End);
        assert_eq!(end.layers[0].block, BlockState::parse("end_stone").unwrap());
    }

    #[test]
    fn startup_load_retains_first_port_from_utf8_bom_file() {
        let dir =
            std::env::temp_dir().join(format!("morecore-bom-properties-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        std::fs::write(dir.join("eula.txt"), "eula=true\n").unwrap();
        let properties = dir.join("server.properties");
        std::fs::write(
            &properties,
            "\u{feff}server-port=25567\nserver-ip=127.0.0.1\nonline-mode=false\n",
        )
        .unwrap();
        assert_eq!(ServerConfig::load(&dir).unwrap().bind.port(), 25567);
        let rewritten = std::fs::read_to_string(&properties).unwrap();
        assert!(rewritten.contains("\nserver-port=25567\n"));
        assert!(!rewritten.contains(r"\uFEFFserver-port"));
        assert_eq!(ServerConfig::load(&dir).unwrap().bind.port(), 25567);
    }

    #[test]
    fn startup_load_keeps_legacy_latin1_motd_through_default_bootstrap() {
        let dir = std::env::temp_dir().join(format!(
            "morecore-legacy-properties-{:032x}",
            rand::random::<u128>()
        ));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        std::fs::write(dir.join("eula.txt"), "eula=true\n").unwrap();
        let properties = dir.join("server.properties");
        std::fs::write(
            &properties,
            b"online-mode=false\nserver-ip=127.0.0.1\nserver-port=25567\nmotd=Caf\xe9\n",
        )
        .unwrap();
        let config = ServerConfig::load(&dir).unwrap();
        assert_eq!(config.motd, "Café");
        assert_eq!(config.bind.port(), 25567);
        let rewritten = std::fs::read_to_string(&properties).unwrap();
        assert!(rewritten.contains(r"motd=Caf\u00E9"));
        let reopened = ServerConfig::load(&dir).unwrap();
        assert_eq!(reopened.motd, config.motd);
        assert_eq!(reopened.bind, config.bind);
    }

    #[test]
    fn bootstrap_default_file_never_overwrites_a_newly_present_config() {
        let dir =
            std::env::temp_dir().join(format!("morecore-bootstrap-test-{:032x}", rand::random::<u128>()));
        std::fs::create_dir(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let second = dir.join("other.toml");
        let fault = create_default_file_with_directory_fence(&second, "# default", |parent| {
            assert_eq!(parent, dir);
            assert_eq!(std::fs::read_to_string(&second).unwrap(), "# default");
            Err(std::io::Error::other("directory sync failed"))
        });
        assert!(matches!(
            fault, Err(ConfigError::Io { path, source })
                if path == dir && source.to_string() == "directory sync failed"
        ));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "# default");

        let target = dir.join("morecore.toml");
        assert!(!target.exists());
        std::fs::write(&target, "# administrator file").unwrap();
        assert!(matches!(
            create_default_file(&target, DEFAULT_FILE),
            Err(ConfigError::Io { source, .. }) if source.kind() == std::io::ErrorKind::AlreadyExists
        ));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "# administrator file");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let eula = dir.join("eula.txt");
            let missing = dir.join("must-not-be-created");
            symlink(&missing, &eula).unwrap();
            assert!(matches!(
                check_eula(&dir),
                Err(ConfigError::Io { source, .. }) if source.kind() == std::io::ErrorKind::AlreadyExists
            ));
            assert_eq!(std::fs::read_link(&eula).unwrap(), missing);
            assert!(!missing.exists());
            std::fs::remove_file(eula).unwrap();
        }
        assert!(matches!(check_eula(&dir), Err(ConfigError::Eula(_))));
        assert!(
            std::fs::read_to_string(dir.join("eula.txt"))
                .unwrap()
                .ends_with("eula=false\n")
        );
    }

    #[test]
    fn rejects_invalid_dimension_before_creating_files() {
        struct TempDir(PathBuf);
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let tmp = TempDir(std::env::temp_dir().join(format!(
            "morecore-dimension-test-{}-{:032x}",
            std::process::id(),
            rand::random::<u128>()
        )));
        let dir = &tmp.0;
        std::fs::create_dir(dir).unwrap();
        std::fs::write(
            dir.join("morecore.toml"),
            "[world]\ndimension = 'unknown'\nmultiworld = true\npersistent = true\n",
        )
        .unwrap();
        let err = ServerConfig::load(dir).unwrap_err().to_string();
        assert!(err.contains("unknown world.dimension"), "{err}");
        for generator in ["pregen-only", "unsupported"] {
            std::fs::write(
                dir.join("morecore.toml"),
                format!("[world]\ngenerator = '{generator}'\n"),
            )
            .unwrap();
            let err = ServerConfig::load(dir).unwrap_err().to_string();
            assert!(err.contains("world.generator"), "{err}");
        }
        for name in [
            "morecore-world",
            "morecore-multiworld",
            "server.properties",
            "eula.txt",
        ] {
            assert!(!dir.join(name).exists(), "unexpected {name}");
        }
    }

    #[test]
    fn pregen_only_accepts_standalone_or_grouped_but_disallows_preloading() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.generator = "pregen-only".into();
        assert!(ServerConfig::from_parts(Path::new("."), &props, &core).is_err());
        core.world.persistent = true;
        for multiworld in [false, true] {
            core.world.multiworld = multiworld;
            for dimension in Dimension::ALL {
                core.world.dimension = dimension.key().into();
                let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
                assert!(config.pregen_only);
                assert_eq!(config.multiworld, multiworld);
                assert_eq!(config.dimension, dimension);
            }
            core.world.portal_preload = true;
            assert!(ServerConfig::from_parts(Path::new("."), &props, &core).is_err());
            core.world.portal_preload = false;
        }
    }

    #[test]
    fn ground_item_fixtures_are_explicitly_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        let core = CoreFile::default();
        assert!(
            !ServerConfig::from_parts(Path::new("."), &props, &core)
                .unwrap()
                .experimental_ground_items
        );
        let core: CoreFile = toml::from_str("[world]\nexperimental-ground-items = true\n").unwrap();
        assert!(
            ServerConfig::from_parts(Path::new("."), &props, &core)
                .unwrap()
                .experimental_ground_items
        );
    }

    #[test]
    fn survival_mining_is_explicitly_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        let core = CoreFile::default();
        assert!(
            !ServerConfig::from_parts(Path::new("."), &props, &core)
                .unwrap()
                .experimental_survival_mining
        );
        let core: CoreFile = toml::from_str("[world]\nexperimental-survival-mining = true\n").unwrap();
        assert!(
            ServerConfig::from_parts(Path::new("."), &props, &core)
                .unwrap()
                .experimental_survival_mining
        );
    }

    #[test]
    fn double_chest_requires_chest_view_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            core.world.experimental_double_chests = flags & 1 != 0;
            core.world.experimental_chests = flags & 2 != 0;
            core.world.experimental_block_use = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_double_chests, flags == 7);
            assert!(!config.experimental_chest_transfer);
        }
    }

    #[test]
    fn chest_transfers_require_view_block_use_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            core.world.experimental_chest_transfer = flags & 1 != 0;
            core.world.experimental_chests = flags & 2 != 0;
            core.world.experimental_block_use = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_chest_transfer, flags == 7);
        }
    }

    #[test]
    fn retained_chest_view_is_opt_in_for_persistent_worlds_and_never_grants_transfer() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..32 {
            core.world.experimental_retained_chest_view = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            core.world.experimental_chests = flags & 4 != 0;
            core.world.experimental_block_use = flags & 8 != 0;
            core.world.experimental_chest_transfer = flags & 16 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_retained_chest_view, flags & 3 == 3);
            assert!(!config.experimental_retained_chest_transfer);
            if config.experimental_retained_chest_view {
                assert!(!config.experimental_chest_transfer);
                assert!(!config.experimental_chests);
                assert!(!config.experimental_double_chests);
            }
        }
    }

    #[test]
    fn comparators_require_volatile_block_use_and_direct_redstone_but_not_wire() {
        let default: CoreFile = toml::from_str(DEFAULT_FILE).unwrap();
        assert!(!default.world.experimental_comparators);
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            core.world.experimental_comparators = flags & 1 != 0;
            core.world.experimental_block_use = flags & 2 != 0;
            core.world.experimental_direct_redstone = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_comparators, flags == 7);
            assert!(!config.experimental_flat_wire);
            assert!(!config.experimental_sloped_wire);
            assert!(!config.experimental_crop_soil);
            assert!(!config.experimental_crop_fertilization);
            assert!(!config.experimental_natural_crop_growth);
            assert!(!config.experimental_stem_fruit);
            assert_eq!(config.natural_crop_growth_chance_denominator, 1200);
            assert!(!config.experimental_farmland_moisture);
            assert!(!config.experimental_farmland_tilling);
            assert!(!config.experimental_survival_farmland_tilling);
            assert_eq!(config.farmland_moisture_interval_ticks, 200);
            assert!(!config.experimental_repeaters);
            assert!(!config.experimental_chest_transfer);
        }
    }

    #[test]
    fn placement_sound_is_independent_and_opt_in() {
        let default: CoreFile = toml::from_str(DEFAULT_FILE).unwrap();
        assert!(!default.world.experimental_placement_sound);
        let mut props = Properties::default();
        props.fill_defaults();
        let core: CoreFile = toml::from_str("[world]\nexperimental-placement-sound = true\n").unwrap();
        let server = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(server.experimental_placement_sound);
        assert!(!server.experimental_chests);
        assert!(!server.experimental_retained_chest_transfer);
    }

    #[test]
    fn retained_chest_transfer_explicit_enable_rejects_all_incompatible_modes() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            let enabled = flags & 1 != 0;
            core.world.experimental_retained_chest_transfer = enabled;
            core.world.persistent = flags & 2 != 0;
            core.world.experimental_retained_chest_view = flags & 4 != 0;
            core.world.multiworld = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core);
            if !enabled || (cfg!(unix) && flags == 7) {
                let config = config.unwrap();
                assert_eq!(config.experimental_retained_chest_transfer, enabled);
                if enabled {
                    assert!(config.experimental_retained_chest_view);
                    assert!(!config.experimental_chest_transfer);
                }
            } else {
                assert!(matches!(
                    config,
                    Err(ConfigError::Invalid { file: "morecore.toml", message })
                        if message.contains("experimental-retained-chest-transfer")
                ));
            }
        }
        let default: CoreFile = toml::from_str(DEFAULT_FILE).unwrap();
        assert!(!default.world.experimental_retained_chest_transfer);
    }

    #[test]
    fn chest_view_requires_block_use_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_chests = flags & 1 != 0;
            core.world.experimental_block_use = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_chests, flags == 3);
        }
    }

    #[test]
    fn pressure_plates_require_block_use_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_pressure_plates = flags & 1 != 0;
            core.world.experimental_block_use = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_pressure_plates, flags == 3);
            assert!(!config.experimental_direct_redstone);
        }
    }

    #[test]
    fn torches_require_the_volatile_redstone_chain_but_not_repeaters() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..32 {
            core.world.experimental_redstone_torches = flags & 1 != 0;
            core.world.experimental_flat_wire = flags & 2 != 0;
            core.world.experimental_direct_redstone = flags & 4 != 0;
            core.world.experimental_block_use = flags & 8 != 0;
            core.world.persistent = flags & 16 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_redstone_torches, flags == 15);
            assert!(!config.experimental_repeaters);
        }
    }

    #[test]
    fn repeaters_require_the_whole_volatile_redstone_chain() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..32 {
            core.world.experimental_repeaters = flags & 1 != 0;
            core.world.experimental_flat_wire = flags & 2 != 0;
            core.world.experimental_direct_redstone = flags & 4 != 0;
            core.world.experimental_block_use = flags & 8 != 0;
            core.world.persistent = flags & 16 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_repeaters, flags == 15);
        }
    }

    #[test]
    fn level_wire_requires_all_redstone_flags_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..32 {
            core.world.experimental_sloped_wire = flags & 16 != 0;
            core.world.experimental_flat_wire = flags & 1 != 0;
            core.world.experimental_direct_redstone = flags & 2 != 0;
            core.world.experimental_block_use = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_flat_wire, flags & 15 == 7);
            assert_eq!(config.experimental_sloped_wire, flags == 23);
        }
    }

    #[test]
    fn crop_soil_requires_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..4 {
            core.world.experimental_crop_soil = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_crop_soil, flags == 1);
        }
    }

    #[test]
    fn crop_fertilization_accepts_its_own_opt_in_only_in_volatile_worlds() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_crop_fertilization = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            core.world.experimental_crop_soil = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_crop_fertilization, flags & 3 == 1);
        }
    }

    #[test]
    fn natural_crops_are_volatile_opt_in_with_bounded_sampling_odds() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for (probability, expected) in [(0, 1), (1, 1), (1200, 1200), (u32::MAX, 120_000)] {
            core.world.experimental_natural_crop_growth = true;
            core.world.natural_crop_growth_chance_denominator = probability;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert!(config.experimental_natural_crop_growth);
            assert_eq!(config.natural_crop_growth_chance_denominator, expected);
        }
        core.world.persistent = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(!config.experimental_natural_crop_growth);
    }

    #[test]
    fn sweet_berry_harvest_is_separately_opt_in_with_volatile_ground_items() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_sweet_berry_harvest = flags & 1 != 0;
            core.world.experimental_ground_items = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_sweet_berry_harvest, flags == 3);
        }
    }

    #[test]
    fn ripe_stem_fruit_requires_both_flags_and_volatile_terrain() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_stem_fruit = flags & 1 != 0;
            core.world.experimental_natural_crop_growth = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_stem_fruit, flags == 3);
        }
    }

    #[test]
    fn farmland_moisture_is_volatile_opt_in_with_bounded_interval() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.experimental_farmland_moisture = true;
        for (interval, expected) in [(0, 1), (2, 2), (200, 200), (u64::MAX, 2400)] {
            core.world.farmland_moisture_interval_ticks = interval;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert!(config.experimental_farmland_moisture);
            assert_eq!(config.farmland_moisture_interval_ticks, expected);
        }
        core.world.persistent = true;
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(!config.experimental_farmland_moisture);
    }

    #[test]
    fn farmland_tilling_is_an_independent_volatile_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_farmland_tilling = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            core.world.experimental_farmland_moisture = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_farmland_tilling, flags & 3 == 1);
        }
    }

    #[test]
    fn survival_tilling_requires_both_flags_and_a_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_farmland_tilling = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            core.world.experimental_survival_farmland_tilling = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_survival_farmland_tilling, flags == 5);
        }
    }

    #[test]
    fn survival_path_flatten_requires_both_flags_and_a_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_block_use = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            core.world.experimental_survival_path_flatten = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_survival_path_flatten, flags == 5);
        }
    }

    #[test]
    fn cane_column_harvest_requires_volatile_cane_and_ground_items() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..16 {
            let mut core = CoreFile::default();
            core.world.experimental_sugar_cane_column_harvest = flags & 1 != 0;
            core.world.experimental_sugar_cane_harvest = flags & 2 != 0;
            core.world.experimental_ground_items = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_sugar_cane_column_harvest, flags == 7);
        }
    }

    #[test]
    fn berry_planting_is_separate_and_only_volatile() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..4 {
            let mut core = CoreFile::default();
            core.world.experimental_survival_berry_planting = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_survival_berry_planting, flags == 1);
        }
    }

    #[test]
    fn ripe_fruit_harvest_requires_volatile_mining_and_ground_items() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..16 {
            let mut core = CoreFile::default();
            core.world.experimental_ripe_fruit_harvest = flags & 1 != 0;
            core.world.experimental_survival_mining = flags & 2 != 0;
            core.world.experimental_ground_items = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_ripe_fruit_harvest, flags == 7);
        }
    }

    #[test]
    fn peaceful_saturation_requires_its_own_flag_and_volatile_food_and_vitals() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..16 {
            let mut core = CoreFile::default();
            core.world.experimental_peaceful_saturation = flags & 1 != 0;
            core.world.experimental_food = flags & 2 != 0;
            core.world.experimental_vitals = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_peaceful_saturation, flags == 7);
        }
    }

    #[test]
    fn saturated_regeneration_requires_volatile_food_and_vitals() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..16 {
            let mut core = CoreFile::default();
            core.world.experimental_saturated_regen = flags & 1 != 0;
            core.world.experimental_food = flags & 2 != 0;
            core.world.experimental_vitals = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_saturated_regen, flags == 7);
        }
    }

    #[test]
    fn starvation_is_independent_of_food_and_requires_volatile_vitals() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..8 {
            let mut core = CoreFile::default();
            core.world.experimental_starvation = flags & 1 != 0;
            core.world.experimental_vitals = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_starvation, flags == 3);
            assert!(!config.experimental_food);
        }
    }

    #[test]
    fn instant_bare_hand_harvests_require_volatile_world_and_ground_items() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..8 {
            let mut core = CoreFile::default();
            core.world.experimental_stem_harvest = flags & 1 != 0;
            core.world.experimental_sugar_cane_harvest = flags & 1 != 0;
            core.world.experimental_torch_harvest = flags & 1 != 0;
            core.world.experimental_small_flower_harvest = flags & 1 != 0;
            core.world.experimental_fungus_harvest = flags & 1 != 0;
            core.world.experimental_nether_roots_harvest = flags & 1 != 0;
            core.world.experimental_sea_pickle_harvest = flags & 1 != 0;
            core.world.experimental_tall_flower_harvest = flags & 1 != 0;
            core.world.experimental_ground_items = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_stem_harvest, flags == 3);
            assert_eq!(config.experimental_sugar_cane_harvest, flags == 3);
            assert_eq!(config.experimental_torch_harvest, flags == 3);
            assert_eq!(config.experimental_small_flower_harvest, flags == 3);
            assert_eq!(config.experimental_fungus_harvest, flags == 3);
            assert_eq!(config.experimental_nether_roots_harvest, flags == 3);
            assert_eq!(config.experimental_sea_pickle_harvest, flags == 3);
            assert_eq!(config.experimental_tall_flower_harvest, flags == 3);
        }
    }

    #[test]
    fn crop_planting_requires_its_own_volatile_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        for flags in 0..64 {
            let mut core = CoreFile::default();
            let (wheat, carrot, persistent) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
            let beetroot = flags & 8 != 0;
            let potato = flags & 16 != 0;
            let wart = flags & 32 != 0;
            core.world.experimental_survival_wheat_planting = wheat;
            core.world.experimental_survival_carrot_planting = carrot;
            core.world.experimental_survival_beetroot_planting = beetroot;
            core.world.experimental_survival_potato_planting = potato;
            core.world.experimental_survival_nether_wart_planting = wart;
            core.world.persistent = persistent;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_survival_wheat_planting, wheat && !persistent);
            assert_eq!(
                config.experimental_survival_carrot_planting,
                carrot && !persistent
            );
            assert_eq!(
                config.experimental_survival_beetroot_planting,
                beetroot && !persistent
            );
            assert_eq!(
                config.experimental_survival_potato_planting,
                potato && !persistent
            );
            assert_eq!(
                config.experimental_survival_nether_wart_planting,
                wart && !persistent
            );
            assert!(!config.experimental_nether_wart_harvest);
            assert!(!config.experimental_potato_harvest);
            assert!(!config.experimental_carrot_harvest);
            assert!(!config.experimental_beetroot_harvest);
        }
    }

    #[test]
    fn crop_harvest_requires_its_own_flag_ground_items_and_volatile_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..128 {
            core.world.experimental_wheat_harvest = flags & 1 != 0;
            core.world.experimental_ground_items = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            core.world.experimental_carrot_harvest = flags & 8 != 0;
            core.world.experimental_beetroot_harvest = flags & 16 != 0;
            core.world.experimental_potato_harvest = flags & 32 != 0;
            core.world.experimental_nether_wart_harvest = flags & 64 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_wheat_harvest, flags & 7 == 3);
            assert_eq!(config.experimental_carrot_harvest, flags & 14 == 10);
            assert_eq!(config.experimental_beetroot_harvest, flags & 22 == 18);
            assert_eq!(config.experimental_potato_harvest, flags & 38 == 34);
            assert_eq!(config.experimental_nether_wart_harvest, flags & 70 == 66);
        }
    }

    #[test]
    fn direct_redstone_requires_block_interaction_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_direct_redstone = flags & 1 != 0;
            core.world.experimental_block_use = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_direct_redstone, flags == 3);
        }
    }

    #[test]
    fn neighbor_connections_are_opt_in_for_volatile_worlds() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..4 {
            core.world.experimental_neighbor_connections = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_neighbor_connections, flags == 1);
        }
    }

    #[test]
    fn block_interaction_is_opt_in_for_volatile_worlds() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..4 {
            core.world.experimental_block_use = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_block_use, flags == 1);
        }
    }

    #[test]
    fn combat_gear_is_a_separate_pvp_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..32 {
            core.world.experimental_combat_gear = flags & 1 != 0;
            core.world.experimental_melee = flags & 2 != 0;
            core.world.experimental_vitals = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            props.set("pvp", if flags & 16 == 0 { "true" } else { "false" });
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_combat_gear, flags == 7);
        }
    }

    #[test]
    fn melee_requires_pvp_two_opt_ins_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            core.world.experimental_melee = flags & 1 != 0;
            core.world.experimental_vitals = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            props.set("pvp", if flags & 8 == 0 { "true" } else { "false" });
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_melee, flags == 3);
        }
    }

    #[test]
    fn stored_vitals_require_both_flags_and_world_storage() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_persistent_vitals = flags & 1 != 0;
            core.world.experimental_vitals = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_persistent_vitals, flags == 7);
            assert_eq!(config.experimental_vitals, [2, 3, 7].contains(&flags));
        }
    }

    #[test]
    fn death_requires_vitals_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_death = flags & 1 != 0;
            core.world.experimental_vitals = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_death, flags == 3);
        }
    }

    #[test]
    fn daylight_detector_use_requires_explicit_volatile_block_use_without_weather() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..32 {
            core.world.experimental_daylight_detector_periodic = flags & 16 != 0;
            core.world.experimental_daylight_detector_use = flags & 1 != 0;
            core.world.experimental_block_use = flags & 2 != 0;
            core.world.experimental_weather = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_daylight_detector_use, flags & 15 == 3);
            assert_eq!(config.experimental_daylight_detector_periodic, flags == 19);
        }
    }

    #[test]
    fn weather_requires_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..4 {
            core.world.experimental_weather = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_weather, flags == 1);
        }
    }

    #[test]
    fn food_requires_vitals_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_food = flags & 1 != 0;
            core.world.experimental_vitals = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_food, flags == 3);
        }
    }

    #[test]
    fn vitals_require_explicit_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..4 {
            core.world.experimental_vitals = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_vitals, flags == 1);
        }
    }

    #[test]
    fn plain_crafting_requires_inventory_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_plain_crafting = flags & 1 != 0;
            core.world.experimental_plain_inventory = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_plain_crafting, flags == 3);
        }
    }

    #[test]
    fn workbench_requires_inventory_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            core.world.experimental_workbench = flags & 1 != 0;
            core.world.experimental_furnace = flags & 1 != 0;
            core.world.experimental_furnace_retain_heat = flags & 8 != 0;
            core.world.experimental_plain_inventory = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_workbench, flags & 7 == 3);
            assert_eq!(config.experimental_furnace, flags & 7 == 3);
            assert_eq!(config.experimental_furnace_retain_heat, flags == 11);
        }
    }

    #[test]
    fn plain_inventory_clicks_require_explicit_opt_in_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..4 {
            core.world.experimental_plain_inventory = flags & 1 != 0;
            core.world.persistent = flags & 2 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_plain_inventory, flags == 1);
        }
    }

    #[test]
    fn plain_ground_drops_require_both_opt_ins_and_volatile_world() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..8 {
            core.world.experimental_ground_drops = flags & 1 != 0;
            core.world.experimental_ground_items = flags & 2 != 0;
            core.world.persistent = flags & 4 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_ground_drops, flags == 3);
        }
    }

    #[test]
    fn pickaxe_mining_requires_all_opt_ins_and_volatile_player_data() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        for flags in 0..16 {
            core.world.experimental_pickaxe_mining = flags & 1 != 0;
            core.world.experimental_survival_mining = flags & 2 != 0;
            core.world.experimental_ground_items = flags & 4 != 0;
            core.world.persistent = flags & 8 != 0;
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.experimental_pickaxe_mining, flags == 7);
        }
    }

    #[test]
    fn falling_blocks_require_explicit_volatile_world_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        for (world, active) in [
            ("", false),
            ("experimental-falling-blocks = false", false),
            ("experimental-falling-blocks = true", true),
            ("experimental-falling-blocks = true\npersistent = true", false),
        ] {
            let core: CoreFile = toml::from_str(&format!("[world]\n{world}")).unwrap();
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert_eq!(config.gravity_integration, active, "{world}");
        }
    }

    #[test]
    fn world_portal_preload_is_opt_in() {
        let mut props = Properties::default();
        props.fill_defaults();
        let core: CoreFile =
            toml::from_str("[world]\nmultiworld = true\npersistent = true\nportal-preload = true\n").unwrap();
        let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert!(config.portal_preload);
    }

    #[test]
    fn persistent_multiworld_accepts_each_initial_dimension() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.persistent = true;
        core.world.multiworld = true;
        for dimension in Dimension::ALL {
            core.world.dimension = dimension.key().into();
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert!(config.persistent_world);
            assert!(config.multiworld);
            assert_eq!(config.dimension, dimension);
        }
    }

    #[test]
    fn alternate_dimensions_can_enable_isolated_persistence() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.world.persistent = true;
        for dimension in [Dimension::Nether, Dimension::End] {
            core.world.dimension = dimension.key().into();
            let config = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
            assert!(config.persistent_world);
            assert_eq!(config.dimension, dimension);
        }
    }

    #[test]
    fn velocity_needs_a_secret() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        core.proxy.mode = "velocity".into();
        core.proxy.velocity_secret_file = String::new();
        assert!(ServerConfig::from_parts(Path::new("."), &props, &core).is_err());
        core.proxy.velocity_secret = "s3cret".into();
        let c = ServerConfig::from_parts(Path::new("."), &props, &core).unwrap();
        assert_eq!(
            c.proxy,
            ProxyMode::Velocity {
                secret: b"s3cret".to_vec()
            }
        );
    }

    #[test]
    fn proxy_protocol_requires_explicit_non_wildcard_peers() {
        let mut props = Properties::default();
        props.fill_defaults();
        let mut core = CoreFile::default();
        let load = |c: &CoreFile| ServerConfig::from_parts(Path::new("."), &props, c);
        assert!(load(&core).unwrap().proxy_protocol.is_none());
        core.network.proxy_protocol = true;
        assert!(load(&core).is_err());
        core.network.proxy_protocol_trusted_ips = vec!["0.0.0.0".into()];
        assert!(load(&core).is_err());
        core.network.proxy_protocol_trusted_ips = vec!["::ffff:127.0.0.1".into(), "2001:db8::2".into()];
        assert_eq!(
            load(&core).unwrap().proxy_protocol.unwrap(),
            ["127.0.0.1", "2001:db8::2"].map(|s| s.parse::<IpAddr>().unwrap())
        );
    }

    #[test]
    fn compression_can_be_disabled() {
        let mut props = Properties::default();
        props.fill_defaults();
        props.set("network-compression-threshold", "-1");
        let c = ServerConfig::from_parts(Path::new("."), &props, &CoreFile::default()).unwrap();
        assert_eq!(c.compression_threshold, None);
    }
}
