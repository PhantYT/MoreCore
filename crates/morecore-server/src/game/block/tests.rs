use morecore_data::BlockState;
use morecore_types::{BlockPos, Direction};
use rustc_hash::FxHashMap;

use super::*;

type World = FxHashMap<BlockPos, BlockState>;

fn state(s: &str) -> BlockState {
    BlockState::parse(s).unwrap_or_else(|| panic!("bad state {s}"))
}

fn item(name: &str) -> ItemBlock {
    item_block(morecore_data::item_by_name(name).unwrap()).unwrap_or_else(|| panic!("{name} places nothing"))
}

/// A stone block standing on the floor, to click its sides.
const PILLAR: BlockPos = BlockPos::new(2, 1, 2);

/// A stone floor at y = 0 for x and z in -5..=5, and the pillar.
fn floor() -> World {
    let mut w = World::default();
    let stone = state("stone");
    for x in -5..=5 {
        for z in -5..=5 {
            w.insert(BlockPos::new(x, 0, z), stone);
        }
    }
    w.insert(PILLAR, stone);
    w
}

/// Clicking the middle of a side face of the pillar.
fn on_side(face: Direction) -> PlaceContext {
    let [x, _, z] = face.normal();
    PlaceContext {
        clicked: PILLAR,
        face,
        cursor: [0.5 + x as f32 * 0.5, 0.5, 0.5 + z as f32 * 0.5],
        ..on_floor()
    }
}

/// Clicking the top face of the floor block (0, 0, 0) at its centre, looking south and down.
fn on_floor() -> PlaceContext {
    PlaceContext {
        clicked: BlockPos::new(0, 0, 0),
        face: Direction::Up,
        cursor: [0.5, 1.0, 0.5],
        yaw: 0.0,
        pitch: 30.0,
        sneaking: false,
        min_y: -64,
        max_y: 319,
    }
}

fn place_one(w: &mut World, name: &str, ctx: &PlaceContext) -> Option<(BlockPos, BlockState)> {
    let p = place(w, item(name), ctx)?;
    assert_eq!(p.parts.len(), 1, "{name}: {:?}", p.parts);
    Some(p.parts[0])
}

fn apply(w: &mut World, p: &Placement) {
    for &(pos, s) in &p.parts {
        w.insert(pos, s);
    }
}

#[test]
fn items_map_to_blocks() {
    let block = |n: &str| morecore_data::block::block_by_name(n).unwrap();
    assert_eq!(item("stone"), ItemBlock::Block(block("stone")));
    assert_eq!(item("redstone"), ItemBlock::Block(block("redstone_wire")));
    assert_eq!(item("wheat_seeds"), ItemBlock::Block(block("wheat")));
    for (it, standing, wall) in [
        ("torch", "torch", "wall_torch"),
        ("soul_torch", "soul_torch", "soul_wall_torch"),
        ("redstone_torch", "redstone_torch", "redstone_wall_torch"),
        ("oak_sign", "oak_sign", "oak_wall_sign"),
        (
            "dark_oak_hanging_sign",
            "dark_oak_hanging_sign",
            "dark_oak_wall_hanging_sign",
        ),
        ("white_banner", "white_banner", "white_wall_banner"),
        (
            "wither_skeleton_skull",
            "wither_skeleton_skull",
            "wither_skeleton_wall_skull",
        ),
        ("player_head", "player_head", "player_wall_head"),
        (
            "dead_tube_coral_fan",
            "dead_tube_coral_fan",
            "dead_tube_coral_wall_fan",
        ),
    ] {
        assert_eq!(
            item(it),
            ItemBlock::StandingOrWall {
                standing: block(standing),
                wall: block(wall)
            },
            "{it}"
        );
    }
    for none in ["diamond", "air", "lily_pad", "water_bucket", "stick"] {
        let id = morecore_data::item_by_name(none).unwrap();
        assert_eq!(item_block(id), None, "{none}");
    }
}

#[test]
fn picking_blocks_gives_their_items() {
    let it = |n: &str| morecore_data::item_by_name(n);
    assert_eq!(pick_item(state("stone")), it("stone"));
    assert_eq!(pick_item(state("wall_torch[facing=east]")), it("torch"));
    assert_eq!(pick_item(state("redstone_wire")), it("redstone"));
    assert_eq!(pick_item(state("potted_poppy")), it("poppy"));
    assert_eq!(pick_item(state("kelp_plant")), it("kelp"));
    assert_eq!(pick_item(state("oak_wall_hanging_sign")), it("oak_hanging_sign"));
    assert_eq!(pick_item(BlockState::AIR), None);
}

