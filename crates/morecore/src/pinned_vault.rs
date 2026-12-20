//! Local-only pinned Vault worker. The game loop never waits for Java IPC.
use morecore_server::game::{GameEvent, commands::Source};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const START: Duration = Duration::from_secs(12);
const EXCHANGE: Duration = Duration::from_secs(2);
const FRAME: u64 = 1080;

macro_rules! embedded {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../../../tools/plugin-preflight/", $name)),
        )
    };
}

const SOURCES: &[(&str, &str)] = &[
    embedded!("PaperLifecycleCapability.java"),
    embedded!("BukkitServicesHost.java"),
    embedded!("BukkitCommandsHost.java"),
    embedded!("PaperOwnedTickScheduler.java"),
    embedded!("PaperOwnedPluginManager.java"),
    embedded!("PaperPinnedVaultLoader.java"),
    embedded!("PaperPinnedVaultProbe.java"),
    embedded!("test-paper-owned-bootstrap.py"),
    embedded!("test-vault-disabled-profile.py"),
    embedded!("test-paper-pinned-vault.py"),
];

#[derive(Debug)]
enum VaultRequest {
    Info(Source, u16),
    #[cfg(all(test, target_os = "linux"))]
    FixtureSelfPermission {
        allowed: bool,
        response: crossbeam_channel::Sender<Option<bool>>,
    },
}

pub(crate) struct PinnedVault {
    queue: crossbeam_channel::Sender<VaultRequest>,
    stop: crossbeam_channel::Sender<()>,
    thread: Option<JoinHandle<Result<(), String>>>,
    active: Arc<AtomicBool>,
}

struct ChildWorker {
    dir: PathBuf,
    child: Option<Child>,
    input: Option<ChildStdin>,
    frames: std::sync::mpsc::Receiver<Vec<u8>>,
}

impl ChildWorker {
    fn start(
        artifacts: &Path,
        active: Arc<AtomicBool>,
        lost: crossbeam_channel::Sender<()>,
    ) -> Result<Self, String> {
        if !cfg!(target_os = "linux") || !artifacts.is_absolute() || !artifacts.is_dir() {
            return Err("Pinned Vault requires Linux and an absolute artifact directory".into());
        }
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let dir =
            Path::new("/dev/shm").join(format!("morecore-pinned-vault-{}-{suffix}", std::process::id()));
        let builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        let builder = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            builder
        };
        builder
            .create(&dir)
            .map_err(|e| format!("Vault source scratch: {e}"))?;
        let (sender, frames) = std::sync::mpsc::sync_channel(1);
        let mut worker = Self {
            dir,
            child: None,
            input: None,
            frames,
        };
        for (name, source) in SOURCES {
            std::fs::write(worker.dir.join(name), source).map_err(|e| e.to_string())?;
        }
        let mut launcher = Command::new("/usr/bin/python3");
        configure_tree(&mut launcher);
        let child = launcher
            .env_clear()
            .current_dir(&worker.dir)
            .arg("-I")
            .arg(worker.dir.join("test-paper-pinned-vault.py"))
            .arg("--worker-root")
            .arg(worker.dir.join("root"))
            .arg(std::process::id().to_string())
            .args([
                artifacts.join("Vault.jar"),
                artifacts.join("paper.jar"),
                artifacts.join("lib"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start pinned Vault launcher: {e}"))?;
        worker.child = Some(child);
        let child = worker.child.as_mut().expect("started child");
        worker.input = child.stdin.take();
        let stdout = child.stdout.take().ok_or("missing pinned Vault pipe")?;
        thread::Builder::new()
            .name("morecore-vault-pipe".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = Vec::new();
                    if reader
                        .by_ref()
                        .take(FRAME + 1)
                        .read_until(b'\n', &mut line)
                        .is_err()
                        || line.last() != Some(&b'\n')
                        || line.len() as u64 > FRAME
                        || sender.try_send(line).is_err()
                    {
                        break;
                    }
                }
                active.store(false, Ordering::Release);
                let _ = lost.try_send(());
            })
            .map_err(|e| e.to_string())?;
        for (request, response) in [
            ("HELLO J0-1", "OK READY"),
            ("LOAD", "OK LOAD"),
            ("ENABLE", "OK ENABLE"),
            ("REGISTERED", "OK REGISTERED vault-info"),
            ("COMMAND vault-info GUEST", "OK DENIED"),
        ] {
            worker.expect(request, response, START)?;
        }
        Ok(worker)
    }

