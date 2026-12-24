use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct EmptyWorkdir(PathBuf);

impl Drop for EmptyWorkdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn carved_lit_nether_diagnostic_binary_reports_native_light_without_world_io() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-carved-preview-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();

    let launch = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .arg("nether-preview")
            .args(args)
            .output()
            .unwrap()
    };
    let report = launch(&["--carved-lit", "0", "-4", "-18"]);
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    assert!(report.stderr.is_empty());
    let report = String::from_utf8(report.stdout).unwrap();
    for line in [
        "Offline Nether chunk (-4, -18)",
        "Stage: seeded Nether surface after default caves with block light",
        "No world was read or written; not playable terrain.",
        "Biome quart cells: 1024",
        "Cells with block light: 6631",
        "Maximum block light: 15",
        "lava: 5226",
    ] {
        assert!(report.lines().any(|actual| actual == line), "missing {line:?}");
    }
    let tsv = launch(&["--carved-lit-tsv", "0", "-4", "-18"]);
    assert!(tsv.status.success());
    assert!(tsv.stderr.is_empty());
    let tsv = String::from_utf8(tsv.stdout).unwrap();
    let mut lines = tsv.lines();
    for expected in [
        "schema\tmorecore.nether-preview.v1",
        "stage\tcarved_lit",
        "seed\t0",
        "chunk_x\t-4",
        "chunk_z\t-18",
        "logical_height\t128",
        "section_height\t256",
        "biome_quart_cells\t1024",
        "light_layer_count\t18",
    ] {
        assert_eq!(lines.next(), Some(expected));
    }
    let histogram = [
        67_097, 158, 143, 123, 103, 73, 66, 87, 92, 94, 93, 93, 94, 92, 94, 5_226,
    ];
    for (level, count) in histogram.into_iter().enumerate() {
        assert_eq!(lines.next().unwrap(), format!("light\t{level}\t{count}"));
    }
    let blocks: Vec<_> = lines.collect();
    assert!(blocks.contains(&"block\tlava\t5226"));
    assert_eq!(
        blocks
            .iter()
            .map(|line| line.rsplit_once('\t').unwrap().1.parse::<u32>().unwrap())
            .sum::<u32>(),
        32_768
    );

    let rejected = launch(&["--carved-lit", "0", "1874998", "0"]);
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Carved and lit preview unavailable"));
    let rejected_tsv = launch(&["--carved-lit-tsv", "0", "1874998", "0"]);
    assert!(!rejected_tsv.status.success());
    assert!(rejected_tsv.stdout.is_empty());
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}

#[test]
fn carved_nbt_binary_emits_one_bounded_diagnostic_envelope_without_files() {
    use morecore_nbt::{ReadLimits, Tag, read_named};
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-carved-nbt-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();
    let launch = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .arg("nether-preview-nbt")
            .args(args)
            .output()
            .unwrap()
    };
    let out = launch(&["0", "-4", "-18"]);
    assert!(out.status.success() && out.stderr.is_empty());
    assert!(out.stdout.len() <= 1024 * 1024);
    let mut bytes = out.stdout.as_slice();
    let (_, root) = read_named(&mut bytes, ReadLimits::default()).unwrap();
    assert!(bytes.is_empty());
    assert!(root.get("Status").is_none() && root.get("sections").is_none());
    assert!(
        matches!(root.get("Format"), Some(Tag::String(format)) if format == "morecore:nether_preview_v1")
    );
    assert!(matches!(root.get("BlockLightBytes"), Some(Tag::ByteArray(light)) if light.len() == 18 * 2048));
    assert!(matches!(root.get("TerrainNbt"), Some(Tag::ByteArray(terrain)) if !terrain.is_empty()));
    let decorated = launch(&["--glowstone-lit", "0", "4", "-16"]);
    assert!(decorated.status.success() && decorated.stderr.is_empty());
    let mut bytes = decorated.stdout.as_slice();
    let (_, root) = read_named(&mut bytes, ReadLimits::default()).unwrap();
    assert!(bytes.is_empty() && root.get("Status").is_none() && root.get("sections").is_none());
    assert!(
        matches!(root.get("Format"), Some(Tag::String(format)) if format == "morecore:nether_glowstone_preview_v1")
    );
    assert!(matches!(root.get("GlowstoneExtraWrites"), Some(Tag::Int(31))));
    assert!(matches!(root.get("GlowstoneWrites"), Some(Tag::Int(0))));
    let Some(Tag::ByteArray(light)) = root.get("BlockLightBytes") else {
        panic!("missing light");
    };
    let lit = light
        .iter()
        .map(|&packed| {
            let value = packed as u8;
            usize::from((value & 15) != 0) + usize::from(value >> 4 != 0)
        })
        .sum::<usize>();
    assert_eq!((light.len(), lit), (18 * 2048, 2426));
    let bad_decorated = launch(&["--glowstone-lit", "0", "1874998", "0"]);
    assert!(!bad_decorated.status.success() && bad_decorated.stdout.is_empty());
    let rejected = launch(&["0", "1874998", "0"]);
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}

