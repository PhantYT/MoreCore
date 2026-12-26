//! Explicitly opt-in, repository-owned J0-1 lifecycle. Never reads a user JAR.
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(15);
const MAX_FRAME: u64 = 128;
const SOURCE: &str = include_str!("../../../tools/plugin-preflight/J0LifecycleWorker.java");

pub(crate) struct OwnedJava {
    dir: PathBuf,
    child: Option<Child>,
    input: Option<ChildStdin>,
    state: Arc<AtomicBool>,
    lines: std::sync::mpsc::Receiver<Vec<u8>>,
}

fn clean_command(tool: &Path) -> Command {
    let mut command = Command::new(tool);
    command.env_clear();
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    command
}

fn wait_bounded(child: &mut Child) -> Result<ExitStatus, String> {
    let end = Instant::now() + LIMIT;
    while Instant::now() < end {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err("owned Java subprocess deadline".into())
}

// A failed previous process can leave its directory behind. A later
// process with the same PID must neither adopt nor remove that old directory.
fn reserve_fixture_scratch(root: &Path) -> std::io::Result<PathBuf> {
    use std::sync::atomic::AtomicU64;
    use std::time::{SystemTime, UNIX_EPOCH};

    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
    let dir = root.join(format!(
        "morecore-owned-java-{}-{nonce}-{serial}",
        std::process::id()
    ));
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(&dir)?;
    Ok(dir)
}

fn supervise_output(stdout: impl Read, sender: std::sync::mpsc::SyncSender<Vec<u8>>, state: &AtomicBool) {
    let mut output = BufReader::new(stdout);
    loop {
        let mut frame = Vec::new();
        if output
            .by_ref()
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut frame)
            .is_err()
            || frame.len() as u64 > MAX_FRAME
            || frame.last() != Some(&b'\n')
        {
            break;
        }
        if sender.try_send(frame).is_err() {
            break;
        }
    }
    state.store(false, Ordering::Release);
}

