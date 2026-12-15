use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn natural_closed_spring_preview_cli_matches_native_java_and_never_writes() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "morecore-natural-closed-spring-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |x: &str| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-preview", "--closed-spring-tsv", "0", x, "-16"])
            .output()
            .unwrap()
    };
    let native = include_str!("../../../tools/datagen/worldgen-nether-natural-closed-spring-1.21.11.txt");
    let mut expected = String::from("schema\tmorecore.nether-closed-spring-preview.v1\n");
    for line in native.lines() {
        expected.push_str(&line.replace(' ', "\t"));
        if line.starts_with("tick ") {
            expected.push_str("\t0");
        }
        expected.push('\n');
    }
    assert!(expected.contains("end\t16\t8\t6\t7470ae6de45d70da\n"));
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
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Closed spring preview unavailable"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}
