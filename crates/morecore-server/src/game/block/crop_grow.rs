//! Fertilization and one natural growth attempt on ordinary crops. No RNG,
//! inventory, schedule or world access: callers sample and commit.

use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};

const MAX_AGE: usize = 7;
const AGES: [&str; MAX_AGE + 1] = ["0", "1", "2", "3", "4", "5", "6", "7"];

fn fertilizer_age(state: BlockState) -> Option<(usize, usize)> {
    if !state.is_valid() {
        return None;
    }
    let max_age = match state.block().name {
        "wheat" | "carrots" | "potatoes" | "melon_stem" | "pumpkin_stem" => MAX_AGE,
        "beetroots" | "sweet_berry_bush" => 3,
        "cocoa" => 2,
        _ => return None,
    };
    let current = state.get("age")?;
    let age = AGES.iter().position(|&age| age == current)?;
    (age < max_age).then_some((age, max_age))
}

/// Only a supported immature crop can consume bone meal in this subset.
pub(in crate::game) fn can_fertilize(state: BlockState) -> bool {
    fertilizer_age(state).is_some()
}

/// Apply a caller-sampled inclusive 2..5 base increase. Beetroot's
/// vanilla integer division by three maps 2 to zero and 3..5 to one.
/// Some(original) is an accepted use without a change, not a refusal.
/// Stems use the same Java increment; mature-fruit placement is a separate
/// world behavior and is not simulated by this age-only calculation.
pub(in crate::game) fn fertilize(state: BlockState, base_increase: u8) -> Option<BlockState> {
    if !(2..=5).contains(&base_increase) {
        return None;
    }
    let (age, max_age) = fertilizer_age(state)?;
    let increase = match state.block().name {
        "beetroots" => base_increase / 3,
        "cocoa" | "sweet_berry_bush" => 1,
        _ => base_increase,
    };
    state.with("age", AGES[(age + usize::from(increase)).min(max_age)])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NaturalCrop {
    Farmland,
    Beetroot,
    SweetBerry,
    NetherWart,
    Cocoa,
}

/// The next age and the crop-specific growth rule.
fn natural_next(state: BlockState) -> Option<(usize, NaturalCrop)> {
    if !state.is_valid() {
        return None;
    }
    let kind = match state.block().name {
        "wheat" | "carrots" | "potatoes" | "melon_stem" | "pumpkin_stem" => NaturalCrop::Farmland,
        "beetroots" => NaturalCrop::Beetroot,
        "sweet_berry_bush" => NaturalCrop::SweetBerry,
        "nether_wart" => NaturalCrop::NetherWart,
        "cocoa" => NaturalCrop::Cocoa,
        _ => return None,
    };
    let current = state.get("age")?;
    let age = AGES.iter().position(|&age| age == current)?;
    let max_age = match kind {
        NaturalCrop::Farmland => MAX_AGE,
        NaturalCrop::Cocoa => 2,
        _ => 3,
    };
    (age < max_age).then_some((age + 1, kind))
}

pub(in crate::game) fn can_grow_naturally(state: BlockState) -> bool {
    natural_next(state).is_some_and(|(_, kind)| {
        matches!(
            kind,
            NaturalCrop::Farmland | NaturalCrop::Beetroot | NaturalCrop::SweetBerry
        )
    })
}

pub(in crate::game) fn can_grow_without_daylight(state: BlockState) -> bool {
    (is_sugar_cane(state) || is_cactus(state))
        || natural_next(state)
            .is_some_and(|(_, kind)| matches!(kind, NaturalCrop::NetherWart | NaturalCrop::Cocoa))
}

pub(in crate::game) fn is_sugar_cane(state: BlockState) -> bool {
    super::sugar_cane_harvest::is_cane(state)
}

pub(in crate::game) fn is_cactus(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "cactus"
}

const COLUMN_AGES: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
];
const HORIZONTAL: [Direction; 4] = [
    Direction::North,
    Direction::South,
    Direction::East,
    Direction::West,
];

fn next_column_stage(state: BlockState) -> Option<(BlockState, Option<BlockState>)> {
    let current = state.get("age")?;
    let age = COLUMN_AGES.iter().position(|&a| a == current)?;
    if age < 15 {
        Some((state.with("age", COLUMN_AGES[age + 1])?, None))
    } else {
        let age_zero = state.with("age", "0")?;
        Some((age_zero, Some(age_zero)))
    }
}

fn known_air(state: Option<BlockState>) -> bool {
    state.is_some_and(|s| s.is_valid() && s.is_air())
}