#[test]
fn simple_block_goes_on_the_clicked_face() {
    let mut w = floor();
    let (pos, s) = place_one(&mut w, "stone", &on_floor()).unwrap();
    assert_eq!((pos, s), (BlockPos::new(0, 1, 0), state("stone")));
    let side = on_side(Direction::East);
    assert_eq!(
        place_one(&mut w, "dirt", &side).unwrap().0,
        BlockPos::new(3, 1, 2)
    );
}

#[test]
fn replaceable_blocks_are_replaced_in_place() {
    let mut w = floor();
    w.insert(BlockPos::new(0, 1, 0), state("short_grass"));
    let ctx = PlaceContext {
        clicked: BlockPos::new(0, 1, 0),
        face: Direction::North,
        ..on_floor()
    };
    assert_eq!(
        place_one(&mut w, "stone", &ctx).unwrap().0,
        BlockPos::new(0, 1, 0)
    );
    // Grass does not replace grass: it goes next to it.
    assert_eq!(
        place_one(&mut w, "short_grass", &ctx).unwrap().0,
        BlockPos::new(0, 1, -1)
    );
}

#[test]
fn trapdoors_distinguish_side_mounts_from_replacement_orientation() {
    let mut w = floor();
    for name in ["oak_trapdoor", "iron_trapdoor"] {
        for hit_y in [0.25, 0.5, 0.75] {
            let mut ctx = on_side(Direction::East);
            ctx.cursor[1] = hit_y;
            w.insert(PILLAR, state("stone"));
            let (pos, mounted) = place_one(&mut w, name, &ctx).unwrap();
            assert_eq!(pos, PILLAR.relative(Direction::East));
            assert_eq!(mounted.get("facing"), Some("east"));
            assert_eq!(
                mounted.get("half"),
                Some(if hit_y > 0.5 { "top" } else { "bottom" })
            );

            w.insert(PILLAR, state("snow[layers=1]"));
            let (pos, replaced) = place_one(&mut w, name, &ctx).unwrap();
            assert_eq!(pos, PILLAR);
            assert_eq!(replaced.get("facing"), Some("north"));
            assert_eq!(replaced.get("half"), Some("top"));
            assert_eq!(replaced.get("waterlogged"), Some("false"));

            ctx.face = Direction::Up;
            let (pos, from_top) = place_one(&mut w, name, &ctx).unwrap();
            assert_eq!(pos, PILLAR);
            assert_eq!(from_top.get("facing"), Some("north"));
            assert_eq!(from_top.get("half"), Some("bottom"));
        }
    }
}

#[test]
fn pillars_follow_the_clicked_axis() {
    let mut w = floor();
    let east = on_side(Direction::East);
    assert_eq!(
        place_one(&mut w, "oak_log", &east).unwrap().1,
        state("oak_log[axis=x]")
    );
    assert_eq!(
        place_one(&mut w, "oak_log", &on_floor()).unwrap().1,
        state("oak_log[axis=y]")
    );
}

#[test]
fn stairs_and_slabs_take_the_clicked_half() {
    let mut w = floor();
    // Looking south: stairs face south, bottom half on a floor.
    let (_, s) = place_one(&mut w, "oak_stairs", &on_floor()).unwrap();
    assert_eq!(s, state("oak_stairs[facing=south,half=bottom]"));
    // High on a side face: top half.
    let high = PlaceContext {
        cursor: [0.5, 0.75, 0.0],
        yaw: 180.0,
        ..on_side(Direction::North)
    };
    let (_, s) = place_one(&mut w, "oak_stairs", &high).unwrap();
    assert_eq!(s, state("oak_stairs[facing=north,half=top]"));
    let (_, s) = place_one(&mut w, "oak_slab", &high).unwrap();
    assert_eq!(s, state("oak_slab[type=top]"));

    // A bottom slab, then the same slab clicked on its top face: one double slab.
    let p = place(&mut w, item("oak_slab"), &on_floor()).unwrap();
    assert_eq!(
        p.parts,
        vec![(BlockPos::new(0, 1, 0), state("oak_slab[type=bottom]"))]
    );
    apply(&mut w, &p);
    let on_slab = PlaceContext {
        clicked: BlockPos::new(0, 1, 0),
        cursor: [0.5, 0.5, 0.5],
        ..on_floor()
    };
    let (pos, s) = place_one(&mut w, "oak_slab", &on_slab).unwrap();
    assert_eq!((pos, s), (BlockPos::new(0, 1, 0), state("oak_slab[type=double]")));
    // Another slab type does not merge.
    assert_eq!(
        place_one(&mut w, "stone_slab", &on_slab).unwrap().0,
        BlockPos::new(0, 2, 0)
    );
}

