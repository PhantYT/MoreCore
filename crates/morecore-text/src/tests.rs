use morecore_nbt::Tag;
use morecore_types::ProtocolVersion::{self, *};

use super::*;

fn sample() -> Text {
    Text::literal("Hello ")
        .color(NamedColor::Gold)
        .bold(true)
        .append(
            Text::literal("world")
                .color(Color::Rgb(0x12AB34))
                .click(ClickEvent::RunCommand("spawn".into()))
                .hover_text(Text::literal("Go to spawn")),
        )
        .append(Text::translatable(
            "chat.type.text",
            vec!["Steve".into(), Text::literal("hi").italic(true)],
        ))
}

#[test]
fn plain_literal_is_bare_string() {
    let t = Text::literal("a \"quoted\"\nline");
    assert_eq!(t.to_json(V1_16_5), r#""a \"quoted\"\nline""#);
    assert_eq!(t.to_nbt(V1_21_4), Tag::String("a \"quoted\"\nline".into()));
}

#[test]
fn json_1_16_5_format() {
    let json = sample().to_json(V1_16_5);
    assert_eq!(
        json,
        concat!(
            r#"{"text":"Hello ","color":"gold","bold":true,"extra":["#,
            r##"{"text":"world","color":"#12AB34","clickEvent":{"action":"run_command","value":"/spawn"},"##,
            r#""hoverEvent":{"action":"show_text","contents":"Go to spawn"}},"#,
            r#"{"translate":"chat.type.text","with":[{"text":"Steve"},{"text":"hi","italic":true}]}]}"#
        )
    );
}

#[test]
fn json_1_21_11_uses_snake_case_events() {
    let json = sample().to_json(V1_21_11);
    assert!(
        json.contains(r#""click_event":{"action":"run_command","command":"/spawn"}"#),
        "{json}"
    );
    assert!(
        json.contains(r#""hover_event":{"action":"show_text","value":"Go to spawn"}"#),
        "{json}"
    );
    let json = sample().to_json(V1_21_4);
    assert!(
        json.contains(r#""clickEvent":{"action":"run_command","value":"/spawn"}"#),
        "{json}"
    );
}

#[test]
fn json_round_trip_all_versions() {
    for v in ProtocolVersion::ALL {
        let parsed = Text::from_json(&sample().to_json(v)).unwrap();
        assert_eq!(parsed, sample(), "{v}");
    }
}

#[test]
fn nbt_round_trip_and_homogeneous_lists() {
    for v in [V1_21_4, V1_21_11] {
        let tag = sample().to_nbt(v);
        let Tag::Compound(c) = &tag else {
            panic!("expected compound")
        };
        match c.get("extra") {
            Some(Tag::List(morecore_nbt::List::Compound(items))) => assert_eq!(items.len(), 2),
            other => panic!("extra: {other:?}"),
        }
        // Encodes as valid network NBT and parses back.
        let mut buf = Vec::new();
        morecore_nbt::write_network_tag(&mut buf, &tag).unwrap();
        let back = morecore_nbt::read_network_tag(&mut &buf[..], Default::default())
            .unwrap()
            .unwrap();
        assert_eq!(Text::from_nbt(&back).unwrap(), sample(), "{v}");
    }
}

#[test]
fn hover_entity_and_item_per_version() {
    let uuid = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdefu128;
    let t = Text::literal("x").hover(HoverEvent::ShowEntity {
        entity_type: "minecraft:pig".into(),
        uuid,
        name: Some("Pig".into()),
    });
    let old = t.to_json(V1_16_5);
    assert!(
        old.contains(r#""id":"01234567-89ab-cdef-0123-456789abcdef""#),
        "{old}"
    );
    assert!(old.contains(r#""contents":{"type":"minecraft:pig""#), "{old}");
    let new = t.to_json(V1_21_11);
    assert!(
        new.contains(r#""hover_event":{"action":"show_entity","id":"minecraft:pig","uuid":["#),
        "{new}"
    );
    for v in ProtocolVersion::ALL {
        assert_eq!(Text::from_json(&t.to_json(v)).unwrap(), t, "{v}");
    }
    let item = Text::literal("i").hover(HoverEvent::ShowItem {
        id: "minecraft:diamond".into(),
        count: 3,
        components: None,
    });
    assert!(
        item.to_json(V1_21_11)
            .contains(r#""action":"show_item","id":"minecraft:diamond","count":3"#)
    );
    for v in ProtocolVersion::ALL {
        assert_eq!(Text::from_json(&item.to_json(v)).unwrap(), item, "{v}");
    }
}

#[test]
fn parse_lenient_forms() {
    let t = Text::from_json(r#"["a", {"text": "b", "color": "red"}, "c"]"#).unwrap();
    assert_eq!(t.to_plain(), "abc");
    assert_eq!(t.extra[0].style.color, Some(Color::Named(NamedColor::Red)));
    assert_eq!(Text::from_json("42").unwrap().to_plain(), "42");
    assert!(Text::from_json("[]").is_err());
    assert!(Text::from_json("null").is_err());
    assert!(Text::from_json("{").is_err());
    // Deep nesting is rejected without stack overflow.
    let deep = "[".repeat(10_000) + "\"x\"" + &"]".repeat(10_000);
    assert!(Text::from_json(&deep).is_err());
    // Heterogeneous NBT list wrapper.
    let c = morecore_nbt::Compound::new().with("", "wrapped");
    assert_eq!(Text::from_nbt(&Tag::Compound(c)).unwrap().to_plain(), "wrapped");
}

#[test]
fn shadow_color_only_for_new_versions() {
    let mut t = Text::literal("s").color(NamedColor::Red);
    t.style.shadow_color = Some(0xFF00_0000);
    assert!(!t.to_json(V1_16_5).contains("shadow_color"));
    assert!(t.to_json(V1_21_4).contains(r#""shadow_color":-16777216"#));
}

#[test]
fn legacy_parse() {
    let t = legacy::parse("§aGreen §lBold§r plain §x§1§2§3§4§5§6hex");
    let parts: Vec<_> = t
        .extra
        .iter()
        .map(|p| (p.to_plain(), p.style.color, p.style.bold))
        .collect();
    assert_eq!(
        parts,
        vec![
            ("Green ".to_string(), Some(Color::Named(NamedColor::Green)), None),
            (
                "Bold".to_string(),
                Some(Color::Named(NamedColor::Green)),
                Some(true)
            ),
            (" plain ".to_string(), None, None),
            ("hex".to_string(), Some(Color::Rgb(0x123456)), None),
        ]
    );
    assert_eq!(
        legacy::parse_with("Tom & Jerry &cred", '&').to_plain(),
        "Tom & Jerry red"
    );
    assert_eq!(legacy::parse("no codes").to_plain(), "no codes");
    assert_eq!(legacy::parse("trailing §").to_plain(), "trailing §");
    assert_eq!(legacy::strip("§aA§lB"), "AB");
}

#[test]
fn legacy_round_trip() {
    for s in [
        "§aGreen §lBold§r plain",
        "§cred §9blue",
        "§x§1§2§3§4§5§6hex §ltoo",
    ] {
        let t = legacy::parse(s);
        assert_eq!(legacy::to_legacy(&t, true), s, "{s}");
    }
    let rgb = Text::literal("x").color(Color::Rgb(0xFF5555));
    assert_eq!(legacy::to_legacy(&rgb, false), "§cx");
}

#[test]
fn color_parse() {
    assert_eq!(Color::parse("#FFaa00"), Some(Color::Rgb(0xFFAA00)));
    assert_eq!(
        Color::parse("dark_purple"),
        Some(Color::Named(NamedColor::DarkPurple))
    );
    assert_eq!(Color::parse("#12345"), None);
    assert_eq!(Color::parse("nope"), None);
    assert_eq!(NamedColor::from_code('e'), Some(NamedColor::Yellow));
    assert_eq!(NamedColor::Yellow.code(), 'e');
}
