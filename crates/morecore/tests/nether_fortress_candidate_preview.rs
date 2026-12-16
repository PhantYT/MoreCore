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
    assert_eq!(fixture.lines().count(), 7);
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
