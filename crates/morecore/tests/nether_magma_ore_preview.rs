use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn natural_magma_ore_preview_cli_matches_native_java_and_never_writes() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "morecore-natural-magma-ore-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |x: &str| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-preview", "--magma-ore-tsv", "0", x, "-16"])
            .output()
            .unwrap()
    };
    let native = include_str!("../../../tools/datagen/worldgen-nether-natural-magma-ore-1.21.11.txt");
    let mut expected = String::from("schema\tmorecore.nether-magma-ore-preview.v1\n");
    for line in native.lines() {
        expected.push_str(&line.replace(' ', "\t"));
        expected.push('\n');
    }
    assert!(expected.contains("end\t4\t38\t77e2ac85246fab5c\n"));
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
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Magma ore preview unavailable"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}
