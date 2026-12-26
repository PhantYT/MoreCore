//! Single-block toggles. No neighbor changes or redstone propagation.

use morecore_data::{BlockState, block_has_tag};
use morecore_types::Direction;

/// Flip only the selected Boolean property, leaving the rest of the state intact.
pub(in super::super) fn toggle_single(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() {
        return None;
    }
    let property = match state.block().name {
        _ if hand_openable_trapdoor(state) => "open",
        "lever" => "powered",
        _ => return None,
    };
    let next = match state.get(property)? {
        "false" => "true",
        "true" => "false",
        _ => return None,
    };
    state.with(property, next)
}

/// The manual wooden trapdoor sound, keyed off the committed open bit.
pub(in crate::game) fn plain_wooden_trapdoor_sound(state: BlockState) -> Option<&'static str> {
    if !state.is_valid() || !block_has_tag(state.block_id(), "wooden_trapdoors") {
        return None;
    }
    match state.get("open")? {
        "true" => Some("minecraft:block.wooden_trapdoor.open"),
        "false" => Some("minecraft:block.wooden_trapdoor.close"),
        _ => None,
    }
}

pub(in crate::game) fn is_daylight_detector(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "daylight_detector"
}

fn daylight_mode(state: BlockState) -> Option<bool> {
    if !is_daylight_detector(state) {
        return None;
    }
    match state.get("inverted")? {
        "false" => Some(false),
        "true" => Some(true),
        _ => None,
    }
}

/// One canonical clear/open-sky sample at use time, not a ticking redstone source.
pub(in crate::game) fn sample_daylight_detector_click(
    state: BlockState,
    day_time: i64,
) -> Option<BlockState> {
    sampled_daylight_state(state, day_time, !daylight_mode(state)?)
}

pub(in crate::game) fn sample_daylight_detector_stable_mode(
    state: BlockState,
    day_time: i64,
) -> Option<BlockState> {
    sampled_daylight_state(state, day_time, daylight_mode(state)?)
}

fn sampled_daylight_state(state: BlockState, day_time: i64, inverted: bool) -> Option<BlockState> {
    use morecore_world::daylight_detector::daylight_detector_open_sky_1_21_11;

    let daytime = day_time.rem_euclid(24_000) as u32;
    let power = daylight_detector_open_sky_1_21_11(daytime)?;
    let strength = if inverted { power.inverted } else { power.normal };
    const LEVEL: [&str; 16] = [
        "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
    ];
    state
        .with("inverted", if inverted { "true" } else { "false" })?
        .with("power", LEVEL.get(usize::from(strength))?)
}

/// Ordinary trapdoors that admit manual use and preserve that choice without a power edge.
pub(in crate::game) fn hand_openable_trapdoor(state: BlockState) -> bool {
    state.is_valid()
        && (block_has_tag(state.block_id(), "wooden_trapdoors")
            || matches!(
                state.block().name,
                "copper_trapdoor"
                    | "exposed_copper_trapdoor"
                    | "weathered_copper_trapdoor"
                    | "oxidized_copper_trapdoor"
                    | "waxed_copper_trapdoor"
                    | "waxed_exposed_copper_trapdoor"
                    | "waxed_weathered_copper_trapdoor"
                    | "waxed_oxidized_copper_trapdoor"
            ))
}

/// Toggle one wooden gate. Opening from the opposite side turns the gate
/// to the player's horizontal direction. Closing never changes its orientation.
pub(in super::super) fn toggle_gate(state: BlockState, player: Direction) -> Option<BlockState> {
    if !player.is_horizontal() || !state.is_valid() || !block_has_tag(state.block_id(), "fence_gates") {
        return None;
    }
    match state.get("open")? {
        "true" => state.with("open", "false"),
        "false" => {
            let open = state.with("open", "true")?;
            if state.get("facing")? == player.opposite().name() {
                open.with("facing", player.name())
            } else {
                Some(open)
            }
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub(in super::super) enum CopperUse {
    Wax,
    Scrape,
}

/// Shears carve a plain pumpkin toward a side click or toward the player
/// for top and bottom clicks. Does not produce seed entities.
pub(in super::super) fn carve_plain_pumpkin(
    state: BlockState,
    face: Direction,
    player: Direction,
) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "pumpkin" || !player.is_horizontal() {
        return None;
    }
    let facing = if face.is_horizontal() {
        face
    } else {
        player.opposite()
    };
    BlockState::default_of("carved_pumpkin")?.with("facing", facing.name())
}

/// Axe-stripping changes only an unstripped log, wood, stem, hyphae or bamboo block
/// with an actual registered stripped counterpart, preserving its original axis.
pub(in super::super) fn strip_pillar(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() {
        return None;
    }
    let source = state.block().name;
    if source.starts_with("stripped_")
        || (source != "bamboo_block" && !block_has_tag(state.block_id(), "logs"))
    {
        return None;
    }
    let axis = state.get("axis")?;
    BlockState::default_of(&format!("stripped_{source}"))?.with("axis", axis)
}

/// Wax or scrape known single-cell copper without resetting any properties,
/// including live trapdoor position, lantern mount, contained water, bar connections, chain axes and bulb memory.
pub(in super::super) fn use_copper(state: BlockState, action: CopperUse) -> Option<BlockState> {
    const FAMILIES: [[&str; 4]; 11] = [
        [
            "copper_block",
            "exposed_copper",
            "weathered_copper",
            "oxidized_copper",
        ],
        [
            "cut_copper",
            "exposed_cut_copper",
            "weathered_cut_copper",
            "oxidized_cut_copper",
        ],
        [
            "cut_copper_slab",
            "exposed_cut_copper_slab",
            "weathered_cut_copper_slab",
            "oxidized_cut_copper_slab",
        ],
        [
            "cut_copper_stairs",
            "exposed_cut_copper_stairs",
            "weathered_cut_copper_stairs",
            "oxidized_cut_copper_stairs",
        ],
        [
            "chiseled_copper",
            "exposed_chiseled_copper",
            "weathered_chiseled_copper",
            "oxidized_chiseled_copper",
        ],
        [
            "copper_grate",
            "exposed_copper_grate",
            "weathered_copper_grate",
            "oxidized_copper_grate",
        ],
        [
            "copper_trapdoor",
            "exposed_copper_trapdoor",
            "weathered_copper_trapdoor",
            "oxidized_copper_trapdoor",
        ],
        [
            "copper_bulb",
            "exposed_copper_bulb",
            "weathered_copper_bulb",
            "oxidized_copper_bulb",
        ],
        [
            "copper_bars",
            "exposed_copper_bars",
            "weathered_copper_bars",
            "oxidized_copper_bars",
        ],
        [
            "copper_lantern",
            "exposed_copper_lantern",
            "weathered_copper_lantern",
            "oxidized_copper_lantern",
        ],
        [
            "copper_chain",
            "exposed_copper_chain",
            "weathered_copper_chain",
            "oxidized_copper_chain",
        ],
    ];
    if !state.is_valid() {
        return None;
    }
    let name = state.block().name;
    let (base, waxed) = name
        .strip_prefix("waxed_")
        .map_or((name, false), |base| (base, true));
    let (family, age) = FAMILIES.iter().find_map(|family| {
        family
            .iter()
            .position(|&member| member == base)
            .map(|age| (family, age))
    })?;
    let mut next = match (action, waxed) {
        (CopperUse::Wax, false) => BlockState::default_of(&format!("waxed_{base}")),
        (CopperUse::Wax, true) => None,
        (CopperUse::Scrape, true) => BlockState::default_of(base),
        (CopperUse::Scrape, false) => BlockState::default_of(family[age.checked_sub(1)?]),
    }?;
    if next.block().props().count() != state.block().props().count() {
        return None;
    }
    for property in state.block().props() {
        next = next.with(property.name, state.get(property.name)?)?;
    }
    Some(next)
}

/// Add water to an empty or already-water cauldron; never replace other fluids.
pub(in super::super) fn fill_water_cauldron(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || !matches!(state.block().name, "cauldron" | "water_cauldron") {
        return None;
    }
    BlockState::parse("water_cauldron[level=3]")
}

/// A held Survival bucket may fill an empty or partially filled water
/// cauldron, but spending a bucket on unchanged/full terrain is refused.
pub(in super::super) fn fill_survival_water_cauldron(state: BlockState) -> Option<BlockState> {
    let full = fill_water_cauldron(state)?;
    (full != state).then_some(full)
}

/// Placement into a known free water source produces a cold waterlogged
/// campfire. Never repair arbitrary historic states or infer a fluid source.
pub(in super::super) fn extinguish_placed_source_campfire(
    campfire: BlockState,
    replaced: Option<BlockState>,
) -> Option<BlockState> {
    let source = replaced.filter(|state| state.is_valid())?;
    if !super::concrete_contact::free_source(source)
        || !campfire.is_valid()
        || !matches!(campfire.block().name, "campfire" | "soul_campfire")
        || campfire.get("waterlogged") != Some("true")
        || campfire.get("lit") != Some("true")
    {
        return None;
    }
    campfire.with("lit", "false")
}

/// Contain the bucket source in an exact ordinary or soul campfire and extinguish it.
pub(in super::super) fn bucket_waterlog_campfire(state: BlockState) -> Option<BlockState> {
    if !state.is_valid()
        || !matches!(state.block().name, "campfire" | "soul_campfire")
        || state.get("waterlogged") != Some("false")
    {
        return None;
    }
    state.with("waterlogged", "true")?.with("lit", "false")
}

/// Toggle one dry campfire's flame without editing its orientation, smoke flag or contents.
pub(in super::super) fn toggle_campfire(state: BlockState, light: bool) -> Option<BlockState> {
    if !state.is_valid()
        || !matches!(state.block().name, "campfire" | "soul_campfire")
        || state.get("waterlogged") != Some("false")
    {
        return None;
    }
    let previous = if light { "false" } else { "true" };
    let next = if light { "true" } else { "false" };
    (state.get("lit") == Some(previous))
        .then(|| state.with("lit", next))
        .flatten()
}

/// Flatten known exposed dirt-family terrain, not the bottom face or a covered block.
pub(in super::super) fn dirt_path_source(state: BlockState) -> bool {
    state.is_valid()
        && matches!(
            state.block().name,
            "grass_block" | "dirt" | "podzol" | "coarse_dirt" | "mycelium" | "rooted_dirt"
        )
}

pub(in super::super) fn flatten_dirt_path(
    state: BlockState,
    above: BlockState,
    face: Direction,
) -> Option<BlockState> {
    (dirt_path_source(state) && above.is_valid() && above.is_air() && face != Direction::Down)
        .then(|| BlockState::default_of("dirt_path"))
        .flatten()
}

/// Contain lava without replacing other fluids; older clients do not represent this state.
pub(in super::super) fn fill_lava_cauldron(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || !matches!(state.block().name, "cauldron" | "lava_cauldron") {
        return None;
    }
    BlockState::default_of("lava_cauldron")
}

/// Survival refill only accepts the actual empty cauldron, never replacing
/// water, powder snow, or an already-full lava cauldron.
pub(in super::super) fn fill_survival_lava_cauldron(state: BlockState) -> Option<BlockState> {
    let full = fill_lava_cauldron(state)?;
    (full != state).then_some(full)
}

/// Fill an empty or powder-snow cauldron to level three; other contents are unchanged.
pub(in super::super) fn fill_powder_snow_cauldron(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || !matches!(state.block().name, "cauldron" | "powder_snow_cauldron") {
        return None;
    }
    BlockState::parse("powder_snow_cauldron[level=3]")
}

/// A Survival refill may add snow to a partial fill but never spends a
/// trusted bucket on an already full cauldron or replaces another fluid.
pub(in super::super) fn fill_survival_powder_snow_cauldron(state: BlockState) -> Option<BlockState> {
    fill_powder_snow_cauldron(state).filter(|&full| full != state)
}

/// Remove a whole supported bucket volume, never a partial fill.
pub(in super::super) fn bucket_cauldron(state: BlockState, allow_modern: bool) -> Option<BlockState> {
    if !state.is_valid() {
        return None;
    }
    match state.block().name {
        "water_cauldron" if state.get("level") == Some("3") => BlockState::default_of("cauldron"),
        "lava_cauldron" if allow_modern => BlockState::default_of("cauldron"),
        "powder_snow_cauldron" if allow_modern && state.get("level") == Some("3") => {
            BlockState::default_of("cauldron")
        }
        _ => None,
    }
}

/// Remove one layer of cauldron water without creating an inventory item.
pub(in super::super) fn bottle_water_cauldron(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "water_cauldron" {
        return None;
    }
    match state.get("level")? {
        "3" => state.with("level", "2"),
        "2" => state.with("level", "1"),
        "1" => BlockState::default_of("cauldron"),
        _ => None,
    }
}

/// Charge an ordinary respawn anchor by one, without invoking respawn or any empty-hand behavior.
pub(in super::super) fn charge_respawn_anchor(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "respawn_anchor" {
        return None;
    }
    let old: u8 = state.get("charges")?.parse().ok()?;
    match old {
        0 => state.with("charges", "1"),
        1 => state.with("charges", "2"),
        2 => state.with("charges", "3"),
        3 => state.with("charges", "4"),
        4 => Some(state),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum ButtonPress {
    /// The click is handled without resetting or stacking its release timer.
    AlreadyPowered,
    New {
        pressed: BlockState,
        released: BlockState,
        delay: u64,
    },
}

/// Return the block-local transition and fixed duration for the supported
/// compatibility subset: buttons in the wooden tag 30 ticks, stone-like 20 ticks.
/// The caller schedules release; no projectile or redstone behavior is implied.
pub(in super::super) fn press_button(state: BlockState) -> Option<ButtonPress> {
    if !state.is_valid() {
        return None;
    }
    let delay = match state.block().name {
        "stone_button" | "polished_blackstone_button" => 20,
        _ if block_has_tag(state.block_id(), "wooden_buttons") => 30,
        _ => return None,
    };
    match state.get("powered")? {
        "true" => Some(ButtonPress::AlreadyPowered),
        "false" => Some(ButtonPress::New {
            pressed: state.with("powered", "true")?,
            released: state,
            delay,
        }),
        _ => None,
    }
}

/// Verified ordinary note-block base instruments. Other blocks are not guessed.
pub(in crate::game) fn plain_note_instrument(base: BlockState) -> Option<&'static str> {
    if !base.is_valid() {
        return None;
    }
    match base.block().name {
        "air" | "cave_air" | "void_air" | "dirt" | "grass_block" => Some("harp"),
        "stone" | "cobblestone" | "granite" | "diorite" | "andesite" | "netherrack" => Some("basedrum"),
        "polished_granite" | "polished_diorite" | "polished_andesite" | "bricks" | "stone_bricks"
        | "obsidian" | "crying_obsidian" | "blackstone" | "deepslate" => Some("basedrum"),
        "sand" | "red_sand" | "gravel" => Some("snare"),
        "gold_block" => Some("bell"),
        "clay" => Some("flute"),
        "packed_ice" => Some("chime"),
        "bone_block" => Some("xylophone"),
        "glass" | "glass_pane" => Some("hat"),
        name if name.ends_with("_stained_glass") || name.ends_with("_stained_glass_pane") => Some("hat"),
        "iron_block" => Some("iron_xylophone"),
        "soul_sand" => Some("cow_bell"),
        "pumpkin" => Some("didgeridoo"),
        "emerald_block" => Some("bit"),
        "hay_block" => Some("banjo"),
        "glowstone" => Some("pling"),
        "bookshelf" | "chiseled_bookshelf" | "jukebox" => Some("bass"),
        name if exact_overworld_log_note_base(name) => Some("bass"),
        _ if morecore_data::block_has_tag(base.block_id(), "planks") => Some("bass"),
        _ if morecore_data::block_has_tag(base.block_id(), "wool") => Some("guitar"),
        _ => None,
    }
}

// Keep bark/stripped pillars separate from partial wood shapes and unrelated tags.
fn exact_overworld_log_note_base(name: &str) -> bool {
    let name = name.strip_prefix("stripped_").unwrap_or(name);
    let wood = name.strip_suffix("_log").or_else(|| name.strip_suffix("_wood"));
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

fn plain_note_sound(instrument: &str) -> Option<&'static str> {
    match instrument {
        "harp" => Some("minecraft:block.note_block.harp"),
        "basedrum" => Some("minecraft:block.note_block.basedrum"),
        "bass" => Some("minecraft:block.note_block.bass"),
        "snare" => Some("minecraft:block.note_block.snare"),
        "bell" => Some("minecraft:block.note_block.bell"),
        "flute" => Some("minecraft:block.note_block.flute"),
        "chime" => Some("minecraft:block.note_block.chime"),
        "xylophone" => Some("minecraft:block.note_block.xylophone"),
        "guitar" => Some("minecraft:block.note_block.guitar"),
        "hat" => Some("minecraft:block.note_block.hat"),
        "iron_xylophone" => Some("minecraft:block.note_block.iron_xylophone"),
        "cow_bell" => Some("minecraft:block.note_block.cow_bell"),
        "didgeridoo" => Some("minecraft:block.note_block.didgeridoo"),
        "bit" => Some("minecraft:block.note_block.bit"),
        "banjo" => Some("minecraft:block.note_block.banjo"),
        "pling" => Some("minecraft:block.note_block.pling"),
        _ => None,
    }
}

/// A limited direct source model: only an adjacent redstone block, never indirect inputs.
fn adjacent_redstone_block(neighbors: [Option<BlockState>; 6]) -> Option<bool> {
    if neighbors
        .iter()
        .flatten()
        .any(|n| n.is_valid() && n.block().name == "redstone_block")
    {
        Some(true)
    } else if neighbors.iter().all(|n| n.is_some_and(BlockState::is_valid)) {
        Some(false)
    } else {
        None
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::game) struct NotePowerSources {
    pub(in crate::game) torches: bool,
    pub(in crate::game) observers: bool,
    pub(in crate::game) repeaters: bool,
}

pub(in crate::game) fn direct_note_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
    sources: NotePowerSources,
) -> Option<(BlockState, bool)> {
    if !state.is_valid() || state.block().name != "note_block" {
        return None;
    }
    let old = state.get("powered")? == "true";
    let directed_power = Direction::ALL.into_iter().zip(neighbors).any(|(side, neighbor)| {
        let toward = side.opposite();
        neighbor.is_some_and(|source| {
            (sources.torches && super::torch_state::emits_towards(source, toward))
                || (sources.observers && super::observer_state::output(source) == Some(toward))
                || (sources.repeaters && super::repeater_state::powers_toward(source, toward))
        })
    });
    let switch = neighbors.iter().flatten().copied().any(|source| {
        source.is_valid()
            && ((source.block().name == "lever" && source.get("powered") == Some("true"))
                || press_button(source) == Some(ButtonPress::AlreadyPowered))
    });
    let new = directed_power || switch || adjacent_redstone_block(neighbors)?;
    (old != new).then_some(())?;
    Some((state.with("powered", if new { "true" } else { "false" })?, new))
}

/// Only an isolated dry flat powered/activator rail above known stone
/// follows adjacent redstone blocks and powered switches, not a rail chain.
pub(in crate::game) fn direct_powered_rail(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
) -> Option<BlockState> {
    if !state.is_valid()
        || !matches!(state.block().name, "powered_rail" | "activator_rail")
        || state.get("waterlogged") != Some("false")
        || !matches!(state.get("shape"), Some("north_south" | "east_west"))
        || !neighbors[Direction::Down.id() as usize]
            .is_some_and(|s| s.is_valid() && s.block().name == "stone")
        || !neighbors.iter().all(|neighbor| {
            neighbor.is_some_and(|s| {
                s.is_valid()
                    && !matches!(
                        s.block().name,
                        "rail" | "powered_rail" | "activator_rail" | "detector_rail"
                    )
            })
        })
    {
        return None;
    }
    let powered_switch = neighbors.iter().flatten().copied().any(|source| {
        (source.block().name == "lever" && source.get("powered") == Some("true"))
            || press_button(source) == Some(ButtonPress::AlreadyPowered)
    });
    let next = if powered_switch || adjacent_redstone_block(neighbors)? {
        "true"
    } else {
        "false"
    };
    if state.get("powered")? == next {
        return None;
    }
    state.with("powered", next)
}

#[derive(Clone, Copy, Default)]
pub(in crate::game) struct HopperPowerSources {
    pub observers: bool,
    pub ordinary_plates: bool,
    pub weighted_plates: bool,
    pub torches: bool,
    pub repeaters: bool,
}

/// A hopper stores an inverted lock bit. Only a complete known neighborhood
/// and exact adjacent sources or directed outputs are read; no items move.
pub(in crate::game) fn direct_hopper_lock(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
    sources: HopperPowerSources,
    analog_power: Option<bool>,
) -> Option<BlockState> {
    if !state.is_valid()
        || state.block().name != "hopper"
        || !neighbors
            .iter()
            .all(|neighbor| neighbor.is_some_and(BlockState::is_valid))
    {
        return None;
    }
    let powered_source = Direction::ALL.into_iter().zip(neighbors).any(|(side, neighbor)| {
        neighbor.is_some_and(|source| {
            (source.block().name == "lever" && source.get("powered") == Some("true"))
                || press_button(source) == Some(ButtonPress::AlreadyPowered)
                || (sources.ordinary_plates && super::plate_state::powered(source) == Some(true))
                || (sources.weighted_plates
                    && super::plate_state::weighted_power(source).is_some_and(|level| level > 0))
                || (sources.torches && super::torch_state::emits_towards(source, side.opposite()))
                || (sources.observers && super::observer_state::output(source) == Some(side.opposite()))
                || (sources.repeaters && super::repeater_state::powers_toward(source, side.opposite()))
        })
    });
    let enabled = if powered_source || adjacent_redstone_block(neighbors)? || analog_power == Some(true) {
        "false"
    } else if analog_power == Some(false) {
        "true"
    } else {
        // An aimed but unsampled comparator is not proof of no power.
        return None;
    };
    if state.get("enabled")? == enabled {
        return None;
    }
    state.with("enabled", enabled)
}

/// Manual opening/closing is independent while input is unchanged.
/// An admitted repeater only supplies a signal to the side its output faces.
pub(in crate::game) fn direct_fence_gate_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
    repeaters: bool,
    observers: bool,
    torches: bool,
    comparator: Option<bool>,
) -> Option<BlockState> {
    if !state.is_valid()
        || !block_has_tag(state.block_id(), "fence_gates")
        || !neighbors.iter().all(|n| n.is_some_and(BlockState::is_valid))
    {
        return None;
    }
    let directed = Direction::ALL.into_iter().zip(neighbors).any(|(side, source)| {
        source.is_some_and(|s| {
            (repeaters && super::repeater_state::powers_toward(s, side.opposite()))
                || (torches && super::torch_state::emits_towards(s, side.opposite()))
                || (observers && super::observer_state::output(s) == Some(side.opposite()))
        })
    });
    let pressed_switch = neighbors.iter().flatten().copied().any(|source| {
        (source.block().name == "lever" && source.get("powered") == Some("true"))
            || press_button(source) == Some(ButtonPress::AlreadyPowered)
    });
    let input = if directed || pressed_switch || adjacent_redstone_block(neighbors)? || comparator? {
        "true"
    } else {
        "false"
    };
    if state.get("powered")? == input {
        return None;
    }
    state.with("powered", input)?.with("open", input)
}

/// Hand-openable trapdoors change open only on a real power edge. Manual choices
/// survive while the input is unchanged, as do mounting and contained water.
pub(in crate::game) fn direct_hand_openable_trapdoor_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
    repeaters: bool,
    comparator: Option<bool>,
) -> Option<BlockState> {
    if !hand_openable_trapdoor(state)
        || !matches!(state.get("waterlogged"), Some("true" | "false"))
        || !neighbors.iter().all(|n| n.is_some_and(BlockState::is_valid))
    {
        return None;
    }
    let pressed = neighbors
        .iter()
        .flatten()
        .copied()
        .any(|source| press_button(source) == Some(ButtonPress::AlreadyPowered));
    let directed = repeaters
        && Direction::ALL.into_iter().zip(neighbors).any(|(side, source)| {
            source.is_some_and(|s| super::repeater_state::powers_toward(s, side.opposite()))
        });
    let input = if directed || pressed || adjacent_redstone_block(neighbors)? || comparator? {
        "true"
    } else {
        "false"
    };
    if state.get("powered")? == input {
        return None;
    }
    state.with("powered", input)?.with("open", input)
}

/// A dry iron trapdoor follows direct power; this does not change hinge geometry,
/// perform fluid updates, or open any other trapdoor family.
pub(in crate::game) fn direct_iron_trapdoor_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "iron_trapdoor" || state.get("waterlogged") != Some("false")
    {
        return None;
    }
    iron_trapdoor_input(state, neighbors)
}

