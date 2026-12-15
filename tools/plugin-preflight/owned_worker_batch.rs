// Owned Java worker subprocess helper shared by offline tests only.
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const CAP: u64 = 4096;

pub(crate) fn worker_command(java: &Path, class_dir: &Path, hang_fixture: bool) -> Command {
    let mut command = Command::new(java);
    command
        // Intentionally differ from the wire encoding to catch accidental default-charset output.
        .arg("-Dfile.encoding=US-ASCII")
        .arg("-cp")
        .arg(class_dir)
        .arg("J0LifecycleWorker")
        .current_dir(class_dir)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Windows may need the OS directory for process startup. No application secrets are inherited.
    if let Some(root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", root);
    }
    if hang_fixture {
        command.arg("--fixture-hang");
    }
    command
}

pub(crate) fn run_worker(
    java: &Path,
    class_dir: &Path,
    frames: &[u8],
    timeout: Duration,
    hang_fixture: bool,
) -> Result<Option<(bool, Vec<u8>)>, String> {
    if frames.len() as u64 > CAP {
        return Err("fixture input bound".to_owned());
    }
    let mut command = worker_command(java, class_dir, hang_fixture);
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let out = child.stdout.take().expect("piped");
    let err = child.stderr.take().expect("piped");
    let bounded = |input: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            input.take(CAP + 1).read_to_end(&mut bytes).map(|_| bytes)
        })
    };
    let stdout = bounded(Box::new(out));
    let stderr = bounded(Box::new(err));
    let input = child.stdin.take().expect("piped");
    let started = Instant::now();
    let frames = frames.to_vec();
    let writer = thread::spawn(move || {
        let mut input = input;
        input.write_all(&frames)
    });
    let polled = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(Some(status.success())),
            Ok(None) if started.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            Ok(None) => break Ok(None),
            Err(error) => break Err(error.to_string()),
        }
    };
    if !matches!(polled, Ok(Some(_))) {
        let _ = child.kill();
        child.wait().map_err(|e| e.to_string())?;
    }
    let collect = |t: thread::JoinHandle<std::io::Result<Vec<u8>>>| {
        t.join()
            .map_err(|_| "worker pipe thread failed".to_owned())?
            .map_err(|e| e.to_string())
    };
    // BrokenPipe is allowed on refused frames or a deadline; the transcript is checked below.
    let input_result = writer
        .join()
        .map_err(|_| "worker input thread failed".to_owned())?;
    let stdout = collect(stdout)?;
    let stderr = collect(stderr)?;
    if stdout.len() as u64 > CAP || !stderr.is_empty() {
        return Err("worker emitted unexpected output".to_owned());
    }
    let status = polled?;
    if status == Some(true) {
        input_result.map_err(|e| e.to_string())?;
    }
    Ok(status.map(|ok| (ok, stdout)))
}