#[test]
fn offline_glowstone_preview_reports_repeatable_natural_pair_without_files() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-glowstone-preview-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |x: &str| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-preview", "--glowstone-tsv", "0", x, "-16"])
            .output()
            .unwrap()
    };
    let first = launch("4");
    let second = launch("4");
    assert!(first.status.success() && first.stderr.is_empty());
    assert!(second.status.success() && second.stderr.is_empty());
    assert_eq!(first.stdout, second.stdout);
    let report = String::from_utf8(first.stdout).unwrap();
    assert_eq!(
        report,
        concat!(
            "schema\tmorecore.nether-glowstone-preview.v1\n",
            "stage\tcarved_then_glowstone_pair_offline\n",
            "seed\t0\nchunk_x\t4\nchunk_z\t-16\n",
            "columns\tvariant\tattempts\tbiome_passes\tgrowth_origins\twrites\tcross_chunk_writes\tmin_xyz\tmax_xyz\n",
            "variant\tglowstone_extra\t9\t9\t1\t31\t2\t73,37,-257\t78,41,-251\n",
            "variant\tglowstone\t10\t10\t0\t0\t0\t-\t-\n",
        )
    );
    let rejected = launch("1874998");
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Glowstone preview unavailable"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}

#[test]
fn selected_nether_stages_nbt_matches_every_native_light_cell_without_files() {
    use morecore_nbt::{ReadLimits, Tag, read_named};

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-selected-nbt-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();
    let launch = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .arg("nether-preview-nbt")
            .args(args)
            .output()
            .unwrap()
    };
    let args = ["--selected-stages-lit", "0", "-1", "-16"];
    let result = launch(&args);
    assert!(result.status.success() && result.stderr.is_empty());
    assert!(result.stdout.len() <= 1024 * 1024);
    let mut bytes = result.stdout.as_slice();
    let (_, root) = read_named(&mut bytes, ReadLimits::default()).unwrap();
    assert!(bytes.is_empty() && root.get("Status").is_none() && root.get("sections").is_none());
    assert!(matches!(
        root.get("Format"),
        Some(Tag::String(format)) if format == "morecore:nether_selected_stages_preview_v1"
    ));
    assert!(matches!(root.get("ChunkX"), Some(Tag::Int(-1))));
    assert!(matches!(root.get("ChunkZ"), Some(Tag::Int(-16))));
    assert!(matches!(root.get("FirstLightSection"), Some(Tag::Int(-1))));
    let Some(Tag::ByteArray(light)) = root.get("BlockLightBytes") else {
        panic!("missing block light");
    };
    let mut layers = 0;
    for line in include_str!("../../../tools/datagen/worldgen-nether-selected-stages-1.21.11.txt").lines() {
        let Some(row) = line.strip_prefix("light ") else {
            continue;
        };
        let (section, runs) = row.split_once(' ').unwrap();
        assert_eq!(section.parse::<i32>().unwrap(), layers as i32 - 1);
        let mut cell = 0;
        for run in runs.split(',') {
            let (count, value) = run.split_once(':').unwrap();
            let count = count.parse::<usize>().unwrap();
            let value = u8::from_str_radix(value, 16).unwrap();
            for _ in 0..count {
                let packed = light[layers * 2048 + cell / 2] as u8;
                assert_eq!(
                    (packed >> ((cell % 2) * 4)) & 15,
                    value,
                    "section {section}, cell {cell}"
                );
                cell += 1;
            }
        }
        assert_eq!(cell, 4096);
        layers += 1;
    }
    assert_eq!((layers, light.len()), (18, 18 * 2048));
    let carved = launch(&args[1..]);
    assert!(carved.status.success());
    let (_, unmodified) = read_named(&mut carved.stdout.as_slice(), ReadLimits::default()).unwrap();
    assert_ne!(root.get("TerrainNbt"), unmodified.get("TerrainNbt"));
    assert!(matches!(root.get("TerrainNbt"), Some(Tag::ByteArray(terrain)) if !terrain.is_empty()));

    for bad in [
        ["--selected-stages-lit", "0", "1874998", "0"],
        ["--selected-stages-lit", "--glowstone-lit", "-1", "-16"],
    ] {
        let rejected = launch(&bad);
        assert!(!rejected.status.success() && rejected.stdout.is_empty());
    }
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}

