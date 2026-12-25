//! Placement: where a held item puts its block and in which state, following vanilla's rules for
//! the block families (orientation, half and slab type, waterlogging, wall variants, two-part
//! blocks, stacking candles and the like).

use morecore_data::{BLOCKS, BlockState};
use morecore_types::{BlockPos, Direction};

use super::{BlockGetter, ItemBlock, holds_water, replaceable, sturdy};

use Direction::{Down, East, North, South, Up, West};

/// A right click on a block face with an item that places a block.
#[derive(Clone, Copy, Debug)]
pub struct PlaceContext {
    pub clicked: BlockPos,
    pub face: Direction,
    /// Hit point relative to the clicked block (each coordinate about 0..1).
    pub cursor: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub sneaking: bool,
    /// The lowest and highest y the player may build at.
    pub min_y: i32,
    pub max_y: i32,
}

impl PlaceContext {
    /// The horizontal direction the player faces (yaw 0 looks south, 90 west).
    pub fn horizontal_direction(&self) -> Direction {
        let quarter = (f64::from(self.yaw) / 90.0 + 0.5).floor() as i64;
        [South, West, North, East][quarter.rem_euclid(4) as usize]
    }

    fn look(&self) -> [f64; 3] {
        let (yaw, pitch) = (
            f64::from(self.yaw).to_radians(),
            f64::from(self.pitch).to_radians(),
        );
        [-yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()]
    }

    /// The direction closest to where the player looks, vertical ones included.
    pub fn nearest_looking_direction(&self) -> Direction {
        let [x, y, z] = self.look();
        let (h, dir) = if x.abs() > z.abs() {
            (x.abs(), if x > 0.0 { East } else { West })
        } else {
            (z.abs(), if z > 0.0 { South } else { North })
        };
        match (y.abs() > h, y > 0.0) {
            (true, true) => Up,
            (true, false) => Down,
            (false, _) => dir,
        }
    }

    /// The hit point in world coordinates.
    fn hit(&self) -> [f64; 3] {
        let c = self.clicked;
        [
            f64::from(c.x) + f64::from(self.cursor[0]),
            f64::from(c.y) + f64::from(self.cursor[1]),
            f64::from(c.z) + f64::from(self.cursor[2]),
        ]
    }

    /// Whether the hit point is in the upper half of the block at `pos`.
    fn upper_half(&self, pos: BlockPos) -> bool {
        self.hit()[1] - f64::from(pos.y) > 0.5
    }

    /// Bottom unless the click was on a bottom face or high on a side face (stairs, slabs).
    fn bottom_half(&self, pos: BlockPos) -> bool {
        self.face != Down && (self.face == Up || !self.upper_half(pos))
    }

    /// One of 16 rotation steps (standing signs, banners, heads) for the yaw plus `offset`.
    fn rotation_segment(&self, offset: f32) -> u8 {
        ((f64::from(self.yaw + offset) / 22.5 + 0.5).floor() as i64).rem_euclid(16) as u8
    }

    /// The rotation step of a horizontal direction (south 0, west 4, north 8, east 12).
    fn direction_segment(dir: Direction) -> u8 {
        match dir {
            South => 0,
            West => 4,
            North => 8,
            _ => 12,
        }
    }

    fn in_height(&self, pos: BlockPos) -> bool {
        (self.min_y..=self.max_y).contains(&pos.y)
    }
}

/// The blocks a placement sets, the main block first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub parts: Vec<(BlockPos, BlockState)>,
}

/// Where and what `item` places for the click `ctx`, or `None` if it places nothing there.
pub fn place(world: &mut impl BlockGetter, item: ItemBlock, ctx: &PlaceContext) -> Option<Placement> {
    place_inner(world, item, ctx, false)
}

/// Scoped creative placement with the optional native soil checks.
pub(in crate::game) fn place_with_crop_soil(
    world: &mut impl BlockGetter,
    item: ItemBlock,
    ctx: &PlaceContext,
) -> Option<Placement> {
    place_inner(world, item, ctx, true)
}

fn place_inner(
    world: &mut impl BlockGetter,
    item: ItemBlock,
    ctx: &PlaceContext,
    crop_soil: bool,
) -> Option<Placement> {
    let clicked_state = world.block(ctx.clicked);
    let replace_clicked = can_replace(clicked_state, item, ctx, ctx.clicked, true);
    let target = if replace_clicked {
        ctx.clicked
    } else {
        ctx.clicked.relative(ctx.face)
    };
    if !ctx.in_height(target) {
        return None;
    }
    let existing = world.block(target);
    if !replace_clicked && !can_replace(existing, item, ctx, target, false) {
        return None;
    }
    let state = match item {
        ItemBlock::Block(block) => block_state(world, block, ctx, target, existing, None, crop_soil)?,
        ItemBlock::StandingOrWall { standing, wall } => {
            standing_or_wall(world, standing, wall, ctx, target, existing)?
        }
    };
    let mut parts = vec![(target, state)];
    if pale_hanging_moss(state) {
        let above = target.relative(Up);
        if ctx.in_height(above) {
            let previous = world.block(above);
            if pale_hanging_moss(previous) && previous.get("tip") == Some("true") {
                parts.push((above, set(previous, "tip", "false")));
            }
        }
        let below = target.relative(Down);
        if ctx.in_height(below) && pale_hanging_moss(world.block(below)) {
            parts[0].1 = set(state, "tip", "false");
        }
    }
    match second_part(world, item, ctx, target, state) {
        SecondPart::None => {}
        SecondPart::At(pos, s) => parts.push((pos, s)),
        SecondPart::NoRoom => return None,
    }
    Some(Placement { parts })
}

fn same_item(existing: BlockState, item: ItemBlock) -> bool {
    let id = existing.block_id();
    match item {
        ItemBlock::Block(b) => id == b,
        ItemBlock::StandingOrWall { standing, wall } => id == standing || id == wall,
    }
}

fn number(state: BlockState, prop: &str) -> Option<u8> {
    state.get(prop).and_then(|v| v.parse().ok())
}

/// Properties of blocks that hold up to four of themselves (candles, sea pickles…).
const STACK_PROPS: [&str; 5] = ["candles", "pickles", "eggs", "flower_amount", "segment_amount"];

fn stack_count(state: BlockState) -> Option<(&'static str, u8)> {
    STACK_PROPS.iter().find_map(|p| number(state, p).map(|n| (*p, n)))
}

fn is_slab(state: BlockState) -> bool {
    state
        .block()
        .props()
        .any(|p| p.name == "type" && p.values.contains(&"double"))
}

/// Blocks that cover faces of their neighbours, one property per face.
fn is_multiface(state: BlockState) -> bool {
    matches!(
        state.block().name,
        "vine" | "glow_lichen" | "sculk_vein" | "resin_clump"
    )
}

fn has_free_face(state: BlockState) -> bool {
    Direction::ALL
        .iter()
        .any(|d| state.get(d.name()) == Some("false"))
}

/// Whether placing `item` may replace `existing` at `pos` (`clicked_on`: it is the clicked block).
fn can_replace(
    existing: BlockState,
    item: ItemBlock,
    ctx: &PlaceContext,
    pos: BlockPos,
    clicked_on: bool,
) -> bool {
    let same = same_item(existing, item);
    if same && is_slab(existing) {
        // A slab merges into a double slab from its open side.
        return match existing.get("type") {
            Some("double") => false,
            _ if !clicked_on => true,
            Some("bottom") => ctx.face == Up || (ctx.upper_half(pos) && ctx.face.is_horizontal()),
            _ => ctx.face == Down || (!ctx.upper_half(pos) && ctx.face.is_horizontal()),
        };
    }
    if existing.block().name == "snow" {
        let layers = number(existing, "layers").unwrap_or(1);
        return if same && layers < 8 {
            !clicked_on || ctx.face == Up
        } else {
            layers == 1
        };
    }
    if same && !ctx.sneaking && stack_count(existing).is_some_and(|(_, n)| n < 4) {
        return true;
    }
    if same && is_multiface(existing) {
        return has_free_face(existing);
    }
    replaceable(existing) && !same
}

/// How a horizontally facing block turns when placed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Facing {
    /// The way the player faces (stairs, doors, beds, fence gates, campfires).
    AlongPlayer,
    /// Towards the player (furnaces, chests and most others).
    TowardsPlayer,
    /// 90° clockwise from the player's direction (anvils).
    Clockwise,
}

fn horizontal_facing_rule(name: &str) -> Facing {
    if name.ends_with("_stairs")
        || name.ends_with("_door")
        || name.ends_with("_bed")
        || name.ends_with("_fence_gate")
        || name.ends_with("campfire")
        || name == "calibrated_sculk_sensor"
    {
        Facing::AlongPlayer
    } else if name.ends_with("anvil") {
        Facing::Clockwise
    } else {
        Facing::TowardsPlayer
    }
}

fn set(state: BlockState, prop: &str, value: &str) -> BlockState {
    state.with(prop, value).unwrap_or(state)
}

fn prop_values(state: BlockState, prop: &str) -> &'static [&'static str] {
    state
        .block()
        .props()
        .find(|p| p.name == prop)
        .map_or(&[], |p| p.values)
}

fn has_prop(state: BlockState, prop: &str) -> bool {
    !prop_values(state, prop).is_empty()
}

fn sturdy_at(world: &mut impl BlockGetter, pos: BlockPos) -> bool {
    sturdy(world.block(pos))
}

/// Blocks without a collision box that still stand on their own.
const FREE_STANDING: &[&str] = &[
    "cobweb",
    "light",
    "structure_void",
    "tripwire",
    "fire",
    "soul_fire",
    "powder_snow",
];

/// Blocks that hang from the block above (or from more of themselves).
const HANGING: &[&str] = &["hanging_roots", "cave_vines", "weeping_vines"];

/// Blocks with a collision box that must stand on a floor.
fn needs_floor_despite_collision(name: &str) -> bool {
    name.ends_with("_carpet")
        || name.ends_with("_door")
        || matches!(name, "repeater" | "comparator" | "cake" | "redstone_wire")
}

/// The state `block` takes at `target`; `wall` is the side a wall variant faces.
fn block_state(
    world: &mut impl BlockGetter,
    block: u16,
    ctx: &PlaceContext,
    target: BlockPos,
    existing: BlockState,
    wall: Option<Direction>,
    crop_soil: bool,
) -> Option<BlockState> {
    let info = &BLOCKS[usize::from(block)];
    let name = info.name;
    let mut s = BlockState(info.default_state);

    if name == "snow" {
        let below = world.block(target.relative(Down));
        if !snow_layer_supported(below) {
            return None;
        }
        if existing.block_id() == block {
            let layers = number(existing, "layers").unwrap_or(1);
            s = set(existing, "layers", &(layers + 1).min(8).to_string());
        }
        return Some(s);
    }

    if name == "pale_hanging_moss" {
        return pale_hanging_moss_ceiling(world.block(target.relative(Up))).then_some(s);
    }

    if name == "spore_blossom" {
        return (existing.is_valid()
            && existing.block().name != "water"
            && !holds_water(existing)
            && spore_blossom_ceiling(world.block(target.relative(Up))))
        .then_some(s);
    }

    // A regular floor candle, including a new candle in an existing stack,
    // needs support at the center of the upper face. Candle cakes differ.
    let floor_candle = name == "candle" || name.ends_with("_candle");
    if floor_candle && !lantern_support(world.block(target.relative(Down)), Up) {
        return None;
    }

    let sea_pickle = name == "sea_pickle";
    if sea_pickle {
        let below = world.block(target.relative(Down));
        if !below.is_valid()
            || !sea_pickle_known_floor(below)
                .unwrap_or_else(|| below.block().name != "sea_pickle" && sturdy(below))
        {
            return None;
        }
    }

    // Adding to the same block: slabs, snow layers, candles and the like, more multiface faces.
    if existing.block_id() == block {
        if is_slab(existing) {
            return Some(set(set(existing, "type", "double"), "waterlogged", "false"));
        }
        if let Some((prop, n)) = stack_count(existing) {
            return Some(set(existing, prop, &(n + 1).min(4).to_string()));
        }
        if is_multiface(existing) {
            s = existing;
        }
    }
    if has_prop(s, "waterlogged") && existing.block_id() != block {
        s = set(
            s,
            "waterlogged",
            if holds_water(existing) { "true" } else { "false" },
        );
    }

    if is_amethyst_growth(name) {
        let support = world.block(target.relative(ctx.face.opposite()));
        return button_or_lever_support(support, ctx.face).then(|| set(s, "facing", ctx.face.name()));
    }

    if is_slab(s) {
        s = set(s, "type", if ctx.bottom_half(target) { "bottom" } else { "top" });
    }
    if prop_values(s, "axis").len() == 3 {
        s = set(s, "axis", ctx.face.axis());
    }
    if prop_values(s, "half").contains(&"lower") {
        s = set(s, "half", "lower");
    }

    let player = ctx.horizontal_direction();
    if name.ends_with("_trapdoor") {
        // A replaceable clicked block (e.g. one snow layer) uses the
        // player's direction, even when the hit was on its side.
        if target != ctx.clicked && ctx.face.is_horizontal() {
            s = set(s, "facing", ctx.face.name());
            s = set(s, "half", if ctx.upper_half(target) { "top" } else { "bottom" });
        } else {
            s = set(s, "facing", player.opposite().name());
            s = set(s, "half", if ctx.face == Up { "bottom" } else { "top" });
        }
    } else if name.ends_with("_stairs") {
        s = set(s, "facing", player.name());
        s = set(s, "half", if ctx.bottom_half(target) { "bottom" } else { "top" });
    } else if prop_values(s, "face").contains(&"wall") {
        // Buttons, levers, grindstones: on the floor, on the ceiling or on the clicked wall.
        let (face, facing) = match ctx.face {
            Up => ("floor", player),
            Down => ("ceiling", player),
            side => ("wall", side),
        };
        if name != "grindstone" {
            let support = world.block(target.relative(ctx.face.opposite()));
            let attached = if name == "lever" || name.ends_with("_button") {
                button_or_lever_support(support, ctx.face)
            } else {
                sturdy(support)
            };
            if !attached {
                return None;
            }
        }
        s = set(set(s, "face", face), "facing", facing.name());
    } else if let Some(side) = wall {
        s = set(s, "facing", side.name());
    } else if name == "ladder" || name == "tripwire_hook" {
        let side = if ctx.face.is_horizontal() {
            ctx.face
        } else {
            player.opposite()
        };
        if !full_horizontal_support(world.block(target.relative(side.opposite())), side) {
            return None;
        }
        s = set(s, "facing", side.name());
    } else if name == "cocoa" {
        // Cocoa grows on the side of jungle logs and faces them.
        let log = ctx.face.opposite();
        let on_log =
            morecore_data::block_has_tag(world.block(target.relative(log)).block_id(), "jungle_logs");
        if !ctx.face.is_horizontal() || !on_log {
            return None;
        }
        s = set(s, "facing", log.name());
    } else if name == "bell" {
        let (attachment, facing) = bell_mount(world, target, ctx.face, player)?;
        s = set(set(s, "attachment", attachment), "facing", facing.name());
    } else if name == "hopper" {
        // Hoppers output into the clicked block, or down when placed on a floor or ceiling.
        let out = ctx.face.opposite();
        s = set(s, "facing", if out.is_horizontal() { out.name() } else { "down" });
    } else if has_prop(s, "facing") {
        let facing = if prop_values(s, "facing").contains(&"up") {
            six_way_facing(world, name, ctx, target)
        } else {
            match horizontal_facing_rule(name) {
                Facing::AlongPlayer => player,
                Facing::TowardsPlayer => player.opposite(),
                Facing::Clockwise => player.clockwise(),
            }
        };
        s = set(s, "facing", facing.name());
    }

    if name.ends_with("_door") {
        s = set(s, "hinge", door_hinge(world, ctx, target, player));
    }
    if has_prop(s, "rotation") {
        if name.ends_with("_hanging_sign") {
            // Hanging under a full face it hangs square to the world; on chains (sneaking, or
            // under something narrow) it turns freely.
            let attached = ctx.sneaking || !sturdy_at(world, target.relative(Up));
            let segment = if attached {
                ctx.rotation_segment(180.0)
            } else {
                PlaceContext::direction_segment(player.opposite())
            };
            s = set(s, "attached", if attached { "true" } else { "false" });
            s = set(s, "rotation", &segment.to_string());
        } else {
            // Heads look at the player; signs and banners show their front to the player.
            let offset = if name.ends_with("_skull") || name.ends_with("_head") {
                0.0
            } else {
                180.0
            };
            s = set(s, "rotation", &ctx.rotation_segment(offset).to_string());
        }
    }
    if has_prop(s, "orientation") {
        // Crafters face the player; jigsaws face out of the clicked face.
        let (front, top) = if name == "jigsaw" {
            let top = if ctx.face.is_horizontal() {
                Up
            } else {
                player.opposite()
            };
            (ctx.face, top)
        } else {
            let front = ctx.nearest_looking_direction().opposite();
            let top = match front {
                Down => player.opposite(),
                Up => player,
                _ => Up,
            };
            (front, top)
        };
        s = set(s, "orientation", &format!("{}_{}", front.name(), top.name()));
    }
    if prop_values(s, "shape").contains(&"east_west") {
        // Rails run the way the player looks.
        s = set(
            s,
            "shape",
            if player.axis() == "x" {
                "east_west"
            } else {
                "north_south"
            },
        );
    }
    if has_prop(s, "persistent") {
        // Leaves placed by players never decay.
        s = set(s, "persistent", "true");
    }
    if name == "redstone_wire" {
        // A lone wire is drawn as a cross.
        for side in [North, South, East, West] {
            s = set(s, side.name(), "side");
        }
    }
    if name == "pointed_dripstone" {
        let up = match ctx.face {
            Up => true,
            Down => false,
            _ => ctx.pitch > 0.0,
        };
        s = set(s, "vertical_direction", if up { "up" } else { "down" });
        s = set(s, "thickness", "tip");
        let face = if up { Up } else { Down };
        let support = world.block(target.relative(face.opposite()));
        // Vanilla requires a full outward face. Our narrow shape knowledge
        // covers only slabs, stairs and chains; other existing supports
        // retain the prior collision approximation.
        return (support.is_valid()
            && !matches!(support.block().name, "chain" | "iron_chain")
            && button_or_lever_support(support, face))
        .then_some(s);
    }
    // The exact hanging-lantern families share the same centered mount.
    // Sea lanterns and carved-pumpkin lights remain ordinary full blocks.
    if is_known_lantern(s) {
        let hanging = match ctx.face {
            Down => true,
            Up => false,
            _ => ctx.pitch < 0.0,
        };
        s = set(s, "hanging", if hanging { "true" } else { "false" });
        let side = if hanging { Down } else { Up };
        let support = world.block(target.relative(side.opposite()));
        return lantern_support(support, side).then_some(s);
    }
    if is_multiface(s) {
        return multiface_state(world, s, ctx, target);
    }
    if matches!(name, "seagrass" | "kelp") && !holds_water(existing) {
        return None;
    }
    let attached = floor_candle
        || sea_pickle
        || wall.is_some()
        || prop_values(s, "face").contains(&"wall")
        || matches!(name, "ladder" | "tripwire_hook" | "cocoa");
    if crop_soil && name == "bamboo_sapling" {
        return isolated_bamboo_planting(world, target).then_some(s);
    }
    if crop_soil && name == "cactus" {
        return cactus_supported(world, target).then_some(s);
    }
    if crop_soil && name == "sugar_cane" {
        return sugar_cane_supported(world, target).then_some(s);
    }
    if crop_soil && super::crop_soil::applies_to(s) {
        let below = world.loaded_block(target.relative(Down))?;
        return (super::crop_soil::supports(s, below) == Some(true)).then_some(s);
    }
    if !attached && !supported(world, block, target) {
        return None;
    }
    Some(s)
}

/// FULL side faces of regular slabs and stairs for wall attachments. Other
/// block families keep their existing support behavior.
fn full_horizontal_support(support: BlockState, side: Direction) -> bool {
    if !support.is_valid() || !side.is_horizontal() {
        return false;
    }
    if is_slab(support) {
        return support.get("type") == Some("double");
    }
    if support.block().name.ends_with("_stairs") {
        let facing = support.get("facing");
        let Some(facing) = [North, South, East, West]
            .into_iter()
            .find(|d| Some(d.name()) == facing)
        else {
            return false;
        };
        return match support.get("shape") {
            Some("straight") => side == facing,
            Some("inner_left") => side == facing || side == facing.clockwise().opposite(),
            Some("inner_right") => side == facing || side == facing.clockwise(),
            _ => false,
        };
    }
    sturdy(support)
}

/// The full vertical face of a slab or stair is the solid base half,
/// regardless of step corner shape or whether the block is waterlogged.
fn button_or_lever_support(support: BlockState, side: Direction) -> bool {
    if side.is_horizontal() {
        return full_horizontal_support(support, side);
    }
    if !support.is_valid() {
        return false;
    }
    let half = if side == Up { "top" } else { "bottom" };
    if is_slab(support) {
        return matches!(support.get("type"), Some("double")) || support.get("type") == Some(half);
    }
    if support.block().name.ends_with("_stairs") {
        return support.get("half") == Some(half);
    }
    sturdy(support)
}

/// Center support for lanterns on known partial blocks. A vertical chain
/// reaches both faces with its center; horizontal chains reach neither.
fn lantern_support(support: BlockState, side: Direction) -> bool {
    if !support.is_valid() {
        return false;
    }
    let name = support.block().name;
    if matches!(name, "chain" | "iron_chain") {
        return support.get("axis") == Some("y");
    }
    if is_slab(support) || name.ends_with("_stairs") {
        return button_or_lever_support(support, side);
    }
    sturdy(support)
}

/// A chain can suspend a bell but offers no full face for its feet or brackets.
fn bell_full_support(support: BlockState, side: Direction) -> bool {
    support.is_valid()
        && !matches!(support.block().name, "chain" | "iron_chain")
        && button_or_lever_support(support, side)
}

/// A bell clicked vertically requires the chosen support: a full upper
/// floor face or centered ceiling underside. On a side it first tries
/// full faces on that axis, then the floor or (without a full floor) ceiling.
fn bell_mount(
    world: &mut impl BlockGetter,
    pos: BlockPos,
    clicked: Direction,
    player: Direction,
) -> Option<(&'static str, Direction)> {
    if clicked == Up {
        return bell_full_support(world.block(pos.relative(Down)), Up).then_some(("floor", player));
    }
    if clicked == Down {
        return lantern_support(world.block(pos.relative(Up)), Down).then_some(("ceiling", player));
    }
    let facing = clicked.opposite();
    if bell_full_support(world.block(pos.relative(facing)), clicked) {
        let both = bell_full_support(world.block(pos.relative(clicked)), facing);
        return Some((if both { "double_wall" } else { "single_wall" }, facing));
    }
    if bell_full_support(world.block(pos.relative(Down)), Up) {
        Some(("floor", facing))
    } else if lantern_support(world.block(pos.relative(Up)), Down) {
        Some(("ceiling", facing))
    } else {
        None
    }
}