/// Waterlogged trapdoors retain their source state through each direct power edge.
pub(in crate::game) fn direct_wet_iron_trapdoor_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "iron_trapdoor" || state.get("waterlogged") != Some("true")
    {
        return None;
    }
    iron_trapdoor_input(state, neighbors)
}

fn iron_trapdoor_input(state: BlockState, neighbors: [Option<BlockState>; 6]) -> Option<BlockState> {
    let adjacent_lever = neighbors.iter().flatten().any(|source| {
        source.is_valid() && source.block().name == "lever" && source.get("powered") == Some("true")
    });
    let next = if adjacent_lever || adjacent_redstone_block(neighbors)? {
        "true"
    } else {
        "false"
    };
    let replacement = state.with("powered", next)?.with("open", next)?;
    (replacement != state).then_some(replacement)
}

/// The ordinary and oxidized copper bulb family, including waxed variants.
pub(in crate::game) fn is_copper_bulb(state: BlockState) -> bool {
    state.is_valid() && {
        let name = state.block().name;
        name == "copper_bulb" || name.ends_with("_copper_bulb")
    }
}

#[derive(Clone, Copy)]
pub(in crate::game) struct BulbPowerSources {
    pub repeaters: bool,
    pub ordinary_plates: bool,
    pub weighted_plates: bool,
    pub torches: bool,
    pub observers: bool,
    /// None means an aimed comparator's committed analog sample is unknown.
    pub comparator: Option<bool>,
}

/// Rising power toggles stored light. Falling power clears only the edge latch.
pub(in crate::game) fn direct_copper_bulb_power(
    state: BlockState,
    neighbors: [Option<BlockState>; 6],
    sources: BulbPowerSources,
) -> Option<BlockState> {
    if !is_copper_bulb(state) {
        return None;
    }
    let old = state.get("powered")? == "true";
    let repeater_powers = sources.repeaters
        && Direction::ALL.into_iter().zip(neighbors).any(|(side, neighbor)| {
            neighbor.is_some_and(|source| super::repeater_state::powers_toward(source, side.opposite()))
        });
    let switch_powers = neighbors.iter().flatten().copied().any(|source| {
        source.is_valid()
            && ((source.block().name == "lever" && source.get("powered") == Some("true"))
                || press_button(source) == Some(ButtonPress::AlreadyPowered)
                || (sources.ordinary_plates && super::plate_state::powered(source) == Some(true))
                || (sources.weighted_plates
                    && super::plate_state::weighted_power(source).is_some_and(|level| level > 0)))
    });
    let torch_powers = sources.torches
        && Direction::ALL.into_iter().zip(neighbors).any(|(side, neighbor)| {
            neighbor.is_some_and(|source| super::torch_state::emits_towards(source, side.opposite()))
        });
    let observer_powers = sources.observers
        && Direction::ALL.into_iter().zip(neighbors).any(|(side, neighbor)| {
            neighbor.and_then(super::observer_state::output) == Some(side.opposite())
        });
    let next = if repeater_powers
        || switch_powers
        || torch_powers
        || observer_powers
        || sources.comparator == Some(true)
        || adjacent_redstone_block(neighbors)?
    {
        true
    } else {
        // A missing analog sample cannot clear an existing edge latch.
        sources.comparator?
    };

    (old != next).then_some(())?;
    if next {
        let lit = if state.get("lit")? == "true" {
            "false"
        } else {
            "true"
        };
        state.with("powered", "true")?.with("lit", lit)
    } else {
        state.with("powered", "false")
    }
}

/// Play the existing supported note and instrument without advancing the pitch.
pub(in crate::game) fn plain_note_playback(state: BlockState) -> Option<(f32, &'static str)> {
    if !state.is_valid() || state.block().name != "note_block" {
        return None;
    }
    let pitch: u8 = state.get("note")?.parse().ok()?;
    if pitch > 24 {
        return None;
    }
    Some((
        2.0_f64.powf((f64::from(pitch) - 12.0) / 12.0) as f32,
        plain_note_sound(state.get("instrument")?)?,
    ))
}

/// A preview strike on an ordinary note block plays its existing pitch only
/// if the loaded space above it is known air.
pub(in crate::game) fn preview_plain_note(
    state: BlockState,
    above: Option<BlockState>,
) -> Option<(f32, &'static str)> {
    above.filter(|s| s.is_valid() && s.is_air())?;
    plain_note_playback(state)
}

/// Cycle one note and learn the instrument from a supported actual base.
pub(in crate::game) fn tune_plain_note(
    state: BlockState,
    base: BlockState,
) -> Option<(BlockState, f32, &'static str)> {
    if !state.is_valid() || state.block().name != "note_block" {
        return None;
    }
    plain_note_sound(state.get("instrument")?)?;
    let note: u8 = state.get("note")?.parse().ok()?;
    if note > 24 {
        return None;
    }
    let instrument = plain_note_instrument(base)?;
    let sound = plain_note_sound(instrument)?;
    let next = (note + 1) % 25;
    let tuned = state
        .with("instrument", instrument)?
        .with("note", &next.to_string())?;
    Some((tuned, 2.0_f64.powf((f64::from(next) - 12.0) / 12.0) as f32, sound))
}

/// Rebind only the instrument; this is also used for silent neighbor edits.
pub(in crate::game) fn learn_plain_note_base(state: BlockState, base: BlockState) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "note_block" {
        return None;
    }
    plain_note_sound(state.get("instrument")?)?;
    state.with("instrument", plain_note_instrument(base)?)
}

#[derive(Clone, Copy)]
pub(in crate::game) enum CandleUse {
    Ignite,
    Extinguish { upper_hit: bool },
}

/// A live, empty-handed Survival or Creative player may snuff a candle.
/// Held tools are handled separately so this action never spends durability.
pub(in crate::game) fn empty_hand_candle_use(
    mode: morecore_types::GameMode,
    off_hand_empty: bool,
    cursor_y: f32,
) -> Option<CandleUse> {
    use morecore_types::GameMode;
    (matches!(mode, GameMode::Creative | GameMode::Survival) && off_hand_empty).then_some(
        CandleUse::Extinguish {
            upper_hit: cursor_y > 0.5,
        },
    )
}

/// Local candle transitions: no fire placement, creative tool wear or particles.
pub(in crate::game) fn use_candle(state: BlockState, action: CandleUse) -> Option<BlockState> {
    if !state.is_valid() {
        return None;
    }
    let name = state.block().name;
    let ordinary = (name == "candle" || name.ends_with("_candle")) && state.get("candles").is_some();
    let on_cake = name == "candle_cake" || name.ends_with("_candle_cake");
    if !ordinary && !on_cake {
        return None;
    }
    match (action, state.get("lit")?) {
        (CandleUse::Ignite, "false") if !ordinary || state.get("waterlogged") == Some("false") => {
            state.with("lit", "true")
        }
        (CandleUse::Extinguish { upper_hit }, "true") if ordinary || upper_hit => state.with("lit", "false"),
        _ => None,
    }
}

/// A bucket fills ordinary candles and extinguishes any flame without
/// changing their stack height or color. Cake candles have no contained source.
pub(in crate::game) fn bucket_waterlog_candle(state: BlockState) -> Option<BlockState> {
    if !state.is_valid()
        || !block_has_tag(state.block_id(), "candles")
        || state.get("waterlogged") != Some("false")
    {
        return None;
    }
    state.with("waterlogged", "true")?.with("lit", "false")
}

/// A held Creative bucket waterlogs a registered lantern without changing
/// its copper finish, light family, or how it hangs from the mount.
pub(in crate::game) fn bucket_waterlog_lantern(state: BlockState) -> Option<BlockState> {
    (super::place::is_known_lantern(state)
        && state.get("waterlogged") == Some("false")
        && matches!(state.get("hanging"), Some("true" | "false")))
    .then(|| state.with("waterlogged", "true"))
    .flatten()
}

/// Recover contained lantern water without replacing the mounted lantern.
pub(in crate::game) fn bucket_drain_lantern(state: BlockState) -> Option<BlockState> {
    (super::place::is_known_lantern(state)
        && state.get("waterlogged") == Some("true")
        && matches!(state.get("hanging"), Some("true" | "false")))
    .then(|| state.with("waterlogged", "false"))
    .flatten()
}

/// Fill a registered chain without changing its axis or finish.
pub(in crate::game) fn bucket_waterlog_chain(state: BlockState) -> Option<BlockState> {
    (state.is_valid()
        && block_has_tag(state.block_id(), "chains")
        && matches!(state.get("axis"), Some("x" | "y" | "z"))
        && state.get("waterlogged") == Some("false"))
    .then(|| state.with("waterlogged", "true"))
    .flatten()
}

/// Fill the contained source without changing the registered grate finish.
pub(in crate::game) fn bucket_waterlog_copper_grate(state: BlockState) -> Option<BlockState> {
    copper_grate_waterlog_transition(state, "false", "true")
}

/// Drain only the contained source, preserving the exact grate finish.
pub(in crate::game) fn bucket_drain_copper_grate(state: BlockState) -> Option<BlockState> {
    copper_grate_waterlog_transition(state, "true", "false")
}

fn copper_grate_waterlog_transition(state: BlockState, from: &str, to: &str) -> Option<BlockState> {
    (state.is_valid()
        && matches!(
            state.block().name,
            "copper_grate"
                | "exposed_copper_grate"
                | "weathered_copper_grate"
                | "oxidized_copper_grate"
                | "waxed_copper_grate"
                | "waxed_exposed_copper_grate"
                | "waxed_weathered_copper_grate"
                | "waxed_oxidized_copper_grate"
        )
        && state.get("waterlogged") == Some(from))
    .then(|| state.with("waterlogged", to))
    .flatten()
}

