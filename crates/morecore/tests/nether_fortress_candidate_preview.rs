use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct EmptyWorkdir(PathBuf);

impl Drop for EmptyWorkdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn candidate_fortress_cli_matches_native_fixture_and_leaves_cwd_empty() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-candidate-preview-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--candidate-overlay"])
            .args(args)
            .output()
            .unwrap()
    };
    let fixture = include_str!("../../../tools/datagen/nether-fortress-candidate-overlay-1.21.11.txt");
    assert_eq!(fixture.lines().count(), 15);
    for line in fixture.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let args = [f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"];
        let actual = invoke(&args);
        if f[7] == "refused" {
            assert!(!actual.status.success());
            assert!(actual.stdout.is_empty());
            assert!(String::from_utf8_lossy(&actual.stderr).contains("no complete supported clip"));
            continue;
        }
        assert!(
            actual.status.success(),
            "{}",
            String::from_utf8_lossy(&actual.stderr)
        );
        assert!(actual.stderr.is_empty());
        let repeat = invoke(&args);
        assert!(repeat.status.success() && repeat.stderr.is_empty());
        assert_eq!(actual.stdout, repeat.stdout, "{line}");
        let mut lines = std::str::from_utf8(&actual.stdout).unwrap().lines();
        assert_eq!(
            lines.next(),
            Some("scope\tcandidate-geometry-and-synthetic-intents-only; admission-not-checked")
        );
        assert_eq!(lines.next().unwrap(), format!("seed\t{}", f[0]));
        assert_eq!(lines.next().unwrap(), format!("candidate\t{}\t{}", f[1], f[2]));
        assert_eq!(lines.next().unwrap(), format!("chunk\t{}\t{}", f[3], f[4]));
        assert_eq!(lines.next().unwrap(), format!("piece-count\t{}", f[5]));
        let mut selection = lines.next().unwrap().split('\t');
        assert_eq!(selection.next(), Some("selected-indices"));
        let selected = selection.map(|i| i.parse::<usize>().unwrap()).collect::<Vec<_>>();
        assert_eq!(selected.len(), f[6].parse::<usize>().unwrap());
        assert!(selected.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(lines.next().unwrap(), format!("event-count\t{}", f[8]));
        assert_eq!(
            lines.next(),
            Some("index\tx\ty\tz\tevent\tblock\tfence-nesw-bits")
        );
        let mut hash = 0xcbf29ce484222325_u64;
        let mut rows = 0;
        let mut marks = 0;
        for row in lines {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col.len(), 7);
            assert_eq!(col[0].parse::<usize>().unwrap(), rows);
            rows += 1;
            let kind = match (col[4], col[5], col[6]) {
                ("set-block", "minecraft:air", "-") => 0,
                ("set-block", "minecraft:nether_bricks", "-") => 1,
                ("set-block", "minecraft:nether_brick_fence", bits) => 16 + bits.parse::<i32>().unwrap(),
                ("mark-fence-shape", "-", "-") => {
                    marks += 1;
                    32
                }
                _ => panic!("{row}"),
            };
            for word in [
                col[1].parse::<i32>().unwrap(),
                col[2].parse().unwrap(),
                col[3].parse().unwrap(),
                kind,
            ] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(rows, f[8].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[9], 16).unwrap(), "{line}");
        assert_eq!(marks, f[10].parse::<usize>().unwrap(), "{line}");
    }
    for args in [
        "0 15 2 15 3 --synthetic-ground unknown",
        "0 15 2 500 500 --synthetic-ground 32",
        "0 15 2 1874999 3 --synthetic-ground 32",
        "0 15 2 15 3 --synthetic-ground 128",
        "0 -27 -10 15 3 --synthetic-ground 32",
        "0 0 0 15 3 --synthetic-ground 32",
        "0 15 2 15 3 --world 32",
        "0 15 2 15 3 32",
        "0 15 2 15 3 --synthetic-ground 32 extra",
    ] {
        let out = invoke(&args.split_whitespace().collect::<Vec<_>>());
        assert!(!out.status.success(), "{args}");
        assert!(out.stdout.is_empty(), "{args}");
    }
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn biome_checked_fortress_cli_matches_native_first_and_fallback_clips() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-biome-preview-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();
    let invoke = |mode: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", mode])
            .args(args)
            .output()
            .unwrap()
    };
    let mode = "--biome-checked-candidate-overlay";
    let first = include_str!("../../../tools/datagen/nether-fortress-candidate-overlay-1.21.11.txt");
    let fallback = include_str!("../../../tools/datagen/nether-fortress-fallback-overlay-1.21.11.txt");
    let mut matched = [0; 2];
    let mut stairs = [0; 2];
    let mut refused_clips = [0; 2];
    for (index, fixture) in [first, fallback].into_iter().enumerate() {
        for line in fixture.lines() {
            let f = line.split_whitespace().collect::<Vec<_>>();
            let args = [f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"];
            let actual = invoke(mode, &args);
            if f[7] == "refused" {
                if index == 1 && f[3..5] == ["-26", "-25"] {
                    // The original oracle excludes all thrones. This one
                    // now passes; its full native vector is checked below.
                    assert!(actual.status.success() && actual.stderr.is_empty(), "{line}");
                    continue;
                }
                assert!(!actual.status.success() && actual.stdout.is_empty(), "{line}");
                assert!(String::from_utf8_lossy(&actual.stderr).contains("no complete supported clip"));
                refused_clips[index] += 1;
                continue;
            }
            assert!(
                actual.status.success() && actual.stderr.is_empty(),
                "{line}: {}",
                String::from_utf8_lossy(&actual.stderr)
            );
            let text = std::str::from_utf8(&actual.stdout).unwrap();
            assert!(text.contains("default-nether-biome-checked; world-admission-not-checked"));
            if index == 0 {
                assert!(text.contains("biome-route\tfortress-first\n"));
                assert!(text.contains("fortress-biome\tminecraft:nether_wastes\n"));
                let unchecked = invoke("--candidate-overlay", &args);
                assert!(unchecked.status.success());
                assert_eq!(
                    text.lines()
                        .skip_while(|line| !line.starts_with("seed\t"))
                        .collect::<Vec<_>>(),
                    std::str::from_utf8(&unchecked.stdout)
                        .unwrap()
                        .lines()
                        .skip(1)
                        .collect::<Vec<_>>(),
                );
            } else {
                assert!(text.contains("biome-route\tfortress-after-bastion-biome-rejection\n"));
                assert!(text.contains("rejected-bastion-biome\tminecraft:basalt_deltas\n"));
                assert!(text.contains("fortress-biome\tminecraft:basalt_deltas\n"));
                let unchecked = invoke("--candidate-overlay", &args);
                assert!(!unchecked.status.success() && unchecked.stdout.is_empty());
            }
            assert!(text.contains(&format!("piece-count\t{}\n", f[5])));
            assert!(text.contains(&format!("event-count\t{}\n", f[8])));
            let rows = text
                .lines()
                .skip_while(|line| !line.starts_with("index\t"))
                .skip(1);
            let mut hash = 0xcbf29ce484222325_u64;
            let mut len = 0;
            let mut marks = 0;
            for row in rows {
                let col = row.split('\t').collect::<Vec<_>>();
                assert_eq!(col[0].parse::<usize>().unwrap(), len);
                len += 1;
                let kind = match (col[4], col[5], col[6]) {
                    ("set-block", "minecraft:air", "-") => 0,
                    ("set-block", "minecraft:nether_bricks", "-") => 1,
                    ("set-block", "minecraft:nether_brick_fence", bits) => 16 + bits.parse::<i32>().unwrap(),
                    ("mark-fence-shape", "-", "-") => {
                        marks += 1;
                        32
                    }
                    _ => panic!("{row}"),
                };
                for word in [
                    col[1].parse::<i32>().unwrap(),
                    col[2].parse().unwrap(),
                    col[3].parse().unwrap(),
                    kind,
                ] {
                    hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
                }
            }
            assert_eq!(len, f[8].parse::<usize>().unwrap(), "{line}");
            assert_eq!(hash, u64::from_str_radix(f[9], 16).unwrap(), "{line}");
            assert_eq!(marks, f[10].parse::<usize>().unwrap(), "{line}");
            matched[index] += 1;
            if f[7].parse::<i32>().unwrap() & 128 != 0 {
                stairs[index] += 1;
            }
        }
    }
    assert_eq!(matched, [14, 10]);
    assert_eq!(refused_clips, [1, 0]);
    assert_eq!(stairs, [8, 5]);
    for (args, reason) in [
        (
            "0 -27 -10 15 3 --synthetic-ground 32",
            "Bastion passed its biome gate",
        ),
        (
            "0 0 0 15 3 --synthetic-ground 32",
            "no resolved default Nether biome route",
        ),
        (
            "0 15 2 15 3 --synthetic-ground unknown",
            "unknown terrain; position=",
        ),
        ("0 15 2 15 3 --world 32", "--synthetic-ground"),
        (
            "0 15 2 1874999 3 --synthetic-ground 32",
            "outside diagnostic range",
        ),
        ("0 15 2 15 3 --synthetic-ground 32 extra", "--synthetic-ground"),
    ] {
        let out = invoke(mode, &args.split_whitespace().collect::<Vec<_>>());
        assert!(!out.status.success() && out.stdout.is_empty(), "{args}");
        assert!(String::from_utf8_lossy(&out.stderr).contains(reason), "{args}");
    }
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn generated_fortress_castle_stairs_match_native_winning_starts() {
    assert_generated_fortress_tiles(
        include_str!("../../../tools/datagen/nether-fortress-generated-castle-stairs-1.21.11.txt"),
        GeneratedTiles::Stairs,
    );
}

#[test]
fn generated_fortress_stalk_rooms_match_native_split_crops_and_fallback() {
    assert_generated_fortress_tiles(
        include_str!("../../../tools/datagen/nether-fortress-generated-stalk-1.21.11.txt"),
        GeneratedTiles::Stalk,
    );
}

#[test]
fn generated_fortress_balconies_match_native_split_facing_and_fallback() {
    assert_generated_fortress_tiles(
        include_str!("../../../tools/datagen/nether-fortress-generated-balcony-1.21.11.txt"),
        GeneratedTiles::Balcony,
    );
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum GeneratedTiles {
    Stairs,
    Stalk,
    Balcony,
}

fn assert_generated_fortress_tiles(vectors: &str, tiles: GeneratedTiles) {
    let crops = tiles == GeneratedTiles::Stalk;
    let balcony = tiles == GeneratedTiles::Balcony;
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-castle-stair-preview-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    assert_eq!(vectors.lines().count(), 6);
    let mut routes = [0; 2];
    let mut different_fallback_biome = false;
    let mut split_crop_rows = 0;
    let mut split_balconies: [Vec<(&str, &str, &str)>; 2] = [Vec::new(), Vec::new()];
    for line in vectors.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let output = Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--biome-checked-candidate-overlay"])
            .args([f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"])
            .output()
            .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::str::from_utf8(&output.stdout).unwrap();
        let fallback = f[5] == "1";
        routes[usize::from(fallback)] += 1;
        if fallback {
            assert!(text.contains("biome-route\tfortress-after-bastion-biome-rejection\n"));
            assert!(text.contains(&format!("rejected-bastion-biome\t{}\n", f[7])));
            different_fallback_biome |= f[6] != f[7];
        } else {
            assert!(text.contains("biome-route\tfortress-first\n"));
        }
        assert!(text.contains(&format!("fortress-biome\t{}\n", f[6])));
        assert!(text.contains(&format!("piece-count\t{}\n", f[8])));
        let indices = f[9].replace(',', "\t");
        assert!(text.contains(&format!("selected-indices\t{indices}\n")));
        assert!(text.contains(&format!("event-count\t{}\n", f[10])));
        let mut hash = 0xcbf29ce484222325_u64;
        let mut events = 0;
        let mut marks = 0;
        let mut stairs = 0;
        let mut soil = 0;
        let mut wart = 0;
        for row in text
            .lines()
            .skip_while(|line| !line.starts_with("index\t"))
            .skip(1)
        {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col[0].parse::<usize>().unwrap(), events);
            events += 1;
            let kind = match (col[4], col[5], col[6]) {
                ("set-block", "minecraft:air", "-") => 0,
                ("set-block", "minecraft:nether_bricks", "-") => 1,
                ("set-block", "minecraft:nether_brick_fence", bits) => 16 + bits.parse::<i32>().unwrap(),
                ("set-block", "minecraft:soul_sand", "-") => {
                    soil += 1;
                    44
                }
                ("set-block", "minecraft:nether_wart[age=0]", "-") => {
                    wart += 1;
                    45
                }
                ("mark-fence-shape", "-", "-") => {
                    marks += 1;
                    32
                }
                ("set-block", stair, "-") => {
                    let facing = stair
                        .strip_prefix("minecraft:nether_brick_stairs[facing=")
                        .and_then(|piece| {
                            piece.strip_suffix(",half=bottom,shape=straight,waterlogged=false]")
                        })
                        .unwrap_or_else(|| panic!("{row}"));
                    stairs += 1;
                    40 + match facing {
                        "north" => 0,
                        "east" => 1,
                        "south" => 2,
                        "west" => 3,
                        _ => panic!("{row}"),
                    }
                }
                _ => panic!("{row}"),
            };
            for word in [
                col[1].parse::<i32>().unwrap(),
                col[2].parse().unwrap(),
                col[3].parse().unwrap(),
                kind,
            ] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(events, f[10].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[11], 16).unwrap(), "{line}");
        assert_eq!(marks, f[12].parse::<usize>().unwrap(), "{line}");
        assert_eq!(stairs, f[13].parse::<usize>().unwrap(), "{line}");
        if crops {
            assert_eq!(soil, f[14].parse::<usize>().unwrap(), "{line}");
            assert_eq!(wart, f[15].parse::<usize>().unwrap(), "{line}");
            assert!(soil > 0 && wart > 0);
            assert!(!text.contains("growth") && !text.contains("fluid-tick"));
            if f[1..3] == ["-87", "-108"] {
                assert_eq!((soil, wart), (10, 10));
                split_crop_rows += 1;
            }
        } else if balcony {
            assert!(marks > 0);
            let indexed = f[14].split(',');
            for entry in indexed {
                let (index, facing) = entry.split_once(':').unwrap();
                assert!(f[9].split(',').any(|selected| selected == index));
                assert!(matches!(facing, "north" | "east" | "south" | "west"));
            }
            if f[1..3] == ["-60", "49"] || f[1..3] == ["-66", "0"] {
                split_balconies[usize::from(fallback)].push((f[3], f[4], f[14]));
            }
        } else {
            assert!(stairs > 0);
        }
    }
    assert_eq!(routes, [3, 3]);
    if crops {
        assert_eq!(split_crop_rows, 2);
    } else if balcony {
        for pair in split_balconies {
            assert_eq!(pair.len(), 2);
            let [(x0, z0, facing0), (x1, z1, facing1)] = pair[..] else {
                panic!()
            };
            let distance = x0.parse::<i32>().unwrap().abs_diff(x1.parse().unwrap())
                + z0.parse::<i32>().unwrap().abs_diff(z1.parse().unwrap());
            assert_eq!(distance, 1);
            assert_eq!(
                facing0
                    .split(',')
                    .filter(|entry| facing1.split(',').any(|other| other == *entry))
                    .count(),
                1,
                "exactly one balcony must retain insertion index and facing"
            );
        }
    } else {
        assert!(
            different_fallback_biome,
            "need a fallback whose Fortress biome differs from Bastion's"
        );
    }
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn actual_fortress_entrance_has_dry_clip_and_refuses_its_lava_center() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-dry-entrance-preview-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let vectors = include_str!("../../../tools/datagen/nether-fortress-generated-dry-entrance-1.21.11.txt");
    assert_eq!(vectors.lines().count(), 4);
    let mut matched = [[0; 2]; 2];
    for line in vectors.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let output = Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--biome-checked-candidate-overlay"])
            .args([f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"])
            .output()
            .unwrap();
        let fallback = usize::from(f[5] == "1");
        if f[10] == "lava" {
            assert!(!output.status.success() && output.stdout.is_empty(), "{line}");
            assert!(String::from_utf8_lossy(&output.stderr).contains("no complete supported clip"));
            assert_eq!(
                f[11].parse::<i32>().unwrap().div_euclid(16),
                f[3].parse().unwrap()
            );
            assert_eq!(
                f[13].parse::<i32>().unwrap().div_euclid(16),
                f[4].parse().unwrap()
            );
            matched[fallback][1] += 1;
            continue;
        }
        assert_eq!(f[10], "dry");
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::str::from_utf8(&output.stdout).unwrap();
        assert!(!text.contains("minecraft:lava") && !text.contains("fluid-tick"));
        if fallback == 1 {
            assert!(text.contains("biome-route\tfortress-after-bastion-biome-rejection\n"));
            assert!(text.contains(&format!("rejected-bastion-biome\t{}\n", f[7])));
        } else {
            assert!(text.contains("biome-route\tfortress-first\n"));
        }
        assert!(text.contains(&format!("fortress-biome\t{}\n", f[6])));
        assert!(text.contains(&format!("piece-count\t{}\n", f[8])));
        let indices = f[9].replace(',', "\t");
        assert!(text.contains(&format!("selected-indices\t{indices}\n")));
        assert!(text.contains(&format!("event-count\t{}\n", f[11])));
        let mut hash = 0xcbf29ce484222325_u64;
        let mut events = 0;
        let mut marks = 0;
        let mut stairs = 0;
        for row in text
            .lines()
            .skip_while(|line| !line.starts_with("index\t"))
            .skip(1)
        {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col[0].parse::<usize>().unwrap(), events);
            events += 1;
            let kind = match (col[4], col[5], col[6]) {
                ("set-block", "minecraft:air", "-") => 0,
                ("set-block", "minecraft:nether_bricks", "-") => 1,
                ("set-block", "minecraft:nether_brick_fence", bits) => 16 + bits.parse::<i32>().unwrap(),
                ("mark-fence-shape", "-", "-") => {
                    marks += 1;
                    32
                }
                ("set-block", stair, "-") => {
                    let facing = stair
                        .strip_prefix("minecraft:nether_brick_stairs[facing=")
                        .and_then(|piece| {
                            piece.strip_suffix(",half=bottom,shape=straight,waterlogged=false]")
                        })
                        .unwrap_or_else(|| panic!("{row}"));
                    stairs += 1;
                    40 + match facing {
                        "north" => 0,
                        "east" => 1,
                        "south" => 2,
                        "west" => 3,
                        _ => panic!("{row}"),
                    }
                }
                _ => panic!("{row}"),
            };
            for word in [
                col[1].parse::<i32>().unwrap(),
                col[2].parse().unwrap(),
                col[3].parse().unwrap(),
                kind,
            ] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(events, f[11].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[12], 16).unwrap(), "{line}");
        assert_eq!(marks, f[13].parse::<usize>().unwrap(), "{line}");
        assert_eq!(stairs, f[14].parse::<usize>().unwrap(), "{line}");
        matched[fallback][0] += 1;
    }
    assert_eq!(matched, [[1, 1], [1, 1]]);
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn actual_fortress_turns_clip_pending_chests_without_applying_loot() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-dry-fortress-turn-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let vectors = include_str!("../../../tools/datagen/nether-fortress-generated-dry-turn-1.21.11.txt");
    assert_eq!(vectors.lines().count(), 6);
    let mut matched = [[0; 3]; 2];
    let mut boundary: [Vec<(&str, i32, i32)>; 2] = [Vec::new(), Vec::new()];
    for line in vectors.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let output = Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--biome-checked-candidate-overlay"])
            .args([f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"])
            .output()
            .unwrap();
        let fallback = usize::from(f[5] == "1");
        let (x, z) = (f[3].parse::<i32>().unwrap(), f[4].parse::<i32>().unwrap());
        let identity = f[10].split(':').collect::<Vec<_>>();
        assert_eq!(identity.len(), 4);
        assert!(f[9].split(',').any(|i| i == identity[0]));
        if identity[3] == "1" {
            boundary[fallback].push((f[10], x, z));
        }
        if f[11] == "pending-in" {
            assert_eq!(identity[3], "1");
            assert!(!output.status.success() && output.stdout.is_empty(), "{line}");
            assert!(String::from_utf8_lossy(&output.stderr).contains("no complete supported clip"));
            assert_eq!(f[12].parse::<i32>().unwrap().div_euclid(16), x);
            assert_eq!(f[14].parse::<i32>().unwrap().div_euclid(16), z);
            matched[fallback][2] += 1;
            continue;
        }
        assert_eq!(f[11], "dry");
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::str::from_utf8(&output.stdout).unwrap();
        assert!(!text.contains("minecraft:chest") && !text.contains("loot") && !text.contains("fluid-tick"));
        if fallback == 1 {
            assert!(text.contains("biome-route\tfortress-after-bastion-biome-rejection\n"));
            assert!(text.contains(&format!("rejected-bastion-biome\t{}\n", f[7])));
        } else {
            assert!(text.contains("biome-route\tfortress-first\n"));
        }
        assert!(text.contains(&format!("fortress-biome\t{}\n", f[6])));
        assert!(text.contains(&format!("piece-count\t{}\n", f[8])));
        let indices = f[9].replace(',', "\t");
        assert!(text.contains(&format!("selected-indices\t{indices}\n")));
        assert!(text.contains(&format!("event-count\t{}\n", f[12])));
        let mut hash = 0xcbf29ce484222325_u64;
        let mut events = 0;
        let mut marks = 0;
        let mut stairs = 0;
        let mut soil = 0;
        let mut wart = 0;
        for row in text
            .lines()
            .skip_while(|line| !line.starts_with("index\t"))
            .skip(1)
        {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col[0].parse::<usize>().unwrap(), events);
            events += 1;
            let kind = match (col[4], col[5], col[6]) {
                ("set-block", "minecraft:air", "-") => 0,
                ("set-block", "minecraft:nether_bricks", "-") => 1,
                ("set-block", "minecraft:nether_brick_fence", bits) => 16 + bits.parse::<i32>().unwrap(),
                ("mark-fence-shape", "-", "-") => {
                    marks += 1;
                    32
                }
                ("set-block", "minecraft:soul_sand", "-") => {
                    soil += 1;
                    44
                }
                ("set-block", "minecraft:nether_wart[age=0]", "-") => {
                    wart += 1;
                    45
                }
                ("set-block", stair, "-") => {
                    let facing = stair
                        .strip_prefix("minecraft:nether_brick_stairs[facing=")
                        .and_then(|piece| {
                            piece.strip_suffix(",half=bottom,shape=straight,waterlogged=false]")
                        })
                        .unwrap_or_else(|| panic!("{row}"));
                    stairs += 1;
                    40 + match facing {
                        "north" => 0,
                        "east" => 1,
                        "south" => 2,
                        "west" => 3,
                        _ => panic!("{row}"),
                    }
                }
                _ => panic!("{row}"),
            };
            for word in [
                col[1].parse::<i32>().unwrap(),
                col[2].parse().unwrap(),
                col[3].parse().unwrap(),
                kind,
            ] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(events, f[12].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[13], 16).unwrap(), "{line}");
        assert_eq!(
            [marks, stairs, soil, wart],
            [14, 15, 16, 17].map(|i| f[i].parse::<usize>().unwrap()),
            "{line}"
        );
        matched[fallback][identity[3].parse::<usize>().unwrap()] += 1;
    }
    assert_eq!(matched, [[1, 1, 1], [1, 1, 1]]);
    for pair in boundary {
        let [(t0, x0, z0), (t1, x1, z1)] = pair[..] else {
            panic!("expected paired clips")
        };
        assert_eq!(t0, t1);
        assert_eq!(x0.abs_diff(x1) + z0.abs_diff(z1), 1);
    }
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn actual_fortress_typed_fence_shapes_match_native_and_do_not_apply_updates() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-typed-fence-shapes-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--biome-checked-fence-shapes"])
            .args(args)
            .output()
            .unwrap()
    };
    let vectors = include_str!("../../../tools/datagen/nether-fortress-generated-typed-shape-1.21.11.txt");
    assert_eq!(vectors.lines().count(), 6);
    let mut matched = [0; 2];
    for line in vectors.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let output = invoke(&[f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"]);
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::str::from_utf8(&output.stdout).unwrap();
        assert!(text.contains("synthetic-dry-fence-shape-changes-only"));
        assert!(!text.contains("set-block") && !text.contains("tick"));
        let fallback = usize::from(f[5] == "1");
        if fallback == 1 {
            assert!(text.contains("biome-route\tfortress-after-bastion-biome-rejection\n"));
            assert!(text.contains(&format!("rejected-bastion-biome\t{}\n", f[7])));
        } else {
            assert!(text.contains("biome-route\tfortress-first\n"));
        }
        assert!(text.contains(&format!("fortress-biome\t{}\n", f[6])));
        assert!(text.contains(&format!("piece-count\t{}\n", f[8])));
        let indices = f[9].replace(',', "\t");
        assert!(text.contains(&format!("selected-indices\t{indices}\n")));
        assert!(text.contains(&format!("shape-change-count\t{}\n", f[10])));
        let mut hash = 0xcbf29ce484222325_u64;
        let mut changes = 0;
        for row in text
            .lines()
            .skip_while(|line| !line.starts_with("index\t"))
            .skip(1)
        {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col.len(), 6);
            assert_eq!(col[0].parse::<usize>().unwrap(), changes);
            changes += 1;
            let words = [1, 2, 3, 4, 5].map(|i| col[i].parse::<i32>().unwrap());
            assert_ne!(words[3], words[4]);
            assert!((0..16).contains(&words[3]) && (0..16).contains(&words[4]));
            for word in words {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(changes, f[10].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[11], 16).unwrap(), "{line}");
        assert!(
            f[13].parse::<usize>().unwrap() > 0,
            "native must read adjacent stairs"
        );
        assert!(
            f[15].parse::<usize>().unwrap() > 0,
            "native must read beyond clip"
        );
        assert!(
            f[17].parse::<usize>().unwrap() > 0,
            "native scratch must contain wart"
        );
        matched[fallback] += 1;
    }
    assert_eq!(matched, [3, 3]);
    for (input, message) in [
        (
            "915884948 -87 -108 -86 -113 --synthetic-ground unknown",
            "known synthetic ground",
        ),
        (
            "915884948 -87 -108 -85 -114 --synthetic-ground 32",
            "no complete supported clip",
        ),
        (
            "0 -106 -102 -107 -97 --synthetic-ground 32",
            "no complete supported clip",
        ),
        ("0 -27 -10 15 3 --synthetic-ground 32", "Bastion passed"),
    ] {
        let output = invoke(&input.split_whitespace().collect::<Vec<_>>());
        assert!(!output.status.success() && output.stdout.is_empty(), "{input}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{input}"
        );
    }
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn actual_fortress_dry_throne_replaces_old_refusal_but_spawner_clip_refuses() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(std::env::temp_dir().join(format!(
        "morecore-dry-throne-preview-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let vectors = include_str!("../../../tools/datagen/nether-fortress-generated-dry-throne-1.21.11.txt");
    assert_eq!(vectors.lines().count(), 2);
    let mut matched = [0; 2];
    for line in vectors.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let output = Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--biome-checked-candidate-overlay"])
            .args([f[0], f[1], f[2], f[3], f[4], "--synthetic-ground", "32"])
            .output()
            .unwrap();
        assert_eq!(f[5], "1");
        assert_eq!(f[10], "11:east");
        if f[11] == "spawner" {
            assert!(!output.status.success() && output.stdout.is_empty(), "{line}");
            assert!(String::from_utf8_lossy(&output.stderr).contains("no complete supported clip"));
            assert_eq!(
                f[12].parse::<i32>().unwrap().div_euclid(16),
                f[3].parse().unwrap()
            );
            assert_eq!(
                f[14].parse::<i32>().unwrap().div_euclid(16),
                f[4].parse().unwrap()
            );
            matched[1] += 1;
            continue;
        }
        assert_eq!(f[11], "dry");
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{line}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = std::str::from_utf8(&output.stdout).unwrap();
        assert!(text.contains("biome-route\tfortress-after-bastion-biome-rejection\n"));
        assert!(!text.contains("minecraft:spawner") && !text.contains("tick"));
        let selected = f[9].replace(',', "\t");
        assert!(text.contains(&format!("selected-indices\t{selected}\n")));
        assert!(text.contains(&format!("event-count\t{}\n", f[12])));
        let mut hash = 0xcbf29ce484222325_u64;
        let mut events = 0;
        let mut marks = 0;
        for row in text
            .lines()
            .skip_while(|line| !line.starts_with("index\t"))
            .skip(1)
        {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col[0].parse::<usize>().unwrap(), events);
            events += 1;
            let kind = match (col[4], col[5], col[6]) {
                ("set-block", "minecraft:air", "-") => 0,
                ("set-block", "minecraft:nether_bricks", "-") => 1,
                ("set-block", "minecraft:nether_brick_fence", bits) => 16 + bits.parse::<i32>().unwrap(),
                ("mark-fence-shape", "-", "-") => {
                    marks += 1;
                    32
                }
                _ => panic!("{row}"),
            };
            for word in [
                col[1].parse::<i32>().unwrap(),
                col[2].parse().unwrap(),
                col[3].parse().unwrap(),
                kind,
            ] {
                hash = (hash ^ u64::from(word as u32)).wrapping_mul(0x100000001b3);
            }
        }
        assert_eq!(events, f[12].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[13], 16).unwrap(), "{line}");
        assert_eq!(marks, f[14].parse::<usize>().unwrap(), "{line}");
        matched[0] += 1;
    }
    assert_eq!(matched, [1, 1]);
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}

#[test]
fn checked_fortress_overlay_reports_in_clip_effect_even_with_unknown_ground() {
    for (coords, reason) in [
        (
            ["915884948", "-87", "-108", "-85", "-114"],
            "effect=pending-chest; piece-index=79; position=-1360,60,-1818",
        ),
        (
            ["0", "-106", "-102", "-107", "-97"],
            "effect=entrance-lava; piece-index=23; position=-1701,53,-1545",
        ),
        (
            ["915884948", "-25", "-26", "-25", "-25"],
            "effect=throne-spawner; piece-index=11; position=-399,65,-392",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_morecore"))
            .args(["nether-fortress-plan", "--biome-checked-candidate-overlay"])
            .args(coords)
            .args(["--synthetic-ground", "unknown"])
            .output()
            .unwrap();
        assert!(!output.status.success() && output.stdout.is_empty());
        assert_eq!(
            std::str::from_utf8(&output.stderr).unwrap().trim_end(),
            format!(
                "World operation failed: Fortress candidate overlay refused: no complete supported clip; {reason}"
            )
        );
    }
}