/// A cactus tip increments age then extends, just as cane does. Only the
/// known air/water side subset is accepted; no flower states or scheduled
/// destruction/drop emulation when a new horizontal neighbor blocks growth.
pub(in crate::game) fn grow_cactus(
    pos: BlockPos,
    state: BlockState,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockState, Option<BlockState>)> {
    if !is_cactus(state) {
        return None;
    }
    let above = pos.relative(Direction::Up);
    if !known_air(read(above)) {
        return None;
    }
    let mut at = pos;
    for depth in 0..=1 {
        if !HORIZONTAL.into_iter().all(|face| {
            read(at.relative(face)).is_some_and(|s| s.is_valid() && (s.is_air() || s.block().name == "water"))
        }) {
            return None;
        }
        at = at.relative(Direction::Down);
        let below = read(at).filter(|s| s.is_valid())?;
        if is_cactus(below) {
            // At depth one this is the third segment.
            if depth == 1 {
                return None;
            }
        } else if morecore_data::block_has_tag(below.block_id(), "sand") {
            let next = next_column_stage(state)?;
            if next.1.is_none()
                || (known_air(read(above.relative(Direction::Up)))
                    && HORIZONTAL.into_iter().all(|face| {
                        read(above.relative(face))
                            .is_some_and(|s| s.is_valid() && (s.is_air() || s.block().name == "water"))
                    }))
            {
                return Some(next);
            }
            return None;
        } else {
            return None;
        }
    }
    None
}

/// Vanilla increments the age of an exposed tip, then extends at 15 and
/// resets its old tip. Check a surviving wet root conservatively; the
/// supplied reader may return only owned, loaded, in-height terrain.
pub(in crate::game) fn grow_sugar_cane(
    pos: BlockPos,
    state: BlockState,
    mut read: impl FnMut(BlockPos) -> Option<BlockState>,
) -> Option<(BlockState, Option<BlockState>)> {
    if !is_sugar_cane(state) {
        return None;
    }
    if !known_air(read(pos.relative(Direction::Up))) {
        return None;
    }
    let mut soil_pos = pos.relative(Direction::Down);
    let mut soil = read(soil_pos).filter(|s| s.is_valid())?;
    if is_sugar_cane(soil) {
        soil_pos = soil_pos.relative(Direction::Down);
        soil = read(soil_pos).filter(|s| s.is_valid())?;
        // Three segments (the tip plus two below) never extend or age.
        if is_sugar_cane(soil) {
            return None;
        }
    }
    if !(morecore_data::block_has_tag(soil.block_id(), "sand")
        || morecore_data::block_has_tag(soil.block_id(), "dirt"))
        || !HORIZONTAL.into_iter().any(|face| {
            read(soil_pos.relative(face)).is_some_and(|s| {
                s.is_valid() && (matches!(s.block().name, "water" | "frosted_ice") || super::holds_water(s))
            })
        })
    {
        return None;
    }
    next_column_stage(state)
}

/// Only the exact mature, unattached melon/pumpkin stems may attempt fruit.
pub(in crate::game) fn is_ripe_stem(state: BlockState) -> bool {
    state.is_valid()
        && matches!(state.block().name, "melon_stem" | "pumpkin_stem")
        && state.get("age") == Some("7")
}

/// One sampled facing only: no search for a different vacant neighbor.
pub(in crate::game) fn grow_stem_fruit(
    stem: BlockState,
    stem_soil: BlockState,
    facing: Direction,
    target: BlockState,
    target_soil: BlockState,
) -> Option<(BlockState, BlockState)> {
    if !is_ripe_stem(stem)
        || !facing.is_horizontal()
        || !stem_soil.is_valid()
        || stem_soil.block().name != "farmland"
        || !known_air(Some(target))
        || !target_soil.is_valid()
        || !(target_soil.block().name == "farmland"
            || morecore_data::block_has_tag(target_soil.block_id(), "dirt"))
    {
        return None;
    }
    let (fruit, attached) = match stem.block().name {
        "melon_stem" => ("melon", "attached_melon_stem"),
        "pumpkin_stem" => ("pumpkin", "attached_pumpkin_stem"),
        _ => return None,
    };
    Some((
        BlockState::default_of(fruit)?,
        BlockState::default_of(attached)?.with("facing", facing.name())?,
    ))
}

pub(in crate::game) fn attached_stem_facing(state: BlockState) -> Option<Direction> {
    if !state.is_valid()
        || !matches!(
            state.block().name,
            "attached_melon_stem" | "attached_pumpkin_stem"
        )
    {
        return None;
    }
    HORIZONTAL
        .into_iter()
        .find(|face| state.get("facing") == Some(face.name()))
}

