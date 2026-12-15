use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn natural_quartz_ore_preview_cli_matches_native_java_and_never_writes() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "morecore-natural-quartz-ore-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |x: &str| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-preview", "--quartz-ore-tsv", "0", x, "-16"])
            .output()
            .unwrap()
    };
    let native = include_str!("../../../tools/datagen/worldgen-nether-natural-quartz-ore-1.21.11.txt");
    let mut expected = String::from("schema\tmorecore.nether-quartz-ore-preview.v1\n");
    for line in native.lines() {
        expected.push_str(&line.replace(' ', "\t"));
        expected.push('\n');
    }
    assert!(expected.contains("end\t139\t6918ffd12510399e\n"));
    assert!(expected.contains("end\t44\tc7a1ac070c1ab8be\n"));
    for _ in 0..2 {
        let output = launch("0");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout, expected.as_bytes());
    }
    let rejected = launch("1874998");
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Quartz ore preview unavailable"));
    let invalid = launch("1874999");
    assert!(!invalid.status.success() && invalid.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("outside the diagnostic world bounds"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}