#[test]
fn facing_rules() {
    let mut w = floor();
    // Player looks south (yaw 0).
    let get =
        |w: &mut World, name: &str, ctx: &PlaceContext| place_one(w, name, ctx).unwrap().1.get("facing");
    assert_eq!(
        get(&mut w, "furnace", &on_floor()),
        Some("north"),
        "faces the player"
    );
    assert_eq!(get(&mut w, "chest", &on_floor()), Some("north"));
    assert_eq!(get(&mut w, "oak_fence_gate", &on_floor()), Some("south"));
    assert_eq!(
        get(&mut w, "anvil", &on_floor()),
        Some("west"),
        "clockwise of south"
    );
    // Looking down at 45°: horizontal still wins; straight down: vertical.
    assert_eq!(get(&mut w, "piston", &on_floor()), Some("north"));
    let down = PlaceContext {
        pitch: 80.0,
        ..on_floor()
    };
    assert_eq!(get(&mut w, "piston", &down), Some("up"));
    assert_eq!(get(&mut w, "observer", &down), Some("down"));
    assert_eq!(get(&mut w, "dispenser", &down), Some("up"));
    let east = on_side(Direction::East);
    assert_eq!(get(&mut w, "end_rod", &east), Some("east"));
    assert_eq!(
        get(&mut w, "hopper", &east),
        Some("west"),
        "outputs into the clicked block"
    );
    assert_eq!(get(&mut w, "hopper", &on_floor()), Some("down"));
}

#[test]
fn looking_directions() {
    let ctx = |yaw: f32, pitch: f32| PlaceContext {
        yaw,
        pitch,
        ..on_floor()
    };
    assert_eq!(ctx(0.0, 0.0).horizontal_direction(), Direction::South);
    assert_eq!(ctx(90.0, 0.0).horizontal_direction(), Direction::West);
    assert_eq!(ctx(-180.0, 0.0).horizontal_direction(), Direction::North);
    assert_eq!(ctx(-90.0, 0.0).horizontal_direction(), Direction::East);
    assert_eq!(ctx(44.0, 0.0).horizontal_direction(), Direction::South);
    assert_eq!(ctx(46.0, 0.0).horizontal_direction(), Direction::West);
    assert_eq!(ctx(0.0, -60.0).nearest_looking_direction(), Direction::Up);
    assert_eq!(ctx(270.0, 30.0).nearest_looking_direction(), Direction::East);
}

#[test]
fn doors_and_beds_have_two_parts() {
    let mut w = floor();
    let p = place(&mut w, item("oak_door"), &on_floor()).unwrap();
    let lower = state("oak_door[facing=south,half=lower,hinge=left]");
    assert_eq!(p.parts[0].0, BlockPos::new(0, 1, 0));
    assert_eq!(p.parts[0].1.get("half"), Some("lower"));
    assert_eq!(p.parts[0].1.get("facing"), lower.get("facing"));
    assert_eq!(p.parts[1].0, BlockPos::new(0, 2, 0));
    assert_eq!(p.parts[1].1.get("half"), Some("upper"));
    assert_eq!(p.parts[1].1.get("hinge"), p.parts[0].1.get("hinge"));
    apply(&mut w, &p);
    assert_eq!(
        other_part(&mut w, BlockPos::new(0, 1, 0), p.parts[0].1),
        Some(BlockPos::new(0, 2, 0))
    );
    assert_eq!(
        other_part(&mut w, BlockPos::new(0, 2, 0), p.parts[1].1),
        Some(BlockPos::new(0, 1, 0))
    );

    // No room for the upper half: nothing is placed.
    w.insert(BlockPos::new(2, 2, 0), state("stone"));
    let blocked = PlaceContext {
        clicked: BlockPos::new(2, 0, 0),
        ..on_floor()
    };
    assert_eq!(place(&mut w, item("oak_door"), &blocked), None);
    // Too high for the upper half.
    let top = PlaceContext {
        max_y: 1,
        clicked: BlockPos::new(3, 0, 0),
        ..on_floor()
    };
    assert_eq!(place(&mut w, item("tall_grass"), &top), None);

    let p = place(
        &mut w,
        item("red_bed"),
        &PlaceContext {
            clicked: BlockPos::new(-3, 0, -3),
            ..on_floor()
        },
    )
    .unwrap();
    assert_eq!(
        p.parts,
        vec![
            (BlockPos::new(-3, 1, -3), state("red_bed[facing=south,part=foot]")),
            (BlockPos::new(-3, 1, -2), state("red_bed[facing=south,part=head]")),
        ]
    );
    apply(&mut w, &p);
    assert_eq!(
        other_part(&mut w, BlockPos::new(-3, 1, -2), p.parts[1].1),
        Some(BlockPos::new(-3, 1, -3))
    );
    assert_eq!(other_part(&mut w, BlockPos::new(0, 0, 0), state("stone")), None);
}