/// Reconcile an attached stem only on a known direct soil/fruit edit.
pub(in crate::game) fn repair_attached_stem(
    stem: BlockState,
    below: Option<BlockState>,
    neighbor: Option<BlockState>,
) -> Option<BlockState> {
    attached_stem_facing(stem)?;
    if below.is_some_and(|s| s.is_valid() && s.block().name != "farmland") {
        return Some(BlockState::AIR);
    }
    let (fruit, mature) = match stem.block().name {
        "attached_melon_stem" => ("melon", "melon_stem"),
        "attached_pumpkin_stem" => ("pumpkin", "pumpkin_stem"),
        _ => return None,
    };
    if below.is_some_and(|s| s.is_valid() && s.block().name == "farmland")
        && neighbor.is_some_and(|s| s.is_valid() && s.block().name != fruit)
    {
        return BlockState::default_of(mature)?.with("age", "7");
    }
    None
}

/// Mature and almost mature bushes respond to the non-destructive pick interaction.
pub(in crate::game) fn can_pick_sweet_berries(state: BlockState) -> bool {
    state.is_valid()
        && state.block().name == "sweet_berry_bush"
        && matches!(state.get("age"), Some("2" | "3"))
}

/// Vanilla returns 1 + nextInt(2), plus one for a fully mature bush.
pub(in crate::game) fn pick_sweet_berries(state: BlockState, roll: u8) -> Option<(BlockState, i32)> {
    if !can_pick_sweet_berries(state) || roll > 1 {
        return None;
    }
    let bonus = i32::from(state.get("age") == Some("3"));
    Some((state.with("age", "1")?, 1 + i32::from(roll) + bonus))
}

/// Do not load unknown neighbors while checking a natural-growth candidate.
pub(in crate::game) fn natural_support(state: BlockState, pos: BlockPos) -> Option<BlockPos> {
    let direction = match natural_next(state)?.1 {
        NaturalCrop::Cocoa => Direction::ALL
            .into_iter()
            .find(|facing| facing.is_horizontal() && state.get("facing") == Some(facing.name()))?,
        _ => Direction::Down,
    };
    Some(pos.relative(direction))
}

/// Beetroot skips a third of vanilla random ticks before the shared crop
/// roll. Wart grows on one in ten; cocoa and berries on one in five.
/// Only berries share the daylight gate.
/// Fold each independent gate into the existing sampled probe chance D.
fn natural_draw_rule(kind: NaturalCrop, base_denominator: u32) -> Option<(u32, u32)> {
    if base_denominator == 0 {
        return None;
    }
    match kind {
        NaturalCrop::Farmland => Some((base_denominator, 1)),
        NaturalCrop::Beetroot => Some((base_denominator.checked_mul(3)?, 2)),
        NaturalCrop::NetherWart => Some((base_denominator.checked_mul(10)?, 1)),
        NaturalCrop::Cocoa | NaturalCrop::SweetBerry => Some((base_denominator.checked_mul(5)?, 1)),
    }
}

pub(in crate::game) fn natural_roll_bound(state: BlockState, base_denominator: u32) -> Option<u32> {
    let (_, kind) = natural_next(state)?;
    natural_draw_rule(kind, base_denominator).map(|(bound, _)| bound)
}

/// Apply one caller-sampled attempt on known support. Bright light is
/// required for farmland crops only. The base chance and cadence remain
/// MoreCore's approximation of vanilla random tick sampling.
pub(in crate::game) fn grow_naturally(
    state: BlockState,
    support: BlockState,
    light: Option<u8>,
    roll: u32,
    chance_denominator: u32,
) -> Option<BlockState> {
    let (next_age, kind) = natural_next(state)?;
    if !support.is_valid() {
        return None;
    }
    let supported = match kind {
        NaturalCrop::NetherWart => support.block().name == "soul_sand",
        NaturalCrop::Cocoa => morecore_data::block_has_tag(support.block_id(), "jungle_logs"),
        NaturalCrop::SweetBerry => {
            matches!(light, Some(9..=15)) && super::crop_soil::supports(state, support) == Some(true)
        }
        _ => support.block().name == "farmland" && matches!(light, Some(9..=15)),
    };
    let (_, wins) = natural_draw_rule(kind, chance_denominator)?;
    if !supported || roll >= wins {
        return None;
    }
    state.with("age", AGES[next_age])
}

pub(in crate::game) fn is_two_cell_bone_meal_plant(plant: BlockState) -> bool {
    plant.is_valid() && matches!(plant.block().name, "bamboo_sapling" | "short_grass" | "fern")
}

/// Exact fertilizer transitions that replace the clicked plant and one air
/// cell above it. This does not seed a patch or extend established plants.
pub(in crate::game) fn two_cell_bone_meal(
    plant: BlockState,
    floor: Option<BlockState>,
    above: Option<BlockState>,
) -> Option<(BlockState, BlockState)> {
    if !is_two_cell_bone_meal_plant(plant) {
        return None;
    }
    let grown = match plant.block().name {
        "bamboo_sapling" => return bamboo_sapling_bone_meal(plant, floor, above),
        "short_grass" => "tall_grass",
        "fern" => "large_fern",
        _ => return None,
    };
    if !floor.is_some_and(super::crop_soil::tall_flower_floor)
        || !above.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    let lower = BlockState::default_of(grown)?.with("half", "lower")?;
    Some((lower, lower.with("half", "upper")?))
}

