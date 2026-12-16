//! Byte-level checks of packet layouts per version (cross-checked with `tools/protodump.py`).

use morecore_data::packets::{PlayC2S, PlayS2C};
use morecore_text::Text;
use morecore_types::{BlockPos, GameMode, ProtocolVersion};

use super::play::*;
use super::*;
use crate::codec::Reader;

use ProtocolVersion::{V1_16_5, V1_21_4, V1_21_11};

fn body<P: Clientbound>(p: &P, v: ProtocolVersion) -> Vec<u8> {
    let mut out = Vec::new();
    p.encode_body(&mut out, v).unwrap();
    out
}

fn join_game() -> JoinGame<'static> {
    JoinGame {
        entity_id: 7,
        hardcore: false,
        game_mode: GameMode::Creative,
        previous_game_mode: None,
        world_names: &["minecraft:overworld", "minecraft:the_nether", "minecraft:the_end"],
        dimension_type: "minecraft:overworld",
        world_name: "minecraft:overworld",
        hashed_seed: 42,
        max_players: 20,
        view_distance: 10,
        simulation_distance: 8,
        reduced_debug_info: false,
        enable_respawn_screen: true,
        do_limited_crafting: false,
        is_debug: false,
        is_flat: true,
        death_location: None,
        portal_cooldown: 0,
        sea_level: 63,
        enforces_secure_chat: false,
    }
}

#[test]
fn well_known_ids() {
    // Values from the protocol documentation, as a guard against table mix-ups.
    let jg = join_game();
    assert_eq!(jg.id(V1_16_5), Some(0x24));
    assert_eq!(jg.id(V1_21_4), Some(0x2C));
    assert_eq!(jg.id(V1_21_11), Some(0x30));
    let ka = KeepAliveS2C { id: 1 };
    assert_eq!(ka.id(V1_16_5), Some(0x1F));
    assert_eq!(ka.id(V1_21_4), Some(0x27));
    assert_eq!(ka.id(V1_21_11), Some(0x2B));
}

#[test]
fn join_game_1_16_5_parses_back() {
    let b = body(&join_game(), V1_16_5);
    let mut r = Reader::new(&b);
    assert_eq!(r.i32().unwrap(), 7);
    assert!(!r.bool().unwrap());
    assert_eq!(r.u8().unwrap(), 1); // creative
    assert_eq!(r.u8().unwrap(), 0xFF); // no previous mode
    assert_eq!(r.varint().unwrap(), 3);
    for _ in 0..3 {
        r.string(MAX_STRING).unwrap();
    }
    let codec = r.nbt(V1_16_5).unwrap().expect("dimension codec");
    assert!(codec.get_compound("minecraft:dimension_type").is_some());
    assert!(codec.get_compound("minecraft:worldgen/biome").is_some());
    let dim = r.nbt(V1_16_5).unwrap().expect("dimension type");
    assert!(dim.get("height").is_some() || dim.get("logical_height").is_some());
    assert_eq!(r.string(MAX_STRING).unwrap(), "minecraft:overworld");
    assert_eq!(r.i64().unwrap(), 42);
    assert_eq!(r.varint().unwrap(), 20);
    assert_eq!(r.varint().unwrap(), 10);
    assert!(!r.bool().unwrap()); // reduced debug info
    assert!(r.bool().unwrap()); // respawn screen
    assert!(!r.bool().unwrap()); // debug
    assert!(r.bool().unwrap()); // flat
    r.finish().unwrap();
}

#[test]
fn join_game_1_21_parses_back() {
    for v in [V1_21_4, V1_21_11] {
        let b = body(&join_game(), v);
        let mut r = Reader::new(&b);
        assert_eq!(r.i32().unwrap(), 7);
        assert!(!r.bool().unwrap());
        assert_eq!(r.varint().unwrap(), 3);
        for _ in 0..3 {
            r.string(MAX_STRING).unwrap();
        }
        assert_eq!(r.varint().unwrap(), 20);
        assert_eq!(r.varint().unwrap(), 10);
        assert_eq!(r.varint().unwrap(), 8);
        assert!(!r.bool().unwrap());
        assert!(r.bool().unwrap());
        assert!(!r.bool().unwrap());
        let dim = r.varint().unwrap();
        assert_eq!(
            Some(dim),
            synced_registry_id(v, "minecraft:dimension_type", "minecraft:overworld")
        );
        assert_eq!(r.string(MAX_STRING).unwrap(), "minecraft:overworld");
        assert_eq!(r.i64().unwrap(), 42);
        assert_eq!(r.u8().unwrap(), 1);
        assert_eq!(r.u8().unwrap(), 0xFF);
        assert!(!r.bool().unwrap());
        assert!(r.bool().unwrap());
        assert!(!r.bool().unwrap()); // no death location
        assert_eq!(r.varint().unwrap(), 0);
        assert_eq!(r.varint().unwrap(), 63);
        assert!(!r.bool().unwrap());
        r.finish().unwrap();
    }
}

#[test]
fn dimensions_match_the_vanilla_registry_on_each_supported_client() {
    use morecore_types::Dimension;

    for dim in Dimension::ALL {
        let key = dim.key();
        for v in ProtocolVersion::ALL {
            let raw = if v == V1_16_5 {
                morecore_data::legacy_dimension_type(key).unwrap()
            } else {
                let registry = morecore_data::SYNCED_REGISTRIES[v.index()]
                    .iter()
                    .find(|r| r.id == "minecraft:dimension_type")
                    .unwrap();
                let id = synced_registry_id(v, registry.id, key).unwrap() as usize;
                assert_eq!(registry.entries[id].key, key);
                registry.entries[id].nbt_payload()
            };
            let mut nbt = vec![10];
            if v == V1_16_5 {
                nbt.extend([0, 0]);
            }
            nbt.extend(raw);
            let d = Reader::new(&nbt).nbt(v).unwrap().unwrap();
            assert_eq!(
                d.get_i64("has_skylight"),
                Some(i64::from(dim.has_skylight_for(v))),
                "{key} {v:?}"
            );
            let logical = if v == V1_16_5 && dim == Dimension::Overworld {
                256
            } else {
                dim.logical_height()
            };
            assert_eq!(
                d.get_i64("logical_height"),
                Some(i64::from(logical)),
                "{key} {v:?}"
            );
            if v.has_configuration_state() {
                assert_eq!(d.get_i64("min_y"), Some(i64::from(dim.min_y())), "{key} {v:?}");
                assert_eq!(d.get_i64("height"), Some(i64::from(dim.height())), "{key} {v:?}");
            }
            let mut join = join_game();
            join.dimension_type = key;
            join.world_name = key;
            assert!(!body(&join, v).is_empty());
        }
    }
}

#[test]
fn join_game_unknown_dimension_is_an_error() {
    let mut jg = join_game();
    jg.dimension_type = "minecraft:does_not_exist";
    for v in ProtocolVersion::ALL {
        let mut out = Vec::new();
        assert!(jg.encode_body(&mut out, v).is_err(), "{v:?}");
    }
}

fn respawn() -> Respawn<'static> {
    Respawn {
        dimension_type: "minecraft:the_nether",
        world_name: "morecore:nether",
        game_mode: GameMode::Creative,
        previous_game_mode: None,
        hashed_seed: 42,
        is_debug: false,
        is_flat: true,
        death_location: Some(("minecraft:overworld", BlockPos::new(-8, 64, 9))),
        portal_cooldown: 300,
        sea_level: 32,
        keep_data: Respawn::KEEP_ALL,
    }
}

#[test]
fn respawn_legacy_contains_dimension_nbt_and_copy_boolean() {
    let mut packet = respawn();
    assert_eq!(packet.id(V1_16_5), Some(0x39));
    let bytes = body(&packet, V1_16_5);
    let mut r = Reader::new(&bytes);
    let dim = r.nbt(V1_16_5).unwrap().unwrap();
    assert_eq!(dim.get_str("effects"), Some("minecraft:the_nether"));
    assert_eq!(r.string(MAX_STRING).unwrap(), "morecore:nether");
    assert_eq!(r.i64().unwrap(), 42);
    assert_eq!(r.u8().unwrap(), 1);
    assert_eq!(r.u8().unwrap(), 0xFF);
    assert!(!r.bool().unwrap());
    assert!(r.bool().unwrap());
    assert!(r.bool().unwrap());
    r.finish().unwrap();
    packet.keep_data = 0;
    assert_eq!(body(&packet, V1_16_5).last(), Some(&0));
}

#[test]
fn respawn_modern_contains_registry_id_spawn_info_and_keep_flags() {
    let mut packet = respawn();
    assert_eq!(packet.id(V1_21_4), Some(0x4C));
    assert_eq!(packet.id(V1_21_11), Some(0x50));
    for v in [V1_21_4, V1_21_11] {
        let bytes = body(&packet, v);
        let mut r = Reader::new(&bytes);
        assert_eq!(r.varint().unwrap(), 3); // minecraft:the_nether registry index
        assert_eq!(r.string(MAX_STRING).unwrap(), "morecore:nether");
        assert_eq!(r.i64().unwrap(), 42);
        assert_eq!(r.u8().unwrap(), 1);
        assert_eq!(r.u8().unwrap(), 0xFF);
        assert!(!r.bool().unwrap());
        assert!(r.bool().unwrap());
        assert!(r.bool().unwrap());
        assert_eq!(r.string(MAX_STRING).unwrap(), "minecraft:overworld");
        assert_eq!(r.position().unwrap(), BlockPos::new(-8, 64, 9));
        assert_eq!(r.varint().unwrap(), 300);
        assert_eq!(r.varint().unwrap(), 32);
        assert_eq!(r.u8().unwrap(), 3);
        r.finish().unwrap();
    }
    packet.death_location = None;
    packet.keep_data = Respawn::KEEP_ENTITY_DATA;
    for v in [V1_21_4, V1_21_11] {
        let bytes = body(&packet, v);
        assert_eq!(&bytes[bytes.len() - 5..], &[0, 0xAC, 0x02, 32, 2]);
    }
}

#[test]
fn respawn_rejects_unknown_dimension_type() {
    let mut packet = respawn();
    packet.dimension_type = "minecraft:unknown_dimension";
    for v in ProtocolVersion::ALL {
        let mut out = Vec::new();
        assert!(packet.encode_body(&mut out, v).is_err());
        assert!(out.is_empty());
    }
}