    fn exchange(&mut self, request: &str, deadline: Duration) -> Result<String, String> {
        writeln!(self.input.as_mut().ok_or("missing Vault input")?, "{request}")
            .map_err(|e| e.to_string())?;
        let frame = self
            .frames
            .recv_timeout(deadline)
            .map_err(|_| format!("Vault IPC failed at {request}"))?;
        let reply = std::str::from_utf8(&frame[..frame.len() - 1]).map_err(|_| "invalid Vault frame")?;
        Ok(reply.to_owned())
    }

    fn expect(&mut self, request: &str, expected: &str, deadline: Duration) -> Result<(), String> {
        if self.exchange(request, deadline)? != expected {
            return Err(format!("Vault did not acknowledge {request}"));
        }
        Ok(())
    }

    fn stop(&mut self) -> Result<(), String> {
        self.expect("DISABLE", "OK DISABLE", EXCHANGE)?;
        self.expect("REGISTERED", "OK REGISTERED", EXCHANGE)?;
        self.expect("STOP", "OK STOP", EXCHANGE)?;
        drop(self.input.take());
        let child = self.child.as_mut().ok_or("missing Vault child")?;
        let deadline = Instant::now() + EXCHANGE;
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                self.child = None;
                return if status.success() {
                    Ok(())
                } else {
                    Err("Vault launcher exited unsuccessfully".into())
                };
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err("Vault launcher stop deadline".into())
    }
}