/// The first bone-meal use grows a small-leaf stalk above a supported
/// sapling, then replaces that sapling with a default leafless stalk.
fn bamboo_sapling_bone_meal(
    sapling: BlockState,
    floor: Option<BlockState>,
    above: Option<BlockState>,
) -> Option<(BlockState, BlockState)> {
    if !sapling.is_valid()
        || sapling.block().name != "bamboo_sapling"
        || !floor.is_some_and(super::crop_soil::bamboo_sapling_floor)
        || !above.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    let base = BlockState::default_of("bamboo")?;
    Some((base, base.with("leaves", "small")?))
}

/// A rooted dirt block grows one static hanging root only into witnessed
/// air directly beneath it. The original rooted dirt remains untouched.
pub(in crate::game) fn rooted_dirt_bone_meal(
    rooted: BlockState,
    below: Option<BlockState>,
) -> Option<BlockState> {
    (rooted.is_valid()
        && rooted.block().name == "rooted_dirt"
        && below.is_some_and(|s| s.is_valid() && s.is_air()))
    .then(|| BlockState::default_of("hanging_roots"))
    .flatten()
}

#[cfg(test)]
mod tests {
    #[test]
    fn small_grass_and_fern_fertilizer_builds_only_matching_pairs() {
        let air = Some(BlockState::AIR);
        for (short, grown) in [("short_grass", "tall_grass"), ("fern", "large_fern")] {
            let short = block(short);
            for floor in ["grass_block", "farmland", "podzol"] {
                assert_eq!(
                    two_cell_bone_meal(short, Some(block(floor)), air),
                    Some((
                        block(&format!("{grown}[half=lower]")),
                        block(&format!("{grown}[half=upper]")),
                    ))
                );
            }
            assert_eq!(two_cell_bone_meal(short, Some(block("stone")), air), None);
            assert_eq!(two_cell_bone_meal(short, None, air), None);
            for covered in [
                None,
                Some(block("water[level=0]")),
                Some(block(grown)),
                Some(BlockState(u16::MAX)),
            ] {
                assert_eq!(
                    two_cell_bone_meal(short, Some(block("grass_block")), covered),
                    None
                );
            }
            assert_eq!(
                two_cell_bone_meal(block(grown), Some(block("grass_block")), air),
                None
            );
        }
        assert_eq!(
            two_cell_bone_meal(block("potted_fern"), Some(block("grass_block")), air),
            None
        );
    }

    #[test]
    fn exact_first_bamboo_fertilizer_grows_two_supported_stalk_states() {
        let sapling = block("bamboo_sapling");
        let grass = Some(block("grass_block"));
        let air = Some(BlockState::AIR);
        assert_eq!(
            bamboo_sapling_bone_meal(sapling, grass, air),
            Some((
                block("bamboo[age=0,leaves=none,stage=0]"),
                block("bamboo[age=0,leaves=small,stage=0]")
            ))
        );
        for floor in [
            None,
            Some(block("stone")),
            Some(block("bamboo")),
            Some(BlockState(u16::MAX)),
        ] {
            assert_eq!(bamboo_sapling_bone_meal(sapling, floor, air), None);
        }
        for above in [
            None,
            Some(block("water[level=0]")),
            Some(block("bamboo")),
            Some(BlockState(u16::MAX)),
        ] {
            assert_eq!(bamboo_sapling_bone_meal(sapling, grass, above), None);
        }
        assert_eq!(bamboo_sapling_bone_meal(block("bamboo"), grass, air), None);
    }