impl OwnedJava {
    pub(crate) fn start(java: &Path) -> Result<Self, String> {
        if !java.is_absolute() || !java.is_file() {
            return Err("owned Java fixture needs an explicit absolute JDK java executable".into());
        }
        let root = std::path::absolute(std::env::temp_dir())
            .map_err(|error| format!("cannot resolve owned Java scratch: {error}"))?;
        let dir = reserve_fixture_scratch(&root)
            .map_err(|error| format!("cannot reserve owned Java scratch: {error}"))?;
        let (sender, lines) = std::sync::mpsc::sync_channel(1);
        let mut fixture = Self {
            dir,
            child: None,
            input: None,
            // This epoch is exposed only after the fixed bootstrap succeeds.
            // Once revoked by shutdown or EOF it must never be revived by a frame.
            state: Arc::new(AtomicBool::new(true)),
            lines,
        };
        let source = fixture.dir.join("J0LifecycleWorker.java");
        std::fs::write(&source, SOURCE)
            .map_err(|error| format!("cannot write owned Java source: {error}"))?;
        let mut compile = clean_command(java)
            .current_dir(&fixture.dir)
            .args(["-m", "jdk.compiler/com.sun.tools.javac.Main", "-proc:none", "-d"])
            .arg(&fixture.dir)
            .arg(&source)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start owned javac: {error}"))?;
        let outcome = wait_bounded(&mut compile);
        if outcome.is_err() {
            let _ = compile.kill();
            let _ = compile.wait();
        }
        if !outcome?.success() {
            return Err("owned Java compilation failed".into());
        }
        // The working directory already holds the class files. Passing its absolute
        // path as a classpath list would split on ':' (Unix) or ';' (Windows).
        let child = clean_command(java)
            .current_dir(&fixture.dir)
            .args(["-Xmx128m", "-cp", "."])
            .args(["J0LifecycleWorker", "--fixture-owned-archive-bootstrap"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("cannot start owned Java: {error}"))?;
        fixture.child = Some(child);
        let child = fixture.child.as_mut().expect("started child");
        fixture.input = child.stdin.take();
        let stdout = child.stdout.take().ok_or("missing owned Java stdout")?;
        let state = fixture.state.clone();
        std::thread::Builder::new()
            .name("morecore-owned-java".into())
            .spawn(move || {
                supervise_output(stdout, sender, &state);
            })
            .map_err(|error| format!("cannot supervise owned Java: {error}"))?;
        for (request, reply) in [
            ("HELLO J0-1", "OK READY"),
            ("LOAD", "OK LOAD"),
            ("ENABLE", "OK ENABLE"),
            ("REGISTERED", "OK REGISTERED ping"),
            ("SERVICE permissions", "OK SERVICE permissions"),
            ("COMMAND ping", "OK COMMAND pong"),
        ] {
            fixture.exchange(request, reply)?;
        }
        if !fixture.state.load(Ordering::Acquire) {
            return Err("owned Java exited during startup".into());
        }
        Ok(fixture)
    }

    fn exchange(&mut self, request: &str, reply: &str) -> Result<(), String> {
        let input = self.input.as_mut().ok_or("missing owned Java stdin")?;
        writeln!(input, "{request}").map_err(|error| format!("cannot write owned J0 command: {error}"))?;
        let expected = format!("{reply}\n");
        if self.lines.recv_timeout(LIMIT).as_deref().ok() == Some(expected.as_bytes()) {
            Ok(())
        } else {
            Err(format!(
                "owned Java did not acknowledge the fixed J0 request {request}"
            ))
        }
    }

    pub(crate) fn active(&self) -> Arc<AtomicBool> {
        self.state.clone()
    }

    pub(crate) fn stop(mut self) -> Result<(), String> {
        self.state.store(false, Ordering::Release);
        for (request, reply) in [
            ("DISABLE", "OK DISABLE"),
            ("REGISTERED", "OK REGISTERED"),
            ("STOP", "OK STOP"),
        ] {
            self.exchange(request, reply)?;
        }
        drop(self.input.take());
        let status = wait_bounded(self.child.as_mut().ok_or("missing owned Java child")?)?;
        self.child = None;
        if !status.success()
            || self.lines.recv_timeout(LIMIT) != Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        {
            return Err("owned J0 worker did not stop cleanly".into());
        }
        Ok(())
    }
}

/// A single owner for all post-bootstrap subprocess I/O. The game gets
/// only a bounded sender for typed, fixed ping requests.
pub(crate) struct OwnedJavaWorker {
    request: std::sync::mpsc::SyncSender<u64>,
    state: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Result<(), String>>>,
}

impl OwnedJavaWorker {
    pub(crate) fn start(
        mut fixture: OwnedJava,
        reply: impl Fn(Arc<AtomicBool>, u64, bool) + Send + 'static,
    ) -> Result<Self, String> {
        let state = fixture.active();
        let epoch = Arc::clone(&state);
        let stopping = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::clone(&stopping);
        let (request, work) = std::sync::mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("morecore-owned-java-worker".into())
            .spawn(move || {
                while !cancelled.load(Ordering::Acquire) {
                    let ticket = match work.recv_timeout(Duration::from_millis(100)) {
                        Ok(ticket) => ticket,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    };
                    if cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let outcome = fixture.exchange("COMMAND ping", "OK COMMAND pong");
                    if !cancelled.load(Ordering::Acquire) {
                        reply(Arc::clone(&epoch), ticket, outcome.is_ok());
                    }
                    outcome?;
                }
                fixture.stop()
            })
            .map_err(|error| format!("cannot start owned Java request worker: {error}"))?;
        Ok(Self {
            request,
            state,
            stopping,
            thread: Some(thread),
        })
    }

    pub(crate) fn active(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.state)
    }

    pub(crate) fn requester(&self) -> impl Fn(u64) -> bool + Send + Sync + 'static {
        let queue = self.request.clone();
        let cancelled = Arc::clone(&self.stopping);
        let state = Arc::clone(&self.state);
        move |ticket| {
            state.load(Ordering::Acquire)
                && !cancelled.load(Ordering::Acquire)
                && queue.try_send(ticket).is_ok()
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        self.state.store(false, Ordering::Release);
        self.stopping.store(true, Ordering::Release);
        self.thread.take().map_or(Ok(()), |thread| {
            thread
                .join()
                .map_err(|_| "owned Java request worker panicked".to_owned())?
        })
    }

    pub(crate) fn stop(mut self) -> Result<(), String> {
        self.finish()
    }
}

