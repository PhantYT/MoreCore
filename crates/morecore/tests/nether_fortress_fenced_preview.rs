use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct EmptyWorkdir(PathBuf);

impl Drop for EmptyWorkdir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn fenced_fortress_cli_matches_native_fixture_and_leaves_cwd_empty() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = EmptyWorkdir(
        std::env::temp_dir().join(format!("morecore-fenced-preview-{}-{nonce}", std::process::id())),
    );
    fs::create_dir(&scratch.0).unwrap();

    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-fortress-plan", "--synthetic-fenced-overlay"])
            .args(args)
            .output()
            .unwrap()
    };
    let fixture = include_str!("../../../tools/datagen/nether-fortress-fenced-overlay-1.21.11.txt");
    assert_eq!(fixture.lines().count(), 16);
    for line in fixture.lines() {
        let f = line.split_whitespace().collect::<Vec<_>>();
        let order = if f[1] == "0" { "forward" } else { "reverse" };
        if f[2] == "unknown" {
            let refused = invoke(&[f[0], order, "unknown"]);
            assert!(!refused.status.success());
            assert!(refused.stdout.is_empty());
            assert!(String::from_utf8_lossy(&refused.stderr).contains("no complete plan"));
            continue;
        }
        let args = [f[0], order, "32"];
        let actual = invoke(&args);
        assert!(
            actual.status.success(),
            "{}",
            String::from_utf8_lossy(&actual.stderr)
        );
        assert!(actual.stderr.is_empty());
        let repeat = invoke(&args);
        assert!(repeat.status.success() && repeat.stderr.is_empty());
        assert_eq!(repeat.stdout, actual.stdout, "{line}");

        let text = std::str::from_utf8(&actual.stdout).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("scope\tsynthetic-intents-only"));
        assert_eq!(lines.next(), Some("chunk\t0\t0"));
        assert_eq!(lines.next().unwrap(), format!("event-count\t{}", f[2]));
        assert_eq!(
            lines.next(),
            Some("index\tx\ty\tz\tevent\tblock\tfence-nesw-bits")
        );
        let mut hash = 0xcbf29ce484222325_u64;
        let mut rows = 0;
        let mut marks = 0;
        for row in lines {
            let col = row.split('\t').collect::<Vec<_>>();
            assert_eq!(col.len(), 7, "{row}");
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
        assert_eq!(rows, f[2].parse::<usize>().unwrap(), "{line}");
        assert_eq!(hash, u64::from_str_radix(f[3], 16).unwrap(), "{line}");
        assert_eq!(marks, f[4].parse::<usize>().unwrap(), "{line}");
    }
    for args in [
        vec![],
        vec!["north", "reverse", "999"],
        vec!["north", "reverse", "32", "extra"],
    ] {
        let refused = invoke(&args);
        assert!(!refused.status.success());
        assert!(refused.stdout.is_empty());
    }
    assert!(scratch.0.read_dir().unwrap().next().is_none());
}