#[test]
fn difficulty_and_held_item_width() {
    let d = ChangeDifficulty {
        difficulty: 2,
        locked: true,
    };
    assert_eq!(body(&d, V1_16_5), [2, 1]);
    assert_eq!(body(&d, V1_21_4), [2, 1]);
    assert_eq!(body(&d, V1_21_11), [2, 1]); // VarInt, same bytes for small values
    let h = SetHeldItem { slot: 5 };
    assert_eq!(body(&h, V1_16_5), [5]);
    assert_eq!(body(&h, V1_21_11), [5]);
}

#[test]
fn spawn_position_layouts() {
    let p = SetDefaultSpawnPosition {
        dimension: "minecraft:overworld",
        pos: BlockPos::new(1, 64, -1),
        yaw: 90.0,
        pitch: 0.0,
    };
    assert_eq!(body(&p, V1_16_5).len(), 8);
    assert_eq!(body(&p, V1_21_4).len(), 12);
    let b = body(&p, V1_21_11);
    assert_eq!(b.len(), 1 + 19 + 8 + 4 + 4);
    let mut r = Reader::new(&b);
    assert_eq!(r.string(MAX_STRING).unwrap(), "minecraft:overworld");
    assert_eq!(r.position().unwrap(), BlockPos::new(1, 64, -1));
}

#[test]
fn player_position_layouts() {
    let p = SyncPlayerPosition {
        teleport_id: 3,
        pos: [0.5, 65.0, 0.5],
        velocity: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        relative: relative::YAW | relative::DELTA_X,
    };
    let old = body(&p, V1_16_5);
    assert_eq!(old.len(), 24 + 8 + 1 + 1);
    assert_eq!(old[32], relative::YAW as u8); // delta flags do not exist in 1.16.5
    assert_eq!(old[33], 3);
    for v in [V1_21_4, V1_21_11] {
        let b = body(&p, v);
        assert_eq!(b.len(), 1 + 48 + 8 + 4);
        assert_eq!(b[0], 3);
        assert_eq!(&b[57..], (relative::YAW | relative::DELTA_X).to_be_bytes());
    }
}

#[test]
fn camera_only_rotation_uses_each_modern_wire_layout() {
    let packet = SetPlayerRotation {
        yaw: -123.5,
        pitch: 27.0,
    };
    assert_eq!(packet.id(V1_16_5), None);
    assert!(packet.encode_body(&mut Vec::new(), V1_16_5).is_err());
    let mut invalid = Vec::new();
    assert!(
        SetPlayerRotation {
            yaw: f32::NAN,
            ..packet
        }
        .encode_body(&mut invalid, V1_21_4)
        .is_err()
    );
    assert!(invalid.is_empty());
    for (version, id) in [(V1_21_4, 0x43), (V1_21_11, 0x47)] {
        assert_eq!(packet.id(version), Some(id));
        let bytes = body(&packet, version);
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.f32(), Ok(-123.5));
        if version == V1_21_11 {
            assert_eq!(reader.u8(), Ok(0));
        }
        assert_eq!(reader.f32(), Ok(27.0));
        if version == V1_21_11 {
            assert_eq!(reader.u8(), Ok(0));
        }
        reader.finish().unwrap();
    }
}

#[test]
fn look_at_entity_wire_carries_anchor_and_fallback() {
    let packet = LookAtEntity {
        from: LookAnchor::Feet,
        target_id: 321,
        target: LookAnchor::Eyes,
        fallback_pos: [1.5, 65.62, -2.0],
    };
    assert_eq!(packet.id(V1_16_5), None);
    assert!(packet.encode_body(&mut Vec::new(), V1_16_5).is_err());
    for (version, id) in [(V1_21_4, 0x41), (V1_21_11, 0x45)] {
        assert_eq!(packet.id(version), Some(id));
        let bytes = body(&packet, version);
        let mut reader = Reader::new(&bytes);
        assert_eq!(reader.varint(), Ok(0));
        for coord in packet.fallback_pos {
            assert_eq!(reader.f64(), Ok(coord));
        }
        assert_eq!(reader.u8(), Ok(1));
        assert_eq!(reader.varint(), Ok(321));
        assert_eq!(reader.varint(), Ok(1));
        reader.finish().unwrap();
    }
}

#[test]
fn game_event_13_not_for_1_16_5() {
    let e = GameEvent {
        event: game_event::LEVEL_CHUNKS_LOAD_START,
        value: 0.0,
    };
    let mut out = Vec::new();
    assert!(e.encode_body(&mut out, V1_16_5).is_err());
    assert_eq!(body(&e, V1_21_4), [13, 0, 0, 0, 0]);
}

fn entry() -> PlayerInfoEntry {
    PlayerInfoEntry {
        uuid: 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef,
        name: "Steve".into(),
        properties: vec![Property {
            name: "textures".into(),
            value: "abc".into(),
            signature: None,
        }],
        game_mode: GameMode::Survival,
        listed: true,
        latency: 25,
        display_name: None,
        list_order: 0,
        show_hat: true,
    }
}

#[test]
fn player_info_1_16_5_actions() {
    use player_info::*;
    let add = PlayerInfoUpdate {
        actions: ADD_PLAYER | INITIALIZE_CHAT | UPDATE_GAME_MODE | UPDATE_LISTED | UPDATE_LATENCY,
        entries: vec![entry()],
    };
    let b = body(&add, V1_16_5);
    let mut r = Reader::new(&b);
    assert_eq!(r.varint().unwrap(), 0);
    assert_eq!(r.varint().unwrap(), 1);
    assert_eq!(r.uuid().unwrap(), entry().uuid);
    assert_eq!(r.string(16).unwrap(), "Steve");
    assert_eq!(r.varint().unwrap(), 1); // one property
    assert_eq!(r.string(MAX_STRING).unwrap(), "textures");
    assert_eq!(r.string(MAX_STRING).unwrap(), "abc");
    assert!(!r.bool().unwrap()); // unsigned
    assert_eq!(r.varint().unwrap(), 0); // survival
    assert_eq!(r.varint().unwrap(), 25);
    assert!(!r.bool().unwrap()); // no display name
    r.finish().unwrap();

    let latency = PlayerInfoUpdate {
        actions: UPDATE_LATENCY,
        entries: vec![entry()],
    };
    assert_eq!(body(&latency, V1_16_5)[0], 2);
    let mixed = PlayerInfoUpdate {
        actions: UPDATE_LATENCY | UPDATE_GAME_MODE,
        entries: vec![entry()],
    };
    let mut out = Vec::new();
    assert!(mixed.encode_body(&mut out, V1_16_5).is_err());
    // Fine for newer versions.
    assert_eq!(body(&mixed, V1_21_4)[0], UPDATE_LATENCY | UPDATE_GAME_MODE);
}

#[test]
fn player_info_1_21_layout() {
    use player_info::*;
    let p = PlayerInfoUpdate {
        actions: ADD_PLAYER | UPDATE_LISTED | UPDATE_HAT,
        entries: vec![entry()],
    };
    let b = body(&p, V1_21_11);
    let mut r = Reader::new(&b);
    assert_eq!(r.u8().unwrap(), ADD_PLAYER | UPDATE_LISTED | UPDATE_HAT);
    assert_eq!(r.varint().unwrap(), 1);
    r.uuid().unwrap();
    assert_eq!(r.string(16).unwrap(), "Steve");
    assert_eq!(r.varint().unwrap(), 1);
    r.string(MAX_STRING).unwrap();
    r.string(MAX_STRING).unwrap();
    assert!(!r.bool().unwrap());
    assert!(r.bool().unwrap()); // listed
    assert!(r.bool().unwrap()); // hat
    r.finish().unwrap();
}

#[test]
fn player_info_remove() {
    let p = PlayerInfoRemove { uuids: vec![1, 2] };
    assert_eq!(p.id(V1_16_5), PlayS2C::PlayerInfo.id(V1_16_5));
    assert_eq!(p.id(V1_21_4), PlayS2C::PlayerRemove.id(V1_21_4));
    assert_eq!(body(&p, V1_16_5).len(), 1 + 1 + 32);
    assert_eq!(body(&p, V1_16_5)[0], 4);
    assert_eq!(body(&p, V1_21_4).len(), 1 + 32);
}

#[test]
fn plain_particle_wire_uses_versioned_ids_and_no_option_payload() {
    let packet = PlainParticle {
        kind: PlainParticleKind::Smoke,
        long_distance: false,
        pos: [1.5, 65.0, -0.5],
        delta: [-1.0, 0.25, 4.0],
        speed: 1.5,
        count: 3,
    };
    for (v, id) in [(V1_16_5, 44), (V1_21_4, 58), (V1_21_11, 60)] {
        let bytes = body(&packet, v);
        let mut reader = Reader::new(&bytes);
        if v == V1_16_5 {
            assert_eq!(reader.i32().unwrap(), id);
        }
        assert!(!reader.bool().unwrap());
        if v != V1_16_5 {
            assert!(!reader.bool().unwrap());
        }
        assert_eq!(
            [
                reader.f64().unwrap(),
                reader.f64().unwrap(),
                reader.f64().unwrap()
            ],
            packet.pos
        );
        for expected in [packet.delta[0], packet.delta[1], packet.delta[2], packet.speed] {
            assert_eq!(reader.f32().unwrap(), expected);
        }
        assert_eq!(reader.i32().unwrap(), packet.count);
        if v != V1_16_5 {
            assert_eq!(reader.varint().unwrap(), id);
        }
        reader.finish().unwrap();
        let forced = body(
            &PlainParticle {
                long_distance: true,
                ..packet
            },
            v,
        );
        let mut expected = bytes;
        expected[if v == V1_16_5 { 4 } else { 0 }] = 1;
        assert_eq!(forced, expected, "only the override-limiter flag changes");
        for kind in PlainParticleKind::ALL {
            assert!(morecore_data::registry::id(v, "particle_type", kind.name()).is_some());
        }
    }
}

#[test]
fn command_sound_uses_native_position_with_default_volume_and_pitch() {
    let name = morecore_types::Identifier::vanilla("block.note_block.harp");
    let packet = CommandSound {
        category: SoundCategory::Music,
        sound: &name,
        pos: [-0.2, 64.5, 0.1],
        volume: 0.25,
        pitch: 1.25,
        seed: 35,
    };
    for v in [V1_16_5, V1_21_4, V1_21_11] {
        let bytes = body(&packet, v);
        let mut reader = Reader::new(&bytes);
        if v != V1_16_5 {
            assert_eq!(reader.varint().unwrap(), 0);
        }
        assert_eq!(
            reader.string(MAX_STRING).unwrap(),
            "minecraft:block.note_block.harp"
        );
        if v != V1_16_5 {
            assert!(!reader.bool().unwrap());
        }
        assert_eq!(reader.varint().unwrap(), 1);
        assert_eq!(
            [
                reader.i32().unwrap(),
                reader.i32().unwrap(),
                reader.i32().unwrap()
            ],
            [-1, 516, 0]
        );
        assert_eq!(reader.f32().unwrap(), 0.25);
        assert_eq!(reader.f32().unwrap(), 1.25);
        if v != V1_16_5 {
            assert_eq!(reader.i64().unwrap(), 35);
        }
        reader.finish().unwrap();
    }
}