#[test]
fn cli_selected_nether_diagnostic_reads_into_bounded_owned_scratch() {
    use morecore_nbt::{ReadLimits, Tag, read_named, write_named};
    use morecore_server::offline_nether_batch::{
        OfflineNetherDiagnosticError as Expected, read_selected_nether_diagnostic,
    };
    use morecore_types::{ChunkPos, Dimension};

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-nether-readback-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_morecore"))
        .current_dir(&scratch.0)
        .args(["nether-preview-nbt", "--selected-stages-lit", "0", "-1", "-16"])
        .output()
        .unwrap();
    assert!(output.status.success() && output.stderr.is_empty());
    let pos = ChunkPos::new(-1, -16);
    let read = |bytes: &[u8]| read_selected_nether_diagnostic(bytes, 0, pos);
    let preview = read(&output.stdout).unwrap();
    assert_eq!(preview.terrain.pos(), pos);
    assert_eq!(preview.terrain.dimension(), Dimension::Nether);
    assert_eq!(preview.terrain.height(), 256);
    assert_eq!(preview.recorded_block_light.len(), 18 * 2048);
    assert!(preview.recorded_block_light.iter().any(|&value| value != 0));
    for y in (0..256).step_by(4) {
        assert_eq!(preview.terrain.biome(8, y, 4), preview.terrain.biome(8, 0, 4));
    }
    assert!(matches!(
        read_selected_nether_diagnostic(&output.stdout, 1, pos),
        Err(Expected::Envelope)
    ));
    assert!(matches!(
        read_selected_nether_diagnostic(&output.stdout, 0, ChunkPos::new(-2, -16)),
        Err(Expected::Envelope)
    ));
    let mut trailing = output.stdout.clone();
    trailing.push(0);
    assert!(matches!(read(&trailing), Err(Expected::Envelope)));
    let (_, root) = read_named(&mut output.stdout.as_slice(), ReadLimits::default()).unwrap();
    let mut changed = root.clone();
    changed.insert("BlockLightBytes", Tag::ByteArray(vec![1]));
    let mut bytes = Vec::new();
    write_named(&mut bytes, "", &changed).unwrap();
    assert!(matches!(read(&bytes), Err(Expected::Light)));

    let Some(Tag::ByteArray(terrain)) = root.get("TerrainNbt") else {
        panic!("no terrain");
    };
    let raw = terrain.iter().map(|&byte| byte as u8).collect::<Vec<_>>();
    let (name, mut terrain) = read_named(&mut raw.as_slice(), ReadLimits::default()).unwrap();
    terrain.insert("InhabitedTime", 99_i64);
    let mut altered = Vec::new();
    write_named(&mut altered, &name, &terrain).unwrap();
    changed = root;
    changed.insert(
        "TerrainNbt",
        Tag::ByteArray(altered.into_iter().map(|byte| byte as i8).collect()),
    );
    bytes.clear();
    write_named(&mut bytes, "", &changed).unwrap();
    assert!(matches!(read(&bytes), Err(Expected::Terrain)));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}