#[test]
fn door_hinge_follows_the_click_and_neighbours() {
    let mut w = floor();
    // Facing south, the player's left is east. Clicking the east half of the floor block puts
    // the hinge left (east); the west half, right.
    let at = |x: f32| PlaceContext {
        cursor: [x, 1.0, 0.5],
        ..on_floor()
    };
    let hinge =
        |w: &mut World, ctx: &PlaceContext| place(w, item("oak_door"), ctx).unwrap().parts[0].1.get("hinge");
    assert_eq!(hinge(&mut w, &at(0.8)), Some("left"));
    assert_eq!(hinge(&mut w, &at(0.2)), Some("right"));
    // A wall on the right (west) side turns the hinge right whatever the click.
    w.insert(BlockPos::new(-1, 1, 0), state("stone"));
    w.insert(BlockPos::new(-1, 2, 0), state("stone"));
    assert_eq!(hinge(&mut w, &at(0.8)), Some("right"));
    let west = BlockPos::new(-1, 1, 0);
    let east = BlockPos::new(1, 1, 0);
    w.remove(&west.relative(Direction::Up));
    // Glass has a full collision cube; opacity is not the hinge criterion.
    w.insert(west, state("blue_stained_glass"));
    assert_eq!(hinge(&mut w, &at(0.8)), Some("right"));
    w.insert(west, state("stone_slab[type=double]"));
    assert_eq!(hinge(&mut w, &at(0.8)), Some("right"));
    for partial in ["stone_slab[type=top]", "oak_stairs[half=top]", "glass_pane"] {
        w.insert(west, state(partial));
        assert_eq!(hinge(&mut w, &at(0.8)), Some("left"), "{partial}");
    }
    w.remove(&west);
    w.insert(east, state("spruce_door[half=upper]"));
    assert_eq!(hinge(&mut w, &at(0.8)), Some("left"));
    // A lower door of different material still pairs its hinges.
    w.insert(east, state("spruce_door[half=lower]"));
    assert_eq!(hinge(&mut w, &at(0.8)), Some("right"));
    w.insert(west, state("birch_door[half=lower]"));
    assert_eq!(hinge(&mut w, &at(0.8)), Some("left"));
}

#[test]
fn torches_signs_and_heads() {
    let mut w = floor();
    assert_eq!(place_one(&mut w, "torch", &on_floor()).unwrap().1, state("torch"));
    let side = on_side(Direction::East);
    let (pos, s) = place_one(&mut w, "torch", &side).unwrap();
    assert_eq!(
        (pos, s),
        (BlockPos::new(3, 1, 2), state("wall_torch[facing=east]"))
    );
    // Nothing to stand on: a side face of a floating block.
    let floating = PlaceContext {
        clicked: BlockPos::new(0, 5, 0),
        face: Direction::North,
        ..on_floor()
    };
    w.insert(BlockPos::new(0, 5, 0), state("stone"));
    assert_eq!(place_one(&mut w, "poppy", &floating), None);
    assert!(
        place_one(&mut w, "torch", &floating).is_some(),
        "a wall torch holds on the side"
    );

    // Signs show their front to the player (looking south: front to the north, rotation 8).
    let (_, s) = place_one(&mut w, "oak_sign", &on_floor()).unwrap();
    assert_eq!(s.get("rotation"), Some("8"));
    let (_, s) = place_one(&mut w, "skeleton_skull", &on_floor()).unwrap();
    assert_eq!(s.get("rotation"), Some("0"));
    let (_, s) = place_one(&mut w, "skeleton_skull", &side).unwrap();
    assert_eq!(s, state("skeleton_wall_skull[facing=east]"));
}

