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
    let rejected = launch(&["--carved-lit", "0", "1874998", "0"]);
    assert!(!rejected.status.success());
    assert!(rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Carved and lit preview unavailable"));
    assert!(fs::read_dir(&scratch.0).unwrap().next().is_none());
}