#[test]
fn cli_diagnostic_relight_recomputes_ordered_files_without_writing() {
    use morecore_nbt::{ReadLimits, Tag, read_named, write_named};
    use morecore_server::offline_nether_batch::relight_selected_nether_diagnostics;
    use morecore_types::ChunkPos;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = Scratch(std::env::temp_dir().join(format!(
        "morecore-nether-relight-files-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&dir.0).unwrap();
    let world_free_cwd = dir.0.join("cwd");
    fs::create_dir(&world_free_cwd).unwrap();
    let binary = env!("CARGO_BIN_EXE_morecore");
    let paths: [_; 9] = std::array::from_fn(|i| dir.0.join(format!("{i}.nbt")));
    let center = ChunkPos::new(-4, -18);

    // Reuse the repository's synthetic exporter, not a native Minecraft world.
    let mut fixtures: [_; 9] = std::array::from_fn(|i| {
        let x = center.x + i as i32 % 3 - 1;
        let z = center.z + i as i32 / 3 - 1;
        let out = Command::new(binary)
            .current_dir(&world_free_cwd)
            .args(["nether-preview-nbt", "--selected-stages-lit", "0"])
            .args([x.to_string(), z.to_string()])
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty());
        out.stdout
    });
    let outcome =
        relight_selected_nether_diagnostics(0, center, std::array::from_fn(|i| fixtures[i].as_slice()))
            .unwrap();
    let mut calculated = Vec::new();
    for layer in outcome.center.block_light() {
        layer.write_bytes(&mut calculated);
    }
    assert!(calculated.iter().any(|&byte| byte != 0));

    let replace_light = |bytes: &mut Vec<u8>, values: Vec<i8>| {
        let (name, mut root) = read_named(&mut bytes.as_slice(), ReadLimits::default()).unwrap();
        root.insert("BlockLightBytes", Tag::ByteArray(values));
        bytes.clear();
        write_named(bytes, &name, &root).unwrap();
    };
    let launch = |order: [usize; 9], require_match| {
        let mut command = Command::new(binary);
        command
            .current_dir(&world_free_cwd)
            .arg("nether-diagnostic-relight");
        if require_match {
            command.arg("--require-match");
        }
        command
            .args(["0", "-4", "-18"])
            .args(order.iter().map(|&i| &paths[i]))
            .output()
            .unwrap()
    };
    let row_order = std::array::from_fn(|i| i);

    // Flip one value in the bottom padding layer and two values in one
    // packed byte of the first terrain section.
    let mut altered = calculated.clone();
    altered[0] ^= 0x01;
    altered[morecore_world::light::LAYER_BYTES] ^= 0x11;
    replace_light(&mut fixtures[4], altered.into_iter().map(|b| b as i8).collect());
    for (path, bytes) in paths.iter().zip(&fixtures) {
        fs::write(path, bytes).unwrap();
    }
    let substituted = launch(row_order, false);
    assert!(substituted.status.success() && substituted.stderr.is_empty());
    assert_eq!(
        substituted.stdout,
        b"center -4 -18\nlight layers 18\nrecorded center differs\nsection -1 differing light values 1\nsection 0 differing light values 2\n"
    );

    let required = launch(row_order, true);
    assert!(!required.status.success() && required.stdout.is_empty());
    assert_eq!(
        required.stderr,
        b"World operation failed: Recorded center light mismatch:\ncenter -4 -18\nlight layers 18\nrecorded center differs\nsection -1 differing light values 1\nsection 0 differing light values 2\n"
    );

    replace_light(
        &mut fixtures[4],
        calculated.iter().map(|&byte| byte as i8).collect(),
    );
    replace_light(&mut fixtures[0], vec![-1; calculated.len()]);
    for i in [0, 4] {
        fs::write(&paths[i], &fixtures[i]).unwrap();
    }
    let matched = launch(row_order, false);
    assert!(matched.status.success() && matched.stderr.is_empty());
    assert_eq!(
        matched.stdout,
        b"center -4 -18\nlight layers 18\nrecorded center matches\n"
    );

    let required_match = launch(row_order, true);
    assert!(required_match.status.success() && required_match.stderr.is_empty());
    assert_eq!(required_match.stdout, matched.stdout);

    let mut swapped = row_order;
    swapped.swap(0, 1);
    let rejected = launch(swapped, true);
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert_eq!(
        rejected.stderr,
        b"World operation failed: Diagnostic relight refused: Artifact(ChunkPos { x: -5, z: -19 }, Envelope)\n"
    );

    for (path, bytes) in paths.iter().zip(fixtures) {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    assert!(fs::read_dir(&world_free_cwd).unwrap().next().is_none());
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 10);
}

#[test]
fn cli_diagnostic_relight_refuses_invalid_or_oversized_slot_without_output() {
    let dir = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-diagnostic-refusal-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos()
    )));
    fs::create_dir(&dir.0).unwrap();
    let fixture = dir.0.join("diagnostic.nbt");
    let launch = || {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&dir.0)
            .args(["nether-diagnostic-relight", "0", "-4", "-18"])
            .args(std::iter::repeat_n(&fixture, 9))
            .output()
            .unwrap()
    };
    fs::write(&fixture, b"not an NBT diagnostic").unwrap();
    let malformed = launch();
    assert!(!malformed.status.success() && malformed.stdout.is_empty());
    assert!(String::from_utf8_lossy(&malformed.stderr).contains("Diagnostic relight refused"));
    let file = fs::File::create(&fixture).unwrap();
    file.set_len(1024 * 1024 + 1).unwrap();
    drop(file);
    let oversized = launch();
    assert!(!oversized.status.success() && oversized.stdout.is_empty());
    assert!(String::from_utf8_lossy(&oversized.stderr).contains("Cannot read diagnostic slot 0"));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn cli_coast_scratch_export_creates_expected_region_and_refuses_existing_or_invalid() {
    use morecore_data::{BlockState, biome_by_name};
    use morecore_types::{ChunkPos, Dimension};
    use morecore_world::{Chunk, anvil::RegionFile, chunk_nbt::ChunkNbt};

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        EmptyWorkdir(std::env::temp_dir().join(format!("morecore-coast-cli-{}-{nonce}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    let root = dir.0.canonicalize().unwrap();
    let output = root.join("output");
    let pos = ChunkPos::new(-1, -1);
    let dim = Dimension::Overworld;
    let stone = BlockState::default_of("stone").unwrap();
    let ocean = biome_by_name("ocean").unwrap();
    let plains = biome_by_name("plains").unwrap();
    let inputs: [_; 9] = std::array::from_fn(|slot| {
        let at = ChunkPos::new(pos.x + slot as i32 % 3 - 1, pos.z + slot as i32 / 3 - 1);
        let mut chunk = Chunk::new_in_dimension(at, dim.min_y(), dim.height(), ocean, dim);
        if slot == 4 {
            for z in -16..0 {
                for x in -16..0 {
                    if x < -8 {
                        for y in 67..=71 {
                            chunk.set_block_deferred_light(x, y, z, stone).unwrap();
                        }
                        chunk.set_biome(x, 71, z, plains);
                    } else {
                        chunk.set_block_deferred_light(x, 59, z, stone).unwrap();
                    }
                }
            }
        }
        let path = root.join(format!("record-{slot}.nbt"));
        fs::write(&path, ChunkNbt::from_chunk(chunk).encode().unwrap()).unwrap();
        path
    });
    let launch = |target: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&root)
            .args(["coast-scratch-export", "--owned-fixture"])
            .arg(target)
            .args(["-1", "-1"])
            .args(&inputs)
            .output()
            .unwrap()
    };
    let result = launch(&output);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("Scratch region: r.-1.-1.mca"));
    let file = output.join("r.-1.-1.mca");
    let bytes = fs::read(&file).unwrap();
    let mut region = RegionFile::open(&file, morecore_world::anvil::RegionPos::from_chunk(pos)).unwrap();
    assert!(region.read_chunk(pos).unwrap().is_some());
    drop(region);
    assert_eq!(fs::read_dir(&output).unwrap().count(), 1);
    let exists = launch(&output);
    assert!(!exists.status.success() && exists.stdout.is_empty());
    assert_eq!(fs::read(&file).unwrap(), bytes);
    fs::write(&inputs[8], b"not terrain").unwrap();
    let invalid = root.join("invalid");
    let refused = launch(&invalid);
    assert!(!refused.status.success() && refused.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("NoncanonicalTerrain"));
    assert!(!invalid.exists());
}

