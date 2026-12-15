use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn natural_nether_fire_preview_matches_native_java_and_never_writes() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch =
        Scratch(std::env::temp_dir().join(format!("morecore-natural-fire-{}-{nonce}", std::process::id())));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |x: &str| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-preview", "--fire-tsv", "0", x, "-16"])
            .output()
            .unwrap()
    };
    let expected = include_str!("../../../tools/datagen/worldgen-nether-natural-fire-1.21.11.txt");
    for _ in 0..2 {
        let success = launch("0");
        assert!(
            success.status.success(),
            "{}",
            String::from_utf8_lossy(&success.stderr)
        );
        assert!(success.stderr.is_empty());
        assert_eq!(success.stdout, expected.as_bytes());
    }
    let rejected = launch("1874998");
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Fire preview unavailable"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}

#[test]
fn natural_nether_soul_fire_preview_matches_native_java_and_never_writes() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "morecore-natural-soul-fire-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |x: &str| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(["nether-preview", "--soul-fire-tsv", "-1", x, "18"])
            .output()
            .unwrap()
    };
    let expected = include_str!("../../../tools/datagen/worldgen-nether-natural-soul-fire-1.21.11.txt");
    for _ in 0..2 {
        let success = launch("31");
        assert!(
            success.status.success(),
            "{}",
            String::from_utf8_lossy(&success.stderr)
        );
        assert!(success.stderr.is_empty());
        assert_eq!(success.stdout, expected.as_bytes());
    }
    let rejected = launch("1874998");
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Fire preview unavailable"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}