#[test]
fn stop_sound_flags_and_field_layouts_stay_compatible() {
    let identifier = morecore_types::Identifier::vanilla("test");
    for version in [V1_16_5, V1_21_4, V1_21_11] {
        for category in [None, Some(SoundCategory::Player)] {
            for sound in [None, Some(&identifier)] {
                let packet = StopSound { category, sound };
                let bytes = body(&packet, version);
                let mut reader = Reader::new(&bytes);
                assert_eq!(
                    reader.u8().unwrap(),
                    u8::from(category.is_some()) | (u8::from(sound.is_some()) << 1)
                );
                if category.is_some() {
                    assert_eq!(reader.varint().unwrap(), 7);
                }
                if sound.is_some() {
                    assert_eq!(reader.string(MAX_STRING).unwrap(), "minecraft:test");
                }
                reader.finish().unwrap();
            }
        }
    }
}

#[test]
fn title_family_uses_wire_actions_and_native_fields() {
    let title = TitleDisplay::Title(Text::literal("ok"));
    let sub = TitleDisplay::Subtitle(Text::literal("ok"));
    let times = TitleDisplay::Times {
        fade_in: 3,
        stay: 40,
        fade_out: 2,
    };
    let clear = TitleDisplay::Clear { reset: false };
    let reset = TitleDisplay::Clear { reset: true };
    assert_eq!(body(&title, V1_16_5), b"\x00\x04\"ok\"");
    assert_eq!(body(&sub, V1_16_5), b"\x01\x04\"ok\"");
    assert_eq!(body(&times, V1_16_5), [3, 0, 0, 0, 3, 0, 0, 0, 40, 0, 0, 0, 2]);
    assert_eq!(body(&clear, V1_16_5), [4]);
    assert_eq!(body(&reset, V1_16_5), [5]);
    for v in [V1_21_4, V1_21_11] {
        assert_eq!(body(&title, v), [8, 0, 2, b'o', b'k']);
        assert_eq!(body(&sub, v), [8, 0, 2, b'o', b'k']);
        assert_eq!(body(&times, v), [0, 0, 0, 3, 0, 0, 0, 40, 0, 0, 0, 2]);
        assert_eq!(body(&clear, v), [0]);
        assert_eq!(body(&reset, v), [1]);
    }
}