#[test]
fn selected_nether_batch_cli_matches_single_previews_without_world_io() {
    use morecore_server::offline_nether_batch::read_selected_nether_diagnostic;
    use morecore_types::ChunkPos;

    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-selected-batch-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();
    let launch = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(args)
            .output()
            .unwrap()
    };
    let report = launch(&[
        "nether-preview",
        "--selected-batch-tsv",
        "0",
        "0",
        "-16",
        "-1",
        "-16",
    ]);
    assert!(
        report.status.success() && report.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    let report = String::from_utf8(report.stdout).unwrap();
    let mut rows = report.lines();
    for expected in [
        "schema\tmorecore.nether-selected-batch.v1",
        "stage\tselected_stages_lit_offline",
        "seed\t0",
        "centers\t2",
    ] {
        assert_eq!(rows.next(), Some(expected));
    }
    let columns = rows.next().unwrap();
    assert!(
        columns
            .starts_with("columns\trow\tchunk_x\tchunk_z\tmagma_blocks\tnether_gold_ore\tnether_quartz_ore")
    );
    assert!(columns.ends_with("\tlight_15"));
    for (x, x_str) in [(0, "0"), (-1, "-1")] {
        let mut row = rows.next().unwrap().split('\t');
        assert_eq!(row.next(), Some("center"));
        assert_eq!(row.next(), Some(x_str));
        assert_eq!(row.next(), Some("-16"));
        let one = launch(&["nether-preview-nbt", "--selected-stages-lit", "0", x_str, "-16"]);
        assert!(one.status.success() && one.stderr.is_empty());
        let one = read_selected_nether_diagnostic(&one.stdout, 0, ChunkPos::new(x, -16)).unwrap();
        for block in ["magma_block", "nether_gold_ore", "nether_quartz_ore"] {
            let count = (0..128)
                .flat_map(|y| (0..16).flat_map(move |z| (0..16).map(move |x| (x, y, z))))
                .filter(|&(x, y, z)| one.terrain.block(x, y, z).block().name == block)
                .count();
            assert_eq!(row.next().unwrap().parse::<usize>().unwrap(), count);
        }
        let mut levels = [0usize; 16];
        for packed in one.recorded_block_light {
            levels[(packed & 15) as usize] += 1;
            levels[(packed >> 4) as usize] += 1;
        }
        assert!(levels.iter().skip(1).any(|&count| count > 0));
        assert_eq!(
            row.map(|cell| cell.parse::<usize>().unwrap()).collect::<Vec<_>>(),
            levels
        );
    }
    assert!(rows.next().is_none());

    for args in [
        &["0"][..],
        &["0", "-1", "-16", "0"],
        &["0", "-1", "-16", "-1", "-16"],
        &["0", "-1", "-16", "1874998", "-16"],
        &["0", "-1", "-16", "0", "-16", "1", "-16", "2", "-16", "3", "-16"],
    ] {
        let mut command = vec!["nether-preview", "--selected-batch-tsv"];
        command.extend_from_slice(args);
        let invalid = launch(&command);
        assert!(!invalid.status.success() && invalid.stdout.is_empty());
    }
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}