/// The exact registered ordinary, soul and copper lantern families.
pub(super) fn is_known_lantern(lantern: BlockState) -> bool {
    lantern.is_valid()
        && matches!(
            lantern.block().name,
            "lantern"
                | "soul_lantern"
                | "copper_lantern"
                | "exposed_copper_lantern"
                | "weathered_copper_lantern"
                | "oxidized_copper_lantern"
                | "waxed_copper_lantern"
                | "waxed_exposed_copper_lantern"
                | "waxed_weathered_copper_lantern"
                | "waxed_oxidized_copper_lantern"
        )
}

/// Whether the named dry lantern is held by this known support face.
pub(in crate::game) fn dry_lantern_uses_support(
    lantern: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if !lantern.is_valid() || !support.is_valid() {
        return false;
    }
    let stands_on_face = matches!(
        (face, lantern.get("hanging")),
        (Up, Some("false")) | (Down, Some("true"))
    );
    let base = support.block().name;
    stands_on_face
        && is_known_lantern(lantern)
        && lantern.get("waterlogged") == Some("false")
        && (matches!(base, "stone" | "chain" | "iron_chain") || is_slab(support) || base.ends_with("_stairs"))
        && lantern_support(support, face)
}

/// Release the contained source only along the lantern's real mounting
/// face. Wet and dry lanterns use the same known centered support shapes.
pub(in crate::game) fn wet_lantern_after_support_loss(
    lantern: BlockState,
    support: BlockState,
    face: Direction,
) -> Option<BlockState> {
    if !lantern.is_valid()
        || lantern.get("waterlogged") != Some("true")
        || !dry_lantern_uses_support(lantern.with("waterlogged", "false")?, support, face)
    {
        return None;
    }
    BlockState::default_of("water").filter(|water| water.get("level") == Some("0"))
}

/// A dry floor candle only depends on the centered face immediately below.
pub(in crate::game) fn dry_floor_candle_uses_support(
    candle: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if face != Up || !candle.is_valid() || !support.is_valid() {
        return false;
    }
    let name = candle.block().name;
    let base = support.block().name;
    (name == "candle" || name.ends_with("_candle"))
        && candle.get("waterlogged") == Some("false")
        && (matches!(base, "stone" | "chain" | "iron_chain") || is_slab(support) || base.ends_with("_stairs"))
        && lantern_support(support, face)
}

/// A waterlogged floor candle leaves its exact contained source when the
/// same proved centered support as a dry candle disappears.
pub(in crate::game) fn wet_floor_candle_after_support_loss(
    candle: BlockState,
    support: BlockState,
    face: Direction,
) -> Option<BlockState> {
    (candle.is_valid()
        && candle.get("waterlogged") == Some("true")
        && candle
            .with("waterlogged", "false")
            .is_some_and(|dry| dry_floor_candle_uses_support(dry, support, face)))
    .then(|| BlockState::parse("water[level=0]"))
    .flatten()
}

/// A floor bell needs a full top face. For ceiling bells, a known
/// centered support also accepts a vertical chain.
pub(in crate::game) fn vertical_bell_uses_support(
    bell: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if !bell.is_valid() || bell.block().name != "bell" || !support.is_valid() {
        return false;
    }
    match (face, bell.get("attachment")) {
        (Up, Some("floor")) => known_full_attachment_face(support, Up),
        (Down, Some("ceiling")) => {
            (matches!(support.block().name, "chain" | "iron_chain")
                || known_full_attachment_face(support, Down))
                && lantern_support(support, Down)
        }
        _ => false,
    }
}

/// A single-wall bell faces toward its backing block. Only modeled
/// stone, slab and stair faces qualify for this bounded direct edit.
pub(in crate::game) fn single_wall_bell_uses_support(
    bell: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face.is_horizontal()
        && bell.is_valid()
        && bell.block().name == "bell"
        && bell.get("attachment") == Some("single_wall")
        && bell.get("facing") == Some(face.opposite().name())
        && known_full_attachment_face(support, face)
}

/// A single-wall bell adopts the second full support on its empty side
/// without changing orientation or powered state. Both known full outward
/// faces must be present; the new face is stone or a just-merged stone slab.
pub(in crate::game) fn single_wall_bell_after_support_gain(
    bell: BlockState,
    new_support: BlockState,
    backing: BlockState,
    from_support: Direction,
) -> Option<BlockState> {
    (from_support.is_horizontal()
        && bell.is_valid()
        && bell.block().name == "bell"
        && bell.get("attachment") == Some("single_wall")
        && bell.get("facing") == Some(from_support.name())
        && new_support.is_valid()
        && (new_support.block().name == "stone"
            || (new_support.block().name == "stone_slab"
                && new_support.get("type") == Some("double")
                && new_support.get("waterlogged") == Some("false")))
        && known_full_attachment_face(backing, from_support.opposite()))
    .then(|| bell.with("attachment", "double_wall"))
    .flatten()
}

/// A double-wall bell turns toward the surviving support on its axis.
/// Only loaded known full faces are modeled; callers check ownership and
/// that the opposite support does not change in this same edit.
pub(in crate::game) fn double_wall_bell_after_support_loss(
    bell: BlockState,
    removed: BlockState,
    remaining: BlockState,
    face: Direction,
) -> Option<BlockState> {
    if !face.is_horizontal()
        || !bell.is_valid()
        || bell.block().name != "bell"
        || bell.get("attachment") != Some("double_wall")
        || !matches!(bell.get("facing"), Some(dir) if dir == face.name() || dir == face.opposite().name())
        || !known_full_attachment_face(removed, face)
        || !known_full_attachment_face(remaining, face.opposite())
    {
        return None;
    }
    bell.with("attachment", "single_wall")?
        .with("facing", face.name())
}

/// A standing torch needs centered support on the face immediately below it.
/// Restrict detachment to exposed plain and soul torches on known shapes;
/// wall and redstone torches are separate mechanics.
pub(in crate::game) fn standing_torch_uses_support(
    torch: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if face != Up || !torch.is_valid() || !support.is_valid() {
        return false;
    }
    let base = support.block().name;
    matches!(torch.block().name, "torch" | "soul_torch")
        && (matches!(base, "stone" | "oak_planks" | "cobblestone")
            || is_slab(support)
            || base.ends_with("_stairs"))
        && button_or_lever_support(support, face)
}

/// Full attachment faces for the subset of well-understood support blocks.
pub(in crate::game) fn known_full_attachment_face(support: BlockState, face: Direction) -> bool {
    if !support.is_valid() {
        return false;
    }
    let base = support.block().name;
    (base == "stone" || is_slab(support) || base.ends_with("_stairs"))
        && button_or_lever_support(support, face)
}

/// Get the outward face supporting an inactive lever or button. Powered
/// devices and their scheduled updates are deliberately out of scope.
pub(in crate::game) fn inactive_switch_uses_face(state: BlockState, face: Direction) -> bool {
    if !state.is_valid()
        || !(matches!(
            state.block().name,
            "lever" | "stone_button" | "polished_blackstone_button"
        ) || morecore_data::block_has_tag(state.block_id(), "wooden_buttons"))
        || state.get("powered") != Some("false")
    {
        return false;
    }
    match state.get("face") {
        Some("floor") => face == Up,
        Some("ceiling") => face == Down,
        Some("wall") => face.is_horizontal() && state.get("facing") == Some(face.name()),
        _ => false,
    }
}

/// Powered timed buttons retain their exact attachment on known stone or a
/// dry stone slab with a full face. Permanent switches are separate.
pub(in crate::game) fn powered_button_uses_known_face(
    state: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    state.is_valid()
        && support.is_valid()
        && matches!(support.block().name, "stone" | "stone_slab")
        && support.get("waterlogged") != Some("true")
        && known_full_attachment_face(support, face)
        && super::toggle_use::press_button(state) == Some(super::toggle_use::ButtonPress::AlreadyPowered)
        && state
            .with("powered", "false")
            .is_some_and(|dry| inactive_switch_uses_face(dry, face))
}

/// A powered lever requires the same exact face as an inactive lever.
pub(in crate::game) fn powered_lever_uses_stone_face(
    state: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    state.is_valid()
        && support.is_valid()
        && support.block().name == "stone"
        && state.block().name == "lever"
        && state.get("powered") == Some("true")
        && state
            .with("powered", "false")
            .is_some_and(|off| inactive_switch_uses_face(off, face))
}

pub(in crate::game) fn wall_torch_uses_face(torch: BlockState, face: Direction) -> bool {
    torch.is_valid()
        && face.is_horizontal()
        && matches!(torch.block().name, "wall_torch" | "soul_wall_torch")
        && torch.get("facing") == Some(face.name())
}

/// A dry ladder faces away from the single wall face that supports it.
pub(in crate::game) fn dry_ladder_uses_face(ladder: BlockState, face: Direction) -> bool {
    ladder.is_valid()
        && face.is_horizontal()
        && ladder.block().name == "ladder"
        && ladder.get("facing") == Some(face.name())
        && ladder.get("waterlogged") == Some("false")
}

pub(in crate::game) fn known_wet_ladder_support(support: BlockState) -> bool {
    support.is_valid()
        && (matches!(support.block().name, "stone" | "polished_andesite")
            || (support.block().name == "stone_slab"
                && support.get("type") == Some("double")
                && support.get("waterlogged") == Some("false")))
}

/// A waterlogged ladder on a known full backing face leaves its contained
/// source behind. Facing must match the direction from the broken backing.
pub(in crate::game) fn wet_ladder_after_support_loss(
    ladder: BlockState,
    support: BlockState,
    out: Direction,
) -> Option<BlockState> {
    if !ladder.is_valid()
        || ladder.get("waterlogged") != Some("true")
        || !known_wet_ladder_support(support)
        || !dry_ladder_uses_face(ladder.with("waterlogged", "false")?, out)
    {
        return None;
    }
    BlockState::default_of("water").filter(|water| water.get("level") == Some("0"))
}

/// A dry wall sign points away from its backing block. Hanging signs
/// have separate orientation rules and are intentionally excluded.
pub(in crate::game) fn dry_wall_sign_uses_face(sign: BlockState, face: Direction) -> bool {
    sign.is_valid()
        && face.is_horizontal()
        && sign.block().name.ends_with("_wall_sign")
        && sign.get("facing") == Some(face.name())
        && sign.get("waterlogged") == Some("false")
}

/// An isolated hook faces away from the support it needs. Hooks connected
/// to an active line need wire/neighbor updates outside this direct edit.
pub(in crate::game) fn isolated_tripwire_hook_uses_face(hook: BlockState, face: Direction) -> bool {
    face.is_horizontal()
        && hook.is_valid()
        && hook.block().name == "tripwire_hook"
        && hook.get("facing") == Some(face.name())
        && hook.get("attached") == Some("false")
        && hook.get("powered") == Some("false")
}

fn is_rail_name(name: &str) -> bool {
    matches!(name, "rail" | "powered_rail" | "detector_rail" | "activator_rail")
}

/// Rails need a rigid perimeter, not just central support. On known
/// slab/stair shapes the full top and rigid perimeter tests agree.
pub(super) fn known_rail_floor(support: BlockState) -> Option<bool> {
    if !support.is_valid() {
        return None;
    }
    let name = support.block().name;
    if matches!(name, "chain" | "iron_chain") {
        return Some(false);
    }
    if name == "stone" || is_slab(support) || name.ends_with("_stairs") {
        return Some(button_or_lever_support(support, Up));
    }
    None
}

/// Plain dust directly above exact stone or dry stone slab with a full
/// upper face loses that known support regardless of signal strength.
pub(in crate::game) fn dust_uses_known_floor(wire: BlockState, support: BlockState, face: Direction) -> bool {
    face == Up
        && wire.is_valid()
        && support.is_valid()
        && wire.block().name == "redstone_wire"
        && (support.block().name == "stone"
            || (support.block().name == "stone_slab"
                && support.get("waterlogged") == Some("false")
                && matches!(support.get("type"), Some("top" | "double"))))
}

/// Only exact solid stone and a dry stone slab with a rigid full upper
/// face are covered when retiring a repeater or comparator after a floor edit.
pub(in crate::game) fn diode_uses_stone_floor(
    diode: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face == Up
        && diode.is_valid()
        && support.is_valid()
        && (support.block().name == "stone"
            || (support.block().name == "stone_slab"
                && support.get("waterlogged") == Some("false")
                && matches!(support.get("type"), Some("top" | "double"))))
        && matches!(diode.block().name, "repeater" | "comparator")
}

/// A dry flat rail uses a known rigid floor. No adjacent track may exist at
/// any of the three connection heights. Only the powered/activator rail
/// experiment allows removing a powered rail from exact stone; no slopes or water.
pub(in crate::game) fn isolated_rail_uses_floor(
    rail: BlockState,
    support: BlockState,
    face: Direction,
    allow_powered: bool,
    mut neighbor: impl FnMut(Direction, i32) -> Option<BlockState>,
) -> bool {
    face == Up
        && rail.is_valid()
        && support.is_valid()
        && is_rail_name(rail.block().name)
        && (rail.block().name == "rail"
            || rail.get("powered") == Some("false")
            || (allow_powered
                && matches!(rail.block().name, "powered_rail" | "activator_rail")
                && support.block().name == "stone"))
        && known_rail_floor(support) == Some(true)
        && matches!(
            rail.get("shape"),
            Some("north_south" | "east_west" | "north_east" | "north_west" | "south_east" | "south_west")
        )
        && rail.get("waterlogged") == Some("false")
        && [North, South, East, West].into_iter().all(|side| {
            (-1..=1).all(|dy| {
                neighbor(side, dy).is_some_and(|state| state.is_valid() && !is_rail_name(state.block().name))
            })
        })
}

/// A simple waterlogged rail losing a known rigid floor leaves its source.
pub(in crate::game) fn wet_rail_after_floor_loss(
    rail: BlockState,
    support: BlockState,
    face: Direction,
    neighbor: impl FnMut(Direction, i32) -> Option<BlockState>,
) -> Option<BlockState> {
    if !rail.is_valid() || rail.get("waterlogged") != Some("true") {
        return None;
    }
    match rail.block().name {
        "rail" => {}
        "detector_rail"
            if support.is_valid()
                && support.block().name == "stone"
                && rail.get("powered") == Some("false") => {}
        _ => return None,
    }
    let dry = rail.with("waterlogged", "false")?;
    isolated_rail_uses_floor(dry, support, face, false, neighbor)
        .then(|| BlockState::parse("water[level=0]"))
        .flatten()
}

/// An exact known horizontal backing face can peel a vine under open air.
/// A vine above can relay lateral attachment, so do not edit under a cover.
pub(in crate::game) fn dry_vine_after_support_loss(
    vine: BlockState,
    backing: BlockState,
    above: Option<BlockState>,
    out: Direction,
) -> Option<BlockState> {
    if !out.is_horizontal()
        || !vine.is_valid()
        || vine.block().name != "vine"
        || vine.get("up") != Some("false")
        || !backing.is_valid()
        || backing.block().name != "stone"
        || !above.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    let lost = out.opposite().name();
    if vine.get(lost) != Some("true") {
        return None;
    }
    let next = vine.with(lost, "false")?;
    Some(
        if [North, East, South, West]
            .into_iter()
            .any(|side| next.get(side.name()) == Some("true"))
        {
            next
        } else {
            BlockState::AIR
        },
    )
}

/// Peel the up face after direct loss of its stone ceiling. Keep lateral
/// faces only with known exact stone backing (no dangling daughter scan).
pub(in crate::game) fn dry_vine_after_ceiling_loss(
    vine: BlockState,
    ceiling: BlockState,
    mut backing: impl FnMut(Direction) -> Option<BlockState>,
) -> Option<BlockState> {
    if !vine.is_valid()
        || vine.block().name != "vine"
        || vine.get("up") != Some("true")
        || !ceiling.is_valid()
        || ceiling.block().name != "stone"
    {
        return None;
    }
    let mut has_side = false;
    for side in [North, East, South, West] {
        match vine.get(side.name()) {
            Some("false") => {}
            Some("true") if backing(side).is_some_and(|b| b.is_valid() && b.block().name == "stone") => {
                has_side = true;
            }
            _ => return None,
        }
    }
    if has_side {
        vine.with("up", "false")
    } else {
        Some(BlockState::AIR)
    }
}

/// A proved stone ceiling supplies the up attachment but cannot relay a
/// horizontal vine face. A direct loss of one matching side peels that side.
pub(in crate::game) fn dry_capped_vine_after_side_loss(
    vine: BlockState,
    backing: BlockState,
    above: Option<BlockState>,
    out: Direction,
) -> Option<BlockState> {
    if !vine.is_valid()
        || vine.block().name != "vine"
        || vine.get("up") != Some("true")
        || !out.is_horizontal()
        || !backing.is_valid()
        || backing.block().name != "stone"
        || !above.is_some_and(|s| s.is_valid() && s.block().name == "stone")
    {
        return None;
    }
    let lost = out.opposite().name();
    (vine.get(lost) == Some("true"))
        .then(|| vine.with(lost, "false"))
        .flatten()
}

/// A known multiface block loses only the face toward the removed backing.
/// A wet lichen or vein leaves its contained source when the final face disappears.
pub(in crate::game) fn multiface_after_support_loss(
    attachment: BlockState,
    support: BlockState,
    face: Direction,
) -> Option<BlockState> {
    if !attachment.is_valid()
        || !matches!(
            attachment.block().name,
            "glow_lichen" | "sculk_vein" | "resin_clump"
        )
        || (attachment.get("waterlogged") == Some("true") && attachment.block().name == "resin_clump")
        || !known_full_attachment_face(support, face)
    {
        return None;
    }
    let toward_support = face.opposite().name();
    if attachment.get(toward_support) != Some("true") {
        return None;
    }
    let next = attachment.with(toward_support, "false")?;
    Some(
        if Direction::ALL.iter().any(|d| next.get(d.name()) == Some("true")) {
            next
        } else if attachment.get("waterlogged") == Some("true") {
            BlockState::parse("water[level=0]")?
        } else {
            BlockState::AIR
        },
    )
}

fn pale_hanging_moss(state: BlockState) -> bool {
    state.is_valid() && state.block().name == "pale_hanging_moss"
}

/// Pale hanging moss requires a full lower face or another segment.
/// Known partial surfaces are treated by face, not by whether they collide.
fn pale_hanging_moss_ceiling(support: BlockState) -> bool {
    support.is_valid()
        && !matches!(support.block().name, "chain" | "iron_chain")
        && (pale_hanging_moss(support) || button_or_lever_support(support, Down))
}

/// The directly preceding moss segment becomes the new end after removal.
pub(in crate::game) fn pale_moss_tip_after_break(
    upper: BlockState,
    broken: BlockState,
) -> Option<BlockState> {
    (pale_hanging_moss(broken) && pale_hanging_moss(upper) && upper.get("tip") == Some("false"))
        .then(|| upper.with("tip", "true"))
        .flatten()
}

/// Prove the whole short contiguous strand before editing any dependent cell.
pub(in crate::game) fn pale_moss_column_below_break(
    support: BlockState,
    mut read_below: impl FnMut(i32) -> Option<BlockState>,
) -> Option<usize> {
    const MAX_STRAND: i32 = 4;
    if !pale_hanging_moss(support) && !known_full_attachment_face(support, Down) {
        return None;
    }
    for depth in 1..=MAX_STRAND + 1 {
        let below = read_below(depth).filter(|s| s.is_valid())?;
        if !pale_hanging_moss(below) {
            return (depth > 1).then_some((depth - 1) as usize);
        }
    }
    None
}

/// Direct Creative support loss covers one isolated dry upright tip.
pub(in crate::game) fn isolated_stalagmite_uses_floor(
    tip: BlockState,
    support: BlockState,
    face: Direction,
    above: impl FnOnce() -> Option<BlockState>,
) -> bool {
    face == Up
        && tip.is_valid()
        && tip.block().name == "pointed_dripstone"
        && tip.get("vertical_direction") == Some("up")
        && tip.get("thickness") == Some("tip")
        && tip.get("waterlogged") == Some("false")
        && known_full_attachment_face(support, face)
        && above().is_some_and(|s| s.is_valid() && s.block().name != "pointed_dripstone")
}

/// Remove only a dry unsupported single hanging tip, never a dripstone column.
pub(in crate::game) fn isolated_stalactite_uses_ceiling(
    tip: BlockState,
    support: BlockState,
    face: Direction,
    below: impl FnOnce() -> Option<BlockState>,
) -> bool {
    face == Down
        && tip.is_valid()
        && tip.block().name == "pointed_dripstone"
        && tip.get("vertical_direction") == Some("down")
        && tip.get("thickness") == Some("tip")
        && tip.get("waterlogged") == Some("false")
        && known_full_attachment_face(support, face)
        && below().is_some_and(|s| s.is_valid() && s.block().name != "pointed_dripstone")
}

/// A single submerged upright tip preserves the exact source on direct floor loss.
pub(in crate::game) fn wet_stalagmite_after_floor_loss(
    tip: BlockState,
    support: BlockState,
    face: Direction,
    above: impl FnOnce() -> Option<BlockState>,
) -> Option<BlockState> {
    if !tip.is_valid() || tip.block().name != "pointed_dripstone" || tip.get("waterlogged") != Some("true") {
        return None;
    }
    isolated_stalagmite_uses_floor(tip.with("waterlogged", "false")?, support, face, above)
        .then(|| super::remains_of(tip))
}

/// A spore blossom hangs from the center of the ceiling face, excluding
/// vanilla's unstable-bottom-center tag (notably fence gates).
fn spore_blossom_ceiling(support: BlockState) -> bool {
    support.is_valid()
        && !morecore_data::block_has_tag(support.block_id(), "unstable_bottom_center")
        && lantern_support(support, Down)
}

/// Direct loss is limited to the exact known subset of supported shapes.
pub(in crate::game) fn spore_blossom_uses_ceiling(
    blossom: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if face != Down || !blossom.is_valid() || blossom.block().name != "spore_blossom" || !support.is_valid() {
        return false;
    }
    let name = support.block().name;
    (matches!(name, "stone" | "chain" | "iron_chain") || is_slab(support) || name.ends_with("_stairs"))
        && spore_blossom_ceiling(support)
}

