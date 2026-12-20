use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use morecore_data::packets::PlayS2C;
use morecore_server::offline_nether_batch::stage_selected_nether_stages_preview;
use morecore_types::{ChunkPos, Dimension, ProtocolVersion};
use morecore_world::net::chunk_packets;

#[test]
#[ignore = "requires Node and the locked tools/bots dependencies"]
fn selected_nether_client_decodes_native_fixture_without_a_world() {
    // The pinned Java fixture defines this one selected-stage center's light.
    let center = ChunkPos::new(-1, -16);
    let version = ProtocolVersion::V1_21_11;
    let chunk = stage_selected_nether_stages_preview(0, center, 2).unwrap().center;
    let packets = chunk_packets(&chunk, version);
    let [(PlayS2C::MapChunk, body)] = packets.as_slice() else {
        panic!("expected exactly one modern chunk packet");
    };
    let id = u8::try_from(PlayS2C::MapChunk.id(version).unwrap()).unwrap();
    assert!(id < 128, "the fixture expects a one-byte VarInt packet ID");
    let packet_len = u32::try_from(body.len() + 1).unwrap();
    assert!(packet_len <= 1024 * 1024);

    // In-memory pipe format: BE u32 packet size, packet with ID, then one
    // canonical BE u16 block ID per position in the complete Nether envelope.
    let mut input = Vec::new();
    input.extend_from_slice(&packet_len.to_be_bytes());
    input.push(id);
    input.extend_from_slice(body);
    let dimension = Dimension::Nether;
    for y in dimension.min_y()..dimension.min_y() + i32::try_from(dimension.height()).unwrap() {
        for z in 0..16 {
            for x in 0..16 {
                input.extend_from_slice(&chunk.block(x, y, z).0.to_be_bytes());
            }
        }
    }

    let bots = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/bots");
    let mut client = Command::new("node")
        .arg(bots.join("nether-selected-client.mjs"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let result = client.stdin.take().unwrap().write_all(&input);
    let out = client.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    result.unwrap();
    assert!(out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "PASS 1.21.11 generated Nether client: 65536 block states, 73728 native light cells, walkable fixture floor."
    );
}

#[test]
fn nether_gap_cli_rejects_invalid_input_without_creating_world() {
    // All calls use the binary entry point, not just the gap inspection API.
    let world = std::env::temp_dir().join(format!(
        "morecore-nether-gap-cli-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    assert!(!world.exists());

    for (x, flag, code, error) in [
        ("wat", None, 2, "Usage: morecore world-check-nether-gap"),
        (
            "0",
            Some("--unknown"),
            2,
            "Usage: morecore world-check-nether-gap",
        ),
        ("1874998", Some("--compare-scratch"), 1, "leave no room"),
        ("-1", Some("--compare-scratch"), 1, "World operation failed:"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_morecore"));
        command.args(["world-check-nether-gap", x, "-16"]).arg(&world);
        command.args(flag);
        let output = command.output().unwrap();
        assert_eq!(output.status.code(), Some(code));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(error), "unexpected diagnostic: {stderr}");
        assert!(!world.exists());
    }
}