#[test]
fn buttons_attach_to_the_clicked_face() {
    let mut w = floor();
    let north = on_side(Direction::North);
    let (_, s) = place_one(&mut w, "stone_button", &north).unwrap();
    assert_eq!(s, state("stone_button[face=wall,facing=north]"));
    let (_, s) = place_one(&mut w, "lever", &on_floor()).unwrap();
    assert_eq!(s, state("lever[face=floor,facing=south]"));
}

#[test]
fn water_and_stacking() {
    let mut w = floor();
    w.insert(BlockPos::new(0, 1, 0), state("water"));
    let (pos, s) = place_one(&mut w, "oak_slab", &on_floor()).unwrap();
    assert_eq!(
        (pos, s),
        (
            BlockPos::new(0, 1, 0),
            state("oak_slab[type=bottom,waterlogged=true]")
        )
    );
    assert_eq!(remains_of(s), state("water"));
    assert_eq!(remains_of(state("stone")), BlockState::AIR);
    assert_eq!(
        place_one(&mut w, "seagrass", &on_floor()).unwrap().1,
        state("seagrass")
    );
    assert_eq!(
        place_one(
            &mut w,
            "seagrass",
            &PlaceContext {
                clicked: BlockPos::new(1, 0, 0),
                ..on_floor()
            }
        ),
        None,
        "seagrass needs water"
    );

    let mut w = floor();
    for n in 1..=4 {
        let p = place(&mut w, item("candle"), &on_floor()).unwrap();
        assert_eq!(p.parts[0].1.get("candles"), Some(n.to_string().as_str()));
        apply(&mut w, &p);
    }
    // A fifth candle does not fit in: candles hold up to four.
    let on_candles = PlaceContext {
        clicked: BlockPos::new(0, 1, 0),
        ..on_floor()
    };
    let fifth = place_one(&mut w, "candle", &on_candles).map(|(pos, _)| pos);
    assert_ne!(fifth, Some(BlockPos::new(0, 1, 0)));

    let mut w = floor();
    let p = place(&mut w, item("snow"), &on_floor()).unwrap();
    apply(&mut w, &p);
    let on_snow = PlaceContext {
        clicked: BlockPos::new(0, 1, 0),
        ..on_floor()
    };
    let (pos, s) = place_one(&mut w, "snow", &on_snow).unwrap();
    assert_eq!((pos, s.get("layers")), (BlockPos::new(0, 1, 0), Some("2")));
}

#[test]
fn leaves_rails_and_wire() {
    let mut w = floor();
    assert_eq!(
        place_one(&mut w, "oak_leaves", &on_floor())
            .unwrap()
            .1
            .get("persistent"),
        Some("true")
    );
    assert_eq!(
        place_one(&mut w, "rail", &on_floor()).unwrap().1.get("shape"),
        Some("north_south")
    );
    let wire = place_one(&mut w, "redstone", &on_floor()).unwrap().1;
    assert_eq!(
        (wire.get("north"), wire.get("east")),
        (Some("side"), Some("side"))
    );
}

#[test]
fn height_limits() {
    let mut w = floor();
    let ctx = PlaceContext {
        max_y: 0,
        ..on_floor()
    };
    assert_eq!(place(&mut w, item("stone"), &ctx), None);
    let ctx = PlaceContext {
        min_y: 1,
        face: Direction::Down,
        ..on_floor()
    };
    assert_eq!(place(&mut w, item("stone"), &ctx), None);
}

#[test]
fn block_uses() {
    assert!(takes_click(state("chest")));
    assert!(takes_click(state("oak_door")));
    assert!(takes_click(state("oak_wall_sign")));
    assert!(!takes_click(state("iron_door")));
    assert!(!takes_click(state("stone")));
    assert!(is_admin_block(state("command_block")));
    assert!(!is_admin_block(state("stone")));
}