/// Pickles can use any collision patch reaching the upper face. The raised
/// portion of a bottom stair qualifies, but a bottom slab stops short.
fn sea_pickle_known_floor(support: BlockState) -> Option<bool> {
    if !support.is_valid() {
        return None;
    }
    let name = support.block().name;
    if matches!(name, "chain" | "iron_chain") {
        return Some(support.get("axis") == Some("y"));
    }
    if is_slab(support) {
        return Some(matches!(support.get("type"), Some("top" | "double")));
    }
    if matches!(name, "stone" | "dirt" | "sand" | "red_sand") || name.ends_with("_stairs") {
        return Some(true);
    }
    None
}

/// Narrow one-hop Creative update for dry pickles only: fluid ticks and
/// water replacement are handled separately from this attachment edit.
pub(in crate::game) fn dry_sea_pickle_uses_support(
    pickle: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face == Up
        && pickle.is_valid()
        && pickle.block().name == "sea_pickle"
        && pickle.get("waterlogged") == Some("false")
        && sea_pickle_known_floor(support) == Some(true)
}

/// A waterlogged pickle over a known valid floor restores a source if
/// an explicit direct break destroys that floor. No liquid scheduling.
pub(in crate::game) fn sea_pickle_after_wet_support_loss(
    pickle: BlockState,
    floor: BlockState,
) -> Option<BlockState> {
    if !pickle.is_valid()
        || pickle.block().name != "sea_pickle"
        || pickle.get("waterlogged") != Some("true")
        || sea_pickle_known_floor(floor) != Some(true)
    {
        return None;
    }
    BlockState::default_of("water").filter(|water| water.get("level") == Some("0"))
}

/// Banners check material solidity. The bounded update recognizes plain
/// stone in either orientation, plus cobblestone and dry double stone slabs
/// under floor banners.
pub(in crate::game) fn banner_uses_stone_support(
    banner: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if !banner.is_valid() || !support.is_valid() {
        return false;
    }
    let name = banner.block().name;
    let stone = support.block().name == "stone";
    if name.ends_with("_wall_banner") {
        stone && face.is_horizontal() && banner.get("facing") == Some(face.name())
    } else {
        face == Up
            && name.ends_with("_banner")
            && banner.get("rotation").is_some()
            && (stone
                || matches!(support.block().name, "cobblestone" | "mossy_cobblestone")
                || (support.block().name == "stone_slab"
                    && support.get("type") == Some("double")
                    && support.get("waterlogged") == Some("false")))
    }
}

/// A cake (even with a candle or missing slices) requires a solid block below.
pub(in crate::game) fn cake_uses_known_floor(cake: BlockState, support: BlockState, face: Direction) -> bool {
    face == Up
        && cake.is_valid()
        && support.is_valid()
        // Vanilla's CakeBlock and CandleCakeBlock both check material
        // solidity, not a fully covered face; lower stone slabs qualify.
        && (support.block().name == "stone"
            || (support.block().name == "stone_slab"
                && matches!(support.get("type"), Some("bottom" | "top" | "double"))
                && support.get("waterlogged") == Some("false")))
        && {
            let name = cake.block().name;
            name == "cake" || name == "candle_cake" || name.ends_with("_candle_cake")
        }
}

pub(super) fn is_amethyst_growth(name: &str) -> bool {
    matches!(
        name,
        "small_amethyst_bud" | "medium_amethyst_bud" | "large_amethyst_bud" | "amethyst_cluster"
    )
}

/// A dry amethyst growth faces away from the single sturdy face it rests on.
pub(in crate::game) fn dry_amethyst_uses_face(crystal: BlockState, face: Direction) -> bool {
    crystal.is_valid()
        && is_amethyst_growth(crystal.block().name)
        && crystal.get("facing") == Some(face.name())
        && crystal.get("waterlogged") == Some("false")
}

/// A waterlogged bud releases its existing source when a known dry full
/// backing face is removed, never on a side edit.
pub(in crate::game) fn wet_amethyst_after_full_face_loss(
    crystal: BlockState,
    backing: BlockState,
    face: Direction,
) -> Option<BlockState> {
    (known_full_attachment_face(backing, face)
        && backing.get("waterlogged") != Some("true")
        && crystal.is_valid()
        && is_amethyst_growth(crystal.block().name)
        && crystal.get("waterlogged") == Some("true")
        && crystal.get("facing") == Some(face.name()))
    .then(|| BlockState::parse("water[level=0]"))
    .flatten()
}

/// A dry standing sign is supported from below. Keep this detachment
/// subset on known full upper faces; wall and hanging signs differ.
pub(in crate::game) fn dry_standing_sign_uses_support(
    sign: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face == Up
        && sign.is_valid()
        && sign.block().name.ends_with("_sign")
        && sign.get("rotation").is_some()
        && sign.get("attached").is_none()
        && sign.get("waterlogged") == Some("false")
        && known_full_attachment_face(support, face)
}

/// Known partial-block family for an ordinary standing sign's rigid dry floor.
pub(in crate::game) fn known_wet_sign_slab_floor(support: BlockState) -> bool {
    support.is_valid()
        && support.block().name == "stone_slab"
        && matches!(support.get("type"), Some("top" | "double"))
        && support.get("waterlogged") == Some("false")
}

/// Retain the contained source when a wet sign loses a known direct support.
pub(in crate::game) fn wet_sign_after_stone_loss(
    sign: BlockState,
    support: BlockState,
    face: Direction,
) -> Option<BlockState> {
    (sign.is_valid()
        && support.is_valid()
        && sign.get("waterlogged") == Some("true")
        && sign.with("waterlogged", "false").is_some_and(|dry| {
            let stone = support.block().name == "stone";
            ((stone || known_wet_sign_slab_floor(support))
                && dry_standing_sign_uses_support(dry, support, face))
                || (stone && dry_wall_sign_uses_face(dry, face))
                || (stone
                    && face == Down
                    && dry.block().name.ends_with("_hanging_sign")
                    && dry.get("rotation").is_some()
                    && matches!(dry.get("attached"), Some("true" | "false")))
        }))
    .then(|| BlockState::parse("water[level=0]"))
    .flatten()
}

/// An ordinary moss carpet has a flat CarpetBlock footprint, not pale moss's
/// multi-face shape. Its floor can be any non-air block, even a non-solid one.
fn moss_carpet_floor(support: BlockState) -> bool {
    support.is_valid() && !support.is_air()
}

pub(in crate::game) fn moss_carpet_uses_support(
    carpet: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face == Up && carpet.is_valid() && carpet.block().name == "moss_carpet" && moss_carpet_floor(support)
}

/// A plain base pale-moss carpet needs a non-air floor. Wall-bearing
/// states are excluded from this one-hop edit because they can have upper parts.
pub(in crate::game) fn plain_pale_carpet_uses_floor(
    carpet: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face == Up
        && carpet.is_valid()
        && carpet.block().name == "pale_moss_carpet"
        && carpet.get("bottom") == Some("true")
        && [North, South, East, West]
            .into_iter()
            .all(|side| carpet.get(side.name()) == Some("none"))
        && moss_carpet_floor(support)
}

/// A low-sided base with no upper block can lose its own floor atomically.
pub(in crate::game) fn low_pale_carpet_uses_floor(
    carpet: BlockState,
    support: BlockState,
    face: Direction,
    cap: impl FnOnce() -> Option<BlockState>,
) -> bool {
    face == Up
        && simple_pale_carpet_base(carpet)
        && moss_carpet_floor(support)
        && cap().is_some_and(|s| s.is_valid() && s.is_air())
}

fn simple_pale_carpet_base(carpet: BlockState) -> bool {
    pale_carpet_base(carpet)
        && [North, South, East, West]
            .into_iter()
            .all(|side| matches!(carpet.get(side.name()), Some("none" | "low")))
}

fn pale_carpet_base(carpet: BlockState) -> bool {
    carpet.is_valid() && carpet.block().name == "pale_moss_carpet" && carpet.get("bottom") == Some("true")
}

/// Narrow vanilla-style side growth on a base ring of exact stone and air.
/// No upper sprig is placed, inferred, or removed.
pub(in crate::game) fn pale_moss_low_sides(
    carpet: BlockState,
    floor: Option<BlockState>,
    cap: Option<BlockState>,
    neighbors: [Option<BlockState>; 4],
) -> Option<BlockState> {
    if !pale_carpet_base(carpet)
        || !floor.is_some_and(moss_carpet_floor)
        || !cap.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    let mut next = carpet;
    for (side, nearby) in [North, East, South, West].into_iter().zip(neighbors) {
        let nearby = nearby.filter(|s| s.is_valid())?;
        let new = if nearby.block().name == "stone" {
            "low"
        } else if nearby.is_air() {
            "none"
        } else {
            return None;
        };
        next = next.with(side.name(), new)?;
    }
    (next != carpet).then_some(next)
}

/// A low base can grow one matching upper sprig only on exact stacked stone faces.
pub(in crate::game) fn pale_moss_bone_meal(
    base: BlockState,
    floor: Option<BlockState>,
    target: Option<BlockState>,
    lower_walls: [Option<BlockState>; 4],
    upper_walls: [Option<BlockState>; 4],
) -> Option<(BlockState, BlockState)> {
    if !simple_pale_carpet_base(base)
        || !floor.is_some_and(moss_carpet_floor)
        || !target.is_some_and(|s| s.is_valid() && s.is_air())
    {
        return None;
    }
    let mut lower = base;
    let mut upper = BlockState::default_of("pale_moss_carpet")?.with("bottom", "false")?;
    let mut placed = false;
    for ((side, lower_wall), upper_wall) in [North, East, South, West]
        .into_iter()
        .zip(lower_walls)
        .zip(upper_walls)
    {
        let known = |cell: Option<BlockState>| {
            let state = cell.filter(|s| s.is_valid())?;
            if state.block().name == "stone" {
                Some(true)
            } else if state.is_air() {
                Some(false)
            } else {
                None
            }
        };
        let attached = known(lower_wall)?;
        let taller = known(upper_wall)? && attached;
        let key = side.name();
        lower = lower.with(
            key,
            if taller {
                "tall"
            } else if attached {
                "low"
            } else {
                "none"
            },
        )?;
        upper = upper.with(key, if taller { "low" } else { "none" })?;
        placed |= taller;
    }
    placed.then_some((lower, upper))
}

/// Only matching tall lower faces and low upper faces form this bounded pair.
pub(in crate::game) fn pale_moss_topper_pair(base: BlockState, top: BlockState) -> bool {
    if !pale_carpet_base(base)
        || !top.is_valid()
        || top.block_id() != base.block_id()
        || top.get("bottom") != Some("false")
    {
        return false;
    }
    let mut joined = false;
    for side in [North, East, South, West] {
        let side = side.name();
        match (base.get(side), top.get(side)) {
            (Some("tall"), Some("low")) => joined = true,
            (Some("none" | "low"), Some("none")) => {}
            _ => return false,
        }
    }
    joined
}

/// Retire unsupported sides of a matching pair; never sprout a new face.
pub(in crate::game) fn pale_moss_pair_after_wall_loss(
    base: BlockState,
    top: BlockState,
    floor: Option<BlockState>,
    lower_walls: [Option<BlockState>; 4],
    upper_walls: [Option<BlockState>; 4],
) -> Option<(BlockState, BlockState)> {
    if !pale_moss_topper_pair(base, top) || !floor.is_some_and(moss_carpet_floor) {
        return None;
    }
    let mut lower = base;
    let mut upper = top;
    let mut remains = false;
    let wall = |s: Option<BlockState>| {
        let s = s.filter(|s| s.is_valid())?;
        if s.block().name == "stone" {
            Some(true)
        } else if s.is_air() {
            Some(false)
        } else {
            None
        }
    };
    for ((side, lo), hi) in [North, East, South, West]
        .into_iter()
        .zip(lower_walls)
        .zip(upper_walls)
    {
        let key = side.name();
        let lower_wall = wall(lo)?;
        let upper_wall = wall(hi)?;
        let tall = base.get(key) == Some("tall") && lower_wall && upper_wall;
        if !lower_wall {
            lower = lower.with(key, "none")?;
        } else if !tall && base.get(key) == Some("tall") {
            lower = lower.with(key, "low")?;
        }
        upper = upper.with(key, if tall { "low" } else { "none" })?;
        remains |= tall;
    }
    if !remains {
        upper = BlockState::AIR;
    }
    (lower != base || upper != top).then_some((lower, upper))
}

/// Wool carpets survive on any known non-air block directly beneath them.
/// Other carpet-like blocks have different neighbor rules.
pub(in crate::game) fn wool_carpet_uses_support(
    carpet: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    face == Up
        && carpet.is_valid()
        && support.is_valid()
        && !support.is_air()
        && morecore_data::block_has_tag(carpet.block_id(), "wool_carpets")
}

/// A pressure plate depends on the face immediately below. For these known
/// shapes, its centered upper support also covers the rigid-face cases.
pub(in crate::game) fn pressure_plate_uses_support(
    plate: BlockState,
    support: BlockState,
    face: Direction,
) -> bool {
    if face != Up
        || !(super::plate_state::is_plate(plate) || super::plate_state::weighted_power(plate).is_some())
        || !support.is_valid()
    {
        return false;
    }
    let base = support.block().name;
    (matches!(base, "stone" | "chain" | "iron_chain") || is_slab(support) || base.ends_with("_stairs"))
        && lantern_support(support, face)
}

/// Place only a standalone dry sapling on known substrate.
fn isolated_bamboo_planting(world: &impl BlockGetter, target: BlockPos) -> bool {
    world.loaded_block(target) == Some(BlockState::AIR)
        && world.loaded_block(target.relative(Up)) == Some(BlockState::AIR)
        && world.loaded_block(target.relative(Down)).is_some_and(|soil| {
            soil.is_valid()
                && (morecore_data::block_has_tag(soil.block_id(), "sand")
                    || morecore_data::block_has_tag(soil.block_id(), "dirt")
                    || matches!(soil.block().name, "gravel" | "suspicious_gravel"))
        })
}

/// Sugar cane may stack on itself; a base needs a dirt/sand substrate and
/// a wet horizontal neighbor at the substrate's height, not at cane height.
pub(in crate::game) fn sugar_cane_supported(world: &impl BlockGetter, target: BlockPos) -> bool {
    let base = target.relative(Down);
    let Some(soil) = world.loaded_block(base).filter(|s| s.is_valid()) else {
        return false;
    };
    soil.block().name == "sugar_cane"
        || ((morecore_data::block_has_tag(soil.block_id(), "sand")
            || morecore_data::block_has_tag(soil.block_id(), "dirt"))
            && [North, South, East, West].into_iter().any(|side| {
                world.loaded_block(base.relative(side)).is_some_and(|s| {
                    s.is_valid() && (matches!(s.block().name, "water" | "frosted_ice") || holds_water(s))
                })
            }))
}

fn cactus_substrate(state: BlockState) -> bool {
    state.is_valid()
        && (state.block().name == "cactus" || morecore_data::block_has_tag(state.block_id(), "sand"))
}

/// A newly obstructed lateral cell invalidates one exposed cactus on exact
/// sand, not a capped/stacked column or an unknown floor.
pub(in crate::game) fn isolated_cactus_loses_stone_clearance(
    cactus: BlockState,
    floor: Option<BlockState>,
    above: Option<BlockState>,
    beside: BlockState,
    face: Direction,
) -> bool {
    above.is_some_and(BlockState::is_air) && cactus_loses_stone_clearance(cactus, floor, beside, face)
}

/// A flower is a known cap, unlike a taller unsupported cactus structure.
pub(in crate::game) fn flowering_cactus_loses_stone_clearance(
    cactus: BlockState,
    floor: Option<BlockState>,
    above: Option<BlockState>,
    beside: BlockState,
    face: Direction,
) -> bool {
    above.is_some_and(|flower| flower.is_valid() && flower.block().name == "cactus_flower")
        && cactus_loses_stone_clearance(cactus, floor, beside, face)
}

fn cactus_loses_stone_clearance(
    cactus: BlockState,
    floor: Option<BlockState>,
    beside: BlockState,
    face: Direction,
) -> bool {
    face.is_horizontal()
        && cactus.is_valid()
        && cactus.block().name == "cactus"
        && beside.is_valid()
        && (beside.block().name == "stone"
            || (beside.block().name == "stone_slab"
                && matches!(beside.get("type"), Some("bottom" | "top" | "double"))
                && beside.get("waterlogged") == Some("false")))
        && floor.is_some_and(|floor| floor.is_valid() && matches!(floor.block().name, "sand" | "red_sand"))
}

/// A known cactus directly above a removed block loses its required substrate.
/// Java CactusBlock checks sand or another cactus below before it can survive.
pub(in crate::game) fn cactus_loses_substrate(
    plant: BlockState,
    before: BlockState,
    after: BlockState,
) -> bool {
    after.is_valid()
        && after.is_air()
        && cactus_substrate(before)
        && plant.is_valid()
        && plant.block().name == "cactus"
}

/// Conservative cactus subset: known air overhead and air/water on every
/// side. Other shapes are deliberately unclassified until exact solidity.
pub(in crate::game) fn cactus_supported(world: &impl BlockGetter, target: BlockPos) -> bool {
    let air = |s: BlockState| s.is_valid() && matches!(s.block().name, "air" | "cave_air" | "void_air");
    world
        .loaded_block(target.relative(Down))
        .is_some_and(cactus_substrate)
        && world.loaded_block(target.relative(Up)).is_some_and(air)
        && [North, South, East, West].into_iter().all(|side| {
            world
                .loaded_block(target.relative(side))
                .is_some_and(|s| air(s) || (s.is_valid() && s.block().name == "water"))
        })
}

/// Hanging roots need a full underside, not a center attachment like lanterns.
pub(in crate::game) fn hanging_root_support(above: BlockState) -> bool {
    if !above.is_valid() {
        return false;
    }
    let name = above.block().name;
    if matches!(name, "chain" | "iron_chain") {
        return false;
    }
    if is_slab(above) || name.ends_with("_stairs") {
        return button_or_lever_support(above, Down);
    }
    sturdy(above) || name == "hanging_roots"
}

/// Snow requires a full upper surface, with vanilla's specific overrides.
fn snow_layer_supported(below: BlockState) -> bool {
    if !below.is_valid() || morecore_data::block_has_tag(below.block_id(), "snow_layer_cannot_survive_on") {
        return false;
    }
    if morecore_data::block_has_tag(below.block_id(), "snow_layer_can_survive_on") {
        return true;
    }
    if below.block().name == "snow" {
        return below.get("layers") == Some("8");
    }
    button_or_lever_support(below, Up)
}

/// A single stack of snow layers may be detached from a known floor. Requiring
/// air above avoids removing a support for a second block without a cascade.
pub(in crate::game) fn isolated_snow_uses_floor(
    snow: BlockState,
    floor: BlockState,
    face: Direction,
    above: impl FnOnce() -> Option<BlockState>,
) -> bool {
    if face != Up || !snow.is_valid() || snow.block().name != "snow" || !floor.is_valid() {
        return false;
    }
    let base = floor.block().name;
    (matches!(base, "stone" | "snow")
        || is_slab(floor)
        || base.ends_with("_stairs")
        || morecore_data::block_has_tag(floor.block_id(), "snow_layer_can_survive_on"))
        && snow_layer_supported(floor)
        && above().is_some_and(BlockState::is_air)
}

/// Known dedicated snow support overrides; we do not infer general solid
/// geometry for a whole column from a successful single-layer placement.
pub(in crate::game) fn known_closed_snow_floor(floor: BlockState) -> bool {
    floor.is_valid()
        && (floor.block().name == "stone"
            || morecore_data::block_has_tag(floor.block_id(), "snow_layer_can_survive_on"))
        && snow_layer_supported(floor)
}

/// A closed two-block snow stack can retire atomically after the exact
/// known floor breaks; longer or unknown columns still remain out of scope.
pub(in crate::game) fn closed_snow_column_uses_floor(
    floor: BlockState,
    lower: BlockState,
    upper: BlockState,
    cap: Option<BlockState>,
) -> bool {
    known_closed_snow_floor(floor)
        && lower.is_valid()
        && lower.block().name == "snow"
        && lower.get("layers") == Some("8")
        && upper.is_valid()
        && upper.block().name == "snow"
        && cap.is_some_and(|state| state.is_valid() && state.is_air())
}

/// Whether a block that stands on a floor or hangs from a ceiling has something there.
fn supported(world: &mut impl BlockGetter, block: u16, target: BlockPos) -> bool {
    let info = &BLOCKS[usize::from(block)];
    let name = info.name;
    // Vines and the like hang from or grow on more of themselves (their `_plant` part included).
    let same_plant = |s: BlockState| {
        let other = s.block().name;
        s.block_id() == block || other.strip_suffix("_plant") == Some(name)
    };
    if HANGING.contains(&name) || name.ends_with("_hanging_sign") {
        let above = world.block(target.relative(Up));
        if name == "hanging_roots" {
            return hanging_root_support(above);
        }
        return sturdy(above) || same_plant(above);
    }
    if is_rail_name(name) {
        let below = world.block(target.relative(Down));
        return known_rail_floor(below).unwrap_or_else(|| below.is_valid() && sturdy(below));
    }
    if matches!(name, "moss_carpet" | "pale_moss_carpet") {
        return moss_carpet_floor(world.block(target.relative(Down)));
    }
    if name.ends_with("_pressure_plate") {
        let below = world.block(target.relative(Down));
        if below.is_valid()
            && (is_slab(below)
                || below.block().name.ends_with("_stairs")
                || matches!(below.block().name, "chain" | "iron_chain"))
        {
            // In these families, the centered upper support also covers every
            // case where vanilla's alternative rigid upper-face test succeeds.
            return lantern_support(below, Up);
        }
    }
    let needs_floor =
        (!info.has_collision() && !FREE_STANDING.contains(&name)) || needs_floor_despite_collision(name);
    if !needs_floor {
        return true;
    }
    let below = world.block(target.relative(Down));
    if matches!(name, "torch" | "soul_torch" | "redstone_torch")
        && below.is_valid()
        && (is_slab(below) || below.block().name.ends_with("_stairs"))
    {
        // For slabs and stairs only, a full upper face and vanilla's centered
        // torch support agree: even an inner bottom stair lacks a center quadrant.
        return button_or_lever_support(below, Up);
    }
    sturdy(below) || same_plant(below)
}

