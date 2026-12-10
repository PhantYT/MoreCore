//! Optional end-to-end CLI check. Build the binary and run from the workspace:
//! `MC_CHEST_RECOVER_BINARY=/absolute/path/to/morecore cargo test -p morecore-server chest_recover_cli -- --ignored`

use std::{
    io::Write,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use super::*;

struct Process {
    child: Child,
    log: PathBuf,
}

impl Process {
    fn new(binary: &Path, root: &Path, label: &str, configure: impl FnOnce(&mut Command)) -> Self {
        let log = root.join(format!("{label}.log"));
        let output = fs::File::create(&log).unwrap();
        let mut command = Command::new(binary);
        command
            .current_dir(root)
            .env("RUST_LOG", "info")
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::from(output.try_clone().unwrap()))
            .stderr(Stdio::from(output));
        configure(&mut command);
        Self {
            child: command.spawn().unwrap(),
            log,
        }
    }

    fn output(&self) -> String {
        fs::read_to_string(&self.log).unwrap()
    }

    fn status(&mut self) -> ExitStatus {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < until, "fixture did not exit: {}", self.output());
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn ready(&mut self) {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let log = self.output();
            if log.contains("Done (") && log.contains("Starting Minecraft server on 127.0.0.1:") {
                return;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "fixture exited during startup: {log}"
            );
            assert!(Instant::now() < until, "fixture did not start: {log}");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn stop(mut self) {
        self.child.stdin.take().unwrap().write_all(b"stop\n").unwrap();
        assert!(
            self.status().success(),
            "fixture failed to stop: {}",
            self.output()
        );
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn recover(
    binary: &Path,
    root: &Path,
    label: &str,
    world: &Path,
    dimension: &str,
    apply: bool,
) -> (ExitStatus, String) {
    let mut cli = Process::new(binary, root, label, |cmd| {
        cmd.arg("chest-recover")
            .arg("--world")
            .arg(world)
            .args(["--dimension", dimension]);
        if apply {
            cmd.arg("--apply");
        }
    });
    let status = cli.status();
    (status, cli.output())
}

fn assert_refusal(result: (ExitStatus, String)) {
    assert_eq!(
        result.0.code(),
        Some(1),
        "expected operational refusal: {}",
        result.1
    );
    assert!(!result.1.contains("Chest transfer recovery completed."));
}

fn active_world(raw: &Path, name: &str, binary: &Path) -> (PathBuf, Process) {
    let root = raw.join(name);
    fs::create_dir(&root).unwrap();
    fs::write(root.join("eula.txt"), b"eula=true\n").unwrap();
    fs::write(
        root.join("server.properties"),
        b"online-mode=false\nserver-ip=127.0.0.1\nserver-port=0\nview-distance=2\n",
    )
    .unwrap();
    fs::write(root.join("morecore.toml"), b"[world]\npersistent = true\n").unwrap();
    let mut server = Process::new(binary, &root, "initialize", |_| {});
    server.ready();
    (root, server)
}

#[test]
#[ignore = "requires an explicitly supplied built MoreCore CLI; uses temporary worlds and loopback"]
fn chest_recover_cli() {
    let configured = std::env::var_os("MC_CHEST_RECOVER_BINARY").expect("set MC_CHEST_RECOVER_BINARY");
    let binary = PathBuf::from(configured).canonicalize().unwrap();
    assert!(binary.is_file());

    let sandbox = Directory::new();
    let (root, server) = active_world(&sandbox.0, "partial-world", &binary);
    let managed = root.join("morecore-world");
    // Active lock must refuse even with no marker; the command may not inspect a live world.
    assert_refusal(recover(
        &binary,
        &root,
        "active-lock",
        &managed,
        "overworld",
        true,
    ));
    server.stop();

    let lock = managed.join(".morecore-session.lock");
    assert!(!lock.exists(), "managed lease should have been released");
    let foreign = b"not a MoreCore lease";
    fs::write(&lock, foreign).unwrap();
    assert_refusal(recover(
        &binary,
        &root,
        "foreign-lock",
        &managed,
        "overworld",
        true,
    ));
    assert_eq!(fs::read(&lock).unwrap(), foreign);
    // Only the artificial test lock we created above is removed.
    fs::remove_file(lock).unwrap();

    let fixture = Fixture::new();
    let mut partial = fixture.world();
    partial
        .replace_retained_chest_image(
            POS,
            -64,
            384,
            fixture.biome,
            fixture.record.chunk_before,
            fixture.record.chunk_nbt(),
        )
        .unwrap();
    drop(partial);
    let region = Path::new("region/r.0.0.mca");
    let player = PathBuf::from("playerdata").join(format!("{}.dat", crate::profile::uuid_string(UUID)));
    for path in [region, player.as_path()] {
        fs::create_dir_all(managed.join(path).parent().unwrap()).unwrap();
        fs::copy(fixture.root().join(path), managed.join(path)).unwrap();
    }
    let marker = fixture.record.encode().unwrap();
    prepare_pending(&managed, &marker).unwrap();
    let before_region = fs::read(managed.join(region)).unwrap();
    let before_player = fs::read(managed.join(&player)).unwrap();
    let unchanged = || {
        assert_eq!(fs::read(managed.join(region)).unwrap(), before_region);
        assert_eq!(fs::read(managed.join(&player)).unwrap(), before_player);
        assert_eq!(
            read_pending(&managed).unwrap().as_deref(),
            Some(marker.as_slice())
        );
    };

    let mut refused_start = Process::new(&binary, &root, "pending-startup", |_| {});
    assert_eq!(
        refused_start.status().code(),
        Some(1),
        "{}",
        refused_start.output()
    );
    let refused = refused_start.output();
    assert!(
        refused.contains("unresolved chest transfer journal") && refused.contains("startup refused"),
        "{refused}"
    );
    assert!(
        !refused.contains("Starting Minecraft server on") && !refused.contains("Done ("),
        "{refused}"
    );
    unchanged();

    let (status, one) = recover(&binary, &root, "inspect", &managed, "overworld", false);
    assert!(status.success(), "{one}");
    assert!(
        one.contains("Pending chest transfer:") && one.contains("1 0 1"),
        "{one}"
    );
    assert!(!one.contains("Chest transfer recovery completed."), "{one}");
    unchanged();
    assert_refusal(recover(
        &binary,
        &root,
        "wrong-dimension",
        &managed,
        "nether",
        true,
    ));
    unchanged();

    let (status, result) = recover(&binary, &root, "apply", &managed, "overworld", true);
    assert!(status.success(), "{result}");
    assert!(result.contains("Chest transfer recovery completed."), "{result}");
    assert_eq!(
        fs::read(managed.join(region)).unwrap(),
        before_region,
        "already applied Anvil record was unexpectedly rewritten"
    );
    assert_eq!(
        read_persisted_inventory_image(&managed.join("playerdata"), UUID).unwrap(),
        fixture.record.player_nbt()
    );
    assert!(read_pending(&managed).unwrap().is_none());
    let (status, result) = recover(&binary, &root, "already-clear", &managed, "overworld", true);
    assert!(
        status.success() && result.contains("No pending chest transfer."),
        "{result}"
    );
    let mut server = Process::new(&binary, &root, "recovered-startup", |_| {});
    server.ready();
    server.stop();

    let malformed = b"no valid journal record";
    prepare_pending(&managed, malformed).unwrap();
    let recovered_player = fs::read(managed.join(&player)).unwrap();
    assert_refusal(recover(
        &binary,
        &root,
        "malformed-inspect",
        &managed,
        "overworld",
        false,
    ));
    assert_refusal(recover(
        &binary,
        &root,
        "malformed-apply",
        &managed,
        "overworld",
        true,
    ));
    assert_eq!(
        read_pending(&managed).unwrap().as_deref(),
        Some(malformed.as_slice())
    );
    assert_eq!(fs::read(managed.join(region)).unwrap(), before_region);
    assert_eq!(fs::read(managed.join(&player)).unwrap(), recovered_player);
}