#[test]
fn action_bar_uses_legacy_title_action_and_modern_component() {
    let packet = ActionBar {
        content: Text::literal("hi"),
    };
    let old = body(&packet, V1_16_5);
    let mut r = Reader::new(&old);
    assert_eq!(r.varint().unwrap(), 2);
    assert_eq!(r.string(MAX_STRING).unwrap(), r#""hi""#);
    r.finish().unwrap();
    for version in [V1_21_4, V1_21_11] {
        assert_eq!(body(&packet, version), [8, 0, 2, b'h', b'i']);
    }
}

#[test]
fn system_chat_layouts() {
    let m = SystemChat {
        content: Text::literal("hi"),
        overlay: true,
    };
    let old = body(&m, V1_16_5);
    let mut r = Reader::new(&old);
    // A plain literal is a JSON string primitive, which every version accepts.
    assert_eq!(r.string(MAX_STRING).unwrap(), r#""hi""#);
    assert_eq!(r.u8().unwrap(), 2);
    assert_eq!(r.uuid().unwrap(), 0);
    r.finish().unwrap();
    let new = body(&m, V1_21_11);
    assert_eq!(new.last(), Some(&1));
    // NBT string tag for a plain literal.
    assert_eq!(new[0], 8);
}

#[test]
fn update_time_stops_cycle_on_1_16_5() {
    let t = UpdateTime {
        world_age: 10,
        time_of_day: 6000,
        ticking: false,
    };
    assert_eq!(&body(&t, V1_16_5)[8..], (-6000i64).to_be_bytes());
    let t0 = UpdateTime {
        world_age: 10,
        time_of_day: 0,
        ticking: false,
    };
    assert_eq!(&body(&t0, V1_16_5)[8..], (-1i64).to_be_bytes());
    let b = body(&t, V1_21_4);
    assert_eq!(b.len(), 17);
    assert_eq!(b[16], 0);
}

fn spawn(kind: SpawnKind) -> SpawnEntity {
    SpawnEntity {
        entity_id: 5,
        uuid: 9,
        entity_type: 3,
        kind,
        pos: [1.0, 2.0, 3.0],
        pitch: 0.0,
        yaw: 90.0,
        head_yaw: 90.0,
        data: 0,
        velocity: [0.0; 3],
    }
}

#[test]
fn spawn_entity_layouts() {
    // entity id (1) + uuid (16)
    let head = 17;
    assert_eq!(body(&spawn(SpawnKind::Player), V1_16_5).len(), head + 24 + 2);
    assert_eq!(
        body(&spawn(SpawnKind::Living), V1_16_5).len(),
        head + 1 + 24 + 3 + 6
    );
    assert_eq!(
        body(&spawn(SpawnKind::Object), V1_16_5).len(),
        head + 1 + 24 + 2 + 4 + 6
    );
    assert_eq!(
        body(&spawn(SpawnKind::Player), V1_21_4).len(),
        head + 1 + 24 + 3 + 1 + 6
    );
    // 1.21.11: zero velocity is one lpVec3 byte.
    let b = body(&spawn(SpawnKind::Living), V1_21_11);
    assert_eq!(b.len(), head + 1 + 24 + 1 + 3 + 1);
    assert_eq!(b[head + 1 + 24], 0);
    assert_eq!(
        spawn(SpawnKind::Player).id(V1_16_5),
        PlayS2C::NamedEntitySpawn.id(V1_16_5)
    );
    assert_eq!(
        spawn(SpawnKind::Living).id(V1_16_5),
        PlayS2C::SpawnEntityLiving.id(V1_16_5)
    );
    assert_eq!(
        spawn(SpawnKind::Living).id(V1_21_4),
        PlayS2C::SpawnEntity.id(V1_21_4)
    );
}

#[test]
fn move_entity_variants() {
    let m = MoveEntity {
        entity_id: 1,
        delta: Some([1, 2, 3]),
        rotation: None,
        on_ground: true,
    };
    assert_eq!(m.id(V1_21_4), PlayS2C::RelEntityMove.id(V1_21_4));
    assert_eq!(body(&m, V1_21_4), [1, 0, 1, 0, 2, 0, 3, 1]);
    let l = MoveEntity {
        entity_id: 1,
        delta: None,
        rotation: Some((180.0, 0.0)),
        on_ground: false,
    };
    assert_eq!(l.id(V1_16_5), PlayS2C::EntityLook.id(V1_16_5));
    assert_eq!(body(&l, V1_16_5), [1, 128, 0, 0]);
    let n = MoveEntity {
        entity_id: 1,
        delta: None,
        rotation: None,
        on_ground: true,
    };
    assert_eq!(body(&n, V1_21_11), [1, 0, 0, 0, 0, 0, 0, 1]);
}

#[test]
fn teleport_entity_layouts() {
    let t = TeleportEntity {
        entity_id: 1,
        pos: [0.0; 3],
        velocity: [0.0; 3],
        yaw: 0.0,
        pitch: 0.0,
        on_ground: true,
    };
    assert_eq!(body(&t, V1_16_5).len(), 1 + 24 + 2 + 1);
    assert_eq!(body(&t, V1_21_4).len(), 1 + 48 + 8 + 1);
    assert_eq!(t.id(V1_21_11), PlayS2C::SyncEntityPosition.id(V1_21_11));
}

#[test]
fn forget_chunk_order() {
    let f = ForgetChunk { x: 1, z: 2 };
    assert_eq!(body(&f, V1_16_5), [0, 0, 0, 1, 0, 0, 0, 2]);
    assert_eq!(body(&f, V1_21_4), [0, 0, 0, 2, 0, 0, 0, 1]);
}

#[test]
fn block_update_remaps_state() {
    let stone = morecore_data::BlockState::default_of("stone").unwrap().0;
    for v in ProtocolVersion::ALL {
        let b = body(
            &BlockUpdate {
                pos: BlockPos::new(0, 0, 0),
                state: stone,
            },
            v,
        );
        assert_eq!(b[8..], [1], "{v:?}"); // stone is state 1 everywhere
    }
}

#[test]
fn daylight_detector_block_update_preserves_all_32_exact_three_version_states() {
    // Independent wire-state ranges from the checked-in raw versioned block
    // registries: daylight_detector, inverted=true then false, power=0..15.
    // The local native client registry decodes the same tuples at these IDs.
    let registries = [(V1_16_5, 6_698), (V1_21_4, 9_990), (V1_21_11, 11_077)];
    let pos = BlockPos::new(-33, 64, 18);
    for inverted in [true, false] {
        for power in 0..=15 {
            let state = morecore_data::BlockState::parse(&format!(
                "daylight_detector[inverted={inverted},power={power}]"
            ))
            .unwrap();
            assert_eq!(state.block().name, "daylight_detector");
            let offset = i32::from(!inverted) * 16 + power;
            assert_eq!(i32::from(state.0), 11_077 + offset);
            for (version, first) in registries {
                let b = body(&BlockUpdate { pos, state: state.0 }, version);
                let mut wire = Reader::new(&b);
                assert_eq!(wire.position().unwrap(), pos);
                assert_eq!(
                    wire.varint().unwrap(),
                    first + offset,
                    "{version}: {inverted}/{power}"
                );
                assert_eq!(wire.remaining(), 0);
            }
        }
    }
}

fn play_id(v: ProtocolVersion, k: PlayC2S) -> i32 {
    k.id(v).unwrap()
}

#[test]
fn decode_movement() {
    let mut b = Vec::new();
    for c in [1.0f64, 2.0, 3.0] {
        b.write_f64(c);
    }
    b.write_u8(1);
    let p = PlayPacket::decode(V1_16_5, play_id(V1_16_5, PlayC2S::Position), &mut Reader::new(&b)).unwrap();
    assert_eq!(
        p,
        PlayPacket::Move(MovePlayer {
            pos: Some([1.0, 2.0, 3.0]),
            rotation: None,
            on_ground: true,
            horizontal_collision: false,
        })
    );
    *b.last_mut().unwrap() = 3;
    let p = PlayPacket::decode(V1_21_4, play_id(V1_21_4, PlayC2S::Position), &mut Reader::new(&b)).unwrap();
    assert!(matches!(
        p,
        PlayPacket::Move(MovePlayer {
            on_ground: true,
            horizontal_collision: true,
            ..
        })
    ));
    // Trailing garbage is rejected.
    b.push(0);
    assert!(PlayPacket::decode(V1_21_4, play_id(V1_21_4, PlayC2S::Position), &mut Reader::new(&b)).is_err());
}

#[test]
fn decode_chat_and_commands() {
    let mut b = Vec::new();
    b.write_string("/gamemode creative");
    let p = PlayPacket::decode(V1_16_5, play_id(V1_16_5, PlayC2S::Chat), &mut Reader::new(&b)).unwrap();
    assert_eq!(
        p,
        PlayPacket::Command {
            command: "gamemode creative".into()
        }
    );

    let mut b = Vec::new();
    b.write_string("hello");
    b.write_i64(0); // timestamp
    b.write_i64(0); // salt
    b.write_bool(false); // no signature
    b.write_varint(0); // offset
    b.write_bytes(&[0, 0, 0]); // acknowledged
    b.write_u8(0); // checksum (1.21.5+)
    let p = PlayPacket::decode(
        V1_21_11,
        play_id(V1_21_11, PlayC2S::ChatMessage),
        &mut Reader::new(&b),
    )
    .unwrap();
    assert_eq!(
        p,
        PlayPacket::Chat {
            message: "hello".into()
        }
    );

    let mut b = Vec::new();
    b.write_string("tp 0 64 0");
    let p = PlayPacket::decode(
        V1_21_4,
        play_id(V1_21_4, PlayC2S::ChatCommand),
        &mut Reader::new(&b),
    )
    .unwrap();
    assert_eq!(
        p,
        PlayPacket::Command {
            command: "tp 0 64 0".into()
        }
    );

    // Over-long chat is rejected.
    let mut b = Vec::new();
    b.write_string(&"a".repeat(257));
    assert!(PlayPacket::decode(V1_16_5, play_id(V1_16_5, PlayC2S::Chat), &mut Reader::new(&b)).is_err());
}

#[test]
fn decode_player_command_shift() {
    let mut b = Vec::new();
    b.write_varint(9);
    b.write_varint(1);
    b.write_varint(0);
    let id = |v| play_id(v, PlayC2S::EntityAction);
    let old = PlayPacket::decode(V1_21_4, id(V1_21_4), &mut Reader::new(&b)).unwrap();
    assert!(matches!(
        old,
        PlayPacket::PlayerCommand {
            action: PlayerCommandAction::StopSneaking,
            ..
        }
    ));
    let new = PlayPacket::decode(V1_21_11, id(V1_21_11), &mut Reader::new(&b)).unwrap();
    assert!(matches!(
        new,
        PlayPacket::PlayerCommand {
            action: PlayerCommandAction::StartSprinting,
            ..
        }
    ));
    b[1] = 7;
    assert!(PlayPacket::decode(V1_21_11, id(V1_21_11), &mut Reader::new(&b)).is_err());
}

#[test]
fn decode_client_information() {
    let mut b = Vec::new();
    b.write_string("ru_ru");
    b.write_u8(12);
    b.write_varint(0);
    b.write_bool(true);
    b.write_u8(0x7F);
    b.write_varint(1);
    let c: ClientInformation = decode(&b, V1_16_5).unwrap();
    assert_eq!(c.locale, "ru_ru");
    assert_eq!(c.view_distance, 12);
    assert!(c.allow_server_listing);
    // 1.21.x needs the three extra fields.
    assert!(decode::<ClientInformation>(&b, V1_21_4).is_err());
    b.write_bool(false);
    b.write_bool(false);
    b.write_varint(2);
    let c: ClientInformation = decode(&b, V1_21_11).unwrap();
    assert!(!c.allow_server_listing);
    assert_eq!(c.particle_status, 2);
}

#[test]
fn decode_login_start_per_version() {
    let mut b = Vec::new();
    b.write_string("Alex");
    let s: login::LoginStart = decode(&b, V1_16_5).unwrap();
    assert_eq!(
        s,
        login::LoginStart {
            name: "Alex".into(),
            uuid: None
        }
    );
    assert!(decode::<login::LoginStart>(&b, V1_21_4).is_err());
    b.write_uuid(77);
    let s: login::LoginStart = decode(&b, V1_21_11).unwrap();
    assert_eq!(s.uuid, Some(77));
    // Names longer than 16 characters are rejected.
    let mut b = Vec::new();
    b.write_string("ThisNameIsWayTooLong");
    assert!(decode::<login::LoginStart>(&b, V1_16_5).is_err());
}

#[test]
fn decode_handshake() {
    let mut b = Vec::new();
    b.write_varint(774);
    b.write_string("play.example.com");
    b.write_u16(25565);
    b.write_varint(2);
    let h: handshake::Handshake = decode(&b, V1_21_11).unwrap();
    assert_eq!(h.protocol, 774);
    assert_eq!(h.intent, handshake::Intent::Login);
    *b.last_mut().unwrap() = 9;
    assert!(decode::<handshake::Handshake>(&b, V1_21_11).is_err());
}

#[test]
fn encryption_request_per_version() {
    let req = login::EncryptionRequest {
        server_id: String::new(),
        public_key: vec![1, 2, 3],
        verify_token: vec![4, 5, 6, 7],
        should_authenticate: true,
    };
    assert_eq!(body(&req, V1_16_5), [0, 3, 1, 2, 3, 4, 4, 5, 6, 7]);
    assert_eq!(body(&req, V1_21_4), [0, 3, 1, 2, 3, 4, 4, 5, 6, 7, 1]);
}

#[test]
fn login_success_per_version() {
    let s = login::LoginSuccess {
        uuid: 1,
        name: "Alex".into(),
        properties: vec![],
    };
    assert_eq!(body(&s, V1_16_5).len(), 16 + 5);
    assert_eq!(body(&s, V1_21_4).len(), 16 + 5 + 1);
}

#[test]
fn registry_data_is_valid_nbt() {
    for v in [V1_21_4, V1_21_11] {
        for reg in morecore_data::SYNCED_REGISTRIES[v.index()] {
            let p = config::RegistryData {
                registry: reg,
                include_data: true,
            };
            let b = body(&p, v);
            let mut r = Reader::new(&b);
            assert_eq!(r.string(MAX_STRING).unwrap(), reg.id);
            let n = r.varint().unwrap() as usize;
            assert_eq!(n, reg.entries.len());
            for e in reg.entries {
                assert_eq!(r.string(MAX_STRING).unwrap(), e.key);
                if r.bool().unwrap() {
                    r.nbt(v).unwrap();
                }
            }
            r.finish().unwrap();
        }
    }
}

#[test]
fn entity_data_serializers_per_version() {
    let p = SetEntityData {
        entity_id: 3,
        entries: vec![
            (
                entity_data::SHARED_FLAGS,
                MetaValue::Byte(entity_data::FLAG_CROUCHING),
            ),
            (entity_data::POSE, MetaValue::Pose(Pose::Crouching)),
        ],
    };
    // Pose serializer: 18 (1.16.5), 21 (1.21.4), 20 (1.21.11, after compound_tag was removed).
    for (v, pose) in [(V1_16_5, 18u8), (V1_21_4, 21), (V1_21_11, 20)] {
        assert_eq!(body(&p, v), vec![3, 0, 0, 0x02, 6, pose, 5, 0xFF], "{v}");
    }
    let floats = SetEntityData {
        entity_id: 1,
        entries: vec![(9, MetaValue::Float(1.0))],
    };
    assert_eq!(body(&floats, V1_16_5)[2], 2);
    assert_eq!(body(&floats, V1_21_11)[2], 3);
    assert_eq!(entity_data::player_skin_parts(V1_21_4), 17);
}

#[test]
fn dropped_item_appearance_tracks_versioned_object_and_slot_layouts() {
    // Gold has distinct protocol item ids across all three versions; the stack count must
    // survive slot remapping rather than using the entity id as a material id.
    let drop = ItemEntityAppearance {
        entity_id: 42,
        uuid: 17,
        pos: [1.25, 4.5, -2.0],
        velocity: [0.0; 3],
        stack: ItemStack::new(morecore_data::item_by_name("gold_ingot").unwrap(), 5),
    };
    let cases: [(ProtocolVersion, i32, &[u8]); 3] = [
        (V1_16_5, 37, &[42, 7, 6, 1, 0xC4, 4, 5, 0, 0xFF]),
        (V1_21_4, 68, &[42, 8, 7, 5, 0xCE, 6, 0, 0, 0xFF]),
        (V1_21_11, 71, &[42, 8, 7, 5, 0x8C, 7, 0, 0, 0xFF]),
    ];
    for (v, type_id, expected) in cases {
        let (spawn, metadata) = drop.packets(v).unwrap();
        assert_eq!(spawn.kind, SpawnKind::Object);
        assert_eq!(spawn.id(v), PlayS2C::SpawnEntity.id(v));
        assert_eq!(metadata.id(v), PlayS2C::EntityMetadata.id(v));
        let raw_spawn = body(&spawn, v);
        let mut r = Reader::new(&raw_spawn);
        assert_eq!(r.varint().unwrap(), drop.entity_id);
        assert_eq!(r.uuid().unwrap(), drop.uuid);
        assert_eq!(r.varint().unwrap(), type_id);
        for coord in drop.pos {
            assert_eq!(r.f64().unwrap(), coord);
        }
        let tail_len = match v {
            V1_16_5 => 2 + 4 + 6,  // pitch, yaw, object data (i32), velocity
            V1_21_4 => 3 + 1 + 6,  // angles, object data (VarInt), velocity
            V1_21_11 => 1 + 3 + 1, // zero lpVec3, angles, object data (VarInt)
        };
        assert_eq!(r.remaining(), tail_len);
        assert_eq!(body(&metadata, v), expected, "{v}");
        assert_eq!(drop.stack_metadata(v).unwrap(), metadata);

        let empty = SetEntityData {
            entity_id: drop.entity_id,
            entries: vec![(entity_data::item_stack(v), MetaValue::ItemStack(None))],
        };
        assert_eq!(body(&empty, v), [42, expected[1], expected[2], 0, 0xFF]);
        let remove = RemoveEntities {
            ids: vec![drop.entity_id],
        };
        assert_eq!(remove.id(v), PlayS2C::EntityDestroy.id(v));
        assert_eq!(body(&remove, v), [1, 42]);
    }
}

#[test]
fn environmental_damage_event_uses_negotiated_registry_order_and_no_source_entity() {
    for (source, id) in [
        ("minecraft:drown", 6),
        ("minecraft:fall", 10),
        ("minecraft:hot_floor", 20),
    ] {
        let packet = EnvironmentalDamageEvent {
            entity_id: 129,
            source,
        };
        assert_eq!(packet.id(V1_16_5), None);
        for version in [V1_21_4, V1_21_11] {
            assert_eq!(body(&packet, version), [0x81, 1, id, 0, 0, 0]);
        }
    }
}

#[test]
fn starvation_damage_is_version_local_and_never_has_a_source_entity() {
    let packet = EnvironmentalDamageEvent {
        entity_id: 129,
        source: "minecraft:starve",
    };
    assert_eq!(packet.id(V1_16_5), None);
    assert_eq!(body(&packet, V1_21_4), [0x81, 1, 39, 0, 0, 0]);
    assert_eq!(body(&packet, V1_21_11), [0x81, 1, 40, 0, 0, 0]);
}

#[test]
fn item_pickup_animation_has_exact_ids_and_count_in_all_versions() {
    let packet = CollectItem {
        item_entity_id: 129,
        collector_entity_id: 257,
        count: 15,
    };
    for (version, id) in [(V1_16_5, 0x55), (V1_21_4, 0x76), (V1_21_11, 0x7a)] {
        assert_eq!(packet.id(version), Some(id));
        assert_eq!(body(&packet, version), [0x81, 1, 0x81, 2, 15]);
    }
}

#[test]
fn falling_block_uses_version_local_state_data_in_all_three_spawn_formats() {
    for v in ProtocolVersion::ALL {
        let entity_type = morecore_data::registry::id(v, "entity_type", "falling_block").unwrap();
        for name in ["sand", "red_sand", "gravel"] {
            let state = morecore_data::BlockState::parse(name).unwrap();
            let appearance = FallingBlockAppearance {
                entity_id: 17,
                uuid: 1024,
                pos: [1.5, 48.0, -2.5],
                velocity: [0.0; 3],
                state: state.0,
            };
            let spawn = appearance.packet(v).unwrap();
            assert_eq!(spawn.id(v), PlayS2C::SpawnEntity.id(v));
            let bytes = body(&spawn, v);
            let mut reader = Reader::new(&bytes);
            assert_eq!(reader.varint().unwrap(), appearance.entity_id);
            assert_eq!(reader.uuid().unwrap(), appearance.uuid);
            assert_eq!(reader.varint().unwrap(), entity_type);
            for coordinate in appearance.pos {
                assert_eq!(reader.f64().unwrap(), coordinate);
            }
            if v == V1_21_11 {
                assert_eq!(reader.u8().unwrap(), 0, "zero lpVec3 first");
            }
            assert_eq!(reader.u8().unwrap(), 0, "pitch");
            assert_eq!(reader.u8().unwrap(), 0, "yaw");
            if v != V1_16_5 {
                assert_eq!(reader.u8().unwrap(), 0, "head yaw");
            }
            let data = if v == V1_16_5 {
                reader.i32().unwrap()
            } else {
                reader.varint().unwrap()
            };
            assert_eq!(
                data,
                i32::from(morecore_data::remap::block_state(v, state.0)),
                "{name}: {v}"
            );
            if v != V1_21_11 {
                for _ in 0..3 {
                    assert_eq!(reader.i16().unwrap(), 0, "legacy velocity component");
                }
            }
            assert_eq!(reader.remaining(), 0);
        }
    }
}

#[test]
fn falling_block_appearance_refuses_unrepresentable_state_and_identity() {
    let fixture = FallingBlockAppearance {
        entity_id: 42,
        uuid: 1,
        pos: [2.5, 5.0, 3.5],
        velocity: [0.0; 3],
        state: morecore_data::BlockState::parse("sand").unwrap().0,
    };
    for v in ProtocolVersion::ALL {
        for invalid in [
            FallingBlockAppearance {
                state: morecore_data::BlockState::AIR.0,
                ..fixture
            },
            FallingBlockAppearance {
                state: u16::MAX,
                ..fixture
            },
            FallingBlockAppearance {
                entity_id: 0,
                ..fixture
            },
            FallingBlockAppearance { uuid: 0, ..fixture },
            FallingBlockAppearance {
                pos: [f64::INFINITY, 0.0, 0.0],
                ..fixture
            },
            FallingBlockAppearance {
                velocity: [0.0, f64::NAN, 0.0],
                ..fixture
            },
        ] {
            assert!(invalid.packet(v).is_err());
        }
    }
}

#[test]
fn item_entity_appearance_rejects_bad_coordinates_and_invisible_stacks() {
    let gold = morecore_data::item_by_name("gold_ingot").unwrap();
    let fixture = ItemEntityAppearance {
        entity_id: 42,
        uuid: 17,
        pos: [1.25, 4.5, -2.0],
        velocity: [0.0; 3],
        stack: ItemStack::new(gold, 1),
    };
    for v in ProtocolVersion::ALL {
        for stack in [
            ItemStack::new(morecore_data::AIR_ITEM, 1),
            ItemStack::new(gold, 0),
            ItemStack::new(gold, 65),
            ItemStack::new(u16::MAX, 1),
        ] {
            let item = ItemEntityAppearance { stack, ..fixture };
            assert!(item.packets(v).is_err());
            let metadata = SetEntityData {
                entity_id: fixture.entity_id,
                entries: vec![(entity_data::item_stack(v), MetaValue::ItemStack(Some(stack)))],
            };
            assert!(encode(&metadata, v).is_err());
        }
        let item = ItemEntityAppearance {
            velocity: [0.0, f64::NAN, 0.0],
            ..fixture
        };
        assert!(item.packets(v).is_err());
    }
}

#[test]
fn entity_event_layout() {
    let p = EntityEvent {
        entity_id: 0x0102_0304,
        event: 28,
    };
    assert_eq!(body(&p, V1_21_4), vec![1, 2, 3, 4, 28]);
}

#[test]
fn command_tree_layout() {
    use super::commands::*;
    let mut tree = CommandTree::new();
    let gm = tree.literal(0, "gamemode", false);
    tree.argument(gm, "mode", Parser::String(StringKind::Word), true);
    let legacy = body(&tree, V1_16_5);
    let mut r = Reader::new(&legacy);
    assert_eq!(r.varint().unwrap(), 3);
    // Root: type 0, one child (node 1).
    assert_eq!(
        (r.u8().unwrap(), r.varint().unwrap(), r.varint().unwrap()),
        (0, 1, 1)
    );
    // Literal "gamemode": type 1, one child (node 2).
    assert_eq!(
        (r.u8().unwrap(), r.varint().unwrap(), r.varint().unwrap()),
        (1, 1, 2)
    );
    assert_eq!(r.string(64).unwrap(), "gamemode");
    // Argument "mode": type 2 | executable, no children, string parser as identifier.
    assert_eq!((r.u8().unwrap(), r.varint().unwrap()), (2 | 4, 0));
    assert_eq!(r.string(64).unwrap(), "mode");
    assert_eq!(r.string(64).unwrap(), "brigadier:string");
    assert_eq!(r.varint().unwrap(), 0); // single word
    assert_eq!(r.varint().unwrap(), 0); // root index
    assert!(r.is_empty());

    // 1.21: the parser is a registry id (brigadier:string = 5 in 1.21.4 and 1.21.11).
    for v in [V1_21_4, V1_21_11] {
        let modern = body(&tree, v);
        let tail = &modern[modern.len() - 3..];
        assert_eq!(tail, [5, 0, 0], "{v}");
    }
}

#[test]
fn health_and_experience_layout() {
    let h = SetHealth {
        health: 20.0,
        food: 20,
        saturation: 5.0,
    };
    let x = SetExperience {
        progress: 0.5,
        level: 3,
        total: 40,
    };
    for v in ProtocolVersion::ALL {
        let mut expect = 20.0f32.to_be_bytes().to_vec();
        expect.push(20);
        expect.extend(5.0f32.to_be_bytes());
        assert_eq!(body(&h, v), expect, "{v}");
        let mut expect = 0.5f32.to_be_bytes().to_vec();
        expect.extend([3, 40]);
        assert_eq!(body(&x, v), expect, "{v}");
    }
}

#[test]
fn empty_inventory_layout() {
    let p = SetContainerContent {
        window_id: 0,
        state_id: 1,
        slots: &[None; 46],
        carried: None,
    };
    let legacy = body(&p, V1_16_5);
    assert_eq!(&legacy[..3], [0, 0, 46]);
    assert_eq!(legacy.len(), 3 + 46);
    for v in [V1_21_4, V1_21_11] {
        let modern = body(&p, v);
        assert_eq!(&modern[..3], [0, 1, 46], "{v}");
        // 46 empty slots and the empty carried item.
        assert_eq!(modern.len(), 3 + 47, "{v}");
        assert!(modern[3..].iter().all(|&b| b == 0));
    }
}

#[test]
fn populated_inventory_layout() {
    let stone = morecore_data::ITEMS
        .iter()
        .position(|i| i.name == "stone")
        .unwrap() as u16;
    let mut slots = [None; 46];
    for (slot, count) in [(5, 1), (12, 3), (40, 17), (45, 5)] {
        slots[slot] = Some(ItemStack::new(stone, count));
    }
    let p = SetContainerContent {
        window_id: 0,
        state_id: 1,
        slots: &slots,
        carried: None,
    };
    for v in [V1_16_5, V1_21_4, V1_21_11] {
        let wire = body(&p, v);
        let mut r = Reader::new(&wire);
        let stone = i32::from(morecore_data::remap::item(v, stone));
        assert_eq!(r.u8().unwrap(), 0, "{v}");
        if v == V1_16_5 {
            assert_eq!(r.i16().unwrap(), 46, "{v}");
        } else {
            assert_eq!(r.varint().unwrap(), 1, "{v}");
            assert_eq!(r.varint().unwrap(), 46, "{v}");
        }
        for slot in slots {
            let count = slot.map_or(0, |item| item.count);
            if v == V1_16_5 {
                assert_eq!(r.bool().unwrap(), count > 0, "{v}");
                if count > 0 {
                    assert_eq!(r.varint().unwrap(), stone, "{v}");
                    assert_eq!(i32::from(r.i8().unwrap()), count, "{v}");
                    assert_eq!(r.u8().unwrap(), 0, "{v}");
                }
            } else {
                assert_eq!(r.varint().unwrap(), count, "{v}");
                if count > 0 {
                    assert_eq!(r.varint().unwrap(), stone, "{v}");
                    assert_eq!(r.varint().unwrap(), 0, "{v}");
                    assert_eq!(r.varint().unwrap(), 0, "{v}");
                }
            }
        }
        if v != V1_16_5 {
            assert_eq!(r.varint().unwrap(), 0, "empty carried stack: {v}");
        }
        assert!(r.is_empty(), "{v}");
    }
}

#[test]
fn world_border_layout() {
    let p = InitializeWorldBorder::DEFAULT;
    let modern = body(&p, V1_21_4);
    let mut r = Reader::new(&modern);
    for _ in 0..2 {
        assert_eq!(r.f64().unwrap(), 0.0);
    }
    for _ in 0..2 {
        assert_eq!(r.f64().unwrap(), 59_999_968.0);
    }
    assert_eq!(r.varlong().unwrap(), 0);
    assert_eq!(r.varint().unwrap(), 29_999_984);
    assert_eq!((r.varint().unwrap(), r.varint().unwrap()), (5, 15));
    assert!(r.is_empty());

    let legacy = body(&p, V1_16_5);
    assert_eq!(legacy[0], 3, "initialize action");
    assert_eq!(
        &legacy[1..],
        &{
            let mut m = modern[..modern.len() - 2].to_vec();
            m.extend([15, 5]);
            m
        }[..]
    );
}

#[test]
fn world_border_warning_updates_only_the_selected_field() {
    for (p, legacy_kind, modern_kind) in [
        (
            WorldBorderWarning::Distance(300),
            5,
            PlayS2C::WorldBorderWarningReach,
        ),
        (WorldBorderWarning::Time(300), 4, PlayS2C::WorldBorderWarningDelay),
    ] {
        for v in [V1_16_5, V1_21_4, V1_21_11] {
            let legacy = v == V1_16_5;
            assert_eq!(
                p.id(v),
                if legacy { PlayS2C::WorldBorder } else { modern_kind }.id(v)
            );
            let bytes = body(&p, v);
            let mut reader = Reader::new(&bytes);
            if legacy {
                assert_eq!(reader.varint().unwrap(), legacy_kind);
            }
            assert_eq!(reader.varint().unwrap(), 300);
            assert!(reader.is_empty());
        }
    }
}

#[test]
fn server_data_is_modern_only() {
    let p = ServerData {
        motd: Text::literal("A Minecraft Server"),
        icon: None,
    };
    assert!(encode(&p, V1_16_5).is_err());
    for v in [V1_21_4, V1_21_11] {
        let b = body(&p, v);
        assert_eq!(b[0], 8, "{v}: a plain string tag");
        assert_eq!(*b.last().unwrap(), 0, "{v}: no icon");
    }
}

fn decode_c2s(v: ProtocolVersion, kind: PlayC2S, body: &[u8]) -> Result<PlayPacket, crate::DecodeError> {
    PlayPacket::decode(v, play_id(v, kind), &mut Reader::new(body))
}

#[test]
fn decode_player_action() {
    let pos = BlockPos::new(10, -5, -3);
    for v in ProtocolVersion::ALL {
        let mut b = Vec::new();
        b.write_varint(0);
        b.write_position(pos);
        b.write_i8(1);
        if v != V1_16_5 {
            b.write_varint(42);
        }
        let p = decode_c2s(v, PlayC2S::BlockDig, &b).unwrap();
        let sequence = if v == V1_16_5 { 0 } else { 42 };
        assert_eq!(
            p,
            PlayPacket::PlayerAction {
                action: PlayerActionKind::StartDestroyBlock,
                pos,
                face: morecore_types::Direction::Up,
                sequence
            },
            "{v}"
        );
        // A missing or extra byte is an error.
        assert!(
            decode_c2s(v, PlayC2S::BlockDig, &b[..b.len() - 1]).is_err(),
            "{v}"
        );
        let mut extra = b.clone();
        extra.push(0);
        assert!(decode_c2s(v, PlayC2S::BlockDig, &extra).is_err(), "{v}");
        // Any face byte is accepted: unsigned, modulo 6 (255 % 6 = 3, south).
        let mut odd = b.clone();
        odd[9] = 255;
        assert!(matches!(
            decode_c2s(v, PlayC2S::BlockDig, &odd).unwrap(),
            PlayPacket::PlayerAction {
                face: morecore_types::Direction::South,
                ..
            }
        ));
    }
}

#[test]
fn decode_use_item_on() {
    let pos = BlockPos::new(0, 3, 0);
    for v in ProtocolVersion::ALL {
        let mut b = Vec::new();
        b.write_varint(1); // off hand
        b.write_position(pos);
        b.write_varint(5); // east
        for c in [1.0f32, 0.5, 0.25] {
            b.write_f32(c);
        }
        b.write_bool(false);
        if v != V1_16_5 {
            b.write_bool(false);
            b.write_varint(7);
        }
        let p = decode_c2s(v, PlayC2S::BlockPlace, &b).unwrap();
        assert_eq!(
            p,
            PlayPacket::UseItemOn {
                hand: Hand::Off,
                pos,
                face: morecore_types::Direction::East,
                cursor: [1.0, 0.5, 0.25],
                inside_block: false,
                sequence: if v == V1_16_5 { 0 } else { 7 },
            },
            "{v}"
        );
        // Face 6 does not exist.
        let mut bad = b.clone();
        bad[1 + 8] = 6;
        assert!(decode_c2s(v, PlayC2S::BlockPlace, &bad).is_err(), "{v}");
    }
}

#[test]
fn outbound_pickaxe_damage_has_one_shared_slot_layout() {
    let pickaxe = ItemStack::new(morecore_data::item_by_name("diamond_pickaxe").unwrap(), 1);
    let damaged = pickaxe.with_damage(291);
    assert_eq!(pickaxe.damage, 0);
    // Exact independent slot bytes: legacy NBT root + TAG_Int Damage, modern component ID 3
    // followed by a VarInt. Canonical item IDs have different remaps in each version.
    let cases: [(ProtocolVersion, &[u8]); 3] = [
        (
            V1_16_5,
            &[
                1, 0xdd, 4, 1, 10, 0, 0, 3, 0, 6, b'D', b'a', b'm', b'a', b'g', b'e', 0, 0, 1, 35, 0,
            ],
        ),
        (V1_21_4, &[1, 0xe7, 6, 1, 0, 3, 0xa3, 2]),
        (V1_21_11, &[1, 0xaa, 7, 1, 0, 3, 0xa3, 2]),
    ];
    for (v, expected) in cases {
        let equipment = SetEquipment {
            entity_id: 42,
            items: vec![(EquipmentSlot::MainHand, Some(damaged))],
        };
        let single = SetContainerSlot {
            window_id: 0,
            state_id: 12,
            slot: 36,
            item: Some(damaged),
        };
        let content = SetContainerContent {
            window_id: 0,
            state_id: 12,
            slots: &[Some(damaged), None],
            carried: Some(damaged),
        };
        let entity = SetEntityData {
            entity_id: 43,
            entries: vec![(entity_data::item_stack(v), MetaValue::ItemStack(Some(damaged)))],
        };
        assert_eq!(&body(&equipment, v)[2..], expected, "{v}");
        assert_eq!(
            &body(&single, v)[if v == V1_16_5 { 3 } else { 4 }..],
            expected,
            "{v}"
        );
        let mut contents = expected.to_vec();
        contents.push(0); // Invisible empty second slot.
        if v != V1_16_5 {
            contents.extend_from_slice(expected); // Modern also carries the cursor slot.
        }
        assert_eq!(&body(&content, v)[3..], contents, "{v}");
        let bytes = body(&entity, v);
        assert_eq!(&bytes[3..bytes.len() - 1], expected, "{v}");
        assert_eq!(bytes.last(), Some(&0xff));
        let mut clean = Vec::new();
        ItemStack::write_optional(Some(&pickaxe), &mut clean, v).unwrap();
        let expected_clean = if v == V1_16_5 {
            [1, 0xdd, 4, 1, 0]
        } else {
            [1, expected[1], expected[2], 0, 0]
        };
        assert_eq!(clean, expected_clean);
    }
}

#[test]
fn creative_slot_never_decodes_client_claimed_durability() {
    let clean = ItemStack::new(morecore_data::item_by_name("diamond_pickaxe").unwrap(), 1);
    let attacker_claim = clean.with_damage(291);
    for v in ProtocolVersion::ALL {
        let mut payload = Vec::new();
        payload.write_i16(36);
        ItemStack::write_optional(Some(&attacker_claim), &mut payload, v).unwrap();
        assert_eq!(
            decode_c2s(v, PlayC2S::SetCreativeSlot, &payload).unwrap(),
            PlayPacket::SetCreativeSlot {
                slot: 36,
                item: Some(clean)
            },
            "{v}"
        );
    }
}

#[test]
fn decode_creative_slot() {
    let stone = morecore_data::item_by_name("stone").unwrap();
    for v in ProtocolVersion::ALL {
        let wire = i32::from(morecore_data::remap::item(v, stone));
        let mut b = Vec::new();
        b.write_i16(36);
        if v == V1_16_5 {
            b.write_bool(true);
            b.write_varint(wire);
            b.write_i8(64);
            b.write_u8(0); // no NBT
        } else {
            b.write_varint(64);
            b.write_varint(wire);
            b.write_varint(0); // components added
            b.write_varint(0); // components removed
        }
        let p = decode_c2s(v, PlayC2S::SetCreativeSlot, &b).unwrap();
        assert_eq!(
            p,
            PlayPacket::SetCreativeSlot {
                slot: 36,
                item: Some(ItemStack::new(stone, 64))
            },
            "{v}"
        );
        // Empty slot.
        let mut e = Vec::new();
        e.write_i16(-1);
        e.write_u8(0);
        assert_eq!(
            decode_c2s(v, PlayC2S::SetCreativeSlot, &e).unwrap(),
            PlayPacket::SetCreativeSlot { slot: -1, item: None },
            "{v}"
        );
        // A stack of air is an empty slot; an unknown item id is an error.
        for (id, ok) in [(0, true), (i32::MAX, false)] {
            let mut a = Vec::new();
            a.write_i16(36);
            if v == V1_16_5 {
                a.write_bool(true);
                a.write_varint(id);
                a.write_i8(1);
                a.write_u8(0);
            } else {
                a.write_varint(1);
                a.write_varint(id);
                a.write_varint(0);
                a.write_varint(0);
            }
            let decoded = decode_c2s(v, PlayC2S::SetCreativeSlot, &a);
            if ok {
                assert_eq!(
                    decoded.unwrap(),
                    PlayPacket::SetCreativeSlot { slot: 36, item: None },
                    "{v}"
                );
            } else {
                assert!(decoded.is_err(), "{v}");
            }
        }
    }
}

#[test]
fn block_acks_per_version() {
    let ack = BlockChangedAck { sequence: 300 };
    assert!(encode(&ack, V1_16_5).is_err());
    assert_eq!(body(&ack, V1_21_4), vec![0xAC, 0x02]);
    let stone = morecore_data::BlockState::default_of("stone").unwrap();
    let legacy = LegacyDiggingAck {
        pos: BlockPos::new(1, 2, 3),
        state: stone.0,
        action: PlayerActionKind::StartDestroyBlock,
        successful: true,
    };
    assert!(encode(&legacy, V1_21_11).is_err());
    let b = body(&legacy, V1_16_5);
    let mut r = Reader::new(&b);
    assert_eq!(r.position().unwrap(), BlockPos::new(1, 2, 3));
    assert_eq!(r.varint().unwrap(), 1, "stone is state 1 in 1.16.5 too");
    assert_eq!((r.varint().unwrap(), r.bool().unwrap()), (0, true));
    assert!(r.is_empty());
}

#[test]
fn item_slots_per_version() {
    let stone = morecore_data::item_by_name("stone").unwrap();
    let packet = SetContainerSlot {
        window_id: 0,
        state_id: 5,
        slot: 36,
        item: Some(ItemStack::new(stone, 3)),
    };
    for v in ProtocolVersion::ALL {
        let wire = i32::from(morecore_data::remap::item(v, stone));
        let b = body(&packet, v);
        let mut r = Reader::new(&b);
        if v == V1_16_5 {
            assert_eq!(r.i8().unwrap(), 0);
        } else {
            assert_eq!((r.varint().unwrap(), r.varint().unwrap()), (0, 5), "{v}");
        }
        assert_eq!(r.i16().unwrap(), 36);
        if v == V1_16_5 {
            assert!(r.bool().unwrap());
            assert_eq!(
                (r.varint().unwrap(), r.i8().unwrap(), r.u8().unwrap()),
                (wire, 3, 0)
            );
        } else {
            let fields = [
                r.varint().unwrap(),
                r.varint().unwrap(),
                r.varint().unwrap(),
                r.varint().unwrap(),
            ];
            assert_eq!(fields, [3, wire, 0, 0], "{v}");
        }
        assert!(r.is_empty(), "{v}");

        // An empty slot, and a slot with count 0, are written the same way.
        let empty = body(&SetContainerSlot { item: None, ..packet }, v);
        let zero = body(
            &SetContainerSlot {
                item: Some(ItemStack::new(stone, 0)),
                ..packet
            },
            v,
        );
        assert_eq!(empty, zero, "{v}");
        assert_eq!(*empty.last().unwrap(), 0, "{v}");
    }
}

#[test]
fn equipment_layout() {
    let stone = morecore_data::item_by_name("stone").unwrap();
    let p = SetEquipment {
        entity_id: 9,
        items: vec![
            (EquipmentSlot::MainHand, Some(ItemStack::new(stone, 1))),
            (EquipmentSlot::Head, None),
        ],
    };
    for v in ProtocolVersion::ALL {
        let b = body(&p, v);
        let mut r = Reader::new(&b);
        assert_eq!(r.varint().unwrap(), 9);
        assert_eq!(r.u8().unwrap(), 0x80, "more entries follow");
        if v == V1_16_5 {
            assert!(r.bool().unwrap());
            r.varint().unwrap();
            assert_eq!((r.i8().unwrap(), r.u8().unwrap()), (1, 0));
        } else {
            assert_eq!(r.varint().unwrap(), 1);
            r.varint().unwrap();
            assert_eq!((r.varint().unwrap(), r.varint().unwrap()), (0, 0));
        }
        assert_eq!(r.u8().unwrap(), 5, "last entry: head");
        assert_eq!(r.u8().unwrap(), 0, "empty");
        assert!(r.is_empty(), "{v}");
    }
    let none = SetEquipment {
        entity_id: 9,
        items: Vec::new(),
    };
    assert!(
        encode(&none, V1_21_11).is_err(),
        "an empty equipment packet is malformed"
    );
}

#[test]
fn block_destroy_effect_uses_version_state_ids() {
    let grass = morecore_data::BlockState::default_of("grass_block").unwrap();
    let pos = BlockPos::new(-3, 70, 12);
    for v in ProtocolVersion::ALL {
        let b = body(&BlockDestroyEffect { pos, state: grass.0 }, v);
        let mut r = Reader::new(&b);
        assert_eq!(r.i32().unwrap(), 2001);
        assert_eq!(r.position().unwrap(), pos);
        let state = r.i32().unwrap();
        assert_eq!(
            state,
            i32::from(morecore_data::remap::block_state(v, grass.0)),
            "{v}"
        );
        assert!(!r.bool().unwrap());
        assert!(r.is_empty());
    }
}

#[test]
fn bell_ring_uses_version_block_ids_and_the_exact_horizontal_face() {
    use morecore_types::Direction;

    let pos = BlockPos::new(-3, 70, 12);
    for (v, packet_id, bell_id) in [(V1_16_5, 10, 677), (V1_21_4, 8, 811), (V1_21_11, 7, 846)] {
        for (face, direction) in [
            (Direction::North, 2),
            (Direction::South, 3),
            (Direction::West, 4),
            (Direction::East, 5),
        ] {
            let action = BellRingAnimation { pos, face };
            assert_eq!(action.id(v), Some(packet_id));
            let bytes = body(&action, v);
            let mut r = Reader::new(&bytes);
            assert_eq!(r.position().unwrap(), pos);
            assert_eq!(r.u8().unwrap(), 1);
            assert_eq!(r.u8().unwrap(), direction);
            assert_eq!(r.varint().unwrap(), bell_id);
            assert!(r.is_empty(), "{v}");
        }
        let vertical = BellRingAnimation {
            pos,
            face: Direction::Up,
        };
        let mut bytes = Vec::new();
        assert!(vertical.encode_body(&mut bytes, v).is_err());
        assert!(bytes.is_empty());
    }
}

#[test]
fn decode_pick_item() {
    let pos = BlockPos::new(4, -5, 6);
    let mut b = Vec::new();
    b.write_position(pos);
    b.write_bool(true);
    for v in [V1_21_4, V1_21_11] {
        assert_eq!(
            decode_c2s(v, PlayC2S::PickItemFromBlock, &b).unwrap(),
            PlayPacket::PickItemFromBlock {
                pos,
                include_data: true
            }
        );
    }
    assert!(PlayC2S::PickItemFromBlock.id(V1_16_5).is_none());
    assert_eq!(
        decode_c2s(V1_16_5, PlayC2S::PickItem, &[12]).unwrap(),
        PlayPacket::PickInventorySlot { slot: 12 }
    );
}

#[test]
fn container_click_close_match_independent_wire_fixtures() {
    // Produced by minecraft-protocol's play/serverbound serializer. The three
    // tails contain legacy NBT slots, modern slots, and optional hashed slots.
    let samples: [(ProtocolVersion, &[u8], &[u8]); 3] = [
        (
            V1_16_5,
            &[9, 200, 252, 25, 255, 255, 133, 6, 1, 1, 12, 0],
            &[10, 200],
        ),
        (
            V1_21_4,
            &[16, 172, 2, 41, 252, 25, 255, 6, 1, 0, 36, 12, 1, 0, 0, 0],
            &[17, 172, 2],
        ),
        (
            V1_21_11,
            &[
                17, 172, 2, 41, 252, 25, 255, 6, 1, 0, 36, 1, 1, 12, 1, 3, 255, 255, 255, 249, 0, 0,
            ],
            &[18, 172, 2],
        ),
    ];
    for (v, click, close) in samples {
        let legacy = v == V1_16_5;
        let window = if legacy { 200 } else { 300 };
        let decode = |packet: &[u8]| {
            let mut reader = Reader::new(packet);
            let id = reader.varint().unwrap();
            PlayPacket::decode(v, id, &mut reader).unwrap()
        };
        assert_eq!(
            decode(click),
            PlayPacket::ContainerClick(ContainerClick {
                window,
                state_id: (!legacy).then_some(41),
                slot: -999,
                button: -1,
                mode: 6,
                action: legacy.then_some(-123),
            })
        );
        assert_eq!(decode(close), PlayPacket::ContainerClose { window });
    }
}

#[test]
fn legacy_container_transaction_matches_both_generated_ids_and_signed_fields() {
    let c2s = PlayC2S::Transaction.id(V1_16_5).unwrap();
    let client = ContainerAck {
        window: -5,
        action: -123,
        accepted: false,
    };
    assert_eq!(c2s, 7);
    assert_eq!(
        PlayPacket::decode(V1_16_5, c2s, &mut Reader::new(&[251, 255, 133, 0])),
        Ok(PlayPacket::ContainerAck(client))
    );

    let server = ContainerAck {
        accepted: true,
        ..client
    };
    assert_eq!(server.id(V1_16_5), Some(17));
    assert_eq!(body(&server, V1_16_5), [251, 255, 133, 1]);
    for v in [V1_21_4, V1_21_11] {
        assert_eq!(PlayC2S::Transaction.id(v), None);
        assert_eq!(server.id(v), None);
        assert!(server.encode_body(&mut Vec::new(), v).is_err());
    }
}

#[test]
fn container_header_rejects_missing_unbounded_or_impossible_prediction_tails() {
    let decode =
        |v, bytes: &[u8]| PlayPacket::decode(v, PlayC2S::WindowClick.id(v).unwrap(), &mut Reader::new(bytes));
    assert_eq!(decode(V1_16_5, &[0, 0, 36, 0, 0, 1, 0]), Err(DecodeError::Eof));
    for v in [V1_21_4, V1_21_11] {
        assert_eq!(
            decode(v, &[0, 0, 0, 36, 0, 0, 2, 0, 36, 0, 0]),
            Err(DecodeError::Eof)
        );
        assert_eq!(
            decode(v, &[0, 0, 0, 36, 0, 0, 129, 1, 0]),
            Err(DecodeError::TooLong { len: 129, max: 128 })
        );
    }
    let mut excessive = vec![0, 0, 36, 0, 0, 1, 0];
    excessive.resize(excessive.len() + 2 * 1024 * 1024 + 1, 0);
    assert!(matches!(
        decode(V1_16_5, &excessive),
        Err(DecodeError::TooLong { .. })
    ));
}

#[test]
fn death_message_and_respawn_command_match_independent_wire_fixtures() {
    // Produced and decoded by minecraft-protocol's play codec per version.
    let death = CombatDeath {
        player_id: 321,
        message: Text::literal("MoreCore death"),
    };
    let legacy_body = b"\x02\xc1\x02\xff\xff\xff\xff\x10\"MoreCore death\"";
    let modern_body = b"\xc1\x02\x08\x00\x0eMoreCore death";
    for (v, death_id, request_id, message) in [
        (V1_16_5, 0x31, 0x04, legacy_body.as_slice()),
        (V1_21_4, 0x3e, 0x0a, modern_body.as_slice()),
        (V1_21_11, 0x42, 0x0b, modern_body.as_slice()),
    ] {
        assert_eq!(death.id(v), Some(death_id));
        assert_eq!(body(&death, v), message);
        let decode = |bytes: &[u8]| PlayPacket::decode(v, request_id, &mut Reader::new(bytes));
        assert_eq!(decode(&[0]), Ok(PlayPacket::RequestRespawn));
        assert_eq!(decode(&[1]), Ok(PlayPacket::Other(PlayC2S::ClientCommand)));
        assert_eq!(decode(&[]), Err(DecodeError::Eof));
        assert_eq!(decode(&[0, 3]), Err(DecodeError::TrailingBytes(1)));
        assert_eq!(
            decode(&[2]),
            Err(DecodeError::InvalidValue("client command action"))
        );
    }
}

#[test]
fn named_block_sound_wire_matches_independent_legacy_and_modern_decoders() {
    // Fixture decoded via minecraft-protocol for each version, including a zero direct
    // holder selector on modern protocols. Coordinates are (-2.5, 64.5, 7.5).
    let packet = BlockSound {
        sound: "minecraft:block.wood.place",
        pos: BlockPos::new(-3, 64, 7),
        volume: 1.0,
        pitch: 0.8,
        seed: 0x0102_0304_0506_0708,
    };
    let legacy = b"\x1aminecraft:block.wood.place\x04\xff\xff\xff\xec\x00\x00\x02\x04\x00\x00\x00\x3c\x3f\x80\x00\x00\x3f\x4c\xcc\xcd";
    let modern = b"\x00\x1aminecraft:block.wood.place\x00\x04\xff\xff\xff\xec\x00\x00\x02\x04\x00\x00\x00\x3c\x3f\x80\x00\x00\x3f\x4c\xcc\xcd\x01\x02\x03\x04\x05\x06\x07\x08";
    for (v, id, expected) in [
        (V1_16_5, 0x18, legacy.as_slice()),
        (V1_21_4, 0x6f, modern.as_slice()),
        (V1_21_11, 0x73, modern.as_slice()),
    ] {
        assert_eq!(packet.id(v), Some(id));
        assert_eq!(body(&packet, v), expected);
    }
    for invalid in [
        BlockSound {
            sound: "block.wood.place",
            ..packet
        },
        BlockSound {
            sound: "minecraft:",
            ..packet
        },
        BlockSound {
            volume: f32::NAN,
            ..packet
        },
        BlockSound {
            pitch: -0.5,
            ..packet
        },
        BlockSound {
            pos: BlockPos::new(i32::MAX, 0, 0),
            ..packet
        },
    ] {
        let mut bytes = vec![0x42];
        assert!(invalid.encode_body(&mut bytes, V1_21_11).is_err());
        assert_eq!(bytes, [0x42]);
    }
}

#[test]
fn attack_entity_and_hurt_feedback_match_independent_wire_fixtures() {
    // Produced and decoded by minecraft-protocol's play codec per version.
    let attack = b"\xc1\x02\x01\x01";
    let interact = b"\xc1\x02\x00\x01\x01";
    let interact_at = b"\xc1\x02\x02\x3e\x80\x00\x00\x3f\x40\x00\x00\xbf\x00\x00\x00\x01\x01";
    let modern = HurtAnimation {
        entity_id: 321,
        yaw: 45.5,
    };
    let legacy = EntityEvent {
        entity_id: 321,
        event: 2,
    };
    for (v, use_id, hurt_id) in [
        (V1_16_5, 0x0e, None),
        (V1_21_4, 0x18, Some(0x25)),
        (V1_21_11, 0x19, Some(0x29)),
    ] {
        let decode = |bytes: &[u8]| PlayPacket::decode(v, use_id, &mut Reader::new(bytes));
        assert_eq!(decode(attack), Ok(PlayPacket::AttackEntity { target: 321 }));
        for packet in [interact.as_slice(), interact_at.as_slice()] {
            assert_eq!(decode(packet), Ok(PlayPacket::Other(PlayC2S::UseEntity)));
            assert_eq!(decode(&packet[..packet.len() - 1]), Err(DecodeError::Eof));
        }
        for packet in [
            b"\xc1\x02\x00\x00\x01".as_slice(),
            b"\xc1\x02\x02\x3e\x80\x00\x00\x3f\x40\x00\x00\xbf\x00\x00\x00\x00\x01".as_slice(),
        ] {
            assert_eq!(decode(packet), Ok(PlayPacket::InteractEntity { target: 321 }));
            assert_eq!(decode(&packet[..packet.len() - 1]), Err(DecodeError::Eof));
        }
        assert_eq!(decode(&attack[..3]), Err(DecodeError::Eof));
        assert_eq!(
            decode(b"\x00\x01\x00"),
            Err(DecodeError::InvalidValue("interaction entity id"))
        );
        assert_eq!(
            decode(b"\x01\x03\x00"),
            Err(DecodeError::InvalidValue("entity interaction action"))
        );
        assert_eq!(
            decode(b"\x01\x00\x02\x00"),
            Err(DecodeError::InvalidValue("hand"))
        );
        assert_eq!(decode(b"\x01\x01\x00\x00"), Err(DecodeError::TrailingBytes(1)));
        assert_eq!(modern.id(v), hurt_id);
        if v == V1_16_5 {
            assert!(modern.encode_body(&mut Vec::new(), v).is_err());
            assert_eq!(legacy.id(v), Some(0x1a));
            assert_eq!(body(&legacy, v), b"\x00\x00\x01\x41\x02");
        } else {
            assert_eq!(body(&modern, v), b"\xc1\x02\x42\x36\x00\x00");
        }
    }
}

#[test]
fn chest_open_and_container_close_match_independent_wire_fixtures() {
    // minecraft-protocol serialized and decoded these bodies on all supported
    // versions; prismarine-windows resolved type 2 to generic_9x3/27 chest slots.
    let open = OpenChestScreen {
        window_id: 127,
        title: Text::literal("Chest"),
    };
    let close = CloseContainer { window_id: 127 };
    let close_high = CloseContainer { window_id: 200 };
    for (v, open_id, close_id, open_body, close_high_body) in [
        (
            V1_16_5,
            0x2d,
            0x12,
            b"\x7f\x02\x07\"Chest\"".as_slice(),
            b"\xc8".as_slice(),
        ),
        (
            V1_21_4,
            0x35,
            0x12,
            b"\x7f\x02\x08\x00\x05Chest".as_slice(),
            b"\xc8\x01".as_slice(),
        ),
        (
            V1_21_11,
            0x39,
            0x11,
            b"\x7f\x02\x08\x00\x05Chest".as_slice(),
            b"\xc8\x01".as_slice(),
        ),
    ] {
        assert_eq!(open.id(v), Some(open_id));
        assert_eq!(close.id(v), Some(close_id));
        assert_eq!(body(&open, v), open_body);
        assert_eq!(body(&close, v), [127]);
        assert_eq!(body(&close_high, v), close_high_body);
        for window_id in [0, 128, 255] {
            let packet = OpenChestScreen {
                window_id,
                title: Text::literal("Chest"),
            };
            let mut out = vec![42];
            assert!(packet.encode_body(&mut out, v).is_err());
            assert_eq!(out, [42]);
        }
    }
}

#[test]
fn furnace_open_and_progress_use_native_protocol_fields() {
    let open = OpenFurnaceScreen {
        window_id: 20,
        title: Text::literal("Furnace"),
    };
    let property = SetContainerProperty {
        window_id: 200,
        property: 2,
        value: 199,
    };
    for (version, menu_id, property_id) in [(V1_16_5, 13, 0x14), (V1_21_4, 14, 0x14), (V1_21_11, 14, 0x13)] {
        assert_eq!(&body(&open, version)[..2], &[20, menu_id]);
        assert_eq!(property.id(version), Some(property_id));
        let expected = if version == V1_16_5 {
            b"\xc8\x00\x02\x00\xc7".as_slice()
        } else {
            b"\xc8\x01\x00\x02\x00\xc7".as_slice()
        };
        assert_eq!(body(&property, version), expected);
    }
}

#[test]
fn crafting_table_open_uses_the_native_menu_ids() {
    let open = OpenCraftingScreen {
        window_id: 20,
        title: Text::literal("Crafting"),
    };
    for (version, menu_id) in [(V1_16_5, 11), (V1_21_4, 12), (V1_21_11, 12)] {
        assert_eq!(&body(&open, version)[..2], &[20, menu_id]);
        let invalid = OpenCraftingScreen {
            window_id: 0,
            ..open.clone()
        };
        assert!(invalid.encode_body(&mut Vec::new(), version).is_err());
    }
}

#[test]
fn double_chest_open_matches_independent_wire_fixtures() {
    // Official per-version reports agree on menu type 5; prismarine-windows
    // resolved it to generic_9x6 with 54 chest slots. Wire bytes from minecraft-protocol.
    let open = OpenDoubleChestScreen {
        window_id: 127,
        title: Text::translatable("container.chestDouble", Vec::new()),
    };
    let legacy = b"\x7f\x05\x25{\"translate\":\"container.chestDouble\"}";
    let modern = b"\x7f\x05\x0a\x08\x00\x09translate\x00\x15container.chestDouble\x00";
    for (v, id, expected) in [
        (V1_16_5, 0x2d, legacy.as_slice()),
        (V1_21_4, 0x35, modern.as_slice()),
        (V1_21_11, 0x39, modern.as_slice()),
    ] {
        assert_eq!(open.id(v), Some(id));
        assert_eq!(body(&open, v), expected);
        let mut invalid = open.clone();
        let mut bytes = vec![42];
        for window_id in [0, 128, 255] {
            invalid.window_id = window_id;
            assert!(invalid.encode_body(&mut bytes, v).is_err());
            assert_eq!(bytes, [42]);
        }
    }
}