/// Facing of blocks that can face up and down too.
fn six_way_facing(
    world: &mut impl BlockGetter,
    name: &str,
    ctx: &PlaceContext,
    target: BlockPos,
) -> Direction {
    match name {
        // The face looks where the player looks; the output side faces the player.
        "observer" => ctx.nearest_looking_direction(),
        "end_rod" => {
            // An end rod put on the end of another one points the same way.
            let behind = world.block(target.relative(ctx.face.opposite()));
            if behind.block().name == "end_rod" && behind.get("facing") == Some(ctx.face.name()) {
                ctx.face.opposite()
            } else {
                ctx.face
            }
        }
        "lightning_rod" => ctx.face,
        n if n == "shulker_box" || n.ends_with("_shulker_box") => ctx.face,
        // Pistons, dispensers, droppers, barrels, command blocks: front towards the player.
        _ => ctx.nearest_looking_direction().opposite(),
    }
}

/// Vines, glow lichen and the like: cover the face of the clicked block (or of a block next to
/// the target in the player's direction, or above it).
fn multiface_state(
    world: &mut impl BlockGetter,
    s: BlockState,
    ctx: &PlaceContext,
    target: BlockPos,
) -> Option<BlockState> {
    for side in [ctx.face.opposite(), ctx.horizontal_direction(), Up] {
        if s.get(side.name()) != Some("false") {
            continue;
        }
        if sturdy_at(world, target.relative(side)) {
            return Some(set(s, side.name(), "true"));
        }
    }
    None
}

/// A wall hanging sign can carry the next hanging sign on either end of
/// its plank, but its front/back faces are reserved for reading or editing.
pub(in crate::game) fn wall_hanging_sign_end(sign: BlockState, side: Direction) -> bool {
    side.is_horizontal()
        && sign.is_valid()
        && sign.block().name.ends_with("_wall_hanging_sign")
        && match sign.get("facing") {
            Some("north" | "south") => side.axis() == "x",
            Some("east" | "west") => side.axis() == "z",
            _ => false,
        }
}

/// A dry wall hanging sign can use either plank end. Only a known
/// empty opposite side proves the remaining attachment is lost here.
pub(in crate::game) fn isolated_wall_hanging_sign_loses_support(
    sign: BlockState,
    broken: BlockState,
    other: BlockState,
    face: Direction,
) -> bool {
    wall_hanging_sign_end(sign, face)
        && sign.get("waterlogged") == Some("false")
        && (known_full_attachment_face(broken, face) || wall_hanging_sign_end(broken, face))
        && other.is_valid()
        && other.is_air()
}

/// A wet wall-hanging sign releases its contained source only if the
/// broken stone was an end support and the other end is known empty.
pub(in crate::game) fn wet_wall_hanging_sign_after_stone_loss(
    sign: BlockState,
    broken: BlockState,
    other: impl FnOnce() -> Option<BlockState>,
    face: Direction,
) -> Option<BlockState> {
    if !wall_hanging_sign_end(sign, face)
        || sign.get("waterlogged") != Some("true")
        || !broken.is_valid()
        || broken.block().name != "stone"
    {
        return None;
    }
    isolated_wall_hanging_sign_loses_support(sign.with("waterlogged", "false")?, broken, other()?, face)
        .then(|| BlockState::parse("water[level=0]"))
        .flatten()
}

/// Wall variant on a side face, standing variant on a floor; under a ceiling, the wall variant
/// against the block in front of the player if there is one. Hanging signs hang under ceilings.
fn standing_or_wall(
    world: &mut impl BlockGetter,
    standing: u16,
    wall: u16,
    ctx: &PlaceContext,
    target: BlockPos,
    existing: BlockState,
) -> Option<BlockState> {
    let name = BLOCKS[usize::from(standing)].name;
    if name.ends_with("_hanging_sign") {
        return match ctx.face {
            Down => block_state(world, standing, ctx, target, existing, None, false),
            Up => None,
            side => {
                // A wall hanging sign sticks out of the wall: its front is across the face,
                // turned away from the side the player looks to.
                let [x, _, z] = ctx.look();
                let across = if side.axis() == "z" {
                    if x > 0.0 { West } else { East }
                } else if z > 0.0 {
                    North
                } else {
                    South
                };
                let backing = world.block(target.relative(side.opposite()));
                let attached = if backing.is_valid() && backing.block().name.ends_with("_wall_hanging_sign") {
                    wall_hanging_sign_end(backing, side)
                } else {
                    full_horizontal_support(backing, side)
                };
                if !attached {
                    return None;
                }
                block_state(world, wall, ctx, target, existing, Some(across), false)
            }
        };
    }
    // Heads need nothing to hold them.
    let free = name.ends_with("_skull") || name.ends_with("_head");
    let full_face = matches!(name, "torch" | "soul_torch" | "redstone_torch");
    match ctx.face {
        Up => block_state(world, standing, ctx, target, existing, None, false),
        side if side.is_horizontal() => {
            if !free && !variant_wall_support(world, target, side, full_face) {
                return None;
            }
            block_state(world, wall, ctx, target, existing, Some(side), false)
        }
        _ => {
            let look = ctx.horizontal_direction();
            if free || variant_wall_support(world, target, look.opposite(), full_face) {
                block_state(world, wall, ctx, target, existing, Some(look.opposite()), false)
            } else {
                block_state(world, standing, ctx, target, existing, None, false)
            }
        }
    }
}

fn variant_wall_support(
    world: &mut impl BlockGetter,
    target: BlockPos,
    side: Direction,
    full_face: bool,
) -> bool {
    let support = world.block(target.relative(side.opposite()));
    if full_face {
        full_horizontal_support(support, side)
    } else {
        sturdy(support)
    }
}

/// A hinge counts full collision cubes, even translucent glass; known
/// partial blocks must not get the generic solid treatment.
fn door_hinge_full_cube(state: BlockState) -> bool {
    if !state.is_valid() {
        return false;
    }
    let name = state.block().name;
    if matches!(name, "glass" | "tinted_glass") || name.ends_with("_stained_glass") {
        return true;
    }
    if is_slab(state) {
        return state.get("type") == Some("double");
    }
    if name.ends_with("_door") || name.ends_with("_stairs") {
        return false;
    }
    sturdy(state) && !state.block().transparent()
}

/// Which side a door's hinge goes: away from a neighbouring door, towards walls, else by where
/// the door was clicked.
fn door_hinge(
    world: &mut impl BlockGetter,
    ctx: &PlaceContext,
    pos: BlockPos,
    facing: Direction,
) -> &'static str {
    let left = facing.clockwise().opposite();
    let right = facing.clockwise();
    let above = pos.relative(Up);
    let (l, la) = (world.block(pos.relative(left)), world.block(above.relative(left)));
    let (r, ra) = (
        world.block(pos.relative(right)),
        world.block(above.relative(right)),
    );
    let cubes = |blocks: [BlockState; 2]| blocks.into_iter().filter(|&s| door_hinge_full_cube(s)).count();
    let weight = cubes([r, ra]) as i32 - cubes([l, la]) as i32;
    let is_lower_door =
        |s: BlockState| s.is_valid() && s.block().name.ends_with("_door") && s.get("half") == Some("lower");
    let left_door = is_lower_door(l);
    let right_door = is_lower_door(r);
    if (left_door && !right_door) || weight > 0 {
        return "right";
    }
    if (right_door && !left_door) || weight < 0 {
        return "left";
    }
    let hit = ctx.hit();
    let (hx, hz) = (hit[0] - f64::from(pos.x), hit[2] - f64::from(pos.z));
    let [sx, _, sz] = facing.normal();
    let left_side =
        (sx >= 0 || hz >= 0.5) && (sx <= 0 || hz <= 0.5) && (sz >= 0 || hx <= 0.5) && (sz <= 0 || hx >= 0.5);
    if left_side { "left" } else { "right" }
}

enum SecondPart {
    /// A one-part block.
    None,
    At(BlockPos, BlockState),
    /// The second part does not fit: nothing is placed.
    NoRoom,
}

/// The upper half of doors and tall plants, the head of beds.
fn second_part(
    world: &mut impl BlockGetter,
    item: ItemBlock,
    ctx: &PlaceContext,
    target: BlockPos,
    state: BlockState,
) -> SecondPart {
    let (pos, other) = if state.get("half") == Some("lower") {
        (target.relative(Up), set(state, "half", "upper"))
    } else if state.get("part") == Some("foot") {
        let facing = Direction::ALL
            .into_iter()
            .find(|d| d.is_horizontal() && Some(d.name()) == state.get("facing"));
        match facing {
            Some(f) => (target.relative(f), set(state, "part", "head")),
            None => return SecondPart::NoRoom,
        }
    } else {
        return SecondPart::None;
    };
    let existing = world.block(pos);
    if !ctx.in_height(pos) || !can_replace(existing, item, ctx, pos, false) {
        return SecondPart::NoRoom;
    }
    let other = if has_prop(other, "waterlogged") {
        set(
            other,
            "waterlogged",
            if holds_water(existing) { "true" } else { "false" },
        )
    } else {
        other
    };
    SecondPart::At(pos, other)
}

#[cfg(test)]
mod soil_tests {
    use super::*;
    use morecore_data::item_by_name;