impl Drop for OwnedJavaWorker {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

impl Drop for OwnedJava {
    fn drop(&mut self) {
        self.state.store(false, Ordering::Release);
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owned_java_worker_revokes_before_join_and_rejects_inactive_requests() {
        let state = Arc::new(AtomicBool::new(true));
        let stopping = Arc::new(AtomicBool::new(false));
        let (request, work) = std::sync::mpsc::sync_channel(1);
        let epoch = Arc::clone(&state);
        let cancelled = Arc::clone(&stopping);
        let thread = std::thread::spawn(move || {
            let deadline = Instant::now() + LIMIT;
            while !cancelled.load(Ordering::Acquire) {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            assert!(work.try_recv().is_err());
            assert!(!epoch.load(Ordering::Acquire));
            Ok(())
        });
        let worker = OwnedJavaWorker {
            request,
            state: Arc::clone(&state),
            stopping,
            thread: Some(thread),
        };
        let request = worker.requester();
        state.store(false, Ordering::Release);
        assert!(!request(1), "inactive epoch must not accept work");
        state.store(true, Ordering::Release);
        drop(request);
        worker.stop().unwrap();
        assert!(!state.load(Ordering::Acquire));
    }

    #[test]
    fn owned_java_output_never_revives_a_revoked_epoch() {
        struct ObserveBeforeEof<'a>(&'a AtomicBool, &'a [u8]);
        impl Read for ObserveBeforeEof<'_> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.1.is_empty() {
                    assert!(!self.0.load(Ordering::Acquire), "pong revived a revoked epoch");
                }
                self.1.read(buf)
            }
        }

        let epoch = AtomicBool::new(false);
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        supervise_output(ObserveBeforeEof(&epoch, b"OK COMMAND pong\n"), send, &epoch);
        assert_eq!(receive.try_recv().unwrap(), b"OK COMMAND pong\n");

        let alive = AtomicBool::new(true);
        let (send, _receive) = std::sync::mpsc::sync_channel(1);
        supervise_output(&b""[..], send, &alive);
        assert!(!alive.load(Ordering::Acquire));
    }

    #[test]
    fn owned_java_scratch_restarts_preserve_previous_directory() {
        let root = reserve_fixture_scratch(&std::env::temp_dir()).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        let stale = root.join(format!("morecore-owned-java-{}", std::process::id()));
        std::fs::create_dir(&stale).unwrap();
        std::fs::write(stale.join("marker"), "previous fixture").unwrap();
        let first = reserve_fixture_scratch(&root).unwrap();
        let second = reserve_fixture_scratch(&root).unwrap();
        assert_ne!(first, second);
        assert!(first.is_dir() && second.is_dir());
        assert_eq!(
            std::fs::read_to_string(stale.join("marker")).unwrap(),
            "previous fixture"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(first.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    #[ignore = "requires an explicit local JDK java executable"]
    fn owned_java_two_fixtures_start_and_stop_in_separate_scratch() {
        let java = std::env::var_os("MORECORE_TEST_OWNED_JAVA").unwrap();
        let first = OwnedJava::start(Path::new(&java)).unwrap();
        let second = OwnedJava::start(Path::new(&java)).unwrap();
        assert_ne!(first.dir, second.dir);
        assert!(first.active().load(Ordering::Acquire) && second.active().load(Ordering::Acquire));
        let first_dir = first.dir.clone();
        let second_dir = second.dir.clone();
        first.stop().unwrap();
        assert!(!first_dir.exists() && second_dir.is_dir());
        assert!(second.active().load(Ordering::Acquire));
        second.stop().unwrap();
        assert!(!second_dir.exists());
    }

    #[test]
    #[ignore = "requires an explicit local JDK java executable"]
    fn owned_java_ping_worker_runs_fixed_command_and_stops() {
        let java = std::env::var_os("MORECORE_TEST_OWNED_JAVA").unwrap();
        let java = OwnedJava::start(Path::new(&java)).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let worker = OwnedJavaWorker::start(java, move |epoch, ticket, success| {
            send.send((epoch, ticket, success)).unwrap();
        })
        .unwrap();
        let epoch = worker.active();
        let request = worker.requester();
        assert!(request(42));
        let (observed, ticket, success) = receive.recv_timeout(LIMIT).unwrap();
        assert!(Arc::ptr_eq(&observed, &epoch));
        assert_eq!((ticket, success), (42, true));
        worker.stop().unwrap();
        assert!(!request(43));
        assert!(!epoch.load(Ordering::Acquire));
        assert!(matches!(
            receive.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }
}
