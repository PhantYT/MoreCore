use std::{fs, path::PathBuf, process::Command, time::SystemTime};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn unknown_cli_commands_do_not_bootstrap_server_files() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "morecore-startup-dispatch-{}-{nonce}",
        std::process::id()
    )));
    fs::create_dir(&scratch.0).unwrap();
    let launch = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_morecore"))
            .current_dir(&scratch.0)
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["world-inpsect", "."][..],
        &["--invalid-flag"],
        &["--nogui", "world-inspect"],
    ] {
        let output = launch(args);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("Unknown MoreCore command or argument"));
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);
    }
    // Ordinary panel launch arguments still reach initial setup. EULA is
    // absent, so the control never opens a listener or world.
    let setup = launch(&["--nogui"]);
    assert!(!setup.status.success());
    for name in ["server.properties", "morecore.toml", "eula.txt"] {
        assert!(scratch.0.join(name).is_file(), "{name}");
    }
}