fn configure_tree(command: &mut Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

fn kill_tree(child: &mut Child) {
    #[cfg(target_os = "linux")]
    {
        // The unreaped direct child reserves this process-group ID.
        let group = format!("-{}", child.id());
        let _ = Command::new("/usr/bin/kill")
            .env_clear()
            .args(["-KILL", "--", &group])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

impl Drop for ChildWorker {
    fn drop(&mut self) {
        drop(self.input.take());
        if let Some(mut child) = self.child.take() {
            kill_tree(&mut child);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn decode_info(frame: &str) -> Option<String> {
    let encoded = frame.strip_prefix("OK COMMAND ")?;
    if encoded.is_empty() || encoded.len() > 1024 || !encoded.is_ascii() || encoded.len() % 2 != 0 {
        return None;
    }
    let bytes = (0..encoded.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&encoded[n..n + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    let payload = String::from_utf8(bytes).ok()?;
    (payload.lines().count() <= 8 && payload.chars().all(|c| !c.is_control() || c == '\n')).then_some(payload)
}

fn bind_host_snapshot(frame: &str, online: u16) -> Option<String> {
    let (observed, reply) = frame.strip_prefix("OK SNAPSHOT ")?.split_once(' ')?;
    if observed != online.to_string() {
        return None;
    }
    let text = decode_info(reply)?;
    Some(format!("{text}\n[MoreCore] Online at request: {online}"))
}

impl PinnedVault {
    pub(crate) fn start(
        artifacts: &Path,
        events: crossbeam_channel::Sender<GameEvent>,
    ) -> Result<Self, String> {
        let active = Arc::new(AtomicBool::new(true));
        let (lost, closed) = crossbeam_channel::bounded(1);
        let mut worker = ChildWorker::start(artifacts, active.clone(), lost)?;
        let (queue, receiver) = crossbeam_channel::bounded(8);
        let (stop, shutdown) = crossbeam_channel::bounded(1);
        let state = active.clone();
        let thread = thread::Builder::new()
            .name("morecore-vault-worker".into())
            .spawn(move || {
                #[cfg(all(test, target_os = "linux"))]
                let mut sequence = 0_u32;
                loop {
                    crossbeam_channel::select_biased! {
                        recv(shutdown) -> _ => break,
                        recv(closed) -> _ => return Err("Pinned Vault worker exited".into()),
                        recv(receiver) -> request => {
                            let Ok(request) = request else { break };
                            match request {
                                VaultRequest::Info(source, online) => {
                                    let request = format!("COMMAND vault-info OP {online}");
                                    let outcome = worker
                                        .exchange(&request, EXCHANGE)
                                        .ok()
                                        .and_then(|frame| bind_host_snapshot(&frame, online));
                                    let failed = outcome.is_none();
                                    if state.load(Ordering::Acquire) {
                                        let _ = events.send(GameEvent::PinnedVaultInfo(source, outcome));
                                    }
                                    if failed {
                                        state.store(false, Ordering::Release);
                                        return Err("Pinned Vault command IPC failed".into());
                                    }
                                }
                                #[cfg(all(test, target_os = "linux"))]
                                VaultRequest::FixtureSelfPermission { allowed, response } => {
                                    sequence = sequence.checked_add(1).ok_or("Vault fixture sequence exhausted")?;
                                    let request = process_tests::SelfPermissionRequest {
                                        sequence: sequence.try_into().expect("nonzero allocated sequence"),
                                        allowed,
                                    };
                                    let outcome = worker.exchange(&request.frame(), EXCHANGE).ok()
                                        .and_then(|frame| request.read(&frame));
                                    if state.load(Ordering::Acquire) {
                                        let _ = response.try_send(outcome);
                                    }
                                    if outcome.is_none() {
                                        state.store(false, Ordering::Release);
                                        return Err("Pinned Vault fixture permission IPC failed".into());
                                    }
                                }
                            }
                        }
                    }
                }
                state.store(false, Ordering::Release);
                worker.stop()
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            queue,
            stop,
            thread: Some(thread),
            active,
        })
    }

    pub(crate) fn install(&self, game: &mut morecore_server::game::Game) {
        let queue = self.queue.clone();
        game.set_pinned_vault_info(
            self.active.clone(),
            Box::new(move |source, online| queue.try_send(VaultRequest::Info(source, online)).is_ok()),
        );
    }

    pub(crate) fn stop(mut self) -> Result<(), String> {
        self.finish()
    }

    fn finish(&mut self) -> Result<(), String> {
        self.active.store(false, Ordering::Release);
        let Some(thread) = self.thread.take() else {
            return Ok(());
        };
        let _ = self.stop.try_send(());
        thread.join().map_err(|_| "Pinned Vault worker panicked")?
    }
}

impl Drop for PinnedVault {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn host_snapshot_echo_must_match_exact_in_flight_count() {
        assert_eq!(
            super::bind_host_snapshot("OK SNAPSHOT 2 OK COMMAND 4869", 2).as_deref(),
            Some("Hi\n[MoreCore] Online at request: 2")
        );
        for wrong in [
            "OK SNAPSHOT 1 OK COMMAND 4869",
            "OK SNAPSHOT 02 OK COMMAND 4869",
            "OK SNAPSHOT 2 OK COMMAND 1b",
            "OK COMMAND 4869",
        ] {
            assert!(super::bind_host_snapshot(wrong, 2).is_none());
        }
    }

    #[test]
    fn bounded_fixed_utf8_response() {
        assert_eq!(
            super::decode_info("OK COMMAND 48690a7468657265").as_deref(),
            Some("Hi\nthere")
        );
        for malformed in [
            "OK DENIED",
            "OK COMMAND 0",
            "OK COMMAND 80",
            "OK COMMAND 1b",
            "OK COMMAND ö",
        ] {
            assert!(super::decode_info(malformed).is_none());
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod process_tests {
    use super::*;
    use std::io::BufRead;

    #[derive(Clone, Copy)]
    pub(super) struct SelfPermissionRequest {
        pub(super) sequence: std::num::NonZeroU32,
        pub(super) allowed: bool,
    }

    impl SelfPermissionRequest {
        pub(super) fn frame(self) -> String {
            format!("SELF-PERM {} {}", self.sequence, u8::from(self.allowed))
        }

        pub(super) fn read(self, frame: &str) -> Option<bool> {
            let (sequence, decision) = frame.strip_prefix("OK SELF-PERM ")?.split_once(' ')?;
            if sequence != self.sequence.to_string() {
                return None;
            }
            match decision {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            }
        }
    }

    #[test]
    fn self_permission_reply_requires_exact_sequence_and_boolean() {
        let request = SelfPermissionRequest {
            sequence: 2_u32.try_into().unwrap(),
            allowed: false,
        };
        assert_eq!(request.frame(), "SELF-PERM 2 0");
        assert_eq!(request.read("OK SELF-PERM 2 0"), Some(false));
        assert_eq!(request.read("OK SELF-PERM 2 1"), Some(true));
        for wrong in [
            "OK SELF-PERM 1 0",
            "OK SELF-PERM 02 0",
            "OK SELF-PERM 2 2",
            "OK SELF-PERM 2 0 extra",
            "OK SELF-PERM 2 0\r",
            "OK SNAPSHOT 2 OK COMMAND 30",
        ] {
            assert_eq!(request.read(wrong), None);
        }
    }

    #[test]
    #[ignore = "requires pinned Vault artifacts and local Linux worker confinement"]
    fn supervised_pinned_vault_self_permission_round_trip() {
        let artifacts = PathBuf::from(
            std::env::var_os("MORECORE_TEST_VAULT_ARTIFACTS").expect("absolute pinned Vault artifacts"),
        );
        let active = Arc::new(AtomicBool::new(true));
        let (lost, _closed) = crossbeam_channel::bounded(1);
        let mut worker = ChildWorker::start(&artifacts, active, lost).expect("start supervised Vault");
        for (sequence, allowed) in [(1_u32, true), (2, false), (3, true)] {
            let request = SelfPermissionRequest {
                sequence: sequence.try_into().unwrap(),
                allowed,
            };
            let reply = worker.exchange(&request.frame(), EXCHANGE).unwrap();
            assert_eq!(request.read(&reply), Some(allowed));
        }
        let info = worker.exchange("COMMAND vault-info OP 0", EXCHANGE).unwrap();
        assert!(bind_host_snapshot(&info, 0).is_some());
        worker.stop().expect("unregister Vault and reap the worker");
    }

    #[test]
    #[ignore = "requires pinned Vault artifacts and local Linux worker confinement"]
    fn pinned_vault_host_queue_correlates_fixture_permissions_and_info() {
        let artifacts = PathBuf::from(
            std::env::var_os("MORECORE_TEST_VAULT_ARTIFACTS").expect("absolute pinned Vault artifacts"),
        );
        let (events, received) = crossbeam_channel::unbounded();
        let host = PinnedVault::start(&artifacts, events).expect("start production Vault supervisor");
        let sender = host.queue.clone();
        let mut decisions = Vec::new();
        for (index, allowed) in [true, false, true].into_iter().enumerate() {
            if index == 1 {
                sender.try_send(VaultRequest::Info(Source::Console, 7)).unwrap();
            }
            let (response, receive) = crossbeam_channel::bounded(1);
            sender
                .try_send(VaultRequest::FixtureSelfPermission { allowed, response })
                .unwrap();
            decisions.push((allowed, receive));
        }
        for (expected, receive) in decisions {
            assert_eq!(receive.recv_timeout(START).unwrap(), Some(expected));
            assert_eq!(
                receive.recv_timeout(EXCHANGE),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected)
            );
        }
        assert!(matches!(
            received.recv_timeout(START).unwrap(),
            GameEvent::PinnedVaultInfo(Source::Console, Some(text))
                if text.ends_with("\n[MoreCore] Online at request: 7")
        ));
        assert!(received.try_recv().is_err());
        let active = host.active.clone();
        host.stop().expect("unregister Vault and reap the worker");
        assert!(!active.load(Ordering::Acquire));
        let (response, receive) = crossbeam_channel::bounded(1);
        assert!(matches!(
            sender.try_send(VaultRequest::FixtureSelfPermission {
                allowed: true,
                response
            }),
            Err(crossbeam_channel::TrySendError::Disconnected(_))
        ));
        assert_eq!(
            receive.try_recv(),
            Err(crossbeam_channel::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn forced_group_stop_cannot_leave_live_descendant() {
        let mut command = Command::new("/bin/sh");
        configure_tree(&mut command);
        let mut child = command
            .args(["-c", "/bin/sleep 30 & echo $!; wait"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("local fixture process");
        let mut pid = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut pid)
            .unwrap();
        let status_file = format!("/proc/{}/status", pid.trim());
        assert!(Path::new(&status_file).is_file());
        kill_tree(&mut child);
        let end = Instant::now() + EXCHANGE;
        loop {
            let stopped = std::fs::read_to_string(&status_file)
                .map(|status| status.lines().any(|line| line.starts_with("State:\tZ")))
                .unwrap_or(true);
            if stopped {
                break;
            }
            assert!(Instant::now() < end, "worker process group retained a live child");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