/// Fill the contained source in an exact ordinary sea-pickle stack.
pub(in crate::game) fn bucket_waterlog_sea_pickle(state: BlockState) -> Option<BlockState> {
    (state.is_valid() && state.block().name == "sea_pickle" && state.get("waterlogged") == Some("false"))
        .then(|| state.with("waterlogged", "true"))
        .flatten()
}

/// Resolve an ordinary candle item to its exact, initially unlit cake variant.
pub(in crate::game) fn candle_cake_variant(candle: &str) -> Option<BlockState> {
    if candle != "candle" && !candle.ends_with("_candle") {
        return None;
    }
    BlockState::default_of(&format!("{candle}_cake")).filter(|s| s.get("lit") == Some("false"))
}

pub(in crate::game) fn can_decorate_cake(cake: BlockState) -> bool {
    cake.is_valid() && cake.block().name == "cake" && cake.get("bites") == Some("0")
}

/// Take exactly one of the seven slices of a plain placed cake.
pub(in crate::game) fn bite_plain_cake(state: BlockState) -> Option<BlockState> {
    if !state.is_valid() || state.block().name != "cake" {
        return None;
    }
    const NEXT_BITES: [&str; 6] = ["1", "2", "3", "4", "5", "6"];
    let bites: usize = state.get("bites")?.parse().ok()?;
    match NEXT_BITES.get(bites) {
        Some(next) => state.with("bites", next),
        None if bites == NEXT_BITES.len() => Some(BlockState::AIR),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_wooden_trapdoor_feedback_follows_committed_open_bit() {
        for name in ["oak_trapdoor", "spruce_trapdoor", "crimson_trapdoor"] {
            let closed = BlockState::default_of(name)
                .unwrap()
                .with("open", "false")
                .unwrap();
            let open = toggle_single(closed).unwrap();
            assert_eq!(
                plain_wooden_trapdoor_sound(open),
                Some("minecraft:block.wooden_trapdoor.open")
            );
            assert_eq!(
                plain_wooden_trapdoor_sound(toggle_single(open).unwrap()),
                Some("minecraft:block.wooden_trapdoor.close")
            );
        }
        for name in ["lever", "iron_trapdoor", "copper_trapdoor"] {
            assert_eq!(
                plain_wooden_trapdoor_sound(BlockState::default_of(name).unwrap()),
                None
            );
        }
        assert_eq!(plain_wooden_trapdoor_sound(BlockState(u16::MAX)), None);
    }

    const HOPPER_BASIC: HopperPowerSources = HopperPowerSources {
        observers: false,
        ordinary_plates: false,
        weighted_plates: false,
        torches: false,
        repeaters: false,
    };
    const HOPPER_PLATE: HopperPowerSources = HopperPowerSources {
        ordinary_plates: true,
        ..HOPPER_BASIC
    };
    const HOPPER_TORCH: HopperPowerSources = HopperPowerSources {
        torches: true,
        ..HOPPER_BASIC
    };
    const HOPPER_REPEATER: HopperPowerSources = HopperPowerSources {
        repeaters: true,
        ..HOPPER_BASIC
    };

    #[test]
    fn creative_bucket_round_trips_exact_copper_grates_without_changing_finish() {
        for name in [
            "copper_grate",
            "exposed_copper_grate",
            "weathered_copper_grate",
            "oxidized_copper_grate",
            "waxed_copper_grate",
            "waxed_exposed_copper_grate",
            "waxed_weathered_copper_grate",
            "waxed_oxidized_copper_grate",
        ] {
            let dry = BlockState::parse(&format!("{name}[waterlogged=false]")).unwrap();
            let wet = BlockState::parse(&format!("{name}[waterlogged=true]")).unwrap();
            assert_eq!(bucket_waterlog_copper_grate(dry), Some(wet));
            assert_eq!(bucket_waterlog_copper_grate(wet), None);
            assert_eq!(bucket_drain_copper_grate(wet), Some(dry));
            assert_eq!(bucket_drain_copper_grate(dry), None);
        }
        let other = BlockState::parse("oak_slab[type=bottom,waterlogged=false]").unwrap();
        assert_eq!(bucket_waterlog_copper_grate(other), None);
        assert_eq!(bucket_waterlog_copper_grate(BlockState(u16::MAX)), None);
        assert_eq!(bucket_drain_copper_grate(other), None);
        assert_eq!(bucket_drain_copper_grate(BlockState(u16::MAX)), None);
    }

    #[test]
    fn survival_empty_hands_snuff_candles_but_not_the_lower_cake() {
        use morecore_types::GameMode;
        let ordinary = BlockState::parse("red_candle[candles=2,lit=true,waterlogged=false]").unwrap();
        let cake = BlockState::parse("red_candle_cake[lit=true]").unwrap();
        for mode in [GameMode::Creative, GameMode::Survival] {
            let below = empty_hand_candle_use(mode, true, 0.5).unwrap();
            let above = empty_hand_candle_use(mode, true, 0.75).unwrap();
            assert_eq!(use_candle(ordinary, below), ordinary.with("lit", "false"));
            assert_eq!(use_candle(cake, below), None);
            assert_eq!(use_candle(cake, above), cake.with("lit", "false"));
            assert!(empty_hand_candle_use(mode, false, 0.75).is_none());
        }
        for mode in [GameMode::Spectator, GameMode::Adventure] {
            assert!(empty_hand_candle_use(mode, true, 0.75).is_none());
        }
    }

    #[test]
    fn fence_gate_known_comparator_power_changes_only_on_edges() {
        let block = |name| BlockState::parse(name).unwrap();
        let shut = block("spruce_fence_gate[facing=east,in_wall=true,open=false,powered=false]");
        let open = shut
            .with("open", "true")
            .unwrap()
            .with("powered", "true")
            .unwrap();
        let manual = open.with("open", "false").unwrap();
        let air = [Some(BlockState::AIR); 6];
        let powered = [Some(block("redstone_block")); 6];
        assert_eq!(
            direct_fence_gate_power(shut, air, false, false, false, Some(true)),
            Some(open)
        );
        assert_eq!(
            direct_fence_gate_power(manual, air, false, false, false, Some(true)),
            None
        );
        assert_eq!(
            direct_fence_gate_power(open, air, false, false, false, None),
            None
        );
        assert_eq!(
            direct_fence_gate_power(manual, air, false, false, false, Some(false)),
            Some(shut)
        );
        assert_eq!(
            direct_fence_gate_power(shut, powered, false, false, false, None),
            Some(open)
        );
        assert_eq!(
            direct_fence_gate_power(open, powered, false, false, false, Some(false)),
            None
        );
    }

    #[test]
    fn fence_gate_torch_output_obeys_mount_and_preserves_manual_choice() {
        let block = |name| BlockState::parse(name).unwrap();
        let shut = block("oak_fence_gate[facing=north,in_wall=true,open=false,powered=false]");
        let open = shut
            .with("open", "true")
            .unwrap()
            .with("powered", "true")
            .unwrap();
        let manual = open.with("open", "false").unwrap();
        let mut neighbors = [Some(BlockState::AIR); 6];
        let east = Direction::ALL
            .into_iter()
            .position(|dir| dir == Direction::East)
            .unwrap();
        for (torch, emits) in [
            ("redstone_torch[lit=true]", true),
            ("redstone_torch[lit=false]", false),
            ("redstone_wall_torch[facing=east,lit=true]", false),
            ("redstone_wall_torch[facing=west,lit=true]", true),
            ("torch", false),
        ] {
            neighbors[east] = Some(block(torch));
            assert_eq!(
                direct_fence_gate_power(shut, neighbors, false, false, false, Some(false)),
                None
            );
            assert_eq!(
                direct_fence_gate_power(shut, neighbors, false, false, true, Some(false)),
                emits.then_some(open)
            );
            assert_eq!(
                direct_fence_gate_power(manual, neighbors, false, false, true, Some(false)),
                if emits { None } else { Some(shut) }
            );
        }
        neighbors[east] = None;
        assert_eq!(
            direct_fence_gate_power(open, neighbors, false, false, true, Some(false)),
            None
        );
    }

    #[test]
    fn exact_admitted_observer_drives_gate_edges_without_overwriting_manual_state() {
        let parse = |s| BlockState::parse(s).unwrap();
        let shut = parse("oak_fence_gate[facing=north,in_wall=true,open=false,powered=false]");
        let open = shut
            .with("open", "true")
            .unwrap()
            .with("powered", "true")
            .unwrap();
        let manual = open.with("open", "false").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let east = Direction::East.id() as usize;
        let aimed = parse("observer[facing=east,powered=true]");
        cells[east] = Some(aimed);
        assert_eq!(
            direct_fence_gate_power(shut, cells, false, false, false, Some(false)),
            None
        );
        assert_eq!(
            direct_fence_gate_power(shut, cells, false, true, false, Some(false)),
            Some(open)
        );
        assert_eq!(
            direct_fence_gate_power(manual, cells, false, true, false, Some(false)),
            None
        );
        cells[east] = aimed.with("facing", "north");
        assert_eq!(
            direct_fence_gate_power(shut, cells, false, true, false, Some(false)),
            None
        );
        cells[east] = aimed.with("powered", "false");
        assert_eq!(
            direct_fence_gate_power(open, cells, false, true, false, Some(false)),
            Some(shut)
        );
    }

    #[test]
    fn exact_admitted_observer_locks_only_its_rear_hopper() {
        let parse = |s| BlockState::parse(s).unwrap();
        let ready = parse("hopper[facing=north,enabled=true]");
        let locked = ready.with("enabled", "false").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let east = Direction::East.id() as usize;
        let sources = HopperPowerSources {
            observers: true,
            ..HOPPER_BASIC
        };
        let aimed = parse("observer[facing=east,powered=true]");
        cells[east] = Some(aimed);
        assert_eq!(direct_hopper_lock(ready, cells, HOPPER_BASIC, Some(false)), None);
        assert_eq!(
            direct_hopper_lock(ready, cells, sources, Some(false)),
            Some(locked)
        );
        assert_eq!(direct_hopper_lock(locked, cells, sources, Some(false)), None);
        cells[east] = aimed.with("facing", "north");
        assert_eq!(direct_hopper_lock(ready, cells, sources, Some(false)), None);
        cells[east] = aimed.with("powered", "false");
        assert_eq!(
            direct_hopper_lock(locked, cells, sources, Some(false)),
            Some(ready)
        );
        assert_eq!(direct_hopper_lock(locked, cells, sources, None), None);
    }

    #[test]
    fn exact_weighted_plate_locks_hopper_until_zero_without_reorienting() {
        let parse = |s| BlockState::parse(s).unwrap();
        let ready = parse("hopper[facing=west,enabled=true]");
        let locked = ready.with("enabled", "false").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let west = Direction::West.id() as usize;
        let north = Direction::North.id() as usize;
        let weighted = HopperPowerSources {
            weighted_plates: true,
            ..HOPPER_PLATE
        };
        for plate in ["light_weighted_pressure_plate", "heavy_weighted_pressure_plate"] {
            cells[west] = parse(plate).with("power", "1");
            assert_eq!(direct_hopper_lock(ready, cells, HOPPER_PLATE, Some(false)), None);
            assert_eq!(
                direct_hopper_lock(ready, cells, weighted, Some(false)),
                Some(locked)
            );
            cells[west] = parse(plate).with("power", "15");
            assert_eq!(direct_hopper_lock(locked, cells, weighted, Some(false)), None);
            cells[west] = parse(plate).with("power", "0");
            cells[north] = Some(parse("redstone_block"));
            assert_eq!(direct_hopper_lock(locked, cells, weighted, Some(false)), None);
            cells[north] = Some(BlockState::AIR);
            assert_eq!(
                direct_hopper_lock(locked, cells, weighted, Some(false)),
                Some(ready)
            );
        }
    }

    const BULB_BASIC: BulbPowerSources = BulbPowerSources {
        repeaters: false,
        ordinary_plates: false,
        weighted_plates: false,
        torches: false,
        observers: false,
        comparator: Some(false),
    };
    const BULB_REPEATER: BulbPowerSources = BulbPowerSources {
        repeaters: true,
        ..BULB_BASIC
    };
    const BULB_PLATE: BulbPowerSources = BulbPowerSources {
        ordinary_plates: true,
        ..BULB_BASIC
    };
    const BULB_WEIGHTED: BulbPowerSources = BulbPowerSources {
        weighted_plates: true,
        ..BULB_PLATE
    };

    #[test]
    fn exact_observer_output_drives_copper_bulb_only_on_rear_pulse_edges() {
        let parse = |s| BlockState::parse(s).unwrap();
        let dark = parse("copper_bulb[powered=false,lit=false]");
        let latched_on = dark.with("powered", "true").unwrap().with("lit", "true").unwrap();
        let light = latched_on.with("powered", "false").unwrap();
        let observer_only = BulbPowerSources {
            observers: true,
            ..BULB_BASIC
        };
        let mut cells = [Some(BlockState::AIR); 6];
        let north = Direction::North.id() as usize;
        cells[north] = Some(parse("observer[facing=north,powered=true]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, BULB_BASIC), None);
        assert_eq!(
            direct_copper_bulb_power(dark, cells, observer_only),
            Some(latched_on)
        );
        assert_eq!(direct_copper_bulb_power(latched_on, cells, observer_only), None);
        cells[north] = Some(parse("observer[facing=north,powered=false]"));
        assert_eq!(
            direct_copper_bulb_power(latched_on, cells, observer_only),
            Some(light)
        );
        cells[north] = Some(parse("observer[facing=east,powered=true]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, observer_only), None);
        cells[north] = Some(parse("observer[facing=south,powered=true]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, observer_only), None);
    }

    #[test]
    fn sampled_comparator_bulb_power_preserves_edges_when_analog_is_unknown() {
        let parse = |s| BlockState::parse(s).unwrap();
        let dark = parse("copper_bulb[powered=false,lit=false]");
        let latched_on = dark.with("powered", "true").unwrap().with("lit", "true").unwrap();
        let idle_on = latched_on.with("powered", "false").unwrap();
        let supplied = BulbPowerSources {
            comparator: Some(true),
            ..BULB_BASIC
        };
        let unknown = BulbPowerSources {
            comparator: None,
            ..BULB_BASIC
        };
        let mut cells = [Some(BlockState::AIR); 6];
        assert_eq!(direct_copper_bulb_power(dark, cells, supplied), Some(latched_on));
        assert_eq!(direct_copper_bulb_power(latched_on, cells, supplied), None);
        assert_eq!(direct_copper_bulb_power(latched_on, cells, unknown), None);
        assert_eq!(
            direct_copper_bulb_power(latched_on, cells, BULB_BASIC),
            Some(idle_on)
        );
        cells[Direction::North.id() as usize] = Some(parse("redstone_block"));
        assert_eq!(direct_copper_bulb_power(dark, cells, unknown), Some(latched_on));
    }

    #[test]
    fn directed_torch_output_can_toggle_bulb_but_not_its_backing() {
        let parse = |s| BlockState::parse(s).unwrap();
        let dark = parse("waxed_oxidized_copper_bulb[powered=false,lit=false]");
        let latched_on = dark.with("powered", "true").unwrap().with("lit", "true").unwrap();
        let idle_on = latched_on.with("powered", "false").unwrap();
        let torch_only = BulbPowerSources {
            torches: true,
            ..BULB_BASIC
        };
        let mut cells = [Some(BlockState::AIR); 6];
        let west = Direction::West.id() as usize;
        cells[west] = Some(parse("redstone_wall_torch[facing=east,lit=true]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, BULB_BASIC), None);
        assert_eq!(
            direct_copper_bulb_power(dark, cells, torch_only),
            Some(latched_on)
        );
        assert_eq!(direct_copper_bulb_power(latched_on, cells, torch_only), None);
        cells[west] = Some(parse("redstone_wall_torch[facing=east,lit=false]"));
        assert_eq!(
            direct_copper_bulb_power(latched_on, cells, torch_only),
            Some(idle_on)
        );
        cells[west] = Some(parse("redstone_wall_torch[facing=west,lit=true]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, torch_only), None);
        cells[west] = Some(BlockState::AIR);
        cells[Direction::Up.id() as usize] = Some(parse("redstone_torch[lit=true]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, torch_only), None);
    }

    #[test]
    fn exact_powered_rail_inputs_do_not_propagate_or_change_shape() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let mut air = [Some(BlockState::AIR); 6];
        air[Direction::Down.id() as usize] = Some(parse("stone"));
        let mut powered = air;
        powered[Direction::East.id() as usize] = Some(parse("redstone_block"));
        for name in ["powered_rail", "activator_rail"] {
            let off = parse(&format!(
                "{name}[shape=east_west,powered=false,waterlogged=false]"
            ));
            let on = off.with("powered", "true").unwrap();
            assert_eq!(direct_powered_rail(off, powered), Some(on));
            assert_eq!(direct_powered_rail(on, air), Some(off));
            assert_eq!(direct_powered_rail(on, powered), None);
            assert_eq!(
                direct_powered_rail(off.with("waterlogged", "true").unwrap(), powered),
                None
            );
            assert_eq!(
                direct_powered_rail(off.with("shape", "ascending_east").unwrap(), powered),
                None
            );
            let mut uncertain = powered;
            uncertain[Direction::West.id() as usize] = None;
            assert_eq!(direct_powered_rail(off, uncertain), None);
            uncertain[Direction::West.id() as usize] = Some(parse("detector_rail"));
            assert_eq!(direct_powered_rail(off, uncertain), None);
        }
        assert_eq!(direct_powered_rail(parse("detector_rail"), powered), None);
    }

    #[test]
    fn fence_gate_consumes_only_enabled_facing_repeater_edges() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let gate = parse("oak_fence_gate[facing=east,in_wall=true,open=false,powered=false]");
        let powered = gate.with("powered", "true").unwrap();
        let opened = powered.with("open", "true").unwrap();
        let air = [Some(BlockState::AIR); 6];
        let mut sources = air;
        let north = Direction::North.id() as usize;
        sources[north] = Some(parse("repeater[facing=north,powered=true]"));
        assert_eq!(
            direct_fence_gate_power(gate, sources, false, false, false, Some(false)),
            None
        );
        assert_eq!(
            direct_fence_gate_power(gate, sources, true, false, false, Some(false)),
            Some(opened)
        );
        assert_eq!(
            direct_fence_gate_power(powered, sources, true, false, false, Some(false)),
            None
        );
        sources[north] = Some(parse("repeater[facing=west,powered=true]"));
        assert_eq!(
            direct_fence_gate_power(gate, sources, true, false, false, Some(false)),
            None
        );
        sources[north] = Some(parse("repeater[facing=north,powered=false]"));
        assert_eq!(
            direct_fence_gate_power(opened, sources, true, false, false, Some(false)),
            Some(gate)
        );
        sources[Direction::West.id() as usize] = None;
        assert_eq!(
            direct_fence_gate_power(opened, sources, true, false, false, Some(false)),
            None
        );
    }

    #[test]
    fn weighted_plate_strength_does_not_retrigger_powered_copper_bulb() {
        let parse = |s| BlockState::parse(s).unwrap();
        let dark = parse("waxed_oxidized_copper_bulb[powered=false,lit=false]");
        let latched_on = dark.with("powered", "true").unwrap().with("lit", "true").unwrap();
        let idle_on = latched_on.with("powered", "false").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let west = Direction::West.id() as usize;
        for plate in ["light_weighted_pressure_plate", "heavy_weighted_pressure_plate"] {
            cells[west] = parse(plate).with("power", "1");
            assert_eq!(direct_copper_bulb_power(dark, cells, BULB_PLATE), None);
            assert_eq!(
                direct_copper_bulb_power(dark, cells, BULB_WEIGHTED),
                Some(latched_on)
            );
            for level in ["2", "15"] {
                cells[west] = parse(plate).with("power", level);
                assert_eq!(direct_copper_bulb_power(latched_on, cells, BULB_WEIGHTED), None);
            }
            cells[west] = parse(plate).with("power", "0");
            assert_eq!(
                direct_copper_bulb_power(latched_on, cells, BULB_WEIGHTED),
                Some(idle_on)
            );
        }
    }

    #[test]
    fn ordinary_plate_toggles_exact_copper_bulb_only_on_active_edges_with_opt_in() {
        let parse = |s| BlockState::parse(s).unwrap();
        let dark = parse("waxed_oxidized_copper_bulb[powered=false,lit=false]");
        let latched_on = dark.with("powered", "true").unwrap().with("lit", "true").unwrap();
        let idle_on = latched_on.with("powered", "false").unwrap();
        let latched_off = dark.with("powered", "true").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let west = Direction::West.id() as usize;
        for plate in [
            "stone_pressure_plate",
            "polished_blackstone_pressure_plate",
            "oak_pressure_plate",
        ] {
            cells[west] = parse(plate).with("powered", "true");
            assert_eq!(direct_copper_bulb_power(dark, cells, BULB_BASIC), None);
            assert_eq!(
                direct_copper_bulb_power(dark, cells, BULB_PLATE),
                Some(latched_on)
            );
            assert_eq!(direct_copper_bulb_power(latched_on, cells, BULB_PLATE), None);
            assert_eq!(
                direct_copper_bulb_power(idle_on, cells, BULB_PLATE),
                Some(latched_off)
            );
            cells[west] = Some(parse(plate));
            assert_eq!(
                direct_copper_bulb_power(latched_on, cells, BULB_PLATE),
                Some(idle_on)
            );
        }
        cells[west] = Some(parse("light_weighted_pressure_plate[power=1]"));
        assert_eq!(direct_copper_bulb_power(dark, cells, BULB_PLATE), None);
    }

    #[test]
    fn exact_timed_buttons_power_only_isolated_dry_flat_special_rails() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let down = Direction::Down.id() as usize;
        let side = Direction::East.id() as usize;
        let other = Direction::West.id() as usize;
        for kind in ["powered_rail", "activator_rail"] {
            let ready = parse(&format!(
                "{kind}[shape=east_west,powered=false,waterlogged=false]"
            ));
            let on = ready.with("powered", "true").unwrap();
            for name in ["stone_button", "oak_button", "pale_oak_button"] {
                let button = parse(name);
                let mut adjacent = [Some(BlockState::AIR); 6];
                adjacent[down] = Some(parse("stone"));
                adjacent[side] = button.with("powered", "true");
                assert_eq!(direct_powered_rail(ready, adjacent), Some(on));
                assert_eq!(direct_powered_rail(on, adjacent), None);
                assert_eq!(
                    direct_powered_rail(ready.with("waterlogged", "true").unwrap(), adjacent),
                    None
                );
                assert_eq!(
                    direct_powered_rail(ready.with("shape", "ascending_east").unwrap(), adjacent),
                    None
                );
                adjacent[other] = Some(ready);
                assert_eq!(direct_powered_rail(ready, adjacent), None);
                adjacent[other] = Some(parse("redstone_block"));
                adjacent[side] = Some(button);
                assert_eq!(direct_powered_rail(on, adjacent), None);
                adjacent[other] = Some(BlockState::AIR);
                assert_eq!(direct_powered_rail(on, adjacent), Some(ready));
            }
        }
    }

    #[test]
    fn hopper_never_guesses_an_unsampled_comparator_level() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let unlocked = parse("hopper[facing=down,enabled=true]");
        let locked = unlocked.with("enabled", "false").unwrap();
        let mut neighbors = [Some(BlockState::AIR); 6];
        neighbors[0] = Some(parse("comparator[powered=true]"));
        assert_eq!(
            direct_hopper_lock(unlocked, neighbors, HOPPER_BASIC, Some(false)),
            None
        );
        assert_eq!(
            direct_hopper_lock(unlocked, neighbors, HOPPER_BASIC, Some(true)),
            Some(locked)
        );
        assert_eq!(
            direct_hopper_lock(locked, neighbors, HOPPER_BASIC, Some(false)),
            Some(unlocked)
        );
        for state in [unlocked, locked] {
            assert_eq!(direct_hopper_lock(state, neighbors, HOPPER_BASIC, None), None);
        }
        neighbors[1] = Some(parse("redstone_block"));
        assert_eq!(
            direct_hopper_lock(unlocked, neighbors, HOPPER_BASIC, None),
            Some(locked)
        );
        neighbors[2] = None;
        assert_eq!(
            direct_hopper_lock(unlocked, neighbors, HOPPER_BASIC, Some(true)),
            None
        );
    }

    #[test]
    fn hopper_follows_only_a_powered_repeater_aimed_into_it() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let ready = parse("hopper[facing=down,enabled=true]");
        let locked = ready.with("enabled", "false").unwrap();
        for side in Direction::ALL {
            for facing in [
                Direction::North,
                Direction::East,
                Direction::South,
                Direction::West,
            ] {
                let repeated = parse(&format!("repeater[facing={},powered=true]", facing.name()));
                let idx = side.id() as usize;
                let mut adjacent = [Some(BlockState::AIR); 6];
                adjacent[idx] = Some(repeated);
                assert_eq!(
                    direct_hopper_lock(ready, adjacent, HOPPER_REPEATER, Some(false)),
                    (side == facing).then_some(locked)
                );
                assert_eq!(
                    direct_hopper_lock(ready, adjacent, HOPPER_BASIC, Some(false)),
                    None
                );
                adjacent[idx] = repeated.with("powered", "false");
                assert_eq!(
                    direct_hopper_lock(locked, adjacent, HOPPER_REPEATER, Some(false)),
                    Some(ready)
                );
                adjacent[(idx + 1) % 6] = Some(parse("redstone_block"));
                assert_eq!(
                    direct_hopper_lock(locked, adjacent, HOPPER_REPEATER, Some(false)),
                    None
                );
            }
        }
        let side = Some(parse("comparator[facing=east,powered=true]"));
        assert_eq!(
            direct_hopper_lock(ready, [side; 6], HOPPER_REPEATER, Some(false)),
            None
        );
    }

    #[test]
    fn hopper_torch_lock_respects_output_away_from_exact_backing() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let ready = parse("hopper[facing=north,enabled=true]");
        let locked = ready.with("enabled", "false").unwrap();
        for (lit, blocked_side) in [
            (parse("redstone_torch[lit=true]"), Direction::Up),
            (
                parse("redstone_wall_torch[facing=east,lit=true]"),
                Direction::East,
            ),
        ] {
            for side in Direction::ALL {
                let mut adjacent = [Some(BlockState::AIR); 6];
                adjacent[side.id() as usize] = Some(lit);
                assert_eq!(
                    direct_hopper_lock(ready, adjacent, HOPPER_TORCH, Some(false)),
                    (side != blocked_side).then_some(locked)
                );
                assert_eq!(
                    direct_hopper_lock(ready, adjacent, HOPPER_BASIC, Some(false)),
                    None
                );
                adjacent[side.id() as usize] = lit.with("lit", "false");
                assert_eq!(
                    direct_hopper_lock(locked, adjacent, HOPPER_TORCH, Some(false)),
                    Some(ready)
                );
                adjacent[(side.id() as usize + 1) % 6] = Some(parse("redstone_block"));
                assert_eq!(
                    direct_hopper_lock(locked, adjacent, HOPPER_TORCH, Some(false)),
                    None
                );
            }
        }
        let no_source = [Some(parse("soul_torch")); 6];
        assert_eq!(
            direct_hopper_lock(ready, no_source, HOPPER_TORCH, Some(false)),
            None
        );
    }

    #[test]
    fn hopper_reads_only_admitted_adjacent_boolean_plate_power() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let unlocked = parse("hopper[facing=west,enabled=true]");
        let locked = unlocked.with("enabled", "false").unwrap();
        for index in 0..6 {
            let mut cells = [Some(BlockState::AIR); 6];
            cells[index] = Some(parse("oak_pressure_plate[powered=true]"));
            assert_eq!(
                direct_hopper_lock(unlocked, cells, HOPPER_BASIC, Some(false)),
                None
            );
            assert_eq!(
                direct_hopper_lock(unlocked, cells, HOPPER_PLATE, Some(false)),
                Some(locked)
            );
            assert_eq!(direct_hopper_lock(locked, cells, HOPPER_PLATE, Some(false)), None);
            cells[index] = Some(parse("oak_pressure_plate[powered=false]"));
            assert_eq!(
                direct_hopper_lock(locked, cells, HOPPER_PLATE, Some(false)),
                Some(unlocked)
            );
            cells[(index + 1) % 6] = Some(parse("redstone_block"));
            assert_eq!(direct_hopper_lock(locked, cells, HOPPER_PLATE, Some(false)), None);
            cells[(index + 1) % 6] = None;
            assert_eq!(direct_hopper_lock(locked, cells, HOPPER_PLATE, Some(false)), None);
            cells[(index + 1) % 6] = Some(BlockState::AIR);
            cells[index] = Some(parse("light_weighted_pressure_plate[power=15]"));
            assert_eq!(
                direct_hopper_lock(unlocked, cells, HOPPER_PLATE, Some(false)),
                None
            );
        }
    }

    #[test]
    fn hopper_lock_inverts_known_power_without_reorienting() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let ready = parse("hopper[facing=west,enabled=true]");
        let locked = parse("hopper[facing=west,enabled=false]");
        let air = [Some(BlockState::AIR); 6];
        let redstone = Some(parse("redstone_block"));
        let mut inputs = air;
        inputs[Direction::North.id() as usize] = redstone;
        inputs[Direction::Down.id() as usize] = redstone;
        assert_eq!(
            direct_hopper_lock(ready, inputs, HOPPER_BASIC, Some(false)),
            Some(locked)
        );
        assert_eq!(
            direct_hopper_lock(locked, inputs, HOPPER_BASIC, Some(false)),
            None
        );
        inputs[Direction::North.id() as usize] = Some(BlockState::AIR);
        assert_eq!(
            direct_hopper_lock(locked, inputs, HOPPER_BASIC, Some(false)),
            None
        );
        assert_eq!(
            direct_hopper_lock(locked, air, HOPPER_BASIC, Some(false)),
            Some(ready)
        );
        assert_eq!(direct_hopper_lock(ready, air, HOPPER_BASIC, Some(false)), None);
        inputs[Direction::Down.id() as usize] = None;
        assert_eq!(
            direct_hopper_lock(locked, inputs, HOPPER_BASIC, Some(false)),
            None
        );
        inputs[Direction::Down.id() as usize] = Some(parse("lever[powered=true]"));
        assert_eq!(
            direct_hopper_lock(ready, inputs, HOPPER_BASIC, Some(false)),
            Some(locked)
        );
        assert_eq!(
            direct_hopper_lock(parse("dropper"), inputs, HOPPER_BASIC, Some(false)),
            None
        );
    }

    #[test]
    fn hopper_lock_accepts_levers_and_pressed_buttons_only_in_known_neighborhood() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let ready = parse("hopper[facing=west,enabled=true]");
        let locked = ready.with("enabled", "false").unwrap();
        for face in Direction::ALL {
            let at = face.id() as usize;
            let mut cells = [Some(BlockState::AIR); 6];
            cells[at] = Some(parse("lever[face=floor,powered=true]"));
            assert_eq!(
                direct_hopper_lock(ready, cells, HOPPER_BASIC, Some(false)),
                Some(locked)
            );
            assert_eq!(direct_hopper_lock(locked, cells, HOPPER_BASIC, Some(false)), None);
            cells[at] = cells[at].unwrap().with("powered", "false");
            assert_eq!(
                direct_hopper_lock(locked, cells, HOPPER_BASIC, Some(false)),
                Some(ready)
            );
            for name in ["stone_button", "spruce_button", "cherry_button"] {
                cells[at] = Some(parse(&format!("{name}[powered=true]")));
                assert_eq!(
                    direct_hopper_lock(ready, cells, HOPPER_BASIC, Some(false)),
                    Some(locked)
                );
                cells[at] = cells[at].unwrap().with("powered", "false");
                assert_eq!(
                    direct_hopper_lock(locked, cells, HOPPER_BASIC, Some(false)),
                    Some(ready)
                );
            }
            cells[at] = Some(parse("tripwire_hook[powered=true]"));
            assert_eq!(direct_hopper_lock(ready, cells, HOPPER_BASIC, Some(false)), None);
            assert_eq!(
                direct_hopper_lock(locked, cells, HOPPER_BASIC, Some(false)),
                Some(ready)
            );
            cells[at] = None;
            assert_eq!(direct_hopper_lock(locked, cells, HOPPER_BASIC, Some(false)), None);
        }
        let mut unknown = [None; 6];
        unknown[0] = Some(parse("lever[powered=true]"));
        assert_eq!(
            direct_hopper_lock(ready, unknown, HOPPER_BASIC, Some(false)),
            None
        );
    }

    #[test]
    fn waxing_and_scraping_preserve_geometry_and_change_only_one_stage() {
        use CopperUse::{Scrape, Wax};
        let block = |name| BlockState::parse(name).unwrap();
        for (oxidized, waxed, weathered) in [
            ("oxidized_copper", "waxed_oxidized_copper", "weathered_copper"),
            (
                "oxidized_chiseled_copper",
                "waxed_oxidized_chiseled_copper",
                "weathered_chiseled_copper",
            ),
            (
                "oxidized_copper_grate[waterlogged=true]",
                "waxed_oxidized_copper_grate[waterlogged=true]",
                "weathered_copper_grate[waterlogged=true]",
            ),
            (
                "oxidized_cut_copper_slab[type=top,waterlogged=true]",
                "waxed_oxidized_cut_copper_slab[type=top,waterlogged=true]",
                "weathered_cut_copper_slab[type=top,waterlogged=true]",
            ),
            (
                "oxidized_cut_copper_stairs[facing=west,half=top,shape=outer_right,waterlogged=true]",
                "waxed_oxidized_cut_copper_stairs[facing=west,half=top,shape=outer_right,waterlogged=true]",
                "weathered_cut_copper_stairs[facing=west,half=top,shape=outer_right,waterlogged=true]",
            ),
        ] {
            let (oxidized, waxed, weathered) = (block(oxidized), block(waxed), block(weathered));
            assert_eq!(use_copper(oxidized, Wax), Some(waxed));
            assert_eq!(use_copper(waxed, Wax), None);
            assert_eq!(use_copper(waxed, Scrape), Some(oxidized));
            assert_eq!(use_copper(oxidized, Scrape), Some(weathered));
        }
        let fresh = block("copper_block");
        assert_eq!(use_copper(fresh, Scrape), None);
        assert_eq!(use_copper(block("exposed_copper"), Scrape), Some(fresh));
        for unsupported in [
            block("raw_copper_block"),
            block("copper_door"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(use_copper(unsupported, Wax), None);
            assert_eq!(use_copper(unsupported, Scrape), None);
        }
    }

    #[test]
    fn copper_trapdoor_finish_changes_keep_live_mount_water_and_open_power_bits() {
        use CopperUse::{Scrape, Wax};
        let block = |s: &str| BlockState::parse(s).unwrap();
        for wet in [false, true] {
            for open in [false, true] {
                for powered in [false, true] {
                    let props =
                        format!("[facing=west,half=top,open={open},powered={powered},waterlogged={wet}]");
                    let oxidized = block(&format!("oxidized_copper_trapdoor{props}"));
                    let waxed = block(&format!("waxed_oxidized_copper_trapdoor{props}"));
                    let weathered = block(&format!("weathered_copper_trapdoor{props}"));
                    assert_eq!(use_copper(oxidized, Wax), Some(waxed));
                    assert_eq!(use_copper(waxed, Wax), None);
                    assert_eq!(use_copper(waxed, Scrape), Some(oxidized));
                    assert_eq!(use_copper(oxidized, Scrape), Some(weathered));
                }
            }
        }
        assert_eq!(use_copper(block("iron_trapdoor"), Wax), None);
        assert_eq!(use_copper(block("copper_trapdoor"), Scrape), None);
    }

    #[test]
    fn carve_uses_side_face_or_the_opposite_of_horizontal_look() {
        let pumpkin = BlockState::default_of("pumpkin").unwrap();
        for face in Direction::ALL {
            let carved = carve_plain_pumpkin(pumpkin, face, Direction::West).unwrap();
            let expected = if face.is_horizontal() {
                face
            } else {
                Direction::East
            };
            assert_eq!(carved.get("facing"), Some(expected.name()));
            assert_eq!(carve_plain_pumpkin(carved, face, Direction::West), None);
        }
        assert_eq!(carve_plain_pumpkin(pumpkin, Direction::Up, Direction::Down), None);
    }

    #[test]
    fn strip_preserves_each_pillar_axis_and_excludes_noncanonical_targets() {
        for name in [
            "oak_log",
            "mangrove_wood",
            "warped_stem",
            "crimson_hyphae",
            "bamboo_block",
        ] {
            for axis in ["x", "y", "z"] {
                let base = BlockState::from_properties(name, [("axis", axis)]).unwrap();
                let stripped = strip_pillar(base).unwrap();
                assert_eq!(stripped.block().name, format!("stripped_{name}"));
                assert_eq!(stripped.get("axis"), Some(axis));
                assert_eq!(strip_pillar(stripped), None);
            }
        }
        assert_eq!(strip_pillar(BlockState::default_of("oak_planks").unwrap()), None);
        assert_eq!(
            strip_pillar(BlockState::default_of("quartz_pillar").unwrap()),
            None
        );
    }

    #[test]
    fn wet_placement_only_changes_flame_from_a_known_free_water_source() {
        let water = BlockState::parse("water[level=0]").unwrap();
        let flowing = BlockState::parse("water[level=3]").unwrap();
        let slab = BlockState::parse("oak_slab[type=bottom,waterlogged=true]").unwrap();
        for name in ["campfire", "soul_campfire"] {
            let wet = BlockState::parse(&format!(
                "{name}[facing=east,lit=true,signal_fire=true,waterlogged=true]"
            ))
            .unwrap();
            let dry = wet.with("waterlogged", "false").unwrap();
            let cold = wet.with("lit", "false");
            assert_eq!(extinguish_placed_source_campfire(wet, Some(water)), cold);
            for backing in [None, Some(flowing), Some(slab), Some(BlockState(u16::MAX))] {
                assert_eq!(extinguish_placed_source_campfire(wet, backing), None);
            }
            assert_eq!(extinguish_placed_source_campfire(dry, Some(water)), None);
            assert_eq!(
                extinguish_placed_source_campfire(cold.unwrap(), Some(water)),
                None
            );
        }
    }

    #[test]
    fn bucket_waterlogs_and_extinguishes_both_exact_campfires() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for name in ["campfire", "soul_campfire"] {
            for lit in [false, true] {
                for signal in [false, true] {
                    let dry = parse(&format!(
                        "{name}[facing=west,lit={lit},signal_fire={signal},waterlogged=false]"
                    ));
                    let wet = parse(&format!(
                        "{name}[facing=west,lit=false,signal_fire={signal},waterlogged=true]"
                    ));
                    assert_eq!(bucket_waterlog_campfire(dry), Some(wet));
                    assert_eq!(bucket_waterlog_campfire(wet), None);
                    assert_eq!(toggle_campfire(wet, true), None);
                }
            }
        }
        for state in [
            parse("stone"),
            parse("stone_slab"),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert_eq!(bucket_waterlog_campfire(state), None);
        }
    }

    #[test]
    fn campfire_tool_toggles_only_the_flame_and_refuses_water() {
        for name in ["campfire", "soul_campfire"] {
            let lit = BlockState::from_properties(
                name,
                [
                    ("facing", "south"),
                    ("signal_fire", "true"),
                    ("waterlogged", "false"),
                    ("lit", "true"),
                ],
            )
            .unwrap();
            let cold = toggle_campfire(lit, false).unwrap();
            assert_eq!(cold, lit.with("lit", "false").unwrap());
            assert_eq!(toggle_campfire(cold, false), None);
            assert_eq!(toggle_campfire(lit, true), None);
            assert_eq!(toggle_campfire(cold, true), Some(lit));
            assert_eq!(
                toggle_campfire(cold.with("waterlogged", "true").unwrap(), true),
                None
            );
        }
        assert_eq!(toggle_campfire(BlockState::AIR, true), None);
    }

    #[test]
    fn shovel_flattens_only_exposed_dirt_family_and_not_the_bottom_face() {
        let path = BlockState::default_of("dirt_path");
        for name in [
            "grass_block",
            "dirt",
            "podzol",
            "coarse_dirt",
            "mycelium",
            "rooted_dirt",
        ] {
            let dirt = BlockState::default_of(name).unwrap();
            assert_eq!(flatten_dirt_path(dirt, BlockState::AIR, Direction::Up), path);
            assert_eq!(flatten_dirt_path(dirt, BlockState::AIR, Direction::North), path);
            assert_eq!(flatten_dirt_path(dirt, BlockState::AIR, Direction::Down), None);
            let above = BlockState::default_of("glass").unwrap();
            assert_eq!(flatten_dirt_path(dirt, above, Direction::Up), None);
        }
        let stone = BlockState::default_of("stone").unwrap();
        assert_eq!(flatten_dirt_path(stone, BlockState::AIR, Direction::Up), None);
        assert_eq!(
            flatten_dirt_path(path.unwrap(), BlockState::AIR, Direction::Up),
            None
        );
    }

    #[test]
    fn contained_buckets_respect_volume_fluid_identity_and_modern_lava_support() {
        let block = |name| BlockState::parse(name).unwrap();
        let empty = block("cauldron");
        let lava = block("lava_cauldron");
        let water = block("water_cauldron[level=3]");
        assert_eq!(fill_lava_cauldron(empty), Some(lava));
        assert_eq!(fill_lava_cauldron(lava), Some(lava));
        assert_eq!(fill_lava_cauldron(water), None);
        assert_eq!(fill_water_cauldron(lava), None);
        for modern in [false, true] {
            assert_eq!(bucket_cauldron(water, modern), Some(empty));
            assert_eq!(bucket_cauldron(lava, modern), modern.then_some(empty));
            for name in [
                "cauldron",
                "water_cauldron[level=1]",
                "water_cauldron[level=2]",
                "powder_snow_cauldron",
            ] {
                assert_eq!(bucket_cauldron(block(name), modern), None);
            }
        }
        assert_eq!(fill_lava_cauldron(BlockState(u16::MAX)), None);
    }

    #[test]
    fn survival_powder_snow_cauldron_refills_partial_and_only_drains_full() {
        let block = |name| BlockState::parse(name).unwrap();
        let empty = block("cauldron");
        let full = block("powder_snow_cauldron[level=3]");
        for src in [
            empty,
            block("powder_snow_cauldron[level=1]"),
            block("powder_snow_cauldron[level=2]"),
        ] {
            assert_eq!(fill_survival_powder_snow_cauldron(src), Some(full));
            assert_eq!(bucket_cauldron(src, true), None);
        }
        assert_eq!(bucket_cauldron(full, true), Some(empty));
        assert_eq!(bucket_cauldron(full, false), None);
        for src in [
            full,
            block("lava_cauldron"),
            block("water_cauldron[level=1]"),
            BlockState::AIR,
        ] {
            assert_eq!(fill_survival_powder_snow_cauldron(src), None);
        }
    }

    #[test]
    fn survival_lava_refill_requires_the_exact_empty_cauldron() {
        let block = |name| BlockState::parse(name).unwrap();
        assert_eq!(
            fill_survival_lava_cauldron(block("cauldron")),
            Some(block("lava_cauldron"))
        );
        for name in [
            "lava_cauldron",
            "water_cauldron[level=1]",
            "water_cauldron[level=3]",
            "powder_snow_cauldron[level=1]",
            "stone",
        ] {
            assert_eq!(fill_survival_lava_cauldron(block(name)), None);
        }
        assert_eq!(fill_survival_lava_cauldron(BlockState(u16::MAX)), None);
    }

    #[test]
    fn powder_snow_bucket_fills_matching_cauldron_and_drains_only_full_modern_state() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let empty = block("cauldron");
        let full = block("powder_snow_cauldron[level=3]");
        assert_eq!(fill_powder_snow_cauldron(empty), Some(full));
        for n in 1..=3 {
            let state = block(&format!("powder_snow_cauldron[level={n}]"));
            assert_eq!(fill_powder_snow_cauldron(state), Some(full));
            assert_eq!(bucket_cauldron(state, true), (n == 3).then_some(empty));
            assert_eq!(bucket_cauldron(state, false), None);
            assert_eq!(bottle_water_cauldron(state), None);
            assert_eq!(fill_water_cauldron(state), None);
        }
        for state in [
            block("water_cauldron[level=1]"),
            block("lava_cauldron"),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert_eq!(fill_powder_snow_cauldron(state), None);
        }
    }

    #[test]
    fn contained_water_bottling_decrements_one_layer_without_touching_other_fluids() {
        let block = |name| BlockState::parse(name).unwrap();
        let mut state = block("water_cauldron[level=3]");
        for name in ["water_cauldron[level=2]", "water_cauldron[level=1]", "cauldron"] {
            state = bottle_water_cauldron(state).unwrap();
            assert_eq!(state, block(name));
        }
        for state in [
            state,
            block("lava_cauldron"),
            block("powder_snow_cauldron"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(bottle_water_cauldron(state), None);
        }
    }

    #[test]
    fn survival_bucket_tops_up_partial_water_but_never_spends_on_full_or_other_fluids() {
        let block = |name| BlockState::parse(name).unwrap();
        let full = block("water_cauldron[level=3]");
        for name in ["cauldron", "water_cauldron[level=1]", "water_cauldron[level=2]"] {
            assert_eq!(fill_survival_water_cauldron(block(name)), Some(full));
        }
        for name in [
            "water_cauldron[level=3]",
            "lava_cauldron",
            "powder_snow_cauldron",
            "air",
        ] {
            assert_eq!(fill_survival_water_cauldron(block(name)), None);
        }
    }

    #[test]
    fn contained_water_refill_accepts_only_empty_or_water_cauldrons() {
        let block = |name| BlockState::parse(name).unwrap();
        let full = block("water_cauldron[level=3]");
        for name in [
            "cauldron",
            "water_cauldron[level=1]",
            "water_cauldron[level=2]",
            "water_cauldron[level=3]",
        ] {
            assert_eq!(fill_water_cauldron(block(name)), Some(full));
        }
        for state in [
            block("lava_cauldron"),
            block("powder_snow_cauldron"),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert_eq!(fill_water_cauldron(state), None);
        }
    }

    #[test]
    fn bucket_fills_one_contained_source_without_changing_pickle_count() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        for count in 1..=4 {
            let dry = read(&format!("sea_pickle[pickles={count},waterlogged=false]"));
            let wet = read(&format!("sea_pickle[pickles={count},waterlogged=true]"));
            assert_eq!(bucket_waterlog_sea_pickle(dry), Some(wet));
            assert_eq!(bucket_waterlog_sea_pickle(wet), None);
        }
        assert_eq!(bucket_waterlog_sea_pickle(read("water[level=0]")), None);
        assert_eq!(bucket_waterlog_sea_pickle(BlockState(u16::MAX)), None);
    }

    #[test]
    fn bucket_waterlogs_and_extinguishes_exact_ordinary_candle_stacks() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        for name in ["candle", "red_candle", "light_blue_candle", "black_candle"] {
            for lit in [false, true] {
                for count in 1..=4 {
                    let dry = block(&format!("{name}[candles={count},lit={lit},waterlogged=false]"));
                    let wet = block(&format!("{name}[candles={count},lit=false,waterlogged=true]"));
                    assert_eq!(bucket_waterlog_candle(dry), Some(wet));
                    assert_eq!(bucket_waterlog_candle(wet), None);
                    assert_eq!(use_candle(wet, CandleUse::Ignite), None);
                }
            }
        }
        for state in [
            block("candle_cake"),
            block("red_candle_cake"),
            block("stone"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(bucket_waterlog_candle(state), None);
        }
    }

    #[test]
    fn candle_fire_writes_only_lit_and_refuses_water_and_low_cake_hits() {
        let block = |name| BlockState::parse(name).unwrap();
        let floor = block("red_candle[candles=3,lit=false,waterlogged=false]");
        let wet = block("red_candle[candles=3,lit=false,waterlogged=true]");
        let cake = block("red_candle_cake[lit=false]");
        let flame = CandleUse::Ignite;
        let low = CandleUse::Extinguish { upper_hit: false };
        let high = CandleUse::Extinguish { upper_hit: true };
        let lit_floor = use_candle(floor, flame).unwrap();
        let lit_cake = use_candle(cake, flame).unwrap();
        assert_eq!(
            lit_floor,
            block("red_candle[candles=3,lit=true,waterlogged=false]")
        );
        assert_eq!(lit_cake, block("red_candle_cake[lit=true]"));
        assert_eq!(use_candle(wet, flame), None);
        assert_eq!(use_candle(lit_floor, flame), None);
        assert_eq!(use_candle(lit_floor, low), Some(floor));
        assert_eq!(use_candle(lit_cake, low), None);
        assert_eq!(use_candle(lit_cake, high), Some(cake));
        assert_eq!(use_candle(cake, high), None);
        assert_eq!(use_candle(block("cake"), flame), None);
        assert_eq!(use_candle(BlockState(u16::MAX), flame), None);
    }

    #[test]
    fn decoration_requires_a_whole_cake_and_matches_the_exact_candle_color() {
        let block = |name| BlockState::parse(name).unwrap();
        assert!(can_decorate_cake(block("cake[bites=0]")));
        assert!(!can_decorate_cake(block("cake[bites=1]")));
        assert!(!can_decorate_cake(block("candle_cake[lit=false]")));
        assert!(!can_decorate_cake(BlockState(u16::MAX)));
        for (candle, cake) in [
            ("candle", "candle_cake[lit=false]"),
            ("red_candle", "red_candle_cake[lit=false]"),
            ("cyan_candle", "cyan_candle_cake[lit=false]"),
        ] {
            assert_eq!(candle_cake_variant(candle), Some(block(cake)));
        }
        assert_eq!(candle_cake_variant("not_a_candle"), None);
        assert_eq!(candle_cake_variant("red_torch"), None);
    }

    #[test]
    fn daylight_detector_click_samples_exact_target_mode_and_ignores_old_power() {
        for inverted in [false, true] {
            for power in 0..=15 {
                let state =
                    BlockState::parse(&format!("daylight_detector[inverted={inverted},power={power}]"))
                        .unwrap();
                for time in [6_000, 30_000, -18_000] {
                    let next = sample_daylight_detector_click(state, time).unwrap();
                    assert_eq!(
                        next.get("inverted"),
                        Some(if inverted { "false" } else { "true" })
                    );
                    assert_eq!(next.get("power"), Some(if inverted { "15" } else { "0" }));
                }
                let midnight = sample_daylight_detector_click(state, 18_000).unwrap();
                assert_eq!(midnight.get("power"), Some(if inverted { "0" } else { "11" }));
            }
        }
        assert!(sample_daylight_detector_click(BlockState::AIR, 6_000).is_none());
    }

    #[test]
    fn plain_cake_has_exactly_seven_slices_and_excludes_candle_cakes() {
        let mut cake = BlockState::default_of("cake").unwrap();
        for bites in ["0", "1", "2", "3", "4", "5", "6"] {
            assert_eq!(cake.get("bites"), Some(bites));
            cake = bite_plain_cake(cake).unwrap();
        }
        assert_eq!(cake, BlockState::AIR);
        assert!(bite_plain_cake(cake).is_none());
        assert!(bite_plain_cake(BlockState::default_of("candle_cake").unwrap()).is_none());
        assert!(bite_plain_cake(BlockState(u16::MAX)).is_none());
    }

    #[test]
    fn copper_bulbs_toggle_only_on_rising_power_and_keep_their_variant() {
        let dry = [Some(BlockState::AIR); 6];
        let unknown = [None; 6];
        let mut active = unknown;
        active[0] = BlockState::default_of("redstone_block");
        for name in [
            "copper_bulb",
            "exposed_copper_bulb",
            "weathered_copper_bulb",
            "oxidized_copper_bulb",
            "waxed_copper_bulb",
            "waxed_exposed_copper_bulb",
            "waxed_weathered_copper_bulb",
            "waxed_oxidized_copper_bulb",
        ] {
            let dark = BlockState::default_of(name).unwrap();
            let latched_on = dark.with("lit", "true").unwrap().with("powered", "true").unwrap();
            let on = latched_on.with("powered", "false").unwrap();
            let latched_off = dark.with("powered", "true").unwrap();
            assert!(is_copper_bulb(dark));
            assert_eq!(
                direct_copper_bulb_power(dark, active, BULB_BASIC),
                Some(latched_on)
            );
            assert_eq!(direct_copper_bulb_power(latched_on, active, BULB_BASIC), None);
            assert_eq!(direct_copper_bulb_power(latched_on, unknown, BULB_BASIC), None);
            assert_eq!(direct_copper_bulb_power(latched_on, dry, BULB_BASIC), Some(on));
            assert_eq!(direct_copper_bulb_power(on, dry, BULB_BASIC), None);
            assert_eq!(
                direct_copper_bulb_power(on, active, BULB_BASIC),
                Some(latched_off)
            );
            assert_eq!(direct_copper_bulb_power(latched_off, dry, BULB_BASIC), Some(dark));
        }
        let lamp = BlockState::default_of("redstone_lamp").unwrap();
        assert_eq!(direct_copper_bulb_power(lamp, active, BULB_BASIC), None);
    }

    #[test]
    fn exact_copper_bulb_wax_and_scrape_preserve_light_memory_and_live_latch() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for lit in [false, true] {
            for powered in [false, true] {
                let properties = format!("[lit={lit},powered={powered}]");
                let bulb = parse(&format!("oxidized_copper_bulb{properties}"));
                let waxed = parse(&format!("waxed_oxidized_copper_bulb{properties}"));
                let weathered = parse(&format!("weathered_copper_bulb{properties}"));
                assert_eq!(use_copper(bulb, CopperUse::Wax), Some(waxed));
                assert_eq!(use_copper(waxed, CopperUse::Wax), None);
                assert_eq!(use_copper(waxed, CopperUse::Scrape), Some(bulb));
                assert_eq!(use_copper(bulb, CopperUse::Scrape), Some(weathered));
            }
        }
        assert_eq!(use_copper(parse("redstone_lamp[lit=true]"), CopperUse::Wax), None);
    }

    #[test]
    fn exact_bucket_fills_lantern_without_changing_mount_or_variety() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for name in [
            "lantern",
            "soul_lantern",
            "copper_lantern",
            "waxed_oxidized_copper_lantern",
        ] {
            for hanging in [false, true] {
                let dry = parse(&format!("{name}[hanging={hanging},waterlogged=false]"));
                let wet = dry.with("waterlogged", "true").unwrap();
                assert_eq!(bucket_waterlog_lantern(dry), Some(wet));
                assert_eq!(bucket_waterlog_lantern(wet), None);
                assert_eq!(bucket_drain_lantern(wet), Some(dry));
                assert_eq!(bucket_drain_lantern(dry), None);
            }
        }
        for state in [parse("jack_o_lantern"), parse("iron_chain"), BlockState(u16::MAX)] {
            assert_eq!(bucket_waterlog_lantern(state), None);
            assert_eq!(bucket_drain_lantern(state), None);
        }
    }

    #[test]
    fn bucket_fills_registered_chains_without_changing_finish_or_axis() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for name in [
            "iron_chain",
            "copper_chain",
            "exposed_copper_chain",
            "weathered_copper_chain",
            "oxidized_copper_chain",
            "waxed_copper_chain",
            "waxed_exposed_copper_chain",
            "waxed_weathered_copper_chain",
            "waxed_oxidized_copper_chain",
        ] {
            for axis in ["x", "y", "z"] {
                let dry = parse(&format!("{name}[axis={axis},waterlogged=false]"));
                let wet = parse(&format!("{name}[axis={axis},waterlogged=true]"));
                assert_eq!(bucket_waterlog_chain(dry), Some(wet));
                assert_eq!(bucket_waterlog_chain(wet), None);
            }
        }
        for state in [parse("iron_bars"), parse("iron_block"), BlockState(u16::MAX)] {
            assert_eq!(bucket_waterlog_chain(state), None);
        }
    }

    #[test]
    fn exact_copper_lantern_wax_and_scrape_preserve_mount_and_water() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for hanging in [false, true] {
            for waterlogged in [false, true] {
                let properties = format!("[hanging={hanging},waterlogged={waterlogged}]");
                let ages = [
                    "copper_lantern",
                    "exposed_copper_lantern",
                    "weathered_copper_lantern",
                    "oxidized_copper_lantern",
                ];
                for (age, name) in ages.into_iter().enumerate() {
                    let bare = parse(&format!("{name}{properties}"));
                    let waxed = parse(&format!("waxed_{name}{properties}"));
                    assert_eq!(use_copper(bare, CopperUse::Wax), Some(waxed));
                    assert_eq!(use_copper(waxed, CopperUse::Wax), None);
                    assert_eq!(use_copper(waxed, CopperUse::Scrape), Some(bare));
                    let previous = age
                        .checked_sub(1)
                        .map(|p| parse(&format!("{}{properties}", ages[p])));
                    assert_eq!(use_copper(bare, CopperUse::Scrape), previous);
                }
            }
        }
        for name in ["lantern", "soul_lantern", "jack_o_lantern"] {
            assert_eq!(use_copper(parse(name), CopperUse::Wax), None);
            assert_eq!(use_copper(parse(name), CopperUse::Scrape), None);
        }
    }

    #[test]
    fn exact_copper_chain_wax_and_scrape_keep_axis_and_contained_water() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stages = [
            "copper_chain",
            "exposed_copper_chain",
            "weathered_copper_chain",
            "oxidized_copper_chain",
        ];
        for axis in ["x", "y", "z"] {
            for wet in [false, true] {
                let properties = format!("[axis={axis},waterlogged={wet}]");
                for (i, name) in stages.iter().enumerate() {
                    let bare = parse(&format!("{name}{properties}"));
                    let waxed = parse(&format!("waxed_{name}{properties}"));
                    assert_eq!(use_copper(bare, CopperUse::Wax), Some(waxed));
                    assert_eq!(use_copper(waxed, CopperUse::Wax), None);
                    assert_eq!(use_copper(waxed, CopperUse::Scrape), Some(bare));
                    let prior = i
                        .checked_sub(1)
                        .map(|p| parse(&format!("{}{properties}", stages[p])));
                    assert_eq!(use_copper(bare, CopperUse::Scrape), prior);
                }
                let iron = parse(&format!("iron_chain{properties}"));
                assert_eq!(use_copper(iron, CopperUse::Wax), None);
                assert_eq!(use_copper(iron, CopperUse::Scrape), None);
            }
        }
    }

    #[test]
    fn exact_copper_bar_wax_and_scrape_preserve_connections_and_water() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for waterlogged in [false, true] {
            for (north, east, south, west) in [(true, false, false, true), (false, true, true, false)] {
                let properties = format!(
                    "[north={north},east={east},south={south},west={west},waterlogged={waterlogged}]"
                );
                let oxidized = parse(&format!("oxidized_copper_bars{properties}"));
                let waxed = parse(&format!("waxed_oxidized_copper_bars{properties}"));
                let weathered = parse(&format!("weathered_copper_bars{properties}"));
                let exposed = parse(&format!("exposed_copper_bars{properties}"));
                let fresh = parse(&format!("copper_bars{properties}"));
                assert_eq!(use_copper(oxidized, CopperUse::Wax), Some(waxed));
                assert_eq!(use_copper(waxed, CopperUse::Wax), None);
                assert_eq!(use_copper(waxed, CopperUse::Scrape), Some(oxidized));
                assert_eq!(use_copper(oxidized, CopperUse::Scrape), Some(weathered));
                assert_eq!(use_copper(weathered, CopperUse::Scrape), Some(exposed));
                assert_eq!(use_copper(exposed, CopperUse::Scrape), Some(fresh));
                assert_eq!(use_copper(fresh, CopperUse::Scrape), None);
            }
        }
        assert_eq!(use_copper(parse("iron_bars"), CopperUse::Wax), None);
    }

    #[test]
    fn exact_adjacent_lever_controls_only_isolated_dry_flat_powered_rail_families() {
        use Direction::{Down, East, North, South, Up, West};
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let lever = parse("lever[face=floor,powered=true]");
        let lever_off = lever.with("powered", "false").unwrap();
        for name in ["powered_rail", "activator_rail"] {
            for shape in ["north_south", "east_west"] {
                let dry = parse(&format!("{name}[shape={shape},powered=false,waterlogged=false]"));
                let on = dry.with("powered", "true").unwrap();
                for side in [North, East, South, West, Up] {
                    let mut nearby = [Some(BlockState::AIR); 6];
                    nearby[Down.id() as usize] = Some(parse("stone"));
                    nearby[side.id() as usize] = Some(lever);
                    assert_eq!(direct_powered_rail(dry, nearby), Some(on));
                    assert_eq!(direct_powered_rail(on, nearby), None);
                    assert_eq!(
                        direct_powered_rail(dry.with("waterlogged", "true").unwrap(), nearby),
                        None
                    );
                    nearby[side.id() as usize] = Some(lever_off);
                    assert_eq!(direct_powered_rail(on, nearby), Some(dry));
                    nearby[Down.id() as usize] = None;
                    assert_eq!(direct_powered_rail(on, nearby), None);
                }
            }
        }
        let mut nearby = [Some(BlockState::AIR); 6];
        nearby[Down.id() as usize] = Some(parse("stone"));
        nearby[North.id() as usize] = Some(lever);
        assert_eq!(
            direct_powered_rail(parse("powered_rail[shape=ascending_north]"), nearby),
            None
        );
        nearby[East.id() as usize] = Some(parse("powered_rail"));
        assert_eq!(direct_powered_rail(parse("powered_rail"), nearby), None);
    }

    #[test]
    fn directly_pressed_buttons_toggle_the_bulb_on_new_edges_only() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let dark = parse("waxed_oxidized_copper_bulb[lit=false,powered=false]");
        let lit_active = parse("waxed_oxidized_copper_bulb[lit=true,powered=true]");
        let lit_idle = lit_active.with("powered", "false").unwrap();
        let dark_active = dark.with("powered", "true").unwrap();
        for button in ["oak_button", "stone_button", "pale_oak_button"] {
            let at_rest = parse(button);
            let held = at_rest.with("powered", "true").unwrap();
            for index in 0..6 {
                let mut adjacent = [Some(BlockState::AIR); 6];
                adjacent[index] = Some(held);
                assert_eq!(
                    direct_copper_bulb_power(dark, adjacent, BULB_BASIC),
                    Some(lit_active)
                );
                assert_eq!(direct_copper_bulb_power(lit_active, adjacent, BULB_BASIC), None);
                assert_eq!(
                    direct_copper_bulb_power(lit_idle, adjacent, BULB_BASIC),
                    Some(dark_active)
                );
                adjacent[index] = Some(at_rest);
                assert_eq!(
                    direct_copper_bulb_power(lit_active, adjacent, BULB_BASIC),
                    Some(lit_idle)
                );
                adjacent[(index + 1) % 6] = Some(parse("redstone_block"));
                assert_eq!(direct_copper_bulb_power(lit_active, adjacent, BULB_BASIC), None);
                adjacent[(index + 1) % 6] = None;
                assert_eq!(direct_copper_bulb_power(lit_active, adjacent, BULB_BASIC), None);
            }
        }
        let plate = Some(parse("oak_pressure_plate[powered=true]"));
        assert_eq!(direct_copper_bulb_power(dark, [plate; 6], BULB_BASIC), None);
    }

    #[test]
    fn direct_lever_toggles_a_bulb_only_on_really_new_rising_edges() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let dark = parse("waxed_oxidized_copper_bulb[lit=false,powered=false]");
        let latched_on = parse("waxed_oxidized_copper_bulb[lit=true,powered=true]");
        let retained = latched_on.with("powered", "false").unwrap();
        let latched_off = dark.with("powered", "true").unwrap();
        let lever = parse("lever[powered=true]");
        let off = lever.with("powered", "false").unwrap();
        let stone = parse("redstone_block");
        for i in 0..6 {
            let mut neighbors = [None; 6];
            neighbors[i] = Some(lever);
            assert_eq!(
                direct_copper_bulb_power(dark, neighbors, BULB_BASIC),
                Some(latched_on)
            );
            assert_eq!(
                direct_copper_bulb_power(retained, neighbors, BULB_BASIC),
                Some(latched_off)
            );
            neighbors[i] = Some(off);
            assert_eq!(direct_copper_bulb_power(latched_on, neighbors, BULB_BASIC), None);
            neighbors = [Some(BlockState::AIR); 6];
            neighbors[i] = Some(off);
            neighbors[(i + 1) % 6] = Some(stone);
            assert_eq!(direct_copper_bulb_power(latched_on, neighbors, BULB_BASIC), None);
            neighbors[(i + 1) % 6] = Some(BlockState::AIR);
            assert_eq!(
                direct_copper_bulb_power(latched_on, neighbors, BULB_BASIC),
                Some(retained)
            );
        }
    }

    #[test]
    fn copper_bulb_admits_only_enabled_directional_repeater_output() {
        let dark = BlockState::default_of("copper_bulb").unwrap();
        let on = dark.with("lit", "true").unwrap().with("powered", "true").unwrap();
        let retained = on.with("powered", "false").unwrap();
        let repeater = BlockState::parse("repeater[facing=west,powered=true]").unwrap();
        let at = |side| Direction::ALL.into_iter().position(|d| d == side).unwrap();
        let mut neighbors = [None; 6];
        neighbors[at(Direction::West)] = Some(repeater);
        assert_eq!(direct_copper_bulb_power(dark, neighbors, BULB_REPEATER), Some(on));
        assert_eq!(direct_copper_bulb_power(dark, neighbors, BULB_BASIC), None);
        neighbors = [Some(BlockState::AIR); 6];
        neighbors[at(Direction::East)] = Some(repeater);
        assert_eq!(direct_copper_bulb_power(dark, neighbors, BULB_REPEATER), None);
        assert_eq!(
            direct_copper_bulb_power(on, neighbors, BULB_REPEATER),
            Some(retained)
        );
        neighbors[at(Direction::West)] = Some(repeater);
        neighbors[at(Direction::North)] = BlockState::default_of("redstone_block");
        assert_eq!(direct_copper_bulb_power(on, neighbors, BULB_REPEATER), None);
        neighbors[at(Direction::North)] = Some(BlockState::AIR);
        assert_eq!(direct_copper_bulb_power(on, neighbors, BULB_REPEATER), None);
    }

    fn binary_trapdoor_power(
        state: BlockState,
        neighbors: [Option<BlockState>; 6],
        repeaters: bool,
    ) -> Option<BlockState> {
        direct_hand_openable_trapdoor_power(state, neighbors, repeaters, Some(false))
    }

    #[test]
    fn exact_sampled_comparator_trapdoor_edges_preserve_water_and_unknown_input() {
        let parse = |s| BlockState::parse(s).unwrap();
        let wet = parse(
            "waxed_oxidized_copper_trapdoor[facing=south,half=top,open=false,powered=false,waterlogged=true]",
        );
        let on = wet.with("open", "true").unwrap().with("powered", "true").unwrap();
        let manual = on.with("open", "false").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let west = Direction::West.id() as usize;
        cells[west] = Some(parse("comparator[facing=west,powered=true]"));
        let resolve = |state, sample| direct_hand_openable_trapdoor_power(state, cells, false, sample);
        assert_eq!(resolve(wet, None), None);
        assert_eq!(resolve(on, None), None);
        assert_eq!(resolve(wet, Some(true)), Some(on));
        assert_eq!(resolve(manual, Some(true)), None);
        assert_eq!(resolve(on, Some(false)), Some(wet));
        cells[west] = Some(parse("redstone_block"));
        assert_eq!(
            direct_hand_openable_trapdoor_power(wet, cells, false, None),
            Some(on)
        );
    }

    #[test]
    fn exact_delayed_repeater_opens_only_aimed_hand_openable_trapdoor() {
        let parse = |s| BlockState::parse(s).unwrap();
        let wet = parse(
            "waxed_oxidized_copper_trapdoor[facing=south,half=top,open=false,powered=false,waterlogged=true]",
        );
        let on = wet.with("open", "true").unwrap().with("powered", "true").unwrap();
        let manual = on.with("open", "false").unwrap();
        let mut cells = [Some(BlockState::AIR); 6];
        let west = Direction::West.id() as usize;
        let aimed = parse("repeater[facing=west,powered=true]");
        cells[west] = Some(aimed);
        assert_eq!(binary_trapdoor_power(wet, cells, false), None);
        assert_eq!(binary_trapdoor_power(wet, cells, true), Some(on));
        assert_eq!(binary_trapdoor_power(manual, cells, true), None);
        cells[west] = aimed.with("facing", "north");
        assert_eq!(binary_trapdoor_power(wet, cells, true), None);
        cells[west] = aimed.with("powered", "false");
        assert_eq!(binary_trapdoor_power(on, cells, true), Some(wet));
    }

    #[test]
    fn exact_pressed_button_edges_keep_hand_openable_trapdoor_geometry_and_water() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for material in ["oak_trapdoor", "waxed_oxidized_copper_trapdoor"] {
            let wet = parse(&format!(
                "{material}[facing=north,half=top,open=false,powered=false,waterlogged=true]"
            ));
            let on = wet.with("open", "true").unwrap().with("powered", "true").unwrap();
            let manual = on.with("open", "false").unwrap();
            let mut cells = [Some(BlockState::AIR); 6];
            let side = Direction::East.id() as usize;
            cells[side] = Some(parse("stone_button[face=floor,powered=true]"));
            assert_eq!(binary_trapdoor_power(wet, cells, false), Some(on));
            assert_eq!(binary_trapdoor_power(manual, cells, false), None);
            cells[side] = Some(parse("stone_button[face=floor,powered=false]"));
            assert_eq!(binary_trapdoor_power(on, cells, false), Some(wet));
            assert_eq!(binary_trapdoor_power(manual, cells, false), Some(wet));
            cells[side] = None;
            assert_eq!(binary_trapdoor_power(on, cells, false), None);
        }
    }

    #[test]
    fn wooden_trapdoor_power_edges_retain_manual_no_edge_and_contained_water() {
        let air = [Some(BlockState::AIR); 6];
        let mut power = air;
        power[3] = BlockState::default_of("redstone_block");
        for wet in ["true", "false"] {
            let open = BlockState::parse(&format!(
                "oak_trapdoor[facing=west,half=top,open=true,powered=false,waterlogged={wet}]"
            ))
            .unwrap();
            let closed = open.with("open", "false").unwrap();
            let raised = open.with("powered", "true").unwrap();
            let manual_closed = raised.with("open", "false").unwrap();
            assert_eq!(binary_trapdoor_power(open, air, false), None);
            assert_eq!(binary_trapdoor_power(closed, power, false), Some(raised));
            assert_eq!(binary_trapdoor_power(manual_closed, power, false), None);
            assert_eq!(binary_trapdoor_power(raised, air, false), Some(closed));
            assert_eq!(binary_trapdoor_power(manual_closed, air, false), Some(closed));
            let mut unknown = power;
            unknown[0] = None;
            assert_eq!(binary_trapdoor_power(closed, unknown, false), None);
            unknown[3] = Some(BlockState::AIR);
            assert_eq!(binary_trapdoor_power(raised, unknown, false), None);
        }
    }

    #[test]
    fn copper_trapdoor_direct_power_retains_finish_mount_and_water() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let air = [Some(BlockState::AIR); 6];
        let mut source = air;
        source[0] = Some(parse("redstone_block"));
        for name in [
            "copper_trapdoor",
            "exposed_copper_trapdoor",
            "weathered_copper_trapdoor",
            "oxidized_copper_trapdoor",
            "waxed_copper_trapdoor",
            "waxed_exposed_copper_trapdoor",
            "waxed_weathered_copper_trapdoor",
            "waxed_oxidized_copper_trapdoor",
        ] {
            for wet in [false, true] {
                let off = parse(&format!(
                    "{name}[facing=north,half=top,open=false,powered=false,waterlogged={wet}]"
                ));
                let on = off.with("open", "true").unwrap().with("powered", "true").unwrap();
                let manual_closed = toggle_single(on).unwrap();
                assert_eq!(binary_trapdoor_power(off, source, false), Some(on));
                assert_eq!(binary_trapdoor_power(manual_closed, source, false), None);
                assert_eq!(binary_trapdoor_power(on, air, false), Some(off));
                assert_eq!(binary_trapdoor_power(on, [None; 6], false), None);
            }
        }
        assert_eq!(binary_trapdoor_power(parse("iron_trapdoor"), source, false), None);
    }

    #[test]
    fn wet_iron_trapdoor_power_retains_contained_water_and_mount() {
        let closed = BlockState::parse(
            "iron_trapdoor[facing=east,half=top,open=false,powered=false,waterlogged=true]",
        )
        .unwrap();
        let open = closed
            .with("open", "true")
            .unwrap()
            .with("powered", "true")
            .unwrap();
        let empty = [Some(BlockState::AIR); 6];
        let mut source = empty;
        source[2] = BlockState::default_of("redstone_block");
        assert_eq!(direct_wet_iron_trapdoor_power(closed, source), Some(open));
        assert_eq!(direct_wet_iron_trapdoor_power(open, source), None);
        assert_eq!(direct_wet_iron_trapdoor_power(open, empty), Some(closed));
        assert_eq!(direct_wet_iron_trapdoor_power(open, [None; 6]), None);
        assert_eq!(
            direct_wet_iron_trapdoor_power(closed.with("waterlogged", "false").unwrap(), source),
            None
        );
        assert_eq!(
            direct_wet_iron_trapdoor_power(
                BlockState::parse("oak_trapdoor[waterlogged=true]").unwrap(),
                source
            ),
            None
        );
    }

    #[test]
    fn exact_powered_floor_lever_drives_dry_and_wet_iron_trapdoors_without_losing_mount() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        let lever = read("lever[face=floor,powered=true]");
        for wet in [false, true] {
            let closed = read(&format!(
                "iron_trapdoor[facing=east,half=top,open=false,powered=false,waterlogged={wet}]"
            ));
            let open = closed
                .with("open", "true")
                .unwrap()
                .with("powered", "true")
                .unwrap();
            let update = if wet {
                direct_wet_iron_trapdoor_power
            } else {
                direct_iron_trapdoor_power
            };
            for side in Direction::ALL {
                let mut adjacent = [Some(BlockState::AIR); 6];
                let index = side.id() as usize;
                adjacent[index] = Some(lever);
                assert_eq!(update(closed, adjacent), Some(open));
                assert_eq!(update(open, adjacent), None);
                adjacent[index] = lever.with("powered", "false");
                assert_eq!(update(open, adjacent), Some(closed));
                adjacent[index] = None;
                assert_eq!(update(open, adjacent), None);
            }
        }
    }

    #[test]
    fn direct_iron_trapdoor_power_preserves_mount_and_requires_known_negative() {
        let closed = BlockState::parse(
            "iron_trapdoor[facing=east,half=top,open=false,powered=false,waterlogged=false]",
        )
        .unwrap();
        let open = closed
            .with("powered", "true")
            .unwrap()
            .with("open", "true")
            .unwrap();
        for face in 0..6 {
            let mut neighbors = [None; 6];
            neighbors[face] = BlockState::default_of("redstone_block");
            assert_eq!(direct_iron_trapdoor_power(closed, neighbors), Some(open));
            assert_eq!(direct_iron_trapdoor_power(open, neighbors), None);
            neighbors[face] = Some(BlockState::AIR);
            assert_eq!(direct_iron_trapdoor_power(open, neighbors), None);
        }
        let air = [Some(BlockState::AIR); 6];
        assert_eq!(direct_iron_trapdoor_power(open, air), Some(closed));
        assert_eq!(direct_iron_trapdoor_power(closed, air), None);
        let source = [BlockState::default_of("redstone_block"); 6];
        for other in [
            closed.with("waterlogged", "true").unwrap(),
            BlockState::default_of("oak_trapdoor").unwrap(),
            BlockState(u16::MAX),
        ] {
            assert_eq!(direct_iron_trapdoor_power(other, source), None);
        }
    }

    #[test]
    fn note_receives_enabled_torch_output_except_through_the_torch_mount() {
        let note = BlockState::default_of("note_block").unwrap();
        let on = note.with("powered", "true").unwrap();
        let torches = NotePowerSources {
            torches: true,
            ..NotePowerSources::default()
        };
        let torch = BlockState::parse("redstone_wall_torch[facing=east,lit=true]").unwrap();
        for side in Direction::ALL {
            let mut neighbors = [Some(BlockState::AIR); 6];
            neighbors[side as usize] = Some(torch);
            // The input is east of this note only when the torch is mounted on the note.
            let carries_output = side != Direction::East;
            assert_eq!(
                direct_note_power(note, neighbors, torches),
                carries_output.then_some((on, true))
            );
            assert_eq!(
                direct_note_power(note, neighbors, NotePowerSources::default()),
                None
            );
            neighbors[side as usize] = torch.with("lit", "false");
            assert_eq!(direct_note_power(on, neighbors, torches), Some((note, false)));
        }
        let mut unknown = [None; 6];
        unknown[Direction::West as usize] = Some(torch);
        assert_eq!(direct_note_power(note, unknown, torches), Some((on, true)));
        unknown[Direction::West as usize] = torch.with("lit", "false");
        assert_eq!(direct_note_power(on, unknown, torches), None);
    }

    #[test]
    fn only_aimed_scheduled_repeater_power_drives_notes_when_enabled() {
        let note = BlockState::default_of("note_block").unwrap();
        let on = note.with("powered", "true").unwrap();
        let repeater = BlockState::parse("repeater[facing=north,powered=true]").unwrap();
        let allowed = NotePowerSources {
            repeaters: true,
            ..NotePowerSources::default()
        };
        for face in Direction::ALL {
            let mut neighbors = [Some(BlockState::AIR); 6];
            neighbors[face as usize] = Some(repeater);
            assert_eq!(
                direct_note_power(note, neighbors, allowed),
                (face == Direction::North).then_some((on, true))
            );
            assert_eq!(
                direct_note_power(note, neighbors, NotePowerSources::default()),
                None
            );
        }
        let mut neighbors = [Some(BlockState::AIR); 6];
        neighbors[Direction::North as usize] = repeater.with("powered", "false");
        neighbors[Direction::South as usize] = BlockState::default_of("redstone_block");
        assert_eq!(
            direct_note_power(on, neighbors, allowed),
            None,
            "direct input keeps the latch"
        );
        neighbors[Direction::South as usize] = Some(BlockState::AIR);
        assert_eq!(direct_note_power(on, neighbors, allowed), Some((note, false)));
        neighbors[Direction::South as usize] = None;
        assert_eq!(
            direct_note_power(on, neighbors, allowed),
            None,
            "unknown is not an off event"
        );
    }

    #[test]
    fn preview_plays_current_supported_note_without_tuning_and_only_under_known_air() {
        let block = |name| BlockState::parse(name).unwrap();
        let state = block("note_block[instrument=basedrum,note=12,powered=true]");
        assert_eq!(
            preview_plain_note(state, Some(BlockState::AIR)),
            Some((1.0, "minecraft:block.note_block.basedrum"))
        );
        assert_eq!(preview_plain_note(state, Some(block("stone"))), None);
        assert_eq!(preview_plain_note(state, None), None);
        assert_eq!(preview_plain_note(BlockState::AIR, Some(BlockState::AIR)), None);
    }

    #[test]
    fn exact_stained_glass_and_pane_note_bases_use_hat_without_touching_power() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let initial = block("note_block[instrument=harp,note=12,powered=true]");
        let check = |base| {
            assert_eq!(
                learn_plain_note_base(initial, base),
                Some(block("note_block[instrument=hat,note=12,powered=true]"))
            );
            let (tuned, pitch, sound) = tune_plain_note(initial, base).unwrap();
            assert_eq!(tuned, block("note_block[instrument=hat,note=13,powered=true]"));
            assert_eq!(pitch, 2.0_f64.powf(1.0 / 12.0) as f32);
            assert_eq!(sound, "minecraft:block.note_block.hat");
        };
        check(block("glass"));
        check(block("glass_pane"));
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
            for suffix in ["stained_glass", "stained_glass_pane"] {
                check(block(&format!("{color}_{suffix}")));
            }
        }
        assert_eq!(plain_note_instrument(block("iron_bars")), None);
        assert_eq!(plain_note_instrument(block("packed_ice")), Some("chime"));
    }

    #[test]
    fn exact_common_stone_note_bases_bind_basedrum_without_resetting_power() {
        let block = |name| BlockState::parse(name).unwrap();
        let initial = block("note_block[instrument=harp,note=12,powered=true]");
        for base in [
            "stone",
            "cobblestone",
            "granite",
            "diorite",
            "andesite",
            "netherrack",
        ] {
            assert_eq!(
                learn_plain_note_base(initial, block(base)),
                Some(block("note_block[instrument=basedrum,note=12,powered=true]"))
            );
            let (tuned, pitch, sound) = tune_plain_note(initial, block(base)).unwrap();
            assert_eq!(
                tuned,
                block("note_block[instrument=basedrum,note=13,powered=true]")
            );
            assert_eq!(pitch, 2.0_f64.powf(1.0 / 12.0) as f32);
            assert_eq!(sound, "minecraft:block.note_block.basedrum");
        }
        assert_eq!(plain_note_instrument(block("gravel")), Some("snare"));
        assert_eq!(plain_note_instrument(block("iron_block")), Some("iron_xylophone"));
    }

    #[test]
    fn exact_hard_note_bases_bind_basedrum_without_resetting_note_or_power() {
        let block = |name| BlockState::parse(name).unwrap();
        let initial = block("note_block[instrument=harp,note=24,powered=true]");
        for base in [
            "polished_granite",
            "polished_diorite",
            "polished_andesite",
            "bricks",
            "stone_bricks",
            "obsidian",
            "crying_obsidian",
            "blackstone",
            "deepslate",
        ] {
            assert_eq!(
                learn_plain_note_base(initial, block(base)),
                Some(block("note_block[instrument=basedrum,note=24,powered=true]"))
            );
            let (tuned, pitch, sound) = tune_plain_note(initial, block(base)).unwrap();
            assert_eq!(
                tuned,
                block("note_block[instrument=basedrum,note=0,powered=true]")
            );
            assert_eq!(pitch, 0.5);
            assert_eq!(sound, "minecraft:block.note_block.basedrum");
        }
        assert_eq!(plain_note_instrument(block("gravel")), Some("snare"));
    }

    #[test]
    fn exact_sediment_note_bases_bind_snare_without_resetting_note_or_power() {
        let block = |name| BlockState::parse(name).unwrap();
        let initial = block("note_block[instrument=harp,note=24,powered=true]");
        for base in ["sand", "red_sand", "gravel"] {
            let base = block(base);
            assert_eq!(
                learn_plain_note_base(initial, base),
                Some(block("note_block[instrument=snare,note=24,powered=true]"))
            );
            let (tuned, pitch, sound) = tune_plain_note(initial, base).unwrap();
            assert_eq!(tuned, block("note_block[instrument=snare,note=0,powered=true]"));
            assert_eq!(pitch, 0.5);
            assert_eq!(sound, "minecraft:block.note_block.snare");
        }
        assert_eq!(plain_note_instrument(block("stone")), Some("basedrum"));
        assert_eq!(plain_note_instrument(block("sandstone")), None);
    }

    #[test]
    fn direct_note_switch_pulses_use_exact_edges_and_keep_instrument_and_pitch() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        let note = read("note_block[instrument=bass,note=12,powered=false]");
        let on = note.with("powered", "true").unwrap();
        for name in ["lever", "stone_button", "spruce_button", "cherry_button"] {
            let switch = read(&format!("{name}[powered=true]"));
            let released = switch.with("powered", "false");
            for side in Direction::ALL {
                let mut adjacent = [Some(BlockState::AIR); 6];
                let index = side.id() as usize;
                adjacent[index] = Some(switch);
                assert_eq!(
                    direct_note_power(note, adjacent, NotePowerSources::default()),
                    Some((on, true))
                );
                assert_eq!(direct_note_power(on, adjacent, NotePowerSources::default()), None);
                adjacent[index] = released;
                assert_eq!(
                    direct_note_power(on, adjacent, NotePowerSources::default()),
                    Some((note, false))
                );
            }
        }
        let mut unrelated = [Some(BlockState::AIR); 6];
        unrelated[0] = Some(read("tripwire_hook[powered=true]"));
        assert_eq!(
            direct_note_power(note, unrelated, NotePowerSources::default()),
            None
        );
    }

    #[test]
    fn direct_note_power_changes_only_on_edges_and_can_play_unchanged_pitch() {
        let note = BlockState::parse("note_block[instrument=bass,note=12,powered=false]").unwrap();
        let redstone = BlockState::default_of("redstone_block").unwrap();
        let air = Some(BlockState::AIR);
        let mut neighbors = [air; 6];
        neighbors[0] = Some(redstone);
        let (powered, rising) = direct_note_power(note, neighbors, NotePowerSources::default()).unwrap();
        assert!(rising);
        assert_eq!(powered, note.with("powered", "true").unwrap());
        assert_eq!(
            plain_note_playback(powered),
            Some((1.0, "minecraft:block.note_block.bass"))
        );
        neighbors[1] = Some(redstone);
        assert_eq!(
            direct_note_power(powered, neighbors, NotePowerSources::default()),
            None
        );
        neighbors[0] = None;
        assert_eq!(
            direct_note_power(powered, neighbors, NotePowerSources::default()),
            None
        );
        neighbors[1] = air;
        assert_eq!(
            direct_note_power(powered, neighbors, NotePowerSources::default()),
            None
        );
        neighbors[0] = air;
        assert_eq!(
            direct_note_power(powered, neighbors, NotePowerSources::default()),
            Some((note, false))
        );
        assert_eq!(
            direct_note_power(BlockState::AIR, neighbors, NotePowerSources::default()),
            None
        );
    }

    #[test]
    fn exact_overworld_logs_and_wood_bind_bass_without_changing_note_or_power() {
        let note = BlockState::parse("note_block[instrument=harp,note=17,powered=true]").unwrap();
        for wood in [
            "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "pale_oak",
        ] {
            for prefix in ["", "stripped_"] {
                for suffix in ["log", "wood"] {
                    for axis in ["x", "y", "z"] {
                        let base =
                            BlockState::parse(&format!("{prefix}{wood}_{suffix}[axis={axis}]")).unwrap();
                        let updated = learn_plain_note_base(note, base).unwrap();
                        assert_eq!(updated.get("instrument"), Some("bass"));
                        assert_eq!(updated.get("note"), Some("17"));
                        assert_eq!(updated.get("powered"), Some("true"));
                    }
                }
            }
        }
        for name in ["oak_slab", "oak_stairs", "oak_fence", "bamboo_block"] {
            assert_eq!(plain_note_instrument(BlockState::default_of(name).unwrap()), None);
        }
    }

    #[test]
    fn supported_note_bases_map_to_exact_tuned_sounds() {
        let state = BlockState::parse("note_block[instrument=harp,note=12,powered=true]").unwrap();
        for (base, instrument) in [
            ("gold_block", "bell"),
            ("clay", "flute"),
            ("packed_ice", "chime"),
            ("bone_block", "xylophone"),
            ("white_wool", "guitar"),
            ("iron_block", "iron_xylophone"),
            ("soul_sand", "cow_bell"),
            ("pumpkin", "didgeridoo"),
            ("emerald_block", "bit"),
            ("hay_block", "banjo"),
            ("glowstone", "pling"),
        ] {
            let base = BlockState::default_of(base).unwrap();
            let rebound = learn_plain_note_base(state, base).unwrap();
            assert_eq!(rebound.get("instrument"), Some(instrument));
            assert_eq!(rebound.get("note"), Some("12"));
            assert_eq!(rebound.get("powered"), Some("true"));
            let (tuned, pitch, sound) = tune_plain_note(rebound, base).unwrap();
            assert_eq!(tuned.get("note"), Some("13"));
            assert_eq!(tuned.get("powered"), Some("true"));
            assert_eq!(sound, format!("minecraft:block.note_block.{instrument}"));
            assert_eq!(pitch, 2.0_f64.powf(1.0 / 12.0) as f32);
        }
    }

    #[test]
    fn exact_note_base_tags_cover_all_planks_and_wool_but_not_partial_variants() {
        let mut planks = 0;
        let mut wool = 0;
        for (index, block) in morecore_data::BLOCKS.iter().enumerate() {
            let id = u16::try_from(index).unwrap();
            let state = BlockState(block.default_state);
            if morecore_data::block_has_tag(id, "planks") {
                assert_eq!(plain_note_instrument(state), Some("bass"), "{}", block.name);
                planks += 1;
            }
            if morecore_data::block_has_tag(id, "wool") {
                assert_eq!(plain_note_instrument(state), Some("guitar"), "{}", block.name);
                wool += 1;
            }
        }
        assert!(planks >= 8);
        assert_eq!(wool, 16);
        for name in ["red_carpet", "oak_slab", "red_concrete"] {
            assert_eq!(plain_note_instrument(BlockState::default_of(name).unwrap()), None);
        }
    }

    #[test]
    fn exact_bookshelf_and_jukebox_substrates_choose_bass_regardless_of_contents() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        for name in [
            "bookshelf",
            "chiseled_bookshelf[facing=east,slot_5_occupied=true]",
            "jukebox[has_record=false]",
            "jukebox[has_record=true]",
        ] {
            assert_eq!(plain_note_instrument(read(name)), Some("bass"));
        }
        let note = read("note_block[instrument=harp,note=17,powered=true]");
        let expected = note.with("instrument", "bass");
        assert_eq!(learn_plain_note_base(note, read("bookshelf")), expected);
        assert_eq!(plain_note_instrument(read("lectern")), None);
    }

    #[test]
    fn note_base_edit_is_silent_and_preserves_note_and_power() {
        let drum = BlockState::parse("note_block[instrument=basedrum,note=17,powered=true]").unwrap();
        let dirt = BlockState::default_of("dirt").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let harp = drum.with("instrument", "harp").unwrap();
        assert_eq!(learn_plain_note_base(drum, dirt), Some(harp));
        assert_eq!(learn_plain_note_base(harp, stone), Some(drum));
        for name in ["air", "cave_air", "void_air"] {
            let removed = BlockState::default_of(name).unwrap();
            assert_eq!(learn_plain_note_base(drum, removed), Some(harp));
        }
        let unknown = BlockState::default_of("red_concrete").unwrap();
        assert_eq!(learn_plain_note_base(drum, unknown), None);
        assert_eq!(learn_plain_note_base(drum, BlockState(u16::MAX)), None);
        assert!(learn_plain_note_base(BlockState::AIR, stone).is_none());
    }

    #[test]
    fn plain_notes_learn_known_base_wrap_and_keep_power() {
        let block = |name| BlockState::parse(name).unwrap();
        for (base, instrument) in [
            ("dirt", "harp"),
            ("grass_block", "harp"),
            ("stone", "basedrum"),
            ("oak_planks", "bass"),
            ("sand", "snare"),
            ("glass", "hat"),
        ] {
            assert_eq!(plain_note_instrument(block(base)), Some(instrument));
            for powered in ["false", "true"] {
                for note in 0..=24 {
                    let state = BlockState::from_properties(
                        "note_block",
                        [
                            ("instrument", "harp"),
                            ("note", &note.to_string()),
                            ("powered", powered),
                        ],
                    )
                    .unwrap();
                    let (tuned, pitch, sound) = tune_plain_note(state, block(base)).unwrap();
                    let next = (note + 1) % 25;
                    assert_eq!(
                        tuned,
                        state
                            .with("instrument", instrument)
                            .unwrap()
                            .with("note", &next.to_string())
                            .unwrap()
                    );
                    assert_eq!(pitch, 2.0_f64.powf((f64::from(next) - 12.0) / 12.0) as f32);
                    assert_eq!(sound, format!("minecraft:block.note_block.{instrument}"));
                }
            }
        }
        let harp = block("note_block[instrument=harp]");
        assert!(tune_plain_note(harp, block("lectern")).is_none());
        // This head-driven instrument remains outside the ordinary-base subset.
        assert!(tune_plain_note(block("note_block[instrument=zombie]"), block("stone")).is_none());
        let bass = block("note_block[instrument=bass,note=17,powered=true]");
        let hat = learn_plain_note_base(bass, block("glass")).unwrap();
        assert_eq!(hat, block("note_block[instrument=hat,note=17,powered=true]"));
        let (snare, _, sound) = tune_plain_note(hat, block("sand")).unwrap();
        assert_eq!(snare, block("note_block[instrument=snare,note=18,powered=true]"));
        assert_eq!(sound, "minecraft:block.note_block.snare");
        assert!(tune_plain_note(harp, BlockState(u16::MAX)).is_none());
    }

    #[test]
    fn supported_trapdoors_toggle_open_without_changing_power_water_or_orientation() {
        for name in [
            "oak_trapdoor",
            "spruce_trapdoor",
            "birch_trapdoor",
            "jungle_trapdoor",
            "acacia_trapdoor",
            "dark_oak_trapdoor",
            "crimson_trapdoor",
            "warped_trapdoor",
            "mangrove_trapdoor",
            "bamboo_trapdoor",
            "cherry_trapdoor",
            "pale_oak_trapdoor",
            "copper_trapdoor",
            "exposed_copper_trapdoor",
            "weathered_copper_trapdoor",
            "oxidized_copper_trapdoor",
            "waxed_copper_trapdoor",
            "waxed_exposed_copper_trapdoor",
            "waxed_weathered_copper_trapdoor",
            "waxed_oxidized_copper_trapdoor",
        ] {
            for facing in ["north", "south", "east", "west"] {
                for half in ["top", "bottom"] {
                    for powered in ["false", "true"] {
                        for waterlogged in ["false", "true"] {
                            let closed = BlockState::from_properties(
                                name,
                                [
                                    ("facing", facing),
                                    ("half", half),
                                    ("powered", powered),
                                    ("waterlogged", waterlogged),
                                    ("open", "false"),
                                ],
                            )
                            .unwrap();
                            let open = toggle_single(closed).unwrap();
                            assert_eq!(open, closed.with("open", "true").unwrap());
                            assert_eq!(toggle_single(open), Some(closed));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn lever_flips_only_power_regardless_of_mount() {
        for face in ["floor", "wall", "ceiling"] {
            for facing in ["north", "south", "east", "west"] {
                let off = BlockState::from_properties(
                    "lever",
                    [("face", face), ("facing", facing), ("powered", "false")],
                )
                .unwrap();
                let on = toggle_single(off).unwrap();
                assert_eq!(on, off.with("powered", "true").unwrap());
                assert_eq!(toggle_single(on), Some(off));
            }
        }
    }

    #[test]
    fn exact_adjacent_lever_controls_gate_edges_but_not_manual_unchanged_input() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let shut = parse("oak_fence_gate[facing=east,in_wall=true,open=false,powered=false]");
        let opened = shut
            .with("open", "true")
            .unwrap()
            .with("powered", "true")
            .unwrap();
        let manually_shut = opened.with("open", "false").unwrap();
        let on = parse("lever[powered=true]");
        let off = on.with("powered", "false").unwrap();
        for face in 0..6 {
            let mut cells = [Some(BlockState::AIR); 6];
            cells[face] = Some(on);
            assert_eq!(
                direct_fence_gate_power(shut, cells, false, false, false, Some(false)),
                Some(opened)
            );
            assert_eq!(
                direct_fence_gate_power(manually_shut, cells, false, false, false, Some(false)),
                None
            );
            cells[face] = Some(off);
            cells[(face + 1) % 6] = Some(parse("redstone_block"));
            assert_eq!(
                direct_fence_gate_power(manually_shut, cells, false, false, false, Some(false)),
                None
            );
            cells[(face + 1) % 6] = Some(BlockState::AIR);
            assert_eq!(
                direct_fence_gate_power(opened, cells, false, false, false, Some(false)),
                Some(shut)
            );
        }
    }

    #[test]
    fn exact_pressed_buttons_open_and_release_gate_without_repeating_unchanged_input() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let shut = parse("oak_fence_gate[facing=east,in_wall=true,open=false,powered=false]");
        let opened = parse("oak_fence_gate[facing=east,in_wall=true,open=true,powered=true]");
        let manually_shut = opened.with("open", "false").unwrap();
        for button in ["stone_button", "oak_button", "polished_blackstone_button"] {
            let on = parse(&format!("{button}[face=floor,powered=true]"));
            let off = on.with("powered", "false").unwrap();
            for side in 0..6 {
                let mut adjacent = [Some(BlockState::AIR); 6];
                adjacent[side] = Some(on);
                assert_eq!(
                    direct_fence_gate_power(shut, adjacent, false, false, false, Some(false)),
                    Some(opened)
                );
                assert_eq!(
                    direct_fence_gate_power(manually_shut, adjacent, false, false, false, Some(false)),
                    None
                );
                adjacent[side] = Some(off);
                assert_eq!(
                    direct_fence_gate_power(opened, adjacent, false, false, false, Some(false)),
                    Some(shut)
                );
                adjacent[side] = None;
                assert_eq!(
                    direct_fence_gate_power(opened, adjacent, false, false, false, Some(false)),
                    None
                );
                adjacent[side] = Some(parse("tripwire_hook[powered=true]"));
                assert_eq!(
                    direct_fence_gate_power(opened, adjacent, false, false, false, Some(false)),
                    Some(shut)
                );
            }
        }
    }

    #[test]
    fn direct_fence_gate_transitions_preserve_mount_and_manual_state_without_a_power_edge() {
        let open =
            BlockState::parse("oak_fence_gate[facing=east,in_wall=true,open=true,powered=false]").unwrap();
        let air = [Some(BlockState::AIR); 6];
        let mut power = air;
        power[3] = BlockState::default_of("redstone_block");
        assert_eq!(
            direct_fence_gate_power(open, air, false, false, false, Some(false)),
            None
        );
        let raised = direct_fence_gate_power(open, power, false, false, false, Some(false)).unwrap();
        assert_eq!(raised, open.with("powered", "true").unwrap());
        let closed_by_hand = raised.with("open", "false").unwrap();
        assert_eq!(
            direct_fence_gate_power(closed_by_hand, power, false, false, false, Some(false)),
            None
        );
        assert_eq!(
            direct_fence_gate_power(raised, air, false, false, false, Some(false)),
            open.with("open", "false")
        );
        power[0] = None;
        assert_eq!(
            direct_fence_gate_power(open, power, false, false, false, Some(false)),
            None
        );
    }

    #[test]
    fn gate_reverses_only_when_opened_from_its_opposite_side() {
        use Direction::*;
        let horizontal = [North, South, East, West];
        for name in [
            "oak_fence_gate",
            "spruce_fence_gate",
            "birch_fence_gate",
            "jungle_fence_gate",
            "acacia_fence_gate",
            "dark_oak_fence_gate",
            "crimson_fence_gate",
            "warped_fence_gate",
            "mangrove_fence_gate",
            "bamboo_fence_gate",
            "cherry_fence_gate",
            "pale_oak_fence_gate",
        ] {
            for facing in horizontal {
                for player in horizontal {
                    for in_wall in ["false", "true"] {
                        for powered in ["false", "true"] {
                            let closed = BlockState::from_properties(
                                name,
                                [
                                    ("facing", facing.name()),
                                    ("open", "false"),
                                    ("in_wall", in_wall),
                                    ("powered", powered),
                                ],
                            )
                            .unwrap();
                            let expected_facing = if facing == player.opposite() {
                                player
                            } else {
                                facing
                            };
                            let open = toggle_gate(closed, player).unwrap();
                            assert_eq!(
                                open,
                                closed
                                    .with("open", "true")
                                    .unwrap()
                                    .with("facing", expected_facing.name())
                                    .unwrap()
                            );
                            assert_eq!(
                                toggle_gate(open, expected_facing.opposite()),
                                open.with("open", "false")
                            );
                        }
                    }
                }
            }
        }
        let gate = BlockState::default_of("oak_fence_gate").unwrap();
        assert_eq!(toggle_gate(gate, Up), None);
        assert_eq!(toggle_gate(gate, Down), None);
        for name in ["oak_fence", "oak_trapdoor", "iron_door"] {
            assert_eq!(toggle_gate(BlockState::default_of(name).unwrap(), North), None);
        }
        assert_eq!(toggle_gate(BlockState(u16::MAX), North), None);
    }

    #[test]
    fn button_preserves_orientation_and_does_not_reschedule_on_repeat() {
        for (name, delay) in [
            ("oak_button", 30),
            ("spruce_button", 30),
            ("birch_button", 30),
            ("jungle_button", 30),
            ("acacia_button", 30),
            ("dark_oak_button", 30),
            ("crimson_button", 30),
            ("warped_button", 30),
            ("mangrove_button", 30),
            ("bamboo_button", 30),
            ("cherry_button", 30),
            ("pale_oak_button", 30),
            ("stone_button", 20),
            ("polished_blackstone_button", 20),
        ] {
            for face in ["floor", "wall", "ceiling"] {
                for facing in ["north", "south", "east", "west"] {
                    let released = BlockState::from_properties(
                        name,
                        [("face", face), ("facing", facing), ("powered", "false")],
                    )
                    .unwrap();
                    let pressed = released.with("powered", "true").unwrap();
                    assert_eq!(
                        press_button(released),
                        Some(ButtonPress::New {
                            pressed,
                            released,
                            delay
                        })
                    );
                    assert_eq!(press_button(pressed), Some(ButtonPress::AlreadyPowered));
                }
            }
        }
        for name in ["lever", "stone", "oak_pressure_plate"] {
            assert_eq!(press_button(BlockState::default_of(name).unwrap()), None);
        }
        assert_eq!(press_button(BlockState(u16::MAX)), None);
    }

    #[test]
    fn unrelated_unsupported_and_invalid_states_are_refused() {
        for name in ["air", "oak_door", "iron_trapdoor", "oak_fence_gate", "oak_button"] {
            assert_eq!(toggle_single(BlockState::default_of(name).unwrap()), None);
        }
        assert_eq!(toggle_single(BlockState(u16::MAX)), None);
    }
}