    #[test]
    fn exact_rooted_dirt_bone_meal_only_adds_hanging_roots_to_known_air() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let rooted = block("rooted_dirt");
        assert_eq!(
            rooted_dirt_bone_meal(rooted, Some(BlockState::AIR)),
            Some(block("hanging_roots"))
        );
        for below in [
            None,
            Some(block("hanging_roots")),
            Some(block("water[level=0]")),
            Some(block("stone")),
            Some(BlockState(u16::MAX)),
        ] {
            assert_eq!(rooted_dirt_bone_meal(rooted, below), None);
        }
        for substitute in [block("dirt"), block("mud"), BlockState(u16::MAX)] {
            assert_eq!(rooted_dirt_bone_meal(substitute, Some(BlockState::AIR)), None);
        }
    }

    use super::*;

    fn block(name: &str) -> BlockState {
        BlockState::parse(name).unwrap()
    }

    #[test]
    fn cactus_waits_for_a_clear_loaded_extension_and_stops_at_three() {
        let mut cells = rustc_hash::FxHashMap::default();
        let base = BlockPos::new(0, 4, 0);
        let upper = base.relative(Direction::Up);
        let top = upper.relative(Direction::Up);
        let east = upper.relative(Direction::East);
        let new = block("cactus[age=0]");
        let mature = block("cactus[age=15]");
        let read = |at, state, cells: &rustc_hash::FxHashMap<_, _>, missing| {
            grow_cactus(at, state, |p| {
                (Some(p) != missing).then(|| cells.get(&p).copied().unwrap_or(BlockState::AIR))
            })
        };
        cells.insert(base.relative(Direction::Down), block("red_sand"));
        assert!(can_grow_without_daylight(new));
        assert!(!can_grow_naturally(new) && !can_fertilize(new));
        assert_eq!(
            read(base, new, &cells, None),
            Some((block("cactus[age=1]"), None))
        );
        assert_eq!(read(base, mature, &cells, Some(east)), None);
        cells.insert(east, block("stone"));
        assert_eq!(read(base, mature, &cells, None), None);
        cells.insert(east, block("lava"));
        assert_eq!(read(base, mature, &cells, None), None);
        cells.insert(east, block("water[level=2]"));
        assert_eq!(read(base, mature, &cells, None), Some((new, Some(new))));
        cells.insert(base, new);
        assert_eq!(read(upper, mature, &cells, None), Some((new, Some(new))));
        cells.insert(upper, new);
        assert_eq!(read(top, mature, &cells, None), None);
        cells.remove(&upper);
        cells.insert(base.relative(Direction::Down), block("dirt"));
        assert_eq!(read(base, new, &cells, None), None);
    }

    #[test]
    fn sugar_cane_ages_then_sprouts_once_and_requires_known_wet_support() {
        let root = BlockPos::new(15, 4, 0);
        let wet = root.offset(1, -1, 0);
        let soil = root.relative(Direction::Down);
        let tip = root.relative(Direction::Up);
        let above_tip = tip.relative(Direction::Up);
        let cane = block("sugar_cane");
        let sand = block("sand");
        let water = block("water[level=1]");
        let plan = |pos, age: &str, cells: &[(BlockPos, BlockState)]| {
            let state = cane.with("age", age).unwrap();
            grow_sugar_cane(pos, state, |p| {
                cells.iter().find(|(at, _)| *at == p).map(|(_, state)| *state)
            })
        };

        assert!(can_grow_without_daylight(cane));
        assert!(!can_grow_naturally(cane));
        assert!(!can_fertilize(cane));
        let base_open = [(tip, BlockState::AIR), (soil, sand), (wet, water)];
        for age in 0..15 {
            assert_eq!(
                plan(root, &age.to_string(), &base_open),
                Some((cane.with("age", &(age + 1).to_string()).unwrap(), None))
            );
        }
        assert_eq!(plan(root, "15", &base_open), Some((cane, Some(cane))));
        assert_eq!(plan(root, "15", &base_open[..2]), None);
        assert_eq!(plan(root, "15", &[(soil, sand), (wet, water)]), None);
        assert_eq!(
            plan(root, "15", &[(tip, water), (soil, sand), (wet, water)]),
            None
        );
        assert_eq!(
            plan(
                root,
                "15",
                &[(tip, BlockState::AIR), (soil, block("stone")), (wet, water)]
            ),
            None
        );
        assert_eq!(
            plan(
                tip,
                "15",
                &[
                    (above_tip, BlockState::AIR),
                    (root, cane),
                    (soil, sand),
                    (wet, water)
                ]
            ),
            Some((cane, Some(cane)))
        );
        assert_eq!(
            plan(
                above_tip,
                "15",
                &[
                    (above_tip.relative(Direction::Up), BlockState::AIR),
                    (tip, cane),
                    (root, cane)
                ]
            ),
            None
        );
    }

    #[test]
    fn ripe_fruit_uses_exact_facing_and_reverts_only_with_known_soil_and_missing_matching_fruit() {
        let farm = block("farmland");
        let dirt = block("coarse_dirt");
        let air = BlockState::AIR;
        for (stem, fruit, attached) in [
            ("melon_stem", "melon", "attached_melon_stem"),
            ("pumpkin_stem", "pumpkin", "attached_pumpkin_stem"),
        ] {
            let ripe = block(stem).with("age", "7").unwrap();
            for side in HORIZONTAL {
                let (grown, facing) = grow_stem_fruit(ripe, farm, side, air, dirt).unwrap();
                assert_eq!(grown, block(fruit));
                assert_eq!(facing, block(attached).with("facing", side.name()).unwrap());
                assert_eq!(attached_stem_facing(facing), Some(side));
                assert_eq!(repair_attached_stem(facing, Some(farm), Some(grown)), None);
                assert_eq!(repair_attached_stem(facing, Some(farm), Some(air)), Some(ripe));
                assert_eq!(repair_attached_stem(facing, Some(farm), None), None);
                assert_eq!(repair_attached_stem(facing, None, Some(air)), None);
                assert_eq!(repair_attached_stem(facing, Some(dirt), Some(grown)), Some(air));
                assert_eq!(grow_stem_fruit(ripe, farm, side, grown, dirt), None);
                assert_eq!(grow_stem_fruit(ripe, farm, side, air, block("sand")), None);
                assert_eq!(grow_stem_fruit(ripe, dirt, side, air, dirt), None);
                assert_eq!(grow_stem_fruit(block(stem), farm, side, air, dirt), None);
            }
            assert_eq!(grow_stem_fruit(ripe, farm, Direction::Up, air, dirt), None);
        }
    }

    #[test]
    fn sweet_berry_bone_meal_always_adds_one_on_immature_stages() {
        for age in 0..=3 {
            let berry = block(&format!("sweet_berry_bush[age={age}]"));
            let expected = (age < 3).then(|| block(&format!("sweet_berry_bush[age={}]", age + 1)));
            assert_eq!(can_fertilize(berry), age < 3);
            for roll in 2..=5 {
                assert_eq!(fertilize(berry, roll), expected);
            }
            assert_eq!(fertilize(berry, 6), None);
        }
    }

    #[test]
    fn sweet_berry_pick_resets_to_one_and_uses_one_uniform_draw_plus_maturity_bonus() {
        for age in 0..=3 {
            let berry = block(&format!("sweet_berry_bush[age={age}]"));
            assert_eq!(can_pick_sweet_berries(berry), age >= 2);
            for roll in 0..=1 {
                let expected =
                    (age >= 2).then(|| (block("sweet_berry_bush[age=1]"), age - 1 + i32::from(roll)));
                assert_eq!(pick_sweet_berries(berry, roll), expected);
            }
            assert_eq!(pick_sweet_berries(berry, 2), None);
        }
        assert_eq!(pick_sweet_berries(BlockState::AIR, 0), None);
        assert_eq!(pick_sweet_berries(BlockState(u16::MAX), 0), None);
    }

    #[test]
    fn sweet_berry_growth_advances_one_through_age_three_on_one_in_five_bright_attempts() {
        for age in 0..=3 {
            let berry = block(&format!("sweet_berry_bush[age={age}]"));
            let next = (age < 3).then(|| block(&format!("sweet_berry_bush[age={}]", age + 1)));
            assert_eq!(can_grow_naturally(berry), age < 3);
            assert!(!can_grow_without_daylight(berry));
            assert_eq!(natural_roll_bound(berry, 2), (age < 3).then_some(10));
            assert_eq!(natural_roll_bound(berry, u32::MAX), None);
            for soil in ["grass_block", "farmland", "coarse_dirt"] {
                assert_eq!(grow_naturally(berry, block(soil), Some(9), 0, 2), next);
                assert_eq!(grow_naturally(berry, block(soil), Some(15), 0, 2), next);
                assert_eq!(grow_naturally(berry, block(soil), Some(8), 0, 2), None);
                assert_eq!(grow_naturally(berry, block(soil), None, 0, 2), None);
                for roll in 1..10 {
                    assert_eq!(grow_naturally(berry, block(soil), Some(15), roll, 2), None);
                }
            }
            assert_eq!(grow_naturally(berry, block("sand"), Some(15), 0, 2), None);
        }
    }

    #[test]
    fn both_unattached_stems_receive_two_to_five_stages_bounded_at_seven() {
        for stem in ["melon_stem", "pumpkin_stem"] {
            for (age, age_name) in AGES.iter().enumerate() {
                let state = block(stem).with("age", age_name).unwrap();
                assert_eq!(can_fertilize(state), age < MAX_AGE);
                for increase in 2u8..=5 {
                    let expected_age = (age + usize::from(increase)).min(MAX_AGE);
                    let expected = (age < MAX_AGE).then(|| state.with("age", AGES[expected_age]).unwrap());
                    assert_eq!(fertilize(state, increase), expected);
                }
            }
        }
        for state in ["attached_melon_stem", "attached_pumpkin_stem", "melon", "pumpkin"] {
            assert_eq!(fertilize(block(state), 4), None);
        }
    }

    #[test]
    fn cocoa_natural_growth_accepts_wall_logs_and_one_in_five_without_light() {
        let home = BlockPos::new(0, 4, 0);
        let jungle = block("jungle_log");
        for facing in [
            Direction::North,
            Direction::South,
            Direction::East,
            Direction::West,
        ] {
            for age in 0..=2 {
                let state = block(&format!("cocoa[age={age},facing={}]", facing.name()));
                let next =
                    (age < 2).then(|| block(&format!("cocoa[age={},facing={}]", age + 1, facing.name())));
                assert_eq!(can_grow_without_daylight(state), age < 2);
                assert!(!can_grow_naturally(state));
                assert_eq!(
                    natural_support(state, home),
                    (age < 2).then_some(home.relative(facing))
                );
                assert_eq!(natural_roll_bound(state, 2), (age < 2).then_some(10));
                assert_eq!(grow_naturally(state, jungle, None, 0, 2), next);
                assert_eq!(grow_naturally(state, jungle, Some(0), 1, 2), None);
                assert_eq!(grow_naturally(state, block("oak_log"), None, 0, 2), None);
                assert_eq!(natural_roll_bound(state, u32::MAX), None);
            }
        }
    }

    #[test]
    fn exact_rolls_advance_all_ordinary_crops_and_clamp_at_seven() {
        for name in ["wheat", "carrots", "potatoes"] {
            let crop = block(name);
            for (age, &value) in AGES.iter().enumerate() {
                let state = crop.with("age", value).unwrap();
                assert_eq!(can_fertilize(state), age < MAX_AGE);
                for increase in 2u8..=5 {
                    let result = fertilize(state, increase);
                    let expected_age = (age + usize::from(increase)).min(MAX_AGE);
                    let expected = (age < MAX_AGE).then(|| crop.with("age", AGES[expected_age]).unwrap());
                    assert_eq!(result, expected, "{name} age {age}, roll {increase}");
                }
            }
        }
    }

    #[test]
    fn invalid_rolls_mature_and_unsupported_states_decline() {
        for increase in [0, 1, 6, u8::MAX] {
            assert_eq!(fertilize(block("wheat"), increase), None);
        }
        for state in [
            block("beetroots[age=3]"),
            block("nether_wart"),
            block("dandelion"),
            block("wheat[age=7]"),
            BlockState::AIR,
            BlockState(u16::MAX),
        ] {
            assert!(!can_fertilize(state));
            assert_eq!(fertilize(state, 5), None);
        }
    }

    #[test]
    fn cocoa_bone_meal_increases_one_stage_without_changing_facing() {
        for facing in ["north", "south", "east", "west"] {
            for age in 0..=2 {
                let state = block(&format!("cocoa[age={age},facing={facing}]"));
                for roll in 2..=5 {
                    let expected =
                        (age < 2).then(|| block(&format!("cocoa[age={},facing={facing}]", age + 1)));
                    assert_eq!(fertilize(state, roll), expected);
                }
            }
        }
        assert_eq!(fertilize(block("cocoa"), 1), None);
    }

    #[test]
    fn beetroot_bone_meal_accepts_one_noop_and_three_growth_rolls_at_each_immature_age() {
        for age in 0..3 {
            let state = block(&format!("beetroots[age={age}]"));
            let next = block(&format!("beetroots[age={}]", age + 1));
            assert!(can_fertilize(state));
            assert_eq!(fertilize(state, 2), Some(state));
            for roll in 3..=5 {
                assert_eq!(fertilize(state, roll), Some(next));
            }
        }
        let mature = block("beetroots[age=3]");
        assert!(!can_fertilize(mature));
        for roll in 2..=5 {
            assert_eq!(fertilize(mature, roll), None);
        }
    }

    #[test]
    fn natural_success_advances_exactly_one_with_farmland_and_known_bright_light() {
        for name in ["wheat", "carrots", "potatoes"] {
            let crop = block(name);
            for (age, &before) in AGES.iter().enumerate() {
                let state = crop.with("age", before).unwrap();
                for soil in ["farmland[moisture=0]", "farmland[moisture=7]"] {
                    for light in 9..=15 {
                        let after = AGES.get(age + 1).map(|&v| crop.with("age", v).unwrap());
                        assert_eq!(grow_naturally(state, block(soil), Some(light), 0, 4), after);
                    }
                }
            }
        }
        let wheat = block("wheat");
        assert_eq!(
            grow_naturally(wheat, block("farmland"), Some(9), 0, 1),
            wheat.with("age", "1")
        );
    }

    #[test]
    fn beetroot_natural_growth_advances_one_to_age_three() {
        let farmland = block("farmland");
        for age in 0..=3 {
            let state = block(&format!("beetroots[age={age}]"));
            assert_eq!(can_grow_naturally(state), age < 3);
            let expected = AGES
                .get(age + 1)
                .filter(|_| age < 3)
                .and_then(|next| state.with("age", next));
            for roll in 0..=1 {
                assert_eq!(grow_naturally(state, farmland, Some(9), roll, 1), expected);
            }
            assert_eq!(grow_naturally(state, farmland, Some(15), 2, 1), None);
            assert_eq!(grow_naturally(state, block("soul_sand"), Some(15), 0, 1), None);
            assert_eq!(grow_naturally(state, farmland, Some(8), 0, 1), None);
        }
    }

    #[test]
    fn beetroot_random_ticks_keep_exactly_two_thirds_of_the_base_chance() {
        let farmland = block("farmland");
        let beet = block("beetroots[age=1]");
        let wheat = block("wheat[age=1]");
        for base in [1, 4, 17] {
            for (crop, bound, wins) in [(beet, 3 * base, 2), (wheat, base, 1)] {
                assert_eq!(natural_roll_bound(crop, base), Some(bound));
                assert_eq!(
                    (0..bound)
                        .filter(|&roll| grow_naturally(crop, farmland, Some(15), roll, base).is_some())
                        .count(),
                    wins
                );
            }
        }
        assert_eq!(natural_roll_bound(beet, 0), None);
        assert_eq!(natural_roll_bound(beet, u32::MAX), None);
        assert_eq!(natural_roll_bound(wheat, u32::MAX), Some(u32::MAX));
        assert_eq!(natural_roll_bound(block("beetroots[age=3]"), 1), None);
    }

    #[test]
    fn wart_natural_growth_uses_exact_tenth_and_requires_soul_sand_regardless_of_light() {
        let sand = block("soul_sand");
        for age in 0..=3 {
            let state = block(&format!("nether_wart[age={age}]"));
            assert!(!can_grow_naturally(state));
            assert_eq!(can_grow_without_daylight(state), age < 3);
            assert!(!can_fertilize(state));
            let next = if age < 3 {
                state.with("age", AGES[age + 1])
            } else {
                None
            };
            for light in [None, Some(0), Some(8), Some(15)] {
                assert_eq!(grow_naturally(state, sand, light, 0, 1), next);
                for roll in 1..10 {
                    assert_eq!(grow_naturally(state, sand, light, roll, 1), None);
                }
            }
            for bad in ["soul_soil", "farmland", "netherrack", "air"] {
                assert_eq!(grow_naturally(state, block(bad), Some(15), 0, 1), None);
            }
            assert_eq!(grow_naturally(state, BlockState(u16::MAX), None, 0, 1), None);
        }
        let wart = block("nether_wart[age=2]");
        for base in [1, 4, 17] {
            assert_eq!(natural_roll_bound(wart, base), Some(10 * base));
            assert_eq!(
                (0..10 * base)
                    .filter(|&roll| grow_naturally(wart, sand, None, roll, base).is_some())
                    .count(),
                1
            );
        }
        assert_eq!(natural_roll_bound(wart, 0), None);
        assert_eq!(natural_roll_bound(wart, u32::MAX), None);
    }

    #[test]
    fn both_stems_naturally_grow_one_stage_to_seven_without_replacing_the_block() {
        let home = BlockPos::new(0, 3, 0);
        let farmland = block("farmland");
        for name in ["melon_stem", "pumpkin_stem"] {
            for (age, &value) in AGES.iter().enumerate() {
                let state = block(name).with("age", value).unwrap();
                let next = AGES.get(age + 1).and_then(|next_age| state.with("age", next_age));
                assert_eq!(can_grow_naturally(state), next.is_some());
                assert!(!can_grow_without_daylight(state));
                assert_eq!(
                    natural_support(state, home),
                    next.map(|_| home.relative(Direction::Down))
                );
                assert_eq!(natural_roll_bound(state, 4), next.map(|_| 4));
                assert_eq!(grow_naturally(state, farmland, Some(9), 0, 4), next);
                assert_eq!(grow_naturally(state, farmland, Some(8), 0, 4), None);
                assert_eq!(grow_naturally(state, farmland, None, 0, 4), None);
                assert_eq!(grow_naturally(state, farmland, Some(15), 1, 4), None);
                assert_eq!(grow_naturally(state, block("dirt"), Some(15), 0, 4), None);
            }
        }
        for id in ["attached_melon_stem", "attached_pumpkin_stem", "melon", "pumpkin"] {
            let state = block(id);
            assert!(!can_grow_naturally(state));
            assert_eq!(grow_naturally(state, farmland, Some(15), 0, 1), None);
        }
    }

    #[test]
    fn natural_attempt_rejects_bad_light_soil_crop_and_draw() {
        let age0 = block("carrots");
        let soil = block("farmland");
        for light in [None, Some(0), Some(8), Some(16), Some(u8::MAX)] {
            assert_eq!(grow_naturally(age0, soil, light, 0, 4), None);
        }
        for dirt in [
            BlockState::AIR,
            block("grass_block"),
            block("dirt"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(grow_naturally(age0, dirt, Some(15), 0, 4), None);
        }
        for state in [
            block("beetroots[age=3]"),
            block("nether_wart"),
            block("poppy"),
            BlockState(u16::MAX),
        ] {
            assert_eq!(grow_naturally(state, soil, Some(15), 0, 4), None);
        }
        for (roll, denominator) in [(0, 0), (1, 4), (3, 4), (4, 4), (u32::MAX, 4)] {
            assert_eq!(grow_naturally(age0, soil, Some(15), roll, denominator), None);
        }
    }
}