    #[test]
    fn exact_flowering_cactus_loses_clearance_only_to_known_stone_sides() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let cactus = block("cactus");
        let flower = Some(block("cactus_flower"));
        let sand = Some(block("red_sand"));
        let stone = block("stone");
        let wet_slab = block("stone_slab[type=bottom,waterlogged=true]");
        let dry_slab = block("stone_slab[type=bottom,waterlogged=false]");
        assert!(flowering_cactus_loses_stone_clearance(
            cactus, sand, flower, stone, East
        ));
        assert!(flowering_cactus_loses_stone_clearance(
            cactus, sand, flower, dry_slab, East
        ));
        assert!(!flowering_cactus_loses_stone_clearance(
            cactus, sand, flower, wet_slab, East
        ));
        assert!(!flowering_cactus_loses_stone_clearance(
            cactus, sand, flower, stone, Up
        ));
        assert!(!flowering_cactus_loses_stone_clearance(
            cactus, None, flower, stone, East
        ));
        assert!(!flowering_cactus_loses_stone_clearance(
            cactus,
            sand,
            Some(cactus),
            stone,
            East
        ));
        assert!(!flowering_cactus_loses_stone_clearance(
            cactus, sand, None, stone, East
        ));
    }

    #[test]
    fn wet_amethyst_on_known_full_dry_slab_and_stair_faces_restores_one_source() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let water = block("water[level=0]");
        for face in Direction::ALL {
            let wet = block(&format!(
                "amethyst_cluster[facing={},waterlogged=true]",
                face.name()
            ));
            for (support, accepted) in [
                ("stone_slab[type=double,waterlogged=false]", true),
                ("stone_slab[type=top,waterlogged=false]", face == Up),
                ("stone_slab[type=bottom,waterlogged=false]", face == Down),
                (
                    "oak_stairs[half=top,facing=north,shape=straight]",
                    matches!(face, Up | North),
                ),
                (
                    "oak_stairs[half=bottom,facing=north,shape=straight]",
                    matches!(face, Down | North),
                ),
                ("oak_slab[type=top,waterlogged=true]", false),
                ("iron_chain[axis=y]", false),
            ] {
                assert_eq!(
                    wet_amethyst_after_full_face_loss(wet, block(support), face),
                    accepted.then_some(water),
                    "{support} {face:?}",
                );
            }
        }
    }

    #[test]
    fn wet_amethyst_preserves_source_only_when_its_exact_stone_face_is_removed() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let water = block("water[level=0]");
        for name in [
            "small_amethyst_bud",
            "medium_amethyst_bud",
            "large_amethyst_bud",
            "amethyst_cluster",
        ] {
            for face in Direction::ALL {
                let crystal = block(&format!("{name}[facing={},waterlogged=true]", face.name()));
                for cut in Direction::ALL {
                    assert_eq!(
                        wet_amethyst_after_full_face_loss(crystal, block("stone"), cut),
                        (cut == face).then_some(water)
                    );
                }
                assert_eq!(
                    wet_amethyst_after_full_face_loss(
                        crystal.with("waterlogged", "false").unwrap(),
                        block("stone"),
                        face
                    ),
                    None
                );
                assert_eq!(
                    wet_amethyst_after_full_face_loss(crystal, block("stone_slab[type=double]"), face),
                    Some(water)
                );
            }
        }
        assert_eq!(
            wet_amethyst_after_full_face_loss(block("ladder[waterlogged=true]"), block("stone"), East),
            None
        );
        assert_eq!(
            wet_amethyst_after_full_face_loss(BlockState(u16::MAX), block("stone"), Up),
            None
        );
    }

    #[test]
    fn exact_stone_or_dry_full_upper_slab_supports_dust_at_all_powers() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let floor = block("stone");
        for power in 0..=15 {
            let dust = block(&format!("redstone_wire[power={power},north=up,south=side]"));
            for face in Direction::ALL {
                assert_eq!(dust_uses_known_floor(dust, floor, face), face == Up);
            }
            for half in ["bottom", "top", "double"] {
                let slab = block(&format!("stone_slab[type={half},waterlogged=false]"));
                for face in Direction::ALL {
                    assert_eq!(
                        dust_uses_known_floor(dust, slab, face),
                        face == Up && half != "bottom"
                    );
                }
            }
            assert!(!dust_uses_known_floor(
                dust,
                block("stone_slab[type=top,waterlogged=true]"),
                Up
            ));
            assert!(!dust_uses_known_floor(dust, BlockState(u16::MAX), Up));
        }
        assert!(!dust_uses_known_floor(block("repeater"), floor, Up));
        assert!(!dust_uses_known_floor(BlockState(u16::MAX), floor, Up));
    }

    #[test]
    fn exact_stone_floor_supports_both_diode_modes_but_not_sides() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        for name in ["repeater", "comparator"] {
            for power in ["true", "false"] {
                let diode = parse(&format!("{name}[facing=west,powered={power}]"));
                for side in Direction::ALL {
                    assert_eq!(diode_uses_stone_floor(diode, stone, side), side == Up);
                }
                for kind in ["top", "double"] {
                    let slab = parse(&format!("stone_slab[type={kind},waterlogged=false]"));
                    for face in Direction::ALL {
                        assert_eq!(diode_uses_stone_floor(diode, slab, face), face == Up);
                    }
                }
                for name in [
                    "stone_slab[type=bottom,waterlogged=false]",
                    "stone_slab[type=top,waterlogged=true]",
                    "oak_slab[type=top,waterlogged=false]",
                ] {
                    assert!(!diode_uses_stone_floor(diode, parse(name), Up));
                }
                assert!(!diode_uses_stone_floor(diode, BlockState(u16::MAX), Up));
            }
        }
        assert!(!diode_uses_stone_floor(parse("redstone_wire"), stone, Up));
        assert!(!diode_uses_stone_floor(BlockState(u16::MAX), stone, Up));
    }

    #[test]
    fn exact_dry_stone_slab_halves_are_lateral_cactus_blockers() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let cactus = parse("cactus[age=12]");
        let floor = Some(parse("red_sand"));
        let air = Some(BlockState::AIR);
        for half in ["bottom", "top", "double"] {
            let slab = parse(&format!("stone_slab[type={half},waterlogged=false]"));
            assert!(isolated_cactus_loses_stone_clearance(
                cactus, floor, air, slab, West
            ));
            assert!(!isolated_cactus_loses_stone_clearance(
                cactus, floor, air, slab, Up
            ));
            assert!(!isolated_cactus_loses_stone_clearance(
                cactus, floor, None, slab, West
            ));
        }
        let button = parse("stone_button[face=floor]");
        assert!(!isolated_cactus_loses_stone_clearance(
            cactus, floor, air, button, West
        ));
    }

    #[test]
    fn exact_lateral_stone_invalidates_only_exposed_single_cacti() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let cactus = block("cactus[age=12]");
        let sand = Some(block("red_sand"));
        let air = Some(BlockState::AIR);
        let stone = block("stone");
        for side in Direction::ALL {
            assert_eq!(
                isolated_cactus_loses_stone_clearance(cactus, sand, air, stone, side),
                side.is_horizontal()
            );
        }
        assert!(isolated_cactus_loses_stone_clearance(
            cactus,
            Some(block("sand")),
            air,
            stone,
            North
        ));
        for cover in [None, Some(cactus), Some(stone)] {
            assert!(!isolated_cactus_loses_stone_clearance(
                cactus, sand, cover, stone, North
            ));
        }
        for floor in [None, Some(cactus), Some(stone)] {
            assert!(!isolated_cactus_loses_stone_clearance(
                cactus, floor, air, stone, North
            ));
        }
        assert!(!isolated_cactus_loses_stone_clearance(
            cactus,
            sand,
            air,
            block("stone_button[face=floor]"),
            North
        ));
        assert!(!isolated_cactus_loses_stone_clearance(
            BlockState::AIR,
            sand,
            air,
            stone,
            North
        ));
    }

    #[test]
    fn powered_lever_support_requires_its_exact_stone_mount() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        for (face, outward) in [("floor", Up), ("ceiling", Down), ("wall", East)] {
            let on = parse(&format!("lever[face={face},facing=east,powered=true]"));
            let off = on.with("powered", "false").unwrap();
            for candidate in Direction::ALL {
                assert_eq!(
                    powered_lever_uses_stone_face(on, stone, candidate),
                    candidate == outward
                );
            }
            assert!(!powered_lever_uses_stone_face(off, stone, outward));
            assert!(!powered_lever_uses_stone_face(on, BlockState::AIR, outward));
        }
        let button = parse("oak_button[face=wall,facing=east,powered=true]");
        assert!(!powered_lever_uses_stone_face(button, stone, East));
    }

    #[test]
    fn powered_button_support_matches_own_mount_but_never_a_lever_or_unknown_floor() {
        let stone = BlockState::default_of("stone").unwrap();
        for (face, out) in [("wall", East), ("floor", Up), ("ceiling", Down)] {
            let on = BlockState::parse(&format!("oak_button[face={face},facing=east,powered=true]")).unwrap();
            assert!(powered_button_uses_known_face(on, stone, out));
            assert!(!powered_button_uses_known_face(on, stone, out.opposite()));
            assert!(!powered_button_uses_known_face(on, BlockState::AIR, out));
            assert!(!powered_button_uses_known_face(
                on.with("powered", "false").unwrap(),
                stone,
                out
            ));
        }
        let lever = BlockState::parse("lever[face=wall,facing=east,powered=true]").unwrap();
        assert!(!powered_button_uses_known_face(lever, stone, East));
    }

    #[test]
    fn supported_powered_button_families_use_the_same_mount_as_inactive_buttons() {
        let stone = BlockState::default_of("stone").unwrap();
        for name in [
            "spruce_button",
            "crimson_button",
            "cherry_button",
            "polished_blackstone_button",
        ] {
            for (mount, side) in [("wall", East), ("floor", Up), ("ceiling", Down)] {
                let off =
                    BlockState::parse(&format!("{name}[face={mount},facing=east,powered=false]")).unwrap();
                let on = off.with("powered", "true").unwrap();
                assert!(inactive_switch_uses_face(off, side));
                assert!(powered_button_uses_known_face(on, stone, side));
                assert!(!powered_button_uses_known_face(on, stone, side.opposite()));
                assert!(!powered_button_uses_known_face(off, stone, side));
            }
        }
    }

    #[test]
    fn powered_button_detaches_only_from_a_full_dry_stone_slab_face() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for (face, outward, slab, wrong) in [
            ("floor", Up, "top", "bottom"),
            ("ceiling", Down, "bottom", "top"),
            ("wall", East, "double", "top"),
        ] {
            let on = parse(&format!("oak_button[face={face},facing=east,powered=true]"));
            let full = parse(&format!("stone_slab[type={slab},waterlogged=false]"));
            let partial = full.with("type", wrong).unwrap();
            assert!(powered_button_uses_known_face(on, full, outward));
            assert!(!powered_button_uses_known_face(on, full, outward.opposite()));
            assert!(!powered_button_uses_known_face(on, partial, outward));
        }
        let floor = parse("oak_button[face=floor,facing=east,powered=true]");
        let wet = parse("stone_slab[type=top,waterlogged=true]");
        assert!(!powered_button_uses_known_face(floor, wet, Up));
        assert!(!powered_button_uses_known_face(
            floor,
            parse("oak_slab[type=top]"),
            Up
        ));
    }

    #[test]
    fn wet_ladder_restores_source_only_from_its_exact_stone_face() {
        let stone = BlockState::default_of("stone").unwrap();
        let wet = BlockState::parse("ladder[facing=east,waterlogged=true]").unwrap();
        let dry = wet.with("waterlogged", "false").unwrap();
        assert_eq!(
            wet_ladder_after_support_loss(wet, stone, East),
            BlockState::parse("water[level=0]")
        );
        for face in [North, South, West, Up, Down] {
            assert_eq!(wet_ladder_after_support_loss(wet, stone, face), None);
        }
        assert_eq!(
            wet_ladder_after_support_loss(wet, BlockState::parse("stone_slab[type=double]").unwrap(), East),
            BlockState::default_of("water")
        );
        for backing in [
            "stone_slab[type=top]",
            "stone_slab[type=bottom]",
            "oak_slab[type=double]",
        ] {
            assert_eq!(
                wet_ladder_after_support_loss(wet, BlockState::parse(backing).unwrap(), East),
                None
            );
        }
        assert_eq!(wet_ladder_after_support_loss(dry, stone, East), None);
        assert_eq!(wet_ladder_after_support_loss(wet, BlockState::AIR, East), None);
    }

    #[test]
    fn exact_copper_lanterns_lose_only_their_actual_mount_with_water_preserved() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        let water = Some(parse("water[level=0]"));
        for name in [
            "copper_lantern",
            "exposed_copper_lantern",
            "weathered_copper_lantern",
            "oxidized_copper_lantern",
            "waxed_copper_lantern",
            "waxed_exposed_copper_lantern",
            "waxed_weathered_copper_lantern",
            "waxed_oxidized_copper_lantern",
        ] {
            for (face, hanging) in [(Up, false), (Down, true)] {
                let dry = parse(&format!("{name}[hanging={hanging},waterlogged=false]"));
                let wet = dry.with("waterlogged", "true").unwrap();
                assert!(dry_lantern_uses_support(dry, stone, face));
                assert!(!dry_lantern_uses_support(dry, stone, face.opposite()));
                assert_eq!(wet_lantern_after_support_loss(wet, stone, face), water);
                assert_eq!(wet_lantern_after_support_loss(wet, stone, face.opposite()), None);
                assert_eq!(wet_lantern_after_support_loss(wet, BlockState::AIR, face), None);
                assert_eq!(wet_lantern_after_support_loss(dry, stone, face), None);
            }
        }
    }

    #[test]
    fn wet_lantern_support_release_keeps_source_only_on_its_own_mounting_face() {
        let stone = BlockState::default_of("stone").unwrap();
        let wet_floor = BlockState::parse("lantern[hanging=false,waterlogged=true]").unwrap();
        let wet_ceil = BlockState::parse("soul_lantern[hanging=true,waterlogged=true]").unwrap();
        let water = BlockState::parse("water[level=0]");
        assert_eq!(wet_lantern_after_support_loss(wet_floor, stone, Up), water);
        assert_eq!(wet_lantern_after_support_loss(wet_ceil, stone, Down), water);
        assert_eq!(wet_lantern_after_support_loss(wet_floor, stone, Down), None);
        assert_eq!(wet_lantern_after_support_loss(wet_ceil, stone, Up), None);
        assert_eq!(
            wet_lantern_after_support_loss(wet_ceil, BlockState::AIR, Down),
            None
        );
        assert_eq!(
            wet_lantern_after_support_loss(wet_floor.with("waterlogged", "false").unwrap(), stone, Up),
            None
        );
    }

    #[test]
    fn wet_sea_pickle_restores_source_only_after_its_qualified_floor() {
        let water = BlockState::parse("water[level=0]");
        let wet = BlockState::parse("sea_pickle[pickles=4,waterlogged=true]").unwrap();
        let dry = wet.with("waterlogged", "false").unwrap();
        for floor in [
            "stone",
            "dirt",
            "sand",
            "red_sand",
            "stone_slab[type=top,waterlogged=false]",
            "iron_chain[axis=y,waterlogged=false]",
        ] {
            let state = BlockState::parse(floor).unwrap();
            assert_eq!(sea_pickle_after_wet_support_loss(wet, state), water);
            assert_eq!(sea_pickle_after_wet_support_loss(dry, state), None);
            assert!(dry_sea_pickle_uses_support(dry, state, Up));
            assert!(!dry_sea_pickle_uses_support(dry, state, West));
        }
        let bottom = BlockState::parse("stone_slab[type=bottom,waterlogged=false]").unwrap();
        assert_eq!(sea_pickle_after_wet_support_loss(wet, bottom), None);
        assert_eq!(sea_pickle_after_wet_support_loss(wet, BlockState::AIR), None);
        assert_eq!(sea_pickle_after_wet_support_loss(BlockState::AIR, bottom), None);
    }

    #[test]
    fn capped_vine_side_loss_never_clears_its_known_ceiling() {
        let stone = BlockState::default_of("stone").unwrap();
        let top = BlockState::parse("vine[east=false,north=false,south=false,up=true,west=true]").unwrap();
        let expected = top.with("west", "false");
        assert_eq!(
            dry_capped_vine_after_side_loss(top, stone, Some(stone), East),
            expected
        );
        for ceiling in [None, Some(top), Some(BlockState::AIR)] {
            assert_eq!(dry_capped_vine_after_side_loss(top, stone, ceiling, East), None);
        }
        assert_eq!(
            dry_capped_vine_after_side_loss(top, stone, Some(stone), West),
            None
        );
        assert_eq!(dry_capped_vine_after_side_loss(top, stone, Some(stone), Up), None);
    }

    #[test]
    fn vine_ceiling_loss_preserves_only_proven_lateral_branches() {
        let stone = BlockState::default_of("stone").unwrap();
        let top = BlockState::parse("vine[east=false,north=false,south=false,up=true,west=false]").unwrap();
        let lateral = top.with("east", "true").unwrap();
        assert_eq!(
            dry_vine_after_ceiling_loss(top, stone, |_| None),
            Some(BlockState::AIR)
        );
        assert_eq!(
            dry_vine_after_ceiling_loss(lateral, stone, |face| (face == East).then_some(stone)),
            lateral.with("up", "false")
        );
        assert_eq!(dry_vine_after_ceiling_loss(lateral, stone, |_| None), None);
        assert_eq!(dry_vine_after_ceiling_loss(top, BlockState::AIR, |_| None), None);
    }

    #[test]
    fn exact_closed_two_block_snow_column_checks_full_lower_layer_and_clear_cap() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let base = block("stone");
        let lower = block("snow[layers=8]");
        let upper = block("snow[layers=2]");
        for name in ["stone", "honey_block", "soul_sand", "mud"] {
            let known = block(name);
            assert!(known_closed_snow_floor(known), "{name}");
            assert!(closed_snow_column_uses_floor(
                known,
                lower,
                upper,
                Some(BlockState::AIR)
            ));
            assert!(!closed_snow_column_uses_floor(known, lower, upper, None));
        }
        for name in [
            "ice",
            "packed_ice",
            "dirt",
            "snow[layers=8]",
            "stone_slab[type=top]",
        ] {
            assert!(!known_closed_snow_floor(block(name)), "{name}");
        }
        for cap in [None, Some(upper), Some(base), Some(BlockState(u16::MAX))] {
            assert!(!closed_snow_column_uses_floor(base, lower, upper, cap));
        }
        assert!(!closed_snow_column_uses_floor(
            base,
            upper,
            upper,
            Some(BlockState::AIR)
        ));
        assert!(!closed_snow_column_uses_floor(
            base,
            lower,
            BlockState::AIR,
            Some(BlockState::AIR)
        ));
        assert!(!closed_snow_column_uses_floor(
            block("dirt"),
            lower,
            upper,
            Some(BlockState::AIR)
        ));
    }

    #[test]
    fn wet_wall_hanging_sign_requires_its_last_exact_stone_end() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let sign = block("oak_wall_hanging_sign[facing=north,waterlogged=true]");
        let stone = block("stone");
        let water = Some(block("water[level=0]"));
        for face in Direction::ALL {
            assert_eq!(
                wet_wall_hanging_sign_after_stone_loss(sign, stone, || Some(BlockState::AIR), face),
                if face.axis() == "x" { water } else { None }
            );
        }
        assert_eq!(
            wet_wall_hanging_sign_after_stone_loss(sign, stone, || Some(stone), East),
            None
        );
        assert_eq!(
            wet_wall_hanging_sign_after_stone_loss(sign, stone, || None, East),
            None
        );
        let dry = sign.with("waterlogged", "false").unwrap();
        assert_eq!(
            wet_wall_hanging_sign_after_stone_loss(dry, stone, || Some(BlockState::AIR), East),
            None
        );
    }

    #[test]
    fn bell_support_loss_uses_exact_slab_stair_and_chain_faces() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let bottom = block("oak_slab[type=bottom]");
        let top = block("oak_slab[type=top]");
        let double = block("oak_slab[type=double]");
        let floor = block("bell[attachment=floor]");
        let ceiling = block("bell[attachment=ceiling]");
        assert!(vertical_bell_uses_support(floor, top, Up));
        assert!(!vertical_bell_uses_support(floor, bottom, Up));
        assert!(vertical_bell_uses_support(ceiling, bottom, Down));
        assert!(!vertical_bell_uses_support(ceiling, top, Down));
        assert!(vertical_bell_uses_support(
            ceiling,
            block("iron_chain[axis=y]"),
            Down
        ));
        assert!(!vertical_bell_uses_support(
            ceiling,
            block("iron_chain[axis=z]"),
            Down
        ));
        assert!(!vertical_bell_uses_support(
            floor,
            block("iron_chain[axis=y]"),
            Up
        ));

        let single = block("bell[attachment=single_wall,facing=west]");
        let two = block("bell[attachment=double_wall,facing=west,powered=true]");
        let stone = block("stone");
        let stair = block("oak_stairs[facing=west,half=bottom,shape=straight]");
        assert!(single_wall_bell_uses_support(single, double, East));
        assert!(!single_wall_bell_uses_support(single, bottom, East));
        assert_eq!(
            double_wall_bell_after_support_loss(two, double, stair, East),
            Some(block("bell[attachment=single_wall,facing=east,powered=true]"))
        );
        assert_eq!(double_wall_bell_after_support_loss(two, stone, top, East), None);
        assert_eq!(
            double_wall_bell_after_support_loss(two, double, stair, West),
            None
        );
    }

    #[test]
    fn bells_gain_only_an_opposite_known_full_wall_and_keep_state() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let stone = parse("stone");
        for facing in [North, East, South, West] {
            for powered in [false, true] {
                let single = parse(&format!(
                    "bell[attachment=single_wall,facing={},powered={powered}]",
                    facing.name()
                ));
                let expected = single.with("attachment", "double_wall").unwrap();
                for side in Direction::ALL {
                    assert_eq!(
                        single_wall_bell_after_support_gain(single, stone, stone, side),
                        (side == facing).then_some(expected)
                    );
                }
                assert_eq!(
                    single_wall_bell_after_support_gain(single, stone, BlockState::AIR, facing),
                    None
                );
                assert_eq!(
                    single_wall_bell_after_support_gain(
                        single,
                        parse("oak_slab[type=bottom]"),
                        stone,
                        facing
                    ),
                    None
                );
                let solid = parse("stone_slab[type=double]");
                assert_eq!(
                    single_wall_bell_after_support_gain(single, solid, stone, facing),
                    Some(expected)
                );
                assert_eq!(
                    single_wall_bell_after_support_gain(single, stone, solid, facing),
                    Some(expected)
                );
                assert_eq!(
                    single_wall_bell_after_support_gain(single, solid, parse("stone_slab[type=top]"), facing),
                    None
                );
                let stair = parse(&format!(
                    "stone_stairs[facing={},half=bottom,shape=straight]",
                    facing.name()
                ));
                assert_eq!(
                    single_wall_bell_after_support_gain(single, stair, solid, facing),
                    None
                );
                assert_eq!(
                    single_wall_bell_after_support_gain(single, solid, stair, facing),
                    None
                );

                let backing_stair = stair.with("facing", facing.opposite().name()).unwrap();
                assert_eq!(
                    single_wall_bell_after_support_gain(single, solid, backing_stair, facing),
                    Some(expected)
                );
                assert_eq!(
                    single_wall_bell_after_support_gain(expected, stone, stone, facing),
                    None
                );
            }
        }
    }

    #[test]
    fn bell_mount_uses_exact_known_faces_and_side_fallback() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        let pos = BlockPos::new(8, 8, 8);
        let mut world = rustc_hash::FxHashMap::default();
        for (face, base, expected) in [
            (Up, "oak_slab[type=top]", Some(("floor", South))),
            (Up, "oak_slab[type=bottom]", None),
            (Up, "iron_chain[axis=y]", None),
            (Down, "oak_slab[type=bottom]", Some(("ceiling", South))),
            (Down, "oak_slab[type=top]", None),
            (Down, "iron_chain[axis=y]", Some(("ceiling", South))),
            (Down, "iron_chain[axis=x]", None),
        ] {
            world.clear();
            world.insert(pos.relative(face.opposite()), parse(base));
            assert_eq!(bell_mount(&mut world, pos, face, South), expected, "{base}");
        }
        world.clear();
        let wall = pos.relative(West);
        let opposite = pos.relative(East);
        world.insert(wall, parse("oak_slab[type=bottom]"));
        world.insert(opposite, parse("stone"));
        assert_eq!(bell_mount(&mut world, pos, East, South), None);
        world.insert(pos.relative(Up), parse("oak_slab[type=bottom]"));
        assert_eq!(bell_mount(&mut world, pos, East, South), Some(("ceiling", West)));
        world.insert(pos.relative(Down), parse("stone"));
        assert_eq!(bell_mount(&mut world, pos, East, South), Some(("floor", West)));
        world.insert(wall, parse("oak_slab[type=double]"));
        assert_eq!(
            bell_mount(&mut world, pos, East, South),
            Some(("double_wall", West))
        );
        world.insert(opposite, parse("oak_slab[type=top]"));
        assert_eq!(
            bell_mount(&mut world, pos, East, South),
            Some(("single_wall", West))
        );
    }

    #[test]
    fn ladder_uses_full_slab_and_stair_side_faces_only() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for face in [North, South, East, West] {
            for slab in ["top", "bottom", "double"] {
                let state = parse(&format!("oak_slab[type={slab}]"));
                assert_eq!(full_horizontal_support(state, face), slab == "double");
            }
            assert!(full_horizontal_support(parse("stone"), face));
            assert!(!full_horizontal_support(BlockState::AIR, face));
        }
        for facing in [North, South, East, West] {
            for half in ["top", "bottom"] {
                for waterlogged in ["true", "false"] {
                    for shape in [
                        "straight",
                        "inner_left",
                        "inner_right",
                        "outer_left",
                        "outer_right",
                    ] {
                        let state = parse(&format!(
                            "oak_stairs[facing={},half={half},shape={shape},waterlogged={waterlogged}]",
                            facing.name()
                        ));
                        for side in [North, South, East, West] {
                            let expected = match shape {
                                "straight" => side == facing,
                                "inner_left" => side == facing || side == facing.clockwise().opposite(),
                                "inner_right" => side == facing || side == facing.clockwise(),
                                _ => false,
                            };
                            assert_eq!(
                                full_horizontal_support(state, side),
                                expected,
                                "{state:?} {side:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn button_and_lever_require_full_vertical_or_horizontal_face() {
        let parse = |s: &str| BlockState::parse(s).unwrap();
        for slab in ["top", "bottom", "double"] {
            let state = parse(&format!("oak_slab[type={slab}]"));
            for face in Direction::ALL {
                let expected =
                    slab == "double" || (slab == "top" && face == Up) || (slab == "bottom" && face == Down);
                assert_eq!(button_or_lever_support(state, face), expected, "{slab} {face:?}");
            }
        }
        for half in ["top", "bottom"] {
            for shape in [
                "straight",
                "inner_left",
                "inner_right",
                "outer_left",
                "outer_right",
            ] {
                let state = parse(&format!("oak_stairs[half={half},shape={shape}]"));
                assert_eq!(button_or_lever_support(state, Up), half == "top");
                assert_eq!(button_or_lever_support(state, Down), half == "bottom");
                for side in [North, South, East, West] {
                    assert_eq!(
                        button_or_lever_support(state, side),
                        full_horizontal_support(state, side)
                    );
                }
            }
        }
        assert!(button_or_lever_support(parse("stone"), Up));
        assert!(!button_or_lever_support(BlockState::AIR, Down));
    }

    #[test]
    fn wall_torch_variants_share_full_face_support_without_changing_standing_placement() {
        let support = BlockPos::new(8, 4, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let mut ctx = PlaceContext {
            clicked: support,
            face: East,
            cursor: [1.0, 0.5, 0.5],
            yaw: 0.0,
            pitch: 45.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        for (item, expected) in [
            ("torch", "wall_torch"),
            ("soul_torch", "soul_wall_torch"),
            ("redstone_torch", "redstone_wall_torch"),
        ] {
            let item = super::super::item_block(item_by_name(item).unwrap()).unwrap();
            world.insert(support, BlockState::parse("oak_slab[type=bottom]").unwrap());
            assert!(place(&mut world, item, &ctx).is_none());
            world.insert(support, BlockState::parse("oak_slab[type=double]").unwrap());
            let actual = place(&mut world, item, &ctx).unwrap();
            assert_eq!(actual.parts[0].0, support.relative(East));
            assert_eq!(actual.parts[0].1.block().name, expected);
            ctx.face = Up;
            world.insert(support, BlockState::default_of("stone").unwrap());
            assert!(place(&mut world, item, &ctx).is_some());
            for (base, accepted) in [
                ("oak_slab[type=bottom]", false),
                ("oak_slab[type=top]", true),
                ("oak_slab[type=double]", true),
                ("oak_stairs[half=bottom]", false),
                ("oak_stairs[half=bottom,shape=inner_left]", false),
                ("oak_stairs[half=top]", true),
            ] {
                world.insert(support, BlockState::parse(base).unwrap());
                assert_eq!(place(&mut world, item, &ctx).is_some(), accepted, "{base}");
            }
            ctx.face = East;
        }
    }

    #[test]
    fn full_lantern_blocks_do_not_need_a_floor_or_ceiling() {
        let side = BlockPos::new(8, 5, 8);
        let target = side.relative(East);
        let mut world = rustc_hash::FxHashMap::default();
        world.insert(side, BlockState::default_of("stone").unwrap());
        for pitch in [-30.0, 0.0, 30.0] {
            let ctx = PlaceContext {
                clicked: side,
                face: East,
                cursor: [1.0, 0.5, 0.5],
                yaw: 0.0,
                pitch,
                sneaking: false,
                min_y: 0,
                max_y: 255,
            };
            for name in ["sea_lantern", "jack_o_lantern"] {
                let item = super::super::item_block(item_by_name(name).unwrap()).unwrap();
                let placed = place(&mut world, item, &ctx).unwrap();
                let [(at, state)] = placed.parts.as_slice() else {
                    panic!("one full block")
                };
                assert_eq!((*at, state.block().name), (target, name));
                assert_eq!(state.get("hanging"), None);
                if name == "jack_o_lantern" {
                    assert_eq!(state.get("facing"), Some("north"));
                }
            }
            for name in ["lantern", "soul_lantern"] {
                let item = super::super::item_block(item_by_name(name).unwrap()).unwrap();
                assert!(place(&mut world, item, &ctx).is_none());
            }
        }
    }

    #[test]
    fn lanterns_require_vertical_center_support_on_partial_blocks() {
        let support = BlockPos::new(8, 4, 8);
        let mut world = rustc_hash::FxHashMap::default();
        for name in [
            "lantern",
            "soul_lantern",
            "copper_lantern",
            "exposed_copper_lantern",
            "weathered_copper_lantern",
            "oxidized_copper_lantern",
            "waxed_copper_lantern",
            "waxed_exposed_copper_lantern",
            "waxed_weathered_copper_lantern",
            "waxed_oxidized_copper_lantern",
        ] {
            let item = super::super::item_block(item_by_name(name).unwrap()).unwrap();
            for (base, up, down) in [
                ("oak_slab[type=top]", true, false),
                ("oak_slab[type=bottom]", false, true),
                ("oak_slab[type=double]", true, true),
                ("oak_stairs[half=top,shape=inner_left]", true, false),
                ("oak_stairs[half=bottom,shape=outer_right]", false, true),
                ("iron_chain[axis=y]", true, true),
                ("iron_chain[axis=x]", false, false),
                ("iron_chain[axis=z]", false, false),
            ] {
                world.insert(support, BlockState::parse(base).unwrap());
                for (face, accepted, hanging) in [(Up, up, "false"), (Down, down, "true")] {
                    let ctx = PlaceContext {
                        clicked: support,
                        face,
                        cursor: [0.5, 0.5, 0.5],
                        yaw: 0.0,
                        pitch: 0.0,
                        sneaking: false,
                        min_y: 0,
                        max_y: 255,
                    };
                    let result = place(&mut world, item, &ctx);
                    assert_eq!(result.is_some(), accepted, "{name} on {base} {face:?}");
                    if let Some(result) = result {
                        assert_eq!(result.parts[0].0, support.relative(face));
                        assert_eq!(result.parts[0].1.get("hanging"), Some(hanging));
                    }
                }
            }
        }
    }

    #[test]
    fn pressure_plate_known_partial_support_uses_the_upper_face() {
        let support = BlockPos::new(8, 4, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let ctx = PlaceContext {
            clicked: support,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        for name in [
            "stone_pressure_plate",
            "oak_pressure_plate",
            "light_weighted_pressure_plate",
            "heavy_weighted_pressure_plate",
        ] {
            let item = super::super::item_block(item_by_name(name).unwrap()).unwrap();
            for (base, accepted) in [
                ("stone", true),
                ("oak_slab[type=top]", true),
                ("oak_slab[type=bottom]", false),
                ("oak_slab[type=double]", true),
                ("oak_stairs[half=top]", true),
                ("oak_stairs[half=bottom,shape=inner_left]", false),
                ("iron_chain[axis=y]", true),
                ("iron_chain[axis=x]", false),
                ("iron_chain[axis=z]", false),
            ] {
                world.insert(support, BlockState::parse(base).unwrap());
                assert_eq!(
                    place(&mut world, item, &ctx).is_some(),
                    accepted,
                    "{name} on {base}"
                );
            }
        }
    }

    #[test]
    fn dry_lanterns_attach_only_to_their_own_known_support_face() {
        let parse = |s| BlockState::parse(s).unwrap();
        let standing = parse("lantern[hanging=false,waterlogged=false]");
        let hanging = parse("soul_lantern[hanging=true,waterlogged=false]");
        let wet = parse("lantern[hanging=false,waterlogged=true]");
        let stone = parse("stone");
        assert!(dry_lantern_uses_support(standing, stone, Up));
        assert!(dry_lantern_uses_support(hanging, stone, Down));
        assert!(!dry_lantern_uses_support(standing, stone, Down));
        assert!(!dry_lantern_uses_support(hanging, stone, Up));
        assert!(!dry_lantern_uses_support(standing, stone, North));
        assert!(!dry_lantern_uses_support(wet, stone, Up));
        assert!(dry_lantern_uses_support(
            hanging,
            parse("oak_slab[type=bottom]"),
            Down
        ));
        assert!(!dry_lantern_uses_support(
            hanging,
            parse("oak_slab[type=top]"),
            Down
        ));
        assert!(dry_lantern_uses_support(
            standing,
            parse("iron_chain[axis=y]"),
            Up
        ));
        assert!(!dry_lantern_uses_support(
            standing,
            parse("iron_chain[axis=x]"),
            Up
        ));
        assert!(!dry_lantern_uses_support(standing, BlockState::AIR, Up));
        assert!(!dry_lantern_uses_support(BlockState(u16::MAX), stone, Up));
    }

    #[test]
    fn only_dry_isolated_stalagmite_detaches_from_its_known_floor() {
        let block = |name| BlockState::parse(name).unwrap();
        let tip = block("pointed_dripstone[vertical_direction=up,thickness=tip,waterlogged=false]");
        for base in ["stone", "oak_slab[type=top]", "oak_stairs[half=top]"] {
            assert!(isolated_stalagmite_uses_floor(tip, block(base), Up, || Some(
                BlockState::AIR
            )));
        }
        let stone = block("stone");
        for unsupported in ["oak_slab[type=bottom]", "iron_chain[axis=y]", "air"] {
            assert!(!isolated_stalagmite_uses_floor(
                tip,
                block(unsupported),
                Up,
                || panic!("invalid support")
            ));
        }
        for other in [
            tip.with("waterlogged", "true").unwrap(),
            tip.with("vertical_direction", "down").unwrap(),
            tip.with("thickness", "tip_merge").unwrap(),
            tip.with("thickness", "base").unwrap(),
            BlockState::AIR,
        ] {
            assert!(!isolated_stalagmite_uses_floor(other, stone, Up, || panic!(
                "invalid attachment"
            )));
        }
        assert!(!isolated_stalagmite_uses_floor(tip, stone, Down, || panic!(
            "invalid face"
        )));
        for cap in [None, Some(tip), Some(BlockState(u16::MAX))] {
            assert!(!isolated_stalagmite_uses_floor(tip, stone, Up, || cap));
        }
    }

    #[test]
    fn only_isolated_dry_hanging_tip_uses_the_known_ceiling() {
        let block = |s| BlockState::parse(s).unwrap();
        let tip = block("pointed_dripstone[vertical_direction=down,thickness=tip,waterlogged=false]");
        let bottom_slab = block("stone_slab[type=bottom]");
        let air = || Some(BlockState::AIR);
        assert!(isolated_stalactite_uses_ceiling(tip, bottom_slab, Down, air));
        assert!(!isolated_stalactite_uses_ceiling(tip, bottom_slab, North, air));
        assert!(!isolated_stalactite_uses_ceiling(
            tip,
            block("stone_slab[type=top]"),
            Down,
            air
        ));
        assert!(!isolated_stalactite_uses_ceiling(tip, bottom_slab, Down, || None));
        assert!(!isolated_stalactite_uses_ceiling(
            tip,
            bottom_slab,
            Down,
            || Some(tip)
        ));
        for (key, value) in [
            ("vertical_direction", "up"),
            ("thickness", "tip_merge"),
            ("waterlogged", "true"),
        ] {
            assert!(!isolated_stalactite_uses_ceiling(
                tip.with(key, value).unwrap(),
                bottom_slab,
                Down,
                air
            ));
        }
    }

    #[test]
    fn only_isolated_wet_upright_dripstone_restores_its_source_on_floor_loss() {
        let block = |name| BlockState::parse(name).unwrap();
        let tip = block("pointed_dripstone[vertical_direction=up,thickness=tip,waterlogged=true]");
        let stone = block("stone");
        let empty = || Some(BlockState::AIR);
        assert_eq!(
            wet_stalagmite_after_floor_loss(tip, stone, Up, empty),
            Some(block("water[level=0]"))
        );
        let dry = tip.with("waterlogged", "false").unwrap();
        let hanging = tip.with("vertical_direction", "down").unwrap();
        let merged = tip.with("thickness", "tip_merge").unwrap();
        for other in [dry, hanging, merged] {
            assert_eq!(wet_stalagmite_after_floor_loss(other, stone, Up, empty), None);
        }
        assert_eq!(wet_stalagmite_after_floor_loss(tip, stone, East, empty), None);
        assert_eq!(
            wet_stalagmite_after_floor_loss(tip, block("stone_slab[type=bottom]"), Up, empty),
            None
        );
        for cap in [None, Some(tip), Some(BlockState(u16::MAX))] {
            assert_eq!(wet_stalagmite_after_floor_loss(tip, stone, Up, || cap), None);
        }
    }

    #[test]
    fn plain_dripstone_requires_the_full_outward_vertical_support_face() {
        let support = BlockPos::new(8, 5, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let item = super::super::item_block(item_by_name("pointed_dripstone").unwrap()).unwrap();
        for (base, upper, lower) in [
            ("stone", true, true),
            ("oak_slab[type=top]", true, false),
            ("oak_slab[type=bottom]", false, true),
            ("oak_slab[type=double]", true, true),
            ("oak_stairs[half=top,shape=inner_left]", true, false),
            ("oak_stairs[half=bottom,shape=outer_right]", false, true),
            ("iron_chain[axis=y]", false, false),
            ("iron_chain[axis=x]", false, false),
        ] {
            world.insert(support, BlockState::parse(base).unwrap());
            for (face, direction, accepted) in [(Up, "up", upper), (Down, "down", lower)] {
                let ctx = PlaceContext {
                    clicked: support,
                    face,
                    cursor: [0.5, if face == Up { 1.0 } else { 0.0 }, 0.5],
                    yaw: 0.0,
                    pitch: if face == Up { 75.0 } else { -75.0 },
                    sneaking: false,
                    min_y: 0,
                    max_y: 255,
                };
                let result = place(&mut world, item, &ctx);
                assert_eq!(result.is_some(), accepted, "{base} {direction}");
                if let Some(result) = result {
                    let [(pos, state)] = result.parts.as_slice() else {
                        panic!("isolated tip")
                    };
                    assert_eq!(*pos, support.relative(face));
                    assert_eq!(state.get("vertical_direction"), Some(direction));
                    assert_eq!(state.get("thickness"), Some("tip"));
                    assert_eq!(state.get("waterlogged"), Some("false"));
                }
            }
        }
    }

    #[test]
    fn hanging_roots_require_full_underside_not_merely_center_support() {
        let support = BlockPos::new(8, 5, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let ctx = PlaceContext {
            clicked: support,
            face: Down,
            cursor: [0.5, 0.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        let item = super::super::item_block(item_by_name("hanging_roots").unwrap()).unwrap();
        for (base, accepted) in [
            ("stone", true),
            ("oak_slab[type=top]", false),
            ("oak_slab[type=bottom]", true),
            ("oak_slab[type=double]", true),
            ("oak_stairs[half=top,shape=inner_left]", false),
            ("oak_stairs[half=bottom]", true),
            ("iron_chain[axis=y]", false),
            ("iron_chain[axis=x]", false),
            ("iron_chain[axis=z]", false),
        ] {
            world.insert(support, BlockState::parse(base).unwrap());
            assert_eq!(place(&mut world, item, &ctx).is_some(), accepted, "{base}");
        }
    }

    #[test]
    fn cobblestone_support_loss_only_detaches_the_standing_torch_above() {
        let block = |name| BlockState::parse(name).unwrap();
        let support = block("cobblestone");
        for torch in ["torch", "soul_torch"] {
            assert!(standing_torch_uses_support(block(torch), support, Up));
            for face in [Down, North, South, East, West] {
                assert!(!standing_torch_uses_support(block(torch), support, face));
            }
        }
        for other in ["wall_torch", "soul_wall_torch", "redstone_torch", "lantern"] {
            assert!(!standing_torch_uses_support(block(other), support, Up));
        }
    }

    #[test]
    fn only_known_upper_faces_detach_plain_standing_torches() {
        let block = |name| BlockState::parse(name).unwrap();
        for torch in ["torch", "soul_torch"] {
            let torch = block(torch);
            for support in [
                "stone",
                "oak_planks",
                "oak_slab[type=double]",
                "oak_slab[type=top]",
                "oak_stairs[half=top]",
            ] {
                assert!(standing_torch_uses_support(torch, block(support), Up));
                assert!(!standing_torch_uses_support(torch, block(support), Down));
                assert!(!standing_torch_uses_support(torch, block(support), East));
            }
            for support in ["air", "oak_slab[type=bottom]", "oak_stairs[half=bottom]"] {
                assert!(!standing_torch_uses_support(torch, block(support), Up));
            }
        }
        for unrelated in ["wall_torch", "redstone_torch", "lantern"] {
            assert!(!standing_torch_uses_support(block(unrelated), block("stone"), Up));
        }
    }

    #[test]
    fn wall_torch_uses_full_face_and_only_backing_direction() {
        let block = |name| BlockState::parse(name).unwrap();
        for name in ["wall_torch", "soul_wall_torch"] {
            let torch = block(name).with("facing", "east").unwrap();
            assert!(wall_torch_uses_face(torch, East));
            for face in [North, South, West, Up, Down] {
                assert!(!wall_torch_uses_face(torch, face));
            }
        }
        let redstone = block("redstone_wall_torch").with("facing", "east").unwrap();
        assert!(!wall_torch_uses_face(redstone, East));
        assert!(known_full_attachment_face(block("stone"), East));
        assert!(known_full_attachment_face(block("oak_slab[type=double]"), East));
        assert!(!known_full_attachment_face(block("oak_slab[type=top]"), East));
        let stairs = block("oak_stairs[facing=east,shape=straight]");
        assert!(known_full_attachment_face(stairs, East));
        assert!(!known_full_attachment_face(stairs, West));
    }

    #[test]
    fn wet_ladder_releases_source_only_on_its_polished_andesite_backing() {
        let block = |name| BlockState::parse(name).unwrap();
        let wet = block("ladder[facing=east,waterlogged=true]");
        let polished = block("polished_andesite");
        for face in Direction::ALL {
            assert_eq!(
                wet_ladder_after_support_loss(wet, polished, face),
                (face == East).then(|| block("water[level=0]"))
            );
        }
        let dry = block("ladder[facing=east,waterlogged=false]");
        assert_eq!(wet_ladder_after_support_loss(dry, polished, East), None);
        for partial in ["polished_andesite_slab[type=top]", "polished_andesite_stairs"] {
            assert_eq!(wet_ladder_after_support_loss(wet, block(partial), East), None);
        }
    }

    #[test]
    fn dry_ladder_depends_only_on_its_backing_wall() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for facing in [North, South, East, West] {
            let dry = block(&format!("ladder[facing={},waterlogged=false]", facing.name()));
            let wet = block(&format!("ladder[facing={},waterlogged=true]", facing.name()));
            for face in Direction::ALL {
                assert_eq!(dry_ladder_uses_face(dry, face), face == facing);
                assert!(!dry_ladder_uses_face(wet, face));
            }
        }
        assert!(!dry_ladder_uses_face(block("tripwire_hook[facing=east]"), East));
        assert!(!dry_ladder_uses_face(BlockState(u16::MAX), East));
    }

    #[test]
    fn dry_wall_sign_depends_only_on_its_backing_wall() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for wood in ["oak", "spruce", "bamboo"] {
            for facing in [North, South, East, West] {
                let dry = block(&format!("{wood}_wall_sign[facing={}]", facing.name()))
                    .with("waterlogged", "false")
                    .unwrap();
                for face in Direction::ALL {
                    assert_eq!(dry_wall_sign_uses_face(dry, face), face == facing);
                    assert!(!dry_wall_sign_uses_face(
                        dry.with("waterlogged", "true").unwrap(),
                        face
                    ));
                }
            }
        }
        for other in ["oak_sign", "oak_wall_hanging_sign[facing=east]", "air"] {
            assert!(!dry_wall_sign_uses_face(block(other), East));
        }
    }

    #[test]
    fn only_isolated_unpowered_tripwire_hooks_follow_their_backing_face() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for facing in [North, South, East, West] {
            for (attached, powered) in [
                ("false", "false"),
                ("true", "false"),
                ("false", "true"),
                ("true", "true"),
            ] {
                let hook = block(&format!(
                    "tripwire_hook[facing={},attached={attached},powered={powered}]",
                    facing.name()
                ));
                for face in Direction::ALL {
                    assert_eq!(
                        isolated_tripwire_hook_uses_face(hook, face),
                        face == facing && attached == "false" && powered == "false"
                    );
                }
            }
        }
        assert!(!isolated_tripwire_hook_uses_face(block("ladder"), East));
        assert!(!isolated_tripwire_hook_uses_face(BlockState(u16::MAX), West));
    }

    #[test]
    fn only_dry_flat_inactive_rail_without_known_connections_uses_rigid_floor() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let support = block("stone");
        let rail = block("rail[shape=east_west,waterlogged=false]");
        let clear = |_, _| Some(BlockState::AIR);
        assert!(isolated_rail_uses_floor(rail, support, Up, false, clear));
        for name in ["powered_rail", "activator_rail", "detector_rail"] {
            let on = block(&format!("{name}[shape=east_west,powered=true,waterlogged=false]"));
            assert_eq!(
                isolated_rail_uses_floor(on, support, Up, true, clear),
                name != "detector_rail"
            );
            assert!(!isolated_rail_uses_floor(on, support, Up, false, clear));
        }
        assert!(!isolated_rail_uses_floor(rail, support, North, false, clear));
        for eligible in [
            "rail[shape=north_west,waterlogged=false]",
            "powered_rail[shape=east_west,powered=false,waterlogged=false]",
            "detector_rail[shape=north_south,powered=false,waterlogged=false]",
            "activator_rail[shape=north_south,powered=false,waterlogged=false]",
        ] {
            assert!(isolated_rail_uses_floor(
                block(eligible),
                support,
                Up,
                false,
                clear
            ));
        }
        for other in [
            "rail[shape=ascending_east,waterlogged=false]",
            "rail[shape=north_south,waterlogged=true]",
            "powered_rail[shape=east_west,powered=true,waterlogged=false]",
            "detector_rail[shape=north_south,powered=true,waterlogged=false]",
            "activator_rail[shape=north_south,powered=false,waterlogged=true]",
            "powered_rail[shape=ascending_west,powered=false,waterlogged=false]",
        ] {
            assert!(!isolated_rail_uses_floor(block(other), support, Up, false, clear));
        }
        for side in [North, South, East, West] {
            for dy in -1..=1 {
                for adjacent in [None, Some(block("detector_rail"))] {
                    assert!(!isolated_rail_uses_floor(rail, support, Up, false, |d, y| {
                        if (d, y) == (side, dy) {
                            adjacent
                        } else {
                            clear(d, y)
                        }
                    }));
                }
            }
        }
    }

    #[test]
    fn isolated_wet_inactive_detector_rail_recovers_source_only_from_stone() {
        let block = |name| BlockState::parse(name).unwrap();
        let wet = block("detector_rail[shape=east_west,powered=false,waterlogged=true]");
        let stone = block("stone");
        let empty = |_, _| Some(BlockState::AIR);
        assert_eq!(
            wet_rail_after_floor_loss(wet, stone, Up, empty),
            Some(block("water[level=0]"))
        );
        assert_eq!(wet_rail_after_floor_loss(wet, stone, East, empty), None);
        let slab = block("stone_slab[type=double]");
        assert_eq!(wet_rail_after_floor_loss(wet, slab, Up, empty), None);
        for rail in [
            wet.with("powered", "true").unwrap(),
            wet.with("waterlogged", "false").unwrap(),
            wet.with("shape", "ascending_east").unwrap(),
        ] {
            assert_eq!(wet_rail_after_floor_loss(rail, stone, Up, empty), None);
        }
        for other in [None, Some(block("rail"))] {
            assert_eq!(
                wet_rail_after_floor_loss(wet, stone, Up, |dir, dy| {
                    if dir == East && dy == 1 {
                        other
                    } else {
                        empty(dir, dy)
                    }
                }),
                None
            );
        }
    }

    #[test]
    fn isolated_wet_ordinary_rail_recovers_source_on_known_floor_loss() {
        let block = |name| BlockState::parse(name).unwrap();
        let wet = block("rail[shape=east_west,waterlogged=true]");
        let stone = block("stone");
        let empty = |_, _| Some(BlockState::AIR);
        assert_eq!(
            wet_rail_after_floor_loss(wet, stone, Up, empty),
            Some(block("water[level=0]"))
        );
        for other in [
            "rail[shape=ascending_east,waterlogged=true]",
            "rail[shape=east_west,waterlogged=false]",
            "powered_rail[shape=east_west,waterlogged=true]",
        ] {
            assert_eq!(wet_rail_after_floor_loss(block(other), stone, Up, empty), None);
        }
        assert_eq!(wet_rail_after_floor_loss(wet, stone, East, empty), None);
        assert_eq!(
            wet_rail_after_floor_loss(wet, block("stone_slab[type=bottom]"), Up, empty),
            None
        );
        for unknown_or_connected in [None, Some(block("rail"))] {
            assert_eq!(
                wet_rail_after_floor_loss(wet, stone, Up, |side, dy| {
                    if side == North && dy == -1 {
                        unknown_or_connected
                    } else {
                        empty(side, dy)
                    }
                }),
                None
            );
        }
    }

    #[test]
    fn four_rail_families_require_known_rigid_perimeter() {
        let block = |name| BlockState::parse(name).unwrap();
        let base = BlockPos::new(8, 8, 8);
        let target = base.relative(Up);
        let context = PlaceContext {
            clicked: base,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 128,
        };
        let mut world = rustc_hash::FxHashMap::default();
        for (floor, valid) in [
            ("stone", true),
            ("oak_slab[type=top]", true),
            ("oak_slab[type=double]", true),
            ("oak_slab[type=bottom]", false),
            ("oak_stairs[half=top,shape=outer_left]", true),
            ("oak_stairs[half=bottom,shape=inner_left]", false),
            ("iron_chain[axis=y]", false),
            ("air", false),
        ] {
            let floor = block(floor);
            world.insert(base, floor);
            for name in ["rail", "powered_rail", "detector_rail", "activator_rail"] {
                let item = ItemBlock::Block(block(name).block_id());
                let placed = place(&mut world, item, &context);
                assert_eq!(
                    placed.is_some_and(|p| p.parts[0].0 == target && p.parts[0].1.block().name == name),
                    valid
                );
                let rail = block(name);
                assert_eq!(
                    isolated_rail_uses_floor(rail, floor, Up, false, |_, _| Some(BlockState::AIR)),
                    valid
                );
            }
        }
        assert!(!isolated_rail_uses_floor(
            block("rail"),
            BlockState(u16::MAX),
            Up,
            false,
            |_, _| Some(BlockState::AIR),
        ));
    }

    #[test]
    fn multiface_support_loss_preserves_other_faces_and_contained_source() {
        let block = |name| BlockState::parse(name).unwrap();
        let stone = block("stone");
        let two = block("glow_lichen[down=true,up=true]");
        let without_floor = block("glow_lichen[down=false,up=true]");
        assert_eq!(multiface_after_support_loss(two, stone, Up), Some(without_floor));
        assert_eq!(
            multiface_after_support_loss(without_floor, stone, Down),
            Some(BlockState::AIR)
        );
        assert_eq!(multiface_after_support_loss(two, stone, North), None);
        assert_eq!(
            multiface_after_support_loss(two, block("oak_slab[type=bottom]"), Up),
            None
        );
        for name in ["glow_lichen", "sculk_vein"] {
            let wet = block(name)
                .with("down", "true")
                .unwrap()
                .with("up", "true")
                .unwrap()
                .with("waterlogged", "true")
                .unwrap();
            let remaining = wet.with("down", "false").unwrap();
            assert_eq!(multiface_after_support_loss(wet, stone, Up), Some(remaining));
            assert_eq!(
                multiface_after_support_loss(remaining, stone, Down),
                Some(block("water[level=0]"))
            );
            assert_eq!(multiface_after_support_loss(remaining, stone, Up), None);
        }
        assert_eq!(
            multiface_after_support_loss(block("vine[north=true]"), stone, South),
            None
        );
        for name in ["sculk_vein", "resin_clump"] {
            let state = block(name).with("west", "true").unwrap();
            assert_eq!(
                multiface_after_support_loss(state, stone, East),
                Some(BlockState::AIR)
            );
        }
    }

    #[test]
    fn pale_hanging_moss_break_planner_is_bounded_and_fail_closed() {
        let block = |name| BlockState::parse(name).unwrap();
        let base = block("oak_slab[type=bottom]");
        let bad = block("oak_slab[type=top]");
        let tip = block("pale_hanging_moss[tip=true]");
        let middle = block("pale_hanging_moss[tip=false]");
        assert_eq!(pale_moss_tip_after_break(middle, tip), Some(tip));
        assert_eq!(pale_moss_tip_after_break(tip, tip), None);
        assert_eq!(pale_moss_tip_after_break(middle, base), None);
        for size in 0..=5 {
            let read = |depth| Some(if depth <= size { middle } else { BlockState::AIR });
            assert_eq!(
                pale_moss_column_below_break(base, read),
                (1..=4).contains(&size).then_some(size as usize)
            );
            assert_eq!(pale_moss_column_below_break(bad, read), None);
        }
        assert_eq!(
            pale_moss_column_below_break(middle, |depth| (depth == 1).then_some(tip)),
            None
        );
        assert_eq!(
            pale_moss_column_below_break(middle, |depth| (depth != 2).then_some(tip)),
            None
        );
    }

    #[test]
    fn pale_hanging_moss_checks_the_ceiling_and_updates_the_previous_tip() {
        let block = |name| BlockState::parse(name).unwrap();
        let item = super::super::item_block(item_by_name("pale_hanging_moss").unwrap()).unwrap();
        let ceiling = BlockPos::new(0, 3, 0);
        let first = ceiling.relative(Down);
        let second = first.relative(Down);
        let click = |clicked| PlaceContext {
            clicked,
            face: Down,
            cursor: [0.5, 0.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 10,
        };
        let tip = block("pale_hanging_moss[tip=true]");
        let middle = block("pale_hanging_moss[tip=false]");
        for (base, accepted) in [
            ("oak_slab[type=top]", false),
            ("oak_slab[type=bottom]", true),
            ("iron_chain[axis=y]", false),
            ("stone", true),
        ] {
            let mut world = rustc_hash::FxHashMap::from_iter([(ceiling, block(base))]);
            let placed = place(&mut world, item, &click(ceiling)).map(|p| p.parts);
            assert_eq!(placed, accepted.then(|| vec![(first, tip)]), "{base}");
        }
        let mut world = rustc_hash::FxHashMap::from_iter([(ceiling, block("stone")), (first, tip)]);
        assert_eq!(
            place(&mut world, item, &click(first)).unwrap().parts,
            vec![(second, tip), (first, middle)]
        );
    }

    #[test]
    fn spore_blossom_requires_a_centered_ceiling_and_a_dry_target() {
        let block = |name| BlockState::parse(name).unwrap();
        let ceiling = BlockPos::new(8, 8, 8);
        let target = ceiling.relative(Down);
        let context = PlaceContext {
            clicked: ceiling,
            face: Down,
            cursor: [0.5, 0.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 128,
        };
        let mut world = rustc_hash::FxHashMap::default();
        let blossom = block("spore_blossom");
        let item = ItemBlock::Block(blossom.block_id());
        for (support, valid) in [
            ("stone", true),
            ("oak_slab[type=bottom]", true),
            ("oak_slab[type=top]", false),
            ("oak_stairs[half=bottom]", true),
            ("oak_stairs[half=top]", false),
            ("iron_chain[axis=y]", true),
            ("iron_chain[axis=z]", false),
            ("oak_fence_gate", false),
        ] {
            world.clear();
            let support = block(support);
            world.insert(ceiling, support);
            assert_eq!(
                place(&mut world, item, &context).is_some_and(|p| p.parts == [(target, blossom)]),
                valid
            );
            for face in Direction::ALL {
                assert_eq!(
                    spore_blossom_uses_ceiling(blossom, support, face),
                    face == Down && valid
                );
            }
        }
        let stone = block("stone");
        world.insert(ceiling, stone);
        for liquid in ["water[level=0]", "water[level=4]"] {
            world.insert(target, block(liquid));
            assert!(place(&mut world, item, &context).is_none());
        }
        assert!(!spore_blossom_uses_ceiling(block("hanging_roots"), stone, Down));
        assert!(!spore_blossom_uses_ceiling(blossom, BlockState(u16::MAX), Down));
    }

    #[test]
    fn sea_pickle_needs_any_known_collision_patch_on_the_upper_face() {
        let block = |name| BlockState::parse(name).unwrap();
        let base = BlockPos::new(8, 8, 8);
        let target = base.relative(Up);
        let context = PlaceContext {
            clicked: base,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 128,
        };
        let mut world = rustc_hash::FxHashMap::default();
        let item = ItemBlock::Block(block("sea_pickle").block_id());
        let dry = block("sea_pickle[pickles=2,waterlogged=false]");
        let wet = block("sea_pickle[pickles=2,waterlogged=true]");
        for (floor, valid) in [
            ("stone", true),
            ("oak_slab[type=top]", true),
            ("oak_slab[type=bottom]", false),
            ("oak_stairs[half=bottom,shape=outer_left]", true),
            ("iron_chain[axis=y]", true),
            ("iron_chain[axis=x]", false),
            ("sea_pickle[pickles=4,waterlogged=false]", false),
            ("air", false),
        ] {
            world.clear();
            let floor = block(floor);
            world.insert(base, floor);
            assert_eq!(
                place(&mut world, item, &context)
                    .is_some_and(|p| p.parts[0].0 == target && p.parts[0].1.get("pickles") == Some("1")),
                valid,
                "{}",
                floor.block().name
            );
            world.insert(target, dry);
            let on_pickle = PlaceContext {
                clicked: target,
                ..context
            };
            assert_eq!(
                place(&mut world, item, &on_pickle)
                    .is_some_and(|p| p.parts[0].0 == target && p.parts[0].1.get("pickles") == Some("3")),
                valid
            );
            for face in Direction::ALL {
                assert_eq!(dry_sea_pickle_uses_support(dry, floor, face), face == Up && valid);
                assert!(!dry_sea_pickle_uses_support(wet, floor, face));
            }
        }
        assert!(!dry_sea_pickle_uses_support(dry, BlockState(u16::MAX), Up));
        assert!(!dry_sea_pickle_uses_support(
            BlockState(u16::MAX),
            block("stone"),
            Up
        ));
    }

    #[test]
    fn floor_candle_placement_and_stacking_check_center_support() {
        let block = |name| BlockState::parse(name).unwrap();
        let base = BlockPos::new(8, 8, 8);
        let target = base.relative(Up);
        let context = PlaceContext {
            clicked: base,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 128,
        };
        let mut world = rustc_hash::FxHashMap::default();
        for name in ["candle", "light_blue_candle"] {
            let item = ItemBlock::Block(block(name).block_id());
            for (floor, valid) in [
                ("stone", true),
                ("oak_slab[type=top]", true),
                ("oak_slab[type=bottom]", false),
                ("oak_stairs[half=top]", true),
                ("oak_stairs[half=bottom]", false),
                ("iron_chain[axis=y]", true),
                ("iron_chain[axis=x]", false),
                ("air", false),
            ] {
                world.clear();
                world.insert(base, block(floor));
                assert_eq!(
                    place(&mut world, item, &context)
                        .is_some_and(|p| p.parts[0].0 == target && p.parts[0].1.get("candles") == Some("1")),
                    valid,
                    "{name} on {floor}"
                );
                world.insert(target, block(name));
                let on_candle = PlaceContext {
                    clicked: target,
                    ..context
                };
                assert_eq!(
                    place(&mut world, item, &on_candle)
                        .is_some_and(|p| p.parts[0].0 == target && p.parts[0].1.get("candles") == Some("2")),
                    valid,
                    "stacking {name} on {floor}"
                );
            }
        }
    }

    #[test]
    fn exact_waterlogged_candle_keeps_source_only_when_its_centered_floor_is_lost() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        let wet = read("red_candle[candles=2,lit=false,waterlogged=true]");
        let dry = wet.with("waterlogged", "false").unwrap();
        let stone = read("stone");
        let water = Some(read("water[level=0]"));
        assert_eq!(wet_floor_candle_after_support_loss(wet, stone, Up), water);
        assert_eq!(
            wet_floor_candle_after_support_loss(wet, read("stone_slab[type=top]"), Up),
            water
        );
        assert_eq!(
            wet_floor_candle_after_support_loss(wet, read("stone_slab[type=bottom]"), Up),
            None
        );
        assert_eq!(wet_floor_candle_after_support_loss(wet, stone, East), None);
        assert_eq!(wet_floor_candle_after_support_loss(dry, stone, Up), None);
        assert_eq!(
            wet_floor_candle_after_support_loss(read("red_candle_cake"), stone, Up),
            None
        );
    }

    #[test]
    fn dry_candles_depend_only_on_known_centered_floor_support() {
        let block = |name| BlockState::parse(name).unwrap();
        let candle = block("light_blue_candle[candles=4,lit=true,waterlogged=false]");
        for (floor, valid) in [
            ("stone", true),
            ("oak_slab[type=top]", true),
            ("oak_slab[type=bottom]", false),
            ("oak_stairs[half=top]", true),
            ("oak_stairs[half=bottom]", false),
            ("iron_chain[axis=y]", true),
            ("iron_chain[axis=x]", false),
            ("air", false),
        ] {
            assert_eq!(
                dry_floor_candle_uses_support(candle, block(floor), Up),
                valid,
                "{floor}"
            );
        }
        let stone = block("stone");
        assert!(dry_floor_candle_uses_support(block("candle"), stone, Up));
        for face in [Down, East, West, North, South] {
            assert!(!dry_floor_candle_uses_support(candle, stone, face));
        }
        for unrelated in [
            block("light_blue_candle[candles=1,lit=false,waterlogged=true]"),
            block("candle_cake"),
            BlockState(u16::MAX),
        ] {
            assert!(!dry_floor_candle_uses_support(unrelated, stone, Up));
        }
        assert!(!dry_floor_candle_uses_support(candle, BlockState(u16::MAX), Up));
    }

    #[test]
    fn banners_detach_from_their_stone_floor_or_wall_only() {
        let block = |name| BlockState::parse(name).unwrap();
        let stone = block("stone");
        let upright = block("white_banner[rotation=7]");
        let wall = block("red_wall_banner[facing=east]");
        for face in Direction::ALL {
            assert_eq!(banner_uses_stone_support(upright, stone, face), face == Up);
            assert_eq!(banner_uses_stone_support(wall, stone, face), face == East);
        }
        let west = block("blue_wall_banner[facing=west]");
        assert!(banner_uses_stone_support(west, stone, West));
        assert!(!banner_uses_stone_support(west, stone, East));
        for other in [block("oak_slab[type=top]"), BlockState::AIR, BlockState(u16::MAX)] {
            assert!(!banner_uses_stone_support(upright, other, Up));
            assert!(!banner_uses_stone_support(wall, other, East));
        }
        assert!(!banner_uses_stone_support(block("oak_sign"), stone, Up));
        assert!(!banner_uses_stone_support(
            block("oak_wall_sign[facing=east]"),
            stone,
            East
        ));
        assert!(!banner_uses_stone_support(BlockState(u16::MAX), stone, Up));
    }

    #[test]
    fn cobblestone_support_loss_only_detaches_the_standing_banner_above() {
        let block = |name| BlockState::parse(name).unwrap();
        let upright = block("white_banner[rotation=7]");
        let wall = block("red_wall_banner[facing=east]");
        let support = block("cobblestone");
        for face in Direction::ALL {
            assert_eq!(banner_uses_stone_support(upright, support, face), face == Up);
            assert!(!banner_uses_stone_support(wall, support, face));
        }
        assert!(!banner_uses_stone_support(block("oak_sign"), support, Up));
        for other in ["mossy_cobblestone_wall", "cobblestone_slab[type=top]"] {
            assert!(!banner_uses_stone_support(upright, block(other), Up));
        }
    }

    #[test]
    fn mossy_cobblestone_support_loss_only_detaches_the_standing_banner_above() {
        let block = |name| BlockState::parse(name).unwrap();
        let upright = block("white_banner[rotation=7]");
        let wall = block("red_wall_banner[facing=east]");
        let support = block("mossy_cobblestone");
        for face in Direction::ALL {
            assert_eq!(banner_uses_stone_support(upright, support, face), face == Up);
            assert!(!banner_uses_stone_support(wall, support, face));
        }
        assert!(!banner_uses_stone_support(block("oak_sign"), support, Up));
        for other in ["mossy_cobblestone_wall", "mossy_cobblestone_slab[type=top]"] {
            assert!(!banner_uses_stone_support(upright, block(other), Up));
        }
    }

    #[test]
    fn only_dry_double_stone_slab_directly_below_detaches_a_standing_banner() {
        let block = |name| BlockState::parse(name).unwrap();
        let upright = block("white_banner[rotation=7]");
        let wall = block("red_wall_banner[facing=east]");
        let double = block("stone_slab[type=double,waterlogged=false]");
        for face in Direction::ALL {
            assert_eq!(banner_uses_stone_support(upright, double, face), face == Up);
            assert!(!banner_uses_stone_support(wall, double, face));
        }
        for kind in [
            "stone_slab[type=bottom]",
            "stone_slab[type=top]",
            "stone_slab[type=top,waterlogged=true]",
            "oak_slab[type=double]",
        ] {
            assert!(!banner_uses_stone_support(upright, block(kind), Up));
        }
    }

    #[test]
    fn exact_cakes_detach_only_from_known_stone_or_dry_stone_slab_directly_below() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let stone = block("stone");
        for name in [
            "cake[bites=0]",
            "cake[bites=6]",
            "candle_cake[lit=false]",
            "red_candle_cake[lit=true]",
        ] {
            for face in Direction::ALL {
                assert_eq!(cake_uses_known_floor(block(name), stone, face), face == Up);
                for half in ["bottom", "top", "double"] {
                    let slab = block(&format!("stone_slab[type={half},waterlogged=false]"));
                    assert_eq!(cake_uses_known_floor(block(name), slab, face), face == Up);
                }
            }
            for outside_scope in ["water", "stone_button", "stone_slab[type=top,waterlogged=true]"] {
                assert!(!cake_uses_known_floor(block(name), block(outside_scope), Up));
            }
        }
        assert!(!cake_uses_known_floor(block("candle"), stone, Up));
        assert!(!cake_uses_known_floor(BlockState(u16::MAX), stone, Up));
    }

    #[test]
    fn only_isolated_snow_detaches_from_its_known_floor() {
        let block = |name| BlockState::parse(name).unwrap();
        let covered = block("snow[layers=1]");
        for snow in [covered, block("snow[layers=8]")] {
            for (base, supported) in [
                ("stone", true),
                ("soul_sand", true),
                ("oak_slab[type=top]", true),
                ("oak_stairs[half=top]", true),
                ("oak_slab[type=bottom]", false),
                ("ice", false),
                ("snow[layers=8]", true),
                ("snow[layers=7]", false),
            ] {
                assert_eq!(
                    isolated_snow_uses_floor(snow, block(base), Up, || Some(BlockState::AIR)),
                    supported,
                    "{base}",
                );
            }
            assert!(!isolated_snow_uses_floor(snow, block("stone"), Up, || Some(
                covered
            )));
            assert!(!isolated_snow_uses_floor(snow, block("stone"), Up, || None));
            assert!(!isolated_snow_uses_floor(
                snow,
                block("stone"),
                Down,
                || unreachable!()
            ));
            assert!(!isolated_snow_uses_floor(
                snow,
                BlockState(u16::MAX),
                Up,
                || unreachable!()
            ));
        }
        assert!(!isolated_snow_uses_floor(
            block("snow_block"),
            block("stone"),
            Up,
            || unreachable!()
        ));
    }

    #[test]
    fn snow_uses_full_upper_face_or_explicit_vanilla_substrate() {
        let base = BlockPos::new(8, 8, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let item = super::super::item_block(item_by_name("snow").unwrap()).unwrap();
        let ctx = PlaceContext {
            clicked: base,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        for (name, allowed) in [
            ("ice", false),
            ("packed_ice", false),
            ("barrier", false),
            ("honey_block", true),
            ("soul_sand", true),
            ("mud", true),
            ("stone", true),
            ("oak_slab[type=top]", true),
            ("oak_slab[type=bottom]", false),
            ("snow[layers=8]", true),
        ] {
            world.insert(base, BlockState::parse(name).unwrap());
            assert_eq!(place(&mut world, item, &ctx).is_some(), allowed, "{name}");
        }
        assert!(!snow_layer_supported(
            BlockState::parse("snow[layers=7]").unwrap()
        ));
        assert!(!snow_layer_supported(BlockState(u16::MAX)));
        // A preexisting unsupported layer must not gain additional layers.
        world.insert(base, BlockState::parse("ice").unwrap());
        world.insert(base.relative(Up), BlockState::parse("snow[layers=2]").unwrap());
        assert!(
            place(
                &mut world,
                item,
                &PlaceContext {
                    clicked: base.relative(Up),
                    ..ctx
                }
            )
            .is_none()
        );
    }

    #[test]
    fn wall_hanging_sign_detaches_only_at_the_last_known_plank_end() {
        let block = |name| BlockState::parse(name).unwrap();
        let sign = block("oak_wall_hanging_sign[facing=north,waterlogged=false]");
        let wet = block("oak_wall_hanging_sign[facing=north,waterlogged=true]");
        let matching = block("spruce_wall_hanging_sign[facing=south]");
        let misaligned = block("spruce_wall_hanging_sign[facing=east]");
        let stone = block("stone");
        for end in [East, West] {
            for broken in [stone, matching] {
                assert!(isolated_wall_hanging_sign_loses_support(
                    sign,
                    broken,
                    BlockState::AIR,
                    end
                ));
                assert!(!isolated_wall_hanging_sign_loses_support(
                    sign, broken, matching, end
                ));
                assert!(!isolated_wall_hanging_sign_loses_support(
                    sign, broken, stone, end
                ));
                assert!(!isolated_wall_hanging_sign_loses_support(
                    sign,
                    broken,
                    BlockState(u16::MAX),
                    end
                ));
                assert!(!isolated_wall_hanging_sign_loses_support(
                    wet,
                    broken,
                    BlockState::AIR,
                    end
                ));
            }
            assert!(!isolated_wall_hanging_sign_loses_support(
                sign,
                misaligned,
                BlockState::AIR,
                end
            ));
        }
        for wrong_face in [North, South, Up, Down] {
            assert!(!isolated_wall_hanging_sign_loses_support(
                sign,
                stone,
                BlockState::AIR,
                wrong_face
            ));
        }
    }

    #[test]
    fn wall_hanging_signs_extend_only_from_matching_plank_ends_or_full_wall_faces() {
        let clicked = BlockPos::new(8, 8, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let item = super::super::item_block(item_by_name("spruce_hanging_sign").unwrap()).unwrap();
        for (face, base, expected) in [
            (East, "stone", Some("north")),
            (East, "oak_slab[type=double]", Some("north")),
            (East, "oak_slab[type=bottom]", None),
            (East, "oak_wall_hanging_sign[facing=north]", Some("north")),
            (West, "oak_wall_hanging_sign[facing=south]", Some("north")),
            (North, "oak_wall_hanging_sign[facing=north]", None),
            (East, "oak_wall_hanging_sign[facing=east]", None),
            (East, "oak_wall_sign[facing=east]", None),
        ] {
            let ctx = PlaceContext {
                clicked,
                face,
                cursor: [0.5; 3],
                yaw: 0.0,
                pitch: 0.0,
                sneaking: false,
                min_y: 0,
                max_y: 255,
            };
            world.insert(clicked, BlockState::parse(base).unwrap());
            let placed = place(&mut world, item, &ctx).map(|p| p.parts[0]);
            assert_eq!(placed.is_some(), expected.is_some(), "{face:?} on {base}");
            if let Some((pos, sign)) = placed {
                assert_eq!(pos, clicked.relative(face));
                assert_eq!(sign.block().name, "spruce_wall_hanging_sign");
                assert_eq!(sign.get("facing"), expected);
            }
        }
        let sign = BlockState::parse("oak_wall_hanging_sign[facing=north]").unwrap();
        assert!(!wall_hanging_sign_end(sign, Down));
        assert!(!wall_hanging_sign_end(sign, Up));
        assert!(!wall_hanging_sign_end(sign, North));
        assert!(wall_hanging_sign_end(sign, East));
    }

    #[test]
    fn amethyst_requires_the_clicked_full_face_and_preserves_water() {
        let clicked = BlockPos::new(8, 8, 8);
        let mut world = rustc_hash::FxHashMap::default();
        for (face, base, valid) in [
            (East, "stone", true),
            (East, "oak_slab[type=bottom]", false),
            (East, "oak_slab[type=double]", true),
            (Up, "oak_slab[type=bottom]", false),
            (Up, "oak_slab[type=top]", true),
            (Down, "oak_slab[type=top]", false),
            (Down, "oak_slab[type=bottom]", true),
            (North, "oak_stairs[facing=north,shape=straight]", true),
            (South, "oak_stairs[facing=north,shape=straight]", false),
        ] {
            let target = clicked.relative(face);
            world.insert(clicked, BlockState::parse(base).unwrap());
            world.insert(target, BlockState::parse("water").unwrap());
            for name in [
                "small_amethyst_bud",
                "medium_amethyst_bud",
                "large_amethyst_bud",
                "amethyst_cluster",
            ] {
                let item = super::super::item_block(item_by_name(name).unwrap()).unwrap();
                let ctx = PlaceContext {
                    clicked,
                    face,
                    cursor: [0.5; 3],
                    yaw: 0.0,
                    pitch: 0.0,
                    sneaking: false,
                    min_y: 0,
                    max_y: 255,
                };
                let result = place(&mut world, item, &ctx);
                assert_eq!(result.is_some(), valid, "{name} on {face:?} of {base}");
                if let Some(result) = result {
                    let [(placed, crystal)] = result.parts.as_slice() else {
                        panic!("expected exactly one growth");
                    };
                    assert_eq!(*placed, target);
                    assert_eq!(crystal.get("facing"), Some(face.name()));
                    assert_eq!(crystal.get("waterlogged"), Some("true"));
                }
            }
        }
    }

    #[test]
    fn only_dry_amethyst_growths_follow_their_backing_face() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for name in [
            "small_amethyst_bud",
            "medium_amethyst_bud",
            "large_amethyst_bud",
            "amethyst_cluster",
        ] {
            for facing in Direction::ALL {
                for wet in [false, true] {
                    let crystal = block(&format!("{name}[facing={},waterlogged={wet}]", facing.name()));
                    for face in Direction::ALL {
                        assert_eq!(dry_amethyst_uses_face(crystal, face), face == facing && !wet);
                    }
                }
            }
        }
        assert!(!dry_amethyst_uses_face(block("budding_amethyst"), Up));
        assert!(!dry_amethyst_uses_face(BlockState(u16::MAX), West));
    }

    #[test]
    fn double_wall_bell_turns_to_known_opposite_stone_only_on_its_axis() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let stone = block("stone");
        for old_facing in [North, South, East, West] {
            for powered in ["true", "false"] {
                let bell = block(&format!(
                    "bell[attachment=double_wall,facing={},powered={powered}]",
                    old_facing.name()
                ));
                for face in Direction::ALL {
                    let result = double_wall_bell_after_support_loss(bell, stone, stone, face);
                    if face == old_facing || face == old_facing.opposite() {
                        assert_eq!(
                            result,
                            Some(block(&format!(
                                "bell[attachment=single_wall,facing={},powered={powered}]",
                                face.name()
                            )))
                        );
                    } else {
                        assert_eq!(result, None);
                    }
                    assert_eq!(
                        double_wall_bell_after_support_loss(bell, stone, BlockState::AIR, face),
                        None
                    );
                    assert_eq!(
                        double_wall_bell_after_support_loss(bell, BlockState(u16::MAX), stone, face),
                        None
                    );
                }
            }
        }
        let single = block("bell[attachment=single_wall,facing=west]");
        assert_eq!(
            double_wall_bell_after_support_loss(single, stone, stone, East),
            None
        );
    }

    #[test]
    fn only_single_wall_bells_detach_from_their_own_full_face() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for facing in [North, South, East, West] {
            for mount in ["single_wall", "double_wall", "floor", "ceiling"] {
                let bell = block(&format!("bell[attachment={mount},facing={}]", facing.name()));
                for face in Direction::ALL {
                    assert_eq!(
                        single_wall_bell_uses_support(bell, block("stone"), face),
                        mount == "single_wall" && face == facing.opposite()
                    );
                    assert_eq!(
                        single_wall_bell_uses_support(bell, block("oak_slab[type=double]"), face),
                        mount == "single_wall" && face == facing.opposite()
                    );
                    assert!(!single_wall_bell_uses_support(bell, BlockState(u16::MAX), face));
                }
            }
        }
        assert!(!single_wall_bell_uses_support(
            block("ladder"),
            block("stone"),
            East
        ));
        assert!(!single_wall_bell_uses_support(
            BlockState(u16::MAX),
            block("stone"),
            West
        ));
    }

    #[test]
    fn only_vertical_bells_detach_from_their_known_support_face() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for (mount, facing) in [
            ("floor", Some(Up)),
            ("ceiling", Some(Down)),
            ("single_wall", None),
            ("double_wall", None),
        ] {
            let bell = block(&format!("bell[attachment={mount},facing=north,powered=false]"));
            for face in Direction::ALL {
                assert_eq!(
                    vertical_bell_uses_support(bell, block("stone"), face),
                    facing == Some(face)
                );
                assert_eq!(
                    vertical_bell_uses_support(bell, block("oak_slab[type=top]"), face),
                    mount == "floor" && face == Up
                );
                assert!(!vertical_bell_uses_support(bell, BlockState(u16::MAX), face));
            }
        }
        assert!(!vertical_bell_uses_support(block("lantern"), block("stone"), Up));
        assert!(!vertical_bell_uses_support(
            BlockState(u16::MAX),
            block("stone"),
            Down
        ));
    }

    #[test]
    fn exact_pale_carpet_base_updates_low_stone_faces_without_growing_upper_sprigs() {
        let read = |s| BlockState::parse(s).unwrap();
        let base = read("pale_moss_carpet[bottom=true]");
        let north = base.with("north", "low").unwrap();
        let both = north.with("south", "low").unwrap();
        let south = base.with("south", "low").unwrap();
        let stone_block = read("stone");
        let stone = Some(stone_block);
        let air = Some(BlockState::AIR);
        assert_eq!(
            pale_moss_low_sides(base, stone, air, [stone, air, air, air]),
            Some(north)
        );
        assert_eq!(
            pale_moss_low_sides(north, stone, air, [stone, air, stone, air]),
            Some(both)
        );
        assert_eq!(
            pale_moss_low_sides(both, stone, air, [air, air, stone, air]),
            Some(south)
        );
        assert_eq!(
            pale_moss_low_sides(both, stone, air, [stone, air, stone, air]),
            None
        );
        for unknown in [None, Some(read("stone_slab[type=bottom]"))] {
            assert_eq!(
                pale_moss_low_sides(base, stone, air, [unknown, air, stone, air]),
                None
            );
        }
        let tall = north.with("north", "tall").unwrap();
        assert_eq!(
            pale_moss_low_sides(tall, stone, air, [stone, air, air, air]),
            Some(north)
        );
        assert_eq!(
            pale_moss_low_sides(base, stone, None, [stone, air, air, air]),
            None
        );
        assert!(!low_pale_carpet_uses_floor(tall, stone_block, Up, || air));
        assert!(!low_pale_carpet_uses_floor(north, stone_block, Up, || Some(base)));
        assert!(low_pale_carpet_uses_floor(north, stone_block, Up, || air));
    }

    #[test]
    fn exact_pale_carpet_bone_meal_creates_a_matching_pair_only_on_stacked_stone() {
        let read = |s| BlockState::parse(s).unwrap();
        let base = read("pale_moss_carpet[bottom=true,north=low]");
        let stone = Some(read("stone"));
        let air = Some(BlockState::AIR);
        let ring = [stone, air, air, air];
        let (lower, upper) = pale_moss_bone_meal(base, stone, air, ring, ring).unwrap();
        assert_eq!(lower, base.with("north", "tall").unwrap());
        assert_eq!(upper, base.with("bottom", "false").unwrap());
        assert!(pale_moss_topper_pair(lower, upper));
        assert!(!pale_moss_topper_pair(base, upper));
        assert!(!pale_moss_topper_pair(lower, upper.with("south", "low").unwrap()));
        assert_eq!(pale_moss_bone_meal(base, stone, stone, ring, ring), None);
        assert_eq!(pale_moss_bone_meal(base, stone, air, ring, [air; 4]), None);
        assert_eq!(
            pale_moss_bone_meal(base, stone, air, ring, [None, air, air, air]),
            None
        );
    }

    #[test]
    fn exact_pale_carpet_pair_retires_unsupported_walls_only() {
        let read = |s: &str| BlockState::parse(s).unwrap();
        let floor = Some(read("stone"));
        let air = Some(BlockState::AIR);
        let ring = [floor, air, floor, air];
        let base = read("pale_moss_carpet[bottom=true,north=tall,south=tall]");
        let top = read("pale_moss_carpet[bottom=false,north=low,south=low]");
        let (lo, hi) =
            pale_moss_pair_after_wall_loss(base, top, floor, ring, [air, air, floor, air]).unwrap();
        assert_eq!(lo.get("north"), Some("low"));
        assert_eq!(hi.get("north"), Some("none"));
        assert!(pale_moss_topper_pair(lo, hi));
        let (lo, hi) = pale_moss_pair_after_wall_loss(lo, hi, floor, [floor, air, air, air], ring).unwrap();
        assert_eq!(lo.get("north"), Some("low"));
        assert_eq!(lo.get("south"), Some("none"));
        assert_eq!(hi, BlockState::AIR);
        assert!(pale_moss_pair_after_wall_loss(base, top, floor, ring, [None, air, floor, air]).is_none());
    }

    #[test]
    fn plain_pale_moss_carpet_accepts_non_air_and_loses_only_its_floor() {
        let read = |s| BlockState::parse(s).unwrap();
        let base = read("pale_moss_carpet[bottom=true,north=none,south=none,east=none,west=none]");
        let floor = BlockPos::new(8, 8, 8);
        let target = floor.relative(Up);
        let ctx = PlaceContext {
            clicked: floor,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 0.0,
            sneaking: false,
            min_y: 0,
            max_y: 128,
        };
        let mut world = rustc_hash::FxHashMap::default();
        for support in ["stone", "stone_slab[type=bottom]", "torch"] {
            let state = read(support);
            world.insert(floor, state);
            assert!(supported(&mut world, base.block_id(), target));
            assert!(plain_pale_carpet_uses_floor(base, state, Up));
            assert!(!plain_pale_carpet_uses_floor(base, state, East));
        }
        world.remove(&floor);
        assert!(!supported(&mut world, base.block_id(), target));
        assert!(!plain_pale_carpet_uses_floor(base, BlockState::AIR, Up));
        for other in [
            base.with("bottom", "false").unwrap(),
            base.with("north", "tall").unwrap(),
            base.with("west", "low").unwrap(),
            read("moss_carpet"),
        ] {
            assert!(!plain_pale_carpet_uses_floor(other, read("stone"), Up));
        }
        // Actual held-item placement has a base even with no wall faces.
        world.insert(floor, read("stone"));
        let placed = place(&mut world, ItemBlock::Block(base.block_id()), &ctx).unwrap();
        assert_eq!(placed.parts, [(target, base)]);
    }

    #[test]
    fn ordinary_moss_carpet_requires_non_air_directly_underneath() {
        let block = |name| BlockState::parse(name).unwrap();
        let moss = block("moss_carpet");
        let target = BlockPos::new(8, 8, 8);
        let mut world = rustc_hash::FxHashMap::default();
        world.insert(target.relative(West), block("stone"));
        assert!(!supported(&mut world, moss.block_id(), target));

        for name in [
            "stone",
            "torch",
            "oak_slab[type=bottom]",
            "air",
            "cave_air",
            "void_air",
        ] {
            let below = block(name);
            world.insert(target.relative(Down), below);
            let expected = !below.is_air();
            assert_eq!(supported(&mut world, moss.block_id(), target), expected, "{name}");
            assert_eq!(moss_carpet_uses_support(moss, below, Up), expected, "{name}");
            for face in [Down, North, South, East, West] {
                assert!(!moss_carpet_uses_support(moss, below, face));
            }
        }
        let stone = block("stone");
        for name in ["pale_moss_carpet", "white_carpet", "moss_block", "air"] {
            assert!(!moss_carpet_uses_support(block(name), stone, Up));
        }
        assert!(!moss_carpet_uses_support(moss, BlockState(u16::MAX), Up));
    }

    #[test]
    fn wool_carpet_uses_any_non_air_below_but_not_to_the_side() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for kind in ["white_carpet", "red_carpet", "black_carpet"] {
            let carpet = block(kind);
            for support in ["stone", "oak_slab[type=bottom]", "oak_stairs[half=bottom]"] {
                let base = block(support);
                for face in Direction::ALL {
                    assert_eq!(wool_carpet_uses_support(carpet, base, face), face == Up);
                }
            }
            assert!(!wool_carpet_uses_support(carpet, BlockState::AIR, Up));
            assert!(!wool_carpet_uses_support(carpet, BlockState(u16::MAX), Up));
        }
        for other in ["moss_carpet", "pale_moss_carpet", "white_wool", "air"] {
            assert!(!wool_carpet_uses_support(block(other), block("stone"), Up));
        }
    }

    #[test]
    fn wet_ceiling_hanging_sign_restores_source_only_on_direct_stone_loss() {
        let block = |s| BlockState::parse(s).unwrap();
        let stone = block("stone");
        let water = Some(block("water[level=0]"));
        for sign in [
            "oak_hanging_sign[attached=false,rotation=0,waterlogged=true]",
            "spruce_hanging_sign[attached=true,rotation=15,waterlogged=true]",
        ] {
            let wet = block(sign);
            for face in Direction::ALL {
                assert_eq!(
                    wet_sign_after_stone_loss(wet, stone, face),
                    if face == Down { water } else { None }
                );
            }
            for ceiling in ["dirt", "stone_slab[type=double]", "air"] {
                assert_eq!(wet_sign_after_stone_loss(wet, block(ceiling), Down), None);
            }
            let dry = wet.with("waterlogged", "false").unwrap();
            assert_eq!(wet_sign_after_stone_loss(dry, stone, Down), None);
        }
        for sign in [
            "oak_sign[waterlogged=true]",
            "oak_wall_sign[waterlogged=true]",
            "oak_wall_hanging_sign[waterlogged=true]",
        ] {
            assert_eq!(wet_sign_after_stone_loss(block(sign), stone, Down), None);
        }
    }

    #[test]
    fn wet_standing_sign_restores_source_only_from_known_dry_stone_floor() {
        let block = |s| BlockState::parse(s).unwrap();
        let stone = block("stone");
        let wet = block("oak_sign[waterlogged=true,rotation=7]");
        assert_eq!(
            wet_sign_after_stone_loss(wet, stone, Up),
            Some(block("water[level=0]"))
        );
        for support in ["stone_slab[type=top]", "stone_slab[type=double]"] {
            assert_eq!(
                wet_sign_after_stone_loss(wet, block(support), Up),
                Some(block("water[level=0]"))
            );
            assert_eq!(wet_sign_after_stone_loss(wet, block(support), East), None);
        }
        for support in [
            "stone_slab[type=bottom]",
            "stone_slab[type=top,waterlogged=true]",
            "oak_slab[type=top]",
        ] {
            assert_eq!(wet_sign_after_stone_loss(wet, block(support), Up), None);
        }
        assert_eq!(wet_sign_after_stone_loss(wet, stone, East), None);
        assert_eq!(wet_sign_after_stone_loss(wet, block("dirt"), Up), None);
        assert_eq!(
            wet_sign_after_stone_loss(block("oak_wall_sign[waterlogged=true]"), stone, Up),
            None
        );
        assert_eq!(
            wet_sign_after_stone_loss(block("oak_sign[waterlogged=false]"), stone, Up),
            None
        );
    }

    #[test]
    fn wet_wall_sign_releases_source_only_at_its_stone_backing() {
        let block = |s: &str| BlockState::parse(s).unwrap();
        let water = block("water[level=0]");
        for name in ["oak_wall_sign", "crimson_wall_sign"] {
            for face in [North, South, East, West] {
                let sign = block(&format!("{name}[facing={},waterlogged=true]", face.name()));
                for cut in Direction::ALL {
                    assert_eq!(
                        wet_sign_after_stone_loss(sign, block("stone"), cut),
                        (cut == face).then_some(water)
                    );
                }
                assert_eq!(
                    wet_sign_after_stone_loss(sign, block("stone_slab[type=double]"), face),
                    None
                );
                assert_eq!(
                    wet_sign_after_stone_loss(
                        sign.with("waterlogged", "false").unwrap(),
                        block("stone"),
                        face
                    ),
                    None
                );
            }
        }
        let hanging = block("oak_wall_hanging_sign[facing=east,waterlogged=true]");
        assert_eq!(wet_sign_after_stone_loss(hanging, block("stone"), East), None);
    }

    #[test]
    fn dry_standing_sign_uses_known_upper_support_only() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for kind in ["oak_sign", "spruce_sign", "bamboo_sign"] {
            let sign = block(kind).with("waterlogged", "false").unwrap();
            for support in ["stone", "oak_slab[type=double]", "oak_slab[type=top]"] {
                let base = block(support);
                for face in Direction::ALL {
                    assert_eq!(dry_standing_sign_uses_support(sign, base, face), face == Up);
                }
            }
            assert!(!dry_standing_sign_uses_support(
                sign,
                block("oak_slab[type=bottom]"),
                Up
            ));
            let wet = sign.with("waterlogged", "true").unwrap();
            assert!(!dry_standing_sign_uses_support(wet, block("stone"), Up));
        }
        for other in [
            "oak_wall_sign",
            "oak_hanging_sign",
            "oak_wall_hanging_sign",
            "air",
        ] {
            assert!(!dry_standing_sign_uses_support(block(other), block("stone"), Up));
        }
    }

    #[test]
    fn weighted_pressure_plates_share_known_upper_support_at_all_power_levels() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for kind in ["light_weighted_pressure_plate", "heavy_weighted_pressure_plate"] {
            for power in 0..=15 {
                let plate = block(&format!("{kind}[power={power}]"));
                for support in [
                    "stone",
                    "stone_slab[type=top]",
                    "oak_stairs[half=top]",
                    "iron_chain[axis=y]",
                ] {
                    assert!(pressure_plate_uses_support(plate, block(support), Up));
                    assert!(!pressure_plate_uses_support(plate, block(support), Down));
                }
                for support in [
                    "air",
                    "stone_slab[type=bottom]",
                    "oak_stairs[half=bottom]",
                    "iron_chain[axis=x]",
                ] {
                    assert!(!pressure_plate_uses_support(plate, block(support), Up));
                }
            }
        }
        assert!(!pressure_plate_uses_support(
            BlockState(u16::MAX),
            block("stone"),
            Up
        ));
    }

    #[test]
    fn ordinary_pressure_plate_support_requires_known_upper_face() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let chain = if BlockState::parse("iron_chain").is_some() {
            "iron_chain"
        } else {
            "chain"
        };
        for plate in [
            "oak_pressure_plate[powered=false]",
            "stone_pressure_plate[powered=true]",
        ] {
            let plate = block(plate);
            for support in [
                "stone",
                "oak_slab[type=double]",
                "oak_slab[type=top]",
                "oak_stairs[half=top]",
            ] {
                assert!(pressure_plate_uses_support(plate, block(support), Up));
                assert!(!pressure_plate_uses_support(plate, block(support), Down));
            }
            assert!(pressure_plate_uses_support(
                plate,
                block(&format!("{chain}[axis=y]")),
                Up
            ));
            assert!(!pressure_plate_uses_support(
                plate,
                block(&format!("{chain}[axis=x]")),
                Up
            ));
            for support in ["air", "oak_slab[type=bottom]", "oak_stairs[half=bottom]"] {
                assert!(!pressure_plate_uses_support(plate, block(support), Up));
            }
        }
        assert!(!pressure_plate_uses_support(
            block("stone_button"),
            block("stone"),
            Up
        ));
    }

    #[test]
    fn inactive_switch_uses_only_its_attachment_face() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        for name in [
            "lever",
            "stone_button",
            "oak_button",
            "spruce_button",
            "cherry_button",
        ] {
            for (mount, expected) in [("floor", Up), ("ceiling", Down), ("wall", West)] {
                let inactive = block(&format!("{name}[face={mount},facing=west,powered=false]"));
                let active = inactive.with("powered", "true").unwrap();
                for face in Direction::ALL {
                    assert_eq!(inactive_switch_uses_face(inactive, face), face == expected);
                    assert!(!inactive_switch_uses_face(active, face));
                }
            }
        }
        let grindstone = block("grindstone[face=floor,facing=west]");
        assert!(!inactive_switch_uses_face(grindstone, Up));
        assert!(known_full_attachment_face(block("oak_slab[type=top]"), Up));
        assert!(known_full_attachment_face(block("oak_slab[type=bottom]"), Down));
        assert!(!known_full_attachment_face(block("oak_slab[type=top]"), Down));
    }

    #[test]
    fn cactus_substrate_loss_is_specific_to_direct_removal() {
        let block = |name| BlockState::parse(name).unwrap();
        let cactus = block("cactus[age=7]");
        for support in ["sand", "red_sand", "cactus"] {
            assert!(cactus_loses_substrate(cactus, block(support), BlockState::AIR));
        }
        assert!(!cactus_loses_substrate(cactus, block("sand"), block("red_sand")));
        assert!(!cactus_loses_substrate(cactus, block("stone"), BlockState::AIR));
        assert!(!cactus_loses_substrate(
            cactus,
            block("sand"),
            BlockState(u16::MAX)
        ));
        assert!(!cactus_loses_substrate(
            block("poppy"),
            block("sand"),
            BlockState::AIR
        ));
        assert!(!cactus_loses_substrate(
            cactus,
            BlockState(u16::MAX),
            BlockState::AIR
        ));
    }

    #[test]
    fn cactus_needs_known_clearance_and_sand_or_cactus() {
        let target = BlockPos::new(8, 4, 8);
        let mut world = rustc_hash::FxHashMap::default();
        let base = target.relative(Down);
        let parse = |s| BlockState::parse(s).unwrap();
        for soil in ["sand", "red_sand", "cactus"] {
            world.insert(base, parse(soil));
            assert!(cactus_supported(&world, target), "{soil}");
        }
        world.insert(base, parse("dirt"));
        assert!(!cactus_supported(&world, target));
        world.insert(base, parse("sand"));
        for side in [North, South, East, West] {
            let neighbor = target.relative(side);
            for blocked in ["stone", "lava", "cactus"] {
                world.insert(neighbor, parse(blocked));
                assert!(!cactus_supported(&world, target));
            }
            world.insert(neighbor, parse("water[level=3]"));
            assert!(cactus_supported(&world, target));
            world.remove(&neighbor);
        }
        world.insert(target.relative(Up), parse("water"));
        assert!(!cactus_supported(&world, target));
        world.insert(target.relative(Up), BlockState(u16::MAX));
        assert!(!cactus_supported(&world, target));
    }

    #[test]
    fn sugar_cane_requires_wet_neighbor_of_loaded_substrate_or_stacks() {
        let target = BlockPos::new(8, 4, 8);
        let base = target.relative(Down);
        let east = base.relative(East);
        let parse = |s| BlockState::parse(s).unwrap();
        let mut world = rustc_hash::FxHashMap::default();
        for dirt in ["sand", "red_sand", "dirt", "grass_block"] {
            world.insert(base, parse(dirt));
            for wet in [
                "water[level=0]",
                "water[level=3]",
                "frosted_ice",
                "oak_slab[waterlogged=true]",
            ] {
                world.insert(east, parse(wet));
                assert!(sugar_cane_supported(&world, target), "{dirt}, {wet}");
            }
            world.insert(east, parse("ice"));
            world.insert(target.relative(East), parse("water[level=0]"));
            assert!(!sugar_cane_supported(&world, target));
        }
        world.insert(east, parse("water[level=0]"));
        world.insert(base, parse("stone"));
        assert!(!sugar_cane_supported(&world, target));
        world.insert(base, parse("sugar_cane"));
        world.remove(&east);
        assert!(sugar_cane_supported(&world, target));
        struct Unloaded;
        impl BlockGetter for Unloaded {
            fn block(&mut self, _pos: BlockPos) -> BlockState {
                panic!("soil query attempted to load unknown data")
            }
        }
        assert!(!sugar_cane_supported(&Unloaded, target));
    }

    #[test]
    fn creative_modern_bushes_distinguish_azalea_clay_and_refuse_stone() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let clicked = BlockPos::new(8, 4, 8);
        let target = clicked.relative(Up);
        let ctx = PlaceContext {
            clicked,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 45.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        let mut world = rustc_hash::FxHashMap::default();
        for (plant, clay) in [
            ("azalea", true),
            ("flowering_azalea", true),
            ("cherry_sapling", false),
            ("pale_oak_sapling", false),
        ] {
            let item = super::super::item_block(item_by_name(plant).unwrap()).unwrap();
            let state = block(plant);
            for (floor, valid) in [
                ("dirt", true),
                ("farmland", true),
                ("clay", clay),
                ("stone", false),
            ] {
                world.insert(clicked, block(floor));
                let result = place_with_crop_soil(&mut world, item, &ctx);
                assert_eq!(
                    result.as_ref().map(|plan| plan.parts.as_slice()),
                    valid.then_some(&[(target, state)][..])
                );
                assert_eq!(
                    super::super::crop_soil::supports(state, block(floor)),
                    Some(valid)
                );
            }
            assert_eq!(
                super::super::crop_soil::supports(state, BlockState::AIR),
                Some(false)
            );
        }
    }

    #[test]
    fn creative_bamboo_planting_requires_known_dry_space_on_native_soil() {
        let block = |name: &str| BlockState::parse(name).unwrap();
        let clicked = BlockPos::new(8, 4, 8);
        let target = clicked.relative(Up);
        let ctx = PlaceContext {
            clicked,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 45.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        let item = super::super::item_block(item_by_name("bamboo").unwrap()).unwrap();
        let mut world = rustc_hash::FxHashMap::default();
        for soil in ["dirt", "grass_block", "moss_block", "mud", "red_sand", "gravel"] {
            world.insert(clicked, block(soil));
            let result = place_with_crop_soil(&mut world, item, &ctx).unwrap();
            assert_eq!(result.parts.as_slice(), &[(target, block("bamboo_sapling"))]);
        }
        world.insert(clicked, block("stone"));
        assert!(place_with_crop_soil(&mut world, item, &ctx).is_none());
        world.insert(clicked, block("sand"));
        world.insert(target, block("water"));
        assert!(place_with_crop_soil(&mut world, item, &ctx).is_none());
        world.remove(&target);
        world.insert(target.relative(Up), block("bamboo"));
        assert!(place_with_crop_soil(&mut world, item, &ctx).is_none());
    }

    #[test]
    fn creative_soil_entry_respects_loaded_farmland_and_keeps_old_placement_separate() {
        let clicked = BlockPos::new(8, 4, 8);
        let target = clicked.relative(Up);
        let ctx = PlaceContext {
            clicked,
            face: Up,
            cursor: [0.5, 1.0, 0.5],
            yaw: 0.0,
            pitch: 45.0,
            sneaking: false,
            min_y: 0,
            max_y: 255,
        };
        let mut world = rustc_hash::FxHashMap::default();
        for (item, expected) in [
            ("wheat_seeds", "wheat"),
            ("carrot", "carrots"),
            ("potato", "potatoes"),
            ("beetroot_seeds", "beetroots"),
        ] {
            let item = super::super::item_block(item_by_name(item).unwrap()).unwrap();
            world.insert(clicked, BlockState::parse("farmland[moisture=7]").unwrap());
            let actual = place_with_crop_soil(&mut world, item, &ctx).unwrap();
            assert_eq!(actual.parts.len(), 1);
            assert_eq!(actual.parts[0].0, target);
            assert_eq!(actual.parts[0].1.block().name, expected);
            world.insert(clicked, BlockState::parse("stone").unwrap());
            assert!(place_with_crop_soil(&mut world, item, &ctx).is_none());
            assert!(place(&mut world, item, &ctx).is_some());
        }
    }
    #[test]
    fn vine_peels_only_exact_removed_wall_and_leaves_overhead_unknowns() {
        let v = BlockState::parse("vine[east=true,north=false,south=false,up=false,west=true]").unwrap();
        let stone = BlockState::default_of("stone").unwrap();
        let air = Some(BlockState::AIR);
        let one = v.with("west", "false").unwrap();
        assert_eq!(dry_vine_after_support_loss(v, stone, air, East), Some(one));
        assert_eq!(
            dry_vine_after_support_loss(one, stone, air, West),
            Some(BlockState::AIR)
        );
        assert_eq!(dry_vine_after_support_loss(v, stone, air, North), None);
        assert_eq!(dry_vine_after_support_loss(v, stone, air, Up), None);
        assert_eq!(dry_vine_after_support_loss(v, stone, Some(v), East), None);
        assert_eq!(dry_vine_after_support_loss(v, stone, None, East), None);
        assert_eq!(dry_vine_after_support_loss(v, BlockState::AIR, air, East), None);
    }
}
